//! The operating-system source, against real events.
//!
//! The staleness bound is switched off here, so the watcher reaches the cold capture
//! by events or not at all: a backend that is dead, lossy or not recursive fails
//! these tests. Events arrive when they arrive, so each wait is a loop with a
//! deadline. Where the platform delivers no file events at all (some sandboxes and
//! network filesystems), set `VERYN_NO_FS_EVENTS=1`: a wait that times out then
//! checks only that a rescan gives the cold capture. CI must not set it. A test whose
//! source cannot be made because the inotify watch limit is exhausted prints SKIPPED
//! and passes, except where `CI` is set: there it fails, because a passing test hides
//! its output and the skip would go unseen. Any other failure to make one fails the
//! test.

use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use veryn_core::snapshot::ProjectSnapshot;
use veryn_git::watch::{
    ChangeSource, DEFAULT_QUEUE_EVENTS, NotifyError, NotifySource, Reliability, Scan, SourceEvent,
    UnknownReason, WatchLimits, Watcher,
};

use crate::support::{Dir, fresh, later, options, policy, write};

/// How long a test waits for the operating system.
const DEADLINE: Duration = Duration::from_secs(10);

fn events_expected() -> bool {
    std::env::var_os("VERYN_NO_FS_EVENTS").is_none()
}

/// Calls `done` until it says yes or the deadline passes. Says whether it said yes.
fn settle(mut done: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    loop {
        if done() {
            return true;
        }
        if start.elapsed() > DEADLINE {
            return false;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// A source for `root`, or `None` (after saying so) when the inotify watch limit is
/// exhausted. Under `CI` an exhausted limit is a failure, not a skip.
fn source(root: &Path, capacity: usize) -> Option<NotifySource> {
    match NotifySource::watch(root, capacity) {
        Ok(source) => Some(source),
        Err(NotifyError::TooManyWatches) => {
            assert!(
                std::env::var_os("CI").is_none(),
                "the inotify watch limit is exhausted on CI: the notify tests did not run"
            );
            eprintln!("SKIPPED: the inotify watch limit is exhausted");
            None
        }
        Err(error) => panic!("cannot watch {}: {error}", root.display()),
    }
}

fn watcher(root: &Path) -> Watcher {
    let limits = WatchLimits {
        max_trusted_reconciles: usize::MAX,
        ..WatchLimits::default()
    };
    Watcher::new(root, policy(), options(), limits).unwrap()
}

/// A root with a few files, a source watching it, and a watcher that has polled the
/// source, reconciled, and seen the events for the files just written go by.
fn watched(label: &str, capacity: usize) -> Option<(Dir, Watcher, NotifySource)> {
    let dir = Dir::new(label);
    write(dir.path(), "src/app.ts", "export const app = 1;\n");
    write(dir.path(), "src/deep/lib.py", "lib = 1\n");
    write(dir.path(), "README.md", "read me\n");
    let mut source = source(dir.path(), capacity)?;
    assert!(!source.is_empty());
    let mut watcher = watcher(dir.path());
    watcher.poll(&mut source);
    assert_eq!(watcher.reconcile(later()).unwrap().scan, Scan::Full);
    // FSEvents also reports what was written shortly before the stream started.
    let mut quiet = 0;
    settle(|| {
        watcher.poll(&mut source);
        quiet = if watcher.pending().is_empty() {
            quiet + 1
        } else {
            0
        };
        watcher.reconcile(later()).unwrap();
        quiet >= 25
    });
    assert_eq!(watcher.reliability(), Reliability::Trusted);
    Some((dir, watcher, source))
}

fn tracked(watcher: &Watcher) -> ProjectSnapshot {
    watcher.snapshot().expect("reconciled").clone()
}

/// Polls and reconciles until the watcher tracks `after`. With `exact`, every state
/// on the way must be `before` or `after` (a change of one path has none in between).
fn follow(
    watcher: &mut Watcher,
    source: &mut NotifySource,
    before: &ProjectSnapshot,
    after: &ProjectSnapshot,
    exact: bool,
    step: &str,
) {
    let arrived = settle(|| {
        watcher.poll(source);
        watcher.reconcile(later()).unwrap();
        let now = tracked(watcher);
        if exact {
            assert!(
                &now == before || &now == after,
                "{step}: a state the root was never in"
            );
        }
        &now == after
    });
    if !arrived {
        assert!(!events_expected(), "{step}: no event within the deadline");
        watcher.rescan(later()).unwrap();
    }
    assert_eq!(&tracked(watcher), after, "{step}");
}

#[test]
fn a_root_that_cannot_be_watched_is_an_error() {
    let missing = Path::new("/nonexistent/veryn-notify-root");
    let error = NotifySource::watch(missing, 16).unwrap_err();
    assert_eq!(error, NotifyError::Root(std::io::ErrorKind::NotFound));
}

/// A new source has queued exactly one `Started`, numbers its events without a gap,
/// and says which directory it watches.
#[test]
fn started_is_queued_once_when_the_source_is_made() {
    let dir = Dir::new("notifyqueue");
    let Some(mut source) = source(dir.path(), DEFAULT_QUEUE_EVENTS) else {
        return;
    };
    assert_ne!(source.len(), 0);
    assert!(source.watched_root().is_some());
    assert!(format!("{source:?}").starts_with("NotifySource"));
    let mut seen = Vec::new();
    while let Some(event) = source.next_event() {
        seen.push(event);
    }
    let started = seen.iter().filter(|e| e.event == SourceEvent::Started);
    assert_eq!(started.count(), 1);
    for pair in seen.windows(2) {
        assert_eq!(pair[1].sequence, pair[0].sequence.wrapping_add(1));
    }
    let last = seen.last().map(|event| event.sequence.wrapping_add(1));
    assert!(source.next_sequence() >= last);
}

/// The differential property with real events and no staleness bound: after each
/// change the watcher reaches the cold capture, and on the way it never tracks a
/// state the root was not in.
#[test]
fn with_a_notify_source_the_watcher_follows_the_root_to_the_cold_capture() {
    let Some((dir, mut watcher, mut source)) = watched("notifyfollow", DEFAULT_QUEUE_EVENTS) else {
        return;
    };
    let root = dir.path().to_path_buf();
    type Step = (&'static str, bool, fn(&Path));
    let steps: [Step; 10] = [
        ("modify a file", true, |root| {
            write(root, "src/app.ts", "export const app = 2;\n");
        }),
        ("add a file", true, |root| {
            write(root, "src/new.ts", "new\n")
        }),
        ("remove a file", true, |root| {
            fs::remove_file(root.join("src/deep/lib.py")).unwrap();
        }),
        ("rename a file", false, |root| {
            fs::rename(root.join("src/new.ts"), root.join("src/moved.ts")).unwrap();
        }),
        ("add a directory with files", false, |root| {
            write(root, "pkg/deep/a.ts", "a\n");
            write(root, "pkg/deep/b.py", "b\n");
        }),
        ("write two hundred files", false, |root| {
            for n in 0..200 {
                write(root, &format!("pkg/many/f{n}.ts"), format!("f{n}\n"));
            }
        }),
        ("save by rename over a file", false, |root| {
            write(root, "src/app.ts.tmp", "export const app = 3;\n");
            fs::rename(root.join("src/app.ts.tmp"), root.join("src/app.ts")).unwrap();
        }),
        ("write below an excluded directory", false, |root| {
            write(root, "node_modules/pkg/index.ts", "pkg\n");
        }),
        ("write the policy file", false, |root| {
            write(root, "policy.toml", "version = 1\n");
        }),
        ("remove a directory", false, |root| {
            fs::remove_dir_all(root.join("pkg")).unwrap();
        }),
    ];
    for (name, exact, change) in steps {
        let before = fresh(&root);
        change(&root);
        let after = fresh(&root);
        assert_ne!(before, after, "{name}");
        follow(&mut watcher, &mut source, &before, &after, exact, name);
    }
}

/// A queue far smaller than a burst of events: it never holds more than its capacity,
/// and whatever was collapsed, the watcher still reaches the cold capture.
#[test]
fn a_burst_larger_than_the_queue_still_ends_at_the_cold_capture() {
    let Some((dir, mut watcher, mut source)) = watched("notifyburst", 4) else {
        return;
    };
    let before = fresh(dir.path());
    for n in 0..200 {
        write(dir.path(), &format!("burst/f{n}.ts"), "x\n");
        assert!(source.len() <= 4);
    }
    let after = fresh(dir.path());
    follow(&mut watcher, &mut source, &before, &after, false, "burst");
}

/// Dropping the source stops the backend; a new source on the same root starts again.
#[test]
fn a_dropped_source_can_be_replaced_by_a_new_one() {
    let Some((dir, mut watcher, source)) = watched("notifydrop", 1024) else {
        return;
    };
    drop(source);
    write(dir.path(), "src/app.ts", "export const app = 2;\n");
    for _ in 0..3 {
        let Some(mut again) = self::source(dir.path(), 1024) else {
            return;
        };
        watcher.poll(&mut again);
        assert_ne!(watcher.reliability(), Reliability::Trusted);
        let found = watcher.reconcile(later()).unwrap();
        assert_eq!(found.scan, Scan::Full);
        assert_eq!(found.reliability, Reliability::Trusted);
        assert_eq!(tracked(&watcher), fresh(dir.path()));
    }
}

/// Smoke test: an event for a file in a nested directory reaches the watcher and is
/// answered from that one path. Fails when no event arrives, unless
/// `VERYN_NO_FS_EVENTS` is set.
#[test]
fn smoke_an_os_event_reaches_the_watcher() {
    let Some((dir, mut watcher, mut source)) = watched("notifysmoke", 1024) else {
        return;
    };
    write(dir.path(), "src/deep/lib.py", "lib = 2\n");
    let arrived = settle(|| {
        watcher.poll(&mut source);
        watcher
            .pending()
            .iter()
            .any(|p| p.as_str() == "src/deep/lib.py")
    });
    if !arrived {
        assert!(
            !events_expected(),
            "no event for src/deep/lib.py within the deadline"
        );
        eprintln!("SKIPPED smoke_an_os_event_reaches_the_watcher: VERYN_NO_FS_EVENTS is set");
        return;
    }
    let found = watcher.reconcile(later()).unwrap();
    assert!(
        matches!(found.scan, Scan::Paths(n) if n >= 1),
        "{:?}",
        found.scan
    );
    assert_eq!(found.reliability, Reliability::Trusted);
    assert_eq!(tracked(&watcher), fresh(dir.path()));
}

/// A link in the tree does not extend the watch: a write in a directory that the
/// root only links to raises no event for the root.
#[test]
fn a_symlink_in_the_tree_is_not_followed_by_the_watch() {
    let Some((dir, mut watcher, mut source)) = watched("notifylink", 1024) else {
        return;
    };
    let sibling = Dir::new("notifysibling");
    write(sibling.path(), "s.ts", "s = 1\n");
    let before = fresh(dir.path());
    symlink(sibling.path(), dir.path().join("out")).unwrap();
    // The symlink itself is an event; follow it until it is tracked.
    let after = fresh(dir.path());
    follow(&mut watcher, &mut source, &before, &after, true, "link");
    watcher.poll(&mut source);
    watcher.reconcile(later()).unwrap();
    write(sibling.path(), "s.ts", "s = 2\n");
    write(sibling.path(), "new.ts", "new\n");
    for _ in 0..25 {
        watcher.poll(&mut source);
        assert!(watcher.pending().is_empty(), "{:?}", watcher.pending());
        assert_eq!(watcher.reliability(), Reliability::Trusted);
        thread::sleep(Duration::from_millis(20));
    }
}

/// The watched root itself is removed, or renamed away, and a directory is made in its
/// place. An inotify watch dies with its directory, and the new directory may carry
/// the old inode number, so on Linux the source reports its own failure: polls alone,
/// with no reconcile to compare directories, leave the watcher without a source.
/// Elsewhere the reconcile finds another directory at the root. Either way only a
/// new source for the new directory is trusted again.
#[test]
fn a_removed_or_renamed_root_fails_the_source_for_good() {
    type Break = fn(&Path, &Path);
    let cases: [(&str, Break); 2] = [
        ("remove", |root, _| fs::remove_dir_all(root).unwrap()),
        ("rename", |root, aside| fs::rename(root, aside).unwrap()),
    ];
    for (name, break_root) in cases {
        let Some((dir, mut watcher, mut source)) = watched("notifyroot", 1024) else {
            return;
        };
        let aside = Dir::new("notifyaside");
        let root = dir.path().to_path_buf();
        break_root(&root, &aside.path().join("old"));
        write(&root, "src/app.ts", "export const app = 1;\n");
        let unwatched = Reliability::Unknown(UnknownReason::SourceFailed);
        if cfg!(target_os = "linux") {
            let failed = settle(|| {
                watcher.poll(&mut source);
                watcher.reliability() == unwatched
            });
            if !failed {
                assert!(!events_expected(), "{name}: the source did not fail");
                eprintln!("SKIPPED a_removed_or_renamed_root_...: VERYN_NO_FS_EVENTS is set");
                return;
            }
        }
        watcher.poll(&mut source);
        let found = watcher.reconcile(later()).unwrap();
        assert_eq!(found.scan, Scan::Full, "{name}");
        assert_eq!(found.reliability, unwatched, "{name}");
        // Whatever the old source still reports, it is not believed.
        write(&root, "src/new.ts", "new\n");
        thread::sleep(Duration::from_millis(100));
        watcher.poll(&mut source);
        assert_eq!(watcher.reconcile(later()).unwrap().reliability, unwatched);

        let Some(mut again) = self::source(&root, 1024) else {
            return;
        };
        watcher.poll(&mut again);
        let found = watcher.reconcile(later()).unwrap();
        assert_eq!(found.reliability, Reliability::Trusted, "{name}");
        assert_eq!(tracked(&watcher), fresh(&root), "{name}");
    }
}

/// A source says which directory it watches. One made for a subdirectory is not a
/// source for the root.
#[test]
fn a_source_for_another_directory_does_not_make_the_watcher_trusted() {
    let dir = Dir::new("notifysub");
    write(dir.path(), "src/app.ts", "app\n");
    let Some(mut source) = source(&dir.path().join("src"), 64) else {
        return;
    };
    let mut watcher = watcher(dir.path());
    watcher.poll(&mut source);
    let found = watcher.reconcile(later()).unwrap();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(
        found.reliability,
        Reliability::Unknown(UnknownReason::SourceFailed)
    );
}

/// A documented limit, pinned: a write through a descriptor that stays open may raise
/// no event until it is closed. A rescan sees it at once; after the close the
/// watcher sees it by events.
#[test]
fn a_write_through_an_open_descriptor_is_seen_by_a_rescan_and_after_the_close() {
    let Some((dir, mut watcher, mut source)) = watched("notifyopen", 1024) else {
        return;
    };
    let before = fresh(dir.path());
    let mut file = fs::File::options()
        .write(true)
        .open(dir.path().join("src/app.ts"))
        .unwrap();
    file.write_all(b"export const app = 9;\n").unwrap();
    file.flush().unwrap();
    let written = fresh(dir.path());
    assert_ne!(before, written);
    watcher.poll(&mut source);
    watcher.rescan(later()).unwrap();
    assert_eq!(tracked(&watcher), written);

    file.write_all(b"export const more = 1;\n").unwrap();
    drop(file);
    let closed = fresh(dir.path());
    follow(&mut watcher, &mut source, &written, &closed, true, "close");
}

/// macOS shows the data volume a second time under `/System/Volumes/Data`, and
/// FSEvents reports paths without that prefix. A root given under it is watched all
/// the same, and its events are placed under the root the watcher knows.
#[cfg(target_os = "macos")]
#[test]
fn a_root_under_the_second_view_of_the_data_volume_gets_its_events() {
    let dir = Dir::new("notifyfirm");
    let alias = Path::new("/System/Volumes/Data").join(dir.path().strip_prefix("/").unwrap());
    if fs::canonicalize(&alias).ok().as_deref() != Some(alias.as_path()) {
        eprintln!(
            "SKIPPED a_root_under_the_second_view_...: {} is not there",
            alias.display()
        );
        return;
    }
    write(&alias, "src/app.ts", "export const app = 1;\n");
    let Some(mut source) = source(&alias, 1024) else {
        return;
    };
    let mut watcher = watcher(&alias);
    assert_eq!(watcher.root(), alias);
    watcher.poll(&mut source);
    watcher.reconcile(later()).unwrap();
    let before = fresh(&alias);
    write(&alias, "src/app.ts", "export const app = 2;\n");
    write(&alias, "src/new.ts", "new\n");
    let after = fresh(&alias);
    follow(
        &mut watcher,
        &mut source,
        &before,
        &after,
        false,
        "firmlink",
    );
    assert_eq!(watcher.reliability(), Reliability::Trusted);
    // And an event names a path the watcher can place under its own root.
    write(&alias, "src/app.ts", "export const app = 3;\n");
    let placed = settle(|| {
        watcher.poll(&mut source);
        watcher.pending().iter().any(|p| p.as_str() == "src/app.ts")
    });
    assert!(placed || !events_expected());
}

/// A directory that exists only in the second view of the data volume has no path
/// FSEvents reports events under.
#[cfg(target_os = "macos")]
#[test]
fn a_root_only_in_the_second_view_of_the_data_volume_is_an_error() {
    let only = Path::new("/System/Volumes/Data/mnt");
    if !only.is_dir() {
        eprintln!("SKIPPED a_root_only_in_the_second_view_...: no /System/Volumes/Data/mnt");
        return;
    }
    let error = NotifySource::watch(only, 16).unwrap_err();
    assert_eq!(error, NotifyError::UnwatchableRoot);
}

/// inotify adds the watch for a new directory after it has reported the directory.
/// A file made in the new directory right then must still be found: by its own
/// event, or by the capture the directory's event leads to, which the source holds
/// back until the watch exists.
#[cfg(target_os = "linux")]
#[test]
fn a_file_made_in_a_new_directory_right_away_is_not_missed() {
    let Some((dir, mut watcher, mut source)) = watched("notifyrace", DEFAULT_QUEUE_EVENTS) else {
        return;
    };
    let root = dir.path().to_path_buf();
    let before = fresh(&root);
    let writer = {
        let root = root.clone();
        thread::spawn(move || {
            for d in 0..20 {
                for f in 0..10 {
                    write(&root, &format!("race/d{d}/f{f}.ts"), "x\n");
                    thread::sleep(Duration::from_millis(1));
                }
            }
        })
    };
    // Reconcile all the while, so captures run between a directory and its files.
    while !writer.is_finished() {
        watcher.poll(&mut source);
        watcher.reconcile(later()).unwrap();
    }
    writer.join().unwrap();
    let after = fresh(&root);
    follow(&mut watcher, &mut source, &before, &after, false, "race");
}
