//! Grammars whose files take the shared route in production. A grammar may be
//! listed only when its conformance lane has no row other than `Passed`.

use super::shared::Run;
use crate::bind;
use veryn_lang::universal::{Grammar, REGISTRY};

/// Grammar ids promoted to the shared route. Empty until the product half
/// (CLI stats, hook coverage, README tier) can show their verdicts.
pub const PROMOTED: &[&str] = &[];

/// TypeScript and TSX keep the legacy route that the CP1 contract uses.
const LEGACY_ONLY: [Grammar; 2] = [Grammar::Typescript, Grammar::Tsx];

/// The grammar for a promotable id: registered and not legacy-only.
pub fn admit(id: &str) -> Option<Grammar> {
    REGISTRY
        .iter()
        .copied()
        .find(|g| g.id() == id)
        .filter(|g| !LEGACY_ONLY.contains(g))
}

/// The promoted set one analysis uses, and the shared-route entry it calls.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct Promotion<'a> {
    grammars: &'a [Grammar],
    #[doc(hidden)]
    pub run: Run,
}

impl<'a> Promotion<'a> {
    /// An explicit set for tests. TypeScript and TSX are ignored.
    #[doc(hidden)]
    pub fn explicit(grammars: &'a [Grammar]) -> Self {
        Self {
            grammars,
            run: bind::shared::report,
        }
    }
    pub(super) fn contains(&self, grammar: Grammar) -> bool {
        !LEGACY_ONLY.contains(&grammar) && self.grammars.contains(&grammar)
    }
    pub(super) fn is_empty(&self) -> bool {
        !self.grammars.iter().any(|g| self.contains(*g))
    }
}

/// The production set: the registry, restricted to admitted grammars.
pub(super) fn registry() -> Vec<Grammar> {
    PROMOTED.iter().filter_map(|id| admit(id)).collect()
}
