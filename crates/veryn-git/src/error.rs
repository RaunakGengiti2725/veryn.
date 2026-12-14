//! Why a git capture produced nothing.

use std::io;

use veryn_store::capture::CaptureError;

/// Why a git capture produced nothing. No variant carries git's own message text, which
/// is localized and holds absolute paths.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GitError {
    /// The root could not be resolved, or the worktree could not be captured. These are
    /// the errors of directory capture, unchanged.
    #[error(transparent)]
    Capture(#[from] CaptureError),
    /// The `git` binary could not be started.
    #[error("cannot run git: {0}")]
    GitUnavailable(io::ErrorKind),
    /// The root is not inside a repository that git agrees to open.
    #[error("not a git repository")]
    NotARepository,
    /// The repository has no worktree.
    #[error("bare repository: there is no worktree to capture")]
    BareRepository,
    /// The root is inside a repository but is not the top of its worktree.
    #[error("capture root is not the top of a git worktree")]
    NotWorktreeRoot,
    /// `HEAD` names neither a commit nor a branch that does not exist yet.
    #[error("HEAD cannot be resolved to a commit")]
    UnreadableHead,
    /// A git command failed.
    #[error("git {operation} failed with {}", exit_text(*.code))]
    Command {
        /// What was being read.
        operation: &'static str,
        /// The exit code, or `None` when a signal ended the process.
        code: Option<i32>,
    },
    /// A git command printed something this crate does not understand.
    #[error("git {operation} printed unexpected output")]
    MalformedOutput {
        /// What was being read.
        operation: &'static str,
    },
}

fn exit_text(code: Option<i32>) -> String {
    match code {
        Some(code) => format!("exit code {code}"),
        None => "a signal".to_owned(),
    }
}
