//! Inert shared-route probes for lexical bindings across loop iterations.
use veryn_core::{
    evidence::UnknownCause::{
        InterproceduralNotSupported, MayMutation, OpaqueCall, UnboundResource, UnsupportedConstruct,
    },
    id::RepoPath,
    ir::{Instr, Operand, Terminator},
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState},
};
use veryn_lang::shared::lower::{Lowered, lower};
use veryn_lang::universal::Grammar::{Javascript, Tsx, Typescript};
use veryn_verify::{bind::shared, cold, policy};

const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const MISSING: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);

/// Checks every row and names every wrong one, so that the first does not hide the others.
fn check_rows(rows: &[(&str, TaskState)]) {
    let wrong = rows
        .iter()
        .flat_map(|(body, expected)| wrong_answers(body, expected.clone(), committed, None))
        .collect::<Vec<_>>();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn check(body: &str, expected: TaskState, inspect: impl Fn(&Lowered)) {
    check_with_js(body, expected, inspect, None);
}

fn check_with_js(
    body: &str,
    expected: TaskState,
    inspect: impl Fn(&Lowered),
    js_gap: Option<&str>,
) {
    let wrong = wrong_answers(body, expected, inspect, js_gap);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// One line for each grammar that does not answer `expected`.
fn wrong_answers(
    body: &str,
    expected: TaskState,
    inspect: impl Fn(&Lowered),
    js_gap: Option<&str>,
) -> Vec<String> {
    let mut wrong = Vec::new();
    for (grammar, file, language) in [
        (Javascript, "cases.js", Language::JavaScript),
        (Typescript, "cases.ts", Language::TypeScript),
        (Tsx, "cases.tsx", Language::TypeScript),
    ] {
        let rules = format!(
            r#"schema_version = 0
[[entrypoint]]
match = {{ file = "{file}", export = "visit" }}
principal = "param:0"
[[guard]]
callee = {{ import = "./auth", name = "requirePublisher" }}
kind = "throws"
establishes = {{ pred = "CanPublish", args = ["arg:0", "arg:1"] }}
[[implies]]
from = "CanPublish(p,r)"
to = "Allowed(p,'publish',r)"
[[sink]]
callee = {{ import = "./store", name = "publish" }}
action = "publish"
resource = "arg:0"
[[loader]]
callee = {{ import = "./store", name = "loadDoc" }}
returns_row = {{ table = "documents", key_arg = 0 }}
"#
        );
        let path = RepoPath::new(file).unwrap();
        let parsed = policy::parse(&rules).unwrap();
        let make = |files| {
            Snapshot::new(
                files,
                Default::default(),
                Default::default(),
                PolicySource::new(RepoPath::new("policy.toml").unwrap(), rules.as_str()),
            )
        };
        let text = format!(
            "import {{ requirePublisher }} from './auth';\nimport {{ publish, loadDoc }} from './store';\nexport function visit(user, doc, cs, cond) {{ {body} }}"
        );
        let case = make([(path.clone(), FileEntry::new(text.as_str(), language))].into());
        let mut inputs = cold::analyze(&make(Default::default())).unwrap().inputs;
        inputs.snapshot = *case.digest();
        let unit = lower(grammar, &path, text.as_bytes()).unwrap();
        if let (Javascript, Some(syntax)) = (grammar, js_gap) {
            rejected_at(&unit, syntax);
        } else {
            inspect(&unit);
        }
        let report = shared::report(grammar, &path, text.as_bytes(), &parsed, inputs).unwrap();
        let [finding] = report.obligations.as_slice() else {
            panic!("{grammar:?} expected one sink for {body}")
        };
        // Where JavaScript has a gap, the gap is the only cause.
        let expected = match (grammar, js_gap) {
            (Javascript, Some(_)) if expected == TaskState::Unknown(vec![OpaqueCall]) => {
                TaskState::Unknown(vec![UnsupportedConstruct])
            }
            _ => expected.clone(),
        };
        if finding.task.state != expected {
            wrong.push(format!(
                "{grammar:?} {:?}, expected {expected:?}: {body}",
                finding.task.state
            ));
        }
    }
    wrong
}

fn committed(unit: &Lowered) {
    assert!(
        unit.bodies.iter().any(|b| b.owner == Some(0)),
        "{:?}",
        unit.gaps
    );
}

fn rejected_at(unit: &Lowered, syntax: &str) {
    let gap = unit
        .gaps
        .iter()
        .find(|g| g.owner == Some(0))
        .unwrap_or_else(|| panic!("expected {syntax} gap in visit"));
    assert_eq!(gap.cause, UnsupportedConstruct);
    assert_eq!(
        unit.inventory.mapped.operations[gap.operation.unwrap()].syntax,
        syntax
    );
}

fn check_loop_body(unit: &Lowered) {
    let ir = &unit.bodies.iter().find(|b| b.owner == Some(0)).unwrap().ir;
    let Terminator::Goto(header) = ir.block(ir.entry()).unwrap().terminator() else {
        panic!("missing loop header")
    };
    let Terminator::Branch { then_, .. } = ir.block(*header).unwrap().terminator() else {
        panic!("missing loop test")
    };
    let body = ir.block(*then_).unwrap();
    assert_eq!(body.terminator(), &Terminator::Goto(*header));
    // The local consumed by publish must receive the result of this trip's load.
    assert!(
        body.instrs().windows(4).any(|w| matches!(w, [
        Instr::Call { dst: fresh, site: load, .. },
        Instr::Assign { dst: local, src: Operand::Local(value) },
        Instr::Assign { dst: arg, src: Operand::Local(read) },
        Instr::Call { site: sink, args, .. }
    ] if load.callee_hint() == "load" && fresh == value && local == read
        && sink.callee_hint() == "publish" && args.as_slice() == [Operand::Local(*arg)])),
        "load and assignment must execute on every trip"
    );
}

#[test]
fn loop_const_alias_of_guarded_value_proves() {
    check_rows(&[
        (
            "for (const c of cs) {const row = loadDoc(c); requirePublisher(user, row); const target = row; publish(target);}",
            PROOF,
        ),
        (
            "for (const c of cs) {const row = loadDoc(c); const target = row; publish(target);}",
            MISSING,
        ),
        // A write of an earlier trip stands between the check and the write of this trip.
        (
            "const row = loadDoc(cond); requirePublisher(user, row); for (const c of cs) {const target = row; publish(target);}",
            TaskState::Unknown(vec![MayMutation]),
        ),
    ]);
}

#[test]
fn loop_const_guard_may_run_zero_times() {
    check(
        "for (const c of cs) { const d = doc; requirePublisher(user, d); } publish(doc);",
        TaskState::Resolved(ResolvedClass::StaticCandidate),
        committed,
    );
}

#[test]
fn loop_const_rebound_each_trip_is_not_proved() {
    check(
        "requirePublisher(user, doc); for (const c of cs) {const target = load(c); publish(target);}",
        TaskState::Unknown(vec![OpaqueCall, UnsupportedConstruct]),
        committed,
    );
    check_rows(&[(
        "const row = loadDoc(cond); requirePublisher(user, row); for (const c of cs) {const target = loadDoc(c); publish(target);}",
        MISSING,
    )]);
}

#[test]
fn loop_const_fact_does_not_cross_trips() {
    check(
        "for (const c of cs) {const t = load(c); publish(t); requirePublisher(user, t);}",
        TaskState::Unknown(vec![OpaqueCall, UnsupportedConstruct]),
        check_loop_body,
    );
    check_rows(&[(
        "for (const c of cs) {const t = loadDoc(c); publish(t); requirePublisher(user, t);}",
        MISSING,
    )]);
}

#[test]
fn loop_const_guarded_each_trip_proves() {
    check_rows(&[
        (
            "for (const c of cs) {const t = loadDoc(c); requirePublisher(user, t); publish(t);}",
            PROOF,
        ),
        (
            "for (const c of cs) {const t = loadDoc(c); publish(t);}",
            MISSING,
        ),
        // A field of an object of the caller is no loaded row.
        (
            "for (const c of cs) {const t = c.id; requirePublisher(user, t); publish(t);}",
            TaskState::Unknown(vec![UnboundResource]),
        ),
        // The policy does not declare `load`, so it may return an object that was changed.
        (
            "for (const c of cs) {const t = load(c); requirePublisher(user, t); publish(t);}",
            TaskState::Unknown(vec![UnboundResource]),
        ),
    ]);
}

#[test]
fn loop_let_without_initializer_stays_unknown() {
    check(
        "for (const c of cs) {let t; t = doc; publish(t);}",
        TaskState::Unknown(vec![UnsupportedConstruct]),
        |unit| rejected_at(unit, "lexical_declaration"),
    );
}

#[test]
fn loop_const_captured_by_closure_stays_unknown() {
    check_with_js(
        "for (const c of cs) {const t = doc; run(() => publish(t));}",
        TaskState::Unknown(vec![InterproceduralNotSupported, UnsupportedConstruct]),
        |unit| rejected_at(unit, "lexical_declaration"),
        Some("arrow_function"),
    );
    check(
        "for (const c of cs) {const t = doc; function later() { publish(t); } run(later);}",
        TaskState::Unknown(vec![InterproceduralNotSupported, UnsupportedConstruct]),
        |unit| rejected_at(unit, "lexical_declaration"),
    );
}

#[test]
fn loop_const_destructuring_stays_unknown() {
    check(
        "for (const c of cs) {const { id } = doc; publish(id);}",
        TaskState::Unknown(vec![UnsupportedConstruct]),
        |unit| rejected_at(unit, "shorthand_property_identifier_pattern"),
    );
}

#[test]
fn loop_const_read_before_declaration() {
    check(
        "for (const c of cs) {publish(target); const target = doc;}",
        TaskState::Unknown(vec![UnsupportedConstruct]),
        |unit| rejected_at(unit, "identifier"),
    );
}

#[test]
fn outer_binding_unchanged_after_loop() {
    check_rows(&[
        (
            "const row = loadDoc(cond); const target = row; for (const c of cs) {const other = target;} requirePublisher(user, row); publish(target);",
            PROOF,
        ),
        (
            "const row = loadDoc(cond); const target = row; for (const c of cs) {const other = target;} publish(target);",
            MISSING,
        ),
        // The loop between the check and the write runs code of the iterator.
        (
            "const row = loadDoc(cond); const target = row; requirePublisher(user, row); for (const c of cs) {const other = target;} publish(target);",
            TaskState::Unknown(vec![MayMutation]),
        ),
    ]);
}

#[test]
fn loop_const_copy_does_not_carry_a_later_guard() {
    // `load` is given a parameter, so it may change `doc` as well.
    check(
        "requirePublisher(user, doc); let prev = doc; for (const c of cs) { const a = load(c); if (cond) { prev = a; } else { requirePublisher(user, a); publish(prev); } }",
        TaskState::Unknown(vec![OpaqueCall]),
        committed,
    );
    check_with_js(
        "requirePublisher(user, doc); let prev = doc; while (cond) { const a = load(cs); if (cs.flag) { prev = a; } else { requirePublisher(user, a); publish(prev); } }",
        TaskState::Unknown(vec![OpaqueCall]),
        committed,
        Some("while_statement"),
    );
}

#[test]
fn initialized_let_is_rebound_in_the_loop_body() {
    check_rows(&[
        (
            "for (const c of cs) { const row = loadDoc(c); requirePublisher(user, row); let target = row; publish(target); }",
            PROOF,
        ),
        (
            "for (const c of cs) { const row = loadDoc(c); let target = row; publish(target); }",
            MISSING,
        ),
        (
            "for (const c of cs) { const row = loadDoc(c); requirePublisher(user, row); let target = row; target = c; publish(target); }",
            TaskState::Unknown(vec![UnsupportedConstruct]),
        ),
        (
            "const row = loadDoc(cond); requirePublisher(user, row); for (const c of cs) { let target = row; publish(target); }",
            TaskState::Unknown(vec![MayMutation]),
        ),
        (
            "requirePublisher(user, doc); for (const c of cs) { let target = doc; target = c; publish(target); }",
            TaskState::Unknown(vec![UnsupportedConstruct]),
        ),
    ]);
}

#[test]
fn multiple_declarators_and_shadowing_stay_unsupported() {
    for body in [
        "for (const c of cs) { const t = doc, u = c; publish(t); }",
        "const t = doc; for (const c of cs) { const t = c; publish(t); }",
        "for (const c of cs) { var t = doc; publish(t); }",
    ] {
        check(
            body,
            TaskState::Unknown(vec![UnsupportedConstruct]),
            |unit| {
                assert!(unit.gaps.iter().any(|gap| gap.owner == Some(0)));
            },
        );
    }
}
