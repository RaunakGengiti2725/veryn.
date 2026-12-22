use serde_json::json;
use veryn_render::map::html;

const FAMILY: &[u8] = include_bytes!("../../../fixtures/ts/cp01_workspace_family/expected.json");
const JOIN: &[u8] = include_bytes!("../../../fixtures/ts/f03_alt_branch_join/expected.json");

#[test]
fn report_paths_keep_evidence_and_distinct_results() {
    let page = html(FAMILY).unwrap();
    assert_eq!(page, html(FAMILY).unwrap());
    assert_eq!(page.matches("<details class=\"route\"").count(), 3);
    for text in [
        "renameJoin",
        "requireServiceWrite",
        "requireWorkspaceAdmin",
        "src/workspace.ts:12:9",
        "DynamicCall",
        "no derivation for other#0",
        "Established",
        "Finding",
        "Unknown",
        "Code path",
        "type=\"search\"",
        "default-src 'none'",
    ] {
        assert!(page.contains(text), "missing {text}");
    }
    assert!(!page.contains("https://"));
    let second = html(JOIN).unwrap();
    assert!(second.contains("data-state=\"established\""));
    assert!(!second.contains("renameDynamic"));
}

#[test]
fn same_symbol_keeps_distinct_routes_and_mixed_states() {
    let mut report: serde_json::Value = serde_json::from_slice(FAMILY).unwrap();
    for (i, item) in report["obligations"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        item["slice_root"] = json!({"qualified_symbol":"router::<anon>","repo_path":"src/routes.ts","disambiguator":i%2});
    }
    let page = html(&serde_json::to_vec(&report).unwrap()).unwrap();
    assert_eq!(page.matches("<details class=\"route\"").count(), 2);
    assert_eq!(page.matches("<span class=\"flow\"").count(), 3);
    assert!(page.contains("router::&lt;anon&gt; #1"));
}

#[test]
fn inventory_and_unmatched_are_never_proofs() {
    let project = json!({"schema":"veryn.analysis/1","analysis":null,"policy_status":"no policy",
        "syntax_sinks":[{"at":"a:2","callee":"save","language":"go"}],
        "shared":{"x":{"grammar":"tsx","report":null,"failure":"Compile","unmatched":[
            {"at":"x:1","callee":"send","language":"tsx","causes":["OpaqueCall"]}]}}});
    let page = html(project.to_string().as_bytes()).unwrap();
    for text in [
        "UnsupportedLanguage",
        "OpaqueCall",
        "UnsupportedResolution",
        "No deep analysis ran",
        "Coverage: partial",
    ] {
        assert!(page.contains(text), "{text}");
    }
    assert!(!page.contains("data-state=\"established\""));
    let empty = json!({"schema":"veryn.analysis/1","analysis":null,"syntax_sinks":[],"policy_status":"no policy"});
    assert!(
        html(empty.to_string().as_bytes())
            .unwrap()
            .contains("policy.toml")
    );
}

#[test]
fn labels_cannot_escape_and_invalid_states_fail_closed() {
    let item = json!({"id":"q","slice_root":{"qualified_symbol":"<script>alert(1)</script>\u{202e}","repo_path":"a\" onfocus=\"x"},
        "site":{"at":"<img src=x>","callee_hint":"</summary>"},"state":{"Resolved":"EstablishedUnderModel","Unknown":[]},
        "evidence":[{"path_witness":{"steps":[{"at":"<b>","note":"</style>"}]}}]});
    let report = |rows: serde_json::Value| {
        html(
            json!({"schema":"veryn.analysis/0","obligations":rows})
                .to_string()
                .as_bytes(),
        )
    };
    let page = report(json!([item])).unwrap();
    assert_eq!(page.matches("<script>").count(), 1);
    assert!(!page.contains("<img"));
    assert!(!page.contains('\u{202e}'));
    assert!(page.contains("&lt;/style&gt;"));
    assert!(!page.contains("data-state=\"established\""));
    assert!(report(json!([item, item])).is_err());
    assert!(html(b"{}").is_err());
}

#[test]
fn missing_branch_changes_the_result_for_the_same_operation() {
    let twin = include_bytes!("../../../fixtures/ts/f03_twin/expected.json");
    let good = html(JOIN).unwrap();
    let bad = html(twin).unwrap();
    for page in [&good, &bad] {
        assert!(page.contains("updateWorkspace"));
        assert!(page.contains("src/workspace.ts:9:9"));
    }
    assert!(good.contains("data-state=\"established\""));
    assert!(bad.contains("data-state=\"finding\""));
    assert!(!bad.contains("data-state=\"established\""));
}

#[test]
#[ignore = "manual browser check with a saved report and a fresh output path"]
fn browser_preview() {
    use std::{env, fs, io::Write};
    let bytes = fs::read(env::var_os("VERYN_MAP_INPUT").unwrap()).unwrap();
    let page = if let Some(base) = env::var_os("VERYN_MAP_BEFORE") {
        let diff = env::var_os("VERYN_MAP_DIFF").map(|path| fs::read(path).unwrap());
        veryn_render::map::comparison(&bytes, &fs::read(base).unwrap(), diff.as_deref()).unwrap()
    } else {
        html(&bytes).unwrap()
    };
    fs::File::create_new(env::var_os("VERYN_MAP_OUTPUT").unwrap())
        .unwrap()
        .write_all(page.as_bytes())
        .unwrap();
}

const INCOMPLETE: &str = "This scan is incomplete.";
const INDETERMINATE: &str = "This report does not say whether the whole project was analyzed.";

fn project() -> serde_json::Value {
    json!({
        "schema":"veryn.analysis/1", "inputs":{"policy_present":true}, "policy_status":"loaded",
        "syntax_guards":[], "syntax_sinks":[], "analysis":serde_json::from_slice::<serde_json::Value>(JOIN).unwrap(),
        "coverage":{"matching_available":true,"enumeration_complete":true,"lower_bound":false,
          "unanalyzed_sink_sites":0,"dynamic_calls":0,"unmatched_calls":0,"files":[]}
    })
}

fn assert_warning(page: &str, message: &str) {
    assert_eq!(page.matches(message).count(), 1);
    assert!(page.find(message).unwrap() < page.find(r#"<div class="diagram">"#).unwrap());
}

#[test]
fn partial_project_warns_even_with_only_established_operations() {
    let mut doc = project();
    doc["coverage"]["enumeration_complete"] = json!(false);
    let page = html(doc.to_string().as_bytes()).unwrap();
    assert_warning(&page, INCOMPLETE);
    assert!(!page.contains("A green row"));
    assert!(page.contains("An established row speaks only for its own operation."));
    assert!(page.contains("Coverage: partial"));
    assert!(page.contains("Syntax-only sinks: 0"));
    assert!(page.contains("<strong>Established</strong>"));
    assert!(page.contains("Established <b>1</b>"));
    assert!(!page.contains("Proved"));
}

#[test]
fn complete_project_has_counts_without_a_warning() {
    let page = html(project().to_string().as_bytes()).unwrap();
    assert!(page.contains("Coverage: complete"));
    assert!(!page.contains(INCOMPLETE));
    assert!(!page.contains(INDETERMINATE));
}

#[test]
fn deep_report_without_gaps_cannot_assert_project_coverage() {
    let page = html(JOIN).unwrap();
    assert_warning(&page, INDETERMINATE);
    assert!(page.contains("veryn analyze --coverage --format json"));
    assert!(!page.contains("Coverage: complete"));
}

#[test]
fn every_kind_of_deep_coverage_gap_warns() {
    for field in [
        "/coverage/skipped_files",
        "/coverage/unmodeled_sinks",
        "/coverage/unknown_functions",
        "/unknowns",
        "/functions/0/coverage",
    ] {
        let mut doc: serde_json::Value = serde_json::from_slice(JOIN).unwrap();
        *doc.pointer_mut(field).unwrap() = if field.ends_with("/coverage") {
            json!("Partial")
        } else {
            json!(["gap"])
        };
        let page = html(doc.to_string().as_bytes()).unwrap();
        assert_warning(&page, INCOMPLETE);
        assert!(!page.contains(INDETERMINATE));
    }
}

#[test]
fn findings_and_unknowns_come_first_with_visible_explanations() {
    let page = html(FAMILY).unwrap();
    assert!(page.find("renameWrongResource").unwrap() < page.find("renameDynamic").unwrap());
    assert!(page.find("renameDynamic").unwrap() < page.find("renameJoin").unwrap());
    assert!(page.contains("Sensitive operations"));
    assert!(page.contains("Path without the check"));
    assert!(page.contains("without the required check."));
    assert!(page.contains("docs/limits.md"));
    assert!(page.contains(r#"title="Unknown: DynamicCall""#));
    assert!(page.find("Model details").unwrap() < page.find("no derivation for other#0").unwrap());
}

#[test]
fn table_and_row_selector_are_distinct_from_the_action() {
    let page = html(JOIN).unwrap();
    assert!(page.contains("<b>workspaces</b><small>Row chosen by id</small>"));
    assert!(page.contains(r#"<span class="action">update</span>"#));
    assert!(!page.contains("<b>workspaces.id</b>"));
}

#[test]
fn unmatched_policy_entries_prevent_complete_project_coverage() {
    let mut doc = project();
    doc["coverage"]["unmatched_policy_entries"] = json!([]);
    let page = html(doc.to_string().as_bytes()).unwrap();
    assert!(page.contains("Coverage: complete"));
    for gap in [json!([{"kind":"sink"}]), json!(null)] {
        doc["coverage"]["unmatched_policy_entries"] = gap;
        let page = html(doc.to_string().as_bytes()).unwrap();
        assert_warning(&page, INCOMPLETE);
        assert!(page.contains("Coverage: partial"));
        assert!(!page.contains("Coverage: complete"));
    }
}

#[test]
fn advisory_and_uncertain_operations_never_get_green_rows() {
    let mut report: serde_json::Value = serde_json::from_slice(JOIN).unwrap();
    let op = &mut report["obligations"][0];
    op["evidence"][0]["class"] = json!("ConventionDeviation");
    let page = html(report.to_string().as_bytes()).unwrap();
    assert!(page.contains("Convention advisory"));
    assert!(!page.contains(r#"data-state="established""#));

    report["obligations"][0]["state"] = json!({"Unknown":["UnmodeledCall"]});
    let page = html(report.to_string().as_bytes()).unwrap();
    assert!(page.contains("<strong>Unknown</strong><small>UnmodeledCall"));
    assert!(!page.contains(r#"data-state="established""#));
}

#[test]
fn dossier_compares_independent_reports_in_one_offline_document() {
    let before = include_bytes!("../../../fixtures/ts/f03_twin/expected.json");
    let build = || veryn_render::map::comparison(JOIN, before, None).unwrap();
    let page = build();
    assert_eq!(page, build());
    assert!(page.starts_with("<!doctype html>"));
    assert!(page.ends_with("</body></html>\n"));
    for tag in [
        "<html ",
        "<head>",
        "<body>",
        "<style>",
        "<script>",
        "</script>",
        "</html>",
    ] {
        assert_eq!(page.matches(tag).count(), 1, "{tag}");
    }
    for directive in [
        "default-src 'none'",
        "script-src 'sha256-",
        "style-src 'sha256-",
        "connect-src 'none'",
        "base-uri 'none'",
        "form-action 'none'",
    ] {
        assert!(page.contains(directive), "{directive}");
    }
    for text in ["unsafe-inline", "unsafe-eval", "<script src=", "https://"] {
        assert!(!page.contains(text), "{text}");
    }
    let (after, before) = page.split_once(r#"data-snapshot="Before""#).unwrap();
    assert!(after.contains(r#"data-snapshot="After""#));
    assert!(after.contains(r#"data-state="established""#));
    assert!(!after.contains("Copy Fix Prompt"));
    assert!(before.contains(r#"data-state="finding""#));
    assert_eq!(before.matches("Copy Fix Prompt").count(), 1);
    assert_eq!(page.matches(r#"class="trust""#).count(), 2);
    assert!(page.contains("Export PNG"));
    assert!(page.contains(r#"class="dark""#));
    assert!(veryn_render::map::comparison(JOIN, b"{}", None).is_err());
    assert!(veryn_render::map::comparison(b"{}", JOIN, None).is_err());
}

#[test]
fn badges_count_scanned_skipped_and_failed_without_implying_a_pass() {
    let mut doc = project();
    doc["coverage"]["files"] =
        json!([{"status":"indexed"},{"status":"partial"},{"status":"skipped"},{"status":"failed"}]);
    let page = html(doc.to_string().as_bytes()).unwrap();
    for label in [
        "Auth Policy",
        "Route &amp; RPC Links",
        "Rollout Skew",
        "Coverage",
        "2 scanned",
        "1 skipped",
        "1 failed",
    ] {
        assert!(page.contains(label), "{label}");
    }
    assert_eq!(page.matches(">not checked<").count(), 2);
    assert!(page.contains(INCOMPLETE));
    doc["coverage"]["files"][0]["status"] = json!("future");
    let page = html(doc.to_string().as_bytes()).unwrap();
    assert!(page.contains("File counts unavailable"));
    assert!(!page.contains("0 skipped"));
    let page = html(JOIN).unwrap();
    assert!(page.contains("3 scanned"));
    assert!(page.contains("0 skipped"));
    assert!(!page.contains("Policy: loaded"));
    assert!(!page.contains(r#"data-snapshot="Before""#));
}

#[test]
fn both_snapshot_names_and_fix_prompt_data_are_inert() {
    let mut report: serde_json::Value = serde_json::from_slice(FAMILY).unwrap();
    let name = "</textarea><script>example</script>\"&";
    for item in report["obligations"].as_array_mut().unwrap() {
        item["slice_root"]["qualified_symbol"] = json!(name);
        item["slice_root"]["repo_path"] = json!(name);
        item["site"]["at"] = json!(name);
        item["state"] = json!({"Resolved":"StaticCandidate"});
        item["taints"] = json!([{"cause":format!("{name}\nnew line\u{202e}")}]);
    }
    let bytes = serde_json::to_vec(&report).unwrap();
    let page = veryn_render::map::comparison(&bytes, &bytes, None).unwrap();
    assert_eq!(page.matches("<script>").count(), 1);
    assert_eq!(page.matches("</script>").count(), 1);
    assert!(!page.contains("<script>example"));
    assert!(page.contains("&lt;script&gt;example&lt;/script&gt;&quot;&amp;"));
    assert_eq!(page.matches("Copy Fix Prompt").count(), 6);
    for field in page.split("<textarea ").skip(1) {
        let prompt = field.split_once("</textarea>").unwrap().0;
        assert!(prompt.contains("&quot;cause&quot;"));
        assert!(prompt.contains("&lt;script&gt;example"));
        assert!(prompt.contains("rerun the comparison"));
        assert!(!prompt.contains(['\n', '\r', '\u{202e}']));
    }
}

#[test]
fn trust_badges_and_unplaced_diffs_fail_closed() {
    let doc = project();
    let bytes = serde_json::to_vec(&doc).unwrap();
    let mut diff = json!({"schema":"veryn.diff/0","comparable":true,"complete":true,"policy_changed":false,"entries":[]});
    let compare = |d: &serde_json::Value| {
        veryn_render::map::comparison(&bytes, &bytes, Some(&serde_json::to_vec(d).unwrap()))
            .unwrap()
    };
    let green = r#"data-auth="established""#;
    for rendered in [html(&bytes).unwrap(), compare(&diff)] {
        assert!(!rendered.contains(green));
        assert!(rendered.contains("Established by an earlier rule set"));
    }
    for (k, v) in [
        ("comparable", false),
        ("complete", false),
        ("policy_changed", true),
    ] {
        let mut changed = diff.clone();
        changed[k] = json!(v);
        assert!(!compare(&changed).contains(green));
    }
    let pair = veryn_render::map::comparison(&bytes, &bytes, None).unwrap();
    assert!(pair.contains("No comparison was supplied"));
    assert!(!pair.contains(green));
    for class in ["lost", "removed", "new_unknown", "added", "unexpected"] {
        diff["entries"] = json!([{"id":"unplaced<script>example</script>","class":class,"head":{"state":"Unknown"}}]);
        let page = compare(&diff);
        assert!(!page.contains(green));
        assert!(page.contains("unplaced&lt;script&gt;example&lt;/script&gt;"));
        assert!(page.contains("Unplaced"));
        if class == "lost" {
            assert!(page.contains("Lost"));
            assert!(page.contains("Copy Fix Prompt"));
        }
    }
    assert!(veryn_render::map::comparison(&bytes, &bytes, Some(b"{}")).is_err());
    for pointer in ["/coverage/enumeration_complete", "/inputs/policy_present"] {
        let mut partial = doc.clone();
        *partial.pointer_mut(pointer).unwrap() = json!(false);
        assert!(
            !html(partial.to_string().as_bytes())
                .unwrap()
                .contains(green)
        );
    }
    let mut empty = doc;
    empty["analysis"]["obligations"] = json!([]);
    let page = html(empty.to_string().as_bytes()).unwrap();
    assert!(page.contains("nothing checked"));
    assert!(!page.contains(green));
}

#[test]
fn duplicate_changes_keep_the_loss_and_new_unknown_visible() {
    let doc = project();
    let id = &doc["analysis"]["obligations"][0]["id"];
    let bytes = doc.to_string();
    let mut diff = json!({"schema":"veryn.diff/0","comparable":true,"complete":true,"policy_changed":false,"entries":[
        {"id":id,"class":"gained","head":{"state":"EstablishedUnderModel"}},
        {"id":id,"class":"lost","head":{"state":"StaticCandidate"}},
        {"id":id,"class":"new_unknown","head":{"state":"Unknown"}}
    ]});
    let render = |d: &serde_json::Value| {
        veryn_render::map::comparison(
            bytes.as_bytes(),
            bytes.as_bytes(),
            Some(d.to_string().as_bytes()),
        )
        .unwrap()
    };
    let page = render(&diff);
    assert!(page.contains("Recorded change · Lost"));
    assert!(page.contains("Recorded change · New Unknown"));
    assert!(!page.contains(r#"data-auth="established""#));
    diff["entries"].as_array_mut().unwrap().reverse();
    assert_eq!(page, render(&diff));
}

#[test]
fn absent_inventory_is_not_an_all_clear() {
    let doc = json!({"schema":"veryn.analysis/0","obligations":[]});
    let page = html(doc.to_string().as_bytes()).unwrap();
    assert!(page.contains("not recorded"));
    assert!(page.contains("nothing checked"));
    assert!(!page.contains(r#"data-auth="established""#));
}
