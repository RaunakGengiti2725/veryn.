//! How git is found and bounded: a repository can neither supply the `git` that runs
//! nor make a capture wait forever.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use veryn_git::{GitCapture, GitError, Runtime};

use crate::support::{Sandbox, options, policy, write};

fn repository(sandbox: &Sandbox) -> PathBuf {
    let root = sandbox.init("r");
    write(&root, "src/app.ts", "export const app = 1;\n");
    sandbox.commit_all(&root, "tree");
    root
}

fn capture_with(root: &Path, runtime: &Runtime) -> Result<GitCapture, GitError> {
    veryn_git::project_with(root, &policy(), &options(), runtime)
}

/// The directory of the real git, found the way the crate must find it: in an
/// absolute entry of this process's `PATH`.
fn real_git_directory() -> PathBuf {
    let path = std::env::var_os("PATH").expect("PATH is required by these tests");
    std::env::split_paths(&path)
        .filter(|directory| directory.is_absolute())
        .find(|directory| directory.join("git").is_file())
        .expect("the git binary is required by these tests and was not found on PATH")
}

/// An executable named `git` that records that it ran.
fn plant(path: &Path, sentinel: &Path) {
    let script = format!("#!/bin/sh\necho ran >> '{}'\nexit 1\n", sentinel.display());
    write(
        path.parent().unwrap(),
        path.file_name().unwrap().to_str().unwrap(),
        script,
    );
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// A repository that ships its own `git`, at its top and in `node_modules/.bin`.
/// Git runs with the repository as its working directory, so a relative or empty
/// `PATH` entry would find those. Only absolute entries outside the root are searched,
/// and the repository's programs never run.
#[test]
fn a_git_program_inside_the_repository_is_never_run() {
    let sandbox = Sandbox::new("planted-git");
    let root = repository(&sandbox);
    let sentinel = sandbox.path("sentinel");
    plant(&root.join("git"), &sentinel);
    plant(&root.join("node_modules/.bin/git"), &sentinel);

    let real = real_git_directory();
    let join = |parts: &[&OsStr]| std::env::join_paths(parts).unwrap();
    let with = |path: Option<OsString>| Runtime {
        path,
        ..Runtime::from_environment()
    };
    let expected = capture_with(&root, &with(Some(real.clone().into()))).unwrap();
    let bin = root.join("node_modules/.bin");

    // No absolute entry outside the root holds git: a typed error, nothing run.
    let unavailable: [Option<OsString>; 7] = [
        None,
        Some("".into()),
        Some(".".into()),
        Some(":".into()),
        Some("./node_modules/.bin:.".into()),
        Some(root.clone().into()),
        Some(join(&[bin.as_os_str(), root.as_os_str()])),
    ];
    for path in unavailable {
        assert_eq!(
            capture_with(&root, &with(path.clone())).unwrap_err(),
            GitError::GitUnavailable(io::ErrorKind::NotFound),
            "{path:?}"
        );
    }
    // The repository's entries come first, in every spelling; the real git still wins.
    let found = [
        join(&[OsStr::new(""), real.as_os_str()]),
        join(&[OsStr::new("."), real.as_os_str()]),
        join(&[OsStr::new("./node_modules/.bin"), real.as_os_str()]),
        join(&[bin.as_os_str(), root.as_os_str(), real.as_os_str()]),
    ];
    for path in found {
        assert_eq!(
            capture_with(&root, &with(Some(path.clone()))).unwrap(),
            expected,
            "{path:?}"
        );
    }
    assert!(!sentinel.exists(), "a git program from the repository ran");

    // Control: the planted program does record a run.
    let _ = Command::new(root.join("git")).status().unwrap();
    assert!(sentinel.exists());
}

fn fifo(path: &Path) {
    let _ = fs::remove_file(path);
    let made = Command::new("mkfifo").arg(path).status().unwrap();
    assert!(made.success(), "mkfifo {}", path.display());
}

fn alive(pid: u32) -> bool {
    let listed = Command::new("ps")
        .args(["-p", &pid.to_string()])
        .output()
        .unwrap();
    listed.status.success()
}

/// Captures with short deadlines and checks the two things every hang test needs: the
/// call came back, and no git process it started is still there.
fn bounded(root: &Path) -> Result<GitCapture, GitError> {
    let spawned = Arc::new(Mutex::new(Vec::new()));
    let runtime = Runtime {
        command_deadline: Duration::from_secs(3),
        listing_deadline: Duration::from_secs(3),
        blob_deadline: Duration::from_secs(3),
        spawned: Some(Arc::clone(&spawned)),
        ..Runtime::from_environment()
    };
    let started = Instant::now();
    let result = capture_with(root, &runtime);
    assert!(started.elapsed() < Duration::from_secs(60), "capture hung");
    let spawned = spawned.lock().unwrap();
    assert!(!spawned.is_empty());
    for pid in spawned.iter() {
        assert!(!alive(*pid), "git process {pid} was left behind");
    }
    result
}

#[track_caller]
fn assert_timeout(result: Result<GitCapture, GitError>) {
    let error = result.unwrap_err();
    assert!(matches!(error, GitError::Timeout { .. }), "{error:?}");
}

fn object_file(sandbox: &Sandbox, root: &Path, name: &str) -> PathBuf {
    let id = sandbox.git(root, &["rev-parse", name]);
    let id = id.trim();
    root.join(".git/objects").join(&id[..2]).join(&id[2..])
}

/// Git opens each of these files and blocks forever on a FIFO with no writer. Every
/// one must end as a typed timeout with the process killed and reaped.
#[test]
fn a_fifo_for_head_times_out() {
    let sandbox = Sandbox::new("fifo-head");
    let root = repository(&sandbox);
    assert!(bounded(&root).is_ok());
    fifo(&root.join(".git/HEAD"));
    assert_timeout(bounded(&root));
}

#[test]
fn a_fifo_for_the_configuration_times_out() {
    let sandbox = Sandbox::new("fifo-config");
    let root = repository(&sandbox);
    fifo(&root.join(".git/config"));
    assert_timeout(bounded(&root));
}

#[test]
fn a_fifo_for_an_included_configuration_times_out() {
    let sandbox = Sandbox::new("fifo-include");
    let root = repository(&sandbox);
    let included = sandbox.path("included");
    sandbox.git(
        &root,
        &["config", "include.path", included.to_str().unwrap()],
    );
    fifo(&included);
    assert_timeout(bounded(&root));
}

#[test]
fn a_fifo_for_a_branch_ref_times_out() {
    let sandbox = Sandbox::new("fifo-ref");
    let root = repository(&sandbox);
    fifo(&root.join(".git/refs/heads/main"));
    assert_timeout(bounded(&root));
}

#[test]
fn a_fifo_for_packed_refs_times_out() {
    let sandbox = Sandbox::new("fifo-packed");
    let root = repository(&sandbox);
    sandbox.git(&root, &["pack-refs", "--all"]);
    assert!(!root.join(".git/refs/heads/main").exists());
    fifo(&root.join(".git/packed-refs"));
    assert_timeout(bounded(&root));
}

#[test]
fn a_fifo_for_a_blob_times_out() {
    let sandbox = Sandbox::new("fifo-blob");
    let root = repository(&sandbox);
    fifo(&object_file(&sandbox, &root, "HEAD:src/app.ts"));
    assert_timeout(bounded(&root));
}

#[test]
fn a_fifo_for_a_tree_or_commit_times_out() {
    let sandbox = Sandbox::new("fifo-tree");
    let root = repository(&sandbox);
    let tree = object_file(&sandbox, &root, "HEAD^{tree}");
    let saved = fs::read(&tree).unwrap();
    fifo(&tree);
    assert_timeout(bounded(&root));
    fs::remove_file(&tree).unwrap();
    fs::write(&tree, saved).unwrap();
    assert!(bounded(&root).is_ok());
    fifo(&object_file(&sandbox, &root, "HEAD"));
    assert_timeout(bounded(&root));
}
