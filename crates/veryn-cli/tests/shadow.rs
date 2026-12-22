use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

const BASIC: &str = "fixtures/shadow/basic";
const BOT: &str = "review-bot";
const FILE: &str = "src/workspace.ts";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn temp() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    loop {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "shadow-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::create_dir(&path) {
            Ok(()) => return path,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("{e}"),
        }
    }
}

fn run(args: &[&str], code: i32) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .current_dir(root())
        .arg("shadow")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(code), "{args:?}: {output:?}");
    if code == 0 {
        assert!(output.stderr.is_empty(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    } else {
        assert!(output.stdout.is_empty(), "{output:?}");
        String::from_utf8(output.stderr).unwrap()
    }
}

fn diff(base: &Path, head: &Path) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .current_dir(root())
        .arg("diff")
        .arg(base)
        .arg(head)
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    assert!(out.stderr.is_empty());
    serde_json::from_slice(&out.stdout).unwrap()
}

fn branch() -> Value {
    diff(
        Path::new("fixtures/ts/f03_alt_branch_join"),
        Path::new("fixtures/ts/f03_twin"),
    )
}

fn changed_policy() -> Value {
    diff(
        Path::new("fixtures/ts/f06_rebind_cold_v1"),
        Path::new("fixtures/ts/u_dynamic_call"),
    )
}

fn comment(line: u32) -> Value {
    json!({"path":FILE,"line":line,"user":{"login":BOT}})
}

fn pr(dir: &Path, name: &str, report: &Value, comments: Value) {
    let path = dir.join(name);
    fs::create_dir(&path).unwrap();
    fs::write(path.join("veryn-diff.json"), report.to_string()).unwrap();
    fs::write(path.join("bot-comments.json"), comments.to_string()).unwrap();
}

fn summary(dir: &Path) -> String {
    run(&[dir.to_str().unwrap(), "--bot", BOT], 0)
}

fn document(dir: &Path) -> Value {
    serde_json::from_str(&run(
        &[dir.to_str().unwrap(), "--bot", BOT, "--format", "json"],
        0,
    ))
    .unwrap()
}

#[test]
fn shadow_fixture_summary_pinned() {
    assert_eq!(summary(Path::new(BASIC)), "\
veryn. shadow v0: overlap by file and line only, never a judgment of either reviewer
bot: review-bot
pr pr-1: findings 1 (both 1, veryn only 0), removed 0, bot comments 3 (both 1, bot only 1 of which same file 1, unplaced 1), other comments 1, diff incomplete
pr pr-2: findings 1 (both 1, veryn only 0), removed 0, bot comments 1 (both 1, bot only 0 of which same file 0, unplaced 0), other comments 0, diff policy changed
total: prs 2, findings 2 (both 2, veryn only 0), removed 0, bot comments 4 (both 2, bot only 1 of which same file 1, unplaced 1), other comments 1, bot comments per PR 2.00, incomplete diffs 2
note: 2 of 2 diffs are incomplete, not comparable or under a changed policy, so veryn findings for those PRs are not a full list
");
}

#[test]
fn shadow_fixture_json_counts() {
    let doc = document(Path::new(BASIC));
    let id = |name: &str| {
        let diff: Value = serde_json::from_slice(
            &fs::read(root().join(BASIC).join(name).join("veryn-diff.json")).unwrap(),
        )
        .unwrap();
        diff["entries"][0]["id"].clone()
    };
    assert_eq!(
        doc,
        json!({
            "schema":"veryn.shadow/0","overlap":"file and line","bot":BOT,
            "prs":[
                {"name":"pr-1","diff":"incomplete","findings":1,"findings_both":1,"veryn_only":0,
                 "removed":0,"bot_comments":3,"comments_both":1,"bot_only":1,"bot_only_same_file":1,
                 "unplaced":1,"other_comments":1,
                 "entries":[{"id":id("pr-1"),"class":"lost","at":"src/workspace.ts:9:9","matched_comments":1}]},
                {"name":"pr-2","diff":"policy_changed","findings":1,"findings_both":1,"veryn_only":0,
                 "removed":0,"bot_comments":1,"comments_both":1,"bot_only":0,"bot_only_same_file":0,
                 "unplaced":0,"other_comments":0,
                 "entries":[{"id":id("pr-2"),"class":"lost","at":"src/workspace.ts:5:9","matched_comments":1}]}
            ],
            "total":{"prs":2,"incomplete_diffs":2,"findings":2,"findings_both":2,"veryn_only":0,
             "removed":0,"bot_comments":4,"comments_both":2,"bot_only":1,"bot_only_same_file":1,
             "unplaced":1,"other_comments":1,"paths_disjoint":false}
        })
    );
    for row in [&doc["prs"][0], &doc["prs"][1], &doc["total"]] {
        let n = |key: &str| row[key].as_u64().unwrap();
        assert_eq!(n("findings"), n("findings_both") + n("veryn_only"));
        assert_eq!(
            n("bot_comments"),
            n("comments_both") + n("bot_only") + n("unplaced")
        );
        assert!(n("bot_only_same_file") <= n("bot_only"));
    }
}

#[test]
fn shadow_exact_line_only() {
    let dir = temp();
    let report = branch();
    pr(&dir, "a", &report, json!([comment(9)]));
    pr(&dir, "b", &report, json!([comment(8)]));
    let rows = &document(&dir)["prs"];
    assert_eq!(rows[0]["findings_both"], 1);
    assert_eq!(rows[1]["findings_both"], 0);
    for key in ["veryn_only", "bot_only", "bot_only_same_file"] {
        assert_eq!(rows[1][key], 1);
    }
}

#[test]
fn shadow_range_side_and_case() {
    let dir = temp();
    let mut items = json!([comment(6), comment(5), comment(5), comment(9)]);
    items[0]["start_line"] = json!(3);
    items[1]["side"] = json!("LEFT");
    items[2]["path"] = json!("src/Workspace.ts");
    items[3]["start_line"] = json!(6);
    let report = changed_policy();
    pr(&dir, "a", &report, items);
    let mut reversed = comment(3);
    reversed["start_line"] = json!(5);
    pr(&dir, "b", &report, json!([reversed]));
    let doc = document(&dir);
    let row = &doc["prs"][0];
    for key in [
        "findings",
        "findings_both",
        "comments_both",
        "unplaced",
        "bot_only_same_file",
    ] {
        assert_eq!(row[key], 1, "{key}");
    }
    assert_eq!(row["bot_comments"], 4);
    assert_eq!(row["bot_only"], 2);
    assert_eq!(doc["prs"][1]["comments_both"], 1);
}

#[test]
fn shadow_many_to_many_counted_once() {
    let dir = temp();
    let mut report = branch();
    pr(&dir, "a", &report, json!([comment(9), comment(9)]));
    // Duplicate the location to exercise multiple findings for one comment.
    let mut extra = report["entries"][0].clone();
    extra["id"] = json!("other");
    report["entries"].as_array_mut().unwrap().push(extra);
    pr(&dir, "b", &report, json!([comment(9)]));
    let rows = &document(&dir)["prs"];
    assert_eq!(rows[0]["findings_both"], 1);
    assert_eq!(rows[0]["comments_both"], 2);
    assert_eq!(rows[0]["entries"][0]["matched_comments"], 2);
    assert_eq!(rows[1]["comments_both"], 1);
    assert_eq!(rows[1]["findings_both"], 2);
}

#[test]
fn shadow_status_words() {
    let dir = temp();
    let copy = temp();
    fs::create_dir(copy.join("src")).unwrap();
    for entry in fs::read_dir(root().join("fixtures/ts/f03_alt_branch_join")).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            for child in fs::read_dir(path).unwrap() {
                let child = child.unwrap();
                fs::copy(child.path(), copy.join("src").join(child.file_name())).unwrap();
            }
        } else if !path.ends_with("policy.toml") {
            fs::copy(&path, copy.join(path.file_name().unwrap())).unwrap();
        }
    }
    let nc = diff(&copy, &copy);
    assert_eq!(nc["comparable"], false);
    pr(&dir, "nc", &nc, json!([]));
    pr(&dir, "pc", &changed_policy(), json!([]));
    let mut ok = branch();
    pr(&dir, "ic", &ok, json!([]));
    // Keep the generated finding while simulating a complete comparison.
    ok["comparable"] = json!(true);
    ok["complete"] = json!(true);
    ok["policy_changed"] = json!(false);
    ok["policy_attention"] = json!(false);
    pr(&dir, "ok", &ok, json!([]));
    let doc = document(&dir);
    let text = summary(&dir);
    for (i, (name, status)) in [
        ("ic", "incomplete"),
        ("nc", "not_comparable"),
        ("ok", "complete"),
        ("pc", "policy_changed"),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(doc["prs"][i]["diff"], status);
        assert!(text.lines().any(|s| s.starts_with(&format!("pr {name}:"))
            && s.ends_with(&format!("diff {}", status.replace('_', " ")))));
    }
    assert!(text.contains("incomplete diffs 3\nnote: 3 of 4 diffs "));
    let clean = temp();
    pr(&clean, "ok", &ok, json!([]));
    let text = summary(&clean);
    assert!(text.ends_with("incomplete diffs 0\n") && !text.contains("note:"));
}

#[test]
fn shadow_removed_not_a_finding() {
    let dir = temp();
    let mut report = branch();
    // Turn the generated lost entry into a removal, preserving attention.
    report["entries"][0]["class"] = json!("removed");
    report["entries"][0]["head"] = Value::Null;
    pr(&dir, "a", &report, json!([comment(9)]));
    let total = &document(&dir)["total"];
    assert_eq!(total["findings"], 0);
    assert_eq!(total["removed"], 1);
    assert_eq!(total["bot_only"], 1);
    assert_eq!(total["bot_only_same_file"], 0);
}

#[test]
fn shadow_bot_filter() {
    let dir = temp();
    let mut items = json!([comment(9), comment(9), comment(9), comment(9)]);
    items[0]["user"]["login"] = json!("Review-Bot");
    items[1]["user"] = Value::Null;
    items[2]["user"] = json!({});
    pr(&dir, "a", &branch(), items);
    let total = &document(&dir)["total"];
    assert_eq!(total["bot_comments"], 1);
    assert_eq!(total["other_comments"], 3);
    assert_eq!(total["findings_both"], 1);
}

#[test]
fn shadow_counts_changed_candidates_and_rejects_stale_flags() {
    let mut report = diff(
        Path::new("fixtures/ts/u_dynamic_call"),
        Path::new("fixtures/ts/f06_rebind_cold_v2"),
    );
    let dir = temp();
    pr(&dir, "current", &report, json!([]));
    let doc = document(&dir);
    assert_eq!(doc["total"]["findings"], 1);
    let entry = &doc["prs"][0]["entries"][0];
    assert_eq!(entry["class"], "changed");
    assert_eq!(entry["id"], report["entries"][0]["id"]);

    report["entries"][0]["attention"] = json!(false);
    report["attention"] = json!(0);
    pr(&dir, "stale", &report, json!([]));
    let err = run(&[dir.to_str().unwrap(), "--bot", BOT], 1);
    assert!(err.contains("outdated attention flag"), "{err}");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn shadow_input_errors() {
    let report = branch();
    let error = |dir: &Path| {
        for format in ["summary", "json"] {
            let err = run(
                &[dir.to_str().unwrap(), "--bot", BOT, "--format", format],
                1,
            );
            assert!(
                err.starts_with("veryn: ") && !err.contains('\x1b'),
                "{err:?}"
            );
        }
    };
    // Mutate a real diff to cover invalid shapes the producer never emits.
    let mut wrong = report.clone();
    wrong["schema"] = json!("veryn.diff/1");
    let mut invalid = report.clone();
    invalid["entries"][0]["head"]["at"] = json!("src/workspace.ts");
    let valid = report.to_string();
    let wrong = wrong.to_string();
    let invalid = invalid.to_string();
    for (diff, comments) in [
        (Some(valid.as_str()), None),
        (None, Some("[]")),
        (Some(&wrong), Some("[]")),
        (Some(&valid[..20]), Some("[]")),
        (Some(&invalid), Some("[]")),
        (Some(&valid), Some("{}")),
        (Some(&valid), Some(r#"[{"path":"x","line":"9"}]"#)),
        (Some(&valid), Some(r#"[{"path":"x","line":0}]"#)),
        (Some(&valid), Some("[{}]")),
        (
            Some(&valid),
            Some(r#"[{"path":"x","start_line":4294967296}]"#),
        ),
        (
            Some(&valid),
            Some(r#"[{"path":"x","user":{"login":false}}]"#),
        ),
        (Some(&valid), Some(r#"[{"path":"x","side":1}]"#)),
    ] {
        let dir = temp();
        pr(&dir, "a", &report, json!([]));
        fs::create_dir(dir.join("b")).unwrap();
        if let Some(text) = diff {
            fs::write(dir.join("b/veryn-diff.json"), text).unwrap();
        }
        if let Some(text) = comments {
            fs::write(dir.join("b/bot-comments.json"), text).unwrap();
        }
        error(&dir);
    }
    let dir = temp();
    fs::write(dir.join("file"), "").unwrap();
    fs::create_dir(dir.join(".hidden")).unwrap();
    error(&dir);
    pr(&dir, "a", &report, json!([]));
    pr(&dir, "b\x1b", &report, json!([]));
    error(&dir);
    assert!(run(&[dir.to_str().unwrap(), "--bot", BOT], 1).contains(&format!("{:?}", "b\x1b")));
}

#[test]
fn shadow_usage() {
    for args in [
        &[][..],
        &[BASIC],
        &[BASIC, "--bot", "a", "--bot", "b"],
        &[BASIC, "--bot"],
        &[BASIC, "--bot", ""],
        &[BASIC, "--bot", "a\x07"],
        &[BASIC, "--bot", BOT, "--format", "xml"],
        &[
            BASIC, "--bot", BOT, "--format", "json", "--format", "summary",
        ],
        &[BASIC, "--bot", BOT, "--window", "5"],
        &[BASIC, "--bot", BOT, "second"],
        &[BASIC, "--bot=bot"],
        &[BASIC, "--bot", BOT, "--format=json"],
    ] {
        assert_eq!(
            run(args, 64),
            "usage: veryn shadow <dir> --bot <login> [--format <summary|json>]\n"
        );
    }
}

#[test]
fn shadow_order_and_determinism() {
    let dir = temp();
    let report = branch();
    for name in ["b", "a.1", "a"] {
        pr(
            &dir,
            name,
            &report,
            if name == "b" {
                json!([comment(9), comment(8)])
            } else {
                json!([])
            },
        );
    }
    fs::write(dir.join("notes.txt"), "ignored").unwrap();
    fs::create_dir(dir.join(".cache")).unwrap();
    fs::write(dir.join(".cache/veryn-diff.json"), "garbage").unwrap();
    let text = summary(&dir);
    assert_eq!(text, summary(&dir));
    assert!(text.contains("bot comments per PR 0.66,"));
    let names: Vec<_> = text
        .lines()
        .filter_map(|l| l.strip_prefix("pr "))
        .map(|l| l.split_once(':').unwrap().0)
        .collect();
    assert_eq!(names, ["a", "a.1", "b"]);
    let args = [dir.to_str().unwrap(), "--bot", BOT, "--format", "json"];
    assert_eq!(run(&args, 0), run(&args, 0));
}

#[test]
fn shadow_never_prints_comment_text() {
    let dir = temp();
    let mut items = json!([comment(9), comment(9)]);
    items[0]["body"] = json!("BODY-MARKER-7\x1b");
    items[1]["user"]["login"] = json!("secret-human");
    pr(&dir, "a", &branch(), items);
    let text = summary(&dir);
    let raw = run(
        &[dir.to_str().unwrap(), "--bot", BOT, "--format", "json"],
        0,
    );
    for marker in ["BODY-MARKER-7", "secret-human", "\x1b"] {
        assert!(!text.contains(marker) && !raw.contains(marker));
    }
    assert!(!text.contains(FILE));
    assert_eq!(raw.matches(FILE).count(), 1);
    assert!(raw.contains(r#""at":"src/workspace.ts:9:9""#));
}

#[test]
fn shadow_at_parsed_from_right() {
    let dir = temp();
    let mut report = branch();
    // The fixture has no colon in the path, so supply one in its location.
    report["entries"][0]["head"]["at"] = json!("src/a:b.ts:9:9");
    let mut bot = comment(9);
    bot["path"] = json!("src/a:b.ts");
    pr(&dir, "a", &report, json!([bot]));
    assert_eq!(document(&dir)["total"]["findings_both"], 1);
}

#[test]
fn shadow_path_root_note() {
    let note = "note: no bot comment is in a file with a veryn finding; if veryn diff ran below the repository root the paths cannot match, so run it at the root\n";
    let report = branch();
    let dir = temp();
    let mut prefixed = comment(9);
    prefixed["path"] = json!("services/api/src/workspace.ts");
    pr(&dir, "a", &report, json!([prefixed]));
    let text = summary(&dir);
    assert!(text.ends_with(note));
    assert!(text.contains("not a full list\nnote: no bot comment"));
    assert_eq!(document(&dir)["total"]["paths_disjoint"], true);

    // A bot can name the same file even when its comment has no head line.
    let mut unplaced = comment(9);
    unplaced["line"] = Value::Null;
    pr(&dir, "b", &report, json!([unplaced]));
    let empty = temp();
    pr(&empty, "a", &report, json!([]));
    for path in [dir.as_path(), Path::new(BASIC), empty.as_path()] {
        assert!(!summary(path).contains(note));
        assert_eq!(document(path)["total"]["paths_disjoint"], false);
    }
}
