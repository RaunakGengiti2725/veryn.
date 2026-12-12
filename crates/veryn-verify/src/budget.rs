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
