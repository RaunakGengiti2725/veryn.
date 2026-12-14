//! Hostile-input and concurrency tests for the record store: damaged files, hostile
//! paths in the store directory, racing writers and readers, and random mutations.
//!
//! Each test works in its own new directory under the system temp directory and
//! removes it when done.
//!
//! The whole file is Unix-only because most fixtures need symlinks, sockets, FIFOs, or
//! file modes, and the shared helpers use them. The damage and concurrency cases here
//! are portable in themselves; the portable store behavior is covered without this
//! gate in `record_store.rs` and `record_envelope.rs`.
#![cfg(unix)]

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use proptest::prelude::*;
use proptest::test_runner::RngSeed;
use veryn_core::id::ContentDigest;
use veryn_store::record::{AnalyzerVersion, InvalidReason, Lookup, Store, StoreError, encode};

/// A new, empty directory, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let mut n = 0_u32;
        loop {
            let name = format!("veryn-record-{label}-{}-{n}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            match fs::create_dir(&dir) {
                Ok(()) => return Self(dir),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => panic!("cannot create {}: {e}", dir.display()),
            }
        }
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Sets a path's mode for the life of the guard, then restores it so the test
/// directory can be removed.
struct ModeGuard(PathBuf, u32);

impl ModeGuard {
    fn set(path: &Path, new_mode: u32) -> Self {
        let old = fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777;
        fs::set_permissions(path, fs::Permissions::from_mode(new_mode)).unwrap();
        Self(path.to_path_buf(), old)
    }
}

impl Drop for ModeGuard {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(self.1));
    }
}

fn version() -> AnalyzerVersion {
    AnalyzerVersion::new(b"veryn test 1").unwrap()
}

/// Opens a store on another thread and fails, instead of hanging the test binary, if
/// the open blocks (which a broken store lock would cause).
fn try_open(root: &Path, version: AnalyzerVersion) -> Result<Store, StoreError> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let root = root.to_path_buf();
    std::thread::spawn(move || {
        let _ = sender.send(Store::open(&root, version));
    });
    receiver
        .recv_timeout(std::time::Duration::from_secs(60))
        .expect("Store::open blocked for 60 seconds")
}

fn open(root: &Path) -> Store {
    try_open(root, version()).unwrap()
}

fn key(text: &str) -> ContentDigest {
    ContentDigest::of_bytes(text.as_bytes())
}

/// How many entries are in the store's temp directory.
fn temp_file_count(root: &Path) -> usize {
    fs::read_dir(root.join("tmp")).unwrap().count()
}

fn is_invalid(lookup: &Lookup) -> bool {
    matches!(lookup, Lookup::Invalid(_))
}

/// Checks that the store can replace whatever is at `key` and then reads it back.
fn assert_rebuilds(store: &Store, key: &ContentDigest) {
    assert_eq!(
        store.get_or_rebuild(key, || b"rebuilt".to_vec()),
        (b"rebuilt".to_vec(), Ok(()))
    );
    assert_eq!(store.get(key), Lookup::Hit(b"rebuilt".to_vec()));
}

#[test]
fn every_truncation_of_a_record_file_is_invalid() {
    let dir = TempDir::new("truncate");
    let store = open(dir.path());
    store.put(&key("k"), b"tiny").unwrap();
    let path = store.record_path(&key("k"));
    let full = fs::read(&path).unwrap();
    for len in 0..full.len() {
        fs::write(&path, &full[..len]).unwrap();
        assert!(is_invalid(&store.get(&key("k"))), "prefix of {len} bytes");
    }
    fs::write(&path, &full).unwrap();
    assert_eq!(store.get(&key("k")), Lookup::Hit(b"tiny".to_vec()));
}

#[test]
fn trailing_garbage_on_a_record_file_is_invalid() {
    let dir = TempDir::new("trailing");
    let store = open(dir.path());
    store.put(&key("k"), b"tiny").unwrap();
    let path = store.record_path(&key("k"));
    let mut bytes = fs::read(&path).unwrap();
    bytes.extend_from_slice(b"\0");
    fs::write(&path, &bytes).unwrap();
    assert_eq!(
        store.get(&key("k")),
        Lookup::Invalid(InvalidReason::LengthMismatch {
            declared: 4,
            actual: 5
        })
    );
    assert_rebuilds(&store, &key("k"));
}

#[test]
fn every_single_bit_flip_in_a_record_file_is_invalid() {
    let dir = TempDir::new("bitflip");
    let store = open(dir.path());
    store.put(&key("k"), b"tiny").unwrap();
    let path = store.record_path(&key("k"));
    let full = fs::read(&path).unwrap();
    for at in 0..full.len() {
        for bit in 0..8 {
            let mut bytes = full.clone();
            bytes[at] ^= 1 << bit;
            fs::write(&path, &bytes).unwrap();
            assert!(is_invalid(&store.get(&key("k"))), "byte {at} bit {bit}");
        }
    }
    assert_rebuilds(&store, &key("k"));
}

#[test]
fn wrong_magic_and_empty_files_are_invalid() {
    let dir = TempDir::new("magic");
    let store = open(dir.path());
    store.put(&key("k"), b"tiny").unwrap();
    let path = store.record_path(&key("k"));

    let mut bytes = fs::read(&path).unwrap();
    bytes[..8].copy_from_slice(b"NOTVERYN");
    fs::write(&path, &bytes).unwrap();
    assert_eq!(
        store.get(&key("k")),
        Lookup::Invalid(InvalidReason::WrongMagic)
    );

    fs::write(&path, b"").unwrap();
    assert_eq!(
        store.get(&key("k")),
        Lookup::Invalid(InvalidReason::TruncatedHeader)
    );
    assert_rebuilds(&store, &key("k"));
}

#[test]
fn a_valid_record_moved_to_another_keys_path_is_invalid() {
    let dir = TempDir::new("moved");
    let store = open(dir.path());
    store.put(&key("a"), b"belongs to a").unwrap();
    let target = store.record_path(&key("b"));
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::copy(store.record_path(&key("a")), &target).unwrap();
    assert_eq!(
        store.get(&key("b")),
        Lookup::Invalid(InvalidReason::KeyMismatch)
    );
    assert_rebuilds(&store, &key("b"));
    assert_eq!(store.get(&key("a")), Lookup::Hit(b"belongs to a".to_vec()));
}

#[test]
fn a_symlink_at_a_record_path_is_invalid_even_if_it_points_at_a_valid_record() {
    let dir = TempDir::new("symlink");
    let outside = TempDir::new("symlink-outside");
    let store = open(dir.path());
    // A byte-perfect record for this key, but outside the store.
    let decoy = outside.path().join("decoy");
    fs::write(&decoy, encode(&key("k"), &version(), b"planted")).unwrap();
    let path = store.record_path(&key("k"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    symlink(&decoy, &path).unwrap();

    assert_eq!(
        store.get(&key("k")),
        Lookup::Invalid(InvalidReason::NotRegularFile)
    );
    // A rebuild replaces the link itself and never writes through it.
    assert_rebuilds(&store, &key("k"));
    assert!(fs::symlink_metadata(&path).unwrap().is_file());
    assert_eq!(
        fs::read(&decoy).unwrap(),
        encode(&key("k"), &version(), b"planted")
    );
}

#[test]
fn a_dangling_symlink_at_a_record_path_is_invalid() {
    let dir = TempDir::new("dangling");
    let store = open(dir.path());
    let path = store.record_path(&key("k"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    symlink(dir.path().join("nowhere"), &path).unwrap();
    assert_eq!(
        store.get(&key("k")),
        Lookup::Invalid(InvalidReason::NotRegularFile)
    );
    assert_rebuilds(&store, &key("k"));
}

#[test]
fn a_directory_at_a_record_path_is_invalid() {
    let dir = TempDir::new("dir");
    let store = open(dir.path());
    let path = store.record_path(&key("k"));
    fs::create_dir_all(&path).unwrap();
    assert_eq!(
        store.get(&key("k")),
        Lookup::Invalid(InvalidReason::NotRegularFile)
    );
    // An empty directory is replaced by the rebuild.
    assert_rebuilds(&store, &key("k"));

    // A directory with contents is not deleted: the write fails with a typed error.
    let other = store.record_path(&key("other"));
    fs::create_dir_all(other.join("child")).unwrap();
    assert!(matches!(
        store.put(&key("other"), b"x"),
        Err(StoreError::Rename(_))
    ));
    assert!(other.join("child").is_dir());
    assert_eq!(
        store.get(&key("other")),
        Lookup::Invalid(InvalidReason::NotRegularFile)
    );
    // The failed write left no temp file behind.
    assert_eq!(temp_file_count(dir.path()), 0);
}

/// Opening a FIFO for reading blocks until a writer appears, so if the store opened
/// this one the test would hang instead of finishing.
#[test]
fn a_fifo_at_a_record_path_is_invalid_and_not_opened() {
    let dir = TempDir::new("fifo");
    let store = open(dir.path());
    let path = store.record_path(&key("k"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let made = std::process::Command::new("mkfifo").arg(&path).status();
    assert!(
        made.is_ok_and(|status| status.success()),
        "mkfifo is needed to build this fixture"
    );
    assert_eq!(
        store.get(&key("k")),
        Lookup::Invalid(InvalidReason::NotRegularFile)
    );
    assert_rebuilds(&store, &key("k"));
}

#[test]
fn a_socket_at_a_record_path_is_invalid_and_not_opened() {
    let dir = TempDir::new("socket");
    let store = open(dir.path());
    let path = store.record_path(&key("k"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    // Socket paths have a short length limit, so bind at a short name and move it.
    let short = dir.path().join("s");
    let _listener = UnixListener::bind(&short).unwrap();
    fs::rename(&short, &path).unwrap();
    assert_eq!(
        store.get(&key("k")),
        Lookup::Invalid(InvalidReason::NotRegularFile)
    );
    assert_rebuilds(&store, &key("k"));
}

#[test]
fn a_symlinked_shard_directory_is_neither_read_nor_written_through() {
    let dir = TempDir::new("shardlink");
    let outside = TempDir::new("shardlink-outside");
    let store = open(dir.path());
    let path = store.record_path(&key("k"));
    let shard = path.parent().unwrap();
    // The outside directory holds a byte-perfect record under the right name.
    fs::write(
        outside.path().join(path.file_name().unwrap()),
        encode(&key("k"), &version(), b"planted"),
    )
    .unwrap();
    symlink(outside.path(), shard).unwrap();

    assert_eq!(
        store.get(&key("k")),
        Lookup::Invalid(InvalidReason::NotRegularFile)
    );
    assert_eq!(
        store.put(&key("k"), b"x"),
        Err(StoreError::ShardNotDirectory)
    );
    assert_eq!(
        store.get_or_rebuild(&key("k"), || b"x".to_vec()),
        (b"x".to_vec(), Err(StoreError::ShardNotDirectory))
    );
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 1);
    assert_eq!(temp_file_count(dir.path()), 0);
}

#[test]
fn a_file_where_the_shard_directory_should_be_is_invalid() {
    let dir = TempDir::new("shardfile");
    let store = open(dir.path());
    let path = store.record_path(&key("k"));
    fs::write(path.parent().unwrap(), b"not a directory").unwrap();
    assert_eq!(
        store.get(&key("k")),
        Lookup::Invalid(InvalidReason::NotRegularFile)
    );
    assert_eq!(
        store.put(&key("k"), b"x"),
        Err(StoreError::ShardNotDirectory)
    );
}

#[test]
fn an_unreadable_record_is_invalid() {
    let dir = TempDir::new("unreadable");
    let store = open(dir.path());
    store.put(&key("k"), b"secret").unwrap();
    let path = store.record_path(&key("k"));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let lookup = store.get(&key("k"));
    // Root can read a mode-000 file; then the record is simply a hit.
    if lookup == Lookup::Hit(b"secret".to_vec()) {
        eprintln!("SKIPPED an_unreadable_record_is_invalid: this user ignores file modes");
        return;
    }
    assert_eq!(
        lookup,
        Lookup::Invalid(InvalidReason::Unreadable(io::ErrorKind::PermissionDenied))
    );
    // The rebuild replaces the unreadable file with a fresh, readable one.
    assert_rebuilds(&store, &key("k"));
}

#[test]
fn a_symlink_at_the_lock_path_is_an_error() {
    let dir = TempDir::new("locklink");
    let outside = TempDir::new("locklink-outside");
    let target = outside.path().join("target");
    fs::write(&target, b"").unwrap();
    symlink(&target, dir.path().join("LOCK")).unwrap();
    assert_eq!(
        try_open(dir.path(), version()).err(),
        Some(StoreError::LockNotRegularFile)
    );
}

/// The record path for `key`, relative to the store root, as its components.
fn relative_components(store: &Store, root: &Path, key: &ContentDigest) -> Vec<String> {
    let path = store.record_path(key);
    let relative = path.strip_prefix(root.canonicalize().unwrap()).unwrap();
    relative
        .components()
        .map(|component| match component {
            Component::Normal(name) => name.to_str().unwrap().to_owned(),
            other => panic!("unexpected path component {other:?}"),
        })
        .collect()
}

fn is_lower_hex(text: &str) -> bool {
    text.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

#[test]
fn keys_made_of_path_syntax_still_map_inside_the_root() {
    let dir = TempDir::new("inject");
    let store = open(dir.path());
    let hostile: [&[u8; 32]; 4] = [
        b"../../../../../../../../etc/pass",
        b"/absolute/path/from/the/root/dir",
        b"..\\..\\..\\windows\\system32\\confi\0",
        &[0; 32],
    ];
    for bytes in hostile {
        let key = ContentDigest::from_bytes(*bytes);
        let parts = relative_components(&store, dir.path(), &key);
        assert_eq!(parts.len(), 2);
        assert!(parts[0].len() == 2 && parts[1].len() == 64);
        assert!(is_lower_hex(&parts[0]) && is_lower_hex(&parts[1]));
        assert!(parts[1].starts_with(&parts[0]));
        store.put(&key, b"inside").unwrap();
        assert_eq!(store.get(&key), Lookup::Hit(b"inside".to_vec()));
    }
    // Everything written is below the root: LOCK plus one shard per distinct prefix.
    let outside: Vec<_> = fs::read_dir(dir.path().parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name == "etc" || name == "absolute")
        .collect();
    assert_eq!(outside, Vec::<String>::new());
}

#[test]
fn concurrent_writers_of_one_key_leave_one_whole_record() {
    const WRITERS: usize = 8;
    const ROUNDS: usize = 20;
    let dir = TempDir::new("writers");
    let store = open(dir.path());
    let payload = |writer: usize| vec![writer as u8; 1000 + 4000 * writer];

    std::thread::scope(|scope| {
        for writer in 0..WRITERS {
            let store = &store;
            scope.spawn(move || {
                for _ in 0..ROUNDS {
                    store.put(&key("k"), &payload(writer)).unwrap();
                }
            });
        }
    });

    let Lookup::Hit(found) = store.get(&key("k")) else {
        panic!("racing writers left no valid record");
    };
    assert!((0..WRITERS).any(|writer| found == payload(writer)));
    // No temp file outlives its writer.
    let shard = store.record_path(&key("k")).parent().unwrap().to_path_buf();
    assert_eq!(fs::read_dir(shard).unwrap().count(), 1);
    assert_eq!(temp_file_count(dir.path()), 0);
}

#[test]
fn readers_never_see_an_invalid_record_while_writers_replace_it() {
    const WRITERS: usize = 4;
    const ROUNDS: usize = 40;
    let dir = TempDir::new("readers");
    let store = open(dir.path());
    // A second handle on the same store, as another process would have.
    let reading_store = open(dir.path());
    let payload = |writer: usize| vec![writer as u8; 500 + 3000 * writer];
    store.put(&key("k"), &payload(0)).unwrap();
    let done = AtomicBool::new(false);

    let distinct = std::thread::scope(|scope| {
        let readers: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    // Which writers' payloads this reader saw.
                    let mut seen = BTreeSet::new();
                    while !done.load(Ordering::Relaxed) {
                        match reading_store.get(&key("k")) {
                            Lookup::Hit(found) => {
                                let writer = (0..WRITERS).find(|&writer| found == payload(writer));
                                seen.insert(writer.expect("a reader saw bytes nobody wrote"));
                            }
                            other => panic!("a reader saw {other:?} during a write"),
                        }
                    }
                    seen
                })
            })
            .collect();
        let writers: Vec<_> = (0..WRITERS)
            .map(|writer| {
                let store = &store;
                scope.spawn(move || {
                    for _ in 0..ROUNDS {
                        store.put(&key("k"), &payload(writer)).unwrap();
                    }
                })
            })
            .collect();
        // Stop the readers before looking at any result: a writer that panicked must
        // fail the test, not leave the readers spinning forever.
        let written: Vec<_> = writers.into_iter().map(|writer| writer.join()).collect();
        done.store(true, Ordering::Relaxed);
        let seen: Vec<_> = readers.into_iter().map(|reader| reader.join()).collect();
        for result in written {
            result.unwrap();
        }
        let mut all = BTreeSet::new();
        for result in seen {
            all.extend(result.unwrap());
        }
        all
    });
    // The readers really did read across replacements: more than one payload was seen.
    assert!(distinct.len() >= 2, "readers saw only {distinct:?}");
}

#[test]
fn an_unreadable_shard_directory_is_invalid_never_a_miss() {
    let dir = TempDir::new("shard-unreadable");
    let store = open(dir.path());
    store.put(&key("k"), b"value").unwrap();
    let shard = store.record_path(&key("k")).parent().unwrap().to_path_buf();
    let _guard = ModeGuard::set(&shard, 0o000);
    let lookup = store.get(&key("k"));
    if lookup == Lookup::Hit(b"value".to_vec()) {
        eprintln!("SKIPPED an_unreadable_shard_directory: this user ignores file modes");
        return;
    }
    assert_eq!(
        lookup,
        Lookup::Invalid(InvalidReason::Unreadable(io::ErrorKind::PermissionDenied))
    );
}

#[test]
fn concurrent_writers_of_different_keys_all_land() {
    let dir = TempDir::new("manykeys");
    let store = open(dir.path());
    std::thread::scope(|scope| {
        for writer in 0..8 {
            let store = &store;
            scope.spawn(move || {
                for n in 0..10 {
                    let name = format!("{writer}-{n}");
                    store.put(&key(&name), name.as_bytes()).unwrap();
                }
            });
        }
    });
    for writer in 0..8 {
        for n in 0..10 {
            let name = format!("{writer}-{n}");
            assert_eq!(store.get(&key(&name)), Lookup::Hit(name.into_bytes()));
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        rng_seed: RngSeed::Fixed(0xb2_5709),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn a_randomly_mutated_record_file_is_never_a_hit_with_other_bytes(
        payload in proptest::collection::vec(any::<u8>(), 0..120),
        edits in proptest::collection::vec((any::<proptest::sample::Index>(), any::<u8>()), 0..6),
        cut in proptest::option::of(any::<proptest::sample::Index>()),
        extra in proptest::collection::vec(any::<u8>(), 0..6),
    ) {
        let dir = TempDir::new("mutate");
        let store = open(dir.path());
        store.put(&key("k"), &payload).unwrap();
        let path = store.record_path(&key("k"));
        let original = fs::read(&path).unwrap();

        let mut bytes = original.clone();
        for (at, value) in edits {
            let at = at.index(bytes.len());
            bytes[at] = value;
        }
        if let Some(cut) = cut {
            bytes.truncate(cut.index(bytes.len() + 1));
        }
        bytes.extend_from_slice(&extra);
        fs::write(&path, &bytes).unwrap();

        match store.get(&key("k")) {
            Lookup::Hit(found) => {
                prop_assert_eq!(&found, &payload);
                prop_assert_eq!(&bytes, &original);
            }
            Lookup::Invalid(_) => prop_assert_ne!(&bytes, &original),
            Lookup::Miss => prop_assert!(false, "a file is present, so this is not a miss"),
        }
        // Whatever the damage, the rebuild path restores the record.
        prop_assert_eq!(
            store.get_or_rebuild(&key("k"), || payload.clone()),
            (payload.clone(), Ok(()))
        );
        prop_assert_eq!(store.get(&key("k")), Lookup::Hit(payload));
    }

    #[test]
    fn every_key_maps_to_two_hex_components_under_the_root(bytes in any::<[u8; 32]>()) {
        let dir = TempDir::new("keypath");
        let store = open(dir.path());
        let parts = relative_components(&store, dir.path(), &ContentDigest::from_bytes(bytes));
        prop_assert_eq!(parts.len(), 2);
        prop_assert!(parts[0].len() == 2 && is_lower_hex(&parts[0]));
        prop_assert!(parts[1].len() == 64 && is_lower_hex(&parts[1]));
    }
}
