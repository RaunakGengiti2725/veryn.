//! Two parser views over one capture. The snapshot layer classifies paths
//! left unclaimed by the registry.
use veryn_core::{
    id::RepoPath,
    snapshot::{GrammarId, SourceRoute},
};
use veryn_lang::universal::{SourceKind, classify};

/// Source classifier for immutable project capture.
pub fn classify_project_path(path: &RepoPath) -> Option<SourceRoute> {
    match classify(path) {
        SourceKind::Grammar(g) => Some(SourceRoute::Grammar(GrammarId::new(g.id()).ok()?)),
        SourceKind::Declaration => Some(SourceRoute::Declaration),
        SourceKind::Unsupported(_) => None,
    }
}

mod inventory;
mod legacy;
mod promotion;
mod shared;
mod unmatched;
pub use promotion::{PROMOTED, Promotion, admit};

use super::{Driver, Error, Phase};
use crate::policy::{self, ProjectPolicy};
use std::collections::BTreeMap;
use veryn_core::{
    report::project::{ParserBounds, ProjectInputs, ProjectReport},
    snapshot::{ProjectEntry, ProjectSnapshot, project::route_for},
};
use veryn_lang::universal::{self, REGISTRY};

/// Sequential reference. A present but malformed policy fails the run.
pub fn analyze_project(snapshot: &ProjectSnapshot) -> Result<ProjectReport, Error> {
    let promoted = promotion::registry();
    run(snapshot, None, &Promotion::explicit(&promoted), |_, _| {})
}
/// Sequential reference with an explicit promoted set. Tests only: the CLI
/// never calls it, and nothing outside the registry promotes in production.
#[doc(hidden)]
pub fn analyze_project_promoted(
    snapshot: &ProjectSnapshot,
    promotion: &Promotion<'_>,
) -> Result<ProjectReport, Error> {
    run(snapshot, None, promotion, |_, _| {})
}
impl Driver {
    /// Analyze both views on this pool. The seed perturbs execution order only.
    pub fn analyze_project(
        &self,
        snapshot: &ProjectSnapshot,
        seed: Option<u64>,
    ) -> Result<ProjectReport, Error> {
        self.analyze_project_observed(snapshot, seed, |_, _| {})
    }
    #[doc(hidden)]
    pub fn analyze_project_observed(
        &self,
        snapshot: &ProjectSnapshot,
        seed: Option<u64>,
        observe: impl Fn(Phase, &RepoPath) + Sync,
    ) -> Result<ProjectReport, Error> {
        let promoted = promotion::registry();
        let promotion = Promotion::explicit(&promoted);
        run(snapshot, Some((self, seed)), &promotion, observe)
    }
    /// The pooled run with an explicit promoted set. Tests only.
    #[doc(hidden)]
    pub fn analyze_project_promoted(
        &self,
        snapshot: &ProjectSnapshot,
        seed: Option<u64>,
        promotion: &Promotion<'_>,
        observe: impl Fn(Phase, &RepoPath) + Sync,
    ) -> Result<ProjectReport, Error> {
        run(snapshot, Some((self, seed)), promotion, observe)
    }
}

fn run(
    s: &ProjectSnapshot,
    parallel: Option<(&Driver, Option<u64>)>,
    promotion: &Promotion<'_>,
    observe: impl Fn(Phase, &RepoPath) + Sync,
) -> Result<ProjectReport, Error> {
    let policy = s
        .policy()
        .map(|p| policy::parse_project(p.text()))
        .transpose()?;
    let inputs = ProjectInputs {
        project_digest: *s.digest(),
        policy_present: s.policy().is_some(),
        policy_digest: s.policy().map(|p| *p.raw_digest()),
        policy_version: policy.as_ref().map(|p| *p.version()),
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
    };
    let mut jobs = BTreeMap::new();
    for (captured, entry) in s.entries() {
        if matches!(entry, ProjectEntry::InvalidPath(_)) {
            continue;
        }
        let path = RepoPath::from_bytes(&captured.to_bytes())
            .map_err(|_| Error::InvalidRoute(captured.clone()))?;
        if entry.route() != Some(route_for(&path, classify_project_path(&path))) {
            return Err(Error::InvalidRoute(captured.clone()));
        }
        if let Some(file) = entry.source() {
            let SourceKind::Grammar(grammar) = classify(&path) else {
                return Err(Error::InvalidRoute(captured.clone()));
            };
            jobs.insert(path, (grammar, file.bytes().as_ref()));
        }
    }
    let mut inventory = inventory::Inventory::default();
    let mut eligible = false;
    let mut analysis = None;
    if let Some(p) = &policy
        && let Some((strict, legacy)) = legacy::project(s, p)?
    {
        eligible = legacy;
        // Selectors are checked over every captured source, not only strict ones.
        let (restricted, _) = policy::selectors::restrict_project(p.legacy(), s, strict.policy());
        let report =
            super::run_policy(&strict, &restricted, parallel, &observe, |path, lowered| {
                inventory.record(path, lowered)
            })?;
        inventory.results(&report);
        analysis = Some(report);
    }
    // Preserve the strict event stream. Only files without a strict worker
    // emit universal scheduling events.
    let trace = |phase, path: &RepoPath| {
        if !inventory.deep.contains_key(path) && !inventory.failed.contains_key(path) {
            observe(phase, path)
        }
    };
    let files = jobs
        .iter()
        .map(|(path, (_, bytes))| (path, *bytes))
        .collect::<Vec<_>>();
    let indexed = match parallel {
        Some((driver, seed)) => driver.schedule(files, seed, &trace, |path, bytes| {
            universal::index(jobs[path].0, path, bytes)
        }),
        None => {
            let batch = jobs
                .iter()
                .map(|(path, (g, b))| (*g, path, *b))
                .collect::<Vec<_>>();
            jobs.keys().zip(universal::index_batch(&batch)).collect()
        }
    };
    let mut outcomes = BTreeMap::new();
    for (path, result) in indexed {
        if parallel.is_some() {
            trace(Phase::Merging, path)
        }
        outcomes.insert(path.as_str(), result);
    }
    inventory.collect(s, policy.as_ref(), outcomes)?;
    // Taken before the shared route moves the sinks of its files out of the syntax view.
    let observed_sinks = inventory
        .sinks
        .iter()
        .map(|s| (s.0.language.to_owned(), s.0.callee.clone()))
        .collect();
    // The third view. Bypassed entirely when nothing is promoted.
    let (shared, missing_guards) = if promotion.is_empty() {
        (BTreeMap::new(), Vec::new())
    } else {
        let text = s.policy().map(|p| &**p.text());
        shared::apply(
            *s.digest(),
            text,
            &jobs,
            promotion,
            &mut inventory,
            s,
            parallel,
        )?
    };
    if analysis.is_none() && !shared.is_empty() {
        let mut incomplete_langs = std::collections::BTreeSet::new();
        for row in &mut inventory.coverage.files {
            let Ok(repo) = RepoPath::from_bytes(&row.path.to_bytes()) else {
                continue;
            };
            if !jobs.contains_key(&repo) || shared.contains_key(&repo) || row.sink_sites > 0 {
                continue;
            }
            if row.status != "failed" {
                let cause = if row.language == "typescript" {
                    "IncompleteIndex"
                } else {
                    "UnsupportedLanguage"
                };
                row.causes.insert(cause);
                if row.status == "indexed" {
                    row.status = "partial";
                }
            }
            row.enumeration_complete = false;
            incomplete_langs.insert(row.language.clone());
        }
        if !incomplete_langs.is_empty() {
            for lang in &mut inventory.coverage.languages {
                if incomplete_langs.contains(&lang.language) {
                    lang.enumeration_complete = false;
                }
            }
        }
    }
    if let Some(p) = &policy {
        inventory.list_shared(p, &shared);
        let files: Vec<_> = shared.values().collect();
        inventory.coverage.unmatched_policy_entries = unmatched::check(
            p,
            &observed_sinks,
            &inventory.guards,
            &inventory.call_names,
            analysis.as_ref(),
            &files,
        );
    }
    Ok(ProjectReport::new(
        inputs,
        analysis,
        inventory.coverage,
        inventory.sinks,
        inventory.guards,
        eligible,
    )
    .with_shared(shared)
    .with_missing_guards(missing_guards))
}
