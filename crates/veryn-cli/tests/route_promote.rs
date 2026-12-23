//! Product twins for the grammars promoted to the shared route. Each twin is a
//! JavaScript, TSX or Python translation of a TypeScript fixture, analyzed by
//! the real binary next to its TypeScript original. Twins compare obligation
//! classes, never site keys: paths, lines and columns differ by design.
//!
//! A twin must never prove more than its original. Where a shared-route gap
//! keeps a twin Unknown while the original proves, the twin pins the exact
//! Unknown cause set, so closing the gap shows up here as a deliberate change.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::Value;
use veryn_verify::cold::PROMOTED;

/// (pred, action, principal role, class, sorted Unknown causes).
type Row = (String, String, String, String, Vec<String>);

struct Run {
    rows: Vec<Row>,
    shared_failures: Vec<(String, String)>,
}

impl Run {
    fn count(&self, class: &str) -> usize {
        self.rows.iter().filter(|r| r.3 == class).count()
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn twin_dir(name: &str) -> PathBuf {
    fixtures().join("route-promote").join(name)
}

fn analyze(dir: &Path, format: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("analyze")
        .arg(dir)
        .args(["--format", format])
        .output()
        .unwrap();
    // A written report exits 0, even with Unknown checks or shared failures.
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

fn row(obligation: &Value) -> Row {
    let req = &obligation["stable_requirement"];
    let text = |v: &Value| v.as_str().unwrap().to_owned();
    let state = &obligation["state"];
    let (class, causes) = if let Some(class) = state.get("Resolved") {
        (text(class), Vec::new())
    } else if let Some(causes) = state.get("Unknown") {
        let mut causes: Vec<String> = causes.as_array().unwrap().iter().map(text).collect();
        causes.sort();
        ("Unknown".to_owned(), causes)
    } else {
        panic!("unexpected obligation state {state}");
    };
    (
        text(&req["pred"]),
        text(&req["action"]),
        text(&req["principal_role"]),
        class,
        causes,
    )
}

fn run(dir: &Path) -> Run {
    let json: Value = serde_json::from_str(&analyze(dir, "json")).unwrap();
    let mut rows = Vec::new();
    let mut shared_failures = Vec::new();
    match json["schema"].as_str() {
        // A project with only legacy-route files writes the plain report.
        Some("veryn.analysis/0") => {
            rows.extend(json["obligations"].as_array().unwrap().iter().map(row));
        }
        Some("veryn.analysis/1") => {
            rows.extend(
                json["analysis"]["obligations"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(row),
            );
            for (path, file) in json["shared"].as_object().unwrap() {
                if !file["failure"].is_null() {
                    shared_failures.push((path.clone(), file["failure"].to_string()));
                    continue;
                }
                let report = &file["report"];
                rows.extend(report["obligations"].as_array().unwrap().iter().map(row));
            }
        }
        other => panic!("unexpected schema {other:?}"),
    }
    rows.sort();
    Run {
        rows,
        shared_failures,
    }
}

fn original(path: &str) -> Run {
    let r = run(&fixtures().join(path));
    assert!(r.shared_failures.is_empty(), "{path}");
    r
}

fn twin(name: &str) -> Run {
    let r = run(&twin_dir(name));
    assert!(
        r.shared_failures.is_empty(),
        "{name}: {:?}",
        r.shared_failures
    );
    r
}

/// The twin's multiset of classes (and Unknown causes) equals the original's.
fn same_as(orig: &str, name: &str) -> Run {
    let (o, t) = (original(orig), twin(name));
    assert_eq!(t.rows, o.rows, "{name} against {orig}");
    t
}

fn no_proof(orig: &str, name: &str) {
    let t = same_as(orig, name);
    assert!(!t.rows.is_empty(), "{name}");
    assert_eq!(t.count("EstablishedUnderModel"), 0, "{name}");
}

/// The f03 twins: the original proves, the twin is one Unknown obligation with
/// the same requirement and exactly the pinned causes.
fn f03_pinned(name: &str, causes: &[&str]) {
    let o = original("ts/f03_alt_branch_join");
    assert_eq!(o.count("EstablishedUnderModel"), 1);
    assert_eq!(o.rows.len(), 1);
    let t = twin(name);
    assert_eq!(t.count("EstablishedUnderModel"), 0, "{name}");
    assert_eq!(t.rows.len(), 1, "{name}");
    let (want, got) = (&o.rows[0], &t.rows[0]);
    assert_eq!(
        (&got.0, &got.1, &got.2),
        (&want.0, &want.1, &want.2),
        "{name}"
    );
    assert_eq!(got.3, "Unknown", "{name}");
    assert_eq!(got.4, causes, "{name}");
}

#[test]
fn route_promote_f03_js_relative_unknown() {
    f03_pinned("f03_js", &["OpaqueCall"]);
}

#[test]
fn route_promote_f03_tsx_relative_unknown() {
    f03_pinned("f03_tsx", &["OpaqueCall"]);
}

#[test]
fn route_promote_f03_py_loader_unknown() {
    f03_pinned("f03_py", &["OpaqueCall"]);
}

fn join_establishes(name: &str) {
    let t = same_as("route-promote/join_ts", name);
    assert_eq!(t.rows.len(), 1, "{name}");
    assert_eq!(t.count("EstablishedUnderModel"), 1, "{name}");
}

#[test]
fn route_promote_join_js_establishes() {
    join_establishes("join_js");
}

#[test]
fn route_promote_join_tsx_establishes() {
    join_establishes("join_tsx");
}

#[test]
fn route_promote_join_py_establishes() {
    join_establishes("join_py");
}

/// Guards imported from a module the policy does not name never bind.
fn join_fake(name: &str) {
    let t = twin(name);
    assert_eq!(t.count("EstablishedUnderModel"), 0, "{name}");
    let want: Vec<Row> = original("route-promote/join_ts")
        .rows
        .into_iter()
        .map(|(p, a, r, _, _)| (p, a, r, "Unknown".to_owned(), vec!["OpaqueCall".to_owned()]))
        .collect();
    assert_eq!(t.rows, want, "{name}");
}

#[test]
fn route_promote_join_fake_js_no_proof() {
    join_fake("join_fake_js");
}

#[test]
fn route_promote_join_fake_tsx_no_proof() {
    join_fake("join_fake_tsx");
}

#[test]
fn route_promote_join_fake_py_no_proof() {
    join_fake("join_fake_py");
}

#[test]
fn route_promote_fwr_bare_js_no_proof() {
    no_proof("route-promote/fwr_bare_ts", "fwr_bare_js");
}

#[test]
fn route_promote_fwr_bare_tsx_no_proof() {
    no_proof("route-promote/fwr_bare_ts", "fwr_bare_tsx");
}

#[test]
fn route_promote_fwr_bare_py_no_proof() {
    no_proof("route-promote/fwr_bare_ts", "fwr_bare_py");
}

#[test]
fn route_promote_f01_js_no_proof() {
    no_proof("ts/f01_login_vs_admin", "f01_js");
}

#[test]
fn route_promote_f01_tsx_no_proof() {
    no_proof("ts/f01_login_vs_admin", "f01_tsx");
}

#[test]
fn route_promote_f01_py_no_proof() {
    no_proof("ts/f01_login_vs_admin", "f01_py");
}

/// The f02 twins: the original is a `StaticCandidate`. The shared route has no
/// row loader, so each load may change the principal and the twin is Unknown.
fn f02_pinned(name: &str) {
    let o = original("ts/f02_reassign_invalidates");
    assert_eq!(o.rows.len(), 1);
    assert_eq!(o.count("StaticCandidate"), 1);
    let t = twin(name);
    let (pred, action, role, ..) = o.rows[0].clone();
    let causes = vec!["OpaqueCall".to_owned()];
    let want = (pred, action, role, "Unknown".to_owned(), causes);
    assert_eq!(t.rows, [want], "{name}");
}

#[test]
fn route_promote_f02_js_no_proof() {
    f02_pinned("f02_js");
}

#[test]
fn route_promote_f02_tsx_no_proof() {
    f02_pinned("f02_tsx");
}

#[test]
fn route_promote_f02_py_no_proof() {
    f02_pinned("f02_py");
}

#[test]
fn route_promote_fwr_js_no_proof() {
    no_proof("ts/fwr_wrong_row", "fwr_js");
}

#[test]
fn route_promote_fwr_tsx_no_proof() {
    no_proof("ts/fwr_wrong_row", "fwr_tsx");
}

#[test]
fn route_promote_fwr_py_no_proof() {
    no_proof("ts/fwr_wrong_row", "fwr_py");
}

/// A native-only policy cannot be compiled for the shared route: every
/// promoted file reports the failure, nothing proves, and the report is still
/// written.
fn native_fails_closed(name: &str, grammar: &str, files: &[&str]) {
    let dir = twin_dir(name);
    let r = run(&dir);
    assert!(r.rows.is_empty(), "{name}: {:?}", r.rows);
    let want: Vec<(String, String)> = files
        .iter()
        .map(|f| ((*f).to_owned(), "\"Compile\"".to_owned()))
        .collect();
    assert_eq!(r.shared_failures, want, "{name}");
    let summary = analyze(&dir, "summary");
    for f in files {
        let line =
            format!("shared route failure path=\"{f}\" grammar=\"{grammar}\" failure=Compile\n");
        assert!(summary.contains(&line), "{name}: {summary}");
    }
    assert!(summary.contains(" established=0 "), "{summary}");
    assert!(!summary.contains("EstablishedUnderModel"), "{summary}");
}

#[test]
fn route_promote_native_policy_fails_closed_js() {
    native_fails_closed(
        "native_js",
        "javascript",
        &["src/auth.js", "src/db.js", "src/workspace.js"],
    );
}

#[test]
fn route_promote_native_policy_fails_closed_tsx() {
    native_fails_closed(
        "native_tsx",
        "tsx",
        &["src/auth.tsx", "src/db.tsx", "src/workspace.tsx"],
    );
}

#[test]
fn route_promote_native_policy_fails_closed_py() {
    native_fails_closed(
        "native_py",
        "python",
        &[
            "src/docflow/__init__.py",
            "src/docflow/auth.py",
            "src/docflow/db.py",
            "src/workspace.py",
        ],
    );
}

const README_DEEP: &str = "- Deep analysis covers TypeScript, JavaScript, TSX and Python, each only for a project with policy.toml. On JavaScript and TSX, a guard defined in a JavaScript or TSX file of the analyzed project does not bind yet; on Python, a relatively imported guard is not modeled; on all three, a row from a declared loader is not linked to the key that it was loaded with, so a check of the row does not cover a write by that key. Those obligations stay Unknown. In all four languages, a check before a loop does not cover a write inside the loop, so that write is Unknown too.";

/// Code and prose move together: the promoted list, the README limits line
/// and the limits page name the same deep-analysis languages.
#[test]
fn readme_deep_languages_match_promoted() {
    assert_eq!(PROMOTED, &["javascript", "python", "tsx"]);
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let readme = fs::read_to_string(root.join("README.md")).unwrap();
    assert!(readme.lines().any(|l| l == README_DEEP), "README.md");
    let limits = fs::read_to_string(root.join("docs/limits.md")).unwrap();
    let sentence = README_DEEP.trim_start_matches("- ");
    assert!(limits.contains(sentence), "docs/limits.md");
}

/// The last limit in [`README_DEEP`]. A check of a row from a declared loader covers a write by
/// the key that is read from the row in every language. It covers one by the key that the row
/// was loaded with only in TypeScript.
#[test]
fn a_checked_row_is_linked_to_its_load_key_only_in_typescript() {
    let guard = |callee: &str| {
        format!(
            "[[guard]]\ncallee = {{ {callee} }}\nkind = \"throws\"\nestablishes = {{ pred = \"May\", args = [\"arg:0\", \"arg:1\"] }}\n"
        )
    };
    let rest = r#"[[implies]]
from = "May(p, r)"
to = "Allowed(p, 'update', r)"
[[loader]]
callee = { import = "store", name = "find" }
returns_row = { table = "t", key_arg = 0 }
[[sink]]
callee = { import = "store", name = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.t]
key = "id"
action_for = { UPDATE = "update" }
"#;
    for (ext, lang) in [
        ("ts", None),
        ("js", Some("javascript")),
        ("tsx", Some("tsx")),
        ("py", Some("python")),
    ] {
        let entry = if ext == "py" { "symbol" } else { "export" };
        let mut policy = format!(
            "schema_version = 0\n[[entrypoint]]\nmatch = {{ file = \"src/a.{ext}\", {entry} = \"pay\" }}\nprincipal = \"param:0\"\n"
        );
        policy += &guard("import = \"acl\", name = \"may\"");
        if let Some(lang) = lang {
            policy += &guard(&format!(
                "lang = \"{lang}\", module = \"acl\", name = \"may\""
            ));
        }
        policy += rest;
        for (key, proves) in [("r.id", true), ("k", ext == "ts")] {
            let write = format!("await query(\"UPDATE t SET x = 1 WHERE id = $1\", [{key}])");
            let source = if ext == "py" {
                format!(
                    "from acl import may\nfrom store import query, find\nasync def pay(user, k):\n    r = await find(k)\n    may(user, r)\n    {write}\n"
                )
            } else {
                format!(
                    "import {{ may }} from \"acl\";\nimport {{ query, find }} from \"store\";\nexport async function pay(user, k) {{\n  const r = await find(k);\n  may(user, r);\n  {write};\n}}\n"
                )
            };
            let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
                .join("load_key")
                .join(format!("{ext}-{}", key.replace('.', "_")));
            fs::create_dir_all(dir.join("src")).unwrap();
            fs::write(dir.join("policy.toml"), &policy).unwrap();
            fs::write(dir.join("src").join(format!("a.{ext}")), source).unwrap();
            let found = run(&dir);
            assert!(
                found.shared_failures.is_empty(),
                "{ext}: {:?}",
                found.shared_failures
            );
            assert_eq!(found.rows.len(), 1, "{ext} {key}");
            let (class, causes) = (&found.rows[0].3, &found.rows[0].4);
            if proves {
                assert_eq!(class, "EstablishedUnderModel", "{ext} {key} {causes:?}");
            } else {
                assert_eq!(class, "Unknown", "{ext} {key}");
                assert_eq!(causes, &["OpaqueCall"], "{ext} {key}");
            }
        }
    }
}
