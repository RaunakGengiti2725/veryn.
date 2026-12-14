//! The worktree overlay: what differs between the base (`HEAD`) and the worktree.
//!
//! Both sides are reduced to one map from path to item: every listed entry, every
//! excluded directory, and the policy file. Within one snapshot these never share a
//! path. The overlay is the difference of the two maps:
//! - a *replacement* for every path whose worktree item is new or differs from the
//!   base item (an edited, added or untracked file, a retargeted symlink, a new
//!   excluded directory, an edited policy);
//! - a *tombstone* for every path the base has and the worktree does not.
//!
//! Applying the overlay to the base gives back the worktree snapshot exactly
//! ([`Overlay::apply`]). An empty overlay means the worktree snapshot is the base. The
//! converse does not hold: a symlink that only changed its text is a replacement
//! although the two snapshots, which list a symlink by route, are equal.
//!
//! Items are compared as captured, never by `(mtime, size, inode)`: a grammar-route
//! file by the bytes read from the worktree against the bytes of its blob, a symlink
//! by its link text. Neither git's index nor its stat cache is consulted, so a file
//! changed without a visible stat change (the racy-git case) is a replacement like any
//! other edit. Staging changes nothing: the overlay is relative to `HEAD`.
//!
//! Consequences worth knowing:
//! - Bytes are raw on both sides. Git's end-of-line conversion and clean/smudge
//!   filters are not applied, so a file the checkout rewrote (`core.autocrlf`, LFS)
//!   is a replacement although `git status` calls it clean.
//! - A symlink whose text could not be read, or is longer than
//!   [`MAX_LINK_TARGET_BYTES`], is always a replacement, even when the base has the
//!   same entry: an unknown text is never assumed equal.
//! - A file git leaves out of the worktree on purpose (sparse checkout) is a tombstone
//!   like any other missing file. The overlay describes the disk, not git's intent.
//! - An entry that capture lists without opening (documentation, metadata, unknown
//!   suffixes) is compared by its route, so editing it produces no replacement.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use veryn_core::id::ContentDigest;
use veryn_core::snapshot::{
    CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, ProjectSnapshotError,
};

/// Longest symlink text that is kept, in bytes. A longer one is recorded as unread.
pub const MAX_LINK_TARGET_BYTES: u64 = 4096;

/// The text of a symbolic link: the bytes of its blob in git, or what `readlink`
/// returns in the worktree. The link is never followed.
#[derive(Clone, PartialEq, Eq)]
pub struct LinkTarget(Arc<[u8]>);

impl LinkTarget {
    pub(crate) fn new(bytes: impl Into<Arc<[u8]>>) -> Self {
        Self(bytes.into())
    }

    /// The link text.
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// Plain BLAKE3 of the link text.
    pub fn digest(&self) -> ContentDigest {
        ContentDigest::of_bytes(&self.0)
    }
}

impl fmt::Debug for LinkTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LinkTarget({:?})", self.0.escape_ascii().to_string())
    }
}

/// Link texts by path. A symlink entry with no text here could not be read or is
/// longer than [`MAX_LINK_TARGET_BYTES`].
pub type LinkTargets = BTreeMap<CapturedPath, LinkTarget>;

/// What the worktree has at a path where it differs from the base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Replacement {
    /// A listed entry.
    Entry {
        /// The entry as the worktree snapshot lists it.
        entry: ProjectEntry,
        /// The link text, for a symlink whose text was read.
        link: Option<LinkTarget>,
    },
    /// The top of an excluded directory subtree.
    ExcludedDir,
    /// The policy file.
    Policy(PolicySource),
}

impl Replacement {
    /// A symlink whose text is not known. It is never equal to anything, itself
    /// included: two unknown texts cannot be shown to be the same.
    fn is_unread_link(&self) -> bool {
        matches!(
            self,
            Self::Entry {
                entry: ProjectEntry::Symlink(_),
                link: None
            }
        )
    }
}

/// Why an overlay cannot be applied to a base.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OverlayError {
    /// The result would have two policy files. This cannot happen with the base the
    /// overlay was computed from.
    #[error("two policy files: '{0}' and '{1}'")]
    TwoPolicies(CapturedPath, CapturedPath),
    /// The result is not a snapshot. No overlay this crate computes can cause it,
    /// whatever base it is applied to: every item it carries came out of a valid
    /// snapshot. The variant exists so that applying never panics.
    #[error(transparent)]
    Snapshot(#[from] ProjectSnapshotError),
}

/// Replacements and tombstones that turn the base into the worktree.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Overlay {
    replacements: BTreeMap<CapturedPath, Replacement>,
    tombstones: BTreeSet<CapturedPath>,
}

impl Overlay {
    /// The difference from `base` to `worktree`, each with its link texts.
    pub(crate) fn between(
        base: (&ProjectSnapshot, &LinkTargets),
        worktree: (&ProjectSnapshot, &LinkTargets),
    ) -> Self {
        let base = items(base.0, Some(base.1));
        let worktree = items(worktree.0, Some(worktree.1));
        let tombstones = base
            .keys()
            .filter(|path| !worktree.contains_key(*path))
            .cloned()
            .collect();
        let replacements = worktree
            .into_iter()
            .filter(|(path, item)| base.get(path) != Some(item) || item.is_unread_link())
            .collect();
        Self {
            replacements,
            tombstones,
        }
    }

    /// Worktree items that are new or differ from the base, by path.
    pub fn replacements(&self) -> &BTreeMap<CapturedPath, Replacement> {
        &self.replacements
    }

    /// Paths the base has and the worktree does not.
    pub fn tombstones(&self) -> &BTreeSet<CapturedPath> {
        &self.tombstones
    }

    /// Whether the worktree is the base.
    pub fn is_empty(&self) -> bool {
        self.replacements.is_empty() && self.tombstones.is_empty()
    }

    /// The snapshot that results from applying this overlay to `base`. With the base
    /// it was computed from, that is the worktree snapshot.
    pub fn apply(&self, base: &ProjectSnapshot) -> Result<ProjectSnapshot, OverlayError> {
        let mut items = items(base, None);
        for path in &self.tombstones {
            items.remove(path);
        }
        for (path, replacement) in &self.replacements {
            items.insert(path.clone(), replacement.clone());
        }
        let mut policy: Option<(CapturedPath, PolicySource)> = None;
        let mut entries = BTreeMap::new();
        let mut excluded_dirs = BTreeSet::new();
        for (path, item) in items {
            match item {
                Replacement::Entry { entry, .. } => {
                    entries.insert(path, entry);
                }
                Replacement::ExcludedDir => {
                    excluded_dirs.insert(path);
                }
                Replacement::Policy(source) => {
                    if let Some((first, _)) = policy {
                        return Err(OverlayError::TwoPolicies(first, path));
                    }
                    policy = Some((path, source));
                }
            }
        }
        let policy = policy.map(|(_, source)| source);
        Ok(ProjectSnapshot::new(policy, entries, excluded_dirs)?)
    }
}

/// One snapshot as a map from path to item. Without `links`, entries carry no text.
fn items(
    snapshot: &ProjectSnapshot,
    links: Option<&LinkTargets>,
) -> BTreeMap<CapturedPath, Replacement> {
    let mut items = BTreeMap::new();
    for (path, entry) in snapshot.entries() {
        let item = Replacement::Entry {
            entry: entry.clone(),
            link: links.and_then(|links| links.get(path)).cloned(),
        };
        items.insert(path.clone(), item);
    }
    for path in snapshot.excluded_dirs() {
        items.insert(path.clone(), Replacement::ExcludedDir);
    }
    if let Some(policy) = snapshot.policy() {
        items.insert(
            CapturedPath::from_bytes(policy.path().as_str().as_bytes()),
            Replacement::Policy(policy.clone()),
        );
    }
    items
}

#[cfg(test)]
mod tests {
    use veryn_core::id::RepoPath;
    use veryn_core::snapshot::Route;

    use super::*;

    fn key(path: &str) -> CapturedPath {
        CapturedPath::from_bytes(path.as_bytes())
    }

    fn policy(path: &str, text: &str) -> PolicySource {
        PolicySource::new(RepoPath::new(path).unwrap(), text)
    }

    fn unknown(path: &str) -> (CapturedPath, ProjectEntry) {
        let suffix = path.rsplit_once('.').map(|(_, suffix)| suffix.to_owned());
        (
            key(path),
            ProjectEntry::NotOpened(Route::Unknown { suffix }),
        )
    }

    fn snapshot(
        policy: Option<PolicySource>,
        entries: &[&str],
        excluded: &[&str],
    ) -> ProjectSnapshot {
        ProjectSnapshot::new(
            policy,
            entries.iter().map(|path| unknown(path)).collect(),
            excluded.iter().map(|path| key(path)).collect(),
        )
        .unwrap()
    }

    #[test]
    fn the_difference_applied_to_the_base_is_the_worktree() {
        let none = LinkTargets::new();
        let base = snapshot(
            Some(policy("policy.toml", "a")),
            &["a.x", "b.x", "dir"],
            &["t"],
        );
        // `dir` became a directory, `t` a file, the policy moved, `b.x` went away.
        let worktree = snapshot(
            Some(policy("conf/policy.toml", "a")),
            &["a.x", "dir/in.x", "t", "policy.toml"],
            &["node_modules"],
        );
        let overlay = Overlay::between((&base, &none), (&worktree, &none));
        let tombstones: Vec<_> = overlay.tombstones().iter().map(|p| p.as_str()).collect();
        assert_eq!(tombstones, ["b.x", "dir"]);
        let replaced: Vec<_> = overlay.replacements().keys().map(|p| p.as_str()).collect();
        assert_eq!(
            replaced,
            [
                "conf/policy.toml",
                "dir/in.x",
                "node_modules",
                "policy.toml",
                "t"
            ]
        );
        assert_eq!(overlay.apply(&base).unwrap(), worktree);

        let same = Overlay::between((&base, &none), (&base, &none));
        assert!(same.is_empty());
        assert_eq!(same.apply(&base).unwrap(), base);
    }

    #[test]
    fn link_text_alone_makes_a_replacement() {
        let (path, _) = unknown("link");
        let entries: BTreeMap<_, _> = [(
            path.clone(),
            ProjectEntry::Symlink(Route::Unknown { suffix: None }),
        )]
        .into();
        let snapshot = ProjectSnapshot::new(None, entries, BTreeSet::new()).unwrap();
        let old: LinkTargets = [(path.clone(), LinkTarget::new(*b"old"))].into();
        let new: LinkTargets = [(path.clone(), LinkTarget::new(*b"new"))].into();
        assert!(Overlay::between((&snapshot, &old), (&snapshot, &old)).is_empty());
        let overlay = Overlay::between((&snapshot, &old), (&snapshot, &new));
        assert!(overlay.tombstones().is_empty());
        let Some(Replacement::Entry {
            link: Some(link), ..
        }) = overlay.replacements().get(&path)
        else {
            panic!("{overlay:?}");
        };
        assert_eq!(link.bytes(), b"new");
        assert_eq!(link.digest(), ContentDigest::of_bytes(b"new"));
        // Unreadable text is a difference: on one side, and on both.
        let unread = LinkTargets::new();
        for base in [&old, &unread] {
            let overlay = Overlay::between((&snapshot, base), (&snapshot, &unread));
            assert_eq!(
                overlay.replacements().get(&path),
                Some(&Replacement::Entry {
                    entry: ProjectEntry::Symlink(Route::Unknown { suffix: None }),
                    link: None
                })
            );
            assert_eq!(overlay.apply(&snapshot).unwrap(), snapshot);
        }
    }

    #[test]
    fn an_overlay_from_another_base_can_be_refused() {
        let none = LinkTargets::new();
        let base = snapshot(None, &["a.x"], &[]);
        let worktree = snapshot(Some(policy("p/policy.toml", "")), &["a.x"], &[]);
        let overlay = Overlay::between((&base, &none), (&worktree, &none));
        let other = snapshot(Some(policy("policy.toml", "")), &[], &[]);
        assert_eq!(
            overlay.apply(&other),
            Err(OverlayError::TwoPolicies(
                key("p/policy.toml"),
                key("policy.toml")
            ))
        );
        // A tombstone for a path the other base lacks changes nothing.
        let clash = snapshot(None, &["x"], &[]);
        let overlay = Overlay::between(
            (&base, &none),
            (&snapshot(None, &["a.x", "y/z"], &[]), &none),
        );
        assert_eq!(
            overlay.apply(&clash).unwrap(),
            snapshot(None, &["x", "y/z"], &[])
        );
    }
}
