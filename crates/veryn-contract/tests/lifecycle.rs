use std::collections::BTreeSet;

use veryn_contract::{Event, Review, State, Status::*, TransitionError, transition};
use veryn_core::id::ContentDigest;

fn review() -> Event {
    Event::Review {
        by: "editor".into(),
        at: "today".into(),
    }
}

fn events() -> [Event; 5] {
    [
        review(),
        Event::Enforce,
        Event::Check {
            revision: ContentDigest::from_bytes([1; 32]),
        },
        Event::Invalidate {
            reason: "changed".into(),
        },
        Event::Retire,
    ]
}

fn candidate() -> State {
    State {
        status: Candidate,
        review: Some(Review::Rule("r".into())),
        checked: None,
        invalidated: None,
    }
}

#[test]
fn lifecycle_never_enforces_without_review_or_preapproved_rule() {
    let destinations = [Reviewed, Enforced, CheckedAtRevision, Invalidated, Retired];
    for rules in [BTreeSet::new(), BTreeSet::from(["r".into()])] {
        // Columns: Review, Enforce, Check, Invalidate, Retire.
        let rows = [
            (Candidate, [true, !rules.is_empty(), false, false, true]),
            (Reviewed, [false, true, false, false, true]),
            (Enforced, [false, false, true, true, true]),
            (CheckedAtRevision, [false, false, true, true, true]),
            (Invalidated, [true, false, false, false, true]),
            (Retired, [false; 5]),
        ];
        for (from, allowed) in rows {
            let mut state = candidate();
            state.status = from;
            if from != Candidate {
                state.review = Some(Review::Human {
                    by: "author".into(),
                    at: "yesterday".into(),
                });
            }
            if from == CheckedAtRevision {
                state.checked = Some(ContentDigest::from_bytes([0; 32]));
            }
            if from == Invalidated {
                state.invalidated = Some("changed".into());
            }
            for ((event, to), ok) in events().into_iter().zip(destinations).zip(allowed) {
                let result = transition(state.clone(), event, &rules).map(|s| s.status);
                let expected = if ok {
                    Ok(to)
                } else {
                    Err(TransitionError::Disallowed { from, to })
                };
                assert_eq!(result, expected, "{from:?} to {to:?}, rules {rules:?}");
            }
        }
        for review in [
            None,
            Some(Review::Rule("other".into())),
            Some(Review::Human {
                by: "editor".into(),
                at: "now".into(),
            }),
        ] {
            assert!(
                transition(
                    State {
                        review,
                        ..candidate()
                    },
                    Event::Enforce,
                    &rules
                )
                .is_err()
            );
        }
        for (by, at) in [(" ", "now"), ("editor", "")] {
            assert!(
                transition(
                    candidate(),
                    Event::Review {
                        by: by.into(),
                        at: at.into()
                    },
                    &rules
                )
                .is_err()
            );
        }
    }
}

#[test]
fn lifecycle_invalidated_requires_rereview() {
    let rules = BTreeSet::from(["r".into()]);
    let enforced = transition(candidate(), Event::Enforce, &rules).unwrap();
    let revision = ContentDigest::from_bytes([1; 32]);
    let checked = transition(enforced, Event::Check { revision }, &rules).unwrap();
    assert_eq!(checked.checked, Some(revision));
    assert!(transition(checked.clone(), Event::Check { revision }, &rules).is_err());
    assert!(
        transition(
            checked.clone(),
            Event::Invalidate {
                reason: String::new()
            },
            &rules
        )
        .is_err()
    );
    let invalid = transition(
        checked,
        Event::Invalidate {
            reason: "changed".into(),
        },
        &rules,
    )
    .unwrap();
    assert_eq!(invalid.invalidated.as_deref(), Some("changed"));
    assert!(transition(invalid.clone(), Event::Enforce, &rules).is_err());
    let reviewed = transition(invalid, review(), &rules).unwrap();
    assert_eq!(
        reviewed,
        State {
            status: Reviewed,
            review: Some(Review::Human {
                by: "editor".into(),
                at: "today".into()
            }),
            checked: None,
            invalidated: None,
        }
    );
    assert_eq!(
        transition(reviewed, Event::Enforce, &BTreeSet::new())
            .unwrap()
            .status,
        Enforced
    );
}

#[test]
fn lifecycle_retired_is_terminal() {
    let rules = BTreeSet::from(["r".into()]);
    let retired = transition(candidate(), Event::Retire, &rules).unwrap();
    for event in events() {
        assert!(transition(retired.clone(), event, &rules).is_err());
    }
}
