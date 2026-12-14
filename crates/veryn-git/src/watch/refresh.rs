//! Reading the root: a full capture, or a look at single paths.
//!
//! [`full`] is directory capture plus link texts, the same two reads git capture makes.
//! [`paths`] repeats capture's rules for one non-directory entry at a time and answers
//! only where the result provably equals a fresh capture. Anything else is `None`, and
//! the caller runs [`full`] instead. The module docs list those cases.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use veryn_core::id::RepoPath;
use veryn_core::snapshot::project::{UnreadReason, route_for};
use veryn_core::snapshot::{
    CapturedPath, GrammarId, ProjectEntry, ProjectSnapshot, ReadErrorKind, Route, SourceFile,
};
use veryn_store::capture::{self, CaptureError, ProjectOptions};

use crate::overlay::{LinkTarget, LinkTargets, MAX_LINK_TARGET_BYTES};

/// One capture of the root: the snapshot and the text of its symlinks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Tracked {
    pub(super) snapshot: ProjectSnapshot,
    pub(super) links: LinkTargets,
}

/// What is read and how: the canonical root, the policy path and the capture options.
pub(super) struct Target<'a> {
    pub(super) root: &'a Path,
    pub(super) policy: &'a RepoPath,
    pub(super) options: &'a ProjectOptions,
}

/// The injected time of a reconciliation and the racy window.
#[derive(Debug, Clone, Copy)]
pub(super) struct Clock {
    pub(super) now: SystemTime,
    pub(super) window: Duration,
}

impl Clock {
    /// Whether a file with this modification time may still change without its
    /// timestamp showing it: the time is unreadable, or not older than `now - window`.
    fn racy(&self, modified: io::Result<SystemTime>) -> bool {
        match modified {
            Ok(modified) => modified
                .checked_add(self.window)
                .is_none_or(|settled| settled >= self.now),
            Err(_) => true,
        }
    }
}

/// A cold capture of the root.
pub(super) fn full(target: &Target<'_>) -> Result<Tracked, CaptureError> {
    // The root was canonical when the watcher was made. If a symlink has taken its
    // place, capture would follow it into another directory, while events and hints
    // are still placed by the old path.
    if fs::symlink_metadata(target.root).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(CaptureError::RootNotDirectory);
    }
    let snapshot = capture::project(target.root, target.policy, target.options)?;
    let links = read_links(target.root, &snapshot);
    Ok(Tracked { snapshot, links })
}

/// The text of every symlink the snapshot lists, read as git capture reads it
/// (`capture::read_links` of this crate): never followed, and no text for a link whose
/// directory no longer resolves inside the root, that is gone, or whose text is too
/// long.
fn read_links(root: &Path, snapshot: &ProjectSnapshot) -> LinkTargets {
    let mut links = LinkTargets::new();
    for (path, entry) in snapshot.entries() {
        if !matches!(entry, ProjectEntry::Symlink(_)) {
            continue;
        }
        let link = root.join(path.as_str());
        let inside = link
            .parent()
            .and_then(|parent| fs::canonicalize(parent).ok())
            .is_some_and(|parent| parent.starts_with(root));
        if !inside {
            continue;
        }
        if let Some(target) = read_link(&link) {
            links.insert(path.clone(), target);
        }
    }
    links
}

fn read_link(link: &Path) -> Option<LinkTarget> {
    let target = fs::read_link(link).ok()?;
    let text = target.as_os_str().as_encoded_bytes();
    (text.len() as u64 <= MAX_LINK_TARGET_BYTES).then(|| LinkTarget::new(text))
}

/// The entries of a full capture whose content was read (captured files and symlinks)
/// and whose timestamp is racy. `None` when there are more than `limit`.
pub(super) fn racy_entries(
    root: &Path,
    tracked: &Tracked,
    clock: Clock,
    limit: usize,
) -> Option<BTreeSet<RepoPath>> {
    let mut racy = BTreeSet::new();
    for (path, entry) in tracked.snapshot.entries() {
        if !matches!(entry, ProjectEntry::Captured(_) | ProjectEntry::Symlink(_)) {
            continue;
        }
        // These entries have valid paths, so the text is the exact name.
        let Ok(path) = RepoPath::new(path.as_str()) else {
            continue;
        };
        let modified = fs::symlink_metadata(root.join(path.as_str())).and_then(|m| m.modified());
        if clock.racy(modified) {
            if racy.len() >= limit {
                return None;
            }
            racy.insert(path);
        }
    }
    Some(racy)
}

/// What one pending path turned out to be.
enum Seen {
    /// Nothing a capture would list at this path or below it.
    Absent,
    /// An excluded directory that is already tracked as one.
    Unchanged,
    /// A non-directory entry.
    Entry {
        entry: ProjectEntry,
        link: Option<LinkTarget>,
        racy: bool,
    },
}

/// Looks at each pending path and returns the tracked state with those paths brought
/// up to date, plus the paths that stay pending because their timestamp is racy.
/// `None` when a full capture is needed instead.
pub(super) fn paths(
    target: &Target<'_>,
    tracked: &Tracked,
    pending: &BTreeSet<RepoPath>,
    clock: Clock,
) -> Option<(Tracked, BTreeSet<RepoPath>)> {
    // A root that is gone, or is no longer a real directory, makes every pending path
    // look absent, while a capture of it fails.
    if !fs::symlink_metadata(target.root).is_ok_and(|meta| meta.file_type().is_dir()) {
        return None;
    }
    // Where the policy file is, so no pending path is listed in its place. Capture
    // finds it by resolving the policy path, which on a case-insensitive filesystem
    // matches an entry spelled differently.
    let policy_at = target.root.join(target.policy.as_str());
    let policy_file = match tracked.snapshot.policy() {
        Some(_) => Some(fs::canonicalize(&policy_at).ok()?),
        None => match fs::symlink_metadata(&policy_at) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            // A policy file appeared (or cannot be examined): capture decides.
            _ => return None,
        },
    };
    let mut look = Look {
        target,
        tracked,
        policy_file,
        clock,
        listings: BTreeMap::new(),
    };

    let mut cleared: BTreeSet<&[u8]> = BTreeSet::new();
    let mut found = Vec::new();
    let mut racy = BTreeSet::new();
    for path in pending {
        match look.at(path)? {
            Seen::Unchanged => {}
            Seen::Absent => {
                cleared.insert(path.as_str().as_bytes());
            }
            Seen::Entry {
                entry,
                link,
                racy: still_racy,
            } => {
                // A tracked item where this entry needs a directory: the event that
                // replaced it never arrived, so its subtree is unknown.
                if above(path.as_str()).any(|dir| {
                    let dir = CapturedPath::from_bytes(dir.as_bytes());
                    tracked.snapshot.entries().contains_key(&dir)
                        || tracked.snapshot.excluded_dirs().contains(&dir)
                }) {
                    return None;
                }
                cleared.insert(path.as_str().as_bytes());
                found.push((
                    CapturedPath::from_bytes(path.as_str().as_bytes()),
                    entry,
                    link,
                ));
                if still_racy {
                    racy.insert(path.clone());
                }
            }
        }
    }

    // A looked-at path is a non-directory entry or nothing, so whatever was tracked at
    // it or below it is gone.
    let covered = |path: &CapturedPath| {
        let bytes = path.to_bytes();
        cleared.contains(bytes.as_slice())
            || bytes
                .iter()
                .enumerate()
                .any(|(end, &byte)| byte == b'/' && cleared.contains(&bytes[..end]))
    };
    let mut entries = tracked.snapshot.entries().clone();
    let mut excluded_dirs = tracked.snapshot.excluded_dirs().clone();
    let mut links = tracked.links.clone();
    entries.retain(|path, _| !covered(path));
    excluded_dirs.retain(|path| !covered(path));
    links.retain(|path, _| !covered(path));
    for (path, entry, link) in found {
        if let Some(link) = link {
            links.insert(path.clone(), link);
        }
        entries.insert(path, entry);
    }
    let policy = tracked.snapshot.policy().cloned();
    let snapshot = ProjectSnapshot::new(policy, entries, excluded_dirs).ok()?;
    Some((Tracked { snapshot, links }, racy))
}

/// The state of one [`paths`] call.
struct Look<'a> {
    target: &'a Target<'a>,
    tracked: &'a Tracked,
    /// The resolved policy file, when one is tracked.
    policy_file: Option<PathBuf>,
    clock: Clock,
    /// Names in each directory listed so far; `None` for one that does not exist.
    listings: BTreeMap<PathBuf, Option<BTreeSet<OsString>>>,
}

impl Look<'_> {
    /// What a fresh capture would have at `path`, or `None` when only a full capture
    /// can tell.
    fn at(&mut self, path: &RepoPath) -> Option<Seen> {
        let root = self.target.root;
        let text = path.as_str();
        // The policy file, or a directory above it: capture reads it by its own rules.
        let policy = self.target.policy.as_str();
        if policy == text || is_below(policy, text) {
            return None;
        }
        let full = root.join(text);
        let (dir, name) = match text.rsplit_once('/') {
            None => (root.to_path_buf(), text),
            Some((parent, name)) => {
                let dir = root.join(parent);
                match fs::canonicalize(&dir) {
                    Ok(resolved) if resolved == dir => (dir, name),
                    // Another spelling of a directory, or a way through a symlink: a
                    // capture lists nothing here, but the file meant may have changed.
                    Ok(_) => return None,
                    Err(e) if is_absence(e.kind()) => return Some(Seen::Absent),
                    Err(_) => return None,
                }
            }
        };
        if !self
            .names(dir)?
            .is_some_and(|names| names.contains(OsStr::new(name)))
        {
            // Not an entry of its directory. If it still resolves, it is another
            // spelling of one that is.
            return match fs::symlink_metadata(&full) {
                Err(e) if is_absence(e.kind()) => Some(Seen::Absent),
                _ => None,
            };
        }
        let meta = fs::symlink_metadata(&full).ok()?;
        let file_type = meta.file_type();
        if file_type.is_dir() {
            // Only an excluded directory that is already tracked needs no walk.
            let key = CapturedPath::from_bytes(text.as_bytes());
            let excluded = self.target.options.excluded_dir_names.contains(name);
            return (excluded && self.tracked.snapshot.excluded_dirs().contains(&key))
                .then_some(Seen::Unchanged);
        }
        if self.policy_file.as_deref() == Some(full.as_path()) {
            return None;
        }

        // From here on: the rules of directory capture for one non-directory entry.
        let route = route_for(path, (self.target.options.classifier)(path));
        if file_type.is_symlink() {
            return Some(Seen::Entry {
                entry: ProjectEntry::Symlink(route),
                link: read_link(&full),
                racy: self.clock.racy(meta.modified()),
            });
        }
        let Route::Grammar(grammar) = route else {
            return Some(Seen::Entry {
                entry: ProjectEntry::NotOpened(route),
                link: None,
                racy: false,
            });
        };
        if !file_type.is_file() {
            return Some(unread(grammar, ReadErrorKind::NotRegularFile));
        }
        match fs::canonicalize(&full) {
            Ok(resolved) if resolved.starts_with(root) => {}
            // Capture fails with `OutsideRoot` here.
            Ok(_) => return None,
            Err(e) => return Some(unread(grammar, read_error_kind(e.kind()))),
        }
        let max = self.target.options.max_file_bytes;
        Some(match read_bounded(&full, max) {
            Ok(Bounded::Bytes(bytes, modified)) => Seen::Entry {
                entry: ProjectEntry::Captured(SourceFile::new(grammar, bytes)),
                link: None,
                racy: self.clock.racy(modified),
            },
            Ok(Bounded::TooLarge) => Seen::Entry {
                entry: ProjectEntry::Unread {
                    grammar,
                    reason: UnreadReason::TooLarge,
                },
                link: None,
                racy: false,
            },
            Ok(Bounded::NotRegularFile) => unread(grammar, ReadErrorKind::NotRegularFile),
            Err(e) => unread(grammar, read_error_kind(e.kind())),
        })
    }

    /// The exact names in `dir`, listed once per call of [`paths`]. The outer `None`
    /// asks for a full capture; the inner one says there is no such directory.
    fn names(&mut self, dir: PathBuf) -> Option<Option<&BTreeSet<OsString>>> {
        if !self.listings.contains_key(&dir) {
            let names = match fs::read_dir(&dir) {
                Ok(entries) => Some(
                    entries
                        .map(|entry| entry.map(|entry| entry.file_name()))
                        .collect::<io::Result<BTreeSet<_>>>()
                        .ok()?,
                ),
                Err(e) if is_absence(e.kind()) => None,
                Err(_) => return None,
            };
            self.listings.insert(dir.clone(), names);
        }
        self.listings.get(&dir).map(Option::as_ref)
    }
}

/// Every directory above `path`, nearest last: `a` and `a/b` for `a/b/c`.
fn above(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(|(end, _)| &path[..end])
}

/// Whether `path` is strictly below the directory `dir`.
fn is_below(path: &str, dir: &str) -> bool {
    path.strip_prefix(dir)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Errors that mean the path names nothing: it is missing, or a component before the
/// last is not a directory.
fn is_absence(kind: io::ErrorKind) -> bool {
    matches!(kind, io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
}

fn unread(grammar: GrammarId, error: ReadErrorKind) -> Seen {
    Seen::Entry {
        entry: ProjectEntry::Unread {
            grammar,
            reason: UnreadReason::ReadError(error),
        },
        link: None,
        racy: false,
    }
}

/// The mapping directory capture uses.
fn read_error_kind(kind: io::ErrorKind) -> ReadErrorKind {
    match kind {
        io::ErrorKind::PermissionDenied => ReadErrorKind::PermissionDenied,
        io::ErrorKind::NotFound => ReadErrorKind::NotFound,
        _ => ReadErrorKind::Other,
    }
}

/// The raw bytes of a file read at most `max + 1` bytes deep.
enum Bounded {
    /// The bytes, and the modification time of the open file after the read.
    Bytes(Vec<u8>, io::Result<SystemTime>),
    TooLarge,
    NotRegularFile,
}

/// Opens `path` once and reads at most `max + 1` bytes, as directory capture does. The
/// timestamp is taken from the open file after the read, so a write that raced the
/// read shows in it.
fn read_bounded(path: &Path, max: u64) -> io::Result<Bounded> {
    let file = File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Ok(Bounded::NotRegularFile);
    }
    let capacity = usize::try_from(meta.len().min(max)).unwrap_or(0);
    let mut bytes = Vec::with_capacity(capacity);
    (&file)
        .take(max.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Ok(Bounded::TooLarge);
    }
    let modified = file.metadata().and_then(|meta| meta.modified());
    Ok(Bounded::Bytes(bytes, modified))
}
