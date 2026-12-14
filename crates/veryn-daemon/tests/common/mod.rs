//! Shared by the integration tests: private temp directories and fixture paths.
#![allow(dead_code)]

use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

use veryn_daemon::{Analyze, Format, Request};

pub const TIMEOUT: Duration = Duration::from_secs(120);
pub const CP01: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/ts/cp01_workspace_family"
);

/// A fresh mode-0700 directory with a short path: socket addresses hold about 104
/// bytes on macOS. Removed on drop.
pub struct Temp(pub PathBuf);

impl Temp {
    pub fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "vd-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        Self(dir)
    }

    pub fn socket(&self) -> PathBuf {
        self.0.join("d.sock")
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn analyze(root: impl AsRef<Path>) -> Analyze {
    Analyze {
        root: root.as_ref().to_owned(),
        format: Format::Json,
        coverage: false,
        threads: None,
    }
}

pub fn request(socket: &Path, analyze: Analyze) -> veryn_daemon::Response {
    veryn_daemon::request(socket, &Request::Analyze(analyze), TIMEOUT).unwrap()
}
