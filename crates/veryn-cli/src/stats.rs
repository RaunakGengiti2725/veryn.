//! Compact counts from the project report, independent of the stdout projection.
use std::collections::BTreeMap;
use veryn_core::{
    canonical_struct,
    evidence::EvidenceClass,
    report::{
        Coverage, Report,
        project::{ProjectReport, SyntaxState},
    },
    task::TaskState,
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
}
canonical_struct!(Stats {
    schema,
    policy,
    enumeration_complete,
    lower_bound,
    discovery,
    deep
});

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

pub fn from_report(report: &ProjectReport) -> Stats {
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
    Stats {
        schema: "veryn-stats/1",
        policy: report.policy_status(),
        enumeration_complete: c.enumeration_complete,
        lower_bound: c.lower_bound,
        discovery,
        deep: report.analysis().map(deep_counts),
    }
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

fn deep_counts(a: &Report) -> Deep {
    use EvidenceClass::*;
    let mut obligations_by_state = grouped(
        a.obligations
            .iter()
            .map(|f| state_name(f.task.state.class())),
    );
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
