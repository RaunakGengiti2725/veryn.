//! Owned source-order index. Offsets are byte offsets in the original file.

use std::collections::BTreeMap;
use veryn_core::{
    id::{SemanticKey, SiteKey, SiteKind},
    ir::Callee,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub specifier: String,
    /// Namespace bindings have no imported name until a member is selected.
    pub imported_name: Option<String>,
}

/// Explicit runtime exports that do not identify a local function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OtherExport {
    Forward {
        specifier: String,
        imported_name: String,
    },
    /// Includes conflicting declarations and unproved bindings.
    Opaque,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    pub start: u32,
    pub key: SemanticKey,
}

/// Whether a source site can request a function key from the export graph.
/// An eligible site still needs a matching emitted import for IR binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportEligibility {
    /// Includes constructors, local calls and optional discovery-only sites.
    NoResolvedImport,
    UnprovenBinding,
    /// A syntactic call in a declaration or type erased before execution.
    Erased,
    /// A public value in a merged namespace can hide the local import.
    NamespaceShadow,
    /// A member of another declaration of the enclosing enum can hide it.
    EnumShadow,
    Projection,
    Computed,
    Spread,
    Eligible,
}

impl ImportEligibility {
    /// The static path starts at a unique, visible runtime import. A method
    /// can match an exact policy without identifying an exported function.
    /// A spread still prevents using the emitted call as a guard.
    pub fn has_runtime_origin(self) -> bool {
        matches!(self, Self::Eligible | Self::Projection | Self::Spread)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub start: u32,
    pub site: SiteKey,
    /// The last name of the callee as written, if it has one. Discovery only.
    pub name: Option<String>,
    /// A constructor is always an opaque call, even for an imported name.
    pub construction: bool,
    /// Only statically resolved imports and local functions. No synthetic IR operands.
    pub resolved: Option<Callee>,
    /// A statically named import behind optional chaining. Discovery only:
    /// never a resolved callee or a source of policy facts.
    pub optional_import: Option<Callee>,
    /// A method of a built-in container on a `const` that starts as `new Map()` or
    /// the like, so the call is no call of a policy sink. Discovery only.
    pub builtin_receiver: bool,
    /// The file may have replaced what `resolved` or `optional_import` names, so the
    /// call can still be a policy sink. Discovery only: no verdict reads it.
    pub unproven_target: bool,
    /// Follows the call through reclassification, even for shared offsets.
    pub import_eligibility: ImportEligibility,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbols {
    pub imports: BTreeMap<String, Import>,
    /// Local runtime function exports, resolved while the semantic model is live.
    pub exports: BTreeMap<String, SemanticKey>,
    /// Disjoint from `exports`, also keyed by the public name.
    pub other_exports: BTreeMap<String, OtherExport>,
    /// A runtime star can supply an otherwise unknown name except `default`.
    pub export_star: bool,
    /// The module is first, even if a declaration also starts at byte zero.
    pub functions: Vec<Function>,
    pub calls: Vec<Call>,
}

impl Symbols {
    /// Policy-independent indexing uses Call. Recount after classification so
    /// e.g. a guard and a sink with the same display name never shift each other.
    pub fn classify(&mut self, mut kind: impl FnMut(&Call) -> SiteKind) {
        let mut counts = BTreeMap::new();
        for call in &mut self.calls {
            let role = if call.construction {
                SiteKind::Call
            } else {
                kind(call)
            };
            let function = call.site.function();
            let hint = call.site.callee_hint();
            let ordinal = counts
                .entry((function.clone(), role, hint.to_owned()))
                .or_insert(0);
            call.site = SiteKey::new(function.clone(), role, hint, *ordinal);
            *ordinal += 1;
        }
    }
}
