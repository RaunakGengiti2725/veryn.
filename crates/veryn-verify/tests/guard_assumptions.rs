//! A guard proof names the assumptions it rests on. Two of them cover changes that
//! veryn. does not see: a function that it did not see being created (A7), and an object
//! that a called function reaches through a module variable (A8). The handlers of the
//! named cases can be wrong at run time. Their proofs are known limits, so each test
//! checks that the proof names the assumption, not that the handler is correct.
//! All sources are inert synthetic text analyzed in memory.

use std::collections::BTreeSet;
use veryn_core::{
    evidence::{
        AssumptionId::{self, *},
        EvidenceClass, UnknownCause,
    },
    id::RepoPath,
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, SourceFile, project::route_for,
    },
    task::{ResolvedClass, TaskState},
};
use veryn_verify::cold::{self, classify_project_path};

const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const FILES: [&str; 4] = ["src/a.ts", "src/a.tsx", "src/a.js", "src/a.py"];

const POLICY: &str = r#"schema_version = 0
[[entrypoint]]
match = { file = "FILE", export = "run" }
principal = "param:0"
[[guard]]
callee = { import = "authlib", name = "admin" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
[[implies]]
from = "Admin(p,r)"
to = "Allowed(p,'update',r)"
[[sink]]
callee = { import = "dblib", name = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.t]
key = "id"
action_for = { UPDATE = "update" }
[sink.tables.catalogue]
key = "id"
action_for = { SELECT = "read" }
reference = { kinds = ["SELECT"], reason = "public catalogue" }
"#;

const GUARD: &str = "admin(u, ws)";
const WRITE: &str = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, ws.id])"#;

/// The state of the last obligation of a handler with these statements, and the
/// assumptions that its evidence lists.
fn last(file: &str, steps: &[&str]) -> (TaskState, BTreeSet<AssumptionId>) {
    let (source, lang) = if file.ends_with(".py") {
        let body: String = steps.iter().map(|s| format!("    {s}\n")).collect();
        let head = "from authlib import admin\nfrom dblib import query\nfrom helpers import refresh\n\ndef run(u, id, ws, cb, v):\n";
        (format!("{head}{body}"), Some("python"))
    } else {
        let body: String = steps.iter().map(|s| format!("  {s};\n")).collect();
        let head = "import { admin } from \"authlib\";\nimport { query } from \"dblib\";\nimport { refresh } from \"helpers\";\nexport async function run(u, id, ws, cb, v) {\n";
        let lang = match file.rsplit_once('.') {
            Some((_, "tsx")) => Some("tsx"),
            Some((_, "js")) => Some("javascript"),
            _ => None,
        };
        (format!("{head}{body}}}\n"), lang)
    };
    let mut policy = POLICY.replace("FILE", file);
    if let Some(lang) = lang {
        // Beside the import guard, which stays: it defines the predicate that `implies` names.
        policy += &format!(
            r#"[[guard]]
callee = {{ lang = "{lang}", module = "authlib", name = "admin" }}
kind = "throws"
establishes = {{ pred = "Admin", args = ["arg:0", "arg:1"] }}
"#
        );
    }
    let path = RepoPath::new(file).unwrap();
    let route = route_for(&path, classify_project_path(&path));
    let snapshot = ProjectSnapshot::new(
        Some(PolicySource::new(
            RepoPath::new("veryn.policy.toml").unwrap(),
            policy,
        )),
        [(
            CapturedPath::from_bytes(file.as_bytes()),
            ProjectEntry::Captured(SourceFile::new(
                route.grammar().unwrap().clone(),
                source.as_bytes(),
            )),
        )]
        .into(),
        Default::default(),
    )
    .unwrap();
    let report = cold::analyze_project(&snapshot).unwrap();
    let finding = report
        .shared()
        .values()
        .inspect(|shared| assert_eq!(shared.failure, None, "{source}"))
        .filter_map(|shared| shared.report.as_ref())
        .chain(report.analysis())
        .flat_map(|report| &report.obligations)
        .last()
        .unwrap_or_else(|| panic!("no obligation: {source}"));
    let task = &finding.task;
    let mut log = task.ledger.evidence_log();
    let body = log.next().expect("one evidence item").body();
    assert!(log.next().is_none(), "{source}");
    assert_eq!(
        body.class == EvidenceClass::EstablishedUnderModel,
        task.state == PROOF,
        "{source}"
    );
    (task.state.clone(), body.assumptions.clone())
}

/// Written out here, so that an assumption left out of the engine's set fails.
fn guard_proof() -> BTreeSet<AssumptionId> {
    BTreeSet::from([
        GuardSemanticsPerPolicy,
        PropertyReadsPure,
        PolicyCompleteForEntry,
        NoGuardMonkeypatching,
        GivenFunctionsLeaveCheckedValues,
        EntryObjectsNotShared,
    ])
}

#[test]
fn a_guard_proof_lists_every_guard_assumption() {
    for file in FILES {
        assert_eq!(
            last(file, &[GUARD, WRITE]),
            (PROOF, guard_proof()),
            "{file}"
        );
    }
}

/// Known limit: `cb` can change `ws`, and the later write is still a proof.
#[test]
fn a_function_given_with_the_row_is_named_by_a7() {
    let call = r#"query("INSERT INTO log(x) VALUES ($1)", [1], ws, cb)"#;
    for file in FILES {
        let (state, assumptions) = last(file, &[GUARD, call, WRITE]);
        assert_eq!(state, PROOF, "{file}");
        assert!(
            assumptions.contains(&GivenFunctionsLeaveCheckedValues),
            "{file}"
        );
    }
}

/// Known limit: the caller may have created `cb` with the row in it, so the call does not
/// have to be given the row.
#[test]
fn a_parameter_given_alone_is_named_by_a7() {
    let call = r#"query("INSERT INTO log(x) VALUES ($1)", [1], cb)"#;
    for file in FILES {
        let (state, assumptions) = last(file, &[GUARD, call, WRITE]);
        assert_eq!(state, PROOF, "{file}");
        assert!(
            assumptions.contains(&GivenFunctionsLeaveCheckedValues),
            "{file}"
        );
    }
}

/// Known limit: `refresh` can reach the row through a module variable of its own file.
#[test]
fn a_call_that_is_not_given_the_row_is_named_by_a8() {
    for file in FILES {
        let (state, assumptions) = last(file, &[GUARD, "refresh()", WRITE]);
        assert_eq!(state, PROOF, "{file}");
        assert!(assumptions.contains(&EntryObjectsNotShared), "{file}");
    }
}

#[test]
fn an_answer_that_is_no_proof_lists_no_assumption() {
    for file in FILES {
        assert_eq!(
            last(file, &["refresh()", WRITE]),
            (
                TaskState::Resolved(ResolvedClass::StaticCandidate),
                BTreeSet::new()
            ),
            "{file}"
        );
        assert_eq!(
            last(file, &[GUARD, "refresh(ws)", WRITE]),
            (
                TaskState::Unknown(vec![UnknownCause::OpaqueCall]),
                BTreeSet::new()
            ),
            "{file}"
        );
    }
}

/// A read of a declared reference table has no guard and no checked value.
#[test]
fn a_reference_table_proof_lists_only_its_own_assumption() {
    let read = r#"query("SELECT name FROM catalogue WHERE id = $1", [id])"#;
    assert_eq!(
        last("src/a.ts", &[read]),
        (PROOF, BTreeSet::from([DeclaredReferenceTable]))
    );
}
