use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};
use std::collections::BTreeSet;
use std::{fmt, fs, path::Path};

#[path = "bench_docs.rs"]
mod bench_docs;

struct OuterKeys;

impl<'de> Visitor<'de> for OuterKeys {
    type Value = Vec<String>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a benchmark record")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let mut keys = Vec::new();
        while let Some((key, _)) = map.next_entry::<String, IgnoredAny>()? {
            keys.push(key);
        }
        Ok(keys)
    }
}

fn outer_keys(line: &str) -> serde_json::Result<Vec<String>> {
    let mut parser = serde_json::Deserializer::from_str(line);
    let keys = parser.deserialize_map(OuterKeys)?;
    parser.end()?;
    Ok(keys)
}

fn check(file: &str, row: usize, line: &str) -> Result<(), String> {
    let keys = outer_keys(line).map_err(|e| format!("{file}:{row}: {e}"))?;
    let expected = bench_docs::RESULT_KEYS;
    for i in 0..expected.len().max(keys.len()) {
        let want = expected.get(i).copied();
        let got = keys.get(i).map(String::as_str);
        if want != got {
            return Err(format!(
                "{file}:{row}: position {}: expected {}, observed {}",
                i + 1,
                want.unwrap_or("end of input"),
                got.unwrap_or("end of input")
            ));
        }
    }
    Ok(())
}

#[test]
fn saved_key_order_matches_documentation() {
    let results = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../benchmarks/results");
    let files: BTreeSet<_> = fs::read_dir(results)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .collect();
    let mut rows = 0;
    for path in &files {
        for (i, line) in fs::read_to_string(path).unwrap().lines().enumerate() {
            check(path.to_str().unwrap(), i + 1, line).unwrap();
            rows += 1;
        }
    }
    assert!(rows > 0);
    eprintln!("Checked {} runs and {rows} rows.", files.len());
}

#[test]
fn saved_key_order_accepts_nested_names() {
    let line = concat!(
        r#"{"sch\u0065ma" : "verynbench/0","metric":"P1","harness":"\"raw\":","#,
        r#""veryn_version":"1","commit":"abc","date":"today","#,
        r#""machine":{"raw":[],"params":{}},"params":{"results":true},"#,
        r#""results":[{"raw":1},{"raw":2}],"r\u0061w" : null}  "#,
    );
    check("valid.jsonl", 1, line).unwrap();
}

fn record(keys: &[&str]) -> String {
    let fields = keys
        .iter()
        .map(|key| match *key {
            "schema" => r#""schema":"verynbench/0""#.to_owned(),
            "metric" => r#""metric":"P1""#.to_owned(),
            "machine" => r#""machine":{}"#.to_owned(),
            "params" => r#""params":{"results":[]}"#.to_owned(),
            "results" => r#""results":[]"#.to_owned(),
            "raw" => r#""raw":null"#.to_owned(),
            _ => format!("\"{key}\":\"sample\""),
        })
        .collect::<Vec<_>>();
    format!("{{{}}}", fields.join(","))
}

#[test]
fn saved_key_order_rejects_drift() {
    let keys = bench_docs::RESULT_KEYS;
    let valid = record(&keys);
    check("run.jsonl", 7, &valid).unwrap();
    let reject = |line: &str, position: usize, want: &str, got: &str| {
        assert_eq!(
            check("run.jsonl", 7, line).unwrap_err(),
            format!("run.jsonl:7: position {position}: expected {want}, observed {got}")
        );
    };

    // The inner results key hides the swapped outer pair from a textual search.
    let decoy = valid.replace(r#""results":[],"raw":null"#, r#""raw":null,"results":[]"#);
    let positions = keys.map(|key| decoy.find(&format!("\"{key}\":")).unwrap());
    assert!(positions.is_sorted());
    let observed = outer_keys(&decoy).unwrap();
    assert_eq!(observed.len(), keys.len());
    assert_eq!(
        observed.iter().map(String::as_str).collect::<BTreeSet<_>>(),
        BTreeSet::from(keys)
    );
    reject(&decoy, 9, "results", "raw");

    for i in 0..keys.len() - 1 {
        let mut swapped = keys;
        swapped.swap(i, i + 1);
        reject(&record(&swapped), i + 1, keys[i], keys[i + 1]);
    }
    reject(&record(&keys[..9]), 10, "raw", "end of input");
    let mut extra = keys.to_vec();
    extra.push("other");
    reject(&record(&extra), 11, "end of input", "other");
    let mut duplicate = keys.to_vec();
    duplicate.insert(1, "schema");
    reject(&record(&duplicate), 2, "metric", "schema");
    for line in [format!("[{valid}]"), format!("{valid} {{}}")] {
        assert!(
            check("run.jsonl", 7, &line)
                .unwrap_err()
                .starts_with("run.jsonl:7:")
        );
    }
}
