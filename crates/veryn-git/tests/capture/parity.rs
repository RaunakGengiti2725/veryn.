//! Git capture against directory capture of the same tree.

use std::ffi::OsString;
use std::os::unix::fs::symlink;
use std::path::Path;

use veryn_core::id::RepoPath;
use veryn_core::snapshot::project::{InvalidPathReason, UnreadReason};
use veryn_core::snapshot::{ProjectEntry, Route};
use veryn_git::{GitCapture, Head};
use veryn_store::capture::{self, ProjectOptions};

use crate::support::{Sandbox, assert_same, directory, grammar, key, options, policy, write};

fn git_capture(root: &Path) -> GitCapture {
    veryn_git::project(root, &policy(), &options()).unwrap()
}

/// A mixed tree: nested sources, a policy, a declaration file, an unsupported
/// language, documentation, metadata, unknown and extensionless names, an excluded
/// directory, symlinks (to a file, to a directory, dangling), an executable, an empty
/// file, a non-UTF-8 source and a name with a backslash.
fn mixed_tree(root: &Path) {
    write(root, "policy.toml", "[policy]\nversion = 1\n");
    write(root, "src/app.ts", "export const app = 1;\n");
    // Large enough to span many pipe and zlib buffers, with no repeating period.
    let large: String = (0..4000)
        .map(|n: u32| format!("export const v{n} = {};\n", n.wrapping_mul(2_654_435_761)))
        .collect();
    assert!(large.len() > 100 * 1024);
    write(root, "src/generated/large.ts", large);
    write(root, "src/api/users.ts", "export function users() {}\n");
    write(
        root,
        "src/api/deep/er/handler.py",
        "def handler():\n    pass\n",
    );
    write(root, "src/types.d.ts", "declare const x: number;\n");
    write(root, "src/empty.ts", "");
    write(root, "src/latin1.py", b"name = '\xe9'\n");
    write(root, "db/schema.sql", "create table t (id int);\n");
    write(root, "README.md", "# readme\n");
    write(root, "package.json", "{}\n");
    write(root, "Makefile", "all:\n");
    write(root, "assets/logo.bin", b"\x00\x01\x02");
    write(root, ".env", "SECRET=1\n");
    write(root, "node_modules/dep/index.js", "module.exports = 1;\n");
    write(root, "pkg/node_modules/inner.js", "1;\n");
    write(root, "odd\\name.ts", "export {};\n");
    write(root, "bin/run.py", "#!/usr/bin/env python3\n");
    symlink("app.ts", root.join("src/alias.ts")).unwrap();
    symlink("src/api", root.join("api-link")).unwrap();
    symlink("nowhere", root.join("dangling")).unwrap();
}

/// The parity requirement: on a clean checkout the worktree snapshot, and the base
/// built from git objects alone, both equal directory capture of the same directory in
/// digest, canonical manifest and value.
#[test]
fn a_clean_checkout_equals_directory_capture() {
    let sandbox = Sandbox::new("parity");
    let root = sandbox.init("r");
    mixed_tree(&root);
    sandbox.commit_all(&root, "tree");
    assert_eq!(sandbox.git(&root, &["status", "--porcelain"]), "");

    let expected = directory(&root);
    let captured = git_capture(&root);
    assert_same(captured.snapshot(), &expected);
    assert_same(captured.base(), &expected);
    assert!(matches!(captured.head(), Head::Commit { .. }));
    assert!(captured.gitlinks().is_empty());

    // The tree really exercised every kind of entry.
    let entries = expected.entries();
    assert_eq!(expected.policy().unwrap().path().as_str(), "policy.toml");
    assert!(matches!(
        entries[&key("src/app.ts")],
        ProjectEntry::Captured(_)
    ));
    assert!(matches!(
        entries[&key("src/latin1.py")],
        ProjectEntry::Captured(_)
    ));
    assert_eq!(
        entries[&key("src/types.d.ts")],
        ProjectEntry::NotOpened(Route::Declaration)
    );
    assert_eq!(
        entries[&key("src/alias.ts")],
        ProjectEntry::Symlink(Route::Grammar(grammar("typescript")))
    );
    assert_eq!(
        entries[&veryn_core::snapshot::CapturedPath::from_bytes(b"odd\\name.ts")],
        ProjectEntry::InvalidPath(InvalidPathReason::UnportablePath)
    );
    let excluded: Vec<_> = expected
        .excluded_dirs()
        .iter()
        .map(|p| p.as_str())
        .collect();
    assert_eq!(excluded, [".git", "node_modules", "pkg/node_modules"]);
}

/// The base reads nothing from the worktree: a clone with no files checked out has the
/// same base as the full checkout it was cloned from.
#[test]
fn the_base_is_built_from_objects_not_from_the_worktree() {
    let sandbox = Sandbox::new("objects");
    let root = sandbox.init("r");
    mixed_tree(&root);
    sandbox.commit_all(&root, "tree");
    let expected = directory(&root);

    let bare_tree = sandbox.path("no-checkout");
    sandbox.git(
        &root,
        &[
            "clone",
            "-q",
            "--no-checkout",
            ".",
            bare_tree.to_str().unwrap(),
        ],
    );
    let captured = git_capture(&bare_tree);
    assert_same(captured.base(), &expected);
    assert_same(captured.snapshot(), &directory(&bare_tree));
    assert_eq!(captured.snapshot().entries().len(), 0);
}

/// Untracked and ignored files, and an untracked excluded directory, are part of the
/// worktree: `.gitignore` hides nothing from capture, exactly as in directory capture.
#[test]
fn untracked_and_ignored_files_keep_parity() {
    let sandbox = Sandbox::new("ignored");
    let root = sandbox.init("r");
    write(&root, "policy.toml", "");
    write(&root, "src/app.ts", "export {};\n");
    write(&root, ".gitignore", "dist/\n*.log\n");
    sandbox.commit_all(&root, "tree");
    let clean = directory(&root);

    write(&root, "dist/bundle.js", "ignored();\n");
    write(&root, "debug.log", "ignored\n");
    write(&root, "src/new.ts", "untracked();\n");
    write(&root, "node_modules/dep/index.js", "1;\n");
    assert!(
        sandbox
            .git(&root, &["status", "--porcelain"])
            .contains("?? src/new.ts")
    );

    let captured = git_capture(&root);
    assert_same(captured.snapshot(), &directory(&root));
    assert_same(captured.base(), &clean);
    for path in ["dist/bundle.js", "src/new.ts"] {
        assert!(matches!(
            captured.snapshot().entries()[&key(path)],
            ProjectEntry::Captured(_)
        ));
        assert!(!captured.base().entries().contains_key(&key(path)));
    }
    assert!(
        captured
            .snapshot()
            .entries()
            .contains_key(&key("debug.log"))
    );
    assert!(
        captured
            .snapshot()
            .excluded_dirs()
            .contains(&key("node_modules"))
    );
}

#[test]
fn capture_is_deterministic_and_independent_of_enumeration_order() {
    let sandbox = Sandbox::new("determinism");
    let root = sandbox.init("r");
    mixed_tree(&root);
    sandbox.commit_all(&root, "tree");
    write(&root, "src/new.ts", "untracked();\n");

    let first = git_capture(&root);
    let second = git_capture(&root);
    assert_eq!(first, second);
    assert_same(first.snapshot(), second.snapshot());
    assert_same(first.base(), second.base());

    // Directory capture visiting every directory backwards gives the same bytes.
    let reversed = capture::project_traced(
        &root,
        &policy(),
        &options(),
        &mut |names: &mut Vec<OsString>| {
            names.sort_by(|a, b| b.as_encoded_bytes().cmp(a.as_encoded_bytes()));
        },
        &mut |_: &[u8]| {},
    )
    .unwrap();
    assert_same(first.snapshot(), &reversed);

    // The same tree committed in another repository, at another path, with the files
    // added in another order: same base.
    let other = sandbox.init("other-place");
    mixed_tree(&other);
    for path in ["src", "README.md", "db", "policy.toml"] {
        sandbox.git(&other, &["add", path]);
    }
    sandbox.commit_all(&other, "same tree");
    assert_same(git_capture(&other).base(), first.base());
}

#[test]
fn an_unborn_head_has_an_empty_base() {
    let sandbox = Sandbox::new("unborn-capture");
    let root = sandbox.init("r");
    write(&root, "policy.toml", "");
    write(&root, "src/app.ts", "export {};\n");

    let captured = git_capture(&root);
    assert!(matches!(captured.head(), Head::Unborn { .. }));
    assert_same(captured.snapshot(), &directory(&root));
    assert_eq!(captured.base().policy(), None);
    assert_eq!(captured.base().entries().len(), 0);
    let excluded: Vec<_> = captured
        .base()
        .excluded_dirs()
        .iter()
        .map(|p| p.as_str())
        .collect();
    assert_eq!(excluded, [".git"]);
}

#[test]
fn the_policy_follows_the_rules_of_directory_capture() {
    let sandbox = Sandbox::new("policy");
    let root = sandbox.init("r");
    write(&root, "conf/policy.toml", "nested = true\n");
    write(&root, "src/app.ts", "export {};\n");
    sandbox.commit_all(&root, "tree");

    // No root policy: no-policy mode on both sides.
    let captured = git_capture(&root);
    assert_eq!(captured.snapshot().policy(), None);
    assert_same(captured.snapshot(), &directory(&root));
    assert_same(captured.base(), &directory(&root));

    // A nested policy path is captured and not listed.
    let nested = RepoPath::new("conf/policy.toml").unwrap();
    let expected = capture::project(&root, &nested, &options()).unwrap();
    let captured = veryn_git::project(&root, &nested, &options()).unwrap();
    assert_same(captured.snapshot(), &expected);
    assert_same(captured.base(), &expected);
    assert_eq!(
        &**captured.base().policy().unwrap().text(),
        "nested = true\n"
    );

    // A missing non-default policy fails as it does in directory capture.
    let missing = RepoPath::new("conf/absent.toml").unwrap();
    assert_eq!(
        veryn_git::project(&root, &missing, &options()).unwrap_err(),
        veryn_git::GitError::Capture(capture::project(&root, &missing, &options()).unwrap_err())
    );
}

/// The base applies the size cap from the size the tree lists, like the walk.
#[test]
fn the_size_cap_applies_to_blobs() {
    let sandbox = Sandbox::new("cap");
    let root = sandbox.init("r");
    write(&root, "small.ts", "x".repeat(64));
    write(&root, "large.ts", "x".repeat(65));
    write(&root, "large.md", "x".repeat(4096));
    sandbox.commit_all(&root, "tree");
    let options = ProjectOptions {
        max_file_bytes: 64,
        ..options()
    };

    let expected = capture::project(&root, &policy(), &options).unwrap();
    let captured = veryn_git::project(&root, &policy(), &options).unwrap();
    assert_same(captured.snapshot(), &expected);
    assert_same(captured.base(), &expected);
    assert_eq!(
        captured.base().entries()[&key("large.ts")],
        ProjectEntry::Unread {
            grammar: grammar("typescript"),
            reason: UnreadReason::TooLarge,
        }
    );
    assert!(matches!(
        captured.base().entries()[&key("small.ts")],
        ProjectEntry::Captured(_)
    ));
}

/// Whether the filesystem holding `dir` treats names that differ only in case as one.
fn case_insensitive(dir: &Path) -> bool {
    write(dir, "CaseProbe", "");
    let folded = dir.join("caseprobe").exists();
    std::fs::remove_file(dir.join("CaseProbe")).unwrap();
    folded
}

/// The policy is committed as `Policy.toml` and asked for as `policy.toml`. Where the
/// filesystem folds case, directory capture reads that file as the policy and does not
/// list it, so the base must find it in the tree under its committed spelling. Where
/// it does not, there is no policy on either side and the file is an ordinary entry.
/// Both ways a clean checkout has an empty overlay.
#[test]
fn a_policy_spelled_in_another_case_keeps_a_clean_checkout_clean() {
    let sandbox = Sandbox::new("policy-case");
    let folds = case_insensitive(&sandbox.path(""));
    let root = sandbox.init("r");
    write(&root, "Policy.toml", "version = 1\n");
    write(&root, "src/app.ts", "export {};\n");
    sandbox.commit_all(&root, "tree");
    assert_eq!(sandbox.git(&root, &["status", "--porcelain"]), "");

    let expected = directory(&root);
    let captured = git_capture(&root);
    assert_same(captured.snapshot(), &expected);
    assert_same(captured.base(), &expected);
    assert!(captured.overlay().is_empty(), "{:?}", captured.overlay());
    if folds {
        let policy = captured.base().policy().unwrap();
        assert_eq!(policy.path().as_str(), "policy.toml");
        assert_eq!(&**policy.text(), "version = 1\n");
        assert!(!captured.base().entries().contains_key(&key("Policy.toml")));
    } else {
        assert_eq!(captured.base().policy(), None);
        assert!(captured.base().entries().contains_key(&key("Policy.toml")));
    }
}

/// `HEAD` has `policy.toml`; on disk the file is renamed to `POLICY.TOML`.
///
/// The base is built from git objects alone: it holds the policy under the requested
/// path whatever the worktree spells. What the worktree then is depends on the
/// filesystem. Where case is folded, `policy.toml` still opens that file, directory
/// capture reads it as the policy and lists nothing for it, so the snapshot is the
/// base and the overlay is empty: a rename that only changes the case of the policy
/// file is invisible to analysis. Where case is not folded, the policy is gone: a
/// tombstone for `policy.toml` and a replacement for the new entry `POLICY.TOML`.
#[test]
fn the_base_policy_does_not_depend_on_the_worktree_spelling() {
    let sandbox = Sandbox::new("policy-rename");
    let folds = case_insensitive(&sandbox.path(""));
    let root = sandbox.init("r");
    write(&root, "policy.toml", "version = 1\n");
    write(&root, "src/app.ts", "export {};\n");
    sandbox.commit_all(&root, "tree");
    let before = git_capture(&root);
    assert_eq!(&**before.base().policy().unwrap().text(), "version = 1\n");

    std::fs::rename(root.join("policy.toml"), root.join("renaming")).unwrap();
    std::fs::rename(root.join("renaming"), root.join("POLICY.TOML")).unwrap();

    let after = git_capture(&root);
    assert_same(after.base(), before.base());
    assert_same(after.snapshot(), &directory(&root));
    assert_same(
        &after.overlay().apply(after.base()).unwrap(),
        after.snapshot(),
    );
    let replaced: Vec<_> = after
        .overlay()
        .replacements()
        .keys()
        .map(|p| p.as_str())
        .collect();
    let tombstones: Vec<_> = after
        .overlay()
        .tombstones()
        .iter()
        .map(|p| p.as_str())
        .collect();
    if folds {
        assert!(after.overlay().is_empty(), "{:?}", after.overlay());
        assert_same(after.snapshot(), before.snapshot());
    } else {
        assert_eq!(tombstones, ["policy.toml"]);
        assert_eq!(replaced, ["POLICY.TOML"]);
        assert_eq!(after.snapshot().policy(), None);
    }
}
