use serde_json::{Value, json};
use std::{fs, path::Path, process::Command, time::Duration};

#[path = "../benches/cold_baseline/run.rs"]
mod run;

const BINARY: &str = env!("CARGO_BIN_EXE_veryn");
const F03: &str = "../../fixtures/ts/f03_alt_branch_join";

fn summary(dir: &Path, runs: usize) -> Value {
    let line = run::measure(BINARY, dir, runs, Some(1)).unwrap();
    serde_json::from_str(&line).unwrap()
}

fn compare_stats(dir: &Path) -> Value {
    let path = run::temp().unwrap().join("reference.json");
    let output = Command::new(BINARY)
        .arg("analyze")
        .arg(dir)
        .args(["--format", "json", "--threads", "1", "--stats-out"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let stats: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let line = summary(dir, 1);
    for key in ["files", "functions"] {
        assert_eq!(line.get(key).unwrap(), &stats["discovery"][key]);
    }
    for key in ["obligations", "unknown_functions"] {
        assert_eq!(line.get(key).unwrap(), &stats["deep"][key]);
    }
    line
}

#[test]
fn counts_match_the_stats_file_on_f03() {
    let line = summary(Path::new(F03), 2);
    assert_eq!(line["files"], 3);
    assert_eq!(line["functions"], 6);
    assert_eq!(line["obligations"], 1);
    assert_eq!(line["unknown_functions"], 0);
    assert_eq!(line["runs"], 2);
    assert_eq!(line["threads"], 1);
    let [min, median, max] = ["min", "median", "max"].map(|key| {
        let n = line["wall_ms"][key].as_f64().unwrap();
        assert!(n.is_finite() && n >= 0.0);
        n
    });
    assert!(min <= median && median <= max);
}

#[test]
fn counts_match_the_stats_file_on_mixed() {
    compare_stats(Path::new("../../fixtures/universal/mixed"));
}

#[test]
fn missing_dir_is_an_error() {
    let parent = run::temp().unwrap();
    let missing = parent.join("absent");
    let error = run::measure(BINARY, &missing, 1, None).unwrap_err();
    assert!(error.contains(&missing.display().to_string()));
    assert!(error.starts_with("not a directory"));
    assert_eq!(fs::read_dir(parent).unwrap().count(), 0);
}

#[test]
fn file_instead_of_dir_is_an_error() {
    let file = run::temp().unwrap().join("file");
    fs::write(&file, "").unwrap();
    assert!(
        run::measure(BINARY, &file, 1, None)
            .unwrap_err()
            .contains(&file.display().to_string())
    );
}

#[test]
fn cli_failure_is_an_error_not_a_summary() {
    let error = run::measure(BINARY, Path::new(F03), 1, Some(0)).unwrap_err();
    assert!(
        error.contains("64") && error.contains("usage: veryn analyze"),
        "{error}"
    );
    assert_eq!(error.lines().count(), 1);
}

#[test]
fn empty_source_dir_reports_null_rate() {
    let dir = run::temp().unwrap();
    fs::write(dir.join("README.md"), "No sources.").unwrap();
    let line = compare_stats(&dir);
    assert_eq!(line["files"], 0);
    for key in ["files_per_second", "obligations", "unknown_functions"] {
        assert_eq!(line.get(key), Some(&Value::Null));
    }
}

#[test]
fn args_reject_bad_runs_and_unknown_flags() {
    let parse = |s: &str| run::parse(s.split_whitespace().map(str::to_owned));
    for bad in [
        "--runs 0",
        "--runs 101",
        "--runs x",
        "--runs",
        "--frobnicate",
        "--threads",
        "--threads x",
    ] {
        assert!(parse(bad).is_err(), "{bad}");
    }
    let args = parse("--bench").unwrap();
    assert_eq!(args.runs, 5);
    assert_eq!(args.threads, None);
    assert_eq!(
        args.dirs,
        [Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")]
    );
    let args = parse("--runs 100 --threads 2 a b --bench").unwrap();
    assert_eq!(args.runs, 100);
    assert_eq!(args.threads, Some(2));
    assert_eq!(args.dirs, [Path::new("a"), Path::new("b")]);
}

#[test]
fn summary_line_is_canonical_json() {
    let counts = run::Counts {
        files: 3,
        functions: 6,
        deep: Some(serde_json::from_value(json!({"obligations":1,"unknown_functions":0})).unwrap()),
    };
    let line = run::render(
        Path::new("a"),
        Some(2),
        counts,
        &mut [30, 10, 40, 20].map(Duration::from_millis),
    )
    .unwrap();
    assert_eq!(
        line,
        r#"{"dir":"a","files":3,"files_per_second":120.0,"functions":6,"obligations":1,"runs":4,"schema":"veryn-cold-baseline/1","threads":2,"unknown_functions":0,"wall_ms":{"max":40.000,"median":25.000,"min":10.000}}"#
    );
    serde_json::from_str::<Value>(&line).unwrap();
    let counts = run::Counts {
        files: 0,
        functions: 0,
        deep: None,
    };
    let line = run::render(Path::new("b"), None, counts, &mut [Duration::ZERO]).unwrap();
    assert_eq!(
        line,
        r#"{"dir":"b","files":0,"files_per_second":null,"functions":0,"obligations":null,"runs":1,"schema":"veryn-cold-baseline/1","threads":null,"unknown_functions":null,"wall_ms":{"max":0.000,"median":0.000,"min":0.000}}"#
    );
    serde_json::from_str::<Value>(&line).unwrap();
    assert_eq!(run::throughput(1, 0.0), None);
    assert_eq!(run::throughput(0, 1.0), None);
}
