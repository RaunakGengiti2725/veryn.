//! A writer never opens a temp name that already exists: not a symlink planted there,
//! not another file.
//!
//! These tests are alone in this file on purpose. Temp names are
//! `<process id>-<counter>`, and the counter is shared by every writer in the process,
//! so only a test binary that does few writes can know which names come next. Both
//! tests together make far fewer writes than the range of names they plant.
#![cfg(unix)]

use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use veryn_core::id::ContentDigest;
use veryn_store::record::{AnalyzerVersion, Lookup, Store, StoreError};

/// How many upcoming temp names each test occupies.
const PLANTED: u64 = 200;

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
    try_open(root, AnalyzerVersion::new(b"veryn test 1").unwrap()).unwrap()
}

fn key(text: &str) -> ContentDigest {
    ContentDigest::of_bytes(text.as_bytes())
}

/// The temp names this process's writers will try next, in the store at `root`.
fn upcoming_temp_names(root: &Path) -> Vec<PathBuf> {
    (0..PLANTED)
        .map(|n| root.join("tmp").join(format!("{}-{n}", std::process::id())))
        .collect()
}

#[test]
fn a_symlink_planted_at_a_temp_name_is_never_written_through() {
    let dir = TempDir::new("temp-symlinks");
    let outside = TempDir::new("temp-symlinks-outside");
    let sentinel = outside.path().join("sentinel");
    fs::write(&sentinel, b"must not change").unwrap();
    let store = open(dir.path());
    let names = upcoming_temp_names(dir.path());
    for name in &names {
        symlink(&sentinel, name).unwrap();
    }

    store.put(&key("k"), b"value").unwrap();
    store.put(&key("k"), b"value 2").unwrap();

    assert_eq!(fs::read(&sentinel).unwrap(), b"must not change");
    for name in &names {
        assert!(fs::symlink_metadata(name).unwrap().is_symlink());
    }
    assert_eq!(store.get(&key("k")), Lookup::Hit(b"value 2".to_vec()));
    assert!(
        fs::symlink_metadata(store.record_path(&key("k")))
            .unwrap()
            .is_file()
    );
}

#[test]
fn a_file_already_at_a_temp_name_is_never_overwritten() {
    let dir = TempDir::new("temp-files");
    let store = open(dir.path());
    let names = upcoming_temp_names(dir.path());
    for name in &names {
        fs::write(name, b"someone else's bytes").unwrap();
    }

    store.put(&key("k"), b"value").unwrap();
    store.put(&key("k"), b"value 2").unwrap();

    for name in &names {
        assert_eq!(fs::read(name).unwrap(), b"someone else's bytes");
    }
    assert_eq!(store.get(&key("k")), Lookup::Hit(b"value 2".to_vec()));
}
