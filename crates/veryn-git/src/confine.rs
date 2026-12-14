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
//! be a real directory or a regular file: `HEAD`, `config`, `config.worktree`,
//! `packed-refs`, `shallow`, `info/grafts`, and every entry below `refs`, `reftable`
//! and `objects`, at any depth. A linked worktree's administrative directory holds
//! its own `HEAD`, `config.worktree` and refs, which are checked the same way; its
//! other entries, which git does not read for a capture (the socket of a running
//! fsmonitor daemon, for one), are left alone.
//!
//! - A **symlink** there would let git follow it into another repository:
//!   [`GitError::ExternalGitDir`], or [`GitError::ExternalObjectStore`] below
//!   `objects`. The one exception is a `HEAD` that is a symlink whose text is a ref
//!   name below `refs/` with only ordinary segments, the form old repositories use
//!   for a symbolic ref.
//! - A **FIFO, socket or device**, or a directory that cannot be listed, would make
//!   git wait forever or fail obscurely: [`GitError::UnsupportedGitDirEntry`], which
//!   names the entry.
//!
//! `objects/info/alternates` must be absent or empty, even when it holds only
//! comments: nothing is parsed here.
//!
//! Refused as a consequence, although ordinary git accepts them: a `.git` that is a
//! symlink, `git init --separate-git-dir`, `git clone --shared` and
//! `git clone --reference` (alternates), a symlinked `config`, checkouts made by
//! tools that symlink `objects`, `refs` or `config` into a shared store (Android's
//! `repo`, `git-new-workdir`), and the worktree of a submodule as a capture root
//! (its git directory lives in the parent repository).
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
//! Files this inspection does not cover can still make git block; the deadline of
//! each git process is the answer to those.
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
        // Only what git reads there for a capture. The directory also holds things
        // git never reads for one, such as the socket of a running fsmonitor daemon.
        check_references(&layout.git_dir, &layout.common, &mut budget)?;
        layout
    } else {
        return Err(GitError::ExternalGitDir);
    };
    check_references(&layout.common, &layout.common, &mut budget)?;
    check_objects(&layout.common, &mut budget)?;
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

/// What is at a path, without following a link.
enum Kind {
    Absent,
    File,
    Directory,
    Link,
    /// A FIFO, socket or device, or something whose type cannot be read.
    Special,
}

fn kind_of(path: &Path) -> Kind {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Kind::File,
        Ok(meta) if meta.is_dir() => Kind::Directory,
        Ok(meta) if meta.file_type().is_symlink() => Kind::Link,
        Ok(_) => Kind::Special,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Kind::Absent,
        Err(_) => Kind::Special,
    }
}

/// The error for an entry that is neither a link nor usable: its path below the
/// common directory, so the message never holds an absolute path.
fn unsupported(common: &Path, path: &Path) -> GitError {
    let relative = path.strip_prefix(common).unwrap_or(path);
    GitError::UnsupportedGitDirEntry {
        path: relative.to_string_lossy().into_owned(),
    }
}

/// Whether the text of a `HEAD` symlink is a ref name as old repositories wrote it:
/// below `refs/`, every segment an ordinary name. Anything else (`refs/../../x`)
/// would be followed out of the repository.
fn is_legacy_symbolic_ref(text: &[u8]) -> bool {
    text.starts_with(b"refs/")
        && text
            .split(|&byte| byte == b'/')
            .all(|segment| !matches!(segment, b"" | b"." | b".."))
}

/// Files git reads from a git directory for a capture, besides `HEAD`. Each must be
/// absent or a regular file. `shallow` and `info/grafts` rewrite commit parents; git
/// opens them whenever it reads a commit.
const READ_FILES: [&str; 5] = [
    "config",
    "config.worktree",
    "packed-refs",
    "shallow",
    "info/grafts",
];

/// Checks `HEAD`, the files of [`READ_FILES`] and everything below `refs` and
/// `reftable` in `directory`: the common directory, or the administrative directory
/// of a linked worktree, which holds that worktree's own `HEAD` and refs.
fn check_references(directory: &Path, common: &Path, budget: &mut u64) -> Result<(), GitError> {
    let external = GitError::ExternalGitDir;
    // A missing or malformed `HEAD` is git's to report.
    let head = directory.join("HEAD");
    match kind_of(&head) {
        Kind::Absent | Kind::File => {}
        Kind::Link => {
            let legacy = fs::read_link(&head)
                .is_ok_and(|text| is_legacy_symbolic_ref(text.as_os_str().as_encoded_bytes()));
            if !legacy {
                return Err(external);
            }
        }
        Kind::Directory | Kind::Special => return Err(unsupported(common, &head)),
    }
    // `info` first, so `info/grafts` is not examined through a link.
    match kind_of(&directory.join("info")) {
        Kind::Absent | Kind::Directory => {}
        Kind::Link => return Err(external),
        Kind::File | Kind::Special => return Err(unsupported(common, &directory.join("info"))),
    }
    for file in READ_FILES {
        let path = directory.join(file);
        match kind_of(&path) {
            Kind::Absent | Kind::File => {}
            Kind::Link => return Err(external),
            Kind::Directory | Kind::Special => return Err(unsupported(common, &path)),
        }
    }
    for name in ["refs", "reftable"] {
        let path = directory.join(name);
        match kind_of(&path) {
            Kind::Absent => {}
            Kind::Directory => walk_real(&path, common, budget, &external)?,
            Kind::Link => return Err(external),
            Kind::File | Kind::Special => return Err(unsupported(common, &path)),
        }
    }
    Ok(())
}

/// Checks the object store of the common directory.
fn check_objects(common: &Path, budget: &mut u64) -> Result<(), GitError> {
    let foreign = GitError::ExternalObjectStore;
    let objects = common.join("objects");
    match kind_of(&objects) {
        Kind::Directory => walk_real(&objects, common, budget, &foreign)?,
        Kind::Link => return Err(foreign),
        Kind::Absent | Kind::File | Kind::Special => return Err(unsupported(common, &objects)),
    }
    // The walk has shown this is a regular file if it exists. Any content is
    // refused, comments included: nothing is parsed here.
    let borrows =
        fs::symlink_metadata(objects.join("info/alternates")).is_ok_and(|meta| meta.len() > 0);
    if borrows { Err(foreign) } else { Ok(()) }
}

/// Requires every entry below the real directory `top`, at any depth, to be a real
/// directory or a regular file. A symlink is `link`; a special file, or a directory
/// that cannot be listed, is [`GitError::UnsupportedGitDirEntry`]. Each entry costs
/// one unit of `budget`.
fn walk_real(top: &Path, common: &Path, budget: &mut u64, link: &GitError) -> Result<(), GitError> {
    // An explicit stack, so a deep tree cannot overflow the call stack.
    let mut pending = vec![top.to_owned()];
    while let Some(directory) = pending.pop() {
        let entries = fs::read_dir(&directory).map_err(|_| unsupported(common, &directory))?;
        for entry in entries {
            *budget = budget.checked_sub(1).ok_or(GitError::GitDirTooLarge)?;
            let entry = entry.map_err(|_| unsupported(common, &directory))?;
            // `DirEntry::file_type` does not follow symlinks.
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => pending.push(entry.path()),
                Ok(kind) if kind.is_file() => {}
                Ok(kind) if kind.is_symlink() => return Err(link.clone()),
                _ => return Err(unsupported(common, &entry.path())),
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
