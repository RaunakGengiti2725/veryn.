//! The decision core: reliability, pending paths and reconciliation.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use veryn_core::id::{RepoPath, RepoPathError};
use veryn_core::snapshot::ProjectSnapshot;
use veryn_store::capture::{CaptureError, ProjectOptions};

use super::changes::ChangeSet;
use super::refresh::{self, Clock, Target, Tracked};
use super::reliability::{DegradedReason, Reliability, UnknownReason};
use super::source::{ChangeSource, RootIdentity, Sequenced, SourceEvent};
use crate::overlay::LinkTargets;

/// Longest path, in bytes, an event may name. A longer one is unusable.
pub const MAX_PATH_BYTES: usize = 4096;

/// Most events one poll takes. A source that still has more is treated as one that
/// lost events.
const MAX_EVENTS_PER_POLL: usize = 65_536;

/// The bounds of a [`Watcher`]. Passing one lowers the reliability; nothing grows
/// beyond it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchLimits {
    /// Most paths that may be pending at once. More (a build, a package install)
    /// make the next reconcile a full capture.
    pub max_pending_paths: usize,
    /// Most reconciles in a row that may be answered without a full capture. The
    /// next one is a full capture, which finds any change whose event was lost without
    /// a trace. Zero makes every reconcile a full capture.
    pub max_trusted_reconciles: usize,
    /// How long after its modification time a file is still read again without an
    /// event: at least the coarsest timestamp step of the filesystems in use.
    pub racy_window: Duration,
}

impl Default for WatchLimits {
    /// 4,096 pending paths, a full capture after 32 reconciles without one, and a
    /// two-second window (the timestamp step of FAT, the coarsest in common use).
    ///
    /// 32 is a guess on the careful side: with one reconcile per agent edit, a silent
    /// loss is found within a few dozen edits, and at most one reconcile in 33 pays
    /// for a full capture.
    fn default() -> Self {
        Self {
            max_pending_paths: 4096,
            max_trusted_reconciles: 32,
            racy_window: Duration::from_secs(2),
        }
    }
}

/// How much a reconciliation read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scan {
    /// A cold capture of the whole root.
    Full,
    /// Only this many pending paths.
    Paths(usize),
}

/// The answer of one reconciliation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reconciled {
    /// What differs from the previous reconciliation. The first one reports every item
    /// as added.
    pub changes: ChangeSet,
    /// How much was read to find out.
    pub scan: Scan,
    /// The reliability now.
    pub reliability: Reliability,
}

/// Whether a source is delivering events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    /// None has started.
    Absent,
    Live,
    Failed,
}

/// Why a named path is not one the watcher can look at. Paths are judged by their text
/// alone, so nothing here depends on what is on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PathRejected {
    /// An absolute path that does not start with the root.
    #[error("path is outside the watched root")]
    OutsideRoot,
    /// Longer than [`MAX_PATH_BYTES`].
    #[error("path is longer than {MAX_PATH_BYTES} bytes")]
    TooLong,
    /// Not a repository path: not UTF-8, a backslash, an empty, `.` or `..` segment,
    /// or the root itself.
    #[error(transparent)]
    NotARepoPath(RepoPathError),
}

/// Change discovery for one root. See the module docs.
#[derive(Debug)]
pub struct Watcher {
    /// The canonical root, and the root as it was given: absolute paths may use either.
    root: PathBuf,
    given_root: PathBuf,
    policy: RepoPath,
    options: ProjectOptions,
    limits: WatchLimits,
    /// The last reconciled capture; empty until the first full rescan completes.
    tracked: Tracked,
    reconciled: bool,
    reliability: Reliability,
    source: Source,
    /// The directory the source last polled says it watches.
    source_root: Option<RootIdentity>,
    /// Whether a source has started since the last full capture. Such a source was
    /// started on the root as it is now.
    started_since_capture: bool,
    /// The sequence number the next event must carry. Sequence numbers are how a
    /// dropped event is caught, which B7 requires.
    next_sequence: Option<u64>,
    /// Paths to walk to in the next reconcile. Used only while `Trusted`.
    pending: BTreeSet<RepoPath>,
    /// The root directory, by device and inode, as it was just before the last full
    /// capture.
    captured_root: Option<refresh::RootSeen>,
    /// Reconciles answered without a full capture since the last one.
    partial_reconciles: usize,
    last_now: Option<SystemTime>,
}

impl Watcher {
    /// A watcher for the directory `root`, captured with the policy at `policy`
    /// (relative to `root`) and `options`, exactly as directory capture takes them.
    /// Nothing is read yet: the state is `Unknown(NeverReconciled)`.
    pub fn new(
        root: &Path,
        policy: RepoPath,
        options: ProjectOptions,
        limits: WatchLimits,
    ) -> Result<Self, CaptureError> {
        let canonical = fs::canonicalize(root).map_err(|e| CaptureError::Root(e.kind()))?;
        let empty = ProjectSnapshot::new(None, BTreeMap::new(), BTreeSet::new())?;
        Ok(Self {
            root: canonical,
            given_root: root.to_path_buf(),
            policy,
            options,
            limits,
            tracked: Tracked {
                snapshot: empty,
                links: LinkTargets::new(),
            },
            reconciled: false,
            reliability: Reliability::Unknown(UnknownReason::NeverReconciled),
            source: Source::Absent,
            source_root: None,
            started_since_capture: false,
            next_sequence: None,
            pending: BTreeSet::new(),
            captured_root: None,
            partial_reconciles: 0,
            last_now: None,
        })
    }

    /// The canonical root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// How far the next answer can be trusted without a full rescan.
    pub fn reliability(&self) -> Reliability {
        self.reliability
    }

    /// The capture as of the last successful reconciliation, or `None` before the
    /// first.
    pub fn snapshot(&self) -> Option<&ProjectSnapshot> {
        self.reconciled.then_some(&self.tracked.snapshot)
    }

    /// The symlink texts as of the last successful reconciliation.
    pub fn link_targets(&self) -> Option<&LinkTargets> {
        self.reconciled.then_some(&self.tracked.links)
    }

    /// The paths the next reconcile will walk to if the state is still `Trusted`.
    pub fn pending(&self) -> &BTreeSet<RepoPath> {
        &self.pending
    }

    /// Takes in one event. Never fails: an event that cannot be used lowers the
    /// reliability.
    pub fn observe(&mut self, event: Sequenced) {
        let Sequenced { sequence, event } = event;
        let follows = self.next_sequence.is_none_or(|next| next == sequence);
        self.next_sequence = Some(sequence.wrapping_add(1));
        if !follows && event != SourceEvent::Started {
            self.degrade(DegradedReason::SequenceGap);
        }
        match event {
            SourceEvent::Started => {
                self.source = Source::Live;
                self.started_since_capture = true;
                self.distrust(if self.reconciled {
                    Reliability::Degraded(DegradedReason::SourceStarted)
                } else {
                    Reliability::Unknown(UnknownReason::NeverReconciled)
                });
            }
            SourceEvent::Failed => {
                self.source = Source::Failed;
                self.distrust(Reliability::Unknown(UnknownReason::SourceFailed));
            }
            SourceEvent::Overflow => self.degrade(DegradedReason::Overflow),
            SourceEvent::Unrecognized => self.degrade(DegradedReason::UnusableEvent),
            SourceEvent::Changed(path) => self.touched(&path),
            SourceEvent::Renamed { from, to } => {
                self.touched(&from);
                self.touched(&to);
            }
        }
    }

    /// Takes in a path that an agent says it edited, absolute or relative to the root.
    ///
    /// A hint is advice: it adds the path to those the next reconcile walks to, and
    /// that is all it can do. It never marks anything clean and never improves the
    /// reliability. A path that cannot name anything under the root is refused and
    /// changes nothing; unlike such a path in an event, it says nothing about the
    /// source. More hints than may be pending lower the reliability, like any other
    /// pending path.
    ///
    /// The path must be the real one, as for an event (see [`ChangeSource`]): a hint
    /// spelled through a symlink is not enough on its own.
    pub fn hint(&mut self, path: &Path) -> Result<(), PathRejected> {
        let path = self.locate(path)?;
        self.mark(path);
        Ok(())
    }

    /// Takes in every event the source has waiting, up to a fixed number. A source
    /// that has still more leaves the watcher `Degraded`, so the next reconcile is a
    /// full capture.
    ///
    /// When the source is empty, the number it will give its next event is compared
    /// with the number the watcher expects: a difference means the last events were
    /// lost, which no later event has shown yet.
    pub fn poll(&mut self, source: &mut dyn ChangeSource) {
        self.source_root = source.watched_root();
        let mut taken = 0;
        while taken < MAX_EVENTS_PER_POLL
            && let Some(event) = source.next_event()
        {
            self.observe(event);
            taken += 1;
        }
        if taken == MAX_EVENTS_PER_POLL
            && let Some(event) = source.next_event()
        {
            self.observe(event);
            self.degrade(DegradedReason::Overflow);
            return;
        }
        if let (Some(expected), Some(next)) = (self.next_sequence, source.next_sequence())
            && expected != next
        {
            self.next_sequence = Some(next);
            self.degrade(DegradedReason::SequenceGap);
        }
    }

    /// Brings the tracked state up to date and reports what changed.
    ///
    /// `now` is the current time of the clock that stamps files, taken before the call.
    /// While `Trusted`, only the pending paths are read, unless one of them needs a
    /// full capture, the root is another directory than the one captured, or
    /// [`WatchLimits::max_trusted_reconciles`] is reached. In every other state the
    /// root is captured in full.
    ///
    /// An error is that of the full capture. The tracked state then stays as it was
    /// and the reliability is `Unknown(RescanFailed)`.
    pub fn reconcile(&mut self, now: SystemTime) -> Result<Reconciled, CaptureError> {
        let clock = self.clock(now);
        if self.partial_reconciles >= self.limits.max_trusted_reconciles {
            self.degrade(DegradedReason::StalenessBound);
        }
        let moved = self.check_root();
        // The policy file is capture's to read, and an event for it may never come (a
        // save by rename is reported under the temporary name, a rewrite in place
        // perhaps not at all). So its bytes are compared with the captured ones.
        if moved
            || self.reliability != Reliability::Trusted
            || !refresh::policy_matches(&self.target(), &self.tracked)
        {
            return self.full(clock);
        }
        self.partial_reconciles = self.partial_reconciles.saturating_add(1);
        let scan = Scan::Paths(self.pending.len());
        let mut changes = ChangeSet::default();
        if !self.pending.is_empty() {
            let walked = refresh::paths(&self.target(), &self.tracked, &self.pending, clock);
            let Some((tracked, racy, found)) = walked else {
                return self.full(clock);
            };
            self.tracked = tracked;
            self.pending = racy;
            changes = found;
        }
        Ok(Reconciled {
            changes,
            scan,
            reliability: self.reliability,
        })
    }

    /// [`reconcile`](Self::reconcile) with a full capture whatever the state: the
    /// answer of a cold run, for callers that cannot rest on event delivery.
    pub fn rescan(&mut self, now: SystemTime) -> Result<Reconciled, CaptureError> {
        let clock = self.clock(now);
        self.check_root();
        self.full(clock)
    }

    /// Compares the root with the one of the last full capture. Another directory at
    /// the root's path means a source that started before the change has been
    /// watching a directory that is no longer the root: it counts as failed until it
    /// starts again, whatever directory it says it watches. Says whether the root is
    /// another directory: the tracked state is then of the old one, whatever the
    /// source says.
    fn check_root(&mut self) -> bool {
        let root = refresh::root_identity(&self.target());
        let moved = self.reconciled && root != self.captured_root;
        // A source that says what it watches is believed only while that is the root.
        let elsewhere = self
            .source_root
            .is_some_and(|watched| Some(watched.0) != root.map(|(directory, _)| directory));
        // Nor does anything vouch for a new directory until a source starts on it.
        if elsewhere || (moved && !self.started_since_capture) {
            self.fail_source();
        }
        moved
    }

    /// A live source turns out not to be one for this root.
    fn fail_source(&mut self) {
        if self.source == Source::Live {
            self.source = Source::Failed;
            if matches!(
                self.reliability,
                Reliability::Trusted | Reliability::Degraded(_)
            ) {
                self.distrust(Reliability::Unknown(UnknownReason::SourceFailed));
            }
        }
    }

    /// Records the time of a reconciliation, for the racy-timestamp rule (stat-only
    /// changes must be rehashed, which B7 requires). A time before the previous one
    /// means the clock was set back, and with it every earlier racy decision is in
    /// doubt.
    fn clock(&mut self, now: SystemTime) -> Clock {
        if self.last_now.is_some_and(|last| now < last) {
            self.degrade(DegradedReason::ClockWentBackwards);
        }
        self.last_now = Some(now);
        Clock {
            now,
            window: self.limits.racy_window,
        }
    }

    fn target(&self) -> Target<'_> {
        Target {
            root: &self.root,
            given: &self.given_root,
            policy: &self.policy,
            options: &self.options,
        }
    }

    fn full(&mut self, clock: Clock) -> Result<Reconciled, CaptureError> {
        self.pending.clear();
        // Read before the capture: a replacement during it then shows as a difference
        // at the next reconcile.
        let root = refresh::root_identity(&self.target());
        let tracked = match refresh::full(&self.target()) {
            Ok(tracked) => tracked,
            Err(error) => {
                // The root itself was unusable. Whatever is there afterwards may be
                // another directory under the same device and inode (the number of a
                // deleted directory is handed out again), so the source must start
                // again, as after a moved root. An error below the root says nothing
                // of the kind.
                let at_root = match &error {
                    CaptureError::Root(_) | CaptureError::RootNotDirectory => true,
                    CaptureError::OutsideRoot { path } => path.as_str().is_empty(),
                    _ => false,
                };
                if at_root {
                    self.fail_source();
                }
                self.reliability = Reliability::Unknown(UnknownReason::RescanFailed);
                return Err(error);
            }
        };
        self.started_since_capture = false;
        self.captured_root = root;
        let changes = ChangeSet::between(&self.tracked, &tracked);
        self.tracked = tracked;
        self.reconciled = true;
        self.partial_reconciles = 0;
        self.reliability = match self.source {
            Source::Live => Reliability::Trusted,
            Source::Absent => Reliability::Unknown(UnknownReason::NoSource),
            Source::Failed => Reliability::Unknown(UnknownReason::SourceFailed),
        };
        if self.reliability == Reliability::Trusted {
            let limit = self.limits.max_pending_paths;
            match refresh::unsettled_entries(&self.root, &self.tracked, clock, limit) {
                Some(racy) => self.pending = racy,
                None => self.degrade(DegradedReason::TooManyPaths),
            }
        }
        Ok(Reconciled {
            changes,
            scan: Scan::Full,
            reliability: self.reliability,
        })
    }

    /// `Trusted` becomes `Degraded(reason)`. A state that is already lower keeps its
    /// first reason.
    fn degrade(&mut self, reason: DegradedReason) {
        if self.reliability == Reliability::Trusted {
            self.distrust(Reliability::Degraded(reason));
        }
    }

    /// Moves to a state below `Trusted`. The next reconcile is a full rescan, so the
    /// pending paths are not needed.
    fn distrust(&mut self, to: Reliability) {
        self.reliability = to;
        self.pending = BTreeSet::new();
    }

    /// A path named by an event. One the watcher cannot place is a sign that it and
    /// the source disagree about what is watched.
    fn touched(&mut self, path: &Path) {
        match self.locate(path) {
            Ok(path) => self.mark(path),
            Err(_) => self.degrade(DegradedReason::UnusableEvent),
        }
    }

    /// Adds a path to walk to. Below `Trusted` everything is read anyway.
    fn mark(&mut self, path: RepoPath) {
        if self.reliability != Reliability::Trusted || self.pending.contains(&path) {
            return;
        }
        if self.pending.len() >= self.limits.max_pending_paths {
            self.degrade(DegradedReason::TooManyPaths);
        } else {
            self.pending.insert(path);
        }
    }

    /// Turns a named path into a repository path, by its text alone: nothing is
    /// resolved on disk, so `..` is refused, not followed.
    fn locate(&self, path: &Path) -> Result<RepoPath, PathRejected> {
        let relative = if path.is_absolute() {
            path.strip_prefix(&self.root)
                .or_else(|_| path.strip_prefix(&self.given_root))
                .map_err(|_| PathRejected::OutsideRoot)?
        } else {
            path
        };
        let bytes = relative.as_os_str().as_encoded_bytes();
        if bytes.len() > MAX_PATH_BYTES {
            return Err(PathRejected::TooLong);
        }
        RepoPath::from_bytes(bytes).map_err(PathRejected::NotARepoPath)
    }
}
