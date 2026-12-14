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

#[test]
fn cargo_message_paths_are_unescaped() {
    assert_eq!(
        common::json_string(r#"/plain/veryn","fresh":true}"#),
        "/plain/veryn"
    );
    assert_eq!(
        common::json_string(r#"/a \"b\" c\\d\/eA\tf/veryn","fresh":true}"#),
        "/a \"b\" c\\d/eA\tf/veryn"
    );
}

fn assert_parity(root: &Path) {
    for (request, flags) in variants(root) {
        let ours = document(&request).unwrap();
        let context = format!("{root:?} {flags:?}");
        assert_same(ours.as_bytes(), &cli_stdout(root, &flags), &context);
    }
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
        if let Ok(expected) = fs::read(root.join("expected.json")) {
            let pretty = Analyze {
                format: Format::JsonPretty,
                ..analyze(&root)
            };
            assert_same(document(&pretty).unwrap().as_bytes(), &expected, fixture);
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

/// Nothing is kept between calls: the same root, edited, gives the edited tree's
/// document.
#[test]
fn a_call_after_an_edit_reflects_the_edit() {
    let before = Path::new(FIXTURES).join("ts/f06_rebind_cold_v1");
    let after = Path::new(FIXTURES).join("ts/f06_rebind_cold_v2");
    let temp = Temp::new();
    let root = temp.0.join("project");
    copy_tree(&before, &root);
    let pretty = Analyze {
        format: Format::JsonPretty,
        ..analyze(&root)
    };
    let golden = |fixture: &Path| fs::read(fixture.join("expected.json")).unwrap();

    let first = document(&pretty).unwrap();
    assert_same(first.as_bytes(), &golden(&before), "before the edit");
    fs::copy(
        after.join("src/workspace.ts"),
        root.join("src/workspace.ts"),
    )
    .unwrap();
    let second = document(&pretty).unwrap();
    assert_ne!(first, second);
    assert_same(second.as_bytes(), &golden(&after), "after the edit");
    let flags = ["--format", "json", "--pretty"];
    assert_same(
        second.as_bytes(),
        &cli_stdout(&root, &flags),
        "the edited tree",
    );
    assert!(first.contains(r#""Resolved": "EstablishedUnderModel""#));
    assert!(second.contains(r#""Resolved": "StaticCandidate""#));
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
