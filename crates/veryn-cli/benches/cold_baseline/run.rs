use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

pub struct Args {
    pub runs: usize,
    pub threads: Option<usize>,
    pub dirs: Vec<PathBuf>,
}

pub fn parse(mut args: impl Iterator<Item = String>) -> Result<Args, ()> {
    let mut runs = 5;
    let mut threads = None;
    let mut dirs = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bench" => {}
            "--runs" | "--threads" => {
                let n = args.next().ok_or(())?.parse().map_err(|_| ())?;
                match arg.as_str() {
                    "--runs" if (1..=100).contains(&n) => runs = n,
                    "--threads" => threads = Some(n),
                    _ => return Err(()),
                }
            }
            flag if flag.starts_with('-') => return Err(()),
            _ => dirs.push(PathBuf::from(arg)),
        }
    }
    if dirs.is_empty() {
        dirs.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures"));
    }
    Ok(Args {
        runs,
        threads,
        dirs,
    })
}

pub fn temp() -> io::Result<PathBuf> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("cold-{}-{id}", std::process::id()));
        match fs::create_dir(&dir) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            result => return result.map(|_| dir),
        }
    }
}

#[derive(PartialEq)]
pub struct Counts {
    pub files: u64,
    pub functions: u64,
    pub deep: Option<Deep>,
}

#[derive(Deserialize, PartialEq)]
pub struct Deep {
    obligations: u64,
    unknown_functions: u64,
}

fn read_counts(path: &Path) -> Result<Counts, String> {
    let data = fs::read(path).map_err(|e| format!("cannot read stats: {e}"))?;
    let stats: serde_json::Value = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
    if stats["schema"] != "veryn-stats/1" {
        return Err("unexpected stats schema".into());
    }
    let discovery = &stats["discovery"];
    Ok(Counts {
        files: discovery["files"].as_u64().ok_or("invalid file count")?,
        functions: discovery["functions"]
            .as_u64()
            .ok_or("invalid function count")?,
        deep: serde_json::from_value(stats.get("deep").ok_or("missing deep stats")?.clone())
            .map_err(|e| e.to_string())?,
    })
}

pub fn measure(
    binary: &str,
    dir: &Path,
    runs: usize,
    threads: Option<usize>,
) -> Result<String, String> {
    if !dir.is_dir() {
        return Err(format!("not a directory: {}", dir.display()));
    }
    let mut times = Vec::new();
    let mut counts = None;
    for _ in 0..runs {
        let stats = temp().map_err(|e| e.to_string())?.join("stats.json");
        let mut cmd = Command::new(binary);
        cmd.arg("analyze")
            .arg(dir)
            .args(["--format", "json", "--stats-out"])
            .arg(&stats);
        if let Some(n) = threads {
            cmd.arg("--threads").arg(n.to_string());
        }
        let start = Instant::now();
        let output = cmd.output().map_err(|e| e.to_string())?;
        times.push(start.elapsed());
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "{}: {}",
                output.status,
                stderr.lines().next().unwrap_or_default()
            ));
        }
        let current = read_counts(&stats)?;
        if counts.as_ref().is_some_and(|old| old != &current) {
            return Err("counts changed between runs".into());
        }
        counts = Some(current);
    }
    render(dir, threads, counts.ok_or("no runs")?, &mut times)
}

// The only nested object is wall_ms. Keep trailing zeroes in its three measurements.
#[derive(Default)]
struct Precision {
    depth: usize,
}

impl serde_json::ser::Formatter for Precision {
    fn begin_object<W: io::Write + ?Sized>(&mut self, writer: &mut W) -> io::Result<()> {
        self.depth += 1;
        writer.write_all(b"{")
    }

    fn end_object<W: io::Write + ?Sized>(&mut self, writer: &mut W) -> io::Result<()> {
        self.depth -= 1;
        writer.write_all(b"}")
    }

    fn write_f64<W: io::Write + ?Sized>(&mut self, writer: &mut W, value: f64) -> io::Result<()> {
        let digits = if self.depth == 1 { 1 } else { 3 };
        write!(writer, "{value:.digits$}")
    }
}

pub fn throughput(files: u64, median: f64) -> Option<f64> {
    (files != 0 && median != 0.0).then(|| files as f64 / median)
}

pub fn render(
    dir: &Path,
    threads: Option<usize>,
    counts: Counts,
    times: &mut [Duration],
) -> Result<String, String> {
    times.sort_unstable();
    let runs = times.len();
    let mid = runs / 2;
    let median = times[(runs - 1) / 2]
        .as_secs_f64()
        .midpoint(times[mid].as_secs_f64());
    let summary = serde_json::json!({
        "dir": dir,
        "files": counts.files,
        "files_per_second": throughput(counts.files, median),
        "functions": counts.functions,
        "obligations": counts.deep.as_ref().map(|d| d.obligations),
        "runs": runs,
        "schema": "veryn-cold-baseline/1",
        "threads": threads,
        "unknown_functions": counts.deep.as_ref().map(|d| d.unknown_functions),
        "wall_ms": {
            "max": times[runs - 1].as_secs_f64() * 1000.0,
            "median": median * 1000.0,
            "min": times[0].as_secs_f64() * 1000.0,
        }
    });
    let mut bytes = Vec::new();
    summary
        .serialize(&mut serde_json::Serializer::with_formatter(
            &mut bytes,
            Precision::default(),
        ))
        .map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|e| e.to_string())
}
