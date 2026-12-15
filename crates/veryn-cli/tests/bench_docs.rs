use std::{fs, path::Path};

pub const RESULT_KEYS: [&str; 10] = [
    "schema",
    "metric",
    "harness",
    "veryn_version",
    "commit",
    "date",
    "machine",
    "params",
    "results",
    "raw",
];

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn document() -> String {
    fs::read_to_string(root().join("benchmarks/README.md")).unwrap()
}

fn section<'a>(doc: &'a str, heading: &str) -> &'a str {
    let (_, body) = doc
        .split_once(&format!("## {heading}\n"))
        .unwrap_or_else(|| panic!("missing section: {heading}"));
    body.split("\n## ").next().unwrap().trim()
}

fn first_column(table: &str) -> Vec<&str> {
    let mut rows = table.lines().map(str::trim).filter(|s| s.starts_with('|'));
    rows.next().expect("missing table header");
    let separator = rows.next().expect("missing table separator");
    assert!(separator.contains("---") && separator.chars().all(|c| "| -:".contains(c)));
    rows.map(|line| line.split('|').nth(1).unwrap().trim().trim_matches('`'))
        .collect()
}

#[test]
fn benchmarks_doc_has_sections_in_order() {
    let doc = document();
    let headings: Vec<_> = doc.lines().filter_map(|s| s.strip_prefix("## ")).collect();
    assert_eq!(
        headings,
        [
            "What VerynBench measures",
            "Metrics",
            "Tracks",
            "Rules",
            "Results format",
            "Running the S1 and S2 harness",
            "Running the P4 harness",
            "Running the F5 harness",
            "Running the B2 harness",
            "Measured results",
            "Limits",
        ]
    );
}

#[test]
fn benchmarks_doc_metric_ids() {
    let doc = document();
    assert_eq!(
        first_column(section(&doc, "Metrics")),
        ["S1", "S2", "P1", "P2", "P3", "E1", "P4", "B1", "F5", "B2"]
    );
}

#[test]
fn benchmarks_doc_results_format_keys() {
    let doc = document();
    assert_eq!(first_column(section(&doc, "Results format")), RESULT_KEYS);
}

#[test]
fn benchmarks_doc_has_no_unmeasured_results() {
    let doc = document();
    let block = section(&doc, "Measured results")
        .strip_prefix("<!-- veryn:bench:begin -->\n")
        .and_then(|s| s.strip_suffix("\n<!-- veryn:bench:end -->"))
        .expect("the measured results section must contain only the generated block");
    assert!(!block.trim().is_empty() && !block.contains("<!-- veryn:bench:"));
}

#[test]
fn benchmarks_doc_cites_only_existing_harnesses() {
    const BENCH: &str = "crates/veryn-cli/benches/cold_baseline.rs";
    const GUIDE: &str = "docs/cold-baseline.md";
    const NONE: &str = "harness: none yet";
    let doc = document();
    let metrics = section(&doc, "Metrics");
    let status = metrics
        .lines()
        .find(|line| line.split('|').nth(1).is_some_and(|id| id.trim() == "P4"))
        .and_then(|row| row.split('|').nth(5))
        .expect("missing P4 status")
        .trim();
    if root().join(BENCH).is_file() {
        assert_ne!(status, NONE);
        for path in [BENCH, GUIDE] {
            assert!(status.contains(&format!("`{path}`")), "P4 must cite {path}");
        }
    } else {
        assert_eq!(status, NONE);
    }
    for path in metrics.split('`').skip(1).step_by(2) {
        if path.starts_with("crates/") || path.starts_with("docs/") {
            assert!(
                root().join(path).is_file(),
                "missing benchmark reference: {path}"
            );
        }
    }
}
