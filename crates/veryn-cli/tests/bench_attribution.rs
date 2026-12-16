use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::{fs, path::Path};

const PADDED_P1: &str = "veryn-cli/benches/hook_latency/padded-5000";

fn check(file: &str, text: &str) -> Result<usize, String> {
    let mut groups = BTreeMap::new();
    for (index, line) in text.lines().enumerate() {
        let row = index + 1;
        let entry: Value = serde_json::from_str(line).map_err(|e| format!("{file}:{row}: {e}"))?;
        let name = |key: &str| {
            entry
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| format!("{file}:{row}: expected a nonblank {key} string"))
        };
        let metric = name("metric")?;
        let harness = name("harness")?;
        // The 5,000-file P1 project has its own table and harness label.
        let padded = metric == "P1" && harness == PADDED_P1;
        let (first, label) = groups
            .entry((metric.to_owned(), padded))
            .or_insert_with(|| (row, harness.to_owned()));
        if label != harness {
            return Err(format!(
                "{file}:{row}: metric {metric} uses {harness:?}, but row {first} uses {label:?}"
            ));
        }
    }
    Ok(groups.len())
}

#[test]
fn saved_groups_have_one_harness() {
    let results = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../benchmarks/results");
    let files: BTreeSet<_> = fs::read_dir(results)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .collect();
    let mut groups = 0;
    let mut rows = 0;
    for file in &files {
        let text = fs::read_to_string(file).unwrap();
        groups += check(file.to_str().unwrap(), &text).unwrap();
        rows += text.lines().count();
    }
    assert!(rows > 0);
    eprintln!(
        "Checked {} files, {groups} groups and {rows} rows.",
        files.len()
    );
}

const FIRST: &str = r#"{"metric":"P4","harness":"alpha"}"#;
const OTHER: &str = r#"{"metric":"P3","harness":"alpha"}"#;
const CHANGED: &str = r#"{"metric":"P4","harness":"beta"}"#;

#[test]
fn saved_groups_allow_interleaving() {
    let text = [FIRST, OTHER, FIRST, OTHER].join("\n");
    assert_eq!(check("one.jsonl", &text), Ok(2));
    assert_eq!(check("two.jsonl", CHANGED), Ok(1));
}

#[test]
fn saved_groups_split_only_padded_p1() {
    let small = r#"{"metric":"P1","harness":"small"}"#;
    let padded = format!(r#"{{"metric":"P1","harness":"{PADDED_P1}"}}"#);
    let mixed = [small, &padded, small, &padded].join("\n");
    assert_eq!(check("mixed.jsonl", &mixed), Ok(2));
    assert_eq!(check("padded.jsonl", &padded), Ok(1));

    for (first, metric, suffix) in [(small, "P1", "x"), (FIRST, "P4", "")] {
        let second = format!(r#"{{"metric":"{metric}","harness":"{PADDED_P1}{suffix}"}}"#);
        let error = check("bad.jsonl", &format!("{first}\n{second}")).unwrap_err();
        assert!(error.contains(&format!("bad.jsonl:2: metric {metric} uses")));
    }
}

#[test]
fn saved_groups_reject_misattribution() {
    let valid = [FIRST, OTHER, FIRST, FIRST];
    assert_eq!(check("run.jsonl", &valid.join("\n")), Ok(2));

    // Both a first-row label and an adjacent-pair check miss the last P4 here.
    let separated = [FIRST, OTHER, CHANGED].join("\n");
    assert_eq!(
        check("run.jsonl", &separated).unwrap_err(),
        r#"run.jsonl:3: metric P4 uses "beta", but row 1 uses "alpha""#
    );
    for (index, label) in [(1, "Alpha"), (3, "alpha ")] {
        let changed = format!(r#"{{"metric":"P4","harness":"{label}"}}"#);
        let mut rows = valid;
        rows[index] = &changed;
        assert_eq!(
            check("run.jsonl", &rows.join("\n")).unwrap_err(),
            format!(
                r#"run.jsonl:{}: metric P4 uses {label:?}, but row 1 uses "alpha""#,
                index + 1
            )
        );
    }
    for field in ["metric", "harness"] {
        for bad in [Some(Value::from("  ")), Some(Value::from(42)), None] {
            let mut entry: Value = serde_json::from_str(FIRST).unwrap();
            if let Some(value) = bad {
                entry[field] = value;
            } else {
                entry.as_object_mut().unwrap().remove(field);
            }
            assert_eq!(
                check("run.jsonl", &format!("{FIRST}\n{entry}")).unwrap_err(),
                format!("run.jsonl:2: expected a nonblank {field} string")
            );
        }
    }
}
