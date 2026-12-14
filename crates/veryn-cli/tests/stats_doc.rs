use std::collections::BTreeSet;

use serde_json::Value;

const DOC: &str = include_str!("../../../docs/stats.md");
const GOLDEN: &str = include_str!("data/stats/f03_alt_branch_join.json");

fn prose() -> impl Iterator<Item = &'static str> {
    let mut fenced = false;
    DOC.lines().filter(move |line| {
        if line.starts_with("```") {
            fenced = !fenced;
            return false;
        }
        !fenced
    })
}

fn spans(mut line: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        let (_, start) = line.split_once('`')?;
        let (span, rest) = start.split_once('`')?;
        line = rest;
        Some(span)
    })
}

fn fields(golden: &Value) -> BTreeSet<&str> {
    fn walk<'a>(record: &'a Value, parent: &str, names: &mut BTreeSet<&'a str>) {
        let Some(object) = record.as_object() else {
            return;
        };
        for (key, value) in object {
            let name = key.as_str();
            names.insert(name);
            match (parent, name) {
                // These keys describe the sample, not the schema.
                (
                    _,
                    "files_by_status"
                    | "file_causes"
                    | "diagnostics"
                    | "obligations_by_state"
                    | "unknown_obligation_causes"
                    | "unknowns_by_cause"
                    | "functions_by_coverage"
                    | "skipped_files_by_reason"
                    | "syntax_sinks"
                    | "not_measured"
                    | "rejected"
                    | "histogram",
                ) => {}
                ("discovery", "languages") | ("measurements", "prescan" | "function_depth") => {
                    if let Some(languages) = value.as_object() {
                        for language in languages.values() {
                            walk(language, name, names);
                        }
                    }
                }
                _ => walk(value, name, names),
            }
        }
    }
    let mut names = BTreeSet::new();
    walk(golden, "", &mut names);
    names
}

#[test]
fn stats_doc_names_every_field() {
    let golden = serde_json::from_str(GOLDEN).unwrap();
    let names = fields(&golden);
    eprintln!("{} field names", names.len());
    assert!(names.len() >= 40);
    let documented = prose().flat_map(spans).flat_map(|s| s.split('.')).collect();
    let missing: Vec<_> = names.difference(&documented).copied().collect();
    assert!(missing.is_empty(), "Missing fields: {}", missing.join(", "));
}

#[test]
fn stats_doc_tables_name_only_real_fields() {
    let golden = serde_json::from_str(GOLDEN).unwrap();
    let names = fields(&golden);
    let mut checked = 0;
    for row in prose().filter(|line| line.starts_with("| `")) {
        let cell = row.split('|').nth(1).unwrap();
        for part in cell.split(',').map(str::trim) {
            let field = part
                .strip_prefix('`')
                .and_then(|s| s.strip_suffix('`'))
                .expect("expected one backtick span per field");
            assert!(
                !field.contains('`') && names.contains(field),
                "{part} in {row}"
            );
            checked += 1;
        }
    }
    eprintln!("{checked} table parts");
    assert!(checked >= 20);
}

#[test]
fn stats_doc_histogram_buckets_match() {
    fn digits(s: &str) -> bool {
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
    }
    let buckets: BTreeSet<_> = prose()
        .skip_while(|line| *line != "### Pre-scan statistics")
        .skip(1)
        .take_while(|line| !line.starts_with("### "))
        .flat_map(spans)
        .filter(|s| {
            s.strip_suffix('+').is_some_and(digits)
                || s.split_once('-')
                    .is_some_and(|(a, b)| digits(a) && digits(b))
        })
        .collect();
    let golden: Value = serde_json::from_str(GOLDEN).unwrap();
    let measurements = &golden["measurements"];
    let prescan = &measurements["prescan"]["typescript"];
    for counter in ["max_bracket_depth", "max_chain", "max_tokens"] {
        let histogram = prescan[counter]["histogram"].as_object().unwrap();
        assert_eq!(
            buckets,
            histogram.keys().map(String::as_str).collect(),
            "{counter}"
        );
    }
    let depth = &measurements["function_depth"]["typescript"];
    assert!(depth["histogram"].get("64+").is_some());
    assert_eq!(depth["cap"], 64);
}

#[test]
fn stats_doc_prescan_rejection_is_current() {
    let text = prose().collect::<Vec<_>>().join("\n");
    assert!(!text.contains("reject flat files"));
    assert!(!text.contains("not rejected for its length alone"));
    assert_eq!(
        text.matches("A file is rejected for its length only when it is larger")
            .count(),
        1
    );
    assert!(text.contains("class member whose token or chain"));
}
