//! Discovery and `HEAD` resolution.

use std::fs;
use std::io;

use veryn_git::{GitError, Head, Repository};
use veryn_store::capture::CaptureError;

use crate::support::{Sandbox, write};

fn branch(name: &str) -> Option<String> {
    Some(format!("refs/heads/{name}"))
}

#[test]
fn a_fresh_repository_has_an_unborn_head() {
    let sandbox = Sandbox::new("unborn");
    let root = sandbox.init("r");
    let repository = Repository::open(&root).unwrap();
    assert_eq!(
        repository.head(),
        &Head::Unborn {
            branch: "refs/heads/main".to_owned()
        }
    );
    assert_eq!(repository.head().commit(), None);
    assert_eq!(repository.root(), root);
}

#[test]
fn head_on_a_branch_names_the_commit_and_the_branch() {
    let sandbox = Sandbox::new("branch");
    let root = sandbox.init("r");
    write(&root, "a.ts", "a");
    sandbox.commit_all(&root, "one");
    let commit = sandbox.git(&root, &["rev-parse", "HEAD"]);
    let repository = Repository::open(&root).unwrap();
    let Head::Commit { id, branch: on } = repository.head() else {
        panic!("{:?}", repository.head());
    };
    assert_eq!(id.as_str(), commit.trim());
    assert_eq!(on, &branch("main"));
}

#[test]
fn a_detached_head_has_no_branch() {
    let sandbox = Sandbox::new("detached");
    let root = sandbox.init("r");
    write(&root, "a.ts", "a");
    sandbox.commit_all(&root, "one");
    sandbox.git(&root, &["checkout", "-q", "--detach"]);
    let commit = sandbox.git(&root, &["rev-parse", "HEAD"]);
    let repository = Repository::open(&root).unwrap();
    let Head::Commit { id, branch } = repository.head() else {
        panic!("{:?}", repository.head());
    };
    assert_eq!(id.as_str(), commit.trim());
    assert_eq!(branch, &None);
}

#[test]
fn a_linked_worktree_has_its_own_head() {
    let sandbox = Sandbox::new("linked-head");
    let root = sandbox.init("r");
    write(&root, "a.ts", "a");
    sandbox.commit_all(&root, "one");
    let linked = sandbox.path("linked");
    sandbox.git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            linked.to_str().unwrap(),
        ],
    );
    write(&linked, "b.ts", "b");
    sandbox.commit_all(&linked, "two");
    assert!(fs::symlink_metadata(linked.join(".git")).unwrap().is_file());

    let main = Repository::open(&root).unwrap();
    let side = Repository::open(&linked).unwrap();
    let (
        Head::Commit {
            id: main_id,
            branch: main_branch,
        },
        Head::Commit {
            id: side_id,
            branch: side_branch,
        },
    ) = (main.head(), side.head())
    else {
        panic!("{:?} {:?}", main.head(), side.head());
    };
    assert_eq!(main_branch, &branch("main"));
    assert_eq!(side_branch, &branch("side"));
    assert_ne!(main_id, side_id);
    assert_eq!(
        side_id.as_str(),
        sandbox.git(&linked, &["rev-parse", "HEAD"]).trim()
    );
}

#[test]
fn a_plain_directory_is_not_a_repository() {
    let sandbox = Sandbox::new("plain");
    let root = sandbox.path("plain");
    fs::create_dir(&root).unwrap();
    assert_eq!(
        Repository::open(&root).unwrap_err(),
        GitError::NotARepository
    );
}

#[test]
fn a_bare_repository_is_refused() {
    let sandbox = Sandbox::new("bare");
    let root = sandbox.path("bare.git");
    fs::create_dir(&root).unwrap();
    sandbox.git(&root, &["init", "-q", "--bare"]);
    assert_eq!(
        Repository::open(&root).unwrap_err(),
        GitError::BareRepository
    );
}

#[test]
fn only_the_top_of_a_worktree_is_accepted() {
    let sandbox = Sandbox::new("top");
    let root = sandbox.init("r");
    write(&root, "src/a.ts", "a");
    sandbox.commit_all(&root, "one");
    for inside in ["src", ".git", ".git/objects"] {
        assert_eq!(
            Repository::open(&root.join(inside)).unwrap_err(),
            GitError::NotWorktreeRoot,
            "{inside}"
        );
    }
}

#[test]
fn a_root_that_is_missing_or_a_file_is_a_capture_error() {
    let sandbox = Sandbox::new("root");
    let root = sandbox.init("r");
    write(&root, "a.ts", "a");
    assert_eq!(
        Repository::open(&root.join("missing")).unwrap_err(),
        GitError::Capture(CaptureError::Root(io::ErrorKind::NotFound))
    );
    assert_eq!(
        Repository::open(&root.join("a.ts")).unwrap_err(),
        GitError::Capture(CaptureError::RootNotDirectory)
    );
}

/// A branch ref that exists but cannot be read is never mistaken for an unborn branch,
/// which would silently give an empty base.
#[test]
fn a_broken_head_is_an_error_not_an_unborn_branch() {
    let sandbox = Sandbox::new("broken-head");
    let root = sandbox.init("r");
    write(&root, "a.ts", "a");
    sandbox.commit_all(&root, "one");
    let reference = root.join(".git/refs/heads/main");

    fs::write(&reference, "garbage\n").unwrap();
    assert_eq!(
        Repository::open(&root).unwrap_err(),
        GitError::UnreadableHead
    );

    // A well-formed name of an object that does not exist.
    fs::write(&reference, format!("{}\n", "0".repeat(39) + "1")).unwrap();
    assert_eq!(
        Repository::open(&root).unwrap_err(),
        GitError::UnreadableHead
    );

    // A corrupt `HEAD` file makes git refuse the repository altogether.
    fs::write(root.join(".git/HEAD"), "nonsense\n").unwrap();
    assert_eq!(
        Repository::open(&root).unwrap_err(),
        GitError::NotARepository
    );
}

/// A branch name that looks like an option is passed to git as a name.
#[test]
fn a_branch_named_like_an_option_is_a_branch() {
    let sandbox = Sandbox::new("option-branch");
    let root = sandbox.init("r");
    sandbox.git(&root, &["symbolic-ref", "HEAD", "refs/heads/--help"]);
    assert_eq!(
        Repository::open(&root).unwrap().head(),
        &Head::Unborn {
            branch: "refs/heads/--help".to_owned()
        }
    );
    write(&root, "a.ts", "a");
    sandbox.commit_all(&root, "one");
    let repository = Repository::open(&root).unwrap();
    assert!(
        matches!(repository.head(), Head::Commit { branch: Some(branch), .. } if branch == "refs/heads/--help")
    );
}
