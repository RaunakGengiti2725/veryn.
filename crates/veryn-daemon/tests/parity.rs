//! The B8a contract: the daemon's document is byte-identical to the stdout of the real
//! `veryn` binary for the same directory and options.
#![cfg(unix)]

mod common;

use std::{
    env, fs,
    os::unix::fs::symlink,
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
/// honest: a binary found lying in the target directory could be stale, and under
/// `-p veryn-daemon` nothing else builds it at all. It is offline and locked: every
/// dependency was needed to compile this test.
///
/// The cost. This is a real build, not a no-op, even under `cargo test --workspace`:
/// `-p veryn-cli` unifies features differently from a workspace test build, so cargo
/// recompiles the dependencies whose features differ (about twenty crates and some
/// tens of seconds, once per target directory and toolchain). It also replaces the
/// `veryn` file in the target directory. Plain `cargo test` runs one test binary at a
/// time, so nothing else is using that file then; a runner that runs packages
/// concurrently (nextest) could catch veryn-cli's own tests mid-replacement.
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
        let (_, rest) = artifact
            .split_once(r#""executable":""#)
            .expect("cargo's message names no executable");
        PathBuf::from(json_string(rest))
    })
}

/// Decodes a JSON string body up to its closing quote. A checkout path may hold a
/// quote or a backslash, which cargo escapes.
fn json_string(body: &str) -> String {
    let mut text = String::new();
    let mut chars = body.chars();
    loop {
        match chars
            .next()
            .expect("unterminated string in cargo's message")
        {
            '"' => return text,
            '\\' => match chars
                .next()
                .expect("unterminated escape in cargo's message")
            {
                'b' => text.push('\u{8}'),
                'f' => text.push('\u{c}'),
                'n' => text.push('\n'),
                'r' => text.push('\r'),
                't' => text.push('\t'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    let unit = u32::from_str_radix(&hex, 16).expect("bad \\u escape");
                    // A surrogate pair would need two escapes; cargo writes non-ASCII
                    // characters raw, so one here is a path this helper cannot read.
                    text.push(char::from_u32(unit).expect("surrogate escape in a path"));
                }
                literal @ ('"' | '\\' | '/') => text.push(literal),
                other => panic!("unknown escape \\{other} in cargo's message"),
            },
            plain => text.push(plain),
        }
    }
}

#[test]
fn cargo_message_paths_are_unescaped() {
    assert_eq!(
        json_string(r#"/plain/veryn","fresh":true}"#),
        "/plain/veryn"
    );
    assert_eq!(
        json_string(r#"/a \"b\" c\\d\/e\u0041\tf/veryn","fresh":true}"#),
        "/a \"b\" c\\d/eA\tf/veryn"
    );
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

/// Byte equality, reporting where the two part ways instead of dumping documents.
#[track_caller]
fn assert_same(daemon: &[u8], cli: &[u8], context: &str) {
    if daemon == cli {
        return;
    }
    let at = daemon.iter().zip(cli).take_while(|(a, b)| a == b).count();
    let excerpt = |bytes: &[u8]| {
        let (from, to) = (at.saturating_sub(60), bytes.len().min(at + 60));
        String::from_utf8_lossy(&bytes[from..to]).into_owned()
    };
    panic!(
        "daemon and CLI differ for {context} at byte {at} (lengths {} and {})\n daemon: {:?}\n    cli: {:?}",
        daemon.len(),
        cli.len(),
        excerpt(daemon),
        excerpt(cli)
    );
}

fn assert_parity(socket: &Path, root: &Path) {
    for (analyze, flags) in variants(root) {
        let Response::Ok(document) = request(socket, analyze.clone()) else {
            panic!("no document for {analyze:?}");
        };
        assert_same(
            &document,
            &cli_stdout(root, &flags),
            &format!("{root:?} {flags:?}"),
        );
    }
}

/// Whatever the CLI does with `root` for `--format json`, the daemon does the same:
/// the same document on success, or the same message with the kind that is the CLI's
/// exit code. Returns that exit code.
#[track_caller]
fn assert_same_outcome(socket: &Path, root: &Path) -> i32 {
    let output = cli(root, &["--format", "json"]);
    let code = output.status.code().expect("the CLI was killed");
    match (code, request(socket, analyze(root))) {
        (0, Response::Ok(document)) => {
            assert_same(&document, &output.stdout, &format!("{root:?}"));
        }
        (1, Response::Err { kind, message }) => {
            assert!(output.stdout.is_empty());
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert_eq!(kind, ErrorKind::Runtime);
            assert_eq!(format!("veryn: {message}\n"), stderr, "{root:?}");
        }
        (code, response) => panic!("{root:?}: CLI exit {code}, daemon {response:?}"),
    }
    code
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

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The daemon holds nothing over from one request to the next: the same root, edited
/// between two requests, gets the edited tree's document.
#[test]
fn a_request_after_an_edit_reflects_the_edit() {
    let before = Path::new(FIXTURES).join("ts/f06_rebind_cold_v1");
    let after = Path::new(FIXTURES).join("ts/f06_rebind_cold_v2");
    let temp = Temp::new();
    let root = temp.0.join("project");
    copy_tree(&before, &root);
    let daemon = serve(&temp.socket(), Config::default()).unwrap();
    let ask = |format, flags: &[&str]| {
        let analyze = Analyze {
            format,
            ..analyze(&root)
        };
        let Response::Ok(document) = request(&temp.socket(), analyze) else {
            panic!("no document");
        };
        // Whatever the tree holds right now, the daemon and the CLI agree on it.
        assert_same(
            &document,
            &cli_stdout(&root, flags),
            "the tree as it is now",
        );
        document
    };
    let golden = |fixture: &Path| fs::read(fixture.join("expected.json")).unwrap();

    let first = ask(Format::JsonPretty, &["--format", "json", "--pretty"]);
    assert!(first == golden(&before));
    let first_compact = ask(Format::Json, &["--format", "json"]);

    // One import changes, and with it the verdict.
    fs::copy(
        after.join("src/workspace.ts"),
        root.join("src/workspace.ts"),
    )
    .unwrap();
    let second = ask(Format::JsonPretty, &["--format", "json", "--pretty"]);
    assert!(second != first);
    assert!(second == golden(&after));
    let text = |document: &[u8]| String::from_utf8(document.to_vec()).unwrap();
    assert!(text(&first).contains(r#""Resolved": "EstablishedUnderModel""#));
    assert!(text(&second).contains(r#""Resolved": "StaticCandidate""#));
    assert!(ask(Format::Json, &["--format", "json"]) != first_compact);

    // Deleting the policy is seen too, and so is putting everything back.
    fs::remove_file(root.join("policy.toml")).unwrap();
    let unpoliced = ask(Format::JsonPretty, &["--format", "json", "--pretty"]);
    assert!(unpoliced != second);
    copy_tree(&before, &root);
    assert!(ask(Format::JsonPretty, &["--format", "json", "--pretty"]) == first);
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
    // A policy that does not parse, and one that is a symlink to a good policy.
    let malformed = temp.0.join("malformed");
    copy_tree(Path::new(CP01), &malformed);
    fs::write(malformed.join("policy.toml"), "version = [unclosed\n").unwrap();
    let linked = temp.0.join("linked");
    copy_tree(Path::new(CP01), &linked);
    fs::remove_file(linked.join("policy.toml")).unwrap();
    symlink(
        Path::new(CP01).join("policy.toml"),
        linked.join("policy.toml"),
    )
    .unwrap();
    // A FIFO is not a directory, and must not be opened to find that out.
    let fifo = temp.0.join("fifo");
    assert!(
        Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );

    for root in [temp.0.join("missing"), file, malformed, linked, fifo] {
        assert_eq!(assert_same_outcome(&temp.socket(), &root), 1, "{root:?}");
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

/// A document far past any socket buffer: this repository's own `crates` directory,
/// the largest tree at hand, is several hundred KiB as a project report.
#[test]
fn a_large_document_matches_the_cli_byte_for_byte() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let temp = Temp::new();
    let daemon = serve(&temp.socket(), Config::default()).unwrap();
    for (format, coverage, flags) in [
        (Format::Json, false, &["--format", "json"][..]),
        (
            Format::JsonPretty,
            true,
            &["--format", "json", "--pretty", "--coverage"],
        ),
    ] {
        let analyze = Analyze {
            format,
            coverage,
            ..analyze(&root)
        };
        let Response::Ok(document) = request(&temp.socket(), analyze) else {
            panic!("no document");
        };
        assert!(document.len() > 256 << 10, "{}", document.len());
        assert_same(&document, &cli_stdout(&root, flags), "the crates directory");
    }
    daemon.shutdown();
}

#[test]
fn roots_reached_in_odd_ways_get_the_same_answer_as_the_cli() {
    let temp = Temp::new();
    let project = temp.0.join("project");
    copy_tree(Path::new(CP01), &project);
    let daemon = serve(&temp.socket(), Config::default()).unwrap();
    let Response::Ok(plain) = request(&temp.socket(), analyze(&project)) else {
        panic!("no document");
    };

    // Through a symlink, and through `..` (which the client does not fold away).
    let link = temp.0.join("link");
    symlink(&project, &link).unwrap();
    let dotted = project.join("src").join("..");
    for root in [&link, &dotted] {
        assert_eq!(assert_same_outcome(&temp.socket(), root), 0);
        assert_eq!(
            request(&temp.socket(), analyze(root)),
            Response::Ok(plain.clone())
        );
    }
    daemon.shutdown();

    // A root that holds the daemon's own socket directory: the socket and the lock
    // file are part of the tree being captured.
    let run = project.join("run");
    let inside = serve(&run.join("d.sock"), Config::default()).unwrap();
    assert_eq!(assert_same_outcome(&run.join("d.sock"), &project), 0);
    assert_eq!(assert_same_outcome(&run.join("d.sock"), &run), 0);
    inside.shutdown();
}

/// Nothing about where a tree lives reaches its document.
#[test]
fn the_same_tree_at_two_locations_gets_the_same_bytes_and_no_absolute_path() {
    let temp = Temp::new();
    let here = temp.0.join("a");
    let there = temp.0.join("somewhere").join("much").join("deeper");
    for root in [&here, &there] {
        copy_tree(&Path::new(FIXTURES).join("universal/mixed"), root);
    }
    let daemon = serve(&temp.socket(), Config::default()).unwrap();
    // The temp directory's own name appears in every absolute spelling of both roots,
    // canonical or not.
    let marker = temp.0.file_name().unwrap().to_str().unwrap().to_owned();
    for (at_here, _) in variants(&here) {
        let at_there = Analyze {
            root: there.clone(),
            ..at_here.clone()
        };
        let Response::Ok(document) = request(&temp.socket(), at_here) else {
            panic!("no document");
        };
        assert_eq!(
            request(&temp.socket(), at_there),
            Response::Ok(document.clone())
        );
        let text = String::from_utf8(document).unwrap();
        assert!(!text.contains(&marker));
        assert!(!text.contains("somewhere"));
    }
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
    // Up from wherever this test runs to the filesystem root, then down to the
    // fixture: relative, and right for any working directory.
    let cwd = env::current_dir().unwrap();
    let mut relative: PathBuf = cwd.ancestors().skip(1).map(|_| "..").collect();
    relative.push(Path::new(CP01).strip_prefix("/").unwrap());
    assert!(relative.is_relative());
    let Response::Ok(document) = request(&temp.socket(), analyze(&relative)) else {
        panic!("no document");
    };
    let expected = cli_stdout(Path::new(CP01), &["--format", "json"]);
    assert_same(&document, &expected, "a relative root");
    daemon.shutdown();
}
