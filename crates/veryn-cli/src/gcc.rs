//! Line-oriented diagnostics from the same cold report as JSON and summary.

use std::fmt::Write;
use veryn_core::{
    evidence::{EvidenceClass, Location},
    report::{Coverage, Report},
    task::{ResolvedClass, TaskState},
};

pub(super) fn location(out: &mut String, at: &Location) {
    for ch in at.path().as_str().chars() {
        // Quote delimiters, line breaks and controls that reorder displayed text.
        if ch.is_control()
            || matches!(ch, '%' | ':' | '\u{061c}' | '\u{200e}' | '\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{206f}')
        {
            for byte in ch.encode_utf8(&mut [0; 4]).bytes() {
                write!(out, "%{byte:02X}").unwrap();
            }
        } else {
            out.push(ch);
        }
    }
    write!(out, ":{}:{}: ", at.line(), at.column()).unwrap();
}

fn verdict(state: &TaskState) -> (&'static str, String) {
    match state {
        TaskState::Resolved(class) => {
            let severity = match class {
                ResolvedClass::EstablishedUnderModel | ResolvedClass::BoundedCheckCompleted => {
                    "note"
                }
                ResolvedClass::StaticCandidate
                | ResolvedClass::ReproducedViolation
                | ResolvedClass::ReproducedRegression => "warning",
            };
            (severity, EvidenceClass::from(*class).to_string())
        }
        TaskState::Unknown(causes) => {
            let labels: Vec<_> = causes.iter().map(|cause| cause.as_str()).collect();
            ("warning", format!("Unknown({})", labels.join(",")))
        }
        TaskState::Conflict(_) => ("warning", "Conflict".into()),
        TaskState::Unresolved => ("warning", "Unresolved".into()),
    }
}

pub fn render(report: &Report) -> String {
    render_deep(report, "coverage")
}

pub(super) fn render_deep(report: &Report, label: &str) -> String {
    let mut out = String::new();
    for finding in &report.obligations {
        location(&mut out, &finding.at);
        let (severity, class) = verdict(&finding.task.state);
        writeln!(out, "{severity}: veryn {class} id={}", finding.task.id).unwrap();
    }
    for observation in &report.unknowns {
        if let Some(at) = &observation.at {
            location(&mut out, at);
            writeln!(
                out,
                "warning: veryn UnknownObservation({})",
                observation.cause.as_str()
            )
            .unwrap();
        }
    }
    let inventory = &report.coverage;
    for sink in &inventory.unmodeled_sinks {
        location(&mut out, &sink.at);
        out.push_str("warning: veryn UnmodeledSink\n");
    }
    let partial = report
        .functions
        .iter()
        .filter(|f| f.coverage == Coverage::Partial)
        .count();
    writeln!(out,
        "veryn: note: {label} files={} skipped={} excluded_dirs={} partial={} unknown_functions={} unknown_observations={} unmodeled_sinks={} obligations={}",
        inventory.files.len(), inventory.skipped_files.len(), inventory.excluded_dirs.len(), partial,
        inventory.unknown_functions.len(), report.unknowns.len(), inventory.unmodeled_sinks.len(), report.obligations.len()
    ).unwrap();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use veryn_core::{evidence::UnknownCause, id::RepoPath};

    #[test]
    fn gcc_path_boundaries() {
        let path = "src/雪 %3A:7:4:\r\n\t\x1b\u{85}\u{2028}\u{2029}\u{202e}\u{2066}\u{061c}.ts";
        let at = Location::new(
            RepoPath::new(path).unwrap(),
            19.try_into().unwrap(),
            3.try_into().unwrap(),
        );
        let mut text = String::new();
        location(&mut text, &at);
        assert_eq!(
            text,
            "src/雪 %253A%3A7%3A4%3A%0D%0A%09%1B%C2%85%E2%80%A8%E2%80%A9%E2%80%AE%E2%81%A6%D8%9C.ts:19:3: "
        );
        assert_eq!(text.lines().count(), 1);
    }

    #[test]
    fn gcc_preserves_task_states() {
        for (state, label) in [
            (TaskState::Conflict(vec![]), "Conflict"),
            (TaskState::Unresolved, "Unresolved"),
            (
                TaskState::Resolved(ResolvedClass::ReproducedViolation),
                "ReproducedViolation",
            ),
            (
                TaskState::Resolved(ResolvedClass::ReproducedRegression),
                "ReproducedRegression",
            ),
            (
                TaskState::Unknown(vec![UnknownCause::DynamicCall, UnknownCause::ParseError]),
                "Unknown(DynamicCall,ParseError)",
            ),
        ] {
            assert_eq!(verdict(&state), ("warning", label.into()));
        }
        assert_eq!(
            verdict(&TaskState::Resolved(ResolvedClass::BoundedCheckCompleted)),
            ("note", "BoundedCheckCompleted".into())
        );
    }
}
