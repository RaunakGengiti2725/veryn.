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
use veryn_core::snapshot::{CapturedPath, ProjectEntry, ProjectSnapshot, Route, SourceFile};
use veryn_store::capture::{self, CaptureError, ProjectOptions};

use super::changes::ChangeSet;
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
    /// Nothing a capture would list at this prefix of the path, or below it.
    Absent(String),
    /// Below an excluded directory that is tracked as one: nothing is listed there.
    Unchanged,
    /// A regular file with one name.
    Entry { entry: ProjectEntry, racy: bool },
}

/// Walks to each pending path and returns the tracked state brought up to date, the
/// paths that stay pending because their timestamp is racy, and what changed. `None`
/// when a full capture is needed instead: see the module docs for when.
pub(super) fn paths(
    target: &Target<'_>,
    tracked: &Tracked,
    pending: &BTreeSet<RepoPath>,
    clock: Clock,
) -> Option<(Tracked, BTreeSet<RepoPath>, ChangeSet)> {
    if !cfg!(unix) || root_is_current(target).is_err() {
        return None;
    }
    // The policy file is capture's to read. All the walk needs is to know that it is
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
    let mut walk = Walk {
        target,
        tracked,
        pending,
        policy_file,
        clock,
        listings: BTreeMap::new(),
        checked: BTreeSet::new(),
    };

    let mut cleared: BTreeSet<String> = BTreeSet::new();
    let mut found = BTreeMap::new();
    let mut racy = BTreeSet::new();
    for path in pending {
        match walk.to(path)? {
            Seen::Unchanged => {}
            Seen::Absent(prefix) => {
                cleared.insert(prefix);
            }
            Seen::Entry {
                entry,
                racy: still_racy,
            } => {
                // A tracked item where this entry needs a directory: the event that
                // replaced it never arrived, so its subtree is unknown.
                let above = path.as_str().match_indices('/').map(|(end, _)| end);
                for dir in above.filter_map(|end| path.as_str().get(..end)) {
                    let dir = CapturedPath::from_bytes(dir.as_bytes());
                    if tracked.snapshot.entries().contains_key(&dir)
                        || tracked.snapshot.excluded_dirs().contains(&dir)
                    {
                        return None;
                    }
                }
                cleared.insert(path.as_str().to_owned());
                found.insert(CapturedPath::from_bytes(path.as_str().as_bytes()), entry);
                if still_racy {
                    racy.insert(path.clone());
                }
            }
        }
    }

    // A path that was walked to is a file or nothing, so whatever was tracked at it or
    // below it is gone. Only those items and the files found can differ, so the change
    // set is the difference of two small states holding just them.
    let mut entries = tracked.snapshot.entries().clone();
    let mut excluded_dirs = tracked.snapshot.excluded_dirs().clone();
    let mut links = tracked.links.clone();
    let mut old = (BTreeMap::new(), BTreeSet::new(), LinkTargets::new());
    for prefix in &cleared {
        let at_or_below = |key: &&CapturedPath| {
            let rest = key.as_str().strip_prefix(prefix.as_str());
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        let start = CapturedPath::from_bytes(prefix.as_bytes());
        // Keys that merely begin like the prefix sort among those below it.
        let begins = |key: &&CapturedPath| key.as_str().starts_with(prefix.as_str());
        let tracked_entries = tracked.snapshot.entries().range(start.clone()..);
        for key in tracked_entries
            .map(|(key, _)| key)
            .take_while(begins)
            .filter(at_or_below)
        {
            if let Some(entry) = entries.remove(key) {
                old.0.insert(key.clone(), entry);
            }
            if let Some(link) = links.remove(key) {
                old.2.insert(key.clone(), link);
            }
        }
        let tracked_excluded = tracked.snapshot.excluded_dirs().range(start..);
        for key in tracked_excluded.take_while(begins).filter(at_or_below) {
            if excluded_dirs.remove(key) {
                old.1.insert(key.clone());
            }
        }
    }
    let before = Tracked {
        snapshot: ProjectSnapshot::new(None, old.0, old.1).ok()?,
        links: old.2,
    };
    let after = Tracked {
        snapshot: ProjectSnapshot::new(None, found.clone(), BTreeSet::new()).ok()?,
        links: LinkTargets::new(),
    };
    let changes = ChangeSet::between(&before, &after);
    entries.extend(found);
    let policy = tracked.snapshot.policy().cloned();
    let snapshot = ProjectSnapshot::new(policy, entries, excluded_dirs).ok()?;
    Some((Tracked { snapshot, links }, racy, changes))
}

/// The state of one [`paths`] call.
struct Walk<'a> {
    target: &'a Target<'a>,
    tracked: &'a Tracked,
    pending: &'a BTreeSet<RepoPath>,
    /// Device and inode of the policy file, when one is tracked.
    policy_file: Option<(u64, u64)>,
    clock: Clock,
    /// The exact names in each directory listed so far.
    listings: BTreeMap<PathBuf, BTreeSet<Vec<u8>>>,
    /// Directories (relative to the root) whose tracked children were checked.
    checked: BTreeSet<String>,
}

impl Walk<'_> {
    /// One walk from the root to `path`, a segment at a time. Answers what a fresh
    /// capture would have there, or `None` when only a full capture can tell.
    fn to(&mut self, path: &RepoPath) -> Option<Seen> {
        let text = path.as_str();
        let mut dir = self.target.root.to_path_buf();
        let mut end = 0;
        let mut segments = text.split('/').peekable();
        while let Some(segment) = segments.next() {
            let last = segments.peek().is_none();
            // Every directory on the way must still hold its tracked items.
            self.children_listed(text.get(..end)?, &dir)?;
            end += segment.len() + usize::from(end > 0);
            let so_far = text.get(..end)?;
            let next = dir.join(segment);
            if !self.names(&dir)?.contains(segment.as_bytes()) {
                return match fs::symlink_metadata(&next) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        Some(Seen::Absent(so_far.to_owned()))
                    }
                    // It resolves without being listed: another spelling.
                    _ => None,
                };
            }
            let meta = fs::symlink_metadata(&next).ok()?;
            let file_type = meta.file_type();
            if file_type.is_dir() {
                if self.target.options.excluded_dir_names.contains(segment) {
                    // Capture lists this directory and nothing below it. That holds
                    // only if it is tracked as excluded, and if the path reported
                    // below it is not another way to a file that is listed.
                    let key = CapturedPath::from_bytes(so_far.as_bytes());
                    let listed = self.tracked.snapshot.excluded_dirs().contains(&key);
                    let leaf = self.target.root.join(text);
                    let another_way = !last
                        && (leads_to_file_in_root(self.target.root, &leaf)
                            || fs::symlink_metadata(&leaf)
                                .is_ok_and(|m| m.file_type().is_file() && has_other_names(&m)));
                    return (listed && !another_way).then_some(Seen::Unchanged);
                }
                if last {
                    // A directory: its subtree is unknown.
                    return None;
                }
                dir = next;
                continue;
            }
            // A symlink or a file on the way; or, as the last segment, anything that is
            // not a regular file with one name that is not the policy file: a
            // symlink (it may have been written through), a FIFO, a socket, a device,
            // a second hard link.
            let plain = last
                && file_type.is_file()
                && !has_other_names(&meta)
                && (self.policy_file.is_none() || identity(&meta) != self.policy_file);
            if !plain {
                return None;
            }
            // From here on: the rules of directory capture for one regular file.
            let entry = match route_for(path, (self.target.options.classifier)(path)) {
                Route::Grammar(grammar) => grammar,
                route => {
                    return Some(Seen::Entry {
                        entry: ProjectEntry::NotOpened(route),
                        racy: false,
                    });
                }
            };
            if !fs::canonicalize(&next).is_ok_and(|resolved| resolved.starts_with(self.target.root))
            {
                return None;
            }
            return match read_bounded(&next, self.target.options.max_file_bytes).ok()? {
                Bounded::Bytes(bytes, modified) => Some(Seen::Entry {
                    entry: ProjectEntry::Captured(SourceFile::new(entry, bytes)),
                    racy: self.clock.racy(modified),
                }),
                Bounded::TooLarge(modified) => Some(Seen::Entry {
                    entry: ProjectEntry::Unread {
                        grammar: entry,
                        reason: UnreadReason::TooLarge,
                    },
                    racy: self.clock.racy(modified),
                }),
                Bounded::NotRegularFile => None,
            };
        }
        None
    }

    /// Requires every tracked item directly in the directory `rel` to be listed in it
    /// under its exact name, or to be pending itself, or to have a pending path below
    /// it. An item that is none of these was removed, and whatever reported it did
    /// not use its name.
    fn children_listed(&mut self, rel: &str, dir: &Path) -> Option<()> {
        if !self.checked.insert(rel.to_owned()) {
            return Some(());
        }
        self.names(dir)?;
        let names = self.listings.get(dir)?;
        let prefix = match rel {
            "" => String::new(),
            rel => format!("{rel}/"),
        };
        let start = CapturedPath::from_bytes(prefix.as_bytes());
        let below = |key: &&CapturedPath| key.as_str().starts_with(&prefix);
        let snapshot = &self.tracked.snapshot;
        let entries = snapshot
            .entries()
            .range(start.clone()..)
            .map(|(key, _)| key);
        let excluded = snapshot.excluded_dirs().range(start..);
        // shortcut: linear in the tracked items below `rel` (all of them for the
        // root); seek past each child's subtree if this shows in a profile.
        let mut previous = "";
        for key in entries.take_while(below).chain(excluded.take_while(below)) {
            let rest = key.as_str().get(prefix.len()..)?;
            let child = rest.split('/').next()?;
            if child == previous {
                continue;
            }
            previous = child;
            // An escaped name (a backslash, bytes that are not UTF-8) is compared by
            // its raw bytes and is never a pending path.
            let listed = if child.contains('\\') {
                let bytes = key.to_bytes();
                let name = bytes.get(prefix.len()..)?.split(|&b| b == b'/').next()?;
                names.contains(name)
            } else {
                names.contains(child.as_bytes()) || self.is_pending(&format!("{prefix}{child}"))
            };
            if !listed {
                return None;
            }
        }
        Some(())
    }

    /// Whether `path` is pending, or a path below it is.
    fn is_pending(&self, path: &str) -> bool {
        RepoPath::new(path).is_ok_and(|path| {
            // Names that merely begin like this one sort among its contents.
            self.pending
                .range(&path..)
                .take_while(|pending| pending.as_str().starts_with(path.as_str()))
                .any(|pending| {
                    let rest = &pending.as_str()[path.as_str().len()..];
                    rest.is_empty() || rest.starts_with('/')
                })
        })
    }

    /// The exact names in `dir`, listed once per call of [`paths`]. `None` when the
    /// directory cannot be listed.
    fn names(&mut self, dir: &Path) -> Option<&BTreeSet<Vec<u8>>> {
        if !self.listings.contains_key(dir) {
            let names = fs::read_dir(dir)
                .ok()?
                .map(|entry| entry.map(|entry| entry.file_name().as_encoded_bytes().to_vec()))
                .collect::<io::Result<_>>()
                .ok()?;
            self.listings.insert(dir.to_path_buf(), names);
        }
        self.listings.get(dir)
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
