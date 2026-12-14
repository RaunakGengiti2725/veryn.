//! Why a git capture produced nothing.

use std::io;

use veryn_core::snapshot::{CapturedPath, ProjectSnapshotError};
use veryn_store::capture::CaptureError;

use crate::repo::ObjectId;

/// Why a git capture produced nothing. No variant carries git's own message text, which
/// is localized and holds absolute paths.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GitError {
    /// The root could not be resolved, or the worktree could not be captured. These are
    /// the errors of directory capture, unchanged.
    #[error(transparent)]
    Capture(#[from] CaptureError),
    /// No `git` binary was found in the absolute entries of `PATH` outside the capture
    /// root, or it could not be started.
    #[error("cannot run git: {0}")]
    GitUnavailable(io::ErrorKind),
    /// The only `git` on `PATH` is inside the capture root, where the repository could
    /// have put it, so it is not run.
    #[error("git was found only inside the capture root, and is not run from there")]
    GitInsideRoot,
    /// The installed git is older than 2.45, or its version cannot be read.
    #[error("git 2.45 or newer is required")]
    UnsupportedGit,
    /// A git process did not finish by its deadline and was killed. A repository can
    /// cause this, for example with a FIFO where git expects a file.
    #[error("git {operation} did not finish in time")]
    Timeout {
        /// What was being read.
        operation: &'static str,
    },
    /// The `HEAD` tree has more entries than capture lists.
    #[error("the HEAD tree has more entries than capture accepts")]
    TreeTooLarge,
    /// A git command printed more than this crate keeps in memory.
    #[error("git printed more output than capture accepts")]
    OutputTooLarge,
    /// The root is not inside a repository that git agrees to open.
    #[error("not a git repository")]
    NotARepository,
    /// The repository has no worktree.
    #[error("bare repository: there is no worktree to capture")]
    BareRepository,
    /// The root is inside a repository but is not the top of its worktree.
    #[error("capture root is not the top of a git worktree")]
    NotWorktreeRoot,
    /// The git directory of this worktree is not provably its own: `.git` is a symlink
    /// or names another repository, it is a linked worktree the named repository does
    /// not point back to, or `HEAD`, a configuration file or a ref is a symlink. A
    /// submodule's worktree is refused for the same reason.
    #[error("the git directory of this worktree lies outside it")]
    ExternalGitDir,
    /// Objects could come from another repository: something in the object directory
    /// is a symlink, or it lists alternates.
    #[error("the object store borrows from outside this repository")]
    ExternalObjectStore,
    /// Something git would read in the git directory is a FIFO, socket or device, or a
    /// directory that cannot be listed.
    #[error("'{path}' in the git directory is unreadable or not a file or directory")]
    UnsupportedGitDirEntry {
        /// The entry, relative to the repository's common git directory. Bytes that
        /// are not UTF-8 are replaced.
        path: String,
    },
    /// The git directory holds more entries than are checked for symlinks.
    #[error("the git directory has too many entries to check")]
    GitDirTooLarge,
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
    /// The `HEAD` tree has a path no checkout could create: an empty, `.` or `..`
    /// segment, or the same path twice.
    #[error("tree entry '{0}' has a path no checkout can create")]
    TreePath(CapturedPath),
    /// The `HEAD` tree has an entry that is not a file, a symlink or a submodule.
    #[error("tree entry '{path}' has unsupported mode {mode}")]
    UnsupportedTreeEntry {
        /// The entry.
        path: CapturedPath,
        /// Its mode, as git prints it.
        mode: String,
    },
    /// An object the `HEAD` tree lists is missing, corrupt, not a blob, or not of the
    /// listed size.
    #[error("object {0} cannot be read as the blob its tree lists")]
    Object(ObjectId),
    /// The entries of the `HEAD` tree do not form a snapshot.
    #[error("HEAD tree: {0}")]
    BaseTree(ProjectSnapshotError),
}

fn exit_text(code: Option<i32>) -> String {
    match code {
        Some(code) => format!("exit code {code}"),
        None => "a signal".to_owned(),
    }
}
