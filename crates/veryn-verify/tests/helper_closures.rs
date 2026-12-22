//! A helper of the same file that holds the write, called by a handler that made a closure.
//! The helper is analyzed alone and does not know the closure. What the closure can change
//! must not be trusted at the write if something in the helper may run it first, whether the
//! guard is in the handler or in the helper. All sources are inert synthetic text.

use veryn_core::{
    evidence::UnknownCause,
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
const OPAQUE: &[UnknownCause] = &[UnknownCause::OpaqueCall];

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
    let steps = steps.join("\n");
    states_of_source(
        file,
        &format!(
            "{IMPORTS}{helpers}\nexport async function run(u, id, ws, other, flag, v) {{\n{steps}\n}}\n"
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
fn opaque(helpers: &str, steps: &[&str]) {
    assert_eq!(
        state("src/a.ts", helpers, steps),
        TaskState::Unknown(OPAQUE.to_vec()),
        "{helpers}\n{steps:?}"
    );
}

/// The first step changes the row, or gives a closure that changes it to other code. A check
/// answers for the object as it is when the check runs, so there is no proof. The same step
/// after all the others takes nothing away.
#[track_caller]
fn first_step_counts(helpers: &str, steps: &[&str]) {
    assert_eq!(
        state("src/a.ts", helpers, steps),
        TaskState::Unknown(vec![UnknownCause::ContextUnsupported]),
        "{helpers}\n{steps:?}"
    );
    proves(helpers, &[&steps[1..], &steps[..1]].concat());
}

/// [`only_a_change_counts`] where the first step stores `CLOSURE` in an object that the check
/// is about. The store is a change of that object, also of a closure that only reads.
#[track_caller]
fn a_store_counts_too(helpers: &str, steps: &[&str]) {
    let first = |closure: &str| steps[0].replace("CLOSURE", closure);
    opaque(helpers, &[&[first(CHANGE).as_str()], &steps[1..]].concat());
    first_step_counts(helpers, &[&[first(READ).as_str()], &steps[1..]].concat());
}

/// `CLOSURE` in the steps is a closure: one that changes the row takes the proof away, and one that
/// only reads does not.
#[track_caller]
fn only_a_change_counts(helpers: &str, steps: &[&str]) {
    let with = |closure: &str| -> Vec<String> {
        steps
            .iter()
            .map(|s| s.replace("CLOSURE", closure))
            .collect()
    };
    let (change, read) = (with(CHANGE), with(READ));
    opaque(
        helpers,
        &change.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    proves(
        helpers,
        &read.iter().map(String::as_str).collect::<Vec<_>>(),
    );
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
    only_a_change_counts(&save(&[LOG, WRITE]), &steps);
    only_a_change_counts(&save(&["admin(u, o);", WRITE]), &steps);
    only_a_change_counts(&save(&["fetch(1);", WRITE]), &steps);
    only_a_change_counts(&save(&["if (flag) {", LOG, "}", WRITE]), &steps);
    only_a_change_counts(&save(&["if (flag) {", LOG, WRITE, "}"]), &steps);
    // A loop in the helper before the write is not proved today, whatever was kept.
    unproved(&save(&["for (const i of v) {", LOG, "}", WRITE]), &steps);
}

#[test]
fn kept_closure_runs_in_an_async_helper() {
    let kept = keep("CLOSURE");
    let helper = format!("async {}", save(&[LOG, WRITE]));
    only_a_change_counts(
        &helper,
        &[&kept, GUARD, "await save(u, v, ws, other, flag);"],
    );
    let helper = format!("async {}", save(&[GUARD, LOG, WRITE]));
    only_a_change_counts(&helper, &[&kept, "await save(u, v, ws, other, flag);"]);
}

#[test]
fn kept_closure_runs_in_the_helper_after_its_own_guard() {
    let kept = keep("CLOSURE");
    let steps = [kept.as_str(), SAVE];
    only_a_change_counts(&save(&[GUARD, LOG, WRITE]), &steps);
    let log = format!("function log() {{ {LOG} }}\n");
    only_a_change_counts(&(log + &save(&[GUARD, "log();", WRITE])), &steps);
    let check = format!("function check(u, ws) {{ {GUARD} }}\n");
    only_a_change_counts(&(check + &save(&["check(u, ws);", LOG, WRITE])), &steps);
    // The check itself makes the call after it has checked.
    let check = format!("function check(u, ws) {{ {GUARD} {LOG} }}\n");
    only_a_change_counts(&(check + &save(&["check(u, ws);", WRITE])), &steps);
}

#[test]
fn kept_closure_runs_while_the_helper_waits_for_its_guard() {
    let kept = keep("CLOSURE");
    let helper = format!("async {}", save(&["await adminLater(u, ws);", WRITE]));
    only_a_change_counts(&helper, &[&kept, "await save(u, v, ws, other, flag);"]);
    a_store_counts_too(
        &helper,
        &["ws.f = CLOSURE;", "await save(u, v, ws, other, flag);"],
    );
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
    only_a_change_counts(&helper, &[&kept, SAVE]);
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
        only_a_change_counts(&save(body), &[&kept, GUARD, SAVE]);
        only_a_change_counts(&save(&[&[GUARD], body].concat()), &[&kept, SAVE]);
        // The same steps in the handler alone get the same answer.
        let inline = [&[kept.as_str(), GUARD], body].concat().join(" ");
        only_a_change_counts("", &[&inline]);
    }
    let kept = keep(CHANGE);
    for body in [
        ["while (flag) {", "calc(1);", "}", WRITE],
        [WRITE, "while (flag) {", LOG, "}"],
    ] {
        first_step_counts(&save(&body), &[&kept, GUARD, SAVE]);
        first_step_counts(&save(&[&[GUARD], &body[..]].concat()), &[&kept, SAVE]);
    }
}

/// Every round checks again, and the handler alone has the proof if the closure is given away
/// after the loop. A helper has none in any order: it records that the call may come after the
/// check, and not that a check follows.
#[test]
fn check_in_every_round_of_a_loop_in_the_helper_is_lost() {
    let kept = keep("CLOSURE");
    let body = ["while (flag) {", GUARD, WRITE, LOG, "}"];
    only_a_change_counts(&save(&body), &[&kept, SAVE]);
    first_step_counts("", &[&keep(CHANGE), &body.join(" ")]);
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
    only_a_change_counts(&both(&[GUARD, LOG], &[GUARD]), &[&kept, SAVE]);
    only_a_change_counts(&both(&[GUARD], &[GUARD, LOG]), &[&kept, SAVE]);
    let kept = keep(CHANGE);
    first_step_counts(&both(&[GUARD], &[GUARD]), &[&kept, SAVE]);
    first_step_counts(&both(&[LOG, GUARD], &[LOG, GUARD]), &[&kept, SAVE]);
    first_step_counts(
        &save(&[GUARD, WRITE, "if (flag) {", LOG, "}"]),
        &[&kept, SAVE],
    );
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
    first_step_counts(&save(&[WRITE]), &[&kept, GUARD, SAVE]);
    first_step_counts(&save(&[WRITE, LOG]), &[&kept, GUARD, SAVE]);
    first_step_counts(&save(&["calc(1);", WRITE]), &[&kept, GUARD, SAVE]);
    first_step_counts(&save(&[GUARD, WRITE]), &[&kept, SAVE]);
    first_step_counts(&save(&[LOG, GUARD, WRITE]), &[&kept, SAVE]);
    first_step_counts(&save(&[GUARD, WRITE, LOG]), &[&kept, SAVE]);
}

#[test]
fn closure_that_an_input_carries() {
    let work = save(&[GUARD, WRITE]);
    a_store_counts_too(&work, &["ws.f = CLOSURE;", SAVE]);
    a_store_counts_too(&work, &["u.f = CLOSURE;", SAVE]);
    a_store_counts_too(&work, &["if (flag) { ws.f = CLOSURE; }", SAVE]);
    // The guard is in the handler. One among the inputs counts as run by any helper.
    for helper in [
        save(&[WRITE]),
        save(&["calc(o);", WRITE]),
        save(&[&keep("o"), WRITE]),
    ] {
        a_store_counts_too(&helper, &["ws.f = CLOSURE;", GUARD, SAVE]);
        only_a_change_counts(&helper, &["other.f = CLOSURE;", GUARD, SAVE]);
        only_a_change_counts(&helper, &[GUARD, "save(u, v, ws, CLOSURE, flag);"]);
    }
    first_step_counts(&work, &["ws.f = () => ws.id;", SAVE]);
}

/// The closure is written into an object that has no name here, because `box` put the row into
/// its result. Any object that a helper is given may then lead to the closure.
#[test]
fn closure_in_an_object_without_a_name() {
    let boxed = "function box(row) { return { row: row }; }\n".to_owned();
    let store = "const o = box(ws); o.row.f = CLOSURE;";
    only_a_change_counts(&(boxed.clone() + &save(&[WRITE])), &[store, GUARD, SAVE]);
    only_a_change_counts(&(boxed + &save(&[GUARD, WRITE])), &[store, SAVE]);
}

#[test]
fn closure_that_another_helper_made() {
    let hold = format!(
        "function hold(f) {{ {} }}\nfunction put(ws, o) {{ ws.f = () => {{ ws.id = o; }}; }}\n",
        keep("f")
    );
    only_a_change_counts(
        &(hold.clone() + &save(&[LOG, WRITE])),
        &["hold(CLOSURE);", GUARD, SAVE],
    );
    let work = hold + &save(&[GUARD, WRITE]);
    opaque(&work, &["put(ws, other);", SAVE]);
    proves(&work, &[SAVE, "put(ws, other);"]);
    // The next round of the loop comes after the store. A call in a loop is not proved today.
    unproved(
        &work,
        &["for (const i of v) {", SAVE, "put(ws, other);", "}"],
    );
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
    // The call sits in the inner helper, and the guard in the outer helper or beside the write.
    only_a_change_counts(&both(&[LOG, WRITE], &[GUARD, SAVE]), &[&kept, OUTER]);
    only_a_change_counts(&both(&[GUARD, LOG, WRITE], &[SAVE]), &[&kept, OUTER]);
    // The call sits in the outer helper.
    // With the guard in the handler, two levels are not proved today, whatever was kept.
    unproved(&both(&[LOG, WRITE], &[SAVE]), &[&kept, GUARD, OUTER]);
    unproved(&both(&[WRITE], &[LOG, SAVE]), &[&kept, GUARD, OUTER]);
    only_a_change_counts(&both(&[WRITE], &[GUARD, LOG, SAVE]), &[&kept, OUTER]);
    // The row carries the closure from the outermost call.
    a_store_counts_too(&both(&[GUARD, WRITE], &[SAVE]), &["ws.f = CLOSURE;", OUTER]);
    // The outer helper keeps the closure itself.
    let own = |closure: &str| both(&[LOG, WRITE], &[&keep(closure), GUARD, SAVE]);
    opaque(&own("() => { ws.id = other; }"), &[OUTER]);
    proves(&own(READ), &[OUTER]);
}

/// The key is a plain value here, so a check in the handler counts through two levels. The kept
/// closure changes the user. The call that may run it sits in the inner or in the outer helper.
#[test]
fn guard_in_the_handler_above_two_levels_of_helpers() {
    let guard = "admin(u, flag);";
    let write = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, flag]);"#;
    let both = |inner: &[&str], out: &[&str]| save(inner) + "\n" + &outer(out);
    let change = keep("() => { u.id = other; }");
    for helpers in [both(&[LOG, write], &[SAVE]), both(&[write], &[LOG, SAVE])] {
        opaque(&helpers, &[&change, guard, OUTER]);
        proves(&helpers, &[&keep(READ), guard, OUTER]);
    }
    // Nothing runs the closure after the check, but it may have run before.
    first_step_counts(&both(&[write], &[SAVE]), &[&change, guard, OUTER]);
}

#[test]
fn two_levels_without_a_call_in_between_prove() {
    let kept = keep(CHANGE);
    let work = save(&[GUARD, WRITE]) + "\n" + &outer(&[SAVE]);
    first_step_counts(&work, &[&kept, OUTER]);
    proves(&work, &[OUTER]);
    // A check beside the write holds for calls after the first check, but not if the closure may
    // have run before both.
    let again = save(&[GUARD, WRITE]) + "\n" + &outer(&[GUARD, LOG, SAVE]);
    first_step_counts(&again, &[&kept, OUTER]);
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
    opaque(&helpers, &[&carried, "admin(u, other);", SAVE]);
}

/// The first write comes before the call that may run the closure, the second after it.
#[test]
fn only_the_write_after_the_call_is_lost() {
    let helpers = save(&[WRITE, LOG, WRITE]);
    assert_eq!(states("src/a.ts", &helpers, &[GUARD, SAVE]), [PROOF, PROOF]);
    let kept = keep(CHANGE);
    let context = TaskState::Unknown(vec![UnknownCause::ContextUnsupported]);
    let opaque = TaskState::Unknown(OPAQUE.to_vec());
    assert_eq!(
        states("src/a.ts", &helpers, &[&kept, GUARD, SAVE]),
        [context, opaque]
    );
    assert_eq!(
        states("src/a.ts", &helpers, &[GUARD, SAVE, &kept]),
        [PROOF, PROOF]
    );
}

/// In Python a handler that makes a closure is not proved at all today. The rows are here so
/// that it stays so in a helper too. A nested `def` makes every answer of the file Unknown, so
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
    // The helper has an obligation of its own too, which is Unknown.
    for (helper, steps) in [
        (format!("{log}\n{write}"), format!("{guard}\n{call}")),
        (format!("{guard}\n{write}"), call.to_owned()),
    ] {
        assert!(
            python(&helper, &steps).contains(&PROOF),
            "{helper}\n{steps}"
        );
    }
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
        assert_eq!(state(file, "", &[GUARD, WRITE]), PROOF, "{file}");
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
