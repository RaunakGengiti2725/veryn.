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

/// A directory holding a program named `git` with the given shell body, and a
/// runtime that finds it first. `REAL` in the body is replaced by the real git.
fn fake_git(sandbox: &Sandbox, name: &str, body: &str) -> Runtime {
    let real = real_git_directory();
    let directory = sandbox.path(&format!("fake-{name}"));
    let body = body.replace("REAL", &format!("'{}'", real.join("git").display()));
    write(&directory, "git", format!("#!/bin/sh\n{body}\n"));
    fs::set_permissions(directory.join("git"), fs::Permissions::from_mode(0o755)).unwrap();
    Runtime {
        path: Some(std::env::join_paths([directory, real]).unwrap()),
        ..Runtime::from_environment()
    }
}

/// Real git for everything except the named subcommand, which runs `instead`.
fn git_except(sandbox: &Sandbox, name: &str, subcommand: &str, instead: &str) -> Runtime {
    let body = format!(
        "for a in \"$@\"; do\n  if [ \"$a\" = {subcommand} ]; then\n    {instead}\n    exit 0\n  fi\ndone\nexec REAL \"$@\""
    );
    fake_git(sandbox, name, &body)
}

/// The version gate, through the public path: a git older than the minimum, or one
/// whose version cannot be read, is refused before anything else is asked of it.
#[test]
fn an_old_or_unreadable_git_version_is_refused() {
    let sandbox = Sandbox::new("old-git");
    let root = repository(&sandbox);
    for (name, version) in [
        ("old", "git version 2.44.0"),
        ("older", "git version 1.9.5"),
        ("garbage", "this is not a version"),
        ("silent", ""),
    ] {
        let runtime = git_except(&sandbox, name, "version", &format!("echo '{version}'"));
        assert_eq!(
            capture_with(&root, &runtime).unwrap_err(),
            GitError::UnsupportedGit,
            "{version:?}"
        );
    }
    // The same wrapper reporting the minimum is accepted.
    let runtime = git_except(&sandbox, "minimum", "version", "echo 'git version 2.45.0'");
    assert!(capture_with(&root, &runtime).is_ok());
}

/// The tree listing succeeded, and then the batch process answers something other
/// than the blob the tree listed. Every such answer is an unreadable object, and
/// nothing past the header is trusted.
#[test]
fn a_batch_answer_that_contradicts_the_tree_is_an_unreadable_object() {
    let sandbox = Sandbox::new("lying-batch");
    let root = repository(&sandbox);
    let id = sandbox.git(&root, &["rev-parse", "HEAD:src/app.ts"]);
    let expected = GitError::Object(veryn_git::ObjectId::from_hex(id.trim().as_bytes()).unwrap());
    // The real blob is 22 bytes.
    for (name, answer) in [
        ("missing", r#"printf '%s missing\n' "$id""#),
        (
            "tree",
            r#"printf '%s tree 22\n0123456789012345678901\n' "$id""#,
        ),
        (
            "longer",
            r#"printf '%s blob 23\n01234567890123456789012\n' "$id""#,
        ),
        (
            "shorter",
            r#"printf '%s blob 21\n012345678901234567890\n' "$id""#,
        ),
        ("truncated", r#"printf '%s blob 22\nshort' "$id"; exit 0"#),
        (
            "overlong",
            r#"printf '%s blob 22\n0123456789012345678901extra\n' "$id""#,
        ),
        (
            "other",
            r#"printf '0000000000000000000000000000000000000000 blob 22\n0123456789012345678901\n'"#,
        ),
        ("nothing", "exit 0"),
    ] {
        let instead = format!("while read id; do {answer}; done");
        let runtime = git_except(&sandbox, name, "cat-file", &instead);
        assert_eq!(
            capture_with(&root, &runtime).unwrap_err(),
            expected,
            "{name}"
        );
    }
    // An honest answer in the same harness is accepted.
    let honest = r#"while read id; do printf '%s blob 22\nexport const app = 1;\n\n' "$id"; done"#;
    let runtime = git_except(&sandbox, "honest", "cat-file", honest);
    assert!(capture_with(&root, &runtime).unwrap().overlay().is_empty());
}

#[test]
fn output_that_is_not_understood_is_an_error() {
    let sandbox = Sandbox::new("garbled");
    let root = repository(&sandbox);
    let runtime = git_except(&sandbox, "tree", "ls-tree", r"printf 'garbage\0'");
    assert_eq!(
        capture_with(&root, &runtime).unwrap_err(),
        GitError::MalformedOutput {
            operation: "ls-tree"
        }
    );
    // Real git prints only four modes for a recursive listing, so any other can only
    // come from a git that is not git; it is still a typed error.
    let odd = r"printf '100600 blob 587be6b4c3f93f93c489c0111bba5596147a26cb       2\todd.ts\0'";
    let runtime = git_except(&sandbox, "mode", "ls-tree", odd);
    assert_eq!(
        capture_with(&root, &runtime).unwrap_err(),
        GitError::UnsupportedTreeEntry {
            path: crate::support::key("odd.ts"),
            mode: "100600".to_owned()
        }
    );
    let runtime = git_except(&sandbox, "head", "HEAD^{commit}", "echo not-an-object-name");
    assert_eq!(
        capture_with(&root, &runtime).unwrap_err(),
        GitError::MalformedOutput {
            operation: "rev-parse (HEAD)"
        }
    );
    let runtime = git_except(&sandbox, "locate", "--show-prefix", "echo maybe");
    assert_eq!(
        capture_with(&root, &runtime).unwrap_err(),
        GitError::MalformedOutput {
            operation: "rev-parse (locate)"
        }
    );
}

const ISOLATION_ROOT: &str = "VERYN_GIT_TEST_ISOLATION_ROOT";
const ISOLATION_EXPECTED: &str = "VERYN_GIT_TEST_ISOLATION_EXPECTED";
const ISOLATION_TRACE: &str = "VERYN_GIT_TEST_ISOLATION_TRACE";

fn fingerprint(captured: &GitCapture) -> String {
    format!(
        "{} {} {:?} {}",
        captured.base().digest(),
        captured.snapshot().digest(),
        captured.head(),
        captured.overlay().is_empty()
    )
}

/// The second half of the isolation test below, run in a process whose environment
/// is hostile. Run on its own, without that environment, it has nothing to check.
#[test]
fn isolation_child() {
    let Some(root) = std::env::var_os(ISOLATION_ROOT) else {
        return;
    };
    let expected = std::env::var(ISOLATION_EXPECTED).unwrap();
    let trace = PathBuf::from(std::env::var_os(ISOLATION_TRACE).unwrap());
    // The hostile variables really are set in this process.
    for name in [
        "GIT_DIR",
        "GIT_INDEX_FILE",
        "GIT_CONFIG_GLOBAL",
        "GIT_TRACE",
    ] {
        assert!(std::env::var_os(name).is_some(), "{name}");
    }
    let captured = veryn_git::project(Path::new(&root), &policy(), &options()).unwrap();
    assert_eq!(fingerprint(&captured), expected);
    assert!(
        !trace.exists(),
        "git saw GIT_TRACE from the calling process"
    );
}

/// Capture in a process whose environment tries everything: variables that point git
/// at another repository, index and object store, global and system configuration
/// files git cannot parse, a home directory with such a `.gitconfig`, configuration
/// injected through `GIT_CONFIG_COUNT`, and `GIT_TRACE` naming a file. The process
/// environment cannot be changed safely from inside a test, so the test binary is run
/// again with that environment and the child does the capture. The result must be the
/// one computed here, and git must not have written the trace file.
#[test]
fn the_calling_environment_does_not_reach_git() {
    let sandbox = Sandbox::new("isolation");
    let root = repository(&sandbox);
    let other = sandbox.init("other");
    write(&other, "secret.ts", "export const secret = 1;\n");
    sandbox.commit_all(&other, "other");
    let expected = fingerprint(&capture_with(&root, &Runtime::from_environment()).unwrap());

    let home = sandbox.path("home");
    write(&home, ".gitconfig", "[this is not\nconfiguration\n");
    write(&home, "git/config", "[this is not\nconfiguration\n");
    let broken = home.join(".gitconfig");
    let trace = sandbox.path("trace");
    let marker = sandbox.path("marker");
    plant(&sandbox.path("evil"), &marker);

    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "runner::isolation_child", "--test-threads=1"])
        .env(ISOLATION_ROOT, &root)
        .env(ISOLATION_EXPECTED, &expected)
        .env(ISOLATION_TRACE, &trace)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &home)
        .env("GIT_CONFIG_GLOBAL", &broken)
        .env("GIT_CONFIG_SYSTEM", &broken)
        .env("GIT_CONFIG_NOSYSTEM", "0")
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "core.fsmonitor")
        .env("GIT_CONFIG_VALUE_0", sandbox.path("evil"))
        .env("GIT_DIR", other.join(".git"))
        .env("GIT_WORK_TREE", &other)
        .env("GIT_COMMON_DIR", other.join(".git"))
        .env("GIT_INDEX_FILE", &broken)
        .env("GIT_OBJECT_DIRECTORY", other.join(".git/objects"))
        .env(
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            other.join(".git/objects"),
        )
        .env("GIT_CEILING_DIRECTORIES", &root)
        .env("GIT_NAMESPACE", "elsewhere")
        .env("GIT_EXEC_PATH", sandbox.path("no-such-exec-path"))
        .env("GIT_TRACE", &trace)
        .env("GIT_NO_LAZY_FETCH", "0")
        .env("GIT_OPTIONAL_LOCKS", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "child failed:\n{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!trace.exists());
    assert!(!marker.exists());

    // Control: the same environment does break, redirect and trace an ordinary git.
    let ordinary = Command::new(real_git_directory().join("git"))
        .current_dir(&root)
        .args(["rev-parse", "--absolute-git-dir"])
        .env("GIT_DIR", other.join(".git"))
        .env("GIT_TRACE", &trace)
        .output()
        .unwrap();
    let reported = String::from_utf8_lossy(&ordinary.stdout);
    assert_eq!(Path::new(reported.trim()), other.join(".git"));
    assert!(trace.exists(), "GIT_TRACE was never live");
    let broken_home = Command::new(real_git_directory().join("git"))
        .current_dir(&root)
        .args(["rev-parse", "HEAD"])
        .env("GIT_CONFIG_GLOBAL", &broken)
        .output()
        .unwrap();
    assert!(
        !broken_home.status.success(),
        "the broken configuration was never live"
    );
}
