use super::{good, graph, page};
use serde_json::{Value, json};

fn plain(doc: &Value) -> String {
    veryn_render::map::simple(doc.to_string().as_bytes()).unwrap()
}

#[test]
fn simple_opens_the_three_lanes_without_a_click_or_a_script() {
    let mut doc = scanned(graph());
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
fn empty_comparison_cannot_date_missing_checks_or_unmatched_calls() {
    let mut doc = good();
    doc["clean"] = json!(false);
    doc["empty_comparison"] = json!(true);
    doc["already_unmatched"] = json!(2);
    for side in ["base", "head"] {
        doc["diff"]["entries"][0][side]["state"] = json!("StaticCandidate");
    }
    let front = opening(&doc);
    assert!(front.contains("1 permission check looks missing, veryn cannot say since when"));
    assert!(front.contains("src/a.ts:1:2"));
    assert!(front.contains("2 calls without a matching route"));
    assert!(!front.contains("before this change"));
}

#[test]
fn simple_says_that_an_old_finding_was_not_judged() {
    let worse = "veryn cannot say if the change made it worse";
    for (n, checks) in [(1, "1 permission check"), (2, "2 permission checks")] {
        let mut doc = good();
        doc["clean"] = json!(false);
        doc["importers_incomplete"] = json!(false);
        for side in ["base", "head"] {
            doc["diff"]["entries"][0][side]["state"] = json!("StaticCandidate");
        }
        doc["diff"]["entries"] = json!(vec![doc["diff"]["entries"][0].clone(); n]);
        doc["not_judged"] = json!(vec![json!({"id":"b3:1","at":"src/a.ts:1:2"}); n]);
        let label = format!(
            "{checks} already looked missing before this change, {worse}</strong> <code>src/a.ts:1:2</code>"
        );
        // The page looks finished neither alone nor beside an issue.
        for issues in [json!([]), json!([{"kind":"http","at":"clients/a.ts:4"}])] {
            doc["issues"] = issues;
            let front = opening(&doc);
            assert_eq!(front.matches(&label).count(), 1, "{front}");
            assert!(front.contains("Check incomplete"), "{front}");
            assert!(!front.contains("No open points reported"), "{front}");
        }
        // No finding stood there before.
        for row in doc["diff"]["entries"].as_array_mut().unwrap() {
            row["base"]["state"] = json!("Conflict");
        }
        let front = opening(&doc);
        assert!(front.contains("veryn cannot say since when") && !front.contains(worse));
    }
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
    let mut doc = scanned(good());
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
    let mut doc = scanned(good());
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

fn scanned(mut doc: Value) -> Value {
    doc["importers_incomplete"] = json!(false);
    for scan in ["http", "rpc"] {
        for side in ["base", "head"] {
            doc[scan][side]["coverage"] = json!({"not_scanned":{}});
        }
    }
    doc
}

#[test]
fn simple_distinguishes_unknown_dependents_from_none_found() {
    for (make, exact, lower) in [
        (
            good as fn() -> Value,
            "no file found that depends on it",
            "could not tell which files depend on it",
        ),
        (
            graph,
            "1 file depends on it",
            "at least 1 file depends on it",
        ),
    ] {
        let mut doc = scanned(make());
        doc["skipped"] = json!(2);
        doc["guard"] = json!([{"path":"logo.png","reason":"binary"},{"path":"package-lock.json","reason":"lockfile"}]);
        doc["http"]["head"]["coverage"]["not_scanned"] = json!({"sql":2,"astro":0});
        assert!(opening(&doc).contains(&format!("1 file changed, {exact}")));
        // The panel of the file has to agree with the first line of the page.
        let (number, bound) = (
            "<p>1 file imports it</p>",
            "<p>at least 1 file imports it</p>",
        );
        let one = plain(&doc).contains(number);
        assert_eq!(one, exact.starts_with('1'));
        assert!(!plain(&doc).contains(bound));
        for side in ["base", "head"] {
            for scan in ["http", "rpc"] {
                for language in ["vue", "svelte", "astro"] {
                    let mut gap = doc.clone();
                    gap[scan][side]["coverage"]["not_scanned"][language] = json!(1);
                    assert!(opening(&gap).contains(lower), "{scan} {side} {language}");
                    assert!(!plain(&gap).contains("No importers found"));
                    assert!(!plain(&gap).contains(number), "{scan} {side} {language}");
                    assert_eq!(plain(&gap).contains(bound), one);
                }
            }
            let mut gap = doc.clone();
            for scan in ["http", "rpc"] {
                gap[scan][side]["coverage"] = Value::Null;
            }
            assert!(opening(&gap).contains(lower));
        }
        for name in ["imports_unknown", "files_imports_not_read"] {
            let mut gap = doc.clone();
            gap["graph"]["counts"][name] = json!(1);
            assert!(opening(&gap).contains(lower));
        }
        for path in ["src/Card.Vue", "Page.svelte", "page.astro"] {
            doc["guard"] = json!([{"path":path,"reason":"generated"}]);
            assert!(opening(&doc).contains(lower));
        }
    }
}

#[test]
fn simple_names_changes_even_when_the_graph_did_not_read_them() {
    let mut doc = scanned(good());
    doc["graph"]["nodes"] = json!([]);
    doc["graph"]["counts"]["files_changed"] = json!(0);
    doc["diff"]["entries"] = json!([]);
    doc["git_changes"] = json!([]);
    assert!(opening(&doc).contains("No changed files listed"));
    doc["guard"] = json!([
        {"path":"<large>.json","reason":"too_large"},
        {"path":"vendor/project","reason":"not_read"}
    ]);
    doc["git_changes"] = json!([{"path":"<large>.json","status":"M"}]);
    let output = plain(&doc);
    assert!(output.contains("1 file changed, not read"));
    assert!(output.contains("&lt;large&gt;.json"));
    assert!(!output.contains("<large>"));
    assert!(!output.contains("No changed files"));
    assert!(!output.contains("No changes"));
    doc["git_changes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"path":"vendor/project","status":"M"}));
    assert!(opening(&doc).contains("2 files changed, not read"));
    assert!(opening(&doc).contains("vendor/project"));
}

#[test]
fn simple_counts_a_guarded_change_beside_a_read_file() {
    let mut doc = scanned(good());
    doc["git_changes"] = json!([{"path":"src/a.ts","status":"M"},{"path":"big.lock","status":"M"}]);
    doc["guard"] = json!([{"path":"big.lock","side":"head","reason":"too_large"}]);
    assert!(opening(&doc).contains("2 files changed"));
    assert!(opening(&doc).contains("Changed but not read"));
    assert!(opening(&doc).contains("big.lock"));
    let mut node = doc["graph"]["nodes"][0].clone();
    node["id"] = json!("big.lock");
    node["path"] = json!("big.lock");
    node["symbols_state"] = json!("not_supported");
    doc["graph"]["nodes"].as_array_mut().unwrap().push(node);
    doc["graph"]["counts"]["files_changed"] = json!(2);
    assert!(opening(&doc).contains("2 files changed"));
    assert!(opening(&doc).contains("big.lock"));
    assert!(opening(&doc).contains("no file found that depends on them"));
}

#[test]
fn simple_before_uses_only_recorded_base_results() {
    let html = plain(&graph());
    let script = html.split_once("<script>").unwrap().1;
    assert!(script.contains("if (name === 'Before' && !el.dataset.before)"));
    assert!(script.contains("el.dataset.tone = 'neutral'"));
    assert!(script.contains("el.dataset[side + 'Tone']"));
    assert!(script.contains("No earlier result recorded"));
    assert!(script.contains("el.toggleAttribute('data-change', name !== 'Before')"));
}

#[test]
fn simple_before_preserves_a_recorded_finding() {
    let mut doc = scanned(good());
    doc["diff"]["entries"][0]["base"]["state"] = json!("StaticCandidate");
    let html = plain(&doc);
    assert!(html.contains(r#"data-before="Needs a look" data-before-tone="amber""#));
    assert!(html.contains("el.dataset[side] || el.dataset.diff"));
}

#[test]
fn simple_requires_a_matching_unresolved_line_for_moved_or_deleted_dependencies() {
    let warning = "still imports a deleted or moved file";
    for (change, kind) in [
        ("renamed", "import"),
        ("deleted", "passage"),
        ("deleted", "import"),
    ] {
        let mut doc = scanned(graph());
        doc["diff"] = Value::Null;
        let graph = &mut doc["graph"];
        graph["nodes"][0]["change"] = json!(change);
        graph["edges"][0]["side"] = json!("base");
        graph["edges"][0]["kind"] = json!(kind);
        if change == "renamed" {
            graph["nodes"][0]["old_path"] = json!("src/old.ts");
        }
        if kind == "passage" {
            graph["nodes"][0]["path"] = json!("src/old.rs");
            graph["nodes"][1]["path"] = json!("src/lib.rs");
            graph["nodes"][1]["id"] = json!("src/lib.rs");
            graph["edges"][0]["from"] = json!("src/lib.rs");
            graph["nodes"][1]["language"] = json!("rust");
        }
        graph["unknown"] = json!([{"path":graph["nodes"][1]["path"],"side":"head","line":2,"reason":"unresolved_import"}]);
        let output = plain(&doc);
        assert!(output.contains(warning), "{change} {kind}");
        assert!(output.contains(r#"class="node" data-open="n1" data-tone="amber""#));
        assert!(!page(&doc).contains(warning));
        for (pointer, value) in [
            ("/graph/nodes/1/change", json!("modified")),
            ("/graph/nodes/0/change", json!("modified")),
            ("/graph/edges/0/side", json!("both")),
            ("/graph/unknown/0/line", json!(3)),
            ("/graph/unknown/0/side", json!("base")),
            ("/graph/unknown/0/reason", json!("dynamic_import")),
        ] {
            let mut updated = doc.clone();
            *updated.pointer_mut(pointer).unwrap() = value;
            assert!(!plain(&updated).contains(warning), "{pointer}");
        }
    }
}

#[test]
fn simple_counts_both_names_of_an_unstaged_move_once() {
    let mut doc = scanned(graph());
    doc["graph"]["nodes"][0]["change"] = json!("renamed");
    doc["graph"]["nodes"][0]["old_path"] = json!("src/old.ts");
    doc["git_changes"] = json!([{"path":"src/old.ts","status":"D"}]);
    let front = opening(&doc);
    assert!(front.contains("1 file changed, 1 file depends on it"));
    assert!(!front.contains("not read"));

    // The importer was updated along with the move.
    doc["graph"]["nodes"][1]["hop"] = json!(0);
    doc["graph"]["nodes"][1]["change"] = json!("modified");
    doc["graph"]["counts"]["files_changed"] = json!(2);
    doc["graph"]["counts"]["callers_hop1"] = json!(0);
    doc["git_changes"] = json!([{"path":"src/old.ts","status":"D"},{"path":"b.ts","status":"M"}]);
    let front = opening(&doc);
    assert!(front.contains("2 files changed, no file found that depends on them"));
    assert!(!front.contains("not read"));
}

#[test]
fn simple_counts_mode_changes_without_claiming_the_file_was_unread() {
    let mut doc = scanned(graph());
    doc["git_changes"] = json!([{"path":"run.sh","status":"M"},{"path":"src/a.ts","status":"M"}]);
    doc["guard"] = json!([{"path":"unrelated.lock","reason":"lockfile"}]);
    let front = opening(&doc);
    assert!(front.contains("2 files changed, 1 file depends on them"));
    assert!(!front.contains("not read"));

    doc["graph"]["nodes"] = json!([]);
    doc["graph"]["edges"] = json!([]);
    doc["graph"]["counts"]["files_changed"] = json!(0);
    doc["graph"]["counts"]["callers_hop1"] = json!(0);
    doc["diff"]["entries"] = json!([]);
    doc["git_changes"] = json!([{"path":"run.sh","status":"M"}]);
    let front = opening(&doc);
    assert!(front.contains("1 file changed, no change of text found"));
    assert!(!front.contains("not read"));
    doc["git_changes"] = json!([{"path":"run.sh"},{"path":"other.sh"}]);
    assert!(opening(&doc).contains("2 files changed, no change of text found"));
    doc["guard"] = json!([{"path":"other.sh","reason":"too_large"}]);
    let front = opening(&doc);
    assert!(front.contains("2 files changed, not read"));
    assert!(front.contains("Changed but not read · <code>other.sh</code>"));
    assert!(!front.contains("run.sh"));
}

#[test]
fn simple_does_not_add_omitted_graph_nodes_twice() {
    let mut doc = scanned(good());
    doc["graph"]["counts"]["files_changed"] = json!(2001);
    doc["graph"]["unknown"] = json!([{"reason":"limit","path":"last.ts","side":"head"}]);
    doc["git_changes"] = json!([{"path":"last.ts","status":"M"}]);
    let front = opening(&doc);
    assert!(front.contains("at least 2001 files changed"));
    assert!(!front.contains("2002 files changed"));
    assert!(!front.contains("not read"));
}

#[test]
fn simple_includes_git_only_changes_at_the_exact_graph_limit() {
    let mut doc = scanned(good());
    doc["graph"]["nodes"] = Value::Array(
        (0..2000)
            .map(|i| {
                let path = format!("src/{i}.ts");
                json!({"id":path,"path":path,"hop":0,"change":"modified","importers_state":"read"})
            })
            .collect(),
    );
    doc["graph"]["counts"]["files_changed"] = json!(2000);
    doc["diff"]["entries"] = json!([]);
    doc["git_changes"] = json!([{"path":"src/9.ts"},{"path":"run.sh"}]);
    let front = opening(&doc);
    assert!(front.contains("2001 files changed, no file found that depends on them"));
    assert!(!front.contains("at least"));
    assert!(!front.contains("not read"));
}

#[test]
fn drawer_importer_counts_respect_graph_depth_and_passages() {
    for (language, path, hop, exact) in [
        ("python", "pkg/__init__.py", 1, false),
        ("rust", "src/m.rs", 1, false),
        ("typescript", "c.ts", 2, false),
        ("typescript", "b.ts", 1, true),
        ("go", "b.go", 1, true),
        ("python", "pkg/__init__.py", 0, true),
        ("rust", "src/m.rs", 0, true),
    ] {
        let mut doc = scanned(good());
        let g = &mut doc["graph"];
        let mut subject = g["nodes"][0].clone();
        subject["id"] = json!(path);
        subject["path"] = json!(path);
        subject["language"] = json!(language);
        subject["hop"] = json!(hop);
        if hop != 0 {
            subject["change"] = json!("none");
        }
        let mut caller = subject.clone();
        caller["id"] = json!("caller");
        caller["path"] = json!("caller");
        caller["change"] = json!("none");
        caller["hop"] = json!(1);
        g["nodes"] = json!([subject, caller]);
        // Only the head contains a direct import. A passage alone is not one.
        g["edges"] = json!([{"from":"caller","to":path,"kind":"import","side":"head","line":2}]);
        if matches!(language, "python" | "rust") && hop == 1 {
            g["edges"]
                .as_array_mut()
                .unwrap()
                .push(json!({"from":"caller","to":path,"kind":"passage","side":"base","line":1}));
        }
        let (before, after) = if exact {
            ("No importers found", "1 file imports it")
        } else {
            (
                "Importers not determined",
                "at least 1 file imports it; other importers not determined",
            )
        };
        for output in [page(&doc), plain(&doc)] {
            let drawer = output
                .split_once(r#"<template id="n0">"#)
                .unwrap()
                .1
                .split_once("</template>")
                .unwrap()
                .0;
            for (side, expected) in [("Before", before), ("After", after)] {
                assert!(
                    drawer.contains(&format!("<p>{side}</p><p>{expected}</p>")),
                    "{path} at hop {hop}: {drawer}"
                );
            }
        }
    }
}

#[test]
fn component_panels_distinguish_unknown_zero_and_known_importers_in_both_views() {
    for (make, exact, lower) in [
        (
            good as fn() -> Value,
            "No importers found",
            "Importers not determined",
        ),
        (graph, "1 file imports it", "at least 1 file imports it"),
    ] {
        let doc = scanned(make());
        let check = |report: &Value, gap: bool, header: &str| {
            for (simple, html) in [(false, page(report)), (true, plain(report))] {
                if !simple {
                    assert!(
                        html.contains(&format!("Files with imports not read · {header}</p>")),
                        "header: {header}"
                    );
                }
                let panel = html
                    .split_once(r#"<template id="n0">"#)
                    .unwrap()
                    .1
                    .split_once("</template>")
                    .unwrap()
                    .0;
                let expected = if !gap {
                    exact
                } else if simple && report["graph"]["edges"].as_array().unwrap().is_empty() {
                    "Could not tell which files depend on this file"
                } else {
                    lower
                };
                for side in ["Before", "After"] {
                    assert!(
                        panel.contains(&format!("<p>{side}</p><p>{expected}</p>")),
                        "simple={simple}, gap={gap}, expected {expected}: {panel}"
                    );
                }
            }
        };
        check(&doc, false, "0");
        let mut limited = doc.clone();
        limited["graph"]["unknown"] = json!([{"path":"extra.ts","reason":"limit","side":"both"}]);
        check(&limited, true, "not determined");

        // A recorded import gap already has its own wording in the explicit view.
        let mut unresolved = doc.clone();
        unresolved["graph"]["unknown"] =
            json!([{"path":"missing.ts","reason":"unresolved_import","line":1,"side":"head"}]);
        unresolved["graph"]["counts"]["imports_unknown"] = json!(1);
        let existing = if unresolved["graph"]["edges"].as_array().unwrap().is_empty() {
            "No importers found; 1 import unknown"
        } else {
            "at least 1 file imports it; 1 import unknown"
        };
        let html = page(&unresolved);
        assert!(html.contains(&format!("<p>After</p><p>{existing}</p>")));
        assert!(html.contains("Files with imports not read · 0</p>"));

        for scan in ["http", "rpc"] {
            for side in ["base", "head"] {
                for language in ["vue", "svelte", "astro"] {
                    let mut gap = doc.clone();
                    gap[scan][side]["coverage"]["not_scanned"][language] = json!(1);
                    check(&gap, true, "not determined");
                }
            }
        }
        // The time limit can stop a check after the graph and before both
        // scans. No component file is recorded then, and none is ruled out.
        let mut stopped = doc.clone();
        stopped["http"] = Value::Null;
        stopped["rpc"] = Value::Null;
        stopped["timeout_stage"] = json!("diff");
        stopped["not_checked"] = json!({"diff":"limit","http":"limit","rpc":"limit"});
        check(&stopped, true, "not determined");
        // Either scan counts every skipped file, so one of them is enough.
        for scan in ["http", "rpc"] {
            let mut half = doc.clone();
            half[scan] = Value::Null;
            half["not_checked"] = json!({scan:"limit"});
            check(&half, false, "0");
        }
        let mut guarded = doc;
        guarded["guard"] = json!([{"path":"src/Card.Vue","reason":"generated"}]);
        check(&guarded, true, "not determined");
        guarded["graph"]["counts"]["files_imports_not_read"] = json!(2);
        assert!(page(&guarded).contains("Files with imports not read · at least 2</p>"));
    }
}

#[test]
fn a_review_signal_is_distinct_from_a_missing_comparison() {
    let mut doc = scanned(good());
    doc["clean"] = json!(false);
    for kind in ["check_removed", "check_moved", "check_replaced"] {
        doc["signals"] = json!([{"kind":kind,"function":"write","path":"src/a.ts","at":"src/a.ts:1","text":"Review the edit"}]);
        assert!(!opening(&doc).contains("Check incomplete"));
        doc["diff"]["head"]["complete"] = json!(false);
        assert!(opening(&doc).contains("Check incomplete"));
        doc["diff"]["head"]["complete"] = json!(true);
    }
    doc["signals"][0]["kind"] = json!("check_added");
    assert!(opening(&doc).contains("Check incomplete"));
    doc["clean"] = json!(true);
    let front = opening(&doc);
    doc["signals"] = json!([]);
    assert_eq!(opening(&doc), front);
    doc["signals_read"] = Value::Null;
    doc["not_checked"] = json!({"signals":"limit"});
    let front = opening(&doc);
    assert!(
        front.contains("Check incomplete")
            && front.contains("The search for removed checks stopped at its limit.")
    );
    assert!(!front.contains("No removed check seen"));
}

#[test]
fn simple_map_places_the_signal_beside_the_edit_and_retains_the_policy_gap() {
    let mut doc = scanned(graph());
    doc["diff"] = Value::Null;
    doc["clean"] = json!(false);
    doc["graph"]["edges"][0]["names"] = json!(["scale"]);
    let node = &mut doc["graph"]["nodes"][0];
    node["symbols"] = json!([{"kind":"function","name":"scale","change":"modified",
        "base_line":2,"head_line":1,"base_end_line":3,"head_end_line":2}]);
    node["hunks"] = json!([{"base_start":1,"head_start":1,"base_lines":3,"head_lines":2,
        "lines":["-@validate"," scale() {","     return 2; }"]}]);
    node["language"] = json!("typescript");
    doc["signals"] = json!([{"kind":"check_removed","path":"src/a.ts","at":"src/a.ts:2",
        "function":"scale","check":{"side":"base","line":1},"now":null,
        "write":{"side":"head","line":2},"text":"Check <scale> & units"}]);
    let html = plain(&doc);
    let screen = html
        .split_once("<main ")
        .unwrap()
        .1
        .split_once("<dialog")
        .unwrap()
        .0;
    assert!(screen.contains("Permission checks were not checked, there is no policy"));
    assert!(screen.contains("−1</span>@validate"));
    assert!(screen.contains("Imports</span><bdi>scale</bdi>"));
    assert!(screen.contains("src/a.ts:2"));
    assert!(screen.contains(
        r#"class="review-reason" data-file="n0" data-unit="0">Check &lt;scale&gt; &amp; units"#
    ));
    assert!(!screen.contains(r#"data-tone="green""#));
    assert!(!page(&doc).contains("review-reason"));
}

#[test]
fn missing_signal_and_name_fields_still_show_the_file_map() {
    let doc = scanned(graph());
    let html = plain(&doc);
    let screen = html
        .split_once("<main ")
        .unwrap()
        .1
        .split_once("<dialog")
        .unwrap()
        .0;
    assert!(screen.contains("b.ts:2 imports src/a.ts"));
    assert!(!screen.contains(r#"class="uses "#));
    assert!(!screen.contains(r#"class="review-reason""#));
    assert!(!screen.contains("No removed check"));
}

#[test]
fn skipped_files_and_wrapped_checks_do_not_look_like_a_pass() {
    let mut doc = scanned(good());
    doc["clean"] = json!(false);
    doc["diff"] = Value::Null;
    doc["signals_read"] =
        json!({"functions":1,"files":1,"not_read":[{"path":"other.ts","reason":"skipped"}]});
    let text = "verify(n) was replaced by if (x < y && strict) verify(n) before save(...)";
    doc["signals"] = json!([{"kind":"check_replaced","path":"src/a.ts","at":"src/a.ts:2",
        "function":"write","text":text,"now":{"side":"head","line":1,"text":"if (x < y && strict) verify(n)"}}]);
    let html = plain(&doc);
    let screen = html
        .split_once("<main ")
        .unwrap()
        .1
        .split_once("<dialog")
        .unwrap()
        .0;
    assert!(screen.contains("1 changed file was not compared: 1 generated or binary."));
    assert_eq!(screen.matches("verify(n) was replaced by if (x &lt; y &amp;&amp; strict) verify(n) before save(...)").count(),1);
    assert!(!screen.contains("x < y") && !screen.contains(r#"data-tone="green""#));
}

#[test]
fn every_review_reason_is_visible_even_past_the_initial_six() {
    let mut doc = scanned(graph());
    doc["diff"] = Value::Null;
    doc["clean"] = json!(false);
    doc["signals"] = json!(
        (1..=9)
            .map(|i| json!({"kind":"check_moved",
        "path":"src/a.ts","function":"write","at":format!("src/a.ts:{i}"),
        "text":format!("Review item {i}")}))
            .collect::<Vec<_>>()
    );
    let html = plain(&doc);
    let screen = html
        .split_once("<main ")
        .unwrap()
        .1
        .split_once("<dialog")
        .unwrap()
        .0;
    assert_eq!(screen.matches(r#"class="review-reason""#).count(), 9);
    assert!(screen.contains(r#"<details class="more" data-tone="red" open>"#));
}

#[test]
fn the_permission_pill_keeps_review_signals_visible() {
    use veryn_render::map::{Color, assessment};
    let mut doc = good();
    assert_eq!(assessment(&doc).pills[1].color, Color::Green);
    for rows in [json!([]), json!([{"kind":"check_added"}])] {
        doc["signals"] = rows;
        assert_eq!(assessment(&doc).pills[1].color, Color::Green);
    }
    for kind in ["check_removed", "check_moved", "check_replaced", "unknown"] {
        doc["signals"] = json!([{"kind":"check_added"},{"kind":kind}]);
        assert_ne!(assessment(&doc).pills[1].color, Color::Green, "{kind}");
    }
    doc["signals"] = json!({});
    assert_ne!(assessment(&doc).pills[1].color, Color::Green);
}

#[test]
fn a_guard_can_lose_its_own_check_without_a_write() {
    let mut doc = scanned(graph());
    let node = &mut doc["graph"]["nodes"][0];
    node["symbols"] = json!([{"kind":"function","name":"requireAdmin","change":"modified",
        "base_line":1,"head_line":1,"base_end_line":3,"head_end_line":2}]);
    node["hunks"] = json!([{"base_start":2,"head_start":1,"base_lines":1,"head_lines":0,
        "lines":["-if (!user.admin) throw Error();"]}]);
    let sentence = "if (!user.admin) throw was removed from requireAdmin";
    doc["signals"] = json!([{"kind":"check_removed","path":"src/a.ts","at":"src/a.ts:1",
        "function":"requireAdmin","check":{"side":"base","line":2},"write":null,"text":sentence}]);
    let html = plain(&doc);
    let screen = html
        .split_once("<main ")
        .unwrap()
        .1
        .split_once("<dialog")
        .unwrap()
        .0;
    assert_eq!(screen.matches(sentence).count(), 1);
    assert!(screen.contains("−2</span>if (!user.admin) throw Error();"));
    assert!(
        screen.contains(r#"class="review-reason" data-file="n0" data-unit="0">if (!user.admin)"#)
    );
    for word in ["check removed", "function changed", "file depends on it"] {
        assert!(
            screen.contains(&format!("<strong>1</strong> {word}")),
            "{word}"
        );
    }
    doc["signals"][0]["kind"] = json!("check_replaced");
    doc["graph"]["nodes"][0]["symbols"][0]["kind"] = json!("class");
    let front = opening(&doc);
    assert!(!front.contains("check removed") && !front.contains("function changed"));
}

#[test]
fn signal_comparison_counts_are_scoped_and_never_a_pass() {
    let mut doc = scanned(good());
    doc["signals"] = json!([]);
    doc["signals_read"] =
        json!({"functions":3,"gone":2,"ambiguous":1,"decided_by_policy":0,"not_read":[]});
    let front = opening(&doc);
    assert!(front.contains("No removed check seen before a write in the 3 functions compared"));
    assert!(front.contains("3 functions could not be compared"));
    assert!(!front.contains(r#"data-tone="green""#));
    for (field, value) in [
        ("signals", json!({})),
        ("signals", Value::Null),
        ("signals", json!([{"kind":"check_added"}])),
        ("timeout_stage", json!("signals")),
        ("not_checked", json!({"signals":"limit"})),
    ] {
        let mut other = doc.clone();
        other[field] = value;
        assert!(!opening(&other).contains("No removed check seen"));
    }
    for (field, value) in [
        ("decided_by_policy", json!(1)),
        ("decided_by_policy", Value::Null),
        ("functions", json!(0)),
        ("functions", json!(-1)),
        ("functions", Value::Null),
    ] {
        let mut other = doc.clone();
        other["signals_read"][field] = value;
        assert!(!opening(&other).contains("No removed check seen"));
    }
    doc["signals_read"]["functions"] = json!(1);
    doc["signals_read"]["gone"] = json!(0);
    let front = opening(&doc);
    assert!(front.contains("No removed check seen before a write in the 1 function compared"));
    assert!(front.contains("1 function could not be compared"));
    doc["signals_read"]["gone"] = json!(u64::MAX);
    assert!(opening(&doc).contains("18446744073709551616 functions could not be compared"));
    doc["signals_read"]["gone"] = Value::Null;
    assert!(!opening(&doc).contains("1 function could not be compared"));
}

#[test]
fn incomplete_signal_evidence_is_visible_even_with_a_clean_policy() {
    let mut doc = scanned(good());
    doc["clean"] = json!(true);
    doc["signals"] = json!([]);
    doc["signals_read"] = Value::Null;
    let front = opening(&doc);
    assert!(front.contains("Check comparison unavailable"));
    assert!(!front.contains("No removed check seen"));
    assert!(!front.contains(r#"data-tone="green""#));
    doc["signals"] = json!({});
    doc["signals_read"] =
        json!({"functions":1,"gone":0,"ambiguous":0,"not_read":[],"decided_by_policy":0});
    assert!(opening(&doc).contains("Check comparison unavailable"));
}

#[test]
fn a_skipped_language_always_follows_the_scope_of_the_search() {
    let mut doc = scanned(good());
    doc["signals"] = json!([]);
    doc["signals_read"] = json!({"functions":3,"decided_by_policy":0,"gone":1,"ambiguous":1,
        "not_read":[{"path":"main.go","reason":"language"},{"reason":"test_file"},{"reason":"new_file"},{"reason":"parse_error"}]});
    for (field, value, expected) in [
        (
            "functions",
            3,
            "No removed check seen before a write in the 3 functions compared.",
        ),
        (
            "functions",
            0,
            "No changed function to compare for removed checks.",
        ),
        (
            "decided_by_policy",
            2,
            "2 changes at a check were left to your policy.",
        ),
        (
            "stopped",
            1,
            "The search for removed checks stopped at its limit.",
        ),
    ] {
        let mut case = doc.clone();
        if field == "stopped" {
            case["not_checked"] = json!({"signals":"limit"});
        } else {
            case["signals_read"][field] = json!(value);
        }
        let front = opening(&case);
        let after = front
            .split_once(expected)
            .unwrap_or_else(|| panic!("{expected}"))
            .1;
        assert!(after.contains("2 functions could not be compared. 3 changed files were not compared: 1 in another language, 1 that does not parse, 1 test file."));
        assert!(!front.contains(r#"data-tone="green""#));
        if value != 3 {
            assert!(!front.contains("No removed check seen"));
        }
    }
    doc["signals_read"]["not_read"] = json!([{"reason":"new_file"}]);
    assert!(!opening(&doc).contains("changed file was not compared"));
    doc["signals_read"]["not_read"] = json!([{"reason":"test_file"},{"reason":"test_file"},{"reason":"too_large"},
        {"reason":"skipped"},{"reason":"future"},{"reason":"parse_error"},{"reason":"parse_error"}]);
    assert!(opening(&doc).contains("7 changed files were not compared: 2 that do not parse, 1 too large, 1 generated or binary, 2 test files, 1 for another reason."));
}

#[test]
fn old_reports_names_only_and_full_reports_keep_distinct_evidence() {
    for original in [good(), graph()] {
        let mut doc = scanned(original);
        let before = plain(&doc);
        let board = before
            .split_once("<main ")
            .unwrap()
            .1
            .split_once("<dialog")
            .unwrap()
            .0;
        assert!(!board.contains(r#"class="preview""#));
        assert!(!board.contains("removed check") && !board.contains("compared for removed"));
        doc["signals_read"] = json!({"functions":3,"gone":1,"ambiguous":1,"decided_by_policy":0,"not_read":[{"reason":"language"}]});
        assert_eq!(plain(&doc), before);
        if let Some(edge) = doc["graph"]["edges"].get_mut(0) {
            edge["names"] = json!(["write"]);
            let names = plain(&doc);
            assert!(names.contains("Imports</span><bdi>write</bdi>"));
            assert!(!names.contains(r#"class="edit removed""#));
            assert_eq!(opening(&doc), opening(&scanned(graph())));
        }
        let symbol = &mut doc["graph"]["nodes"][0]["symbols"][0];
        symbol["base_end_line"] = json!(1);
        symbol["head_end_line"] = json!(1);
        assert!(plain(&doc).contains("−1</span>before"));
        assert!(!opening(&doc).contains("No removed check seen"));
        doc["signals"] = json!([]);
        let full = plain(&doc);
        assert!(full.contains("No removed check seen before a write in the 3 functions compared. 2 functions could not be compared. 1 changed file was not compared: 1 in another language."));
        assert!(full.contains("−1</span>before") && full.contains("+1</span>after"));
    }
}

#[test]
fn missing_policy_alone_is_gray_with_and_without_a_signal() {
    let mut doc = scanned(good());
    doc["diff"] = Value::Null;
    doc["not_checked"] = json!({});
    doc["guard"] = json!([]);
    doc["clean"] = json!(false);
    for signals in [
        None,
        Some(json!([])),
        Some(
            json!([{"kind":"check_removed","path":"src/a.ts","at":"src/a.ts:1","function":"write","text":"Inspect the write"}]),
        ),
    ] {
        let mut case = doc.clone();
        if let Some(rows) = signals {
            case["signals"] = rows;
            case["signals_read"] =
                json!({"functions":1,"decided_by_policy":0,"ambiguous":0,"gone":0,"not_read":[]});
        }
        let front = opening(&case);
        assert!(front.contains(r#"data-tone="gray"><dt>Permission rules</dt><dd>No policy</dd>"#));
        assert!(front.contains(r#"data-tone="gray"><dt>What veryn could not tell</dt><dd>No policy to check against</dd>"#));
        assert!(!front.contains("Check incomplete") && !front.contains(r#"data-tone="green""#));
        assert!(!plain(&case).contains("0 unresolved entries"));
        for (path, value) in [
            ("/unknown", json!(1)),
            ("/skipped", json!(1)),
            ("/ambiguous", json!(1)),
            ("/not_checked", json!({"signals":"limit"})),
            ("/already_unmatched", json!(1)),
            ("/issues", json!([{"kind":"http"}])),
            ("/rollout_status", json!("unknown")),
            ("/graph/counts/files_skipped", json!(1)),
            ("/importers_incomplete", json!(true)),
            ("/graph/nodes/0/symbols_state", json!("partial")),
            ("/graph/nodes/0/hunks_state", json!("cut")),
            ("/http/base/coverage/not_scanned", json!({"unknown":1})),
        ] {
            let mut other = case.clone();
            *other.pointer_mut(path).unwrap() = value;
            let front = opening(&other);
            assert!(!front.contains("No policy to check against"), "{path}");
            assert!(front.contains("Check incomplete"), "{path}");
            assert!(!front.contains(r#"data-tone="green""#), "{path}");
        }
        if case.get("signals").is_some() {
            case["signals_read"]["not_read"] = json!([{"reason":"language"}]);
            assert!(opening(&case).contains("Check incomplete"));
        }
    }
    doc["unknown"] = json!(2);
    assert!(plain(&doc).contains("2 unresolved entries"));
    doc["unknown"] = json!(0);
    doc["graph"]["unknown"] = json!([{"path":"entry.ts","reason":"unknown"}]);
    assert!(plain(&doc).contains("Counts disagree"));
    doc["graph"]["unknown"] = Value::Null;
    assert!(plain(&doc).contains("Graph entries not recorded."));
}

// The declaration body can be identical when an attribute or middleware
// disappears. The producer still knows which unit it was checking.
fn signal_without_symbol(language: &str, unit: &str, removed: &str) {
    let mut doc = scanned(good());
    doc["diff"] = Value::Null;
    doc["clean"] = json!(false);
    let path = if language == "python" {
        "src/example.py"
    } else {
        "src/example.ts"
    };
    let n = &mut doc["graph"]["nodes"][0];
    n["path"] = json!(path);
    n["id"] = json!(path);
    n["language"] = json!(language);
    n["symbols"] = json!([]);
    n["hunks"] = json!([{"base_start":3,"head_start":3,"base_lines":3,"head_lines":2,
        "lines":[format!("-{removed}"), " unchanged", "-other edit", "+unrelated"]}]);
    doc["signals"] = json!([{"kind":"check_removed","at":format!("{path}:3"),
        "path":path,"function":unit,"check":{"side":"base","line":3},
        "write":{"side":"head","line":3},"text":"Review the recorded change"}]);
    let html = plain(&doc);
    let board = html
        .split_once(r#"<div class="board""#)
        .unwrap()
        .1
        .split_once("<dialog")
        .unwrap()
        .0;
    assert!(board.contains(r#"class="declaration signal-unit" data-unit="0""#));
    assert!(board.contains(&format!("<bdi>{}</bdi>", unit.replace('"', "&quot;"))));
    assert!(board.contains(&format!("−3</span>{removed}")));
    assert!(board.contains(
        r#"class="review-reason" data-file="n0" data-unit="0">Review the recorded change"#
    ));
    assert!(board.contains(r#"data-tone="red""#));
    let file = board.split_once("Other changes in this file").unwrap().1;
    assert!(file.contains("−5</span>other edit") && file.contains("+4</span>unrelated"));
    assert!(!board.contains("0 functions") && !board.contains("No function changed"));
}

#[test]
fn removed_python_decorator_has_a_signal_row() {
    signal_without_symbol("python", "make_report", "@login_required");
}

#[test]
fn removed_class_decorator_has_a_signal_row() {
    signal_without_symbol("typescript", "Reports", "@UseGuards(AdminGuard)");
}

#[test]
fn removed_route_middleware_has_a_signal_row() {
    signal_without_symbol("typescript", r#"app.post("/reports")"#, "requireAdmin,");
}

#[test]
fn changed_route_callback_has_a_signal_row() {
    signal_without_symbol(
        "typescript",
        r#"app.post("/reports")"#,
        "requireAdmin(user);",
    );
}

fn prior_findings(locations: &[&str]) -> Value {
    let mut doc = scanned(good());
    doc["clean"] = json!(false);
    let entry = &doc["diff"]["entries"][0];
    let entries = locations
        .iter()
        .enumerate()
        .map(|(i, at)| {
            let mut row = entry.clone();
            row["id"] = json!(format!("old-{i}"));
            for side in ["base", "head"] {
                row[side]["state"] = json!("StaticCandidate");
                row[side]["at"] = json!(at);
            }
            row
        })
        .collect::<Vec<_>>();
    doc["diff"]["entries"] = json!(entries);
    doc["not_judged"] = json!(
        locations
            .iter()
            .enumerate()
            .map(|(i, at)| json!({"id":format!("old-{i}"),"at":at}))
            .collect::<Vec<_>>()
    );
    doc
}

#[test]
fn an_answer_removes_only_the_qualification_on_the_prior_finding() {
    let mut doc = prior_findings(&["src/a.ts:1:2"]);
    doc["signals_read"] = json!({"answered":["src/a.ts:1:2"]});
    doc["signals"] = json!([{"kind":"check_removed","at":"src/a.ts:1","path":"src/a.ts","function":"write","text":"Review this write"}]);
    let front = opening(&doc);
    assert!(front.contains("1 permission check already looked missing before this change</strong> <code>src/a.ts:1:2</code>"));
    assert!(!front.contains("veryn cannot say if the change made it worse"));
    assert!(front.contains("Check incomplete"));
    assert!(!front.contains(r#"data-tone="green""#));
}

#[test]
fn one_unanswered_location_keeps_the_prior_finding_note() {
    let mut doc = prior_findings(&["src/a.ts:1:2", "src/a.ts:1:3"]);
    doc["signals_read"] = json!({"answered":["src/a.ts:1:2","src/b.ts:1:3"]});
    let front = opening(&doc);
    assert!(front.contains("2 permission checks already looked missing before this change, veryn cannot say if the change made it worse"));
    doc["signals_read"]["answered"] = json!(["src/a.ts:1:2", "src/a.ts:1:3"]);
    assert!(!opening(&doc).contains("veryn cannot say if the change made it worse"));
}

#[test]
fn absent_answers_preserve_the_earlier_report_byte_for_byte() {
    let mut doc = prior_findings(&["src/a.ts:1:2"]);
    let original = plain(&doc);
    assert!(original.contains("1 permission check already looked missing before this change, veryn cannot say if the change made it worse"));
    for read in [
        json!({}),
        json!({"answered":[]}),
        json!({"answered":null}),
        json!({"answered":[null,"","src/a.ts:1","src/a.ts:2:2"]}),
    ] {
        doc["signals_read"] = read;
        assert_eq!(plain(&doc), original);
    }
}

#[test]
fn both_sides_of_an_edit_show_direction_controls_without_reordering_code() {
    let mut doc = scanned(good());
    let node = &mut doc["graph"]["nodes"][0];
    node["symbols"][0]["base_end_line"] = json!(1);
    node["symbols"][0]["head_end_line"] = json!(1);
    for ch in [
        '\u{061c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}',
        '\u{202e}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
    ] {
        doc["graph"]["nodes"][0]["hunks"][0]["lines"] =
            json!([format!("-left{ch}right < x"), format!("+a{ch}b && c")]);
        let html = plain(&doc);
        let board = html
            .split_once(r#"<div class="board""#)
            .unwrap()
            .1
            .split_once("<dialog")
            .unwrap()
            .0;
        assert!(!board.contains(ch));
        let mark = format!("⟦U+{:04X}⟧", u32::from(ch));
        assert!(board.contains(&format!("−1</span>left{mark}right &lt; x")));
        assert!(board.contains(&format!("+1</span>a{mark}b &amp;&amp; c")));
    }
}
