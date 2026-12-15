//! veryn-git: project snapshots captured from a git worktree (B1).
//!
//! [`project`] returns a [`GitCapture`] with three parts:
//! - the **snapshot**: the worktree as it is on disk now. It is produced by
//!   [`veryn_store::capture::project`] itself, so it equals directory capture of the
//!   same directory on every tree, with every rule of that capture (exclusions, size
//!   cap, root boundary, policy rules, invalid paths, nothing but grammar-route regular
//!   files opened). Untracked and ignored files are part of it: `.gitignore` hides
//!   nothing, because hiding a file from analysis must never be silent.
//! - the **base**: the `HEAD` tree as a snapshot, built from git objects alone. It
//!   equals the snapshot on a clean, full checkout whose files are byte for byte their
//!   blobs. It does not when git rewrote files on checkout (end-of-line conversion,
//!   clean/smudge filters: those files are replacements), when a submodule is checked
//!   out (its files are replacements), or when the checkout is sparse (the files left
//!   out are tombstones).
//! - the **overlay**: the replacements and tombstones that turn the base into the
//!   snapshot, computed by comparing captured content, never stat data.
//!
//! Symlinks are captured as their link text and never followed. The snapshot type
//! lists a symlink by route only, so the text is kept beside it
//! ([`GitCapture::link_targets`]) and compared in the overlay.
//!
//! # How git is read
//!
//! Through the user's `git` binary, not `gix`: `gix` always memory-maps repository
//! files, which invariant I2 forbids. Git 2.45 or newer must be in an absolute `PATH`
//! entry outside the capture root. All process handling is in the private module
//! `git`, so the choice can be reversed without touching capture.
//!
//! A hostile repository's `.git/config` can make some git commands run programs
//! (`core.fsmonitor`, hooks, `filter.*.clean`, a promisor remote's `uploadpack`). The
//! defence is to run only commands that never consult them, and to switch the rest off:
//! - Only `version`, `rev-parse`, `symbolic-ref`, `show-ref`, `ls-tree` and
//!   `cat-file --batch` are run. None reads the index, the worktree or attributes.
//!   `status`, `diff-files` and `ls-files` are never run; the worktree is compared with
//!   `HEAD` by this crate, from bytes it reads itself. Nothing is ever written.
//! - Git is never taken from the repository, and every git process has a deadline.
//!   Both rules are stated on [`Runtime`].
//! - The environment is empty except `PATH` and a fixed list: no user or system
//!   configuration, no lazy fetch, no replace objects, no optional locks, no prompt.
//!   Nothing is inherited, so `GIT_DIR` or `GIT_INDEX_FILE` exported by a hook cannot
//!   redirect a capture.
//! - Every command carries `core.fsmonitor=false`, a hooks path that holds no hooks and
//!   `protocol.allow=never`, which override the repository's configuration.
//!   Repository-derived arguments follow `--end-of-options`.
//! - Before any git process starts, the git directory is inspected without git, so
//!   the base cannot be filled from another repository. Which layouts are accepted
//!   and which are refused is stated in `src/confine.rs`, and in short on
//!   [`GitError::ExternalGitDir`], [`GitError::ExternalObjectStore`] and
//!   [`GitError::UnsupportedGitDirEntry`].
//! - `HEAD` is resolved to an object name once and every later read names that object.
//! - Output kept in memory is bounded, the entries of the tree listing are counted as
//!   they arrive and refused past [`MAX_TREE_ENTRIES`], and a blob is read only after
//!   git has confirmed the size its tree lists. A failed, killed or unintelligible
//!   command is a typed error.
//!
//! Git's ownership check stays in force and cannot be relaxed: `safe.directory` is
//! read only from user and system configuration, which are ignored here. A repository
//! owned by another user is therefore always refused, as
//! [`GitError::NotARepository`]: git's message is discarded, so this crate cannot
//! tell that refusal from any other.
//!
//! Residual risks:
//! - Git still parses the repository's own configuration, including files named by
//!   `include.path`, which may lie anywhere. It is read as configuration only: none of
//!   the commands above executes anything from it, and git's answer about its
//!   directories is compared with the inspection.
//! - A git process blocked on a hostile file is killed at its deadline, but not if
//!   this process dies first; it is then left behind. Only the git process itself is
//!   killed, not processes it started; the commands above start none. The helper
//!   threads that read git's output are not joined: they end when the pipe closes,
//!   which killing git causes unless another process still holds it.
//! - The worktree snapshot never depends on git: this crate reads it itself, inside
//!   the canonical root.
#![cfg(unix)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

mod base;
mod capture;
mod confine;
mod error;
mod git;
mod overlay;
mod repo;
mod tree;
pub mod watch;

#[doc(hidden)]
pub use capture::project_with;
pub use capture::{GitCapture, capture, project};
pub use error::GitError;
#[doc(hidden)]
pub use git::Runtime;
pub use git::{BLOB_DEADLINE, COMMAND_DEADLINE, LISTING_DEADLINE, MAX_TREE_ENTRIES};
pub use overlay::{
    LinkTarget, LinkTargets, MAX_LINK_TARGET_BYTES, Overlay, OverlayError, Replacement,
};
pub use repo::{Head, ObjectId, Repository};
