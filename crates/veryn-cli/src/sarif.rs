//! SARIF 2.1.0 projection of the report that the gcc stream prints.
//!
//! One result per located gcc line, in gcc order, plus one location-free
//! `veryn.IncompleteCoverage` result whenever coverage has a gap. Verdicts are copied,
//! never recomputed. Columns are UTF-8 byte offsets, which SARIF cannot express, so
//! regions carry `startLine` only and the byte column goes in `properties.utf8Column`.

use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use veryn_core::{
    evidence::{EvidenceClass, Location},
    report::{Coverage, Finding, Report, project::ProjectReport},
    task::{ResolvedClass, TaskState},
};

/// Rule ids and descriptions. The index is the SARIF `ruleIndex`.
const RULES: [(&str, &str); 12] = [
    (
        "veryn.EstablishedUnderModel",
        "The obligation holds under the stated model and assumptions.",
    ),
    (
        "veryn.BoundedCheckCompleted",
        "A bounded check completed within its recorded bounds.",
    ),
    (
        "veryn.StaticCandidate",
        "Static evidence shows a possible violation.",
    ),
    ("veryn.ReproducedViolation", "A violation was reproduced."),
    ("veryn.ReproducedRegression", "A regression was reproduced."),
    (
        "veryn.Unknown",
        "The obligation could not be decided; see the causes.",
    ),
    ("veryn.Conflict", "Static and replay evidence disagree."),
    (
        "veryn.Unresolved",
        "The obligation was not resolved in this run.",
    ),
    (
        "veryn.UnknownObservation",
        "Part of the code could not be analyzed; see the cause.",
    ),
    (
        "veryn.UnmodeledSink",
        "A possible sink is not modeled by the policy.",
    ),
    (
        "veryn.IncompleteCoverage",
        "Some files or functions were not fully analyzed, and no result covers them.",
    ),
    (
        "veryn.UnverifiedSyntaxGuard",
        "A guard-like call was matched by syntax only and was not verified. It is not evidence that any obligation holds.",
    ),
];

const UNKNOWN: usize = 5;
const CONFLICT: usize = 6;
const UNRESOLVED: usize = 7;
const OBSERVATION: usize = 8;
const SINK: usize = 9;
const INCOMPLETE: usize = 10;
const GUARD: usize = 11;

/// SARIF `kind` and `level` for a rule. Only a `fail` result has a level other than
/// `none`, and only the two proof classes are `pass`.
fn kind_level(rule: usize) -> (&'static str, &'static str) {
    match rule {
        0 | 1 => ("pass", "none"),
        2..=4 => ("fail", "warning"),
        UNKNOWN | UNRESOLVED | OBSERVATION | INCOMPLETE => ("open", "none"),
        CONFLICT | SINK => ("review", "none"),
        GUARD => ("informational", "none"),
        _ => unreachable!("rule index {rule} out of range"),
    }
}

/// Rule index and gcc message class of an obligation state.
fn obligation(state: &TaskState) -> (usize, String) {
    match state {
        TaskState::Resolved(class) => {
            let rule = match class {
                ResolvedClass::EstablishedUnderModel => 0,
                ResolvedClass::BoundedCheckCompleted => 1,
                ResolvedClass::StaticCandidate => 2,
                ResolvedClass::ReproducedViolation => 3,
                ResolvedClass::ReproducedRegression => 4,
            };
            (rule, EvidenceClass::from(*class).to_string())
        }
        TaskState::Unknown(causes) => {
            let labels: Vec<_> = causes.iter().map(|cause| cause.as_str()).collect();
            (UNKNOWN, format!("Unknown({})", labels.join(",")))
        }
        TaskState::Conflict(_) => (CONFLICT, "Conflict".into()),
        TaskState::Unresolved => (UNRESOLVED, "Unresolved".into()),
    }
}

/// A repo-relative URI reference: every byte outside RFC 3986 unreserved characters
/// and `/` is percent-encoded with uppercase hex.
fn uri(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn physical(at: &Location) -> Value {
    json!({
        "artifactLocation": {
            "uri": uri(at.path().as_str()),
            "uriBaseId": "SRCROOT"
        },
        "region": { "startLine": at.line().get() }
    })
}

fn plain(text: String) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if matches!(ch, '[' | ']') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// The `codeFlows` and `relatedLocations` members of one result. Empty unless
/// `rule` is one of the three failing rules.
fn flow_fields(
    rule: usize,
    steps: &[(&Location, &str)],
    near_misses: &[(&Location, &str, &str)],
    resource: Option<&str>,
) -> Vec<(&'static str, Value)> {
    if !matches!(rule, 2..=4) {
        return Vec::new();
    }
    let mut fields = Vec::new();
    if !steps.is_empty() {
        let locations: Vec<Value> = steps
            .iter()
            .enumerate()
            .map(|(index, (at, note))| {
                json!({
                    "executionOrder": index + 1,
                    "location": {
                        "message": { "text": plain(format!("{note:?}")) },
                        "physicalLocation": physical(at),
                        "properties": { "utf8Column": at.column().get() }
                    }
                })
            })
            .collect();
        fields.push((
            "codeFlows",
            json!([{ "threadFlows": [{ "locations": locations }] }]),
        ));
    }
    let mut seen = BTreeSet::new();
    let mut related = Vec::new();
    let target = match resource {
        Some(resource) => format!("{resource:?}"),
        None => "(no resource)".into(),
    };
    for &(at, callee, covers) in near_misses {
        if !seen.insert((at, callee, covers)) {
            continue;
        }
        let text = plain(format!(
            "near miss: check {callee:?} covers {covers:?}, not {target}"
        ));
        related.push(json!({
            "id": related.len() + 1,
            "message": { "text": text },
            "physicalLocation": physical(at),
            "properties": { "utf8Column": at.column().get() }
        }));
    }
    if !related.is_empty() {
        fields.push(("relatedLocations", Value::Array(related)));
    }
    fields
}

fn finding_flows(rule: usize, finding: &Finding) -> Vec<(&'static str, Value)> {
    let TaskState::Resolved(class) = &finding.task.state else {
        return Vec::new();
    };
    let target = EvidenceClass::from(*class);
    let mut evidence: Vec<_> = finding
        .task
        .ledger
        .evidence_log()
        .filter(|item| item.body().class == target)
        .collect();
    evidence.sort_by_key(|item| (&item.body().checker, item.body().class.as_str(), item.id()));
    let steps: Vec<(&Location, &str)> = evidence
        .iter()
        .find_map(|item| {
            item.body()
                .path_witness
                .as_ref()
                .filter(|witness| !witness.steps.is_empty())
        })
        .map(|witness| {
            witness
                .steps
                .iter()
                .map(|step| (&step.at, step.note.as_str()))
                .collect()
        })
        .unwrap_or_default();
    let mut near_misses = Vec::new();
    for item in &evidence {
        for miss in &item.body().near_misses {
            near_misses.push((&miss.at, miss.guard.callee_hint(), miss.covers.as_str()));
        }
    }
    flow_fields(
        rule,
        &steps,
        &near_misses,
        finding.task.requirement.resource.as_deref(),
    )
}

fn result(rule: usize, text: String, at: Option<&Location>, task: Option<String>) -> Value {
    let (kind, level) = kind_level(rule);
    let mut result = Map::new();
    result.insert("kind".into(), kind.into());
    result.insert("level".into(), level.into());
    if let Some(at) = at {
        result.insert(
            "locations".into(),
            json!([{ "physicalLocation": physical(at) }]),
        );
    }
    result.insert("message".into(), json!({ "text": text }));
    if let Some(id) = task {
        result.insert(
            "partialFingerprints".into(),
            json!({ "veryn/taskId/v1": id }),
        );
    }
    if let Some(at) = at {
        result.insert(
            "properties".into(),
            json!({ "utf8Column": at.column().get() }),
        );
    }
    result.insert("ruleId".into(), RULES[rule].0.into());
    result.insert("ruleIndex".into(), rule.into());
    Value::Object(result)
}

/// Deep coverage counters with the gcc names.
#[derive(Default)]
struct Deep {
    files: usize,
    skipped: usize,
    excluded_dirs: usize,
    partial: usize,
    unknown_functions: usize,
    unknown_observations: usize,
    unlocated_observations: usize,
    unmodeled_sinks: usize,
    obligations: usize,
}

impl Deep {
    fn properties(&self) -> Value {
        json!({
            "excluded_dirs": self.excluded_dirs,
            "files": self.files,
            "obligations": self.obligations,
            "partial": self.partial,
            "skipped": self.skipped,
            "unknown_functions": self.unknown_functions,
            "unknown_observations": self.unknown_observations,
            "unmodeled_sinks": self.unmodeled_sinks
        })
    }

    fn gaps(&self) -> String {
        format!(
            "skipped={},partial={},unknown_functions={},unlocated_observations={}",
            self.skipped, self.partial, self.unknown_functions, self.unlocated_observations
        )
    }

    fn has_gap(&self) -> bool {
        self.skipped + self.partial + self.unknown_functions + self.unlocated_observations > 0
    }
}

/// The located results of a deep report, in gcc order, and its counters.
fn deep_results(report: &Report, results: &mut Vec<Value>, counts: &mut Deep) {
    for finding in &report.obligations {
        let (rule, class) = obligation(&finding.task.state);
        let text = format!("{class} id={}", finding.task.id);
        let mut entry = result(
            rule,
            text,
            Some(&finding.at),
            Some(finding.task.id.to_string()),
        );
        if let Value::Object(map) = &mut entry {
            for (key, value) in finding_flows(rule, finding) {
                map.insert(key.into(), value);
            }
        }
        results.push(entry);
    }
    let mut unlocated_observations = 0;
    for observation in &report.unknowns {
        if let Some(at) = &observation.at {
            let text = format!("UnknownObservation({})", observation.cause.as_str());
            results.push(result(OBSERVATION, text, Some(at), None));
        } else {
            unlocated_observations += 1;
        }
    }
    let inventory = &report.coverage;
    for sink in &inventory.unmodeled_sinks {
        results.push(result(SINK, "UnmodeledSink".into(), Some(&sink.at), None));
    }
    counts.files += inventory.files.len();
    counts.skipped += inventory.skipped_files.len();
    counts.excluded_dirs += inventory.excluded_dirs.len();
    counts.partial += report
        .functions
        .iter()
        .filter(|f| f.coverage == Coverage::Partial)
        .count();
    counts.unknown_functions += inventory.unknown_functions.len();
    counts.unknown_observations += report.unknowns.len();
    counts.unlocated_observations += unlocated_observations;
    counts.unmodeled_sinks += inventory.unmodeled_sinks.len();
    counts.obligations += report.obligations.len();
}

fn document(results: Vec<Value>, properties: Value, pretty: bool) -> String {
    let rules: Vec<Value> = RULES
        .iter()
        .map(|(id, text)| json!({ "id": id, "shortDescription": { "text": text } }))
        .collect();
    let sarif = json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "runs": [{
            "properties": { "veryn": properties },
            "results": results,
            "tool": {
                "driver": {
                    "name": "veryn",
                    "rules": rules,
                    "semanticVersion": env!("CARGO_PKG_VERSION")
                }
            }
        }],
        "version": "2.1.0"
    });
    let mut out = if pretty {
        serde_json::to_string_pretty(&sarif)
    } else {
        serde_json::to_string(&sarif)
    }
    .expect("a serde_json Value always serializes");
    out.push('\n');
    out
}

/// The legacy route: the same report that `gcc::render` prints.
pub fn render(report: &Report, pretty: bool) -> String {
    let mut results = Vec::new();
    let mut counters = Deep::default();
    deep_results(report, &mut results, &mut counters);
    if counters.has_gap() {
        let text = format!("IncompleteCoverage({})", counters.gaps());
        results.push(result(INCOMPLETE, text, None, None));
    }
    document(results, counters.properties(), pretty)
}

/// Every reason the project report is incomplete. These are the predicates `veryn diff`
/// applies to each side, so a SARIF run without a gap result is exactly a side that
/// `veryn diff` calls complete.
fn incomplete_reasons(report: &ProjectReport) -> BTreeSet<&'static str> {
    use veryn_core::report::project::ProjectObligation;

    let mut incomplete = BTreeSet::new();
    let c = report.coverage();
    let mut flag = |cond: bool, reason| {
        if cond {
            incomplete.insert(reason);
        }
    };
    flag(!report.inputs().policy_present, "no_policy");
    flag(!crate::diff::deep_ran(report), "no_deep_analysis");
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
                .any(|f| f.coverage != Coverage::Complete),
            "functions_not_complete",
        );
    }
    // Use the same cross-route identities as diff, including unmatched sites.
    let mut ids = BTreeSet::new();
    for item in report.obligations() {
        let id = match item {
            ProjectObligation::Analysis(finding) | ProjectObligation::Shared { finding, .. } => {
                finding.task.id.to_string()
            }
            ProjectObligation::SharedUnmatched { unknown, .. } => {
                veryn_core::id::ObligationId::derive(&unknown.observation.site).to_string()
            }
        };
        flag(!ids.insert(id), "duplicate_obligation_id");
    }
    incomplete
}

/// Project obligation totals by evidence class, as gcc's `project obligations` note.
fn obligation_totals(report: &ProjectReport) -> Value {
    use veryn_core::evidence::EvidenceClass::*;
    let mut counts = [0usize; 8];
    for obligation in report.obligations() {
        let slot = match obligation.class() {
            Some(EstablishedUnderModel) => 1,
            Some(StaticCandidate) => 2,
            Some(BoundedCheckCompleted) => 3,
            Some(ReproducedRegression | ReproducedViolation) => 4,
            Some(Unknown) => 5,
            Some(Conflict) => 6,
            None => 7,
            Some(ConventionDeviation) => unreachable!("advisories cannot resolve tasks"),
        };
        counts[0] += 1;
        counts[slot] += 1;
    }
    json!({
        "bounded": counts[3],
        "candidate": counts[2],
        "conflict": counts[6],
        "established": counts[1],
        "reproduced": counts[4],
        "total": counts[0],
        "unknown": counts[5],
        "unresolved": counts[7]
    })
}

/// The project route: the same report that `project::render(report, true)` prints.
pub fn render_project(report: &ProjectReport, pretty: bool) -> String {
    let mut results = Vec::new();
    let mut properties = Map::new();
    let mut deep = Deep::default();
    if let Some(inner) = report.analysis() {
        deep_results(inner, &mut results, &mut deep);
    }
    let failures: Vec<_> = report
        .shared_failures()
        .map(|(path, _)| path.as_str())
        .collect();
    if !failures.is_empty() {
        properties.insert("shared_failures".into(), json!(failures));
    }
    for sink in report.syntax_sinks() {
        let s = &sink.0;
        let text = format!(
            "Unknown(UnsupportedLanguage) syntax sink language={:?} callee={:?}",
            s.language, s.callee
        );
        results.push(result(UNKNOWN, text, Some(&s.at), None));
    }
    for g in report.syntax_guards() {
        let text = format!(
            "unverified syntax guard language={:?} callee={:?}",
            g.language, g.callee
        );
        results.push(result(GUARD, text, Some(&g.at), None));
    }
    let c = report.coverage();
    let mut files = Vec::new();
    for file in &c.files {
        for d in &file.diagnostics {
            let text = format!("{} language={:?}", d.cause, file.language);
            results.push(result(OBSERVATION, text, Some(&d.at), None));
        }
        if !file.enumeration_complete || !file.causes.is_empty() || file.status != "indexed" {
            files.push(json!({
                "causes": file.causes.iter().collect::<Vec<_>>(),
                "enumeration_complete": file.enumeration_complete,
                "language": file.language,
                "path": file.path.as_str(),
                "status": file.status
            }));
        }
    }
    // The shared route follows the project coverage note, as in gcc output.
    // Each shared file keeps its own counters, like gcc's per-file note.
    let mut shared = Vec::new();
    for (path, file) in report.shared() {
        let counts = file.report.as_ref().map(|inner| {
            let mut counts = Deep::default();
            deep_results(inner, &mut results, &mut counts);
            counts.properties()
        });
        for unknown in &file.unmatched {
            let causes: Vec<_> = unknown.causes.iter().map(|c| c.as_str()).collect();
            let text = format!(
                "Unknown({}) shared sink grammar={:?} callee={:?}",
                causes.join(","),
                file.grammar,
                unknown.observation.callee
            );
            results.push(result(UNKNOWN, text, Some(&unknown.observation.at), None));
        }
        shared.push(json!({
            "deep": counts,
            "failure": file.failure.map(|f| format!("{f:?}")),
            "grammar": file.grammar,
            "path": path.as_str()
        }));
    }
    let excluded: Vec<&str> = c.excluded_dirs.iter().map(|d| d.as_str()).collect();
    let non_source: Vec<Value> = c
        .non_source
        .iter()
        .map(|(path, kind)| json!({ "kind": kind, "path": path.as_str() }))
        .collect();
    let languages: Vec<Value> = c
        .languages
        .iter()
        .map(|row| {
            json!({
                "enumeration_complete": row.enumeration_complete,
                "files": row.files,
                "functions": row.functions,
                "language": row.language,
                "sink_sites": row.sink_sites,
                "unanalyzed_sink_sites": row.unanalyzed_sink_sites
            })
        })
        .collect();
    let reasons = incomplete_reasons(report);
    if !reasons.is_empty() {
        let list: Vec<_> = reasons.iter().copied().collect();
        let text = format!("IncompleteCoverage({})", list.join(","));
        results.push(result(INCOMPLETE, text, None, None));
    }
    if report.analysis().is_some() {
        properties.insert("deep".into(), deep.properties());
    }
    if !report.shared().is_empty() {
        properties.insert("shared".into(), Value::Array(shared));
        properties.insert("obligations".into(), obligation_totals(report));
    }
    properties.insert("excluded_dirs".into(), json!(excluded));
    properties.insert("files".into(), Value::Array(files));
    properties.insert("incomplete".into(), json!(reasons));
    properties.insert("languages".into(), Value::Array(languages));
    properties.insert("non_source".into(), Value::Array(non_source));
    // Written only when present, so a run in which every entry matched keeps its bytes.
    if !c.unmatched_policy_entries.is_empty() {
        let entries = c
            .unmatched_policy_entries
            .iter()
            .map(|e| {
                json!({
                    "callee": e.callee,
                    "index": e.index,
                    "kind": e.kind,
                    "reason": e.reason
                })
            })
            .collect();
        properties.insert("unmatched_policy_entries".into(), Value::Array(entries));
    }
    if !c.possible_sinks.is_empty() {
        let calls = c
            .possible_sinks
            .iter()
            .map(|p| json!({ "at": p.at.to_string(), "callee": p.callee, "entries": p.entries }))
            .collect();
        properties.insert("possible_sinks".into(), Value::Array(calls));
    }
    properties.insert(
        "project".into(),
        json!({
            "dynamic_calls": c.dynamic_calls,
            "enumeration_complete": c.enumeration_complete,
            "excluded_dirs": c.excluded_dirs.len(),
            "files": c.files.len(),
            "functions": c.functions,
            "lower_bound": c.lower_bound,
            "matching": if c.matching_available { "available" } else { "unavailable" },
            "non_source": c.non_source.len(),
            "policy": report.policy_status(),
            "sink_sites": c.sink_sites,
            "unanalyzed_sink_sites": c.unanalyzed_sink_sites,
            "unmatched_calls": c.unmatched_calls
        }),
    );
    document(results, Value::Object(properties), pretty)
}

#[cfg(test)]
mod tests {
    use super::*;
    use veryn_core::evidence::UnknownCause;

    #[test]
    fn sarif_counts_shared_route() {
        use crate::shared_fixture::{Case, injected};
        for pretty in [false, true] {
            let mixed = injected(Case::Mixed);
            let doc: Value = serde_json::from_str(&render_project(&mixed, pretty)).unwrap();
            let run = &doc["runs"][0];
            let results = run["results"].as_array().unwrap();
            assert_eq!(results.len(), 4);
            let shared = mixed
                .shared()
                .first_key_value()
                .unwrap()
                .1
                .report
                .as_ref()
                .unwrap();
            let reference: Value = serde_json::from_str(&render(shared, pretty)).unwrap();
            assert_eq!(
                &results[..2],
                reference["runs"][0]["results"].as_array().unwrap()
            );
            for (i, entry) in results[..3].iter().enumerate() {
                let loc = &entry["locations"][0]["physicalLocation"];
                assert_eq!(loc["artifactLocation"]["uri"], "src/a.py");
                assert_eq!(loc["region"]["startLine"], i + 1);
                assert_eq!(entry["properties"]["utf8Column"], 1);
                assert_eq!(entry["kind"], if i == 0 { "pass" } else { "open" });
                assert_eq!(
                    entry["ruleId"],
                    if i == 0 { RULES[0].0 } else { RULES[UNKNOWN].0 }
                );
                assert_eq!(entry["level"], "none");
            }
            assert!(
                results[1]["message"]["text"]
                    .as_str()
                    .unwrap()
                    .contains("Unknown(DynamicCall)")
            );
            assert!(
                results[2]["message"]["text"]
                    .as_str()
                    .unwrap()
                    .contains("Unknown(UnsupportedConstruct)")
            );
            assert!(results[2].get("partialFingerprints").is_none());
            assert_eq!(results[3]["ruleIndex"], INCOMPLETE);
            let props = &run["properties"]["veryn"];
            assert_eq!(props["incomplete"], json!(["shared_route_failure"]));
            // The deep property counts only the legacy route; the shared route
            // keeps per-file counters and the project totals count all three.
            assert_eq!(props["deep"]["obligations"], 0);
            assert_eq!(props["shared"][0]["path"], "src/a.py");
            assert_eq!(props["shared"][0]["deep"]["obligations"], 2);
            assert_eq!(props["shared"][0]["failure"], Value::Null);
            assert_eq!(props["shared"][1]["path"], "z.py");
            assert_eq!(props["shared"][1]["deep"], Value::Null);
            assert_eq!(props["shared"][1]["failure"], "Compile");
            assert_eq!(props["obligations"]["total"], 3);
            assert_eq!(props["obligations"]["established"], 1);
            assert_eq!(props["obligations"]["unknown"], 2);
            assert_eq!(props["shared_failures"], json!(["z.py"]));
            assert_eq!(
                render_project(&mixed.with_shared(Default::default()), pretty),
                render_project(&injected(Case::Plain), pretty)
            );
            let successful = render_project(&injected(Case::Successful), pretty);
            assert!(!successful.contains("shared_route_not_counted"));
            assert!(!successful.contains("shared_route_failure"));
        }
    }

    /// `deep` appears only when the legacy route ran; `shared` and
    /// `obligations` appear only when the shared route ran.
    #[test]
    fn sarif_deep_and_shared_properties_follow_routes() {
        use crate::shared_fixture::{Case, injected};
        for case in [
            Case::Plain,
            Case::Failure,
            Case::Mixed,
            Case::Lost,
            Case::Successful,
        ] {
            let report = injected(case);
            let doc: Value = serde_json::from_str(&render_project(&report, false)).unwrap();
            let props = &doc["runs"][0]["properties"]["veryn"];
            assert_eq!(props.get("deep").is_some(), report.analysis().is_some());
            let shared = !report.shared().is_empty();
            assert_eq!(props.get("shared").is_some(), shared);
            assert_eq!(props.get("obligations").is_some(), shared);
            if shared {
                let paths: Vec<_> = report.shared().keys().map(|p| p.as_str()).collect();
                let listed: Vec<_> = props["shared"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|f| f["path"].as_str().unwrap())
                    .collect();
                assert_eq!(listed, paths);
                assert_eq!(props["obligations"]["total"], report.obligations().count());
            }
        }
        let doc: Value = serde_json::from_str(&render_project(
            &injected(Case::Plain).with_shared(Default::default()),
            false,
        ))
        .unwrap();
        assert!(
            doc["runs"][0]["properties"]["veryn"]
                .get("shared")
                .is_none()
        );
    }

    #[test]
    fn sarif_shared_failure_is_incomplete() {
        use crate::shared_fixture::{Case, injected};
        let failure = injected(Case::Failure);
        assert_eq!(failure.obligations().count(), 0);
        assert_eq!(
            incomplete_reasons(&failure),
            BTreeSet::from(["shared_route_failure"])
        );
        let doc: Value = serde_json::from_str(&render_project(&failure, false)).unwrap();
        assert_eq!(doc["runs"][0]["results"].as_array().unwrap().len(), 1);
        assert_eq!(
            doc["runs"][0]["results"][0]["message"]["text"],
            "IncompleteCoverage(shared_route_failure)"
        );
    }

    #[test]
    fn sarif_kind_level_mapping() {
        let resolved = [
            (ResolvedClass::EstablishedUnderModel, 0, "pass", "none"),
            (ResolvedClass::BoundedCheckCompleted, 1, "pass", "none"),
            (ResolvedClass::StaticCandidate, 2, "fail", "warning"),
            (ResolvedClass::ReproducedViolation, 3, "fail", "warning"),
            (ResolvedClass::ReproducedRegression, 4, "fail", "warning"),
        ];
        let mut cases: Vec<(TaskState, usize, &str, &str)> = resolved
            .into_iter()
            .map(|(class, rule, kind, level)| (TaskState::Resolved(class), rule, kind, level))
            .collect();
        cases.extend([
            (
                TaskState::Unknown(vec![UnknownCause::DynamicCall]),
                5,
                "open",
                "none",
            ),
            (TaskState::Conflict(vec![]), 6, "review", "none"),
            (TaskState::Unresolved, 7, "open", "none"),
        ]);
        let ids = [
            "veryn.EstablishedUnderModel",
            "veryn.BoundedCheckCompleted",
            "veryn.StaticCandidate",
            "veryn.ReproducedViolation",
            "veryn.ReproducedRegression",
            "veryn.Unknown",
            "veryn.Conflict",
            "veryn.Unresolved",
            "veryn.UnknownObservation",
            "veryn.UnmodeledSink",
            "veryn.IncompleteCoverage",
            "veryn.UnverifiedSyntaxGuard",
        ];
        assert_eq!(RULES.map(|(id, _)| id), ids);
        assert_eq!(
            RULES[GUARD].1,
            "A guard-like call was matched by syntax only and was not verified. \
             It is not evidence that any obligation holds."
        );
        for (state, rule, kind, level) in cases {
            assert_eq!(obligation(&state).0, rule, "{state:?}");
            let value = result(rule, "x".into(), None, None);
            assert_eq!(value["ruleId"], ids[rule]);
            assert_eq!(value["ruleIndex"], rule);
            assert_eq!(
                (value["kind"].as_str(), value["level"].as_str()),
                (Some(kind), Some(level))
            );
        }
        for (rule, kind) in [
            (OBSERVATION, "open"),
            (SINK, "review"),
            (INCOMPLETE, "open"),
            (GUARD, "informational"),
        ] {
            assert_eq!(kind_level(rule), (kind, "none"));
        }
        // Only the two proof classes may pass.
        for rule in 0..RULES.len() {
            assert_eq!(kind_level(rule).0 == "pass", rule <= 1, "{rule}");
            assert_eq!(kind_level(rule).1 != "none", kind_level(rule).0 == "fail");
        }
    }

    #[test]
    fn sarif_uri_encoding() {
        for (path, expected) in [
            ("src/a b.ts", "src/a%20b.ts"),
            ("x/%.ts", "x/%25.ts"),
            ("a:b.ts", "a%3Ab.ts"),
            ("é.ts", "%C3%A9.ts"),
            ("dir/_~-.py", "dir/_~-.py"),
            ("a\u{7}b\n.ts", "a%07b%0A.ts"),
            ("x\u{202e}y.ts", "x%E2%80%AEy.ts"),
        ] {
            assert_eq!(uri(path), expected);
        }
    }

    /// Fails unless every object in `text` lists its keys in strictly ascending order.
    fn assert_keys_sorted(text: &str) {
        // One entry per open container: `Some((last key, expecting a key))` for objects.
        let mut stack: Vec<Option<(Option<String>, bool)>> = Vec::new();
        let mut chars = text.chars();
        while let Some(c) = chars.next() {
            match c {
                '{' => stack.push(Some((None, true))),
                '[' => stack.push(None),
                '}' | ']' => {
                    stack.pop();
                }
                ',' => {
                    if let Some(Some((_, expect))) = stack.last_mut() {
                        *expect = true;
                    }
                }
                '"' => {
                    let mut string = String::new();
                    while let Some(c) = chars.next() {
                        match c {
                            '"' => break,
                            '\\' => {
                                string.push(c);
                                string.extend(chars.next());
                            }
                            _ => string.push(c),
                        }
                    }
                    if let Some(Some((last, expect @ true))) = stack.last_mut() {
                        assert!(
                            last.as_ref().is_none_or(|last| *last < string),
                            "{last:?} before {string:?} in {text}"
                        );
                        *last = Some(string);
                        *expect = false;
                    }
                }
                _ => {}
            }
        }
        assert!(stack.is_empty());
    }

    /// serde_json sorts object keys only while its `preserve_order` feature stays off.
    #[test]
    fn sarif_keys_are_sorted() {
        assert_keys_sorted(r#"{"a":{"b":[{"c":1,"d":"}"}],"e":"x\\\"{"},"f":[]}"#);
        let unsorted = std::panic::catch_unwind(|| assert_keys_sorted(r#"{"a":{"d":1,"c":2}}"#));
        assert!(unsorted.is_err());
        let at = Location::new(
            veryn_core::id::RepoPath::new("src/a b.ts").unwrap(),
            std::num::NonZeroU32::new(3).unwrap(),
            std::num::NonZeroU32::new(7).unwrap(),
        );
        let results = (0..RULES.len())
            .map(|rule| result(rule, "x".into(), Some(&at), Some("t1".into())))
            .collect();
        let properties = json!({ "zeta": 1, "alpha": { "y": 2, "b": 3 } });
        let compact = document(results, properties, false);
        assert_eq!(compact.lines().count(), 1);
        assert_keys_sorted(&compact);
    }

    fn loc(line: u32, column: u32) -> Location {
        Location::new(
            veryn_core::id::RepoPath::new("src/a.ts").unwrap(),
            std::num::NonZeroU32::new(line).unwrap(),
            std::num::NonZeroU32::new(column).unwrap(),
        )
    }

    #[test]
    fn sarif_flows_only_on_fail_rules() {
        let at = loc(4, 2);
        let steps = [(&at, "branch false")];
        let misses = [(&at, "requireAdmin", "ws#0")];
        for rule in 0..RULES.len() {
            let fields = flow_fields(rule, &steps, &misses, Some("other#0"));
            if matches!(rule, 2..=4) {
                assert_eq!(fields.len(), 2, "rule {rule}");
                assert_eq!(fields[0].0, "codeFlows");
                assert_eq!(fields[1].0, "relatedLocations");
            } else {
                assert!(fields.is_empty(), "rule {rule}");
            }
        }
        let steps_only = flow_fields(2, &steps, &[], Some("other#0"));
        assert_eq!(
            steps_only.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
            vec!["codeFlows"]
        );
        let misses_only = flow_fields(2, &[], &misses, Some("other#0"));
        assert_eq!(
            misses_only.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
            vec!["relatedLocations"]
        );
        assert!(flow_fields(2, &[], &[], Some("other#0")).is_empty());
    }

    #[test]
    fn sarif_related_locations_dedupe_in_order() {
        let a = loc(10, 3);
        let b = loc(11, 5);
        let c = loc(12, 7);
        let misses = [
            (&a, "checkA", "r1"),
            (&b, "checkB", "r2"),
            (&a, "checkA", "r1"),
            (&c, "checkC", "r3"),
        ];
        let fields = flow_fields(2, &[], &misses, Some("target"));
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].0, "relatedLocations");
        let list = fields[0].1.as_array().unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0]["id"], 1);
        assert_eq!(list[0]["physicalLocation"]["region"]["startLine"], 10);
        assert!(
            list[0]["message"]["text"]
                .as_str()
                .unwrap()
                .contains("\"checkA\"")
        );
        assert_eq!(list[1]["id"], 2);
        assert_eq!(list[1]["physicalLocation"]["region"]["startLine"], 11);
        assert!(
            list[1]["message"]["text"]
                .as_str()
                .unwrap()
                .contains("\"checkB\"")
        );
        assert_eq!(list[2]["id"], 3);
        assert_eq!(list[2]["physicalLocation"]["region"]["startLine"], 12);
        assert!(
            list[2]["message"]["text"]
                .as_str()
                .unwrap()
                .contains("\"checkC\"")
        );
    }

    #[test]
    fn sarif_flow_text_is_inert() {
        let at = loc(5, 9);
        let hostile = "a\r\n\u{1b}[31m\u{2028}\u{202e}\u{85}\"\\[x](1)z";
        let fields = flow_fields(
            2,
            &[(&at, hostile)],
            &[(&at, hostile, hostile)],
            Some(hostile),
        );
        assert_eq!(fields.len(), 2);
        let mut texts = Vec::new();
        for (_, value) in &fields {
            let encoded = serde_json::to_string(value).unwrap();
            let decoded: Value = serde_json::from_str(&encoded).unwrap();
            if let Some(flows) = decoded.as_array() {
                for entry in flows {
                    if let Some(thread_flows) = entry.get("threadFlows").and_then(Value::as_array) {
                        for tf in thread_flows {
                            for loc in tf["locations"].as_array().unwrap() {
                                texts.push(
                                    loc["location"]["message"]["text"]
                                        .as_str()
                                        .unwrap()
                                        .to_owned(),
                                );
                            }
                        }
                    } else if let Some(text) = entry
                        .get("message")
                        .and_then(|m| m.get("text"))
                        .and_then(Value::as_str)
                    {
                        texts.push(text.to_owned());
                    }
                }
            }
        }
        assert_eq!(texts.len(), 2);
        for text in &texts {
            assert!(
                text.chars().all(|c| {
                    c >= '\u{20}' && !matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}' | '\u{202e}')
                }),
                "control or bidi char in {text:?}"
            );
            for needle in [r"\u{1b}", r"\u{202e}", r#"\""#, r"\\", r"\[x\](1)"] {
                assert!(text.contains(needle), "missing {needle:?} in {text:?}");
            }
        }
        let no_res = flow_fields(2, &[], &[(&at, hostile, hostile)], None);
        let no_res_text = no_res[0].1[0]["message"]["text"].as_str().unwrap();
        assert!(
            no_res_text.ends_with(", not (no resource)"),
            "unexpected text: {no_res_text:?}"
        );
    }

    #[test]
    fn finding_flows_respects_rule_gate() {
        use std::collections::BTreeMap;
        use veryn_core::{
            evidence::{
                CheckerId, CoverageStatus, EvidenceBody, EvidenceItem, NearMiss, PathWitness,
                WitnessStep,
            },
            fact::PredicateKind,
            id::{ContentDigest, RepoPath, SemanticKey, SiteKey, SiteKind},
            task::{EvidenceLedger, Obligation, Requirement, StableRequirement, VerificationTask},
        };

        let make_finding = |resolved: ResolvedClass| -> Finding {
            let root = SemanticKey::new(RepoPath::new("src/a.ts").unwrap(), "handler", 0).unwrap();
            let sink = SiteKey::new(root.clone(), SiteKind::Sink, "save", 0);
            let guard = SiteKey::new(root.clone(), SiteKind::Guard, "requireAdmin", 0);
            let oblig = Obligation {
                slice_root: root,
                site: sink,
                stable_requirement: StableRequirement {
                    pred: PredicateKind::Allowed,
                    action: "update".into(),
                    principal_role: "param:0".into(),
                    resource_binding: "arg-role:arg:1.id".into(),
                },
            };
            let id = oblig.id();
            let mut ledger = EvidenceLedger::new(id);
            let item = EvidenceItem::new(EvidenceBody {
                obligation: id,
                class: EvidenceClass::from(resolved),
                checker: CheckerId::new("perm-dataflow", 0).unwrap(),
                inputs_digest: ContentDigest::from_bytes([0u8; 32]),
                assumptions: BTreeSet::new(),
                assumption_checks: BTreeMap::new(),
                bounds: None,
                witness_extent: None,
                witness_trace: None,
                coverage: CoverageStatus::Complete,
                fact_origins: BTreeSet::new(),
                path_witness: Some(PathWitness {
                    steps: vec![
                        WitnessStep {
                            at: loc(2, 1),
                            note: "branch false".into(),
                        },
                        WitnessStep {
                            at: loc(6, 5),
                            note: "sink reached".into(),
                        },
                    ],
                }),
                near_misses: BTreeSet::from([NearMiss {
                    at: loc(4, 3),
                    guard,
                    covers: "other#0".into(),
                }]),
                unknown_causes: BTreeSet::new(),
            })
            .unwrap();
            ledger.record(item).unwrap();
            Finding {
                task: VerificationTask {
                    id,
                    obligation: oblig,
                    requirement: Requirement {
                        pred: PredicateKind::Allowed,
                        principal: Some("user#0".into()),
                        action: "update".into(),
                        resource: Some("target#0".into()),
                        candidates: BTreeSet::new(),
                    },
                    policy_version: ContentDigest::from_bytes([1u8; 32]),
                    state: TaskState::Resolved(resolved),
                    ledger,
                },
                at: loc(6, 5),
                taints: BTreeSet::new(),
            }
        };

        for passing in [
            ResolvedClass::EstablishedUnderModel,
            ResolvedClass::BoundedCheckCompleted,
        ] {
            let finding = make_finding(passing);
            let (rule, _) = obligation(&finding.task.state);
            assert!(
                finding_flows(rule, &finding).is_empty(),
                "expected empty flows for {passing:?} (rule {rule})"
            );
        }

        let control = make_finding(ResolvedClass::StaticCandidate);
        let (control_rule, _) = obligation(&control.task.state);
        let keys: Vec<&str> = finding_flows(control_rule, &control)
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        assert_eq!(keys, vec!["codeFlows", "relatedLocations"]);
    }

    #[test]
    fn sarif_uri_distinguishes_literal_percent() {
        const UNRESERVED: &str =
            "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";
        const HEX: &[u8; 16] = b"0123456789ABCDEF";

        assert_eq!(uri("x/a b"), "x/a%20b");
        assert_eq!(uri("x/a%20b"), "x/a%2520b");
        assert_eq!(uri("x/%2F/y"), "x/%252F/y");
        assert_eq!(uri("x/?#"), "x/%3F%23");
        assert_eq!(uri("é/🚀"), "%C3%A9/%F0%9F%9A%80");
        assert_eq!(uri(UNRESERVED), UNRESERVED);
        assert_eq!(uri(""), "");

        let mut outputs = std::collections::BTreeSet::new();
        for byte in 0u8..=127 {
            let ch = char::from(byte);
            let expected = if UNRESERVED.contains(ch) || ch == '/' {
                ch.to_string()
            } else {
                let hi = char::from(HEX[usize::from(byte >> 4)]);
                let lo = char::from(HEX[usize::from(byte & 15)]);
                String::from_iter(['%', hi, lo])
            };
            let actual = uri(&ch.to_string());
            assert_eq!(actual, expected, "ASCII byte {byte}");
            assert!(outputs.insert(actual), "duplicate output at byte {byte}");
        }
        assert_eq!(outputs.len(), 128);
    }

    #[test]
    fn sarif_uri_preserves_escape_spelling() {
        const ALPHABET: [char; 6] = ['0', '9', 'A', 'F', 'a', 'f'];
        let mut outputs = std::collections::BTreeSet::new();
        for first in ALPHABET {
            for second in ALPHABET {
                let suffix = format!("{first}{second}.txt");
                let literal = uri(&format!("dir/%{suffix}"));
                let escaped = uri(&format!("dir/%25{suffix}"));
                assert_eq!(literal, format!("dir/%25{suffix}"));
                assert_eq!(escaped, format!("dir/%2525{suffix}"));
                assert!(outputs.insert(literal));
                assert!(outputs.insert(escaped));
            }
        }
        assert_eq!(outputs.len(), 72);

        let separated = uri("dir/a/b");
        let literal_slash = uri("dir/a%2Fb");
        assert_eq!(separated, "dir/a/b");
        assert_eq!(literal_slash, "dir/a%252Fb");
        assert_ne!(separated, literal_slash);
    }
}
