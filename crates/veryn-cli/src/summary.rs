//! The human-readable view of the same ordered findings as the JSON report.

use std::{fmt::Display, path::Path};
use veryn_core::{
    evidence::{EvidenceClass, Location, PathWitness},
    fact::PredicateKind,
    report::{Coverage, Finding, Report},
    task::TaskState,
};

pub fn render(report: &Report) -> String {
    let mut out = String::from("veryn. summary v0\n");
    let count = |class| {
        report
            .obligations
            .iter()
            .filter(|f| f.task.state.class() == class)
            .count()
    };
    line(
        &mut out,
        format!(
            "obligations={} established={} static_candidate={} unknown={} conflict={} unresolved={}",
            report.obligations.len(),
            count(Some(EvidenceClass::EstablishedUnderModel)),
            count(Some(EvidenceClass::StaticCandidate)),
            count(Some(EvidenceClass::Unknown)),
            count(Some(EvidenceClass::Conflict)),
            count(None),
        ),
    );
    for finding in &report.obligations {
        describe(&mut out, finding);
    }
    let inventory = &report.coverage;
    let functions = |coverage| {
        report
            .functions
            .iter()
            .filter(|f| f.coverage == coverage)
            .count()
    };
    line(
        &mut out,
        format!(
            "coverage files={} skipped={} excluded_dirs={} functions={} complete={} partial={} unknown={} unmodeled_sinks={}",
            inventory.files.len(),
            inventory.skipped_files.len(),
            inventory.excluded_dirs.len(),
            report.functions.len(),
            functions(Coverage::Complete),
            functions(Coverage::Partial),
            functions(Coverage::Unknown),
            inventory.unmodeled_sinks.len(),
        ),
    );
    out
}

// A control character in a repository path must never introduce a new line
// or change how the terminal displays the rest of the report.
pub(crate) fn is_hidden(ch: char) -> bool {
    ch.is_control()
        || matches!(ch,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{206f}'
        )
}

pub(crate) fn escape(text: &str) -> String {
    escaped(text, false)
}

pub(crate) fn error_path(path: &Path) -> String {
    escape(&path.to_string_lossy())
}

pub(crate) fn print_path_error(path: &Path, error: impl Display) {
    print_error(format_args!("{}: {error}", error_path(path)));
}

// Paths are escaped before interpolation. Keep the diagnostic's own line
// breaks, including the TOML parser's excerpt and caret.
pub(crate) fn print_error(error: impl Display) {
    // The TOML parser counts a tab as one column when positioning its caret.
    let text = error.to_string().replace("\r\n", "\n").replace('\t', " ");
    eprintln!("veryn: {}", escaped(&text, true));
}

fn escaped(text: &str, keep_lines: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if keep_lines && ch == '\n' {
            out.push(ch);
        } else if ch.is_control() {
            out.extend(ch.escape_default());
        } else if is_hidden(ch) {
            out.extend(ch.escape_unicode());
        } else {
            out.push(ch);
        }
    }
    out
}

fn line(out: &mut String, text: String) {
    out.push_str(&escape(&text));
    out.push('\n');
}

fn predicate(kind: &PredicateKind) -> &str {
    match kind {
        PredicateKind::Allowed => "Allowed",
        PredicateKind::Authenticated => "Authenticated",
        PredicateKind::MemberOf => "MemberOf",
        PredicateKind::Equal => "Equal",
        PredicateKind::WithinRoot => "WithinRoot",
        PredicateKind::InTx => "InTx",
        PredicateKind::Custom(name) => name,
    }
}

fn describe(out: &mut String, finding: &Finding) {
    let task = &finding.task;
    let root = &task.obligation.slice_root;
    let sink = &task.obligation.site;
    let need = &task.requirement;
    let verdict = match &task.state {
        TaskState::Resolved(class) => EvidenceClass::from(*class).to_string(),
        TaskState::Conflict(_) => "Conflict".into(),
        TaskState::Unresolved => "Unresolved".into(),
        TaskState::Unknown(causes) => {
            let names = causes.iter().map(|c| c.as_str()).collect::<Vec<_>>();
            format!("Unknown({})", names.join(","))
        }
    };
    line(
        out,
        format!(
            "{verdict} {}::{} sink={}#{} at={} need={}({},{},{})",
            root.repo_path(),
            root.qualified_symbol(),
            sink.callee_hint(),
            sink.ordinal(),
            finding.at,
            predicate(&need.pred),
            need.principal.as_deref().unwrap_or("?"),
            need.action,
            need.resource.as_deref().unwrap_or("?"),
        ),
    );

    // Keep canonical evidence order for ties. Location compares numeric
    // line and column fields, so e.g. line 8 precedes line 10.
    let mut evidence: Vec<_> = task.ledger.evidence_log().collect();
    evidence.sort_by_key(|e| (&e.body().checker, e.body().class.as_str(), e.id()));
    let mut origins = Vec::new();
    let mut misses = Vec::new();
    for item in &evidence {
        origins.extend(&item.body().fact_origins);
        misses.extend(&item.body().near_misses);
    }
    origins.sort_by_key(|origin| &origin.at);
    for origin in origins {
        line(
            out,
            format!(
                "  via: {}#{} at={} {}",
                origin.site.callee_hint(),
                origin.site.ordinal(),
                origin.at,
                origin.fact,
            ),
        );
    }
    let mut missing = Vec::new();
    for item in evidence {
        if let Some(path) = &item.body().path_witness {
            witness(out, path, &finding.at, &mut missing);
        }
    }
    misses.sort_by_key(|miss| &miss.at);
    for miss in misses {
        missing.push(format!(
            "{}#{} at={} covers {}",
            miss.guard.callee_hint(),
            miss.guard.ordinal(),
            miss.at,
            miss.covers,
        ));
    }
    explain_missing(out, &missing);
    for taint in &finding.taints {
        let reached = if taint.reached.is_empty() {
            "[]".to_owned()
        } else {
            taint
                .reached
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(",")
        };
        line(
            out,
            format!("  taint: {} at={} reaches {reached}", taint.cause, taint.at,),
        );
    }
}

fn explain_missing(out: &mut String, missing: &[String]) {
    if !missing.is_empty() {
        line(out, format!("  missing: {}", missing.join("; ")));
    }
}

fn witness(out: &mut String, path: &PathWitness, sink: &Location, missing: &mut Vec<String>) {
    let mut decisions = Vec::new();
    for step in &path.steps {
        // An earlier invalidation can explain the failure instead of a sink
        // note. The last step can then be a decision, just like any other.
        if matches!(
            step.note.as_str(),
            "branch true" | "branch false" | "completion normal" | "completion unwind"
        ) {
            decisions.push(format!("{} at={}", step.note, step.at));
        } else if &step.at == sink {
            missing.push(step.note.clone());
        } else {
            missing.push(format!("{} at={}", step.note, step.at));
        }
    }
    if decisions.is_empty() {
        line(out, "  witness: entry -> sink (no branches)".into());
    } else {
        line(
            out,
            format!("  witness: entry -> {} -> sink", decisions.join(" -> ")),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use veryn_core::{evidence::WitnessStep, id::RepoPath};

    #[test]
    fn escaping_a_path_twice_keeps_the_same_text() {
        let path = Path::new("a\x1b\n\r\t\u{2028}\u{202e}\\\"'");
        let once = error_path(path);
        assert_eq!(once, r#"a\u{1b}\n\r\t\u{2028}\u{202e}\"'"#);
        assert_eq!(escape(&once), once);
        assert_eq!(escaped(&once, true), once);
    }

    fn render_path(notes: &[(u32, &str)]) -> String {
        let at = |row: u32| {
            Location::new(
                RepoPath::new("src/a.ts").unwrap(),
                row.try_into().unwrap(),
                3.try_into().unwrap(),
            )
        };
        let steps = notes
            .iter()
            .map(|&(row, note)| WitnessStep {
                at: at(row),
                note: note.to_owned(),
            })
            .collect();
        let mut out = String::new();
        let mut missing = Vec::new();
        witness(&mut out, &PathWitness { steps }, &at(9), &mut missing);
        explain_missing(&mut out, &missing);
        out
    }

    #[test]
    fn decisions_keep_loop_visits_and_path_order() {
        assert_eq!(
            render_path(&[
                (8, "completion normal"),
                (3, "branch true"),
                (8, "completion normal"),
                (8, "completion normal"),
                (9, "no derivation for resource"),
            ]),
            concat!(
                "  witness: entry -> completion normal at=src/a.ts:8:3 -> branch true at=src/a.ts:3:3",
                " -> completion normal at=src/a.ts:8:3 -> completion normal at=src/a.ts:8:3 -> sink\n",
                "  missing: no derivation for resource\n",
            )
        );
    }

    #[test]
    fn unwind_at_sink_is_a_decision_even_after_invalidation() {
        let path = "  witness: entry -> completion unwind at=src/a.ts:9:3 -> sink\n";
        assert_eq!(render_path(&[(9, "completion unwind")]), path);
        assert_eq!(
            render_path(&[(4, "invalidated"), (9, "completion unwind")]),
            format!("{path}  missing: invalidated at=src/a.ts:4:3\n")
        );
    }

    #[test]
    fn only_exact_decision_notes_belong_on_the_path() {
        assert_eq!(
            render_path(&[
                (2, "completion unwound"),
                (4, "completion normal later"),
                (9, "branch trueish")
            ]),
            concat!(
                "  witness: entry -> sink (no branches)\n",
                "  missing: completion unwound at=src/a.ts:2:3; completion normal later at=src/a.ts:4:3; branch trueish\n",
            )
        );
        assert_eq!(
            render_path(&[(9, "no derivation for resource")]),
            "  witness: entry -> sink (no branches)\n  missing: no derivation for resource\n"
        );
        assert_eq!(
            render_path(&[(7, "branch false"), (2, "branch true")]),
            "  witness: entry -> branch false at=src/a.ts:7:3 -> branch true at=src/a.ts:2:3 -> sink\n"
        );
    }
}
