use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};
#[path = "bench_docs.rs"]
mod bench_docs;
#[path = "../benches/f5/run.rs"]
mod run;

const POLICY: &str = include_str!("../../../fixtures/ts/cp01_workspace_family/policy.toml");
fn policy() -> String {
    let (prefix, rest) = POLICY.split_once("[[entrypoint]]").unwrap();
    let first = rest.split_once("[[entrypoint]]").unwrap().0;
    let guards = POLICY.split_once("[[guard]]").unwrap().1;
    format!("{prefix}[[entrypoint]]{first}[[guard]]{guards}").replace(
        "export = \"renameJoin\"",
        "symbol = \"renameJoin\", disambiguator = 0",
    )
}
fn finding(state: Value) -> Value {
    json!({"slice_root":{"repo_path":"src/workspace.ts","qualified_symbol":"renameJoin","disambiguator":0},"state":state})
}
fn report(items: Vec<Value>) -> Value {
    json!({"policy_status":"loaded","analysis":{"obligations":items},"coverage":{"languages":[{"language":"typescript","files":3}],"files":[]},"syntax_sinks":[]})
}
fn row(r: Value) -> Value {
    run::row(
        &r,
        &veryn_verify::policy::parse(&policy()).unwrap(),
        "Fixture",
    )
    .unwrap()
}
#[test]
fn f5_classifies_by_exact_slice_root_triple() {
    let a = finding(json!({"Resolved":"StaticCandidate"}));
    let mut b = a.clone();
    b["slice_root"]["disambiguator"] = json!(1);
    let mut c = a.clone();
    c["slice_root"]["repo_path"] = json!("other.ts");
    let mut d = a.clone();
    d["slice_root"]["qualified_symbol"] = json!("other");
    let v = row(report(vec![a, b, c, d]));
    assert_eq!(v["handler_obligations"], 1);
    assert_eq!(v["static_candidate"], 1);
    assert_eq!(v["other_obligations"], 3);
}
#[test]
fn f5_counts_obligations_not_causes() {
    let v = row(report(vec![finding(
        json!({"Unknown":["OpaqueCall","DynamicCall"]}),
    )]));
    assert_eq!(v["unknown"], 1);
    assert_eq!(
        v["causes"],
        json!([{"cause":"DynamicCall","listing":1,"only":0},{"cause":"OpaqueCall","listing":1,"only":0}])
    );
}
#[test]
fn f5_duplicate_cause_counts_once() {
    let v = row(report(vec![finding(
        json!({"Unknown":["UnsupportedSql","UnsupportedSql"]}),
    )]));
    assert_eq!(v["unknown"], 1);
    assert_eq!(
        v["causes"],
        json!([{"cause":"UnsupportedSql","listing":1,"only":1}])
    );
}
#[test]
fn f5_cause_order_rounding_and_coverage() {
    let mut r = report(vec![
        finding(json!({"Unknown":["OpaqueCall","DynamicCall"]})),
        finding(json!({"Unknown":["OpaqueCall"]})),
        finding(json!({"Resolved":"EstablishedUnderModel"})),
    ]);
    r["coverage"] = json!({"languages":[{"language":"typescript","files":3},{"language":"python","files":3}],"files":[{"status":"skipped"}]});
    r["syntax_sinks"] = json!([{}]);
    let v = row(r);
    assert_eq!(v["unknown_share_permille"], 667);
    assert_eq!(
        v["causes"][0],
        json!({"cause":"OpaqueCall","listing":2,"only":1})
    );
    assert_eq!(v["source_files"], 6);
    assert_eq!(v["language"], "Python");
    assert_eq!(v["skipped_files"], 1);
    assert_eq!(v["syntax_sinks"], 1);
}
#[test]
fn f5_zero_handlers_writes_null_share() {
    assert_eq!(
        row(report(vec![])).get("unknown_share_permille"),
        Some(&Value::Null)
    );
}
#[test]
fn f5_refuses_unloaded_policy() {
    let mut r = report(vec![]);
    r["policy_status"] = json!("absent");
    assert_eq!(
        run::line(&serde_json::to_vec(&r).unwrap(), &policy(), "Fixture"),
        Err("policy not loaded")
    );
}
#[test]
fn f5_refuses_invalid_or_incomplete_report() {
    for text in [
        "{",
        r#"{"policy_status":"loaded"}"#,
        r#"{"policy_status":"loaded","analysis":{}}"#,
    ] {
        assert!(run::line(text.as_bytes(), &policy(), "Fixture").is_err());
    }
}
#[test]
fn f5_unrecognized_state_goes_to_other_state() {
    let v = row(report(vec![
        finding(json!({"Future":"value"})),
        finding(json!({"Resolved":"EstablishedUnderModel"})),
        finding(json!({"Resolved":"StaticCandidate"})),
        finding(json!({"Unknown":[]})),
    ]));
    for k in [
        "other_state",
        "established_under_model",
        "static_candidate",
        "unknown",
    ] {
        assert_eq!(v[k], 1)
    }
    assert_eq!(v["handler_obligations"], 4);
}
#[test]
fn f5_shared_route_failure_nulls_share() {
    let mut r = report(vec![finding(json!({"Unknown":["OpaqueCall"]}))]);
    r["shared"] = json!({"sample.py":{"report":null,"failure":"Unavailable","unmatched":[]}});
    let v = row(r);
    assert!(v["unknown_share_permille"].is_null());
    assert_eq!(v["incomplete"], json!(["shared_route_failure"]));
    assert_eq!(v["unknown"], 1);
}
#[test]
fn f5_shared_finding_counts_by_triple() {
    let mut r = report(vec![]);
    let a = finding(json!({"Unknown":["OpaqueCall"]}));
    let mut b = a.clone();
    b["slice_root"]["disambiguator"] = json!(1);
    r["shared"] = json!({"src/workspace.ts":{"report":{"obligations":[a,b]},"failure":null,"unmatched":[{}]}});
    let v = row(r);
    assert_eq!(v["unknown"], 1);
    assert_eq!(v["other_obligations"], 1);
    assert_eq!(v["unknown_share_permille"], 1000);
}
#[test]
fn f5_line_has_no_fixture_strings() {
    let mut r = report(vec![finding(json!({"Unknown":["OpaqueCall"]}))]);
    r["syntax_sinks"] = json!([{"route":"secretRoute","table":"workspaces","text":"sampleText"}]);
    let line = run::line(&serde_json::to_vec(&r).unwrap(), &policy(), "Fixture").unwrap();
    for s in [
        "src/workspace.ts",
        "renameJoin",
        "secretRoute",
        "workspaces",
        "sampleText",
        "./auth",
        "requireServiceWrite",
    ] {
        assert!(!line.contains(s))
    }
    let positions = bench_docs::RESULT_KEYS.map(|k| line.find(&format!("\"{k}\":")).unwrap());
    assert!(positions.is_sorted());
}
#[test]
fn f5_rejects_bad_label() {
    let bytes = serde_json::to_vec(&report(vec![])).unwrap();
    for label in ["", "Dir/name", "lowercase", &"A".repeat(41)] {
        assert_eq!(run::line(&bytes, &policy(), label), Err("invalid label"));
    }
}

fn fixture(text: &str) -> (ExitCode, PathBuf) {
    let root = std::env::temp_dir().join(format!(
        "f5-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    let src =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/ts/cp01_workspace_family/src");
    for name in ["auth.ts", "db.ts", "workspace.ts"] {
        fs::copy(src.join(name), root.join("src").join(name)).unwrap();
    }
    let path = root.join("policy.toml");
    fs::write(&path, text).unwrap();
    let out = root.join("result.jsonl");
    let code = run::execute(
        [
            "--root".into(),
            root.into_os_string(),
            "--policy".into(),
            path.into_os_string(),
            "--label".into(),
            "Fixture".into(),
            "--out".into(),
            out.clone().into_os_string(),
            "--bench".into(),
        ]
        .into_iter(),
    );
    (code, out)
}
fn refuses(text: &str, reason: &str) {
    let r = serde_json::to_vec(&report(vec![])).unwrap();
    assert_eq!(run::line(&r, text, "Fixture"), Err(reason));
    let (code, out) = fixture(text);
    assert_eq!(code, ExitCode::FAILURE);
    assert!(!out.exists());
}
#[test]
fn f5_refuses_export_entrypoint() {
    refuses(POLICY, "unsupported Export entrypoint")
}
#[test]
fn f5_refuses_symbol_without_disambiguator() {
    refuses(
        &policy().replace(", disambiguator = 0", ""),
        "Symbol without disambiguator",
    )
}
#[test]
fn f5_end_to_end_fixture() {
    let (code, out) = fixture(&policy());
    assert_eq!(code, ExitCode::SUCCESS);
    let text = fs::read_to_string(out).unwrap();
    assert_eq!(text.lines().count(), 1);
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["params"]["policy_sha256"], "be4d837a");
    assert_eq!(
        v["params"]["command"],
        "veryn analyze <root> --coverage --format json"
    );
    let r = &v["results"][0];
    assert_eq!(r["handler_obligations"], 1);
    assert_eq!(r["established_under_model"], 1);
    assert_eq!(r["unknown"], 0);
    assert_eq!(r["other_obligations"], 2);
    assert_eq!(r["unknown_share_permille"], 0);
}

#[test]
fn f5_shared_unmatched_is_disclosed_not_other() {
    let mut r = report(vec![]);
    r["shared"] =
        json!({"sample.py":{"report":{"obligations":[]},"failure":null,"unmatched":[{},{}]}});
    let v = row(r);
    assert_eq!(v["shared_unmatched"], 2);
    assert_eq!(v["other_obligations"], 0);
    assert!(v["unknown_share_permille"].is_null());
}
