//! Kotlin on the shared route never proves anything. Its table admits only
//! module, call, arguments, name and member rows, so every function body is
//! Unsupported. Each Kotlin sink must stay present as an Unknown or
//! StaticCandidate obligation, never vanish and never become
//! EstablishedUnderModel.

use veryn_core::{
    canon::to_pretty_document,
    evidence::UnknownCause::{InterproceduralNotSupported, UnsupportedConstruct},
    id::RepoPath,
    report::Report,
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, Snapshot, SourceFile,
        SourceRoute,
    },
    task::{ResolvedClass, TaskState},
};
use veryn_lang::universal::Grammar;
use veryn_verify::{
    bind,
    cold::{self, Promotion},
    policy,
};

#[path = "support/fixed_version.rs"]
mod fixed_version;
use fixed_version::fixed_version;

const FILE: &str = "src/demo.kt";

const RULES: &str = r#"schema_version = 0
[[entrypoint]]
match = { file = "src/demo.kt", export = "run" }
principal = "param:0"
[[sink]]
callee = { import = "db", name = "sink" }
action = "update"
resource = "arg:0"
"#;

/// The project route keeps only grammar-qualified callees.
const PROJECT_RULES: &str = r#"schema_version = 0
[[entrypoint]]
match = { file = "src/demo.kt", export = "run" }
principal = "param:0"
[[sink]]
callee = { lang = "kotlin", name = "sink" }
action = "update"
resource = "arg:0"
"#;

/// A guard-shaped program: guarded, unguarded, inverted and trailing-lambda
/// sinks, one per line.
const PROGRAM: &str = "import db.sink\n\
fun run(x: Int) { if (guard(x)) sink(x) }\n\
fun plain(x: Int) { sink(x) }\n\
fun inverted(x: Int) { if (!guard(x)) sink(x) }\n\
fun lambda(x: Int) { f(x) { sink(x) } }\n";

fn path() -> RepoPath {
    RepoPath::new(FILE).unwrap()
}

fn sinks(report: &Report) -> Vec<(u32, TaskState)> {
    report
        .obligations
        .iter()
        .filter(|f| f.task.obligation.site.callee_hint() == "sink")
        .map(|f| (f.at.line().get(), f.task.state.clone()))
        .collect()
}

fn never_proves(report: &Report) {
    for f in &report.obligations {
        assert!(
            matches!(
                f.task.state,
                TaskState::Unknown(_) | TaskState::Resolved(ResolvedClass::StaticCandidate)
            ),
            "{:?}",
            f.task.state
        );
    }
}

fn direct(src: &str) -> Report {
    let snapshot = Snapshot::new(
        Default::default(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), RULES),
    );
    let inputs = cold::analyze(&snapshot).unwrap().inputs;
    bind::shared::report(
        Grammar::Kotlin,
        &path(),
        src.as_bytes(),
        &policy::parse(RULES).unwrap(),
        inputs,
    )
    .unwrap()
}

fn project() -> ProjectSnapshot {
    let Some(SourceRoute::Grammar(id)) = cold::classify_project_path(&path()) else {
        panic!("{FILE} is not routed to a grammar")
    };
    let entries = [(
        CapturedPath::from_bytes(FILE.as_bytes()),
        ProjectEntry::Captured(SourceFile::new(id, PROGRAM.as_bytes())),
    )]
    .into_iter()
    .collect();
    let policy = PolicySource::new(RepoPath::new("policy.toml").unwrap(), PROJECT_RULES);
    ProjectSnapshot::new(Some(policy), entries, Default::default()).unwrap()
}

#[test]
fn kotlin_shared_reports_never_prove() {
    let unknown = TaskState::Unknown(vec![InterproceduralNotSupported, UnsupportedConstruct]);

    // Direct shared reports: each case keeps exactly one sink obligation with
    // the exact cause set.
    let cases = [
        "a to sink(x)",
        "fun run() { a to sink(x) }",
        "fun run(x: Int) { if (guard(x)) sink(x) }",
        "fun run(x: Int) { sink(x) }",
        "fun run(x: Int) { if (!guard(x)) sink(x) }",
        "fun run(x: Int) { f(x) { sink(x) } }",
    ];
    let mut total = 0;
    for src in cases {
        let report = direct(src);
        never_proves(&report);
        assert_eq!(sinks(&report), [(1, unknown.clone())], "{src}");
        total += sinks(&report).len();
    }
    assert_eq!(total, 6);

    // The same program as a project file, with Kotlin promoted to the shared
    // route and a Kotlin-qualified sink: the shared report has no obligation
    // (no Kotlin body lowers), and each of the four sinks is kept as a
    // located Unknown instead, one per function, never dropped.
    let snap = project();
    let promoted =
        cold::analyze_project_promoted(&snap, &Promotion::explicit(&[Grammar::Kotlin])).unwrap();
    let file = &promoted.shared()[&path()];
    assert_eq!(file.grammar, "kotlin");
    assert_eq!(file.failure, None);
    let shared = file.report.as_ref().expect("shared Kotlin report");
    never_proves(shared);
    assert!(shared.obligations.is_empty());
    let unmatched: Vec<_> = file
        .unmatched
        .iter()
        .map(|u| {
            (
                u.observation.callee.as_str(),
                u.observation.owner.qualified_symbol(),
                u.observation.at.line().get(),
                u.causes.clone(),
            )
        })
        .collect();
    assert_eq!(
        unmatched,
        [
            ("sink", "run", 2, vec![UnsupportedConstruct]),
            ("sink", "plain", 3, vec![UnsupportedConstruct]),
            ("sink", "inverted", 4, vec![UnsupportedConstruct]),
            ("sink", "lambda::<anon>", 5, vec![UnsupportedConstruct]),
        ]
    );
    let whole = direct(PROGRAM);
    never_proves(&whole);
    let mut lines = sinks(&whole);
    lines.sort_by_key(|(line, _)| *line);
    assert_eq!(
        lines,
        (2..=5)
            .map(|line| (line, unknown.clone()))
            .collect::<Vec<_>>()
    );

    // Tripwire: the production project route (nothing promoted) does not
    // route Kotlin through the shared report, and its output is the same
    // bytes as before Kotlin activation (measured on the same base without
    // the Kotlin adapter).
    let base = to_pretty_document(&cold::analyze_project(&snap).unwrap());
    assert!(!base.contains("\"shared\""));
    assert!(!base.contains("EstablishedUnderModel"));
    assert_eq!(
        blake3::hash(fixed_version(&base, 1).as_bytes())
            .to_hex()
            .as_str(),
        "f2a870f30e4434c7aaa79ab60a10039c538f68ceebc78b57356ffb083abb21e7"
    );
}
