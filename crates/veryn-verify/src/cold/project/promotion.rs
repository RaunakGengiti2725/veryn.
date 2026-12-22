//! Grammars whose files take the shared route in production. A grammar may be
//! listed only when its conformance lane has no row other than `Passed`,
//! except for the lost proofs that the test of the registry lists by their exact text.

use super::shared::Run;
use crate::bind;
use veryn_lang::universal::{Grammar, REGISTRY};

/// Grammar ids promoted to the shared route. A grammar is listed only while
/// its conformance lane has no row other than `Passed` and the listed lost proofs, and the CLI consumers
/// count the shared map.
pub const PROMOTED: &[&str] = &["javascript", "python", "tsx"];

/// TypeScript keeps the legacy route that the CP1 contract uses. TSX never
/// reached the legacy route in production (the legacy extension list has no
/// `tsx`, so .tsx files were syntax-only `Unknown(UnsupportedLanguage)`); the
/// tree-sitter/tsx lane is the only TSX oracle; there is no oxc/tsx lane, so
/// routing TSX to the legacy route would have no oracle.
const LEGACY_ONLY: [Grammar; 1] = [Grammar::Typescript];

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
    /// An explicit set for tests. TypeScript is ignored.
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
