//! Throwaway roots with a watcher and a scripted source. Each root is a fresh directory
//! under the system temporary directory, deleted when its guard drops.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use veryn_core::id::RepoPath;
use veryn_core::snapshot::{CapturedPath, GrammarId, ProjectSnapshot, SourceRoute};
use veryn_git::watch::{
    Change, ChangeSet, QueueSource, Reconciled, Reliability, SourceEvent, WatchLimits, Watcher,
};
use veryn_store::capture::{self, ProjectOptions};

/// A fresh directory, deleted on drop.
pub struct Dir {
    path: PathBuf,
}

impl Dir {
    pub fn new(label: &str) -> Self {
        let base = fs::canonicalize(std::env::temp_dir()).unwrap();
        let mut n = 0_u32;
        loop {
            let path = base.join(format!("veryn-watch-{label}-{}-{n}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self { path },
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => panic!("cannot create {}: {e}", path.display()),
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub fn write(root: &Path, rel: &str, contents: impl AsRef<[u8]>) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

pub fn set_mtime(path: &Path, time: SystemTime) {
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(time).unwrap();
}

pub fn mtime(path: &Path) -> SystemTime {
    fs::symlink_metadata(path).unwrap().modified().unwrap()
}

/// A small classifier in the shape of the real one: declarations first, then suffixes.
pub fn classify(path: &RepoPath) -> Option<SourceRoute> {
    let name = path.as_str().rsplit('/').next().unwrap();
    if name.ends_with(".d.ts") {
        return Some(SourceRoute::Declaration);
    }
    let (_, suffix) = name.rsplit_once('.')?;
    let id = match suffix {
        "ts" => "typescript",
        "py" => "python",
        _ => return None,
    };
    Some(SourceRoute::Grammar(GrammarId::new(id).unwrap()))
}

pub fn options() -> ProjectOptions {
    ProjectOptions::new(Arc::new(classify))
}

pub fn policy() -> RepoPath {
    RepoPath::new("policy.toml").unwrap()
}

pub fn key(path: &str) -> CapturedPath {
    CapturedPath::from_bytes(path.as_bytes())
}

/// A reconcile time long after every file a test writes, so no timestamp is racy.
pub fn later() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(4_102_444_800)
}

/// Directory capture of `root`: the oracle.
pub fn fresh(root: &Path) -> ProjectSnapshot {
    capture::project(root, &policy(), &options()).unwrap()
}

/// Asserts the watcher tracks exactly what a cold capture of its root returns now.
#[track_caller]
pub fn assert_fresh(watcher: &Watcher) {
    let expected = fresh(watcher.root());
    let tracked = watcher.snapshot().expect("reconciled");
    assert_eq!(tracked.manifest(), expected.manifest());
    assert_eq!(tracked, &expected);
    let mut cold =
        Watcher::new(watcher.root(), policy(), options(), WatchLimits::default()).unwrap();
    cold.rescan(later()).unwrap();
    assert_eq!(watcher.link_targets(), cold.link_targets());
}

/// One line per change: `+` added, `~` modified, `-` removed, then the path.
pub fn summary(changes: &ChangeSet) -> Vec<String> {
    changes
        .changes()
        .iter()
        .map(|(path, change)| {
            let sign = match change {
                Change::Added(_) => '+',
                Change::Modified(_) => '~',
                Change::Removed => '-',
            };
            format!("{sign}{path}")
        })
        .collect()
}

/// A root, its watcher and the source that feeds it. The root is a directory inside
/// the guard, so a test can put things beside it that are removed with it.
pub struct Rig {
    dir: Dir,
    root: PathBuf,
    pub watcher: Watcher,
    pub source: QueueSource,
}

impl Rig {
    /// A root holding `files`, with a watcher that is not yet reconciled and a source
    /// that has not started.
    pub fn cold(label: &str, files: &[(&str, &str)], limits: WatchLimits) -> Self {
        let dir = Dir::new(label);
        let root = dir.path().join("root");
        fs::create_dir(&root).unwrap();
        for (rel, contents) in files {
            write(&root, rel, contents);
        }
        let watcher = Watcher::new(&root, policy(), options(), limits).unwrap();
        Self {
            dir,
            root,
            watcher,
            source: QueueSource::new(1024),
        }
    }

    /// A root holding `files`, watched by a started source and reconciled once: the
    /// watcher is `Trusted` with nothing pending.
    pub fn trusted(label: &str, files: &[(&str, &str)]) -> Self {
        let mut rig = Self::cold(label, files, WatchLimits::default());
        rig.source.push(SourceEvent::Started);
        let first = rig.reconcile();
        assert_eq!(first.reliability, Reliability::Trusted);
        assert!(rig.watcher.pending().is_empty());
        rig
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// A path beside the root, inside the guard.
    pub fn beside(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    pub fn write(&self, rel: &str, contents: impl AsRef<[u8]>) {
        write(self.root(), rel, contents);
    }

    /// The source reports a change at `rel`, as an absolute path.
    pub fn changed(&mut self, rel: &str) {
        let path = self.root().join(rel);
        self.source.push(SourceEvent::Changed(path));
    }

    /// Takes in what the source holds, then reconciles.
    pub fn reconcile(&mut self) -> Reconciled {
        self.watcher.poll(&mut self.source);
        self.watcher.reconcile(later()).unwrap()
    }

    pub fn rescan(&mut self) -> Reconciled {
        self.watcher.rescan(later()).unwrap()
    }
}
