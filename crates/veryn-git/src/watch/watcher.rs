//! The decision core: reliability, pending paths and reconciliation.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use veryn_core::id::{RepoPath, RepoPathError};
use veryn_core::snapshot::ProjectSnapshot;
use veryn_store::capture::{CaptureError, ProjectOptions};

use super::changes::ChangeSet;
use super::refresh::{self, Clock, Pending, Target, Tracked};
use super::reliability::{DegradedReason, Reliability, UnknownReason};
use super::source::{ChangeSource, RootIdentity, Sequenced, SourceEvent};
use crate::overlay::LinkTargets;

/// Longest path, in bytes, an event may name. A longer one is unusable.
pub const MAX_PATH_BYTES: usize = 4096;

/// The bounds of a [`Watcher`]. Passing one lowers the reliability; nothing grows
/// beyond it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchLimits {
    /// Most paths that may be pending at once.
    pub max_pending_paths: usize,
    /// Most paths below excluded directories that may be waiting to be examined. They
    /// cost one `stat` each and nothing is read, so the limit is larger than the one
    /// for pending paths: a build may write thousands of files between two reconciles.
    pub max_probe_paths: usize,
    /// Most events one [`Watcher::poll`] takes from its source.
    pub max_events_per_poll: usize,
    /// Most reconciles in a row that may be answered without a full capture. The
    /// next one is a full capture, which finds any change whose event was lost without
    /// a trace. Zero makes every reconcile a full capture.
    pub max_trusted_reconciles: usize,
    /// How long after its modification time a file is still read again without an
    /// event: at least the coarsest timestamp step of the filesystems in use.
    pub racy_window: Duration,
}

impl Default for WatchLimits {
    /// 4,096 pending paths, 65,536 probes, 65,536 events per poll, a full capture
    /// after 32 reconciles without one, and a two-second window (the timestamp step
    /// of FAT, the coarsest in common use).
    ///
    /// 32 is a guess on the careful side: with one reconcile per agent edit, a silent
    /// loss is found within a few dozen edits, and at most one reconcile in 33 pays
    /// for a full capture.
    fn default() -> Self {
        Self {
            max_pending_paths: 4096,
            max_events_per_poll: 65_536,
            max_probe_paths: 65_536,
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
    /// The reliability when the call began, which decided the scan.
    pub before: Reliability,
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

/// Where a path named by an event or a hint lies.
enum Located {
    /// A path capture may list.
    Inside(RepoPath),
    /// Below a directory with an excluded name: capture lists nothing there if that
    /// directory is a real one. The next reconcile checks that it is, and that the
    /// path is not a second name of a file capture does list.
    Below(RepoPath),
    Rejected(PathRejected),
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
    /// The sequence number the next event must carry.
    next_sequence: Option<u64>,
    /// Paths to look at in the next reconcile. Used only while `Trusted`.
    pending: BTreeSet<RepoPath>,
    /// Paths reported below a directory with an excluded name. Used only while
    /// `Trusted`, with a limit of their own.
    probes: BTreeSet<RepoPath>,
    /// The directory the source last polled says it watches.
    source_root: Option<RootIdentity>,
    /// The root directory and the policy file as they were just before the last
    /// full capture.
    anchors: refresh::Anchors,
    /// Whether a source has started since the last full capture. Such a source was
    /// started on the root as it is now.
    started_since_capture: bool,
    /// Whether the last full capture failed.
    rescan_failed: bool,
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
            next_sequence: None,
            pending: BTreeSet::new(),
            probes: BTreeSet::new(),
            source_root: None,
            anchors: refresh::Anchors::default(),
            started_since_capture: false,
            rescan_failed: false,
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

    /// The paths the next reconcile will look at if the state is still `Trusted`.
    pub fn pending(&self) -> &BTreeSet<RepoPath> {
        &self.pending
    }

    /// Paths reported below a directory with an excluded name. The next reconcile
    /// checks that each such directory is still a real one tracked as excluded, and
    /// that no path is a second name of a file outside it.
    pub fn probes(&self) -> &BTreeSet<RepoPath> {
        &self.probes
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
                self.distrust(if self.rescan_failed {
                    Reliability::Unknown(UnknownReason::RescanFailed)
                } else if self.reconciled {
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
            SourceEvent::Unrecognized => self.degrade(DegradedReason::UnrecognizedEvent),
            SourceEvent::Changed(path) => self.touched(&path),
            SourceEvent::Renamed { from, to } => {
                self.touched(&from);
                self.touched(&to);
            }
        }
    }

    /// Takes in a path that an agent says it edited, absolute or relative to the root.
    ///
    /// A hint is advice: it adds the path to those the next reconcile looks at, and
    /// that is all it can do. It never marks anything clean and never improves the
    /// reliability. A path below an excluded directory name is accepted and stands
    /// for that directory. A path that cannot name anything under the root is
    /// refused and changes nothing; unlike such a path in an event, it says nothing
    /// about the source. More hints than may be pending lower the reliability, like
    /// any other pending path.
    pub fn hint(&mut self, path: &Path) -> Result<(), PathRejected> {
        match self.locate(path) {
            Located::Inside(path) => self.mark(path, false),
            Located::Below(excluded) => self.mark(excluded, true),
            Located::Rejected(rejected) => return Err(rejected),
        }
        Ok(())
    }

    /// Takes in every event the source has waiting, up to
    /// [`WatchLimits::max_events_per_poll`]. If the source still holds one after that,
    /// the reliability is lowered, since this call did not see everything.
    ///
    /// When the source is empty, the number it will give its next event is compared
    /// with the number the watcher expects: a difference means the last events were
    /// lost, which no later event has shown yet.
    pub fn poll(&mut self, source: &mut dyn ChangeSource) {
        // A source that watches another directory than the last one polled is
        // another source: what the old one said about being live does not carry over.
        let watched = source.watched_root();
        if watched != self.source_root {
            self.source_root = watched;
            self.fail_source();
        }
        for _ in 0..self.limits.max_events_per_poll {
            match source.next_event() {
                Some(event) => self.observe(event),
                None => return self.caught_up(source),
            }
        }
        match source.next_event() {
            None => self.caught_up(source),
            Some(event) => {
                self.observe(event);
                self.degrade(DegradedReason::TooManyEvents);
            }
        }
    }

    /// The source is empty: checks that nothing was lost after the last event taken.
    fn caught_up(&mut self, source: &dyn ChangeSource) {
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
    /// full capture or [`WatchLimits::max_trusted_reconciles`] is reached. In every
    /// other state the root is captured in full.
    ///
    /// An error is that of the full capture. The tracked state then stays as it was
    /// and the reliability is `Unknown(RescanFailed)`.
    pub fn reconcile(&mut self, now: SystemTime) -> Result<Reconciled, CaptureError> {
        let clock = self.clock(now);
        if self.partial_reconciles >= self.limits.max_trusted_reconciles {
            self.degrade(DegradedReason::StalenessBound);
        }
        let anchors = self.check_root();
        let before = self.reliability;
        if before != Reliability::Trusted {
            return self.full(clock, before);
        }
        // The policy file was replaced, removed, created or rewritten since the last
        // capture. Capture reads it by its own rules, and an event for it may never
        // come (a save by rename is reported under the temporary name). Its bytes are
        // compared as well as its identity: a rewrite in place keeps the identity,
        // and the identity is read just before a capture, not during it.
        if anchors.policy != self.anchors.policy
            || !refresh::policy_matches(&self.target(), &self.tracked)
        {
            return self.full(clock, before);
        }
        self.partial_reconciles = self.partial_reconciles.saturating_add(1);
        if self.pending.is_empty() && self.probes.is_empty() {
            return Ok(Reconciled {
                changes: ChangeSet::default(),
                scan: Scan::Paths(0),
                before,
                reliability: before,
            });
        }
        let pending = Pending {
            paths: &self.pending,
            probes: &self.probes,
        };
        let Some((tracked, racy)) = refresh::paths(&self.target(), &self.tracked, &pending, clock)
        else {
            return self.full(clock, before);
        };
        let changes = ChangeSet::between(&self.tracked, &tracked);
        let scan = Scan::Paths(self.pending.len() + self.probes.len());
        self.tracked = tracked;
        self.pending = racy;
        self.probes = BTreeSet::new();
        Ok(Reconciled {
            changes,
            scan,
            before,
            reliability: self.reliability,
        })
    }

    /// [`reconcile`](Self::reconcile) with a full capture whatever the state: the
    /// answer of a cold run, for callers that cannot rest on event delivery.
    pub fn rescan(&mut self, now: SystemTime) -> Result<Reconciled, CaptureError> {
        let clock = self.clock(now);
        self.check_root();
        self.full(clock, self.reliability)
    }

    /// Reads the anchors and compares the root with the one of the last full capture.
    /// Another directory at the root's path means a source that started before the
    /// change has been watching a directory that is no longer the root: it counts as
    /// failed until it starts again.
    fn check_root(&mut self) -> refresh::Anchors {
        let anchors = refresh::anchors(&self.target());
        let moved = self.reconciled && anchors.root != self.anchors.root;
        // A source that says what it watches is believed only while that is the root.
        let elsewhere = self
            .source_root
            .is_some_and(|watched| Some(watched.0) != anchors.root);
        if elsewhere || (moved && self.source_root.is_none() && !self.started_since_capture) {
            self.fail_source();
        }
        anchors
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

    /// Records the time of a reconciliation. A time before the previous one means the
    /// clock was set back, and with it every earlier racy decision is in doubt.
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

    fn full(&mut self, clock: Clock, before: Reliability) -> Result<Reconciled, CaptureError> {
        self.pending.clear();
        self.probes.clear();
        // Read before the capture: a replacement during it then shows as a difference
        // at the next reconcile.
        let anchors = refresh::anchors(&self.target());
        let tracked = match refresh::full(&self.target()) {
            Ok(tracked) => tracked,
            Err(error) => {
                self.rescan_failed = true;
                self.reliability = Reliability::Unknown(UnknownReason::RescanFailed);
                return Err(error);
            }
        };
        self.rescan_failed = false;
        self.started_since_capture = false;
        self.anchors = anchors;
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
            before,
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
        self.probes = BTreeSet::new();
    }

    /// A path named by an event.
    fn touched(&mut self, path: &Path) {
        match self.locate(path) {
            Located::Inside(path) => self.mark(path, false),
            Located::Below(excluded) => self.mark(excluded, true),
            Located::Rejected(PathRejected::OutsideRoot) => {
                self.degrade(DegradedReason::PathOutsideRoot);
            }
            Located::Rejected(_) => self.degrade(DegradedReason::UnusablePath),
        }
    }

    /// Adds a path to look at, or a probe of an excluded directory. Below `Trusted`
    /// everything is looked at anyway.
    fn mark(&mut self, path: RepoPath, probe: bool) {
        let (set, limit) = if probe {
            (&self.probes, self.limits.max_probe_paths)
        } else {
            (&self.pending, self.limits.max_pending_paths)
        };
        if self.reliability != Reliability::Trusted || set.contains(&path) {
            return;
        }
        if set.len() >= limit {
            self.degrade(DegradedReason::TooManyPaths);
        } else if probe {
            self.probes.insert(path);
        } else {
            self.pending.insert(path);
        }
    }

    /// Turns a named path into a repository path, by its text alone: nothing is
    /// resolved on disk, so `..` is refused, not followed.
    fn locate(&self, path: &Path) -> Located {
        let relative = if path.is_absolute() {
            let stripped = path
                .strip_prefix(&self.root)
                .or_else(|_| path.strip_prefix(&self.given_root));
            match stripped {
                Ok(relative) => relative,
                Err(_) => return Located::Rejected(PathRejected::OutsideRoot),
            }
        } else {
            path
        };
        let bytes = relative.as_os_str().as_encoded_bytes();
        if bytes.len() > MAX_PATH_BYTES {
            return Located::Rejected(PathRejected::TooLong);
        }
        let path = match RepoPath::from_bytes(bytes) {
            Ok(path) => path,
            Err(error) => return Located::Rejected(PathRejected::NotARepoPath(error)),
        };
        // A segment before the last with an excluded name: if it is a real directory,
        // capture lists it and nothing below it. Whether it is one cannot be told from
        // the text (it may be a symlink, or another spelling of an ordinary directory),
        // so the next reconcile checks that directory, and the path itself.
        if refresh::excluded_prefix(path.as_str(), &self.options.excluded_dir_names).is_some() {
            return Located::Below(path);
        }
        Located::Inside(path)
    }
}
