//! Agent path hints: advice that can add work and nothing else.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use veryn_core::id::{ContentDigest, RepoPathError};
use veryn_git::watch::{
    DegradedReason, MAX_PATH_BYTES, PathRejected, Reliability, Scan, SourceEvent, UnknownReason,
    WatchLimits,
};

use crate::support::{Rig, assert_fresh, key, summary};

const FILES: [(&str, &str); 3] = [
    ("src/app.ts", "export const app = 1;\n"),
    ("src/lib.py", "lib = 1\n"),
    ("node_modules/pkg/index.ts", "pkg\n"),
];

/// The source lost the event, but the agent that made the edit says where it was.
#[test]
fn a_hint_for_a_changed_file_with_no_event_is_picked_up() {
    let mut rig = Rig::trusted("hint", &FILES);
    rig.write("src/app.ts", "export const app = 2;\n");
    rig.write("src/new.py", "new = 1\n");
    fs::remove_file(rig.root().join("src/lib.py")).unwrap();
    assert!(rig.reconcile().changes.is_empty());

    // Relative, absolute, and repeated.
    rig.watcher.hint(Path::new("src/app.ts")).unwrap();
    rig.watcher.hint(&rig.root().join("src/new.py")).unwrap();
    rig.watcher.hint(Path::new("src/lib.py")).unwrap();
    rig.watcher.hint(Path::new("src/app.ts")).unwrap();
    assert_eq!(rig.watcher.pending().len(), 3);
    assert_eq!(rig.watcher.reliability(), Reliability::Trusted);
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Paths(3));
    assert_eq!(
        summary(&found.changes),
        ["~src/app.ts", "-src/lib.py", "+src/new.py"]
    );
    assert_eq!(
        found.changes.changes()[&key("src/app.ts")].digest(),
        Some(ContentDigest::of_bytes(b"export const app = 2;\n"))
    );
    assert_fresh(&rig.watcher);
}

#[test]
fn a_hint_for_an_unchanged_file_yields_nothing() {
    let mut rig = Rig::trusted("hintsame", &FILES);
    rig.watcher.hint(Path::new("src/app.ts")).unwrap();
    rig.watcher.hint(Path::new("src/never/existed.ts")).unwrap();
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Paths(2));
    assert!(found.changes.is_empty());
    assert_eq!(found.reliability, Reliability::Trusted);
    assert!(rig.watcher.pending().is_empty());
    assert_fresh(&rig.watcher);
}

/// A hint can only add a path to look at. It cannot take one away, cannot vouch for a
/// file, and cannot raise the reliability.
#[test]
fn a_hint_never_marks_anything_clean() {
    let mut rig = Rig::trusted("hintclean", &FILES);
    rig.write("src/app.ts", "export const app = 2;\n");
    rig.changed("src/app.ts");
    rig.watcher.poll(&mut rig.source);
    // Hints for the same path and for others leave the pending path in place.
    rig.watcher.hint(Path::new("src/app.ts")).unwrap();
    rig.watcher.hint(Path::new("src/lib.py")).unwrap();
    assert!(
        rig.watcher
            .pending()
            .iter()
            .any(|p| p.as_str() == "src/app.ts")
    );
    assert_eq!(summary(&rig.reconcile().changes), ["~src/app.ts"]);

    // While degraded, a hint changes nothing: the next reconcile is still a full one.
    rig.write("src/lib.py", "lib = 2\n");
    rig.source.push(SourceEvent::Overflow);
    rig.watcher.poll(&mut rig.source);
    let degraded = Reliability::Degraded(DegradedReason::Overflow);
    rig.watcher.hint(Path::new("src/app.ts")).unwrap();
    assert_eq!(rig.watcher.reliability(), degraded);
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(summary(&found.changes), ["~src/lib.py"]);

    // Nor does a hint stand in for a source that failed.
    rig.source.push(SourceEvent::Failed);
    rig.watcher.poll(&mut rig.source);
    rig.watcher.hint(Path::new("src/app.ts")).unwrap();
    let failed = Reliability::Unknown(UnknownReason::SourceFailed);
    assert_eq!(rig.watcher.reliability(), failed);
    assert_eq!(rig.reconcile().scan, Scan::Full);
    assert_eq!(rig.watcher.reliability(), failed);
}

/// Hints come from outside and may be anything. A bad one is refused by its text,
/// touches nothing on disk, and leaves the watcher as it was.
#[test]
fn hostile_hints_are_refused_and_change_nothing() {
    let mut rig = Rig::trusted("hostile", &FILES);
    let root = rig.root().to_path_buf();
    // A file outside the root that a followed `..` would reach.
    let outside = root.with_file_name(format!(
        "{}-outside.ts",
        root.file_name().unwrap().to_str().unwrap()
    ));
    fs::write(&outside, "outside\n").unwrap();
    let outside_name = outside.file_name().unwrap().to_str().unwrap().to_owned();

    let not = PathRejected::NotARepoPath;
    let cases: Vec<(PathBuf, PathRejected)> = vec![
        (PathBuf::from(".."), not(RepoPathError::DotDotSegment)),
        (
            PathBuf::from(format!("../{outside_name}")),
            not(RepoPathError::DotDotSegment),
        ),
        (
            PathBuf::from("src/../../etc/passwd"),
            not(RepoPathError::DotDotSegment),
        ),
        (
            root.join("src/../..").join(&outside_name),
            not(RepoPathError::DotDotSegment),
        ),
        (
            PathBuf::from("./src/app.ts"),
            not(RepoPathError::DotSegment),
        ),
        (
            PathBuf::from("src//app.ts"),
            not(RepoPathError::EmptySegment),
        ),
        (
            PathBuf::from("src/app.ts/"),
            not(RepoPathError::EmptySegment),
        ),
        (PathBuf::from(""), not(RepoPathError::Empty)),
        (root.clone(), not(RepoPathError::Empty)),
        (PathBuf::from("src\\app.ts"), not(RepoPathError::Backslash)),
        (PathBuf::from("..\\..\\x.ts"), not(RepoPathError::Backslash)),
        (
            PathBuf::from(OsStr::from_bytes(b"src/\xff\xfe.ts")),
            not(RepoPathError::NonUtf8),
        ),
        (
            root.join(OsStr::from_bytes(b"\xc3\x28")),
            not(RepoPathError::NonUtf8),
        ),
        (PathBuf::from("/etc/passwd"), PathRejected::OutsideRoot),
        (outside.clone(), PathRejected::OutsideRoot),
        (PathBuf::from("/"), PathRejected::OutsideRoot),
        (
            PathBuf::from("x".repeat(MAX_PATH_BYTES + 1)),
            PathRejected::TooLong,
        ),
        (
            PathBuf::from("../".repeat(1_000_000)),
            PathRejected::TooLong,
        ),
    ];
    for (path, expected) in cases {
        let shown = path.to_string_lossy().chars().take(60).collect::<String>();
        assert_eq!(rig.watcher.hint(&path), Err(expected), "{shown}");
        assert_eq!(rig.watcher.reliability(), Reliability::Trusted, "{shown}");
        assert!(rig.watcher.pending().is_empty(), "{shown}");
    }
    let quiet = rig.reconcile();
    assert_eq!(quiet.scan, Scan::Paths(0));
    assert!(quiet.changes.is_empty());

    // The longest path that is allowed is taken, and names nothing.
    let longest = "x".repeat(MAX_PATH_BYTES);
    rig.watcher.hint(Path::new(&longest)).unwrap();
    // Below an excluded directory: accepted, and ignored.
    rig.watcher
        .hint(Path::new("node_modules/pkg/index.ts"))
        .unwrap();
    rig.watcher.hint(Path::new(".git/config")).unwrap();
    assert_eq!(rig.watcher.pending().len(), 1);
    let found = rig.reconcile();
    assert!(found.changes.is_empty());
    assert_fresh(&rig.watcher);

    // A hint through a symlink that leaves the root: nothing outside is read or
    // listed. The symlink is an entry; what is behind it is not.
    symlink(root.parent().unwrap(), root.join("up")).unwrap();
    rig.changed("up");
    assert_eq!(summary(&rig.reconcile().changes), ["+up"]);
    rig.watcher
        .hint(&Path::new("up").join(&outside_name))
        .unwrap();
    let found = rig.reconcile();
    assert!(found.changes.is_empty());
    assert_eq!(found.reliability, Reliability::Trusted);
    assert_fresh(&rig.watcher);
    fs::remove_file(&outside).unwrap();
}

/// A flood of hints costs one full rescan, not memory.
#[test]
fn too_many_hints_degrade_instead_of_growing() {
    let limits = WatchLimits {
        max_pending_paths: 8,
        ..WatchLimits::default()
    };
    let mut rig = Rig::cold("hintcap", &FILES, limits);
    rig.source.push(SourceEvent::Started);
    rig.reconcile();
    rig.write("src/app.ts", "export const app = 2;\n");
    for n in 0..10_000 {
        rig.watcher
            .hint(Path::new(&format!("flood/{n}.ts")))
            .unwrap();
        assert!(rig.watcher.pending().len() <= 8);
    }
    assert_eq!(
        rig.watcher.reliability(),
        Reliability::Degraded(DegradedReason::TooManyPaths)
    );
    assert!(rig.watcher.pending().is_empty());
    let found = rig.reconcile();
    assert_eq!(found.scan, Scan::Full);
    assert_eq!(summary(&found.changes), ["~src/app.ts"]);
    assert_eq!(found.reliability, Reliability::Trusted);
}
