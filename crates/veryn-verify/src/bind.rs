//! Sink discovery and binding. The source index can retain sites
//! absent from the CFG. Only an emitted, resolved call can justify a proof.

pub(crate) mod input;
pub mod shared;
pub(crate) mod sql;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use veryn_core::{
    evidence::{Location, UnknownCause},
    fact::PredicateKind,
    id::{ContentDigest, RepoPath, SemanticKey, SiteKey, SiteKind},
    ir::{Callee, FunctionIr, Instr, InstrRef, OpaqueReason, Terminator},
    report::{Finding, PolicyCallee, Report, Taint, Unmodeled},
    task::{Obligation, StableRequirement},
};
use veryn_lang::{
    symbols::Call,
    ts::lower::{self, Lowered},
};

use input::{BindingInput, CallRecord, Coord, FunctionInput};

use crate::{
    budget::Limits,
    interproc::{
        Summaries,
        lift::{self, HelperSink, Role},
    },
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

fn coord(path: &RepoPath, at: Coord) -> Result<Location, compile::Error> {
    let line = u32::try_from(at.line)
        .ok()
        .and_then(NonZeroU32::new)
        .ok_or(compile::Error::InvalidCoordinate)?;
    let column = u32::try_from(at.column)
        .ok()
        .and_then(NonZeroU32::new)
        .ok_or(compile::Error::InvalidCoordinate)?;
    Ok(Location::new(path.clone(), line, column))
}

#[derive(Default)]
struct Entry {
    principal: Option<ParamRole>,
    principal_id: Option<ParamRole>,
    causes: BTreeSet<UnknownCause>,
}

fn entry(policy: &Policy, input: &BindingInput<'_>, key: &SemanticKey) -> Entry {
    let mut result = Entry::default();
    let mut roles = BTreeSet::new();
    for rule in policy
        .entrypoints()
        .iter()
        .filter(|r| r.file == *key.repo_path())
    {
        match &rule.target {
            EntryTarget::Export(name) if input.exports.get(name.as_str()) == Some(&key) => {}
            EntryTarget::Symbol(name) if name == key.qualified_symbol() => match rule.disambiguator
            {
                // File, symbol and disambiguator name exactly one function.
                Some(at) if at != key.disambiguator() => continue,
                Some(_) => {}
                None => {
                    if input
                        .function_keys
                        .iter()
                        .filter(|k| k.qualified_symbol() == name)
                        .count()
                        != 1
                    {
                        result.causes.insert(UnknownCause::UnsupportedResolution);
                    }
                }
            },
            _ => continue,
        }
        roles.insert((&rule.principal, rule.principal_id.as_ref()));
        result.causes.extend(rule.unsupported_cause());
    }
    if roles.is_empty()
        && key.qualified_symbol() != "<module>"
        && let Some(causes) = input.export_causes.get(key).filter(|c| !c.is_empty())
    {
        result.causes.extend(causes);
    } else if key.qualified_symbol() == "<module>" || roles.is_empty() {
        result
            .causes
            .insert(UnknownCause::InterproceduralNotSupported);
    } else if roles.len() > 1 {
        result.causes.insert(UnknownCause::UnsupportedResolution);
    } else if let Some((principal, principal_id)) = roles.pop_first() {
        result.principal = Some(principal.clone());
        result.principal_id = principal_id.cloned();
    }
    result
}

// Only the specific downgrade emitted for a verified spread import can
// preserve pre-spread roles. An arbitrary opaque call at that site cannot.
fn spread_import(call: &CallRecord<'_>, callee: &Callee) -> bool {
    call.runtime_origin
        && matches!(call.resolved, Some(Callee::Import { .. }))
        && matches!(callee, Callee::Opaque {
            reason: OpaqueReason::UnresolvedGlobal,
            name,
            receiver: None,
        } if name == call.site.callee_hint())
}

fn callee_issue(
    call: &CallRecord<'_>,
    callee: &Callee,
    allow_spread: bool,
) -> Option<UnknownCause> {
    if matches!(callee, Callee::Dynamic(_)) {
        return Some(UnknownCause::DynamicCall);
    }
    if (call.runtime_origin && Some(callee) == call.resolved)
        || (allow_spread && spread_import(call, callee))
    {
        return None;
    }
    Some(UnknownCause::OpaqueCall)
}

/// A helper sink captured in descriptor mode, with its array argument.
type Captured = (Sink, Option<InstrRef>);

struct Scope<'a> {
    policy: &'a Policy,
    inputs: ContentDigest,
    function: Option<&'a FunctionIr>,
    entry: Entry,
    func: &'a FunctionInput<'a>,
    points: Locations,
    calls: BTreeMap<&'a SiteKey, (InstrRef, &'a Callee, usize)>,
    loader_spreads: compile::LoaderSpreads<'a>,
    summaries: &'a Summaries,
    /// Descriptor mode for a helper's sink: [`Scope::check`] records the
    /// sink instead of deciding it.
    capture: Option<RefCell<Option<Captured>>>,
}

impl<'a> Scope<'a> {
    /// A scope with no helper summaries, for unit tests of one file.
    #[cfg(test)]
    fn new(
        input: &'a BindingInput<'a>,
        key: &SemanticKey,
        policy: &'a Policy,
        model: &CallModel<'a>,
        inputs: ContentDigest,
    ) -> Result<Self, compile::Error> {
        Self::with_summaries(
            input,
            key,
            policy,
            model,
            inputs,
            &crate::interproc::NO_SUMMARIES,
        )
    }

    fn with_summaries(
        input: &'a BindingInput<'a>,
        key: &SemanticKey,
        policy: &'a Policy,
        model: &CallModel<'a>,
        inputs: ContentDigest,
        summaries: &'a Summaries,
    ) -> Result<Self, compile::Error> {
        let func = input
            .functions
            .get(key)
            .ok_or(compile::Error::InvalidCoordinate)?;
        let mut entry = entry(policy, input, key);
        let function = func.ir;
        let points = func
            .points
            .iter()
            .map(|&(p, at)| Ok((p, coord(key.repo_path(), at)?)))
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
        } else if func.not_lowered.is_empty() {
            entry.causes.insert(UnknownCause::UnsupportedConstruct);
        } else {
            entry.causes.extend(func.not_lowered.iter().copied());
        }
        // A spread import is opaque in the IR. Keep exact indexed identity
        // solely for key-position and context diagnostics on its awaited row.
        let mut loader_spreads = BTreeMap::new();
        if !func.spread.is_empty() {
            for call in &input.calls {
                if call.site.function() == key
                    && !call.construction
                    && let Some(target) = call.resolved
                    && let CallClass::Loader(rule) = model.classify(target)
                    && let Some(spreads) = func.spread.get(call.site)
                    && let Some((_, callee, _)) = calls.get(call.site)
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
            func,
            points,
            calls,
            loader_spreads,
            summaries,
            capture: None,
        })
    }

    fn evaluate(
        &self,
        call: &CallRecord<'_>,
        rule: &ExplicitSink,
    ) -> Result<Evaluation, compile::Error> {
        let site = call.site;
        let mut causes = self.entry.causes.clone();
        causes.extend(rule.unsupported_cause());
        if call.optional_import.is_some() {
            causes.insert(UnknownCause::UnsupportedConstruct);
        }
        let ArgRole::Arg { index, field } = &rule.resource else {
            return Err(compile::Error::InvalidSink);
        };
        let spread = self.func.spread.get(site);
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
                    opaque_sql: false,
                };
                return self.check(function, &sink, None, false, None);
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

    /// `joins_reference`: the statement also reads joined tables that the
    /// policy declares `reference`, so a proof rests on that declaration too.
    /// `owner`: see [`compile::IndexedCall::owner`].
    fn check(
        &self,
        function: &FunctionIr,
        sink: &Sink,
        array: Option<InstrRef>,
        joins_reference: bool,
        owner: Option<&ParamRole>,
    ) -> Result<Evaluation, compile::Error> {
        if let Some(capture) = &self.capture {
            *capture.borrow_mut() = Some((sink.clone(), array));
            return self.unknown(
                &sink.site,
                sink.action.clone(),
                sink.resource.binding(),
                BTreeSet::from([UnknownCause::InterproceduralNotSupported]),
            );
        }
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
                joins_reference,
                owner,
            },
            self.summaries,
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

    /// A read of a table the policy declares `reference`: the same obligation
    /// as [`Self::unknown`] would carry, resolved under the declared-reference
    /// assumption alone.
    fn declared_reference(
        &self,
        site: &SiteKey,
        action: String,
        table: &str,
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
                resource_binding: format!("sql-reference:{table}"),
            },
        };
        verdict::declared_reference(obligation, *self.policy.version(), self.inputs)
    }
}

pub(crate) fn collect(
    lowered: &Lowered,
    policy: &Policy,
    model: &CallModel<'_>,
    inputs: ContentDigest,
    report: &mut Report,
    summaries: &Summaries,
    text: &[u8],
) -> Result<(), compile::Error> {
    collect_input(
        &BindingInput::from_oxc(lowered),
        policy,
        model,
        inputs,
        report,
        &mut BTreeMap::new(),
        summaries,
        Some(text),
    )
}

type Scopes<'a> = BTreeMap<&'a SemanticKey, Scope<'a>>;

fn scope<'s, 'a>(
    scopes: &'s mut Scopes<'a>,
    input: &'a BindingInput<'a>,
    key: &'a SemanticKey,
    policy: &'a Policy,
    model: &CallModel<'a>,
    inputs: ContentDigest,
    summaries: &'a Summaries,
) -> Result<&'s Scope<'a>, compile::Error> {
    Ok(match scopes.entry(key) {
        std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
        std::collections::btree_map::Entry::Vacant(e) => e.insert(Scope::with_summaries(
            input, key, policy, model, inputs, summaries,
        )?),
    })
}

/// A function whose sinks are lifted to the entries that reach it: a
/// top-level function with no entry rule and no other issue. A nested
/// function may share captured state with its enclosing function, which a
/// parameter-rooted summary does not model, so it is never a helper.
fn plain_helper(key: &SemanticKey, entry: &Entry) -> bool {
    entry.principal.is_none()
        && entry.causes == BTreeSet::from([UnknownCause::InterproceduralNotSupported])
        && key.qualified_symbol() != "<module>"
        && !key.qualified_symbol().contains("::")
}

/// Every call whose trusted target is a sink yields exactly one finding or
/// one unmodeled entry, whatever function owns it. An owner that is not an
/// entry gets the entry causes instead of being skipped.
#[allow(clippy::too_many_arguments)]
fn collect_input<'a>(
    input: &'a BindingInput<'a>,
    policy: &'a Policy,
    model: &CallModel<'a>,
    inputs: ContentDigest,
    report: &mut Report,
    scopes: &mut Scopes<'a>,
    summaries: &'a Summaries,
    text: Option<&[u8]>,
) -> Result<(), compile::Error> {
    let mut helpers: Vec<HelperSink> = Vec::new();
    let mut pending: Vec<(Evaluation, Location)> = Vec::new();
    for call in &input.calls {
        let Some(target) = call
            .resolved
            .or(call.optional_import)
            .filter(|_| !call.construction)
        else {
            continue;
        };
        let class = model.classify(target);
        let callee = match class {
            CallClass::Sink(rule) => &rule.callee,
            CallClass::Explicit(rule) => &rule.callee,
            _ => continue,
        };
        report.coverage.matched_sinks.insert(
            call.site.clone(),
            PolicyCallee {
                import: callee.import.clone(),
                name: callee.name.clone(),
                method: callee.method.clone(),
            },
        );
        let key = call.site.function();
        let scope = scope(scopes, input, key, policy, model, inputs, summaries)?;
        let source = scope
            .func
            .sites
            .get(call.site)
            .ok_or(compile::Error::InvalidCoordinate)?;
        let at = coord(key.repo_path(), *source)?;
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
        // A plain helper's sink is described again in descriptor mode, to
        // be lifted to the entries that reach it.
        let helper = scope.function.is_some() && plain_helper(key, &scope.entry);
        if helper {
            let mut descriptor =
                Scope::with_summaries(input, key, policy, model, inputs, summaries)?;
            descriptor.entry = Entry {
                principal: Some(ParamRole {
                    index: 0,
                    fields: Vec::new(),
                }),
                principal_id: None,
                causes: BTreeSet::new(),
            };
            descriptor.capture = Some(RefCell::new(None));
            match class {
                CallClass::Explicit(rule) => {
                    descriptor.evaluate(call, rule)?;
                }
                CallClass::Sink(rule) => {
                    descriptor.sql(call, rule)?;
                }
                _ => {}
            }
            if let Some((sink, array)) = descriptor.capture.and_then(RefCell::into_inner) {
                helpers.push(HelperSink {
                    key: key.clone(),
                    sink,
                    array,
                });
                pending.push((result, at));
                continue;
            }
        }
        push(report, result, at);
    }
    if helpers.is_empty() {
        return Ok(());
    }
    let functions: BTreeMap<&SemanticKey, &FunctionIr> = input
        .functions
        .iter()
        .filter_map(|(key, f)| Some((*key, f.ir?)))
        .collect();
    // Only a frontend that gives the file text and whose helpers cannot be
    // reached by name from elsewhere may drop a helper-rooted row.
    let droppable: BTreeSet<SemanticKey> = text
        .map(|text| {
            functions
                .keys()
                .copied()
                .filter(|key| {
                    lift::occurrences(text, key.qualified_symbol())
                        == 1 + lift::direct_calls(&functions, key)
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let exported: BTreeSet<&SemanticKey> = input.exports.values().copied().collect();
    let referenced = lift::referenced(&functions);
    let role = |key: &SemanticKey| {
        let entry = entry(policy, input, key);
        if entry.principal.is_some() {
            Role::Entry
        } else if plain_helper(key, &entry) {
            Role::Helper
        } else {
            Role::Other
        }
    };
    let plan = lift::plan(
        &functions,
        &droppable,
        &helpers,
        role,
        &exported,
        &referenced,
        policy,
        summaries,
    );
    for (index, (result, at)) in pending.into_iter().enumerate() {
        if plan.keep.contains(&index) {
            push(report, result, at);
        }
    }
    let mut locations = Vec::new();
    for row in &plan.rows {
        let helper = &helpers[row.sink];
        let at = report_location(input, &helper.sink.site)?;
        let (&entry, _) = input
            .functions
            .get_key_value(&row.entry)
            .ok_or(compile::Error::InvalidCoordinate)?;
        let scope = scope(scopes, input, entry, policy, model, inputs, summaries)?;
        let result = scope.lifted(row, &helper.sink)?;
        locations.push((result, at));
    }
    for (result, at) in locations {
        push(report, result, at);
    }
    Ok(())
}

fn report_location(input: &BindingInput<'_>, site: &SiteKey) -> Result<Location, compile::Error> {
    let key = site.function();
    let func = input
        .functions
        .get(key)
        .ok_or(compile::Error::InvalidCoordinate)?;
    let source = func
        .sites
        .get(site)
        .ok_or(compile::Error::InvalidCoordinate)?;
    coord(key.repo_path(), *source)
}

impl Scope<'_> {
    /// One lifted row of this entry. A row that cannot be decided is
    /// Unknown with the entry's causes, the budget, or the lifting cause.
    fn lifted(&self, row: &lift::Row, helper: &Sink) -> Result<Evaluation, compile::Error> {
        let site = helper.site.clone().with_chain(row.chain.clone());
        let resource = |lifted: &compile::Lifted| Resource::Argument {
            index: lifted.index,
            field: lifted.field.clone(),
        };
        if let (Some(function), Some(principal), Ok(lifted), false, true) = (
            self.function,
            &self.entry.principal,
            &row.outcome,
            row.budget_exceeded,
            self.entry.causes.is_empty(),
        ) {
            let sink = Sink {
                at: row.call,
                site,
                action: helper.action.clone(),
                principal: principal.clone(),
                resource: resource(lifted),
                opaque_sql: helper.opaque_sql,
            };
            return compile::check_lifted(
                function,
                self.policy,
                &sink,
                &compile::LiftedCall {
                    call_site: &row.call_site,
                    lifted,
                    strict: &row.strict,
                    whole: matches!(helper.resource, Resource::Argument { field: None, .. }),
                },
                &self.points,
                self.inputs,
                compile::IndexedCall {
                    loader_spreads: &self.loader_spreads,
                    array: None,
                    joins_reference: false,
                    owner: None,
                },
                self.summaries,
            );
        }
        let causes = if row.budget_exceeded {
            BTreeSet::from([UnknownCause::BudgetExceeded])
        } else if !self.entry.causes.is_empty() {
            self.entry.causes.clone()
        } else {
            match &row.outcome {
                Err(cause) => BTreeSet::from([*cause]),
                Ok(_) => BTreeSet::from([UnknownCause::UnsupportedConstruct]),
            }
        };
        let binding = match &row.outcome {
            Ok(lifted) => resource(lifted).binding(),
            Err(_) => helper.resource.binding(),
        };
        let obligation = Obligation {
            slice_root: row.entry.clone(),
            site,
            stable_requirement: StableRequirement {
                pred: PredicateKind::Allowed,
                action: helper.action.clone(),
                principal_role: self
                    .entry
                    .principal
                    .as_ref()
                    .map_or_else(|| "<unbound>".into(), ToString::to_string),
                resource_binding: binding,
            },
        };
        verdict::indexed_unknown(obligation, *self.policy.version(), self.inputs, causes)
    }
}

fn push(report: &mut Report, result: Evaluation, at: Location) {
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
