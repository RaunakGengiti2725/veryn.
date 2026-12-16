use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

const RAW: &str = "benchmarks/results/raw";
type Inventory = BTreeMap<String, bool>;

fn check(runs: &[(&str, &str)], files: &Inventory) -> Result<usize, String> {
    let mut referenced = BTreeSet::new();
    for &(name, text) in runs {
        let stem = name.strip_suffix(".jsonl").unwrap();
        let prefix = format!("{RAW}/{stem}/");
        for (index, line) in text.lines().enumerate() {
            let at = format!("{name}:{}: raw", index + 1);
            let row: Value = serde_json::from_str(line).map_err(|e| format!("{at}: {e}"))?;
            let path = match row.get("raw") {
                Some(Value::Null) => continue,
                Some(Value::String(path)) => path,
                _ => return Err(format!("{at}: expected a path or null")),
            };
            if !path.starts_with(&prefix) {
                return Err(format!("{at}: expected {prefix}, got {path}"));
            }
            if files.get(path) != Some(&true) {
                return Err(format!("{at}: missing, empty or nonregular file {path}"));
            }
            referenced.insert(path.clone());
        }
    }
    for path in files.keys() {
        if !referenced.contains(path) {
            return Err(format!("unreferenced artifact: {path}"));
        }
    }
    Ok(referenced.len())
}

#[test]
fn saved_raw_paths_belong_to_run() {
    let results = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../benchmarks/results");
    let mut texts = BTreeMap::new();
    let mut files = Inventory::new();
    for entry in fs::read_dir(&results).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        if name.ends_with(".jsonl") {
            texts.insert(name, fs::read_to_string(entry.path()).unwrap());
        }
    }
    // Use directory entry names rather than case-insensitive path lookups.
    let raw = results.join("raw");
    if raw.try_exists().unwrap() {
        for dir in fs::read_dir(raw).unwrap() {
            let dir = dir.unwrap();
            let stem = dir.file_name().into_string().unwrap();
            assert!(dir.file_type().unwrap().is_dir(), "{RAW}/{stem}");
            for file in fs::read_dir(dir.path()).unwrap() {
                let file = file.unwrap();
                let name = file.file_name().into_string().unwrap();
                let meta = file.metadata().unwrap();
                files.insert(
                    format!("{RAW}/{stem}/{name}"),
                    meta.is_file() && meta.len() > 0,
                );
            }
        }
    }
    let runs: Vec<_> = texts
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let rows: usize = texts.values().map(|text| text.lines().count()).sum();
    assert!(rows > 0);
    let count = check(&runs, &files).unwrap();
    eprintln!(
        "Checked {} runs, {rows} rows and {count} raw files.",
        runs.len()
    );
}

#[test]
fn saved_raw_accepts_shared_files() {
    let old = "{\"raw\":\"benchmarks/results/raw/old/shared\"}\n".repeat(2);
    let mut later = "{\"raw\":\"benchmarks/results/raw/later/one\"}\n".to_owned();
    later.push_str(&"{\"raw\":\"benchmarks/results/raw/later/two\"}\n".repeat(3));
    later.push_str("{\"raw\":null}");
    let files =
        ["old/shared", "later/one", "later/two"].map(|path| (format!("{RAW}/{path}"), true));
    let runs = [
        ("old.jsonl", old.as_str()),
        ("later.jsonl", later.as_str()),
        ("none.jsonl", r#"{"raw":null}"#),
    ];
    assert_eq!(check(&runs, &files.into()), Ok(3));
}

#[test]
fn saved_raw_rejects_wrong_run() {
    let a = r#"{"raw":"benchmarks/results/raw/a/data"}"#;
    let b = r#"{"raw":"benchmarks/results/raw/b/data"}"#;
    let mut files = Inventory::from([
        (format!("{RAW}/a/data"), true),
        (format!("{RAW}/b/data"), true),
    ]);
    let runs = [("a.jsonl", a), ("b.jsonl", b)];
    assert_eq!(check(&runs, &files), Ok(2));
    let swapped = [("a.jsonl", b), ("b.jsonl", a)];
    assert!(
        check(&swapped, &files)
            .unwrap_err()
            .contains("a.jsonl:1: raw")
    );
    for bad in [
        a.replace("data", "Data"),
        a.replace("/a/", "/other/"),
        a.replace("data", "absent"),
        r#"{"raw":""}"#.to_owned(),
        "{}".to_owned(),
    ] {
        let text = format!("{a}\n{bad}");
        let error = check(&[("a.jsonl", &text), ("b.jsonl", b)], &files).unwrap_err();
        assert!(error.contains("a.jsonl:2: raw"), "{error}");
    }
    files.insert(format!("{RAW}/a/data"), false);
    assert!(check(&runs, &files).unwrap_err().contains("a.jsonl:1: raw"));
    files.insert(format!("{RAW}/a/data"), true);
    files.insert(format!("{RAW}/b/extra"), true);
    assert!(
        check(&runs, &files)
            .unwrap_err()
            .contains("unreferenced artifact: benchmarks/results/raw/b/extra")
    );
}
