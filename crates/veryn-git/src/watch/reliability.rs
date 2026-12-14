//! How far a watcher's answer can be trusted. See the module docs for the rules.

/// The reliability of a [`Watcher`](super::Watcher). Only `Trusted` allows a reconcile
/// that reads less than everything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reliability {
    /// A full rescan completed, a source is live, and it reported no gap since. This
    /// says that no loss was signalled, not that the tracked state is fresh.
    Trusted,
    /// A source is live, but something may have been missed since the last full rescan.
    /// The next reconcile is a full rescan. It restores `Trusted` if it completes, the
    /// source is still live, and no more racy files are found than may be pending.
    Degraded(DegradedReason),
    /// No full rescan has completed, or no source is live. Every reconcile is a full
    /// rescan, and without a live source the state stays `Unknown` after it.
    Unknown(UnknownReason),
}

/// Why a watcher with a live source no longer trusts its pending paths. The first
/// reason since the last full rescan is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DegradedReason {
    /// The source started or restarted: what happened before is not known.
    SourceStarted,
    /// The source reported that it lost events.
    Overflow,
    /// An event did not carry the sequence number that follows the previous one.
    SequenceGap,
    /// The source reported something it could not describe.
    UnrecognizedEvent,
    /// An event named a path outside the root.
    PathOutsideRoot,
    /// An event named the root itself or a path that is not a repository path (not
    /// UTF-8, a backslash, a `.` or `..` segment, or too long).
    UnusablePath,
    /// More paths were pending than the limit allows.
    TooManyPaths,
    /// One poll took the limit of events and the source may hold more.
    TooManyEvents,
    /// A reconcile was given a time earlier than the previous one.
    ClockWentBackwards,
    /// As many reconciles in a row as the limit allows were answered without a full
    /// capture. Nothing was reported lost; this bounds how long a loss that left no
    /// trace can go unnoticed.
    StalenessBound,
}

/// Why a watcher has nothing to build on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnknownReason {
    /// No full rescan has completed yet.
    NeverReconciled,
    /// No source has started. Every reconcile is a full rescan: the polling baseline.
    NoSource,
    /// The source reported that it failed and has not started again.
    SourceFailed,
    /// The last full rescan failed, so the tracked state is older than the root.
    RescanFailed,
}
