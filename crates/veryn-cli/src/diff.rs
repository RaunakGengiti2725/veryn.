//! `veryn diff <base-dir> <head-dir>`: two independent cold analyses, compared
//! obligation by obligation.
//!
//! This is a comparison of two cold runs, not a relational proof. Obligations are
//! keyed by their content-derived id, never by position or callee hint. Missing
//! data never makes a change look fine: an absent obligation, an incomplete side,
//! a changed policy or a side without deep analysis always needs attention.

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
    report::{Finding, project::ProjectReport},
    task::TaskState,
};
use veryn_store::capture::{self, ProjectOptions};
use veryn_verify::cold;

pub const USAGE: &str =
    "usage: veryn diff <base-dir> <head-dir> [--format <summary|json>] [--pretty] [--threads <n>]";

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
}

fn directory(arg: &OsString) -> Option<&Path> {
    (!arg.is_empty() && !arg.as_encoded_bytes().starts_with(b"-")).then(|| Path::new(arg))
}

fn parse(args: &[OsString]) -> Option<Options<'_>> {
    let [base, head, flags @ ..] = args else {
        return None;
    };
    let (base, head) = (directory(base)?, directory(head)?);
    let (mut format, mut pretty, mut threads) = (None, false, None);
    let mut rest = flags.iter();
    while let Some(flag) = rest.next() {
        match flag.to_str()? {
            "--format" if format.is_none() => format = Some(rest.next()?.to_str()?),
            "--format=summary" if format.is_none() => format = Some("summary"),
            "--format=json" if format.is_none() => format = Some("json"),
            "--pretty" if !pretty => pretty = true,
            "--threads" if threads.is_none() => {
                let n = super::decimal(rest.next()?)?;
                if !cold::Driver::supports_threads(n) {
                    return None;
                }
                threads = Some(n);
            }
            _ => return None,
        }
    }
    let json = match format.unwrap_or("summary") {
        "json" => true,
        "summary" if !pretty => false,
        _ => return None,
    };
    Some(Options {
        base,
        head,
        json,
        pretty,
        threads,
    })
}

/// Runs the subcommand. `args` excludes the leading `diff`.
pub fn main(args: &[OsString]) -> ExitCode {
    let Some(options) = parse(args) else {
        eprintln!("{USAGE}");
        return ExitCode::from(64);
    };
    // The whole document is built before anything reaches stdout.
    let (document, status) = match run(&options) {
        Ok(done) => done,
        Err(error) => {
            eprintln!("veryn: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut stdout = io::stdout().lock();
    if let Err(error) = stdout
        .write_all(document.as_bytes())
        .and_then(|()| stdout.flush())
    {
        eprintln!("veryn: {error}");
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
        )?;
        Ok(driver.analyze_project(&snapshot, None)?)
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
    Ok((document, if diff.clean() { 0 } else { 3 }))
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
    /// What the report says is missing, for a StaticCandidate.
    missing: Vec<String>,
}

impl State {
    fn of(finding: &Finding) -> Self {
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
    requirement: Requirement,
    base: Option<State>,
    head: Option<State>,
}

impl Entry {
    fn attention(&self) -> bool {
        match self.class {
            Class::Removed | Class::Lost | Class::NewUnknown => true,
            Class::Added => !self.head.as_ref().is_some_and(State::established),
            Class::Gained | Class::Changed | Class::Unchanged => false,
        }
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

/// What one side contributes, and every reason it is incomplete.
struct Side<'a> {
    report: &'a ProjectReport,
    incomplete: BTreeSet<&'static str>,
    obligations: BTreeMap<String, &'a Finding>,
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
        flag(report.analysis().is_none(), "no_deep_analysis");
        flag(!report.shared().is_empty(), "shared_route_not_counted");
        flag(!c.enumeration_complete, "enumeration_incomplete");
        flag(c.lower_bound, "lower_bound");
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
        if let Some(deep) = report.analysis() {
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
            for finding in &deep.obligations {
                // A repeated id would hide one obligation behind another.
                if obligations
                    .insert(finding.task.id.to_string(), finding)
                    .is_some()
                {
                    flag(true, "duplicate_obligation_id");
                }
            }
        }
        Side {
            report,
            incomplete,
            obligations,
        }
    }

    fn comparable(&self) -> bool {
        self.report.analysis().is_some()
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
                let (bs, hs) = (b.map(State::of), h.map(State::of));
                Entry {
                    class: classify(bs.as_ref(), hs.as_ref()),
                    id: id.clone(),
                    callee_hint: shown.task.obligation.site.callee_hint().to_owned(),
                    requirement: Requirement::of(shown),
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
        if self.clean() {
            line(&mut out, CLEAN);
        } else {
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
fn diff_with_shared_side_is_not_clean() {
    let (plain, promoted) = crate::shared_fixture::promoted();
    for base in [&plain, &promoted] {
        let diff = Diff::new(base, &promoted);
        assert!(diff.head.incomplete.contains("shared_route_not_counted"));
        assert_eq!(
            diff.base.incomplete.contains("shared_route_not_counted"),
            !base.shared().is_empty()
        );
        assert!(!diff.complete());
        assert!(!diff.clean());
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
