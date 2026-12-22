//! The B8a contract: the daemon's document is byte-identical to the stdout of the real
//! `veryn` binary for the same directory and options.
#![cfg(unix)]

mod common;

use std::{
    env, fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Command,
    thread,
};

use common::{
    CP01, FIXTURES, Temp, analyze, assert_same, cli, cli_stdout, copy_tree,
    live::{request, stop},
    variants,
};
use veryn_daemon::{Analyze, Config, ErrorKind, Format, Response, serve};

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

/// What surrounds the deep report in the pretty document of `ts/u_parse_error_fatal`.
/// The only file with a sink call does not parse, so the sink entry matches no call, the
/// run is incomplete, and the answer is the project document with the report inside.
const BEFORE_THE_REPORT: &str = r#"{
  "schema": "veryn.analysis/1",
  "inputs": {
    "project_digest": "b3:ea7ac5ff2030223564bbacec9d603368363806da8cb6d8f017ce02f9f203788e",
    "policy_present": true,
    "policy_digest": "b3:198cc95bd39d67450a81a11ab4bcabf622320a7b5153556f71e3acdbe98e02cd",
    "policy_version": "b3:f16dd6865daf68e704d11c6f11214c1eda5dd16f9c22a21202d2898c86333e98",
    "registry_version": 1,
    "parser_version": "0.27.2",
    "grammars": {
      "bash": "0.25.1",
      "c": "0.24.2",
      "cpp": "0.23.4",
      "csharp": "0.24.0",
      "dart": "0.3.0",
      "elixir": "0.3.5",
      "go": "0.25.0",
      "java": "0.23.5",
      "javascript": "0.25.0",
      "kotlin": "1.1.0",
      "lua": "0.5.0",
      "php": "0.25.2",
      "python": "0.25.0",
      "ruby": "0.23.1",
      "rust": "0.24.2",
      "scala": "0.26.14",
      "swift": "0.7.4",
      "tsx": "0.23.2",
      "typescript": "0.23.2"
    },
    "bounds": {
      "max_bytes": 2097152,
      "max_depth": 1024,
      "max_nodes": 200000,
      "max_progress_checks": 100000,
      "max_key_bytes": 8388608
    }
  },
  "policy_status": "loaded",
  "analysis": "#;
const AFTER_THE_REPORT: &str = r#",
  "coverage": {
    "matching_available": true,
    "enumeration_complete": false,
    "lower_bound": true,
    "languages": [
      {
        "language": "typescript",
        "files": 2,
        "functions": 1,
        "sink_sites": 0,
        "unanalyzed_sink_sites": 0,
        "enumeration_complete": false
      }
    ],
    "files": [
      {
        "language": "typescript",
        "path": "src/workspace.ts",
        "status": "partial",
        "causes": [
          "ParseError"
        ],
        "diagnostics": [
          {
            "cause": "ParseError",
            "at": "src/workspace.ts:1:1"
          }
        ],
        "functions": 0,
        "sink_sites": 0,
        "unanalyzed_sink_sites": 0,
        "unmatched_calls": 0,
        "dynamic_calls": 0,
        "enumeration_complete": false
      },
      {
        "language": "typescript",
        "path": "src/z.ts",
        "status": "indexed",
        "causes": [],
        "diagnostics": [],
        "functions": 1,
        "sink_sites": 0,
        "unanalyzed_sink_sites": 0,
        "unmatched_calls": 0,
        "dynamic_calls": 0,
        "enumeration_complete": true
      }
    ],
    "functions": 1,
    "sink_sites": 0,
    "unanalyzed_sink_sites": 0,
    "unmatched_calls": 0,
    "dynamic_calls": 0,
    "excluded_dirs": [],
    "non_source": {
      "FIXTURE.md": "documentation",
      "expected.json": "oracle"
    },
    "unmatched_policy_entries": [
      {
        "kind": "sink",
        "index": 0,
        "callee": "./db.db.query",
        "reason": "no_site"
      }
    ]
  },
  "syntax_sinks": [],
  "syntax_guards": []
}
"#;

/// The whole expected document of a fixture, made from its golden report.
fn expected_document(fixture: &str, golden: &str) -> String {
    if fixture != "ts/u_parse_error_fatal" {
        return golden.to_owned();
    }
    let report = golden.trim_end().replace('\n', "\n  ");
    format!("{BEFORE_THE_REPORT}{report}{AFTER_THE_REPORT}")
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
        if let Ok(golden) = fs::read_to_string(root.join("expected.json")) {
            let expected = expected_document(fixture, &golden);
            let pretty = Analyze {
                format: Format::JsonPretty,
                ..analyze(&root)
            };
            let Response::Ok(ours) = request(&temp.socket(), pretty) else {
                panic!("no document for {fixture}");
            };
            assert_same(&ours, expected.as_bytes(), fixture);
        }
    }
    stop(daemon);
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
    stop(daemon);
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
    stop(daemon);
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
    stop(daemon);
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
    stop(daemon);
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
    stop(daemon);

    // A root that holds the daemon's own socket directory: the socket and the lock
    // file are part of the tree being captured.
    let run = project.join("run");
    let inside = serve(&run.join("d.sock"), Config::default()).unwrap();
    assert_eq!(assert_same_outcome(&run.join("d.sock"), &project), 0);
    assert_eq!(assert_same_outcome(&run.join("d.sock"), &run), 0);
    stop(inside);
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
    stop(daemon);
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
    stop(daemon);
}
