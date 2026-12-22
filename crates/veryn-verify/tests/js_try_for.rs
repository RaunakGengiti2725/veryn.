//! JS-TRY-FOR verdicts: with try/catch/finally/throw, for-in/for-of and the
//! ES module export model admitted for JavaScript, a JavaScript file gets
//! exactly the verdict of its TypeScript twin on the shared route: the same
//! state and the same cause set for every obligation, and never a proof where
//! the TypeScript twin has none.
use std::collections::BTreeSet;
use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass::EstablishedUnderModel, TaskState},
};
use veryn_lang::universal::Grammar;
use veryn_verify::{bind::shared, cold, policy};

const HEADER: &str =
    "import { requirePublisher } from \"./auth\";\nimport { loadDoc, publish } from \"./store\";\n";

fn file(g: Grammar) -> &'static str {
    match g {
        Grammar::Javascript => "cases.js",
        _ => "cases.ts",
    }
}

/// The conformance guard and publish sink, with an export entry for `f`.
fn policy_text(g: Grammar) -> String {
    format!(
        r#"schema_version = 0
[[entrypoint]]
match = {{ file = "{}", export = "f" }}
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
returns_row = {{ table = "docs", key_arg = 0 }}
"#,
        file(g)
    )
}

/// Every obligation owned by `f`, in report order, as (state, line, column),
/// plus the located unknowns of the file as (cause, line, column). Paths are
/// left out so that the JavaScript and TypeScript twins compare equal.
type Out = (
    Vec<(TaskState, u32, u32)>,
    BTreeSet<(UnknownCause, u32, u32)>,
);

fn run(g: Grammar, body: &str) -> Out {
    let text = format!("{HEADER}{body}");
    let rules = policy_text(g);
    let parsed = policy::parse(&rules).expect("policy");
    let path = RepoPath::new(file(g)).unwrap();
    let policy_path = RepoPath::new("policy.toml").unwrap();
    let language = match g {
        Grammar::Javascript => Language::JavaScript,
        _ => Language::TypeScript,
    };
    let case = Snapshot::new(
        [(path.clone(), FileEntry::new(text.as_str(), language))].into(),
        Default::default(),
        Default::default(),
        PolicySource::new(policy_path.clone(), rules.as_str()),
    );
    let configuration = Snapshot::new(
        Default::default(),
        Default::default(),
        Default::default(),
        PolicySource::new(policy_path, rules.as_str()),
    );
    let mut inputs = cold::analyze(&configuration).expect("configuration").inputs;
    inputs.snapshot = *case.digest();
    let report = shared::report(g, &path, text.as_bytes(), &parsed, inputs).expect("report");
    let states = report
        .obligations
        .iter()
        .filter(|f| f.task.obligation.site.function().qualified_symbol() == "f")
        .map(|f| (f.task.state.clone(), f.at.line().get(), f.at.column().get()))
        .collect();
    let unknowns = report
        .unknowns
        .iter()
        .map(|u| {
            let at =
                u.at.as_ref()
                    .map_or((0, 0), |l| (l.line().get(), l.column().get()));
            (u.cause, at.0, at.1)
        })
        .collect();
    (states, unknowns)
}

/// Run both twins, require equal results and return the JavaScript states.
fn twin(body: &str) -> Vec<TaskState> {
    let js = run(Grammar::Javascript, body);
    let ts = run(Grammar::Typescript, body);
    assert_eq!(js, ts, "{body}");
    assert!(!js.0.is_empty(), "no obligation for f: {body}");
    js.0.into_iter().map(|(s, _, _)| s).collect()
}

const EUM: TaskState = TaskState::Resolved(EstablishedUnderModel);

fn unknown(causes: &[UnknownCause]) -> TaskState {
    TaskState::Unknown(causes.to_vec())
}

/// The same handler, and `doc` is the row that a declared loader returns for a key. The parameter
/// `doc` goes whole to a sink with an action, so nothing says that it is the object that the
/// action changes, and a row that needs a proof loads it.
fn loaded(body: &str) -> String {
    let (head, rest) = body.split_once(") {\n").unwrap();
    let start = "export function f(user, doc";
    assert!(head.starts_with(start), "{body}");
    let head = head.replace(start, "export async function f(user, key");
    format!("{head}) {{\n  const doc = await loadDoc(key);\n{rest}")
}

/// A correct row: a proof if `doc` is loaded, and Unknown for one reason if it is a parameter.
#[track_caller]
fn proves(body: &str) {
    assert_eq!(twin(&loaded(body)), [EUM], "{body}");
    assert_eq!(
        twin(body),
        [unknown(&[UnknownCause::UnboundResource])],
        "{body}"
    );
}

const GUARD_THEN_SINK: &str = "export function f(user, doc) {\n  try {\n    requirePublisher(user, doc);\n  } catch (e) {\n    throw e;\n  }\n  publish(doc);\n}\n";
const SWALLOWED: &str = "export function f(user, doc) {\n  try {\n    requirePublisher(user, doc);\n  } catch {\n    log(doc);\n  }\n  publish(doc);\n}\n";
const GUARD_IN_FINALLY: &str = "export function f(user, doc) {\n  try {\n    prepare(doc);\n  } finally {\n    requirePublisher(user, doc);\n  }\n  publish(doc);\n}\n";
const SINK_IN_FINALLY: &str = "export function f(user, doc) {\n  try {\n    requirePublisher(user, doc);\n  } finally {\n    publish(doc);\n  }\n}\n";
const GUARD_IN_LOOP: &str = "export function f(user, doc, channels) {\n  for (const channel of channels) {\n    requirePublisher(user, doc);\n  }\n  publish(doc);\n}\n";
const GUARD_BEFORE_LOOP: &str = "export function f(user, doc, channels) {\n  requirePublisher(user, doc);\n  for (const channel of channels) {\n    publish(doc);\n  }\n}\n";
const GUARD_IN_LOOP_BODY: &str = "export function f(user, doc, channels) {\n  for (const channel of channels) {\n    requirePublisher(user, doc);\n    publish(doc);\n  }\n}\n";
const LOAD_IN_LOOP_BODY: &str = "export async function f(user, keys) {\n  for (const key of keys) {\n    const doc = await loadDoc(key);\n    requirePublisher(user, doc);\n    publish(doc);\n  }\n}\n";
const GUARD_AFTER_FINALLY: &str = "export function f(user, doc) {\n  try {\n    prepare(1);\n  } finally {\n  }\n  requirePublisher(user, doc);\n  publish(doc);\n}\n";
const LOOP_REASSIGN: &str = "export function f(user, doc, queue) {\n  requirePublisher(user, doc);\n  for (const item of queue) {\n    doc = item;\n    publish(doc);\n  }\n}\n";
const STRAIGHT: &str =
    "export function f(user, doc) {\n  requirePublisher(user, doc);\n  publish(doc);\n}\n";
const COMMONJS: &str = "function f(user, doc) {\n  requirePublisher(user, doc);\n  publish(doc);\n}\nmodule.exports = { f };\n";

const SWALLOWED_EMPTY: &str = "export function f(user, doc) {\n  try {\n    requirePublisher(user, doc);\n  } catch {}\n  publish(doc);\n}\n";

#[test]
fn js_try_guard_then_sink_matches_ts() {
    proves(GUARD_THEN_SINK);
}

#[test]
fn js_swallowed_failure_never_proves() {
    use veryn_core::task::ResolvedClass::StaticCandidate;
    // The handler calls an unmodeled function: the sink stays Unknown.
    assert_eq!(twin(SWALLOWED), [unknown(&[UnknownCause::OpaqueCall])]);
    // An empty handler swallows the guard failure: a definite missing step.
    assert_eq!(
        twin(SWALLOWED_EMPTY),
        [TaskState::Resolved(StaticCandidate)]
    );
}

#[test]
fn js_finally_paths_match_ts() {
    use veryn_core::task::ResolvedClass::StaticCandidate;
    // The finalizer runs on every path, so the guard precedes the sink. The way from a guard
    // in a finalizer to the sink is not followed, see `perm::straight`, whatever the `try` does.
    // The same guard behind the finalizer proves.
    let quiet = GUARD_IN_FINALLY.replace("prepare(doc)", "prepare(1)");
    assert_ne!(quiet, GUARD_IN_FINALLY);
    for body in [GUARD_IN_FINALLY, &quiet] {
        for body in [body.to_owned(), loaded(body)] {
            assert_eq!(
                twin(&body),
                [unknown(&[UnknownCause::MayMutation])],
                "{body}"
            );
        }
    }
    proves(GUARD_AFTER_FINALLY);
    // The finalizer also runs when the guard throws: the sink is unguarded.
    assert_eq!(
        twin(SINK_IN_FINALLY),
        [TaskState::Resolved(StaticCandidate)]
    );
}

#[test]
fn js_loop_guard_does_not_cover_after_loop() {
    use veryn_core::task::ResolvedClass::StaticCandidate;
    // Zero iterations skip the guard.
    assert_eq!(twin(GUARD_IN_LOOP), [TaskState::Resolved(StaticCandidate)]);
}

#[test]
fn js_loop_guard_before_loop_covers_body_sink() {
    // The guard covers the sink, but a loop stands between them, and the step to the next
    // element runs code of the collection. With the guard in the body nothing stands between, but see below.
    for body in [GUARD_BEFORE_LOOP.to_owned(), loaded(GUARD_BEFORE_LOOP)] {
        assert_eq!(
            twin(&body),
            [unknown(&[UnknownCause::MayMutation])],
            "{body}"
        );
    }
    // The sink of one round is given the row that the next round checks. A row that each round
    // loads is another one.
    assert_eq!(
        twin(&loaded(GUARD_IN_LOOP_BODY)),
        [unknown(&[UnknownCause::MayMutation])]
    );
    assert_eq!(
        twin(GUARD_IN_LOOP_BODY),
        [unknown(&[UnknownCause::UnboundResource])]
    );
    assert_eq!(twin(LOAD_IN_LOOP_BODY), [EUM]);
}

#[test]
fn js_loop_reassignment_invalidates() {
    assert_eq!(
        twin(LOOP_REASSIGN),
        [unknown(&[UnknownCause::UnsupportedConstruct])]
    );
}

#[test]
fn js_export_entry_matches_ts() {
    // The entry is matched through the ES export table.
    proves(STRAIGHT);
    // CommonJS is not an export model: the entry is not matched and the
    // obligation stays Unknown, never a proof.
    assert_eq!(
        twin(COMMONJS),
        [unknown(&[
            UnknownCause::InterproceduralNotSupported,
            UnknownCause::UnsupportedConstruct,
        ])]
    );
}

#[test]
fn js_rows_never_prove_where_ts_does_not() {
    let loads = [
        GUARD_THEN_SINK,
        GUARD_AFTER_FINALLY,
        GUARD_IN_LOOP_BODY,
        STRAIGHT,
        SWALLOWED,
        SWALLOWED_EMPTY,
        GUARD_IN_FINALLY,
        SINK_IN_FINALLY,
        GUARD_IN_LOOP,
        GUARD_BEFORE_LOOP,
        LOOP_REASSIGN,
    ]
    .map(loaded);
    let rows = [
        GUARD_THEN_SINK,
        SWALLOWED,
        SWALLOWED_EMPTY,
        GUARD_IN_FINALLY,
        SINK_IN_FINALLY,
        GUARD_IN_LOOP,
        GUARD_BEFORE_LOOP,
        LOOP_REASSIGN,
        STRAIGHT,
        COMMONJS,
    ];
    let mut non_proofs = 0;
    for body in rows.into_iter().chain(loads.iter().map(String::as_str)) {
        let js = run(Grammar::Javascript, body);
        let ts = run(Grammar::Typescript, body);
        let ts_proves = ts.0.iter().any(|(s, _, _)| *s == EUM);
        if !ts_proves {
            non_proofs += 1;
            assert!(js.0.iter().all(|(s, _, _)| *s != EUM), "{body}");
        }
        assert_eq!(js, ts, "{body}");
    }
    // All ten rows with `doc` as a parameter, and eight of the eleven that load it.
    assert_eq!(non_proofs, 18);
}
