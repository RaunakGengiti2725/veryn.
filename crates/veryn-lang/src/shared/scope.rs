//! Lexical associations within one mapped file. Origins describe declarations,
//! never runtime values, successful imports, execution or policy evidence.
//! Operation indices address the retained mapping (including byte locations).
pub(super) mod exports;
mod identity;
mod imports;
mod resolve;
mod table;

pub use table::{ExportGap, ExportTable, Exported};

use super::{Grammar, Location, MappedUnit, RepoPath, UnknownCause, frontend, map};
use std::sync::Arc;
use veryn_core::id::SemanticKey;

/// Identifier occurrences, including properties and import operands.
pub const MAX_NAMES: usize = 4096;
/// Aggregate UTF-8 bytes of copied spellings and import paths. Keys share
/// spelling storage. Owner keys are copied once under the syntax index budget.
pub const MAX_NAME_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Inventory {
    pub mapped: MappedUnit,
    pub lexical: Lexical,
    pub exports: ExportTable,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Lexical {
    pub scopes: Vec<Scope>,
    pub declarations: Vec<Declaration>,
    pub references: Vec<Reference>,
    pub captures: Vec<Capture>,
    pub calls: Vec<Invocation>,
    /// Unmodeled binding effects invalidate origins throughout the file.
    pub unsupported: Vec<Gap>,
}

impl Lexical {
    pub fn complete(&self) -> bool {
        self.unsupported.is_empty()
            && self.declarations.iter().all(|d| d.invalid.is_none())
            && self.references.iter().all(|r| r.binding.is_ok())
            && self.calls.iter().all(|c| c.target.is_ok())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScopeKey {
    pub owner: Arc<SemanticKey>,
    /// Zero for the module or callable, then lexical blocks in owner order.
    pub block: usize,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Scope {
    pub key: ScopeKey,
    pub operation: usize,
    pub parent: Option<usize>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NameKey {
    pub scope: ScopeKey,
    pub name: Arc<str>,
    /// Per spelling and scope, independently for declarations and references.
    pub ordinal: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Origin {
    Parameter,
    Local,
    Var,
    /// Index into mapped.index.definitions.
    Callable(usize),
    Import {
        module: Arc<str>,
        item: Import,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Import {
    Namespace,
    Default,
    Named(Arc<str>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Declaration {
    pub key: NameKey,
    pub operation: usize,
    /// First declaration in the shadowed group, even if conflicting.
    pub shadows: Option<usize>,
    /// Syntactic provenance only. Check invalid before using a declaration.
    pub origin: Origin,
    pub invalid: Option<Reason>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Reference {
    pub key: NameKey,
    pub location: Location,
    pub operation: usize,
    pub write: bool,
    /// A declaration index, including ordinary locals and parameters.
    pub binding: Result<usize, Reason>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Capture {
    pub reference: usize,
    pub declaration: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Invocation {
    pub operation: usize,
    /// Index of the original occurrence in mapped.index.calls.
    /// Unindexed dynamic imports retain their operation with no invented site.
    pub site: Option<usize>,
    /// Direct identifier or simple receiver reference.
    pub reference: Option<usize>,
    /// Operation index of a static member, if any.
    pub property: Option<usize>,
    /// Declaration index for a callable, imported name or namespace receiver.
    pub target: Result<usize, Reason>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Gap {
    pub operation: Option<usize>,
    pub reason: Reason,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
    Frontend(UnknownCause),
    Unsupported,
    Dynamic,
    Unbound,
    Conflict,
    Written,
    Captured,
    BeforeInitialization,
    UnknownValue,
}

pub fn resolve(grammar: Grammar, path: &RepoPath, bytes: &[u8]) -> Result<Inventory, UnknownCause> {
    resolve_mapped(map(grammar, path, bytes)?, bytes)
}

pub(super) fn resolve_mapped(
    mut mapped: MappedUnit,
    bytes: &[u8],
) -> Result<Inventory, UnknownCause> {
    let grammar = mapped.index.grammar;
    identity::normalize(&mut mapped, bytes)?;
    let (lexical, exports) = match frontend::recover(|| resolve::collect(&mapped, bytes)) {
        Ok(lexical) => {
            let exports = frontend::recover(|| table::build(grammar, &mapped, &lexical, bytes))
                .unwrap_or_default();
            (lexical, exports)
        }
        Err(cause) => (
            Lexical {
                unsupported: vec![Gap {
                    operation: None,
                    reason: Reason::Frontend(cause),
                }],
                ..Lexical::default()
            },
            ExportTable::default(),
        ),
    };
    Ok(Inventory {
        mapped,
        lexical,
        exports,
    })
}
