//! Immutable snapshot capture from a directory (IMPLEMENTATION_PLAN.md §7.1, §7.13, §10 A2).
//!
//! [`from_dir`] reads every analyzed file and the policy file once into a [`Snapshot`].
//! Analysis never reads the filesystem afterwards (invariant I2).
//!
//! Each entry under the root is handled by the first rule that matches:
//! 1. A directory whose name is in `excluded_dir_names` is listed in
//!    [`Snapshot::excluded_dirs`] and not entered. Any other directory is entered.
//! 2. Any other entry is *relevant* if it is a symlink, its name ends in a declaration
//!    suffix, or its extension is analyzed or recognized. Irrelevant entries are neither
//!    read nor reported, so editing them never changes the snapshot.
//! 3. A relevant entry whose path is not valid UTF-8 is skipped as `NonUtf8Path`. One
//!    whose path is valid UTF-8 but not a [`RepoPath`] (it has a backslash) is skipped as
//!    `UnportablePath`.
//! 4. A symlink is skipped as `Symlink`. It is never followed.
//! 5. A declaration file is skipped as `DeclarationFile`, and recognized code with no
//!    frontend as `UnsupportedLanguage`. Neither is opened.
//! 6. An analyzed entry that is not a regular file (a socket, FIFO, or device) is skipped
//!    as `ReadError(NotRegularFile)` without being opened, since opening a FIFO blocks.
//! 7. An analyzed regular file is read once, at most the size cap plus one byte. Over the
//!    cap it is `TooLarge`; invalid UTF-8 is `NonUtf8`; an I/O error is `ReadError`.
//!    Otherwise its text is captured.
//!
//! Root boundary: the root is canonicalized first. Every directory is canonicalized
//! before it is listed, and every file before it is opened. A path that resolves outside
//! the root aborts the capture with [`CaptureError::OutsideRoot`]. An entry replaced
//! between that check and the read can still slip through; git-backed capture (B1),
//! which reads blobs instead of the worktree, removes that race.
//!
//! The policy path must name a regular file reached only through real directories: a
//! symlink anywhere on it is an error.
//!
//! [`project`] is the universal entry point beside [`from_dir`]. It lists every entry
//! with a route from an injected classifier and reads only grammar-route files; see its
//! module docs.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use veryn_core::id::{RepoPath, RepoPathError};
use veryn_core::snapshot::{
    CapturedPath, FileEntry, Language, PolicySource, ProjectSnapshotError, ReadErrorKind,
    SkipReason, Snapshot,
};

mod project;

pub use project::{Classifier, ProjectOptions, project, project_traced};

/// Default size cap: files larger than this are skipped as `TooLarge`. The spec's
/// "2 MB" (§10.4) is read as 2 MiB (IMPLEMENTATION_PLAN.md §19 A2).
pub const DEFAULT_MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Directories that are listed but never entered (IMPLEMENTATION_PLAN.md §7.1).
pub const DEFAULT_EXCLUDED_DIR_NAMES: [&str; 6] = [
    ".git",
    "node_modules",
    ".venv",
    "venv",
    "__pycache__",
    "target",
];

/// Fixed whitelist of source-code extensions for the strict [`from_dir`] capture.
/// Analyzed extensions take precedence. This list is not a complete language
/// inventory; use [`project`] with an injected classifier for complete project
/// coverage.
pub const RECOGNIZED_CODE_EXTENSIONS: [&str; 20] = [
    "ts", "mts", "cts", "tsx", "js", "jsx", "mjs", "cjs", "py", "sql", "vue", "svelte", "astro",
    "rb", "go", "java", "kt", "php", "cs", "rs",
];

/// TypeScript declaration suffixes, checked before the extension.
pub const DECLARATION_SUFFIXES: [&str; 3] = [".d.ts", ".d.mts", ".d.cts"];

/// What capture reads and lists. The CLI fills `analyzed_extensions` from the
/// registered frontends, so this crate never depends on `veryn-lang`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureOptions {
    /// Extension (without the dot, case-sensitive) to language, for files that are read.
    pub analyzed_extensions: BTreeMap<String, Language>,
    /// Extensions that are listed as `UnsupportedLanguage` unless analyzed.
    pub recognized_extensions: BTreeSet<String>,
    /// Directory names that are listed and not entered (exact, case-sensitive).
    pub excluded_dir_names: BTreeSet<String>,
    /// Largest file, in bytes, that is captured.
    pub max_file_bytes: u64,
}

impl CaptureOptions {
    /// The given analyzed extensions with the default recognized extensions, excluded
    /// directories, and size cap.
    pub fn with_analyzed<'a>(analyzed: impl IntoIterator<Item = (&'a str, Language)>) -> Self {
        Self {
            analyzed_extensions: analyzed
                .into_iter()
                .map(|(extension, language)| (extension.to_owned(), language))
                .collect(),
            recognized_extensions: RECOGNIZED_CODE_EXTENSIONS
                .iter()
                .map(|&extension| extension.to_owned())
                .collect(),
            excluded_dir_names: DEFAULT_EXCLUDED_DIR_NAMES
                .iter()
                .map(|&name| name.to_owned())
                .collect(),
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
        }
    }
}

/// Why a capture produced no snapshot.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CaptureError {
    /// The root could not be resolved.
    #[error("capture root cannot be resolved: {0}")]
    Root(io::ErrorKind),
    /// The root is not a directory.
    #[error("capture root is not a directory")]
    RootNotDirectory,
    /// A directory under the root could not be listed.
    #[error("cannot list directory '{path}': {kind}")]
    ReadDir {
        /// The directory, relative to the root (empty for the root itself).
        path: CapturedPath,
        /// The I/O error.
        kind: io::ErrorKind,
    },
    /// A path under the root resolved to a location outside it.
    #[error("'{path}' resolves outside the capture root")]
    OutsideRoot {
        /// The entry, relative to the root.
        path: CapturedPath,
    },
    /// The policy file could not be captured.
    #[error("policy file: {0}")]
    Policy(#[from] PolicyError),
    /// A project capture broke a [`ProjectSnapshot`](veryn_core::snapshot::ProjectSnapshot)
    /// invariant. Strict capture never returns it.
    #[error("project capture: {0}")]
    Project(#[from] ProjectSnapshotError),
}

/// Why the policy file could not be captured.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PolicyError {
    /// The policy file does not exist.
    #[error("not found")]
    Missing,
    /// The policy path passes through a symlink, or is one.
    #[error("'{at}' is a symlink")]
    Symlink {
        /// The first symlink on the path.
        at: CapturedPath,
    },
    /// A component before the last is not a directory.
    #[error("'{at}' is not a directory")]
    NotADirectory {
        /// The first such component.
        at: CapturedPath,
    },
    /// The policy path names something other than a regular file.
    #[error("not a regular file")]
    NotRegularFile,
    /// Larger than the capture size cap.
    #[error("larger than the capture size cap")]
    TooLarge,
    /// Not valid UTF-8.
    #[error("not valid UTF-8")]
    NonUtf8,
    /// Any other I/O error.
    #[error("cannot be read: {0}")]
    Read(io::ErrorKind),
}

/// Captures the directory tree at `root` and the policy file at `policy` (relative to
/// `root`). Directory entries are visited in byte order of their names.
pub fn from_dir(
    root: &Path,
    policy: &RepoPath,
    options: &CaptureOptions,
) -> Result<Snapshot, CaptureError> {
    from_dir_ordered(root, policy, options, &mut |names: &mut Vec<OsString>| {
        names.sort_by(|a, b| a.as_encoded_bytes().cmp(b.as_encoded_bytes()));
    })
}

/// [`from_dir`] with the order of each directory's entries chosen by `order`. Tests use
/// it to show the snapshot does not depend on enumeration order.
#[doc(hidden)]
pub fn from_dir_ordered(
    root: &Path,
    policy: &RepoPath,
    options: &CaptureOptions,
    order: &mut dyn FnMut(&mut Vec<OsString>),
) -> Result<Snapshot, CaptureError> {
    let root = fs::canonicalize(root).map_err(|e| CaptureError::Root(e.kind()))?;
    let root_meta = fs::metadata(&root).map_err(|e| CaptureError::Root(e.kind()))?;
    if !root_meta.is_dir() {
        return Err(CaptureError::RootNotDirectory);
    }
    let policy = capture_policy(&root, policy, options.max_file_bytes)?;

    let mut files = BTreeMap::new();
    let mut skipped = BTreeMap::new();
    let mut excluded_dirs = BTreeSet::new();
    // Depth-first with an explicit stack, so deep trees cannot overflow the call stack.
    let mut pending: Vec<(PathBuf, Vec<u8>)> = vec![(root.clone(), Vec::new())];
    while let Some((dir, dir_rel)) = pending.pop() {
        let read_dir_error = |kind| CaptureError::ReadDir {
            path: CapturedPath::from_bytes(&dir_rel),
            kind,
        };
        if !is_inside(&root, &dir).map_err(|e| read_dir_error(e.kind()))? {
            return Err(CaptureError::OutsideRoot {
                path: CapturedPath::from_bytes(&dir_rel),
            });
        }
        let mut names = list_names(&dir).map_err(|e| read_dir_error(e.kind()))?;
        order(&mut names);

        let mut subdirs = Vec::new();
        for name in names {
            let name_bytes = name.as_encoded_bytes();
            let rel = child_rel(&dir_rel, name_bytes);
            let path = dir.join(&name);
            let kind = match fs::symlink_metadata(&path) {
                Ok(meta) if meta.file_type().is_dir() => {
                    if is_excluded_dir(name_bytes, options) {
                        excluded_dirs.insert(CapturedPath::from_bytes(&rel));
                    } else {
                        subdirs.push((path, rel));
                    }
                    continue;
                }
                Ok(meta) => {
                    let file_type = meta.file_type();
                    if file_type.is_symlink() {
                        NonDirKind::Symlink
                    } else if file_type.is_file() {
                        NonDirKind::File
                    } else {
                        NonDirKind::Other
                    }
                }
                Err(e) => NonDirKind::Unreadable(read_error_kind(e.kind())),
            };
            match classify(&rel, name_bytes, kind, options) {
                Action::Ignore => {}
                Action::Skip(reason) => {
                    skipped.insert(CapturedPath::from_bytes(&rel), reason);
                }
                Action::Read(repo_path, language) => {
                    match read_analyzed(&root, &path, &rel, options.max_file_bytes)? {
                        Ok(text) => {
                            files.insert(repo_path, FileEntry::new(text, language));
                        }
                        Err(reason) => {
                            skipped.insert(CapturedPath::from_bytes(&rel), reason);
                        }
                    }
                }
            }
        }
        // Reversed, so the next pop takes this directory's first subdirectory.
        pending.extend(subdirs.into_iter().rev());
    }
    Ok(Snapshot::new(files, skipped, excluded_dirs, policy))
}

/// The names in `dir`, in the order the operating system returns them.
fn list_names(dir: &Path) -> io::Result<Vec<OsString>> {
    fs::read_dir(dir)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect()
}

/// `parent/name`, or `name` at the root.
fn child_rel(parent: &[u8], name: &[u8]) -> Vec<u8> {
    let mut rel = Vec::with_capacity(parent.len() + 1 + name.len());
    if !parent.is_empty() {
        rel.extend_from_slice(parent);
        rel.push(b'/');
    }
    rel.extend_from_slice(name);
    rel
}

/// Whether `path` canonicalizes to a location inside the canonical `root`.
fn is_inside(root: &Path, path: &Path) -> io::Result<bool> {
    Ok(fs::canonicalize(path)?.starts_with(root))
}

fn read_error_kind(kind: io::ErrorKind) -> ReadErrorKind {
    match kind {
        io::ErrorKind::PermissionDenied => ReadErrorKind::PermissionDenied,
        io::ErrorKind::NotFound => ReadErrorKind::NotFound,
        _ => ReadErrorKind::Other,
    }
}

/// The contents of a file read at most `max + 1` bytes deep.
enum Contents {
    Text(String),
    TooLarge,
    NonUtf8,
    NotRegularFile,
}

/// The raw bytes of a file read at most `max + 1` bytes deep.
enum Bounded {
    Bytes(Vec<u8>),
    TooLarge,
    NotRegularFile,
}

/// Opens `path` once and reads at most `max + 1` bytes. The caller has already checked
/// with `symlink_metadata` that it is a regular file; the check on the open handle
/// catches a replacement in between.
fn read_bounded_bytes(path: &Path, max: u64) -> io::Result<Bounded> {
    let file = File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Ok(Bounded::NotRegularFile);
    }
    let capacity = usize::try_from(meta.len().min(max)).unwrap_or(0);
    let mut bytes = Vec::with_capacity(capacity);
    file.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Ok(Bounded::TooLarge);
    }
    Ok(Bounded::Bytes(bytes))
}

/// [`read_bounded_bytes`], then decoded as UTF-8.
fn read_bounded(path: &Path, max: u64) -> io::Result<Contents> {
    Ok(match read_bounded_bytes(path, max)? {
        Bounded::Bytes(bytes) => match String::from_utf8(bytes) {
            Ok(text) => Contents::Text(text),
            Err(_) => Contents::NonUtf8,
        },
        Bounded::TooLarge => Contents::TooLarge,
        Bounded::NotRegularFile => Contents::NotRegularFile,
    })
}

/// Rule 7: reads an analyzed regular file after checking it is inside the root.
fn read_analyzed(
    root: &Path,
    path: &Path,
    rel: &[u8],
    max: u64,
) -> Result<Result<String, SkipReason>, CaptureError> {
    match is_inside(root, path) {
        Ok(true) => {}
        Ok(false) => {
            return Err(CaptureError::OutsideRoot {
                path: CapturedPath::from_bytes(rel),
            });
        }
        Err(e) => return Ok(Err(SkipReason::ReadError(read_error_kind(e.kind())))),
    }
    Ok(match read_bounded(path, max) {
        Ok(Contents::Text(text)) => Ok(text),
        Ok(Contents::TooLarge) => Err(SkipReason::TooLarge),
        Ok(Contents::NonUtf8) => Err(SkipReason::NonUtf8),
        Ok(Contents::NotRegularFile) => Err(SkipReason::ReadError(ReadErrorKind::NotRegularFile)),
        Err(e) => Err(SkipReason::ReadError(read_error_kind(e.kind()))),
    })
}

/// Reads the policy file, refusing a symlink anywhere on its path.
fn capture_policy(root: &Path, policy: &RepoPath, max: u64) -> Result<PolicySource, CaptureError> {
    let segments: Vec<&str> = policy.as_str().split('/').collect();
    let mut path = root.to_path_buf();
    for (index, segment) in segments.iter().enumerate() {
        path.push(segment);
        let at = || CapturedPath::from_bytes(segments[..=index].join("/").as_bytes());
        let meta = fs::symlink_metadata(&path).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => PolicyError::Missing,
            kind => PolicyError::Read(kind),
        })?;
        let file_type = meta.file_type();
        if file_type.is_symlink() {
            return Err(PolicyError::Symlink { at: at() }.into());
        }
        let last = index + 1 == segments.len();
        if !last && !file_type.is_dir() {
            return Err(PolicyError::NotADirectory { at: at() }.into());
        }
        if last && !file_type.is_file() {
            return Err(PolicyError::NotRegularFile.into());
        }
    }
    let inside = is_inside(root, &path).map_err(|e| PolicyError::Read(e.kind()))?;
    if !inside {
        return Err(CaptureError::OutsideRoot {
            path: CapturedPath::from_bytes(policy.as_str().as_bytes()),
        });
    }
    match read_bounded(&path, max).map_err(|e| PolicyError::Read(e.kind()))? {
        Contents::Text(text) => Ok(PolicySource::new(policy.clone(), text)),
        Contents::TooLarge => Err(PolicyError::TooLarge.into()),
        Contents::NonUtf8 => Err(PolicyError::NonUtf8.into()),
        Contents::NotRegularFile => Err(PolicyError::NotRegularFile.into()),
    }
}

/// What a non-directory entry is, from `symlink_metadata` (never following links).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NonDirKind {
    File,
    Symlink,
    /// A socket, FIFO, or device.
    Other,
    /// `symlink_metadata` failed, for example because the entry just disappeared.
    Unreadable(ReadErrorKind),
}

/// What to do with a non-directory entry (rules 2–7 of the module docs, minus reading).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Action {
    Ignore,
    Skip(SkipReason),
    Read(RepoPath, Language),
}

/// Rule 1: whether a directory with this name is excluded.
fn is_excluded_dir(name: &[u8], options: &CaptureOptions) -> bool {
    options
        .excluded_dir_names
        .iter()
        .any(|excluded| excluded.as_bytes() == name)
}

/// What a file's name says about it (rule 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileRole {
    Declaration,
    Analyzed(Language),
    Unsupported,
    Irrelevant,
}

/// The role of a file named `name`. The extension is what follows the last `.`, unless
/// that `.` starts the name (`.ts` has no extension), and matching is case-sensitive.
fn file_role(name: &[u8], options: &CaptureOptions) -> FileRole {
    if DECLARATION_SUFFIXES
        .iter()
        .any(|suffix| name.ends_with(suffix.as_bytes()))
    {
        return FileRole::Declaration;
    }
    let Some(dot) = name.iter().rposition(|&b| b == b'.') else {
        return FileRole::Irrelevant;
    };
    if dot == 0 {
        return FileRole::Irrelevant;
    }
    let Ok(extension) = std::str::from_utf8(&name[dot + 1..]) else {
        return FileRole::Irrelevant;
    };
    if let Some(&language) = options.analyzed_extensions.get(extension) {
        FileRole::Analyzed(language)
    } else if options.recognized_extensions.contains(extension) {
        FileRole::Unsupported
    } else {
        FileRole::Irrelevant
    }
}

/// Rules 2–6 for a non-directory entry with relative path `rel` and final name `name`.
fn classify(rel: &[u8], name: &[u8], kind: NonDirKind, options: &CaptureOptions) -> Action {
    let role = file_role(name, options);
    if role == FileRole::Irrelevant && kind != NonDirKind::Symlink {
        return Action::Ignore;
    }
    let path = match RepoPath::from_bytes(rel) {
        Ok(path) => path,
        Err(RepoPathError::NonUtf8) => return Action::Skip(SkipReason::NonUtf8Path),
        Err(_) => return Action::Skip(SkipReason::UnportablePath),
    };
    match (kind, role) {
        (NonDirKind::Symlink, _) => Action::Skip(SkipReason::Symlink),
        (_, FileRole::Irrelevant) => Action::Ignore,
        (_, FileRole::Declaration) => Action::Skip(SkipReason::DeclarationFile),
        (_, FileRole::Unsupported) => Action::Skip(SkipReason::UnsupportedLanguage),
        (NonDirKind::File, FileRole::Analyzed(language)) => Action::Read(path, language),
        (NonDirKind::Other, FileRole::Analyzed(_)) => {
            Action::Skip(SkipReason::ReadError(ReadErrorKind::NotRegularFile))
        }
        (NonDirKind::Unreadable(kind), FileRole::Analyzed(_)) => {
            Action::Skip(SkipReason::ReadError(kind))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> CaptureOptions {
        CaptureOptions::with_analyzed([
            ("ts", Language::TypeScript),
            ("mts", Language::TypeScript),
            ("cts", Language::TypeScript),
        ])
    }

    fn name_of(rel: &[u8]) -> &[u8] {
        rel.rsplit(|&b| b == b'/').next().unwrap()
    }

    fn read(path: &str) -> Action {
        Action::Read(RepoPath::new(path).unwrap(), Language::TypeScript)
    }

    #[test]
    fn classification_follows_the_documented_precedence() {
        use NonDirKind::{File, Other, Symlink, Unreadable};
        use SkipReason::{
            DeclarationFile, NonUtf8Path, ReadError, UnportablePath, UnsupportedLanguage,
        };
        let cases: Vec<(&[u8], NonDirKind, Action)> = vec![
            // Analyzed, declaration, recognized, irrelevant.
            (b"src/a.ts", File, read("src/a.ts")),
            (b"src/a.mts", File, read("src/a.mts")),
            (b"src/a.d.ts", File, Action::Skip(DeclarationFile)),
            (b"src/a.d.mts", File, Action::Skip(DeclarationFile)),
            (b"src/a.d.cts", File, Action::Skip(DeclarationFile)),
            (b"a.py", File, Action::Skip(UnsupportedLanguage)),
            (b"ui/a.vue", File, Action::Skip(UnsupportedLanguage)),
            (b"README.md", File, Action::Ignore),
            (b"policy.toml", File, Action::Ignore),
            (b".ts", File, Action::Ignore),
            (b"x.", File, Action::Ignore),
            (b"A.TS", File, Action::Ignore),
            // Path problems come before the file's role.
            (b"a\\b.d.ts", File, Action::Skip(UnportablePath)),
            (b"a\\b.py", File, Action::Skip(UnportablePath)),
            (b"a\\b.ts", File, Action::Skip(UnportablePath)),
            (b"dir\\x/inner.ts", File, Action::Skip(UnportablePath)),
            (b"dir\\x/README.md", File, Action::Ignore),
            (b"\xff.py", File, Action::Skip(NonUtf8Path)),
            (b"\xff\\.ts", File, Action::Skip(NonUtf8Path)),
            (b"\xff/README.md", File, Action::Ignore),
            // Every symlink is listed, whatever its name; path problems still come first.
            (b"alias.ts", Symlink, Action::Skip(SkipReason::Symlink)),
            (b"notes", Symlink, Action::Skip(SkipReason::Symlink)),
            (b"a\\link", Symlink, Action::Skip(UnportablePath)),
            (b"\xfflink", Symlink, Action::Skip(NonUtf8Path)),
            // Non-regular files are never opened.
            (
                b"sock.ts",
                Other,
                Action::Skip(ReadError(ReadErrorKind::NotRegularFile)),
            ),
            (b"sock.py", Other, Action::Skip(UnsupportedLanguage)),
            (b"x.sock", Other, Action::Ignore),
            // An entry whose metadata could not be read.
            (
                b"gone.ts",
                Unreadable(ReadErrorKind::NotFound),
                Action::Skip(ReadError(ReadErrorKind::NotFound)),
            ),
            (
                b"gone.md",
                Unreadable(ReadErrorKind::NotFound),
                Action::Ignore,
            ),
        ];
        for (rel, kind, expected) in cases {
            assert_eq!(
                classify(rel, name_of(rel), kind, &options()),
                expected,
                "{:?} {kind:?}",
                CapturedPath::from_bytes(rel)
            );
        }
    }

    #[test]
    fn analyzed_extensions_take_precedence_over_recognized_ones() {
        let options = options();
        assert!(options.recognized_extensions.contains("ts"));
        assert_eq!(
            classify(b"a.ts", b"a.ts", NonDirKind::File, &options),
            read("a.ts")
        );
        let without_ts = CaptureOptions::with_analyzed([]);
        assert_eq!(
            classify(b"a.ts", b"a.ts", NonDirKind::File, &without_ts),
            Action::Skip(SkipReason::UnsupportedLanguage)
        );
    }

    #[test]
    fn excluded_directories_match_the_exact_name() {
        let options = options();
        for name in DEFAULT_EXCLUDED_DIR_NAMES {
            assert!(is_excluded_dir(name.as_bytes(), &options), "{name}");
        }
        for name in ["Node_Modules", "node_modules2", "src", ".gitx", ""] {
            assert!(!is_excluded_dir(name.as_bytes(), &options), "{name}");
        }
    }
}
