//! The B8a contract: the daemon's document is byte-identical to the stdout of the real
//! `veryn` binary for the same directory and options.
#![cfg(unix)]

mod common;

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::OnceLock,
    thread,
};

use common::{CP01, Temp, analyze, request};
use veryn_daemon::{Analyze, Config, ErrorKind, Format, Response, serve};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures");

/// The `veryn` binary, built by the cargo that is running this test.
///
/// `CARGO_BIN_EXE_veryn` exists only for the package that owns the binary, and a
/// binary-only package cannot be a dev-dependency. Asking cargo keeps the comparison
/// honest under `-p veryn-daemon` too, where nothing else would have built the binary
/// or rebuilt a stale one. Under `--workspace` the build is already fresh. It is
/// offline and locked: every dependency was needed to compile this test.
fn veryn() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let mut build = Command::new(cargo);
        build
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["build", "--locked", "--offline", "--message-format=json"])
            .args(["-p", "veryn-cli", "--bin", "veryn"])
            .stderr(Stdio::inherit());
        if !cfg!(debug_assertions) {
            build.arg("--release");
        }
        let output = build.output().unwrap();
        assert!(output.status.success(), "could not build the veryn binary");
        let messages = String::from_utf8(output.stdout).unwrap();
        let artifact = messages
            .lines()
            .find(|line| line.contains(r#""name":"veryn""#) && line.contains(r#""kind":["bin"]"#))
            .expect("cargo reported no veryn binary");
        let (_, rest) = artifact.split_once(r#""executable":""#).unwrap();
        let (path, _) = rest.split_once('"').unwrap();
        assert!(!path.contains('\\'), "escaped path from cargo: {path}");
        PathBuf::from(path)
    })
}

fn cli(root: &Path, flags: &[&str]) -> Output {
    Command::new(veryn())
        .arg("analyze")
        .arg(root)
        .args(flags)
        .output()
        .unwrap()
}

fn cli_stdout(root: &Path, flags: &[&str]) -> Vec<u8> {
    let output = cli(root, flags);
    assert!(output.status.success(), "{root:?} {flags:?}: {output:?}");
    assert!(!output.stdout.is_empty());
    output.stdout
}

/// Every option combination the daemon accepts, with the CLI flags that mean the same.
fn variants(root: &Path) -> Vec<(Analyze, Vec<&'static str>)> {
    let mut variants = Vec::new();
    for (format, pretty) in [(Format::Json, false), (Format::JsonPretty, true)] {
        for coverage in [false, true] {
            for (threads, count) in [(None, ""), (Some(1), "1"), (Some(3), "3")] {
                let mut flags = vec!["--format", "json"];
                if pretty {
                    flags.push("--pretty");
                }
                if coverage {
                    flags.push("--coverage");
                }
                if threads.is_some() {
                    flags.extend(["--threads", count]);
                }
                let request = Analyze {
                    root: root.to_owned(),
                    format,
                    coverage,
                    threads,
                };
                variants.push((request, flags));
            }
        }
    }
    variants
}

fn assert_parity(socket: &Path, root: &Path) {
    for (analyze, flags) in variants(root) {
        let Response::Ok(document) = request(socket, analyze.clone()) else {
            panic!("no document for {analyze:?}");
        };
        assert!(
            document == cli_stdout(root, &flags),
            "daemon and CLI differ for {root:?} {flags:?}"
        );
    }
}

#[test]
fn fixture_documents_match_the_cli_byte_for_byte() {
    let temp = Temp::new();
    let daemon = serve(&temp.socket(), Config::default()).unwrap();
    for fixture in [
        "ts/cp01_workspace_family",
        "ts/f03_alt_branch_join",
        "ts/coverage_unlisted",
        "ts/u_opaque_call",
        "ts/u_parse_error_fatal",
        "ts/u_unresolved_sql_concat",
        "universal/mixed",
    ] {
        let root = Path::new(FIXTURES).join(fixture);
        assert_parity(&temp.socket(), &root);

        // Independent of the binary: the checked-in golden, where the fixture has one.
        if let Ok(expected) = fs::read(root.join("expected.json")) {
            let pretty = Analyze {
                format: Format::JsonPretty,
                ..analyze(&root)
            };
            assert!(
                request(&temp.socket(), pretty) == Response::Ok(expected),
                "{fixture}"
            );
        }
    }
    daemon.shutdown();
}

#[test]
fn options_change_the_document_and_thread_counts_do_not() {
    let temp = Temp::new();
    let daemon = serve(&temp.socket(), Config::default()).unwrap();
    let ask = |format, coverage, threads| {
        let analyze = Analyze {
            root: PathBuf::from(CP01),
            format,
            coverage,
            threads,
        };
        match request(&temp.socket(), analyze) {
            Response::Ok(document) => document,
            other => panic!("{other:?}"),
        }
    };
    let compact = ask(Format::Json, false, None);
    let pretty = ask(Format::JsonPretty, false, None);
    let coverage = ask(Format::Json, true, None);
    assert_ne!(compact, pretty);
    assert_ne!(compact, coverage);
    assert_ne!(pretty, coverage);
    for threads in [1, 2, 5, 16] {
        assert_eq!(ask(Format::Json, false, Some(threads)), compact);
        assert_eq!(ask(Format::Json, true, Some(threads)), coverage);
    }
    daemon.shutdown();
}

#[test]
fn a_directory_without_a_policy_gets_the_same_report_as_the_cli() {
    let temp = Temp::new();
    let root = temp.0.join("project");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/a.ts"), "export function f() { return 1; }\n").unwrap();
    assert_eq!(cli(&root, &["--format", "json"]).status.code(), Some(0));

    let daemon = serve(&temp.socket(), Config::default()).unwrap();
    assert_parity(&temp.socket(), &root);
    // An empty directory is a project too.
    let empty = temp.0.join("empty");
    fs::create_dir(&empty).unwrap();
    assert_parity(&temp.socket(), &empty);
    daemon.shutdown();
}

#[test]
fn failures_carry_the_cli_exit_code_and_message_and_no_document() {
    let temp = Temp::new();
    let daemon = serve(&temp.socket(), Config::default()).unwrap();
    let file = temp.0.join("file");
    fs::write(&file, "").unwrap();
    for root in [temp.0.join("missing"), file] {
        let output = cli(&root, &["--format", "json"]);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8(output.stderr).unwrap();
        let message = stderr.strip_prefix("veryn: ").unwrap().trim_end();
        assert_eq!(
            request(&temp.socket(), analyze(&root)),
            Response::Err {
                kind: ErrorKind::Runtime,
                message: message.to_owned(),
            }
        );
    }

    // What the CLI refuses as usage (exit 64) is a usage error here.
    let root = Path::new(CP01);
    for threads in [0, usize::MAX] {
        let count = threads.to_string();
        let output = cli(root, &["--format", "json", "--threads", &count]);
        assert_eq!(output.status.code(), Some(64));
        let analyze = Analyze {
            threads: Some(threads),
            ..analyze(root)
        };
        assert_eq!(
            request(&temp.socket(), analyze),
            Response::Err {
                kind: ErrorKind::Usage,
                message: format!("invalid worker count {threads}"),
            }
        );
    }
    assert_eq!(ErrorKind::Runtime as u8, 1);
    assert_eq!(ErrorKind::Usage as u8, 64);
    daemon.shutdown();
}

#[test]
fn concurrent_clients_all_get_the_cli_bytes() {
    let temp = Temp::new();
    let daemon = serve(&temp.socket(), Config::default()).unwrap();
    let roots = [
        PathBuf::from(CP01),
        Path::new(FIXTURES).join("universal/mixed"),
    ];
    let expected: Vec<_> = roots
        .iter()
        .map(|root| cli_stdout(root, &["--format", "json"]))
        .collect();
    assert_ne!(expected[0], expected[1]);
    thread::scope(|scope| {
        for client in 0..16 {
            let (socket, roots, expected) = (temp.socket(), &roots, &expected);
            scope.spawn(move || {
                for round in 0..4 {
                    // Interleave two roots and several widths across the clients.
                    let which = (client + round) % 2;
                    let analyze = Analyze {
                        threads: [None, Some(1), Some(4)][(client + round) % 3],
                        ..analyze(&roots[which])
                    };
                    let response = request(&socket, analyze);
                    assert!(response == Response::Ok(expected[which].clone()));
                }
            });
        }
    });
    daemon.shutdown();
}

#[test]
fn a_relative_root_is_resolved_by_the_client_against_its_own_directory() {
    let temp = Temp::new();
    let daemon = serve(&temp.socket(), Config::default()).unwrap();
    // Tests run in the package directory.
    let relative = Path::new("../../fixtures/ts/cp01_workspace_family");
    let Response::Ok(document) = request(&temp.socket(), analyze(relative)) else {
        panic!("no document");
    };
    assert!(document == cli_stdout(Path::new(CP01), &["--format", "json"]));
    daemon.shutdown();
}
