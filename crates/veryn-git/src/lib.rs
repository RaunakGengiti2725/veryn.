//! veryn-git: project snapshots captured from a git worktree (B1).
//!
//! [`project`] returns a [`GitCapture`] with three parts:
//! - the **snapshot**: the worktree as it is on disk now. It is produced by
//!   [`veryn_store::capture::project`] itself, so it equals directory capture of the
//!   same directory on every tree, with every rule of that capture (exclusions, size
//!   cap, root boundary, policy rules, invalid paths, nothing but grammar-route regular
//!   files opened). Untracked and ignored files are part of it: `.gitignore` hides
//!   nothing, because hiding a file from analysis must never be silent.
//! - the **base**: the `HEAD` tree as a snapshot, built from git objects alone. On a
//!   clean checkout it equals the snapshot.
//! - the **overlay**: the replacements and tombstones that turn the base into the
//!   snapshot, computed by comparing captured content, never stat data.
//!
//! Symlinks are captured as their link text and never followed. The snapshot type
//! lists a symlink by route only, so the text is kept beside it
//! ([`GitCapture::link_targets`]) and compared in the overlay.
//!
//! # How git is read: the `git` binary, not `gix`
//!
//! Invariant I2 forbids memory-mapping mutable files, and spec §10.4 asks for none at
//! all. The plan named `gix` for this crate, so `gix` 0.91.0 (declared MSRV 1.95; it
//! builds on Rust 1.98.0) was examined first. Findings, from its sources:
//!
//! - Pack data, pack indexes and multi-pack indexes are always mapped
//!   (`gix-pack-0.78.0/src/lib.rs:66-90`, used at `src/data/file/init.rs:23`,
//!   `src/index/init.rs:29`, `src/multi_index/init.rs:26`).
//! - Loose objects are always mapped
//!   (`gix-odb-0.88.0/src/store_impls/loose/find.rs:187-211`).
//! - The commit-graph is always mapped (`gix-commitgraph-0.43.0/src/file/init.rs:232`).
//! - The index file is mapped whenever it is opened
//!   (`gix-index-0.59.0/src/file/init.rs:81`). The index is the one file here that git
//!   rewrites during normal work.
//! - `packed-refs` is mapped when larger than 32 KiB, except on Windows
//!   (`gix-ref-0.70.0/src/store/packed/buffer.rs:77-95`,
//!   `src/store/file/loose/mod.rs:112-114`). The threshold is a runtime setting
//!   (a setter on the ref store, `src/store/file/mod.rs:53`), not a feature.
//! - No cargo feature turns any of this off: the mapping crate is an unconditional
//!   dependency of `gix-pack`, `gix-odb`, `gix-ref`, `gix-commitgraph` and `gix-index`.
//!
//! So `gix` can be kept away from the index and from a mapped `packed-refs`, but never
//! from mapping: every object read maps a pack or a loose object file. Those files are
//! not rewritten in place by git, but a hostile or concurrent writer can truncate one,
//! and a fault on a mapped page ends the process instead of becoming a typed error. Its
//! smallest usable feature set (`sha1`) adds 87 crates, 91 with `index`; every licence
//! is on the allow list.
//!
//! Capture needs three read-only operations (resolve `HEAD`, list one tree, read
//! blobs), so this crate runs the user's `git` instead: no new dependency, no mapping
//! in this process, and git's own object and ref code. The cost is that `git` 2.45 or
//! newer must be on `PATH`; otherwise capture fails with [`GitError::GitUnavailable`]
//! or [`GitError::UnsupportedGit`]. All process handling is in one private module
//! (`git`), so the choice can be reversed without touching capture.
//!
//! # How git is run
//!
//! A hostile repository's `.git/config` can make some git commands run programs
//! (`core.fsmonitor`, hooks, `filter.*.clean`, a promisor remote's `uploadpack`). The
//! defence is to run only commands that never consult them, and to switch the rest off:
//! - Only `version`, `rev-parse`, `symbolic-ref`, `show-ref`, `ls-tree` and
//!   `cat-file --batch` are run. None reads the index, the worktree or attributes.
//!   `status`, `diff-files` and `ls-files` are never run; the worktree is compared with
//!   `HEAD` by this crate, from bytes it reads itself.
//! - The environment is empty except `PATH` and a fixed list: no user or system
//!   configuration, no lazy fetch, no replace objects, no optional locks, no prompt.
//!   Nothing is inherited, so `GIT_DIR` or `GIT_INDEX_FILE` exported by a hook cannot
//!   redirect a capture.
//! - Every command carries `core.fsmonitor=false`, `core.hooksPath=/dev/null` and
//!   `protocol.allow=never`, which override the repository's configuration.
//! - `HEAD` is resolved to an object name once and every later read names that object.
//! - Output kept in memory is bounded, and a blob is read only after git has confirmed
//!   the size its tree lists. A failed, killed or unintelligible command is a typed
//!   error.
//!
//! Nothing is ever written. Git's ownership check (`safe.directory`) stays in force; a
//! repository git refuses to open is reported as [`GitError::NotARepository`].
//!
//! Residual risks: the repository's own configuration is still read by git and can
//! change what git reads (`core.worktree`, `include.path`, object alternates). That can
//! change the base, never the worktree snapshot, which this crate reads itself inside
//! the canonical root.
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

mod base;
mod capture;
mod error;
mod git;
mod overlay;
mod repo;
mod tree;

#[doc(hidden)]
pub use capture::project_with;
pub use capture::{GitCapture, capture, project};
pub use error::GitError;
#[doc(hidden)]
pub use git::Runtime;
pub use git::{BLOB_DEADLINE, COMMAND_DEADLINE, LISTING_DEADLINE};
pub use overlay::{
    LinkTarget, LinkTargets, MAX_LINK_TARGET_BYTES, Overlay, OverlayError, Replacement,
};
pub use repo::{Head, ObjectId, Repository};
