//! Shared helpers for this crate's unit tests.

use proptest::prelude::ProptestConfig;
use proptest::test_runner::RngSeed;

/// Fixed seed (the A1 date, 2026-12-10) so every property-test run explores the same
/// cases (repeatable gates).
pub(crate) const PROPTEST_SEED: u64 = 20_261_210;

/// 10,000 cases per property (IMPLEMENTATION_PLAN.md §10 A1), a fixed seed, and no
/// failure-persistence files written into the source tree.
pub(crate) fn proptest_config() -> ProptestConfig {
    ProptestConfig {
        cases: 10_000,
        failure_persistence: None,
        rng_seed: RngSeed::Fixed(PROPTEST_SEED),
        ..ProptestConfig::default()
    }
}

/// Builders for synthetic, ledger-level evidence (IMPLEMENTATION_PLAN.md §10 A3). Phase A
/// has no replay checker, so replay and bounded-check items are hand-built here.
pub(crate) mod evidence_fixtures {
    use std::collections::{BTreeMap, BTreeSet};

    use crate::evidence::{
        AssumptionCheck, AssumptionId, CheckerId, CoverageStatus, EvidenceBody, EvidenceClass,
        EvidenceItem, ScopeElement,
    };
    use crate::id::{ContentDigest, ObligationId, RepoPath, SemanticKey, SiteKey, SiteKind};

    pub(crate) fn repo_path(text: &str) -> RepoPath {
        RepoPath::new(text).unwrap()
    }

    pub(crate) fn key(path: &str, symbol: &str) -> SemanticKey {
        SemanticKey::new(repo_path(path), symbol, 0).unwrap()
    }

    /// The obligation every fixture item is about.
    pub(crate) fn obligation_a() -> ObligationId {
        ObligationId::derive("obligation a")
    }

    /// Another obligation, for mismatch errors.
    pub(crate) fn obligation_b() -> ObligationId {
        ObligationId::derive("obligation b")
    }

    /// The current inputs.
    pub(crate) fn current_inputs() -> ContentDigest {
        ContentDigest::of_bytes(b"inputs v1")
    }

    /// Inputs from another revision: items computed from them are stale.
    pub(crate) fn other_inputs() -> ContentDigest {
        ContentDigest::of_bytes(b"inputs v0")
    }

    pub(crate) fn checker(name: &str) -> CheckerId {
        CheckerId::new(name, 0).unwrap()
    }

    /// `audit::record`, the element a partial proof excludes.
    pub(crate) fn audit_record() -> ScopeElement {
        ScopeElement::Function(key("src/audit.ts", "record"))
    }

    /// `renameJoin`, an element inside the covered scope.
    pub(crate) fn rename_join() -> ScopeElement {
        ScopeElement::Function(key("src/workspace.ts", "renameJoin"))
    }

    /// `saveWorkspace#0` in `renameJoin`, a site inside the covered scope.
    pub(crate) fn save_workspace_site() -> ScopeElement {
        ScopeElement::Site(SiteKey::new(
            key("src/workspace.ts", "renameJoin"),
            SiteKind::Sink,
            "saveWorkspace",
            0,
        ))
    }

    pub(crate) fn all_assumptions() -> BTreeSet<AssumptionId> {
        AssumptionId::GUARD_PROOF.iter().copied().collect()
    }

    pub(crate) fn all_held() -> BTreeMap<AssumptionId, AssumptionCheck> {
        AssumptionId::GUARD_PROOF
            .iter()
            .map(|&a| (a, AssumptionCheck::Held))
            .collect()
    }

    /// A body for `obligation_a` under the current inputs, with coverage `Complete` and
    /// every optional field empty. The checker depends on the class.
    pub(crate) fn body(class: EvidenceClass) -> EvidenceBody {
        let checker_name = match class {
            EvidenceClass::ReproducedRegression | EvidenceClass::ReproducedViolation => "replay",
            EvidenceClass::BoundedCheckCompleted => "bounded",
            EvidenceClass::ConventionDeviation => "miner",
            EvidenceClass::EstablishedUnderModel
            | EvidenceClass::StaticCandidate
            | EvidenceClass::Conflict
            | EvidenceClass::Unknown => "perm-dataflow",
        };
        EvidenceBody {
            obligation: obligation_a(),
            class,
            checker: checker(checker_name),
            inputs_digest: current_inputs(),
            assumptions: BTreeSet::new(),
            assumption_checks: BTreeMap::new(),
            bounds: None,
            witness_extent: None,
            witness_trace: None,
            coverage: CoverageStatus::Complete,
            fact_origins: BTreeSet::new(),
            path_witness: None,
            near_misses: BTreeSet::new(),
            unknown_causes: BTreeSet::new(),
        }
    }

    pub(crate) fn item(body: EvidenceBody) -> EvidenceItem {
        EvidenceItem::new(body).unwrap()
    }
}
