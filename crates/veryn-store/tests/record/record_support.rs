//! Shared fixtures for the record store tests.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use veryn_core::id::ContentDigest;
use veryn_store::record::{AnalyzerVersion, Store, StoreError};

/// A new, empty directory under the system temp directory, removed on drop.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(label: &str) -> Self {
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

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The analyzer version most tests run as.
pub fn version() -> AnalyzerVersion {
    AnalyzerVersion::new(b"veryn test 1").unwrap()
}

/// Opens a store on another thread and fails, instead of hanging the test binary, if
/// the open blocks (which a broken store lock would cause).
pub fn try_open(root: &Path, version: AnalyzerVersion) -> Result<Store, StoreError> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let root = root.to_path_buf();
    std::thread::spawn(move || {
        let _ = sender.send(Store::open(&root, version));
    });
    receiver
        .recv_timeout(std::time::Duration::from_secs(60))
        .expect("Store::open blocked for 60 seconds")
}

pub fn open(root: &Path) -> Store {
    try_open(root, version()).unwrap()
}

pub fn key(text: &str) -> ContentDigest {
    ContentDigest::of_bytes(text.as_bytes())
}

/// Sets a path's mode for the life of the guard, then restores it so the test
/// directory can be removed.
#[cfg(unix)]
pub struct ModeGuard(PathBuf, u32);

#[cfg(unix)]
impl ModeGuard {
    pub fn set(path: &Path, new_mode: u32) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let old = fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777;
        fs::set_permissions(path, fs::Permissions::from_mode(new_mode)).unwrap();
        Self(path.to_path_buf(), old)
    }
}

#[cfg(unix)]
impl Drop for ModeGuard {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(self.1));
    }
}
