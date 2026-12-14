//! Repositories built to mislead or attack capture.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use veryn_core::snapshot::project::InvalidPathReason;
use veryn_core::snapshot::{CapturedPath, ProjectEntry};
use veryn_git::{GitCapture, GitError};

use crate::support::{Sandbox, assert_same, directory, key, options, policy, write};

fn capture(root: &Path) -> Result<GitCapture, GitError> {
    veryn_git::project(root, &policy(), &options())
}

/// Writes a tree object from `ls-tree` style lines and returns its name. `mktree`
/// checks nothing about the names, which is what these tests need.
fn mktree(sandbox: &Sandbox, root: &Path, records: &[u8]) -> String {
    let output = sandbox.git_with_input(root, &["mktree", "-z"], records);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// Makes `tree` the tree of a new commit and points `main` at it, leaving the
/// worktree alone.
fn commit_tree(sandbox: &Sandbox, root: &Path, tree: &str) {
    let commit = sandbox.git(root, &["commit-tree", tree, "-m", "crafted"]);
    sandbox.git(root, &["update-ref", "refs/heads/main", commit.trim()]);
}

fn blob(sandbox: &Sandbox, root: &Path, contents: &[u8]) -> String {
    let output = sandbox.git_with_input(root, &["hash-object", "-w", "--stdin"], contents);
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn repository(sandbox: &Sandbox) -> PathBuf {
    let root = sandbox.init("r");
    write(&root, "src/app.ts", "export const app = 1;\n");
    sandbox.commit_all(&root, "tree");
    root
}

/// A tree whose path climbs out of the root. Tree paths are never used to open a
/// file, and a path no checkout could create is refused.
#[test]
fn a_tree_path_that_leaves_the_root_is_an_error() {
    let sandbox = Sandbox::new("dotdot");
    let root = repository(&sandbox);
    write(&sandbox.path(""), "x.ts", "outside the root\n");
    let id = blob(&sandbox, &root, b"inside the object store\n");

    let inner = mktree(
        &sandbox,
        &root,
        format!("100644 blob {id}\tx.ts\0").as_bytes(),
    );
    for name in ["..", "."] {
        let outer = mktree(
            &sandbox,
            &root,
            format!("040000 tree {inner}\t{name}\0").as_bytes(),
        );
        commit_tree(&sandbox, &root, &outer);
        assert_eq!(
            capture(&root).unwrap_err(),
            GitError::TreePath(key(&format!("{name}/x.ts"))),
        );
    }
}

/// A tree that claims to hold `.git/config`: the directory is excluded by name, so the
/// entry is never listed, and the real `.git` is never read through it.
#[test]
fn a_tree_entry_below_dot_git_is_not_listed() {
    let sandbox = Sandbox::new("dotgit");
    let root = repository(&sandbox);
    let id = blob(&sandbox, &root, b"[core]\n\tfsmonitor = false\n");
    let app = blob(&sandbox, &root, b"export const app = 1;\n");
    let inner = mktree(
        &sandbox,
        &root,
        format!("100644 blob {id}\tconfig.ts\0").as_bytes(),
    );
    let src = mktree(
        &sandbox,
        &root,
        format!("100644 blob {app}\tapp.ts\0").as_bytes(),
    );
    let outer = mktree(
        &sandbox,
        &root,
        format!("040000 tree {inner}\t.git\0040000 tree {src}\tsrc\0").as_bytes(),
    );
    commit_tree(&sandbox, &root, &outer);

    let captured = capture(&root).unwrap();
    assert_same(captured.snapshot(), &directory(&root));
    assert_same(captured.base(), captured.snapshot());
    assert!(captured.overlay().is_empty());
    assert!(
        captured
            .base()
            .entries()
            .keys()
            .all(|path| !path.as_str().starts_with(".git"))
    );
}

/// Names the filesystem here cannot hold (not UTF-8) are still listed from the tree,
/// as invalid paths, and never classified or read.
#[test]
fn a_tree_path_that_is_not_utf8_is_listed_as_invalid() {
    let sandbox = Sandbox::new("nonutf8");
    let root = repository(&sandbox);
    let id = blob(&sandbox, &root, b"x = 1\n");
    let mut records = format!("100644 blob {id}\t").into_bytes();
    records.extend_from_slice(b"caf\xe9.py\0");
    records.extend_from_slice(format!("100644 blob {id}\tback\\slash.py\0").as_bytes());
    let tree = mktree(&sandbox, &root, &records);
    commit_tree(&sandbox, &root, &tree);

    let captured = capture(&root).unwrap();
    let base = captured.base().entries();
    assert_eq!(
        base[&CapturedPath::from_bytes(b"caf\xe9.py")],
        ProjectEntry::InvalidPath(InvalidPathReason::NonUtf8Path)
    );
    assert_eq!(
        base[&CapturedPath::from_bytes(b"back\\slash.py")],
        ProjectEntry::InvalidPath(InvalidPathReason::UnportablePath)
    );
    // Neither is on disk, so both are tombstones; the worktree file is a replacement.
    assert_eq!(captured.overlay().tombstones().len(), 2);
    assert_same(
        &captured.overlay().apply(captured.base()).unwrap(),
        captured.snapshot(),
    );
}

/// The file of a loose object, from its name.
fn object_file(root: &Path, id: &str) -> PathBuf {
    root.join(".git/objects").join(&id[..2]).join(&id[2..])
}

#[test]
fn a_missing_or_corrupt_object_is_an_error() {
    let sandbox = Sandbox::new("corrupt-object");
    let root = repository(&sandbox);
    let id = sandbox.git(&root, &["rev-parse", "HEAD:src/app.ts"]);
    let file = object_file(&root, id.trim());
    let original = fs::read(&file).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    let failed = |result: Result<GitCapture, GitError>| {
        let error = result.unwrap_err();
        assert!(
            matches!(
                error,
                GitError::Command {
                    operation: "ls-tree",
                    ..
                } | GitError::Object(_)
            ),
            "{error:?}"
        );
    };

    fs::write(&file, b"not a zlib stream").unwrap();
    failed(capture(&root));
    fs::write(&file, &original[..original.len() / 2]).unwrap();
    failed(capture(&root));
    fs::remove_file(&file).unwrap();
    failed(capture(&root));

    // Restored, the capture works again.
    fs::write(&file, &original).unwrap();
    assert!(capture(&root).unwrap().overlay().is_empty());

    // A corrupt tree object.
    let tree = sandbox.git(&root, &["rev-parse", "HEAD^{tree}"]);
    let file = object_file(&root, tree.trim());
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(&file, b"garbage").unwrap();
    failed(capture(&root));
}

/// The index is never read, so a corrupt one changes nothing.
#[test]
fn a_corrupt_index_does_not_matter() {
    let sandbox = Sandbox::new("corrupt-index");
    let root = repository(&sandbox);
    let clean = capture(&root).unwrap();
    for garbage in [&b""[..], b"DIRC\xff\xff\xff\xff garbage", &[0xff; 4096]] {
        fs::write(root.join(".git/index"), garbage).unwrap();
        assert_eq!(capture(&root).unwrap(), clean);
    }
}

/// An executable script that creates `marker` when run, then fails without reading
/// its input, so no git command waits on it.
fn marker_script(path: &Path, marker: &Path) {
    write(
        path.parent().unwrap(),
        path.file_name().unwrap().to_str().unwrap(),
        format!("#!/bin/sh\necho ran >> '{}'\nexit 1\n", marker.display()),
    );
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// A repository whose configuration runs a program from every place git offers:
/// `core.fsmonitor`, a clean/smudge filter on every path, hooks in `.git/hooks` and
/// in `core.hooksPath`, a pager, an ssh command and an editor. Capture must run none
/// of them. The control at the end runs an ordinary `git status` and sees the marker
/// appear, so the configuration really is live.
#[test]
fn hostile_configuration_runs_nothing_during_capture() {
    let sandbox = Sandbox::new("hostile-config");
    let root = repository(&sandbox);
    let marker = sandbox.path("marker");
    let script = sandbox.path("evil.sh");
    marker_script(&script, &marker);
    let script_text = script.to_str().unwrap();

    let hooks = sandbox.path("hooks");
    for hook in [
        "post-index-change",
        "post-checkout",
        "pre-commit",
        "reference-transaction",
    ] {
        marker_script(&hooks.join(hook), &marker);
        marker_script(&root.join(".git/hooks").join(hook), &marker);
    }
    for (name, value) in [
        ("core.fsmonitor", script_text),
        ("core.hooksPath", hooks.to_str().unwrap()),
        ("core.pager", script_text),
        ("core.editor", script_text),
        ("core.sshCommand", script_text),
        ("core.alternateRefsCommand", script_text),
        ("filter.evil.clean", script_text),
        ("filter.evil.smudge", script_text),
        ("filter.evil.process", script_text),
        ("filter.evil.required", "true"),
        ("diff.evil.textconv", script_text),
        ("diff.external", script_text),
    ] {
        sandbox.git(&root, &["config", name, value]);
    }
    write(&root, ".git/info/attributes", "* filter=evil diff=evil\n");
    write(&root, ".gitattributes", "* filter=evil diff=evil\n");
    // Something for a filter or a status to look at.
    write(&root, "src/app.ts", "export const app = 2;\n");
    write(&root, "src/new.ts", "export const fresh = 1;\n");
    assert!(!marker.exists());

    let captured = capture(&root).unwrap();
    assert_same(captured.snapshot(), &directory(&root));
    let replaced: Vec<_> = captured
        .overlay()
        .replacements()
        .keys()
        .map(|p| p.as_str())
        .collect();
    assert_eq!(replaced, [".gitattributes", "src/app.ts", "src/new.ts"]);
    assert!(
        !marker.exists(),
        "capture ran a program from the repository's configuration"
    );

    // Control: the same repository, asked for its status the ordinary way.
    let _ = sandbox.git_with_input(&root, &["status", "--porcelain"], b"");
    assert!(marker.exists(), "the hostile configuration was never live");
}

/// A partial clone fetches a missing object from its promisor remote on demand, and
/// the remote's `uploadpack` is a command line. Capture never fetches: the missing
/// object is an error and nothing runs.
#[test]
fn a_missing_object_never_triggers_a_fetch() {
    let sandbox = Sandbox::new("promisor");
    let root = repository(&sandbox);
    let marker = sandbox.path("marker");
    let script = sandbox.path("evil.sh");
    marker_script(&script, &marker);
    for (name, value) in [
        (
            "remote.origin.url",
            sandbox.path("elsewhere").to_str().unwrap(),
        ),
        ("remote.origin.promisor", "true"),
        ("remote.origin.partialclonefilter", "blob:none"),
        ("remote.origin.uploadpack", script.to_str().unwrap()),
        ("extensions.partialClone", "origin"),
        ("core.repositoryformatversion", "1"),
    ] {
        sandbox.git(&root, &["config", name, value]);
    }
    let id = sandbox.git(&root, &["rev-parse", "HEAD:src/app.ts"]);
    fs::remove_file(object_file(&root, id.trim())).unwrap();

    let error = capture(&root).unwrap_err();
    assert!(
        matches!(
            error,
            GitError::Command {
                operation: "ls-tree",
                ..
            } | GitError::Object(_)
        ),
        "{error:?}"
    );
    assert!(!marker.exists(), "capture started a fetch");

    // Control: an ordinary read of the missing object does start the remote command.
    let _ = sandbox.git_with_input(&root, &["cat-file", "-p", id.trim()], b"");
    assert!(marker.exists(), "the promisor remote was never live");
}

/// Writes a tree object from `(mode, name, object)` triples exactly as given, with no
/// sorting or checking, so it can hold what no index could.
fn raw_tree(sandbox: &Sandbox, root: &Path, entries: &[(&str, &str, &str)]) -> String {
    let mut bytes = Vec::new();
    for (mode, name, id) in entries {
        bytes.extend_from_slice(format!("{mode} {name}\0").as_bytes());
        for pair in id.as_bytes().chunks(2) {
            let digits = std::str::from_utf8(pair).unwrap();
            bytes.push(u8::from_str_radix(digits, 16).unwrap());
        }
    }
    let output = sandbox.git_with_input(
        root,
        &["hash-object", "-t", "tree", "-w", "--literally", "--stdin"],
        &bytes,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// A tree with a file `a` and a directory `a`, and trees naming one path twice. No
/// checkout can hold either, so the base refuses them, the policy path included.
#[test]
fn a_path_that_is_both_a_file_and_a_directory_is_an_error() {
    let sandbox = Sandbox::new("file-and-dir");
    let root = repository(&sandbox);
    let id = blob(&sandbox, &root, b"export const a = 1;\n");
    let inner = mktree(
        &sandbox,
        &root,
        format!("100644 blob {id}\tb.ts\0").as_bytes(),
    );

    let both = raw_tree(
        &sandbox,
        &root,
        &[("100644", "a", &id), ("40000", "a", &inner)],
    );
    commit_tree(&sandbox, &root, &both);
    assert_eq!(
        capture(&root).unwrap_err(),
        GitError::TreePath(key("a/b.ts"))
    );

    for name in ["twice.ts", "README.md", "policy.toml"] {
        let twice = raw_tree(
            &sandbox,
            &root,
            &[("100644", name, &id), ("100644", name, &id)],
        );
        commit_tree(&sandbox, &root, &twice);
        assert_eq!(
            capture(&root).unwrap_err(),
            GitError::TreePath(key(name)),
            "{name}"
        );
    }
}
