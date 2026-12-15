use std::{path::Path, sync::Arc};

use veryn_core::{id::RepoPath, report::project::ProjectReport};
use veryn_store::capture::{self, ProjectOptions};
use veryn_verify::cold::{self, Promotion};

pub(crate) fn promoted() -> (ProjectReport, ProjectReport) {
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../veryn-verify/tests/project_routing/mixed");
    let snap = capture::project(
        &root,
        &RepoPath::new("policy.toml").unwrap(),
        &ProjectOptions::new(Arc::new(cold::classify_project_path)),
    )
    .unwrap();
    let plain = cold::analyze_project_promoted(&snap, &Promotion::explicit(&[])).unwrap();
    let promoted = cold::analyze_project_promoted(
        &snap,
        &Promotion::explicit(&[cold::admit("python").unwrap()]),
    )
    .unwrap();
    assert!(plain.shared().is_empty());
    assert!(!promoted.shared().is_empty());
    assert!(!promoted.legacy_output_eligible());
    assert!(promoted.shared().values().any(|file| {
        file.report
            .as_ref()
            .is_some_and(|report| !report.obligations.is_empty())
    }));
    (plain, promoted)
}

// The hook integration suite imports this module for promoted() alone.
#[allow(dead_code)]
pub(crate) enum Case {
    Plain,
    Failure,
    Mixed,
    Lost,
    Successful,
}
#[allow(dead_code)]
pub(crate) fn injected(case: Case) -> ProjectReport {
    use std::collections::BTreeMap;
    use veryn_core::{
        evidence::{Location, UnknownCause},
        id::{SiteKey, SiteKind},
        report::{Finding, Report, project::*},
        task::{EvidenceLedger, ResolvedClass, TaskState},
    };
    let (_, source) = promoted();
    let (path, file) = source.shared().first_key_value().unwrap();
    let template = file.report.as_ref().unwrap();
    let empty = || Report {
        inputs: template.inputs.clone(),
        obligations: vec![],
        functions: vec![],
        coverage: Default::default(),
        unknowns: Default::default(),
    };
    let i = source.inputs();
    let project = ProjectReport::new(
        ProjectInputs {
            project_digest: i.project_digest,
            policy_present: true,
            policy_digest: i.policy_digest,
            policy_version: i.policy_version,
            registry_version: i.registry_version,
            parser_version: i.parser_version,
            grammars: i.grammars.clone(),
            bounds: ParserBounds {
                max_bytes: 1,
                max_depth: 1,
                max_nodes: 1,
                max_progress_checks: 1,
                max_key_bytes: 1,
            },
        },
        Some(empty()),
        Default::default(),
        vec![],
        vec![],
        true,
    );
    if matches!(case, Case::Plain) {
        return project;
    }
    let mut files = BTreeMap::new();
    if matches!(case, Case::Mixed | Case::Failure) {
        files.insert(
            RepoPath::new("z.py").unwrap(),
            SharedFile {
                grammar: "python".into(),
                report: None,
                unmatched: vec![],
                failure: Some(SharedFailure::Compile),
            },
        );
    }
    if !matches!(case, Case::Failure) {
        let mut report = empty();
        let task = &template.obligations[0].task;
        let owner = task.obligation.site.function().clone();
        let site = |n| SiteKey::new(owner.clone(), SiteKind::Sink, "save", n);
        let at = |n: u32| Location::new(path.clone(), n.try_into().unwrap(), 1.try_into().unwrap());
        for n in 1..=2 {
            let mut task = task.clone();
            task.obligation.site = site(n);
            task.id = task.obligation.id();
            task.ledger = EvidenceLedger::new(task.id);
            task.state = if n == 1 && !matches!(case, Case::Lost) {
                TaskState::Resolved(ResolvedClass::EstablishedUnderModel)
            } else {
                TaskState::Unknown(vec![UnknownCause::DynamicCall])
            };
            report.obligations.push(Finding {
                task,
                at: at(n),
                taints: Default::default(),
            });
        }
        let observation = Observation {
            language: "python",
            site: site(3),
            owner,
            at: at(3),
            callee: "save".into(),
            start: 0,
            end: 1,
            legacy_site: None,
        };
        files.insert(
            path.clone(),
            SharedFile {
                grammar: "python".into(),
                report: Some(report),
                unmatched: vec![LocatedSinkUnknown {
                    observation,
                    causes: vec![UnknownCause::UnsupportedConstruct],
                }],
                failure: None,
            },
        );
    }
    project.with_shared(files)
}

/// A project analyzed with the empty registry: the legacy and syntax routes
/// only, for scorers that do not model the shared route.
#[allow(dead_code)]
pub(crate) fn legacy_only(snap: &veryn_core::snapshot::ProjectSnapshot) -> ProjectReport {
    cold::analyze_project_promoted(snap, &Promotion::explicit(&[])).unwrap()
}
