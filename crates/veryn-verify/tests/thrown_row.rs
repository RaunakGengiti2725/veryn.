//! A helper that throws the row it was given. The promise of an asynchronous helper carries
//! the row then, so whoever gets the promise can catch the row and change it later. A check
//! must not be trusted at a write after such a change. A program with a twin whose helper
//! throws a constant or a new error proves that twin, so the throw alone decides. All sources are inert
//! synthetic text.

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
        // The awaited guard in this language too. The form with `import` stays, because the
        // implication needs one guard of that form that establishes its predicate.
        policy.push_str(&format!(
            r#"[[guard]]
callee = {{ lang = "{lang}", module = "authlib", name = "adminLater" }}
kind = "async_throws"
establishes = {{ pred = "Admin", args = ["arg:0", "arg:1"] }}
"#
        ));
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

const TS_IMPORTS: &str = r#"import { admin, adminLater } from "authlib";
import { fetch, query, calc } from "dblib";
import { mystery } from "helpers";
"#;
const PY_IMPORTS: &str = "from authlib import admin, adminLater\nfrom dblib import query, calc, fetch\nfrom helpers import mystery\n";

const GUARD: &str = "admin(u, ws)";
const LATER: &str = "await adminLater(u, ws)";
const PAUSE: &str = "await calc(1)";
const GIVE: &str = "mystery(view(ws))";
const WRITE: &str = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, ws.id])"#;

/// A TypeScript helper `view` and the same in Python, where `THROWN` is what it throws.
const HELPER: [&str; 2] = [
    "async function view(a) { if (a.x) { throw THROWN; } return 1; }",
    "async def view(a):\n    if a.x:\n        raise THROWN\n    return 1",
];

/// The state of the only obligation of a handler with these steps. A step may have several lines.
#[track_caller]
fn state(file: &str, helpers: &str, steps: &[&str]) -> TaskState {
    let lines = steps.iter().flat_map(|step| step.lines());
    let source = if file.ends_with(".py") {
        let body: String = lines.map(|line| format!("    {line}\n")).collect();
        format!("{PY_IMPORTS}{helpers}\nasync def run(u, id, ws, other, flag, v):\n{body}")
    } else {
        let body: String = lines.map(|line| format!("{line}\n")).collect();
        format!(
            "{TS_IMPORTS}{helpers}\nexport async function run(u, id, ws, other, flag, v) {{\n{body}}}\n"
        )
    };
    let mut states = states_of_source(file, &source);
    assert_eq!(states.len(), 1, "{source}\n{states:?}");
    states.remove(0)
}

fn unknown(cause: UnknownCause) -> TaskState {
    TaskState::Unknown(vec![cause])
}

/// The same steps in the order that keeps a proof: the handler loads the row itself, checks it
/// with the last check of `steps` and writes. Everything else comes after the write. On Python a
/// loaded row has no proof after an awaited check, so there the check and the write take the key.
#[track_caller]
fn write_first(file: &str, helpers: &str, steps: &[&str]) -> TaskState {
    let load = if file.ends_with(".py") {
        "row = await fetch(id)"
    } else {
        "const row = await fetch(id)"
    };
    let is_check = |step: &&&str| [GUARD, LATER].contains(*step);
    let check = steps.iter().rfind(is_check).unwrap();
    let rest = steps
        .iter()
        .filter(|step| ![GUARD, LATER, WRITE].contains(*step));
    if file.ends_with(".py") && *check == LATER {
        let write = WRITE.replace("ws.id", "id");
        let mut all = vec!["await adminLater(u, id)", &write];
        all.extend(rest);
        return state(file, helpers, &all);
    }
    let ordered: Vec<String> = [check, &WRITE]
        .into_iter()
        .chain(rest)
        .map(|step| step.replace("ws", "row"))
        .collect();
    let mut all = vec![load];
    all.extend(ordered.iter().map(String::as_str));
    state(file, helpers, &all)
}

/// Between the check and the write stands a step that may change the row. The write is Unknown,
/// whatever the helper throws, and for a harmless value the cause is exactly that step. With the
/// write directly after the check both programs are a proof.
#[track_caller]
fn pair(file: &str, helpers: &str, steps: &[&str]) {
    let harmless = if file.ends_with(".py") {
        r#"ValueError("no")"#
    } else {
        "1"
    };
    let twin = state(file, &helpers.replace("THROWN", harmless), steps);
    let cause = unknown(UnknownCause::MayMutation);
    assert_eq!(twin, cause, "twin of {file}: {helpers}\n{steps:?}");
    for thrown in [harmless, "a"] {
        let helpers = helpers.replace("THROWN", thrown);
        let first = write_first(file, &helpers, steps);
        assert_eq!(first, PROOF, "write first, {file}: {helpers}\n{steps:?}");
    }
    let row = state(file, &helpers.replace("THROWN", "a"), steps);
    assert!(
        matches!(row, TaskState::Unknown(_)),
        "{file}: {helpers}\n{steps:?}\n{row:?}"
    );
}

#[track_caller]
fn never(file: &str, helpers: &str, steps: &[&str]) {
    let row = state(file, helpers, steps);
    assert!(
        matches!(row, TaskState::Unknown(_)),
        "{file}: {helpers}\n{steps:?}\n{row:?}"
    );
}

/// The promise is given away before the check, so other code may have changed the row that the
/// check is about. That is Unknown whatever the helper throws. If the promise is given away after
/// the write, the row of the caller has no proof either, for the cause in `after` (TypeScript and
/// Python). A row that the handler loaded has one.
#[track_caller]
fn given_before(steps: &[&str], after: [UnknownCause; 2]) {
    assert_eq!(steps[0], GIVE);
    let later = [&steps[1..], &steps[..1]].concat();
    let [ts, py] = after;
    for (file, helper, harmless, after) in [
        ("src/a.ts", HELPER[0], "1", ts),
        ("src/a.py", HELPER[1], "ValueError(\"no\")", py),
    ] {
        never(file, &helper.replace("THROWN", "a"), steps);
        let helper = helper.replace("THROWN", harmless);
        let changed = unknown(UnknownCause::MayMutation);
        assert_eq!(state(file, &helper, steps), changed, "{file}: {steps:?}");
        let after = unknown(after);
        assert_eq!(state(file, &helper, &later), after, "{file}: {later:?}");
        let first = write_first(file, &helper, steps);
        assert_eq!(first, PROOF, "write first, {file}: {steps:?}");
    }
}

/// The steps in both languages.
#[track_caller]
fn pairs(helpers: [&str; 2], steps: &[&str]) {
    for (file, helpers) in ["src/a.ts", "src/a.py"].into_iter().zip(helpers) {
        pair(file, helpers, steps);
    }
}

#[test]
fn promise_given_away_before_or_after_the_check() {
    pairs(HELPER, &[GUARD, GIVE, PAUSE, WRITE]);
    given_before(
        &[GIVE, GUARD, PAUSE, WRITE],
        [UnknownCause::MayMutation, UnknownCause::MayMutation],
    );
}

/// The awaited check pauses the handler itself.
#[test]
fn promise_given_away_and_an_awaited_check() {
    given_before(
        &[GIVE, LATER, WRITE],
        [UnknownCause::MayMutation, UnknownCause::MayMutation],
    );
    pairs(HELPER, &[GUARD, GIVE, LATER, WRITE]);
}

/// A name for the promise, and the promise in the parameter array of a query.
#[test]
fn promise_in_a_local_or_in_an_array() {
    let array = r#"query("INSERT INTO log(x) VALUES ($1)", [view(ws)])"#;
    pairs(HELPER, &[GUARD, array, PAUSE, WRITE]);
    pair(
        "src/a.ts",
        HELPER[0],
        &[GUARD, "const p = view(ws);\nmystery(p)", PAUSE, WRITE],
    );
    pair(
        "src/a.py",
        HELPER[1],
        &[GUARD, "p = view(ws)\nmystery(p)", PAUSE, WRITE],
    );
}

/// The ordinary form in TypeScript: the handler reports the error of the helper. Before the
/// check it costs the proof even with a harmless error, so only the first pair has a twin.
#[test]
fn catch_method_gives_the_row_to_its_callback() {
    let catch = "view(ws).catch((e) => { mystery(e); })";
    pair("src/a.ts", HELPER[0], &[GUARD, catch, PAUSE, WRITE]);
    for thrown in ["a", "1"] {
        let helper = HELPER[0].replace("THROWN", thrown);
        never("src/a.ts", &helper, &[catch, GUARD, PAUSE, WRITE]);
        never("src/a.ts", &helper, &[catch, LATER, WRITE]);
        never("src/a.ts", &helper, &[catch, PAUSE, GUARD, WRITE]);
    }
}

#[test]
fn row_thrown_always_or_through_a_local() {
    let steps = [GUARD, GIVE, PAUSE, WRITE];
    pairs(
        [
            "async function view(a) { throw THROWN; }",
            "async def view(a):\n    raise THROWN",
        ],
        &steps,
    );
    pairs(
        [
            "async function view(a) { const r = THROWN; if (a.x) { throw r; } return 1; }",
            "async def view(a):\n    r = THROWN\n    if a.x:\n        raise r\n    return 1",
        ],
        &steps,
    );
}

/// One of two values is thrown, and only one of them is the row. Python proves nothing after
/// such a helper today, not even with two harmless errors.
#[test]
fn row_thrown_through_a_join() {
    let steps = [GUARD, GIVE, PAUSE, WRITE];
    pair(
        "src/a.ts",
        "async function view(a) { let r = 1; if (a.x) { r = THROWN; } throw r; }",
        &steps,
    );
    never(
        "src/a.py",
        "async def view(a):\n    r = ValueError(\"one\")\n    if a.x:\n        r = a\n    raise r",
        &steps,
    );
}

/// The new error keeps the caught row in `__context__`.
#[test]
fn new_python_error_raised_while_the_row_is_handled() {
    never(
        "src/a.py",
        "async def view(a):\n    try:\n        raise a\n    except Exception as e:\n        raise ValueError(\"no\")",
        &[GUARD, GIVE, PAUSE, WRITE],
    );
}

/// The new error keeps the row in `__cause__`. The lowering drops the cause of a `raise`, but the
/// call that is given the promise stands between the check and the write, so there is no proof.
#[test]
fn row_as_the_cause_of_a_new_python_error() {
    let helper = HELPER[1].replace("THROWN", "ValueError(\"no\") from THROWN");
    pair("src/a.py", &helper, &[GUARD, GIVE, PAUSE, WRITE]);
}

/// In TypeScript an await of a value that is no promise gives the value back. A guard may
/// return the object that it was given.
#[test]
fn row_thrown_through_an_await_or_a_guard() {
    let steps = [GUARD, GIVE, PAUSE, WRITE];
    pair(
        "src/a.ts",
        "async function view(a) { const r = await THROWN; throw r; }",
        &steps,
    );
    for (file, helper) in [
        (
            "src/a.py",
            "async def view(a):\n    r = await a\n    raise r",
        ),
        ("src/a.ts", "async function view(a) { throw admin(1, a); }"),
        ("src/a.py", "async def view(a):\n    raise admin(1, a)"),
    ] {
        let row = state(file, helper, &steps);
        assert!(
            matches!(row, TaskState::Unknown(_)),
            "{file}: {helper}\n{row:?}"
        );
    }
}

/// Two parameters of the handler may be the same object.
#[test]
fn another_parameter_may_be_the_row() {
    pairs(HELPER, &[GUARD, "mystery(view(other))", PAUSE, WRITE]);
}

/// A part of the row may lead back to it.
#[test]
fn part_of_the_row_thrown() {
    for (file, helper) in ["src/a.ts", "src/a.py"].into_iter().zip(HELPER) {
        let helper = helper.replace("THROWN", "a.sub");
        let row = state(file, &helper, &[GUARD, GIVE, PAUSE, WRITE]);
        assert!(matches!(row, TaskState::Unknown(_)), "{file}: {row:?}");
    }
}

/// The exception of a synchronous helper rejects the promise of the asynchronous helper that
/// calls it without an await.
#[test]
fn synchronous_thrower_inside_an_asynchronous_helper() {
    pairs(
        [
            "function inner(a) { if (a.x) { throw THROWN; } }\nasync function view(a) { inner(a); return 1; }",
            "def inner(a):\n    if a.x:\n        raise THROWN\nasync def view(a):\n    inner(a)\n    return 1",
        ],
        &[GUARD, GIVE, PAUSE, WRITE],
    );
}

#[test]
fn synchronous_thrower_two_helpers_deep() {
    pairs(
        [
            "function inner(a) { if (a.x) { throw THROWN; } }\nfunction middle(a) { inner(a); return 1; }\nasync function view(a) { middle(a); return 1; }",
            "def inner(a):\n    if a.x:\n        raise THROWN\ndef middle(a):\n    inner(a)\n    return 1\nasync def view(a):\n    middle(a)\n    return 1",
        ],
        &[GUARD, GIVE, PAUSE, WRITE],
    );
}

/// The handler loaded the row itself. The write first is a proof in every [`pair`].
#[test]
fn loaded_row_thrown() {
    let write = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, row.id])"#;
    let steps = [
        "const row = await fetch(id)",
        "admin(u, row)",
        "mystery(view(row))",
        PAUSE,
        write,
    ];
    let changed = unknown(UnknownCause::MayMutation);
    let harmless = HELPER[0].replace("THROWN", "1");
    assert_eq!(state("src/a.ts", &harmless, &steps), changed);
    never("src/a.ts", &HELPER[0].replace("THROWN", "a"), &steps);
    let first = [steps[0], steps[1], write, steps[2], PAUSE];
    assert_eq!(state("src/a.ts", &harmless, &first), PROOF);
}

/// The loaded row is stored in an object of the caller, and the helper gets it from there. After
/// that it counts like a row of the caller, also by its own name. The twin stores it after the
/// write.
#[test]
fn stored_row_thrown_through_the_object_that_holds_it() {
    let helper = HELPER[0].replace("THROWN", "a");
    let load = "const row = await fetch(id);\nws.account = row";
    let guard = "admin(u, ws.account)";
    let give = "mystery(view(ws.account))";
    let write = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, ws.account.id])"#;
    never("src/a.ts", &helper, &[load, guard, give, PAUSE, write]);
    never("src/a.ts", &helper, &[load, give, guard, PAUSE, write]);
    for (read_back, cause) in [
        (
            &[load, guard, PAUSE, write, give][..],
            UnknownCause::MayMutation,
        ),
        (&[load, guard, write, give], UnknownCause::UnboundResource),
    ] {
        assert_eq!(state("src/a.ts", &helper, read_back), unknown(cause));
    }
    let write = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, row.id])"#;
    let by_name = [load, "admin(u, row)", write, give];
    let unbound = unknown(UnknownCause::UnboundResource);
    assert_eq!(state("src/a.ts", &helper, &by_name), unbound);
    let (load, store) = load.split_once(";\n").unwrap();
    let stored_last = [load, "admin(u, row)", write, store, give];
    assert_eq!(state("src/a.ts", &helper, &stored_last), PROOF);
}

#[test]
fn rejection_passed_on_by_another_helper() {
    let inner = [
        "async function inner(a) { if (a.x) { throw THROWN; } return 1; }",
        "async def inner(a):\n    if a.x:\n        raise THROWN\n    return 1",
    ];
    for (ts, py) in [
        // It awaits the promise.
        (
            "async function view(a) { await inner(a); return 1; }",
            "async def view(a):\n    await inner(a)\n    return 1",
        ),
        // It is asynchronous and returns the promise without an await.
        (
            "async function view(a) { return inner(a); }",
            "async def view(a):\n    return inner(a)",
        ),
        // It is synchronous and returns the promise.
        (
            "function view(a) { return inner(a); }",
            "def view(a):\n    return inner(a)",
        ),
    ] {
        let helpers = [format!("{}\n{ts}", inner[0]), format!("{}\n{py}", inner[1])];
        pairs([&helpers[0], &helpers[1]], &[GUARD, GIVE, PAUSE, WRITE]);
    }
}

/// The helper gets the promise and not the row.
#[test]
fn rejection_of_a_promise_that_a_helper_awaits() {
    let helpers = [
        format!(
            "{}\nasync function outer(p) {{ await p; return 1; }}",
            HELPER[0]
        ),
        format!(
            "{}\nasync def outer(p):\n    await p\n    return 1",
            HELPER[1]
        ),
    ];
    pairs(
        [&helpers[0], &helpers[1]],
        &[GUARD, "mystery(outer(view(ws)))", PAUSE, WRITE],
    );
}

#[test]
fn thrower_that_calls_itself() {
    pairs(
        [
            "async function view(a) { if (a.x) { throw THROWN; } return await view(a.next); }",
            "async def view(a):\n    if a.x:\n        raise THROWN\n    return await view(a.next)",
        ],
        &[GUARD, GIVE, PAUSE, WRITE],
    );
}

/// The recursive helper is synchronous and returns the promise of another one.
#[test]
fn recursive_helper_that_returns_the_promise() {
    let helpers = [
        format!(
            "{}\nfunction pass(a) {{ if (a.y) {{ return view(a); }} return pass(a.next); }}",
            HELPER[0]
        ),
        format!(
            "{}\ndef pick(a):\n    if a.y:\n        return view(a)\n    return pick(a.next)",
            HELPER[1]
        ),
    ];
    let give = ["mystery(pass(ws))", "mystery(pick(ws))"];
    for ((file, helper), give) in ["src/a.ts", "src/a.py"].into_iter().zip(&helpers).zip(give) {
        pair(file, helper, &[GUARD, give, PAUSE, WRITE]);
    }
}

/// The promise comes from one of two branches, or from the round before. Python proves
/// nothing after such a handler step today, not even when a constant is thrown.
#[test]
fn promise_through_a_join() {
    for step in [
        "let p = 1;\nif (flag) { p = view(ws); }\nmystery(p)",
        "let p = 1;\nfor (const x of [1, 2]) { mystery(p); p = view(ws); }",
    ] {
        pair("src/a.ts", HELPER[0], &[GUARD, step, PAUSE, WRITE]);
    }
    for step in [
        "p = 1\nif flag:\n    p = view(ws)\nmystery(p)",
        "p = 1\nfor x in [1, 2]:\n    mystery(p)\n    p = view(ws)",
    ] {
        let row = HELPER[1].replace("THROWN", "a");
        never("src/a.py", &row, &[GUARD, step, PAUSE, WRITE]);
    }
}

/// The promise reaches the unknown call through a variable of a closure. The handler with the
/// row itself in that variable has to give the same answer.
#[test]
fn promise_through_a_captured_variable() {
    for value in ["view(ws)", "ws"] {
        let ts = format!("let p = 1;\nconst f = () => {{ mystery(p); }};\np = {value};\nf()");
        let py = format!("p = 1\ndef f():\n    mystery(p)\np = {value}\nf()");
        for (file, helper, step) in [("src/a.ts", HELPER[0], ts), ("src/a.py", HELPER[1], py)] {
            let helper = helper.replace("THROWN", "a");
            let row = state(file, &helper, &[GUARD, &step, PAUSE, WRITE]);
            assert!(
                matches!(row, TaskState::Unknown(_)),
                "{file}: {step}\n{row:?}"
            );
        }
    }
}

/// The row is thrown here too, but nobody changes it between the check and the write. The row of
/// the caller has no proof all the same. A row that the handler loaded has one, if the write
/// stands directly after the check.
#[test]
fn proofs_that_have_to_stay() {
    use UnknownCause::{MayMutation, UnboundResource};
    for (file, helper, paused) in [
        ("src/a.ts", HELPER[0], UnboundResource),
        ("src/a.py", HELPER[1], MayMutation),
    ] {
        let helper = helper.replace("THROWN", "a");
        for (steps, cause) in [
            // Nobody else gets the promise.
            (&[GUARD, "view(ws)", WRITE][..], MayMutation),
            (&[GUARD, "view(ws)", PAUSE, WRITE], MayMutation),
            // It is given away after the write.
            (&[GUARD, WRITE, GIVE], UnboundResource),
            (&[PAUSE, GUARD, WRITE, GIVE], paused),
        ] {
            let found = state(file, &helper, steps);
            assert_eq!(found, unknown(cause), "{file}: {steps:?}");
            let first = write_first(file, &helper, steps);
            assert_eq!(first, PROOF, "write first, {file}: {steps:?}");
        }
    }
    // Before the check it counts, also if the check stands after the last pause.
    given_before(
        &[GIVE, GUARD, WRITE],
        [UnknownCause::UnboundResource, UnknownCause::UnboundResource],
    );
    given_before(
        &[GIVE, PAUSE, GUARD, WRITE],
        [UnknownCause::UnboundResource, UnknownCause::MayMutation],
    );
}

/// The exception of a synchronous helper goes to the handler, which ends there. Its result
/// carries nothing, but the calls stand between the check and the write.
#[test]
fn result_of_a_synchronous_thrower_carries_nothing() {
    for (file, helper) in [
        (
            "src/a.ts",
            "function view(a) { if (a.x) { throw a; } return 1; }",
        ),
        (
            "src/a.py",
            "def view(a):\n    if a.x:\n        raise a\n    return 1",
        ),
    ] {
        let steps = [GUARD, GIVE, PAUSE, WRITE];
        let changed = unknown(UnknownCause::MayMutation);
        assert_eq!(state(file, helper, &steps), changed, "{file}");
        assert_eq!(write_first(file, helper, &steps), PROOF, "{file}");
    }
}

/// TSX and JavaScript have no proof after a call of such a helper today, not even when it
/// throws a constant, so these rows only keep it that way. The program that loads the row and
/// writes first shows that the policy applies.
#[test]
fn tsx_and_javascript_never_prove_it() {
    for file in ["src/a.tsx", "src/a.js"] {
        let helper = HELPER[0].replace("THROWN", "a");
        let last = [GUARD, WRITE, GIVE];
        let unbound = unknown(UnknownCause::UnboundResource);
        assert_eq!(state(file, &helper, &last), unbound, "{file}");
        assert_eq!(write_first(file, &helper, &last), PROOF, "{file}");
        for steps in [
            &[GUARD, GIVE, PAUSE, WRITE][..],
            &[GIVE, GUARD, PAUSE, WRITE],
            &[GIVE, LATER, WRITE],
            &[
                GUARD,
                "view(ws).catch((e) => { mystery(e); })",
                PAUSE,
                WRITE,
            ],
        ] {
            let row = state(file, &helper, steps);
            assert!(
                matches!(row, TaskState::Unknown(_)),
                "{file}: {steps:?}\n{row:?}"
            );
        }
    }
}

/// A spread argument: the call is opaque and gives the row away. Any spread costs the proof,
/// also that of a constant. The control is the same call without a spread, with the write first.
#[test]
fn row_given_by_a_spread() {
    let helper = HELPER[0].replace("THROWN", "a");
    let steps = |give: &'static str| [GUARD, give, PAUSE, WRITE];
    never("src/a.ts", &helper, &steps("mystery(view(...[ws]))"));
    never("src/a.ts", &helper, &steps("mystery(view(...[1]))"));
    let control = steps("mystery(view(1))");
    let changed = unknown(UnknownCause::MayMutation);
    assert_eq!(state("src/a.ts", &helper, &control), changed);
    assert_eq!(write_first("src/a.ts", &helper, &control), PROOF);
}
