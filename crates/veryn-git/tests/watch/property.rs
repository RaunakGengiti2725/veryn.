//! The equation, over random histories: after any sequence of file operations, hints
//! and source faults, at any reconcile times, with any subset of events lost, a
//! reconciliation leaves the watcher tracking exactly what a cold capture of the root
//! returns.
//!
//! "Reconciliation" is a full capture when an event was lost without a trace (nothing
//! else can find it), and a plain reconcile otherwise. So every reconcile that no
//! silent loss precedes is checked against a cold capture, which holds the look at
//! single paths to the same equation. After a silent loss a plain reconcile may be
//! behind, but only at the paths whose events were lost. A model beside the watcher
//! says when a reconcile must be a full capture (no live source, a time that runs
//! backwards, the staleness bound) and what the reliability must be afterwards.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use veryn_core::snapshot::ProjectSnapshot;
use veryn_git::LinkTargets;
use veryn_git::watch::{
    QueueSource, Reliability, Scan, SourceEvent, UnknownReason, WatchLimits, Watcher,
};
use veryn_store::capture::{self, ProjectOptions};

use crate::support::{Dir, classify, later, policy, set_mtime, summary};

/// Paths operations act on: files and directories, nested, excluded, and names that
/// are a file in one history and a directory in another. The policy file has its own
/// operation, so that most histories keep a policy a capture accepts.
const PATHS: [&str; 15] = [
    "a.ts",
    "b.py",
    "README.md",
    "dir",
    "dir/c.ts",
    "dir/e.txt",
    "dir/sub",
    "dir/sub/d.py",
    "dir/link.ts",
    "other/f.ts",
    "node_modules",
    "node_modules/n.ts",
    "dir/target",
    "dir/target/t.ts",
    "a.ts/below.ts",
];

/// The capture size cap of these tests.
const CAP: u64 = 16;

/// File contents: empty, three of one size, one exactly at the cap and one a byte over.
const CONTENTS: [&str; 6] = [
    "",
    "one\n",
    "two\n",
    "six\n",
    "0123456789abcde\n",
    "0123456789abcdef\n",
];

/// Symlink texts: a file, a directory, a way out of the root, nothing.
const TARGETS: [&str; 4] = ["a.ts", "dir", "../outside", "missing"];

/// Paths an agent might hint or a source might report for no reason: real ones, other
/// spellings of real ones, and ones that name nothing or leave the root.
const STRAY: [&str; 16] = [
    "a.ts",
    "dir/c.ts",
    "dir",
    "dir/sub/d.py",
    "DIR/c.ts",
    "dir/SUB/d.py",
    "A.TS",
    "Readme.md",
    "POLICY.TOML",
    "policy.toml",
    "dir/../a.ts",
    "../outside/x.ts",
    "/etc/passwd",
    "node_modules/n.ts",
    "dir/link.ts/x.ts",
    "a.ts/below.ts",
];

/// The times a reconcile may be given. The first is before every file, so everything
/// is racy; the second is just after the stamps `Touch` sets, so touched files are
/// racy or settled by their index and all others are racy; the last is after
/// everything. Going from a later one to an earlier one is a clock set back.
fn times() -> [SystemTime; 3] {
    let at = |seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
    [at(1_000_000_000), at(TOUCH_BASE + 8), later()]
}

/// `Touch` stamps path `n` with this many seconds since the epoch, plus `n`.
const TOUCH_BASE: u64 = 1_600_000_000;

/// The staleness bound of these tests.
const MAX_TRUSTED: usize = 6;

#[derive(Debug, Clone)]
enum Op {
    Write(usize, usize),
    Remove(usize),
    Rename(usize, usize),
    Link(usize, usize),
    Touch(usize),
    Mkdir(usize),
    /// Writes (0 to 4), removes (5, 6) or breaks (7) the policy file.
    Policy(usize),
    Hint(usize),
    /// An event for a stray path, with nothing behind it.
    Stray(usize),
    Overflow,
    LostWithGap,
    Unrecognized,
    Fail,
    Start,
    /// Reconcile at `times()[n]`.
    Reconcile(usize),
}

fn op() -> impl Strategy<Value = Op> {
    let path = 0..PATHS.len();
    prop_oneof![
        12 => (path.clone(), 0..CONTENTS.len()).prop_map(|(p, c)| Op::Write(p, c)),
        6 => path.clone().prop_map(Op::Remove),
        6 => (path.clone(), path.clone()).prop_map(|(from, to)| Op::Rename(from, to)),
        4 => (path.clone(), 0..TARGETS.len()).prop_map(|(p, t)| Op::Link(p, t)),
        2 => path.clone().prop_map(Op::Touch),
        2 => path.prop_map(Op::Mkdir),
        2 => (0..8_usize).prop_map(Op::Policy),
        3 => (0..STRAY.len()).prop_map(Op::Hint),
        3 => (0..STRAY.len()).prop_map(Op::Stray),
        1 => Just(Op::Overflow),
        1 => Just(Op::LostWithGap),
        1 => Just(Op::Unrecognized),
        1 => Just(Op::Fail),
        2 => Just(Op::Start),
        // Mostly the latest time, so that most reconciles are not forced to be full.
        12 => prop_oneof![1 => Just(0_usize), 2 => Just(1_usize), 9 => Just(2_usize)]
            .prop_map(Op::Reconcile),
    ]
}

/// What `symlink_metadata` says about a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Absent,
    Dir,
    File,
    Symlink,
}

fn kind(path: &Path) -> Kind {
    match fs::symlink_metadata(path) {
        Err(_) => Kind::Absent,
        Ok(meta) if meta.file_type().is_dir() => Kind::Dir,
        Ok(meta) if meta.file_type().is_symlink() => Kind::Symlink,
        Ok(_) => Kind::File,
    }
}

/// Every directory above `rel`, outermost first.
fn above(rel: &str) -> impl Iterator<Item = &str> {
    rel.match_indices('/').map(|(end, _)| &rel[..end])
}

/// Whether every directory above `rel` is a real directory, so that acting on `rel`
/// acts on that very path and not on something reached through a symlink.
fn reachable(root: &Path, rel: &str) -> bool {
    above(rel).all(|dir| kind(&root.join(dir)) == Kind::Dir)
}

fn remove(path: &Path) {
    match kind(path) {
        Kind::Absent => {}
        Kind::Dir => fs::remove_dir_all(path).unwrap(),
        Kind::File | Kind::Symlink => fs::remove_file(path).unwrap(),
    }
}

/// Makes every directory above `rel` a real directory, replacing whatever is in the
/// way, and records each path it created or replaced.
fn make_dirs(root: &Path, rel: &str, touched: &mut Vec<String>) {
    for dir in above(rel) {
        let path = root.join(dir);
        if kind(&path) != Kind::Dir {
            remove(&path);
            fs::create_dir(&path).unwrap();
            touched.push(dir.to_owned());
        }
    }
}

/// Applies a file operation and returns the events a faithful source reports for it:
/// one for each path that was created, replaced, rewritten or removed, by its real
/// name. A directory removed with its contents is one event for the directory.
fn apply(root: &Path, op: &Op) -> Vec<SourceEvent> {
    let mut touched = Vec::new();
    let mut events = Vec::new();
    match *op {
        Op::Write(path, contents) => {
            let rel = PATHS[path];
            make_dirs(root, rel, &mut touched);
            remove(&root.join(rel));
            fs::write(root.join(rel), CONTENTS[contents]).unwrap();
            touched.push(rel.to_owned());
        }
        Op::Link(path, target) => {
            let rel = PATHS[path];
            make_dirs(root, rel, &mut touched);
            remove(&root.join(rel));
            symlink(TARGETS[target], root.join(rel)).unwrap();
            touched.push(rel.to_owned());
        }
        Op::Mkdir(path) => {
            let rel = PATHS[path];
            make_dirs(root, rel, &mut touched);
            if kind(&root.join(rel)) != Kind::Dir {
                remove(&root.join(rel));
                fs::create_dir(root.join(rel)).unwrap();
                touched.push(rel.to_owned());
            }
        }
        Op::Remove(path) => {
            let rel = PATHS[path];
            if reachable(root, rel) {
                remove(&root.join(rel));
            }
            // Reported even when nothing was there: sources repeat themselves.
            touched.push(rel.to_owned());
        }
        Op::Touch(path) => {
            let rel = PATHS[path];
            if reachable(root, rel) && kind(&root.join(rel)) == Kind::File {
                let stamp = SystemTime::UNIX_EPOCH + Duration::from_secs(TOUCH_BASE);
                set_mtime(&root.join(rel), stamp + Duration::from_secs(path as u64));
            }
            touched.push(rel.to_owned());
        }
        Op::Rename(from, to) => {
            let (from, to) = (PATHS[from], PATHS[to]);
            let nested = |a: &str, b: &str| b.strip_prefix(a).is_some_and(|r| r.starts_with('/'));
            let movable = from != to
                && !nested(from, to)
                && !nested(to, from)
                && reachable(root, from)
                && kind(&root.join(from)) != Kind::Absent;
            if movable {
                make_dirs(root, to, &mut touched);
                remove(&root.join(to));
                fs::rename(root.join(from), root.join(to)).unwrap();
                events.push(SourceEvent::Renamed {
                    from: root.join(from),
                    to: root.join(to),
                });
            }
        }
        Op::Policy(kind) => {
            let path = root.join("policy.toml");
            remove(&path);
            match kind {
                0..=4 => fs::write(&path, format!("version = {kind}\n")).unwrap(),
                5..=6 => {}
                _ => fs::create_dir(&path).unwrap(),
            }
            touched.push("policy.toml".to_owned());
        }
        _ => unreachable!("not a file operation: {op:?}"),
    }
    events.extend(
        touched
            .into_iter()
            .map(|rel| SourceEvent::Changed(root.join(rel))),
    );
    events
}

/// Everything a capture lists, as text by path: entries with their link text, excluded
/// directories and the policy file. Two captures are equal exactly when these are.
fn items(snapshot: &ProjectSnapshot, links: &LinkTargets) -> BTreeMap<String, String> {
    let mut items = BTreeMap::new();
    for (path, entry) in snapshot.entries() {
        let link = links
            .get(path)
            .map(|link| link.bytes().escape_ascii().to_string());
        items.insert(path.to_string(), format!("{entry:?} {link:?}"));
    }
    for path in snapshot.excluded_dirs() {
        items.insert(path.to_string(), "excluded directory".to_owned());
    }
    if let Some(policy) = snapshot.policy() {
        let text = format!("policy {}", policy.raw_digest());
        items.insert(policy.path().as_str().to_owned(), text);
    }
    items
}

/// The change set between two captures, worked out here and not by the watcher, in the
/// form of `support::summary`.
fn difference(old: &BTreeMap<String, String>, new: &BTreeMap<String, String>) -> Vec<String> {
    let paths: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    let mut lines = Vec::new();
    for path in paths {
        match (old.get(path), new.get(path)) {
            (None, Some(_)) => lines.push(format!("+{path}")),
            (Some(_), None) => lines.push(format!("-{path}")),
            (Some(before), Some(after)) if before != after => lines.push(format!("~{path}")),
            _ => {}
        }
    }
    lines
}

/// A cold capture of the root with its link texts, or the error of the capture.
fn cold(root: &Path, options: &ProjectOptions) -> Result<BTreeMap<String, String>, String> {
    let snapshot = capture::project(root, &policy(), options).map_err(|e| format!("{e:?}"))?;
    let mut oracle = Watcher::new(root, policy(), options.clone(), WatchLimits::default())
        .map_err(|e| format!("{e:?}"))?;
    oracle.rescan(later()).map_err(|e| format!("{e:?}"))?;
    let links = oracle.link_targets().expect("rescanned");
    assert_eq!(oracle.snapshot(), Some(&snapshot));
    Ok(items(&snapshot, links))
}

fn tracked(watcher: &Watcher) -> BTreeMap<String, String> {
    match (watcher.snapshot(), watcher.link_targets()) {
        (Some(snapshot), Some(links)) => items(snapshot, links),
        _ => BTreeMap::new(),
    }
}

/// Whether the model's source is delivering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Live {
    Never,
    Yes,
    Failed,
}

/// One history: the watcher, its source, and the model that predicts them.
struct History {
    root: PathBuf,
    options: ProjectOptions,
    watcher: Watcher,
    source: QueueSource,
    live: Live,
    /// The time of the previous reconcile.
    last_time: Option<SystemTime>,
    /// Reconciles answered without a full capture since the last one.
    partial: usize,
    /// Paths whose events were lost without a trace since the last full capture.
    lost: BTreeSet<String>,
}

impl History {
    /// Polls and reconciles (or rescans), then checks the answer against the model and
    /// against a cold capture taken at the same moment.
    fn reconcile(&mut self, now: SystemTime, rescan: bool) -> Result<(), TestCaseError> {
        self.watcher.poll(&mut self.source);
        let before = tracked(&self.watcher);
        let must_be_full = rescan
            || self.live != Live::Yes
            || self.last_time.is_some_and(|last| now < last)
            || self.partial >= MAX_TRUSTED;
        self.last_time = Some(now);
        let cold = cold(&self.root, &self.options);
        let result = if rescan {
            self.watcher.rescan(now)
        } else {
            self.watcher.reconcile(now)
        };
        let reconciled = match result {
            Err(error) => {
                // Only a full capture fails, and then a cold capture fails the same way.
                prop_assert_eq!(Err(format!("{error:?}")), cold.map(|_| ()));
                let failed = Reliability::Unknown(UnknownReason::RescanFailed);
                prop_assert_eq!(self.watcher.reliability(), failed);
                prop_assert_eq!(tracked(&self.watcher), before);
                return Ok(());
            }
            Ok(reconciled) => reconciled,
        };
        let after = tracked(&self.watcher);
        // The change set is the difference of the two states, by content.
        prop_assert_eq!(summary(&reconciled.changes), difference(&before, &after));
        if reconciled.scan == Scan::Full {
            self.partial = 0;
            self.lost.clear();
        } else {
            prop_assert!(!must_be_full, "a partial answer where a full one was due");
            self.partial += 1;
        }
        let expected = match self.live {
            Live::Yes => Reliability::Trusted,
            Live::Never => Reliability::Unknown(UnknownReason::NoSource),
            Live::Failed => Reliability::Unknown(UnknownReason::SourceFailed),
        };
        prop_assert_eq!(reconciled.reliability, expected);
        prop_assert_eq!(self.watcher.reliability(), expected);

        if self.lost.is_empty() {
            // An answer was given and nothing was lost: it is the cold capture.
            prop_assert_eq!(Ok(after), cold);
        } else if let Ok(cold) = cold {
            // Behind, but only at or below the paths whose events were lost.
            for path in difference(&after, &cold) {
                let path = &path[1..];
                let excused = self.lost.iter().any(|lost| {
                    path == lost
                        || path
                            .strip_prefix(lost.as_str())
                            .is_some_and(|r| r.starts_with('/'))
                });
                prop_assert!(excused, "{path} differs and no event for it was lost");
            }
        }
        Ok(())
    }
}

/// Runs one history. With `started` false no source ever starts on its own, so until
/// a `Start` operation the watcher is the polling baseline.
fn run(ops: &[(Op, bool)], started: bool) -> Result<(), TestCaseError> {
    let dir = Dir::new("property");
    let root = dir.path().join("root");
    fs::create_dir(&root).unwrap();
    fs::create_dir(dir.path().join("outside")).unwrap();
    fs::write(dir.path().join("outside/x.ts"), "outside the root\n").unwrap();
    for rel in ["a.ts", "dir/c.ts", "dir/sub/d.py", "node_modules/n.ts"] {
        fs::create_dir_all(root.join(rel).parent().unwrap()).unwrap();
        fs::write(root.join(rel), "one\n").unwrap();
    }
    let options = ProjectOptions {
        max_file_bytes: CAP,
        ..ProjectOptions::new(Arc::new(classify))
    };
    let limits = WatchLimits {
        max_trusted_reconciles: MAX_TRUSTED,
        ..WatchLimits::default()
    };
    let mut history = History {
        watcher: Watcher::new(&root, policy(), options.clone(), limits).unwrap(),
        root,
        options,
        source: QueueSource::new(4096),
        live: Live::Never,
        last_time: None,
        partial: 0,
        lost: BTreeSet::new(),
    };
    if started {
        history.source.push(SourceEvent::Started);
        history.live = Live::Yes;
    }
    let times = times();

    for (op, delivered) in ops {
        match op {
            Op::Reconcile(time) => history.reconcile(times[*time], false)?,
            Op::Hint(hint) => {
                let _ = history.watcher.hint(Path::new(STRAY[*hint]));
            }
            Op::Stray(stray) => {
                let path = PathBuf::from(STRAY[*stray]);
                history.source.push(SourceEvent::Changed(path));
            }
            Op::Overflow => history.source.push(SourceEvent::Overflow),
            Op::LostWithGap => history.source.lose(),
            Op::Unrecognized => history.source.push(SourceEvent::Unrecognized),
            Op::Fail => {
                history.source.push(SourceEvent::Failed);
                history.live = Live::Failed;
            }
            Op::Start => {
                history.source.push(SourceEvent::Started);
                history.live = Live::Yes;
            }
            file_operation => {
                let events = apply(&history.root, file_operation);
                if *delivered {
                    events
                        .into_iter()
                        .for_each(|event| history.source.push(event));
                } else {
                    for event in events {
                        let paths = match event {
                            SourceEvent::Changed(path) => vec![path],
                            SourceEvent::Renamed { from, to } => vec![from, to],
                            other => unreachable!("{other:?}"),
                        };
                        for path in paths {
                            let rel = path.strip_prefix(&history.root).unwrap();
                            history.lost.insert(rel.to_str().unwrap().to_owned());
                        }
                    }
                }
            }
        }
    }

    // Whatever was lost, a full reconciliation ends at the cold capture.
    history.reconcile(later(), true)?;
    if history.watcher.snapshot().is_some() && history.watcher.rescan(later()).is_ok() {
        prop_assert!(history.lost.is_empty());
        prop_assert_eq!(
            Ok(tracked(&history.watcher)),
            cold(&history.root, &history.options)
        );
        if history.live == Live::Yes {
            // And from there, with nothing pending, nothing is read and nothing changes.
            let idle = history.watcher.reconcile(later()).unwrap();
            prop_assert_eq!(idle.scan, Scan::Paths(0));
            prop_assert!(idle.changes.is_empty());
        }
    }
    Ok(())
}

/// A fixed seed and no failure files in the source tree, as the other crates'
/// property tests do. Each case builds a directory tree, so the count is modest.
fn config() -> ProptestConfig {
    ProptestConfig {
        cases: 256,
        failure_persistence: None,
        rng_seed: RngSeed::Fixed(20_261_213),
        ..ProptestConfig::default()
    }
}

proptest! {
    #![proptest_config(config())]

    /// Every event delivered: each reconcile equals a cold capture.
    #[test]
    fn with_every_event_delivered_each_reconcile_equals_a_cold_capture(
        ops in prop::collection::vec(op(), 1..40),
    ) {
        let ops: Vec<_> = ops.into_iter().map(|op| (op, true)).collect();
        run(&ops, true)?;
    }

    /// Any subset of events lost: a full reconciliation equals a cold capture, so does
    /// every reconcile that no silent loss precedes, and any other is behind only at
    /// the lost paths.
    #[test]
    fn with_events_lost_reconciliation_equals_a_cold_capture(
        ops in prop::collection::vec((op(), prop::bool::weighted(0.7)), 1..40),
    ) {
        run(&ops, true)?;
    }

    /// No source until the history starts one: the polling baseline, where every
    /// reconcile is a full capture and loses nothing.
    #[test]
    fn without_a_source_every_reconcile_equals_a_cold_capture(
        ops in prop::collection::vec((op(), prop::bool::weighted(0.5)), 1..40),
    ) {
        run(&ops, false)?;
    }
}

/// The helpers above act where they say, so the property is about real histories.
#[test]
fn the_history_helpers_stay_inside_the_root() {
    let dir = Dir::new("helpers");
    let root: PathBuf = dir.path().join("root");
    fs::create_dir(&root).unwrap();
    fs::create_dir(dir.path().join("outside")).unwrap();
    // `dir` becomes a symlink out of the root; operations below it must not follow.
    let dir_index = PATHS.iter().position(|p| *p == "dir").unwrap();
    let below = PATHS.iter().position(|p| *p == "dir/c.ts").unwrap();
    apply(&root, &Op::Link(dir_index, 2));
    assert_eq!(kind(&root.join("dir")), Kind::Symlink);
    apply(&root, &Op::Remove(below));
    apply(&root, &Op::Touch(below));
    assert!(
        fs::read_dir(dir.path().join("outside"))
            .unwrap()
            .next()
            .is_none()
    );
    // A write below it replaces the symlink with a real directory.
    let events = apply(&root, &Op::Write(below, 1));
    assert_eq!(kind(&root.join("dir")), Kind::Dir);
    assert_eq!(
        events,
        [
            SourceEvent::Changed(root.join("dir")),
            SourceEvent::Changed(root.join("dir/c.ts"))
        ]
    );
    assert!(
        fs::read_dir(dir.path().join("outside"))
            .unwrap()
            .next()
            .is_none()
    );
}
