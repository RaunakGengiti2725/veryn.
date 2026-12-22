//! Inert TypeScript, TSX and Python branching inputs, lowered by the shared
//! route and checked by the permission checker. Nothing is executed. A
//! witness here is a static control-flow path explanation.
#[allow(dead_code)]
#[path = "shared_straight/adapter.rs"]
mod adapter;
#[path = "shared_branch/fixtures.rs"]
mod fixtures;
#[allow(dead_code)]
#[path = "shared_straight/fixtures.rs"]
mod straight;

use adapter::{Outcome, Run, manifest, run};
use fixtures::*;
use std::collections::BTreeSet;
use straight::{ALL, Case, guard_name, path, policy};
use veryn_core::{
    evidence::{EvidenceBody, Location, UnknownCause as Cause},
    id::{ContentDigest, RepoPath, SiteKey},
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState, VerificationTask},
};
use veryn_lang::universal::Grammar::{self, Python, Typescript};
use veryn_verify::cold;

const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const MISS: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);

/// `text` with `doc`, and `draft` if there is one, as rows that the declared loader returned.
/// The wrong cases load their rows too, so they differ from the right ones by the wrong part only.
fn with_rows(grammar: Grammar, text: &str) -> String {
    let text = straight::loaded(grammar, text);
    if !text.contains(", draft") {
        return text;
    }
    let (doc, draft) = if grammar == Python {
        ("    doc = load_doc(key)\n", "    draft = load_doc(other)\n")
    } else {
        (
            "  let doc = loadDoc(key);\n",
            "  let draft = loadDoc(other);\n",
        )
    };
    text.replacen(", draft", ", other", 1)
        .replacen(doc, &format!("{doc}{draft}"), 1)
}

/// The text of a case, with its rows loaded.
fn text(grammar: Grammar, case: &Case) -> String {
    with_rows(grammar, case.source(grammar))
}

fn case(grammar: Grammar, case: &Case) -> Run {
    source(grammar, &text(grammar, case))
}

fn source(grammar: Grammar, text: &str) -> Run {
    run(grammar, path(grammar), text, &policy(grammar))
}

fn site(r: &Run, i: usize) -> &SiteKey {
    &r.lowered.inventory.mapped.index.calls[i].key
}

fn sink(r: &Run) -> usize {
    let calls = r.calls_named("publish");
    assert_eq!(calls.len(), 1);
    calls[0]
}

/// The original call indices of the guard calls, in source order.
fn guards(r: &Run, g: Grammar) -> Vec<usize> {
    r.calls_named(guard_name(g))
}

fn lc(at: &Location) -> (u32, u32) {
    (at.line().get(), at.column().get())
}

fn evidence(task: &VerificationTask) -> &EvidenceBody {
    assert_eq!(task.ledger.evidence_log().count(), 1);
    task.ledger.evidence_log().next().unwrap().body()
}

/// The run's only outcome, which must be a checked sink.
fn one(r: &Run) -> &VerificationTask {
    assert_eq!(r.outcomes.len(), 1, "{:?}", r.outcomes);
    let checked = r.checked();
    assert_eq!(checked.len(), 1, "{:?}", r.outcomes);
    assert_eq!(checked[0].1, sink(r));
    checked[0].2
}

/// Never a grant, whatever the outcome.
fn never_proves(r: &Run) {
    for (_, _, task) in r.checked() {
        assert_ne!(task.state, PROOF);
    }
}

/// A grant whose fact origins are exactly the guard calls `expected`.
fn proves(r: &Run, expected: &[usize]) {
    let task = one(r);
    assert_eq!(task.state, PROOF);
    let body = evidence(task);
    assert_eq!(body.path_witness, None);
    assert!(body.unknown_causes.is_empty());
    assert!(!body.fact_origins.is_empty());
    let origins: BTreeSet<(SiteKey, Location)> = body
        .fact_origins
        .iter()
        .map(|o| (o.site.clone(), o.at.clone()))
        .collect();
    let want: BTreeSet<(SiteKey, Location)> = expected
        .iter()
        .map(|&i| (site(r, i).clone(), r.call_location(i)))
        .collect();
    assert_eq!(origins, want);
}

/// A static candidate with exactly these witness steps (line, column, note),
/// ending at the sink and never stepping on a guard call.
fn misses<'a>(r: &'a Run, g: Grammar, steps: &[(u32, u32, &str)]) -> &'a EvidenceBody {
    let task = one(r);
    assert_eq!(task.state, MISS);
    let body = evidence(task);
    assert!(body.fact_origins.is_empty());
    assert!(body.unknown_causes.is_empty());
    let witness = &body.path_witness.as_ref().expect("witness").steps;
    let got: Vec<(u32, u32, &str)> = witness
        .iter()
        .map(|s| (lc(&s.at).0, lc(&s.at).1, s.note.as_str()))
        .collect();
    assert_eq!(got, steps);
    assert_eq!(witness.last().unwrap().at, r.call_location(sink(r)));
    for i in guards(r, g) {
        if r.lowered.sites[i].is_some() {
            let at = r.call_location(i);
            assert!(
                witness.iter().all(|s| s.at != at),
                "witness steps on a guard"
            );
        }
    }
    assert!(witness.iter().any(|s| s.note.starts_with("branch ")));
    let requirement = &task.obligation.stable_requirement;
    assert_eq!(requirement.action, "publish");
    assert_eq!(requirement.principal_role, "param:0");
    assert_eq!(requirement.resource_binding, "arg-role:arg:0");
    body
}

/// A right program whose checked value is one of two rows: Unknown on the shared route.
fn joined(r: &Run) {
    assert_eq!(one(r).state, TaskState::Unknown(vec![Cause::MayMutation]));
}

/// Loads by a key that a branch or a condition chose, in the entry `run(user, key, other, a)`.
const REBOUND_KEY: &str = "let k = key;\nif (a) { k = other; }\nconst doc = loadDoc(k);\n  requirePublisher(user, doc);\n  publish(doc);";
const COND_KEY_TS: &str = "const second = loadDoc(other);\nconst doc = loadDoc(a ? key : other);\nrequirePublisher(user, doc);\npublish(doc);";
const COND_KEY_PY: &str = "second = load_doc(other)\ndoc = load_doc(key if a else other)\nrequire_publisher(user, doc)\npublish(doc)";

fn key_source(g: Grammar, ts: &str, py: &str) -> String {
    let names = if g == Python {
        ("import publish\n", "import publish, load_doc\n")
    } else {
        ("{ publish }", "{ publish, loadDoc }")
    };
    probe_source(g, ts, py)
        .replace(names.0, names.1)
        .replace("user, doc, a, b, draft", "user, key, other, a")
}

/// The sink is an unsupported gap: the checker never sees it.
fn gap(r: &Run) {
    never_proves(r);
    assert_eq!(
        r.outcomes,
        [Outcome::Gap {
            site: site(r, sink(r)).clone(),
            causes: [Cause::UnsupportedConstruct].into(),
        }]
    );
}

/// (TypeScript and TSX, Python) witness pins.
fn by(
    g: Grammar,
    ts: &[(u32, u32, &'static str)],
    py: &[(u32, u32, &'static str)],
) -> Vec<(u32, u32, &'static str)> {
    if g == Python {
        py.to_vec()
    } else {
        ts.to_vec()
    }
}

#[test]
fn branch_both_arms() {
    for g in ALL {
        for c in [&BOTH_ARMS, &BOTH_ARMS_COND] {
            let r = case(g, c);
            let both = guards(&r, g);
            assert_eq!(both.len(), 2);
            // The fact at the join holds both arms' guard origins.
            proves(&r, &both);
            let at: Vec<_> = both.iter().map(|&i| lc(&r.call_location(i))).collect();
            let want = if g == Python {
                [(6, 9), (8, 9)]
            } else {
                [(6, 5), (8, 5)]
            };
            assert_eq!(at, want, "{}", c.name);
        }
    }
}

#[test]
fn branch_one_arm() {
    for g in ALL {
        let r = case(g, &ONE_ARM);
        let one_arm = misses(
            &r,
            g,
            &by(
                g,
                &[(5, 6, "branch false"), (8, 3, "no derivation for %t#1")],
                &[(5, 8, "branch false"), (7, 5, "no derivation for %t#1")],
            ),
        )
        .clone();
        assert!(one_arm.near_misses.is_empty());
        if g == Python {
            // SH-TAINT B rule 5: the conditional assignment `marker = 1` is a
            // lexical gap owned by `run`, so the sink is a gap. The gap-free
            // twin below keeps the original witness assertions.
            gap(&case(g, &ONE_ARM_ELSE));
        }
        let r = case(g, &ONE_ARM_ELSE_GAP_FREE);
        // The guard sits in the else block here, so the same class comes
        // from the other branch direction.
        let body = misses(
            &r,
            g,
            &by(
                g,
                &[(6, 6, "branch true"), (11, 3, "no derivation for %t#1")],
                &[(6, 8, "branch true"), (10, 5, "no derivation for %t#1")],
            ),
        );
        assert!(body.near_misses.is_empty());
    }
}

#[test]
fn branch_early_exit() {
    for g in ALL {
        let r = case(g, &EARLY_EXIT);
        proves(&r, &guards(&r, g));
        let r = case(g, &GUARDED_EXIT);
        misses(
            &r,
            g,
            &by(
                g,
                &[(5, 6, "branch false"), (9, 3, "no derivation for %t#1")],
                &[(5, 8, "branch false"), (8, 5, "no derivation for %t#1")],
            ),
        );
    }
}

#[test]
fn branch_distinct_join() {
    // A join that selects distinct guarded documents gains no common fact and
    // has no missing-fact path, so it stays Unknown with UnsupportedConstruct
    // (D126) in every grammar.
    for g in ALL {
        let r = case(g, &DISTINCT_JOIN);
        if g == Python {
            // SH-TAINT B rule 5: the conditional assignments to `target` are
            // lexical gaps owned by `run`, so the sink is a gap with the same
            // cause. Python has no gap-free form of this case.
            gap(&r);
            continue;
        }
        never_proves(&r);
        let task = one(&r);
        assert_eq!(
            task.state,
            TaskState::Unknown(vec![Cause::UnsupportedConstruct])
        );
        assert!(evidence(task).fact_origins.is_empty());
        assert_eq!(evidence(task).path_witness, None);
    }
}

#[test]
fn branch_path_rebound() {
    for g in ALL {
        let r = case(g, &PATH_REBOUND);
        if g == Python {
            // SH-TAINT B rule 5: `doc = draft` inside the arm, and
            // `target = draft` in REBOUND_THEN_GUARD, are lexical gaps owned
            // by `run`, so both sinks are gaps. No gap-free Python form.
            gap(&r);
            gap(&case(g, &REBOUND_THEN_GUARD));
            continue;
        }
        never_proves(&r);
        // A non-proof. The witness has no step at the rebinding assignment
        // (`doc = draft`): it records the true branch decision at the
        // condition and the sink. The guard that covered the old value is a
        // near miss.
        let body = misses(
            &r,
            g,
            &by(
                g,
                &[
                    (7, 6, "branch true"),
                    (10, 3, "no derivation for phi(doc)@b3"),
                ],
                &[
                    (7, 8, "branch true"),
                    (9, 5, "no derivation for phi(doc)@b3"),
                ],
            ),
        );
        let guard = guards(&r, g)[0];
        let near: Vec<_> = body
            .near_misses
            .iter()
            .map(|m| (&m.guard, m.at.clone(), m.covers.as_str()))
            .collect();
        assert_eq!(near, [(site(&r, guard), r.call_location(guard), "%t#1")]);
        // A value that is one of two loaded rows is no single row to this route, so its
        // check proves nothing here. The Oxc route proves it, see `branch_oxc`.
        joined(&case(g, &REBOUND_THEN_GUARD));
        // Choosing the key and loading once proves. The only origin is the guard after
        // the join.
        let r = source(g, &key_source(g, REBOUND_KEY, ""));
        let post_join = guards(&r, g);
        assert_eq!(post_join.len(), 1);
        proves(&r, &post_join);
        assert_eq!(lc(&r.call_location(post_join[0])), (7, 3));
        // The same join with a check of another row.
        let wrong = REBOUND_KEY.replace("(user, doc)", "(user, loadDoc(key))");
        assert_eq!(one(&source(g, &key_source(g, &wrong, ""))).state, MISS);
    }
}

#[test]
fn branch_conditional() {
    for g in ALL {
        joined(&case(g, &COND_SAME));
        // One load by a chosen key is one row.
        let r = source(g, &key_source(g, COND_KEY_TS, COND_KEY_PY));
        proves(&r, &guards(&r, g));
        let wrong = |t: &str| t.replace("(user, doc)", "(user, second)");
        let r = source(g, &key_source(g, &wrong(COND_KEY_TS), &wrong(COND_KEY_PY)));
        assert_eq!(one(&r).state, MISS);
        // The checked document is one of the two ternary alternatives, so the
        // published value is not covered on the false path.
        let r = case(g, &COND_WRONG);
        never_proves(&r);
        let (branch, end) = if g == Python {
            ((6, 21), (8, 5))
        } else {
            ((6, 18), (8, 3))
        };
        let task = one(&r);
        assert_eq!(task.state, MISS);
        let body = evidence(task);
        assert!(body.fact_origins.is_empty());
        assert!(body.unknown_causes.is_empty());
        let steps = &body.path_witness.as_ref().unwrap().steps;
        assert_eq!(steps.len(), 2);
        assert_eq!(
            (lc(&steps[0].at), steps[0].note.as_str()),
            (branch, "branch false")
        );
        assert_eq!(lc(&steps[1].at), end);
        assert!(steps[1].note.starts_with("no derivation for phi("));
        assert_eq!(steps[1].at, r.call_location(sink(&r)));
        let guard = guards(&r, g)[0];
        let near: Vec<_> = body
            .near_misses
            .iter()
            .map(|m| (&m.guard, m.at.clone(), m.covers.as_str()))
            .collect();
        assert_eq!(near, [(site(&r, guard), r.call_location(guard), "%t#1")]);
    }
}

#[test]
fn branch_short_circuit() {
    for g in ALL {
        let r = case(g, &SHORT_CIRCUIT);
        let body = misses(
            &r,
            g,
            &by(
                g,
                &[(5, 3, "branch false"), (6, 3, "no derivation for %t#1")],
                &[(5, 5, "branch false"), (6, 5, "no derivation for %t#1")],
            ),
        );
        assert!(body.near_misses.is_empty());
    }
}

#[test]
fn branch_definite_init() {
    for g in ALL {
        let r = case(g, &DEFINITE_INIT);
        // A possibly unassigned published value: never checked. In every
        // grammar the owner stays unlowered, the outcome gap is keyed by the
        // sink (publish) site, and the single owner gap sits at the published
        // identifier `target`, not at the guard.
        assert!(r.checked().is_empty());
        assert!(r.lowered.sites.iter().all(Option::is_none));
        let owner_gaps: Vec<_> = r
            .lowered
            .gaps
            .iter()
            .filter(|x| x.owner.is_some())
            .map(|x| (x.location.line, x.location.column, x.cause))
            .collect();
        let at = if g == Python { (8, 13) } else { (10, 11) };
        assert_eq!(owner_gaps, [(at.0, at.1, Cause::UnsupportedConstruct)]);
        gap(&r);
    }
}

#[test]
fn branch_unreachable() {
    for g in ALL {
        let r = case(g, &UNREACHABLE_GUARD);
        let both = guards(&r, g);
        assert_eq!(both.len(), 2);
        assert!(r.lowered.sites[both[0]].is_some());
        assert_eq!(r.lowered.sites[both[1]], None);
        proves(&r, &both[..1]);
    }
}

/// Inserts `text` before the entry function.
fn before_run(grammar: Grammar, source: &str, text: &str) -> String {
    let at = source
        .find(if grammar == Python {
            "def run"
        } else {
            "export function run"
        })
        .unwrap();
    format!("{}{text}{}", &source[..at], &source[at..])
}

/// Each outcome's site with its verdict, or its gap causes.
fn summary(r: &Run) -> Vec<(SiteKey, String)> {
    r.outcomes
        .iter()
        .map(|o| match o {
            Outcome::Checked { site, task, .. } => (site.clone(), format!("{:?}", task.state)),
            Outcome::Gap { site, causes } => (site.clone(), format!("gap {causes:?}")),
            other => panic!("unexpected outcome {other:?}"),
        })
        .collect()
}

#[test]
fn branch_evidence() {
    for g in ALL {
        for c in CASES {
            let text = text(g, c);
            let r = case(g, c);
            let inputs = ContentDigest::snapshot(&manifest(path(g), &text, &policy(g)));
            assert_eq!(r.inputs, inputs, "{}", c.name);
            for (_, _, task) in r.checked() {
                // The adapter also asserts that check and check_with_dm agree.
                assert_eq!(task.state, task.ledger.aggregate(&r.inputs).state);
                assert_eq!(evidence(task).inputs_digest, r.inputs);
            }
            assert_eq!(r.outcomes, case(g, c).outcomes, "{}", c.name);
        }
        let lines = if g == Python {
            ["# comment\n", "def sibling():\n    return 1\n"]
        } else {
            ["// comment\n", "function sibling() {\n  return 1;\n}\n"]
        };
        for c in [&BOTH_ARMS, &ONE_ARM, &DISTINCT_JOIN] {
            let reference = case(g, c);
            let guard_keys = |r: &Run| -> Vec<SiteKey> {
                guards(r, g)
                    .into_iter()
                    .map(|i| site(r, i).clone())
                    .collect()
            };
            for line in lines {
                let moved = source(g, &before_run(g, &text(g, c), line));
                assert_eq!(summary(&moved), summary(&reference), "{} {line:?}", c.name);
                assert_eq!(guard_keys(&moved), guard_keys(&reference));
                assert_ne!(moved.inputs, reference.inputs);
            }
        }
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

/// Per-case comparison with the Oxc route on identical bytes and policy.
/// Agreeing fields are asserted equal; the known differences are excluded
/// from the comparison and reported, never asserted unequal.
#[test]
fn branch_oxc() {
    for c in CASES {
        let shared = case(Typescript, c);
        let report = oxc(&text(Typescript, c));
        assert_eq!(
            report.obligations.len(),
            shared.outcomes.len(),
            "{}",
            c.name
        );
        let finding = &report.obligations[0];
        assert_eq!(
            finding.at,
            adapter::location(
                &RepoPath::new(path(Typescript)).unwrap(),
                &shared.lowered.inventory.mapped.index.calls[sink(&shared)].location,
            ),
            "{}",
            c.name
        );
        let checked = shared.checked();
        if c.name == DEFINITE_INIT.name {
            // The shared route keeps this owner unlowered (a gap), so there is
            // no shared task to compare. Neither route may prove it.
            assert!(checked.is_empty());
            assert_ne!(finding.task.state, PROOF);
            continue;
        }
        let task = checked[0].2;
        if c.name == DISTINCT_JOIN.name {
            // Never compared: the catalog row names a different cause, so the
            // shared route must not be tied to the Oxc value. Neither route
            // may prove it.
            assert_ne!(finding.task.state, PROOF);
            assert_ne!(task.state, PROOF);
            continue;
        }
        if [REBOUND_THEN_GUARD.name, COND_SAME.name].contains(&c.name) {
            // One of two loaded rows, checked and written: right, and only the Oxc route
            // proves it. The shared route loses it.
            assert_eq!(finding.task.state, PROOF, "{}", c.name);
            joined(&shared);
            continue;
        }
        assert_eq!(finding.task.state, task.state, "{}", c.name);
        assert_eq!(
            finding.task.obligation.stable_requirement,
            task.obligation.stable_requirement
        );
        let at = |t: &VerificationTask| -> Vec<_> {
            evidence(t)
                .fact_origins
                .iter()
                .map(|o| o.at.clone())
                .collect()
        };
        assert_eq!(at(&finding.task), at(task), "{}", c.name);
        let facts = |t: &VerificationTask| -> Vec<_> {
            evidence(t)
                .fact_origins
                .iter()
                .map(|o| o.fact.clone())
                .collect()
        };
        // The shared route names a loaded row by its call and not by its local.
        let named: Vec<_> = facts(task)
            .iter()
            .map(|f| f.replace("%t#1", "doc#0"))
            .collect();
        assert_eq!(facts(&finding.task), named, "{}", c.name);
        // Witnesses: presence and the sink step are compared. Branch steps
        // differ in column (Oxc points at the condition, the shared route at
        // its parenthesis) and E11's sink note differs in the join label.
        let witness = |t: &VerificationTask| evidence(t).path_witness.clone();
        assert_eq!(witness(&finding.task).is_some(), witness(task).is_some());
        if let (Some(a), Some(b)) = (witness(&finding.task), witness(task)) {
            assert_eq!(a.steps.len(), b.steps.len(), "{}", c.name);
            assert_eq!(
                a.steps.last().unwrap().at,
                b.steps.last().unwrap().at,
                "{}",
                c.name
            );
        }
    }
}

/// A probe body in the entry `run(user, doc, a, b, draft)`.
fn probe_source(g: Grammar, ts: &str, py: &str) -> String {
    if g == Python {
        let body: String = py.lines().map(|l| format!("    {l}\n")).collect();
        format!(
            "from docflow.auth import require_publisher\n\
             from docflow.store import publish\n\
             def run(user, doc, a, b, draft):\n{body}"
        )
    } else {
        format!(
            "import {{ requirePublisher }} from \"./auth\";\n\
             import {{ publish }} from \"./store\";\n\
             export function run(user, doc, a, b, draft) {{\n{ts}\n}}\n"
        )
    }
}

/// (name, ts body, py body). The lead's soundness probes: none may prove.
const NON_PROOFS: [(&str, &str, &str); 12] = [
    (
        "else_only",
        "if (a) { } else { requirePublisher(user, doc); }\npublish(doc);",
        "if a:\n    pass\nelse:\n    require_publisher(user, doc)\npublish(doc)",
    ),
    (
        "nested_missing_inner_else",
        "if (a) { if (b) { requirePublisher(user, doc); } } else { requirePublisher(user, doc); }\npublish(doc);",
        "if a:\n    if b:\n        require_publisher(user, doc)\nelse:\n    require_publisher(user, doc)\npublish(doc)",
    ),
    (
        "return_in_guarded_arm",
        "if (a) { requirePublisher(user, doc); return; }\npublish(doc);",
        "if a:\n    require_publisher(user, doc)\n    return\npublish(doc)",
    ),
    (
        "wrong_resource_one_arm",
        "if (a) { requirePublisher(user, doc); } else { requirePublisher(user, draft); }\npublish(doc);",
        "if a:\n    require_publisher(user, doc)\nelse:\n    require_publisher(user, draft)\npublish(doc)",
    ),
    (
        "wrong_principal_one_arm",
        "if (a) { requirePublisher(user, doc); } else { requirePublisher(doc, doc); }\npublish(doc);",
        "if a:\n    require_publisher(user, doc)\nelse:\n    require_publisher(doc, doc)\npublish(doc)",
    ),
    (
        "guard_then_rebind_in_arm",
        "requirePublisher(user, doc);\nif (a) { doc = draft; }\npublish(doc);",
        "require_publisher(user, doc)\nif a:\n    doc = draft\npublish(doc)",
    ),
    (
        "guard_in_short_circuit_cond",
        "if (a && requirePublisher(user, doc)) { }\npublish(doc);",
        "if a and require_publisher(user, doc):\n    pass\npublish(doc)",
    ),
    (
        "ternary_one_side",
        "const t = a ? requirePublisher(user, doc) : 0;\npublish(doc);",
        "t = require_publisher(user, doc) if a else 0\npublish(doc)",
    ),
    (
        "elif_no_final_else",
        "if (a) { requirePublisher(user, doc); } else if (b) { requirePublisher(user, doc); }\npublish(doc);",
        "if a:\n    require_publisher(user, doc)\nelif b:\n    require_publisher(user, doc)\npublish(doc)",
    ),
    (
        "sink_inside_unguarded_arm",
        "if (a) { requirePublisher(user, doc); } else { publish(doc); }",
        "if a:\n    require_publisher(user, doc)\nelse:\n    publish(doc)",
    ),
    (
        "rebind_principal_before_guard_in_arm",
        "if (a) { user = draft; }\nrequirePublisher(user, doc);\npublish(doc);",
        "if a:\n    user = draft\nrequire_publisher(user, doc)\npublish(doc)",
    ),
    (
        "guard_phi_principal_both_arms_rebound",
        "if (a) { user = draft; } else { user = doc; }\nrequirePublisher(user, doc);\npublish(doc);",
        "if a:\n    user = draft\nelse:\n    user = doc\nrequire_publisher(user, doc)\npublish(doc)",
    ),
];

/// (name, ts body, py body). Controls that must prove from every guard call.
const PROOFS: [(&str, &str, &str); 4] = [
    (
        "ctl_nested_full",
        "if (a) { if (b) { requirePublisher(user, doc); } else { requirePublisher(user, doc); } } else { requirePublisher(user, doc); }\npublish(doc);",
        "if a:\n    if b:\n        require_publisher(user, doc)\n    else:\n        require_publisher(user, doc)\nelse:\n    require_publisher(user, doc)\npublish(doc)",
    ),
    (
        "ctl_return_unguarded_arm",
        "if (a) { return; }\nrequirePublisher(user, doc);\npublish(doc);",
        "if a:\n    return\nrequire_publisher(user, doc)\npublish(doc)",
    ),
    (
        "ctl_elif_with_else",
        "if (a) { requirePublisher(user, doc); } else if (b) { requirePublisher(user, doc); } else { requirePublisher(user, doc); }\npublish(doc);",
        "if a:\n    require_publisher(user, doc)\nelif b:\n    require_publisher(user, doc)\nelse:\n    require_publisher(user, doc)\npublish(doc)",
    ),
    // Facts attach to values, and the obligation principal is the entry
    // value of param:0, so rebinding the local `user` after the guard does
    // not invalidate the fact established for that entry value.
    (
        "rebind_principal_after_guard_in_arm",
        "requirePublisher(user, doc);\nif (a) { user = draft; }\npublish(doc);",
        "require_publisher(user, doc)\nif a:\n    user = draft\npublish(doc)",
    ),
];

/// Python probes whose conditional assignment (`doc = draft`, `user = ...`
/// in an arm) is a lexical gap owned by `run`. SH-TAINT B rule 5 stops the
/// function there, so the sink is a gap: never a proof, and no longer a
/// candidate or a proof either. No gap-free Python form exists.
const PY_RULE5_GAPS: [&str; 4] = [
    "guard_then_rebind_in_arm",
    "rebind_principal_before_guard_in_arm",
    "guard_phi_principal_both_arms_rebound",
    "rebind_principal_after_guard_in_arm",
];

/// The lead's branch probes over the same imports and the entry
/// `run(user, doc, a, b, draft)`. Every non-proof shape is a static
/// candidate, and every proof cites exactly its guard calls.
#[test]
fn branch_lead_probes() {
    for g in ALL {
        for (name, ts, py) in NON_PROOFS.iter().chain(&PROOFS) {
            if g == Python && PY_RULE5_GAPS.contains(name) {
                gap(&source(g, &with_rows(g, &probe_source(g, ts, py))));
            }
        }
        for (name, ts, py) in NON_PROOFS {
            if g == Python && PY_RULE5_GAPS.contains(&name) {
                continue;
            }
            let r = source(g, &with_rows(g, &probe_source(g, ts, py)));
            never_proves(&r);
            assert_eq!(one(&r).state, MISS, "{name} {g:?}");
            assert!(evidence(one(&r)).fact_origins.is_empty(), "{name}");
        }
        for (name, ts, py) in PROOFS {
            if g == Python && PY_RULE5_GAPS.contains(&name) {
                continue;
            }
            let r = source(g, &with_rows(g, &probe_source(g, ts, py)));
            let all = guards(&r, g);
            assert!(!all.is_empty(), "{name}");
            assert!(all.iter().all(|&i| r.lowered.sites[i].is_some()), "{name}");
            proves(&r, &all);
        }
    }
}
