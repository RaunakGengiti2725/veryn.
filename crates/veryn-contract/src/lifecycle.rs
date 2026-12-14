use std::collections::BTreeSet;

use veryn_core::id::ContentDigest;

use crate::{Contract, Review, RuleId, State, Status};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Review { by: String, at: String },
    Enforce,
    Check { revision: ContentDigest },
    Invalidate { reason: String },
    Retire,
}

impl Event {
    fn destination(&self) -> Status {
        match self {
            Self::Review { .. } => Status::Reviewed,
            Self::Enforce => Status::Enforced,
            Self::Check { .. } => Status::CheckedAtRevision,
            Self::Invalidate { .. } => Status::Invalidated,
            Self::Retire => Status::Retired,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransitionError {
    #[error("cannot transition from {from:?} to {to:?}")]
    Disallowed { from: Status, to: Status },
    #[error("{0:?} requires a human review or a preapproved rule")]
    Unapproved(Status),
}

fn approved(review: &Option<Review>, rules: &BTreeSet<RuleId>) -> bool {
    match review {
        Some(Review::Human { by, at }) => !by.trim().is_empty() && !at.trim().is_empty(),
        Some(Review::Rule(rule)) => rules.contains(rule),
        None => false,
    }
}

/// Checks a parsed document's enforcement claim against the caller's rules.
pub fn check_status(
    contract: &Contract,
    preapproved: &BTreeSet<RuleId>,
) -> Result<(), TransitionError> {
    let state = &contract.state;
    if matches!(state.status, Status::Enforced | Status::CheckedAtRevision)
        && !approved(&state.review, preapproved)
    {
        return Err(TransitionError::Unapproved(state.status));
    }
    Ok(())
}

/// Applies one event without changing the input. Re-review starts a fresh
/// lifecycle; it cannot inherit a checked revision from an invalidated one.
pub fn transition(
    mut state: State,
    event: Event,
    preapproved: &BTreeSet<RuleId>,
) -> Result<State, TransitionError> {
    use Status::*;
    let to = event.destination();
    match (state.status, event) {
        (Candidate | Invalidated, Event::Review { by, at })
            if !by.trim().is_empty() && !at.trim().is_empty() =>
        {
            state.review = Some(Review::Human { by, at });
            state.checked = None;
            state.invalidated = None;
        }
        (Candidate, Event::Enforce) if matches!(&state.review, Some(Review::Rule(rule)) if preapproved.contains(rule)) =>
        {
            state.checked = None;
            state.invalidated = None;
        }
        (Reviewed, Event::Enforce)
            if matches!(state.review, Some(Review::Human { .. }))
                && approved(&state.review, preapproved) =>
        {
            state.checked = None;
            state.invalidated = None;
        }
        (Enforced | CheckedAtRevision, Event::Check { revision })
            if (state.status == Enforced || state.checked != Some(revision))
                && approved(&state.review, preapproved) =>
        {
            state.checked = Some(revision);
        }
        (Enforced | CheckedAtRevision, Event::Invalidate { reason })
            if !reason.trim().is_empty() =>
        {
            state.invalidated = Some(reason);
        }
        (from, Event::Retire) if from != Retired => {}
        (from, _) => return Err(TransitionError::Disallowed { from, to }),
    }
    state.status = to;
    Ok(state)
}
