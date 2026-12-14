//! The tree-sitter TypeScript, TSX and Python lanes: the shared route
//! (`bind::shared::report`), run on each bound case of the three grammars
//! whose shared lowering is active, with a policy for that case's model.
//!
//! Inputs are only the reviewed case text, its file name, its entry name and
//! its model id. Expected outcomes, other rows and other lanes are never read
//! here; every field of an observation comes from the route's own report,
//! read by the same mapping as the Oxc lane.

use veryn_core::id::RepoPath;
use veryn_core::report::{Inputs, Report as RouteReport};
use veryn_core::snapshot::{FileEntry, Language, PolicySource, Snapshot};
use veryn_lang::universal::Grammar;
use veryn_verify::{bind::shared, cold, policy as route_policy};

use super::bindings::{Bindings, Case};
use super::mutations::Corpus;
use super::oxc;
use super::policy::{self, Modules};
use super::results::{Frontend, Lane, Observation, Outcome};

/// One connected tree-sitter lane: its grammar and its case file's modules.
pub(super) struct Shared {
    pub(super) lane: Lane,
    grammar: Grammar,
    language: Language,
    modules: &'static Modules,
}

/// The three lanes this adapter fills, in matrix order.
pub(super) const LANES: [Shared; 3] = [
    Shared {
        lane: Lane {
            frontend: Frontend::TreeSitter,
            grammar: "typescript",
        },
        grammar: Grammar::Typescript,
        language: Language::TypeScript,
        modules: &policy::TYPESCRIPT,
    },
    Shared {
        lane: Lane {
            frontend: Frontend::TreeSitter,
            grammar: "tsx",
        },
        grammar: Grammar::Tsx,
        language: Language::TypeScript,
        modules: &policy::TYPESCRIPT,
    },
    Shared {
        lane: Lane {
            frontend: Frontend::TreeSitter,
            grammar: "python",
        },
        grammar: Grammar::Python,
        language: Language::Python,
        modules: &policy::PYTHON,
    },
];

/// One observation per lane and scenario id: lane by lane, ids in the given
/// order.
pub(super) fn observe(corpus: &Corpus, bound: &[Bindings], ids: &[&str]) -> Vec<Observation> {
    LANES
        .iter()
        .flat_map(|s| {
            let b = bound.iter().find(|b| b.grammar == s.lane.grammar);
            ids.iter().map(move |&id| Observation {
                lane: s.lane,
                id: id.to_owned(),
                outcome: match b.and_then(|b| b.case(id).map(|c| (b, c))) {
                    None => Outcome::Unsupported(format!("no {} case bound", s.lane.grammar)),
                    Some((b, case)) => match run(s, corpus, b, case) {
                        Err(e) => Outcome::Unsupported(e),
                        Ok(report) => oxc::outcome(
                            "shared",
                            s.modules,
                            oxc::source(corpus, b, case).unwrap_or(""),
                            case,
                            &report,
                        ),
                    },
                },
            })
        })
        .collect()
}

/// The analysis inputs for one case: the configuration the cold route
/// records for this policy, with the snapshot digest of the case file and the
/// policy text. A function of the case bytes, its path and the policy only.
fn inputs(s: &Shared, path: &RepoPath, text: &str, rules: &str) -> Result<Inputs, String> {
    let policy_path = RepoPath::new("policy.toml").map_err(|e| format!("{e:?}"))?;
    let case = Snapshot::new(
        [(path.clone(), FileEntry::new(text, s.language))].into(),
        Default::default(),
        Default::default(),
        PolicySource::new(policy_path.clone(), rules),
    );
    let configuration = Snapshot::new(
        Default::default(),
        Default::default(),
        Default::default(),
        PolicySource::new(policy_path, rules),
    );
    let mut inputs = cold::analyze(&configuration)
        .map_err(|e| e.to_string())?
        .inputs;
    inputs.snapshot = *case.digest();
    Ok(inputs)
}

/// Run the shared route on one case. Each error names its source; only an
/// error from the entry itself reads "shared route error".
fn run(s: &Shared, corpus: &Corpus, b: &Bindings, case: &Case) -> Result<RouteReport, String> {
    let text = oxc::source(corpus, b, case)?;
    let rules = policy::text(s.modules, &case.source, &case.entry, &case.policy)
        .ok_or_else(|| format!("no shared policy for model {}", case.policy))?;
    let parsed = route_policy::parse(&rules).map_err(|e| format!("policy error: {e}"))?;
    let path = RepoPath::new(case.source.as_str()).map_err(|e| format!("{e:?}"))?;
    let inputs = inputs(s, &path, text, &rules).map_err(|e| format!("inputs error: {e}"))?;
    shared::report(s.grammar, &path, text.as_bytes(), &parsed, inputs)
        .map_err(|e| format!("shared route error: {e}"))
}

#[test]
fn shared_route_unknowns_are_located() {
    use veryn_core::{evidence::UnknownCause, task::TaskState};
    let (corpus, catalog, bound) = super::corpus_ok();
    for s in &LANES {
        let b = bound.iter().find(|b| b.grammar == s.lane.grammar).unwrap();
        for id in catalog.sorted_ids() {
            let c = b.case(id).unwrap();
            let report = run(s, &corpus, b, c).unwrap();
            // Another record with the same cause must not mask a missing location.
            // This corpus has no operation-less table failures.
            for unknown in &report.unknowns {
                assert!(
                    unknown.at.is_some(),
                    "{} {id} missing location for {unknown:?}",
                    s.lane.name()
                );
            }
            for f in &report.obligations {
                let name = f.task.obligation.site.function().qualified_symbol();
                let TaskState::Unknown(causes) = &f.task.state else {
                    continue;
                };
                for cause in causes.iter() {
                    // Each case policy names only its own entry. No operation-less
                    // table failures (module ParseError or FrontendPanic) occur here.
                    if *cause == UnknownCause::InterproceduralNotSupported {
                        assert_ne!(name, c.entry, "{} {id} targeted entry", s.lane.name());
                    } else {
                        assert!(
                            report
                                .unknowns
                                .iter()
                                .any(|u| u.cause == *cause && u.at.is_some()),
                            "{} {id} {name} missing location for {cause:?}",
                            s.lane.name()
                        );
                    }
                }
            }
        }
    }
}
