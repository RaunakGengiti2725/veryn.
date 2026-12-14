//! Checks, made before any git process runs, that everything git will read for a
//! worktree belongs to it, so the base cannot be filled from another repository.
//!
//! Exactly two layouts are accepted:
//!
//! 1. **Main worktree.** `<root>/.git` is a real directory with no `commondir` file.
//!    It is both the git directory and the common directory.
//! 2. **Linked worktree.** `<root>/.git` is a regular file naming an administrative
//!    directory `<common>/worktrees/<name>`, whose `commondir` file leads back to
//!    `<common>` and whose `gitdir` file points back at `<root>/.git`. The common
//!    directory is then outside the root by design; the back-pointer is what shows
//!    that repository created this worktree.
//!
//! Inside the accepted directories, everything a capture can cause git to read must
//! be a real directory or a regular file, never a symlink, FIFO or other special
//! file: `HEAD`, `config`, `config.worktree`, `packed-refs`, and every entry below
//! `refs`, `reftable` and `objects`, at any depth; in a linked worktree also every
//! entry of its administrative directory. A symlink there would let git follow it
//! into another repository; a FIFO would make git wait forever. The one exception is
//! a `HEAD` that is a symlink whose text starts with `refs/`, the form old
//! repositories use for a symbolic ref.
//!
//! `objects/info/alternates` must be absent or empty, even when it holds only
//! comments: nothing is parsed here.
//!
//! Refused as a consequence, although ordinary git accepts them: a `.git` that is a
//! symlink, `git init --separate-git-dir`, `git clone --shared` and
//! `git clone --reference` (alternates), a symlinked `config`, and the worktree of a
//! submodule as a capture root (its git directory lives in the parent repository).
//!
//! What this cannot see, and why that is acceptable:
//! - A hard link to another repository's object or pack file is indistinguishable
//!   from a copy. Objects are named by their content, so it adds nothing a copy
//!   would not.
//! - The layout is checked once, when the worktree is opened, not continuously. A
//!   process that rewrites the git directory during a capture is outside the trust
//!   model, as for every other tool that reads a repository.
//! - Files named by `include.path` in `config` may lie anywhere. Git parses them as
//!   configuration; none of the commands this crate runs executes anything from it.
//!
//! The walk counts entries and stops at [`MAX_CHECKED_ENTRIES`]. Only file types,
//! link texts and three small regular files are read.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::error::GitError;

/// Longest `.git`, `commondir` or `gitdir` pointer file that is read, in bytes.
const MAX_POINTER_BYTES: u64 = 4096;

/// Most entries of a git directory that are checked. A repository with more loose
/// objects and refs than this is refused as [`GitError::GitDirTooLarge`]; git itself
/// packs long before.
pub(crate) const MAX_CHECKED_ENTRIES: u64 = 2_000_000;

/// The git directory and common directory of an accepted worktree, canonical.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) git_dir: PathBuf,
    pub(crate) common: PathBuf,
}

/// Inspects the canonical `root`. See the module docs for what is accepted.
pub(crate) fn inspect(root: &Path) -> Result<Layout, GitError> {
    inspect_within(root, MAX_CHECKED_ENTRIES)
}

pub(crate) fn inspect_within(root: &Path, max_entries: u64) -> Result<Layout, GitError> {
    let dot_git = root.join(".git");
    let Ok(meta) = fs::symlink_metadata(&dot_git) else {
        return Err(without_dot_git(root));
    };
    let mut budget = max_entries;
    let layout = if meta.is_dir() {
        if fs::symlink_metadata(dot_git.join("commondir")).is_ok() {
            return Err(GitError::ExternalGitDir);
        }
        Layout {
            git_dir: dot_git.clone(),
            common: dot_git,
        }
    } else if meta.is_file() {
        let layout = linked(root, &dot_git)?;
        walk_real(&layout.git_dir, &mut budget, &GitError::ExternalGitDir)?;
        layout
    } else {
        return Err(GitError::ExternalGitDir);
    };
    check_common(&layout.common, &mut budget)?;
    Ok(layout)
}

/// The error for a root with no `.git`: below the top of some worktree, a bare
/// repository, or no repository at all. Decided without running git, which would
/// otherwise search parent directories.
fn without_dot_git(root: &Path) -> GitError {
    let inside = root
        .ancestors()
        .skip(1)
        .any(|above| fs::symlink_metadata(above.join(".git")).is_ok());
    if inside {
        return GitError::NotWorktreeRoot;
    }
    let is = |name: &str, directory: bool| {
        fs::metadata(root.join(name)).is_ok_and(|meta| meta.is_dir() == directory)
    };
    if is("HEAD", false) && is("objects", true) && is("refs", true) {
        GitError::BareRepository
    } else {
        GitError::NotARepository
    }
}

/// The layout a `.git` file names, when it is a linked worktree of the repository it
/// names.
fn linked(root: &Path, dot_git: &Path) -> Result<Layout, GitError> {
    let text = read_pointer(dot_git).ok_or(GitError::NotARepository)?;
    let named = text
        .strip_prefix(b"gitdir: ")
        .and_then(path_from_bytes)
        .ok_or(GitError::NotARepository)?;
    let external = || GitError::ExternalGitDir;
    let git_dir = fs::canonicalize(root.join(named)).map_err(|_| external())?;
    let worktrees = git_dir.parent().ok_or_else(external)?;
    let common = worktrees.parent().ok_or_else(external)?;
    if worktrees.file_name() != Some("worktrees".as_ref()) {
        return Err(external());
    }
    let leads_back = read_pointer(&git_dir.join("commondir"))
        .and_then(|text| path_from_bytes(&text))
        .and_then(|path| fs::canonicalize(git_dir.join(path)).ok())
        .is_some_and(|resolved| resolved == common);
    if !leads_back || !points_back(&git_dir.join("gitdir"), root) {
        return Err(external());
    }
    Ok(Layout {
        git_dir: git_dir.clone(),
        common: common.to_owned(),
    })
}

/// Whether the back-pointer file `pointer` of a linked worktree names `<root>/.git`.
/// A relative pointer (`worktree.useRelativePaths`) is relative to the directory
/// holding it, never to the working directory of this process.
pub(crate) fn points_back(pointer: &Path, root: &Path) -> bool {
    let Some(named) = read_pointer(pointer).and_then(|text| path_from_bytes(&text)) else {
        return false;
    };
    let Some(holder) = pointer.parent() else {
        return false;
    };
    let named = holder.join(named);
    named.file_name() == Some(".git".as_ref())
        && named
            .parent()
            .and_then(|parent| fs::canonicalize(parent).ok())
            .is_some_and(|parent| parent == root)
}

/// The one line of a small pointer file, without its line ending. `None` when the
/// path is not a regular file (it is never opened then), is too long, or is empty.
fn read_pointer(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_POINTER_BYTES {
        return None;
    }
    let mut text = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_POINTER_BYTES + 1).read_to_end(&mut text))
        .ok()?;
    if text.len() as u64 > MAX_POINTER_BYTES {
        return None;
    }
    while text
        .last()
        .is_some_and(|byte| matches!(byte, b'\n' | b'\r'))
    {
        text.pop();
    }
    (!text.is_empty() && !text.contains(&b'\n')).then_some(text)
}

/// Checks the parts of the common directory git reads for a capture.
fn check_common(common: &Path, budget: &mut u64) -> Result<(), GitError> {
    let kind = |name: &str| match fs::symlink_metadata(common.join(name)) {
        Ok(meta) => Ok(Some(meta.file_type())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(GitError::ExternalGitDir),
    };
    // A missing or malformed `HEAD` is git's to report.
    if let Some(head) = kind("HEAD")? {
        let legacy_symbolic_ref = head.is_symlink()
            && fs::read_link(common.join("HEAD"))
                .is_ok_and(|text| text.as_os_str().as_encoded_bytes().starts_with(b"refs/"));
        if !head.is_file() && !legacy_symbolic_ref {
            return Err(GitError::ExternalGitDir);
        }
    }
    for file in ["config", "config.worktree", "packed-refs"] {
        if kind(file)?.is_some_and(|kind| !kind.is_file()) {
            return Err(GitError::ExternalGitDir);
        }
    }
    for directory in ["refs", "reftable"] {
        match kind(directory)? {
            None => {}
            Some(kind) if kind.is_dir() => {
                walk_real(&common.join(directory), budget, &GitError::ExternalGitDir)?;
            }
            Some(_) => return Err(GitError::ExternalGitDir),
        }
    }

    let objects = common.join("objects");
    let foreign = GitError::ExternalObjectStore;
    if !fs::symlink_metadata(&objects).is_ok_and(|meta| meta.is_dir()) {
        return Err(foreign);
    }
    walk_real(&objects, budget, &foreign)?;
    match fs::symlink_metadata(objects.join("info/alternates")) {
        Ok(meta) if meta.len() == 0 => Ok(()),
        Ok(_) => Err(foreign),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(foreign),
    }
}

/// Requires every entry below the real directory `top`, at any depth, to be a real
/// directory or a regular file; anything else is `refusal`. Each entry costs one unit
/// of `budget`.
fn walk_real(top: &Path, budget: &mut u64, refusal: &GitError) -> Result<(), GitError> {
    // An explicit stack, so a deep tree cannot overflow the call stack.
    let mut pending = vec![top.to_owned()];
    while let Some(directory) = pending.pop() {
        let entries = fs::read_dir(&directory).map_err(|_| refusal.clone())?;
        for entry in entries {
            *budget = budget.checked_sub(1).ok_or(GitError::GitDirTooLarge)?;
            let entry = entry.map_err(|_| refusal.clone())?;
            // `DirEntry::file_type` does not follow symlinks.
            let kind = entry.file_type().map_err(|_| refusal.clone())?;
            if kind.is_dir() {
                pending.push(entry.path());
            } else if !kind.is_file() {
                return Err(refusal.clone());
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
pub(crate) fn path_from_bytes(bytes: &[u8]) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
}

#[cfg(not(unix))]
pub(crate) fn path_from_bytes(bytes: &[u8]) -> Option<PathBuf> {
    std::str::from_utf8(bytes).ok().map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    /// A fresh directory, removed when dropped even if the test fails.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let started = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_nanos());
            let name = format!(
                "veryn-git-unit-confine-{}-{started}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let path = fs::canonicalize(std::env::temp_dir()).unwrap().join(name);
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn file(&self, rel: &str, contents: &str) {
            let path = self.0.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// The shape of a git directory is enough here; git is never run.
    fn main_worktree() -> Scratch {
        let scratch = Scratch::new();
        scratch.file("r/.git/HEAD", "ref: refs/heads/main\n");
        scratch.file("r/.git/config", "");
        scratch.file("r/.git/refs/heads/main", "");
        scratch.file("r/.git/refs/tags/v1", "");
        scratch.file("r/.git/objects/ab/cd", "");
        scratch.file("r/.git/objects/pack/pack-1.pack", "");
        scratch
    }

    /// The walk counts every entry below `refs` and `objects` and stops at its bound.
    #[test]
    fn the_walk_is_bounded_by_an_entry_count() {
        let scratch = main_worktree();
        let root = scratch.0.join("r");
        let dot_git = root.join(".git");
        // refs: heads, heads/main, tags, tags/v1; objects: ab, ab/cd, pack, pack/...
        let accepted = Layout {
            git_dir: dot_git.clone(),
            common: dot_git,
        };
        assert_eq!(inspect_within(&root, 8), Ok(accepted.clone()));
        assert_eq!(inspect(&root), Ok(accepted));
        for too_few in [0, 1, 4, 7] {
            assert_eq!(
                inspect_within(&root, too_few),
                Err(GitError::GitDirTooLarge),
                "{too_few}"
            );
        }
    }

    #[test]
    fn a_root_without_dot_git_is_classified_without_git() {
        let scratch = main_worktree();
        let root = scratch.0.join("r");
        fs::create_dir_all(root.join("src/deep")).unwrap();
        for below in ["src", "src/deep", ".git", ".git/objects", ".git/refs/heads"] {
            assert_eq!(
                inspect(&root.join(below)),
                Err(GitError::NotWorktreeRoot),
                "{below}"
            );
        }
        scratch.file("bare.git/HEAD", "ref: refs/heads/main\n");
        fs::create_dir_all(scratch.0.join("bare.git/objects")).unwrap();
        fs::create_dir_all(scratch.0.join("bare.git/refs")).unwrap();
        assert_eq!(
            inspect(&scratch.0.join("bare.git")),
            Err(GitError::BareRepository)
        );
        fs::create_dir(scratch.0.join("plain")).unwrap();
        assert_eq!(
            inspect(&scratch.0.join("plain")),
            Err(GitError::NotARepository)
        );
        // A `.git` file that is not a pointer.
        scratch.file("odd/.git", "garbage\n");
        assert_eq!(
            inspect(&scratch.0.join("odd")),
            Err(GitError::NotARepository)
        );
    }

    /// A relative back-pointer is relative to the file holding it.
    #[test]
    fn a_relative_back_pointer_is_resolved_from_its_own_directory() {
        let scratch = Scratch::new();
        fs::create_dir_all(scratch.0.join("linked")).unwrap();
        scratch.file(
            "r/.git/worktrees/linked/gitdir",
            "../../../../linked/.git\n",
        );
        let pointer = scratch.0.join("r/.git/worktrees/linked/gitdir");
        let linked = scratch.0.join("linked");
        assert!(points_back(&pointer, &linked));
        assert!(!points_back(&pointer, &scratch.0.join("r")));
        scratch.file(
            "r/.git/worktrees/linked/gitdir",
            "../../../../linked/other\n",
        );
        assert!(!points_back(&pointer, &linked));
        scratch.file("r/.git/worktrees/linked/gitdir", "linked/.git\n");
        assert!(!points_back(&pointer, &linked));
    }
}
