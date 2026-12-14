//! Change discovery (B7): which paths of a worktree changed since the last look, and how
//! far that answer can be trusted.
//!
//! A [`Watcher`] keeps the last reconciled capture of one root (a
//! [`ProjectSnapshot`](veryn_core::snapshot::ProjectSnapshot) and its link texts) and
//! answers [`Watcher::reconcile`] with a sorted [`ChangeSet`] plus a [`Reliability`].
//! It is a synchronous state machine: no thread, no clock of its own, no process. It
//! reads nothing from git, so it works on any directory that directory capture accepts.
//!
//! # The equation
//!
//! After every successful [`Watcher::rescan`], and after every successful
//! [`Watcher::reconcile`] whose source delivered an event for every change, the tracked
//! snapshot equals what [`veryn_store::capture::project`] returns for the root at that
//! moment, and the link texts equal what git capture reads. The change set is the
//! difference between two such captures (B1's overlay comparison), never a list of
//! events. Tests state this as a property over random histories of file operations.
//!
//! # Decision core and event source
//!
//! The core takes three inputs and trusts none of them to say that something is clean:
//! - [`SourceEvent`]s from a [`ChangeSource`]. An event names a path that may have
//!   changed. Its kind is not recorded: the core looks at the path itself.
//! - Hints ([`Watcher::hint`]) from an agent that edited a path. A hint can only add a
//!   path to look at. It cannot remove one, and it cannot improve the reliability.
//! - The injected time of each reconciliation, used by the racy-timestamp rule below.
//!
//! # Reliability
//!
//! - [`Reliability::Trusted`]: the tracked state comes from a completed full rescan, a
//!   source is live, and it has reported no gap since. A reconcile reads only the
//!   pending paths. With none pending it reads nothing at all. `Trusted` means "no
//!   loss was signalled", not "fresh": see the staleness bound below.
//! - [`Reliability::Degraded`]: a source is live, but something since the last full
//!   rescan may have been missed (see [`DegradedReason`]). The next reconcile is a full
//!   rescan. If it completes while the source is still live, and no more racy files
//!   are found than may be pending, the state is `Trusted` again. If it fails the
//!   state is `Unknown(RescanFailed)`, and if racy files exceed the cap it is
//!   `Degraded(TooManyPaths)` until a later rescan finds them settled.
//! - [`Reliability::Unknown`]: there is nothing to build on. Either no full rescan has
//!   completed, or no source is live (see [`UnknownReason`]). Every reconcile is a full
//!   rescan. While no source is live, a rescan gives a correct answer for that moment
//!   and the state stays `Unknown`: with nobody watching, the answer is stale as soon as
//!   it is returned. Only [`SourceEvent::Started`] followed by a full rescan leads back
//!   to `Trusted`.
//!
//! The state only ever improves through a completed full rescan. Events and hints can
//! only lower it. A full rescan is exactly a cold capture: every candidate file is read
//! and hashed again.
//!
//! In `Trusted` state a file that received no event and no hint is not looked at. That
//! is the point of a watcher, and it means correctness in `Trusted` state rests on the
//! source delivering an event for every change. An event lost without a trace is found
//! only by the next full rescan, which is why every sign of doubt forces one and why a
//! caller that needs certainty (a publish check, CI) calls [`Watcher::rescan`].
//!
//! How long such a loss can go unnoticed is bounded by counting, not by a clock: after
//! [`WatchLimits::max_trusted_reconciles`] reconciles in a row that were answered
//! without a full capture, the next one is a full capture
//! ([`DegradedReason::StalenessBound`]). Between two full captures, `Trusted` says only
//! that no loss was signalled. A caller that must not publish a stale result calls
//! [`Watcher::rescan`] first.
//!
//! # Stat data is never proof
//!
//! No path is ever skipped because its `(mtime, size, inode)` looks unchanged. A
//! pending path is read and compared by content, so a touched file with the same bytes
//! is no change, and a file rewritten with the same size and timestamp is a change as
//! soon as it is read.
//!
//! The one use of a timestamp only adds work. A source may itself be built on stat data
//! (a polling watcher, a journal that crawls after it restarts) and then cannot see a
//! second write within one timestamp tick. So a file or symlink whose modification time
//! is not older than the injected reconcile time minus [`WatchLimits::racy_window`]
//! stays pending and is read again by the next reconcile, until a read finds it older.
//! This is the racy-git rule. The time passed in must come from the clock that stamps
//! files and be taken before the call; a time that runs backwards forces a full rescan.
//!
//! # What a pending path costs, and when it escalates
//!
//! Directory capture has no entry point for one path, so `refresh` repeats its rules for
//! a single non-directory entry (route, symlinks never followed, non-regular files
//! never opened, size cap, root boundary) and handles only cases it can prove equal to
//! a fresh capture. Everything else is escalated to a full capture in the same call:
//! a path that is a directory now (its subtree is unknown), an entry below a path that
//! is tracked as a non-directory, the policy file or anything above it, a path spelled
//! differently from its directory entry or reached through a symlink, a root that is
//! no longer a real directory, and any I/O error that is not plain absence. A path
//! that was a directory and is now a file or gone needs no escalation: everything
//! tracked below it is removed. Paths below an excluded directory name are dropped on
//! arrival, as capture never enters them.
//!
//! # Bounds
//!
//! Pending paths are capped ([`WatchLimits::max_pending_paths`]), as are the events
//! taken in one [`Watcher::poll`] and the events a [`QueueSource`] holds. Passing a cap
//! lowers the reliability, which costs one full rescan, instead of growing a set.
//!
//! # Event sources
//!
//! A source is anything that implements [`ChangeSource`]. This step ships
//! [`QueueSource`], a bounded in-memory queue: tests script it, and an operating-system
//! backend could fill it from its callback, behind a lock of its own. With no source at all the watcher is the
//! polling baseline: it stays `Unknown`, and every reconcile is a full rescan. That
//! needs no dependency and is always available.
//!
//! No operating-system backend is included. What was examined (December 2026):
//! - `notify` 9.0.0 (declared MSRV 1.91, builds on Rust 1.98.0). It always depends on
//!   `xxhash-rust` (BSL-1.0), and on Linux on `inotify` and `inotify-sys` (ISC). Neither
//!   licence is on this workspace's allow list. Every backend runs its own thread, and
//!   events arrive through a callback or channel, so a test of it waits on real time.
//!   The macOS backend binds the FSEvents C API through `objc2-core-services`. Lost
//!   events are reported as an event flagged for rescan on FSEvents (`MustScanSubDirs`,
//!   user or kernel dropped), inotify (`IN_Q_OVERFLOW`) and Windows; the kqueue backend
//!   reports none. That flag maps to [`SourceEvent::Overflow`].
//! - `watchman_client` 0.9.0 requires `tokio` with all features, which Tier-0 forbids,
//!   and needs a Watchman server that is not installed by default.
//! - Git's builtin fsmonitor daemon. A repository's `core.fsmonitor` may name a program,
//!   so honouring the repository's setting runs code the repository chose; B1 switches
//!   it off for every git command. Using the daemon would mean starting it ourselves
//!   and writing to the repository, and git's documentation of `core.fsmonitor` (git
//!   2.54) lists only Windows and macOS as supported platforms.
//!
//! A backend can be added behind [`ChangeSource`] without touching the core once one
//! passes the licence check or is written against the system API directly.

mod changes;
mod refresh;
mod reliability;
mod source;
mod watcher;

pub use changes::{Change, ChangeSet};
pub use reliability::{DegradedReason, Reliability, UnknownReason};
pub use source::{ChangeSource, QueueSource, Sequenced, SourceEvent};
pub use watcher::{MAX_PATH_BYTES, PathRejected, Reconciled, Scan, WatchLimits, Watcher};
