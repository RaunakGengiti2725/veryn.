use serde_json::Value;
use std::{fs, path::Path, process::Command, sync::Arc};
use veryn_core::{canon::to_compact_document, id::RepoPath};
use veryn_lang::links;
use veryn_store::capture::{self, ProjectOptions};
use veryn_verify::cold;

const TS: &str = "../../fixtures/links/typescript";
const RPC_GO: &str = "../../fixtures/links-rpc/go";
const RPC_ARRAYS: [&str; 6] = [
    "rpc_server",
    "rpc_client",
    "producer",
    "consumer",
    "link",
    "unmatched",
];

fn fixture_document(root: &str, rpc: bool) -> String {
    let files: Vec<_> = fs::read_dir(root)
        .unwrap()
        .map(Result::unwrap)
        .filter(|entry| entry.file_name() != "expected.toml")
        .map(|entry| {
            (
                RepoPath::new(entry.file_name().to_str().unwrap()).unwrap(),
                fs::read(entry.path()).unwrap(),
            )
        })
        .collect();
    let inputs: Vec<_> = files
        .iter()
        .map(|(path, bytes)| (path, bytes.as_slice()))
        .collect();
    if rpc {
        to_compact_document(&links::rpc::scan(&inputs))
    } else {
        to_compact_document(&links::scan(&inputs))
    }
}

#[test]
fn links_rpc_cli_json_schema_and_order() {
    let text = invoke(&["links", "--rpc", RPC_GO]);
    let doc: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(doc["schema"], "veryn.links-rpc/0");
    assert_eq!(doc.as_object().unwrap().len(), 8);
    assert!(text.starts_with(r#"{"schema":"veryn.links-rpc/0","rpc_server":["#));
    let mut rest = text.as_str();
    for key in RPC_ARRAYS[1..].iter().chain(["coverage"].iter()) {
        rest = rest.split_once(&format!("],\"{key}\":")).unwrap().1;
    }
    fn coordinate(value: &Value) -> (&str, usize, usize) {
        let (prefix, column) = value.as_str().unwrap().rsplit_once(':').unwrap();
        let (file, line) = prefix.rsplit_once(':').unwrap();
        (file, line.parse().unwrap(), column.parse().unwrap())
    }
    for array in RPC_ARRAYS {
        let rows = doc[array].as_array().unwrap();
        assert!(!rows.is_empty(), "{array}");
        let field = if matches!(array, "link" | "unmatched") {
            "from"
        } else {
            "at"
        };
        assert!(
            rows.iter()
                .map(|row| (coordinate(&row[field]), row.get("to").map(coordinate)))
                .is_sorted(),
            "{array}"
        );
    }
}

#[test]
fn links_rpc_cli_matches_library_for_every_fixture() {
    for lang in [
        "typescript",
        "tsx",
        "javascript",
        "python",
        "go",
        "java",
        "csharp",
        "php",
        "ruby",
    ] {
        let root = format!("../../fixtures/links-rpc/{lang}");
        assert_eq!(
            invoke(&["links", "--rpc", &root]),
            fixture_document(&root, true),
            "{lang}"
        );
    }
}

#[test]
fn links_rpc_cli_usage_errors() {
    for args in [
        &[][..],
        &["--rpc"],
        &[TS, "--rpc"],
        &["--rpc", "--rpc", TS],
        &["--other"],
        &["--other", TS],
        &["--rpc", "-x"],
        &["-"],
        &[TS, TS],
        &["--rpc", TS, TS],
        &[""],
        &["--rpc", ""],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_veryn"))
            .arg("links")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(64), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        assert_eq!(
            output.stderr, b"usage: veryn links [--rpc] <dir>\n",
            "{args:?}"
        );
    }
}

#[test]
fn links_rpc_cli_reports_not_scanned() {
    let root = std::env::temp_dir().join(format!("veryn-rpc-skipped-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    // The library counts Kotlin and malformed Go. Only capture sees the declaration.
    let files = [
        ("unsupported.kt", "fun f() {}"),
        ("broken.go", "package p\nfunc f( {"),
        ("types.d.ts", "declare const x: string;"),
    ];
    for (name, code) in files {
        fs::write(root.join(name), code).unwrap();
    }
    let text = invoke(&["links", "--rpc", root.to_str().unwrap()]);
    for (name, _) in files {
        fs::remove_file(root.join(name)).unwrap();
    }
    fs::remove_dir(root).unwrap();
    let doc: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        doc["coverage"]["not_scanned"],
        serde_json::json!({"kotlin":1,"go":1,"typescript":1})
    );
    assert!(doc["coverage"]["scanned"].as_object().unwrap().is_empty());
    for array in RPC_ARRAYS {
        assert!(doc[array].as_array().unwrap().is_empty(), "{array}");
    }
}

#[test]
fn links_rpc_never_change_cold_report() {
    for root in ["tests/data/basic", RPC_GO] {
        let snapshot = capture::project(
            Path::new(root),
            &RepoPath::new("policy.toml").unwrap(),
            &ProjectOptions::new(Arc::new(cold::classify_project_path)),
        )
        .unwrap();
        let expected = to_compact_document(&cold::analyze_project(&snapshot).unwrap());
        let args = ["analyze", root, "--coverage", "--format", "json"];
        assert_eq!(invoke(&args), expected);
        let report: Value = serde_json::from_str(&invoke(&["links", "--rpc", root])).unwrap();
        assert_eq!(
            report["link"].as_array().unwrap().is_empty(),
            root != RPC_GO
        );
        assert_eq!(invoke(&args), expected);
    }
}

#[test]
fn links_http_output_unchanged_by_rpc_mode() {
    let http = invoke(&["links", TS]);
    let rpc = invoke(&["links", "--rpc", TS]);
    assert_eq!(http, fixture_document(TS, false));
    assert_eq!(rpc, fixture_document(TS, true));
    let http: Value = serde_json::from_str(&http).unwrap();
    let rpc: Value = serde_json::from_str(&rpc).unwrap();
    assert_eq!(http["schema"], "veryn.links/0");
    assert_eq!(rpc["schema"], "veryn.links-rpc/0");
    assert_eq!(http["coverage"], rpc["coverage"]);
}

fn invoke(args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{:?}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn links_cli_json_schema_and_order() {
    let text = invoke(&["links", TS]);
    assert_eq!(text, invoke(&["links", TS]));
    let doc: Value = serde_json::from_str(&text).unwrap();
    assert!(text.starts_with(r#"{"schema":"veryn.links/0","route":[{"method":"GET","path":"/docs/{}","at":"server.ts:5:1","handler":"read","status":"static","cause":""}"#));
    assert!(text.contains(r#"],"client":[{"method":"GET","path":"/docs/{}","at":"client.ts:5:1","status":"static","cause":""}"#));
    assert_eq!(doc["client"][5]["at"], "client.ts:10:1");
    assert_eq!(doc["client"][5]["cause"], "DynamicPath");
    assert!(text.contains(r#"],"link":[{"client":"client.ts:5:1","route":"server.ts:5:1","method":"GET","path":"/docs/{}","status":"linked"}"#));
    assert!(text.contains(r#"],"unmatched":[{"client":"client.ts:7:1"}"#));
    assert_eq!(doc["unmatched"][2]["client"], "client.ts:12:1");
    assert!(text.contains(r#"],"coverage":{"scanned":{"typescript":3},"not_scanned":{}}"#));
    fn coordinate(at: &str) -> (&str, usize, usize) {
        let (file, column) = at.rsplit_once(':').unwrap();
        let (file, line) = file.rsplit_once(':').unwrap();
        (file, line.parse().unwrap(), column.parse().unwrap())
    }
    for (array, key) in [
        ("route", "at"),
        ("client", "at"),
        ("unmatched", "client"),
        ("link", "client"),
    ] {
        let rows = doc[array].as_array().unwrap();
        assert!(
            rows.iter()
                .map(|r| (
                    coordinate(r[key].as_str().unwrap()),
                    r["route"].as_str().map(coordinate)
                ))
                .is_sorted()
        );
    }
}

#[test]
fn links_cli_reports_not_scanned_languages() {
    let doc: Value =
        serde_json::from_str(&invoke(&["links", "../../fixtures/conformance/kotlin"])).unwrap();
    assert_eq!(doc["coverage"]["not_scanned"]["kotlin"], 1);
    assert!(doc["coverage"]["scanned"].as_object().unwrap().is_empty());
}

#[test]
fn links_wave1_cli_scans_wave1() {
    let doc: serde_json::Value =
        serde_json::from_str(&invoke(&["links", "../../fixtures/links/go"])).unwrap();
    assert_eq!(doc["coverage"]["scanned"]["go"], 1);
}

#[test]
fn links_never_change_cold_report() {
    // Different inputs have different project digests. Compare the complete
    // document to the cold driver for each input, before and after linking.
    for root in ["tests/data/basic", TS] {
        let snapshot = capture::project(
            Path::new(root),
            &RepoPath::new("policy.toml").unwrap(),
            &ProjectOptions::new(Arc::new(cold::classify_project_path)),
        )
        .unwrap();
        let expected = to_compact_document(&cold::analyze_project(&snapshot).unwrap());
        let args = ["analyze", root, "--coverage", "--format", "json"];
        assert_eq!(invoke(&args), expected);
        let report: Value = serde_json::from_str(&invoke(&["links", root])).unwrap();
        assert_eq!(report["link"].as_array().unwrap().is_empty(), root != TS);
        assert_eq!(invoke(&args), expected);
    }
}
