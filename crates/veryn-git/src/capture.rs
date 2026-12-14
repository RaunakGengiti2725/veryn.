//! Capture of one git worktree.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use veryn_core::id::RepoPath;
use veryn_core::snapshot::{CapturedPath, ProjectEntry, ProjectSnapshot};
use veryn_store::capture::{self, ProjectOptions};

use crate::base::{self, BasePolicy};
use crate::error::GitError;
use crate::git::Runtime;
use crate::overlay::{LinkTarget, LinkTargets, MAX_LINK_TARGET_BYTES, Overlay};
use crate::repo::{Head, Repository};

/// One capture of a git worktree: the state on disk, the `HEAD` tree it started from,
/// and the overlay between them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCapture {
    head: Head,
    base: ProjectSnapshot,
    overlay: Overlay,
    snapshot: ProjectSnapshot,
    link_targets: LinkTargets,
    gitlinks: BTreeSet<CapturedPath>,
    nested_repositories: BTreeSet<CapturedPath>,
}

impl GitCapture {
    /// What `HEAD` named. The base is this commit's tree.
    pub fn head(&self) -> &Head {
        &self.head
    }

    /// The `HEAD` tree as a snapshot, built from git objects alone: what directory
    /// capture returns for a pristine checkout of `HEAD`. Empty when `HEAD` is unborn.
    pub fn base(&self) -> &ProjectSnapshot {
        &self.base
    }

    /// The worktree as it is on disk now. This is what analysis reads, and it is
    /// always equal to [`veryn_store::capture::project`] on the same directory.
    pub fn snapshot(&self) -> &ProjectSnapshot {
        &self.snapshot
    }

    /// Replacements and tombstones that turn [`base`](Self::base) into
    /// [`snapshot`](Self::snapshot).
    pub fn overlay(&self) -> &Overlay {
        &self.overlay
    }

    /// The text of every worktree symlink that could be read. A symlink is captured
    /// as this text, like its blob in git, and never followed. The snapshot digest
    /// does not cover it; the overlay does.
    pub fn link_targets(&self) -> &LinkTargets {
        &self.link_targets
    }

    /// Submodule entries of the `HEAD` tree. The base lists nothing for them: their
    /// files are in another repository.
    pub fn gitlinks(&self) -> &BTreeSet<CapturedPath> {
        &self.gitlinks
    }

    /// Directories below the root that hold their own `.git`: checked-out submodules
    /// and nested repositories. Their files are captured from disk like any others, as
    /// directory capture does, so relative to the base they are replacements; this
    /// list names them so the descent is never silent. `HEAD` and history of a nested
    /// repository are not read.
    pub fn nested_repositories(&self) -> &BTreeSet<CapturedPath> {
        &self.nested_repositories
    }
}

/// Captures the git worktree whose top directory is `root`, with the policy at
/// `policy` (relative to `root`).
pub fn project(
    root: &Path,
    policy: &RepoPath,
    options: &ProjectOptions,
) -> Result<GitCapture, GitError> {
    capture(&Repository::open(root)?, policy, options)
}

/// [`project`] with the git lookup and deadlines of `runtime`.
#[doc(hidden)]
pub fn project_with(
    root: &Path,
    policy: &RepoPath,
    options: &ProjectOptions,
    runtime: &Runtime,
) -> Result<GitCapture, GitError> {
    capture(&Repository::open_with(root, runtime)?, policy, options)
}

/// [`project`] for a worktree that is already open.
pub fn capture(
    repository: &Repository,
    policy: &RepoPath,
    options: &ProjectOptions,
) -> Result<GitCapture, GitError> {
    let snapshot = capture::project(repository.root(), policy, options)?;
    let link_targets = read_links(repository.root(), &snapshot);
    let spelling = policy_spelling(repository.root(), policy, &snapshot);
    let base = base::build(
        repository.git(),
        repository.head(),
        (&snapshot, &link_targets),
        &BasePolicy {
            path: policy,
            spelling: &spelling,
        },
        options,
    )?;
    let overlay = Overlay::between((&base.snapshot, &base.links), (&snapshot, &link_targets));
    let nested_repositories = nested_repositories(&snapshot);
    Ok(GitCapture {
        head: repository.head().clone(),
        base: base.snapshot,
        overlay,
        snapshot,
        link_targets,
        gitlinks: base.gitlinks,
        nested_repositories,
    })
}

/// Reads the text of every symlink the snapshot lists, without following any. A link
/// whose directory no longer resolves inside the root, that is gone, or whose text is
/// too long, has no text.
fn read_links(root: &Path, snapshot: &ProjectSnapshot) -> LinkTargets {
    let mut links = LinkTargets::new();
    for (path, entry) in snapshot.entries() {
        // A symlink entry has a valid path, whose text is its exact name.
        if !matches!(entry, ProjectEntry::Symlink(_)) {
            continue;
        }
        let link = root.join(path.as_str());
        let inside = link
            .parent()
            .and_then(|parent| fs::canonicalize(parent).ok())
            .is_some_and(|parent| parent.starts_with(root));
        if !inside {
            continue;
        }
        let Ok(target) = fs::read_link(&link) else {
            continue;
        };
        let text = target.as_os_str().as_encoded_bytes();
        if text.len() as u64 <= MAX_LINK_TARGET_BYTES {
            links.insert(path.clone(), LinkTarget::new(text));
        }
    }
    links
}

/// Parents of every `.git` below the top, whether it is listed as an entry (a file,
/// as in a submodule or linked worktree) or as an excluded directory.
fn nested_repositories(snapshot: &ProjectSnapshot) -> BTreeSet<CapturedPath> {
    snapshot
        .entries()
        .keys()
        .chain(snapshot.excluded_dirs())
        .filter_map(|path| {
            let bytes = path.to_bytes();
            let parent = bytes.strip_suffix(b"/.git")?;
            Some(CapturedPath::from_bytes(parent))
        })
        .collect()
}

/// The path, relative to the root, of the directory entry the captured policy file
/// is: `policy` itself, unless the filesystem resolved it to another spelling (case on
/// a case-insensitive filesystem). Without a captured policy it is `policy`.
fn policy_spelling(root: &Path, policy: &RepoPath, snapshot: &ProjectSnapshot) -> Vec<u8> {
    let requested = policy.as_str().as_bytes().to_vec();
    if snapshot.policy().is_none() {
        return requested;
    }
    // Directory capture has checked that no component of the path is a symlink, so
    // resolving it changes spelling only.
    let Ok(resolved) = fs::canonicalize(root.join(policy.as_str())) else {
        return requested;
    };
    match resolved.strip_prefix(root) {
        Ok(relative) => relative.as_os_str().as_encoded_bytes().to_vec(),
        Err(_) => requested,
    }
}
