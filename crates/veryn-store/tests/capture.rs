//! Filesystem tests for snapshot capture (IMPLEMENTATION_PLAN.md §10 A2).
//!
//! Each test builds its fixture in a fresh directory under `CARGO_TARGET_TMPDIR`, inside
//! the gitignored `target/`. Tests never delete anything; `cargo clean` removes the
//! fixtures. A file whose mode a test changes is restored before the test ends.
//! Deleting a file is emulated by renaming it out of the capture root.
#![cfg(unix)]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};

use veryn_core::id::{ContentDigest, RepoPath};
use veryn_core::snapshot::{CapturedPath, Language, ReadErrorKind, SkipReason, Snapshot};
use veryn_store::capture::{
    self, CaptureError, CaptureOptions, DEFAULT_MAX_FILE_BYTES, PolicyError,
};

/// A new, empty directory that no earlier run can have used.
fn fresh_dir(label: &str) -> PathBuf {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join("a2");
    fs::create_dir_all(&base).unwrap();
    let mut n = 0_u32;
    loop {
        let dir = base.join(format!("{label}-{}-{n}", std::process::id()));
        match fs::create_dir(&dir) {
            Ok(()) => return dir,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => panic!("cannot create {}: {e}", dir.display()),
        }
    }
}

fn write(root: &Path, rel: &str, contents: impl AsRef<[u8]>) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

fn repo_path(text: &str) -> RepoPath {
    RepoPath::new(text).unwrap()
}

fn key(bytes: &[u8]) -> CapturedPath {
    CapturedPath::from_bytes(bytes)
}

fn policy_path() -> RepoPath {
    repo_path("policy.toml")
}

fn ts_options() -> CaptureOptions {
    CaptureOptions::with_analyzed([("ts", Language::TypeScript)])
}

fn capture(root: &Path) -> Snapshot {
    capture::from_dir(root, &policy_path(), &ts_options()).unwrap()
}

/// Restores a file's mode when dropped, even if the test fails first.
struct ModeGuard {
    path: PathBuf,
    mode: u32,
}

impl ModeGuard {
    fn set(path: PathBuf, mode: u32) -> Self {
        let old = fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        Self { path, mode: old }
    }
}

impl Drop for ModeGuard {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(self.mode));
    }
}

/// The analyzed files of [`standard_tree`] and their contents.
const STANDARD_FILES: [(&str, &str); 6] = [
    ("lib/x.ts", "export const x = 1;\n"),
    ("lib/y.ts", "export const y = 2;\n"),
    ("lib/z.ts", "export const z = 3;\n"),
    ("src/a.ts", "export const a = \"\u{e9}\";\n"),
    ("src/b.ts", "export const b = 2;\n"),
    ("src/c.ts", ""),
];

fn standard_tree(root: &Path) {
    write(root, "policy.toml", "abc");
    for (path, text) in STANDARD_FILES {
        write(root, path, text);
    }
    write(root, "src/types.d.ts", "declare const t: number;\n");
    write(root, "docs/notes.py", "x = 1\n");
    write(root, "README.md", "readme\n");
    write(root, "node_modules/pkg/index.ts", "export {};\n");
}

/// Same order of visits for the same seed (IMPLEMENTATION_PLAN.md §1.4 rule 5: no `rand`).
struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = (self.next() % (i as u64 + 1)) as usize;
            items.swap(i, j);
        }
    }
}

#[test]
fn same_tree_captured_twice_gives_the_same_snapshot() {
    let root = fresh_dir("twice");
    standard_tree(&root);
    let first = capture(&root);
    let second = capture(&root);
    assert_eq!(first, second);

    let files: Vec<&str> = first.files().keys().map(RepoPath::as_str).collect();
    let expected: Vec<&str> = STANDARD_FILES.iter().map(|(path, _)| *path).collect();
    assert_eq!(files, expected);
    for (path, text) in STANDARD_FILES {
        let entry = &first.files()[&repo_path(path)];
        assert_eq!(&**entry.text(), text);
        assert_eq!(entry.language(), Language::TypeScript);
        assert_eq!(*entry.digest(), ContentDigest::of_bytes(text.as_bytes()));
    }
    assert_eq!(
        first.skipped(),
        &BTreeMap::from([
            (key(b"docs/notes.py"), SkipReason::UnsupportedLanguage),
            (key(b"src/types.d.ts"), SkipReason::DeclarationFile),
        ])
    );
    assert_eq!(
        first.excluded_dirs(),
        &BTreeSet::from([key(b"node_modules")])
    );
    assert_eq!(first.policy().path(), &policy_path());
    assert_eq!(&**first.policy().text(), "abc");
}

#[test]
fn snapshot_does_not_depend_on_enumeration_order() {
    let root = fresh_dir("order");
    standard_tree(&root);
    let sorted = capture(&root);
    let mut visit_orders = BTreeSet::new();
    for seed in 1..=8_u64 {
        let mut rng = SplitMix64(seed);
        let mut visited: Vec<Vec<u8>> = Vec::new();
        let shuffled = capture::from_dir_ordered(
            &root,
            &policy_path(),
            &ts_options(),
            &mut |names: &mut Vec<OsString>| {
                rng.shuffle(names);
                visited.extend(names.iter().map(|name| name.as_encoded_bytes().to_vec()));
            },
        )
        .unwrap();
        assert_eq!(shuffled, sorted, "seed {seed}");
        visit_orders.insert(visited);
    }
    assert!(
        visit_orders.len() >= 2,
        "every seed visited the entries in the same order, so the test proved nothing"
    );
}

#[test]
fn same_tree_at_two_locations_gives_the_same_digest() {
    let first = fresh_dir("location-a");
    let second = fresh_dir("location-b");
    standard_tree(&first);
    standard_tree(&second);
    assert_eq!(capture(&first).digest(), capture(&second).digest());
}

#[test]
fn root_reached_through_a_symlink_gives_the_same_digest() {
    let root = fresh_dir("real-root");
    standard_tree(&root);
    let links = fresh_dir("root-link");
    let link = links.join("root");
    symlink(&root, &link).unwrap();
    assert_eq!(capture(&link), capture(&root));
}

#[test]
fn snapshot_keeps_its_contents_after_the_tree_changes() {
    let root = fresh_dir("edits");
    standard_tree(&root);
    let snapshot = capture(&root);
    let digest = *snapshot.digest();

    let elsewhere = fresh_dir("edits-moved-out");
    write(&root, "src/a.ts", "changed");
    fs::rename(root.join("src/b.ts"), elsewhere.join("b.ts")).unwrap();
    write(&root, "src/new.ts", "new");

    assert_eq!(*snapshot.digest(), digest);
    assert_eq!(
        &**snapshot.files()[&repo_path("src/a.ts")].text(),
        STANDARD_FILES[3].1
    );
    assert!(snapshot.files().contains_key(&repo_path("src/b.ts")));
    assert!(!snapshot.files().contains_key(&repo_path("src/new.ts")));

    let fresh = capture(&root);
    assert_ne!(*fresh.digest(), digest);
    assert_eq!(&**fresh.files()[&repo_path("src/a.ts")].text(), "changed");
    assert!(!fresh.files().contains_key(&repo_path("src/b.ts")));
    assert!(fresh.files().contains_key(&repo_path("src/new.ts")));
}

#[test]
fn every_captured_byte_is_readable_after_the_root_moves_away() {
    let parent = fresh_dir("moving-root");
    let root = parent.join("root");
    fs::create_dir(&root).unwrap();
    standard_tree(&root);
    let snapshot = capture(&root);

    fs::rename(&root, parent.join("root-moved")).unwrap();
    assert_eq!(
        fs::symlink_metadata(&root).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    for (path, text) in STANDARD_FILES {
        assert_eq!(&**snapshot.files()[&repo_path(path)].text(), text);
    }
    assert_eq!(&**snapshot.policy().text(), "abc");
}

#[test]
fn symlinks_are_listed_and_never_followed() {
    let root = fresh_dir("symlinks");
    standard_tree(&root);
    symlink("/etc", root.join("etc_link")).unwrap();
    symlink("src/a.ts", root.join("alias.ts")).unwrap();
    symlink("README.md", root.join("notes")).unwrap();
    symlink("src", root.join("src_link")).unwrap();
    let snapshot = capture(&root);

    for link in [&b"etc_link"[..], b"alias.ts", b"notes", b"src_link"] {
        assert_eq!(
            snapshot.skipped().get(&key(link)),
            Some(&SkipReason::Symlink),
            "{:?}",
            key(link)
        );
    }
    let listed = snapshot
        .files()
        .keys()
        .map(RepoPath::as_str)
        .chain(snapshot.skipped().keys().map(CapturedPath::as_str));
    for path in listed {
        assert!(
            !path.starts_with("etc_link/") && !path.starts_with("src_link/"),
            "followed a symlink to {path}"
        );
    }
}

#[test]
fn backslash_paths_are_unportable_and_only_relevant_ones_are_listed() {
    let root = fresh_dir("backslash");
    write(&root, "policy.toml", "abc");
    write(&root, "a\\b.ts", "x");
    write(&root, "dir\\x/inner.ts", "x");
    write(&root, "dir\\x/README.md", "x");
    write(&root, "dir\\x/node_modules/m.ts", "x");
    let snapshot = capture(&root);

    assert!(snapshot.files().is_empty());
    assert_eq!(
        snapshot.skipped(),
        &BTreeMap::from([
            (key(b"a\\b.ts"), SkipReason::UnportablePath),
            (key(b"dir\\x/inner.ts"), SkipReason::UnportablePath),
        ])
    );
    assert_eq!(
        snapshot.skipped().keys().next().unwrap().as_str(),
        "a\\\\b.ts"
    );
    assert_eq!(
        snapshot.excluded_dirs(),
        &BTreeSet::from([key(b"dir\\x/node_modules")])
    );
}

#[test]
fn size_cap_is_inclusive() {
    let root = fresh_dir("size-cap");
    write(&root, "policy.toml", "abc");
    let exact = fs::File::create(root.join("exact.ts")).unwrap();
    exact.set_len(DEFAULT_MAX_FILE_BYTES).unwrap();
    let over = fs::File::create(root.join("over.ts")).unwrap();
    over.set_len(DEFAULT_MAX_FILE_BYTES + 1).unwrap();
    let snapshot = capture(&root);
    assert_eq!(
        snapshot.files()[&repo_path("exact.ts")].len(),
        DEFAULT_MAX_FILE_BYTES
    );
    assert_eq!(
        snapshot.skipped(),
        &BTreeMap::from([(key(b"over.ts"), SkipReason::TooLarge)])
    );

    let small = fresh_dir("size-cap-small");
    write(&small, "policy.toml", "abc");
    write(&small, "four.ts", "abcd");
    write(&small, "five.ts", "abcde");
    let options = CaptureOptions {
        max_file_bytes: 4,
        ..ts_options()
    };
    let snapshot = capture::from_dir(&small, &policy_path(), &options).unwrap();
    assert_eq!(&**snapshot.files()[&repo_path("four.ts")].text(), "abcd");
    assert_eq!(
        snapshot.skipped(),
        &BTreeMap::from([(key(b"five.ts"), SkipReason::TooLarge)])
    );
}

#[test]
fn invalid_utf8_contents_are_skipped_and_a_bom_is_kept() {
    let root = fresh_dir("utf8");
    write(&root, "policy.toml", "abc");
    write(&root, "bad.ts", [0xff, 0xfe, b'a']);
    write(&root, "bom.ts", "\u{feff}export {};\n");
    let snapshot = capture(&root);
    assert_eq!(
        snapshot.skipped(),
        &BTreeMap::from([(key(b"bad.ts"), SkipReason::NonUtf8)])
    );
    assert_eq!(
        &**snapshot.files()[&repo_path("bom.ts")].text(),
        "\u{feff}export {};\n"
    );
}

/// Entries that must not be read sit at mode 000, so reading one would show up as a
/// `ReadError`. The analyzed `src/locked.ts` shows that a read there does fail.
#[test]
fn entries_that_are_not_analyzed_are_never_opened() {
    let root = fresh_dir("unread");
    write(&root, "policy.toml", "abc");
    let locked = [
        "node_modules/pkg/index.ts",
        "src/node_modules/inner.ts",
        "README.md",
        "docs/notes.py",
        "ui/view.vue",
        "src/types.d.ts",
        "src/locked.ts",
    ];
    for path in locked {
        write(&root, path, "x");
    }
    write(&root, "src/open.ts", "x");
    let _guards: Vec<ModeGuard> = locked
        .iter()
        .map(|path| ModeGuard::set(root.join(path), 0o000))
        .collect();
    let snapshot = capture(&root);

    assert_eq!(
        snapshot
            .files()
            .keys()
            .map(RepoPath::as_str)
            .collect::<Vec<_>>(),
        ["src/open.ts"]
    );
    assert_eq!(
        snapshot.skipped(),
        &BTreeMap::from([
            (key(b"docs/notes.py"), SkipReason::UnsupportedLanguage),
            (
                key(b"src/locked.ts"),
                SkipReason::ReadError(ReadErrorKind::PermissionDenied)
            ),
            (key(b"src/types.d.ts"), SkipReason::DeclarationFile),
            (key(b"ui/view.vue"), SkipReason::UnsupportedLanguage),
        ])
    );
    assert_eq!(
        snapshot.excluded_dirs(),
        &BTreeSet::from([key(b"node_modules"), key(b"src/node_modules")])
    );
}

#[test]
fn irrelevant_files_do_not_change_the_digest() {
    let root = fresh_dir("irrelevant");
    standard_tree(&root);
    let before = capture(&root);
    write(&root, "README.md", "edited\n");
    write(&root, "FIXTURE.md", "intent\n");
    write(&root, "expected.json", "{}\n");
    write(&root, "src/data.json", "[]\n");
    write(&root, "node_modules/pkg/new.ts", "export {};\n");
    assert_eq!(capture(&root), before);
}

#[test]
fn a_socket_with_an_analyzed_extension_is_not_opened() {
    let root = fresh_dir("sock");
    write(&root, "policy.toml", "abc");
    let _analyzed = UnixListener::bind(root.join("s.ts")).unwrap();
    let _irrelevant = UnixListener::bind(root.join("s.sock")).unwrap();
    let snapshot = capture(&root);
    assert_eq!(
        snapshot.skipped(),
        &BTreeMap::from([(
            key(b"s.ts"),
            SkipReason::ReadError(ReadErrorKind::NotRegularFile)
        )])
    );
}

/// A directory replaced by a symlink to outside the root after it was listed as a
/// directory, but before it is entered, aborts the capture.
#[test]
fn a_directory_swapped_for_an_outside_symlink_mid_walk_is_rejected() {
    let parent = fresh_dir("swap");
    let root = parent.join("root");
    write(&root, "policy.toml", "abc");
    write(&root, "a/trigger.ts", "x");
    write(&root, "b/x.ts", "x");
    write(&parent, "outside/evil.ts", "x");
    let mut swapped = false;
    let result = capture::from_dir_ordered(
        &root,
        &policy_path(),
        &ts_options(),
        &mut |names: &mut Vec<OsString>| {
            names.sort();
            if names.iter().any(|name| name.to_str() == Some("trigger.ts")) {
                fs::rename(root.join("b"), parent.join("b-aside")).unwrap();
                symlink(parent.join("outside"), root.join("b")).unwrap();
                swapped = true;
            }
        },
    );
    assert!(swapped);
    assert_eq!(result, Err(CaptureError::OutsideRoot { path: key(b"b") }));
}

#[test]
fn policy_is_captured_with_its_raw_digest_and_not_listed() {
    let root = fresh_dir("policy-ok");
    write(&root, "cfg/policy.toml", "abc");
    write(&root, "src/a.ts", "x");
    let policy = repo_path("cfg/policy.toml");
    let snapshot = capture::from_dir(&root, &policy, &ts_options()).unwrap();
    assert_eq!(snapshot.policy().path(), &policy);
    assert_eq!(&**snapshot.policy().text(), "abc");
    assert_eq!(
        *snapshot.policy().raw_digest(),
        ContentDigest::of_bytes(b"abc")
    );
    assert_eq!(
        snapshot
            .files()
            .keys()
            .map(RepoPath::as_str)
            .collect::<Vec<_>>(),
        ["src/a.ts"]
    );
    assert!(snapshot.skipped().is_empty());
}

#[test]
fn policy_path_problems_are_errors() {
    type Setup = fn(&Path);
    let cases: [(&str, Setup, &str, CaptureError); 7] = [
        (
            "missing",
            |_| {},
            "policy.toml",
            PolicyError::Missing.into(),
        ),
        (
            "dir-link",
            |root| {
                write(root, "real/policy.toml", "abc");
                symlink("real", root.join("cfg")).unwrap();
            },
            "cfg/policy.toml",
            PolicyError::Symlink { at: key(b"cfg") }.into(),
        ),
        (
            "file-link",
            |root| {
                write(root, "real.toml", "abc");
                symlink("real.toml", root.join("policy.toml")).unwrap();
            },
            "policy.toml",
            PolicyError::Symlink {
                at: key(b"policy.toml"),
            }
            .into(),
        ),
        (
            "is-dir",
            |root| fs::create_dir(root.join("policy.toml")).unwrap(),
            "policy.toml",
            PolicyError::NotRegularFile.into(),
        ),
        (
            "file-parent",
            |root| write(root, "README.md", "x"),
            "README.md/policy.toml",
            PolicyError::NotADirectory {
                at: key(b"README.md"),
            }
            .into(),
        ),
        (
            "non-utf8",
            |root| write(root, "policy.toml", [0xff]),
            "policy.toml",
            PolicyError::NonUtf8.into(),
        ),
        (
            "too-large",
            |root| {
                let file = fs::File::create(root.join("policy.toml")).unwrap();
                file.set_len(DEFAULT_MAX_FILE_BYTES + 1).unwrap();
            },
            "policy.toml",
            PolicyError::TooLarge.into(),
        ),
    ];
    for (label, setup, policy, expected) in cases {
        let root = fresh_dir(&format!("policy-{label}"));
        setup(&root);
        let result = capture::from_dir(&root, &repo_path(policy), &ts_options());
        assert_eq!(result, Err(expected), "{label}");
    }
}

#[test]
fn root_problems_are_errors() {
    let parent = fresh_dir("bad-root");
    let missing = capture::from_dir(&parent.join("missing"), &policy_path(), &ts_options());
    assert_eq!(missing, Err(CaptureError::Root(io::ErrorKind::NotFound)));

    write(&parent, "file", "x");
    let file = capture::from_dir(&parent.join("file"), &policy_path(), &ts_options());
    assert_eq!(file, Err(CaptureError::RootNotDirectory));
}
