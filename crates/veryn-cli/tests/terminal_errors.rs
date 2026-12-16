use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const NAME: &str = "bad\x1b[31m\n\r\u{2028}\u{202e}.svg";
const SHOWN: &str = r"bad\u{1b}[31m\n\r\u{2028}\u{202e}.svg";

// Some errors already escape the entire message. Their output alone cannot
// distinguish a direct stderr write from using the common diagnostic writer.
#[test]
fn dynamic_diagnostics_do_not_bypass_the_writer() {
    for file in [
        "main",
        "diff",
        "links",
        "init",
        "hook/config",
        "view",
        "review",
        "comment",
        "shadow",
        "receipts",
    ] {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("src/{file}.rs"));
        let source = fs::read_to_string(path).unwrap();
        assert!(!source.contains("eprintln!(\"veryn:"), "{file}");
    }
}

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let clock = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "terminal-errors-{}-{clock}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("tree")).unwrap();
        fs::write(root.join("tree/index.ts"), "export const n = 1;\n").unwrap();
        Self(root)
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_veryn"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap()
    }

    fn error(&self, args: &[&str], code: i32, prefix: &str) {
        let out = self.run(args);
        assert_eq!(out.status.code(), Some(code), "{args:?}: {out:?}");
        assert!(out.stdout.is_empty(), "{args:?}: {out:?}");
        one_line(out.stderr, prefix);
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn one_line(bytes: Vec<u8>, prefix: &str) {
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.starts_with(&format!("veryn: {prefix}")), "{text:?}");
    let line = text.strip_suffix('\n').unwrap();
    assert!(!line.contains(char::is_control), "{text:?}");
    assert!(!line.contains(['\u{2028}', '\u{202e}']), "{text:?}");
}

// Analyze shares the library's root diagnostic. Links retains the name.
fn missing_root(project: &Project, name: &std::ffi::OsStr, shown: &str) {
    let root = veryn_store::capture::CaptureError::Root(std::io::ErrorKind::NotFound);
    for (cmd, message) in [
        ("analyze", root.to_string()),
        ("links", format!("{shown}: no such directory")),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
            .current_dir(&project.0)
            .arg(cmd)
            .arg(name)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        assert_eq!(out.stderr, format!("veryn: {message}\n").as_bytes());
        one_line(out.stderr, &message);
    }
}

#[test]
fn missing_paths_stay_on_one_line() {
    let p = Project::new();
    let prefix = format!("{SHOWN}: ");
    missing_root(&p, NAME.as_ref(), SHOWN);
    for (args, code) in [
        (&["links", NAME][..], 1),
        (&["init", NAME], 1),
        (&["init", "tree", "--from", "greptile", NAME], 1),
        (&["diff", NAME, "tree"], 1),
        (&["diff", "tree", NAME], 1),
        (&["view", NAME, "--out", "x.svg"], 2),
        (
            &["view", NAME, "--3d", "--diff", NAME, "--out", "x.html"],
            65,
        ),
        (&["review", "--for-agent", NAME], 65),
        (&["comment", NAME], 65),
        (&["shadow", NAME, "--bot", "bot"], 1),
        (&["hooks", "init", "claude", "--dir", NAME], 1),
    ] {
        p.error(args, code, &prefix);
    }
    for cmd in ["receipts", "explain", "witness"] {
        let mut args = vec![cmd, NAME];
        if cmd != "receipts" {
            args.push("id");
        }
        p.error(&args, 2, &format!("cannot read {prefix}"));
    }
    for args in [
        ["statusline", NAME, "--report", "absent"],
        ["statusline", "tree", "--report", NAME],
    ] {
        let out = p.run(&args);
        assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
        assert_eq!(
            out.stdout,
            p.run(&["statusline", "tree", "--report", "absent"]).stdout
        );
    }
}

#[test]
fn output_names_are_escaped_only_in_errors() {
    let p = Project::new();
    let report = p.run(&["analyze", "tree", "--format", "json"]);
    assert!(report.status.success() && report.stderr.is_empty());
    fs::write(p.0.join("report"), report.stdout).unwrap();
    let diff = p.run(&["diff", "tree", "tree", "--format", "json"]);
    assert!(!diff.stdout.is_empty() && diff.stderr.is_empty());
    fs::write(p.0.join("diff"), diff.stdout).unwrap();
    p.error(
        &["view", "report", "--before", NAME, "--out", "x.svg"],
        2,
        &format!("{SHOWN}: "),
    );
    for (args, code) in [
        (&["view", "report", "--out"][..], 2),
        (&["comment", "diff", "--out"], 1),
        (&["analyze", "tree", "--format", "json", "--stats-out"], 1),
        (&["diff", "tree", "tree", "--before-out"], 1),
        (&["diff", "tree", "tree", "--after-out"], 1),
    ] {
        p.error(
            &[args, &[&format!("missing/{NAME}")]].concat(),
            code,
            &format!("missing/{SHOWN}: "),
        );
    }
    if !cfg!(windows) {
        let out = p.run(&["view", "report", "--out", NAME]);
        assert!(
            out.status.success() && out.stderr.is_empty() && out.stdout.is_empty(),
            "{out:?}"
        );
        assert!(!fs::read(p.0.join(NAME)).unwrap().is_empty());
        assert!(!p.0.join(SHOWN).exists());
        for (args, code) in [
            (&["view", NAME, "--out", "x.svg"][..], 2),
            (&["comment", NAME], 65),
            (&["review", "--for-agent", NAME], 65),
        ] {
            p.error(args, code, &format!("{SHOWN}: "));
        }
    }
}

#[test]
fn ordinary_and_already_escaped_names_are_unchanged() {
    let p = Project::new();
    for name in ["a space\\\"'\u{fc}\u{1f600}", SHOWN] {
        let out = p.run(&["view", name, "--out", "x.svg"]);
        let reason = fs::read(p.0.join(name)).unwrap_err();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        assert_eq!(out.stderr, format!("veryn: {name}: {reason}\n").as_bytes());
    }
}

#[cfg(unix)]
#[test]
fn non_utf8_names_are_lossy_and_safe() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let p = Project::new();
    missing_root(&p, OsStr::from_bytes(b"x\xff\n"), "x\u{fffd}\\n");
}

#[cfg(unix)]
#[test]
fn unreadable_subdirectory_stays_on_one_line() {
    use std::os::unix::fs::PermissionsExt;
    let p = Project::new();
    let dir = p.0.join("tree").join(NAME);
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();
    let blocked = fs::read_dir(&dir).is_err();
    let out = p.run(&["analyze", "tree"]);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    if blocked {
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        one_line(
            out.stderr,
            &format!("tree: cannot list directory '{SHOWN}': "),
        );
    } else {
        eprintln!("The current user can read directories with mode 000.");
    }
}

#[test]
fn path_whitespace_is_not_diagnostic_layout() {
    let p = Project::new();
    missing_root(&p, "a\tb\rc\r\nd".as_ref(), r"a\tb\rc\r\nd");
}

#[test]
fn policy_excerpt_keeps_the_marker_under_the_bad_value() {
    let p = Project::new();
    for (source, excerpt, marker) in [
        (
            "kind = throws\r\n",
            "1 | kind = throws",
            "  |        ^^^^^^",
        ),
        (
            "\tkind = throws\n",
            "1 |  kind = throws",
            "  |         ^^^^^^",
        ),
    ] {
        fs::write(p.0.join("tree/policy.toml"), source).unwrap();
        let out = p.run(&["analyze", "tree"]);
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        let text = String::from_utf8(out.stderr).unwrap();
        let lines: Vec<_> = text.split('\n').collect();
        assert_eq!(lines[2], excerpt);
        assert_eq!(lines[3], marker);
        assert_eq!(lines[2].find("throws"), lines[3].find('^'));
    }
}

#[test]
fn policy_layout_is_identical_across_commands_and_line_endings() {
    let p = Project::new();
    let policy = PathBuf::from("tree").join("policy.toml");
    let excerpt = "1 | schema_version = ]";
    let marker = "  |                  ^";
    for source in [
        "schema_version = ]\n",
        "schema_version = ]\r\n",
        "schema_version\t= ]\n",
        "schema_version\t= ]\r\n",
    ] {
        fs::write(p.0.join(&policy), source).unwrap();
        for args in [
            &["analyze", "tree"][..],
            &["init", "tree"],
            &["diff", "tree", "tree"],
        ] {
            let out = p.run(args);
            assert_eq!(out.status.code(), Some(1));
            assert!(out.stdout.is_empty());
            let path = if args[0] == "diff" {
                policy.to_str().unwrap()
            } else {
                "policy.toml"
            };
            let text = String::from_utf8(out.stderr).unwrap();
            assert_eq!(
                text,
                format!(
                    "veryn: {path}: policy is not valid TOML: TOML parse error at line 1, column 18\n  |\n{excerpt}\n{marker}\nmissing array opening, expected `[`\n"
                ),
                "{args:?} {source:?}"
            );
            let lines: Vec<_> = text.split('\n').collect();
            assert_eq!(lines[2].find(']'), lines[3].find('^'));
        }
    }
}

#[test]
fn policy_excerpt_escapes_a_lone_carriage_return() {
    let p = Project::new();
    fs::write(p.0.join("tree/policy.toml"), "kind = thro\rws\n").unwrap();
    let out = p.run(&["analyze", "tree"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let text = String::from_utf8(out.stderr).unwrap();
    assert_eq!(text.split('\n').nth(2), Some(r"1 | kind = thro\rws"));
    assert!(!text.contains('\r'));
}

#[test]
fn policy_excerpt_preserves_layout_but_not_controls() {
    let p = Project::new();
    fs::write(p.0.join("tree/policy.toml"), "schema_version = \x1b[31m\n").unwrap();
    for args in [
        &["analyze", "tree"][..],
        &["init", "tree"],
        &["diff", "tree", "tree"],
    ] {
        let out = p.run(args);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stdout.is_empty());
        let text = String::from_utf8(out.stderr).unwrap();
        assert!(
            !text.contains(|c: char| c.is_control() && c != '\n'),
            "{text:?}"
        );
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 5, "{text:?}");
        let path = if args[0] == "diff" {
            PathBuf::from("tree").join("policy.toml")
        } else {
            PathBuf::from("policy.toml")
        };
        assert!(lines[0].starts_with(&format!(
            "veryn: {}: policy is not valid TOML:",
            path.display()
        )));
        assert_eq!(lines[1], "  |");
        assert_eq!(lines[2], r"1 | schema_version = \u{1b}[31m");
        assert!(lines[3].starts_with("  | "));
        assert!(lines[4].starts_with("unexpected "));
    }
}
