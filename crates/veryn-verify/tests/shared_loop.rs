//! Inert TypeScript, TSX and Python loop inputs, lowered by the shared route
//! and checked by the permission checker. Nothing is executed. A witness here
//! is a static control-flow path explanation. A guard that may run zero times,
//! or that checks a value the loop later replaces, must never establish the
//! requirement under the model, and an element read from an iterable is an
//! unsupported construct whose value keeps the verdict Unknown.
#[allow(dead_code)]
#[path = "shared_straight/adapter.rs"]
mod adapter;
#[path = "shared_loop/fixtures.rs"]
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
    ir::Callee,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState, VerificationTask},
};
use veryn_lang::universal::Grammar::{self, Python, Typescript};
use veryn_verify::{
    budget::Limits,
    cold,
    perm::compile::{self, Resource, Sink},
    policy::ArgRole,
};

const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const MISS: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);

fn case(g: Grammar, c: &Case) -> Run {
    run(g, path(g), c.source(g), &policy(g))
}

fn source(g: Grammar, text: &str) -> Run {
    run(g, path(g), text, &policy(g))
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
fn one<'a>(r: &'a Run, name: &str) -> &'a VerificationTask {
    assert_eq!(r.outcomes.len(), 1, "{name}: {:?}", r.outcomes);
    let checked = r.checked();
    assert_eq!(checked.len(), 1, "{name}: {:?}", r.outcomes);
    assert_eq!(checked[0].1, sink(r), "{name}");
    checked[0].2
}

/// Never a grant, whatever the outcome.
fn never_proves(r: &Run, name: &str) {
    for (_, _, task) in r.checked() {
        assert_ne!(task.state, PROOF, "{name}: EstablishedUnderModel");
    }
}

/// A grant whose fact origins are exactly the guard call `guard`.
fn proves(r: &Run, name: &str, guard: usize) {
    let task = one(r, name);
    assert_eq!(task.state, PROOF, "{name}");
    let body = evidence(task);
    assert_eq!(body.path_witness, None, "{name}");
    assert!(body.unknown_causes.is_empty(), "{name}");
    let origins: BTreeSet<(SiteKey, Location)> = body
        .fact_origins
        .iter()
        .map(|o| (o.site.clone(), o.at.clone()))
        .collect();
    let want = BTreeSet::from([(site(r, guard).clone(), r.call_location(guard))]);
    assert_eq!(origins, want, "{name}");
}

/// A right program without a proof: Unknown with exactly `cause`, and no origin.
fn lost(r: &Run, name: &str, cause: Cause) {
    let task = one(r, name);
    assert_eq!(task.state, TaskState::Unknown(vec![cause]), "{name}");
    let body = evidence(task);
    assert_eq!(body.unknown_causes, BTreeSet::from([cause]), "{name}");
    assert!(body.fact_origins.is_empty(), "{name}");
    assert_eq!(body.path_witness, None, "{name}");
}

/// The source of a case with `doc` loaded in front of the body.
fn loaded_case(g: Grammar, c: &Case) -> Run {
    source(g, &straight::loaded(g, c.source(g)))
}

/// A loop body with loaded rows, in `run(user, key, channels, n)`. An empty Python body
/// means that the form cannot be written there without a gap: an assignment in a Python
/// loop body is one.
struct Form {
    name: &'static str,
    ts: &'static str,
    py: &'static str,
}

impl Form {
    fn text(&self, g: Grammar) -> Option<String> {
        if g != Python {
            return Some(format!(
                "import {{ requirePublisher }} from \"./auth\";\nimport {{ publish, loadDoc }} from \"./store\";\nexport function run(user, key, channels, n) {{\n  {}\n}}\n",
                self.ts
            ));
        }
        (!self.py.is_empty()).then(|| {
            format!(
                "from docflow.auth import require_publisher\nfrom docflow.store import publish, load_doc\ndef run(user, key, channels, n):\n    {}\n",
                self.py.replace('\n', "\n    ")
            )
        })
    }
}

/// Loops that prove. Nothing stands between the check and the sink, and no sink of an
/// earlier trip stands before the check of the same row.
const PROVED: [Form; 7] = [
    Form {
        name: "loop_before_the_check",
        ts: "const doc = loadDoc(key); for (const c of channels) { } requirePublisher(user, doc); publish(doc);",
        py: "doc = load_doc(key)\nfor c in channels:\n    pass\nrequire_publisher(user, doc)\npublish(doc)",
    },
    Form {
        name: "one_trip",
        ts: "const doc = loadDoc(key); for (const c of channels) { requirePublisher(user, doc); publish(doc); break; }",
        py: "doc = load_doc(key)\nfor c in channels:\n    require_publisher(user, doc)\n    publish(doc)\n    break",
    },
    Form {
        name: "one_trip_after_continue",
        ts: "const doc = loadDoc(key); for (const c of channels) { if (c) { continue; } requirePublisher(user, doc); publish(doc); return; }",
        py: "doc = load_doc(key)\nfor c in channels:\n    if c:\n        continue\n    require_publisher(user, doc)\n    publish(doc)\n    return",
    },
    Form {
        name: "load_each_trip",
        ts: "for (const c of channels) { const doc = loadDoc(c); requirePublisher(user, doc); publish(doc); }",
        py: "",
    },
    Form {
        name: "continue_or_load_each_trip",
        ts: "for (const c of channels) { if (c) { continue; } const doc = loadDoc(key); requirePublisher(user, doc); publish(doc); }",
        py: "",
    },
    Form {
        name: "while_load_each_trip",
        ts: "while (n) { const doc = loadDoc(key); requirePublisher(user, doc); publish(doc); n = user; }",
        py: "",
    },
    Form {
        name: "update_clause_load_each_trip",
        ts: "for (n = n; n; n = user) { const doc = loadDoc(key); requirePublisher(user, doc); publish(doc); }",
        py: "",
    },
];

/// A static candidate with exactly these witness steps (line, column, note),
/// ending at the sink and never stepping on a guard call.
fn misses<'a>(r: &'a Run, g: Grammar, name: &str, steps: &[(u32, u32, &str)]) -> &'a EvidenceBody {
    let task = one(r, name);
    assert_eq!(task.state, MISS, "{name}");
    let body = evidence(task);
    assert!(body.fact_origins.is_empty(), "{name}");
    assert!(body.unknown_causes.is_empty(), "{name}");
    let witness = &body.path_witness.as_ref().expect("witness").steps;
    let got: Vec<(u32, u32, &str)> = witness
        .iter()
        .map(|s| (lc(&s.at).0, lc(&s.at).1, s.note.as_str()))
        .collect();
    assert_eq!(got, steps, "{g:?} {name}");
    assert_eq!(
        witness.last().unwrap().at,
        r.call_location(sink(r)),
        "{name}"
    );
    for i in guards(r, g) {
        let at = r.call_location(i);
        assert!(
            witness.iter().all(|s| s.at != at),
            "{g:?} {name}: witness steps on a guard"
        );
    }
    let requirement = &task.obligation.stable_requirement;
    assert_eq!(requirement.action, "publish");
    assert_eq!(requirement.principal_role, "param:0");
    assert_eq!(requirement.resource_binding, "arg-role:arg:0");
    body
}

/// Witness steps at `(line, column)` whose note is `note`.
fn count_at(body: &EvidenceBody, at: (u32, u32), note: &str) -> usize {
    body.path_witness
        .as_ref()
        .unwrap()
        .steps
        .iter()
        .filter(|s| lc(&s.at) == at && s.note == note)
        .count()
}

/// (TypeScript and TSX, Python) pins.
fn by<T>(g: Grammar, ts: T, py: T) -> T {
    if g == Python { py } else { ts }
}

/// The DM taints for the sink, as (cause, line, column). The adapter keeps
/// only the task, so this re-runs `check_with_dm` through the public API with
/// the sink built exactly as the adapter builds it.
fn taints(r: &Run) -> BTreeSet<(Cause, u32, u32)> {
    let call = sink(r);
    let (b, at) = r.lowered.sites[call].expect("kept sink");
    let rule = &r.policy.explicit_sinks()[0];
    let ArgRole::Arg { index, field } = &rule.resource else {
        panic!("fixtures use argument roles only");
    };
    let sink = Sink {
        at,
        site: site(r, call).clone(),
        action: rule.action.clone(),
        principal: r.policy.entrypoints()[0].principal.clone(),
        resource: Resource::Argument {
            index: *index,
            field: field.clone(),
        },
        opaque_sql: false,
    };
    let evaluation = compile::check_with_dm(
        &r.lowered.bodies[b].ir,
        &r.policy,
        &sink,
        &r.locations,
        r.inputs,
        Limits::default(),
    )
    .unwrap();
    evaluation
        .dm
        .expect("DM ran")
        .taints
        .iter()
        .map(|t| (t.cause, lc(&t.at).0, lc(&t.at).1))
        .collect()
}

/// The body lines of the first function whose header starts with `header`,
/// and its parameter names with any type annotations removed.
fn function_shape(text: &str, header: &str, python: bool) -> (Vec<String>, Vec<String>) {
    let mut lines = text.lines().skip_while(|l| !l.starts_with(header));
    let head = lines.next().expect("function header");
    let open = head.find('(').unwrap();
    let close = head.find(')').unwrap();
    let params = head[open + 1..close]
        .split(',')
        .map(|p| p.split(':').next().unwrap().trim().to_owned())
        .collect();
    let body = lines
        .take_while(|l| {
            if python {
                !l.trim().is_empty()
            } else {
                *l != "}"
            }
        })
        .map(str::to_owned)
        .collect();
    (params, body)
}

/// The sink is an unsupported gap because the entry owner was not lowered,
/// and the owner's only lowering gap is `(operation, line, column)`.
fn owner_gap(r: &Run, g: Grammar, name: &str, gap: (usize, usize, usize)) {
    never_proves(r, name);
    assert_eq!(
        r.outcomes,
        [Outcome::Gap {
            site: site(r, sink(r)).clone(),
            causes: [Cause::UnsupportedConstruct].into(),
        }],
        "{g:?} {name}"
    );
    let (def, body) = r.entry.expect("entry");
    assert_eq!(body, None, "{g:?} {name}");
    let gaps: Vec<(Option<usize>, Cause, usize, usize)> = r
        .lowered
        .gaps
        .iter()
        .filter(|gap| gap.owner == Some(def))
        .map(|gap| {
            (
                gap.operation,
                gap.cause,
                gap.location.line,
                gap.location.column,
            )
        })
        .collect();
    assert_eq!(
        gaps,
        [(Some(gap.0), Cause::UnsupportedConstruct, gap.1, gap.2)],
        "{g:?} {name}"
    );
}

const STABLE: [&Case; 3] = [&STABLE_LOOP, &WHILE_STABLE, &BACK_EDGE_UNRELATED];

#[test]
fn loop_stable() {
    for g in ALL {
        for c in STABLE {
            let r = case(g, c);
            if g == Python && c.name != STABLE_LOOP.name {
                // SH-TAINT B rule 5: an assignment in a Python loop body
                // (`i = user`, `last = channel`) is a lexical gap owned by
                // `run`, so the function stops there. No gap-free form.
                let at = if c.name == WHILE_STABLE.name {
                    (59, 8, 9)
                } else {
                    (54, 7, 9)
                };
                owner_gap(&r, g, c.name, at);
                continue;
            }
            // The sink of one trip, or the loop itself, stands between the check and the
            // next sink, also when the row is loaded.
            lost(&r, c.name, Cause::MayMutation);
            lost(&loaded_case(g, c), c.name, Cause::MayMutation);
        }
        // The original L02 and L03 texts use `<` and `+`, which the shared
        // route does not lower yet. Pinned so that lowering binary operators
        // turns these into a reviewed change.
        owner_gap(
            &case(g, &WHILE_BINARY),
            g,
            WHILE_BINARY.name,
            by(g, (70, 6, 12), (50, 6, 13)),
        );
        owner_gap(
            &case(g, &BACK_EDGE_BINARY),
            g,
            BACK_EDGE_BINARY.name,
            by(g, (80, 7, 19), (59, 7, 23)),
        );
    }
}

/// The near forms of the loops without a proof. The only origin is the guard, and the same
/// form with a check of `channels` in place of the row, or with a check that may not run, is
/// never proved.
#[test]
fn loop_near_forms_prove() {
    for g in ALL {
        let mut seen = 0;
        for form in &PROVED {
            let Some(text) = form.text(g) else {
                continue;
            };
            seen += 1;
            let r = source(g, &text);
            let guard = guards(&r, g);
            assert_eq!(guard.len(), 1, "{g:?} {}", form.name);
            proves(&r, form.name, guard[0]);
            let call = format!("{}(user, doc)", guard_name(g));
            let other = format!("{}(user, channels)", guard_name(g));
            let maybe = by(g, format!("if (n) {{ {call}; }}"), format!("if n: {call}"));
            for (from, to) in [
                (call.clone(), other),
                (by(g, format!("{call};"), call), maybe),
            ] {
                assert_eq!(text.matches(&from).count(), 1, "{g:?} {}", form.name);
                let wrong = source(g, &text.replace(&from, &to));
                assert_eq!(
                    one(&wrong, form.name).state,
                    MISS,
                    "{g:?} {} {to}",
                    form.name
                );
            }
        }
        assert_eq!(seen, by(g, 7, 3));
    }
}

#[test]
fn loop_rebound_catalog() {
    for g in ALL {
        for c in [&LOOP_REBOUND, &REBOUND_BEFORE_SINK, &ELEMENT_UNCHECKED] {
            let r = case(g, c);
            never_proves(&r, c.name);
            let task = one(&r, c.name);
            assert_eq!(
                task.state,
                TaskState::Unknown(vec![Cause::UnsupportedConstruct]),
                "{g:?} {}",
                c.name
            );
            assert_ne!(task.state, MISS);
            let body = evidence(task);
            assert_eq!(
                body.unknown_causes,
                BTreeSet::from([Cause::UnsupportedConstruct])
            );
            assert!(body.fact_origins.is_empty(), "{}", c.name);
            assert_eq!(body.path_witness, None, "{}", c.name);
            // The element read taints DM at the loop statement and at the
            // loop target, both on the loop header line.
            let (statement, target) = by(g, ((5, 3), (5, 14)), ((5, 5), (5, 9)));
            assert_eq!(
                taints(&r),
                BTreeSet::from([
                    (Cause::UnsupportedConstruct, statement.0, statement.1),
                    (Cause::UnsupportedConstruct, target.0, target.1),
                ]),
                "{g:?} {}",
                c.name
            );
        }
    }
    // L04 is the catalog's loopRebound shape without type annotations.
    let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/conformance");
    let ts = std::fs::read_to_string(format!("{corpus}/typescript/cases.ts")).unwrap();
    let py = std::fs::read_to_string(format!("{corpus}/python/cases.py")).unwrap();
    assert_eq!(
        function_shape(&ts, "export function loopRebound(", false),
        function_shape(LOOP_REBOUND.ts, "export function run(", false)
    );
    assert_eq!(
        function_shape(&py, "def loop_rebound(", true),
        function_shape(LOOP_REBOUND.py, "def run(", true)
    );
}

#[test]
fn loop_rebound_witness() {
    for g in ALL {
        let header = by(g, (5, 22), (5, 17));
        let r = case(g, &REBOUND_PARAM);
        let body = misses(
            &r,
            g,
            REBOUND_PARAM.name,
            &by(
                g,
                [
                    (5, 22, "branch true"),
                    (5, 22, "branch true"),
                    (6, 5, "no derivation for phi(doc)@b1"),
                ],
                [
                    (5, 17, "branch true"),
                    (5, 17, "branch true"),
                    (6, 9, "no derivation for phi(doc)@b1"),
                ],
            ),
        );
        // The path takes the back edge: the header decides twice.
        assert!(count_at(body, header, "branch true") >= 2);

        let r = case(g, &REBOUND_PARAM_BEFORE_SINK);
        let body = misses(
            &r,
            g,
            REBOUND_PARAM_BEFORE_SINK.name,
            &by(
                g,
                [(5, 22, "branch true"), (7, 5, "no derivation for draft#0")],
                [(5, 17, "branch true"), (7, 9, "no derivation for draft#0")],
            ),
        );
        assert_eq!(count_at(body, header, "branch true"), 1);
    }
}

#[test]
fn loop_body_guard_only() {
    for g in ALL {
        // L06 and L07: the zero-trip exit of the only loop.
        let exit = by(g, (4, 25), (4, 20));
        let r = case(g, &BODY_GUARD_ONLY);
        let body = misses(
            &r,
            g,
            BODY_GUARD_ONLY.name,
            &by(
                g,
                [(4, 25, "branch false"), (7, 3, "no derivation for doc#0")],
                [(4, 20, "branch false"), (6, 5, "no derivation for doc#0")],
            ),
        );
        assert_eq!(count_at(body, exit, "branch false"), 1);
        let r = case(g, &BREAK_BEFORE_GUARD);
        let body = misses(
            &r,
            g,
            BREAK_BEFORE_GUARD.name,
            &by(
                g,
                [(4, 25, "branch false"), (10, 3, "no derivation for doc#0")],
                [(4, 20, "branch false"), (8, 5, "no derivation for doc#0")],
            ),
        );
        assert_eq!(count_at(body, exit, "branch false"), 1);
        // L08: the outer loop enters, then the inner loop holding the guard
        // exits at once.
        let inner_exit = by(g, (5, 21), (5, 18));
        let r = case(g, &NESTED_INNER_GUARD);
        let body = misses(
            &r,
            g,
            NESTED_INNER_GUARD.name,
            &by(
                g,
                [
                    (4, 19, "branch true"),
                    (5, 21, "branch false"),
                    (8, 5, "no derivation for doc#0"),
                ],
                [
                    (4, 14, "branch true"),
                    (5, 18, "branch false"),
                    (7, 9, "no derivation for doc#0"),
                ],
            ),
        );
        assert_eq!(count_at(body, inner_exit, "branch false"), 1);
    }
}

#[test]
fn loop_per_trip() {
    for g in ALL {
        for c in [
            &PER_TRIP,
            &CONTINUE_GUARDED,
            &PER_TRIP_REBOUND,
            &ELEMENT_CHECKED,
        ] {
            let r = case(g, c);
            assert_eq!(guards(&r, g).len(), 1);
            // The object is the caller's, or on the shared route the rebinding costs it.
            let written = if c.name == PER_TRIP_REBOUND.name {
                Cause::MayMutation
            } else {
                Cause::UnboundResource
            };
            lost(&r, c.name, written);
        }
        // Loaded once in front of the loop, the sink of a trip stands before the next check.
        for c in [&PER_TRIP, &CONTINUE_GUARDED] {
            lost(&loaded_case(g, c), c.name, Cause::MayMutation);
        }
    }
}

#[test]
fn loop_sink_first() {
    for g in ALL {
        misses(
            &case(g, &SINK_FIRST),
            g,
            SINK_FIRST.name,
            &by(
                g,
                [(4, 25, "branch true"), (5, 5, "no derivation for doc#0")],
                [(4, 20, "branch true"), (5, 9, "no derivation for doc#0")],
            ),
        );
    }
}

/// A TypeScript or TSX source with params (user, doc, draft, x): two import
/// lines, the function header on line 3, and `body` (two-space indented lines)
/// starting on line 4.
fn update_source(body: &[&str]) -> String {
    let mut text = String::from(
        "import { requirePublisher } from \"./auth\";\n\
         import { publish } from \"./store\";\n\
         export function run(user, doc, draft, x) {\n",
    );
    for line in body {
        text.push_str("  ");
        text.push_str(line);
        text.push('\n');
    }
    text.push_str("}\n");
    text
}

/// C-style `for (init; test; update)` with a non-declaration initializer. The
/// update clause runs on the back edge, after each trip and after `continue`,
/// so a rebinding there must reach the next trip's sink, and a guard placed
/// there must not cover the first trip. TypeScript and TSX only: Python has no
/// C-style for loop.
#[test]
fn loop_update_clause() {
    for g in [Typescript, Grammar::Tsx] {
        // U1: the update rebinds the target, and the sink in the body sees
        // that value on the second trip.
        let name = "U1 update_rebinds_target";
        let r = source(
            g,
            &update_source(&[
                "requirePublisher(user, doc);",
                "for (x = x; x; doc = draft) { publish(doc); }",
            ]),
        );
        misses(
            &r,
            g,
            name,
            &[
                (5, 15, "branch true"),
                (5, 15, "branch true"),
                (5, 33, "no derivation for phi(doc)@b1"),
            ],
        );

        // U2: the same rebinding reaches a sink after the loop.
        let name = "U2 update_rebinds_then_sink_after";
        let r = source(
            g,
            &update_source(&[
                "requirePublisher(user, doc);",
                "for (x = x; x; doc = draft) { }",
                "publish(doc);",
            ]),
        );
        misses(
            &r,
            g,
            name,
            &[
                (5, 15, "branch true"),
                (5, 15, "branch false"),
                (6, 3, "no derivation for phi(doc)@b1"),
            ],
        );

        // U3 (control): the update rebinds an unrelated variable, so the
        // line-4 guard still covers every trip. The sink of a trip costs the
        // proof of the next one. `update_clause_load_each_trip` proves.
        let name = "U3 update_rebinds_other";
        let r = source(
            g,
            &update_source(&[
                "requirePublisher(user, doc);",
                "for (x = x; x; x = draft) { publish(doc); }",
            ]),
        );
        let guard = guards(&r, g);
        assert_eq!(guard.len(), 1, "{g:?} {name}");
        assert_eq!(lc(&r.call_location(guard[0])).0, 4, "{g:?} {name}");
        lost(&r, name, Cause::MayMutation);

        // U4: the only guard is in the update, which runs after the first
        // trip, so the first trip's sink is unguarded.
        let name = "U4 guard_in_update";
        let r = source(
            g,
            &update_source(&["for (x = x; x; requirePublisher(user, doc)) { publish(doc); }"]),
        );
        assert_eq!(guards(&r, g).len(), 1, "{g:?} {name}");
        misses(
            &r,
            g,
            name,
            &[(4, 15, "branch true"), (4, 49, "no derivation for doc#0")],
        );

        // U5: `continue` goes through the update, so the rebinding reaches
        // the sink on the next trip.
        let name = "U5 continue_through_update";
        let r = source(
            g,
            &update_source(&[
                "requirePublisher(user, doc);",
                "for (x = x; x; doc = draft) { if (x) { continue; } publish(doc); }",
            ]),
        );
        misses(
            &r,
            g,
            name,
            &[
                (5, 15, "branch true"),
                (5, 36, "branch true"),
                (5, 15, "branch true"),
                (5, 36, "branch false"),
                (5, 54, "no derivation for phi(doc)@b1"),
            ],
        );
    }
}

#[test]
fn loop_target_after() {
    for g in ALL {
        let r = case(g, &TARGET_AFTER_LOOP);
        never_proves(&r, TARGET_AFTER_LOOP.name);
        for (_, _, task) in r.checked() {
            assert!(evidence(task).fact_origins.is_empty());
        }
        // Pinned actual in every grammar: the owner is not lowered because
        // `item` is read after the loop (maybe uninitialized in Python, out of
        // scope in TypeScript and TSX), so the sink is an unsupported gap.
        owner_gap(
            &r,
            g,
            TARGET_AFTER_LOOP.name,
            by(g, (73, 7, 11), (53, 6, 13)),
        );
    }
}

#[test]
fn loop_target_shadow() {
    for g in ALL {
        let r = case(g, &TARGET_SHADOW);
        never_proves(&r, TARGET_SHADOW.name);
        let call = guards(&r, g);
        assert_eq!(call.len(), 1);
        let shadowed = site(&r, call[0]).clone();
        for (_, _, task) in r.checked() {
            assert!(
                evidence(task)
                    .fact_origins
                    .iter()
                    .all(|o| o.site != shadowed)
            );
        }
        // The call through the loop target is dynamic, never the import.
        let callee = r.callee(call[0]).expect("kept guard call");
        assert!(matches!(callee, Callee::Dynamic(_)), "{g:?} {callee:?}");
        // Pinned actual: Unknown with both causes. On Python the called value may also raise
        // while it handles an exception, which is one cause more.
        let task = one(&r, TARGET_SHADOW.name);
        let causes = if g == Grammar::Python {
            vec![
                Cause::DynamicCall,
                Cause::OpaqueCall,
                Cause::UnsupportedConstruct,
            ]
        } else {
            vec![Cause::DynamicCall, Cause::UnsupportedConstruct]
        };
        assert_eq!(task.state, TaskState::Unknown(causes.clone()), "{g:?}");
        let body = evidence(task);
        assert_eq!(body.unknown_causes, causes.into_iter().collect());
        assert!(body.fact_origins.is_empty());
        assert_eq!(body.path_witness, None);
    }
}

/// Inserts `text` before the entry function.
fn before_run(g: Grammar, text: &str, inserted: &str) -> String {
    let at = text.find(by(g, "export function run", "def run")).unwrap();
    format!("{}{inserted}{}", &text[..at], &text[at..])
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
fn loop_evidence() {
    for g in ALL {
        for c in CASES {
            let text = c.source(g);
            let r = case(g, c);
            let inputs = ContentDigest::snapshot(&manifest(path(g), text, &policy(g)));
            assert_eq!(r.inputs, inputs, "{}", c.name);
            for (_, _, task) in r.checked() {
                // The adapter also asserts that check and check_with_dm agree
                // on the state for every checked sink.
                assert_eq!(task.state, task.ledger.aggregate(&r.inputs).state);
                assert_eq!(evidence(task).inputs_digest, r.inputs);
            }
            assert_eq!(r.outcomes, case(g, c).outcomes, "{}", c.name);
        }
        let lines = by(
            g,
            ["// comment\n", "function sibling() {\n  return 1;\n}\n"],
            ["# comment\n", "def sibling():\n    return 1\n"],
        );
        for c in [&STABLE_LOOP, &REBOUND_PARAM, &BODY_GUARD_ONLY] {
            let reference = case(g, c);
            let guard_keys = |r: &Run| -> Vec<SiteKey> {
                guards(r, g)
                    .into_iter()
                    .map(|i| site(r, i).clone())
                    .collect()
            };
            for line in lines {
                let moved = source(g, &before_run(g, c.source(g), line));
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
/// Agreeing fields are asserted equal. Where the shared route keeps the owner
/// unlowered (a gap) there is no shared task to compare; those cases are
/// reported here and never asserted unequal or pinned to the Oxc value.
#[test]
fn loop_oxc() {
    let repo = RepoPath::new(path(Typescript)).unwrap();
    for c in CASES {
        let shared = case(Typescript, c);
        let report = oxc(c.ts);
        assert_eq!(report.obligations.len(), 1, "{}", c.name);
        assert_eq!(shared.outcomes.len(), 1, "{}", c.name);
        let finding = &report.obligations[0];
        let index = &shared.lowered.inventory.mapped.index;
        assert_eq!(
            finding.at,
            adapter::location(&repo, &index.calls[sink(&shared)].location),
            "{}",
            c.name
        );
        let checked = shared.checked();
        let Some((_, _, task)) = checked.first() else {
            // Reported differences: L02x and L03x (Oxc EstablishedUnderModel,
            // shared gap on a binary operator) and L15 (Oxc StaticCandidate,
            // shared gap on the read after the loop). The shared route never
            // proves them.
            assert!(
                [
                    WHILE_BINARY.name,
                    BACK_EDGE_BINARY.name,
                    TARGET_AFTER_LOOP.name
                ]
                .contains(&c.name),
                "{}: unexpected shared gap",
                c.name
            );
            never_proves(&shared, c.name);
            continue;
        };
        if c.name == PER_TRIP_REBOUND.name {
            // Neither route proves it, each for a reason of its own.
            let state = |cause| TaskState::Unknown(vec![cause]);
            assert_eq!(finding.task.state, state(Cause::UnboundResource));
            assert_eq!(task.state, state(Cause::MayMutation));
        } else {
            assert_eq!(finding.task.state, task.state, "{}", c.name);
        }
        assert_eq!(
            finding.task.obligation.stable_requirement, task.obligation.stable_requirement,
            "{}",
            c.name
        );
        let origins = |t: &VerificationTask| -> Vec<_> {
            evidence(t)
                .fact_origins
                .iter()
                .map(|o| (o.at.clone(), o.fact.clone()))
                .collect()
        };
        assert_eq!(origins(&finding.task), origins(task), "{}", c.name);
        let last = |t: &VerificationTask| {
            evidence(t)
                .path_witness
                .as_ref()
                .map(|w| w.steps.last().unwrap().at.clone())
        };
        assert_eq!(last(&finding.task), last(task), "{}", c.name);
    }
    for form in &PROVED {
        let report = oxc(&form.text(Typescript).unwrap());
        assert_eq!(report.obligations.len(), 1, "{}", form.name);
        assert_eq!(report.obligations[0].task.state, PROOF, "{}", form.name);
    }
}
