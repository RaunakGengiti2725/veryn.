use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

use serde_json::Value;

const USAGE: &str = "usage: veryn statusline <dir> --report <path>";
const CP01_EXPECTED: &str = "veryn. \u{00b7} 3 obligations \u{00b7} 1 established \u{00b7} 1 candidate \u{00b7} 1 unknown \u{00b7} 0 conflict \u{00b7} 0 unresolved \u{00b7} 1 sinks unanalyzed \u{00b7} coverage incomplete";

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("veryn-c7a-{label}-{pid}-{id}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("create dst dir");
    for entry in fs::read_dir(src).expect("read src dir") {
        let entry = entry.expect("dir entry");
        let ty = entry.file_type().expect("file type");
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir(&entry.path(), &target);
        } else if ty.is_file() {
            fs::copy(entry.path(), target).expect("copy fixture file");
        }
    }
}

fn fixture_path(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn run_veryn(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_veryn"))
        .args(args)
        .output()
        .expect("spawn veryn")
}

fn write_coverage_report(root: &Path, report_path: &Path) {
    let out = run_veryn(&[
        "analyze",
        root.to_str().expect("utf8 root"),
        "--coverage",
        "--format",
        "json",
    ]);
    assert!(
        out.status.success(),
        "analyze failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    fs::write(report_path, &out.stdout).expect("write report");
}

fn run_statusline_ok(root: &Path, report_path: &Path) -> String {
    let out = run_veryn(&[
        "statusline",
        root.to_str().expect("utf8 root"),
        "--report",
        report_path.to_str().expect("utf8 report"),
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "expected exit 0, stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.stderr.is_empty(),
        "expected empty stderr, got: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).expect("utf8 stdout");
    assert!(stdout.ends_with('\n'), "expected trailing newline");
    let trimmed = &stdout[..stdout.len() - 1];
    assert!(
        !trimmed.contains('\n'),
        "expected single line, got: {stdout:?}"
    );
    trimmed.to_owned()
}

#[test]
fn statusline_fresh_report_prints_counts() {
    let root = TempDir::new("cp01-root");
    let reports = TempDir::new("cp01-rep");
    copy_dir(
        &fixture_path("../../fixtures/ts/cp01_workspace_family"),
        root.path(),
    );
    let report = reports.path().join("report.json");
    write_coverage_report(root.path(), &report);

    let line = run_statusline_ok(root.path(), &report);
    assert_eq!(line, CP01_EXPECTED);
}

#[test]
fn statusline_tree_edit_after_report_is_unresolved() {
    let root = TempDir::new("edit-root");
    let reports = TempDir::new("edit-rep");
    copy_dir(
        &fixture_path("../../fixtures/ts/cp01_workspace_family"),
        root.path(),
    );
    let report = reports.path().join("report.json");
    write_coverage_report(root.path(), &report);

    let src = root.path().join("src/workspace.ts");
    let mut bytes = fs::read(&src).expect("read workspace.ts");
    bytes.push(b'\n');
    fs::write(&src, bytes).expect("write workspace.ts");

    let line = run_statusline_ok(root.path(), &report);
    assert_eq!(line, "veryn. \u{00b7} UNRESOLVED (report stale)");
}

#[test]
fn statusline_policy_edit_after_report_is_unresolved() {
    let root = TempDir::new("policy-root");
    let reports = TempDir::new("policy-rep");
    copy_dir(&fixture_path("tests/data/basic"), root.path());
    let report = reports.path().join("report.json");
    write_coverage_report(root.path(), &report);

    let mut mutated: Value =
        serde_json::from_slice(&fs::read(&report).expect("read report")).expect("parse report");
    mutated["inputs"]["policy_version"] = Value::String("b3:00".repeat(16));
    let same_tree_other_policy = reports.path().join("other-policy-version.json");
    fs::write(
        &same_tree_other_policy,
        serde_json::to_vec(&mutated).expect("encode"),
    )
    .expect("write mutated");
    assert_eq!(
        run_statusline_ok(root.path(), &same_tree_other_policy),
        "veryn. \u{00b7} UNRESOLVED (report stale)"
    );

    let policy_path = root.path().join("policy.toml");
    let mut text = fs::read_to_string(&policy_path).expect("read policy.toml");
    text.push_str("\n# edited\n");
    fs::write(&policy_path, text).expect("write policy.toml");

    let line = run_statusline_ok(root.path(), &report);
    assert_eq!(line, "veryn. \u{00b7} UNRESOLVED (report stale)");
}

#[test]
fn statusline_added_file_after_report_is_unresolved() {
    let root = TempDir::new("add-root");
    let reports = TempDir::new("add-rep");
    copy_dir(
        &fixture_path("../../fixtures/ts/cp01_workspace_family"),
        root.path(),
    );
    let report = reports.path().join("report.json");
    write_coverage_report(root.path(), &report);

    fs::write(root.path().join("src/extra.ts"), "export const x = 1;\n").expect("write extra.ts");

    let line = run_statusline_ok(root.path(), &report);
    assert_eq!(line, "veryn. \u{00b7} UNRESOLVED (report stale)");
}

#[test]
fn statusline_missing_unreadable_invalid() {
    let root = TempDir::new("err-root");
    let reports = TempDir::new("err-rep");
    copy_dir(
        &fixture_path("../../fixtures/ts/cp01_workspace_family"),
        root.path(),
    );

    let missing = reports.path().join("does-not-exist.json");
    assert_eq!(
        run_statusline_ok(root.path(), &missing),
        "veryn. \u{00b7} UNRESOLVED (report missing)"
    );

    assert_eq!(
        run_statusline_ok(root.path(), reports.path()),
        "veryn. \u{00b7} UNRESOLVED (report unreadable)"
    );

    let bad_json = reports.path().join("bad.json");
    fs::write(&bad_json, "not json").expect("write bad.json");
    assert_eq!(
        run_statusline_ok(root.path(), &bad_json),
        "veryn. \u{00b7} UNRESOLVED (report invalid)"
    );

    let array_json = reports.path().join("array.json");
    fs::write(&array_json, "[]").expect("write array.json");
    assert_eq!(
        run_statusline_ok(root.path(), &array_json),
        "veryn. \u{00b7} UNRESOLVED (report invalid)"
    );
}

#[test]
fn statusline_legacy_schema_is_unresolved() {
    let root = TempDir::new("legacy-root");
    let reports = TempDir::new("legacy-rep");
    copy_dir(
        &fixture_path("../../fixtures/ts/cp01_workspace_family"),
        root.path(),
    );
    let report = reports.path().join("legacy.json");
    let out = run_veryn(&[
        "analyze",
        root.path().to_str().expect("utf8 root"),
        "--format",
        "json",
    ]);
    assert!(out.status.success(), "legacy analyze failed");
    let doc: Value = serde_json::from_slice(&out.stdout).expect("parse legacy json");
    assert_eq!(
        doc.get("schema").and_then(Value::as_str),
        Some("veryn.analysis/0")
    );
    fs::write(&report, &out.stdout).expect("write legacy report");

    let line = run_statusline_ok(root.path(), &report);
    assert_eq!(
        line,
        "veryn. \u{00b7} UNRESOLVED (report schema unsupported)"
    );
}

#[test]
fn statusline_unknown_state_shape_is_invalid() {
    let root = TempDir::new("state-root");
    let reports = TempDir::new("state-rep");
    copy_dir(
        &fixture_path("../../fixtures/ts/cp01_workspace_family"),
        root.path(),
    );
    let report = reports.path().join("report.json");
    write_coverage_report(root.path(), &report);

    let raw = fs::read_to_string(&report).expect("read report");
    let mut bad_class: Value = serde_json::from_str(&raw).expect("parse report");
    bad_class["analysis"]["obligations"][0]["state"] = serde_json::json!({"Resolved": "Pass"});
    let p1 = reports.path().join("bad-class.json");
    fs::write(&p1, serde_json::to_vec(&bad_class).expect("encode")).expect("write p1");
    assert_eq!(
        run_statusline_ok(root.path(), &p1),
        "veryn. \u{00b7} UNRESOLVED (report invalid)"
    );

    let mut missing_state: Value = serde_json::from_str(&raw).expect("parse report");
    missing_state["analysis"]["obligations"][0]
        .as_object_mut()
        .expect("obligation obj")
        .remove("state");
    let p2 = reports.path().join("missing-state.json");
    fs::write(&p2, serde_json::to_vec(&missing_state).expect("encode")).expect("write p2");
    assert_eq!(
        run_statusline_ok(root.path(), &p2),
        "veryn. \u{00b7} UNRESOLVED (report invalid)"
    );
}

#[test]
fn statusline_report_under_dot_git_stays_fresh() {
    let root = TempDir::new("dotgit-root");
    copy_dir(
        &fixture_path("../../fixtures/ts/cp01_workspace_family"),
        root.path(),
    );
    let dot_git = root.path().join(".git");
    fs::create_dir_all(&dot_git).expect("create .git");
    let report = dot_git.join("report.json");
    write_coverage_report(root.path(), &report);

    let line = run_statusline_ok(root.path(), &report);
    assert_eq!(line, CP01_EXPECTED);
}

#[test]
#[ignore]
fn statusline_latency_is_measured() {
    let root = TempDir::new("lat-root");
    let reports = TempDir::new("lat-rep");
    copy_dir(
        &fixture_path("../../fixtures/ts/cp01_workspace_family"),
        root.path(),
    );
    let report = reports.path().join("report.json");
    write_coverage_report(root.path(), &report);

    let mut samples_us = Vec::with_capacity(50);
    for _ in 0..50 {
        let start = Instant::now();
        let line = run_statusline_ok(root.path(), &report);
        let elapsed = start.elapsed().as_micros();
        assert_eq!(line, CP01_EXPECTED);
        samples_us.push(elapsed);
    }
    samples_us.sort_unstable();
    let min = samples_us[0];
    let median = samples_us[samples_us.len() / 2];
    let max = *samples_us.last().expect("nonempty");
    eprintln!("statusline latency (50 runs, cp01): min={min}us median={median}us max={max}us");
}

#[test]
fn statusline_usage_errors_exit_64() {
    let cases: [&[&str]; 4] = [
        &["statusline"],
        &["statusline", "/tmp"],
        &["statusline", "--report", "r.json", "/tmp"],
        &["statusline", "/tmp", "--report", "r.json", "extra"],
    ];
    for args in cases {
        let out = run_veryn(args);
        assert_eq!(
            out.status.code(),
            Some(64),
            "expected exit 64 for {args:?}, got {:?}",
            out.status.code()
        );
        assert!(
            out.stdout.is_empty(),
            "expected empty stdout for {args:?}, got {:?}",
            String::from_utf8_lossy(&out.stdout)
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(USAGE),
            "expected USAGE in stderr for {args:?}, got {stderr:?}"
        );
    }
}

#[test]
fn statusline_no_policy_and_null_analysis() {
    // (a) Fresh report for a root with no policy.toml carries " · no policy" and
    // has analysis == null, printing "obligations unknown".
    let no_pol_root = TempDir::new("nopol-root");
    let no_pol_rep = TempDir::new("nopol-rep");
    fs::write(
        no_pol_root.path().join("app.py"),
        "def f(x):\n    return x\n",
    )
    .expect("write app.py");
    let report_a = no_pol_rep.path().join("report.json");
    write_coverage_report(no_pol_root.path(), &report_a);

    let doc_a: Value =
        serde_json::from_slice(&fs::read(&report_a).expect("read report_a")).expect("parse");
    assert_eq!(doc_a.get("analysis"), Some(&Value::Null));
    assert_eq!(
        doc_a.get("policy_status").and_then(Value::as_str),
        Some("no policy")
    );

    let line_a = run_statusline_ok(no_pol_root.path(), &report_a);
    assert!(
        line_a.starts_with("veryn. \u{00b7} obligations unknown"),
        "expected obligations unknown, got: {line_a}"
    );
    assert!(
        line_a.ends_with(" \u{00b7} no policy"),
        "expected trailing no policy, got: {line_a}"
    );

    // (b) Fresh report with loaded policy and only a non-TS file has 0 obligations
    // (explicit 0 unknown segment); also verify loaded policy + null analysis prints
    // "obligations unknown" without "no policy".
    let go_root = TempDir::new("gopol-root");
    let go_rep = TempDir::new("gopol-rep");
    fs::copy(
        fixture_path("tests/data/basic/policy.toml"),
        go_root.path().join("policy.toml"),
    )
    .expect("copy policy.toml");
    fs::write(
        go_root.path().join("main.go"),
        "package main\nfunc f() {}\n",
    )
    .expect("write main.go");
    let report_b = go_rep.path().join("report.json");
    write_coverage_report(go_root.path(), &report_b);

    let line_zero = run_statusline_ok(go_root.path(), &report_b);
    assert!(
        line_zero.starts_with(
            "veryn. \u{00b7} 0 obligations \u{00b7} 0 established \u{00b7} 0 candidate \u{00b7} 0 unknown \u{00b7} 0 conflict \u{00b7} 0 unresolved"
        ),
        "expected explicit 0 unknown counts on zero-obligation fixture, got: {line_zero}"
    );

    let mut doc_b: Value =
        serde_json::from_slice(&fs::read(&report_b).expect("read report_b")).expect("parse");
    doc_b["analysis"] = Value::Null;
    let report_b_null = go_rep.path().join("report-null.json");
    fs::write(&report_b_null, serde_json::to_vec(&doc_b).expect("encode"))
        .expect("write report_b_null");

    let line_b = run_statusline_ok(go_root.path(), &report_b_null);
    assert!(
        line_b.starts_with("veryn. \u{00b7} obligations unknown"),
        "expected obligations unknown for null analysis, got: {line_b}"
    );
    assert!(
        !line_b.contains("no policy"),
        "policy is loaded, should not say no policy: {line_b}"
    );
}

#[test]
fn statusline_counts_shared_route() {
    let root = TempDir::new("shared-root");
    let reports = TempDir::new("shared-rep");
    copy_dir(
        &fixture_path("../../fixtures/ts/cp01_workspace_family"),
        root.path(),
    );
    let report = reports.path().join("report.json");
    write_coverage_report(root.path(), &report);

    let mut doc: Value =
        serde_json::from_slice(&fs::read(&report).expect("read report")).expect("parse report");
    assert_eq!(run_statusline_ok(root.path(), &report), CP01_EXPECTED);
    use serde_json::json;
    doc["analysis"]["obligations"] = json!([]);
    doc["analysis"]["unknowns"] = json!([]);
    doc["analysis"]["functions"] = json!([]);
    doc["analysis"]["coverage"]["skipped_files"] = json!([]);
    doc["analysis"]["coverage"]["unmodeled_sinks"] = json!([]);
    doc["analysis"]["coverage"]["unknown_functions"] = json!([]);
    doc["coverage"]["enumeration_complete"] = json!(true);
    doc["coverage"]["lower_bound"] = json!(false);
    doc["coverage"]["unanalyzed_sink_sites"] = json!(0);
    doc["coverage"]["dynamic_calls"] = json!(0);
    doc["coverage"]["unmatched_calls"] = json!(0);
    doc["coverage"]["files"] = json!([]);
    doc["syntax_sinks"] = json!([]);
    let shared_report = reports.path().join("report-shared.json");
    let render = |doc: &Value| {
        fs::write(&shared_report, serde_json::to_vec(doc).unwrap()).unwrap();
        run_statusline_ok(root.path(), &shared_report)
    };
    let clean = "veryn. · 0 obligations · 0 established · 0 candidate · 0 unknown · 0 conflict · 0 unresolved";
    assert_eq!(render(&doc), clean);
    doc["shared"] =
        json!({"src/x.py":{"grammar":"python","report":null,"unmatched":[],"failure":"Compile"}});
    assert_eq!(render(&doc), format!("{clean} · coverage incomplete"));
    doc["shared"]["y.py"] = json!({"grammar":"python","failure":null,"report":{
        "obligations":[
            {"id":"o1","state":{"Resolved":"EstablishedUnderModel"}},
            {"id":"o2","state":{"Unknown":["DynamicCall"]}}
        ],
        "unknowns":[],
        "functions":[],
        "coverage":{"skipped_files":[],"unmodeled_sinks":[],"unknown_functions":[]}
    },"unmatched":[{"site":{"file":"y.py","start":0,"end":1},"causes":["UnsupportedConstruct"]}]});
    assert_eq!(
        render(&doc),
        "veryn. · 3 obligations · 1 established · 0 candidate · 2 unknown · 0 conflict · 0 unresolved · coverage incomplete"
    );
    let mut malformed = doc.clone();
    malformed["shared"]["y.py"]["unmatched"] = json!([{}]);
    assert_eq!(render(&malformed), "veryn. · UNRESOLVED (report invalid)");
    let mut missing_site = doc.clone();
    missing_site["shared"]["y.py"]["unmatched"] = json!([{"causes":["UnsupportedConstruct"]}]);
    assert_eq!(
        render(&missing_site),
        "veryn. · UNRESOLVED (report invalid)"
    );
    let mut bad_site = doc.clone();
    bad_site["shared"]["y.py"]["unmatched"] =
        json!([{"site":"bad","causes":["UnsupportedConstruct"]}]);
    assert_eq!(render(&bad_site), "veryn. · UNRESOLVED (report invalid)");
    assert!(render(&doc).ends_with("coverage incomplete"));

    let ws = root.path().join("src/workspace.ts");
    let mut src = fs::read(&ws).expect("read workspace.ts");
    src.push(b'\n');
    fs::write(&ws, src).expect("append byte to workspace.ts");

    assert_eq!(
        run_statusline_ok(root.path(), &shared_report),
        "veryn. \u{00b7} UNRESOLVED (report stale)"
    );
}

#[test]
fn statusline_missing_required_fields_are_report_invalid() {
    let root = TempDir::new("missing-fields-root");
    let reports = TempDir::new("missing-fields-rep");
    copy_dir(
        &fixture_path("../../fixtures/ts/cp01_workspace_family"),
        root.path(),
    );
    let report = reports.path().join("report.json");
    write_coverage_report(root.path(), &report);
    let base: Value =
        serde_json::from_slice(&fs::read(&report).expect("read report")).expect("parse report");
    let out_path = reports.path().join("mutated.json");

    type Mutator = fn(&mut Value);
    let cases: [(&str, Mutator); 15] = [
        ("coverage.dynamic_calls", |d| {
            d["coverage"]
                .as_object_mut()
                .unwrap()
                .remove("dynamic_calls");
        }),
        ("coverage.unmatched_calls", |d| {
            d["coverage"]
                .as_object_mut()
                .unwrap()
                .remove("unmatched_calls");
        }),
        ("syntax_sinks", |d| {
            d.as_object_mut().unwrap().remove("syntax_sinks");
        }),
        ("coverage.files", |d| {
            d["coverage"].as_object_mut().unwrap().remove("files");
        }),
        ("coverage.files[0].status", |d| {
            d["coverage"]["files"][0]
                .as_object_mut()
                .unwrap()
                .remove("status");
        }),
        ("coverage.files[0].causes", |d| {
            d["coverage"]["files"][0]
                .as_object_mut()
                .unwrap()
                .remove("causes");
        }),
        ("coverage.files[0].enumeration_complete", |d| {
            d["coverage"]["files"][0]
                .as_object_mut()
                .unwrap()
                .remove("enumeration_complete");
        }),
        ("analysis.coverage", |d| {
            d["analysis"].as_object_mut().unwrap().remove("coverage");
        }),
        ("analysis.coverage.skipped_files", |d| {
            d["analysis"]["coverage"]
                .as_object_mut()
                .unwrap()
                .remove("skipped_files");
        }),
        ("analysis.coverage.unmodeled_sinks", |d| {
            d["analysis"]["coverage"]
                .as_object_mut()
                .unwrap()
                .remove("unmodeled_sinks");
        }),
        ("analysis.coverage.unknown_functions", |d| {
            d["analysis"]["coverage"]
                .as_object_mut()
                .unwrap()
                .remove("unknown_functions");
        }),
        ("analysis.unknowns", |d| {
            d["analysis"].as_object_mut().unwrap().remove("unknowns");
        }),
        ("analysis.functions", |d| {
            d["analysis"].as_object_mut().unwrap().remove("functions");
        }),
        ("analysis.functions[0].coverage", |d| {
            d["analysis"]["functions"][0]
                .as_object_mut()
                .unwrap()
                .remove("coverage");
        }),
        ("analysis.obligations[0].id", |d| {
            d["analysis"]["obligations"][0]
                .as_object_mut()
                .unwrap()
                .remove("id");
        }),
    ];

    for (name, mutate) in cases {
        let mut doc = base.clone();
        mutate(&mut doc);
        fs::write(&out_path, serde_json::to_vec(&doc).expect("encode")).expect("write");
        assert_eq!(
            run_statusline_ok(root.path(), &out_path),
            "veryn. \u{00b7} UNRESOLVED (report invalid)",
            "removing {name} must produce report invalid"
        );
    }
}

#[test]
fn statusline_wrong_type_required_fields_are_report_invalid() {
    use serde_json::json;

    let root = TempDir::new("wrong-type-root");
    let reports = TempDir::new("wrong-type-rep");
    copy_dir(
        &fixture_path("../../fixtures/ts/cp01_workspace_family"),
        root.path(),
    );
    let report = reports.path().join("report.json");
    write_coverage_report(root.path(), &report);
    let base: Value =
        serde_json::from_slice(&fs::read(&report).expect("read report")).expect("parse report");
    let out_path = reports.path().join("mutated.json");

    type Mutator = fn(&mut Value);
    let cases: [(&str, Mutator); 17] = [
        ("coverage.dynamic_calls", |d| {
            d["coverage"]["dynamic_calls"] = json!("0");
        }),
        ("coverage.unmatched_calls", |d| {
            d["coverage"]["unmatched_calls"] = json!(false);
        }),
        ("syntax_sinks", |d| d["syntax_sinks"] = json!({})),
        ("coverage.files", |d| d["coverage"]["files"] = json!({})),
        ("coverage.files[0]", |d| {
            d["coverage"]["files"][0] = json!("not-an-object");
        }),
        ("coverage.files[0].status", |d| {
            d["coverage"]["files"][0]["status"] = json!(1);
        }),
        ("coverage.files[0].causes", |d| {
            d["coverage"]["files"][0]["causes"] = json!("none");
        }),
        ("coverage.files[0].causes[0]", |d| {
            d["coverage"]["files"][0]["causes"] = json!([123]);
        }),
        ("coverage.files[0].enumeration_complete", |d| {
            d["coverage"]["files"][0]["enumeration_complete"] = json!("true");
        }),
        ("analysis.coverage", |d| {
            d["analysis"]["coverage"] = json!([])
        }),
        ("analysis.coverage.skipped_files", |d| {
            d["analysis"]["coverage"]["skipped_files"] = json!(0);
        }),
        ("analysis.coverage.unmodeled_sinks", |d| {
            d["analysis"]["coverage"]["unmodeled_sinks"] = json!(false);
        }),
        ("analysis.coverage.unknown_functions", |d| {
            d["analysis"]["coverage"]["unknown_functions"] = json!({});
        }),
        ("analysis.unknowns", |d| {
            d["analysis"]["unknowns"] = json!({})
        }),
        ("analysis.functions", |d| {
            d["analysis"]["functions"] = json!({})
        }),
        ("analysis.functions[0].coverage", |d| {
            d["analysis"]["functions"][0]["coverage"] = json!(true);
        }),
        ("analysis.obligations[0].id", |d| {
            d["analysis"]["obligations"][0]["id"] = json!(42);
        }),
    ];

    for (name, mutate) in cases {
        let mut doc = base.clone();
        mutate(&mut doc);
        fs::write(&out_path, serde_json::to_vec(&doc).expect("encode")).expect("write");
        assert_eq!(
            run_statusline_ok(root.path(), &out_path),
            "veryn. \u{00b7} UNRESOLVED (report invalid)",
            "wrong type for {name} must produce report invalid"
        );
    }
}
