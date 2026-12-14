use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    process::{Command, ExitCode},
};

mod bench_docs;
#[path = "../benches/perf/run.rs"]
mod run;

fn fixture() -> PathBuf {
    let dir = run::temp().unwrap();
    fs::write(dir.join("policy.toml"), "schema_version = 0\n").unwrap();
    for name in ["a.ts", "b.ts"] {
        fs::write(dir.join(name), "export function f() { return 1; }").unwrap();
    }
    dir
}

fn sample(ms: f64) -> run::Sample {
    run::Sample { ms, warmup: false }
}

#[test]
fn nearest_rank_percentiles() {
    for (n, ranks) in [
        (1, [1, 1, 1]),
        (2, [1, 2, 2]),
        (20, [10, 19, 20]),
        (100, [50, 95, 99]),
    ] {
        let times: Vec<_> = (1..=n).rev().map(|n| sample(f64::from(n))).collect();
        let row = run::aggregate("dir", (1, 1, false), &times, None).unwrap();
        assert_eq!([row.p50_ms, row.p95_ms, row.p99_ms], ranks.map(f64::from));
    }
}

#[test]
fn percentiles_of_empty_are_none() {
    assert!(run::aggregate("dir", (0, 0, false), &[], None).is_none());
}

#[test]
fn warmup_excluded_from_first_and_percentiles() {
    let samples = [
        run::Sample {
            warmup: true,
            ms: 500.0,
        },
        sample(2.0),
        sample(1.0),
    ];
    let row = json!(run::aggregate("dir", (1, 2, false), &samples, None));
    assert_eq!(row["first_ms"], 2.0);
    assert_eq!(row["p50_ms"], 1.0);
    assert_eq!(row["p99_ms"], 2.0);
    assert_eq!(row["files_per_second"], 1000.0);
}

#[test]
fn rss_parse_macos() {
    assert_eq!(
        run::rss_bytes("macos", "0.1 real\n  123456  maximum resident set size\n"),
        Some(123456)
    );
    for bad in ["", "other", "-5 maximum resident set size"] {
        assert_eq!(run::rss_bytes("macos", bad), None);
    }
}

#[test]
fn rss_parse_linux() {
    assert_eq!(
        run::rss_bytes("linux", "\tMaximum resident set size (kbytes): 123\n"),
        Some(123 * 1024)
    );
    for bad in ["", "other", "Maximum resident set size (kbytes): -5"] {
        assert_eq!(run::rss_bytes("linux", bad), None);
    }
}

#[test]
fn rss_unavailable_is_null() {
    let text =
        serde_json::to_string(&run::aggregate("dir", (1, 2, false), &[sample(1.0)], None)).unwrap();
    assert!(text.contains(r#""peak_rss_bytes":null,"rss_source":"unavailable""#));
}

#[test]
fn files_per_second_null_not_inf() {
    for (files, ms) in [(0, 1.0), (1, 0.0)] {
        let row = run::aggregate("dir", (files, 0, false), &[sample(ms)], None).unwrap();
        assert!(json!(row)["files_per_second"].is_null());
    }
}

#[test]
fn args_rejected() {
    for args in [
        "--runs 0",
        "--runs 1001",
        "--warmup 11",
        "--unknown",
        "--runs",
        "--raw",
        "--raw --rss",
    ] {
        assert_eq!(
            run::execute(args.split_whitespace().map(String::from), &mut Vec::new()),
            ExitCode::from(64)
        );
    }
}

#[test]
fn utc_dates() {
    for (seconds, date) in [
        (0, "1970-01-01T00:00:00Z"),
        (951782400, "2000-02-29T00:00:00Z"),
        (1797206400, "2026-12-14T00:00:00Z"),
        (86401, "1970-01-02T00:00:01Z"),
    ] {
        assert_eq!(run::metadata::utc(seconds), date);
    }
}

fn output(args: &[&str], status: ExitCode) -> String {
    let mut bytes = Vec::new();
    assert_eq!(
        run::execute(args.iter().map(|s| s.to_string()), &mut bytes),
        status
    );
    let text = String::from_utf8(bytes).unwrap();
    assert_eq!(text.lines().count(), 1);
    text
}

#[test]
fn perf_smoke_on_small_fixture() {
    let dir = fixture();
    let stats = run::temp().unwrap().join("stats.json");
    let reference = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("analyze")
        .arg(&dir)
        .args(["--format", "json", "--stats-out"])
        .arg(&stats)
        .output()
        .unwrap();
    assert!(reference.status.success());
    let reference: Value = serde_json::from_slice(&fs::read(stats).unwrap()).unwrap();
    let line = output(
        &[
            "--runs",
            "2",
            "--warmup",
            "0",
            dir.to_str().unwrap(),
            "--bench",
        ],
        ExitCode::SUCCESS,
    );
    let v: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["schema"], "verynbench/0");
    assert_eq!(v["metric"], "P4");
    assert_eq!(v["params"], json!({"runs":2,"warmup":0,"rss":false}));
    assert_eq!(v["raw"], Value::Null);
    let row = &v["results"][0];
    assert_eq!(row["deep"], !reference["deep"].is_null());
    assert_eq!(row["deep"], true);
    for key in ["files", "functions"] {
        assert_eq!(row[key], reference["discovery"][key]);
    }
    let times =
        ["min_ms", "p50_ms", "p95_ms", "p99_ms", "max_ms"].map(|key| row[key].as_f64().unwrap());
    assert!(times.is_sorted());
}

#[test]
fn failed_directory_does_not_hide_later_results() {
    let dir = run::temp().unwrap();
    fs::write(dir.join("a.ts"), "export const a = 1;").unwrap();
    let text = output(
        &[
            "--runs",
            "1",
            "--warmup",
            "0",
            dir.join("missing").to_str().unwrap(),
            dir.to_str().unwrap(),
        ],
        ExitCode::FAILURE,
    );
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["results"][0]["dir"], dir.to_str().unwrap());
    assert_eq!(v["results"][0]["deep"], false);
}

#[test]
fn raw_file_lists_every_sample() {
    let dir = fixture();
    let path = run::temp().unwrap().join("samples.txt");
    let line = output(
        &[
            "--runs",
            "2",
            "--warmup",
            "1",
            "--raw",
            path.to_str().unwrap(),
            dir.to_str().unwrap(),
        ],
        ExitCode::SUCCESS,
    );
    let v: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["raw"], path.to_str().unwrap());
    let text = fs::read_to_string(path).unwrap();
    let phases: Vec<_> = text
        .lines()
        .map(|s| s.split_whitespace().rev().nth(2).unwrap())
        .collect();
    assert_eq!(phases, ["warmup", "timed", "timed"]);
}

#[test]
fn perf_line_keys_match_bm0() {
    let dir = fixture();
    let line = output(
        &["--runs", "1", "--warmup", "0", dir.to_str().unwrap()],
        ExitCode::SUCCESS,
    );
    // Read map entries in wire order, before serde_json::Value sorts them.
    struct Keys;
    impl<'de> serde::de::Visitor<'de> for Keys {
        type Value = Vec<String>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("an object")
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(
            self,
            mut map: M,
        ) -> Result<Self::Value, M::Error> {
            let mut keys = vec![];
            while let Some((key, _)) = map.next_entry::<String, serde::de::IgnoredAny>()? {
                keys.push(key);
            }
            Ok(keys)
        }
    }
    let keys = |s: &str| {
        serde::Deserializer::deserialize_map(&mut serde_json::Deserializer::from_str(s), Keys)
            .unwrap()
    };
    assert_eq!(keys(&line), bench_docs::RESULT_KEYS);
    assert_eq!(
        keys(line.split_once("\"results\":[").unwrap().1),
        [
            "dir",
            "files",
            "functions",
            "deep",
            "first_ms",
            "p50_ms",
            "p95_ms",
            "p99_ms",
            "min_ms",
            "max_ms",
            "files_per_second",
            "peak_rss_bytes",
            "rss_source"
        ]
    );
}
