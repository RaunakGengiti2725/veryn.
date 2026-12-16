use serde::Serialize;
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

pub struct Args {
    pub threads: Vec<u8>,
    pub seeds: u8,
    pub dirs: Vec<String>,
    pub raw: Option<String>,
}

fn number(s: &str) -> Result<u8, ()> {
    let n = s.parse().map_err(|_| ())?;
    (1..=64).contains(&n).then_some(n).ok_or(())
}

fn relative(s: String) -> Result<String, ()> {
    if s.is_empty()
        || s.starts_with('-')
        || Path::new(&s).is_absolute()
        || s.contains(['\t', '\n', '\r'])
    {
        return Err(());
    }
    Ok(s)
}

pub fn parse(mut args: impl Iterator<Item = String>) -> Result<Args, ()> {
    let mut options = Args {
        threads: vec![1, 2, 4, 10],
        seeds: 8,
        dirs: vec![],
        raw: None,
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bench" => (),
            "--threads" => {
                options.threads = args
                    .next()
                    .ok_or(())?
                    .split(',')
                    .map(number)
                    .collect::<Result<_, _>>()?
            }
            "--seeds" => options.seeds = number(&args.next().ok_or(())?)?,
            "--raw" => options.raw = Some(relative(args.next().ok_or(())?)?),
            _ => options.dirs.push(relative(arg)?),
        }
    }
    Ok(options)
}

fn roots(args: &Args) -> io::Result<Vec<(String, PathBuf)>> {
    if !args.dirs.is_empty() {
        return Ok(args
            .dirs
            .iter()
            .map(|d| (d.clone(), PathBuf::from(d)))
            .collect());
    }
    let mut dirs = vec![];
    for family in ["fixtures/ts", "fixtures/conformance", "fixtures/universal"] {
        for entry in fs::read_dir(Path::new(ROOT).join(family))? {
            let entry = entry?;
            if entry.path().is_dir() {
                dirs.push((
                    format!("{family}/{}", entry.file_name().to_string_lossy()),
                    entry.path(),
                ));
            }
        }
    }
    dirs.sort();
    if dirs.is_empty() {
        return Err(io::Error::other("no fixture roots"));
    }
    Ok(dirs)
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Observation {
    pub status: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stats: Vec<u8>,
}

#[derive(Debug, Serialize)]
pub struct Difference {
    pub threads: u8,
    pub seed: u8,
    pub field: &'static str,
    pub offset: Option<usize>,
}

impl Observation {
    pub fn validate(&self, dir: &str, threads: &str, seed: &str) -> Result<(), String> {
        let reason = if self.status != Some(0) {
            format!("exit status {:?}", self.status)
        } else if self.stdout.is_empty() {
            "empty stdout".into()
        } else if self.stats.is_empty() {
            "empty stats".into()
        } else {
            return Ok(());
        };
        Err(format!("{dir} {threads} {seed} {reason}"))
    }

    pub fn compare(&self, other: &Self, threads: u8, seed: u8) -> Option<Difference> {
        if self.status != other.status {
            return Some(Difference {
                threads,
                seed,
                field: "status",
                offset: None,
            });
        }
        for (field, a, b) in [
            ("stdout", &self.stdout, &other.stdout),
            ("stderr", &self.stderr, &other.stderr),
            ("stats", &self.stats, &other.stats),
        ] {
            if a != b {
                let offset = a.iter().zip(b).take_while(|(x, y)| x == y).count();
                return Some(Difference {
                    threads,
                    seed,
                    field,
                    offset: Some(offset),
                });
            }
        }
        None
    }
}

// Serialize structs directly: converting through a JSON map would reorder keys.
#[derive(Serialize)]
pub struct Summary {
    pub dir: String,
    pub files: Option<u64>,
    pub runs: usize,
    pub distinct_outputs: usize,
    pub identical: bool,
    pub first_difference: Option<Difference>,
}

pub struct Series {
    reference: Observation,
    others: BTreeSet<Observation>,
    runs: usize,
    first: Option<Difference>,
}

impl Series {
    pub fn new(reference: Observation) -> Self {
        Self {
            reference,
            others: BTreeSet::new(),
            runs: 1,
            first: None,
        }
    }

    pub fn add(&mut self, obs: Observation, threads: u8, seed: u8) -> String {
        self.runs += 1;
        let Some(diff) = self.reference.compare(&obs, threads, seed) else {
            return "same".into();
        };
        let tag = format!(
            "{}@{}",
            diff.field,
            diff.offset.map_or_else(|| "-".into(), |n| n.to_string())
        );
        self.first.get_or_insert(diff);
        self.others.insert(obs);
        tag
    }

    pub fn finish(self, dir: String) -> Summary {
        let files = serde_json::from_slice::<serde_json::Value>(&self.reference.stdout)
            .ok()
            .and_then(|report| {
                let files = &report["coverage"]["files"];
                files
                    .as_u64()
                    .or_else(|| files.as_array().map(|paths| paths.len() as u64))
            });
        Summary {
            dir,
            files,
            runs: self.runs,
            distinct_outputs: 1 + self.others.len(),
            identical: self.others.is_empty(),
            first_difference: self.first,
        }
    }
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn observe(path: &Path, stats: &Path, variant: Option<(u8, u8)>) -> io::Result<Observation> {
    if stats.try_exists()? {
        return Err(io::Error::other("stats path already exists"));
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_veryn"));
    cmd.arg("analyze").arg(path).args(["--format", "json"]);
    if let Some((threads, seed)) = variant {
        cmd.arg("--threads")
            .arg(threads.to_string())
            .arg("--debug-shuffle-input")
            .arg(seed.to_string());
    }
    let out = cmd.arg("--stats-out").arg(stats).output()?;
    let stats = match fs::read(stats) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => vec![],
        other => other?,
    };
    Ok(Observation {
        status: out.status.code(),
        stdout: out.stdout,
        stderr: out.stderr,
        stats,
    })
}

fn measure(
    args: &Args,
    dir: String,
    path: &Path,
    scratch: &Scratch,
    index: usize,
    raw: &mut Option<File>,
) -> Result<Summary, String> {
    let mut series = None;
    let runs = args
        .threads
        .iter()
        .flat_map(|&t| (1..=args.seeds).map(move |s| Some((t, s))));
    for (i, variant) in std::iter::once(None).chain(runs).enumerate() {
        let (kind, t, s) = match variant {
            None => ("reference", "-".to_string(), "-".to_string()),
            Some((t, s)) => ("run", t.to_string(), s.to_string()),
        };
        let context = |e: io::Error| format!("{dir} {t} {s} {e}");
        let stats = scratch.0.join(format!("{index}-{i}"));
        let obs = observe(path, &stats, variant).map_err(context)?;
        obs.validate(&dir, &t, &s)?;
        let sizes = (obs.stdout.len(), obs.stderr.len(), obs.stats.len());
        let tag = match variant {
            None => {
                series = Some(Series::new(obs));
                "same".to_string()
            }
            Some((t, s)) => series.as_mut().expect("reference first").add(obs, t, s),
        };
        if let Some(file) = raw {
            writeln!(
                file,
                "{dir}\t{kind}\t{t}\t{s}\t0\t{}\t{}\t{}\t{tag}",
                sizes.0, sizes.1, sizes.2
            )
            .map_err(context)?;
        }
    }
    Ok(series.expect("reference first").finish(dir))
}

fn commit() -> Option<String> {
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(["-C", ROOT])
            .args(args)
            .output()
            .ok()?;
        out.status.success().then_some(out.stdout)
    };
    let mut head = String::from_utf8(git(&["rev-parse", "HEAD"])?)
        .ok()?
        .trim()
        .to_owned();
    if head.len() != 40 || !head.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    if !git(&["status", "--porcelain"])?.is_empty() {
        head.push_str("+dirty");
    }
    Some(head)
}

pub fn rfc3339(seconds: u64) -> String {
    // March-based Gregorian eras keep leap days at the end of the year.
    let days = seconds / 86400 + 719468;
    let era = days / 146097;
    let day = days % 146097;
    let year = (day - day / 1460 + day / 36524 - day / 146096) / 365;
    let ordinal = day - (365 * year + year / 4 - year / 100);
    let m = (5 * ordinal + 2) / 153;
    let d = ordinal - (153 * m + 2) / 5 + 1;
    let month = (m + 2) % 12 + 1;
    let y = year + 400 * era + u64::from(month <= 2);
    format!(
        "{y:04}-{month:02}-{d:02}T{:02}:{:02}:{:02}Z",
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}

fn load_average() -> Option<f64> {
    let text = match std::env::consts::OS {
        "linux" => fs::read_to_string("/proc/loadavg").ok()?,
        "macos" => {
            let out = Command::new("/usr/sbin/sysctl")
                .args(["-n", "vm.loadavg"])
                .output()
                .ok()?;
            if !out.status.success() {
                return None;
            }
            String::from_utf8(out.stdout).ok()?
        }
        _ => return None,
    };
    text.trim_start_matches('{')
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

#[derive(Serialize)]
pub struct Machine {
    pub os: &'static str,
    pub arch: &'static str,
    pub logical_cpus: Option<usize>,
    pub load_average: Option<f64>,
}

#[derive(Serialize)]
struct Params<'a> {
    threads: &'a [u8],
    seeds: u8,
    roots: usize,
    runs_per_root: usize,
}

#[derive(Serialize)]
pub struct Report<'a> {
    schema: &'static str,
    metric: &'static str,
    harness: &'static str,
    veryn_version: &'static str,
    commit: Option<String>,
    date: String,
    machine: Machine,
    params: Params<'a>,
    results: Vec<Summary>,
    raw: Option<&'a str>,
}

impl<'a> Report<'a> {
    pub fn new(
        args: &'a Args,
        commit: Option<String>,
        date: String,
        machine: Machine,
        results: Vec<Summary>,
    ) -> Self {
        Self {
            schema: "verynbench/0",
            metric: "P3",
            harness: "veryn-cli/benches/determinism",
            veryn_version: env!("CARGO_PKG_VERSION"),
            commit,
            date,
            machine,
            params: Params {
                threads: &args.threads,
                seeds: args.seeds,
                roots: results.len(),
                runs_per_root: 1 + args.threads.len() * usize::from(args.seeds),
            },
            results,
            raw: args.raw.as_deref(),
        }
    }

    pub fn line(&self) -> String {
        serde_json::to_string(self).expect("serializable benchmark report")
    }

    pub fn exit(&self) -> u8 {
        u8::from(self.results.iter().any(|r| r.distinct_outputs > 1))
    }
}

pub fn outcome(result: Result<Report<'_>, String>) -> (u8, Result<String, String>) {
    match result {
        Ok(report) => (report.exit(), Ok(report.line())),
        Err(error) => (1, Err(error)),
    }
}

pub(super) fn scratch_path(nanos: u128) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "veryn-p3-{}-{nanos}-{sequence}",
        std::process::id()
    ))
}

pub fn soak(args: &Args) -> Result<Report<'_>, String> {
    let start = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?;
    let date = rfc3339(start.as_secs());
    let commit = commit();
    let machine = Machine {
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        logical_cpus: std::thread::available_parallelism().ok().map(usize::from),
        load_average: load_average(),
    };
    let dirs = roots(args).map_err(|e| e.to_string())?;
    let tmp = scratch_path(start.as_nanos());
    fs::create_dir(&tmp).map_err(|e| e.to_string())?;
    let scratch = Scratch(tmp);
    let mut raw = args
        .raw
        .as_ref()
        .map(File::create)
        .transpose()
        .map_err(|e| format!("raw: {e}"))?;
    let mut results = Vec::new();
    for (i, (dir, path)) in dirs.into_iter().enumerate() {
        results.push(measure(args, dir, &path, &scratch, i, &mut raw)?);
    }
    Ok(Report::new(args, commit, date, machine, results))
}
