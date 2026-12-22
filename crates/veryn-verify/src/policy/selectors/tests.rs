use super::*;
use crate::policy::parse;
use veryn_core::snapshot::PolicySource;

const POLICY: &str = r#"schema_version = 0
[[guard]]
callee = { import = "./auth", name = "check" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { import = "@acme/auth", name = "check" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { import = "app.auth", name = "check" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { import = "./nobody", name = "check" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
[[non_guard]]
callee = { import = "./auth", name = "read" }
pure = true
[[sink]]
callee = { import = "./auth", name = "save" }
action = "update"
resource = "arg:0"
"#;

const AUTH: &str =
    "export function check(u, r) {}\nexport function read() {}\nexport function save(r) {}\n";
const USE_REL: &str =
    "import { check, read, save } from \"./auth\";\nimport { check as c } from \"@acme/auth\";\n";

fn snapshot(files: &[(&str, &str, Language)]) -> Snapshot {
    Snapshot::new(
        files
            .iter()
            .map(|(p, t, l)| (RepoPath::new(p).unwrap(), FileEntry::new(*t, *l)))
            .collect(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), POLICY),
    )
}

fn names(policy: &Policy) -> Vec<String> {
    policy
        .guards()
        .iter()
        .map(|g| g.callee.import.clone())
        .chain(
            policy
                .non_guards()
                .iter()
                .map(|g| format!("ng {}", g.callee.import)),
        )
        .chain(
            policy
                .sinks()
                .iter()
                .map(|g| format!("sink {}", g.callee.import)),
        )
        .chain(
            policy
                .explicit_sinks()
                .iter()
                .map(|g| format!("explicit {}", g.callee.import)),
        )
        .collect()
}

const TS: Language = Language::TypeScript;

#[test]
fn single_relative_selector_keeps_every_rule() {
    let policy = parse(POLICY).unwrap();
    let s = snapshot(&[("src/a.ts", USE_REL, TS), ("src/auth.ts", AUTH, TS)]);
    let (restricted, report) = restrict(&policy, &s);
    assert_eq!(restricted, policy);
    let row = &report["./auth"];
    assert!(row.single());
    assert_eq!(row.modules.len(), 1);
    assert!(row.removed.is_empty());
}

#[test]
fn ambiguous_relative_selector_drops_guard_and_non_guard_but_keeps_sink() {
    let policy = parse(POLICY).unwrap();
    let s = snapshot(&[
        ("src/a.ts", USE_REL, TS),
        ("src/auth.ts", AUTH, TS),
        ("src/admin/b.ts", USE_REL, TS),
        ("src/admin/auth.ts", AUTH, TS),
    ]);
    let (restricted, report) = restrict(&policy, &s);
    assert!(!report["./auth"].single());
    assert_eq!(report["./auth"].modules.len(), 2);
    let kept = names(&restricted);
    assert!(!kept.contains(&"./auth".to_owned()), "{kept:?}");
    assert!(!kept.contains(&"ng ./auth".to_owned()), "{kept:?}");
    assert!(kept.contains(&"explicit ./auth".to_owned()), "{kept:?}");
    // Bare and absolute Python selectors keep raw matching.
    assert!(kept.contains(&"@acme/auth".to_owned()), "{kept:?}");
    assert!(kept.contains(&"app.auth".to_owned()), "{kept:?}");
    assert!(!report.contains_key("@acme/auth"));
    assert!(!report.contains_key("app.auth"));
    // A selector nobody imports is left alone.
    assert!(kept.contains(&"./nobody".to_owned()), "{kept:?}");
    assert!(report["./nobody"].importers.is_empty());
    assert_eq!(restricted.version(), policy.version());
    assert_eq!(restricted.entrypoints(), policy.entrypoints());
    assert_eq!(restricted.implications(), policy.implications());
    assert_eq!(restricted.predicates(), policy.predicates());
}

#[test]
fn unresolved_importer_is_ambiguous() {
    let policy = parse(POLICY).unwrap();
    let s = snapshot(&[
        ("src/a.ts", USE_REL, TS),
        ("src/auth.ts", AUTH, TS),
        ("src/admin/b.ts", USE_REL, TS),
    ]);
    let (restricted, report) = restrict(&policy, &s);
    let row = &report["./auth"];
    assert_eq!(row.modules.len(), 1);
    // src/admin/auth is absent: a second lexical target, so ambiguous.
    assert_eq!(row.absent.len(), 1);
    assert!(!row.single() && !row.external());
    assert!(!names(&restricted).contains(&"./auth".to_owned()));
}

#[test]
fn missing_export_drops_only_that_rule() {
    let policy = parse(POLICY).unwrap();
    let s = snapshot(&[
        ("src/a.ts", USE_REL, TS),
        ("src/auth.ts", "export function read() {}\n", TS),
    ]);
    let (restricted, report) = restrict(&policy, &s);
    assert!(report["./auth"].single());
    let kept = names(&restricted);
    assert!(!kept.contains(&"./auth".to_owned()), "{kept:?}");
    assert!(kept.contains(&"ng ./auth".to_owned()), "{kept:?}");
}

#[test]
fn python_and_unresolvable_languages_fail_closed() {
    let policy = parse(POLICY).unwrap();
    let s = snapshot(&[
        ("src/a.ts", USE_REL, TS),
        ("src/auth.ts", AUTH, TS),
        ("tools/x.py", "x = './auth'\n", Language::Python),
    ]);
    let (restricted, report) = restrict(&policy, &s);
    assert!(!report["./auth"].single());
    assert!(!names(&restricted).contains(&"./auth".to_owned()));
}

#[test]
fn a_different_spelling_is_not_an_importer() {
    let policy = parse(POLICY).unwrap();
    let s = snapshot(&[
        ("src/a.ts", USE_REL, TS),
        ("src/auth.ts", AUTH, TS),
        ("src/admin/b.ts", "import { check } from \"../auth\";\n", TS),
    ]);
    let (_, report) = restrict(&policy, &s);
    assert!(report["./auth"].single());
    assert_eq!(report["./auth"].importers.len(), 1);
}

#[test]
fn the_table_does_not_depend_on_insertion_order() {
    let policy = parse(POLICY).unwrap();
    let mut files = vec![
        ("src/a.ts", USE_REL, TS),
        ("src/auth.ts", AUTH, TS),
        ("src/admin/b.ts", USE_REL, TS),
        ("src/admin/auth.ts", AUTH, TS),
        ("src/c.ts", USE_REL, TS),
    ];
    let first = restrict(&policy, &snapshot(&files));
    files.reverse();
    let second = restrict(&policy, &snapshot(&files));
    files.swap(0, 3);
    let third = restrict(&policy, &snapshot(&files));
    assert_eq!(first, second);
    assert_eq!(first, third);
}

const METHOD_POLICY: &str = r#"schema_version = 0
[[guard]]
callee = { import = "./db", name = "db", method = "check" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
"#;

fn method_snapshot(db: &str) -> Snapshot {
    Snapshot::new(
        [
            ("src/a.ts", "import { db } from \"./db\";\n"),
            ("src/db.ts", db),
        ]
        .into_iter()
        .map(|(p, t)| (RepoPath::new(p).unwrap(), FileEntry::new(t, TS)))
        .collect(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), METHOD_POLICY),
    )
}

#[test]
fn explicit_object_export_keeps_a_method_selector() {
    let policy = parse(METHOD_POLICY).unwrap();
    let s = method_snapshot("export const db = { check(u, r) {} };\n");
    let (restricted, report) = restrict(&policy, &s);
    assert!(report["./db"].single(), "{report:?}");
    assert!(report["./db"].removed.is_empty(), "{report:?}");
    assert_eq!(restricted.guards().len(), 1);
}

#[test]
fn star_reexport_does_not_prove_a_method_selector() {
    let policy = parse(METHOD_POLICY).unwrap();
    let s = method_snapshot("export * from \"./elsewhere\";\n");
    let (restricted, report) = restrict(&policy, &s);
    assert_eq!(report["./db"].removed.len(), 1, "{report:?}");
    assert!(restricted.guards().is_empty());
}

#[test]
fn one_absent_target_keeps_raw_matching() {
    let policy = parse(POLICY).unwrap();
    // Two importers in one directory, no auth module in the snapshot.
    let s = snapshot(&[("src/a.ts", USE_REL, TS), ("src/b.ts", USE_REL, TS)]);
    let (restricted, report) = restrict(&policy, &s);
    assert!(report["./auth"].external(), "{report:?}");
    assert!(names(&restricted).contains(&"./auth".to_owned()));
    assert!(names(&restricted).contains(&"ng ./auth".to_owned()));
}

#[test]
fn two_absent_targets_are_ambiguous() {
    let policy = parse(POLICY).unwrap();
    let s = snapshot(&[("src/a.ts", USE_REL, TS), ("src/admin/b.ts", USE_REL, TS)]);
    let (restricted, report) = restrict(&policy, &s);
    assert_eq!(report["./auth"].absent.len(), 2, "{report:?}");
    assert!(!report["./auth"].external());
    assert!(!names(&restricted).contains(&"./auth".to_owned()));
    assert!(names(&restricted).contains(&"explicit ./auth".to_owned()));
}

/// A loader counts as declared only where its import text leads to one module. The languages
/// without a rule for loaders ask the same table as TypeScript.
#[test]
fn an_ambiguous_loader_is_no_declared_loader_in_any_language() {
    use crate::policy::project::ProjectPolicy;
    use veryn_lang::universal::Grammar;
    let find = "export async function find(k) {}\n";
    let load = "import { find } from \"./db\";\n";
    let py_find = "async def find(k):\n    return k\n";
    let py_load = "from .db import find\n";
    for (ext, grammar, language, spec, load, find) in [
        ("ts", None, TS, "./db", load, find),
        ("tsx", Some(Grammar::Tsx), TS, "./db", load, find),
        (
            "js",
            Some(Grammar::Javascript),
            Language::JavaScript,
            "./db",
            load,
            find,
        ),
        (
            "py",
            Some(Grammar::Python),
            Language::Python,
            ".db",
            py_load,
            py_find,
        ),
    ] {
        let text = format!(
            "schema_version = 0\n[[loader]]\ncallee = {{ import = \"{spec}\", name = \"find\" }}\n\
             returns_row = {{ table = \"inv\", key_arg = 0 }}\n"
        );
        let policy = match grammar {
            Some(grammar) => ProjectPolicy::project_grammar(&text, grammar).unwrap(),
            None => parse(&text).unwrap(),
        };
        let callee = veryn_core::ir::Callee::Import {
            specifier: spec.to_owned(),
            imported_name: "find".to_owned(),
            member_path: Vec::new(),
        };
        assert!(policy.row_table(&callee).is_some(), "{ext}");
        let declared = |files: &[(&str, &str)]| {
            let paths: Vec<_> = files
                .iter()
                .map(|(path, text)| (format!("{path}.{ext}"), *text))
                .collect();
            // A relative import of Python needs a package around it.
            let package = ["src", "src/a", "src/b"].map(|dir| format!("{dir}/__init__.py"));
            let package = package.iter().filter(|_| ext == "py");
            let files: Vec<_> = package
                .map(|path| (path.as_str(), "", language))
                .chain(
                    paths
                        .iter()
                        .map(|(path, text)| (path.as_str(), *text, language)),
                )
                .collect();
            let (restricted, _) = restrict(&policy, &snapshot(&files));
            assert_eq!(restricted.version(), policy.version());
            restricted.row_table(&callee).is_some()
        };
        let one = [("src/b/one", load), ("src/b/two", load), ("src/b/db", find)];
        assert!(declared(&one), "{ext}: one module");
        let two = [
            ("src/a/one", load),
            ("src/a/db", find),
            ("src/b/two", load),
            ("src/b/db", find),
        ];
        assert!(!declared(&two), "{ext}: two modules");
        let missing = [("src/a/one", load), ("src/b/two", load), ("src/b/db", find)];
        assert!(!declared(&missing), "{ext}: one of two is not there");
    }
}
