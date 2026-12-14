//! Compact counts from the project report, independent of the stdout projection.
use std::{collections::BTreeMap, fs, io::Read, path::Path};
use veryn_core::{
    canon::{ToCanonical, ValueWriter, Written},
    canonical_struct,
    evidence::{EvidenceClass, UnknownCause},
    id::RepoPath,
    report::{
        Coverage, Report,
        project::{ProjectReport, SyntaxState},
    },
    task::TaskState,
};
use veryn_lang::{
    frontend::UastFrontend,
    prescan::{self, MAX_BYTES},
    ts::{
        TypeScript,
        depth::{DEPTH_CAP, function_depths, over_cap},
    },
};

type Counts = BTreeMap<&'static str, u64>;

fn grouped(keys: impl Iterator<Item = &'static str>) -> Counts {
    let mut counts = Counts::new();
    for key in keys {
        *counts.entry(key).or_default() += 1;
    }
    counts
}

pub struct Stats {
    schema: &'static str,
    policy: &'static str,
    enumeration_complete: bool,
    lower_bound: bool,
    discovery: Discovery,
    deep: Option<Deep>,
    measurements: Measurements,
    shared: BTreeMap<String, SharedCounts>,
    obligations_by_state: Counts,
}
impl ToCanonical for Stats {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|o| {
            o.field("schema", self.schema);
            o.field("policy", self.policy);
            o.field("enumeration_complete", &self.enumeration_complete);
            o.field("lower_bound", &self.lower_bound);
            o.field("discovery", &self.discovery);
            o.field("deep", &self.deep);
            o.field("measurements", &self.measurements);
            if !self.shared.is_empty() {
                o.field("shared", &self.shared);
                o.field("obligations_by_state", &self.obligations_by_state);
            }
        })
    }
}
struct SharedCounts {
    grammar: String,
    failure: Option<veryn_core::report::project::SharedFailure>,
    report: Option<Deep>,
    unmatched: u64,
    unmatched_by_cause: Counts,
}
canonical_struct!(SharedCounts {
    grammar,
    failure,
    report,
    unmatched,
    unmatched_by_cause
});

struct Measurements {
    source: &'static str,
    prescan: BTreeMap<String, Measurement<Prescan>>,
    function_depth: BTreeMap<String, Measurement<Depth>>,
}
canonical_struct!(Measurements {
    source,
    prescan,
    function_depth
});

enum Measurement<T> {
    Unmeasured,
    Measured(T),
}
impl<T: ToCanonical> ToCanonical for Measurement<T> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        match self {
            Self::Unmeasured => out.str("unmeasured"),
            Self::Measured(value) => value.write_canonical(out),
        }
    }
}

const SCAN_BUCKETS: [&str; 8] = [
    "0-15", "16-31", "32-63", "64-127", "128-255", "256-511", "512-1023", "1024+",
];

struct HighWater {
    max: u64,
    histogram: Counts,
}
canonical_struct!(HighWater { max, histogram });

impl Default for HighWater {
    fn default() -> Self {
        Self {
            max: 0,
            histogram: SCAN_BUCKETS.into_iter().map(|key| (key, 0)).collect(),
        }
    }
}

impl HighWater {
    fn record(&mut self, value: usize) {
        self.max = self.max.max(value as u64);
        let bucket = [16, 32, 64, 128, 256, 512, 1024].partition_point(|&start| start <= value);
        *self.histogram.entry(SCAN_BUCKETS[bucket]).or_default() += 1;
    }
}

struct ScanLimits {
    max_bytes: u64,
    max_depth: u64,
    max_tokens: u64,
}
canonical_struct!(ScanLimits {
    max_bytes,
    max_depth,
    max_tokens
});

impl Default for ScanLimits {
    fn default() -> Self {
        Self {
            max_bytes: MAX_BYTES as u64,
            max_depth: prescan::MAX_DEPTH as u64,
            max_tokens: prescan::MAX_TOKENS as u64,
        }
    }
}

#[derive(Default)]
struct Prescan {
    limits: ScanLimits,
    files: u64,
    files_measured: u64,
    files_not_measured: u64,
    not_measured: Counts,
    rejected: Counts,
    max_bracket_depth: HighWater,
    max_chain: HighWater,
    max_tokens: HighWater,
}
canonical_struct!(Prescan {
    limits,
    files,
    files_measured,
    files_not_measured,
    not_measured,
    rejected,
    max_bracket_depth,
    max_chain,
    max_tokens
});

impl Prescan {
    fn record(&mut self, bytes: Option<&[u8]>) {
        self.files += 1;
        let Some(scan) = bytes.map(prescan::measure) else {
            self.skip("ReadError");
            return;
        };
        if let Some(cause) = scan.rejection {
            if cause == UnknownCause::SkippedFile {
                self.skip(cause.as_str());
                return;
            }
            *self.rejected.entry(cause.as_str()).or_default() += 1;
        }
        self.files_measured += 1;
        self.max_bracket_depth.record(scan.max_bracket_depth);
        self.max_chain.record(scan.max_chain);
        self.max_tokens.record(scan.max_tokens);
    }

    fn skip(&mut self, cause: &'static str) {
        self.files_not_measured += 1;
        *self.not_measured.entry(cause).or_default() += 1;
    }
}

const BUCKETS: [&str; 9] = [
    "0-7", "8-15", "16-23", "24-31", "32-39", "40-47", "48-55", "56-63", "64+",
];
#[derive(Default)]
struct Depth {
    cap: u32,
    files: u64,
    files_measured: u64,
    files_not_measured: u64,
    files_not_on_route: u64,
    not_measured: Counts,
    functions: u64,
    over_cap: u64,
    max: u32,
    histogram: Counts,
}
canonical_struct!(Depth {
    cap,
    files,
    files_measured,
    files_not_measured,
    files_not_on_route,
    not_measured,
    functions,
    over_cap,
    max,
    histogram
});

fn read_source(root: &Path, path: &RepoPath) -> Option<Vec<u8>> {
    let mut source = root.to_owned();
    for part in path.as_str().split('/') {
        source.push(part);
        if fs::symlink_metadata(&source).ok()?.is_symlink() {
            return None;
        }
    }
    if !fs::symlink_metadata(&source).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(source)
        .ok()?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

fn measure(report: &ProjectReport, root: &Path) -> Measurements {
    let coverage = report.coverage();
    let mut function_depth = BTreeMap::new();
    let mut prescan = BTreeMap::new();
    for row in &coverage.languages {
        let (depth, scan) = if row.language == "typescript" {
            (
                Measurement::Measured(Depth {
                    cap: DEPTH_CAP,
                    histogram: BUCKETS.into_iter().map(|key| (key, 0)).collect(),
                    ..Depth::default()
                }),
                Measurement::Measured(Prescan::default()),
            )
        } else {
            (Measurement::Unmeasured, Measurement::Unmeasured)
        };
        function_depth.insert(row.language.clone(), depth);
        prescan.insert(row.language.clone(), scan);
    }
    for file in &coverage.files {
        let (Some(Measurement::Measured(stats)), Some(Measurement::Measured(scan))) = (
            function_depth.get_mut(&file.language),
            prescan.get_mut(&file.language),
        ) else {
            continue;
        };
        stats.record(root, RepoPath::from_bytes(&file.path.to_bytes()).ok(), scan);
    }
    Measurements {
        source: "separate_pass",
        prescan,
        function_depth,
    }
}

impl Depth {
    fn record(&mut self, root: &Path, path: Option<RepoPath>, scan: &mut Prescan) {
        if path.as_ref().is_some_and(|path| !TypeScript.handles(path)) {
            self.files_not_on_route += 1;
            return;
        }
        self.files += 1;
        let bytes = path.as_ref().and_then(|path| read_source(root, path));
        scan.record(bytes.as_deref());
        let result = path
            .zip(bytes)
            .ok_or("ReadError")
            .and_then(|(path, bytes)| {
                // function_depths isolates each parse on a frontend worker.
                function_depths(&path, &bytes).map_err(|cause| cause.as_str())
            });
        let depths = match result {
            Ok(depths) => depths,
            Err(cause) => {
                self.files_not_measured += 1;
                *self.not_measured.entry(cause).or_default() += 1;
                return;
            }
        };
        self.files_measured += 1;
        for (_, depth) in depths {
            self.functions += 1;
            self.max = self.max.max(depth);
            self.over_cap += u64::from(over_cap(depth));
            let label = BUCKETS[(depth.min(DEPTH_CAP) / 8) as usize];
            *self.histogram.entry(label).or_default() += 1;
        }
    }
}

#[test]
fn measurements_count_read_errors() {
    let mut depth = Depth::default();
    let mut scan = Prescan::default();
    // A regular file cannot contain a child, regardless of process permissions.
    depth.record(
        Path::new("Cargo.toml"),
        Some(RepoPath::new("missing.ts").unwrap()),
        &mut scan,
    );
    assert_eq!(
        (scan.files, scan.files_measured, scan.files_not_measured),
        (1, 0, 1)
    );
    assert_eq!(scan.not_measured, Counts::from([("ReadError", 1)]));
    assert_eq!(
        (depth.files, depth.files_measured, depth.files_not_measured),
        (1, 0, 1)
    );
    assert_eq!(depth.not_measured, Counts::from([("ReadError", 1)]));
}

struct Discovery {
    files: u64,
    files_by_status: Counts,
    file_causes: Counts,
    diagnostics: Counts,
    languages: BTreeMap<String, Language>,
    functions: u64,
    sink_sites: u64,
    unanalyzed_sink_sites: u64,
    unmatched_calls: u64,
    dynamic_calls: u64,
    excluded_dirs: u64,
    non_source: u64,
    syntax_sinks: Counts,
    syntax_guards: u64,
}
canonical_struct!(Discovery {
    files,
    files_by_status,
    file_causes,
    diagnostics,
    languages,
    functions,
    sink_sites,
    unanalyzed_sink_sites,
    unmatched_calls,
    dynamic_calls,
    excluded_dirs,
    non_source,
    syntax_sinks,
    syntax_guards
});

struct Language {
    files: u64,
    functions: u64,
    sink_sites: u64,
    unanalyzed_sink_sites: u64,
    enumeration_complete: bool,
}
canonical_struct!(Language {
    files,
    functions,
    sink_sites,
    unanalyzed_sink_sites,
    enumeration_complete
});

pub fn from_report(report: &ProjectReport, root: &Path) -> Result<Stats, &'static str> {
    let shared = report
        .shared()
        .iter()
        .map(|(path, f)| {
            (
                path.as_str().to_owned(),
                SharedCounts {
                    grammar: f.grammar.clone(),
                    failure: f.failure,
                    report: f.report.as_ref().map(deep_counts),
                    unmatched: f.unmatched.len() as u64,
                    unmatched_by_cause: grouped(
                        f.unmatched
                            .iter()
                            .flat_map(|u| &u.causes)
                            .map(|c| c.as_str()),
                    ),
                },
            )
        })
        .collect();
    let c = report.coverage();
    let mut files_by_status = grouped(c.files.iter().map(|f| f.status));
    for status in ["indexed", "partial", "failed", "skipped"] {
        files_by_status.entry(status).or_default();
    }
    let languages = c
        .languages
        .iter()
        .map(|row| {
            (
                row.language.clone(),
                Language {
                    files: row.files,
                    functions: row.functions,
                    sink_sites: row.sink_sites,
                    unanalyzed_sink_sites: row.unanalyzed_sink_sites,
                    enumeration_complete: row.enumeration_complete,
                },
            )
        })
        .collect();
    let discovery = Discovery {
        files: c.files.len() as u64,
        files_by_status,
        file_causes: grouped(c.files.iter().flat_map(|f| f.causes.iter().copied())),
        diagnostics: grouped(c.files.iter().flat_map(|f| &f.diagnostics).map(|d| d.cause)),
        languages,
        functions: c.functions,
        sink_sites: c.sink_sites,
        unanalyzed_sink_sites: c.unanalyzed_sink_sites,
        unmatched_calls: c.unmatched_calls,
        dynamic_calls: c.dynamic_calls,
        excluded_dirs: c.excluded_dirs.len() as u64,
        non_source: c.non_source.len() as u64,
        syntax_sinks: grouped(report.syntax_sinks().iter().map(|sink| match sink.state() {
            SyntaxState::UnknownUnsupportedLanguage => "Unknown(UnsupportedLanguage)",
        })),
        syntax_guards: report.syntax_guards().len() as u64,
    };
    Ok(Stats {
        schema: "veryn-stats/1",
        policy: report.policy_status(),
        enumeration_complete: c.enumeration_complete,
        lower_bound: c.lower_bound,
        discovery,
        deep: report.analysis().map(deep_counts),
        measurements: measure(report, root),
        shared,
        obligations_by_state: if report.shared().is_empty() {
            Counts::new()
        } else {
            state_counts(report.obligations().map(|o| o.class()))
        },
    })
}

#[test]
fn stats_count_shared_route() {
    use crate::shared_fixture::{Case, injected};
    use veryn_core::canon::to_compact_string;
    let stats = |p: &ProjectReport| to_compact_string(&from_report(p, Path::new(".")).unwrap());
    let p = injected(Case::Mixed);
    let v: serde_json::Value = serde_json::from_str(&stats(&p)).unwrap();
    let counts = &v["obligations_by_state"];
    assert_eq!(counts["EstablishedUnderModel"], 1);
    assert_eq!(counts["Unknown"], 2);
    let file = &v["shared"]["src/a.py"];
    assert_eq!(file["grammar"], "python");
    assert_eq!(file["report"]["obligations"], 2);
    assert_eq!(
        file["report"]["obligations_by_state"]["EstablishedUnderModel"],
        1
    );
    assert_eq!(
        file["report"]["unknown_obligation_causes"]["DynamicCall"],
        1
    );
    assert_eq!(file["unmatched"], 1);
    assert_eq!(file["unmatched_by_cause"]["UnsupportedConstruct"], 1);
    assert_eq!(v["shared"]["z.py"]["failure"], "Compile");
    let plain = stats(&injected(Case::Plain));
    assert!(!plain.contains("shared"));
    assert_eq!(stats(&p.with_shared(BTreeMap::new())), plain);
}

#[test]
fn shared_failure_never_passes() {
    use crate::shared_fixture::{Case, injected};
    let s = from_report(&injected(Case::Failure), Path::new(".")).unwrap();
    assert!(matches!(
        s.shared["z.py"].failure,
        Some(veryn_core::report::project::SharedFailure::Compile)
    ));
    assert!(s.shared["z.py"].report.is_none());
}

struct Deep {
    obligations: u64,
    obligations_by_state: Counts,
    unknown_obligation_causes: Counts,
    unknowns_by_cause: Counts,
    functions: u64,
    functions_by_coverage: Counts,
    skipped_files_by_reason: Counts,
    unmodeled_sinks: u64,
    unknown_functions: u64,
}
canonical_struct!(Deep {
    obligations,
    obligations_by_state,
    unknown_obligation_causes,
    unknowns_by_cause,
    functions,
    functions_by_coverage,
    skipped_files_by_reason,
    unmodeled_sinks,
    unknown_functions
});

fn state_name(class: Option<EvidenceClass>) -> &'static str {
    use EvidenceClass::*;
    match class {
        None => "Unresolved",
        Some(
            c @ (ReproducedRegression
            | ReproducedViolation
            | EstablishedUnderModel
            | BoundedCheckCompleted
            | StaticCandidate
            | ConventionDeviation
            | Conflict
            | Unknown),
        ) => c.as_str(),
    }
}

fn state_counts(classes: impl Iterator<Item = Option<EvidenceClass>>) -> Counts {
    use EvidenceClass::*;
    let mut obligations_by_state = grouped(classes.map(state_name));
    for class in [
        None,
        Some(ReproducedRegression),
        Some(ReproducedViolation),
        Some(EstablishedUnderModel),
        Some(BoundedCheckCompleted),
        Some(StaticCandidate),
        Some(ConventionDeviation),
        Some(Conflict),
        Some(Unknown),
    ] {
        obligations_by_state.entry(state_name(class)).or_default();
    }
    obligations_by_state
}
fn deep_counts(a: &Report) -> Deep {
    let obligations_by_state = state_counts(a.obligations.iter().map(|f| f.task.state.class()));
    let causes = a
        .obligations
        .iter()
        .filter_map(|f| match &f.task.state {
            TaskState::Unknown(causes) => Some(causes),
            _ => None,
        })
        .flatten();
    let mut functions_by_coverage = grouped(a.functions.iter().map(|f| match f.coverage {
        Coverage::Complete => "Complete",
        Coverage::Partial => "Partial",
        Coverage::Unknown => "Unknown",
    }));
    for coverage in ["Complete", "Partial", "Unknown"] {
        functions_by_coverage.entry(coverage).or_default();
    }
    Deep {
        obligations: a.obligations.len() as u64,
        obligations_by_state,
        unknown_obligation_causes: grouped(causes.map(|c| c.as_str())),
        unknowns_by_cause: grouped(a.unknowns.iter().map(|u| u.cause.as_str())),
        functions: a.functions.len() as u64,
        functions_by_coverage,
        skipped_files_by_reason: grouped(
            a.coverage.skipped_files.iter().map(|f| f.reason.as_str()),
        ),
        unmodeled_sinks: a.coverage.unmodeled_sinks.len() as u64,
        unknown_functions: a.coverage.unknown_functions.len() as u64,
    }
}
