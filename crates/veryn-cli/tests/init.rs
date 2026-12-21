//! `veryn init` drafts an UNCONFIRMED starter policy. A draft is never proof: its only
//! active line is `schema_version = 0`, it is never `policy.toml`, and writing it must not
//! change any verdict.

use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const F03: &str = "../../fixtures/ts/f03_alt_branch_join";
const F03_DRAFT: &str = include_str!("init/f03.draft.toml");
const F03_STDOUT: &str = include_str!("init/f03.stdout");
const USAGE: &str =
    "usage: veryn init <dir> [--print] [--force] [--from <coderabbit|greptile> <config>]\n";

const HEADER: &str = "\
# veryn. starter policy draft. Every proposal below is UNCONFIRMED.
#
# veryn init chose these entries from call names. It never chooses the kind of a
# guard: a guard keeps kind = \"EDIT\", and analyze refuses a policy.toml in which an
# uncommented guard still says kind = \"EDIT\".
# This is not proof, and veryn analyze never reads this file: analyze reads only
# policy.toml.
# To use a proposal, check it against your code, uncomment it, replace every
# EDIT value, and save the result as policy.toml.

schema_version = 0
";

fn veryn(dir: Option<&Path>, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_veryn"));
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    command.args(args).output().unwrap()
}

fn init(root: &Path, flags: &[&str]) -> Output {
    let mut args = vec!["init", root.to_str().unwrap()];
    args.extend_from_slice(flags);
    veryn(None, &args)
}

fn stdout(out: &Output) -> String {
    String::from_utf8(out.stdout.clone()).unwrap()
}

fn stderr(out: &Output) -> String {
    String::from_utf8(out.stderr.clone()).unwrap()
}

/// Prints the draft, checks it succeeded with no stderr, and checks the core invariant:
/// the only line that is neither blank nor a comment is `schema_version = 0`.
fn printed(root: &Path) -> String {
    let out = init(root, &["--print"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let draft = stdout(&out);
    let active: Vec<_> = draft
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    assert_eq!(active, ["schema_version = 0"], "{draft}");
    for line in draft.lines().filter(|l| l.starts_with('#')) {
        assert!(line == "#" || line.starts_with("# "), "{line:?}");
    }
    assert!(!root.join("policy.draft.toml").exists() || root.join("policy.draft.toml").is_file());
    draft
}

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "veryn-init-{tag}-{}-{id}-{stamp}",
        std::process::id()
    ));
    fs::create_dir(&dir).unwrap();
    dir
}

fn project(tag: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = temp_dir(tag);
    for (name, body) in files {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }
    dir
}

fn f03_copy(tag: &str) -> PathBuf {
    let dir = temp_dir(tag);
    fs::create_dir(dir.join("src")).unwrap();
    for name in ["auth.ts", "db.ts", "workspace.ts"] {
        fs::copy(
            Path::new(F03).join("src").join(name),
            dir.join("src").join(name),
        )
        .unwrap();
    }
    fs::copy(Path::new(F03).join("policy.toml"), dir.join("policy.toml")).unwrap();
    dir
}

fn analyze_json(root: &Path, coverage: bool) -> Value {
    let root = root.to_str().unwrap();
    let mut args = vec!["analyze", root, "--format", "json"];
    if coverage {
        args.push("--coverage");
    }
    let out = veryn(None, &args);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn init_f03_golden() {
    let dir = f03_copy("f03");
    assert_eq!(printed(&dir), F03_DRAFT);
    assert!(
        !dir.join("policy.draft.toml").exists(),
        "--print wrote a file"
    );

    let out = init(&dir, &[]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    assert_eq!(stdout(&out), F03_STDOUT);
    assert_eq!(
        fs::read_to_string(dir.join("policy.draft.toml")).unwrap(),
        F03_DRAFT
    );

    // The pinned proposal set: db.loadWorkspace has no lexicon word, and requireLogin is
    // exported but never called.
    assert!(F03_STDOUT.starts_with("veryn init: 4 proposals, all UNCONFIRMED."));
    for line in [
        "entrypoint src/workspace.ts updateWorkspace",
        "guard ./auth requireServiceWrite (1 site)",
        "guard ./auth requireWorkspaceAdmin (1 site)",
        "sink ./db db.query (1 site)",
    ] {
        assert!(F03_STDOUT.lines().any(|l| l == line), "{line}");
    }
    assert!(!F03_DRAFT.contains("loadWorkspace") && !F03_DRAFT.contains("requireLogin"));
}

#[test]
fn init_draft_is_never_policy() {
    // (a) The draft parses as a policy with nothing in it.
    let policy = veryn_verify::policy::parse(F03_DRAFT).unwrap();
    assert!(policy.entrypoints().is_empty());
    assert!(policy.guards().is_empty());
    assert!(policy.sinks().is_empty());
    assert!(policy.explicit_sinks().is_empty());
    assert!(policy.loaders().is_empty());
    assert!(policy.implications().is_empty());
    assert!(policy.non_guards().is_empty());
    // The predicate table always holds the built-in predicates, so the draft must define
    // exactly the same predicates, and be the same policy, as `schema_version = 0` alone.
    let empty = veryn_verify::policy::parse("schema_version = 0\n").unwrap();
    assert_eq!(policy.predicates(), empty.predicates());
    assert_eq!(policy.canonical_document(), empty.canonical_document());
    assert_eq!(policy.version(), empty.version());

    // (b) policy.toml is never touched.
    let dir = f03_copy("never-policy");
    let before = fs::read(dir.join("policy.toml")).unwrap();
    let default_before = analyze_json(&dir, false);
    let coverage_before = analyze_json(&dir, true);
    let out = init(&dir, &[]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(fs::read(dir.join("policy.toml")).unwrap(), before);

    // (d) The draft is non-source metadata. The default document stays the same;
    // only the coverage listing and project digest change.
    let default_after = analyze_json(&dir, false);
    assert_eq!(
        default_before["obligations"][0]["state"]["Resolved"],
        "EstablishedUnderModel"
    );
    assert_eq!(same_default(&default_before, &default_after), Ok(()));
    let coverage_after = analyze_json(&dir, true);
    assert_eq!(same_coverage(&coverage_before, &coverage_after), Ok(()));

    // Negatives: one changed obligation verdict fails both comparisons.
    let mut changed = default_after.clone();
    flip_verdict(&mut changed);
    assert!(same_default(&default_before, &changed).is_err());
    let mut changed = coverage_after.clone();
    flip_verdict(&mut changed["analysis"]);
    assert!(same_coverage(&coverage_before, &changed).is_err());

    let mut changed = default_after.clone();
    changed["schema"] = Value::from("veryn.analysis/1");
    assert!(same_default(&default_before, &changed).is_err());
    let mut changed = coverage_after.clone();
    changed["coverage"]["languages"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "language": "unknown:toml", "files": 1, "functions": 0, "sink_sites": 0,
            "unanalyzed_sink_sites": 0, "enumeration_complete": false
        }));
    assert!(same_coverage(&coverage_before, &changed).is_err());

    // (c) Without policy.toml, the report says so before and after init.
    let dir = project(
        "no-policy",
        &[
            ("src/db.ts", "export const db = { query(sql) {} };\n"),
            (
                "src/a.ts",
                "import { db } from \"./db\";\nexport function f(u) { db.query(\"x\"); }\n",
            ),
        ],
    );
    assert_eq!(analyze_json(&dir, true)["policy_status"], "no policy");
    let out = init(&dir, &[]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(dir.join("policy.draft.toml").is_file());
    assert!(!dir.join("policy.toml").exists());
    assert_eq!(analyze_json(&dir, true)["policy_status"], "no policy");
    assert_eq!(analyze_json(&dir, false)["policy_status"], "no policy");
}

const NAME_AUTH: &str = "\
export function checkOut(u) {}
export function require_admin(u) {}
export function can(u) {}
export function assert2(u) {}
export function checkout(u) {}
export function checker(u) {}
export function Check(u) {}
export function canDelete(u) {}
export function requireAdmin(u) {}
export function requireOwner(u) {}
export function requireOpt(u) {}
export function requireServiceWrite(u) {}
export function require(u) {}
export function require_(u) {}
";

const NAME_DB: &str = "\
export const db = { query() {}, updateMany() {}, raw: { query() {} } };
export function query(sql) {}
export class Query {}
";

const NAME_A: &str = r#"import { checkOut, require_admin, can, assert2, checkout, checker, Check, canDelete, requireAdmin, requireServiceWrite, require, require_ } from "./auth";
import * as auth from "./auth";
import { db, query, Query } from "./db";

function requireLocal(u) {}

export function handler(u, name, obj, args) {
  checkOut(u);
  require_admin(u);
  can(u);
  auth.requireOwner(u);
  assert2(u);
  checkout(u);
  checker(u);
  Check(u);
  requireLocal(u);
  auth.requireOpt?.(u);
  obj[name]();
  new Query();
  requireAdmin(...args);
  db.raw.query("x");
  db.query("x");
  db.updateMany("y");
  query("z");
  canDelete(u);
}

export function onlyGuard(u) {
  requireAdmin(u);
}

export default function (u) {
  db.query("d");
}

export function moreGuards(u) {
  requireServiceWrite(u);
  require(u);
  require_(u);
}
"#;

const NAME_FILES: [(&str, &str); 3] = [
    ("src/auth.ts", NAME_AUTH),
    ("src/db.ts", NAME_DB),
    ("src/a.ts", NAME_A),
];

#[test]
fn init_name_rules() {
    let dir = project("names", &NAME_FILES);
    let draft = printed(&dir);
    let out = init(&dir, &[]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    // Not proposed: checkout and checker (no word boundary), Check (case), the local
    // requireLocal, the optional chain auth.requireOpt?.(), obj[name](), new Query(),
    // db.raw.query() (two members deep). requireAdmin has one site: the call through
    // spread arguments in handler is not counted. canDelete is only a guard. onlyGuard
    // calls only a guard and is no entrypoint; the default export is skipped.
    assert_eq!(
        stdout(&out),
        "\
veryn init: 14 proposals, all UNCONFIRMED. They come from call names, not analysis.
entrypoint src/a.ts handler
guard ./auth assert2 (1 site)
guard ./auth can (1 site)
guard ./auth canDelete (1 site)
guard ./auth checkOut (1 site)
guard ./auth require (1 site)
guard ./auth requireAdmin (1 site)
guard ./auth requireOwner (1 site)
guard ./auth requireServiceWrite (1 site)
guard ./auth require_ (1 site)
guard ./auth require_admin (1 site)
sink ./db db.query (2 sites)
sink ./db db.updateMany (1 site)
sink ./db query (1 site)
Wrote policy.draft.toml. veryn analyze reads only policy.toml.
"
    );
    for word in [
        "checkOut\" }\n# kind",
        "Proposed guard (UNCONFIRMED): name starts with \"check\". 1 call site, first at src/a.ts:8:3.",
        "Proposed guard (UNCONFIRMED): name starts with \"require\". 1 call site, first at src/a.ts:9:3.",
        "Proposed guard (UNCONFIRMED): name starts with \"can\". 1 call site, first at src/a.ts:10:3.",
        "Proposed guard (UNCONFIRMED): name starts with \"require\". 1 call site, first at src/a.ts:11:3.",
        "Proposed guard (UNCONFIRMED): name starts with \"assert\". 1 call site, first at src/a.ts:12:3.",
        "Proposed guard (UNCONFIRMED): name starts with \"can\". 1 call site, first at src/a.ts:25:3.",
        "Proposed guard (UNCONFIRMED): name starts with \"require\". 1 call site, first at src/a.ts:29:3.",
        "Proposed sink (UNCONFIRMED): name starts with \"query\". 2 call sites, first at src/a.ts:22:3.",
        "Proposed sink (UNCONFIRMED): name starts with \"update\". 1 call site, first at src/a.ts:23:3.",
        "Proposed sink (UNCONFIRMED): name starts with \"query\". 1 call site, first at src/a.ts:24:3.",
        "# callee = { import = \"./auth\", name = \"requireOwner\" }\n",
        "# callee = { import = \"./db\", name = \"db\", method = \"query\" }\n",
        "# callee = { import = \"./db\", name = \"query\" }\n",
        "# establishes = { pred = \"Can\", args",
        "# establishes = { pred = \"Delete\", args",
        "# establishes = { pred = \"Out\", args",
        "# match = { file = \"src/a.ts\", export = \"handler\" }\n",
    ] {
        assert!(draft.contains(word), "missing {word:?} in\n{draft}");
    }
    for absent in [
        "checkout",
        "checker",
        "\"Check\"",
        "requireLocal",
        "requireOpt",
        "Query",
        "raw",
        "onlyGuard",
        "export = \"default\"",
    ] {
        assert!(!draft.contains(absent), "unexpected {absent:?} in\n{draft}");
    }
    assert!(
        draft.ends_with("\n# Default exports skipped: 1\n"),
        "{draft}"
    );
    // The predicate is the rest of the name after the matched word, with leading
    // underscores removed and the first letter uppercased. An empty rest, or one that
    // starts with a digit, falls back to the whole name with its first letter uppercased.
    for (name, pred) in [
        ("requireServiceWrite", "ServiceWrite"),
        ("require", "Require"),
        ("require_admin", "Admin"),
        ("requireAdmin", "Admin"),
        ("assert2", "Assert2"),
        ("require_", "Require_"),
        ("can", "Can"),
        ("canDelete", "Delete"),
        ("checkOut", "Out"),
    ] {
        assert_eq!(predicate_of(&draft, name), pred, "{name}");
    }
}

/// The predicate proposed in the guard block whose callee is `./auth` `name`.
fn predicate_of(draft: &str, name: &str) -> String {
    let callee = format!("# callee = {{ import = \"./auth\", name = \"{name}\" }}\n");
    let block = draft
        .split("\n\n")
        .find(|block| block.contains(&callee))
        .unwrap_or_else(|| panic!("no block for {name} in\n{draft}"));
    let start = block.find("pred = \"").expect("pred") + "pred = \"".len();
    let len = block[start..].find('"').expect("closing quote");
    block[start..start + len].to_owned()
}

#[test]
fn init_footer() {
    let dir = project(
        "footer",
        &[
            (
                "src/ok.ts",
                "import { db } from \"./db\";\nexport function ok(u) { db.query(\"x\"); }\n",
            ),
            ("src/db.ts", "export const db = { query() {} };\n"),
            ("src/broken.ts", "export function (\n"),
            ("src/view.tsx", "export const V = () => <div/>;\n"),
            ("tools/x.py", "def f(): pass\n"),
            ("README.md", "# hi\n"),
            ("data.json", "{}\n"),
            ("Makefile", "all:\n"),
        ],
    );
    let draft = printed(&dir);
    let footer = draft.split("\n\n").last().unwrap();
    // README.md is non-source; data.json and Makefile have no language, only a
    // placeholder label.
    assert_eq!(
        footer,
        "\
# Not scanned: init proposes entries for TypeScript files (.ts, .mts, .cts) only in this version.
# python: 1 file
# tsx: 1 file
# Could not scan: src/broken.ts (ParseError)
"
    );
    assert_eq!(draft.matches("src/broken.ts").count(), 1);
    assert!(
        !draft.contains("README")
            && !draft.contains("unknown:")
            && !draft.contains("extensionless")
    );
}

#[test]
fn init_existing_draft() {
    let dir = f03_copy("existing");
    let draft = dir.join("policy.draft.toml");
    assert_eq!(init(&dir, &[]).status.code(), Some(0));

    fs::write(&draft, "# my edits\n").unwrap();
    let out = init(&dir, &[]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(
        stderr(&out),
        "veryn: policy.draft.toml already exists; pass --force to replace it\n"
    );
    assert!(out.stdout.is_empty());
    assert_eq!(fs::read_to_string(&draft).unwrap(), "# my edits\n");

    let out = init(&dir, &["--force"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(stdout(&out), F03_STDOUT);
    assert_eq!(fs::read_to_string(&draft).unwrap(), F03_DRAFT);

    // A directory is never replaced.
    let dir = f03_copy("existing-dir");
    fs::create_dir(dir.join("policy.draft.toml")).unwrap();
    for flags in [&[][..], &["--force"]] {
        let out = init(&dir, flags);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert_eq!(
            stderr(&out),
            "veryn: policy.draft.toml is not a regular file; not replacing it\n"
        );
    }
    assert!(dir.join("policy.draft.toml").is_dir());
}

#[cfg(unix)]
#[test]
fn init_existing_draft_symlink() {
    let outside = temp_dir("outside");
    let target = outside.join("target.toml");
    fs::write(&target, "keep me\n").unwrap();
    let dir = f03_copy("symlink");
    std::os::unix::fs::symlink(&target, dir.join("policy.draft.toml")).unwrap();
    for flags in [&[][..], &["--force"]] {
        let out = init(&dir, flags);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert_eq!(
            stderr(&out),
            "veryn: policy.draft.toml is not a regular file; not replacing it\n"
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep me\n");
    }
    assert!(
        fs::symlink_metadata(dir.join("policy.draft.toml"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[test]
fn init_force_replaces_by_rename() {
    let dir = f03_copy("force-rename");
    let draft = dir.join("policy.draft.toml");
    fs::write(&draft, "# old\n").unwrap();
    let link = temp_dir("force-rename-link").join("link.toml");
    fs::hard_link(&draft, &link).unwrap();

    let out = init(&dir, &["--force"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(stdout(&out), F03_STDOUT);
    assert_eq!(fs::read_to_string(&draft).unwrap(), F03_DRAFT);
    // The old inode was never written: the other link keeps the old bytes.
    assert_eq!(fs::read_to_string(&link).unwrap(), "# old\n");
    let leftovers: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn init_deterministic() {
    let first = project("det-a", &NAME_FILES);
    let draft = printed(&first);
    assert_eq!(printed(&first), draft);
    let mut reversed = NAME_FILES;
    reversed.reverse();
    let second = project("det-b", &reversed);
    assert_eq!(printed(&second), draft);
    assert_eq!(printed(&f03_copy("det-f03")), F03_DRAFT);
}

#[test]
fn init_usage() {
    for args in [
        &["init"][..],
        &["init", "--force"],
        &["init", "a", "b"],
        &["init", "a", "--bogus"],
        &["init", "a", "--print", "--print"],
        &["init", "a", "--force", "--force"],
        &["init", "-a"],
    ] {
        let cwd = temp_dir("usage");
        fs::create_dir(cwd.join("a")).unwrap();
        let out = veryn(Some(&cwd), args);
        assert_eq!(out.status.code(), Some(64), "{args:?} {out:?}");
        assert_eq!(stderr(&out), USAGE, "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        assert_eq!(fs::read_dir(&cwd).unwrap().count(), 1, "{args:?}");
        assert_eq!(fs::read_dir(cwd.join("a")).unwrap().count(), 0, "{args:?}");
    }
    // Flags in any order are accepted.
    let dir = f03_copy("usage-order");
    let out = veryn(None, &["init", "--print", dir.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(stdout(&out), F03_DRAFT);
    // The analyze usage names init.
    let out = veryn(None, &["--bogus"]);
    assert_eq!(out.status.code(), Some(64));
    assert!(stderr(&out).lines().any(|l| l == USAGE.trim_end()));
}

#[test]
fn init_empty_project() {
    let dir = project("empty", &[("README.md", "# nothing here\n")]);
    assert_eq!(printed(&dir), HEADER);
    let out = init(&dir, &[]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(
        stdout(&out),
        "veryn init: 0 proposals, all UNCONFIRMED. They come from call names, not analysis.\n\
         Wrote policy.draft.toml. veryn analyze reads only policy.toml.\n"
    );
    assert_eq!(
        fs::read_to_string(dir.join("policy.draft.toml")).unwrap(),
        HEADER
    );
    assert!(!dir.join("policy.toml").exists());
}

/// Init preserves the entire legacy document.
fn same_default(before: &Value, after: &Value) -> Result<(), String> {
    if before["schema"] != "veryn.analysis/0" {
        return Err(format!("before schema {}", before["schema"]));
    }
    if after != before {
        return Err("default documents differ".into());
    }
    Ok(())
}

/// The project digest includes non-source entries, including the new draft.
fn same_coverage(before: &Value, after: &Value) -> Result<(), String> {
    let (mut before, mut after) = (before.clone(), after.clone());
    if before["inputs"]["project_digest"] == after["inputs"]["project_digest"] {
        return Err("project digest did not change".into());
    }
    for doc in [&mut before, &mut after] {
        doc["inputs"]
            .as_object_mut()
            .and_then(|inputs| inputs.remove("project_digest"))
            .ok_or("no project digest")?;
    }
    let draft = after["coverage"]["non_source"]
        .as_object_mut()
        .and_then(|entries| entries.remove("policy.draft.toml"))
        .ok_or("missing non-source draft")?;
    if draft != "metadata" {
        return Err(format!("unexpected draft kind {draft}"));
    }
    if after != before {
        return Err("documents differ".into());
    }
    Ok(())
}

fn flip_verdict(analysis: &mut Value) {
    let state = &mut analysis["obligations"][0]["state"]["Resolved"];
    assert_eq!(*state, "EstablishedUnderModel");
    *state = Value::from("Unknown");
}

#[test]
fn init_escapes_hidden_characters_in_names() {
    let rel = "src/a\u{202E}b.ts";
    let dir = project(
        "hidden-names",
        &[
            ("src/db.ts", "export function query(_s: string) {}\n"),
            (
                rel,
                "import { query } from \"./db\";\nexport function run() { query(\"x\"); }\n",
            ),
        ],
    );
    let out = init(&dir, &[]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let out_text = stdout(&out);
    let draft = fs::read_to_string(dir.join("policy.draft.toml")).unwrap();

    let is_hidden = |c: char| {
        c.is_control()
            || matches!(
                c,
                '\u{061C}'
                    | '\u{200E}'
                    | '\u{200F}'
                    | '\u{2028}'
                    | '\u{2029}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{2069}'
            )
    };
    for (label, text) in [("stdout", out_text.as_str()), ("draft", draft.as_str())] {
        for c in text.chars() {
            assert!(
                c == '\n' || !is_hidden(c),
                "{label} contained raw hidden char U+{:04X}",
                c as u32
            );
        }
    }

    let expected_escaped = "\"src/a\\u202Eb.ts\"";
    let needle = format!("# match = {{ file = {expected_escaped}, export = \"run\" }}");
    assert!(
        draft.lines().any(|line| line == needle),
        "missing `{needle}` in draft:\n{draft}"
    );
    let decoded: String = serde_json::from_str(expected_escaped).unwrap();
    assert_eq!(decoded, rel);
}

/// The proposed `kind` of the guard `name` from `specifier`, and the comments below it.
fn kind_of(draft: &str, specifier: &str, name: &str) -> (String, String) {
    let callee = format!("# callee = {{ import = \"{specifier}\", name = \"{name}\"");
    let block = draft
        .split("\n\n")
        .find(|block| block.contains(&callee))
        .unwrap_or_else(|| panic!("no block for {name} in\n{draft}"));
    let kind = block.split_once("# kind = \"").expect("kind").1;
    let (kind, rest) = kind.split_once('"').expect("closing quote");
    let rest = rest.split_once('\n').expect("end of the kind line").1;
    let note = rest.split_once("# establishes").expect("establishes").0;
    (kind.to_owned(), note.to_owned())
}

const KIND: &str = "EDIT";

/// The proposal for a guard that `src/auth.ts` defines, called with and without `await`.
fn defined(name: &str, definition: &str) -> (String, String) {
    let [plain, awaited] = ["", "await "].map(|prefix| {
        let body = format!(
            "import {{ {name} }} from \"./auth\";\nexport async function f(u, id) {{ {prefix}{name}(u, id); }}\n"
        );
        let dir = project("defined", &[("src/auth.ts", definition), ("src/a.ts", &body)]);
        kind_of(&printed(&dir), "./auth", name)
    });
    assert_eq!(plain, awaited, "the call decides about {definition}");
    plain
}

/// The fact line written only when every call has a definition and each one is async.
const ASYNC_ONLY: &str =
    "# Its definition is async, so only async_throws or async_returns_bool can fit.\n";

/// The comment line of the facts in the definitions found.
fn seen(facts: &str) -> String {
    format!("# Seen in the definitions found: {facts}.\n")
}

/// init never chooses a kind, whatever the definition shows. The comment only lists what
/// init saw.
#[test]
fn init_guard_kind_is_always_edit() {
    for (name, definition, facts) in [
        (
            "requireAdmin",
            "export async function requireAdmin(u) {}",
            "async, no throw in its own body, returns no value",
        ),
        (
            "requireAdmin",
            "export function requireAdmin(u) { if (!u.admin) { throw 1; } }",
            "not async, a throw in its own body, returns no value",
        ),
        (
            "requireUser",
            "export async function requireUser(u) { if (!u) { throw 1; } return u; }",
            "async, a throw in its own body, returns another value, or init cannot read all of it",
        ),
        (
            "canEdit",
            "export function canEdit(u, i) { return u.id === i; }",
            "not async, no throw in its own body, returns only primitive values, such as a comparison, arithmetic, typeof or undefined",
        ),
        (
            "checkAccess",
            "export function checkAccess(u, i) { if (u.admin) { return true; } }",
            "not async, no throw in its own body, returns only primitive values, such as a comparison, arithmetic, typeof or undefined",
        ),
        (
            "requireAdmin",
            "export function requireAdmin(u, res) { if (!u.admin) { res.status(403).end(); return false; } return true; }",
            "not async, no throw in its own body, returns only primitive values, such as a comparison, arithmetic, typeof or undefined",
        ),
        // Arithmetic, typeof, a unary minus and void are primitive but not a boolean: the
        // fact says primitive, never boolean.
        (
            "checkQuota",
            "export function checkQuota(u) { return u.limit - u.used; }",
            "not async, no throw in its own body, returns only primitive values, such as a comparison, arithmetic, typeof or undefined",
        ),
        (
            "checkQuota",
            "export function checkQuota(u) { return typeof u.role; }",
            "not async, no throw in its own body, returns only primitive values, such as a comparison, arithmetic, typeof or undefined",
        ),
        (
            "checkQuota",
            "export function checkQuota(u) { return -u.level; }",
            "not async, no throw in its own body, returns only primitive values, such as a comparison, arithmetic, typeof or undefined",
        ),
        (
            "checkQuota",
            "export function checkQuota(u) { return void u; }",
            "not async, no throw in its own body, returns only primitive values, such as a comparison, arithmetic, typeof or undefined",
        ),
        // Another constant is another value.
        (
            "checkQuota",
            "export function checkQuota(u) { return 1; }",
            "not async, no throw in its own body, returns another value, or init cannot read all of it",
        ),
        // A throw in an inner function or one that a catch takes is not its own.
        (
            "requireAdmin",
            "export function requireAdmin(u) { setTimeout(() => { throw 1; }, 0); }",
            "not async, no throw in its own body, returns no value",
        ),
        (
            "requireAdmin",
            "export function requireAdmin(u) { try { if (!u.admin) { throw 1; } } catch (e) { u.seen = e; } }",
            "not async, no throw in its own body, returns another value, or init cannot read all of it",
        ),
        (
            "requireAdmin",
            "async function check(u, i) {}\nexport function requireAdmin(u, i) { return check(u, i); }",
            "not async, no throw in its own body, returns another value, or init cannot read all of it",
        ),
        (
            "checkAccess",
            "export async function checkAccess(u, i) { return { allowed: u.admin }; }",
            "async, no throw in its own body, returns another value, or init cannot read all of it",
        ),
    ] {
        // Every row has one definition, found, so an async one also gets the async line.
        let mut note = seen(facts);
        if facts.starts_with("async,") {
            note.push_str(ASYNC_ONLY);
        }
        assert_eq!(
            defined(name, definition),
            (KIND.to_owned(), note),
            "{definition}"
        );
    }
    // No definition: a generator, a reassigned binding, code init cannot lower.
    for (name, definition) in [
        (
            "requireAdmin",
            "export function* requireAdmin(u) { if (!u.admin) { throw 1; } }",
        ),
        (
            "requireAdmin",
            "async function other(u) {}\nexport let requireAdmin = (u) => {};\nrequireAdmin = other;",
        ),
        (
            "requireAdmin",
            "export function requireAdmin(u) { with (u) { } }",
        ),
    ] {
        let none = "# Seen: no definition found for 1 of 1 call, for example a package, a method or code init cannot read.\n";
        assert_eq!(
            defined(name, definition),
            (KIND.to_owned(), none.to_owned()),
            "{definition}"
        );
    }
}

#[test]
fn init_guard_facts_without_a_definition() {
    for name in ["requireAdmin", "checkAdmin", "canEdit", "hasAccess"] {
        for (calls, n) in [("await G(u); G(v);", 2), ("G(u);", 1)] {
            let calls = calls.replace('G', name);
            let body = format!(
                "import {{ {name} }} from \"authlib\";\nexport async function f(u, v) {{ {calls} }}\n"
            );
            let dir = project("package", &[("src/a.ts", &body)]);
            let draft = printed(&dir);
            let call = if n == 1 { "call" } else { "calls" };
            let note = format!(
                "# Seen: no definition found for {n} of {n} {call}, for example a package, a method or code init cannot read.\n"
            );
            assert_eq!(
                kind_of(&draft, "authlib", name),
                (KIND.to_owned(), note),
                "{calls}"
            );
            assert_eq!(printed(&dir), draft, "{calls}: a second run differs");
        }
    }
}

#[test]
fn init_guard_facts_follow_a_re_export_but_not_a_method() {
    let dir = project(
        "re-export",
        &[
            (
                "src/auth.ts",
                "export async function admin(u) { if (!u.admin) { throw 1; } }\nexport function requireUser(u) {}\nexport function guard(u) {}\n",
            ),
            (
                "src/index.ts",
                "export { admin as requireAdmin, requireUser, guard } from \"./auth\";\n",
            ),
            (
                "src/a.ts",
                "import { requireAdmin, guard } from \"./index\";\nimport * as all from \"./index\";\nexport async function f(u) { requireAdmin(u); await all.requireUser(u); guard.requireOwner(u); }\n",
            ),
        ],
    );
    let draft = printed(&dir);
    for (name, note) in [
        (
            "requireAdmin",
            format!(
                "{}{ASYNC_ONLY}",
                seen("async, a throw in its own body, returns no value")
            ),
        ),
        (
            "requireUser",
            seen("not async, no throw in its own body, returns no value"),
        ),
        // `guard` has a definition, its method has none.
        (
            "guard",
            "# Seen: no definition found for 1 of 1 call, for example a package, a method or code init cannot read.\n".to_owned(),
        ),
    ] {
        assert_eq!(
            kind_of(&draft, "./index", name),
            (KIND.to_owned(), note),
            "{name}"
        );
    }
}

#[test]
fn init_guard_facts_of_every_definition() {
    // `./auth` is another file for each caller, and one of three has none.
    let sync = "export function requireAdmin(u) { if (!u.admin) { throw 1; } }\n";
    let async_bool = "export async function requireAdmin(u) { return u.admin === true; }\n";
    let call = "import { requireAdmin } from \"./auth\";\nexport async function f(u) { await requireAdmin(u); }\n";
    for (tag, second, note) in [
        (
            "both-sync",
            Some(sync),
            seen("not async, a throw in its own body, returns no value"),
        ),
        (
            "one-async",
            Some("export async function requireAdmin(u) { return u.admin === true; }\n"),
            seen(
                "async, not async, a throw in its own body, no throw in its own body, returns no value, returns only primitive values, such as a comparison, arithmetic, typeof or undefined",
            ),
        ),
        (
            "both-async",
            Some(async_bool),
            format!(
                "{}{ASYNC_ONLY}",
                seen(
                    "async, no throw in its own body, returns only primitive values, such as a comparison, arithmetic, typeof or undefined"
                )
            ),
        ),
        (
            "async-one-missing",
            None,
            format!(
                "# Seen: no definition found for 1 of 2 calls, for example a package, a method or code init cannot read.\n{}",
                seen(
                    "async, no throw in its own body, returns only primitive values, such as a comparison, arithmetic, typeof or undefined"
                )
            ),
        ),
        (
            "one-missing",
            None,
            format!(
                "# Seen: no definition found for 1 of 2 calls, for example a package, a method or code init cannot read.\n{}",
                seen("not async, a throw in its own body, returns no value")
            ),
        ),
    ] {
        let first = if ["both-async", "async-one-missing"].contains(&tag) {
            async_bool
        } else {
            sync
        };
        let mut files = vec![("a/auth.ts", first), ("a/f.ts", call), ("b/f.ts", call)];
        files.extend(second.map(|text| ("b/auth.ts", text)));
        let got = kind_of(&printed(&project(tag, &files)), "./auth", "requireAdmin");
        assert_eq!(got, (KIND.to_owned(), note), "{tag}");
    }
}

/// The draft as init writes it, every line uncommented and nothing else changed, is no
/// policy: analyze refuses it and prints no verdict until a person picks every kind.
#[test]
fn init_draft_unchanged_is_refused_by_analyze() {
    let dir = f03_copy("refused");
    let draft = printed(&dir);
    let uncommented: String = draft
        .lines()
        .map(|line| {
            let rest = line.strip_prefix("# ").unwrap_or(line);
            let keep = ["[", "callee", "kind", "establishes", "match", "principal"]
                .iter()
                .any(|start| rest.starts_with(start));
            format!("{}\n", if keep { rest } else { line })
        })
        .collect();
    assert_eq!(uncommented.matches("\nkind = \"EDIT\"").count(), 2);
    fs::write(dir.join("policy.toml"), &uncommented).unwrap();
    let out = veryn(None, &["analyze", dir.to_str().unwrap()]);
    assert_ne!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(
        stderr(&out),
        "veryn: policy.toml: guard[0].kind: unknown value `EDIT`\n"
    );
    assert!(out.stdout.is_empty(), "{out:?}");

    // Every other EDIT value filled in, only the kinds left: still refused.
    let filled = uncommented.replace(
        "callee = { import = \"./db\", name = \"db\", method = \"query\" }\n",
        "callee = { import = \"./db\", name = \"db\", method = \"query\" }\naction = \"update\"\nresource = \"arg:0\"\n",
    );
    fs::write(dir.join("policy.toml"), &filled).unwrap();
    let out = veryn(None, &["analyze", dir.to_str().unwrap()]);
    assert_ne!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(
        stderr(&out),
        "veryn: policy.toml: guard[0].kind: unknown value `EDIT`\n"
    );
    assert!(out.stdout.is_empty(), "{out:?}");
}

#[test]
fn init_summary_counts_one_proposal() {
    let dir = project(
        "one",
        &[(
            "src/a.ts",
            "import { requireAdmin } from \"authlib\";\nexport async function f(u) { await requireAdmin(u); }\n",
        )],
    );
    let out = init(&dir, &[]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(
        stdout(&out),
        "veryn init: 1 proposal, all UNCONFIRMED. They come from call names, not analysis.\nguard authlib requireAdmin (1 site)\nWrote policy.draft.toml. veryn analyze reads only policy.toml.\n"
    );
}
