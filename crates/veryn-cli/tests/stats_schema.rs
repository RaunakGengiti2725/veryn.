#[path = "support/schema.rs"]
mod schema;

use schema::Schema;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::Path,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use veryn_core::{
    canon::to_compact_string,
    evidence::{EvidenceClass, UnknownCause},
    report::project::SharedFailure,
};
use veryn_lang::universal::REGISTRY;

fn copy_tree(src: &Path, dst: &Path) {
    fs::create_dir(dst).unwrap();
    for entry in fs::read_dir(src).unwrap().map(Result::unwrap) {
        let dest = dst.join(entry.file_name());
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            copy_tree(&entry.path(), &dest);
        } else {
            assert!(kind.is_file());
            fs::copy(entry.path(), dest).unwrap();
        }
    }
}

fn stats(fixture: &str) -> Value {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "stats-schema-{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&dir).unwrap();
    let project = dir.join("input");
    copy_tree(&Path::new("../../fixtures").join(fixture), &project);
    let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .current_dir(&dir)
        .args([
            "analyze",
            "input",
            "--format",
            "json",
            "--stats-out",
            "counts.json",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{fixture}: {out:?}");
    let doc: Value = serde_json::from_slice(&fs::read(dir.join("counts.json")).unwrap()).unwrap();
    if fixture == "ts/u_parse_error_fatal" {
        assert!(doc.to_string().contains("\"ParseError\""));
    }
    if fixture == "conformance" {
        assert_eq!(doc["policy"], "no policy");
        assert!(doc["deep"].is_null());
    }
    doc
}

fn names(values: &Value) -> BTreeSet<&str> {
    values
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect()
}
fn labels(root: &Value) {
    use EvidenceClass::*;
    let defs = &root["$defs"];
    let keys = |name: &str| {
        defs[name]["properties"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>()
    };
    for key in [
        "States",
        "Statuses",
        "Coverage",
        "DepthHistogram",
        "ScanHistogram",
    ] {
        assert_eq!(keys(key), names(&defs[key]["required"]), "{key}");
    }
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
        keys("States"),
        classes
            .into_iter()
            .map(EvidenceClass::as_str)
            .chain(["Unresolved"])
            .collect()
    );
    let causes: BTreeSet<_> = UnknownCause::ALL.iter().map(|c| c.as_str()).collect();
    assert_eq!(keys("Causes"), causes);
    assert_eq!(
        keys("DepthErrors"),
        causes.iter().copied().chain(["ReadError"]).collect()
    );
    let project = include_str!("../../veryn-core/src/report/project.rs");
    let policy = project
        .split_once("pub fn policy_status(")
        .unwrap()
        .1
        .split_once("\n    }")
        .unwrap()
        .0;
    let mut words: Vec<_> = policy
        .split('"')
        .skip(1)
        .step_by(2)
        .map(Value::from)
        .collect();
    words.push(Value::Null);
    for branch in root["oneOf"].as_array().unwrap() {
        assert_eq!(branch["properties"]["policy"]["enum"], json!(words));
    }
    let shared = &defs["SharedFile"]["oneOf"];
    for row in shared.as_array().unwrap() {
        assert_eq!(
            names(&row["properties"]["grammar"]["enum"]),
            REGISTRY.iter().map(|g| g.id()).collect()
        );
    }
    let failures = [SharedFailure::Compile, SharedFailure::Panic];
    assert_eq!(
        shared[1]["properties"]["failure"]["enum"],
        serde_json::from_str::<Value>(&to_compact_string(&failures[..])).unwrap()
    );
}

#[test]
fn stats_documents() {
    let mut schema = Schema::load("veryn-stats/1");
    labels(&schema.root);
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
        let doc = stats(fixture);
        schema.check(&doc);
    }
    schema.summary();
}

#[test]
fn stats_controls() {
    let mut schema = Schema::load("veryn-stats/1");
    let doc = stats("ts/f03_alt_branch_join");
    assert!(schema.accepts(&doc));
    assert_eq!(doc["policy"], "loaded");
    assert!(doc["deep"].is_object());
    for (pointer, value) in [
        ("/deep", json!({})),
        ("/discovery/languages", json!({"unknown:abc":false})),
        ("/deep/unknowns_by_cause", json!({"invented":1})),
        (
            "/measurements/prescan/typescript/max_chain/histogram",
            json!({}),
        ),
    ] {
        let mut changed = doc.clone();
        *changed.pointer_mut(pointer).unwrap() = value;
        assert!(!schema.accepts(&changed), "{pointer}");
    }
    let original = schema.root.clone();
    let mut missing = doc.clone();
    missing["discovery"]
        .as_object_mut()
        .unwrap()
        .remove("files");
    assert!(!schema.accepts(&missing));
    schema.root["$defs"]["Discovery"]["required"] = json!([]);
    assert!(schema.accepts(&missing));
    schema.root = original.clone();
    schema.root["$defs"]["Deep"]["additionalProperties"] = json!(true);
    assert!(!schema.accepts(&doc));
    schema.root = original.clone();
    schema.root["properties"]["schema"]["const"] = json!("wrong");
    assert!(!schema.accepts(&doc));
    schema.root = original;
    for branch in schema.root["oneOf"].as_array_mut().unwrap() {
        branch["properties"]["policy"]["enum"]
            .as_array_mut()
            .unwrap()
            .retain(|v| v != "loaded");
    }
    assert!(!schema.accepts(&doc));
}
