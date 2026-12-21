//! Universal whole-project capture (spec §5.1, §10.4).
//!
//! [`project`] walks the root once and returns one immutable [`ProjectSnapshot`]. Each
//! entry under the root is handled by the first rule that matches:
//! 1. A directory whose name is in `excluded_dir_names` is listed as excluded and not
//!    entered. Any other real directory is entered.
//! 2. The policy file itself is not listed: it is captured once, before the walk.
//! 3. A path that is not valid UTF-8, or not portable (a backslash), is listed as an
//!    invalid path. It is never classified or opened.
//! 4. Every other entry gets a route: the classifier's claim, else an unsupported
//!    language by suffix, else an exact non-source name, else unknown with its suffix.
//!    The classifier is called exactly once per such entry.
//! 5. A symlink is listed with its route and never followed.
//! 6. A grammar-route entry that is not a regular file (socket, FIFO, device), or whose
//!    metadata cannot be read, is listed as a read error without being opened.
//! 7. A grammar-route regular file is opened once and read at most `cap + 1` bytes.
//!    Over the cap it is listed as too large; otherwise its raw bytes are captured.
//! 8. Every other route (declaration, unsupported, non-source, unknown) is listed and
//!    never opened, whatever kind of entry it is.
//!
//! Policy: only the root `policy.toml` may be absent, which yields no policy. Any other
//! missing path, a symlink anywhere on the path (dangling or not), a non-regular file,
//! an oversized or non-UTF-8 file, or a read failure is an error. Empty or malformed
//! UTF-8 text is captured as is; validation happens later.
//!
//! Root boundary, the size cap, and the read-once rule are those of [`super::from_dir`].
//! The root is canonicalized, every directory is checked before it is listed and every
//! file before it is opened, and a path that resolves outside the root aborts the
//! capture with [`CaptureError::OutsideRoot`].

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use veryn_core::id::RepoPath;
use veryn_core::snapshot::project::{
    DEFAULT_POLICY_PATH, InvalidPathReason, UnreadReason, route_for,
};
use veryn_core::snapshot::{
    CapturedPath, GrammarId, PolicySource, ProjectEntry, ProjectSnapshot, ReadErrorKind, Route,
    SourceFile,
};

use super::{
    Bounded, CaptureError, DEFAULT_EXCLUDED_DIR_NAMES, DEFAULT_MAX_FILE_BYTES, NonDirKind,
    PolicyError, capture_policy, child_rel, is_inside, list_names, read_bounded_bytes,
    read_error_kind,
};

pub use veryn_core::snapshot::project::Classifier;

mod ordered;

/// What [`project`] reads and lists.
#[derive(Clone)]
pub struct ProjectOptions {
    /// Claims grammar and declaration routes. Injected so this crate never depends on
    /// a parser registry.
    pub classifier: Arc<Classifier>,
    /// Directory names that are listed and not entered (exact, case-sensitive).
    pub excluded_dir_names: BTreeSet<String>,
    /// Largest file, in bytes, that is captured.
    pub max_file_bytes: u64,
}

impl ProjectOptions {
    /// The given classifier with the default excluded directories and size cap.
    pub fn new(classifier: Arc<Classifier>) -> Self {
        Self {
            classifier,
            excluded_dir_names: DEFAULT_EXCLUDED_DIR_NAMES
                .iter()
                .map(|&name| name.to_owned())
                .collect(),
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
        }
    }
}

impl fmt::Debug for ProjectOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProjectOptions")
            .field("excluded_dir_names", &self.excluded_dir_names)
            .field("max_file_bytes", &self.max_file_bytes)
            .finish_non_exhaustive()
    }
}

/// Captures the project at `root` with the policy at `policy` (relative to `root`).
/// Directory entries are visited in byte order of their names.
pub fn project(
    root: &Path,
    policy: &RepoPath,
    options: &ProjectOptions,
) -> Result<ProjectSnapshot, CaptureError> {
    walk(
        root,
        policy,
        options,
        &mut |names: &mut Vec<OsString>| {
            names.sort_by(|a, b| a.as_encoded_bytes().cmp(b.as_encoded_bytes()));
        },
        Reads::Ordered,
    )
}

/// [`project`] with each directory's entry order chosen by `order`, and `opened` called
/// with the relative path of every file the walk opens, just before it opens it. The
/// policy is reported once, after it was read. Tests use it to show the snapshot does
/// not depend on enumeration order and that no entry is opened twice or out of route.
#[doc(hidden)]
pub fn project_traced(
    root: &Path,
    policy: &RepoPath,
    options: &ProjectOptions,
    order: &mut dyn FnMut(&mut Vec<OsString>),
    opened: &mut dyn FnMut(&[u8]),
) -> Result<ProjectSnapshot, CaptureError> {
    walk(root, policy, options, order, Reads::Traced(opened))
}

enum Reads<'a> {
    Ordered,
    Traced(&'a mut dyn FnMut(&[u8])),
}

fn walk(
    root: &Path,
    policy: &RepoPath,
    options: &ProjectOptions,
    order: &mut dyn FnMut(&mut Vec<OsString>),
    mut reads: Reads<'_>,
) -> Result<ProjectSnapshot, CaptureError> {
    let root = fs::canonicalize(root).map_err(|e| CaptureError::Root(e.kind()))?;
    let root_meta = fs::metadata(&root).map_err(|e| CaptureError::Root(e.kind()))?;
    if !root_meta.is_dir() {
        return Err(CaptureError::RootNotDirectory);
    }
    let policy_source = match capture_policy(&root, policy, options.max_file_bytes) {
        Ok(source) => Some(source),
        Err(CaptureError::Policy(PolicyError::Missing))
            if policy.as_str() == DEFAULT_POLICY_PATH =>
        {
            None
        }
        Err(error) => return Err(error),
    };
    let policy_identity = match &policy_source {
        Some(source) => {
            if let Reads::Traced(opened) = &mut reads {
                opened(source.path().as_str().as_bytes());
            }
            Some(PolicyIdentity::of(&root, source)?)
        }
        None => None,
    };

    let mut entries = BTreeMap::new();
    let mut window = Vec::new();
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
            let (kind, meta) = match fs::symlink_metadata(&path) {
                Ok(meta) if meta.file_type().is_dir() => {
                    if options
                        .excluded_dir_names
                        .iter()
                        .any(|excluded| excluded.as_bytes() == name_bytes)
                    {
                        excluded_dirs.insert(CapturedPath::from_bytes(&rel));
                    } else {
                        subdirs.push((path, rel));
                    }
                    continue;
                }
                Ok(meta) => {
                    let file_type = meta.file_type();
                    let kind = if file_type.is_symlink() {
                        NonDirKind::Symlink
                    } else if file_type.is_file() {
                        NonDirKind::File
                    } else {
                        NonDirKind::Other
                    };
                    (kind, Some(meta))
                }
                Err(e) => (NonDirKind::Unreadable(read_error_kind(e.kind())), None),
            };
            if policy_identity
                .as_ref()
                .is_some_and(|identity| identity.matches(&path, meta.as_ref()))
            {
                continue;
            }
            let entry = match decide(&rel, kind, options) {
                Decision::Listed(entry) => entry,
                Decision::Read(grammar) => match &mut reads {
                    Reads::Traced(opened) => {
                        read_source(&root, &path, &rel, grammar, options.max_file_bytes, *opened)?
                    }
                    Reads::Ordered => {
                        window.push(Request { path, rel, grammar });
                        if window.len() == ordered::WINDOW {
                            flush(&root, options.max_file_bytes, &mut window, &mut entries)?;
                        }
                        continue;
                    }
                },
            };
            entries.insert(CapturedPath::from_bytes(&rel), entry);
        }
        // Finish this directory before any fallible traversal of the next one.
        flush(&root, options.max_file_bytes, &mut window, &mut entries)?;
        // Reversed, so the next pop takes this directory's first subdirectory.
        pending.extend(subdirs.into_iter().rev());
    }
    Ok(ProjectSnapshot::new(policy_source, entries, excluded_dirs)?)
}

struct Request {
    path: PathBuf,
    rel: Vec<u8>,
    grammar: GrammarId,
}

fn flush(
    root: &Path,
    max: u64,
    window: &mut Vec<Request>,
    entries: &mut BTreeMap<CapturedPath, ProjectEntry>,
) -> Result<(), CaptureError> {
    if window.is_empty() {
        return Ok(());
    }
    let results = ordered::run_window(window.len(), &|i| {
        let request = &window[i];
        read_source(
            root,
            &request.path,
            &request.rel,
            request.grammar.clone(),
            max,
            &mut |_| {},
        )
    });
    // Match each outcome to its original path and surface the earliest error.
    assert_eq!(results.len(), window.len());
    for (request, result) in window.drain(..).zip(results) {
        entries.insert(CapturedPath::from_bytes(&request.rel), result?);
    }
    Ok(())
}

/// Identifies the captured policy file during the walk, so it is not listed again.
///
/// The policy path as requested may be spelled differently from the directory entry
/// it resolves to (Unicode normalization or case on an insensitive filesystem, in the
/// file name or any parent). The walk sees the entry's own spelling under the
/// canonical root, so the identity is the requested path resolved the same way.
/// `capture_policy` has already checked that no component is a symlink, so the
/// resolution changes spelling only, and a separately named hard link to the policy
/// file resolves to its own name and stays an ordinary entry.
struct PolicyIdentity {
    resolved: PathBuf,
    #[cfg(unix)]
    file: (u64, u64),
}

impl PolicyIdentity {
    fn of(root: &Path, source: &PolicySource) -> Result<Self, CaptureError> {
        let path = root.join(source.path().as_str());
        let resolved = fs::canonicalize(&path).map_err(|e| PolicyError::Read(e.kind()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = fs::symlink_metadata(&path).map_err(|e| PolicyError::Read(e.kind()))?;
            Ok(Self {
                resolved,
                file: (meta.dev(), meta.ino()),
            })
        }
        #[cfg(not(unix))]
        {
            Ok(Self { resolved })
        }
    }

    /// The walk's entry at `path` (canonical root plus listed names) is the policy
    /// file: the very directory entry the policy path resolved to, still the same file.
    fn matches(&self, path: &Path, meta: Option<&Metadata>) -> bool {
        if path != self.resolved {
            return false;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            meta.is_some_and(|meta| (meta.dev(), meta.ino()) == self.file)
        }
        #[cfg(not(unix))]
        {
            let _ = meta;
            true
        }
    }
}

/// What the walk does with a non-directory entry, before any read.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Decision {
    Listed(ProjectEntry),
    Read(GrammarId),
}

/// Rules 3–8 of the module docs, minus reading.
fn decide(rel: &[u8], kind: NonDirKind, options: &ProjectOptions) -> Decision {
    let path = match RepoPath::from_bytes(rel) {
        Ok(path) => path,
        Err(_) => {
            // A walk produces no empty, absolute or dot paths; anything else here is
            // reported as unportable and rejected by `ProjectSnapshot::new`.
            let reason = InvalidPathReason::of_bytes(rel)
                .ok()
                .flatten()
                .unwrap_or(InvalidPathReason::UnportablePath);
            return Decision::Listed(ProjectEntry::InvalidPath(reason));
        }
    };
    let route = route_for(&path, (options.classifier)(&path));
    Decision::Listed(match (kind, route) {
        (NonDirKind::Symlink, route) => ProjectEntry::Symlink(route),
        (NonDirKind::File, Route::Grammar(grammar)) => return Decision::Read(grammar),
        (NonDirKind::Other, Route::Grammar(grammar)) => ProjectEntry::Unread {
            grammar,
            reason: UnreadReason::ReadError(ReadErrorKind::NotRegularFile),
        },
        (NonDirKind::Unreadable(error), Route::Grammar(grammar)) => ProjectEntry::Unread {
            grammar,
            reason: UnreadReason::ReadError(error),
        },
        (_, route) => ProjectEntry::NotOpened(route),
    })
}

/// Rule 7: reads a grammar-route regular file once, after checking it is inside the
/// root.
fn read_source(
    root: &Path,
    path: &Path,
    rel: &[u8],
    grammar: GrammarId,
    max: u64,
    opened: &mut dyn FnMut(&[u8]),
) -> Result<ProjectEntry, CaptureError> {
    let unread = |grammar, reason| ProjectEntry::Unread { grammar, reason };
    match is_inside(root, path) {
        Ok(true) => {}
        Ok(false) => {
            return Err(CaptureError::OutsideRoot {
                path: CapturedPath::from_bytes(rel),
            });
        }
        Err(e) => {
            return Ok(unread(
                grammar,
                UnreadReason::ReadError(read_error_kind(e.kind())),
            ));
        }
    }
    opened(rel);
    Ok(match read_bounded_bytes(path, max) {
        Ok(Bounded::Bytes(bytes)) => ProjectEntry::Captured(SourceFile::new(grammar, bytes)),
        Ok(Bounded::TooLarge) => unread(grammar, UnreadReason::TooLarge),
        Ok(Bounded::NotRegularFile) => unread(
            grammar,
            UnreadReason::ReadError(ReadErrorKind::NotRegularFile),
        ),
        Err(e) => unread(grammar, UnreadReason::ReadError(read_error_kind(e.kind()))),
    })
}

#[cfg(test)]
mod tests {
    use veryn_core::snapshot::project::NonSourceKind;
    use veryn_core::snapshot::{GrammarId, SourceRoute, UnsupportedLanguage};

    use super::*;

    fn options() -> ProjectOptions {
        ProjectOptions::new(Arc::new(|path: &RepoPath| {
            let name = path.as_str().rsplit('/').next().unwrap_or("");
            if name.ends_with(".d.ts") {
                Some(SourceRoute::Declaration)
            } else if name.ends_with(".py") {
                Some(SourceRoute::Grammar(GrammarId::new("python").unwrap()))
            } else {
                None
            }
        }))
    }

    fn python() -> GrammarId {
        GrammarId::new("python").unwrap()
    }

    fn listed(entry: ProjectEntry) -> Decision {
        Decision::Listed(entry)
    }

    /// Covers the path cases a case-insensitive or UTF-8-only filesystem cannot create.
    #[test]
    fn decisions_follow_the_documented_precedence() {
        use NonDirKind::{File, Other, Symlink, Unreadable};
        let unknown = |suffix: Option<&str>| Route::Unknown {
            suffix: suffix.map(str::to_owned),
        };
        let cases: Vec<(&[u8], NonDirKind, Decision)> = vec![
            (b"a.py", File, Decision::Read(python())),
            (
                b"a.py",
                Other,
                listed(ProjectEntry::Unread {
                    grammar: python(),
                    reason: UnreadReason::ReadError(ReadErrorKind::NotRegularFile),
                }),
            ),
            (
                b"a.py",
                Unreadable(ReadErrorKind::NotFound),
                listed(ProjectEntry::Unread {
                    grammar: python(),
                    reason: UnreadReason::ReadError(ReadErrorKind::NotFound),
                }),
            ),
            (
                b"a.py",
                Symlink,
                listed(ProjectEntry::Symlink(Route::Grammar(python()))),
            ),
            (
                b"t.d.ts",
                File,
                listed(ProjectEntry::NotOpened(Route::Declaration)),
            ),
            (
                b"q.sql",
                Other,
                listed(ProjectEntry::NotOpened(Route::UnsupportedLanguage(
                    UnsupportedLanguage::Sql,
                ))),
            ),
            (
                b"README.md",
                Unreadable(ReadErrorKind::PermissionDenied),
                listed(ProjectEntry::NotOpened(Route::NonSource(
                    NonSourceKind::Documentation,
                ))),
            ),
            (
                b"x.weird",
                File,
                listed(ProjectEntry::NotOpened(unknown(Some("weird")))),
            ),
            (
                b".env",
                Other,
                listed(ProjectEntry::NotOpened(unknown(Some("env")))),
            ),
            // Invalid paths come before routes and kinds.
            (
                b"\xff.py",
                File,
                listed(ProjectEntry::InvalidPath(InvalidPathReason::NonUtf8Path)),
            ),
            (
                b"d/\xff/x",
                Symlink,
                listed(ProjectEntry::InvalidPath(InvalidPathReason::NonUtf8Path)),
            ),
            (
                b"a\\b.py",
                File,
                listed(ProjectEntry::InvalidPath(InvalidPathReason::UnportablePath)),
            ),
            (
                b"\xff\\.py",
                File,
                listed(ProjectEntry::InvalidPath(InvalidPathReason::NonUtf8Path)),
            ),
        ];
        for (rel, kind, expected) in cases {
            assert_eq!(
                decide(rel, kind, &options()),
                expected,
                "{:?} {kind:?}",
                CapturedPath::from_bytes(rel)
            );
        }
    }

    #[test]
    fn the_classifier_never_sees_invalid_paths() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let options = ProjectOptions::new(Arc::new(move |path: &RepoPath| {
            log.lock().unwrap().push(path.as_str().to_owned());
            None
        }));
        for rel in [&b"\xff.py"[..], b"a\\b.py", b"ok.py"] {
            let _ = decide(rel, NonDirKind::File, &options);
        }
        assert_eq!(*seen.lock().unwrap(), ["ok.py"]);
    }

    #[test]
    fn policy_identity_is_exact_or_the_same_file_by_case() {
        // Only the resolved entry, and only while it is still the same file. Another
        // spelling (ASCII case included) is a different entry, so it is listed.
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let resolved = fs::canonicalize(manifest.join("Cargo.toml")).unwrap();
        let meta = fs::symlink_metadata(&resolved).unwrap();
        let other = fs::symlink_metadata(manifest.join("src")).unwrap();
        let identity = PolicyIdentity {
            resolved: resolved.clone(),
            #[cfg(unix)]
            file: {
                use std::os::unix::fs::MetadataExt;
                (meta.dev(), meta.ino())
            },
        };
        assert!(identity.matches(&resolved, Some(&meta)));
        assert!(!identity.matches(&resolved.with_file_name("CARGO.toml"), Some(&meta)));
        assert!(!identity.matches(&resolved.with_file_name("cargo.toml"), Some(&meta)));
        assert!(!identity.matches(
            &resolved.parent().unwrap().join("sub/Cargo.toml"),
            Some(&meta)
        ));
        #[cfg(unix)]
        {
            assert!(!identity.matches(&resolved, None));
            assert!(!identity.matches(&resolved, Some(&other)));
        }
        let _ = other;
    }
}
