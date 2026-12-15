use veryn_core::{
    evidence::{EvidenceClass, Location},
    id::RepoPath,
    report::{Coverage, project::ProjectReport},
    snapshot::CapturedPath,
};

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
        let partial = syntax.total != 0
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
            }
        }
        if let Some(file) = shared {
            for sink in &file.unmatched {
                unknown.add(&sink.observation.at);
            }
        }
        if unknown.total + candidate.total + established.total > 0 {
            text = format!(
                "coverage={} Unknown={} StaticCandidate={} EstablishedUnderModel={}",
                if partial { "partial" } else { "complete" },
                unknown.render(),
                candidate.render(),
                established.render()
            );
        } else if !partial && row.is_some_and(|r| r.sink_sites == 0) {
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
    if text.is_empty() || text.len() > 400 {
        return Err(());
    }
    let label = serde_json::to_string(path.as_str())
        .map_err(|_| ())?
        .replace('\u{85}', "\\u0085")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    if text.len() + 1 + label.len() <= 400 {
        text.push(' ');
        text.push_str(&label);
    }
    Ok(Some(text))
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
