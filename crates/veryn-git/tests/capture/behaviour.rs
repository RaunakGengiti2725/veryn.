//! Documented behaviour in situations git treats specially.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use veryn_core::snapshot::project::UnreadReason;
use veryn_core::snapshot::{ProjectEntry, ReadErrorKind};
use veryn_git::{GitCapture, GitError, Head, Replacement, Repository};
use veryn_store::capture::ProjectOptions;

use crate::support::{Sandbox, assert_same, directory, grammar, key, options, policy, write};

/// Captures `root` and checks what holds for every capture.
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

fn base_text<'a>(captured: &'a GitCapture, path: &str) -> &'a str {
    let entry = &captured.base().entries()[&key(path)];
    entry.source().unwrap().text().unwrap()
}

fn text<'a>(captured: &'a GitCapture, path: &str) -> &'a str {
    let entry = &captured.snapshot().entries()[&key(path)];
    entry.source().unwrap().text().unwrap()
}

fn repository(sandbox: &Sandbox) -> PathBuf {
    let root = sandbox.init("r");
    write(&root, "policy.toml", "version = 1\n");
    write(&root, "src/app.ts", "export const app = 1;\n");
    write(&root, "src/lib.ts", "export const lib = 1;\n");
    sandbox.commit_all(&root, "one");
    root
}

/// Every file below `dir` with its bytes, and every directory.
fn contents(dir: &Path, into: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if fs::symlink_metadata(&path).unwrap().is_dir() {
            into.insert(path.clone(), None);
            contents(&path, into);
        } else {
            let bytes = fs::read(&path).unwrap();
            into.insert(path, Some(bytes));
        }
    }
}

/// Capture is read-only: the git directory is byte for byte what it was, with no
/// lock, index refresh or new file.
#[test]
fn capture_writes_nothing_into_the_git_directory() {
    let sandbox = Sandbox::new("read-only");
    let root = repository(&sandbox);
    write(&root, "src/app.ts", "export const app = 2;\n");
    write(&root, "src/new.ts", "export const fresh = 1;\n");
    let mut before = BTreeMap::new();
    contents(&root.join(".git"), &mut before);
    let captured = checked(&root);
    assert_eq!(replaced(&captured), ["src/app.ts", "src/new.ts"]);
    let mut after = BTreeMap::new();
    contents(&root.join(".git"), &mut after);
    assert_eq!(before, after);
}

/// `HEAD` is resolved when the worktree is opened, and every later read names that
/// commit: a commit made in between does not move the base.
#[test]
fn the_base_is_the_commit_head_named_when_the_worktree_was_opened() {
    let sandbox = Sandbox::new("pinned");
    let root = repository(&sandbox);
    let first = sandbox.git(&root, &["rev-parse", "HEAD"]);
    let opened = Repository::open(&root).unwrap();

    write(&root, "src/app.ts", "export const app = 2;\n");
    write(&root, "src/added.ts", "export const added = 1;\n");
    sandbox.commit_all(&root, "two");

    let captured = veryn_git::capture(&opened, &policy(), &options()).unwrap();
    assert_eq!(captured.head().commit().unwrap().as_str(), first.trim());
    assert_eq!(
        base_text(&captured, "src/app.ts"),
        "export const app = 1;\n"
    );
    assert!(!captured.base().entries().contains_key(&key("src/added.ts")));
    assert_eq!(text(&captured, "src/app.ts"), "export const app = 2;\n");
    assert_eq!(replaced(&captured), ["src/added.ts", "src/app.ts"]);

    // Opened again, the new commit is the base.
    let captured = checked(&root);
    assert_eq!(
        base_text(&captured, "src/app.ts"),
        "export const app = 2;\n"
    );
    assert!(captured.overlay().is_empty());
}

/// A replace ref makes ordinary git show another object under a blob's name. The base
/// is the tree as committed.
#[test]
fn replace_refs_do_not_change_the_base() {
    let sandbox = Sandbox::new("replace");
    let root = repository(&sandbox);
    let original = sandbox.git(&root, &["rev-parse", "HEAD:src/app.ts"]);
    let other = sandbox.git_with_input(
        &root,
        &["hash-object", "-w", "--stdin"],
        b"export const app = 6;\n",
    );
    let other = String::from_utf8(other.stdout).unwrap();
    sandbox.git(&root, &["replace", original.trim(), other.trim()]);
    // Control: ordinary git now shows the replacement.
    assert_eq!(
        sandbox.git(&root, &["cat-file", "-p", "HEAD:src/app.ts"]),
        "export const app = 6;\n"
    );

    let captured = checked(&root);
    assert_eq!(
        base_text(&captured, "src/app.ts"),
        "export const app = 1;\n"
    );
    assert!(captured.overlay().is_empty(), "{:?}", captured.overlay());
}

/// Bytes are raw on both sides. A file git rewrote on checkout (here to CRLF) is clean
/// to `git status` and a replacement to capture, which holds the bytes on disk.
#[test]
fn end_of_line_conversion_is_a_replacement() {
    let sandbox = Sandbox::new("eol");
    let root = repository(&sandbox);
    write(&root, ".gitattributes", "*.ts text eol=crlf\n");
    sandbox.commit_all(&root, "attributes");
    fs::remove_file(root.join("src/app.ts")).unwrap();
    sandbox.git(&root, &["checkout", "--", "src/app.ts"]);
    assert_eq!(sandbox.git(&root, &["status", "--porcelain"]), "");
    assert_eq!(
        fs::read(root.join("src/app.ts")).unwrap(),
        b"export const app = 1;\r\n"
    );

    let captured = checked(&root);
    assert_eq!(replaced(&captured), ["src/app.ts"]);
    assert_eq!(text(&captured, "src/app.ts"), "export const app = 1;\r\n");
    assert_eq!(
        base_text(&captured, "src/app.ts"),
        "export const app = 1;\n"
    );
}

#[test]
fn a_sha256_repository_is_captured() {
    let sandbox = Sandbox::new("sha256");
    let root = sandbox.path("r");
    fs::create_dir(&root).unwrap();
    sandbox.git(&root, &["init", "-q", "--object-format=sha256"]);
    write(&root, "src/app.ts", "export const app = 1;\n");
    sandbox.commit_all(&root, "one");

    let captured = checked(&root);
    assert_eq!(captured.head().commit().unwrap().as_str().len(), 64);
    assert!(captured.overlay().is_empty(), "{:?}", captured.overlay());
    assert_eq!(
        base_text(&captured, "src/app.ts"),
        "export const app = 1;\n"
    );
}

/// A file that became a directory and a directory that became a file.
#[test]
fn file_and_directory_swaps_round_trip() {
    let sandbox = Sandbox::new("swaps");
    let root = repository(&sandbox);
    fs::remove_file(root.join("src/lib.ts")).unwrap();
    write(&root, "src/lib.ts/inner.ts", "export const inner = 1;\n");
    let captured = checked(&root);
    assert_eq!(tombstones(&captured), ["src/lib.ts"]);
    assert_eq!(replaced(&captured), ["src/lib.ts/inner.ts"]);

    fs::remove_dir_all(root.join("src")).unwrap();
    write(&root, "src", "now a file\n");
    let captured = checked(&root);
    assert_eq!(tombstones(&captured), ["src/app.ts", "src/lib.ts"]);
    assert_eq!(replaced(&captured), ["src"]);
}

/// Index flags that make git stop looking at a file do not make capture stop.
#[test]
fn assume_unchanged_and_skip_worktree_files_are_still_read() {
    let sandbox = Sandbox::new("index-flags");
    let root = repository(&sandbox);
    sandbox.git(&root, &["update-index", "--assume-unchanged", "src/app.ts"]);
    sandbox.git(&root, &["update-index", "--skip-worktree", "src/lib.ts"]);
    write(&root, "src/app.ts", "export const app = 9;\n");
    write(&root, "src/lib.ts", "export const lib = 9;\n");
    assert_eq!(sandbox.git(&root, &["status", "--porcelain"]), "");

    let captured = checked(&root);
    assert_eq!(replaced(&captured), ["src/app.ts", "src/lib.ts"]);
    assert_eq!(text(&captured, "src/app.ts"), "export const app = 9;\n");
    assert_eq!(text(&captured, "src/lib.ts"), "export const lib = 9;\n");
}

/// The mode of a file is not part of a snapshot; an unreadable file is a read error
/// in the worktree and therefore a replacement.
#[test]
fn file_modes_and_unreadable_files() {
    let sandbox = Sandbox::new("modes");
    let root = repository(&sandbox);
    let file = root.join("src/app.ts");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(checked(&root).overlay().is_empty());

    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&file).is_ok() {
        // Running as a user the mode does not stop (root): nothing to observe.
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        return;
    }
    let captured = checked(&root);
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    let unread = ProjectEntry::Unread {
        grammar: grammar("typescript"),
        reason: UnreadReason::ReadError(ReadErrorKind::PermissionDenied),
    };
    assert_eq!(captured.snapshot().entries()[&key("src/app.ts")], unread);
    assert_eq!(replaced(&captured), ["src/app.ts"]);
    assert_eq!(
        base_text(&captured, "src/app.ts"),
        "export const app = 1;\n"
    );
}

/// The index is never read or locked: a held lock and a missing index change nothing.
#[test]
fn an_index_lock_or_a_missing_index_does_not_matter() {
    let sandbox = Sandbox::new("index-lock");
    let root = repository(&sandbox);
    let clean = checked(&root);
    fs::write(root.join(".git/index.lock"), b"").unwrap();
    assert_eq!(checked(&root), clean);
    assert!(root.join(".git/index.lock").exists());
    fs::remove_file(root.join(".git/index")).unwrap();
    assert_eq!(checked(&root), clean);
    assert!(!root.join(".git/index").exists());
}

#[test]
fn an_empty_tree_and_an_annotated_tag() {
    let sandbox = Sandbox::new("tag");
    let root = sandbox.init("r");
    sandbox.commit_all(&root, "empty");
    let captured = checked(&root);
    assert!(matches!(captured.head(), Head::Commit { .. }));
    assert_eq!(captured.base().entries().len(), 0);
    assert!(captured.overlay().is_empty());

    write(&root, "a.ts", "export const a = 1;\n");
    sandbox.commit_all(&root, "one");
    let commit = sandbox.git(&root, &["rev-parse", "HEAD"]);
    sandbox.git(&root, &["tag", "-a", "v1", "-m", "tag"]);
    sandbox.git(&root, &["checkout", "-q", "v1"]);
    // HEAD holds the commit the tag names, never the tag object.
    let captured = checked(&root);
    assert_eq!(
        captured.head(),
        &Head::Commit {
            id: veryn_git::ObjectId::from_hex(commit.trim().as_bytes()).unwrap(),
            branch: None
        }
    );
    assert!(captured.overlay().is_empty());
    assert_eq!(base_text(&captured, "a.ts"), "export const a = 1;\n");
}

/// The root may have a space in its name and may be reached through a symlink; it is
/// canonicalized first, like the root of directory capture.
#[test]
fn a_root_with_a_space_or_behind_a_symlink() {
    let sandbox = Sandbox::new("roots");
    let root = sandbox.init("with space");
    write(&root, "src/app.ts", "export const app = 1;\n");
    sandbox.commit_all(&root, "one");
    let direct = checked(&root);
    assert!(direct.overlay().is_empty());

    let link = sandbox.path("link");
    symlink(&root, &link).unwrap();
    assert_eq!(checked(&link), direct);
    assert_eq!(Repository::open(&link).unwrap().root(), root);
}

/// Writes a tree object from `ls-tree` style records.
fn mktree(sandbox: &Sandbox, root: &Path, records: &str) -> String {
    let output = sandbox.git_with_input(root, &["mktree", "-z", "--missing"], records.as_bytes());
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn blob(sandbox: &Sandbox, root: &Path, contents: &[u8]) -> String {
    let output = sandbox.git_with_input(root, &["hash-object", "-w", "--stdin"], contents);
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// Commits `tree` on `main` without touching the worktree.
fn commit_tree(sandbox: &Sandbox, root: &Path, tree: &str) {
    let commit = sandbox.git(root, &["commit-tree", tree, "-m", "crafted"]);
    sandbox.git(root, &["update-ref", "refs/heads/main", commit.trim()]);
}

/// A committed symlink whose text is longer than the bound: listed, with no text, and
/// its blob is not read into the capture.
///
/// The rule that two unknown link texts are never assumed equal is not exercised
/// here: it needs a worktree link over the bound, which macOS cannot create (link
/// text is limited to about 1 KiB there). The overlay unit test
/// `link_text_alone_makes_a_replacement` is what pins that rule.
#[test]
fn a_committed_symlink_over_the_text_bound_has_no_text() {
    let sandbox = Sandbox::new("long-link");
    let root = sandbox.init("r");
    let at_bound = "a".repeat(veryn_git::MAX_LINK_TARGET_BYTES as usize);
    let over = blob(&sandbox, &root, format!("{at_bound}b").as_bytes());
    let at = blob(&sandbox, &root, at_bound.as_bytes());
    let tree = mktree(
        &sandbox,
        &root,
        &format!("120000 blob {at}\tat.ts\0120000 blob {over}\tover.ts\0"),
    );
    commit_tree(&sandbox, &root, &tree);

    let captured = checked(&root);
    let link = ProjectEntry::Symlink(veryn_core::snapshot::Route::Grammar(grammar("typescript")));
    assert_eq!(captured.base().entries()[&key("at.ts")], link);
    assert_eq!(captured.base().entries()[&key("over.ts")], link);
    assert_eq!(tombstones(&captured), ["at.ts", "over.ts"]);

    // On disk as short links: the one at the bound had known text and differs; the
    // one over it is a replacement too, and carries the text read from disk.
    symlink("x", root.join("at.ts")).unwrap();
    symlink("x", root.join("over.ts")).unwrap();
    let captured = checked(&root);
    assert_eq!(replaced(&captured), ["at.ts", "over.ts"]);
    let Replacement::Entry {
        link: Some(text), ..
    } = &captured.overlay().replacements()[&key("over.ts")]
    else {
        panic!("{:?}", captured.overlay());
    };
    assert_eq!(text.bytes(), b"x");
}

/// A base policy that cannot be captured is never an error: the base has no policy
/// and lists the entry, and the worktree's policy is a replacement.
#[test]
fn a_base_policy_that_cannot_be_captured_is_listed_instead() {
    let sandbox = Sandbox::new("base-policy");
    let root = sandbox.init("r");
    write(&root, "real.toml", "version = 1\n");
    symlink("real.toml", root.join("policy.toml")).unwrap();
    write(&root, "a.ts", "export const a = 1;\n");
    sandbox.commit_all(&root, "policy is a symlink");
    // The worktree as committed is refused, exactly as directory capture refuses it.
    assert_eq!(
        veryn_git::project(&root, &policy(), &options()).unwrap_err(),
        GitError::Capture(veryn_store::capture::project(&root, &policy(), &options()).unwrap_err())
    );

    fs::remove_file(root.join("policy.toml")).unwrap();
    write(&root, "policy.toml", "version = 2\n");
    let captured = checked(&root);
    assert_eq!(captured.base().policy(), None);
    assert!(matches!(
        captured.base().entries()[&key("policy.toml")],
        ProjectEntry::Symlink(_)
    ));
    assert_eq!(replaced(&captured), ["policy.toml"]);
    assert!(matches!(
        captured.overlay().replacements()[&key("policy.toml")],
        Replacement::Policy(_)
    ));

    // Over the size cap in HEAD, within it on disk.
    write(&root, "policy.toml", "x".repeat(65));
    sandbox.commit_all(&root, "policy is large");
    write(&root, "policy.toml", "small\n");
    let small = ProjectOptions {
        max_file_bytes: 64,
        ..options()
    };
    let captured = veryn_git::project(&root, &policy(), &small).unwrap();
    assert_eq!(captured.base().policy(), None);
    assert!(matches!(
        captured.base().entries()[&key("policy.toml")],
        ProjectEntry::NotOpened(_)
    ));
    assert_eq!(&**captured.snapshot().policy().unwrap().text(), "small\n");
    assert_same(
        &captured.overlay().apply(captured.base()).unwrap(),
        captured.snapshot(),
    );
}

/// A submodule entry named like an excluded directory: a checkout makes an empty
/// directory of that name, which directory capture lists as excluded.
#[test]
fn a_gitlink_named_like_an_excluded_directory() {
    let sandbox = Sandbox::new("gitlink-name");
    let root = sandbox.init("r");
    let commit = "1".repeat(40);
    let app = blob(&sandbox, &root, b"export const app = 1;\n");
    let tree = mktree(
        &sandbox,
        &root,
        &format!(
            "100644 blob {app}\tapp.ts\0160000 commit {commit}\tnode_modules\0160000 commit {commit}\ttarget\0160000 commit {commit}\tvendor\0"
        ),
    );
    commit_tree(&sandbox, &root, &tree);
    write(&root, "app.ts", "export const app = 1;\n");
    for directory in ["node_modules", "target", "vendor"] {
        fs::create_dir(root.join(directory)).unwrap();
    }

    let captured = checked(&root);
    let gitlinks: Vec<_> = captured.gitlinks().iter().map(|p| p.as_str()).collect();
    assert_eq!(gitlinks, ["node_modules", "target", "vendor"]);
    let excluded: Vec<_> = captured
        .base()
        .excluded_dirs()
        .iter()
        .map(|p| p.as_str())
        .collect();
    assert_eq!(excluded, [".git", "node_modules", "target"]);
    assert!(captured.overlay().is_empty(), "{:?}", captured.overlay());
}
