//! An event source backed by the operating system, through the `notify` crate.
//!
//! [`NotifySource`] watches one root recursively. The backend's thread only translates
//! what it is told and pushes it into a [`QueueSource`] behind a mutex, so the bound,
//! the numbering and the collapse on overflow are the ones the core is tested with,
//! and the watcher core stays synchronous. A path in an event gets no more trust than
//! a hint; the kind of an event only decides whether it can be acted on:
//!
//! | The backend reports | The watcher sees |
//! |---|---|
//! | create, remove, modify, rename, close after write, unclassified access | `Changed` / `Renamed` |
//! | open, read, close after read (capture's own reads raise these) | nothing |
//! | the rescan flag: FSEvents `MustScanSubDirs`, inotify `IN_Q_OVERFLOW` | `Overflow` |
//! | a kind it could not name, or no path | `Unrecognized` |
//! | any error; on inotify, the root itself removed or renamed | `Failed`, for good: make a new source to watch again |
//!
//! `Started` is queued once, after the backend has confirmed the watch.
//!
//! # Contract for callers
//!
//! 1. `Trusted` means every event delivered before the last poll has been applied. It
//!    says nothing about the present: events arrive some milliseconds late, with no
//!    guaranteed bound.
//! 2. After a known edit, pass [`Watcher::hint`](super::Watcher::hint) for each edited
//!    path. Hints need no event. Hint the real path, not one through a symlink (see
//!    [`ChangeSource`]).
//! 3. For a verdict about "now" without hints, call
//!    [`Watcher::rescan`](super::Watcher::rescan). Waiting only narrows the window.
//! 4. Never publish from a `Trusted` reconcile alone.
//! 5. `Trusted` never covers the limits below.
//!
//! # Limits: changes no event is raised for
//!
//! Each is found by a rescan, or when the staleness bound forces a full capture.
//! - A write through a descriptor that is still open, or through a mapping: FSEvents
//!   reports it when the file is closed; inotify reports `write` at once but a mapped
//!   write only when the writable descriptor closes.
//! - A directory above the root moved away, the tree edited, and moved back. The root
//!   is the same directory afterwards, and this version of `notify` cannot ask
//!   FSEvents to watch the path to the root.
//! - A root deleted and made again between two reconciles under the same inode
//!   number, on a filesystem that records no birth time: by identity it is the same
//!   directory. inotify reports the removal of the root, which fails the source; a
//!   source that does not leaves it to the staleness bound.
//! - Network and virtual filesystems (NFS, SMB, FUSE, shared folders), for changes
//!   made on the other side.
//! - A backend thread that died (`notify` panics on a path that is not UTF-8 or a flag
//!   it does not know): no more events, and no error. On Linux the next poll finds
//!   it and reports `Failed`.
//! - Linux: an error from adding the watch for a new directory, other than the watch
//!   limit, is swallowed by `notify`; nothing below that directory is reported.
//! - Windows: `notify` 8.2.2 has no rescan flag there and drops a watch silently on an
//!   unknown error; kqueue (the BSDs) has no loss report; a platform `notify` has no
//!   backend for is polled by it. On a platform without inode numbers every
//!   reconcile is a full capture anyway.
//! - inotify `IN_UNMOUNT` and `IN_IGNORED` are not translated by `notify`.
//!
//! inotify needs one watch per directory. Reaching `fs.inotify.max_user_watches`
//! while the watch is set up is [`NotifyError::TooManyWatches`]; reaching it later is
//! an error from the backend, so `Failed`.
//!
//! Dropping the source stops the backend. On macOS its thread is joined; on Linux and
//! Windows `notify` asks it to stop and does not wait.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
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
    /// The root lies under the second view macOS has of its data volume
    /// (`/System/Volumes/Data`) and has no counterpart outside it. FSEvents reports
    /// paths without that prefix, so no event would ever match.
    #[error("watch root has no path the backend reports events under")]
    UnwatchableRoot,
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
    /// Stops the backend when dropped.
    backend: notify::RecommendedWatcher,
    /// Whether the backend's thread was found gone, and `Failed` queued for it.
    dead: bool,
}

impl fmt::Debug for NotifySource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NotifySource")
            .field("waiting", &self.len())
            .finish_non_exhaustive()
    }
}

/// The path the backend reports events under for the canonical `root`. They differ on
/// macOS for a root under the second view of the data volume, where FSEvents reports
/// the path without the prefix.
fn backend_spelling(root: &Path) -> Result<PathBuf, NotifyError> {
    let (true, Ok(rest)) = (
        cfg!(target_os = "macos"),
        root.strip_prefix("/System/Volumes/Data"),
    ) else {
        return Ok(root.to_path_buf());
    };
    let plain = Path::new("/").join(rest);
    let same = RootIdentity::of(&plain).is_some_and(|id| Some(id) == RootIdentity::of(root));
    same.then_some(plain).ok_or(NotifyError::UnwatchableRoot)
}

/// Symlinks are not followed when watches are added: a link in the tree must not
/// extend the watch outside the root.
fn config() -> notify::Config {
    notify::Config::default().with_follow_symlinks(false)
}

impl NotifySource {
    /// Watches the directory `root` and everything below it, holding at most
    /// `capacity` events between two polls.
    ///
    /// `Started` is queued when the backend has confirmed the watch, so a watcher that
    /// polls this source and then reconciles is `Trusted` from that reconcile on.
    /// Event paths are reported under the canonical root, as the watcher spells it.
    pub fn watch(root: &Path, capacity: usize) -> Result<Self, NotifyError> {
        let root = fs::canonicalize(root).map_err(|e| NotifyError::Root(e.kind()))?;
        let watched = backend_spelling(&root)?;
        let queue: Shared = Arc::new(Mutex::new(QueueSource::new(capacity)));
        let sink = Arc::clone(&queue);
        let (from, to) = (watched.clone(), root.clone());
        let handler = move |mut result: notify::Result<notify::Event>| {
            if let (true, Ok(event)) = (from != to, &mut result) {
                for path in &mut event.paths {
                    if let Ok(rest) = path.strip_prefix(&from) {
                        *path = to.join(rest);
                    }
                }
            }
            // FSEvents watches a path, not a directory: its stream goes on for whatever
            // is at the root's path, and it repeats a removal from before the stream
            // began (seen here: `Remove` for a root that was made again before the
            // watch). There the watcher's own comparison of directories decides.
            let dies_with = (!cfg!(target_os = "macos")).then_some(to.as_path());
            let events = translate(result, dies_with);
            // One lock for the whole report, so its events are numbered in order.
            let mut queue = lock(&sink);
            for event in events {
                queue.push(event);
            }
        };
        let mut backend =
            notify::RecommendedWatcher::new(handler, config()).map_err(|e| NotifyError::of(&e))?;
        backend
            .watch(&watched, RecursiveMode::Recursive)
            .map_err(|e| NotifyError::of(&e))?;
        // The directory the watch was set on, for the watcher to compare with its
        // root at every reconcile.
        let identity = RootIdentity::of(&root);
        lock(&queue).push(SourceEvent::Started);
        Ok(Self {
            queue,
            root: identity,
            backend,
            dead: false,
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
        let event = lock(&self.queue).next_event();
        if event.is_some() || !cfg!(target_os = "linux") || self.dead {
            return event;
        }
        // The inotify backend adds the watch for a new directory after it has handed
        // over the event for it, at the end of its read loop. A capture that follows
        // this poll must not run before that watch exists, or a file made in between
        // is never reported. A configuration round trip is answered by the backend's
        // thread after the watches it owes, so it is the barrier. It runs when the
        // queue is found empty, and the queue is looked at again: a poll ends only on
        // a queue that is empty right after a barrier, so every event it took was
        // queued before a barrier.
        // shortcut: taken from reading notify 8.2.2, never run on Linux; confirm
        // with the Linux test in tests/watch/notify.rs when CI has run it.
        if self.backend.configure(config()).is_err() {
            // The backend's thread is gone: no more events will come.
            self.dead = true;
            lock(&self.queue).push(SourceEvent::Failed);
        }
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
/// `dies_with` is the watched root where the watch is on the directory and ends with
/// it, `None` where it is on the path.
fn translate(result: notify::Result<notify::Event>, dies_with: Option<&Path>) -> Vec<SourceEvent> {
    let event = match result {
        Ok(event) => event,
        Err(_) => return vec![SourceEvent::Failed],
    };
    if event.need_rescan() {
        return vec![SourceEvent::Overflow];
    }
    // The watched root itself was removed or renamed (or something was renamed onto
    // it): the watch dies with the directory, and whatever is at the path next is
    // not watched. In notify 8.2.2, inotify reports IN_DELETE_SELF as `Remove` of
    // the watched path (src/inotify.rs:305) and IN_MOVE_SELF as `Modify(Name(From))`
    // of it (src/inotify.rs:268), and asks for both only on the root
    // (src/inotify.rs:436). Other events about the root (a changed link count shows
    // as metadata) are events like any other.
    let unwatches = matches!(
        event.kind,
        EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
    );
    if unwatches
        && event
            .paths
            .iter()
            .any(|path| Some(path.as_path()) == dies_with)
    {
        return vec![SourceEvent::Failed];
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

    /// One case for each arm of the translation, and its edges.
    #[test]
    fn every_report_of_the_backend_has_a_conservative_translation() {
        use AccessKind as A;
        use AccessMode as M;
        use EventKind as K;
        use SourceEvent::{Failed, Overflow, Unrecognized};
        let name = |mode| K::Modify(ModifyKind::Name(mode));
        let rescan = |kind, paths: &[&str]| event(kind, paths).map(|e| e.set_flag(Flag::Rescan));
        let cases: Vec<(notify::Result<Event>, Vec<SourceEvent>)> = vec![
            (
                event(K::Create(CreateKind::File), &["/r/a"]),
                vec![changed("/r/a")],
            ),
            (
                event(K::Remove(RemoveKind::Any), &["/r/a"]),
                vec![changed("/r/a")],
            ),
            (
                event(
                    K::Modify(ModifyKind::Data(DataChange::Any)),
                    &["/r/a", "/r/b"],
                ),
                vec![changed("/r/a"), changed("/r/b")],
            ),
            (
                event(
                    K::Modify(ModifyKind::Metadata(MetadataKind::Any)),
                    &["/r/a"],
                ),
                vec![changed("/r/a")],
            ),
            (
                event(name(RenameMode::Both), &["/r/a", "/r/b"]),
                vec![SourceEvent::Renamed {
                    from: PathBuf::from("/r/a"),
                    to: PathBuf::from("/r/b"),
                }],
            ),
            // A rename the backend did not pair is single paths.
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
            (event(K::Access(A::Read), &["/r/a"]), vec![]),
            (event(K::Access(A::Close(M::Read)), &["/r/a"]), vec![]),
            // A close after writing, or an access nobody can classify, may be a write.
            (
                event(K::Access(A::Close(M::Write)), &["/r/a"]),
                vec![changed("/r/a")],
            ),
            (event(K::Access(A::Any), &["/r/a"]), vec![changed("/r/a")]),
            // Not understood: the watcher must not go on as if nothing happened.
            (event(K::Any, &["/r/a"]), vec![Unrecognized]),
            (event(K::Other, &["/r/a"]), vec![Unrecognized]),
            (event(K::Create(CreateKind::File), &[]), vec![Unrecognized]),
            // Dropped events, whatever else the event says.
            (
                rescan(K::Create(CreateKind::File), &["/r/a"]),
                vec![Overflow],
            ),
            (rescan(K::Access(A::Read), &[]), vec![Overflow]),
            (Err(notify::Error::generic("anything")), vec![Failed]),
            // The watched root itself removed, renamed away or renamed onto: the
            // watch does not survive it.
            (event(K::Remove(RemoveKind::Folder), &["/r"]), vec![Failed]),
            (event(name(RenameMode::From), &["/r"]), vec![Failed]),
            (event(name(RenameMode::Any), &["/r"]), vec![Failed]),
            (event(name(RenameMode::Both), &["/r/a", "/r"]), vec![Failed]),
            // Anything else about the root is an event like any other, and so is a
            // removal of something that merely lies below it.
            (
                event(K::Remove(RemoveKind::Folder), &["/r/sub"]),
                vec![changed("/r/sub")],
            ),
            (
                event(K::Modify(ModifyKind::Metadata(MetadataKind::Any)), &["/r"]),
                vec![changed("/r")],
            ),
        ];
        // Where the watch is on the path (FSEvents), the root's removal is an event.
        let removed = event(K::Remove(RemoveKind::Folder), &["/r"]);
        assert_eq!(translate(removed, None), vec![changed("/r")]);
        for (report, expected) in cases {
            let shown = format!("{report:?}");
            assert_eq!(
                translate(report, Some(Path::new("/r"))),
                expected,
                "{shown}"
            );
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
