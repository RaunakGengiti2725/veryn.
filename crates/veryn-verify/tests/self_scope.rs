//! A SELECT that is limited to the caller's own rows needs no guard, if the policy
//! declares the path of the caller's id (`principal_id`) and the owner column of the
//! table (`owner`). Every row that must not be a proof has a control that differs only in
//! the thing under test, so a row cannot pass for another reason. The control is a proof. Where
//! it holds a statement that can run code before the read, it is `held_up` instead: the id is
//! still the caller's, and only that statement takes the proof away. Such a test also has a
//! control without the statement, and that one is a proof.
//! All sources are inert synthetic text analyzed in memory.

use std::collections::BTreeSet;
use veryn_core::{
    evidence::{
        AssumptionId::{self, *},
        EvidenceBody, UnknownCause,
    },
    id::RepoPath,
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, SourceFile, project::route_for,
    },
    task::{ResolvedClass, TaskState, VerificationTask},
};
use veryn_verify::{
    cold::{self, classify_project_path},
    policy::{self, PolicyError},
};

const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const FINDING: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);
const FILES: [&str; 4] = ["src/a.ts", "src/a.tsx", "src/a.js", "src/a.py"];
const TS: &str = "src/a.ts";

const ID: &str = "principal_id = \"param:0.user.id\"\n";
const OWNER: &str = "owner = { column = \"user_id\", actions = [\"read\"] }\n";
const LOADER: &str = r#"[[loader]]
callee = { import = "dblib", name = "fetch" }
returns_row = { table = "doc", key_arg = 0 }
"#;

/// A guard that compares two values.
const SAME: &str = r#"[[guard]]
callee = { import = "authlib", name = "same" }
kind = "throws"
establishes = { pred = "Equal", args = ["arg:0", "arg:1"] }
"#;

/// A call that is trusted, but may run a function that it is given.
const LOG: &str = r#"[[non_guard]]
callee = { import = "helpers", name = "log" }
pure = true
"#;

const POLICY: &str = r#"schema_version = 0
[[entrypoint]]
match = { file = "FILE", export = "run" }
principal = "param:0.user"
principal_id = "param:0.user.id"
[[guard]]
callee = { import = "authlib", name = "admin" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
[[implies]]
from = "Admin(p,r)"
to = "Allowed(p,'read',r)"
[[sink]]
callee = { import = "dblib", name = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.doc]
key = "user_id"
alternate_keys = ["id"]
parent_key = "user_id"
owner = { column = "user_id", actions = ["read"] }
action_for = { SELECT = "read", INSERT = "create", UPDATE = "update", DELETE = "delete" }
[sink.tables.person]
key = "id"
owner = { column = "id", actions = ["read"] }
action_for = { SELECT = "read" }
[sink.tables.label]
key = "id"
reference = { kinds = ["SELECT"], reason = "public catalogue" }
action_for = { SELECT = "read" }
[sink.tables.member]
key = "id"
action_for = { SELECT = "read" }
[sink.tables.audit]
key = "id"
action_for = { UPDATE = "note" }
"#;

const READ: &str = r#"await query("SELECT title FROM doc WHERE user_id = $1", [request.user.id])"#;

/// The statement with the caller's id as its only parameter.
fn select(sql: &str) -> String {
    format!(r#"await query("{sql}", [request.user.id])"#)
}

/// The read with another expression as the parameter.
fn read_with(value: &str) -> String {
    READ.replace("request.user.id", value)
}

fn policy_for(file: &str, text: &str) -> String {
    let mut policy = text.replace("FILE", file);
    let lang = match file.rsplit_once('.') {
        Some((_, "tsx")) => "tsx",
        Some((_, "js")) => "javascript",
        Some((_, "py")) => "python",
        _ => return policy,
    };
    // Beside the import guard, which stays: it defines the predicate that `implies` names.
    policy += &format!(
        r#"[[guard]]
callee = {{ lang = "{lang}", module = "authlib", name = "admin" }}
kind = "throws"
establishes = {{ pred = "Admin", args = ["arg:0", "arg:1"] }}
"#
    );
    policy
}

/// The tasks of a handler with these statements, in report order. `tail` follows it.
fn tasks(policy: &str, file: &str, steps: &[&str], tail: &str) -> Vec<VerificationTask> {
    tasks_beside(policy, file, steps, tail, &[])
}

/// The same with more files in the project.
fn tasks_beside(
    policy: &str,
    file: &str,
    steps: &[&str],
    tail: &str,
    beside: &[(&str, &str)],
) -> Vec<VerificationTask> {
    let python = file.ends_with(".py");
    let (indent, end) = if python {
        ("    ", "\n")
    } else {
        ("  ", ";\n")
    };
    let body: String = steps
        .iter()
        .map(|step| format!("{indent}{step}{end}"))
        .collect();
    let source = if python {
        format!(
            "from authlib import admin\nfrom dblib import query, fetch\nfrom helpers import mystery, tick, current\n\nasync def run(request, reply, other):\n{body}{tail}"
        )
    } else {
        format!(
            "import {{ admin }} from \"authlib\";\nimport {{ query, fetch }} from \"dblib\";\nimport {{ mystery, tick, current, log, Box }} from \"helpers\";\nexport async function run(request, reply, other) {{\n{body}}}\n{tail}"
        )
    };
    let snapshot = snapshot(policy, file, &source, beside);
    let report = cold::analyze_project(&snapshot).unwrap();
    report
        .shared()
        .values()
        .inspect(|shared| assert_eq!(shared.failure, None, "{source}"))
        .filter_map(|shared| shared.report.as_ref())
        .chain(report.analysis())
        .flat_map(|report| &report.obligations)
        .map(|finding| finding.task.clone())
        .collect()
}

fn snapshot(policy: &str, file: &str, source: &str, beside: &[(&str, &str)]) -> ProjectSnapshot {
    let entries = beside
        .iter()
        .copied()
        .chain([(file, source)])
        .map(|(file, source)| {
            let path = RepoPath::new(file).unwrap();
            let route = route_for(&path, classify_project_path(&path));
            (
                CapturedPath::from_bytes(file.as_bytes()),
                ProjectEntry::Captured(SourceFile::new(
                    route.grammar().unwrap().clone(),
                    source.as_bytes(),
                )),
            )
        })
        .collect();
    ProjectSnapshot::new(
        Some(PolicySource::new(
            RepoPath::new("veryn.policy.toml").unwrap(),
            policy_for(file, policy),
        )),
        entries,
        Default::default(),
    )
    .unwrap()
}

/// The last obligation of the handler.
fn last(policy: &str, file: &str, steps: &[&str]) -> VerificationTask {
    tasks(policy, file, steps, "")
        .pop()
        .unwrap_or_else(|| panic!("no obligation: {steps:?}"))
}

/// The one obligation of a report. A second answer must not go unread.
fn only(mut tasks: Vec<VerificationTask>, what: &str) -> VerificationTask {
    assert_eq!(tasks.len(), 1, "{what}");
    tasks.remove(0)
}

fn item(task: &VerificationTask) -> &EvidenceBody {
    let mut log = task.ledger.evidence_log();
    let body = log.next().expect("one evidence item").body();
    assert!(log.next().is_none());
    body
}

/// Written out here, so that an assumption left out of the engine's set fails.
fn owner_proof() -> BTreeSet<AssumptionId> {
    BTreeSet::from([
        GuardSemanticsPerPolicy,
        PropertyReadsPure,
        PolicyCompleteForEntry,
        GivenFunctionsLeaveCheckedValues,
        EntryObjectsNotShared,
        DeclaredRowOwner,
    ])
}

fn assert_owner_proof(task: &VerificationTask, what: &str) {
    assert_eq!(task.state, PROOF, "{what}");
    let body = item(task);
    assert_eq!(body.assumptions, owner_proof(), "{what}");
    assert!(body.fact_origins.is_empty(), "{what}");
    assert!(body.path_witness.is_none(), "{what}");
    assert!(body.near_misses.is_empty(), "{what}");
}

/// The answer where the id is the caller's, but something that can run code stands before the
/// read. No other cause is named, so nothing says that the id changed.
fn held_up() -> TaskState {
    TaskState::Unknown(vec![UnknownCause::MayMutation])
}

fn assert_held_up(task: &VerificationTask, what: &str) {
    assert_eq!(task.state, held_up(), "{what}");
    assert!(
        !item(task).assumptions.contains(&DeclaredRowOwner),
        "{what}"
    );
}

/// `never` is no proof and `control` is held up. The answers differ, so what differs between
/// the two handlers was seen.
fn held_up_pair(name: &str, never: &[&str], control: &[&str]) {
    let task = last(POLICY, TS, never);
    assert_ne!(task.state, PROOF, "{name}");
    let control = last(POLICY, TS, control);
    assert_held_up(&control, &format!("{name}, control"));
    assert_ne!(task.state, control.state, "{name}");
}

/// `never` is no proof and `control` is an owner proof, on TypeScript.
fn pair(name: &str, never: &[&str], control: &[&str]) {
    let task = last(POLICY, TS, never);
    assert_ne!(task.state, PROOF, "{name}");
    // A harmless statement in the same place would be held up.
    assert_ne!(task.state, held_up(), "{name}");
    assert!(
        !item(&task).assumptions.contains(&DeclaredRowOwner),
        "{name}"
    );
    assert_owner_proof(&last(POLICY, TS, control), &format!("{name}, control"));
}

#[test]
fn a_read_of_the_callers_own_rows_is_a_proof_in_every_language() {
    for file in FILES {
        assert_owner_proof(&last(POLICY, file, &[READ]), file);
    }
}

/// Without one of the two declarations the answer is a missing guard, as before.
#[test]
fn both_declarations_are_needed() {
    for file in FILES {
        for missing in [ID, OWNER] {
            assert!(POLICY.contains(missing));
            let task = last(&POLICY.replace(missing, ""), file, &[READ]);
            assert_eq!(task.state, FINDING, "{file} without {missing}");
        }
    }
}

/// A guard proof keeps its own evidence, and an obligation keeps its identity.
#[test]
fn a_guarded_read_stays_a_guard_proof() {
    let steps = ["admin(request.user, request.user.id)", READ];
    let task = last(POLICY, TS, &steps);
    assert_eq!(task.state, PROOF);
    let body = item(&task);
    assert_eq!(body.assumptions, BTreeSet::from(AssumptionId::GUARD_PROOF));
    assert_eq!(body.fact_origins.len(), 1);
    let before = last(&POLICY.replace(ID, "").replace(OWNER, ""), TS, &steps);
    assert_eq!(task.id, before.id);
}

#[test]
fn every_spelling_of_the_entry_value_is_a_proof() {
    for steps in [
        &["const id = request.user.id", &read_with("id")][..],
        &["const u = request.user", &read_with("u.id")],
        &["const { user } = request", &read_with("user.id")],
        &[&read_with("request.user!.id")],
        &["const o = { name: other }", READ],
        &["if (request.flag) { return }", READ],
    ] {
        assert_owner_proof(&last(POLICY, TS, steps), &format!("{steps:?}"));
    }
    for step in ["tick()", "await tick()", "request.user.name = other"] {
        assert_held_up(&last(POLICY, TS, &[step, READ]), step);
    }
}

#[test]
fn another_value_is_no_proof() {
    for value in [
        "request.params.id",
        "request.body.userId",
        "request.owner.id",
        "request.user",
        "request.query.as ?? request.user.id",
        "request.query.as || request.user.id",
        "request.query.as ? request.query.as : request.user.id",
    ] {
        pair(value, &[&read_with(value)], &[READ]);
    }
    let by = read_with("id");
    let start = "let id = request.user.id";
    pair(
        "replaced",
        &[start, "id = request.params.id", &by],
        &[start, &by],
    );
    pair(
        "replaced on one branch",
        &[start, "if (request.flag) { id = request.params.id }", &by],
        &[start, &by],
    );
}

/// The statement decides which rows are read, so each of these keeps today's answer.
#[test]
fn only_a_plain_read_of_the_owners_rows_is_a_proof() {
    for sql in [
        "SELECT title FROM doc WHERE user_id = $1 OR id = 5",
        "SELECT title FROM doc WHERE (user_id = $1 OR true)",
        "SELECT title FROM doc WHERE NOT (user_id = $1)",
        "SELECT title FROM doc WHERE user_id <> $1",
        "SELECT title FROM doc WHERE user_id >= $1",
        "SELECT title FROM doc WHERE id = $1",
        "SELECT title FROM doc WHERE NOT (user_id = $1) AND id = $1",
        "SELECT title FROM doc WHERE author_id = $1",
        "SELECT title FROM doc WHERE user_id::text = $1",
        "SELECT title FROM doc WHERE coalesce(user_id, $1) = $1",
        "SELECT title FROM doc WHERE user_id = (SELECT id FROM member WHERE id = $1)",
        "SELECT title, (SELECT count(*) FROM member) FROM doc WHERE user_id = $1",
        "SELECT title FROM doc WHERE user_id = $1 UNION SELECT title FROM doc",
        "WITH x AS (SELECT 1) SELECT title FROM doc WHERE user_id = $1",
        "SELECT leak(id) FROM doc WHERE user_id = $1",
        "SELECT title FROM doc WHERE user_id = $1 FOR UPDATE",
        "UPDATE doc SET title = 'x' WHERE user_id = $1",
        "DELETE FROM doc WHERE user_id = $1",
        "INSERT INTO doc (user_id) VALUES ($1)",
    ] {
        pair(sql, &[&select(sql)], &[READ]);
    }
    assert_owner_proof(
        &last(
            POLICY,
            TS,
            &[&select(
                "SELECT title FROM doc WHERE user_id = $1 AND id = 5",
            )],
        ),
        "a further condition only takes rows away",
    );
}

/// One table only. A second one may hold rows of others, whatever the policy says or
/// does not say about it.
#[test]
fn a_second_table_is_no_proof() {
    for from in [
        "doc d JOIN label l ON l.id = d.label_id",
        "doc d JOIN member m ON m.id = d.member_id",
        "doc d JOIN outside o ON o.id = d.outside_id",
        // A policy table without an action for SELECT.
        "doc d JOIN audit a ON a.id = d.audit_id",
        "doc d JOIN label l ON l.id = d.label_id JOIN outside o ON o.id = d.outside_id",
        "doc d JOIN doc e ON e.id = d.id",
        "doc d JOIN Label l ON l.id = d.label_id",
        "doc d JOIN private.label l ON l.id = d.label_id",
        "doc d, outside o",
    ] {
        let read = |from| select(&format!("SELECT d.title FROM {from} WHERE d.user_id = $1"));
        pair(from, &[&read(from)], &[&read("doc d")]);
    }
    pair(
        "the owner column only in ON",
        &[&select(
            "SELECT d.title FROM doc d JOIN label l ON d.user_id = $1",
        )],
        &[&select("SELECT d.title FROM doc d WHERE d.user_id = $1")],
    );
}

/// The id is read after something changed it, or may have.
#[test]
fn an_id_that_may_have_changed_is_no_proof() {
    for change in [
        "request.user = other",
        "request.user.id = other",
        "request.owner.id = other",
        "reply.id = other",
        "mystery(request)",
        "mystery(request.user)",
        "mystery(request.body)",
        "mystery(reply)",
        "if (request.flag) { mystery(request) }",
        "if (request.flag) { request.user.id = other }",
        "if (request.flag) { new Box(request) }",
        "if (request.flag) { request.user[other] = 1 }",
        "try { request.user.id = other; mystery(1) } catch (e) { tick() }",
        "for (const x of request.items) { request.user.id = x }",
        "while (request.more) { request.user.id = other }",
    ] {
        pair(change, &[change, READ], &[READ]);
    }
    // A local, because the awaited query in the loop already changes request.user.id.
    let start = "let id = request.user.id";
    let read = read_with("id");
    held_up_pair(
        "changed after the read in a loop",
        &[
            start,
            &format!("while (request.more) {{ {read}; id = other }}"),
        ],
        &[start, &format!("while (request.more) {{ {read} }}")],
    );
    pair(
        "changed before the read on a branch",
        &[
            start,
            &format!("if (request.more) {{ id = other; {read} }}"),
        ],
        &[
            start,
            &format!("if (request.more) {{ {read}; id = other }}"),
        ],
    );
    // The first query is given the id in an array, and its await counts as a change of
    // every object of the caller. A name keeps the value.
    let save = "const id = request.user.id";
    held_up_pair(
        "read again after an awaited query",
        &[READ, READ],
        &[save, &read, &read],
    );
    assert_owner_proof(&last(POLICY, TS, &[save, &read]), "the first query");
}

/// A helper of the same file that no summary describes, called on one branch.
#[test]
fn a_helper_that_may_change_the_id_is_no_proof() {
    let tail = "function helper(r) { r.user.id = r.query.as; mystery(r) }\n";
    let steps = ["if (request.flag) { helper(request) }", READ];
    let found = tasks(POLICY, TS, &steps, tail);
    assert!(!found.is_empty());
    assert!(found.iter().all(|task| task.state != PROOF));
}

/// The answer after `step` on one branch, with `tail` behind the handler. The other branch
/// has no unknown call, so a missing guard is a finding there and the rule is asked.
fn on_a_branch(first: &[&str], step: &str, tail: &str) -> VerificationTask {
    let policy = format!("{POLICY}{LOG}");
    let branch = format!("if (request.flag) {{ {step} }}");
    let steps = [first, &[&branch, READ]].concat();
    tasks(&policy, TS, &steps, tail)
        .pop()
        .unwrap_or_else(|| panic!("no obligation: {steps:?}"))
}

/// `never` is a finding, so the comparison was reached and said no. An Unknown would show
/// nothing about it. In `control` the comparison said yes, and the call holds the proof up.
fn finding_pair(name: &str, never: &VerificationTask, control: &VerificationTask) {
    assert_eq!(never.state, FINDING, "{name}");
    assert_held_up(control, &format!("{name}, control"));
}

/// An owner proof has no facts that a call could take away. It rests on the value alone,
/// so a function that may run has to give the id a new value.
#[test]
fn a_function_that_may_change_the_id_is_no_proof() {
    let change = "const f = () => { request.user.id = other }";
    let reads = "const f = () => request.user.id";
    finding_pair(
        "given to a modeled call",
        &on_a_branch(&[change], "log(f)", ""),
        &on_a_branch(&[reads], "log(f)", ""),
    );
    // The unknown call already changes these two by itself.
    finding_pair(
        "given to unknown code first",
        &on_a_branch(&[change], "mystery(f); log(1)", ""),
        &on_a_branch(&["const f = () => 1"], "mystery(f); log(1)", ""),
    );
    finding_pair(
        "a caught value",
        &on_a_branch(
            &[],
            "try { mystery(request.user) } catch (e) { log(e) }",
            "",
        ),
        &on_a_branch(&[], "try { mystery(1) } catch (e) { log(e) }", ""),
    );
    assert_owner_proof(&on_a_branch(&[], "", ""), "a branch without a call");
}

/// The helper calls nothing. For `r.user` its own write decides. A write to a field of
/// `r.user` has no parameter as its object, so the call counts as unknown code.
#[test]
fn a_helper_that_writes_a_level_of_the_path_is_no_proof() {
    let after = |body: &str| {
        let tail = format!("function put(r, v) {{ {body} }}\n");
        on_a_branch(&[], "put(request, other)", &tail)
    };
    finding_pair("r.user", &after("r.user = v"), &after("r.name = v"));
    finding_pair(
        "r.user.id",
        &after("r.user.id = v"),
        &after("const z = r.user.id"),
    );
    let idle = "function put(r, v) { r.user.id = v }\n";
    assert_owner_proof(&on_a_branch(&[], "", idle), "a helper that is not called");
    // The price of that: the name is not the id, but this is no proof either.
    assert_eq!(after("r.user.name = v").state, FINDING);
}

/// A value that the handler compared with the id is another value. Only the id counts, and
/// only the id is named in the requirement.
#[test]
fn a_value_that_equals_the_id_is_not_the_id() {
    let same = "if (request.params.id !== request.user.id) { return }";
    held_up_pair(
        "compared",
        &[same, &read_with("request.params.id")],
        &[same, READ],
    );
    let named = "if (request.params.id) { return }";
    pair(
        "not compared",
        &[named, &read_with("request.params.id")],
        &[named, READ],
    );

    // Only a guard of the policy makes two values equal for the engine. After `same` each
    // of the two is a candidate where the other one is the resource.
    let policy = format!("{POLICY}{SAME}");
    let tail = "import { same } from \"authlib\";\n";
    let answer = |read: &str| {
        let steps = ["same(request.params.id, request.user.id)", read];
        tasks(&policy, TS, &steps, tail).pop().unwrap()
    };
    let never = answer(&read_with("request.params.id"));
    let control = answer(READ);
    finding_pair("equal by a guard", &never, &control);
    assert_eq!(never.requirement.candidates.len(), 2);
    let control = tasks(&policy, TS, &[READ], tail).pop().unwrap();
    assert_owner_proof(&control, "equal by a guard, without it");
    assert_eq!(control.requirement.candidates.len(), 1);
}

/// The same changes in the other languages, in statements they share.
#[test]
fn a_changed_id_is_no_proof_in_any_language() {
    for file in FILES {
        // Outside TypeScript a write to any field is not modeled, whatever its name is.
        for change in ["request.user.id = other", "mystery(request)"] {
            let task = last(POLICY, file, &[change, READ]);
            assert_ne!(task.state, PROOF, "{file}: {change}");
            assert_ne!(task.state, held_up(), "{file}: {change}");
        }
        assert_held_up(&last(POLICY, file, &["mystery(1)", READ]), file);
        assert_owner_proof(&last(POLICY, file, &[READ]), file);
    }
}

/// A query in a helper is not in the entry function, even with the caller's id.
#[test]
fn a_query_in_a_helper_is_no_proof() {
    let read = read_with("id");
    let tail = format!("async function load(id) {{ {read}; }}\n");
    let found = tasks(POLICY, TS, &["await load(request.user.id)"], &tail);
    assert!(!found.is_empty());
    assert!(found.iter().all(|task| task.state != PROOF));
}

/// Both reads bind the caller's id, so the comparison alone would be a proof. The rule
/// answers only a missing guard.
#[test]
fn an_unknown_answer_stays_unknown() {
    let unknown = |name: &str, steps: &[&str]| {
        let state = last(POLICY, TS, steps).state;
        assert!(matches!(state, TaskState::Unknown(_)), "{name}: {state:?}");
    };
    let save = "const id = request.user.id";
    let read = read_with("id");
    unknown("an unknown call", &[save, "mystery(request)", &read]);
    assert_owner_proof(
        &last(POLICY, TS, &[save, &read]),
        "an unknown call, control",
    );

    // The first answer is a missing guard. The search for a check of a row with the same
    // key then ends as Unknown, and the rule comes after it. The row comes from a helper of
    // the file, and `same` says that its id is the caller's.
    let policy = format!("{POLICY}{SAME}");
    let tail = "import { same } from \"authlib\";\nfunction make(a) { return { id: a }; }\n";
    let answer = |steps: &[&str]| tasks(&policy, TS, steps, tail).pop().unwrap();
    let read = select("SELECT name FROM person WHERE id = $1");
    let row = "const w = make(1)";
    let same = "same(w.id, request.user.id)";
    let check = "admin(request.user, w)";
    let state = answer(&[row, same, check, &read]).state;
    assert!(
        matches!(state, TaskState::Unknown(_)),
        "the retry: {state:?}"
    );
    assert_held_up(&answer(&[row, same, &read]), "the retry, no check");
    assert_held_up(&answer(&[row, check, &read]), "the retry, other id");
    let plain = "const w = { id: 1 }";
    assert_owner_proof(&answer(&[plain, &read]), "the retry, no call");
}

/// The object of a declared loader may be the caller's own user object. No policy with a
/// loader gets an owner proof, whatever the handler does.
#[test]
fn a_policy_with_a_loader_gets_no_owner_proof() {
    let policy = format!("{POLICY}{LOADER}");
    assert_eq!(last(&policy, TS, &[READ]).state, FINDING);
    assert_owner_proof(&last(POLICY, TS, &[READ]), "without the loader");
    let load = "const row = await fetch(1)";
    for steps in [
        &[load, "row.id = 1", READ][..],
        &[load, "if (request.flag) { row.id = 1 }", READ],
        &[load, "mystery(row)", READ],
        &[load, "const two = await fetch(1)", "two.id = 5", READ],
        &["const id = request.user.id", load, "row.id = 1", READ],
    ] {
        assert_ne!(last(&policy, TS, steps).state, PROOF, "{steps:?}");
    }
}

/// A loader binds on TypeScript only, but the policy declares it for the whole project.
#[test]
fn a_declared_loader_rules_out_the_owner_proof_in_every_language() {
    let policy = format!("{POLICY}{LOADER}");
    for file in FILES {
        let one = |policy: &str| only(tasks(policy, file, &[READ], ""), file);
        assert_eq!(one(&policy).state, FINDING, "{file}");
        assert_owner_proof(&one(POLICY), file);
    }
}

/// The answers differ, so the inputs that a report names must differ too.
#[test]
fn a_declared_loader_changes_the_full_policy_version_and_the_project_digest() {
    let with = format!("{POLICY}{LOADER}");
    for file in FILES {
        let version = |policy: &str| {
            let parsed = policy::parse_project(&policy_for(file, policy)).unwrap();
            *parsed.version()
        };
        let digest = |policy: &str| *snapshot(policy, file, "", &[]).digest();
        assert_ne!(version(&with), version(POLICY), "{file}");
        assert_ne!(digest(&with), digest(POLICY), "{file}");
    }
}

/// `./store` names two modules here, so the loader binds nowhere. It is still declared.
#[test]
fn a_loader_that_names_two_modules_rules_out_the_owner_proof() {
    let load = "import { fetch } from \"./store\";\nexport const load = fetch;\n";
    let store = "export function fetch(key) { return key; }\n";
    let beside = [
        ("src/b.ts", load),
        ("src/store.ts", store),
        ("src/sub/b.ts", load),
        ("src/sub/store.ts", store),
    ];
    let policy = format!("{POLICY}{}", LOADER.replace("dblib", "./store"));
    for file in FILES {
        let one = |policy: &str| only(tasks_beside(policy, file, &[READ], "", &beside), file);
        assert_eq!(one(&policy).state, FINDING, "{file}");
        assert_owner_proof(&one(POLICY), file);
    }
}

/// `current()` is named nowhere in the policy and returns the very object `request.user`.
#[test]
fn a_write_through_the_result_of_an_unnamed_function_is_no_proof() {
    held_up_pair(
        "result is the user object",
        &["const me = current()", "me.id = other", READ],
        &["const me = current()", "me.name = other", READ],
    );
    pair(
        "the user object without the function",
        &["const me = request.user", "me.id = other", READ],
        &["const me = request.user", READ],
    );
}

/// Two rules for one function that disagree about the id decide nothing.
#[test]
fn two_rules_with_different_ids_are_unknown() {
    let policy = |second: &str| {
        format!(
            "{POLICY}[[entrypoint]]\nmatch = {{ file = \"FILE\", symbol = \"run\" }}\nprincipal = \"param:0.user\"\n{second}"
        )
    };
    assert_owner_proof(&last(&policy(ID), TS, &[READ]), "the same id twice");
    for second in ["", "principal_id = \"param:0.user.key\"\n"] {
        let task = last(&policy(second), TS, &[READ]);
        assert!(
            matches!(task.state, TaskState::Unknown(_)),
            "{second}: {:?}",
            task.state
        );
    }
}

#[test]
fn malformed_declarations_are_policy_errors() {
    let policy = POLICY.replace("FILE", TS);
    assert!(policy::parse(&policy).is_ok());
    let id =
        |value: &str| policy::parse(&policy.replace(ID, &format!("principal_id = \"{value}\"\n")));
    for good in ["param:0.user.id", "param:0.user", "param:0.user.a.b.c"] {
        assert!(id(good).is_ok(), "{good}");
    }
    for bad in [
        "param:0",
        "param:0.",
        "param:0.user.",
        "param:0..id",
        "param:0.user!.id",
        "param:0.user.a.b.c.d",
        "param:00.user.id",
        "arg:0.user.id",
    ] {
        assert!(
            matches!(id(bad), Err(PolicyError::MalformedRole { .. })),
            "{bad}"
        );
    }
    for other in ["param:1.user.id", "param:0.owner.id", "param:0.username.id"] {
        assert!(
            matches!(
                id(other),
                Err(PolicyError::PrincipalIdOutsidePrincipal { .. })
            ),
            "{other}"
        );
    }

    let owner = |line: &str| policy::parse(&policy.replace(OWNER, &format!("{line}\n")));
    for bad in [
        "owner = { column = \"id\", actions = [\"read\"] }",
        "owner = { column = \"USER_ID\", actions = [\"read\"] }",
        "owner = { column = \"user_id\", actions = [] }",
        "owner = { column = \"user_id\", actions = [\"update\"] }",
        "owner = { column = \"user_id\", actions = [\"read\", \"read\"] }",
        "owner = { column = \"user_id\" }",
        "owner = { actions = [\"read\"] }",
        "owner = { column = \"user_id\", actions = [\"read\"], reason = \"x\" }",
        "owner = true",
    ] {
        assert!(owner(bad).is_err(), "{bad}");
    }
    // The action of SELECT also stands for a write.
    let shared = policy.replace("UPDATE = \"update\"", "UPDATE = \"read\"");
    assert!(matches!(
        policy::parse(&shared),
        Err(PolicyError::InvalidSinkKey { .. })
    ));
    let reference = format!("{OWNER}reference = {{ kinds = [\"SELECT\"], reason = \"x\" }}\n");
    assert!(matches!(
        policy::parse(&policy.replace(OWNER, &reference)),
        Err(PolicyError::InvalidSinkKey { .. })
    ));
}

/// The keys are written in the canonical document only if a policy uses them.
#[test]
fn a_policy_without_the_keys_keeps_its_document() {
    let policy = POLICY.replace("FILE", TS);
    let with = policy::parse(&policy).unwrap();
    assert!(with.canonical_document().contains("principal_id"));
    assert!(with.canonical_document().contains("owner"));
    let person = "owner = { column = \"id\", actions = [\"read\"] }\n";
    let plain = policy
        .replace(ID, "")
        .replace(OWNER, "")
        .replace(person, "");
    let without = policy::parse(&plain).unwrap();
    assert!(!without.canonical_document().contains("principal_id"));
    assert!(!without.canonical_document().contains("owner"));
    assert_ne!(with.version(), without.version());
}

/// The handler changes something of the user, checks, and reads the caller's own rows. The
/// check answers for a changed user, so it proves nothing. The rows are the caller's own
/// if the id is still the one that the caller came with, but the write of the role and the
/// check stand before the read, so no owner proof is left either.
#[test]
fn a_change_before_a_guarded_read_leaves_no_proof() {
    let guard = "admin(request.user, request.user.id)";
    let kept = last(POLICY, TS, &[guard, READ]);
    assert_eq!(kept.state, PROOF);
    assert!(!item(&kept).fact_origins.is_empty(), "a guard proof");
    assert!(!item(&kept).assumptions.contains(&DeclaredRowOwner));

    // The role is not the id. The answer must not look like a kept check.
    let role = "request.user.role = \"admin\"";
    let changed = last(POLICY, TS, &[role, guard, READ]);
    let expected = TaskState::Unknown(vec![UnknownCause::ContextUnsupported]);
    assert_eq!(changed.state, expected, "role written before the check");
    assert!(item(&changed).fact_origins.is_empty(), "no check is named");
    assert!(!item(&changed).assumptions.contains(&DeclaredRowOwner));
    assert_held_up(&last(POLICY, TS, &[role, READ]), "without the check");
    assert_owner_proof(&last(POLICY, TS, &[READ]), "without the write");

    let read = read_with("id");
    let again = "const id = request.user.id";
    for steps in [
        &["request.user.id = other", guard, READ][..],
        &["if (request.flag) { request.user.id = other }", guard, READ],
        &["mystery(request.user)", guard, READ],
        &["if (request.flag) { mystery(request.user) }", guard, READ],
        // The id is read again from the user that was given away.
        &["mystery(request.user)", guard, again, &read],
        &["mystery(request.user)", again, guard, &read],
        &["cache.user = request.user", "refresh()", guard, READ],
    ] {
        let task = last(POLICY, TS, steps);
        assert_ne!(
            task.state,
            PROOF,
            "{steps:?}: {:?}",
            item(&task).assumptions
        );
    }
    // The owner is declared for reads only. The same check allows the UPDATE here, so
    // without the change it is a guard proof.
    let shared =
        format!("{POLICY}[[implies]]\nfrom = \"Admin(p,r)\"\nto = \"Allowed(p,'update',r)\"\n");
    let update =
        r#"await query("UPDATE doc SET title = $1 WHERE user_id = $2", [other, request.user.id])"#;
    assert_eq!(last(&shared, TS, &[guard, update]).state, PROOF);
    let task = last(&shared, TS, &[role, guard, update]);
    assert!(
        matches!(task.state, TaskState::Unknown(_)),
        "{:?}",
        task.state
    );
}

/// A known limit: an id that was saved before the user was given away is still the right one
/// if it is a text. Nothing here says that it is. It may be an object, and then the call that
/// got the user could change it too.
#[test]
fn an_id_saved_before_the_user_was_given_away_is_a_known_limit() {
    let save = "const id = request.user.id";
    let read = read_with("id");
    let guard = "admin(request.user, id)";
    assert_eq!(last(POLICY, TS, &[save, guard, &read]).state, PROOF);
    let task = last(POLICY, TS, &[save, "mystery(request.user)", guard, &read]);
    assert!(
        matches!(task.state, TaskState::Unknown(_)),
        "{:?}",
        task.state
    );
}
