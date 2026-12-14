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

use crate::support::{Sandbox, options, policy, script, write};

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
    let body = format!("echo ran >> '{}'\nexit 1", sentinel.display());
    script(path, &body);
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
    for (index, path) in unavailable.into_iter().enumerate() {
        // The last two name the repository's own directories by absolute path.
        let expected = if index < 5 {
            GitError::GitUnavailable(io::ErrorKind::NotFound)
        } else {
            GitError::GitInsideRoot
        };
        assert_eq!(
            capture_with(&root, &with(path.clone())).unwrap_err(),
            expected,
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

/// Runs a capture and returns its result with the ids of the git processes it
/// started, after checking that none of them is still there.
fn traced(root: &Path, runtime: Runtime) -> (Result<GitCapture, GitError>, Vec<u32>) {
    let spawned = Arc::new(Mutex::new(Vec::new()));
    let runtime = Runtime {
        spawned: Some(Arc::clone(&spawned)),
        ..runtime
    };
    let result = capture_with(root, &runtime);
    let spawned = spawned.lock().unwrap().clone();
    for pid in &spawned {
        assert!(!alive(*pid), "git process {pid} was left behind");
    }
    (result, spawned)
}

/// Deadlines short enough to wait out in a test. Only for captures that are expected
/// to time out: a slow machine can then only make the expected thing happen.
fn impatient() -> Runtime {
    Runtime {
        command_deadline: Duration::from_secs(2),
        listing_deadline: Duration::from_secs(2),
        blob_deadline: Duration::from_secs(2),
        ..Runtime::from_environment()
    }
}

#[track_caller]
fn assert_timeout(result: Result<GitCapture, GitError>, operation: &str) {
    match result {
        Err(GitError::Timeout { operation: timed }) => assert_eq!(timed, operation),
        other => panic!("{other:?}"),
    }
}

fn object_file(sandbox: &Sandbox, root: &Path, name: &str) -> PathBuf {
    let id = sandbox.git(root, &["rev-parse", name]);
    let id = id.trim();
    root.join(".git/objects").join(&id[..2]).join(&id[2..])
}

/// A FIFO where git expects a file would make git wait forever. Everywhere the
/// layout check looks, a FIFO is refused by its type before any git process starts,
/// and without being opened.
#[test]
fn a_fifo_in_the_git_directory_is_refused_before_git_runs() {
    let sandbox = Sandbox::new("fifo-refused");
    let root = repository(&sandbox);
    let (clean, spawned) = traced(&root, Runtime::from_environment());
    assert!(clean.is_ok() && !spawned.is_empty());
    sandbox.git(&root, &["branch", "side"]);

    // Each is reported by name, relative to the git directory, and git never runs.
    let refused = |path: PathBuf| {
        let saved = fs::read(&path).ok();
        fifo(&path);
        let (result, spawned) = traced(&root, Runtime::from_environment());
        let name = path.strip_prefix(root.join(".git")).unwrap();
        assert_eq!(
            result.unwrap_err(),
            GitError::UnsupportedGitDirEntry {
                path: name.to_str().unwrap().to_owned()
            }
        );
        assert_eq!(spawned, [0_u32; 0], "git ran for {}", path.display());
        fs::remove_file(&path).unwrap();
        if let Some(saved) = saved {
            fs::write(&path, saved).unwrap();
        }
        assert!(capture_with(&root, &Runtime::from_environment()).is_ok());
    };
    for file in [
        "HEAD",
        "config",
        "config.worktree",
        "packed-refs",
        "shallow",
        "info/grafts",
        "refs/heads/main",
        "refs/heads/side",
        "objects/pack/pack-0.pack",
        "objects/info/alternates",
    ] {
        refused(root.join(".git").join(file));
    }
    for object in ["HEAD:src/app.ts", "HEAD^{tree}", "HEAD"] {
        refused(object_file(&sandbox, &root, object));
    }

    // The same files of the common directory, reached from a linked worktree, and
    // the linked worktree's own `HEAD` and refs.
    let linked = sandbox.path("linked");
    sandbox.git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "other",
            linked.to_str().unwrap(),
        ],
    );
    let admin = "worktrees/linked";
    fs::create_dir_all(root.join(".git").join(admin).join("refs/bisect")).unwrap();
    for file in [
        "shallow".to_owned(),
        "info/grafts".to_owned(),
        "refs/heads/other".to_owned(),
        format!("{admin}/HEAD"),
        format!("{admin}/config.worktree"),
        format!("{admin}/refs/bisect/bad"),
    ] {
        let path = root.join(".git").join(&file);
        let saved = fs::read(&path).ok();
        fifo(&path);
        let (result, spawned) = traced(&linked, Runtime::from_environment());
        assert_eq!(
            result.unwrap_err(),
            GitError::UnsupportedGitDirEntry { path: file.clone() }
        );
        assert_eq!(spawned, [0_u32; 0], "git ran for {file}");
        fs::remove_file(&path).unwrap();
        if let Some(saved) = saved {
            fs::write(&path, saved).unwrap();
        }
        assert!(capture_with(&linked, &Runtime::from_environment()).is_ok());
    }
}

/// A file named by `include.path` can be anywhere, so the layout check cannot see
/// it. Git blocks on the FIFO; the deadline ends the capture, and the process.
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
    let started = Instant::now();
    let (result, spawned) = traced(&root, impatient());
    assert!(
        matches!(result, Err(GitError::Timeout { .. })),
        "{result:?}"
    );
    // `git version` reads no configuration and finishes; the next command blocks.
    assert_eq!(spawned.len(), 2);
    assert!(started.elapsed() < Duration::from_secs(60), "capture hung");
}

/// A directory holding a program named `git` with the given shell body, and a
/// runtime that finds it first. `REAL` in the body is replaced by the real git.
fn fake_git(sandbox: &Sandbox, name: &str, body: &str) -> Runtime {
    let real = real_git_directory();
    let directory = sandbox.path(&format!("fake-{name}"));
    let body = body.replace("REAL", &format!("'{}'", real.join("git").display()));
    script(&directory.join("git"), &body);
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
    // A good version printed by a command that failed is not believed.
    let failing = "echo 'git version 2.54.0'\n    exit 1";
    let runtime = git_except(&sandbox, "failing", "version", failing);
    assert_eq!(
        capture_with(&root, &runtime).unwrap_err(),
        GitError::UnsupportedGit
    );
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

/// A process that closes its output and stays is still bound by the deadline.
#[test]
fn a_process_that_closes_its_output_and_stays_times_out() {
    let sandbox = Sandbox::new("closed-output");
    let root = repository(&sandbox);
    let stay = "exec 1>&-\n    exec /bin/sleep 30";
    let runtime = Runtime {
        path: git_except(&sandbox, "stay", "symbolic-ref", stay).path,
        ..impatient()
    };
    let started = Instant::now();
    let (result, _) = traced(&root, runtime);
    assert_timeout(result, "symbolic-ref");
    // Well before the process would have ended by itself.
    assert!(started.elapsed() < Duration::from_secs(20));
}

/// Each kind of command runs under its own deadline: the listing under the listing
/// deadline, a short command under the command deadline, a blob under the blob
/// deadline. In each case the other deadlines are far away, so only the right one
/// can end the capture this soon.
#[test]
fn each_kind_of_command_has_its_own_deadline() {
    let sandbox = Sandbox::new("deadlines");
    let root = repository(&sandbox);
    let far = Duration::from_secs(3600);
    let near = Duration::from_secs(2);
    let patient = Runtime {
        command_deadline: far,
        listing_deadline: far,
        blob_deadline: far,
        ..Runtime::from_environment()
    };
    let cases = [
        (
            "ls-tree",
            "ls-tree",
            Runtime {
                listing_deadline: near,
                ..patient.clone()
            },
        ),
        (
            "symbolic-ref",
            "symbolic-ref",
            Runtime {
                command_deadline: near,
                ..patient.clone()
            },
        ),
        (
            "cat-file",
            "cat-file",
            Runtime {
                blob_deadline: near,
                ..patient.clone()
            },
        ),
    ];
    for (subcommand, operation, runtime) in cases {
        let runtime = Runtime {
            path: git_except(&sandbox, subcommand, subcommand, "exec /bin/sleep 30").path,
            ..runtime
        };
        let started = Instant::now();
        let (result, _) = traced(&root, runtime);
        assert_timeout(result, operation);
        // Well before the process would have ended by itself.
        assert!(started.elapsed() < Duration::from_secs(20), "{subcommand}");
    }
}

/// Git's own `PATH` holds only the absolute entries outside the root, each once.
#[test]
fn git_is_given_only_the_kept_path_entries() {
    let sandbox = Sandbox::new("child-path");
    let root = repository(&sandbox);
    let record = sandbox.path("recorded-path");
    let body = format!(
        "printf '%s' \"$PATH\" > '{}'\nexec REAL \"$@\"",
        record.display()
    );
    let fake = fake_git(&sandbox, "record", &body);
    let fake_dir = sandbox.path("fake-record");
    let real = fs::canonicalize(real_git_directory()).unwrap();
    plant(&root.join("bin/git"), &sandbox.path("sentinel"));

    let mixed = std::env::join_paths([
        Path::new(""),
        Path::new("."),
        Path::new("relative/bin"),
        &root.join("bin"),
        &fake_dir,
        &sandbox.path("does-not-exist"),
        &real,
        &fake_dir,
    ])
    .unwrap();
    let runtime = Runtime {
        path: Some(mixed),
        ..fake
    };
    assert!(capture_with(&root, &runtime).is_ok());
    let expected = std::env::join_paths([&fake_dir, &real]).unwrap();
    assert_eq!(
        fs::read_to_string(&record).unwrap(),
        expected.to_str().unwrap()
    );
    assert!(!sandbox.path("sentinel").exists());
}

/// Entries that hold something named `git` that is not a usable program are passed
/// over, and a link to a program inside the repository is not followed into it.
#[test]
fn unusable_git_entries_are_skipped() {
    let sandbox = Sandbox::new("unusable-git");
    let root = repository(&sandbox);
    let sentinel = sandbox.path("sentinel");
    plant(&root.join("tools/git"), &sentinel);
    let real = real_git_directory();

    let not_executable = sandbox.path("not-executable");
    write(&not_executable, "git", "#!/bin/sh\nexit 1\n");
    fs::set_permissions(
        not_executable.join("git"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    let directory = sandbox.path("directory");
    fs::create_dir_all(directory.join("git")).unwrap();
    let link = sandbox.path("link");
    fs::create_dir(&link).unwrap();
    std::os::unix::fs::symlink(root.join("tools/git"), link.join("git")).unwrap();
    let dangling = sandbox.path("dangling");
    fs::create_dir(&dangling).unwrap();
    std::os::unix::fs::symlink(sandbox.path("nowhere"), dangling.join("git")).unwrap();

    let expected = capture_with(&root, &Runtime::from_environment()).unwrap();
    let with = |directories: &[&Path]| Runtime {
        path: Some(std::env::join_paths(directories).unwrap()),
        ..Runtime::from_environment()
    };
    let skipped = [&not_executable, &directory, &link, &dangling];
    let mut all: Vec<&Path> = skipped.iter().map(|path| path.as_path()).collect();
    all.push(&real);
    assert_eq!(capture_with(&root, &with(&all)).unwrap(), expected);

    // Without a usable git behind them: nothing is found, and when the only git is
    // one inside the root (directly or through the link), the error says so.
    assert_eq!(
        capture_with(&root, &with(&[&not_executable, &directory, &dangling])).unwrap_err(),
        GitError::GitUnavailable(io::ErrorKind::NotFound)
    );
    for inside in [link.as_path(), &root.join("tools")] {
        assert_eq!(
            capture_with(&root, &with(&[&not_executable, inside])).unwrap_err(),
            GitError::GitInsideRoot
        );
    }
    assert!(!sentinel.exists(), "a git program from the repository ran");
}

/// A tree of a few small objects that names a hundred million paths. The listing is
/// cut off by counting entries as they arrive, long before a byte or time bound.
#[test]
fn a_tree_bomb_is_refused_by_counting_entries() {
    let sandbox = Sandbox::new("tree-bomb");
    let root = repository(&sandbox);
    let blob = sandbox.git(&root, &["rev-parse", "HEAD:src/app.ts"]);
    let mut level = blob.trim().to_owned();
    let mut kind = ("100644", "blob");
    for _ in 0..4 {
        let records: String = (0..100)
            .map(|n| format!("{} {} {level}\tn{n:02}\0", kind.0, kind.1))
            .collect();
        let tree = sandbox.git_with_input(&root, &["mktree", "-z"], records.as_bytes());
        level = String::from_utf8(tree.stdout).unwrap().trim().to_owned();
        kind = ("040000", "tree");
    }
    let commit = sandbox.git(&root, &["commit-tree", &level, "-m", "bomb"]);
    sandbox.git(&root, &["update-ref", "refs/heads/main", commit.trim()]);

    let bounded = |max_tree_entries| Runtime {
        max_tree_entries,
        ..Runtime::from_environment()
    };
    // Far below the documented bound, so the test is quick; the bound works the same
    // way at any size, and git needs seconds per million entries.
    let started = Instant::now();
    for max in [0, 1, 5000] {
        let (result, _) = traced(&root, bounded(max));
        assert_eq!(result.unwrap_err(), GitError::TreeTooLarge, "{max}");
    }
    assert!(started.elapsed() < veryn_git::LISTING_DEADLINE / 4);

    // The bound is exact: a tree of 100 entries passes at 100 and not at 99.
    let records: String = (0..100)
        .map(|n| format!("100644 blob {}\tn{n:02}.md\0", blob.trim()))
        .collect();
    let tree = sandbox.git_with_input(&root, &["mktree", "-z"], records.as_bytes());
    let tree = String::from_utf8(tree.stdout).unwrap();
    let commit = sandbox.git(&root, &["commit-tree", tree.trim(), "-m", "hundred"]);
    sandbox.git(&root, &["update-ref", "refs/heads/main", commit.trim()]);
    assert_eq!(
        capture_with(&root, &bounded(99)).unwrap_err(),
        GitError::TreeTooLarge
    );
    assert_eq!(
        capture_with(&root, &bounded(100))
            .unwrap()
            .base()
            .entries()
            .len(),
        100
    );
}
