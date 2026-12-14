//! The base is filled only from the repository that owns the worktree.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use veryn_git::{GitCapture, GitError, Runtime};

use crate::support::{Sandbox, key, options, policy, socket_at, write};

fn capture(root: &Path) -> Result<GitCapture, GitError> {
    veryn_git::project(root, &policy(), &options())
}

/// Another repository, whose content must never appear in a base.
fn other(sandbox: &Sandbox) -> PathBuf {
    let other = sandbox.init("other");
    write(&other, "secret.ts", "export const secret = 1;\n");
    sandbox.commit_all(&other, "other");
    other
}

fn repository(sandbox: &Sandbox) -> PathBuf {
    let root = sandbox.init("r");
    write(&root, "src/app.ts", "export const app = 1;\n");
    sandbox.commit_all(&root, "tree");
    root
}

fn linked(sandbox: &Sandbox, root: &Path) -> PathBuf {
    let linked = sandbox.path("linked");
    sandbox.git(
        root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            linked.to_str().unwrap(),
        ],
    );
    linked
}

#[test]
fn a_dot_git_file_naming_another_repository_is_refused() {
    let sandbox = Sandbox::new("gitfile");
    let other = other(&sandbox);
    let root = sandbox.path("r");
    write(&root, "src/app.ts", "export const app = 1;\n");
    write(
        &root,
        ".git",
        format!("gitdir: {}\n", other.join(".git").display()),
    );
    assert_eq!(capture(&root).unwrap_err(), GitError::ExternalGitDir);
}

#[test]
fn a_dot_git_symlink_is_refused() {
    let sandbox = Sandbox::new("gitlink");
    let other = other(&sandbox);
    let root = sandbox.path("r");
    write(&root, "src/app.ts", "export const app = 1;\n");
    symlink(other.join(".git"), root.join(".git")).unwrap();
    assert_eq!(capture(&root).unwrap_err(), GitError::ExternalGitDir);

    // Even a link to the repository's own, moved, git directory: `.git` must be real.
    let own = repository(&sandbox);
    fs::rename(own.join(".git"), sandbox.path("moved.git")).unwrap();
    symlink(sandbox.path("moved.git"), own.join(".git")).unwrap();
    assert_eq!(capture(&own).unwrap_err(), GitError::ExternalGitDir);
}

#[test]
fn a_rewritten_commondir_is_refused() {
    let sandbox = Sandbox::new("commondir");
    let other = other(&sandbox);
    let root = repository(&sandbox);
    assert!(capture(&root).is_ok());
    write(
        &root,
        ".git/commondir",
        format!("{}\n", other.join(".git").display()),
    );
    // Refused by the inspection alone: git is not asked.
    let (result, ran) = counted(&root);
    assert_eq!(result.unwrap_err(), GitError::ExternalGitDir);
    assert_eq!(ran, 0);
}

#[test]
fn alternates_are_refused() {
    let sandbox = Sandbox::new("alternates");
    let other = other(&sandbox);
    let root = repository(&sandbox);
    let alternates = root.join(".git/objects/info/alternates");

    // An empty file borrows nothing.
    fs::write(&alternates, "").unwrap();
    assert!(capture(&root).is_ok());

    fs::write(
        &alternates,
        format!("{}\n", other.join(".git/objects").display()),
    )
    .unwrap();
    assert_eq!(capture(&root).unwrap_err(), GitError::ExternalObjectStore);

    // A FIFO there is refused by its type, without being opened.
    fs::remove_file(&alternates).unwrap();
    assert!(
        Command::new("mkfifo")
            .arg(&alternates)
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(
        capture(&root).unwrap_err(),
        GitError::UnsupportedGitDirEntry {
            path: "objects/info/alternates".to_owned()
        }
    );
    fs::remove_file(&alternates).unwrap();

    // So is a symlink, to a file or in place of a directory.
    symlink(other.join(".git/HEAD"), &alternates).unwrap();
    assert_eq!(capture(&root).unwrap_err(), GitError::ExternalObjectStore);
    fs::remove_file(&alternates).unwrap();
    assert!(capture(&root).is_ok());

    fs::rename(root.join(".git/objects"), sandbox.path("objects")).unwrap();
    symlink(other.join(".git/objects"), root.join(".git/objects")).unwrap();
    assert_eq!(capture(&root).unwrap_err(), GitError::ExternalObjectStore);
}

/// A linked worktree is accepted only through the repository that created it.
#[test]
fn a_linked_worktree_must_be_pointed_back_to() {
    let sandbox = Sandbox::new("linked-confined");
    let other = other(&sandbox);
    let root = repository(&sandbox);
    let linked = linked(&sandbox, &root);
    let genuine = capture(&linked).unwrap();
    assert!(genuine.overlay().is_empty());
    assert!(genuine.base().entries().contains_key(&key("src/app.ts")));

    // A directory that copies the linked worktree's `.git` file is not that worktree.
    let copy = sandbox.path("copy");
    write(&copy, "src/app.ts", "export const app = 1;\n");
    fs::copy(linked.join(".git"), copy.join(".git")).unwrap();
    assert_eq!(capture(&copy).unwrap_err(), GitError::ExternalGitDir);

    // The linked worktree's common directory rewritten to another repository.
    let admin = root.join(".git/worktrees/linked");
    write(
        &admin,
        "commondir",
        format!("{}\n", other.join(".git").display()),
    );
    assert_eq!(capture(&linked).unwrap_err(), GitError::ExternalGitDir);
    write(&admin, "commondir", "../..\n");
    assert_eq!(capture(&linked).unwrap(), genuine);

    // The back-pointer naming somewhere else, or replaced by a FIFO.
    write(
        &admin,
        "gitdir",
        format!("{}\n", copy.join(".git").display()),
    );
    assert_eq!(capture(&linked).unwrap_err(), GitError::ExternalGitDir);
    fs::remove_file(admin.join("gitdir")).unwrap();
    assert!(
        Command::new("mkfifo")
            .arg(admin.join("gitdir"))
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(capture(&linked).unwrap_err(), GitError::ExternalGitDir);
}

/// A submodule's git directory lives in its parent repository, so its worktree is not
/// accepted as a capture root. From the parent it is captured as files.
#[test]
fn a_submodule_worktree_is_not_a_capture_root() {
    let sandbox = Sandbox::new("submodule-root");
    let library = other(&sandbox);
    let root = repository(&sandbox);
    sandbox.git(
        &root,
        &[
            "submodule",
            "-q",
            "add",
            library.to_str().unwrap(),
            "vendor/library",
        ],
    );
    sandbox.commit_all(&root, "add submodule");
    assert_eq!(
        capture(&root.join("vendor/library")).unwrap_err(),
        GitError::ExternalGitDir
    );
    assert!(capture(&root).is_ok());
}

/// Captures and returns the result with the number of git processes started.
fn counted(root: &Path) -> (Result<GitCapture, GitError>, usize) {
    let spawned = Arc::new(Mutex::new(Vec::new()));
    let runtime = Runtime {
        spawned: Some(Arc::clone(&spawned)),
        ..Runtime::from_environment()
    };
    let result = veryn_git::project_with(root, &policy(), &options(), &runtime);
    let count = spawned.lock().unwrap().len();
    (result, count)
}

/// The victim: a repository with `secret.ts`, its objects packed.
fn victim(sandbox: &Sandbox) -> PathBuf {
    let victim = other(sandbox);
    sandbox.git(&victim, &["repack", "-a", "-d", "-q"]);
    victim
}

/// Removes whatever is at `link` and makes it a symlink to `target`.
fn relink(target: &Path, link: &Path) {
    match fs::symlink_metadata(link) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(link).unwrap(),
        Ok(_) => fs::remove_file(link).unwrap(),
        Err(_) => {}
    }
    symlink(target, link).unwrap();
}

/// A fresh attacker repository with one file of its own, changed by `plant`, must be
/// refused with `expected` before any git process runs.
fn refused(label: &str, expected: GitError, plant: &dyn Fn(&Path, &Path)) {
    let sandbox = Sandbox::new(label);
    let victim = victim(&sandbox);
    let root = sandbox.init("r");
    write(&root, "own.ts", "export const own = 1;\n");
    sandbox.commit_all(&root, "own");
    let (clean, ran) = counted(&root);
    assert!(clean.is_ok() && ran > 0);

    plant(&root.join(".git"), &victim.join(".git"));
    let (result, ran) = counted(&root);
    // An error, so no base exists that could hold `secret.ts`; and git never read
    // the other repository, because it never ran.
    assert_eq!(result.unwrap_err(), expected, "{label}");
    assert_eq!(ran, 0, "{label}");
}

/// The reported case: the pack directory and a branch ref are symlinks into another
/// repository, which made its tree the base.
#[test]
fn a_symlinked_pack_directory_and_ref_are_refused() {
    refused("link-pack-ref", GitError::ExternalGitDir, &|git, theirs| {
        relink(&theirs.join("objects/pack"), &git.join("objects/pack"));
        relink(
            &theirs.join("refs/heads/main"),
            &git.join("refs/heads/main"),
        );
    });
    // Each half alone is refused too.
    refused(
        "link-pack",
        GitError::ExternalObjectStore,
        &|git, theirs| {
            relink(&theirs.join("objects/pack"), &git.join("objects/pack"));
        },
    );
    refused("link-ref", GitError::ExternalGitDir, &|git, theirs| {
        relink(
            &theirs.join("refs/heads/main"),
            &git.join("refs/heads/main"),
        );
    });
}

#[test]
fn symlinks_anywhere_below_objects_are_refused() {
    let foreign = GitError::ExternalObjectStore;
    refused("link-fanout", foreign.clone(), &|git, theirs| {
        fs::create_dir_all(theirs.join("objects/ab")).unwrap();
        relink(&theirs.join("objects/ab"), &git.join("objects/ab"));
    });
    refused("link-pack-file", foreign.clone(), &|git, theirs| {
        for entry in fs::read_dir(theirs.join("objects/pack")).unwrap() {
            let entry = entry.unwrap();
            relink(
                &entry.path(),
                &git.join("objects/pack").join(entry.file_name()),
            );
        }
    });
    refused("link-loose", foreign.clone(), &|git, theirs| {
        fs::create_dir_all(git.join("objects/cd")).unwrap();
        relink(
            &theirs.join("HEAD"),
            &git.join("objects/cd").join("e".repeat(38)),
        );
    });
    refused("link-info", foreign.clone(), &|git, theirs| {
        relink(&theirs.join("objects/info"), &git.join("objects/info"));
    });
    refused("link-relative", foreign.clone(), &|git, _| {
        relink(
            Path::new("../../../other/.git/objects/pack"),
            &git.join("objects/pack"),
        );
    });
    refused("link-inward", foreign, &|git, _| {
        // Even a link that stays inside the repository: nothing here is a link.
        fs::create_dir_all(git.join("objects/elsewhere")).unwrap();
        relink(Path::new("elsewhere"), &git.join("objects/pack"));
    });
}

#[test]
fn symlinked_refs_head_and_configuration_are_refused() {
    let external = GitError::ExternalGitDir;
    refused("link-refs", external.clone(), &|git, theirs| {
        relink(&theirs.join("refs"), &git.join("refs"));
    });
    refused("link-heads", external.clone(), &|git, theirs| {
        relink(&theirs.join("refs/heads"), &git.join("refs/heads"));
    });
    refused("link-heads-relative", external.clone(), &|git, _| {
        relink(
            Path::new("../../../other/.git/refs/heads"),
            &git.join("refs/heads"),
        );
    });
    refused("link-packed-refs", external.clone(), &|git, theirs| {
        fs::write(theirs.join("packed-refs"), "").unwrap();
        relink(&theirs.join("packed-refs"), &git.join("packed-refs"));
    });
    refused("link-head", external.clone(), &|git, theirs| {
        relink(&theirs.join("HEAD"), &git.join("HEAD"));
    });
    refused("link-config", external.clone(), &|git, theirs| {
        relink(&theirs.join("config"), &git.join("config"));
    });
    refused("link-config-worktree", external, &|git, theirs| {
        relink(&theirs.join("config"), &git.join("config.worktree"));
    });
}

/// The one symlink that is accepted: `HEAD` as old repositories wrote a symbolic ref,
/// a link whose text is the ref name.
#[test]
fn a_legacy_symbolic_ref_head_is_accepted() {
    let sandbox = Sandbox::new("legacy-head");
    let root = repository(&sandbox);
    let clean = capture(&root).unwrap();
    relink(Path::new("refs/heads/main"), &root.join(".git/HEAD"));
    assert_eq!(capture(&root).unwrap(), clean);
}

/// The back-pointer of a linked worktree must name exactly `<root>/.git`, in a small
/// regular file.
#[test]
fn a_back_pointer_that_names_something_else_is_refused() {
    let sandbox = Sandbox::new("back-pointer");
    let root = repository(&sandbox);
    let linked = linked(&sandbox, &root);
    let pointer = root.join(".git/worktrees/linked/gitdir");
    let genuine = fs::read_to_string(&pointer).unwrap();
    assert!(capture(&linked).is_ok());

    let variants = [
        format!("{}\n", linked.join("other").display()),
        format!("{}\n", linked.display()),
        format!("{}\n", root.join(".git").display()),
        format!("{}/.git\n{}", linked.display(), "x".repeat(8192)),
        format!("{}{}/.git\n", "/".repeat(8192), linked.display()),
        String::new(),
    ];
    for text in variants {
        fs::write(&pointer, &text).unwrap();
        let (result, ran) = counted(&linked);
        assert_eq!(
            result.unwrap_err(),
            GitError::ExternalGitDir,
            "{:.60?}",
            text
        );
        assert_eq!(ran, 0);
    }
    fs::write(&pointer, genuine).unwrap();
    assert!(capture(&linked).is_ok());
}

const RELATIVE_ROOT: &str = "VERYN_GIT_TEST_RELATIVE_ROOT";

/// The second half of the test below, run in a process started in another working
/// directory. Run on its own it has nothing to check.
#[test]
fn relative_worktree_child() {
    let Some(root) = std::env::var_os(RELATIVE_ROOT) else {
        return;
    };
    let captured = capture(Path::new(&root)).unwrap();
    assert!(captured.overlay().is_empty());
    assert!(captured.base().entries().contains_key(&key("src/app.ts")));
}

/// A linked worktree made with `worktree.useRelativePaths` has relative pointers in
/// both directions. They are relative to the files holding them, so the worktree is
/// accepted whatever the working directory of the capturing process. The working
/// directory of a test process is shared state, so the capture is repeated in child
/// processes started elsewhere.
#[test]
fn a_linked_worktree_with_relative_pointers_is_accepted_from_any_directory() {
    let sandbox = Sandbox::new("relative-worktree");
    let version = sandbox.git(&sandbox.path(""), &["version"]);
    let mut numbers = version
        .trim_start_matches("git version ")
        .split(|c: char| !c.is_ascii_digit())
        .map(|number| number.parse::<u32>().unwrap_or(0));
    let version = (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0));
    if version < (2, 48) {
        eprintln!(
            "SKIPPED a_linked_worktree_with_relative_pointers_is_accepted_from_any_directory: \
             git {version:?} cannot create relative worktree pointers (needs 2.48)"
        );
        return;
    }
    let root = repository(&sandbox);
    let linked = sandbox.path("linked");
    sandbox.git(
        &root,
        &[
            "-c",
            "worktree.useRelativePaths=true",
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            linked.to_str().unwrap(),
        ],
    );
    let admin = root.join(".git/worktrees/linked");
    let pointer = fs::read_to_string(admin.join("gitdir")).unwrap();
    assert!(Path::new(pointer.trim()).is_relative(), "{pointer}");
    assert!(
        fs::read_to_string(linked.join(".git"))
            .unwrap()
            .contains("gitdir: ../")
    );

    assert!(capture(&linked).unwrap().overlay().is_empty());
    for directory in [admin.as_path(), &sandbox.path(""), &root, Path::new("/")] {
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "confinement::relative_worktree_child"])
            .current_dir(directory)
            .env(RELATIVE_ROOT, &linked)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "from {}:\n{stdout}",
            directory.display()
        );
    }
}

/// The administrative directory of a linked worktree holds more than git reads for a
/// capture. With git's fsmonitor daemon running it holds the daemon's socket, which
/// must not get the worktree refused.
#[test]
fn a_socket_in_a_linked_worktree_directory_is_left_alone() {
    let sandbox = Sandbox::new("fsmonitor-socket");
    let root = repository(&sandbox);
    let linked = linked(&sandbox, &root);
    let clean = capture(&linked).unwrap();
    let admin = root.join(".git/worktrees/linked");
    let _socket = socket_at(&admin.join("fsmonitor--daemon.ipc"));
    fs::write(admin.join("index.lock"), "").unwrap();
    symlink(admin.join("HEAD"), admin.join("unrelated-link")).unwrap();
    assert_eq!(capture(&linked).unwrap(), clean);
    // The main worktree's directory may hold one too.
    let _main = socket_at(&root.join(".git/fsmonitor--daemon.ipc"));
    assert!(capture(&root).is_ok());
    assert_eq!(capture(&linked).unwrap(), clean);
}

/// What git does read from the administrative directory is checked like the common
/// directory: the worktree's own `HEAD`, configuration and refs.
#[test]
fn links_in_a_linked_worktree_directory_are_refused_where_git_reads() {
    let sandbox = Sandbox::new("admin-links");
    let other = other(&sandbox);
    let root = repository(&sandbox);
    let linked = linked(&sandbox, &root);
    let admin = root.join(".git/worktrees/linked");
    let head = fs::read(admin.join("HEAD")).unwrap();
    fs::create_dir_all(admin.join("refs/bisect")).unwrap();

    let refused = |target: &Path, link: &Path| {
        relink(target, link);
        let (result, ran) = counted(&linked);
        assert_eq!(
            result.unwrap_err(),
            GitError::ExternalGitDir,
            "{}",
            link.display()
        );
        assert_eq!(ran, 0, "{}", link.display());
        fs::remove_file(link).unwrap();
    };
    refused(&other.join(".git/HEAD"), &admin.join("HEAD"));
    fs::write(admin.join("HEAD"), head).unwrap();
    refused(&other.join(".git/config"), &admin.join("config.worktree"));
    refused(
        &other.join(".git/refs/heads/main"),
        &admin.join("refs/bisect/bad"),
    );
    fs::remove_dir_all(admin.join("refs")).unwrap();
    refused(&other.join(".git/refs"), &admin.join("refs"));
    assert!(capture(&linked).is_ok());
}

/// A linked worktree is checked by the inspection alone, before git is asked.
#[test]
fn a_wrong_linked_layout_is_refused_before_git_runs() {
    let sandbox = Sandbox::new("linked-pre-git");
    let other = other(&sandbox);
    let root = repository(&sandbox);
    let linked = linked(&sandbox, &root);
    let admin = root.join(".git/worktrees/linked");
    let pointer = fs::read_to_string(linked.join(".git")).unwrap();
    let refused = |what: &str| {
        let (result, ran) = counted(&linked);
        assert_eq!(result.unwrap_err(), GitError::ExternalGitDir, "{what}");
        assert_eq!(ran, 0, "{what}");
    };

    // The administrative directory is not below a directory named `worktrees`.
    fs::rename(root.join(".git/worktrees"), root.join(".git/elsewhere")).unwrap();
    let moved = root.join(".git/elsewhere/linked");
    write(&linked, ".git", format!("gitdir: {}\n", moved.display()));
    refused("parent is not worktrees");
    fs::rename(root.join(".git/elsewhere"), root.join(".git/worktrees")).unwrap();
    write(&linked, ".git", &pointer);
    assert!(capture(&linked).is_ok());

    // `commondir` leads to another repository, or nowhere, or is missing.
    write(
        &admin,
        "commondir",
        format!("{}\n", other.join(".git").display()),
    );
    refused("commondir names another repository");
    write(&admin, "commondir", "../../nowhere\n");
    refused("commondir names nothing");
    fs::remove_file(admin.join("commondir")).unwrap();
    refused("commondir is missing");
    write(&admin, "commondir", "../..\n");
    assert!(capture(&linked).is_ok());
}

/// The legacy `HEAD` symlink is accepted only as a plain ref name: a text that climbs
/// out of the git directory is refused before git can follow it.
#[test]
fn a_head_symlink_that_leaves_the_git_directory_is_refused() {
    let sandbox = Sandbox::new("head-traversal");
    let root = repository(&sandbox);
    write(
        &sandbox.path(""),
        "x",
        "0000000000000000000000000000000000000000\n",
    );
    for text in [
        "refs/../../../x",
        "refs/heads/../../../../x",
        "refs//heads/main",
        "refs/./heads/main",
        "refs/",
        "refs",
        "../x",
        "/etc/passwd",
        "HEAD",
    ] {
        relink(Path::new(text), &root.join(".git/HEAD"));
        let (result, ran) = counted(&root);
        assert_eq!(result.unwrap_err(), GitError::ExternalGitDir, "{text}");
        assert_eq!(ran, 0, "{text}");
    }
    relink(Path::new("refs/heads/main"), &root.join(".git/HEAD"));
    assert!(capture(&root).is_ok());
}

/// A directory git would read that cannot be listed is named in the error, not
/// reported as belonging to another repository.
#[test]
fn an_unlistable_directory_is_named() {
    use std::os::unix::fs::PermissionsExt;
    let sandbox = Sandbox::new("unlistable");
    let root = repository(&sandbox);
    for directory in ["objects/pack", "refs/heads"] {
        let path = root.join(".git").join(directory);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        let listable = fs::read_dir(&path).is_ok();
        let (result, ran) = counted(&root);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        if listable {
            // Running as a user the mode does not stop (root): nothing to observe.
            return;
        }
        assert_eq!(
            result.unwrap_err(),
            GitError::UnsupportedGitDirEntry {
                path: directory.to_owned()
            }
        );
        assert_eq!(ran, 0);
    }
    // A socket in a directory that is walked is named the same way.
    let socket = root.join(".git/refs/heads/socket");
    let _bound = socket_at(&socket);
    assert_eq!(
        capture(&root).unwrap_err(),
        GitError::UnsupportedGitDirEntry {
            path: "refs/heads/socket".to_owned()
        }
    );
}

/// A repository that stores refs in reftable files: the `reftable` directory is
/// checked like `refs`.
#[test]
fn a_symlink_inside_reftable_is_refused() {
    let sandbox = Sandbox::new("reftable");
    let other = other(&sandbox);
    let root = sandbox.path("r");
    fs::create_dir(&root).unwrap();
    let created = sandbox.git_with_input(&root, &["init", "-q", "--ref-format=reftable"], b"");
    if !created.status.success() {
        eprintln!(
            "SKIPPED a_symlink_inside_reftable_is_refused: \
             the installed git cannot create a reftable repository"
        );
        return;
    }
    write(&root, "src/app.ts", "export const app = 1;\n");
    sandbox.commit_all(&root, "tree");
    assert!(root.join(".git/reftable").is_dir());
    let clean = capture(&root).unwrap();
    assert!(clean.overlay().is_empty());

    symlink(
        other.join(".git/HEAD"),
        root.join(".git/reftable/extra.ref"),
    )
    .unwrap();
    let (result, ran) = counted(&root);
    assert_eq!(result.unwrap_err(), GitError::ExternalGitDir);
    assert_eq!(ran, 0);
    fs::remove_file(root.join(".git/reftable/extra.ref")).unwrap();

    fs::rename(root.join(".git/reftable"), sandbox.path("moved-reftable")).unwrap();
    symlink(sandbox.path("moved-reftable"), root.join(".git/reftable")).unwrap();
    let (result, ran) = counted(&root);
    assert_eq!(result.unwrap_err(), GitError::ExternalGitDir);
    assert_eq!(ran, 0);
}
