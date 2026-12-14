//! The answer of a reconciliation: what differs between two tracked captures.

use std::collections::BTreeMap;

use veryn_core::id::ContentDigest;
use veryn_core::snapshot::{CapturedPath, ProjectEntry, ProjectSnapshot};

use super::refresh::Tracked;
use crate::overlay::{Overlay, Replacement};

/// What happened at one path between two reconciliations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// The path was not listed before. Holds what is there now.
    Added(Replacement),
    /// The path was listed before and its item differs. Holds what is there now.
    Modified(Replacement),
    /// The path is no longer listed.
    Removed,
}

impl Change {
    /// What is at the path now, unless it was removed.
    pub fn replacement(&self) -> Option<&Replacement> {
        match self {
            Self::Added(replacement) | Self::Modified(replacement) => Some(replacement),
            Self::Removed => None,
        }
    }

    /// The digest of the new content: the bytes of a captured file, the text of a
    /// symlink, or the raw text of the policy file. `None` for a removal and for an
    /// item with no captured content (an entry that is listed but not read, an
    /// excluded directory).
    pub fn digest(&self) -> Option<ContentDigest> {
        match self.replacement()? {
            Replacement::Entry {
                entry: ProjectEntry::Captured(file),
                ..
            } => Some(*file.digest()),
            Replacement::Entry { link, .. } => link
                .as_ref()
                .map(|link| ContentDigest::of_bytes(link.bytes())),
            Replacement::ExcludedDir => None,
            Replacement::Policy(policy) => Some(*policy.raw_digest()),
        }
    }
}

/// Every path whose item differs between two reconciliations, in path order. Items are
/// those of B1's overlay: listed entries (with link text), excluded directories and
/// the policy file, compared as captured.
///
/// The overlay never takes an unknown text for an equal one, so a symlink whose text
/// could not be read is reported as modified by every reconciliation that reads it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChangeSet {
    changes: BTreeMap<CapturedPath, Change>,
}

impl ChangeSet {
    /// The difference from `old` to `new`.
    pub(super) fn between(old: &Tracked, new: &Tracked) -> Self {
        let overlay = Overlay::between((&old.snapshot, &old.links), (&new.snapshot, &new.links));
        let mut changes: BTreeMap<CapturedPath, Change> = overlay
            .tombstones()
            .iter()
            .map(|path| (path.clone(), Change::Removed))
            .collect();
        for (path, replacement) in overlay.replacements() {
            let change = if lists(&old.snapshot, path) {
                Change::Modified(replacement.clone())
            } else {
                Change::Added(replacement.clone())
            };
            changes.insert(path.clone(), change);
        }
        Self { changes }
    }

    /// The changes by path.
    pub fn changes(&self) -> &BTreeMap<CapturedPath, Change> {
        &self.changes
    }

    /// Whether nothing differs.
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// How many paths differ.
    pub fn len(&self) -> usize {
        self.changes.len()
    }
}

/// Whether the snapshot has an item at `path`: an entry, an excluded directory or the
/// policy file.
fn lists(snapshot: &ProjectSnapshot, path: &CapturedPath) -> bool {
    snapshot.entries().contains_key(path)
        || snapshot.excluded_dirs().contains(path)
        || snapshot
            .policy()
            .is_some_and(|policy| policy.path().as_str() == path.as_str())
}
