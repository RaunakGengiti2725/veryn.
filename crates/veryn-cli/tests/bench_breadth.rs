use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::process::ExitCode;

#[path = "bench_docs.rs"]
mod bench_docs;
#[path = "../benches/breadth/run.rs"]
mod run;

const MATRIX: &str = include_str!("../../../fixtures/conformance/matrix.tsv");
const STATUSES: [&str; 3] = [
    "all passed",
    "all but stable_loop and loop_rebound",
    "coverage only",
];

fn report() -> (String, Value) {
    let mut out = Vec::new();
    assert_eq!(
        run::execute(["--bench".into()].into_iter(), &mut out),
        ExitCode::SUCCESS
    );
    let text = String::from_utf8(out).unwrap();
    assert_eq!(text.lines().count(), 1);
    let value = serde_json::from_str(&text).unwrap();
    (text, value)
}

#[test]
fn breadth_partitions_every_lane_once() {
    let (_, report) = report();
    let rows = report["results"].as_array().unwrap();
    let expected: BTreeSet<_> = MATRIX
        .lines()
        .skip(1)
        .map_while(|line| line.split_once('\t').map(|(lane, _)| lane))
        .collect();
    let rendered = run::render::render(MATRIX).unwrap();
    let mut seen = BTreeSet::new();
    let (total, groups) = rows.split_last().unwrap();
    assert_eq!(groups.len(), STATUSES.len());
    for (group, status) in groups.iter().zip(STATUSES) {
        assert_eq!(group["status"], status);
        let names = group["names"].as_array().unwrap();
        assert_eq!(group["lanes"], names.len());
        assert!(names.iter().map(|v| v.as_str().unwrap()).is_sorted());
        for name in names {
            let lane = name.as_str().unwrap();
            assert!(seen.insert(lane), "duplicate lane: {lane}");
            assert!(
                rendered.readme.contains(&format!("| {lane} | {status} |")),
                "wrong status: {lane}"
            );
        }
    }
    assert_eq!(seen, expected);
    assert_eq!(total["lanes"], expected.len());
}

#[test]
fn breadth_totals_match_matrix() {
    let (_, report) = report();
    let total = report["results"].as_array().unwrap().last().unwrap();
    for (key, state) in [
        ("passed", "Passed"),
        ("failed", "Failed"),
        ("unsupported", "Unsupported"),
        ("not_run", "NotRun"),
    ] {
        let count = MATRIX
            .lines()
            .filter(|row| row.split('\t').nth(2) == Some(state))
            .count();
        assert_eq!(total[key], count, "{state}");
    }
}

#[test]
fn breadth_line_keys_match_bm0() {
    let (text, report) = report();
    let positions = bench_docs::RESULT_KEYS.map(|key| {
        assert!(report.get(key).is_some());
        text.find(&format!("\"{key}\":")).unwrap()
    });
    assert!(positions.is_sorted());
    assert_eq!(report.as_object().unwrap().len(), positions.len());
    assert_eq!(report["schema"], "verynbench/0");
    assert_eq!(report["metric"], "B1");
    assert_eq!(report["harness"], "veryn-cli/benches/breadth");
    assert_eq!(report["veryn_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(
        report["params"],
        json!({"source":"fixtures/conformance/matrix.tsv"})
    );
    assert!(report["raw"].is_null());
    let (total, groups) = report["results"].as_array().unwrap().split_last().unwrap();
    assert_eq!(total["status"], "total");
    let keys = |row: &Value| {
        row.as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<BTreeSet<_>>()
    };
    for row in groups {
        assert_eq!(
            keys(row),
            ["status", "lanes", "names"].map(String::from).into()
        );
    }
    assert_eq!(
        keys(total),
        [
            "status",
            "lanes",
            "passed",
            "failed",
            "unsupported",
            "not_run"
        ]
        .map(String::from)
        .into()
    );
}

#[test]
fn breadth_bad_matrix_prints_no_line() {
    assert_eq!(
        run::line(run::render::render("wrong header")).unwrap_err(),
        "wrong matrix header"
    );
    let rendered = run::render::render(MATRIX).unwrap();
    for bad in [
        "| broken |",
        "| name | unknown | 0 | 0 | 0 | 1 |",
        "| name | coverage only | 0 | bad | 0 | 1 |",
    ] {
        let first = rendered.readme.lines().nth(4).unwrap();
        assert!(run::group(&rendered.readme.replacen(first, bad, 1)).is_err());
    }
    let mut out = Vec::new();
    assert_eq!(
        run::execute(["--other".into()].into_iter(), &mut out),
        ExitCode::from(64)
    );
    assert!(out.is_empty());
}

#[test]
fn breadth_empty_status_kept() {
    let matrix = "lane\tscenario\tstate\tdetail\none\tcheck\tPassed\t\nlane one: Passed=1 Failed=0 Unsupported=0 NotRun=0\ntotal 1: Passed=1 Failed=0 Unsupported=0 NotRun=0\n";
    let rendered = run::render::render(matrix).unwrap();
    let rows = serde_json::to_value(run::group(&rendered.readme).unwrap()).unwrap();
    for (row, status) in [(&rows[1], STATUSES[1]), (&rows[2], STATUSES[2])] {
        assert_eq!(row, &json!({"status":status,"lanes":0,"names":[]}));
    }
}
