use serde_json::{Value, json};
use veryn_render::map::{Color, assessment, dossier, html, operation};

fn good() -> Value {
    let side = json!({"complete":true,"policy_present":true,"obligations":1,"deep_analysis":true,"incomplete":[]});
    let state =
        json!({"state":"EstablishedUnderModel","at":"src/a.ts:1:2","causes":[],"missing":[]});
    let node = json!({"id":"src/a.ts","path":"src/a.ts","change":"modified","same_package":0,"hop":0,"language":"typescript","symbols_state":"read","importers_state":"read",
        "symbols":[{"name":"write","base_line":1,"head_line":1,"change":"modified"}],
        "hunks_state":"complete","hunks":[{"base_start":1,"head_start":1,"base_lines":1,"head_lines":1,
        "lines":["-before","+after","\\ No newline at end of file"]}]});
    json!({"schema":"veryn.dossier/0","safety_rules":"preview-1","base":{"label":"main","commit":"a".repeat(40)},"head":{"label":"working tree","commit":null},
        "graph":{"nodes":[node],"unknown":[],"edges":[],"counts":{"files_changed":1,"files_scanned":1,"files_skipped":0,"imports_unknown":0,
        "callers_hop1":0,"callers_hop2":0,"imports_external":0,"files_imports_not_read":0}},
        "diff":{"schema":"veryn.diff/0","complete":true,"comparable":true,"policy_changed":false,"base":side,"head":side,"attention":0,
          "entries":[{"id":"write","head":state,"base":state,"class":"unchanged","attention":false,"callee_hint":"write"}]},
        "http":{"base":{"schema":"veryn.links/0"},"head":{"schema":"veryn.links/0"}},
        "rpc":{"base":{"schema":"veryn.links-rpc/0"},"head":{"schema":"veryn.links-rpc/0"}},
        "issues":[],"unknown":0,"ambiguous":0,"skipped":0,"already_unmatched":0,"rollout_status":"not_needed","brief":""})
}

fn page(doc: &Value) -> String {
    let bytes = doc.to_string();
    let rendered = dossier(bytes.as_bytes()).unwrap();
    assert_eq!(rendered, html(bytes.as_bytes()).unwrap());
    assert_eq!(rendered, dossier(bytes.as_bytes()).unwrap());
    rendered
}

fn graph() -> Value {
    let mut doc = good();
    let g = &mut doc["graph"];
    g["nodes"].as_array_mut().unwrap().push(json!({"id":"b.ts","path":"b.ts","hop":1,"change":"none","language":"typescript",
        "symbols_state":"read","hunks_state":"complete","symbols":[],"hunks":[],"importers_state":"read"}));
    g["counts"]["callers_hop1"] = json!(1);
    g["edges"] = json!([{"from":"b.ts","to":"src/a.ts","kind":"import","side":"both","line":2}]);
    doc
}

#[path = "dossier/simple.rs"]
mod simple;

#[test]
fn passage_and_future_edges_are_distinct_from_imports() {
    let mut doc = graph();
    for (kind, label) in [
        ("import", "imports"),
        ("passage", "loads on the way"),
        ("future<kind>", "future&lt;kind&gt;"),
    ] {
        doc["graph"]["edges"][0]["kind"] = json!(kind);
        let output = page(&doc);
        assert!(output.contains(&format!("b.ts:2 {label} src/a.ts")));
        assert_eq!(output.contains("b.ts:2 imports src/a.ts"), kind == "import");
        assert!(output.contains("data-peer=\"n0\""));
        assert!(!output.contains("future<kind>"));
    }
    doc["graph"]["edges"][0]["kind"] = json!("import");
    doc["graph"]["edges"][0]["side"] = json!("base");
    let output = page(&doc);
    assert!(output.contains("imported it before"));
    assert!(output.contains("data-side=\"Before\""));
    assert!(output.contains("stroke-dasharray"));
}

#[test]
fn unread_importers_and_unknown_paths_are_never_edges() {
    let mut doc = good();
    let g = &mut doc["graph"];
    g["nodes"][0]["importers_state"] = json!("not_determined");
    g["counts"]["files_imports_not_read"] = json!(1);
    g["counts"]["files_skipped"] = json!(3);
    g["unknown"] = json!([{"reason":"not_read","path":"pkg.go","side":"head","line":null}]);
    g["counts"]["imports_unknown"] = json!(1);
    g["nodes"][0]["importers_state"] = json!("partial");
    g["nodes"][0]["same_package"] = json!(2);
    assert!(page(&doc).contains("importers partially determined"));
    assert!(page(&doc).contains("2 more files in this package can use it without an import"));
    for value in [Some("not_determined"), None, Some("future")] {
        let n = &mut doc["graph"]["nodes"][0];
        if let Some(v) = value {
            n["importers_state"] = json!(v);
        } else {
            n.as_object_mut().unwrap().remove("importers_state");
        }
        let output = page(&doc);
        assert!(output.contains("importers not determined"));
        assert!(!output.to_lowercase().contains("no importers"));
        assert!(!output.contains("data-peer=\"n"));
        assert!(output.contains("not_read"));
        let receipt = assessment(&doc);
        let radius = &receipt.pills[0].word;
        assert!(!radius.contains("0 importers"));
        for count in [
            "1 unknown import",
            "3 skipped",
            "imports not read in 1 file",
        ] {
            assert!(radius.contains(count), "{radius}");
        }
        assert!(receipt.pills[3].word.contains("imports not read in 1 file"));
    }
}

#[test]
fn operation_pairs_preserve_losses_and_never_inherit_a_base_proof() {
    let state = |s: &str| match s {
        "(operation absent)" => None,
        "(state null or missing)" => Some(json!({"state":null})),
        _ => Some(json!({"state":s})),
    };
    let mut failures = vec![];
    let rows = include_str!("operations.tsv").lines().skip(1);
    assert_eq!(rows.clone().count(), 63);
    for row in rows {
        let fields: Vec<_> = row.split('\t').collect();
        let p = operation(
            state(fields[0]).as_ref(),
            state(fields[1]).as_ref(),
            Some("preview-1"),
        );
        if p.color.as_str() != fields[2] || p.word != fields[3] {
            failures.push(format!("{row} got {p:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn no_report_is_different_from_no_operation() {
    for (name, solo, added) in [
        ("StaticCandidate", "Finding", "New finding"),
        ("Unknown", "Unknown", "Newly unknown"),
    ] {
        let record = json!({"state":name});
        assert_eq!(
            operation(Some(&Value::Null), Some(&record), None).word,
            solo
        );
        assert_eq!(operation(None, Some(&record), None).word, added);
        assert_eq!(
            operation(Some(&record), Some(&Value::Null), None).word,
            "Not checked"
        );
        assert_eq!(operation(Some(&record), None, None).word, "Removed");
    }
}

fn repeat_operations(doc: &mut Value, n: usize) {
    let mut row = doc["diff"]["entries"][0].clone();
    doc["diff"]["entries"] = Value::Array(
        (0..n)
            .map(|i| {
                row["id"] = json!(format!("write-{i}"));
                row.clone()
            })
            .collect(),
    );
    for side in ["base", "head"] {
        doc["diff"][side]["obligations"] = json!(n);
    }
}

fn mutation(case: &str) -> Value {
    let mut d = good();
    match case {
        "the good document" => (),
        "safety_rules null" => d["safety_rules"] = Value::Null,
        "safety_rules missing" => {
            d.as_object_mut().unwrap().remove("safety_rules");
        }
        "safety_rules preview-2" => d["safety_rules"] = json!("preview-2"),
        "safety_rules is the boolean true" => d["safety_rules"] = json!(true),
        "schema of the dossier unknown" => d["schema"] = json!("future"),
        "diff null" => d["diff"] = Value::Null,
        "diff missing" => {
            d.as_object_mut().unwrap().remove("diff");
        }
        "schema of diff unknown" => d["diff"]["schema"] = json!("future"),
        "comparable false" => d["diff"]["comparable"] = json!(false),
        "complete false" => d["diff"]["complete"] = json!(false),
        "policy_changed true" => d["diff"]["policy_changed"] = json!(true),
        "comparable missing" | "complete missing" | "policy_changed missing" => {
            d["diff"]
                .as_object_mut()
                .unwrap()
                .remove(case.split_once(' ').unwrap().0);
        }
        "no policy in head" => d["diff"]["head"]["policy_present"] = json!(false),
        "no policy in base" => d["diff"]["base"]["policy_present"] = json!(false),
        "one changed file skipped" => d["graph"]["counts"]["files_skipped"] = json!(1),
        "one changed file of an unsupported language" => {
            d["graph"]["nodes"][0]["language"] = Value::Null
        }
        "one changed file read in part" => {
            d["graph"]["nodes"][0]["symbols_state"] = json!("partial")
        }
        "no operation at all" => repeat_operations(&mut d, 0),
        "one changed file without an operation" => {
            let mut n = d["graph"]["nodes"][0].clone();
            n["path"] = json!("second.ts");
            n["id"] = json!("second.ts");
            d["graph"]["nodes"].as_array_mut().unwrap().push(n);
            d["graph"]["counts"]["files_changed"] = json!(2);
        }
        "one Unknown among 20 Established in a changed file" => {
            repeat_operations(&mut d, 21);
            for side in ["base", "head"] {
                d["diff"]["entries"][20][side]["state"] = json!("Unknown");
            }
        }
        "one operation with a state of an unknown name" => {
            for side in ["base", "head"] {
                d["diff"]["entries"][0][side]["state"] = json!("SomeNewState");
            }
        }
        "one operation amber by operations.tsv" => {
            for side in ["base", "head"] {
                d["diff"]["entries"][0][side]["state"] = json!("StaticCandidate");
            }
        }
        "one operation red by operations.tsv"
        | "one operation red AND complete false"
        | "diff entry lost that fits no card" => {
            let row = &mut d["diff"]["entries"][0];
            row["head"]["state"] = json!("StaticCandidate");
            row["class"] = json!("lost");
            row["attention"] = json!(true);
            if case.starts_with("diff entry") {
                row["head"]["at"] = json!("elsewhere.ts:4:1");
            }
            d["diff"]["attention"] = json!(1);
            d["brief"] = json!("Review the recorded loss.");
            if case.ends_with("false") {
                d["diff"]["complete"] = json!(false);
            }
        }
        "no change between the sides" => {
            d["graph"]["nodes"] = json!([]);
            d["graph"]["counts"]["files_changed"] = json!(0);
        }
        _ => panic!("unhandled table case {case}"),
    }
    d
}

#[test]
fn auth_requires_evidence_complete_comparison_and_exact_safety_marker() {
    let mut failures = vec![];
    let rows = include_str!("pill.tsv").lines().skip(1);
    assert_eq!(rows.clone().count(), 29);
    for row in rows {
        let f: Vec<_> = row.split('\t').collect();
        let doc = mutation(f[0]);
        let p = &assessment(&doc).pills[1];
        let words = format!("{} {}", p.word, p.reason).to_lowercase();
        let matches = match f[2] {
            "word of that operation" => p.word == if f[1] == "red" { "Lost" } else { "Finding" },
            "word of that operation, and incomplete" => {
                p.word == "Lost" && words.contains("incomplete")
            }
            "listed below the picture" => page(&doc).contains("Unplaced · Lost"),
            expected => words.contains(&expected.to_lowercase()),
        };
        if p.color.as_str() != f[1] || !matches {
            failures.push(format!("{row} got {p:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn matched_links_and_gap_free_rollouts_are_neutral() {
    let mut d = good();
    assert_eq!(assessment(&d).pills[2].color, Color::Neutral);
    assert!(assessment(&d).rollout.is_none());
    for key in ["unknown", "ambiguous", "already_unmatched", "skipped"] {
        d[key] = json!(1);
        assert_eq!(assessment(&d).pills[2].color, Color::Gray);
        d[key] = json!(0);
    }
    for kind in ["rpc", "http", "topic"] {
        d["issues"] = json!([{"kind":kind,"at":"src/a.ts:2:1"}]);
        assert_eq!(assessment(&d).pills[2].color, Color::Red);
    }
    d["issues"] = json!([]);
    d["rollout_status"] = json!("not_checked");
    assert_eq!(assessment(&d).rollout.unwrap().color, Color::Gray);
    d["rollout_status"] = json!("checked");
    d["rollout"] = json!({"schema":"veryn.rollout/0"});
    assert_eq!(assessment(&d).rollout.unwrap().color, Color::Neutral);
    d["issues"] = json!([{"kind":"rollout"}]);
    assert_eq!(assessment(&d).rollout.unwrap().color, Color::Amber);
}

#[test]
fn importer_counts_preserve_all_gaps_and_same_package_evidence() {
    let rows = include_str!("importers.tsv").lines().skip(1);
    assert_eq!(rows.clone().count(), 80);
    let mut failures = vec![];
    for row in rows {
        let f: Vec<_> = row.split('\t').collect();
        let mut doc = good();
        let g = &mut doc["graph"];
        if f[0] == "(missing)" {
            g["nodes"][0]
                .as_object_mut()
                .unwrap()
                .remove("importers_state");
        } else {
            g["nodes"][0]["importers_state"] = json!(f[0]);
        }
        for (i, k) in [
            "callers_hop1",
            "imports_unknown",
            "files_skipped",
            "files_imports_not_read",
        ]
        .iter()
        .enumerate()
        {
            g["counts"][*k] = json!(f[i + 1].parse::<u64>().unwrap());
        }
        if f[1] == "2" {
            for path in ["b.ts", "c.ts"] {
                g["nodes"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"id":path,"path":path,"change":"none","hop":1}));
                g["edges"].as_array_mut().unwrap().push(
                    json!({"from":path,"to":"src/a.ts","kind":"import","line":2,"side":"head"}),
                );
            }
        }
        for package in [Some(json!(0)), Some(json!(3)), None, Some(json!("bad"))] {
            let mut expected = f[5].to_owned();
            if package == Some(json!(3)) {
                expected.push_str("; 3 more files in this package can use it without an import");
            }
            if package.as_ref().and_then(Value::as_u64).is_none() {
                expected = expected.replace("No importers found", "Importers not determined");
            }
            let node = &mut doc["graph"]["nodes"][0];
            if let Some(v) = package.clone() {
                node["same_package"] = v;
            } else {
                node.as_object_mut().unwrap().remove("same_package");
            }
            let rendered = dossier(doc.to_string().as_bytes()).unwrap();
            if !rendered.contains(&format!(">{expected}<")) {
                failures.push(format!("{row} package={package:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    let mut one = graph();
    let edge = one["graph"]["edges"][0].clone();
    one["graph"]["edges"].as_array_mut().unwrap().push(edge);
    assert!(page(&one).contains(">1 file imports it<"));
}

#[test]
fn proof_needs_readable_evidence_and_a_complete_head() {
    let d = good();
    let rendered = page(&d);
    assert!(rendered.contains(
        r#"<div data-tone="green"><dt>Auth Policy · Experimental</dt><dd>Established</dd>"#
    ));
    for pointer in [
        "/diff/head",
        "/diff/head/complete",
        "/diff/head/deep_analysis",
        "/diff/entries/0/head/state",
        "/diff/entries/0/id",
        "/diff/entries/0/head/at",
        "/diff/entries/0/attention",
        "/diff/head/obligations",
        "/graph/nodes/0/importers_state",
        "/graph/nodes/0/symbols",
        "/graph/nodes/0/hunks",
        "/graph/nodes/0/same_package",
        "/graph/counts/files_imports_not_read",
        "/graph/unknown",
        "/issues",
    ] {
        let mut doc = d.clone();
        *doc.pointer_mut(pointer).unwrap() = Value::Null;
        assert_ne!(assessment(&doc).pills[1].color, Color::Green, "{pointer}");
        assert!(
            !page(&doc).contains(r#"data-tone="green"><dt>Auth Policy"#),
            "{pointer}"
        );
    }
}

#[test]
fn only_analyzed_source_is_shown() {
    for (path, language, status) in [
        (".env.local", "typescript", "complete"),
        ("dir/.ENV", "javascript", "complete"),
        ("t.d.ts", "typescript", "complete"),
        ("file.d.mts", "typescript", "complete"),
        ("src/a.ts", "future", "complete"),
        ("a.ts", "typescript", "not_shown"),
        ("a.ts", "typescript", "binary"),
        ("a.ts", "typescript", "future"),
    ] {
        let mut doc = good();
        let n = &mut doc["graph"]["nodes"][0];
        n["path"] = json!(path);
        n["language"] = json!(language);
        n["hunks_state"] = json!(status);
        n["symbols"][0]["name"] = json!("private_symbol");
        n["hunks"][0]["lines"] = json!(["+private_excerpt"]);
        let output = page(&doc);
        assert!(
            !output.contains("private_excerpt") && !output.contains("private_symbol"),
            "{path} {status}"
        );
        assert_ne!(assessment(&doc).pills[1].color, Color::Green);
    }
}

#[test]
fn escaped_deterministic_offline_dossier_and_source_pins() {
    let mut doc = mutation("one operation red by operations.tsv");
    let hostile = format!(
        "{}\n\u{202e}</script>\"><img onerror=probe>&",
        "q".repeat(16000)
    );
    doc["graph"]["nodes"][0]["path"] = json!(format!("{hostile}.ts"));
    doc["graph"]["nodes"][0]["symbols"][0]["name"] = json!(hostile);
    doc["graph"]["nodes"][0]["hunks"][0]["lines"] =
        json!([format!("+{hostile}"), "\\ No newline at end of file"]);
    doc["diff"]["entries"][0]["head"]["causes"] = json!([hostile]);
    doc["issues"] = json!([{"kind":"lost","at":"src/a.ts:1:2"}]);
    doc["brief"] = json!(format!("Review only. Data {hostile}</textarea>"));
    let output = page(&doc);
    for value in [
        "default-src 'none'",
        "connect-src 'none'",
        "script-src 'sha256-",
        "style-src 'sha256-",
        "&lt;/textarea&gt;",
        r#"<span class="context">\ No newline at end of file</span>"#,
        "Before · ",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "Copy Fix Prompt",
    ] {
        assert!(output.contains(value), "{value}");
    }
    assert!(
        output
            .matches("&lt;/script&gt;&quot;&gt;&lt;img onerror=probe&gt;&amp;")
            .count()
            >= 5
    );
    assert_eq!(output.matches("</script>").count(), 1);
    assert!(!output.contains("<img") && !output.contains('\u{202e}'));
    assert!(!output.contains("http://") && !output.contains("https://"));
    let prompt = output
        .split_once("<textarea")
        .unwrap()
        .1
        .split_once("</textarea>")
        .unwrap()
        .0;
    assert!(!prompt.contains(['\n', '\r']));
}

#[test]
fn rejects_duplicate_or_unlinked_graph_nodes_and_bad_schema() {
    for pointer in [
        "/schema",
        "/graph/nodes/0/id",
        "/graph/nodes/0/hop",
        "/graph/edges/0/to",
        "/graph/edges/0/side",
    ] {
        let mut doc = graph();
        *doc.pointer_mut(pointer).unwrap() = json!(if pointer.ends_with("/id") {
            "b.ts"
        } else {
            "invalid"
        });
        assert!(dossier(doc.to_string().as_bytes()).is_err(), "{pointer}");
    }
    assert!(dossier(b"{}").is_err());
    assert!(html(br#"{"schema":"veryn.dossier/999"}"#).is_err());
}

#[test]
fn unknown_among_twenty_proofs_keeps_the_file_and_overflow_gray() {
    let d = mutation("one Unknown among 20 Established in a changed file");
    let output = page(&d);
    assert!(output.contains(r#"data-open="n0" data-tone="gray""#));
    assert!(output.contains(r#"<details class="more" data-tone="gray"><summary>+15 impacts"#));
    assert!(!output.contains(r#"data-tone="green" data-absent"#));
}

#[test]
fn more_shows_worst_evidence_and_keeps_all_cards_reachable() {
    let mut doc = good();
    let g = &mut doc["graph"];
    for i in 0..9 {
        let path = format!("caller{i}.ts");
        g["nodes"].as_array_mut().unwrap().push(json!({"id":path,"path":path,"change":"none","hop":1,
            "symbols_state":"read","hunks_state":"complete","importers_state":"read","language":"typescript","same_package":0,"symbols":[],"hunks":[]}));
        g["edges"]
            .as_array_mut()
            .unwrap()
            .push(json!({"from":path,"to":"src/a.ts","kind":"import","line":1,"side":"both"}));
        let mut file = g["nodes"][0].clone();
        file["id"] = json!(format!("change{i}.ts"));
        file["path"] = file["id"].clone();
        g["nodes"].as_array_mut().unwrap().push(file);
    }
    doc["diff"] = Value::Null;
    doc["rollout_status"] = json!("checked");
    doc["rollout"] = json!({"schema":"veryn.rollout/0"});
    doc["issues"]=Value::Array((0..29).map(|i|json!({"kind":match i {0..=19=>"unknown",20=>"rollout",_=>"http"},"at":"src/a.ts:1:2"})).collect());
    let output = page(&doc);
    assert_eq!(output.matches(r#"class="node""#).count(), 18);
    assert_eq!(output.matches(r#"class="compact-node""#).count(), 30);
    for fragment in [
        r#"data-tone="red"><summary>+23 impacts · 2 findings · 1 attention · 20 Unknown"#,
        r#"data-tone="blue"><summary>+4 changed files"#,
        r#"data-tone="neutral"><summary>+3 untouched importers"#,
    ] {
        assert!(output.contains(fragment), "{fragment}");
    }
    assert_eq!(output.matches("<template id=").count(), 48);
    assert_eq!(
        output
            .matches("data-peer=\"n0\" data-side=\"Both\">caller")
            .count(),
        9
    );
}

#[test]
fn risk_and_fan_in_rank_connected_changes_above_unrelated_files() {
    let mut doc = graph();
    let g = &mut doc["graph"];
    for (id, hop) in [
        ("first.ts", 0),
        ("busy.ts", 0),
        ("direct.ts", 1),
        ("far.ts", 2),
    ] {
        let mut node = g["nodes"][0].clone();
        node["id"] = json!(id);
        node["path"] = json!(id);
        node["hop"] = json!(hop);
        if hop > 0 {
            node["change"] = json!("none");
        }
        g["nodes"].as_array_mut().unwrap().push(node);
    }
    for (from, to) in [
        ("b.ts", "busy.ts"),
        ("direct.ts", "busy.ts"),
        ("far.ts", "direct.ts"),
    ] {
        g["edges"]
            .as_array_mut()
            .unwrap()
            .push(json!({"from":from,"to":to,"kind":"import","line":1,"side":"both"}));
    }
    doc["diff"] = Value::Null;
    let order = |d: &Value| {
        let output = page(d);
        assert!(output.contains("Unknowns · 0 unresolved entries"));
        assert!(output.contains(">imports</text>"));
        assert_eq!(output.matches("class=\"lane-body cluster\"").count(), 2);
        output
            .split("class=\"node\" data-open=\"n")
            .skip(1)
            .map(|s| s.split('"').next().unwrap().parse::<usize>().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&doc), [4, 1, 5, 3, 0, 2]);
    doc["issues"] = json!([{"kind":"http","at":"first.ts:1:2"}]);
    assert_eq!(order(&doc)[0], 2);
}

#[test]
fn equally_ranked_importers_do_not_cross_when_an_uncrossed_order_exists() {
    let mut doc = graph();
    let g = &mut doc["graph"];
    let mut other = g["nodes"][0].clone();
    other["id"] = json!("second.ts");
    other["path"] = json!("second.ts");
    g["nodes"].as_array_mut().unwrap().push(other);
    let mut caller = g["nodes"][1].clone();
    caller["id"] = json!("c.ts");
    caller["path"] = json!("c.ts");
    g["nodes"].as_array_mut().unwrap().push(caller);
    g["edges"] = json!([
        {"from":"b.ts","to":"second.ts","side":"head","kind":"import","line":1},
        {"from":"c.ts","to":"src/a.ts","side":"head","kind":"import","line":1},
        {"from":"second.ts","to":"src/a.ts","side":"head","kind":"import","line":2}
    ]);
    doc["diff"] = Value::Null;
    let output = page(&doc);
    assert!(
        output.find(r#"class="node" data-open="n3""#).unwrap()
            < output.find(r#"class="node" data-open="n1""#).unwrap()
    );
}

#[test]
fn known_importers_outrank_missing_import_coverage() {
    let mut doc = graph();
    doc["diff"] = Value::Null;
    doc["graph"]["nodes"].as_array_mut().unwrap().insert(0,json!({
        "id":".env","path":".env","hop":0,"change":"modified",
        "language":null,"importers_state":"not_determined","symbols_state":"not_supported","hunks_state":"not_shown"
    }));
    let output = page(&doc);
    let first = output.split("class=\"lane-body cluster\"").nth(1).unwrap();
    assert!(first.contains(">src/a.ts</code>") && !first.contains(">.env</code>"));
}

#[test]
fn deleted_dependency_requires_an_unchanged_importer_and_matching_unresolved_line() {
    let mut doc = graph();
    doc["diff"] = Value::Null;
    doc["graph"]["nodes"][0]["change"] = json!("deleted");
    doc["graph"]["edges"][0]["side"] = json!("base");
    doc["graph"]["unknown"] =
        json!([{"path":"b.ts","side":"head","line":2,"reason":"unresolved_import"}]);
    let output = page(&doc);
    assert!(output.contains(r#"class="node" data-open="n1" data-tone="amber""#));
    assert!(output.contains("imports a deleted file"));
    for (pointer, value) in [
        ("/graph/edges/0/side", json!("both")),
        ("/graph/edges/0/kind", json!("passage")),
        ("/graph/nodes/0/change", json!("renamed")),
        ("/graph/nodes/1/change", json!("modified")),
        ("/graph/unknown/0/line", json!(3)),
        ("/graph/unknown/0/side", json!("base")),
        ("/graph/unknown/0/reason", json!("dynamic_import")),
    ] {
        let mut other = doc.clone();
        *other.pointer_mut(pointer).unwrap() = value;
        assert!(
            !page(&other).contains("imports a deleted file"),
            "{pointer}"
        );
    }
}

#[test]
fn importer_lane_and_experimental_overlays_are_explicit() {
    let output = page(&graph());
    assert!(output.contains("<h2>Importers</h2>"));
    assert!(!output.to_lowercase().contains("callers"));
    for check in ["Auth Policy", "Boundary Links"] {
        assert!(output.contains(&format!("<dt>{check} · Experimental</dt>")));
    }
    let mut doc = good();
    doc["rollout_status"] = json!("not_checked");
    assert!(page(&doc).contains("<dt>Rollout Skew · Experimental</dt>"));
}

#[test]
fn incomplete_brief_without_issues_is_for_review_only() {
    let mut d = graph();
    d["brief"] = json!("Do not edit automatically.");
    for issues in [json!([]), Value::Null, json!([{}])] {
        d["issues"] = issues;
        let output = page(&d);
        assert!(output.contains(">Copy review notes</button>"));
        assert!(!output.contains("Copy Fix Prompt"));
    }
    d["issues"] = json!([{"kind":"http","at":"b.ts:2:1"}]);
    d["brief"] = json!("Review only.");
    assert!(page(&d).contains(">Copy Fix Prompt</button>"));
}

#[test]
fn unknowns_panel_reconciles_graph_and_both_versions_of_boundary_evidence() {
    let mut doc = graph();
    doc["graph"]["unknown"] =
        json!([{"path":"b.ts","line":2,"side":"head","reason":"unresolved_import"}]);
    doc["graph"]["counts"]["imports_unknown"] = json!(1);
    for side in ["base", "head"] {
        doc["http"][side]["route"] = json!([{"status":"unknown","cause":"UnresolvedMount<test>","at":"b.ts:7:2"},{"status":"static"}]);
    }
    doc["unknown"] = json!(3);
    let output = page(&doc);
    assert!(output.contains("Unknowns · 3 unresolved entries"));
    assert_eq!(output.matches("UnresolvedMount&lt;test&gt;").count(), 2);
    for side in ["Before", "After"] {
        assert!(output.contains(&format!("{side} · HTTP route")));
    }
    doc["unknown"] = json!(5);
    let more = page(&doc);
    assert!(more.contains("Unknowns · 5 unresolved entries"));
    assert!(more.contains("2 additional unknowns without itemized evidence"));
    doc["unknown"] = json!(1);
    let short = page(&doc);
    assert!(short.contains("Unknowns · 3 unresolved entries"));
    assert!(short.contains("Counts disagree"));
}

#[test]
fn same_lane_arrows_point_to_the_imported_file_and_only_passages_have_dots() {
    let mut doc = graph();
    let n = &mut doc["graph"]["nodes"][1];
    n["hop"] = json!(0);
    n["change"] = json!("modified");
    let output = page(&doc);
    let wires = output
        .split_once("<svg class=\"wires\"")
        .unwrap()
        .1
        .split_once("</svg>")
        .unwrap()
        .0;
    assert!(wires.contains("class=\"arrow\""));
    assert!(wires.contains(">imports</text>"));
    assert!(!wires.contains("<circle"));
    doc["graph"]["edges"][0]["kind"] = json!("passage");
    let output = page(&doc);
    let wires = output
        .split_once("<svg class=\"wires\"")
        .unwrap()
        .1
        .split_once("</svg>")
        .unwrap()
        .0;
    assert!(wires.contains("<circle"));
    assert!(!wires.contains("class=\"arrow\""));
}

#[test]
fn untouched_importers_break_ties_between_changed_modules() {
    let mut doc = graph();
    doc["diff"] = Value::Null;
    let g = &mut doc["graph"];
    let mut new = g["nodes"][0].clone();
    new["id"] = json!("audit.ts");
    new["path"] = json!("audit.ts");
    new["change"] = json!("added");
    g["nodes"].as_array_mut().unwrap().insert(0, new);
    g["edges"]
        .as_array_mut()
        .unwrap()
        .push(json!({"from":"src/a.ts","to":"audit.ts","kind":"import","side":"head","line":1}));
    let output = page(&doc);
    assert!(
        output.find(r#"class="node" data-open="n1""#).unwrap()
            < output.find(r#"class="node" data-open="n0""#).unwrap()
    );
}
