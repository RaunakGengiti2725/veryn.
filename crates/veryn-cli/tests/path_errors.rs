use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const TREE: &str = "source tree";
const FILE: &str = "bad file.json";
const MISSING: &str = "missing tree";

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let clock = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "path-errors-{}-{clock}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join(TREE)).unwrap();
        fs::write(root.join(TREE).join("index.ts"), "export const n = 1;\n").unwrap();
        fs::write(root.join(FILE), "{").unwrap();
        Self(root)
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_veryn"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap()
    }

    fn error(&self, args: &[&str], code: i32, message: &str) {
        let out = self.run(args);
        assert_eq!(out.status.code(), Some(code), "{args:?}: {out:?}");
        assert!(out.stdout.is_empty(), "{args:?}: {out:?}");
        assert_eq!(
            String::from_utf8(out.stderr).unwrap(),
            format!("veryn: {message}\n"),
            "{args:?}"
        );
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn project_commands_name_the_bad_root() {
    let project = Project::new();
    for cmd in ["links", "init"] {
        project.error(&[cmd, MISSING], 1, "missing tree: no such directory");
        project.error(&[cmd, FILE], 1, "bad file.json: not a directory");
    }
}

#[test]
fn analyze_root_matches_library_diagnostics() {
    use veryn_store::capture::CaptureError;

    let project = Project::new();
    for (name, error) in [
        (MISSING, CaptureError::Root(std::io::ErrorKind::NotFound)),
        (FILE, CaptureError::RootNotDirectory),
    ] {
        for root in [PathBuf::from(name), project.0.join(name)] {
            let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
                .current_dir(&project.0)
                .arg("analyze")
                .arg(&root)
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(1), "{root:?}");
            assert!(out.stdout.is_empty(), "{root:?}");
            assert_eq!(
                out.stderr,
                format!("veryn: {error}\n").as_bytes(),
                "{root:?}"
            );
        }
    }
}

#[test]
fn diff_reports_the_first_bad_root_in_argument_order() {
    let project = Project::new();
    for (left, right) in [
        (MISSING, TREE),
        (TREE, MISSING),
        (MISSING, "other missing"),
        (MISSING, FILE),
    ] {
        project.error(&["diff", left, right], 1, "missing tree: no such directory");
    }
    project.error(
        &["diff", FILE, MISSING],
        1,
        "bad file.json: not a directory",
    );
    project.error(&["diff", TREE, FILE], 1, "bad file.json: not a directory");
}

#[test]
fn failed_writes_name_the_destination_and_leave_no_partial_file() {
    let project = Project::new();
    let diff = ["diff", TREE, TREE, "--format", "json"];
    let source = project.run(&diff);
    assert!(source.stderr.is_empty(), "{source:?}");
    fs::write(project.0.join("input diff.json"), source.stdout).unwrap();
    for (args, flag) in [
        (&["analyze", TREE, "--format", "json"][..], "--stats-out"),
        (&diff[..], "--before-out"),
        (&diff[..], "--after-out"),
        (&["comment", "input diff.json"][..], "--out"),
    ] {
        let plain = project.run(args);
        assert!(
            !plain.stdout.is_empty() && plain.stderr.is_empty(),
            "{plain:?}"
        );
        for path in ["missing tree/out.json", TREE] {
            let dest = project.0.join(path);
            let reason = fs::write(&dest, []).unwrap_err();
            project.error(
                &[args, &[flag, path]].concat(),
                1,
                &format!("{path}: {reason}"),
            );
            if path == TREE {
                assert_eq!(fs::read_dir(dest).unwrap().count(), 1);
            } else {
                assert!(!dest.try_exists().unwrap());
            }
        }
        let saved = project.run(&[args, &[flag, "saved output"]].concat());
        assert_eq!(saved.status, plain.status, "{saved:?}");
        assert_eq!(saved.stderr, plain.stderr);
        if flag == "--out" {
            assert!(saved.stdout.is_empty());
            assert_eq!(
                fs::read(project.0.join("saved output")).unwrap(),
                plain.stdout
            );
        } else {
            assert_eq!(saved.stdout, plain.stdout);
        }
    }
}

#[test]
fn report_commands_name_invalid_json_and_wrong_schema() {
    let project = Project::new();
    let reason = serde_json::from_str::<serde_json::Value>("{").unwrap_err();
    for command in ["receipts", "explain", "witness"] {
        let mut args = vec![command, FILE];
        if command != "receipts" {
            args.push("id");
        }
        fs::write(project.0.join(FILE), "{").unwrap();
        project.error(&args, 2, &format!("{FILE}: invalid report: {reason}"));
        fs::write(project.0.join(FILE), r#"{"schema":"other"}"#).unwrap();
        project.error(&args, 2, "bad file.json: unsupported report schema other");
    }
}

#[test]
fn loader_names_each_config_exactly_once() {
    let project = Project::new();
    let check = |path, bot, reason: &str| {
        let out = project.run(&["init", TREE, "--from", bot, path]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stdout.is_empty());
        let message = String::from_utf8(out.stderr).unwrap();
        assert!(
            message.starts_with(&format!("veryn: {path}: {bot} config: {reason}")),
            "{message}"
        );
        assert_eq!(message.matches(path).count(), 1);
    };
    check(MISSING, "greptile", "cannot read:");
    check(TREE, "greptile", "not a regular file");
    check(FILE, "greptile", "invalid JSON:");
    let file = project.0.join(FILE);
    fs::write(&file, [0xff]).unwrap();
    check(FILE, "coderabbit", "file is not valid UTF-8");
    fs::write(&file, vec![0; 1_048_577]).unwrap();
    check(FILE, "coderabbit", "file size 1048577 exceeds limit");
    fs::write(&file, "language: &a en-US\n").unwrap();
    check(FILE, "coderabbit", "");
}

#[test]
fn init_names_the_invalid_config_without_writing_a_draft() {
    let project = Project::new();
    let reason = serde_json::from_str::<serde_json::Value>("{").unwrap_err();
    project.error(
        &["init", TREE, "--from", "greptile", FILE],
        1,
        &format!("{FILE}: greptile config: invalid JSON: {reason}"),
    );
    assert!(
        !project
            .0
            .join(TREE)
            .join("policy.draft.toml")
            .try_exists()
            .unwrap()
    );
}

#[test]
fn hook_init_does_not_create_a_refused_project() {
    let project = Project::new();
    let check =
        |path, reason| project.error(&["hooks", "init", "claude", "--dir", path], 1, reason);
    check(MISSING, "missing tree: no such directory");
    check(FILE, "bad file.json: not a directory");
    assert!(!project.0.join(MISSING).try_exists().unwrap());
    assert_eq!(fs::read(project.0.join(FILE)).unwrap(), b"{");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(TREE, project.0.join("linked tree")).unwrap();
        check(
            "linked tree",
            "choose a project directory, not a home directory or symbolic link",
        );
        assert!(!project.0.join(TREE).join(".claude").try_exists().unwrap());
    }
}
