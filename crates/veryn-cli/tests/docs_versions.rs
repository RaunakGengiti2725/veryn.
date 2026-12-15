use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

const DOC: &str = include_str!("../../../docs/versions.md");
const FIXTURE: &str = "fixtures/ts/f03_alt_branch_join";
const DEEP: &str = "veryn analyze $F --format json";
const PROJECT: &str = "veryn analyze $F --coverage --format json";

// The human Phase B lane owns these paths. Add their rows when Phase B integrates.
const PHASE_B: &[&str] = &[
    "veryn-git",
    "veryn-daemon",
    "veryn-query",
    "veryn-store/src/record",
];

fn rows(section: &str) -> impl Iterator<Item = Vec<&'static str>> {
    DOC.split_once(section)
        .unwrap_or_else(|| panic!("missing section {section}"))
        .1
        .lines()
        .take_while(|line| !line.starts_with("## "))
        .filter(|line| line.starts_with("| `"))
        .map(|line| {
            line.trim_matches('|')
                .split('|')
                .map(|s| s.trim().trim_matches('`'))
                .collect()
        })
}

fn version(name: &str) -> Vec<&'static str> {
    rows("## Analysis versions")
        .find(|row| row[0] == name)
        .unwrap_or_else(|| panic!("missing {name} row"))
}

fn run(example: &str) -> Vec<u8> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_veryn"));
    command.current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
    let stats = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("versions-{}.json", std::process::id()));
    for arg in example.strip_prefix("veryn ").unwrap().split_whitespace() {
        match arg {
            "$F" => command.arg(FIXTURE),
            "$DIFF" => {
                let diff = stats.with_extension("diff.json");
                fs::write(&diff, run("veryn diff $F $F --format json")).unwrap();
                command.arg(diff)
            }
            "$OUT" => command.arg(&stats),
            _ => command.arg(arg),
        };
    }
    let out = command.output().unwrap();
    let expected = if example.starts_with("veryn diff ") {
        3
    } else {
        0
    };
    assert_eq!(out.status.code(), Some(expected), "{example}: {out:?}");
    if example.ends_with("$OUT") {
        fs::read(stats).unwrap()
    } else {
        out.stdout
    }
}

#[test]
fn docs_versions_schema_strings_match_output() {
    assert!(DOC.contains(&format!("`F={FIXTURE}`")));
    let mut outputs = BTreeMap::new();
    for row in rows("## Schemas") {
        if row[1] == "output" {
            assert!(
                outputs.insert(row[2], row[0]).is_none(),
                "duplicate {row:?}"
            );
        } else {
            assert_eq!(row[1], "internal", "{row:?}");
        }
    }
    // Only invoke known examples, never arbitrary commands from Markdown.
    for (example, field) in [
        (DEEP, "schema"),
        (PROJECT, "schema"),
        ("veryn diff $F $F --format json", "schema"),
        ("veryn review --for-agent $DIFF --format json", "schema"),
        ("veryn links fixtures/links/typescript", "schema"),
        ("veryn links --rpc fixtures/links-rpc/go", "schema"),
        ("veryn analyze $F --format json --stats-out $OUT", "schema"),
        (
            "veryn shadow fixtures/shadow/basic --bot review-bot --format json",
            "schema",
        ),
        ("veryn analyze $F --format sarif", "version"),
        ("veryn hooks init cursor --print", "version"),
        ("veryn init $F --print", "schema_version"),
    ] {
        let expected = outputs
            .remove(example)
            .unwrap_or_else(|| panic!("missing row: {example}"));
        let bytes = run(example);
        if field == "schema_version" {
            let draft = std::str::from_utf8(&bytes).unwrap();
            assert_eq!(
                draft.lines().find(|line| line.starts_with(field)),
                Some(expected),
                "{example}"
            );
        } else {
            let json: Value = serde_json::from_slice(&bytes).unwrap();
            let actual = &json[field];
            assert!(actual.is_string() || actual.is_u64(), "{example}: {field}");
            assert_eq!(
                actual.to_string().trim_matches('"'),
                expected,
                "{example}: {field}"
            );
        }
    }
    assert!(outputs.is_empty(), "untested output rows: {outputs:?}");
}

fn schema(s: &str) -> bool {
    let Some((name, digits)) = s
        .strip_prefix("veryn.")
        .or_else(|| s.strip_prefix("veryn-"))
        .and_then(|s| s.split_once('/'))
    else {
        return false;
    };
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
        && !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
}

fn children(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();
    paths
}

fn scan(root: &Path, dir: &Path, found: &mut BTreeMap<String, PathBuf>) {
    for path in children(dir) {
        let rel = path.strip_prefix(root).unwrap();
        if PHASE_B.iter().any(|skip| rel.starts_with(skip)) || path.is_symlink() {
            continue;
        }
        if path.is_dir() {
            scan(root, &path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let source = fs::read_to_string(&path).unwrap();
            for (i, _) in source.match_indices('"') {
                if let Some((literal, _)) = source[i + 1..].split_once('"')
                    && schema(literal)
                {
                    found
                        .entry(literal.to_owned())
                        .or_insert_with(|| rel.to_owned());
                }
            }
        }
    }
}

#[test]
fn docs_versions_schema_table_covers_source_literals() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut found = BTreeMap::new();
    for package in children(crates) {
        let src = package.join("src");
        if src.is_dir()
            && !PHASE_B
                .iter()
                .any(|skip| src.starts_with(crates.join(skip)))
        {
            scan(crates, &src, &mut found);
        }
    }
    let mut documented = BTreeSet::new();
    for row in rows("## Schemas").filter(|row| schema(row[0])) {
        assert!(
            documented.insert(row[0]),
            "duplicate schema row: {}",
            row[0]
        );
    }
    for (literal, path) in found {
        assert!(
            documented.remove(literal.as_str()),
            "missing {literal} from crates/{}",
            path.display()
        );
    }
    assert!(documented.is_empty(), "stale schema rows: {documented:?}");
}

#[test]
fn docs_versions_ir_version_matches_report() {
    let expected: u64 = version("ir_version")[1]
        .parse()
        .expect("numeric ir_version");
    for (example, prefix) in [(DEEP, ""), (PROJECT, "/analysis")] {
        let report: Value = serde_json::from_slice(&run(example)).unwrap();
        for field in ["/inputs/parser_ir_version", "/analyzer/ir_version"] {
            let path = format!("{prefix}{field}");
            assert_eq!(
                report.pointer(&path).and_then(Value::as_u64),
                Some(expected),
                "ir_version: {path}"
            );
        }
    }
}

#[test]
fn docs_versions_summary_version_documented() {
    let row = version("summary_version");
    assert!(
        !row[1].bytes().any(|b| b.is_ascii_digit()),
        "summary_version must not pin a number: {row:?}"
    );
    assert!(
        row[1].contains("veryn_verify::interproc::SUMMARY_VERSION")
            && row[2] == "crates/veryn-verify/src/interproc.rs",
        "missing summary_version source: {row:?}"
    );
    let current = veryn_verify::interproc::SUMMARY_VERSION;
    assert!(current >= 1);
}
