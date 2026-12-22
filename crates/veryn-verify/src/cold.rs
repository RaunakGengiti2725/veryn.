//! Cold analysis of an immutable snapshot, sequentially or on an explicit pool.

mod driver;
mod project;
pub use driver::{Driver, Phase};
pub use project::{
    PROMOTED, Promotion, admit, analyze_project, analyze_project_promoted, classify_project_path,
};

use crate::{
    bind,
    budget::Limits,
    perm::{compile, transfer::CallModel, verdict},
    policy, vn,
};
use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    ir::FunctionCoverage,
    report::{Bounds, Coverage, Function, Inputs, Inventory, Report, Skipped, Unknown},
    snapshot::Snapshot,
};
use veryn_lang::{prescan, ts::lower};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("inconsistent project route for {0}")]
    InvalidRoute(veryn_core::snapshot::CapturedPath),
    #[error("invalid worker count {0}")]
    InvalidThreads(usize),
    #[error("could not start analysis workers: {0}")]
    Pool(#[from] rayon::ThreadPoolBuildError),
    #[error("policy.toml: {0}")]
    Policy(#[from] policy::PolicyError),
    #[error(transparent)]
    Compile(#[from] compile::Error),
}

/// Capture must use the same extensions as the TypeScript frontend.
pub const EXTENSIONS: [&str; 3] = ["ts", "mts", "cts"];

const IR_VERSION: u32 = 2;

/// Sequential reference for callers without a pool. Use [Driver] to run files in parallel.
pub fn analyze(snapshot: &Snapshot) -> Result<Report, Error> {
    run(snapshot, None, |_, _| {})
}

fn run(
    snapshot: &Snapshot,
    parallel: Option<(&Driver, Option<u64>)>,
    observe: impl Fn(Phase, &RepoPath) + Sync,
) -> Result<Report, Error> {
    let policy = policy::parse(snapshot.policy().text())?;
    // Relative selectors keep only the rules that denote one module.
    let (policy, _) = policy::selectors::restrict(&policy, snapshot);
    run_policy(snapshot, &policy, parallel, observe, |_, _| {})
}

fn run_policy(
    snapshot: &Snapshot,
    policy: &policy::Policy,
    parallel: Option<(&Driver, Option<u64>)>,
    observe: impl Fn(Phase, &RepoPath) + Sync,
    mut record: impl FnMut(&RepoPath, &lower::Lowered),
) -> Result<Report, Error> {
    let model = CallModel::new(policy);
    let limits = Limits::default();
    let inputs = Inputs {
        snapshot: *snapshot.digest(),
        parser_ir_version: IR_VERSION,
        resolver_config_hash: "none".into(),
        package_resolution_hash: "none".into(),
        framework_pack_versions: Default::default(),
        policy_version: *policy.version(),
        rule_versions: [verdict::checker_id()?].into(),
        bounds: Bounds {
            max_transfers_per_fn: limits.transfers.max_transfers_per_fn as u64,
            max_dm_states: limits.max_dm_states as u64,
            // Full fixpoint iterations per recursive helper component.
            // Independent of VN rounds.
            max_scc_iters: crate::interproc::DEFAULT_MAX_SCC_ITERS,
            // Per-function AST depth in TypeScript lowering.
            depth_cap: 64,
            vn_max_rounds: vn::Limits::default().max_rounds,
            prescan_max_bytes: prescan::MAX_BYTES as u64,
            prescan_max_depth: prescan::MAX_DEPTH as u64,
            prescan_max_tokens: prescan::MAX_TOKENS as u64,
        },
    };
    let digest = inputs.digest();
    let coverage = Inventory {
        files: snapshot.files().keys().cloned().collect(),
        skipped_files: snapshot
            .skipped()
            .iter()
            .map(|(path, reason)| Skipped {
                path: path.clone(),
                reason: *reason,
            })
            .collect(),
        excluded_dirs: snapshot.excluded_dirs().clone(),
        ..Inventory::default()
    };
    let mut report = Report {
        inputs,
        obligations: Vec::new(),
        functions: Vec::new(),
        coverage,
        unknowns: Default::default(),
    };
    let files: Vec<_> = snapshot
        .files()
        .iter()
        .map(|(path, file)| (path, file.text().as_bytes()))
        .collect();
    let outcomes = match parallel {
        Some((driver, seed)) => driver.lower(files, &model, seed, &observe),
        None => {
            let batch = lower::batch(&files, |call| bind::classify(&model, call));
            files.into_iter().map(|(path, _)| path).zip(batch).collect()
        }
    };
    for (path, result) in outcomes {
        observe(Phase::Merging, path);
        let lowered = match result {
            Ok(module) => module,
            Err(cause) => {
                report.unknowns.insert(Unknown {
                    path: path.clone(),
                    cause,
                    function: None,
                    at: None,
                });
                continue;
            }
        };
        for function in lowered.module.functions() {
            let key = function.key();
            let coverage = match function.coverage() {
                FunctionCoverage::Complete => Coverage::Complete,
                FunctionCoverage::Partial => Coverage::Partial,
            };
            report.functions.push(Function {
                key: key.clone(),
                coverage,
            });
            for unsupported in function.unsupported() {
                let at = lowered
                    .locations
                    .get(key)
                    .and_then(|m| m.points.get(&unsupported.at))
                    .map(|loc| bind::location(path, loc))
                    .transpose()?;
                report.unknowns.insert(Unknown {
                    path: path.clone(),
                    cause: unsupported.reason.unknown_cause(),
                    function: Some(key.clone()),
                    at,
                });
            }
        }
        for (key, &cause) in &lowered.module.coverage().not_lowered {
            report.functions.push(Function {
                key: key.clone(),
                coverage: Coverage::Unknown,
            });
            report.coverage.unknown_functions.insert(key.clone());
            let loc = lowered.locations.get(key).and_then(|m| {
                if cause == UnknownCause::UnmodeledDecorator {
                    m.decorators.first()
                } else {
                    m.definition.as_ref()
                }
            });
            report.unknowns.insert(Unknown {
                path: path.clone(),
                cause,
                function: Some(key.clone()),
                at: loc.map(|l| bind::location(path, l)).transpose()?,
            });
        }
        // Summaries of this file's own helpers. Imported helpers stay
        // opaque calls.
        let functions: Vec<_> = lowered.module.functions().iter().collect();
        let mut summaries = crate::interproc::summary::summarize(
            &functions,
            &lowered.declared_async,
            policy,
            report.inputs.bounds.max_scc_iters,
        );
        // An async function of TypeScript runs at the call, up to its first `await`. A generator
        // does not, but its body is not lowered completely, so no write in it is followed.
        summaries.set_starts_at_call(functions.iter().map(|f| f.key().clone()).collect());
        summaries.set_imports_start_at_call();
        let text = snapshot
            .files()
            .get(path)
            .map_or(&[][..], |file| file.text().as_bytes());
        bind::collect(
            &lowered,
            policy,
            &model,
            digest,
            &mut report,
            &summaries,
            text,
        )?;
        record(path, &lowered);
    }
    report.sort();
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::test_fixtures::{CP01_EXPLICIT_SINK, CP01_WITHOUT_SINK};
    use veryn_core::{
        canon::to_compact_string,
        evidence::CheckerId,
        id::{ContentDigest, RepoPath},
        snapshot::{FileEntry, Language, PolicySource},
        task::{ResolvedClass, TaskState},
    };

    #[test]
    fn empty_analysis_declares_all_inputs_in_canonical_order() {
        let snapshot = Snapshot::new(
            Default::default(),
            Default::default(),
            Default::default(),
            PolicySource::new(
                RepoPath::new("policy.toml").unwrap(),
                "schema_version = 0\n",
            ),
        );
        let mut report = analyze(&snapshot).unwrap();
        assert!(report.obligations.is_empty());
        let expected = format!(
            concat!(
                r#"{{"snapshot":"{}","parser_ir_version":2,"resolver_config_hash":"none","#,
                r#""package_resolution_hash":"none","framework_pack_versions":[],"#,
                r#""policy_version":"{}","rule_versions":["perm-dataflow/0"],"#,
                r#""bounds":{{"max_transfers_per_fn":100000,"max_dm_states":64,"#,
                r#""max_scc_iters":64,"depth_cap":64,"vn_max_rounds":64,"#,
                r#""prescan_max_bytes":2097152,"prescan_max_depth":1024,"prescan_max_tokens":2049}}}}"#
            ),
            snapshot.digest(),
            policy::parse(snapshot.policy().text()).unwrap().version(),
        );
        assert_eq!(to_compact_string(&report.inputs), expected);
        let digest = ContentDigest::of_bytes(expected.as_bytes());
        assert_eq!(report.inputs.digest(), digest);
        report.inputs.parser_ir_version += 1;
        assert!(to_compact_string(&report).contains(r#""ir_version":3,"deps":"#));
    }

    fn cp01_report() -> Report {
        let path = RepoPath::new("src/workspace.ts").unwrap();
        let source = include_str!("../../../fixtures/ts/cp01_workspace_family/src/workspace.ts");
        let snapshot = Snapshot::new(
            [(path, FileEntry::new(source, Language::TypeScript))].into(),
            Default::default(),
            Default::default(),
            PolicySource::new(
                RepoPath::new("policy.toml").unwrap(),
                format!("{CP01_WITHOUT_SINK}{CP01_EXPLICIT_SINK}"),
            ),
        );
        analyze(&snapshot).unwrap()
    }

    #[test]
    fn changing_any_input_or_bound_makes_each_verdict_stale() {
        let report = cp01_report();
        assert_eq!(report.obligations.len(), 3);
        let digest = ContentDigest::of_bytes(to_compact_string(&report.inputs).as_bytes());
        assert_eq!(digest, report.inputs.digest());
        for finding in &report.obligations {
            let ledger = &finding.task.ledger;
            assert_eq!(ledger.evidence_log().count(), 1);
            let evidence = ledger.evidence_log().next().unwrap().body();
            assert_eq!(evidence.inputs_digest, digest);
            assert!(report.inputs.rule_versions.contains(&evidence.checker));
            assert!(ledger.aggregate(&digest).stale.is_empty());
        }
        for change in [
            |i: &mut Inputs| i.snapshot = ContentDigest::of_bytes(b"other snapshot"),
            |i: &mut Inputs| i.parser_ir_version += 1,
            |i: &mut Inputs| i.resolver_config_hash = "resolver".into(),
            |i: &mut Inputs| i.package_resolution_hash = "packages".into(),
            |i: &mut Inputs| i.framework_pack_versions = ["pack/1".into()].into(),
            |i: &mut Inputs| i.policy_version = ContentDigest::of_bytes(b"other policy"),
            |i: &mut Inputs| i.rule_versions = [CheckerId::new("perm-dataflow", 1).unwrap()].into(),
            |i: &mut Inputs| i.bounds.max_transfers_per_fn += 1,
            |i: &mut Inputs| i.bounds.max_dm_states += 1,
            |i: &mut Inputs| i.bounds.max_scc_iters += 1,
            |i: &mut Inputs| i.bounds.depth_cap += 1,
            |i: &mut Inputs| i.bounds.vn_max_rounds += 1,
            |i: &mut Inputs| i.bounds.prescan_max_bytes += 1,
            |i: &mut Inputs| i.bounds.prescan_max_depth += 1,
            |i: &mut Inputs| i.bounds.prescan_max_tokens += 1,
        ] {
            let mut changed = report.inputs.clone();
            change(&mut changed);
            let updated = changed.digest();
            assert_ne!(updated, digest, "{changed:?}");
            for finding in &report.obligations {
                let ledger = &finding.task.ledger;
                let id = ledger.evidence_log().next().unwrap().id();
                assert_eq!(ledger.aggregate(&updated).stale, [id]);
            }
        }
    }

    #[test]
    fn cp01_indexed_source_keeps_taint_origin_distinct_from_sink() {
        let report = cp01_report();
        assert_eq!(report.functions.len(), 3);
        let [dynamic, join, wrong] = report.obligations.as_slice() else {
            panic!("expected three tasks")
        };
        assert_eq!(
            dynamic.task.state,
            TaskState::Unknown(vec![UnknownCause::DynamicCall])
        );
        assert_eq!(dynamic.at.to_string(), "src/workspace.ts:27:9");
        assert!(
            dynamic
                .taints
                .iter()
                .any(|t| t.at.to_string() == "src/workspace.ts:26:9"
                    && t.reached == ["user#0".into(), "ws#0".into()].into())
        );
        assert_eq!(
            join.task.state,
            TaskState::Resolved(ResolvedClass::EstablishedUnderModel)
        );
        let item = join.task.ledger.evidence_log().next().unwrap().body();
        assert_eq!(item.fact_origins.len(), 2);
        assert_eq!(item.assumptions.len(), 6);
        assert_eq!(
            wrong.task.state,
            TaskState::Resolved(ResolvedClass::StaticCandidate)
        );
        let item = wrong.task.ledger.evidence_log().next().unwrap().body();
        assert_eq!(item.near_misses.first().unwrap().covers, "ws#0");
        assert!(item.path_witness.is_some());
    }
}
