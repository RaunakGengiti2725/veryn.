//! Exercise the real binary and independently parse the wire format.
use serde::Deserialize;
use std::{
    path::Path,
    process::{Command, Output},
};
use veryn_core::{
    canon::{to_compact_document, to_pretty_document},
    id::RepoPath,
    snapshot::Language,
};
use veryn_store::capture::{self, CaptureOptions};
use veryn_verify::cold;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/basic");

fn invoke(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_veryn"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn usage_errors_never_write_stdout() {
    for args in [
        &["--json", "extra"][..],
        &["analyze"],
        &["analyze", ROOT, "--format", "xml"],
        &["analyze", ROOT, "--format", "json", "--extra"],
        &["analyze", ROOT, "--format", "json", "--pretty", "--pretty"],
        &["analyze", ROOT, "--format", "summary", "--extra"],
        &[
            "analyze", ROOT, "--format", "summary", "--pretty", "--pretty",
        ],
        &["analyze", ROOT, "--format", "json", "--format", "summary"],
        &["analyze", ROOT, "--format", "summary", "--format", "json"],
        &["analyze", ROOT, "--pretty", "--format", "summary"],
        &["analyze", ROOT, "--pretty", "--format", "json"],
    ] {
        let out = invoke(args);
        assert_eq!(out.status.code(), Some(64));
        assert!(out.stdout.is_empty());
        assert!(out.stderr.starts_with(b"usage:"));
    }
}

#[test]
fn missing_directory_is_a_runtime_error() {
    for format in ["json", "summary"] {
        let out = invoke(&["analyze", &format!("{ROOT}/absent"), "--format", format]);
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        assert!(out.stderr.starts_with(b"veryn:"));
    }
}

#[test]
fn summary_uses_the_policy_and_symbols_of_the_selected_project() {
    let expected = "\
veryn. summary v0
obligations=3 established=1 static_candidate=1 unknown=1 conflict=0 unresolved=0
EstablishedUnderModel a.ts::saveItem sink=save#0 at=a.ts:10:3 need=Allowed(user#0,save,item#0)
  via: check#0 at=a.ts:9:3 Checked(user#0,item#0)
StaticCandidate a.ts::saveOther sink=save#0 at=a.ts:5:3 need=Allowed(user#0,save,other#0)
  witness: entry -> sink (no branches)
  missing: no derivation for other#0; check#0 at=a.ts:4:3 covers item#0
Unknown(DynamicCall) a.ts::saveUnknown sink=save#0 at=a.ts:15:3 need=Allowed(user#0,save,item#0)
  taint: DynamicCall at=a.ts:14:3 reaches item#0,user#0
coverage files=2 skipped=0 excluded_dirs=0 functions=6 complete=5 partial=1 unknown=0 unmodeled_sinks=0
";
    for out in [
        invoke(&["analyze", ROOT, "--format", "summary"]),
        invoke(&["analyze", ROOT, "--format", "summary", "--pretty"]),
    ] {
        assert_eq!(out.status.code(), Some(0));
        assert!(out.stderr.is_empty());
        assert_eq!(out.stdout, expected.as_bytes());
    }
}

#[derive(Deserialize)]
struct Document {
    schema: String,
    analyzer: Analyzer,
    inputs: Inputs,
    obligations: Vec<Finding>,
    functions: Vec<Function>,
    coverage: Inventory,
}
#[derive(Deserialize)]
struct Analyzer {
    ir_version: u32,
}
#[derive(Deserialize)]
struct Inputs {
    parser_ir_version: u32,
    resolver_config_hash: String,
    package_resolution_hash: String,
    framework_pack_versions: Vec<String>,
    rule_versions: Vec<String>,
}
#[derive(Deserialize)]
struct Inventory {
    files: Vec<String>,
    skipped_files: Vec<serde::de::IgnoredAny>,
}
#[derive(Deserialize)]
struct Function {
    key: Key,
}
#[derive(Deserialize)]
struct Key {
    qualified_symbol: String,
}
#[derive(Deserialize)]
struct Finding {
    slice_root: Key,
    site: Site,
    state: State,
    evidence: Vec<Item>,
    taints: Vec<Taint>,
}
#[derive(Deserialize)]
struct Site {
    at: String,
}
#[derive(Deserialize, Debug, PartialEq)]
enum State {
    Resolved(String),
    Unknown(Vec<String>),
}
#[derive(Deserialize)]
struct Item {
    class: String,
    checker: String,
    inputs_digest: String,
    fact_origins: Vec<Site>,
    near_misses: Vec<Miss>,
    path_witness: Option<serde::de::IgnoredAny>,
}
#[derive(Deserialize)]
struct Miss {
    at: String,
    covers: String,
}
#[derive(Deserialize)]
struct Taint {
    at: String,
    reached: Vec<String>,
}

fn inspect(bytes: &[u8], inputs_digest: &str) {
    let report: Document = serde_json::from_slice(bytes).unwrap();
    assert_eq!(report.schema, "veryn.analysis/0");
    assert_eq!(report.analyzer.ir_version, 2);
    assert_eq!(report.inputs.parser_ir_version, report.analyzer.ir_version);
    assert_eq!(report.inputs.resolver_config_hash, "none");
    assert_eq!(report.inputs.package_resolution_hash, "none");
    assert!(report.inputs.framework_pack_versions.is_empty());
    assert_eq!(report.inputs.rule_versions, ["perm-dataflow/0"]);
    assert_eq!(report.coverage.files, ["a.ts", "b.ts"]);
    assert!(report.coverage.skipped_files.is_empty());
    assert_eq!(
        report
            .functions
            .iter()
            .map(|f| f.key.qualified_symbol.as_str())
            .collect::<Vec<_>>(),
        [
            "saveItem",
            "saveOther",
            "saveUnknown",
            "check",
            "load",
            "save"
        ]
    );
    let [proof, miss, unknown] = report.obligations.as_slice() else {
        panic!("expected three obligations")
    };
    for (obligation, symbol, class, line) in [
        (proof, "saveItem", "EstablishedUnderModel", 10),
        (miss, "saveOther", "StaticCandidate", 5),
        (unknown, "saveUnknown", "Unknown", 15),
    ] {
        assert_eq!(obligation.slice_root.qualified_symbol, symbol);
        assert_eq!(obligation.site.at, format!("a.ts:{line}:3"));
        assert_eq!(obligation.evidence.len(), 1);
        assert_eq!(obligation.evidence[0].class, class);
        assert_eq!(
            obligation.evidence[0].checker,
            report.inputs.rule_versions[0]
        );
        assert_eq!(obligation.evidence[0].inputs_digest, inputs_digest);
    }
    assert_eq!(proof.state, State::Resolved("EstablishedUnderModel".into()));
    assert_eq!(proof.evidence[0].fact_origins[0].at, "a.ts:9:3");
    assert_eq!(miss.state, State::Resolved("StaticCandidate".into()));
    assert_eq!(miss.evidence[0].near_misses[0].at, "a.ts:4:3");
    assert_eq!(miss.evidence[0].near_misses[0].covers, "item#0");
    assert!(miss.evidence[0].path_witness.is_some());
    assert_eq!(unknown.state, State::Unknown(vec!["DynamicCall".into()]));
    assert!(unknown.evidence[0].path_witness.is_none());
    assert!(
        unknown
            .taints
            .iter()
            .any(|t| t.at == "a.ts:14:3" && t.reached == ["item#0", "user#0"])
    );
}

#[test]
fn two_files_both_encodings_are_canonical_and_repeatable() {
    let options = CaptureOptions::with_analyzed([("ts", Language::TypeScript)]);
    let snapshot = capture::from_dir(
        Path::new(ROOT),
        &RepoPath::new("policy.toml").unwrap(),
        &options,
    )
    .unwrap();
    let report = cold::analyze(&snapshot).unwrap();
    let inputs_digest = report.inputs.digest().to_string();
    for (pretty, expected) in [
        (false, to_compact_document(&report)),
        (true, to_pretty_document(&report)),
    ] {
        let mut args = vec!["analyze", ROOT, "--format", "json"];
        if pretty {
            args.push("--pretty");
        }
        for _ in 0..2 {
            let out = invoke(&args);
            assert_eq!(out.status.code(), Some(0));
            assert!(out.stderr.is_empty());
            assert_eq!(out.stdout, expected.as_bytes());
            assert!(!expected.contains(ROOT));
            assert!(expected.ends_with('\n') && !expected.ends_with("\n\n"));
            assert_eq!(expected.lines().count() > 1, pretty);
            inspect(&out.stdout, &inputs_digest);
        }
    }
}

#[test]
fn invalid_parallel_options_are_usage_errors_and_seed_stays_hidden() {
    for flags in [
        &["--threads"][..],
        &["--debug-shuffle-input"],
        &["--threads", "0"],
        &["--threads", "18446744073709551615"],
        &["--threads", "1", "--threads", "2"],
        &[
            "--debug-shuffle-input",
            "1",
            "--pretty",
            "--debug-shuffle-input",
            "0",
        ],
        &["--threads=2"],
        &["--debug-shuffle-input=1"],
        &["--threads", "--pretty"],
        &["--pretty", "--threads", "1", "extra"],
    ] {
        reject_flags(flags);
    }
    for flag in ["--threads", "--debug-shuffle-input"] {
        for value in [
            "",
            " 1",
            "-1",
            "+1",
            "1.0",
            "1_0",
            "１２",
            "18446744073709551616",
        ] {
            reject_flags(&[flag, value]);
        }
        for misplaced in [
            ["analyze", ROOT, flag, "1", "--format", "json"],
            ["analyze", ROOT, "--format", flag, "1", "json"],
        ] {
            let output = invoke(&misplaced);
            assert_eq!(output.status.code(), Some(64));
            assert!(output.stdout.is_empty());
        }
    }
}

fn reject_flags(flags: &[&str]) {
    let mut args = vec!["analyze", ROOT, "--format", "json"];
    args.extend_from_slice(flags);
    let output = invoke(&args);
    assert_eq!(output.status.code(), Some(64), "{args:?}");
    assert!(output.stdout.is_empty());
    let usage = String::from_utf8(output.stderr).unwrap();
    assert!(usage.starts_with("usage:") && usage.contains("--threads"));
    assert!(!usage.contains("debug-shuffle"));
}

#[test]
fn parallel_flags_preserve_each_encoding_and_run_errors() {
    for format in ["json", "summary"] {
        for pretty in [false, true] {
            let mut base = vec!["analyze", ROOT, "--format", format];
            if pretty {
                base.push("--pretty");
            }
            let reference = invoke(&base);
            assert!(reference.status.success() && !reference.stdout.is_empty());
            let mut flagged = vec![
                "analyze",
                ROOT,
                "--format",
                format,
                "--debug-shuffle-input",
                "18446744073709551615",
            ];
            if pretty {
                flagged.push("--pretty");
            }
            flagged.extend(["--threads", "02"]);
            let actual = invoke(&flagged);
            assert_eq!(actual.status.code(), Some(0));
            assert!(actual.stderr.is_empty());
            assert_eq!(actual.stdout, reference.stdout);
        }
    }
    let missing = invoke(&[
        "analyze",
        &format!("{ROOT}/absent"),
        "--format",
        "summary",
        "--threads",
        "8",
        "--debug-shuffle-input",
        "0",
    ]);
    assert_eq!(missing.status.code(), Some(1));
    assert!(missing.stdout.is_empty() && missing.stderr.starts_with(b"veryn:"));
}
