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
//! moment. The change set is the difference between two such captures (B1's overlay
//! comparison), never a list of events. Property tests state this over random
//! histories of file operations.
//!
//! # Inputs, none of which can say that something is clean
//!
//! - [`SourceEvent`]s from a [`ChangeSource`]: a path that may have changed. Events are
//!   numbered and a source says which number comes next, so a lost event shows as a
//!   gap even when it was the last one. A source also says which directory it watches.
//! - Hints ([`Watcher::hint`]) from an agent that edited a path. A hint only adds a
//!   path to walk to.
//! - The injected time of each reconciliation, for the racy-timestamp rule.
//!
//! # Reliability
//!
//! - [`Reliability::Trusted`]: a full rescan completed, a source is live for this
//!   root, and it reported no gap since. A reconcile reads only the pending paths.
//!   This means "no loss was signalled", not "fresh": an event lost without a trace
//!   is found only by a full capture, which
//!   [`WatchLimits::max_trusted_reconciles`] forces after that many reconciles
//!   without one. A caller that must not publish a stale result calls
//!   [`Watcher::rescan`]. The module of [`NotifySource`] states the contract for
//!   callers.
//! - [`Reliability::Degraded`]: a source is live but something may have been missed
//!   ([`DegradedReason`]). The next reconcile is a full rescan, after which the state
//!   is `Trusted` again if the source is still live and few enough files are racy.
//! - [`Reliability::Unknown`]: no full rescan has completed, or no source is live
//!   ([`UnknownReason`]). Every reconcile is a full rescan. Without a live source the
//!   state stays `Unknown`: this is the polling baseline, always available.
//!
//! Only a completed full rescan improves the state. Events and hints only lower it.
//!
//! A step that publishes results must itself compare the inputs it publishes for with
//! the ones on disk and swap only if they match: by a rescan, a full capture of those
//! inputs, or hints it knows to be complete. It must never stamp a result as current
//! from a `Trusted` reconcile alone.
//!
//! # Stat data is never proof
//!
//! No path is skipped because its `(mtime, size, inode)` looks unchanged: a pending
//! path is read and compared by content. A timestamp only adds work: a file whose
//! modification time is not older than the reconcile time minus
//! [`WatchLimits::racy_window`] stays pending until a read finds it older (the
//! racy-git rule), because a source built on stat data cannot see a second write
//! within one timestamp tick.
//!
//! # Costs worth knowing
//!
//! A reconcile from single paths is a walk to each pending path. The `refresh` module
//! lists when a walk hands over to a full capture; the cases that surprise are:
//! - any event for a directory, a symlink, or a file that is not a plain readable
//!   regular file;
//! - a tree that holds a hard-linked source file: every reconcile is a full capture;
//! - more pending paths than [`WatchLimits::max_pending_paths`], as after a build or
//!   a package install;
//! - a file stamped in the future, which never leaves the racy window.
//!
//! Every reconcile, also an idle one, examines the root and reads the policy file.
//!
//! Not seen until the next full capture: a write through a name outside the root to a
//! file that got its second name after the last capture, and a second name whose own
//! event never arrives.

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
