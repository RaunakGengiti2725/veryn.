//! Promise guards only establish facts after a successful await.
#[allow(dead_code)]
#[path = "shared_straight/adapter.rs"]
mod adapter;
#[allow(dead_code)]
#[path = "shared_straight/fixtures.rs"]
mod fixtures;
use fixtures::{ALL, path, policy};
use veryn_core::{
    evidence::EvidenceBody,
    id::{RepoPath, SiteKind},
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{
        ResolvedClass::{self, EstablishedUnderModel, StaticCandidate},
        TaskState, VerificationTask,
    },
};
use veryn_lang::universal::Grammar::{Python, Typescript};
use veryn_verify::cold;
fn evidence(task: &VerificationTask) -> &EvidenceBody {
    assert_eq!(task.ledger.evidence_log().count(), 1);
    task.ledger.evidence_log().next().unwrap().body()
}
fn check(ts: &str, py: &str, kind: &str, want: ResolvedClass) {
    let text = format!(
        "import {{ requirePublisher }} from \"./auth\";\nimport {{ publish }} from \"./store\";\nexport async function run(user, doc, x, k) {{\n  {ts}\n}}\n"
    );
    // A row that must prove loads `doc`.
    let load = want == EstablishedUnderModel;
    let text = if load {
        fixtures::loaded(Typescript, &text)
    } else {
        text
    };
    let config = |g| policy(g).replace("kind = \"throws\"", &format!("kind = \"{kind}\""));
    let snapshot = Snapshot::new(
        [(
            RepoPath::new(path(Typescript)).unwrap(),
            FileEntry::new(text.as_str(), Language::TypeScript),
        )]
        .into(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), config(Typescript)),
    );
    let report = cold::analyze(&snapshot).unwrap();
    assert_eq!(report.obligations.len(), 1);
    let reference = &report.obligations[0].task;
    assert_eq!(reference.state, TaskState::Resolved(want), "{ts}");
    let expected = evidence(reference);
    for g in ALL {
        if g == Python && py.is_empty() {
            continue;
        }
        let source = if g == Python {
            format!(
                "from docflow.auth import require_publisher\nfrom docflow.store import publish\nasync def run(user, doc, x, k):\n    {}\n",
                py.replace('\n', "\n    ")
            )
        } else {
            text.clone()
        };
        let source = if load && g == Python {
            fixtures::loaded(g, &source)
        } else {
            source
        };
        let r = adapter::run(g, path(g), &source, &config(g));
        assert_eq!(r.outcomes.len(), 1);
        let checked = r.checked();
        let [(_, index, task)] = checked.as_slice() else {
            panic!("{source} {:?} {:?}", r.outcomes, r.lowered.gaps)
        };
        assert_eq!(task.state, reference.state, "{g:?} {source}");
        assert_eq!(r.calls_named("publish"), [*index]);
        let body = evidence(task);
        if g == Typescript {
            assert_eq!(body.path_witness, expected.path_witness);
            assert_eq!(body.fact_origins.len(), expected.fact_origins.len());
            for (shared, oxc) in body.fact_origins.iter().zip(&expected.fact_origins) {
                // The shared call index preserves syntax identity. Oxc tags the classified site.
                assert_eq!(shared.site.kind(), SiteKind::Call);
                assert_eq!(oxc.site.kind(), SiteKind::Guard);
                assert_eq!(shared.site.function(), oxc.site.function());
                assert_eq!(shared.site.callee_hint(), oxc.site.callee_hint());
                assert_eq!(shared.site.ordinal(), oxc.site.ordinal());
                assert_eq!(shared.at, oxc.at);
                // The shared route names a loaded row by its load, the Oxc route by its variable.
                assert_eq!(shared.fact, "Publisher(user#0,%t#1)");
                assert_eq!(oxc.fact, "Publisher(user#0,doc#0)");
            }
        }
        if want == EstablishedUnderModel {
            assert!(body.path_witness.is_none());
            assert_eq!(body.fact_origins.len(), 1);
            let guard = r.calls_named(fixtures::guard_name(g));
            assert_eq!(guard.len(), 1);
            for origin in &body.fact_origins {
                assert_eq!(origin.fact, "Publisher(user#0,%t#1)");
                assert_eq!(origin.at, r.call_location(guard[0]));
                assert_eq!(
                    origin.site,
                    r.lowered.inventory.mapped.index.calls[guard[0]].key
                );
            }
        } else {
            assert!(body.fact_origins.is_empty());
            let steps = &body.path_witness.as_ref().unwrap().steps;
            let mut expected_steps = vec![];
            if ts.starts_with("try") {
                expected_steps.push((
                    r.call_location(r.calls_named(fixtures::guard_name(g))[0]),
                    "completion unwind",
                ));
            }
            expected_steps.push((r.call_location(*index), "no derivation for doc#0"));
            assert_eq!(
                steps
                    .iter()
                    .map(|s| (s.at.clone(), s.note.as_str()))
                    .collect::<Vec<_>>(),
                expected_steps
            );
        }
    }
}
#[test]
fn async_throws() {
    for (ts, py, want) in [
        (
            "await requirePublisher(user, doc); publish(doc);",
            "await require_publisher(user, doc); publish(doc)",
            EstablishedUnderModel,
        ),
        (
            "const p = requirePublisher(user, doc); await p; publish(doc);",
            "p = require_publisher(user, doc); await p; publish(doc)",
            EstablishedUnderModel,
        ),
        (
            "requirePublisher(user, doc); publish(doc);",
            "require_publisher(user, doc); publish(doc)",
            StaticCandidate,
        ),
        (
            "const p = requirePublisher(user, doc); publish(doc); await p;",
            "p = require_publisher(user, doc); publish(doc); await p",
            StaticCandidate,
        ),
        (
            "let p = requirePublisher(user, doc); p = other(); await p; publish(doc);",
            "p = require_publisher(user, doc); p = other(); await p; publish(doc)",
            StaticCandidate,
        ),
        (
            "try { await requirePublisher(user, doc) } catch {} publish(doc);",
            "try: await require_publisher(user, doc)\nexcept: pass\npublish(doc)",
            StaticCandidate,
        ),
    ] {
        check(ts, py, "async_throws", want);
    }
}

#[test]
fn synchronous_guards_in_async_owner() {
    for body in [
        "requirePublisher(user, doc);",
        "try { requirePublisher(user, doc); } catch { return; }",
        "try { await requirePublisher(user, doc); } catch { return; }",
    ] {
        check(
            &format!("{body}\n  publish(doc);"),
            "",
            "throws",
            EstablishedUnderModel,
        );
    }
}
