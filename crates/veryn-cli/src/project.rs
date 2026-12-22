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
            subtotal(&mut out, deep);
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
    for e in &c.unmatched_policy_entries {
        writeln!(
            out,
            "{note}policy entry matches no call: {}[{}] {} ({})",
            e.kind, e.index, e.callee, e.reason
        )
        .unwrap();
    }
    for p in &c.possible_sinks {
        writeln!(
            out,
            "{note}possible sink not checked: {} {} ({})",
            p.at,
            p.callee,
            p.entries.join(", ")
        )
        .unwrap();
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
    if !report.shared().is_empty() {
        for (path, file) in report.shared() {
            if let Some(r) = &file.report {
                if editor {
                    out.push_str(&gcc::render_deep(r, "shared route"));
                } else {
                    writeln!(
                        out,
                        "Shared route path={:?} grammar={:?} (subtotal)",
                        path.as_str(),
                        file.grammar
                    )
                    .unwrap();
                    subtotal(&mut out, r);
                }
            }
            for u in &file.unmatched {
                gcc::location(&mut out, &u.observation.at);
                let causes = u
                    .causes
                    .iter()
                    .map(|c| c.as_str())
                    .collect::<Vec<_>>()
                    .join(",");
                writeln!(
                    out,
                    "warning: veryn Unknown({causes}) shared sink grammar={:?} callee={:?}",
                    file.grammar, u.observation.callee
                )
                .unwrap();
            }
            if let Some(failure) = file.failure {
                writeln!(
                    out,
                    "{note}shared route failure path={:?} grammar={:?} failure={failure:?}",
                    path.as_str(),
                    file.grammar
                )
                .unwrap();
            }
        }
        for m in report.missing_guards() {
            writeln!(
                out,
                "{note}shared route help grammar={:?}: {} needs the predicate {:?}, but no [[guard]] with lang = {:?} and module establishes it. Add one with callee = {{ lang = {:?}, module = \"...\", name = \"...\" }}, only for a function that actually checks this predicate. If a [[guard]] with lang = {:?} already establishes {:?} but has no module, add the module to that guard instead, only if the function in that module actually checks it. If another predicate is missing too, the next run names it.",
                m.language, m.at, m.predicate, m.language, m.language, m.language, m.predicate
            )
            .unwrap();
        }
        use veryn_core::evidence::EvidenceClass::*;
        let mut total = 0usize;
        let mut established = 0usize;
        let mut candidate = 0usize;
        let mut bounded = 0usize;
        let mut reproduced = 0usize;
        let mut unknown = 0usize;
        let mut conflict = 0usize;
        let mut unresolved = 0usize;
        for obligation in report.obligations() {
            total += 1;
            match obligation.class() {
                Some(EstablishedUnderModel) => established += 1,
                Some(StaticCandidate) => candidate += 1,
                Some(BoundedCheckCompleted) => bounded += 1,
                Some(ReproducedRegression | ReproducedViolation) => reproduced += 1,
                Some(Unknown) => unknown += 1,
                Some(Conflict) => conflict += 1,
                None => unresolved += 1,
                Some(ConventionDeviation) => unreachable!("advisories cannot resolve tasks"),
            }
        }
        writeln!(out,"{note}project obligations total={total} established={established} candidate={candidate} bounded={bounded} reproduced={reproduced} unknown={unknown} conflict={conflict} unresolved={unresolved}").unwrap();
    }
    out
}

fn subtotal(out: &mut String, deep: &veryn_core::report::Report) {
    out.push_str(&summary::render(deep));
}

#[test]
fn project_render_counts_shared_route() {
    use crate::shared_fixture::{Case, injected};
    for editor in [false, true] {
        let p = injected(Case::Mixed);
        let text = render(&p, editor);
        let note = if editor { "veryn: note: " } else { "" };
        assert!(text.contains(r#"src/a.py:3:1: warning: veryn Unknown(UnsupportedConstruct) shared sink grammar="python" callee="save""#),"{text}");
        assert!(
            text.contains(r#"shared route failure path="z.py" grammar="python" failure=Compile"#)
        );
        assert!(text.ends_with(&format!("{note}project obligations total=3 established=1 candidate=0 bounded=0 reproduced=0 unknown=2 conflict=0 unresolved=0\n")));
        if editor {
            assert!(
                text.contains(&gcc::render_deep(
                    p.shared()
                        .first_key_value()
                        .unwrap()
                        .1
                        .report
                        .as_ref()
                        .unwrap(),
                    "shared route"
                ))
            );
        } else {
            assert!(text.contains(r#"Shared route path="src/a.py" grammar="python" (subtotal)"#));
            assert!(text.contains("obligations=2 established=1 static_candidate=0 unknown=1"));
        }
        let plain = render(&injected(Case::Plain), editor);
        assert!(!plain.contains("project obligations"));
        assert_eq!(render(&p.with_shared(Default::default()), editor), plain);
    }
}
#[test]
fn shared_failure_never_passes() {
    use crate::shared_fixture::{Case, injected};
    for editor in [false, true] {
        let text = render(&injected(Case::Failure), editor);
        assert!(
            text.contains(r#"shared route failure path="z.py" grammar="python" failure=Compile"#)
        );
        assert!(text.contains("project obligations total=0 "));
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
