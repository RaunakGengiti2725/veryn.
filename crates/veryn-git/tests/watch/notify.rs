//! The operating-system source. Events arrive late, coalesced, repeated or not at
//! all, so nothing here asserts that a particular event came in time. What is
//! asserted always: the watcher never tracks a state the root was not in, and a full
//! rescan ends at the cold capture.

use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use veryn_core::snapshot::ProjectSnapshot;
use veryn_git::watch::{
    ChangeSource, NotifyError, NotifySource, Reliability, Scan, SourceEvent, WatchLimits, Watcher,
};

use crate::support::{Dir, fresh, later, options, policy, write};

/// How long a test waits for the operating system before it falls back to a rescan.
const DEADLINE: Duration = Duration::from_secs(5);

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

/// A root with a few files, a source watching it, and a watcher that has polled the
/// source and reconciled once.
fn watched(label: &str, capacity: usize) -> (Dir, Watcher, NotifySource) {
    let dir = Dir::new(label);
    write(dir.path(), "src/app.ts", "export const app = 1;\n");
    write(dir.path(), "src/lib.py", "lib = 1\n");
    write(dir.path(), "README.md", "read me\n");
    let mut source = NotifySource::watch(dir.path(), capacity).unwrap();
    let mut watcher =
        Watcher::new(dir.path(), policy(), options(), WatchLimits::default()).unwrap();
    watcher.poll(&mut source);
    let first = watcher.reconcile(later()).unwrap();
    assert_eq!(first.scan, Scan::Full);
    (dir, watcher, source)
}

fn tracked(watcher: &Watcher) -> ProjectSnapshot {
    watcher.snapshot().expect("reconciled").clone()
}

/// Polls and reconciles until the watcher tracks `after`. Every state it tracks on the
/// way must be `before` or `after` when `exact` is set (a change of one path has no
/// state in between). When the deadline passes, a rescan must give `after`.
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
        eprintln!("NOTE {step}: no event within the deadline; checking the rescan only");
        watcher.rescan(later()).unwrap();
    }
    assert_eq!(&tracked(watcher), after, "{step}");
}

/// The watch is established before `Started` is queued, so the first reconcile after
/// a poll is trusted. This needs no event from the operating system.
#[test]
fn a_new_source_has_started_and_makes_the_watcher_trusted() {
    let (dir, watcher, source) = watched("notifystart", 1024);
    assert_eq!(watcher.reliability(), Reliability::Trusted);
    assert_eq!(&tracked(&watcher), &fresh(dir.path()));
    // It numbers its own events, so a lost final event can be noticed.
    assert!(source.next_sequence().is_some_and(|next| next >= 1));
    assert!(format!("{source:?}").starts_with("NotifySource"));
}

#[test]
fn a_root_that_cannot_be_watched_is_an_error() {
    let missing = Path::new("/nonexistent/veryn-notify-root");
    let error = NotifySource::watch(missing, 16).unwrap_err();
    assert_eq!(error, NotifyError::Root(std::io::ErrorKind::NotFound));
}

/// The first event queued by a source that was just made is `Started`, unless the
/// operating system reported something even earlier; either way `Started` is there.
#[test]
fn started_is_queued_when_the_source_is_made() {
    let dir = Dir::new("notifyqueue");
    let mut source = NotifySource::watch(dir.path(), 1024).unwrap();
    assert!(!source.is_empty());
    let mut seen = Vec::new();
    while let Some(event) = source.next_event() {
        seen.push(event);
    }
    assert!(seen.iter().any(|event| event.event == SourceEvent::Started));
    // Numbers follow queue order with no gap.
    for pair in seen.windows(2) {
        assert_eq!(pair[1].sequence, pair[0].sequence.wrapping_add(1));
    }
    let last = seen.last().map(|event| event.sequence.wrapping_add(1));
    assert!(source.next_sequence() >= last);
}

/// The differential property with real events: after each change the watcher ends at
/// the cold capture, by events if they come and by a rescan if they do not, and on
/// the way it never tracks a state the root was not in.
#[test]
fn with_a_notify_source_the_watcher_follows_the_root_to_the_cold_capture() {
    let (dir, mut watcher, mut source) = watched("notifyfollow", 4096);
    let root = dir.path().to_path_buf();
    type Step = (&'static str, bool, fn(&Path));
    let steps: [Step; 9] = [
        ("modify a file", true, |root| {
            write(root, "src/app.ts", "export const app = 2;\n");
        }),
        ("add a file", true, |root| {
            write(root, "src/new.ts", "new\n")
        }),
        ("remove a file", true, |root| {
            fs::remove_file(root.join("src/lib.py")).unwrap();
        }),
        ("rename a file", false, |root| {
            fs::rename(root.join("src/new.ts"), root.join("src/moved.ts")).unwrap();
        }),
        ("add a directory with files", false, |root| {
            write(root, "pkg/deep/a.ts", "a\n");
            write(root, "pkg/deep/b.py", "b\n");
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
    // At rest: whatever stragglers arrive, the answer stays the cold capture.
    let rest = fresh(&root);
    for _ in 0..5 {
        watcher.poll(&mut source);
        watcher.reconcile(later()).unwrap();
        assert_eq!(tracked(&watcher), rest);
        thread::sleep(Duration::from_millis(20));
    }
}

/// A queue far smaller than a burst of events: it never holds more than its capacity,
/// and whatever was collapsed, the watcher still ends at the cold capture.
#[test]
fn a_burst_larger_than_the_queue_still_ends_at_the_cold_capture() {
    let (dir, mut watcher, mut source) = watched("notifyburst", 4);
    let before = fresh(dir.path());
    for n in 0..200 {
        write(dir.path(), &format!("burst/f{n}.ts"), "x\n");
        assert!(source.len() <= 4);
    }
    let after = fresh(dir.path());
    let arrived = settle(|| {
        assert!(source.len() <= 4);
        watcher.poll(&mut source);
        watcher.reconcile(later()).unwrap();
        tracked(&watcher) == after
    });
    if !arrived {
        eprintln!("NOTE burst: no event within the deadline; checking the rescan only");
        watcher.rescan(later()).unwrap();
    }
    assert_eq!(tracked(&watcher), after);
    assert_ne!(before, after);
}

/// Dropping the source stops the backend; a new source on the same root starts
/// again, and a watcher that sees its `Started` is trusted after a rescan.
#[test]
fn a_dropped_source_can_be_replaced_by_a_new_one() {
    let (dir, mut watcher, source) = watched("notifydrop", 1024);
    drop(source);
    write(dir.path(), "src/app.ts", "export const app = 2;\n");
    let mut again = NotifySource::watch(dir.path(), 1024).unwrap();
    watcher.poll(&mut again);
    assert_ne!(watcher.reliability(), Reliability::Trusted);
    let found = watcher.reconcile(later()).unwrap();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(found.reliability, Reliability::Trusted);
    assert_eq!(tracked(&watcher), fresh(dir.path()));
    // Made and dropped repeatedly, nothing hangs and nothing is left running that
    // could keep the next one from starting.
    for _ in 0..20 {
        drop(NotifySource::watch(dir.path(), 8).unwrap());
    }
}

/// Smoke test: an event from the operating system actually reaches the watcher.
/// This is the one test that depends on the platform delivering events at all
/// (a sandbox, a network filesystem or an exhausted watch limit can prevent it), so
/// when nothing arrives within the deadline it says so and passes.
#[test]
fn smoke_an_os_event_reaches_the_watcher() {
    let (dir, mut watcher, mut source) = watched("notifysmoke", 1024);
    write(dir.path(), "src/app.ts", "export const app = 2;\n");
    let arrived = settle(|| {
        watcher.poll(&mut source);
        !watcher.pending().is_empty()
            || !watcher.probes().is_empty()
            || watcher.reliability() != Reliability::Trusted
    });
    if !arrived {
        eprintln!("SKIPPED smoke_an_os_event_reaches_the_watcher: no event within the deadline");
        return;
    }
    watcher.reconcile(later()).unwrap();
    assert_eq!(tracked(&watcher), fresh(dir.path()));
}
