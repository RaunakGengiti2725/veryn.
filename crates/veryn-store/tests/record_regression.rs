//! Regression tests for defects found in review of the record store: what opening a
//! store may delete, and what happens when the lock file is removed under a live store.
//!
//! Each test works in its own new directory under the system temp directory and
//! removes it when done.
#![cfg(unix)]

use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use veryn_core::id::ContentDigest;
use veryn_store::record::{AnalyzerVersion, Lookup, Store, StoreError};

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

fn version() -> AnalyzerVersion {
    AnalyzerVersion::new(b"veryn test 1").unwrap()
}

fn open(root: &Path) -> Store {
    Store::open(root, version()).unwrap()
}

fn key(text: &str) -> ContentDigest {
    ContentDigest::of_bytes(text.as_bytes())
}

/// Opening used to enter every directory under the root and delete every entry whose
/// name started with `.tmp-`.
#[test]
fn opening_a_store_deletes_only_its_own_stale_temp_files() {
    let dir = TempDir::new("sweep-scope");
    let outside = TempDir::new("sweep-scope-outside");
    let outside_file = outside.path().join("precious");
    fs::write(&outside_file, b"outside the store").unwrap();

    // A directory that is not the store's, holding a file with a temp-looking name.
    fs::create_dir(dir.path().join("other")).unwrap();
    let in_other_dir = dir.path().join("other").join(".tmp-x");
    fs::write(&in_other_dir, b"user data").unwrap();

    let store = open(dir.path());
    store.put(&key("k"), b"value").unwrap();
    let shard = store.record_path(&key("k")).parent().unwrap().to_path_buf();
    drop(store);

    // Temp-looking names in a real shard: a file and a symlink.
    let in_shard = shard.join(".tmp-notes");
    fs::write(&in_shard, b"user data").unwrap();
    let link_in_shard = shard.join(".tmp-1-1");
    symlink(&outside_file, &link_in_shard).unwrap();

    // In the store's temp directory: things that are not the store's temp files.
    let temp_dir = dir.path().join("tmp");
    fs::create_dir_all(&temp_dir).unwrap();
    let wrong_name = temp_dir.join("notes.txt");
    fs::write(&wrong_name, b"user data").unwrap();
    let half_name = temp_dir.join("12-x");
    fs::write(&half_name, b"user data").unwrap();
    let link = temp_dir.join("7-7");
    symlink(&outside_file, &link).unwrap();
    let subdir = temp_dir.join("8-8");
    fs::create_dir(&subdir).unwrap();
    // And one genuine leftover from a crashed writer.
    let stale = temp_dir.join("1-1");
    fs::write(&stale, b"half a rec").unwrap();

    let store = open(dir.path());

    for survivor in [&in_other_dir, &in_shard, &wrong_name, &half_name] {
        assert_eq!(
            fs::read(survivor).unwrap(),
            b"user data",
            "{}",
            survivor.display()
        );
    }
    for survivor in [&link_in_shard, &link] {
        assert!(
            fs::symlink_metadata(survivor).unwrap().is_symlink(),
            "{}",
            survivor.display()
        );
    }
    assert!(subdir.is_dir());
    assert_eq!(fs::read(&outside_file).unwrap(), b"outside the store");
    assert!(!stale.exists(), "the stale temp file was not removed");
    assert_eq!(store.get(&key("k")), Lookup::Hit(b"value".to_vec()));
}

#[test]
fn a_symlink_where_the_temp_directory_should_be_is_an_error() {
    let dir = TempDir::new("templink");
    let outside = TempDir::new("templink-outside");
    let bait = outside.path().join("1-1");
    fs::write(&bait, b"not ours").unwrap();
    symlink(outside.path(), dir.path().join("tmp")).unwrap();
    assert_eq!(
        Store::open(dir.path(), version()).err(),
        Some(StoreError::TempDirNotDirectory)
    );
    assert_eq!(fs::read(&bait).unwrap(), b"not ours");
}

/// With the lock file deleted, a second opener believes it is alone and cleans up. A
/// temp file that a writer still has open and locked must survive that.
#[test]
fn a_temp_file_in_use_survives_cleanup_after_the_lock_file_is_deleted() {
    let dir = TempDir::new("lockgone");
    let first = open(dir.path());
    let in_flight = dir.path().join("tmp").join("424242-0");
    let writer = fs::File::create(&in_flight).unwrap();
    writer.lock().unwrap();

    fs::remove_file(dir.path().join("LOCK")).unwrap();
    let second = open(dir.path());
    assert!(in_flight.exists(), "cleanup removed a temp file in use");

    // Once the writer is gone (here: its handle is closed), the file is debris.
    drop(writer);
    drop(second);
    drop(first);
    drop(open(dir.path()));
    assert!(!in_flight.exists());
}

/// A writer keeps writing while another thread repeatedly deletes the lock file and
/// reopens the store. Before the fix almost every write failed with `Rename(NotFound)`,
/// because each reopen deleted the writer's temp file.
#[test]
fn a_live_writer_loses_no_write_when_the_lock_file_is_deleted_and_the_store_reopened() {
    let dir = TempDir::new("lockchurn");
    let store = open(dir.path());
    let stop = AtomicBool::new(false);
    let payload = vec![7_u8; 256 * 1024];

    let (puts, errors, opens) = std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let mut errors = Vec::new();
            let mut puts = 0_u64;
            while !stop.load(Ordering::Relaxed) {
                let name = format!("k{}", puts % 4);
                if let Err(error) = store.put(&key(&name), &payload) {
                    errors.push(error);
                }
                puts += 1;
            }
            (puts, errors)
        });
        let end = Instant::now() + Duration::from_millis(1500);
        let mut opens = 0_u64;
        while Instant::now() < end {
            let _ = fs::remove_file(dir.path().join("LOCK"));
            drop(open(dir.path()));
            opens += 1;
        }
        stop.store(true, Ordering::Relaxed);
        let (puts, errors) = writer.join().unwrap();
        (puts, errors, opens)
    });

    assert!(puts > 0 && opens > 0);
    assert!(
        errors.is_empty(),
        "{} of {puts} puts failed across {opens} reopens; first: {:?}",
        errors.len(),
        errors.first()
    );
    for n in 0..puts.min(4) {
        assert_eq!(
            store.get(&key(&format!("k{n}"))),
            Lookup::Hit(payload.clone())
        );
    }
}
