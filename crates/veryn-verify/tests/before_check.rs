//! A check answers for the object as it is when the check runs. When the handler, a helper
//! or code that was given the object may have changed it before, on some path, the check
//! makes no proof for it: the obligation is Unknown, never a finding. All sources are inert
//! synthetic text analyzed in memory.
//!
//! Some tests say that they pin the answer only. Their rows that have no proving twin are
//! right to be Unknown, but they do not show that the change in the name of the test decides:
//! without any single line of the handler they are no proof either. Another reason, such as a
//! check in a helper or a value read out of a box, already costs the proof there.

use veryn_core::{
    evidence::UnknownCause::{self, *},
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
match = { file = "src/a.ts", export = "pay" }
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
callee = { import = "acl", name = "same" }
kind = "throws"
establishes = { pred = "Equal", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { import = "acl", name = "checked" }
kind = "returns_checked"
establishes = { pred = "May", args = ["arg:0", "ret"] }
[[non_guard]]
callee = { import = "acl", name = "calc" }
pure = true
[[non_guard]]
callee = { import = "acl", name = "note" }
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
[[sink]]
callee = { import = "store", name = "save" }
action = "edit"
resource = "arg:0"
"#;
/// The other languages name a guard by language and module. The guards above define the
/// predicate.
const LANGUAGE_GUARDS: &str = r#"[[guard]]
callee = { lang = "LANG", module = "acl", name = "may" }
kind = "throws"
establishes = { pred = "May", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { lang = "LANG", module = "acl", name = "checked" }
kind = "returns_checked"
establishes = { pred = "May", args = ["arg:0", "ret"] }
[[sink]]
callee = { lang = "LANG", module = "store", name = "save" }
action = "edit"
resource = "arg:0"
"#;
const IMPORTS: &str = r#"import { may, waitMay, same, checked, calc, note } from "acl";
import { run, find } from "store";
import { track, refresh, pause, cache, session, current, db } from "helpers";
"#;

/// The loads of [`declared`], as the policy names them.
const LOADERS: [&str; 8] = [
    r#"name = "refresh""#,
    r#"name = "session""#,
    r#"name = "db", method = "find""#,
    r#"name = "db", method = "query""#,
    r#"name = "db", method = "pair""#,
    r#"name = "db", method = "reload""#,
    r#"name = "db", method = "get""#,
    r#"name = "db", method = "setOwner""#,
];

/// A check of the user against the key, and the write with the key.
const K: [&str; 2] = [
    "may(user, k);",
    r#"await run("UPDATE inv SET total = $1 WHERE id = $2", [1, k]);"#,
];
/// A check of the user against the row, and the write with its key.
const D: [&str; 2] = [
    "may(user, row);",
    r#"await run("UPDATE inv SET total = $1 WHERE id = $2", [1, row.id]);"#,
];

/// The handler loads `row` itself. An object of the caller has no proof, see [`lost`].
const ROW: &str = "row = await find(k);";

fn state(helpers: &str, steps: &[&str]) -> TaskState {
    let body = steps.join("\n");
    let source =
        format!("{IMPORTS}{helpers}export async function pay(user, k, v, row) {{\n{body}\n}}\n");
    state_in(FILE, &source)
}

/// The same handler in Python. Each step is one line of its body, with its own indentation.
fn python(steps: &[&str]) -> TaskState {
    let body: String = steps.iter().map(|step| format!("    {step}\n")).collect();
    let imports = "from acl import may, checked\nfrom store import run, find\n\
                   from helpers import track, refresh, pause\n";
    let source = format!("{imports}async def pay(user, k, v, row):\n{body}");
    state_in("src/a.py", &source)
}

/// [`python`] with the loads declared, see [`declared`].
fn python_declared(steps: &[&str]) -> TaskState {
    let body: String = steps.iter().map(|step| format!("    {step}\n")).collect();
    let source = format!(
        "from acl import may, checked\nfrom store import run, find\n\
         from helpers import track, refresh, pause, session, db\n\
         async def pay(user, k, w_, row):\n{body}"
    );
    state_declared("src/a.py", &renamed(&source))
}

/// [`in_each_language`] with the loads declared. TypeScript is not among them: there a
/// declared loader returns a row.
fn in_each_declared(steps: &[&str]) -> [(&'static str, TaskState); 3] {
    let script = |file| {
        let source = script_of(steps).replace("pay(user, k, v, row)", "pay(user, k, w_, row)");
        (file, state_declared(file, &renamed(&source)))
    };
    [
        script("src/a.tsx"),
        script("src/a.js"),
        ("src/a.py", python_declared(steps)),
    ]
}

/// The handler of these steps, see [`in_each_language`].
fn script_of(steps: &[&str]) -> String {
    let body: String = steps
        .iter()
        .map(|step| match step.split_once(" = ") {
            Some((name, _)) if !name.contains(['.', ' ', '(']) => format!("const {step};\n"),
            _ => format!("{step};\n"),
        })
        .collect();
    format!("{IMPORTS}export async function pay(user, k, v, row) {{\n{body}}}\n")
}

/// The same steps in TypeScript, TSX, JavaScript and Python. A step is one plain statement
/// without `const` and without a semicolon.
fn in_each_language(steps: &[&str]) -> [(&'static str, TaskState); 4] {
    let script = |file| {
        let source = script_of(steps);
        (file, state_in(file, &source))
    };
    [
        script(FILE),
        script("src/a.tsx"),
        script("src/a.js"),
        ("src/a.py", python(steps)),
    ]
}

fn state_in(file: &str, source: &str) -> TaskState {
    state_as("param:0", file, source)
}

/// With `principal` as the principal of the handler. A second answer for the write would be
/// hidden here, so it is an error.
fn state_as(principal: &str, file: &str, source: &str) -> TaskState {
    let mut all = answers(principal, file, source);
    assert_eq!(
        all.len(),
        1,
        "{} answers for the write: {source}",
        all.len()
    );
    all.remove(0).state
}

/// The write in a helper as the handler reaches it. The helper by itself has `alone` answers
/// more, which are always Unknown, because nothing says who calls it.
fn reached(file: &str, source: &str, alone: usize) -> TaskState {
    let all = answers("param:0", file, source).into_iter();
    let (mut handler, helper): (Vec<_>, Vec<_>) = all.partition(|answer| answer.from == "pay");
    let is_unknown = |answer: &Answer| matches!(answer.state, TaskState::Unknown(_));
    assert!(
        helper.len() == alone && helper.iter().all(is_unknown),
        "{source}"
    );
    assert_eq!(handler.len(), 1, "{source}");
    handler.remove(0).state
}

/// The answer for one write, judged from the function `from`.
struct Answer {
    from: String,
    at: String,
    state: TaskState,
}

/// All answers for the write that a test is about: the last `UPDATE`, or else the last call of
/// the declared sink. Any other statement has a place of its own. No answer is an error.
fn answers(principal: &str, file: &str, source: &str) -> Vec<Answer> {
    the_write(all_answers(principal, file, source), file, source)
}

/// Those of `found` that are for this write.
fn the_write(mut found: Vec<Answer>, file: &str, source: &str) -> Vec<Answer> {
    let call = match source.rfind("\"UPDATE") {
        Some(text) => source[..text].rfind("run("),
        None => source.rfind("save("),
    };
    let before = &source[..call.unwrap_or_else(|| panic!("no write: {source}"))];
    let line = before.matches('\n').count() + 1;
    let column = before.len() - before.rfind('\n').map_or(0, |end| end + 1) + 1;
    let at = format!("{file}:{line}:{column}");
    found.retain(|answer| answer.at == at);
    assert!(!found.is_empty(), "no answer at {at}: {source}");
    found
}

/// The answers for all statements of the file.
fn all_answers(principal: &str, file: &str, source: &str) -> Vec<Answer> {
    answers_in(policy_of(principal, file), &[(file, source)])
}

fn policy_of(principal: &str, file: &str) -> String {
    let principal = format!("principal = \"{principal}\"");
    let mut policy = POLICY
        .replace(FILE, file)
        .replace("principal = \"param:0\"", &principal);
    let language = match file.rsplit_once('.') {
        Some((_, "py")) => Some("python"),
        Some((_, "tsx")) => Some("tsx"),
        Some((_, "js")) => Some("javascript"),
        _ => None,
    };
    if let Some(language) = language {
        policy += &LANGUAGE_GUARDS.replace("LANG", language);
    }
    policy
}

/// The answer with a policy that also declares [`LOADERS`]. Outside TypeScript the result of
/// a declared loader is no row, so the changes before and after the load decide, as they do
/// for any other object.
fn state_declared(file: &str, source: &str) -> TaskState {
    let loaders = LOADERS.map(|name| {
        format!(
            "[[loader]]\ncallee = {{ import = \"helpers\", {name} }}\n\
             returns_row = {{ table = \"inv\", key_arg = 0 }}\n"
        )
    });
    let policy = policy_of("param:0", file) + &loaders.concat();
    let mut all = the_write(answers_in(policy, &[(file, source)]), file, source);
    assert_eq!(all.len(), 1, "{source}");
    all.remove(0).state
}

/// [`state`] with the loads declared. The object `v` that is asked for a row is the import
/// `db` here, because a policy names no parameter.
fn declared(file: &str, helpers: &str, steps: &[&str]) -> TaskState {
    let body = steps.join("\n");
    let source =
        format!("{IMPORTS}{helpers}export async function pay(user, k, w_, row) {{\n{body}\n}}\n");
    state_declared(file, &renamed(&source))
}

/// `source` with the name `v` replaced by `db`.
fn renamed(source: &str) -> String {
    let is_name = |c: char| c.is_alphanumeric() || c == '_' || c == '$' || c == '"';
    let mut found = String::new();
    let mut rest = source;
    while let Some(at) = rest.find('v') {
        let alone = !rest[..at].ends_with(is_name) && !rest[at + 1..].starts_with(is_name);
        found += &rest[..at];
        found += if alone { "db" } else { "v" };
        rest = &rest[at + 1..];
    }
    found + rest
}

/// The answers for all statements of a project.
fn answers_in(policy: String, files: &[(&str, &str)]) -> Vec<Answer> {
    let entry = |&(file, source): &(&str, &str)| {
        let path = RepoPath::new(file).unwrap();
        let route = route_for(&path, classify_project_path(&path));
        let grammar = route.grammar().unwrap().clone();
        (
            CapturedPath::from_bytes(file.as_bytes()),
            ProjectEntry::Captured(SourceFile::new(grammar, source.as_bytes())),
        )
    };
    let snapshot = ProjectSnapshot::new(
        Some(PolicySource::new(
            RepoPath::new("veryn.policy.toml").unwrap(),
            policy,
        )),
        files.iter().map(entry).collect(),
        Default::default(),
    )
    .unwrap();
    let report = cold::analyze_project(&snapshot).unwrap();
    // Python is in a report of its own.
    let shared = report.shared().values();
    shared
        .filter_map(|shared| shared.report.as_ref())
        .chain(report.analysis())
        .flat_map(|report| &report.obligations)
        .map(|finding| Answer {
            from: finding
                .task
                .obligation
                .slice_root
                .qualified_symbol()
                .to_owned(),
            at: finding.at.to_string(),
            state: finding.task.state.clone(),
        })
        .collect()
}

#[track_caller]
fn proves(helpers: &str, steps: &[&str]) {
    assert_eq!(state(helpers, steps), PROOF, "{helpers}{steps:#?}");
}

/// Correct code that has no proof, for exactly these reasons. That is a price, and docs/limits.md
/// names it. A twin beside it shows the form that has one:
///
/// - `UnboundResource`: the checked object does not come straight from a declared loader. It is an
///   object of the caller, a part of a loaded row, or what an unknown call or a check returned.
/// - `MayMutation`: something stands between the check and the write, or one of them is in a helper.
/// - `GuardActionMismatch`: the check has an argument that the policy does not bind.
#[track_caller]
fn lost(causes: &[UnknownCause], helpers: &str, steps: &[&str]) {
    let causes = TaskState::Unknown(causes.to_vec());
    assert_eq!(state(helpers, steps), causes, "{helpers}{steps:#?}");
}

/// [`lost`] for a program whose loads are declared, see [`declared`].
#[track_caller]
fn declared_lost(causes: &[UnknownCause], helpers: &str, steps: &[&str]) {
    let causes = TaskState::Unknown(causes.to_vec());
    let got = declared(FILE, helpers, steps);
    assert_eq!(got, causes, "declared: {helpers}{steps:#?}");
}

/// Unknown for one reason only: the row comes from a load that the policy does not declare. For
/// correct code this is the price.
#[track_caller]
fn priced(helpers: &str, steps: &[&str]) {
    lost(&[UnboundResource], helpers, steps);
}

/// What the TSX analysis does not know in the steps of [`load_proves`], and the exact causes it
/// then gives. TypeScript proves the same steps. No cause here says that the row is unbound or
/// changed, so a loss of that kind cannot pass for one of these.
const TSX_PRICE: [(&str, &[UnknownCause]); 16] = [
    ("find({ where: { id: k } })", &[UnsupportedConstruct]),
    ("r.ownerId = \"me\";", &[UnsupportedConstruct]),
    ("touch(v, r);", &[UnsupportedConstruct]),
    ("track(v);", &[UnsupportedConstruct]),
    ("fix(row);", &[UnsupportedConstruct]),
    ("const box = { d };", &[UnsupportedConstruct]),
    ("const { owner } = d;", &[UnsupportedConstruct]),
    ("switch (e.code)", &[UnsupportedConstruct]),
    ("(e.code === 1)", &[UnsupportedConstruct]),
    ("throw new Error(", &[UnsupportedConstruct]),
    (".body = 1;", &[UnsupportedConstruct]),
    (".name = 1;", &[UnsupportedConstruct]),
    ("row.seen = 1;", &[UnsupportedConstruct]),
    ("list(row)", &[UnsupportedConstruct]),
    ("obj(row).o", &[OpaqueCall]),
    ("keep(row)()", &[DynamicCall, OpaqueCall]),
];

/// Correct code with a load that the policy does not declare has no proof: the call may return
/// an object that other code changed before. The same code with a declared load is a proof.
/// In TSX that is so too, except for the steps in [`TSX_PRICE`].
#[track_caller]
fn load_proves(helpers: &str, steps: &[&str]) {
    priced(helpers, steps);
    declared_proves(helpers, steps);
    let price = TSX_PRICE
        .iter()
        .find(|(part, _)| steps.iter().any(|step| step.contains(part)));
    let want = price.map_or(PROOF, |(_, causes)| TaskState::Unknown(causes.to_vec()));
    let got = declared("src/a.tsx", helpers, steps);
    assert_eq!(got, want, "declared, TSX: {helpers}{steps:#?}");
}

/// Like [`load_proves`], but TSX knows less about the result of a declared load than
/// TypeScript, so there the proof is lost. The price is named in docs/limits.md.
#[track_caller]
fn load_proves_in_ts(helpers: &str, steps: &[&str]) {
    priced(helpers, steps);
    declared_proves(helpers, steps);
    let got = declared("src/a.tsx", helpers, steps);
    assert!(
        matches!(got, TaskState::Unknown(_)),
        "declared, TSX: {got:?}: {helpers}{steps:#?}"
    );
}

/// Another object was changed or used before the load. An undeclared load may return that very
/// object, so it is Unknown. A declared loader is taken to return a new row at every call, as
/// docs/limits.md says, so TypeScript proves it. In TSX the result is no row, so it is Unknown.
#[track_caller]
fn new_row_in_ts(helpers: &str, steps: &[&str]) {
    unknown(helpers, steps);
    declared_proves(helpers, steps);
    let got = declared("src/a.tsx", helpers, steps);
    assert!(
        matches!(got, TaskState::Unknown(_)),
        "declared, TSX: {got:?}: {helpers}{steps:#?}"
    );
}

/// Like [`new_row_in_ts`], but the declared load has no proof in TypeScript either.
#[track_caller]
fn new_row_lost(causes: &[UnknownCause], helpers: &str, steps: &[&str]) {
    unknown(helpers, steps);
    declared_lost(causes, helpers, steps);
    let got = declared("src/a.tsx", helpers, steps);
    assert!(
        matches!(got, TaskState::Unknown(_)),
        "declared, TSX: {got:?}: {helpers}{steps:#?}"
    );
}

/// The declared half of [`load_proves`] in TypeScript.
#[track_caller]
fn declared_proves(helpers: &str, steps: &[&str]) {
    let got = declared(FILE, helpers, steps);
    assert_eq!(got, PROOF, "declared: {helpers}{steps:#?}");
}

/// Unknown also where the policy declares the load, so the change itself is what counts.
#[track_caller]
fn load_unknown(helpers: &str, steps: &[&str]) {
    unknown(helpers, steps);
    for file in [FILE, "src/a.tsx"] {
        let got = declared(file, helpers, steps);
        assert!(
            matches!(got, TaskState::Unknown(_)),
            "declared, {file}: {got:?}: {helpers}{steps:#?}"
        );
    }
}

/// The check ran, so a change before it gives Unknown and never a finding.
#[track_caller]
fn unknown(helpers: &str, steps: &[&str]) {
    let got = state(helpers, steps);
    assert!(
        matches!(got, TaskState::Unknown(_)),
        "{got:?}: {helpers}{steps:#?}"
    );
}

/// For a row that has another reason to be no proof, so it may be a finding too.
#[track_caller]
fn not_proved(helpers: &str, steps: &[&str]) {
    assert_ne!(state(helpers, steps), PROOF, "{helpers}{steps:#?}");
}

/// A change before the check is Unknown, the same change after the write stays a proof.
#[track_caller]
fn before_is_unknown(helpers: &str, setup: &str, change: &str, [check, write]: [&str; 2]) {
    unknown(helpers, &[setup, change, check, write]);
    proves(helpers, &[setup, check, write, change]);
}

#[test]
fn a_call_given_the_user_or_the_row_before_the_check_is_unknown() {
    before_is_unknown("", "", "track(user);", K);
    before_is_unknown("", ROW, "track(row);", D);
    before_is_unknown("", "", "user.setRole(\"admin\");", K);
    before_is_unknown("", ROW, "row.members.push(\"me\");", D);
    before_is_unknown("", "", "if (v) { track(user); }", K);
}

#[test]
fn a_part_given_away_changes_what_holds_it() {
    before_is_unknown("", ROW, "track(row.members);", D);
    before_is_unknown("", "", "track(user.roles);", K);
}

#[test]
fn a_direct_write_before_the_check_is_unknown() {
    before_is_unknown("", "", "user.role = \"admin\";", K);
    before_is_unknown("", "", "if (v) { user.role = \"admin\"; }", K);
    before_is_unknown("", "", "const u = user; u.role = \"admin\";", K);
    before_is_unknown("", ROW, "row.ownerId = \"me\";", D);
    before_is_unknown("", "", "Object.assign(user, v);", K);
}

#[test]
fn a_holder_or_a_closure_given_away_changes_what_it_holds() {
    before_is_unknown("", "", "const h = { a: user }; track(h);", K);
    before_is_unknown("", "", "track(() => { user.role = \"admin\"; });", K);
    before_is_unknown(
        "",
        "const up = () => { user.role = \"admin\"; };",
        "up();",
        K,
    );
}

#[test]
fn a_store_where_other_code_finds_it_is_given() {
    before_is_unknown("", "", "cache.user = user; refresh();", K);
    before_is_unknown(
        "",
        "",
        "const box = {}; track(box); box.user = user; refresh();",
        K,
    );
    // What an object holds is known for the whole function, not for each point: a box that
    // was given away before the check and gets the user only after the write still counts.
    // That costs a proof, never a finding.
    unknown(
        "",
        &[
            "const box = {}; track(box);",
            K[0],
            K[1],
            "box.user = user;",
        ],
    );
    before_is_unknown("", "const s = session();", "s.user = user; refresh();", K);
}

/// Pins the answer only, see the top of this file.
#[test]
fn a_part_saved_before_its_object_is_given_away_is_unknown() {
    let check = [
        "may(user, f);",
        r#"await run("UPDATE inv SET total = $1 WHERE id = $2", [1, f.id]);"#,
    ];
    let part = "const f = row.folder;";
    unknown("", &[ROW, part, "track(row);", check[0], check[1]]);
    // A part of a row has no proof in any order. The row itself has one, and is Unknown if the
    // part was given away before the check.
    lost(
        &[UnboundResource],
        "",
        &[ROW, part, check[0], check[1], "track(row);"],
    );
    before_is_unknown("", &format!("{ROW} {part}"), "track(f);", D);
}

#[test]
fn the_result_of_an_unknown_call_may_still_be_the_user() {
    before_is_unknown("", "const me = current();", "track(me);", K);
    // Given away after the check, before the write: the check no longer answers for it.
    unknown("", &["const me = current();", K[0], "mystery(me);", K[1]]);
    proves("", &["const me = current();", K[0], K[1], "mystery(me);"]);
    unknown(
        "",
        &["const me = current();", K[0], "mystery({ me });", K[1]],
    );
    // Stored first and given away through the field it was stored under.
    let stored = [
        "const me = current();",
        "row.x = me;",
        K[0],
        "mystery(row.x);",
        K[1],
    ];
    unknown("", &stored);
    unknown(
        "",
        &[
            "const o = {};",
            "o.u = current();",
            K[0],
            "mystery(o.u);",
            K[1],
        ],
    );
}

#[test]
fn a_value_of_the_file_or_a_global_may_hold_the_user() {
    // The narrow form keeps apart only two parameters. Code that was given a value of the
    // file, a global or `arguments` may find the user through it.
    let module = "const st = {};\n";
    unknown(
        module,
        &["st.user = user; st.user.role = \"admin\";", K[0], K[1]],
    );
    unknown(module, &["st.user = user;", "track(st);", K[0], K[1]]);
    before_is_unknown("", "", "track(arguments);", K);
    before_is_unknown("", "", "arguments[0].role = \"admin\";", K);
    before_is_unknown("", "", "cache.user = user; cache.user.role = \"admin\";", K);
    // The global `console` may hold the user too, so a log before the check is Unknown.
    unknown("", &["console.log(v);", K[0], K[1]]);
}

#[test]
fn a_parameter_that_is_called_changes_every_parameter() {
    before_is_unknown("", "", "v();", K);
}

#[test]
fn two_parameters_of_the_handler_are_two_objects() {
    // The narrow form: what the handler does with another parameter does not change the
    // user, and a new key written into the row is what the check answers for.
    proves("", &["v.trim();", K[0], K[1]]);
    proves("", &["track(v);", K[0], K[1]]);
    proves(
        "",
        &["v.trim();", "track(v);", "track(row.name);", K[0], K[1]],
    );
    // A key written into a parameter row before its check: the check reads back the very
    // value that was stored, another parameter, so it answers for that key, as it does for
    // the loaded row of `a_loaded_row_with_its_key_written_stays_a_proof`.
    let by_key = [
        "may(user, row.id);",
        r#"await run("UPDATE inv SET total = $1 WHERE id = $2", [1, row.id]);"#,
    ];
    proves("", &["row.id = v;", by_key[0], by_key[1]]);
    // The stored value itself changed before the check is still a change.
    before_is_unknown("", "row.id = v;", "v.x = 1;", by_key);
    before_is_unknown("", "row.id = v;", "track(v);", by_key);
}

#[test]
fn a_read_is_the_stored_value_only_for_the_same_object_and_field() {
    let by_key = [
        "may(user, row.id);",
        r#"await run("UPDATE inv SET total = $1 WHERE id = $2", [1, row.id]);"#,
    ];
    // The user stored into the row and changed through it.
    unknown(
        "",
        &["row.owner = user;", "row.owner.role = v;", K[0], K[1]],
    );
    // The same where the store may not have run: the read is no single value.
    unknown(
        "",
        &[
            "if (k) { row.owner = user; }",
            "row.owner.role = v;",
            K[0],
            K[1],
        ],
    );
    // A write through a value that may be the row or the user is no store into the row.
    unknown(
        "",
        &[
            "const a = k ? row : user;",
            "a.id = v;",
            by_key[0],
            by_key[1],
        ],
    );
    // A write into the user gives its epoch to the row too, but stores nothing there.
    unknown("", &["user.id = v;", by_key[0], by_key[1]]);
}

/// Pins the answer only, see the top of this file.
#[test]
fn two_parameters_of_a_helper_may_be_one_object() {
    let check = "function check(a, u, id) { track(a); may(u, id); }\n";
    unknown(check, &["check(user, user, k);", K[1]]);
    let twin = "function check(a, u, id) { may(u, id); }\n";
    lost(&[MayMutation], twin, &["check(user, user, k);", K[1]]);
    // A check in a helper has no proof, with the change or without. In the handler it has one.
    before_is_unknown("", "", "track(user);", K);
}

#[test]
fn nothing_given_and_no_write_stays_a_proof() {
    proves("", &K);
    proves(
        "",
        &["track();", "track(\"x\");", "const n = v + 1;", K[0], K[1]],
    );
    // A branch that returns before the check does not reach it.
    proves("", &["if (v) { track(user); return; }", K[0], K[1]]);
}

#[test]
fn a_new_row_before_the_check_stays_a_proof() {
    // The check and the write use the new row.
    proves("", &["track(row);", "row = await find(k);", D[0], D[1]]);
}

#[test]
fn a_loaded_row_with_its_key_written_stays_a_proof() {
    let check = [
        "may(user, d.id);",
        r#"await run("UPDATE inv SET total = $1 WHERE id = $2", [1, d.id]);"#,
    ];
    proves(
        "",
        &["const d = await find(k);", "d.id = v;", check[0], check[1]],
    );
    let row = [
        "may(user, d);",
        r#"await run("UPDATE inv SET total = $1 WHERE id = $2", [1, d.id]);"#,
    ];
    before_is_unknown("", "const d = await find(k);", "track(d);", row);
}

#[test]
fn a_change_in_a_helper_before_the_check_is_unknown() {
    let fix = "function fix(u) { u.role = \"admin\"; }\n";
    before_is_unknown(fix, "", "fix(user);", K);
    let give = "function give(u) { track(u); }\n";
    before_is_unknown(give, "", "give(user);", K);
}

/// Pins the answer only, see the top of this file.
#[test]
fn a_change_in_the_caller_before_a_check_in_a_helper_is_unknown() {
    let check = "function check(u, id) { may(u, id); }\n";
    lost(&[MayMutation], check, &["check(user, k);", K[1]]);
    // A check in a helper has no proof, with the change or without. In the handler it has one.
    before_is_unknown("", "", "track(user);", K);
    unknown(check, &["track(user);", "check(user, k);", K[1]]);
}

/// Pins the answer only, see the top of this file.
#[test]
fn a_change_and_a_check_in_one_helper_is_unknown_and_not_a_finding() {
    let both = "function both(u, id) { track(u); may(u, id); }\n";
    unknown(both, &["both(user, k);", K[1]]);
    let only = "function only(u, id) { may(u, id); }\n";
    lost(&[MayMutation], only, &["only(user, k);", K[1]]);
    // A check in a helper has no proof, with the change or without. In the handler it has one.
    before_is_unknown("", "", "track(user);", K);
}

#[test]
fn a_change_in_a_try_reaches_the_check_after_it() {
    unknown(
        "",
        &["try { track(user); } catch (e) { throw e; }", K[0], K[1]],
    );
    unknown(
        "",
        &["try { user.role = \"admin\"; } catch (e) {}", K[0], K[1]],
    );
}

#[test]
fn a_row_loaded_again_in_each_round_stays_a_proof() {
    let steps = [
        "for (const key of v) {",
        "const d = await find(key);",
        "may(user, d);",
        r#"await run("UPDATE inv SET total = $1 WHERE id = $2", [1, d.id]);"#,
        "track(d);",
        "}",
    ];
    // The price: other code got a row of the round before, although this round loads a new one.
    lost(&[UnboundResource], "", &steps);
    proves("", &[&steps[..4], &steps[5..]].concat());
}

/// Pins the answer only, see the top of this file.
#[test]
fn a_row_kept_from_the_round_before_stays_changed() {
    unknown(
        "",
        &[
            "const box = {};",
            "for (const key of v) {",
            "if (box.last) { may(user, box.last);",
            r#"await run("UPDATE inv SET total = $1 WHERE id = $2", [1, box.last.id]); }"#,
            "const d = await find(key);",
            "track(d);",
            "box.last = d;",
            "}",
        ],
    );
}

#[test]
fn a_write_without_any_check_stays_a_finding() {
    let got = state("", &["user.role = \"admin\";", K[1]]);
    assert!(
        !matches!(got, TaskState::Unknown(_)) && got != PROOF,
        "{got:?}"
    );
}

/// A check of the user against the result `r` of an unknown call, and the write with its id.
const R: [&str; 2] = [
    "may(user, r);",
    r#"await run("UPDATE inv SET total = $1 WHERE id = $2", [1, r.id]);"#,
];
const LOAD: &str = "const r = await v.find(k);";

/// The changes before the check and `r`, then the check and the write.
#[track_caller]
fn loaded(is_proof: bool, helpers: &str, first: &[&str]) {
    let steps = [first, &R].concat();
    if is_proof {
        load_proves(helpers, &steps);
    } else {
        load_unknown(helpers, &steps);
    }
}

/// [`new_row_in_ts`] for the steps before the check of `r` and the write.
#[track_caller]
fn loaded_new(helpers: &str, first: &[&str]) {
    new_row_in_ts(helpers, &[first, &R].concat());
}

/// The twin of a change before the check: the same change after the write stays a proof.
#[track_caller]
fn later(helpers: &str, first: &[&str], change: &str) {
    load_proves(helpers, &[first, &R, &[change]].concat());
}

/// Pins the answer only, see the top of this file.
#[test]
fn a_row_that_an_unknown_call_loaded_stays_a_proof() {
    loaded(true, "", &[LOAD]);
    loaded(true, "", &["const r = await v.find({ where: { id: k } });"]);
    loaded(true, "", &["const p = v.find(k);", "const r = await p;"]);
    // A part of what a load returned has no proof, declared or not.
    let part = [
        "const q = await v.query(\"x\", [k]);",
        "const r = q.rows[0];",
        R[0],
        R[1],
    ];
    priced("", &part);
    declared_lost(&[UnboundResource], "", &part);
    loaded(
        true,
        "",
        &["const r = k ? await v.find(k) : await v.get(k);"],
    );
    // An earlier call that has nothing to do with the load is no change of the row.
    loaded(true, "", &["track(\"x\");", LOAD]);
    loaded(true, "", &["track(row);", LOAD]);
    let get = "async function get(o, i) { return await o.find(i); }\n";
    // This load is asked of a parameter of the helper, which no policy can name.
    priced(get, &["const r = await get(v, k);", R[0], R[1]]);
}

/// Pins the answer only, see the top of this file.
#[test]
fn a_changed_object_that_a_call_hands_back_is_unknown() {
    let grab = "function grab(o, m) { return o.setOwner(m); }\n";
    for call in ["row.setOwner(k)", "grab(row, k)"] {
        let r = format!("const r = {call};");
        // The row is read, checked or written elsewhere in the handler, also later.
        loaded(false, grab, &["const old = row.id;", &r]);
        loaded(false, grab, &["may(user, row);", &r]);
        load_unknown(grab, &[&r, R[0], R[1], "track(row.id);"]);
        // The same object from a declared and from an unknown load.
        let of_loaded = r.replace("row", "d");
        loaded(false, grab, &["const d = await find(k);", &of_loaded]);
        loaded(false, grab, &["const d = await v.find(k);", &of_loaded]);
        // The twins ask an object for the row that nothing here uses.
        let of_other = r.replace("row", "v");
        for steps in [
            &["const old = row.id;", &of_other, R[0], R[1]][..],
            &["may(user, row);", &of_other, R[0], R[1]],
            &[&of_other, R[0], R[1], "track(row.id);"],
        ] {
            // A load inside a helper is asked of a parameter, which no policy can name.
            if call.starts_with("grab") {
                priced(grab, steps);
            } else {
                load_proves(grab, steps);
            }
        }
        let two = ["const d = await find(k);", &of_other, R[0], R[1]];
        if call.starts_with("grab") {
            priced(grab, &two);
        } else {
            load_proves_in_ts(grab, &two);
        }
    }
    // A second call of `v` is a use of `v`, so this twin has another load.
    loaded(
        true,
        "",
        &["const d = await v.find(k);", "const r = session(1);"],
    );
    loaded(false, "", &["const r = user.promote();"]);
    priced("", &["const r = v.promote();", R[0], R[1]]);
    loaded(false, grab, &["const r = grab(user, k);"]);
    priced(grab, &["const r = grab(v, k);", R[0], R[1]]);
    let give = "function give(o) { return track(o); }\n";
    loaded(false, "", &["const old = row.id;", "const r = track(row);"]);
    loaded(
        false,
        give,
        &["const old = row.id;", "const r = give(row);"],
    );
    // Nothing was given to anyone here.
    for (helpers, r) in [("", "const r = track(1);"), (give, "const r = give(1);")] {
        lost(
            &[UnboundResource],
            helpers,
            &["const old = row.id;", r, R[0], R[1]],
        );
    }
    // Read only in a helper.
    let look = "function look(o) { return o.id; }\n";
    loaded(false, look, &["look(row);", "const r = row.setOwner(k);"]);
    loaded(true, look, &["look(row);", "const r = v.setOwner(k);"]);
}

#[test]
fn a_change_after_the_load_counts() {
    let touch = "function touch(o, x) { o.touch(x); }\n";
    loaded(false, "", &[LOAD, "r.ownerId = \"me\";"]);
    loaded(false, "", &[LOAD, "v.touch(r);"]);
    loaded(false, touch, &[LOAD, "touch(v, r);"]);
    loaded(
        false,
        "",
        &["let r = await v.find(k);", "if (k) { r.ownerId = \"me\"; }"],
    );
    loaded(
        false,
        "",
        &["let r = await v.find(k);", "if (k) { track(r); }"],
    );
    let change = "if (k) { r.ownerId = \"me\"; }";
    later("", &[LOAD], "r.ownerId = \"me\";");
    later("", &[LOAD], "v.touch(r);");
    later(touch, &[LOAD], "touch(v, r);");
    later("", &["let r = await v.find(k);"], change);
    later("", &["let r = await v.find(k);"], "if (k) { track(r); }");
    // The excuse belongs to the call, not to its await.
    loaded(
        false,
        "",
        &["const p = v.find(k);", "track(v);", "const r = await p;"],
    );
    later(
        "",
        &["const p = v.find(k);", "const r = await p;"],
        "track(v);",
    );
    // The list pattern has no proof in either order, so the same change is shown without it.
    loaded(
        false,
        "",
        &["const [a, r] = await v.pair(k);", "a.ownerId = \"me\";"],
    );
    let pair = [
        "const q = await v.pair(k);",
        "const a = q.a;",
        "const r = q.r;",
    ];
    // With a declared load this is the known limit of
    // `two_parts_of_one_declared_result_are_a_known_limit`.
    let change = "a.ownerId = \"me\";";
    new_row_lost(&[UnboundResource], "", &[&pair[..], &[change], &R].concat());
    let after = [&pair[..], &R, &[change]].concat();
    priced("", &after);
    declared_lost(&[UnboundResource], "", &after);
    // Two names that meet again.
    loaded(
        false,
        "",
        &["let w = row;", "track(w);", LOAD, "w = r;", "track(w);"],
    );
    later("", &["let w = row;", "track(w);", LOAD], "w = r; track(w);");
}

#[test]
fn a_change_before_the_load_that_it_may_return_is_unknown() {
    // A direct write, however it is made.
    for change in [
        "row.ownerId = \"me\";",
        "row[k] = \"me\";",
        "Object.assign(row, { ownerId: \"me\" });",
        "Reflect.set(row, \"ownerId\", \"me\");",
        "Object.defineProperty(row, \"ownerId\", { value: \"me\" });",
        "delete row.ownerId;",
        "row.members.push(\"me\");",
        "track(() => { row.ownerId = \"me\"; });",
        "const fix = () => { row.ownerId = \"me\"; }; fix();",
        "await v.tx(async () => { row.ownerId = \"me\"; return row; });",
    ] {
        // A plain write into the object itself is no change of the new row of a declared loader.
        let judge: fn(&str, &[&str]) = if change.starts_with("row") {
            loaded_new
        } else {
            |helpers, first| loaded(false, helpers, first)
        };
        judge("", &[change, LOAD]);
        // `delete` and a function given to an unknown call have no proof in either order, so
        // these two rows show nothing about the load.
        if change.starts_with("delete") {
            load_unknown("", &[LOAD, R[0], R[1], change]);
            continue;
        }
        if change.starts_with("await v.tx") {
            new_row_in_ts("", &[LOAD, R[0], R[1], change]);
            continue;
        }
        // The key, or a method of a global object, is a use of what `v.find(k)` was given.
        // With a load that was given nothing, the order alone decides.
        let load = "const r = session(1);";
        judge("", &[change, load]);
        priced("", &[load, R[0], R[1], change]);
        declared_proves("", &[load, R[0], R[1], change]);
    }
    let fix = "function fix(o) { o.ownerId = \"me\"; }\n";
    loaded_new(fix, &["fix(row);", LOAD]);
    later(fix, &[LOAD], "fix(row);");
    // A call given a checked or loaded row, or what holds, is a part of or may be one.
    for change in [
        "track(d);",
        "const box = { d }; track(box);",
        "const { owner } = d; track(owner);",
        "const x = k ? d : row; track(x);",
        "track(() => d);",
    ] {
        let first = ["const d = await find(k);", change, LOAD];
        let after = ["const d = await find(k);", LOAD, R[0], R[1], change];
        if change.starts_with("const x") {
            loaded(false, "", &first);
        } else {
            // The price: other code got a loaded row before the check.
            new_row_lost(&[UnboundResource], "", &[&first[..], &R].concat());
        }
        if change.starts_with("const box") || change.starts_with("const {") {
            load_proves("", &after);
        } else {
            load_proves_in_ts("", &after);
        }
    }
    // The same object in both calls, or one that the receiver knows.
    let again = "async function again(o, x) { return await o.reload(x); }\n";
    loaded_new("", &["track(row);", "const r = await v.reload(row);"]);
    loaded(
        false,
        again,
        &["track(row);", "const r = await again(v, row);"],
    );
    unknown("", &["await v.attach(row);", LOAD, R[0], R[1]]);
    later("", &["const r = await v.reload(row);"], "track(row);");
    priced(
        again,
        &["const r = await again(v, row);", R[0], R[1], "track(row);"],
    );
    later("", &[LOAD], "await v.attach(row);");
    let give = "function give(o, x) { o.setOwner(x); }\n";
    let row = "const a = await v.find(\"1\");";
    for (helpers, change) in [("", "row.setOwner(a);"), (give, "give(row, a);")] {
        let steps = [row, change, LOAD, R[0], R[1]];
        new_row_lost(&[UnboundResource], helpers, &steps);
    }
    later("", &[row, LOAD], "row.setOwner(a);");
    load_proves_in_ts(give, &[row, LOAD, R[0], R[1], "give(row, a);"]);
    // A row that was only loaded was never changed.
    loaded(true, "", &[row, "const r = await v.find(\"2\");"]);
}

/// Pins the answer only, see the top of this file.
#[test]
fn an_object_changed_in_the_round_before_stays_changed() {
    let round = |load: &str, last: &str| {
        let head = format!("for (const i of k) {{ const r = {load};");
        let tail = format!("{last} }}");
        state("", &[&head, R[0], R[1], &tail])
    };
    for load in ["await v.find(i)", "v.get(i)", "track(i)"] {
        for last in ["r.ownerId = \"me\";", "track(r);"] {
            let got = round(load, last);
            assert!(
                matches!(got, TaskState::Unknown(_)),
                "{got:?} {load} {last}"
            );
        }
    }
    assert_eq!(round("await find(i)", ""), PROOF);
    // The price: other code got the row of the round before.
    let unbound = TaskState::Unknown(vec![UnboundResource]);
    assert_eq!(round("await find(i)", "track(r);"), unbound);
    let me = ["for (const i of k) { const me = current();", K[0], K[1]];
    unknown(
        "",
        &[me[0], "may(user, i);", K[1], "me.role = \"admin\"; }"],
    );
}

#[test]
fn a_closure_that_a_helper_made_changes_nothing_until_it_may_run() {
    let make = "function make(u) { return () => { u.role = \"admin\"; }; }\n";
    let made = "const f = make(user);";
    proves(make, &[made, K[0], K[1]]);
    unknown(make, &[made, "f();", K[0], K[1]]);
    unknown(make, &[made, "track(f);", K[0], K[1]]);
    let put = "function put(o, u) { o.f = () => { u.role = \"admin\"; }; }\n";
    unknown(put, &["const o = {}; put(o, user); track(o);", K[0], K[1]]);
    // An object that the helper or the closure got itself may be the user too.
    let own = "function own() { current().role = \"admin\"; }\n";
    before_is_unknown(own, "", "own();", K);
    before_is_unknown("", "", "track(() => { current().role = \"admin\"; });", K);
}

/// Pins the answer only, see the top of this file.
#[test]
fn a_key_that_is_only_compared_may_have_been_given_to_the_load() {
    let write = r#"await run("UPDATE inv SET total = $1 WHERE id = $2", [1, k]);"#;
    let compared = [LOAD, "same(r.id, k);", "may(user, r);", write];
    // The price: a second check stands between the load and the write. Without it the declared
    // load has a proof.
    lost(&[MayMutation], "", &compared);
    declared_lost(&[MayMutation], "", &compared);
    let changed = [&["k.x = 1;"], &compared[..]].concat();
    new_row_lost(&[MayMutation], "", &changed);
    declared_proves("", &[LOAD, "may(user, r);", write]);
    // The principal side stays strict, by any name and in a helper.
    not_proved(
        "",
        &[
            "user.id = v.id;",
            "same(user.id, v.id);",
            "may(v, k);",
            write,
        ],
    );
    not_proved("", &["track(user);", "same(user, v);", "may(v, k);", write]);
    let chk = "function chk(p, o) { track(p); same(p, o); }\n";
    not_proved(chk, &["chk(user, v);", "may(v, k);", write]);
    // A field of a row is no plain key.
    load_unknown(
        "",
        &[
            "const old = row.id;",
            "may(user, old);",
            "v.set(row, k);",
            "same(row.id, k);",
            write,
        ],
    );
}

#[test]
fn every_check_has_to_hold_without_the_changed_values() {
    unknown("", &["track(user);", K[0], K[0], K[1]]);
    proves("", &[K[0], K[1], "track(user);", K[0]]);
    let check = "function check(u, i) { may(u, i); }\n";
    unknown(check, &["track(user);", "check(user, k);", K[0], K[1]]);
}

#[test]
fn an_awaited_check_is_treated_the_same() {
    for [check, write] in [K, D] {
        let check = format!("await waitM{}", &check[1..]);
        for change in [
            "track(user);",
            "user.role = \"admin\";",
            "if (v) { track(user); }",
        ] {
            // With [`K`] the loaded row is not used.
            before_is_unknown("", ROW, change, [&check, write]);
        }
    }
}

/// Without types a value that a call was given may be an object that it kept. A field of
/// `params` or `query` of the request, or a literal, is evidence for a plain key.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_second_load_through_one_receiver_needs_a_plain_key() {
    // A declared loader is taken to return a new row, also where it was given an object before.
    for first in ["const w = await v.find(row);", "await v.attach(row);"] {
        unknown("", &[first, LOAD, R[0], R[1]]);
    }
    for key in ["row.params.id", "row.query.id", "\"1\""] {
        loaded(
            true,
            "",
            &[&format!("const w = await v.find({key});"), LOAD],
        );
    }
    // Not where this file put another value there, or for any other field.
    loaded_new("", &["const w = await v.find(row.body.id);", LOAD]);
    loaded_new(
        "",
        &[
            "row.params.id = k;",
            "const w = await v.find(row.params.id);",
            LOAD,
        ],
    );
}

/// An object that is used only as a receiver may change itself and return itself. It looks
/// like an ordinary load, which no policy declares.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_receiver_that_may_change_and_return_itself_is_unknown() {
    priced("", &["const r = row.setOwner(k);", R[0], R[1]]);
}

/// A merged value counts as changed if one path changed what it is there. A gift on the path
/// where it is another object changes nothing.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_merged_value_is_judged_on_each_path() {
    let merged = |then: &str, otherwise: &str| {
        let branch = format!("{ROW} let r = row; if (v) {{ {then} }} else {{ {otherwise} }}");
        state("", &[&branch, R[0], R[1]])
    };
    let load = "r = await find(1);";
    for (then, otherwise) in [
        ("track(row);", load),
        ("track(r);", load),
        ("row.ownerId = \"me\";", load),
        (&format!("{load} track(r);"), ""),
        (&format!("{load} r.ownerId = \"me\";"), ""),
    ] {
        let got = merged(then, otherwise);
        assert!(matches!(got, TaskState::Unknown(_)), "{got:?} {then}");
    }
    assert_eq!(merged("", load), PROOF);
    assert_eq!(merged(&format!("track(k); {load}"), ""), PROOF);
    for change in ["track(row);", "track(r);", "r.ownerId = \"me\";"] {
        let branch = format!("let r = row; if (v) {{ {load} }} {change}");
        unknown("", &[&branch, R[0], R[1]]);
    }
}

/// Each change comes to a merged value through one of the values that were merged. The
/// check of the merged value is Unknown, and the same change after the write stays a proof.
#[test]
fn a_change_of_one_input_before_the_merge_reaches_every_kind_of_check() {
    let merge = |then: &str| {
        format!(
            "const a = await find(1); const b = await find(2); let r = a; \
             if (v) {{ {then} r = b; }}"
        )
    };
    let given = "track(b);";
    let written = "b.ownerId = \"me\";";
    for (check, delayed) in [
        ("may(user, r);", false),
        (
            "for (;;) { try { may(user, r); break; } catch (e) {} }",
            false,
        ),
        ("await waitMay(user, r);", true),
        ("const p = waitMay(user, r); await p;", true),
        (
            "for (;;) { try { await waitMay(user, r); break; } catch (e) {} }",
            true,
        ),
    ] {
        unknown("", &[&merge(written), check, R[1]]);
        // A delayed check of a row that other code has is no proof for a reason of its own.
        if delayed {
            not_proved("", &[&merge(given), check, R[1]]);
        } else {
            unknown("", &[&merge(given), check, R[1]]);
        }
        for change in [given, written] {
            let on_one_path = format!("if (k) {{ {change} }}");
            if delayed && change == given {
                not_proved("", &[&merge(""), &on_one_path, check, R[1]]);
            } else {
                unknown("", &[&merge(""), &on_one_path, check, R[1]]);
            }
            proves("", &[&merge(""), check, R[1], change]);
        }
    }
}

/// The change comes after the merge, through the name of an input or a third name of it.
#[test]
fn a_change_after_the_merge_through_another_name_reaches_the_merged_value() {
    let merge = "const a = await find(1); const b = await find(2); let r = a; if (v) { r = b; }";
    let third = "let third = b; if (k) { third = a; }";
    for change in [
        "track(b);",
        "b.ownerId = \"me\";",
        "track(third);",
        "third.ownerId = \"me\";",
    ] {
        for check in ["may(user, r);", "const p = waitMay(user, r); await p;"] {
            unknown("", &[merge, third, change, check, R[1]]);
            proves("", &[merge, third, check, R[1], change]);
        }
    }
    let kept = "const box = {}; box.kept = b;";
    for change in [
        "track(box);",
        "track(box.kept);",
        "box.kept.ownerId = \"me\";",
    ] {
        // The box is filled before the merge, or after it.
        for setup in [
            merge.replace("let r = a;", &format!("{kept} let r = a;")),
            format!("{merge} {kept}"),
        ] {
            unknown("", &[&setup, change, R[0], R[1]]);
            proves("", &[&setup, R[0], R[1], change]);
        }
    }
    // The same for the parameters of the handler.
    let merge = "row = await find(k); let r = row; if (v) { r = await find(1); } \
                 const box = { kept: row };";
    for change in ["track(row);", "track(box.kept);", "row.ownerId = \"me\";"] {
        unknown("", &[merge, change, R[0], R[1]]);
        proves("", &[merge, R[0], R[1], change]);
    }
}

/// The merge is at the head of a loop, and the body changes what comes round again. The
/// changed row has no other name there when the next round loads a new one into `d`.
#[test]
fn a_change_in_the_body_reaches_the_merge_at_the_head_of_the_loop() {
    let round = |change: &str| {
        [
            format!("{ROW} let r = row; for (const key of v) {{ const d = await find(key);"),
            R[0].to_owned(),
            R[1].to_owned(),
            format!("{change} r = d; }}"),
        ]
    };
    for change in ["track(d);", "d.ownerId = \"me\";", "if (k) { track(d); }"] {
        let steps = round(change);
        unknown("", &steps.each_ref().map(String::as_str));
    }
    proves("", &round("").each_ref().map(String::as_str));
    let own = |change: &str| format!("{change} }}");
    let head = "row = await find(k); let r = row; for (const key of v) {";
    for change in ["track(r);", "track(row);", "r.ownerId = \"me\";"] {
        unknown("", &[head, R[0], R[1], &own(change)]);
    }
    proves("", &[head, R[0], R[1], &own("")]);
}

/// Giving an object away gives away everything that is found through it, whatever name the
/// check uses for a part of it. The same change after the write stays a proof.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_change_through_a_holder_reaches_the_checked_value_under_every_name() {
    let rows = "const a = await find(1); const b = await find(2);";
    let merge = "let r = a; if (v) { r = b; }";
    let kept = "const box = {}; box.kept = b;";
    let nested = "const box = {}; const o = {}; o.kept = b; box.o = o;";
    let helpers = "function give(o) { track(o); }\n\
                   function keep(o, x) { o.kept = x; track(o); }\n\
                   function fill(o) { o.ownerId = 1; }\n\
                   function same_(o) { return o; }\n";
    let cases: [(&[&str], &[&str]); 9] = [
        (
            &[rows, merge],
            &[
                "track({ b });",
                "track([b]);",
                "track({ x: { y: b } });",
                "track(() => { b.ownerId = \"me\"; });",
                "track(() => b);",
                "track(...[b]);",
                "v.save(b);",
                "b.reload();",
                "new Repo(b);",
                "track({ b: b.owner });",
                "give(b);",
                "keep(k, b);",
                "fill(b);",
            ],
        ),
        (
            &[rows, kept, merge],
            &["track({ box });", "track([box]);", "track(box);"],
        ),
        (
            &[rows, "const list = [b];", merge],
            &[
                "track(list);",
                "track(list[0]);",
                "list[0].ownerId = \"me\";",
                "for (const x of list) { track(x); }",
            ],
        ),
        (
            &[rows, nested, merge],
            &[
                "track(box);",
                "track(box.o);",
                "track(box.o.kept);",
                "track({ x: box.o });",
                "box.o.kept.ownerId = \"me\";",
                "const q = box.o; q.kept.ownerId = \"me\";",
            ],
        ),
        (
            &[
                rows,
                kept,
                "let s = a; if (k) { s = b; } let r = s; if (v) { r = await find(3); }",
            ],
            &["track(box);", "track(s);", "s.ownerId = \"me\";"],
        ),
        (
            &[rows, merge, "const box = {}; box.kept = r;"],
            &["track(box);", "track(b);", "box.kept.ownerId = \"me\";"],
        ),
        (
            &[rows, kept, "const r = b.owner;"],
            &[
                "track(box);",
                "track(b);",
                "track(box.kept.owner);",
                "b.owner.ownerId = \"me\";",
                "box.kept.owner.ownerId = \"me\";",
                "const q = box.kept; q.owner.ownerId = \"me\";",
                "const q = box.kept.owner; q.ownerId = \"me\";",
            ],
        ),
        (
            &[
                rows,
                kept,
                "let q = a; if (v) { q = b; } const r = q.owner;",
            ],
            &["track(box);", "track(b);", "track(b.owner);"],
        ),
        (
            &[rows, "let r = a; if (v) { r = same_(b); }"],
            &["track(b);", "b.ownerId = \"me\";"],
        ),
    ];
    for (setup, changes) in cases {
        let setup = setup.join(" ");
        // A part of a row, a row merged twice and what a helper returned have no proof.
        let is_lost = [".owner;", "let s = a;", "same_("]
            .iter()
            .any(|of| setup.contains(of));
        for &change in changes {
            unknown(helpers, &[&setup, change, R[0], R[1]]);
            let after = [&setup, R[0], R[1], change];
            if is_lost {
                lost(&[UnboundResource], helpers, &after);
            } else {
                proves(helpers, &after);
            }
        }
    }
    // An object that holds none of the rows changes none of them, and neither does a box
    // that gets another row.
    let setup = [rows, "const c = { id: 4 }; const box = { c };", merge].join(" ");
    for change in ["track(box);", "track(c);", "track(k);"] {
        proves(helpers, &[&setup, change, R[0], R[1]]);
    }
    // The price of a field write to an object that was put into another one.
    let written = [&setup, "c.id = 5;", R[0], R[1]];
    lost(&[UnboundResource], helpers, &written);
    proves(
        helpers,
        &[&[rows, kept, merge].join(" "), "box.kept = a;", R[0], R[1]],
    );
}

/// The check of `x` and the write with its id, for a value with any name.
fn check_of(x: &str) -> String {
    format!(
        "may(user, {x}); {}",
        R[1].replace("r.id", &format!("{x}.id"))
    )
}

const HOLDERS: &str = "function same_(o) { return o; }\nfunction put(o, x) { o.kept = x; }\n";

/// The row `d` is changed at the end of a round, where `CHANGE` stands, and a later round
/// checks it under the name that was kept for it. Without the change half of them are proofs. A row
/// that was kept in an object, a list or beside a new object has none.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_row_changed_in_one_round_stays_changed_under_the_name_kept_for_the_next() {
    let last = check_of("box.last");
    let load = "const d = await find(key);";
    let merge = "let r = await find(3); if (k) { r = d; }";
    let rounds = [
        format!(
            "const box = {{}}; for (const key of v) {{ if (box.last) {{ {last} }} {load} \
             {merge} box.last = r; CHANGE }}"
        ),
        format!(
            "const box = {{}}; for (const key of v) {{ if (box.last) {{ {last} }} {load} \
             box.last = d; CHANGE }}"
        ),
        format!(
            "let last = []; for (const key of v) {{ if (last[0]) {{ {} }} {load} \
             last = [d]; CHANGE }}",
            check_of("last[0]")
        ),
        format!(
            "let last = await find(1); for (const key of v) {{ {} {load} {merge} \
             last = r; CHANGE }}",
            check_of("last")
        ),
        // Two rounds later.
        format!(
            "let p = await find(1); let q = await find(1); for (const key of v) {{ {} \
             {load} p = q; q = d; CHANGE }}",
            check_of("p")
        ),
        format!(
            "const box = {{}}; for (const key of v) {{ if (box.prev) {{ {} }} {load} \
             box.prev = box.last; box.last = d; const t = {{ d }}; if (row) {{ CHANGE }} }}",
            check_of("box.prev")
        ),
        // One row for all rounds.
        format!(
            "const d = await find(1); for (const key of v) {{ const t = {{ d }}; {} CHANGE }}",
            check_of("d")
        ),
        format!(
            "const a = await find(1); const d = await find(2); for (const key of v) {{ {} \
             let r = a; if (k) {{ r = d; }} const t = r; CHANGE }}",
            check_of("d")
        ),
        // One promise, awaited in each round, or twice in one round.
        format!(
            "const p = find(1); for (const key of v) {{ const d = await p; {} CHANGE }}",
            check_of("d")
        ),
        format!(
            "for (const key of v) {{ const p = find(key); const d = await p; {} CHANGE \
             const e = await p; {} }}",
            check_of("d"),
            check_of("e")
        ),
    ];
    let mut proofs = 0;
    for round in &rounds {
        let unchanged = round.replace("CHANGE", "");
        if ["box.last = ", "last[0]"]
            .iter()
            .any(|of| round.contains(of))
        {
            lost(&[MayMutation], HOLDERS, &[&unchanged]);
        } else if round.contains("const t = { d }") {
            lost(&[UnboundResource], HOLDERS, &[&unchanged]);
        } else {
            proves(HOLDERS, &[&unchanged]);
            proofs += 1;
        }
        for change in [
            "track(d);",
            "d.ownerId = \"me\";",
            "track({ d });",
            "track({ id: d.id });",
        ] {
            unknown(HOLDERS, &[&round.replace("CHANGE", change)]);
        }
        if round.contains("const t") {
            for change in ["track(t);", "t.d.ownerId = \"me\";"] {
                unknown(HOLDERS, &[&round.replace("CHANGE", change)]);
            }
        }
    }
    assert_eq!(proofs, 5);
    // A write to the object around the row does not change the row, and adds no other cause.
    for (round, cause) in rounds[5..=6].iter().zip([MayMutation, UnboundResource]) {
        let written = round.replace("CHANGE", "t.ownerId = \"me\";");
        lost(&[cause], HOLDERS, &[&written]);
    }
    // The next round loads a new row, whatever happened to the old one.
    for change in [
        "track(d);",
        "d.ownerId = \"me\";",
        "track({ d });",
        "track(t);",
        "t.d.ownerId = \"me\";",
    ] {
        let check = check_of("d");
        let round =
            format!("for (const key of v) {{ {load} const t = {{ d }}; {check} {change} }}");
        lost(&[UnboundResource], HOLDERS, &[&round]);
    }
}

/// The checked value is read out of a list, a pattern, a box or a helper that returns it. None of
/// these has a proof, in any order. The row by its own name has one.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_change_of_a_row_reaches_what_was_read_or_returned_from_it() {
    let rows = "const a = await find(1); const b = await find(2);";
    let written = "b.ownerId = \"me\";";
    let given = ["track(b);", "track({ b });", "track([b]);"];
    // What stands before the change, what stands after it, and the checked value.
    for (before, after, x, cause) in [
        (
            "const list = [a, b];",
            "const r = list[1];",
            "r",
            UnboundResource,
        ),
        ("const box = {}; box.b = b;", "", "box.b", MayMutation),
        (
            "const box = {}; box.b = b; const o = { box };",
            "",
            "o.box.b",
            MayMutation,
        ),
        ("const r = same_(b);", "", "r", UnboundResource),
        ("const r = same_(b).owner;", "", "r", UnboundResource),
    ] {
        let check = check_of(x);
        let cause = &[cause];
        lost(cause, HOLDERS, &[rows, before, after, &check]);
        for change in given.into_iter().chain([written]) {
            unknown(HOLDERS, &[rows, before, change, after, &check]);
            lost(cause, HOLDERS, &[rows, before, after, &check, change]);
        }
    }
    let check = check_of("b");
    for change in given.into_iter().chain([written]) {
        unknown(HOLDERS, &[rows, change, &check]);
        proves(HOLDERS, &[rows, &check, change]);
    }
    // The owner is another object: a gift of the row reaches it. A write to the row does not, but
    // a part of a row has no proof.
    let owner = "const { owner: r } = b;";
    for change in given {
        unknown(HOLDERS, &[rows, change, owner, R[0], R[1]]);
        unknown(HOLDERS, &[rows, owner, change, R[0], R[1]]);
    }
    lost(
        &[UnboundResource],
        HOLDERS,
        &[rows, written, owner, R[0], R[1]],
    );
    lost(
        &[UnboundResource],
        HOLDERS,
        &[rows, owner, written, R[0], R[1]],
    );
}

/// Known limits: here the check makes no proof although nothing changes the row. A copy of the
/// row is such a case too. Without the copy the row has a proof.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_row_that_a_helper_or_an_unknown_call_stored_is_a_known_limit() {
    let rows = "const a = await find(1); const b = await find(2);";
    for (setup, x) in [
        ("const box = {}; put(box, b);", "box.kept"),
        ("put(a, b);", "a.kept"),
        ("const p = Promise.resolve(b); const r = await p;", "r"),
    ] {
        unknown(HOLDERS, &[rows, setup, &check_of(x)]);
    }
    let copied = [rows, "const box = { ...b };", &check_of("b")];
    lost(&[UnboundResource], HOLDERS, &copied);
    proves(HOLDERS, &[rows, &check_of("b")]);
    for (name, store) in [
        ("box.last", "box.last = same_(d);"),
        ("box.kept", "put(box, d);"),
        ("box.last", "box.last = v.wrap(d);"),
    ] {
        let round = format!(
            "const box = {{}}; for (const key of v) {{ if ({name}) {{ {} }} \
             const d = await find(key); {store} }}",
            check_of(name)
        );
        unknown(HOLDERS, &[&round]);
    }
}

/// A closure that other code got before the row was loaded may change the row. It finds the
/// row in the object that both know. A row that is checked inside an object has no proof, also
/// without the closure. By its own name it has one.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_closure_given_away_before_the_load_may_change_the_loaded_row() {
    let give = "track(() => { box.row.ownerId = 1; });";
    let load = "box.row = await find(k);";
    let [check, write] = [
        R[0].replace("r)", "box.row)"),
        R[1].replace("r.id", "box.row.id"),
    ];
    for run in ["refresh();", "await pause();"] {
        unknown("", &["const box = {};", give, load, run, &check, &write]);
        lost(
            &[MayMutation],
            "",
            &["const box = {};", load, run, &check, &write],
        );
        lost(
            &[MayMutation],
            "",
            &["const box = {};", load, run, &check, &write, give],
        );
    }
    let kept = give.replace("track(", "const f = (");
    lost(
        &[MayMutation],
        "",
        &["const box = {};", &kept, load, &check, &write],
    );
    proves("", &[LOAD_R, "refresh();", R[0], R[1], give]);
    // The price: the object that the closure changes is known to be another one here.
    let other = "const o = await find(1); track(() => { o.ownerId = \"me\"; });";
    unknown("", &[other, LOAD_R, "refresh();", R[0], R[1]]);
}

/// A name that a closure captures and that gets its value later is not modeled. These rows
/// say nothing about the closure. The day the name is modeled, the rows without a call turn
/// red, and then the rows with a call are needed.
#[test]
fn a_captured_name_that_is_assigned_later_is_not_modeled() {
    let writes = "() => { r.ownerId = \"me\"; }";
    let helpers = "function give(f) { track(f); }\nfunction hook(o, f) { o.onChange = f; }\n";
    let load = "r = await find(k);";
    for (before, after) in [
        ("track(CLOSURE);", "refresh();"),
        ("track(CLOSURE);", "await pause();"),
        ("row.onChange = CLOSURE;", "refresh();"),
        ("const f = CLOSURE; if (k) { track(f); }", "refresh();"),
        ("const box = { f: CLOSURE };", "track(box);"),
        ("const box = { f: CLOSURE };", "row.box = box; refresh();"),
        ("const f = CLOSURE;", "track(f);"),
        ("const f = CLOSURE;", "give(f);"),
        ("give(CLOSURE);", "refresh();"),
        ("hook(row, CLOSURE);", "refresh();"),
        ("const box = {}; hook(box, CLOSURE);", "track(box);"),
        (
            "const f = CLOSURE;",
            "const s = r; if (v) { refresh(); } track(f); r = s;",
        ),
    ] {
        let before = before.replace("CLOSURE", writes);
        unknown(helpers, &["let r;", &before, load, after, R[0], R[1]]);
    }
    // Every way to give it away, every call after the load, both loaders, and a promise from
    // before the load that is awaited after it.
    for load in ["r = await find(k);", "r = await v.find(k);"] {
        for give in [
            "track(CLOSURE);",
            "row.onChange = CLOSURE;",
            "const box = { f: CLOSURE }; track(box);",
            "const box = {}; hook(box, CLOSURE); track(box);",
            "const f = CLOSURE; if (k) { track(f); }",
        ] {
            let give = give.replace("CLOSURE", writes);
            for run in ["refresh();", "await pause();", "if (v) { refresh(); }"] {
                unknown(helpers, &["let r;", &give, load, run, R[0], R[1]]);
            }
            let start = "let r; const p = pause();";
            unknown(helpers, &[start, &give, load, "await p;", R[0], R[1]]);
        }
    }
    // Given away in one round on one path, and the name of the closure is new in the next.
    for give in [
        "track(f);",
        "if (row) { track(f); }",
        "if (row) { give(f); }",
    ] {
        let body = format!(
            "let r; for (const key of v) {{ r = await find(key); refresh(); {} {} \
             const f = {writes}; {give} }}",
            R[0], R[1]
        );
        unknown(helpers, &[&body]);
    }
    let kept = format!("const f = {writes};");
    not_modeled(state("", &["let r;", &kept, load, R[0], R[1]]));
    proves("", &["let r;", load, "refresh();", R[0], R[1]]);

    // Python does not model a function that writes to a captured row at all.
    let change = ["def change():", "    r.owner_id = \"me\""];
    let [load, check, write] = PY;
    for run in ["refresh()", "await pause()"] {
        let given = [
            &["r = None"][..],
            &change[..],
            &["track(change)", load, run, check, write],
        ];
        let got = python(&given.concat());
        assert!(matches!(got, TaskState::Unknown(_)), "{got:?} {run}");
        assert_eq!(python(&["r = None", load, run, check, write]), PROOF);
    }
    not_modeled(python(
        &[&[load][..], &change[..], &[check, write]].concat(),
    ));
}

#[track_caller]
fn not_modeled(got: TaskState) {
    assert!(
        matches!(&got, TaskState::Unknown(causes) if causes.contains(&UnsupportedConstruct)),
        "{got:?}"
    );
}

/// The same in a loop: the row of the round before is checked under another name.
#[test]
fn a_closure_given_away_in_one_round_may_change_the_row_of_the_next() {
    let round = |give: &str| {
        let last = check_of("last");
        let head = format!("let r; let last = await find(1); {give} for (const key of v) {{");
        state(
            "",
            &[
                &head,
                "r = await find(key); refresh();",
                &last,
                "last = r; }",
            ],
        )
    };
    let got = round("track(() => { r.ownerId = \"me\"; });");
    assert!(matches!(got, TaskState::Unknown(_)), "{got:?}");
    assert_eq!(round(""), PROOF);
}

const LOAD_R: &str = "const r = await find(k);";
/// The load, the check and the write in Python.
const PY: [&str; 3] = [
    "r = await find(k)",
    "may(user, r)",
    "await run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, r.id])",
];

/// The check returns the object that it is about. A change of what it was given is a change
/// of what it checked.
///
/// No write by the result of such a check has a proof, see [`no_form_of_a_returning_check_proves`].
/// So the rows here and in the next tests do not show that the change alone costs it. They say
/// that none of these programs is a proof, and why the correct ones are none.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_change_before_a_check_that_returns_the_row_is_unknown() {
    let own = "const ok = checked(user, row);";
    let write = R[1].replace("r.id", "ok.id");
    for change in [
        "row.ownerId = user.id;",
        "track(row);",
        "if (v) { track({ row }); }",
        "user.role = \"admin\";",
        "track(user);",
    ] {
        unknown("", &[change, own, &write]);
        lost(&[GuardActionMismatch], "", &[own, &write, change]);
    }
    let unknown_call = [GuardActionMismatch, OpaqueCall];
    lost(&unknown_call, "", &["track(k);", own, &write]);
    let by_key = "const ok = checked(user, k);";
    lost(&unknown_call, "", &["track(row);", by_key, &write]);
    unknown("", &["track(k);", by_key, &write]);
    let by_loaded = "const ok = checked(user, r);";
    for change in ["r.ownerId = \"me\";", "track(r);"] {
        unknown("", &[LOAD_R, change, by_loaded, &write]);
        lost(
            &[GuardActionMismatch],
            "",
            &[LOAD_R, by_loaded, &write, change],
        );
    }
}

/// A guard that returns the row it checked gives no proof in this version, however the row was
/// loaded, whether the policy binds the second argument or the check has none, and however the
/// result is written. The last row is the control: a check that throws, for the same loaded row.
#[test]
fn no_form_of_a_returning_check_proves() {
    let bound = |file: &str| {
        let returns = r#"args = ["arg:0", "ret"]"#;
        let policy = policy_of("param:0", file);
        assert!(policy.contains(returns));
        policy.replace(
            &format!("pred = \"May\", {returns}"),
            r#"pred = "Gave", args = ["arg:0", "arg:1", "ret"]"#,
        ) + "[[implies]]\nfrom = \"Gave(p,q,r)\"\nto = \"Allowed(p,'edit',r)\"\n"
    };
    let write = "await run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, ID])";
    let answer = |file: &str, is_bound: bool, steps: &[&str]| {
        let source = if file.ends_with(".py") {
            let body: String = steps.iter().map(|step| format!("    {step}\n")).collect();
            format!(
                "from acl import may, checked\nfrom store import run, find, save\n\
                 async def pay(user, k, v, row):\n{body}"
            )
        } else {
            let body = script_of(steps).split_off(IMPORTS.len());
            format!("{IMPORTS}import {{ save }} from \"store\";\n{body}")
        };
        let policy = if is_bound {
            bound(file)
        } else {
            policy_of("param:0", file)
        };
        let mut all = the_write(answers_in(policy, &[(file, &source)]), file, &source);
        assert_eq!(all.len(), 1, "{source}");
        all.remove(0).state
    };
    // An argument that the policy does not bind comes first. Then TypeScript does not take the
    // result for a loaded row, and the other languages do not know that it still is that row.
    let causes = |file: &str, is_bound: bool, load: &str, check: &str| {
        let has_other_route = file != FILE;
        if !is_bound && check.contains("(user, r)") {
            if has_other_route && load.contains("find(k)") {
                vec![GuardActionMismatch, OpaqueCall]
            } else {
                vec![GuardActionMismatch]
            }
        } else if has_other_route && load.contains("find(") {
            vec![MayMutation]
        } else {
            vec![UnboundResource]
        }
    };
    let by_id = write.replace("ID", "ok.id");
    let by_saved = write.replace("ID", "i");
    for file in [FILE, "src/a.tsx", "src/a.js", "src/a.py"] {
        for load in ["r = await find(k)", "r = await find(1)", "r = row"] {
            for (is_bound, check) in [
                (false, "ok = checked(user, r)"),
                (true, "ok = checked(user, r)"),
                (false, "ok = checked(user)"),
            ] {
                for end in [
                    &[by_id.as_str()][..],
                    &["i = ok.id", &by_saved],
                    &["save(ok)"],
                    &["await save(ok)"],
                ] {
                    let steps = [&[load, check], end].concat();
                    let got = answer(file, is_bound, &steps);
                    let want = TaskState::Unknown(causes(file, is_bound, load, check));
                    assert_eq!(got, want, "{file} {is_bound} {steps:?}");
                }
            }
        }
        let write = write.replace("ID", "r.id");
        let control = ["r = await find(1)", "may(user, r)", &write];
        assert_eq!(answer(file, false, &control), PROOF, "{file}");
        assert_eq!(answer(file, true, &control), PROOF, "{file}");
    }
}

/// The returned object is checked again. It may be the row that was changed. What a check
/// returned is no loaded row, so the second check has no proof either.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_second_check_of_what_a_check_returned_does_not_hide_the_change() {
    let own = "const ok = checked(user, row);";
    let check = check_of("ok");
    for change in ["row.ownerId = \"me\";", "track(row);"] {
        unknown("", &[change, own, &check]);
        unknown("", &[own, change, &check]);
        lost(&[UnboundResource], "", &[own, &check, change]);
    }
    lost(&[UnboundResource], "", &[own, &check]);
    // The check was about another object, which nothing changed. The object that it returned
    // may still be any object of the caller, so a change after it counts.
    let by_key = "const ok = checked(user, k);";
    for (change, cause) in [
        ("row.ownerId = \"me\";", UnboundResource),
        ("track(row);", MayMutation),
    ] {
        lost(&[cause], "", &[change, by_key, &check]);
        unknown("", &[by_key, change, &check]);
    }
    // The first check is about somebody else, so only the second one can prove the write.
    for who in ["v", "1"] {
        let first = format!("const ok = checked({who}, r);");
        for change in ["r.ownerId = \"me\";", "track(r);"] {
            unknown("", &[LOAD_R, change, &first, &check]);
            unknown("", &[LOAD_R, &first, change, &check]);
            lost(&[UnboundResource], "", &[LOAD_R, &first, &check, change]);
        }
        lost(&[UnboundResource], "", &[LOAD_R, &first, &check]);
    }
}

/// A declared loader or sink may keep an argument that the policy gives no meaning. Any
/// later call may then change it, and so may code that runs while the handler waits.
#[test]
fn an_extra_argument_of_a_loader_or_a_sink_may_be_changed_later() {
    for value in [LOAD_R, "row = await find(k); const r = row;"] {
        for keep in [
            "await run(\"SELECT 1\", [], EXTRA);",
            "await find(1, EXTRA);",
        ] {
            for run in ["refresh();", "await pause();", "await p;", "await v;"] {
                let value = format!("const p = pause(); {value}");
                for extra in ["r", "{ r }", "[r]"] {
                    let given = keep.replace("EXTRA", extra);
                    unknown("", &[&value, &given, run, R[0], R[1]]);
                    proves("", &[&value, R[0], R[1], &given, run]);
                }
                let without = keep.replace(", EXTRA", "");
                proves("", &[&value, &without, run, R[0], R[1]]);
            }
            // The price: other code also runs while the handler waits for this very call.
            unknown("", &[value, &keep.replace("EXTRA", "r"), R[0], R[1]]);
            // The call may run a function that changes the row, also without a wait. The key
            // of the row says nothing about the row and keeps the proof.
            let started = keep.replace("await ", "");
            unknown("", &[value, &started.replace("EXTRA", "r"), R[0], R[1]]);
            proves("", &[value, &started.replace("EXTRA", "r.id"), R[0], R[1]]);
        }
    }
    let [load, check, write] = PY;
    let keep = "await run(\"SELECT 1\", [], r)";
    for run in ["refresh()", "await p"] {
        let got = python(&["p = pause()", load, keep, run, check, write]);
        assert!(matches!(got, TaskState::Unknown(_)), "{got:?} {run}");
        let without = "await run(\"SELECT 1\", [])";
        assert_eq!(
            python(&["p = pause()", load, without, run, check, write]),
            PROOF
        );
    }
}

/// A call that the policy trusts still runs a closure that it is given, or one that an
/// earlier call kept. That code finds what was stored for it.
#[test]
fn a_trusted_call_that_runs_a_closure_may_change_what_was_stored() {
    let store = "run(\"SELECT 1\", [], r);";
    for run in [
        "calc(() => { refresh(); });",
        "note(() => { refresh(); });",
        "calc({ f: () => { refresh(); } });",
    ] {
        unknown("", &[LOAD_R, store, run, R[0], R[1]]);
        proves("", &[LOAD_R, run, R[0], R[1]]);
        // A statement that is given the row before the check costs the proof by itself.
        unknown("", &[LOAD_R, store, R[0], R[1], run]);
        proves("", &[LOAD_R, R[0], R[1], store, run]);
    }
    let kept = "track(() => { refresh(); });";
    for run in ["note(1);", "find(1);"] {
        unknown("", &[LOAD_R, kept, store, run, R[0], R[1]]);
        proves("", &[LOAD_R, kept, run, R[0], R[1]]);
    }
    // A pure rule runs only what it is given.
    unknown("", &[LOAD_R, store, "calc(1);", R[0], R[1]]);
    let store_key = "run(\"SELECT 1\", [], r.id);";
    proves("", &[LOAD_R, store_key, "calc(1);", R[0], R[1]]);
}

const CHECKED: &str = "const ok = checked(user, r);";

/// The check returned the row that it was given, so both names are one object. A change of
/// the row after the check changes what the check returned, in every language.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_change_of_the_row_after_a_check_that_returns_it_is_unknown_in_each_language() {
    let own = "ok = checked(user, r)";
    let write = "await run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, ok.id])";
    let given: &[&str] = &["r = row"];
    let part: &[&str] = &["q = row", "r = q.part"];
    let loaded: &[&str] = &["r = await find(k)"];
    let read: &[&str] = &["q = await find(k)", "r = q.part"];
    for (load, change) in [
        (given, "track(r)"),
        (given, "track([r])"),
        (given, "r.id = v"),
        (part, "track(r)"),
        (part, "track(q)"),
        (loaded, "track(r)"),
        (loaded, "r.id = v"),
        (read, "track(q)"),
    ] {
        for (file, got) in in_each_language(&[load, &[own, change, write][..]].concat()) {
            assert!(
                matches!(got, TaskState::Unknown(_)),
                "{got:?} {file} {load:?} {change}"
            );
        }
        let mut twins = vec![[load, &[own, write][..]].concat()];
        // Only TypeScript models the field write itself.
        if change.starts_with("track") {
            twins.push([load, &[own, write, change][..]].concat());
        }
        let is_loaded = load == loaded || load == read;
        for twin in twins {
            for (file, got) in in_each_language(&twin) {
                if is_loaded && file != FILE {
                    // A known limit: only TypeScript knows a declared loader. Elsewhere the
                    // row comes from an unknown call, and such a check says nothing about it.
                    assert!(
                        matches!(got, TaskState::Unknown(_)),
                        "{got:?} {file} {twin:?}"
                    );
                } else {
                    let unbound = TaskState::Unknown(vec![GuardActionMismatch]);
                    assert_eq!(got, unbound, "{file} {twin:?}");
                }
            }
        }
    }
}

/// Every way to change the row that the check was given, under its own name.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_change_of_the_row_after_a_check_that_returns_it_is_unknown() {
    let write = R[1].replace("r.id", "ok.id");
    let fix = "function fix(o) { o.id = 5; }\n";
    for load in [
        LOAD_R,
        "const r = { id: k };",
        "const r = row;",
        "const p = find(k); const r = await p;",
    ] {
        for change in [
            "r.id = v;",
            "const s = r; s.id = v;",
            "if (v) { r.id = v; }",
            "fix(r);",
            "track(r);",
            "track({ r });",
            "if (v) { track([r]); }",
        ] {
            not_proved(fix, &[load, CHECKED, change, &write]);
            lost(
                &[GuardActionMismatch],
                fix,
                &[load, CHECKED, &write, change],
            );
            // The same when the result of the check is a promise.
            let waited = ["const ok = await checked(user, r);", "may(user, ok);"];
            not_proved(fix, &[load, waited[0], waited[1], change, &write]);
        }
        lost(&[GuardActionMismatch], fix, &[load, CHECKED, &write]);
    }
    // Other code got the row before the check and changes it after the check.
    for give in ["track(r);", "track({ r });"] {
        unknown("", &[LOAD_R, give, CHECKED, "refresh();", &write]);
    }
    lost(
        &[GuardActionMismatch],
        "",
        &[LOAD_R, CHECKED, "refresh();", &write],
    );
}

/// The row has other names than the one that the check was given: an input of a merge, the
/// object that it was read from, another result of the same promise.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_change_through_another_name_after_a_check_that_returns_the_row_is_unknown() {
    let write = R[1].replace("r.id", "ok.id");
    let two = "const a = await find(k); const b = await find(v);";
    for (load, names) in [
        (format!("{two} const r = row ? a : b;"), &["a", "b"][..]),
        (format!("{two} const r = a ?? b;"), &["a", "b"][..]),
        (
            format!("{two} let r = a; if (row) {{ r = b; }}"),
            &["a", "b"][..],
        ),
        (
            "const q = await find(k); const r = q.part;".to_owned(),
            &["q", "q.part"][..],
        ),
        (
            "const q = await find(k); const r = q.part.sub;".to_owned(),
            &["q", "q.part"][..],
        ),
        (
            "const p = find(k); const r = await p; const s = await p;".to_owned(),
            &["s"][..],
        ),
        (
            "const o = await find(k); const box = { o }; const r = box.o;".to_owned(),
            &["o", "box"][..],
        ),
        (
            "const o = await find(k); const box = {}; box.o = o; const r = box.o;".to_owned(),
            &["o", "box"][..],
        ),
        (
            "const o = await find(k); const box = [o]; const r = box[0];".to_owned(),
            &["o", "box"][..],
        ),
    ] {
        for name in names {
            for change in [
                format!("track({name});"),
                format!("track({{ x: {name} }});"),
                format!("if (v) {{ track({name}); }}"),
            ] {
                unknown("", &[&load, CHECKED, &change, &write]);
                lost(
                    &[GuardActionMismatch],
                    "",
                    &[&load, CHECKED, &write, &change],
                );
            }
        }
        lost(&[GuardActionMismatch], "", &[&load, CHECKED, &write]);
    }
    // A name that was made from the row, before or after the check.
    let made = "function same_(o) { return o; }\nfunction part_(o) { return o.part; }\n\
                function wrap(o) { return { o }; }\n";
    let list = "const l = await find(k); const r = l[0];";
    let copy = format!("{LOAD_R} const a = same_(r);");
    // The price: the name comes from a helper that was given the row after the check, and
    // may be the row. With the helper after the write these two causes are gone.
    for helper in ["same_", "part_"] {
        let copy = format!("const a = {helper}(r);");
        unknown(made, &[LOAD_R, CHECKED, &copy, "track(a);", &write]);
        let causes = [GuardActionMismatch, InterproceduralNotSupported, OpaqueCall];
        lost(
            &causes,
            made,
            &[LOAD_R, CHECKED, &copy, &write, "track(a);"],
        );
        lost(&causes, made, &[LOAD_R, CHECKED, &copy, &write]);
        lost(
            &[GuardActionMismatch],
            made,
            &[LOAD_R, CHECKED, &write, &copy, "track(a);"],
        );
    }
    for (first, check, name) in [
        (
            LOAD_R,
            "const ok = checked(user, r); const a = wrap(r);",
            "a.o",
        ),
        (copy.as_str(), CHECKED, "a"),
        (copy.as_str(), "const ok = checked(user, a);", "r"),
        (list, CHECKED, "l[0]"),
        (list, CHECKED, "l"),
        (
            "const q = await find(k); const r = part_(q);",
            CHECKED,
            "part_(q)",
        ),
    ] {
        let change = format!("track({name});");
        unknown(made, &[first, check, &change, &write]);
        let by_helper = ["= same_(", "= part_("].iter().any(|of| first.contains(of));
        let causes = [GuardActionMismatch, InterproceduralNotSupported];
        let causes = &causes[..1 + usize::from(by_helper)];
        lost(causes, made, &[first, check, &write, &change]);
    }
    // A write through an input of the merge.
    let load = format!("{two} const r = row ? a : b;");
    for change in ["a.id = v;", "b.id = v;"] {
        not_proved("", &[&load, CHECKED, change, &write]);
        lost(
            &[GuardActionMismatch],
            "",
            &[&load, CHECKED, &write, change],
        );
    }
}

/// The price: the check may return any object that it was given, so a change of the other
/// one counts too. An object that the check was not given stays apart.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_change_of_another_object_that_the_check_was_given_counts() {
    let write = R[1].replace("r.id", "ok.id");
    let load = "const r = await find(k); const o = await find(1);";
    let both = "const ok = checked(user, r, o);";
    let unknown_call = [GuardActionMismatch, OpaqueCall];
    for (change, causes) in [
        ("o.id = v;", &unknown_call[..1]),
        ("track(o);", &unknown_call),
    ] {
        not_proved("", &[load, both, change, &write]);
        lost(&[GuardActionMismatch], "", &[load, both, &write, change]);
        lost(causes, "", &[load, CHECKED, change, &write]);
    }
    lost(&[GuardActionMismatch], "", &[load, both, &write]);
}

/// An unknown call may return the row of the round before, which was changed after its write.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_row_that_an_unknown_call_returns_again_in_the_next_round_stays_changed() {
    for load in ["session()", "session(1)"] {
        let round = |change: &str| {
            let step = format!(
                "for (const key of v) {{ const x = await {load}; may(user, x); {} {change} }}",
                R[1].replace("r.id", "x.id")
            );
            state("", &[&step])
        };
        for change in ["x.ownerId = user.id;", "track(x);"] {
            let got = round(change);
            assert!(matches!(got, TaskState::Unknown(_)), "{got:?} {change}");
        }
        // What an unknown call returned has no proof. A declared loader is in
        // `a_row_loaded_again_in_each_round_stays_a_proof`.
        let unbound = TaskState::Unknown(vec![UnboundResource]);
        assert_eq!(round(""), unbound, "{load}");
    }
}

/// A known limit: what an unknown call loaded has no proof through the result of a check,
/// though nothing changed it. With a declared loader TypeScript proves the row itself, but not the
/// result of the check.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_row_of_an_unknown_call_that_a_check_returned_is_a_known_limit() {
    let write = R[1].replace("r.id", "ok.id");
    for load in ["const r = await v.find(k);", "const r = await session(k);"] {
        new_row_lost(&[GuardActionMismatch], "", &[load, CHECKED, &write]);
        load_proves("", &[load, R[0], R[1]]);
    }
    lost(&[GuardActionMismatch], "", &[LOAD_R, CHECKED, &write]);
}

/// To read what was caught says nothing about the key that a load was given. Correct code
/// asks for a code of an error everywhere.
///
/// Pins the answer only, see the top of this file.
#[test]
fn reading_a_caught_error_costs_no_proof() {
    let load = "const r = await v.find(k);";
    for read in [
        "if (e.code === 1) { return 1; } throw e;",
        "switch (e.code) { case 1: return 1; } throw e;",
        "track(e.message); throw e;",
        "return e.message;",
        "return e?.code;",
        "throw e;",
    ] {
        let caught = format!("}} catch (e) {{ {read} }}");
        load_proves("", &[load, R[0], "try {", R[1], &caught]);
        load_proves("", &["try {", load, R[0], R[1], &caught]);
    }
    let [_, check, write] = PY;
    let write = format!("    {write}");
    let context = TaskState::Unknown(vec![ContextUnsupported]);
    let unbound = TaskState::Unknown(vec![UnboundResource]);
    // The price: in Python a class behind `except` counts as a use of an object that the load
    // may have returned. A bare `except` keeps the proof.
    for (except, body, expected) in [
        ("except ValueError:", "    raise", &context),
        ("except ValueError as e:", "    raise", &context),
        ("except ValueError as e:", "    track(e.args[0])", &context),
        ("except ValueError as e:", "    track(e.code)", &context),
        ("except:", "    raise", &PROOF),
        ("except:", "    track(1)", &PROOF),
    ] {
        let load = "r = await v.find(k)";
        let steps = [load, check, "try:", &write, except, body];
        assert_eq!(python(&steps), unbound, "{except} {body}");
        assert_eq!(
            python_declared(&steps),
            *expected,
            "declared: {except} {body}"
        );
    }
}

/// The price: after an undeclared load, asking for the class of what was caught, for a key in
/// it or for a field of a field counts as a use of an object that the load may have returned.
/// With a declared loader it is a proof.
///
/// Pins the answer only, see the top of this file.
#[test]
fn some_reads_of_a_caught_error_cost_the_proof_after_an_undeclared_load() {
    let load = "const r = await v.find(k);";
    for read in [
        "if (e instanceof Error) { return 1; } throw e;",
        "if (\"code\" in e) { return 1; } throw e;",
        "return e.response.status;",
    ] {
        let caught = format!("}} catch (e) {{ {read} }}");
        priced("", &[load, R[0], "try {", R[1], &caught]);
        priced("", &["try {", load, R[0], R[1], &caught]);
        proves("", &[LOAD_R, R[0], "try {", R[1], &caught]);
        proves("", &["try {", LOAD_R, R[0], R[1], &caught]);
        let code = "} catch (e) { if (e.code === 1) { return 1; } throw e; }";
        load_proves("", &[load, R[0], "try {", R[1], code]);
    }
}

/// The object that the load was given was changed before the check, and the load may have
/// returned it. That a caught error is only read does not hide it.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_changed_key_object_counts_also_when_a_caught_error_is_read() {
    let load = "const r = await v.find(row);";
    for read in [
        "if (e.code) { return 1; } throw e;",
        "if (e instanceof Error) { return 1; } throw e;",
        "may(user, e.row); throw e;",
        "throw e;",
    ] {
        let caught = format!("}} catch (e) {{ {read} }}");
        for change in ["row.ownerId = user.id;", "row.id = v;", "track(row);"] {
            for [first, second] in [[load, change], [change, load]] {
                let steps = [first, second, R[0], "try {", R[1], &caught];
                // `instanceof` is not analyzed, so there a declared load has no proof either.
                if read.contains("instanceof") {
                    load_unknown("", &steps);
                } else if first == load && change.starts_with("row.") {
                    // The price: the object that the load was given is written after it.
                    new_row_lost(&[UnboundResource], "", &steps);
                } else {
                    new_row_in_ts("", &steps);
                }
            }
        }
    }
    let unbound = TaskState::Unknown(vec![UnboundResource]);
    let context = TaskState::Unknown(vec![ContextUnsupported]);
    // A part of what was caught that is checked is still a part of it, by a name or by a key.
    for part in ["e.row", "e[\"row\"]", "e[0]", "e[0].row"] {
        let used = format!("    may(user, {part})");
        let given = |call| {
            python(&[
                "try:",
                call,
                "except ValueError as e:",
                &used,
                "r = await v.find(k)",
                PY[1],
                PY[2],
            ])
        };
        let got = given("    refresh(row)");
        assert!(matches!(got, TaskState::Unknown(_)), "{got:?} {part}");
        assert_ne!(got, context, "{part}");
        // The price: the failed call was given no object, so the error holds none of the
        // caller. A check of a part of the error counts all the same.
        assert_eq!(given("    refresh(1)"), unbound, "{part}");
    }
    let bare = [
        "try:",
        "    refresh(1)",
        "except:",
        "    track(1)",
        "r = await v.find(k)",
        PY[1],
        PY[2],
    ];
    assert_eq!(python(&bare), unbound);
    assert_eq!(python_declared(&bare), PROOF);
    for read in ["if (e.code) { return 1; } throw e;", "throw e;"] {
        let caught = format!("}} catch (e) {{ {read} }}");
        load_proves("", &[load, R[0], "try {", R[1], &caught]);
    }
}

const USES: &str = "function same_(o) { return o; }\nfunction twice(o) { return same_(o); }\n\
    function list(o) { return [o]; }\nasync function later(o) { return o; }\n\
    function keep(o) { return () => o; }\nfunction pick(a, b) { return a; }\n\
    function ap(f, o) { return f(o); }\n";

/// An unknown call may return an object that other code changed before. If this file reads or
/// checks that object, under any name, the load after it is no new row.
#[test]
fn a_use_of_the_changed_object_under_another_name_counts_before_a_load() {
    let load = "const r = await v.find(k);";
    for name in [
        "may(user, row);",
        "row.id;",
        "may(user, same_(row));",
        "may(user, twice(row));",
        "may(user, list(row)[0]);",
        "may(user, await later(row));",
        "may(user, keep(row)());",
        "same_(row).id;",
        "twice(row).id;",
        "list(row)[0].id;",
        "keep(row)().id;",
        "pick(row, k).id;",
        "ap((q) => q.id, row);",
        "((q) => q.id)(row);",
    ] {
        new_row_in_ts(USES, &["track(row);", name, load, R[0], R[1]]);
        let twin = ["track(1);", name, load, R[0], R[1]];
        // The price: the object is used through a helper that calls another function, or that
        // got it as one of two arguments.
        if ["twice(", "pick(", "ap("]
            .iter()
            .any(|of| name.contains(of))
        {
            priced(USES, &twin);
        } else {
            load_proves(USES, &twin);
        }
        // The result of a declared loader is taken for a new row.
        proves(USES, &["track(1);", name, LOAD_R, R[0], R[1]]);
    }
}

/// A helper returns the given object inside a new one. To use that is to use the object.
#[test]
fn a_use_of_the_changed_object_through_a_new_one_that_holds_it_counts() {
    let helpers = format!("{USES}function obj(o) {{ return {{ o }}; }}\n");
    for load in ["const r = await v.find(k);", "const r = await refresh(k);"] {
        for name in [
            "may(user, list(row)[0]);",
            "may(user, obj(row).o);",
            "may(user, keep(row)());",
            "list(row)[0].id;",
            "obj(row).o.id;",
            "keep(row)().id;",
            "const l = list(row); may(user, l[0]);",
        ] {
            for change in ["track(row);", "row.ownerId = user.id;"] {
                let steps = [change, name, load, R[0], R[1]];
                // The closure holds the object that the file itself wrote.
                if name.contains("keep(") && change.starts_with("row.") {
                    load_unknown(&helpers, &steps);
                } else {
                    new_row_in_ts(&helpers, &steps);
                }
            }
            load_proves(&helpers, &["track(1);", name, load, R[0], R[1]]);
        }
    }
}

/// An unknown call may return an object that other code changed before, also when this file
/// never uses that object. So its result is no new row after any change. On TypeScript the
/// result of a declared loader is taken for one; the other languages do not use the
/// declaration. The same change after the write keeps the proof in every language.
#[test]
fn a_load_by_an_unknown_call_after_a_change_that_nothing_uses_is_unknown() {
    let context = TaskState::Unknown(vec![ContextUnsupported]);
    let unbound = TaskState::Unknown(vec![UnboundResource]);
    let write = "await run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, r.id])";
    for name in [
        "",
        "[row].map((q) => q.id);",
        "[row].at(0);",
        "refresh(row, (q) => q.id);",
    ] {
        for load in ["const r = await v.find(k);", "const r = await refresh(k);"] {
            priced("", &["track(row);", name, load, R[0], R[1]]);
        }
        proves("", &["track(row);", name, LOAD_R, R[0], R[1]]);
    }
    for load in ["r = await v.find(k)", "r = await refresh(k)"] {
        for between in [
            None,
            Some("refresh(k)"),
            Some("refresh(row)"),
            Some("may(user, refresh(row))"),
        ] {
            let steps = |change: &'static str, load: &'static str| {
                let steps = [
                    Some(change),
                    between,
                    Some(load),
                    Some("may(user, r)"),
                    Some(write),
                ];
                in_each_language(&steps.into_iter().flatten().collect::<Vec<_>>())
            };
            for (file, got) in steps("track(row)", load) {
                assert_eq!(got, unbound, "{file} {between:?} {load}");
            }
            for (file, got) in steps("track(row)", "r = await find(k)") {
                // Outside TypeScript a key that another call was given too counts as an object.
                let is_logged = between == Some("refresh(k)") && file != FILE;
                let expected = if is_logged { &context } else { &PROOF };
                assert_eq!(got, *expected, "{file} {between:?} declared loader");
            }
            if between.is_none() {
                for (file, got) in steps("track(1)", load) {
                    assert_eq!(got, unbound, "{file} {load}");
                }
                let twin = ["track(1)", load, "may(user, r)", write];
                for (file, got) in in_each_declared(&twin) {
                    assert_eq!(got, PROOF, "declared, {file} {load}");
                }
                let after = [load, "may(user, r)", write, "track(row)"];
                for (file, got) in in_each_language(&after) {
                    assert_eq!(got, unbound, "{file} {load} change after the write");
                }
                for (file, got) in in_each_declared(&after) {
                    assert_eq!(got, PROOF, "declared, {file} {load} change after the write");
                }
            }
        }
    }
}

/// A declared loader is one function of one module. A method or a function of this file with
/// the same name is no loader, so its result is no new row after a change.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_call_with_the_name_of_a_declared_loader_is_no_loader() {
    let write = "await run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, r.id])";
    let unbound = TaskState::Unknown(vec![UnboundResource]);
    for load in ["r = await v.find(k)", "r = await refresh.find(k)"] {
        let steps = ["track(row)", load, "may(user, r)", write];
        for (file, got) in in_each_language(&steps) {
            assert_eq!(got, unbound, "{file} {load}");
        }
    }
    let script = "import { may } from \"acl\";\nimport { run } from \"store\";\n\
                  import { track, cache } from \"helpers\";\n\
                  async function find(k) { return cache.get(k); }\n\
                  export async function pay(user, k, v, row) {\ntrack(row);\n\
                  const r = await find(k);\nmay(user, r);\n"
        .to_owned()
        + write
        + ";\n}\n";
    let python = "from acl import may\nfrom store import run\nfrom helpers import track, cache\n\
                  async def find(k):\n    return cache.get(k)\n\
                  async def pay(user, k, v, row):\n    track(row)\n    r = await find(k)\n    \
                  may(user, r)\n    "
        .to_owned()
        + write
        + "\n";
    for file in [FILE, "src/a.tsx", "src/a.js"] {
        let got = state_in(file, &script);
        assert!(matches!(got, TaskState::Unknown(_)), "{got:?} {file}");
    }
    let got = state_in("src/a.py", &python);
    assert!(matches!(got, TaskState::Unknown(_)), "{got:?} src/a.py");
}

/// The policy declares `find` of `./db` as a loader. With one such module that is this module.
/// With another one in the folder of a second handler nobody can say which is meant, so no
/// `find` of `./db` is a declared loader.
#[test]
fn a_loader_whose_import_leads_to_two_modules_is_no_declared_loader() {
    let write = "await run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, r.id])";
    let rest = ["r = await find(k)", "may(user, r)", write];
    let handler = |ext: &str, name: &str, first: &[&str]| {
        let steps = first.iter().chain(&rest);
        if ext == "py" {
            let body: String = steps.map(|step| format!("    {step}\n")).collect();
            return format!(
                "from acl import may\nfrom store import run\nfrom helpers import track\n\
                 from .db import find\nasync def {name}(user, k, v, row):\n{body}"
            );
        }
        let body: String = steps
            .map(|step| match step.strip_prefix("r = ") {
                Some(load) => format!("const r = {load};\n"),
                None => format!("{step};\n"),
            })
            .collect();
        format!(
            "import {{ may }} from \"acl\";\nimport {{ run }} from \"store\";\n\
             import {{ track }} from \"helpers\";\nimport {{ find }} from \"./db\";\n\
             export async function {name}(user, k, v, row) {{\n{body}}}\n"
        )
    };
    let unbound = TaskState::Unknown(vec![UnboundResource]);
    for (ext, language) in [
        ("ts", None),
        ("tsx", Some("tsx")),
        ("js", Some("javascript")),
        ("py", Some("python")),
    ] {
        let db = match ext {
            "py" => "async def find(k):\n    return {}\n",
            _ => "export async function find(k) { return {}; }\n",
        };
        let state = |two: bool, first: &[&str]| {
            let folder = if two { "src/a" } else { "src/b" };
            let (one, handled) = (format!("{folder}/one.{ext}"), format!("src/b/h.{ext}"));
            let entry = format!(
                "[[entrypoint]]\nmatch = {{ file = \"{one}\", export = \"other\" }}\n\
                 principal = \"param:0\"\n"
            );
            let spec = if ext == "py" { ".db" } else { "./db" };
            let store = "callee = { import = \"store\", name = \"find\" }";
            assert_eq!(POLICY.matches(store).count(), 1);
            let mut policy = POLICY.replace(FILE, &handled).replace(
                store,
                &format!("callee = {{ import = \"{spec}\", name = \"find\" }}"),
            ) + &entry;
            if let Some(language) = language {
                policy += &LANGUAGE_GUARDS.replace("LANG", language);
            }
            let mut files = vec![
                (one, handler(ext, "other", &[])),
                (handled.clone(), handler(ext, "pay", first)),
                (format!("src/b/db.{ext}"), db.to_owned()),
            ];
            if two {
                files.push((format!("src/a/db.{ext}"), db.to_owned()));
            }
            let files: Vec<_> = files
                .iter()
                .map(|(a, b)| (a.as_str(), b.as_str()))
                .collect();
            let mut found = answers_in(policy, &files);
            found.retain(|answer| answer.at.starts_with(&handled));
            assert_eq!(found.len(), 1, "{ext} {two} {first:?}");
            found.remove(0).state
        };
        for change in ["track(row)", "await track(row)"] {
            let got = state(true, &[change]);
            assert!(
                matches!(got, TaskState::Unknown(_)),
                "{got:?} {ext} {change}"
            );
        }
        // Python follows no relative import, so its rows show no proof at all.
        if ext != "py" {
            assert_eq!(state(true, &[]), unbound, "{ext}");
            assert_eq!(state(false, &[]), PROOF, "{ext}");
            assert_eq!(state(false, &["track(1)"]), PROOF, "{ext}");
        }
    }
}

/// A helper loads the row, writes a field of it and gives nothing back. The declared loader may
/// give the handler the same object after that, so the check may be about a changed row.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_helper_that_loads_the_row_and_writes_a_field_counts_before_the_load() {
    let second = "function set_(o) { o.ownerId = 7; }\nfunction read_(o) { return o.ownerId; }\n";
    let touch =
        |step: &str| format!("async function touch(k, x) {{ const a = await find(k); {step} }}\n");
    for (changes, reads) in [
        ("a.ownerId = 7;", "a.ownerId;"),
        ("a.id = 7;", "a.id;"),
        ("a.ownerId = x;", "a.ownerId;"),
    ] {
        let steps = ["await touch(k, user);", LOAD_R, R[0], R[1]];
        priced(&touch(changes), &steps);
        proves(&touch(reads), &steps);
    }
    // The price: a helper that returns the row costs the proof, also when it changes nothing and
    // the handler does not use the result.
    for (step, cause) in [
        ("a.ownerId = 7; return a;", UnboundResource),
        ("return a;", ContextUnsupported),
    ] {
        let steps = ["await touch(k, user);", LOAD_R, R[0], R[1]];
        lost(&[cause], &touch(step), &steps);
    }
    let alone = |step: &str| {
        format!("{second}async function touch(k) {{ const a = await find(k); {step} }}\n")
    };
    let steps = ["await touch(k);", LOAD_R, R[0], R[1]];
    priced(&alone("set_(a);"), &steps);
    proves(&alone("read_(a);"), &steps);
    // In the other languages a helper that only loads the row costs the proof already, so these
    // rows say that there is no proof and not why.
    let helper = touch("a.ownerId = 7;");
    let body = ["await touch(k, user);", LOAD_R, R[0], R[1]].join("\n");
    let script =
        format!("{IMPORTS}{helper}export async function pay(user, k, v, row) {{\n{body}\n}}\n");
    let python = format!(
        "from acl import may\nfrom store import run, find\n\
         async def touch(k):\n    a = await find(k)\n    a.ownerId = 7\n\
         async def pay(user, k, v, row):\n    await touch(k)\n    {}\n",
        PY.join("\n    ")
    );
    for (file, source) in [
        ("src/a.tsx", &script),
        ("src/a.js", &script),
        ("src/a.py", &python),
    ] {
        let got = state_in(file, source);
        assert!(matches!(got, TaskState::Unknown(_)), "{got:?} {file}");
    }
}

/// A field that is read only to make the argument of the load is no use of its object, so an
/// ordinary load by a key of the request or of another row keeps the proof.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_load_by_a_field_of_a_parameter_stays_a_proof() {
    let unbound = TaskState::Unknown(vec![UnboundResource]);
    let write = "await run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, r.id])";
    for first in [
        &["r = await v.find(row.id)"][..],
        &["r = await refresh(row.id)"],
        &["r = await refresh(row.meta.id)"],
        &["key = row.id", "r = await refresh(key)"],
        // Two keys of one object in one call, and a receiver that is asked by its own field.
        &["r = await refresh(row.id, row.org)"],
        &["r = await v.find(v.id)"],
    ] {
        let steps = [first, &["may(user, r)", write]].concat();
        for (file, got) in in_each_language(&steps) {
            assert_eq!(got, unbound, "{file}: {steps:?}");
        }
        // As a declared receiver `v` is an import, and to read its field is not analyzed.
        let construct = TaskState::Unknown(vec![UnsupportedConstruct]);
        let own_field = first[0].contains("v.id");
        // The price: a declared loader that is given two values has no proof there.
        let two_keys = first[0].contains("row.org");
        let expected = match (own_field, two_keys) {
            (true, _) => construct,
            (_, true) => unbound.clone(),
            _ => PROOF,
        };
        for (file, got) in in_each_declared(&steps) {
            assert_eq!(got, expected, "declared, {file}: {steps:?}");
        }
    }
}

/// Every other use of the object counts, before the load and after it, and so does a change
/// that was made before the load.
#[test]
fn a_load_by_a_field_of_an_object_that_is_also_used_is_unknown() {
    let load = "const r = await session(row.id);";
    for change in ["track(row);", "track(row.id);", "v.keep(row);"] {
        loaded_new("", &[change, load]);
        loaded_new(
            "",
            &[
                change,
                "const key = row.id;",
                "const r = await session(key);",
            ],
        );
    }
    for used in ["may(user, row);", "row.name;", "row.name = k;"] {
        loaded_new("", &[used, load]);
        unknown("", &[load, used, R[0], R[1]]);
    }
    // The user is checked, so a load by a field of the user may have changed it.
    for load in [
        "const r = await session(user.accountId);",
        "const r = await session(user.org.id);",
    ] {
        new_row_lost(&[MayMutation], "", &[load, R[0], R[1]]);
    }
    // The value is kept, or another call is given a field of the same object.
    loaded_new("", &["const r = await session({ id: row.id });"]);
    loaded_new(
        "",
        &[
            "const a = await session(row.id);",
            "const r = await session(row.other);",
        ],
    );
    // One saved value for two calls, a value that is also stored, and one that is a receiver.
    let twice = [
        "const id = row.id;",
        "await refresh(id);",
        "const r = await session(id);",
    ];
    loaded_new("", &twice);
    loaded_new(
        "",
        &[
            "const id = row.id;",
            "k.id = id;",
            "const r = await session(id);",
        ],
    );
    loaded(
        false,
        "",
        &["const m = row.meta;", "const r = await m.find(m.id);"],
    );
    // Two loads by fields of one object, where the first result is checked and written.
    unknown(
        "",
        &[
            "const a = await session(row.id);",
            "const b = await session(row.org);",
            "may(user, a);",
            r#"await run("UPDATE inv SET total = $1 WHERE id = $2", [1, a.id]);"#,
        ],
    );
    // A call that the policy describes is no unknown load.
    loaded_new(
        "",
        &["same(row.id, k);", "const r = await session(row.id);"],
    );
    // A helper of the file or a closure may do more with the value than pass it on.
    let same = "function same_(o) { return o; }\n";
    loaded(false, same, &["const a = same_(row);", "track(a);", load]);
    loaded_new(
        same,
        &[
            "const key = same_(row.id);",
            "const r = await session(key);",
        ],
    );
    loaded_new("", &["const later = () => row.id;", "track(later);", load]);
}

/// The load may return an object that an earlier call changed, also if nothing else here uses
/// that object. The other object is an import here, so this counts for a declared load too.
#[test]
fn a_load_by_a_field_that_returns_another_changed_object_is_unknown() {
    let load = "const r = await session(row.id);";
    loaded(false, "", &["track(v);", load]);
    later("", &[load], "track(v);");
    for used in ["v.name;", "may(user, v);"] {
        loaded(false, "", &["track(v);", used, load]);
    }
}

/// The usual handler asks first whether there is a key. That is no use of its object, but
/// every other use and every change before the load still counts.
#[test]
fn a_key_that_is_tested_before_the_load_stays_a_proof() {
    let load = "const r = await session(id);";
    for test in [
        "if (!id) { return; }",
        "if (id) { note(1); }",
        "if (!id) { throw new Error(\"no id\"); }",
    ] {
        let id = "const id = row.id;";
        loaded(true, "", &[id, test, load]);
        for harmful in [
            "track(row);",
            "row.ownerId = k;",
            "may(user, row);",
            "row.name;",
        ] {
            loaded_new("", &[harmful, id, test, load]);
            loaded_new("", &[id, harmful, test, load]);
        }
        // The key is also returned, so it is more than tested.
        loaded_new("", &[id, "if (k) { return id; }", test, load]);
    }
    // The same without a name for the key, and a test of another field of the same object.
    let load = "const r = await session(row.id);";
    // TSX loses the proof of these two, because the object is read a second time.
    load_proves_in_ts("", &["if (!row.id) { return; }", load, R[0], R[1]]);
    loaded_new("", &["track(row);", "if (!row.id) { return; }", load]);
    load_proves_in_ts("", &["if (!row.active) { return; }", load, R[0], R[1]]);
    for harmful in [
        "track(row);",
        "track(row.meta);",
        "may(user, row);",
        "row.active = k;",
    ] {
        loaded_new("", &[harmful, "if (!row.active) { return; }", load]);
    }
    // The load is given no field of the tested object, or two loads are.
    let test = "if (!row.active) { return; }";
    let by_key = "const r = await session(k);";
    loaded_new("", &[test, "track(row);", by_key]);
    let other = "const a = await session(row.org);";
    loaded_new("", &[test, other, load]);
    // A test of a changed object that belongs to no load is a use of it.
    loaded(false, "", &["track(v);", "if (!v.id) { return; }", load]);
}

/// Nothing asks about an object after the last check and the last write, so a field write there,
/// as in `ctx.body = row`, takes no proof away.
#[test]
fn a_field_write_after_the_last_write_costs_no_proof() {
    for end in [
        "v.body = 1;",
        "if (k) { v.body = 1; }",
        "v.body = 1; track(1);",
    ] {
        load_proves("", &[LOAD, R[0], R[1], end]);
    }
    for steps in [
        // Before the check or the write, and before another check or write.
        &[LOAD, "v.body = 1;", R[0], R[1]][..],
        &[LOAD, R[0], "v.body = 1;", R[1]],
        &[LOAD, R[0], R[1], "v.body = 1;", R[0], R[1]],
    ] {
        load_unknown("", steps);
    }
    // A read after the write still shows that the object is more than a source of rows.
    new_row_in_ts("", &[LOAD, R[0], R[1], "track(v.id);"]);
    // A `catch` with a write, and a closure that a later call may run, follow it too.
    let last = "await run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, r.id]);";
    let end = |step: &str| format!("try {{ {step} }} catch {{ {last} }}");
    // The price: a write in a `catch` follows what stands in the `try`.
    let caught = [LOAD, R[0], &end("calc(1);")];
    lost(&[MayMutation], "", &caught);
    declared_lost(&[MayMutation], "", &caught);
    new_row_lost(&[MayMutation], "", &[LOAD, R[0], &end("v.body = 1;")]);
    let closure = "const f = (q) => { q.name = 1; };";
    load_proves("", &[closure, LOAD, R[0], R[1], "track(1);"]);
    load_proves("", &[closure, LOAD, R[0], R[1], "v.body = 1;"]);
    new_row_in_ts("", &[closure, LOAD, R[0], R[1], "v.body = 1;", "track(1);"]);
    // The next round follows the field write.
    let round = [LOAD, R[0], R[1], "v.body = 1;"].join(" ");
    not_proved("", &[&format!("for (const q of k) {{ {round} }}")]);
}

/// Known limit, named in docs/limits.md: only a use before the write shows that the changed
/// object is more than a source of rows. A field write after the write does not.
#[test]
fn a_field_write_of_the_changed_object_after_the_write_is_a_known_limit() {
    let load = "const r = await session(k);";
    load_proves("", &["track(row);", load, R[0], R[1], "row.seen = 1;"]);
    // Between two writes, and at the end of a round, it is before a write.
    load_unknown(
        "",
        &["track(row);", load, R[0], R[1], "row.seen = 1;", R[1]],
    );
    let round = ["track(row);", load, R[0], R[1], "row.seen = 1;"].join(" ");
    not_proved("", &[&format!("for (const q of k) {{ {round} }}")]);
}

const SAVE: &str = "async function save(u, r, x) { may(u, r); \
                    await run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, r.id]); }\n";

/// The helper checks and writes. That has no proof, so the rows with a change say only that there
/// is none. The same steps in the handler have a proof, and there the change alone decides.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_change_in_the_caller_before_a_helper_that_checks_and_writes_is_unknown() {
    let call = "await save(user, row, v);";
    lost(&[MayMutation], SAVE, &[call]);
    let middle = "async function middle(u, r, x) { await save(u, r, x); }\n";
    let deep = format!("{SAVE}{middle}");
    lost(&[MayMutation], &deep, &["await middle(user, row, v);"]);
    for change in [
        "user.role = \"admin\";",
        "track(user);",
        "row.owner = 1;",
        "track(row);",
        "track(row.members);",
        "if (k) { track(row); }",
        "const same = row; track(same);",
        "track([row]);",
    ] {
        unknown(SAVE, &[change, call]);
        unknown(&deep, &[change, "await middle(user, row, v);"]);
        lost(&[MayMutation], SAVE, &[call, change]);
        before_is_unknown("", ROW, change, D);
    }
    // The change is in the helper between, or in another one.
    for change in ["track(r);", "u.role = \"admin\";"] {
        let changing =
            format!("{SAVE}async function middle(u, r, x) {{ {change} await save(u, r, x); }}\n");
        unknown(&changing, &["await middle(user, row, v);"]);
    }
    let fix = format!("{SAVE}function fix(u) {{ u.role = \"admin\"; }}\n");
    unknown(&fix, &["fix(user);", call]);
    // The check of the helper is not about the changed object.
    lost(&[MayMutation], SAVE, &["track(v);", call]);
    lost(&[MayMutation], SAVE, &["v.name = 1;", call]);
    // A row that was loaded after the change.
    let load = "const r = await find(k);";
    lost(
        &[MayMutation],
        SAVE,
        &["track(v);", load, "await save(user, r, v);"],
    );
    unknown(SAVE, &[load, "track(r);", "await save(user, r, v);"]);
}

/// The principal is a field that only the helper reads, so the handler has no value for it
/// before the call. It is judged like the object that holds it.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_change_of_the_object_that_holds_the_principal_counts_for_a_check_in_a_helper() {
    let source = |steps: &str| {
        let helper = SAVE.replace("may(u, r)", "may(u.me, r)");
        format!(
            "{IMPORTS}{helper}export async function pay(user, k, v, row) {{\n{steps}\n\
             await save(user, row, v);\n}}\n"
        )
    };
    // A check and a write in a helper have no proof. In the handler they have one, here by the key,
    // because an `await` between two reads of the user costs it.
    let helper = TaskState::Unknown(vec![MayMutation]);
    assert_eq!(state_as("param:0.me", FILE, &source("")), helper);
    let inline = |steps: &str| {
        format!(
            "{IMPORTS}export async function pay(user, k, v, row) {{\n{steps}\n\
             may(user.me, k);\n{}\n}}\n",
            K[1]
        )
    };
    assert_eq!(state_as("param:0.me", FILE, &inline("")), PROOF);
    for change in ["user.session = 1;", "track(user);", "user.me = k;"] {
        let got = state_as("param:0.me", FILE, &source(change));
        assert!(matches!(got, TaskState::Unknown(_)), "{change}: {got:?}");
        // A new principal in its place is somebody else, so that may be a finding too.
        assert_ne!(state_as("param:0.me", FILE, &inline(change)), PROOF);
    }
}

/// The same in Python. There the helper has no proof either, and the handler has one.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_change_before_a_helper_that_checks_and_writes_is_unknown_in_python() {
    let write = "await run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, r.id])";
    let source = |steps: &str| {
        format!(
            "from acl import may\nfrom store import run\nfrom helpers import track\n\
             async def save(u, r):\n    may(u, r)\n    {write}\n\
             async def pay(user, k, v, row):\n{steps}    await save(user, row)\n"
        )
    };
    let got = |steps: &str| reached("src/a.py", &source(steps), 1);
    assert_eq!(got(""), TaskState::Unknown(vec![MayMutation]));
    let load = "row = await find(k)";
    let by_id = write.replace("r.id", "row.id");
    assert_eq!(python(&[load, PY_CHECK, &by_id]), PROOF);
    for change in ["track(user)", "track(row)", "track(row.members)"] {
        let got = got(&format!("    {change}\n"));
        assert!(matches!(got, TaskState::Unknown(_)), "{change}: {got:?}");
        let got = python(&[load, change, PY_CHECK, &by_id]);
        assert!(matches!(got, TaskState::Unknown(_)), "{change}: {got:?}");
        assert_eq!(python(&[load, PY_CHECK, &by_id, change]), PROOF, "{change}");
    }
}

/// A Python handler with helpers of its own.
fn python_source(helpers: &str, steps: &[&str]) -> String {
    let body: String = steps.iter().map(|step| format!("    {step}\n")).collect();
    format!(
        "import asyncio\nfrom acl import may\nfrom store import run, save, find\nfrom helpers import track\n\
         {helpers}async def pay(user, k, v, row):\n{body}"
    )
}

/// The write as the handler reaches it, in the handler or in one of `helpers`.
#[track_caller]
fn python_reaches(helpers: &str, steps: &[&str]) -> TaskState {
    let alone = usize::from(!helpers.is_empty());
    reached("src/a.py", &python_source(helpers, steps), alone)
}

/// A reader that keeps one answer would hide the other one.
///
/// Pins the answer only, see the top of this file.
#[test]
#[should_panic(expected = "2 answers for the write")]
fn a_second_answer_for_the_write_is_not_hidden() {
    let steps = [PY_CHECK, "await write(row)"];
    state_in("src/a.py", &python_source(PY_WRITE, &steps));
}

const PY_WRITE: &str = "async def write(r):\n    \
                        await run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, r.id])\n";
const PY_CHECK: &str = "may(user, row)";

/// In Python the body of an async helper starts when its result is awaited. What the caller
/// does between the call and the `await` comes before the write, so such a call is Unknown. A
/// write in a helper has no proof at all, and the cause tells the two apart.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_python_helper_that_is_called_now_and_awaited_later_is_unknown() {
    let late = TaskState::Unknown(vec![InterproceduralNotSupported]);
    let helper = TaskState::Unknown(vec![MayMutation]);
    let save = PY_WRITE.replace("write(r):\n", "save1(u, r):\n    may(u, r)\n");
    for steps in [
        &["await write(row)"][..],
        &["return await write(row)"],
        &["x = await write(row)"],
        &["if k:", "    await write(row)"],
        &["await write(row)", "track(row)"],
    ] {
        let steps = [&[PY_CHECK][..], steps].concat();
        assert_eq!(python_reaches(PY_WRITE, &steps), helper, "{steps:?}");
    }
    assert_eq!(python_reaches(&save, &["await save1(user, row)"]), helper);
    for between in [
        "track(row)",
        "track(user)",
        "await track(row)",
        "if k: track(row)",
        // Correct code, the price of the rule.
        "track(v)",
        "x = 1",
    ] {
        let steps = [PY_CHECK, "p = write(row)", between, "await p"];
        assert_eq!(python_reaches(PY_WRITE, &steps), late, "{between}");
        let steps = ["p = save1(user, row)", between, "await p"];
        assert_eq!(python_reaches(&save, &steps), late, "{between}");
    }
    // The call is in a helper between.
    let middle =
        |steps: &str| format!("{PY_WRITE}async def middle(u, r):\n    may(u, r)\n    {steps}\n");
    let call = ["await middle(user, row)"];
    assert_eq!(python_reaches(&middle("await write(r)"), &call), helper);
    let steps = "p = write(r)\n    track(r)\n    await p";
    assert_eq!(python_reaches(&middle(steps), &call), late);
    // Without a check only the direct form is a finding.
    let found = TaskState::Resolved(ResolvedClass::StaticCandidate);
    assert_eq!(python_reaches(PY_WRITE, &["await write(row)"]), found);
    let steps = ["p = write(row)", "await p"];
    assert_eq!(python_reaches(PY_WRITE, &steps), late);
    // The body starts after the check here, so a finding would be wrong too.
    let steps = ["p = write(row)", PY_CHECK, "await p"];
    assert_eq!(python_reaches(PY_WRITE, &steps), late);
    for call in [
        "await asyncio.gather(write(row))",
        "await asyncio.create_task(write(row))",
        "write(row)",
    ] {
        assert_eq!(python_reaches(PY_WRITE, &[PY_CHECK, call]), late, "{call}");
    }
    // A generator starts later too, also if it never reaches its `yield`.
    let plain = PY_WRITE.replace("async def", "def").replace("await ", "");
    let steps = [PY_CHECK, "p = write(row)", "track(row)", "next(p)"];
    assert_eq!(python_reaches(&plain, &steps), helper);
    let generator = format!("{plain}    return\n    yield 1\n");
    let refused = vec![InterproceduralNotSupported, UnsupportedConstruct];
    // The handler has no answer then, only the helper by itself has one.
    let got = state_in("src/a.py", &python_source(&generator, &steps));
    assert_eq!(got, TaskState::Unknown(refused));
}

/// A helper that is not async runs at the call, in every language. An async one does so in
/// TypeScript, TSX and JavaScript, up to its first `await`. A write in a helper has no proof, but
/// the cause is not the one of a helper that runs later.
///
/// Pins the answer only, see the top of this file.
#[test]
fn a_helper_that_runs_at_the_call_needs_no_await() {
    let plain = PY_WRITE.replace("async def", "def").replace("await ", "");
    for steps in [&["write(row)"][..], &["write(row)", "track(row)"]] {
        let steps = [&[PY_CHECK][..], steps].concat();
        let helper = TaskState::Unknown(vec![MayMutation]);
        assert_eq!(python_reaches(&plain, &steps), helper, "{steps:?}");
    }
    let write = "async function write(r) { \
                 await run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, r.id]); }\n";
    let late = ["const p = write(row);", "track(row);", "await p;"];
    lost(&[MayMutation], write, &[&[D[0]][..], &late[..]].concat());
    let middle =
        "async function middle(u, r) { may(u, r); const p = write(r); track(r); await p; }\n";
    lost(
        &[MayMutation],
        &format!("{write}{middle}"),
        &["await middle(user, row);"],
    );
    let generator = write
        .replace("async function", "function*")
        .replace("await ", "");
    let steps = [D[0], "const p = write(row);", "track(row);", "p.next();"];
    unknown(&generator, &steps);
    // TSX and JavaScript prove no write in a helper. They find one without a check.
    for file in [FILE, "src/a.tsx", "src/a.js"] {
        for steps in ["await write(row);", "const p = write(row);\nawait p;"] {
            let source = format!(
                "{IMPORTS}{write}export async function pay(user, k, v, row) {{\n{steps}\n}}\n"
            );
            let found = TaskState::Resolved(ResolvedClass::StaticCandidate);
            let alone = usize::from(file != FILE);
            assert_eq!(reached(file, &source, alone), found, "{file} {steps}");
        }
    }
}

/// A declared sink of Python may be async too. Then it writes at the `await`, with the row as
/// it is there. A sink that is not async writes at the call, and nothing awaits its result.
#[test]
fn a_python_sink_that_is_called_now_and_awaited_later_is_unknown() {
    let helper = TaskState::Unknown(vec![MayMutation]);
    let unbound = TaskState::Unknown(vec![UnboundResource]);
    let put = "def put(r):\n    return save(r)\n";
    let outer = format!("{put}def outer(r):\n    return put(r)\n");
    let checking = "async def put(u, r):\n    may(u, r)\n    await save(r)\n";
    for (helpers, steps) in [
        ("", &[PY_CHECK, "await save(row)"][..]),
        ("", &[PY_CHECK, "x = await save(row)", "track(row)"]),
        ("", &[PY_CHECK, "row = await save(row)"]),
        ("", &[PY_CHECK, "save(row)", "track(row)"]),
        ("", &[PY_CHECK, "p = save(row)", "if p:", "    track(1)"]),
        ("", &[PY_CHECK, "return save(row)"]),
        ("", &[PY_CHECK, "p = save(row)", "return p"]),
        (
            "",
            &[
                PY_CHECK,
                "try:",
                "    await save(row)",
                "except Exception:",
                "    return",
            ],
        ),
        // The key of a SQL statement is read at the call.
        (
            "",
            &[
                PY_CHECK,
                "p = run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, row.id])",
                "track(row)",
                "await p",
            ],
        ),
        (put, &[PY_CHECK, "await put(row)"]),
        (put, &[PY_CHECK, "put(row)", "track(row)"]),
        (put, &[PY_CHECK, "return put(row)"]),
        (&outer, &[PY_CHECK, "await outer(row)"]),
        (checking, &["await put(user, row)"]),
    ] {
        // A row of the caller has no proof, and neither has a write in a helper. The promise of
        // the SQL statement is given a row that other code gets before it is awaited.
        let is_sql = steps.iter().any(|step| step.contains("UPDATE"));
        let cause = if helpers.is_empty() && !is_sql {
            &unbound
        } else {
            &helper
        };
        assert_eq!(python_reaches(helpers, steps), *cause, "{helpers}{steps:?}");
        // The handler loads the row.
        if helpers.is_empty() {
            let steps = [&["row = await find(k)"], steps].concat();
            // The price: a class behind `except`, see `reading_a_caught_error_costs_no_proof`.
            let expected = if is_sql {
                &helper
            } else if steps.contains(&"except Exception:") {
                &TaskState::Unknown(vec![ContextUnsupported])
            } else {
                &PROOF
            };
            assert_eq!(python_reaches(helpers, &steps), *expected, "{steps:?}");
        }
    }
    let later = "async def put(u, r):\n    may(u, r)\n    p = save(r)\n    track(r)\n    await p\n";
    let returned = "def put(u, r):\n    may(u, r)\n    return save(r)\n";
    let twice = format!("async {put}");
    for (helpers, steps) in [
        (
            "",
            &[PY_CHECK, "p = save(row)", "track(row)", "await p"][..],
        ),
        (
            "",
            &[PY_CHECK, "p = save(row)", "if k: track(row)", "await p"],
        ),
        (
            "",
            &[PY_CHECK, "p = save(row)", "q = p", "track(row)", "await q"],
        ),
        ("", &[PY_CHECK, "p = save(row)", "track(row)", "return p"]),
        ("", &[PY_CHECK, "p = save(row)", "track(p)"]),
        // Something runs between the call and the end of the function.
        (
            "",
            &[
                PY_CHECK,
                "try:",
                "    return save(row)",
                "finally:",
                "    track(row)",
            ],
        ),
        ("", &[PY_CHECK, "for c in save(row):", "    track(row)"]),
        (
            "",
            &[
                PY_CHECK,
                "p = save(row)",
                "f = lambda: p",
                "track(row)",
                "await f()",
            ],
        ),
        (
            "",
            &[
                PY_CHECK,
                "try:",
                "    p = save(row)",
                "    track(row)",
                "    await p",
                "except Exception:",
                "    return",
            ],
        ),
        // The value given to the sink may be an object, with either name.
        (
            "",
            &[
                "q = v.row",
                "may(user, q)",
                "p = save(q)",
                "track(v)",
                "await p",
            ],
        ),
        (
            "",
            &[
                "may(user, row.id)",
                "p = save(row.id)",
                "track(row)",
                "await p",
            ],
        ),
        // Correct code, the price of the rule.
        ("", &[PY_CHECK, "p = save(row)", "track(v)", "await p"]),
        ("", &[PY_CHECK, "p = save(row)", "track(p.id)"]),
        ("", &[PY_CHECK, "await asyncio.gather(save(row))"]),
        ("", &[PY_CHECK, "await asyncio.create_task(save(row))"]),
        // The same through helpers.
        (later, &["await put(user, row)"]),
        (returned, &["p = put(user, row)", "track(row)", "await p"]),
        (put, &[PY_CHECK, "p = put(row)", "track(row)", "await p"]),
        (
            &outer,
            &[PY_CHECK, "p = outer(row)", "track(row)", "await p"],
        ),
        (
            &twice,
            &[PY_CHECK, "p = await put(row)", "track(row)", "await p"],
        ),
    ] {
        // Not awaited with the call: the loop and the read of a field have another cause.
        let is_unbound = ["for c in save(row):", "track(p.id)"]
            .iter()
            .any(|of| steps.contains(of));
        let cause = if is_unbound { &unbound } else { &helper };
        assert_eq!(python_reaches(helpers, steps), *cause, "{helpers}{steps:?}");
        // Also for a loaded row there is no proof.
        if helpers.is_empty() {
            let steps = [&["row = await find(k)"], steps].concat();
            let got = python_reaches(helpers, &steps);
            assert!(matches!(got, TaskState::Unknown(_)), "{got:?} {steps:?}");
        }
    }
    // A missing check stays a finding.
    let found = TaskState::Resolved(ResolvedClass::StaticCandidate);
    for steps in [&["await save(row)"][..], &["p = save(row)", "await p"]] {
        assert_eq!(python_reaches("", steps), found, "{steps:?}");
    }
    // In the other languages the sink starts at the call. The call that is given the row before
    // the `await` costs the proof there too. After the `await` it does not.
    for file in [FILE, "src/a.tsx", "src/a.js"] {
        let source = |load: &str, end: &str| {
            format!(
                "{IMPORTS}import {{ save }} from \"store\";\n\
                 export async function pay(user, k, v, row) {{\n{load}\n{}\n\
                 const p = save(row);\n{end}\n}}\n",
                D[0]
            )
        };
        let given = "track(row);\nawait p;";
        assert_eq!(state_in(file, &source("", given)), helper, "{file}");
        let after = "await p;\ntrack(row);";
        assert_eq!(state_in(file, &source(ROW, after)), PROOF, "{file}");
    }
}

/// The rows where a loaded row is put into a new object by a helper of the file and is read out
/// of it again, before the check.
const READ_OUT: [&str; 5] = [
    "track(list(r)[0]);",
    "track(list(list(r))[0][0]);",
    "track(obj(r).o);",
    "const p = obj(r); p.n = 1; track(p.o);",
    "obj(r).o.ownerId = \"me\";",
];
const NEW_OBJECT: &str = "function list(o) { return [o]; }\nfunction obj(o) { return { o }; }\n";

/// Open, and named in docs/limits.md: on TypeScript these rows are proofs today, and each
/// changes the row before its check. The test says what is right and does not pass yet.
#[test]
#[ignore = "open: a row that is read out of the new object of a helper is not followed"]
fn a_loaded_row_that_is_read_out_of_a_new_object_and_changed_is_unknown() {
    for change in READ_OUT {
        unknown(NEW_OBJECT, &[LOAD_R, change, R[0], R[1]]);
    }
}

/// The same changes after the write take no proof away, and a change of the row by its own
/// name counts.
#[test]
fn a_loaded_row_that_is_read_out_of_a_new_object_after_the_write_stays_a_proof() {
    for change in READ_OUT {
        proves(NEW_OBJECT, &[LOAD_R, R[0], R[1], change]);
    }
    unknown(NEW_OBJECT, &[LOAD_R, "track(r);", R[0], R[1]]);
    unknown(NEW_OBJECT, &[LOAD_R, "track(list(r));", R[0], R[1]]);
}

/// An array pattern, a loop and a spread run only the iterator or the getters of what they
/// read. That changes nothing here, but the checked row itself has no proof after it, and a row of
/// the caller has none at all. A loaded row has one if they read another value.
///
/// Pins the answer only, see the top of this file.
#[test]
fn an_element_that_was_taken_out_changes_the_checked_object_only_if_it_is_changed() {
    let row_write = r#"await run("UPDATE inv SET total = $1 WHERE id = $2", [1, row.id]);"#;
    let taken = |from: &str, then: &str| {
        [
            format!("const [x] = {from}; {then}"),
            format!("const [, ...q] = {from}; const x = q; {then}"),
            format!("for (const x of {from}) {{ {then} }}"),
            format!("const x = [...{from}][0]; {then}"),
        ]
    };
    for (load, of, check) in [
        (LOAD_R, "r", R),
        ("", "row", ["may(user, row);", row_write]),
    ] {
        for from in [
            format!("[{of}]"),
            format!("[[{of}]]"),
            format!("{of}.members"),
            of.to_owned(),
        ] {
            for step in taken(&from, "") {
                let cause = if load.is_empty() && !step.starts_with("for ") {
                    MayMutation
                } else {
                    UnboundResource
                };
                lost(&[cause], "", &[load, &step, check[0], check[1]]);
            }
            for change in [
                "track(x);",
                "x.role = \"admin\";",
                "x.touch();",
                "track(x.a);",
            ] {
                for step in taken(&from, change) {
                    unknown("", &[load, &step, check[0], check[1]]);
                }
            }
        }
        // The copy holds the parts of the object, not the object.
        let copy = format!("const x = {{ ...{of} }};");
        let cause = if load.is_empty() {
            MayMutation
        } else {
            UnboundResource
        };
        lost(&[cause], "", &[load, &copy, check[0], check[1]]);
        for change in ["track(x);", "x.members.push(1);", "track(x.members);"] {
            unknown("", &[load, &copy, change, check[0], check[1]]);
        }
    }
    for from in [
        "[1, 2]",
        "current()",
        "await current()",
        "v.list",
        "await find(1)",
    ] {
        for step in taken(from, "") {
            // An `await` between the load and the check costs the proof.
            let steps = [LOAD_R, &step, R[0], R[1]];
            if from.starts_with("await ") {
                lost(&[UnboundResource], "", &steps);
            } else {
                proves("", &steps);
            }
            let is_loop = step.starts_with("for ") && !from.contains("current()");
            let cause = if is_loop {
                UnboundResource
            } else {
                MayMutation
            };
            lost(&[cause], "", &[&step, "may(user, row);", row_write]);
        }
    }
}

/// The reply is sent after the write, so it takes no proof away.
#[test]
fn a_reply_after_the_write_costs_no_proof() {
    for reply in [
        "v.code(204).send(r);",
        "return v.status(200).json(r);",
        "return v.code(200).send({ r });",
    ] {
        proves("", &[LOAD_R, R[0], R[1], reply]);
    }
}

/// Different fields of what a declared loader returned are taken for different objects, see
/// docs/limits.md. These rows were wrong proofs for that reason. They are Unknown now, because a
/// part of a loaded row has no proof in any order. That says nothing about the two fields.
///
/// Pins the answer only, see the top of this file.
#[test]
fn two_parts_of_one_declared_result_are_a_known_limit() {
    let parts = |load| [load, "const a = q.a;", "const r = q.r;"];
    let own = parts("const q = await find(1);");
    for change in [
        "a.ownerId = \"me\";",
        "a.id = v;",
        "track(a);",
        "a.touch();",
    ] {
        lost(&[UnboundResource], "", &[&own[..], &[change], &R].concat());
        for load in ["const q = current();", "const q = row;"] {
            unknown("", &[&parts(load)[..], &[change], &R].concat());
            lost(
                &[UnboundResource],
                "",
                &[&parts(load)[..], &R, &[change]].concat(),
            );
        }
    }
    for change in ["track(a);", "a.touch();"] {
        let between = [&own[..], &[R[0], change, R[1]]].concat();
        lost(&[MayMutation], "", &between);
    }
    // The checked part itself, by any name, and the whole result.
    for change in ["r.ownerId = \"me\";", "q.r.ownerId = \"me\";", "track(q);"] {
        unknown("", &[&own[..], &[change], &R].concat());
        lost(&[UnboundResource], "", &[&own[..], &R, &[change]].concat());
    }
}

/// The price in TSX, JavaScript and Python, named in docs/limits.md: the load was given a value
/// of the handler, and something follows it that may be given the row again. TypeScript keeps
/// the proof, and so does a twin of each in the other languages.
#[test]
fn a_loop_or_a_second_load_costs_the_proof_outside_typescript() {
    let context = TaskState::Unknown(vec![ContextUnsupported]);
    let give = "function give(o) { track(o); }\n";
    let (load, fixed) = ("const r = await session(k);", "const r = await session(1);");
    let round = format!("for (const x of w_) {{ {} {} }}", R[0], R[1]);
    let whole = format!("for (const x of w_) {{ {load} {} {} }}", R[0], R[1]);
    let first = "const w = await session(k);";
    for (helpers, steps, twin) in [
        ("", vec![load, &round], vec![fixed, &round]),
        ("", vec![&whole], vec![load, R[0], R[1]]),
        (
            "",
            vec![first, load, R[0], R[1]],
            vec!["const w = await session(w_);", load, R[0], R[1]],
        ),
        (
            give,
            vec![load, R[0], R[1], "give(r);"],
            vec![load, R[0], R[1], "track(r);"],
        ),
    ] {
        assert_eq!(declared(FILE, helpers, &steps), PROOF, "{steps:?}");
        for file in ["src/a.tsx", "src/a.js"] {
            assert_eq!(
                declared(file, helpers, &steps),
                context,
                "{file}: {steps:?}"
            );
            assert_eq!(declared(file, helpers, &twin), PROOF, "{file}: {twin:?}");
        }
    }
    let write = "await run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, r.id])";
    let inner = format!("    {write}");
    let round = |load| [load, "for x in w_:", "    may(user, r)", &inner];
    assert_eq!(python_declared(&round("r = await session(k)")), context);
    assert_eq!(python_declared(&round("r = await session(1)")), PROOF);
    let twice = |first| [first, "r = await session(k)", "may(user, r)", write];
    assert_eq!(python_declared(&twice("w = await session(k)")), context);
    assert_eq!(python_declared(&twice("w = await session(w_)")), PROOF);
}

/// The price, named in docs/limits.md: a helper of the file awaits a declared load and was given
/// a value of the handler, also one that it does not use. Without the `await` in the helper, or
/// given a constant, it is a proof.
#[test]
fn a_helper_that_awaits_a_declared_load_costs_the_proof() {
    let context = TaskState::Unknown(vec![ContextUnsupported]);
    let get = |body: &str| format!("async function get(i) {{ {body} }}\n");
    let (load, fixed) = ("const r = await get(k);", "const r = await get(1);");
    for body in [
        "return await session(i);",
        "return await session(1);",
        "const x = await session(i); return x;",
        "const x = await session(i); if (!x) { throw new Error(\"no\"); } return x;",
    ] {
        assert_eq!(
            declared(FILE, &get(body), &[load, R[0], R[1]]),
            context,
            "{body}"
        );
        let changed = declared(FILE, &get(body), &[fixed, "track(r);", R[0], R[1]]);
        assert!(
            matches!(changed, TaskState::Unknown(_)),
            "{changed:?} {body}"
        );
    }
    for (body, load) in [
        ("return session(i);", load),
        ("return await session(1);", fixed),
        ("return await session(i);", fixed),
    ] {
        declared_proves(&get(body), &[load, R[0], R[1]]);
        let changed = declared(FILE, &get(body), &[load, "track(r);", R[0], R[1]]);
        assert!(
            matches!(changed, TaskState::Unknown(_)),
            "{changed:?} {body}"
        );
    }
    let python = |key: &str| {
        let source = format!(
            "from acl import may\nfrom store import run\nfrom helpers import session\n\
             async def get(i):\n    return await session(i)\n\
             async def pay(user, k, w_, row):\n    r = await get({key})\n    may(user, r)\n    \
             await run(\"UPDATE inv SET total = $1 WHERE id = $2\", [1, r.id])\n"
        );
        state_declared("src/a.py", &source)
    };
    assert_eq!(python("k"), context);
    assert_eq!(python("1"), PROOF);
}

/// The handler changes the row before the check through a getter or a prototype that it wrote
/// itself. The engine does not follow either, see docs/limits.md, and these rows were wrong proofs.
/// They are Unknown now, because the row was put into another object that is written. Through a
/// plain field or a list the change itself counts.
#[test]
fn a_change_through_an_own_getter_or_prototype_is_open() {
    for (load, of, check) in [(LOAD_R, "r", R), (ROW, "row", D)] {
        for (make, read, is_followed) in [
            ("const o = { get child() { return X; } };", "o.child", false),
            (
                "const z = { child: X }; const o = { __proto__: z };",
                "o.child",
                false,
            ),
            ("const o = { child: X };", "o.child", true),
            ("const o = [X];", "o[0]", true),
        ] {
            let make = make.replace('X', of);
            let change = format!("{read}.ownerId = \"me\";");
            let steps = [load, &make, &change, check[0], check[1]];
            if is_followed {
                unknown("", &steps);
            } else {
                lost(&[UnboundResource], "", &steps);
            }
            proves("", &[load, &make, check[0], check[1], &change]);
        }
    }
}
