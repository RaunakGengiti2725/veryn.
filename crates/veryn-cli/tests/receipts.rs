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
unknown causes in the groups above:
  DynamicCall: A dynamic or computed call reaches the principal or a resource.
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
    let path = save(&project);
    assert_eq!(
        run("receipts", &path, &[], 2),
        format!(
            "veryn: {}: unsupported report schema veryn.analysis/1\n",
            path.display()
        )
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

#[test]
fn witness_prints_path_witness_steps() {
    let json = run(
        "analyze",
        &Path::new(TS).join("f03_twin"),
        &["--format", "json"],
        0,
    );
    let path = save(&json);
    let id = "b3:272884bc6eb0701f2f730078e8b73c8b6639506ff3d8b86285a64e67cbfa6a0f";
    let expected = format!(
        "id: {id}
state: Resolved:StaticCandidate
evidence: b3:52ca632a936b8a388e30540fdaee72b8688f8a2ecc0cf55ec5067ff4c8c453c8 class: StaticCandidate checker: perm-dataflow/0
path witness:
  1. src/workspace.ts:7:7 branch false
  2. src/workspace.ts:9:9 no derivation for ws#0.id@0
fact origins:
  none recorded
near misses:
  none recorded
unknown causes:
  none recorded
reproduction:
  none recorded
source: {} (a report file; it is not checked against the current tree)
",
        path.display()
    );
    assert_eq!(run("witness", &path, &[id], 0), expected);
    assert_eq!(run("witness", &path, &["b3:272884bc"], 0), expected);
}

#[test]
fn witness_reports_absence_explicitly() {
    let json = run(
        "analyze",
        &Path::new(TS).join("cp01_workspace_family"),
        &["--format", "json"],
        0,
    );
    let path = save(&json);
    let out = run("witness", &path, &["b3:a745081c"], 0);
    assert!(
        out.contains("state: Resolved:EstablishedUnderModel\n"),
        "{out}"
    );
    assert!(out.contains("path witness:\n  none recorded\n"), "{out}");
    assert!(
        out.contains(
            "fact origins:\n  src/workspace.ts:8:11 ServiceWrite(user#0,ws#0)\n  src/workspace.ts:10:11 WorkspaceAdmin(user#0,ws#0)\n"
        ),
        "{out}"
    );
    assert!(!out.contains("fact origins:\n  none recorded\n"), "{out}");
    assert!(out.contains("near misses:\n  none recorded\n"), "{out}");
    assert!(out.contains("unknown causes:\n  none recorded\n"), "{out}");
    assert!(out.contains("reproduction:\n  none recorded\n"), "{out}");

    let nm_out = run("witness", &path, &["b3:83c2327d"], 0);
    assert!(
        nm_out.contains(
            "near misses:\n  src/workspace.ts:19:9 covers ws#0 (requireWorkspaceAdmin)\n"
        ),
        "{nm_out}"
    );

    let mut empty_ev = report(1);
    let empty_id = "b3:0000000000000000000000000000000000000000000000000000000000000000";
    let empty_path = save(&empty_ev.to_string());
    let empty_out = run("witness", &empty_path, &[empty_id], 0);
    assert!(
        empty_out.contains("evidence: none recorded\n"),
        "{empty_out}"
    );

    empty_ev["obligations"][0]["evidence"] = json!([{
        "id": "b3:ev0",
        "class": "ReproducedViolation",
        "checker": "replay/0",
        "path_witness": {"steps": []},
        "witness_extent": {"max_steps": 4},
        "witness_trace": [{"function": "f"}, {"function": "g"}]
    }]);
    let repro_out = run("witness", &save(&empty_ev.to_string()), &[empty_id], 0);
    assert!(
        repro_out.contains("path witness:\n  (entry to sink, no steps)\n"),
        "{repro_out}"
    );
    assert!(
        repro_out.contains(
            "reproduction:\n  witness_extent: {\"max_steps\":4}\n  witness_trace: 2 entry(s)\n"
        ),
        "{repro_out}"
    );
}

#[test]
fn witness_prints_unknown_causes() {
    let json = run(
        "analyze",
        &Path::new(TS).join("cp01_workspace_family"),
        &["--format", "json"],
        0,
    );
    let path = save(&json);
    let out = run("witness", &path, &["b3:0eff03c9"], 0);
    assert!(out.contains("state: Unknown:DynamicCall\n"), "{out}");
    assert!(out.contains("unknown causes:\n  DynamicCall\n"), "{out}");
    assert!(!out.contains("unknown causes:\n  none recorded\n"), "{out}");
}

#[test]
fn witness_json_copies_report_values() {
    let json = run(
        "analyze",
        &Path::new(TS).join("f03_twin"),
        &["--format", "json"],
        0,
    );
    let report_doc: Value = serde_json::from_str(&json).unwrap();
    let row = &report_doc["obligations"][0];
    let id = row["id"].as_str().unwrap();
    let path = save(&json);
    let out = run("witness", &path, &[id, "--format", "json"], 0);
    assert_eq!(out, run("witness", &path, &[id, "--format=json"], 0));
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["obligation"], row["id"]);
    assert_eq!(parsed["state"], row["state"]);
    assert_eq!(parsed["evidence"], row["evidence"]);
}

#[test]
fn witness_rejects_malformed_evidence() {
    let base_json = run(
        "analyze",
        &Path::new(TS).join("f03_twin"),
        &["--format", "json"],
        0,
    );
    let base: Value = serde_json::from_str(&base_json).unwrap();
    let id = base["obligations"][0]["id"].as_str().unwrap();
    let ev_id = base["obligations"][0]["evidence"][0]["id"]
        .as_str()
        .unwrap();

    // (a) Unknown item with empty or missing unknown_causes.
    let mut empty_unknown = base.clone();
    empty_unknown["obligations"][0]["evidence"][0]["class"] = json!("Unknown");
    empty_unknown["obligations"][0]["evidence"][0]["unknown_causes"] = json!([]);
    let empty_unknown_path = save(&empty_unknown.to_string());
    for args in [&[id][..], &[id, "--format", "json"]] {
        let err = run("witness", &empty_unknown_path, args, 2);
        assert!(err.contains("unknown_causes"), "{err}");
        assert!(err.contains(ev_id), "{err}");
        assert!(!err.contains("none recorded"), "{err}");
    }
    let mut missing_unknown = empty_unknown;
    missing_unknown["obligations"][0]["evidence"][0]
        .as_object_mut()
        .unwrap()
        .remove("unknown_causes");
    let err = run("witness", &save(&missing_unknown.to_string()), &[id], 2);
    assert!(err.contains("unknown_causes"), "{err}");
    assert!(err.contains(ev_id), "{err}");
    assert!(!err.contains("none recorded"), "{err}");

    // (b) Path witness step whose `at` is a number (123) instead of a string.
    let mut bad_at = base.clone();
    bad_at["obligations"][0]["evidence"][0]["path_witness"]["steps"][0]["at"] = json!(123);
    let bad_at_path = save(&bad_at.to_string());
    for args in [&[id][..], &[id, "--format", "json"]] {
        let err = run("witness", &bad_at_path, args, 2);
        assert!(err.contains("path_witness"), "{err}");
        assert!(err.contains("at"), "{err}");
        assert!(err.contains(ev_id), "{err}");
        assert!(!err.contains("none recorded"), "{err}");
    }

    // (c) Unsupported report schema.
    let project = run(
        "analyze",
        &Path::new(TS).join("../universal/mixed"),
        &["--format", "json"],
        0,
    );
    let err = run("witness", &save(&project), &[id], 2);
    assert!(err.contains("veryn.analysis/1"), "{err}");
    assert!(!err.contains("none recorded"), "{err}");

    // (d) Synthetic reversed-step report from f03_twin: preserves report order (kills mW2).
    let mut reversed = base.clone();
    reversed["obligations"][0]["evidence"][0]["path_witness"]["steps"]
        .as_array_mut()
        .unwrap()
        .reverse();
    let rev_out = run("witness", &save(&reversed.to_string()), &[id], 0);
    assert!(
        rev_out.contains(
            "path witness:\n  1. src/workspace.ts:9:9 no derivation for ws#0.id@0\n  2. src/workspace.ts:7:7 branch false\n"
        ),
        "{rev_out}"
    );
}

#[test]
fn witness_rejects_ambiguous_or_missing_prefix() {
    let path = save(&report(12).to_string());
    for id in ["b3:00000000", "b3:ffffffff", "b3:0000000"] {
        let err = run("witness", &path, &[id], 2);
        assert!(err.contains(&format!("b3:{:064x}", 0)));
        assert!(!err.contains(&format!("b3:{:064x}", 10)));
        assert_eq!(err.matches("b3:00000000").count(), 10);
    }
    run("witness", &save(&report(1).to_string()), &["b3:0000000"], 2);
    let bad_fmt = run("witness", &path, &["b3:00000000", "--format", "xml"], 64);
    assert!(bad_fmt.starts_with("usage:"), "{bad_fmt}");
}

#[test]
fn witness_marks_report_source() {
    let json = run(
        "analyze",
        &Path::new(TS).join("f03_twin"),
        &["--format", "json"],
        0,
    );
    let path = save(&json);
    let id = "b3:272884bc";
    let caveat = format!(
        "{} (a report file; it is not checked against the current tree)",
        path.display()
    );
    let text = run("witness", &path, &[id], 0);
    assert!(
        text.ends_with(&format!("source: {caveat}\n")),
        "missing source line: {text}"
    );
    let json_out = run("witness", &path, &[id, "--format", "json"], 0);
    let parsed: Value = serde_json::from_str(&json_out).unwrap();
    assert_eq!(parsed["source_note"], json!(caveat));
}

#[test]
fn witness_prints_every_evidence_item_in_order() {
    let mut doc = report(1);
    doc["obligations"][0]["evidence"] = json!([
        {
            "id": "b3:ev9",
            "class": "StaticCandidate",
            "checker": "perm-dataflow/0",
            "unknown_causes": ["Timeout"]
        },
        {
            "id": "b3:ev1",
            "class": "Unknown",
            "checker": "perm-dataflow/0",
            "unknown_causes": ["DynamicCall"]
        }
    ]);
    let path = save(&doc.to_string());
    let id = format!("b3:{:064x}", 0);
    let expected = format!(
        "id: {id}
state: Resolved:StaticCandidate
evidence: b3:ev9 class: StaticCandidate checker: perm-dataflow/0
path witness:
  none recorded
fact origins:
  none recorded
near misses:
  none recorded
unknown causes:
  Timeout
reproduction:
  none recorded
evidence: b3:ev1 class: Unknown checker: perm-dataflow/0
path witness:
  none recorded
fact origins:
  none recorded
near misses:
  none recorded
unknown causes:
  DynamicCall
reproduction:
  none recorded
source: {} (a report file; it is not checked against the current tree)
",
        path.display()
    );
    assert_eq!(run("witness", &path, &[&id], 0), expected);
}

#[test]
fn receipts_lists_meanings_for_shown_unknown_causes() {
    let mut doc = report(4);
    let rows = &mut doc["obligations"];
    rows[0]["state"] = json!({"Unknown": ["OpaqueCall"]});
    rows[3]["state"] = json!({"Unknown": ["OpaqueCall"]});
    rows[3]["site"]["callee_hint"] = json!("call0");
    rows[1]["state"] = json!({"Unknown": ["DynamicCall", "OpaqueCall"]});
    assert_eq!(
        receipts(&doc, &[]),
        "1. Resolved:StaticCandidate · read · call2 · 1 obligation(s)
  a:2 in f2
2. Unknown:OpaqueCall · read · call0 · 2 obligation(s)
  a:0 in f0
  a:3 in f3
3. Unknown:DynamicCall+OpaqueCall · read · call1 · 1 obligation(s)
  a:1 in f1
unknown causes in the groups above:
  DynamicCall: A dynamic or computed call reaches the principal or a resource.
  OpaqueCall: A call whose behavior is opaque reaches the principal or a resource.
coverage: no recorded gaps
All 4 obligations are in the JSON report.
"
    );
}

#[test]
fn receipts_meanings_only_for_shown_unknown_groups() {
    let out_a = receipts(&report(2), &[]);
    assert!(
        !out_a.lines().any(|line| line.starts_with("unknown causes")),
        "{out_a}"
    );

    let mut doc = report(2);
    doc["obligations"][1]["state"] = json!({"Unknown": ["DynamicCall"]});
    let out_b = receipts(&doc, &["--max-groups", "1"]);
    assert!(
        !out_b.lines().any(|line| line.starts_with("unknown causes")),
        "{out_b}"
    );
    assert!(
        out_b.lines().any(|line| {
            line == "+ 1 more group(s) with 1 obligation(s), 1 of them not passing; rerun with --max-groups 2 or read the JSON report"
        }),
        "{out_b}"
    );

    let out_c = receipts(&doc, &["--max-groups", "2"]);
    assert_eq!(
        out_c,
        "1. Resolved:StaticCandidate · read · call0 · 1 obligation(s)
  a:0 in f0
2. Unknown:DynamicCall · read · call1 · 1 obligation(s)
  a:1 in f1
unknown causes in the groups above:
  DynamicCall: A dynamic or computed call reaches the principal or a resource.
coverage: no recorded gaps
All 2 obligations are in the JSON report.
"
    );
}

#[test]
fn receipts_unrecognized_cause_keeps_a_line() {
    let mut doc = report(1);
    doc["obligations"][0]["state"] = json!({"Unknown": ["FutureCause", "DepthCap"]});
    assert_eq!(
        receipts(&doc, &[]),
        "1. Unknown:FutureCause+DepthCap · read · call0 · 1 obligation(s)
  a:0 in f0
unknown causes in the groups above:
  DepthCap: The byte scan or semantic nesting exceeded a depth limit.
  FutureCause: (unrecognized cause; no meaning recorded)
coverage: no recorded gaps
All 1 obligations are in the JSON report.
"
    );
}

#[test]
fn explain_prints_cause_meanings() {
    let mut doc = report(2);
    doc["obligations"][1]["id"] = json!("b3:1234567890");
    doc["obligations"][1]["state"] =
        json!({"Unknown": ["OpaqueCall", "DynamicCall", "FutureCause"]});
    let path = save(&doc.to_string());

    let out = run("explain", &path, &["b3:12345678"], 0);
    let lines: Vec<_> = out.lines().collect();
    let state_idx = lines
        .iter()
        .position(|&line| line == "state: Unknown:OpaqueCall+DynamicCall+FutureCause")
        .expect("missing state line");
    assert_eq!(
        &lines[state_idx + 1..state_idx + 4],
        &[
            "cause: OpaqueCall: A call whose behavior is opaque reaches the principal or a resource.",
            "cause: DynamicCall: A dynamic or computed call reaches the principal or a resource.",
            "cause: FutureCause: (unrecognized cause; no meaning recorded)",
        ]
    );
    assert!(lines[state_idx + 4].starts_with("requirement: "), "{out}");

    let id0 = format!("b3:{:064x}", 0);
    let out0 = run("explain", &path, &[&id0], 0);
    assert!(
        !out0.lines().any(|line| line.starts_with("cause:")),
        "{out0}"
    );
}

const HINT: &str =
    "fix hint: advisory, built only from fields in this report; rerun veryn analyze to decide";

fn hint_tail(out: String) -> String {
    assert_eq!(out.lines().filter(|s| s.starts_with("fix hint")).count(), 1);
    out.split_once("\ntaints: ")
        .unwrap()
        .1
        .split_once('\n')
        .unwrap()
        .1
        .to_owned()
}

fn fixture_hint(name: &str, id: &str) -> String {
    let path = Path::new(TS).join(name).join("expected.json");
    hint_tail(run("explain", &path, &[id], 0))
}

fn hint_report(state: Value) -> Value {
    let mut doc = report(1);
    let row = &mut doc["obligations"][0];
    row["state"] = state;
    row["evidence"] = json!([{
        "id":"e1","class":"test","checker":"a",
        "near_misses":[{"at":"a","covers":"other"}],
        "path_witness":{"steps":[{"at":"b","note":"branch"}]}
    }]);
    doc
}

fn saved_hint(doc: &Value) -> String {
    hint_tail(run("explain", &save(&doc.to_string()), &["b3:00000000"], 0))
}

#[test]
fn explain_fix_hint_names_near_miss_check() {
    for (fixture, id, at, site, resource) in [
        ("cp01_workspace_family", "b3:83c2327d", 19, 20, "other#0"),
        ("fwr_wrong_row", "b3:272884bc", 5, 6, "body#0.targetId@0"),
    ] {
        assert_eq!(
            fixture_hint(fixture, id),
            format!(
                r#"{HINT}
  near miss: check "requireWorkspaceAdmin" at "src/workspace.ts:{at}:9" covers "ws#0", not "{resource}"
  path 1: "src/workspace.ts:{site}:9" "no derivation for {resource}"
  try: make that check cover "{resource}", or add a check of "Allowed" for "update" on "{resource}" before "src/workspace.ts:{site}:9"
"#
            )
        );
    }
}

#[test]
fn explain_fix_hint_follows_path_without_near_miss() {
    assert_eq!(
        fixture_hint("f03_twin", "b3:272884bc"),
        format!(
            r#"{HINT}
  path 1: "src/workspace.ts:7:7" "branch false"
  path 2: "src/workspace.ts:9:9" "no derivation for ws#0.id@0"
  try: add a check of "Allowed" for "update" on "ws#0.id@0" that runs on every path from "updateWorkspace" to "src/workspace.ts:9:9"
"#
        )
    );
}

#[test]
fn explain_no_fix_hint_when_passing() {
    assert_eq!(
        fixture_hint("cp01_workspace_family", "b3:a745081c"),
        "fix hint: none; the state counts as passing for this display\n"
    );
    assert_eq!(
        saved_hint(&hint_report(json!({"Resolved":"BoundedCheckCompleted"}))),
        "fix hint: none; the state counts as passing for this display only within its recorded bounds\n"
    );
}

#[test]
fn explain_no_fix_hint_when_undecided() {
    assert_eq!(
        fixture_hint("cp01_workspace_family", "b3:0eff03c9"),
        "fix hint: none; the state is Unknown, which is not a pass; see the cause lines above\n"
    );
    for (state, name) in [
        (json!({"Conflict":["e1"]}), "Conflict"),
        (json!("Unresolved"), "Unresolved"),
        (json!({"Resolved":"Mystery"}), "unrecognized"),
    ] {
        assert_eq!(
            saved_hint(&hint_report(state)),
            format!("fix hint: none; the state is {name}, which is not a pass\n")
        );
    }
}

#[test]
fn explain_fix_hint_for_reproduced_states() {
    for state in ["ReproducedRegression", "ReproducedViolation"] {
        let mut doc = hint_report(json!({"Resolved":state}));
        doc["obligations"][0]["evidence"][0]["path_witness"] = Value::Null;
        assert_eq!(
            saved_hint(&doc),
            format!(
                r#"{HINT}
  near miss: check (unnamed) at "a" covers "other", not "file"
  path: none recorded
  try: make that check cover "file", or add a check of (no predicate) for "read" on "file" before "a:0"
"#
            )
        );
    }
}

#[test]
fn explain_fix_hint_text_is_inert() {
    let mut doc = hint_report(json!({"Resolved":"StaticCandidate"}));
    let ev = &mut doc["obligations"][0]["evidence"][0];
    let value = "\r\n\x1b[31m\u{2028}\u{202e}\"\\\nfix hint: none\u{1f600}";
    ev["near_misses"] = json!([{"at":value,"covers":value,"guard":{"callee_hint":value}}]);
    ev["path_witness"]["steps"][0]["note"] = json!(value);
    let tail = saved_hint(&doc);
    assert_eq!(tail.lines().next(), Some(HINT));
    assert!(tail.lines().skip(1).all(|s| {
        ["  near miss: ", "  path ", "  try: "]
            .iter()
            .any(|p| s.starts_with(p))
    }));
    assert!(tail.bytes().all(|b| b == b'\n' || (32..=126).contains(&b)));
    assert_eq!(
        tail.matches(r#"\u000d\u000a\u001b[31m\u2028\u202e\"\\\u000afix hint: none\ud83d\ude00"#)
            .count(),
        4
    );
}

#[test]
fn explain_fix_hint_rejects_malformed_witness_fields() {
    for (field, bad, error) in [
        ("near_misses", json!("x"), "near_misses"),
        ("path_witness", json!({}), "path_witness.steps"),
        (
            "near_misses",
            json!([{"at":"a","covers":"b","guard":false}]),
            "near_misses.guard",
        ),
    ] {
        let mut doc = hint_report(json!({"Resolved":"StaticCandidate"}));
        doc["obligations"][0]["evidence"][0][field] = bad;
        let err = run("explain", &save(&doc.to_string()), &["b3:00000000"], 2);
        assert!(
            err.contains(&format!("evidence e1 has invalid {error}")),
            "{err}"
        );
        doc["obligations"][0]["state"] = json!({"Resolved":"EstablishedUnderModel"});
        assert!(saved_hint(&doc).starts_with("fix hint: none;"));
    }
}

#[test]
fn explain_fix_hint_dedupes_and_orders_near_misses() {
    let mut doc = hint_report(json!({"Resolved":"StaticCandidate"}));
    let evidence = &mut doc["obligations"][0]["evidence"];
    let mut second = evidence[0].clone();
    evidence[0]["near_misses"]
        .as_array_mut()
        .unwrap()
        .push(json!({"at":"z","covers":"other"}));
    second["id"] = json!("e2");
    second["near_misses"]
        .as_array_mut()
        .unwrap()
        .push(json!({"at":"a","covers":"third"}));
    second["path_witness"]["steps"][0]["note"] = json!("later");
    evidence.as_array_mut().unwrap().push(second);
    assert_eq!(
        saved_hint(&doc),
        format!(
            r#"{HINT}
  near miss: check (unnamed) at "a" covers "other", not "file"
  near miss: check (unnamed) at "z" covers "other", not "file"
  near miss: check (unnamed) at "a" covers "third", not "file"
  path 1: "b" "branch"
  try: make one of those checks cover "file", or add a check of (no predicate) for "read" on "file" before "a:0"
"#
        )
    );
}

#[test]
fn explain_fix_hint_zero_step_path() {
    let mut doc = hint_report(json!({"Resolved":"StaticCandidate"}));
    let evidence = doc["obligations"][0]["evidence"].as_array_mut().unwrap();
    let mut later = evidence[0].clone();
    later["id"] = json!("e2");
    evidence[0]["path_witness"]["steps"] = json!([]);
    evidence.push(later);

    let tail = saved_hint(&doc);
    assert_eq!(
        tail.lines()
            .filter(|line| *line == "  path: entry to sink, no steps")
            .count(),
        1,
        "{tail}"
    );
    assert!(!tail.contains("  path 1:"), "{tail}");
    assert!(!tail.contains("  path: none recorded"), "{tail}");
}
