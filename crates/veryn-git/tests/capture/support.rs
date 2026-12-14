//! Throwaway repositories. Each lives in a fresh directory under the system temporary
//! directory and is deleted when its guard drops. Git runs with no user or system
//! configuration, a fixed identity and fixed dates, so nothing depends on the machine
//! and nothing outside the directory is touched.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A fresh directory, deleted on drop. Repositories are created below it.
pub struct Sandbox {
    dir: PathBuf,
}

impl Sandbox {
    pub fn new(label: &str) -> Self {
        let base = fs::canonicalize(std::env::temp_dir()).unwrap();
        let mut n = 0_u32;
        loop {
            let dir = base.join(format!("veryn-git-{label}-{}-{n}", std::process::id()));
            match fs::create_dir(&dir) {
                Ok(()) => return Self { dir },
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => panic!("cannot create {}: {e}", dir.display()),
            }
        }
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.dir.join(rel)
    }

    /// `git init` in a new directory `name`, on branch `main`.
    pub fn init(&self, name: &str) -> PathBuf {
        let root = self.path(name);
        fs::create_dir(&root).unwrap();
        self.git(&root, &["init", "-q"]);
        root
    }

    /// Runs git in `cwd` and returns its standard output. Panics when git is missing
    /// or the command fails: a test never passes because git could not run.
    pub fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(cwd)
            .args(["-c", "init.defaultBranch=main", "-c", "core.autocrlf=false"])
            .args([
                "-c",
                "protocol.file.allow=always",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Test Author")
            .env("GIT_AUTHOR_EMAIL", "author@example.invalid")
            .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
            .env("GIT_COMMITTER_NAME", "Test Committer")
            .env("GIT_COMMITTER_EMAIL", "committer@example.invalid")
            .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
            .output()
            .expect("the git binary is required by these tests and could not be started");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    /// Stages everything and commits it.
    pub fn commit_all(&self, root: &Path, message: &str) {
        self.git(root, &["add", "-A"]);
        self.git(root, &["commit", "-q", "--allow-empty", "-m", message]);
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

pub fn write(root: &Path, rel: &str, contents: impl AsRef<[u8]>) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}
