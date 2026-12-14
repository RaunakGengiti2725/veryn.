//! Reading the root: a full capture, or a look at single paths.
//!
//! [`full`] is directory capture plus link texts, the same two reads git capture makes.
//! [`paths`] repeats capture's rules for one non-directory entry at a time. It is never
//! cleverer than capture: it answers only where what it reads proves that the result
//! equals a fresh capture, and otherwise returns `None`, on which the caller runs
//! [`full`]. What it requires before it answers:
//!
//! - The root is still the real directory the watcher was made for, and the root the
//!   caller gave still resolves to it.
//! - The policy file, if one is tracked, is still a regular file with one name; if
//!   none is tracked, none has appeared under any spelling.
//! - Every directory above a pending path is a real directory whose name is, byte
//!   for byte, in the listing of its parent. A name that resolves without being
//!   listed is another spelling (case, Unicode normal form) or a way through a
//!   symlink: the file meant is unknown.
//! - Every tracked item directly in a directory that is looked into is still listed
//!   there, or is itself pending. A deletion reported under another spelling leaves
//!   exactly this trace.
//! - A pending path that exists is not a directory (its subtree is unknown), is not
//!   the policy file under another name (same device and inode), has no second hard
//!   link (a write through the other name changes it without an event for this one),
//!   and has no tracked non-directory above it.
//! - A path below an excluded directory name is clean only if that directory is, by
//!   the same exact-listing rule, a real directory already tracked as excluded.
//!
//! On a platform without inode numbers and link counts none of this can be shown, so
//! there every reconcile is a full capture.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Metadata};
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

/// What is read and how: the canonical root, the root as the caller gave it, the
/// policy path and the capture options.
pub(super) struct Target<'a> {
    pub(super) root: &'a Path,
    pub(super) given: &'a Path,
    pub(super) policy: &'a RepoPath,
    pub(super) options: &'a ProjectOptions,
}

/// What the next reconcile looks at: paths named by events and hints, and paths
/// reported below a directory with an excluded name.
pub(super) struct Pending<'a> {
    pub(super) paths: &'a BTreeSet<RepoPath>,
    pub(super) probes: &'a BTreeSet<RepoPath>,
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

/// Device and inode, where the platform has them.
fn identity(meta: &Metadata) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some((meta.dev(), meta.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

/// Whether the file has more than one name, or the platform cannot say.
fn has_other_names(meta: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.nlink() > 1
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        true
    }
}

/// Checks that the watched root is still where the caller pointed: the root given to
/// the watcher resolves to the canonical root it was made for. Otherwise a capture
/// would read one directory while events and hints are placed in another. This also
/// covers a symlink put in the place of the canonical root: the given root leads
/// through it, to wherever it points.
fn root_is_current(target: &Target<'_>) -> Result<(), CaptureError> {
    let resolved = fs::canonicalize(target.given).map_err(|e| CaptureError::Root(e.kind()))?;
    if resolved != target.root {
        return Err(CaptureError::OutsideRoot {
            path: CapturedPath::from_bytes(b""),
        });
    }
    Ok(())
}

/// What must stay the same file between two full captures for an answer from single
/// paths to mean anything: the root directory and the policy file, each by device and
/// inode. `None` for one that is absent, cannot be examined, or on a platform without
/// inode numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Anchors {
    /// The directory the given root leads to, followed through symlinks.
    pub(super) root: Option<(u64, u64)>,
    /// What is at the policy path, not followed.
    pub(super) policy: Option<(u64, u64)>,
}

/// Reads the anchors as they are now: two `stat` calls.
pub(super) fn anchors(target: &Target<'_>) -> Anchors {
    let policy_at = target.root.join(target.policy.as_str());
    Anchors {
        root: fs::metadata(target.given).ok().and_then(|m| identity(&m)),
        policy: fs::symlink_metadata(policy_at)
            .ok()
            .and_then(|m| identity(&m)),
    }
}

/// Whether `path` is a symlink that leads to a regular file inside the root: a write
/// through it changes a file that capture lists under another name. A symlink that
/// leads nowhere, to a directory, or out of the root changes nothing capture reads.
fn leads_to_file_in_root(root: &Path, path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
        && fs::metadata(path).is_ok_and(|target| target.is_file())
        && fs::canonicalize(path).is_ok_and(|target| target.starts_with(root))
}

/// Whether the policy file on disk is, byte for byte, the one in the tracked
/// snapshot, read under capture's rules: no symlink anywhere on its path, a regular
/// file, at most the size cap. When none is tracked, none may exist. Anything else,
/// and anything that cannot be read, is a difference; the full capture that follows
/// either records the new policy or reports why it cannot.
pub(super) fn policy_matches(target: &Target<'_>, tracked: &Tracked) -> bool {
    let Some(policy) = tracked.snapshot.policy() else {
        let at = target.root.join(target.policy.as_str());
        return fs::symlink_metadata(at).is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
    };
    let mut path = target.root.to_path_buf();
    let mut segments = target.policy.as_str().split('/').peekable();
    while let Some(segment) = segments.next() {
        path.push(segment);
        let Ok(meta) = fs::symlink_metadata(&path) else {
            return false;
        };
        let file_type = meta.file_type();
        let expected = if segments.peek().is_some() {
            file_type.is_dir()
        } else {
            file_type.is_file()
        };
        if !expected {
            return false;
        }
    }
    match read_bounded(&path, target.options.max_file_bytes) {
        Ok(Bounded::Bytes(bytes, _)) => bytes == policy.text().as_bytes(),
        _ => false,
    }
}

/// A cold capture of the root.
pub(super) fn full(target: &Target<'_>) -> Result<Tracked, CaptureError> {
    root_is_current(target)?;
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

/// The entries of a full capture that the next reconcile must look at again without
/// an event. `None` when there are more than `limit`.
///
/// These are the entries whose listing depends on what a file holds (captured files,
/// files that could not be read or were too large, symlinks) and whose timestamp is
/// racy, plus every such regular file with a second hard link: a write through its
/// other name changes it and raises no event for this one.
pub(super) fn unsettled_entries(
    root: &Path,
    tracked: &Tracked,
    clock: Clock,
    limit: usize,
) -> Option<BTreeSet<RepoPath>> {
    let mut unsettled = BTreeSet::new();
    for (path, entry) in tracked.snapshot.entries() {
        if matches!(
            entry,
            ProjectEntry::NotOpened(_) | ProjectEntry::InvalidPath(_)
        ) {
            continue;
        }
        // These entries have valid paths, so the text is the exact name.
        let Ok(path) = RepoPath::new(path.as_str()) else {
            continue;
        };
        let meta = fs::symlink_metadata(root.join(path.as_str()));
        let linked = meta
            .as_ref()
            .is_ok_and(|meta| meta.file_type().is_file() && has_other_names(meta));
        if linked || clock.racy(meta.and_then(|meta| meta.modified())) {
            if unsettled.len() >= limit {
                return None;
            }
            unsettled.insert(path);
        }
    }
    Some(unsettled)
}

/// What one pending path turned out to be.
enum Seen {
    /// Nothing a capture would list at `clear` or below it.
    Absent { clear: Vec<u8> },
    /// What is tracked for this path is what a capture lists.
    Unchanged,
    /// A non-directory entry.
    Entry {
        entry: ProjectEntry,
        link: Option<LinkTarget>,
        racy: bool,
    },
}

/// Looks at each pending path and probe and returns the tracked state brought up to
/// date, plus the paths that stay pending because their timestamp is racy. `None`
/// when a full capture is needed instead: see the module docs for when.
pub(super) fn paths(
    target: &Target<'_>,
    tracked: &Tracked,
    pending: &Pending<'_>,
    clock: Clock,
) -> Option<(Tracked, BTreeSet<RepoPath>)> {
    // A root that is gone fails here; one that became a file fails when it is listed.
    if !cfg!(unix) || root_is_current(target).is_err() {
        return None;
    }
    // The policy file is capture's to read. All the look needs is to know that it is
    // where and what it was, and to recognise it under any name.
    let policy_at = target.root.join(target.policy.as_str());
    let policy_file = match (tracked.snapshot.policy(), fs::symlink_metadata(&policy_at)) {
        (Some(_), Ok(meta)) if meta.file_type().is_file() && !has_other_names(&meta) => {
            Some(identity(&meta)?)
        }
        (None, Err(e)) if e.kind() == io::ErrorKind::NotFound => None,
        // Gone, appeared, a symlink, a directory, or hard-linked: capture decides.
        _ => return None,
    };
    let mut look = Look {
        target,
        tracked,
        pending,
        policy_file,
        clock,
        listings: BTreeMap::new(),
        children: tracked_children(&tracked.snapshot),
    };

    let mut cleared: BTreeSet<Vec<u8>> = BTreeSet::new();
    let mut found = Vec::new();
    let mut racy = BTreeSet::new();
    let excluded_names = &target.options.excluded_dir_names;
    let mut probed: BTreeSet<&str> = BTreeSet::new();
    for probe in pending.probes {
        // The watcher files a path here only if it has such a directory above it.
        let dir = excluded_prefix(probe.as_str(), excluded_names)?;
        if probed.insert(dir) {
            match look.excluded(dir)? {
                Seen::Absent { clear } => {
                    cleared.insert(clear);
                }
                Seen::Unchanged => {}
                // A probe never yields an entry.
                Seen::Entry { .. } => return None,
            }
        }
        // Capture lists nothing below an excluded directory, but a file there may be
        // a second name of a file it does list.
        // Capture lists nothing below an excluded directory, but a file there may be
        // a second name of a file it does list, or a symlink to one.
        let below = target.root.join(probe.as_str());
        let linked = fs::symlink_metadata(&below)
            .is_ok_and(|meta| meta.file_type().is_file() && has_other_names(&meta));
        if linked || leads_to_file_in_root(target.root, &below) {
            return None;
        }
    }
    for path in pending.paths {
        match look.at(path)? {
            Seen::Unchanged => {}
            Seen::Absent { clear } => {
                cleared.insert(clear);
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
                cleared.insert(path.as_str().as_bytes().to_vec());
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

/// For every directory, the names of the tracked items directly in it: entries,
/// excluded directories, and directories that hold either. The root is the empty
/// path. The policy file is left out: capture finds it by its own rules, and its name
/// on disk may be spelled differently from the path that was asked for.
fn tracked_children(snapshot: &ProjectSnapshot) -> BTreeMap<Vec<u8>, BTreeSet<Vec<u8>>> {
    let mut children: BTreeMap<Vec<u8>, BTreeSet<Vec<u8>>> = BTreeMap::new();
    for path in snapshot.entries().keys().chain(snapshot.excluded_dirs()) {
        let bytes = path.to_bytes();
        let mut start = 0_usize;
        for (end, _) in bytes
            .iter()
            .enumerate()
            .filter(|&(_, &byte)| byte == b'/')
            .chain([(bytes.len(), &b'/')])
        {
            let dir = bytes[..start.saturating_sub(1)].to_vec();
            children
                .entry(dir)
                .or_default()
                .insert(bytes[start..end].to_vec());
            start = end + 1;
        }
    }
    children
}

/// Where the directory part of a pending path leads.
enum Reached {
    /// Every segment is a real directory, listed under exactly that name.
    Dir(PathBuf),
    /// The segment `missing` (a path relative to the root) does not exist.
    Missing { missing: String },
}

/// The state of one [`paths`] call.
struct Look<'a> {
    target: &'a Target<'a>,
    tracked: &'a Tracked,
    pending: &'a Pending<'a>,
    /// Device and inode of the policy file, when one is tracked.
    policy_file: Option<(u64, u64)>,
    clock: Clock,
    /// The exact names in each directory listed so far.
    listings: BTreeMap<PathBuf, BTreeSet<Vec<u8>>>,
    children: BTreeMap<Vec<u8>, BTreeSet<Vec<u8>>>,
}

impl Look<'_> {
    /// What a fresh capture would have at `path`, or `None` when only a full capture
    /// can tell.
    fn at(&mut self, path: &RepoPath) -> Option<Seen> {
        let text = path.as_str();
        let (parent, name) = text.rsplit_once('/').unwrap_or(("", text));
        let dir = match self.reach(parent)? {
            Reached::Dir(dir) => dir,
            Reached::Missing { missing } => return self.absent(&missing),
        };
        let full = dir.join(name);
        if !self.names(&dir)?.contains(name.as_bytes()) {
            return self.unlisted(&full, text);
        }
        let meta = fs::symlink_metadata(&full).ok()?;
        let file_type = meta.file_type();
        if file_type.is_dir() {
            // Only an excluded directory that is already tracked needs no walk.
            return self.tracked_excluded(text, name).then_some(Seen::Unchanged);
        }
        if self.policy_file.is_some() && identity(&meta) == self.policy_file {
            return None;
        }

        // From here on: the rules of directory capture for one non-directory entry.
        let route = route_for(path, (self.target.options.classifier)(path));
        if file_type.is_symlink() {
            // The symlink is listed by its text, but whoever reported this path may
            // have written through it, to a file listed under its own name.
            if leads_to_file_in_root(self.target.root, &full) {
                return None;
            }
            return Some(Seen::Entry {
                entry: ProjectEntry::Symlink(route),
                link: read_link(&full),
                racy: self.clock.racy(meta.modified()),
            });
        }
        // A second name: a write through this one changes a file listed under the
        // other, whatever this name's own route is.
        if file_type.is_file() && has_other_names(&meta) {
            return None;
        }
        let Route::Grammar(grammar) = route else {
            return Some(Seen::Entry {
                entry: ProjectEntry::NotOpened(route),
                link: None,
                racy: false,
            });
        };
        // An entry that was not captured can become one by a write within the same
        // timestamp tick, so it is as racy as a captured one.
        let racy = self.clock.racy(meta.modified());
        if !file_type.is_file() {
            return Some(unread(grammar, ReadErrorKind::NotRegularFile, racy));
        }
        match fs::canonicalize(&full) {
            Ok(resolved) if resolved.starts_with(self.target.root) => {}
            // Capture fails with `OutsideRoot` here.
            Ok(_) => return None,
            Err(e) => return Some(unread(grammar, read_error_kind(e.kind()), true)),
        }
        let max = self.target.options.max_file_bytes;
        Some(match read_bounded(&full, max) {
            Ok(Bounded::Bytes(bytes, modified)) => Seen::Entry {
                entry: ProjectEntry::Captured(SourceFile::new(grammar, bytes)),
                link: None,
                racy: self.clock.racy(modified),
            },
            Ok(Bounded::TooLarge(modified)) => Seen::Entry {
                entry: ProjectEntry::Unread {
                    grammar,
                    reason: UnreadReason::TooLarge,
                },
                link: None,
                racy: self.clock.racy(modified),
            },
            Ok(Bounded::NotRegularFile) => unread(grammar, ReadErrorKind::NotRegularFile, true),
            Err(e) => unread(grammar, read_error_kind(e.kind()), true),
        })
    }

    /// A probe: something was reported below the excluded directory name `text`. It
    /// is clean only if `text` is a real directory, listed under exactly that name,
    /// that is already tracked as excluded. If nothing is there, nothing is listed.
    fn excluded(&mut self, text: &str) -> Option<Seen> {
        let (parent, name) = text.rsplit_once('/').unwrap_or(("", text));
        let dir = match self.reach(parent)? {
            Reached::Dir(dir) => dir,
            Reached::Missing { missing } => return self.absent(&missing),
        };
        let full = dir.join(name);
        if !self.names(&dir)?.contains(name.as_bytes()) {
            return self.unlisted(&full, text);
        }
        let is_dir = fs::symlink_metadata(&full).is_ok_and(|meta| meta.file_type().is_dir());
        (is_dir && self.tracked_excluded(text, name)).then_some(Seen::Unchanged)
    }

    /// Whether `path`, a directory on disk named `name`, is tracked as excluded.
    fn tracked_excluded(&self, path: &str, name: &str) -> bool {
        let key = CapturedPath::from_bytes(path.as_bytes());
        self.target.options.excluded_dir_names.contains(name)
            && self.tracked.snapshot.excluded_dirs().contains(&key)
    }

    /// Follows the directory `rel` (empty for the root) down from the root, one exact
    /// listed name at a time. `None` when a segment is a symlink, a file, another
    /// spelling of a listed name, or cannot be examined.
    fn reach(&mut self, rel: &str) -> Option<Reached> {
        let mut dir = self.target.root.to_path_buf();
        let mut end = 0;
        for segment in rel.split('/').filter(|segment| !segment.is_empty()) {
            // Every directory the walk passes must still hold its tracked items.
            self.children_listed(rel.get(..end)?, &dir)?;
            end += segment.len() + usize::from(end > 0);
            let so_far = rel.get(..end)?;
            let next = dir.join(segment);
            if !self.names(&dir)?.contains(segment.as_bytes()) {
                return match fs::symlink_metadata(&next) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => Some(Reached::Missing {
                        missing: so_far.to_owned(),
                    }),
                    // It resolves without being listed: another spelling.
                    _ => None,
                };
            }
            if !fs::symlink_metadata(&next).is_ok_and(|meta| meta.file_type().is_dir()) {
                return None;
            }
            dir = next;
        }
        self.children_listed(rel, &dir)?;
        Some(Reached::Dir(dir))
    }

    /// A name that is not in the listing of its directory: absent, unless it still
    /// resolves, in which case it is another spelling of a name that is listed.
    fn unlisted(&mut self, full: &Path, path: &str) -> Option<Seen> {
        match fs::symlink_metadata(full) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => self.absent(path),
            _ => None,
        }
    }

    /// `missing` does not exist, and its parent directory was reached and found to
    /// hold every tracked item it should. So nothing is listed at or below `missing`.
    fn absent(&mut self, missing: &str) -> Option<Seen> {
        let (parent, _) = missing.rsplit_once('/').unwrap_or(("", missing));
        let dir = match parent {
            "" => self.target.root.to_path_buf(),
            parent => self.target.root.join(parent),
        };
        // `reach` checked the children of the directory it returned; a directory in
        // which a segment went missing on the way has not been checked yet.
        self.children_listed(parent, &dir)?;
        Some(Seen::Absent {
            clear: missing.as_bytes().to_vec(),
        })
    }

    /// Requires every tracked item directly in the directory `rel` to be listed in it
    /// under its exact name, or to be pending itself. An item that is neither was
    /// removed, and whatever reported it did not use its name.
    fn children_listed(&mut self, rel: &str, dir: &Path) -> Option<()> {
        let Some(children) = self.children.get(rel.as_bytes()) else {
            return Some(());
        };
        let names = match self.listings.get(dir) {
            Some(names) => names,
            None => {
                let names = list(dir)?;
                self.listings.entry(dir.to_path_buf()).or_insert(names)
            }
        };
        let is_pending = |child: &[u8]| {
            let Ok(child) = std::str::from_utf8(child) else {
                return false;
            };
            let path = match rel {
                "" => child.to_owned(),
                rel => format!("{rel}/{child}"),
            };
            RepoPath::new(&path).is_ok_and(|path| {
                // Pending itself, or an excluded directory with a probe below it. Names
                // that merely begin like this one sort among its contents.
                let below = format!("{}/", path.as_str());
                self.pending.paths.contains(&path)
                    || self
                        .pending
                        .probes
                        .range(&path..)
                        .take_while(|probe| probe.as_str().starts_with(path.as_str()))
                        .any(|probe| probe.as_str().starts_with(&below))
            })
        };
        children
            .iter()
            .all(|child| names.contains(child) || is_pending(child))
            .then_some(())
    }

    /// The exact names in `dir`, listed once per call of [`paths`]. `None` when the
    /// directory cannot be listed.
    fn names(&mut self, dir: &Path) -> Option<&BTreeSet<Vec<u8>>> {
        if !self.listings.contains_key(dir) {
            let names = list(dir)?;
            self.listings.insert(dir.to_path_buf(), names);
        }
        self.listings.get(dir)
    }
}

/// The directory with an excluded name that is nearest the root among those above
/// `path`: `a/target` for `a/target/b/node_modules/c`. `None` when no segment before
/// the last has an excluded name.
pub(super) fn excluded_prefix<'a>(path: &'a str, excluded: &BTreeSet<String>) -> Option<&'a str> {
    let (above, _) = path.rsplit_once('/')?;
    let mut end = 0;
    for segment in above.split('/') {
        end += segment.len() + usize::from(end > 0);
        if excluded.contains(segment) {
            return path.get(..end);
        }
    }
    None
}

/// The names in `dir` as raw bytes, or `None` when it cannot be listed.
fn list(dir: &Path) -> Option<BTreeSet<Vec<u8>>> {
    fs::read_dir(dir)
        .ok()?
        .map(|entry| entry.map(|entry| entry.file_name().as_encoded_bytes().to_vec()))
        .collect::<io::Result<_>>()
        .ok()
}

/// Every directory above `path`, nearest last: `a` and `a/b` for `a/b/c`.
fn above(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(|(end, _)| &path[..end])
}

fn unread(grammar: GrammarId, error: ReadErrorKind, racy: bool) -> Seen {
    Seen::Entry {
        entry: ProjectEntry::Unread {
            grammar,
            reason: UnreadReason::ReadError(error),
        },
        link: None,
        racy,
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
    /// Over the cap, with the modification time after the read.
    TooLarge(io::Result<SystemTime>),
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
    let modified = file.metadata().and_then(|meta| meta.modified());
    if bytes.len() as u64 > max {
        return Ok(Bounded::TooLarge(modified));
    }
    Ok(Bounded::Bytes(bytes, modified))
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::symlink;
    use std::sync::Arc;

    use super::*;

    /// A fresh directory under the system temporary directory, removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(label: &str) -> Self {
            let base = fs::canonicalize(std::env::temp_dir()).unwrap();
            let dir = base.join(format!("veryn-refresh-{label}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// The comparison that runs on every reconcile: the policy on disk against the
    /// one captured, under capture's rules. It is what catches a policy file that
    /// was swapped and swapped back around a capture, since it does not go by which
    /// file is there but by what it holds.
    #[test]
    fn the_policy_on_disk_matches_only_the_bytes_that_were_captured() {
        let scratch = Scratch::new("policy");
        let root = scratch.0.join("root");
        fs::create_dir_all(root.join("conf")).unwrap();
        let options = ProjectOptions {
            max_file_bytes: 64,
            ..ProjectOptions::new(Arc::new(|_: &RepoPath| None))
        };
        let nested = RepoPath::new("conf/policy.toml").unwrap();
        let at = root.join("conf/policy.toml");
        fs::write(&at, "version = 1\n").unwrap();
        let target = Target {
            root: &root,
            given: &root,
            policy: &nested,
            options: &options,
        };
        let tracked = full(&target).unwrap();
        assert!(tracked.snapshot.policy().is_some());
        assert!(policy_matches(&target, &tracked));

        // Other bytes of the same length, in place: the same file, another policy.
        fs::write(&at, "version = 2\n").unwrap();
        assert!(!policy_matches(&target, &tracked));
        // Another file with the captured bytes: another identity, the same policy.
        fs::remove_file(&at).unwrap();
        fs::write(&at, "version = 1\n").unwrap();
        assert!(policy_matches(&target, &tracked));

        // Everything capture refuses is a difference, never a match and never a panic.
        fs::write(&at, "x".repeat(65)).unwrap();
        assert!(!policy_matches(&target, &tracked));
        fs::write(&at, [0xff, 0xfe]).unwrap();
        assert!(!policy_matches(&target, &tracked));
        fs::remove_file(&at).unwrap();
        assert!(!policy_matches(&target, &tracked));
        fs::create_dir(&at).unwrap();
        assert!(!policy_matches(&target, &tracked));
        fs::remove_dir(&at).unwrap();
        // A symlink to a file with the captured bytes is still a symlink.
        fs::write(root.join("real.toml"), "version = 1\n").unwrap();
        symlink(root.join("real.toml"), &at).unwrap();
        assert!(!policy_matches(&target, &tracked));
        fs::remove_file(&at).unwrap();
        // So is a symlink anywhere above it.
        fs::remove_dir(root.join("conf")).unwrap();
        fs::create_dir(root.join("elsewhere")).unwrap();
        fs::write(root.join("elsewhere/policy.toml"), "version = 1\n").unwrap();
        symlink(root.join("elsewhere"), root.join("conf")).unwrap();
        assert!(!policy_matches(&target, &tracked));

        // No policy tracked: none may exist, under the default path.
        let default = RepoPath::new("policy.toml").unwrap();
        let target = Target {
            policy: &default,
            ..target
        };
        let tracked = full(&target).unwrap();
        assert!(tracked.snapshot.policy().is_none());
        assert!(policy_matches(&target, &tracked));
        fs::write(root.join("policy.toml"), "").unwrap();
        assert!(!policy_matches(&target, &tracked));
        fs::remove_file(root.join("policy.toml")).unwrap();
        symlink("missing", root.join("policy.toml")).unwrap();
        assert!(!policy_matches(&target, &tracked));
    }
}
