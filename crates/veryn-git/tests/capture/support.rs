//! Throwaway repositories. Each lives in a fresh directory under the system temporary
//! directory and is deleted when its guard drops. Git runs with no user or system
//! configuration, a fixed identity and fixed dates, so nothing depends on the machine
//! and nothing outside the directory is touched.

use std::fs;
use std::io;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use veryn_core::id::RepoPath;
use veryn_core::snapshot::{CapturedPath, GrammarId, ProjectSnapshot, SourceRoute};
use veryn_git::{GitCapture, GitError, Runtime};
use veryn_store::capture::{self as store_capture, ProjectOptions};

/// A fresh directory, deleted on drop. Repositories are created below it.
pub struct Sandbox {
    dir: PathBuf,
}

impl Sandbox {
    /// A directory no other sandbox can have: the name holds this process's id, the
    /// time it first made a sandbox, and a counter, and creation fails loudly instead
    /// of sharing a directory that already exists.
    pub fn new(label: &str) -> Self {
        static STARTED: OnceLock<u128> = OnceLock::new();
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let started = STARTED.get_or_init(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_nanos())
        });
        let base = fs::canonicalize(std::env::temp_dir()).unwrap();
        let dir = base.join(format!(
            "veryn-git-{label}-{}-{started}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        if let Err(e) = fs::create_dir(&dir) {
            panic!("cannot create sandbox {}: {e}", dir.display());
        }
        Self { dir }
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.dir.join(rel)
    }

    /// `git init` in a new directory `name`, on branch `main`.
    pub fn init(&self, name: &str) -> PathBuf {
        let root = self.path(name);
        fs::create_dir_all(&root).unwrap();
        self.git(&root, &["init", "-q"]);
        root
    }

    /// Runs git in `cwd` and returns its standard output. Panics when git is missing
    /// or the command fails: a test never passes because git could not run.
    pub fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let output = self.git_with_input(cwd, args, b"");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    /// Runs git in `cwd` with `input` on standard input, whatever its exit code.
    /// Panics when git cannot be started.
    pub fn git_with_input(&self, cwd: &Path, args: &[&str], input: &[u8]) -> Output {
        let mut child = Command::new("git")
            .current_dir(cwd)
            .args(["-c", "init.defaultBranch=main", "-c", "core.autocrlf=false"])
            // Pinned so a future default cannot change what these tests assume: object
            // names of 40 hex digits and refs stored as files. A git that does not
            // know a key ignores it.
            .args(["-c", "init.defaultObjectFormat=sha1"])
            .args(["-c", "init.defaultRefFormat=files"])
            // A commit must not leave detached maintenance running: it would take and
            // drop `objects/maintenance.lock` while a test compares the git directory.
            .args(["-c", "maintenance.auto=false", "-c", "gc.auto=0"])
            .args([
                "-c",
                "protocol.file.allow=always",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Test Author")
            .env("GIT_AUTHOR_EMAIL", "author@example.invalid")
            .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
            .env("GIT_COMMITTER_NAME", "Test Committer")
            .env("GIT_COMMITTER_EMAIL", "committer@example.invalid")
            .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the git binary is required by these tests and could not be started");
        // Inputs here are a few lines, far below a pipe's buffer.
        child.stdin.take().unwrap().write_all(input).unwrap();
        child.wait_with_output().unwrap()
    }

    /// Stages everything and commits it.
    pub fn commit_all(&self, root: &Path, message: &str) {
        self.git(root, &["add", "-A"]);
        self.git(root, &["commit", "-q", "--allow-empty", "-m", message]);
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

pub fn write(root: &Path, rel: &str, contents: impl AsRef<[u8]>) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

pub fn grammar(id: &str) -> GrammarId {
    GrammarId::new(id).unwrap()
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
        "js" => "javascript",
        _ => return None,
    };
    Some(SourceRoute::Grammar(grammar(id)))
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

/// Directory capture of `root`: the oracle every git capture is compared with.
pub fn directory(root: &Path) -> ProjectSnapshot {
    store_capture::project(root, &policy(), &options()).unwrap()
}

/// Asserts two snapshots are the same in every way a consumer can observe.
#[track_caller]
pub fn assert_same(left: &ProjectSnapshot, right: &ProjectSnapshot) {
    assert_eq!(left.manifest(), right.manifest());
    assert_eq!(left.digest(), right.digest());
    assert_eq!(left, right);
}

/// The first line of every script these tests write: asked to probe, do nothing.
const PROBE: &str = "--veryn-git-probe";

/// Writes an executable shell script and waits until it can be executed.
///
/// On Linux a script that was just written can fail to start with "text file busy"
/// while another test thread is between `fork` and `exec` and still holds the
/// descriptor it was written through. The script is therefore started once with an
/// argument that makes it exit at its first line, and that is retried while the
/// error is that one, so no test meets it later.
pub fn script(path: &Path, body: &str) {
    let text = format!("#!/bin/sh\n[ \"$1\" = {PROBE} ] && exit 0\n{body}\n");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    for _ in 0..500 {
        match Command::new(path).arg(PROBE).stdin(Stdio::null()).status() {
            Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Ok(status) if status.success() => return,
            other => panic!("cannot start {}: {other:?}", path.display()),
        }
    }
    panic!("{} stayed busy", path.display());
}

/// A Unix socket at `path`. A socket address is limited to about a hundred bytes,
/// less than a path inside a sandbox, so the socket is bound under a short name in
/// the temporary directory and moved into place.
pub fn socket_at(path: &Path) -> std::os::unix::net::UnixListener {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let short = fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!(
            "vg{}-{}.s",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    let listener = std::os::unix::net::UnixListener::bind(&short)
        .unwrap_or_else(|e| panic!("cannot bind a socket at {}: {e}", short.display()));
    fs::rename(&short, path).unwrap();
    listener
}

/// A committed repository with one source file.
pub fn repository(sandbox: &Sandbox) -> PathBuf {
    let root = sandbox.init("r");
    write(&root, "src/app.ts", "export const app = 1;\n");
    sandbox.commit_all(&root, "tree");
    root
}

/// Adds a linked worktree of `root` at `linked`, on a new branch `side`.
pub fn linked(sandbox: &Sandbox, root: &Path) -> PathBuf {
    let linked = sandbox.path("linked");
    let path = linked.to_str().unwrap();
    sandbox.git(root, &["worktree", "add", "-q", "-b", "side", path]);
    linked
}

/// Writes a tree object from `ls-tree -z` style records and returns its name.
/// `mktree` checks nothing about names or whether the objects exist, which is what
/// crafted trees need.
pub fn mktree(sandbox: &Sandbox, root: &Path, records: impl AsRef<[u8]>) -> String {
    let output = sandbox.git_with_input(root, &["mktree", "-z", "--missing"], records.as_ref());
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

pub fn blob(sandbox: &Sandbox, root: &Path, contents: &[u8]) -> String {
    let output = sandbox.git_with_input(root, &["hash-object", "-w", "--stdin"], contents);
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// Makes `tree` the tree of a new commit and points `main` at it, leaving the
/// worktree alone.
pub fn commit_tree(sandbox: &Sandbox, root: &Path, tree: &str) {
    let commit = sandbox.git(root, &["commit-tree", tree, "-m", "crafted"]);
    sandbox.git(root, &["update-ref", "refs/heads/main", commit.trim()]);
}

/// The file of the loose object `name` (`HEAD:src/app.ts`, `HEAD^{tree}`) resolves to.
pub fn object_file(sandbox: &Sandbox, root: &Path, name: &str) -> PathBuf {
    let id = sandbox.git(root, &["rev-parse", name]);
    let id = id.trim();
    root.join(".git/objects").join(&id[..2]).join(&id[2..])
}

pub fn capture(root: &Path) -> Result<GitCapture, GitError> {
    veryn_git::project(root, &policy(), &options())
}

/// Captures `root` and checks what must hold for every capture: the snapshot is
/// directory capture of the worktree, and the overlay applied to the base gives it
/// back.
pub fn checked(root: &Path) -> GitCapture {
    let captured = capture(root).unwrap();
    assert_same(captured.snapshot(), &directory(root));
    assert_same(
        &captured.overlay().apply(captured.base()).unwrap(),
        captured.snapshot(),
    );
    captured
}

/// Runs a capture and returns its result with the ids of the git processes it
/// started, after checking that none of them is still there.
pub fn traced(root: &Path, runtime: Runtime) -> (Result<GitCapture, GitError>, Vec<u32>) {
    let spawned = Arc::new(Mutex::new(Vec::new()));
    let runtime = Runtime {
        spawned: Some(Arc::clone(&spawned)),
        ..runtime
    };
    let result = veryn_git::project_with(root, &policy(), &options(), &runtime);
    let spawned = spawned.lock().unwrap().clone();
    for pid in &spawned {
        let listed = Command::new("ps")
            .args(["-p", &pid.to_string()])
            .output()
            .unwrap();
        assert!(
            !listed.status.success(),
            "git process {pid} was left behind"
        );
    }
    (result, spawned)
}

pub fn paths<'a>(paths: impl IntoIterator<Item = &'a CapturedPath>) -> Vec<&'a str> {
    paths.into_iter().map(|path| path.as_str()).collect()
}

pub fn replaced(captured: &GitCapture) -> Vec<&str> {
    paths(captured.overlay().replacements().keys())
}

pub fn tombstones(captured: &GitCapture) -> Vec<&str> {
    paths(captured.overlay().tombstones())
}

/// The text of a captured worktree file.
pub fn text<'a>(captured: &'a GitCapture, path: &str) -> &'a str {
    let entry = &captured.snapshot().entries()[&key(path)];
    entry.source().unwrap().text().unwrap()
}

/// The text of a captured base file.
pub fn base_text<'a>(captured: &'a GitCapture, path: &str) -> &'a str {
    let entry = &captured.base().entries()[&key(path)];
    entry.source().unwrap().text().unwrap()
}
