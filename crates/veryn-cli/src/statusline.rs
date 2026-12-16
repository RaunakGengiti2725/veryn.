use std::{
    collections::BTreeSet,
    ffi::OsString,
    fmt::Write as _,
    fs,
    io::{self, Write as _},
    path::Path,
    process::ExitCode,
    sync::Arc,
};

use serde_json::Value;
use veryn_core::{
    canon::to_compact_string,
    id::RepoPath,
    report::project::{ParserBounds, ProjectInputs},
    snapshot::ProjectSnapshot,
};
use veryn_lang::universal::{self, REGISTRY};
use veryn_store::capture::{self, ProjectOptions};
use veryn_verify::{cold, policy};

pub const USAGE: &str = "usage: veryn statusline <dir> --report <path>";

const SEP: &str = " \u{00b7} ";

fn unresolved(reason: &str) -> String {
    format!("veryn.{SEP}UNRESOLVED ({reason})")
}

fn recompute_inputs(snapshot: &ProjectSnapshot) -> Result<ProjectInputs, &'static str> {
    let parsed_policy = snapshot
        .policy()
        .map(|p| policy::parse_project(p.text()))
        .transpose()
        .map_err(|_| "policy invalid")?;
    Ok(ProjectInputs {
        project_digest: *snapshot.digest(),
        policy_present: snapshot.policy().is_some(),
        policy_digest: snapshot.policy().map(|p| *p.raw_digest()),
        policy_version: parsed_policy.as_ref().map(|p| *p.version()),
        registry_version: 1,
        parser_version: universal::PARSER_VERSION,
        grammars: REGISTRY
            .iter()
            .map(|g| (g.id().into(), g.version().into()))
            .collect(),
        bounds: ParserBounds {
            max_bytes: universal::MAX_BYTES as u64,
            max_depth: universal::MAX_DEPTH as u64,
            max_nodes: universal::MAX_NODES as u64,
            max_progress_checks: universal::MAX_PROGRESS_CHECKS as u64,
            max_key_bytes: universal::MAX_KEY_BYTES as u64,
        },
    })
}

#[derive(Default)]
struct Counts {
    established: usize,
    candidate: usize,
    bounded: usize,
    reproduced: usize,
    unknown: usize,
    conflict: usize,
    unresolved: usize,
}

impl Counts {
    fn total(&self) -> usize {
        self.established
            + self.candidate
            + self.bounded
            + self.reproduced
            + self.unknown
            + self.conflict
            + self.unresolved
    }
}

fn count_obligations(counts: &mut Counts, report: &Value) -> Result<(), &'static str> {
    let obligations = report
        .get("obligations")
        .and_then(Value::as_array)
        .ok_or("report invalid")?;
    let before = counts.total();
    for item in obligations {
        let state = item
            .as_object()
            .and_then(|o| o.get("state"))
            .ok_or("report invalid")?;
        match state {
            Value::String(s) if s == "Unresolved" => counts.unresolved += 1,
            Value::Object(map) if map.len() == 1 => {
                if let Some(Value::String(class)) = map.get("Resolved") {
                    match class.as_str() {
                        "EstablishedUnderModel" => counts.established += 1,
                        "StaticCandidate" => counts.candidate += 1,
                        "BoundedCheckCompleted" => counts.bounded += 1,
                        "ReproducedRegression" | "ReproducedViolation" => counts.reproduced += 1,
                        _ => return Err("report invalid"),
                    }
                } else if map.get("Unknown").is_some_and(Value::is_array) {
                    counts.unknown += 1;
                } else if map.get("Conflict").is_some_and(Value::is_array) {
                    counts.conflict += 1;
                } else {
                    return Err("report invalid");
                }
            }
            _ => return Err("report invalid"),
        }
    }
    assert_eq!(counts.total() - before, obligations.len());
    Ok(())
}

fn deep_report_incomplete(report: &Value) -> Result<bool, &'static str> {
    let cov = report
        .get("coverage")
        .and_then(Value::as_object)
        .ok_or("report invalid")?;
    let mut incomplete = false;
    for key in ["skipped_files", "unmodeled_sinks", "unknown_functions"] {
        let items = cov
            .get(key)
            .and_then(Value::as_array)
            .ok_or("report invalid")?;
        if !items.is_empty() {
            incomplete = true;
        }
    }
    let unknowns = report
        .get("unknowns")
        .and_then(Value::as_array)
        .ok_or("report invalid")?;
    if !unknowns.is_empty() {
        incomplete = true;
    }
    let functions = report
        .get("functions")
        .and_then(Value::as_array)
        .ok_or("report invalid")?;
    for func in functions {
        let coverage = func
            .as_object()
            .and_then(|o| o.get("coverage"))
            .and_then(Value::as_str)
            .ok_or("report invalid")?;
        if coverage != "Complete" {
            incomplete = true;
        }
    }
    Ok(incomplete)
}

fn collect_obligation_ids(
    report: &Value,
    seen: &mut BTreeSet<String>,
) -> Result<bool, &'static str> {
    let obligations = report
        .get("obligations")
        .and_then(Value::as_array)
        .ok_or("report invalid")?;
    let mut duplicate = false;
    for item in obligations {
        let id = item
            .as_object()
            .and_then(|o| o.get("id"))
            .and_then(Value::as_str)
            .ok_or("report invalid")?;
        if !seen.insert(id.to_owned()) {
            duplicate = true;
        }
    }
    Ok(duplicate)
}

fn render_counts(obj: &serde_json::Map<String, Value>) -> Result<String, &'static str> {
    let mut c = Counts::default();
    let mut failed = false;
    let mut has_shared = false;
    let mut has_shared_report = false;
    let mut deep_incomplete = false;
    let mut seen_ids = BTreeSet::new();
    let mut seen_unmatched_sites = BTreeSet::new();
    if let Some(shared) = obj.get("shared") {
        let files = shared.as_object().ok_or("report invalid")?;
        has_shared = !files.is_empty();
        for (path, file) in files {
            if veryn_core::id::RepoPath::new(path).is_err()
                || file["grammar"].as_str().is_none_or(str::is_empty)
            {
                return Err("report invalid");
            }
            match (file.get("report"), file.get("failure")) {
                (Some(Value::Null), Some(Value::String(reason)))
                    if matches!(reason.as_str(), "Compile" | "Panic") =>
                {
                    failed = true
                }
                (Some(report), Some(Value::Null)) => {
                    has_shared_report = true;
                    count_obligations(&mut c, report)?;
                    deep_incomplete |= deep_report_incomplete(report)?;
                    deep_incomplete |= collect_obligation_ids(report, &mut seen_ids)?;
                }
                _ => return Err("report invalid"),
            }
            for sink in file["unmatched"].as_array().ok_or("report invalid")? {
                let causes = sink["causes"].as_array().ok_or("report invalid")?;
                if causes.is_empty()
                    || causes
                        .iter()
                        .any(|cause| cause.as_str().is_none_or(str::is_empty))
                {
                    return Err("report invalid");
                }
                let site = sink
                    .get("site")
                    .filter(|v| v.is_object())
                    .ok_or("report invalid")?;
                if !seen_unmatched_sites.insert(site.to_string()) {
                    deep_incomplete = true;
                }
                c.unknown += 1;
            }
        }
    }

    let policy_status = obj
        .get("policy_status")
        .and_then(Value::as_str)
        .ok_or("report invalid")?;
    if !matches!(policy_status, "loaded" | "no policy") {
        return Err("report invalid");
    }

    let coverage = obj
        .get("coverage")
        .and_then(Value::as_object)
        .ok_or("report invalid")?;
    let unanalyzed = coverage
        .get("unanalyzed_sink_sites")
        .and_then(Value::as_u64)
        .ok_or("report invalid")?;
    let enumeration_complete = coverage
        .get("enumeration_complete")
        .and_then(Value::as_bool)
        .ok_or("report invalid")?;
    let lower_bound = coverage
        .get("lower_bound")
        .and_then(Value::as_bool)
        .ok_or("report invalid")?;
    let dynamic_calls = coverage
        .get("dynamic_calls")
        .and_then(Value::as_u64)
        .ok_or("report invalid")?;
    let unmatched_calls = coverage
        .get("unmatched_calls")
        .and_then(Value::as_u64)
        .ok_or("report invalid")?;
    let syntax_sinks = obj
        .get("syntax_sinks")
        .and_then(Value::as_array)
        .ok_or("report invalid")?;
    let has_syntax_sinks = !syntax_sinks.is_empty();
    let files = coverage
        .get("files")
        .and_then(Value::as_array)
        .ok_or("report invalid")?;
    let mut file_incomplete = false;
    for file in files {
        let file = file.as_object().ok_or("report invalid")?;
        let status = file
            .get("status")
            .and_then(Value::as_str)
            .ok_or("report invalid")?;
        let causes = file
            .get("causes")
            .and_then(Value::as_array)
            .ok_or("report invalid")?;
        if causes.iter().any(|c| c.as_str().is_none()) {
            return Err("report invalid");
        }
        let file_enum_complete = file
            .get("enumeration_complete")
            .and_then(Value::as_bool)
            .ok_or("report invalid")?;
        if status != "indexed" || !causes.is_empty() || !file_enum_complete {
            file_incomplete = true;
        }
    }

    let analysis = obj.get("analysis").ok_or("report invalid")?;
    let has_deep = !analysis.is_null() || has_shared_report;
    let mut line = String::from("veryn.");
    if analysis.is_null() && !has_shared {
        let _ = write!(line, "{SEP}obligations unknown");
    } else {
        if !analysis.is_null() {
            count_obligations(&mut c, analysis)?;
            deep_incomplete |= deep_report_incomplete(analysis)?;
            deep_incomplete |= collect_obligation_ids(analysis, &mut seen_ids)?;
        }
        let total = c.total();
        let _ = write!(
            line,
            "{SEP}{total} obligations{SEP}{} established{SEP}{} candidate{SEP}{} unknown{SEP}{} conflict{SEP}{} unresolved",
            c.established, c.candidate, c.unknown, c.conflict, c.unresolved
        );
        if c.bounded > 0 {
            let _ = write!(line, "{SEP}{} bounded", c.bounded);
        }
        if c.reproduced > 0 {
            let _ = write!(line, "{SEP}{} reproduced", c.reproduced);
        }
    }

    if unanalyzed > 0 {
        let _ = write!(line, "{SEP}{unanalyzed} sinks unanalyzed");
    }
    let incomplete = policy_status != "loaded"
        || !has_deep
        || failed
        || !enumeration_complete
        || lower_bound
        || unanalyzed > 0
        || dynamic_calls > 0
        || unmatched_calls > 0
        || has_syntax_sinks
        || file_incomplete
        || deep_incomplete;
    if incomplete {
        let _ = write!(line, "{SEP}coverage incomplete");
    }
    if policy_status == "no policy" {
        let _ = write!(line, "{SEP}no policy");
    }
    Ok(line)
}

pub fn render_statusline(dir: &Path, report_path: &Path) -> String {
    let bytes = match fs::read(report_path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return unresolved("report missing"),
        Err(_) => return unresolved("report unreadable"),
    };

    let value: Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(_) => return unresolved("report invalid"),
    };
    let Some(obj) = value.as_object() else {
        return unresolved("report invalid");
    };

    if obj.get("schema").and_then(Value::as_str) != Some("veryn.analysis/1") {
        return unresolved("report schema unsupported");
    }

    let policy_path = RepoPath::new("policy.toml").expect("valid RepoPath");
    let snapshot = match capture::project(
        dir,
        &policy_path,
        &ProjectOptions::new(Arc::new(cold::classify_project_path)),
    ) {
        Ok(s) => s,
        Err(_) => return unresolved("tree unreadable"),
    };

    let inputs = match recompute_inputs(&snapshot) {
        Ok(i) => i,
        Err(reason) => return unresolved(reason),
    };
    let expected_inputs: Value =
        serde_json::from_str(&to_compact_string(&inputs)).expect("canonical ProjectInputs JSON");
    if obj.get("inputs") != Some(&expected_inputs) {
        return unresolved("report stale");
    }

    match render_counts(obj) {
        Ok(line) => line,
        Err(reason) => unresolved(reason),
    }
}

pub fn main(args: &[OsString]) -> ExitCode {
    let [dir, flag, report] = args else {
        eprintln!("{USAGE}");
        return ExitCode::from(64);
    };
    if dir.is_empty()
        || dir.as_encoded_bytes().starts_with(b"-")
        || flag != "--report"
        || report.is_empty()
        || report.as_encoded_bytes().starts_with(b"-")
    {
        eprintln!("{USAGE}");
        return ExitCode::from(64);
    }

    let line = render_statusline(Path::new(dir), Path::new(report));
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statusline_inputs_match_cold_project_inputs() {
        let fixtures = [
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../fixtures/ts/cp01_workspace_family"
            ),
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/basic"),
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../fixtures/conformance/python"
            ),
        ];
        let policy_path = RepoPath::new("policy.toml").expect("valid RepoPath");
        for root in fixtures {
            let snapshot = capture::project(
                Path::new(root),
                &policy_path,
                &ProjectOptions::new(Arc::new(cold::classify_project_path)),
            )
            .expect("capture fixture");
            let report = cold::analyze_project(&snapshot).expect("cold analyze_project");
            let recomputed = recompute_inputs(&snapshot).expect("recompute_inputs");
            assert_eq!(
                to_compact_string(&recomputed),
                to_compact_string(report.inputs()),
                "ProjectInputs mismatch for {root}"
            );
        }
    }
}

#[test]
fn shared_failure_never_passes() {
    let doc = serde_json::json!({
        "analysis": {
            "obligations": [],
            "unknowns": [],
            "functions": [],
            "coverage": {"skipped_files": [], "unmodeled_sinks": [], "unknown_functions": []}
        },
        "coverage": {
            "unanalyzed_sink_sites": 0,
            "enumeration_complete": true,
            "lower_bound": false,
            "dynamic_calls": 0,
            "unmatched_calls": 0,
            "files": []
        },
        "syntax_sinks": [],
        "policy_status": "loaded",
        "shared": {"a.py": {"grammar": "python", "failure": "Panic", "report": null, "unmatched": []}}
    });
    assert!(
        render_counts(doc.as_object().unwrap())
            .unwrap()
            .ends_with("coverage incomplete")
    );
}
