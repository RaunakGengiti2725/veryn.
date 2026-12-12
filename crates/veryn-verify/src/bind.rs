//! Sink discovery and binding. The source index can retain sites
//! absent from the CFG. Only an emitted, resolved call can justify a proof.

mod sql;

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use veryn_core::{
    evidence::{Location, UnknownCause},
    fact::PredicateKind,
    id::{ContentDigest, RepoPath, SemanticKey, SiteKey, SiteKind},
    ir::{Callee, FunctionIr, Instr, InstrRef, OpaqueReason, Terminator},
    report::{Finding, Report, Taint, Unmodeled},
    task::{Obligation, StableRequirement},
};
use veryn_lang::{
    symbols::{Call, Symbols},
    ts::lower::{self, Lowered, SourceMap},
};

use crate::{
    budget::Limits,
    perm::{
        compile::{self, Evaluation, Locations, Resource, Sink},
        transfer::{CallClass, CallModel},
        verdict,
    },
    policy::{ArgRole, EntryTarget, ExplicitSink, ParamRole, Policy, PolicyRule},
};

pub(crate) fn classify(model: &CallModel<'_>, call: &Call) -> SiteKind {
    if let Some(target) = &call.optional_import
        && matches!(
            model.classify(target),
            CallClass::Explicit(_) | CallClass::Sink(_)
        )
    {
        return SiteKind::Sink;
    }
    match call.resolved.as_ref().map(|callee| model.classify(callee)) {
        Some(CallClass::Guard(_)) => SiteKind::Guard,
        Some(CallClass::Explicit(_) | CallClass::Sink(_)) => SiteKind::Sink,
        Some(CallClass::Loader(_)) => SiteKind::Loader,
        _ => SiteKind::Call,
    }
}

pub(crate) fn location(path: &RepoPath, loc: &lower::Location) -> Result<Location, compile::Error> {
    let line = NonZeroU32::new(loc.line).ok_or(compile::Error::InvalidCoordinate)?;
    let column = NonZeroU32::new(loc.column).ok_or(compile::Error::InvalidCoordinate)?;
    Ok(Location::new(path.clone(), line, column))
}

#[derive(Default)]
struct Entry {
    principal: Option<ParamRole>,
    causes: BTreeSet<UnknownCause>,
}

fn entry(policy: &Policy, symbols: &Symbols, key: &SemanticKey) -> Entry {
    let mut result = Entry::default();
    let mut roles = BTreeSet::new();
    for rule in policy
        .entrypoints()
        .iter()
        .filter(|r| r.file == *key.repo_path())
    {
        match &rule.target {
            EntryTarget::Export(name) if symbols.exports.get(name) == Some(key) => {}
            EntryTarget::Symbol(name) if name == key.qualified_symbol() => {
                if symbols
                    .functions
                    .iter()
                    .filter(|f| f.key.qualified_symbol() == name)
                    .count()
                    != 1
                {
                    result.causes.insert(UnknownCause::UnsupportedResolution);
                }
            }
            _ => continue,
        }
        roles.insert(&rule.principal);
        result.causes.extend(rule.unsupported_cause());
    }
    if key.qualified_symbol() == "<module>" || roles.is_empty() {
        result
            .causes
            .insert(UnknownCause::InterproceduralNotSupported);
    } else if roles.len() > 1 {
        result.causes.insert(UnknownCause::UnsupportedResolution);
    } else {
        result.principal = roles.pop_first().cloned();
    }
    result
}

// Only the specific downgrade emitted for a verified spread import can
// preserve pre-spread roles. An arbitrary opaque call at that site cannot.
fn spread_import(call: &Call, callee: &Callee) -> bool {
    call.import_eligibility.has_runtime_origin()
        && matches!(call.resolved, Some(Callee::Import { .. }))
        && matches!(callee, Callee::Opaque {
            reason: OpaqueReason::UnresolvedGlobal,
            name,
            receiver: None,
        } if name == call.site.callee_hint())
}

fn callee_issue(call: &Call, callee: &Callee, allow_spread: bool) -> Option<UnknownCause> {
    if matches!(callee, Callee::Dynamic(_)) {
        return Some(UnknownCause::DynamicCall);
    }
    if (call.import_eligibility.has_runtime_origin() && Some(callee) == call.resolved.as_ref())
        || (allow_spread && spread_import(call, callee))
    {
        return None;
    }
    Some(UnknownCause::OpaqueCall)
}

struct Scope<'a> {
    policy: &'a Policy,
    inputs: ContentDigest,
    function: Option<&'a FunctionIr>,
    entry: Entry,
    map: &'a SourceMap,
    points: Locations,
    calls: BTreeMap<&'a SiteKey, (InstrRef, &'a Callee, usize)>,
    loader_spreads: compile::LoaderSpreads<'a>,
}

impl<'a> Scope<'a> {
    fn new(
        lowered: &'a Lowered,
        key: &SemanticKey,
        policy: &'a Policy,
        model: &CallModel<'a>,
        inputs: ContentDigest,
    ) -> Result<Self, compile::Error> {
        let map = lowered
            .locations
            .get(key)
            .ok_or(compile::Error::InvalidCoordinate)?;
        let mut entry = entry(policy, &lowered.symbols, key);
        let module = &lowered.module;
        let function = module.functions().iter().find(|f| f.key() == key);
        let points = map
            .points
            .iter()
            .map(|(&p, loc)| Ok((p, location(key.repo_path(), loc)?)))
            .collect::<Result<_, compile::Error>>()?;
        let mut calls = BTreeMap::new();
        if let Some(f) = function {
            for block in f.block_ids() {
                let body = &f.blocks()[block.index()];
                if let Terminator::Unknown(reason) = body.terminator() {
                    entry.causes.insert(reason.unknown_cause());
                }
                for (i, instr) in body.instrs().iter().enumerate() {
                    if let Instr::Call {
                        site, callee, args, ..
                    } = instr
                    {
                        let at = InstrRef {
                            block,
                            index: i as u32,
                        };
                        if calls.insert(site, (at, callee, args.len())).is_some() {
                            return Err(compile::Error::InvalidSink);
                        }
                    }
                }
            }
        } else {
            entry.causes.insert(
                module
                    .coverage()
                    .not_lowered
                    .get(key)
                    .copied()
                    .unwrap_or(UnknownCause::UnsupportedConstruct),
            );
        }
        // A spread import is opaque in the IR. Keep exact indexed identity
        // solely for key-position and context diagnostics on its awaited row.
        let mut loader_spreads = BTreeMap::new();
        if !map.spread.is_empty() {
            for call in &lowered.symbols.calls {
                if call.site.function() == key
                    && !call.construction
                    && let Some(target) = &call.resolved
                    && let CallClass::Loader(rule) = model.classify(target)
                    && let Some(spreads) = map.spread.get(&call.site)
                    && let Some((_, callee, _)) = calls.get(&call.site)
                    && spread_import(call, callee)
                {
                    let shifted = spreads
                        .iter()
                        .any(|&i| i <= rule.returns_row.key_arg as usize);
                    loader_spreads.insert(call.site.clone(), (rule, shifted));
                }
            }
        }
        Ok(Self {
            policy,
            inputs,
            function,
            entry,
            map,
            points,
            calls,
            loader_spreads,
        })
    }

    fn evaluate(&self, call: &Call, rule: &ExplicitSink) -> Result<Evaluation, compile::Error> {
        let site = &call.site;
        let mut causes = self.entry.causes.clone();
        causes.extend(rule.unsupported_cause());
        if call.optional_import.is_some() {
            causes.insert(UnknownCause::UnsupportedConstruct);
        }
        let ArgRole::Arg { index, field } = &rule.resource else {
            return Err(compile::Error::InvalidSink);
        };
        let spread = self.map.spread.get(site);
        let shifted =
            spread.is_some_and(|positions| positions.iter().any(|&i| i <= *index as usize));
        if shifted {
            causes.insert(UnknownCause::UnboundResource);
        }
        if let Some(&(at, callee, count)) = self.calls.get(site) {
            if *index as usize >= count {
                causes.insert(UnknownCause::UnboundResource);
            }
            causes.extend(callee_issue(call, callee, spread.is_some()));
            if causes.is_empty()
                && let (Some(function), Some(principal)) = (self.function, &self.entry.principal)
            {
                let sink = Sink {
                    at,
                    site: site.clone(),
                    action: rule.action.clone(),
                    principal: principal.clone(),
                    resource: Resource::Argument {
                        index: *index,
                        field: field.clone(),
                    },
                };
                return self.check(function, &sink, None);
            }
        }
        if causes.is_empty() {
            causes.insert(UnknownCause::UnsupportedConstruct);
        }
        self.unknown(
            site,
            rule.action.clone(),
            format!("arg-role:{}", rule.resource),
            causes,
        )
    }

    fn check(
        &self,
        function: &FunctionIr,
        sink: &Sink,
        array: Option<InstrRef>,
    ) -> Result<Evaluation, compile::Error> {
        compile::check_bound(
            function,
            self.policy,
            sink,
            &self.points,
            self.inputs,
            Limits::default(),
            compile::IndexedCall {
                loader_spreads: &self.loader_spreads,
                array,
            },
        )
    }

    fn unknown(
        &self,
        site: &SiteKey,
        action: String,
        resource_binding: String,
        causes: BTreeSet<UnknownCause>,
    ) -> Result<Evaluation, compile::Error> {
        let obligation = Obligation {
            slice_root: site.function().clone(),
            site: site.clone(),
            stable_requirement: StableRequirement {
                pred: PredicateKind::Allowed,
                action,
                principal_role: self
                    .entry
                    .principal
                    .as_ref()
                    .map_or_else(|| "<unbound>".into(), ToString::to_string),
                resource_binding,
            },
        };
        verdict::indexed_unknown(obligation, *self.policy.version(), self.inputs, causes)
    }
}

pub(crate) fn collect(
    lowered: &Lowered,
    policy: &Policy,
    model: &CallModel<'_>,
    inputs: ContentDigest,
    report: &mut Report,
) -> Result<(), compile::Error> {
    let mut scopes = BTreeMap::new();
    for call in &lowered.symbols.calls {
        let Some(target) = call
            .resolved
            .as_ref()
            .or(call.optional_import.as_ref())
            .filter(|_| !call.construction)
        else {
            continue;
        };
        let class = model.classify(target);
        if !matches!(class, CallClass::Sink(_) | CallClass::Explicit(_)) {
            continue;
        }
        let key = call.site.function();
        let scope = match scopes.entry(key) {
            std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::btree_map::Entry::Vacant(e) => {
                e.insert(Scope::new(lowered, key, policy, model, inputs)?)
            }
        };
        let source = scope
            .map
            .sites
            .get(&call.site)
            .ok_or(compile::Error::InvalidCoordinate)?;
        let at = location(key.repo_path(), source)?;
        let result = match class {
            CallClass::Explicit(rule) => Some(scope.evaluate(call, rule)?),
            CallClass::Sink(rule) => scope.sql(call, rule)?,
            _ => continue,
        };
        let Some(result) = result else {
            report.coverage.unmodeled_sinks.insert(Unmodeled {
                site: call.site.clone(),
                at,
            });
            continue;
        };
        let taints = result
            .dm
            .into_iter()
            .flat_map(|outcome| outcome.taints)
            .map(|t| Taint {
                cause: t.cause,
                at: t.at,
                site: t.site,
                reached: t.reached,
            })
            .collect();
        report.obligations.push(Finding {
            task: result.task,
            at,
            taints,
        });
    }
    Ok(())
}
