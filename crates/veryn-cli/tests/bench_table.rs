use serde_json::{Value, json};
use std::fmt::Write;
use std::path::{Component, Path, PathBuf};
use std::{env, fs};

#[path = "bench_docs.rs"]
mod bench_docs;
#[path = "bench_table/padded_p1.rs"]
mod padded_p1;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const FALLBACK: &str =
    "S1 and S2 are not in this run: the soundness harness had not merged when it was measured.";

fn files() -> Vec<PathBuf> {
    let paths: Vec<_> = fs::read_dir(Path::new(ROOT).join("benchmarks/results"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .collect();
    assert!(!paths.is_empty());
    paths
}

fn newest(paths: &[PathBuf]) -> &Path {
    paths.iter().max().unwrap()
}

fn clean_commit(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        s.len() == 40
            && s.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    })
}

fn parse(line: &str) -> Value {
    let v: Value = serde_json::from_str(line).unwrap();
    let keys = bench_docs::RESULT_KEYS;
    assert_eq!(v.as_object().unwrap().len(), keys.len());
    let positions = keys.map(|key| {
        assert!(v.get(key).is_some());
        line.find(&format!("\"{key}\":")).unwrap()
    });
    assert!(positions.is_sorted());
    assert_eq!(v["schema"], "verynbench/0");
    assert!(matches!(
        v["metric"].as_str().unwrap(),
        "S1" | "S2" | "P1" | "P2" | "P3" | "E1" | "P4" | "B1" | "F5" | "B2"
    ));
    assert!(clean_commit(&v["commit"]));
    if v["harness"] == padded_p1::HARNESS {
        padded_p1::validate(&v).unwrap();
    } else if v["metric"] == "P1" {
        assert!(v["params"].get("project").is_none());
        let rows = v["results"].as_array().unwrap();
        assert!(!rows.is_empty());
        for row in rows {
            assert!(row.get("project").is_none() || row["project"] == "tests/data/basic");
            let percentiles = ["p50_ms", "p95_ms", "p99_ms"].map(|key| {
                row[key]
                    .as_f64()
                    .unwrap_or_else(|| panic!("missing or invalid P1 {key}"))
            });
            assert!(percentiles.is_sorted(), "unordered P1 percentiles");
        }
    }
    let date = v["date"].as_str().unwrap();
    let pattern = "####-##-##T##:##:##Z";
    assert_eq!(date.len(), pattern.len());
    assert!(
        date.bytes()
            .zip(pattern.bytes())
            .all(|(b, p)| if p == b'#' {
                b.is_ascii_digit()
            } else {
                b == p
            })
    );
    for key in ["os", "arch", "logical_cpus", "load_average"] {
        assert!(v["machine"].get(key).is_some());
    }
    for prefix in [concat!("/Us", "ers/"), "/private/", "/home/"] {
        assert!(!line.contains(prefix) && !v.to_string().contains(prefix));
    }
    v
}

fn read(path: &Path) -> Vec<Value> {
    let lines: Vec<_> = fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(parse)
        .collect();
    let first = &lines[0];
    for line in &lines {
        assert_eq!(line["commit"], first["commit"]);
        for key in ["os", "arch", "logical_cpus"] {
            assert_eq!(line["machine"][key], first["machine"][key]);
        }
    }
    lines
}

fn hard_zero(line: &Value) -> bool {
    let mut totals = line["results"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["lane"] == "all");
    totals.next().is_some_and(|row| row["false_passes"] == 0) && totals.next().is_none()
}

fn cell(v: &Value) -> String {
    match v {
        Value::Null => "not measured".into(),
        Value::Bool(b) => if *b { "yes" } else { "no" }.into(),
        Value::String(s) => s.replace('|', "\\|"),
        _ => v.to_string(),
    }
}

fn throughput(value: &Value) -> String {
    if value.is_null() {
        return "not measured".into();
    }
    let rate = value.as_f64().expect("numeric P4 throughput");
    if rate > 0.0 && rate < 0.05 {
        "<0.1".into()
    } else {
        format!("{rate:.1}")
    }
}

fn render(lines: &[Value]) -> String {
    let first = &lines[0];
    let machine = &first["machine"];
    let dates = lines.iter().map(|l| l["date"].as_str().unwrap());
    let mut raw = Vec::new();
    for path in lines.iter().filter_map(|l| l["raw"].as_str()) {
        let path = format!("`{path}`");
        if !raw.contains(&path) {
            raw.push(path);
        }
    }
    let mut out = format!(
        "<!-- veryn:bench:begin -->\nMeasured on {}/{}, {} logical CPUs, at commit {} ({} to {}, UTC). Raw output: {}.\n",
        cell(&machine["os"]),
        cell(&machine["arch"]),
        cell(&machine["logical_cpus"]),
        &first["commit"].as_str().unwrap()[..12],
        dates.clone().min().unwrap(),
        dates.max().unwrap(),
        if raw.is_empty() {
            "not measured".into()
        } else {
            raw.join(", ")
        }
    );
    let mut shallow = false;
    for metric in ["S1", "S2", "P1", "P3", "P4", "B1", "F5", "B2"] {
        let mut group: Vec<_> = lines.iter().filter(|l| l["metric"] == metric).collect();
        if metric == "P1" {
            let padded: Vec<_> = group
                .extract_if(.., |l| l["harness"] == padded_p1::HARNESS)
                .collect();
            padded_p1::render_padded(&padded, &mut out);
        }
        let Some(line) = group.first() else { continue };
        writeln!(out, "\n{metric}: `{}`\n", line["harness"].as_str().unwrap()).unwrap();
        if metric == "F5" {
            render_f5(&group, &mut out);
            continue;
        }
        if metric == "S1"
            && let Some(corpus) = line["params"]["corpus"].as_str()
        {
            writeln!(out, "S1 corpus: `{corpus}`\n").unwrap();
        }
        if metric == "P4" {
            out.push_str(
                "`first ms` is the first timed run, not a cold start. The harness excludes the \
                 warmup runs (`params.warmup` in the results line) from every timing column; \
                 the raw file keeps their times. The table rounds files per second to one \
                 decimal place and shows positive rates below 0.05 as `<0.1`.\n\n",
            );
        }
        let columns: &[&str] = match metric {
            "S1" => &[
                "lane",
                "n",
                "credible_n",
                "families",
                "false_passes",
                "credible_wilson_high",
            ],
            "S2" => &["lane", "ran", "not_run", "unknown_rate", "silent_unknowns"],
            "P1" => &[
                "provider",
                "p50_ms",
                "p95_ms",
                "p99_ms",
                "load_average",
                "date",
            ],
            "B1" => &["status", "lanes"],
            "B2" => &[
                "pairs",
                "calls",
                "tp",
                "fn",
                "fp",
                "tn",
                "agreement_permille",
                "kappa_permille",
                "judge_unparsed",
                "judge_failed",
                "passed",
            ],
            "P3" => &[
                "roots",
                "total_runs",
                "runs_per_root",
                "threads",
                "seeds",
                "roots_with_more_than_one_distinct_output",
            ],
            _ => &[
                "dir",
                "files",
                "functions",
                "deep",
                "first_ms",
                "p50_ms",
                "p95_ms",
                "p99_ms",
                "files_per_second",
                "peak_rss_bytes",
                "load_average",
            ],
        };
        let header = columns
            .join(" | ")
            .replace('_', " ")
            .replace("wilson high", "Wilson upper bound")
            .replace("rss", "RSS")
            .replace("unknown", "Unknown");
        writeln!(out, "| {header} |\n|{}", " --- |".repeat(columns.len())).unwrap();
        for report in group {
            let rows = report["results"].as_array().unwrap();
            assert!(!rows.is_empty());
            if metric == "P3" {
                let params = &report["params"];
                let total: u64 = rows.iter().map(|r| r["runs"].as_u64().unwrap()).sum();
                let differing = rows
                    .iter()
                    .filter(|r| r["distinct_outputs"].as_u64().unwrap() > 1)
                    .count();
                writeln!(
                    out,
                    "| {} | {total} | {} | {} | {} | {differing} |",
                    cell(&params["roots"]),
                    cell(&params["runs_per_root"]),
                    cell(&params["threads"]),
                    cell(&params["seeds"])
                )
                .unwrap();
                continue;
            }
            let mut ordered: Vec<_> = rows.iter().collect();
            ordered.sort_by_key(|row| row["lane"] == "all");
            for row in ordered {
                shallow |= metric == "P4" && row["deep"] == false;
                let cells: Vec<_> = columns
                    .iter()
                    .map(|&key| {
                        let source = match key {
                            "load_average" => &report["machine"],
                            "date" => report,
                            _ => row,
                        };
                        if metric == "S1"
                            && matches!(key, "credible_n" | "families" | "credible_wilson_high")
                            && source[key].is_null()
                        {
                            return "-".into();
                        }
                        let value = source
                            .get(key)
                            .unwrap_or_else(|| panic!("missing {metric} field {key}"));
                        if metric == "P4" && key == "files_per_second" {
                            throughput(value)
                        } else {
                            cell(value)
                        }
                    })
                    .collect();
                writeln!(out, "| {} |", cells.join(" | ")).unwrap();
            }
        }
    }
    if shallow {
        out.push_str(
            "\ndeep `no`: the directory has no policy, so only discovery and syntax ran.\n",
        );
    }
    if !lines
        .iter()
        .any(|l| l["metric"] == "S1" || l["metric"] == "S2")
    {
        writeln!(out, "\n{FALLBACK}").unwrap();
    }
    out.push_str("<!-- veryn:bench:end -->");
    out
}

#[test]
fn bench_table_block_is_current() {
    let expected = render(&read(newest(&files())));
    let path = Path::new(ROOT).join("benchmarks/README.md");
    let doc = fs::read_to_string(&path).unwrap();
    let (before, rest) = doc.split_once("## Measured results\n").unwrap();
    let (body, after) = rest.split_once("\n## ").unwrap();
    if env::var("VERYN_BLESS_BENCH").as_deref() == Ok("1") {
        fs::write(
            path,
            format!("{before}## Measured results\n\n{expected}\n\n## {after}"),
        )
        .unwrap();
        panic!("bench table rewritten; rerun without VERYN_BLESS_BENCH");
    }
    assert_eq!(body, format!("\n{expected}\n"));
}

#[test]
fn bench_results_lines_are_valid() {
    for file in files() {
        read(&file);
    }
}

#[test]
fn bench_results_raw_files_exist() {
    for line in files().iter().flat_map(|file| read(file)) {
        if !line["raw"].is_null() {
            let raw = line["raw"].as_str().unwrap();
            assert!(raw.starts_with("benchmarks/results/raw/"));
            assert!(
                Path::new(raw)
                    .components()
                    .all(|p| matches!(p, Component::Normal(_)))
            );
            let meta = fs::metadata(Path::new(ROOT).join(raw)).unwrap();
            assert!(meta.is_file() && meta.len() > 0);
        }
    }
}

#[test]
fn bench_results_s1_hard_zero() {
    for line in files().iter().flat_map(|file| read(file)) {
        if line["metric"] == "S1" {
            assert!(hard_zero(&line));
        }
    }
    assert!(!hard_zero(
        &json!({"results":[{"lane":"all","false_passes":1}]})
    ));
    assert!(!hard_zero(&json!({"results":[]})));
}

fn sample(metric: &str, row: Value) -> Value {
    json!({"metric":metric, "harness":"example", "date":"2026-12-14T00:00:00Z","raw":"example.txt",
        "commit":"a".repeat(40), "machine":{"os":"test","arch":"test","logical_cpus":2,"load_average":1},
        "results":[row], "params":{"roots":1,"runs_per_root":2,"threads":[1],"seeds":1}})
}

fn perf() -> Value {
    sample(
        "P4",
        json!({"dir":"fixtures","files":3,"functions":4,"deep":false,
        "first_ms":5,"p50_ms":6,"p95_ms":null,"p99_ms":7,"files_per_second":8,"peak_rss_bytes":null}),
    )
}

#[test]
fn bench_table_p4_display_precision() {
    for (rate, expected) in [
        (json!(241.93548387096774), "241.9"),
        (json!(241.93548387096777), "241.9"),
        (json!(8), "8.0"),
        (json!(0), "0.0"),
        (json!(0.0001), "<0.1"),
        (json!(0.0499), "<0.1"),
        (json!(0.05), "0.1"),
        (Value::Null, "not measured"),
    ] {
        let mut report = perf();
        report["results"][0]["files_per_second"] = rate;
        let table = render(&[report]);
        let row = table
            .lines()
            .find(|s| s.starts_with("| fixtures |"))
            .unwrap();
        assert_eq!(row.split(" | ").nth(8), Some(expected), "{row}");
    }
}

#[test]
fn bench_docs_raw_path_base() {
    let root = Path::new(ROOT);
    let doc = fs::read_to_string(root.join("benchmarks/README.md")).unwrap();
    let field = doc
        .lines()
        .find(|line| line.starts_with("| `raw` |"))
        .unwrap();
    assert!(field.contains("relative to the repository root"), "{field}");
    assert!(field.contains("or `null`"), "{field}");

    let example = files()
        .iter()
        .flat_map(|path| read(path))
        .find(|line| line["raw"].is_string())
        .expect("at least one saved raw path");
    let raw = example["raw"].as_str().unwrap();
    assert!(
        raw.starts_with("benchmarks/results/raw/") && root.join(raw).is_file(),
        "{raw}"
    );
}

#[test]
fn bench_table_renders_null_as_not_measured() {
    let table = render(&[perf()]);
    assert!(table.contains(
        "P4: `example`\n\n`first ms` is the first timed run, not a cold start. The harness \
         excludes the warmup runs (`params.warmup` in the results line) from every timing \
         column; the raw file keeps their times. The table rounds files per second to one \
         decimal place and shows positive rates below 0.05 as `<0.1`.\n\n| dir |"
    ));
    assert_eq!(table.matches("not measured").count(), 2);
    assert!(
        table.contains(
            "| fixtures | 3 | 4 | no | 5 | 6 | not measured | 7 | 8.0 | not measured | 1 |"
        )
    );
    assert!(table.contains("deep `no`:"));
}

#[test]
fn bench_table_s1_caption_names_corpus() {
    for corpus in ["fixtures/conformance", "fixtures/soundness"] {
        let mut line = sample("S1", json!({"lane":"all", "n":1, "false_passes":0}));
        line["params"]["corpus"] = json!(corpus);
        assert!(render(&[line]).contains(&format!("S1 corpus: `{corpus}`")));
    }
}

#[test]
fn bench_table_s1_shows_credible_columns() {
    let lines = [
        sample(
            "S1",
            json!({"lane":"zero","n":12,"false_passes":0,"wilson_high":0.2425,
            "credible_n":0,"families":0,"credible_wilson_high":null}),
        ),
        sample(
            "S1",
            json!({"lane":"legacy","n":12,"false_passes":0,"wilson_high":0.2425}),
        ),
        sample(
            "S1",
            json!({"lane":"paired","n":12,"false_passes":0,"wilson_high":0.2425,
            "credible_n":2,"families":1,"credible_wilson_high":0.6576}),
        ),
    ];
    let table = render(&lines);
    assert!(table.contains("| zero | 12 | 0 | 0 | 0 | - |"));
    assert!(table.contains("| legacy | 12 | - | - | 0 | - |"));
    assert!(table.contains("| paired | 12 | 2 | 1 | 0 | 0.6576 |"));
}

#[test]
fn bench_table_footnote_when_soundness_missing() {
    let mut lines = vec![sample("P3", json!({"runs":2,"distinct_outputs":1})), perf()];
    assert!(render(&lines).contains(FALLBACK));
    lines.push(sample(
        "S1",
        json!({"lane":"all","n":5,"false_passes":0,"rate":0,"wilson_high":0.4}),
    ));
    lines.push(sample(
        "S2",
        json!({"lane":"all","ran":5,"not_run":0,"unknown_rate":0,"silent_unknowns":0}),
    ));
    assert!(!render(&lines).contains(FALLBACK));
}

#[test]
fn bench_table_rejects_dirty_commit() {
    let sha = "a".repeat(40);
    assert!(clean_commit(&json!(sha)));
    for invalid in [
        json!(format!("{sha}+dirty")),
        Value::Null,
        json!(&sha[..39]),
        json!(sha.to_uppercase()),
    ] {
        assert!(!clean_commit(&invalid));
    }
}

#[test]
fn bench_table_picks_newest_file() {
    let paths = [
        "2026-12-13.jsonl",
        "2026-12-14.jsonl",
        "2026-12-14T123000Z.jsonl",
        "2026-12-14T091000Z.jsonl",
        "2026-12-15.jsonl",
    ]
    .map(PathBuf::from);
    assert_eq!(newest(&paths[..2]), paths[1]);
    assert_eq!(newest(&paths[..4]), paths[2]);
    assert_eq!(newest(&paths), paths[4]);
}

#[test]
fn bench_table_renders_breadth() {
    let mut report = sample("B1", json!({"status":"all passed","lanes":0,"names":[]}));
    report["raw"] = Value::Null;
    report["results"]
        .as_array_mut()
        .unwrap()
        .push(json!({"status":"total","lanes":20}));
    let table = render(&[report]);
    assert!(table.contains("B1: `example`\n\n| status | lanes |"));
    assert!(table.contains("| all passed | 0 |\n| total | 20 |"));
    assert!(table.contains("Raw output: not measured."));
}

#[test]
fn bench_table_keeps_deep_and_shallow_rows() {
    let mut deep = perf();
    deep["results"][0]["deep"] = json!(true);
    deep["results"][0]["dir"] = json!("policy");
    let table = render(&[perf(), deep]);
    assert_eq!(table.matches("P4: `example`").count(), 1);
    assert_eq!(table.matches("`example.txt`").count(), 1);
    assert!(table.contains("| fixtures | 3 | 4 | no |"));
    assert!(table.contains("| policy | 3 | 4 | yes |"));
}

fn hook_line(results: Value) -> String {
    format!(
        r#"{{"schema":"verynbench/0","metric":"P1","harness":"hook_latency","veryn_version":"0","commit":"{}","date":"2026-12-14T09:00:00Z","machine":{{"os":"test","arch":"test","logical_cpus":2,"load_average":4}},"params":{{}},"results":{results},"raw":null}}"#,
        "a".repeat(40)
    )
}

#[test]
fn bench_table_renders_hook_latency() {
    let report = parse(&hook_line(
        json!([{"provider":"claude","p50_ms":1,"p95_ms":2,"p99_ms":3}]),
    ));
    let table = render(&[report]);
    assert!(table.contains(
        "P1: `hook_latency`\n\n| provider | p50 ms | p95 ms | p99 ms | load average | date |"
    ));
    assert!(table.contains("| claude | 1 | 2 | 3 | 4 | 2026-12-14T09:00:00Z |"));
}

#[test]
fn bench_results_reject_invalid_hook_latency() {
    let valid = json!({"p50_ms":1,"p95_ms":2,"p99_ms":2});
    parse(&hook_line(json!([valid])));
    let reject = |rows| {
        let line = hook_line(rows);
        assert!(std::panic::catch_unwind(|| parse(&line)).is_err(), "{line}");
    };
    reject(json!([]));
    for key in ["p50_ms", "p95_ms", "p99_ms"] {
        let mut row = valid.clone();
        row.as_object_mut().unwrap().remove(key);
        reject(json!([valid, row]));
    }
    reject(json!([{"p50_ms":2,"p95_ms":1,"p99_ms":3}]));
    reject(json!([{"p50_ms":1,"p95_ms":3,"p99_ms":2}]));
}

fn render_f5(group: &[&Value], out: &mut String) {
    let mut labels = std::collections::BTreeSet::new();
    for line in group {
        let [r] = line["results"].as_array().unwrap().as_slice() else {
            panic!("expected one repository per F5 line")
        };
        let label = r["label"].as_str().unwrap();
        assert!(labels.insert(label), "duplicate F5 label");
        let share = match &r["unknown_share_permille"] {
            Value::Null => "-".to_owned(),
            n => {
                let n = n.as_u64().unwrap();
                format!("{}.{} percent", n / 10, n % 10)
            }
        };
        let incomplete = r["incomplete"]
            .as_array()
            .unwrap()
            .iter()
            .map(cell)
            .collect::<Vec<_>>()
            .join(", ");
        let columns = [
            ("repository", cell(&r["label"])),
            ("language", cell(&r["language"])),
            (
                "policy SHA-256 prefix",
                cell(&line["params"]["policy_sha256"]),
            ),
            ("files", cell(&r["source_files"])),
            ("handlers", cell(&r["handler_obligations"])),
            ("Unknown", cell(&r["unknown"])),
            ("Unknown share", share),
            ("StaticCandidate", cell(&r["static_candidate"])),
            ("EstablishedUnderModel", cell(&r["established_under_model"])),
            ("other states", cell(&r["other_state"])),
            ("other obligations", cell(&r["other_obligations"])),
            ("syntax sinks", cell(&r["syntax_sinks"])),
            ("shared unmatched", cell(&r["shared_unmatched"])),
            ("skipped files", cell(&r["skipped_files"])),
            ("incomplete", incomplete),
        ];
        writeln!(
            out,
            "| {} |",
            columns.each_ref().map(|(heading, _)| *heading).join(" | ")
        )
        .unwrap();
        writeln!(out, "|{}", " --- |".repeat(columns.len())).unwrap();
        writeln!(out, "| {} |\n", columns.map(|(_, value)| value).join(" | ")).unwrap();
        writeln!(out, "| cause | listing | only |\n| --- | ---: | ---: |").unwrap();
        for c in r["causes"].as_array().unwrap() {
            writeln!(
                out,
                "| {} | {} | {} |",
                cell(&c["cause"]),
                c["listing"],
                c["only"]
            )
            .unwrap();
        }
        out.push('\n');
    }
}

fn f5_sample(label: &str, share: Value) -> Value {
    let mut line = sample(
        "F5",
        json!({"label":label,"language":"Example","source_files":1,
        "handler_obligations":100,"unknown":83,"unknown_share_permille":share,"static_candidate":17,
        "established_under_model":0,"other_state":0,"other_obligations":1,"syntax_sinks":2,
        "shared_unmatched":3,"skipped_files":4,"incomplete":[],"causes":[{"cause":"OpaqueCall","listing":83,"only":82}]}),
    );
    line["params"] = json!({"label":label,"policy_sha256":"abc12345"});
    line
}

#[test]
fn bench_table_renders_f5() {
    let mut incomplete = f5_sample("Second", Value::Null);
    incomplete["results"][0]["incomplete"] = json!(["shared_route_failure"]);
    let text = render(&[f5_sample("First", json!(830)), incomplete]);
    assert!(text.contains("| First | Example | abc12345 | 1 | 100 | 83 | 83.0 percent |"));
    assert!(text.contains("| Second | Example | abc12345 | 1 | 100 | 83 | - | 17 | 0 | 0 | 1 | 2 | 3 | 4 | shared_route_failure |"));
    assert_eq!(text.matches("| OpaqueCall | 83 | 82 |").count(), 2);
}

#[test]
#[should_panic(expected = "duplicate F5 label")]
fn bench_table_rejects_duplicate_f5_label() {
    render(&[
        f5_sample("Repeat", Value::Null),
        f5_sample("Repeat", json!(830)),
    ]);
}

#[test]
fn bench_table_renders_b2() {
    let line = sample(
        "B2",
        json!({"pairs":200,"calls":200,"tp":80,"fn":20,"fp":20,
        "tn":80,"agreement_permille":800,"kappa_permille":600,"judge_unparsed":0,
        "judge_failed":0,"passed":true}),
    );
    let text = render(&[line]);
    assert!(text.contains("B2:"));
    assert!(text.contains("| 200 | 200 | 80 | 20 | 20 | 80 | 800 | 600 | 0 | 0 | yes |"));
}
