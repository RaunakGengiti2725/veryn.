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
