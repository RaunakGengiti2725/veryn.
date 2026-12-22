//! Project inventory. Syntax observations never carry a verification task.
use super::{
    CapturedPath, ContentDigest, Finding, Report, SiteKey, ToCanonical, ValueWriter, Written,
};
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
    /// Why no file of a language could be analyzed. For the text output only: the JSON
    /// report states the failure and the incomplete rows.
    missing_guards: Vec<MissingGuard>,
}

/// The policy uses a predicate that no guard for this language establishes, so its rules
/// cannot be used for the files of the language.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct MissingGuard {
    pub language: &'static str,
    /// The place in the policy that uses the predicate, such as `implies[0].from`.
    pub at: String,
    pub predicate: String,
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
    /// Policy entries that matched no call in the analyzed files. An unmatched sink
    /// entry makes the run incomplete; an unmatched guard is only listed.
    pub unmatched_policy_entries: Vec<UnmatchedPolicyEntry>,
    /// Calls that may be a policy sink but could not be resolved. Nothing was checked
    /// for them, so each makes its file and the run incomplete.
    pub possible_sinks: Vec<PossibleSink>,
}

impl ToCanonical for ProjectCoverage {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|o| {
            o.field("matching_available", &self.matching_available);
            o.field("enumeration_complete", &self.enumeration_complete);
            o.field("lower_bound", &self.lower_bound);
            o.field("languages", &self.languages);
            o.field("files", &self.files);
            o.field("functions", &self.functions);
            o.field("sink_sites", &self.sink_sites);
            o.field("unanalyzed_sink_sites", &self.unanalyzed_sink_sites);
            o.field("unmatched_calls", &self.unmatched_calls);
            o.field("dynamic_calls", &self.dynamic_calls);
            o.field("excluded_dirs", &self.excluded_dirs);
            o.field("non_source", &self.non_source);
            // Written only when present, so a run in which every entry matched keeps
            // its bytes.
            if !self.unmatched_policy_entries.is_empty() {
                o.field("unmatched_policy_entries", &self.unmatched_policy_entries);
            }
            if !self.possible_sinks.is_empty() {
                o.field("possible_sinks", &self.possible_sinks);
            }
        })
    }
}

impl ProjectCoverage {
    /// The number of `[[sink]]` entries of the policy that matched no call in the
    /// analyzed files.
    pub fn unmatched_sinks(&self) -> usize {
        self.unmatched_policy_entries
            .iter()
            .filter(|e| e.kind == "sink")
            .count()
    }
    /// Whether nothing was checked for some `[[sink]]` entry, so the run is incomplete.
    pub fn has_unmatched_sink(&self) -> bool {
        self.unmatched_sinks() != 0
    }
    /// Whether a sink of the policy may have been left unchecked.
    pub fn has_unchecked_sink(&self) -> bool {
        self.has_unmatched_sink() || !self.possible_sinks.is_empty()
    }
}

/// A call whose last name is that of a `[[sink]]` table and whose target is not known
/// to be something else. It has no obligation. `entries` names every table that fits,
/// as `sink[0] ./db.db.query`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PossibleSink {
    pub at: Location,
    pub callee: String,
    pub entries: Vec<String>,
}
crate::canonical_struct!(PossibleSink {
    at,
    callee,
    entries
});

/// A `[[sink]]` or `[[guard]]` table of the policy that matched no call in the
/// analyzed files. `index` is the zero-based position among the tables of the same
/// kind. `reason` is `no_site`, or `ambiguous` when only unresolved calls fit the entry
/// and each of them fits another entry as well.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct UnmatchedPolicyEntry {
    pub kind: &'static str,
    pub index: u64,
    pub callee: String,
    pub reason: &'static str,
}
crate::canonical_struct!(UnmatchedPolicyEntry {
    kind,
    index,
    callee,
    reason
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

/// One project sink. Unmatched observations are always Unknown with their recorded causes.
#[derive(Debug, Clone, Copy)]
pub enum ProjectObligation<'a> {
    Analysis(&'a Finding),
    Shared {
        path: &'a RepoPath,
        finding: &'a Finding,
    },
    SharedUnmatched {
        path: &'a RepoPath,
        unknown: &'a LocatedSinkUnknown,
    },
}

impl ProjectObligation<'_> {
    pub fn class(self) -> Option<crate::evidence::EvidenceClass> {
        match self {
            Self::Analysis(finding) | Self::Shared { finding, .. } => finding.task.state.class(),
            Self::SharedUnmatched { .. } => Some(crate::evidence::EvidenceClass::Unknown),
        }
    }
}

impl ProjectReport {
    /// Analysis order, then shared files in path order, findings before unmatched sinks.
    pub fn obligations(&self) -> impl Iterator<Item = ProjectObligation<'_>> + '_ {
        let analysis = self
            .analysis
            .iter()
            .flat_map(|r| &r.obligations)
            .map(ProjectObligation::Analysis);
        analysis.chain(self.shared.iter().flat_map(|(path, file)| {
            file.report
                .iter()
                .flat_map(|r| &r.obligations)
                .map(move |finding| ProjectObligation::Shared { path, finding })
                .chain(
                    file.unmatched
                        .iter()
                        .map(move |unknown| ProjectObligation::SharedUnmatched { path, unknown }),
                )
        }))
    }

    /// Failed shared runs in path order.
    pub fn shared_failures(&self) -> impl Iterator<Item = (&RepoPath, &SharedFailure)> + '_ {
        self.shared
            .iter()
            .filter_map(|(path, file)| Some((path, file.failure.as_ref()?)))
    }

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
        coverage.unmatched_policy_entries.sort();
        coverage.possible_sinks.sort();
        coverage.enumeration_complete = inputs.policy_present
            && coverage.files.iter().all(|r| r.enumeration_complete)
            && !coverage.has_unchecked_sink();
        coverage.lower_bound = !coverage.enumeration_complete;
        Self {
            inputs,
            analysis,
            coverage,
            syntax_sinks,
            syntax_guards,
            legacy,
            shared: BTreeMap::new(),
            missing_guards: Vec::new(),
        }
    }
    /// Attach the shared-route view. Membership means the file took the
    /// shared route.
    #[doc(hidden)]
    pub fn with_shared(mut self, shared: BTreeMap<RepoPath, SharedFile>) -> Self {
        self.shared = shared;
        self
    }
    /// Attach the reasons that belong to failed files of the shared route.
    #[doc(hidden)]
    pub fn with_missing_guards(mut self, missing: Vec<MissingGuard>) -> Self {
        self.missing_guards = missing;
        self
    }
    pub fn missing_guards(&self) -> &[MissingGuard] {
        &self.missing_guards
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
    /// The TypeScript report alone has no place for an unmatched `[[sink]]` entry or a
    /// possible sink, and it would read as a clean run.
    pub fn legacy_output_eligible(&self) -> bool {
        self.legacy
            && self.analysis.is_some()
            && self.shared.is_empty()
            && !self.coverage.has_unchecked_sink()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        fact::PredicateKind,
        id::SiteKind,
        report::{Bounds, Inputs},
        task::{
            EvidenceLedger, Obligation, Requirement, StableRequirement, TaskState, VerificationTask,
        },
    };

    fn sink(path: &str, n: u32) -> LocatedSinkUnknown {
        let path = RepoPath::new(path).unwrap();
        let owner = SemanticKey::new(path.clone(), "run", 0).unwrap();
        LocatedSinkUnknown {
            observation: Observation {
                language: "python",
                site: SiteKey::new(owner.clone(), SiteKind::Sink, "save", n),
                owner,
                at: Location::new(path, n.try_into().unwrap(), 1.try_into().unwrap()),
                callee: "save".into(),
                start: 0,
                end: 1,
                legacy_site: None,
            },
            causes: vec![UnknownCause::UnsupportedConstruct],
        }
    }
    fn report(path: &str, count: u32) -> Report {
        let digest = ContentDigest::of_bytes(b"");
        let obligations = (1..=count)
            .map(|n| {
                let s = sink(path, n).observation;
                let obligation = Obligation {
                    slice_root: s.owner,
                    site: s.site,
                    stable_requirement: StableRequirement {
                        pred: PredicateKind::Allowed,
                        action: "save".into(),
                        principal_role: String::new(),
                        resource_binding: String::new(),
                    },
                };
                let id = obligation.id();
                Finding {
                    task: VerificationTask {
                        id,
                        obligation,
                        requirement: Requirement {
                            pred: PredicateKind::Allowed,
                            principal: None,
                            action: "save".into(),
                            resource: None,
                            candidates: BTreeSet::new(),
                        },
                        policy_version: digest,
                        state: TaskState::Unresolved,
                        ledger: EvidenceLedger::new(id),
                    },
                    at: s.at,
                    taints: BTreeSet::new(),
                }
            })
            .collect();
        Report {
            inputs: Inputs {
                snapshot: digest,
                parser_ir_version: 1,
                resolver_config_hash: String::new(),
                package_resolution_hash: String::new(),
                framework_pack_versions: BTreeSet::new(),
                policy_version: digest,
                rule_versions: BTreeSet::new(),
                bounds: Bounds {
                    max_transfers_per_fn: 1,
                    max_dm_states: 1,
                    max_scc_iters: 1,
                    depth_cap: 1,
                    vn_max_rounds: 1,
                    prescan_max_bytes: 1,
                    prescan_max_depth: 1,
                    prescan_max_tokens: 1,
                },
            },
            obligations,
            functions: vec![],
            coverage: Default::default(),
            unknowns: BTreeSet::new(),
        }
    }
    fn project() -> ProjectReport {
        ProjectReport::new(
            ProjectInputs {
                project_digest: ContentDigest::of_bytes(b""),
                policy_present: true,
                policy_digest: None,
                policy_version: None,
                registry_version: 1,
                parser_version: "test",
                grammars: BTreeMap::new(),
                bounds: ParserBounds {
                    max_bytes: 1,
                    max_depth: 1,
                    max_nodes: 1,
                    max_progress_checks: 1,
                    max_key_bytes: 1,
                },
            },
            Some(report("main.ts", 1)),
            Default::default(),
            vec![],
            vec![],
            true,
        )
    }
    fn files() -> BTreeMap<RepoPath, SharedFile> {
        BTreeMap::from([
            (
                RepoPath::new("z.py").unwrap(),
                SharedFile {
                    grammar: "python".into(),
                    report: None,
                    unmatched: vec![sink("z.py", 1)],
                    failure: Some(SharedFailure::Panic),
                },
            ),
            (
                RepoPath::new("a.py").unwrap(),
                SharedFile {
                    grammar: "python".into(),
                    report: Some(report("a.py", 2)),
                    unmatched: vec![sink("a.py", 3)],
                    failure: None,
                },
            ),
        ])
    }
    #[test]
    fn legacy_output_never_with_shared() {
        let p = project();
        assert!(p.legacy_output_eligible());
        assert!(!p.with_shared(files()).legacy_output_eligible());
    }
    #[test]
    fn project_obligations_cover_both_routes() {
        use ProjectObligation::*;
        let p = project().with_shared(files());
        let rows = p
            .obligations()
            .map(|o| match o {
                Analysis(f) => ("analysis", f.at.path().as_str(), f.at.line().get()),
                Shared { path, finding } => ("shared", path.as_str(), finding.at.line().get()),
                SharedUnmatched { path, unknown } => (
                    "unmatched",
                    path.as_str(),
                    unknown.observation.at.line().get(),
                ),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            rows,
            [
                ("analysis", "main.ts", 1),
                ("shared", "a.py", 1),
                ("shared", "a.py", 2),
                ("unmatched", "a.py", 3),
                ("unmatched", "z.py", 1)
            ]
        );
        assert_eq!(
            p.shared_failures().collect::<Vec<_>>(),
            [(&RepoPath::new("z.py").unwrap(), &SharedFailure::Panic)]
        );
    }
}
