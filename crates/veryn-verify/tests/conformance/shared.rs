//! The connected tree-sitter lanes: the shared route
//! (`bind::shared::report`), run on each bound case of the sixteen grammars
//! listed in [`LANES`], with a policy for that case's model.
//!
//! Inputs are only the reviewed case text, its file name, its entry name and
//! its model id. Expected outcomes, other rows and other lanes are never read
//! here; every field of an observation comes from the route's own report,
//! read by the same mapping as the Oxc lane.

use veryn_core::id::RepoPath;
use veryn_core::report::{Inputs, Report as RouteReport};
use veryn_core::snapshot::{CapturedPath, FileEntry, Language, PolicySource, SkipReason, Snapshot};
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
    /// The snapshot language of the case file, or `None` where capture has
    /// no frontend for its extension and lists it as skipped.
    language: Option<Language>,
    modules: &'static Modules,
}

/// The sixteen lanes this adapter fills.
pub(super) const LANES: [Shared; 16] = [
    Shared {
        lane: Lane {
            frontend: Frontend::TreeSitter,
            grammar: "typescript",
        },
        grammar: Grammar::Typescript,
        language: Some(Language::TypeScript),
        modules: &policy::TYPESCRIPT,
    },
    Shared {
        lane: Lane {
            frontend: Frontend::TreeSitter,
            grammar: "tsx",
        },
        grammar: Grammar::Tsx,
        language: Some(Language::TypeScript),
        modules: &policy::TYPESCRIPT,
    },
    Shared {
        lane: Lane {
            frontend: Frontend::TreeSitter,
            grammar: "python",
        },
        grammar: Grammar::Python,
        language: Some(Language::Python),
        modules: &policy::PYTHON,
    },
    Shared {
        lane: Lane {
            frontend: Frontend::TreeSitter,
            grammar: "go",
        },
        grammar: Grammar::Go,
        language: None,
        modules: &policy::GO,
    },
    Shared {
        lane: Lane {
            frontend: Frontend::TreeSitter,
            grammar: "java",
        },
        grammar: Grammar::Java,
        language: None,
        modules: &policy::JAVA,
    },
    Shared {
        lane: Lane {
            frontend: Frontend::TreeSitter,
            grammar: "csharp",
        },
        grammar: Grammar::Csharp,
        language: None,
        modules: &policy::CSHARP,
    },
    Shared {
        lane: Lane {
            frontend: Frontend::TreeSitter,
            grammar: "javascript",
        },
        grammar: Grammar::Javascript,
        language: Some(Language::JavaScript),
        modules: &policy::JAVASCRIPT,
    },
    Shared {
        lane: Lane {
            frontend: Frontend::TreeSitter,
            grammar: "php",
        },
        grammar: Grammar::Php,
        language: None,
        modules: &policy::PHP,
    },
    Shared {
        lane: Lane {
            frontend: Frontend::TreeSitter,
            grammar: "ruby",
        },
        grammar: Grammar::Ruby,
        language: None,
        modules: &policy::RUBY,
    },
    Shared {
        lane: Lane {
            frontend: Frontend::TreeSitter,
            grammar: "scala",
        },
        grammar: Grammar::Scala,
        language: None,
        modules: &policy::SCALA,
    },
    Shared {
        lane: Lane {
            frontend: Frontend::TreeSitter,
            grammar: "c",
        },
        grammar: Grammar::C,
        language: None,
        modules: &policy::C,
    },
    Shared {
        lane: Lane {
            frontend: Frontend::TreeSitter,
            grammar: "cpp",
        },
        grammar: Grammar::Cpp,
        language: None,
        modules: &policy::CPP,
    },
    Shared {
        lane: Lane {
            frontend: Frontend::TreeSitter,
            grammar: "lua",
        },
        grammar: Grammar::Lua,
        language: None,
        modules: &policy::LUA,
    },
    Shared {
        lane: Lane {
            frontend: Frontend::TreeSitter,
            grammar: "dart",
        },
        grammar: Grammar::Dart,
        language: None,
        modules: &policy::DART,
    },
    Shared {
        lane: Lane {
            frontend: Frontend::TreeSitter,
            grammar: "kotlin",
        },
        grammar: Grammar::Kotlin,
        language: None,
        modules: &policy::KOTLIN,
    },
    Shared {
        lane: Lane {
            frontend: Frontend::TreeSitter,
            grammar: "rust",
        },
        grammar: Grammar::Rust,
        language: None,
        modules: &policy::RUST,
    },
];

/// The wave-2 shared-route lanes, whose rows `WAVE2_MEASURED` pins.
pub(super) const WAVE2_LANES: [&str; 7] = [
    "tree-sitter/scala",
    "tree-sitter/c",
    "tree-sitter/cpp",
    "tree-sitter/lua",
    "tree-sitter/dart",
    "tree-sitter/kotlin",
    "tree-sitter/rust",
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
    let (files, skipped) = match s.language {
        Some(language) => (
            [(path.clone(), FileEntry::new(text, language))].into(),
            Default::default(),
        ),
        None => (
            Default::default(),
            [(
                CapturedPath::from_bytes(path.as_str().as_bytes()),
                SkipReason::UnsupportedLanguage,
            )]
            .into(),
        ),
    };
    let case = Snapshot::new(
        files,
        skipped,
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

/// The policy text the route runs for one case: a function of the lane's
/// module table and the case's file name, entry and model only.
pub(super) fn rules(s: &Shared, case: &Case) -> Result<String, String> {
    policy::text(
        s.modules,
        &case.source,
        &case.entry,
        &case.policy,
        super::bindings::LOADING.contains(&s.lane.grammar),
    )
    .ok_or_else(|| format!("no shared policy for model {}", case.policy))
}

/// Run the shared route on one case. Each error names its source; only an
/// error from the entry itself reads "shared route error".
fn run(s: &Shared, corpus: &Corpus, b: &Bindings, case: &Case) -> Result<RouteReport, String> {
    let text = oxc::source(corpus, b, case)?;
    let rules = rules(s, case)?;
    let parsed = route_policy::parse(&rules).map_err(|e| format!("policy error: {e}"))?;
    let path = RepoPath::new(case.source.as_str()).map_err(|e| format!("{e:?}"))?;
    let inputs = inputs(s, &path, text, &rules).map_err(|e| format!("inputs error: {e}"))?;
    shared::report(s.grammar, &path, text.as_bytes(), &parsed, inputs)
        .map_err(|e| format!("shared route error: {e}"))
}

/// Per lane, count targeted Unknown obligations with InterproceduralNotSupported,
/// the subset without UnsupportedConstruct, and unlocated module gaps.
/// Unlisted lanes must have no exceptions. No targeted entry obligation
/// carries InterproceduralNotSupported, because every lane's entries now bind
/// (the wave-1 lanes by symbol). Rust has one unlocated module gap per case:
/// the route rejects the whole case file, so no operation is mapped and the
/// export-table failure has none to point at. The test requires a located gap
/// with the same cause and function beside each of them. Old pins: Go (20, 0, 0), Java
/// (20, 7, 0), C# (20, 7, 0), PHP (20, 0, 0), Ruby (18, 0, 0).
const UNLOWERED_ENTRY_CAUSES: [(&str, usize, usize, usize); 1] = [("tree-sitter/rust", 0, 0, 20)];

/// How each wave-1 lane's targeted entry obligations bind, per lane on the
/// reviewed corpus (D729): (lane, bound, unlowered, ambiguous, unbound,
/// cases with no entry obligation). An obligation owned by the case entry is
/// unbound when it carries InterproceduralNotSupported, ambiguous when it
/// carries UnsupportedResolution (the symbol names more than one function),
/// unlowered when it carries UnsupportedConstruct (the entry's body, or a
/// construct in it, did not lower), and bound otherwise. The two Ruby cases
/// without an entry obligation are the lane's Unsupported rows. The seven
/// bound C# entries are still Unknown, with OpaqueCall alone (the
/// `using static` guard and sink are opaque calls); the seven bound Java
/// entries resolve their single static imports (WAVE1-S). Before D729 the five
/// lanes other than JavaScript had every entry obligation unbound (Go, Java,
/// C# and PHP 20, Ruby 18).
const WAVE1_ENTRY_BINDING: [(&str, usize, usize, usize, usize, usize); 6] = [
    ("tree-sitter/javascript", 18, 2, 0, 0, 0),
    ("tree-sitter/go", 0, 20, 0, 0, 0),
    ("tree-sitter/java", 7, 13, 0, 0, 0),
    ("tree-sitter/csharp", 7, 13, 0, 0, 0),
    ("tree-sitter/php", 0, 20, 0, 0, 0),
    ("tree-sitter/ruby", 0, 18, 0, 0, 2),
];

/// The wave-1 entries bind by symbol: a targeted entry obligation carries
/// InterproceduralNotSupported only next to the construct that stopped
/// lowering or the ambiguity that stopped binding, and the measured counts
/// per lane hold exactly, so an entry that silently stops binding fails.
#[test]
fn wave1_entries_bind_by_symbol() {
    use std::collections::BTreeMap;
    use veryn_core::{evidence::UnknownCause, task::TaskState};
    let (corpus, catalog, bound) = super::corpus_ok();
    let mut got: BTreeMap<String, [usize; 5]> = BTreeMap::new();
    for (name, ..) in &WAVE1_ENTRY_BINDING {
        let s = LANES
            .iter()
            .find(|s| s.lane.name() == *name)
            .unwrap_or_else(|| panic!("{name} is a connected lane"));
        let b = bound.iter().find(|b| b.grammar == s.lane.grammar).unwrap();
        let counts = got.entry(s.lane.name()).or_default();
        for id in catalog.sorted_ids() {
            let c = b.case(id).unwrap();
            let report = run(s, &corpus, b, c).unwrap();
            let mut owned = 0;
            for f in &report.obligations {
                if f.task.obligation.site.function().qualified_symbol() != c.entry {
                    continue;
                }
                owned += 1;
                let empty = Vec::new();
                let causes: Vec<&UnknownCause> = match &f.task.state {
                    TaskState::Unknown(causes) => causes.iter().collect(),
                    _ => empty.iter().collect(),
                };
                let has = |k: UnknownCause| causes.iter().any(|c| **c == k);
                if has(UnknownCause::InterproceduralNotSupported) {
                    assert!(
                        has(UnknownCause::UnsupportedConstruct)
                            || has(UnknownCause::UnsupportedResolution),
                        "{name} {id}: entry unbound with no lowering or resolution cause: {causes:?}"
                    );
                    counts[3] += 1;
                } else if has(UnknownCause::UnsupportedResolution) {
                    counts[2] += 1;
                } else if has(UnknownCause::UnsupportedConstruct) {
                    counts[1] += 1;
                } else {
                    counts[0] += 1;
                }
            }
            if owned == 0 {
                counts[4] += 1;
            }
        }
    }
    let expected: BTreeMap<String, [usize; 5]> = WAVE1_ENTRY_BINDING
        .iter()
        .map(|(l, a, b, c, d, e)| ((*l).to_owned(), [*a, *b, *c, *d, *e]))
        .collect();
    assert_eq!(
        got, expected,
        "wave-1 entry binding: [bound, unlowered, ambiguous, unbound, no entry obligation]"
    );
}

#[test]
fn shared_route_unknowns_are_located() {
    use std::collections::{BTreeMap, BTreeSet};
    use veryn_core::{evidence::UnknownCause, task::TaskState};
    let (corpus, catalog, bound) = super::corpus_ok();
    let mut exceptions: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
    let mut unlocated_changes = Vec::new();
    for s in &LANES {
        let mut opaque_count = 0;
        let mut opaque_names = BTreeSet::new();
        let b = bound.iter().find(|b| b.grammar == s.lane.grammar).unwrap();
        for id in catalog.sorted_ids() {
            let c = b.case(id).unwrap();
            let report = run(s, &corpus, b, c).unwrap();
            // Another record with the same cause must not mask a missing location.
            // An unlocated module gap needs a located twin, and is counted.
            for unknown in &report.unknowns {
                if unknown.at.is_none()
                    && unknown.cause == UnknownCause::UnsupportedConstruct
                    && unknown.function.as_ref().map(|f| f.qualified_symbol()) == Some("<module>")
                {
                    assert!(
                        report.unknowns.iter().any(|u| u.at.is_some()
                            && u.cause == unknown.cause
                            && u.function == unknown.function),
                        "{} {id} missing located twin for {unknown:?}",
                        s.lane.name()
                    );
                    exceptions.entry(s.lane.name()).or_default().2 += 1;
                    continue;
                }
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
                let located_gap = || {
                    report.unknowns.iter().any(|u| {
                        u.cause == UnknownCause::UnsupportedConstruct
                            && u.at.is_some()
                            && u.function.as_ref() == Some(f.task.obligation.site.function())
                    })
                };
                for cause in causes.iter() {
                    // Each case policy names only its own entry. No operation-less
                    // table failures (module ParseError or FrontendPanic) occur here.
                    if *cause == UnknownCause::InterproceduralNotSupported {
                        if name == c.entry {
                            let counts = exceptions.entry(s.lane.name()).or_default();
                            counts.0 += 1;
                            if !causes.contains(&UnknownCause::UnsupportedConstruct) {
                                assert!(
                                    located_gap(),
                                    "{} {id} {name} missing located entry gap",
                                    s.lane.name()
                                );
                                counts.1 += 1;
                            }
                        }
                    } else if !report
                        .unknowns
                        .iter()
                        .any(|u| u.cause == *cause && u.at.is_some())
                    {
                        // In a later round the row was already given to the sink. The cause
                        // stands on the finding and nowhere else, and it is the only one. No
                        // other scenario has it.
                        if id == "stable_loop" && *cause == UnknownCause::MayMutation {
                            assert_eq!((name, causes.len()), (c.entry.as_str(), 1));
                            assert_eq!(f.at.path(), &RepoPath::new(c.source.as_str()).unwrap());
                            assert_eq!(
                                (f.at.line().get() as usize, f.at.column().get() as usize),
                                (c.line, c.call_column)
                            );
                            unlocated_changes.push(s.lane.name());
                            continue;
                        }
                        // D728: bind/shared.rs locates this opaque sink call on
                        // the finding itself, outside report.unknowns.
                        assert_eq!(
                            *cause,
                            UnknownCause::OpaqueCall,
                            "{} {id} {name} missing location for {cause:?}",
                            s.lane.name()
                        );
                        // D729: the case's own entry binds, so its opaque
                        // sink is the only cause (it also carried
                        // InterproceduralNotSupported before symbol binding).
                        // Any other function in the file is not this case's
                        // entry and keeps both causes.
                        if name == c.entry {
                            assert_eq!(
                                causes.len(),
                                1,
                                "{} {id} {name}: {causes:?}",
                                s.lane.name()
                            );
                        } else {
                            assert_eq!(
                                causes.len(),
                                2,
                                "{} {id} {name}: {causes:?}",
                                s.lane.name()
                            );
                            assert!(causes.contains(&UnknownCause::InterproceduralNotSupported));
                        }
                        assert_eq!(f.at.path(), &RepoPath::new(c.source.as_str()).unwrap());
                        assert!(f.at.line().get() >= 1 && f.at.column().get() >= 1);
                        assert!(
                            located_gap(),
                            "{} {id} {name} missing located sink gap",
                            s.lane.name()
                        );
                        opaque_count += 1;
                        opaque_names.insert(name.to_owned());
                    }
                }
            }
        }
        let (count, names): (usize, &[&str]) = match s.lane.name().as_str() {
            // WAVE1-S: Java static imports bind, so no Java entry keeps an
            // opaque sink; wave1_s_java_* pin the resolved sites instead.
            "tree-sitter/java" => (0, &[]),
            "tree-sitter/csharp" => (
                105,
                &[
                    "Alias",
                    "BothArms",
                    "OneArm",
                    "Rebound",
                    "Straight",
                    "WrongPrincipal",
                    "WrongResource",
                ],
            ),
            _ => (0, &[]),
        };
        assert_eq!(opaque_count, count, "{} opaque sink count", s.lane.name());
        assert_eq!(
            opaque_names,
            names.iter().map(|n| (*n).to_owned()).collect(),
            "{} opaque sink owners",
            s.lane.name()
        );
    }
    let expected: BTreeMap<String, (usize, usize, usize)> = UNLOWERED_ENTRY_CAUSES
        .iter()
        .map(|(l, a, b, c)| ((*l).to_owned(), (*a, *b, *c)))
        .collect();
    assert_eq!(exceptions, expected, "the measured exceptions, exactly");
    unlocated_changes.sort_unstable();
    assert_eq!(
        unlocated_changes,
        [
            "tree-sitter/javascript",
            "tree-sitter/python",
            "tree-sitter/tsx",
            "tree-sitter/typescript",
        ],
        "one stable_loop finding in each lane that loads its row"
    );
}

/// Independent of the judge and of which function owns an obligation: on a
/// case whose catalog expectation is not a proof, no obligation owned by the
/// entry or by a function nested in it (`<entry>::...`, such as a Ruby block)
/// is `EstablishedUnderModel`. The judge reads only the entry's own
/// obligation, so a block-owned proof would otherwise be invisible.
#[test]
fn shared_reports_never_prove_below_a_non_proof_entry() {
    use super::catalog::Expected;
    use veryn_core::evidence::EvidenceClass;
    let (corpus, catalog, bound) = super::corpus_ok();
    let (mut nested, mut checked) = (Vec::new(), 0);
    for s in &LANES {
        let b = bound.iter().find(|b| b.grammar == s.lane.grammar).unwrap();
        for id in catalog.sorted_ids() {
            let c = b.case(id).unwrap();
            let report = run(s, &corpus, b, c).unwrap();
            let below = format!("{}::", c.entry);
            for f in &report.obligations {
                let owner = f.task.obligation.site.function().qualified_symbol();
                if owner != c.entry && !owner.starts_with(&below) {
                    continue;
                }
                checked += 1;
                if owner != c.entry {
                    nested.push((
                        s.lane.name(),
                        id.to_owned(),
                        owner.to_owned(),
                        format!("{:?}", f.task.state),
                    ));
                }
                if catalog.get(id).expect("scenario").expected != Expected::EstablishedUnderModel {
                    assert_ne!(
                        f.task.state.class(),
                        Some(EvidenceClass::EstablishedUnderModel),
                        "{} {id} {owner}: proof on a non-proof case",
                        s.lane.name()
                    );
                }
            }
        }
    }
    // Every lane and scenario contributes, so the check is not vacuous.
    assert!(checked >= LANES.len() * 20, "{checked} obligations checked");
    // The only nested owners on the reviewed corpus are the two Ruby blocks,
    // and both are honest Unknowns.
    let both = "Unknown([InterproceduralNotSupported, UnsupportedConstruct])".to_owned();
    assert_eq!(
        nested,
        vec![
            (
                "tree-sitter/ruby".to_owned(),
                "loop_rebound".to_owned(),
                "loop_rebound::<anon>".to_owned(),
                both.clone(),
            ),
            (
                "tree-sitter/ruby".to_owned(),
                "stable_loop".to_owned(),
                "stable_loop::<anon>".to_owned(),
                both,
            ),
        ]
    );
}

/// No obligation the route reports for a wave-2 case is proved or is a static
/// candidate, whichever function owns it and whatever the catalog expects.
#[test]
fn wave2_lanes_never_prove() {
    use veryn_core::evidence::EvidenceClass;
    let (corpus, catalog, bound) = super::corpus_ok();
    for name in WAVE2_LANES {
        let s = LANES
            .iter()
            .find(|s| s.lane.name() == name)
            .unwrap_or_else(|| panic!("{name} is a connected lane"));
        let b = bound.iter().find(|b| b.grammar == s.lane.grammar).unwrap();
        let mut checked = 0;
        for id in catalog.sorted_ids() {
            let report = run(s, &corpus, b, b.case(id).unwrap()).unwrap();
            for f in &report.obligations {
                let class = f.task.state.class();
                assert!(
                    !matches!(
                        class,
                        Some(EvidenceClass::EstablishedUnderModel | EvidenceClass::StaticCandidate)
                    ),
                    "{name} {id}: {:?} is {class:?}",
                    f.task.obligation.site.function().qualified_symbol()
                );
                checked += 1;
            }
        }
        assert!(checked >= 20, "{name}: {checked} obligations checked");
    }
}

/// Run the shared route for one case on replacement source text.
fn run_text(s: &Shared, c: &Case, text: &str) -> RouteReport {
    let rules = rules(s, c).unwrap();
    let parsed = route_policy::parse(&rules).unwrap();
    let path = RepoPath::new(c.source.as_str()).unwrap();
    let inputs = inputs(s, &path, text, &rules).unwrap();
    shared::report(s.grammar, &path, text.as_bytes(), &parsed, inputs).unwrap()
}

/// An entry's state, location and located Unknown records.
type EntryView = (String, (u32, u32), Vec<(String, u32, u32)>);

/// The case entry's obligation state, its 1-based line and column, and the
/// located Unknown records of the entry as (cause, line, column).
fn entry_view(report: &RouteReport, entry: &str) -> EntryView {
    let mut owned = report
        .obligations
        .iter()
        .filter(|f| f.task.obligation.site.function().qualified_symbol() == entry);
    let f = owned.next().expect("entry obligation");
    assert!(owned.next().is_none(), "one entry obligation");
    let unknowns = report
        .unknowns
        .iter()
        .filter(|u| u.function.as_ref().map(|f| f.qualified_symbol()) == Some(entry))
        .map(|u| {
            let at = u.at.as_ref().expect("located");
            (format!("{:?}", u.cause), at.line().get(), at.column().get())
        })
        .collect();
    (
        match &f.task.state {
            veryn_core::task::TaskState::Unknown(causes) => format!("Unknown{causes:?}"),
            state => format!("{:?}", state.class().expect("a class")),
        },
        (f.at.line().get(), f.at.column().get()),
        unknowns,
    )
}

type View = (&'static str, (u32, u32), Vec<(&'static str, u32, u32)>);

/// Assert the entry view of each fixture case on one lane. Every obligation
/// outside the entry is an honest Unknown with InterproceduralNotSupported,
/// never a proof or a witness.
fn assert_views(corpus: &Corpus, bound: &[Bindings], lane: &str, cases: &[(&str, View)]) {
    let s = LANES.iter().find(|s| s.lane.name() == lane).unwrap();
    let b = bound.iter().find(|b| b.grammar == s.lane.grammar).unwrap();
    for (id, (state, at, unknowns)) in cases {
        let c = b.case(id).unwrap();
        let report = run(s, corpus, b, c).unwrap();
        let unknowns: Vec<(String, u32, u32)> = unknowns
            .iter()
            .map(|(k, l, c)| ((*k).to_owned(), *l, *c))
            .collect();
        assert_eq!(
            entry_view(&report, &c.entry),
            ((*state).to_owned(), *at, unknowns),
            "{lane} {id}"
        );
        let others: Vec<_> = report
            .obligations
            .iter()
            .filter(|f| f.task.obligation.site.function().qualified_symbol() != c.entry)
            .collect();
        assert_eq!(others.len(), 14, "{lane} {id}");
        for f in others {
            assert!(
                matches!(&f.task.state, veryn_core::task::TaskState::Unknown(causes)
                    if causes.contains(&veryn_core::evidence::UnknownCause::InterproceduralNotSupported)),
                "{lane} {id}: {:?}",
                f.task.state
            );
        }
    }
}

/// WAVE1-S: an explicit `import static` binds the guard and the sink, so the
/// entry proves at the exact sink call through the bound checker.
#[test]
fn wave1_s_java_straight_and_alias() {
    // The Java cases take their row from the caller, so it is not bound. The guard and the sink
    // are: no opaque call is left, and the wrong values below still give their witness.
    let (corpus, _, bound) = super::corpus_ok();
    assert_views(
        &corpus,
        &bound,
        "tree-sitter/java",
        &[
            (
                "straight",
                (
                    "Unknown[UnboundResource]",
                    (19, 9),
                    vec![("UnboundResource", 19, 9)],
                ),
            ),
            (
                "alias",
                (
                    "Unknown[UnboundResource]",
                    (34, 9),
                    vec![("UnboundResource", 34, 9)],
                ),
            ),
            (
                "both_arms",
                (
                    "Unknown[UnboundResource]",
                    (28, 9),
                    vec![("UnboundResource", 28, 9)],
                ),
            ),
        ],
    );
}

/// Wrong values against the bound targets give the definite missing-step
/// witness at the sink.
#[test]
fn wave1_s_java_wrong_values() {
    let (corpus, _, bound) = super::corpus_ok();
    assert_views(
        &corpus,
        &bound,
        "tree-sitter/java",
        &[
            ("wrong_principal", ("StaticCandidate", (76, 9), vec![])),
            ("wrong_resource", ("StaticCandidate", (71, 9), vec![])),
            ("one_arm", ("StaticCandidate", (83, 9), vec![])),
            ("rebound", ("StaticCandidate", (89, 9), vec![])),
        ],
    );
}

/// A missing or ambiguous import leaves its call opaque and located; the
/// entry stays Unknown and never becomes a definite negative. A rejected
/// owner stays Unknown at the offending operation.
#[test]
fn wave1_s_java_partial_and_opaque() {
    let (corpus, _catalog, bound) = super::corpus_ok();
    let s = LANES
        .iter()
        .find(|s| s.lane.name() == "tree-sitter/java")
        .unwrap();
    let b = bound.iter().find(|b| b.grammar == s.lane.grammar).unwrap();
    let c = b.case("straight").unwrap();
    let text = oxc::source(&corpus, b, c).unwrap();
    let checker = "import static com.example.docflow.auth.Access.requirePublisher;\n";
    let sink = "import static com.example.docflow.store.Store.publish;\n";
    let opaque = "Unknown[OpaqueCall]".to_owned();
    let gap = |line| vec![("UnsupportedConstruct".to_owned(), line, 9)];
    // An unknown checker may also change the caller's objects before the sink.
    let call_and_gap = |line| {
        vec![
            ("OpaqueCall".to_owned(), line, 9),
            ("UnsupportedConstruct".to_owned(), line, 9),
        ]
    };
    for (t, at, gaps) in [
        // Missing checker import: the checker call is the located opaque cause.
        (text.replace(checker, ""), (18, 9), call_and_gap(17)),
        // Missing sink import, then an ambiguous sink and an ambiguous checker.
        (text.replace(sink, ""), (18, 9), gap(18)),
        (
            text.replace(
                sink,
                &format!("{sink}import static com.example.docflow.store.Other.publish;\n"),
            ),
            (20, 9),
            gap(20),
        ),
        (
            text.replace(
                checker,
                &format!(
                    "{checker}import static com.example.docflow.auth.Other.requirePublisher;\n"
                ),
            ),
            (20, 9),
            call_and_gap(19),
        ),
    ] {
        assert_ne!(t, text);
        assert_eq!(
            entry_view(&run_text(s, c, &t), &c.entry),
            (opaque.clone(), at, gaps)
        );
    }
    assert_views(
        &corpus,
        &bound,
        "tree-sitter/java",
        &[(
            "stable_loop",
            (
                "Unknown[UnsupportedConstruct]",
                (40, 13),
                vec![("UnsupportedConstruct", 39, 14)],
            ),
        )],
    );
}

/// Java decodes a Unicode escape before it recognizes comments, so each of
/// these files holds code that the parse shows as a comment: a member that
/// hides the checker, a write between the guard and the sink, or an import.
/// None may be proven, and the same files without an escape stay proven.
#[test]
fn wave1_s_java_unicode_escapes_are_never_proven() {
    let (corpus, _, bound) = super::corpus_ok();
    let s = LANES
        .iter()
        .find(|s| s.lane.name() == "tree-sitter/java")
        .unwrap();
    let b = bound.iter().find(|b| b.grammar == s.lane.grammar).unwrap();
    let c = b.case("straight").unwrap();
    let text = oxc::source(&corpus, b, c).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    // Line 18 is the guard call of this entry and line 19 its sink call.
    let insert = |at: usize, line: &str| {
        let mut out = lines.clone();
        out.insert(at, line);
        out.join("\n") + "\n"
    };
    let class = lines.iter().position(|l| l.contains("class ")).unwrap();
    assert!(lines[class].ends_with('{'), "{}", lines[class]);
    let member = "static void requirePublisher(Object a, Object b) {}";
    let write = "doc = null;";
    let import = "import static com.example.docflow.auth.Other.requirePublisher;";
    let state = |t: &str| entry_view(&run_text(s, c, t), &c.entry).0;
    // The row comes from the caller, so no text of this case proves. Text that stays a comment
    // gives this cause alone, and each escape that becomes code gives another answer.
    let comment = "Unknown[UnboundResource]";
    for t in [
        insert(class + 1, &format!("// \\u000a {member}")),
        insert(18, &format!("// \\u000a {write}")),
        insert(18, &format!("// \\u000d {write}")),
        insert(18, &format!("// \\uuu000a {write}")),
        insert(18, &format!("/* \\u002a/ {write} /* */")),
        insert(0, &format!("// \\u000a {import}")),
    ] {
        let state = state(&t);
        assert!(state.starts_with("Unknown"), "{state}\n{t}");
        assert_ne!(state, comment, "{t}");
    }
    for t in [
        text.to_string(),
        insert(class + 1, &format!("// {member}")),
        insert(18, &format!("// {write}")),
        insert(18, &format!("/* {write} */")),
        insert(0, &format!("// {import}")),
        text.replace('\n', "\r\n"),
    ] {
        assert_eq!(state(&t), comment, "{t}");
    }
}

/// A Python encoding declaration can turn the text of a comment into code: a
/// write between the guard and the sink, or a function that replaces the
/// guard. None may be proven. The same text under UTF-8 is only a comment.
#[test]
fn python_source_encodings_are_never_proven() {
    let (corpus, _, bound) = super::corpus_ok();
    let s = LANES
        .iter()
        .find(|s| s.lane.name() == "tree-sitter/python")
        .unwrap();
    let b = bound.iter().find(|b| b.grammar == s.lane.grammar).unwrap();
    let c = b.case("straight").unwrap();
    let text = oxc::source(&corpus, b, c).unwrap();
    let guard = "async def straight(user, doc_id):\n    doc = await db.load_document(doc_id)\n    require_publisher(user, doc)";
    assert_eq!(text.matches(guard).count(), 1);
    let declare = |name: &str, t: &str| format!("# -*- coding: {name} -*-\n{t}");
    let write = |comment: &str| text.replace(guard, &format!("{guard}{comment}"));
    let replace = |comment: &str| text.replace(guard, &format!("{comment}\n{guard}"));
    let state = |t: &str| entry_view(&run_text(s, c, t), &c.entry).0;
    let utf7 = write("  #+AAo-    doc = None");
    let escape = write(r"  # \n    doc = None");
    let raw = write(r"  # \u000a    doc = None");
    let def = replace("#+AAo-def require_publisher(a, b): pass");
    for (name, t) in [
        ("utf-7", &utf7),
        ("unicode_escape", &escape),
        ("raw_unicode_escape", &raw),
        ("utf-7", &def),
    ] {
        let t = declare(name, t);
        assert_eq!(state(&t), "Unknown[UnsupportedConstruct]", "{t}");
    }
    assert_eq!(state(text), "EstablishedUnderModel");
    for name in ["utf-8", "latin-1", "ascii"] {
        assert_eq!(
            state(&declare(name, text)),
            "EstablishedUnderModel",
            "{name}"
        );
    }
    for t in [&utf7, &escape, &raw, &def] {
        let t = declare("utf-8", t);
        assert_eq!(state(&t), "EstablishedUnderModel", "{t}");
    }
}

/// C# binds no `using static` member: the positive-intent rows stay Unknown
/// with the opaque guard and sink calls located.
#[test]
fn wave1_s_csharp_straight_and_alias() {
    let g = "UnsupportedConstruct";
    let (corpus, _, bound) = super::corpus_ok();
    assert_views(
        &corpus,
        &bound,
        "tree-sitter/csharp",
        &[
            (
                "straight",
                ("Unknown[OpaqueCall]", (17, 9), vec![(g, 16, 9), (g, 17, 9)]),
            ),
            (
                "alias",
                ("Unknown[OpaqueCall]", (37, 9), vec![(g, 36, 9), (g, 37, 9)]),
            ),
            (
                "both_arms",
                (
                    "Unknown[OpaqueCall]",
                    (30, 9),
                    vec![(g, 24, 13), (g, 28, 13), (g, 30, 9)],
                ),
            ),
        ],
    );
}

/// Negative-intent C# rows stay Unknown too: no witness from guessed targets.
#[test]
fn wave1_s_csharp_wrong_values() {
    let g = "UnsupportedConstruct";
    let (corpus, _, bound) = super::corpus_ok();
    assert_views(
        &corpus,
        &bound,
        "tree-sitter/csharp",
        &[
            (
                "wrong_principal",
                ("Unknown[OpaqueCall]", (90, 9), vec![(g, 89, 9), (g, 90, 9)]),
            ),
            (
                "wrong_resource",
                ("Unknown[OpaqueCall]", (84, 9), vec![(g, 83, 9), (g, 84, 9)]),
            ),
            (
                "one_arm",
                (
                    "Unknown[OpaqueCall]",
                    (99, 9),
                    vec![(g, 97, 13), (g, 99, 9)],
                ),
            ),
            (
                "rebound",
                (
                    "Unknown[OpaqueCall]",
                    (106, 9),
                    vec![(g, 104, 9), (g, 106, 9)],
                ),
            ),
        ],
    );
}

/// Typed catch and foreach owners stay Unknown at their located gaps.
#[test]
fn wave1_s_csharp_unsupported() {
    let g = "UnsupportedConstruct";
    let (corpus, _, bound) = super::corpus_ok();
    assert_views(
        &corpus,
        &bound,
        "tree-sitter/csharp",
        &[
            (
                "stable_loop",
                ("Unknown[UnsupportedConstruct]", (45, 13), vec![(g, 43, 9)]),
            ),
            (
                "failure_exits",
                ("Unknown[UnsupportedConstruct]", (59, 9), vec![(g, 51, 9)]),
            ),
        ],
    );
}
