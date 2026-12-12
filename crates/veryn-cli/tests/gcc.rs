//! Compare the editor stream with a separate cold JSON invocation.
use serde_json::Value;
use std::process::{Command, Output};

const BASIC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/basic");
const CP01: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/ts/cp01_workspace_family"
);

fn run(root: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_veryn"))
        .args(["analyze", root])
        .args(args)
        .output()
        .unwrap()
}

fn document(root: &str, args: &[&str]) -> String {
    let out = run(root, args);
    assert_eq!(out.status.code(), Some(0), "{:?}", out.stderr);
    assert!(out.stderr.is_empty());
    String::from_utf8(out.stdout).unwrap()
}

fn check(root: &str) -> String {
    let json = document(root, &["--format", "json"]);
    let report: Value = serde_json::from_str(&json).unwrap();
    let gcc = document(root, &["--format", "gcc"]);
    assert_eq!(gcc, document(root, &["--format=gcc"]));
    let mut lines = gcc.strip_suffix('\n').unwrap().split('\n');
    let coverage = lines.next_back().unwrap();
    let mut next = |at: &Value, severity: &str, message: &str| {
        let line = lines.next().unwrap();
        let (location, diagnostic) = line.split_once(": ").unwrap();
        assert_eq!(location, at.as_str().unwrap());
        assert_eq!(diagnostic, format!("{severity}: veryn {message}"));
    };
    let rows = |v: &Value| v.as_array().unwrap().len();
    for task in report["obligations"].as_array().unwrap() {
        let state = &task["state"];
        let class = if let Some(causes) = state["Unknown"].as_array() {
            let names: Vec<_> = causes.iter().map(|c| c.as_str().unwrap()).collect();
            format!("Unknown({})", names.join(","))
        } else {
            state["Resolved"].as_str().unwrap().to_owned()
        };
        let severity = if class == "EstablishedUnderModel" {
            "note"
        } else {
            "warning"
        };
        let id = task["id"].as_str().unwrap();
        next(&task["site"]["at"], severity, &format!("{class} id={id}"));
    }
    for observation in report["unknowns"].as_array().unwrap() {
        if !observation["at"].is_null() {
            let cause = observation["cause"].as_str().unwrap();
            next(
                &observation["at"],
                "warning",
                &format!("UnknownObservation({cause})"),
            );
        }
    }
    let inv = &report["coverage"];
    for sink in inv["unmodeled_sinks"].as_array().unwrap() {
        next(&sink["at"], "warning", "UnmodeledSink");
    }
    assert_eq!(lines.next(), None);
    let partial = report["functions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["coverage"] == "Partial")
        .count();
    assert_eq!(
        coverage,
        format!(
            "veryn: note: coverage files={} skipped={} excluded_dirs={} partial={} unknown_functions={} unknown_observations={} unmodeled_sinks={} obligations={}",
            rows(&inv["files"]),
            rows(&inv["skipped_files"]),
            rows(&inv["excluded_dirs"]),
            partial,
            rows(&inv["unknown_functions"]),
            rows(&report["unknowns"]),
            rows(&inv["unmodeled_sinks"]),
            rows(&report["obligations"])
        )
    );
    gcc
}

#[test]
fn gcc_matches_cold_json() {
    for root in [BASIC, CP01] {
        let formats: &[&[&str]] = &[
            &["--format", "json"],
            &["--format", "json", "--pretty"],
            &["--format", "summary"],
            &["--format", "summary", "--pretty"],
        ];
        let before = || {
            formats
                .iter()
                .map(|args| document(root, args))
                .collect::<Vec<_>>()
        };
        let original = before();
        let gcc = check(root);
        assert_eq!(original, before());
        assert_eq!(original[0], document(root, &["--format=json"]));
        assert_eq!(original[1], document(root, &["--format=json", "--pretty"]));
        if root == CP01 {
            for text in [
                "27:9: warning: veryn Unknown(DynamicCall) id=",
                "12:9: note: veryn EstablishedUnderModel id=",
                "20:9: warning: veryn StaticCandidate id=",
                "26:9: warning: veryn UnknownObservation(DynamicCall)",
            ] {
                assert!(gcc.contains(&format!("src/workspace.ts:{text}")));
            }
        }
    }
}

#[test]
fn gcc_coverage_gaps() {
    let fixture = |name| {
        check(&format!(
            "{}/../../fixtures/ts/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
    };
    let parse = fixture("u_parse_error_fatal");
    assert_eq!(parse.lines().count(), 1);
    assert!(parse.ends_with("unknown_observations=1 unmodeled_sinks=0 obligations=0\n"));
    let sink = fixture("coverage_unlisted");
    assert!(sink.starts_with("src/workspace.ts:4:9: warning: veryn UnmodeledSink\n"));
    assert!(sink.ends_with("unmodeled_sinks=1 obligations=0\n"));
    assert!(
        fixture("u_unmodeled_decorator").contains("unknown_functions=1 unknown_observations=1")
    );
}

#[test]
fn gcc_flag_errors() {
    let invalid: &[&[&str]] = &[
        &["--format"],
        &["--format="],
        &["--format", ""],
        &["--format=xml"],
        &["--format=gcc="],
        &["--format==gcc"],
        &["--format", "GCC"],
        &["--format=gcc", "--pretty"],
        &["--format", "gcc", "--pretty"],
        &["--format=gcc", "--format=json"],
        &["--format", "json", "--format=gcc"],
        &["--format=gcc", "--format", "gcc"],
        &["--format=gcc", "--threads", "0"],
        &["--format=gcc", "--debug-shuffle-input", "-1"],
        &["--threads", "2", "--format=gcc"],
    ];
    for args in invalid {
        let out = run(BASIC, args);
        assert_eq!(out.status.code(), Some(64), "{args:?}");
        assert!(out.stdout.is_empty());
        let usage = String::from_utf8(out.stderr).unwrap();
        assert!(usage.contains("gcc") && !usage.contains("debug-shuffle"));
    }
    let missing = run(&format!("{BASIC}/absent"), &["--format=gcc"]);
    assert_eq!(missing.status.code(), Some(1));
    assert!(missing.stdout.is_empty());
}

#[test]
fn gcc_order() {
    let expected = document(CP01, &["--format=gcc"]);
    for width in ["1", "2"] {
        for seed in ["0", "7"] {
            assert_eq!(
                expected,
                document(
                    CP01,
                    &[
                        "--format",
                        "gcc",
                        "--threads",
                        width,
                        "--debug-shuffle-input",
                        seed
                    ]
                )
            );
        }
    }
}
