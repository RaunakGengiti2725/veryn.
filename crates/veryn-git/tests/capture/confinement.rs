//! The base is filled only from the repository that owns the worktree.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

use veryn_git::{GitCapture, GitError};

use crate::support::{Sandbox, key, options, policy, write};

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
    assert_eq!(capture(&root).unwrap_err(), GitError::ExternalGitDir);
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
    assert_eq!(capture(&root).unwrap_err(), GitError::ExternalObjectStore);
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
