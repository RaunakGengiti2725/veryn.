//! Record store behavior on a real directory: lookups, atomic writes, rebuilds, version
//! skew, size limits, temp files, and the store lock.
//!
//! Each test works in its own new directory under the system temp directory and
//! removes it when done.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use veryn_core::id::ContentDigest;
use veryn_store::record::{
    AnalyzerVersion, InvalidReason, Lookup, SCHEMA, Store, StoreError, encode,
};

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

fn version(text: &str) -> AnalyzerVersion {
    AnalyzerVersion::new(text.as_bytes()).unwrap()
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
    try_open(root, version("veryn test 1")).unwrap()
}

fn key(text: &str) -> ContentDigest {
    ContentDigest::of_bytes(text.as_bytes())
}

/// Names of every file below the store's directories: its shards and its temp
/// directory.
fn record_dir_entries(root: &Path) -> Vec<String> {
    let mut names = Vec::new();
    for shard in fs::read_dir(root).unwrap() {
        let shard = shard.unwrap();
        if shard.file_type().unwrap().is_dir() {
            for entry in fs::read_dir(shard.path()).unwrap() {
                names.push(entry.unwrap().file_name().into_string().unwrap());
            }
        }
    }
    names.sort();
    names
}

#[test]
fn a_missing_key_is_a_miss() {
    let dir = TempDir::new("miss");
    let store = open(dir.path());
    assert_eq!(store.get(&key("absent")), Lookup::Miss);
    // Same shard as an existing record, different key: still a miss.
    store.put(&key("present"), b"x").unwrap();
    assert_eq!(store.get(&key("absent")), Lookup::Miss);
}

#[test]
fn payloads_round_trip() {
    let dir = TempDir::new("roundtrip");
    let store = open(dir.path());
    let large: Vec<u8> = (0..5 * 1024 * 1024_u32).map(|i| (i % 251) as u8).collect();
    let payloads: [(&str, &[u8]); 4] = [
        ("empty", b""),
        ("small", b"hello"),
        ("binary", &[0, 255, 0, 10, 13]),
        ("large", &large),
    ];
    for (name, payload) in payloads {
        store.put(&key(name), payload).unwrap();
    }
    for (name, payload) in payloads {
        assert_eq!(
            store.get(&key(name)),
            Lookup::Hit(payload.to_vec()),
            "{name}"
        );
    }
}

#[test]
fn records_survive_reopening_the_store() {
    let dir = TempDir::new("reopen");
    open(dir.path()).put(&key("k"), b"kept").unwrap();
    assert_eq!(
        open(dir.path()).get(&key("k")),
        Lookup::Hit(b"kept".to_vec())
    );
}

#[test]
fn the_file_is_exactly_the_encoded_record_and_no_temp_file_remains() {
    let dir = TempDir::new("bytes");
    let store = open(dir.path());
    store.put(&key("k"), b"payload").unwrap();
    assert_eq!(
        fs::read(store.record_path(&key("k"))).unwrap(),
        encode(&key("k"), &version("veryn test 1"), b"payload")
    );
    assert_eq!(record_dir_entries(dir.path()).len(), 1);
}

#[test]
fn two_stores_given_the_same_input_hold_identical_bytes() {
    let (a, b) = (TempDir::new("det-a"), TempDir::new("det-b"));
    let (store_a, store_b) = (open(a.path()), open(b.path()));
    // Different write histories, same final input.
    store_a.put(&key("k"), b"first").unwrap();
    store_a.put(&key("k"), b"final").unwrap();
    store_b.put(&key("k"), b"final").unwrap();
    let path_a = store_a.record_path(&key("k"));
    let path_b = store_b.record_path(&key("k"));
    assert_eq!(fs::read(&path_a).unwrap(), fs::read(&path_b).unwrap());
    assert_eq!(
        path_a
            .strip_prefix(a.path().canonicalize().unwrap())
            .unwrap(),
        path_b
            .strip_prefix(b.path().canonicalize().unwrap())
            .unwrap()
    );
}

#[test]
fn writing_the_same_content_twice_is_idempotent() {
    let dir = TempDir::new("idem");
    let store = open(dir.path());
    store.put(&key("k"), b"same").unwrap();
    let before = fs::read(store.record_path(&key("k"))).unwrap();
    store.put(&key("k"), b"same").unwrap();
    assert_eq!(fs::read(store.record_path(&key("k"))).unwrap(), before);
    assert_eq!(store.get(&key("k")), Lookup::Hit(b"same".to_vec()));
}

#[test]
fn writing_different_content_to_a_key_replaces_it_whole() {
    let dir = TempDir::new("lastwins");
    let store = open(dir.path());
    store
        .put(&key("k"), b"a much longer first payload")
        .unwrap();
    store.put(&key("k"), b"short").unwrap();
    assert_eq!(store.get(&key("k")), Lookup::Hit(b"short".to_vec()));
    assert_eq!(
        fs::read(store.record_path(&key("k"))).unwrap(),
        encode(&key("k"), &version("veryn test 1"), b"short")
    );
}

#[test]
fn get_or_rebuild_computes_once_then_hits() {
    let dir = TempDir::new("rebuild");
    let store = open(dir.path());
    let mut calls = 0;
    let first = store.get_or_rebuild(&key("k"), || {
        calls += 1;
        b"computed".to_vec()
    });
    assert_eq!(first, (b"computed".to_vec(), Ok(())));
    let second = store.get_or_rebuild(&key("k"), || {
        calls += 1;
        b"never used".to_vec()
    });
    assert_eq!(second, (b"computed".to_vec(), Ok(())));
    assert_eq!(calls, 1);
}

#[test]
fn a_corrupt_record_is_rebuilt_and_the_next_read_hits() {
    let dir = TempDir::new("corrupt");
    let store = open(dir.path());
    store.put(&key("k"), b"good payload").unwrap();
    let path = store.record_path(&key("k"));
    let mut bytes = fs::read(&path).unwrap();
    *bytes.last_mut().unwrap() ^= 0x01;
    fs::write(&path, &bytes).unwrap();

    assert_eq!(
        store.get(&key("k")),
        Lookup::Invalid(InvalidReason::PayloadDigestMismatch)
    );
    let rebuilt = store.get_or_rebuild(&key("k"), || b"good payload".to_vec());
    assert_eq!(rebuilt, (b"good payload".to_vec(), Ok(())));
    assert_eq!(store.get(&key("k")), Lookup::Hit(b"good payload".to_vec()));
}

#[test]
fn an_analyzer_version_skew_is_a_rebuild_not_an_error() {
    let dir = TempDir::new("avskew");
    let old = try_open(dir.path(), version("analyzer 1")).unwrap();
    old.put(&key("k"), b"old result").unwrap();

    let new = try_open(dir.path(), version("analyzer 2")).unwrap();
    assert_eq!(
        new.get(&key("k")),
        Lookup::Invalid(InvalidReason::AnalyzerVersionSkew)
    );
    let rebuilt = new.get_or_rebuild(&key("k"), || b"new result".to_vec());
    assert_eq!(rebuilt, (b"new result".to_vec(), Ok(())));
    assert_eq!(new.get(&key("k")), Lookup::Hit(b"new result".to_vec()));
    // The skew is symmetric: the old build does not trust the new record either.
    assert_eq!(
        old.get(&key("k")),
        Lookup::Invalid(InvalidReason::AnalyzerVersionSkew)
    );
}

#[test]
fn a_schema_skew_is_a_rebuild_not_an_error() {
    let dir = TempDir::new("schemaskew");
    let store = open(dir.path());
    store.put(&key("k"), b"result").unwrap();
    let path = store.record_path(&key("k"));
    let mut bytes = fs::read(&path).unwrap();
    bytes[8..12].copy_from_slice(&(SCHEMA + 1).to_le_bytes());
    fs::write(&path, &bytes).unwrap();

    assert_eq!(
        store.get(&key("k")),
        Lookup::Invalid(InvalidReason::SchemaSkew { found: SCHEMA + 1 })
    );
    assert_eq!(
        store.get_or_rebuild(&key("k"), || b"result".to_vec()),
        (b"result".to_vec(), Ok(()))
    );
    assert_eq!(store.get(&key("k")), Lookup::Hit(b"result".to_vec()));
}

#[test]
fn a_payload_over_the_limit_is_refused_on_write() {
    let dir = TempDir::new("toolarge-put");
    let store = open(dir.path()).with_max_payload_bytes(4);
    store.put(&key("fits"), b"1234").unwrap();
    assert_eq!(
        store.put(&key("k"), b"12345"),
        Err(StoreError::PayloadTooLarge { len: 5, max: 4 })
    );
    assert_eq!(store.get(&key("k")), Lookup::Miss);
    assert_eq!(store.get(&key("fits")), Lookup::Hit(b"1234".to_vec()));
}

#[test]
fn a_file_over_the_limit_is_invalid() {
    let dir = TempDir::new("toolarge-get");
    open(dir.path()).put(&key("k"), b"12345").unwrap();
    let small = open(dir.path()).with_max_payload_bytes(4);
    assert_eq!(
        small.get(&key("k")),
        Lookup::Invalid(InvalidReason::TooLarge)
    );

    // A file claiming a terabyte (sparse, so it costs nothing) is refused by size alone.
    let store = open(dir.path());
    let path = store.record_path(&key("k"));
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(1 << 40)
        .unwrap();
    assert_eq!(
        store.get(&key("k")),
        Lookup::Invalid(InvalidReason::TooLarge)
    );
    store.put(&key("k"), b"12345").unwrap();
    assert_eq!(store.get(&key("k")), Lookup::Hit(b"12345".to_vec()));
}

/// Plants a file that looks like a crashed writer's temp file in the store's temp
/// directory.
fn plant_temp_file(store: &Store, key: &ContentDigest) -> PathBuf {
    let record = store.record_path(key);
    let root = record.parent().and_then(Path::parent).unwrap();
    let path = root.join("tmp").join(format!("{}-0", std::process::id()));
    fs::write(&path, b"half a rec").unwrap();
    path
}

#[test]
fn a_leftover_temp_file_breaks_neither_reads_nor_writes() {
    let dir = TempDir::new("leftover");
    let store = open(dir.path());
    // Named like a temp file. Whether a writer would pick this exact name depends on
    // how many writes the process has done; `record_temp_names.rs` covers collisions.
    let temp = plant_temp_file(&store, &key("k"));
    assert_eq!(store.get(&key("k")), Lookup::Miss);
    store.put(&key("k"), b"value").unwrap();
    store.put(&key("k"), b"value 2").unwrap();
    assert_eq!(store.get(&key("k")), Lookup::Hit(b"value 2".to_vec()));
    // The debris was not adopted or overwritten; only an open removes it.
    assert_eq!(fs::read(&temp).unwrap(), b"half a rec");
}

/// A long-lived holder (a daemon) must not stop crashed writers' temp files from being
/// collected: every open cleans up, and only a temp file a writer still has locked is
/// kept.
#[test]
fn stale_temp_files_are_removed_on_every_open_and_one_in_use_is_kept() {
    let dir = TempDir::new("sweep");
    let holder = open(dir.path());
    holder.put(&key("k"), b"value").unwrap();
    let stale = plant_temp_file(&holder, &key("k"));
    let in_use = stale.with_file_name("424242-7");
    let writer = fs::File::create(&in_use).unwrap();
    writer.lock().unwrap();

    let second = open(dir.path());
    assert!(!stale.exists(), "a stale temp file outlived an open");
    assert!(in_use.exists(), "a temp file in use was removed");
    assert_eq!(second.get(&key("k")), Lookup::Hit(b"value".to_vec()));
    second.put(&key("other"), b"both stores can write").unwrap();
    holder.put(&key("third"), b"at the same time").unwrap();

    // The writer goes away; the next open collects its file too.
    drop(writer);
    drop(open(dir.path()));
    assert!(!in_use.exists());
    // Three records, and nothing left in the temp directory.
    assert_eq!(record_dir_entries(dir.path()).len(), 3);
}

#[test]
fn the_shared_lock_is_held_for_the_life_of_the_store() {
    let dir = TempDir::new("lock");
    let store = open(dir.path());
    let lock = fs::File::open(dir.path().join("LOCK")).unwrap();
    assert!(matches!(lock.try_lock(), Err(fs::TryLockError::WouldBlock)));
    lock.try_lock_shared().unwrap();
    lock.unlock().unwrap();
    drop(store);
    lock.try_lock().unwrap();
}

#[test]
fn opening_waits_for_an_exclusive_holder_then_proceeds() {
    let dir = TempDir::new("lockwait");
    drop(open(dir.path()));
    let lock = fs::File::open(dir.path().join("LOCK")).unwrap();
    lock.lock().unwrap();
    let root = dir.path().to_path_buf();
    let (sender, receiver) = std::sync::mpsc::channel();
    let opener = std::thread::spawn(move || {
        let store = open(&root);
        sender.send(()).unwrap();
        store.put(&key("k"), b"after the wait").unwrap();
    });
    // The opener is blocked for as long as the exclusive lock is held.
    assert!(
        receiver
            .recv_timeout(std::time::Duration::from_millis(200))
            .is_err()
    );
    lock.unlock().unwrap();
    opener.join().unwrap();
    assert_eq!(
        open(dir.path()).get(&key("k")),
        Lookup::Hit(b"after the wait".to_vec())
    );
}

#[test]
fn a_root_that_is_a_file_is_an_error() {
    let dir = TempDir::new("rootfile");
    let file = dir.path().join("not-a-dir");
    fs::write(&file, b"").unwrap();
    assert_eq!(
        try_open(&file, version("v")).err(),
        Some(StoreError::RootNotDirectory)
    );
    // Nothing was created beside or inside it.
    assert_eq!(fs::read(&file).unwrap(), b"");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn a_root_below_a_file_is_a_root_error() {
    let dir = TempDir::new("rootbelowfile");
    let file = dir.path().join("not-a-dir");
    fs::write(&file, b"").unwrap();
    assert!(matches!(
        try_open(&file.join("store"), version("v")),
        Err(StoreError::Root(_))
    ));
}

#[test]
fn a_missing_root_is_created_with_its_parents() {
    let dir = TempDir::new("rootnew");
    let root = dir.path().join("a").join("b");
    let store = try_open(&root, version("v")).unwrap();
    store.put(&key("k"), b"v").unwrap();
    assert_eq!(store.get(&key("k")), Lookup::Hit(b"v".to_vec()));
}

#[test]
fn the_record_path_of_a_known_key_is_pinned() {
    let dir = TempDir::new("path-golden");
    let store = open(dir.path());
    let path = store.record_path(&ContentDigest::from_bytes([0xaa; 32]));
    let relative = path
        .strip_prefix(dir.path().canonicalize().unwrap())
        .unwrap();
    assert_eq!(
        relative,
        Path::new("aa").join("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    );
}

/// Two stores on one root with different analyzer versions share record paths: each
/// overwrites the other's record and rebuilds, and neither ever reads the other's.
#[test]
fn two_analyzer_versions_on_one_root_overwrite_each_other_and_stay_correct() {
    let dir = TempDir::new("pingpong");
    let a = try_open(dir.path(), version("1.2")).unwrap();
    let b = try_open(dir.path(), version("1.20")).unwrap();
    let mut computes = 0;
    for _ in 0..3 {
        let (payload, stored) = a.get_or_rebuild(&key("k"), || {
            computes += 1;
            b"from a".to_vec()
        });
        assert_eq!((payload, stored), (b"from a".to_vec(), Ok(())));
        let (payload, stored) = b.get_or_rebuild(&key("k"), || {
            computes += 1;
            b"from b".to_vec()
        });
        assert_eq!((payload, stored), (b"from b".to_vec(), Ok(())));
    }
    assert_eq!(computes, 6);
}

#[test]
fn a_lock_path_that_is_a_directory_is_an_error() {
    let dir = TempDir::new("lockdir");
    fs::create_dir(dir.path().join("LOCK")).unwrap();
    assert_eq!(
        try_open(dir.path(), version("v")).err(),
        Some(StoreError::LockNotRegularFile)
    );
}
