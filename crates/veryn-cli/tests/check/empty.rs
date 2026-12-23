//! An automatic comparison must not pass by comparing the tip to itself.
use super::{Work, open};
use std::{fs, os::unix::fs::PermissionsExt};

const TITLE: &str =
    "veryn. nothing to compare, the last commit was not checked, run veryn check HEAD~1";
const ROOT: &str =
    "veryn. nothing to compare, the last commit was not checked, there is no earlier commit here";
const REASON: &str = "Nothing to compare, the last commit was not checked. Run veryn check HEAD~1.";
const NO_PARENT: &str =
    "Nothing to compare, the last commit was not checked, there is no earlier commit here.";
const MAP: &str = "  map  .git/veryn/map.html   (veryn open)\n";
const NO_POLICY: &str = "  ? permission checks were not checked, there is no policy (veryn why)\n";
const MISSING: &str = "  ! 1 permission check looks missing, veryn cannot say since when \"src/workspace.ts:12:9\" (veryn why)\n";

fn removed() -> Work {
    let w = Work::new(|_| {});
    w.fixture("label_exit_twin", "src/workspace.ts");
    w.commit(&["src/workspace.ts"]);
    w
}

fn text(w: &Work, args: &[&str], code: i32) -> String {
    let out = w.veryn(args);
    assert_eq!(out.status.code(), Some(code), "{args:?}: {out:?}");
    assert!(out.stderr.is_empty(), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

const FINDING: &str = "Nothing to compare, the last commit was not checked. 1 permission check looks missing, veryn cannot say since when. Run veryn check HEAD~1.";
const KEPT: &str = " The write in \"src/workspace.ts\" had no established check before this change either. veryn cannot say if the change removed one.";
const SHALLOW: &str = "Nothing to compare, the last commit was not checked, there is no earlier commit here. 1 permission check looks missing, veryn cannot say since when.";

fn short(w: &Work, parent: bool, reason: &str) -> String {
    let title = if parent { TITLE } else { ROOT };
    assert_eq!(
        text(w, &["--agent"], 4),
        format!("Incomplete check. {reason}\n")
    );
    let receipt = text(w, &[], 4);
    assert_eq!(receipt.lines().next(), Some(title), "{receipt}");
    assert!(!receipt.contains("before this change"), "{receipt}");
    receipt
}

fn all_forms(w: &Work, parent: bool, finding: bool) {
    let reason = if parent { REASON } else { NO_PARENT };
    let full = if finding { FINDING } else { reason };
    let receipt = short(w, parent, full);
    let title = if parent { TITLE } else { ROOT };
    let warning = if finding { MISSING } else { "" };
    assert_eq!(receipt, format!("{title}\n{warning}{MAP}"));
    let agent = format!("Incomplete check. {full}\n");
    assert_eq!(text(w, &["check", "--for-agent"], 4), agent);
    for args in [&["--json"][..], &["check", "--json"]] {
        let (code, doc) = w.json(args);
        assert_eq!(code, Some(4), "{args:?}: {doc}");
        assert_eq!(doc["clean"], false);
        assert_eq!(doc["empty_comparison"], true);
        assert_eq!(doc["has_parent"], parent);
        assert_eq!(doc["brief"], agent.trim_end());
        assert_eq!(doc["issues"].as_array().unwrap().len(), 0);
    }
    let status = if finding {
        "Finding"
    } else {
        "Nothing to check"
    };
    let summary = format!(
        "Scanned 4 files · 0 untouched first-hop files · 0 second-hop files · 0 skipped · 0 unknown · 0 ambiguous · 0 files · at least 0 importers · 0 unknown imports · {status} · Parsed · 4 scanned · 0 skipped · 0 unknown · 0 ambiguous\n"
    );
    assert_eq!(
        text(w, &["check"], 4),
        format!(
            "{summary}No changes against main.\n{full}\nIncomplete check. This is not an error or a pass.\nRollout no endpoint change. Previously unmatched links: 0.\n"
        )
    );
    let detail = if finding {
        concat!(
            "! Permission check looks missing, veryn cannot say since when \"src/workspace.ts:12:9\"\n",
            "base  no derivation for ws#0 (1) \"src/workspace.ts:12:9\"\n",
            "head  no derivation for ws#0 (1) \"src/workspace.ts:12:9\"\n",
        )
    } else {
        ""
    };
    let assumptions = concat!(
        "Assumptions for permission checks under policy.toml:\n",
        "  The user named by the policy is the signed-in user throughout the operation.\n",
        "  Checks, lookups and writes behave as declared. The policy describes the rules you intend.\n",
        "File dependencies show possible connections. They do not prove a call.\n",
        "all of them: veryn --json\n",
    );
    assert_eq!(
        text(w, &["why"], 4),
        format!("{summary}{reason}\n{detail}{assumptions}")
    );
}

fn missing(receipt: &str) {
    let title = receipt.lines().next().unwrap();
    assert_eq!(receipt, format!("{title}\n{MISSING}{MAP}"));
}

#[test]
fn no_remote() {
    all_forms(&removed(), true, true);
}

#[test]
fn already_pushed() {
    let w = removed();
    w.git(&["remote", "add", "origin", "../unused.git"]);
    w.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    missing(&short(&w, true, FINDING));
}

#[test]
fn origin_without_refs() {
    let w = removed();
    w.git(&["remote", "add", "origin", "../unused.git"]);
    missing(&short(&w, true, FINDING));
}

#[test]
fn origin_only_has_another_branch() {
    let w = removed();
    w.git(&["remote", "add", "origin", "../unused.git"]);
    w.git(&["update-ref", "refs/remotes/origin/other", "HEAD~1"]);
    missing(&short(&w, true, FINDING));
}

#[test]
fn only_upstream() {
    let w = removed();
    w.git(&["remote", "add", "upstream", "../unused.git"]);
    w.git(&["update-ref", "refs/remotes/upstream/main", "HEAD~1"]);
    missing(&short(&w, true, FINDING));
}

#[test]
fn origin_one_behind_still_reports_the_loss() {
    let w = removed();
    w.git(&["update-ref", "refs/remotes/origin/main", "HEAD~1"]);
    assert!(text(&w, &[], 3).contains("no longer holds"));
    assert_eq!(
        text(&w, &["--agent"], 3),
        text(&w, &["check", "HEAD~1", "--for-agent"], 3)
    );
    let (code, doc) = w.json(&["check", "--json"]);
    assert_eq!(code, Some(3));
    assert!(doc.get("empty_comparison").is_none());
}

#[test]
fn head_behind_origin_is_its_own_merge_base() {
    let w = removed();
    let head = w.git(&["rev-parse", "HEAD"]);
    let next = w.repo.revision(Some(&head));
    w.git(&["update-ref", "refs/remotes/origin/main", &next]);
    missing(&short(&w, true, FINDING));
    // The longer form takes the default tip, which already includes HEAD.
    let reason = "The last commit is already part of origin/main and was not checked. 1 permission check looks missing, veryn cannot say since when. Run veryn check HEAD~1.";
    assert_eq!(
        text(&w, &["check", "--for-agent"], 4),
        format!("Incomplete check. {reason}\n")
    );
    assert!(text(&w, &["check"], 4).contains(reason));
    let (code, doc) = w.json(&["check", "--json"]);
    assert_eq!(code, Some(4));
    assert_eq!(doc["empty_comparison"], true);
    assert_eq!(doc["clean"], false);
    assert_eq!(doc["head"]["commit"], head);
    assert_eq!(doc["base"]["commit"], next);
}

#[test]
fn new_branch_at_main() {
    let w = removed();
    w.leave_main();
    missing(&short(&w, true, FINDING));
}

#[test]
fn first_commit() {
    all_forms(&Work::new(|_| {}), false, false);
}

#[test]
fn shallow_boundary() {
    let w = removed();
    // A depth-one clone marks the tip shallow, even if a parent object is cached.
    w.write(
        ".git/shallow",
        format!("{}\n", w.git(&["rev-parse", "HEAD"])),
    );
    assert_eq!(w.git(&["rev-list", "--count", "HEAD"]), "1");
    missing(&short(&w, false, SHALLOW));
}

#[test]
fn policy_and_check_removed_together() {
    let w = Work::new(|_| {});
    w.fixture("label_exit_twin", "src/workspace.ts");
    fs::remove_file(w.at("policy.toml")).unwrap();
    w.commit(&["src/workspace.ts", "policy.toml"]);
    assert_eq!(
        short(&w, true, REASON),
        format!("{TITLE}\n{NO_POLICY}{MAP}")
    );
}

#[test]
fn healthy_main() {
    let w = Work::new(|_| {});
    w.write("a.ts", "export const n = 1;\n");
    w.commit(&["a.ts"]);
    all_forms(&w, true, false);
}

#[test]
fn no_policy() {
    let w = Work::new(|w| {
        fs::remove_file(w.at("policy.toml")).unwrap();
    });
    assert_eq!(
        short(&w, false, NO_PARENT),
        format!("{ROOT}\n{NO_POLICY}{MAP}")
    );
}

#[test]
fn local_changes_are_not_empty() {
    // Beside a finding that stood there before, such a change is a question and no pass.
    for (w, code) in [(Work::new(|_| {}), 0), (removed(), 4)] {
        let original = fs::read(w.at("a.ts")).unwrap();
        w.write("a.ts", "export const n = 1;\n");
        let changed = || {
            let (exit, doc) = w.json(&["--json"]);
            assert_eq!(exit, Some(code), "{doc}");
            assert!(doc.get("empty_comparison").is_none());
            assert!(text(&w, &[], code).starts_with("veryn. 1 file changed"));
            let agent = text(&w, &["--agent"], code);
            assert_eq!(agent.is_empty(), code == 0, "{agent}");
            assert_eq!(agent.contains(KEPT), code == 4, "{agent}");
        };
        changed();
        w.write("a.ts", original);
        fs::set_permissions(w.at("a.ts"), fs::Permissions::from_mode(0o755)).unwrap();
        changed();
        fs::set_permissions(w.at("a.ts"), fs::Permissions::from_mode(0o644)).unwrap();
        w.write("untracked.ts", "export const n = 1;\n");
        changed();
    }
}

#[test]
fn named_and_staged_bases_are_deliberate() {
    let w = removed();
    for base in ["HEAD", "main", "--staged"] {
        let (code, doc) = w.json(&["check", base, "--json"]);
        assert_eq!(code, Some(0), "{base}: {doc}");
        assert_eq!(doc["clean"], true);
        assert!(doc.get("empty_comparison").is_none());
        assert!(doc.get("has_parent").is_none());
        assert_eq!(text(&w, &["check", base, "--for-agent"], 0), "");
    }
}

#[test]
fn suggested_parent_reports_the_loss() {
    let w = removed();
    let (code, doc) = w.json(&["check", "HEAD~1", "--json"]);
    assert_eq!(code, Some(3));
    assert_eq!(doc["issues"][0]["kind"], "lost");
    assert!(doc.get("empty_comparison").is_none());
}

#[test]
fn an_open_path_is_not_empty() {
    let w = Work::new(|w| {
        w.filter("demo");
        w.write(".gitattributes", "docs/*.ts filter=demo\n");
        w.write("docs/a.ts", "export const pointer = 1;\n");
    });
    w.fixture("label_exit_twin", "src/workspace.ts");
    w.commit(&["src/workspace.ts"]);
    w.checkout();
    w.trust(&["docs/a.ts"]);
    w.age("docs/a.ts", 5);
    let (code, doc) = w.json(&["--json"]);
    assert_eq!(code, Some(4));
    assert_eq!(open(&doc), ["docs/a.ts"]);
    assert!(doc.get("empty_comparison").is_none());
    let out = text(&w, &[], 4);
    assert!(
        out.contains("  ? ") && !out.contains("nothing to compare"),
        "{out}"
    );
}

#[test]
fn guard_and_policy_replaced_together() {
    let w = Work::new(|_| {});
    for path in ["src/workspace.ts", "policy.toml"] {
        let before = fs::read_to_string(w.at(path)).unwrap();
        let after = before.replace("requireWorkspaceAdmin", "requireUser");
        assert_ne!(before, after);
        w.write(path, after);
    }
    let auth = fs::read_to_string(w.at("src/auth.ts")).unwrap();
    w.write(
        "src/auth.ts",
        format!("{auth}export async function requireUser(user, ws) {{}}\n"),
    );
    w.commit(&["src/workspace.ts", "policy.toml", "src/auth.ts"]);
    short(&w, true, REASON);
    assert_eq!(w.json(&["check", "HEAD~1", "--json"]).0, Some(3));
}

#[test]
fn one_more_commit_does_not_hide_the_finding() {
    let w = removed();
    w.write("a.ts", "export const n = 1;\n");
    w.commit(&["a.ts"]);
    missing(&short(&w, true, FINDING));
    let agent = text(&w, &["check", "HEAD~1", "--for-agent"], 4);
    assert!(agent.contains(KEPT), "{agent}");
    assert_eq!(w.json(&["check", "HEAD~2", "--json"]).0, Some(3));
}
