//! Verdict pins for operations that can fail after a kill inside `try`, and
//! for Python layout errors, on the shared route. Nothing is executed.
//!
//! SF-1: a guard, then a kill of the guarded value inside `try`, then an
//! operation that can fail, with the sink in the handler. The handler can run
//! with the killed value, so these rows must never establish the requirement
//! under the model. A field read is a failure point on the shared route; if it
//! were not, the handler would only be reachable from the earlier `throw`,
//! where the value is still guarded, and the verdict would be a false pass.
//!
//! Python layout: tree-sitter-python builds an error-free tree for some
//! layouts that CPython rejects. The shared route must fail the whole file
//! with a parse error instead of lowering such a file, and the project report
//! must show that file as not enumerated.
#[allow(dead_code)]
#[path = "shared_straight/adapter.rs"]
mod adapter;
#[allow(dead_code)]
#[path = "shared_straight/fixtures.rs"]
mod fixtures;

use adapter::{Outcome, Run, run};
use std::collections::BTreeMap;
use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SiteKey},
    report::project::SharedFailure,
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, SourceFile, project::route_for,
    },
    task::{ResolvedClass, TaskState},
};
use veryn_lang::{
    shared::lower::lower,
    universal::Grammar::{self, Python, Tsx, Typescript},
};
use veryn_verify::cold::{analyze_project, classify_project_path};

const TS_GRAMMARS: [Grammar; 2] = [Typescript, Tsx];

const TS_HEAD: &str = "import { requirePublisher } from \"./auth\";\nimport { publish } from \"./store\";\nimport { audit } from \"./log\";\nexport function run(user, doc, x) {\n";
const PY_HEAD: &str = "from docflow.auth import require_publisher\nfrom docflow.store import publish\ndef run(user, doc, x):\n";
const PY_LAYOUT_HEAD: &str =
    "from docflow.auth import require_publisher\nfrom docflow.store import publish\n";

#[derive(Clone, Copy, Debug)]
enum Want {
    Proof,
    /// Correct, but something between the check and the write costs the proof.
    Cost,
    Candidate,
    Gap,
    Unsup,
}

use Want::{Candidate, Cost, Gap, Proof, Unsup};

type Table<'a> = &'a [(&'a str, &'a str, Want)];

fn site(r: &Run, i: usize) -> &SiteKey {
    &r.lowered.inventory.mapped.index.calls[i].key
}

fn sink(r: &Run) -> usize {
    let calls = r.calls_named("publish");
    assert_eq!(calls.len(), 1);
    calls[0]
}

fn proof() -> TaskState {
    TaskState::Resolved(ResolvedClass::EstablishedUnderModel)
}

/// The single checked state, if the run has exactly one outcome and it is a
/// checked sink.
fn single_state(r: &Run) -> Option<&TaskState> {
    match r.outcomes.as_slice() {
        [Outcome::Checked { task, .. }] => Some(&task.state),
        _ => None,
    }
}

/// Whether `r` matches `want` exactly.
fn matches(r: &Run, want: Want) -> bool {
    match want {
        Proof => single_state(r) == Some(&proof()),
        Cost => single_state(r) == Some(&TaskState::Unknown(vec![UnknownCause::MayMutation])),
        Candidate => single_state(r) == Some(&TaskState::Resolved(ResolvedClass::StaticCandidate)),
        Gap => {
            r.outcomes
                == [Outcome::Gap {
                    site: site(r, sink(r)).clone(),
                    causes: [UnknownCause::UnsupportedConstruct].into(),
                }]
        }
        Unsup => {
            single_state(r)
                == Some(&TaskState::Unknown(vec![
                    UnknownCause::UnsupportedConstruct,
                ]))
        }
    }
}

/// The full source of a row: the head for its grammar followed by the body.
fn source(g: Grammar, body: &str) -> String {
    match g {
        Python => format!("{PY_HEAD}{body}"),
        _ => format!("{TS_HEAD}{body}"),
    }
}

fn exec(g: Grammar, body: &str) -> Run {
    run(g, fixtures::path(g), &source(g, body), &fixtures::policy(g))
}

/// A right row loads `doc`, see [`fixtures::loaded`].
fn text_for(g: Grammar, text: String, want: Want) -> String {
    match want {
        Proof | Cost => fixtures::loaded(g, &text),
        _ => text,
    }
}

fn layout_source(body: &str) -> String {
    format!("{PY_LAYOUT_HEAD}{body}")
}

fn exec_layout(body: &str, want: Want) -> Run {
    let text = text_for(Python, layout_source(body), want);
    run(
        Python,
        fixtures::path(Python),
        &text,
        &fixtures::policy(Python),
    )
}

/// Every TS row runs in both TypeScript and TSX; every Python row in Python.
fn grammars(g: Grammar) -> &'static [Grammar] {
    match g {
        Python => &[Python],
        _ => &TS_GRAMMARS,
    }
}

fn check(tables: &[(Grammar, Table<'_>)]) {
    let mut wrong = Vec::new();
    for &(lang, table) in tables {
        for &g in grammars(lang) {
            for &(name, body, want) in table {
                let text = text_for(g, source(g, body), want);
                let r = run(g, fixtures::path(g), &text, &fixtures::policy(g));
                if !matches(&r, want) {
                    let state = single_state(&r);
                    wrong.push(format!(
                        "{g:?} row {name}: want {want:?}, observed {state:?}"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A guard, a kill of the guarded value inside `try`, then a failure point;
/// the handler holds the sink. None may prove the requirement.
const TS_NEVER: Table<'static> = &[
    (
        "throw_read",
        "  requirePublisher(user, doc);\n  try {\n    if (x) { throw x; }\n    doc = x;\n    const t = x.title;\n  } catch {\n    publish(doc);\n  }\n}\n",
        Candidate,
    ),
    (
        "throw_chain",
        "  requirePublisher(user, doc);\n  try {\n    if (x) { throw x; }\n    doc = x;\n    const t = x.a.b;\n  } catch {\n    publish(doc);\n  }\n}\n",
        Candidate,
    ),
    (
        "throw_member_stmt",
        "  requirePublisher(user, doc);\n  try {\n    if (x) { throw x; }\n    doc = x;\n    x.title;\n  } catch {\n    publish(doc);\n  }\n}\n",
        Candidate,
    ),
    (
        "only_read",
        "  requirePublisher(user, doc);\n  try {\n    doc = x;\n    const t = x.title;\n  } catch {\n    publish(doc);\n  }\n}\n",
        Candidate,
    ),
];

const PY_NEVER: Table<'static> = &[
    (
        "throw_read",
        "    require_publisher(user, doc)\n    try:\n        if x:\n            raise x\n        doc = x\n        t = x.title\n    except:\n        publish(doc)\n",
        Candidate,
    ),
    (
        "subscript",
        "    require_publisher(user, doc)\n    try:\n        if x:\n            raise x\n        doc = x\n        t = x[0]\n    except:\n        publish(doc)\n",
        Unsup,
    ),
];

/// The kill is the last statement of `try`, or every failure point comes
/// before it, so the handler only sees the guarded value.
const TS_CTRL: Table<'static> = &[
    (
        "throw_ctl",
        "  requirePublisher(user, doc);\n  try {\n    if (x) { throw x; }\n    doc = x;\n  } catch {\n    publish(doc);\n  }\n}\n",
        Proof,
    ),
    (
        "throw_read_first",
        "  requirePublisher(user, doc);\n  try {\n    if (x) { throw x; }\n    const t = x.title;\n    doc = x;\n  } catch {\n    publish(doc);\n  }\n}\n",
        Cost,
    ),
    (
        "read_first",
        "  requirePublisher(user, doc);\n  try {\n    const t = x.title;\n    doc = x;\n  } catch {\n    publish(doc);\n  }\n}\n",
        Cost,
    ),
];

const PY_CTRL: Table<'static> = &[
    (
        "throw_ctl",
        "    require_publisher(user, doc)\n    try:\n        if x:\n            raise x\n        doc = x\n    except:\n        publish(doc)\n",
        Cost,
    ),
    (
        "throw_read_first",
        "    require_publisher(user, doc)\n    try:\n        if x:\n            raise x\n        t = x.title\n        doc = x\n    except:\n        publish(doc)\n",
        Cost,
    ),
    (
        "read_first",
        "    require_publisher(user, doc)\n    try:\n        t = x.title\n        doc = x\n    except:\n        publish(doc)\n",
        Cost,
    ),
    // D269: built-in truthiness cannot raise, and a `__bool__` or `__len__`
    // hook belongs to the implicit-user-code assumption. This pins a model
    // assumption; it is not a claim that the code is safe in every program.
    (
        "truthiness",
        "    require_publisher(user, doc)\n    try:\n        if x:\n            raise x\n        doc = x\n        if x:\n            pass\n    except:\n        publish(doc)\n",
        Cost,
    ),
];

/// Bodies whose owner is not lowered today; the sink is a gap.
const TS_GAPS: Table<'static> = &[
    (
        "no_failure_point",
        "  requirePublisher(user, doc);\n  try {\n    doc = x;\n  } catch {\n    publish(doc);\n  }\n}\n",
        Gap,
    ),
    (
        "field_write",
        "  requirePublisher(user, doc);\n  try {\n    doc = x;\n    x.title = 1;\n  } catch {\n    publish(doc);\n  }\n}\n",
        Gap,
    ),
    (
        "undeclared",
        "  requirePublisher(user, doc);\n  try {\n    doc = x;\n    const t = notDeclaredAnywhere;\n  } catch {\n    publish(doc);\n  }\n}\n",
        Gap,
    ),
    (
        "subscript",
        "  requirePublisher(user, doc);\n  try {\n    doc = x;\n    const t = x[0];\n  } catch {\n    publish(doc);\n  }\n}\n",
        Gap,
    ),
    (
        "tdz",
        "  requirePublisher(user, doc);\n  try {\n    doc = x;\n    const t = later;\n  } catch {\n    publish(doc);\n  }\n  let later = 1;\n}\n",
        Gap,
    ),
];

const PY_GAPS: Table<'static> = &[
    (
        "no_failure_point",
        "    require_publisher(user, doc)\n    try:\n        doc = x\n    except:\n        publish(doc)\n",
        Gap,
    ),
    (
        "field_write",
        "    require_publisher(user, doc)\n    try:\n        if x:\n            raise x\n        doc = x\n        x.title = 1\n    except:\n        publish(doc)\n",
        Gap,
    ),
    (
        "undeclared",
        "    require_publisher(user, doc)\n    try:\n        if x:\n            raise x\n        doc = x\n        t = not_declared_anywhere\n    except:\n        publish(doc)\n",
        Gap,
    ),
];

/// Layouts that CPython rejects but tree-sitter-python parses without an
/// error node. Each must fail lowering for the whole file.
const LAYOUT_BAD: &[(&str, &str)] = &[
    (
        "over_indented",
        "def run(user, doc):\n    require_publisher(user, doc)\n        publish(doc)\n",
    ),
    (
        "empty_suite",
        "def run(user, doc):\n    if user:\n    require_publisher(user, doc)\n    publish(doc)\n",
    ),
    (
        "unmatched_unindent",
        "def run(user, doc):\n    require_publisher(user, doc)\n    if user:\n        publish(doc)\n      log(doc)\n",
    ),
    (
        "header_then_module",
        "def run(user, doc):\nrequire_publisher(user, doc)\npublish(doc)\n",
    ),
    (
        "inconsistent_tabs",
        "def run(user, doc):\n    if user:\n\trequire_publisher(user, doc)\n        publish(doc)\n",
    ),
    (
        "decorator_indented",
        "@dec\n  def run(user, doc):\n    require_publisher(user, doc)\n    publish(doc)\n",
    ),
    (
        "lone_cr",
        "def run(user, doc):\n    require_publisher(user, doc)  # c\r    publish(doc)\n",
    ),
    (
        "line_start_continuation",
        "def run(user, doc):\n    require_publisher(user, doc)\n  \\\n    publish(doc)\n",
    ),
];

/// The correctly laid-out versions.
const LAYOUT_TWINS: &[(&str, &str, Want)] = &[
    (
        "over_indented_twin",
        "def run(user, doc):\n    require_publisher(user, doc)\n    publish(doc)\n",
        Proof,
    ),
    (
        "empty_suite_twin",
        "def run(user, doc):\n    if user:\n        pass\n    require_publisher(user, doc)\n    publish(doc)\n",
        Proof,
    ),
    (
        "unmatched_unindent_twin",
        "def run(user, doc):\n    require_publisher(user, doc)\n    if user:\n        publish(doc)\n        log(doc)\n",
        Cost,
    ),
    (
        "inconsistent_tabs_twin",
        "def run(user, doc):\n    if user:\n        require_publisher(user, doc)\n        publish(doc)\n",
        Proof,
    ),
    // Decorated definitions are not lowered by the shared route today.
    (
        "decorator_twin",
        "@dec\ndef run(user, doc):\n    require_publisher(user, doc)\n    publish(doc)\n",
        Gap,
    ),
];

fn layout_body(name: &str) -> &'static str {
    LAYOUT_BAD
        .iter()
        .copied()
        .chain(LAYOUT_TWINS.iter().map(|&(n, b, _)| (n, b)))
        .find(|&(n, _)| n == name)
        .unwrap_or_else(|| panic!("no layout row {name}"))
        .1
}

fn path(name: &str) -> RepoPath {
    RepoPath::new(name).unwrap()
}
fn policy_source(policy: &str) -> PolicySource {
    PolicySource::new(path("policy.toml"), policy)
}
/// A one-file project, built the same way as `project()` in project_report.rs.
fn project(policy: Option<&str>, files: &[(&str, &str)]) -> ProjectSnapshot {
    let mut entries = BTreeMap::new();
    for &(file, text) in files {
        let p = path(file);
        let route = route_for(&p, classify_project_path(&p));
        let entry = match route.grammar() {
            Some(id) => ProjectEntry::Captured(SourceFile::new(id.clone(), text.as_bytes())),
            None => ProjectEntry::NotOpened(route),
        };
        entries.insert(CapturedPath::from_bytes(file.as_bytes()), entry);
    }
    ProjectSnapshot::new(policy.map(policy_source), entries, Default::default()).unwrap()
}

#[test]
fn fallible_after_kill_never_proves() {
    let tables = [(Typescript, TS_NEVER), (Python, PY_NEVER)];
    // First, no outcome of any never-proves row may be a proof.
    for &(lang, table) in &tables {
        for &g in grammars(lang) {
            for &(name, body, _) in table {
                let r = exec(g, body);
                for o in &r.outcomes {
                    if let Outcome::Checked { task, .. } = o {
                        assert_ne!(
                            task.state,
                            proof(),
                            "{g:?} row {name} proved: {:?}",
                            r.outcomes
                        );
                    }
                }
            }
        }
    }
    // Then each row's exact verdict.
    check(&tables);
}

#[test]
fn fallible_controls() {
    check(&[(Typescript, TS_CTRL), (Python, PY_CTRL)]);
}

#[test]
fn fallible_gaps() {
    check(&[(Typescript, TS_GAPS), (Python, PY_GAPS)]);
}

#[test]
fn layout_errors_fail_whole_file() {
    let repo = RepoPath::new(fixtures::path(Python)).unwrap();
    for &(name, body) in LAYOUT_BAD {
        let src = layout_source(body);
        match lower(Python, &repo, src.as_bytes()) {
            Err(e) => assert_eq!(format!("{e:?}"), "ParseError", "row {name}"),
            Ok(_) => panic!("row {name} lowered, but CPython rejects its layout"),
        }
    }
    for &(name, body, want) in LAYOUT_TWINS {
        let r = exec_layout(body, want);
        assert!(
            matches(&r, want),
            "row {name}: want {want:?}, observed {:?}",
            r.outcomes
        );
    }
}

/// The fixture policy with a guard and a sink that name Python, so a project run can
/// analyze the file. The imported guard stays: without it `Publisher` is undefined.
fn python_policy() -> String {
    let policy = fixtures::policy(Python);
    let sink = r#"callee = { import = "docflow.store", name = "publish" }"#;
    assert_eq!(policy.matches(sink).count(), 1);
    policy.replace(
        sink,
        r#"callee = { lang = "python", module = "docflow.store", name = "publish" }"#,
    ) + r#"[[guard]]
callee = { lang = "python", module = "docflow.auth", name = "require_publisher" }
kind = "throws"
establishes = { pred = "Publisher", args = ["arg:0", "arg:1"] }
"#
}

#[test]
fn layout_errors_project_row() {
    let imported = fixtures::policy(Python);
    let python = python_policy();
    let file = fixtures::path(Python);
    let repo = path(file);

    let bad = layout_source(layout_body("over_indented"));
    for policy in [&imported, &python] {
        let report = analyze_project(&project(Some(policy), &[(file, &bad)])).unwrap();
        let c = report.coverage();
        assert!(!c.enumeration_complete);
        assert_eq!(c.files.len(), 1);
        assert_eq!(c.files[0].causes, ["ParseError"].into());
        assert!(!c.files[0].enumeration_complete);
    }

    // The twin parses. With the imported guard alone nothing establishes `Publisher` for
    // Python, so the file is not analyzed and must not count as complete.
    let twin = fixtures::loaded(Python, &layout_source(layout_body("over_indented_twin")));
    let report = analyze_project(&project(Some(&imported), &[(file, &twin)])).unwrap();
    let c = report.coverage();
    assert_eq!(c.files.len(), 1);
    assert!(c.files[0].causes.is_empty(), "{:?}", c.files[0].causes);
    assert!(!c.enumeration_complete && !c.files[0].enumeration_complete);
    let shared = &report.shared()[&repo];
    assert_eq!(shared.failure, Some(SharedFailure::Compile));
    assert!(shared.report.is_none());

    // With the guard for Python the same file is analyzed, complete and established.
    let report = analyze_project(&project(Some(&python), &[(file, &twin)])).unwrap();
    let c = report.coverage();
    assert_eq!(c.files.len(), 1);
    assert!(c.files[0].causes.is_empty(), "{:?}", c.files[0].causes);
    assert!(c.enumeration_complete && c.files[0].enumeration_complete);
    let shared = &report.shared()[&repo];
    assert_eq!(shared.failure, None);
    let obligations = &shared.report.as_ref().unwrap().obligations;
    assert_eq!(obligations.len(), 1);
    assert_eq!(obligations[0].task.state, proof());
}

#[test]
fn fallible_repeatable() {
    let body = |g: Grammar, name: &str| -> &'static str {
        let tables: &[Table<'static>] = if g == Python {
            &[PY_NEVER, PY_CTRL]
        } else {
            &[TS_NEVER, TS_CTRL]
        };
        tables
            .iter()
            .flat_map(|t| t.iter())
            .find(|&&(n, _, _)| n == name)
            .unwrap_or_else(|| panic!("no row {name}"))
            .1
    };
    for name in ["throw_read", "throw_ctl"] {
        for g in [Typescript, Tsx, Python] {
            let b = body(g, name);
            let (a, z) = (exec(g, b), exec(g, b));
            assert_eq!(a.outcomes, z.outcomes, "{g:?} row {name}");
            assert_eq!(a.inputs, z.inputs, "{g:?} row {name}");
        }
    }
    let twin = layout_body("over_indented_twin");
    let (a, z) = (exec_layout(twin, Proof), exec_layout(twin, Proof));
    assert_eq!(a.outcomes, z.outcomes, "over_indented_twin");
    assert_eq!(a.inputs, z.inputs, "over_indented_twin");
}
