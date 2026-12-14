//! Paths that are not what their text says: other spellings, symlinked and excluded
//! parents, hard links, a policy file under another name. In each case the look at
//! single paths cannot prove its answer and must hand over to a full capture.
//!
//! Each test here failed before its fix with a `Trusted` answer that a cold capture
//! contradicts.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::time::{Duration, SystemTime};

use veryn_git::watch::{
    DegradedReason, Reconciled, Reliability, Scan, SourceEvent, UnknownReason, WatchLimits, Watcher,
};
use veryn_store::capture::{self, CaptureError};

use crate::support::{Rig, assert_fresh, later, mtime, options, policy, set_mtime, summary};

/// Reconciles and requires a full capture that ends at the cold capture.
#[track_caller]
fn full(rig: &mut Rig) -> Reconciled {
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(found.reliability, Reliability::Trusted);
    assert_fresh(&rig.watcher);
    found
}

/// Whether `other` reaches the file `name` in `root`: the filesystem folds case, or
/// Unicode normal form.
fn folds(root: &Path, name: &str, other: &str) -> bool {
    fs::write(root.join(name), "probe\n").unwrap();
    let folded = fs::symlink_metadata(root.join(other)).is_ok();
    fs::remove_file(root.join(name)).unwrap();
    folded
}

/// Reconciles and requires the error a cold capture gives.
#[track_caller]
fn fails_like_a_cold_capture(rig: &mut Rig) -> CaptureError {
    rig.watcher.poll(&mut rig.source);
    let error = rig.watcher.reconcile(later()).unwrap_err();
    let cold = capture::project(rig.root(), &policy(), &options()).unwrap_err();
    assert_eq!(error, cold);
    assert_eq!(
        rig.watcher.reliability(),
        Reliability::Unknown(UnknownReason::RescanFailed)
    );
    error
}

/// F1. The policy file is spelled differently on disk and is replaced by a symlink.
/// Capture refuses a symlinked policy; the look must not list it as an entry.
#[test]
fn a_policy_file_under_another_case_replaced_by_a_symlink_is_an_error() {
    let mut rig = Rig::cold("f1case", &[("t.txt", "text\n")], WatchLimits::default());
    if !folds(rig.root(), "POLICY.toml", "policy.toml") {
        eprintln!("SKIPPED a_policy_file_under_another_case_...: case-sensitive filesystem");
        return;
    }
    rig.write("POLICY.toml", "version = 1\n");
    rig.source.push(SourceEvent::Started);
    assert!(rig.reconcile().reliability == Reliability::Trusted);
    assert!(rig.watcher.snapshot().unwrap().policy().is_some());

    fs::remove_file(rig.root().join("POLICY.toml")).unwrap();
    symlink("t.txt", rig.root().join("POLICY.toml")).unwrap();
    rig.changed("POLICY.toml");
    let error = fails_like_a_cold_capture(&mut rig);
    assert!(matches!(error, CaptureError::Policy(_)), "{error:?}");
}

/// F1 again, with a name that differs in Unicode normal form instead of case.
#[test]
fn a_policy_file_under_another_normal_form_replaced_by_a_symlink_is_an_error() {
    let (nfc, nfd) = ("polic\u{e9}.toml", "police\u{301}.toml");
    let dir = crate::support::Dir::new("f1form");
    if !folds(dir.path(), nfd, nfc) {
        eprintln!("SKIPPED a_policy_file_under_another_normal_form_...: names are exact here");
        return;
    }
    let requested = veryn_core::id::RepoPath::new(nfc).unwrap();
    crate::support::write(dir.path(), nfd, "version = 1\n");
    crate::support::write(dir.path(), "t.txt", "text\n");
    let mut watcher = Watcher::new(
        dir.path(),
        requested.clone(),
        options(),
        WatchLimits::default(),
    )
    .unwrap();
    watcher.observe(veryn_git::watch::Sequenced {
        sequence: 0,
        event: SourceEvent::Started,
    });
    assert_eq!(
        watcher.reconcile(later()).unwrap().reliability,
        Reliability::Trusted
    );
    assert!(watcher.snapshot().unwrap().policy().is_some());

    // An edit reported under the name on disk is the policy's, not an entry's.
    crate::support::write(dir.path(), nfd, "version = 2\n");
    watcher.observe(veryn_git::watch::Sequenced {
        sequence: 1,
        event: SourceEvent::Changed(dir.path().join(nfd)),
    });
    let found = watcher.reconcile(later()).unwrap();
    assert_eq!(found.scan, Scan::Full);
    let cold = capture::project(dir.path(), &requested, &options()).unwrap();
    assert_eq!(watcher.snapshot(), Some(&cold));

    fs::remove_file(dir.path().join(nfd)).unwrap();
    symlink("t.txt", dir.path().join(nfd)).unwrap();
    watcher.observe(veryn_git::watch::Sequenced {
        sequence: 2,
        event: SourceEvent::Changed(dir.path().join(nfd)),
    });
    let error = watcher.reconcile(later()).unwrap_err();
    assert_eq!(
        Err(error),
        capture::project(dir.path(), &requested, &options()).map(|_| ())
    );
}

/// F2. A deletion reported under another spelling of the name. The name in the event
/// is absent and was never tracked, which proves nothing about the entry that was.
#[test]
fn a_deletion_reported_under_another_case_removes_the_entry() {
    let mut rig = Rig::trusted("f2case", &[("a.py", "a = 1\n"), ("b.py", "b = 1\n")]);
    fs::remove_file(rig.root().join("a.py")).unwrap();
    rig.changed("A.py");
    assert_eq!(summary(&full(&mut rig).changes), ["-a.py"]);
}

#[test]
fn a_deletion_reported_under_another_normal_form_removes_the_entry() {
    let nfc = "\u{e9}.py";
    let mut rig = Rig::trusted("f2form", &[(nfc, "e = 1\n"), ("b.py", "b = 1\n")]);
    fs::remove_file(rig.root().join(nfc)).unwrap();
    rig.changed("e\u{301}.py");
    assert_eq!(summary(&full(&mut rig).changes), [format!("-{nfc}")]);
}

#[test]
fn a_removed_directory_reported_under_another_case_removes_its_entries() {
    let files = [
        ("SRC/a.py", "a = 1\n"),
        ("SRC/b.py", "b = 1\n"),
        ("c.py", "c\n"),
    ];
    let mut rig = Rig::trusted("f2dir", &files);
    fs::remove_dir_all(rig.root().join("SRC")).unwrap();
    rig.changed("src");
    assert_eq!(summary(&full(&mut rig).changes), ["-SRC/a.py", "-SRC/b.py"]);

    // The same for a file below the directory, in either spelling.
    let mut rig = Rig::trusted("f2below", &files);
    fs::remove_dir_all(rig.root().join("SRC")).unwrap();
    rig.changed("src/a.py");
    assert_eq!(summary(&full(&mut rig).changes), ["-SRC/a.py", "-SRC/b.py"]);
}

/// A deletion under the entry's own spelling still needs no full capture, alone or
/// together with its neighbours.
#[test]
fn deletions_under_their_own_names_stay_a_look_at_single_paths() {
    let files = [
        ("a.py", "a\n"),
        ("b.py", "b\n"),
        ("src/c.py", "c\n"),
        ("src/d.py", "d\n"),
    ];
    let mut rig = Rig::trusted("f2own", &files);
    fs::remove_file(rig.root().join("a.py")).unwrap();
    fs::remove_file(rig.root().join("b.py")).unwrap();
    fs::remove_dir_all(rig.root().join("src")).unwrap();
    for rel in ["a.py", "b.py", "src/c.py", "src/d.py", "src", "never.py"] {
        rig.changed(rel);
    }
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Paths(6));
    assert_eq!(
        summary(&found.changes),
        ["-a.py", "-b.py", "-src/c.py", "-src/d.py"]
    );
    assert_fresh(&rig.watcher);
}

/// F3a. `Target` is an ordinary directory: only the exact name `target` is excluded.
/// An event that spells it `target` must not be dropped as "below an excluded name".
#[test]
fn an_event_below_another_case_of_an_excluded_name_is_not_dropped() {
    let mut rig = Rig::trusted("f3case", &[("Target/x.py", "x = 1\n")]);
    if fs::symlink_metadata(rig.root().join("target")).is_err() {
        eprintln!("SKIPPED an_event_below_another_case_of_an_excluded_name_...: case-sensitive");
        return;
    }
    rig.write("Target/x.py", "x = 2\n");
    rig.changed("target/x.py");
    assert_eq!(summary(&full(&mut rig).changes), ["~Target/x.py"]);
}

/// F3b. `target` is a symlink to a directory. A write through it changes a file that
/// is listed under its real name.
#[test]
fn an_event_below_a_symlink_with_an_excluded_name_is_not_dropped() {
    let mut rig = Rig::trusted("f3link", &[("src/x.py", "x = 1\n")]);
    symlink("src", rig.root().join("target")).unwrap();
    rig.changed("target");
    assert_eq!(summary(&rig.reconcile().changes), ["+target"]);
    rig.write("target/x.py", "x = 2\n");
    rig.changed("target/x.py");
    assert_eq!(summary(&full(&mut rig).changes), ["~src/x.py"]);
}

/// F3c. An excluded directory appears, and the only event is for a file inside it.
/// Capture lists the directory; so must the watcher. Likewise when it goes away.
#[test]
fn a_new_excluded_directory_known_only_by_an_event_below_it_is_listed() {
    let mut rig = Rig::trusted("f3new", &[("src/x.py", "x = 1\n")]);
    rig.write("target/debug/x.py", "built\n");
    rig.changed("target/debug/x.py");
    assert_eq!(summary(&full(&mut rig).changes), ["+target"]);
    rig.write("src/node_modules/pkg/i.ts", "pkg\n");
    rig.changed("src/node_modules/pkg/i.ts");
    assert_eq!(summary(&full(&mut rig).changes), ["+src/node_modules"]);

    // Once it is tracked, events below it cost one `stat` each and no capture.
    for n in 0..500 {
        rig.changed(&format!("target/debug/deps/{n}.o"));
    }
    rig.changed("src/node_modules/pkg/i.ts");
    let quiet = rig.reconcile();
    assert_eq!(quiet.scan, Scan::Paths(501));
    assert!(quiet.changes.is_empty());
    assert_eq!(quiet.reliability, Reliability::Trusted);

    fs::remove_dir_all(rig.root().join("target")).unwrap();
    rig.changed("target/debug/x.py");
    let gone = rig.reconcile();
    assert_eq!(summary(&gone.changes), ["-target"]);
    assert_fresh(&rig.watcher);
    // An event below an excluded name where nothing is and nothing was: no capture.
    rig.changed("target/debug/x.py");
    rig.changed("venv/lib/x.py");
    let nothing = rig.reconcile();
    assert_eq!(nothing.scan, Scan::Paths(2));
    assert!(nothing.changes.is_empty());
}

/// F4. Two names for one file. A write through one name changes the other, for which
/// no event arrives.
#[test]
fn a_hard_linked_file_is_never_answered_by_a_look_at_one_name() {
    let mut rig = Rig::trusted("f4file", &[("a.py", "a = 1\n")]);
    fs::hard_link(rig.root().join("a.py"), rig.root().join("b.py")).unwrap();
    rig.changed("b.py");
    assert_eq!(summary(&full(&mut rig).changes), ["+b.py"]);

    // Written in place through one name: both entries change.
    let file = fs::File::options()
        .write(true)
        .open(rig.root().join("a.py"))
        .unwrap();
    std::io::Write::write_all(&mut &file, b"a = 2\n").unwrap();
    drop(file);
    rig.changed("a.py");
    assert_eq!(summary(&full(&mut rig).changes), ["~a.py", "~b.py"]);

    // Written through a name that is gone by the time anyone looks.
    fs::write(rig.root().join("b.py"), "a = 3\n").unwrap();
    fs::remove_file(rig.root().join("b.py")).unwrap();
    rig.changed("b.py");
    let found = rig.reconcile();
    assert_eq!(summary(&found.changes), ["~a.py", "-b.py"]);
    assert_fresh(&rig.watcher);

    // With one name left the file is an ordinary one again.
    rig.write("a.py", "a = 4\n");
    rig.changed("a.py");
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Paths(1));
    assert_eq!(summary(&found.changes), ["~a.py"]);
}

/// F4 for the policy file: a second name for it is an ordinary entry, and a write
/// through that name changes the policy.
#[test]
fn a_write_through_a_hard_link_of_the_policy_file_changes_the_policy() {
    let mut rig = Rig::trusted("f4policy", &[("policy.toml", "version = 1\n")]);
    fs::hard_link(rig.root().join("policy.toml"), rig.root().join("alias.txt")).unwrap();
    rig.changed("alias.txt");
    assert_eq!(summary(&full(&mut rig).changes), ["+alias.txt"]);

    let file = fs::File::options()
        .write(true)
        .open(rig.root().join("alias.txt"))
        .unwrap();
    std::io::Write::write_all(&mut &file, b"version = 2\n").unwrap();
    drop(file);
    rig.changed("alias.txt");
    assert_eq!(summary(&full(&mut rig).changes), ["~policy.toml"]);
}

/// F5. The last event before a poll is lost. No later event shows the gap, so the
/// source has to say how far it has counted.
#[test]
fn a_lost_final_event_is_noticed_by_the_poll() {
    let mut rig = Rig::trusted("f5", &[("a.py", "a = 1\n")]);
    rig.write("a.py", "a = 2\n");
    rig.source.lose();
    rig.watcher.poll(&mut rig.source);
    assert_eq!(
        rig.watcher.reliability(),
        Reliability::Degraded(DegradedReason::SequenceGap)
    );
    assert_eq!(summary(&full(&mut rig).changes), ["~a.py"]);

    // A poll that finds the source where the watcher expects it changes nothing.
    rig.watcher.poll(&mut rig.source);
    rig.changed("a.py");
    rig.watcher.poll(&mut rig.source);
    rig.watcher.poll(&mut rig.source);
    assert_eq!(rig.watcher.reliability(), Reliability::Trusted);
}

/// A source that held exactly as many events as one poll takes, and is empty after
/// it, was read to the end.
#[test]
fn a_poll_that_empties_the_source_at_its_limit_does_not_degrade() {
    let limits = WatchLimits {
        max_events_per_poll: 4,
        ..WatchLimits::default()
    };
    let mut rig = Rig::cold("exact", &[("a.py", "a = 1\n")], limits);
    rig.source.push(SourceEvent::Started);
    rig.reconcile();
    for _ in 0..4 {
        rig.changed("a.py");
    }
    rig.watcher.poll(&mut rig.source);
    assert!(rig.source.is_empty());
    assert_eq!(rig.watcher.reliability(), Reliability::Trusted);
    // One more than the limit: the poll stops and says so.
    for _ in 0..6 {
        rig.changed("a.py");
    }
    rig.watcher.poll(&mut rig.source);
    assert_eq!(rig.source.len(), 1);
    assert_eq!(
        rig.watcher.reliability(),
        Reliability::Degraded(DegradedReason::TooManyEvents)
    );
}

/// The racy rule covers every outcome that depends on what a file holds, not only a
/// captured one: here a file over the size cap that shrinks within its timestamp tick.
#[test]
fn a_racy_file_that_was_too_large_is_read_again() {
    let stamp = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let big = "x".repeat(3 * 1024 * 1024);
    let mut rig = Rig::cold("racybig", &[("big.py", &big)], WatchLimits::default());
    let file = rig.root().join("big.py");
    set_mtime(&file, stamp);
    rig.source.push(SourceEvent::Started);
    rig.watcher.poll(&mut rig.source);
    let now = stamp + Duration::from_secs(1);
    rig.watcher.reconcile(now).unwrap();
    assert_eq!(rig.watcher.pending().len(), 1);

    rig.write("big.py", "small = 1\n");
    set_mtime(&file, stamp);
    assert_eq!(mtime(&file), stamp);
    let found = rig.watcher.reconcile(now).unwrap();
    assert_eq!(summary(&found.changes), ["~big.py"]);

    // And back over the cap, by a look at the one path.
    rig.write("big.py", &big);
    set_mtime(&file, stamp);
    let found = rig.watcher.reconcile(now).unwrap();
    assert_eq!(found.scan, Scan::Paths(1));
    assert_eq!(summary(&found.changes), ["~big.py"]);
    assert_eq!(rig.watcher.pending().len(), 1);
}

/// The root given to the watcher is a symlink that is later pointed elsewhere. A cold
/// capture of the given path reads the new directory; the watcher must not go on
/// answering for the old one.
#[test]
fn a_given_root_that_resolves_elsewhere_is_an_error() {
    let rig = Rig::cold("repoint", &[("a.py", "a = 1\n")], WatchLimits::default());
    let other = rig.beside("other");
    crate::support::write(&other, "b.py", "b = 1\n");
    let given = rig.beside("given");
    symlink(rig.root(), &given).unwrap();
    let mut watcher = Watcher::new(&given, policy(), options(), WatchLimits::default()).unwrap();
    watcher.observe(veryn_git::watch::Sequenced {
        sequence: 0,
        event: SourceEvent::Started,
    });
    watcher.reconcile(later()).unwrap();
    assert_eq!(watcher.reliability(), Reliability::Trusted);

    fs::remove_file(&given).unwrap();
    symlink(&other, &given).unwrap();
    watcher.observe(veryn_git::watch::Sequenced {
        sequence: 1,
        event: SourceEvent::Changed("a.py".into()),
    });
    let expected = CaptureError::OutsideRoot {
        path: crate::support::key(""),
    };
    assert_eq!(watcher.reconcile(later()), Err(expected.clone()));
    assert_eq!(
        watcher.reliability(),
        Reliability::Unknown(UnknownReason::RescanFailed)
    );
    assert_eq!(watcher.rescan(later()), Err(expected));

    // Pointed back, it is the watched directory again.
    fs::remove_file(&given).unwrap();
    symlink(rig.root(), &given).unwrap();
    let found = watcher.reconcile(later()).unwrap();
    assert_eq!(found.scan, Scan::Full);
    assert!(found.changes.is_empty());
}

/// A source that starts while the last rescan has failed does not hide the failure.
#[test]
fn a_start_after_a_failed_rescan_keeps_the_failure() {
    let mut rig = Rig::cold("startfail", &[("a.py", "a = 1\n")], WatchLimits::default());
    let failed = Reliability::Unknown(UnknownReason::RescanFailed);
    // Never reconciled, and the first capture fails.
    fs::create_dir(rig.root().join("policy.toml")).unwrap();
    rig.watcher.reconcile(later()).unwrap_err();
    assert_eq!(rig.watcher.reliability(), failed);
    rig.source.push(SourceEvent::Started);
    rig.watcher.poll(&mut rig.source);
    assert_eq!(rig.watcher.reliability(), failed);

    // Reconciled once, then a failure, then a restart.
    fs::remove_dir(rig.root().join("policy.toml")).unwrap();
    assert_eq!(rig.reconcile().reliability, Reliability::Trusted);
    fs::create_dir(rig.root().join("policy.toml")).unwrap();
    rig.watcher.rescan(later()).unwrap_err();
    rig.source.push(SourceEvent::Started);
    rig.watcher.poll(&mut rig.source);
    assert_eq!(rig.watcher.reliability(), failed);
    fs::remove_dir(rig.root().join("policy.toml")).unwrap();
    let recovered = rig.reconcile();
    assert_eq!(recovered.before, failed);
    assert_eq!(recovered.scan, Scan::Full);
    assert_eq!(recovered.reliability, Reliability::Trusted);
}

/// The policy file is replaced by a symlink and the only event is for another path.
/// The look does not wait to be told: a tracked policy must still be a regular file.
#[test]
fn a_policy_file_that_became_a_symlink_is_noticed_without_its_event() {
    let files = [
        ("policy.toml", "version = 1\n"),
        ("a.py", "a = 1\n"),
        ("t.txt", "t\n"),
    ];
    let mut rig = Rig::trusted("policylink", &files);
    fs::remove_file(rig.root().join("policy.toml")).unwrap();
    symlink("t.txt", rig.root().join("policy.toml")).unwrap();
    rig.write("a.py", "a = 2\n");
    rig.changed("a.py");
    let error = fails_like_a_cold_capture(&mut rig);
    assert!(matches!(error, CaptureError::Policy(_)), "{error:?}");
}

/// A policy file with a second name can change through that name. While it has one,
/// no reconcile is answered from single paths, whatever the pending path is.
#[test]
fn a_hard_linked_policy_file_makes_every_reconcile_a_full_capture() {
    let files = [("policy.toml", "version = 1\n"), ("a.py", "a = 1\n")];
    let mut rig = Rig::trusted("policynames", &files);
    let outside = rig.beside("policy-alias");
    fs::hard_link(rig.root().join("policy.toml"), &outside).unwrap();
    // Written through the name outside the root: no event names the policy.
    let file = fs::File::options().write(true).open(&outside).unwrap();
    std::io::Write::write_all(&mut &file, b"version = 2\n").unwrap();
    drop(file);
    rig.write("a.py", "a = 2\n");
    rig.changed("a.py");
    assert_eq!(summary(&full(&mut rig).changes), ["~a.py", "~policy.toml"]);
}

/// A symlink to a directory appeared without an event, and a write through it is
/// reported under the symlink's name. The path is not an entry: capture never enters
/// a symlink.
#[test]
fn a_path_through_an_untracked_symlinked_directory_is_never_an_entry() {
    let mut rig = Rig::trusted("throughlink", &[("src/a.py", "a = 1\n")]);
    symlink("src", rig.root().join("lnk")).unwrap();
    rig.write("lnk/a.py", "a = 2\n");
    rig.changed("lnk/a.py");
    assert_eq!(summary(&full(&mut rig).changes), ["+lnk", "~src/a.py"]);
    let entries = rig.watcher.snapshot().unwrap().entries();
    assert!(!entries.keys().any(|path| path.as_str() == "lnk/a.py"));
}

/// A tracked excluded directory is replaced by a symlink with the same name, and the
/// only event is for a path below it. The name alone does not make the probe clean.
#[test]
fn an_excluded_directory_replaced_by_a_symlink_is_not_taken_as_excluded() {
    let files = [("src/x.py", "x = 1\n"), ("target/out.py", "built\n")];
    let mut rig = Rig::trusted("excludedlink", &files);
    fs::remove_dir_all(rig.root().join("target")).unwrap();
    symlink("src", rig.root().join("target")).unwrap();
    rig.write("target/x.py", "x = 2\n");
    rig.changed("target/x.py");
    let found = full(&mut rig);
    // `target` is listed twice over: no longer as an excluded directory, now as an
    // entry. The file behind the symlink changed under its real name.
    assert_eq!(summary(&found.changes), ["~src/x.py", "~target"]);

    // The same with a plain file in its place.
    let mut rig = Rig::trusted("excludedfile", &files);
    fs::remove_dir_all(rig.root().join("target")).unwrap();
    rig.write("target", "a file\n");
    rig.changed("target/out.py");
    assert_eq!(summary(&full(&mut rig).changes), ["~target"]);
}

/// A file that could not be read is as racy as one that could: it may become
/// readable, or change, within the tick of the timestamp that was seen.
#[test]
fn a_racy_file_that_could_not_be_read_is_read_again() {
    use std::os::unix::fs::PermissionsExt;
    let stamp = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let mut rig = Rig::cold(
        "racylocked",
        &[("locked.py", "secret = 1\n")],
        WatchLimits::default(),
    );
    let file = rig.root().join("locked.py");
    set_mtime(&file, stamp);
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&file).is_ok() {
        eprintln!("SKIPPED a_racy_file_that_could_not_be_read_is_read_again: running as root");
        return;
    }
    rig.source.push(SourceEvent::Started);
    rig.watcher.poll(&mut rig.source);
    let now = stamp + Duration::from_secs(1);
    rig.watcher.reconcile(now).unwrap();
    assert_eq!(rig.watcher.pending().len(), 1);
    // A look at the path finds it unreadable still, and keeps it pending.
    let again = rig.watcher.reconcile(now).unwrap();
    assert_eq!(again.scan, Scan::Paths(1));
    assert!(again.changes.is_empty());
    assert_eq!(rig.watcher.pending().len(), 1);
    // Made readable: a change of mode does not move the modification time.
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(mtime(&file), stamp);
    let found = rig.watcher.reconcile(now).unwrap();
    assert_eq!(found.scan, Scan::Paths(1));
    assert_eq!(summary(&found.changes), ["~locked.py"]);
}

/// The same for an entry that is not a regular file: within the tick of its
/// timestamp it can be replaced by one.
#[test]
fn a_racy_entry_that_is_not_a_regular_file_is_looked_at_again() {
    let mut rig = Rig::cold("racysocket", &[("a.py", "a = 1\n")], WatchLimits::default());
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    set_mtime(&rig.root().join("a.py"), old);
    let socket = rig.root().join("s.py");
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    rig.source.push(SourceEvent::Started);
    rig.watcher.poll(&mut rig.source);
    let now = mtime(&socket) + Duration::from_secs(1);
    rig.watcher.reconcile(now).unwrap();
    let pending = |rig: &Rig| -> Vec<String> {
        let paths = rig.watcher.pending().iter();
        paths.map(|p| p.as_str().to_owned()).collect()
    };
    assert_eq!(pending(&rig), ["s.py"]);
    let again = rig.watcher.reconcile(now).unwrap();
    assert_eq!(again.scan, Scan::Paths(1));
    assert!(again.changes.is_empty());
    assert_eq!(pending(&rig), ["s.py"]);

    fs::remove_file(&socket).unwrap();
    rig.write("s.py", "s = 1\n");
    let found = rig.watcher.reconcile(now).unwrap();
    assert_eq!(found.scan, Scan::Paths(1));
    assert_eq!(summary(&found.changes), ["~s.py"]);
}

/// Rewrites a file in place, through whatever names it has.
fn overwrite(path: &Path, contents: &str) {
    let mut options = fs::File::options();
    let mut file = options.write(true).truncate(true).open(path).unwrap();
    std::io::Write::write_all(&mut file, contents.as_bytes()).unwrap();
}

/// N1. The second name of a source file is a file capture never opens. A write
/// through that name changes the source file, and the only event is for the name
/// whose content does not matter.
#[test]
fn a_second_name_that_is_never_opened_still_hands_over() {
    let mut rig = Rig::trusted("n1", &[("a.py", "a = 1\n")]);
    fs::hard_link(rig.root().join("a.py"), rig.root().join("notes.txt")).unwrap();
    rig.changed("notes.txt");
    assert_eq!(summary(&full(&mut rig).changes), ["+notes.txt"]);

    overwrite(&rig.root().join("notes.txt"), "a = 2\n");
    rig.changed("notes.txt");
    assert_eq!(summary(&full(&mut rig).changes), ["~a.py"]);
}

/// N2. The second name lies inside an excluded directory. Capture lists nothing
/// there, but a write there changes a file it does list.
#[test]
fn a_second_name_below_an_excluded_directory_still_hands_over() {
    let files = [("a.py", "a = 1\n"), ("target/keep.bin", "built\n")];
    let mut rig = Rig::trusted("n2", &files);
    fs::hard_link(rig.root().join("a.py"), rig.root().join("target/b.bin")).unwrap();
    rig.changed("target/b.bin");
    assert!(full(&mut rig).changes.is_empty());

    overwrite(&rig.root().join("target/b.bin"), "a = 2\n");
    rig.changed("target/b.bin");
    assert_eq!(summary(&full(&mut rig).changes), ["~a.py"]);

    // Files with one name below an excluded directory still cost no capture, once
    // the linked file is gone.
    fs::remove_file(rig.root().join("target/b.bin")).unwrap();
    rig.changed("target/b.bin");
    rig.reconcile();
    rig.write("target/keep.bin", "rebuilt\n");
    rig.changed("target/keep.bin");
    rig.changed("target/new.bin");
    let quiet = rig.reconcile();
    assert_eq!(quiet.scan, Scan::Paths(2));
    assert!(quiet.changes.is_empty());
}

/// N4. The policy file is replaced by a rename over it, as editors save, and the
/// only event is for the temporary name. The policy is a different file now.
#[test]
fn a_policy_file_replaced_by_rename_is_noticed_without_its_event() {
    let files = [("policy.toml", "version = 1\n"), ("a.py", "a = 1\n")];
    let mut rig = Rig::trusted("n4", &files);
    rig.write("pol.tmp", "version = 2\n");
    fs::rename(rig.root().join("pol.tmp"), rig.root().join("policy.toml")).unwrap();
    rig.changed("pol.tmp");
    assert_eq!(summary(&full(&mut rig).changes), ["~policy.toml"]);

    // With no event at all, and nothing pending.
    rig.write("pol.tmp", "version = 3\n");
    fs::rename(rig.root().join("pol.tmp"), rig.root().join("policy.toml")).unwrap();
    assert_eq!(summary(&full(&mut rig).changes), ["~policy.toml"]);
    // Removed, and created, likewise.
    fs::remove_file(rig.root().join("policy.toml")).unwrap();
    assert_eq!(summary(&full(&mut rig).changes), ["-policy.toml"]);
    rig.write("policy.toml", "version = 4\n");
    assert_eq!(summary(&full(&mut rig).changes), ["+policy.toml"]);
    // Left alone, it costs no capture.
    assert_eq!(rig.reconcile().scan, Scan::Paths(0));
}

/// N5a. The root was given as a symlink, which is pointed elsewhere while nothing is
/// pending. The watcher must not answer for the old directory without a look.
#[test]
fn a_given_root_repointed_with_nothing_pending_is_an_error() {
    let rig = Rig::cold("n5a", &[("a.py", "a = 1\n")], WatchLimits::default());
    let other = rig.beside("other");
    crate::support::write(&other, "b.py", "b = 1\n");
    let given = rig.beside("given");
    symlink(rig.root(), &given).unwrap();
    let mut watcher = Watcher::new(&given, policy(), options(), WatchLimits::default()).unwrap();
    watcher.observe(veryn_git::watch::Sequenced {
        sequence: 0,
        event: SourceEvent::Started,
    });
    watcher.reconcile(later()).unwrap();
    assert_eq!(watcher.reconcile(later()).unwrap().scan, Scan::Paths(0));

    fs::remove_file(&given).unwrap();
    symlink(&other, &given).unwrap();
    let expected = CaptureError::OutsideRoot {
        path: crate::support::key(""),
    };
    assert_eq!(watcher.reconcile(later()), Err(expected));
    assert_ne!(watcher.reliability(), Reliability::Trusted);
}

/// N5b. The root directory is moved away and another directory is made at its path,
/// with nothing pending. The path is the same; the directory is not. A cold capture
/// reads the new one, and the source, which watches the old one, is of no use.
#[test]
fn a_root_swapped_for_another_directory_is_captured_anew() {
    let mut rig = Rig::trusted("n5b", &[("a.py", "a = 1\n")]);
    let root = rig.root().to_path_buf();
    fs::rename(&root, rig.beside("moved")).unwrap();
    crate::support::write(&root, "b.py", "b = 1\n");

    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(summary(&found.changes), ["-a.py", "+b.py"]);
    assert_fresh(&rig.watcher);
    let unwatched = Reliability::Unknown(UnknownReason::SourceFailed);
    assert_eq!(found.reliability, unwatched);
    // A source started on the new directory makes it trusted again.
    rig.source.push(SourceEvent::Started);
    assert_eq!(rig.reconcile().reliability, Reliability::Trusted);
    assert_eq!(rig.reconcile().scan, Scan::Paths(0));
}

/// S2. A symlink to a source file. A write through the symlink changes the file it
/// points at, and the event (or hint) names the symlink, whose own text is unchanged.
#[test]
fn a_write_through_a_symlink_to_a_listed_file_hands_over() {
    let mut rig = Rig::trusted("s2", &[("a.py", "a = 1\n")]);
    symlink("a.py", rig.root().join("s.txt")).unwrap();
    rig.changed("s.txt");
    assert_eq!(summary(&full(&mut rig).changes), ["+s.txt"]);

    rig.write("s.txt", "a = 2\n");
    assert!(
        fs::symlink_metadata(rig.root().join("s.txt"))
            .unwrap()
            .is_symlink()
    );
    rig.changed("s.txt");
    assert_eq!(summary(&full(&mut rig).changes), ["~a.py"]);

    rig.write("s.txt", "a = 3\n");
    rig.watcher.hint(Path::new("s.txt")).unwrap();
    assert_eq!(summary(&full(&mut rig).changes), ["~a.py"]);

    // A symlink that leads nowhere, or out of the root, is only its own text.
    let outside = rig.beside("outside.py");
    fs::write(&outside, "outside\n").unwrap();
    symlink("missing.py", rig.root().join("dangling")).unwrap();
    symlink(&outside, rig.root().join("out")).unwrap();
    rig.changed("dangling");
    rig.changed("out");
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Paths(2));
    assert_eq!(summary(&found.changes), ["+dangling", "+out"]);
    assert_fresh(&rig.watcher);
}

/// S1. The same through a symlink that lies below an excluded directory.
#[test]
fn a_write_through_a_symlink_below_an_excluded_directory_hands_over() {
    let files = [("a.py", "a = 1\n"), ("target/keep.bin", "built\n")];
    let mut rig = Rig::trusted("s1", &files);
    symlink("../a.py", rig.root().join("target/l")).unwrap();
    rig.write("target/l", "a = 2\n");
    rig.changed("target/l");
    assert_eq!(summary(&full(&mut rig).changes), ["~a.py"]);
}

/// P1. The policy file is rewritten in place: the same file, new bytes, no event.
#[test]
fn a_policy_file_rewritten_in_place_is_noticed_without_an_event() {
    let files = [("policy.toml", "version = 1\n"), ("a.py", "a = 1\n")];
    let mut rig = Rig::trusted("p1", &files);
    overwrite(&rig.root().join("policy.toml"), "version = 2\n");
    assert_eq!(summary(&full(&mut rig).changes), ["~policy.toml"]);
    // Same size, and the timestamp put back.
    let stamp = mtime(&rig.root().join("policy.toml"));
    overwrite(&rig.root().join("policy.toml"), "version = 3\n");
    set_mtime(&rig.root().join("policy.toml"), stamp);
    rig.changed("a.py");
    assert_eq!(summary(&full(&mut rig).changes), ["~policy.toml"]);
    assert_eq!(rig.reconcile().scan, Scan::Paths(0));

    // A policy capture refuses is reported at once, and every time, as its error.
    overwrite(
        &rig.root().join("policy.toml"),
        &"x".repeat(3 * 1024 * 1024),
    );
    for _ in 0..3 {
        let error = fails_like_a_cold_capture(&mut rig);
        assert!(matches!(error, CaptureError::Policy(_)), "{error:?}");
    }
    overwrite(&rig.root().join("policy.toml"), "version = 4\n");
    assert_eq!(summary(&rig.reconcile().changes), ["~policy.toml"]);
    assert_eq!(rig.reconcile().scan, Scan::Paths(0));
}

/// R2. A source says which directory it watches. One that started on a directory
/// that is no longer the root is not a source for the root, whenever its `Started`
/// arrived.
#[test]
fn a_source_that_watches_another_directory_is_not_trusted() {
    use veryn_git::watch::QueueSource;
    let rig = Rig::cold("r2", &[("a.py", "a = 1\n")], WatchLimits::default());
    let root = rig.root().to_path_buf();
    let mut watcher = Watcher::new(&root, policy(), options(), WatchLimits::default()).unwrap();
    let mut source = QueueSource::watching(64, &root);
    source.push(SourceEvent::Started);
    watcher.poll(&mut source);
    // The start has arrived; then the root is swapped for another directory.
    fs::rename(&root, rig.beside("moved")).unwrap();
    crate::support::write(&root, "b.py", "b = 1\n");
    let found = watcher.reconcile(later()).unwrap();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(summary(&found.changes), ["+b.py"]);
    let unwatched = Reliability::Unknown(UnknownReason::SourceFailed);
    assert_eq!(found.reliability, unwatched);
    // The old source can say `Started` as often as it likes.
    source.push(SourceEvent::Started);
    watcher.poll(&mut source);
    assert_eq!(watcher.reconcile(later()).unwrap().reliability, unwatched);

    // A source made for the directory that is there now is trusted.
    let mut source = QueueSource::watching(64, &root);
    source.push(SourceEvent::Started);
    watcher.poll(&mut source);
    assert_eq!(
        watcher.reconcile(later()).unwrap().reliability,
        Reliability::Trusted
    );
    assert_eq!(watcher.reconcile(later()).unwrap().scan, Scan::Paths(0));
}

/// A build writes more files below an excluded directory than may be pending. They
/// are probes with a limit of their own, so the look at single paths survives it.
#[test]
fn a_burst_below_an_excluded_directory_does_not_use_up_the_pending_cap() {
    let files = [("a.py", "a = 1\n"), ("target/keep.bin", "built\n")];
    let mut rig = Rig::cold("e1", &files, WatchLimits::default());
    rig.source = veryn_git::watch::QueueSource::new(8192);
    rig.source.push(SourceEvent::Started);
    rig.reconcile();
    for n in 0..5000 {
        rig.changed(&format!("target/obj/{n}.o"));
    }
    rig.write("a.py", "a = 2\n");
    rig.changed("a.py");
    rig.watcher.poll(&mut rig.source);
    assert_eq!(rig.watcher.reliability(), Reliability::Trusted);
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Paths(5001));
    assert_eq!(summary(&found.changes), ["~a.py"]);

    // The probes have a limit too, and passing it costs one full capture.
    let limits = WatchLimits {
        max_probe_paths: 10,
        ..WatchLimits::default()
    };
    let mut rig = Rig::cold("e1cap", &files, limits);
    rig.source.push(SourceEvent::Started);
    rig.reconcile();
    for n in 0..11 {
        rig.changed(&format!("target/obj/{n}.o"));
    }
    rig.watcher.poll(&mut rig.source);
    assert_eq!(
        rig.watcher.reliability(),
        Reliability::Degraded(DegradedReason::TooManyPaths)
    );
    assert!(rig.watcher.probes().is_empty());
}

/// A removed excluded directory is known by a probe below it, even when a probe for
/// a neighbour sorts between the directory's name and its contents.
#[test]
fn a_probe_for_a_neighbour_does_not_hide_the_probe_for_a_removed_directory() {
    let files = [
        ("target/a.bin", "a\n"),
        ("target-x/node_modules/b.bin", "b\n"),
    ];
    let mut rig = Rig::trusted("nit", &files);
    fs::remove_dir_all(rig.root().join("target")).unwrap();
    rig.changed("target/a.bin");
    rig.changed("target-x/node_modules/b.bin");
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Paths(2));
    assert_eq!(summary(&found.changes), ["-target"]);
    assert_fresh(&rig.watcher);
}

/// A tracked file is removed and a directory with another spelling of its name takes
/// its place; the only event is for a file inside. The removed file is missing from
/// the root's listing, which the walk passes on its way down.
#[test]
fn a_tracked_item_missing_from_a_directory_on_the_way_hands_over() {
    let mut rig = Rig::trusted("onway", &[("dir", "a file\n"), ("b.py", "b = 1\n")]);
    fs::remove_file(rig.root().join("dir")).unwrap();
    rig.write("DIR/sub/c.ts", "c\n");
    rig.changed("DIR/sub/c.ts");
    assert_eq!(summary(&full(&mut rig).changes), ["+DIR/sub/c.ts", "-dir"]);
}
