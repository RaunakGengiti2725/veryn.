use super::{FALLBACK, cell, hook_line, parse, render};
use serde_json::{Value, json};
use std::fmt::Write;

pub(super) const HARNESS: &str = "veryn-cli/benches/hook_latency/padded-5000";
const REASONS: [&str; 6] = [
    "Exit",
    "Timeout",
    "Stderr",
    "NoContext",
    "NoVerdict",
    "Drift",
];
const WALL: [&str; 6] = ["min_ms", "p50_ms", "p95_ms", "p99_ms", "max_ms", "first_ms"];

fn count(value: &Value, key: &str) -> Result<u64, String> {
    value[key]
        .as_u64()
        .ok_or_else(|| format!("invalid padded P1 {key}"))
}

fn time(value: &Value, key: &str) -> Result<f64, String> {
    value[key]
        .as_f64()
        .filter(|n| *n >= 0.0)
        .ok_or_else(|| format!("invalid padded P1 {key}"))
}

pub(super) fn validate(line: &Value) -> Result<(), String> {
    let params = &line["params"];
    let Some([row]) = line["results"].as_array().map(Vec::as_slice) else {
        return Err("expected one padded P1 result".into());
    };
    if line["metric"] != "P1"
        || line["harness"] != HARNESS
        || params["project"] != "padded-5000"
        || row["project"] != "synthetic padded-5000"
        || count(row, "sources")? != 5000
        || count(row, "source_bytes")? == 0
    {
        return Err("invalid padded P1 project".into());
    }
    if !matches!(
        row["provider"].as_str(),
        Some("claude" | "cursor" | "codex")
    ) || (params["provider"] != "all" && params["provider"] != row["provider"])
    {
        return Err("invalid padded P1 provider".into());
    }
    let runs = count(params, "runs")?;
    let warmup = count(params, "warmup")?;
    let samples = count(row, "samples")?;
    let valid = count(row, "valid")?;
    if !(1..=1000).contains(&runs) || warmup > 10 || valid > samples || samples > runs {
        return Err("invalid padded P1 sample counts".into());
    }
    let rejected = row["rejected"]
        .as_object()
        .ok_or("missing padded P1 rejections")?;
    let mut total = 0_u64;
    for (reason, value) in rejected {
        let n = value
            .as_u64()
            .filter(|n| *n > 0)
            .ok_or("invalid rejection count")?;
        if !REASONS.contains(&reason.as_str()) {
            return Err(format!("unknown rejection reason {reason}"));
        }
        total = total.checked_add(n).ok_or("rejection count overflow")?;
    }
    // The sample bounds above make both differences safe. Only Exit can
    // prevent delivery, and warmup failures count too.
    let failed = runs - valid;
    let exits = rejected.get("Exit").and_then(Value::as_u64).unwrap_or(0);
    if exits < runs - samples || total < failed || total - failed > warmup {
        return Err("inconsistent padded P1 rejections".into());
    }
    if total > 0 {
        if !WALL.iter().all(|key| row.get(key) == Some(&Value::Null)) {
            return Err("rejected padded P1 run requires null wall timings".into());
        }
    } else {
        let [min, p50, p95, p99, max, first] = WALL.map(|key| time(row, key));
        let (min, max) = (min?, max?);
        if ![min, p50?, p95?, p99?, max].is_sorted() || !(min..=max).contains(&first?) {
            return Err("inconsistent padded P1 wall timings".into());
        }
    }
    let cpu = row.get("cpu").ok_or("missing padded P1 CPU result")?;
    if !cpu.is_null()
        && (count(cpu, "samples")? != runs
            || count(cpu, "resolution_ms")? != 10
            || time(cpu, "p50_ms")? > time(cpu, "p95_ms")?)
    {
        return Err("invalid padded P1 CPU run".into());
    }
    Ok(())
}

pub(super) fn render_padded(lines: &[&Value], out: &mut String) {
    if lines.is_empty() {
        return;
    }
    writeln!(out, "\nP1: `{HARNESS}`\n").unwrap();
    out.push_str("Any rejection, including during warmup, invalidates all wall percentiles. CPU timings come from a separate run.\n\n");
    let columns = [
        "provider",
        "sources",
        "attempted timed",
        "valid timed",
        "rejections",
        "wall p50 ms",
        "wall p95 ms",
        "wall p99 ms",
        "CPU p50 ms",
        "CPU p95 ms",
        "CPU resolution ms",
        "load average",
        "date",
    ];
    writeln!(
        out,
        "| {} |\n|{}",
        columns.join(" | "),
        " --- |".repeat(columns.len())
    )
    .unwrap();
    for line in lines {
        let row = &line["results"][0];
        let cpu = &row["cpu"];
        let reasons: Vec<_> = REASONS
            .iter()
            .filter_map(|key| row["rejected"].get(key).map(|n| format!("{key}: {n}")))
            .collect();
        let cells = [
            cell(&row["provider"]),
            cell(&row["sources"]),
            cell(&row["samples"]),
            cell(&row["valid"]),
            if reasons.is_empty() {
                "none".into()
            } else {
                reasons.join(", ")
            },
            cell(&row["p50_ms"]),
            cell(&row["p95_ms"]),
            cell(&row["p99_ms"]),
            cell(&cpu["p50_ms"]),
            cell(&cpu["p95_ms"]),
            cell(&cpu["resolution_ms"]),
            cell(&line["machine"]["load_average"]),
            cell(&line["date"]),
        ];
        writeln!(out, "| {} |", cells.join(" | ")).unwrap();
    }
}

fn complete() -> Value {
    json!({"provider":"claude","project":"synthetic padded-5000","sources":5000,"source_bytes":60000,
        "samples":3,"valid":3,"rejected":{},"first_ms":2,"min_ms":1,"p50_ms":2,"p95_ms":3,
        "p99_ms":3,"max_ms":3,"cpu":{"samples":3,"p50_ms":10,"p95_ms":20,"resolution_ms":10}})
}

fn rejected(samples: u64, valid: u64, reasons: Value) -> Value {
    let mut row = complete();
    row["samples"] = json!(samples);
    row["valid"] = json!(valid);
    row["rejected"] = reasons;
    for key in WALL {
        row[key] = Value::Null;
    }
    row
}

fn record(row: Value) -> String {
    hook_line(json!([row]))
        .replace("hook_latency", HARNESS)
        .replace(
            "\"params\":{}",
            r#""params":{"project":"padded-5000","provider":"all","runs":3,"warmup":1}"#,
        )
}

fn invalid(text: String) {
    assert!(
        std::panic::catch_unwind(|| parse(&text)).is_err(),
        "accepted {text}"
    );
}

#[test]
fn padded_p1_complete_and_rejected() {
    let mut timeout = rejected(3, 0, json!({"Timeout":3}));
    timeout["cpu"] = Value::Null;
    let rows = [
        complete(),
        rejected(3, 3, json!({"Drift":1})),
        timeout,
        rejected(2, 1, json!({"Timeout":1,"Exit":1})),
    ];
    let table = render(&rows.map(|row| parse(&record(row))));
    assert!(table.contains(
        "| claude | 5000 | 3 | 3 | none | 2 | 3 | 3 | 10 | 20 | 10 | 4 | 2026-12-14T09:00:00Z |"
    ));
    assert!(table.contains(
        "| 3 | 3 | Drift: 1 | not measured | not measured | not measured | 10 | 20 | 10 |"
    ));
    assert!(table.contains("| 3 | 0 | Timeout: 3 | not measured | not measured | not measured | not measured | not measured | not measured |"));
    assert!(table.contains("| 2 | 1 | Exit: 1, Timeout: 1 |"));
    assert!(table.contains("including during warmup"));
}

#[test]
fn padded_p1_rejects_inconsistent_counts() {
    for (samples, valid, reasons) in [
        (2, 3, json!({"Exit":1})),
        (4, 3, json!({"Exit":1})),
        (2, 2, json!({"Timeout":1})),
        (3, 1, json!({"Exit":1})),
        (3, 2, json!({"Exit":3})),
        (3, 2, json!({"Other":1})),
        (3, 2, json!({"Exit":0,"Drift":1})),
        (3, 2, json!({"Exit":1.0})),
        (3, 2, json!({"Exit":u64::MAX,"Timeout":2})),
    ] {
        invalid(record(rejected(samples, valid, reasons)));
    }
    for key in [
        "valid",
        "samples",
        "rejected",
        "sources",
        "source_bytes",
        "cpu",
        "provider",
        "project",
    ] {
        let mut row = complete();
        row.as_object_mut().unwrap().remove(key);
        invalid(record(row));
    }
    for (key, value) in [
        ("valid", json!("3")),
        ("samples", json!(3.0)),
        ("source_bytes", json!(0)),
        ("sources", json!(4999)),
        ("provider", json!("other")),
        ("project", json!("tests/data/basic")),
    ] {
        let mut row = complete();
        row[key] = value;
        invalid(record(row));
    }
    let line = record(complete());
    parse(&line.replace("\"all\"", "\"claude\""));
    for (from, to) in [
        ("\"all\"", "\"cursor\""),
        ("\"runs\":3", "\"runs\":0"),
        ("\"warmup\":1", "\"warmup\":false"),
        ("\"padded-5000\"", "\"basic\""),
        (HARNESS, "hook_latency"),
        ("2026-", "invalid-"),
        ("load_average", "load"),
    ] {
        invalid(line.replace(from, to));
    }
    invalid(line.replace("\"results\":[", &format!("\"results\":[{},", complete())));
}

#[test]
fn padded_p1_rejects_partial_times() {
    for key in WALL {
        for mut row in [complete(), rejected(3, 2, json!({"Timeout":1}))] {
            row.as_object_mut().unwrap().remove(key);
            invalid(record(row));
        }
        let mut row = rejected(3, 2, json!({"Timeout":1}));
        row[key] = complete()[key].clone();
        invalid(record(row));
    }
    for (valid, reasons) in [(2, json!({"Timeout":1})), (3, json!({"Exit":1}))] {
        let mut row = complete();
        row["valid"] = json!(valid);
        row["rejected"] = reasons;
        invalid(record(row));
    }
    for (key, n) in [
        ("min_ms", -1),
        ("first_ms", 4),
        ("p95_ms", 1),
        ("max_ms", 2),
    ] {
        let mut row = complete();
        row[key] = json!(n);
        invalid(record(row));
    }
    for (key, n) in [
        ("samples", 2),
        ("resolution_ms", 1),
        ("p50_ms", -1),
        ("p95_ms", 9),
    ] {
        let mut row = complete();
        row["cpu"][key] = json!(n);
        invalid(record(row.clone()));
        row["cpu"].as_object_mut().unwrap().remove(key);
        invalid(record(row));
    }
}

fn basic() -> Value {
    parse(&hook_line(
        json!([{"provider":"cursor","p50_ms":4,"p95_ms":5,"p99_ms":6}]),
    ))
}

#[test]
fn padded_p1_splits_both_input_orders() {
    let first = parse(&record(complete()));
    let second = parse(&record(complete()).replace("claude", "codex"));
    for lines in [
        [first.clone(), basic(), second.clone()],
        [basic(), first, second],
    ] {
        let table = render(&lines);
        let (_, padded) = table.split_once(&format!("P1: `{HARNESS}`")).unwrap();
        let (padded, legacy) = padded.split_once("P1: `hook_latency`").unwrap();
        assert!(padded.find("| claude |").unwrap() < padded.find("| codex |").unwrap());
        assert!(!padded.contains("cursor"));
        assert!(legacy.contains("| cursor | 4 | 5 | 6 |"));
        assert!(!legacy.contains("5000"));
    }
}

#[test]
fn padded_p1_preserves_basic() {
    invalid(hook_line(
        json!([{"p50_ms":null,"p95_ms":null,"p99_ms":null}]),
    ));
    invalid(hook_line(json!([complete()])));
    assert_eq!(
        render(&[basic()]),
        format!(
            "<!-- veryn:bench:begin -->\nMeasured on test/test, 2 logical CPUs, at commit aaaaaaaaaaaa (2026-12-14T09:00:00Z to 2026-12-14T09:00:00Z, UTC). Raw output: not measured.\n\nP1: `hook_latency`\n\n| provider | p50 ms | p95 ms | p99 ms | load average | date |\n| --- | --- | --- | --- | --- | --- |\n| cursor | 4 | 5 | 6 | 4 | 2026-12-14T09:00:00Z |\n\n{FALLBACK}\n<!-- veryn:bench:end -->"
        )
    );
}
