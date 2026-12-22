//! An object that is put into a local object, `box = { o: out }`, is the same object under
//! two names. Once other code was given `out`, it can change what `box.o` is, so a check of
//! `box.o` must not be trusted at a later write. Each harmful program has a twin without the
//! gift that is proved, so the gift alone decides. All sources are inert synthetic text.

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
    let states = states_of_the_update("src/a.py", source);
    assert!(
        matches!(&states[..], [first, TaskState::Unknown(_)] if *first == PROOF),
        "{states:?}"
    );
    assert_eq!(only(&states), None);
    assert_eq!(only(&states[..1]), Some(PROOF));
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

#[track_caller]
fn unknown(setup: &str, read: &str, between: &str) {
    let lines = program(setup, read, between);
    let got = state("src/a.ts", &lines);
    assert!(matches!(got, TaskState::Unknown(_)), "{lines}\n{got:?}");
}

#[track_caller]
fn proof(setup: &str, read: &str, between: &str) {
    let lines = program(setup, read, between);
    assert_eq!(state("src/a.ts", &lines), PROOF, "{lines}");
}

/// The gift costs the proof that the program has without it.
#[track_caller]
fn harm(setup: &str, read: &str, gift: &str) {
    proof(setup, read, "");
    unknown(setup, read, gift);
}

/// The price of the rule that a check answers for the object as it is when the check runs:
/// other code may have changed the object before, so the program is a proof but for that.
#[track_caller]
fn priced(setup: &str, read: &str, between: &str) {
    let lines = program(setup, read, between);
    let context = TaskState::Unknown(vec![UnknownCause::ContextUnsupported]);
    assert_eq!(state("src/a.ts", &lines), context, "{lines}");
}

/// [`harm`] for a program that does `before` between the setup and the check, where it may
/// change the object that is checked. Without the gift that is [`priced`]. The gift has a
/// cause of its own, so its row does not rest on the price. After the write all of it is
/// harmless.
#[track_caller]
fn harm_behind(setup: &str, before: &str, read: &str, gift: &str) {
    let first = format!("{setup}{before}");
    priced(&first, read, "");
    let lines = program(&first, read, gift);
    let cause = match gift {
        "await 0;" => UnknownCause::DynamicCall,
        _ => UnknownCause::OpaqueCall,
    };
    let given = TaskState::Unknown(vec![cause]);
    assert_eq!(state("src/a.ts", &lines), given, "{lines}");
    let late = format!("{}\n{before}{gift}", program(setup, read, ""));
    assert_eq!(state("src/a.ts", &late), PROOF, "{late}");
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
            harm(&format!("{made}{holder}"), read, "track(out);");
            harm(&format!("{made}{holder}"), read, "await track(out);");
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
    harm(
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
        let twin = format!("{setup}{}", given.replace("track(out)", "track(2)"));
        proof(&twin, "box.o", "track(1);");
        proof(&twin, "box.o", "await 0;");
    }
    // Given before it is stored. After the write there is no box yet, so `out` is read.
    let first = format!("{LOADED}track(out);\n{BOX}");
    priced(&first, "box.o", "");
    unknown(&first, "box.o", "track(1);");
    unknown(&first, "box.o", "await 0;");
    let late = format!("{}\ntrack(out);\n{BOX}", program(LOADED, "out", ""));
    assert_eq!(state("src/a.ts", &late), PROOF, "{late}");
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
    harm(&setup, "box.o.inner", "track(out);");
    harm(&setup, "box.o.inner", "track(out.inner);");
    harm(
        &format!("{LOADED}const box = {{ o: out.inner }};\n"),
        "box.o",
        "track(out);",
    );
    let saved = format!("{setup}const part = box.o.inner;\n");
    harm(&saved, "part", "track(out);");
    // A part does not lead to the object that it is a part of.
    proof(&setup, "box.o", "track(out.inner);");
}

#[test]
fn holder_filled_on_one_path() {
    let setup = format!("{TWO}const box = {{ o: other }};\nif (k) {{ box.o = out; }}\n");
    harm(&setup, "box.o", "track(out);");
    harm(&setup, "box.o", "track(other);");
    let setup = format!("{TWO}const box = {{ o: k ? out : other }};\n");
    harm(&setup, "box.o", "track(out);");
}

/// The last write decides only if it is certain which object it wrote to.
#[test]
fn field_written_again() {
    let again = format!("{TWO}{BOX}box.o = other;\n");
    proof(&again, "box.o", "track(out);");
    harm(&again, "box.o", "track(other);");
    let alias = format!("{TWO}{BOX}const c = box;\nc.o = other;\n");
    harm(&alias, "box.o", "track(other);");
    let looped = format!("{TWO}{BOX}for (const x of v) {{ box.o = other; }}\n");
    harm(&looped, "box.o", "track(out);");
    harm(&looped, "box.o", "track(other);");
    let branch = format!(
        "{TWO}const box = {{}};\nconst b2 = {{ o: other }};\nconst b = k ? box : b2;\nb.o = out;\n"
    );
    harm(&branch, "b2.o", "track(other);");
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
    assert_eq!(state("src/a.ts", &program("")), PROOF);
    let got = state("src/a.ts", &program("track(other);"));
    assert!(matches!(got, TaskState::Unknown(_)), "{got:?}");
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
    assert_eq!(state("src/a.ts", &program("")), PROOF);
    let got = state("src/a.ts", &program("track(other);"));
    assert!(matches!(got, TaskState::Unknown(_)), "{got:?}");
}

/// Whoever has a promise can catch what it is rejected with.
#[test]
fn stored_object_given_with_a_rejected_promise() {
    let setup = format!("{LOADED}{BOX}const p = fail(out);\n");
    harm(&setup, "box.o", "track(p);");
    harm(&setup, "box.o", "track({ p });");
}

#[test]
fn caught_object_given() {
    let setup = format!("{TWO}{BOX}");
    harm(
        &setup,
        "box.o",
        "try { throw out; } catch (e) { track(e); }",
    );
    proof(
        &setup,
        "box.o",
        "try { throw other; } catch (e) { track(e); }",
    );
}

/// A getter or a prototype returns an object that no write of the field names.
#[test]
fn read_that_no_write_names() {
    let getter = "const box = { get o() { return out; } };\n";
    harm(&format!("{LOADED}{getter}"), "box.o", "track(out);");
    let proto = "const inn = { o: out };\nconst box = { __proto__: inn };\n";
    harm(&format!("{LOADED}{proto}"), "box.o", "track(out);");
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
    harm(&format!("{setup}{caught}"), "box.o", "track(s);");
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
    harm(&setup, "box.o", "track(1);");
    let later = format!("{setup}if (k) {{ calc(1); }}\n");
    harm(&later, "box.o", "track(1);");
}

/// Giving one object of the caller gives them all.
#[test]
fn stored_parameter() {
    harm(&format!("const out = row;\n{BOX}"), "box.o", "track(user);");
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
        proof(&setup, "box.o", between);
    }
    let neighbour = format!("{TWO}const box = {{ o: out, p: other }};\n");
    proof(&neighbour, "box.o", "track(other);");
    // Given before the check, and nothing runs between the check and the write.
    priced(&format!("{setup}track(out);\n"), "box.o", "");
    let late = format!("{}\ntrack(out);", program(&setup, "box.o", ""));
    assert_eq!(state("src/a.ts", &late), PROOF, "{late}");
}

/// A write under a computed name changes `o`. Its key came from unknown code, but nothing
/// connects either with the object of the caller that is checked.
#[test]
fn computed_write_to_another_object() {
    let setup = "const key = current();\nconst o = { id: 5 };\n";
    proof(setup, "row.owner", "o[key] = 2;");
    let lines = by_id(setup, "row.part", "o[key] = 2;");
    assert_eq!(state("src/a.ts", &lines), PROOF, "{lines}");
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
        proof(&setup, "box.o", "track(1);");
        harm(&setup, "box.o", &format!("track({holder});"));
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
            harm_behind(&made, store, "row.owner", gift);
        }
        // The undeclared parts differ only in who else may hold the object.
        for call in ["track(1);", "track(o);"] {
            priced(&format!("{LOADED}{store}{own}"), "row.owner", call);
            let made = format!("{LOADED}{own}");
            let late = format!("{}\n{store}", program(&made, "row.owner", call));
            assert_eq!(state("src/a.ts", &late), PROOF, "{late}");
        }
    }
    let beside = "const out = current();\n";
    let store = "row.other = out;\n";
    priced(&format!("{beside}{store}"), "row.owner", "track(1);");
    let late = format!("{}\n{store}", program(beside, "row.owner", "track(1);"));
    assert_eq!(state("src/a.ts", &late), PROOF, "{late}");
}

/// A method gets the object it is called on.
#[test]
fn method_of_the_stored_object() {
    for made in [LOADED, "const out = { id: 1 };\n"] {
        let setup = format!("{made}{BOX}");
        harm(&setup, "box.o", "out.touch();");
        harm(&setup, "box.o", "await out.touch();");
    }
}

/// An own object in another own object.
#[test]
fn stored_in_an_own_object_that_is_read_from_another_one() {
    let setup = format!("{TWO}const box = {{ a: {{}} }};\nbox.a.o = out;\n");
    proof(&setup, "box.a.o", "track(1);");
    harm(&setup, "box.a.o", "track(out);");
    let made = format!("{TWO}{BOX}const g = {{ a: {{}} }};\n");
    harm_behind(&made, "track(g);\ng.a.o = out;\n", "box.o", "track(1);");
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
                proof(&format!("{made}{holder}"), read, call);
                proof(&format!("{made}{holder}"), read, &call.replace("out", read));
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
        assert_eq!(state("src/a.ts", &lines(made, read, "")), PROOF, "{read}");
        let got = state("src/a.ts", &lines(made, read, gift));
        assert!(
            matches!(got, TaskState::Unknown(_)),
            "{read} {gift} {got:?}"
        );
    }
}

/// What a loop or a computed read takes out of one object of the caller says nothing about
/// what is in another one.
#[test]
fn element_of_another_object() {
    let setup = "const key = current();\n";
    proof(setup, "row.owner", "const c = v[key];");
    proof(setup, "row.owner", "for (const c of v) { }");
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
        proof("", "row.part", read);
        unknown("", "row.part", &format!("{read}\ntrack(row);"));
    }
}

/// The same object is the key of a read on one path, and is really put there on the other.
#[test]
fn key_of_a_computed_read_that_is_also_stored() {
    let setup = format!("{LOADED}{BOX}const b1 = {{}};\n");
    let left = "if (k) { b1[out]; return; }\n";
    for store in ["b1[v] = out;\n", "b1.p = out;\n"] {
        harm_behind(&setup, &format!("{left}{store}"), "box.o", "track(b1);");
    }
    // The store alone is no change of the object that is checked.
    harm(&format!("{setup}b1.p = out;\n"), "box.o", "track(b1);");
    harm(&setup, "box.o", "b1.p = out;\ntrack(b1);");
}

/// Unknown code returned `r`, and this function puts the object into it.
#[test]
fn put_into_a_result_of_unknown_code() {
    for made in ["current()", "await find(2)", "v"] {
        let setup = format!("{LOADED}{BOX}const r = {made};\n");
        harm_behind(&setup, "r[k] = out;\n", "box.o", "track(r);");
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
        assert_eq!(state("src/a.ts", &lines("")), PROOF, "{read}");
        let got = state("src/a.ts", &lines(r#"await run("SELECT 1", [2, out.id]);"#));
        assert!(matches!(got, TaskState::Unknown(_)), "{read} {got:?}");
    }
}

/// What a getter or a prototype returns is not listed, so it counts as found as soon as
/// anything was given, here the operands of the comparison. The object itself is proved.
#[test]
fn unlisted_read_beside_a_counting_loop() {
    let counting = "for (let i = 0; i < 2; i++) { calc(1); }";
    proof(LOADED, "out", counting);
    for holder in [
        "const box = { get o() { return out; } };\n",
        "const inn = { o: out };\nconst box = { __proto__: inn };\n",
    ] {
        harm(&format!("{LOADED}{holder}"), "box.o", counting);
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
            assert_eq!(state("src/a.ts", &lines), PROOF, "{lines}");
        }
    }
    let left = "const c = v[k];\nif (k) { track(c); return; }";
    proof("", "row.part", left);
    // The object that was given gets the checked one only later.
    let setup = format!("{LOADED}{BOX}const b1 = {{}};\n");
    let lines = format!("{}\nb1.p = out;", program(&setup, "box.o", "track(b1);"));
    assert_eq!(state("src/a.ts", &lines), PROOF, "{lines}");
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
    assert_eq!(state("src/a.ts", &lines("")), PROOF);
    let got = state("src/a.ts", &lines("track(b1);"));
    assert!(matches!(got, TaskState::Unknown(_)), "{got:?}");
}

/// A store counts from the instruction that makes it, on every path that leads on from there.
#[test]
fn store_on_one_path_or_in_a_block_that_failed() {
    for store in [
        "if (k) { b1.p = out; }\n",
        "if (k) { b1[v] = out; }\n",
        "try { b1.p = out; track(1); return; } catch (e) { }\n",
        "try { b1.p = out; throw 1; } catch (e) { }\n",
        "try { track(1); } catch (e) { b1.p = out; }\n",
        "for (const x of v) { b1.p = out; break; }\n",
        "while (track(1)) { b1.p = out; }\n",
        "const b2 = b1;\nb2.p = out;\n",
        "const b3 = { ...b1, p: out };\nb1.q = b3;\n",
        "const l = [];\nl.push(out);\nb1.q = l;\n",
    ] {
        let setup = format!("{LOADED}{BOX}const b1 = {{}};\n");
        // A computed store, a spread and a method may change any object.
        if ["b1[v]", "...b1", "l.push"]
            .iter()
            .any(|of| store.contains(of))
        {
            harm_behind(&setup, store, "box.o", "track(b1);");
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
        proof(&given, "box.o", "await 0;");
        let lines = by_id(&given, "box.o", "await 0;");
        assert_eq!(state("src/a.ts", &lines), PROOF, "{lines}");
        for store in [
            format!("{read}.p = out;\n"),
            format!("if (k) {{ {read}.p = out; }}\n"),
        ] {
            let setup = format!("{given}{store}");
            unknown(&setup, "box.o", "await 0;");
            let lines = by_id(&setup, "box.o", "await 0;");
            assert_ne!(state("src/a.ts", &lines), PROOF, "{lines}");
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
    assert_eq!(state("src/a.ts", &kept), PROOF, "{kept}");
    let lines = by_id(&format!("{given}b1.p = out;\n{part}"), "part", "await 0;");
    assert_eq!(state("src/a.ts", &lines), FINDING, "{lines}");
}

/// Another object of the caller was given on one path. As above, this is about the answer.
#[test]
fn other_object_of_the_caller_given_on_one_path() {
    for made in ["row", "k ? row : v"] {
        let setup = format!("const out = {made};\n{BOX}");
        let kept = by_id(&setup, "box.o", "");
        assert_eq!(state("src/a.ts", &kept), PROOF, "{kept}");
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
    let context = TaskState::Unknown(vec![UnknownCause::ContextUnsupported]);
    let load = "const b = await current();";
    let asked = format!("{load} const x = \"p\" in b;\n{read}\n{write}");
    assert_eq!(state("src/a.ts", &asked), context, "{asked}");
    for lines in [
        format!("{load}\n{read}\n{write}"),
        format!("{load}\n{read}\n{write}\nconst x = \"p\" in b;"),
    ] {
        assert_eq!(state("src/a.ts", &lines), PROOF, "{lines}");
    }
}

#[test]
fn value_taken_out_of_something_else() {
    let write =
        |id: &str| format!("await run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, {id}]);");
    for taken in TAKEN_OUT {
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
            assert_eq!(state("src/a.ts", &lines), PROOF, "{lines}");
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
        proof(&setup, "box.o", "await 0;");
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
    }
    for lines in rows {
        assert_eq!(state("src/a.ts", &lines), PROOF, "{lines}");
    }
    // The price: `v.code(1)` is an object of unknown code, and here it is given what the caller
    // may hold. Without the first gift it stays a proof.
    let late = "v.code(1).send(o);";
    let context = TaskState::Unknown(vec![UnknownCause::ContextUnsupported]);
    let given = format!("{}\n{late}", by_id(own, "row.part", "track(o);"));
    assert_eq!(state("src/a.ts", &given), context, "{given}");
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
        assert_eq!(state("src/a.ts", &lines), PROOF, "{lines}");
    }
}

/// `b.q.p` is the loaded object only through two stores. Both ran before the gift.
#[test]
fn link_before_the_gift() {
    let own = "const b = {};\nconst c = {};\n";
    for links in [
        "b.q = c;\nc.p = out;\n",
        "c.p = out;\nb.q = c;\n",
        "if (k) { b.q = c; } else { b.q = c; }\nc.p = out;\n",
        "c.p = out;\ntry { b.q = c; track(1); } catch (e) { }\n",
        "c.p = out;\ntry { b.q = c; throw 1; } catch (e) { }\n",
        "c.p = out;\nb.q = c;\ntry { track(1); } catch (e) { b.q = c; }\n",
        "c.p = out;\nconst d = b;\nd.q = c;\n",
    ] {
        let setup = format!("{LOADED}{own}{links}");
        let kept = by_id(&setup, "b.q.p", "");
        assert_eq!(state("src/a.ts", &kept), PROOF, "{kept}");
        for lines in [
            by_id(&setup, "b.q.p", "track(out);"),
            program(&setup, "b.q.p", "track(out);"),
        ] {
            let got = state("src/a.ts", &lines);
            assert!(matches!(got, TaskState::Unknown(_)), "{lines}\n{got:?}");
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
        assert_eq!(state("src/a.ts", &lines("")), PROOF, "{}", lines(""));
        let got = state("src/a.ts", &lines("track(out);"));
        assert!(matches!(got, TaskState::Unknown(_)), "{head}\n{got:?}");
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
        unknown(&format!("{LOADED}{setup}"), "e", "track(out);");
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
    proof(&setup, "box.o", "");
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
        let bare = text(program("const out = row;\n", "out", "\n"));
        assert_eq!(state(file, &bare), PROOF, "{file}\n{bare}");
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
