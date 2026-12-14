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
    if !project.shared().is_empty() {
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
    let row = coverage.files.iter().find(|r| r.path == key).ok_or(())?;
    if !matches!(row.status, "indexed" | "partial") {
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
    if let Some(deep) = project
        .analysis()
        .filter(|d| d.coverage.files.contains(path))
    {
        let mut local = deep
            .functions
            .iter()
            .filter(|f| f.key.repo_path() == path)
            .peekable();
        let partial = syntax.total != 0
            || row.status != "indexed"
            || !row.enumeration_complete
            || !row.causes.is_empty()
            || row.dynamic_calls != 0
            || row.unanalyzed_sink_sites != 0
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
        if unknown.total + candidate.total + established.total > 0 {
            text = format!(
                "coverage={} Unknown={} StaticCandidate={} EstablishedUnderModel={}",
                if partial { "partial" } else { "complete" },
                unknown.render(),
                candidate.render(),
                established.render()
            );
        } else if !partial && row.sink_sites == 0 {
            return Ok(None);
        }
    }
    if syntax.total > 0 {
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
fn brief_refuses_shared_route() {
    let (plain, promoted) = crate::shared_fixture::promoted();
    assert!(
        promoted
            .coverage()
            .files
            .iter()
            .any(|file| file.path.as_str().ends_with(".py"))
    );
    for file in &promoted.coverage().files {
        let path = RepoPath::new(file.path.as_str()).unwrap();
        assert!(matches!(render(&plain, &path), Ok(Some(_))), "{path:?}");
        assert_eq!(render(&promoted, &path), Err(()));
    }
}
