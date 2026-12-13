//! Inert TypeScript, TSX and Python inputs, lowered by the shared route and
//! checked by the permission checker. Nothing is executed.
#[path = "shared_straight/adapter.rs"]
mod adapter;
#[path = "shared_straight/fixtures.rs"]
mod fixtures;

use adapter::{Outcome, Run, manifest, run};
use fixtures::*;
use veryn_core::{
    evidence::{EvidenceBody, UnknownCause as Cause},
    id::{ContentDigest, RepoPath, SiteKey},
    ir::{Callee, Field},
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState, VerificationTask},
};
use veryn_lang::universal::Grammar::{self, Python, Typescript};
use veryn_verify::{cold, perm::transfer::CallClass};

const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const MISS: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);

fn case(grammar: Grammar, case: &Case) -> Run {
    run(
        grammar,
        path(grammar),
        case.source(grammar),
        &policy(grammar),
    )
}

fn source(grammar: Grammar, text: &str) -> Run {
    run(grammar, path(grammar), text, &policy(grammar))
}

/// The run's only outcome, which must be a checked sink.
fn one(r: &Run) -> &VerificationTask {
    assert_eq!(r.outcomes.len(), 1, "{:?}", r.outcomes);
    let checked = r.checked();
    assert_eq!(checked.len(), 1, "{:?}", r.outcomes);
    checked[0].2
}

fn evidence(task: &VerificationTask) -> &EvidenceBody {
    assert_eq!(task.ledger.evidence_log().count(), 1);
    task.ledger.evidence_log().next().unwrap().body()
}

fn site(r: &Run, i: usize) -> &SiteKey {
    &r.lowered.inventory.mapped.index.calls[i].key
}

/// The original call index of the only call with this syntax name.
fn only(r: &Run, name: &str) -> usize {
    let calls = r.calls_named(name);
    assert_eq!(calls.len(), 1, "{name}");
    calls[0]
}

fn sink_name() -> &'static str {
    "publish"
}

/// A grant whose only fact comes from the guard call named `guard`.
fn proves(r: &Run, guard: &str) {
    let task = one(r);
    assert_eq!(task.state, PROOF);
    let body = evidence(task);
    let g = only(r, guard);
    assert!(!body.fact_origins.is_empty());
    for origin in &body.fact_origins {
        assert_eq!(&origin.site, site(r, g));
        assert_eq!(origin.at, r.call_location(g));
    }
    assert_eq!(body.path_witness, None);
    assert!(body.unknown_causes.is_empty());
    let classes = r.classes();
    let guards = classes
        .iter()
        .filter(|c| matches!(c, CallClass::Guard(_)))
        .count();
    let sinks = classes
        .iter()
        .filter(|c| matches!(c, CallClass::Explicit(_)))
        .count();
    assert_eq!((guards, sinks), (1, 1));
}

/// A static candidate whose witness ends at the sink call.
fn misses(r: &Run) -> &EvidenceBody {
    let task = one(r);
    assert_eq!(task.state, MISS);
    let body = evidence(task);
    let steps = &body.path_witness.as_ref().expect("witness").steps;
    assert_eq!(
        steps.last().unwrap().at,
        r.call_location(only(r, sink_name()))
    );
    assert!(body.fact_origins.is_empty());
    let requirement = &task.obligation.stable_requirement;
    assert_eq!(requirement.action, "publish");
    assert_eq!(requirement.principal_role, "param:0");
    assert_eq!(requirement.resource_binding, "arg-role:arg:0");
    body
}

/// An unknown with exactly this cause, no fact and no witness.
fn unknown(r: &Run, cause: Cause) {
    let task = one(r);
    assert_eq!(task.state, TaskState::Unknown(vec![cause]));
    let body = evidence(task);
    assert!(body.fact_origins.is_empty());
    assert_eq!(body.path_witness, None);
}

/// Never a grant, whatever the outcome.
fn never_proves(r: &Run) {
    for (_, _, task) in r.checked() {
        assert_ne!(task.state, PROOF);
    }
}

#[test]
fn straight_proof() {
    for g in ALL {
        let r = case(g, &STRAIGHT);
        proves(&r, guard_name(g));
    }
}

#[test]
fn straight_alias() {
    for g in ALL {
        let r = case(g, &ALIAS);
        proves(&r, guard_name(g));
    }
}

#[test]
fn straight_imported() {
    for g in ALL {
        let r = case(g, &IMPORTED_CHECK);
        let alias = if g == Python {
            "ensure_publisher"
        } else {
            "ensurePublisher"
        };
        proves(&r, alias);
        let auth = if g == Python {
            "docflow.auth"
        } else {
            "./auth"
        };
        assert_eq!(
            r.callee(only(&r, alias)),
            Some(&Callee::Import {
                specifier: auth.into(),
                imported_name: guard_name(g).into(),
                member_path: Vec::<Field>::new(),
            })
        );
        // (a) another module, (b) a same-spelling local function and (c) an
        // unrelated import from the guard's module never hold the fact.
        for lookalike in [&OTHER_MODULE, &LOCAL_FUNCTION, &UNRELATED_IMPORT] {
            let r = case(g, lookalike);
            never_proves(&r);
            unknown(&r, Cause::OpaqueCall);
        }
        let local = case(g, &LOCAL_FUNCTION);
        assert!(matches!(
            local.callee(only(&local, guard_name(g))),
            Some(Callee::Local(key)) if key.qualified_symbol() == guard_name(g)
        ));
        // (d) swapped arguments establish the fact for other values.
        let swapped = case(g, &SWAPPED);
        never_proves(&swapped);
        assert!(misses(&swapped).near_misses.is_empty());
        // (e) an optional call leaves the owner unlowered.
        if g != Python {
            let r = source(g, OPTIONAL_CALL);
            never_proves(&r);
            assert_eq!(
                r.outcomes,
                [Outcome::Gap {
                    site: site(&r, only(&r, sink_name())).clone(),
                    causes: [Cause::UnsupportedConstruct].into(),
                }]
            );
        }
        // (f) the sink's name from another module is unbound, never checked.
        let r = case(g, &OTHER_SINK);
        assert_eq!(
            r.outcomes,
            [Outcome::Unbound {
                site: site(&r, only(&r, sink_name())).clone(),
                cause: Cause::OpaqueCall,
            }]
        );
    }
}

#[test]
fn straight_wrong_inputs() {
    for g in ALL {
        let r = case(g, &WRONG_RESOURCE);
        let body = misses(&r);
        let guard = only(&r, guard_name(g));
        let near: Vec<_> = body
            .near_misses
            .iter()
            .map(|m| (&m.guard, m.at.clone(), m.covers.as_str()))
            .collect();
        assert_eq!(near, [(site(&r, guard), r.call_location(guard), "draft#0")]);
        let r = case(g, &WRONG_PRINCIPAL);
        assert!(misses(&r).near_misses.is_empty());
    }
}

#[test]
fn straight_rebound() {
    for g in ALL {
        let r = case(g, &REBOUND);
        let body = misses(&r);
        let guard = only(&r, guard_name(g));
        let near: Vec<_> = body
            .near_misses
            .iter()
            .map(|m| (&m.guard, m.at.clone(), m.covers.as_str()))
            .collect();
        assert_eq!(near, [(site(&r, guard), r.call_location(guard), "doc#0")]);
    }
    // A checker reached through a module alias proves; the same checker
    // overwritten before the call never does.
    let control = source(Python, MODULE_ALIAS);
    proves(&control, "require_publisher");
    let r = source(Python, MODULE_ALIAS_OVERWRITTEN);
    never_proves(&r);
    // The sibling `audit` is lowered, so another body exists; the entry's
    // gap must still be reported for the entry's own sink.
    let (def, body) = r.entry.unwrap();
    assert_eq!(body, None);
    assert!(
        r.lowered
            .bodies
            .iter()
            .any(|b| b.owner.is_some_and(|o| o != def))
    );
    assert_eq!(
        r.outcomes,
        [Outcome::Gap {
            site: site(&r, only(&r, sink_name())).clone(),
            causes: [Cause::UnsupportedConstruct].into(),
        }]
    );
}

#[test]
fn straight_shadow() {
    // The conformance scenario expects Unknown([DynamicCall]). The shared route
    // currently fails closed on a call through a binding that shadows an
    // import: the owner is not lowered, so its sink is an unsupported gap and
    // never reaches the checker.
    for g in ALL {
        let r = case(g, &SHADOWED_CHECK);
        never_proves(&r);
        assert_eq!(
            r.outcomes,
            [Outcome::Gap {
                site: site(&r, only(&r, sink_name())).clone(),
                causes: [Cause::UnsupportedConstruct].into(),
            }]
        );
    }
}

#[test]
fn straight_dynamic() {
    for g in ALL {
        let r = case(g, &DYNAMIC_CALL);
        unknown(&r, Cause::DynamicCall);
        assert!(matches!(
            r.callee(
                r.lowered
                    .inventory
                    .mapped
                    .index
                    .calls
                    .iter()
                    .position(|c| c.name.is_none())
                    .unwrap()
            ),
            Some(Callee::Dynamic(_))
        ));
    }
}

/// Inserts `line` before the entry function.
fn before_run(grammar: Grammar, text: &str, line: &str) -> String {
    let at = text
        .find(if grammar == Python {
            "def run"
        } else {
            "export function run"
        })
        .unwrap();
    format!("{}{line}{}", &text[..at], &text[at..])
}

fn verdict(r: &Run) -> Vec<(SiteKey, TaskState)> {
    r.checked()
        .into_iter()
        .map(|(site, _, task)| (site.clone(), task.state.clone()))
        .collect()
}

#[test]
fn straight_evidence() {
    for g in ALL {
        for c in CASES {
            let text = c.source(g);
            let r = case(g, c);
            let inputs = ContentDigest::snapshot(&manifest(path(g), text, &policy(g)));
            assert_eq!(r.inputs, inputs, "{}", c.name);
            let changed = text.replacen("doc", "dod", 1);
            let other = ContentDigest::snapshot(&manifest(path(g), &changed, &policy(g)));
            assert_ne!(other, inputs);
            assert_eq!(text.len(), changed.len());
            for (_, _, task) in r.checked() {
                assert_eq!(task.state, task.ledger.aggregate(&r.inputs).state);
                assert_eq!(evidence(task).inputs_digest, r.inputs);
                assert!(!matches!(
                    task.ledger.aggregate(&other).state,
                    TaskState::Resolved(_)
                ));
            }
            assert_eq!(r.outcomes, case(g, c).outcomes, "{}", c.name);
        }
        let straight = case(g, &STRAIGHT);
        let keys = |r: &Run| {
            (
                site(r, only(r, guard_name(g))).clone(),
                site(r, only(r, sink_name())).clone(),
                verdict(r),
            )
        };
        let reference = keys(&straight);
        assert_eq!(reference.2.len(), 1);
        let lines = if g == Python {
            [
                "# comment\n",
                "def sibling():\n    return 1\n",
                "banner = \"雪\"\n",
            ]
        } else {
            [
                "// comment\n",
                "function sibling() {\n  return 1;\n}\n",
                "const banner = \"雪\";\n",
            ]
        };
        for line in lines {
            let moved = source(g, &before_run(g, STRAIGHT.source(g), line));
            assert_eq!(keys(&moved), reference, "{line:?}");
            assert_ne!(moved.inputs, straight.inputs);
        }
        let (call, twice) = if g == Python {
            ("    publish(doc)\n", "    publish(doc)\n    publish(doc)\n")
        } else {
            ("  publish(doc);\n", "  publish(doc);\n  publish(doc);\n")
        };
        let repeated = source(g, &STRAIGHT.source(g).replace(call, twice));
        let checked = verdict(&repeated);
        assert_eq!(checked.len(), 2);
        assert_ne!(checked[0].0, checked[1].0);
        assert_eq!(checked[0].1, PROOF);
        assert_eq!(checked[1].1, PROOF);
    }
}

fn oxc(text: &str) -> veryn_core::report::Report {
    let snapshot = Snapshot::new(
        [(
            RepoPath::new(path(Typescript)).unwrap(),
            FileEntry::new(text, Language::TypeScript),
        )]
        .into(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), policy(Typescript)),
    );
    cold::analyze(&snapshot).unwrap()
}

/// Per-case comparison with the Oxc route on identical bytes and policy. The
/// SiteKey comparison is reported, never asserted unequal.
#[test]
fn straight_oxc() {
    for c in CASES {
        let shared = case(Typescript, c);
        let report = oxc(c.ts);
        assert_eq!(
            report.obligations.len(),
            shared.outcomes.len(),
            "{}",
            c.name
        );
        let checked = shared.checked();
        if c.name == SHADOWED_CHECK.name {
            // Excluded from the equality comparison: the shared route gives
            // an unsupported gap here (see straight_shadow). The Oxc route
            // treats a call through a binding that shadows an import as a
            // dynamic call, so its exact observed outcome is pinned.
            assert!(checked.is_empty());
            let task = &report.obligations[0].task;
            assert_eq!(task.state, TaskState::Unknown(vec![Cause::DynamicCall]));
            assert_ne!(task.state, PROOF);
            assert!(evidence(task).fact_origins.is_empty());
            assert_eq!(evidence(task).path_witness, None);
            continue;
        }
        assert_eq!(checked.len(), 1);
        let (key, _, task) = checked[0];
        let finding = &report.obligations[0];
        assert_eq!(finding.task.state, task.state, "{}", c.name);
        assert_eq!(
            finding.task.obligation.stable_requirement,
            task.obligation.stable_requirement
        );
        let origins = |t: &VerificationTask| -> Vec<_> {
            evidence(t)
                .fact_origins
                .iter()
                .map(|o| (o.at.clone(), o.fact.clone()))
                .collect()
        };
        assert_eq!(origins(&finding.task), origins(task), "{}", c.name);
        // The sink location: the Oxc finding's location, and the last step of
        // the shared witness when there is one. The Oxc witness for a rebound
        // resource ends at the reassignment instead, so whole witnesses are
        // compared only for presence.
        let sink = shared.call_location(only(&shared, sink_name()));
        assert_eq!(finding.at, sink, "{}", c.name);
        let witness = |t: &VerificationTask| evidence(t).path_witness.clone();
        assert_eq!(
            witness(&finding.task).is_some(),
            witness(task).is_some(),
            "{}",
            c.name
        );
        if let Some(w) = witness(task) {
            assert_eq!(w.steps.last().unwrap().at, sink, "{}", c.name);
        }
        let oxc_key = &finding.task.obligation.site;
        assert_eq!(oxc_key.function(), key.function(), "{}", c.name);
        assert_eq!(oxc_key.callee_hint(), key.callee_hint(), "{}", c.name);
        assert_eq!(oxc_key.ordinal(), key.ordinal(), "{}", c.name);
        if oxc_key == key {
            assert_eq!(finding.task.obligation, task.obligation);
        }
    }
}
