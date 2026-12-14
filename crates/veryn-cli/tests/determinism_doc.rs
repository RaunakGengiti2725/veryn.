use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read_repo_file(rel: &str) -> String {
    let path = repo_root().join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

fn table_row_cells(doc: &str, source: &str) -> Vec<String> {
    let matches: Vec<Vec<String>> = doc
        .lines()
        .filter(|line| line.trim_start().starts_with('|'))
        .map(|line| {
            let trimmed = line.trim();
            let inner = trimmed
                .strip_prefix('|')
                .and_then(|s| s.strip_suffix('|'))
                .unwrap_or_else(|| panic!("malformed markdown table row: {line}"));
            inner
                .split('|')
                .map(|cell| cell.trim().to_string())
                .collect::<Vec<_>>()
        })
        .filter(|cells| cells.first().map(String::as_str) == Some(source))
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "expected exactly one table row with Source `{source}`, found {}",
        matches.len()
    );
    let cells = matches.into_iter().next().unwrap();
    assert_eq!(
        cells.len(),
        6,
        "expected 6 cells in `{source}` row, found {}",
        cells.len()
    );
    cells
}

fn parse_backticked_path(cell: &str) -> &str {
    let inner = cell
        .strip_prefix('`')
        .and_then(|s| s.strip_suffix('`'))
        .unwrap_or_else(|| panic!("expected backticked path in cell `{cell}`"));
    assert!(
        !inner.is_empty() && !inner.contains('`'),
        "invalid backticked path in cell `{cell}`"
    );
    inner
}

fn parse_count_with_suffix(cell: &str, suffix: &str) -> usize {
    let num = cell
        .strip_suffix(suffix)
        .unwrap_or_else(|| panic!("expected `{cell}` to end with `{suffix}`"));
    num.parse::<usize>()
        .unwrap_or_else(|e| panic!("invalid integer in `{cell}`: {e}"))
}

fn parse_differences(cell: &str) -> (usize, usize) {
    let rest = cell
        .strip_suffix(" roots")
        .unwrap_or_else(|| panic!("expected `{cell}` to end with ` roots`"));
    let (k_str, n_str) = rest
        .split_once(" of ")
        .unwrap_or_else(|| panic!("expected `<k> of <n> roots` in `{cell}`"));
    let k = k_str
        .parse::<usize>()
        .unwrap_or_else(|e| panic!("invalid differing count in `{cell}`: {e}"));
    let n = n_str
        .parse::<usize>()
        .unwrap_or_else(|e| panic!("invalid total count in `{cell}`: {e}"));
    (k, n)
}

fn p3_summary(jsonl: &str) -> (String, usize, usize, usize, usize) {
    let mut p3_records: Vec<Value> = Vec::new();
    for line in jsonl.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let value: Value =
            serde_json::from_str(trimmed).unwrap_or_else(|e| panic!("invalid JSONL line: {e}"));
        if value.get("metric").and_then(Value::as_str) == Some("P3") {
            p3_records.push(value);
        }
    }
    assert_eq!(
        p3_records.len(),
        1,
        "expected exactly one P3 record in JSONL, found {}",
        p3_records.len()
    );
    let record = &p3_records[0];
    let commit = record
        .get("commit")
        .and_then(Value::as_str)
        .expect("P3 record missing string `commit`")
        .to_string();
    let params = record.get("params").expect("P3 record missing `params`");
    let roots = usize::try_from(
        params
            .get("roots")
            .and_then(Value::as_u64)
            .expect("P3 params missing u64 `roots`"),
    )
    .expect("roots overflow");
    let runs_per_root = usize::try_from(
        params
            .get("runs_per_root")
            .and_then(Value::as_u64)
            .expect("P3 params missing u64 `runs_per_root`"),
    )
    .expect("runs_per_root overflow");
    let results = record
        .get("results")
        .and_then(Value::as_array)
        .expect("P3 record missing array `results`");
    let mut differing = 0usize;
    for (idx, item) in results.iter().enumerate() {
        let runs = usize::try_from(
            item.get("runs")
                .and_then(Value::as_u64)
                .unwrap_or_else(|| panic!("P3 results[{idx}] missing u64 `runs`")),
        )
        .expect("runs overflow");
        assert_eq!(
            runs, runs_per_root,
            "P3 results[{idx}] runs ({runs}) != params.runs_per_root ({runs_per_root})"
        );
        let identical = item
            .get("identical")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| panic!("P3 results[{idx}] missing bool `identical`"));
        let distinct_outputs = item
            .get("distinct_outputs")
            .and_then(Value::as_u64)
            .unwrap_or_else(|| panic!("P3 results[{idx}] missing u64 `distinct_outputs`"));
        if !(identical && distinct_outputs == 1) {
            differing += 1;
        }
    }
    (commit, roots, results.len(), runs_per_root, differing)
}

#[test]
fn determinism_doc_paths_exist() {
    let root = repo_root();
    let doc = read_repo_file("docs/determinism.md");
    let prefixes = ["crates/", "fixtures/", "docs/", "benchmarks/"];
    let mut in_fence = false;
    let mut checked = 0usize;

    for line in doc.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let mut rest = line;
        while let Some(start) = rest.find('`') {
            let after_start = &rest[start + 1..];
            let Some(end) = after_start.find('`') else {
                break;
            };
            let span = &after_start[..end];
            if prefixes.iter().any(|p| span.starts_with(p)) {
                let target = root.join(span);
                assert!(
                    target.exists(),
                    "path `{span}` referenced in docs/determinism.md does not exist at {}",
                    target.display()
                );
                checked += 1;
            }
            rest = &after_start[end + 1..];
        }
    }

    assert!(
        checked >= 3,
        "expected at least 3 repo path spans checked in docs/determinism.md, found {checked}"
    );
}

#[test]
fn determinism_doc_p3_row_matches_results() {
    let doc = read_repo_file("docs/determinism.md");
    let cells = table_row_cells(&doc, "P3");
    let evidence_path = parse_backticked_path(&cells[1]);
    let doc_commit = &cells[2];
    let doc_roots = parse_count_with_suffix(&cells[3], " roots");
    let doc_runs_per_root = parse_count_with_suffix(&cells[4], " runs per root");
    let (doc_diff, doc_diff_total) = parse_differences(&cells[5]);
    assert_eq!(
        doc_diff_total, doc_roots,
        "P3 Differences total ({doc_diff_total}) != Inputs roots ({doc_roots})"
    );

    let jsonl = read_repo_file(evidence_path);
    let (commit, roots, results_len, runs_per_root, differing) = p3_summary(&jsonl);
    assert_eq!(doc_commit, &commit, "P3 commit mismatch");
    assert_eq!(doc_roots, roots, "P3 params.roots mismatch");
    assert_eq!(doc_roots, results_len, "P3 results.len() mismatch");
    assert_eq!(
        doc_runs_per_root, runs_per_root,
        "P3 params.runs_per_root mismatch"
    );
    assert_eq!(doc_diff, differing, "P3 differing roots count mismatch");

    let synthetic = r#"{"metric":"P3","commit":"0123456789abcdef0123456789abcdef01234567","params":{"roots":3,"runs_per_root":4},"results":[{"dir":"a","runs":4,"identical":true,"distinct_outputs":1},{"dir":"b","runs":4,"identical":false,"distinct_outputs":2},{"dir":"c","runs":4,"identical":true,"distinct_outputs":2}]}"#;
    let (_, syn_roots, syn_len, syn_runs, syn_diff) = p3_summary(synthetic);
    assert_eq!(syn_roots, 3);
    assert_eq!(syn_len, 3);
    assert_eq!(syn_runs, 4);
    assert_eq!(
        syn_diff, 2,
        "p3_summary must count both identical=false and distinct_outputs!=1 as differing"
    );
}

#[test]
fn determinism_doc_rows_cite_exit_result() {
    let exit_doc = read_repo_file("docs/phase-a-exit.md");
    let mut in_section = false;
    let mut exit_commit: Option<String> = None;

    for line in exit_doc.lines() {
        if line == "## Determinism" {
            in_section = true;
            continue;
        }
        if in_section && line.starts_with("## ") {
            break;
        }
        if !in_section {
            continue;
        }
        if let Some(idx) = line.find("Measured on commit ") {
            let after = &line[idx + "Measured on commit ".len()..];
            let token: String = after
                .chars()
                .take_while(|c| c.is_ascii_hexdigit())
                .collect();
            assert_eq!(
                token.len(),
                40,
                "expected 40-hex commit after `Measured on commit ` in ## Determinism, got `{token}`"
            );
            exit_commit = Some(token);
            break;
        }
    }

    let exit_commit = exit_commit.expect(
        "could not find `Measured on commit <40 hex>` in ## Determinism of docs/phase-a-exit.md",
    );
    let doc = read_repo_file("docs/determinism.md");

    for source in ["verify", "cli"] {
        let cells = table_row_cells(&doc, source);
        assert_eq!(
            cells[2], exit_commit,
            "row `{source}` commit ({}) does not match ## Determinism commit ({exit_commit})",
            cells[2]
        );
        assert_eq!(
            cells[5], "0",
            "row `{source}` Differences cell must be `0`, got `{}`",
            cells[5]
        );
    }
}

#[test]
fn determinism_doc_exit_bullet_points_here() {
    let exit_doc = read_repo_file("docs/phase-a-exit.md");
    let expected = "- Determinism report: `docs/determinism.md`";
    let count = exit_doc.lines().filter(|line| *line == expected).count();
    assert_eq!(
        count, 1,
        "expected exactly one line `{expected}` in docs/phase-a-exit.md, found {count}"
    );
}
