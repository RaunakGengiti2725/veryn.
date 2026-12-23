//! The third view: promoted files on the shared route. Each promoted file runs
//! once, after the universal index, on the pool if there is one. The results are
//! joined in path order. Its observed neutral sinks
//! join the shared findings on the exact site key. Any failure leaves a
//! located Unknown for every observed sink; it never removes one. A file that
//! fails as a whole is not complete, because its other calls were not compared
//! with the policy.

use super::{inventory::Inventory, promotion::Promotion};
use crate::{
    budget::Limits,
    cold::{Driver, Error, IR_VERSION},
    perm::{compile, verdict},
    policy::{Policy, PolicyError, ProjectPolicy, selectors},
    vn,
};
use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    panic::{AssertUnwindSafe, catch_unwind},
};
use veryn_core::{
    evidence::UnknownCause,
    id::{ContentDigest, RepoPath, SiteKey},
    report::{
        Bounds, Inputs, Report,
        project::{LocatedSinkUnknown, MissingGuard, SharedFailure, SharedFile, SyntaxSink},
    },
    snapshot::ProjectSnapshot,
    task::TaskState,
};
use veryn_lang::{prescan, universal::Grammar};

/// The shared-route entry, replaceable only by tests.
pub type Run = fn(Grammar, &RepoPath, &[u8], &Policy, Inputs) -> Result<Report, compile::Error>;

/// Route identity recorded in each shared report's inputs.
const ROUTE: &str = "shared-route/1";

fn inputs(project: ContentDigest, grammar: Grammar, policy: &Policy) -> Result<Inputs, Error> {
    let limits = Limits::default();
    Ok(Inputs {
        snapshot: project,
        parser_ir_version: IR_VERSION,
        resolver_config_hash: "none".into(),
        package_resolution_hash: "none".into(),
        framework_pack_versions: [
            ROUTE.to_owned(),
            format!("tree-sitter/{}", veryn_lang::universal::PARSER_VERSION),
            format!("grammar/{}/{}", grammar.id(), grammar.version()),
        ]
        .into(),
        policy_version: *policy.version(),
        rule_versions: [verdict::checker_id()?].into(),
        bounds: Bounds {
            max_transfers_per_fn: limits.transfers.max_transfers_per_fn as u64,
            max_dm_states: limits.max_dm_states as u64,
            max_scc_iters: 64,
            depth_cap: 64,
            vn_max_rounds: vn::Limits::default().max_rounds,
            prescan_max_bytes: prescan::MAX_BYTES as u64,
            prescan_max_depth: prescan::MAX_DEPTH as u64,
            prescan_max_tokens: prescan::MAX_TOKENS as u64,
        },
    })
}

/// Every observed sink, located, with one cause each.
fn all_unknown(observed: Vec<SyntaxSink>, cause: UnknownCause) -> Vec<LocatedSinkUnknown> {
    observed
        .into_iter()
        .map(|SyntaxSink(observation)| LocatedSinkUnknown {
            observation,
            causes: vec![cause],
        })
        .collect()
}

/// One promoted file, before it runs.
struct Job {
    grammar: Grammar,
    /// Its row in the coverage of the inventory.
    row: usize,
    observed: Vec<SyntaxSink>,
}

/// Runs every promoted file and moves its sinks out of the syntax view. Only the runs
/// themselves share the pool. What they need is made before them and what they give is joined
/// after them, both in path order, so nothing depends on which file is done first.
pub(super) fn apply(
    project: ContentDigest,
    text: Option<&str>,
    files: &BTreeMap<RepoPath, (Grammar, &[u8])>,
    promotion: &Promotion<'_>,
    inventory: &mut Inventory,
    snapshot: &ProjectSnapshot,
    parallel: Option<(&Driver, Option<u64>)>,
) -> Result<(BTreeMap<RepoPath, SharedFile>, Vec<MissingGuard>), Error> {
    let mut out = BTreeMap::new();
    let mut missing = Vec::new();
    // Without a policy nothing is observed and nothing can bind.
    let Some(text) = text else {
        return Ok((out, missing));
    };
    let mut policies = BTreeMap::new();
    let mut jobs = BTreeMap::new();
    let mut runs = Vec::new();
    for (path, &(grammar, bytes)) in files {
        if !promotion.contains(grammar) {
            continue;
        }
        // Indexing failed before sink enumeration: keep the unpromoted row.
        let Some(row) = inventory
            .coverage
            .files
            .iter()
            .position(|r| r.path.as_str() == path.as_str())
        else {
            continue;
        };
        // Only a file the index enumerated may run; any other status, known
        // or future, keeps the unpromoted row.
        if !matches!(inventory.coverage.files[row].status, "indexed" | "partial") {
            continue;
        }
        let (observed, rest) = std::mem::take(&mut inventory.sinks)
            .into_iter()
            .partition(|s| s.0.at.path() == path);
        inventory.sinks = rest;
        if let Entry::Vacant(entry) = policies.entry(grammar) {
            let policy = restricted(ProjectPolicy::project_grammar(text, grammar), snapshot);
            // The whole policy is valid, so one of its guards establishes the
            // predicate, and that guard has no form for this language.
            if let Err(PolicyError::UndefinedPredicate { at, name }) = &policy {
                missing.push(MissingGuard {
                    language: grammar.id(),
                    at: at.clone(),
                    predicate: name.clone(),
                });
            }
            entry.insert(match policy {
                Ok(policy) => {
                    let inputs = inputs(project, grammar, &policy)?;
                    Some((policy, inputs))
                }
                Err(_) => None,
            });
        }
        if policies[&grammar].is_some() {
            runs.push((path, bytes));
        }
        let job = Job {
            grammar,
            row,
            observed,
        };
        jobs.insert(path, job);
    }
    let run = |path: &RepoPath, bytes: &[u8]| {
        let grammar = jobs[path].grammar;
        let (policy, inputs) = policies[&grammar].as_ref().ok_or(SharedFailure::Compile)?;
        // A panic is the failure of this file alone, so it must not reach the pool.
        catch_unwind(AssertUnwindSafe(|| {
            (promotion.run)(grammar, path, bytes, policy, inputs.clone())
        }))
        .map_err(|_| SharedFailure::Panic)?
        .map_err(|_| SharedFailure::Compile)
    };
    let mut results: BTreeMap<&RepoPath, Result<Report, SharedFailure>> = match parallel {
        // The index has reported these files to the observer already.
        Some((driver, seed)) => driver.schedule(runs, seed, &|_, _| {}, run),
        None => runs
            .into_iter()
            .map(|(path, bytes)| (path, run(path, bytes)))
            .collect(),
    }
    .into_iter()
    .collect();
    for (path, job) in jobs {
        let Job {
            grammar,
            row,
            observed,
        } = job;
        // A file without a result had no policy to run with.
        let result = results.remove(path).unwrap_or(Err(SharedFailure::Compile));
        let file = match result {
            Ok(report) => joined(grammar, observed, report),
            Err(failure) => failed(grammar, observed, failure),
        };
        recount(inventory, row, &file);
        if failed_as_a_whole(&file) {
            incomplete(inventory, row);
        }
        out.insert(path.clone(), file);
    }
    Ok((out, missing))
}

/// Without a report, or with one that ends at a failed lowering, no call of the
/// file was compared with the policy. A failed lowering is an Unknown with neither
/// a function nor a place.
fn failed_as_a_whole(file: &SharedFile) -> bool {
    file.report.as_ref().is_none_or(|report| {
        report
            .unknowns
            .iter()
            .any(|u| u.function.is_none() && u.at.is_none())
    })
}

/// The file and its language are not complete. The run follows from its files.
fn incomplete(inventory: &mut Inventory, row: usize) {
    let coverage = &mut inventory.coverage;
    let file = &mut coverage.files[row];
    file.enumeration_complete = false;
    for language in &mut coverage.languages {
        if language.language == file.language {
            language.enumeration_complete = false;
        }
    }
}

/// Relative selectors keep only the rules that denote one module, checked over
/// every captured source of the project, as on the legacy route.
fn restricted(
    policy: Result<Policy, PolicyError>,
    snapshot: &ProjectSnapshot,
) -> Result<Policy, PolicyError> {
    let policy = policy?;
    Ok(match snapshot.policy() {
        Some(source) => selectors::restrict_project(&policy, snapshot, source).0,
        None => policy,
    })
}

fn failed(grammar: Grammar, observed: Vec<SyntaxSink>, failure: SharedFailure) -> SharedFile {
    let cause = match failure {
        SharedFailure::Panic => UnknownCause::FrontendPanic,
        SharedFailure::Compile => UnknownCause::UnsupportedResolution,
    };
    SharedFile {
        grammar: grammar.id().into(),
        report: None,
        unmatched: all_unknown(observed, cause),
        failure: Some(failure),
    }
}

/// Join on the exact site key. A sink with no finding takes the causes the
/// report locates at it, else its file-level causes, else
/// `UnsupportedResolution`.
fn joined(grammar: Grammar, observed: Vec<SyntaxSink>, report: Report) -> SharedFile {
    let found = report
        .obligations
        .iter()
        .map(|f| &f.task.obligation.site)
        .collect::<BTreeSet<&SiteKey>>();
    let file_causes = report
        .unknowns
        .iter()
        .filter(|u| u.function.is_none())
        .map(|u| u.cause)
        .collect::<BTreeSet<_>>();
    let unmatched = observed
        .into_iter()
        .filter(|s| !found.contains(&s.0.site))
        .map(|SyntaxSink(observation)| {
            // A cause located at this sink is the most specific one.
            let here = report
                .unknowns
                .iter()
                .filter(|u| u.at.as_ref() == Some(&observation.at))
                .map(|u| u.cause)
                .collect::<BTreeSet<_>>();
            let causes = if !here.is_empty() {
                here
            } else if !file_causes.is_empty() {
                file_causes.clone()
            } else {
                [UnknownCause::UnsupportedResolution].into()
            };
            LocatedSinkUnknown {
                observation,
                causes: causes.into_iter().collect(),
            }
        })
        .collect();
    SharedFile {
        grammar: grammar.id().into(),
        report: Some(report),
        unmatched,
        failure: None,
    }
}

/// Sink sites are the distinct finding sites plus the unmatched sinks; a
/// matched observation and its finding count once. As in the legacy view, a
/// site is analyzed when some finding at it is resolved.
fn recount(inventory: &mut Inventory, row: usize, file: &SharedFile) {
    let mut sites = BTreeMap::<&SiteKey, bool>::new();
    for f in file.report.iter().flat_map(|r| &r.obligations) {
        let resolved = matches!(f.task.state, TaskState::Resolved(_));
        *sites.entry(&f.task.obligation.site).or_default() |= resolved;
    }
    let total = (sites.len() + file.unmatched.len()) as u64;
    let open = (sites.values().filter(|&&r| !r).count() + file.unmatched.len()) as u64;
    let coverage = &mut inventory.coverage;
    let r = &mut coverage.files[row];
    let (old_total, old_open) = (r.sink_sites, r.unanalyzed_sink_sites);
    r.sink_sites = total;
    r.unanalyzed_sink_sites = open;
    let language = r.language.clone();
    coverage.sink_sites = coverage.sink_sites - old_total + total;
    coverage.unanalyzed_sink_sites = coverage.unanalyzed_sink_sites - old_open + open;
    if let Some(l) = coverage
        .languages
        .iter_mut()
        .find(|l| l.language == language)
    {
        l.sink_sites = l.sink_sites - old_total + total;
        l.unanalyzed_sink_sites = l.unanalyzed_sink_sites - old_open + open;
    }
}
