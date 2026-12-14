//! Repository discovery and `HEAD` resolution.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use veryn_store::capture::CaptureError;

use crate::confine::{self, Layout, path_from_bytes};
use crate::error::GitError;
use crate::git::{Bound, Git, Runtime};

/// A git object name: 40 (SHA-1) or 64 (SHA-256) lowercase hex digits.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectId(String);

impl ObjectId {
    /// Validates an object name as git prints it.
    pub fn from_hex(hex: &[u8]) -> Option<Self> {
        let valid = matches!(hex.len(), 40 | 64)
            && hex
                .iter()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b));
        if !valid {
            return None;
        }
        String::from_utf8(hex.to_vec()).ok().map(Self)
    }

    /// The hex digits.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ObjectId({})", self.0)
    }
}

/// What `HEAD` names in one worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Head {
    /// A branch with no commit yet, as after `git init`. The base tree is empty.
    Unborn {
        /// The full ref name, such as `refs/heads/main`.
        branch: String,
    },
    /// A commit.
    Commit {
        /// The commit.
        id: ObjectId,
        /// The full name of the checked-out branch, or `None` when `HEAD` is detached.
        /// Bytes that are not UTF-8 are replaced.
        branch: Option<String>,
    },
}

impl Head {
    /// The commit, unless the branch is unborn.
    pub fn commit(&self) -> Option<&ObjectId> {
        match self {
            Self::Unborn { .. } => None,
            Self::Commit { id, .. } => Some(id),
        }
    }
}

/// One git worktree, opened at its top directory, with `HEAD` resolved once. Everything
/// read later is read from that commit, so a `HEAD` that moves during a capture cannot
/// mix two trees.
///
/// A linked worktree (`git worktree add`) is opened like the main one: its `.git` is a
/// file, and its `HEAD` is its own. Which layouts are accepted is described in the
/// `confine` module and summarized in the crate docs.
#[derive(Debug, Clone)]
pub struct Repository {
    git: Git,
    head: Head,
}

impl Repository {
    /// Opens the worktree whose top directory is `root`.
    pub fn open(root: &Path) -> Result<Self, GitError> {
        Self::open_with(root, &Runtime::from_environment())
    }

    /// [`open`](Self::open) with the git lookup and deadlines of `runtime`.
    #[doc(hidden)]
    pub fn open_with(root: &Path, runtime: &Runtime) -> Result<Self, GitError> {
        let root = fs::canonicalize(root).map_err(|e| CaptureError::Root(e.kind()))?;
        let meta = fs::metadata(&root).map_err(|e| CaptureError::Root(e.kind()))?;
        if !meta.is_dir() {
            return Err(CaptureError::RootNotDirectory.into());
        }
        // Before any git process: git must not read a repository this crate refuses.
        let layout = confine::inspect(&root)?;
        let git = Git::new(root, runtime)?;
        git.check_version()?;
        locate(&git)?;
        cross_check(&git, &layout)?;
        let head = resolve_head(&git)?;
        Ok(Self { git, head })
    }

    /// The canonical top directory of the worktree.
    pub fn root(&self) -> &Path {
        self.git.root()
    }

    pub(crate) fn git(&self) -> &Git {
        &self.git
    }

    /// What `HEAD` named when the worktree was opened.
    pub fn head(&self) -> &Head {
        &self.head
    }
}

/// Checks that the root is the top of a worktree. Git searches parent directories, so
/// a plain directory inside some other repository is reported as not being a top.
fn locate(git: &Git) -> Result<(), GitError> {
    const OPERATION: &str = "rev-parse (locate)";
    let located = git.run(
        OPERATION,
        &[
            "rev-parse",
            "--is-bare-repository",
            "--is-inside-work-tree",
            "--show-prefix",
        ],
        Bound::Short,
    )?;
    if located.code != Some(0) {
        return Err(GitError::NotARepository);
    }
    // Three lines: bare, inside a worktree, and the root's path below the top, which
    // is empty exactly at the top.
    let mut lines = located.stdout.splitn(3, |&b| b == b'\n');
    let (Some(bare), Some(inside), Some(prefix)) = (lines.next(), lines.next(), lines.next())
    else {
        return Err(GitError::MalformedOutput {
            operation: OPERATION,
        });
    };
    match (bare, inside) {
        (b"true", _) => Err(GitError::BareRepository),
        (b"false", b"true") if prefix == b"\n" => Ok(()),
        (b"false", b"true" | b"false") => Err(GitError::NotWorktreeRoot),
        _ => Err(GitError::MalformedOutput {
            operation: OPERATION,
        }),
    }
}

/// Checks that git resolved the same git directory and common directory as the
/// inspection made before it ran. They can differ only if git was steered by
/// something the inspection does not read, which is refused.
fn cross_check(git: &Git, layout: &Layout) -> Result<(), GitError> {
    let git_dir = reported_directory(git, &["rev-parse", "--absolute-git-dir"])?;
    let common = reported_directory(
        git,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    if git_dir == layout.git_dir && common == layout.common {
        Ok(())
    } else {
        Err(GitError::ExternalGitDir)
    }
}

/// A directory git prints on one line, canonicalized. A directory that does not
/// resolve is not this worktree's.
fn reported_directory(git: &Git, args: &[&str]) -> Result<PathBuf, GitError> {
    const OPERATION: &str = "rev-parse (git directory)";
    let printed = git.run(OPERATION, args, Bound::Short)?;
    if printed.code != Some(0) {
        return Err(GitError::Command {
            operation: OPERATION,
            code: printed.code,
        });
    }
    let line = printed
        .stdout
        .strip_suffix(b"\n")
        .ok_or(GitError::MalformedOutput {
            operation: OPERATION,
        })?;
    path_from_bytes(line)
        .and_then(|path| fs::canonicalize(path).ok())
        .ok_or(GitError::ExternalGitDir)
}

/// Resolves `HEAD`. A branch is unborn only when git says its ref does not exist; a
/// ref that exists but is broken, or names a missing object, is an error.
fn resolve_head(git: &Git) -> Result<Head, GitError> {
    let symbolic = git.run(
        "symbolic-ref",
        &["symbolic-ref", "-q", "HEAD"],
        Bound::Short,
    )?;
    let branch = match symbolic.code {
        Some(0) => Some(first_line(&symbolic.stdout)),
        // Exit code 1 with `-q`: `HEAD` is not a symbolic ref.
        Some(1) => None,
        _ => return Err(GitError::UnreadableHead),
    };
    let commit = git.run(
        "rev-parse (HEAD)",
        &["rev-parse", "-q", "--verify", "HEAD^{commit}"],
        Bound::Short,
    )?;
    if commit.code == Some(0) {
        let id =
            ObjectId::from_hex(first_line(&commit.stdout)).ok_or(GitError::MalformedOutput {
                operation: "rev-parse (HEAD)",
            })?;
        let branch = branch.map(|name| String::from_utf8_lossy(name).into_owned());
        return Ok(Head::Commit { id, branch });
    }
    let Some(Ok(branch)) = branch.map(std::str::from_utf8) else {
        return Err(GitError::UnreadableHead);
    };
    // `show-ref --exists` exits with 2 only when the ref does not exist.
    match git
        .run(
            "show-ref",
            &["show-ref", "--exists", "--end-of-options", branch],
            Bound::Short,
        )?
        .code
    {
        Some(2) => Ok(Head::Unborn {
            branch: branch.to_owned(),
        }),
        _ => Err(GitError::UnreadableHead),
    }
}

/// The bytes before the first newline.
fn first_line(output: &[u8]) -> &[u8] {
    output.split(|&b| b == b'\n').next().unwrap_or(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_ids_are_lowercase_hex_of_a_known_length() {
        let sha1 = "587be6b4c3f93f93c489c0111bba5596147a26cb";
        assert_eq!(ObjectId::from_hex(sha1.as_bytes()).unwrap().as_str(), sha1);
        assert!(ObjectId::from_hex("a".repeat(64).as_bytes()).is_some());
        for bad in [
            "",
            "587be6b",
            &sha1.to_uppercase(),
            &sha1.replace('5', "g"),
            &"a".repeat(41),
        ] {
            assert!(ObjectId::from_hex(bad.as_bytes()).is_none(), "{bad}");
        }
    }
}
