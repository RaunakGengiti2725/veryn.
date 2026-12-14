use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

const TS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/ts");

fn run(command: &str, path: &Path, args: &[&str], status: i32) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg(command)
        .arg(path)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(status), "{path:?}: {out:?}");
    if status == 0 {
        assert!(out.stderr.is_empty(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    } else {
        assert!(out.stdout.is_empty(), "{out:?}");
        String::from_utf8(out.stderr).unwrap()
    }
}

fn save(content: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    loop {
        let path = std::env::temp_dir().join(format!(
            "veryn-receipts-{}-{}.json",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::File::create_new(&path) {
            Ok(mut file) => {
                file.write_all(content.as_bytes()).unwrap();
                return path;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("{e}"),
        }
    }
}

fn report(n: usize) -> Value {
    let rows: Vec<_> = (0..n)
        .map(|i| {
            json!({
                "id": format!("b3:{i:064x}"), "state":{"Resolved":"StaticCandidate"},
                "stable_requirement":{"action":"read"}, "requirement":{"resource":"file"},
                "site":{"callee_hint":format!("call{i}"),"at":format!("a:{i}")},
                "slice_root":{"qualified_symbol":format!("f{i}")},
                "evidence":[], "taints":[]
            })
        })
        .collect();
    json!({"schema":"veryn.analysis/0", "obligations":rows, "unknowns":[], "functions":[],
        "coverage":{"skipped_files":[], "unmodeled_sinks":[], "unknown_functions":[]}})
}

fn receipts(doc: &Value, args: &[&str]) -> String {
    run("receipts", &save(&doc.to_string()), args, 0)
}

#[test]
fn receipts_groups_by_root_cause() {
    let json = run(
        "analyze",
        &Path::new(TS).join("cp01_workspace_family"),
        &["--format", "json"],
        0,
    );
    assert_eq!(
        run("receipts", &save(&json), &[], 0),
        "1. Resolved:StaticCandidate · update · saveWorkspace · 1 obligation(s)
  src/workspace.ts:20:9 in renameWrongResource
2. Unknown:DynamicCall · update · saveWorkspace · 1 obligation(s)
  src/workspace.ts:27:9 in renameDynamic
3. Resolved:EstablishedUnderModel · update · saveWorkspace · 1 obligation(s)
  src/workspace.ts:12:9 in renameJoin
coverage: 0 skipped file(s), 0 unmodeled sink(s), 0 unknown function(s), 1 function(s) not complete, 1 unknown site(s)
All 3 obligations are in the JSON report.
"
    );
}

#[test]
fn receipts_caps_at_seven_and_counts_hidden() {
    let mut doc = report(10);
    let rows = &mut doc["obligations"];
    rows[0]["site"]["callee_hint"] = Value::Null;
    rows[1]["site"]
        .as_object_mut()
        .unwrap()
        .remove("callee_hint");
    rows[2]["site"]["callee_hint"] = json!("(no callee)");
    let out = receipts(&doc, &[]);
    assert!(
        out.starts_with("1. Resolved:StaticCandidate · read · (no callee) · 2 obligation(s)\n")
    );
    assert!(out.contains("2. Resolved:StaticCandidate · read · (no callee) · 1 obligation(s)\n"));
    assert_eq!(out.matches(" · read · ").count(), 7);
    assert!(out.lines().any(|line| line == "+ 2 more group(s) with 2 obligation(s), 2 of them not passing; rerun with --max-groups 9 or read the JSON report"));
}

#[test]
fn receipts_never_hides_failures_behind_passes() {
    let mut doc = report(9);
    for i in 0..8 {
        doc["obligations"][i]["state"] =
            json!({"Resolved":if i%2==0 {"EstablishedUnderModel"} else {"BoundedCheckCompleted"}});
    }
    let out = receipts(&doc, &["--max-groups", "1"]);
    assert!(out.starts_with("1. Resolved:StaticCandidate · read · call8 · 1 obligation(s)\n"));
    assert!(out.contains("+ 8 more group(s) with 8 obligation(s), 0 of them not passing;"));
}

#[test]
fn receipts_order_independent() {
    let mut doc = report(12);
    for i in 0..5 {
        doc["obligations"][i]["site"] = json!({"callee_hint":"z","at":"a:1"});
    }
    let expected = receipts(&doc, &[]);
    assert!(expected.contains("z · 5 obligation(s)\n  a:1 in f0\n  a:1 in f1\n  a:1 in f2\n2."));
    doc["obligations"].as_array_mut().unwrap().reverse();
    assert_eq!(receipts(&doc, &[]), expected);
    doc["obligations"].as_array_mut().unwrap().rotate_left(4);
    assert_eq!(receipts(&doc, &[]), expected);
}

#[test]
fn receipts_reports_coverage_gaps() {
    let mut doc = report(0);
    assert_eq!(
        receipts(&doc, &[]),
        "coverage: no recorded gaps\nAll 0 obligations are in the JSON report.\n"
    );
    doc["functions"] = json!([{"coverage":"Partial"}]);
    assert!(receipts(&doc,&[]).starts_with("coverage: 0 skipped file(s), 0 unmodeled sink(s), 0 unknown function(s), 1 function(s) not complete, 0 unknown site(s)\n"));
    doc["functions"] = json!([{"coverage":"Complete"}]);
    doc["unknowns"] = json!([{}]);
    assert!(receipts(&doc,&[]).starts_with("coverage: 0 skipped file(s), 0 unmodeled sink(s), 0 unknown function(s), 0 function(s) not complete, 1 unknown site(s)\n"));
    doc["functions"] = json!([{},{"coverage":null},{"coverage":"Unknown"},{"coverage":1},{"coverage":"Partial"},{"coverage":"Complete"}]);
    doc["coverage"] = json!({"skipped_files":[{},{}],"unmodeled_sinks":[{},{},{}],"unknown_functions":[{},{},{},{}]});
    assert!(receipts(&doc,&[]).starts_with("coverage: 2 skipped file(s), 3 unmodeled sink(s), 4 unknown function(s), 5 function(s) not complete, 1 unknown site(s)\n"));
}

#[test]
fn receipts_unrecognized_state_sorts_first() {
    let mut doc = report(7);
    let rows = &mut doc["obligations"];
    rows[0]["state"] = json!({"Resolved":"ReproducedRegression"});
    rows[1]["state"] = json!({"Future":1});
    rows[2]["state"] = json!({"Resolved":"FutureClass"});
    rows[3].as_object_mut().unwrap().remove("state");
    rows[4]["state"] = json!({"Conflict":"bad"});
    rows[5]["state"] = json!({"Unknown":false});
    rows[6]["state"] = json!({"Resolved":"EstablishedUnderModel","Future":true});
    let out = receipts(&doc, &[]);
    assert_eq!(out.matches(". Unrecognized ·").count(), 6);
    assert!(out.contains("7. Resolved:ReproducedRegression"));
    assert!(
        receipts(&doc, &["--max-groups", "1"])
            .contains("+ 6 more group(s) with 6 obligation(s), 6 of them not passing;")
    );
}

#[test]
fn receipts_rank_states_and_group_conflicts_without_evidence_ids() {
    let mut doc = report(11);
    let states = [
        json!({"Resolved":"BoundedCheckCompleted"}),
        json!("Unresolved"),
        json!({"Unknown":["OpaqueCall"]}),
        json!({"Conflict":["a","b"]}),
        json!({"Resolved":"StaticCandidate"}),
        json!({"Resolved":"ReproducedViolation"}),
        json!({"Resolved":"ReproducedRegression"}),
        json!({"Resolved":"EstablishedUnderModel"}),
        json!({"Conflict":["c","d"]}),
        json!({"Unknown":["DynamicCall","OpaqueCall"]}),
        json!({"Resolved":"StaticCandidate"}),
    ];
    for (i, state) in states.into_iter().enumerate() {
        doc["obligations"][i]["state"] = state;
        doc["obligations"][i]["site"]["callee_hint"] = json!("same");
    }
    doc["obligations"][4]["stable_requirement"]["action"] = json!("write");
    let out = receipts(&doc, &["--max-groups", "50"]);
    let headers: Vec<_> = out.lines().filter(|s| s.contains(" · ")).collect();
    assert_eq!(
        headers,
        [
            "1. Resolved:ReproducedRegression · read · same · 1 obligation(s)",
            "2. Resolved:ReproducedViolation · read · same · 1 obligation(s)",
            "3. Conflict · read · same · 2 obligation(s)",
            "4. Resolved:StaticCandidate · read · same · 1 obligation(s)",
            "5. Resolved:StaticCandidate · write · same · 1 obligation(s)",
            "6. Unknown:DynamicCall+OpaqueCall · read · same · 1 obligation(s)",
            "7. Unknown:OpaqueCall · read · same · 1 obligation(s)",
            "8. Unresolved · read · same · 1 obligation(s)",
            "9. Resolved:EstablishedUnderModel · read · same · 1 obligation(s)",
            "10. Resolved:BoundedCheckCompleted · read · same · 1 obligation(s)",
        ]
    );
    assert!(
        receipts(&doc, &["--max-groups", "2"])
            .contains("+ 8 more group(s) with 9 obligation(s), 7 of them not passing;")
    );
}

#[test]
fn receipts_total_equals_json_obligations() {
    let mut dirs = 0;
    for entry in fs::read_dir(TS).unwrap() {
        let path = entry.unwrap().path();
        if !path.is_dir() {
            continue;
        }
        dirs += 1;
        let file = path.join("expected.json");
        let doc: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        let rows = doc["obligations"].as_array().unwrap();
        let open = rows
            .iter()
            .filter(|r| {
                !matches!(
                    r["state"]["Resolved"].as_str(),
                    Some("EstablishedUnderModel" | "BoundedCheckCompleted")
                )
            })
            .count();
        for limit in ["1", "50"] {
            let out = run("receipts", &file, &["--max-groups", limit], 0);
            let mut total = 0;
            let mut nonpass = 0;
            for line in out.lines() {
                if line.starts_with("+ ") {
                    let parts: Vec<_> = line.split_whitespace().collect();
                    total += parts[5].parse::<usize>().unwrap();
                    nonpass += parts[7].parse::<usize>().unwrap();
                } else if let Some((head, count)) = line.rsplit_once(" · ") {
                    let n = count.split_once(' ').unwrap().0.parse::<usize>().unwrap();
                    total += n;
                    if !head.contains(". Resolved:EstablishedUnderModel ·")
                        && !head.contains(". Resolved:BoundedCheckCompleted ·")
                    {
                        nonpass += n;
                    }
                }
            }
            assert_eq!((total, nonpass), (rows.len(), open), "{path:?}: {out}");
            assert!(out.ends_with(&format!(
                "All {} obligations are in the JSON report.\n",
                rows.len()
            )));
        }
    }
    assert!(dirs > 0);
}

#[test]
fn receipts_rejects_bad_input() {
    let project = run(
        "analyze",
        &Path::new(TS).join("../universal/mixed"),
        &["--format", "json"],
        0,
    );
    assert_eq!(
        run("receipts", &save(&project), &[], 2),
        "veryn: unsupported report schema veryn.analysis/1\n"
    );
    let bad = save("{");
    run("receipts", &bad, &[], 2);
    run("receipts", &bad.join("missing"), &[], 2);
    for args in [
        &["--max-groups", "0"][..],
        &["--max-groups", "51"],
        &["--bad"],
    ] {
        assert!(run("receipts", &bad, args, 64).starts_with("usage:"));
    }
    for (parent, key, name) in [
        ("", "obligations", "obligations"),
        ("", "unknowns", "unknowns"),
        ("", "functions", "functions"),
        ("", "coverage", "coverage"),
        ("/coverage", "skipped_files", "coverage.skipped_files"),
        ("/coverage", "unmodeled_sinks", "coverage.unmodeled_sinks"),
        (
            "/coverage",
            "unknown_functions",
            "coverage.unknown_functions",
        ),
        ("/obligations/0", "id", "id"),
        ("/obligations/0/site", "at", "site.at"),
        (
            "/obligations/0/stable_requirement",
            "action",
            "stable_requirement.action",
        ),
        (
            "/obligations/0/slice_root",
            "qualified_symbol",
            "slice_root.qualified_symbol",
        ),
    ] {
        let mut doc = report(1);
        doc.pointer_mut(parent)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove(key);
        let error = format!("veryn: report is missing or has an invalid {name}\n");
        assert_eq!(run("receipts", &save(&doc.to_string()), &[], 2), error);
        doc.pointer_mut(parent).unwrap()[key] = json!(1);
        assert_eq!(run("receipts", &save(&doc.to_string()), &[], 2), error);
    }
}

#[test]
fn explain_prints_one_obligation() {
    let mut doc = report(2);
    let row = &mut doc["obligations"][1];
    row["id"] = json!("b3:1234567890");
    row["state"] = json!({"Unknown":["DynamicCall","OpaqueCall"]});
    row["evidence"] = json!([{"id":"first","class":"Unknown","checker":"a"},{"id":"second","class":"Unknown","checker":"b"}]);
    row["taints"] = json!([{"cause":"OpaqueCall"}]);
    let path = save(&doc.to_string());
    let out = run("explain", &path, &["b3:12345678"], 0);
    assert_eq!(out, run("explain", &path, &["b3:1234567890"], 0));
    for field in [
        "id: b3:1234567890",
        "state: Unknown:DynamicCall+OpaqueCall",
        "requirement: {\"resource\":\"file\"}",
        "stable_requirement: {\"action\":\"read\"}",
        "slice_root: {\"qualified_symbol\":\"f1\"}",
        "site: {",
        "call1",
        "first class: Unknown checker: a",
        "second class: Unknown checker: b",
        "taints: [{\"cause\":\"OpaqueCall\"}]",
    ] {
        assert!(out.contains(field), "{field}: {out}");
    }
    assert!(!out.contains("call0"));
}

#[test]
fn explain_rejects_ambiguous_or_missing_prefix() {
    let path = save(&report(12).to_string());
    for id in ["b3:00000000", "b3:ffffffff", "b3:0000000"] {
        let err = run("explain", &path, &[id], 2);
        assert!(err.contains(&format!("b3:{:064x}", 0)));
        assert!(!err.contains(&format!("b3:{:064x}", 10)));
        assert_eq!(err.matches("b3:00000000").count(), 10);
    }
    run("explain", &save(&report(1).to_string()), &["b3:0000000"], 2);
}
