//! Lexical associations within one mapped file. Origins describe declarations,
//! never runtime values, successful imports, execution or policy evidence.
//! Operation indices address the retained mapping (including byte locations).
pub(super) mod exports;
mod identity;
mod imports;
mod resolve;
mod table;

pub use table::{ExportDiagnostics, ExportGap, ExportSource, ExportTable, Exported};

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
    /// Source operations and construction failures, independent of export resolution.
    pub export_diagnostics: ExportDiagnostics,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Lexical {
    pub scopes: Vec<Scope>,
    pub declarations: Vec<Declaration>,
    pub references: Vec<Reference>,
    pub captures: Vec<Capture>,
    pub calls: Vec<Invocation>,
    /// Unmodeled binding effects. A `File` gap invalidates origins
    /// throughout the file. An `Owner(F)` gap sits inside a plain function F
    /// and every identifier in its text resolves inside F, so it invalidates
    /// only declarations of F and the definitions nested in F, and lowering
    /// stops at F. A `Value` gap is an inert intrinsic JSX value and
    /// invalidates nothing. Unresolved references still become
    /// `Err(Unsupported)` under any gap.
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
    pub reach: Reach,
}

/// How far an unsupported construct's effect on name resolution reaches.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Reach {
    /// The whole file (the default, fail closed).
    #[default]
    File,
    /// The plain function with this definition index and its nested
    /// definitions.
    Owner(usize),
    /// An inert value with no binding effect.
    Value,
}

impl Lexical {
    /// Whether any gap reaches the whole file.
    pub fn file_gap(&self) -> bool {
        self.unsupported.iter().any(|g| g.reach == Reach::File)
    }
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
    let (lexical, (exports, export_diagnostics)) =
        match frontend::recover(|| resolve::collect(&mapped, bytes)) {
            Ok(lexical) => {
                let exports = record_table(frontend::recover(|| {
                    table::build(grammar, &mapped, &lexical, bytes)
                }));
                (lexical, exports)
            }
            Err(cause) => (
                Lexical {
                    unsupported: vec![Gap {
                        operation: None,
                        reason: Reason::Frontend(cause),
                        reach: Reach::File,
                    }],
                    ..Lexical::default()
                },
                record_table(Err(cause)),
            ),
        };
    Ok(Inventory {
        mapped,
        lexical,
        exports,
        export_diagnostics,
    })
}

fn record_table(
    result: Result<(ExportTable, ExportDiagnostics), UnknownCause>,
) -> (ExportTable, ExportDiagnostics) {
    result.unwrap_or_else(|cause| {
        (
            ExportTable::default(),
            ExportDiagnostics {
                failure: Some(cause),
                ..Default::default()
            },
        )
    })
}

#[test]
fn table_failure_is_recorded() {
    for cause in [UnknownCause::ParseError, UnknownCause::FrontendPanic] {
        let (table, diagnostics) = record_table(Err(cause));
        assert_eq!(table, ExportTable::default());
        assert_eq!(diagnostics.failure, Some(cause));
    }
}

#[test]
fn incomplete_export_tables_are_diagnosed() {
    use Grammar::{Python, Tsx, Typescript};
    let check = |inventory: &Inventory| {
        assert!(!inventory.exports.complete);
        let diagnostics = &inventory.export_diagnostics;
        assert!(
            diagnostics
                .incomplete_at
                .and_then(|op| inventory.mapped.operations.get(op))
                .is_some()
                || diagnostics.failure.is_some(),
            "silent incomplete export table"
        );
    };
    for (grammar, file, source, expected) in [
        (Typescript, "a.ts", "module;", (1, 1)),
        (Typescript, "a.ts", "export type * from 'm';", (1, 1)),
        (Typescript, "a.ts", "export function f(){}\nmodule;", (2, 1)),
        (Tsx, "a.tsx", "export const x = <p>{f()}</p>;", (1, 18)),
        (Python, "a.py", "globals", (1, 1)),
        (
            Python,
            "a.py",
            "x = 1\ndef f():\n    if c:\n        target = x",
            (4, 9),
        ),
    ] {
        let inventory = resolve(grammar, &RepoPath::new(file).unwrap(), source.as_bytes()).unwrap();
        check(&inventory);
        let at = inventory
            .export_diagnostics
            .incomplete_at
            .expect("located gap");
        let op = &inventory.mapped.operations[at];
        assert_eq!((op.location.line, op.location.column), expected, "{source}");
    }
    // A JSX element without embedded code is a value-only gap: it leaves
    // the export table complete (its paired incomplete case is above).
    let value = resolve(
        Tsx,
        &RepoPath::new("a.tsx").unwrap(),
        b"export const x = <p />;",
    )
    .unwrap();
    assert!(value.exports.complete);
    assert_eq!(value.export_diagnostics.incomplete_at, None);
    assert!(!value.lexical.unsupported.is_empty());
    // A gap whose text names nothing declared outside its plain function is
    // confined to that function: the export table stays complete.
    let owned = resolve(
        Python,
        &RepoPath::new("a.py").unwrap(),
        b"def f():\n    if c:\n        target = a",
    )
    .unwrap();
    assert!(owned.exports.complete);
    assert_eq!(owned.export_diagnostics.incomplete_at, None);
    assert!(
        !owned.lexical.unsupported.is_empty()
            && owned
                .lexical
                .unsupported
                .iter()
                .all(|g| matches!(g.reach, Reach::Owner(_)))
    );
    let over = "x\n".repeat(MAX_NAMES + 1);
    let inventory = resolve(Python, &RepoPath::new("a.py").unwrap(), over.as_bytes()).unwrap();
    check(&inventory);
    assert_eq!(
        inventory.export_diagnostics.failure,
        Some(UnknownCause::BudgetExceeded)
    );
    assert_eq!(inventory.export_diagnostics.incomplete_at, None);
}
