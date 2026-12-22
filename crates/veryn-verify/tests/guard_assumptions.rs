//! A guard proof names the assumptions it rests on. Two of them cover changes that
//! veryn. does not see: a function that it did not see being created (A7), and an object
//! that a called function reaches through a module variable (A8). Between the check and the
//! write such a call takes the proof away. Before the check it does not, and that proof rests
//! on the assumption, so each test checks that the proof names it.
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
[[loader]]
callee = { import = "dblib", name = "fetch" }
returns_row = { table = "t", key_arg = 0 }
"#;

const GUARD: &str = "admin(u, ws)";
const WRITE: &str = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, ws.id])"#;
/// Loads the row, so that it is not an object of the caller.
const LOAD: &str = "const ws = await fetch(id)";

/// The state of the last obligation of a handler with these statements, and the
/// assumptions that its evidence lists. The row is a parameter unless a step is [`LOAD`].
fn last(file: &str, steps: &[&str]) -> (TaskState, BTreeSet<AssumptionId>) {
    let given = if steps.contains(&LOAD) { "row" } else { "ws" };
    let (source, lang) = if file.ends_with(".py") {
        let body: String = steps
            .iter()
            .map(|s| format!("    {}\n", s.trim_start_matches("const ")))
            .collect();
        let head = format!(
            "from authlib import admin\nfrom dblib import query, fetch\nfrom helpers import refresh\n\nasync def run(u, id, {given}, cb, v):\n"
        );
        (format!("{head}{body}"), Some("python"))
    } else {
        let body: String = steps.iter().map(|s| format!("  {s};\n")).collect();
        let head = format!(
            "import {{ admin }} from \"authlib\";\nimport {{ query, fetch }} from \"dblib\";\nimport {{ refresh }} from \"helpers\";\nexport async function run(u, id, {given}, cb, v) {{\n"
        );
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

#[track_caller]
fn unknown(file: &str, steps: &[&str], cause: UnknownCause) {
    let answer = (TaskState::Unknown(vec![cause]), BTreeSet::new());
    assert_eq!(last(file, steps), answer, "{file}\n{steps:?}");
}

/// A call of `call` between the check and the write takes the proof away, whether the row is
/// loaded or a parameter. Before the check and after the write it does not, and the proof
/// lists every assumption, `named` among them. `loaded` is the cause for a loaded row outside
/// TypeScript.
#[track_caller]
fn only_between_counts(call: &str, named: AssumptionId, loaded: UnknownCause) {
    assert!(guard_proof().contains(&named));
    for file in FILES {
        let cause = if file == "src/a.ts" {
            UnknownCause::MayMutation
        } else {
            loaded
        };
        unknown(file, &[LOAD, GUARD, call, WRITE], cause);
        unknown(file, &[GUARD, call, WRITE], UnknownCause::MayMutation);
        for steps in [[LOAD, call, GUARD, WRITE], [LOAD, GUARD, WRITE, call]] {
            assert_eq!(
                last(file, &steps),
                (PROOF, guard_proof()),
                "{file}\n{steps:?}"
            );
        }
    }
}

#[test]
fn a_guard_proof_lists_every_guard_assumption() {
    for file in FILES {
        assert_eq!(
            last(file, &[LOAD, GUARD, WRITE]),
            (PROOF, guard_proof()),
            "{file}"
        );
        // A check of a row that the caller passed says nothing about the stored row.
        unknown(file, &[GUARD, WRITE], UnknownCause::UnboundResource);
    }
}

/// `cb` can change `ws`, which the same call was given.
#[test]
fn a_function_given_with_the_row_takes_the_proof_away() {
    let call = r#"query("INSERT INTO log(x) VALUES ($1)", [1], ws, cb)"#;
    for file in FILES {
        unknown(file, &[LOAD, GUARD, call, WRITE], UnknownCause::MayMutation);
        unknown(file, &[GUARD, call, WRITE], UnknownCause::MayMutation);
        assert_eq!(
            last(file, &[LOAD, GUARD, WRITE, call]),
            (PROOF, guard_proof()),
            "{file}"
        );
    }
}

/// The caller may have created `cb` with an object of its own in it, so the call does not
/// have to be given that object.
#[test]
fn a_parameter_given_alone_is_named_by_a7() {
    let call = r#"query("INSERT INTO log(x) VALUES ($1)", [1], cb)"#;
    only_between_counts(
        call,
        GivenFunctionsLeaveCheckedValues,
        UnknownCause::MayMutation,
    );
}

/// `refresh` can reach an object of the caller through a module variable of its own file.
#[test]
fn a_call_that_is_not_given_the_row_is_named_by_a8() {
    // The policy does not declare `refresh`. Outside TypeScript the wait for the load gave the
    // row to other code, so there the call may have changed it.
    only_between_counts("refresh()", EntryObjectsNotShared, UnknownCause::OpaqueCall);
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
