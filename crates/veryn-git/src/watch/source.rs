//! Where events come from: the [`ChangeSource`] trait and a bounded in-memory source.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};

/// Which directory a source watches: its device and inode when the watch was set up.
/// A path can come to name another directory (the old one moved away, a new one made
/// in its place); a source keeps watching the directory it started on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RootIdentity(pub(super) (u64, u64));

impl RootIdentity {
    /// The identity of the directory `root` leads to now, or `None` when it cannot be
    /// examined or the platform has no inode numbers.
    pub fn of(root: &Path) -> Option<Self> {
        let meta = fs::metadata(root).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Some(Self((meta.dev(), meta.ino())))
        }
        #[cfg(not(unix))]
        {
            let _ = meta;
            None
        }
    }
}

/// What a source reports. Paths are absolute, or relative to the watched root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceEvent {
    /// The source is live from here on. Nothing is known about what happened before,
    /// so this is also what a restart reports.
    Started,
    /// Something at this path was created, modified, removed or had its metadata
    /// changed. The watcher looks at the path to find out which.
    Changed(PathBuf),
    /// An entry moved. Both paths are looked at, like two [`SourceEvent::Changed`].
    Renamed {
        /// The old path.
        from: PathBuf,
        /// The new path.
        to: PathBuf,
    },
    /// The source lost events.
    Overflow,
    /// The source failed. It reports nothing more until it has [`Started`](Self::Started)
    /// again.
    Failed,
    /// Something happened that the source could not describe.
    Unrecognized,
}

/// An event with its position in the source's stream. Numbers of successive events
/// differ by one (wrapping); the watcher treats any other step as lost events.
/// [`SourceEvent::Started`] may carry any number and begins a new run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sequenced {
    /// The position in the stream.
    pub sequence: u64,
    /// The event.
    pub event: SourceEvent,
}

/// A stream of events about one root.
///
/// A path in an event must be the real path of the entry that changed, never a path
/// through a symlink. The watcher looks at the path it is given; when the symlink is
/// gone by then (made, written through and removed between two reconciles), nothing
/// ties that path to the file that changed, and the answer stays `Trusted` and stale.
/// The same holds for a hint: one spelled through a symlink is not enough on its own;
/// hint the real path as well, or call [`Watcher::rescan`](super::Watcher::rescan).
/// The operating-system backends report real paths.
pub trait ChangeSource {
    /// The oldest event not yet taken, or `None` when nothing is waiting. Must not
    /// wait for events; it may wait briefly on its own backend (the notify source
    /// does on Linux, for a reply from the backend's thread).
    fn next_event(&mut self) -> Option<Sequenced>;

    /// The sequence number the source will give its next event, if it numbers its own
    /// events. A watcher that has taken every waiting event compares this with the
    /// number it expects, which shows a loss that no later event has revealed yet.
    /// `None` when the source cannot say: a lost final event is then found only when
    /// the staleness bound forces a full capture.
    fn next_sequence(&self) -> Option<u64>;

    /// The directory this source watches, as it was when the watch was set up. The
    /// watcher trusts a source only while this is the directory at its root. `None`
    /// when the source cannot say; the watcher then has only the order of events to
    /// go by, and a root swapped after the source started goes unnoticed by it.
    fn watched_root(&self) -> Option<RootIdentity>;
}

/// A bounded first-in first-out source. Tests script it; a backend could push into it
/// from its callback.
///
/// It has no synchronisation of its own: it is a plain value with `&mut` methods. A
/// backend that pushes from another thread must wrap it (a `Mutex`, or a channel that
/// feeds it on the watcher's thread).
///
/// It never holds more than its capacity. A push into a full queue replaces the whole
/// queue with one event that says as much as is still known: the latest
/// [`SourceEvent::Started`] or [`SourceEvent::Failed`] among the discarded events and
/// the new one, or else [`SourceEvent::Overflow`]. Each of the three makes the watcher
/// rescan in full, so nothing the discarded events said is needed.
#[derive(Debug, Clone)]
pub struct QueueSource {
    queue: VecDeque<Sequenced>,
    capacity: usize,
    next_sequence: u64,
    root: Option<RootIdentity>,
}

impl QueueSource {
    /// An empty queue that holds at most `capacity` events (at least one). It does
    /// not say which directory it watches.
    pub fn new(capacity: usize) -> Self {
        Self {
            queue: VecDeque::new(),
            capacity: capacity.max(1),
            next_sequence: 0,
            root: None,
        }
    }

    /// An empty queue for a source that watches the directory `root`: it reports the
    /// identity of that directory as it is now, as a real source does when it sets up
    /// its watch.
    pub fn watching(capacity: usize, root: &Path) -> Self {
        Self {
            root: RootIdentity::of(root),
            ..Self::new(capacity)
        }
    }

    /// Appends an event with the next sequence number.
    pub fn push(&mut self, event: SourceEvent) {
        // A backend reports one write several times over; a repeat of the event that
        // is waiting last says nothing new.
        let repeat = matches!(event, SourceEvent::Changed(_))
            && self.queue.back().is_some_and(|last| last.event == event);
        if repeat {
            return;
        }
        let event = if self.queue.len() < self.capacity {
            event
        } else {
            let mut summary = SourceEvent::Overflow;
            let discarded = self.queue.drain(..).map(|queued| queued.event);
            for event in discarded.chain([event]) {
                if matches!(event, SourceEvent::Started | SourceEvent::Failed) {
                    summary = event;
                }
            }
            summary
        };
        let sequence = self.take_sequence();
        self.queue.push_back(Sequenced { sequence, event });
    }

    /// Uses up a sequence number without queuing an event: an event lost on the way,
    /// which leaves a gap the watcher can see. Only tests have a use for it.
    #[doc(hidden)]
    pub fn lose(&mut self) {
        self.take_sequence();
    }

    /// How many events are waiting.
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    /// Whether nothing is waiting.
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    fn take_sequence(&mut self) -> u64 {
        let sequence = self.next_sequence;
        self.next_sequence = sequence.wrapping_add(1);
        sequence
    }
}

impl ChangeSource for QueueSource {
    fn next_event(&mut self) -> Option<Sequenced> {
        self.queue.pop_front()
    }

    fn next_sequence(&self) -> Option<u64> {
        Some(self.next_sequence)
    }

    fn watched_root(&self) -> Option<RootIdentity> {
        self.root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changed(path: &str) -> SourceEvent {
        SourceEvent::Changed(PathBuf::from(path))
    }

    fn drain(source: &mut QueueSource) -> Vec<(u64, SourceEvent)> {
        std::iter::from_fn(|| source.next_event())
            .map(|queued| (queued.sequence, queued.event))
            .collect()
    }

    #[test]
    fn events_come_out_in_order_with_successive_numbers() {
        let mut source = QueueSource::new(8);
        source.push(SourceEvent::Started);
        source.push(changed("a"));
        source.lose();
        source.push(changed("b"));
        assert_eq!(source.len(), 3);
        assert_eq!(
            drain(&mut source),
            [
                (0, SourceEvent::Started),
                (1, changed("a")),
                (3, changed("b"))
            ]
        );
        assert!(source.is_empty());
    }

    #[test]
    fn a_full_queue_collapses_to_what_is_still_known() {
        let mut source = QueueSource::new(2);
        source.push(changed("a"));
        source.push(changed("b"));
        source.push(changed("c"));
        assert_eq!(drain(&mut source), [(2, SourceEvent::Overflow)]);

        // A failure is never lost in an overflow, whether it was queued or arrives.
        source.push(SourceEvent::Failed);
        source.push(changed("a"));
        source.push(changed("b"));
        assert_eq!(drain(&mut source), [(5, SourceEvent::Failed)]);
        source.push(changed("a"));
        source.push(changed("b"));
        source.push(SourceEvent::Failed);
        assert_eq!(drain(&mut source), [(8, SourceEvent::Failed)]);

        // The latest of a failure and a restart wins.
        source.push(SourceEvent::Failed);
        source.push(SourceEvent::Started);
        source.push(changed("a"));
        assert_eq!(drain(&mut source), [(11, SourceEvent::Started)]);

        // Capacity zero is one: every push after the first collapses.
        let mut source = QueueSource::new(0);
        for n in 0..100 {
            source.push(changed(&format!("a{n}")));
            assert_eq!(source.len(), 1);
        }
        assert_eq!(drain(&mut source), [(99, SourceEvent::Overflow)]);

        // A repeat of the event that is waiting last is not queued, and uses no number.
        let mut source = QueueSource::new(8);
        for path in ["a", "a", "b", "a", "a"] {
            source.push(changed(path));
        }
        assert_eq!(
            drain(&mut source),
            [(0, changed("a")), (1, changed("b")), (2, changed("a"))]
        );
        // Only a repeated `Changed` is dropped: every other event counts each time.
        source.push(SourceEvent::Overflow);
        source.push(SourceEvent::Overflow);
        assert_eq!(source.len(), 2);
    }
}
