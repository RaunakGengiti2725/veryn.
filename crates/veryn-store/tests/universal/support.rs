//! Filesystem fixtures for project capture tests. Each fixture lives in a fresh
//! directory under `CARGO_TARGET_TMPDIR`. Tests never delete anything; a mode a test
//! changes is restored when its guard drops.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// A new, empty directory that no earlier run can have used.
pub fn fresh_dir(label: &str) -> PathBuf {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join("u");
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

pub fn write(root: &Path, rel: &str, contents: impl AsRef<[u8]>) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

/// Restores a file's mode when dropped, even if the test fails first.
pub struct ModeGuard {
    path: PathBuf,
    mode: u32,
}

impl ModeGuard {
    pub fn set(path: PathBuf, mode: u32) -> Self {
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

/// Same order of visits for the same seed, with no randomness source.
pub struct SplitMix64(pub u64);

impl SplitMix64 {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = (self.next() % (i as u64 + 1)) as usize;
            items.swap(i, j);
        }
    }
}
