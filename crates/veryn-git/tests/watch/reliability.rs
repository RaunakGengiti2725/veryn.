//! The reliability state machine: what lowers it, what a lowered state forces, and what
//! restores it.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use veryn_core::id::ContentDigest;
use veryn_git::watch::{
    ChangeSource, DegradedReason, QueueSource, Reliability, Scan, Sequenced, SourceEvent,
    UnknownReason, WatchLimits, Watcher,
};
use veryn_store::capture::{CaptureError, PolicyError};

use crate::support::{Rig, assert_fresh, key, later, options, policy, summary};

const FILES: [(&str, &str); 3] = [
    ("src/app.ts", "export const app = 1;\n"),
    ("src/lib.py", "lib = 1\n"),
    ("README.md", "read me\n"),
];

fn degraded(reason: DegradedReason) -> Reliability {
    Reliability::Degraded(reason)
}

#[test]
fn a_new_watcher_knows_nothing_and_its_first_reconcile_is_a_full_capture() {
    let mut rig = Rig::cold("first", &FILES, WatchLimits::default());
    let never = Reliability::Unknown(UnknownReason::NeverReconciled);
    assert_eq!(rig.watcher.reliability(), never);
    assert!(rig.watcher.snapshot().is_none());
    assert!(rig.watcher.link_targets().is_none());

    // A started source does not make an unreconciled watcher any better.
    rig.source.push(SourceEvent::Started);
    rig.watcher.poll(&mut rig.source);
    assert_eq!(rig.watcher.reliability(), never);

    let first = rig.reconcile();
    assert_eq!(first.scan, Scan::Full);
    assert_eq!(first.before, never);
    assert_eq!(first.reliability, Reliability::Trusted);
    assert_eq!(
        summary(&first.changes),
        ["+README.md", "+src/app.ts", "+src/lib.py"]
    );
    assert_fresh(&rig.watcher);

    // Trusted with nothing pending: nothing is read and nothing changed.
    let second = rig.reconcile();
    assert_eq!(second.scan, Scan::Paths(0));
    assert!(second.changes.is_empty());
    assert_eq!(second.reliability, Reliability::Trusted);
}

/// The polling baseline: no source, so every reconcile is a full capture and the state
/// never claims more than `Unknown`.
#[test]
fn without_a_source_every_reconcile_is_a_full_rescan() {
    let mut rig = Rig::cold("poll", &FILES, WatchLimits::default());
    let no_source = Reliability::Unknown(UnknownReason::NoSource);
    assert_eq!(rig.reconcile().reliability, no_source);

    rig.write("src/app.ts", "export const app = 2;\n");
    rig.write("src/new.ts", "new\n");
    fs::remove_file(rig.root().join("src/lib.py")).unwrap();
    let polled = rig.reconcile();
    assert_eq!(polled.scan, Scan::Full);
    assert_eq!(polled.before, no_source);
    assert_eq!(polled.reliability, no_source);
    assert_eq!(
        summary(&polled.changes),
        ["~src/app.ts", "-src/lib.py", "+src/new.ts"]
    );
    assert_fresh(&rig.watcher);

    let idle = rig.reconcile();
    assert_eq!(idle.scan, Scan::Full);
    assert!(idle.changes.is_empty());
}

/// An event lost without a trace is invisible while `Trusted`: that is the documented
/// limit. The full rescan finds it.
#[test]
fn a_dropped_modify_event_is_caught_by_reconciliation() {
    let mut rig = Rig::trusted("dropmod", &FILES);
    rig.write("src/app.ts", "export const app = 2;\n");

    let blind = rig.reconcile();
    assert_eq!(blind.scan, Scan::Paths(0));
    assert!(blind.changes.is_empty());

    let found = rig.rescan();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(summary(&found.changes), ["~src/app.ts"]);
    assert_eq!(
        found.changes.changes()[&key("src/app.ts")].digest(),
        Some(ContentDigest::of_bytes(b"export const app = 2;\n"))
    );
    assert_fresh(&rig.watcher);
}

#[test]
fn a_dropped_create_event_is_caught_by_reconciliation() {
    let mut rig = Rig::trusted("dropadd", &FILES);
    rig.write("src/deep/new.ts", "new\n");
    assert!(rig.reconcile().changes.is_empty());
    let found = rig.rescan();
    assert_eq!(summary(&found.changes), ["+src/deep/new.ts"]);
    assert_fresh(&rig.watcher);
}

#[test]
fn a_dropped_delete_event_is_caught_by_reconciliation() {
    let mut rig = Rig::trusted("dropdel", &FILES);
    fs::remove_file(rig.root().join("src/lib.py")).unwrap();
    assert!(rig.reconcile().changes.is_empty());
    let found = rig.rescan();
    assert_eq!(summary(&found.changes), ["-src/lib.py"]);
    assert_eq!(found.changes.changes()[&key("src/lib.py")].digest(), None);
    assert_fresh(&rig.watcher);
}

/// A drop that leaves a hole in the sequence is seen at once, and the next reconcile
/// rescans by itself.
#[test]
fn a_sequence_gap_degrades_and_the_next_reconcile_rescans() {
    let mut rig = Rig::trusted("gap", &FILES);
    rig.write("src/app.ts", "export const app = 2;\n");
    rig.source.lose();
    rig.write("README.md", "read me again\n");
    rig.changed("README.md");
    rig.watcher.poll(&mut rig.source);
    assert_eq!(
        rig.watcher.reliability(),
        degraded(DegradedReason::SequenceGap)
    );
    assert!(rig.watcher.pending().is_empty());

    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(found.before, degraded(DegradedReason::SequenceGap));
    assert_eq!(found.reliability, Reliability::Trusted);
    assert_eq!(summary(&found.changes), ["~src/app.ts"]);
    assert_fresh(&rig.watcher);
}

#[test]
fn an_overflow_forces_a_full_rescan_before_answering() {
    let mut rig = Rig::trusted("overflow", &FILES);
    rig.write("src/app.ts", "export const app = 2;\n");
    rig.write("src/lib.py", "lib = 2\n");
    // The source saw one change and lost the rest.
    rig.changed("src/lib.py");
    rig.source.push(SourceEvent::Overflow);
    rig.watcher.poll(&mut rig.source);
    assert_eq!(
        rig.watcher.reliability(),
        degraded(DegradedReason::Overflow)
    );

    // Later events do not repair it, and the first reason is kept.
    rig.changed("README.md");
    rig.source.push(SourceEvent::Unrecognized);
    rig.watcher.poll(&mut rig.source);
    assert_eq!(
        rig.watcher.reliability(),
        degraded(DegradedReason::Overflow)
    );

    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(found.reliability, Reliability::Trusted);
    assert_eq!(summary(&found.changes), ["~src/app.ts", "~src/lib.py"]);
    assert_fresh(&rig.watcher);
}

/// A failed source leaves nothing to trust. A rescan answers correctly for the moment
/// and stays `Unknown`; only a restart followed by a rescan is `Trusted` again.
#[test]
fn a_source_failure_is_unknown_until_restart_and_rescan() {
    let mut rig = Rig::trusted("fail", &FILES);
    let failed = Reliability::Unknown(UnknownReason::SourceFailed);
    rig.source.push(SourceEvent::Failed);
    rig.watcher.poll(&mut rig.source);
    assert_eq!(rig.watcher.reliability(), failed);

    rig.write("src/app.ts", "export const app = 2;\n");
    let while_dead = rig.reconcile();
    assert_eq!(while_dead.scan, Scan::Full);
    assert_eq!(summary(&while_dead.changes), ["~src/app.ts"]);
    assert_eq!(while_dead.reliability, failed);
    // Nobody is watching: the next change is found only because every reconcile rescans.
    rig.write("src/app.ts", "export const app = 3;\n");
    let again = rig.reconcile();
    assert_eq!(again.scan, Scan::Full);
    assert_eq!(summary(&again.changes), ["~src/app.ts"]);
    assert_eq!(again.reliability, failed);

    // The source is back. What happened while it was away is unknown: one more rescan.
    rig.write("src/lib.py", "lib = 2\n");
    rig.source.push(SourceEvent::Started);
    rig.watcher.poll(&mut rig.source);
    assert_eq!(
        rig.watcher.reliability(),
        degraded(DegradedReason::SourceStarted)
    );
    let restored = rig.reconcile();
    assert_eq!(restored.scan, Scan::Full);
    assert_eq!(summary(&restored.changes), ["~src/lib.py"]);
    assert_eq!(restored.reliability, Reliability::Trusted);

    // And events count again.
    rig.write("src/lib.py", "lib = 3\n");
    rig.changed("src/lib.py");
    let incremental = rig.reconcile();
    assert_eq!(incremental.scan, Scan::Paths(1));
    assert_eq!(summary(&incremental.changes), ["~src/lib.py"]);
    assert_fresh(&rig.watcher);
}

#[test]
fn an_unrecognized_event_degrades() {
    let mut rig = Rig::trusted("unrecognized", &FILES);
    rig.source.push(SourceEvent::Unrecognized);
    rig.watcher.poll(&mut rig.source);
    assert_eq!(
        rig.watcher.reliability(),
        degraded(DegradedReason::UnrecognizedEvent)
    );
    assert_eq!(rig.reconcile().scan, Scan::Full);
    assert_eq!(rig.watcher.reliability(), Reliability::Trusted);
}

/// An event the watcher cannot place inside the root is a sign the source and the
/// watcher disagree about what is watched: rescan.
#[test]
fn events_outside_the_root_or_with_unusable_paths_degrade() {
    let outside = DegradedReason::PathOutsideRoot;
    let unusable = DegradedReason::UnusablePath;
    let mut rig = Rig::trusted("outside", &FILES);
    let root = rig.root().to_path_buf();
    let sibling = root.with_file_name("elsewhere").join("x.ts");
    let cases: Vec<(PathBuf, DegradedReason)> = vec![
        (PathBuf::from("/etc/passwd"), outside),
        (sibling, outside),
        (PathBuf::from("../x.ts"), unusable),
        (root.join("src/../../x.ts"), unusable),
        (root.clone(), unusable),
        (PathBuf::from(""), unusable),
        (PathBuf::from("src\\app.ts"), unusable),
        (PathBuf::from(OsStr::from_bytes(b"src/\xff.ts")), unusable),
        (root.join(OsStr::from_bytes(b"\xff\xfe")), unusable),
        (PathBuf::from("a/".repeat(4000)), unusable),
        (PathBuf::from("x".repeat(5000)), unusable),
    ];
    for (path, reason) in cases {
        rig.source.push(SourceEvent::Changed(path.clone()));
        rig.watcher.poll(&mut rig.source);
        assert_eq!(rig.watcher.reliability(), degraded(reason), "{path:?}");
        let rescanned = rig.reconcile();
        assert_eq!(rescanned.scan, Scan::Full, "{path:?}");
        assert!(rescanned.changes.is_empty());
        assert_eq!(rescanned.reliability, Reliability::Trusted);
    }
    // Either end of a rename counts.
    rig.source.push(SourceEvent::Renamed {
        from: root.join("src/app.ts"),
        to: PathBuf::from("/tmp/app.ts"),
    });
    rig.watcher.poll(&mut rig.source);
    assert_eq!(rig.watcher.reliability(), degraded(outside));
}

/// Events may name paths relative to the root, below the canonical root, or below the
/// root as it was given to the watcher.
#[test]
fn relative_and_absolute_event_paths_name_the_same_file() {
    let mut rig = Rig::trusted("spelling", &FILES);
    let root = rig.root().to_path_buf();
    for (n, path) in [PathBuf::from("src/app.ts"), root.join("src/app.ts")]
        .into_iter()
        .enumerate()
    {
        rig.write("src/app.ts", format!("export const app = {};\n", n + 10));
        rig.source.push(SourceEvent::Changed(path));
        let found = rig.reconcile();
        assert_eq!(found.scan, Scan::Paths(1));
        assert_eq!(summary(&found.changes), ["~src/app.ts"]);
    }

    // A root given through a symlink: events may use that spelling too.
    let alias = rig.beside("alias");
    std::os::unix::fs::symlink(&root, &alias).unwrap();
    let mut watcher = Watcher::new(&alias, policy(), options(), WatchLimits::default()).unwrap();
    assert_eq!(watcher.root(), root);
    let mut source = QueueSource::new(8);
    source.push(SourceEvent::Started);
    watcher.poll(&mut source);
    watcher.reconcile(later()).unwrap();
    rig.write("src/app.ts", "export const app = 99;\n");
    source.push(SourceEvent::Changed(alias.join("src/app.ts")));
    watcher.poll(&mut source);
    let found = watcher.reconcile(later()).unwrap();
    assert_eq!(found.scan, Scan::Paths(1));
    assert_eq!(summary(&found.changes), ["~src/app.ts"]);
}

#[test]
fn passing_a_cap_degrades_instead_of_growing() {
    let limits = WatchLimits {
        max_pending_paths: 3,
        max_probe_paths: 2,
        max_events_per_poll: 5,
        ..WatchLimits::default()
    };
    let mut rig = Rig::cold("caps", &FILES, limits);
    rig.source.push(SourceEvent::Started);
    assert_eq!(rig.reconcile().reliability, Reliability::Trusted);

    // Three distinct paths fit and a repeat costs nothing.
    for rel in ["a.ts", "b.ts", "a.ts", "c.ts"] {
        rig.changed(rel);
    }
    rig.watcher.poll(&mut rig.source);
    assert_eq!(rig.watcher.reliability(), Reliability::Trusted);
    assert_eq!(rig.watcher.pending().len(), 3);

    // Paths below excluded directories have a limit of their own.
    let before = rig.reconcile();
    assert_eq!(before.scan, Scan::Paths(3));
    for rel in ["a.ts", "node_modules/x", "src/target/y"] {
        rig.changed(rel);
    }
    rig.watcher.poll(&mut rig.source);
    assert_eq!(rig.watcher.reliability(), Reliability::Trusted);
    assert_eq!(rig.watcher.probes().len(), 2);
    rig.changed("b/venv/z");
    rig.watcher.poll(&mut rig.source);
    assert_eq!(
        rig.watcher.reliability(),
        degraded(DegradedReason::TooManyPaths)
    );
    assert!(rig.watcher.pending().is_empty() && rig.watcher.probes().is_empty());
    assert_eq!(rig.reconcile().scan, Scan::Full);
    for rel in ["a.ts", "b.ts", "c.ts"] {
        rig.changed(rel);
    }
    rig.watcher.poll(&mut rig.source);

    // The fourth is one too many: the set is dropped, not grown.
    rig.write("src/app.ts", "export const app = 2;\n");
    rig.changed("d.ts");
    rig.watcher.poll(&mut rig.source);
    assert_eq!(
        rig.watcher.reliability(),
        degraded(DegradedReason::TooManyPaths)
    );
    assert!(rig.watcher.pending().is_empty());
    // While degraded nothing is collected: the rescan covers it.
    rig.changed("e.ts");
    rig.watcher.poll(&mut rig.source);
    assert!(rig.watcher.pending().is_empty());
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(summary(&found.changes), ["~src/app.ts"]);
    assert_eq!(found.reliability, Reliability::Trusted);

    // One poll takes its limit, finds one event more, and stops trusting what it has.
    for _ in 0..7 {
        rig.changed("a.ts");
    }
    rig.watcher.poll(&mut rig.source);
    assert_eq!(rig.source.len(), 1);
    assert_eq!(
        rig.watcher.reliability(),
        degraded(DegradedReason::TooManyEvents)
    );
    let drained = rig.reconcile();
    assert_eq!(drained.scan, Scan::Full);
    assert_eq!(drained.reliability, Reliability::Trusted);

    // The queue is bounded too: a burst past its capacity arrives as an overflow.
    let mut small = QueueSource::new(4);
    for n in 0..100 {
        small.push(SourceEvent::Changed(PathBuf::from(format!("f{n}.ts"))));
        assert!(small.len() <= 4);
    }
    assert_eq!(
        small.next_event().map(|first| first.event),
        Some(SourceEvent::Overflow)
    );
}

#[test]
fn a_clock_that_runs_backwards_forces_a_full_rescan() {
    let mut rig = Rig::trusted("clock", &FILES);
    rig.write("src/app.ts", "export const app = 2;\n");
    let earlier = later() - std::time::Duration::from_secs(1);
    let found = rig.watcher.reconcile(earlier).unwrap();
    assert_eq!(found.before, degraded(DegradedReason::ClockWentBackwards));
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(summary(&found.changes), ["~src/app.ts"]);
    assert_eq!(found.reliability, Reliability::Trusted);
    // The same time again is not backwards.
    assert_eq!(rig.watcher.reconcile(earlier).unwrap().scan, Scan::Paths(0));
}

/// A capture that fails is an error, never an answer, and the state says so until a
/// full capture succeeds.
#[test]
fn a_failed_rescan_is_an_error_and_unknown_until_one_succeeds() {
    let mut files = FILES.to_vec();
    files.push(("policy.toml", "version = 1\n"));
    let mut rig = Rig::trusted("rescanfail", &files);
    let before = rig.watcher.snapshot().unwrap().clone();

    // The policy file becomes a directory: no capture can succeed.
    fs::remove_file(rig.root().join("policy.toml")).unwrap();
    fs::create_dir(rig.root().join("policy.toml")).unwrap();
    rig.write("src/app.ts", "export const app = 2;\n");
    rig.changed("policy.toml");
    rig.watcher.poll(&mut rig.source);
    rig.changed("node_modules/x.ts");
    rig.watcher.poll(&mut rig.source);
    assert_eq!(rig.watcher.pending().len(), 1);
    assert_eq!(rig.watcher.probes().len(), 1);
    let error = rig.watcher.reconcile(later()).unwrap_err();
    assert_eq!(error, CaptureError::Policy(PolicyError::NotRegularFile));
    let failed = Reliability::Unknown(UnknownReason::RescanFailed);
    assert_eq!(rig.watcher.reliability(), failed);
    // Nothing is kept for a look at single paths that will not happen.
    assert!(rig.watcher.pending().is_empty());
    assert!(rig.watcher.probes().is_empty());
    assert_eq!(rig.watcher.snapshot(), Some(&before));
    assert_eq!(rig.watcher.rescan(later()).unwrap_err(), error);

    fs::remove_dir(rig.root().join("policy.toml")).unwrap();
    rig.write("policy.toml", "version = 2\n");
    let recovered = rig.reconcile();
    assert_eq!(recovered.before, failed);
    assert_eq!(recovered.scan, Scan::Full);
    assert_eq!(recovered.reliability, Reliability::Trusted);
    assert_eq!(summary(&recovered.changes), ["~policy.toml", "~src/app.ts"]);
    assert_eq!(
        recovered.changes.changes()[&key("policy.toml")].digest(),
        Some(ContentDigest::of_bytes(b"version = 2\n"))
    );
    assert_fresh(&rig.watcher);
}

#[test]
fn a_root_that_does_not_exist_is_an_error() {
    let missing = Path::new("/nonexistent/veryn-watch-root");
    let error = Watcher::new(missing, policy(), options(), WatchLimits::default()).unwrap_err();
    assert_eq!(error, CaptureError::Root(std::io::ErrorKind::NotFound));
}

/// The same tree and the same events, in another order and with repeats, give the
/// same answer byte for byte.
#[test]
fn the_answer_does_not_depend_on_event_order() {
    let edit = |rig: &Rig| {
        rig.write("src/app.ts", "export const app = 2;\n");
        rig.write("src/new.py", "new = 1\n");
        fs::remove_file(rig.root().join("README.md")).unwrap();
    };
    let mut one = Rig::trusted("order", &FILES);
    let mut two = Rig::trusted("order", &FILES);
    edit(&one);
    edit(&two);
    for rel in ["src/app.ts", "src/new.py", "README.md", "src/lib.py"] {
        one.changed(rel);
    }
    for rel in [
        "src/lib.py",
        "README.md",
        "README.md",
        "src/new.py",
        "src/app.ts",
        "src/new.py",
    ] {
        two.changed(rel);
    }
    let first = one.reconcile();
    let second = two.reconcile();
    assert_eq!(first, second);
    assert_eq!(first.scan, Scan::Paths(4));
    assert_eq!(format!("{first:?}"), format!("{second:?}"));
    assert_eq!(
        summary(&first.changes),
        ["-README.md", "~src/app.ts", "+src/new.py"]
    );
    // A full rescan of the same edit gives the same change set as the events did.
    let mut three = Rig::trusted("order", &FILES);
    edit(&three);
    assert_eq!(three.rescan().changes, first.changes);
    assert_eq!(one.watcher.snapshot(), three.watcher.snapshot());
}

/// A write whose event was lost without a trace is not found by an ordinary
/// reconcile, but not forever: after the allowed number of reconciles without a full
/// capture, the next one is a full capture.
#[test]
fn a_silent_loss_is_found_when_the_staleness_bound_is_reached() {
    let limits = WatchLimits {
        max_trusted_reconciles: 3,
        ..WatchLimits::default()
    };
    let mut rig = Rig::cold("stale", &FILES, limits);
    rig.source.push(SourceEvent::Started);
    assert_eq!(rig.reconcile().scan, Scan::Full);

    rig.write("src/app.ts", "export const app = 2;\n");
    for _ in 0..3 {
        let quiet = rig.reconcile();
        assert_eq!(quiet.scan, Scan::Paths(0));
        assert!(quiet.changes.is_empty());
        assert_eq!(quiet.reliability, Reliability::Trusted);
    }
    let bound = rig.reconcile();
    assert_eq!(bound.before, degraded(DegradedReason::StalenessBound));
    assert_eq!(bound.scan, Scan::Full);
    assert_eq!(summary(&bound.changes), ["~src/app.ts"]);
    assert_eq!(bound.reliability, Reliability::Trusted);
    assert_fresh(&rig.watcher);

    // The count starts again after every full capture, and reconciles that read
    // pending paths count like quiet ones.
    rig.write("README.md", "lost again\n");
    rig.write("src/lost.ts", "lost\n");
    for n in 0..3 {
        rig.write("src/lib.py", format!("lib = {n}\n"));
        rig.changed("src/lib.py");
        let partial = rig.reconcile();
        assert_eq!(partial.scan, Scan::Paths(1));
        assert_eq!(summary(&partial.changes), ["~src/lib.py"]);
    }
    let bound = rig.reconcile();
    assert_eq!(bound.scan, Scan::Full);
    assert_eq!(summary(&bound.changes), ["+src/lost.ts"]);
    // A rescan asked for by the caller resets the count as well.
    rig.reconcile();
    rig.rescan();
    for _ in 0..3 {
        assert_eq!(rig.reconcile().scan, Scan::Paths(0));
    }
    assert_eq!(rig.reconcile().scan, Scan::Full);

    // A bound of zero: no reconcile is ever answered without a full capture.
    let always = WatchLimits {
        max_trusted_reconciles: 0,
        ..WatchLimits::default()
    };
    let mut rig = Rig::cold("stale0", &FILES, always);
    rig.source.push(SourceEvent::Started);
    for _ in 0..3 {
        assert_eq!(rig.reconcile().scan, Scan::Full);
    }
}

/// A source that starts again while the watcher is `Trusted` has an unknown past.
#[test]
fn a_restart_while_trusted_degrades_and_the_next_reconcile_rescans() {
    let mut rig = Rig::trusted("restart", &FILES);
    rig.write("src/app.ts", "export const app = 2;\n");
    rig.changed("README.md");
    rig.watcher.poll(&mut rig.source);
    assert_eq!(rig.watcher.pending().len(), 1);
    rig.source.push(SourceEvent::Started);
    rig.watcher.poll(&mut rig.source);
    assert_eq!(
        rig.watcher.reliability(),
        degraded(DegradedReason::SourceStarted)
    );
    assert!(rig.watcher.pending().is_empty());
    let found = rig.reconcile();
    assert_eq!(found.before, degraded(DegradedReason::SourceStarted));
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(summary(&found.changes), ["~src/app.ts"]);
    assert_eq!(found.reliability, Reliability::Trusted);
}

/// A root that is gone, or is no longer a real directory, is an error, as it is for a
/// cold capture. It is never read as "every file was removed".
#[test]
fn a_root_that_is_gone_or_replaced_is_an_error_not_a_removal() {
    let mut rig = Rig::trusted("rootgone", &FILES);
    let root = rig.root().to_path_buf();
    let other = rig.beside("other");
    crate::support::write(&other, "src/app.ts", "another tree\n");
    let failed = Reliability::Unknown(UnknownReason::RescanFailed);
    let tracked = rig.watcher.snapshot().unwrap().clone();

    type Break = fn(&std::path::Path, &std::path::Path);
    let cases: [(Break, CaptureError); 3] = [
        (
            |root, _| fs::remove_dir_all(root).unwrap(),
            CaptureError::Root(std::io::ErrorKind::NotFound),
        ),
        (
            |root, _| {
                fs::remove_dir_all(root).unwrap();
                fs::write(root, "a file where the root was\n").unwrap();
            },
            CaptureError::RootNotDirectory,
        ),
        // A symlink to another directory: a capture would follow it into that tree.
        (
            |root, other| {
                fs::remove_dir_all(root).unwrap();
                std::os::unix::fs::symlink(other, root).unwrap();
            },
            CaptureError::OutsideRoot { path: key("") },
        ),
    ];
    for (break_root, expected) in cases {
        assert_eq!(rig.watcher.reliability(), Reliability::Trusted);
        break_root(&root, &other);
        // By a look at a pending path, and again by a full rescan.
        rig.changed("src/app.ts");
        rig.watcher.poll(&mut rig.source);
        assert_eq!(rig.watcher.reconcile(later()), Err(expected.clone()));
        assert_eq!(rig.watcher.reliability(), failed);
        assert_eq!(rig.watcher.rescan(later()), Err(expected));
        assert_eq!(rig.watcher.reliability(), failed);
        assert_eq!(rig.watcher.snapshot(), Some(&tracked));

        if fs::symlink_metadata(&root).is_ok() {
            fs::remove_file(&root).unwrap();
        }
        fs::create_dir(&root).unwrap();
        for (rel, contents) in FILES {
            rig.write(rel, contents);
        }
        // The directory at the root's path is a new one: the source that watched the
        // old one counts as failed until a source starts on this one.
        let recovered = rig.reconcile();
        assert_eq!(recovered.scan, Scan::Full);
        assert!(recovered.changes.is_empty());
        let unwatched = Reliability::Unknown(UnknownReason::SourceFailed);
        assert_eq!(recovered.reliability, unwatched);
        rig.source.push(SourceEvent::Started);
        assert_eq!(rig.reconcile().reliability, Reliability::Trusted);
    }
    // The other tree was never written through the symlink's place.
    assert_eq!(fs::read_dir(other.join("src")).unwrap().count(), 1);
}

/// Sequence numbers wrap: the event after `u64::MAX` carries zero and is no gap.
#[test]
fn sequence_numbers_wrap_without_a_gap() {
    let mut rig = Rig::cold("wrap", &FILES, WatchLimits::default());
    let event = |sequence, event| Sequenced { sequence, event };
    let changed = |rel: &str| SourceEvent::Changed(PathBuf::from(rel));
    // Events are handed over directly here; the rig's own source is not polled.
    let reconcile = |watcher: &mut Watcher| watcher.reconcile(later()).unwrap();
    rig.watcher
        .observe(event(u64::MAX - 1, SourceEvent::Started));
    assert_eq!(
        reconcile(&mut rig.watcher).reliability,
        Reliability::Trusted
    );
    rig.watcher.observe(event(u64::MAX, changed("a.ts")));
    rig.watcher.observe(event(0, changed("b.ts")));
    rig.watcher.observe(event(1, changed("c.ts")));
    assert_eq!(rig.watcher.reliability(), Reliability::Trusted);
    assert_eq!(rig.watcher.pending().len(), 3);
    // A repeated number is as wrong as a skipped one.
    rig.watcher.observe(event(1, changed("d.ts")));
    assert_eq!(
        rig.watcher.reliability(),
        degraded(DegradedReason::SequenceGap)
    );
    // A start may carry any number and begins a new run.
    reconcile(&mut rig.watcher);
    rig.watcher.observe(event(7, changed("a.ts")));
    assert_eq!(
        rig.watcher.reliability(),
        degraded(DegradedReason::SequenceGap)
    );
    rig.watcher.observe(event(1000, SourceEvent::Started));
    reconcile(&mut rig.watcher);
    rig.watcher.observe(event(1001, changed("a.ts")));
    assert_eq!(rig.watcher.reliability(), Reliability::Trusted);
}

#[test]
fn a_clock_that_runs_backwards_is_noticed_by_a_rescan_too() {
    let mut rig = Rig::trusted("clockrescan", &FILES);
    let earlier = later() - std::time::Duration::from_secs(1);
    let rescanned = rig.watcher.rescan(earlier).unwrap();
    assert_eq!(
        rescanned.before,
        degraded(DegradedReason::ClockWentBackwards)
    );
    assert_eq!(rescanned.scan, Scan::Full);
    assert_eq!(rescanned.reliability, Reliability::Trusted);
    // Forwards again is nothing special.
    assert_eq!(
        rig.watcher.rescan(later()).unwrap().before,
        Reliability::Trusted
    );
}

/// Events from a source that never said it started do not make it live.
#[test]
fn events_without_a_start_leave_the_watcher_without_a_source() {
    let mut rig = Rig::cold("nostart", &FILES, WatchLimits::default());
    let no_source = Reliability::Unknown(UnknownReason::NoSource);
    rig.changed("src/app.ts");
    rig.source.push(SourceEvent::Overflow);
    assert_eq!(rig.reconcile().reliability, no_source);
    for n in 0..3 {
        rig.write("src/app.ts", format!("export const app = {n};\n"));
        rig.changed("src/app.ts");
        rig.source.push(SourceEvent::Unrecognized);
        rig.watcher.poll(&mut rig.source);
        assert!(rig.watcher.pending().is_empty());
        let found = rig.reconcile();
        assert_eq!(found.before, no_source);
        assert_eq!(found.scan, Scan::Full);
        assert_eq!(summary(&found.changes), ["~src/app.ts"]);
        assert_eq!(found.reliability, no_source);
    }
}

/// A directory that cannot be listed fails the capture: its files are not "removed".
#[test]
fn an_unreadable_directory_is_an_error() {
    use std::os::unix::fs::PermissionsExt;
    let mut rig = Rig::trusted("unreadable", &FILES);
    let src = rig.root().join("src");
    fs::set_permissions(&src, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read_dir(&src).is_ok() {
        fs::set_permissions(&src, fs::Permissions::from_mode(0o755)).unwrap();
        eprintln!("SKIPPED an_unreadable_directory_is_an_error: running as root");
        return;
    }
    let expected = CaptureError::ReadDir {
        path: key("src"),
        kind: std::io::ErrorKind::PermissionDenied,
    };
    rig.changed("src/app.ts");
    rig.watcher.poll(&mut rig.source);
    assert_eq!(rig.watcher.reconcile(later()), Err(expected.clone()));
    let failed = Reliability::Unknown(UnknownReason::RescanFailed);
    assert_eq!(rig.watcher.reliability(), failed);
    assert_eq!(rig.watcher.rescan(later()), Err(expected));
    assert_eq!(rig.watcher.snapshot().unwrap().entries().len(), 3);

    fs::set_permissions(&src, fs::Permissions::from_mode(0o755)).unwrap();
    let recovered = rig.reconcile();
    assert_eq!(recovered.scan, Scan::Full);
    assert!(recovered.changes.is_empty());
    assert_eq!(recovered.reliability, Reliability::Trusted);
}
