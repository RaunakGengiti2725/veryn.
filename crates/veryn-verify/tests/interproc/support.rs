//! Cold-report harness for interprocedural summary tests. Rows are keyed by
//! the obligation's entry symbol and sink site, never by internal structs.
#![allow(dead_code)]
use std::collections::{BTreeMap, BTreeSet};
use veryn_core::{
    canon::to_compact_document,
    id::RepoPath,
    report::{Report, project::ProjectReport},
    snapshot::Snapshot,
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, SourceFile, project::route_for,
    },
    task::{ResolvedClass, TaskState},
};
use veryn_lang::universal::Grammar;
use veryn_verify::{bind::shared, cold, policy};

/// One analysis input: a policy and its source files (repo path, text).
pub struct Fixture {
    pub policy: &'static str,
    pub files: &'static [(&'static str, &'static str)],
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    Established,
    StaticCandidate,
    Unknown,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Row {
    /// Qualified symbol of the obligation's slice root.
    pub entry: String,
    /// Sink site callee hint and ordinal in its function.
    pub sink: String,
    pub class: Class,
    pub causes: BTreeSet<String>,
}

impl Row {
    /// The analysis finished a proof and one of its last rules took it away.
    /// Those rules look at a finished proof only and leave exactly one cause:
    /// `MayMutation` if the row may have changed through a call that the
    /// handler made (a call of a helper of the same file counts, even of an
    /// empty one), or `UnboundResource` if the row is an object of unknown
    /// origin that goes whole to the sink. Either cause alone therefore says
    /// that every fact of the proof was there.
    pub fn stopped(&self) -> bool {
        self.class == Class::Unknown
            && self.causes.len() == 1
            && (self.causes.contains("MayMutation") || self.causes.contains("UnboundResource"))
    }
}

/// Wrong code: no proof, and also no proof that only the last rules stopped.
/// Without the second half a false fact would stay hidden behind them.
#[track_caller]
pub fn assert_refused(row: &Row) {
    assert_ne!(row.class, Class::Established, "{row:?}");
    assert!(!row.stopped(), "a false fact completes a proof: {row:?}");
}

/// Correct code whose proof only the last rules stop, with this exact cause.
#[track_caller]
pub fn assert_stopped(row: &Row, cause: &str) {
    assert!(
        row.stopped() && row.causes.contains(cause),
        "{cause}: {row:?}"
    );
}

/// The fixture with a row of known origin: `run` gets an id in place of its
/// second parameter and loads the row under the old name with a declared
/// loader. In this form the hand-inlined code still proves.
pub fn loaded(fixture: &Fixture) -> Fixture {
    let [(file, text)] = fixture.files else {
        panic!("one file")
    };
    let python = file.ends_with(".py");
    let head = if python { "def run(" } else { "function run(" };
    let start = text.find(head).expect("run");
    let open = start + head.len();
    let close = open + text[open..].find(')').unwrap();
    let mut params: Vec<&str> = text[open..close].split(", ").collect();
    let row = std::mem::replace(&mut params[1], "id");
    let params = params.join(", ");
    let (before, after) = (&text[..open], &text[close..]);
    let (module, text) = if python {
        let body = after.strip_prefix("):\n").expect("body");
        let text = format!(
            "from docflow.store import loadDoc\n{before}{params}):\n    {row} = loadDoc(id)\n{body}"
        );
        ("docflow.store", text)
    } else {
        let body = after.strip_prefix(") {").expect("body");
        let wait = if text[..start].ends_with("async ") {
            "await "
        } else {
            ""
        };
        let text = format!(
            "import {{loadDoc}} from './store';\n{before}{params}) {{ const {row} = {wait}loadDoc(id);{body}"
        );
        ("./store", text)
    };
    let policy = format!(
        "{}[[loader]]\ncallee = {{ import = \"{module}\", name = \"loadDoc\" }}\nreturns_row = {{ table = \"docs\", key_arg = 0 }}\n",
        fixture.policy
    );
    Fixture {
        policy: Box::leak(policy.into_boxed_str()),
        files: Box::leak(Box::new([(*file, &*Box::leak(text.into_boxed_str()))])),
    }
}

/// With a loaded row the inlined code proves. The helper completes the same
/// proof, and only its call stops it.
#[track_caller]
pub fn assert_loaded_twin(summary: &Fixture, inlined: &Fixture) {
    let twin = one(&loaded(inlined));
    assert_eq!(twin.class, Class::Established, "loaded twin {twin:?}");
    let rows = cold(&loaded(summary));
    let mut run = rows.iter().filter(|r| r.entry == "run");
    assert_stopped(run.next().expect("row of run"), "MayMutation");
    assert_eq!(run.next(), None, "one row of run");
}

/// The allowed summary-versus-inlined disagreements. Each one is a
/// sound-direction precision gap: the summary side is never more certain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gap {
    None,
    /// G5-a partial establishment: the summary is Unknown while the twin is
    /// StaticCandidate or Unknown; cause sets differ only by
    /// InterproceduralNotSupported.
    PartialEstablishment,
    /// Both Unknown; the summary side may add OpaqueCall (and
    /// InterproceduralNotSupported for recursion) to the inlined causes.
    UnknownSummaryAddsOpaqueCall,
    /// G5-e (Q1 hedge): a synchronous helper never delivers its facts, so
    /// the summary is Unknown(InterproceduralNotSupported) while the twin is
    /// a proof that only the last rules stop ([`Row::stopped`]).
    SyncHelperNotDelivered,
    /// C9: the helper is not summarized (its IR is partial or missing), so
    /// the call stays an opaque call exactly as before summaries.
    IneligibleHelperOpaque,
    /// G5-h: the summary is declined, so the call is opaque. Either the
    /// helper returns a value that may alias a parameter or other
    /// caller-visible memory (its summary is
    /// Unknown(InterproceduralNotSupported)), or it is proven asynchronous
    /// and writes or escapes a parameter, which the caller's value numbering
    /// refuses to apply. The summary is Unknown, the twin is
    /// StaticCandidate or Unknown, and the causes differ only by
    /// InterproceduralNotSupported and OpaqueCall.
    DeclinedSummary,
    /// G5-b: the helper returns the guard promise (or a boolean) and the
    /// caller awaits it; summaries do not model establishment through a
    /// returned value, so the summary is refused while the twin is
    /// a proof that only the last rules stop.
    ReturnedValueEstablishment,
}

fn snapshot(fixture: &Fixture) -> ProjectSnapshot {
    let files = fixture.files;
    let mut entries = BTreeMap::new();
    for &(file, text) in files {
        let p = RepoPath::new(file).unwrap();
        let route = route_for(&p, cold::classify_project_path(&p));
        let entry = match route.grammar() {
            Some(id) => ProjectEntry::Captured(SourceFile::new(id.clone(), text.as_bytes())),
            None => panic!("fixture file {file} is not routed to a grammar"),
        };
        entries.insert(CapturedPath::from_bytes(file.as_bytes()), entry);
    }
    let policy = PolicySource::new(RepoPath::new("policy.toml").unwrap(), fixture.policy);
    ProjectSnapshot::new(Some(policy), entries, Default::default()).unwrap()
}

/// `schedule` is `None` for the default pool, or an explicit pool width and
/// seed, which perturb execution and merge order only.
pub fn project_report(fixture: &Fixture, schedule: Option<(usize, u64)>) -> ProjectReport {
    match schedule {
        None => cold::analyze_project(&snapshot(fixture)).unwrap(),
        Some((threads, seed)) => cold::Driver::new(threads)
            .unwrap()
            .analyze_project(&snapshot(fixture), Some(seed))
            .unwrap(),
    }
}

fn rows_of(report: &Report) -> Vec<Row> {
    let mut rows: Vec<Row> = report
        .obligations
        .iter()
        .map(|f| {
            let ob = &f.task.obligation;
            let (class, causes) = match &f.task.state {
                TaskState::Resolved(ResolvedClass::EstablishedUnderModel) => {
                    (Class::Established, BTreeSet::new())
                }
                TaskState::Resolved(ResolvedClass::StaticCandidate) => {
                    (Class::StaticCandidate, BTreeSet::new())
                }
                TaskState::Unknown(causes) => (
                    Class::Unknown,
                    causes.iter().map(|c| format!("{c:?}")).collect(),
                ),
                other => (Class::Other(format!("{other:?}")), BTreeSet::new()),
            };
            Row {
                entry: ob.slice_root.qualified_symbol().to_owned(),
                sink: format!("{}#{}", ob.site.callee_hint(), ob.site.ordinal()),
                class,
                causes,
            }
        })
        .collect();
    rows.sort();
    rows
}

/// Python is analyzed on the shared route, one file at a time, the way the
/// conformance suite runs it (tests/conformance/shared.rs:106-122).
fn shared_python(fixture: &Fixture) -> Option<Report> {
    match fixture.files {
        [(file, _)] if file.ends_with(".py") => Some(shared_report(fixture, Grammar::Python)),
        _ => None,
    }
}

/// Rows of a single-file fixture on the shared route under `grammar`. The
/// census helpers do not apply to TSX (they lower everything but .ts and .js
/// as Python), so TSX fixtures are checked through their rows only.
pub fn shared_rows(fixture: &Fixture, grammar: Grammar) -> Vec<Row> {
    rows_of(&shared_report(fixture, grammar))
}

fn shared_report(fixture: &Fixture, grammar: Grammar) -> Report {
    let [(file, text)] = fixture.files else {
        panic!("the shared route takes one file");
    };
    let configuration = Snapshot::new(
        Default::default(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), fixture.policy),
    );
    let inputs = cold::analyze(&configuration).unwrap().inputs;
    let parsed = policy::parse(fixture.policy).unwrap();
    let path = RepoPath::new(file).unwrap();
    shared::report(grammar, &path, text.as_bytes(), &parsed, inputs).unwrap()
}

pub fn cold(fixture: &Fixture) -> Vec<Row> {
    match shared_python(fixture) {
        Some(report) => rows_of(&report),
        None => {
            let r = project_report(fixture, None);
            assert!(
                r.shared().is_empty(),
                "shared route not counted by this scorer"
            );
            rows_of(r.analysis().unwrap())
        }
    }
}

/// Rows under an explicit schedule (TypeScript fixtures; the shared route is
/// single-file and sequential).
pub fn cold_scheduled(fixture: &Fixture, threads: usize, seed: u64) -> Vec<Row> {
    let r = project_report(fixture, Some((threads, seed)));
    assert!(
        r.shared().is_empty(),
        "shared route not counted by this scorer"
    );
    rows_of(r.analysis().unwrap())
}

pub fn report_bytes(fixture: &Fixture, schedule: Option<(usize, u64)>) -> Vec<u8> {
    to_compact_document(&project_report(fixture, schedule)).into_bytes()
}

/// The single row of a fixture that must have exactly one obligation.
pub fn one(fixture: &Fixture) -> Row {
    let rows = cold(fixture);
    let [row] = rows.as_slice() else {
        panic!("expected one obligation, got {rows:#?}")
    };
    row.clone()
}

/// Summary and hand-inlined twin agree on (entry, sink, class, causes), or
/// differ only by `allowed`. A proof that the last rules stop counts as the
/// same answer under either of their causes: the call of the helper gives
/// `MayMutation` where the inlined twin may have `UnboundResource`.
pub fn assert_twin(summary: &Fixture, inlined: &Fixture, allowed: Gap) {
    let s = cold(summary);
    let i = cold(inlined);
    assert_eq!(
        s.len(),
        i.len(),
        "obligation count\nsummary {s:#?}\ninlined {i:#?}"
    );
    for (a, b) in s.iter().zip(&i) {
        assert_eq!((&a.entry, &a.sink), (&b.entry, &b.sink), "keys");
        let ok = match allowed {
            Gap::None => a == b || (a.stopped() && b.stopped()),
            Gap::DeclinedSummary => {
                a == b
                    || (a.class == Class::Unknown
                        && !b.stopped()
                        && matches!(b.class, Class::StaticCandidate | Class::Unknown)
                        && a.causes
                            .symmetric_difference(&b.causes)
                            .all(|c| c == "InterproceduralNotSupported" || c == "OpaqueCall"))
            }
            Gap::PartialEstablishment => {
                a == b
                    || (a.class == Class::Unknown
                        && !b.stopped()
                        && matches!(b.class, Class::StaticCandidate | Class::Unknown)
                        && a.causes
                            .symmetric_difference(&b.causes)
                            .all(|c| c == "InterproceduralNotSupported"))
            }
            Gap::SyncHelperNotDelivered => {
                a == b
                    || (a.class == Class::Unknown
                        && b.stopped()
                        && a.causes.iter().all(|c| c == "InterproceduralNotSupported"))
            }
            Gap::ReturnedValueEstablishment => {
                a.class != Class::Established && !a.stopped() && b.stopped()
            }
            Gap::IneligibleHelperOpaque => {
                a.class == Class::Unknown
                    && b.class != Class::Established
                    && !b.stopped()
                    && a.causes.iter().all(|c| c == "OpaqueCall")
            }
            Gap::UnknownSummaryAddsOpaqueCall => {
                a.class == Class::Unknown
                    && b.class == Class::Unknown
                    && !b.stopped()
                    && a.causes.is_superset(&b.causes)
                    && a.causes
                        .difference(&b.causes)
                        .all(|c| c == "OpaqueCall" || c == "InterproceduralNotSupported")
            }
        };
        assert!(
            ok,
            "summary/inlined disagreement ({allowed:?})\nsummary {a:#?}\ninlined {b:#?}"
        );
    }
}

/// Summary status of `symbol` in the fixture's first file: `Some(true)`
/// Unknown, `Some(false)` usable, `None` no summary.
pub fn summary_of(fixture: &Fixture, symbol: &str) -> Option<bool> {
    census(fixture, symbol, false)
}

fn census(fixture: &Fixture, symbol: &str, reached_only: bool) -> Option<bool> {
    let policy = policy::parse(fixture.policy).expect("policy");
    let (file, text) = fixture.files[0];
    let census = veryn_verify::interproc::summary_census(
        &RepoPath::new(file).unwrap(),
        text.as_bytes(),
        &policy,
        reached_only,
    );
    *census.get(symbol).unwrap_or(&None)
}

/// A rebinding pin: the helper may keep a summary (the IR does not record
/// that its binding is reassigned), but no call of the file reaches it
/// through `Callee::Local`, because lowering never binds a call to a
/// reassigned name.
pub fn assert_unreached(fixture: &Fixture, symbol: &str) {
    let status = census(fixture, symbol, true);
    assert!(
        matches!(status, None | Some(true)),
        "a call reaches the live summary of {symbol}"
    );
}

/// A C9 pin: the helper has no summary, or only an Unknown one, so the
/// ineligibility label can never hide a live summary.
pub fn assert_ineligible(fixture: &Fixture, symbol: &str) {
    let status = summary_of(fixture, symbol);
    assert!(
        matches!(status, None | Some(true)),
        "{symbol} has a live summary"
    );
}

/// The helper is summarized with a usable (non-Unknown) summary.
pub fn assert_summarized(fixture: &Fixture, symbol: &str) {
    assert_eq!(summary_of(fixture, symbol), Some(false), "{symbol} summary");
}

/// Runs `f` on the fixture's report, on the same route as [`cold`].
pub fn with_report<R>(fixture: &Fixture, f: impl FnOnce(&Report) -> R) -> R {
    match shared_python(fixture) {
        Some(report) => f(&report),
        None => f(project_report(fixture, None).analysis().unwrap()),
    }
}
