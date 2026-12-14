//! Project inventory. Syntax observations never carry a verification task.
use super::{CapturedPath, ContentDigest, Report, SiteKey, ToCanonical, ValueWriter, Written};
use crate::{
    evidence::{Location, UnknownCause},
    id::{RepoPath, SemanticKey},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug)]
pub struct ProjectReport {
    inputs: ProjectInputs,
    analysis: Option<Report>,
    coverage: ProjectCoverage,
    syntax_sinks: Vec<SyntaxSink>,
    syntax_guards: Vec<Observation>,
    legacy: bool,
    /// Files that took the shared route. Empty unless a grammar is promoted.
    shared: BTreeMap<RepoPath, SharedFile>,
}

#[derive(Debug)]
pub struct ProjectInputs {
    pub project_digest: ContentDigest,
    pub policy_present: bool,
    pub policy_digest: Option<ContentDigest>,
    pub policy_version: Option<ContentDigest>,
    pub registry_version: u32,
    pub parser_version: &'static str,
    pub grammars: BTreeMap<String, String>,
    pub bounds: ParserBounds,
}
crate::canonical_struct!(ProjectInputs {
    project_digest,
    policy_present,
    policy_digest,
    policy_version,
    registry_version,
    parser_version,
    grammars,
    bounds
});

#[derive(Debug)]
pub struct ParserBounds {
    pub max_bytes: u64,
    pub max_depth: u64,
    pub max_nodes: u64,
    pub max_progress_checks: u64,
    pub max_key_bytes: u64,
}
crate::canonical_struct!(ParserBounds {
    max_bytes,
    max_depth,
    max_nodes,
    max_progress_checks,
    max_key_bytes
});

#[derive(Debug, Default)]
pub struct ProjectCoverage {
    pub matching_available: bool,
    pub enumeration_complete: bool,
    pub lower_bound: bool,
    pub languages: Vec<LanguageRow>,
    pub files: Vec<FileRow>,
    pub functions: u64,
    pub sink_sites: u64,
    pub unanalyzed_sink_sites: u64,
    pub unmatched_calls: u64,
    pub dynamic_calls: u64,
    pub excluded_dirs: BTreeSet<CapturedPath>,
    pub non_source: BTreeMap<CapturedPath, String>,
}
crate::canonical_struct!(ProjectCoverage {
    matching_available,
    enumeration_complete,
    lower_bound,
    languages,
    files,
    functions,
    sink_sites,
    unanalyzed_sink_sites,
    unmatched_calls,
    dynamic_calls,
    excluded_dirs,
    non_source
});

#[derive(Debug, Default)]
pub struct LanguageRow {
    pub language: String,
    pub files: u64,
    pub functions: u64,
    pub sink_sites: u64,
    pub unanalyzed_sink_sites: u64,
    pub enumeration_complete: bool,
}
crate::canonical_struct!(LanguageRow {
    language,
    files,
    functions,
    sink_sites,
    unanalyzed_sink_sites,
    enumeration_complete
});

#[derive(Debug)]
pub struct FileRow {
    pub language: String,
    pub path: CapturedPath,
    pub status: &'static str,
    pub causes: BTreeSet<&'static str>,
    pub diagnostics: Vec<Diagnostic>,
    pub functions: u64,
    pub sink_sites: u64,
    pub unanalyzed_sink_sites: u64,
    pub unmatched_calls: u64,
    pub dynamic_calls: u64,
    pub enumeration_complete: bool,
}
crate::canonical_struct!(FileRow {
    language,
    path,
    status,
    causes,
    diagnostics,
    functions,
    sink_sites,
    unanalyzed_sink_sites,
    unmatched_calls,
    dynamic_calls,
    enumeration_complete
});

#[derive(Debug)]
pub struct Diagnostic {
    pub cause: &'static str,
    pub at: Location,
}
crate::canonical_struct!(Diagnostic { cause, at });

#[derive(Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Observation {
    pub language: &'static str,
    pub owner: SemanticKey,
    pub site: SiteKey,
    pub at: Location,
    pub callee: String,
    /// Half-open UTF-8 byte range of the call in the captured file.
    pub start: u64,
    pub end: u64,
    /// Set only on exact agreement with the deep source map.
    pub legacy_site: Option<SiteKey>,
}
impl Observation {
    fn fields(&self, o: &mut crate::canon::ObjectWriter<'_>) {
        o.field("language", self.language);
        o.field("owner", &self.owner);
        o.field("site", &self.site);
        o.field("at", &self.at);
        o.field("callee", &self.callee);
        o.field("start", &self.start);
        o.field("end", &self.end);
        o.field("scope_unverified", &true);
        o.field("legacy_site", &self.legacy_site);
    }
}
impl ToCanonical for Observation {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|o| self.fields(o))
    }
}

#[derive(Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct SyntaxSink(pub Observation);

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum SyntaxState {
    UnknownUnsupportedLanguage,
}
impl ToCanonical for SyntaxState {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|o| o.field("Unknown", &["UnsupportedLanguage"][..]))
    }
}
impl SyntaxSink {
    pub fn state(&self) -> SyntaxState {
        SyntaxState::UnknownUnsupportedLanguage
    }
}
impl ToCanonical for SyntaxSink {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|o| {
            self.0.fields(o);
            o.field("state", &self.state());
        })
    }
}

/// Why a promoted file has no shared report. Carries no message or path.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum SharedFailure {
    Compile,
    Panic,
}
impl ToCanonical for SharedFailure {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.str(match self {
            Self::Compile => "Compile",
            Self::Panic => "Panic",
        })
    }
}

/// An observed neutral sink that no shared finding covers. It keeps the
/// original observation and its causes in order. It is never a task.
#[derive(Debug, Eq, PartialEq)]
pub struct LocatedSinkUnknown {
    pub observation: Observation,
    pub causes: Vec<UnknownCause>,
}
impl ToCanonical for LocatedSinkUnknown {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|o| {
            self.observation.fields(o);
            let causes = self.causes.iter().map(|c| c.as_str()).collect::<Vec<_>>();
            o.field("causes", &causes);
        })
    }
}

/// One promoted file on the shared route.
#[derive(Debug)]
pub struct SharedFile {
    pub grammar: String,
    pub report: Option<Report>,
    pub unmatched: Vec<LocatedSinkUnknown>,
    pub failure: Option<SharedFailure>,
}
crate::canonical_struct!(SharedFile {
    grammar,
    report,
    unmatched,
    failure
});

impl ProjectReport {
    #[doc(hidden)]
    pub fn new(
        inputs: ProjectInputs,
        analysis: Option<Report>,
        mut coverage: ProjectCoverage,
        mut syntax_sinks: Vec<SyntaxSink>,
        mut syntax_guards: Vec<Observation>,
        legacy: bool,
    ) -> Self {
        syntax_sinks.sort();
        syntax_guards.sort();
        coverage
            .files
            .sort_by(|a, b| (&a.language, &a.path).cmp(&(&b.language, &b.path)));
        coverage.matching_available = inputs.policy_present;
        coverage.enumeration_complete =
            inputs.policy_present && coverage.files.iter().all(|r| r.enumeration_complete);
        coverage.lower_bound = !coverage.enumeration_complete;
        Self {
            inputs,
            analysis,
            coverage,
            syntax_sinks,
            syntax_guards,
            legacy,
            shared: BTreeMap::new(),
        }
    }
    /// Attach the shared-route view. Membership means the file took the
    /// shared route.
    #[doc(hidden)]
    pub fn with_shared(mut self, shared: BTreeMap<RepoPath, SharedFile>) -> Self {
        self.shared = shared;
        self
    }
    pub fn shared(&self) -> &BTreeMap<RepoPath, SharedFile> {
        &self.shared
    }
    pub fn inputs(&self) -> &ProjectInputs {
        &self.inputs
    }
    pub fn policy_status(&self) -> &'static str {
        if self.inputs.policy_present {
            "loaded"
        } else {
            "no policy"
        }
    }
    pub fn analysis(&self) -> Option<&Report> {
        self.analysis.as_ref()
    }
    pub fn legacy_output_eligible(&self) -> bool {
        self.legacy && self.analysis.is_some()
    }
    pub fn coverage(&self) -> &ProjectCoverage {
        &self.coverage
    }
    pub fn syntax_sinks(&self) -> &[SyntaxSink] {
        &self.syntax_sinks
    }
    pub fn syntax_guards(&self) -> &[Observation] {
        &self.syntax_guards
    }
}
impl ToCanonical for ProjectReport {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|o| {
            o.field("schema", "veryn.analysis/1");
            o.field("inputs", &self.inputs);
            o.field("policy_status", self.policy_status());
            o.field("analysis", &self.analysis);
            o.field("coverage", &self.coverage);
            o.field("syntax_sinks", &self.syntax_sinks);
            o.field("syntax_guards", &self.syntax_guards);
            // Absent when empty, so unpromoted output keeps its bytes.
            if !self.shared.is_empty() {
                o.field("shared", &self.shared);
            }
        })
    }
}
