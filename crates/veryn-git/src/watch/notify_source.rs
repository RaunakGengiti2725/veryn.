//! An event source backed by the operating system, through the `notify` crate.
//!
//! [`NotifySource`] watches one root recursively and is a [`ChangeSource`] like any
//! other: the watcher core stays synchronous and has no clock. The backend runs its
//! own thread, and all that thread does here is translate what it is told and push the
//! result into a bounded queue behind a mutex. The queue is a [`QueueSource`], so the
//! bound, the numbering and the collapse on overflow are the ones the core is tested
//! with: a full queue becomes a single [`SourceEvent::Overflow`] (or the latest
//! `Started` or `Failed`), never a longer queue and never a silent drop.
//!
//! # No trust in what the backend says
//!
//! A path in an event gets no more trust than a hint. The core places it by its text,
//! looks at it under the rules of the module docs, and hands over to a full capture
//! whenever it cannot prove the answer. The kind of an event is used for one thing:
//! deciding that it cannot be acted on. Everything not understood lowers the
//! reliability:
//!
//! | The backend reports | The watcher sees |
//! |---|---|
//! | create, remove, data or metadata change, rename | [`SourceEvent::Changed`] or [`SourceEvent::Renamed`] for its paths |
//! | a file opened or read, or closed after reading | nothing: reading changes no content, and the watcher's own reads raise these |
//! | a file closed after writing, or an access of unknown kind | [`SourceEvent::Changed`] |
//! | events were dropped (the rescan flag) | [`SourceEvent::Overflow`] |
//! | a kind it could not name (`Any`, `Other`), or an event with no path | [`SourceEvent::Unrecognized`] |
//! | an error of any kind | [`SourceEvent::Failed`] |
//!
//! After `Failed` the source reports nothing the watcher will trust: it never sends
//! `Started` again. The watcher is then `Unknown(SourceFailed)` and every reconcile is
//! a full capture. To watch again, drop the source and make a new one.
//!
//! `Started` is queued once, after the backend has confirmed the watch. Events that
//! arrive before it are queued before it, and `Started` tells the watcher that
//! everything earlier is unknown.
//!
//! # What each backend reports when it loses events
//!
//! - **macOS, FSEvents.** `MustScanSubDirs` (with "user dropped" or "kernel dropped")
//!   arrives as an event with the rescan flag: `Overflow`. A change to the watched
//!   root arrives as an event for the root path, which the core cannot place below
//!   the root and so degrades on. FSEvents coalesces and delays events; nothing here
//!   depends on when they arrive.
//! - **Linux, inotify.** `IN_Q_OVERFLOW` arrives with the rescan flag: `Overflow`. The
//!   backend adds one watch per directory. When the per-user limit
//!   (`fs.inotify.max_user_watches`) is reached while the watch is set up, creating
//!   the source fails with [`NotifyError::TooManyWatches`]; when it is reached later,
//!   for a new directory, the backend reports an error and the watcher sees `Failed`.
//! - **Windows, `ReadDirectoryChangesW`.** `notify` 8.2.2 has no rescan flag on this
//!   backend, so an overflow of the kernel buffer is not reported. Nor does the look
//!   at single paths run there (it needs inode numbers and link counts), so every
//!   reconcile on Windows is a full capture whatever the source says.
//! - **kqueue** (the BSDs; not enabled on macOS). It has no loss report at all. A
//!   loss there is found only by the staleness bound
//!   ([`WatchLimits::max_trusted_reconciles`](super::WatchLimits)) or a rescan.
//!
//! On every platform the staleness bound stays in force, because a backend can lose
//! an event without knowing it.
//!
//! # Limits
//!
//! - Network and virtual filesystems (NFS, SMB, FUSE, shared folders of a virtual
//!   machine, some container mounts) deliver no events for changes made on the other
//!   side, and say nothing about it. Only the staleness bound and
//!   [`Watcher::rescan`](super::Watcher::rescan) find those changes.
//! - The watch is on the root as it resolves when the source is made. If the root is
//!   moved or replaced, the backend may go on reporting for the old directory; the
//!   core notices on its own that the root it was given no longer resolves to the one
//!   it was made for.
//! - Dropping the source stops the backend. On macOS the backend's thread is joined
//!   before the drop returns. On Linux and Windows `notify` 8.2.2 asks its thread to
//!   stop and does not wait for it, so a last call into the queue may still happen
//!   after the drop; it finds a queue nobody reads.

use std::fmt;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use notify::event::{AccessKind, AccessMode, EventKind, ModifyKind, RenameMode};
use notify::{RecursiveMode, Watcher as _};

use super::source::{ChangeSource, QueueSource, RootIdentity, Sequenced, SourceEvent};

/// How many events a [`NotifySource`] holds by default before it collapses them into
/// one overflow.
pub const DEFAULT_QUEUE_EVENTS: usize = 16_384;

/// Why a [`NotifySource`] could not be made. No variant carries the backend's message
/// text, which holds absolute paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NotifyError {
    /// The root cannot be resolved.
    #[error("watch root cannot be resolved: {0}")]
    Root(io::ErrorKind),
    /// The operating system's limit on watches was reached.
    #[error("the limit on file watches was reached")]
    TooManyWatches,
    /// The backend failed with an I/O error.
    #[error("the file watcher failed: {0}")]
    Io(io::ErrorKind),
    /// The backend failed in a way it did not classify.
    #[error("the file watcher failed")]
    Backend,
}

impl NotifyError {
    fn of(error: &notify::Error) -> Self {
        match &error.kind {
            notify::ErrorKind::Io(error) => Self::Io(error.kind()),
            notify::ErrorKind::PathNotFound => Self::Root(io::ErrorKind::NotFound),
            notify::ErrorKind::MaxFilesWatch => Self::TooManyWatches,
            _ => Self::Backend,
        }
    }
}

/// The queue the backend's thread fills and the watcher's thread empties.
type Shared = Arc<Mutex<QueueSource>>;

/// Locks the queue. A panic while it was held cannot leave it half-changed in a way
/// that matters (every operation on it is a push or a pop), so a poisoned lock is
/// taken as it is.
fn lock(queue: &Shared) -> MutexGuard<'_, QueueSource> {
    queue.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A recursive operating-system watch of one root, as a [`ChangeSource`].
pub struct NotifySource {
    queue: Shared,
    /// The directory that was watched when the watch was set up.
    root: Option<RootIdentity>,
    /// Kept for its `Drop`, which stops the backend.
    _backend: notify::RecommendedWatcher,
}

impl fmt::Debug for NotifySource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NotifySource")
            .field("waiting", &self.len())
            .finish_non_exhaustive()
    }
}

impl NotifySource {
    /// Watches the directory `root` and everything below it, holding at most
    /// `capacity` events between two polls.
    ///
    /// `Started` is queued when the backend has confirmed the watch, so a watcher that
    /// polls this source and then reconciles is `Trusted` from that reconcile on.
    pub fn watch(root: &Path, capacity: usize) -> Result<Self, NotifyError> {
        let root = fs::canonicalize(root).map_err(|e| NotifyError::Root(e.kind()))?;
        let queue: Shared = Arc::new(Mutex::new(QueueSource::new(capacity)));
        let sink = Arc::clone(&queue);
        let mut backend =
            notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
                let events = translate(result);
                // Numbered and queued under one lock, so numbers follow queue order.
                let mut queue = lock(&sink);
                for event in events {
                    queue.push(event);
                }
            })
            .map_err(|e| NotifyError::of(&e))?;
        backend
            .watch(&root, RecursiveMode::Recursive)
            .map_err(|e| NotifyError::of(&e))?;
        // The directory the watch was set on, for the watcher to compare with its
        // root at every reconcile. (A directory swapped in at this path between the
        // two calls would be reported here while the backend watches the old one;
        // the staleness bound is what finds changes in that case.)
        let identity = RootIdentity::of(&root);
        lock(&queue).push(SourceEvent::Started);
        Ok(Self {
            queue,
            root: identity,
            _backend: backend,
        })
    }

    /// How many events are waiting.
    pub fn len(&self) -> usize {
        lock(&self.queue).len()
    }

    /// Whether nothing is waiting.
    pub fn is_empty(&self) -> bool {
        lock(&self.queue).is_empty()
    }
}

impl ChangeSource for NotifySource {
    fn next_event(&mut self) -> Option<Sequenced> {
        lock(&self.queue).next_event()
    }

    fn next_sequence(&self) -> Option<u64> {
        lock(&self.queue).next_sequence()
    }

    fn watched_root(&self) -> Option<RootIdentity> {
        self.root
    }
}

/// What the watcher is told for one report of the backend. Total: there is no report
/// that panics or is passed on unexamined. See the table in the module docs.
fn translate(result: notify::Result<notify::Event>) -> Vec<SourceEvent> {
    let event = match result {
        Ok(event) => event,
        Err(_) => return vec![SourceEvent::Failed],
    };
    if event.need_rescan() {
        return vec![SourceEvent::Overflow];
    }
    let changed = |paths: Vec<std::path::PathBuf>| -> Vec<SourceEvent> {
        if paths.is_empty() {
            return vec![SourceEvent::Unrecognized];
        }
        paths.into_iter().map(SourceEvent::Changed).collect()
    };
    match event.kind {
        EventKind::Any | EventKind::Other => vec![SourceEvent::Unrecognized],
        // Opening and reading change nothing, and capture itself does both.
        EventKind::Access(
            AccessKind::Read
            | AccessKind::Open(_)
            | AccessKind::Close(AccessMode::Read | AccessMode::Execute),
        ) => Vec::new(),
        EventKind::Modify(ModifyKind::Name(RenameMode::Both)) if event.paths.len() == 2 => {
            let mut paths = event.paths.into_iter();
            match (paths.next(), paths.next()) {
                (Some(from), Some(to)) => vec![SourceEvent::Renamed { from, to }],
                _ => vec![SourceEvent::Unrecognized],
            }
        }
        EventKind::Access(_)
        | EventKind::Create(_)
        | EventKind::Modify(_)
        | EventKind::Remove(_) => changed(event.paths),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use notify::event::{
        CreateKind, DataChange, Event, Flag, MetadataKind, ModifyKind, RemoveKind,
    };

    use super::*;

    fn event(kind: EventKind, paths: &[&str]) -> notify::Result<Event> {
        let mut event = Event::new(kind);
        for path in paths {
            event = event.add_path(PathBuf::from(path));
        }
        Ok(event)
    }

    fn changed(path: &str) -> SourceEvent {
        SourceEvent::Changed(PathBuf::from(path))
    }

    #[test]
    fn every_report_of_the_backend_has_a_conservative_translation() {
        use AccessKind as A;
        use AccessMode as M;
        use EventKind as K;
        use SourceEvent::{Failed, Overflow, Unrecognized};
        let name = |mode| K::Modify(ModifyKind::Name(mode));
        let cases: Vec<(notify::Result<Event>, Vec<SourceEvent>)> = vec![
            // Changes of any kind are a path to look at; the kind is not passed on.
            (
                event(K::Create(CreateKind::File), &["/r/a"]),
                vec![changed("/r/a")],
            ),
            (
                event(K::Create(CreateKind::Folder), &["/r/d"]),
                vec![changed("/r/d")],
            ),
            (
                event(K::Create(CreateKind::Any), &["/r/a"]),
                vec![changed("/r/a")],
            ),
            (
                event(K::Create(CreateKind::Other), &["/r/a"]),
                vec![changed("/r/a")],
            ),
            (
                event(K::Remove(RemoveKind::File), &["/r/a"]),
                vec![changed("/r/a")],
            ),
            (
                event(K::Remove(RemoveKind::Folder), &["/r/d"]),
                vec![changed("/r/d")],
            ),
            (
                event(K::Remove(RemoveKind::Any), &["/r/a"]),
                vec![changed("/r/a")],
            ),
            (
                event(K::Modify(ModifyKind::Data(DataChange::Content)), &["/r/a"]),
                vec![changed("/r/a")],
            ),
            (
                event(K::Modify(ModifyKind::Data(DataChange::Any)), &["/r/a"]),
                vec![changed("/r/a")],
            ),
            (
                event(
                    K::Modify(ModifyKind::Metadata(MetadataKind::WriteTime)),
                    &["/r/a"],
                ),
                vec![changed("/r/a")],
            ),
            (
                event(K::Modify(ModifyKind::Any), &["/r/a"]),
                vec![changed("/r/a")],
            ),
            (
                event(K::Modify(ModifyKind::Other), &["/r/a"]),
                vec![changed("/r/a")],
            ),
            // Several paths in one event are each looked at.
            (
                event(K::Create(CreateKind::Any), &["/r/a", "/r/b"]),
                vec![changed("/r/a"), changed("/r/b")],
            ),
            // Renames: a pair when the backend pairs them, single paths otherwise.
            (
                event(name(RenameMode::Both), &["/r/a", "/r/b"]),
                vec![SourceEvent::Renamed {
                    from: PathBuf::from("/r/a"),
                    to: PathBuf::from("/r/b"),
                }],
            ),
            (
                event(name(RenameMode::From), &["/r/a"]),
                vec![changed("/r/a")],
            ),
            (
                event(name(RenameMode::To), &["/r/b"]),
                vec![changed("/r/b")],
            ),
            (
                event(name(RenameMode::Any), &["/r/a"]),
                vec![changed("/r/a")],
            ),
            (
                event(name(RenameMode::Other), &["/r/a"]),
                vec![changed("/r/a")],
            ),
            (
                event(name(RenameMode::Both), &["/r/a"]),
                vec![changed("/r/a")],
            ),
            (
                event(name(RenameMode::Both), &["/r/a", "/r/b", "/r/c"]),
                vec![changed("/r/a"), changed("/r/b"), changed("/r/c")],
            ),
            // Reading changes nothing, and capture's own reads raise these.
            (event(K::Access(A::Open(M::Any)), &["/r/a"]), vec![]),
            (event(K::Access(A::Open(M::Write)), &["/r/a"]), vec![]),
            (event(K::Access(A::Read), &["/r/a"]), vec![]),
            (event(K::Access(A::Close(M::Read)), &["/r/a"]), vec![]),
            (event(K::Access(A::Close(M::Execute)), &["/r/a"]), vec![]),
            // A close after writing, or an access nobody can classify, may be a write.
            (
                event(K::Access(A::Close(M::Write)), &["/r/a"]),
                vec![changed("/r/a")],
            ),
            (
                event(K::Access(A::Close(M::Any)), &["/r/a"]),
                vec![changed("/r/a")],
            ),
            (
                event(K::Access(A::Close(M::Other)), &["/r/a"]),
                vec![changed("/r/a")],
            ),
            (event(K::Access(A::Any), &["/r/a"]), vec![changed("/r/a")]),
            (event(K::Access(A::Other), &["/r/a"]), vec![changed("/r/a")]),
            // Not understood: the watcher must not go on as if nothing happened.
            (event(K::Any, &["/r/a"]), vec![Unrecognized]),
            (event(K::Other, &["/r/a"]), vec![Unrecognized]),
            (event(K::Any, &[]), vec![Unrecognized]),
            (event(K::Create(CreateKind::File), &[]), vec![Unrecognized]),
            (event(K::Remove(RemoveKind::Any), &[]), vec![Unrecognized]),
            (event(K::Modify(ModifyKind::Any), &[]), vec![Unrecognized]),
            (event(name(RenameMode::Both), &[]), vec![Unrecognized]),
            (
                event(K::Access(A::Close(M::Write)), &[]),
                vec![Unrecognized],
            ),
            // Dropped events, whatever else the event says.
            (
                event(K::Other, &[]).map(|e| e.set_flag(Flag::Rescan)),
                vec![Overflow],
            ),
            (
                event(K::Create(CreateKind::File), &["/r/a"]).map(|e| e.set_flag(Flag::Rescan)),
                vec![Overflow],
            ),
            (
                event(K::Access(A::Read), &["/r/a"]).map(|e| e.set_flag(Flag::Rescan)),
                vec![Overflow],
            ),
            // Errors of every kind.
            (Err(notify::Error::generic("anything")), vec![Failed]),
            (
                Err(notify::Error::io(io::Error::from(
                    io::ErrorKind::PermissionDenied,
                ))),
                vec![Failed],
            ),
            (Err(notify::Error::path_not_found()), vec![Failed]),
            (Err(notify::Error::watch_not_found()), vec![Failed]),
            (
                Err(notify::Error::new(notify::ErrorKind::MaxFilesWatch)),
                vec![Failed],
            ),
            (
                Err(notify::Error::generic("with a path").add_path(PathBuf::from("/r/a"))),
                vec![Failed],
            ),
        ];
        for (report, expected) in cases {
            let shown = format!("{report:?}");
            assert_eq!(translate(report), expected, "{shown}");
        }
    }

    #[test]
    fn errors_of_the_backend_keep_their_kind_and_lose_their_text() {
        let cases = [
            (
                notify::Error::io(io::Error::from(io::ErrorKind::PermissionDenied)),
                NotifyError::Io(io::ErrorKind::PermissionDenied),
            ),
            (
                notify::Error::path_not_found().add_path(PathBuf::from("/secret/path")),
                NotifyError::Root(io::ErrorKind::NotFound),
            ),
            (
                notify::Error::new(notify::ErrorKind::MaxFilesWatch),
                NotifyError::TooManyWatches,
            ),
            (notify::Error::generic("/secret/path"), NotifyError::Backend),
            (notify::Error::watch_not_found(), NotifyError::Backend),
        ];
        for (error, expected) in cases {
            let ours = NotifyError::of(&error);
            assert_eq!(ours, expected);
            assert!(!ours.to_string().contains("secret"));
        }
    }
}
