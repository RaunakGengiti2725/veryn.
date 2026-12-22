//! A call of a function of the same file with a spread argument, as in `can(user, ...xs)`.
//! The spread may stand for any number of arguments, so it is not known which argument is
//! at which parameter. No check of such a function may be credited to an argument, and no
//! write of it may be missed. All sources are inert synthetic text analyzed in memory.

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
principal = "param:0"
[[guard]]
callee = { import = "policies", name = "authorize" }
kind = "throws"
establishes = { pred = "Can", args = ["arg:0", "arg:2"] }
[[implies]]
from = "Can(p, r)"
to = "Allowed(p, 'share', r)"
[[implies]]
from = "Can(p, r)"
to = "Allowed(p, 'update', r)"
[[sink]]
callee = { import = "models", name = "share" }
action = "share"
resource = "arg:0"
"#;
/// Unknown code alone does not end a check here, only a write to a field does.
const ONLY_FIELD_WRITE: &str = r#"[[predicate]]
name = "Can"
invalidated_by = ["field_write"]
[[predicate]]
name = "Allowed"
invalidated_by = ["field_write"]
"#;

const CAN: &str = "function can(u, a, d) { authorize(u, a, d); }\n";
/// The resource comes before the action.
const CAN_ROW_FIRST: &str = "function can(u, d, a) { authorize(u, a, d); }\n";
const MARK: &str = "function mark(a, d) { d.id = 2; }\n";
const PUT: &str = "function put(a, d) { d.owner = a; }\n";
const CHECK: &str = r#"authorize(user, "share", doc);"#;
const SHARE: &str = "share(doc);";

/// Every obligation with the function it is reported for, and whether `run` has a located
/// `UnsupportedConstruct`.
fn analyze(extra: &str, source: &str) -> (Vec<(String, TaskState)>, bool) {
    let path = RepoPath::new(FILE).unwrap();
    let route = route_for(&path, classify_project_path(&path));
    let snapshot = ProjectSnapshot::new(
        Some(PolicySource::new(
            RepoPath::new("veryn.policy.toml").unwrap(),
            [POLICY, extra].concat(),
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
    let report = report.analysis().unwrap();
    let located = report.unknowns.iter().any(|unknown| {
        unknown.cause == UnknownCause::UnsupportedConstruct
            && unknown.at.is_some()
            && unknown
                .function
                .as_ref()
                .is_some_and(|key| key.qualified_symbol() == "run")
    });
    let states = report
        .obligations
        .iter()
        .map(|found| {
            let root = &found.task.obligation.slice_root;
            (root.qualified_symbol().to_owned(), found.task.state.clone())
        })
        .collect();
    (states, located)
}

fn source(helpers: &str, steps: &[&str]) -> String {
    let steps = steps.join("\n");
    format!(
        "import {{ authorize }} from \"policies\";\nimport {{ share }} from \"models\";\n\
         import {{ mystery }} from \"helpers\";\n{helpers}\
         export async function run(user, doc, flag, act, ws) {{\n{steps}\n}}\n"
    )
}

/// The states of `run`.
fn states(extra: &str, helpers: &str, steps: &[&str]) -> Vec<TaskState> {
    analyze(extra, &source(helpers, steps))
        .0
        .into_iter()
        .filter(|(root, _)| root == "run")
        .map(|(_, state)| state)
        .collect()
}

/// The state of the only obligation of `run`, so that no other one goes unseen.
#[track_caller]
fn state(extra: &str, helpers: &str, steps: &[&str]) -> TaskState {
    let mut found = states(extra, helpers, steps);
    assert_eq!(found.len(), 1, "{helpers}{steps:#?}\n{found:?}");
    found.remove(0)
}

#[track_caller]
fn proves(helpers: &str, steps: &[&str]) {
    assert_eq!(state("", helpers, steps), PROOF, "{helpers}{steps:#?}");
}

/// Unknown or a finding, both are right for code without a check of the row.
#[track_caller]
fn not_proved(helpers: &str, steps: &[&str]) {
    assert_ne!(state("", helpers, steps), PROOF, "{helpers}{steps:#?}");
}

/// For correct code. A finding would be a wrong one.
#[track_caller]
fn unknown(helpers: &str, steps: &[&str]) {
    let state = state("", helpers, steps);
    assert!(
        matches!(state, TaskState::Unknown(_)),
        "{helpers}{steps:#?}\n{state:?}"
    );
}

/// `d` is `act` and `doc` is one argument too many, so the check is not one of `doc`.
#[test]
fn spread_moves_the_row_out_of_the_check() {
    proves(CAN, &[r#"can(user, "share", doc);"#, SHARE]);
    not_proved(CAN, &[r#"can(user, "share", act);"#, SHARE]);
    for call in [
        r#"can(user, ...["share", act], doc);"#,
        r#"const xs = ["share", act]; can(user, ...xs, doc);"#,
        "can(user, ...[], doc);",
        "can(user, ...act, doc);",
        r#"can(...[user, "share"], act, doc);"#,
    ] {
        not_proved(CAN, &[call, SHARE]);
    }
}

#[test]
fn spread_moves_the_row_through_two_helpers() {
    let may = [CAN, "function may(u, a, d) { can(u, a, d); }\n"].concat();
    proves(&may, &[r#"may(user, "share", doc);"#, SHARE]);
    not_proved(&may, &[r#"may(user, ...["share", act], doc);"#, SHARE]);
    // The spread stands in the helper between the two.
    let inside = [CAN, "function may(u, a, d) { can(u, ...a, d); }\n"].concat();
    not_proved(&inside, &[r#"may(user, ["share", act], doc);"#, SHARE]);
}

/// The function is one of the handler.
#[test]
fn spread_moves_the_row_of_a_nested_function() {
    for can in [
        "const can = (u, a, d) => { authorize(u, a, d); };",
        "let can = (u, a, d) => { authorize(u, a, d); };",
        "const can = function (u, a, d) { authorize(u, a, d); };",
        "function can(u, a, d) { authorize(u, a, d); }",
    ] {
        not_proved("", &[can, r#"can(user, ...["share", act], doc);"#, SHARE]);
    }
    proves(
        "",
        &[
            "const can = (u, a, d) => { authorize(u, a, d); };",
            r#"can(user, "share", doc);"#,
            SHARE,
        ],
    );
}

#[test]
fn spread_holds_the_action() {
    proves(CAN_ROW_FIRST, &[r#"can(user, doc, "share");"#, SHARE]);
    not_proved(CAN_ROW_FIRST, &[r#"can(user, doc, ...["update"]);"#, SHARE]);
}

/// Correct code. The check is not credited, but nothing says that it is missing either.
#[test]
fn correct_call_with_a_spread_is_unknown() {
    unknown(CAN, &[r#"can(...[], user, "share", doc);"#, SHARE]);
    unknown(CAN, &[r#"can(user, ...["share"], doc);"#, SHARE]);
    unknown(CAN, &[r#"can(user, "share", ...[doc]);"#, SHARE]);
    let kept = r#"const xs = [user, "share", doc]; can(...xs);"#;
    unknown(CAN, &[kept, SHARE]);
    // The spread stands after everything that the check reads.
    unknown(
        CAN_ROW_FIRST,
        &[r#"can(user, doc, "share", ...act);"#, SHARE],
    );
}

/// One call with a spread takes the summary away, so a correct call of the same helper loses
/// its proof too. Other helpers keep theirs.
#[test]
fn one_spread_call_costs_every_call_of_that_helper() {
    let steps = [r#"can(user, "share", doc);"#, SHARE];
    let other = |body: &str| format!("{CAN}{MARK}export function go(user, xs) {{ {body} }}\n");
    proves(&other("can(user, 1, xs);"), &steps);
    unknown(&other("can(user, ...xs);"), &steps);
    unknown(&other("can(user, 1, ...xs);"), &steps);
    proves(&other("mark(...xs);"), &steps);
    // A copy into an object or an array is no spread argument.
    proves(&other("can(user, 1, { ...xs });"), &steps);
    proves(&other("can(user, 1, [...xs]);"), &steps);
    // The call with the spread stands in a function of the handler itself.
    let nested = r#"const later = () => { can(user, ...["share", act], doc); };"#;
    unknown(CAN, &[nested, steps[0], steps[1]]);
    let plain = r#"const later = () => { can(user, "share", doc); };"#;
    proves(CAN, &[plain, steps[0], steps[1]]);
}

/// A guard of the policy that is called with a spread itself.
#[test]
fn spread_in_a_direct_guard_call() {
    proves("", &[CHECK, SHARE]);
    not_proved("", &[r#"authorize(user, ...["share", act], doc);"#, SHARE]);
}

/// The write of the helper goes to an element of the spread or to a moved argument.
#[test]
fn write_through_a_spread_is_not_missed() {
    // Before the check the row is changed too. After the write the same call costs nothing.
    unknown(MARK, &["mark(flag, doc);", CHECK, SHARE]);
    proves(MARK, &[CHECK, SHARE, "mark(flag, doc);"]);
    for change in [
        "mark(flag, doc);",
        "mark(...[], flag, doc);",
        "mark(...[flag, doc], act);",
        "const xs = [flag, doc]; mark(...xs, act);",
        "const xs = [flag, doc]; mark(...xs);",
        "mark(flag, ...[doc]);",
    ] {
        not_proved(MARK, &[CHECK, change, SHARE]);
    }
    let one = "function mark(d) { d.id = 2; }\n";
    not_proved(one, &[CHECK, "const xs = [doc]; mark(...xs);", SHARE]);
}

/// A closure called by a second name writes its first parameter. With the spread first,
/// that parameter may be the row, although by position the row is the second argument.
#[test]
fn write_of_a_closure_through_a_spread_is_not_missed() {
    let closure = "const g = (d, e) => { d.id = 2; };";
    // No call of a closure by a second name is proved here, with or without a spread, so
    // the twin has no call. `own_writes` has twins with the call.
    proves("", &[closure, "const h = g;", CHECK, SHARE]);
    for change in [
        "const xs = []; h(...xs, doc, flag);",
        "h(...[], doc, flag);",
        "const xs = [doc]; h(...xs, flag);",
    ] {
        not_proved("", &[closure, "const h = g;", CHECK, change, SHARE]);
    }
}

/// By its position the write would go to the literal, after the row was checked in an
/// argument of the same call.
#[test]
fn write_after_a_check_in_the_same_call() {
    let share = "share(act);";
    let change = r#"put(...[flag, act], {}, authorize(user, "share", act));"#;
    not_proved(PUT, &[change, share]);
}

#[test]
fn only_a_field_write_ends_the_check() {
    let check = r#"authorize(user, "share", act);"#;
    let run = |change: &str| state(ONLY_FIELD_WRITE, PUT, &[check, change, "share(act);"]);
    assert_eq!(run("mystery(flag);"), PROOF);
    assert_ne!(run("put(flag, act);"), PROOF);
    assert_ne!(run("put(...[flag, act]);"), PROOF);
    assert_ne!(run("const xs = [flag, act]; put(...xs);"), PROOF);
}

/// The helper or the constructor writes to an element of the spread, at once or after an
/// `await`. The change after the write is the twin and costs nothing.
#[test]
fn only_a_field_write_to_an_element_ends_the_check() {
    let now = "d.id = 2;";
    let late = "(async () => { await 0; d.id = 2; })();";
    for write in [now, late] {
        for (helpers, call) in [
            (format!("function set(a, d) {{ {write} }}\n"), "set"),
            (
                format!("class Row {{ constructor(a, d) {{ {write} }} }}\n"),
                "new Row",
            ),
        ] {
            for (made, row) in [("", "ws"), ("const own = { id: 1 };", "own")] {
                let check = format!(r#"authorize(user, "share", {row});"#);
                let share = format!("share({row});");
                let change = format!("{call}(...[flag, {row}]); await 0;");
                let run = |steps: &[&str]| state(ONLY_FIELD_WRITE, &helpers, steps);
                assert_ne!(
                    run(&[made, &check, &change, &share]),
                    PROOF,
                    "{helpers}{row}"
                );
                assert_eq!(
                    run(&[made, &check, &share, &change]),
                    PROOF,
                    "{helpers}{row}"
                );
            }
        }
    }
}

/// `this` is another object, but the constructor writes to its second parameter.
#[test]
fn constructor_with_a_spread() {
    let class = "class Row { constructor(a, d) { d.id = 2; } }\n";
    not_proved(class, &[CHECK, "new Row(...[flag, doc], {});", SHARE]);
    not_proved(
        class,
        &[CHECK, "const xs = [flag, doc]; new Row(...xs);", SHARE],
    );
}

/// The function changes what it captured, however it is called.
#[test]
fn nested_function_changes_a_captured_object() {
    for (made, row) in [("", "doc"), ("const own = { id: 1 };", "own")] {
        let check = format!(r#"authorize(user, "share", {row});"#);
        let share = format!("share({row});");
        let mark = format!("const mark = (a) => {{ {row}.id = act; }};");
        not_proved("", &[made, &mark, &check, "mark(...[]);", &share]);
        not_proved("", &[made, &mark, &check, "mark(...[flag]);", &share]);
    }
}

/// The write stands in the helper. It is not reported for `run` if the call has a spread,
/// so the call itself has to be named, and the helper alone is never a proof.
#[test]
fn write_in_the_helper_is_not_silent() {
    let save = "function save(u, d) { authorize(u, \"share\", d); share(d); }\n";
    let put = "function put(a, d) { share(d); }\n";
    for (helpers, steps) in [
        (put, vec![CHECK, "put(...[flag, act], doc);"]),
        (
            put,
            vec![CHECK, "put(flag, doc);", "put(...[flag, act], doc);"],
        ),
        (save, vec!["save(user, doc);", "save(...[user, act], doc);"]),
    ] {
        let (found, located) = analyze("", &source(helpers, &steps));
        assert!(located, "{helpers}{steps:#?}");
        assert!(!found.is_empty(), "{helpers}{steps:#?}");
        assert!(
            found.iter().all(|(_, state)| *state != PROOF),
            "{helpers}{steps:#?}\n{found:?}"
        );
    }
}

/// `run` is correct. The spread stands in another function. A helper with the check and the
/// write is Unknown without a spread too, a helper with only the write is a proof.
#[test]
fn correct_write_in_the_helper_is_no_finding() {
    let save = "function save(u, d) { authorize(u, \"share\", d); share(d); }\n";
    let put = "function put(a, d) { share(d); }\n";
    for (helper, name, steps, proof) in [
        (save, "save", vec!["save(user, doc);"], false),
        (put, "put", vec![CHECK, "put(flag, doc);"], true),
    ] {
        let go =
            |args: &str| format!("{helper}export function go(user, xs) {{ {name}({args}); }}\n");
        let plain = state("", &go("user, xs"), &steps);
        if proof {
            assert_eq!(plain, PROOF, "{name}");
        } else {
            assert!(matches!(plain, TaskState::Unknown(_)), "{name} {plain:?}");
        }
        let spread = analyze("", &source(&go("...xs"), &steps)).0;
        assert!(spread.iter().any(|(root, _)| root == "run"), "{name}");
        for (root, state) in spread {
            assert!(
                matches!(state, TaskState::Unknown(_)),
                "{name} {root} {state:?}"
            );
        }
    }
}

/// The helper runs a function that it finds in the spread. `CHANGE` changes the row, and
/// the twin does nothing.
#[test]
fn helper_runs_a_function_from_a_spread() {
    let start = "const start = (f) => f();\n";
    let each = "function each(x, f) { x.each(f); }\n";
    for (helpers, first, call) in [
        (start, "const xs = [CHANGE];", "start(...xs);"),
        (each, "", "each(...[ws, CHANGE]);"),
        (
            "",
            "const fwd = (x, f) => { x.each(f); };",
            "fwd(...[ws, CHANGE]);",
        ),
        (
            "",
            "const fwd = (f) => { ws.each(f); };",
            "fwd(...[CHANGE]);",
        ),
        (
            "function fwd(a, b) { mystery(a, b); }\n",
            "",
            "fwd(...[ws, CHANGE]);",
        ),
    ] {
        let with = |step: &str, f: &str| step.replace("CHANGE", f);
        let change = "() => { doc.id = act; }";
        let (made, go) = (with(first, change), with(call, change));
        not_proved(helpers, &[&made, CHECK, &go, SHARE]);
        // The call may keep the function, so it can run later.
        not_proved(helpers, &[&made, &go, CHECK, "mystery(ws);", SHARE]);
    }
}

/// The helper only stores the function in an object, and a later call finds it there.
#[test]
fn helper_stores_a_function_from_a_spread() {
    let store = "a.f = f;";
    let module = format!("function put(a, f) {{ {store} }}\n");
    let nested = format!("const put = (a, f) => {{ {store} }};");
    for (helpers, first) in [(module.as_str(), ""), ("", nested.as_str())] {
        let holder = "const box = {};";
        let change = "put(...[box, () => { doc.id = act; }]);";
        let steps = [first, holder, change, CHECK, "mystery(box);", SHARE];
        not_proved(helpers, &steps);
    }
}

/// A function that is made in the helper and given back changes the row later.
#[test]
fn helper_returns_a_function_that_changes_an_element() {
    let make = "function make(a, d) { return () => { d.id = 2; }; }\n";
    let made = "const f = make(...[flag, doc]);";
    not_proved(make, &[made, CHECK, "f();", SHARE]);
    not_proved(make, &[CHECK, made, "mystery(f);", SHARE]);
}
