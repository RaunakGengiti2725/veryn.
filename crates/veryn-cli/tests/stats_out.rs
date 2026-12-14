use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const MIXED: &str = "../../fixtures/universal/mixed";
const F03: &str = "../../fixtures/ts/f03_alt_branch_join";
const JSON: &[&str] = &["--coverage", "--format", "json"];
const STATES: [&str; 9] = [
    "EstablishedUnderModel",
    "StaticCandidate",
    "Unknown",
    "Conflict",
    "Unresolved",
    "BoundedCheckCompleted",
    "ConventionDeviation",
    "ReproducedRegression",
    "ReproducedViolation",
];

fn temp() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "stats-{}-{stamp}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&dir).unwrap();
    dir
}

fn command(root: impl AsRef<Path>, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_veryn"));
    cmd.arg("analyze").arg(root.as_ref()).args(args);
    cmd
}

fn run(root: impl AsRef<Path>, args: &[&str]) -> (Output, Vec<u8>) {
    let path = temp().join("stats.json");
    let out = command(root, args)
        .arg("--stats-out")
        .arg(&path)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    (out, fs::read(path).unwrap())
}

fn reports(root: impl AsRef<Path>) -> (Value, Value) {
    let (out, stats) = run(root, JSON);
    (
        serde_json::from_slice(&out.stdout).unwrap(),
        serde_json::from_slice(&stats).unwrap(),
    )
}

fn ts() -> impl Iterator<Item = PathBuf> {
    fs::read_dir("../../fixtures/ts")
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
}

#[test]
fn stats_states_match_the_summary_line() {
    let mut parsed = 0;
    for path in ts().filter(|p| p.join("policy.toml").is_file()) {
        let (out, bytes) = run(&path, &["--coverage", "--format", "summary"]);
        let stats: Value = serde_json::from_slice(&bytes).unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        let deep = &stats["deep"];
        let Some((_, subtotal)) = text.split_once("Deep analysis (subtotal)\n") else {
            assert_eq!(stats.get("deep"), Some(&Value::Null), "{path:?}");
            continue;
        };
        let line = subtotal
            .lines()
            .find(|l| l.starts_with("obligations="))
            .unwrap();
        let fields: BTreeMap<_, _> = line
            .split_whitespace()
            .map(|part| {
                let (key, value) = part.split_once('=').unwrap();
                (key, value.parse::<u64>().unwrap())
            })
            .collect();
        assert_eq!(deep["obligations"], fields["obligations"], "{path:?}");
        let names = [
            "established",
            "static_candidate",
            "unknown",
            "conflict",
            "unresolved",
        ];
        for (i, state) in STATES.iter().enumerate() {
            let expected = names.get(i).map_or(0, |key| fields[key]);
            assert_eq!(
                deep["obligations_by_state"][state], expected,
                "{path:?}: {state}"
            );
        }
        parsed += 1;
    }
    assert!(parsed >= 30, "{parsed} subtotals");
}

fn rows(v: &Value) -> &[Value] {
    v.as_array().unwrap()
}

fn counts<'a>(keys: impl Iterator<Item = &'a Value>) -> Value {
    let mut map = BTreeMap::new();
    for key in keys {
        *map.entry(key.as_str().unwrap()).or_insert(0u64) += 1;
    }
    json!(map)
}

#[test]
fn stats_discovery_matches_the_json_report() {
    for root in [MIXED, F03, "../../fixtures/ts/coverage_unlisted"] {
        let (r, s) = reports(root);
        let c = &r["coverage"];
        let d = &s["discovery"];
        let files = rows(&c["files"]);
        assert_eq!(d["files"], files.len());
        for status in ["indexed", "partial", "failed", "skipped"] {
            assert_eq!(
                d["files_by_status"][status],
                files.iter().filter(|f| f["status"] == status).count()
            );
        }
        assert_eq!(
            d["file_causes"],
            counts(files.iter().flat_map(|f| rows(&f["causes"])))
        );
        assert_eq!(
            d["diagnostics"],
            counts(
                files
                    .iter()
                    .flat_map(|f| rows(&f["diagnostics"]))
                    .map(|v| &v["cause"])
            )
        );
        let mut languages = json!({});
        for mut row in rows(&c["languages"]).iter().cloned() {
            let name = row.as_object_mut().unwrap().remove("language").unwrap();
            languages[name.as_str().unwrap()] = row;
        }
        assert_eq!(d["languages"], languages);
        for key in [
            "functions",
            "sink_sites",
            "unanalyzed_sink_sites",
            "unmatched_calls",
            "dynamic_calls",
        ] {
            assert_eq!(d[key], c[key], "{root}: {key}");
        }
        assert_eq!(d["excluded_dirs"], rows(&c["excluded_dirs"]).len());
        assert_eq!(d["non_source"], c["non_source"].as_object().unwrap().len());
        let sinks = rows(&r["syntax_sinks"]);
        for sink in sinks {
            assert_eq!(sink["state"], json!({"Unknown":["UnsupportedLanguage"]}));
        }
        assert_eq!(
            d["syntax_sinks"],
            if sinks.is_empty() {
                json!({})
            } else {
                json!({"Unknown(UnsupportedLanguage)":sinks.len()})
            }
        );
        assert_eq!(d["syntax_guards"], rows(&r["syntax_guards"]).len());
        if root == MIXED {
            assert!(!sinks.is_empty());
            assert_eq!(
                languages
                    .as_object()
                    .unwrap()
                    .values()
                    .map(|l| l["files"].as_u64().unwrap())
                    .sum::<u64>(),
                files.len() as u64
            );
        }
    }
}

fn formats() -> impl Iterator<Item = Vec<&'static str>> {
    [false, true].into_iter().flat_map(|coverage| {
        ["summary", "json", "json --pretty", "gcc"].map(|format| {
            let mut args = Vec::new();
            if coverage {
                args.push("--coverage");
            }
            args.push("--format");
            args.extend(format.split_whitespace());
            args
        })
    })
}

#[test]
fn stats_do_not_depend_on_output_options() {
    for root in [MIXED, F03] {
        let reference = run(root, JSON).1;
        for args in formats() {
            for threads in ["1", "4"] {
                for seed in [None, Some("7"), Some("11")] {
                    let mut flags = args.clone();
                    flags.extend(["--threads", threads]);
                    if let Some(seed) = seed {
                        flags.extend(["--debug-shuffle-input", seed]);
                    }
                    assert_eq!(run(root, &flags).1, reference, "{root} {flags:?}");
                }
            }
        }
    }
}

#[test]
fn stdout_is_unchanged_by_stats_out() {
    for root in [MIXED, F03] {
        for args in formats() {
            let plain = command(root, &args).output().unwrap();
            let (out, _) = run(root, &args);
            assert_eq!(out.status, plain.status);
            assert_eq!(out.stdout, plain.stdout, "{root} {args:?}");
        }
    }
}

fn check_keys(v: &Value) {
    if v.get("schema") == Some(&json!("veryn-stats/1")) {
        assert!(v["measurements"].is_object());
    }
    match v {
        Value::Object(map) => {
            for (key, child) in map {
                for word in ["pass", "safe", "secure", "verified", "proven"] {
                    assert!(!key.to_ascii_lowercase().contains(word), "{key}");
                }
                check_keys(child);
            }
        }
        Value::Array(items) => items.iter().for_each(check_keys),
        _ => {}
    }
}

fn partition(map: &Value, keys: &[&str], total: &Value) {
    let obj = map.as_object().unwrap();
    assert_eq!(
        obj.keys().map(String::as_str).collect::<BTreeSet<_>>(),
        keys.iter().copied().collect()
    );
    assert_eq!(
        total,
        obj.values().map(|n| n.as_u64().unwrap()).sum::<u64>()
    );
}

#[test]
fn grouped_counts_sum_to_their_totals() {
    for path in ts().chain([PathBuf::from(MIXED)]) {
        let (r, s) = reports(path);
        check_keys(&s);
        let d = &s["discovery"];
        partition(
            &d["files_by_status"],
            &["indexed", "partial", "failed", "skipped"],
            &d["files"],
        );
        let a = &r["analysis"];
        let deep = &s["deep"];
        if a.is_null() {
            assert_eq!(s.get("deep"), Some(&Value::Null));
            continue;
        }
        partition(&deep["obligations_by_state"], &STATES, &deep["obligations"]);
        partition(
            &deep["functions_by_coverage"],
            &["Complete", "Partial", "Unknown"],
            &deep["functions"],
        );
        assert_eq!(
            deep["unknown_obligation_causes"],
            counts(
                rows(&a["obligations"])
                    .iter()
                    .filter_map(|o| o["state"].get("Unknown"))
                    .flat_map(rows)
            )
        );
        assert_eq!(
            deep["unknowns_by_cause"],
            counts(rows(&a["unknowns"]).iter().map(|u| &u["cause"]))
        );
        let inventory = &a["coverage"];
        assert_eq!(
            deep["skipped_files_by_reason"],
            counts(
                rows(&inventory["skipped_files"])
                    .iter()
                    .map(|f| &f["reason"])
            )
        );
        for key in ["unmodeled_sinks", "unknown_functions"] {
            assert_eq!(deep[key], rows(&inventory[key]).len());
        }
    }
}

#[test]
fn incomplete_enumeration_is_flagged() {
    for (path, lower) in [
        (F03, true),
        ("../../fixtures/ts/u_unresolved_sql_variable", false),
    ] {
        let (r, s) = reports(path);
        assert_eq!(s["lower_bound"], lower);
        assert_eq!(s["enumeration_complete"], !lower);
        for key in ["lower_bound", "enumeration_complete"] {
            assert_eq!(s[key], r["coverage"][key]);
        }
    }
}

#[test]
fn no_policy_has_null_deep() {
    let dir = temp();
    fs::write(dir.join("example.ts"), "function f() {}\n").unwrap();
    let (r, s) = reports(dir);
    assert_eq!(s.get("deep"), Some(&Value::Null));
    assert_eq!(s["policy"], r["policy_status"]);
    assert!(s["policy"].is_string());
}

#[test]
fn usage_and_write_errors() {
    let dir = temp();
    let root = Path::new(F03).canonicalize().unwrap();
    for flags in [
        &["--format", "json", "--stats-out"][..],
        &["--format", "json", "--stats-out", "p", "--stats-out", "q"],
        &["--format", "json", "--stats-out", "-p"],
        &["--format", "json", "--stats-out", ""],
        &["--format", "json", "--stats-out=p"],
        &["--stats-out", "p"],
    ] {
        let out = command(&root, flags).current_dir(&dir).output().unwrap();
        assert_eq!(out.status.code(), Some(64));
        assert!(out.stderr.starts_with(b"usage: veryn analyze "));
        assert!(fs::read_dir(&dir).unwrap().next().is_none());
    }
    for (input, file) in [(&root, "missing/p"), (&dir.join("absent"), "p")] {
        let out = command(input, JSON)
            .current_dir(&dir)
            .args(["--stats-out", file])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty() && !out.stderr.is_empty());
        assert!(fs::read_dir(&dir).unwrap().next().is_none());
    }
    let out = command(root, JSON)
        .current_dir(&dir)
        .args(["--stats-out", "p"])
        .output()
        .unwrap();
    assert!(out.status.success() && dir.join("p").is_file());
}

#[test]
fn stats_golden_f03() {
    assert_eq!(
        run(F03, JSON).1,
        include_bytes!("data/stats/f03_alt_branch_join.json")
    );
}

fn copy_f03() -> PathBuf {
    let dir = temp();
    let root = Path::new(F03);
    fs::copy(root.join("policy.toml"), dir.join("policy.toml")).unwrap();
    fs::create_dir(dir.join("src")).unwrap();
    for entry in fs::read_dir(root.join("src")).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), dir.join("src").join(entry.file_name())).unwrap();
    }
    dir
}

#[cfg(unix)]
#[test]
fn measurements_follow_a_symlinked_root() {
    let root = copy_f03();
    let link = temp().join("project");
    std::os::unix::fs::symlink(&root, &link).unwrap();
    let (_, direct) = reports(&root);
    let (_, linked) = reports(&link);
    assert_eq!(linked["measurements"], direct["measurements"]);
    let depth = &linked["measurements"]["function_depth"]["typescript"];
    assert_eq!(depth["files_measured"], 3);
    assert_eq!(depth["not_measured"], json!({}));
}

#[test]
fn measurements_present_and_complete() {
    for root in [F03, MIXED] {
        let (_, stats) = reports(root);
        let measurements = &stats["measurements"];
        assert_eq!(measurements["source"], "separate_pass");
        assert_eq!(measurements["prescan"], "unmeasured");
        let depth = &measurements["function_depth"]["typescript"];
        partition(
            &depth["histogram"],
            &[
                "0-7", "8-15", "16-23", "24-31", "32-39", "40-47", "48-55", "56-63", "64+",
            ],
            &depth["functions"],
        );
        assert_eq!(depth["over_cap"], depth["histogram"]["64+"]);
        assert_eq!(
            depth["files"],
            depth["files_measured"].as_u64().unwrap()
                + depth["files_not_measured"].as_u64().unwrap()
        );
        assert_eq!(
            depth["files_not_measured"],
            depth["not_measured"]
                .as_object()
                .unwrap()
                .values()
                .map(|count| count.as_u64().unwrap())
                .sum::<u64>()
        );
        assert_eq!(
            stats["discovery"]["languages"]["typescript"]["files"],
            depth["files"].as_u64().unwrap() + depth["files_not_on_route"].as_u64().unwrap()
        );
    }
    let (_, empty) = reports(temp());
    assert_eq!(
        empty["measurements"],
        json!({
            "source":"separate_pass", "prescan":"unmeasured", "function_depth":{}
        })
    );
}

#[test]
fn measurements_count_unmeasured_files_by_cause() {
    let dir = copy_f03();
    fs::write(dir.join("src/broken.ts"), "function {").unwrap();
    fs::write(
        dir.join("src/nest.ts"),
        format!("{}1{}", "(".repeat(1025), ")".repeat(1025)),
    )
    .unwrap();
    fs::write(dir.join("src/types.d.ts"), "declare function f(): void;").unwrap();
    let (report, stats) = reports(dir);
    for path in ["src/broken.ts", "src/nest.ts", "src/types.d.ts"] {
        assert!(
            rows(&report["coverage"]["files"])
                .iter()
                .any(|file| file["path"] == path && file["language"] == "typescript"),
            "{path}"
        );
    }
    let depth = &stats["measurements"]["function_depth"]["typescript"];
    assert_eq!(depth["files_not_on_route"], 1);
    assert_eq!(depth["files"], 5);
    assert_eq!(depth["files_measured"], 3);
    assert_eq!(depth["files_not_measured"], 2);
    assert_eq!(depth["not_measured"], json!({"DepthCap":1,"ParseError":1}));
}

#[test]
fn measurements_mark_unmeasured_languages() {
    let (_, stats) = reports(MIXED);
    let languages = stats["discovery"]["languages"].as_object().unwrap();
    let depths = stats["measurements"]["function_depth"].as_object().unwrap();
    assert!(languages.len() > 1);
    assert!(languages.keys().eq(depths.keys()));
    for name in languages.keys().filter(|name| *name != "typescript") {
        assert_eq!(depths[name], "unmeasured", "{name}");
    }
}

#[test]
fn measurements_over_cap_counts_depth_cap_functions() {
    let dir = copy_f03();
    fs::write(
        dir.join("src/deep.ts"),
        format!(
            "function deep(){{return {}1{};}}",
            "(".repeat(63),
            ")".repeat(63)
        ),
    )
    .unwrap();
    let (report, stats) = reports(dir);
    let depth = &stats["measurements"]["function_depth"]["typescript"];
    assert_eq!(depth["over_cap"], 1);
    assert_eq!(depth["histogram"]["64+"], 1);
    assert_eq!(depth["max"], 65);
    let analysis = &report["analysis"];
    let key = json!({"repo_path":"src/deep.ts","qualified_symbol":"deep","disambiguator":0});
    assert!(rows(&analysis["coverage"]["unknown_functions"]).contains(&key));
    assert!(
        rows(&analysis["unknowns"])
            .iter()
            .any(|entry| entry["function"] == key && entry["cause"] == "DepthCap")
    );
}

#[test]
fn function_depth_cap_matches_report_bound() {
    let (report, stats) = reports(F03);
    let bound = &report["analysis"]["inputs"]["bounds"]["depth_cap"];
    assert_eq!(bound, 64);
    let depths = &stats["measurements"]["function_depth"];
    assert!(depths["typescript"].is_object());
    for depth in depths
        .as_object()
        .unwrap()
        .values()
        .filter(|v| v.is_object())
    {
        assert_eq!(&depth["cap"], bound);
    }
}
