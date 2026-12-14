//! Capture of one git worktree.

use std::collections::BTreeSet;
use std::path::Path;

use veryn_core::id::RepoPath;
use veryn_core::snapshot::{CapturedPath, ProjectSnapshot};
use veryn_store::capture::{self, ProjectOptions};

use crate::base;
use crate::error::GitError;
use crate::repo::{Head, Repository};

/// One capture of a git worktree: the state on disk, and the `HEAD` tree it started
/// from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCapture {
    head: Head,
    base: ProjectSnapshot,
    snapshot: ProjectSnapshot,
    gitlinks: BTreeSet<CapturedPath>,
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

    /// Submodule entries of the `HEAD` tree. The base lists nothing for them.
    pub fn gitlinks(&self) -> &BTreeSet<CapturedPath> {
        &self.gitlinks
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

/// [`project`] for a worktree that is already open.
pub fn capture(
    repository: &Repository,
    policy: &RepoPath,
    options: &ProjectOptions,
) -> Result<GitCapture, GitError> {
    let snapshot = capture::project(repository.root(), policy, options)?;
    let base = base::build(
        repository.git(),
        repository.head(),
        &snapshot,
        policy,
        options,
    )?;
    Ok(GitCapture {
        head: repository.head().clone(),
        base: base.snapshot,
        snapshot,
        gitlinks: base.gitlinks,
    })
}
