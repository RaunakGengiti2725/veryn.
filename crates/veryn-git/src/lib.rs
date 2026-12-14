//! veryn-git: project snapshots captured from a git worktree (B1).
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
//!   (`set_packed_buffer_mmap_threshold`, `src/store/file/mod.rs:53`), not a feature.
//! - No cargo feature turns any of this off: `memmap2` is an unconditional dependency
//!   of `gix-pack`, `gix-odb`, `gix-ref`, `gix-commitgraph` and `gix-index`.
//!
//! So `gix` can be held to "only immutable files are mapped" by never opening the index
//! and raising the `packed-refs` threshold, but never to "nothing is mapped". Its
//! smallest usable feature set (`sha1`) adds 87 crates, 91 with `index`; every licence
//! is on the allow list. Capture needs three read-only operations (resolve `HEAD`, list
//! one tree, read blobs), so this crate runs the user's `git` instead: no new
//! dependency, no mapping in this process, and git's own object and ref code. The cost
//! is that `git` must be on `PATH`; a missing binary is the typed error
//! [`GitError::GitUnavailable`].
//!
//! # How git is run
//!
//! Every command is read-only plumbing (`rev-parse`, `symbolic-ref`, `show-ref`,
//! `ls-tree`, `cat-file`), run in the capture root with:
//! - user and system configuration ignored, so results do not depend on the machine;
//! - variables that redirect git (`GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, object
//!   directories, namespace) removed, so a capture started from a hook still reads the
//!   repository at the root;
//! - no lazy fetch and every transport disabled, so a partial clone cannot reach the
//!   network or run a remote helper; no replace objects; no pager; no optional locks;
//!   fsmonitor off.
//!
//! The index is never read and nothing is ever written. Git's ownership check
//! (`safe.directory`) stays in force; a repository git refuses to open is reported as
//! [`GitError::NotARepository`].
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

mod error;
mod git;
mod repo;

pub use error::GitError;
pub use repo::{Head, ObjectId, Repository};
