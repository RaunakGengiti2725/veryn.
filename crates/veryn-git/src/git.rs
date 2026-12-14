//! The only module that starts a process. Everything this crate learns from git comes
//! through [`Git::run`] or [`Git::batch`], so swapping the git backend means replacing
//! this module and the parsers that sit on it (`repo`, `tree`).
//!
//! See the crate docs for why the `git` binary is used and for the fixed environment.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use crate::error::GitError;

/// Oldest git this crate runs: the first that honours `GIT_NO_LAZY_FETCH`, without
/// which reading an object of a partial clone can start a fetch.
pub(crate) const MINIMUM_VERSION: (u32, u32) = (2, 45);

/// Output bound of commands that print a few short lines.
pub(crate) const SHORT_OUTPUT: u64 = 64 * 1024;

/// Output bound of a recursive tree listing. Around a hundred bytes per entry, so this
/// is room for millions of files; a repository past it is refused, not truncated.
pub(crate) const LISTING_OUTPUT: u64 = 512 * 1024 * 1024;

#[cfg(windows)]
const EMPTY_CONFIG: &str = "NUL";
#[cfg(not(windows))]
const EMPTY_CONFIG: &str = "/dev/null";

/// The whole environment of every git process, besides `PATH`.
const ENVIRONMENT: [(&str, &str); 8] = [
    ("LC_ALL", "C"),
    ("GIT_CONFIG_GLOBAL", EMPTY_CONFIG),
    ("GIT_CONFIG_SYSTEM", EMPTY_CONFIG),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_NO_REPLACE_OBJECTS", "1"),
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_TERMINAL_PROMPT", "0"),
];

/// Options before the subcommand of every git process. The configuration overrides
/// win over the repository's own configuration.
const GLOBAL_ARGUMENTS: [&str; 10] = [
    "--no-pager",
    "--no-replace-objects",
    "--no-optional-locks",
    "--literal-pathspecs",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "protocol.allow=never",
];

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

    /// A git command in the root with the fixed arguments, an environment holding only
    /// [`ENVIRONMENT`] and `PATH`, and no standard input. Nothing is inherited, so no
    /// variable of the caller (`GIT_DIR`, `GIT_INDEX_FILE`, as a hook exports them) can
    /// point git elsewhere. Standard error is discarded: it is localized and never
    /// parsed.
    fn command(&self) -> Command {
        let mut command = Command::new("git");
        command
            .current_dir(&self.root)
            .args(GLOBAL_ARGUMENTS)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .envs(ENVIRONMENT)
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    /// Runs `git <args>` to the end, whatever its exit code. At most `max_output`
    /// bytes of standard output are kept in memory; a command that prints more is
    /// killed and reported as [`GitError::OutputTooLarge`].
    pub(crate) fn run(&self, args: &[&str], max_output: u64) -> Result<Finished, GitError> {
        let mut child = self
            .command()
            .args(args)
            .stdout(Stdio::piped())
            .spawn()
            .map_err(unavailable)?;
        let mut stdout = Vec::new();
        let read = match child.stdout.take() {
            Some(pipe) => pipe
                .take(max_output.saturating_add(1))
                .read_to_end(&mut stdout),
            None => Err(io::ErrorKind::BrokenPipe.into()),
        };
        if read.is_err() || stdout.len() as u64 > max_output {
            let _ = child.kill();
            let _ = child.wait();
            return Err(match read {
                Err(e) => unavailable(e),
                Ok(_) => GitError::OutputTooLarge,
            });
        }
        let status = child.wait().map_err(unavailable)?;
        Ok(Finished {
            code: status.code(),
            stdout,
        })
    }

    /// Starts `git cat-file --batch` with piped input and output. The caller bounds
    /// what it reads and ends the process.
    pub(crate) fn batch(&self) -> Result<Child, GitError> {
        self.command()
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(unavailable)
    }

    /// Checks that git is at least [`MINIMUM_VERSION`].
    pub(crate) fn check_version(&self) -> Result<(), GitError> {
        let printed = self.run(&["version"], SHORT_OUTPUT)?;
        match (printed.code, parse_version(&printed.stdout)) {
            (Some(0), Some(version)) if version >= MINIMUM_VERSION => Ok(()),
            _ => Err(GitError::UnsupportedGit),
        }
    }
}

fn unavailable(error: io::Error) -> GitError {
    GitError::GitUnavailable(error.kind())
}

/// The major and minor number of `git version 2.54.0 (Apple Git-157)`.
fn parse_version(output: &[u8]) -> Option<(u32, u32)> {
    let text = std::str::from_utf8(output).ok()?;
    let mut numbers = text.strip_prefix("git version ")?.split('.');
    let major = numbers.next()?.parse().ok()?;
    let minor = numbers.next()?;
    let digits = minor
        .find(|c: char| !c.is_ascii_digit())
        .map_or(minor, |end| &minor[..end]);
    Some((major, digits.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::ffi::OsStr;

    use super::*;

    #[test]
    fn the_environment_is_exactly_the_fixed_one() {
        let git = Git::new(PathBuf::from("."));
        let command = git.command();
        let names: BTreeSet<_> = command.get_envs().map(|(name, _)| name).collect();
        let mut expected: BTreeSet<_> = ENVIRONMENT
            .iter()
            .map(|(name, _)| OsStr::new(name))
            .collect();
        expected.insert(OsStr::new("PATH"));
        assert_eq!(names, expected);
        assert!(command.get_envs().all(|(_, value)| value.is_some()));
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, GLOBAL_ARGUMENTS.map(OsStr::new));
    }

    /// Run through the real binary: variables of the calling process do not reach git.
    #[test]
    fn nothing_is_inherited_from_the_calling_process() {
        let git = Git::new(std::env::temp_dir());
        let output = git
            .command()
            .args(["var", "-l"])
            .stdout(Stdio::piped())
            .output()
            .expect("the git binary is required by these tests and could not be started");
        let listed = String::from_utf8_lossy(&output.stdout);
        // No user or system configuration is visible, only the command-line overrides.
        assert!(listed.contains("core.fsmonitor=false"), "{listed}");
        assert!(!listed.contains("user.name="), "{listed}");
        assert!(!listed.contains("user.email="), "{listed}");
    }

    #[test]
    fn output_past_the_bound_is_an_error() {
        let git = Git::new(std::env::temp_dir());
        assert!(git.run(&["version"], SHORT_OUTPUT).is_ok());
        assert_eq!(
            git.run(&["version"], 3).err(),
            Some(GitError::OutputTooLarge)
        );
    }

    #[test]
    fn versions_parse_and_old_ones_are_refused() {
        for (text, version) in [
            ("git version 2.54.0 (Apple Git-157)\n", Some((2, 54))),
            ("git version 2.45.1\n", Some((2, 45))),
            ("git version 2.9.rc1\n", Some((2, 9))),
            ("git version 3.0\n", Some((3, 0))),
            ("git version 2\n", None),
            ("git 2.54.0\n", None),
            ("", None),
        ] {
            assert_eq!(parse_version(text.as_bytes()), version, "{text}");
        }
        assert!((2, 9) < MINIMUM_VERSION && (3, 0) > MINIMUM_VERSION);
        Git::new(std::env::temp_dir()).check_version().unwrap();
    }
}
