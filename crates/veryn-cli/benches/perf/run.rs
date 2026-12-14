use serde::Serialize;
use std::{
    env::consts::OS,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

#[path = "metadata.rs"]
pub mod metadata;

#[derive(Serialize)]
struct Params {
    runs: usize,
    warmup: usize,
    rss: bool,
}

struct Args {
    params: Params,
    raw: Option<String>,
    dirs: Vec<String>,
}

fn parse(mut args: impl Iterator<Item = String>) -> Option<Args> {
    let mut params = Params {
        runs: 10,
        warmup: 1,
        rss: false,
    };
    let mut raw = None;
    let mut dirs = vec![];
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bench" => {}
            "--rss" => params.rss = true,
            "--runs" => params.runs = args.next()?.parse().ok()?,
            "--warmup" => params.warmup = args.next()?.parse().ok()?,
            "--raw" => {
                raw = Some(
                    args.next()
                        .filter(|s| !s.is_empty() && !s.starts_with('-'))?,
                )
            }
            flag if flag.starts_with('-') => return None,
            _ => dirs.push(arg),
        }
    }
    ((1..=1000).contains(&params.runs) && params.warmup <= 10).then_some(Args { params, raw, dirs })
}

#[derive(Serialize)]
struct Line<'a> {
    schema: &'static str,
    metric: &'static str,
    harness: &'static str,
    veryn_version: &'static str,
    commit: Option<String>,
    date: String,
    machine: metadata::Machine,
    params: &'a Params,
    results: [ResultRow<'a>; 1],
    raw: Option<&'a str>,
}

#[derive(Serialize)]
pub struct ResultRow<'a> {
    dir: &'a str,
    files: u64,
    functions: u64,
    deep: bool,
    first_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    min_ms: f64,
    max_ms: f64,
    files_per_second: Option<f64>,
    peak_rss_bytes: Option<u64>,
    rss_source: &'static str,
}

pub struct Sample {
    pub warmup: bool,
    pub ms: f64,
}

pub fn aggregate<'a>(
    dir: &'a str,
    (files, functions, deep): (u64, u64, bool),
    samples: &[Sample],
    rss: Option<u64>,
) -> Option<ResultRow<'a>> {
    let mut times: Vec<_> = samples.iter().filter(|s| !s.warmup).map(|s| s.ms).collect();
    let first_ms = *times.first()?;
    times.sort_by(f64::total_cmp);
    let percentile = |p: usize| times[(p * times.len()).div_ceil(100) - 1];
    let p50_ms = percentile(50);
    Some(ResultRow {
        dir,
        files,
        functions,
        deep,
        first_ms,
        p50_ms,
        p95_ms: percentile(95),
        p99_ms: percentile(99),
        min_ms: times[0],
        max_ms: *times.last()?,
        files_per_second: (files > 0 && p50_ms > 0.0).then(|| files as f64 * 1000.0 / p50_ms),
        peak_rss_bytes: rss,
        rss_source: if rss.is_none() {
            "unavailable"
        } else if OS == "macos" {
            "/usr/bin/time -l"
        } else {
            "/usr/bin/time -v"
        },
    })
}

pub fn rss_bytes(os: &str, stderr: &str) -> Option<u64> {
    stderr
        .lines()
        .find_map(|line| match os {
            "macos" => line
                .trim()
                .strip_suffix("maximum resident set size")?
                .trim()
                .parse()
                .ok(),
            "linux" => line
                .trim()
                .strip_prefix("Maximum resident set size (kbytes):")?
                .trim()
                .parse::<u64>()
                .ok()?
                .checked_mul(1024),
            _ => None,
        })
        .filter(|n| *n > 0)
}

pub fn temp() -> io::Result<PathBuf> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("perf-{}-{id}", std::process::id()));
        match fs::create_dir(&dir) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            result => return result.map(|_| dir),
        }
    }
}

fn counts(path: &Path) -> io::Result<(u64, u64, bool)> {
    let stats: serde_json::Value = serde_json::from_slice(&fs::read(path)?)?;
    if stats["schema"] != "veryn-stats/1" {
        return Err(io::Error::other("unexpected stats schema"));
    }
    let count = |key: &str| {
        stats["discovery"][key]
            .as_u64()
            .ok_or_else(|| io::Error::other(format!("missing {key} count")))
    };
    let deep = stats
        .get("deep")
        .ok_or_else(|| io::Error::other("missing deep stats"))?;
    Ok((count("files")?, count("functions")?, !deep.is_null()))
}

fn measure(args: &Args, label: &str, dir: &Path, raw: &mut dyn Write) -> io::Result<String> {
    if !dir.is_dir() {
        return Err(io::Error::other("not a directory"));
    }
    let date = metadata::utc(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_secs(),
    );
    let machine = metadata::machine();
    let commit = metadata::commit();
    let mut samples = vec![];
    let mut expected = None;
    let mut rss = None;
    let params = &args.params;
    let total = params.warmup + params.runs;
    let scratch = temp()?;
    for index in 0..total + usize::from(params.rss) {
        let memory = index == total;
        let stats = scratch.join(format!("{index}.json"));
        let binary = env!("CARGO_BIN_EXE_veryn");
        let mut cmd = if memory {
            let flag = match OS {
                "macos" => "-l",
                "linux" => "-v",
                _ => break,
            };
            let mut cmd = Command::new("/usr/bin/time");
            cmd.args([flag, binary]);
            cmd
        } else {
            Command::new(binary)
        };
        cmd.arg("analyze")
            .arg(dir)
            .args(["--format", "json", "--stats-out"])
            .arg(&stats)
            .stdout(Stdio::null());
        let start = Instant::now();
        let output = match cmd.output() {
            Err(e) if memory && e.kind() == io::ErrorKind::NotFound => break,
            other => other?,
        };
        let ms = (start.elapsed().as_secs_f64() * 10000.0).round() / 10.0;
        let stderr = String::from_utf8_lossy(&output.stderr);
        if memory {
            raw.write_all(&output.stderr)?;
            rss = rss_bytes(OS, &stderr);
        } else {
            let warmup = index < params.warmup;
            let phase = if warmup { "warmup" } else { "timed" };
            writeln!(raw, "{label:?} {phase} {} {ms:.1}", index + 1)?;
            samples.push(Sample { warmup, ms });
        }
        if !output.status.success() {
            return Err(io::Error::other(format!("{}: {stderr}", output.status)));
        }
        let current = counts(&stats)?;
        if expected.is_some_and(|old| old != current) {
            return Err(io::Error::other("counts changed between runs"));
        }
        expected = Some(current);
    }
    let row = expected
        .and_then(|n| aggregate(label, n, &samples, rss))
        .ok_or_else(|| io::Error::other("no timed samples"))?;
    Ok(serde_json::to_string(&Line {
        schema: "verynbench/0",
        metric: "P4",
        harness: "veryn-cli/benches/perf",
        veryn_version: env!("CARGO_PKG_VERSION"),
        commit,
        date,
        machine,
        params,
        results: [row],
        raw: args.raw.as_deref(),
    })?)
}

pub fn execute(args: impl Iterator<Item = String>, stdout: &mut dyn Write) -> ExitCode {
    let Some(mut args) = parse(args) else {
        eprintln!("usage: perf [--runs 1..1000] [--warmup 0..10] [--rss] [--raw PATH] [DIR ...]");
        return ExitCode::from(64);
    };
    let mut raw: Box<dyn Write> = match args.raw.as_ref().map(File::create_new).transpose() {
        Ok(Some(file)) => Box::new(file),
        Ok(None) => Box::new(io::sink()),
        Err(e) => {
            eprintln!("cannot create raw output: {e}");
            return ExitCode::FAILURE;
        }
    };
    let default = args.dirs.is_empty();
    if default {
        args.dirs.push("fixtures".into());
    }
    let mut status = ExitCode::SUCCESS;
    for label in &args.dirs {
        let dir = if default {
            Path::new(metadata::ROOT).join(label)
        } else {
            PathBuf::from(label)
        };
        if let Err(error) =
            measure(&args, label, &dir, &mut raw).and_then(|line| writeln!(stdout, "{line}"))
        {
            eprintln!("{label}: {error}");
            status = ExitCode::FAILURE;
        }
    }
    status
}
