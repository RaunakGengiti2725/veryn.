//! Verdict pins for optional-chaining and nullish-coalescing guard shapes in
//! TypeScript and TSX, lowered by the shared route and checked by the
//! permission checker. Nothing is executed. A guard that runs only on a
//! non-nullish edge, or only when the left side of `??` is nullish, must never
//! establish the requirement under the model.
#[allow(dead_code)]
#[path = "shared_straight/adapter.rs"]
mod adapter;
#[allow(dead_code)]
#[path = "shared_straight/fixtures.rs"]
mod fixtures;

use adapter::{Outcome, Run, run};
use veryn_core::{
    evidence::UnknownCause,
    id::SiteKey,
    task::{ResolvedClass, TaskState},
};
use veryn_lang::universal::Grammar::{self, Tsx, Typescript};

const GRAMMARS: [Grammar; 2] = [Typescript, Tsx];

const HEAD: &str = "import { requirePublisher } from \"./auth\";\nimport * as auth from \"./auth\";\nimport { publish } from \"./store\";\nexport function run(user, doc, x, k) {\n";

fn src(body: &str) -> String {
    format!("{HEAD}  {body}\n  publish(doc);\n}}\n")
}

#[derive(Clone, Copy, Debug)]
enum Want {
    Proof,
    /// Correct, but a call or a merge between load, check and write costs the proof.
    Cost,
    Candidate,
    Gap,
    Dynamic,
    Opaque,
}

use Want::{Candidate, Cost, Dynamic, Gap, Opaque, Proof};

/// A row that must prove loads `doc`, see [`fixtures::loaded`].
fn exec_row(g: Grammar, body: &str, want: Want) -> Run {
    match want {
        Proof | Cost => {
            let text = fixtures::loaded(g, &src(body));
            run(g, fixtures::path(g), &text, &fixtures::policy(g))
        }
        _ => exec(g, body),
    }
}

fn exec(g: Grammar, body: &str) -> Run {
    run(g, fixtures::path(g), &src(body), &fixtures::policy(g))
}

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
        Dynamic => single_state(r) == Some(&TaskState::Unknown(vec![UnknownCause::DynamicCall])),
        Opaque => single_state(r) == Some(&TaskState::Unknown(vec![UnknownCause::OpaqueCall])),
        Gap => {
            r.outcomes
                == [Outcome::Gap {
                    site: site(r, sink(r)).clone(),
                    causes: [UnknownCause::UnsupportedConstruct].into(),
                }]
        }
    }
}

fn check_table(table: &[(&str, Want)]) {
    let mut wrong = Vec::new();
    for g in GRAMMARS {
        for &(body, want) in table {
            let r = exec_row(g, body, want);
            if !matches(&r, want) {
                let state = single_state(&r);
                wrong.push(format!(
                    "{g:?} body {body:?}: want {want:?}, observed {state:?}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Bodies whose guard runs only on a short-circuit edge, or not as a plain
/// call at all. None may prove the requirement.
const NEVER_PROVES: [(&str, Want); 39] = [
    ("await auth?.requirePublisher(user, doc);", Gap),
    ("auth?.requirePublisher(user, doc);", Candidate),
    ("await (x ?? requirePublisher(user, doc));", Gap),
    ("x ?? requirePublisher(user, doc);", Candidate),
    ("const r = x ?? requirePublisher(user, doc);", Candidate),
    ("requirePublisher?.(user, doc);", Candidate),
    ("await requirePublisher?.(user, doc);", Gap),
    ("auth?.requirePublisher?.(user, doc);", Candidate),
    ("auth.requirePublisher?.(user, doc);", Candidate),
    ("(x ?? requirePublisher)(user, doc);", Gap),
    ("(requirePublisher ?? x)(user, doc);", Dynamic),
    ("(x || requirePublisher)(user, doc);", Gap),
    ("x?.(requirePublisher(user, doc));", Candidate),
    ("x?.y(requirePublisher(user, doc));", Candidate),
    ("x?.y.z(requirePublisher(user, doc));", Candidate),
    ("x?.y.z.w(requirePublisher(user, doc));", Candidate),
    ("x?.y(k).z(requirePublisher(user, doc));", Candidate),
    ("x?.y!.z(requirePublisher(user, doc));", Candidate),
    ("x?.y!.z!.w(requirePublisher(user, doc));", Candidate),
    // SH-TAINT B rule 5: the subscript receiver of the member call
    // (`[k].z(...)`) is a lexical gap owned by `run`, so the sink is a gap.
    ("x?.y[k].z(requirePublisher(user, doc));", Gap),
    ("x?.y[k](requirePublisher(user, doc));", Candidate),
    ("x?.[k](requirePublisher(user, doc));", Gap),
    ("x?.y<string>(requirePublisher(user, doc));", Candidate),
    ("x?.y.z<string>(requirePublisher(user, doc));", Candidate),
    ("x?.y(requirePublisher(user, doc)).z;", Candidate),
    ("x?.y(user, requirePublisher(user, doc));", Candidate),
    ("x?.y((requirePublisher(user, doc)));", Candidate),
    (
        "if (x?.y(requirePublisher(user, doc))) { k = 1; }",
        Candidate,
    ),
    ("x?.y?.z(requirePublisher(user, doc));", Candidate),
    ("x?.y.z?.(requirePublisher(user, doc));", Candidate),
    (
        "const v = x?.y.z(requirePublisher(user, doc)) ?? k;",
        Candidate,
    ),
    ("k ?? x?.y(requirePublisher(user, doc));", Candidate),
    ("x?.y(k ?? requirePublisher(user, doc));", Candidate),
    ("x?.y.z(k)(requirePublisher(user, doc));", Candidate),
    ("x?.y(k)(requirePublisher(user, doc));", Candidate),
    ("x?.y?.(requirePublisher(user, doc));", Candidate),
    ("x?.y.call(k, requirePublisher(user, doc));", Candidate),
    ("(x?.y(requirePublisher(user, doc)));", Candidate),
    ("x?.y(requirePublisher(user, doc))!;", Candidate),
];

/// Bodies whose guard runs unconditionally before the sink.
const CONTROLS: [(&str, Want); 19] = [
    // The same calls before the check cost nothing.
    ("auth?.y(1); requirePublisher(user, doc);", Proof),
    ("auth.y(1); requirePublisher(user, doc);", Proof),
    ("auth?.other(1); requirePublisher(user, doc);", Proof),
    ("auth.other(1); requirePublisher(user, doc);", Proof),
    ("requirePublisher(user, doc);", Proof),
    // `await` is not lowered yet. Pinned so the milestone that adds it
    // migrates this row.
    ("await requirePublisher(user, doc);", Gap),
    ("x?.y; requirePublisher(user, doc);", Proof),
    ("const r = x ?? 1; requirePublisher(user, doc);", Proof),
    ("requirePublisher(user, doc) ?? x;", Proof),
    ("requirePublisher(user, doc); auth?.y(1);", Cost),
    ("requirePublisher(user, doc); auth.y(1);", Cost),
    ("requirePublisher(user, doc); auth?.other(1);", Cost),
    ("requirePublisher(user, doc); auth.other(1);", Cost),
    // The guard runs inside an argument, and the call receives only a number.
    ("auth.y(requirePublisher(user, doc) ? 1 : 2);", Cost),
    ("requirePublisher(user, doc)?.x;", Cost),
    ("auth.requirePublisher(user, doc);", Proof),
    ("const r = requirePublisher(user, doc) ?? x;", Proof),
    ("x ?? k; requirePublisher(user, doc);", Proof),
    ("k = x?.y; requirePublisher(user, doc);", Proof),
];

/// The call is given a caller object here: a parameter, its receiver, or what
/// the guard returned. It may change `doc` through it. In `CONTROLS` the same
/// shapes prove where they are given nothing of the caller. The optional callees
/// with the guard in an argument have no proving twin: the shared route does not
/// lower them with an argument that is known to be a number.
const GIVEN: [(&str, Want); 8] = [
    ("requirePublisher(user, doc); x?.y(k);", Opaque),
    ("requirePublisher(user, doc); x.y(k);", Opaque),
    ("requirePublisher(user, doc); auth?.other(k);", Opaque),
    ("requirePublisher(user, doc); auth.other(k);", Opaque),
    ("(x?.y)(requirePublisher(user, doc));", Dynamic),
    ("(x?.y).z(requirePublisher(user, doc));", Opaque),
    ("g(x?.y, requirePublisher(user, doc));", Opaque),
    ("requirePublisher(user, doc)?.then(k);", Opaque),
];

#[test]
fn nullish_call_gives_caller_objects_away() {
    check_table(&GIVEN);
}

#[test]
fn nullish_never_proves() {
    let proof = proof();
    for g in GRAMMARS {
        for (body, _) in NEVER_PROVES {
            let r = exec(g, body);
            for o in &r.outcomes {
                if let Outcome::Checked { task, .. } = o {
                    assert_ne!(
                        task.state, proof,
                        "{g:?} body {body:?}: EstablishedUnderModel in {:?}",
                        r.outcomes
                    );
                }
            }
        }
    }
    check_table(&NEVER_PROVES);
}

#[test]
fn nullish_controls() {
    check_table(&CONTROLS);
}

#[test]
fn nullish_repeatable() {
    for g in GRAMMARS {
        for body in [
            "x?.y(requirePublisher(user, doc));",
            "requirePublisher(user, doc);",
            "(x ?? requirePublisher)(user, doc);",
        ] {
            let (a, b) = (exec(g, body), exec(g, body));
            assert_eq!(a.outcomes, b.outcomes, "{g:?} body {body:?}: outcomes");
            assert_eq!(a.inputs, b.inputs, "{g:?} body {body:?}: inputs");
        }
    }
}

/// The checker itself tells the kinds apart: a run never matches a kind other
/// than its own, so a wrong row in either table cannot pass by accident.
#[test]
fn want_kinds_are_exclusive() {
    for (body, want) in [
        ("requirePublisher(user, doc);", Proof),
        ("x?.y(requirePublisher(user, doc));", Candidate),
        ("await requirePublisher(user, doc);", Gap),
        ("(requirePublisher ?? x)(user, doc);", Dynamic),
    ] {
        for g in GRAMMARS {
            let r = exec_row(g, body, want);
            for other in [Proof, Candidate, Gap, Dynamic] {
                let same = std::mem::discriminant(&other) == std::mem::discriminant(&want);
                assert_eq!(
                    matches(&r, other),
                    same,
                    "{g:?} body {body:?}: kind {other:?} vs pinned {want:?}"
                );
            }
        }
    }
}
