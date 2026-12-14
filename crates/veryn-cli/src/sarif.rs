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
    report::{Coverage, Report, project::ProjectReport},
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

fn result(rule: usize, text: String, at: Option<&Location>, task: Option<String>) -> Value {
    let (kind, level) = kind_level(rule);
    let mut result = Map::new();
    result.insert("kind".into(), kind.into());
    result.insert("level".into(), level.into());
    if let Some(at) = at {
        result.insert(
            "locations".into(),
            json!([{
                "physicalLocation": {
                    "artifactLocation": {
                        "uri": uri(at.path().as_str()),
                        "uriBaseId": "SRCROOT"
                    },
                    "region": { "startLine": at.line().get() }
                }
            }]),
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
fn deep_results(report: &Report, results: &mut Vec<Value>) -> Deep {
    for finding in &report.obligations {
        let (rule, class) = obligation(&finding.task.state);
        let text = format!("{class} id={}", finding.task.id);
        results.push(result(
            rule,
            text,
            Some(&finding.at),
            Some(finding.task.id.to_string()),
        ));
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
    Deep {
        files: inventory.files.len(),
        skipped: inventory.skipped_files.len(),
        excluded_dirs: inventory.excluded_dirs.len(),
        partial: report
            .functions
            .iter()
            .filter(|f| f.coverage == Coverage::Partial)
            .count(),
        unknown_functions: inventory.unknown_functions.len(),
        unknown_observations: report.unknowns.len(),
        unlocated_observations,
        unmodeled_sinks: inventory.unmodeled_sinks.len(),
        obligations: report.obligations.len(),
    }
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
    let counters = deep_results(report, &mut results);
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
    let mut incomplete = BTreeSet::new();
    let c = report.coverage();
    let mut flag = |cond: bool, reason| {
        if cond {
            incomplete.insert(reason);
        }
    };
    flag(!report.inputs().policy_present, "no_policy");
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
                .any(|f| f.coverage != Coverage::Complete),
            "functions_not_complete",
        );
        // A repeated id would hide one obligation behind another.
        let mut ids = BTreeSet::new();
        for finding in &deep.obligations {
            flag(
                !ids.insert(finding.task.id.to_string()),
                "duplicate_obligation_id",
            );
        }
    }
    incomplete
}

/// The project route: the same report that `project::render(report, true)` prints.
pub fn render_project(report: &ProjectReport, pretty: bool) -> String {
    let mut results = Vec::new();
    let mut properties = Map::new();
    let deep = report
        .analysis()
        .map(|inner| deep_results(inner, &mut results));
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
    if let Some(deep) = &deep {
        properties.insert("deep".into(), deep.properties());
    }
    properties.insert("excluded_dirs".into(), json!(excluded));
    properties.insert("files".into(), Value::Array(files));
    properties.insert("incomplete".into(), json!(reasons));
    properties.insert("languages".into(), Value::Array(languages));
    properties.insert("non_source".into(), Value::Array(non_source));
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
    fn sarif_marks_shared_not_counted() {
        let (plain, promoted) = crate::shared_fixture::promoted();
        assert!(render_project(&promoted, false).contains("shared_route_not_counted"));
        assert!(!render_project(&plain, false).contains("shared_route_not_counted"));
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
}
