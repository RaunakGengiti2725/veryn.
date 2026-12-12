//! The snapshot layer classifies all paths left unclaimed by the registry.
use veryn_core::{
    id::RepoPath,
    snapshot::{GrammarId, SourceRoute},
};
use veryn_lang::universal::{SourceKind, classify};

/// Source classifier for immutable project capture.
pub fn classify_project_path(path: &RepoPath) -> Option<SourceRoute> {
    match classify(path) {
        SourceKind::Grammar(g) => Some(SourceRoute::Grammar(GrammarId::new(g.id()).ok()?)),
        SourceKind::Declaration => Some(SourceRoute::Declaration),
        SourceKind::Unsupported(_) => None,
    }
}
