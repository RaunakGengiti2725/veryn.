use super::{good, graph, page};
use serde_json::{Value, json};

fn plain(doc: &Value) -> String {
    veryn_render::map::simple(doc.to_string().as_bytes()).unwrap()
}

#[test]
fn simple_opens_the_three_lanes_without_a_click_or_a_script() {
    let mut doc = graph();
    doc["clean"] = json!(true);
    doc["importers_incomplete"] = json!(false);
    let output = plain(&doc);
    assert_eq!(output, plain(&doc));
    let body = output
        .split_once("<body>")
        .unwrap()
        .1
        .split_once("<script>")
        .unwrap()
        .0;
    assert!(body.contains(r#"<main class="wrap review" data-mode="Diff">"#));
    assert!(body.contains(r#"<div class="lane-names"><h2>Files that depend on it</h2><h2>Changed files</h2><h2>What to check</h2>"#));
    assert_eq!(body.matches(r#"<button class="node""#).count(), 3);
    assert!(body.contains("1 file changed"));
    assert!(body.contains("1 file depends on it"));
    assert!(body.contains("Permission checks"));
    assert!(body.contains("In place under these rules"));
    assert!(body.contains("b.ts:2 imports src/a.ts"));
    assert!(body.contains("Before") && body.contains("After"));
    let screen = body.split_once("<dialog").unwrap().0.to_lowercase();
    for term in [
        "obligation",
        "established",
        "staticcandidate",
        "sink",
        "slice",
        "blast radius",
        "auth policy",
        "unknowns ·",
    ] {
        assert!(!screen.contains(term), "{term}");
    }
    let original = page(&doc);
    assert!(original.contains("Downstream Impact &amp; Sinks"));
    assert!(!original.contains("What to check"));
}

#[test]
fn simple_keeps_the_loss_and_does_not_claim_a_check_was_removed() {
    let mut doc = good();
    doc["clean"] = json!(false);
    doc["importers_incomplete"] = json!(false);
    let row = &mut doc["diff"]["entries"][0];
    row["head"]["state"] = json!("StaticCandidate");
    row["class"] = json!("lost");
    row["attention"] = json!(true);
    let output = plain(&doc);
    assert!(output.contains(r#"data-tone="red""#));
    assert!(output.contains("Needs a look"));
    assert!(opening(&doc).contains("<dd>No longer holds</dd>"));
    assert!(!output.contains("Could not confirm the check"));
    assert!(!output.contains("check was removed"));
    assert!(!output.contains(r#"data-tone="green""#));
}

#[test]
fn simple_keeps_missing_and_incomplete_dependencies_visible() {
    for state in [json!(true), Value::Null] {
        let mut doc = good();
        doc["importers_incomplete"] = state;
        doc["clean"] = json!(false);
        doc["skipped"] = json!(1);
        doc["unknown"] = json!(1);
        doc["graph"]["unknown"] =
            json!([{"path":"a.ts","line":2,"reason":"dynamic_import","side":"head"}]);
        let output = plain(&doc);
        assert!(output.contains("Could not tell which files depend on the changes"));
        assert!(output.contains("What veryn could not tell"));
        assert!(output.contains("1 skipped"));
        assert!(!output.contains("0 files depend"));
        assert!(!output.contains("No importers found"));
        assert!(!output.contains(r#"data-tone="green""#));
    }
}

#[test]
fn simple_rejects_unsupported_input_and_escapes_source_text() {
    let mut doc = good();
    doc["schema"] = json!("veryn.dossier/future");
    assert!(veryn_render::map::simple(doc.to_string().as_bytes()).is_err());
    assert!(veryn_render::map::simple(b"{").is_err());
    let mut doc = graph();
    doc["graph"]["edges"][0]["to"] = json!("missing.ts");
    assert!(veryn_render::map::simple(doc.to_string().as_bytes()).is_err());
    let mut doc = good();
    doc["graph"]["nodes"][0]["hunks"][0]["lines"] = json!(["+<script>Established & sink</script>"]);
    doc["diff"]["entries"][0]["head"]["state"] = json!("Future");
    doc["issues"] = json!([{"kind":"future","hint":"a<b","at":"missing.ts:3"}]);
    let output = plain(&doc);
    assert_eq!(output.matches("<script>").count(), 1);
    assert!(output.contains("+&lt;script&gt;Established &amp; sink&lt;/script&gt;"));
    assert!(output.contains("missing.ts:3"));
    assert!(output.contains("Not checked"));
    assert!(!output.contains(r#"data-tone="green""#));
}

fn opening(doc: &Value) -> String {
    let output = plain(doc);
    output
        .split_once("<main ")
        .unwrap()
        .1
        .split_once(r#"<div class="board""#)
        .unwrap()
        .0
        .to_owned()
}

#[test]
fn simple_reports_missing_checks_even_with_zero_issues() {
    for state in [
        "StaticCandidate",
        "ReproducedViolation",
        "ReproducedRegression",
    ] {
        let mut doc = good();
        doc["clean"] = json!(true);
        doc["importers_incomplete"] = json!(false);
        for side in ["base", "head"] {
            doc["diff"]["entries"][0][side]["state"] = json!(state);
        }
        let front = opening(&doc);
        assert!(front.contains("1 permission check already looked missing before this change"));
        assert!(front.contains("src/a.ts:1:2"));
        assert!(!front.contains("still in place"));
        assert!(!front.contains("nothing to flag"));
    }
    let mut doc = good();
    doc["already_unmatched"] = json!(2);
    assert!(opening(&doc).contains("2 calls already had no matching route"));
}

#[test]
fn simple_says_when_zero_counts_leave_a_check_incomplete() {
    let mut doc = good();
    doc["clean"] = json!(false);
    doc["importers_incomplete"] = json!(false);
    doc["diff"]["complete"] = json!(false);
    let front = opening(&doc);
    assert!(front.contains("Check incomplete"));
    assert!(!front.contains("still in place"));
    assert!(!front.contains("nothing to flag"));
}

#[test]
fn simple_checks_both_policies_and_only_counts_unchanged_checks() {
    let mut doc = good();
    doc["clean"] = json!(true);
    doc["importers_incomplete"] = json!(false);
    assert!(opening(&doc).contains("1 permission check still in place"));
    for (pointer, value, reason) in [
        ("/diff/policy_changed", true, "Policy changed"),
        ("/diff/comparable", false, "Could not compare"),
        ("/diff/base/policy_present", false, "Policy changed"),
        (
            "/diff/head/policy_present",
            false,
            "the new version has no policy",
        ),
    ] {
        let mut case = doc.clone();
        *case.pointer_mut(pointer).unwrap() = json!(value);
        let front = opening(&case);
        assert!(front.contains(reason), "{reason}");
        assert!(!front.contains("still in place"));
    }
    doc["diff"]["entries"][0]["class"] = json!("added");
    doc["diff"]["entries"][0]["base"] = Value::Null;
    assert!(!opening(&doc).contains("still in place"));
}

#[test]
fn simple_counts_open_points_without_calling_them_distinct_checks() {
    let mut doc = good();
    doc["unknown"] = json!(2);
    doc["skipped"] = json!(3);
    doc["ambiguous"] = json!(1);
    let front = opening(&doc);
    assert!(front.contains("6 open points"));
    assert!(front.contains("3 skipped"));
    assert!(!front.contains("things"));
}

#[test]
fn simple_shows_stopped_and_unchecked_stages_above_the_graph() {
    let mut doc = graph();
    doc["timeout_stage"] = json!("http");
    doc["not_checked"] = json!({"http":"limit","rpc":"limit"});
    doc["importers_incomplete"] = json!(true);
    let front = opening(&doc);
    for message in [
        "Stopped at the time limit",
        "Routes not checked",
        "Calls between services not checked",
        "at least 1 file depends on it",
    ] {
        assert!(front.contains(message), "{message}");
    }
    assert!(!front.contains("still in place"));
    doc["timeout_stage"] = Value::Null;
    doc["not_checked"] = json!({"rpc":"unavailable"});
    let front = opening(&doc);
    assert!(front.contains("Calls between services not checked"));
    assert!(!front.contains("time limit"));
    doc["not_checked"] = json!({"snapshot":"no base found, name one"});
    assert!(opening(&doc).contains("No earlier version to compare"));
}

#[test]
fn simple_empty_graph_and_large_graph_keep_the_same_limits() {
    let mut doc = good();
    let node = doc["graph"]["nodes"][0].clone();
    doc["graph"]["nodes"] = json!([]);
    doc["graph"]["counts"]["files_changed"] = json!(0);
    doc["diff"]["entries"] = json!([]);
    assert!(opening(&doc).contains("No changed files listed"));
    let mut nodes = vec![];
    for i in 0..80 {
        let mut n = node.clone();
        n["id"] = json!(i.to_string());
        n["path"] = json!(format!("src/{i}.ts"));
        nodes.push(n);
    }
    doc["graph"]["nodes"] = json!(nodes);
    doc["graph"]["counts"]["files_changed"] = json!(80);
    let view = plain(&doc);
    assert!(view.contains("80 files changed"));
    for (class, count) in [("node", 6), ("compact-node", 74)] {
        let key = format!(r#"<button class="{class}""#);
        assert_eq!(view.matches(&key).count(), count);
        assert_eq!(view.matches(&key).count(), page(&doc).matches(&key).count());
    }
}

#[test]
fn simple_does_not_interpret_names_as_markup_or_status_words() {
    let mut doc = good();
    let name = "Established\n\u{202e}<img src=x> & \"sink\".ts";
    doc["base"]["label"] = json!(name);
    doc["graph"]["nodes"][0]["path"] = json!(name);
    doc["issues"] = json!([{"at":name,"kind":"http"}]);
    let output = plain(&doc);
    assert!(output.contains("Established  &lt;img src=x&gt; &amp; &quot;sink&quot;.ts"));
    assert!(!output.contains("<img src=x>"));
    assert!(!output.contains('\u{202e}'));
    assert!(output.contains("default-src 'none'"));
    assert!(!output.contains("unsafe-inline"));
    assert!(!output.contains("<script src="));
}

#[test]
fn simple_policy_and_other_issues_keep_the_first_warning_without_a_location() {
    let mut doc = good();
    doc["diff"]["policy_changed"] = json!(true);
    doc["issues"] = json!([{"kind":"policy","at":""},{"kind":"http","at":"src/a.ts:8"}]);
    let front = opening(&doc);
    assert!(front.contains("Needs a look · Check the permission rules"));
    assert!(front.contains("and 1 more (veryn why)"));
    assert!(!front.contains("still in place"));
}

#[test]
fn simple_never_counts_changed_or_uncertain_permissions_as_unchanged() {
    let mut doc = good();
    doc["clean"] = json!(true);
    doc["importers_incomplete"] = json!(false);
    doc["diff"]["entries"][0]["class"] = json!("changed");
    assert!(!opening(&doc).contains("still in place"));
    doc["diff"]["entries"][0]["class"] = json!("unchanged");
    for side in ["base", "head"] {
        let mut uncertain = doc.clone();
        uncertain["diff"]["entries"][0][side]["state"] = json!("Unknown");
        assert!(!opening(&uncertain).contains("still in place"));
    }
}

#[test]
fn simple_shows_a_loss_once_and_handles_a_large_open_count() {
    let mut doc = good();
    doc["diff"]["entries"][0]["class"] = json!("lost");
    doc["diff"]["entries"][0]["head"]["state"] = json!("StaticCandidate");
    doc["issues"] = json!([{"kind":"lost","at":"src/a.ts:1:2"}]);
    doc["unknown"] = json!(u64::MAX);
    doc["skipped"] = json!(1);
    let front = opening(&doc);
    assert!(front.contains("A permission check no longer holds here"));
    assert!(!front.contains("already looked missing"));
    assert!(front.contains("18446744073709551616 open points"));
}

#[test]
fn simple_keeps_existing_gaps_alongside_a_new_issue() {
    let mut doc = good();
    doc["clean"] = json!(false);
    doc["issues"] = json!([{"kind":"http","at":"clients/a.ts:4"}]);
    doc["already_unmatched"] = json!(1);
    let mut row = doc["diff"]["entries"][0].clone();
    row["base"]["state"] = json!("StaticCandidate");
    row["head"]["state"] = json!("StaticCandidate");
    doc["diff"]["entries"] = json!([row]);
    let front = opening(&doc);
    for text in [
        "clients/a.ts:4",
        "already looked missing",
        "src/a.ts:1:2",
        "1 call already had no matching route",
    ] {
        assert!(front.contains(text), "{text}");
    }
}

#[test]
fn simple_displays_the_timeout_even_if_only_one_indicator_is_recorded() {
    let mut doc = good();
    doc["clean"] = json!(false);
    doc["timeout_stage"] = json!("rpc");
    let front = opening(&doc);
    assert!(front.contains("Stopped at the time limit"));
    assert!(front.contains("Calls between services not checked"));
    doc["timeout_stage"] = Value::Null;
    doc["not_checked"] = json!({"diff":"limit"});
    let front = opening(&doc);
    assert!(front.contains("Stopped at the time limit"));
    assert!(front.contains("Permission checks not completed"));
}

#[test]
fn simple_does_not_turn_a_future_comparison_into_a_success() {
    let mut doc = good();
    doc["diff"]["schema"] = json!("veryn.diff/future");
    doc["clean"] = json!(true);
    doc["importers_incomplete"] = json!(false);
    let front = opening(&doc);
    assert!(front.contains("Not checked"));
    assert!(!front.contains("still in place"));
    assert!(!front.contains(r#"data-tone="green""#));
}

#[test]
fn simple_lost_with_an_uncertain_head_does_not_claim_the_check_is_gone() {
    for state in ["Unknown", "Unresolved", "Conflict"] {
        let mut doc = good();
        let row = &mut doc["diff"]["entries"][0];
        row["class"] = json!("lost");
        row["head"]["state"] = json!(state);
        doc["issues"] = json!([{"kind":"lost","at":"src/a.ts:1:2"}]);
        let front = opening(&doc);
        assert!(front.contains("veryn can no longer confirm the permission check here"));
        assert!(front.contains("<dd>Could not confirm the check</dd>"));
        assert!(!plain(&doc).contains("no longer holds"));
    }
}

#[test]
fn simple_does_not_date_a_finding_from_an_uncertain_base() {
    for state in ["Unknown", "Unresolved", "Conflict"] {
        let mut doc = good();
        let row = &mut doc["diff"]["entries"][0];
        row["base"]["state"] = json!(state);
        row["head"]["state"] = json!("StaticCandidate");
        row["class"] = json!("changed");
        let front = opening(&doc);
        assert!(front.contains("1 permission check looks missing, veryn cannot say since when"));
        assert!(!front.contains("already looked missing"));
    }
}

#[test]
fn simple_stopped_graph_uses_only_the_available_git_count() {
    let mut doc = good();
    doc["graph"]["nodes"] = json!([]);
    doc["graph"]["counts"]["files_changed"] = json!(0);
    doc["timeout_stage"] = json!("graph");
    doc["graph"]["unknown"] = json!([{"reason":"limit","path":"","side":"both"}]);
    assert!(opening(&doc).contains("Change count unavailable"));
    doc["git_changes"] = json!([{"path":"a.ts"},{"path":"b.ts"}]);
    let front = opening(&doc);
    assert!(front.contains("2 files changed"));
    assert!(front.contains("File dependencies not checked"));
    assert!(!front.contains("0 files changed"));
    assert!(!front.contains("0 files depend"));
}

#[test]
fn simple_null_diff_without_a_stopped_stage_says_no_policy() {
    let mut doc = good();
    doc["diff"] = Value::Null;
    doc["not_checked"] = json!({});
    let front = opening(&doc);
    assert!(front.contains("Permission checks were not checked, there is no policy"));
    assert!(!front.contains("still in place"));
}

#[test]
fn simple_null_diff_with_a_stopped_stage_does_not_guess_the_policy() {
    let mut doc = good();
    doc["diff"] = Value::Null;
    doc["not_checked"] = json!({"diff":"limit"});
    let front = opening(&doc);
    assert!(front.contains("Permission checks not completed"));
    assert!(!front.contains("no policy"));
}

#[test]
fn simple_one_sided_policy_is_an_issue_even_without_a_path() {
    for (side, reason) in [
        ("head", "the new version has no policy"),
        ("base", "there was no earlier policy"),
    ] {
        let mut doc = good();
        doc["diff"][side]["policy_present"] = json!(false);
        doc["diff"]["comparable"] = json!(false);
        doc["issues"] = json!([{"kind":"policy","at":""}]);
        let front = opening(&doc);
        assert!(front.contains("Needs a look"));
        assert!(front.contains(reason));
        assert!(front.contains("Could not compare permission checks"));
        assert!(!front.contains("still in place"));
    }
}

#[test]
fn simple_keeps_all_warnings_visible_when_the_graph_stops() {
    let mut doc = good();
    doc["clean"] = json!(false);
    doc["issues"] = json!([{"kind":"http","at":"a.ts:4"},{"kind":"topic","at":"b.ts:9"}]);
    doc["diff"] = Value::Null;
    doc["graph"]["nodes"] = json!([]);
    doc["graph"]["counts"]["files_changed"] = json!(0);
    doc["timeout_stage"] = json!("graph");
    doc["already_unmatched"] = json!(3);
    doc["unknown"] = json!(1);
    doc["skipped"] = json!(2);
    let front = opening(&doc);
    for text in [
        "a.ts:4",
        "and 1 more",
        "3 calls",
        "3 open points",
        "time limit",
        "there is no policy",
        "File dependencies not checked",
        "Change count unavailable",
    ] {
        assert!(front.contains(text), "{text}");
    }
}

#[test]
fn simple_null_rules_keep_the_receipt_count_neutral() {
    let mut doc = good();
    doc["safety_rules"] = Value::Null;
    doc["clean"] = json!(true);
    doc["importers_incomplete"] = json!(false);
    let html = plain(&doc);
    assert!(html.contains(
        r#"data-tone="neutral"><dt>Permission checks</dt><dd>1 permission check still in place"#
    ));
    assert!(html.contains("In place under your policy"));
    assert!(!html.contains("earlier rules"));
    assert!(!html.contains(r#"data-tone="green""#));
    doc["clean"] = json!(false);
    doc["unknown"] = json!(2);
    let front = opening(&doc);
    assert!(front.contains("1 permission check still in place"));
    assert!(front.contains("2 open points"));
    for (path, value) in [
        ("/diff/comparable", false),
        ("/diff/policy_changed", true),
        ("/diff/base/policy_present", false),
        ("/diff/head/policy_present", false),
    ] {
        let mut changed = doc.clone();
        *changed.pointer_mut(path).unwrap() = json!(value);
        assert!(!opening(&changed).contains("still in place"));
    }
    doc["safety_rules"] = json!("older");
    assert!(plain(&doc).contains("Checked under earlier rules"));
    doc.as_object_mut().unwrap().remove("safety_rules");
    assert!(!plain(&doc).contains("earlier rules"));
    assert!(!opening(&doc).contains("still in place"));
}

#[test]
fn simple_counts_a_policy_problem_once() {
    let mut doc = good();
    doc["diff"]["base"]["policy_present"] = json!(false);
    doc["diff"]["comparable"] = json!(false);
    doc["issues"] = json!([{"kind":"policy"},{"kind":"policy"}]);
    let front = opening(&doc);
    assert!(front.contains("Check the permission rules"));
    assert!(!front.contains(" more (veryn why)"));
    doc["issues"] = json!([{"kind":"http"},{"kind":"policy"},{"kind":"policy"}]);
    assert!(opening(&doc).contains("and 1 more (veryn why)"));
}

#[test]
fn simple_flags_incomplete_comparisons_beside_issues() {
    let mut doc = good();
    doc["clean"] = json!(false);
    doc["importers_incomplete"] = json!(false);
    doc["issues"] = json!([{"kind":"http","at":"a.ts:4"}]);
    assert!(!opening(&doc).contains("Check incomplete"));
    for path in ["/diff", "/diff/base", "/diff/head"] {
        for value in [Some(false), None] {
            let mut case = doc.clone();
            let side = case.pointer_mut(path).unwrap();
            if let Some(flag) = value {
                side["complete"] = json!(flag);
            } else {
                side.as_object_mut().unwrap().remove("complete");
            }
            let front = opening(&case);
            assert!(front.contains("Check incomplete"), "{path}");
            assert!(front.contains("a.ts:4"));
            case["unknown"] = json!(2);
            let front = opening(&case);
            assert!(front.contains("Check incomplete") && front.contains("2 open points"));
        }
    }
    doc["issues"] = json!([]);
    doc["safety_rules"] = Value::Null;
    assert!(opening(&doc).contains("Check incomplete"));
    doc.as_object_mut().unwrap().remove("clean");
    assert!(opening(&doc).contains("Check incomplete"));
    doc["clean"] = json!(true);
    assert!(!opening(&doc).contains("Check incomplete"));
}

#[test]
fn simple_explains_the_key_and_the_service_result() {
    let mut doc = good();
    doc["clean"] = json!(true);
    doc["importers_incomplete"] = json!(false);
    let front = opening(&doc);
    assert!(front.contains("No broken connection found in what was read"));
    let key = front.split_once(r#"<div class="key">"#).unwrap().1;
    for tone in ["blue", "amber", "red", "gray", "neutral", "green"] {
        assert!(key.contains(&format!(r#"data-tone="{tone}""#)), "{tone}");
    }
}

#[test]
fn simple_counts_only_unflagged_findings_as_prior() {
    let mut doc = good();
    let row = &mut doc["diff"]["entries"][0];
    row["base"]["state"] = json!("StaticCandidate");
    row["head"]["state"] = json!("StaticCandidate");
    let mut flagged = row.clone();
    flagged["attention"] = json!(true);
    doc["diff"]["entries"].as_array_mut().unwrap().push(flagged);
    let front = opening(&doc);
    assert!(front.contains("1 permission check already looked missing"));
    assert!(!front.contains("2 permission checks already looked missing"));
}
