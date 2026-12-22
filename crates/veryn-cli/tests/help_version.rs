use serde_json::Value;
#[cfg(unix)]
use std::os::{fd::OwnedFd, unix::net::UnixStream};
use std::{
    collections::BTreeSet,
    fs,
    path::PathBuf,
    process::{Command, Output},
};

const BIN: &str = env!("CARGO_BIN_EXE_veryn");

fn run(args: &[&str], code: i32) -> Output {
    let out = Command::new(BIN).args(args).output().unwrap();
    assert_eq!(out.status.code(), Some(code), "{args:?}: {out:?}");
    if code == 0 {
        assert!(out.stderr.is_empty(), "{args:?}");
    } else {
        assert!(out.stdout.is_empty(), "{args:?}");
    }
    out
}

#[test]
fn version_matches_report_from_help_directory() {
    let root = std::env::temp_dir().join(format!("veryn-help-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let project = root.join("help");
    fs::create_dir(&project).unwrap();
    let basic = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/basic");
    for file in ["a.ts", "b.ts", "policy.toml"] {
        fs::copy(basic.join(file), project.join(file)).unwrap();
    }
    let report = Command::new(BIN)
        .current_dir(&root)
        .args(["analyze", "help", "--format", "json"])
        .output()
        .unwrap();
    fs::remove_dir_all(root).unwrap();
    assert!(report.status.success(), "{report:?}");
    let report: Value = serde_json::from_slice(&report.stdout).unwrap();
    let version = report["analyzer"]["version"].as_str().unwrap();
    for flag in ["--version", "-V"] {
        assert_eq!(
            run(&[flag], 0).stdout,
            format!("veryn {version}\n").as_bytes()
        );
    }
}

#[test]
fn top_level_help_and_invalid_arguments() {
    let usage = run(&[], 64).stderr;
    assert!(usage.starts_with(b"usage: veryn analyze "));
    for flag in ["--help", "-h", "help"] {
        assert_eq!(run(&[flag], 0).stdout, usage);
    }
    let mut unknown = usage.clone();
    unknown.extend_from_slice(b"veryn: unknown command 'unknown'\n");
    for args in [&["unknown"][..], &["unknown", "--help"]] {
        assert_eq!(run(args, 64).stderr, unknown);
    }
    let analyze = run(&["analyze", "--help"], 0).stdout;
    assert_eq!(
        run(&["analyze", "--help", "x"], 64).stderr,
        [analyze.as_slice(), b"veryn: expected <dir>, not '--help'\n"].concat()
    );
    for args in [&["--version", "x"], &["--help", "x"]] {
        assert_eq!(run(args, 64).stderr, usage);
    }
    let hooks = "usage: veryn hook <claude|cursor|codex>\n       veryn hooks init <claude|cursor|codex|opencode> [--dir <project>] [--print]\n";
    for cmd in ["hook", "hooks"] {
        assert_eq!(run(&[cmd], 64).stderr, hooks.as_bytes());
    }
    assert!(String::from_utf8(usage).unwrap().contains(hooks));
}

#[test]
fn usage_matches_dispatch_and_each_command() {
    let source = include_str!("../src/main.rs");
    let dispatch = source
        .split_once("fn dispatch(")
        .unwrap()
        .1
        .split_once("\n}")
        .unwrap()
        .0;
    let commands: BTreeSet<_> = dispatch
        .lines()
        .filter_map(|line| line.trim().split_once(" => "))
        .flat_map(|(pattern, _)| pattern.split('"').skip(1).step_by(2))
        .collect();
    let usage = String::from_utf8(run(&[], 64).stderr).unwrap();
    let mut listed = BTreeSet::new();
    for line in usage.lines() {
        let syntax = line.split_once("veryn ").unwrap().1;
        let command = syntax.split_whitespace().next().unwrap();
        assert!(listed.insert(command), "duplicate {command}");
        for flag in ["--help", "-h"] {
            assert_eq!(
                run(&[command, flag], 0).stdout,
                format!("usage: veryn {syntax}\n").as_bytes()
            );
        }
    }
    assert_eq!(commands, listed);
}

#[cfg(unix)]
#[test]
fn stdout_write_failure_is_not_success() {
    for arg in ["--version", "--help"] {
        let (reader, writer) = UnixStream::pair().unwrap();
        drop(reader);
        let out = Command::new(BIN)
            .arg(arg)
            .stdout(OwnedFd::from(writer))
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stderr.starts_with(b"veryn: "));
    }
}
