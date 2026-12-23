//! A trusted call (guard, loader, sink, pure non-guard or local helper) may run a
//! closure it is given. What that closure can change is changed after the call, so a
//! proof must not survive it, however the closure reaches the call. A closure that only
//! reads costs nothing. All sources are inert synthetic text analyzed in memory.

use std::ops::Range;

use veryn_core::{
    evidence::UnknownCause::{self, MayMutation, UnboundResource},
    id::RepoPath,
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, SourceFile, project::route_for,
    },
    task::{ResolvedClass, TaskState},
};
use veryn_verify::cold::{self, classify_project_path};

const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);

const OPAQUE: &[UnknownCause] = &[UnknownCause::OpaqueCall];
/// A helper on the way has no summary.
const NO_SUMMARY: &[UnknownCause] = &[
    UnknownCause::InterproceduralNotSupported,
    UnknownCause::OpaqueCall,
];
/// A dynamic or computed call is on the way.
const DYNAMIC: &[UnknownCause] = &[UnknownCause::DynamicCall, UnknownCause::OpaqueCall];
const UNSUPPORTED: &[UnknownCause] = &[UnknownCause::UnsupportedConstruct];
const NO_SUMMARY_AND_UNSUPPORTED: &[UnknownCause] = &[
    UnknownCause::InterproceduralNotSupported,
    UnknownCause::UnsupportedConstruct,
];
const OPAQUE_AND_UNSUPPORTED: &[UnknownCause] =
    &[UnknownCause::OpaqueCall, UnknownCause::UnsupportedConstruct];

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

const HELPERS: &str = r#"let last = 0;
function change(row, other) { row.id = other; }
function pass(cb) { query("INSERT INTO log(x) VALUES ($1)", [1], cb); }
function build(ws, other) { query("INSERT INTO log(x) VALUES ($1)", [1], () => { ws.id = other; }); }
function make(ws, other) { return () => { ws.id = other; }; }
function makeRead(ws) { return () => ws.id; }
function hand(r) { mystery(r); }
function put(o, r) { o.r = r; }
function passAgain(x) { pass(x); }
function passDeep(x, n) { if (n) { passDeep(x, 0); } else { query("INSERT INTO log(x) VALUES ($1)", [1], x); } }
function passBox(x) { query("INSERT INTO log(x) VALUES ($1)", [1], { r: x }); }
function load(x) { return fetch("k", x); }
function box(row) { return { row: row }; }
function boxNested(row) { return box(row); }
function makeNested(ws, other) { return make(ws, other); }
function makeAgain(ws, other, n) { if (n) { return makeAgain(ws, other, 0); } return () => { ws.id = other; }; }
function stash(o, ws, other) { o.f = () => { ws.id = other; }; }
function stashRead(o, ws) { o.f = () => ws.id; }
function arm(o) { o.f = () => { o.id = 1; }; }
function armRead(o) { o.f = () => o.id; }
function same(x) { return x; }
function stashAgain(o, ws, n) { if (n) { stashAgain(o, ws, 0); } o.f = () => { ws.id = 1; }; }
function again(o, ws, n) { if (n) { again(o, ws, 0); } }
function one() { return 1; }
function second(x, o) { o.f = x; }
function stashSecond(x, o, ws) { o.f = () => { ws.id = 1; }; }
function pushIt(o, ws) { o.push(() => { ws.id = 1; }); }
function note() { query("INSERT INTO log(x) VALUES ($1)", [1], 1); }
function check(u, ws) { admin(u, ws); }
function checkThenNote(u, ws) { admin(u, ws); query("INSERT INTO log(x) VALUES ($1)", [1], 1); }
"#;

const GUARD: &str = "admin(u, ws);";
const GUARDS: [&str; 4] = [
    "admin(u, ",
    "adminLater(u, ",
    "check(u, ",
    "checkThenNote(u, ",
];
const WRITE: &str = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, ws.id]);"#;
const CHANGE: &str = "() => { ws.id = other; }";

/// A sink call that writes another table and is given `extra`.
fn log(extra: &str) -> String {
    format!(r#"query("INSERT INTO log(x) VALUES ($1)", [1], {extra});"#)
}

/// The answers for one program in four forms.
#[derive(Debug)]
struct Answers {
    /// The program of the test. Its handler is given the row by the caller.
    given: TaskState,
    /// The handler loads the row itself. Nothing else changes.
    unmoved: TaskState,
    /// The row is loaded, and a log directly behind the check moves in front of it.
    loaded: TaskState,
    /// The handler loads the row, and each call between a check and its write stands behind it.
    apart: TaskState,
    /// The cause that `loaded` names if the row may have changed before the check.
    changed: UnknownCause,
}

/// A caller can fill in the row that it gives, and a call between the check and the write can run
/// other code. So a harmless program proves only with its row loaded and those calls apart. That
/// form still has every closure and every call in front of the check. A harmful program names the
/// same causes as it is written and with its row loaded, also with the log moved.
impl PartialEq<TaskState> for Answers {
    fn eq(&self, expected: &TaskState) -> bool {
        if *expected == PROOF {
            self.apart == PROOF
        } else {
            [&self.given, &self.unmoved, &self.loaded] == [expected; 3]
        }
    }
}

impl Answers {
    /// Whether the program proves neither as it is written nor with its row loaded.
    fn unproved(&self) -> bool {
        [&self.given, &self.unmoved, &self.loaded]
            .iter()
            .all(|state| matches!(state, TaskState::Unknown(_)))
    }
}

/// The end of the call that `text` starts with, behind its semicolon if it has one.
fn end_of_call(text: &str) -> usize {
    let (mut depth, mut quoted) = (0, false);
    for (at, c) in text.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => {
                depth -= 1;
                if depth == 0 {
                    return at + 1 + usize::from(text[at + 1..].starts_with(';'));
                }
            }
            _ => {}
        }
    }
    text.len()
}

/// The source with each log that stands directly behind a check in front of that check.
fn log_first(source: &str) -> String {
    const LOG: &str = "query(\"INSERT";
    let mut text = source.to_owned();
    let mut from = 0;
    while let Some(found) = text[from..].find("admin(u, ws)") {
        let check = from + found;
        let behind = check + end_of_call(&text[check..]);
        let gap = text[behind..].len() - text[behind..].trim_start().len();
        let log = behind + gap;
        if gap > 0 && text[log..].starts_with(LOG) {
            let end = log + end_of_call(&text[log..]);
            text = [
                &text[..check],
                &text[log..end],
                &text[behind..log],
                &text[check..behind],
                &text[end..],
            ]
            .concat();
            from = check + (end - log);
        } else {
            from = behind;
        }
    }
    text
}

/// The calls that are statements of their own between a check and the next write behind it, and the
/// end of that write.
fn calls_between(source: &str) -> Vec<(Vec<Range<usize>>, usize)> {
    let mut found = Vec::new();
    for (write, _) in source.match_indices("query(\"UPDATE") {
        let Some(check) = GUARDS.iter().filter_map(|g| source[..write].rfind(g)).max() else {
            continue;
        };
        let mut at = check + end_of_call(&source[check..]);
        let mut calls = Vec::new();
        while at < write {
            let rest = &source[at..write];
            let start = at + rest.len() - rest.trim_start().len();
            let name = source[start..write].trim_start_matches("await ");
            let open = name.find(|c: char| !(c.is_alphanumeric() || "_.".contains(c)));
            if open.is_some_and(|open| open > 0 && name[open..].starts_with('(')) {
                at = start + end_of_call(&source[start..]);
                calls.push(start..at);
            } else {
                at = source[start..write]
                    .find([';', '{', '}', '\n'])
                    .map_or(write, |end| start + end + 1);
            }
        }
        found.push((calls, write + end_of_call(&source[write..])));
    }
    found
}

/// The source with each call between a check and its write behind that write.
fn calls_apart(source: &str) -> String {
    let mut text = source.to_owned();
    for (calls, end) in calls_between(source).into_iter().rev() {
        let line = text[..end].rfind('\n').map_or(0, |at| at + 1);
        let indent = text[line..].len() - text[line..].trim_start_matches(' ').len();
        for call in calls.iter().rev() {
            let moved = format!("\n{}{}", " ".repeat(indent), &source[call.clone()]);
            text.insert_str(end, &moved);
        }
        for call in calls.iter().rev() {
            // A block that has only this call keeps a statement.
            let nothing = if source.contains("\ndef ") || source.contains("\nasync def ") {
                "pass"
            } else {
                ""
            };
            text.replace_range(call.clone(), nothing);
        }
    }
    text
}

/// The cause for a row that may have changed before the check. A call between the check and the
/// last write is named first.
fn cause_of_change(source: &str) -> UnknownCause {
    match calls_between(source).last() {
        Some((calls, _)) if !calls.is_empty() => UnknownCause::MayMutation,
        _ => UnknownCause::UnboundResource,
    }
}

/// The source with a handler that loads the row and is not given it.
fn loaded(file: &str, source: &str) -> String {
    let (given, handler, import, imports) = if file.ends_with(".py") {
        (
            "\ndef run(u, id, ws, other, v):\n",
            "\nasync def run(u, id, other, v):\n    ws = await fetch(id)\n",
            "from dblib import query\n",
            "from dblib import query, fetch\n",
        )
    } else {
        (
            "run(u, id, ws, other, flag, v) {\n",
            "run(u, id, other, flag, v) {\nlet ws = await fetch(id);\n",
            "import { fetch, query",
            "import { fetch, query",
        )
    };
    for part in [given, import] {
        assert_eq!(source.matches(part).count(), 1, "{part}: {source}");
    }
    source.replace(given, handler).replace(import, imports)
}

/// The answers for the last write in a handler with this body.
fn state(file: &str, body: &str) -> Answers {
    // On TSX and JavaScript a helper that writes a field makes every obligation of its file Unknown,
    // which would hide what the callback itself costs.
    let helpers = if file.ends_with(".ts") { HELPERS } else { "" };
    let source = format!(
        "{IMPORTS}{helpers}export async function run(u, id, ws, other, flag, v) {{\n{body}\n}}\n"
    );
    state_of_source(file, &source)
}

/// The same for a Python handler, where `steps` are the lines of its body.
fn python(steps: &[&str]) -> Answers {
    let mut source = String::from(
        "from authlib import admin\nfrom dblib import query\ndef run(u, id, ws, other, v):\n",
    );
    for line in steps {
        source += &format!("    {line}\n");
    }
    state_of_source("src/a.py", &source)
}

fn state_of_source(file: &str, source: &str) -> Answers {
    let own = loaded(file, source);
    let (first, apart) = (log_first(&own), calls_apart(&own));
    let unmoved = last_state(file, &own);
    let loaded = if own == first {
        unmoved.clone()
    } else {
        last_state(file, &first)
    };
    Answers {
        given: last_state(file, source),
        apart: if apart == first {
            loaded.clone()
        } else {
            last_state(file, &apart)
        },
        unmoved,
        loaded,
        changed: cause_of_change(&first),
    }
}

fn last_state(file: &str, source: &str) -> TaskState {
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
    report
        .shared()
        .values()
        .inspect(|shared| assert_eq!(shared.failure, None, "{source}"))
        .filter_map(|shared| shared.report.as_ref())
        .chain(report.analysis())
        .flat_map(|report| &report.obligations)
        .last()
        .unwrap_or_else(|| panic!("no obligation: {source}"))
        .task
        .state
        .clone()
}

/// The steps at `moved` stand before the check. They change the row, or give it or a closure that
/// changes it to other code, so the check may be about a changed row and there is no proof, for
/// `cause` where the caller gives the row. The same steps behind all the others cost nothing.
#[track_caller]
fn priced_in(
    cause: UnknownCause,
    run: impl Fn(&[&str]) -> Answers,
    moved: Range<usize>,
    steps: &[&str],
) {
    let found = run(steps);
    let given = TaskState::Unknown(vec![cause]);
    assert_eq!(found.given, given, "{steps:?}");
    let changed = TaskState::Unknown(vec![found.changed]);
    assert_eq!(found.loaded, changed, "{steps:?}");
    let (before, rest) = (&steps[..moved.start], &steps[moved.end..]);
    let later = [before, rest, &steps[moved]].concat();
    assert_eq!(run(&later), PROOF, "{later:?}");
}

/// A harmless program that proves in no form. A form that does stands beside each call.
#[track_caller]
fn lost(found: Answers, cause: UnknownCause, row: &str) {
    assert!(found.unproved(), "{found:?} {row}");
    assert_eq!(found.apart, TaskState::Unknown(vec![cause]), "{row}");
}

#[track_caller]
fn priced(cause: UnknownCause, moved: Range<usize>, steps: &[&str]) {
    priced_in(
        cause,
        |steps| state("src/a.ts", &steps.join("\n")),
        moved,
        steps,
    );
}

#[track_caller]
fn proves(steps: &[&str]) {
    let body = steps.join("\n");
    assert_eq!(state("src/a.ts", &body), PROOF, "{body}");
}

#[track_caller]
fn opaque(steps: &[&str]) {
    unknown(steps, OPAQUE);
}

/// [`opaque`] where the harmful call is itself the log directly behind the check. Once it has moved
/// in front of the check, the closure may have changed the row before the check.
#[track_caller]
fn opaque_log(steps: &[&str]) {
    let body = steps.join("\n");
    let found = state("src/a.ts", &body);
    let opaque = TaskState::Unknown(OPAQUE.to_vec());
    assert_eq!([&found.given, &found.unmoved], [&opaque; 2], "{body}");
    let changed = TaskState::Unknown(vec![UnboundResource]);
    assert_eq!(found.loaded, changed, "{body}");
}

/// [`opaque`] for a program that uses a global that is not modeled. That is a second cause once the
/// handler loads the row.
#[track_caller]
fn opaque_with_a_global(steps: &[&str]) {
    let body = steps.join("\n");
    let found = state("src/a.ts", &body);
    assert_eq!(found.given, TaskState::Unknown(OPAQUE.to_vec()), "{body}");
    let both = TaskState::Unknown(OPAQUE_AND_UNSUPPORTED.to_vec());
    assert_eq!([&found.unmoved, &found.loaded], [&both; 2], "{body}");
}

#[track_caller]
fn unknown(steps: &[&str], causes: &[UnknownCause]) {
    let body = steps.join("\n");
    assert_eq!(
        state("src/a.ts", &body),
        TaskState::Unknown(causes.to_vec()),
        "{body}"
    );
}

#[test]
fn no_callback_proves() {
    proves(&[GUARD, WRITE]);
    proves(&[GUARD, &log("1"), WRITE]);
}

#[test]
fn closure_that_only_reads_proves() {
    let read = log("() => ws.id");
    proves(&[GUARD, &read, WRITE]);
    // A guard gives no permission if it is given more than its rule names. The next check does.
    let more = "admin(u, ws, () => ws.id);";
    unknown(&[more, WRITE], &[UnknownCause::GuardActionMismatch]);
    proves(&[more, GUARD, WRITE]);
    proves(&[
        GUARD,
        &log("{ done: () => ws.id, all: [x => x.name] }"),
        WRITE,
    ]);
}

/// The shared frontend replaces the body of a closure that reads a captured name with
/// one unsupported instruction, so here the closure cannot be told from one that writes.
#[test]
fn tsx_closure_that_reads_a_captured_name_is_not_known_to_be_inert() {
    let tsx = |steps: &[&str]| state("src/a.tsx", &steps.join("\n"));
    assert_eq!(tsx(&[GUARD, &log("x => x.name"), WRITE]), PROOF);
    let opaque = TaskState::Unknown(vec![UnknownCause::OpaqueCall]);
    assert_eq!(tsx(&[GUARD, &log("() => ws.id"), WRITE]), opaque);
    // A field write inside the closure is not supported there at all.
    let unsupported = TaskState::Unknown(vec![UnknownCause::UnsupportedConstruct]);
    assert_eq!(tsx(&[GUARD, &log(CHANGE), WRITE]), unsupported);
}

/// The same holds on Python, for a nested function and for a lambda.
#[test]
fn python_closure_that_reads_a_captured_name_is_not_known_to_be_inert() {
    const GUARD: &str = "admin(u, ws)";
    const WRITE: &str = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, ws.id])"#;
    const READ: [&str; 2] = ["def f():", "    return ws.id"];
    let log = |extra: &str| format!(r#"query("INSERT INTO log(x) VALUES ($1)", [1], {extra})"#);
    let opaque = TaskState::Unknown(vec![UnknownCause::OpaqueCall]);

    assert_eq!(python(&[GUARD, &log("lambda x: x.name"), WRITE]), PROOF);
    assert_eq!(python(&[GUARD, &log("lambda: ws.id"), WRITE]), opaque);

    let own = ["def f(x):", "    return x.name", GUARD, &log("f"), WRITE];
    assert_eq!(python(&own), PROOF);
    // Known loss: a function that reads the row may change it, also if nothing calls it.
    let read = python(&[READ[0], READ[1], GUARD, WRITE]);
    lost(read, UnknownCause::UnboundResource, "read");
    assert_eq!(python(&[own[0], own[1], GUARD, WRITE]), PROOF);
    let given = [READ[0], READ[1], GUARD, &log("f"), WRITE];
    assert_eq!(python(&given), opaque);
}

/// A Python helper that checks is summarized, and its check does not outlive a closure
/// given to the same call.
#[test]
fn python_helper_check_does_not_outlive_its_own_callback() {
    let run = |check: &str, behind: &str| {
        state_of_source(
            "src/a.py",
            &format!(
                r#"from authlib import admin
from dblib import query
def check(u, ws, cb):
    admin(u, ws)
def run(u, id, ws, other, v):
    {check}
    query("UPDATE t SET x = $1 WHERE id = $2", [v, ws.id])
    {behind}
"#
            ),
        )
    };
    // Known loss: the check in the helper is over before the helper is. The same check in the
    // handler proves.
    for callback in ["1", "lambda x: x.name"] {
        let check = format!("check(u, ws, {callback})");
        lost(run(&check, "return"), UnknownCause::MayMutation, callback);
        assert_eq!(run("admin(u, ws)", &check), PROOF, "{callback}");
    }
    // The summary is not applied to such a call, which is the first cause.
    let both = TaskState::Unknown(vec![
        UnknownCause::InterproceduralNotSupported,
        UnknownCause::OpaqueCall,
    ]);
    assert_eq!(run("check(u, ws, lambda: ws.id)", "return"), both);
}

/// TSX helpers have no summary, so what counts is whether the body is known to allocate
/// a closure that may change something.
#[test]
fn tsx_helper_that_is_given_the_row() {
    let run = |helpers: &str, steps: &[&str]| {
        let body = steps.join("\n");
        state_of_source(
            "src/a.tsx",
            &format!(
                "{IMPORTS}{helpers}\nexport async function run(u, id, ws, other, flag, v) {{\n{body}\n}}\n"
            ),
        )
    };
    let opaque = TaskState::Unknown(vec![UnknownCause::OpaqueCall]);
    for harmless in [
        "function h(x) { return 1; }",
        "function h(x) { return x; }",
        "function h(x) { if (x.name) { return 1; } return 2; }",
        "function h(x) { return y => y.name; }",
        "function one(x) { return 1; }\nfunction h(x) { return one(x); }",
    ] {
        let given = ["h(ws);", GUARD, WRITE];
        // Known loss: a helper that makes a function or calls another helper may change the row.
        if harmless.contains("=>") || harmless.contains("one(") {
            priced_in(MayMutation, |steps| run(harmless, steps), 0..1, &given);
            let made = ["const f = h(ws.id);", GUARD, WRITE];
            priced_in(MayMutation, |steps| run(harmless, steps), 0..1, &made);
        } else {
            assert_eq!(run(harmless, &given), PROOF, "{harmless}");
            let used = ["const f = h(ws.id);", GUARD, &log("f"), WRITE];
            assert_eq!(run(harmless, &used), PROOF, "{harmless}");
        }
        // Without a summary the call itself is still unknown code.
        assert_eq!(
            run(harmless, &[GUARD, "h(ws);", WRITE]),
            opaque,
            "{harmless}"
        );
    }
    for gives in [
        "function h(x) { return () => mystery(x); }",
        "function make(x) { return () => mystery(x); }\nfunction h(x) { return make(x); }",
        "function h(x) { if (x.name) { return h(x); } return () => mystery(x); }",
        // An unknown call may return a function that changes the row.
        "function h(x) { return mystery(x); }",
        "function h(x) { return mystery(x.name); }",
        "function h(x) { return mystery.bind(null, x); }",
        "function h(x) { return [mystery.bind(null, x)]; }",
        "function bind(x) { return mystery.bind(null, x); }\nfunction h(x) { return bind(x); }",
        // Two declarations have no single body.
        "function h(x) { return 1; }\nfunction h(x) { return () => mystery(x); }",
        // Known loss: a literal with a field is not lowered on TSX, so the body is not known.
        "function h(x) { return { a: x.name }; }",
        // A captured name may hold a closure.
        "const held = [];\nfunction h(x) { return held; }",
        // A recursive helper always counts as one that gives a closure away.
        "function h(x) { if (x.name) { return h(x.name); } return 1; }",
    ] {
        let used = ["const f = h(ws);", GUARD, &log("f"), WRITE];
        let causes = if gives.matches("function h(").count() == 2 {
            UNSUPPORTED
        } else {
            OPAQUE
        };
        assert_causes(run(gives, &used), causes, gives);
    }
    let make = "function h(x) { return () => mystery(x); }";
    let used = ["const f = h(ws);", GUARD, &log("f"), WRITE];
    assert_eq!(run(make, &used), opaque);
}

#[test]
fn python_closure_that_a_helper_returns() {
    let run = |steps: &[&str]| {
        let body: String = steps.iter().map(|line| format!("    {line}\n")).collect();
        state_of_source(
            "src/a.py",
            &format!(
                r#"from authlib import admin
from dblib import query
from helpers import mystery
def make(x):
    return lambda: mystery(x)
def own():
    return lambda x: x.name
def put(o, x):
    o.append(lambda: mystery(x))
def run(u, id, ws, other, v):
{body}"#
            ),
        )
    };
    const GUARD: &str = "admin(u, ws)";
    const WRITE: &str = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, ws.id])"#;
    let log = |extra: &str| format!(r#"query("INSERT INTO log(x) VALUES ($1)", [1], {extra})"#);
    let opaque = TaskState::Unknown(vec![UnknownCause::OpaqueCall]);

    assert_eq!(run(&["f = make(ws)", GUARD, &log("f"), WRITE]), opaque);
    assert_eq!(run(&["f = make(ws)", GUARD, &log("[f]"), WRITE]), opaque);
    assert_eq!(
        run(&["o = []", "put(o, ws)", GUARD, &log("o"), WRITE]),
        opaque
    );
    // Known loss, see docs/limits.md: the function that `make` returns calls an import, so it may
    // be one that raises while it handles an exception. It costs nothing after the write, or if
    // the function calls nothing.
    assert_eq!(run(&["f = make(ws)", GUARD, WRITE]), opaque);
    let between = run(&[GUARD, "f = make(ws)", WRITE]);
    lost(between, UnknownCause::MayMutation, "between");
    let other = run(&["f = make(other)", GUARD, WRITE]);
    lost(other, UnknownCause::OpaqueCall, "other");
    for behind in ["f = make(ws)", "f = make(other)"] {
        assert_eq!(run(&[GUARD, WRITE, behind]), PROOF, "{behind}");
    }
    assert_eq!(run(&["f = own()", GUARD, WRITE]), PROOF);
    assert_eq!(run(&["f = own()", GUARD, &log("f"), WRITE]), PROOF);
}

/// On TSX and Python too, a call may keep a closure and any later call may run it. Known loss:
/// this closure hands the row to unknown code, which may put a changing function into it, so
/// a later check alone does not count either.
#[test]
fn closure_that_an_earlier_call_kept_on_tsx_and_python() {
    let opaque = TaskState::Unknown(vec![UnknownCause::OpaqueCall]);
    let tsx = |steps: &[&str]| state("src/a.tsx", &steps.join("\n"));
    let later = log("1");
    for keep in [
        log("() => mystery(ws)"),
        "mystery(() => mystery(ws));".to_owned(),
    ] {
        assert_eq!(tsx(&[&keep, GUARD, &later, WRITE]), opaque);
        assert_eq!(tsx(&[&keep, GUARD, WRITE]), opaque);
        assert_eq!(tsx(&[&keep, GUARD, &later, GUARD, WRITE]), opaque);
    }
    assert_eq!(tsx(&[&log("x => x.name"), GUARD, WRITE]), PROOF);
    assert_eq!(tsx(&[&log("x => x.name"), GUARD, &later, WRITE]), PROOF);

    const PY_GUARD: &str = "admin(u, ws)";
    const PY_WRITE: &str = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, ws.id])"#;
    let log = |extra: &str| format!(r#"query("INSERT INTO log(x) VALUES ($1)", [1], {extra})"#);
    let (keep, later) = (log("lambda: v(ws)"), log("1"));
    assert_eq!(python(&[&keep, PY_GUARD, &later, PY_WRITE]), opaque);
    assert_eq!(python(&[&keep, PY_GUARD, PY_WRITE]), opaque);
    assert_eq!(
        python(&[&keep, PY_GUARD, &later, PY_GUARD, PY_WRITE]),
        opaque
    );
    assert_eq!(
        python(&[&log("lambda x: x.name"), PY_GUARD, PY_WRITE]),
        PROOF
    );
    assert_eq!(
        python(&[&log("lambda x: x.name"), PY_GUARD, &later, PY_WRITE]),
        PROOF
    );
}

/// On JavaScript a function inside the handler is not supported at all, given away or not.
#[test]
fn javascript_handler_with_a_function_stays_unsupported() {
    let js = |steps: &[&str]| state("src/a.js", &steps.join("\n"));
    let unsupported = TaskState::Unknown(vec![UnknownCause::UnsupportedConstruct]);
    assert_eq!(js(&[GUARD, &log("1"), WRITE]), PROOF);
    assert_eq!(js(&[GUARD, &log("x => x.name"), WRITE]), unsupported);
    assert_eq!(js(&["const f = x => x.name;", GUARD, WRITE]), unsupported);
    assert_eq!(js(&[GUARD, &log(CHANGE), WRITE]), unsupported);
}

#[test]
fn closure_the_call_cannot_reach_proves() {
    proves(&["const n = v.map(x => x.name);", GUARD, &log("1"), WRITE]);
    proves(&["const n = v.map(x => x.name);", GUARD, &log("n"), WRITE]);
}

#[test]
fn closure_given_directly() {
    opaque_log(&[GUARD, &log(CHANGE), WRITE]);
    opaque_log(&[GUARD, &log("function () { ws.id = other; }"), WRITE]);
    opaque_log(&[GUARD, &log("async () => { ws.id = other; }"), WRITE]);
    opaque(&[GUARD, &log("() => { delete ws.id; }"), WRITE]);
    opaque(&[GUARD, &log("() => Object.assign(ws, other)"), WRITE]);
}

#[test]
fn closure_through_a_local() {
    opaque_log(&[&format!("const f = {CHANGE};"), GUARD, &log("f"), WRITE]);
}

#[test]
fn closure_through_a_phi() {
    let choose = format!("let f = () => 1; if (flag) {{ f = {CHANGE}; }}");
    opaque(&[&choose, GUARD, &log("f"), WRITE]);
}

#[test]
fn closure_through_an_await() {
    opaque(&[
        &format!("const f = await ({CHANGE});"),
        GUARD,
        &log("f"),
        WRITE,
    ]);
    opaque(&[
        &format!("const q = await {{ f: {CHANGE} }};"),
        GUARD,
        &log("q"),
        WRITE,
    ]);
    // Known loss: what an `await` gives back may be any object, also the row.
    priced(
        MayMutation,
        0..1,
        &["const f = await (() => ws.id);", GUARD, WRITE],
    );
}

#[test]
fn closure_in_an_array() {
    opaque_log(&[GUARD, &log(&format!("[{CHANGE}]")), WRITE]);
    opaque_log(&[
        &format!("const a = [1, {CHANGE}];"),
        GUARD,
        &log("a"),
        WRITE,
    ]);
}

#[test]
fn closure_in_an_object() {
    opaque_log(&[GUARD, &log(&format!("{{ done: {CHANGE} }}")), WRITE]);
    opaque_log(&[GUARD, &log("{ done() { ws.id = other; } }"), WRITE]);
    opaque_log(&[
        GUARD,
        &log("{ get a() { ws.id = other; return 1; } }"),
        WRITE,
    ]);
    opaque_log(&[GUARD, &log(&format!("{{ all: [{CHANGE}] }}")), WRITE]);
}

#[test]
fn closure_written_after_the_object_was_made() {
    let store = format!("const o = {{}}; o.done = {CHANGE};");
    opaque_log(&[&store, GUARD, &log("o"), WRITE]);
    opaque(&[&store, GUARD, &log("o.done"), WRITE]);
}

/// The call is given the outer object, the closure was written into a part of it.
#[test]
fn closure_written_into_a_part_of_the_object() {
    let store = |closure: &str| format!("o.a.done = {closure};");
    let (change, read) = (store(CHANGE), store("() => ws.id"));
    opaque(&["const o = {};", &change, GUARD, &log("o"), WRITE]);
    // Known loss: `o.a` may be any object, so the store may be one into the row.
    priced(
        MayMutation,
        1..2,
        &["const o = {};", &read, GUARD, &log("o"), WRITE],
    );
    // Unknown code got the object and may have put the row into it.
    let given = ["const o = { a: {} };", "mystery(o);"];
    opaque(&[&given[..], &[&change, GUARD, &log("o"), WRITE]].concat());
    priced(
        MayMutation,
        1..3,
        &[&given[..], &[&read, GUARD, &log("o"), WRITE]].concat(),
    );
}

/// Runs a handler that makes an object with `make` and then stores a closure with `store`,
/// where `F` stands for the closure. The store must be found before and after the check,
/// also by a call that is not given the row if an earlier call kept it. A closure that only
/// reads has another cause, because the store itself is a change of the row before the check.
/// Stored after the write it leaves the proof, so the shape itself does not hide the answer.
#[track_caller]
fn store_is_found(make: &str, store: &str) {
    let sink = log("ws");
    let change = store.replace('F', CHANGE);
    opaque(&[make, &change, GUARD, &sink, WRITE]);
    opaque(&[make, GUARD, &change, &sink, WRITE]);
    opaque(&[&sink, make, &change, GUARD, &log("1"), WRITE]);
    // Code that was given the row by `make` may have changed it as well, and so may a store into
    // an object that leads to itself.
    let makes = ["mystery", "box(", "o.self = o", "up = o"];
    let alone = makes.iter().any(|part| make.contains(part));
    let moved = if alone { 0..2 } else { 1..2 };
    let read = store.replace('F', "() => ws.id");
    priced(MayMutation, moved, &[make, &read, GUARD, &sink, WRITE]);
}

/// The closure is written into the row through another object that holds the row.
#[test]
fn closure_written_into_the_row_through_another_object() {
    let child = "const o = { child: ws };";
    for (make, store) in [
        (child, "o.child.f = F;"),
        (child, "const c = o.child; c.f = F;"),
        (child, "let c; c = o.child; c.f = F;"),
        (child, "const { child } = o; child.f = F;"),
        (child, "const { child: c } = o; c.f = F;"),
        (child, r#"o["child"].f = F;"#),
        (child, "const c = await o.child; c.f = F;"),
        (child, "while (flag) { o.child.f = F; }"),
        ("const o = { a: { b: ws } };", "o.a.b.f = F;"),
        ("const o = { child: null }; o.child = ws;", "o.child.f = F;"),
        ("const o = { a: ws }; o.b = ws;", "o.b.f = F;"),
        ("const a = [ws];", "a[0].f = F;"),
        ("const o = { list: [ws] };", "o.list[0].f = F;"),
        (
            "let p = { next: ws }; while (flag) { p = p.next; }",
            "p.f = F;",
        ),
        (
            "const o = { child: ws }; const spare = { k: 1 };",
            "const c = flag ? o.child : spare; c.f = F;",
        ),
        ("const o = {}; mystery(o, ws);", "o.child.f = F;"),
        ("const o = mystery(ws);", "o.child.f = F;"),
    ] {
        store_is_found(make, store);
    }
    // `Object` is a global that is not modeled, which adds a cause once the row was kept.
    let assign =
        format!("const o = {{}}; Object.assign(o, {{ child: ws }}); o.child.f = {CHANGE};");
    opaque_with_a_global(&[&assign, GUARD, &log("ws"), WRITE]);
    unknown(
        &[&log("ws"), &assign, GUARD, &log("1"), WRITE],
        &[UnknownCause::OpaqueCall, UnknownCause::UnsupportedConstruct],
    );
    // The check is given the row and may run the closure itself. An unknown call may return
    // the object that it was given.
    for (make, part) in [
        (child, "o.child"),
        ("const o = { child: ws }; const m = mystery(o);", "m.child"),
    ] {
        let store = format!("{make} {part}.f = {CHANGE};");
        opaque(&[&store, GUARD, WRITE]);
    }
}

/// A helper of the file writes the closure into the part that it is given, and the part is
/// the row. Nothing else mentions that part.
#[test]
fn closure_written_by_a_helper_into_a_part_that_is_the_row() {
    for (make, part) in [
        ("const o = { child: X };", "o.child"),
        ("const o = { child: X }; const c = o.child;", "c"),
        ("const a = [X];", "a[0]"),
        ("const o = { child: X }; o.self = o;", "o.self.child"),
        ("const o = { child: null }; o.child = X;", "o.child"),
    ] {
        let row = make.replace('X', "ws");
        opaque(&[&row, &format!("arm({part});"), GUARD, WRITE]);
        priced(
            MayMutation,
            1..2,
            &[&row, &format!("armRead({part});"), GUARD, WRITE],
        );
        let other = make.replace('X', "{ id: 1 }");
        // Known loss: the part is another object, but it is only known through a read.
        opaque(&[&other, &format!("arm({part});"), GUARD, WRITE]);
        priced(
            MayMutation,
            1..2,
            &[&other, &format!("armRead({part});"), GUARD, WRITE],
        );
    }
}

/// The part is the row only after a later statement of the loop.
#[test]
fn closure_written_into_a_part_that_a_loop_replaces_with_the_row() {
    let o = "const o = { child: { k: 1 } };";
    for (make, steps) in [
        (o, "o.child.f = F; o.child = ws;"),
        (
            "const o = { child: { k: 1 } }; const p = { o };",
            "p.o.child.f = F; o.child = ws;",
        ),
        (
            "const o = { child: { k: 1 } }; const q = o;",
            "o.child.f = F; q.child = ws;",
        ),
        (
            "let o = { child: { k: 1 } }; const n = { child: ws };",
            "o.child.f = F; o = n;",
        ),
    ] {
        let run = |closure: &str| format!("while (flag) {{ {} }}", steps.replace('F', closure));
        opaque(&[make, &run(CHANGE), GUARD, &log("ws"), WRITE]);
        priced(
            MayMutation,
            1..2,
            &[make, &run("() => ws.id"), GUARD, &log("ws"), WRITE],
        );
    }
}

/// The object behind the name comes through a chain of loop variables, one more per pass, so
/// what a name may be grows after it was used. Known loss: the object that receives the closure
/// is only known through a read, so it does not matter which object the sink is given.
#[test]
fn closure_written_through_a_chain_of_loop_variables() {
    let own = "const n = { k: 1 }; const m = { k: 1 }; const last = { child: n };";
    for (make, step) in [
        ("let a = { child: {} };", "a = last;"),
        (
            "let a = { child: {} }; let b = { child: {} };",
            "a = b; b = last;",
        ),
        (
            "let a = { child: {} }; let b = { child: {} }; let c = { child: {} };",
            "a = b; b = c; c = last;",
        ),
    ] {
        let store = |closure: &str| format!("while (flag) {{ a.child.f = {closure}; {step} }}");
        for given in ["n", "m"] {
            opaque(&[own, make, &store(CHANGE), GUARD, &log(given), WRITE]);
            // Known loss: the store may be one into the row.
            let read = store("() => ws.id");
            priced(
                MayMutation,
                2..3,
                &[own, make, &read, GUARD, &log(given), WRITE],
            );
        }
    }
}

/// An object that holds itself is found under its own field.
#[test]
fn closure_written_into_the_row_through_an_object_that_holds_itself() {
    let itself = "const o = { child: ws }; o.self = o;";
    for (make, store) in [
        (itself, "o.self.child.f = F;"),
        (itself, "const s = o.self; s.child.f = F;"),
        (itself, "const c = o.self.child; c.f = F;"),
        (itself, "o.self.self.child.f = F;"),
        (
            "const o = { child: ws }; if (flag) { o.self = o; }",
            "o.self.child.f = F;",
        ),
        (
            "let o = { child: ws }; while (flag) { o.self = o; }",
            "o.self.child.f = F;",
        ),
        ("const a = [ws]; a[1] = a;", "a[1][0].f = F;"),
        (
            "const o = { child: ws, m: {} }; o.m.up = o;",
            "o.m.up.child.f = F;",
        ),
    ] {
        store_is_found(make, store);
    }
    // A write to a computed field is not modeled, which adds a cause.
    let computed = format!("const o = {{ child: ws }}; o[id] = o; o.self.child.f = {CHANGE};");
    unknown(
        &[&computed, GUARD, &log("ws"), WRITE],
        &[UnknownCause::OpaqueCall, UnknownCause::UnsupportedConstruct],
    );
}

/// The object that is written to cannot be named: a helper put it into its result, a
/// getter returned it, or it was found through a prototype. The closure counts as kept.
#[test]
fn closure_written_into_an_object_that_cannot_be_named() {
    let child = "const o = { child: ws };";
    for (make, store) in [
        ("const o = box(ws);", "o.row.f = F;"),
        (
            "const o = { get child() { return ws; } };",
            "o.child.f = F;",
        ),
        (
            &*format!("{child} const p = {{ get x() {{ return o.child; }} }};"),
            "p.x.f = F;",
        ),
        (
            &*format!("{child} const p = {{}}; p.__proto__ = o;"),
            "p.child.f = F;",
        ),
        (
            &*format!("{child} const p = {{ __proto__: o }};"),
            "p.child.f = F;",
        ),
    ] {
        store_is_found(make, store);
    }
    // The object with the getter is itself reached through another name.
    store_is_found(
        "const o = { get child() { return ws; } }; const q = flag ? o : { k: 1 };",
        "q.child.f = F;",
    );
    // The object gets its closure only after it was put there.
    let late =
        format!("const mid = {{ k: 1 }}; const o = box(ws); o.row.m = mid; mid.f = {CHANGE};");
    opaque(&[&late, GUARD, &log("ws"), WRITE]);
    // A helper of the file writes the closure into such an object.
    let helper = "const o = { get child() { return ws; } }; stash(o.child, ws, other);";
    opaque(&[helper, GUARD, &log("ws"), WRITE]);
    // Known loss: the result itself is a new object, which the row does not lead to, but the
    // result of a call may be any object.
    let own = |closure: &str| format!("const o = box(ws); o.f = {closure};");
    opaque(&[&own(CHANGE), GUARD, &log("ws"), WRITE]);
    proves(&[&own("() => ws.id"), GUARD, &log("ws"), WRITE]);
}

/// The object that is written to is itself only known through another name.
#[test]
fn closure_written_through_a_part_of_the_row() {
    let row = "const row = { k: 1 };";
    let outer = format!("const o = {{ child: ws }}; {row} o.child.sub = row; ws.sub.f = {CHANGE};");
    opaque(&[&outer, GUARD, &log("row"), WRITE]);
    let inner = format!("const o = {{ child: ws }}; {row} ws.sub = row; o.child.sub.f = {CHANGE};");
    opaque(&[&inner, GUARD, &log("row"), WRITE]);
    // `u` and `ws` both come from the caller and may be the same object.
    let caller = format!("{row} u.child = row; ws.child.f = {CHANGE};");
    opaque(&[&caller, GUARD, &log("row"), WRITE]);
}

/// Known loss: only the field that holds the row leads to it, but an object that is known
/// through a read may be any object.
#[test]
fn closure_written_into_another_part_is_not_told_apart() {
    let unrelated = |closure: &str| {
        format!(
            "const o = {{ child: ws }}; const q = {{ child: {{ k: 1 }} }}; q.child.f = {closure};"
        )
    };
    opaque(&[&unrelated(CHANGE), GUARD, &log("ws"), WRITE]);
    priced(
        MayMutation,
        0..1,
        &[&unrelated("() => ws.id"), GUARD, &log("ws"), WRITE],
    );
    let sibling =
        |closure: &str| format!("const o = {{ child: ws, log: {{ k: 1 }} }}; o.log.f = {closure};");
    for extra in ["ws", "1"] {
        opaque(&[&sibling(CHANGE), GUARD, &log(extra), WRITE]);
        priced(
            MayMutation,
            0..1,
            &[&sibling("() => ws.id"), GUARD, &log(extra), WRITE],
        );
    }
}

/// A field write in the handler is not followed there. The same handler without it proves.
#[test]
fn closure_written_into_the_row_through_another_object_in_other_languages() {
    let make = "const o = { child: ws };";
    let sink = log("ws");
    let unsupported = TaskState::Unknown(vec![UnknownCause::UnsupportedConstruct]);
    for file in ["src/a.tsx", "src/a.js"] {
        let run = |steps: &[&str]| state(file, &steps.join("\n"));
        assert_eq!(run(&[GUARD, &sink, WRITE]), PROOF, "{file}");
        for store in [
            "o.child.f = F;",
            "const c = o.child; c.f = F;",
            "const { child } = o; child.f = F;",
        ] {
            let store = store.replace('F', CHANGE);
            for steps in [
                [make, &store, GUARD, &sink, WRITE],
                [make, GUARD, &store, &sink, WRITE],
            ] {
                assert_eq!(run(&steps), unsupported, "{file} {steps:?}");
            }
        }
    }
    let check = [
        "admin(u, ws)",
        r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, ws.id])"#,
    ];
    assert_eq!(python(&check), PROOF);
    let changed = [
        "def f():",
        "    ws.id = other",
        r#"o = {"child": ws}"#,
        r#"o["child"].f = f"#,
        check[0],
        check[1],
    ];
    assert_eq!(python(&changed), unsupported);
}

#[test]
fn closure_in_a_caller_object() {
    let store = format!("other.cb = {CHANGE};");
    opaque(&[&store, GUARD, &log("other"), WRITE]);
    // `flag` may be `other`.
    opaque(&[&store, GUARD, &log("flag"), WRITE]);
}

#[test]
fn closure_in_the_result_of_an_unknown_call() {
    opaque(&[
        &format!("const f = wrap({CHANGE});"),
        GUARD,
        &log("f"),
        WRITE,
    ]);
    opaque(&[
        &format!("const g = {CHANGE}; const f = g.bind(null);"),
        GUARD,
        &log("f"),
        WRITE,
    ]);
    // Nothing that may change anything was given away.
    proves(&["const f = wrap(x => x.name);", GUARD, &log("f"), WRITE]);
}

#[test]
fn closure_that_an_unsupported_construct_stores() {
    let both = &[UnknownCause::OpaqueCall, UnknownCause::UnsupportedConstruct];
    let computed = format!("const a = []; a[flag] = {CHANGE};");
    unknown(&[&computed, GUARD, &log("a"), WRITE], both);
    let spread = format!("const p = {{ f: {CHANGE} }}; const o = {{ ...p }};");
    unknown(&[&spread, GUARD, &log("o"), WRITE], both);
}

#[test]
fn closure_that_an_unknown_call_stores_in_another_input() {
    opaque(&[
        &format!("const xs = []; xs.push({CHANGE});"),
        GUARD,
        &log("xs"),
        WRITE,
    ]);
    opaque(&[
        &format!("const o = {{}}; mystery(o, {CHANGE});"),
        GUARD,
        &log("o"),
        WRITE,
    ]);
    opaque_with_a_global(&[
        &format!("const o = {{}}; Object.assign(o, {{ f: {CHANGE} }});"),
        GUARD,
        &log("o"),
        WRITE,
    ]);
    proves(&["const xs = []; xs.push(1);", GUARD, &log("xs"), WRITE]);
    proves(&[
        "const xs = []; xs.push(x => x.name);",
        GUARD,
        &log("xs"),
        WRITE,
    ]);
}

#[test]
fn guard_does_not_outlive_its_own_callback() {
    // A guard that is given more than its rule names also gives no permission.
    let both = [UnknownCause::GuardActionMismatch, UnknownCause::OpaqueCall];
    unknown(&[&format!("admin(u, ws, {CHANGE});"), WRITE], &both);
    // The guard hands the row to a closure that captures nothing.
    unknown(&["admin(u, ws, r => { r.id = 1; });", WRITE], &both);
    // Known loss: the first guard may have stored the closure in the row it was given
    // too, and the second guard may then run it.
    unknown(&[&format!("admin(u, ws, {CHANGE});"), GUARD, WRITE], &both);
    proves(&["admin(u, ws, () => ws.id);", GUARD, WRITE]);
    // The closure may have run before the check, also if that call was not given the row.
    priced(UnboundResource, 0..1, &[&log(CHANGE), GUARD, WRITE]);
}

#[test]
fn awaited_guard_does_not_outlive_its_own_callback() {
    proves(&[
        "await adminLater(u, v); await adminLater(u, id);",
        GUARD,
        WRITE,
    ]);
    let both = [UnknownCause::GuardActionMismatch, UnknownCause::OpaqueCall];
    for check in [
        format!("await adminLater(u, ws, {CHANGE});"),
        format!("const p = adminLater(u, ws, {CHANGE}); await p;"),
    ] {
        unknown(&[&check, WRITE], &both);
    }
}

#[test]
fn loader_with_a_callback_gives_no_row() {
    let by_id = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, id]);"#;
    proves(&["const r = await fetch(id);", "admin(u, r);", by_id]);
    // Known loss: a function that only reads takes the link to the key away as well.
    unknown(
        &[
            "const r = await fetch(id, x => x.name);",
            "admin(u, r);",
            by_id,
        ],
        &[UnknownCause::UnboundResource],
    );
    opaque(&[
        "const r = await fetch(id, x => { x.ownerId = 1; });",
        "admin(u, r);",
        by_id,
    ]);
    opaque(&[GUARD, &format!("fetch(1, {CHANGE});"), WRITE]);
}

/// The key is a literal, which no callback can change or hold, so only the link from the
/// loaded row to that key is lost. Without the link this must not become a candidate.
#[test]
fn loader_with_a_callback_does_not_link_the_row_to_its_key() {
    let by_row = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, r.id]);"#;
    let load = |callback: &str| format!("const r = await fetch('7', {callback});");
    let guard = "admin(u, '7');";
    proves(&[&load("x => x.name"), guard, by_row]);
    opaque(&[&load("x => { x.id = 1; }"), guard, by_row]);
    opaque(&[guard, &load("x => { x.id = 1; }"), by_row]);
}

#[test]
fn pure_non_guard_with_a_callback() {
    proves(&[GUARD, "calc(() => ws.id);", WRITE]);
    opaque(&[GUARD, &format!("calc({CHANGE});"), WRITE]);
}

#[test]
fn helper_that_gets_or_builds_the_closure() {
    proves(&[GUARD, "pass(() => ws.id);", WRITE]);
    opaque(&[GUARD, &format!("pass({CHANGE});"), WRITE]);
    opaque(&[GUARD, "build(ws, other);", WRITE]);
}

/// The closure is allocated in a helper, so the handler only sees a result.
#[test]
fn closure_that_a_helper_returns() {
    for make in [
        "make(ws, other)",
        "makeNested(ws, other)",
        "makeAgain(ws, other, v)",
    ] {
        let made = format!("const f = {make};");
        opaque(&[&made, GUARD, &log("f"), WRITE]);
        opaque(&[&made, GUARD, &log("{ done: [f] }"), WRITE]);
        // The closure is there, but no call after the check can reach it.
        proves(&[&made, GUARD, WRITE]);
        // Known loss: a check after the callback counts only for a function that is given
        // directly. The sink may have kept this one.
        opaque(&[&made, &log("f"), GUARD, WRITE]);
    }
    priced(UnboundResource, 0..1, &[&log(CHANGE), GUARD, WRITE]);
    let read = "const f = makeRead(ws);";
    proves(&[read, GUARD, &log("f"), WRITE]);
    proves(&[read, &log("f"), GUARD, WRITE]);
    // The helper stores it in its second argument, or runs unknown code with the first.
    let o = "const o = {};";
    opaque(&[o, "second(make(ws, other), o);", GUARD, &log("o"), WRITE]);
    opaque(&[o, "stashSecond(v, o, ws);", GUARD, &log("o"), WRITE]);
    opaque(&["const o = [];", "pushIt(o, ws);", GUARD, &log("o"), WRITE]);
    proves(&["const n = one();", GUARD, &log("n"), WRITE]);
}

/// A kept closure runs before the guard checks, but any later call may run it again.
#[test]
fn kept_closure_runs_again_after_the_check() {
    priced(UnboundResource, 0..1, &[&log(CHANGE), GUARD, WRITE]);
    opaque_log(&[&log(CHANGE), GUARD, &log("1"), WRITE]);
}

/// Helpers that return a new object through another helper, or an object they were given.
#[test]
fn result_of_a_nested_helper() {
    let nested = "const f = makeNested(ws, other);";
    opaque(&[nested, "const g = f;", GUARD, &log("g"), WRITE]);
    opaque(&[nested, "const g = v ? f : 1;", GUARD, &log("g"), WRITE]);
    opaque(&[nested, "ws.done = f;", GUARD, &log("ws"), WRITE]);
    opaque(&[nested, &log("f"), GUARD, &log("1"), WRITE]);
    // The row in a new object is still the row.
    for boxed in ["box(ws)", "boxNested(ws)"] {
        let boxed = format!("const b = {boxed};");
        opaque(&[
            &boxed,
            "b.done = () => { ws.id = other; };",
            GUARD,
            &log("b"),
            WRITE,
        ]);
        unknown(&[&boxed, GUARD, "b.row.id = other;", WRITE], UNSUPPORTED);
        proves(&[&boxed, GUARD, WRITE]);
    }
}

/// An unknown call may return the row it was given, so a closure put into its result may
/// be found through the row.
#[test]
fn closure_put_into_a_result_that_may_be_the_row() {
    for result in ["same(ws)", "mystery(ws)", "same([ws])[0]"] {
        let b = format!("const b = {result};");
        for put in [
            format!("b.done = {CHANGE};"),
            format!("b.part.done = {CHANGE};"),
            format!("const p = v ? b : {{}}; p.done = {CHANGE};"),
            format!("const c = same(b); c.done = {CHANGE};"),
            "stash(b, ws, other);".to_owned(),
        ] {
            // `same` returns its argument, so it has no summary.
            let causes = if b.contains("same(") || put.contains("same(") {
                NO_SUMMARY
            } else {
                OPAQUE
            };
            unknown(&[&b, &put, GUARD, &log("ws"), WRITE], causes);
        }
        let read = [&b, "b.done = () => ws.id;", GUARD, &log("ws"), WRITE];
        // The store may be one into the row. Unknown code that was given the row may have
        // changed it even without the store.
        priced(MayMutation, 0..2, &read);
        if result == "same(ws)" {
            proves(&[&b, GUARD, WRITE]);
        } else {
            priced(MayMutation, 0..1, &[&b, GUARD, WRITE]);
        }
    }
    // Known loss: the call was given a literal only, so its result is not the row, but the
    // result of a call may be any object.
    let b = "const b = same(1);";
    unknown(
        &[b, &format!("b.done = {CHANGE};"), GUARD, &log("v"), WRITE],
        &[
            UnknownCause::InterproceduralNotSupported,
            UnknownCause::OpaqueCall,
        ],
    );
    priced(
        MayMutation,
        1..2,
        &[b, "b.done = () => ws.id;", GUARD, &log("v"), WRITE],
    );
    // TSX supports no field write, so this way of storing the closure cannot be used there.
    let steps = [
        "const b = mystery(ws);",
        "b.done = x => x.name;",
        GUARD,
        WRITE,
    ];
    let unsupported = TaskState::Unknown(vec![UnknownCause::UnsupportedConstruct]);
    assert_eq!(state("src/a.tsx", &steps.join("\n")), unsupported);
}

#[test]
fn closure_that_a_helper_stores_in_an_argument() {
    let o = "const o = {};";
    opaque(&[o, "stash(o, ws, other);", GUARD, &log("o"), WRITE]);
    priced(
        MayMutation,
        1..2,
        &[o, "stashRead(o, ws);", GUARD, &log("o"), WRITE],
    );
    // Known loss: the helper's parameters may be one object, so its summary lists a write
    // to the row too, and the guard is then given a row that may hold the closure.
    opaque(&[o, "stash(o, ws, other);", GUARD, WRITE]);
}

/// A recursive helper counts as one that allocates a closure, which matters where it may
/// put one. One that returns its argument is known to allocate none.
#[test]
fn helper_without_a_usable_summary() {
    let o = "const o = {};";
    opaque(&[o, "stashAgain(o, ws, v);", GUARD, &log("o"), WRITE]);
    proves(&[o, "again(o, ws, v);", GUARD, &log("o"), WRITE]);
    proves(&[o, "same(o, ws);", GUARD, &log("o"), WRITE]);
    proves(&[o, "one(o, ws);", GUARD, &log("o"), WRITE]);
    proves(&["const row = same(ws);", GUARD, WRITE]);
}

/// A helper that only passes a call on is judged like that call: each row has the same
/// result with the call written directly. `other` is a parameter that the helper captures.
#[test]
fn helper_that_only_passes_a_call_on() {
    let later = log("1");
    let load = "const load = async (q) => { return await other.find(q); };";
    let bag = format!("const bag = {{ f: {CHANGE} }};");
    let read = "const bag = { f: () => ws.id };";
    let take = "const load = async (q) => { return await bag.find(q); };";
    let hand = "const load = async (q) => { return await other.find(q, f); };";
    let put = "const load = async (q) => { bag.f = q; return await other.find(bag); };";
    let given = format!("await load({CHANGE});");
    let direct = format!("await other.find({CHANGE});");
    let into_result = format!("const r = await load(id); r.f = {CHANGE};");
    let into_direct = format!("const r = await other.find(id); r.f = {CHANGE};");
    let into_bag = format!("bag.f = {CHANGE};");
    let f = format!("const f = {CHANGE};");
    let made = "const f = make(ws, other);";
    let part = "const bag = one();";
    // The closure reaches the outside call, which may keep it. The second form is the call
    // written directly.
    for (helper, call) in [
        (vec![load, &given], vec![direct.as_str()]),
        // Through the captured receiver and a captured argument.
        (
            vec![&bag, take, "await load(id);"],
            vec![&bag, "await bag.find(id);"],
        ),
        (
            vec![&f, hand, "await load(id);"],
            vec![&f, "await other.find(id, f);"],
        ),
        // Put later into what the call was given or returned.
        (
            vec!["const bag = {};", take, "await load(id);", &into_bag],
            vec!["const bag = {};", "await bag.find(id);", &into_bag],
        ),
        (vec![load, &into_result], vec![&into_direct]),
        // The literal argument holds nothing, so only the captured value gives the closure.
        (
            vec![made, hand, "await load(1);"],
            vec![made, "await other.find(1, f);"],
        ),
        (
            vec![part, &into_bag, take, "await load(1);"],
            vec![part, &into_bag, "await bag.find(1);"],
        ),
        (
            vec![part, take, "await load(1);", &into_bag],
            vec![part, "await bag.find(1);", &into_bag],
        ),
    ] {
        for before in [helper, call] {
            opaque(&[&before[..], &[GUARD, &later, WRITE]].concat());
        }
    }
    // A second check does not help here: a call that is given a closure and a parameter may
    // store the one in the other, which may be the row, and then the check itself may run it.
    for before in [&[load, &given][..], &[&direct]] {
        opaque(&[before, &[GUARD, &later, GUARD, WRITE]].concat());
    }
    // A captured store. `captured_store_before_a_second_check` has the form with two checks.
    opaque(&["const bag = {};", put, &given, GUARD, &later, WRITE]);
    // The closure captured the row, and code that was given a function may find what it
    // captured. So the last call counts as a change of the row, although it only reads.
    for before in [
        &[load, "await load(() => ws.id);"][..],
        &["const f = makeRead(ws);", hand, "await load(1);"],
        &[part, "bag.f = () => ws.id;", take, "await load(1);"],
    ] {
        let last = before.len() - 1;
        priced(
            MayMutation,
            last..last + 1,
            &[before, &[GUARD, &later, WRITE]].concat(),
        );
    }
    // Nothing that may change the row reaches it.
    for before in [
        &[load, "await load(id);"][..],
        &[part, take, "await load(1);"],
    ] {
        proves(&[before, &[GUARD, &later, WRITE]].concat());
    }
    // Known loss: the closure exists, and the helper calls other code, but is not given it.
    for closure in [&f, &bag] {
        let steps = [closure, load, "await load(id);", GUARD, &later, WRITE];
        priced(MayMutation, 0..1, &steps);
    }
    // Known loss: a captured object that the handler writes as a literal is not read by the
    // helper's body, so the body is not known. The direct call has
    // only the cause of the rows above.
    opaque(&[read, take, "await load(id);", GUARD, &later, WRITE]);
    priced(
        MayMutation,
        1..2,
        &[read, "await bag.find(id);", GUARD, &later, WRITE],
    );
    // After the check the call itself may change the row.
    opaque(&[load, GUARD, &given, WRITE]);
    opaque(&[&bag, take, GUARD, "await load(id);", WRITE]);
    opaque(&[&f, hand, GUARD, "await load(id);", WRITE]);
}

/// The helper puts its argument into an object that the outside call is given. That call may put
/// it into the row, and then the second check may run it.
#[test]
fn captured_store_before_a_second_check() {
    let later = log("1");
    let put =
        "const bag = {}; const load = async (q) => { bag.f = q; return await other.find(bag); };";
    let change = format!("await load({CHANGE});");
    for next in [&later, &log("ws")] {
        opaque(&[put, &change, GUARD, next, GUARD, WRITE]);
    }
    // Known loss: such a helper is not known to keep nothing, whatever it is given.
    opaque(&[put, "await load(() => ws.id);", GUARD, &later, GUARD, WRITE]);
    opaque(&[put, "await load(1);", GUARD, &later, GUARD, WRITE]);
    // The same steps have another cause if the helper only passes on a closure that reads.
    let load = "const load = async (q) => { return await other.find(q); };";
    let read = "await load(() => ws.id);";
    priced(
        MayMutation,
        1..2,
        &[load, read, GUARD, &later, GUARD, WRITE],
    );
}

/// On TSX and Python a captured name is not known to be one, so such a helper still counts
/// as one that may keep a closure. These are known losses.
#[test]
fn helper_that_only_passes_a_call_on_in_other_languages() {
    let later = log("1");
    let load = "const load = async (q) => { return await other.find(q); };";
    for steps in [
        vec![load, "await load(id);", GUARD, &later, WRITE],
        vec![load, GUARD, "await load(id);", WRITE],
    ] {
        let found = state("src/a.tsx", &steps.join("\n"));
        assert_causes(found, DYNAMIC, &format!("{steps:?}"));
    }
}

/// A helper that makes a closure, or calls one that does, does more than pass a call on.
#[test]
fn helper_that_passes_its_own_closure_on() {
    let later = log("1");
    for load in [
        "const load = async (q) => { return await other.find(q, () => { ws.id = q; }); };",
        "const load = async (q) => { const f = () => { ws.id = q; }; return await other.find(f); };",
        "const load = async (q) => { return await other.find(make(q, id)); };",
    ] {
        opaque(&[load, "await load(id);", GUARD, &later, WRITE]);
    }
    // The captured helper is a second cause.
    let nested = "const inner = async (q) => { return await other.find(q, () => { ws.id = q; }); }; const load = async (q) => { return await inner(q); };";
    let body = [nested, "await load(id);", GUARD, &later, WRITE].join("\n");
    assert_causes(state("src/a.ts", &body), NO_SUMMARY, &body);
    let reads = "const load = async (q) => { return await other.find(q, () => 1); };";
    proves(&[reads, "await load(id);", GUARD, &later, WRITE]);
}

/// A call may keep a closure it was given, and any later call may run it.
#[test]
fn closure_that_an_earlier_call_kept() {
    let later = log("1");
    // Code without a rule may have changed the row that it was not given.
    for (cause, keep) in [
        (UnboundResource, log(CHANGE)),
        (MayMutation, format!("mystery({CHANGE});")),
        (UnboundResource, format!("calc({CHANGE});")),
        (UnboundResource, format!("if (flag) {{ {} }}", log(CHANGE))),
        (
            UnboundResource,
            format!("try {{ {} }} catch (e) {{}}", log(CHANGE)),
        ),
        (MayMutation, format!("same({CHANGE});")),
        (MayMutation, format!("new wrap({CHANGE});")),
    ] {
        opaque_log(&[&keep, GUARD, &later, WRITE]);
        opaque(&[&keep, GUARD, "note();", WRITE]);
        // The closure may have run before the check.
        priced(cause, 0..1, &[&keep, GUARD, &later, GUARD, WRITE]);
        priced(cause, 0..1, &[&keep, GUARD, WRITE]);
        // These run nothing that they were not given, but they stand between the check and the
        // write.
        for call in ["calc(1);", "one();"] {
            priced(MayMutation, 0..1, &[&keep, GUARD, call, WRITE]);
        }
    }
    // The same through an object. Known loss: a pure call counts as one that may run the
    // closure, and when the object was given away before it got the closure, the check does
    // not count at all.
    let given = |closure: &str| format!("const o = {{ f: {closure} }}; {}", log("o"));
    let stored = |closure: &str| format!("const o = {{}}; {} o.f = {closure};", log("o"));
    let (after, read) = (["calc(1);", "one();"], "() => ws.id");
    opaque_log(&[&given(CHANGE), GUARD, &later, WRITE]);
    opaque(&[&stored(CHANGE), GUARD, &later, WRITE]);
    for keep in [given(CHANGE), stored(CHANGE)] {
        opaque(&[&keep, GUARD, "note();", WRITE]);
        opaque(&[&keep, GUARD, "calc(1);", WRITE]);
    }
    priced(UnboundResource, 0..1, &[&given(CHANGE), GUARD, WRITE]);
    priced(
        UnboundResource,
        0..1,
        &[&given(CHANGE), GUARD, &later, GUARD, WRITE],
    );
    priced(MayMutation, 0..1, &[&given(CHANGE), GUARD, "one();", WRITE]);
    opaque(&[&stored(CHANGE), GUARD, WRITE]);
    opaque(&[&stored(CHANGE), GUARD, &later, GUARD, WRITE]);
    opaque(&[&stored(CHANGE), GUARD, "one();", WRITE]);
    for keep in [given(read), stored(read)] {
        proves(&[&keep, GUARD, WRITE]);
        proves(&[&keep, GUARD, &later, WRITE]);
        for call in after {
            proves(&[&keep, GUARD, call, WRITE]);
        }
    }
    // A helper that gives its own closure to a call. Known loss: it may also have put the
    // closure into the row, so the guard alone does not count.
    opaque(&["build(ws, other);", GUARD, &later, WRITE]);
    opaque(&["build(ws, other);", GUARD, WRITE]);
    opaque(&[GUARD, "while (flag) {", &later, WRITE, &log(CHANGE), "}"]);
    // Another check is such a call too, for the facts of the first one.
    opaque(&[&log(CHANGE), GUARD, "admin(u, v);", WRITE]);
    proves(&[&log("() => ws.id"), GUARD, &later, WRITE]);
    proves(&[&later, GUARD, &later, WRITE]);
    proves(&[
        GUARD,
        &format!("if (flag) {{ {} return; }}", log(CHANGE)),
        &later,
        WRITE,
    ]);
}

/// The closure exists, but no call was given it before the write.
#[test]
fn closure_that_no_call_kept() {
    let later = log("1");
    proves(&[&format!("const f = {CHANGE};"), GUARD, &later, WRITE]);
    proves(&["const f = make(ws, other);", GUARD, &later, WRITE]);
}

/// A helper may call something after its check, which can run the closure. The two are
/// not told apart, so the first row is a known loss.
#[test]
fn helper_check_after_a_closure_was_kept() {
    let keep = log(CHANGE);
    for check in ["check(u, ws);", "checkThenNote(u, ws);"] {
        // Known loss: the check in the helper is over before the helper is.
        let alone = state("src/a.ts", &[check, WRITE].join("\n"));
        lost(alone, UnknownCause::MayMutation, check);
        proves(&[check, GUARD, WRITE]);
        unknown(
            &[&keep, check, WRITE],
            &[
                UnknownCause::InterproceduralNotSupported,
                UnknownCause::OpaqueCall,
            ],
        );
    }
}

#[test]
fn callback_that_calls() {
    opaque(&[GUARD, &log("() => { change(ws, other); }"), WRITE]);
    opaque(&[GUARD, &log("() => { mystery(ws); }"), WRITE]);
}

#[test]
fn inert_is_narrow() {
    // A closure that allocates another hands that one to whoever runs it.
    opaque(&[GUARD, &log(&format!("() => {CHANGE}")), WRITE]);
    opaque(&[GUARD, &log(&format!("() => ({{ f: {CHANGE} }})")), WRITE]);
    // A captured closure that is only returned is followed too.
    opaque(&[
        &format!("const f = {CHANGE};"),
        GUARD,
        &log("() => f"),
        WRITE,
    ]);
    opaque(&[GUARD, &log("(x = (ws.id = other)) => x"), WRITE]);
    opaque(&[GUARD, &log("async () => { await ws; }"), WRITE]);
}

/// Without this limit a callback could replace the checked value itself.
#[test]
fn closure_that_assigns_a_local_of_the_handler() {
    let unsupported = &[UnknownCause::UnsupportedConstruct];
    let by_key = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, k]);"#;
    let key = "let k = ws.id; admin(u, k);";
    proves(&[key, &log("1"), by_key]);
    unknown(&[key, &log("() => { k = other; }"), by_key], unsupported);
    let listen = r#"let k = id; other.on("data", d => { k = d; }); admin(u, k);"#;
    unknown(&[listen, &log("other"), by_key], unsupported);
}

/// An assignment to a captured name is lowered like any other unsupported code, so a
/// closure that only assigns a module-level name cannot be told from one that writes.
/// `last += d` may run code of `d`, which may be the checked row.
#[test]
fn closure_that_assigns_a_module_level_name() {
    for callback in ["d => { last = d; }", "d => { last += d; }"] {
        let listen = format!(r#"other.on("data", {callback});"#);
        opaque(&[&listen, GUARD, &log("other"), WRITE]);
        // Known loss: the guard itself receives a caller object that may be `other`.
        opaque(&[&listen, GUARD, WRITE]);
        opaque(&[&format!("other.cb = {callback};"), GUARD, WRITE]);
        // Known loss, no harm: the closure reaches no object of the caller, but the lowering
        // stops at an assignment to a name from outside, so the body counts as any write.
        opaque(&[GUARD, &log(callback), WRITE]);
    }
    let inert = r#"other.on("data", d => d.name);"#;
    proves(&[inert, GUARD, WRITE]);
    // Known loss: a store into an object of the caller may change any other object of it.
    priced(
        UnboundResource,
        0..1,
        &["other.cb = d => d.name;", GUARD, WRITE],
    );
}

#[test]
fn callback_that_changes_an_unrelated_object() {
    let call = log("() => { z.a = 2; }");
    // Known loss, no harm: the lowering stops at a captured name that was declared with an
    // object literal, so the body counts as any write.
    opaque(&["const z = { a: 1 };", GUARD, &call, WRITE]);
    // Once a caller object was given away, unknown code may hold the row.
    opaque(&["const z = { a: 1 }; mystery(other);", GUARD, &call, WRITE]);
}

/// Assumption: a declared sink has done its own write before it runs a closure.
#[test]
fn the_sinks_own_write_is_decided_before_its_callback() {
    let own = |cb: &str| WRITE.replace("]);", &format!("], {cb});"));
    for callback in ["() => { other.json(1); }", CHANGE] {
        // Known loss: a function that is made between the check and the write.
        unknown(&[GUARD, &own(callback)], &[UnknownCause::MayMutation]);
        let made = format!("const cb = {callback};");
        proves(&[&made, GUARD, &own("cb")]);
    }
    opaque(&[GUARD, &own(CHANGE), WRITE]);
}

/// `put` stores a closure in the row, `fill` in an object that holds the row.
const ORDER_HELPERS: &str = r#"
function put(x, y) { x.f = () => { x.id = y; }; }
function putAgain(x, y, n) { if (n) { putAgain(x, y, 0); } x.f = () => { x.id = y; }; }
function give(x, y) { put(x, y); }
function both(u, x, y) { put(x, y); admin(u, x); }
function start(u, x) { return adminLater(u, x); }
function putRow(o, y) { o.row.f = () => { o.row.id = y; }; }
function putFirst(a, y) { a[0].f = () => { a[0].id = y; }; }
function fill(m) { m.f = () => { m.row.id = 1; }; }
function fillRead(m) { m.f = () => m.row.id; }
function fillPart(m, b) { m.f = () => { b.row.id = 1; }; }
function ask(u, x) { return admin(u, x); }
function askNested(u, x) { return ask(u, x); }
function askOnly(u, x, y) { const f = () => { x.id = y; }; return admin(u, x); }
function askUnknown(o) { const f = () => { o.id = 1; }; mystery(1); return admin(1, o); }
function odd(m) { new Box(1); m.f = () => { m.row.id = 1; }; }
function callOdd(m) { odd(m); }
function putSame(x, y) { x.f = () => { x.id = y; }; return x; }
function putSameNested(x, y) { return putSame(x, y); }
function tick(m, n) { if (n) { tick(m, 0); } m.a = 1; }
function tickOnce(m) { m.a = 1; }
"#;
const PUT: &str = "put(ws, other);";

fn ordered(file: &str, helpers: &str, steps: &[&str]) -> Answers {
    let body = steps.join("\n");
    state_of_source(
        file,
        &format!(
            "{IMPORTS}{HELPERS}{helpers}export async function run(u, id, ws, other, flag, v) {{\n{body}\n}}\n",
            HELPERS = if file.ends_with(".ts") { HELPERS } else { "" },
        ),
    )
}

#[track_caller]
fn order_priced(moved: Range<usize>, steps: &[&str]) {
    priced_in(
        MayMutation,
        |steps| ordered("src/a.ts", ORDER_HELPERS, steps),
        moved,
        steps,
    );
}

#[track_caller]
fn order_proves(steps: &[&str]) {
    assert_eq!(
        ordered("src/a.ts", ORDER_HELPERS, steps),
        PROOF,
        "{steps:?}"
    );
}

#[track_caller]
fn order_opaque(steps: &[&str]) {
    assert_eq!(
        ordered("src/a.ts", ORDER_HELPERS, steps),
        TaskState::Unknown(vec![UnknownCause::OpaqueCall]),
        "{steps:?}"
    );
}

#[track_caller]
fn order_unknown(steps: &[&str], causes: &[UnknownCause]) {
    let found = ordered("src/a.ts", ORDER_HELPERS, steps);
    assert_causes(found, causes, &format!("{steps:?}"));
}

/// A check and a write that are over cannot be changed by what a later helper creates.
#[test]
fn helper_closure_counts_only_for_later_calls() {
    let sink = log("ws");
    order_proves(&[GUARD, WRITE, PUT]);
    order_proves(&[GUARD, &sink, WRITE, PUT]);
    // Known loss: the check in the helper is over before the helper is.
    let give = "give(ws, other);";
    let alone = ordered("src/a.ts", ORDER_HELPERS, &["check(u, ws);", WRITE, give]);
    lost(alone, UnknownCause::MayMutation, give);
    order_proves(&["check(u, ws);", GUARD, WRITE, give]);
    order_proves(&["if (flag) {", PUT, "return;", "}", GUARD, &sink, WRITE]);
    order_opaque(&[PUT, GUARD, &sink, WRITE]);
    order_opaque(&["putAgain(ws, other, v);", GUARD, &sink, WRITE]);
    order_opaque(&["if (flag) {", PUT, "}", GUARD, &sink, WRITE]);
    order_opaque(&["both(u, ws, other);", &sink, WRITE]);
    order_unknown(
        &["give(ws, other);", "check(u, ws);", &sink, WRITE],
        NO_SUMMARY,
    );
}

/// TSX and JavaScript helpers have no summary, so one that calls an import may give a
/// closure away.
#[test]
fn helper_closure_counts_only_for_later_calls_on_tsx_and_javascript() {
    let opaque = TaskState::Unknown(vec![UnknownCause::OpaqueCall]);
    let sink = log("ws");
    for file in ["src/a.tsx", "src/a.js"] {
        let run = |steps: &[&str]| {
            let helper = "function h(x) { mystery(x); }\n";
            ordered(file, helper, steps)
        };
        // Known loss: a helper that calls an import is given the row, also behind the write.
        let behind = run(&[GUARD, WRITE, "h(ws);"]);
        lost(behind, UnknownCause::ContextUnsupported, file);
        for behind in ["h(1);", "mystery(ws);"] {
            let steps = [GUARD, WRITE, behind];
            assert_eq!(run(&steps), PROOF, "{file} {behind}");
        }
        for before in ["h(ws);", "h([ws]);", "const w = ws; h(w);"] {
            let late = run(&[before, GUARD, &sink, WRITE]);
            assert_eq!(late, opaque, "{file} {before}");
        }
        // The helper may have thrown after it gave the row away.
        let handler = run(&["try {", "h(ws);", "} catch (e) {", GUARD, &sink, WRITE, "}"]);
        assert_causes(handler, OPAQUE_AND_UNSUPPORTED, file);
    }
    let looped = |steps: &[&str]| {
        let helper = "function h(x) { mystery(x); }\n";
        ordered("src/a.tsx", helper, steps)
    };
    let (open, close) = ("while (flag) {", "}");
    let behind = looped(&[open, GUARD, WRITE, close, "h(ws);"]);
    lost(behind, UnknownCause::ContextUnsupported, "loop");
    assert_eq!(looped(&[open, GUARD, WRITE, close, "h(1);"]), PROOF);
    assert_eq!(
        looped(&[open, GUARD, &sink, WRITE, "h(ws);", close]),
        opaque
    );
}

#[test]
fn helper_closure_in_an_earlier_round_of_a_loop() {
    let sink = log("ws");
    let open = "while (flag) {";
    order_proves(&[open, GUARD, WRITE, "}", PUT]);
    order_opaque(&[open, GUARD, &sink, WRITE, PUT, "}"]);
    order_opaque(&[
        open,
        GUARD,
        &sink,
        WRITE,
        "if (v) {",
        PUT,
        "continue;",
        "}",
        "}",
    ]);
    let leave = [
        "a: while (flag) {",
        "while (v) {",
        PUT,
        "break a;",
        "}",
        "}",
    ];
    order_opaque(&[&leave[..], &[GUARD, &sink, WRITE]].concat());
    order_opaque(&["try {", PUT, "} catch (e) {", GUARD, &sink, WRITE, "}"]);
    order_unknown(
        &["try {", PUT, "} finally {", GUARD, &sink, WRITE, "}"],
        UNSUPPORTED,
    );
}

/// A guard that is awaited later has not finished when the helper runs.
#[test]
fn helper_closure_while_a_guard_is_pending() {
    let pending = "const p = adminLater(u, ws);";
    order_proves(&["await adminLater(u, ws);", WRITE, PUT]);
    order_proves(&[pending, "await p;", WRITE, PUT]);
    for into in [PUT, "put(ws.meta, ws);", "putRow({ row: ws }, other);"] {
        order_unknown(&[pending, into, "await p;", WRITE], OPAQUE);
        order_unknown(
            &[pending, "if (flag) {", into, "}", "await p;", WRITE],
            DYNAMIC,
        );
        let object = "const o = { p: adminLater(u, ws) };";
        order_unknown(&[object, into, "await o.p;", WRITE], OPAQUE);
        order_unknown(
            &["const p = start(u, ws);", into, "await p;", WRITE],
            OPAQUE,
        );
    }
    let all = "await Promise.all([adminLater(u, ws), put(ws, other)]);";
    order_unknown(&[all, WRITE], OPAQUE);
    // The guard runs where the closure is called, not where it is created.
    let later = "const g = () => admin(u, ws);";
    order_unknown(&[later, PUT, "g();", &log("ws"), WRITE], OPAQUE);
}

#[test]
fn helper_closure_under_another_name_of_the_row() {
    let sink = log("ws");
    for given in [
        "putRow({ row: ws }, other);",
        "putFirst([ws], other);",
        "const w = ws; put(w, other);",
        "const w = flag ? ws : other; put(w, 1);",
    ] {
        order_opaque(&[given, GUARD, &sink, WRITE]);
        order_proves(&[GUARD, WRITE, given]);
    }
}

/// An earlier call may have kept an object that holds no closure yet. Once one is put
/// into it, any later call may run that closure.
#[test]
fn closure_put_into_an_object_that_an_earlier_call_was_given() {
    let bag = "const bag = { row: ws };";
    let (kept, next) = (log("bag"), log("1"));
    let made = "const f = make(ws, other);";
    for store in [
        "fill(bag);",
        "const b = bag; fill(b);",
        "const b = flag ? bag : { row: ws }; fill(b);",
        "fillPart(bag.part, bag);",
    ] {
        order_opaque(&[bag, &kept, GUARD, store, &next, WRITE]);
        order_opaque(&[bag, &kept, store, GUARD, &next, WRITE]);
        // Known loss: no call runs between the check and the write.
        order_opaque(&[bag, &kept, store, GUARD, WRITE]);
        // The write is already over. Known loss: the first call may have kept the row, and the
        // check itself is a later call.
        let over = [bag, &kept, GUARD, WRITE, store, &next];
        let over = ordered("src/a.ts", ORDER_HELPERS, &over);
        lost(over, UnknownCause::MayMutation, store);
        order_proves(&[bag, GUARD, WRITE, &kept, store, &next]);
    }
    order_opaque(&[
        bag,
        "if (flag) {",
        &kept,
        "}",
        "fill(bag);",
        GUARD,
        &next,
        WRITE,
    ]);
    let more = [bag, "admin(u, ws, bag);", "fill(bag);", GUARD, &next, WRITE];
    assert_eq!(
        ordered("src/a.ts", ORDER_HELPERS, &more),
        TaskState::Unknown(vec![
            UnknownCause::GuardActionMismatch,
            UnknownCause::OpaqueCall
        ]),
    );
    order_opaque(&[bag, &kept, made, GUARD, "bag.f = f;", &next, WRITE]);
    order_opaque(&[
        bag,
        &kept,
        made,
        "const o = {}; o.f = f; bag.o = o;",
        GUARD,
        &next,
        WRITE,
    ]);
    // The store is a change of an object that holds the row and that other code has.
    order_priced(1..3, &[bag, &kept, "fillRead(bag);", GUARD, &next, WRITE]);
    order_priced(1..3, &[bag, &kept, "fillRead(bag);", GUARD, WRITE]);
}

/// What a branch, a round of a loop or a call that threw did before still counts where
/// the paths meet, whichever of them comes first.
#[test]
fn helper_closure_and_given_object_where_paths_meet() {
    let (made, next) = ("f = make(ws, other);", log("1"));
    let (first, run_f) = ("let f = 1;", log("f"));
    order_opaque(&[first, "if (flag) {", made, "}", GUARD, &run_f, WRITE]);
    let other_branch = ["if (flag) { f = 2; } else {", made, "}"];
    order_opaque(&[&[first], &other_branch[..], &[GUARD, &run_f, WRITE]].concat());
    order_proves(&[&[first], &other_branch[..], &[GUARD, WRITE]].concat());
    order_opaque(&[first, "while (flag) {", GUARD, &run_f, WRITE, made, "}"]);
    let threw = ["try {", made, &next, "} catch (e) {", GUARD];
    order_opaque(&[&[first], &threw[..], &[&run_f, WRITE, "}"]].concat());
    order_proves(&[&[first], &threw[..], &[WRITE, "}"]].concat());

    // Only `kept` gives the bag away here: the closure is stored without a call.
    let start = ["const bag = { row: ws };", "const f = make(ws, other);"];
    let (kept, store) = (log("bag"), "bag.f = f;");
    let end = [store, GUARD, &next, WRITE];
    order_proves(&[&start[..], &end].concat());
    order_opaque(&[&start[..], &["if (flag) {", &kept, "}"], &end].concat());
    order_opaque(&[&start[..], &["if (flag) { } else {", &kept, "}"], &end].concat());
    order_opaque(&[&start[..], &["while (flag) {"], &end, &[&kept, "}"]].concat());
    let threw = ["try {", &kept, &next, "} catch (e) {"];
    order_opaque(&[&start[..], &threw, &end, &["}"]].concat());
    order_proves(&[&start[..], &["try {", &next, "} catch (e) {"], &end, &["}"]].concat());
    // A constructor may keep what it is given too.
    let held = "const z = new Map([[1, bag]]);";
    order_opaque(&[&start[..], &[held], &end].concat());
    // Known loss: no call runs between the check and the write.
    order_opaque(&[&start[..], &[held, store, GUARD, WRITE]].concat());
    // The constructor was given the bag, which holds the row.
    order_priced(2..3, &[&start[..], &[held, GUARD, WRITE]].concat());
}

/// The closure is made only after the bag was given away, so nothing but the record of
/// that call connects them. It has to outlast a branch, a loop and a call that threw.
#[test]
fn object_given_away_before_the_closure_exists() {
    fn join<'a>(parts: [&[&'a str]; 4]) -> Vec<&'a str> {
        parts.concat()
    }
    let bag = "const bag = { row: ws };";
    let (kept, next) = (log("bag"), log("1"));
    let late = ["const f = make(ws, other);", "bag.f = f;"];
    let end = [late[0], late[1], GUARD, &next, WRITE];
    order_proves(&join([&[bag], &[], &end, &[]]));
    order_opaque(&join([&[bag], &[&kept], &end, &[]]));
    order_opaque(&join([&[bag], &["if (flag) {", &kept, "}"], &end, &[]]));
    order_opaque(&join([
        &[bag],
        &["if (flag) { } else {", &kept, "}"],
        &end,
        &[],
    ]));
    order_proves(&join([&[bag], &["while (flag) {"], &end, &["}"]]));
    order_opaque(&join([&[bag], &["while (flag) {"], &end, &[&kept, "}"]]));
    order_proves(&join([
        &[bag],
        &["try {", &next, "} catch (e) {"],
        &end,
        &["}"],
    ]));
    order_opaque(&join([
        &[bag],
        &["try {", &kept, &next, "} catch (e) {"],
        &end,
        &["}"],
    ]));
    // A constructor may keep what it is given too.
    let held = "const z = new Map([[1, bag]]);";
    // Known loss: the constructor was given literals only.
    let literals = "const z = new Map([[1, 2]]);";
    order_priced(1..2, &join([&[bag], &[literals], &end, &[]]));
    order_opaque(&join([&[bag], &[held], &end, &[]]));
    // Known loss: no call runs between the check and the write.
    order_opaque(&[bag, held, late[0], late[1], GUARD, WRITE]);
    order_priced(1..2, &[bag, held, late[0], GUARD, WRITE]);
}

/// A guard may return the row it was given, also through helpers. A closure that such a
/// helper creates and drops is in neither of them.
#[test]
fn result_of_a_guard_in_a_helper() {
    let sink = log("ws");
    for b in ["const b = ask(u, ws);", "const b = askNested(u, ws);"] {
        order_unknown(
            &[b, "b.f = () => { ws.id = other; };", GUARD, &sink, WRITE],
            NO_SUMMARY,
        );
        order_unknown(&[b, "put(b, other);", GUARD, &sink, WRITE], OPAQUE);
        order_unknown(&[b, GUARD, "b.id = other;", WRITE], UNSUPPORTED);
        order_proves(&[b, GUARD, &sink, WRITE]);
    }
    let b = "const b = askOnly(u, ws, other);";
    order_proves(&[b, GUARD, &sink, WRITE]);
    order_proves(&[b, GUARD, &log("b"), WRITE]);
    // Known loss: the helper runs unknown code, so its result counts as any object of the
    // caller that may hold the closure, although it was only given a local object.
    order_opaque(&["const b = askUnknown({});", GUARD, WRITE]);
}

/// A helper that is not fully supported, or that returns its argument, may still store a
/// closure. So may a helper that calls one.
#[test]
fn closure_stored_by_a_helper_without_a_full_summary() {
    let bag = "const bag = { row: ws };";
    for store in ["odd(bag);", "callOdd(bag);"] {
        order_opaque(&[bag, store, GUARD, &log("bag"), WRITE]);
        order_opaque(&[bag, store, GUARD, &log("1"), WRITE]);
        // Known loss: the helper stores the closure in an object that is not its own.
        order_opaque(&[bag, store, GUARD, WRITE]);
    }
    for put in ["putSame(ws, other)", "putSameNested(ws, other)"] {
        // The helper returns its argument, which is a second cause.
        for steps in [
            [&format!("{put};"), GUARD, &log("ws"), WRITE],
            [&format!("const r = {put};"), GUARD, &log("r"), WRITE],
        ] {
            assert_causes(ordered("src/a.ts", ORDER_HELPERS, &steps), NO_SUMMARY, put);
        }
    }
    // Recursion alone does not count as creating a closure. Known loss: it counts as a change.
    let o = "const o = {};";
    order_priced(1..2, &[o, "tick(o, v);", GUARD, &log("o"), WRITE]);
    order_proves(&[o, "tickOnce(o);", GUARD, &log("o"), WRITE]);
}

/// Helpers that give an object of their own to a call, which may keep it. `held` and its
/// variants return that object, `quiet` and its variants put a closure into it.
const KEEP_HELPERS: &str = r#"
function sink(x) { query("INSERT INTO log(x) VALUES ($1)", [1], x); }
function held() { const bag = {}; query("INSERT INTO log(x) VALUES ($1)", [1], bag); return bag; }
function heldNested() { return held(); }
function heldTwice() { return heldNested(); }
function heldBox() { const bag = {}; query("INSERT INTO log(x) VALUES ($1)", [1], bag); return { m: bag }; }
function heldIn() { const bag = {}; query("INSERT INTO log(x) VALUES ($1)", [1], { m: bag }); return bag; }
function heldPart() { const bag = {}; query("INSERT INTO log(x) VALUES ($1)", [1], bag); const r = { m: bag }; return r.m; }
function heldGuard(u) { const bag = {}; admin(u, bag); return bag; }
function heldAnswer() { const bag = {}; return admin(1, bag); }
function heldIf(n) { const bag = {}; if (n) { query("INSERT INTO log(x) VALUES ($1)", [1], bag); } return bag; }
function heldOne(n) { const bag = {}; if (n) { return {}; } query("INSERT INTO log(x) VALUES ($1)", [1], bag); return bag; }
function heldFinally() { const bag = {}; try { return bag; } finally { query("INSERT INTO log(x) VALUES ($1)", [1], bag); } }
async function heldLater() { const bag = {}; query("INSERT INTO log(x) VALUES ($1)", [1], bag); return bag; }
function heldAgain(n) { if (n) { return heldAgain(0); } const bag = {}; query("INSERT INTO log(x) VALUES ($1)", [1], bag); return bag; }
function heldByHelper() { const bag = {}; sink(bag); return bag; }
function heldNew() { const r = { m: new Box(1) }; return r; }
function heldOr(n, x) { const bag = {}; query("INSERT INTO log(x) VALUES ($1)", [1], bag); return n ? bag : x; }
function notHeld() { const bag = {}; return bag; }
function notHeldNested() { return notHeld(); }
function notHeldAgain(n) { if (n) { return notHeldAgain(0); } const bag = {}; return bag; }
function notHeldOther() { const bag = {}; query("INSERT INTO log(x) VALUES ($1)", [1], {}); return bag; }
function notHeldSum(n) { const bag = { m: n + 1 }; return bag; }
function store(o) { o.f = () => { mystery(1); }; }
function storeNested(o) { store(o); }
function storeRead(o) { o.f = () => o.id; }
function storeOther(o) { const q = {}; o.f = () => q.id; }
function made() { return () => { mystery(1); }; }
function quiet() { const bag = {}; query("INSERT INTO log(x) VALUES ($1)", [1], bag); store(bag); }
function quietNested() { quiet(); }
function quietStore() { const bag = {}; query("INSERT INTO log(x) VALUES ($1)", [1], bag); storeNested(bag); }
function quietMade() { const bag = {}; query("INSERT INTO log(x) VALUES ($1)", [1], bag); bag.f = made(); }
function quietIf(n) { const bag = {}; if (n) { query("INSERT INTO log(x) VALUES ($1)", [1], bag); store(bag); } }
function quietAgain(n) { if (n) { quietAgain(0); } const bag = {}; query("INSERT INTO log(x) VALUES ($1)", [1], bag); store(bag); }
async function quietLater() { const bag = {}; query("INSERT INTO log(x) VALUES ($1)", [1], bag); store(bag); }
function quietSame(x) { const bag = {}; query("INSERT INTO log(x) VALUES ($1)", [1], bag); store(bag); return x; }
function quietThrow(n) { const bag = {}; query("INSERT INTO log(x) VALUES ($1)", [1], bag); store(bag); if (n) { throw 1; } }
function quietThrowAll() { const bag = {}; query("INSERT INTO log(x) VALUES ($1)", [1], bag); store(bag); throw 1; }
function notQuiet() { const bag = {}; store(bag); }
function notQuietRead() { const bag = {}; query("INSERT INTO log(x) VALUES ($1)", [1], bag); storeRead(bag); }
function notQuietOther() { const bag = {}; query("INSERT INTO log(x) VALUES ($1)", [1], bag); storeOther(bag); }
function notQuietSame(x) { const bag = {}; query("INSERT INTO log(x) VALUES ($1)", [1], bag); return x; }
"#;

/// The program names exactly these causes in each of its three forms.
#[track_caller]
fn assert_causes(found: Answers, causes: &[UnknownCause], row: &str) {
    assert_eq!(found, TaskState::Unknown(causes.to_vec()), "{row}");
}

#[track_caller]
fn keep_state(steps: &[&str]) -> Answers {
    ordered("src/a.ts", KEEP_HELPERS, steps)
}

#[track_caller]
fn keep_priced(moved: Range<usize>, steps: &[&str]) {
    priced_in(MayMutation, keep_state, moved, steps);
}

#[track_caller]
fn keep_proves(steps: &[&str]) {
    assert_eq!(keep_state(steps), PROOF, "{steps:?}");
}

#[track_caller]
fn keep_opaque(steps: &[&str]) {
    let opaque = TaskState::Unknown(vec![UnknownCause::OpaqueCall]);
    assert_eq!(keep_state(steps), opaque, "{steps:?}");
}

/// A call in the helper may have kept the object that the helper returns. A closure that
/// the handler puts into it can then run during any later call.
#[test]
fn closure_put_into_a_result_that_a_call_in_the_helper_kept() {
    let next = log("1");
    let puts = [
        format!("b.f = {CHANGE};"),
        "b.f = make(ws, other);".to_owned(),
        "stash(b, ws, other);".to_owned(),
    ];
    for result in [
        "held()",
        "heldNested()",
        "heldTwice()",
        "heldBox()",
        "heldBox().m",
        "heldIn()",
        "heldPart()",
        "heldGuard(u)",
        "heldAnswer()",
        "heldIf(v)",
        "heldOne(v)",
        "heldFinally()",
        "await heldLater()",
        "heldAgain(v)",
        "heldByHelper()",
        "heldNew()",
        "heldOr(1, 1)",
    ] {
        let b = format!("const b = {result};");
        // These have no summary, which is a second cause.
        let causes = match result {
            "heldPart()" | "heldGuard(u)" | "heldAnswer()" | "heldOr(1, 1)" => NO_SUMMARY,
            _ => OPAQUE,
        };
        for put in &puts {
            for steps in [
                [&b, put, GUARD, &next, WRITE],
                [GUARD, &b, put, &next, WRITE],
            ] {
                assert_causes(keep_state(&steps), causes, &format!("{steps:?}"));
            }
        }
        // Known loss: nothing runs between the check and the write, but the result of a call
        // may be any object, also the row.
        let stored = [&b, &puts[0], GUARD, WRITE];
        assert_causes(keep_state(&stored), causes, result);
        // The closure only reads, but `b` may be the row for the four calls below, and then the
        // store changes it. Known loss: `heldFinally` has no summary.
        let read = [&b, "b.f = () => ws.id;", GUARD, &next, WRITE];
        if result == "heldFinally()" {
            keep_opaque(&read);
        } else if result == "heldAnswer()" {
            keep_priced(1..2, &read);
        } else if ["heldGuard(u)", "heldNew()"].contains(&result) {
            keep_proves(&read);
        } else {
            keep_priced(0..2, &read);
        }
        // Known loss: a helper with `finally` may have stored a closure of its own.
        let unused = [&b, GUARD, &next, WRITE];
        if result == "heldFinally()" {
            keep_opaque(&unused);
        } else if ["heldGuard(u)", "heldAnswer()", "heldNew()"].contains(&result) {
            keep_proves(&unused);
        } else {
            // Known loss: a helper that gives an object to a sink counts as a change of the row.
            keep_priced(0..1, &unused);
        }
    }
    // Known loss: no call has seen the object, but the result of a call may be any object.
    for result in [
        "notHeld()",
        "notHeldNested()",
        "notHeldAgain(v)",
        "notHeldOther()",
        "box(v)",
    ] {
        let b = format!("const b = {result};");
        keep_opaque(&[&b, &puts[0], GUARD, &next, WRITE]);
        keep_opaque(&[GUARD, &b, &puts[0], &next, WRITE]);
        let read = "b.f = () => ws.id;";
        if result == "notHeldOther()" {
            keep_priced(0..2, &[&b, read, GUARD, &next, WRITE]);
        } else {
            keep_proves(&[&b, read, GUARD, &next, WRITE]);
        }
        // Known loss: a helper is called between the check and the write.
        let between = keep_state(&[GUARD, &b, read, &next, WRITE]);
        lost(between, UnknownCause::MayMutation, result);
    }
    // Known loss: a helper with an operator has no summary.
    let sum = "const b = notHeldSum(v);";
    keep_opaque(&[sum, &puts[0], GUARD, &next, WRITE]);
    keep_opaque(&[GUARD, sum, &puts[0], &next, WRITE]);
}

/// A call in the helper may have kept a closure that runs code which already has the row.
#[test]
fn closure_that_a_call_in_the_helper_kept() {
    let next = log("1");
    let given = "mystery(ws);";
    for quiet in [
        "quiet();",
        "quietNested();",
        "quietStore();",
        "quietMade();",
        "quietIf(v);",
        "await quietLater();",
        "try { quietThrow(v); } catch (e) { }",
        "try { quietThrowAll(); } catch (e) { }",
    ] {
        keep_opaque(&[given, quiet, GUARD, &next, WRITE]);
        keep_opaque(&[quiet, given, GUARD, &next, WRITE]);
        let causes = if quiet.starts_with("await") {
            DYNAMIC
        } else {
            OPAQUE
        };
        assert_causes(
            keep_state(&[given, GUARD, quiet, &next, WRITE]),
            causes,
            quiet,
        );
        // Known loss: no call runs between the check and the write.
        keep_opaque(&[given, quiet, GUARD, WRITE]);
    }
    // This helper returns its argument, so it has no summary, which is a second cause.
    let quiet = "quietSame(1);";
    for steps in [
        &[given, quiet, GUARD, &next, WRITE][..],
        &[quiet, given, GUARD, &next, WRITE],
        &[given, quiet, GUARD, WRITE],
    ] {
        let causes = vec![
            UnknownCause::InterproceduralNotSupported,
            UnknownCause::OpaqueCall,
        ];
        assert_eq!(keep_state(steps), TaskState::Unknown(causes), "{steps:?}");
    }
    assert_causes(
        keep_state(&[given, GUARD, quiet, &next, WRITE]),
        NO_SUMMARY,
        quiet,
    );
    // Known loss: `query` in the outer round may run the closure that the inner round kept,
    // so the helper runs unknown code and may have put a closure into its argument.
    for rest in [&[GUARD, &next, WRITE][..], &[GUARD, WRITE]] {
        keep_opaque(&[&[given, "quietAgain(v);"], rest].concat());
    }
    // Known loss: the frontend does not read the captured constant, so the closure does not
    // count as one that only reads.
    keep_opaque(&[given, "notQuietOther();", GUARD, &next, WRITE]);
    // The row was given away before the check, and the helper gives an object to a sink.
    let quiet = "notQuietSame(1);";
    keep_priced(0..2, &[given, quiet, GUARD, &next, WRITE]);
    keep_priced(0..2, &[quiet, given, GUARD, &next, WRITE]);
    keep_priced(0..2, &[given, quiet, GUARD, WRITE]);
    // Known loss: an object given to a helper that stores a closure counts as kept, because
    // it may be the row under another name.
    keep_opaque(&[given, "notQuiet();", GUARD, &next, WRITE]);
}

/// TSX and Python lower no field write in a handler and JavaScript no function, so there
/// the cause is another one, also in the rows that would be proofs on TypeScript.
#[test]
fn object_that_a_call_in_the_helper_kept_in_other_languages() {
    let next = log("1");
    let helpers = r#"function held() { const bag = []; query("INSERT INTO log(x) VALUES ($1)", [1], bag); return bag; }
"#;
    let unsupported = TaskState::Unknown(vec![UnknownCause::UnsupportedConstruct]);
    for file in ["src/a.tsx", "src/a.js"] {
        let put = "b.f = () => mystery(ws);";
        let steps = ["const b = held();", put, GUARD, &next, WRITE];
        assert_eq!(ordered(file, helpers, &steps), unsupported, "{file}");
    }

    let python = |steps: &[&str]| {
        let body: String = steps.iter().map(|line| format!("    {line}\n")).collect();
        state_of_source(
            "src/a.py",
            &format!(
                r#"from authlib import admin
from dblib import query
from helpers import mystery
def held():
    bag = []
    query("INSERT INTO log(x) VALUES ($1)", [1], bag)
    return bag
def held_nested():
    return held()
def not_held():
    bag = []
    return bag
def store(o):
    o.f = lambda: mystery(1)
def quiet():
    bag = []
    query("INSERT INTO log(x) VALUES ($1)", [1], bag)
    store(bag)
def not_quiet():
    bag = []
    store(bag)
def run(u, id, ws, other, v):
{body}"#
            ),
        )
    };
    const GUARD: &str = "admin(u, ws)";
    const WRITE: &str = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, ws.id])"#;
    const NEXT: &str = r#"query("INSERT INTO log(x) VALUES ($1)", [1], 1)"#;
    const PUT_INTO: &str = "b.f = lambda: mystery(ws)";
    for b in ["b = held()", "b = held_nested()", "b = not_held()"] {
        assert_eq!(
            python(&[b, PUT_INTO, GUARD, NEXT, WRITE]),
            unsupported,
            "{b}"
        );
        assert_eq!(python(&[b, PUT_INTO, GUARD, WRITE]), unsupported, "{b}");
    }
    for quiet in ["quiet()", "not_quiet()"] {
        let steps = ["mystery(ws)", quiet, GUARD, NEXT, WRITE];
        assert_eq!(python(&steps), unsupported, "{quiet}");
    }
}

/// Unknown code may still hold the object that it returns, also a constructor. A closure
/// that the handler puts into that object can then run during any later call.
#[test]
fn closure_put_into_the_result_of_an_unknown_call() {
    let next = log("1");
    for result in [
        "mystery(1)",
        "mystery()",
        "await mystery(1)",
        "new Box(1)",
        "new Box()",
    ] {
        let b = format!("const b = {result};");
        for put in [
            format!("b.f = {CHANGE};"),
            "stash(b, ws, other);".to_owned(),
        ] {
            keep_opaque(&[&b, &put, GUARD, &next, WRITE]);
        }
        // Known loss: `b` may be the row, so the closure may be in the row, also when a
        // helper puts it there.
        keep_opaque(&[&b, &format!("b.f = {CHANGE};"), GUARD, WRITE]);
        keep_opaque(&[&b, "stash(b, ws, other);", GUARD, WRITE]);
        let read = "b.f = () => ws.id;";
        keep_priced(1..2, &[&b, read, GUARD, &next, WRITE]);
        keep_priced(1..2, &[&b, read, GUARD, WRITE]);
        keep_proves(&[&b, GUARD, &next, WRITE]);
        // Known loss: the closure is in another object, which no call has seen.
        let own = ["const o = {};", "o.f = () => { ws.id = other; };"];
        keep_priced(0..2, &[&own[..], &[&b, GUARD, &next, WRITE]].concat());
    }
    let unsupported = TaskState::Unknown(vec![UnknownCause::UnsupportedConstruct]);
    let python = |steps: &[&str]| {
        let body: String = steps.iter().map(|line| format!("    {line}\n")).collect();
        state_of_source(
            "src/a.py",
            &format!(
                "from authlib import admin\nfrom dblib import query\nfrom helpers import mystery\ndef run(u, id, ws, other, v):\n{body}"
            ),
        )
    };
    let (b, put, guard) = (
        "b = mystery(1)",
        "b.f = lambda: mystery(ws)",
        "admin(u, ws)",
    );
    let next = r#"query("INSERT INTO log(x) VALUES ($1)", [1], 1)"#;
    let write = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, ws.id])"#;
    // Python lowers no field write in a handler.
    assert_eq!(python(&[b, put, guard, next, write]), unsupported);
    assert_eq!(python(&[b, put, guard, write]), unsupported);
    assert_eq!(python(&[b, guard, next, write]), PROOF);
}

const OPERATOR_HELPERS: &str = r#"
function sum(a, b) { return a + b; }
function twice(a) { return a * 2; }
function unused(a) { const q = a + 1; return 1; }
function equal(a) { return a === 1; }
function text(a) { return `x${a}`; }
function nested(a) { return sum(a, 1); }
function element(a) { return a[a]; }
function ofCall(a) { return mystery(a) + 1; }
function ofArgument(f, a) { return f(a) + 1; }
function withClosure(a) { const f = () => { mystery(1); }; return a + 1; }
"#;

/// An operator gives back a primitive value, so a helper that uses one gives no closure
/// away. What the operator converts was passed by the caller, which checks it.
#[test]
fn helper_with_an_operator() {
    let next = log("1");
    let state = |steps: &[&str]| ordered("src/a.ts", OPERATOR_HELPERS, steps);
    let given = "mystery(ws);";
    for call in [
        "sum(v, 1);",
        "twice(v);",
        "unused(v);",
        "equal(v);",
        "text(v);",
        "nested(v);",
    ] {
        assert_eq!(state(&[call, GUARD, &next, WRITE]), PROOF, "{call}");
        // The row was given away before the check. The operator adds no cause.
        priced_in(
            MayMutation,
            state,
            0..1,
            &[given, call, GUARD, &next, WRITE],
        );
    }
    // Any other unsupported step, an unknown call or a closure still counts.
    let opaque = TaskState::Unknown(vec![UnknownCause::OpaqueCall]);
    for (call, causes) in [
        ("element(v);", OPAQUE),
        ("ofCall(v);", OPAQUE),
        ("ofArgument(mystery, v);", OPAQUE_AND_UNSUPPORTED),
        ("withClosure(v);", OPAQUE),
    ] {
        assert_causes(state(&[given, call, GUARD, &next, WRITE]), causes, call);
    }
    // The conversion runs before the check and changes the row, also through a helper.
    let n = "const n = { valueOf: () => { ws.id = other; } };";
    let unsupported = TaskState::Unknown(vec![UnknownCause::UnsupportedConstruct]);
    for (helper, own) in [("sum(n, 1);", "n + 1;"), ("twice(n);", "n * 2;")] {
        priced_in(MayMutation, state, 1..2, &[n, own, GUARD, &next, WRITE]);
        assert_eq!(state(&[n, helper, GUARD, &next, WRITE]), opaque, "{helper}");
        priced_in(UnboundResource, state, 1..2, &[n, own, GUARD, WRITE]);
        assert_eq!(state(&[n, helper, GUARD, WRITE]), opaque, "{helper}");
        let inert = "const n = { valueOf: () => 1 };";
        for call in [own, helper] {
            assert_eq!(state(&[inert, call, GUARD, WRITE]), PROOF, "{call}");
        }
        // After the check the conversion changes the row.
        assert_eq!(state(&[n, GUARD, own, WRITE]), unsupported, "{own}");
        assert_eq!(state(&[n, GUARD, helper, WRITE]), opaque, "{helper}");
    }
}

/// Helpers that hand an argument on without a call, and helpers that store a closure.
const HAND_HELPERS: &str = r#"
function sink(x) { query("INSERT INTO log(x) VALUES ($1)", [1], x); }
function id(o) { return o; }
function child(o) { return o.child; }
function pick(a, b, c) { return c ? a : b; }
function hold(o) { return { m: o }; }
function holdArray(o) { return [o]; }
function keepOutside(o) { last = o; }
function readOutside() { return last; }
function link(o, b) { o.m = b; }
function linkParts(o) { o.a.m = o.b; }
function share(a, b) { const q = {}; a.q = q; b.q = q; }
function shareRead(a) { const q = {}; a.f = () => q; return q; }
function linkRead(o, b) { o.g = () => b; }
function linkCopy(o, b) { const p = b; o.g = () => p; }
function linkArguments(o, b) { o.g = () => arguments; }
function linkThis(o) { o.g = () => this; }
function linkInner(o, b) { o.g = () => () => b; }
function throwIt(o) { throw o; }
function giveAll(o) { mystery(arguments); }
async function later(o) { o.f = () => { mystery(1); }; }
function store(o) { o.f = () => { mystery(1); }; }
function storeNested(o) { store(o); }
function storeChild(o) { o.child.f = () => { mystery(1); }; }
function storeChildNested(o) { store(o.child); }
function storeCapture(o, y) { o.f = () => { mystery(y); }; }
function storeSum(o) { const n = o.n + 1; o.f = () => { mystery(n); }; }
function storeSumNested(o) { storeSum(o); }
function storeSumTwice(o) { storeSumNested(o); }
function sumStore(o) { const n = o.n + 1; store(o); }
function sumStoreNested(o) { sumStore(o); }
function swapStore(a, b, n) { if (n) { swapStore(b, a, 0); } else { a.f = () => { mystery(1); }; } }
function into(o, x) { o.f = x; }
function passOn(o) { into(o, () => { mystery(1); }); }
function passOnNested(o) { passOn(o); }
function setLast(x) { last = x; }
function passOutside() { setLast(() => { mystery(1); }); }
function outside() { last = () => { mystery(1); }; }
function inArray() { return [() => { mystery(1); }]; }
function inObject() { return { f: () => { mystery(1); } }; }
async function inPromise() { return () => { mystery(1); }; }
function dropped() { const f = () => { mystery(1); }; }
function droppedArray() { const f = [() => { mystery(1); }]; return 1; }
"#;

/// An object that a helper hands on to a call is kept by that call, however it gets there.
#[test]
fn argument_that_a_helper_hands_on() {
    let next = log("1");
    let state = |steps: &[&str]| ordered("src/a.ts", HAND_HELPERS, steps);
    let (bag, put) = ("const bag = { row: ws };", format!("bag.f = {CHANGE};"));
    for hand in [
        "sink(id(bag));",
        "sink(pick(bag, {}, v));",
        "sink(pick({}, bag, v));",
        "sink(hold(bag));",
        "sink(holdArray(bag));",
        "keepOutside(bag); sink(readOutside());",
        "try { throwIt(bag); } catch (e) { sink(e); }",
        "giveAll(bag);",
        "sink(later(bag));",
        "const o = {}; sink(o); link(o, bag);",
        "const o = {}; link(o, bag); sink(o);",
        "const o = { a: {}, b: bag }; sink(o.a); linkParts(o);",
        "const a = {}; const o = { a: a, b: bag }; linkParts(o); sink(a);",
        "const o = {}; linkRead(o, bag); sink(o);",
        "const o = {}; linkCopy(o, bag); sink(o);",
        "const o = {}; linkArguments(o, bag); sink(o);",
        "const o = {}; linkInner(o, bag); sink(o);",
        "const o = {}; sink(o); linkRead(o, bag);",
        "const o = {}; sink(o); linkArguments(o, bag);",
        "const o = { b: bag }; linkThis(o); sink(o);",
    ] {
        let causes = if hand.contains("pick(") {
            NO_SUMMARY
        } else if hand == "sink(id(bag));" {
            DYNAMIC
        } else if hand.starts_with("try") {
            OPAQUE_AND_UNSUPPORTED
        } else {
            OPAQUE
        };
        assert_causes(state(&[bag, hand, &put, GUARD, &next, WRITE]), causes, hand);
        assert_causes(state(&[bag, hand, GUARD, &put, &next, WRITE]), causes, hand);
    }
    let deep = "const part = {}; const bag = { child: part }; sink(child(bag));";
    let into_part = format!("part.f = {CHANGE};");
    assert_causes(
        state(&[deep, &into_part, GUARD, &next, WRITE]),
        NO_SUMMARY,
        deep,
    );
    // Two arguments, or an argument and the result, reach one new object.
    for shared in [
        "const a = {}; const b = {}; sink(a); share(a, b); const q = b.q;",
        "const a = {}; const b = {}; share(a, b); sink(a); const q = b.q;",
        "const a = {}; const q = shareRead(a); sink(a);",
    ] {
        let into = format!("q.f = {CHANGE};");
        assert_causes(state(&[shared, &into, GUARD, &next, WRITE]), OPAQUE, shared);
    }
}

/// A closure that a helper stores is found by every later call that gets the object, also
/// under another name.
#[test]
fn closure_that_a_helper_only_stores() {
    let (next, row) = (log("1"), log("ws"));
    let state = |steps: &[&str]| ordered("src/a.ts", HAND_HELPERS, steps);
    let opaque = TaskState::Unknown(vec![UnknownCause::OpaqueCall]);
    let given = "mystery(ws);";
    for store in ["store", "storeNested"] {
        let (own, run) = (format!("const o = {{}}; {store}(o);"), log("o"));
        // Known loss: `o` may be the row under another name, as in `store(o.child)` below.
        assert_eq!(
            state(&[given, &own, GUARD, &next, WRITE]),
            opaque,
            "{store}"
        );
        assert_eq!(state(&[given, &own, GUARD, &run, WRITE]), opaque, "{store}");
        assert_eq!(
            state(&[given, &own, &run, GUARD, &next, WRITE]),
            opaque,
            "{store}"
        );
        let early = format!("const o = {{}}; sink(o); {store}(o);");
        assert_eq!(
            state(&[given, &early, GUARD, &next, WRITE]),
            opaque,
            "{store}"
        );
    }
    for store in [
        "const o = { child: ws }; storeChild(o);",
        "const o = { child: ws }; storeChildNested(o);",
        "const o = { child: ws }; store(o.child);",
        "const o = { child: ws }; const c = o.child; storeNested(c);",
        "store(ws);",
        "storeSum(ws);",
        "storeSumNested(ws);",
        "storeSumTwice(ws);",
        "sumStore(ws);",
        "sumStoreNested(ws);",
        "storeCapture(ws, other);",
        "passOn(ws);",
        "passOnNested(ws);",
        "later(ws);",
    ] {
        assert_causes(state(&[given, store, GUARD, &row, WRITE]), OPAQUE, store);
        assert_causes(state(&[given, GUARD, store, &row, WRITE]), OPAQUE, store);
    }
    let swapped = "const a = {}; const b = {}; swapStore(a, b, v);";
    for run in [log("a"), log("b")] {
        assert_eq!(
            state(&[given, swapped, GUARD, &run, WRITE]),
            opaque,
            "{run}"
        );
        assert_eq!(
            state(&[given, swapped, &run, GUARD, &next, WRITE]),
            opaque,
            "{run}"
        );
    }
    // What a helper returns or stores outside is not dropped.
    for made in [
        "inArray()",
        "inObject()",
        "await inPromise()",
        "inPromise()",
    ] {
        let r = format!("const r = {made};");
        assert_causes(state(&[given, &r, GUARD, &log("r"), WRITE]), OPAQUE, made);
        assert_causes(
            state(&[given, &r, &log("r"), GUARD, &next, WRITE]),
            OPAQUE,
            made,
        );
    }
    for outer in ["outside();", "passOutside();"] {
        assert_causes(state(&[given, outer, GUARD, &next, WRITE]), OPAQUE, outer);
        assert_causes(state(&[given, GUARD, outer, &next, WRITE]), OPAQUE, outer);
    }
    for drop in ["dropped();", "droppedArray();"] {
        priced_in(
            MayMutation,
            state,
            0..1,
            &[given, drop, GUARD, &next, WRITE],
        );
    }
}

/// The same in Python, where a helper can also keep an argument in a global, an outer
/// local, a default argument, a generator or a coroutine. Python lowers no field write in
/// a handler, so the handler hands over the closure itself. Each helper is alone in its
/// file: an unsupported one must not hide the others.
#[test]
fn closure_that_a_python_helper_hands_on() {
    const GUARD: &str = "admin(u, ws)";
    const NEXT: &str = r#"query("INSERT INTO log(x) VALUES ($1)", [1], 1)"#;
    const WRITE: &str = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, ws.id])"#;
    const CLOSURE: &str = "f = lambda: mystery(ws)";
    let state = |helper: &str, steps: &[&str]| {
        let body: String = steps.iter().map(|line| format!("    {line}\n")).collect();
        state_of_source(
            "src/a.py",
            &format!(
                r#"from authlib import admin
from dblib import query
from helpers import mystery
last = None
def sink(x):
    query("INSERT INTO log(x) VALUES ($1)", [1], x)
{helper}
def run(u, id, ws, other, v):
{body}"#
            ),
        )
    };
    for (helper, hand, causes) in [
        ("", "sink(f)", OPAQUE),
        ("def same(o):\n    return o", "sink(same(f))", NO_SUMMARY),
        (
            "def child(o):\n    return o.child",
            "sink(child(f))",
            NO_SUMMARY,
        ),
        (
            "def pick(a, b, c):\n    return a if c else b",
            "sink(pick(f, 1, v))",
            NO_SUMMARY,
        ),
        (
            "def keep(o):\n    global last\n    last = o",
            "keep(f)",
            UNSUPPORTED,
        ),
        (
            "def keep(o):\n    held = None\n    def put():\n        nonlocal held\n        held = o\n    put()\n    return lambda: held",
            "sink(keep(f))",
            UNSUPPORTED,
        ),
        (
            "def keep(o, seen=[]):\n    seen.append(o)",
            "keep(f)",
            OPAQUE,
        ),
        (
            "def keep(o, seen={}):\n    seen.o = o",
            "keep(f)",
            NO_SUMMARY_AND_UNSUPPORTED,
        ),
        ("def star(*args):\n    sink(args)", "star(f)", OPAQUE),
        (
            "def stars(**kwargs):\n    sink(kwargs)",
            "stars(o=f)",
            UNSUPPORTED,
        ),
        ("def lazy(o):\n    yield o", "sink(lazy(f))", OPAQUE),
        ("async def later(o):\n    sink(o)", "sink(later(f))", OPAQUE),
        (
            "def wrap(o):\n    return lambda: o",
            "sink(wrap(f))",
            OPAQUE,
        ),
        (
            "def wrap(o):\n    return lambda x=o: x",
            "sink(wrap(f))",
            UNSUPPORTED,
        ),
    ] {
        for steps in [
            [CLOSURE, hand, GUARD, NEXT, WRITE],
            [CLOSURE, GUARD, hand, NEXT, WRITE],
        ] {
            assert_causes(
                state(helper, &steps),
                causes,
                &format!("{helper} {steps:?}"),
            );
        }
        // A helper with one of these parts is unsupported as such, so their rows are Unknown for that reason.
        let unsupported = ["global last", "nonlocal held", "seen={}", "lambda x=o"];
        let control = state(helper, &[GUARD, NEXT, WRITE]);
        let expected = !unsupported.iter().any(|part| helper.contains(part));
        assert_eq!(control == PROOF, expected, "{helper} {control:?}");
    }
}

/// Unknown code is given the row by `row` and a closure that changes the row by another call,
/// in both orders. It can then run the closure in any later call. With a closure that changes
/// nothing, the only cause is that the row was given away before the check.
#[track_caller]
fn two_calls(row: &str) {
    for (closure, harmful) in [(CHANGE, true), ("() => 1", false)] {
        let make = format!("const c = {closure};");
        let first = [&make, row, "mystery(c);", GUARD, "calc(ws);", WRITE];
        let second = [
            &make,
            "mystery(c);",
            row,
            "mystery(1);",
            GUARD,
            "calc(ws);",
            WRITE,
        ];
        if harmful {
            opaque(&first);
            opaque(&second);
        } else {
            priced(MayMutation, 1..2, &first);
            priced(MayMutation, 2..3, &second);
        }
    }
}

#[test]
fn row_and_closure_given_to_unknown_code_by_two_calls() {
    for row in [
        "hand(ws);",
        "const o = {}; mystery(o); o.r = ws;",
        "const o = {}; mystery(o); put(o, ws);",
        "const q = mystery(); q.r = ws;",
        "const q = await mystery(); q.r = ws;",
    ] {
        two_calls(row);
    }
}

/// A sink or a loader may keep an argument to which the policy gives no meaning.
#[test]
fn row_given_to_a_sink_or_loader_at_a_place_without_a_meaning() {
    for extra in ["ws", "{ r: ws }", "ws.m"] {
        two_calls(&log(extra));
        two_calls(&format!("await fetch(id, {extra});"));
    }
    two_calls("fetch(id, ws);");
    two_calls(&format!("const o = {{}}; {} o.r = ws;", log("o")));
    two_calls(&format!("const o = {{ r: ws }}; {}", log("o.r")));
}

/// The places that the policy names are parameters and a key, which are not kept.
#[test]
fn places_that_the_policy_names_are_not_kept() {
    let make = format!("const c = {CHANGE};");
    for (moved, row) in [
        (2..3, r#"query("INSERT INTO log(x) VALUES ($1)", [ws.id]);"#),
        // Known loss: the closure exists before this `await`.
        (1..3, "await fetch(id);"),
    ] {
        // The closure changes the row and may have run before the check. After the write
        // it costs nothing, although `row` was given the key.
        priced(
            MayMutation,
            moved,
            &[&make, row, "mystery(c);", GUARD, "calc(ws);", WRITE],
        );
    }
}

/// A price in precision: a plain key at a place without a meaning counts as a part of the row.
#[test]
fn key_of_the_row_at_a_place_without_a_meaning_is_unknown() {
    let make = format!("const c = {CHANGE};");
    for row in [log("ws.id"), "await fetch(id, ws.id);".to_owned()] {
        opaque(&[&make, &row, "mystery(c);", GUARD, "calc(ws);", WRITE]);
    }
}

/// The same when a helper of the file gives the row to the sink or the loader.
#[test]
fn row_given_to_a_sink_or_loader_by_a_helper() {
    for row in [
        "pass(ws);",
        "passAgain(ws);",
        "passDeep(ws, 1);",
        "passBox(ws);",
        "await load(ws);",
    ] {
        two_calls(row);
    }
}

/// Each row is Unknown when `CLOSURE` changes the row and a proof when it does not.
#[track_caller]
fn only_the_change_counts(steps: &[&str]) {
    let with = |closure: &str| -> Vec<String> {
        steps
            .iter()
            .map(|s| s.replace("CLOSURE", closure))
            .collect()
    };
    let (change, inert) = (with(CHANGE), with("() => 1"));
    opaque(&change.iter().map(String::as_str).collect::<Vec<_>>());
    proves(&inert.iter().map(String::as_str).collect::<Vec<_>>());
}

/// [`only_the_change_counts`] where the steps at `moved` give the row to unknown code before the
/// check. That alone is a cause, also with a closure that changes nothing.
#[track_caller]
fn both_count(moved: Range<usize>, steps: &[&str]) {
    let with = |closure: &str| -> Vec<String> {
        steps
            .iter()
            .map(|s| s.replace("CLOSURE", closure))
            .collect()
    };
    let (change, inert) = (with(CHANGE), with("() => 1"));
    opaque(&change.iter().map(String::as_str).collect::<Vec<_>>());
    priced(
        MayMutation,
        moved,
        &inert.iter().map(String::as_str).collect::<Vec<_>>(),
    );
}

/// An accessor of the handler puts the closure into an object when it runs.
#[test]
fn closure_that_an_accessor_stores() {
    let (own, made) = ("const p = {};", "const c = CLOSURE;");
    let run = log("p");
    for steps in [
        &[
            own,
            "const o = { set f(x) { p.f = x; } };",
            "o.f = CLOSURE;",
            GUARD,
            &run,
        ][..],
        &[
            "const o = { set f(x) { ws.f = x; } };",
            "o.f = CLOSURE;",
            GUARD,
            "calc(ws);",
        ],
        &[
            made,
            own,
            "const o = { get x() { p.f = c; return 1; } };",
            "const y = o.x;",
            GUARD,
            &run,
        ],
        &[
            made,
            "const o = { get x() { ws.f = c; return 1; } };",
            "const y = o.x;",
            GUARD,
            "calc(ws);",
        ],
    ] {
        only_the_change_counts(&[steps, &[WRITE]].concat());
    }
}

/// Unknown code that has the closure may put it into every object that it can find, also
/// into one that it got on one path only, and into one that is put into its objects later.
#[test]
fn row_and_closure_reach_unknown_code_on_different_paths() {
    let boxed = format!("if (flag) {{ {} }}", log("{ r: ws }"));
    let own = "const o = {};";
    for (moved, before) in [
        (1..2, &["if (flag) { hand(ws); }"][..]),
        (1..2, &[&boxed]),
        (2..4, &[own, "mystery(o);", "if (flag) { put(o, ws); }"]),
        (
            2..3,
            &[
                "const q = mystery();",
                "q.r = ws;",
                "if (flag) { calc(1); }",
            ],
        ),
        (2..4, &[own, "if (flag) { mystery(o); }", "o.r = ws;"]),
        (
            2..4,
            &[own, "mystery(o);", "o.r = ws;", "if (flag) { calc(1); }"],
        ),
        (2..4, &[own, "mystery(o);", "o.r = ws;"]),
    ] {
        let end = ["mystery(c);", GUARD, "calc(ws);", WRITE];
        both_count(moved, &[&["const c = CLOSURE;"], before, &end].concat());
    }
}

/// Unknown code gets the closure and an object in one call, and the row is put into that
/// object only after it.
#[test]
fn row_put_into_an_object_that_unknown_code_got_with_the_closure() {
    let own = "const o = {};";
    for before in [
        &["mystery(o, c);", "o.r = ws;"][..],
        &["mystery({ o, c });", "o.r = ws;"],
        &["mystery(o, c);", "put(o, ws);"],
        &["if (flag) { mystery(o, c); }", "o.r = ws;"],
        &["mystery(o, c);", "o.r = ws;", "if (flag) { calc(1); }"],
        &["mystery(o, c);", "if (flag) { calc(1); }", "o.r = ws;"],
    ] {
        // The step that puts the row into the object moves too.
        let moved = 2..2 + before.len();
        let end = ["mystery(1);", GUARD, "calc(ws);", WRITE];
        both_count(
            moved,
            &[&["const c = CLOSURE;", own], before, &end].concat(),
        );
    }
}

/// The closure itself puts the row into an object that unknown code has.
#[test]
fn closure_that_links_the_row_into_a_known_object() {
    let run = |closure: &str| {
        [
            "const q = mystery();".to_owned(),
            format!("const c = {closure};"),
        ]
    };
    let end = ["mystery(c);", "mystery(1);", GUARD, "calc(ws);", WRITE];
    let [q, change] = run("() => { q.r = ws; ws.id = other; }");
    opaque(&[&[&*q, &*change], &end[..]].concat());
    let [q, inert] = run("() => { const k = q.r; return 1; }");
    priced(MayMutation, 2..3, &[&[&*q, &*inert], &end[..]].concat());
}
