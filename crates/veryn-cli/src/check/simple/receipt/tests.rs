use super::*;
use serde_json::json;

fn sample() -> Value {
    let side = json!({"policy_present":true,"complete":true,"incomplete":[]});
    let proof = json!({"state":"EstablishedUnderModel"});
    json!({
        "base":{"label":"main"},"git_changes":[],"guard":[],
        "http":{"base":{"coverage":{"not_scanned":{}}},"head":{"coverage":{"not_scanned":{}}}},
        "rpc":{"base":{"coverage":{"not_scanned":{}}},"head":{"coverage":{"not_scanned":{}}}},
        "graph":{"counts":{"files_changed":4,"imports_unknown":0,"files_imports_not_read":0},"nodes":[],"edges":[]},
        "diff":{"complete":true,"policy_changed":false,"comparable":true,"base":side,"head":side,
            "entries":[{"class":"unchanged","attention":false,"base":proof,"head":proof}]},
        "impacted":7,"issues":[],"not_checked":{},"clean":true,
        "importers_incomplete":false,"unknown":0,"ambiguous":0,"skipped":0
    })
}

fn show(v: &Value) -> String {
    render(v, Some("map  .git/veryn/map.html   (veryn open)".into()))
}

#[test]
fn only_the_same_established_check_on_both_sides_counts() {
    let mut v = sample();
    v["issues"] = json!([{"kind":"http","at":"api.ts:1"}]);
    v["clean"] = json!(false);
    assert!(show(&v).contains("1 permission check still in place"));
    for field in [
        "/diff/entries/0/head/state",
        "/diff/entries/0/base/state",
        "/diff/entries/0/class",
    ] {
        let mut changed = v.clone();
        *changed.pointer_mut(field).unwrap() = json!("Unknown");
        assert!(!show(&changed).contains("still in place"), "{field}");
    }
    let mut both = v;
    both["diff"]["entries"][0]["base"]["state"] = json!("Unknown");
    both["diff"]["entries"][0]["head"]["state"] = json!("Unknown");
    assert!(!show(&both).contains("still in place"));
}

#[test]
fn changed_or_incomparable_policy_never_claims_a_retained_check() {
    for (key, value) in [("policy_changed", true), ("comparable", false)] {
        let mut v = sample();
        v["issues"] = json!([{"kind":"policy","at":""}]);
        v["diff"][key] = json!(value);
        let out = show(&v);
        assert!(
            out.contains("needs a look")
                && !out.contains("still in place")
                && !out.contains("\"\""),
            "{out}"
        );
    }
}

#[test]
fn no_policy_is_explicit_even_without_issues() {
    let mut v = sample();
    v["diff"] = Value::Null;
    let out = show(&v);
    assert!(
        out.contains("permission checks were not checked, there is no policy"),
        "{out}"
    );
    assert!(!out.contains("still in place") && !out.contains("nothing to flag"));
}

#[test]
fn stops_and_missing_stages_never_say_nothing_to_flag() {
    let mut t = sample();
    t["timeout_stage"] = json!("rpc");
    let timed = show(&t);
    assert!(
        !timed.contains("nothing to flag") && timed.contains("time limit"),
        "{timed}"
    );
    let mut gap = sample();
    gap["not_checked"] = json!({"http":"limit"});
    assert!(show(&gap).contains("routes not checked") && !show(&gap).contains("nothing to flag"));
    gap["not_checked"] = json!({});
    gap["graph"] = Value::Null;
    assert!(!show(&gap).contains("nothing to flag"));
}

#[test]
fn incomplete_with_zero_counters_is_not_reported_as_clean() {
    let mut v = sample();
    assert_eq!(
        show(&v),
        "veryn. 4 files changed on this branch, nothing to flag in what was checked"
    );
    v["clean"] = json!(false);
    assert!(show(&v).contains("not everything could be checked"));
    v["unknown"] = json!(2);
    v["ambiguous"] = json!(1);
    v["skipped"] = json!(4);
    assert_eq!(
        show(&v),
        "veryn. 4 files changed on this branch, nothing to flag in what was checked (7 open points)"
    );
}

#[test]
fn incomplete_importers_are_a_lower_bound() {
    let mut v = sample();
    v["importers_incomplete"] = json!(true);
    assert!(show(&v).contains("at least 7 files depend on them"));
}

#[test]
fn existing_findings_stay_visible_even_when_a_document_is_clean() {
    for state in [
        "StaticCandidate",
        "ReproducedRegression",
        "ReproducedViolation",
    ] {
        let mut v = sample();
        let side = json!({"state":state,"at":"a.ts:9"});
        v["diff"]["entries"][0]["head"] = side.clone();
        v["diff"]["entries"][0]["base"] = side;
        let out = show(&v);
        assert!(
            out.contains("already looked missing")
                && out.contains("a.ts:9")
                && !out.contains("nothing to flag"),
            "{out}"
        );
    }
    let mut v = sample();
    v["already_unmatched"] = json!(1);
    assert!(show(&v).contains("1 call had no matching route"));
}

/// Writes that looked missing on both sides, judged or `open`.
fn with_old_findings(total: usize, open: bool) -> Value {
    let mut v = sample();
    let entry = |i: usize| {
        let side = json!({"state":"StaticCandidate","at":format!("a{i}.ts:9:3")});
        json!({"id":i,"class":"unchanged","attention":false,"base":side,"head":side})
    };
    v["diff"]["entries"] = (0..total).map(entry).collect();
    if open {
        v["clean"] = json!(false);
        v["not_judged"] = (0..total).map(|i| json!({"id":i})).collect();
    }
    v
}

#[test]
fn an_old_finding_that_is_not_judged_is_a_question() {
    let title = "veryn. 4 files changed on this branch, 7 files depend on them";
    let map = "  map  .git/veryn/map.html   (veryn open)";
    let old = "already looked missing before this change";
    let worse = "veryn cannot say if the change made it worse \"a0.ts:9:3\"";
    for (n, checks) in [(1, "1 permission check"), (2, "2 permission checks")] {
        assert_eq!(
            show(&with_old_findings(n, false)),
            format!("{title}\n  ! {checks} {old} \"a0.ts:9:3\" (veryn why)\n{map}")
        );
        let question = format!("  ? {checks} {old}, {worse}");
        let mut v = with_old_findings(n, true);
        assert_eq!(show(&v), format!("{title}\n{question} (veryn why)\n{map}"));
        // It never hides behind the short line for open points, and they stay visible.
        let more = ", not everything could be checked";
        v["diff"]["complete"] = json!(false);
        assert_eq!(
            show(&v),
            format!("{title}\n{question}{more} (veryn why)\n{map}")
        );
        v["diff"]["complete"] = json!(true);
        v["unknown"] = json!(1);
        assert_eq!(
            show(&v),
            format!("{title}\n{question}{more}, 1 open point (veryn why)\n{map}")
        );
        // Nor is it dropped beside a warning of its own.
        v["already_unmatched"] = json!(1);
        let out = show(&v);
        assert!(
            out.contains("\n  ! 1 call had no") && out.contains(&question),
            "{out}"
        );
    }
    // No finding stood there before, so veryn cannot say since when the check is missing.
    let mut v = with_old_findings(1, true);
    v["diff"]["entries"][0]["base"]["state"] = json!("Conflict");
    let since = "! 1 permission check looks missing, veryn cannot say since when \"a0.ts:9:3\"";
    assert_eq!(
        show(&v),
        format!(
            "{title}\n  {since} (veryn why)\n  ? not everything could be checked (veryn why)\n{map}"
        )
    );
}

#[test]
fn why_gives_one_reason_for_all_findings_that_are_not_judged() {
    let reason = "veryn notices a lost check only where it confirmed one before the change.";
    let old = "Permission check already looked missing before this change";
    let worse = "veryn cannot say if the change made it worse";
    for n in [1, 3] {
        let out = why(&with_old_findings(n, false));
        assert_eq!(out.matches(&format!("\n! {old} \"a")).count(), n, "{out}");
        assert!(!out.contains(reason) && !out.contains(worse), "{out}");
        let out = why(&with_old_findings(n, true));
        assert_eq!(
            out.matches(&format!("\n? {old}, {worse} \"a")).count(),
            n,
            "{out}"
        );
        assert_eq!(out.matches(&format!("\n{reason}\n")).count(), 1, "{out}");
    }
}

#[test]
fn five_lines_keep_every_warning_even_with_a_hostile_path() {
    let mut v = sample();
    v["clean"] = json!(false);
    v["issues"] = json!([{"kind":"lost","at":"a\n\r\u{2028}\u{202e}\x1b.ts:4"},{"kind":"http","at":"second"}]);
    v["diff"]["entries"]
        .as_array_mut()
        .unwrap()
        .push(json!({"attention":false,"base":{"state":"StaticCandidate"},"head":{"state":"StaticCandidate","at":"x.ts:7"}}));
    v["diff"]["entries"]
        .as_array_mut()
        .unwrap()
        .push(json!({"class":"lost","attention":true,"head":{"state":"StaticCandidate"}}));
    v["importers_incomplete"] = json!(true);
    v["already_unmatched"] = json!(2);
    v["timeout_stage"] = json!("rpc");
    v["not_checked"] = json!({"rpc":"limit"});
    v["skipped"] = json!(1);
    v["unknown"] = json!(2);
    for policy in [true, false] {
        if !policy {
            v["diff"]["head"]["policy_present"] = json!(false);
        }
        let out = show(&v);
        assert_eq!(out.lines().count(), 5, "{out}");
        let mut open = v.clone();
        open["not_judged"] = json!([{"id":"b3:1"}]);
        let out_open = show(&open);
        assert_eq!(out_open.lines().count(), 5, "{out_open}");
        for part in [
            "a.ts:4",
            "made it worse \"x.ts:7\"",
            "2 calls",
            "time limit",
            "3 open points",
        ] {
            assert!(out_open.contains(part), "{part}: {out_open}");
        }
        for part in [
            "at least 7",
            "a.ts:4",
            "no longer holds",
            "and 1 more",
            "already looked missing",
            "x.ts:7",
            "2 calls",
            "time limit",
            "calls between services",
            "3 open points",
            "veryn open",
        ] {
            assert!(out.contains(part), "{part} in {out}");
        }
        assert_eq!(out.contains("new version has no policy"), !policy);
        assert!(!out.contains("still in place") && !out.contains("was removed"));
        assert!(
            !out.chars()
                .any(|c| c != '\n' && crate::summary::is_hidden(c))
        );
    }
}

#[test]
fn map_failure_preserves_result_and_no_base_and_parser_errors_are_short() {
    let mut v = sample();
    assert!(
        render(&v, Some("map could not be written".into()))
            .contains("nothing to flag in what was checked, map could not be written")
    );
    for reason in ["no base found, name one", "parse_error"] {
        v["not_checked"] = json!({"snapshot":reason});
        assert_eq!(show(&v).lines().count(), 1);
        assert!(show(&v).contains("? "));
        assert!(!show(&v).contains("nothing to flag"));
    }
}

#[test]
fn failed_comparison_is_not_a_missing_policy() {
    let mut v = sample();
    v["diff"] = Value::Null;
    v["not_checked"] = json!({"diff":"analysis failed"});
    v["clean"] = json!(false);
    let out = show(&v);
    assert!(
        out.contains("permissions not compared")
            && !out.contains("no policy")
            && !out.contains("nothing to flag"),
        "{out}"
    );
}

#[test]
fn five_lines_include_both_missing_policy_and_a_stopped_service_scan() {
    let mut v = sample();
    v["diff"] = Value::Null;
    v["timeout_stage"] = json!("http");
    v["not_checked"] = json!({"http":"limit","rpc":"limit"});
    v["already_unmatched"] = json!(2);
    v["issues"] = json!([{"kind":"http","at":"x.ts:1"},{"kind":"topic","at":"y.ts:1"}]);
    v["unknown"] = json!(3);
    let out = show(&v);
    assert_eq!(out.lines().count(), 5);
    assert!(out.contains("time limit, permission checks were not checked, there is no policy"));
    assert!(out.contains("2 calls") && out.contains("and 1 more") && out.contains("3 open points"));
}

#[test]
fn lost_to_unknown_is_not_a_missing_check() {
    let mut v = sample();
    v["issues"] = json!([{"kind":"lost","at":"a.ts:9"}]);
    v["clean"] = json!(false);
    for state in [
        "Unknown",
        "Unresolved",
        "Conflict",
        "StaticCandidate",
        "ReproducedViolation",
        "ReproducedRegression",
    ] {
        v["diff"]["entries"][0] = json!({"class":"lost","attention":true,"base":{"state":"EstablishedUnderModel"},"head":{"state":state,"at":"a.ts:9"}});
        let known = matches!(
            state,
            "StaticCandidate" | "ReproducedViolation" | "ReproducedRegression"
        );
        for out in [show(&v), why(&v)] {
            assert_eq!(out.contains("no longer holds"), known, "{out}");
            assert_eq!(out.contains("can no longer confirm"), !known, "{out}");
            assert!(!out.contains("was removed"));
        }
    }
}

#[test]
fn unresolved_base_cannot_date_a_finding() {
    let mut v = sample();
    for state in ["Unknown", "Unresolved", "Conflict"] {
        v["diff"]["entries"][0] = json!({"class":"changed","attention":false,"base":{"state":state},"head":{"state":"StaticCandidate","at":"x.ts:3"}});
        for text in [show(&v), why(&v)] {
            assert!(
                text.contains("cannot say since when") && text.contains("x.ts:3"),
                "{text}"
            );
            assert!(!text.contains("before this change") && !text.contains("nothing to flag"));
        }
    }
}

#[test]
fn a_stopped_graph_never_claims_zero_dependents() {
    use crate::check::{Evidence, git::Pair};
    for n in [0, 2] {
        let pair = Pair {
            base: Default::default(),
            head: Default::default(),
            label: "HEAD".into(),
            commit: None,
            head_commit: None,
            empty_comparison_has_parent: None,
            git_directory: true,
            guards: vec![],
            folders: false,
            changes: Some(
                (0..n)
                    .map(|i| (std::path::PathBuf::from(format!("f{i}.ts")), "M".into()))
                    .collect(),
            ),
        };
        let doc = Evidence {
            pair: Some(std::sync::Arc::new(pair)),
            ..Evidence::default()
        }
        .finish("working tree", Some("graph"));
        let out = show(&doc);
        assert!(
            !out.contains("0 files") && !out.contains("nothing to flag"),
            "{out}"
        );
        assert!(
            out.contains("file dependencies not checked") && out.contains("time limit"),
            "{out}"
        );
        assert_eq!(
            out.contains("at least 2 files changed since your last commit"),
            n == 2
        );
    }
}

#[test]
fn why_groups_repeated_reasons_but_never_shortens_issues_or_findings() {
    let mut v = sample();
    for i in 0..6 {
        let at = format!("p{i}.ts:2");
        v["issues"]
            .as_array_mut()
            .unwrap()
            .push(json!({"kind":"http","at":at,"hint":"review this call"}));
        v["diff"]["entries"].as_array_mut().unwrap().push(json!({"base":{"state":"StaticCandidate"},"head":{"state":"StaticCandidate","at":at},"attention":false}));
    }
    let rows = (0..1000)
        .map(|i| json!({"path":format!("f{i}.ts"),"reason":"unreadable"}))
        .collect::<Vec<_>>();
    v["graph"]["unknown"] = json!(rows);
    v["guard"] = json!(rows);
    v["not_checked"] = json!({"rpc":"limit"});
    let out = why(&v);
    assert_eq!(out.matches("unreadable (1000)").count(), 2);
    assert_eq!(out.matches("f2.ts").count(), 2);
    assert!(!out.contains("f3.ts"));
    assert_eq!(out.matches("review this call").count(), 6);
    assert_eq!(out.matches("already looked missing").count(), 6);
    assert!(out.contains("rpc  limit") && out.ends_with("all of them: veryn --json"));
}

#[test]
fn prior_findings_never_hide_an_incomplete_comparison() {
    // The relevant fields of a real comparison with no counted open points.
    let mut v = sample();
    v["graph"]["counts"]["files_changed"] = json!(1);
    v["impacted"] = json!(0);
    let finding = json!({"state":"StaticCandidate","at":"src/workspace.ts:6:9","missing":["no derivation for ws#0.id@0"]});
    v["diff"]["entries"] =
        json!([{"class":"unchanged","attention":false,"base":finding,"head":finding}]);
    assert!(!show(&v).contains("? "));
    v["clean"] = json!(false);
    v["diff"]["complete"] = json!(false);
    for side in ["base", "head"] {
        v["diff"][side]["complete"] = json!(false);
        v["diff"][side]["incomplete"] = json!([
            "enumeration_incomplete",
            "file_causes",
            "file_enumeration_incomplete",
            "files_not_indexed",
            "lower_bound"
        ]);
    }
    for issues in [json!([]), json!([{"kind":"http","at":"a.ts:9"}])] {
        v["issues"] = issues;
        let out = show(&v);
        assert!(
            out.contains("already looked missing")
                && out.contains("? not everything could be checked"),
            "{out}"
        );
        assert_eq!(out.contains("needs a look"), !rows(&v["issues"]).is_empty());
        assert!(out.lines().count() <= 5);
    }
}

#[test]
fn any_incomplete_side_is_visible_beside_an_issue() {
    let mut v = sample();
    v["clean"] = json!(false);
    v["issues"] = json!([{"kind":"http","at":"a.ts:9"}]);
    assert!(!show(&v).contains("? "));
    for path in [
        "/diff/complete",
        "/diff/base/complete",
        "/diff/head/complete",
    ] {
        for value in [json!(false), Value::Null] {
            let mut changed = v.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert!(
                show(&changed).contains("? not everything could be checked"),
                "{path}"
            );
        }
    }
}

#[test]
fn an_existing_unmatched_call_can_be_incomplete_with_no_open_points() {
    let mut v = sample();
    v["already_unmatched"] = json!(1);
    v["clean"] = json!(false);
    let out = show(&v);
    assert!(
        out.contains("1 call had no matching route")
            && out.contains("? not everything could be checked"),
        "{out}"
    );
}

#[test]
fn no_changes_keeps_the_open_point_count() {
    let mut v = sample();
    v["graph"]["counts"]["files_changed"] = json!(0);
    v["clean"] = json!(false);
    v["unknown"] = json!(1);
    assert_eq!(show(&v), "veryn. no changes on this branch (1 open point)");
}

#[test]
fn why_explains_each_source_once_and_groups_repeated_notes() {
    let mut v = sample();
    v["diff"]["base"]["syntax_sinks"] = json!(1);
    v["diff"]["head"]["unanalyzed_sink_sites"] = json!(1);
    v["diff"]["entries"][0]["head"] = json!({"state":"Unknown","causes":["first","second"],"at":"w.ts:1","missing":["same","same"]});
    v["http"]["base"] = json!({"route":[{"status":"unknown","at":"a.ts:1"},{"status":"static","at":"ok.ts:1"}],
        "link":[{"status":"ambiguous","client":"c.ts:2"},{"status":"ambiguous","client":"c.ts:2"}],
        "coverage":{"not_scanned":{"ruby":1}}});
    v["rpc"]["base"] = json!({"producer":[{"status":"dynamic","at":"d.ts:3"}],
        "link":[{"status":"ambiguous","kind":"topic","from":"e.ts:4"}],
        "coverage":{"not_scanned":{"ruby":2}}});
    v["graph"]["unknown"] = json!([{"path":"f.ts","reason":"unresolved"}]);
    v["guard"] = json!([{"path":"g.ts","reason":"symlink"}]);
    v["unknown"] = json!(6);
    v["ambiguous"] = json!(2);
    v["skipped"] = json!(3);
    let out = why(&v);
    for phrase in [
        "base  possible writes (1)",
        "head  writes not analyzed (1)",
        "base  HTTP route (1)",
        "base  RPC producer (1)",
        "base  ambiguous HTTP links (1)",
        "base  ambiguous RPC links (1)",
        "base  not scanned: ruby (2)",
        "head  same (2)",
        "a.ts:1",
        "c.ts:2",
        "d.ts:3",
        "e.ts:4",
        "f.ts",
        "g.ts",
        "w.ts:1",
    ] {
        assert!(out.contains(phrase), "{phrase}: {out}");
    }
    assert!(
        !out.contains("other (") && !out.contains("ok.ts:1"),
        "{out}"
    );
    v["unknown"] = json!(7);
    assert!(why(&v).contains("other (1), see veryn --json"));
}

#[test]
fn no_changes_keeps_each_fact_on_its_own_line() {
    let mut v = sample();
    v["graph"]["counts"]["files_changed"] = json!(0);
    assert_eq!(show(&v), "veryn. no changes on this branch");
    v["clean"] = json!(false);
    v["diff"]["complete"] = json!(false);
    assert_eq!(
        show(&v).lines().collect::<Vec<_>>(),
        [
            "veryn. no changes on this branch",
            "  ✓ 1 permission check still in place",
            "  ? not everything could be checked (veryn why)",
            "  map  .git/veryn/map.html   (veryn open)",
        ]
    );
}

#[test]
fn the_title_names_the_comparison_even_when_there_is_only_one_line() {
    for (label, suffix) in [
        ("HEAD", "since your last commit"),
        ("main", "on this branch"),
        ("origin/HEAD", "on this branch"),
        ("common ancestor with main", "on this branch"),
    ] {
        let mut v = sample();
        v["base"]["label"] = json!(label);
        assert_eq!(
            show(&v),
            format!("veryn. 4 files changed {suffix}, nothing to flag in what was checked")
        );
        v["graph"]["counts"]["files_changed"] = json!(1);
        v["clean"] = json!(false);
        assert!(show(&v).starts_with(&format!("veryn. 1 file changed {suffix}, ")));
        v["git_changes"] = json!([{"path":"a.ts"}]);
        v["timeout_stage"] = json!("graph");
        assert!(show(&v).starts_with(&format!("veryn. at least 1 file changed {suffix}\n")));
    }
}

#[test]
fn the_dependent_count_distinguishes_zero_from_unknown() {
    for (changed, subject, object) in [(1, "1 file", "it"), (2, "2 files", "them")] {
        for (n, partial, words) in [
            (0, false, "no file found that depends on"),
            (0, true, "could not tell which files depend on"),
            (1, false, "1 file depends on"),
            (1, true, "at least 1 file depends on"),
            (2, false, "2 files depend on"),
            (2, true, "at least 2 files depend on"),
        ] {
            let mut v = sample();
            v["graph"]["counts"]["files_changed"] = json!(changed);
            v["impacted"] = json!(n);
            v["importers_incomplete"] = json!(partial);
            v["clean"] = json!(false);
            v["diff"] = Value::Null;
            let out = show(&v);
            assert_eq!(
                out.lines().next().unwrap(),
                format!("veryn. {subject} changed on this branch, {words} {object}")
            );
        }
    }
}

#[test]
fn unread_importers_can_be_outside_the_graph_counts() {
    let mut v = sample();
    v["clean"] = json!(false);
    v["skipped"] = json!(2);
    v["http"]["head"]["coverage"]["not_scanned"]["vue"] = json!(1);
    assert_eq!(
        show(&v),
        "veryn. 4 files changed on this branch, nothing to flag in what was checked (2 open points)"
    );
    v["http"]["head"]["coverage"]["not_scanned"] = json!({});
    v["diff"] = Value::Null;
    let mut undocumented = v.clone();
    undocumented["http"] = Value::Null;
    undocumented["rpc"] = Value::Null;
    assert!(show(&undocumented).contains("at least 7 files depend on them"));
    for key in ["imports_unknown", "files_imports_not_read"] {
        let mut gap = v.clone();
        gap["graph"]["counts"][key] = json!(1);
        assert!(
            show(&gap).contains("at least 7 files depend on them"),
            "{key}"
        );
    }
    for scan in ["http", "rpc"] {
        for side in ["base", "head"] {
            for lang in ["vue", "svelte", "astro", "sql"] {
                let mut gap = v.clone();
                gap[scan][side]["coverage"]["not_scanned"][lang] = json!(1);
                assert_eq!(
                    show(&gap).contains("at least 7 files depend on them"),
                    lang != "sql",
                    "{scan} {side} {lang}"
                );
            }
        }
    }
    for (reason, path, partial) in [
        ("generated", "views/Page.vue", true),
        ("minified", "views/app.min.svelte", true),
        ("excluded_dir", "dist/a.astro", true),
        ("binary", "logo.png", false),
        ("lockfile", "yarn.lock", false),
    ] {
        v["guard"] = json!([{"path":path,"reason":reason}]);
        assert_eq!(
            show(&v).contains("at least 7 files depend on them"),
            partial,
            "{path}"
        );
    }
}

#[test]
fn no_changes_requires_an_empty_git_list_and_an_empty_graph() {
    let mut v = sample();
    v["base"]["label"] = json!("HEAD");
    v["graph"]["counts"]["files_changed"] = json!(0);
    for clean in [true, false] {
        v["clean"] = json!(clean);
        v["git_changes"] = json!([]);
        assert!(show(&v).starts_with("veryn. no changes since your last commit"));
        v["guard"] = json!([{"path":"package-lock.json","reason":"too_large"}]);
        v["git_changes"] = json!([{"path":"package-lock.json","status":"M"}]);
        let out = show(&v);
        assert!(
            out.starts_with("veryn. 1 file changed since your last commit, not read"),
            "{out}"
        );
        assert!(!out.contains("nothing to flag"));
        v["git_changes"] = json!([{"path":"package-lock.json"},{"path":"run.sh"}]);
        assert!(show(&v).starts_with("veryn. 2 files changed since your last commit, not read"));
        v["git_changes"] = Value::Null;
        assert!(!show(&v).contains("no changes"));
        assert!(!show(&v).contains("0 files"));
    }
}

#[test]
fn deleted_imports_require_matching_evidence() {
    let mut v = sample();
    v["clean"] = json!(false);
    v["unknown"] = json!(1);
    v["graph"]["counts"]["imports_unknown"] = json!(1);
    v["graph"]["nodes"] = json!([
        {"id":"a","path":"old.ts","change":"deleted"},
        {"id":"b","path":"src/use.ts","change":"none"}
    ]);
    v["graph"]["edges"] = json!([{"from":"b","to":"a","kind":"import","side":"base","line":1}]);
    v["graph"]["unknown"] =
        json!([{"path":"b","line":1,"side":"head","reason":"unresolved_import"}]);
    let warning = "1 file still imports a deleted or moved file \"src/use.ts:1\" (veryn why)";
    let out = show(&v);
    assert!(
        out.contains(warning) && !out.contains("nothing to flag"),
        "{out}"
    );
    assert!(why(&v).contains("src/use.ts:1"));
    for (key, val) in [
        ("/graph/nodes/0/change", json!("modified")),
        ("/graph/nodes/1/change", json!("modified")),
        ("/graph/edges/0/to", json!("b")),
        ("/graph/edges/0/side", json!("both")),
        ("/graph/unknown/0/side", json!("base")),
        ("/graph/unknown/0/reason", json!("dynamic_import")),
        ("/graph/unknown/0/path", json!("other")),
        ("/graph/unknown/0/line", json!(2)),
    ] {
        let mut other = v.clone();
        *other.pointer_mut(key).unwrap() = val;
        assert!(!show(&other).contains("still imports"), "{key}");
        assert!(!why(&other).contains("still imports"), "{key}");
    }
    v["issues"] = json!([{"kind":"lost","at":"a.ts:5"}]);
    v["diff"]["entries"] =
        json!([{"class":"lost","attention":true,"head":{"state":"StaticCandidate"}}]);
    v["already_unmatched"] = json!(1);
    let out = show(&v);
    assert_eq!(out.lines().count(), 5, "{out}");
    assert!(out.find("no longer holds").unwrap() < out.find(warning).unwrap());
    for word in [
        "1 call had no matching route",
        "? ",
        "1 open point",
        "veryn open",
    ] {
        assert!(out.contains(word), "{out}");
    }
}

#[test]
fn a_move_or_module_passage_needs_the_same_unresolved_line() {
    for (change, kind) in [("renamed", "import"), ("deleted", "passage")] {
        let mut v = sample();
        v["clean"] = json!(false);
        v["unknown"] = json!(1);
        v["graph"]["nodes"] = json!([
            {"id":"a","path":"new.ts","old_path":"old.ts","change":change},
            {"id":"b","path":"src/use.ts","change":"none"}
        ]);
        v["graph"]["edges"] = json!([{"from":"b","to":"a","kind":kind,"side":"base","line":4}]);
        for line in [3, 4] {
            v["graph"]["unknown"] =
                json!([{"path":"b","line":line,"side":"head","reason":"unresolved_import"}]);
            for out in [show(&v), why(&v)] {
                assert_eq!(
                    out.contains(r#"still imports a deleted or moved file "src/use.ts:4""#),
                    line == 4,
                    "{out}"
                );
            }
        }
        v["graph"]["unknown"] = json!([]);
        assert!(!show(&v).contains("still imports"));
    }
}

#[test]
fn a_rename_counts_once_with_or_without_an_importer_edit() {
    for updated in [false, true] {
        let mut v = sample();
        let n = if updated { 2 } else { 1 };
        v["graph"]["counts"]["files_changed"] = json!(n);
        v["graph"]["nodes"] = json!([
            {"hop":0,"path":"src/new.ts","old_path":"src/old.ts","change":"renamed"},
            {"hop":if updated {0} else {1},"path":"src/uses.ts","change":if updated {"modified"} else {"none"}}
        ]);
        v["git_changes"] = json!([{"path":"src/old.ts","status":"D"}]);
        if updated {
            v["git_changes"]
                .as_array_mut()
                .unwrap()
                .push(json!({"path":"src/uses.ts","status":"M"}));
        }
        let title = if updated {
            "veryn. 2 files changed on this branch"
        } else {
            "veryn. 1 file changed on this branch"
        };
        let out = show(&v);
        assert_eq!(out, format!("{title}, nothing to flag in what was checked"));
        v["clean"] = json!(false);
        assert!(show(&v).starts_with(&format!(
            "{title}, 7 files depend on {}",
            if updated { "them" } else { "it" }
        )));
    }
}

#[test]
fn git_mode_changes_add_to_the_title_but_only_a_matching_guard_means_unread() {
    let mut v = sample();
    v["base"]["label"] = json!("HEAD");
    v["graph"]["counts"]["files_changed"] = json!(1);
    v["graph"]["nodes"] = json!([{"path":"a.ts","hop":0},{"path":"run.sh","hop":1}]);
    v["git_changes"] = json!([{"path":"run.sh","status":"M"},{"path":"a.ts","status":"M"}]);
    assert_eq!(
        show(&v),
        "veryn. 2 files changed since your last commit, nothing to flag in what was checked"
    );
    v["clean"] = json!(false);
    assert!(
        show(&v)
            .starts_with("veryn. 2 files changed since your last commit, 7 files depend on them")
    );
    v["graph"]["nodes"] = json!([]);
    v["graph"]["counts"]["files_changed"] = json!(0);
    v["git_changes"] = json!([{"path":"run.sh","status":"M"}]);
    v["guard"] = json!([{"path":"other.png","reason":"binary"}]);
    for clean in [false, true] {
        v["clean"] = json!(clean);
        let out = show(&v);
        assert!(
            out.starts_with(
                "veryn. 1 file changed since your last commit, no change of text found"
            ),
            "{out}"
        );
        assert!(
            !out.contains("not read") && !out.contains("nothing to flag"),
            "{out}"
        );
    }
    v["guard"] = json!([{"path":"run.sh","reason":"not_compared"}]);
    assert!(show(&v).starts_with("veryn. 1 file changed since your last commit, not read"));
}

#[test]
fn a_capped_graph_does_not_count_omitted_paths_twice() {
    let mut v = sample();
    let limit = veryn_lang::graph::MAX_CHANGED_FILES;
    let nodes: Vec<_> = (0..limit)
        .map(|i| json!({"path":format!("src/{i}.ts"),"hop":0}))
        .collect();
    v["graph"]["nodes"] = json!(nodes);
    v["graph"]["counts"]["files_changed"] = json!(limit);
    v["git_changes"] = json!([{"path":"src/0.ts"},{"path":"run.sh"}]);
    assert_eq!(
        show(&v),
        format!(
            "veryn. {} files changed on this branch, nothing to flag in what was checked",
            limit + 1
        )
    );
    v["graph"]["counts"]["files_changed"] = json!(limit + 1);
    v["graph"]["unknown"] = json!([{"path":"run.sh","reason":"limit","side":"both"}]);
    v["unknown"] = json!(1);
    v["clean"] = json!(false);
    let prefix = format!(
        "veryn. at least {} files changed on this branch, ",
        limit + 1
    );
    assert_eq!(
        show(&v),
        format!("{prefix}nothing to flag in what was checked (1 open point)")
    );
    v["diff"] = Value::Null;
    assert!(show(&v).starts_with(&prefix));
}

#[test]
fn an_empty_comparison_cannot_date_an_unmatched_call() {
    let mut doc = sample();
    doc["empty_comparison"] = json!(true);
    doc["clean"] = json!(false);
    doc["already_unmatched"] = json!(1);
    let receipt = show(&doc);
    let details = why(&doc);
    assert!(receipt.contains("1 call without a matching route"));
    assert!(details.contains("Calls without a matching route: 1"));
    assert!(!receipt.contains("before this change"));
    assert!(!details.contains("before this change"));
}
