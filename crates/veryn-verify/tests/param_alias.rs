//! A proof about one parameter must not survive a change made through
//! another. The caller may pass objects that reach each other, as a web
//! framework does when a reply holds its request. Every case runs on the
//! production route of its language; all sources are inert synthetic text.
//!
//! No proof is left where anything that can run code stands between the check and the read, and
//! the wait for an awaited check already does. Each row shows which rule answered: a change has
//! a cause of its own, and `between` alone says that no change was found. The forms that still
//! prove have the statement before a check that is not awaited.

use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    report::project::ProjectReport,
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, SourceFile, project::route_for,
    },
    task::{ResolvedClass, TaskState},
};
use veryn_verify::cold::{self, classify_project_path};

const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const SCRIPTS: [(&str, &str); 3] = [
    ("src/h.ts", "typescript"),
    ("src/h.js", "javascript"),
    ("src/h.tsx", "tsx"),
];
fn unsupported() -> TaskState {
    TaskState::Unknown(vec![UnknownCause::UnsupportedConstruct])
}
/// No change was found, but something stands between the check and the read.
fn between() -> TaskState {
    TaskState::Unknown(vec![UnknownCause::MayMutation])
}
const FRESH: &str = "request.user.id";

/// The native guard, and its neutral twin where the language takes the
/// shared route.
fn rules(file: &str, lang: &str) -> String {
    let mut text = format!(
        r#"schema_version = 0
[[entrypoint]]
match = {{ file = "{file}", export = "handler" }}
principal = "param:0.user"
[[implies]]
from = "RowAdmin(p,r)"
to = "Allowed(p,'read',r)"
[[sink]]
callee = {{ import = "dblib", name = "db", method = "query" }}
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.doc]
key = "user_id"
action_for = {{ SELECT = "read" }}
"#
    );
    text += r#"[[loader]]
callee = { import = "dblib", name = "loadDoc" }
arity = 1
returns_row = { table = "doc", key_arg = 0 }
"#;
    let mut callees = vec!["import = \"authlib\"".to_owned()];
    if lang != "typescript" {
        callees.push(format!("lang = \"{lang}\", module = \"authlib\""));
    }
    for callee in callees {
        text += &format!(
            r#"[[guard]]
callee = {{ {callee}, name = "requireRow" }}
kind = "async_throws"
establishes = {{ pred = "RowAdmin", args = ["arg:0", "arg:1"] }}
"#
        );
    }
    text
}

fn project(file: &str, lang: &str, source: &str) -> ProjectReport {
    project_with(file, source, rules(file, lang))
}

fn project_with(file: &str, source: &str, policy: String) -> ProjectReport {
    let path = RepoPath::new(file).unwrap();
    let route = route_for(&path, classify_project_path(&path));
    let entry = SourceFile::new(route.grammar().unwrap().clone(), source.as_bytes());
    let snapshot = ProjectSnapshot::new(
        Some(PolicySource::new(
            RepoPath::new("veryn.policy.toml").unwrap(),
            policy,
        )),
        [(
            CapturedPath::from_bytes(file.as_bytes()),
            ProjectEntry::Captured(entry),
        )]
        .into(),
        Default::default(),
    )
    .unwrap();
    cold::analyze_project(&snapshot).unwrap()
}

fn state(file: &str, lang: &str, source: &str) -> TaskState {
    only_state(file, &project(file, lang, source), source)
}

fn only_state(file: &str, report: &ProjectReport, source: &str) -> TaskState {
    let mut states: Vec<_> = report
        .shared()
        .values()
        .inspect(|shared| assert_eq!(shared.failure, None, "{source}"))
        .filter_map(|shared| shared.report.as_ref())
        .chain(report.analysis())
        .flat_map(|report| &report.obligations)
        .map(|finding| finding.task.state.clone())
        .collect();
    assert_eq!(states.len(), 1, "{file}: {source}");
    states.pop().unwrap()
}

/// Runs `body` between the guard and a read keyed by `key`, in TypeScript,
/// JavaScript and TSX. `unchanged` says that no change is found.
fn scripts(body: &str, key: &str, unchanged: bool) {
    let source = script_source(body, key);
    for (file, lang) in SCRIPTS {
        judge(
            &state(file, lang, &source),
            unchanged,
            &format!("{file}: {body}"),
        );
    }
}

/// Neither is a proof. Only a change has another cause than `between`.
fn judge(state: &TaskState, unchanged: bool, what: &str) {
    assert_ne!(*state, PROOF, "{what}");
    assert_eq!(*state == between(), unchanged, "{what}: {state:?}");
}

/// The source with `body` before a guard that is not awaited, and the policy for it.
fn state_before(file: &str, lang: &str, body: &str) -> TaskState {
    let awaited = "const u = await requireRow(request.user, request.user.id);";
    let source = script_source("", FRESH);
    assert!(source.contains(awaited));
    let direct = format!("{body}\n  requireRow(request.user, request.user.id);");
    direct_state(file, lang, &source.replace(awaited, &direct))
}

fn direct_state(file: &str, lang: &str, source: &str) -> TaskState {
    let policy = rules(file, lang).replace("\"async_throws\"", "\"throws\"");
    assert!(!policy.contains("async_throws"));
    only_state(file, &project_with(file, source, policy), source)
}

/// `body` before the guard costs nothing, in TypeScript, JavaScript and TSX.
fn scripts_prove_before(body: &str) {
    for (file, lang) in SCRIPTS {
        assert_eq!(state_before(file, lang, body), PROOF, "{file}: {body}");
    }
}

/// The same for Python.
fn python_proves_before(body: &str) {
    let source = format!(
        r#"from authlib import requireRow
from dblib import db
async def handler(request, reply, other):
    {body}
    requireRow(request.user, request.user.id)
    return await db.query("SELECT id FROM doc WHERE user_id = $1", [{FRESH}])
"#
    );
    assert_eq!(direct_state("src/h.py", "python", &source), PROOF, "{body}");
}

fn script_source(body: &str, key: &str) -> String {
    format!(
        r#"import {{ requireRow }} from "authlib";
import {{ db, loadDoc }} from "dblib";
import {{ make, swap, tick }} from "helpers";
export async function handler(request, reply, other) {{
  const u = await requireRow(request.user, request.user.id);
  {body}
  return await db.query("SELECT id FROM doc WHERE user_id = $1", [{key}]);
}}
"#
    )
}

/// The same as `scripts` for Python; `body` is one or more indented lines.
fn python(body: &str, key: &str, unchanged: bool) {
    let source = format!(
        r#"from authlib import requireRow
from dblib import db
from helpers import make, swap, tick
async def handler(request, reply, other):
    await requireRow(request.user, request.user.id)
    {body}
    return await db.query("SELECT id FROM doc WHERE user_id = $1", [{key}])
"#
    );
    let state = state("src/h.py", "python", &source);
    judge(&state, unchanged, body);
}

#[test]
fn param_alias_unchanged_proves() {
    // The wait for the check already stands between.
    scripts("", FRESH, true);
    python("pass", FRESH, true);
    scripts_prove_before("");
    python_proves_before("pass");
}

#[test]
fn param_alias_write_through_other_parameter_no_proof() {
    // `other` may be `request.user`.
    scripts("other.id = reply;", FRESH, false);
    python("other.id = reply", FRESH, false);
}

#[test]
fn param_alias_write_of_parent_field_no_proof() {
    // `other` may be `request`.
    scripts("other.user = reply;", FRESH, false);
    python("other.user = reply", FRESH, false);
}

#[test]
fn param_alias_write_through_saved_projection_no_proof() {
    scripts("const held = other.a; held.id = reply;", FRESH, false);
    python("held = other.a\n    held.id = reply", FRESH, false);
}

#[test]
fn param_alias_write_saved_key_no_proof() {
    // The saved key keeps its value, but the written object may be the user
    // the guard checked, and a changed principal object drops the guard fact.
    let body = "const id = request.user.id; other.id = reply;";
    scripts(body, "id", false);
    // The shared route does not model field writes at all.
    for (file, lang) in &SCRIPTS[1..] {
        let source = script_source(body, "id");
        assert_eq!(state(file, lang, &source), unsupported(), "{file}");
    }
    python("id = request.user.id\n    other.id = reply", "id", false);
}

#[test]
fn param_alias_call_given_other_parameter_no_proof() {
    // `reply.request` may be `request`.
    scripts("await swap(reply);", FRESH, false);
    scripts("swap(reply);", FRESH, false);
    scripts("swap(reply.log);", FRESH, false);
    python("await swap(reply)", FRESH, false);
    python("swap(reply)", FRESH, false);
}

#[test]
fn param_alias_call_saved_key_no_proof() {
    // As for a write: the call may have changed the user the guard checked.
    scripts(
        "const id = request.user.id; await swap(reply);",
        "id",
        false,
    );
    python("id = request.user.id\n    await swap(reply)", "id", false);
}

#[test]
fn param_alias_guard_result_no_proof() {
    // A guard may return the object it checked.
    for body in [
        "await swap(u);",
        "u.refresh();",
        "u.id = other;",
        "u.user = other;",
    ] {
        scripts(body, FRESH, false);
    }
}

#[test]
fn param_alias_awaited_parameter_no_proof() {
    // Awaiting a value that is not a promise returns the same object.
    scripts("const a = await reply; await swap(a);", FRESH, false);
    scripts("const a = await reply; a.user = other;", FRESH, false);
    python("a = await reply\n    await swap(a)", FRESH, false);
}

#[test]
fn param_alias_arguments_object_no_proof() {
    scripts("await swap(arguments);", FRESH, false);
    scripts("const a = arguments; await swap(a[0]);", FRESH, false);
}

#[test]
fn param_alias_receiver_no_proof() {
    // `this.request` may be `request`.
    scripts("await this.refresh();", FRESH, false);
    scripts("await swap(this);", FRESH, false);
}

#[test]
fn param_alias_loaded_row_proves() {
    // A loader returns a row, not an object the caller supplied.
    let body = "const row = await loadDoc(other); await swap(row);";
    let source = script_source(body, FRESH);
    assert_eq!(state("src/h.ts", "typescript", &source), between());
    // Another object in the same place is a change.
    let other = script_source("const row = other; await swap(row);", FRESH);
    let opaque = TaskState::Unknown(vec![UnknownCause::OpaqueCall]);
    assert_eq!(state("src/h.ts", "typescript", &other), opaque);
}

#[test]
fn param_alias_closure_over_parameter_no_proof() {
    // The closure may run during the suspension.
    scripts(
        "const f = () => { reply.request.user = other; }; await tick();",
        FRESH,
        false,
    );
}

#[test]
fn param_alias_stored_parameter_no_proof() {
    scripts("const o = {}; o.r = reply; await tick();", FRESH, false);
}

#[test]
fn param_alias_direct_changes_no_proof() {
    for body in [
        "await swap(request);",
        "await request.refresh();",
        "request.user = other;",
        "request.user.id = other;",
    ] {
        scripts(body, FRESH, false);
    }
    python("await swap(request)", FRESH, false);
    python("request.user = other", FRESH, false);
}

#[test]
fn param_alias_loop_over_other_parameter_proves() {
    // The loop's own steps are assumed to change only the collection.
    scripts("for (const _c of reply) { tick(); }", FRESH, true);
    python("for _c in reply:\n        tick()", FRESH, true);
    // A loop without a call may stand before the check.
    scripts_prove_before("for (const _c of reply) { }");
    python_proves_before("for _c in reply:\n        pass");
}

#[test]
fn param_alias_loop_element_given_away_no_proof() {
    // An element may be `request`.
    scripts("for (const c of reply) { swap(c); }", FRESH, false);
    python("for c in reply:\n        swap(c)", FRESH, false);
}

#[test]
fn param_alias_explicit_iteration_call_no_proof() {
    // Only the loop's own steps are exempt, not a call on the collection.
    scripts("reply.forEach(() => {});", FRESH, false);
    scripts("reply.next();", FRESH, false);
    python("reply.__next__()", FRESH, false);
}

#[test]
fn param_alias_caught_value_no_proof() {
    // The thrown value may hold the user, on implicit and mixed paths.
    let guard = "await requireRow(request.user, other);";
    for throw in ["", "if (other) { throw new Error(\"x\"); }"] {
        let body = format!("try {{ {guard} {throw} }} catch (e) {{ await swap(e); }}");
        scripts(&body, FRESH, false);
    }
    let guard = "try:\n        await requireRow(request.user, other)\n";
    for throw in [
        "",
        "        if other:\n            raise ValueError(\"x\")\n",
    ] {
        let body = format!("{guard}{throw}    except Exception as e:\n        await swap(e)");
        python(&body, FRESH, false);
    }
}

#[test]
fn param_alias_opaque_result_boundary() {
    // A made object may be written like any other heap object.
    scripts("const c = make(); c.user = other;", FRESH, false);
    // What `make` returns may be an object of the caller, so giving it to unknown code
    // counts as a change of the handler's parameters. The call that stands between is the
    // cause that is named.
    let source = script_source("const c = make(); await swap(c);", FRESH);
    for (file, lang) in SCRIPTS {
        assert_eq!(state(file, lang, &source), between(), "{file}");
    }
    python("c = make()\n    await swap(c)", FRESH, true);
    // Named assumption: code that was given nothing of the handler does not change its
    // parameters. So these two calls alone change nothing. They still stand between.
    scripts("const c = make(); await swap(1);", FRESH, true);
    python("c = make()\n    await swap(1)", FRESH, true);
}

/// Guards the row `other`, then runs `turn` and a read keyed by a field of that row
/// on each turn of a loop over `reply`. `p` is started before the guard.
/// `unchanged` is that of `judge`.
fn looped(turn: &str, line: &str, unchanged: bool) {
    let source = format!(
        r#"import {{ requireRow }} from "authlib";
import {{ db }} from "dblib";
import {{ swap, tick }} from "helpers";
export async function handler(request, reply, other) {{
  const p = tick();
  await requireRow(request.user, other);
  for (const _c of reply) {{
    {turn}
    db.query("SELECT id FROM doc WHERE user_id = $1", [other.user_id]);
  }}
}}
"#
    );
    for (file, lang) in SCRIPTS {
        let state = state(file, lang, &source);
        judge(&state, unchanged, &format!("{file}: {turn}"));
    }
    let source = format!(
        r#"from authlib import requireRow
from dblib import db
from helpers import swap, tick
async def handler(request, reply, other):
    p = tick()
    await requireRow(request.user, other)
    for _c in reply:
        {line}
        db.query("SELECT id FROM doc WHERE user_id = $1", [other.user_id])
"#
    );
    let state = state("src/h.py", "python", &source);
    judge(&state, unchanged, line);
}

#[test]
fn param_alias_key_given_to_the_read_on_each_turn_proves() {
    // The argument array gives away the key, so the caller objects count as given
    // away on the next turn. The loop's own step still changes none of them.
    looped("", "pass", true);
}

#[test]
fn param_alias_call_on_each_turn_no_proof() {
    looped("swap(reply);", "swap(reply)", false);
    // `tick` may run code that reaches the key given away on the last turn.
    looped("await tick();", "await tick()", false);
    // Here only the suspension lets other code run, not a call.
    looped("await p;", "await p", false);
}

#[test]
fn param_alias_async_loop_no_proof() {
    // An async loop suspends between turns, so it is never an exempt step.
    scripts("for await (const _c of reply) { tick(); }", FRESH, false);
    python("async for _c in reply:\n        tick()", FRESH, false);
}

#[test]
fn param_alias_module_constant_receiver_no_proof() {
    // A captured read does not separate a module constant from a parameter of an
    // enclosing function, which can reach the handler's objects.
    let source = script_source("log.info(\"x\");", FRESH)
        .replace("export async", "const log = make();\nexport async");
    let opaque = TaskState::Unknown(vec![UnknownCause::OpaqueCall]);
    for ((file, lang), expected) in SCRIPTS
        .into_iter()
        .zip([opaque, unsupported(), unsupported()])
    {
        assert_eq!(state(file, lang, &source), expected, "{file}");
    }
    let source = r#"from authlib import requireRow
from dblib import db
from helpers import make
log = make()
async def handler(request, reply, other):
    await requireRow(request.user, request.user.id)
    log.info("x")
    return await db.query("SELECT id FROM doc WHERE user_id = $1", [request.user.id])
"#;
    assert_eq!(state("src/h.py", "python", source), unsupported());
}

/// The state on the TypeScript route. The shared route stops at these constructs.
fn typescript(body: &str, key: &str) -> TaskState {
    let (file, lang) = SCRIPTS[0];
    state(file, lang, &script_source(body, key))
}

#[test]
fn param_alias_computed_read_proves() {
    // Reading a computed property is assumed to change only what escaped by itself.
    for body in ["const c = reply[other];", "const c = reply?.[other];"] {
        assert_eq!(typescript(body, FRESH), between(), "{body}");
        let (file, lang) = SCRIPTS[0];
        assert_eq!(state_before(file, lang, body), PROOF, "{body}");
    }
    // The object that is read gets away itself.
    assert_eq!(
        typescript("const c = request[other];", FRESH),
        unsupported()
    );
}

#[test]
fn param_alias_computed_read_result_no_proof() {
    // What was read may be `request` or `request.user`.
    let opaque = TaskState::Unknown(vec![UnknownCause::OpaqueCall]);
    assert_eq!(
        typescript("const c = reply[other]; swap(c);", FRESH),
        opaque
    );
    for write in ["c.user = other;", "c.id = other;"] {
        let body = format!("const c = reply[other]; {write}");
        judge(&typescript(&body, FRESH), false, &body);
    }
}

#[test]
fn param_alias_other_computed_access_no_proof() {
    for body in ["reply[other] = u;", "reply[other]();", "reply[other](u);"] {
        judge(&typescript(body, FRESH), false, body);
    }
}

#[test]
fn param_alias_computed_call_no_proof() {
    // The lookup has the rule of a computed read. The call alone takes the proof away,
    // also without arguments, because the callee may hold any caller object.
    for body in [
        "swap[other]();",
        "swap[other]({});",
        "const f = swap[other]; f();",
        "swap?.[other]();",
    ] {
        judge(&typescript(body, FRESH), false, body);
    }
    // The lookup without the call is no change.
    assert_eq!(typescript("const f = swap[other];", FRESH), between());
}

#[test]
fn param_alias_operator_conversion() {
    // `+` and a template run the conversion of an operand that may be a caller object.
    for body in ["const n = other + 1;", "const n = `x${other}`;"] {
        assert_eq!(typescript(body, FRESH), unsupported(), "{body}");
    }
    // A local number has no such conversion.
    for body in [
        "const k = 1; const n = k + 1;",
        "const k = 1; const n = `x${k}`;",
    ] {
        assert_eq!(typescript(body, FRESH), between(), "{body}");
        let (file, lang) = SCRIPTS[0];
        assert_eq!(state_before(file, lang, body), PROOF, "{body}");
    }
}

#[test]
fn param_alias_counting_loop_proves() {
    // A counter is a primitive, so stepping it gives no caller object away.
    for body in [
        "for (let i = 0; i < 3; i++) { }",
        "let i = 0; while (i < 3) { i = i + 1; }",
    ] {
        assert_eq!(typescript(body, FRESH), between(), "{body}");
        let (file, lang) = SCRIPTS[0];
        assert_eq!(state_before(file, lang, body), PROOF, "{body}");
    }
    // The same loop before the awaited guard.
    let (file, lang) = SCRIPTS[0];
    let guard = "const u = await requireRow(request.user, request.user.id);";
    let plain = script_source("", FRESH);
    let before = plain.replace(
        guard,
        &format!("for (let i = 0; i < 3; i++) {{ }}\n  {guard}"),
    );
    let inside = plain.replace("return await", "for (let i = 0; i < 3; i++) await");
    assert_ne!(before, plain);
    assert_eq!(state(file, lang, &before), between(), "{before}");
    // A query inside the loop was Unknown before the caller object rule too, so
    // the counter is not what stops this proof.
    assert_ne!(inside, plain);
    assert_eq!(state(file, lang, &inside), unsupported(), "{inside}");
}

#[test]
fn param_alias_counting_loop_with_call_no_proof() {
    for body in [
        "for (let i = 0; i < 3; i++) { swap(request.user); }",
        "let i = 0; while (i < 3) { i = i + 1; swap(request.user); }",
        // Counting with a copy does not make the object itself a primitive.
        "let x = request.user; x = x + 1; swap(request.user);",
    ] {
        judge(&typescript(body, FRESH), false, body);
    }
    let (file, lang) = SCRIPTS[0];
    let guard = "const u = await requireRow(request.user, request.user.id);";
    let source = script_source("swap(request.user);", FRESH).replace(
        guard,
        &format!("let x = request.user; x = x + 1;\n  {guard}"),
    );
    assert!(source.contains("x = x + 1"));
    judge(&state(file, lang, &source), false, &source);
}

#[test]
fn param_alias_switch_case_comparison() {
    // Comparing is no change of an object, so a constant test has no cause of its own.
    for test in ["1", "'a'", "reply"] {
        let body = format!("switch (other) {{ case {test}: break; }}");
        assert_eq!(typescript(&body, FRESH), between(), "{body}");
    }
    // A call in the test has the full rule, in the first and in a later case.
    for body in [
        "switch (other) { case swap(request.user): break; }",
        "switch (other) { case 1: break; case swap(request.user): break; }",
    ] {
        judge(&typescript(body, FRESH), false, body);
    }
}

#[test]
fn param_alias_row_changed_before_the_guard_no_proof() {
    // The guard must check the row that was stored, not one the handler rewrote.
    let source = |line: &str| {
        format!(
            r#"import {{ requireRow }} from "authlib";
import {{ db, loadDoc }} from "dblib";
export async function handler(request, rowId) {{
  const row = await loadDoc(rowId);
  {line}
  await requireRow(request.user, row);
  return await db.query("SELECT id FROM doc WHERE user_id = $1", [rowId]);
}}
"#
        )
    };
    let (file, lang) = SCRIPTS[0];
    let changed = source("row.ownerId = request.user.id;");
    judge(&state(file, lang, &source("")), true, "unchanged");
    judge(&state(file, lang, &changed), false, &changed);
}

#[test]
fn param_alias_spread_no_proof() {
    // The copy holds what the spread object holds, so `reply.request` gets away.
    for body in [
        "swap({ ...reply });",
        "swap(...reply);",
        "swap([...reply]);",
    ] {
        scripts(body, FRESH, false);
    }
}

/// The opaque calls that the shared report locates: function, line and column.
fn located_opaque(source: &str) -> Vec<(String, u32, u32)> {
    let (file, lang) = SCRIPTS[1];
    let report = project(file, lang, source);
    report
        .shared()
        .values()
        .filter_map(|shared| shared.report.as_ref())
        .flat_map(|report| &report.unknowns)
        .filter(|unknown| unknown.cause == UnknownCause::OpaqueCall)
        .map(|unknown| {
            let at = unknown.at.as_ref().expect("a located record");
            assert_eq!(unknown.path.as_str(), file);
            assert_eq!(at.path().as_str(), file);
            let function = unknown.function.as_ref().expect("an owning function");
            let name = function.qualified_symbol().to_owned();
            (name, at.line().get(), at.column().get())
        })
        .collect()
}

#[test]
fn param_alias_contributing_call_is_located() {
    // Each contributing call has its own record, so one can't stand in for another.
    // The first `tick()` reaches nothing and gets none. The second runs after the
    // handler's objects were given away, so it may change them too.
    let source = script_source("tick(); swap(reply); tick(); swap(other);", FRESH);
    assert_eq!(
        state(SCRIPTS[1].0, SCRIPTS[1].1, &source),
        TaskState::Unknown(vec![UnknownCause::OpaqueCall])
    );
    assert_eq!(
        located_opaque(&source),
        [11, 24, 32].map(|column| ("handler".to_owned(), 6, column))
    );
}

#[test]
fn param_alias_noncontributing_call_is_not_located() {
    // The second call is given what an unknown call returned. Neither call reaches an object
    // of the caller, so the answer locates none of them.
    for (call, expected) in [("swap(1);", between()), ("swap(c);", between())] {
        let source = script_source(&format!("tick(); const c = make(); {call}"), FRESH);
        assert_eq!(
            state(SCRIPTS[1].0, SCRIPTS[1].1, &source),
            expected,
            "{call}"
        );
        assert_eq!(located_opaque(&source), [], "{call}");
    }
}
