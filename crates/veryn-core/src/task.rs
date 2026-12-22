//! Task states and evidence aggregation (IMPLEMENTATION_PLAN.md §7.10; conflicts C3, C4).
//!
//! [`aggregate`] turns one obligation's evidence log into a [`TaskState`] by an explicit
//! table, never by ranking classes. Its result never depends on the order of its input.
//! Nothing here turns `Unknown`, `Unresolved`, or `Conflict` into a pass (I9).
//!
//! The table, applied in order to the items computed from the current inputs:
//! 1. A contradicting pair (proof `EstablishedUnderModel`/`BoundedCheckCompleted` against
//!    reproduction `ReproducedRegression`/`ReproducedViolation`) that no recorded
//!    difference explains gives `Conflict`.
//! 2. Otherwise a reproduction resolves the task (`ReproducedRegression` first).
//! 3. Otherwise `StaticCandidate` > `BoundedCheckCompleted` > `EstablishedUnderModel`, so
//!    a finding is never hidden behind a proof.
//! 4. Otherwise, with only `Unknown` items, the union of their causes.
//! 5. Otherwise `Unresolved`.

mod obligation;
pub use obligation::{Obligation, Requirement, StableRequirement, VerificationTask};

use std::collections::{BTreeMap, BTreeSet};

use crate::canon::{ToCanonical, ValueWriter, Written};
use crate::evidence::{
    AssumptionCheck, AssumptionId, BoundDim, CoverageStatus, EvidenceBody, EvidenceClass,
    EvidenceItem, ScopeElement, UnknownCause,
};
use crate::id::{ContentDigest, EvidenceId, ObligationId};

/// The classes that can resolve a task (C3). `Conflict` and `Unknown` are separate task
/// states, and `ConventionDeviation` is advisory, so none of them is here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ResolvedClass {
    /// See [`EvidenceClass::ReproducedRegression`].
    ReproducedRegression,
    /// See [`EvidenceClass::ReproducedViolation`].
    ReproducedViolation,
    /// See [`EvidenceClass::EstablishedUnderModel`].
    EstablishedUnderModel,
    /// See [`EvidenceClass::BoundedCheckCompleted`].
    BoundedCheckCompleted,
    /// See [`EvidenceClass::StaticCandidate`].
    StaticCandidate,
}

impl ResolvedClass {
    /// The resolving class for `class`, or `None` for `ConventionDeviation`, `Conflict`,
    /// and `Unknown`.
    pub fn from_class(class: EvidenceClass) -> Option<Self> {
        match class {
            EvidenceClass::ReproducedRegression => Some(Self::ReproducedRegression),
            EvidenceClass::ReproducedViolation => Some(Self::ReproducedViolation),
            EvidenceClass::EstablishedUnderModel => Some(Self::EstablishedUnderModel),
            EvidenceClass::BoundedCheckCompleted => Some(Self::BoundedCheckCompleted),
            EvidenceClass::StaticCandidate => Some(Self::StaticCandidate),
            EvidenceClass::ConventionDeviation
            | EvidenceClass::Conflict
            | EvidenceClass::Unknown => None,
        }
    }
}

impl From<ResolvedClass> for EvidenceClass {
    fn from(class: ResolvedClass) -> Self {
        match class {
            ResolvedClass::ReproducedRegression => Self::ReproducedRegression,
            ResolvedClass::ReproducedViolation => Self::ReproducedViolation,
            ResolvedClass::EstablishedUnderModel => Self::EstablishedUnderModel,
            ResolvedClass::BoundedCheckCompleted => Self::BoundedCheckCompleted,
            ResolvedClass::StaticCandidate => Self::StaticCandidate,
        }
    }
}

/// Written as the corresponding [`EvidenceClass`] name.
impl ToCanonical for ResolvedClass {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.str(EvidenceClass::from(*self).as_str())
    }
}

/// The state of a verification task (spec §3.2, C3).
///
/// Written externally tagged, as in the §6.2 report example:
/// `{"Resolved":"EstablishedUnderModel"}`, `"Unresolved"`, `{"Conflict":[ids]}`,
/// `{"Unknown":[causes]}`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TaskState {
    /// Resolved by evidence of this class. Policy decides whether it is sufficient (C).
    Resolved(ResolvedClass),
    /// No counting evidence yet.
    Unresolved,
    /// Contradicting evidence that no recorded difference explains: the sorted ids of
    /// every item in an unexplained pair. Escalates.
    Conflict(Vec<EvidenceId>),
    /// Only `Unknown` evidence: the sorted union of its causes.
    Unknown(Vec<UnknownCause>),
}

impl TaskState {
    /// The class this state is labeled with, or `None` for `Unresolved`.
    pub fn class(&self) -> Option<EvidenceClass> {
        match self {
            Self::Resolved(class) => Some((*class).into()),
            Self::Unresolved => None,
            Self::Conflict(_) => Some(EvidenceClass::Conflict),
            Self::Unknown(_) => Some(EvidenceClass::Unknown),
        }
    }
}

impl ToCanonical for TaskState {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        match self {
            Self::Resolved(class) => out.object(|members| members.field("Resolved", class)),
            Self::Unresolved => out.str("Unresolved"),
            Self::Conflict(ids) => out.object(|members| members.field("Conflict", ids)),
            Self::Unknown(causes) => out.object(|members| members.field("Unknown", causes)),
        }
    }
}

/// A recorded difference that explains why a proof and a reproduction disagree (§7.10).
/// Each one means the proof never claimed the reproduced case.
///
/// Written externally tagged: `{"OutsideProofScope":{"touched":[..]}}`,
/// `{"AssumptionViolated":"A2-property-reads-pure"}`,
/// `{"OutsideBounds":{"dim":"max_steps","bound":3,"extent":4}}`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Explanation {
    /// The run went through elements the proof's scope excludes: the sorted
    /// intersection of the run's trace with the excluded set, or the whole trace when
    /// the proof claims nothing.
    OutsideProofScope {
        /// The elements outside the proof's scope that the run touched.
        touched: Vec<ScopeElement>,
    },
    /// The run broke an assumption the proof relies on.
    AssumptionViolated(AssumptionId),
    /// The run is larger than the bounded search in one dimension.
    OutsideBounds {
        /// The dimension.
        dim: BoundDim,
        /// The proof's bound.
        bound: u64,
        /// The run's extent.
        extent: u64,
    },
}

impl ToCanonical for Explanation {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        match self {
            Self::OutsideProofScope { touched } => out.object(|members| {
                members.field("OutsideProofScope", &Touched { touched });
            }),
            Self::AssumptionViolated(assumption) => {
                out.object(|members| members.field("AssumptionViolated", assumption))
            }
            Self::OutsideBounds { dim, bound, extent } => out.object(|members| {
                members.field("OutsideBounds", &Exceeded { dim, bound, extent });
            }),
        }
    }
}

/// The written body of [`Explanation::OutsideProofScope`].
struct Touched<'a> {
    touched: &'a [ScopeElement],
}

impl ToCanonical for Touched<'_> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        let Self { touched } = self;
        out.object(|members| members.field("touched", *touched))
    }
}

/// The written body of [`Explanation::OutsideBounds`].
struct Exceeded<'a> {
    dim: &'a BoundDim,
    bound: &'a u64,
    extent: &'a u64,
}

impl ToCanonical for Exceeded<'_> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        let Self { dim, bound, extent } = self;
        out.object(|members| {
            members.field("dim", *dim);
            members.field("bound", *bound);
            members.field("extent", *extent);
        })
    }
}

/// A contradicting pair that recorded differences explain (§7.10).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ExplainedDisagreement {
    /// The proof side: `EstablishedUnderModel` or `BoundedCheckCompleted`.
    pub proof: EvidenceId,
    /// The refutation side: `ReproducedRegression` or `ReproducedViolation`.
    pub refutation: EvidenceId,
    /// Every explanation that applies, in check order (scope, assumptions, bounds).
    pub reasons: Vec<Explanation>,
}

crate::canonical_struct!(ExplainedDisagreement {
    proof,
    refutation,
    reasons
});

/// The result of aggregating one obligation's evidence.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Aggregation {
    /// The task state.
    pub state: TaskState,
    /// Explained disagreements, sorted by `(proof, refutation)`. Listed whatever the
    /// state, including alongside a `Conflict` from another pair.
    pub explained: Vec<ExplainedDisagreement>,
    /// Ids of items computed from other inputs, sorted. They don't count.
    pub stale: Vec<EvidenceId>,
}

crate::canonical_struct!(Aggregation {
    state,
    explained,
    stale
});

/// A caller error: these items never belong in an aggregation input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AggregateError {
    /// The item is about another obligation.
    #[error("evidence {item} is for a different obligation")]
    MismatchedObligation {
        /// The offending item.
        item: EvidenceId,
    },
    /// The item is advisory (`ConventionDeviation`) and never enters aggregation.
    #[error("evidence {item} is advisory and never enters aggregation")]
    Advisory {
        /// The offending item.
        item: EvidenceId,
    },
}

/// Aggregates `items` for `obligation` under `current_inputs` (§7.10).
///
/// Items are deduplicated by id. On a caller error the item with the smallest id is
/// reported, checking its obligation before its class, so errors are order-independent
/// too. Items whose `inputs_digest` differs from `current_inputs` are set aside as stale.
pub fn aggregate(
    obligation: &ObligationId,
    current_inputs: &ContentDigest,
    items: &[EvidenceItem],
) -> Result<Aggregation, AggregateError> {
    let items = sorted_unique(items);
    for item in &items {
        let body = item.body();
        if body.obligation != *obligation {
            return Err(AggregateError::MismatchedObligation { item: item.id() });
        }
        if body.class == EvidenceClass::ConventionDeviation {
            return Err(AggregateError::Advisory { item: item.id() });
        }
    }
    Ok(aggregate_checked(current_inputs, &items))
}

/// Sorts by id and keeps one item per id. Equal ids mean equal content.
fn sorted_unique<'a>(items: impl IntoIterator<Item = &'a EvidenceItem>) -> Vec<&'a EvidenceItem> {
    let mut items: Vec<&EvidenceItem> = items.into_iter().collect();
    items.sort_by_key(|item| item.id());
    items.dedup_by_key(|item| item.id());
    items
}

fn is_proof(class: EvidenceClass) -> bool {
    matches!(
        class,
        EvidenceClass::EstablishedUnderModel | EvidenceClass::BoundedCheckCompleted
    )
}

fn is_reproduction(class: EvidenceClass) -> bool {
    matches!(
        class,
        EvidenceClass::ReproducedRegression | EvidenceClass::ReproducedViolation
    )
}

/// The table over `items`, which are sorted by id, unique, all for one obligation, and
/// none advisory.
fn aggregate_checked(current_inputs: &ContentDigest, items: &[&EvidenceItem]) -> Aggregation {
    let (live, stale): (Vec<&EvidenceItem>, Vec<&EvidenceItem>) = items
        .iter()
        .copied()
        .partition(|item| item.body().inputs_digest == *current_inputs);

    let mut conflicting: BTreeSet<EvidenceId> = BTreeSet::new();
    let mut explained: Vec<ExplainedDisagreement> = Vec::new();
    for proof in live.iter().filter(|item| is_proof(item.body().class)) {
        for reproduction in live
            .iter()
            .filter(|item| is_reproduction(item.body().class))
        {
            let reasons = explain(proof.body(), reproduction.body());
            if reasons.is_empty() {
                conflicting.insert(proof.id());
                conflicting.insert(reproduction.id());
            } else {
                explained.push(ExplainedDisagreement {
                    proof: proof.id(),
                    refutation: reproduction.id(),
                    reasons,
                });
            }
        }
    }
    explained.sort_by_key(|pair| (pair.proof, pair.refutation));

    let state = if conflicting.is_empty() {
        resolve(&live)
    } else {
        TaskState::Conflict(conflicting.into_iter().collect())
    };
    Aggregation {
        state,
        explained,
        stale: stale.iter().map(|item| item.id()).collect(),
    }
}

/// The comparability check for one contradicting pair (§7.10, checks c–e). Checks a and
/// b (same obligation, same inputs) already hold: other items never reach this point.
/// An empty result means nothing recorded explains the disagreement.
fn explain(proof: &EvidenceBody, reproduction: &EvidenceBody) -> Vec<Explanation> {
    let mut reasons = Vec::new();

    // (c) Proof scope. A missing trace, or partial coverage on the reproduction, explains
    // nothing; a proof that claims nothing never claimed the run.
    match &proof.coverage {
        CoverageStatus::Complete => {}
        CoverageStatus::None => reasons.push(Explanation::OutsideProofScope {
            touched: reproduction
                .witness_trace
                .iter()
                .flatten()
                .cloned()
                .collect(),
        }),
        CoverageStatus::Partial { excluded, .. } => {
            if let Some(trace) = &reproduction.witness_trace {
                let touched: Vec<ScopeElement> = trace.intersection(excluded).cloned().collect();
                if !touched.is_empty() {
                    reasons.push(Explanation::OutsideProofScope { touched });
                }
            }
        }
    }

    // (d) Assumptions. Only a recorded violation of an assumption the proof relies on
    // explains; `NotObserved` or no record does not.
    for &assumption in &proof.assumptions {
        if reproduction.assumption_checks.get(&assumption) == Some(&AssumptionCheck::Violated) {
            reasons.push(Explanation::AssumptionViolated(assumption));
        }
    }

    // (e) Bounds. Only a recorded extent beyond a dimension the proof bounds explains; a
    // missing extent does not.
    if let (Some(bounds), Some(extent)) = (&proof.bounds, &reproduction.witness_extent) {
        for (&dim, &bound) in bounds {
            if let Some(&reached) = extent.get(&dim)
                && reached > bound
            {
                reasons.push(Explanation::OutsideBounds {
                    dim,
                    bound,
                    extent: reached,
                });
            }
        }
    }

    reasons
}

/// Rows 2–5 of the table, for live items with no unexplained contradicting pair.
fn resolve(live: &[&EvidenceItem]) -> TaskState {
    const PRECEDENCE: [ResolvedClass; 5] = [
        // Row 2: a reproduction wins; a regression also shows the baseline held.
        ResolvedClass::ReproducedRegression,
        ResolvedClass::ReproducedViolation,
        // Row 3: a finding is never hidden behind a proof.
        ResolvedClass::StaticCandidate,
        ResolvedClass::BoundedCheckCompleted,
        ResolvedClass::EstablishedUnderModel,
    ];
    for resolved in PRECEDENCE {
        let class = EvidenceClass::from(resolved);
        if live.iter().any(|item| item.body().class == class) {
            return TaskState::Resolved(resolved);
        }
    }
    if live.is_empty() {
        // Row 5.
        return TaskState::Unresolved;
    }
    // Row 4: only `Unknown` items remain.
    let causes: BTreeSet<UnknownCause> = live
        .iter()
        .flat_map(|item| item.body().unknown_causes.iter().copied())
        .collect();
    TaskState::Unknown(causes.into_iter().collect())
}

/// A caller error when recording evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RecordError {
    /// The item is about another obligation.
    #[error("evidence {item} is for a different obligation")]
    MismatchedObligation {
        /// The offending item.
        item: EvidenceId,
    },
}

/// One obligation's evidence: the log that aggregation reads, the advisories it never
/// reads, and the hook-level retry marker (§7.10, C3, C7).
///
/// The evidence portion of a [`VerificationTask`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvidenceLedger {
    obligation: ObligationId,
    log: BTreeMap<EvidenceId, EvidenceItem>,
    advisories: BTreeMap<EvidenceId, EvidenceItem>,
    retry_exhausted: bool,
}

impl EvidenceLedger {
    /// An empty ledger for `obligation`.
    pub fn new(obligation: ObligationId) -> Self {
        Self {
            obligation,
            log: BTreeMap::new(),
            advisories: BTreeMap::new(),
            retry_exhausted: false,
        }
    }

    /// The obligation.
    pub fn obligation(&self) -> &ObligationId {
        &self.obligation
    }

    /// Records an item: `ConventionDeviation` goes to the advisories, everything else to
    /// the log. Recording the same item twice keeps one copy.
    pub fn record(&mut self, item: EvidenceItem) -> Result<(), RecordError> {
        if item.body().obligation != self.obligation {
            return Err(RecordError::MismatchedObligation { item: item.id() });
        }
        let list = if item.body().class == EvidenceClass::ConventionDeviation {
            &mut self.advisories
        } else {
            &mut self.log
        };
        list.insert(item.id(), item);
        Ok(())
    }

    /// The evidence log, sorted by id.
    pub fn evidence_log(&self) -> impl Iterator<Item = &EvidenceItem> {
        self.log.values()
    }

    /// The advisories, sorted by id. Aggregation never reads them.
    pub fn advisories(&self) -> impl Iterator<Item = &EvidenceItem> {
        self.advisories.values()
    }

    /// Marks that the hook's retry budget ran out (C7). Presentation can show
    /// BLOCKED/UNRESOLVED from it; aggregation never reads it, so it can never change
    /// the task state.
    pub fn mark_retry_exhausted(&mut self) {
        self.retry_exhausted = true;
    }

    /// Whether the retry budget ran out.
    pub fn retry_exhausted(&self) -> bool {
        self.retry_exhausted
    }

    /// Aggregates the log under `current_inputs`. Infallible: [`Self::record`] already
    /// rejected foreign items and routed advisories away, and the log is keyed by id.
    pub fn aggregate(&self, current_inputs: &ContentDigest) -> Aggregation {
        let items: Vec<&EvidenceItem> = self.log.values().collect();
        aggregate_checked(current_inputs, &items)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::str::FromStr;

    use proptest::collection::vec;
    use proptest::prelude::*;

    use super::*;
    use crate::canon::to_compact_string;
    use crate::evidence::{AssumptionCheck, Bounds, CoverageStatus, EvidenceBody};
    use crate::test_support::evidence_fixtures::{
        all_assumptions, all_held, audit_record, body, current_inputs, item, obligation_a,
        obligation_b, other_inputs, rename_join, save_workspace_site,
    };
    use crate::test_support::proptest_config;

    use AssumptionId::{GuardSemanticsPerPolicy as A1, PropertyReadsPure as A2};
    use BoundDim::{CallDepth, MaxInterleavings, MaxSteps};
    use EvidenceClass as C;

    // ---- helpers -------------------------------------------------------------------

    fn agg(items: &[EvidenceItem]) -> Result<Aggregation, AggregateError> {
        aggregate(&obligation_a(), &current_inputs(), items)
    }

    fn state(items: &[EvidenceItem]) -> TaskState {
        agg(items).unwrap().state
    }

    fn sorted_ids(items: &[&EvidenceItem]) -> Vec<EvidenceId> {
        let mut ids: Vec<EvidenceId> = items.iter().map(|i| i.id()).collect();
        ids.sort();
        ids.dedup();
        ids
    }

    fn bounds(entries: &[(BoundDim, u64)]) -> Bounds {
        entries.iter().copied().collect()
    }

    fn simple(class: EvidenceClass) -> EvidenceItem {
        item(body(class))
    }

    fn unknown(causes: &[UnknownCause]) -> EvidenceItem {
        let mut b = body(C::Unknown);
        b.unknown_causes = causes.iter().copied().collect();
        item(b)
    }

    fn partial(excluded: &[ScopeElement]) -> CoverageStatus {
        CoverageStatus::Partial {
            excluded: excluded.iter().cloned().collect(),
            reasons: [UnknownCause::OpaqueCall].into_iter().collect(),
        }
    }

    /// P of the genuine contradiction: `EstablishedUnderModel`, coverage `Complete`,
    /// the guard-proof assumptions, no bounds.
    fn proof_eum() -> EvidenceBody {
        let mut b = body(C::EstablishedUnderModel);
        b.assumptions = all_assumptions();
        b
    }

    /// R of the genuine contradiction: same obligation and inputs, coverage `Complete`,
    /// every guard-proof assumption `Held`, an extent recorded.
    fn replay(class: EvidenceClass) -> EvidenceBody {
        let mut b = body(class);
        b.assumption_checks = all_held();
        b.witness_extent = Some(bounds(&[(MaxSteps, 2)]));
        b
    }

    /// P of the bounds cases: `BoundedCheckCompleted` with
    /// `{max_steps: 3, max_interleavings: 2}`, coverage `Complete`.
    fn proof_bcc() -> EvidenceBody {
        let mut b = body(C::BoundedCheckCompleted);
        b.assumptions = all_assumptions();
        b.bounds = Some(bounds(&[(MaxSteps, 3), (MaxInterleavings, 2)]));
        b
    }

    /// P of the scope cases: `BoundedCheckCompleted`, `Partial` excluding
    /// `audit::record`, bounds `{max_steps: 3}` (the replays stay inside them).
    fn proof_partial() -> EvidenceBody {
        let mut b = body(C::BoundedCheckCompleted);
        b.assumptions = all_assumptions();
        b.bounds = Some(bounds(&[(MaxSteps, 3)]));
        b.coverage = partial(&[audit_record()]);
        b
    }

    fn explained(
        p: &EvidenceItem,
        r: &EvidenceItem,
        reasons: Vec<Explanation>,
    ) -> ExplainedDisagreement {
        ExplainedDisagreement {
            proof: p.id(),
            refutation: r.id(),
            reasons,
        }
    }

    fn conflict_of(items: &[&EvidenceItem]) -> TaskState {
        TaskState::Conflict(sorted_ids(items))
    }

    // ---- contradicting pairs and the comparability check ------------------------------

    /// Fixture 9, ledger level.
    #[test]
    fn genuine_contradiction_is_a_conflict() {
        let p = item(proof_eum());
        let r = item(replay(C::ReproducedRegression));
        let out = agg(&[p.clone(), r.clone()]).unwrap();
        assert_eq!(out.state, conflict_of(&[&p, &r]));
        assert!(out.explained.is_empty());
        assert!(out.stale.is_empty());
    }

    #[test]
    fn unobserved_assumption_does_not_explain() {
        let p = item(proof_eum());
        let mut rb = replay(C::ReproducedRegression);
        rb.assumption_checks
            .insert(A2, AssumptionCheck::NotObserved);
        let r = item(rb);
        assert_eq!(state(&[p.clone(), r.clone()]), conflict_of(&[&p, &r]));
        // A missing check is no different.
        let mut rb = replay(C::ReproducedRegression);
        rb.assumption_checks.remove(&A2);
        let r = item(rb);
        assert_eq!(state(&[p.clone(), r.clone()]), conflict_of(&[&p, &r]));
    }

    #[test]
    fn violated_assumption_explains_and_the_reproduction_wins() {
        let p = item(proof_eum());
        let mut rb = replay(C::ReproducedRegression);
        rb.assumption_checks.insert(A2, AssumptionCheck::Violated);
        let r = item(rb);
        let out = agg(&[p.clone(), r.clone()]).unwrap();
        assert_eq!(
            out.state,
            TaskState::Resolved(ResolvedClass::ReproducedRegression)
        );
        assert_eq!(
            out.explained,
            [explained(&p, &r, vec![Explanation::AssumptionViolated(A2)])]
        );
    }

    /// Negative twin: a violated assumption the proof never relied on explains nothing.
    #[test]
    fn violating_an_assumption_the_proof_does_not_hold_does_not_explain() {
        let mut pb = proof_eum();
        pb.assumptions = [A1].into_iter().collect();
        let p = item(pb);
        let mut rb = replay(C::ReproducedRegression);
        rb.assumption_checks.insert(A2, AssumptionCheck::Violated);
        let r = item(rb);
        let out = agg(&[p.clone(), r.clone()]).unwrap();
        assert_eq!(out.state, conflict_of(&[&p, &r]));
        assert!(out.explained.is_empty());
    }

    #[test]
    fn replay_outside_the_search_bounds_is_not_a_conflict() {
        let p = item(proof_bcc());
        let mut rb = replay(C::ReproducedViolation);
        rb.witness_extent = Some(bounds(&[(MaxSteps, 4), (MaxInterleavings, 1)]));
        let r = item(rb);
        let out = agg(&[p.clone(), r.clone()]).unwrap();
        assert!(!matches!(out.state, TaskState::Conflict(_)));
        assert_eq!(
            out.state,
            TaskState::Resolved(ResolvedClass::ReproducedViolation)
        );
        assert_eq!(
            out.explained,
            [explained(
                &p,
                &r,
                vec![Explanation::OutsideBounds {
                    dim: MaxSteps,
                    bound: 3,
                    extent: 4
                }]
            )]
        );
    }

    #[test]
    fn replay_inside_the_search_bounds_is_a_conflict() {
        let p = item(proof_bcc());
        let mut rb = replay(C::ReproducedViolation);
        rb.witness_extent = Some(bounds(&[(MaxSteps, 3), (MaxInterleavings, 1)]));
        let r = item(rb);
        assert_eq!(state(&[p.clone(), r.clone()]), conflict_of(&[&p, &r]));
    }

    #[test]
    fn missing_extent_does_not_explain() {
        let p = item(proof_bcc());
        for extent in [Some(bounds(&[(MaxInterleavings, 1)])), None] {
            let mut rb = replay(C::ReproducedViolation);
            rb.witness_extent = extent;
            let r = item(rb);
            assert_eq!(state(&[p.clone(), r.clone()]), conflict_of(&[&p, &r]));
        }
    }

    /// Negative twin: a run larger than the search in a dimension the proof never
    /// bounded is not outside its bounds.
    #[test]
    fn extent_beyond_an_unbounded_dimension_does_not_explain() {
        let p = item(proof_bcc());
        let mut rb = replay(C::ReproducedViolation);
        rb.witness_extent = Some(bounds(&[(MaxSteps, 2), (CallDepth, 9)]));
        let r = item(rb);
        assert_eq!(state(&[p.clone(), r.clone()]), conflict_of(&[&p, &r]));
    }

    #[test]
    fn replay_through_an_excluded_element_is_outside_the_proof_scope() {
        let p = item(proof_partial());
        let mut rb = replay(C::ReproducedRegression);
        rb.witness_trace = Some([audit_record(), rename_join()].into_iter().collect());
        let r = item(rb);
        let out = agg(&[p.clone(), r.clone()]).unwrap();
        assert_eq!(
            out.state,
            TaskState::Resolved(ResolvedClass::ReproducedRegression)
        );
        assert_eq!(
            out.explained,
            [explained(
                &p,
                &r,
                vec![Explanation::OutsideProofScope {
                    touched: vec![audit_record()]
                }]
            )]
        );
    }

    #[test]
    fn replay_inside_a_partially_covered_scope_stays_a_conflict() {
        let p = item(proof_partial());
        let mut rb = replay(C::ReproducedRegression);
        rb.witness_trace = Some([rename_join(), save_workspace_site()].into_iter().collect());
        let r = item(rb);
        let out = agg(&[p.clone(), r.clone()]).unwrap();
        assert!(!matches!(out.state, TaskState::Resolved(_)));
        assert_eq!(out.state, conflict_of(&[&p, &r]));
        assert!(out.explained.is_empty());
    }

    #[test]
    fn missing_trace_does_not_explain() {
        let p = item(proof_partial());
        let r = item(replay(C::ReproducedRegression));
        assert!(r.body().witness_trace.is_none());
        assert_eq!(state(&[p.clone(), r.clone()]), conflict_of(&[&p, &r]));
    }

    #[test]
    fn partial_coverage_on_the_replay_does_not_explain() {
        let p = item(proof_eum());
        let mut rb = replay(C::ReproducedRegression);
        rb.coverage = partial(&[audit_record()]);
        rb.witness_trace = Some([audit_record()].into_iter().collect());
        let r = item(rb);
        assert_eq!(state(&[p.clone(), r.clone()]), conflict_of(&[&p, &r]));
    }

    #[test]
    fn a_proof_that_claims_nothing_is_explained_by_any_replay() {
        let mut pb = proof_bcc();
        pb.coverage = CoverageStatus::None;
        let p = item(pb);
        let mut rb = replay(C::ReproducedRegression);
        rb.witness_trace = Some([rename_join()].into_iter().collect());
        let r = item(rb);
        let out = agg(&[p.clone(), r.clone()]).unwrap();
        assert_eq!(
            out.state,
            TaskState::Resolved(ResolvedClass::ReproducedRegression)
        );
        assert_eq!(
            out.explained,
            [explained(
                &p,
                &r,
                vec![Explanation::OutsideProofScope {
                    touched: vec![rename_join()]
                }]
            )]
        );
        // Without a trace the proof still claimed nothing.
        let r = item(replay(C::ReproducedRegression));
        let out = agg(&[p.clone(), r.clone()]).unwrap();
        assert_eq!(
            out.explained,
            [explained(
                &p,
                &r,
                vec![Explanation::OutsideProofScope { touched: vec![] }]
            )]
        );
    }

    #[test]
    fn every_applicable_explanation_is_listed_in_check_order() {
        let p = item(proof_partial());
        let mut rb = replay(C::ReproducedViolation);
        rb.witness_trace = Some([audit_record()].into_iter().collect());
        rb.assumption_checks.insert(A1, AssumptionCheck::Violated);
        rb.assumption_checks.insert(A2, AssumptionCheck::Violated);
        rb.witness_extent = Some(bounds(&[(MaxSteps, 7)]));
        let r = item(rb);
        let out = agg(&[p.clone(), r.clone()]).unwrap();
        assert_eq!(
            out.explained,
            [explained(
                &p,
                &r,
                vec![
                    Explanation::OutsideProofScope {
                        touched: vec![audit_record()]
                    },
                    Explanation::AssumptionViolated(A1),
                    Explanation::AssumptionViolated(A2),
                    Explanation::OutsideBounds {
                        dim: MaxSteps,
                        bound: 3,
                        extent: 7
                    },
                ]
            )]
        );
    }

    /// One unexplained pair makes the task a `Conflict`, and the explained pair is still
    /// recorded. Only items of unexplained pairs are named in the conflict.
    #[test]
    fn an_unexplained_pair_wins_over_an_explained_one() {
        let p = item(proof_eum());
        let r_plain = item(replay(C::ReproducedRegression));
        let mut rb = replay(C::ReproducedViolation);
        rb.assumption_checks.insert(A2, AssumptionCheck::Violated);
        let r_violating = item(rb);
        let out = agg(&[r_violating.clone(), p.clone(), r_plain.clone()]).unwrap();
        assert_eq!(out.state, conflict_of(&[&p, &r_plain]));
        assert_eq!(
            out.explained,
            [explained(
                &p,
                &r_violating,
                vec![Explanation::AssumptionViolated(A2)]
            )]
        );
    }

    #[test]
    fn conflict_ids_cover_every_unexplained_pair_once() {
        let p1 = item(proof_eum());
        let p2 = item(proof_bcc());
        let r = item(replay(C::ReproducedRegression));
        let out = agg(&[p2.clone(), r.clone(), p1.clone(), r.clone()]).unwrap();
        assert_eq!(out.state, conflict_of(&[&p1, &p2, &r]));
    }

    // ---- stale inputs ------------------------------------------------------------------

    #[test]
    fn stale_items_are_set_aside() {
        let p = item(proof_eum());
        let mut rb = replay(C::ReproducedRegression);
        rb.inputs_digest = other_inputs();
        let r = item(rb);
        let out = agg(&[p.clone(), r.clone()]).unwrap();
        assert_eq!(
            out.state,
            TaskState::Resolved(ResolvedClass::EstablishedUnderModel)
        );
        assert_eq!(out.stale, [r.id()]);
        assert!(out.explained.is_empty());

        let mut pb = proof_eum();
        pb.inputs_digest = other_inputs();
        let p = item(pb);
        let r = item(replay(C::ReproducedRegression));
        let out = agg(&[p.clone(), r.clone()]).unwrap();
        assert_eq!(
            out.state,
            TaskState::Resolved(ResolvedClass::ReproducedRegression)
        );
        assert_eq!(out.stale, [p.id()]);
    }

    // ---- the §7.10 table, one test per row ------------------------------------------------

    #[test]
    fn row_2_reproductions_resolve_the_task() {
        use ResolvedClass::{ReproducedRegression as RR, ReproducedViolation as RV};
        let rr = simple(C::ReproducedRegression);
        let rv = simple(C::ReproducedViolation);
        assert_eq!(state(std::slice::from_ref(&rr)), TaskState::Resolved(RR));
        assert_eq!(state(std::slice::from_ref(&rv)), TaskState::Resolved(RV));
        assert_eq!(state(&[rv.clone(), rr.clone()]), TaskState::Resolved(RR));
        assert_eq!(
            state(&[simple(C::StaticCandidate), rv.clone()]),
            TaskState::Resolved(RV)
        );
        assert_eq!(
            state(&[unknown(&[UnknownCause::Timeout]), rr]),
            TaskState::Resolved(RR)
        );
    }

    #[test]
    fn row_3_findings_are_never_hidden_behind_proofs() {
        use ResolvedClass::{
            BoundedCheckCompleted as BCC, EstablishedUnderModel as EUM, StaticCandidate as SC,
        };
        let eum = simple(C::EstablishedUnderModel);
        let bcc = simple(C::BoundedCheckCompleted);
        let sc = simple(C::StaticCandidate);
        assert_eq!(
            state(&[eum.clone(), bcc.clone(), sc.clone()]),
            TaskState::Resolved(SC)
        );
        assert_eq!(state(&[eum.clone(), bcc.clone()]), TaskState::Resolved(BCC));
        assert_eq!(state(std::slice::from_ref(&sc)), TaskState::Resolved(SC));
        assert_eq!(state(std::slice::from_ref(&bcc)), TaskState::Resolved(BCC));
        assert_eq!(state(std::slice::from_ref(&eum)), TaskState::Resolved(EUM));
        assert_eq!(
            state(&[unknown(&[UnknownCause::OpaqueCall]), eum]),
            TaskState::Resolved(EUM)
        );
    }

    /// L9 default (open, confirmed in D3): not a contradicting pair, and the finding wins.
    #[test]
    fn established_and_static_candidate_from_different_checkers_is_not_a_conflict() {
        let eum = simple(C::EstablishedUnderModel);
        let mut scb = body(C::StaticCandidate);
        scb.checker = crate::test_support::evidence_fixtures::checker("other-checker");
        let sc = item(scb);
        assert_ne!(eum.body().checker, sc.body().checker);
        let out = agg(&[eum, sc]).unwrap();
        assert_eq!(
            out.state,
            TaskState::Resolved(ResolvedClass::StaticCandidate)
        );
        assert!(out.explained.is_empty());
    }

    #[test]
    fn row_4_only_unknown_items_give_the_union_of_causes() {
        let a = unknown(&[UnknownCause::OpaqueCall, UnknownCause::DynamicCall]);
        let b = unknown(&[UnknownCause::DynamicCall]);
        assert_eq!(
            state(&[a, b]),
            TaskState::Unknown(vec![UnknownCause::DynamicCall, UnknownCause::OpaqueCall])
        );
    }

    #[test]
    fn row_5_empty_log_is_unresolved() {
        let out = agg(&[]).unwrap();
        assert_eq!(out.state, TaskState::Unresolved);
        assert!(out.explained.is_empty() && out.stale.is_empty());
    }

    #[test]
    fn duplicate_items_count_once() {
        let p = item(proof_eum());
        assert_eq!(
            state(&[p.clone(), p.clone()]),
            TaskState::Resolved(ResolvedClass::EstablishedUnderModel)
        );
        let mut stale_b = replay(C::ReproducedRegression);
        stale_b.inputs_digest = other_inputs();
        let stale = item(stale_b);
        assert_eq!(
            agg(&[stale.clone(), stale.clone()]).unwrap().stale,
            [stale.id()]
        );
    }

    // ---- caller errors ---------------------------------------------------------------

    #[test]
    fn foreign_items_are_rejected() {
        let mut fb = proof_eum();
        fb.obligation = obligation_b();
        let foreign = item(fb);
        assert_eq!(
            agg(&[simple(C::StaticCandidate), foreign.clone()]),
            Err(AggregateError::MismatchedObligation { item: foreign.id() })
        );
    }

    #[test]
    fn advisory_items_are_rejected() {
        let cd = simple(C::ConventionDeviation);
        assert_eq!(
            agg(&[simple(C::EstablishedUnderModel), cd.clone()]),
            Err(AggregateError::Advisory { item: cd.id() })
        );
    }

    #[test]
    fn errors_report_the_smallest_offending_id_obligation_first() {
        let mut fb = body(C::ConventionDeviation);
        fb.obligation = obligation_b();
        let both = item(fb);
        assert_eq!(
            agg(std::slice::from_ref(&both)),
            Err(AggregateError::MismatchedObligation { item: both.id() })
        );

        let cd = simple(C::ConventionDeviation);
        let mut fb = proof_eum();
        fb.obligation = obligation_b();
        let foreign = item(fb);
        let first = cd.id().min(foreign.id());
        let expected = if first == cd.id() {
            AggregateError::Advisory { item: cd.id() }
        } else {
            AggregateError::MismatchedObligation { item: foreign.id() }
        };
        assert_eq!(agg(&[cd.clone(), foreign.clone()]), Err(expected));
        assert_eq!(agg(&[foreign, cd]), Err(expected));
    }

    // ---- classes and states --------------------------------------------------------------

    /// Adding a `ResolvedClass` variant breaks this match, so the five are reviewed.
    #[test]
    fn resolved_class_lists_exactly_five_variants() {
        let all = [
            ResolvedClass::ReproducedRegression,
            ResolvedClass::ReproducedViolation,
            ResolvedClass::EstablishedUnderModel,
            ResolvedClass::BoundedCheckCompleted,
            ResolvedClass::StaticCandidate,
        ];
        for class in all {
            let index = match class {
                ResolvedClass::ReproducedRegression => 0,
                ResolvedClass::ReproducedViolation => 1,
                ResolvedClass::EstablishedUnderModel => 2,
                ResolvedClass::BoundedCheckCompleted => 3,
                ResolvedClass::StaticCandidate => 4,
            };
            assert_eq!(all[index], class);
        }
    }

    #[test]
    fn resolved_class_converts_to_and_from_evidence_class() {
        let pairs = [
            (ResolvedClass::ReproducedRegression, C::ReproducedRegression),
            (ResolvedClass::ReproducedViolation, C::ReproducedViolation),
            (
                ResolvedClass::EstablishedUnderModel,
                C::EstablishedUnderModel,
            ),
            (
                ResolvedClass::BoundedCheckCompleted,
                C::BoundedCheckCompleted,
            ),
            (ResolvedClass::StaticCandidate, C::StaticCandidate),
        ];
        for (resolved, class) in pairs {
            assert_eq!(EvidenceClass::from(resolved), class);
            assert_eq!(ResolvedClass::from_class(class), Some(resolved));
            assert_eq!(to_compact_string(&resolved), to_compact_string(&class));
        }
        for class in [C::ConventionDeviation, C::Conflict, C::Unknown] {
            assert_eq!(ResolvedClass::from_class(class), None);
        }
    }

    #[test]
    fn task_states_are_labeled_with_their_class() {
        assert_eq!(
            TaskState::Resolved(ResolvedClass::StaticCandidate).class(),
            Some(C::StaticCandidate)
        );
        assert_eq!(TaskState::Conflict(vec![]).class(), Some(C::Conflict));
        assert_eq!(TaskState::Unknown(vec![]).class(), Some(C::Unknown));
        assert_eq!(TaskState::Unresolved.class(), None);
    }

    fn id(last_hex: char) -> EvidenceId {
        EvidenceId::from_str(&format!("b3:{}{last_hex}", "0".repeat(63))).unwrap()
    }

    #[test]
    fn task_states_have_the_documented_canonical_form() {
        let zeros = "0".repeat(63);
        let cases = [
            (
                TaskState::Resolved(ResolvedClass::EstablishedUnderModel),
                r#"{"Resolved":"EstablishedUnderModel"}"#.to_owned(),
            ),
            (TaskState::Unresolved, r#""Unresolved""#.to_owned()),
            (
                TaskState::Conflict(vec![id('1'), id('2')]),
                format!(r#"{{"Conflict":["b3:{zeros}1","b3:{zeros}2"]}}"#),
            ),
            (
                TaskState::Unknown(vec![UnknownCause::DynamicCall, UnknownCause::OpaqueCall]),
                r#"{"Unknown":["DynamicCall","OpaqueCall"]}"#.to_owned(),
            ),
        ];
        for (state, expected) in cases {
            assert_eq!(to_compact_string(&state), expected);
        }
    }

    #[test]
    fn explanations_and_aggregations_have_the_documented_canonical_form() {
        let zeros = "0".repeat(63);
        assert_eq!(
            to_compact_string(&Explanation::OutsideProofScope {
                touched: vec![audit_record()]
            }),
            r#"{"OutsideProofScope":{"touched":[{"Function":{"repo_path":"src/audit.ts","qualified_symbol":"record","disambiguator":0}}]}}"#
        );
        assert_eq!(
            to_compact_string(&Explanation::AssumptionViolated(A2)),
            r#"{"AssumptionViolated":"A2-property-reads-pure"}"#
        );
        assert_eq!(
            to_compact_string(&Explanation::OutsideBounds {
                dim: MaxSteps,
                bound: 3,
                extent: 4
            }),
            r#"{"OutsideBounds":{"dim":"max_steps","bound":3,"extent":4}}"#
        );
        let aggregation = Aggregation {
            state: TaskState::Resolved(ResolvedClass::ReproducedViolation),
            explained: vec![ExplainedDisagreement {
                proof: id('1'),
                refutation: id('2'),
                reasons: vec![Explanation::AssumptionViolated(A1)],
            }],
            stale: vec![id('3')],
        };
        assert_eq!(
            to_compact_string(&aggregation),
            format!(
                concat!(
                    r#"{{"state":{{"Resolved":"ReproducedViolation"}},"explained":[{{"proof":"b3:{z}1","#,
                    r#""refutation":"b3:{z}2","reasons":[{{"AssumptionViolated":"A1-guard-semantics-per-policy"}}]}}],"#,
                    r#""stale":["b3:{z}3"]}}"#
                ),
                z = zeros
            )
        );
    }

    // ---- the ledger --------------------------------------------------------------------

    #[test]
    fn ledger_routes_advisories_away_from_aggregation() {
        let eum = simple(C::EstablishedUnderModel);
        let cd = simple(C::ConventionDeviation);
        let mut ledger = EvidenceLedger::new(obligation_a());
        ledger.record(eum.clone()).unwrap();
        ledger.record(cd.clone()).unwrap();
        assert_eq!(ledger.evidence_log().collect::<Vec<_>>(), [&eum]);
        assert_eq!(ledger.advisories().collect::<Vec<_>>(), [&cd]);
        assert_eq!(
            ledger.aggregate(&current_inputs()).state,
            TaskState::Resolved(ResolvedClass::EstablishedUnderModel)
        );
    }

    #[test]
    fn ledger_with_only_an_advisory_is_unresolved() {
        let cd = simple(C::ConventionDeviation);
        let mut ledger = EvidenceLedger::new(obligation_a());
        ledger.record(cd.clone()).unwrap();
        assert_eq!(
            ledger.aggregate(&current_inputs()).state,
            TaskState::Unresolved
        );
        assert_eq!(ledger.advisories().collect::<Vec<_>>(), [&cd]);
    }

    #[test]
    fn ledger_rejects_foreign_items_and_keeps_one_copy_of_repeats() {
        let mut fb = body(C::StaticCandidate);
        fb.obligation = obligation_b();
        let foreign = item(fb);
        let mut ledger = EvidenceLedger::new(obligation_a());
        assert_eq!(
            ledger.record(foreign.clone()),
            Err(RecordError::MismatchedObligation { item: foreign.id() })
        );
        assert_eq!(ledger.evidence_log().count(), 0);
        let sc = simple(C::StaticCandidate);
        ledger.record(sc.clone()).unwrap();
        ledger.record(sc.clone()).unwrap();
        assert_eq!(ledger.evidence_log().collect::<Vec<_>>(), [&sc]);
        assert_eq!(ledger.obligation(), &obligation_a());
    }

    /// Fixture 10 precursor: retry exhaustion is a hook-level marker. Aggregation never
    /// reads it, so it never turns `Unknown` into `Resolved`, and the output bytes are the
    /// same with and without it.
    #[test]
    fn retry_exhaustion_never_resolves_the_task() {
        let mut ledger = EvidenceLedger::new(obligation_a());
        ledger
            .record(unknown(&[UnknownCause::DynamicCall]))
            .unwrap();
        let before = ledger.aggregate(&current_inputs());
        ledger.mark_retry_exhausted();
        assert!(ledger.retry_exhausted());
        let after = ledger.aggregate(&current_inputs());
        assert_eq!(
            after.state,
            TaskState::Unknown(vec![UnknownCause::DynamicCall])
        );
        assert_eq!(to_compact_string(&after), to_compact_string(&before));
        ledger.record(simple(C::StaticCandidate)).unwrap();
        assert_eq!(
            ledger.aggregate(&current_inputs()).state,
            TaskState::Resolved(ResolvedClass::StaticCandidate)
        );
    }

    // ---- invariants, the order sweep, and properties -------------------------------------

    fn is_proof(class: EvidenceClass) -> bool {
        matches!(class, C::EstablishedUnderModel | C::BoundedCheckCompleted)
    }

    fn is_refutation(class: EvidenceClass) -> bool {
        matches!(class, C::ReproducedRegression | C::ReproducedViolation)
    }

    /// What any successful aggregation must satisfy, whatever the input: every state is
    /// justified by live (non-stale) evidence, so nothing reaches `Resolved` without an
    /// item of that class.
    fn check_invariants(items: &[EvidenceItem], out: &Aggregation) {
        let mut live: Vec<&EvidenceItem> = Vec::new();
        let mut stale: Vec<EvidenceId> = Vec::new();
        for i in items {
            if i.body().inputs_digest == current_inputs() {
                live.push(i);
            } else {
                stale.push(i.id());
            }
        }
        stale.sort();
        stale.dedup();
        assert_eq!(out.stale, stale);
        let live_class =
            |id: &EvidenceId| live.iter().find(|i| i.id() == *id).map(|i| i.body().class);
        match &out.state {
            TaskState::Resolved(class) => {
                let class = EvidenceClass::from(*class);
                assert!(
                    live.iter().any(|i| i.body().class == class),
                    "{class} without evidence"
                );
            }
            TaskState::Unresolved => assert!(live.is_empty()),
            TaskState::Unknown(causes) => {
                assert!(live.iter().all(|i| i.body().class == C::Unknown));
                let union: BTreeSet<UnknownCause> = live
                    .iter()
                    .flat_map(|i| i.body().unknown_causes.iter().copied())
                    .collect();
                assert_eq!(causes, &union.into_iter().collect::<Vec<_>>());
            }
            TaskState::Conflict(ids) => {
                assert!(!ids.is_empty());
                assert!(ids.windows(2).all(|w| w[0] < w[1]));
                let classes: Vec<EvidenceClass> =
                    ids.iter().map(|id| live_class(id).unwrap()).collect();
                assert!(classes.iter().all(|&c| is_proof(c) || is_refutation(c)));
                assert!(classes.iter().any(|&c| is_proof(c)));
                assert!(classes.iter().any(|&c| is_refutation(c)));
            }
        }
        assert!(
            out.explained
                .windows(2)
                .all(|w| (w[0].proof, w[0].refutation) < (w[1].proof, w[1].refutation))
        );
        for e in &out.explained {
            assert!(is_proof(live_class(&e.proof).unwrap()));
            assert!(is_refutation(live_class(&e.refutation).unwrap()));
            assert!(!e.reasons.is_empty());
        }
    }

    /// Ten items that between them reach every state, every explanation, a stale item,
    /// and both caller errors.
    fn sweep_pool() -> Vec<EvidenceItem> {
        let p_eum = item(proof_eum());
        let mut b = body(C::BoundedCheckCompleted);
        b.assumptions = [A1].into_iter().collect();
        b.bounds = Some(bounds(&[(MaxSteps, 3)]));
        b.coverage = partial(&[audit_record()]);
        let p_partial = item(b);
        let mut b = replay(C::ReproducedRegression);
        b.witness_trace = Some([rename_join()].into_iter().collect());
        let r_inside = item(b);
        let mut b = body(C::ReproducedViolation);
        b.assumption_checks = [(A1, AssumptionCheck::Held), (A2, AssumptionCheck::Violated)]
            .into_iter()
            .collect();
        b.witness_extent = Some(bounds(&[(MaxSteps, 4)]));
        b.witness_trace = Some([audit_record()].into_iter().collect());
        let r_outside = item(b);
        let sc = simple(C::StaticCandidate);
        let unk = unknown(&[UnknownCause::DynamicCall]);
        let mut b = replay(C::ReproducedRegression);
        b.inputs_digest = other_inputs();
        let stale = item(b);
        let mut b = proof_eum();
        b.obligation = obligation_b();
        let foreign = item(b);
        let cd = simple(C::ConventionDeviation);
        let p_bcc = item(proof_bcc());
        vec![
            p_eum, p_partial, r_inside, r_outside, sc, unk, stale, foreign, cd, p_bcc,
        ]
    }

    /// Visits every ordering of `items` (Heap's algorithm), starting with the given one.
    fn for_each_permutation(items: &mut [EvidenceItem], mut visit: impl FnMut(&[EvidenceItem])) {
        let n = items.len();
        let mut counters = vec![0_usize; n];
        visit(items);
        let mut i = 1;
        while i < n {
            if counters[i] < i {
                if i % 2 == 0 {
                    items.swap(0, i);
                } else {
                    items.swap(counters[i], i);
                }
                visit(items);
                counters[i] += 1;
                i = 1;
            } else {
                counters[i] = 0;
                i += 1;
            }
        }
    }

    /// Every subset of up to six pool items, in every order, gives the same result,
    /// errors included. The sweep must reach every outcome, so it can't pass vacuously.
    #[test]
    fn aggregation_does_not_depend_on_input_order() {
        let pool = sweep_pool();
        let mut calls = 0_usize;
        let mut reached: BTreeSet<&'static str> = BTreeSet::new();
        for mask in 0_u32..(1 << pool.len()) {
            if mask.count_ones() > 6 {
                continue;
            }
            let mut subset: Vec<EvidenceItem> = (0..pool.len())
                .filter(|i| mask & (1 << i) != 0)
                .map(|i| pool[i].clone())
                .collect();
            let baseline = agg(&subset);
            match &baseline {
                Ok(out) => {
                    check_invariants(&subset, out);
                    reached.insert(match out.state {
                        TaskState::Resolved(_) => "resolved",
                        TaskState::Unresolved => "unresolved",
                        TaskState::Conflict(_) => "conflict",
                        TaskState::Unknown(_) => "unknown",
                    });
                    if !out.stale.is_empty() {
                        reached.insert("stale");
                    }
                    for reason in out.explained.iter().flat_map(|e| &e.reasons) {
                        reached.insert(match reason {
                            Explanation::OutsideProofScope { .. } => "outside_scope",
                            Explanation::AssumptionViolated(_) => "assumption_violated",
                            Explanation::OutsideBounds { .. } => "outside_bounds",
                        });
                    }
                }
                Err(AggregateError::MismatchedObligation { .. }) => {
                    reached.insert("err_mismatched");
                }
                Err(AggregateError::Advisory { .. }) => {
                    reached.insert("err_advisory");
                }
            }
            for_each_permutation(&mut subset, |order| {
                calls += 1;
                assert_eq!(agg(order), baseline, "subset {mask:#012b}");
            });
        }
        assert_eq!(calls, 187_301);
        let expected: BTreeSet<&str> = [
            "resolved",
            "unresolved",
            "conflict",
            "unknown",
            "stale",
            "outside_scope",
            "assumption_violated",
            "outside_bounds",
            "err_mismatched",
            "err_advisory",
        ]
        .into_iter()
        .collect();
        assert_eq!(reached, expected);
    }

    const CLASSES: [EvidenceClass; 6] = [
        C::ReproducedRegression,
        C::ReproducedViolation,
        C::EstablishedUnderModel,
        C::BoundedCheckCompleted,
        C::StaticCandidate,
        C::Unknown,
    ];

    fn elements(mask: u8) -> BTreeSet<ScopeElement> {
        [audit_record(), rename_join(), save_workspace_site()]
            .into_iter()
            .enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .map(|(_, e)| e)
            .collect()
    }

    fn two_dims(dims: (Option<u64>, Option<u64>)) -> Bounds {
        let mut b = Bounds::new();
        if let Some(v) = dims.0 {
            b.insert(MaxSteps, v);
        }
        if let Some(v) = dims.1 {
            b.insert(CallDepth, v);
        }
        b
    }

    /// Random items for `obligation_a`, from small pools so that contradicting pairs,
    /// explanations, and stale items are common. Fixed up to satisfy the item invariants.
    fn arb_item() -> impl Strategy<Value = EvidenceItem> {
        let dims = || {
            proptest::option::of((
                proptest::option::of(0_u64..5),
                proptest::option::of(0_u64..5),
            ))
        };
        (
            0_usize..CLASSES.len(),
            0_u8..5,
            0_u8..=u8::MAX,
            proptest::array::uniform8(0_u8..4),
            dims(),
            dims(),
            proptest::option::of(0_u8..8),
            (0_u8..3, 1_u8..8),
            0_u8..8,
        )
            .prop_map(
                |(class, inputs, assumed, checks, bounded, extent, trace, coverage, causes)| {
                    let class = CLASSES[class];
                    let mut b = body(class);
                    if inputs == 0 {
                        b.inputs_digest = other_inputs();
                    }
                    for (i, a) in AssumptionId::ALL.iter().enumerate() {
                        if assumed & (1 << i) != 0 {
                            b.assumptions.insert(*a);
                        }
                        let check = match checks[i] {
                            1 => Some(AssumptionCheck::Held),
                            2 => Some(AssumptionCheck::Violated),
                            3 => Some(AssumptionCheck::NotObserved),
                            _ => None,
                        };
                        if let Some(check) = check {
                            b.assumption_checks.insert(*a, check);
                        }
                    }
                    if class != C::EstablishedUnderModel {
                        b.bounds = bounded.map(two_dims);
                    }
                    b.witness_extent = extent.map(two_dims);
                    b.witness_trace = trace.map(elements);
                    b.coverage = match coverage.0 {
                        0 => CoverageStatus::Complete,
                        1 => CoverageStatus::None,
                        _ => CoverageStatus::Partial {
                            excluded: elements(coverage.1),
                            reasons: BTreeSet::new(),
                        },
                    };
                    let pool = [
                        UnknownCause::DynamicCall,
                        UnknownCause::OpaqueCall,
                        UnknownCause::JoinApproximation,
                    ];
                    b.unknown_causes = pool
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| causes & (1 << i) != 0)
                        .map(|(_, c)| *c)
                        .collect();
                    if class == C::Unknown && b.unknown_causes.is_empty() {
                        b.unknown_causes.insert(UnknownCause::DynamicCall);
                    }
                    item(b)
                },
            )
    }

    proptest! {
        #![proptest_config(proptest_config())]

        /// No state without live evidence for it: never `Resolved` from `Unknown`,
        /// `Conflict`, stale items, or nothing (I9).
        #[test]
        fn prop_states_are_justified_by_live_evidence(items in vec(arb_item(), 0..8)) {
            let out = agg(&items);
            prop_assert!(out.is_ok());
            check_invariants(&items, &out.unwrap());
        }

        /// Adding stale items changes only the stale list.
        #[test]
        fn prop_stale_items_change_only_the_stale_list(
            items in vec(arb_item(), 0..6),
            extra in vec(arb_item(), 1..4),
        ) {
            let extra: Vec<EvidenceItem> = extra
                .into_iter()
                .map(|i| {
                    let mut b = i.body().clone();
                    b.inputs_digest = other_inputs();
                    item(b)
                })
                .collect();
            let before = agg(&items).unwrap();
            let mut all = items.clone();
            all.extend(extra.iter().cloned());
            let after = agg(&all).unwrap();
            prop_assert_eq!(&after.state, &before.state);
            prop_assert_eq!(&after.explained, &before.explained);
            let mut stale = before.stale.clone();
            stale.extend(extra.iter().map(EvidenceItem::id));
            stale.sort();
            stale.dedup();
            prop_assert_eq!(after.stale, stale);
        }

        /// The ledger aggregates exactly its log: advisories and the retry marker never
        /// change the result.
        #[test]
        fn prop_ledger_ignores_advisories_and_the_retry_marker(
            items in vec(arb_item(), 0..8),
            mark in any::<bool>(),
        ) {
            let mut ledger = EvidenceLedger::new(obligation_a());
            for i in &items {
                ledger.record(i.clone()).unwrap();
            }
            ledger.record(simple(C::ConventionDeviation)).unwrap();
            if mark {
                ledger.mark_retry_exhausted();
            }
            prop_assert_eq!(ledger.aggregate(&current_inputs()), agg(&items).unwrap());
        }
    }
}
