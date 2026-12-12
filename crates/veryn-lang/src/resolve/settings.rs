//! Effective TypeScript resolution evidence shared across one snapshot.

use super::{
    ConfiguredEdges, require::LoaderHost, require_members::Namespaces, worker::ResolutionInputs,
};
use std::collections::BTreeSet;
use veryn_core::{
    canon::{ToCanonical, ValueWriter, Written, to_compact_string},
    id::{ContentDigest, RepoPath},
};

/// Explicit settings, including evidence for importers that may never be visited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolutionSettings {
    hop_limit: usize,
    configured: ConfiguredEdges,
    commonjs_hosts: BTreeSet<RepoPath>,
    namespaces: Namespaces,
}

impl ResolutionSettings {
    pub fn new(
        hop_limit: usize,
        configured: ConfiguredEdges,
        commonjs_hosts: impl IntoIterator<Item = RepoPath>,
        namespaces: Namespaces,
    ) -> Self {
        Self {
            hop_limit,
            configured,
            commonjs_hosts: commonjs_hosts.into_iter().collect(),
            namespaces,
        }
    }

    /// Only loader trust is importer-local. Forwarding can consult other edges.
    pub fn inputs<'a>(&'a self, importer: &'a RepoPath) -> ResolutionInputs<'a> {
        ResolutionInputs {
            importer,
            hop_limit: self.hop_limit,
            configured: &self.configured,
            host: if self.commonjs_hosts.contains(importer) {
                LoaderHost::StableCommonJs(importer)
            } else {
                LoaderHost::Unproven
            },
            namespaces: &self.namespaces,
        }
    }

    pub fn digest(&self) -> ContentDigest {
        ContentDigest::of_bytes(to_compact_string(self).as_bytes())
    }
}

impl ToCanonical for ResolutionSettings {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|object| {
            object.field("schema", "veryn.resolver/0");
            object.field("hop_limit", &(self.hop_limit as u64));
            object.field("configured", &self.configured);
            object.field("commonjs_hosts", &self.commonjs_hosts);
            object.field("namespaces", &self.namespaces);
        })
    }
}
