use crate::recipe;
use recipe::{Advice, Requirement};
use std::fmt::Write;
use veryn_core::{
    evidence::{EvidenceClass, Location},
    fact::PredicateKind,
    id::RepoPath,
    report::{Coverage, Finding, project::ProjectReport},
    snapshot::CapturedPath,
};

fn span(value: &str) -> String {
    let json = serde_json::to_string(value).expect("a string is valid JSON data");
    let mut quoted = String::with_capacity(json.len());
    for ch in json.chars() {
        if crate::summary::is_hidden(ch) {
            write!(quoted, "\\u{:04x}", ch as u32).expect("writing to a string cannot fail");
        } else {
            quoted.push(ch);
        }
    }
    quoted
}

fn fix(finding: &Finding) -> String {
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
    if pred.is_empty() || need.action.is_empty() {
        return "fix: none recorded for this obligation".into();
    }
    let req = Requirement {
        pred,
        principal: need.principal.as_deref(),
        action: &need.action,
        resource: need.resource.as_deref(),
    };
    let at = finding.at.to_string();
    let advice = recipe::markdown(&Advice::AddCheck(&at), &req, span);
    format!("fix: {advice}")
}

fn append_recipes(text: &mut String, findings: &mut [&Finding]) {
    findings.sort_by_key(|f| (f.at.line(), f.at.column(), f.task.id));
    let mut shown = 0;
    for finding in findings.iter() {
        if shown == 3 {
            break;
        }
        let line = fix(finding);
        if line.len() <= 400 {
            text.push('\n');
            text.push_str(&line);
            shown += 1;
        }
    }
    if shown < findings.len() {
        let omitted = findings.len() - shown;
        text.push_str(&format!("\n(+{omitted} more fix recipes not shown)"));
    }
}

#[derive(Default)]
struct Count {
    total: usize,
    first: Option<(u32, u32)>,
}

impl Count {
    fn add(&mut self, at: &Location) {
        self.total += 1;
        let pos = (at.line().get(), at.column().get());
        self.first = Some(self.first.map_or(pos, |old| old.min(pos)));
    }

    fn render(&self) -> String {
        match self.first {
            Some((line, col)) => format!("{}@{line}:{col}", self.total),
            None => "0".into(),
        }
    }
}

// Only a positively covered file with no observations can return Ok(None).
pub(super) fn render(project: &ProjectReport, path: &RepoPath) -> Result<Option<String>, ()> {
    let recipes = match std::env::var_os("VERYN_HOOK_RECIPES") {
        None => false,
        Some(value) if value == "0" => false,
        Some(value) if value == "1" => true,
        Some(_) => return Err(()),
    };
    let mut fixes = Vec::new();
    let shared = project.shared().get(path);
    if shared.is_some_and(|file| file.failure.is_some()) {
        return Err(());
    }
    let coverage = project.coverage();
    let key = CapturedPath::from_bytes(path.as_str().as_bytes());
    if !project.inputs().policy_present
        || !coverage.matching_available
        || coverage.excluded_dirs.iter().any(|dir| {
            key.as_str()
                .strip_prefix(dir.as_str())
                .is_some_and(|s| s.starts_with('/'))
        })
    {
        return Err(());
    }
    let row = coverage.files.iter().find(|r| r.path == key);
    // Without an inventory row, only explicit shared observations can be shown,
    // and coverage must remain partial.
    if row.map_or(shared.is_none(), |r| {
        !matches!(r.status, "indexed" | "partial")
    }) {
        return Err(());
    }
    let mut syntax = Count::default();
    for sink in project
        .syntax_sinks()
        .iter()
        .filter(|s| s.0.at.path() == path)
    {
        syntax.add(&sink.0.at);
    }
    let mut text = String::new();
    // A sink entry of the policy that matched no call: nothing was checked for it,
    // so no file of this run may read as complete.
    let unmatched_sinks = coverage.unmatched_sinks();
    // Calls of this file that may be a sink but have no obligation.
    let mut possible = Count::default();
    for sink in &coverage.possible_sinks {
        if sink.at.path() == path {
            possible.add(&sink.at);
        }
    }
    let report = match shared {
        Some(file) => Some(file.report.as_ref().ok_or(())?),
        None => project
            .analysis()
            .filter(|d| d.coverage.files.contains(path)),
    };
    if let Some(deep) = report {
        let mut local = deep
            .functions
            .iter()
            .filter(|f| f.key.repo_path() == path)
            .peekable();
        // A gap of this file itself, whatever the policy entries matched.
        let gap = syntax.total != 0
            || row.is_none_or(|row| {
                row.status != "indexed"
                    || !row.enumeration_complete
                    || !row.causes.is_empty()
                    || row.dynamic_calls != 0
                    || row.unanalyzed_sink_sites != 0
            })
            || local.peek().is_none()
            || local.any(|f| f.coverage != Coverage::Complete)
            || deep
                .coverage
                .unknown_functions
                .iter()
                .any(|f| f.repo_path() == path)
            || deep
                .coverage
                .unmodeled_sinks
                .iter()
                .any(|s| s.at.path() == path)
            || deep.unknowns.iter().any(|u| &u.path == path);
        let partial = gap || unmatched_sinks != 0;
        let [mut unknown, mut candidate, mut established] =
            [Count::default(), Count::default(), Count::default()];
        for finding in &deep.obligations {
            let count = match finding.task.state.class() {
                Some(EvidenceClass::EstablishedUnderModel) => &mut established,
                Some(EvidenceClass::StaticCandidate) => &mut candidate,
                Some(EvidenceClass::Unknown) => &mut unknown,
                _ => return Err(()),
            };
            if finding.task.obligation.slice_root.repo_path() == path {
                count.add(&finding.at);
                if recipes && finding.task.state.class() == Some(EvidenceClass::StaticCandidate) {
                    fixes.push(finding);
                }
            }
        }
        if let Some(file) = shared {
            for sink in &file.unmatched {
                unknown.add(&sink.observation.at);
            }
        }
        // A file that would be quiet speaks while a sink is unmatched. Only for such a
        // file are zero counts true: with a gap, it was not read in full.
        let quiet = !gap && row.is_some_and(|r| r.sink_sites == 0);
        if unknown.total + candidate.total + established.total > 0
            || (quiet && unmatched_sinks != 0)
        {
            text = format!(
                "coverage={} Unknown={} StaticCandidate={} EstablishedUnderModel={}",
                if partial { "partial" } else { "complete" },
                unknown.render(),
                candidate.render(),
                established.render()
            );
        } else if quiet {
            return Ok(None);
        }
    }
    if syntax.total > 0 {
        let row = row.ok_or(())?;
        if text.is_empty() {
            text.push_str("coverage=partial");
        }
        // Project counts already include sites shared by syntax and deep analysis.
        text.push_str(&format!(
            " Unknown(UnsupportedLanguage)={} sites={} unanalyzed={}",
            syntax.render(),
            row.sink_sites,
            row.unanalyzed_sink_sites
        ));
    }
    if unmatched_sinks != 0 {
        if text.is_empty() {
            text.push_str("coverage=partial");
        }
        text.push_str(&format!(" unmatched_policy_sinks={unmatched_sinks}"));
    }
    if possible.total != 0 {
        if text.is_empty() {
            text.push_str("coverage=partial");
        }
        text.push_str(&format!(" possible_sinks={}", possible.render()));
    }
    if text.is_empty() || text.len() > 400 {
        return Err(());
    }
    let label = span(path.as_str());
    if text.len() + 1 + label.len() <= 400 {
        text.push(' ');
        text.push_str(&label);
    }
    append_recipes(&mut text, &mut fixes);
    Ok(Some(text))
}

#[test]
fn brief_span_escapes_every_bidi_character() {
    for ch in [
        '\u{61c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}',
        '\u{202e}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
    ] {
        let original = format!("a{ch}b");
        let quoted = span(&original);
        assert_eq!(serde_json::from_str::<String>(&quoted).unwrap(), original);
        assert_eq!(quoted, format!(r#""a\u{:04x}b""#, ch as u32));
    }
}

#[test]
fn brief_span_keeps_other_text() {
    assert_eq!(
        span("\u{96ea}\u{200d}\u{2065}"),
        "\"\u{96ea}\u{200d}\u{2065}\""
    );
}

#[test]
fn recipe_quotes_untrusted_action() {
    let req = Requirement {
        pred: "Allowed",
        principal: None,
        action: "save\r\n\u{85}\u{2028}\u{2029}\u{202e}\"\\",
        resource: None,
    };
    let advice = recipe::advice(Some(("StaticCandidate", "a.ts:5:3")));
    assert_eq!(
        recipe::markdown(&advice, &req, span),
        "add a check of \"Allowed\" for \"save\\r\\n\\u0085\\u2028\\u2029\\u202e\\\"\\\\\" on (no resource) on every path to \"a.ts:5:3\", then rerun veryn diff"
    );
}

#[test]
fn brief_counts_shared_route() {
    use crate::shared_fixture::{Case, injected, promoted};
    let mixed = injected(Case::Mixed);
    let py = RepoPath::new("src/a.py").unwrap();
    assert_eq!(render(&mixed,&py), Ok(Some(r#"coverage=partial Unknown=2@2:1 StaticCandidate=0 EstablishedUnderModel=1@1:1 "src/a.py""#.into())));
    let ts = RepoPath::new("workflow.ts").unwrap();
    let (_, project) = promoted();
    let before = render(&project, &ts).unwrap().unwrap();
    assert_eq!(
        render(&project.with_shared(Default::default()), &ts),
        Ok(Some(before))
    );
    assert_eq!(
        render(&mixed, &ts),
        render(&mixed.with_shared(Default::default()), &ts)
    );
}

#[test]
fn brief_shared_failure_refuses() {
    use crate::shared_fixture::{Case, injected};
    let failed = RepoPath::new("z.py").unwrap();
    assert_eq!(render(&injected(Case::Failure), &failed), Err(()));
    assert_eq!(render(&injected(Case::Mixed), &failed), Err(()));
    // A failure must win even if a report with findings is attached.
    let mixed = injected(Case::Mixed);
    let mut files = std::collections::BTreeMap::new();
    let template = mixed
        .shared()
        .first_key_value()
        .unwrap()
        .1
        .report
        .as_ref()
        .unwrap();
    let path = RepoPath::new("src/a.py").unwrap();
    files.insert(
        path.clone(),
        veryn_core::report::project::SharedFile {
            grammar: "python".into(),
            report: Some(veryn_core::report::Report {
                inputs: template.inputs.clone(),
                obligations: vec![veryn_core::report::Finding {
                    task: template.obligations[0].task.clone(),
                    at: template.obligations[0].at.clone(),
                    taints: Default::default(),
                }],
                functions: vec![],
                coverage: Default::default(),
                unknowns: Default::default(),
            }),
            unmatched: vec![],
            failure: Some(veryn_core::report::project::SharedFailure::Compile),
        },
    );
    assert_eq!(render(&mixed.with_shared(files), &path), Err(()));
}

#[test]
fn brief_span_escapes_every_hidden_character() {
    for ch in ('\0'..='\x1f')
        .chain('\x7f'..='\u{9f}')
        .chain(['\u{61c}', '\u{200e}', '\u{200f}'])
        .chain('\u{2028}'..='\u{202e}')
        .chain('\u{2066}'..='\u{206f}')
    {
        let original = format!("a{ch}b");
        let quoted = span(&original);
        assert_eq!(serde_json::from_str::<String>(&quoted).unwrap(), original);
        assert!(!quoted.contains(ch), "raw U+{:04X}", ch as u32);
        if ch >= '\x7f' {
            assert_eq!(quoted, format!(r#""a\u{:04x}b""#, ch as u32));
        }
    }
    let ordinary = "雪\u{200d}\u{2065}\u{202f}\u{00a0}";
    assert_eq!(span(ordinary), format!("\"{ordinary}\""));
}
