use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use super::bindings::{self, Bindings};
use super::catalog::{self, Catalog, Expected};
use super::mutations::Corpus;
use super::oxc;
use super::results::{self, Frontend, Lane, Observation, Outcome, State};
use super::score::{
    ExpectedVerdict, ObservedOutcome, RunMeta, ScoreRow, ScoreSummary, first_disagreement_line,
    render_raw_tsv, render_s1_line, render_s2_line, score_rows_paired,
};
use super::shared;

// Copied from tests/conformance.rs::CORPUS
pub const CORPUS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/conformance");

// The S1 corpus root is absolute so the harness works from any current directory.
pub const SOUNDNESS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/soundness");

// Copied from tests/conformance.rs::OXC
const OXC: Lane = Lane {
    frontend: Frontend::Oxc,
    grammar: "typescript",
};

// Copied from tests/conformance.rs::load_corpus
pub fn load_corpus() -> Corpus {
    load_corpus_at(Path::new(CORPUS))
}

pub fn load_corpus_at(root: &Path) -> Corpus {
    let mut corpus = Corpus::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for item in fs::read_dir(&dir).expect("read corpus directory") {
            let path = item.expect("corpus entry").path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let rel = path
                .strip_prefix(root)
                .expect("corpus-relative path")
                .components()
                .map(|c| c.as_os_str().to_str().expect("UTF-8 path").to_owned())
                .collect::<Vec<_>>()
                .join("/");
            corpus.insert(rel, fs::read(&path).expect("read corpus file"));
        }
    }
    corpus
}

// Copied from tests/conformance.rs::check (without the catalog digest pin)
#[allow(dead_code)] // Used by the integration tests that include this module.
pub fn check(corpus: &Corpus) -> Result<(Catalog, Vec<Bindings>), String> {
    check_with(&bindings::CONFORMANCE, corpus)
}

pub fn check_with(
    profile: &bindings::Profile,
    corpus: &Corpus,
) -> Result<(Catalog, Vec<Bindings>), String> {
    let scenarios = corpus
        .get("scenarios.toml")
        .ok_or("missing path \"scenarios.toml\" in the corpus")?;
    let text = std::str::from_utf8(scenarios).map_err(|e| format!("scenarios.toml: {e}"))?;
    let catalog = catalog::parse(text)?;
    let bound = bindings::parse_corpus_with(profile, corpus, &catalog)?;
    Ok((catalog, bound))
}

// Copied from tests/conformance.rs::oxc_observations (direct without OnceLock)
fn oxc_observations(corpus: &Corpus, catalog: &Catalog, bound: &[Bindings]) -> Vec<Observation> {
    let ids: Vec<&str> = catalog.sorted_ids().collect();
    oxc::observe(corpus, bound, &ids)
}

// Copied from tests/conformance.rs::shared_observations (direct without OnceLock)
fn shared_observations(corpus: &Corpus, catalog: &Catalog, bound: &[Bindings]) -> Vec<Observation> {
    let ids: Vec<&str> = catalog.sorted_ids().collect();
    shared::observe(corpus, bound, &ids)
}

// Copied from tests/conformance.rs::shared_lanes
fn shared_lanes() -> Vec<Lane> {
    shared::LANES.iter().map(|s| s.lane).collect()
}

// Unbound grammars retain their inventory NotRun rows, not raw negatives.
fn measured(
    catalog: &Catalog,
    bound: &[Bindings],
    oxc: Vec<Observation>,
    shared: Vec<Observation>,
) -> Vec<Observation> {
    let replaced: Vec<Lane> = shared_lanes()
        .into_iter()
        .filter(|lane| bound.iter().any(|b| b.grammar == lane.grammar))
        .collect();
    results::inventory(catalog, bound)
        .into_iter()
        .filter(|o| o.lane != OXC && !replaced.contains(&o.lane))
        .chain(oxc)
        .chain(shared.into_iter().filter(|o| replaced.contains(&o.lane)))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PipelineError {
    MatrixDisagreement { line: usize },
    Other(String),
}

impl std::fmt::Display for PipelineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MatrixDisagreement { line } => write!(f, "matrix disagreement at line {line}"),
            Self::Other(msg) => f.write_str(msg),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PipelineOutput {
    pub s1_line: String,
    pub s2_line: String,
    pub raw_tsv: String,
    pub rows: Vec<ScoreRow>,
    pub summary: ScoreSummary,
    pub lanes: usize,
    pub scenarios: usize,
    pub exit_code: i32,
}

fn map_expected(e: Expected) -> ExpectedVerdict {
    match e {
        Expected::EstablishedUnderModel => ExpectedVerdict::EstablishedUnderModel,
        Expected::StaticCandidate => ExpectedVerdict::StaticCandidate,
        Expected::Unknown => ExpectedVerdict::Unknown,
    }
}

pub fn run_pipeline(
    corpus: &Corpus,
    matrix_bytes: &[u8],
    meta_template: &RunMeta,
) -> Result<PipelineOutput, PipelineError> {
    run_pipeline_with(&bindings::CONFORMANCE, corpus, matrix_bytes, meta_template)
}

pub struct Measured {
    pub catalog: Catalog,
    #[allow(dead_code)] // The corpus tests inspect bindings; the benchmark scores rows.
    pub bound: Vec<Bindings>,
    pub observations: Vec<Observation>,
    pub evaluated: Vec<results::Row>,
    pub matrix: String,
}

pub fn measure_with(profile: &bindings::Profile, corpus: &Corpus) -> Result<Measured, String> {
    let (catalog, bound) = check_with(profile, corpus)?;
    let oxc_obs = oxc_observations(corpus, &catalog, &bound);
    let shared_obs = shared_observations(corpus, &catalog, &bound);
    let observations = measured(&catalog, &bound, oxc_obs, shared_obs);

    let evaluated = results::evaluate(&catalog, &bound, &observations)?;
    let matrix = results::render(&evaluated);
    Ok(Measured {
        catalog,
        bound,
        observations,
        evaluated,
        matrix,
    })
}

pub fn run_pipeline_with(
    profile: &bindings::Profile,
    corpus: &Corpus,
    matrix_bytes: &[u8],
    meta_template: &RunMeta,
) -> Result<PipelineOutput, PipelineError> {
    let Measured {
        catalog,
        observations,
        evaluated,
        matrix,
        ..
    } = measure_with(profile, corpus).map_err(PipelineError::Other)?;
    if let Some(line) = first_disagreement_line(matrix_bytes, matrix.as_bytes()) {
        return Err(PipelineError::MatrixDisagreement { line });
    }

    let state_by_key: BTreeMap<(Lane, &str), State> = evaluated
        .iter()
        .map(|r| ((r.lane, r.id.as_str()), r.state))
        .collect();
    let obs_by_key: BTreeMap<(Lane, &str), &Observation> = observations
        .iter()
        .map(|o| ((o.lane, o.id.as_str()), o))
        .collect();

    let all_lanes = results::lanes();
    let lane_names: Vec<String> = all_lanes.iter().map(|l| l.name()).collect();
    let scenario_ids: Vec<&str> = catalog.sorted_ids().collect();

    let mut rows = Vec::with_capacity(all_lanes.len() * scenario_ids.len());
    for lane in &all_lanes {
        let lane_name = lane.name();
        for &id in &scenario_ids {
            let scenario = catalog
                .get(id)
                .ok_or_else(|| PipelineError::Other(format!("missing scenario {id}")))?;
            let obs = obs_by_key.get(&(*lane, id)).ok_or_else(|| {
                PipelineError::Other(format!("missing observation {lane_name} {id}"))
            })?;
            let state = state_by_key
                .get(&(*lane, id))
                .copied()
                .ok_or_else(|| PipelineError::Other(format!("missing state {lane_name} {id}")))?;
            let observed = match &obs.outcome {
                Outcome::NotRun(_) => ObservedOutcome::NotRun,
                Outcome::Unsupported(_) => ObservedOutcome::Unsupported,
                Outcome::Reported(report) => ObservedOutcome::Reported {
                    verdict: report.verdict,
                    causes: report.causes.clone(),
                },
            };
            rows.push(ScoreRow {
                lane: lane_name.clone(),
                scenario: id.to_owned(),
                expected: map_expected(scenario.expected),
                observed,
                conformance_state: state.as_str(),
            });
        }
    }

    let matrix_blake3 = blake3::hash(matrix_bytes).to_hex().to_string();
    let mut meta = meta_template.clone();
    meta.lanes = all_lanes.len();
    meta.scenarios = scenario_ids.len();
    meta.matrix_blake3 = matrix_blake3;

    let controls = catalog
        .scenarios
        .iter()
        .map(|s| (s.id.clone(), s.controls.clone()))
        .collect();
    let summary = score_rows_paired(&lane_names, &rows, &controls, meta.z);
    let s1_line = render_s1_line(&meta, &summary.s1);
    let s2_line = render_s2_line(&meta, &summary.s2);
    let raw_tsv = render_raw_tsv(&rows);
    let exit_code = summary.exit_code;

    Ok(PipelineOutput {
        s1_line,
        s2_line,
        raw_tsv,
        rows,
        summary,
        lanes: meta.lanes,
        scenarios: meta.scenarios,
        exit_code,
    })
}

#[derive(Debug)]
pub struct BenchOutput {
    pub s1_line: String,
    pub s2_line: String,
    pub s1_raw_tsv: String,
    pub s2_raw_tsv: String,
    pub offending: Vec<String>,
    pub exit_code: i32,
}

impl BenchOutput {
    pub fn combine(s1: PipelineOutput, s2: PipelineOutput) -> Self {
        let mut offending = Vec::new();
        for (name, output) in [("fixtures/soundness", &s1), ("fixtures/conformance", &s2)] {
            offending.extend(
                output
                    .summary
                    .offending
                    .iter()
                    .map(|line| format!("{name}: {line}")),
            );
        }
        Self {
            s1_line: s1.s1_line,
            s2_line: s2.s2_line,
            s1_raw_tsv: s1.raw_tsv,
            s2_raw_tsv: s2.raw_tsv,
            offending,
            exit_code: s1.exit_code.max(s2.exit_code),
        }
    }
}

/// Each corpus must match its own reviewed matrix before either line is emitted.
pub fn run_bench(
    soundness_root: &Path,
    conformance_root: &Path,
    meta: &RunMeta,
    raw_s1: Option<String>,
    raw_s2: Option<String>,
) -> Result<BenchOutput, String> {
    let run = |root: &Path, name: &str, profile: &bindings::Profile, raw| {
        // The shared loader panics on filesystem errors in the test harness.
        let corpus = std::panic::catch_unwind(|| load_corpus_at(root))
            .map_err(|_| format!("{name}: failed to load corpus"))?;
        let matrix = corpus
            .get("matrix.tsv")
            .ok_or_else(|| format!("{name}: missing matrix.tsv"))?;
        let template = RunMeta {
            corpus: name.to_owned(),
            raw,
            ..meta.clone()
        };
        run_pipeline_with(profile, &corpus, matrix, &template).map_err(|e| format!("{name}: {e}"))
    };
    let s1 = run(soundness_root, "fixtures/soundness", &bindings::S1, raw_s1)?;
    let s2 = run(
        conformance_root,
        "fixtures/conformance",
        &bindings::CONFORMANCE,
        raw_s2,
    )?;
    Ok(BenchOutput::combine(s1, s2))
}
