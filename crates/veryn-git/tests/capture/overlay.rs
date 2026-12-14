//! The overlay between `HEAD` and the worktree.

use std::fs::{self, File};
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::Path;

use veryn_core::snapshot::{ProjectEntry, Route};
use veryn_git::{GitCapture, Replacement};

use crate::support::{Sandbox, assert_same, directory, grammar, key, options, policy, write};

/// Captures `root` and checks what must hold for every capture: the snapshot is
/// directory capture of the worktree, and the overlay applied to the base gives it
/// back.
fn checked(root: &Path) -> GitCapture {
    let captured = veryn_git::project(root, &policy(), &options()).unwrap();
    assert_same(captured.snapshot(), &directory(root));
    assert_same(
        &captured.overlay().apply(captured.base()).unwrap(),
        captured.snapshot(),
    );
    captured
}

fn replaced(captured: &GitCapture) -> Vec<&str> {
    let paths = captured.overlay().replacements().keys();
    paths.map(|path| path.as_str()).collect()
}

fn tombstones(captured: &GitCapture) -> Vec<&str> {
    let paths = captured.overlay().tombstones().iter();
    paths.map(|path| path.as_str()).collect()
}

fn text<'a>(captured: &'a GitCapture, path: &str) -> &'a str {
    captured.snapshot().entries()[&key(path)]
        .source()
        .unwrap()
        .text()
        .unwrap()
}

fn replacement_text<'a>(captured: &'a GitCapture, path: &str) -> &'a str {
    let Replacement::Entry { entry, link: None } = &captured.overlay().replacements()[&key(path)]
    else {
        panic!("{path} is not a file replacement");
    };
    entry.source().unwrap().text().unwrap()
}

/// A committed repository with a few sources, a policy and a symlink.
fn repository(sandbox: &Sandbox) -> std::path::PathBuf {
    let root = sandbox.init("r");
    write(&root, "policy.toml", "version = 1\n");
    write(&root, "src/app.ts", "export const app = 1;\n");
    write(&root, "src/lib.ts", "export const lib = 1;\n");
    write(&root, "README.md", "# readme\n");
    symlink("app.ts", root.join("src/alias.ts")).unwrap();
    sandbox.commit_all(&root, "tree");
    root
}

#[test]
fn a_clean_checkout_has_an_empty_overlay() {
    let sandbox = Sandbox::new("clean");
    let root = repository(&sandbox);
    let captured = checked(&root);
    assert!(captured.overlay().is_empty(), "{:?}", captured.overlay());
    assert_same(captured.base(), captured.snapshot());
    assert_eq!(
        captured.link_targets()[&key("src/alias.ts")].bytes(),
        b"app.ts"
    );
}

#[test]
fn a_modified_tracked_file_is_a_replacement() {
    let sandbox = Sandbox::new("modified");
    let root = repository(&sandbox);
    write(&root, "src/app.ts", "export const app = 2;\n");
    let captured = checked(&root);
    assert_eq!(replaced(&captured), ["src/app.ts"]);
    assert_eq!(tombstones(&captured), [""; 0]);
    assert_eq!(
        replacement_text(&captured, "src/app.ts"),
        "export const app = 2;\n"
    );
    assert_eq!(text(&captured, "src/app.ts"), "export const app = 2;\n");
    let base = captured.base().entries()[&key("src/app.ts")]
        .source()
        .unwrap();
    assert_eq!(base.text(), Some("export const app = 1;\n"));
}

/// The racy-git case: the content changes while size and modification time stay the
/// same, so a stat comparison sees nothing. Capture compares content.
#[test]
fn a_change_with_identical_stat_data_is_captured() {
    let sandbox = Sandbox::new("racy");
    let root = repository(&sandbox);
    let path = root.join("src/app.ts");
    // Make git record the file's stat data in its index as clean.
    assert_eq!(sandbox.git(&root, &["status", "--porcelain"]), "");
    let before = fs::metadata(&path).unwrap();
    let clean = checked(&root);

    fs::write(&path, "export const app = 7;\n").unwrap();
    let file = File::options().write(true).open(&path).unwrap();
    file.set_modified(before.modified().unwrap()).unwrap();
    drop(file);
    let after = fs::metadata(&path).unwrap();
    assert_eq!(after.len(), before.len());
    assert_eq!(after.modified().unwrap(), before.modified().unwrap());
    assert_eq!(after.ino(), before.ino());
    assert_eq!(after.dev(), before.dev());

    let captured = checked(&root);
    assert_eq!(text(&captured, "src/app.ts"), "export const app = 7;\n");
    assert_ne!(captured.snapshot().digest(), clean.snapshot().digest());
    assert_eq!(replaced(&captured), ["src/app.ts"]);
    assert_eq!(
        replacement_text(&captured, "src/app.ts"),
        "export const app = 7;\n"
    );
    assert_same(captured.base(), clean.base());
}

#[test]
fn a_deleted_tracked_file_is_a_tombstone() {
    let sandbox = Sandbox::new("deleted");
    let root = repository(&sandbox);
    fs::remove_file(root.join("src/lib.ts")).unwrap();
    fs::remove_file(root.join("src/alias.ts")).unwrap();
    let captured = checked(&root);
    assert_eq!(tombstones(&captured), ["src/alias.ts", "src/lib.ts"]);
    assert_eq!(replaced(&captured), [""; 0]);
    assert!(
        !captured
            .snapshot()
            .entries()
            .contains_key(&key("src/lib.ts"))
    );
    assert!(captured.base().entries().contains_key(&key("src/lib.ts")));
}

#[test]
fn an_untracked_file_is_included_as_a_replacement() {
    let sandbox = Sandbox::new("untracked");
    let root = repository(&sandbox);
    write(&root, "src/new/feature.ts", "export const feature = 1;\n");
    write(&root, "notes.txt", "untracked, not source\n");
    write(&root, "node_modules/dep/index.js", "1;\n");
    let captured = checked(&root);
    assert_eq!(
        replaced(&captured),
        ["node_modules", "notes.txt", "src/new/feature.ts"]
    );
    assert_eq!(tombstones(&captured), [""; 0]);
    assert_eq!(
        text(&captured, "src/new/feature.ts"),
        "export const feature = 1;\n"
    );
    assert_eq!(
        captured.overlay().replacements()[&key("node_modules")],
        Replacement::ExcludedDir
    );
}

/// Renaming `lib.ts` to `LIB.ts` changes nothing but case. On a case-insensitive
/// filesystem both names open the same file and git's index still says `lib.ts`;
/// capture lists the name the directory holds, so the answer is the same on every
/// filesystem. Only a case-insensitive filesystem makes this hard: on a
/// case-sensitive one it is an ordinary rename.
#[test]
fn a_case_only_rename_is_a_tombstone_and_a_replacement() {
    let sandbox = Sandbox::new("case");
    let root = repository(&sandbox);
    // Through a third name, so the rename is real on a case-insensitive filesystem.
    fs::rename(root.join("src/lib.ts"), root.join("src/renaming")).unwrap();
    fs::rename(root.join("src/renaming"), root.join("src/LIB.ts")).unwrap();

    let captured = checked(&root);
    assert_eq!(tombstones(&captured), ["src/lib.ts"]);
    assert_eq!(replaced(&captured), ["src/LIB.ts"]);
    assert_eq!(text(&captured, "src/LIB.ts"), "export const lib = 1;\n");
    assert!(
        !captured
            .snapshot()
            .entries()
            .contains_key(&key("src/lib.ts"))
    );

    // Committed, the new spelling is the base and the overlay is empty again.
    sandbox.git(&root, &["rm", "-q", "--cached", "src/lib.ts"]);
    sandbox.git(&root, &["add", "src/LIB.ts"]);
    sandbox.git(&root, &["commit", "-q", "-m", "rename"]);
    let tree = sandbox.git(&root, &["ls-tree", "-r", "--name-only", "HEAD"]);
    assert!(
        tree.contains("src/LIB.ts") && !tree.contains("src/lib.ts"),
        "{tree}"
    );
    let captured = checked(&root);
    assert!(captured.overlay().is_empty(), "{:?}", captured.overlay());
    assert!(captured.base().entries().contains_key(&key("src/LIB.ts")));
}

/// The overlay is relative to `HEAD`, and the index is never consulted: only what is
/// on disk counts, staged or not.
#[test]
fn staging_does_not_change_what_is_captured() {
    let sandbox = Sandbox::new("staged");
    let root = repository(&sandbox);

    // Staged edit and staged new file: on disk, so captured.
    write(&root, "src/app.ts", "export const app = 2;\n");
    write(&root, "src/added.ts", "export const added = 1;\n");
    sandbox.git(&root, &["add", "-A"]);
    let staged = checked(&root);
    assert_eq!(replaced(&staged), ["src/added.ts", "src/app.ts"]);

    // The edit is staged but the worktree is back at HEAD: nothing to capture for it.
    write(&root, "src/app.ts", "export const app = 1;\n");
    let reverted = checked(&root);
    assert_eq!(replaced(&reverted), ["src/added.ts"]);
    assert_eq!(text(&reverted, "src/app.ts"), "export const app = 1;\n");

    // Staged for deletion but still on disk: still captured, no tombstone.
    sandbox.git(&root, &["rm", "-q", "--cached", "src/lib.ts"]);
    let unstaged = checked(&root);
    assert_eq!(tombstones(&unstaged), [""; 0]);
    assert_eq!(text(&unstaged, "src/lib.ts"), "export const lib = 1;\n");
    assert_same(unstaged.snapshot(), reverted.snapshot());
}

/// A symlink is captured as its link text and never followed: not when it points at a
/// source file, not when it points outside the root.
#[test]
fn symlinks_are_captured_as_link_text_and_never_followed() {
    let sandbox = Sandbox::new("symlink");
    let root = repository(&sandbox);
    write(
        &sandbox.path("outside"),
        "secret.ts",
        "export const secret = 1;\n",
    );
    let clean = checked(&root);

    // Retargeted: same entry, new text.
    fs::remove_file(root.join("src/alias.ts")).unwrap();
    symlink("../../outside/secret.ts", root.join("src/alias.ts")).unwrap();
    // A source file replaced by a link, and new links to a directory and to nothing.
    fs::remove_file(root.join("src/lib.ts")).unwrap();
    symlink("app.ts", root.join("src/lib.ts")).unwrap();
    symlink("../outside", root.join("out")).unwrap();
    symlink("nowhere", root.join("dangling.ts")).unwrap();

    let captured = checked(&root);
    assert_eq!(
        replaced(&captured),
        ["dangling.ts", "out", "src/alias.ts", "src/lib.ts"]
    );
    assert_eq!(tombstones(&captured), [""; 0]);
    let typescript = ProjectEntry::Symlink(Route::Grammar(grammar("typescript")));
    for (path, target) in [
        ("src/alias.ts", "../../outside/secret.ts"),
        ("src/lib.ts", "app.ts"),
        ("dangling.ts", "nowhere"),
    ] {
        assert_eq!(captured.snapshot().entries()[&key(path)], typescript);
        assert_eq!(
            captured.link_targets()[&key(path)].bytes(),
            target.as_bytes()
        );
        let Replacement::Entry { entry, link } = &captured.overlay().replacements()[&key(path)]
        else {
            panic!("{path}");
        };
        assert_eq!(entry, &typescript);
        assert_eq!(link.as_ref().unwrap().bytes(), target.as_bytes());
    }
    // Nothing below the directory link was listed, and no linked content was read.
    assert!(
        captured
            .snapshot()
            .entries()
            .keys()
            .all(|path| !path.as_str().starts_with("out/"))
    );
    assert!(
        captured
            .snapshot()
            .files()
            .all(|(_, file)| file.text() != Some("export const secret = 1;\n"))
    );
    // The snapshot type has no room for link text, so retargeting alone leaves its
    // digest unchanged; the overlay is what records it.
    fs::remove_file(root.join("src/lib.ts")).unwrap();
    write(&root, "src/lib.ts", "export const lib = 1;\n");
    for extra in ["out", "dangling.ts"] {
        fs::remove_file(root.join(extra)).unwrap();
    }
    let retargeted = checked(&root);
    assert_eq!(replaced(&retargeted), ["src/alias.ts"]);
    assert_eq!(retargeted.snapshot().digest(), clean.snapshot().digest());
}

#[test]
fn policy_changes_are_in_the_overlay() {
    let sandbox = Sandbox::new("policy-overlay");
    let root = repository(&sandbox);

    write(&root, "policy.toml", "version = 2\n");
    let edited = checked(&root);
    assert_eq!(replaced(&edited), ["policy.toml"]);
    let Replacement::Policy(source) = &edited.overlay().replacements()[&key("policy.toml")] else {
        panic!("{:?}", edited.overlay());
    };
    assert_eq!(&**source.text(), "version = 2\n");
    assert_eq!(&**edited.base().policy().unwrap().text(), "version = 1\n");

    fs::remove_file(root.join("policy.toml")).unwrap();
    let removed = checked(&root);
    assert_eq!(tombstones(&removed), ["policy.toml"]);
    assert_eq!(removed.snapshot().policy(), None);
}

/// Entries capture lists without opening are compared by route, so editing one is not
/// a difference: the snapshot never held its content.
#[test]
fn editing_an_unopened_file_is_not_a_replacement() {
    let sandbox = Sandbox::new("unopened");
    let root = repository(&sandbox);
    write(&root, "README.md", "# rewritten\n");
    let captured = checked(&root);
    assert!(captured.overlay().is_empty(), "{:?}", captured.overlay());
}

/// Git leaves the files outside a sparse checkout off the disk on purpose. The overlay
/// describes the disk, so they are tombstones, although `git status` is clean.
#[test]
fn files_left_out_by_a_sparse_checkout_are_tombstones() {
    let sandbox = Sandbox::new("sparse");
    let root = repository(&sandbox);
    write(&root, "docs/guide.ts", "export const guide = 1;\n");
    sandbox.commit_all(&root, "docs");
    sandbox.git(&root, &["sparse-checkout", "set", "docs"]);
    assert_eq!(sandbox.git(&root, &["status", "--porcelain"]), "");
    assert!(!root.join("src").exists());

    let captured = checked(&root);
    assert_eq!(
        tombstones(&captured),
        ["src/alias.ts", "src/app.ts", "src/lib.ts"]
    );
    assert_eq!(replaced(&captured), [""; 0]);
    assert!(captured.base().entries().contains_key(&key("src/app.ts")));
    assert_eq!(
        text(&captured, "docs/guide.ts"),
        "export const guide = 1;\n"
    );
}

/// The same rename made with `git mv`, which also renames the index entry.
#[test]
fn a_case_only_rename_with_git_mv() {
    let sandbox = Sandbox::new("case-mv");
    let root = repository(&sandbox);
    sandbox.git(&root, &["mv", "src/lib.ts", "src/LIB.ts"]);
    let captured = checked(&root);
    assert_eq!(tombstones(&captured), ["src/lib.ts"]);
    assert_eq!(replaced(&captured), ["src/LIB.ts"]);
    sandbox.git(&root, &["commit", "-q", "-m", "rename"]);
    let captured = checked(&root);
    assert!(captured.overlay().is_empty(), "{:?}", captured.overlay());
    assert!(captured.base().entries().contains_key(&key("src/LIB.ts")));
    assert!(!captured.base().entries().contains_key(&key("src/lib.ts")));
}

/// A tree holding both `a.ts` and `A.ts`. A case-sensitive disk holds both and the
/// checkout is clean. A case-insensitive disk can hold one name, so the other is a
/// tombstone, and the survivor is a replacement when it ended up with the other
/// file's content. Either way the base lists both and the snapshot is the disk.
#[test]
fn two_tree_entries_that_differ_only_in_case() {
    let sandbox = Sandbox::new("case-pair");
    let root = sandbox.init("r");
    write(&root, "CaseProbe", "");
    let folds = root.join("caseprobe").exists();
    fs::remove_file(root.join("CaseProbe")).unwrap();

    let blob = |contents: &[u8]| {
        let output = sandbox.git_with_input(&root, &["hash-object", "-w", "--stdin"], contents);
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let lower = blob(b"export const lower = 1;\n");
    let upper = blob(b"export const upper = 1;\n");
    let records = format!("100644 blob {upper}\tA.ts\0100644 blob {lower}\ta.ts\0");
    let tree = sandbox.git_with_input(&root, &["mktree", "-z"], records.as_bytes());
    let tree = String::from_utf8(tree.stdout).unwrap();
    let commit = sandbox.git(&root, &["commit-tree", tree.trim(), "-m", "pair"]);
    sandbox.git(&root, &["update-ref", "refs/heads/main", commit.trim()]);
    let _ = sandbox.git_with_input(&root, &["reset", "-q", "--hard"], b"");

    let captured = checked(&root);
    let base = captured.base().entries();
    assert!(base.contains_key(&key("a.ts")) && base.contains_key(&key("A.ts")));
    let on_disk: Vec<_> = ["A.ts", "a.ts"]
        .into_iter()
        .filter(|name| captured.snapshot().entries().contains_key(&key(name)))
        .collect();
    if folds {
        assert_eq!(on_disk.len(), 1, "{on_disk:?}");
        let gone = if on_disk == ["A.ts"] { "a.ts" } else { "A.ts" };
        assert_eq!(tombstones(&captured), [gone]);
        assert!(replaced(&captured).iter().all(|path| *path == on_disk[0]));
    } else {
        assert_eq!(on_disk, ["A.ts", "a.ts"]);
        assert!(captured.overlay().is_empty(), "{:?}", captured.overlay());
    }
}
