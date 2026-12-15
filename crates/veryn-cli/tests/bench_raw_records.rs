//! Reconcile the published P3 and P4 lines with the observations saved by the harnesses.
//! P3 omits exit codes (column five is a literal zero), output bytes, file counts
//! per root and the value of first_difference. Equal lengths cannot prove equal bytes.
//! P4 omits files, functions, deep, load average and the directory name of each
//! memory block. We can check throughput only against the published file count.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const RUN: &str = "benchmarks/results/raw/2026-12-14T190048Z";

fn records(metric: &str) -> BTreeMap<String, Vec<Value>> {
    let mut groups = BTreeMap::<String, Vec<Value>>::new();
    for entry in fs::read_dir(Path::new(ROOT).join("benchmarks/results")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
            continue;
        }
        for text in fs::read_to_string(path).unwrap().lines() {
            let line: Value = serde_json::from_str(text).unwrap();
            if line["metric"] == metric && line.get("raw") != Some(&Value::Null) {
                let path = line["raw"].as_str().expect("raw path");
                groups.entry(path.to_owned()).or_default().push(line);
            }
        }
    }
    groups
}

fn read(path: &str) -> String {
    fs::read_to_string(Path::new(ROOT).join(path)).unwrap()
}

fn number(row: &Value, dir: &str, field: &str) -> Result<u64, String> {
    row[field]
        .as_u64()
        .ok_or_else(|| format!("{dir}: invalid {field}"))
}

fn directory(row: &Value) -> Result<&str, String> {
    row["dir"]
        .as_str()
        .filter(|d| !d.is_empty())
        .ok_or_else(|| "missing dir".into())
}

fn same_directories<T, U>(
    published: &BTreeMap<&str, T>,
    observed: &BTreeMap<&str, U>,
) -> Result<(), String> {
    for dir in published.keys().chain(observed.keys()) {
        if !published.contains_key(dir) || !observed.contains_key(dir) {
            return Err(format!("{dir}: directory missing from results or raw rows"));
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Trial {
    Reference,
    Run { threads: u64, seed: u64 },
}

struct Observation {
    trial: Trial,
    bytes: [u64; 3],
    same: bool,
}

fn check_p3(line: &Value, raw: &str) -> Result<(), String> {
    let mut published = BTreeMap::new();
    for result in line["results"].as_array().ok_or("P3: missing results")? {
        let dir = directory(result)?;
        if published.insert(dir, result).is_some() {
            return Err(format!("{dir}: duplicate directory in results"));
        }
    }
    let mut observed = BTreeMap::<_, Vec<Observation>>::new();
    for text in raw.lines() {
        let fields: Vec<_> = text.split('\t').collect();
        let &[dir, kind, threads, seed, "0", stdout, stderr, stats, tag] = fields.as_slice() else {
            return Err(format!("{}: invalid P3 columns", fields[0]));
        };
        let length = |n: &str| {
            n.parse::<u64>()
                .map_err(|_| format!("{dir}: invalid byte count"))
        };
        let trial = match (kind, threads, seed) {
            ("reference", "-", "-") => Trial::Reference,
            ("run", t, s) => Trial::Run {
                threads: t.parse().map_err(|_| format!("{dir}: invalid threads"))?,
                seed: s.parse().map_err(|_| format!("{dir}: invalid seed"))?,
            },
            _ => return Err(format!("{dir}: invalid kind, threads or seed")),
        };
        let same = tag == "same";
        if !same
            && (kind != "run"
                || !tag.split_once('@').is_some_and(|(field, offset)| {
                    matches!(field, "stdout" | "stderr" | "stats") && offset.parse::<u64>().is_ok()
                        || (field, offset) == ("status", "-")
                }))
        {
            return Err(format!("{dir}: invalid tag {tag}"));
        }
        observed.entry(dir).or_default().push(Observation {
            trial,
            bytes: [length(stdout)?, length(stderr)?, length(stats)?],
            same,
        });
    }
    same_directories(&published, &observed)?;
    let params = &line["params"];
    let first = published.keys().next().ok_or("P3: empty results")?;
    if number(params, first, "roots")? != published.len() as u64 {
        return Err(format!("{first}: incorrect roots"));
    }
    let runs = number(params, first, "runs_per_root")?;
    let seeds = number(params, first, "seeds")?;
    let threads = params["threads"]
        .as_array()
        .ok_or_else(|| format!("{first}: invalid threads"))?;
    if runs > raw.lines().count() as u64
        || seeds
            .checked_mul(threads.len() as u64)
            .and_then(|n| n.checked_add(1))
            != Some(runs)
    {
        return Err(format!("{first}: invalid runs_per_root"));
    }
    let mut expected = vec![Trial::Reference];
    for thread in threads {
        let t = thread
            .as_u64()
            .ok_or_else(|| format!("{first}: invalid threads"))?;
        for seed in 1..=seeds {
            expected.push(Trial::Run { threads: t, seed });
        }
    }
    expected.sort_unstable();
    for (dir, result) in published {
        let rows = &observed[dir];
        if rows.len() as u64 != runs || number(result, dir, "runs")? != runs {
            return Err(format!("{dir}: incorrect runs"));
        }
        let mut keys: Vec<_> = rows.iter().map(|r| r.trial).collect();
        keys.sort_unstable();
        if keys != expected {
            return Err(format!("{dir}: incorrect kind, threads or seed"));
        }
        let reference = rows
            .iter()
            .find(|r| r.trial == Trial::Reference)
            .ok_or_else(|| format!("{dir}: missing reference"))?;
        if rows.iter().any(|r| r.same && r.bytes != reference.bytes) {
            return Err(format!("{dir}: byte counts differ for a same tag"));
        }
        let differences = rows.iter().filter(|r| !r.same).count() as u64;
        let identical = differences == 0;
        if result["identical"] != identical {
            return Err(format!("{dir}: incorrect identical"));
        }
        let distinct = number(result, dir, "distinct_outputs")?;
        let minimum = if identical { 1 } else { 2 };
        if !(minimum..=1 + differences).contains(&distinct) {
            return Err(format!("{dir}: incorrect distinct_outputs"));
        }
        if result.get("first_difference").map(Value::is_null) != Some(identical) {
            return Err(format!("{dir}: incorrect first_difference"));
        }
    }
    Ok(())
}

#[derive(Default)]
struct Samples {
    warmup: usize,
    timed: Vec<f64>,
    memory: Vec<u64>,
    in_memory: bool,
}

fn memory_line(dir: &str, samples: &mut Samples, text: &str) -> Result<(), String> {
    // The time output has no directory name. Its position after the last timed
    // sample is the only evidence linking it to this directory.
    let fields: Vec<_> = text.split_whitespace().collect();
    if samples.timed.is_empty() || !text.starts_with(char::is_whitespace) {
        return Err(format!("{dir}: unexpected memory block"));
    }
    samples.in_memory = true;
    match fields.as_slice() {
        [real, "real", user, "user", sys, "sys"]
            if [real, user, sys]
                .iter()
                .all(|v| v.parse::<f64>().is_ok_and(|n| n.is_finite() && n >= 0.0)) => {}
        [n, rest @ ..] => {
            let value = n
                .parse::<u64>()
                .map_err(|_| format!("{dir}: invalid memory value"))?;
            match rest.join(" ").as_str() {
                "maximum resident set size" => samples.memory.push(value),
                "average shared memory size"
                | "average unshared data size"
                | "average unshared stack size"
                | "page reclaims"
                | "page faults"
                | "swaps"
                | "block input operations"
                | "block output operations"
                | "messages sent"
                | "messages received"
                | "signals received"
                | "voluntary context switches"
                | "involuntary context switches"
                | "instructions retired"
                | "cycles elapsed"
                | "peak memory footprint" => (),
                _ => return Err(format!("{dir}: invalid memory row {text}")),
            }
        }
        _ => return Err(format!("{dir}: empty memory row")),
    }
    Ok(())
}

fn parse_samples(raw: &str) -> Result<BTreeMap<&str, Samples>, String> {
    let mut groups = BTreeMap::<&str, Samples>::new();
    let mut current = None;
    for text in raw.lines() {
        let Some(quoted) = text.strip_prefix('"') else {
            let dir = current.ok_or_else(|| format!("P4: missing quoted directory in {text}"))?;
            memory_line(dir, groups.get_mut(dir).unwrap(), text)?;
            continue;
        };
        let (dir, values) = quoted
            .rsplit_once("\" ")
            .ok_or_else(|| format!("{text}: invalid directory"))?;
        if current != Some(dir) && groups.contains_key(dir) {
            return Err(format!("{dir}: directory rows are split"));
        }
        current = Some(dir);
        let samples = groups.entry(dir).or_default();
        if samples.in_memory {
            return Err(format!("{dir}: sample after memory block"));
        }
        let fields: Vec<_> = values.split(' ').collect();
        let &[phase, index, value] = fields.as_slice() else {
            return Err(format!("{dir}: invalid sample columns"));
        };
        if index.parse::<usize>().ok() != Some(samples.warmup + samples.timed.len() + 1) {
            return Err(format!("{dir}: incorrect index {index}"));
        }
        if !value.split_once('.').is_some_and(|(a, b)| {
            !a.is_empty() && b.len() == 1 && a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit())
        }) {
            return Err(format!("{dir}: invalid ms {value}"));
        }
        let ms = value
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite())
            .ok_or_else(|| format!("{dir}: invalid ms"))?;
        match phase {
            "warmup" if samples.timed.is_empty() => samples.warmup += 1,
            "timed" => samples.timed.push(ms),
            _ => return Err(format!("{dir}: invalid phase {phase}")),
        }
    }
    Ok(groups)
}

fn check_p4(lines: &[&Value], raw: &str) -> Result<(), String> {
    let mut published = BTreeMap::new();
    for line in lines {
        let Some([result]) = line["results"].as_array().map(Vec::as_slice) else {
            return Err("P4: expected one directory per line".into());
        };
        let dir = directory(result)?;
        if published.insert(dir, (&line["params"], result)).is_some() {
            return Err(format!("{dir}: duplicate directory"));
        }
        let peak = result
            .get("peak_rss_bytes")
            .ok_or_else(|| format!("{dir}: missing peak_rss_bytes"))?;
        if !peak.is_null() && result["rss_source"] != "/usr/bin/time -l" {
            return Err(format!(
                "{dir}: unsupported rss_source {}",
                result["rss_source"]
            ));
        }
    }
    if published.is_empty() {
        return Err("P4: no published directories".into());
    }
    let mut groups = parse_samples(raw)?;
    same_directories(&published, &groups)?;
    for (dir, (params, result)) in published {
        let mut samples = groups.remove(dir).unwrap();
        if number(params, dir, "warmup")? != samples.warmup as u64 {
            return Err(format!("{dir}: incorrect warmup"));
        }
        let timed = &mut samples.timed;
        if timed.is_empty() || number(params, dir, "runs")? != timed.len() as u64 {
            return Err(format!("{dir}: incorrect runs"));
        }
        let first = timed[0];
        timed.sort_unstable_by(f64::total_cmp);
        let rank = |percent: usize| timed[(timed.len() * percent).div_ceil(100) - 1];
        for (field, value) in [
            ("first_ms", first),
            ("p50_ms", rank(50)),
            ("p95_ms", rank(95)),
            ("p99_ms", rank(99)),
            ("min_ms", timed[0]),
            ("max_ms", timed[timed.len() - 1]),
        ] {
            if result[field].as_f64() != Some(value) {
                return Err(format!("{dir}: incorrect {field}, expected {value}"));
            }
        }
        let files = number(result, dir, "files")?;
        let rate = &result["files_per_second"];
        if files > 0 && rank(50) > 0.0 {
            let expected = files as f64 * 1000.0 / rank(50);
            // Without float_roundtrip, serde_json can parse a 17-digit number
            // one unit off in the last place. Only throughput needs a tolerance.
            if !rate
                .as_f64()
                .is_some_and(|n| (n - expected).abs() <= 1e-12 * expected)
            {
                return Err(format!("{dir}: incorrect files_per_second"));
            }
        } else if !rate.is_null() {
            return Err(format!("{dir}: expected null files_per_second"));
        }
        if !result["peak_rss_bytes"].is_null()
            && samples.memory != [number(result, dir, "peak_rss_bytes")?]
        {
            return Err(format!("{dir}: incorrect peak_rss_bytes"));
        }
    }
    Ok(())
}

#[test]
fn p3_raw_rows_match_published_lines() {
    let mut lines = 0;
    let mut rows = 0;
    for (path, group) in records("P3") {
        let raw = read(&path);
        rows += raw.lines().count();
        for line in group {
            check_p3(&line, &raw).unwrap_or_else(|e| panic!("{path}: {e}"));
            lines += 1;
        }
    }
    assert!(
        lines >= 4 && rows >= 8052,
        "found {lines} P3 lines and {rows} raw rows"
    );
}

fn p4(lines: &[Value], raw: &str) -> Result<(), String> {
    check_p4(&lines.iter().collect::<Vec<_>>(), raw)
}

#[test]
fn p4_raw_samples_reproduce_published_lines() {
    let groups = records("P4");
    let mut lines = 0;
    for (path, group) in &groups {
        p4(group, &read(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
        lines += group.len();
    }
    assert!(
        groups.len() >= 4 && lines >= 10,
        "found {} P4 files and {lines} lines",
        groups.len()
    );
}

fn committed_p3() -> (Value, String) {
    let path = format!("{RUN}/p3.txt");
    let mut group = records("P3").remove(&path).unwrap();
    let line = group.remove(0);
    let raw = read(&path);
    check_p3(&line, &raw).unwrap();
    (line, raw)
}

fn committed_p4() -> (Vec<Value>, String) {
    let path = format!("{RUN}/p4.txt");
    let group = records("P4").remove(&path).unwrap();
    let raw = read(&path);
    p4(&group, &raw).unwrap();
    (group, raw)
}

fn rejects(result: Result<(), String>, dir: &str, field: &str) {
    let error = result.unwrap_err();
    assert!(
        error.contains(dir) && error.contains(field),
        "expected {dir} and {field} in {error}"
    );
}

const BASH: &str = "fixtures/conformance/bash";

#[test]
fn p3_rejects_duplicate_replacing_an_observation() {
    let (line, raw) = committed_p3();
    let row = |seed| {
        raw.lines()
            .find(|r| r.starts_with(&format!("{BASH}\trun\t1\t{seed}\t")))
            .unwrap()
    };
    let duplicate = raw.replacen(row(2), row(1), 1);
    assert_eq!(duplicate.lines().count(), 2013);
    rejects(check_p3(&line, &duplicate), BASH, "seed");
}

#[test]
fn p3_rejects_missing_root() {
    let (mut line, raw) = committed_p3();
    let missing = raw
        .lines()
        .filter(|s| !s.starts_with(&format!("{BASH}\t")))
        .collect::<Vec<_>>()
        .join("\n");
    rejects(check_p3(&line, &missing), BASH, "directory");
    line["results"]
        .as_array_mut()
        .unwrap()
        .retain(|r| r["dir"] != BASH);
    rejects(check_p3(&line, &raw), BASH, "directory");
}

#[test]
fn p3_rejects_changed_output_reported_as_identical() {
    let (mut line, raw) = committed_p3();
    let row = raw
        .lines()
        .find(|s| s.starts_with(&format!("{BASH}\trun\t")))
        .unwrap();
    let changed = raw.replacen(row, &row.replace("\tsame", "\tstdout@12"), 1);
    rejects(check_p3(&line, &changed), BASH, "identical");
    let index = line["results"]
        .as_array()
        .unwrap()
        .iter()
        .position(|v| v["dir"] == BASH)
        .unwrap();
    let result = &mut line["results"][index];
    result["identical"] = json!(false);
    result["distinct_outputs"] = json!(2);
    result["first_difference"] = json!({"field":"stdout","offset":12,"threads":1,"seed":1});
    check_p3(&line, &changed).unwrap();
    let mut changed_line = line.clone();
    changed_line["results"][index]["first_difference"] = Value::Null;
    rejects(check_p3(&changed_line, &changed), BASH, "first_difference");
    line["results"][index]["distinct_outputs"] = json!(3);
    rejects(check_p3(&line, &changed), BASH, "distinct_outputs");
}

fn fixtures_result(lines: &mut [Value]) -> &mut Value {
    lines
        .iter_mut()
        .map(|line| &mut line["results"][0])
        .find(|result| result["dir"] == "fixtures")
        .unwrap()
}

#[test]
fn p4_rejects_warmup_in_percentile() {
    let (lines, raw) = committed_p4();
    assert!(raw.starts_with("\"fixtures\" warmup 1 1577.3\n"));
    for field in ["p95_ms", "p99_ms", "max_ms"] {
        let mut changed = lines.clone();
        fixtures_result(&mut changed)[field] = json!(1577.3);
        rejects(p4(&changed, &raw), "fixtures", field);
    }
    rejects(
        p4(&lines, &raw.replacen("warmup", "timed", 1)),
        "fixtures",
        "warmup",
    );
}

#[test]
fn p4_rejects_swapped_directories() {
    let (lines, raw) = committed_p4();
    let swapped = raw
        .replace("\"fixtures\"", "\"other\"")
        .replace("\"crates\"", "\"fixtures\"")
        .replace("\"other\"", "\"crates\"");
    rejects(p4(&lines, &swapped), "crates", "first_ms");
    let mut reordered = lines.clone();
    reordered.reverse();
    p4(&reordered, &raw).unwrap();

    let block = |dir: &str| {
        let start = raw.find(&format!("\"{dir}\" timed 11 ")).unwrap();
        let (_, tail) = raw[start..].split_once('\n').unwrap();
        tail.split_once('"').map_or(tail, |(memory, _)| memory)
    };
    let a = block("fixtures");
    let b = block("crates");
    let swapped = raw
        .replace(a, "<memory>")
        .replace(b, a)
        .replace("<memory>", b);
    rejects(p4(&lines, &swapped), "crates", "peak_rss_bytes");
}

#[test]
fn raw_records_reject_malformed_rows() {
    let (line, raw) = committed_p3();
    let changed_bytes = raw.replacen("\trun\t1\t1\t0\t1709\t", "\trun\t1\t1\t0\t1710\t", 1);
    rejects(check_p3(&line, &changed_bytes), BASH, "byte counts");
    rejects(
        check_p3(&line, &raw.replacen("\tsame\n", "\n", 1)),
        BASH,
        "columns",
    );
    rejects(check_p3(&line, ""), BASH, "directory");
    for tag in ["stdout@12", "invalid"] {
        let bad_reference = raw.replacen("\tsame\n", &format!("\t{tag}\n"), 1);
        rejects(check_p3(&line, &bad_reference), BASH, "tag");
    }
    let (lines, raw) = committed_p4();
    rejects(
        p4(&lines, &raw.replacen("timed 2 ", "timed 3 ", 1)),
        "fixtures",
        "index",
    );
    rejects(
        p4(&lines, &raw.replacen("warmup", "cold", 1)),
        "fixtures",
        "phase",
    );
    rejects(p4(&lines, ""), "crates", "directory");
    rejects(p4(&lines, &format!("{raw}invalid\n")), "crates", "memory");
}

#[test]
fn p4_rejects_unverified_memory_and_throughput() {
    let (lines, raw) = committed_p4();
    let mut changed = lines.clone();
    fixtures_result(&mut changed)["files_per_second"] = json!(1.0);
    rejects(p4(&changed, &raw), "fixtures", "files_per_second");

    let mut changed = lines.clone();
    fixtures_result(&mut changed)["rss_source"] = json!("/usr/bin/time -v");
    rejects(p4(&changed, &raw), "fixtures", "/usr/bin/time -v");

    let mut changed = lines.clone();
    fixtures_result(&mut changed)
        .as_object_mut()
        .unwrap()
        .remove("peak_rss_bytes");
    rejects(p4(&changed, &raw), "fixtures", "peak_rss_bytes");

    let rss = raw
        .lines()
        .find(|s| s.ends_with("maximum resident set size"))
        .unwrap();
    for replacement in [String::new(), format!("{rss}\n{rss}\n")] {
        let changed = raw.replacen(&format!("{rss}\n"), &replacement, 1);
        rejects(p4(&lines, &changed), "fixtures", "peak_rss_bytes");
    }
}
