//! An object that is put into a local object, `box = { o: out }`, is the same object under
//! two names. Once other code was given `out`, it can change what `box.o` is, so a check of
//! `box.o` must not be trusted at a later write. All sources are inert synthetic text.
//!
//! Two rules take proofs away here that have nothing to do with a gift. Whatever may run code
//! between the check and the write, and a field that is read again for the write, costs the proof
//! (`MayMutation`). So does an object that does not come straight from a declared loader
//! (`UnboundResource`). Each program is therefore asked in two forms, see [`program`] and
//! [`taken`], and every answer is pinned with its cause. A gift is seen by a cause of its own,
//! [`given`], that the same program without the gift does not have.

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
/// Code that may run between the check and the write, or a field that is read again.
const BETWEEN: UnknownCause = UnknownCause::MayMutation;
/// The checked object does not come straight from a declared loader.
const NOT_LOADED: UnknownCause = UnknownCause::UnboundResource;
const FINDING: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);

const POLICY: &str = r#"schema_version = 0
[[entrypoint]]
match = { file = "FILE", export = "pay" }
principal = "param:0"
[[guard]]
callee = { import = "acl", name = "may" }
kind = "throws"
establishes = { pred = "May", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { import = "acl", name = "waitMay" }
kind = "async_throws"
establishes = { pred = "May", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { import = "acl", name = "equalTo" }
kind = "returns_checked"
establishes = { pred = "Equal", args = ["arg:0", "ret"] }
[[non_guard]]
callee = { import = "acl", name = "calc" }
pure = true
[[implies]]
from = "May(p,r)"
to = "Allowed(p,'edit',r)"
[[loader]]
callee = { import = "store", name = "find" }
returns_row = { table = "inv", key_arg = 0 }
[[sink]]
callee = { import = "store", name = "run" }
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.inv]
key = "id"
action_for = { UPDATE = "edit" }
"#;

const HELPERS: &str = "function mk(r) { return { o: r }; }
function same(r) { return r; }
function read(r) { return 1; }
function total(r) { return r.a + r.b; }
function idOf(r) { return r.id; }
function inner(r) { return r.inner; }
function hand(r) { track(r); }
async function fail(r) { throw r; }
function raise(r) { throw r; }
function raise2(r) { raise(r); }
function passGuard(u, r) { return equalTo(u, r); }
function passMay(u, r) { return may(u, r); }
function passPure(r) { return calc(r); }
function fill(b, o) { b.p = o; }
function fillThrow(b, o) { b.p = o; throw 1; }
async function fillLater(b, o) { await 0; b.p = o; }
";

/// The state of the update in a handler with these lines. It has to have exactly one.
#[track_caller]
fn state(file: &str, lines: &str) -> TaskState {
    let source = handler(file, lines);
    let states = states_of_the_update(file, &source);
    only(&states).unwrap_or_else(|| panic!("not one answer: {states:?}\n{source}"))
}

/// The one answer. With several, any of them could be a proof that the others hide.
fn only(states: &[TaskState]) -> Option<TaskState> {
    match states {
        [state] => Some(state.clone()),
        _ => None,
    }
}

fn handler(file: &str, lines: &str) -> String {
    let python = file.ends_with(".py");
    if python {
        let body: String = lines.lines().map(|line| format!("    {line}\n")).collect();
        format!(
            "from acl import may\nfrom store import run, find\nfrom helpers import track\n\ndef same(r):\n    return r\n\nasync def pay(user, k, v, row):\n{body}"
        )
    } else {
        // One of the other helpers costs every proof in JavaScript.
        let helpers = if file.ends_with(".ts") {
            HELPERS
        } else {
            "function same(r) { return r; }\n"
        };
        format!(
            "import {{ may, waitMay, equalTo, calc }} from \"acl\";\nimport {{ run, find }} from \"store\";\nimport {{ track, current }} from \"helpers\";\n{helpers}export async function pay(user, k, v, row) {{\n{lines}\n}}\n"
        )
    }
}

/// Every answer for the only update of this source, one for each context that reaches it.
/// Other queries in the source are not counted.
#[track_caller]
fn states_of_the_update(file: &str, source: &str) -> Vec<TaskState> {
    let updates: Vec<_> = (1..)
        .zip(source.lines())
        .filter(|(_, text)| text.contains("UPDATE"))
        .map(|(line, _)| line)
        .collect();
    let [update] = updates[..] else {
        panic!("not one update: {source}");
    };
    let mut policy = POLICY.replace("FILE", file);
    let lang = match file.rsplit_once('.') {
        Some((_, "tsx")) => Some("tsx"),
        Some((_, "js")) => Some("javascript"),
        Some((_, "py")) => Some("python"),
        _ => None,
    };
    if let Some(lang) = lang {
        policy.push_str(&format!(
            "[[guard]]\ncallee = {{ lang = \"{lang}\", module = \"acl\", name = \"may\" }}\nkind = \"throws\"\nestablishes = {{ pred = \"May\", args = [\"arg:0\", \"arg:1\"] }}\n"
        ));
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
    report
        .shared()
        .values()
        .inspect(|shared| assert_eq!(shared.failure, None, "{source}"))
        .filter_map(|shared| shared.report.as_ref())
        .chain(report.analysis())
        .flat_map(|report| &report.obligations)
        .filter(|obligation| obligation.at.line().get() == update)
        .map(|obligation| obligation.task.state.clone())
        .collect()
}

/// The helper is asked for its caller, which checked the row, and by itself. The last answer
/// alone would hide the proof.
#[test]
fn a_proof_beside_another_answer_is_not_overlooked() {
    let source = "from acl import may
from store import run, find

async def save(r):
    await run(\"UPDATE inv SET total = %s WHERE id = %s\", [1, r.id])

async def pay(user, k, v, row):
    may(user, row)
    await save(row)
";
    // A write in a helper is no proof, so the two answers differ in their cause only.
    let states = states_of_the_update("src/a.py", source);
    let itself = no_proof(UnknownCause::InterproceduralNotSupported);
    assert_eq!(states, [no_proof(BETWEEN), itself.clone()]);
    assert_eq!(only(&states), None);
    assert_eq!(only(&[PROOF, itself]), None);
    assert_eq!(only(&[PROOF]), Some(PROOF));
    assert_eq!(only(&[]), None);
}

const LOADED: &str = "const out = await find(1);\n";
const TWO: &str = "const out = await find(1);\nconst other = await find(2);\n";
const BOX: &str = "const box = { o: out };\n";

/// Setup, check of `read`, the lines between, and the write with the key of `read`.
fn program(setup: &str, read: &str, between: &str) -> String {
    format!(
        "{setup}may(user, {read});\n{between}\nawait run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, {read}.id]);"
    )
}

/// [`program`] that takes the object out of its holder once, before the check.
fn taken(setup: &str, read: &str, between: &str) -> String {
    program(&format!("{setup}const held = {read};\n"), "held", between)
}

fn no_proof(cause: UnknownCause) -> TaskState {
    TaskState::Unknown(vec![cause])
}

/// Unknown for more than the two rules that need no gift.
fn given(got: &TaskState) -> bool {
    let own = [BETWEEN, NOT_LOADED, UnknownCause::ContextUnsupported];
    matches!(got, TaskState::Unknown(causes) if causes.iter().any(|cause| !own.contains(cause)))
}

/// Both forms are Unknown because of a gift.
#[track_caller]
fn unknown(setup: &str, read: &str, between: &str) {
    for lines in [program(setup, read, between), taken(setup, read, between)] {
        let got = state("src/a.ts", &lines);
        assert!(given(&got), "{lines}\n{got:?}");
    }
}

/// The exact answer of [`taken`]. That of [`program`] is the same for a variable. A field is
/// read again for the write there, which is never a proof.
#[track_caller]
fn answer(setup: &str, read: &str, between: &str, want: TaskState) {
    let lines = taken(setup, read, between);
    assert_eq!(state("src/a.ts", &lines), want, "{lines}");
    let again = if read.contains(['.', '[']) {
        no_proof(BETWEEN)
    } else {
        want
    };
    let lines = program(setup, read, between);
    assert_eq!(state("src/a.ts", &lines), again, "{lines}");
}

/// Nothing stands between the check and the write.
#[track_caller]
fn proof(setup: &str, read: &str) {
    answer(setup, read, "", PROOF);
}

/// The lines between change nothing that was checked, but they may run code.
#[track_caller]
fn harmless(setup: &str, read: &str, between: &str) {
    answer(setup, read, between, no_proof(BETWEEN));
}

/// The gift costs the proof that the program has without it.
#[track_caller]
fn harm(setup: &str, read: &str, gift: &str) {
    proof(setup, read);
    unknown(setup, read, gift);
}

/// [`harm`] for a program that is no proof without the gift either. Only the cause shows it.
#[track_caller]
fn harm_beside(cause: UnknownCause, setup: &str, read: &str, gift: &str) {
    answer(setup, read, "", no_proof(cause));
    unknown(setup, read, gift);
}

/// The price of the rule that a check answers for the object as it is when the check runs:
/// other code may have changed the object before, so the program is no proof.
#[track_caller]
fn priced(setup: &str, read: &str, between: &str) {
    answer(setup, read, between, no_proof(BETWEEN));
}

/// [`harm`] for a program that does `before` between the setup and the check, where it may
/// change the object that is checked. Without the gift that is [`priced`]. The gift has a
/// cause of its own, so its row does not rest on the price. After the write all of it is
/// harmless.
#[track_caller]
fn harm_behind(setup: &str, before: &str, read: &str, gift: &str) {
    harm_behind_from(BETWEEN, PROOF, setup, before, read, gift);
}

/// [`harm_behind`] with the answers of [`taken`]: the cause of the price, and what it is if all
/// of it comes after the write.
#[track_caller]
fn harm_behind_from(
    price: UnknownCause,
    after: TaskState,
    setup: &str,
    before: &str,
    read: &str,
    gift: &str,
) {
    let first = format!("{setup}{before}");
    answer(&first, read, "", no_proof(price));
    let cause = match gift {
        "await 0;" => UnknownCause::DynamicCall,
        _ => UnknownCause::OpaqueCall,
    };
    for lines in [program(&first, read, gift), taken(&first, read, gift)] {
        assert_eq!(state("src/a.ts", &lines), no_proof(cause), "{lines}");
    }
    late(setup, read, "", &format!("{before}{gift}"), after);
}

/// [`answer`] with more lines after the write. They change nothing.
#[track_caller]
fn late(setup: &str, read: &str, between: &str, after: &str, want: TaskState) {
    let lines = format!("{}\n{after}", taken(setup, read, between));
    assert_eq!(state("src/a.ts", &lines), want, "{lines}");
    let again = if read.contains(['.', '[']) {
        no_proof(BETWEEN)
    } else {
        want
    };
    let lines = format!("{}\n{after}", program(setup, read, between));
    assert_eq!(state("src/a.ts", &lines), again, "{lines}");
}

#[test]
fn stored_object_given_after_the_check() {
    for (holder, read) in [
        ("const box = { o: out };\n", "box.o"),
        ("const box = {};\nbox.o = out;\n", "box.o"),
        ("const box = [out];\n", "box[0]"),
        ("const box = { a: { o: out } };\n", "box.a.o"),
        ("const box = { o: out };\nconst r = box.o;\n", "r"),
        ("const box = { o: out };\nconst { o } = box;\n", "o"),
        ("const box = { o: out };\nconst c = box;\n", "c.o"),
    ] {
        for made in [LOADED, "const out = { id: 1 };\n", "const out = row;\n"] {
            for gift in ["track(out);", "await track(out);"] {
                // An element of a list and a field two levels down are not traced to it.
                if made == LOADED && !["box[0]", "box.a.o"].contains(&read) {
                    harm(&format!("{made}{holder}"), read, gift);
                } else {
                    harm_beside(NOT_LOADED, &format!("{made}{holder}"), read, gift);
                }
            }
        }
    }
}

#[test]
fn stored_object_given_through_something_that_has_it() {
    let setup = format!("{LOADED}{BOX}");
    for gift in [
        "track({ z: out });",
        "track([out]);",
        "track(() => out);",
        "track(box.o);",
        "track(box);",
    ] {
        harm(&setup, "box.o", gift);
    }
    harm(
        &format!("{setup}const b2 = {{ p: out }};\n"),
        "box.o",
        "track(b2);",
    );
    harm(
        &format!("{setup}const b2 = {{ p: out }};\n"),
        "b2.p",
        "track(box.o);",
    );
    harm(
        &format!("{LOADED}const box = {{ o: out, p: out }};\n"),
        "box.o",
        "track(box.p);",
    );
    harm_beside(
        NOT_LOADED,
        &format!("{LOADED}const inn = {{ o: out }};\nconst box = {{ a: inn }};\n"),
        "box.a.o",
        "track(inn);",
    );
}

/// `box.o` is `out`, and `out` leads to `deep`.
#[test]
fn object_behind_the_given_read() {
    let setup = "const deep = await find(1);\nconst out = { x: deep };\nconst box = { o: out };\nconst b2 = { q: deep };\n";
    harm(setup, "b2.q", "track(box.o);");
}

#[test]
fn gift_in_a_branch_a_loop_a_block_or_a_helper() {
    let setup = format!("{LOADED}{BOX}");
    for gift in [
        "if (k) { track(out); }",
        "for (const x of v) { track(out); }",
        "try { track(out); } catch (e) { }",
        "hand(out);",
        "if (k) { track(1); }\ntrack(out);",
    ] {
        harm(&setup, "box.o", gift);
    }
}

/// Other code keeps what it got, and may change it at any later call.
#[test]
fn stored_object_given_before_the_check() {
    let setup = format!("{LOADED}{BOX}");
    for given in [
        "track(out);\n",
        "if (k) { track(out); }\n",
        "track(out);\nif (k) { calc(1); }\n",
        "if (k) { calc(1); } else { track(out); }\n",
    ] {
        harm_behind(&setup, given, "box.o", "track(1);");
        harm_behind(&setup, given, "box.o", "await 0;");
        // The same program that gives nothing away.
        let nothing = given.replace("track(out)", "track(2)");
        let twin = format!("{setup}{nothing}");
        harmless(&twin, "box.o", "track(1);");
        harmless(&twin, "box.o", "await 0;");
        // In a holder the price hides the gift. Without one the pair still shows it.
        proof(&format!("{LOADED}{nothing}"), "out");
        answer(&format!("{LOADED}{given}"), "out", "", no_proof(NOT_LOADED));
    }
    // Given before it is stored. After the write there is no box yet, so `out` is read.
    let first = format!("{LOADED}track(out);\n{BOX}");
    priced(&first, "box.o", "");
    unknown(&first, "box.o", "track(1);");
    unknown(&first, "box.o", "await 0;");
    late(LOADED, "out", "", &format!("track(out);\n{BOX}"), PROOF);
}

/// Only the failure of the block reaches the check.
#[test]
fn stored_object_given_in_a_block_that_failed() {
    let given = "try { track(out); return; } catch (e) { }\n";
    harm_behind(&format!("{LOADED}{BOX}"), given, "box.o", "track(1);");
}

#[test]
fn part_of_the_stored_object() {
    let setup = format!("{LOADED}{BOX}");
    harm_beside(NOT_LOADED, &setup, "box.o.inner", "track(out);");
    harm_beside(NOT_LOADED, &setup, "box.o.inner", "track(out.inner);");
    harm_beside(
        NOT_LOADED,
        &format!("{LOADED}const box = {{ o: out.inner }};\n"),
        "box.o",
        "track(out);",
    );
    let saved = format!("{setup}const part = box.o.inner;\n");
    harm_beside(NOT_LOADED, &saved, "part", "track(out);");
    // A part does not lead to the object that it is a part of.
    harmless(&setup, "box.o", "track(out.inner);");
    // The part is proved if it was loaded itself.
    let own = "const part = await find(out.inner);\nconst box = { o: part };\n";
    harm(&format!("{LOADED}{own}"), "box.o", "track(part);");
}

#[test]
fn holder_filled_on_one_path() {
    let setup = format!("{TWO}const box = {{ o: other }};\nif (k) {{ box.o = out; }}\n");
    harm_beside(NOT_LOADED, &setup, "box.o", "track(out);");
    harm_beside(NOT_LOADED, &setup, "box.o", "track(other);");
    let setup = format!("{TWO}const box = {{ o: k ? out : other }};\n");
    harm_beside(NOT_LOADED, &setup, "box.o", "track(out);");
    // The same choice without a holder.
    harm(
        &format!("{TWO}const one = k ? out : other;\n"),
        "one",
        "track(out);",
    );
}

/// The last write decides only if it is certain which object it wrote to.
#[test]
fn field_written_again() {
    let again = format!("{TWO}{BOX}box.o = other;\n");
    harmless(&again, "box.o", "track(out);");
    harm(&again, "box.o", "track(other);");
    let alias = format!("{TWO}{BOX}const c = box;\nc.o = other;\n");
    harm(&alias, "box.o", "track(other);");
    let looped = format!("{TWO}{BOX}for (const x of v) {{ box.o = other; }}\n");
    harm_beside(NOT_LOADED, &looped, "box.o", "track(out);");
    harm_beside(NOT_LOADED, &looped, "box.o", "track(other);");
    let branch = format!(
        "{TWO}const box = {{}};\nconst b2 = {{ o: other }};\nconst b = k ? box : b2;\nb.o = out;\n"
    );
    harm_beside(NOT_LOADED, &branch, "b2.o", "track(other);");
}

/// In the first round of the loop the write is known to go to `b2`. Later it may go to
/// `box` too, and what it put into `b2` is no longer all that it can put there.
#[test]
fn write_in_a_loop_whose_object_and_value_change() {
    let program = |gift: &str| {
        let round = program("b.o = c;\n", "b2.o", gift);
        format!(
            "{TWO}const box = {{}};\nconst b2 = {{}};\nlet b = b2;\nlet c = out;\nfor (let i = 0; i < 3; i++) {{\n{round}\nb = k ? box : b2;\nc = other;\n}}"
        )
    };
    assert_eq!(state("src/a.ts", &program("")), no_proof(BETWEEN));
    let got = state("src/a.ts", &program("track(other);"));
    assert!(given(&got), "{got:?}");
}

/// A loop is no reason of its own: a row that is loaded, checked and written in it is proved.
#[test]
fn round_of_a_loop_that_is_proved() {
    for head in [
        "for (let i = 0; i < 3; i++) {",
        "while (track(1)) {",
        "for (const x of v) {",
    ] {
        let round = |gift: &str| format!("{head}\n{}\n}}", program(LOADED, "out", gift));
        assert_eq!(state("src/a.ts", &round("")), PROOF, "{head}");
        let got = state("src/a.ts", &round("track(out);"));
        assert!(given(&got), "{head}\n{got:?}");
    }
}

/// From the second round on the write goes to `box`, and `b2.o` keeps what stood there.
#[test]
fn write_in_a_loop_that_leaves_the_object_alone_later() {
    let program = |gift: &str| {
        let round = program("b2.o = other;\nb.o = out;\n", "b2.o", gift);
        format!(
            "{TWO}const box = {{}};\nconst b2 = {{}};\nlet b = b2;\nfor (let i = 0; i < 3; i++) {{\n{round}\nb = box;\n}}"
        )
    };
    assert_eq!(state("src/a.ts", &program("")), no_proof(BETWEEN));
    let got = state("src/a.ts", &program("track(other);"));
    assert!(given(&got), "{got:?}");
}

/// Whoever has a promise can catch what it is rejected with.
#[test]
fn stored_object_given_with_a_rejected_promise() {
    let setup = format!("{LOADED}{BOX}const p = fail(out);\n");
    harm_beside(BETWEEN, &setup, "box.o", "track(p);");
    harm_beside(BETWEEN, &setup, "box.o", "track({ p });");
}

#[test]
fn caught_object_given() {
    let setup = format!("{TWO}{BOX}");
    harm(
        &setup,
        "box.o",
        "try { throw out; } catch (e) { track(e); }",
    );
    harmless(
        &setup,
        "box.o",
        "try { throw other; } catch (e) { track(e); }",
    );
}

/// A getter or a prototype returns an object that no write of the field names.
#[test]
fn read_that_no_write_names() {
    let getter = "const box = { get o() { return out; } };\n";
    harm_beside(
        NOT_LOADED,
        &format!("{LOADED}{getter}"),
        "box.o",
        "track(out);",
    );
    let proto = "const inn = { o: out };\nconst box = { __proto__: inn };\n";
    harm_beside(
        NOT_LOADED,
        &format!("{LOADED}{proto}"),
        "box.o",
        "track(out);",
    );
    let given = "const inn = { o: out };\nconst g = { __proto__: inn };\n";
    harm(&format!("{LOADED}{BOX}{given}"), "box.o", "track(g.o);");
}

#[test]
fn result_of_a_helper_given() {
    let setup = format!("{LOADED}{BOX}");
    for gift in ["track(same(out));", "track(mk(out));", "track(mk(out).o);"] {
        harm(&setup, "box.o", gift);
    }
}

/// Main gives no proof here without a holder either. The summary of such a helper does not
/// name what its result may be, so these rows watch that it stays Unknown.
#[test]
fn result_of_a_modeled_call_or_a_caught_value_given() {
    let setup = format!("{LOADED}{BOX}");
    for gift in [
        "track(passGuard(user, out));",
        "track(passMay(user, out));",
        "track(passPure(out));",
        "track(equalTo(user, out));",
        "track(calc(out));",
        "try { raise(out); } catch (e) { track(e); }",
        "try { raise2(out); } catch (e) { track(e); }",
        "try { raise(out); } catch (e) { track({ e }); }",
    ] {
        harm(&setup, "box.o", gift);
    }
    let caught = "let s = 1;\ntry { raise(out); } catch (e) { s = e; }\n";
    harm_beside(BETWEEN, &format!("{setup}{caught}"), "box.o", "track(s);");
    harm_behind(
        &setup,
        &format!("{caught}track(s);\n"),
        "box.o",
        "track(1);",
    );
}

/// A closure of this function that is called here hands out what it captured.
#[test]
fn closure_called_here_gives_the_object() {
    let setup = format!("{LOADED}{BOX}const f = () => {{ track(out); }};\n");
    harm(&setup, "box.o", "f();");
}

/// Unknown code may still have the object that it returned.
#[test]
fn stored_result_of_unknown_code() {
    let setup = format!("const out = current();\n{BOX}");
    harm_beside(BETWEEN, &setup, "box.o", "track(1);");
    let later = format!("{setup}if (k) {{ calc(1); }}\n");
    harm_beside(BETWEEN, &later, "box.o", "track(1);");
}

/// Giving one object of the caller gives them all.
#[test]
fn stored_parameter() {
    harm_beside(
        NOT_LOADED,
        &format!("const out = row;\n{BOX}"),
        "box.o",
        "track(user);",
    );
}

#[test]
fn proofs_that_have_to_stay() {
    let setup = format!("{TWO}{BOX}");
    for between in [
        "track(1);",
        "track(other);",
        "await 0;",
        "read(out);",
        "const f = () => out.id;\ntrack(1);",
        "const g = { p: out };\ntrack(1);",
    ] {
        harmless(&setup, "box.o", between);
    }
    proof(&setup, "box.o");
    let neighbour = format!("{TWO}const box = {{ o: out, p: other }};\n");
    proof(&neighbour, "box.o");
    harmless(&neighbour, "box.o", "track(other);");
    // Given before the check, and nothing runs between the check and the write.
    priced(&format!("{setup}track(out);\n"), "box.o", "");
    late(&setup, "box.o", "", "track(out);", PROOF);
}

/// A write under a computed name changes `o`. Its key came from unknown code, but nothing
/// connects either with the object of the caller that is checked.
#[test]
fn computed_write_to_another_object() {
    let setup = "const key = current();\nconst o = { id: 5 };\n";
    harmless(setup, "row.owner", "o[key] = 2;");
    let lines = by_id(setup, "row.part", "o[key] = 2;");
    assert_eq!(state("src/a.ts", &lines), no_proof(BETWEEN), "{lines}");
}

/// An object in one of the caller, or in a loaded one, is assumed to be out of reach for a
/// call that got neither.
#[test]
fn stored_in_an_object_of_the_caller_or_a_loaded_one() {
    let setup = format!("{TWO}{BOX}");
    for (store, holder) in [
        ("v.x = out;\n", "v"),
        ("v.x = [out];\n", "v"),
        ("other.x = out;\n", "other"),
    ] {
        let setup = format!("{setup}{store}");
        harmless(&setup, "box.o", "track(1);");
        harm_beside(NOT_LOADED, &setup, "box.o", &format!("track({holder});"));
    }
}

/// Unknown code may still have the object that it returned, wherever this function stores
/// it. The same program with the declared loader is a proof.
#[test]
fn result_of_unknown_code_stored_in_the_caller() {
    for store in ["row.owner = out;\n", "if (k) { row.owner = out; }\n"] {
        let own = "const o = { id: 5 };\n";
        for gift in ["track(1);", "track(o);", "track(out);"] {
            let made = format!("const out = current();\n{own}");
            let after = no_proof(BETWEEN);
            harm_behind_from(BETWEEN, after, &made, store, "row.owner", gift);
        }
        // The undeclared parts differ only in who else may hold the object.
        for call in ["track(1);", "track(o);"] {
            priced(&format!("{LOADED}{store}{own}"), "row.owner", call);
            let made = format!("{LOADED}{own}");
            late(&made, "row.owner", call, store, no_proof(BETWEEN));
        }
    }
    let beside = "const out = current();\n";
    let store = "row.other = out;\n";
    priced(&format!("{beside}{store}"), "row.owner", "track(1);");
    late(beside, "row.owner", "track(1);", store, no_proof(BETWEEN));
}

/// A method gets the object it is called on.
#[test]
fn method_of_the_stored_object() {
    for made in [LOADED, "const out = { id: 1 };\n"] {
        let setup = format!("{made}{BOX}");
        for gift in ["out.touch();", "await out.touch();"] {
            if made == LOADED {
                harm(&setup, "box.o", gift);
            } else {
                harm_beside(NOT_LOADED, &setup, "box.o", gift);
            }
        }
    }
}

/// An own object in another own object.
#[test]
fn stored_in_an_own_object_that_is_read_from_another_one() {
    let setup = format!("{TWO}const box = {{ a: {{}} }};\nbox.a.o = out;\n");
    harmless(&setup, "box.a.o", "track(1);");
    harm_beside(NOT_LOADED, &setup, "box.a.o", "track(out);");
    let made = format!("{TWO}{BOX}const g = {{ a: {{}} }};\n");
    harm_behind(&made, "track(g);\ng.a.o = out;\n", "box.o", "track(1);");
}

/// These calls change nothing. The wait for a declared check is a check itself, so directly
/// before the write it is a proof again if the loaded row itself is written.
#[track_caller]
fn described(setup: &str, read: &str, call: &str) {
    let again = call == format!("await waitMay(user, {read});");
    let want = match (setup, read) {
        (LOADED, "out") if again => PROOF,
        _ if again => no_proof(NOT_LOADED),
        _ => no_proof(BETWEEN),
    };
    answer(setup, read, call, want);
}

/// The policy says what these calls do with an argument, not with what is in a new object.
/// The same call with the object itself is a proof, with a holder and without one.
#[test]
fn new_object_with_it_given_to_a_described_call() {
    let setup = format!("{LOADED}{BOX}");
    for gift in [
        r#"await run("SELECT 1", [out]);"#,
        r#"await run("SELECT 1", [{ z: out }]);"#,
        r#"const l = [out];\nawait run("SELECT 1", l);"#,
        r#"await run("SELECT 1", [1], [out]);"#,
        "await find([out]);",
        "await waitMay(user, { z: out });",
        "may(user, v, [out]);\ntrack(1);",
        "calc([out]);\ntrack(1);",
        "calc(() => out);\ntrack(1);",
    ] {
        harm(&setup, "box.o", &gift.replace("\\n", "\n"));
    }
    for made in [LOADED, "const out = { id: 1 };\n"] {
        for (read, holder) in [("out", ""), ("box.o", BOX)] {
            for call in [
                r#"await run("SELECT 1", out);"#,
                "await find(out);",
                "await waitMay(user, out);",
            ] {
                for call in [call.to_owned(), call.replace("out", read)] {
                    described(&format!("{made}{holder}"), read, &call);
                }
            }
        }
    }
}

/// These calls change nothing here, but the object without a holder is Unknown after them,
/// so it is with one too.
#[test]
fn helper_that_got_the_object_costs_as_much_as_without_a_holder() {
    for (read, holder) in [("out", ""), ("box.o", BOX)] {
        for call in [
            "track(total(out));",
            "track(idOf(out));",
            "track(inner(out));",
            "same(out);\ntrack(1);",
            "mk(out);\ntrack(1);",
        ] {
            unknown(&format!("{LOADED}{holder}"), read, call);
        }
    }
}

/// A saved id is the id that was checked, but no longer that of the object.
#[test]
fn saved_id_checked_and_the_id_read_again() {
    let lines = |made: &str, read: &str, gift: &str| {
        format!(
            "{made}{BOX}const part = {read};\nconst i = part.id;\nmay(user, i);\n{gift}\nawait run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, part.id]);"
        )
    };
    for (made, read, gift) in [
        (LOADED, "box.o", "track(out);"),
        (LOADED, "box.o.inner", "track(out);"),
        ("const out = row;\n", "box.o", "track(user);"),
        ("const out = row.sub;\n", "box.o", "track(user);"),
    ] {
        // Only an object that was loaded itself is proved.
        let want = match (made, read) {
            (LOADED, "box.o") => PROOF,
            _ => no_proof(NOT_LOADED),
        };
        assert_eq!(state("src/a.ts", &lines(made, read, "")), want, "{read}");
        let got = state("src/a.ts", &lines(made, read, gift));
        assert!(given(&got), "{read} {gift} {got:?}");
    }
}

/// What a loop or a computed read takes out of one object of the caller says nothing about
/// what is in another one.
#[test]
fn element_of_another_object() {
    let setup = "const key = current();\n";
    harmless(setup, "row.owner", "const c = v[key];");
    harmless(setup, "row.owner", "for (const c of v) { }");
    let own = format!("{LOADED}{BOX}");
    harm(&own, "box.o", "const c = out[k];");
    harm(&own, "box.o", "for (const c of out) { }");
}

/// A computed read of one object of the caller puts nothing into it, so its key, which may
/// be a part of another object of the caller, is not found through it.
#[test]
fn key_of_a_computed_read() {
    for read in [
        "const c = v[k];",
        "v[k];",
        "v?.[k];",
        "for (const c of v) { }",
    ] {
        harmless("", "row.part", read);
        unknown("", "row.part", &format!("{read}\ntrack(row);"));
        // Before the check it costs nothing.
        let lines = by_id(&format!("{read}\n"), "row.part", "");
        assert_eq!(state("src/a.ts", &lines), PROOF, "{lines}");
    }
}

/// The same object is the key of a read on one path, and is really put there on the other.
#[test]
fn key_of_a_computed_read_that_is_also_stored() {
    let setup = format!("{LOADED}{BOX}const b1 = {{}};\n");
    let left = "if (k) { b1[out]; return; }\n";
    for (store, price) in [
        ("b1[v] = out;\n", BETWEEN),
        ("b1.p = out;\n", UnknownCause::ContextUnsupported),
    ] {
        let before = format!("{left}{store}");
        harm_behind_from(price, PROOF, &setup, &before, "box.o", "track(b1);");
    }
    // The store alone is no change of the object that is checked.
    harm(&format!("{setup}b1.p = out;\n"), "box.o", "track(b1);");
    harm(&setup, "box.o", "b1.p = out;\ntrack(b1);");
}

/// Unknown code returned `r`, and this function puts the object into it.
#[test]
fn put_into_a_result_of_unknown_code() {
    // What stands before the check costs the proof in two of them, wherever `out` is stored.
    for (made, after) in [
        ("current()", no_proof(BETWEEN)),
        ("await find(2)", no_proof(NOT_LOADED)),
        ("v", PROOF),
    ] {
        let setup = format!("{LOADED}{BOX}const r = {made};\n");
        harm_behind_from(
            BETWEEN,
            after,
            &setup,
            "r[k] = out;\n",
            "box.o",
            "track(r);",
        );
    }
}

/// The id is checked, and a sink got it in a new list. It is Unknown without a holder too.
#[test]
fn checked_id_given_in_a_new_list() {
    for (read, holder) in [("out", ""), ("box.o", BOX)] {
        let lines = |call: &str| {
            format!(
                "{LOADED}{holder}may(user, {read}.id);\n{call}\nawait run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, {read}.id]);"
            )
        };
        let want = if read == "out" {
            PROOF
        } else {
            no_proof(BETWEEN)
        };
        assert_eq!(state("src/a.ts", &lines("")), want, "{read}");
        let got = state("src/a.ts", &lines(r#"await run("SELECT 1", [2, out.id]);"#));
        assert!(given(&got), "{read} {got:?}");
    }
}

/// What a getter or a prototype returns is not listed, so it counts as found as soon as
/// anything was given, here the operands of the comparison. The object itself is proved.
#[test]
fn unlisted_read_beside_a_counting_loop() {
    let counting = "for (let i = 0; i < 2; i++) { calc(1); }";
    proof(LOADED, "out");
    harmless(LOADED, "out", counting);
    for holder in [
        "const box = { get o() { return out; } };\n",
        "const inn = { o: out };\nconst box = { __proto__: inn };\n",
    ] {
        harm_beside(NOT_LOADED, &format!("{LOADED}{holder}"), "box.o", counting);
    }
}

/// What a call gets only after the write cannot be found at a loop or a read before it.
#[test]
fn store_after_the_write() {
    let write = program("", "row.part", "const c = v[k];");
    let looped = program("let c = 1;\n", "row.part", "for (const x of v) { c = x; }");
    for later in [
        "track(c);",
        "track(v);",
        "const m = track(c);\ntrack(m);",
        "return track({ c });",
    ] {
        for before in [&write, &looped] {
            let lines = format!("{before}\n{later}");
            assert_eq!(state("src/a.ts", &lines), no_proof(BETWEEN), "{lines}");
        }
        // The same read before the check.
        for before in [
            "const c = v[k];\n",
            "let c = 1;\nfor (const x of v) { c = x; }\n",
        ] {
            let lines = format!("{}\n{later}", by_id(before, "row.part", ""));
            assert_eq!(state("src/a.ts", &lines), PROOF, "{lines}");
        }
    }
    let left = "const c = v[k];\nif (k) { track(c); return; }";
    harmless("", "row.part", left);
    let lines = by_id(&format!("{left}\n"), "row.part", "");
    assert_eq!(state("src/a.ts", &lines), PROOF, "{lines}");
    // The object that was given gets the checked one only later.
    let setup = format!("{LOADED}{BOX}const b1 = {{}};\n");
    let after = "b1.p = out;";
    late(&setup, "box.o", "track(b1);", after, no_proof(BETWEEN));
    late(&setup, "box.o", "", "b1.p = out;\ntrack(b1);", PROOF);
}

/// In a loop the later store runs before the next round.
#[test]
fn store_after_the_write_in_a_loop() {
    let lines = |gift: &str| {
        let round = program("", "box.o", gift);
        format!(
            "{LOADED}{BOX}const b1 = {{}};\nfor (let i = 0; i < 3; i++) {{\n{round}\nb1.p = out;\n}}"
        )
    };
    assert_eq!(state("src/a.ts", &lines("")), no_proof(BETWEEN));
    let got = state("src/a.ts", &lines("track(b1);"));
    assert!(given(&got), "{got:?}");
}

/// A store counts from the instruction that makes it, on every path that leads on from there.
#[test]
fn store_on_one_path_or_in_a_block_that_failed() {
    for (store, without) in [
        ("if (k) { b1.p = out; }\n", None),
        ("if (k) { b1[v] = out; }\n", None),
        (
            "try { b1.p = out; track(1); return; } catch (e) { }\n",
            Some(BETWEEN),
        ),
        ("try { b1.p = out; throw 1; } catch (e) { }\n", None),
        (
            "try { track(1); } catch (e) { b1.p = out; }\n",
            Some(BETWEEN),
        ),
        (
            "for (const x of v) { b1.p = out; break; }\n",
            Some(NOT_LOADED),
        ),
        ("while (track(1)) { b1.p = out; }\n", Some(BETWEEN)),
        ("const b2 = b1;\nb2.p = out;\n", None),
        ("const b3 = { ...b1, p: out };\nb1.q = b3;\n", None),
        ("const l = [];\nl.push(out);\nb1.q = l;\n", None),
    ] {
        let setup = format!("{LOADED}{BOX}const b1 = {{}};\n");
        // A computed store, a spread and a method may change any object.
        if ["b1[v]", "...b1", "l.push"]
            .iter()
            .any(|of| store.contains(of))
        {
            harm_behind(&setup, store, "box.o", "track(b1);");
        } else if let Some(cause) = without {
            // Code may run before the check here, whoever has `out`.
            harm_beside(cause, &format!("{setup}{store}"), "box.o", "track(b1);");
        } else {
            harm(&format!("{setup}{store}"), "box.o", "track(b1);");
        }
    }
}

/// Two instructions store the same value in the same object, and only one of them runs.
#[test]
fn same_store_by_two_instructions() {
    for store in [
        "if (k) { b1.p = out; } else { b1.p = out; }\n",
        "if (k) { b1.p = out; return; }\nb1.p = out;\n",
        "if (k) { b1.p = out; } else { b1.p = out; return; }\n",
        "if (k) { b1[v] = out; return; }\nb1[v] = out;\n",
    ] {
        let setup = format!("{LOADED}{BOX}const b1 = {{}};\n");
        // A computed store may change any object.
        if store.contains("b1[v]") {
            harm_behind(&setup, store, "box.o", "track(b1);");
        } else {
            harm(&format!("{setup}{store}"), "box.o", "track(b1);");
        }
    }
}

/// The object was given first and gets the checked one only then. An `await` returns nothing
/// that is given, so both ask with the same given objects, and only the stores differ.
#[test]
fn store_between_two_awaits() {
    for (holder, read) in [
        ("", "b1"),
        ("const h = { q: b1 };\n", "h.q"),
        ("const h = [b1];\n", "h[0]"),
    ] {
        let given = format!("{LOADED}{BOX}const b1 = {{}};\n{holder}track({read});\nawait 0;\n");
        harmless(&given, "box.o", "await 0;");
        let lines = by_id(&given, "box.o", "await 0;");
        assert_eq!(state("src/a.ts", &lines), no_proof(BETWEEN), "{lines}");
        for store in [
            format!("{read}.p = out;\n"),
            format!("if (k) {{ {read}.p = out; }}\n"),
        ] {
            let setup = format!("{given}{store}");
            unknown(&setup, "box.o", "await 0;");
            let lines = by_id(&setup, "box.o", "await 0;");
            assert_eq!(state("src/a.ts", &lines), FINDING, "{lines}");
        }
    }
}

/// The computed name is an object. This costs a proof: as a name it is only a text, but what
/// a computed write puts into an object is not told apart from its name.
#[test]
fn object_as_the_name_of_a_computed_write() {
    let setup = format!("{LOADED}{BOX}const b1 = {{}};\n");
    harm_behind(&setup, "b1[out] = 1;\n", "box.o", "track(b1);");
    harm(&setup, "box.o", "b1[out] = 1;\ntrack(b1);");
}

/// The id of a part changes with the object that it was read from. Not a proof in either
/// case, but only if the change is seen the answer is that nothing covers the new id.
#[test]
fn saved_part_of_an_object_that_was_found() {
    let given = format!("{LOADED}{BOX}const b1 = {{}};\ntrack(b1);\nawait 0;\n");
    let part = "const part = box.o.inner;\n";
    let kept = by_id(&format!("{given}{part}"), "part", "await 0;");
    assert_eq!(state("src/a.ts", &kept), no_proof(BETWEEN), "{kept}");
    let lines = by_id(&format!("{given}b1.p = out;\n{part}"), "part", "await 0;");
    assert_eq!(state("src/a.ts", &lines), FINDING, "{lines}");
}

/// Another object of the caller was given on one path. As above, this is about the answer.
#[test]
fn other_object_of_the_caller_given_on_one_path() {
    for made in ["row", "k ? row : v"] {
        let setup = format!("const out = {made};\n{BOX}");
        let kept = by_id(&setup, "box.o", "");
        assert_eq!(state("src/a.ts", &kept), no_proof(BETWEEN), "{kept}");
        let lines = by_id(&setup, "box.o", "if (k) { track(user); }");
        assert_eq!(state("src/a.ts", &lines), FINDING, "{lines}");
    }
}

/// [`program`] with a check of the id. The write reads the id again.
fn by_id(setup: &str, read: &str, between: &str) -> String {
    let check = format!("may(user, {read});");
    let lines = program(setup, read, between);
    assert!(lines.contains(&check));
    lines.replace(&check, &format!("may(user, {read}.id);"))
}

/// Values that a pattern or a spread takes out of something else. The construct puts nothing
/// into the parameters, although such a value may be one of them.
const TAKEN_OUT: [&str; 8] = [
    "const [x, y] = await current();",
    "let [x] = await current();",
    "const [, y] = await current();",
    "const [x, ...r] = await current();",
    "const [x, y] = [1, 2];",
    "const [x, y] = current();",
    "const [x] = await current(); const [y] = await current();",
    "const b = await current(); const x = { ...b };",
];

/// The price: `in` is a construct like a call for the analysis, so the object of unknown code
/// that is asked counts as given away. A row of the caller may be that object.
#[test]
fn name_that_is_asked_for_in_an_object_of_unknown_code() {
    let write = "await run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, out.id]);";
    let read = "const out = v.inv;\nawait waitMay(user, out);";
    let load = "const b = await current();";
    let asked = format!("{load} const x = \"p\" in b;\n{read}\n{write}");
    assert_eq!(state("src/a.ts", &asked), no_proof(BETWEEN), "{asked}");
    for lines in [
        format!("{load}\n{read}\n{write}"),
        format!("{load}\n{read}\n{write}\nconst x = \"p\" in b;"),
    ] {
        // A part of the caller's object is read again after a wait.
        assert_eq!(state("src/a.ts", &lines), no_proof(BETWEEN), "{lines}");
    }
    // With a loaded row the question alone decides.
    proof(&format!("{LOADED}{load}\n"), "out");
    let setup = format!("{LOADED}{load} const x = \"p\" in b;\n");
    answer(&setup, "out", "", no_proof(NOT_LOADED));
}

#[test]
fn value_taken_out_of_something_else() {
    let write =
        |id: &str| format!("await run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, {id}]);");
    for taken in TAKEN_OUT {
        // On a loaded row, with nothing between the check and the write. Only a pattern or a
        // spread of something that was waited for costs the proof.
        let want = if taken.contains("await") {
            no_proof(NOT_LOADED)
        } else {
            PROOF
        };
        answer(&format!("{LOADED}{taken}\n"), "out", "", want);
        for (read, check, id) in [
            ("const out = v.inv;", "await waitMay(user, out);", "out.id"),
            (
                "const out = v.inv;",
                "await waitMay(user, out.id);",
                "out.id",
            ),
            ("const out = v.inv;", "may(user, out); await 0;", "out.id"),
            ("", "may(user, v.inv.id); await 0;", "v.inv.id"),
        ] {
            let write = write(id);
            let lines = format!("{taken}\n{read}\n{check}\n{write}");
            assert_eq!(state("src/a.ts", &lines), no_proof(BETWEEN), "{lines}");
            // Without the check, and with a check of another object, it is a finding.
            for other in ["await 0;", "await waitMay(user, v.other);"] {
                let lines = format!("{taken}\n{read}\n{other}\n{write}");
                assert_eq!(state("src/a.ts", &lines), FINDING, "{lines}");
            }
        }
    }
}

/// The value may be an object that other code has, and that code finds what is put into it.
/// It can then change the row at the next wait, also if the row is checked in a holder.
#[test]
fn object_put_into_a_value_taken_out_of_something_else() {
    for taken in [
        "const s = current(); const [x] = s;\n",
        "const s = current(); const [, ...x] = s;\n",
        "const s = current(); const x = { ...s };\n",
    ] {
        let setup = format!("{LOADED}{taken}{BOX}");
        // Unknown code ran before the holder was read. Without a holder that costs nothing.
        priced(&setup, "box.o", "");
        proof(&format!("{LOADED}{taken}"), "out");
        harmless(&setup, "box.o", "await 0;");
        unknown(&format!("{setup}x.p = out;\n"), "box.o", "await 0;");
        unknown(&setup, "box.o", "x.p = out; await 0;");
        unknown(&setup, "box.o", "x.p = out; track(x);");
    }
    // The value is the row, or leads to it.
    for taken in [
        "const s = [out]; const [x] = s;\n",
        "const s = [[out]]; const [t] = s; const [x] = t;\n",
        "const s = current(); s.p = out; const [x] = s;\n",
        "const [x] = out;\n",
    ] {
        unknown(&format!("{LOADED}{taken}{BOX}"), "box.o", "await 0;");
    }
}

/// A later call that connects the given object with one of the caller changes nothing before
/// it runs, also not from a path that has ended.
#[test]
fn link_after_the_write() {
    let own = "const o = { id: 5 };\n";
    let left = "if (k) { v.send(o); return; }";
    let mut rows = vec![
        by_id(own, "row.part", &format!("track(o);\n{left}")),
        by_id(own, "row.part", &format!("{left}\ntrack(o);")),
    ];
    for late in [
        "v.send(o);",
        "return v.send(o);",
        "await v.send(o);",
        "v.send(o.id);",
        "track(v, o);",
        "track(user, o);",
    ] {
        rows.push(format!("{}\n{late}", by_id(own, "row.part", "track(o);")));
        let lines = format!("{}\n{late}", by_id(own, "row.part", ""));
        assert_eq!(state("src/a.ts", &lines), PROOF, "{lines}");
    }
    for lines in rows {
        assert_eq!(state("src/a.ts", &lines), no_proof(BETWEEN), "{lines}");
    }
    // The price: `v.code(1)` is an object of unknown code, and here it is given what the caller
    // may hold. Without the first gift it stays a proof.
    let late = "v.code(1).send(o);";
    let given = format!("{}\n{late}", by_id(own, "row.part", "track(o);"));
    assert_eq!(state("src/a.ts", &given), no_proof(BETWEEN), "{given}");
    let lines = format!("{}\n{late}", by_id(own, "row.part", ""));
    assert_eq!(state("src/a.ts", &lines), PROOF, "{lines}");
}

/// What an unknown call without an argument returned is in no table. A later call does not
/// make a part of the caller's row such an object.
#[test]
fn unlisted_object_linked_after_the_write() {
    let made = "const me = current();\n";
    for late in [
        "track(me, v);",
        "v.send(me);",
        "Object.assign(me, { id: 2 });",
    ] {
        let lines = format!("{}\n{late}", by_id(made, "row.part", "const c = v[k];"));
        assert_eq!(state("src/a.ts", &lines), no_proof(BETWEEN), "{lines}");
    }
}

/// `b.q.p` is the loaded object only through two stores. Both ran before the gift.
#[test]
fn link_before_the_gift() {
    let own = "const b = {};\nconst c = {};\n";
    // Neither form here is a proof: a field two levels down is not traced to the loaded row.
    for (links, cause) in [
        ("b.q = c;\nc.p = out;\n", NOT_LOADED),
        ("c.p = out;\nb.q = c;\n", NOT_LOADED),
        (
            "if (k) { b.q = c; } else { b.q = c; }\nc.p = out;\n",
            BETWEEN,
        ),
        (
            "c.p = out;\ntry { b.q = c; track(1); } catch (e) { }\n",
            BETWEEN,
        ),
        (
            "c.p = out;\ntry { b.q = c; throw 1; } catch (e) { }\n",
            BETWEEN,
        ),
        (
            "c.p = out;\nb.q = c;\ntry { track(1); } catch (e) { b.q = c; }\n",
            BETWEEN,
        ),
        ("c.p = out;\nconst d = b;\nd.q = c;\n", NOT_LOADED),
    ] {
        let setup = format!("{LOADED}{own}{links}");
        let kept = by_id(&setup, "b.q.p", "");
        assert_eq!(state("src/a.ts", &kept), no_proof(BETWEEN), "{kept}");
        let held = by_id(&format!("{setup}const held = b.q.p;\n"), "held", "");
        assert_eq!(state("src/a.ts", &held), no_proof(cause), "{held}");
        for lines in [
            by_id(&setup, "b.q.p", "track(out);"),
            program(&setup, "b.q.p", "track(out);"),
        ] {
            let got = state("src/a.ts", &lines);
            assert!(given(&got), "{lines}\n{got:?}");
        }
    }
    // No proof here without the gift either.
    let last = "c.p = out;\ntry { track(1); } finally { b.q = c; }\n";
    unknown(&format!("{LOADED}{own}{last}"), "b.q.p", "track(out);");
}

/// The link of one round is there in the next one.
#[test]
fn link_in_the_round_before() {
    for (head, tail) in [
        ("for (let i = 0; i < 3; i++) {", "b.q = c;\n}"),
        ("while (track(1)) {", "b.q = c;\n}"),
        ("for (const x of v) {", "if (x) { b.q = c; continue; }\n}"),
        (
            "for (const x of v) {\ntry {",
            "b.q = c; track(1);\n} catch (e) { }\n}",
        ),
    ] {
        let made = "const b = { q: { p: out } };\nconst c = { p: out };\n";
        let lines = |gift: &str| {
            let round = by_id("", "b.q.p", gift);
            format!("{LOADED}{made}{head}\n{round}\n{tail}")
        };
        let kept = lines("");
        assert_eq!(state("src/a.ts", &kept), no_proof(BETWEEN), "{kept}");
        let got = state("src/a.ts", &lines("track(out);"));
        assert!(given(&got), "{head}\n{got:?}");
    }
}

/// An element that a computed read took out is connected with its list without a store of its
/// own, and a closure makes its link when it runs.
#[test]
fn link_without_a_store_of_its_own() {
    for setup in [
        "const l = [out];\nconst e = l[k];\n",
        "const c = { p: out };\nconst l = [c];\nconst e = l[k].p;\n",
    ] {
        // The element is no loaded object, and that is the only cause, as it was before.
        let setup = format!("{LOADED}{setup}");
        answer(&setup, "e", "track(out);", no_proof(NOT_LOADED));
    }
    let made = "const b = { q: { p: 1 } };\nconst c = { p: out };\nconst f = () => { b.q = c; };\n";
    for run in ["f();\n", "track(f);\n", "await track(f);\n"] {
        unknown(&format!("{LOADED}{made}{run}"), "b.q.p", "track(out);");
    }
}

/// A helper or a closure of this file makes the store, now or later.
#[test]
fn store_by_a_function_of_this_file() {
    for store in [
        "fill(b1, out);\n",
        "try { fillThrow(b1, out); } catch (e) { }\n",
        "await fillLater(b1, out);\n",
        "fillLater(b1, out);\n",
    ] {
        // The helper was given the object that is checked.
        let setup = format!("{LOADED}{BOX}const b1 = {{}};\n");
        harm_behind(&setup, store, "box.o", "track(b1);");
    }
    let made = "const b1 = {};\nconst f = () => { b1.p = out; };\n";
    let setup = format!("{LOADED}{BOX}{made}");
    proof(&setup, "box.o");
    for run in ["f();", "track(f);"] {
        unknown(&setup, "box.o", &format!("{run}\ntrack(b1);"));
        unknown(&format!("{setup}{run}\n"), "box.o", "track(b1);");
    }
}

/// These languages prove no write through a local object today, not even without a gift, so
/// the rows only keep it that way. The same program without a holder is proved.
#[test]
fn other_languages_never_prove_it() {
    for file in ["src/a.tsx", "src/a.js", "src/a.py"] {
        let python = file.ends_with(".py");
        let text = |lines: String| {
            if python {
                lines
                    .replace("const ", "")
                    .replace("box = { o: out }", "box = {\"o\": out}")
                    .replace("box.o", "box[\"o\"]")
                    .replace(";\n", "\n")
                    .replace("]);", "])")
            } else {
                lines
            }
        };
        for (made, want) in [
            (LOADED, PROOF),
            ("const out = row;\n", no_proof(NOT_LOADED)),
        ] {
            let bare = text(program(made, "out", "\n"));
            assert_eq!(state(file, &bare), want, "{file}\n{bare}");
        }
        for (holder, read) in [
            ("const box = { o: out };\n", "box.o"),
            ("const box = [out];\n", "box[0]"),
        ] {
            for gift in [
                "\n",
                "track(out);\n",
                "track([out]);\n",
                "track(same(out));\n",
            ] {
                let lines = text(program(&format!("{LOADED}{holder}"), read, gift));
                let got = state(file, &lines);
                assert!(
                    matches!(got, TaskState::Unknown(_)),
                    "{file}\n{lines}\n{got:?}"
                );
            }
        }
    }
}
