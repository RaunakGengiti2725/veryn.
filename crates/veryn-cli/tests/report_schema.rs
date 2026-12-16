#[path = "support/schema.rs"]
mod schema;

use schema::Schema;
use serde_json::{Value, json};
use std::{path::Path, process::Command};
use veryn_core::{
    canon::to_compact_string,
    evidence::{AssumptionCheck, AssumptionId, BoundDim, EvidenceClass, UnknownCause},
    report::Coverage,
    task::ResolvedClass,
};

fn analyze(fixture: &str) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .args([
            "analyze",
            &format!("fixtures/{fixture}"),
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{fixture}: {out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn labels(root: &Value) {
    use EvidenceClass::*;
    let defs = &root["$defs"];
    let classes = [
        ReproducedRegression,
        ReproducedViolation,
        EstablishedUnderModel,
        BoundedCheckCompleted,
        StaticCandidate,
        ConventionDeviation,
        Conflict,
        Unknown,
    ];
    assert_eq!(
        defs["EvidenceClass"]["enum"],
        json!(classes.map(EvidenceClass::as_str))
    );
    let resolved = classes
        .into_iter()
        .filter_map(ResolvedClass::from_class)
        .map(|r| EvidenceClass::from(r).as_str())
        .collect::<Vec<_>>();
    assert_eq!(defs["ResolvedClass"]["enum"], json!(resolved));
    assert_eq!(
        defs["UnknownCause"]["enum"],
        json!(
            UnknownCause::ALL
                .iter()
                .map(|v| v.as_str())
                .collect::<Vec<_>>()
        )
    );
    assert_eq!(
        defs["Assumption"]["enum"],
        json!(
            AssumptionId::ALL
                .iter()
                .map(|v| v.as_str())
                .collect::<Vec<_>>()
        )
    );
    assert_eq!(
        defs["AssumptionCheck"]["enum"],
        json!(
            AssumptionCheck::ALL
                .iter()
                .map(|v| v.as_str())
                .collect::<Vec<_>>()
        )
    );
    for (name, keys) in [
        (
            "Checks",
            AssumptionId::ALL
                .iter()
                .map(|v| v.as_str())
                .collect::<Vec<_>>(),
        ),
        (
            "Dimensions",
            BoundDim::ALL.iter().map(|v| v.as_str()).collect(),
        ),
    ] {
        let props = defs[name]["properties"].as_object().unwrap();
        assert_eq!(props.len(), keys.len());
        assert!(keys.into_iter().all(|k| props.contains_key(k)));
    }
    let coverage = [Coverage::Complete, Coverage::Partial, Coverage::Unknown];
    assert_eq!(
        defs["Coverage"]["enum"],
        serde_json::from_str::<Value>(&to_compact_string(&coverage[..])).unwrap()
    );
}

#[test]
fn analysis_reports() {
    let mut deep = Schema::load("veryn.analysis/0");
    let mut project = Schema::load("veryn.analysis/1");
    for schema in [&deep, &project] {
        labels(&schema.root);
    }
    assert_eq!(
        deep.root["properties"],
        project.root["$defs"]["Report"]["properties"]
    );
    for (key, def) in deep.root["$defs"].as_object().unwrap() {
        assert_eq!(def, &project.root["$defs"][key], "{key}");
    }
    for fixture in [
        "ts/cp01_workspace_family",
        "ts/f01_login_vs_admin",
        "ts/f02_reassign_invalidates",
        "ts/f03_alt_branch_join",
        "ts/u_parse_error_fatal",
        "ts/coverage_unlisted",
        "ts/u_opaque_call",
        "ts/fwr_via_loader",
        "route-promote/f01_js",
        "route-promote/f01_tsx",
        "route-promote/f01_py",
        "universal/mixed",
        "conformance",
    ] {
        let report = analyze(fixture);
        if fixture == "conformance" {
            assert_eq!(report["policy_status"], "no policy");
            assert!(report["coverage"]["languages"].as_array().unwrap().len() >= 19);
        }
        if fixture == "ts/u_parse_error_fatal" {
            assert!(report.to_string().contains("\"ParseError\""));
        }
        match report["schema"].as_str() {
            Some("veryn.analysis/0") => deep.check(&report),
            Some("veryn.analysis/1") => project.check(&report),
            other => panic!("{fixture}: unexpected format {other:?}"),
        }
    }
    deep.summary();
    project.summary();
}

#[test]
fn report_controls() {
    let mut schema = Schema::load("veryn.analysis/0");
    let doc = analyze("ts/cp01_workspace_family");
    assert!(schema.accepts(&doc));
    let mut changed = doc.clone();
    changed["obligations"][0]["state"] =
        json!({"Resolved":"EstablishedUnderModel","Unknown":["DynamicCall"]});
    assert!(!schema.accepts(&changed));
    let original = schema.root.clone();
    schema.root["$defs"]["UnknownCause"]["enum"]
        .as_array_mut()
        .unwrap()
        .retain(|s| s != "DynamicCall");
    assert!(!schema.accepts(&doc));
    schema.root = original.clone();
    let mut missing = doc.clone();
    missing["analyzer"]
        .as_object_mut()
        .unwrap()
        .remove("version");
    assert!(!schema.accepts(&missing));
    schema.root["$defs"]["Analyzer"]["required"] = json!([]);
    assert!(
        schema.accepts(&missing),
        "empty required must expose this omission"
    );
    schema.root = original.clone();
    schema.root["$defs"]["Analyzer"]["additionalProperties"] = json!(true);
    assert!(!schema.accepts(&doc));
    schema.root = original;
    schema.root["properties"]["schema"]["const"] = json!("veryn.analysis/1");
    assert!(!schema.accepts(&doc));
    let project = Schema::load("veryn.analysis/1");
    let mut mixed = analyze("universal/mixed");
    assert!(project.accepts(&mixed));
    mixed["inputs"]["grammars"]["example"] = json!(42);
    assert!(!project.accepts(&mixed));
}
