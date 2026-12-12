//! Snapshot-local function identities for indexed import calls.

use super::{
    ConfiguredEdges,
    graph::{ExportFailure, ExportGraph, Lookup},
};
use crate::symbols::{Call, ImportEligibility};
use veryn_core::{id::RepoPath, ir::Callee};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallResolution {
    pub call: Call,
    /// Ineligible sites have no lookup. A failed lookup retains its trace.
    pub lookup: Option<Lookup>,
}

impl ExportGraph<'_> {
    /// Resolve the snapshot's own sites in index order, before policy
    /// classification. Only an unavailable importer fails the entire batch.
    /// A function key alone cannot authorize a call in the lowered IR.
    pub fn resolve_calls(
        &self,
        importer: &RepoPath,
        hop_limit: usize,
    ) -> Result<Vec<CallResolution>, ExportFailure> {
        self.resolve_calls_with_configured(importer, hop_limit, &ConfiguredEdges::default())
    }

    /// Apply configuration dependencies only to eligible import lookups.
    pub fn resolve_calls_with_configured(
        &self,
        importer: &RepoPath,
        hop_limit: usize,
        configured: &ConfiguredEdges,
    ) -> Result<Vec<CallResolution>, ExportFailure> {
        let symbols = self.importer_index(importer)?;
        Ok(symbols
            .calls
            .iter()
            .map(|call| {
                let lookup = match &call.resolved {
                    Some(Callee::Import {
                        specifier,
                        imported_name,
                        ..
                    }) if call.import_eligibility == ImportEligibility::Eligible => {
                        Some(self.resolve_with_configured(
                            importer,
                            specifier,
                            imported_name,
                            hop_limit,
                            configured,
                        ))
                    }
                    _ => None,
                };
                CallResolution {
                    call: call.clone(),
                    lookup,
                }
            })
            .collect())
    }
}
