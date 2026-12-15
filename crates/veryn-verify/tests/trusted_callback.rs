//! A trusted call (guard, loader, sink, pure non-guard or local helper) may run a
//! closure it is given. What that closure can change is changed after the call, so a
//! proof must not survive it, however the closure reaches the call. A closure that only
//! reads costs nothing. All sources are inert synthetic text analyzed in memory.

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

const HELPERS: &str = r#"let last = 0;
function change(row, other) { row.id = other; }
function pass(cb) { query("INSERT INTO log(x) VALUES ($1)", [1], cb); }
function build(ws, other) { query("INSERT INTO log(x) VALUES ($1)", [1], () => { ws.id = other; }); }
"#;

const GUARD: &str = "admin(u, ws);";
const WRITE: &str = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, ws.id]);"#;
const CHANGE: &str = "() => { ws.id = other; }";

/// A sink call that writes another table and is given `extra`.
fn log(extra: &str) -> String {
    format!(r#"query("INSERT INTO log(x) VALUES ($1)", [1], {extra});"#)
}

/// The state of the last write in a handler with this body.
fn state(file: &str, body: &str) -> TaskState {
    // On TSX and JavaScript a helper that writes a field makes every obligation of its file Unknown,
    // which would hide what the callback itself costs.
    let helpers = if file.ends_with(".ts") { HELPERS } else { "" };
    let source = format!(
        "{IMPORTS}{helpers}export async function run(u, id, ws, other, flag, v) {{\n{body}\n}}\n"
    );
    state_of_source(file, &source)
}

/// The same for a Python handler, where `steps` are the lines of its body.
fn python(steps: &[&str]) -> TaskState {
    let mut source = String::from(
        "from authlib import admin\nfrom dblib import query\ndef run(u, id, ws, other, v):\n",
    );
    for line in steps {
        source += &format!("    {line}\n");
    }
    state_of_source("src/a.py", &source)
}

fn state_of_source(file: &str, source: &str) -> TaskState {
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

#[track_caller]
fn proves(steps: &[&str]) {
    let body = steps.join("\n");
    assert_eq!(state("src/a.ts", &body), PROOF, "{body}");
}

#[track_caller]
fn opaque(steps: &[&str]) {
    unknown(steps, &[UnknownCause::OpaqueCall]);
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
    proves(&["admin(u, ws, () => ws.id);", WRITE]);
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
    assert_eq!(python(&[READ[0], READ[1], GUARD, WRITE]), PROOF);
    let given = [READ[0], READ[1], GUARD, &log("f"), WRITE];
    assert_eq!(python(&given), opaque);
}

/// A Python helper that checks is summarized, and its check does not outlive a closure
/// given to the same call.
#[test]
fn python_helper_check_does_not_outlive_its_own_callback() {
    let run = |callback: &str| {
        state_of_source(
            "src/a.py",
            &format!(
                r#"from authlib import admin
from dblib import query
def check(u, ws, cb):
    admin(u, ws)
def run(u, id, ws, other, v):
    check(u, ws, {callback})
    query("UPDATE t SET x = $1 WHERE id = $2", [v, ws.id])
"#
            ),
        )
    };
    assert_eq!(run("1"), PROOF);
    assert_eq!(run("lambda x: x.name"), PROOF);
    // The summary is not applied to such a call, which is the first cause.
    let both = TaskState::Unknown(vec![
        UnknownCause::InterproceduralNotSupported,
        UnknownCause::OpaqueCall,
    ]);
    assert_eq!(run("lambda: ws.id"), both);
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
    opaque(&[GUARD, &log(CHANGE), WRITE]);
    opaque(&[GUARD, &log("function () { ws.id = other; }"), WRITE]);
    opaque(&[GUARD, &log("async () => { ws.id = other; }"), WRITE]);
    opaque(&[GUARD, &log("() => { delete ws.id; }"), WRITE]);
    opaque(&[GUARD, &log("() => Object.assign(ws, other)"), WRITE]);
}

#[test]
fn closure_through_a_local() {
    opaque(&[&format!("const f = {CHANGE};"), GUARD, &log("f"), WRITE]);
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
    proves(&["const f = await (() => ws.id);", GUARD, &log("f"), WRITE]);
}

#[test]
fn closure_in_an_array() {
    opaque(&[GUARD, &log(&format!("[{CHANGE}]")), WRITE]);
    opaque(&[
        &format!("const a = [1, {CHANGE}];"),
        GUARD,
        &log("a"),
        WRITE,
    ]);
}

#[test]
fn closure_in_an_object() {
    opaque(&[GUARD, &log(&format!("{{ done: {CHANGE} }}")), WRITE]);
    opaque(&[GUARD, &log("{ done() { ws.id = other; } }"), WRITE]);
    opaque(&[
        GUARD,
        &log("{ get a() { ws.id = other; return 1; } }"),
        WRITE,
    ]);
    opaque(&[GUARD, &log(&format!("{{ all: [{CHANGE}] }}")), WRITE]);
}

#[test]
fn closure_written_after_the_object_was_made() {
    let store = format!("const o = {{}}; o.done = {CHANGE};");
    opaque(&[&store, GUARD, &log("o"), WRITE]);
    opaque(&[&store, GUARD, &log("o.done"), WRITE]);
}

/// The call is given the outer object, the closure was written into a part of it.
#[test]
fn closure_written_into_a_part_of_the_object() {
    for object in ["const o = {};", "const o = { a: {} }; mystery(o);"] {
        let store = |closure: &str| format!("{object} o.a.done = {closure};");
        opaque(&[&store(CHANGE), GUARD, &log("o"), WRITE]);
        proves(&[&store("() => ws.id"), GUARD, &log("o"), WRITE]);
    }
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
    opaque(&[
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
    opaque(&[&format!("admin(u, ws, {CHANGE});"), WRITE]);
    // The guard hands the row to a closure that captures nothing.
    opaque(&["admin(u, ws, r => { r.id = 1; });", WRITE]);
    // Known loss: the first guard may have stored the closure in the row it was given
    // too, and the second guard may then run it.
    opaque(&[&format!("admin(u, ws, {CHANGE});"), GUARD, WRITE]);
    proves(&["admin(u, ws, () => ws.id);", GUARD, WRITE]);
    // A check after the callback counts when that call was not given the row.
    proves(&[&log(CHANGE), GUARD, WRITE]);
}

#[test]
fn awaited_guard_does_not_outlive_its_own_callback() {
    proves(&[
        "await adminLater(u, v); await adminLater(u, id);",
        GUARD,
        WRITE,
    ]);
    opaque(&[&format!("await adminLater(u, ws, {CHANGE});"), WRITE]);
    opaque(&[
        &format!("const p = adminLater(u, ws, {CHANGE}); await p;"),
        WRITE,
    ]);
}

#[test]
fn loader_with_a_callback_gives_no_row() {
    let by_id = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, id]);"#;
    proves(&["const r = await fetch(id);", "admin(u, r);", by_id]);
    proves(&[
        "const r = await fetch(id, x => x.name);",
        "admin(u, r);",
        by_id,
    ]);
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
        // The closure reaches no object of the caller.
        proves(&[GUARD, &log(callback), WRITE]);
    }
    let inert = r#"other.on("data", d => d.name);"#;
    proves(&[inert, GUARD, WRITE]);
    proves(&["other.cb = d => d.name;", GUARD, WRITE]);
}

#[test]
fn callback_that_changes_an_unrelated_object() {
    let call = log("() => { z.a = 2; }");
    proves(&["const z = { a: 1 };", GUARD, &call, WRITE]);
    // Once a caller object was given away, unknown code may hold the row.
    opaque(&["const z = { a: 1 }; mystery(other);", GUARD, &call, WRITE]);
}

/// Assumption: a declared sink has done its own write before it runs a closure.
#[test]
fn the_sinks_own_write_is_decided_before_its_callback() {
    let own = |cb: &str| WRITE.replace("]);", &format!("], {cb});"));
    proves(&[GUARD, &own("() => { other.json(1); }")]);
    proves(&[GUARD, &own(CHANGE)]);
    opaque(&[GUARD, &own(CHANGE), WRITE]);
}
