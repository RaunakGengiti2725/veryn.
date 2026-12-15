//! Validate the metadata shared by saved benchmark runs without interpreting their metrics.

use serde_json::{Value, json};
use std::fs;
use std::path::Path;

fn utc_timestamp(text: &str) -> bool {
    let bytes = text.as_bytes();
    let pattern = b"####-##-##T##:##:##Z";
    if bytes.len() != pattern.len()
        || !bytes.iter().zip(pattern).all(|(&byte, &slot)| {
            if slot == b'#' {
                byte.is_ascii_digit()
            } else {
                byte == slot
            }
        })
    {
        return false;
    }

    // The exact byte layout above guarantees that each slice contains only ASCII digits.
    let number = |digits: &[u8]| {
        digits
            .iter()
            .fold(0_u32, |n, b| n * 10 + u32::from(b - b'0'))
    };
    let year = number(&bytes[..4]);
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let last_day = match number(&bytes[5..7]) {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=last_day).contains(&number(&bytes[8..10]))
        && number(&bytes[11..13]) < 24
        && number(&bytes[14..16]) < 60
        && number(&bytes[17..19]) < 60
}

fn metadata(row: &Value) -> Result<(), &'static str> {
    if !row["date"].as_str().is_some_and(utc_timestamp) {
        return Err("date");
    }
    let machine = &row["machine"];
    for (field, value) in [
        ("harness", &row["harness"]),
        ("veryn_version", &row["veryn_version"]),
        ("machine.os", &machine["os"]),
        ("machine.arch", &machine["arch"]),
    ] {
        if !value.as_str().is_some_and(|text| !text.trim().is_empty()) {
            return Err(field);
        }
    }
    // A null reading is explicit. An omitted key means the record is incomplete.
    let cpus = machine.get("logical_cpus").ok_or("machine.logical_cpus")?;
    if !cpus.is_null() && !cpus.as_u64().is_some_and(|n| n > 0) {
        return Err("machine.logical_cpus");
    }
    let load = machine.get("load_average").ok_or("machine.load_average")?;
    if !load.is_null() && !load.as_f64().is_some_and(|n| n.is_finite() && n >= 0.0) {
        return Err("machine.load_average");
    }
    if !row["params"].is_object() {
        return Err("params");
    }
    let entries = row["results"].as_array().ok_or("results")?;
    if !entries.iter().all(Value::is_object) {
        return Err("results[]");
    }
    if !matches!(row.get("raw"), Some(Value::String(_) | Value::Null)) {
        return Err("raw");
    }
    Ok(())
}

#[test]
fn saved_run_metadata_is_well_formed() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../benchmarks/results");
    let mut runs = 0;
    let mut rows = 0;
    for file in fs::read_dir(dir).unwrap() {
        let path = file.unwrap().path();
        if !path.extension().is_some_and(|ext| ext == "jsonl") {
            continue;
        }
        let data =
            fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
        if data.is_empty() {
            continue;
        }
        runs += 1;
        for (index, line) in data.lines().enumerate() {
            let location = || format!("{}:{}", path.display(), index + 1);
            let row = serde_json::from_str(line)
                .unwrap_or_else(|err| panic!("{}: JSON: {err}", location()));
            metadata(&row).unwrap_or_else(|field| panic!("{}: invalid {field}", location()));
            rows += 1;
        }
    }
    assert!(rows > 0, "no saved benchmark records");
    eprintln!("Checked {rows} rows in {runs} saved runs.");
}

fn sample() -> Value {
    json!({
        "date": "2024-02-29T23:59:59Z",
        "harness": "example",
        "veryn_version": "test",
        "machine": {"os": "example", "arch": "example", "logical_cpus": 1, "load_average": 0},
        "params": {},
        "results": [{}],
        "raw": null
    })
}

#[test]
fn saved_run_metadata_accepts_boundaries() {
    let mut row = sample();
    metadata(&row).unwrap();
    row["date"] = json!("2000-02-29T00:00:00Z");
    row["machine"]["logical_cpus"] = Value::Null;
    row["machine"]["load_average"] = Value::Null;
    metadata(&row).unwrap();
    row["date"] = json!("2026-12-31T23:59:59Z");
    row["raw"] = json!("benchmarks/results/raw/example.txt");
    for load in [0.0, 0.25, 12.5] {
        row["machine"]["load_average"] = json!(load);
        metadata(&row).unwrap();
    }
}

#[test]
fn saved_run_metadata_rejects_drift() {
    let valid = sample();
    metadata(&valid).unwrap();
    for date in [
        "1900-02-29T00:00:00Z",
        "2025-02-29T00:00:00Z",
        "2024-04-31T00:00:00Z",
        "2024-00-01T00:00:00Z",
        "2024-13-01T00:00:00Z",
        "2024-01-00T00:00:00Z",
        "2024-01-01T24:00:00Z",
        "2024-01-01T00:60:00Z",
        "2024-01-01T00:00:60Z",
        "2024-01-01T00:00:00z",
        "2024-01-01T00:00:00",
        "2024-01-01T00:00:00Zx",
        "٢٠٢٤-01-01T00:00:00Z",
        "202٤01-01T00:00:00Z",
        "",
    ] {
        let mut row = valid.clone();
        row["date"] = json!(date);
        assert_eq!(metadata(&row), Err("date"), "{date}");
    }
    for (field, value) in [
        ("veryn_version", json!("")),
        ("harness", json!(" \t ")),
        ("machine.arch", json!(42)),
        ("machine.os", json!(" ")),
        ("machine.logical_cpus", json!(0)),
        ("machine.logical_cpus", json!(-1)),
        ("machine.logical_cpus", json!(1.5)),
        ("machine.logical_cpus", json!("4")),
        ("machine.load_average", json!(-0.1)),
        ("machine.load_average", json!("0.5")),
        ("params", json!([])),
        ("results", json!({})),
        ("raw", json!(true)),
    ] {
        let mut row = valid.clone();
        if let Some(key) = field.strip_prefix("machine.") {
            row["machine"][key] = value;
        } else {
            row[field] = value;
        }
        assert_eq!(metadata(&row), Err(field), "{row}");
    }
    let mut row = valid.clone();
    row["results"] = json!([{}, null]);
    assert_eq!(metadata(&row), Err("results[]"));
    for key in ["os", "logical_cpus", "load_average"] {
        let mut row = valid.clone();
        row["machine"].as_object_mut().unwrap().remove(key);
        assert_eq!(metadata(&row).unwrap_err(), format!("machine.{key}"));
    }
    let mut row = valid;
    row.as_object_mut().unwrap().remove("raw");
    assert_eq!(metadata(&row), Err("raw"));
}
