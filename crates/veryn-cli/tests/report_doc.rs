use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

const DOC: &str = include_str!("../../../docs/report-format.md");

fn collect_keys(value: &Value, keys: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                keys.insert(key.clone());
                collect_keys(child, keys);
            }
        }
        Value::Array(items) => {
            for child in items {
                collect_keys(child, keys);
            }
        }
        _ => {}
    }
}

fn scan_fixtures(dir: &Path, keys: &mut BTreeSet<String>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            scan_fixtures(&entry.path(), keys);
        } else if kind.is_file() && entry.file_name() == "expected.json" {
            let bytes = fs::read(entry.path()).unwrap();
            let report = serde_json::from_slice(&bytes)
                .unwrap_or_else(|err| panic!("{}: {err}", entry.path().display()));
            collect_keys(&report, keys);
        }
    }
}

#[test]
fn report_doc_names_every_fixture_key() {
    let mut keys = BTreeSet::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/ts");
    scan_fixtures(&root, &mut keys);
    assert!(!keys.is_empty(), "no fixture keys found");
    keys.retain(|key| !DOC.contains(&format!("`{key}`")));
    assert!(keys.is_empty(), "missing fixture keys: {keys:?}");
}

// These enums have one variant per line. UnknownCause uses name => label.
fn variants<'a>(source: &'a str, name: &str) -> BTreeSet<&'a str> {
    let (_, body) = source.split_once(&format!("pub enum {name} {{")).unwrap();
    body.lines()
        .map(str::trim)
        .take_while(|line| !line.starts_with('}'))
        .filter(|line| line.starts_with(|c: char| c.is_ascii_uppercase()))
        .map(|line| line.split(['(', ',', ' ', '=']).next().unwrap())
        .collect()
}

#[test]
fn report_doc_names_every_class_and_cause() {
    let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("../veryn-core/src");
    let evidence = fs::read_to_string(core.join("evidence.rs")).unwrap();
    let task = fs::read_to_string(core.join("task.rs")).unwrap();
    for (source, name, floor) in [
        (&evidence, "EvidenceClass", 8),
        (&evidence, "UnknownCause", 19),
        (&task, "TaskState", 4),
        (&task, "ResolvedClass", 5),
    ] {
        let names = variants(source, name);
        assert!(names.len() >= floor, "{name}: expected at least {floor}");
        for variant in names {
            assert!(
                DOC.contains(&format!("`{variant}`")),
                "missing {name} variant: {variant}"
            );
        }
    }
}

#[test]
fn report_doc_passing_column_is_exact() {
    let table = DOC.split_once("## Evidence classes\n").unwrap().1;
    let mut passing = BTreeSet::new();
    let mut classes = BTreeSet::new();
    for line in table.lines().take_while(|s| !s.starts_with("## ")) {
        if !line.starts_with("| `") {
            continue;
        }
        let cells: Vec<_> = line.trim_matches('|').split('|').map(str::trim).collect();
        assert_eq!(cells.len(), 3, "{line}");
        let class = cells[0].split('`').nth(1).unwrap();
        assert!(classes.insert(class), "duplicate class: {class}");
        match cells[1] {
            "yes" => {
                passing.insert(class);
            }
            "no" => {}
            _ => panic!("invalid passing column: {line}"),
        }
    }
    let evidence = include_str!("../../veryn-core/src/evidence.rs");
    assert_eq!(classes, variants(evidence, "EvidenceClass"));
    assert_eq!(
        passing,
        BTreeSet::from(["EstablishedUnderModel", "BoundedCheckCompleted"])
    );
}

#[test]
fn report_doc_has_no_private_paths() {
    for marker in [
        concat!("/Use", "rs/"),
        concat!("IMPLEMENTATION", "_PLAN"),
        concat!("handoffs", "/"),
    ] {
        assert!(!DOC.contains(marker), "private reference: {marker}");
    }
    assert!(
        !DOC.as_bytes()
            .windows(3)
            .any(|part| { matches!(part, [b'D', b'4' | b'5', digit] if digit.is_ascii_digit()) })
    );
}
