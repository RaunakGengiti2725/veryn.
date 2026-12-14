use serde_json::Value;
use std::{path::Path, process::Command, sync::Arc};
use veryn_core::{canon::to_compact_document, id::RepoPath};
use veryn_store::capture::{self, ProjectOptions};
use veryn_verify::cold;

const TS: &str = "../../fixtures/links/typescript";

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
