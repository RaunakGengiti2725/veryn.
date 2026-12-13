//! Count-based work limits. A failed charge discards the entire analysis.

use veryn_core::evidence::UnknownCause;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    /// One transfer per instruction or terminator, including revisits.
    pub max_transfers_per_fn: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            max_transfers_per_fn: 100_000,
        }
    }
}

impl Budget {
    pub(crate) fn charge(&mut self, transfers: usize) -> Result<(), UnknownCause> {
        self.max_transfers_per_fn = self
            .max_transfers_per_fn
            .checked_sub(transfers)
            .ok_or(UnknownCause::BudgetExceeded)?;
        Ok(())
    }
}

/// Default for [`Limits::max_finally_contexts`].
pub const DEFAULT_MAX_FINALLY_CONTEXTS: usize = 16;

/// Limits for an obligation. MUST and the optional DM pass each receive
/// the transfer limit. Neither limit is an evidence bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub transfers: Budget,
    pub max_dm_states: usize,
    /// Distinct pending-completion stacks that may reach one finalizer's
    /// entry. One more fails the whole obligation as BudgetExceeded.
    pub max_finally_contexts: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            transfers: Budget::default(),
            max_dm_states: 64,
            max_finally_contexts: DEFAULT_MAX_FINALLY_CONTEXTS,
        }
    }
}
