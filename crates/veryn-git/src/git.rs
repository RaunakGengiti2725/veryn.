//! Runs the `git` binary. See the crate docs for why, and for the fixed environment.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::error::GitError;

/// Variables that point git at another repository, index or object store. A hook
/// exports several of them; capture must still read the repository at its root.
const REDIRECTING_VARIABLES: [&str; 8] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
];

#[cfg(windows)]
const EMPTY_CONFIG: &str = "NUL";
#[cfg(not(windows))]
const EMPTY_CONFIG: &str = "/dev/null";

/// Runs git in one canonical worktree root.
#[derive(Debug, Clone)]
pub(crate) struct Git {
    root: PathBuf,
}

/// A finished command: its exit code (`None` after a signal) and standard output.
pub(crate) struct Finished {
    pub(crate) code: Option<i32>,
    pub(crate) stdout: Vec<u8>,
}

impl Git {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// A git command in the root with the fixed environment and no standard input.
    /// Standard error is discarded: its text is localized and never parsed.
    pub(crate) fn command(&self) -> Command {
        let mut command = Command::new("git");
        command
            .current_dir(&self.root)
            .args(["--no-pager", "--no-replace-objects", "--no-optional-locks"])
            .args(["-c", "core.fsmonitor=false", "-c", "protocol.allow=never"])
            .env("GIT_CONFIG_GLOBAL", EMPTY_CONFIG)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        for name in REDIRECTING_VARIABLES {
            command.env_remove(name);
        }
        command
    }

    /// Runs `git <args>` to the end, whatever its exit code.
    pub(crate) fn run(&self, args: &[&str]) -> Result<Finished, GitError> {
        let output = self
            .command()
            .args(args)
            .stdout(Stdio::piped())
            .output()
            .map_err(|e| GitError::GitUnavailable(e.kind()))?;
        Ok(Finished {
            code: output.status.code(),
            stdout: output.stdout,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;

    #[test]
    fn the_environment_cannot_redirect_or_configure_git() {
        let git = Git::new(PathBuf::from("."));
        let command = git.command();
        let envs: Vec<_> = command.get_envs().collect();
        for name in REDIRECTING_VARIABLES {
            assert!(envs.contains(&(OsStr::new(name), None)), "{name}");
        }
        for (name, value) in [
            ("GIT_CONFIG_GLOBAL", EMPTY_CONFIG),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_NO_LAZY_FETCH", "1"),
        ] {
            assert!(
                envs.contains(&(OsStr::new(name), Some(OsStr::new(value)))),
                "{name}"
            );
        }
        let args: Vec<_> = command.get_args().collect();
        assert!(args.contains(&OsStr::new("protocol.allow=never")));
        assert!(args.contains(&OsStr::new("--no-replace-objects")));
    }
}
