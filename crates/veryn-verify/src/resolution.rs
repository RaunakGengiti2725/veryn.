//! Owned evidence from the opt-in resolution methods on [crate::cold::Driver].

use std::collections::BTreeMap;
use veryn_core::id::{ContentDigest, RepoPath};
use veryn_lang::resolve::{classified::ClassifiedFailure, worker::WorkerBatch};

/// Results ordered by captured path, including importers that could not be lowered.
#[derive(Debug, PartialEq, Eq)]
pub struct ResolutionBatch {
    /// Digest of the complete settings, including unused evidence.
    pub settings_digest: ContentDigest,
    pub outcomes: BTreeMap<RepoPath, Result<WorkerBatch, ClassifiedFailure>>,
}

/// Batch-wide failures. Individual frontend failures remain in the batch.
#[derive(Debug, thiserror::Error)]
pub enum ResolutionError {
    #[error(transparent)]
    Policy(#[from] crate::policy::PolicyError),
    #[error("could not start resolution worker: {0}")]
    Spawn(#[source] std::io::Error),
    #[error("resolution worker panicked outside file recovery")]
    Join,
}
