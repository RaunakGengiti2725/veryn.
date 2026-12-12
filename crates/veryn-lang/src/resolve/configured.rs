//! Explicit configuration dependencies supplied by the caller.

use super::Request;
use std::collections::{BTreeMap, BTreeSet};
use veryn_core::id::RepoPath;

/// Collect exact (importer, semantic specifier) pairs for one lookup or batch.
/// Repeated pairs are idempotent. All requested names on a marked edge
/// depend on configuration, regardless of what a path search would find.
/// No configuration is inferred from the snapshot.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ConfiguredEdges(BTreeMap<RepoPath, BTreeSet<String>>);

impl veryn_core::canon::ToCanonical for ConfiguredEdges {
    fn write_canonical(
        &self,
        out: veryn_core::canon::ValueWriter<'_>,
    ) -> veryn_core::canon::Written {
        out.value(&self.0)
    }
}

impl FromIterator<(RepoPath, String)> for ConfiguredEdges {
    fn from_iter<I: IntoIterator<Item = (RepoPath, String)>>(pairs: I) -> Self {
        let mut edges = Self::default();
        for (importer, specifier) in pairs {
            edges.0.entry(importer).or_default().insert(specifier);
        }
        edges
    }
}

impl ConfiguredEdges {
    pub(super) fn request<'a>(&self, importer: &RepoPath, specifier: &'a str) -> Request<'a> {
        if self
            .0
            .get(importer)
            .is_some_and(|specs| specs.contains(specifier))
        {
            Request::Configured
        } else {
            Request::Script(specifier)
        }
    }
}
