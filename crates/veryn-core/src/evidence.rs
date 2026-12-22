//! Evidence items and their labels (IMPLEMENTATION_PLAN.md §7.10; spec §1.3, §3.2, §6.2).
//!
//! An [`EvidenceItem`] is one checker's typed result for one obligation. Its id is the
//! derived digest of the item without its id ([`EvidenceId`]): equal content gives an
//! equal id, and any change to the content changes the id.
//!
//! Items are plain records. Combining them into a task state is
//! [`crate::task::aggregate`], which never ranks classes by [`EvidenceClass`]'s `Ord`.
//! That order exists only for canonical sorting (conflict C4).
//!
//! Canonical spellings:
//! - Classes, unknown causes, assumption checks, coverage, and scope elements use the
//!   variant name as written in the §6.2 report example and the §7.11 summary format
//!   (`"EstablishedUnderModel"`, `"DynamicCall"`, `"Complete"`).
//! - Assumption ids use the §6.2 spelling (`"A1-guard-semantics-per-policy"`).
//! - Bound dimensions use the §7.10 spelling (`"max_steps"`).
//! - A checker is `"name/version"` (`"perm-dataflow/0"`); a location is `"path:line:col"`.
//!
//! Label enums order by their written name, so sets and maps of labels print sorted by
//! name, and [`CanonicalKey`]'s contract (key order equals byte order of the written key)
//! holds by construction for [`AssumptionId`] and [`BoundDim`].

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::num::NonZeroU32;

use crate::canon::{CanonicalKey, ObjectWriter, ToCanonical, ValueWriter, Written};
use crate::id::{ContentDigest, EvidenceId, ObligationId, RepoPath, SemanticKey, SiteKey};

/// Defines a fieldless label enum with one written name per variant.
macro_rules! named_label {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $( $(#[$vmeta:meta])* $variant:ident => $text:literal, )+
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name {
            $( $(#[$vmeta])* $variant, )+
        }

        impl $name {
            /// Every variant, in declaration order.
            pub const ALL: &'static [Self] = &[$( Self::$variant ),+];

            /// The written name.
            pub fn as_str(self) -> &'static str {
                match self {
                    $( Self::$variant => $text, )+
                }
            }
        }

        /// Byte order of the written names.
        impl Ord for $name {
            fn cmp(&self, other: &Self) -> Ordering {
                self.as_str().cmp(other.as_str())
            }
        }

        impl PartialOrd for $name {
            fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
                Some(self.cmp(other))
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl ToCanonical for $name {
            fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
                out.str(self.as_str())
            }
        }
    };
}

/// The epistemic label of an evidence item or a task state (spec §1.3, §3.2).
///
/// `Ord` follows the spec's declaration order and is used only for canonical sorting,
/// for example evidence by `(checker, class, id)` (§7.11). Aggregation never ranks
/// classes by it (C4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EvidenceClass {
    /// An executed counterexample: the candidate fails a preserved contract and the
    /// baseline passes.
    ReproducedRegression,
    /// An executed counterexample violates the contract, before/after unattributed.
    ReproducedViolation,
    /// Proven under explicit semantics, framework models, and recorded assumptions.
    EstablishedUnderModel,
    /// No counterexample found within the recorded bounds.
    BoundedCheckCompleted,
    /// A modeled path or suspicious pattern that needs stronger confirmation.
    StaticCandidate,
    /// Differs from an inferred or reviewed convention. Advisory: it never enters
    /// aggregation (I11, §7.10).
    ConventionDeviation,
    /// Contradictory results on identical inputs. A task state computed by
    /// [`crate::task::aggregate`], never the class of an item.
    Conflict,
    /// Missing semantics, dynamic call, timeout, skipped file, or exhausted budget.
    Unknown,
}

impl EvidenceClass {
    /// The written name, which is the variant name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReproducedRegression => "ReproducedRegression",
            Self::ReproducedViolation => "ReproducedViolation",
            Self::EstablishedUnderModel => "EstablishedUnderModel",
            Self::BoundedCheckCompleted => "BoundedCheckCompleted",
            Self::StaticCandidate => "StaticCandidate",
            Self::ConventionDeviation => "ConventionDeviation",
            Self::Conflict => "Conflict",
            Self::Unknown => "Unknown",
        }
    }
}

impl fmt::Display for EvidenceClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl ToCanonical for EvidenceClass {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.str(self.as_str())
    }
}

named_label! {
    /// The Phase A assumption catalogue (§6.2). Every `EstablishedUnderModel` item lists
    /// the assumptions it relies on; replay items record what they observed about them.
    pub enum AssumptionId {
        /// Guards, loaders, and sinks behave as their policy rules declare, and calls that
        /// match a policy rule don't mutate their arguments (§7.6).
        GuardSemanticsPerPolicy => "A1-guard-semantics-per-policy",
        /// Property reads have no side effects: no getters, setters, or proxies (§6.3).
        PropertyReadsPure => "A2-property-reads-pure",
        /// The policy names every guard and sink that matters for the entrypoint.
        PolicyCompleteForEntry => "A3-policy-complete-for-entry",
        /// Guard functions are not replaced at run time (§6.3).
        NoGuardMonkeypatching => "A4-no-guard-monkeypatching",
        /// A table the policy declares `reference` is readable by every principal. A read
        /// of it is proven only under this stated assumption, as every model proof holds
        /// only under its stated assumptions (§6.2).
        DeclaredReferenceTable => "A5-declared-reference-table",
        /// A function that reaches a modeled call and that veryn. did not see being created
        /// does not change the values a guard checked.
        GivenFunctionsLeaveCheckedValues => "A7-given-functions-leave-checked-values",
        /// An object passed to an entry point, and every object that can be reached through
        /// it, is not also reachable through a module variable that a called function changes.
        EntryObjectsNotShared => "A8-entry-objects-not-shared",
        /// When the entry function starts, the path the policy declares as `principal_id`
        /// holds the id of the authenticated caller, as a text or number. A row whose
        /// declared owner column equals it, as the database compares, belongs to that
        /// caller, and the caller may do the declared actions on it.
        DeclaredRowOwner => "A9-declared-row-owner",
    }
}

impl AssumptionId {
    /// The assumptions every guard proof relies on, in catalogue order. A guard proof of a
    /// read that joins declared reference tables relies on `DeclaredReferenceTable` too.
    pub const GUARD_PROOF: [AssumptionId; 6] = [
        AssumptionId::GuardSemanticsPerPolicy,
        AssumptionId::PropertyReadsPure,
        AssumptionId::PolicyCompleteForEntry,
        AssumptionId::NoGuardMonkeypatching,
        AssumptionId::GivenFunctionsLeaveCheckedValues,
        AssumptionId::EntryObjectsNotShared,
    ];

    /// The assumptions every owner proof relies on, in catalogue order: a read limited to
    /// the caller's own rows. No guard is involved, so `NoGuardMonkeypatching` is not one.
    pub const OWNER_PROOF: [AssumptionId; 6] = [
        AssumptionId::GuardSemanticsPerPolicy,
        AssumptionId::PropertyReadsPure,
        AssumptionId::PolicyCompleteForEntry,
        AssumptionId::GivenFunctionsLeaveCheckedValues,
        AssumptionId::EntryObjectsNotShared,
        AssumptionId::DeclaredRowOwner,
    ];
}

impl CanonicalKey for AssumptionId {
    fn as_key(&self) -> &str {
        self.as_str()
    }
}

named_label! {
    /// What a replay run observed about one assumption (§7.10).
    pub enum AssumptionCheck {
        /// The run observed the assumption holding.
        Held => "Held",
        /// The run observed the assumption broken.
        Violated => "Violated",
        /// The run could not observe the assumption.
        NotObserved => "NotObserved",
    }
}

named_label! {
    /// A dimension of a bounded search space or of a reproducing run (§7.10). Work
    /// budgets are never bound dimensions: they limit effort and claim no coverage.
    pub enum BoundDim {
        /// Steps per run.
        MaxSteps => "max_steps",
        /// Interleavings explored.
        MaxInterleavings => "max_interleavings",
        /// Call depth.
        CallDepth => "call_depth",
        /// Input size.
        InputSize => "input_size",
    }
}

impl CanonicalKey for BoundDim {
    fn as_key(&self) -> &str {
        self.as_str()
    }
}

/// Integer bounds per dimension: the space a bounded check claims to cover, or the size
/// of a reproducing run (§7.10). Integers only.
pub type Bounds = BTreeMap<BoundDim, u64>;

named_label! {
    /// Why an obligation, item, or claim is `Unknown` (§6.3, §7.6, §7.7, §7.13).
    /// None of these is ever a pass (I9).
    pub enum UnknownCause {
        /// A count-based work budget ran out (I10).
        BudgetExceeded => "BudgetExceeded",
        /// The rule needs a context predicate, unsupported in Phase A (§7.5).
        ContextUnsupported => "ContextUnsupported",
        /// The byte pre-scan or the semantic nesting cap was exceeded (§7.13).
        DepthCap => "DepthCap",
        /// A dynamic or computed call reaches the principal or a resource (§7.6).
        DynamicCall => "DynamicCall",
        /// The frontend panicked on this file (I12).
        FrontendPanic => "FrontendPanic",
        /// A guard call carries a literal action that differs from the obligation's action (§7.5).
        GuardActionMismatch => "GuardActionMismatch",
        /// The sink is outside an entrypoint function, before A12 (§6.3).
        InterproceduralNotSupported => "InterproceduralNotSupported",
        /// Only the MUST join collapse lost the fact; no path is definitely missing it (§7.6).
        JoinApproximation => "JoinApproximation",
        /// A non-pure `[[non_guard]]` call may mutate a guarded value (§7.6).
        MayMutation => "MayMutation",
        /// An opaque call reaches the principal or a resource (§7.6).
        OpaqueCall => "OpaqueCall",
        /// The file has parse diagnostics or a fatal parse error (§6.3).
        ParseError => "ParseError",
        /// A promise chain beyond direct `await` (A10b).
        PromiseChain => "PromiseChain",
        /// The obligation involves a file that capture skipped (spec §3.2, §7.13).
        SkippedFile => "SkippedFile",
        /// A wall-clock timeout in a Deep-stage job (I10, D2).
        Timeout => "Timeout",
        /// The sink's resource can't be bound to a value (§7.7).
        UnboundResource => "UnboundResource",
        /// An entrypoint decorator the policy doesn't model (§6.3).
        UnmodeledDecorator => "UnmodeledDecorator",
        /// The SQL text isn't a literal (§7.7).
        UnresolvedSql => "UnresolvedSql",
        /// A construct the lowering doesn't support reaches the obligation (§6.3).
        UnsupportedConstruct => "UnsupportedConstruct",
        /// Module resolution the snapshot-bounded resolver doesn't support (A11).
        UnsupportedResolution => "UnsupportedResolution",
        /// SQL the extractor doesn't support (§7.7).
        UnsupportedSql => "UnsupportedSql",
    }
}

/// Identity and version of the checker that produced an item. Written `"name/version"`.
///
/// Deliberately not a [`CanonicalKey`]: its derived order compares versions numerically,
/// which differs from the byte order of the written text.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CheckerId {
    name: String,
    version: u32,
}

/// Why a checker name was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CheckerIdError {
    /// The name is empty.
    #[error("checker name is empty")]
    EmptyName,
    /// The name contains `/`, which separates the name from the version.
    #[error("checker name contains '/'")]
    Slash,
}

impl CheckerId {
    /// Builds a checker id, for example `perm-dataflow` version 0.
    pub fn new(name: impl Into<String>, version: u32) -> Result<Self, CheckerIdError> {
        let name = name.into();
        if name.is_empty() {
            return Err(CheckerIdError::EmptyName);
        }
        if name.contains('/') {
            return Err(CheckerIdError::Slash);
        }
        Ok(Self { name, version })
    }

    /// The checker name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The checker version.
    pub fn version(&self) -> u32 {
        self.version
    }
}

impl fmt::Display for CheckerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.name, self.version)
    }
}

impl ToCanonical for CheckerId {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.str(&self.to_string())
    }
}

/// A source location: 1-based line, 1-based column counted in UTF-8 bytes (§7.11).
/// Written `"path:line:col"`. Orders by path, then line, then column.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Location {
    path: RepoPath,
    line: NonZeroU32,
    column: NonZeroU32,
}

impl Location {
    /// Builds a location.
    pub fn new(path: RepoPath, line: NonZeroU32, column: NonZeroU32) -> Self {
        Self { path, line, column }
    }

    /// The file.
    pub fn path(&self) -> &RepoPath {
        &self.path
    }

    /// The 1-based line.
    pub fn line(&self) -> NonZeroU32 {
        self.line
    }

    /// The 1-based column in UTF-8 bytes.
    pub fn column(&self) -> NonZeroU32 {
        self.column
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.path, self.line, self.column)
    }
}

impl ToCanonical for Location {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.str(&self.to_string())
    }
}

/// One element of a claim's scope (§7.10): a function, or a single site. Finer elements
/// (branch outcomes, input ranges) are open for D2/D5. Orders functions before sites.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ScopeElement {
    /// A whole function.
    Function(SemanticKey),
    /// One call site.
    Site(SiteKey),
}

impl ToCanonical for ScopeElement {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|members| match self {
            Self::Function(key) => members.field("Function", key),
            Self::Site(site) => members.field("Site", site),
        })
    }
}

/// The scope of one item's claim (§7.10), not a function's coverage (§7.12).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CoverageStatus {
    /// The item claims every path of the slice.
    Complete,
    /// The item claims everything in the slice except `excluded`, which is never empty.
    Partial {
        /// What the claim leaves out.
        excluded: BTreeSet<ScopeElement>,
        /// Why it was left out.
        reasons: BTreeSet<UnknownCause>,
    },
    /// The item claims nothing.
    None,
}

impl ToCanonical for CoverageStatus {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        match self {
            Self::Complete => out.str("Complete"),
            Self::None => out.str("None"),
            Self::Partial { excluded, reasons } => out.object(|members| {
                members.field("Partial", &PartialScope { excluded, reasons });
            }),
        }
    }
}

/// The written body of [`CoverageStatus::Partial`].
struct PartialScope<'a> {
    excluded: &'a BTreeSet<ScopeElement>,
    reasons: &'a BTreeSet<UnknownCause>,
}

impl ToCanonical for PartialScope<'_> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        let Self { excluded, reasons } = self;
        out.object(|members| {
            members.field("excluded", *excluded);
            members.field("reasons", *reasons);
        })
    }
}

/// A guard derivation that a proof relies on (§7.6), as cited by evidence. The fact is
/// its display form, for example `ServiceWrite(user#0,ws#0)`. Value labels are display
/// text within this record only (I3).
///
/// Provisional: A6b produces these and CP1 prints them; the shape may change before the
/// schema freezes at M1. Orders by location first, so a set prints in location order.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FactOrigin {
    /// Where the guard call is.
    pub at: Location,
    /// The guard site.
    pub site: SiteKey,
    /// The established fact, in display form.
    pub fact: String,
}

crate::canonical_struct!(FactOrigin { at, site, fact });

/// A fact at the sink that matches the requirement's predicate, action, and principal but
/// names another resource (§7.7). `covers` is that resource's display label.
///
/// Provisional, like [`FactOrigin`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NearMiss {
    /// Where the covering guard call is.
    pub at: Location,
    /// The covering guard site.
    pub guard: SiteKey,
    /// The resource the guard covered, in display form.
    pub covers: String,
}

crate::canonical_struct!(NearMiss { at, guard, covers });

/// One located step of a path witness.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct WitnessStep {
    /// Where the step happens.
    pub at: Location,
    /// What happens there: a branch decision, a kill, or a missing guard.
    pub note: String,
}

crate::canonical_struct!(WitnessStep { at, note });

/// A path from entry to the sink on which the required fact is definitely missing
/// (§7.6), in path order.
///
/// Provisional, like [`FactOrigin`]: A6b refines the step kinds.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PathWitness {
    /// The steps, from entry to the sink.
    pub steps: Vec<WitnessStep>,
}

crate::canonical_struct!(PathWitness { steps });

/// The content of an evidence item, everything except its id (§7.10).
///
/// Plain data. [`EvidenceItem::new`] checks the invariants and derives the id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EvidenceBody {
    /// The obligation this item is about.
    pub obligation: ObligationId,
    /// The item's class. Never [`EvidenceClass::Conflict`].
    pub class: EvidenceClass,
    /// The checker that produced it.
    pub checker: CheckerId,
    /// The inputs it was computed from. Items whose digest differs from the current
    /// inputs are stale and don't count.
    pub inputs_digest: ContentDigest,
    /// What the verdict relies on (proofs and bounded checks).
    pub assumptions: BTreeSet<AssumptionId>,
    /// What a replay run observed about the assumption catalogue.
    pub assumption_checks: BTreeMap<AssumptionId, AssumptionCheck>,
    /// The search space a bounded check claims to cover. Never set on
    /// `EstablishedUnderModel`, and never holds work budgets.
    pub bounds: Option<Bounds>,
    /// For reproduced items, the size of the reproducing run.
    pub witness_extent: Option<Bounds>,
    /// For reproduced items, every function the run entered and every site it executed.
    pub witness_trace: Option<BTreeSet<ScopeElement>>,
    /// The scope of this item's claim.
    pub coverage: CoverageStatus,
    /// The guard derivations a proof relies on.
    pub fact_origins: BTreeSet<FactOrigin>,
    /// A path on which the required fact is definitely missing.
    pub path_witness: Option<PathWitness>,
    /// Facts that cover the right predicate but another resource.
    pub near_misses: BTreeSet<NearMiss>,
    /// Why the item is `Unknown`. Never empty when the class is `Unknown`.
    pub unknown_causes: BTreeSet<UnknownCause>,
}

impl EvidenceBody {
    /// Writes the body's members, in canonical order, into an open object. Destructures
    /// without `..`, so a new field that isn't written is a compile error.
    fn write_members(&self, members: &mut ObjectWriter<'_>) {
        let Self {
            obligation,
            class,
            checker,
            inputs_digest,
            assumptions,
            assumption_checks,
            bounds,
            witness_extent,
            witness_trace,
            coverage,
            fact_origins,
            path_witness,
            near_misses,
            unknown_causes,
        } = self;
        members.field("obligation", obligation);
        members.field("class", class);
        members.field("checker", checker);
        members.field("inputs_digest", inputs_digest);
        members.field("assumptions", assumptions);
        members.field("assumption_checks", assumption_checks);
        members.field("bounds", bounds);
        members.field("witness_extent", witness_extent);
        members.field("witness_trace", witness_trace);
        members.field("coverage", coverage);
        members.field("fact_origins", fact_origins);
        members.field("path_witness", path_witness);
        members.field("near_misses", near_misses);
        members.field("unknown_causes", unknown_causes);
    }
}

impl ToCanonical for EvidenceBody {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|members| self.write_members(members))
    }
}

/// Why an evidence body was rejected. Checks run in declaration order and the first
/// failure is reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum EvidenceItemError {
    /// `Conflict` is a task state computed by aggregation, never an item's class.
    #[error("an evidence item cannot have class Conflict")]
    ConflictClass,
    /// An `Unknown` item must say why.
    #[error("an Unknown evidence item has no unknown cause")]
    UnknownWithoutCause,
    /// `EstablishedUnderModel` claims every path and carries no bounds (§7.10).
    #[error("an EstablishedUnderModel item carries bounds")]
    EstablishedWithBounds,
    /// A partial claim must name what it leaves out (§7.10).
    #[error("a Partial coverage excludes nothing")]
    EmptyPartialScope,
}

/// One checker's typed result for one obligation, with its derived id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EvidenceItem {
    id: EvidenceId,
    body: EvidenceBody,
}

impl EvidenceItem {
    /// Checks the body's invariants and derives `id = EvidenceId::derive(&body)`.
    pub fn new(body: EvidenceBody) -> Result<Self, EvidenceItemError> {
        if body.class == EvidenceClass::Conflict {
            return Err(EvidenceItemError::ConflictClass);
        }
        if body.class == EvidenceClass::Unknown && body.unknown_causes.is_empty() {
            return Err(EvidenceItemError::UnknownWithoutCause);
        }
        if body.class == EvidenceClass::EstablishedUnderModel && body.bounds.is_some() {
            return Err(EvidenceItemError::EstablishedWithBounds);
        }
        if let CoverageStatus::Partial { excluded, .. } = &body.coverage
            && excluded.is_empty()
        {
            return Err(EvidenceItemError::EmptyPartialScope);
        }
        Ok(Self {
            id: EvidenceId::derive(&body),
            body,
        })
    }

    /// The item's id.
    pub fn id(&self) -> EvidenceId {
        self.id
    }

    /// The item's content.
    pub fn body(&self) -> &EvidenceBody {
        &self.body
    }
}

/// Written flat: `"id"` first, then the body's members, so the id is exactly the digest
/// of the written item without its `"id"` member.
impl ToCanonical for EvidenceItem {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        let Self { id, body } = self;
        out.object(|members| {
            members.field("id", id);
            body.write_members(members);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canon::to_compact_string;
    use crate::id::SiteKind;
    use crate::test_support::evidence_fixtures::{
        audit_record, body, checker, key, obligation_a, obligation_b, other_inputs, rename_join,
        repo_path, save_workspace_site,
    };

    fn nz(n: u32) -> NonZeroU32 {
        NonZeroU32::new(n).unwrap()
    }

    fn quoted(text: &str) -> String {
        format!("\"{text}\"")
    }

    // ---- labels --------------------------------------------------------------------

    #[test]
    fn assumption_ids_use_the_documented_spelling() {
        let names: Vec<&str> = AssumptionId::ALL.iter().map(|a| a.as_str()).collect();
        assert_eq!(
            names,
            [
                "A1-guard-semantics-per-policy",
                "A2-property-reads-pure",
                "A3-policy-complete-for-entry",
                "A4-no-guard-monkeypatching",
                "A5-declared-reference-table",
                "A7-given-functions-leave-checked-values",
                "A8-entry-objects-not-shared",
                "A9-declared-row-owner",
            ]
        );
        for a in AssumptionId::ALL {
            assert_eq!(to_compact_string(a), quoted(a.as_str()));
            assert_eq!(a.to_string(), a.as_str());
        }
    }

    /// Written out, so that an assumption left out of the set fails here.
    #[test]
    fn guard_proofs_rely_on_six_assumptions() {
        assert_eq!(
            AssumptionId::GUARD_PROOF.map(|a| a.as_str()),
            [
                "A1-guard-semantics-per-policy",
                "A2-property-reads-pure",
                "A3-policy-complete-for-entry",
                "A4-no-guard-monkeypatching",
                "A7-given-functions-leave-checked-values",
                "A8-entry-objects-not-shared",
            ]
        );
    }

    /// Written out, so that an assumption left out of the set fails here.
    #[test]
    fn owner_proofs_rely_on_six_assumptions() {
        assert_eq!(
            AssumptionId::OWNER_PROOF.map(|a| a.as_str()),
            [
                "A1-guard-semantics-per-policy",
                "A2-property-reads-pure",
                "A3-policy-complete-for-entry",
                "A7-given-functions-leave-checked-values",
                "A8-entry-objects-not-shared",
                "A9-declared-row-owner",
            ]
        );
    }

    #[test]
    fn bound_dims_and_checks_use_the_documented_spelling() {
        let dims: Vec<&str> = BoundDim::ALL.iter().map(|d| d.as_str()).collect();
        assert_eq!(
            dims,
            ["max_steps", "max_interleavings", "call_depth", "input_size"]
        );
        let checks: Vec<&str> = AssumptionCheck::ALL.iter().map(|c| c.as_str()).collect();
        assert_eq!(checks, ["Held", "Violated", "NotObserved"]);
        for d in BoundDim::ALL {
            assert_eq!(to_compact_string(d), quoted(d.as_str()));
        }
        for c in AssumptionCheck::ALL {
            assert_eq!(to_compact_string(c), quoted(c.as_str()));
        }
    }

    #[test]
    fn unknown_causes_are_written_by_variant_name() {
        assert_eq!(UnknownCause::ALL.len(), 20);
        for cause in UnknownCause::ALL {
            assert_eq!(to_compact_string(cause), quoted(&format!("{cause:?}")));
        }
        // The two causes A3 must provide for §7.6.
        assert_eq!(
            UnknownCause::JoinApproximation.as_str(),
            "JoinApproximation"
        );
        assert_eq!(UnknownCause::MayMutation.as_str(), "MayMutation");
    }

    /// The `CanonicalKey` contract for `AssumptionId` and `BoundDim` (key order equals
    /// byte order of the written key, keys are distinct), and the same order for every
    /// label enum, so sets and maps of labels print sorted by name.
    #[test]
    fn label_names_are_distinct_and_order_follows_them() {
        fn check<T: Copy + Ord + fmt::Debug>(all: &[T], name: fn(T) -> &'static str) {
            let mut seen = BTreeSet::new();
            for &a in all {
                assert!(seen.insert(name(a)), "duplicate name {}", name(a));
                for &b in all {
                    assert_eq!(a.cmp(&b), name(a).cmp(name(b)), "{a:?} vs {b:?}");
                }
            }
        }
        check(AssumptionId::ALL, AssumptionId::as_str);
        check(BoundDim::ALL, BoundDim::as_str);
        check(UnknownCause::ALL, UnknownCause::as_str);
        check(AssumptionCheck::ALL, AssumptionCheck::as_str);
        for a in AssumptionId::ALL {
            assert_eq!(a.as_key(), a.as_str());
        }
        for d in BoundDim::ALL {
            assert_eq!(d.as_key(), d.as_str());
        }
    }

    #[test]
    fn label_maps_print_sorted_by_name() {
        let bounds: Bounds = [
            (BoundDim::MaxSteps, 3),
            (BoundDim::CallDepth, 1),
            (BoundDim::MaxInterleavings, 2),
        ]
        .into_iter()
        .collect();
        assert_eq!(
            to_compact_string(&bounds),
            r#"{"call_depth":1,"max_interleavings":2,"max_steps":3}"#
        );
    }

    #[test]
    fn evidence_classes_are_written_by_variant_name() {
        let expected = [
            (EvidenceClass::ReproducedRegression, "ReproducedRegression"),
            (EvidenceClass::ReproducedViolation, "ReproducedViolation"),
            (
                EvidenceClass::EstablishedUnderModel,
                "EstablishedUnderModel",
            ),
            (
                EvidenceClass::BoundedCheckCompleted,
                "BoundedCheckCompleted",
            ),
            (EvidenceClass::StaticCandidate, "StaticCandidate"),
            (EvidenceClass::ConventionDeviation, "ConventionDeviation"),
            (EvidenceClass::Conflict, "Conflict"),
            (EvidenceClass::Unknown, "Unknown"),
        ];
        for (class, name) in expected {
            assert_eq!(to_compact_string(&class), quoted(name));
            assert_eq!(class.to_string(), name);
        }
    }

    // ---- checker, location, coverage -------------------------------------------------

    #[test]
    fn checker_id_is_written_name_slash_version() {
        let id = CheckerId::new("perm-dataflow", 0).unwrap();
        assert_eq!(id.to_string(), "perm-dataflow/0");
        assert_eq!(to_compact_string(&id), quoted("perm-dataflow/0"));
        assert_eq!((id.name(), id.version()), ("perm-dataflow", 0));
    }

    #[test]
    fn checker_id_rejects_empty_names_and_slashes() {
        assert_eq!(CheckerId::new("", 0), Err(CheckerIdError::EmptyName));
        assert_eq!(CheckerId::new("a/b", 0), Err(CheckerIdError::Slash));
        assert_eq!(CheckerId::new("/", 3), Err(CheckerIdError::Slash));
    }

    #[test]
    fn location_is_written_path_line_column() {
        let at = Location::new(repo_path("src/workspace.ts"), nz(8), nz(9));
        assert_eq!(at.to_string(), "src/workspace.ts:8:9");
        assert_eq!(to_compact_string(&at), quoted("src/workspace.ts:8:9"));
    }

    #[test]
    fn coverage_without_scope_is_written_as_its_name() {
        assert_eq!(
            to_compact_string(&CoverageStatus::Complete),
            quoted("Complete")
        );
        assert_eq!(to_compact_string(&CoverageStatus::None), quoted("None"));
    }

    // ---- the evidence item -------------------------------------------------------------

    /// Written by hand in the independent probe (no veryn code); see §19, A3.
    const GOLDEN_BODY: &str = r#"{"obligation":"b3:61380940a93469775b00967c96fbfcb803302aee84f09a7d72aaa2e94a7acd83","class":"BoundedCheckCompleted","checker":"bounded/1","inputs_digest":"b3:857e661e21a57934f51c72e78dce710adaa681f8548fe99c68a200061f0fc7e6","assumptions":["A1-guard-semantics-per-policy","A2-property-reads-pure"],"assumption_checks":{"A1-guard-semantics-per-policy":"Held","A2-property-reads-pure":"NotObserved"},"bounds":{"call_depth":1,"max_steps":3},"witness_extent":{"input_size":2},"witness_trace":[{"Function":{"repo_path":"src/workspace.ts","qualified_symbol":"renameJoin","disambiguator":0}},{"Site":{"function":{"repo_path":"src/workspace.ts","qualified_symbol":"renameJoin","disambiguator":0},"kind":"sink","callee_hint":"saveWorkspace","ordinal":0}}],"coverage":{"Partial":{"excluded":[{"Function":{"repo_path":"src/audit.ts","qualified_symbol":"record","disambiguator":0}}],"reasons":["DynamicCall","OpaqueCall"]}},"fact_origins":[{"at":"src/workspace.ts:8:11","site":{"function":{"repo_path":"src/workspace.ts","qualified_symbol":"renameJoin","disambiguator":0},"kind":"guard","callee_hint":"requireServiceWrite","ordinal":0},"fact":"ServiceWrite(user#0,ws#0)"}],"path_witness":{"steps":[{"at":"src/workspace.ts:7:5","note":"else"}]},"near_misses":[{"at":"src/workspace.ts:19:9","guard":{"function":{"repo_path":"src/workspace.ts","qualified_symbol":"renameWrongResource","disambiguator":0},"kind":"guard","callee_hint":"requireWorkspaceAdmin","ordinal":0},"covers":"ws#0"}],"unknown_causes":[]}"#;

    /// `derive_key("veryn 2026-12 evidence v0", GOLDEN_BODY)`, from the same probe.
    const GOLDEN_ID: &str = "b3:ca1b767db841a724f5c300a28d906616781b88a3c03970144b0dd82dcf24bfed";

    /// Every field populated, in the shape the probe's hand-written text describes.
    fn golden_body() -> EvidenceBody {
        let rename_join_key = key("src/workspace.ts", "renameJoin");
        let wrong_key = key("src/workspace.ts", "renameWrongResource");
        let at = |line, column| Location::new(repo_path("src/workspace.ts"), nz(line), nz(column));
        EvidenceBody {
            obligation: obligation_a(),
            class: EvidenceClass::BoundedCheckCompleted,
            checker: CheckerId::new("bounded", 1).unwrap(),
            inputs_digest: crate::test_support::evidence_fixtures::current_inputs(),
            assumptions: [
                AssumptionId::PropertyReadsPure,
                AssumptionId::GuardSemanticsPerPolicy,
            ]
            .into_iter()
            .collect(),
            assumption_checks: [
                (
                    AssumptionId::PropertyReadsPure,
                    AssumptionCheck::NotObserved,
                ),
                (AssumptionId::GuardSemanticsPerPolicy, AssumptionCheck::Held),
            ]
            .into_iter()
            .collect(),
            bounds: Some(
                [(BoundDim::MaxSteps, 3), (BoundDim::CallDepth, 1)]
                    .into_iter()
                    .collect(),
            ),
            witness_extent: Some([(BoundDim::InputSize, 2)].into_iter().collect()),
            witness_trace: Some([save_workspace_site(), rename_join()].into_iter().collect()),
            coverage: CoverageStatus::Partial {
                excluded: [audit_record()].into_iter().collect(),
                reasons: [UnknownCause::OpaqueCall, UnknownCause::DynamicCall]
                    .into_iter()
                    .collect(),
            },
            fact_origins: [FactOrigin {
                at: at(8, 11),
                site: SiteKey::new(rename_join_key, SiteKind::Guard, "requireServiceWrite", 0),
                fact: "ServiceWrite(user#0,ws#0)".to_owned(),
            }]
            .into_iter()
            .collect(),
            path_witness: Some(PathWitness {
                steps: vec![WitnessStep {
                    at: at(7, 5),
                    note: "else".to_owned(),
                }],
            }),
            near_misses: [NearMiss {
                at: at(19, 9),
                guard: SiteKey::new(wrong_key, SiteKind::Guard, "requireWorkspaceAdmin", 0),
                covers: "ws#0".to_owned(),
            }]
            .into_iter()
            .collect(),
            unknown_causes: BTreeSet::new(),
        }
    }

    #[test]
    fn body_has_the_documented_canonical_form() {
        let text = to_compact_string(&golden_body());
        assert_eq!(text, GOLDEN_BODY);
        assert!(serde_json::from_str::<serde_json::Value>(&text).is_ok());
    }

    #[test]
    fn evidence_id_matches_the_independent_golden() {
        let item = EvidenceItem::new(golden_body()).unwrap();
        assert_eq!(item.id().to_string(), GOLDEN_ID);
        assert_eq!(item.id(), EvidenceId::derive(item.body()));
    }

    /// The written item is `{"id":…,` followed by the written body without its `{`, so
    /// the id is exactly the digest of the item without its id.
    #[test]
    fn written_item_is_the_id_followed_by_the_body() {
        let mut unknown = body(EvidenceClass::Unknown);
        unknown.unknown_causes.insert(UnknownCause::DynamicCall);
        for b in [
            golden_body(),
            body(EvidenceClass::EstablishedUnderModel),
            unknown,
        ] {
            let item = EvidenceItem::new(b.clone()).unwrap();
            let body_text = to_compact_string(&b);
            let expected = format!("{{\"id\":\"{}\",{}", item.id(), &body_text[1..]);
            assert_eq!(to_compact_string(&item), expected);
            assert_eq!(item.id(), EvidenceId::derive(&b));
        }
        assert_eq!(
            to_compact_string(&EvidenceItem::new(golden_body()).unwrap()),
            format!("{{\"id\":\"{GOLDEN_ID}\",{}", &GOLDEN_BODY[1..])
        );
    }

    /// Changing any one field changes the id.
    #[test]
    fn evidence_id_changes_when_any_field_changes() {
        let base = golden_body();
        let at = Location::new(repo_path("src/workspace.ts"), nz(1), nz(1));
        let mut variants: Vec<(&str, EvidenceBody)> = Vec::new();
        let mut push = |name, edit: &dyn Fn(&mut EvidenceBody)| {
            let mut b = base.clone();
            edit(&mut b);
            variants.push((name, b));
        };
        push("obligation", &|b| b.obligation = obligation_b());
        push("class", &|b| b.class = EvidenceClass::StaticCandidate);
        push("checker", &|b| b.checker = checker("bounded"));
        push("inputs_digest", &|b| b.inputs_digest = other_inputs());
        push("assumptions", &|b| {
            b.assumptions.insert(AssumptionId::NoGuardMonkeypatching);
        });
        push("assumption_checks", &|b| {
            b.assumption_checks
                .insert(AssumptionId::PropertyReadsPure, AssumptionCheck::Violated);
        });
        push("bounds", &|b| b.bounds = None);
        push("witness_extent", &|b| b.witness_extent = None);
        push("witness_trace", &|b| b.witness_trace = None);
        push("coverage", &|b| b.coverage = CoverageStatus::Complete);
        push("fact_origins", &|b| b.fact_origins.clear());
        push("path_witness", &|b| b.path_witness = None);
        push("near_misses", &|b| {
            b.near_misses.insert(NearMiss {
                at: at.clone(),
                guard: SiteKey::new(key("src/a.ts", "f"), SiteKind::Guard, "g", 0),
                covers: "x#0".to_owned(),
            });
        });
        push("unknown_causes", &|b| {
            b.unknown_causes.insert(UnknownCause::Timeout);
        });
        assert_eq!(variants.len(), 14);
        let mut seen = BTreeSet::new();
        seen.insert(EvidenceItem::new(base).unwrap().id());
        for (name, b) in variants {
            let id = EvidenceItem::new(b).unwrap().id();
            assert!(seen.insert(id), "changing {name} did not change the id");
        }
    }

    // ---- item invariants ---------------------------------------------------------------

    #[test]
    fn items_never_carry_the_conflict_class() {
        assert_eq!(
            EvidenceItem::new(body(EvidenceClass::Conflict)),
            Err(EvidenceItemError::ConflictClass)
        );
    }

    #[test]
    fn unknown_items_must_name_a_cause() {
        assert_eq!(
            EvidenceItem::new(body(EvidenceClass::Unknown)),
            Err(EvidenceItemError::UnknownWithoutCause)
        );
        let mut ok = body(EvidenceClass::Unknown);
        ok.unknown_causes.insert(UnknownCause::OpaqueCall);
        assert!(EvidenceItem::new(ok).is_ok());
    }

    #[test]
    fn established_items_carry_no_bounds() {
        for bounds in [
            Bounds::new(),
            [(BoundDim::MaxSteps, 3)].into_iter().collect(),
        ] {
            let mut b = body(EvidenceClass::EstablishedUnderModel);
            b.bounds = Some(bounds);
            assert_eq!(
                EvidenceItem::new(b),
                Err(EvidenceItemError::EstablishedWithBounds)
            );
        }
        let mut bounded = body(EvidenceClass::BoundedCheckCompleted);
        bounded.bounds = Some([(BoundDim::MaxSteps, 3)].into_iter().collect());
        assert!(EvidenceItem::new(bounded).is_ok());
        assert!(EvidenceItem::new(body(EvidenceClass::EstablishedUnderModel)).is_ok());
    }

    #[test]
    fn partial_coverage_must_name_what_it_excludes() {
        let mut b = body(EvidenceClass::BoundedCheckCompleted);
        b.coverage = CoverageStatus::Partial {
            excluded: BTreeSet::new(),
            reasons: [UnknownCause::OpaqueCall].into_iter().collect(),
        };
        assert_eq!(
            EvidenceItem::new(b),
            Err(EvidenceItemError::EmptyPartialScope)
        );
        let mut ok = body(EvidenceClass::BoundedCheckCompleted);
        ok.coverage = CoverageStatus::Partial {
            excluded: [audit_record()].into_iter().collect(),
            reasons: BTreeSet::new(),
        };
        assert!(EvidenceItem::new(ok).is_ok());
    }

    #[test]
    fn item_checks_run_in_declaration_order() {
        let mut b = body(EvidenceClass::Conflict);
        b.coverage = CoverageStatus::Partial {
            excluded: BTreeSet::new(),
            reasons: BTreeSet::new(),
        };
        assert_eq!(EvidenceItem::new(b), Err(EvidenceItemError::ConflictClass));
        let mut b = body(EvidenceClass::EstablishedUnderModel);
        b.bounds = Some(Bounds::new());
        b.coverage = CoverageStatus::Partial {
            excluded: BTreeSet::new(),
            reasons: BTreeSet::new(),
        };
        assert_eq!(
            EvidenceItem::new(b),
            Err(EvidenceItemError::EstablishedWithBounds)
        );
    }
}
