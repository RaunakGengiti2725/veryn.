//! A helper of the same file that holds the write, called by a handler that made a closure.
//! The helper is analyzed alone and does not know the closure. What the closure can change
//! must not be trusted at the write if something in the helper may run it first, whether the
//! guard is in the handler or in the helper.
//!
//! A write in a helper has no proof at all today, whatever was kept: the way from the check to
//! the write is not visible in one place. So each test pins the exact cause of both closures,
//! and a handler that holds the check and the write itself shows that there only the closure
//! that changes the row takes the proof away. All sources are inert synthetic text.

use veryn_core::{
    evidence::UnknownCause::{self, MayMutation, OpaqueCall, UnboundResource},
    id::RepoPath,
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, SourceFile, project::route_for,
    },
    task::{ResolvedClass, TaskState},
};
use veryn_verify::cold::{self, classify_project_path};

const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);

/// `admin` checks at the call, `adminLater` when its promise is awaited.
const POLICY: &str = r#"schema_version = 0
[[entrypoint]]
match = { file = "FILE", export = "run" }
principal = "param:0"
[[guard]]
callee = { import = "authlib", name = "admin" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { import = "authlib", name = "adminLater" }
kind = "async_throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
[[implies]]
from = "Admin(p,r)"
to = "Allowed(p,'update',r)"
[[loader]]
callee = { import = "dblib", name = "fetch" }
returns_row = { table = "t", key_arg = 0 }
[[sink]]
callee = { import = "dblib", name = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.t]
key = "id"
action_for = { UPDATE = "update" }
[[non_guard]]
callee = { import = "dblib", name = "calc" }
pure = true
"#;

const IMPORTS: &str = r#"import { admin, adminLater } from "authlib";
import { fetch, query, calc } from "dblib";
import { wrap, mystery } from "helpers";
"#;

const GUARD: &str = "admin(u, ws);";
const LOG: &str = r#"query("INSERT INTO log(x) VALUES ($1)", [1]);"#;
const WRITE: &str = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, ws.id]);"#;
const CHANGE: &str = "() => { ws.id = other; }";
const READ: &str = "() => 1";
/// The handler loads the row itself, so that it is not an object of the caller.
const LOAD: &str = "const ws = await fetch(id);";

/// A sink call that writes another table and keeps `value`.
fn keep(value: &str) -> String {
    format!(r#"query("INSERT INTO log(x) VALUES ($1)", [1], {value});"#)
}

/// The state of every obligation in the file, in the order of the report.
fn states_of_source(file: &str, source: &str) -> Vec<TaskState> {
    let path = RepoPath::new(file).unwrap();
    let route = route_for(&path, classify_project_path(&path));
    let mut policy = POLICY.replace("FILE", file);
    let lang = match file.rsplit_once('.') {
        Some((_, "tsx")) => Some("tsx"),
        Some((_, "js")) => Some("javascript"),
        Some((_, "py")) => Some("python"),
        _ => None,
    };
    if let Some(lang) = lang {
        policy = policy.replace(
            r#"{ import = "authlib", name = "admin" }"#,
            &format!(r#"{{ lang = "{lang}", module = "authlib", name = "admin" }}"#),
        );
    }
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
    let states: Vec<_> = report
        .shared()
        .values()
        .inspect(|shared| assert_eq!(shared.failure, None, "{source}"))
        .filter_map(|shared| shared.report.as_ref())
        .chain(report.analysis())
        .flat_map(|report| &report.obligations)
        .map(|obligation| obligation.task.state.clone())
        .collect();
    assert!(!states.is_empty(), "no obligation: {source}");
    states
}

fn states(file: &str, helpers: &str, steps: &[&str]) -> Vec<TaskState> {
    let given = if steps.contains(&LOAD) { "row" } else { "ws" };
    let steps = steps.join("\n");
    states_of_source(
        file,
        &format!(
            "{IMPORTS}{helpers}\nexport async function run(u, id, {given}, other, flag, v) {{\n{steps}\n}}\n"
        ),
    )
}

/// The state of the only obligation, so that no other one goes unseen.
#[track_caller]
fn state(file: &str, helpers: &str, steps: &[&str]) -> TaskState {
    let mut states = states(file, helpers, steps);
    assert_eq!(states.len(), 1, "{helpers}\n{steps:?}\n{states:?}");
    states.remove(0)
}

#[track_caller]
fn proves(helpers: &str, steps: &[&str]) {
    assert_eq!(
        state("src/a.ts", helpers, steps),
        PROOF,
        "{helpers}\n{steps:?}"
    );
}

#[track_caller]
fn unknown(helpers: &str, steps: &[&str], cause: UnknownCause) {
    assert_eq!(
        state("src/a.ts", helpers, steps),
        TaskState::Unknown(vec![cause]),
        "{helpers}\n{steps:?}"
    );
}

/// The write is in a helper, and `CLOSURE` in the steps is a closure. One that changes the row
/// gives the cause `change`. One that only reads has no proof either, only because of the
/// helper, and `MayMutation` says so.
#[track_caller]
fn helper_has_no_proof(helpers: &str, steps: &[&str], change: UnknownCause) {
    for (closure, cause) in [(CHANGE, change), (READ, MayMutation)] {
        let steps = with(steps, closure);
        unknown(helpers, &strs(&steps), cause);
    }
}

/// The helper has no proof when the first step comes first, nor when it comes last.
#[track_caller]
fn helper_has_no_proof_in_any_order(helpers: &str, steps: &[&str]) {
    unknown(helpers, steps, MayMutation);
    unknown(helpers, &[&steps[1..], &steps[..1]].concat(), MayMutation);
}

/// The first step stores `CLOSURE` in an object that the check is about. The store is a change
/// of that object, also of a closure that only reads, and the helper has no proof after it or
/// before it.
#[track_caller]
fn helper_has_no_proof_with_a_store(helpers: &str, steps: &[&str], change: UnknownCause) {
    helper_has_no_proof(helpers, steps, change);
    helper_has_no_proof(helpers, &[&steps[1..], &steps[..1]].concat(), change);
}

/// The twin: the handler loads the row and holds the check and the write itself. There the
/// closure in `steps` takes the proof away with the cause `change` if it changes the row, and
/// does not if it only reads.
#[track_caller]
fn handler_proves_with_a_reader(steps: &[&str], change: UnknownCause) {
    let steps = [&[LOAD], steps].concat();
    unknown("", &strs(&with(&steps, CHANGE)), change);
    proves("", &strs(&with(&steps, READ)));
}

fn with(steps: &[&str], closure: &str) -> Vec<String> {
    steps
        .iter()
        .map(|s| s.replace("CLOSURE", closure))
        .collect()
}

fn strs(steps: &[String]) -> Vec<&str> {
    steps.iter().map(String::as_str).collect()
}

/// A limit that has nothing to do with closures: `CLOSURE` as a reader is Unknown as well.
#[track_caller]
fn unproved(helpers: &str, steps: &[&str]) {
    for closure in [CHANGE, READ] {
        let steps: Vec<_> = steps
            .iter()
            .map(|s| s.replace("CLOSURE", closure))
            .collect();
        let state = state(
            "src/a.ts",
            helpers,
            &steps.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        assert!(
            matches!(state, TaskState::Unknown(_)),
            "{helpers}\n{steps:?}\n{state:?}"
        );
    }
}

/// The body of a helper `save(u, v, ws, o, flag)`.
fn save(body: &[&str]) -> String {
    format!("function save(u, v, ws, o, flag) {{ {} }}", body.join(" "))
}

const SAVE: &str = "save(u, v, ws, other, flag);";

#[test]
fn kept_closure_runs_in_the_helper_after_the_handlers_guard() {
    let kept = keep("CLOSURE");
    let steps = [kept.as_str(), GUARD, SAVE];
    for body in [
        &[LOG, WRITE][..],
        &["admin(u, o);", WRITE],
        &["fetch(1);", WRITE],
        &["if (flag) {", LOG, "}", WRITE],
        &["if (flag) {", LOG, WRITE, "}"],
    ] {
        helper_has_no_proof(&save(body), &steps, MayMutation);
    }
    // A loop in the helper before the write is not analyzed at all.
    let looped = save(&["for (const i of v) {", LOG, "}", WRITE]);
    for closure in [CHANGE, READ] {
        let steps = with(&steps, closure);
        unknown(
            &looped,
            &strs(&steps),
            UnknownCause::InterproceduralNotSupported,
        );
    }
    handler_proves_with_a_reader(&[&kept, GUARD, WRITE, LOG], UnboundResource);
    // A call between the check and the write in the handler: only the cause differs.
    let between = [LOAD, kept.as_str(), GUARD, LOG, WRITE];
    unknown("", &strs(&with(&between, CHANGE)), OpaqueCall);
    unknown("", &strs(&with(&between, READ)), MayMutation);
}

#[test]
fn kept_closure_runs_in_an_async_helper() {
    let kept = keep("CLOSURE");
    let call = "await save(u, v, ws, other, flag);";
    let helper = format!("async {}", save(&[LOG, WRITE]));
    helper_has_no_proof(&helper, &[&kept, GUARD, call], MayMutation);
    let helper = format!("async {}", save(&[GUARD, LOG, WRITE]));
    helper_has_no_proof(&helper, &[&kept, call], MayMutation);
    handler_proves_with_a_reader(&[&kept, GUARD, WRITE], UnboundResource);
}

#[test]
fn kept_closure_runs_in_the_helper_after_its_own_guard() {
    let kept = keep("CLOSURE");
    let steps = [kept.as_str(), SAVE];
    helper_has_no_proof(&save(&[GUARD, LOG, WRITE]), &steps, MayMutation);
    let log = format!("function log() {{ {LOG} }}\n");
    let helpers = log + &save(&[GUARD, "log();", WRITE]);
    helper_has_no_proof(&helpers, &steps, MayMutation);
    let check = format!("function check(u, ws) {{ {GUARD} }}\n");
    let helpers = check + &save(&["check(u, ws);", LOG, WRITE]);
    helper_has_no_proof(&helpers, &steps, MayMutation);
    // The check itself makes the call after it has checked.
    let check = format!("function check(u, ws) {{ {GUARD} {LOG} }}\n");
    let helpers = check + &save(&["check(u, ws);", WRITE]);
    helper_has_no_proof(&helpers, &steps, MayMutation);
    handler_proves_with_a_reader(&[&kept, GUARD, WRITE, LOG], UnboundResource);
}

#[test]
fn kept_closure_runs_while_the_helper_waits_for_its_guard() {
    let kept = keep("CLOSURE");
    let helper = format!("async {}", save(&["await adminLater(u, ws);", WRITE]));
    let call = "await save(u, v, ws, other, flag);";
    helper_has_no_proof(&helper, &[&kept, call], MayMutation);
    helper_has_no_proof_with_a_store(&helper, &["ws.f = CLOSURE;", call], MayMutation);
    let later = "await adminLater(u, ws);";
    handler_proves_with_a_reader(&[&kept, later, WRITE], OpaqueCall);
}

/// One branch checks after the other call and one before it. The proof needs both checks.
#[test]
fn every_check_of_a_join_has_to_outlive_the_closure() {
    let kept = keep("CLOSURE");
    let helper = save(&[
        "if (flag) {",
        LOG,
        GUARD,
        "} else {",
        GUARD,
        LOG,
        "}",
        WRITE,
    ]);
    helper_has_no_proof(&helper, &[&kept, SAVE], MayMutation);
    // In the handler both branches may check, and no call may follow a check.
    let branches = ["if (flag) {", LOG, GUARD, "} else {", GUARD, "}", WRITE].join(" ");
    handler_proves_with_a_reader(&[&kept, &branches], UnboundResource);
}

/// The call that comes after the write in the text runs before the write of the next round.
#[test]
fn loop_in_the_helper_runs_the_closure_before_the_next_write() {
    let kept = keep("CLOSURE");
    let rounds: [&[&str]; 4] = [
        &["while (flag) {", WRITE, LOG, "}"],
        &["do {", WRITE, LOG, "} while (flag);"],
        // The write is a call too, and it may run the closure for the next round.
        &["while (flag) {", WRITE, "}"],
        &["while (flag) {", LOG, "}", WRITE],
    ];
    for body in rounds {
        helper_has_no_proof(&save(body), &[&kept, GUARD, SAVE], MayMutation);
        let own = save(&[&[GUARD], body].concat());
        helper_has_no_proof(&own, &[&kept, SAVE], MayMutation);
        // The same steps in the handler alone have no proof either, because a loop stands
        // between the check and the write.
        let inline = [&[kept.as_str(), GUARD], body].concat().join(" ");
        helper_has_no_proof("", &[&inline], OpaqueCall);
    }
    let kept = keep(CHANGE);
    for body in [
        ["while (flag) {", "calc(1);", "}", WRITE],
        [WRITE, "while (flag) {", LOG, "}"],
    ] {
        helper_has_no_proof_in_any_order(&save(&body), &[&kept, GUARD, SAVE]);
        let own = save(&[&[GUARD], &body[..]].concat());
        helper_has_no_proof_in_any_order(&own, &[&kept, SAVE]);
    }
    let kept = keep("CLOSURE");
    let checked = ["while (flag) {", GUARD, WRITE, LOG, "}"].join(" ");
    handler_proves_with_a_reader(&[&kept, &checked], UnboundResource);
}

/// Every round checks again, and the handler alone has the proof if the closure is given away
/// after the loop. A helper has none in any order.
#[test]
fn check_in_every_round_of_a_loop_in_the_helper_is_lost() {
    let kept = keep("CLOSURE");
    let body = ["while (flag) {", GUARD, WRITE, LOG, "}"];
    helper_has_no_proof(&save(&body), &[&kept, SAVE], MayMutation);
    let (kept, round) = (keep(CHANGE), body.join(" "));
    unknown("", &[LOAD, &kept, &round], UnboundResource);
    proves("", &[LOAD, &round, &kept]);
    // A row that the caller passed has no proof in any order.
    unknown("", &[&kept, &round], UnboundResource);
    unknown("", &[&round, &kept], UnboundResource);
}

/// Two branches check, and only one of them makes a call after its check.
#[test]
fn call_after_only_one_of_two_checks() {
    let kept = keep("CLOSURE");
    let both = |first: &[&str], second: &[&str]| {
        save(
            &[
                &["if (flag) {"],
                first,
                &["} else {"],
                second,
                &["}", WRITE],
            ]
            .concat(),
        )
    };
    let steps = [kept.as_str(), SAVE];
    helper_has_no_proof(&both(&[GUARD, LOG], &[GUARD]), &steps, MayMutation);
    helper_has_no_proof(&both(&[GUARD], &[GUARD, LOG]), &steps, MayMutation);
    let change = keep(CHANGE);
    for helpers in [
        both(&[GUARD], &[GUARD]),
        both(&[LOG, GUARD], &[LOG, GUARD]),
        save(&[GUARD, WRITE, "if (flag) {", LOG, "}"]),
    ] {
        helper_has_no_proof_in_any_order(&helpers, &[&change, SAVE]);
    }
    let branches = ["if (flag) {", LOG, GUARD, "} else {", GUARD, "}", WRITE].join(" ");
    handler_proves_with_a_reader(&[&kept, &branches], UnboundResource);
    proves("", &[LOAD, &branches, &change]);
}

/// A `finally` block can stand at more than one place. TypeScript with one is not proved today, in
/// a helper or not, whatever was kept.
#[test]
fn check_in_a_finally_block_is_no_proof() {
    for closure in [CHANGE, READ] {
        let kept = keep(closure);
        for body in [
            ["try { calc(1); } finally {", GUARD, LOG, "}", WRITE],
            ["try { calc(1); } finally {", GUARD, "}", LOG, WRITE],
            [
                "try { if (flag) { return; } } finally {",
                GUARD,
                "}",
                LOG,
                WRITE,
            ],
        ] {
            let states = states("src/a.ts", &save(&body), &[&kept, SAVE]);
            assert!(!states.contains(&PROOF), "{body:?}\n{states:?}");
        }
    }
}

#[test]
fn write_before_the_next_call_is_not_changed_by_it() {
    let kept = keep(CHANGE);
    for body in [&[WRITE][..], &[WRITE, LOG], &["calc(1);", WRITE]] {
        helper_has_no_proof_in_any_order(&save(body), &[&kept, GUARD, SAVE]);
    }
    for body in [
        &[GUARD, WRITE][..],
        &[LOG, GUARD, WRITE],
        &[GUARD, WRITE, LOG],
    ] {
        helper_has_no_proof_in_any_order(&save(body), &[&kept, SAVE]);
        // The handler alone has the proof if the closure is given away after the write.
        let body = body.join(" ");
        unknown("", &[LOAD, &kept, &body], UnboundResource);
        proves("", &[LOAD, &body, &kept]);
    }
}

#[test]
fn closure_that_an_input_carries() {
    let work = save(&[GUARD, WRITE]);
    for store in [
        "ws.f = CLOSURE;",
        "u.f = CLOSURE;",
        "if (flag) { ws.f = CLOSURE; }",
    ] {
        helper_has_no_proof_with_a_store(&work, &[store, SAVE], MayMutation);
    }
    // The guard is in the handler. One among the inputs counts as run by any helper.
    for helper in [
        save(&[WRITE]),
        save(&["calc(o);", WRITE]),
        save(&[&keep("o"), WRITE]),
    ] {
        helper_has_no_proof_with_a_store(&helper, &["ws.f = CLOSURE;", GUARD, SAVE], OpaqueCall);
        helper_has_no_proof(&helper, &["other.f = CLOSURE;", GUARD, SAVE], OpaqueCall);
        let given = [GUARD, "save(u, v, ws, CLOSURE, flag);"];
        helper_has_no_proof(&helper, &given, OpaqueCall);
    }
    helper_has_no_proof_in_any_order(&work, &["ws.f = () => ws.id;", SAVE]);
    // In the handler a store before the check costs the proof for both closures, and a store
    // after the write only for the one that changes the row.
    let store = [LOAD, "ws.f = CLOSURE;", GUARD, WRITE];
    unknown("", &strs(&with(&store, CHANGE)), OpaqueCall);
    unknown("", &strs(&with(&store, READ)), UnboundResource);
    handler_proves_with_a_reader(&[GUARD, WRITE, "ws.f = CLOSURE;"], OpaqueCall);
}

/// The closure is written into an object that has no name here, because `box` put the row into
/// its result. Any object that a helper is given may then lead to the closure.
#[test]
fn closure_in_an_object_without_a_name() {
    let boxed = "function box(row) { return { row: row }; }\n".to_owned();
    let store = "const o = box(ws); o.row.f = CLOSURE;";
    let helpers = boxed.clone() + &save(&[WRITE]);
    helper_has_no_proof(&helpers, &[store, GUARD, SAVE], OpaqueCall);
    let helpers = boxed.clone() + &save(&[GUARD, WRITE]);
    helper_has_no_proof(&helpers, &[store, SAVE], MayMutation);
    // The handler alone loses the proof if the store comes first, and keeps it otherwise.
    let store = store.replace("CLOSURE", READ);
    unknown(&boxed, &[LOAD, &store, GUARD, WRITE], UnboundResource);
    proves(&boxed, &[LOAD, GUARD, WRITE, &store]);
}

#[test]
fn closure_that_another_helper_made() {
    let hold = format!(
        "function hold(f) {{ {} }}\nfunction put(ws, o) {{ ws.f = () => {{ ws.id = o; }}; }}\n",
        keep("f")
    );
    helper_has_no_proof(
        &(hold.clone() + &save(&[LOG, WRITE])),
        &["hold(CLOSURE);", GUARD, SAVE],
        MayMutation,
    );
    let work = hold.clone() + &save(&[GUARD, WRITE]);
    helper_has_no_proof_in_any_order(&work, &["put(ws, other);", SAVE]);
    // The next round of the loop comes after the store. A call in a loop is not proved today.
    unproved(
        &work,
        &["for (const i of v) {", SAVE, "put(ws, other);", "}"],
    );
    unknown(&hold, &[LOAD, "put(ws, other);", GUARD, WRITE], OpaqueCall);
    proves(&hold, &[LOAD, GUARD, WRITE, "put(ws, other);"]);
}

#[test]
fn closure_that_the_helper_itself_puts_into_the_row() {
    // Not proved today, because the inner helper writes a field of the row.
    let helpers = String::from("function put(ws, o) { ws.f = () => { ws.id = o; }; }\n");
    unproved(&(helpers + &save(&["put(ws, o);", GUARD, WRITE])), &[SAVE]);
}

const OUTER: &str = "outer(u, v, ws, other, flag);";

fn outer(body: &[&str]) -> String {
    format!(
        "function outer(u, v, ws, other, flag) {{ {} }}",
        body.join(" ")
    )
}

#[test]
fn two_levels_of_helpers() {
    let kept = keep("CLOSURE");
    let both = |inner: &[&str], out: &[&str]| save(inner) + "\n" + &outer(out);
    let steps = [kept.as_str(), OUTER];
    // The call sits in the inner helper, and the guard in the outer helper or beside the write.
    helper_has_no_proof(&both(&[LOG, WRITE], &[GUARD, SAVE]), &steps, MayMutation);
    helper_has_no_proof(&both(&[GUARD, LOG, WRITE], &[SAVE]), &steps, MayMutation);
    // The call sits in the outer helper.
    // With the guard in the handler, two levels are not proved today, whatever was kept.
    unproved(&both(&[LOG, WRITE], &[SAVE]), &[&kept, GUARD, OUTER]);
    unproved(&both(&[WRITE], &[LOG, SAVE]), &[&kept, GUARD, OUTER]);
    helper_has_no_proof(&both(&[WRITE], &[GUARD, LOG, SAVE]), &steps, MayMutation);
    // The row carries the closure from the outermost call.
    let work = both(&[GUARD, WRITE], &[SAVE]);
    helper_has_no_proof(&work, &["ws.f = CLOSURE;", OUTER], MayMutation);
    // The outer helper keeps the closure itself.
    let own = |closure: &str| both(&[LOG, WRITE], &[&keep(closure), GUARD, SAVE]);
    unknown(&own("() => { ws.id = other; }"), &[OUTER], OpaqueCall);
    unknown(&own(READ), &[OUTER], MayMutation);
    handler_proves_with_a_reader(&[&kept, GUARD, WRITE, LOG], UnboundResource);
}

/// The key is a plain value here. The kept closure changes the user. The call that may run it
/// sits in the inner or in the outer helper.
#[test]
fn guard_in_the_handler_above_two_levels_of_helpers() {
    let guard = "admin(u, flag);";
    let write = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, flag]);"#;
    let both = |inner: &[&str], out: &[&str]| save(inner) + "\n" + &outer(out);
    let change = keep("() => { u.id = other; }");
    for helpers in [
        both(&[LOG, write], &[SAVE]),
        both(&[write], &[LOG, SAVE]),
        both(&[write], &[SAVE]),
    ] {
        for kept in [&change, &keep(READ)] {
            unknown(&helpers, &[kept, guard, OUTER], MayMutation);
        }
    }
    // The handler alone: nothing runs the closure after the check, but it may have run before.
    unknown(
        "",
        &[&change, guard, write],
        UnknownCause::ContextUnsupported,
    );
    proves("", &[&keep(READ), guard, write]);
    proves("", &[guard, write, &change]);
}

#[test]
fn two_levels_without_a_call_in_between_have_no_proof() {
    let kept = keep(CHANGE);
    let work = save(&[GUARD, WRITE]) + "\n" + &outer(&[SAVE]);
    helper_has_no_proof_in_any_order(&work, &[&kept, OUTER]);
    unknown(&work, &[OUTER], MayMutation);
    // A check beside the write holds for calls after the first check, but not in a helper.
    let again = save(&[GUARD, WRITE]) + "\n" + &outer(&[GUARD, LOG, SAVE]);
    helper_has_no_proof_in_any_order(&again, &[&kept, OUTER]);
    proves("", &[LOAD, GUARD, WRITE]);
}

/// The closure takes a proof away. It is no reason for a finding and hides none.
#[test]
fn missing_guard_stays_a_finding() {
    let finding = TaskState::Resolved(ResolvedClass::StaticCandidate);
    let helpers = save(&[WRITE]);
    assert_eq!(state("src/a.ts", &helpers, &[SAVE]), finding);
    assert_eq!(
        state(
            "src/a.ts",
            &helpers,
            &["ws.f = CLOSURE;".replace("CLOSURE", CHANGE).as_str(), SAVE]
        ),
        finding
    );
    // A check of another row may run the closure, so nothing is known about this one.
    let carried = "ws.f = CLOSURE;".replace("CLOSURE", CHANGE);
    unknown(&helpers, &[&carried, "admin(u, other);", SAVE], OpaqueCall);
    // A loaded row changes nothing: without a check it is a finding too.
    assert_eq!(state("src/a.ts", &helpers, &[LOAD, SAVE]), finding);
}

/// The first write comes before the call that may run the closure, the second after it.
#[test]
fn only_the_write_after_the_call_is_lost() {
    let lost = |cause| TaskState::Unknown(vec![cause]);
    let kept = keep(CHANGE);
    let handler = |steps: &[&str]| states("src/a.ts", "", &[&[LOAD], steps].concat());
    assert_eq!(
        handler(&[GUARD, WRITE, LOG, WRITE]),
        [PROOF, lost(MayMutation)]
    );
    assert_eq!(
        handler(&[GUARD, WRITE, &kept, WRITE]),
        [PROOF, lost(OpaqueCall)]
    );
    assert_eq!(
        handler(&[&kept, GUARD, WRITE, LOG, WRITE]),
        [lost(UnboundResource), lost(OpaqueCall)]
    );
    // A second check keeps the second proof.
    assert_eq!(
        handler(&[GUARD, WRITE, GUARD, WRITE, &kept]),
        [PROOF, PROOF]
    );
    // In a helper both are lost, whatever was kept.
    let helpers = save(&[WRITE, LOG, WRITE]);
    for steps in [
        &[GUARD, SAVE][..],
        &[&kept, GUARD, SAVE],
        &[GUARD, SAVE, &kept],
    ] {
        assert_eq!(
            states("src/a.ts", &helpers, steps),
            [lost(MayMutation), lost(MayMutation)],
            "{steps:?}"
        );
    }
}

/// In Python a write in a helper is not proved today, and neither is a handler that makes a
/// closure. The rows are here so that it stays so. A nested `def` makes every answer of the file Unknown, so
/// `put` stands only in the row that calls it, and that row shows nothing about the helper.
#[test]
fn python_helper_holds_the_write() {
    let source = |helper: &str, steps: &str| {
        let put = if steps.contains("put(") {
            "def put(x, y):\n    def f():\n        x.id = y\n    x.f = f\n"
        } else {
            ""
        };
        format!(
            "from authlib import admin\nfrom dblib import query\n{put}def save(u, v, ws):\n{helper}\ndef run(u, id, ws, other, v):\n{steps}\n"
        )
    };
    let write = r#"    query("UPDATE t SET x = $1 WHERE id = $2", [v, ws.id])"#;
    let log = r#"    query("INSERT INTO log(x) VALUES ($1)", [1])"#;
    let made = "    def f():\n        ws.id = other\n";
    let kept = format!("{made}    query(\"INSERT INTO log(x) VALUES ($1)\", [1], f)\n");
    let carried = format!("{made}    ws.f = f\n");
    let guard = "    admin(u, ws)";
    let call = "    save(u, v, ws)";
    let python = |helper: &str, steps: &str| states_of_source("src/a.py", &source(helper, steps));
    let lost = |cause| TaskState::Unknown(vec![cause]);
    // The helper has an obligation of its own too, which is Unknown.
    for (helper, steps) in [
        (format!("{log}\n{write}"), format!("{guard}\n{call}")),
        (format!("{guard}\n{write}"), call.to_owned()),
    ] {
        assert_eq!(
            python(&helper, &steps),
            [
                lost(MayMutation),
                lost(UnknownCause::InterproceduralNotSupported)
            ],
            "{helper}\n{steps}"
        );
    }
    // The handler alone has the proof. The key is a plain value.
    let write_id = write.replace("ws.id", "id");
    let twin = python(
        &format!("{guard}\n{write}"),
        &format!("    admin(u, id)\n{write_id}"),
    );
    assert_eq!(
        twin,
        [PROOF, lost(UnknownCause::InterproceduralNotSupported)]
    );
    for (helper, steps) in [
        (format!("{log}\n{write}"), format!("{kept}{guard}\n{call}")),
        (format!("{guard}\n{log}\n{write}"), format!("{kept}{call}")),
        (format!("{guard}\n{write}"), format!("{carried}{call}")),
        (
            format!("{guard}\n{write}"),
            format!("    put(ws, other)\n{call}"),
        ),
    ] {
        let states = python(&helper, &steps);
        assert!(!states.contains(&PROOF), "{helper}\n{steps}\n{states:?}");
    }
}

/// TSX and JavaScript do not prove a write in a helper today, with or without a closure. The
/// handler alone shows that the policy applies.
#[test]
fn tsx_and_javascript_helper_holds_the_write() {
    let kept = keep(CHANGE);
    for file in ["src/a.tsx", "src/a.js"] {
        assert_eq!(state(file, "", &[LOAD, GUARD, WRITE]), PROOF, "{file}");
        assert_eq!(
            state(file, "", &[GUARD, WRITE]),
            TaskState::Unknown(vec![UnboundResource]),
            "{file}"
        );
        for (helper, steps) in [
            (save(&[LOG, WRITE]), vec![kept.as_str(), GUARD, SAVE]),
            (save(&[GUARD, LOG, WRITE]), vec![kept.as_str(), SAVE]),
            (
                save(&[GUARD, WRITE]),
                vec!["ws.f = () => { ws.id = other; };", SAVE],
            ),
        ] {
            let states = states(file, &helper, &steps);
            assert!(!states.contains(&PROOF), "{file}\n{helper}\n{states:?}");
        }
    }
}
