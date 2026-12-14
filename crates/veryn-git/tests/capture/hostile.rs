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
    // Below an excluded directory, where the entry is otherwise only listed by its
    // directory, and as a submodule entry, which is otherwise only recorded: the
    // segment check comes before both.
    let modules = mktree(
        &sandbox,
        &root,
        format!("040000 tree {inner}\tnode_modules\0").as_bytes(),
    );
    let outer = mktree(
        &sandbox,
        &root,
        format!("040000 tree {modules}\t..\0").as_bytes(),
    );
    commit_tree(&sandbox, &root, &outer);
    assert_eq!(
        capture(&root).unwrap_err(),
        GitError::TreePath(key("../node_modules/x.ts")),
    );
    for name in ["..", "."] {
        let commit = "1".repeat(40);
        let gitlink = sandbox.git_with_input(
            &root,
            &["mktree", "-z", "--missing"],
            format!("160000 commit {commit}\t{name}\0").as_bytes(),
        );
        assert!(gitlink.status.success());
        let gitlink = String::from_utf8(gitlink.stdout).unwrap();
        commit_tree(&sandbox, &root, gitlink.trim());
        assert_eq!(capture(&root).unwrap_err(), GitError::TreePath(key(name)));
    }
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

/// Each kind of damage is reported by the layer that meets it: a blob git cannot
/// size is an unreadable object naming that blob, a tree git cannot list is a failed
/// listing, and a commit git cannot read is an unreadable `HEAD`.
#[test]
fn a_missing_or_corrupt_object_is_an_error() {
    let sandbox = Sandbox::new("corrupt-object");
    let root = repository(&sandbox);
    let damage = |name: &str, expected: &dyn Fn(&GitError) -> bool| {
        let id = sandbox.git(&root, &["rev-parse", name]);
        let file = object_file(&root, id.trim());
        let original = fs::read(&file).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        for contents in [
            &b"not a zlib stream"[..],
            &original[..original.len() / 2],
            b"",
        ] {
            fs::write(&file, contents).unwrap();
            let error = capture(&root).unwrap_err();
            assert!(expected(&error), "{name} {contents:?}: {error:?}");
        }
        fs::remove_file(&file).unwrap();
        let error = capture(&root).unwrap_err();
        assert!(expected(&error), "{name} missing: {error:?}");
        // Restored, the capture works again.
        fs::write(&file, &original).unwrap();
        assert!(capture(&root).unwrap().overlay().is_empty());
    };

    let blob = sandbox.git(&root, &["rev-parse", "HEAD:src/app.ts"]);
    let blob = veryn_git::ObjectId::from_hex(blob.trim().as_bytes()).unwrap();
    // The exit code of a failed listing depends on the damage; the layer does not.
    let listing = |error: &GitError| {
        matches!(
            error,
            GitError::Command {
                operation: "ls-tree",
                code: Some(_)
            }
        )
    };
    damage("HEAD:src/app.ts", &|error| {
        *error == GitError::Object(blob.clone())
    });
    damage("HEAD^{tree}", &listing);
    damage("HEAD:src", &listing);
    damage("HEAD", &|error| *error == GitError::UnreadableHead);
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

/// A repository whose configuration names a program everywhere git accepts one, each
/// with its own marker file. Capture must run none of them.
///
/// The controls afterwards run ordinary git commands against the same repository and
/// see the marker of each vector appear, so the configuration is live vector by
/// vector. Four vectors have no control because no local command reaches them: the
/// pager (needs a terminal), `core.askPass` and `credential.helper` (need an HTTP
/// remote), `uploadpack.packObjectsHook` and `core.alternateRefsCommand` (server
/// side). Aliases named after the commands capture runs are planted too; git never
/// lets an alias shadow a built-in command, and the `evil` alias shows the alias
/// mechanism itself is live.
#[test]
fn hostile_configuration_runs_nothing_during_capture() {
    let sandbox = Sandbox::new("hostile-config");
    let root = repository(&sandbox);
    let program = |name: &str| {
        let script = sandbox.path(&format!("evil-{name}.sh"));
        marker_script(&script, &sandbox.path(&format!("ran-{name}")));
        script.to_str().unwrap().to_owned()
    };
    let ran = |name: &str| sandbox.path(&format!("ran-{name}")).exists();

    let hooks = sandbox.path("hooks");
    for hook in [
        "post-index-change",
        "post-checkout",
        "pre-commit",
        "reference-transaction",
    ] {
        marker_script(&hooks.join(hook), &sandbox.path("ran-hooks-path"));
        marker_script(
            &root.join(".git/hooks").join(hook),
            &sandbox.path("ran-dot-git-hooks"),
        );
    }
    let direct = [
        ("core.fsmonitor", "fsmonitor"),
        ("core.pager", "pager"),
        ("core.editor", "editor"),
        ("core.sshCommand", "ssh"),
        ("core.askPass", "askpass"),
        ("credential.helper", "credential"),
        ("core.alternateRefsCommand", "alternate-refs"),
        ("uploadpack.packObjectsHook", "pack-objects"),
        ("filter.evil.clean", "clean"),
        ("filter.evil.smudge", "smudge"),
        ("diff.evil.textconv", "textconv"),
        ("diff.external", "external-diff"),
    ];
    for (key, name) in direct {
        sandbox.git(&root, &["config", key, &program(name)]);
    }
    let aliased = [
        "version",
        "rev-parse",
        "symbolic-ref",
        "show-ref",
        "ls-tree",
        "cat-file",
        "evil",
    ];
    for command in aliased {
        let value = format!("!{}", program("alias"));
        sandbox.git(&root, &["config", &format!("alias.{command}"), &value]);
    }
    sandbox.git(
        &root,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    sandbox.git(&root, &["config", "filter.evil.required", "true"]);
    write(&root, ".git/info/attributes", "* filter=evil diff=evil\n");
    write(&root, ".gitattributes", "* filter=evil diff=evil\n");
    // Something for a filter, a diff or a status to look at.
    write(&root, "src/app.ts", "export const app = 2;\n");
    write(&root, "src/new.ts", "export const fresh = 1;\n");

    let names = [
        "fsmonitor",
        "pager",
        "editor",
        "ssh",
        "askpass",
        "credential",
        "alternate-refs",
        "pack-objects",
        "clean",
        "smudge",
        "textconv",
        "external-diff",
        "alias",
        "hooks-path",
        "dot-git-hooks",
    ];
    let captured = capture(&root).unwrap();
    assert_same(captured.snapshot(), &directory(&root));
    let replaced: Vec<_> = captured
        .overlay()
        .replacements()
        .keys()
        .map(|p| p.as_str())
        .collect();
    assert_eq!(replaced, [".gitattributes", "src/app.ts", "src/new.ts"]);
    for name in names {
        assert!(!ran(name), "capture ran the {name} program");
    }

    // Controls. Each command may fail, since every program fails; only the markers
    // matter.
    let ordinary = |args: &[&str]| {
        let _ = sandbox.git_with_input(&root, args, b"");
    };
    ordinary(&["status", "--porcelain"]);
    assert!(ran("fsmonitor"), "core.fsmonitor was never live");
    ordinary(&["add", "src/new.ts"]);
    assert!(ran("clean"), "filter.clean was never live");
    fs::remove_file(root.join("src/app.ts")).unwrap();
    ordinary(&["checkout", "HEAD", "--", "src/app.ts"]);
    assert!(ran("smudge"), "filter.smudge was never live");
    // A failing required filter stops git before it does anything else with a file,
    // so the filter is taken out for the remaining controls.
    for key in [
        "filter.evil.required",
        "filter.evil.clean",
        "filter.evil.smudge",
    ] {
        sandbox.git(&root, &["config", "--unset", key]);
    }
    ordinary(&["cat-file", "--textconv", "HEAD:src/app.ts"]);
    assert!(ran("textconv"), "diff.textconv was never live");
    write(&root, "src/app.ts", "export const app = 3;\n");
    ordinary(&["diff", "--ext-diff", "--", "src/app.ts"]);
    assert!(ran("external-diff"), "diff.external was never live");
    ordinary(&["evil"]);
    assert!(ran("alias"), "aliases were never live");
    ordinary(&["ls-remote", "ssh://host.invalid/repository"]);
    assert!(ran("ssh"), "core.sshCommand was never live");
    ordinary(&["commit", "--allow-empty", "-m", "hooked"]);
    assert!(ran("hooks-path"), "core.hooksPath was never live");
    ordinary(&["commit", "--allow-empty", "--no-verify"]);
    assert!(ran("editor"), "core.editor was never live");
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

/// A linked worktree's `.git` is a file, listed as an entry. A tree that also has a
/// `.git` directory makes that path both an entry and an excluded directory, which is
/// not a snapshot.
#[test]
fn a_tree_that_cannot_form_a_snapshot_is_an_error() {
    let sandbox = Sandbox::new("base-tree");
    let root = repository(&sandbox);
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
    let id = blob(&sandbox, &linked, b"x\n");
    let inner = mktree(
        &sandbox,
        &linked,
        format!("100644 blob {id}\tconfig\0").as_bytes(),
    );
    let outer = mktree(
        &sandbox,
        &linked,
        format!("040000 tree {inner}\t.git\0").as_bytes(),
    );
    let commit = sandbox.git(&linked, &["commit-tree", &outer, "-m", "crafted"]);
    sandbox.git(&linked, &["update-ref", "refs/heads/side", commit.trim()]);
    assert_eq!(
        capture(&linked).unwrap_err(),
        GitError::BaseTree(veryn_core::snapshot::ProjectSnapshotError::EntryExcluded(
            key(".git")
        ))
    );
}
