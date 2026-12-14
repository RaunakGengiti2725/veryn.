//! The base: the `HEAD` tree as a project snapshot, built from git objects alone.
//!
//! The base is what directory capture would return for a pristine checkout of `HEAD`
//! in this worktree. Each tree entry is handled by the rules of
//! [`veryn_store::capture::project`], with the tree in place of the directory walk:
//! 1. An entry below a directory whose name is excluded only lists that directory.
//! 2. The policy file is captured from its blob and not listed. Unlike the worktree
//!    policy, a base policy that cannot be captured (absent, a symlink, oversized, not
//!    UTF-8) is never an error: the base then has no policy and lists the entry like
//!    any other. Only the worktree decides whether a capture fails.
//! 3. A path that is not valid UTF-8, or has a backslash, is listed as invalid.
//! 4. Every other entry gets its route from the same classifier and fixed layers.
//! 5. A symlink entry is listed with its route. Its blob, the link text, is read when
//!    it is at most [`MAX_LINK_TARGET_BYTES`] and kept beside the snapshot.
//! 6. A grammar-route file over the size cap is listed as too large from the size the
//!    tree reports; its blob is not read. Otherwise its blob is read once.
//! 7. Every other route is listed and its blob is never read.
//!
//! A submodule entry (gitlink) has no files in this repository: it is reported in
//! [`Base::gitlinks`] and lists nothing, like the empty directory a checkout creates.
//!
//! The administrative `.git` entry at the top (a directory in the main worktree, a
//! file in a linked one) is in no tree. The base takes it from the worktree capture as
//! it is, so it never shows up as a difference.
//!
//! Tree paths are data only. Nothing here opens a worktree file, so a tree naming
//! `../x` or `.git/config` cannot cause a read outside the root; a path no checkout
//! could create (an empty, `.` or `..` segment, the same path twice, or a path that is
//! also a directory of another) is an error.

use std::collections::{BTreeMap, BTreeSet};

use veryn_core::id::{RepoPath, RepoPathError};
use veryn_core::snapshot::project::{InvalidPathReason, UnreadReason, route_for};
use veryn_core::snapshot::{
    CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, Route, SourceFile,
};
use veryn_store::capture::ProjectOptions;

use crate::error::GitError;
use crate::git::Git;
use crate::overlay::{LinkTarget, LinkTargets, MAX_LINK_TARGET_BYTES};
use crate::repo::Head;
use crate::tree::{self, Blobs, EntryKind, TreeEntry};

/// The base snapshot, its link texts, and the submodule entries of the `HEAD` tree.
pub(crate) struct Base {
    pub(crate) snapshot: ProjectSnapshot,
    pub(crate) links: LinkTargets,
    pub(crate) gitlinks: BTreeSet<CapturedPath>,
}

/// The policy file to look for in the tree.
pub(crate) struct BasePolicy<'a> {
    /// The policy path as requested; the base policy carries it.
    pub(crate) path: &'a RepoPath,
    /// The spelling of the directory entry the worktree capture resolved `path` to,
    /// when it captured a policy. On a case-insensitive filesystem it can differ
    /// from `path` in case. It is a fallback only; see [`policy_tree_path`].
    pub(crate) worktree_spelling: Option<&'a [u8]>,
}

/// The raw path of the tree entry that is the policy file, if the tree has one.
///
/// The entry spelled exactly as requested always wins, so a base whose tree holds
/// the requested path depends on git objects alone. Only when there is no such entry
/// is the worktree's spelling tried: directory capture identifies the policy by the
/// file the filesystem resolved, so on a case-insensitive filesystem a policy
/// committed as `Policy.toml` and requested as `policy.toml` is that file, and the
/// base must name the same one for a clean checkout to stay clean. Case is never
/// folded here: without a worktree spelling, another case is another file.
fn policy_tree_path<'a>(entries: &'a [TreeEntry], policy: &BasePolicy<'_>) -> Option<&'a [u8]> {
    let find = |wanted: &[u8]| {
        entries
            .iter()
            .map(|entry| entry.path.as_slice())
            .find(|path| *path == wanted)
    };
    find(policy.path.as_str().as_bytes()).or_else(|| policy.worktree_spelling.and_then(find))
}

/// Builds the base for `head`. The worktree capture supplies only the administrative
/// `.git` entry.
pub(crate) fn build(
    git: &Git,
    head: &Head,
    (worktree, worktree_links): (&ProjectSnapshot, &LinkTargets),
    policy: &BasePolicy<'_>,
    options: &ProjectOptions,
) -> Result<Base, GitError> {
    let mut listing = Listing::default();
    if let Some(commit) = head.commit() {
        let entries = tree::list(git, commit)?;
        check_paths(&entries)?;
        let policy_entry = policy_tree_path(&entries, policy);
        let mut blobs = Blobs::open(git)?;
        for entry in &entries {
            let is_policy = policy_entry == Some(entry.path.as_slice());
            listing.add(entry, &mut blobs, is_policy.then_some(policy.path), options)?;
        }
    }
    let admin = CapturedPath::from_bytes(b".git");
    if let Some(entry) = worktree.entries().get(&admin) {
        if let Some(link) = worktree_links.get(&admin) {
            listing.links.insert(admin.clone(), link.clone());
        }
        listing.entries.insert(admin, entry.clone());
    } else if worktree.excluded_dirs().contains(&admin) {
        listing.excluded_dirs.insert(admin);
    }
    let snapshot = ProjectSnapshot::new(listing.policy, listing.entries, listing.excluded_dirs)
        .map_err(GitError::BaseTree)?;
    Ok(Base {
        snapshot,
        links: listing.links,
        gitlinks: listing.gitlinks,
    })
}

/// Refuses a tree no checkout could create: the same path twice, or a path that is
/// also a directory of another path (a file `a` beside `a/b`).
fn check_paths(entries: &[TreeEntry]) -> Result<(), GitError> {
    let mut paths = BTreeSet::new();
    for entry in entries {
        if !paths.insert(entry.path.as_slice()) {
            return Err(GitError::TreePath(CapturedPath::from_bytes(&entry.path)));
        }
    }
    for entry in entries {
        let is_separator = |(at, byte): (usize, &u8)| (*byte == b'/').then_some(at);
        for at in entry.path.iter().enumerate().filter_map(is_separator) {
            if entry.path.get(..at).is_some_and(|dir| paths.contains(dir)) {
                return Err(GitError::TreePath(CapturedPath::from_bytes(&entry.path)));
            }
        }
    }
    Ok(())
}

#[derive(Default)]
struct Listing {
    policy: Option<PolicySource>,
    entries: BTreeMap<CapturedPath, ProjectEntry>,
    excluded_dirs: BTreeSet<CapturedPath>,
    links: LinkTargets,
    gitlinks: BTreeSet<CapturedPath>,
}

impl Listing {
    fn add(
        &mut self,
        entry: &TreeEntry,
        blobs: &mut Blobs,
        policy: Option<&RepoPath>,
        options: &ProjectOptions,
    ) -> Result<(), GitError> {
        let key = CapturedPath::from_bytes(&entry.path);
        let segments: Vec<&[u8]> = entry.path.split(|&b| b == b'/').collect();
        let Some((name, directories)) = segments.split_last() else {
            return Err(GitError::TreePath(key));
        };
        if segments
            .iter()
            .any(|segment| matches!(*segment, b"" | b"." | b".."))
        {
            return Err(GitError::TreePath(key));
        }
        let excluded = |name: &[u8]| {
            options
                .excluded_dir_names
                .iter()
                .any(|excluded| excluded.as_bytes() == name)
        };

        // The policy is captured wherever it is, as directory capture reads it before
        // the walk; an excluded directory above it is still listed.
        let is_policy = match policy {
            Some(path) => self.capture_policy(entry, blobs, path, options)?,
            None => false,
        };
        if let Some(depth) = directories.iter().position(|name| excluded(name)) {
            let top = segments.get(..=depth).unwrap_or(&segments).join(&b'/');
            self.excluded_dirs.insert(CapturedPath::from_bytes(&top));
            return Ok(());
        }
        if is_policy {
            return Ok(());
        }
        if entry.kind == EntryKind::Gitlink {
            if excluded(name) {
                self.excluded_dirs.insert(key.clone());
            }
            self.gitlinks.insert(key);
            return Ok(());
        }

        let listed = match RepoPath::from_bytes(&entry.path) {
            Err(RepoPathError::NonUtf8) => {
                ProjectEntry::InvalidPath(InvalidPathReason::NonUtf8Path)
            }
            Err(RepoPathError::Backslash) => {
                ProjectEntry::InvalidPath(InvalidPathReason::UnportablePath)
            }
            Err(_) => return Err(GitError::TreePath(key)),
            Ok(path) => {
                let route = route_for(&path, (options.classifier)(&path));
                match (entry.kind, route) {
                    (EntryKind::File, Route::Grammar(grammar)) => {
                        if entry.size > options.max_file_bytes {
                            ProjectEntry::Unread {
                                grammar,
                                reason: UnreadReason::TooLarge,
                            }
                        } else {
                            let bytes = blobs.read(&entry.id, entry.size)?;
                            ProjectEntry::Captured(SourceFile::new(grammar, bytes))
                        }
                    }
                    (EntryKind::File, route) => ProjectEntry::NotOpened(route),
                    (_, route) => {
                        if entry.size <= MAX_LINK_TARGET_BYTES {
                            let text = blobs.read(&entry.id, entry.size)?;
                            self.links.insert(key.clone(), LinkTarget::new(text));
                        }
                        ProjectEntry::Symlink(route)
                    }
                }
            }
        };
        self.entries.insert(key, listed);
        Ok(())
    }

    /// Captures the base policy from `entry` when it is a regular file within the cap
    /// holding UTF-8 text. Returns whether it was captured.
    fn capture_policy(
        &mut self,
        entry: &TreeEntry,
        blobs: &mut Blobs,
        policy: &RepoPath,
        options: &ProjectOptions,
    ) -> Result<bool, GitError> {
        if entry.kind != EntryKind::File || entry.size > options.max_file_bytes {
            return Ok(false);
        }
        let Ok(text) = String::from_utf8(blobs.read(&entry.id, entry.size)?) else {
            return Ok(false);
        };
        self.policy = Some(PolicySource::new(policy.clone(), text));
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::ObjectId;

    fn entry(path: &str) -> TreeEntry {
        TreeEntry {
            path: path.as_bytes().to_vec(),
            kind: EntryKind::File,
            id: ObjectId::from_hex("1".repeat(40).as_bytes()).unwrap(),
            size: 1,
        }
    }

    /// The matching order, independent of any filesystem.
    #[test]
    fn the_requested_policy_path_wins_and_case_is_never_folded() {
        let path = RepoPath::new("policy.toml").unwrap();
        let found = |entries: &[TreeEntry], worktree_spelling: Option<&[u8]>| {
            let policy = BasePolicy {
                path: &path,
                worktree_spelling,
            };
            policy_tree_path(entries, &policy).map(<[u8]>::to_vec)
        };
        let exact = [entry("a.ts"), entry("policy.toml")];
        let other_case = [entry("Policy.toml"), entry("a.ts")];
        let both = [entry("Policy.toml"), entry("policy.toml")];

        // The requested spelling, whatever the worktree says.
        for spelling in [None, Some(&b"POLICY.TOML"[..]), Some(b"Policy.toml")] {
            assert_eq!(found(&exact, spelling), Some(b"policy.toml".to_vec()));
            assert_eq!(found(&both, spelling), Some(b"policy.toml".to_vec()));
        }
        // Another case is another file unless the worktree resolved to exactly it.
        assert_eq!(found(&other_case, None), None);
        assert_eq!(found(&other_case, Some(b"POLICY.toml")), None);
        assert_eq!(found(&other_case, Some(b"policy.toml")), None);
        assert_eq!(
            found(&other_case, Some(b"Policy.toml")),
            Some(b"Policy.toml".to_vec())
        );
        assert_eq!(found(&[], Some(b"Policy.toml")), None);
    }
}
