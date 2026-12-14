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

/// Paths operations act on: files and directories, nested, excluded at several
/// depths, names that are a file in one history and a directory in another, and names
/// that differ from another only by case or Unicode normal form. On a filesystem that
/// folds those, an operation on one spelling acts on the entry with the other, and
/// its event carries the spelling the writer used. The policy file has its own
/// operation, so that most histories keep a policy a capture accepts.
const PATHS: [&str; 24] = [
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
    "A.ts",
    "DIR/c.ts",
    "\u{e9}.py",
    "e\u{301}.py",
    "target",
    "target/c.ts",
    "Target/c.ts",
    "dir/sub/venv/v.py",
    "alias.txt",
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
    /// A second name for a file.
    HardLink(usize, usize),
    /// Rewrites a file in place, through whatever names it has.
    Overwrite(usize, usize),
    /// A socket: an entry that is neither a file, a directory nor a symlink.
    Socket(usize),
    /// Writes (0 to 4, under one of two spellings), removes (5, 6) or breaks (7) the
    /// policy file, replaces it by a symlink (8), gives it a second name (9), or
    /// saves it as editors do (10): written under a temporary name and renamed over
    /// the old file, with an event for the temporary name alone; or rewrites it in
    /// place with no event at all (11).
    Policy(usize),
    /// Writes through a symlink to the file it leads to. The event names the symlink.
    Through(usize, usize),
    /// Moves the root directory away and makes a new one at its path. No event.
    SwapRoot,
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
        2 => path.clone().prop_map(Op::Mkdir),
        3 => (path.clone(), path.clone()).prop_map(|(from, to)| Op::HardLink(from, to)),
        4 => (path.clone(), 0..CONTENTS.len()).prop_map(|(p, c)| Op::Overwrite(p, c)),
        1 => path.prop_map(Op::Socket),
        3 => prop_oneof![
            8 => 0..8_usize,
            1 => Just(8_usize),
            1 => Just(9_usize),
            2 => Just(10_usize),
            2 => Just(11_usize)
        ]
        .prop_map(Op::Policy),
        3 => (0..PATHS.len(), 0..CONTENTS.len()).prop_map(|(p, c)| Op::Through(p, c)),
        1 => Just(Op::SwapRoot),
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
    /// A socket.
    Other,
}

fn kind(path: &Path) -> Kind {
    match fs::symlink_metadata(path) {
        Err(_) => Kind::Absent,
        Ok(meta) if meta.file_type().is_dir() => Kind::Dir,
        Ok(meta) if meta.file_type().is_symlink() => Kind::Symlink,
        Ok(meta) if meta.file_type().is_file() => Kind::File,
        Ok(_) => Kind::Other,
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
        Kind::File | Kind::Symlink | Kind::Other => fs::remove_file(path).unwrap(),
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
            // Judged as the filesystem may see the names: `dir` is above `DIR/c.ts`.
            let (folded_from, folded_to) = (fold(from), fold(to));
            let nested = |a: &str, b: &str| b.strip_prefix(a).is_some_and(|r| r.starts_with('/'));
            let movable = from != to
                && !nested(&folded_from, &folded_to)
                && !nested(&folded_to, &folded_from)
                && reachable(root, from)
                && kind(&root.join(from)) != Kind::Absent;
            if movable {
                let same_entry = kind(&root.join(to)) != Kind::Symlink
                    && kind(&root.join(from)) != Kind::Symlink
                    && fs::canonicalize(root.join(to)).ok()
                        == fs::canonicalize(root.join(from)).ok();
                if !same_entry {
                    // Otherwise `to` is another spelling of `from`: a rename of case.
                    make_dirs(root, to, &mut touched);
                    remove(&root.join(to));
                }
                // Making the way to `to` may have replaced what held `from`.
                if fs::rename(root.join(from), root.join(to)).is_ok() {
                    events.push(SourceEvent::Renamed {
                        from: root.join(from),
                        to: root.join(to),
                    });
                }
            }
        }
        Op::HardLink(from, to) => {
            let (from, to) = (PATHS[from], PATHS[to]);
            let linkable = reachable(root, from)
                && kind(&root.join(from)) == Kind::File
                && kind(&root.join(to)) != Kind::Dir
                && fs::canonicalize(root.join(to)).ok() != fs::canonicalize(root.join(from)).ok();
            if linkable {
                make_dirs(root, to, &mut touched);
                remove(&root.join(to));
                // The source may have gone with a replaced directory above `to`.
                if fs::hard_link(root.join(from), root.join(to)).is_ok() {
                    touched.push(to.to_owned());
                }
            }
        }
        Op::Overwrite(path, contents) => {
            let rel = PATHS[path];
            if reachable(root, rel) && kind(&root.join(rel)) == Kind::File {
                // In place: every other name of the file changes with it, and the
                // event names only this one.
                let mut options = fs::File::options();
                let mut file = options
                    .write(true)
                    .truncate(true)
                    .open(root.join(rel))
                    .unwrap();
                std::io::Write::write_all(&mut file, CONTENTS[contents].as_bytes()).unwrap();
            }
            touched.push(rel.to_owned());
        }
        Op::Socket(path) => {
            let rel = PATHS[path];
            make_dirs(root, rel, &mut touched);
            remove(&root.join(rel));
            // A path too long for a socket address leaves nothing behind.
            drop(std::os::unix::net::UnixListener::bind(root.join(rel)));
            touched.push(rel.to_owned());
        }
        Op::Through(path, contents) => {
            let rel = PATHS[path];
            let link = root.join(rel);
            let leads_to_file = reachable(root, rel)
                && kind(&link) == Kind::Symlink
                && fs::metadata(&link).is_ok_and(|target| target.is_file());
            if leads_to_file {
                fs::write(&link, CONTENTS[contents]).unwrap();
            }
            touched.push(rel.to_owned());
        }
        Op::Policy(kind) => {
            // Two spellings: on a filesystem that folds case they are one file, and
            // capture reads it under the name it was asked for.
            let name = if kind % 2 == 1 {
                "POLICY.toml"
            } else {
                "policy.toml"
            };
            let path = root.join(name);
            match kind {
                0..=4 => {
                    remove(&path);
                    fs::write(&path, format!("version = {kind}\n")).unwrap();
                }
                5..=6 => remove(&path),
                7 => {
                    remove(&path);
                    fs::create_dir(&path).unwrap();
                }
                8 => {
                    remove(&path);
                    symlink("a.ts", &path).unwrap();
                }
                11 => {
                    if fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
                        let mut options = fs::File::options();
                        let mut file = options.write(true).truncate(true).open(&path).unwrap();
                        std::io::Write::write_all(&mut file, b"version = 11\n").unwrap();
                    }
                }
                10 => {
                    if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
                        fs::write(root.join("pol.tmp"), "version = 10\n").unwrap();
                        fs::rename(root.join("pol.tmp"), &path).unwrap();
                    }
                }
                _ => {
                    let alias = root.join("alias.txt");
                    if kind_of_policy(&path) {
                        remove(&alias);
                        fs::hard_link(&path, &alias).unwrap();
                    }
                }
            }
            // A new name for the policy file is reported under that name.
            let reported = match kind {
                9 => Some("alias.txt"),
                10 => Some("pol.tmp"),
                // Nobody reports a rewrite in place; the watcher reads the policy.
                11 => None,
                _ => Some(name),
            };
            touched.extend(reported.map(str::to_owned));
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

/// Whether the policy path holds a regular file.
fn kind_of_policy(path: &Path) -> bool {
    kind(path) == Kind::File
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
    /// Whether a full capture has succeeded.
    captured: bool,
    /// Whether the root was swapped for another directory since the last successful
    /// full capture, and whether a source started since then.
    swapped: bool,
    started_since_capture: bool,
    /// How many times the root was swapped, to name the directories moved away.
    swaps: usize,
    /// The time of the previous reconcile.
    last_time: Option<SystemTime>,
    /// Reconciles answered without a full capture since the last one.
    partial: usize,
    /// Paths whose events were lost without a trace since the last full capture,
    /// folded by `fold`.
    lost: BTreeSet<String>,
    /// Whether a hard link was ever made. From then on a lost event may stand for a
    /// change at any other name of the file, so a loss excuses every path.
    links: bool,
    lost_everywhere: bool,
}

/// How the events of one file operation reach the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Delivery {
    /// Every event.
    All,
    /// Only the event for the path the operation was about: directories made or
    /// replaced on the way to it go unreported. The watcher must still be exact.
    Leaf,
    /// None, and no gap to show for it.
    Lost,
}

/// A path as a filesystem that folds case and Unicode normal form sees it, for the
/// names these tests use.
fn fold(path: &str) -> String {
    path.to_lowercase().replace("e\u{301}", "\u{e9}")
}

impl History {
    /// Polls and reconciles (or rescans), then checks the answer against the model and
    /// against a cold capture taken at the same moment.
    fn reconcile(&mut self, now: SystemTime, rescan: bool) -> Result<(), TestCaseError> {
        self.watcher.poll(&mut self.source);
        let before = tracked(&self.watcher);
        // A source that was live before the root became another directory has been
        // watching the wrong one.
        if self.swapped && self.captured && !self.started_since_capture && self.live == Live::Yes {
            self.live = Live::Failed;
        }
        let must_be_full = rescan
            || self.swapped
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
            self.captured = true;
            self.swapped = false;
            self.started_since_capture = false;
            self.partial = 0;
            self.lost.clear();
            self.lost_everywhere = false;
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

        if self.lost.is_empty() && !self.lost_everywhere {
            // An answer was given and nothing was lost: it is the cold capture.
            prop_assert_eq!(Ok(after), cold);
        } else if let (Ok(cold), false) = (cold, self.lost_everywhere) {
            // Behind, but only at or below the paths whose events were lost.
            for path in difference(&after, &cold) {
                let path = fold(&path[1..]);
                let path = path.as_str();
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
fn run(ops: &[(Op, Delivery)], started: bool) -> Result<(), TestCaseError> {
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
        captured: false,
        swapped: false,
        started_since_capture: false,
        swaps: 0,
        last_time: None,
        partial: 0,
        lost: BTreeSet::new(),
        links: false,
        lost_everywhere: false,
    };
    if started {
        history.source.push(SourceEvent::Started);
        history.live = Live::Yes;
        history.started_since_capture = true;
    }
    let times = times();

    for (op, delivery) in ops {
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
                history.started_since_capture = true;
            }
            Op::SwapRoot => {
                history.swaps += 1;
                let moved = dir.path().join(format!("moved-{}", history.swaps));
                fs::rename(&history.root, moved).unwrap();
                fs::create_dir(&history.root).unwrap();
                fs::write(history.root.join("a.ts"), "one\n").unwrap();
                history.swapped = true;
            }
            file_operation => {
                let mut events = apply(&history.root, file_operation);
                // After a hard link, and for a write through a symlink, the path in
                // the event is not the only one that changed.
                history.links |= matches!(file_operation, Op::HardLink(..) | Op::Policy(9));
                let elsewhere = matches!(file_operation, Op::Through(..));
                match delivery {
                    Delivery::All => {}
                    Delivery::Leaf => {
                        // A rename is its own event and comes first; otherwise the
                        // path the operation was about comes last.
                        let own = match events.first() {
                            Some(SourceEvent::Renamed { .. }) => Some(events.swap_remove(0)),
                            _ => events.pop(),
                        };
                        events = own.into_iter().collect();
                    }
                    Delivery::Lost => {
                        history.lost_everywhere |= history.links || elsewhere;
                        for event in events.drain(..) {
                            let paths = match event {
                                SourceEvent::Changed(path) => vec![path],
                                SourceEvent::Renamed { from, to } => vec![from, to],
                                other => unreachable!("{other:?}"),
                            };
                            for path in paths {
                                let rel = path.strip_prefix(&history.root).unwrap();
                                history.lost.insert(fold(rel.to_str().unwrap()));
                            }
                        }
                    }
                }
                for event in events {
                    history.source.push(event);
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
        if history.live == Live::Yes && history.watcher.pending().is_empty() {
            // And from there, with nothing pending, nothing is read and nothing changes.
            // (A hard-linked file stays pending for as long as it has two names.)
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

/// A history in which nothing is lost without a trace: every event arrives, or only
/// the one for the path an operation was about.
fn reported() -> impl Strategy<Value = Vec<(Op, Delivery)>> {
    let delivery = prop_oneof![3 => Just(Delivery::All), 1 => Just(Delivery::Leaf)];
    prop::collection::vec((op(), delivery), 1..40)
}

/// A history in which any operation may go entirely unreported.
fn lossy() -> impl Strategy<Value = Vec<(Op, Delivery)>> {
    let delivery = prop_oneof![
        6 => Just(Delivery::All),
        2 => Just(Delivery::Leaf),
        3 => Just(Delivery::Lost)
    ];
    prop::collection::vec((op(), delivery), 1..40)
}

proptest! {
    #![proptest_config(config())]

    /// Nothing lost without a trace: each reconcile equals a cold capture.
    #[test]
    fn with_every_change_reported_each_reconcile_equals_a_cold_capture(ops in reported()) {
        run(&ops, true)?;
    }

    /// Any subset of events lost: a full reconciliation equals a cold capture, so does
    /// every reconcile that no silent loss precedes, and any other is behind only at
    /// the lost paths.
    #[test]
    fn with_events_lost_reconciliation_equals_a_cold_capture(ops in lossy()) {
        run(&ops, true)?;
    }

    /// No source until the history starts one: the polling baseline, where every
    /// reconcile is a full capture and loses nothing.
    #[test]
    fn without_a_source_every_reconcile_equals_a_cold_capture(ops in lossy()) {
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
