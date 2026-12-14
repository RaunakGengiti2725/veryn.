//! The equation, over random histories: after any sequence of file operations, hints
//! and source faults, with any subset of events lost, a reconciliation leaves the
//! watcher tracking exactly what a cold capture of the root returns.
//!
//! "Reconciliation" is a full rescan when an event was lost without a trace (nothing
//! else can find it), and a plain reconcile otherwise: every reconcile that follows a
//! history with no silent loss is checked against a cold capture too, so the look at
//! single paths is held to the same equation.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use veryn_git::watch::{
    QueueSource, Reconciled, Reliability, Scan, SourceEvent, WatchLimits, Watcher,
};
use veryn_store::capture::{self, ProjectOptions};

use crate::support::{Dir, classify, later, policy, set_mtime};

/// Paths operations act on: files and directories, nested, excluded, the policy file,
/// and names that are a file in one history and a directory in another.
const PATHS: [&str; 16] = [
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
    "policy.toml",
    "a.ts/below.ts",
];

/// File contents: empty, three of one size, and one over the capture cap of the test.
const CONTENTS: [&str; 5] = ["", "one\n", "two\n", "six\n", "seventeen bytes!!\n"];

/// Symlink texts: a file, a directory, a way out of the root, nothing.
const TARGETS: [&str; 4] = ["a.ts", "dir", "../outside", "missing"];

/// Hints an agent might send, honest and not.
const HINTS: [&str; 14] = [
    "a.ts",
    "dir/c.ts",
    "dir",
    "dir/sub/d.py",
    "DIR/c.ts",
    "A.TS",
    "POLICY.TOML",
    "policy.toml",
    "dir/../a.ts",
    "../outside/x.ts",
    "/etc/passwd",
    "node_modules/n.ts",
    "dir/link.ts/x.ts",
    "a.ts/below.ts",
];

#[derive(Debug, Clone)]
enum Op {
    Write(usize, usize),
    Remove(usize),
    Rename(usize, usize),
    Link(usize, usize),
    Touch(usize),
    Mkdir(usize),
    Hint(usize),
    Overflow,
    LostWithGap,
    Unrecognized,
    Restart,
    Reconcile,
}

fn op() -> impl Strategy<Value = Op> {
    let path = 0..PATHS.len();
    prop_oneof![
        6 => (path.clone(), 0..CONTENTS.len()).prop_map(|(p, c)| Op::Write(p, c)),
        3 => path.clone().prop_map(Op::Remove),
        3 => (path.clone(), path.clone()).prop_map(|(from, to)| Op::Rename(from, to)),
        2 => (path.clone(), 0..TARGETS.len()).prop_map(|(p, t)| Op::Link(p, t)),
        1 => path.clone().prop_map(Op::Touch),
        1 => path.prop_map(Op::Mkdir),
        2 => (0..HINTS.len()).prop_map(Op::Hint),
        1 => prop_oneof![
            Just(Op::Overflow),
            Just(Op::LostWithGap),
            Just(Op::Unrecognized),
            Just(Op::Restart)
        ],
        5 => Just(Op::Reconcile),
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
                let stamp = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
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
        _ => unreachable!("not a file operation: {op:?}"),
    }
    events.extend(
        touched
            .into_iter()
            .map(|rel| SourceEvent::Changed(root.join(rel))),
    );
    events
}

/// The watcher's tracked state against a cold capture taken now, errors included.
fn check(watcher: &Watcher, options: &ProjectOptions) -> Result<(), TestCaseError> {
    let cold = capture::project(watcher.root(), &policy(), options);
    let mut oracle = Watcher::new(
        watcher.root(),
        policy(),
        options.clone(),
        WatchLimits::default(),
    )
    .unwrap();
    let rescanned = oracle.rescan(later());
    prop_assert_eq!(rescanned.is_ok(), cold.is_ok());
    if let Ok(cold) = cold {
        let tracked = watcher.snapshot().expect("reconciled");
        prop_assert_eq!(tracked.manifest(), cold.manifest());
        prop_assert_eq!(tracked, &cold);
        prop_assert_eq!(watcher.link_targets(), oracle.link_targets());
    }
    Ok(())
}

fn run(ops: &[(Op, bool)]) -> Result<(), TestCaseError> {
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
        max_file_bytes: 16,
        ..ProjectOptions::new(Arc::new(classify))
    };
    let mut watcher =
        Watcher::new(&root, policy(), options.clone(), WatchLimits::default()).unwrap();
    let mut source = QueueSource::new(4096);
    source.push(SourceEvent::Started);
    watcher.poll(&mut source);
    watcher.reconcile(later()).unwrap();
    check(&watcher, &options)?;

    // Whether a change may exist that the source never reported in any way.
    let mut silent_loss = false;
    let reconcile = |watcher: &mut Watcher,
                     source: &mut QueueSource,
                     silent_loss: &mut bool,
                     full: bool|
     -> Result<(), TestCaseError> {
        watcher.poll(source);
        let before = (watcher.snapshot().cloned(), watcher.link_targets().cloned());
        let cold = capture::project(watcher.root(), &policy(), &options);
        let result: Result<Reconciled, _> = if full {
            watcher.rescan(later())
        } else {
            watcher.reconcile(later())
        };
        match result {
            Err(error) => {
                // Only a full capture fails, and then a cold capture fails the same way.
                prop_assert_eq!(Err(error), cold.map(|_| ()));
                prop_assert!(!matches!(watcher.reliability(), Reliability::Trusted));
            }
            Ok(reconciled) => {
                if reconciled.scan == Scan::Full {
                    *silent_loss = false;
                }
                if !*silent_loss {
                    // An answer was given, so a cold capture must succeed as well.
                    prop_assert!(cold.is_ok());
                    check(watcher, &options)?;
                }
                prop_assert_eq!(reconciled.reliability, Reliability::Trusted);
                let after = (watcher.snapshot().cloned(), watcher.link_targets().cloned());
                prop_assert_eq!(reconciled.changes.is_empty(), before == after);
            }
        }
        Ok(())
    };

    for (op, delivered) in ops {
        match op {
            Op::Reconcile => reconcile(&mut watcher, &mut source, &mut silent_loss, false)?,
            Op::Hint(hint) => {
                let _ = watcher.hint(Path::new(HINTS[*hint]));
            }
            Op::Overflow => source.push(SourceEvent::Overflow),
            Op::LostWithGap => source.lose(),
            Op::Unrecognized => source.push(SourceEvent::Unrecognized),
            Op::Restart => {
                source.push(SourceEvent::Failed);
                source.push(SourceEvent::Started);
            }
            file_operation => {
                let events = apply(&root, file_operation);
                if *delivered {
                    events.into_iter().for_each(|event| source.push(event));
                } else {
                    silent_loss = true;
                }
            }
        }
    }

    // Whatever was lost, a full reconciliation ends at the cold capture.
    reconcile(&mut watcher, &mut source, &mut silent_loss, true)?;
    if watcher.rescan(later()).is_ok() {
        prop_assert!(!silent_loss);
        check(&watcher, &options)?;
        // And from there, with nothing pending, nothing is read and nothing changes.
        let idle = watcher.reconcile(later()).unwrap();
        prop_assert_eq!(idle.scan, Scan::Paths(0));
        prop_assert!(idle.changes.is_empty());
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
        run(&ops)?;
    }

    /// Any subset of events lost: a full reconciliation equals a cold capture, and so
    /// does every reconcile that no silent loss precedes.
    #[test]
    fn with_events_lost_reconciliation_equals_a_cold_capture(
        ops in prop::collection::vec((op(), prop::bool::weighted(0.7)), 1..40),
    ) {
        run(&ops)?;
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
