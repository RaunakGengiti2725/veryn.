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
//!   changed. Its kind is not recorded: the core looks at the path itself. Events are
//!   numbered, and a source says what number comes next, so that a lost event shows
//!   as a gap even when it was the last one.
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
//! never opened, size cap, root boundary). It is never cleverer than capture: it
//! answers only where what it reads proves the answer equal to a fresh capture, and
//! otherwise the same call becomes a full capture. It hands over when
//! - the root as it was given no longer resolves to the path the watcher was made for
//!   (a full capture then fails), or the directory there is another one than at the
//!   last full capture (a source that started before that counts as failed);
//! - the policy file is another file than at the last full capture (replaced by a
//!   rename, removed, created), holds other bytes than were captured (rewritten in
//!   place), is no longer a regular file with one name, or a pending path is that
//!   file under another name;
//! - a directory above a pending path is a symlink, a file, or is not listed in its
//!   parent under exactly the bytes of its name (another case or Unicode normal form
//!   on a filesystem that folds them);
//! - a tracked item is missing from a directory the look reads and is not pending
//!   itself, which is the trace of a deletion reported under another spelling;
//! - a pending path is a directory now (its subtree is unknown), lies below a path
//!   tracked as a non-directory, is a regular file with a second hard link, or is a
//!   symlink that leads to a regular file inside the root (whoever reported it may
//!   have written through it; a symlink that leads nowhere, to a directory or out
//!   of the root is only its own text);
//! - anything it needs to read fails with an error other than plain absence.
//!
//! A path that was a directory and is now a file or gone needs no hand-over:
//! everything tracked below it is removed.
//!
//! A path below a directory with an excluded name is not dropped on its text alone,
//! since capture excludes only a real directory listed under exactly that name. Such
//! a path is kept as a probe. A probe is clean if the directory with the excluded
//! name is real and already tracked as excluded, or if nothing is there and nothing
//! was, and if the path itself is neither a regular file with a second hard link nor
//! a symlink to a file inside the root: either may be another way to a listed file.
//! Otherwise the reconcile is a full capture. A probe costs a `stat` or two and reads
//! nothing, so probes have a limit of their own
//! ([`WatchLimits::max_probe_paths`], 65,536): a build that writes thousands of files
//! below `target` between two reconciles stays a look at single paths, and one that
//! writes more than the limit costs one full capture.
//!
//! # Costs worth knowing
//!
//! - A file with more than one hard link can change through a name that raises no
//!   event for the name that is tracked. So a pending regular file with a second
//!   name always makes the reconcile a full capture, whatever its route, and so does
//!   a path reported below an excluded directory that is such a file. After every
//!   full capture, files whose content is listed and that have a second name stay
//!   pending. While a tree holds a hard-linked source file, every reconcile is
//!   therefore a full capture. What remains unseen until the next full capture
//!   (the staleness bound limits how long): a write through a name outside the root
//!   to a file that got its second name after the last full capture; and a second
//!   name made below an excluded directory, or anywhere, whose own event never
//!   arrives.
//! - Every reconcile, also one with nothing pending, examines the root (one `stat`)
//!   and reads the policy file (at most the size cap) to compare it with the captured
//!   one. Another directory at the root's path, another file at the policy path, or
//!   other bytes in it, makes the reconcile a full capture.
//! - A source says which directory it watches ([`ChangeSource::watched_root`]). One
//!   that watches another directory than the root, because the root was moved away
//!   and a new one made at its path, is not live for this root: the state is
//!   `Unknown(SourceFailed)` until a source for the new directory starts. A source
//!   that cannot say is judged by the order of events alone, and a swap after its
//!   `Started` arrived goes unnoticed.
//! - A file whose timestamp lies in the future never leaves the racy window, so it
//!   is read again by every reconcile. More racy files than may be pending (a fresh
//!   checkout scanned at once, or many files stamped in the future) make the state
//!   `Degraded(TooManyPaths)` after the capture, and every reconcile a full capture,
//!   until a capture finds few enough. This fails closed, at the price of the
//!   watcher being no faster than a cold run for as long as it lasts.
//! - Events for a directory (not below an excluded name) make the reconcile a full
//!   capture. A backend that reports directory metadata changes often will see few
//!   reconciles answered from single paths.
//!
//! # Bounds
//!
//! Pending paths ([`WatchLimits::max_pending_paths`]) and probes
//! ([`WatchLimits::max_probe_paths`]) are capped, as are the events taken in one
//! [`Watcher::poll`] and the events a [`QueueSource`] holds. Passing a cap lowers the reliability, which costs one full rescan, instead
//! of growing a set.
//!
//! # Event sources
//!
//! A source is anything that implements [`ChangeSource`]:
//! - [`NotifySource`] watches the root through the operating system (FSEvents on
//!   macOS, inotify on Linux, `ReadDirectoryChangesW` on Windows) by way of the
//!   `notify` crate. Its module docs say what each backend reports when it loses
//!   events and what it cannot see at all.
//! - [`QueueSource`] is a bounded in-memory queue: tests script it, and
//!   `NotifySource` is one behind a lock.
//! - With no source at all the watcher is the polling baseline: it stays `Unknown`,
//!   and every reconcile is a full rescan. That is always available.
//!
//! What else was examined (December 2026):
//! - `notify` 9.0.0 always depends on `xxhash-rust` (BSL-1.0), which is not on this
//!   workspace's licence allow list. 8.2.2 does not; on Linux it needs `inotify` and
//!   `inotify-sys` (ISC), which the allow list gained for it.
//! - `watchman_client` 0.9.0 requires `tokio` with all features, which Tier-0 forbids,
//!   and needs a Watchman server that is not installed by default.
//! - Git's builtin fsmonitor daemon. A repository's `core.fsmonitor` may name a program,
//!   so honouring the repository's setting runs code the repository chose; B1 switches
//!   it off for every git command. Using the daemon would mean starting it ourselves
//!   and writing to the repository, and git's documentation of `core.fsmonitor` (git
//!   2.54) lists only Windows and macOS as supported platforms.

mod changes;
mod notify_source;
mod refresh;
mod reliability;
mod source;
mod watcher;

pub use changes::{Change, ChangeSet};
pub use notify_source::{DEFAULT_QUEUE_EVENTS, NotifyError, NotifySource};
pub use reliability::{DegradedReason, Reliability, UnknownReason};
pub use source::{ChangeSource, QueueSource, RootIdentity, Sequenced, SourceEvent};
pub use watcher::{MAX_PATH_BYTES, PathRejected, Reconciled, Scan, WatchLimits, Watcher};
