#[path = "bench_docs.rs"]
mod bench_docs;
#[path = "../benches/determinism/run.rs"]
mod run;

use run::{Args, Machine, Observation, Report, Series, Summary};
use serde_json::{Value, json};
use std::fs;

fn obs() -> Observation {
    Observation {
        status: Some(0),
        stdout: b"abcdef".to_vec(),
        stderr: vec![],
        stats: b"{}".to_vec(),
    }
}

fn args(s: &str) -> Args {
    run::parse(s.split_whitespace().map(String::from)).unwrap()
}

fn fixed(options: &Args, results: Vec<Summary>) -> Report<'_> {
    Report::new(
        options,
        None,
        run::rfc3339(0),
        Machine {
            os: "test",
            arch: "test",
            logical_cpus: Some(4),
            load_average: None,
        },
        results,
    )
}

#[test]
fn distinct_counts_identical_runs_as_one() {
    let mut series = Series::new(obs());
    for seed in 1..=4 {
        assert_eq!(series.add(obs(), 1, seed), "same");
    }
    let s = series.finish("fixture".into());
    assert_eq!((s.runs, s.distinct_outputs), (5, 1));
    assert!(s.identical && s.first_difference.is_none());
}

#[test]
fn first_difference_names_field_and_offset() {
    let mut series = Series::new(obs());
    let mut changed = obs();
    changed.stdout.pop();
    series.add(obs(), 1, 1);
    series.add(changed.clone(), 2, 3);
    series.add(changed, 2, 4);
    let mut stats = obs();
    stats.stats.push(0);
    series.add(stats.clone(), 4, 1);
    let s = series.finish("a".into());
    assert_eq!(s.distinct_outputs, 3);
    assert_eq!(
        json!(s.first_difference),
        json!({"threads":2,"seed":3,"field":"stdout","offset":5})
    );
    let mut second = Series::new(obs());
    assert_eq!(second.add(stats, 1, 2), "stats@2");
    assert_eq!(
        second.finish("b".into()).first_difference.unwrap().field,
        "stats"
    );
    let mut stderr = obs();
    stderr.stderr.push(1);
    assert_eq!(obs().compare(&stderr, 1, 1).unwrap().field, "stderr");
}

#[test]
fn status_difference_is_a_difference() {
    let changed = Observation {
        status: Some(2),
        ..obs()
    };
    let diff = obs().compare(&changed, 2, 1).unwrap();
    assert_eq!((diff.field, diff.offset), ("status", None));
}

#[test]
fn failed_or_empty_run_fails() {
    for bad in [
        Observation {
            status: Some(101),
            ..obs()
        },
        Observation {
            stdout: vec![],
            ..obs()
        },
        Observation {
            status: None,
            ..obs()
        },
        Observation {
            stats: vec![],
            ..obs()
        },
    ] {
        assert!(
            bad.validate("fixture", "2", "3")
                .unwrap_err()
                .starts_with("fixture 2 3 ")
        );
    }
    let bad = Observation {
        status: Some(1),
        ..obs()
    };
    assert!(
        bad.validate("fixture", "-", "-")
            .unwrap_err()
            .starts_with("fixture - - ")
    );
}

#[test]
fn args_rejected() {
    for s in [
        "--threads 0",
        "--threads 65",
        "--threads 1,,2",
        "--threads x",
        "--threads",
        "--seeds 0",
        "--seeds 65",
        "--unknown",
        "--raw",
        "--raw --bench",
        "--raw /absolute",
        "/absolute",
    ] {
        assert!(
            run::parse(s.split_whitespace().map(String::from)).is_err(),
            "{s}"
        );
    }
    let defaults = args("--bench");
    assert_eq!(defaults.threads, [1, 2, 4, 10]);
    assert_eq!(defaults.seeds, 8);
    assert!(defaults.dirs.is_empty() && defaults.raw.is_none());
}

fn ordered(line: &str, keys: &[&str]) {
    let positions: Vec<_> = keys
        .iter()
        .map(|k| line.find(&format!("\"{k}\":")).unwrap())
        .collect();
    assert!(positions.windows(2).all(|p| p[0] < p[1]));
}

#[test]
fn determinism_line_keys_match_bm0() {
    let options = args("--threads 1 --seeds 1");
    let results = ["first", "second"].map(|dir| {
        let mut series = Series::new(obs());
        series.add(obs(), 1, 1);
        series.finish(dir.into())
    });
    let line = fixed(&options, results.into()).line();
    let parsed: Value = serde_json::from_str(&line).unwrap();
    ordered(&line, &bench_docs::RESULT_KEYS);
    assert_eq!(parsed.as_object().unwrap().len(), 10);
    assert_eq!(parsed["schema"], "verynbench/0");
    assert_eq!(parsed["metric"], "P3");
    assert_eq!(
        parsed["params"],
        json!({"threads":[1],"seeds":1,"roots":2,"runs_per_root":2})
    );
    assert!(parsed["raw"].is_null());
    for root in ["Users", "private", "home"] {
        assert!(!line.contains(&format!("/{root}/")));
    }
    for result in parsed["results"].as_array().unwrap() {
        assert_eq!(result.as_object().unwrap().len(), 6);
        assert!(result["files"].is_null());
        let start = line.find(&format!("\"dir\":{}", result["dir"])).unwrap();
        ordered(
            line[start..].split('}').next().unwrap(),
            &[
                "dir",
                "files",
                "runs",
                "distinct_outputs",
                "identical",
                "first_difference",
            ],
        );
    }
}

#[test]
fn rfc3339_vectors() {
    assert_eq!(run::rfc3339(0), "1970-01-01T00:00:00Z");
    assert_eq!(run::rfc3339(951782400), "2000-02-29T00:00:00Z");
    assert_eq!(run::rfc3339(1797206400), "2026-12-14T00:00:00Z");
}

fn smoke() -> Args {
    args("--threads 1,2 --seeds 2 ../../fixtures/ts/f03_alt_branch_join")
}

#[test]
fn scratch_paths_differ_even_when_the_clock_stands_still() {
    assert_ne!(run::scratch_path(123), run::scratch_path(123));
}

#[test]
fn parallel_soaks_use_distinct_directories() {
    const WORKERS: usize = 16;
    let options = smoke();
    let start = std::sync::Barrier::new(WORKERS);
    std::thread::scope(|scope| {
        for _ in 0..WORKERS {
            scope.spawn(|| {
                start.wait();
                let report = run::soak(&options).unwrap();
                assert_eq!(report.exit(), 0);
            });
        }
    });
}

#[test]
fn soak_smoke_on_small_fixture() {
    let line = run::soak(&smoke()).unwrap().line();
    let parsed: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        parsed["results"],
        json!([{"dir":"../../fixtures/ts/f03_alt_branch_join","runs":5,"distinct_outputs":1,"identical":true,"files":3,"first_difference":null}])
    );
}

#[test]
fn soak_failed_root_prints_no_line() {
    let missing = "missing-p3-fixture";
    assert!(!std::path::Path::new(missing).exists());
    let options = args(&format!(
        "--threads 1 --seeds 1 ../../fixtures/ts/f03_alt_branch_join {missing}"
    ));
    let result = run::soak(&options);
    assert!(
        result
            .as_ref()
            .is_err_and(|error| error.starts_with(&format!("{missing} - - ")))
    );
    let (status, output) = run::outcome(result);
    assert_eq!(status, 1);
    assert!(output.is_err());
}

#[test]
fn raw_file_lists_every_run() {
    let mut options = smoke();
    let path = format!(
        "p3-test-{}-{}.tsv",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    options.raw = Some(path.clone());
    let result = run::soak(&options);
    let contents = fs::read_to_string(&path).unwrap();
    fs::remove_file(&path).unwrap();
    let line: Value = serde_json::from_str(&result.unwrap().line()).unwrap();
    assert_eq!(line["raw"], path);
    let rows: Vec<_> = contents
        .lines()
        .map(|s| s.split('\t').collect::<Vec<_>>())
        .collect();
    assert_eq!(rows.len(), 5);
    for (row, expected) in rows.iter().zip([
        ["reference", "-", "-"],
        ["run", "1", "1"],
        ["run", "1", "2"],
        ["run", "2", "1"],
        ["run", "2", "2"],
    ]) {
        assert_eq!(row.len(), 9);
        assert_eq!(row[1..4], expected);
        assert_eq!(row[4], "0");
        assert_eq!(row[8], "same");
    }
}

#[test]
fn nondeterminism_exits_one() {
    let options = args("");
    let good = || Series::new(obs()).finish("a".into());
    let mut bad = Series::new(obs());
    bad.add(
        Observation {
            stats: vec![1],
            ..obs()
        },
        1,
        1,
    );
    let ok = run::outcome(Ok(fixed(&options, vec![good()])));
    assert_eq!(ok.0, 0);
    assert!(ok.1.is_ok());
    let drift = run::outcome(Ok(fixed(&options, vec![good(), bad.finish("b".into())])));
    assert_eq!(drift.0, 1);
    assert!(drift.1.is_ok());
    assert_eq!(
        run::outcome(Err("failed".into())),
        (1, Err("failed".into()))
    );
}
