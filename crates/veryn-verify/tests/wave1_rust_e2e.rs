//! Rust on the shared route never proves anything. Its table admits only
//! module, call, arguments, name, member and comment rows, so every function
//! body takes the root fallback and stays Unsupported. Each Rust sink must
//! stay present as an Unknown obligation or a located Unknown, never vanish
//! and never become EstablishedUnderModel.

use veryn_core::{
    canon::to_pretty_document,
    evidence::UnknownCause::{
        InterproceduralNotSupported, UnsupportedConstruct, UnsupportedResolution,
    },
    id::{ContentDigest, RepoPath},
    report::Report,
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, SkipReason, Snapshot,
        SourceFile, SourceRoute, project::route_for,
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

const FILE: &str = "src/demo.rs";

/// The policy guard is named `check`; the sink is `db::sink`.
const RULES: &str = r#"schema_version = 0
[[entrypoint]]
match = { file = "src/demo.rs", export = "run" }
principal = "param:0"
[[guard]]
callee = { import = "auth", name = "check" }
kind = "throws"
establishes = { pred = "Publisher", args = ["arg:0", "arg:1"] }
[[implies]]
from = "Publisher(p,r)"
to = "Allowed(p,'update',r)"
[[sink]]
callee = { import = "db", name = "sink" }
action = "update"
resource = "arg:0"
"#;

/// The project route keeps only grammar-qualified callees.
const PROJECT_RULES: &str = r#"schema_version = 0
[[entrypoint]]
match = { file = "src/demo.rs", export = "run" }
principal = "param:0"
[[sink]]
callee = { lang = "rust", name = "sink" }
action = "update"
resource = "arg:0"
"#;

/// A guard-shaped program, one function per line: a guarded sink, an
/// unguarded sink, an inverted guard, a sink inside a macro, a sink behind
/// `?` and a cfg-gated guard.
const PROGRAM: &str = "use auth::check;\nuse db::sink;\n\
pub fn run(u: U, x: X) { check(u, x); sink(x); }\n\
pub fn plain(x: X) { sink(x); }\n\
pub fn inverted(u: U, x: X) { if !check(u, x) { sink(x); } }\n\
pub fn wrapped(x: X) { m!(sink(x)); }\n\
pub fn early(u: U, x: X) -> R { check(u, x)?; sink(x); Ok(()) }\n\
pub fn gated(u: U, x: X) { #[cfg(feature = \"auth\")] check(u, x); sink(x); }\n";

fn path() -> RepoPath {
    RepoPath::new(FILE).unwrap()
}

fn unknown() -> TaskState {
    TaskState::Unknown(vec![InterproceduralNotSupported, UnsupportedConstruct])
}

fn sinks(report: &Report) -> Vec<(u32, TaskState)> {
    let mut sinks: Vec<_> = report
        .obligations
        .iter()
        .filter(|f| f.task.obligation.site.callee_hint() == "sink")
        .map(|f| (f.at.line().get(), f.task.state.clone()))
        .collect();
    sinks.sort_by_key(|(line, _)| *line);
    sinks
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
        Grammar::Rust,
        &path(),
        src.as_bytes(),
        &policy::parse(RULES).unwrap(),
        inputs,
    )
    .unwrap()
}

/// Located UnsupportedConstruct unknowns as (line, owner symbol).
fn located(report: &Report) -> Vec<(u32, Option<String>)> {
    let mut rows: Vec<_> = report
        .unknowns
        .iter()
        .filter(|u| u.cause == UnsupportedConstruct)
        .filter_map(|u| {
            let at = u.at.as_ref()?;
            Some((
                at.line().get(),
                u.function
                    .as_ref()
                    .map(|f| f.qualified_symbol().to_string()),
            ))
        })
        .collect();
    rows.sort();
    rows
}

#[test]
fn rust_shared_reports_never_prove() {
    // Direct shared report: five sink obligations, each Unknown with the
    // exact cause set.
    let report = direct(PROGRAM);
    never_proves(&report);
    assert_eq!(
        sinks(&report),
        [3, 4, 5, 7, 8]
            .into_iter()
            .map(|line| (line, unknown()))
            .collect::<Vec<_>>()
    );
    assert_eq!(report.obligations.len(), 5);
    // The macro token tree is opaque, so the sink inside `m!(..)` has no
    // obligation. It does not vanish: the enclosing function on line 6 keeps
    // a located UnsupportedConstruct, as every unlowered function does.
    let rows = located(&report);
    assert!(rows.contains(&(6, Some("wrapped".into()))), "{rows:?}");
    assert_eq!(
        rows.iter().map(|(line, _)| *line).collect::<Vec<_>>(),
        [1, 3, 4, 5, 6, 7, 8]
    );
    assert!(
        report
            .unknowns
            .iter()
            .all(|u| u.cause == UnsupportedConstruct)
    );

    // The same program as a project file, with Rust promoted to the shared
    // route in this test only: no Rust body lowers, so the shared report has
    // no obligation, and each indexed sink is kept as a located Unknown.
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
    let snap = ProjectSnapshot::new(Some(policy), entries, Default::default()).unwrap();
    let promoted =
        cold::analyze_project_promoted(&snap, &Promotion::explicit(&[Grammar::Rust])).unwrap();
    let file = &promoted.shared()[&path()];
    assert_eq!(file.grammar, "rust");
    assert_eq!(file.failure, None);
    let shared = file.report.as_ref().expect("shared Rust report");
    never_proves(shared);
    assert!(shared.obligations.is_empty());
    assert_eq!(located(shared), located(&report));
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
            ("sink", "run", 3, vec![UnsupportedResolution]),
            ("sink", "plain", 4, vec![UnsupportedResolution]),
            ("sink", "inverted", 5, vec![UnsupportedResolution]),
            ("sink", "early", 7, vec![UnsupportedResolution]),
            ("sink", "gated", 8, vec![UnsupportedResolution]),
        ]
    );

    // Tripwire: the production project route (nothing promoted) does not
    // route Rust through the shared report, and its output is the same bytes
    // as before Rust activation (measured on the same base without the Rust
    // adapter).
    let base = to_pretty_document(&cold::analyze_project(&snap).unwrap());
    assert!(!base.contains("\"shared\""));
    assert!(!base.contains("EstablishedUnderModel"));
    assert_eq!(
        blake3::hash(fixed_version(&base, 1).as_bytes())
            .to_hex()
            .as_str(),
        "aaee161c57e5734d0832c2b7e91662f41955089f9f139f371a0f5b67603c16e9"
    );
}

#[test]
fn rust_fail_closed_guard_variants() {
    // Each D561 (d) form sits in the guard position before a guarded sink.
    let cases = [
        (
            "try",
            "pub fn run(u: U, x: X) -> R { check(u, x)?; sink(x); Ok(()) }",
        ),
        ("macro", "pub fn run(u: U, x: X) { check!(u, x); sink(x); }"),
        (
            "path",
            "pub fn run(u: U, x: X) { auth::check(u, x); sink(x); }",
        ),
        (
            "turbofish",
            "pub fn run(u: U, x: X) { check::<T>(u, x); sink(x); }",
        ),
        (
            "await",
            "pub async fn run(u: U, x: X) { check(u, x).await; sink(x); }",
        ),
        (
            "closure",
            "pub fn run(u: U, x: X) { (|| check(u, x))(); sink(x); }",
        ),
        (
            "rebind",
            "pub fn run(u: U, x: X) { let check = |_u: U, _x: X| {}; check(u, x); sink(x); }",
        ),
        (
            "tuple",
            "pub fn run(u: U, x: X) { check(u, x.0); sink(x.0); }",
        ),
    ];
    for (name, body) in cases {
        let report = direct(&format!("use auth::check;\nuse db::sink;\n{body}\n"));
        never_proves(&report);
        let [(line, state)] = &sinks(&report)[..] else {
            panic!("{name}: {:?}", sinks(&report))
        };
        assert_eq!(*line, 3, "{name}");
        assert_eq!(*state, unknown(), "{name}");
        let TaskState::Unknown(causes) = state else {
            unreachable!()
        };
        assert!(!causes.is_empty(), "{name}");
        assert_eq!(report.obligations.len(), 1, "{name}");
        assert!(
            located(&report).contains(&(3, Some("run".into()))),
            "{name}"
        );
    }
}

#[test]
fn rust_cold_route_unchanged() {
    let path = RepoPath::new("src/main.rs").unwrap();
    let key = CapturedPath::from_bytes(b"src/main.rs");
    let policy = PolicySource::new(
        RepoPath::new("policy.toml").unwrap(),
        "schema_version = 0\n",
    );
    let route = route_for(&path, cold::classify_project_path(&path));
    let file = SourceFile::new(
        route.grammar().unwrap().clone(),
        b"fn f() { ws.save(x); }\n".as_slice(),
    );
    let project = ProjectSnapshot::new(
        Some(policy.clone()),
        [(key.clone(), ProjectEntry::Captured(file))].into(),
        Default::default(),
    )
    .unwrap();
    // Strict capture lists Rust without opening it. Project capture indexes the source.
    let strict = Snapshot::new(
        Default::default(),
        [(key, SkipReason::UnsupportedLanguage)].into(),
        Default::default(),
        policy,
    );
    let report = cold::analyze_project(&project).unwrap();
    let legacy = cold::analyze(&strict).unwrap();
    let [row] = report.coverage().files.as_slice() else {
        panic!("expected one Rust file")
    };
    assert_eq!(row.language, "rust");
    assert_eq!((row.functions, row.unmatched_calls), (1, 1));
    assert!(report.analysis().unwrap().coverage.files.is_empty());
    assert!(legacy.coverage.files.is_empty());
    let digests = [to_pretty_document(&legacy), to_pretty_document(&report)]
        .map(|text| ContentDigest::of_bytes(fixed_version(&text, 1).as_bytes()).to_string());
    assert_eq!(
        digests,
        [
            "b3:d14adedab2e08c456677c7f781ab3efa187387f4b9dcf431a11a635355d389f7",
            "b3:0be4ce172ec4b8847bcc5435f784c77bd9e73643bedf5bb15c5f4979d776c68e",
        ]
    );
}
