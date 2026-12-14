use serde::Serialize;
use serde_json::json;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[path = "metadata.rs"]
mod metadata;

const PROVIDERS: [&str; 3] = ["claude", "cursor", "codex"];
const PREFIX: &[u8] = b"veryn. (advisory, not a review): ";

#[derive(Serialize)]
pub struct Args {
    pub runs: usize,
    pub warmup: usize,
    pub provider: String,
}

pub fn parse(mut args: impl Iterator<Item = String>) -> Result<Args, ()> {
    let mut options = Args {
        runs: 20,
        warmup: 2,
        provider: "all".into(),
    };
    while let Some(arg) = args.next() {
        if arg == "--bench" {
            continue;
        }
        let value = args.next().ok_or(())?;
        match arg.as_str() {
            "--runs" => options.runs = value.parse().map_err(|_| ())?,
            "--warmup" => options.warmup = value.parse().map_err(|_| ())?,
            "--provider" if value == "all" || PROVIDERS.contains(&value.as_str()) => {
                options.provider = value
            }
            _ => return Err(()),
        }
        if !(1..=1000).contains(&options.runs) || options.warmup > 10 {
            return Err(());
        }
    }
    Ok(options)
}

pub struct Project(PathBuf);

impl Project {
    pub fn root(&self) -> &Path {
        &self.0
    }

    pub fn new(provider: &str) -> io::Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};

        static NEXT: AtomicU64 = AtomicU64::new(0);
        let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "veryn-hook-{provider}-{}-{sequence}-{id}",
            std::process::id()
        ));
        fs::create_dir(&path)?;
        let project = Self(path);
        let basic = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/basic");
        for file in ["a.ts", "b.ts", "policy.toml"] {
            fs::copy(basic.join(file), project.0.join(file))?;
        }
        if provider == "cursor" {
            fs::create_dir(project.0.join(".git"))?;
        }
        Ok(project)
    }

    fn events(&self, provider: &str) -> Vec<Vec<u8>> {
        let file = self.0.join("a.ts");
        let events = match provider {
            "claude" => vec![
                json!({"hook_event_name":"PostToolUse","cwd":self.0,"tool_name":"Write","tool_input":{"file_path":file,"content":"after"}}),
            ],
            "codex" => vec![
                json!({"hook_event_name":"PostToolUse","cwd":self.0,"tool_name":"apply_patch","tool_input":{"command":"*** Begin Patch\n*** Update File: a.ts\n*** End Patch"}}),
            ],
            "cursor" => vec![
                json!({"hook_event_name":"afterFileEdit","conversation_id":"bench","workspace_roots":[self.0],"file_path":file,"edits":[{"old_string":"before","new_string":"after"}]}),
                json!({"hook_event_name":"postToolUse","conversation_id":"bench","workspace_roots":[self.0],"tool_name":"Write","tool_input":{"file_path":"/not/a/source.ts"}}),
            ],
            _ => unreachable!(),
        };
        events
            .into_iter()
            .map(|event| event.to_string().into_bytes())
            .collect()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub struct Delivery {
    pub success: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

fn send(provider: &str, event: &[u8]) -> io::Result<Delivery> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .args(["hook", provider])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let write = child.stdin.take().expect("piped stdin").write_all(event);
    let out = child.wait_with_output()?;
    write?;
    Ok(Delivery {
        success: out.status.success(),
        stdout: out.stdout,
        stderr: out.stderr,
    })
}

pub fn validate<'a>(
    outputs: &'a [Delivery],
    reference: Option<&[u8]>,
) -> Result<&'a [u8], &'static str> {
    if outputs.iter().any(|o| !o.success) {
        return Err("Exit");
    }
    if outputs.iter().any(|o| !o.stderr.is_empty()) {
        return Err("Stderr");
    }
    let (last, earlier) = outputs.split_last().ok_or("NoContext")?;
    let bytes = last.stdout.as_slice();
    if bytes.is_empty() {
        return Err("NoContext");
    }
    if earlier.iter().any(|o| !o.stdout.is_empty())
        || !bytes.windows(PREFIX.len()).any(|w| w == PREFIX)
    {
        return Err("NoVerdict");
    }
    if reference.is_some_and(|r| r != bytes) {
        return Err("Drift");
    }
    Ok(bytes)
}

pub struct Sample {
    pub timed: bool,
    pub ms: f64,
    pub outputs: Vec<Delivery>,
}

#[derive(Serialize)]
pub struct Summary<'a> {
    provider: &'a str,
    events: &'static str,
    project: &'static str,
    pub samples: usize,
    pub first_ms: Option<f64>,
    pub p50_ms: Option<f64>,
    pub p95_ms: Option<f64>,
    pub p99_ms: Option<f64>,
    pub min_ms: Option<f64>,
    pub max_ms: Option<f64>,
    context_bytes: usize,
}

pub fn aggregate<'a>(
    provider: &'a str,
    samples: impl Iterator<Item = io::Result<Sample>>,
) -> Result<Summary<'a>, String> {
    let mut reference = None;
    let mut times = Vec::new();
    for (index, sample) in samples.enumerate() {
        let failure =
            |reason: &str| format!("veryn-bench: hook_latency {provider} sample {index}: {reason}");
        let sample = sample.map_err(|_| failure("Exit"))?;
        let bytes = validate(&sample.outputs, reference.as_deref()).map_err(failure)?;
        reference.get_or_insert_with(|| bytes.to_vec());
        if sample.timed {
            times.push(sample.ms);
        }
    }
    let first_ms = times.first().copied();
    times.sort_by(f64::total_cmp);
    let rank = |q: usize| {
        let index = (q * times.len()).div_ceil(100).checked_sub(1)?;
        times.get(index).copied()
    };
    Ok(Summary {
        provider,
        events: if provider == "cursor" {
            "afterFileEdit+postToolUse"
        } else {
            "PostToolUse"
        },
        project: "tests/data/basic",
        samples: times.len(),
        first_ms,
        p50_ms: rank(50),
        p95_ms: rank(95),
        p99_ms: rank(99),
        min_ms: times.first().copied(),
        max_ms: times.last().copied(),
        context_bytes: reference.map_or(0, |r| r.len()),
    })
}

#[derive(Serialize)]
struct Report<'a> {
    schema: &'static str,
    metric: &'static str,
    harness: &'static str,
    veryn_version: &'static str,
    commit: Option<&'a str>,
    date: &'a str,
    machine: &'a metadata::Machine,
    params: &'a Args,
    results: [Summary<'a>; 1],
    raw: Option<&'a str>,
}

fn sample_series<'a>(
    args: &Args,
    provider: &'a str,
    project: Project,
) -> Result<Summary<'a>, String> {
    let path = project.root().join("a.ts");
    let original = fs::read(&path).map_err(|e| e.to_string())?;
    let events = project.events(provider);
    let samples = (0..args.warmup + args.runs).map(|index| {
        let mut edit = original.clone();
        edit.extend_from_slice(format!("// bench edit {index}\n").as_bytes());
        let start = Instant::now();
        fs::write(&path, edit)?;
        let outputs = events
            .iter()
            .map(|event| send(provider, event))
            .collect::<io::Result<Vec<_>>>()?;
        let elapsed = start.elapsed();
        Ok(Sample {
            timed: index >= args.warmup,
            ms: (elapsed.as_secs_f64() * 10000.0).round() / 10.0,
            outputs,
        })
    });
    aggregate(provider, samples)
}

pub fn measure(
    args: &Args,
    setup: impl Fn(&str) -> io::Result<Project>,
) -> Vec<Result<String, String>> {
    let date = metadata::rfc3339(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock before epoch")
            .as_secs(),
    );
    let commit = metadata::commit();
    let machine = metadata::Machine {
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        logical_cpus: std::thread::available_parallelism().ok().map(usize::from),
        load_average: metadata::load_average(),
    };
    PROVIDERS
        .into_iter()
        .filter(|p| args.provider == "all" || args.provider == *p)
        .map(|provider| {
            let project = setup(provider)
                .map_err(|e| format!("veryn-bench: hook_latency {provider}: {e}"))?;
            let summary = sample_series(args, provider, project)?;
            serde_json::to_string(&Report {
                schema: "verynbench/0",
                metric: "P1",
                harness: "veryn-cli/benches/hook_latency",
                veryn_version: env!("CARGO_PKG_VERSION"),
                commit: commit.as_deref(),
                date: &date,
                machine: &machine,
                params: args,
                results: [summary],
                raw: None,
            })
            .map_err(|e| e.to_string())
        })
        .collect()
}
