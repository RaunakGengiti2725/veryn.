use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use std::collections::BTreeSet;
use std::{fmt, fs, path::Path};

struct Unique;

impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(parser: D) -> Result<Self, D::Error> {
        parser.deserialize_any(Self)
    }
}

impl<'de> Visitor<'de> for Unique {
    type Value = Self;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON with unique object keys")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self, M::Error> {
        let mut keys = BTreeSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if !keys.insert(key.clone()) {
                return Err(M::Error::custom(format!("duplicate key {key:?}")));
            }
            map.next_value::<Unique>()?;
        }
        Ok(self)
    }

    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Self, S::Error> {
        while seq.next_element::<Unique>()?.is_some() {}
        Ok(self)
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_str<E>(self, _: &str) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_unit<E>(self) -> Result<Self, E> {
        Ok(self)
    }
}

fn check(file: &str, row: usize, line: &str) -> Result<(), String> {
    let mut parser = serde_json::Deserializer::from_str(line);
    parser
        .deserialize_map(Unique)
        .and_then(|_| parser.end())
        .map_err(|e| format!("{file}:{row}: {e}"))
}

#[test]
fn saved_lines_have_unique_keys() {
    let results = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../benchmarks/results");
    let files: BTreeSet<_> = fs::read_dir(results)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .collect();
    let mut rows = 0;
    for path in &files {
        for (index, line) in fs::read_to_string(path).unwrap().lines().enumerate() {
            check(path.to_str().unwrap(), index + 1, line).unwrap();
            rows += 1;
        }
    }
    assert!(rows > 0);
    eprintln!("Checked {} runs and {rows} rows.", files.len());
}

#[test]
fn saved_keys_accept_distinct_objects() {
    for line in [
        r#"{"id":0,"items":[{"id":0},{"id":0}],"child":{"id":0}}"#,
        r#"{"values":[{},[],null,true,false,1,-2,3.5,3.5],"a\"b":"\"values\":1"}  "#,
        r#"{"\u0061":"a","A":"a","nested":[[{"a":true}]]}"#,
    ] {
        check("ok.jsonl", 1, line).unwrap();
    }
}

#[test]
fn saved_keys_reject_duplicates() {
    for (template, key) in [
        (r#"{"id":1}"#, "id"),
        (r#"{"machine":{"os":1}}"#, "os"),
        (r#"{"params":{"size":1}}"#, "size"),
        (r#"{"results":[{"count":1}]}"#, "count"),
        (r#"{"items":[[{"item":1}]]}"#, "item"),
    ] {
        check("run.jsonl", 2, template).unwrap();
        for value in [1, 2] {
            let line = template.replace(":1", &format!(":1,\"{key}\":{value}"));
            let error = check("run.jsonl", 2, &line).unwrap_err();
            assert!(
                error.contains(&format!("run.jsonl:2: duplicate key \"{key}\"")),
                "{error}"
            );
        }
    }
    let error = check("run.jsonl", 3, r#"{"id":1,"\u0069d":2}"#).unwrap_err();
    assert!(
        error.contains("run.jsonl:3: duplicate key \"id\""),
        "{error}"
    );
    for line in ["{} {}", "{} junk", "[]", "null", "1", ""] {
        assert!(
            check("run.jsonl", 4, line)
                .unwrap_err()
                .starts_with("run.jsonl:4:")
        );
    }
}
