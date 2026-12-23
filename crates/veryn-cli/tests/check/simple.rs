use super::{CHECK_POLICY, Repo};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn invoke(r: &Repo, args: &[&str], code: i32) -> Output {
    let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .current_dir(&r.0)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(code), "{args:?} {out:?}");
    out
}

fn receipt(r: &Repo, code: i32) -> String {
    let out = invoke(r, &[], code);
    assert!(out.stderr.is_empty(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    assert!((1..=5).contains(&text.lines().count()), "{text}");
    for word in [
        "obligation",
        "Established",
        "StaticCandidate",
        "sink",
        "slice",
        "\x1b",
    ] {
        assert!(!text.contains(word), "{text}");
    }
    text
}

#[test]
fn aliases_are_byte_identical_and_create_no_map() {
    let (r, _, _) = Repo::policy_history("main");
    r.write("policy.toml", CHECK_POLICY);
    for (alias, original) in [("--agent", "--for-agent"), ("--json", "--json")] {
        let short = invoke(&r, &[alias], 3);
        let full = r.check(&[original], 3);
        assert_eq!(short.stdout, full.stdout);
        assert_eq!(short.stderr, full.stderr);
    }
    assert!(!r.0.join(".git/veryn").exists());
    for invalid in ["--agent", "--json", "open", "why", "setup"] {
        assert!(invoke(&r, &[invalid, "extra"], 64).stdout.is_empty());
    }
}

#[test]
fn clean_branch_uses_the_common_ancestor_and_local_edits_use_head() {
    let (r, base, head) = Repo::policy_history("feature");
    // The tip of main now matches the feature. Comparing tips would hide the change.
    r.write("main.ts", "export const n = 1;");
    let main = r.revision(Some(&base));
    r.git(&["update-ref", "refs/heads/main", &main]);
    assert!(receipt(&r, 0).contains("nothing to flag"));
    r.git(&["read-tree", &head]);
    fs::remove_file(r.0.join("main.ts")).unwrap();
    let text = receipt(&r, 3);
    assert!(
        text.contains("policy") && text.contains(".git/veryn/map.html"),
        "{text}"
    );
    let map = r.0.join(".git/veryn/map.html");
    let original = fs::read(&map).unwrap();
    assert!(String::from_utf8_lossy(&original).contains("<html"));
    r.write(
        "a.ts",
        "export function saveItem(user, item) { return user; }",
    );
    let clean = receipt(&r, 0);
    assert_eq!(clean.lines().count(), 1);
    assert!(
        clean
            .contains("1 file changed since your last commit, nothing to flag in what was checked"),
        "{clean}"
    );
    assert_ne!(original, fs::read(&map).unwrap());
    assert!(r.git(&["status", "--porcelain"]).ends_with("a.ts"));
}

#[test]
fn why_rechecks_the_current_files_and_prints_assumptions() {
    let r = Repo::new();
    for cmd in ["why", "open"] {
        assert!(String::from_utf8_lossy(&invoke(&r, &[cmd], 1).stderr).contains("veryn"));
    }
    let head = r.revision(None);
    r.git(&["update-ref", "HEAD", &head]);
    fs::remove_file(r.0.join("policy.toml")).unwrap();
    let text = receipt(&r, 3);
    assert!(
        text.contains("permission checks were not checked") && !text.contains("still in place"),
        "{text}"
    );
    let before = String::from_utf8(invoke(&r, &["why"], 3).stdout).unwrap();
    assert!(before.contains("new version has no policy"));
    r.write("policy.toml", CHECK_POLICY);
    // Restoring the policy leaves the initial commit with no edits to compare.
    let why = String::from_utf8(invoke(&r, &["why"], 4).stdout).unwrap();
    assert_eq!(
        why.lines().nth(1),
        Some(
            "Nothing to compare, the last commit was not checked, there is no earlier commit here."
        )
    );
    assert!(
        why.contains("policy.toml")
            && why.contains("Assumptions")
            && !why.contains("new version has no policy"),
        "{why}"
    );
}

#[test]
fn no_default_branch_is_never_quiet_or_clean() {
    let r = Repo::on_branch("feature");
    let head = r.revision(None);
    r.git(&["update-ref", "HEAD", &head]);
    let text = receipt(&r, 4);
    assert!(
        !text.contains("nothing to flag")
            && text.contains("veryn why")
            && text.lines().count() == 1,
        "{text}"
    );
    assert!(String::from_utf8_lossy(&invoke(&r, &["why"], 4).stdout).contains("no base"));
}

#[test]
fn removed_evidence_points_to_the_write_without_claiming_a_specific_deletion() {
    let r = Repo::new();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/ts");
    fs::create_dir(r.0.join("src")).unwrap();
    for file in [
        "policy.toml",
        "src/auth.ts",
        "src/db.ts",
        "src/workspace.ts",
    ] {
        fs::copy(
            fixtures.join("f03_alt_branch_join").join(file),
            r.0.join(file),
        )
        .unwrap();
    }
    let head = r.revision(None);
    r.git(&["update-ref", "HEAD", &head]);
    fs::copy(
        fixtures.join("f03_twin/src/workspace.ts"),
        r.0.join("src/workspace.ts"),
    )
    .unwrap();
    let text = receipt(&r, 3);
    assert!(
        text.contains("src/workspace.ts:9")
            && text.contains("no longer")
            && !text.contains("was removed"),
        "{text}"
    );
    assert!(text.lines().all(|l| l.chars().count() <= 100), "{text}");
}

#[test]
fn setup_finds_only_local_tools_and_preserves_existing_settings() {
    let r = Repo::new();
    assert!(String::from_utf8_lossy(&invoke(&r, &["setup"], 1).stderr).contains("project"));
    for folder in [".claude", ".codex", ".cursor", ".opencode"] {
        fs::create_dir(r.0.join(folder)).unwrap();
    }
    r.write(".claude/settings.json", "custom\n");
    invoke(&r, &["setup"], 1);
    assert_eq!(
        fs::read_to_string(r.0.join(".claude/settings.json")).unwrap(),
        "custom\n"
    );
    for (tool, path) in [
        ("codex", ".codex/hooks.json"),
        ("cursor", ".cursor/hooks.json"),
        ("opencode", ".opencode/plugins/veryn.js"),
    ] {
        let expected = invoke(&r, &["hooks", "init", tool, "--print"], 0);
        assert_eq!(fs::read(r.0.join(path)).unwrap(), expected.stdout);
    }
}

#[cfg(unix)]
#[test]
fn map_and_settings_never_follow_a_symlink() {
    use std::os::unix::fs::symlink;
    let (r, _, _) = Repo::policy_history("main");
    let target = r.0.join(".git/outside");
    fs::create_dir(&target).unwrap();
    symlink(&target, r.0.join(".git/veryn")).unwrap();
    symlink(&target, r.0.join(".claude")).unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&r.check(&["--json"], 4).stdout).unwrap();
    assert_eq!(doc["skipped"], 1);
    assert_eq!(doc["guard"][0]["path"], ".claude");
    assert_eq!(doc["guard"][0]["reason"], "symlink");
    let out = receipt(&r, 4);
    assert!(
        out.contains("map could not be written")
            && out.contains("? ")
            && out.contains("1 open point"),
        "{out}"
    );
    for args in [&["open"], &["setup"]] {
        invoke(&r, args, 1);
    }
    assert_eq!(fs::read_dir(target).unwrap().count(), 0);
}

#[test]
fn diverged_branches_report_only_the_loss_on_this_branch() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/ts");
    for lost_here in [true, false] {
        let r = Repo::on_branch("feature");
        fs::create_dir(r.0.join("src")).unwrap();
        for file in [
            "policy.toml",
            "src/auth.ts",
            "src/db.ts",
            "src/workspace.ts",
        ] {
            fs::copy(
                fixtures.join("f03_alt_branch_join").join(file),
                r.0.join(file),
            )
            .unwrap();
        }
        let base = r.revision(None);
        let workspace = r.0.join("src/workspace.ts");
        let good = fs::read_to_string(&workspace).unwrap();
        let bad = fs::read_to_string(fixtures.join("f03_twin/src/workspace.ts")).unwrap();
        fs::write(&workspace, if lost_here { &good } else { &bad }).unwrap();
        r.write("a.ts", "// changed on main\n");
        let main = r.revision(Some(&base));
        r.git(&["update-ref", "refs/heads/main", &main]);
        fs::write(&workspace, if lost_here { &bad } else { &good }).unwrap();
        r.write("a.ts", "// changed on the branch\n");
        let head = r.revision(Some(&base));
        r.git(&["update-ref", "HEAD", &head]);
        let code = if lost_here { 3 } else { 4 };
        let out = receipt(&r, code);
        assert_eq!(out.contains("no longer holds"), lost_here, "{out}");
        assert!(
            out.lines()
                .next()
                .unwrap()
                .contains("changed on this branch"),
            "{out}"
        );
        let json: serde_json::Value =
            serde_json::from_slice(&invoke(&r, &["--json"], code).stdout).unwrap();
        let mut expected: serde_json::Value =
            serde_json::from_slice(&r.check(&[&base, "--json"], code).stdout).unwrap();
        assert_eq!(json["diff"]["complete"], false);
        for side in ["base", "head"] {
            assert!(
                json["diff"][side]["incomplete"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r == "files_not_indexed")
            );
        }
        assert!(out.contains("? not everything could be checked"), "{out}");
        assert_eq!(json["base"]["commit"], base);
        assert_eq!(json["base"]["label"], "common ancestor with main");
        expected["base"]["label"] = json["base"]["label"].clone();
        assert_eq!(json, expected);
        assert_eq!(
            invoke(&r, &["--agent"], code).stdout,
            r.check(&[&base, "--for-agent"], code).stdout
        );
        let why = String::from_utf8(invoke(&r, &["why"], code).stdout).unwrap();
        assert!(why.contains("common ancestor with main"), "{why}");
    }
}

#[test]
fn unrelated_histories_are_incomplete_for_all_four_forms() {
    let r = Repo::on_branch("feature");
    let main = r.revision(None);
    r.git(&["update-ref", "refs/heads/main", &main]);
    r.write("a.ts", "// no parent");
    let head = r.revision(None);
    r.git(&["update-ref", "HEAD", &head]);
    assert!(receipt(&r, 4).contains("no single common base"));
    for flag in ["--agent", "--json", "why"] {
        let out = invoke(&r, &[flag], 4);
        assert!(String::from_utf8_lossy(&out.stdout).contains("no base"));
    }
}

#[test]
fn without_git_the_warning_has_its_own_line_and_writes_nothing() {
    let r = Repo::new();
    fs::rename(r.0.join(".git"), r.0.join("history")).unwrap();
    let dir = r.0.join("project");
    fs::create_dir(&dir).unwrap();
    let project = Repo(dir);
    project.write("index.ts", "export const one = 1;");
    let explicit = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .current_dir(&project.0)
        .arg("check")
        .output()
        .unwrap();
    assert_eq!(explicit.status.code(), Some(4));
    let out = receipt(&project, 4);
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        [
            "veryn. no Git repository, compared this folder with an empty one",
            "  ? permission checks were not checked, there is no policy (veryn why)",
        ]
    );
    assert!(
        out.contains("no Git repository") && !out.contains("map.html"),
        "{out}"
    );
    assert_eq!(fs::read_dir(&project.0).unwrap().count(), 1);
}

#[test]
fn setup_is_local_repeatable_and_does_not_consult_home_markers() {
    let r = Repo::new();
    let home = Repo::new();
    fs::create_dir(home.0.join(".cursor")).unwrap();
    r.write("CLAUDE.md", "example");
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_veryn"))
            .current_dir(&r.0)
            .env("HOME", &home.0)
            .arg("setup")
            .output()
            .unwrap()
    };
    for expected in ["Claude Code  set up", "Claude Code  already set up"] {
        let out = run();
        assert!(out.status.success(), "{out:?}");
        assert!(String::from_utf8(out.stdout).unwrap().contains(expected));
    }
    assert!(!r.0.join(".cursor").exists());
    assert!(!home.0.join(".cursor/hooks.json").exists());
}

#[cfg(unix)]
#[test]
fn git_file_and_stand_in_opener_use_the_actual_map_path() {
    use std::os::unix::fs::PermissionsExt;
    let (r, _, _) = Repo::policy_history("main");
    let outside = Repo::new();
    let actual = outside.0.canonicalize().unwrap().join("linked git");
    fs::rename(r.0.join(".git"), &actual).unwrap();
    r.write(".git", &format!("gitdir: {}\n", actual.display()));
    let out = receipt(&r, 4);
    assert_eq!(
        out,
        format!(
            "veryn. nothing to compare, the last commit was not checked, run veryn check HEAD~1\n  map  {}/veryn/map.html   (veryn open)\n",
            actual.display()
        )
    );
    assert!(actual.join("veryn/map.html").is_file());
    r.write("policy.toml", CHECK_POLICY);
    let path = actual.join("veryn/map.html");
    let text = receipt(&r, 3);
    assert!(
        path.is_file() && text.contains("linked git/veryn/map.html"),
        "{text}"
    );
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    outside.write(opener, "#!/bin/sh\nprintf '%s' \"$1\" > \"$RECORD\"\n");
    fs::set_permissions(outside.0.join(opener), fs::Permissions::from_mode(0o700)).unwrap();
    let mut paths = vec![outside.0.clone()];
    paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
    let record = outside.0.join("opened");
    let run = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .current_dir(&r.0)
        .env("PATH", std::env::join_paths(paths).unwrap())
        .env("RECORD", &record)
        .arg("open")
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(
        Path::new(&fs::read_to_string(record).unwrap())
            .canonicalize()
            .unwrap(),
        path.canonicalize().unwrap()
    );
}

#[test]
fn no_policy_both_sides_is_incomplete_without_a_policy_issue() {
    let r = Repo::new();
    fs::remove_file(r.0.join("policy.toml")).unwrap();
    let head = r.revision(None);
    r.git(&["update-ref", "HEAD", &head]);
    r.write("a.ts", "export const n = 1;");
    let text = receipt(&r, 4);
    assert!(
        text.contains("permission checks were not checked, there is no policy"),
        "{text}"
    );
    assert!(!text.contains("needs a look") && !text.contains("still in place"));
    assert_eq!(
        invoke(&r, &["--json"], 4).stdout,
        r.check(&["--json"], 4).stdout
    );
    assert_eq!(
        invoke(&r, &["--agent"], 4).stdout,
        r.check(&["--for-agent"], 4).stdout
    );
}

#[test]
fn one_sided_policy_change_is_shown_once() {
    let r = Repo::new();
    let head = r.revision(None);
    r.git(&["update-ref", "HEAD", &head]);
    fs::remove_file(r.0.join("policy.toml")).unwrap();
    let text = receipt(&r, 3);
    assert!(
        text.contains("permission policy changed") && !text.contains("and 1 more"),
        "{text}"
    );
    assert!(!text.contains("still in place"));
}

#[test]
fn clean_default_tip_matches_both_explicit_forms() {
    let (r, base, _) = Repo::policy_history("feature");
    r.git(&["update-ref", "refs/heads/main", &base]);
    for (alias, original) in [("--agent", "--for-agent"), ("--json", "--json")] {
        let short = invoke(&r, &[alias], 3);
        let full = r.check(&[original], 3);
        assert_eq!(short.stdout, full.stdout);
        assert_eq!(short.stderr, full.stderr);
    }
    assert!(!r.0.join(".git/veryn").exists());
}

#[cfg(unix)]
#[test]
fn map_file_symlink_preserves_the_review_exit_and_target() {
    use std::os::unix::fs::symlink;
    let (r, _, _) = Repo::policy_history("main");
    r.write("policy.toml", CHECK_POLICY);
    let dir = r.0.join(".git/veryn");
    fs::create_dir(&dir).unwrap();
    let keep = dir.join("keep");
    fs::write(&keep, "old").unwrap();
    symlink(&keep, dir.join("map.html")).unwrap();
    let out = receipt(&r, 3);
    assert!(out.contains("policy changed") && out.contains("map could not be written"));
    assert_eq!(fs::read_to_string(&keep).unwrap(), "old");
    assert!(dir.join("map.html").is_symlink());
}

#[test]
fn setup_checks_absolute_path_entries_without_running_candidates() {
    let r = Repo::new();
    r.write("CLAUDE.md", "project");
    let bin = Path::new(env!("CARGO_BIN_EXE_veryn"));
    let run = |path: &Path| {
        let out = Command::new(bin)
            .current_dir(&r.0)
            .env("PATH", path)
            .arg("setup")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let fake = if cfg!(windows) { "veryn.exe" } else { "veryn" };
    r.write(fake, "#!/bin/sh\necho unexpected > invoked\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert!(run(&r.0).contains("the hooks cannot run yet"));
        fs::set_permissions(r.0.join(fake), fs::Permissions::from_mode(0o700)).unwrap();
    }
    for path in [Path::new(""), Path::new(".")] {
        let out = run(path);
        assert!(
            out.contains("the hooks cannot run yet") && out.contains("PATH"),
            "{out}"
        );
        let dir = bin.parent().unwrap().canonicalize().unwrap();
        let expected = dir.file_name().unwrap().to_string_lossy();
        assert!(
            out.lines().last().unwrap().contains(expected.as_ref()),
            "{out}"
        );
    }
    let out = run(&r.0);
    assert!(
        out.ends_with("The hooks run only if your editor finds veryn on its PATH.\n"),
        "{out}"
    );
    assert!(!r.0.join("invoked").exists());
}

#[test]
fn setup_prints_a_manual_command_for_each_existing_file() {
    let r = Repo::new();
    let files = [
        ("claude", ".claude/settings.json"),
        ("codex", ".codex/hooks.json"),
        ("cursor", ".cursor/hooks.json"),
        ("opencode", ".opencode/plugins/veryn.js"),
    ];
    for (_, path) in files {
        fs::create_dir_all(r.0.join(path).parent().unwrap()).unwrap();
        r.write(path, "keep");
    }
    let text = String::from_utf8(invoke(&r, &["setup"], 1).stdout).unwrap();
    assert_eq!(text.lines().count(), 4, "{text}");
    for (provider, path) in files {
        assert_eq!(fs::read_to_string(r.0.join(path)).unwrap(), "keep");
        let command = format!("veryn hooks init {provider} --print");
        assert!(
            text.lines()
                .any(|l| l.contains(path) && l.contains(&command)),
            "{text}"
        );
    }
}

#[test]
fn a_readme_edit_counts_as_one_changed_file() {
    let r = Repo::new();
    r.write("README.md", "Before");
    let head = r.revision(None);
    r.git(&["update-ref", "HEAD", &head]);
    r.write("README.md", "After");
    let doc: serde_json::Value = serde_json::from_slice(&r.check(&["--json"], 4).stdout).unwrap();
    assert_eq!(doc["graph"]["nodes"][0]["path"], "README.md");
    assert_eq!(
        doc["graph"]["nodes"][0]["importers_state"],
        "not_determined"
    );
    assert_eq!(doc["importers_incomplete"], true);
    let out = receipt(&r, 4);
    assert!(
        out.contains("? some dependencies could not be checked"),
        "{out}"
    );
    assert!(
        out.contains("1 file changed") && !out.contains("no changes"),
        "{out}"
    );
}

#[test]
fn an_unread_importer_is_different_from_a_skipped_image() {
    for (path, contents, expected) in [
        (
            "use.ts",
            "import { n } from '@@/a';",
            "could not tell which files depend on it",
        ),
        (
            "use.ts",
            "export const load = n => import(`./${n}`);",
            "could not tell which files depend on it",
        ),
        (
            "Page.vue",
            "<script setup>import { n } from './a';</script>",
            "could not tell which files depend on it",
        ),
        ("logo.png", "PNG\0data", "no file found that depends on it"),
        (
            "package-lock.json",
            "{}",
            "no file found that depends on it",
        ),
        ("use.ts", "import { n } from './a';", "1 file depends on it"),
    ] {
        let r = Repo::new();
        fs::remove_file(r.0.join("policy.toml")).unwrap();
        r.write("a.ts", "export const n = 1;");
        r.write(path, contents);
        let base = r.revision(None);
        r.git(&["update-ref", "HEAD", &base]);
        r.write("a.ts", "export const n = 2;");
        let out = receipt(&r, 4);
        assert_eq!(
            out.lines().next().unwrap(),
            format!("veryn. 1 file changed since your last commit, {expected}"),
            "{path}: {out}"
        );
        assert_eq!(
            invoke(&r, &["--json"], 4).stdout,
            r.check(&["--json"], 4).stdout
        );
        assert_eq!(
            invoke(&r, &["--agent"], 4).stdout,
            r.check(&["--for-agent"], 4).stdout
        );
    }
}

#[test]
fn a_large_lockfile_edit_cannot_disappear() {
    let r = Repo::new();
    let path = "package-lock.json";
    let mut lock = " ".repeat(1_048_577);
    r.write(path, &lock);
    let base = r.revision(None);
    r.git(&["update-ref", "HEAD", &base]);
    lock.push(' ');
    r.write(path, &lock);
    let doc: serde_json::Value =
        serde_json::from_slice(&invoke(&r, &["--json"], 4).stdout).unwrap();
    assert_eq!(doc["base"]["label"], "HEAD");
    assert_eq!(doc["git_changes"][0]["path"], path);
    let out = receipt(&r, 4);
    assert!(
        out.starts_with("veryn. 1 file changed since your last commit"),
        "{out}"
    );
    assert!(!out.contains("no changes") && out.contains("? "), "{out}");
}

#[test]
fn deleted_imports_are_visible_only_when_the_importer_still_refers_to_them() {
    for case in ["deleted", "updated", "renamed", "moved", "two"] {
        let r = Repo::new();
        r.write("policy.toml", "schema_version = 0\n");
        r.write("old.ts", "export const n = 1;\n");
        r.write("uses.ts", "import { n } from './old';\n");
        if case == "two" {
            r.write("z.ts", "\nimport { n } from './old';\n");
        }
        let head = r.revision(None);
        r.git(&["update-ref", "HEAD", &head]);
        match case {
            "renamed" | "moved" => {
                fs::rename(r.0.join("old.ts"), r.0.join("new.ts")).unwrap();
                if case == "renamed" {
                    r.write("uses.ts", "import { n } from './new';\n");
                }
            }
            _ => {
                fs::remove_file(r.0.join("old.ts")).unwrap();
                if case == "updated" {
                    r.write("uses.ts", "export const value = 0;\n");
                }
            }
        }
        let broken = matches!(case, "deleted" | "two" | "moved");
        let code = if broken { 4 } else { 0 };
        let out = receipt(&r, code);
        if matches!(case, "renamed" | "moved") {
            let expected = if case == "moved" {
                "1 file changed"
            } else {
                "2 files changed"
            };
            assert!(
                out.starts_with(&format!("veryn. {expected} since your last commit,"))
                    && !out.contains("not read"),
                "{out}"
            );
        }
        let why = String::from_utf8(invoke(&r, &["why"], code).stdout).unwrap();
        assert_eq!(
            out.contains("still imports a deleted or moved file"),
            broken,
            "{case}: {out}"
        );
        assert_eq!(
            why.contains("still imports a deleted or moved file"),
            broken,
            "{case}: {why}"
        );
        if broken {
            assert!(
                out.contains("! 1 file still imports a deleted or moved file \"uses.ts:1\"")
                    && !out.contains("nothing to flag"),
                "{out}"
            );
            assert_eq!(out.contains("and 1 more (veryn why)"), case == "two");
            assert!(why.contains("uses.ts:1"));
            assert_eq!(why.contains("z.ts:2"), case == "two");
        }
        assert_eq!(
            invoke(&r, &["--json"], code).stdout,
            r.check(&["--json"], code).stdout
        );
        assert_eq!(
            invoke(&r, &["--agent"], code).stdout,
            r.check(&["--for-agent"], code).stdout
        );
    }
}

#[test]
fn a_deleted_rust_module_matters_only_while_the_declaration_remains() {
    for kept in [false, true] {
        let r = Repo::new();
        fs::create_dir(r.0.join("src")).unwrap();
        r.write("policy.toml", "schema_version = 0\n");
        r.write("src/lib.rs", "mod old;\n");
        r.write("src/old.rs", "pub fn f() {}\n");
        let base = r.revision(None);
        r.git(&["update-ref", "HEAD", &base]);
        fs::remove_file(r.0.join("src/old.rs")).unwrap();
        if !kept {
            r.write("src/lib.rs", "pub fn other() {}\n");
        }
        let doc: serde_json::Value =
            serde_json::from_slice(&r.check(&["--json"], 4).stdout).unwrap();
        assert!(
            doc["graph"]["edges"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["kind"] == "passage" && e["side"] == "base"),
            "{doc}"
        );
        let out = receipt(&r, 4);
        let why = String::from_utf8(invoke(&r, &["why"], 4).stdout).unwrap();
        for text in [out, why] {
            assert_eq!(
                text.contains(r#"still imports a deleted or moved file "src/lib.rs:1""#),
                kept,
                "{text}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn an_executable_bit_change_counts_alone_and_beside_an_edit() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new();
    r.write("run.sh", "# inert fixture\n");
    let script = r.0.join("run.sh");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o644)).unwrap();
    let base = r.revision(None);
    r.git(&["update-ref", "HEAD", &base]);
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    for edit in [false, true] {
        if edit {
            r.write("a.ts", "export const n = 3;\n");
        }
        let raw = invoke(&r, &["--json"], 4);
        let doc: serde_json::Value = serde_json::from_slice(&raw.stdout).unwrap();
        assert!(
            doc["git_changes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["path"] == "run.sh")
        );
        let out = receipt(&r, 4);
        let title = out.lines().next().unwrap();
        if edit {
            assert!(
                title.starts_with("veryn. 2 files changed since your last commit, ")
                    && title.ends_with("on them"),
                "{out}"
            );
        } else {
            assert!(
                title.starts_with("veryn. 1 file changed ")
                    && title.ends_with(", no change of text found"),
                "{out}"
            );
        }
        assert!(
            !title.contains("not read") && !title.contains("no changes"),
            "{out}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_backslash_in_a_changed_name_counts_once() {
    let r = Repo::new();
    let name = r"we\ird.ts";
    r.write(name, "export const n = 1;\n");
    let base = r.revision(None);
    r.git(&["update-ref", "HEAD", &base]);
    r.write(name, "export const n = 2;\n");
    let raw = invoke(&r, &["--json"], 4);
    let doc: serde_json::Value = serde_json::from_slice(&raw.stdout).unwrap();
    let changes = doc["git_changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0]["path"], r"we\\ird.ts");
    assert_eq!(doc["graph"]["counts"]["files_changed"], 1);
    let nodes = doc["graph"]["nodes"].as_array().unwrap();
    let changed = nodes.iter().find(|node| node["hop"] == 0).unwrap();
    assert_eq!(changed["path"], changes[0]["path"]);
    let out = receipt(&r, 4);
    assert!(out.starts_with("veryn. 1 file changed "), "{out}");
}
