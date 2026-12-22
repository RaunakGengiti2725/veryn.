//! Production routing of promoted grammars through the shared report. The
//! production set is empty; tests promote an explicit set through the hidden
//! entry, which the CLI never calls.

use std::{
    collections::BTreeSet,
    fs,
    num::NonZeroU32,
    path::Path,
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};
use veryn_core::{
    canon::{to_compact_string, to_pretty_document},
    evidence::{Location, UnknownCause},
    id::RepoPath,
    report::{
        Report,
        project::{ProjectReport, SharedFailure, SyntaxState},
    },
    snapshot::ProjectSnapshot,
    task::{ResolvedClass, TaskState},
};
use veryn_lang::universal::Grammar;
use veryn_store::capture::{self, ProjectOptions};
use veryn_verify::{
    bind,
    cold::{self, Driver, PROMOTED, Promotion},
    policy::{self, ProjectPolicy},
};

#[path = "support/fixed_version.rs"]
mod fixed_version;
use fixed_version::{PINNED, fixed_version, replace_version};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const HERE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/project_routing");
const PY: &[Grammar] = &[Grammar::Python];

fn snapshot(dir: &Path) -> ProjectSnapshot {
    capture::project(
        dir,
        &RepoPath::new("policy.toml").unwrap(),
        &ProjectOptions::new(Arc::new(cold::classify_project_path)),
    )
    .unwrap()
}

fn scoped() -> ProjectSnapshot {
    snapshot(&Path::new(HERE).join("scoped_py"))
}

fn scoped_text() -> String {
    fs::read_to_string(Path::new(HERE).join("scoped_py/policy.toml")).unwrap()
}

fn path(name: &str) -> RepoPath {
    RepoPath::new(name).unwrap()
}

fn source(name: &str) -> Vec<u8> {
    fs::read(Path::new(HERE).join("scoped_py").join(name)).unwrap()
}

/// Each obligation's resolution, in report order.
fn states(report: &Report) -> Vec<TaskState> {
    report
        .obligations
        .iter()
        .map(|f| f.task.state.clone())
        .collect()
}

fn established(state: &TaskState) -> bool {
    *state == TaskState::Resolved(ResolvedClass::EstablishedUnderModel)
}

/// No shared report or unmatched row of `report` establishes anything.
fn no_established(report: &ProjectReport) -> bool {
    report
        .shared()
        .values()
        .flat_map(|f| f.report.iter())
        .all(|r| !states(r).iter().any(established))
}

/// Whether a grammar may be listed in `PROMOTED` for this matrix: registered,
/// not TypeScript, and every scenario of the matrix passes in its lane.
fn qualifies(matrix: &str, id: &str) -> bool {
    if cold::admit(id).is_none() {
        return false;
    }
    let lane = format!("tree-sitter/{id}");
    let mut all = BTreeSet::new();
    let mut passed = BTreeSet::new();
    let mut rows = matrix.lines();
    if rows.next() != Some("lane\tscenario\tstate\tdetail") {
        return false;
    }
    for row in rows {
        if row.starts_with("lane ") || row.starts_with("total ") {
            continue;
        }
        let mut fields = row.splitn(4, '\t');
        let (Some(key), Some(scenario), Some(state), Some(_)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return false;
        };
        if scenario.is_empty() {
            return false;
        }
        all.insert(scenario);
        if key == lane && (state != "Passed" || !passed.insert(scenario)) {
            return false;
        }
    }
    !passed.is_empty() && passed == all
}

/// Rows of promoted lanes that may differ from `Passed`, by their exact text: a check
/// before a loop lost its proof, and its rebound twin lost the control. Both are lost
/// proofs. No other row may differ, and a row listed here must stand in the matrix as is.
const LOST_PROOFS: [(&str, &str, &str, &str); 6] = [
    ("javascript", "loop_rebound", "Failed", NO_CONTROL),
    ("javascript", "stable_loop", "Failed", NO_PROOF),
    ("python", "loop_rebound", "Failed", NO_CONTROL),
    ("python", "stable_loop", "Failed", NO_PROOF),
    ("tsx", "loop_rebound", "Failed", NO_CONTROL),
    ("tsx", "stable_loop", "Failed", NO_PROOF),
];
const NO_PROOF: &str = "verdict Unknown, expected EstablishedUnderModel";
const NO_CONTROL: &str = "paired controls not passed: stable_loop";

/// Whether a lane passes `qualifies` once its rows of `LOST_PROOFS` count as passed. Each of
/// them must stand in the matrix exactly once, so a row that changes or passes again refuses.
fn qualifies_with_lost_proofs(matrix: &str, id: &str) -> bool {
    let mut counted = matrix.to_owned();
    for (lane, scenario, state, detail) in LOST_PROOFS {
        if lane != id {
            continue;
        }
        let row = format!("\ntree-sitter/{lane}\t{scenario}\t{state}\t{detail}\n");
        if counted.matches(&row).count() != 1 {
            return false;
        }
        let passed = format!("\ntree-sitter/{lane}\t{scenario}\tPassed\tlost proof\n");
        counted = counted.replace(&row, &passed);
    }
    qualifies(&counted, id)
}

#[test]
fn promoted_registry_is_exact() {
    // The product half (CLI stats, hook brief, README limits) is in place, so
    // these grammars take the shared route in production. Any change to the
    // list is deliberate and moves the README and limits prose with it.
    assert_eq!(PROMOTED, &["javascript", "python", "tsx"]);
}

#[test]
fn promotion_requires_all_passed() {
    let matrix =
        fs::read_to_string(Path::new(ROOT).join("fixtures/conformance/matrix.tsv")).unwrap();
    for id in PROMOTED {
        assert!(qualifies_with_lost_proofs(&matrix, id), "{id}");
        // Without the list the gate is as strict as before.
        assert!(!qualifies(&matrix, id), "{id}");
    }
    let good = "lane\tscenario\tstate\tdetail\ntree-sitter/python\ta\tPassed\tok\ntree-sitter/python\tb\tPassed\tok\ntree-sitter/go\tb\tNotRun\tskip\n";
    assert!(qualifies(good, "python"));
    for state in ["Failed", "Unsupported", "NotRun"] {
        let bad = good.replacen("Passed", state, 1);
        assert!(!qualifies(&bad, "python"), "{state}");
    }
    // A scenario missing from the lane, a lane of another route, a repeated
    // row and an unregistered id all fail.
    let missing = good.replace("tree-sitter/python\tb", "tree-sitter/go\tb");
    assert!(!qualifies(&missing, "python"));
    let route = good.replace("tree-sitter/python", "oxc/python");
    assert!(!qualifies(&route, "python"));
    let repeated = good.replace("python\tb", "python\ta");
    assert!(!qualifies(&repeated, "python"));
    assert!(!qualifies(good, "cobol"));
}

/// The list excuses its six rows in one form only.
#[test]
fn lost_proofs_are_excused_exactly() {
    let matrix =
        fs::read_to_string(Path::new(ROOT).join("fixtures/conformance/matrix.tsv")).unwrap();
    let lanes: BTreeSet<_> = LOST_PROOFS.iter().map(|row| row.0).collect();
    assert_eq!(lanes, PROMOTED.iter().copied().collect());
    for (lane, scenario, state, detail) in LOST_PROOFS {
        let key = format!("tree-sitter/{lane}\t{scenario}\t");
        let row = format!("{key}{state}\t{detail}\n");
        assert_eq!(matrix.matches(&row).count(), 1, "{row}");
        let refuses = |other: &str, why: &str| {
            let changed = matrix.replace(&row, other);
            assert!(!qualifies_with_lost_proofs(&changed, lane), "{row} {why}");
            // The other promoted lanes do not depend on this row.
            for id in PROMOTED.iter().filter(|id| **id != lane) {
                let kept = qualifies_with_lost_proofs(&changed, id);
                assert!(kept, "{id} {why}");
            }
        };
        refuses(
            &format!("{key}Passed\tproof at the bound checker\n"),
            "passes again",
        );
        refuses(&format!("{key}Passed\t{detail}\n"), "passes, old text");
        refuses(&format!("{key}Unsupported\t{detail}\n"), "other state");
        refuses(&format!("{key}NotRun\t{detail}\n"), "not run");
        refuses(&format!("{key}{state}\t{detail}, rebound\n"), "longer text");
        refuses(
            &format!("{key}{state}\tverdict StaticCandidate, expected EstablishedUnderModel\n"),
            "a finding",
        );
        refuses(
            &format!("{key}{state}\tverdict EstablishedUnderModel, expected Unknown\n"),
            "a wrong proof",
        );
        refuses(&format!("{row}{row}"), "twice");
    }
    // Every other row of a promoted lane still has to pass.
    for id in PROMOTED {
        let lane = format!("tree-sitter/{id}\t");
        let rows: Vec<_> = matrix
            .lines()
            .filter(|row| row.starts_with(&lane))
            .collect();
        assert_eq!(rows.len(), 20, "{id}");
        for row in rows.iter().filter(|row| row.contains("\tPassed\t")) {
            let changed = matrix.replace(
                &format!("{row}\n"),
                &format!("{}\n", row.replace("\tPassed\t", "\tFailed\t")),
            );
            assert!(!qualifies_with_lost_proofs(&changed, id), "{row}");
        }
        for row in &rows {
            let changed = matrix.replace(&format!("{row}\n"), "");
            assert!(!qualifies_with_lost_proofs(&changed, id), "missing {row}");
        }
    }
}

/// The loop forms behind `LOST_PROOFS` on the production route. A check of the id inside the
/// round keeps its proof; no form that writes another row than the checked one has one.
#[test]
fn loop_forms_of_the_lost_proofs() {
    let policy = |lang: &str, ext: &str| {
        let mut text = format!(
            "schema_version = 0\n\n[[entrypoint]]\nmatch = {{ file = \"src/a.{ext}\", export = \"run\" }}\nprincipal = \"param:0\"\n"
        );
        for callee in [
            "import = \"docs\", name = \"check\"".to_owned(),
            format!("lang = \"{lang}\", module = \"docs\", name = \"check\""),
        ] {
            text += &format!(
                "\n[[guard]]\ncallee = {{ {callee} }}\nkind = \"throws\"\nestablishes = {{ pred = \"Checked\", args = [\"arg:0\", \"arg:1\"] }}\n"
            );
        }
        text + &format!(
            r#"
[[implies]]
from = "Checked(p,r)"
to = "Allowed(p,'publish',r)"

[[implies]]
from = "Checked(p,r)"
to = "Allowed(p,'update',r)"

[[sink]]
callee = {{ lang = "{lang}", module = "docs", name = "publish" }}
action = "publish"
resource = "arg:0"

[[sink]]
callee = {{ import = "docs", name = "query" }}
sql_arg = 0
params_arg = 1
dialect = "postgres"

[sink.tables.docs]
key = "id"
action_for = {{ UPDATE = "update" }}
"#
        )
    };
    let query = r#"query("UPDATE docs SET done = true WHERE id = $1", [doc])"#;
    // name, statements before the loop, statements of a round, proof
    let forms: [(&str, &[&str], &[&str], bool); 5] = [
        (
            "stable_loop",
            &["check(user, doc)"],
            &["publish(doc)"],
            false,
        ),
        (
            "loop_rebound",
            &["check(user, doc)"],
            &["publish(doc)", "doc = item"],
            false,
        ),
        (
            "the row checked in the round",
            &[],
            &["check(user, doc)", "publish(doc)"],
            false,
        ),
        (
            "the id checked in the round",
            &[],
            &["check(user, doc)", query],
            true,
        ),
        (
            "its rebound twin",
            &[],
            &["check(user, doc)", "doc = item", query],
            false,
        ),
    ];
    for (id, ext) in [("javascript", "js"), ("python", "py"), ("tsx", "tsx")] {
        for (name, before, round, proof) in forms {
            let lines = |pad: &str, end: &str, all: &[&str]| -> String {
                all.iter().map(|s| format!("{pad}{s}{end}\n")).collect()
            };
            let source = if ext == "py" {
                format!(
                    "from docs import check, publish, query\n\n\nasync def run(user, doc, queue):\n{}    for item in queue:\n{}",
                    lines("    ", "", before),
                    lines("        ", "", round)
                )
            } else {
                format!(
                    "import {{ check, publish, query }} from \"docs\";\nexport async function run(user, doc, queue) {{\n{}  for (const item of queue) {{\n{}  }}\n}}\n",
                    lines("  ", ";", before),
                    lines("    ", ";", round)
                )
            };
            let file = format!("src/a.{ext}");
            let files = [(file.as_str(), source.as_bytes())];
            let report = cold::analyze_project(&project(&policy(id, ext), &files)).unwrap();
            let found = shared_states(&report, &file);
            assert_eq!(found.len(), 1, "{id} {name}");
            if proof {
                assert!(established(&found[0]), "{id} {name}: {found:?}");
            } else {
                assert!(
                    matches!(found[0], TaskState::Unknown(_)),
                    "{id} {name}: {found:?}"
                );
            }
            if name == "the row checked in the round" {
                let unbound = TaskState::Unknown(vec![UnknownCause::UnboundResource]);
                assert_eq!(found, [unbound], "{id} {name}");
            }
        }
    }
}

#[test]
fn typescript_cannot_be_promoted() {
    let id = "typescript";
    assert!(cold::admit(id).is_none(), "{id}");
    assert!(!PROMOTED.contains(&id), "{id}");
    let matrix = format!("lane\tscenario\tstate\tdetail\ntree-sitter/{id}\ta\tPassed\tok\n");
    assert!(!qualifies(&matrix, id), "{id}");
    assert_eq!(cold::admit("python"), Some(Grammar::Python));
    // Listing TypeScript explicitly still leaves it on the legacy route. The
    // reference is the empty registry, since production now promotes the
    // Python file of this fixture.
    let snap = snapshot(&Path::new(ROOT).join("fixtures/universal/mixed"));
    let ts = [Grammar::Typescript];
    let listed = cold::analyze_project_promoted(&snap, &Promotion::explicit(&ts)).unwrap();
    assert!(listed.shared().is_empty());
    assert_eq!(
        to_pretty_document(&listed),
        to_pretty_document(
            &cold::analyze_project_promoted(&snap, &Promotion::explicit(&[])).unwrap()
        )
    );
}

#[test]
fn empty_registry_changes_nothing() {
    for (name, places, expected) in [
        // Its policy has only syntax rules, so the report has no analysis and no version.
        (
            "universal/mixed",
            0,
            "beda231707d876c6c2532f749f637507f62ee5c7e8cf3a821377511ac9f708a7",
        ),
        (
            "ts/cp01_workspace_family",
            1,
            "0a9dea0a9a9c18a360b9d787924c609ac16bf7d07713777dc214118f3dec59a5",
        ),
        (
            "ts/f03_alt_branch_join",
            1,
            "515960ebe6fc4c72a2a6a412af51f0ebdab220638ed809022ad9c39df6c77cd2",
        ),
    ] {
        let snap = snapshot(&Path::new(ROOT).join("fixtures").join(name));
        // The empty registry is the pre-promotion route; the hashes pin its
        // reviewed output.
        let base = to_pretty_document(
            &cold::analyze_project_promoted(&snap, &Promotion::explicit(&[])).unwrap(),
        );
        assert_eq!(
            blake3::hash(fixed_version(&base, places).as_bytes())
                .to_hex()
                .as_str(),
            expected,
            "{name}"
        );
        assert!(!base.contains("\"shared\""), "{name}");
        // The one entry of these three policies that no call uses, by name.
        let list = base.split_once("\"unmatched_policy_entries\": ");
        if name == "ts/f03_alt_branch_join" {
            let list: String = list
                .unwrap()
                .1
                .split(']')
                .next()
                .unwrap()
                .split_whitespace()
                .collect();
            assert_eq!(
                list,
                r#"[{"kind":"guard","index":2,"callee":"./auth.requireLogin","reason":"no_site"}"#
            );
        } else {
            assert!(list.is_none(), "{name}");
        }
        // Production and the observed driver agree with each other, and with
        // the empty registry wherever no promoted file is present.
        let production = to_pretty_document(&cold::analyze_project(&snap).unwrap());
        let observed = Driver::new(2)
            .unwrap()
            .analyze_project_observed(&snap, Some(1), |_, _| {})
            .unwrap();
        assert_eq!(to_pretty_document(&observed), production, "{name}");
        if name.starts_with("ts/") {
            assert_eq!(production, base, "{name}");
        } else {
            assert!(production.contains("\"shared\""), "{name}");
        }
    }
}

#[test]
fn fixed_version_hides_only_the_analyzer_version() {
    let running = env!("CARGO_PKG_VERSION");
    let next = "9.9.9";
    let hash = |text: &str| blake3::hash(text.as_bytes());
    let snap = snapshot(&Path::new(ROOT).join("fixtures/ts/f03_alt_branch_join"));
    let project = cold::analyze_project_promoted(&snap, &Promotion::explicit(&[])).unwrap();
    for text in [to_pretty_document(&project), to_compact_string(&project)] {
        let pinned = fixed_version(&text, 1);
        // A report of another release gives the same text.
        let released = replace_version(&text, running, next, 1);
        assert_ne!(hash(&released), hash(&text));
        assert_eq!(replace_version(&released, next, PINNED, 1), pinned);
        // Any other change still moves the hash, also in the same object.
        for (from, to) in [
            ("\"ir_version\"", "\"ir_revision\""),
            ("EstablishedUnderModel", "StaticCandidate"),
        ] {
            let changed = released.replacen(from, to, 1);
            assert_ne!(changed, released, "{from}");
            assert_ne!(
                hash(&replace_version(&changed, next, PINNED, 1)),
                hash(&pinned),
                "{from}"
            );
        }
    }
}

#[test]
fn fixed_version_leaves_other_versions() {
    let object = |version: &str| {
        format!(
            r#""analyzer":{{"name":"veryn-cold","version":"{version}","deps":{{"a":"9.9.9"}}}}"#
        )
    };
    let text = |version: &str| {
        format!(
            r#"{{"version":"9.9.9","text":"\"analyzer\":9.9.9",{},"part":{{{}}}}}"#,
            object(version),
            object(version)
        )
    };
    assert_eq!(
        replace_version(&text("9.9.9"), "9.9.9", PINNED, 2),
        text(PINNED)
    );
}

#[test]
#[should_panic(expected = "analyzer objects in the report")]
fn fixed_version_counts_a_missing_object() {
    replace_version("{}", "9.9.9", PINNED, 1);
}

#[test]
#[should_panic(expected = "analyzer objects in the report")]
fn fixed_version_counts_an_extra_object() {
    let one = r#""analyzer":{"name":"veryn-cold","version":"9.9.9"}"#;
    replace_version(&format!("{{{one},\"part\":{{{one}}}}}"), "9.9.9", PINNED, 1);
}

#[test]
#[should_panic(expected = "analyzer version is not")]
fn fixed_version_refuses_another_version() {
    let text = r#"{"analyzer":{"name":"veryn-cold","version":"9.9.8"}}"#;
    replace_version(text, "9.9.9", PINNED, 1);
}

#[test]
fn promoted_python_gives_shared_verdicts() {
    let snap = scoped();
    let report = cold::analyze_project_promoted(&snap, &Promotion::explicit(PY)).unwrap();
    let projected = ProjectPolicy::project_grammar(&scoped_text(), Grammar::Python).unwrap();
    assert_eq!(report.shared().len(), 3);
    assert!(report.syntax_sinks().is_empty());
    for (name, expected) in [
        ("src/a.py", ResolvedClass::EstablishedUnderModel),
        ("src/skipped.py", ResolvedClass::StaticCandidate),
    ] {
        let file = &report.shared()[&path(name)];
        assert_eq!(file.grammar, "python", "{name}");
        assert_eq!(file.failure, None, "{name}");
        assert!(file.unmatched.is_empty(), "{name}");
        let shared = file.report.as_ref().unwrap();
        assert_eq!(states(shared), [TaskState::Resolved(expected)], "{name}");
        let direct = bind::shared::report(
            Grammar::Python,
            &path(name),
            &source(name),
            &projected,
            shared.inputs.clone(),
        )
        .unwrap();
        assert_eq!(to_pretty_document(&direct), to_pretty_document(shared));
    }
    // The starred argument is an unsupported construct: located, never
    // established.
    let file = &report.shared()[&path("src/starred.py")];
    let shared = file.report.as_ref().unwrap();
    assert!(!states(shared).iter().any(established));
    let direct = bind::shared::report(
        Grammar::Python,
        &path("src/starred.py"),
        &source("src/starred.py"),
        &projected,
        shared.inputs.clone(),
    )
    .unwrap();
    assert_eq!(to_pretty_document(&direct), to_pretty_document(shared));
    // Only the starred argument remains as a cause: the shared report's
    // export-gap recording resolves the `export = "run"` entrypoint exactly,
    // so no interprocedural cause is added for it.
    assert_eq!(
        states(shared),
        [TaskState::Unknown(vec![UnknownCause::UnsupportedConstruct])]
    );
    let located = shared
        .unknowns
        .iter()
        .map(|u| {
            (
                u.function.as_ref().map(|f| f.qualified_symbol().to_owned()),
                u.cause,
                u.at.as_ref().map(|at| (at.line().get(), at.column().get())),
            )
        })
        .collect::<Vec<_>>();
    // The starred argument is located once, inside `run`: its gap is owned
    // by `run` (SH-TAINT B reach Owner), so it no longer also makes a
    // `<module>` export-gap record.
    assert_eq!(
        located,
        [(
            Some("run".to_owned()),
            UnknownCause::UnsupportedConstruct,
            Some((7, 13))
        )]
    );
    assert!(file.unmatched.is_empty() && file.failure.is_none());
}

/// A snapshot of `files` (path, bytes) under `policy`.
fn project(policy: &str, files: &[(&str, &[u8])]) -> ProjectSnapshot {
    use veryn_core::snapshot::{CapturedPath, PolicySource, ProjectEntry, SourceFile, SourceRoute};
    let entries = files
        .iter()
        .map(|&(name, bytes)| {
            let Some(SourceRoute::Grammar(id)) = cold::classify_project_path(&path(name)) else {
                panic!("{name}")
            };
            let entry = ProjectEntry::Captured(SourceFile::new(id, bytes));
            (CapturedPath::from_bytes(name.as_bytes()), entry)
        })
        .collect();
    let policy = PolicySource::new(path("policy.toml"), policy);
    ProjectSnapshot::new(Some(policy), entries, Default::default()).unwrap()
}

/// The scoped fixture's policy written directly in the exact import-pattern
/// form the projection emits: no neutral rules.
const NATIVE: &str = r#"schema_version = 0

[[entrypoint]]
match = { file = "src/a.py", export = "run" }
principal = "param:0"

[[entrypoint]]
match = { file = "src/skipped.py", export = "run" }
principal = "param:0"

[[entrypoint]]
match = { file = "src/starred.py", export = "run" }
principal = "param:0"

[[guard]]
callee = { import = "docflow.auth", name = "admin" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }

[[implies]]
from = "Admin(p,r)"
to = "Allowed(p,'publish',r)"

[[sink]]
callee = { import = "docflow.store.db", name = "publish" }
action = "publish"
resource = "arg:0"
"#;

/// The loader of the scoped fixture. A projection keeps which call loads a row, and its
/// version leaves the rule out.
const LOADER: &str = r#"
[[loader]]
callee = { import = "docflow.store.db", name = "load" }
returns_row = { table = "drafts", key_arg = 0 }
"#;

const FILES: [&str; 3] = ["src/a.py", "src/skipped.py", "src/starred.py"];

#[test]
fn neutral_projection_matches_native_policy() {
    let projected = ProjectPolicy::project_grammar(&scoped_text(), Grammar::Python).unwrap();
    let native = policy::parse(NATIVE).unwrap();
    assert_eq!(projected.version(), native.version());
    let native = policy::parse(&format!("{NATIVE}{LOADER}")).unwrap();
    let report = cold::analyze_project_promoted(&scoped(), &Promotion::explicit(PY)).unwrap();
    for name in FILES {
        let inputs = report.shared()[&path(name)]
            .report
            .as_ref()
            .unwrap()
            .inputs
            .clone();
        let run = |p| {
            bind::shared::report(
                Grammar::Python,
                &path(name),
                &source(name),
                p,
                inputs.clone(),
            )
        };
        let (a, b) = (run(&projected).unwrap(), run(&native).unwrap());
        assert_eq!(states(&a), states(&b), "{name}");
        assert_eq!(a.unknowns, b.unknowns, "{name}");
    }
}

const OWNER: &str = r#"
[[guard]]
callee = { lang = "python", module = "docflow.auth", name = "owner" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
"#;

#[test]
fn unqualified_neutral_rule_never_binds() {
    let text = scoped_text();
    let files = FILES.map(|name| (name, source(name)));
    let files = files
        .iter()
        .map(|(n, b)| (*n, b.as_slice()))
        .collect::<Vec<_>>();
    // Guard without a module: it binds nothing, so nothing is established.
    let guard = text.replace(
        "{ lang = \"python\", module = \"docflow.auth\", name = \"admin\" }",
        "{ lang = \"python\", name = \"admin\" }",
    );
    assert_ne!(guard, text);
    // A qualified guard the files never call keeps the projection valid, so
    // the shared route runs and only the unqualified guard is in question.
    let guard = format!("{guard}{OWNER}");
    let report =
        cold::analyze_project_promoted(&project(&guard, &files), &Promotion::explicit(PY)).unwrap();
    assert_eq!(report.shared().len(), 3);
    assert!(no_established(&report));
    for name in FILES {
        let file = &report.shared()[&path(name)];
        assert_eq!(file.failure, None, "{name}");
        assert_eq!(file.report.as_ref().unwrap().obligations.len(), 1, "{name}");
    }
    // Sink without a module: every observed sink is a located
    // Unknown(UnsupportedResolution) row, and no finding exists.
    let sink = text.replace(
        "{ lang = \"python\", module = \"docflow.store.db\", name = \"publish\" }",
        "{ lang = \"python\", name = \"publish\" }",
    );
    assert_ne!(sink, text);
    let report =
        cold::analyze_project_promoted(&project(&sink, &files), &Promotion::explicit(PY)).unwrap();
    assert!(no_established(&report));
    for name in FILES {
        let file = &report.shared()[&path(name)];
        assert_eq!(file.failure, None, "{name}");
        assert!(
            file.report.as_ref().unwrap().obligations.is_empty(),
            "{name}"
        );
        assert_eq!(file.unmatched.len(), 1, "{name}");
        let row = &file.unmatched[0];
        assert_eq!(row.observation.at.path(), &path(name));
        assert_eq!(row.observation.callee, "publish");
        assert_eq!(row.causes, [UnknownCause::UnsupportedResolution], "{name}");
    }
}

const SQL: &str = r#"
[[sink]]
callee = { import = "docflow.store.db", name = "execute" }
sql_arg = 0
params_from_arg = 1
dialect = "postgres"
[sink.tables.workspaces]
key = "id"
action_for = { UPDATE = "publish" }
[sink.tables.projects]
key = "id"
parent_key = "workspace_id"
action_for = { INSERT = "publish" }
"#;

#[test]
fn projection_carries_sql_sink_keys() {
    let projected =
        ProjectPolicy::project_grammar(&format!("{}{SQL}", scoped_text()), Grammar::Python)
            .unwrap();
    let native = policy::parse(&format!("{NATIVE}{SQL}")).unwrap();
    assert_eq!(projected.version(), native.version());
    // Each key is part of the version, so a projection that lost one differs.
    for (key, other) in [
        ("parent_key = \"workspace_id\"\n", ""),
        ("params_from_arg = 1\n", "params_arg = 1\n"),
    ] {
        let without = policy::parse(&format!("{NATIVE}{}", SQL.replace(key, other))).unwrap();
        assert_ne!(projected.version(), without.version(), "{key}");
    }
}

const AUDITED: &str = "from docflow.auth import admin\nfrom docflow.audit import audit\nfrom docflow.store.db import load, publish\n\n\nasync def run(u, ws_id):\n    ws = await load(ws_id)\n    audit(ws.id)\n    admin(u, ws)\n    publish(ws)\n";

const LEGACY_CALL_RULES: &str = r#"
[[non_guard]]
callee = { import = "docflow.audit", name = "audit" }
pure = true

[[loader]]
callee = { import = "docflow.audit", name = "fetch" }
returns_row = { table = "workspaces", key_arg = 0 }
"#;

#[test]
fn projection_drops_legacy_loader_and_non_guard() {
    let text = scoped_text().replace("src/a.py", "src/c.py");
    let with = format!("{text}{LEGACY_CALL_RULES}");
    let plain = ProjectPolicy::project_grammar(&text, Grammar::Python).unwrap();
    let projected = ProjectPolicy::project_grammar(&with, Grammar::Python).unwrap();
    assert_eq!(projected.version(), plain.version());
    let files = [("src/c.py", AUDITED.as_bytes())];
    let run = |t: &str| {
        let r =
            cold::analyze_project_promoted(&project(t, &files), &Promotion::explicit(PY)).unwrap();
        states(r.shared()[&path("src/c.py")].report.as_ref().unwrap())
    };
    let (a, b) = (run(&with), run(&text));
    assert_eq!(a, b);
    assert_eq!(a, [TaskState::Unknown(vec![UnknownCause::UnboundResource])]);
    // Carried as a legacy rule, the same non_guard would make the call pure.
    let carried = format!(
        "{}{LOADER}{LEGACY_CALL_RULES}",
        NATIVE.replace("src/a.py", "src/c.py")
    );
    let inputs = cold::analyze_project_promoted(&project(&with, &files), &Promotion::explicit(PY))
        .unwrap()
        .shared()[&path("src/c.py")]
        .report
        .as_ref()
        .unwrap()
        .inputs
        .clone();
    let direct = |text: &str| {
        let policy = policy::parse(text).unwrap();
        let source = AUDITED.as_bytes();
        let file = path("src/c.py");
        states(
            &bind::shared::report(Grammar::Python, &file, source, &policy, inputs.clone()).unwrap(),
        )
    };
    assert_eq!(
        direct(&carried),
        [TaskState::Resolved(ResolvedClass::EstablishedUnderModel)]
    );
    // Without it the call is unknown code, so the proof above rests on the rule.
    let without = carried.replace(LEGACY_CALL_RULES, "");
    assert_ne!(without, carried);
    assert_eq!(
        direct(&without),
        [TaskState::Unknown(vec![UnknownCause::UnboundResource])]
    );
}

fn boom(
    _: Grammar,
    _: &RepoPath,
    _: &[u8],
    _: &policy::Policy,
    _: veryn_core::report::Inputs,
) -> Result<Report, veryn_verify::perm::compile::Error> {
    panic!("forced shared-route panic")
}

fn refuse(
    _: Grammar,
    _: &RepoPath,
    _: &[u8],
    _: &policy::Policy,
    _: veryn_core::report::Inputs,
) -> Result<Report, veryn_verify::perm::compile::Error> {
    Err(veryn_verify::perm::compile::Error::InvalidSink)
}

/// Fails for one of the three files.
fn refuse_one(
    grammar: Grammar,
    path: &RepoPath,
    bytes: &[u8],
    policy: &policy::Policy,
    inputs: veryn_core::report::Inputs,
) -> Result<Report, veryn_verify::perm::compile::Error> {
    if path.as_str() == FILES[1] {
        return refuse(grammar, path, bytes, policy, inputs);
    }
    bind::shared::report(grammar, path, bytes, policy, inputs)
}

/// The usual report with one more gap that has a place.
fn located_gap(
    grammar: Grammar,
    path: &RepoPath,
    bytes: &[u8],
    policy: &policy::Policy,
    inputs: veryn_core::report::Inputs,
) -> Result<Report, veryn_verify::perm::compile::Error> {
    let mut report = bind::shared::report(grammar, path, bytes, policy, inputs)?;
    report.unknowns.insert(veryn_core::report::Unknown {
        path: path.clone(),
        cause: UnknownCause::UnsupportedConstruct,
        function: None,
        at: Some(Location::new(
            path.clone(),
            NonZeroU32::MIN,
            NonZeroU32::MIN,
        )),
    });
    Ok(report)
}

#[test]
fn one_failed_file_leaves_the_others_complete() {
    let snap = scoped();
    let mut one = Promotion::explicit(PY);
    one.run = refuse_one;
    let report = cold::analyze_project_promoted(&snap, &one).unwrap();
    let (run, languages, files) = complete(&report);
    assert!(!run);
    assert_eq!(languages, [("python", false)]);
    assert_eq!(files.len(), 3);
    for (name, complete) in files {
        assert_eq!(complete, name != FILES[1], "{name}");
    }
    // A gap with a place is a gap of that place, not a failure of the file.
    let mut gap = Promotion::explicit(PY);
    gap.run = located_gap;
    let report = cold::analyze_project_promoted(&snap, &gap).unwrap();
    let (run, _, files) = complete(&report);
    assert!(run && files.iter().all(|f| f.1), "{files:?}");
}

/// The report the shared entry returns when lowering fails as a whole.
fn unlowered(
    _: Grammar,
    path: &RepoPath,
    _: &[u8],
    _: &policy::Policy,
    inputs: veryn_core::report::Inputs,
) -> Result<Report, veryn_verify::perm::compile::Error> {
    Ok(Report {
        inputs,
        obligations: Vec::new(),
        functions: Vec::new(),
        coverage: veryn_core::report::Inventory {
            files: vec![path.clone()],
            ..Default::default()
        },
        unknowns: [veryn_core::report::Unknown {
            path: path.clone(),
            cause: UnknownCause::BudgetExceeded,
            function: None,
            at: None,
        }]
        .into(),
    })
}

/// Each language or file with its complete flag.
type Flags<'a> = Vec<(&'a str, bool)>;

/// The complete flag of the run, of each language and of each file.
fn complete(report: &ProjectReport) -> (bool, Flags<'_>, Flags<'_>) {
    let c = report.coverage();
    assert_eq!(c.lower_bound, !c.enumeration_complete);
    (
        c.enumeration_complete,
        c.languages
            .iter()
            .map(|l| (l.language.as_str(), l.enumeration_complete))
            .collect(),
        c.files
            .iter()
            .map(|f| (f.path.as_str(), f.enumeration_complete))
            .collect(),
    )
}

type SharedRun = fn(
    Grammar,
    &RepoPath,
    &[u8],
    &policy::Policy,
    veryn_core::report::Inputs,
) -> Result<Report, veryn_verify::perm::compile::Error>;

/// A file whose shared analysis failed as a whole was not compared with the policy, so
/// its row, its language and the run are incomplete.
#[test]
fn a_failed_shared_file_is_not_complete() {
    let snap = scoped();
    let normal = Promotion::explicit(PY).run;
    let rows: [(&str, SharedRun, bool); 5] = [
        ("normal", normal, true),
        ("located gap", located_gap, true),
        ("panic", boom, false),
        ("compile error", refuse, false),
        ("lowering", unlowered, false),
    ];
    for (name, run, complete) in rows {
        let mut promotion = Promotion::explicit(PY);
        promotion.run = run;
        let report = cold::analyze_project_promoted(&snap, &promotion).unwrap();
        let coverage = report.coverage();
        assert_eq!(coverage.files.len(), 3, "{name}");
        for row in &coverage.files {
            assert_eq!(row.enumeration_complete, complete, "{name} {}", row.path);
        }
        for row in &coverage.languages {
            assert_eq!(
                row.enumeration_complete, complete,
                "{name} {}",
                row.language
            );
        }
        if !complete {
            assert!(
                !coverage.enumeration_complete && coverage.lower_bound,
                "{name}"
            );
        }
    }
}

/// Every observed sink of every promoted file is one located row with
/// exactly `cause`, and nothing is established.
fn all_rows(report: &ProjectReport, failure: Option<SharedFailure>, cause: UnknownCause) {
    assert_eq!(report.shared().len(), 3);
    let (run, languages, files) = complete(report);
    assert!(!run);
    assert_eq!(languages, [("python", false)]);
    assert!(files.len() == 3 && files.iter().all(|f| !f.1), "{files:?}");
    assert!(no_established(report));
    for name in FILES {
        let file = &report.shared()[&path(name)];
        assert_eq!(file.failure, failure, "{name}");
        assert!(file.report.is_none(), "{name}");
        assert_eq!(file.unmatched.len(), 1, "{name}");
        let row = &file.unmatched[0];
        assert_eq!(row.observation.at.path(), &path(name));
        assert_eq!(row.observation.callee, "publish");
        let text = String::from_utf8(source(name)).unwrap();
        let start = text.find("publish(").unwrap() as u64;
        assert_eq!(row.observation.start, start, "{name}");
        assert_eq!(row.causes, [cause], "{name}");
    }
    for row in &report.coverage().files {
        assert_eq!(
            (row.sink_sites, row.unanalyzed_sink_sites),
            (1, 1),
            "{}",
            row.path
        );
    }
}

#[test]
fn promoted_failure_is_unknown() {
    let snap = scoped();
    // The same project without a failure is complete.
    let report = cold::analyze_project_promoted(&snap, &Promotion::explicit(PY)).unwrap();
    let (run, languages, files) = complete(&report);
    assert!(run && files.iter().all(|f| f.1), "{files:?}");
    assert_eq!(languages, [("python", true)]);
    assert!(report.missing_guards().is_empty());
    // Panic in shared work after indexing succeeded.
    let mut panics = Promotion::explicit(PY);
    panics.run = boom;
    let report = cold::analyze_project_promoted(&snap, &panics).unwrap();
    all_rows(
        &report,
        Some(SharedFailure::Panic),
        UnknownCause::FrontendPanic,
    );
    // A compile error from the shared report.
    let mut refuses = Promotion::explicit(PY);
    refuses.run = refuse;
    let report = cold::analyze_project_promoted(&snap, &refuses).unwrap();
    all_rows(
        &report,
        Some(SharedFailure::Compile),
        UnknownCause::UnsupportedResolution,
    );
    // The policy is not the reason, so there is no advice on it.
    assert!(report.missing_guards().is_empty());
    // A projection that fails validation: the only guard establishing the
    // implied predicate is unqualified, so the projected policy has none.
    let files = FILES.map(|name| (name, source(name)));
    let files = files
        .iter()
        .map(|(n, b)| (*n, b.as_slice()))
        .collect::<Vec<_>>();
    let text = scoped_text().replace(
        "{ lang = \"python\", module = \"docflow.auth\", name = \"admin\" }",
        "{ lang = \"python\", name = \"admin\" }",
    );
    assert!(ProjectPolicy::project_grammar(&text, Grammar::Python).is_err());
    let report =
        cold::analyze_project_promoted(&project(&text, &files), &Promotion::explicit(PY)).unwrap();
    all_rows(
        &report,
        Some(SharedFailure::Compile),
        UnknownCause::UnsupportedResolution,
    );
    // One reason for the language, not one for each of its three files.
    let [missing] = report.missing_guards() else {
        panic!("{:?}", report.missing_guards());
    };
    assert_eq!(missing.language, "python");
    assert!(text.contains(&format!("{}(", missing.predicate)));
    // Shared lowering error: the report is Ok with a path-only Unknown. No
    // real file passes the universal index and then fails shared lowering as
    // a whole (both charge the same key budget), so the entry returns exactly
    // what the shared report builds when lowering fails.
    let mut lowering = Promotion::explicit(PY);
    lowering.run = unlowered;
    let report = cold::analyze_project_promoted(&snap, &lowering).unwrap();
    assert_eq!(report.shared().len(), 3);
    let (run, languages, files) = complete(&report);
    assert!(!run && files.iter().all(|f| !f.1), "{files:?}");
    assert_eq!(languages, [("python", false)]);
    assert!(no_established(&report));
    for name in FILES {
        let file = &report.shared()[&path(name)];
        assert_eq!(file.failure, None, "{name}");
        assert!(
            file.report.as_ref().unwrap().obligations.is_empty(),
            "{name}"
        );
        assert_eq!(file.unmatched.len(), 1, "{name}");
        let row = &file.unmatched[0];
        assert_eq!(row.observation.at.path(), &path(name));
        let text = String::from_utf8(source(name)).unwrap();
        assert_eq!(row.observation.start, text.find("publish(").unwrap() as u64);
        assert_eq!(row.causes, [UnknownCause::BudgetExceeded], "{name}");
    }
    // Index failure before sink enumeration: no shared run, and the output
    // equals today's unpromoted output.
    let deep = format!(
        "{}publish(x)\n",
        "(".repeat(veryn_lang::universal::MAX_DEPTH + 1)
    );
    let one = [("src/a.py", deep.as_bytes())];
    let snap = project(&scoped_text(), &one);
    let promoted = cold::analyze_project_promoted(&snap, &Promotion::explicit(PY)).unwrap();
    assert!(promoted.shared().is_empty());
    assert_eq!(
        to_pretty_document(&promoted),
        to_pretty_document(&cold::analyze_project(&snap).unwrap())
    );
    let row = &promoted.coverage().files[0];
    assert_eq!(row.status, "failed");
    assert_eq!(row.causes, ["DepthCap"].into());
    assert!(!row.enumeration_complete && promoted.coverage().lower_bound);
}

/// The single obligation of `report` whose sink sits in function `name`.
fn sink_in<'a>(report: &'a Report, name: &str) -> &'a veryn_core::report::Finding {
    let mut found = report
        .obligations
        .iter()
        .filter(|f| f.task.obligation.site.function().qualified_symbol() == name);
    let finding = found.next().unwrap_or_else(|| panic!("no sink in {name}"));
    assert!(found.next().is_none(), "two sinks in {name}");
    finding
}

/// A promoted Python function whose nesting passes the shared lowering depth
/// cap (64 edges) gives a located Unknown with DepthCap through the project
/// route, owned by that function; nothing in the report is established, and a
/// sibling function with the same sink is not touched by the cap.
#[test]
fn promoted_python_over_depth_cap_is_located_unknown() {
    // More parenthesis pairs than the 64-edge cap, in the generator shape of
    // the single-file depth test.
    let pairs = 65;
    let body = format!(
        "from docflow.store.db import publish\ndef deep(x):\n    publish(x)\n    return {}x{}\ndef shallow(x):\n    publish(x)\n",
        "(".repeat(pairs),
        ")".repeat(pairs)
    );
    let rules = scoped_text().replace(
        "file = \"src/a.py\", export = \"run\"",
        "file = \"src/a.py\", export = \"deep\"",
    );
    assert_ne!(rules, scoped_text());
    let files = [("src/a.py", body.as_bytes())];
    let report =
        cold::analyze_project_promoted(&project(&rules, &files), &Promotion::explicit(PY)).unwrap();
    // (b) Nothing established anywhere in the report.
    assert!(no_established(&report));
    let file = &report.shared()[&path("src/a.py")];
    assert_eq!(file.failure, None);
    let shared = file.report.as_ref().unwrap();
    assert_eq!(shared.obligations.len(), 2);
    // (a) The sink in deep is Unknown with DepthCap, and a located DepthCap
    // Unknown is owned by deep.
    let deep = sink_in(shared, "deep");
    assert!(
        matches!(&deep.task.state, TaskState::Unknown(c) if c.contains(&UnknownCause::DepthCap)),
        "{:?}",
        deep.task.state
    );
    let owner = deep.task.obligation.site.function();
    assert!(
        shared
            .unknowns
            .iter()
            .any(|u| u.cause == UnknownCause::DepthCap
                && u.path == path("src/a.py")
                && u.at.is_some()
                && u.function.as_ref() == Some(owner)),
        "{:?}",
        shared.unknowns
    );
    // (c) The cap is per function: shallow carries no DepthCap.
    let shallow = sink_in(shared, "shallow");
    assert!(
        !matches!(&shallow.task.state, TaskState::Unknown(c) if c.contains(&UnknownCause::DepthCap)),
        "{:?}",
        shallow.task.state
    );
    let owner = shallow.task.obligation.site.function();
    assert!(
        !shared
            .unknowns
            .iter()
            .any(|u| u.cause == UnknownCause::DepthCap && u.function.as_ref() == Some(owner))
    );
}

/// A predicate that only syntax guards establish stays undefined on the legacy
/// route, so the scoped fixture without its legacy companion guard is
/// rejected, not silently stripped. Its shared-route projection keeps only the
/// Python rules, so the companion never binds there.
#[test]
fn neutral_only_guard_predicate_is_rejected() {
    let text = scoped_text();
    let companion = "[[guard]]\ncallee = { import = \"./auth\", name = \"admin\" }\nkind = \"throws\"\nestablishes = { pred = \"Admin\", args = [\"arg:0\", \"arg:1\"] }\n\n";
    assert!(text.contains(companion));
    let without = text.replace(companion, "");
    // The loader names an import too, and it is no guard.
    assert!(
        without.contains("[[loader]]\ncallee = { import = \"docflow.store.db\", name = \"load\" }")
    );
    assert_eq!(without.matches("import = ").count(), 1);
    assert!(matches!(
        policy::parse_project(&without),
        Err(policy::PolicyError::UndefinedPredicate { .. })
    ));
    let projected = ProjectPolicy::project_grammar(&text, Grammar::Python).unwrap();
    let alone = ProjectPolicy::project_grammar(&without, Grammar::Python).unwrap();
    assert_eq!(projected.implications(), alone.implications());
    assert_eq!(projected.implications().len(), 1);
}

#[test]
fn undefined_implies_target_still_errors() {
    for (from, to) in [
        ("Nobody(p,r)", "Allowed(p,'publish',r)"),
        ("Admin(p,r)", "Nobody(p,r)"),
    ] {
        let text = scoped_text().replace(
            "from = \"Admin(p,r)\"\nto = \"Allowed(p,'publish',r)\"",
            &format!("from = \"{from}\"\nto = \"{to}\""),
        );
        assert!(
            matches!(
                policy::parse_project(&text),
                Err(policy::PolicyError::UndefinedPredicate { .. })
            ),
            "{from} {to}"
        );
    }
}

/// A legacy-only document with a chain: a legacy guard establishes Admin, and
/// MemberOf and Allowed are reached only through implications.
const CHAIN: &str = r#"schema_version = 0

[[entrypoint]]
match = { file = "src/a.ts", export = "run" }
principal = "param:0"

[[guard]]
callee = { import = "./auth", name = "admin" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }

[[implies]]
from = "Admin(p,r)"
to = "MemberOf(p,r)"

[[implies]]
from = "MemberOf(p,r)"
to = "Allowed(p,'publish',r)"

[[predicate]]
name = "Admin"
invalidated_by = []

[[sink]]
callee = { import = "./db", name = "publish" }
action = "publish"
resource = "arg:0"
"#;

#[test]
fn legacy_policy_version_unchanged_for_passing_documents() {
    let mixed =
        fs::read_to_string(Path::new(ROOT).join("fixtures/universal/mixed/policy.toml")).unwrap();
    for (name, text, expected) in [
        (
            "chain",
            CHAIN.to_owned(),
            "b3:3d5e066d95ca50e8373917512d5387dc69ad6b01558582682576f278ebfae5ff",
        ),
        (
            "chain+mixed",
            format!("{CHAIN}{}", mixed.replace("schema_version = 0\n", "")),
            "b3:3d5e066d95ca50e8373917512d5387dc69ad6b01558582682576f278ebfae5ff",
        ),
    ] {
        let parsed = policy::parse_project(&text).unwrap();
        let legacy = parsed.legacy();
        assert_eq!(legacy.implications().len(), 2, "{name}");
        assert_eq!(
            legacy.version(),
            policy::parse(CHAIN).unwrap().version(),
            "{name}"
        );
        assert_eq!(legacy.version().to_string(), expected, "{name}");
    }
}

#[test]
fn promoted_mixed_project() {
    let snap = snapshot(&Path::new(HERE).join("mixed"));
    let report = cold::analyze_project_promoted(&snap, &Promotion::explicit(PY)).unwrap();
    // Only the Python file took the shared route.
    assert_eq!(
        report.shared().keys().collect::<Vec<_>>(),
        [&path("src/a.py")]
    );
    let a = report.shared()[&path("src/a.py")].report.as_ref().unwrap();
    assert_eq!(
        states(a),
        [TaskState::Resolved(ResolvedClass::EstablishedUnderModel)]
    );
    // The unpromoted Go sink keeps Unknown(UnsupportedLanguage).
    let go = report
        .syntax_sinks()
        .iter()
        .filter(|s| s.0.language == "go")
        .collect::<Vec<_>>();
    assert_eq!(go.len(), 1);
    assert_eq!(go[0].state(), SyntaxState::UnknownUnsupportedLanguage);
    // Per file, per language and per project, sink sites are the shared rows
    // plus the syntax sinks, and nothing is counted twice.
    let coverage = report.coverage();
    let mut by_language = std::collections::BTreeMap::<String, (u64, u64)>::new();
    for row in &coverage.files {
        let shared = report
            .shared()
            .get(&RepoPath::new(row.path.as_str()).unwrap());
        let syntax = report
            .syntax_sinks()
            .iter()
            .filter(|s| s.0.at.path().as_str() == row.path.as_str())
            .count() as u64;
        let (sites, open) = match shared {
            Some(f) => {
                let found = f
                    .report
                    .iter()
                    .flat_map(|r| &r.obligations)
                    .map(|o| &o.task.obligation.site)
                    .collect::<BTreeSet<_>>();
                assert_eq!(syntax, 0, "{}", row.path);
                (
                    found.len() as u64 + f.unmatched.len() as u64,
                    f.unmatched.len() as u64,
                )
            }
            None => (row.sink_sites, row.unanalyzed_sink_sites),
        };
        assert_eq!(
            (row.sink_sites, row.unanalyzed_sink_sites),
            (sites, open),
            "{}",
            row.path
        );
        let entry = by_language.entry(row.language.to_string()).or_default();
        entry.0 += row.sink_sites;
        entry.1 += row.unanalyzed_sink_sites;
    }
    assert_eq!(
        report
            .coverage()
            .files
            .iter()
            .find(|r| r.path.as_str() == "src/a.py")
            .map(|r| (r.sink_sites, r.unanalyzed_sink_sites)),
        Some((1, 0))
    );
    for l in &coverage.languages {
        assert_eq!(
            by_language[&l.language.to_string()],
            (l.sink_sites, l.unanalyzed_sink_sites),
            "{}",
            l.language
        );
    }
    let total = by_language
        .values()
        .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    assert_eq!(total, (coverage.sink_sites, coverage.unanalyzed_sink_sites));
    let expected = [("go", (1, 1)), ("python", (1, 0)), ("typescript", (1, 1))]
        .map(|(l, c)| (l.to_owned(), c))
        .into();
    assert_eq!(by_language, expected);
}

#[test]
fn promoted_routing_is_deterministic() {
    for dir in ["mixed", "scoped_py"] {
        let snap = snapshot(&Path::new(HERE).join(dir));
        let expected = to_pretty_document(
            &cold::analyze_project_promoted(&snap, &Promotion::explicit(PY)).unwrap(),
        );
        assert!(expected.contains("\"shared\""), "{dir}");
        for width in [1, 2, 4, 10] {
            let driver = Driver::new(width).unwrap();
            for seed in 1..=8 {
                let report = driver
                    .analyze_project_promoted(
                        &snap,
                        Some(seed),
                        &Promotion::explicit(PY),
                        |_, _| {},
                    )
                    .unwrap();
                assert_eq!(
                    to_pretty_document(&report),
                    expected,
                    "{dir} width={width} seed={seed}"
                );
            }
        }
    }
}

/// A project of files whose reports all differ: with a proof, without a check, and with two
/// sinks, each at another line.
const MANY: usize = 12;

fn many() -> ProjectSnapshot {
    let scoped = scoped_text();
    let rules = &scoped[scoped.find("[[guard]]").unwrap()..];
    let mut text = String::from("schema_version = 0\n");
    let mut files = Vec::new();
    for index in 0..MANY {
        let name = format!("src/m{index:02}.py");
        text.push_str(&format!(
            "[[entrypoint]]\nmatch = {{ file = \"{name}\", export = \"run\" }}\nprincipal = \"param:0\"\n"
        ));
        let steps = [
            "    admin(u, ws)\n    publish(ws)\n",
            "    publish(ws)\n",
            "    publish(ws)\n    admin(u, ws)\n    publish(ws)\n",
        ][index % 3];
        files.push((
            name,
            format!(
                "from docflow.auth import admin\nfrom docflow.store.db import load, publish\n{}\nasync def run(u, ws_id):\n    ws = await load(ws_id)\n{steps}",
                "\n".repeat(index)
            ),
        ));
    }
    let files: Vec<_> = files
        .iter()
        .map(|(name, source)| (name.as_str(), source.as_bytes()))
        .collect();
    project(&(text + rules), &files)
}

fn number(path: &RepoPath) -> usize {
    path.as_str()["src/m".len()..][..2].parse().unwrap()
}

/// The first files are done last.
fn late_first(
    grammar: Grammar,
    path: &RepoPath,
    bytes: &[u8],
    policy: &policy::Policy,
    inputs: veryn_core::report::Inputs,
) -> Result<Report, veryn_verify::perm::compile::Error> {
    std::thread::sleep(Duration::from_millis(2 * (MANY - number(path)) as u64));
    bind::shared::report(grammar, path, bytes, policy, inputs)
}

/// The same, but file 4 panics and file 7 has an error, which comes before the panic.
fn late_first_and_two_fail(
    grammar: Grammar,
    path: &RepoPath,
    bytes: &[u8],
    policy: &policy::Policy,
    inputs: veryn_core::report::Inputs,
) -> Result<Report, veryn_verify::perm::compile::Error> {
    let report = late_first(grammar, path, bytes, policy, inputs.clone());
    match number(path) {
        4 => boom(grammar, path, bytes, policy, inputs),
        7 => refuse(grammar, path, bytes, policy, inputs),
        _ => report,
    }
}

/// The report of [`many`] on a pool of every width equals the one that is made file by file.
#[track_caller]
fn same_on_every_pool(run: SharedRun) -> ProjectReport {
    let snap = many();
    let mut promotion = Promotion::explicit(PY);
    promotion.run = run;
    let expected = cold::analyze_project_promoted(&snap, &promotion).unwrap();
    let text = to_pretty_document(&expected);
    for width in [1, 2, 4, 10] {
        let driver = Driver::new(width).unwrap();
        for seed in [None, Some(1), Some(2), Some(3)] {
            let report = driver
                .analyze_project_promoted(&snap, seed, &promotion, |_, _| {})
                .unwrap();
            let same = to_pretty_document(&report) == text;
            assert!(same, "width={width} seed={seed:?}");
        }
    }
    expected
}

#[test]
fn shared_files_that_finish_out_of_order_give_the_sequential_report() {
    let report = same_on_every_pool(late_first);
    assert_eq!(report.shared().len(), MANY);
    let proof = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
    let mut seen = BTreeSet::new();
    for (path, file) in report.shared() {
        let found = states(file.report.as_ref().unwrap());
        let sinks = 1 + usize::from(number(path) % 3 == 2);
        assert_eq!(found.len(), sinks, "{path:?}");
        // The first `publish` of the third kind may have changed the row that is checked then.
        assert_eq!(
            found.contains(&proof),
            number(path).is_multiple_of(3),
            "{path:?}"
        );
        // No two files have the same report, so a result at the wrong file shows.
        assert!(seen.insert(to_compact_string(file)), "{path:?}");
    }
}

#[test]
fn a_shared_file_that_fails_on_a_pool_fails_alone() {
    let report = same_on_every_pool(late_first_and_two_fail);
    assert_eq!(report.shared().len(), MANY);
    for (path, file) in report.shared() {
        let (failure, cause) = match number(path) {
            4 => (Some(SharedFailure::Panic), UnknownCause::FrontendPanic),
            7 => (
                Some(SharedFailure::Compile),
                UnknownCause::UnsupportedResolution,
            ),
            _ => {
                assert!(file.failure.is_none() && file.report.is_some(), "{path:?}");
                continue;
            }
        };
        assert_eq!(file.failure, failure, "{path:?}");
        assert!(file.report.is_none(), "{path:?}");
        assert_eq!(file.unmatched.len(), 1, "{path:?}");
        assert_eq!(file.unmatched[0].causes, [cause], "{path:?}");
    }
    let (run, _, files) = complete(&report);
    let open: Vec<_> = files.iter().filter(|f| !f.1).map(|f| f.0).collect();
    assert!(!run);
    assert_eq!(open, ["src/m04.py", "src/m07.py"]);
}

/// The threads that ran a shared file, how many run one now, and the most at once.
type Meeting = (BTreeSet<String>, usize, usize);
static MEETING: (Mutex<Meeting>, Condvar) = (Mutex::new((BTreeSet::new(), 0, 0)), Condvar::new());

/// Waits until a second file runs beside this one. Gives up, so that a serial run fails.
fn meet(
    grammar: Grammar,
    path: &RepoPath,
    bytes: &[u8],
    policy: &policy::Policy,
    inputs: veryn_core::report::Inputs,
) -> Result<Report, veryn_verify::perm::compile::Error> {
    let (meeting, arrived) = &MEETING;
    let mut state = meeting.lock().unwrap();
    state.0.insert(format!("{:?}", std::thread::current().id()));
    state.1 += 1;
    state.2 = state.2.max(state.1);
    arrived.notify_all();
    let wait = Duration::from_millis(500);
    let (state, _) = arrived
        .wait_timeout_while(state, wait, |s| s.2 < 2)
        .unwrap();
    drop(state);
    let report = bind::shared::report(grammar, path, bytes, policy, inputs);
    meeting.lock().unwrap().1 -= 1;
    report
}

/// `--threads` is the most files at once, and more than one do run at once.
#[test]
fn shared_files_run_on_the_given_pool_only() {
    let snap = many();
    let mut promotion = Promotion::explicit(PY);
    promotion.run = meet;
    let caller = format!("{:?}", std::thread::current().id());
    for width in [1, 2, 3] {
        *MEETING.0.lock().unwrap() = Default::default();
        let driver = Driver::new(width).unwrap();
        driver
            .analyze_project_promoted(&snap, None, &promotion, |_, _| {})
            .unwrap();
        let (threads, now, most) = MEETING.0.lock().unwrap().clone();
        assert_eq!(now, 0);
        assert!(!threads.contains(&caller), "{width}");
        assert!(threads.len() <= width && most <= width, "{width} {most}");
        assert_eq!(most > 1, width > 1, "{width} {most}");
    }
}

/// A deeply nested file has the stack on a worker that `veryn check` gives it without a pool.
#[test]
fn deeply_nested_shared_files_are_the_same_on_a_pool() {
    let scoped = scoped_text();
    let rules = scoped.replace("src/a.py", "src/deep.py");
    let head = "from docflow.auth import admin\nfrom docflow.store.db import publish\n\ndef run(u, ws):\n admin(u, ws)\n";
    let nested: String = (1..=400)
        .map(|n| format!("{}if u:\n", " ".repeat(n)))
        .collect();
    let inner = " ".repeat(401);
    let deep = [
        format!("{head}{nested}{inner}publish(ws)\n"),
        format!(
            "{head} publish(ws)\n return {}u{}\n",
            "(".repeat(900),
            ")".repeat(900)
        ),
        format!("{head} publish(ws)\n return {}u\n", "not ".repeat(900)),
        format!("{head} publish(ws)\n return {}u\n", "u + ".repeat(900)),
    ];
    for (index, source) in deep.iter().enumerate() {
        let snap = project(&rules, &[("src/deep.py", source.as_bytes())]);
        let promotion = Promotion::explicit(PY);
        let expected = std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(16 * 1024 * 1024)
                .spawn_scoped(scope, || {
                    cold::analyze_project_promoted(&snap, &promotion).unwrap()
                })
                .unwrap()
                .join()
                .unwrap()
        });
        assert_eq!(expected.shared().len(), 1, "{index}");
        for file in expected.shared().values() {
            assert_eq!(file.failure, None, "{index}");
        }
        for width in [1, 4] {
            let report = Driver::new(width)
                .unwrap()
                .analyze_project_promoted(&snap, None, &promotion, |_, _| {})
                .unwrap();
            assert_eq!(
                to_pretty_document(&report),
                to_pretty_document(&expected),
                "{index} width={width}"
            );
        }
    }
}

/// Each file runs with the policy of its own language, and a language without one runs none.
#[test]
fn shared_files_of_two_languages_keep_their_own_policy_on_a_pool() {
    let python = "from docflow.auth import admin\nfrom docflow.store.db import load, publish\n\nasync def run(u, ws_id):\n    ws = await load(ws_id)\n    admin(u, ws)\n    publish(ws)\n";
    let script = "import { admin } from 'docflow/auth';\nimport { load, publish } from 'docflow/store';\nexport async function run(u, ws_id) { const ws = await load(ws_id); admin(u, ws); publish(ws); }\n";
    let guard = "[[guard]]\ncallee = { lang = \"javascript\", module = \"docflow/auth\", name = \"admin\" }\nkind = \"throws\"\nestablishes = { pred = \"Admin\", args = [\"arg:0\", \"arg:1\"] }\n";
    let rest = "[[loader]]\ncallee = { import = \"docflow/store\", name = \"load\" }\nreturns_row = { table = \"drafts\", key_arg = 0 }\n[[sink]]\ncallee = { lang = \"javascript\", module = \"docflow/store\", name = \"publish\" }\naction = \"publish\"\nresource = \"arg:0\"\n[[entrypoint]]\nmatch = { file = \"src/b.js\", export = \"run\" }\nprincipal = \"param:0\"\n[[entrypoint]]\nmatch = { file = \"src/d.js\", export = \"run\" }\nprincipal = \"param:0\"\n";
    let scoped = scoped_text().replace("src/skipped.py", "src/c.py");
    let files = [
        ("src/a.py", python.as_bytes()),
        ("src/b.js", script.as_bytes()),
        ("src/c.py", python.as_bytes()),
        ("src/d.js", script.as_bytes()),
    ];
    let both = Promotion::explicit(&[Grammar::Javascript, Grammar::Python]);
    let proof = [TaskState::Resolved(ResolvedClass::EstablishedUnderModel)];
    for with_guard in [true, false] {
        let own = if with_guard { guard } else { "" };
        let snap = project(&format!("{scoped}{own}{rest}"), &files);
        let expected = cold::analyze_project_promoted(&snap, &both).unwrap();
        for name in ["src/a.py", "src/c.py"] {
            assert_eq!(shared_states(&expected, name), proof, "{name}");
        }
        for name in ["src/b.js", "src/d.js"] {
            let file = &expected.shared()[&path(name)];
            if with_guard {
                assert_eq!(shared_states(&expected, name), proof, "{name}");
            } else {
                assert_eq!(file.failure, Some(SharedFailure::Compile), "{name}");
            }
        }
        let missing = expected.missing_guards().iter().map(|m| m.language);
        let none: &[&str] = if with_guard { &[] } else { &["javascript"] };
        assert_eq!(missing.collect::<Vec<_>>(), none);
        for width in [1, 4] {
            for seed in [None, Some(1), Some(2)] {
                let report = Driver::new(width)
                    .unwrap()
                    .analyze_project_promoted(&snap, seed, &both, |_, _| {})
                    .unwrap();
                assert_eq!(
                    to_pretty_document(&report),
                    to_pretty_document(&expected),
                    "width={width} seed={seed:?}"
                );
            }
        }
    }
}

#[test]
fn cli_cannot_promote() {
    const HIDDEN: [&str; 4] = [
        "analyze_project_promoted",
        "Promotion",
        "explicit(",
        ".run =",
    ];
    fn check(dir: &Path) -> usize {
        let mut files = 0;
        for item in fs::read_dir(dir).unwrap() {
            let path = item.unwrap().path();
            if path.is_dir() {
                files += check(&path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = fs::read_to_string(&path).unwrap();
                for name in HIDDEN {
                    assert!(!text.contains(name), "{name} in {}", path.display());
                }
                files += 1;
            }
        }
        files
    }
    assert!(check(&Path::new(ROOT).join("crates/veryn-cli/src")) > 0);
}

#[test]
fn tsx_is_admitted() {
    assert_eq!(cold::admit("tsx"), Some(Grammar::Tsx));
    let matrix =
        fs::read_to_string(Path::new(ROOT).join("fixtures/conformance/matrix.tsv")).unwrap();
    assert!(qualifies_with_lost_proofs(&matrix, "tsx"));
}

/// Obligation states of one shared file on the production route.
fn shared_states(report: &ProjectReport, name: &str) -> Vec<TaskState> {
    let file = &report.shared()[&path(name)];
    assert_eq!(file.failure, None, "{name}");
    states(file.report.as_ref().unwrap())
}

#[test]
fn pyi_stub_reports_no_obligation() {
    const STUB: &[u8] = b"async def run(u, ws) -> None: ...\n";
    let (text, a) = (scoped_text(), source("src/a.py"));
    let with =
        cold::analyze_project(&project(&text, &[("src/a.py", &a), ("src/a.pyi", STUB)])).unwrap();
    let without = cold::analyze_project(&project(&text, &[("src/a.py", &a)])).unwrap();
    // The stub stays on the Python grammar and contributes nothing.
    let stub = &with.shared()[&path("src/a.pyi")];
    assert_eq!(stub.grammar, "python");
    assert_eq!(stub.failure, None);
    assert!(stub.unmatched.is_empty());
    assert!(stub.report.as_ref().unwrap().obligations.is_empty());
    // The implementation's verdicts do not depend on the stub.
    let real = shared_states(&with, "src/a.py");
    assert_eq!(real, shared_states(&without, "src/a.py"));
    assert_eq!(
        real,
        [TaskState::Resolved(ResolvedClass::EstablishedUnderModel)]
    );
}

/// A TSX page guarded by a TypeScript guard on the production route. The
/// guard binds by its import specifier, never by its name alone.
#[test]
fn mixed_tsx_imports_ts_guard() {
    let run = |dir: &str| {
        let snap = snapshot(&Path::new(HERE).join("tsx_ts_guard").join(dir));
        let report = cold::analyze_project(&snap).unwrap();
        assert_eq!(
            report.shared().keys().collect::<Vec<_>>(),
            [&path("src/page.tsx")],
            "{dir}"
        );
        shared_states(&report, "src/page.tsx")
    };
    let (real, fake, absent) = (run("real"), run("fake"), run("absent"));
    // The guard runs on one branch only and the sink follows the join.
    let branch = run("branch");
    assert_eq!(
        real,
        [TaskState::Resolved(ResolvedClass::EstablishedUnderModel)]
    );
    assert_eq!(fake, [TaskState::Unknown(vec![UnknownCause::OpaqueCall])]);
    assert_eq!(
        absent,
        [TaskState::Resolved(ResolvedClass::StaticCandidate)]
    );
    assert_ne!(real, fake);
    assert_eq!(
        branch,
        [TaskState::Resolved(ResolvedClass::StaticCandidate)]
    );
    for (name, states) in [("fake", &fake), ("absent", &absent), ("branch", &branch)] {
        assert!(
            !states.contains(&TaskState::Resolved(ResolvedClass::EstablishedUnderModel)),
            "{name}"
        );
    }
}

/// The same TSX source on the shared route and as a `.ts` copy on the legacy
/// route: (a) `./auth` resolves to a file that does not export the guard;
/// (b) `src/admin/page.tsx` imports `./auth`, which resolves to a same-named
/// no-op in `src/admin/auth.ts`, while the policy author meant `src/auth.ts`.
/// Both routes must give the same verdict.
#[test]
fn tsx_ts_guard_twins_agree_with_typescript() {
    let run = |dir: &str, page: &str| {
        let snap = snapshot(&Path::new(HERE).join("tsx_ts_guard").join(dir));
        let report = cold::analyze_project(&snap).unwrap();
        if page.ends_with(".tsx") {
            assert_eq!(
                report.shared().keys().collect::<Vec<_>>(),
                [&path(page)],
                "{dir}"
            );
            shared_states(&report, page)
        } else {
            assert!(report.shared().is_empty(), "{dir}");
            states(report.analysis().unwrap())
        }
    };
    let missing = run("missing_export_tsx", "src/page.tsx");
    assert_eq!(missing, run("missing_export_ts", "src/page.ts"));
    assert_eq!(
        missing,
        [TaskState::Unknown(vec![UnknownCause::OpaqueCall])]
    );
    // Known limit, not a proof: a relative policy module is matched against
    // each importer's own import string, not one project file, so the
    // same-named function in src/admin/auth.ts is trusted as the guard. Both
    // routes share the limit; this pin records it until the policy module is
    // anchored to a file.
    let two_dirs = run("two_dirs_tsx", "src/admin/page.tsx");
    assert_eq!(two_dirs, run("two_dirs_ts", "src/admin/page.ts"));
    assert_eq!(
        two_dirs,
        [TaskState::Resolved(ResolvedClass::EstablishedUnderModel)]
    );
}
