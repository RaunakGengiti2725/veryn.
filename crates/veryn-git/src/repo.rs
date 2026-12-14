//! Repository discovery and `HEAD` resolution.

use std::fmt;
use std::fs;
use std::path::Path;

use veryn_store::capture::CaptureError;

use crate::confine::{self, Layout, path_from_bytes};
use crate::error::GitError;
use crate::git::{Git, Runtime};

/// A git object name: 40 (SHA-1) or 64 (SHA-256) lowercase hex digits.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
        let layout = confine::inspect(&root, confine::MAX_CHECKED_ENTRIES)?;
        let git = Git::new(root, runtime)?;
        git.check_version()?;
        locate(&git, &layout)?;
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

/// Asks git, in one command, whether the root is the top of a worktree and which git
/// directory and common directory it uses, and requires the answers of the
/// inspection made before git ran. They can differ only if git was steered by
/// something the inspection does not read (`core.bare`, `core.worktree`), which is
/// refused.
///
/// The five answers are five lines. A root whose path holds a newline prints more
/// and is refused as unintelligible output.
fn locate(git: &Git, layout: &Layout) -> Result<(), GitError> {
    const OPERATION: &str = "rev-parse (locate)";
    let malformed = GitError::MalformedOutput {
        operation: OPERATION,
    };
    let located = git.run(
        OPERATION,
        &[
            "rev-parse",
            "--is-bare-repository",
            "--is-inside-work-tree",
            "--show-prefix",
            "--absolute-git-dir",
            "--path-format=absolute",
            "--git-common-dir",
        ],
    )?;
    if located.code != Some(0) {
        return Err(GitError::NotARepository);
    }
    let lines: Vec<&[u8]> = located.stdout.split(|&b| b == b'\n').collect();
    let [bare, inside, prefix, git_dir, common, b""] = lines.as_slice() else {
        return Err(malformed);
    };
    let same = |printed: &[u8], inspected: &Path| {
        path_from_bytes(printed)
            .and_then(|path| fs::canonicalize(path).ok())
            .is_some_and(|path| path == inspected)
    };
    match (*bare, *inside) {
        (b"true", _) => Err(GitError::BareRepository),
        (b"false", b"true") if prefix.is_empty() => {
            if same(git_dir, &layout.git_dir) && same(common, &layout.common) {
                Ok(())
            } else {
                Err(GitError::ExternalGitDir)
            }
        }
        (b"false", b"true" | b"false") => Err(GitError::NotWorktreeRoot),
        _ => Err(malformed),
    }
}

/// Resolves `HEAD`. A branch is unborn only when git says its ref does not exist; a
/// ref that exists but is broken, or names a missing object, is an error.
fn resolve_head(git: &Git) -> Result<Head, GitError> {
    let symbolic = git.run("symbolic-ref", &["symbolic-ref", "-q", "HEAD"])?;
    let branch = match symbolic.code {
        Some(0) => Some(first_line(&symbolic.stdout)),
        // Exit code 1 with `-q`: `HEAD` is not a symbolic ref.
        Some(1) => None,
        _ => return Err(GitError::UnreadableHead),
    };
    let commit = git.run(
        "rev-parse (HEAD)",
        &["rev-parse", "-q", "--verify", "HEAD^{commit}"],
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
