//! Parity without a socket: `analysis::document` returns the bytes the real `veryn`
//! binary prints, and fails where and how the binary fails. The daemon adds transport
//! on top of this function and nothing else, so this is the contract at its source.
#![cfg(unix)]

mod common;

use std::{fs, path::Path};

use common::{CP01, FIXTURES, Temp, analyze, assert_same, cli, cli_stdout, copy_tree, variants};
use veryn_daemon::{
    Analyze, ErrorKind, Format,
    analysis::{AnalyzeError, document},
};

fn assert_parity(root: &Path) {
    for (request, flags) in variants(root) {
        let ours = document(&request).unwrap();
        let context = format!("{root:?} {flags:?}");
        assert_same(ours.as_bytes(), &cli_stdout(root, &flags), &context);
    }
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
fn documents_match_the_cli_byte_for_byte() {
    for fixture in [
        "ts/cp01_workspace_family",
        "ts/f03_alt_branch_join",
        "ts/coverage_unlisted",
        "ts/u_opaque_call",
        "ts/u_parse_error_fatal",
        "ts/u_unresolved_sql_concat",
        "universal/mixed",
        // Every fixture as one project.
        "ts",
    ] {
        let root = Path::new(FIXTURES).join(fixture);
        assert_parity(&root);
        // Independent of the binary: the checked-in golden, where the fixture has one.
        if let Ok(golden) = fs::read_to_string(root.join("expected.json")) {
            let expected = expected_document(fixture, &golden);
            let pretty = Analyze {
                format: Format::JsonPretty,
                ..analyze(&root)
            };
            let ours = document(&pretty).unwrap();
            assert_same(ours.as_bytes(), expected.as_bytes(), fixture);
        }
    }
}

#[test]
fn a_directory_without_a_policy_and_an_empty_one_match_the_cli() {
    let temp = Temp::new();
    let root = temp.0.join("project");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/a.ts"), "export function f() { return 1; }\n").unwrap();
    assert_eq!(cli(&root, &["--format", "json"]).status.code(), Some(0));
    assert_parity(&root);
    let empty = temp.0.join("empty");
    fs::create_dir(&empty).unwrap();
    assert_parity(&empty);
}

#[test]
fn failures_are_the_clis_failures() {
    let temp = Temp::new();
    let file = temp.0.join("file");
    fs::write(&file, "").unwrap();
    let malformed = temp.0.join("malformed");
    copy_tree(Path::new(CP01), &malformed);
    fs::write(malformed.join("policy.toml"), "version = [unclosed\n").unwrap();

    // What the CLI reports at run time (exit 1), with the same words.
    for root in [temp.0.join("missing"), file, malformed] {
        let output = cli(&root, &["--format", "json"]);
        assert_eq!(output.status.code(), Some(1), "{root:?}");
        assert!(output.stdout.is_empty());
        let error = document(&analyze(&root)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Runtime);
        assert_eq!(
            format!("veryn: {error}\n"),
            String::from_utf8(output.stderr).unwrap(),
            "{root:?}"
        );
    }

    // What the CLI refuses while parsing its arguments (exit 64).
    for threads in [0, usize::MAX] {
        let count = threads.to_string();
        let output = cli(Path::new(CP01), &["--format", "json", "--threads", &count]);
        assert_eq!(output.status.code(), Some(64));
        let request = Analyze {
            threads: Some(threads),
            ..analyze(CP01)
        };
        let error = document(&request).unwrap_err();
        assert!(matches!(error, AnalyzeError::Threads(n) if n == threads));
        assert_eq!(error.kind(), ErrorKind::Usage);
        assert_eq!(error.to_string(), format!("invalid worker count {threads}"));
    }

    // A relative root means nothing to a function with no client behind it.
    for root in ["", "fixtures", "./x", "../x"] {
        let error = document(&analyze(root)).unwrap_err();
        assert!(matches!(error, AnalyzeError::RelativeRoot), "{root:?}");
        assert_eq!(error.kind(), ErrorKind::Usage);
        assert_eq!(error.to_string(), "root must be an absolute path");
    }
    assert_eq!(ErrorKind::Runtime as u8, 1);
    assert_eq!(ErrorKind::Usage as u8, 64);
}
