//! A handler can hold an object of its caller under a second name, for example through
//! the result of an unknown function. A change that the analyzed file makes through that
//! name counts as a change of the caller's object, also when a helper, a later step or a
//! callback makes it. All sources are inert synthetic text analyzed in memory.

use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, SourceFile, project::route_for,
    },
    task::{ResolvedClass, TaskState},
};
use veryn_verify::cold::{self, classify_project_path};

const FILE: &str = "src/a.ts";
const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const POLICY: &str = r#"schema_version = 0
[[entrypoint]]
match = { file = "src/a.ts", export = "run" }
principal = "param:0.user"
[[guard]]
callee = { import = "authlib", name = "admin" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { import = "authlib", name = "adminLater" }
kind = "async_throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
[[loader]]
callee = { import = "dblib", name = "loadRow" }
arity = 1
returns_row = { table = "t", key_arg = 0 }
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
"#;
/// Calls that [`known`] declares as harmless: they return an object or a value and change
/// nothing. A result of theirs can still be an object of the caller.
const LOOKUPS: [&str; 4] = ["current", "get", "nth", "find"];
const IMPORTS: &str = r#"import { admin, adminLater } from "authlib";
import { query, loadRow } from "dblib";
import { mystery, get, current, nth, find, keep, keepLate, changeKept, touch, fails } from "helpers";
"#;

const CHECK: &str = "admin(request.user, request.owner.id);";
const CHECK_LATER: &str = "await adminLater(request.user, request.owner.id);";
const WRITE: &str = r#"await query("UPDATE t SET x = $1 WHERE id = $2", [1, request.owner.id]);"#;
const ME: &str = "const me = current();";
const KEY: &str = "const k = get(2);";
const OUT: &str = "const out = { id: 1 }; request.owner = out;";
const FIX: &str = "async function fix(r) { r.id = 2; }\n";
/// The write comes after the call has returned.
const FIX_LATE: &str = "async function fix(r) { await 0; r.id = 2; }\n";
const START: &str = "function start(r) { fix(r); }\n";

/// [`POLICY`] with [`LOOKUPS`] as pure calls.
fn known() -> String {
    let rule = |name| {
        format!(
            "[[non_guard]]\ncallee = {{ import = \"helpers\", name = \"{name}\" }}\npure = true\n"
        )
    };
    [POLICY.to_owned(), LOOKUPS.map(rule).concat()].concat()
}

#[track_caller]
fn state(helpers: &str, steps: &[&str]) -> TaskState {
    state_under(POLICY, helpers, steps)
}

/// The state of the only update. A second answer for it could be a proof that the other one
/// hides, so it is an error. Other queries in the source are not counted.
#[track_caller]
fn state_under(policy: &str, helpers: &str, steps: &[&str]) -> TaskState {
    let body = steps.join("\n");
    let source =
        format!("{IMPORTS}{helpers}export async function run(request, reply) {{\n{body}\n}}\n");
    let updates: Vec<_> = (1..)
        .zip(source.lines())
        .filter(|(_, text)| text.contains("UPDATE"))
        .map(|(line, _)| line)
        .collect();
    let [update] = updates[..] else {
        panic!("not one update: {source}");
    };
    let path = RepoPath::new(FILE).unwrap();
    let route = route_for(&path, classify_project_path(&path));
    let snapshot = ProjectSnapshot::new(
        Some(PolicySource::new(
            RepoPath::new("veryn.policy.toml").unwrap(),
            policy.to_owned(),
        )),
        [(
            CapturedPath::from_bytes(FILE.as_bytes()),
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
        .analysis()
        .into_iter()
        .flat_map(|report| &report.obligations)
        .filter(|obligation| obligation.at.line().get() == update)
        .map(|obligation| &obligation.task.state)
        .collect();
    match states[..] {
        [state] => state.clone(),
        _ => panic!("not one answer: {states:?}\n{source}"),
    }
}

#[track_caller]
fn proves(helpers: &str, steps: &[&str]) {
    assert_eq!(state(helpers, steps), PROOF, "{helpers}{steps:#?}");
}

/// The only cause of an answer that is not a proof because other code could run or write
/// between the check and the statement, or before a check of what the caller owns.
fn straight() -> TaskState {
    TaskState::Unknown(vec![UnknownCause::MayMutation])
}

/// Unknown or a finding, both are right for a change after the check. It is more than
/// [`straight`], which correct code gets too, so the change itself was seen. No proof either
/// if the policy declares the lookups.
#[track_caller]
fn not_proved(helpers: &str, steps: &[&str]) {
    let got = state(helpers, steps);
    assert!(
        got != PROOF && got != straight(),
        "{got:?} {helpers}{steps:#?}"
    );
    let got = state_under(&known(), helpers, steps);
    assert_ne!(got, PROOF, "declared lookups: {helpers}{steps:#?}");
}

/// Correct code that is Unknown only because of what stands before the check, or between the
/// check and the write.
#[track_caller]
fn stopped(helpers: &str, steps: &[&str]) {
    assert_eq!(state(helpers, steps), straight(), "{helpers}{steps:#?}");
}

/// Correct code that is [`stopped`] by a call of a lookup, and a proof if the policy
/// declares the lookups.
#[track_caller]
fn proves_if_known(helpers: &str, steps: &[&str]) {
    stopped(helpers, steps);
    let got = state_under(&known(), helpers, steps);
    assert_eq!(got, PROOF, "declared lookups: {helpers}{steps:#?}");
}

/// A step between the check and the write is [`stopped`], although it changes nothing that
/// was checked. After the write it costs nothing.
#[track_caller]
fn costs_only_between(helpers: &str, first: &[&str], step: &str) {
    stopped(helpers, &[first, &[CHECK, step, WRITE]].concat());
    proves(helpers, &[&[CHECK, WRITE], first, &[step]].concat());
}

/// The change between the check and the write is no proof. The same change before the check
/// is Unknown and never a finding, because the check saw a changed object. After the write
/// it is a proof.
#[track_caller]
fn only_after_is_a_proof(helpers: &str, first: &[&str], change: &str) {
    stopped(helpers, &[first, &[change, CHECK, WRITE]].concat());
    after_is_the_twin(helpers, first, change);
}

/// The change after the check is no proof, the same change after the write is one. If
/// something is called before the check, the policy has to declare it.
#[track_caller]
fn after_is_the_twin(helpers: &str, first: &[&str], change: &str) {
    not_proved(helpers, &[first, &[CHECK, change, WRITE]].concat());
    let twin = [first, &[CHECK, WRITE, change]].concat();
    if first.is_empty() {
        proves(helpers, &twin);
    } else {
        proves_if_known(helpers, &twin);
    }
}

/// [`after_is_the_twin`] for a twin that is [`stopped`] even if the policy declares the
/// lookups. It is a proof if everything comes after the write.
#[track_caller]
fn after_is_stopped_for(id: &str, helpers: &str, first: &[&str], change: &str) {
    let check: &str = &CHECK.replace("request.owner.id", id);
    let write: &str = &WRITE.replace("request.owner.id", id);
    not_proved(helpers, &[first, &[check, change, write]].concat());
    stopped(helpers, &[first, &[check, write, change]].concat());
    proves(helpers, &[&[check, write], first, &[change]].concat());
}

#[track_caller]
fn after_is_stopped(helpers: &str, first: &[&str], change: &str) {
    after_is_stopped_for("request.owner.id", helpers, first, change);
}

/// The change after the check is no proof, and not only because of what `first` does before
/// the check. The same change after the write is correct code, and it is [`stopped`]. With
/// `first` after the write as well, it is a proof.
#[track_caller]
fn first_is_priced_for(id: &str, helpers: &str, first: &[&str], change: &str) {
    first_has_the_price(straight(), id, helpers, first, change);
}

#[track_caller]
fn first_is_priced(helpers: &str, first: &[&str], change: &str) {
    first_is_priced_for("request.owner.id", helpers, first, change);
}

/// [`first_is_priced_for`] for an object that the handler made and stored before the check.
/// Nothing says which row it is, so the price is another cause.
#[track_caller]
fn first_is_unbound_for(id: &str, helpers: &str, first: &[&str], change: &str) {
    let unbound = TaskState::Unknown(vec![UnknownCause::UnboundResource]);
    first_has_the_price(unbound, id, helpers, first, change);
}

#[track_caller]
fn first_is_unbound(helpers: &str, first: &[&str], change: &str) {
    first_is_unbound_for("request.owner.id", helpers, first, change);
}

#[track_caller]
fn first_has_the_price(price: TaskState, id: &str, helpers: &str, first: &[&str], change: &str) {
    let check: &str = &CHECK.replace("request.owner.id", id);
    let write: &str = &WRITE.replace("request.owner.id", id);
    let harmful = [first, &[check, change, write]].concat();
    not_proved(helpers, &harmful);
    assert_ne!(state(helpers, &harmful), price, "{helpers}{harmful:#?}");
    let right = [first, &[check, write, change]].concat();
    assert_eq!(state(helpers, &right), price, "{helpers}{right:#?}");
    proves(helpers, &[&[check, write], first, &[change]].concat());
}

#[test]
fn plain_change_through_another_name() {
    only_after_is_a_proof("", &[ME], "me.id = 2;");
}

#[test]
fn computed_change_through_another_name() {
    // The change may be to any field of any object, so a check after it shows nothing.
    after_is_the_twin("", &[ME, KEY], "me[k] = 2;");
}

#[test]
fn async_helper_changes_its_argument() {
    only_after_is_a_proof(FIX, &[ME], "await fix(me);");
    let nested = [FIX, "async function outer(r) { await fix(r); }\n"].concat();
    only_after_is_a_proof(&nested, &[ME], "await outer(me);");
}

#[test]
fn helper_changes_an_object_it_got_itself() {
    let named = "function own() { const r = current(); r.id = 2; }\n";
    only_after_is_a_proof(named, &[], "own();");
    // The change before the check is Unknown for another reason, so the twin is after.
    let computed = "function own() { const r = current(); const k = get(2); r[k] = 2; }\n";
    after_is_the_twin(computed, &[], "own();");
}

#[test]
fn helper_changes_a_nested_field() {
    let deep = "function setDeep(r) { r.owner.id = 2; }\n";
    only_after_is_a_proof(deep, &[ME], "setDeep(me);");
}

#[test]
fn helper_makes_a_computed_change() {
    let put = "function put(r, k) { r[k] = 2; }\n";
    after_is_the_twin(put, &[ME, KEY], "put(me, k);");
}

#[test]
fn helper_starts_a_change_and_does_not_wait() {
    only_after_is_a_proof(&[FIX, START].concat(), &[ME], "start(me);");
    // Without the step in between, the arguments of the write are read before the change.
    only_after_is_a_proof(&[FIX_LATE, START].concat(), &[ME], "start(me); await 0;");
}

/// The change lands while the check is awaited, after its arguments were read. One
/// clobber at the call of `start` does not cover it.
///
/// The check is awaited, and the write reads the request again after it, so correct code is
/// [`stopped`] too. The rows with [`CHECK`] show the same changes beside a proof.
#[test]
fn late_change_falls_into_an_awaited_check() {
    let late = [FIX_LATE, START].concat();
    not_proved(&late, &[ME, "start(me);", CHECK_LATER, WRITE]);
    stopped(&late, &[ME, CHECK_LATER, WRITE, "start(me);"]);
    let reads =
        "async function look(r) { await 0; return r.id; }\nfunction start(r) { look(r); }\n";
    // Right code, whether the helper that only reads is called before or after the check.
    stopped(reads, &[ME, "start(me);", CHECK_LATER, WRITE]);
    stopped(reads, &[ME, CHECK_LATER, "start(me);", WRITE]);
    // The mark of one path has to survive the join with the other.
    let one_path = "if (reply) { start(me); }";
    not_proved(&late, &[ME, one_path, CHECK_LATER, WRITE]);
    let other_path = "if (reply) { } else { start(me); }";
    not_proved(&late, &[ME, other_path, CHECK_LATER, WRITE]);
}

#[test]
fn late_change_without_a_helper_in_between() {
    let started = "const p = fix(me);";
    not_proved(FIX_LATE, &[ME, started, CHECK, "await p;", WRITE]);
    // The check sees the object after its change.
    stopped(FIX_LATE, &[ME, started, "await p;", CHECK, WRITE]);
    not_proved(FIX_LATE, &[ME, "fix(me);", CHECK_LATER, WRITE]);
    stopped(FIX_LATE, &[ME, CHECK_LATER, WRITE, "fix(me);"]);
}

/// A closure that is only called directly still passes on what its own calls start.
#[test]
fn called_closure_starts_a_late_change() {
    let go = "const go = () => { fix(me); };";
    not_proved(FIX_LATE, &[ME, go, "go();", CHECK_LATER, WRITE]);
    stopped(FIX_LATE, &[ME, go, CHECK_LATER, WRITE, "go();"]);
}

/// A closure of the handler makes the writes of its body when it runs, also when the call
/// names it by a copy, and whichever of two closures the copy is.
#[test]
fn closure_called_by_another_name_changes_its_argument() {
    let f = "const f = (r) => { r.id = 2; };";
    after_is_the_twin("", &[ME, f], "f(me);");
    let g = "const g = (r) => { r.id = 2; }; const h = g;";
    after_is_stopped("", &[ME, g], "h(me);");
    let g = "const g = () => { me.id = 2; }; const h = g;";
    after_is_the_twin("", &[ME, g], "h();");
    after_is_the_twin("", &[ME, g, "const h2 = h;"], "h2();");
    let g = "const g = () => { current().id = 2; }; const h = g;";
    after_is_the_twin("", &[ME, g], "h();");
    let g = "const g = (r) => { r.id = 2; }; const k = (r) => { r.note = 2; }; const h = request.flag ? k : g;";
    after_is_stopped("", &[ME, g], "h(me);");
}

/// The same with a spread argument, which hides the parameter that the row is given to.
#[test]
fn closure_called_by_another_name_with_a_spread_changes_its_argument() {
    let g = "const g = (r, s) => { r.id = 2; }; const h = g;";
    for change in [
        "h(...[], me, 1);",
        "const xs = []; h(...xs, me, 1);",
        "const xs = [me]; h(...xs, 1);",
    ] {
        not_proved("", &[ME, g, CHECK, change, WRITE]);
    }
    // With a spread the call is not proved after the write either.
    stopped("", &[ME, g, CHECK, WRITE, "h(me, 1);"]);
    proves("", &[CHECK, WRITE, ME, g, "h(me, 1);"]);
    not_proved("", &[ME, g, CHECK, "h(me, 1);", WRITE]);
}

/// A copy of a closure that writes nothing costs the proof only between the check and the
/// write, also as one of two closures.
#[test]
fn closure_called_by_another_name_writes_nothing() {
    let g = "const g = (r) => { return 1; }; const h = g;";
    costs_only_between("", &[ME, g], "h(me);");
    let g = "const g = (r) => { return 1; }; const k = (r) => { return 2; }; const h = request.flag ? k : g;";
    costs_only_between("", &[ME, g], "h(me);");
}

/// In a loop, a closure given to unknown code may run at that call in every round, so its
/// change of the checked object reaches the write of the same round.
#[test]
fn closure_given_away_in_a_loop() {
    let body = |f: &str| {
        format!(
            "{f} let i = 0; while (i < 2) {{ const o = request.owner.id; {CHECK} mystery(f); {WRITE} i = i + 1; }}"
        )
    };
    // Correct code in such a loop is no proof either, so this row has no proving twin.
    not_proved("", &[&body("const f = () => { request.owner.id = 2; };")]);
}

/// A copy of the closure that leaves the function in any way may run later, so the call
/// of other code between the check and the write may make the change.
#[test]
fn copy_of_a_closure_given_away() {
    let g = "const g = () => { me.id = 2; }; const h = g;";
    for away in [
        "mystery(h);",
        "const o = { h }; mystery(o);",
        "request.cb = h; mystery();",
        "[h].forEach((x) => x());",
        "setTimeout(h);",
        "const h2 = h; mystery(h2);",
        "const k = () => h(); mystery(k);",
    ] {
        not_proved("", &[ME, g, CHECK, away, WRITE]);
    }
    // The twins: with a closure that writes nothing, the same step is no finding.
    let g = "const g = () => { }; const h = g;";
    for away in [
        "mystery(h);",
        "const o = { h }; mystery(o);",
        "[h].forEach((x) => x());",
        "setTimeout(h);",
        "const h2 = h; mystery(h2);",
    ] {
        costs_only_between("", &[ME, g], away);
    }
}

/// An alternative that is not a closure of the handler keeps the handling of unknown code.
#[test]
fn copy_of_a_closure_or_unknown_code() {
    let g = "const g = (r) => { r.id = 2; }; const h = request.flag ? g : request.cb;";
    not_proved("", &[ME, g, CHECK, "h(me);", WRITE]);
}

/// Such a closure still passes on a change that its own call starts.
#[test]
fn closure_run_only_here_starts_a_late_change() {
    let f = "const f = (r) => { fix(r); };";
    not_proved(FIX_LATE, &[ME, f, "f(me);", CHECK_LATER, WRITE]);
    stopped(FIX_LATE, &[ME, f, CHECK_LATER, WRITE, "f(me);"]);
}

/// The change was started in a block that then failed.
#[test]
fn late_change_survives_a_caught_failure() {
    let late = [FIX_LATE, START].concat();
    let caught = "try { start(me); mystery(1); } catch (e) { }";
    not_proved(&late, &[ME, caught, CHECK_LATER, WRITE]);
    stopped(&late, &[ME, CHECK_LATER, WRITE, caught]);
}

#[test]
fn closure_that_is_only_called() {
    let change = "const change = () => { me.id = 2; };";
    only_after_is_a_proof("", &[ME, change], "change();");
    after_is_the_twin("", &[ME, change], "change();");
}

#[test]
fn closure_given_to_unknown_code() {
    after_is_the_twin("", &[ME], "mystery(() => { me.id = 2; });");
    after_is_the_twin("", &[ME], "await mystery(async () => { me.id = 2; });");
    // A second name for the closure is a use that is not a direct call.
    let copied = "const change = () => { me.id = 2; }; const again = change;";
    not_proved("", &[ME, copied, CHECK, "mystery(again);", WRITE]);
}

/// The closure writes its own parameter, which no call in the file passes to it.
#[test]
fn closure_that_changes_its_parameter() {
    after_is_the_twin("", &[ME], "[me].forEach((r) => { r.id = 2; });");
}

#[test]
fn returned_closure_changes_what_it_captured() {
    let later = "function later(r) { return () => { r.id = 2; }; }\n";
    after_is_the_twin(later, &[ME], "later(me)();");
}

/// An object made here is an object of the caller once it was stored there.
#[test]
fn own_object_that_was_stored_in_the_caller() {
    stopped("", &[KEY, OUT, "out[k] = 2;", CHECK, WRITE]);
    first_is_priced("", &[KEY, OUT], "out[k] = 2;");
}

/// Unknown code changes an object that the handler stored in the request.
#[test]
fn stored_object_that_is_given_away() {
    let row = "const row = await find(1); request.owner = row;";
    first_is_priced("", &[row], "mystery(row);");
    first_is_priced("", &[row], "row.change(2);");
    first_is_unbound("", &[OUT], "mystery(out);");
    first_is_unbound("", &[OUT], "mystery({ x: out });");
    let pass = "function pass(o) { mystery(o); }\n";
    first_is_unbound(pass, &[OUT], "pass(out);");
    let one_path = "const out = { id: 1 }; if (reply) { request.owner = out; }";
    first_is_unbound("", &[one_path], "mystery(out);");
}

/// Unknown code kept the object and changes it in a later call that is given nothing.
#[test]
fn stored_object_that_was_given_away_before_the_check() {
    let given_first = "const out = { id: 1 }; keep(out); request.owner = out;";
    first_is_priced("", &[given_first], "changeKept();");
    first_is_priced("", &[OUT, "keep(out);"], "changeKept();");
    not_proved("", &[OUT, "keepLate(out);", CHECK_LATER, WRITE]);
    stopped("", &[OUT, CHECK_LATER, WRITE, "keepLate(out);"]);
    stopped("", &[CHECK_LATER, WRITE, OUT, "keepLate(out);"]);
    proves("", &[CHECK, WRITE, OUT, "keepLate(out);"]);
}

/// Storing an object also stores what it holds.
#[test]
fn stored_object_holds_the_one_that_is_given_away() {
    let check = "admin(request.user, request.box.inner.id);";
    let write = WRITE.replace("request.owner.id", "request.box.inner.id");
    let stored = "const out = { id: 1 }; const box = { inner: out }; request.box = box;";
    not_proved("", &[stored, check, "mystery(out);", &write]);
    stopped("", &[stored, check, &write, "mystery(out);"]);
    proves("", &[check, &write, stored, "mystery(out);"]);
    let given_first =
        "const out = { id: 1 }; keep(out); const box = { inner: out }; request.box = box;";
    not_proved("", &[given_first, check, "changeKept();", &write]);
    stopped("", &[given_first, check, &write, "changeKept();"]);
    proves("", &[check, &write, given_first, "changeKept();"]);
}

#[test]
fn given_object_that_was_never_stored_costs_nothing() {
    let kept = "const out = { id: 1 };";
    costs_only_between("", &[kept], "mystery(out);");
}

#[test]
fn own_object_that_was_kept_costs_nothing() {
    let kept = "const out = { id: 1 };";
    costs_only_between("", &[KEY, kept], "out[k] = 2;");
}

#[test]
fn closure_that_only_reads_costs_nothing() {
    costs_only_between("", &[ME, "const read = () => me.id;"], "read();");
}

#[test]
fn unsupported_change_stays_unknown() {
    let change = "Object.assign(me, { id: 2 });";
    let opaque = TaskState::Unknown(vec![UnknownCause::OpaqueCall]);
    assert_eq!(state("", &[ME, CHECK, change, WRITE]), opaque);
    assert_eq!(state("", &[ME, change, CHECK, WRITE]), opaque);
}

#[test]
fn object_stored_in_another_place_of_the_caller() {
    let find = "const row = await find(1);";
    let give = "mystery(row);";
    first_is_priced_for("reply.owner.id", "", &[find, "reply.owner = row;"], give);
    let part = "request.locals.owner = row;";
    first_is_priced_for("request.locals.owner.id", "", &[find, part], give);
    let list = "request.owners = [row];";
    first_is_priced_for("request.owners[0].id", "", &[find, list], give);
    let loaded = "const row = await loadRow(1); request.owner = row;";
    first_is_priced("", &[loaded], give);
    first_is_unbound("", &[OUT], "mystery(() => { out.id = 2; });");
}

/// What is put into a stored object is stored too, in whatever order.
#[test]
fn object_stored_in_a_stored_object() {
    let id = "request.box.inner.id";
    let made = "const out = { id: 1 }; const box = { inner: 0 };";
    let stored = "request.box = box; box.inner = out;";
    first_is_priced_for(id, "", &[made, stored], "mystery(out);");
    first_is_priced_for(id, "", &[KEY, made, stored], "out[k] = 2;");
    let given = "keep(box); box.inner = out; request.box = box;";
    first_is_priced_for(id, "", &[made, given], "changeKept();");
    let part = "const out = { id: 1 }; const locals = request.locals; locals.owner = out;";
    first_is_unbound_for("request.locals.owner.id", "", &[part], "mystery(out);");
}

#[test]
fn object_stored_or_given_on_one_path() {
    let made = "const out = { id: 1 };";
    let given = "if (reply) { keep(out); }";
    first_is_priced("", &[made, given, "request.owner = out;"], "changeKept();");
    let two = "let out = { id: 5 }; if (reply) { out = { id: 1 }; } request.owner = out;";
    first_is_unbound("", &[two], "mystery(out);");
    let names = "const a = { id: 1 }; const b = reply ? a : { id: 3 }; request.owner = a;";
    first_is_unbound("", &[names], "mystery(b);");
}

#[test]
fn object_stored_or_given_in_a_failed_block() {
    let made = "const out = { id: 1 };";
    let stored = "try { request.owner = out; fails(); } catch (e) { }";
    first_is_priced("", &[made, stored], "mystery(out);");
    first_is_priced("", &[KEY, made, stored], "out[k] = 2;");
    let given = "try { keep(out); fails(); } catch (e) { }";
    first_is_priced("", &[made, given, "request.owner = out;"], "changeKept();");
    let handler = "try { fails(); } catch (e) { request.owner = out; }";
    first_is_priced("", &[made, handler], "mystery(out);");
}

/// Code that gets an object also gets what is read out of it.
#[test]
fn part_is_stored_and_the_whole_is_given() {
    let row = "const row = await find(1);";
    let part = "request.owner = row.owner;";
    first_is_priced("", &[row, part], "touch(row);");
    first_is_priced("", &[row, "keep(row);", part], "changeKept();");
    let own = "const row = { owner: { id: 1 } };";
    first_is_priced("", &[own, part], "touch(row);");
}

/// Two fields of a row can be one object, and a part can lead back to the row.
#[test]
fn whole_is_stored_and_a_part_is_given() {
    let stored = "const row = await find(1); request.owner = row;";
    first_is_priced("", &[stored], "mystery(row.team);");
    first_is_priced_for("request.owner.team.id", "", &[stored], "mystery(row.lead);");
}

#[test]
fn helper_returns_the_object_it_was_given() {
    let same = "function same(o) { return o; }\n";
    let made = "const out = { id: 1 };";
    first_is_priced(same, &[made, "request.owner = same(out);"], "mystery(out);");
    first_is_unbound(same, &[OUT], "mystery(same(out));");
}

#[test]
fn helper_stores_one_argument_in_another() {
    let put = "function put(r, o) { r.owner = o; }\n";
    let made = "const out = { id: 1 };";
    first_is_priced(put, &[made, "put(request, out);"], "mystery(out);");
}

#[test]
fn constructor_changes_its_argument() {
    let class = "class Repo { constructor(r) { r.id = 2; } }\n";
    after_is_the_twin(class, &[ME], "new Repo(me);");
    let derived = [class, "class Sub extends Repo { }\n"].concat();
    after_is_the_twin(&derived, &[ME], "new Sub(me);");
    let function = "function Repo(r) { r.id = 2; }\n";
    after_is_the_twin(function, &[ME], "new Repo(me);");
}

/// `this` is the new object, so a constructor that only fills it changes nothing else.
#[test]
fn constructor_that_only_fills_its_object_costs_nothing() {
    let class = "class Repo { constructor(r) { this.id = r; } }\n";
    stopped(class, &[ME, CHECK, "new Repo(me);", WRITE]);
    proves_if_known(class, &[ME, CHECK, WRITE, "new Repo(me);"]);
    costs_only_between(class, &[ME], "new Repo(5);");
    costs_only_between(class, &["const q = { a: 1 };"], "new Repo(q);");
    costs_only_between("", &[ME], "new Map();");
}

/// Unknown code still has the object that it returned, and finds what is put into it.
#[test]
fn object_stored_in_the_result_of_an_unknown_call() {
    let made = "const out = { id: 1 };";
    let id = "request.owner.inner.id";
    first_is_priced_for(id, "", &[made, ME, "me.inner = out;"], "mystery(out);");
    first_is_priced("", &[OUT, ME, "me.inner = out;"], "changeKept();");
}

/// A helper starts a late change of an object that is stored only after the call.
#[test]
fn late_change_of_an_object_that_is_stored_afterwards() {
    let made = "const out = { id: 1 };";
    let stored = "request.owner = out;";
    not_proved(FIX_LATE, &[made, "fix(out);", stored, CHECK_LATER, WRITE]);
    stopped(FIX_LATE, &[made, stored, CHECK_LATER, WRITE, "fix(out);"]);
    stopped(FIX_LATE, &[CHECK_LATER, WRITE, made, stored, "fix(out);"]);
}

#[test]
fn another_object_given_away_costs_nothing() {
    let stored = "const row = await find(1); request.owner = row; const o = { id: 5 };";
    not_proved("", &[stored, CHECK, "mystery(o);", WRITE]);
    let own = [KEY, "const o = { id: 5 };", CHECK, "o[k] = 2;", WRITE];
    stopped("", &[&[OUT], &own[..]].concat());
    stopped("", &[&own[..], &[OUT]].concat());
    costs_only_between("", &[OUT, own[0], own[1]], own[3]);
}

/// To fill in a loaded row is ordinary code. The row is the only object that gets the value.
#[test]
fn value_stored_only_in_a_loaded_row_costs_nothing() {
    let row = "const row = await find(1);";
    for fill in [
        "row.name = get(2);",
        "row.tags = { a: 1 };",
        "const tags = { a: 1 }; row.meta.tags = tags;",
    ] {
        stopped("", &[row, fill, CHECK, "mystery(1);", WRITE]);
        stopped("", &[row, fill, CHECK, "mystery(row);", WRITE]);
        stopped("", &[row, CHECK, WRITE, fill, "mystery(row);"]);
        proves("", &[CHECK, WRITE, row, fill, "mystery(row);"]);
        let declared = "const row = await loadRow(1);";
        costs_only_between("", &[declared, fill], "mystery(1);");
        costs_only_between("", &[declared, fill], "mystery(row);");
    }
}

/// The object that got the row and the row are connected, because the row was loaded with a
/// key of that object. The row is still given to other code, not the object that got it.
#[test]
fn row_loaded_with_a_key_of_the_object_that_got_it() {
    let id = "request.owner.account.id";
    let stored = "me.account = row;";
    for load in [
        "const row = await find(me.id);",
        "const row = await find(me);",
        "const row = await find(1);",
    ] {
        first_is_priced_for(id, "", &[ME, load, stored], "mystery(row);");
        first_is_priced_for(id, "", &[ME, load, "keep(row);", stored], "changeKept();");
    }
    let load = "const row = await find(me.id); const other = await find(2);";
    first_is_priced_for(id, "", &[ME, load, stored], "mystery(reply ? me : row);");
    let check = CHECK.replace("request.owner.id", id);
    let write = WRITE.replace("request.owner.id", id);
    stopped("", &[ME, load, stored, &check, "mystery(other);", &write]);
    // Both rows come from a declared loader, and the store comes after the write.
    let load = load.replace("find(", "loadRow(");
    stopped("", &[ME, &load, &check, "mystery(other);", &write, stored]);
    proves("", &[&check, &write, ME, &load, "mystery(other);", stored]);
}

/// A part of the object that got the value may be the value, and a value that is one of two
/// objects may be the one that was stored.
#[test]
fn only_the_whole_holder_is_no_gift() {
    let id = "request.owner.inner.id";
    let first = ["const out = { id: 1 };", ME, "me.inner = out;"];
    for change in [
        "mystery(me.inner);",
        "mystery(reply ? out : me);",
        "mystery([me, out]);",
    ] {
        first_is_priced_for(id, "", &first, change);
    }
    // Nothing was ever stored under this field.
    let check = CHECK.replace("request.owner.id", id);
    let write = WRITE.replace("request.owner.id", id);
    let given = "mystery(me.name);";
    stopped("", &[&first[..], &[&check, given, &write]].concat());
    let rest = [first[0], first[2], given];
    proves_if_known("", &[&[ME, &check, &write], &rest[..]].concat());
    let back = [&first[..], &["out.parent = me;"]].concat();
    first_is_priced_for(id, "", &back, "mystery(out);");
}

#[test]
fn helper_or_closure_calls_a_constructor() {
    let class = "class Repo { constructor(r) { r.id = 2; } }\n";
    let build = [class, "function build(r) { new Repo(r); }\n"].concat();
    after_is_the_twin(&build, &[ME], "build(me);");
    let own = [class, "function build() { new Repo(current()); }\n"].concat();
    after_is_the_twin(&own, &[], "build();");
    let outer = [class, "class Outer { constructor(r) { new Repo(r); } }\n"].concat();
    after_is_the_twin(&outer, &[ME], "new Outer(me);");
}

/// The file declares a class with the name of one of the language.
#[test]
fn own_class_with_a_built_in_name_counts() {
    let class = "class Date { constructor(r) { r.id = 2; } }\n";
    after_is_the_twin(class, &[ME], "new Date(me);");
}

/// The object was stored before the wait, so it is no longer new when the helper gets it.
#[test]
fn helper_changes_a_stored_object_after_a_wait() {
    let id = "request.owner.inner.id";
    let check = CHECK_LATER.replace("request.owner.id", id);
    let write = WRITE.replace("request.owner.id", id);
    let late = "async function late(me) { const o = { id: 1 }; me.inner = o; await 0; fix(o); }\n";
    let helpers = ["function fix(r) { r.id = 2; }\n", late].concat();
    not_proved(&helpers, &[ME, "late(me);", &check, &write]);
    stopped(&helpers, &[ME, &check, &write, "late(me);"]);
}

#[test]
fn helper_stores_the_object_that_it_returns() {
    let make = "function make(q) { const a = { id: 1 }; q.owner = a; return { inner: a }; }\n";
    first_is_priced(make, &["const m = make(request);"], "mystery(m.inner);");
}

/// Reading a global name, `this` or the class of an object writes nothing.
#[test]
fn harmless_bodies_cost_nothing() {
    for (helpers, step) in [
        ("function audit(x) { console.log(x); }\n", "audit('x');"),
        (
            "function text(x) { return JSON.stringify(x); }\n",
            "text(5);",
        ),
        (
            "function kind(x) { return x instanceof Error; }\n",
            "kind(5);",
        ),
        (
            "function copy(x) { return { ...x, b: 1 }; }\n",
            "copy({ a: 1 });",
        ),
        (
            "class Job { constructor(n) { console.log(n); } }\n",
            "new Date();",
        ),
    ] {
        costs_only_between(helpers, &[], step);
    }
}

/// In a loop one name of the holder can become a name of the value that it got.
#[test]
fn holder_changes_its_name_in_a_loop() {
    let id = "request.owner.inner.id";
    let first = [
        "const out = { id: 1 };",
        ME,
        "let h = me; let i = 0;",
        "while (i < 2) { h.inner = out; h = out; i = i + 1; }",
    ];
    first_is_priced_for(id, "", &first, "mystery(h);");
}

/// One call in a loop returns two objects. Both hold the value, and one is given away.
#[test]
fn loop_makes_two_holders() {
    let id = "request.owner.inner.id";
    let first = [
        "const out = { id: 1 }; let m = null; let i = 1;",
        "do { m = nth(i); m.inner = out; i = i + 1; } while (i < 3);",
    ];
    first_is_priced_for(id, "", &first, "mystery(m);");
    // Two names for a part of a row, but each pass has its own row, or its own part.
    let id = "request.owner.box.id";
    for (made, again, part) in [
        ("", "const m = await loadRow(i);", "m.box"),
        (ME, "touch(me);", "me.box"),
    ] {
        let start = "const out = { id: 1 }; let g = null; let i = 1;";
        let pass = format!(
            "do {{ {again} const a = {part}; const h = await a; g = await a; h.box = out; i = i + 1; }} while (i < 3);"
        );
        let first = [start, made, &pass];
        if made.is_empty() {
            after_is_stopped_for(id, "", &first, "mystery(g);");
        } else {
            first_is_priced_for(id, "", &first, "mystery(g);");
        }
    }
}

/// The helper gives the stored value a second field, which the handler never writes.
#[test]
fn helper_copies_the_value_to_another_field() {
    let id = "request.owner.inner.id";
    let copy = "function copy(r) { r.other = r.inner; }\n";
    let first = ["const out = { id: 1 };", ME, "me.inner = out; copy(me);"];
    first_is_priced_for(id, copy, &first, "mystery(me.other);");
}

/// A constructor, an async helper, a closure and a helper that finds the holder itself store
/// an object, and the handler then gives it away under its own name.
#[test]
fn own_code_stores_an_object_that_is_given_away() {
    let id = "request.owner.inner.id";
    let made = "const out = { id: 1 };";
    let child = "class Child { constructor(p) { this.id = 1; p.inner = this; } }\n";
    let first = [ME, "const c = new Child(me);"];
    first_is_priced_for(id, child, &first, "mystery(c);");
    let find = "function link(a) { current().inner = a; }\n";
    first_is_priced_for(id, find, &[made, "link(out);"], "mystery(out);");
    let wait = "async function link(q, a) { q.inner = a; }\n";
    first_is_priced_for(
        id,
        wait,
        &[made, ME, "await link(me, out);"],
        "mystery(out);",
    );
    let closure = "const link = (a) => { me.inner = a; }; link(out);";
    first_is_priced_for(id, "", &[made, ME, closure], "mystery(out);");
}

/// The helper puts the object into one of the handler, which is stored afterwards.
#[test]
fn own_code_stores_an_object_in_one_that_is_stored_later() {
    let wait = "async function link(q, a) { q.inner = a; }\n";
    let first = [
        "const out = { id: 1 }; const box = { id: 5 };",
        "await link(box, out); request.box = box;",
    ];
    first_is_priced_for("request.box.inner.id", wait, &first, "mystery(out);");
}

/// A helper that sets a constant stores no object.
#[test]
fn own_code_that_stores_a_constant_costs_nothing() {
    let row = "const row = await find(1);";
    let stamp = "async function stamp(r) { r.seen = 2; }\n";
    let rest = ["await stamp(row);", CHECK, "mystery(row);", WRITE];
    stopped(stamp, &[&[row], &rest[..]].concat());
    let declared = "const row = await loadRow(1);";
    costs_only_between(stamp, &[declared, rest[0]], rest[2]);
}

/// A constant is not another object that could be the one that was stored.
#[test]
fn part_or_constant_is_no_gift() {
    let row = "const row = await find(1); row.label = get(2);";
    for given in [
        "mystery(row.name ?? \"x\");",
        "mystery(reply ? row : null);",
    ] {
        stopped("", &[row, CHECK, given, WRITE]);
        let declared = "const row = await loadRow(1);";
        costs_only_between("", &[declared], given);
        costs_only_between("", &[declared, "row.label = get(2);"], given);
    }
}

/// A helper runs the closure that it makes if it calls it, runs unknown code, or writes a
/// field, because the closure may be a setter.
#[test]
fn closure_that_a_helper_makes_and_runs() {
    let make = "function make(r) { return () => { r.id = 2; }; }\n";
    for body in [
        "const r = current(); [1].forEach(() => { r.id = 2; });",
        "const f = make(current()); [1].forEach(f);",
        "const r = current(); const f = () => { r.id = 2; }; f(); return f;",
        "const f = () => { current().id = 2; }; f(); return f;",
        "const q = { set x(v) { current().id = 2; } }; q.x = 1;",
    ] {
        let helpers = format!("{make}function h() {{ {body} }}\n");
        after_is_the_twin(&helpers, &[], "h();");
    }
    let setter = "function h(r) { const q = { set x(v) { r.id = 2; } }; q.x = 1; }\n";
    after_is_the_twin(setter, &[], "h(request.owner);");
}

/// A closure that a helper only makes has changed nothing yet, however deep it is made.
#[test]
fn closure_that_a_helper_only_makes() {
    let make = "function make(r) { return () => { r.id = 2; }; }\n";
    let nested = format!("{make}function h(r) {{ return make(r); }}\n");
    for (helpers, made) in [
        (make, "const f = make(request.owner);"),
        (nested.as_str(), "const f = h(request.owner);"),
    ] {
        stopped(helpers, &[made, CHECK, WRITE]);
        costs_only_between(helpers, &[], made);
        not_proved(helpers, &[made, CHECK, "mystery(f);", WRITE]);
        not_proved(helpers, &[CHECK, made, "mystery(f);", WRITE]);
    }
    let own =
        "function m() { return () => { current().id = 2; }; }\nfunction h() { return m(); }\n";
    after_is_stopped(own, &["const f = h();"], "mystery(f);");
}

/// The elements of a spread argument are arguments too. The helper or the constructor puts
/// one of them into another one, and the handler then gives it away under its own name.
/// The user is read before the call, because unknown code could replace `request.user`.
#[test]
fn one_element_of_a_spread_is_stored_in_another() {
    let user = "const user = request.user;";
    let made = "const out = { id: 1 };";
    let check = "admin(user, request.owner.inner.id);";
    let write = WRITE.replace("request.owner.id", "request.owner.inner.id");
    let into_first = "(q, a) { q.inner = a; }";
    let into_second = "(q, a) { a.inner = q; }";
    for (body, args) in [
        (into_first, "me, out"),
        (into_first, "...[me, out]"),
        (into_first, "me, ...[out]"),
        (into_first, "...[me], out"),
        (into_second, "out, ...[me]"),
        (into_second, "out, ...get(1)"),
    ] {
        for (helpers, call) in [
            (format!("function link{body}\n"), format!("link({args});")),
            (
                format!("class Link {{ constructor{body} }}\n"),
                format!("new Link({args});"),
            ),
        ] {
            let first = [user, made, ME, &call, check];
            let change = "mystery(out);";
            not_proved(&helpers, &[&first[..], &[change, &write]].concat());
            stopped(&helpers, &[&first[..], &[&write, change]].concat());
            let late = [user, made, ME, check, &write, &call, change];
            proves_if_known(&helpers, &late);
        }
    }
}

/// The price of the rule for a spread argument. The change comes after the write, so the
/// code is correct. A function that is called with a spread is judged like unknown code,
/// which could replace `request.user` before the check. Without a spread only the store
/// before the check is [`stopped`]. After the write each call is a proof.
#[test]
fn spread_before_the_check_is_unknown_if_the_user_is_read_later() {
    let id = "request.owner.inner.id";
    let check = CHECK.replace("request.owner.id", id);
    let write = WRITE.replace("request.owner.id", id);
    let link = "function link(q, a) { q.inner = a; }\n";
    let class = "class Link { constructor(q, a) { q.inner = a; } }\n";
    for (helpers, call, plain) in [
        (link, "link(me, out);", true),
        (class, "new Link(me, out);", true),
        (link, "link(...[me, out]);", false),
        (link, "link(me, ...[out]);", false),
        (class, "new Link(...[me, out]);", false),
        (class, "new Link(me, ...[out]);", false),
    ] {
        let made = "const out = { id: 1 };";
        let steps = [made, ME, call, &check, &write, "mystery(out);"];
        let cause = if plain {
            UnknownCause::MayMutation
        } else {
            UnknownCause::OpaqueCall
        };
        let expected = TaskState::Unknown(vec![cause]);
        assert_eq!(state(helpers, &steps), expected, "{call}");
        proves_if_known(helpers, &[made, ME, &check, &write, call, "mystery(out);"]);
    }
}
