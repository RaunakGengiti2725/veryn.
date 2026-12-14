//! Text projections of the project inventory. Only the engine counts unique sites.
use crate::{gcc, summary};
use std::fmt::Write;
use veryn_core::report::project::{ProjectReport, SyntaxState};

pub fn render(report: &ProjectReport, editor: bool) -> String {
    let mut out = String::new();
    let note = if editor {
        "veryn: note: "
    } else {
        out.push_str("veryn. project summary v1\n");
        ""
    };
    if let Some(deep) = report.analysis() {
        if editor {
            out.push_str(&gcc::render_deep(deep, "deep coverage"));
        } else {
            out.push_str("Deep analysis (subtotal)\n");
            // The legacy summary escapes controls but not Unicode separators or bidi marks.
            for ch in summary::render(deep).chars() {
                if matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{206f}')
                {
                    out.extend(ch.escape_unicode());
                } else {
                    out.push(ch);
                }
            }
        }
    }
    for sink in report.syntax_sinks() {
        let state = match sink.state() {
            SyntaxState::UnknownUnsupportedLanguage => "Unknown(UnsupportedLanguage)",
        };
        let s = &sink.0;
        gcc::location(&mut out, &s.at);
        writeln!(
            out,
            "warning: veryn {state} syntax sink language={:?} callee={:?}",
            s.language, s.callee
        )
        .unwrap();
    }
    for g in report.syntax_guards() {
        gcc::location(&mut out, &g.at);
        writeln!(
            out,
            "note: veryn unverified syntax guard language={:?} callee={:?}",
            g.language, g.callee
        )
        .unwrap();
    }
    let c = report.coverage();
    for file in &c.files {
        for d in &file.diagnostics {
            gcc::location(&mut out, &d.at);
            writeln!(
                out,
                "warning: veryn {} language={:?}",
                d.cause, file.language
            )
            .unwrap();
        }
        if !file.enumeration_complete || !file.causes.is_empty() || file.status != "indexed" {
            writeln!(
                out,
                "{note}file path={:?} language={:?} status={} causes={:?} enumeration_complete={}",
                file.path.as_str(),
                file.language,
                file.status,
                file.causes,
                file.enumeration_complete
            )
            .unwrap();
        }
    }
    for dir in &c.excluded_dirs {
        writeln!(out, "{note}excluded directory path={:?}", dir.as_str()).unwrap();
    }
    for (path, kind) in &c.non_source {
        writeln!(
            out,
            "{note}non-source path={:?} kind={kind:?}",
            path.as_str()
        )
        .unwrap();
    }
    for row in &c.languages {
        writeln!(out, "{note}language={:?} files={} functions={} sink_sites={} unanalyzed_sink_sites={} enumeration_complete={}",
            row.language, row.files, row.functions, row.sink_sites, row.unanalyzed_sink_sites, row.enumeration_complete).unwrap();
    }
    let matching = if c.matching_available {
        "available"
    } else {
        "unavailable"
    };
    if !editor && c.lower_bound {
        out.push_str("Enumeration is incomplete. Observed counts are lower bounds.\n");
    }
    writeln!(out, "{note}project coverage policy={:?} matching={matching} enumeration_complete={} lower_bound={} files={} functions={} sink_sites={} unanalyzed_sink_sites={} dynamic_calls={} unmatched_calls={} excluded_dirs={} non_source={}",
        report.policy_status(), c.enumeration_complete, c.lower_bound, c.files.len(), c.functions,
        c.sink_sites, c.unanalyzed_sink_sites, c.dynamic_calls, c.unmatched_calls, c.excluded_dirs.len(), c.non_source.len()).unwrap();
    let n = report.shared().len();
    if n > 0 {
        if editor {
            writeln!(out, "veryn: note: shared route: {n} files are not counted").unwrap();
        } else {
            writeln!(
                out,
                "Shared route: {n} files are not counted in this summary."
            )
            .unwrap();
        }
    }
    out
}

#[test]
fn project_render_marks_shared_not_counted() {
    let (plain, promoted) = crate::shared_fixture::promoted();
    let n = promoted.shared().len();
    assert!(render(&promoted, false).ends_with(&format!(
        "\nShared route: {n} files are not counted in this summary.\n"
    )));
    assert!(render(&promoted, true).ends_with(&format!(
        "\nveryn: note: shared route: {n} files are not counted\n"
    )));
    for editor in [false, true] {
        assert!(!render(&plain, editor).contains("files are not counted"));
    }
}

// Some filesystems reject non-UTF-8 names before capture can observe them.
#[test]
fn captured_bytes_remain_distinct_from_literal_escapes() {
    use veryn_core::snapshot::{
        CapturedPath, ProjectEntry, ProjectSnapshot, project::InvalidPathReason,
    };
    let entries = [b"raw\xff.ts".as_slice(), br"raw\xff.ts"].map(|bytes| {
        let reason = InvalidPathReason::of_bytes(bytes).unwrap().unwrap();
        (
            CapturedPath::from_bytes(bytes),
            ProjectEntry::InvalidPath(reason),
        )
    });
    let snapshot = ProjectSnapshot::new(None, entries.into(), Default::default()).unwrap();
    let report = veryn_verify::cold::analyze_project(&snapshot).unwrap();
    for editor in [false, true] {
        let out = render(&report, editor);
        assert!(
            out.contains(r"raw\\xff.ts") && out.contains(r"raw\\\\xff.ts"),
            "{out}"
        );
    }
}
