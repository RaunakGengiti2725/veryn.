use std::{
    env,
    ffi::OsStr,
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const CLI: &str = env!("CARGO_BIN_EXE_veryn");

fn run(args: &[&str], code: i32) -> Output {
    let out = Command::new(CLI).args(args).output().unwrap();
    assert_eq!(out.status.code(), Some(code), "{args:?}: {out:?}");
    if code == 64 {
        assert!(out.stdout.is_empty());
    }
    out
}

fn diagnostic(command: &str, reason: &str) -> Vec<u8> {
    let mut usage = run(&[command, "--help"], 0).stdout;
    assert!(usage.starts_with(format!("usage: veryn {command} ").as_bytes()));
    usage.extend_from_slice(format!("veryn: {reason}\n").as_bytes());
    usage
}

#[test]
fn errors_identify_the_argument_and_the_command() {
    let cases: &[(&[&str], &str)] = &[
        (&["analyze"], "missing <dir>"),
        (
            &["analyze", "d", "--stats-out", "s"],
            "--stats-out must come after --format",
        ),
        (
            &["analyze", "d", "--threads", "2"],
            "--threads must come after --format",
        ),
        (
            &["analyze", "d", "--format", "gcc", "--pretty"],
            "--pretty does not work with --format gcc",
        ),
        (
            &["analyze", "d", "--format", "xml"],
            "--format needs one of json, summary, gcc, sarif, not 'xml'",
        ),
        (
            &["analyze", "d", "--format=json", "--stats-out"],
            "--stats-out needs a file name",
        ),
        (&["analyze", "d", "--formt"], "unknown option '--formt'"),
        (&["diff", "d"], "missing <head-dir>"),
        (
            &["diff", "a", "b", "--pretty"],
            "--pretty needs --format json",
        ),
        (&["diff", "a", "b", "third"], "unexpected argument 'third'"),
        (
            &["diff", "a", "b", "--before-out", "x", "--after-out", "x"],
            "--before-out and --after-out name the same file",
        ),
        (
            &["diff", "a", "b", "--threads", "1", "--threads", "2"],
            "--threads is given twice",
        ),
    ];
    for &(args, reason) in cases {
        assert_eq!(
            run(args, 64).stderr,
            diagnostic(args[0], reason),
            "{args:?}"
        );
    }
    for prefix in [&["analyze", "d", "--format=json"], &["diff", "a", "b"]] {
        for bad in ["0", "abc", "100000"] {
            let args = [prefix.as_slice(), &["--threads", bad]].concat();
            assert_eq!(
                run(&args, 64).stderr,
                diagnostic(
                    prefix[0],
                    &format!("--threads needs a supported positive whole number, not '{bad}'")
                )
            );
        }
    }
}

#[test]
fn command_and_option_names_cannot_add_lines_or_direction_marks() {
    let mut usage = run(&["help", "all"], 0).stdout;
    usage.extend_from_slice(b"veryn: unknown command 'analyse\\n\\u{2028}\\u{202e}'\n");
    assert_eq!(run(&["analyse\n\u{2028}\u{202e}"], 64).stderr, usage);
    assert_eq!(
        run(&["diff", "a", "b", "--x\t\u{2029}\u{2066}"], 64).stderr,
        diagnostic("diff", r"unknown option '--x\t\u{2029}\u{2066}'")
    );
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let out = Command::new(CLI)
            .args(["analyze", "d", "--format"])
            .arg(OsStr::from_bytes(b"\xff\n"))
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(64));
        assert!(out.stdout.is_empty());
        assert_eq!(
            out.stderr,
            diagnostic(
                "analyze",
                "--format needs one of json, summary, gcc, sarif, not '\u{fffd}\\n'"
            )
        );
    }
}

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = env::temp_dir().join(format!(
            "arguments-{}-{now}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn summary_spellings_and_ignored_pretty_have_the_same_output() {
    let dir = Sandbox::new();
    fs::write(dir.0.join("index.ts"), "export const n = 1;\n").unwrap();
    let summary = |flags: &[&str]| {
        let out = Command::new(CLI)
            .current_dir(&dir.0)
            .args(["analyze", "."])
            .args(flags)
            .output()
            .unwrap();
        assert!(
            out.status.success() && out.stderr.is_empty() && !out.stdout.is_empty(),
            "{out:?}"
        );
        out.stdout
    };
    let expected = summary(&["--format", "summary"]);
    for flags in [
        &["--format=summary"][..],
        &["--format=summary", "--pretty"],
        &["--format", "summary", "--pretty"],
    ] {
        assert_eq!(summary(flags), expected);
    }
}

// A missing input makes accepted lists stop at capture, before any output file
// can be written. Set VERYN_PREVIOUS_CLI to replay the matrix against a prior build.
#[test]
fn option_pairs_preserve_acceptance() {
    let dir = Sandbox::new();
    let previous = env::var_os("VERYN_PREVIOUS_CLI");
    for command in ["analyze", "diff"] {
        let analyze = command == "analyze";
        let mut options = vec![
            "",
            "--format json",
            "--format summary",
            "--format=json",
            "--format=summary",
            "--format",
            "--format xml",
            "--format=xml",
            "--pretty",
            "--threads 1",
            "--threads",
            "--threads abc",
            "--threads 0",
            "--formt",
        ];
        if analyze {
            options.extend([
                "--coverage",
                "--format gcc",
                "--format=gcc",
                "--format sarif",
                "--format=sarif",
                "--stats-out s",
                "--stats-out",
                "--stats-out -x",
                "--debug-shuffle-input 0",
                "--debug-shuffle-input",
                "--debug-shuffle-input bad",
            ]);
        } else {
            options.extend([
                "--before-out a",
                "--after-out b",
                "--before-out",
                "--after-out",
                "--before-out -x",
                "--after-out -x",
                "--format gcc",
            ]);
        }
        for &first in &options {
            for &second in &options {
                let mut args = vec![command, "missing"];
                if !analyze {
                    args.push("other");
                }
                args.extend(first.split_whitespace());
                args.extend(second.split_whitespace());
                let accepted = |binary: &OsStr| {
                    let out = Command::new(binary)
                        .current_dir(&dir.0)
                        .args(&args)
                        .output()
                        .unwrap();
                    assert!(out.stdout.is_empty(), "{args:?}");
                    match out.status.code() {
                        Some(1) => {
                            assert!(out.stderr.starts_with(b"veryn:"), "{args:?}: {out:?}");
                            true
                        }
                        Some(64) => false,
                        _ => panic!("{args:?}: {out:?}"),
                    }
                };
                let actual = accepted(OsStr::new(CLI));
                let new_spelling = analyze && args.contains(&"--format=summary");
                if let Some(old) = &previous {
                    let before = accepted(old);
                    assert_eq!(before, actual && !new_spelling, "{args:?}");
                }
                // Accepted pairs recorded from the previous CLI, treating the
                // new summary spelling exactly like the two-token spelling.
                let valid = if analyze {
                    let formats = [
                        "--format json",
                        "--format summary",
                        "--format=json",
                        "--format=summary",
                        "--format gcc",
                        "--format=gcc",
                        "--format sarif",
                        "--format=sarif",
                    ];
                    match first {
                        "" => matches!(second, "" | "--coverage") || formats.contains(&second),
                        "--coverage" => second.is_empty() || formats.contains(&second),
                        f if formats.contains(&f) => {
                            matches!(
                                second,
                                "" | "--coverage"
                                    | "--threads 1"
                                    | "--stats-out s"
                                    | "--debug-shuffle-input 0"
                            ) || (second == "--pretty" && !f.ends_with("gcc"))
                        }
                        _ => false,
                    }
                } else {
                    let independent = ["", "--threads 1", "--before-out a", "--after-out b"];
                    let formats = [
                        "--format json",
                        "--format summary",
                        "--format=json",
                        "--format=summary",
                    ];
                    (independent.contains(&first)
                        && independent.contains(&second)
                        && (first.is_empty() || first != second))
                        || [(first, second), (second, first)]
                            .iter()
                            .any(|&(f, other)| {
                                formats.contains(&f)
                                    && (independent.contains(&other)
                                        || (f.ends_with("json") && other == "--pretty"))
                            })
                };
                assert_eq!(actual, valid, "{args:?}");
            }
        }
    }
}

#[test]
fn repeated_options_after_format_are_rejected() {
    for option in [
        "--threads 1",
        "--stats-out out",
        "--pretty",
        "--coverage",
        "--debug-shuffle-input 0",
    ] {
        let mut args = vec!["analyze", "missing", "--format=json"];
        args.extend(option.split_whitespace());
        args.extend(option.split_whitespace());
        let flag = match option.split_whitespace().next().unwrap() {
            "--debug-shuffle-input" => "the seed",
            other => other,
        };
        assert_eq!(
            run(&args, 64).stderr,
            diagnostic("analyze", &format!("{flag} is given twice"))
        );
    }
}
