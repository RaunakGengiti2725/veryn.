//! What a reconcile reads and reports: content decides, stat data never does, and a
//! look at single paths gives what a cold capture gives.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, SystemTime};

use veryn_core::id::ContentDigest;
use veryn_core::snapshot::project::UnreadReason;
use veryn_core::snapshot::{ProjectEntry, Route};
use veryn_git::Replacement;
use veryn_git::watch::{
    Change, DegradedReason, QueueSource, Reliability, Scan, SourceEvent, WatchLimits, Watcher,
};
use veryn_store::capture::ProjectOptions;

use crate::support::{
    Dir, Rig, assert_fresh, classify, key, later, mtime, options, policy, set_mtime, summary, write,
};

const FILES: [(&str, &str); 4] = [
    ("src/app.ts", "export const app = 1;\n"),
    ("src/lib.py", "lib = 1\n"),
    ("src/deep/util.ts", "util\n"),
    ("README.md", "read me\n"),
];

#[test]
fn an_event_for_a_new_file_adds_it_with_its_digest() {
    let mut rig = Rig::trusted("add", &FILES);
    rig.write("src/new.ts", "new\n");
    rig.changed("src/new.ts");
    rig.watcher.poll(&mut rig.source);
    assert_eq!(rig.watcher.pending().len(), 1);
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Paths(1));
    assert_eq!(found.reliability, Reliability::Trusted);
    assert_eq!(summary(&found.changes), ["+src/new.ts"]);
    let change = &found.changes.changes()[&key("src/new.ts")];
    assert_eq!(change.digest(), Some(ContentDigest::of_bytes(b"new\n")));
    assert!(rig.watcher.pending().is_empty());
    assert_fresh(&rig.watcher);

    // An event for a file that is gone removes it.
    fs::remove_file(rig.root().join("src/new.ts")).unwrap();
    rig.changed("src/new.ts");
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Paths(1));
    assert_eq!(summary(&found.changes), ["-src/new.ts"]);
    assert_fresh(&rig.watcher);
}

/// A touch changes the timestamp and nothing else. The file is read again, the bytes
/// are the same, and so nothing changed.
#[test]
fn a_stat_only_change_is_reread_and_yields_no_content_change() {
    let mut rig = Rig::trusted("touch", &FILES);
    let file = rig.root().join("src/app.ts");
    let before = mtime(&file);
    set_mtime(&file, before + Duration::from_secs(3600));
    assert_ne!(mtime(&file), before);
    rig.changed("src/app.ts");
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Paths(1));
    assert!(found.changes.is_empty());

    // Replaced by a new file with the same bytes: another inode, still no change.
    fs::remove_file(&file).unwrap();
    rig.write("src/app.ts", "export const app = 1;\n");
    rig.changed("src/app.ts");
    assert!(rig.reconcile().changes.is_empty());
    assert!(rig.rescan().changes.is_empty());
    assert_fresh(&rig.watcher);
}

/// The racy-git case: new bytes, same size, same timestamp. With an event the file is
/// read and the change is found, whatever its stat says. Without one, only the full
/// rescan can find it, and it does.
#[test]
fn a_same_size_same_mtime_change_is_found_by_content() {
    let mut rig = Rig::trusted("racy", &FILES);
    let file = rig.root().join("src/app.ts");
    let stamp = mtime(&file);
    let size = fs::metadata(&file).unwrap().len();

    rig.write("src/app.ts", "export const app = 2;\n");
    set_mtime(&file, stamp);
    assert_eq!(mtime(&file), stamp);
    assert_eq!(fs::metadata(&file).unwrap().len(), size);
    rig.changed("src/app.ts");
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Paths(1));
    assert_eq!(summary(&found.changes), ["~src/app.ts"]);

    rig.write("src/app.ts", "export const app = 3;\n");
    set_mtime(&file, stamp);
    let blind = rig.reconcile();
    assert_eq!(blind.scan, Scan::Paths(0));
    assert!(blind.changes.is_empty());
    let found = rig.rescan();
    assert_eq!(summary(&found.changes), ["~src/app.ts"]);
    assert_eq!(
        found.changes.changes()[&key("src/app.ts")].digest(),
        Some(ContentDigest::of_bytes(b"export const app = 3;\n"))
    );
    assert_fresh(&rig.watcher);
}

/// A file whose timestamp is within the racy window of the reconcile time is read
/// again by the next reconcile without any event, until a read finds it older.
#[test]
fn a_racy_timestamp_file_is_rehashed_while_trusted() {
    let stamp = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let old = stamp - Duration::from_secs(100);
    let mut rig = Rig::cold("racyrule", &FILES, WatchLimits::default());
    let root = rig.root().to_path_buf();
    for (rel, _) in FILES {
        set_mtime(&root.join(rel), old);
    }
    set_mtime(&root.join("src/app.ts"), stamp);
    rig.source.push(SourceEvent::Started);
    rig.watcher.poll(&mut rig.source);

    // The scan happens one second after the file was stamped: inside the window.
    let now = stamp + Duration::from_secs(1);
    let first = rig.watcher.reconcile(now).unwrap();
    assert_eq!(first.reliability, Reliability::Trusted);
    let pending: Vec<_> = rig.watcher.pending().iter().map(|p| p.as_str()).collect();
    assert_eq!(pending, ["src/app.ts"]);

    // A second write in the same tick: same size, same timestamp, and no event.
    rig.write("src/app.ts", "export const app = 2;\n");
    set_mtime(&root.join("src/app.ts"), stamp);
    // An old file rewritten without an event is not looked at: that needs the source.
    rig.write("src/lib.py", "lib = 2\n");
    set_mtime(&root.join("src/lib.py"), old);

    let found = rig.watcher.reconcile(now).unwrap();
    assert_eq!(found.scan, Scan::Paths(1));
    assert_eq!(summary(&found.changes), ["~src/app.ts"]);
    // Still inside the window, so still pending.
    assert_eq!(rig.watcher.pending().len(), 1);

    // Past the window the file is read once more and then left alone.
    let settled = stamp + Duration::from_secs(10);
    let quiet = rig.watcher.reconcile(settled).unwrap();
    assert_eq!(quiet.scan, Scan::Paths(1));
    assert!(quiet.changes.is_empty());
    assert!(rig.watcher.pending().is_empty());
    assert_eq!(rig.watcher.reconcile(settled).unwrap().scan, Scan::Paths(0));

    // A timestamp in the future never settles.
    set_mtime(&root.join("README.md"), settled + Duration::from_secs(3600));
    symlink("src/app.ts", root.join("link")).unwrap();
    let full = rig.watcher.rescan(settled).unwrap();
    assert_eq!(summary(&full.changes), ["+link", "~src/lib.py"]);
    // README.md is listed without being read, so its timestamp is of no interest; the
    // symlink was just created, long after `settled`.
    let pending: Vec<_> = rig.watcher.pending().iter().map(|p| p.as_str()).collect();
    assert_eq!(pending, ["link"]);
}

/// More racy files than may be pending: the state is not trusted until a rescan finds
/// them settled.
#[test]
fn too_many_racy_files_degrade_until_they_settle() {
    let limits = WatchLimits {
        max_pending_paths: 1,
        ..WatchLimits::default()
    };
    let mut rig = Rig::cold("racycap", &FILES, limits);
    rig.source.push(SourceEvent::Started);
    rig.watcher.poll(&mut rig.source);
    // Files written just now, scanned "now": all of them are racy.
    let now = mtime(&rig.root().join("src/app.ts"));
    let first = rig.watcher.reconcile(now).unwrap();
    assert_eq!(first.scan, Scan::Full);
    let too_many = Reliability::Degraded(DegradedReason::TooManyPaths);
    assert_eq!(first.reliability, too_many);
    assert!(rig.watcher.pending().is_empty());

    let settled = rig.watcher.reconcile(later()).unwrap();
    assert_eq!(settled.scan, Scan::Full);
    assert!(settled.changes.is_empty());
    assert_eq!(settled.reliability, Reliability::Trusted);
}

#[test]
fn a_rename_is_a_removal_and_an_addition() {
    let mut rig = Rig::trusted("rename", &FILES);
    let root = rig.root().to_path_buf();
    fs::rename(root.join("src/app.ts"), root.join("src/main.ts")).unwrap();
    rig.source.push(SourceEvent::Renamed {
        from: root.join("src/app.ts"),
        to: root.join("src/main.ts"),
    });
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Paths(2));
    assert_eq!(summary(&found.changes), ["-src/app.ts", "+src/main.ts"]);
    assert_eq!(
        found.changes.changes()[&key("src/main.ts")].digest(),
        Some(ContentDigest::of_bytes(b"export const app = 1;\n"))
    );
    assert_fresh(&rig.watcher);

    // A rename that changes only the case of the name.
    fs::rename(root.join("src/main.ts"), root.join("src/Main.ts")).unwrap();
    rig.source.push(SourceEvent::Renamed {
        from: root.join("src/main.ts"),
        to: root.join("src/Main.ts"),
    });
    let found = rig.reconcile();
    assert_eq!(summary(&found.changes), ["+src/Main.ts", "-src/main.ts"]);
    assert_fresh(&rig.watcher);

    // A renamed directory: one event pair, every file below moves.
    fs::rename(root.join("src"), root.join("lib")).unwrap();
    rig.source.push(SourceEvent::Renamed {
        from: root.join("src"),
        to: root.join("lib"),
    });
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(found.reliability, Reliability::Trusted);
    assert_eq!(
        summary(&found.changes),
        [
            "+lib/Main.ts",
            "+lib/deep/util.ts",
            "+lib/lib.py",
            "-src/Main.ts",
            "-src/deep/util.ts",
            "-src/lib.py"
        ]
    );
    assert_fresh(&rig.watcher);
}

#[test]
fn a_file_replaced_by_a_directory_and_back() {
    let mut rig = Rig::trusted("swap", &FILES);
    let root = rig.root().to_path_buf();

    // File to directory: the subtree is unknown, so the look becomes a full capture.
    fs::remove_file(root.join("src/app.ts")).unwrap();
    rig.write("src/app.ts/inner.ts", "inner\n");
    rig.write("src/app.ts/more/deep.py", "deep\n");
    rig.changed("src/app.ts");
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(found.reliability, Reliability::Trusted);
    assert_eq!(
        summary(&found.changes),
        [
            "-src/app.ts",
            "+src/app.ts/inner.ts",
            "+src/app.ts/more/deep.py"
        ]
    );
    assert_fresh(&rig.watcher);

    // Directory to file: one event for the path, and everything below it is gone.
    fs::remove_dir_all(root.join("src/app.ts")).unwrap();
    rig.write("src/app.ts", "a file again\n");
    rig.changed("src/app.ts");
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Paths(1));
    assert_eq!(
        summary(&found.changes),
        [
            "+src/app.ts",
            "-src/app.ts/inner.ts",
            "-src/app.ts/more/deep.py"
        ]
    );
    assert_fresh(&rig.watcher);

    // A removed directory: one event, every entry below it removed.
    fs::remove_dir_all(root.join("src")).unwrap();
    rig.changed("src");
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Paths(1));
    assert_eq!(
        summary(&found.changes),
        ["-src/app.ts", "-src/deep/util.ts", "-src/lib.py"]
    );
    assert_fresh(&rig.watcher);

    // An event below a path that is now a file names nothing a capture lists, but a
    // file where a directory is expected is not something the look reasons about.
    rig.write("src", "now a file\n");
    rig.changed("src");
    rig.changed("src/app.ts");
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(summary(&found.changes), ["+src"]);
    assert_fresh(&rig.watcher);
}

/// A symlink is its text. It is never followed, so what it points at is never read.
#[test]
fn a_retargeted_symlink_is_a_change_of_its_text() {
    let outside = Dir::new("linkdest");
    write(outside.path(), "secret.ts", "outside the root\n");
    let mut rig = Rig::trusted("link", &FILES);
    let root = rig.root().to_path_buf();

    // A symlink to a file inside the root is listed by a full capture: whoever
    // reported it may have written through it.
    symlink("src/app.ts", root.join("link.ts")).unwrap();
    rig.changed("link.ts");
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(summary(&found.changes), ["+link.ts"]);
    let added = &found.changes.changes()[&key("link.ts")];
    assert_eq!(added.digest(), Some(ContentDigest::of_bytes(b"src/app.ts")));
    assert_fresh(&rig.watcher);

    // Retargeted, out of the root: the text changes, the target is not read.
    let target = outside.path().join("secret.ts");
    fs::remove_file(root.join("link.ts")).unwrap();
    symlink(&target, root.join("link.ts")).unwrap();
    rig.changed("link.ts");
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(summary(&found.changes), ["~link.ts"]);
    let Change::Modified(Replacement::Entry { entry, link }) =
        &found.changes.changes()[&key("link.ts")]
    else {
        panic!("{found:?}");
    };
    assert!(matches!(entry, ProjectEntry::Symlink(Route::Grammar(_))));
    assert_eq!(
        link.as_ref().unwrap().bytes(),
        target.as_os_str().as_encoded_bytes()
    );
    assert_fresh(&rig.watcher);

    // The target changing is no change of the link.
    write(outside.path(), "secret.ts", "still outside\n");
    rig.changed("link.ts");
    assert!(rig.reconcile().changes.is_empty());

    // A retarget whose event was lost is found by the rescan.
    fs::remove_file(root.join("link.ts")).unwrap();
    symlink("README.md", root.join("link.ts")).unwrap();
    assert!(rig.reconcile().changes.is_empty());
    assert_eq!(summary(&rig.rescan().changes), ["~link.ts"]);

    // Symlink to regular file and back, by events.
    fs::remove_file(root.join("link.ts")).unwrap();
    rig.write("link.ts", "a real file\n");
    rig.changed("link.ts");
    let found = rig.reconcile();
    assert_eq!(summary(&found.changes), ["~link.ts"]);
    assert_eq!(
        found.changes.changes()[&key("link.ts")].digest(),
        Some(ContentDigest::of_bytes(b"a real file\n"))
    );
    assert_fresh(&rig.watcher);

    // A file reached through a symlinked directory is not an entry: the walk never
    // enters the link. The look cannot tell which real file was meant, so it rescans.
    symlink("src", root.join("alias")).unwrap();
    rig.changed("alias");
    assert_eq!(summary(&rig.reconcile().changes), ["+alias"]);
    rig.write("src/app.ts", "through the alias\n");
    rig.changed("alias/app.ts");
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(summary(&found.changes), ["~src/app.ts"]);
    assert_fresh(&rig.watcher);
}

#[test]
fn excluded_directories_produce_no_changes() {
    let mut files = FILES.to_vec();
    files.push(("node_modules/pkg/index.ts", "pkg\n"));
    let mut rig = Rig::trusted("excluded", &files);
    assert!(
        rig.watcher
            .snapshot()
            .unwrap()
            .excluded_dirs()
            .contains(&key("node_modules"))
    );

    // Events below an excluded name, at any depth, are probes: the excluded directory
    // is checked once, and each path only for being a second name of a listed file.
    // A tracked excluded directory, and a name where nothing is, need no capture.
    rig.write("node_modules/pkg/index.ts", "changed\n");
    rig.write("node_modules/other/new.ts", "new\n");
    for rel in [
        "node_modules/pkg/index.ts",
        "node_modules/other/new.ts",
        "node_modules/other",
        ".git/index",
    ] {
        rig.changed(rel);
    }
    rig.watcher.poll(&mut rig.source);
    let probes: Vec<_> = rig.watcher.pending().iter().map(|p| p.as_str()).collect();
    assert_eq!(
        probes,
        [
            ".git/index",
            "node_modules/other",
            "node_modules/other/new.ts",
            "node_modules/pkg/index.ts"
        ]
    );
    assert_eq!(rig.watcher.reliability(), Reliability::Trusted);
    let quiet = rig.reconcile();
    assert_eq!(quiet.scan, Scan::Paths(4));
    assert!(quiet.changes.is_empty());
    assert!(rig.watcher.pending().is_empty());

    // The excluded directory itself is an item. One that is already tracked needs no
    // walk; a new one is found by a full capture and listed, not entered.
    rig.changed("node_modules");
    let known = rig.reconcile();
    assert_eq!(known.scan, Scan::Paths(1));
    assert!(known.changes.is_empty());
    rig.write("src/target/debug/out.ts", "built\n");
    rig.changed("src/target");
    let new = rig.reconcile();
    assert_eq!(new.scan, Scan::Full);
    assert_eq!(summary(&new.changes), ["+src/target"]);
    assert_eq!(
        new.changes.changes()[&key("src/target")],
        Change::Added(Replacement::ExcludedDir)
    );
    assert_eq!(new.changes.changes()[&key("src/target")].digest(), None);
    assert_fresh(&rig.watcher);

    // Removed again, by one event.
    fs::remove_dir_all(rig.root().join("src/target")).unwrap();
    rig.changed("src/target");
    let gone = rig.reconcile();
    assert_eq!(gone.scan, Scan::Paths(1));
    assert_eq!(summary(&gone.changes), ["-src/target"]);
    // A file with an excluded name is an ordinary entry.
    rig.write("src/target", "a file\n");
    rig.changed("src/target");
    assert_eq!(summary(&rig.reconcile().changes), ["+src/target"]);
    assert_fresh(&rig.watcher);
    assert!(rig.rescan().changes.is_empty());
}

/// Entries are read under the rules of directory capture: the size cap, and nothing
/// but grammar-route regular files opened.
#[test]
fn single_paths_follow_the_rules_of_capture() {
    let dir = Dir::new("rules");
    for (rel, contents) in FILES {
        write(dir.path(), rel, contents);
    }
    let options = ProjectOptions {
        max_file_bytes: 32,
        ..ProjectOptions::new(std::sync::Arc::new(classify))
    };
    let mut watcher = Watcher::new(
        dir.path(),
        policy(),
        options.clone(),
        WatchLimits::default(),
    )
    .unwrap();
    let mut source = QueueSource::new(64);
    source.push(SourceEvent::Started);
    watcher.poll(&mut source);
    watcher.reconcile(later()).unwrap();
    let mut step_as = |watcher: &mut Watcher, rels: &[&str], scan: Scan| {
        for rel in rels {
            source.push(SourceEvent::Changed(Path::new(rel).to_path_buf()));
        }
        watcher.poll(&mut source);
        let found = watcher.reconcile(later()).unwrap();
        assert_eq!(found.scan, scan);
        let cold = veryn_store::capture::project(dir.path(), &policy(), &options).unwrap();
        assert_eq!(watcher.snapshot(), Some(&cold));
        found
    };

    // Exactly at the cap is captured; one byte more is listed as too large.
    write(dir.path(), "src/app.ts", "x".repeat(32));
    let at_cap = step_as(&mut watcher, &["src/app.ts"], Scan::Paths(1));
    assert_eq!(summary(&at_cap.changes), ["~src/app.ts"]);
    write(dir.path(), "src/app.ts", "x".repeat(33));
    let over = step_as(&mut watcher, &["src/app.ts"], Scan::Paths(1));
    let Change::Modified(Replacement::Entry { entry, .. }) =
        &over.changes.changes()[&key("src/app.ts")]
    else {
        panic!("{over:?}");
    };
    assert!(matches!(
        entry,
        ProjectEntry::Unread {
            reason: UnreadReason::TooLarge,
            ..
        }
    ));
    assert_eq!(over.changes.changes()[&key("src/app.ts")].digest(), None);

    // Entries that capture lists without opening: edits are no change, arrival is.
    write(dir.path(), "README.md", "edited\n");
    write(dir.path(), "notes.txt", "notes\n");
    write(dir.path(), "types.d.ts", "declare const x: number;\n");
    write(dir.path(), "query.sql", "select 1;\n");
    let listed = step_as(
        &mut watcher,
        &["README.md", "notes.txt", "types.d.ts", "query.sql"],
        Scan::Paths(4),
    );
    assert_eq!(
        summary(&listed.changes),
        ["+notes.txt", "+query.sql", "+types.d.ts"]
    );

    // Anything that is not a readable regular file is left to capture, which lists
    // it and never opens it (opening a FIFO would block this test forever).
    let fifo = dir.path().join("pipe.ts");
    let made = Command::new("mkfifo").arg(&fifo).status().unwrap();
    assert!(made.success());
    let pipe = step_as(&mut watcher, &["pipe.ts"], Scan::Full);
    assert_eq!(summary(&pipe.changes), ["+pipe.ts"]);

    write(dir.path(), "locked.ts", "secret\n");
    let locked = dir.path().join("locked.ts");
    let mut permissions = fs::metadata(&locked).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o000);
    fs::set_permissions(&locked, permissions).unwrap();
    if fs::read(&locked).is_err() {
        let unreadable = step_as(&mut watcher, &["locked.ts"], Scan::Full);
        assert_eq!(summary(&unreadable.changes), ["+locked.ts"]);
    }
}

/// The policy file is captured by its own rules, so an event for it becomes a full
/// capture, and its change is reported with the digest of its text.
#[test]
fn a_policy_edit_is_reported() {
    let mut files = FILES.to_vec();
    files.push(("policy.toml", "version = 1\n"));
    let mut rig = Rig::trusted("policy", &files);
    rig.write("policy.toml", "version = 2\n");
    rig.changed("policy.toml");
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(summary(&found.changes), ["~policy.toml"]);
    assert_eq!(
        found.changes.changes()[&key("policy.toml")].digest(),
        Some(ContentDigest::of_bytes(b"version = 2\n"))
    );
    assert_fresh(&rig.watcher);

    fs::remove_file(rig.root().join("policy.toml")).unwrap();
    rig.changed("policy.toml");
    assert_eq!(summary(&rig.reconcile().changes), ["-policy.toml"]);
    assert_fresh(&rig.watcher);

    // It appears again while another path is pending: capture decides, not the look.
    rig.write("policy.toml", "version = 3\n");
    rig.write("src/app.ts", "export const app = 2;\n");
    rig.changed("src/app.ts");
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(summary(&found.changes), ["+policy.toml", "~src/app.ts"]);
    assert_fresh(&rig.watcher);
}

/// An event that spells a path differently from its directory entry. On a
/// case-insensitive filesystem both spellings reach the file; on any filesystem the
/// tracked state must be what a cold capture lists, under the entry's own spelling.
#[test]
fn another_spelling_of_a_path_never_becomes_an_entry() {
    let mut rig = Rig::trusted("spell", &FILES);
    rig.write("src/app.ts", "export const app = 2;\n");
    for rel in ["SRC/app.ts", "src/APP.ts", "Src/Deep/Util.ts", "readme.md"] {
        rig.changed(rel);
    }
    let found = rig.reconcile();
    let wrong = ["SRC/app.ts", "src/APP.ts", "Src/Deep/Util.ts", "readme.md"];
    let insensitive = fs::symlink_metadata(rig.root().join("SRC/app.ts")).is_ok();
    if insensitive {
        // The file that was meant did change, and the rescan found it.
        assert_eq!(found.scan, Scan::Full);
        assert_eq!(summary(&found.changes), ["~src/app.ts"]);
    } else {
        // The names are four files that do not exist. The edit to `src/app.ts` had no
        // event of its own, so it is found by the rescan and not before.
        assert_eq!(found.scan, Scan::Paths(4));
        assert!(found.changes.is_empty());
        assert_eq!(summary(&rig.rescan().changes), ["~src/app.ts"]);
    }
    assert_fresh(&rig.watcher);
    let entries = rig.watcher.snapshot().unwrap().entries();
    for wrong in wrong {
        assert!(!entries.contains_key(&key(wrong)), "{wrong}");
    }
}

/// The link texts a watcher tracks are those git capture reads for the same worktree.
#[test]
fn link_texts_equal_those_of_git_capture() {
    let mut rig = Rig::trusted("gitlinks", &FILES);
    let root = rig.root().to_path_buf();
    symlink("src/app.ts", root.join("link.ts")).unwrap();
    symlink("/nonexistent/target", root.join("dangling")).unwrap();
    symlink("../README.md", root.join("src/up.md")).unwrap();
    for rel in ["link.ts", "dangling", "src/up.md"] {
        rig.changed(rel);
    }
    rig.reconcile();

    let init = Command::new("git")
        .current_dir(&root)
        .args(["-c", "init.defaultBranch=main", "init", "-q"])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", &root)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .expect("the git binary is required by this test and could not be started");
    assert!(init.success());
    let git = veryn_git::project(&root, &policy(), &options()).unwrap();
    assert_eq!(rig.watcher.link_targets(), Some(git.link_targets()));
    assert_eq!(git.link_targets().len(), 3);
    // The new `.git` is an excluded directory, found by a rescan.
    assert_eq!(summary(&rig.rescan().changes), ["+.git"]);
    assert_eq!(rig.watcher.snapshot(), Some(git.snapshot()));
    assert_eq!(rig.watcher.link_targets(), Some(git.link_targets()));
}

/// A symlink has a timestamp too. One retargeted within the racy window is read again
/// without an event, by the look at single paths as by the full capture.
#[test]
fn a_racy_symlink_is_read_again_while_trusted() {
    let mut rig = Rig::cold("racylink", &FILES, WatchLimits::default());
    let root = rig.root().to_path_buf();
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    for (rel, _) in FILES {
        set_mtime(&root.join(rel), old);
    }
    // The link leads nowhere, so a look at it alone is enough each time.
    symlink("gone-0", root.join("link.ts")).unwrap();
    rig.source.push(SourceEvent::Started);
    rig.watcher.poll(&mut rig.source);
    // A scan "one second after" the link was made. Later links are racy all the more.
    let now = mtime(&root.join("link.ts")) + Duration::from_secs(1);
    rig.watcher.reconcile(now).unwrap();
    let pending = |rig: &Rig| -> Vec<String> {
        let paths = rig.watcher.pending().iter();
        paths.map(|p| p.as_str().to_owned()).collect()
    };
    assert_eq!(pending(&rig), ["link.ts"]);

    for target in ["gone-1", "gone-2"] {
        fs::remove_file(root.join("link.ts")).unwrap();
        symlink(target, root.join("link.ts")).unwrap();
        let found = rig.watcher.reconcile(now).unwrap();
        assert_eq!(found.scan, Scan::Full);
        assert_eq!(summary(&found.changes), ["~link.ts"]);
        assert_eq!(
            found.changes.changes()[&key("link.ts")].digest(),
            Some(ContentDigest::of_bytes(target.as_bytes()))
        );
        // Found by a look at one path, and still racy after it.
        assert_eq!(pending(&rig), ["link.ts"]);
    }
}

/// The racy window is inclusive: a file stamped exactly `window` before the scan may
/// still share its tick with a later write.
#[test]
fn the_racy_window_includes_its_boundary() {
    let limits = WatchLimits::default();
    let stamp = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let mut rig = Rig::cold("boundary", &FILES, limits);
    let root = rig.root().to_path_buf();
    for (rel, _) in FILES {
        set_mtime(&root.join(rel), stamp - Duration::from_secs(100));
    }
    set_mtime(&root.join("src/app.ts"), stamp);
    assert_eq!(mtime(&root.join("src/app.ts")), stamp);
    rig.source.push(SourceEvent::Started);
    rig.watcher.poll(&mut rig.source);

    let edge = stamp + limits.racy_window;
    rig.watcher.reconcile(edge).unwrap();
    assert_eq!(rig.watcher.pending().len(), 1);
    // Still on the boundary after a look at the path.
    assert_eq!(rig.watcher.reconcile(edge).unwrap().scan, Scan::Paths(1));
    assert_eq!(rig.watcher.pending().len(), 1);
    // One nanosecond past it the file has settled, for the look and for the capture.
    let past = edge + Duration::from_nanos(1);
    assert_eq!(rig.watcher.reconcile(past).unwrap().scan, Scan::Paths(1));
    assert!(rig.watcher.pending().is_empty());
    rig.watcher.rescan(edge + Duration::from_nanos(1)).unwrap();
    assert!(rig.watcher.pending().is_empty());
}

/// A policy file in a subdirectory: an event for a directory above it is the policy's
/// business, so capture decides. Here the directory is gone and capture fails.
#[test]
fn a_change_above_a_nested_policy_file_is_decided_by_capture() {
    let dir = Dir::new("nestedpolicy");
    let nested = veryn_core::id::RepoPath::new("config/policy.toml").unwrap();
    write(dir.path(), "config/policy.toml", "version = 1\n");
    write(dir.path(), "config/extra.ts", "extra\n");
    write(dir.path(), "src/app.ts", "app\n");
    let mut watcher = Watcher::new(
        dir.path(),
        nested.clone(),
        options(),
        WatchLimits::default(),
    )
    .unwrap();
    let mut source = QueueSource::new(64);
    source.push(SourceEvent::Started);
    watcher.poll(&mut source);
    watcher.reconcile(later()).unwrap();
    let cold = |root: &Path| veryn_store::capture::project(root, &nested, &options());

    // A file beside the policy is an ordinary path.
    write(dir.path(), "config/extra.ts", "more\n");
    source.push(SourceEvent::Changed("config/extra.ts".into()));
    watcher.poll(&mut source);
    let found = watcher.reconcile(later()).unwrap();
    assert_eq!(found.scan, Scan::Paths(1));
    assert_eq!(summary(&found.changes), ["~config/extra.ts"]);
    assert_eq!(watcher.snapshot(), Some(&cold(dir.path()).unwrap()));

    fs::remove_dir_all(dir.path().join("config")).unwrap();
    source.push(SourceEvent::Changed("config".into()));
    watcher.poll(&mut source);
    let error = watcher.reconcile(later()).unwrap_err();
    assert_eq!(Err(error), cold(dir.path()).map(|_| ()));
    assert_ne!(watcher.reliability(), Reliability::Trusted);

    // Back again: the policy and its neighbour return together.
    write(dir.path(), "config/policy.toml", "version = 2\n");
    let found = watcher.reconcile(later()).unwrap();
    assert_eq!(
        summary(&found.changes),
        ["-config/extra.ts", "~config/policy.toml"]
    );
    assert_eq!(watcher.snapshot(), Some(&cold(dir.path()).unwrap()));
}

/// Capture finds the policy file by resolving its path, which on a case-insensitive
/// filesystem matches an entry spelled differently. An event under the entry's own
/// spelling must not list the policy file as an ordinary entry.
#[test]
fn a_policy_file_under_another_spelling_is_never_listed_as_an_entry() {
    let dir = Dir::new("policyspelling");
    write(dir.path(), "policy.toml", "version = 1\n");
    write(dir.path(), "src/app.ts", "app\n");
    if fs::symlink_metadata(dir.path().join("Policy.toml")).is_err() {
        eprintln!(
            "SKIPPED a_policy_file_under_another_spelling_is_never_listed_as_an_entry: \
             the filesystem is case-sensitive"
        );
        return;
    }
    let requested = veryn_core::id::RepoPath::new("Policy.toml").unwrap();
    let cold = || veryn_store::capture::project(dir.path(), &requested, &options()).unwrap();
    let mut watcher = Watcher::new(
        dir.path(),
        requested.clone(),
        options(),
        WatchLimits::default(),
    )
    .unwrap();
    let mut source = QueueSource::new(64);
    source.push(SourceEvent::Started);
    watcher.poll(&mut source);
    watcher.reconcile(later()).unwrap();
    assert!(watcher.snapshot().unwrap().policy().is_some());

    write(dir.path(), "policy.toml", "version = 2\n");
    source.push(SourceEvent::Changed("policy.toml".into()));
    watcher.poll(&mut source);
    let found = watcher.reconcile(later()).unwrap();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(summary(&found.changes), ["~Policy.toml"]);
    assert_eq!(watcher.snapshot(), Some(&cold()));
    assert!(
        !watcher
            .snapshot()
            .unwrap()
            .entries()
            .contains_key(&key("policy.toml"))
    );
}

/// A file became a directory and the only event is for a file inside it. The look
/// finds a tracked file where it needs a directory, so the subtree is unknown.
#[test]
fn an_entry_below_a_tracked_file_becomes_a_full_capture() {
    let mut files = FILES.to_vec();
    files.push(("a", "a file\n"));
    let mut rig = Rig::trusted("above", &files);
    fs::remove_file(rig.root().join("a")).unwrap();
    rig.write("a/b.ts", "b\n");
    rig.write("a/c.ts", "c\n");
    rig.changed("a/b.ts");
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(summary(&found.changes), ["-a", "+a/b.ts", "+a/c.ts"]);
    assert_fresh(&rig.watcher);

    // The same below a tracked excluded directory that became an ordinary one is not
    // possible: its name keeps it excluded. Below a tracked symlink it is.
    fs::remove_dir_all(rig.root().join("a")).unwrap();
    symlink("src", rig.root().join("a")).unwrap();
    rig.changed("a");
    assert_eq!(
        summary(&rig.reconcile().changes),
        ["+a", "-a/b.ts", "-a/c.ts"]
    );
    fs::remove_file(rig.root().join("a")).unwrap();
    rig.write("a/d.ts", "d\n");
    rig.changed("a/d.ts");
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(summary(&found.changes), ["-a", "+a/d.ts"]);
    assert_fresh(&rig.watcher);
}
