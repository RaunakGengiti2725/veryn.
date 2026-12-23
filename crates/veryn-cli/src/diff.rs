//! `veryn diff <base-dir> <head-dir>`: two independent cold analyses, compared
//! obligation by obligation.
//!
//! This is a comparison of two cold runs, not a relational proof. Obligations are
//! keyed by their content-derived id, never by position or callee hint. Missing
//! data never makes a change look fine: an absent obligation, an incomplete side,
//! a changed policy or a side without deep analysis always needs attention.

use crate::arguments;
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fmt::Display,
    io::{self, Write},
    path::Path,
    process::ExitCode,
    sync::Arc,
    thread,
};
use veryn_core::{
    canon::{
        ObjectWriter, ToCanonical, ValueWriter, Written, to_compact_document, to_pretty_document,
    },
    evidence::EvidenceClass,
    fact::PredicateKind,
    id::RepoPath,
    report::{
        Finding,
        project::{LanguageRow, ProjectObligation, ProjectReport},
    },
    task::TaskState,
};
use veryn_store::capture::{self, ProjectOptions};
use veryn_verify::cold;

pub const USAGE: &str = "usage: veryn diff <base-dir> <head-dir> [--format <summary|json>] [--pretty] [--threads <n>] [--before-out <path>] [--after-out <path>]";

const SCHEMA: &str = "veryn.diff/0";
const COMPARISON: &str = "two cold analyses; not a relational proof";
const TITLE: &str = "veryn. diff v0: comparison of two cold analyses, not a relational proof";
const CLEAN: &str = "no lost protections and no new unknowns between these two cold analyses";
const POLICY_CHANGED: &str = "policy changed: base and head were analyzed under different policies";
const EUM: &str = "EstablishedUnderModel";

struct Options<'a> {
    base: &'a Path,
    head: &'a Path,
    json: bool,
    pretty: bool,
    threads: Option<usize>,
    before_out: Option<&'a Path>,
    after_out: Option<&'a Path>,
}

fn parse(args: &[OsString]) -> Result<Options<'_>, String> {
    let mut rest = args.iter();
    let base = arguments::directory(rest.next(), "<base-dir>")?;
    let head = arguments::directory(rest.next(), "<head-dir>")?;
    let (mut format, mut pretty, mut threads) = (None, false, None);
    let (mut before_out, mut after_out) = (None, None);
    while let Some(option) = rest.next() {
        let flag = option
            .to_str()
            .ok_or_else(|| arguments::unexpected(option))?;
        match flag {
            _ if flag == "--format" || flag.starts_with("--format=") => {
                if format.is_some() {
                    return Err("--format is given twice".into());
                }
                format = Some(arguments::format_name(
                    option,
                    &mut rest,
                    &["summary", "json"],
                )?);
            }
            "--pretty" if !pretty => pretty = true,
            "--before-out" if before_out.is_none() => {
                before_out = Some(arguments::filename(flag, rest.next())?)
            }
            "--after-out" if after_out.is_none() => {
                after_out = Some(arguments::filename(flag, rest.next())?)
            }
            "--threads" if threads.is_none() => {
                threads = Some(arguments::threads(rest.next())?);
            }
            "--pretty" | "--before-out" | "--after-out" | "--threads" => {
                return Err(format!("{flag} is given twice"));
            }
            _ => return Err(arguments::unexpected(option)),
        }
    }
    if let (Some(before), Some(after)) = (before_out, after_out)
        && before.as_os_str() == after.as_os_str()
    {
        return Err("--before-out and --after-out name the same file".into());
    }
    let json = format == Some("json");
    if pretty && !json {
        return Err("--pretty needs --format json".into());
    }
    Ok(Options {
        base,
        head,
        json,
        pretty,
        threads,
        before_out,
        after_out,
    })
}

/// Runs the subcommand. `args` excludes the leading `diff`.
pub fn main(args: &[OsString]) -> ExitCode {
    let options = match parse(args) {
        Ok(options) => options,
        Err(reason) => {
            eprintln!("{USAGE}");
            crate::summary::print_error(reason);
            return ExitCode::from(64);
        }
    };
    // The whole document is built before anything reaches stdout.
    let (document, status) = match run(&options) {
        Ok(done) => done,
        Err(error) => {
            crate::summary::print_error(error);
            return ExitCode::FAILURE;
        }
    };
    let mut stdout = io::stdout().lock();
    if let Err(error) = stdout
        .write_all(document.as_bytes())
        .and_then(|()| stdout.flush())
    {
        crate::summary::print_error(error);
        return ExitCode::FAILURE;
    }
    ExitCode::from(status)
}

fn run(options: &Options<'_>) -> Result<(String, u8), Box<dyn std::error::Error>> {
    let threads = match options.threads {
        Some(n) => n,
        None => thread::available_parallelism()?.get(),
    };
    let driver = cold::Driver::new(threads)?;
    let analyze = |root: &Path| -> Result<ProjectReport, Box<dyn std::error::Error>> {
        let snapshot = capture::project(
            root,
            &RepoPath::new("policy.toml")?,
            &ProjectOptions::new(Arc::new(cold::classify_project_path)),
        )
        .map_err(|e| crate::capture_error(e, root, &root.join("policy.toml")))?;
        Ok(driver
            .analyze_project(&snapshot, None)
            .map_err(|e| crate::analysis_error(e, &root.join("policy.toml")))?)
    };
    let base = analyze(options.base)?;
    let head = analyze(options.head)?;
    let diff = Diff::new(&base, &head);
    let document = if options.json {
        if options.pretty {
            to_pretty_document(&diff)
        } else {
            to_compact_document(&diff)
        }
    } else {
        diff.summary()
    };
    if let Some(path) = options.before_out {
        write_report(path, &base)?;
    }
    if let Some(path) = options.after_out {
        write_report(path, &head)?;
    }
    Ok((document, if diff.clean() { 0 } else { 3 }))
}

fn write_report(path: &Path, report: &ProjectReport) -> Result<(), String> {
    let document = if report.legacy_output_eligible()
        && let Some(inner) = report.analysis()
    {
        to_compact_document(inner)
    } else {
        to_compact_document(report)
    };
    std::fs::write(path, document).map_err(|e| format!("{}: {e}", crate::summary::error_path(path)))
}

/// Classes in precedence order; entries are ordered by class, then id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    Removed,
    Added,
    Lost,
    Gained,
    NewUnknown,
    Changed,
    Unchanged,
}

const CLASSES: [Class; 7] = [
    Class::Removed,
    Class::Added,
    Class::Lost,
    Class::Gained,
    Class::NewUnknown,
    Class::Changed,
    Class::Unchanged,
];

impl Class {
    fn name(self) -> &'static str {
        match self {
            Class::Removed => "removed",
            Class::Added => "added",
            Class::Lost => "lost",
            Class::Gained => "gained",
            Class::NewUnknown => "new_unknown",
            Class::Changed => "changed",
            Class::Unchanged => "unchanged",
        }
    }
}

/// One side's view of one obligation.
#[derive(PartialEq, Eq)]
struct State {
    /// The evidence class name, `Unresolved`, or `Conflict`.
    name: String,
    causes: Vec<&'static str>,
    at: String,
    slice: Option<veryn_core::id::SemanticKey>,
    /// What the report says is missing, for a StaticCandidate.
    missing: Vec<String>,
}

impl State {
    fn of(item: ProjectObligation<'_>) -> Self {
        let finding = match item {
            ProjectObligation::Analysis(f) | ProjectObligation::Shared { finding: f, .. } => f,
            ProjectObligation::SharedUnmatched { unknown, .. } => {
                return State {
                    name: "Unknown".into(),
                    causes: unknown.causes.iter().map(|c| c.as_str()).collect(),
                    at: unknown.observation.at.to_string(),
                    slice: None,
                    missing: vec![],
                };
            }
        };
        let task = &finding.task;
        let (name, causes) = match &task.state {
            TaskState::Resolved(class) => (EvidenceClass::from(*class).to_string(), Vec::new()),
            TaskState::Unresolved => ("Unresolved".into(), Vec::new()),
            TaskState::Conflict(_) => ("Conflict".into(), Vec::new()),
            TaskState::Unknown(causes) => (
                "Unknown".into(),
                causes.iter().map(|cause| cause.as_str()).collect(),
            ),
        };
        let missing = if task.state.class() == Some(EvidenceClass::StaticCandidate) {
            missing(finding)
        } else {
            Vec::new()
        };
        State {
            name,
            causes,
            at: finding.at.to_string(),
            slice: Some(task.obligation.slice_root.clone()),
            missing,
        }
    }
    fn established(&self) -> bool {
        self.name == EUM
    }
    fn unknown(&self) -> bool {
        self.name == "Unknown"
    }
    /// The state as the summary shows it, such as `Unknown(DynamicCall)`.
    fn label(&self) -> String {
        if self.unknown() {
            format!("Unknown({})", self.causes.join(","))
        } else {
            self.name.clone()
        }
    }
    /// Same rule as the state comparison: causes are part of an Unknown state.
    fn same(&self, other: &State) -> bool {
        self.name == other.name && self.causes == other.causes
    }
}

impl ToCanonical for State {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|o| {
            o.field("state", &self.name);
            o.field("causes", &self.causes);
            o.field("at", &self.at);
            o.field("slice", &self.slice);
            o.field("missing", &self.missing);
        })
    }
}

/// The report's own explanation of an unproven requirement: path-witness notes
/// that are not branch decisions, then near misses, in report order.
fn missing(finding: &Finding) -> Vec<String> {
    let mut evidence: Vec<_> = finding.task.ledger.evidence_log().collect();
    evidence.sort_by_key(|e| (&e.body().checker, e.body().class.as_str(), e.id()));
    let mut out = Vec::new();
    let mut misses = Vec::new();
    for item in &evidence {
        misses.extend(&item.body().near_misses);
        let Some(path) = &item.body().path_witness else {
            continue;
        };
        for step in &path.steps {
            if matches!(
                step.note.as_str(),
                "branch true" | "branch false" | "completion normal" | "completion unwind"
            ) {
                continue;
            }
            if step.at == finding.at {
                out.push(step.note.clone());
            } else {
                out.push(format!("{} at={}", step.note, step.at));
            }
        }
    }
    misses.sort_by_key(|miss| &miss.at);
    for miss in misses {
        out.push(format!(
            "{}#{} at={} covers {}",
            miss.guard.callee_hint(),
            miss.guard.ordinal(),
            miss.at,
            miss.covers
        ));
    }
    out
}

struct Requirement {
    pred: String,
    principal: Option<String>,
    action: String,
    resource: Option<String>,
}
veryn_core::canonical_struct!(Requirement {
    pred,
    principal,
    action,
    resource
});

impl Requirement {
    fn of(finding: &Finding) -> Self {
        let need = &finding.task.requirement;
        let pred = match &need.pred {
            PredicateKind::Allowed => "Allowed",
            PredicateKind::Authenticated => "Authenticated",
            PredicateKind::MemberOf => "MemberOf",
            PredicateKind::Equal => "Equal",
            PredicateKind::WithinRoot => "WithinRoot",
            PredicateKind::InTx => "InTx",
            PredicateKind::Custom(name) => name,
        };
        Requirement {
            pred: pred.into(),
            principal: need.principal.clone(),
            action: need.action.clone(),
            resource: need.resource.clone(),
        }
    }
}

struct Entry {
    class: Class,
    id: String,
    callee_hint: String,
    requirement: Option<Requirement>,
    base: Option<State>,
    head: Option<State>,
}

/// A candidate is worth reviewing even when the base could not establish a protection.
pub(crate) fn changed_candidate(base: Option<&str>, head: Option<&str>) -> bool {
    base == Some("Unknown") && head == Some("StaticCandidate")
}

/// A write without an established check on either side. If the change takes one more
/// check away from it, its entry stays the same, so nobody can tell from the entry.
/// A state name that this version does not know counts as well.
pub(crate) fn unjudged(base: Option<&str>, head: Option<&str>) -> bool {
    matches!((base, head), (Some(base), Some(head)) if base != EUM && head != EUM)
}

/// The sentence about these writes. It never claims that a check was lost.
pub(crate) fn unjudged_text(count: u64) -> String {
    let (writes, which) = if count == 1 {
        ("write", "it")
    } else {
        ("writes", "one of them")
    };
    format!(
        "{count} {writes} had no established check on either side, this comparison cannot say if {which} lost a check"
    )
}

/// Older diffs can omit a candidate from both the attention count and the list.
pub(crate) fn stale_candidate(entry: &serde_json::Value) -> bool {
    entry["class"] == "changed"
        && entry["attention"] == false
        && changed_candidate(
            entry["base"]["state"].as_str(),
            entry["head"]["state"].as_str(),
        )
}

impl Entry {
    fn attention(&self) -> bool {
        match self.class {
            Class::Removed | Class::Lost | Class::NewUnknown => true,
            Class::Added => !self.head.as_ref().is_some_and(State::established),
            Class::Changed => changed_candidate(
                self.base.as_ref().map(|s| s.name.as_str()),
                self.head.as_ref().map(|s| s.name.as_str()),
            ),
            Class::Gained | Class::Unchanged => false,
        }
    }

    fn unjudged(&self) -> bool {
        unjudged(
            self.base.as_ref().map(|s| s.name.as_str()),
            self.head.as_ref().map(|s| s.name.as_str()),
        )
    }

    /// One summary line: class, site, callee hint and the state transition.
    fn summary_line(&self) -> String {
        let at = self
            .head
            .as_ref()
            .or(self.base.as_ref())
            .map_or("?", |s| s.at.as_str());
        // The head's causes follow in brackets, so its state is shown bare.
        let mut text = format!(
            "{} {} {} {} -> {}",
            self.class.name(),
            at,
            self.callee_hint,
            self.base.as_ref().map_or("absent".into(), State::label),
            self.head.as_ref().map_or("absent", |s| s.name.as_str())
        );
        if let Some(head) = &self.head {
            if !head.causes.is_empty() {
                text.push_str(&format!(" [{}]", head.causes.join(",")));
            }
            if !head.missing.is_empty() {
                text.push_str(&format!(" missing: {}", head.missing.join("; ")));
            }
        }
        text
    }
}

impl ToCanonical for Entry {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|o| {
            o.field("class", self.class.name());
            o.field("id", &self.id);
            o.field("attention", &self.attention());
            o.field("callee_hint", &self.callee_hint);
            o.field("requirement", &self.requirement);
            o.field("base", &self.base);
            o.field("head", &self.head);
        })
    }
}

/// Classifies one id. The first matching rule wins.
fn classify(base: Option<&State>, head: Option<&State>) -> Class {
    match (base, head) {
        (Some(_), None) => Class::Removed,
        (None, _) => Class::Added,
        (Some(b), Some(h)) if b.established() && !h.established() => Class::Lost,
        (Some(b), Some(h)) if h.established() && !b.established() => Class::Gained,
        (Some(b), Some(h)) if h.unknown() && !b.unknown() && !b.established() => Class::NewUnknown,
        (Some(b), Some(h)) if !b.same(h) => Class::Changed,
        (Some(_), Some(_)) => Class::Unchanged,
    }
}

pub(crate) fn deep_ran(report: &ProjectReport) -> bool {
    report.analysis().is_some() || report.shared().values().any(|file| file.report.is_some())
}

/// What one side contributes, and every reason it is incomplete.
struct Side<'a> {
    report: &'a ProjectReport,
    incomplete: BTreeSet<&'static str>,
    obligations: BTreeMap<String, ProjectObligation<'a>>,
}

impl<'a> Side<'a> {
    fn new(report: &'a ProjectReport) -> Self {
        let mut incomplete = BTreeSet::new();
        let inputs = report.inputs();
        let c = report.coverage();
        let mut flag = |cond: bool, reason| {
            if cond {
                incomplete.insert(reason);
            }
        };
        flag(!inputs.policy_present, "no_policy");
        flag(!deep_ran(report), "no_deep_analysis");
        flag(
            report.shared_failures().next().is_some(),
            "shared_route_failure",
        );
        flag(!c.enumeration_complete, "enumeration_incomplete");
        flag(c.lower_bound, "lower_bound");
        flag(c.has_unmatched_sink(), "unmatched_policy_entries");
        flag(!c.possible_sinks.is_empty(), "possible_sinks");
        flag(c.unanalyzed_sink_sites > 0, "unanalyzed_sink_sites");
        flag(c.dynamic_calls > 0, "dynamic_calls");
        flag(c.unmatched_calls > 0, "unmatched_calls");
        flag(!report.syntax_sinks().is_empty(), "syntax_sinks");
        for file in &c.files {
            flag(file.status != "indexed", "files_not_indexed");
            flag(!file.causes.is_empty(), "file_causes");
            flag(!file.enumeration_complete, "file_enumeration_incomplete");
            flag(file.causes.contains("ParseError"), "parse_error");
        }
        let mut obligations = BTreeMap::new();
        for deep in report.analysis().into_iter().chain(
            report
                .shared()
                .values()
                .filter_map(|file| file.report.as_ref()),
        ) {
            flag(!deep.coverage.skipped_files.is_empty(), "skipped_files");
            flag(!deep.coverage.unmodeled_sinks.is_empty(), "unmodeled_sinks");
            flag(
                !deep.coverage.unknown_functions.is_empty(),
                "unknown_functions",
            );
            flag(!deep.unknowns.is_empty(), "analysis_unknowns");
            flag(
                deep.unknowns
                    .iter()
                    .any(|u| u.cause.as_str() == "ParseError"),
                "parse_error",
            );
            flag(
                deep.functions
                    .iter()
                    .any(|f| f.coverage != veryn_core::report::Coverage::Complete),
                "functions_not_complete",
            );
        }
        // Task ids include the stable requirement on both routes. Only unmatched
        // sinks lack a task and use the site digest. Losing a match therefore
        // removes the task and adds an Unknown observation at the same site.
        for item in report.obligations() {
            let id = match item {
                ProjectObligation::Analysis(finding)
                | ProjectObligation::Shared { finding, .. } => finding.task.id.to_string(),
                ProjectObligation::SharedUnmatched { unknown, .. } => {
                    veryn_core::id::ObligationId::derive(&unknown.observation.site).to_string()
                }
            };
            if obligations.insert(id, item).is_some() {
                flag(true, "duplicate_obligation_id");
            }
        }
        Side {
            report,
            incomplete,
            obligations,
        }
    }

    fn comparable(&self) -> bool {
        deep_ran(self.report)
    }

    fn write(&self, o: &mut ObjectWriter<'_>) {
        let inputs = self.report.inputs();
        let c = self.report.coverage();
        o.field("project_digest", &inputs.project_digest);
        o.field("policy_present", &inputs.policy_present);
        o.field("policy_digest", &inputs.policy_digest);
        o.field("policy_version", &inputs.policy_version);
        o.field(
            "snapshot",
            &self.report.analysis().map(|deep| &deep.inputs.snapshot),
        );
        o.field("deep_analysis", &self.comparable());
        o.field("complete", &self.incomplete.is_empty());
        o.field("incomplete", &self.incomplete);
        o.field("obligations", &(self.obligations.len() as u64));
        o.field("syntax_sinks", &(self.report.syntax_sinks().len() as u64));
        o.field("sink_sites", &c.sink_sites);
        o.field("unanalyzed_sink_sites", &c.unanalyzed_sink_sites);
    }
}

struct LanguageCounts<'a> {
    row: &'a LanguageRow,
    syntax: usize,
}

impl LanguageCounts<'_> {
    fn has_gap(&self) -> bool {
        !self.row.enumeration_complete || self.row.unanalyzed_sink_sites > 0 || self.syntax > 0
    }

    fn summary(&self) -> String {
        format!(
            "files={} unanalyzed_sink_sites={} syntax_sinks={} enumeration_complete={}",
            self.row.files,
            self.row.unanalyzed_sink_sites,
            self.syntax,
            self.row.enumeration_complete
        )
    }
}

fn language_counts<'a>(
    report: &'a ProjectReport,
    side: &str,
    out: &mut String,
) -> BTreeMap<&'a str, LanguageCounts<'a>> {
    let coverage = report.coverage();
    // The inventory writer groups files by language, so each key occurs once.
    let mut counts: BTreeMap<_, _> = coverage
        .languages
        .iter()
        .map(|row| (row.language.as_str(), LanguageCounts { row, syntax: 0 }))
        .collect();
    if !report.syntax_sinks().is_empty() {
        let files = coverage
            .files
            .iter()
            .map(|file| (file.path.as_str(), file.language.as_str()))
            .collect();
        for sink in report.syntax_sinks() {
            count_syntax(&mut counts, &files, sink.0.at.path().as_str(), side, out);
        }
    }
    counts
}

fn count_syntax(
    counts: &mut BTreeMap<&str, LanguageCounts<'_>>,
    files: &BTreeMap<&str, &str>,
    path: &str,
    side: &str,
    out: &mut String,
) {
    match files.get(path) {
        None => line(
            out,
            format!("{side}: syntax sink at {path:?} has no file row; language unassigned"),
        ),
        Some(language) => match counts.get_mut(*language) {
            Some(count) => count.syntax += 1,
            None => line(
                out,
                format!("{side}: syntax sink at {path:?} has no language row"),
            ),
        },
    }
}

/// The same comparison used by the directory command, on already captured projects.
pub(crate) fn comparison(base: &ProjectReport, head: &ProjectReport) -> String {
    to_compact_document(&Diff::new(base, head))
}

struct Diff<'a> {
    base: Side<'a>,
    head: Side<'a>,
    entries: Vec<Entry>,
}

impl<'a> Diff<'a> {
    fn new(base: &'a ProjectReport, head: &'a ProjectReport) -> Self {
        let (base, head) = (Side::new(base), Side::new(head));
        let ids: BTreeSet<&String> = base
            .obligations
            .keys()
            .chain(head.obligations.keys())
            .collect();
        let mut entries: Vec<Entry> = ids
            .into_iter()
            .map(|id| {
                let b = base.obligations.get(id).copied();
                let h = head.obligations.get(id).copied();
                let shown = h.or(b).expect("id comes from one side");
                let (callee_hint, requirement) = match shown {
                    ProjectObligation::Analysis(f)
                    | ProjectObligation::Shared { finding: f, .. } => (
                        f.task.obligation.site.callee_hint().to_owned(),
                        Some(Requirement::of(f)),
                    ),
                    ProjectObligation::SharedUnmatched { unknown, .. } => {
                        (unknown.observation.callee.clone(), None)
                    }
                };
                let (bs, hs) = (b.map(State::of), h.map(State::of));
                Entry {
                    class: classify(bs.as_ref(), hs.as_ref()),
                    id: id.clone(),
                    callee_hint,
                    requirement,
                    base: bs,
                    head: hs,
                }
            })
            .collect();
        entries.sort_by(|a, b| (a.class, &a.id).cmp(&(b.class, &b.id)));
        Diff {
            base,
            head,
            entries,
        }
    }

    fn comparable(&self) -> bool {
        self.base.comparable() && self.head.comparable()
    }
    fn complete(&self) -> bool {
        self.base.incomplete.is_empty() && self.head.incomplete.is_empty()
    }
    fn policy_changed(&self) -> bool {
        let (b, h) = (self.base.report.inputs(), self.head.report.inputs());
        b.policy_present != h.policy_present
            || b.policy_digest != h.policy_digest
            || b.policy_version != h.policy_version
    }
    fn count(&self, class: Class) -> u64 {
        self.entries.iter().filter(|e| e.class == class).count() as u64
    }
    fn attention(&self) -> u64 {
        self.entries.iter().filter(|e| e.attention()).count() as u64
    }
    fn unjudged(&self) -> u64 {
        self.entries.iter().filter(|e| e.unjudged()).count() as u64
    }
    /// Exit 0 only for comparable, complete sides analyzed under the same policy
    /// with no attention item. Each side is judged under its own policy, so a
    /// weakened head policy could otherwise make a lost protection read as a gain.
    fn clean(&self) -> bool {
        self.comparable() && self.complete() && !self.policy_changed() && self.attention() == 0
    }

    fn summary(&self) -> String {
        let mut out = String::new();
        line(&mut out, TITLE);
        line(
            &mut out,
            format!(
                "comparable={} complete={} policy_changed={}",
                self.comparable(),
                self.complete(),
                self.policy_changed()
            ),
        );
        if self.policy_changed() {
            line(&mut out, POLICY_CHANGED);
            // A gain may come only from the head's policy, so it is shown for review.
            for entry in self.entries.iter().filter(|e| e.class == Class::Gained) {
                line(&mut out, entry.summary_line());
            }
        }
        for (name, side) in [("base", &self.base), ("head", &self.head)] {
            if !side.incomplete.is_empty() {
                let reasons: Vec<_> = side.incomplete.iter().copied().collect();
                line(
                    &mut out,
                    format!("incomplete {name}: {}", reasons.join(",")),
                );
            }
        }
        if !self.comparable() {
            for (name, side) in [("base", &self.base), ("head", &self.head)] {
                let why = if side.comparable() {
                    "deep analysis present"
                } else if side.report.inputs().policy_present {
                    "no deep analysis"
                } else {
                    "no deep analysis (no policy)"
                };
                line(
                    &mut out,
                    format!(
                        "{name}: {why}; syntax_sinks={} sink_sites={} Unknown(UnsupportedLanguage)",
                        side.report.syntax_sinks().len(),
                        side.report.coverage().sink_sites
                    ),
                );
            }
        }
        let base = language_counts(self.base.report, "base", &mut out);
        let head = language_counts(self.head.report, "head", &mut out);
        for language in base.keys().chain(head.keys()).collect::<BTreeSet<_>>() {
            let left = base.get(language);
            let right = head.get(language);
            if left.is_some_and(LanguageCounts::has_gap)
                || right.is_some_and(LanguageCounts::has_gap)
            {
                let show = |counts: Option<&LanguageCounts<'_>>| {
                    counts.map_or_else(|| "missing".to_owned(), LanguageCounts::summary)
                };
                line(
                    &mut out,
                    format!(
                        "language={language:?} counted, not compared: base: {}; head: {}",
                        show(left),
                        show(right)
                    ),
                );
            }
        }
        // Zero counts from a side without deep analysis would read as "no changes".
        if self.comparable() {
            let counts: Vec<_> = CLASSES
                .iter()
                .map(|&class| format!("{}={}", class.name(), self.count(class)))
                .collect();
            line(&mut out, counts.join(" "));
        } else {
            line(
                &mut out,
                "not comparable: at least one side has no deep analysis",
            );
        }
        for entry in self.entries.iter().filter(|e| e.attention()) {
            line(&mut out, entry.summary_line());
        }
        let unjudged = self.unjudged();
        if !self.clean() {
            line(
                &mut out,
                format!(
                    "needs attention: attention_items={} complete={} comparable={} policy_changed={}",
                    self.attention(),
                    self.complete(),
                    self.comparable(),
                    self.policy_changed()
                ),
            );
        } else if unjudged == 0 {
            line(&mut out, CLEAN);
        }
        if unjudged > 0 {
            line(&mut out, unjudged_text(unjudged));
        }
        out
    }
}

impl ToCanonical for Diff<'_> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|o| {
            o.field("schema", SCHEMA);
            o.field("comparison", COMPARISON);
            o.field("comparable", &self.comparable());
            o.field("complete", &self.complete());
            o.field("policy_changed", &self.policy_changed());
            // A changed policy always needs attention, whatever the item count.
            o.field("policy_attention", &self.policy_changed());
            o.field("attention", &self.attention());
            o.field("base", &SideView(&self.base));
            o.field("head", &SideView(&self.head));
            o.field(
                "counts",
                &CLASSES
                    .iter()
                    .map(|&class| (class.name().to_owned(), self.count(class)))
                    .collect::<BTreeMap<_, _>>(),
            );
            o.field("entries", &self.entries);
        })
    }
}

struct SideView<'s, 'a>(&'s Side<'a>);

impl ToCanonical for SideView<'_, '_> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|o| self.0.write(o))
    }
}

#[test]
fn changed_candidate_attention_requires_both_states() {
    let state = |name: &str, causes| State {
        name: name.into(),
        causes,
        at: "src/a.ts:4:3".into(),
        slice: None,
        missing: vec![],
    };
    for (from, to, class, attention) in [
        ("Unknown", "StaticCandidate", Class::Changed, true),
        ("Unknown", "Unknown", Class::Changed, false),
        ("Unknown", "Unresolved", Class::Changed, false),
        ("Unresolved", "StaticCandidate", Class::Changed, false),
        (
            "StaticCandidate",
            "StaticCandidate",
            Class::Unchanged,
            false,
        ),
        ("Unknown", EUM, Class::Gained, false),
        (EUM, "StaticCandidate", Class::Lost, true),
    ] {
        let base = Some(state(
            from,
            if from == "Unknown" {
                vec!["DynamicCall"]
            } else {
                vec![]
            },
        ));
        let head = Some(state(
            to,
            if to == "Unknown" {
                vec!["UnsupportedConstruct"]
            } else {
                vec![]
            },
        ));
        let entry = Entry {
            class: classify(base.as_ref(), head.as_ref()),
            id: "a".into(),
            callee_hint: "save".into(),
            requirement: None,
            base,
            head,
        };
        assert_eq!(entry.class, class, "{from} -> {to}");
        assert_eq!(entry.attention(), attention, "{from} -> {to}");
    }
}

#[test]
fn unjudged_needs_both_sides_and_no_established_check() {
    let open = [
        "StaticCandidate",
        "ReproducedViolation",
        "ReproducedRegression",
        "Unknown",
        "Unresolved",
        "Conflict",
        "a state of a later version",
    ];
    for base in open {
        for head in open {
            assert!(unjudged(Some(base), Some(head)), "{base} -> {head}");
        }
        assert!(!unjudged(Some(base), Some(EUM)), "{base}");
        assert!(!unjudged(Some(EUM), Some(base)), "{base}");
        assert!(!unjudged(Some(base), None), "{base}");
        assert!(!unjudged(None, Some(base)), "{base}");
    }
    assert!(!unjudged(Some(EUM), Some(EUM)));
    assert!(!unjudged(None, None));
}

/// Unknown writes can stand in a complete comparison without an attention item.
#[test]
fn unknown_writes_are_not_called_clean() {
    use crate::shared_fixture::{Case, injected};
    for (case, sentence) in [
        (
            Case::Successful,
            "2 writes had no established check on either side, this comparison cannot say if one of them lost a check",
        ),
        (
            Case::Lost,
            "3 writes had no established check on either side, this comparison cannot say if one of them lost a check",
        ),
    ] {
        let report = injected(case);
        let diff = Diff::new(&report, &report);
        // The exit code stays 0, only the words differ.
        assert!(diff.complete() && diff.clean());
        let summary = diff.summary();
        assert!(!summary.contains(CLEAN), "{summary}");
        assert!(summary.ends_with(&format!("\n{sentence}\n")), "{summary}");
    }
}

#[test]
fn diff_counts_shared_route() {
    use crate::shared_fixture::{Case, injected};
    let plain = injected(Case::Plain);
    let p = injected(Case::Mixed);
    for base in [&plain, &p] {
        let d = Diff::new(base, &p);
        assert!(d.head.incomplete.contains("shared_route_failure"));
        assert_eq!(
            d.base.incomplete.contains("shared_route_failure"),
            !base.shared().is_empty()
        );
        assert!(!d.complete());
        assert!(!d.clean());
        assert_eq!(d.entries.len(), 3);
        let states: Vec<_> = d.entries.iter().map(|e| e.head.as_ref().unwrap()).collect();
        assert_eq!(states.iter().filter(|s| s.established()).count(), 1);
        assert_eq!(states.iter().filter(|s| s.unknown()).count(), 2);
        assert!(states.iter().any(|s| s.causes == ["UnsupportedConstruct"]));
        assert!(states.iter().any(|s| s.causes == ["DynamicCall"]));
    }
    let stripped = p.with_shared(BTreeMap::new());
    assert_eq!(
        Diff::new(&plain, &stripped).summary(),
        Diff::new(&plain, &plain).summary()
    );
    assert_eq!(
        to_compact_document(&Diff::new(&plain, &stripped)),
        to_compact_document(&Diff::new(&plain, &plain))
    );
}

#[test]
fn diff_shared_unmatched_slice_is_null() {
    use crate::shared_fixture::{Case, injected};
    use serde_json::Value;

    let report = injected(Case::Mixed);
    let diff = Diff::new(&report, &report);
    let doc: Value = serde_json::from_str(&to_compact_document(&diff)).unwrap();
    let mut counts = (0, 0);
    for entry in doc["entries"].as_array().unwrap() {
        let id = entry["id"].as_str().unwrap();
        let expected = match diff.head.obligations[id] {
            ProjectObligation::Shared { finding, .. } => {
                counts.0 += 1;
                serde_json::from_str(&to_compact_document(&finding.task.obligation.slice_root))
                    .unwrap()
            }
            ProjectObligation::SharedUnmatched { .. } => {
                counts.1 += 1;
                Value::Null
            }
            ProjectObligation::Analysis(_) => panic!("unexpected analysis entry"),
        };
        for side in ["base", "head"] {
            assert_eq!(entry[side].get("slice"), Some(&expected), "{id} {side}");
        }
    }
    assert_eq!(counts, (2, 1));
}

#[test]
fn diff_shared_verdict_change_is_reported() {
    use crate::shared_fixture::{Case, injected};
    let base = injected(Case::Successful);
    let head = injected(Case::Lost);
    let d = Diff::new(&base, &head);
    assert!(d.complete());
    assert_eq!(d.count(Class::Lost), 1);
    assert_eq!(d.count(Class::Unchanged), 2);
    let entry = d.entries.iter().find(|e| e.class == Class::Lost).unwrap();
    assert_eq!(entry.head.as_ref().unwrap().at, "src/a.py:1:1");
    assert!(entry.base.as_ref().unwrap().established());
    assert!(entry.head.as_ref().unwrap().unknown());
    assert!(!d.clean());
}

#[cfg(test)]
fn single_site(shared: bool, binding: Option<&str>) -> ProjectReport {
    use crate::shared_fixture::{Case, injected};
    use veryn_core::{
        evidence::UnknownCause,
        report::{
            Report,
            project::{LocatedSinkUnknown, Observation, SharedFile},
        },
        task::EvidenceLedger,
    };
    let template = injected(Case::Successful);
    let (path, file) = template.shared().first_key_value().unwrap();
    let source = file.report.as_ref().unwrap();
    let empty = || Report {
        inputs: source.inputs.clone(),
        obligations: vec![],
        functions: vec![],
        coverage: Default::default(),
        unknowns: Default::default(),
    };
    let mut report = empty();
    let finding = &source.obligations[0];
    let mut unmatched = vec![];
    if let Some(binding) = binding {
        let mut task = finding.task.clone();
        task.obligation.stable_requirement.resource_binding = binding.into();
        task.id = task.obligation.id();
        task.ledger = EvidenceLedger::new(task.id);
        report.obligations.push(Finding {
            task,
            at: finding.at.clone(),
            taints: Default::default(),
        });
    } else {
        assert!(shared);
        let site = finding.task.obligation.site.clone();
        unmatched.push(LocatedSinkUnknown {
            observation: Observation {
                language: "python",
                owner: site.function().clone(),
                callee: site.callee_hint().into(),
                site,
                at: finding.at.clone(),
                start: 0,
                end: 1,
                legacy_site: None,
            },
            causes: vec![UnknownCause::UnsupportedConstruct],
        });
    }
    let mut files = BTreeMap::new();
    let analysis = if shared {
        files.insert(
            path.clone(),
            SharedFile {
                grammar: file.grammar.clone(),
                report: Some(report),
                unmatched,
                failure: None,
            },
        );
        empty()
    } else {
        report
    };
    test_project(&template, Some(analysis)).with_shared(files)
}

#[cfg(test)]
fn test_project(
    template: &ProjectReport,
    analysis: Option<veryn_core::report::Report>,
) -> ProjectReport {
    use veryn_core::report::project::{ParserBounds, ProjectInputs};
    let i = template.inputs();
    ProjectReport::new(
        ProjectInputs {
            project_digest: i.project_digest,
            policy_present: true,
            policy_digest: i.policy_digest,
            policy_version: i.policy_version,
            registry_version: i.registry_version,
            parser_version: i.parser_version,
            grammars: i.grammars.clone(),
            bounds: ParserBounds {
                max_bytes: 1,
                max_depth: 1,
                max_nodes: 1,
                max_progress_checks: 1,
                max_key_bytes: 1,
            },
        },
        analysis,
        Default::default(),
        vec![],
        vec![],
        false,
    )
}

#[cfg(test)]
fn shared_without_strict(analyzed: bool) -> ProjectReport {
    use crate::shared_fixture::{Case, injected};
    use veryn_core::report::{
        Report,
        project::{SharedFailure, SharedFile},
    };
    let template = injected(Case::Mixed);
    let mut files = BTreeMap::new();
    files.insert(
        RepoPath::new("failed.py").unwrap(),
        SharedFile {
            grammar: "python".into(),
            report: None,
            unmatched: vec![],
            failure: Some(SharedFailure::Compile),
        },
    );
    if analyzed {
        files.insert(
            RepoPath::new("ok.py").unwrap(),
            SharedFile {
                grammar: "python".into(),
                report: Some(Report {
                    inputs: template.analysis().unwrap().inputs.clone(),
                    obligations: vec![],
                    functions: vec![],
                    coverage: Default::default(),
                    unknowns: Default::default(),
                }),
                unmatched: vec![],
                failure: None,
            },
        );
    }
    test_project(&template, None).with_shared(files)
}

#[test]
fn deep_ran_needs_a_report() {
    use crate::shared_fixture::{Case, injected};
    for case in [
        Case::Plain,
        Case::Failure,
        Case::Mixed,
        Case::Lost,
        Case::Successful,
    ] {
        let report = injected(case);
        assert!(report.analysis().is_some());
        assert!(deep_ran(&report));
    }
    let failed = shared_without_strict(false);
    assert!(!deep_ran(&test_project(&failed, None)));
    assert!(!deep_ran(&failed));
    let mixed = shared_without_strict(true);
    assert!(deep_ran(&mixed));
    let side = Side::new(&mixed);
    assert!(side.comparable());
    assert!(side.incomplete.contains("shared_route_failure"));
    assert!(!side.incomplete.contains("no_deep_analysis"));
}

#[test]
fn comparable_needs_both_sides() {
    let failed = shared_without_strict(false);
    let analyzed = shared_without_strict(true);
    assert!(!Diff::new(&failed, &analyzed).comparable());
    assert!(!Diff::new(&analyzed, &failed).comparable());
    assert!(Diff::new(&analyzed, &analyzed).comparable());
}

#[test]
fn diff_shared_requirement_change_matches_analysis() {
    let compare = |shared| {
        let base = single_site(shared, Some("doc"));
        let head = single_site(shared, Some("other"));
        let d = Diff::new(&base, &head);
        assert!(d.complete());
        assert_eq!(d.count(Class::Removed), 1);
        assert_eq!(d.count(Class::Added), 1);
        assert_eq!(d.entries.len(), 2);
        assert!(!d.clean());
        d.entries
            .into_iter()
            .map(|e| (e.id, e.class))
            .collect::<Vec<_>>()
    };
    assert_eq!(compare(true), compare(false));
}

#[test]
fn diff_shared_matched_to_unmatched_is_attention() {
    let base = single_site(true, Some("doc"));
    let head = single_site(true, None);
    let d = Diff::new(&base, &head);
    assert!(d.complete());
    assert_eq!(d.count(Class::Removed), 1);
    assert_eq!(d.count(Class::Added), 1);
    assert_eq!(d.attention(), 2);
    assert!(!d.clean());
    let removed = d
        .entries
        .iter()
        .find(|e| e.class == Class::Removed)
        .unwrap();
    assert!(removed.base.as_ref().unwrap().established());
    let added = d.entries.iter().find(|e| e.class == Class::Added).unwrap();
    assert!(added.head.as_ref().unwrap().unknown());
}

#[test]
fn shared_failure_never_passes() {
    use crate::shared_fixture::{Case, injected};
    let plain = injected(Case::Plain);
    let failed = injected(Case::Failure);
    assert!(Diff::new(&plain, &plain).clean());
    for d in [Diff::new(&plain, &failed), Diff::new(&failed, &plain)] {
        assert!(!d.complete());
        assert!(!d.clean());
        assert!(d.summary().contains("shared_route_failure"));
    }
}

/// Repository text must never start a new line or reorder the terminal display.
fn line(out: &mut String, text: impl Display) {
    for ch in text.to_string().chars() {
        if ch.is_control() {
            out.extend(ch.escape_default());
        } else if matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{206f}')
        {
            out.extend(ch.escape_unicode());
        } else {
            out.push(ch);
        }
    }
    out.push('\n');
}

#[cfg(test)]
#[test]
fn syntax_uses_exact_file_rows_only() {
    let row = LanguageRow {
        enumeration_complete: true,
        ..Default::default()
    };
    let mut counts = BTreeMap::from([(
        "go",
        LanguageCounts {
            row: &row,
            syntax: 0,
        },
    )]);
    let files = BTreeMap::from([("a/file.ts", "go")]);
    let mut out = String::new();
    count_syntax(&mut counts, &files, "b/file.ts", "base", &mut out);
    assert_eq!(
        out,
        "base: syntax sink at \"b/file.ts\" has no file row; language unassigned\n"
    );
    assert!(!counts["go"].has_gap());
    count_syntax(&mut counts, &files, "a/file.ts", "head", &mut out);
    assert_eq!(counts["go"].syntax, 1);
    assert!(counts["go"].has_gap());
}
