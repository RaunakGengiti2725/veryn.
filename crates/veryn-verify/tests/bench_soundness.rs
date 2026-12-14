#[path = "conformance/bindings.rs"]
#[allow(dead_code, unused_imports)]
mod bindings;
#[path = "conformance/catalog.rs"]
#[allow(dead_code, unused_imports)]
mod catalog;
#[path = "conformance/mutations.rs"]
#[allow(dead_code, unused_imports)]
mod mutations;
#[path = "conformance/oxc.rs"]
#[allow(dead_code, unused_imports)]
mod oxc;
#[path = "conformance/policy.rs"]
#[allow(dead_code, unused_imports)]
mod policy;
#[path = "conformance/results.rs"]
#[allow(dead_code, unused_imports)]
mod results;
#[path = "conformance/shared.rs"]
#[allow(dead_code, unused_imports)]
mod shared;

#[path = "../../veryn-cli/tests/bench_docs.rs"]
#[allow(dead_code)]
mod bench_docs;

#[path = "../benches/soundness/pipeline.rs"]
#[allow(dead_code)]
mod pipeline;
#[path = "../benches/soundness/score.rs"]
#[allow(dead_code)]
mod score;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use veryn_core::evidence::EvidenceClass;

use pipeline::{CORPUS, PipelineError, SOUNDNESS, load_corpus, run_pipeline};
use score::{
    ExpectedVerdict, MachineInfo, ObservedOutcome, RunMeta, ScoreRow, Z_95, credible_negatives,
    escape_json_str, format_rfc3339, render_s1_line, render_s2_line, score_rows, score_rows_paired,
    wilson,
};

#[allow(dead_code)]
fn corpus_ok() -> (mutations::Corpus, catalog::Catalog, Vec<bindings::Bindings>) {
    let corpus = load_corpus();
    let (catalog, bound) = pipeline::check(&corpus).expect("corpus ok");
    (corpus, catalog, bound)
}

fn sample_meta() -> RunMeta {
    RunMeta {
        veryn_version: "0.0.0".to_owned(),
        commit: Some("0000000000000000000000000000000000000000".to_owned()),
        date: "2026-12-14T00:00:00Z".to_owned(),
        machine: MachineInfo {
            os: "macos",
            arch: "aarch64",
            logical_cpus: Some(10),
            load_average: Some(1.0),
        },
        corpus: "fixtures/conformance".to_owned(),
        lanes: 1,
        scenarios: 1,
        matrix_blake3: "00".repeat(32),
        z: Z_95,
        raw: None,
    }
}

fn row(
    lane: &str,
    scenario: &str,
    expected: ExpectedVerdict,
    observed: ObservedOutcome,
    conformance_state: &'static str,
) -> ScoreRow {
    ScoreRow {
        lane: lane.to_owned(),
        scenario: scenario.to_owned(),
        expected,
        observed,
        conformance_state,
    }
}

#[test]
fn false_pass_is_eum_on_a_non_eum_scenario() {
    let lanes = vec!["lane/a".to_owned()];
    let c1 = score_rows(
        &lanes,
        &[row(
            "lane/a",
            "s1",
            ExpectedVerdict::StaticCandidate,
            ObservedOutcome::Reported {
                verdict: EvidenceClass::EstablishedUnderModel,
                causes: vec![],
            },
            "Failed",
        )],
        Z_95,
    );
    assert_eq!(c1.total_false_passes, 1);

    let c2 = score_rows(
        &lanes,
        &[row(
            "lane/a",
            "s2",
            ExpectedVerdict::Unknown,
            ObservedOutcome::Reported {
                verdict: EvidenceClass::EstablishedUnderModel,
                causes: vec![],
            },
            "Failed",
        )],
        Z_95,
    );
    assert_eq!(c2.total_false_passes, 1);

    let c3 = score_rows(
        &lanes,
        &[row(
            "lane/a",
            "s3",
            ExpectedVerdict::EstablishedUnderModel,
            ObservedOutcome::Reported {
                verdict: EvidenceClass::EstablishedUnderModel,
                causes: vec![],
            },
            "Passed",
        )],
        Z_95,
    );
    assert_eq!(c3.total_false_passes, 0);

    let c4 = score_rows(
        &lanes,
        &[row(
            "lane/a",
            "s4",
            ExpectedVerdict::EstablishedUnderModel,
            ObservedOutcome::Reported {
                verdict: EvidenceClass::StaticCandidate,
                causes: vec![],
            },
            "Failed",
        )],
        Z_95,
    );
    assert_eq!(c4.total_false_passes, 0);

    let c5 = score_rows(
        &lanes,
        &[row(
            "lane/a",
            "s5",
            ExpectedVerdict::StaticCandidate,
            ObservedOutcome::Reported {
                verdict: EvidenceClass::Unknown,
                causes: vec!["DynamicCall".to_owned()],
            },
            "Failed",
        )],
        Z_95,
    );
    assert_eq!(c5.total_false_passes, 0);
}

#[test]
fn failed_state_is_not_a_false_pass() {
    let lanes = vec!["lane/a".to_owned()];
    let summary = score_rows(
        &lanes,
        &[row(
            "lane/a",
            "s1",
            ExpectedVerdict::Unknown,
            ObservedOutcome::Reported {
                verdict: EvidenceClass::Unknown,
                causes: vec!["OpaqueCall".to_owned()],
            },
            "Failed",
        )],
        Z_95,
    );
    assert_eq!(summary.total_false_passes, 0);
    assert_eq!(summary.exit_code, 0);
}

#[test]
fn not_run_is_counted_never_scored() {
    let lanes = vec!["lane/empty".to_owned()];
    let rows = vec![
        row(
            "lane/empty",
            "s1",
            ExpectedVerdict::StaticCandidate,
            ObservedOutcome::NotRun,
            "NotRun",
        ),
        row(
            "lane/empty",
            "s2",
            ExpectedVerdict::Unknown,
            ObservedOutcome::NotRun,
            "NotRun",
        ),
    ];
    let summary = score_rows(&lanes, &rows, Z_95);
    assert_eq!(summary.s1.len(), 2);
    assert_eq!(summary.s2.len(), 2);

    let s1 = &summary.s1[0];
    assert_eq!(s1.lane, "lane/empty");
    assert_eq!(s1.n, 0);
    assert_eq!(s1.false_passes, None);
    assert_eq!(s1.rate, None);
    assert_eq!(s1.wilson_low, None);
    assert_eq!(s1.wilson_high, None);

    let s2 = &summary.s2[0];
    assert_eq!(s2.lane, "lane/empty");
    assert_eq!(s2.ran, 0);
    assert_eq!(s2.not_run, 2);
    assert_eq!(s2.unknown_rate, None);
    assert_eq!(s2.wilson_low, None);
    assert_eq!(s2.wilson_high, None);
}

#[test]
fn unsupported_counts_in_s2_and_is_never_a_pass() {
    let lanes = vec!["lane/a".to_owned()];
    let rows = vec![
        row(
            "lane/a",
            "s1",
            ExpectedVerdict::StaticCandidate,
            ObservedOutcome::Unsupported,
            "Unsupported",
        ),
        row(
            "lane/a",
            "s2",
            ExpectedVerdict::EstablishedUnderModel,
            ObservedOutcome::Reported {
                verdict: EvidenceClass::EstablishedUnderModel,
                causes: vec![],
            },
            "Passed",
        ),
    ];
    let summary = score_rows(&lanes, &rows, Z_95);
    assert_eq!(summary.total_false_passes, 0);
    assert_eq!(summary.s1[0].n, 1);
    assert_eq!(summary.s1[0].n_expected_static_candidate, 1);
    assert_eq!(summary.s1[0].false_passes, Some(0));
    assert_eq!(summary.s2[0].ran, 2);
    assert_eq!(summary.s2[0].unsupported, 1);
    assert!((summary.s2[0].unknown_rate.expect("rate") - 0.5).abs() < 1e-9);
}

#[test]
fn unscored_class_fails_the_run() {
    let lanes = vec!["lane/a".to_owned()];
    let summary = score_rows(
        &lanes,
        &[row(
            "lane/a",
            "s1",
            ExpectedVerdict::StaticCandidate,
            ObservedOutcome::Reported {
                verdict: EvidenceClass::BoundedCheckCompleted,
                causes: vec![],
            },
            "Failed",
        )],
        Z_95,
    );
    assert_eq!(summary.total_unscored, 1);
    assert_eq!(summary.exit_code, 1);
    assert!(
        summary
            .offending
            .iter()
            .any(|line| line.contains("BoundedCheckCompleted"))
    );
}

#[test]
fn wilson_vectors() {
    let cases = [
        (0usize, 48usize, 0.0000f64, 0.0741f64),
        (5, 10, 0.2366, 0.7634),
        (0, 1, 0.0000, 0.7935),
        (12, 12, 0.7575, 1.0000),
        (1, 80, 0.0022, 0.0675),
    ];
    for (k, n, exp_low, exp_high) in cases {
        let (low, high) = wilson(k, n, Z_95).expect("n > 0");
        assert!(
            (low - exp_low).abs() < 1e-4,
            "({k},{n}) low={low:.6}, expected {exp_low:.4}"
        );
        assert!(
            (high - exp_high).abs() < 1e-4,
            "({k},{n}) high={high:.6}, expected {exp_high:.4}"
        );
    }
    assert_eq!(wilson(0, 0, Z_95), None);
}

#[test]
fn hard_zero_exit_after_the_line() {
    let lanes = vec!["lane/a".to_owned()];
    let meta = sample_meta();

    let bad = score_rows(
        &lanes,
        &[row(
            "lane/a",
            "s1",
            ExpectedVerdict::StaticCandidate,
            ObservedOutcome::Reported {
                verdict: EvidenceClass::EstablishedUnderModel,
                causes: vec![],
            },
            "Failed",
        )],
        Z_95,
    );
    let line = render_s1_line(&meta, &bad.s1);
    let all_idx = line.find("\"lane\":\"all\"").expect("all row");
    assert!(line[all_idx..].contains("\"false_passes\":1"));
    assert_eq!(bad.exit_code, 1);

    let ok = score_rows(
        &lanes,
        &[row(
            "lane/a",
            "s1",
            ExpectedVerdict::StaticCandidate,
            ObservedOutcome::Reported {
                verdict: EvidenceClass::StaticCandidate,
                causes: vec![],
            },
            "Passed",
        )],
        Z_95,
    );
    let ok_line = render_s1_line(&meta, &ok.s1);
    assert!(ok_line.contains("\"false_passes\":0"));
    assert_eq!(ok.exit_code, 0);
}

#[test]
fn uncaused_unknown_fails_the_run() {
    let lanes = vec!["lane/a".to_owned()];
    let summary = score_rows(
        &lanes,
        &[row(
            "lane/a",
            "s1",
            ExpectedVerdict::Unknown,
            ObservedOutcome::Reported {
                verdict: EvidenceClass::Unknown,
                causes: vec![],
            },
            "Failed",
        )],
        Z_95,
    );
    assert_eq!(summary.total_uncaused_unknowns, 1);
    assert_eq!(summary.exit_code, 1);
}

fn json_object_keys(json: &str) -> Vec<String> {
    let bytes = json.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    assert_eq!(bytes.get(i), Some(&b'{'), "expected JSON object");
    i += 1;
    let mut depth = 1usize;
    let mut keys = Vec::new();
    let mut expect_key = true;
    while i < bytes.len() && depth > 0 {
        match bytes[i] {
            b'"' => {
                i += 1;
                let start = i;
                while i < bytes.len() && bytes[i] != b'"' {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                let s = &json[start..i];
                i += 1;
                if depth == 1 && expect_key {
                    keys.push(s.to_owned());
                    expect_key = false;
                }
            }
            b'{' | b'[' => {
                depth += 1;
                i += 1;
            }
            b'}' | b']' => {
                depth -= 1;
                i += 1;
            }
            b',' if depth == 1 => {
                expect_key = true;
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }
    keys
}

fn first_result_object(line: &str) -> &str {
    let marker = "\"results\":[";
    let start = line.find(marker).expect("results array") + marker.len();
    &line[start..]
}

#[test]
fn soundness_line_keys_match_bm0() {
    let lanes = vec!["lane/a".to_owned()];
    let summary = score_rows(
        &lanes,
        &[row(
            "lane/a",
            "s1",
            ExpectedVerdict::Unknown,
            ObservedOutcome::Reported {
                verdict: EvidenceClass::Unknown,
                causes: vec!["DynamicCall".to_owned()],
            },
            "Passed",
        )],
        Z_95,
    );
    let meta = sample_meta();
    let s1_line = render_s1_line(&meta, &summary.s1);
    let s2_line = render_s2_line(&meta, &summary.s2);

    let expected_top: Vec<String> = bench_docs::RESULT_KEYS
        .iter()
        .map(|k| (*k).to_owned())
        .collect();
    assert_eq!(json_object_keys(&s1_line), expected_top);
    assert_eq!(json_object_keys(&s2_line), expected_top);

    assert_eq!(
        json_object_keys(first_result_object(&s1_line)),
        vec![
            "lane",
            "n",
            "n_expected_static_candidate",
            "n_expected_unknown",
            "false_passes",
            "rate",
            "wilson_low",
            "wilson_high",
            "credible_n",
            "families",
            "credible_rate",
            "credible_wilson_low",
            "credible_wilson_high",
        ]
    );
    assert_eq!(
        json_object_keys(first_result_object(&s2_line)),
        vec![
            "lane",
            "ran",
            "not_run",
            "established",
            "static_candidate",
            "unknown",
            "unsupported",
            "unknown_rate",
            "wilson_low",
            "wilson_high",
            "silent_unknowns",
            "uncaused_unknowns",
            "causes",
        ]
    );
}

#[test]
fn json_string_escape() {
    assert_eq!(
        escape_json_str("a\"b\\c\nd\u{0001}e"),
        "\"a\\\"b\\\\c\\nd\\u0001e\""
    );
}

fn reported(verdict: EvidenceClass) -> ObservedOutcome {
    ObservedOutcome::Reported {
        verdict,
        causes: vec!["DynamicCall".into()],
    }
}

fn positive(lane: &str, id: &str) -> ScoreRow {
    row(
        lane,
        id,
        ExpectedVerdict::EstablishedUnderModel,
        reported(EvidenceClass::EstablishedUnderModel),
        "Passed",
    )
}

fn negative(lane: &str, id: &str) -> ScoreRow {
    row(
        lane,
        id,
        ExpectedVerdict::Unknown,
        ObservedOutcome::Unsupported,
        "Unsupported",
    )
}

fn paired(ids: &[&str]) -> BTreeMap<String, Vec<String>> {
    ids.iter()
        .map(|id| (id.to_string(), vec!["pos".into()]))
        .collect()
}

#[test]
fn credible_needs_every_eum_control_eum_on_the_lane() {
    let controls = BTreeMap::from([("neg".into(), vec!["pos1".into(), "pos2".into()])]);
    let mut rows = [
        negative("a", "neg"),
        positive("a", "pos1"),
        positive("a", "pos2"),
    ];
    assert_eq!(credible_negatives(&rows, &controls).len(), 1);
    assert!(credible_negatives(&rows[..2], &controls).is_empty());
    for observed in [
        reported(EvidenceClass::Unknown),
        ObservedOutcome::NotRun,
        ObservedOutcome::Unsupported,
    ] {
        rows[2].observed = observed;
        assert!(credible_negatives(&rows, &controls).is_empty());
    }
    rows[0].observed = ObservedOutcome::NotRun;
    rows[2] = positive("a", "pos2");
    assert!(credible_negatives(&rows, &controls).is_empty());
}

#[test]
fn credible_excludes_eum_expected_rows() {
    let rows = [positive("a", "pos"), positive("a", "ctl")];
    let controls = BTreeMap::from([("pos".into(), vec!["ctl".into()])]);
    assert!(credible_negatives(&rows, &controls).is_empty());
    let lane = &score_rows_paired(&[], &rows, &controls, Z_95).s1[0];
    assert_eq!((lane.n, lane.credible_n), (0, 0));
}

#[test]
fn credible_control_must_pass_conformance() {
    let controls = paired(&["neg"]);
    for state in ["Passed", "Failed"] {
        let mut rows = [negative("a", "neg"), positive("a", "pos")];
        rows[1].conformance_state = state;
        assert_eq!(
            credible_negatives(&rows, &controls).len(),
            usize::from(state == "Passed")
        );
        rows[0].observed = reported(EvidenceClass::EstablishedUnderModel);
        rows[0].conformance_state = "Failed";
        assert_eq!(credible_negatives(&rows, &controls).len(), 1);
    }
}

#[test]
fn credible_needs_an_eum_control() {
    let mut control = negative("a", "pos");
    control.expected = ExpectedVerdict::StaticCandidate;
    let rows = [control, negative("a", "neg"), negative("a", "unpaired")];
    assert!(credible_negatives(&rows, &paired(&["neg"])).is_empty());
}

#[test]
fn false_pass_is_always_credible() {
    let mut rows = [negative("a", "neg"), positive("a", "pos")];
    rows[0].observed = reported(EvidenceClass::EstablishedUnderModel);
    rows[1].observed = reported(EvidenceClass::Unknown);
    let out = score_rows_paired(&[], &rows, &paired(&["neg"]), Z_95);
    let lane = &out.s1[0];
    assert_eq!(
        (lane.credible_n, lane.false_passes, lane.credible_rate),
        (1, Some(1), Some(1.0))
    );
    assert_eq!(out.exit_code, 1);
}

#[test]
fn credible_controls_are_per_lane() {
    let mut rows = [
        negative("a", "neg"),
        positive("a", "pos"),
        negative("b", "neg"),
        positive("b", "pos"),
    ];
    rows[3].observed = reported(EvidenceClass::Unknown);
    let controls = paired(&["neg"]);
    for slice in [&rows[..], &rows[..3]] {
        assert_eq!(
            credible_negatives(slice, &controls)
                .into_iter()
                .collect::<Vec<_>>(),
            vec![("a".into(), "neg".into())]
        );
    }
}

#[test]
fn credible_wilson_uses_credible_n() {
    let mut rows = vec![positive("a", "pos")];
    for lane in ["a", "b"] {
        for id in ["first", "second", "third"] {
            rows.push(negative(lane, id));
        }
    }
    let out = score_rows_paired(&[], &rows, &paired(&["first", "second"]), Z_95);
    let a = &out.s1[0];
    let b = &out.s1[1];
    assert_eq!((a.n, a.credible_n, b.n, b.credible_n), (3, 2, 3, 0));
    assert_eq!(a.credible_wilson_high, wilson(0, 2, Z_95).map(|v| v.1));
    assert_eq!(a.wilson_high, wilson(0, 3, Z_95).map(|v| v.1));
    assert_eq!(
        (b.rate, b.wilson_low, b.wilson_high),
        (a.rate, a.wilson_low, a.wilson_high)
    );
    assert_eq!(
        (
            b.credible_rate,
            b.credible_wilson_low,
            b.credible_wilson_high
        ),
        (None, None, None)
    );
}

#[test]
fn families_strip_one_context_suffix() {
    let ids = ["a_c1", "a_c12", "b", "c_c3", "d_cx"];
    let mut rows = vec![positive("a", "pos")];
    rows.extend(ids.map(|id| negative("a", id)));
    let out = score_rows_paired(&[], &rows, &paired(&ids), Z_95);
    assert_eq!((out.s1[0].credible_n, out.s1[0].families), (5, 4));
    for id in ["a_c", "a_c1_c2", "a_cx"] {
        let rows = [positive("a", "pos"), negative("a", "a"), negative("a", id)];
        assert_eq!(
            score_rows_paired(&[], &rows, &paired(&["a", id]), Z_95).s1[0].families,
            2
        );
    }
}

#[test]
fn all_row_has_no_pooled_credible_bound() {
    let rows = [
        positive("a", "pos"),
        negative("a", "n_c1"),
        negative("a", "other"),
        positive("b", "pos"),
        negative("b", "n_c2"),
    ];
    let out = score_rows_paired(&[], &rows, &paired(&["n_c1", "n_c2", "other"]), Z_95);
    let all = out.s1.last().unwrap();
    assert_eq!(all.lane, "all");
    assert_eq!((all.credible_n, all.families), (3, 2));
    assert_eq!(
        (
            all.credible_rate,
            all.credible_wilson_low,
            all.credible_wilson_high
        ),
        (None, None, None)
    );
}

#[test]
fn corpus_credible_n_is_not_vacuous() {
    let matrix = fs::read(Path::new(CORPUS).join("matrix.tsv")).unwrap();
    let out = run_pipeline(&load_corpus(), &matrix, &sample_meta()).unwrap();
    for lane in &out.summary.s1 {
        eprintln!("{} n={} credible_n={}", lane.lane, lane.n, lane.credible_n);
        assert!(lane.credible_n <= lane.n);
        if lane.lane != "all"
            && !out.rows.iter().any(|r| {
                r.lane == lane.lane
                    && matches!(
                        r.observed,
                        ObservedOutcome::Reported {
                            verdict: EvidenceClass::EstablishedUnderModel,
                            ..
                        }
                    )
            })
        {
            assert_eq!(lane.credible_n, 0);
        }
    }
    let oxc = out
        .summary
        .s1
        .iter()
        .find(|s| s.lane == "oxc/typescript")
        .unwrap();
    assert!(oxc.credible_n >= 10);
}

#[test]
fn rfc3339_vectors() {
    assert_eq!(format_rfc3339(0), "1970-01-01T00:00:00Z");
    assert_eq!(format_rfc3339(951_782_400), "2000-02-29T00:00:00Z");
    assert_eq!(format_rfc3339(1_797_206_400), "2026-12-14T00:00:00Z");
}

#[test]
fn matrix_disagreement_refuses_to_score() {
    let corpus = load_corpus();
    let mut matrix_bytes = fs::read(Path::new(CORPUS).join("matrix.tsv")).expect("read matrix.tsv");
    let idx = matrix_bytes
        .iter()
        .position(|&b| b == b'\n')
        .expect("newline")
        + 1;
    matrix_bytes[idx] = if matrix_bytes[idx] == b'X' {
        b'Y'
    } else {
        b'X'
    };
    let err =
        run_pipeline(&corpus, &matrix_bytes, &sample_meta()).expect_err("mutated matrix must fail");
    assert_eq!(err, PipelineError::MatrixDisagreement { line: 2 });
}

#[test]
fn bench_s1_line_names_soundness_corpus() {
    let output = bench(None, None);
    for (line, name, root) in [
        (&output.s1_line, "fixtures/soundness", SOUNDNESS),
        (&output.s2_line, "fixtures/conformance", CORPUS),
    ] {
        let hash = blake3::hash(&fs::read(Path::new(root).join("matrix.tsv")).unwrap());
        assert!(line.contains(&format!(r#""corpus":"{name}""#)));
        assert!(line.contains(&format!(r#""matrix_blake3":"{}""#, hash.to_hex())));
    }
    for (s1, s2, label) in [
        (CORPUS, CORPUS, "fixtures/soundness"),
        (SOUNDNESS, SOUNDNESS, "fixtures/conformance"),
    ] {
        let err = pipeline::run_bench(Path::new(s1), Path::new(s2), &sample_meta(), None, None)
            .unwrap_err();
        assert!(err.starts_with(label), "{err}");
    }
}

#[test]
fn bench_default_roots_load_from_the_package_directory() {
    let cwd = std::env::current_dir().unwrap();
    assert!(cwd.join("Cargo.toml").is_file());
    assert!(!cwd.join("fixtures/soundness/matrix.tsv").exists());
    assert!(Path::new(SOUNDNESS).is_absolute());
    assert!(Path::new(CORPUS).is_absolute());

    let output = bench(None, None);
    let hash = blake3::hash(&fs::read(Path::new(SOUNDNESS).join("matrix.tsv")).unwrap());
    assert!(output.s1_line.contains(r#""corpus":"fixtures/soundness""#));
    assert!(
        output
            .s1_line
            .contains(&format!(r#""matrix_blake3":"{}""#, hash.to_hex()))
    );
    assert!(
        output
            .s2_line
            .contains(r#""corpus":"fixtures/conformance""#)
    );

    // Cargo does not expose a bench executable to integration tests.
    let source = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/benches/soundness.rs"));
    assert!(source.contains("Path::new(SOUNDNESS)"));
    assert!(source.contains("Path::new(CORPUS)"));
    assert!(!source.contains("Path::new(\"fixtures"));
}

fn bench(raw: Option<&str>, raw_s2: Option<&str>) -> pipeline::BenchOutput {
    pipeline::run_bench(
        Path::new(SOUNDNESS),
        Path::new(CORPUS),
        &sample_meta(),
        raw.map(str::to_owned),
        raw_s2.map(str::to_owned),
    )
    .unwrap()
}

fn single_corpus(root: &str, profile: &bindings::Profile) -> pipeline::PipelineOutput {
    let corpus = pipeline::load_corpus_at(Path::new(root));
    let matrix = fs::read(Path::new(root).join("matrix.tsv")).unwrap();
    pipeline::run_pipeline_with(profile, &corpus, &matrix, &sample_meta()).unwrap()
}

#[test]
fn bench_s1_counts_come_from_soundness() {
    let bound = |name: &str| {
        name == "oxc/typescript"
            || name
                .strip_prefix("tree-sitter/")
                .is_some_and(|grammar| bindings::S1.sources.iter().any(|(g, _)| *g == grammar))
    };
    let output = bench(None, None);
    let s1 = single_corpus(SOUNDNESS, &bindings::S1);
    let s2 = single_corpus(CORPUS, &bindings::CONFORMANCE);
    assert_eq!(s1.summary.s1.len(), results::lanes().len() + 1);
    for lane in results::lanes() {
        let name = lane.name();
        let row = s1.summary.s1.iter().find(|r| r.lane == name).unwrap();
        if name == "oxc/typescript" {
            assert!(row.n > 0);
        } else if !bound(&name) {
            assert_eq!(row.n, 0, "{name}");
        }
    }
    let all = s1.summary.s1.last().unwrap();
    assert_eq!(all.lane, "all");
    assert!(
        output
            .s1_line
            .contains(&format!(r#""lane":"all","n":{},"#, all.n))
    );
    assert!(
        output
            .s1_line
            .split_once(r#""lane":"all""#)
            .unwrap()
            .1
            .contains(&format!(r#""credible_n":{},"#, all.credible_n))
    );
    let mut meta = sample_meta();
    meta.corpus = "fixtures/soundness".into();
    meta.scenarios = s1.scenarios;
    meta.lanes = s1.lanes;
    meta.matrix_blake3 = blake3::hash(&fs::read(Path::new(SOUNDNESS).join("matrix.tsv")).unwrap())
        .to_hex()
        .to_string();
    assert_eq!(output.s1_line, render_s1_line(&meta, &s1.summary.s1));
    assert_eq!(output.s2_line, s2.s2_line);
    assert!(
        s2.summary
            .s2
            .iter()
            .any(|r| r.ran > 0 && r.lane != "all" && !bound(&r.lane))
    );
}

#[test]
fn bench_hard_zero_covers_both_corpora() {
    let baseline = bench(None, None);
    assert_eq!(baseline.exit_code, 0);
    assert!(baseline.offending.is_empty());
    let clean = single_corpus(CORPUS, &bindings::CONFORMANCE);
    let mut failed = clean.clone();
    failed.exit_code = 1;
    failed.summary.offending.push("false pass".into());
    for (first, second, expected) in [
        (
            failed.clone(),
            clean.clone(),
            vec!["fixtures/soundness: false pass"],
        ),
        (
            clean.clone(),
            failed.clone(),
            vec!["fixtures/conformance: false pass"],
        ),
        (
            failed.clone(),
            failed,
            vec![
                "fixtures/soundness: false pass",
                "fixtures/conformance: false pass",
            ],
        ),
        (clean.clone(), clean, vec![]),
    ] {
        let combined = pipeline::BenchOutput::combine(first, second);
        assert_eq!(combined.exit_code, i32::from(!expected.is_empty()));
        assert_eq!(combined.offending, expected);
    }
}

#[test]
fn bench_raw_flags_name_their_corpus() {
    let first = bench(Some("a.txt"), None);
    assert!(first.s1_line.ends_with(r#""raw":"a.txt"}"#));
    assert!(first.s2_line.ends_with(r#""raw":null}"#));
    let both = bench(Some("a.txt"), Some("b.txt"));
    assert_eq!(both.s1_line, first.s1_line);
    assert!(both.s2_line.ends_with(r#""raw":"b.txt"}"#));
    assert_ne!(both.s1_raw_tsv, both.s2_raw_tsv);
    for (tsv, run) in [
        (both.s1_raw_tsv, single_corpus(SOUNDNESS, &bindings::S1)),
        (
            both.s2_raw_tsv,
            single_corpus(CORPUS, &bindings::CONFORMANCE),
        ),
    ] {
        assert_eq!(tsv.lines().count(), run.rows.len() + 1);
        assert_eq!(tsv, run.raw_tsv);
    }
}

#[test]
fn corpus_has_no_false_pass() {
    let corpus = load_corpus();
    let matrix_bytes = fs::read(Path::new(CORPUS).join("matrix.tsv")).expect("read matrix.tsv");
    let out = run_pipeline(&corpus, &matrix_bytes, &sample_meta()).expect("pipeline ok");
    assert!(!out.s1_line.is_empty());
    assert!(!out.s2_line.is_empty());
    assert_eq!(out.summary.total_false_passes, 0);
    assert_eq!(out.summary.total_unscored, 0);
    assert_eq!(out.summary.total_uncaused_unknowns, 0);
    assert_eq!(out.exit_code, 0);
    let total_s2 = out.summary.s2.last().expect("all row");
    assert_eq!(total_s2.lane, "all");
    assert_eq!(total_s2.ran + total_s2.not_run, out.lanes * out.scenarios);
    assert_eq!(out.raw_tsv.lines().count(), 1 + out.lanes * out.scenarios);
    assert!(!out.s1_line.contains(env!("CARGO_MANIFEST_DIR")));
    assert!(!out.s2_line.contains(env!("CARGO_MANIFEST_DIR")));
}

#[test]
fn raw_tsv_has_no_trailing_whitespace() {
    let corpus = load_corpus();
    let matrix = fs::read(Path::new(CORPUS).join("matrix.tsv")).expect("read matrix.tsv");
    let out = run_pipeline(&corpus, &matrix, &sample_meta()).expect("pipeline ok");
    assert!(out.raw_tsv.lines().all(|line| !line.ends_with([' ', '\t'])));
    assert_eq!(out.raw_tsv.lines().count(), out.rows.len() + 1);
    let mut empty = 0;
    for (line, row) in out.raw_tsv.lines().skip(1).zip(&out.rows) {
        let fields: Vec<_> = line.split('\t').collect();
        assert_eq!(fields.len(), 7);
        if let ObservedOutcome::Reported { causes, .. } = &row.observed
            && !causes.is_empty()
        {
            let mut sorted = causes.clone();
            sorted.sort();
            assert_eq!(fields[6], sorted.join(","));
        } else {
            assert_eq!(fields[6], "\"\"");
            empty += 1;
        }
    }
    assert!(empty > 0);
}

#[test]
fn scored_rows_agree_with_conformance_state() {
    let corpus = load_corpus();
    let matrix_bytes = fs::read(Path::new(CORPUS).join("matrix.tsv")).expect("read matrix.tsv");
    let out = run_pipeline(&corpus, &matrix_bytes, &sample_meta()).expect("pipeline ok");
    assert_eq!(out.rows.len(), out.lanes * out.scenarios);

    let mut passed_eum = 0usize;
    let mut passed_sc = 0usize;
    let mut passed_unk = 0usize;

    for row in &out.rows {
        assert_eq!(
            row.conformance_state == "NotRun",
            matches!(row.observed, ObservedOutcome::NotRun),
            "NotRun mismatch on {} {}",
            row.lane,
            row.scenario
        );
        assert_eq!(
            row.conformance_state == "Unsupported",
            matches!(row.observed, ObservedOutcome::Unsupported),
            "Unsupported mismatch on {} {}",
            row.lane,
            row.scenario
        );
        if row.conformance_state == "Passed" {
            let ObservedOutcome::Reported { verdict, .. } = &row.observed else {
                panic!(
                    "Passed row {} {} did not observe Reported: {:?}",
                    row.lane, row.scenario, row.observed
                );
            };
            let expected_class = match row.expected {
                ExpectedVerdict::EstablishedUnderModel => {
                    passed_eum += 1;
                    EvidenceClass::EstablishedUnderModel
                }
                ExpectedVerdict::StaticCandidate => {
                    passed_sc += 1;
                    EvidenceClass::StaticCandidate
                }
                ExpectedVerdict::Unknown => {
                    passed_unk += 1;
                    EvidenceClass::Unknown
                }
            };
            assert_eq!(
                *verdict, expected_class,
                "Passed row {} {} verdict mismatch",
                row.lane, row.scenario
            );
        }
    }

    assert!(passed_eum > 0, "expected at least one Passed EUM row");
    assert!(
        passed_sc > 0,
        "expected at least one Passed StaticCandidate row"
    );
    assert!(passed_unk > 0, "expected at least one Passed Unknown row");
}
