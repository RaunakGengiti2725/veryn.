//! Verdict pins for logical assignment guard shapes (`??=`, `||=`, `&&=`) in
//! TypeScript and TSX, lowered by the shared route and checked by the
//! permission checker. Nothing is executed. A guard on the right-hand side of
//! a logical assignment runs on only one edge, so it must never establish the
//! requirement under the model, and a logical assignment to the resource after
//! the guard may rebind it, so that must never prove either. Python has no
//! logical assignment operators; its `x = x or f()` analogues are pinned in
//! shared_branch.rs.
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

#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
enum Want {
    Proof,
    /// Correct, but a call or a merge between load, check and write costs the proof.
    Cost,
    Candidate,
    Gap,
    Dynamic,
}

use Want::{Candidate, Cost, Dynamic, Gap, Proof};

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

/// Bodies whose guard runs only on one edge of a logical assignment, or whose
/// resource may be rebound after the guard. None may prove the requirement.
/// Member-target rows are fail-closed Gaps: member writes are not lowered on
/// the shared route yet (a Written or Unsupported barrier). A later milestone
/// that lowers member writes migrates them as a reviewed change.
const NEVER_PROVES: [(&str, Want); 35] = [
    ("x ??= requirePublisher(user, doc);", Candidate),
    ("x ||= requirePublisher(user, doc);", Candidate),
    ("x &&= requirePublisher(user, doc);", Candidate),
    ("k = x; k ??= requirePublisher(user, doc);", Candidate),
    ("x.y ??= requirePublisher(user, doc);", Gap),
    ("x.y ||= requirePublisher(user, doc);", Gap),
    ("x.y &&= requirePublisher(user, doc);", Gap),
    ("x ??= (k ??= requirePublisher(user, doc));", Candidate),
    ("x ||= k ||= requirePublisher(user, doc);", Candidate),
    ("x &&= k &&= requirePublisher(user, doc);", Candidate),
    (
        "if (x ??= requirePublisher(user, doc)) { k = 1; }",
        Candidate,
    ),
    (
        "if (x &&= requirePublisher(user, doc)) { k = 1; }",
        Candidate,
    ),
    ("x?.y ??= requirePublisher(user, doc);", Gap),
    ("x?.y.z ??= requirePublisher(user, doc);", Gap),
    ("x.y ??= (k?.z ??= requirePublisher(user, doc));", Gap),
    ("k?.z ??= (x.y ??= requirePublisher(user, doc));", Gap),
    ("x[k] ??= requirePublisher(user, doc);", Gap),
    ("(x) ??= requirePublisher(user, doc);", Gap),
    ("x! ??= requirePublisher(user, doc);", Gap),
    ("const r = (x ??= requirePublisher(user, doc));", Candidate),
    ("k = (x ||= requirePublisher(user, doc));", Candidate),
    ("x ??= requirePublisher; x(user, doc);", Gap),
    ("let c = requirePublisher; c &&= x; c(user, doc);", Gap),
    (
        "try { x ??= requirePublisher(user, doc); } catch {}",
        Candidate,
    ),
    ("x ??= await requirePublisher(user, doc);", Gap),
    ("x ||= (k && requirePublisher(user, doc));", Candidate),
    ("doc ??= requirePublisher(user, doc);", Candidate),
    ("doc ||= requirePublisher(user, doc);", Candidate),
    ("requirePublisher(user, doc); doc ??= x;", Candidate),
    ("requirePublisher(user, doc); doc ||= x;", Candidate),
    ("requirePublisher(user, doc); doc &&= x;", Candidate),
    (
        "requirePublisher(user, doc); if (k) { doc ??= x; }",
        Candidate,
    ),
    ("requirePublisher(user, doc); k ??= (doc = x);", Candidate),
    ("requirePublisher(user, doc); x ??= (doc = x);", Candidate),
    ("requirePublisher(user, doc); x ||= (doc ||= k);", Candidate),
];

/// Bodies whose guard runs unconditionally before the sink on the resource
/// the sink uses.
const CONTROLS: [(&str, Want); 12] = [
    ("requirePublisher(user, doc);", Proof),
    ("x ??= k; requirePublisher(user, doc);", Proof),
    // Member writes are not lowered on the shared route yet (a Written or
    // Unsupported barrier), so these are fail-closed Gaps. A later milestone
    // that lowers member writes migrates them as a reviewed change.
    ("x.y ||= k; requirePublisher(user, doc);", Gap),
    ("requirePublisher(user, doc); x ??= k;", Proof),
    ("requirePublisher(user, doc); x &&= k;", Proof),
    ("requirePublisher(user, doc); x.y &&= k;", Gap),
    // The guard and the sink see the same rebound `doc`, but it may be a parameter now.
    ("doc ||= x; requirePublisher(user, doc);", Cost),
    ("requirePublisher(user, doc); doc.f ??= x;", Gap),
    // The requirement's principal is the entry parameter's value at entry,
    // which the guard checked, so rebinding the local `user` afterwards does
    // not change the principal.
    ("requirePublisher(user, doc); user ??= x;", Proof),
    ("let c = requirePublisher; c ||= x; c(user, doc);", Gap),
    ("let c = requirePublisher; c ??= x; c(user, doc);", Gap),
    ("let r; r ??= requirePublisher(user, doc);", Gap),
];

#[test]
fn logical_never_proves() {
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
fn logical_controls() {
    check_table(&CONTROLS);
}

#[test]
fn logical_repeatable() {
    for g in GRAMMARS {
        for body in [
            "x ??= requirePublisher(user, doc);",
            "requirePublisher(user, doc); doc ??= x;",
            "x.y ??= requirePublisher(user, doc);",
        ] {
            let (a, b) = (exec(g, body), exec(g, body));
            assert_eq!(a.outcomes, b.outcomes, "{g:?} body {body:?}: outcomes");
            assert_eq!(a.inputs, b.inputs, "{g:?} body {body:?}: inputs");
        }
    }
}
