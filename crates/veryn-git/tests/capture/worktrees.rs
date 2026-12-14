//! Linked worktrees, detached `HEAD`, submodules and nested repositories.

use std::fs;
use std::path::Path;

use veryn_core::snapshot::ProjectEntry;
use veryn_git::{GitCapture, Head};

use crate::support::{Sandbox, assert_same, directory, key, options, policy, write};

fn checked(root: &Path) -> GitCapture {
    let captured = veryn_git::project(root, &policy(), &options()).unwrap();
    assert_same(captured.snapshot(), &directory(root));
    assert_same(
        &captured.overlay().apply(captured.base()).unwrap(),
        captured.snapshot(),
    );
    captured
}

fn paths<'a>(
    paths: impl IntoIterator<Item = &'a veryn_core::snapshot::CapturedPath>,
) -> Vec<&'a str> {
    paths.into_iter().map(|path| path.as_str()).collect()
}

fn text<'a>(captured: &'a GitCapture, path: &str) -> &'a str {
    captured.snapshot().entries()[&key(path)]
        .source()
        .unwrap()
        .text()
        .unwrap()
}

/// A linked worktree is captured from its own `HEAD` and its own files. Its `.git` is
/// a file, listed like any other entry and never a difference.
#[test]
fn a_linked_worktree_is_captured_from_its_own_head_and_files() {
    let sandbox = Sandbox::new("linked");
    let root = sandbox.init("r");
    write(&root, "policy.toml", "");
    write(&root, "src/app.ts", "export const where = 'main';\n");
    sandbox.commit_all(&root, "main");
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
    write(&linked, "src/app.ts", "export const where = 'side';\n");
    write(&linked, "src/side.ts", "export const side = 1;\n");
    sandbox.commit_all(&linked, "side");
    assert!(fs::symlink_metadata(linked.join(".git")).unwrap().is_file());

    let side = checked(&linked);
    assert!(side.overlay().is_empty(), "{:?}", side.overlay());
    assert_eq!(text(&side, "src/app.ts"), "export const where = 'side';\n");
    assert!(
        matches!(side.head(), Head::Commit { branch: Some(branch), .. } if branch == "refs/heads/side")
    );
    assert!(matches!(
        side.base().entries()[&key(".git")],
        ProjectEntry::NotOpened(_)
    ));
    assert!(side.snapshot().excluded_dirs().is_empty());
    assert!(side.nested_repositories().is_empty());

    // The main worktree still sees its own commit and files.
    let main = checked(&root);
    assert!(main.overlay().is_empty(), "{:?}", main.overlay());
    assert_eq!(text(&main, "src/app.ts"), "export const where = 'main';\n");
    assert!(!main.snapshot().entries().contains_key(&key("src/side.ts")));
    assert_ne!(main.head(), side.head());

    // An edit in the linked worktree is an overlay there and invisible in the main one.
    write(&linked, "src/side.ts", "export const side = 2;\n");
    fs::remove_file(linked.join("src/app.ts")).unwrap();
    let edited = checked(&linked);
    assert_eq!(
        paths(edited.overlay().replacements().keys()),
        ["src/side.ts"]
    );
    assert_eq!(paths(edited.overlay().tombstones()), ["src/app.ts"]);
    assert_eq!(checked(&root), main);
}

#[test]
fn a_detached_head_is_captured_from_its_commit() {
    let sandbox = Sandbox::new("detached-capture");
    let root = sandbox.init("r");
    write(&root, "src/app.ts", "export const v = 1;\n");
    sandbox.commit_all(&root, "one");
    write(&root, "src/app.ts", "export const v = 2;\n");
    sandbox.commit_all(&root, "two");
    sandbox.git(&root, &["checkout", "-q", "--detach", "HEAD~1"]);

    let captured = checked(&root);
    assert!(matches!(captured.head(), Head::Commit { branch: None, .. }));
    assert!(captured.overlay().is_empty(), "{:?}", captured.overlay());
    assert_eq!(text(&captured, "src/app.ts"), "export const v = 1;\n");
}

/// A submodule is a gitlink in the tree and a nested repository on disk. The base
/// lists nothing for it; the worktree lists its files as directory capture does, and
/// the capture names it in both lists so that is never silent.
#[test]
fn a_submodule_is_reported_and_its_files_are_worktree_files() {
    let sandbox = Sandbox::new("submodule");
    let library = sandbox.init("library");
    write(&library, "lib.ts", "export const lib = 1;\n");
    sandbox.commit_all(&library, "library");

    let root = sandbox.init("r");
    write(&root, "src/app.ts", "export const app = 1;\n");
    sandbox.commit_all(&root, "app");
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
    assert_eq!(sandbox.git(&root, &["status", "--porcelain"]), "");

    let captured = checked(&root);
    assert_eq!(paths(captured.gitlinks()), ["vendor/library"]);
    assert_eq!(paths(captured.nested_repositories()), ["vendor/library"]);
    assert!(
        captured
            .base()
            .entries()
            .keys()
            .all(|path| !path.as_str().starts_with("vendor/"))
    );
    assert_eq!(
        paths(captured.overlay().replacements().keys()),
        ["vendor/library/.git", "vendor/library/lib.ts"]
    );
    assert!(captured.overlay().tombstones().is_empty());
    assert_eq!(
        text(&captured, "vendor/library/lib.ts"),
        "export const lib = 1;\n"
    );

    // Not checked out (a fresh clone without `--recurse-submodules`): an empty
    // directory, nothing listed, and the gitlink still reported.
    let clone = sandbox.path("clone");
    sandbox.git(&root, &["clone", "-q", ".", clone.to_str().unwrap()]);
    let captured = checked(&clone);
    assert_eq!(paths(captured.gitlinks()), ["vendor/library"]);
    assert!(captured.nested_repositories().is_empty());
    assert!(captured.overlay().is_empty(), "{:?}", captured.overlay());
}

/// A repository inside the worktree that the outer one does not track.
#[test]
fn a_nested_repository_is_reported() {
    let sandbox = Sandbox::new("nested");
    let root = sandbox.init("r");
    write(&root, "src/app.ts", "export const app = 1;\n");
    sandbox.commit_all(&root, "app");
    let inner = sandbox.init("r/tools/inner");
    write(&inner, "tool.py", "tool = 1\n");
    sandbox.commit_all(&inner, "inner");

    let captured = checked(&root);
    assert!(captured.gitlinks().is_empty());
    assert_eq!(paths(captured.nested_repositories()), ["tools/inner"]);
    assert!(
        captured
            .snapshot()
            .excluded_dirs()
            .contains(&key("tools/inner/.git"))
    );
    assert_eq!(text(&captured, "tools/inner/tool.py"), "tool = 1\n");
    assert_eq!(
        paths(captured.overlay().replacements().keys()),
        ["tools/inner/.git", "tools/inner/tool.py"]
    );

    // Captured on its own, the inner repository is an ordinary worktree.
    let own = checked(&inner);
    assert!(own.overlay().is_empty(), "{:?}", own.overlay());
}
