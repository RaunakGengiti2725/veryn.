//! Binding entry for the shared lowering route. It lowers the file itself, so
//! trusted call and literal metadata always describes the IR being checked.
//! The binder, scopes and checker are the same ones the TypeScript route uses.

use std::collections::{BTreeMap, BTreeSet};

use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SemanticKey, SiteKey},
    ir::{Callee, FunctionCoverage},
    report::{Coverage, Function, Inputs, Inventory, OpenCall, Report, Unknown},
};
use veryn_lang::{shared::lower, universal::Grammar};

use super::{BindingInput, CallRecord, Coord, Scopes, collect_input, coord, push, scope};
use crate::{
    interproc::{self, Summaries},
    perm::{
        compile,
        transfer::{CallClass, CallModel},
    },
    policy::Policy,
};

/// Whether a call runs the body of every function of this language at once, at least up to
/// its first wait. Python says it for each function. The frontend does not say which functions
/// of Rust and C++ start later, so for these no function counts. The body of a generator is
/// not lowered completely, so no write in it is followed. This was measured for Python and
/// JavaScript only. Before C#, Dart, PHP, Go, Swift or Bash is promoted, check what starts
/// later there: iterators, `go f()`, `async let`, `f &`.
fn starts_at_call(grammar: Grammar) -> bool {
    match grammar {
        Grammar::Python | Grammar::Rust | Grammar::Cpp => false,
        Grammar::Bash
        | Grammar::C
        | Grammar::Csharp
        | Grammar::Dart
        | Grammar::Elixir
        | Grammar::Go
        | Grammar::Java
        | Grammar::Javascript
        | Grammar::Kotlin
        | Grammar::Lua
        | Grammar::Php
        | Grammar::Ruby
        | Grammar::Scala
        | Grammar::Swift
        | Grammar::Tsx
        | Grammar::Typescript => true,
    }
}

/// What is known about the functions of one file before a call in it is checked. Helper
/// summaries apply on the Python route only. Every route needs to know which closures are
/// inert.
pub(crate) fn summaries(
    grammar: Grammar,
    lowered: &lower::Lowered,
    input: &BindingInput<'_>,
    policy: &Policy,
    max_scc_iters: u32,
) -> Summaries {
    if grammar == Grammar::Python {
        let declared_async = interproc::summary::shared_declared_async(&lowered.bodies);
        return interproc::summarize_file(input, &declared_async, policy, max_scc_iters);
    }
    let functions: Vec<_> = input.functions.values().filter_map(|f| f.ir).collect();
    let mut summaries = interproc::summary::inert_only(&functions);
    interproc::summary::set_load_facts(&mut summaries, &functions, policy);
    if starts_at_call(grammar) {
        let keys = functions.iter().map(|function| function.key().clone());
        summaries.set_starts_at_call(keys.collect());
        summaries.set_imports_start_at_call();
    }
    summaries
}

/// Analyzes one file on the shared route. `inputs` declares the analysis
/// configuration; its digest identifies every task, as on the TypeScript route.
pub fn report(
    grammar: Grammar,
    path: &RepoPath,
    bytes: &[u8],
    policy: &Policy,
    inputs: Inputs,
) -> Result<Report, compile::Error> {
    let digest = inputs.digest();
    let mut report = Report {
        inputs,
        obligations: Vec::new(),
        functions: Vec::new(),
        coverage: Inventory {
            files: vec![path.clone()],
            ..Inventory::default()
        },
        unknowns: Default::default(),
    };
    let lowered = match lower::lower(grammar, path, bytes) {
        Ok(lowered) => lowered,
        Err(cause) => {
            report.unknowns.insert(Unknown {
                path: path.clone(),
                cause,
                function: None,
                at: None,
            });
            return Ok(report);
        }
    };
    let mut input = BindingInput::from_shared(&lowered, bytes);
    input.record_export_gaps(&lowered.inventory, policy, &mut report)?;
    functions(&lowered, &input, path, &mut report)?;
    let summaries = summaries(
        grammar,
        &lowered,
        &input,
        policy,
        report.inputs.bounds.max_scc_iters,
    );
    let model = CallModel::with_summaries(policy, &summaries);
    let mut scopes = Scopes::new();
    collect_input(
        &input,
        policy,
        &model,
        digest,
        &mut report,
        &mut scopes,
        &summaries,
        // Python module functions are module attributes, reachable by name
        // from any importer, so a helper-rooted row is always kept.
        None,
    )?;
    potential(
        grammar,
        &lowered,
        &input,
        policy,
        &model,
        digest,
        &mut report,
        &mut scopes,
        &summaries,
    )?;
    open_calls(&lowered, &input, &model, &mut report)?;
    suppressed(&lowered, &input, policy, &mut report)?;
    located_binder_unknowns(path, &mut report);
    located_opaque_calls(&mut report);
    let operations = &lowered.inventory.mapped.operations;
    for &op in &lowered.unindexed {
        let at = operations.get(op).map(|op| Coord {
            line: op.location.line,
            column: op.location.column,
        });
        report.unknowns.insert(Unknown {
            path: path.clone(),
            cause: UnknownCause::UnsupportedConstruct,
            function: None,
            at: at.map(|at| coord(path, at)).transpose()?,
        });
    }
    report.sort();
    Ok(report)
}

/// Causes the sink binder derives from the call's own arguments. Only these
/// get a record located at the finding: a finding-located record for any
/// other cause (a lowering gap, a depth cap) would hide a missing gap location.
const BINDER_CAUSES: [UnknownCause; 3] = [
    UnknownCause::UnresolvedSql,
    UnknownCause::UnsupportedSql,
    UnknownCause::UnboundResource,
];

/// One located unknown record per binder cause of each Unknown finding, at the
/// finding's own site. Reporting only: no task state or coverage changes.
fn located_binder_unknowns(path: &RepoPath, report: &mut Report) {
    let mut records = Vec::new();
    for finding in &report.obligations {
        let veryn_core::task::TaskState::Unknown(causes) = &finding.task.state else {
            continue;
        };
        for cause in causes.iter().filter(|c| BINDER_CAUSES.contains(c)) {
            records.push(Unknown {
                path: path.clone(),
                cause: *cause,
                function: Some(finding.task.obligation.site.function().clone()),
                at: Some(finding.at.clone()),
            });
        }
    }
    report.unknowns.extend(records);
}

/// One located unknown record per opaque call that contributes to an Unknown
/// finding, at the call itself. A call that no finding depends on gets none,
/// and an opaque sink keeps its location on the finding. Reporting only.
fn located_opaque_calls(report: &mut Report) {
    let mut records = Vec::new();
    for finding in &report.obligations {
        let veryn_core::task::TaskState::Unknown(causes) = &finding.task.state else {
            continue;
        };
        if !causes.contains(&UnknownCause::OpaqueCall) {
            continue;
        }
        for taint in &finding.taints {
            if taint.cause == UnknownCause::OpaqueCall
                && let Some(site) = &taint.site
            {
                records.push(Unknown {
                    path: taint.at.path().clone(),
                    cause: taint.cause,
                    function: Some(site.function().clone()),
                    at: Some(taint.at.clone()),
                });
            }
        }
    }
    report.unknowns.extend(records);
}

/// Function coverage and unsupported points, as the TypeScript route reports
/// them. An owner without IR is listed once, with one unknown per cause.
fn functions(
    lowered: &lower::Lowered,
    input: &BindingInput<'_>,
    path: &RepoPath,
    report: &mut Report,
) -> Result<(), compile::Error> {
    let index = &lowered.inventory.mapped.index;
    let owner_key = |owner: Option<usize>| -> &SemanticKey {
        owner
            .and_then(|d| index.definitions.get(d))
            .map_or(&index.module, |d| &d.key)
    };
    for (&key, func) in &input.functions {
        if let Some(ir) = func.ir {
            let coverage = match ir.coverage() {
                FunctionCoverage::Complete => Coverage::Complete,
                FunctionCoverage::Partial => Coverage::Partial,
            };
            report.functions.push(Function {
                key: key.clone(),
                coverage,
            });
            for unsupported in ir.unsupported() {
                let at = func
                    .points
                    .iter()
                    .find(|(point, _)| *point == unsupported.at)
                    .map(|&(_, at)| coord(path, at))
                    .transpose()?;
                report.unknowns.insert(Unknown {
                    path: path.clone(),
                    cause: unsupported.reason.unknown_cause(),
                    function: Some(key.clone()),
                    at,
                });
            }
            continue;
        }
        if func.not_lowered.is_empty() {
            continue;
        }
        report.functions.push(Function {
            key: key.clone(),
            coverage: Coverage::Unknown,
        });
        report.coverage.unknown_functions.insert(key.clone());
        for &cause in &func.not_lowered {
            let at = lowered
                .gaps
                .iter()
                .find(|gap| owner_key(gap.owner) == key && gap.cause == cause)
                .map(|gap| {
                    coord(
                        path,
                        Coord {
                            line: gap.location.line,
                            column: gap.location.column,
                        },
                    )
                })
                .transpose()?;
            report.unknowns.insert(Unknown {
                path: path.clone(),
                cause,
                function: Some(key.clone()),
                at,
            });
        }
    }
    Ok(())
}

/// The action and resource text of the first rule whose last name segment is
/// `name`, or None if no sink rule uses that name.
fn sink_named(policy: &Policy, name: &str) -> Option<(String, String)> {
    let last = |c: &crate::policy::CalleePattern| c.method.as_deref().unwrap_or(&c.name) == name;
    if let Some(rule) = policy.explicit_sinks().iter().find(|r| last(&r.callee)) {
        return Some((rule.action.clone(), format!("arg-role:{}", rule.resource)));
    }
    policy
        .sinks()
        .iter()
        .any(|r| last(&r.callee))
        .then(|| ("?".to_owned(), "sql-unbound".to_owned()))
}

/// The sink rule whose full dotted path (`import.name`, or
/// `import.name.method` for a method rule) is `target`, as the action and
/// resource text of an Unknown finding.
fn sink_at_path(policy: &Policy, target: &str) -> Option<(String, String)> {
    let path = |c: &crate::policy::CalleePattern| match &c.method {
        Some(method) => format!("{}.{}.{method}", c.import, c.name),
        None => format!("{}.{}", c.import, c.name),
    };
    if let Some(rule) = policy
        .explicit_sinks()
        .iter()
        .find(|r| path(&r.callee) == target)
    {
        return Some((rule.action.clone(), format!("arg-role:{}", rule.resource)));
    }
    policy
        .sinks()
        .iter()
        .any(|r| path(&r.callee) == target)
        .then(|| ("?".to_owned(), "sql-unbound".to_owned()))
}

/// I3-alias, Python only. `from a.b import c` binds the submodule `a.b.c`
/// unless a package attribute named `c` shadows it, and the shared route
/// cannot rule that reading out. So an imported callee whose dotted path
/// (specifier, imported name, then each member field) names a sink rule may
/// be that sink even though it is not the rule's exact import. It is reported
/// as Unknown, never proven. An ES named import binds an export, never a
/// submodule, so TypeScript and TSX are exempt. A computed or indexed member
/// never reaches this rule: the lowering gaps it, and the gapped call is
/// reported by I2.
fn submodule_alias(grammar: Grammar, policy: &Policy, callee: &Callee) -> Option<(String, String)> {
    if grammar != Grammar::Python {
        return None;
    }
    let Callee::Import {
        specifier,
        imported_name,
        member_path,
    } = callee
    else {
        return None;
    };
    let mut target = format!("{specifier}.{imported_name}");
    for field in member_path {
        target.push('.');
        target.push_str(field.as_str());
    }
    sink_at_path(policy, &target)
}

/// Calls named like a sink that the binder cannot evaluate. A call without a
/// kept instruction, and a kept call whose target is opaque or dynamic, each
/// yield one Unknown finding at the call, with the owner's causes. A name only
/// ever makes a call reported, never proven. Calls with a trusted sink target
/// were already handled by `collect_input`. A trusted target that is not a
/// sink is skipped, unless it is a Python submodule alias of a sink (see
/// `submodule_alias`), which is reported here as Unknown.
#[allow(clippy::too_many_arguments)]
fn potential<'a>(
    grammar: Grammar,
    lowered: &'a lower::Lowered,
    input: &'a BindingInput<'a>,
    policy: &'a Policy,
    model: &CallModel<'a>,
    digest: veryn_core::id::ContentDigest,
    report: &mut Report,
    scopes: &mut Scopes<'a>,
    summaries: &'a Summaries,
) -> Result<(), compile::Error> {
    let records: BTreeMap<&SiteKey, &CallRecord<'_>> =
        input.calls.iter().map(|r| (r.site, r)).collect();
    for call in &lowered.inventory.mapped.index.calls {
        let Some((mut action, mut binding)) =
            call.name.as_deref().and_then(|n| sink_named(policy, n))
        else {
            continue;
        };
        let record = records.get(&call.key);
        let alias = match record.and_then(|r| r.resolved) {
            Some(resolved) => match model.classify(resolved) {
                CallClass::Sink(_) | CallClass::Explicit(_) => continue,
                _ => match submodule_alias(grammar, policy, resolved) {
                    Some(rule) => Some(rule),
                    None => continue,
                },
            },
            None => None,
        };
        let key = call.key.function();
        let scope = scope(scopes, input, key, policy, model, digest, summaries)?;
        let cause = match (record, alias) {
            (None, _) => UnknownCause::UnsupportedConstruct,
            (Some(_), Some(rule)) => {
                (action, binding) = rule;
                UnknownCause::OpaqueCall
            }
            (Some(record), None) if record.optional_import.is_some() => continue,
            (Some(_), None) => match scope.calls.get(&call.key) {
                Some((_, Callee::Dynamic(_), _)) => UnknownCause::DynamicCall,
                _ => UnknownCause::OpaqueCall,
            },
        };
        let mut causes = scope.entry.causes.clone();
        causes.insert(cause);
        let start = input
            .functions
            .get(key)
            .and_then(|f| f.sites.get(&call.key));
        let at = coord(
            key.repo_path(),
            start.copied().unwrap_or(Coord {
                line: call.location.line,
                column: call.location.column,
            }),
        )?;
        let result = scope.unknown(&call.key, action, binding, causes)?;
        push(report, result, at);
    }
    Ok(())
}

/// Records the calls that got no finding, for the project run. The policy of this route
/// has no imported explicit sinks, so only the project run can compare a call with them.
/// No finding, state or written field changes.
fn open_calls(
    lowered: &lower::Lowered,
    input: &BindingInput<'_>,
    model: &CallModel<'_>,
    report: &mut Report,
) -> Result<(), compile::Error> {
    let records: BTreeMap<&SiteKey, &CallRecord<'_>> =
        input.calls.iter().map(|r| (r.site, r)).collect();
    let found: BTreeSet<&SiteKey> = report
        .obligations
        .iter()
        .map(|f| &f.task.obligation.site)
        .collect();
    let mut calls = Vec::new();
    for call in &lowered.inventory.mapped.index.calls {
        let Some(name) = &call.name else {
            continue;
        };
        if found.contains(&call.key) {
            continue;
        }
        // A constructor and a call without a record have no known target.
        let known = records
            .get(&call.key)
            .filter(|r| !r.construction)
            .and_then(|r| r.resolved.or(r.optional_import));
        let target = match known {
            Some(Callee::Local(_)) => continue,
            Some(callee @ Callee::Import { .. }) => {
                if matches!(
                    model.classify(callee),
                    CallClass::Sink(_) | CallClass::Explicit(_)
                ) {
                    continue;
                }
                Some(callee.clone())
            }
            Some(Callee::Opaque { .. } | Callee::Dynamic(_)) | None => None,
        };
        let at = Coord {
            line: call.location.line,
            column: call.location.column,
        };
        calls.push(OpenCall {
            at: coord(call.key.function().repo_path(), at)?,
            name: name.clone(),
            target,
        });
    }
    report.coverage.open_calls = calls;
    Ok(())
}

/// A suppressed site has no trusted instruction. Only the owner context and
/// the observation itself contribute evidence, even when a guard is nearby.
fn suppressed(
    lowered: &lower::Lowered,
    input: &BindingInput<'_>,
    policy: &Policy,
    report: &mut Report,
) -> Result<(), compile::Error> {
    use veryn_core::{
        fact::PredicateKind,
        ir::Terminator,
        task::{Obligation, StableRequirement},
    };
    let mut owners = BTreeMap::new();
    let digest = report.inputs.digest();
    for observed in &lowered.inventory.mapped.index.suppressed_calls {
        let call = &observed.call;
        let Some(name) = call.name.as_deref() else {
            continue;
        };
        let Some((action, resource_binding)) = call
            .qualifier
            .as_ref()
            .and_then(|q| sink_at_path(policy, &format!("{q}.{name}")))
            .or_else(|| sink_named(policy, name))
        else {
            continue;
        };
        let key = call.key.function();
        let owner = owners.entry(key).or_insert_with(|| {
            let mut owner = super::entry(policy, input, key);
            let func = &input.functions[key];
            if let Some(ir) = func.ir {
                for block in ir.block_ids() {
                    if let Terminator::Unknown(reason) = ir.blocks()[block.index()].terminator() {
                        owner.causes.insert(reason.unknown_cause());
                    }
                }
            } else if func.not_lowered.is_empty() {
                owner.causes.insert(UnknownCause::UnsupportedConstruct);
            } else {
                owner.causes.extend(&func.not_lowered);
            }
            owner
        });
        let mut causes = owner.causes.clone();
        causes.insert(observed.cause);
        let obligation = Obligation {
            slice_root: key.clone(),
            site: call.key.clone(),
            stable_requirement: StableRequirement {
                pred: PredicateKind::Allowed,
                action,
                resource_binding,
                principal_role: owner
                    .principal
                    .as_ref()
                    .map_or_else(|| "<unbound>".into(), ToString::to_string),
            },
        };
        let result =
            crate::perm::verdict::indexed_unknown(obligation, *policy.version(), digest, causes)?;
        let at = coord(
            key.repo_path(),
            Coord {
                line: call.location.line,
                column: call.location.column,
            },
        )?;
        push(report, result, at);
    }
    Ok(())
}
