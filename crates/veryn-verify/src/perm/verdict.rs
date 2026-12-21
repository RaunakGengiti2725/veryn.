//! Precedence and evidence for a single permission check. A possible
//! dependency must concern this requirement before it can override a proof.

use std::collections::{BTreeMap, BTreeSet};

use veryn_core::evidence::{
    AssumptionId, CheckerId, CoverageStatus, EvidenceBody, EvidenceClass, EvidenceItem, FactOrigin,
    NearMiss, PathWitness, UnknownCause, WitnessStep,
};
use veryn_core::id::{ContentDigest, ObligationId, SiteKey};
use veryn_core::ir::{Instr, InstrRef, Point};
use veryn_core::task::{EvidenceLedger, Obligation, Requirement, VerificationTask};

use super::closure::Closure;
use super::compile::{Context, Error, Evaluation, Goal};
use super::transfer::{CallClass, CallModel, Flow};
use super::{Argument, OriginKey, State, Unsupported, dm, must};
use crate::budget::Limits;
use crate::policy::{Guard, PolicyRule};
use crate::vn::{ValueKey, ValueNumbering};

/// Used for both the active checker inventory and its evidence records.
pub(crate) fn checker_id() -> Result<CheckerId, Error> {
    CheckerId::new("perm-dataflow", 0).map_err(Error::from)
}

fn body(cx: &Context<'_>, class: EvidenceClass) -> Result<EvidenceBody, Error> {
    evidence(cx.sink.obligation(cx.function).id(), cx.inputs, class)
}

fn evidence(
    obligation: ObligationId,
    inputs_digest: ContentDigest,
    class: EvidenceClass,
) -> Result<EvidenceBody, Error> {
    let proof = class == EvidenceClass::EstablishedUnderModel;
    Ok(EvidenceBody {
        obligation,
        class,
        checker: checker_id()?,
        inputs_digest,
        assumptions: if proof {
            AssumptionId::GUARD_PROOF.iter().copied().collect()
        } else {
            BTreeSet::new()
        },
        assumption_checks: BTreeMap::new(),
        bounds: None,
        witness_extent: None,
        witness_trace: None,
        coverage: if proof {
            CoverageStatus::Complete
        } else {
            CoverageStatus::None
        },
        fact_origins: BTreeSet::new(),
        path_witness: None,
        near_misses: BTreeSet::new(),
        unknown_causes: BTreeSet::new(),
    })
}

fn finish(
    cx: &Context<'_>,
    bound: Option<(&must::Analysis, &Goal<'_>)>,
    item: EvidenceBody,
    must_proved: bool,
    dm: Option<dm::Outcome>,
) -> Result<Evaluation, Error> {
    let obligation = cx.sink.obligation(cx.function);
    let task = assemble(
        obligation,
        cx.requirement(bound),
        *cx.policy.version(),
        item,
    )?;
    Ok(Evaluation {
        task,
        must_proved,
        dm,
    })
}

fn assemble(
    obligation: Obligation,
    requirement: Requirement,
    policy_version: ContentDigest,
    item: EvidenceBody,
) -> Result<VerificationTask, Error> {
    let id = obligation.id();
    let inputs = item.inputs_digest;
    let mut ledger = EvidenceLedger::new(id);
    ledger.record(EvidenceItem::new(item)?)?;
    Ok(VerificationTask {
        id,
        obligation,
        requirement,
        policy_version,
        state: ledger.aggregate(&inputs).state,
        ledger,
    })
}

/// A real indexed site can survive failure to lower the function or the
/// instruction. Give it the same identity and ledger as an emitted call.
pub(crate) fn indexed_unknown(
    obligation: Obligation,
    policy_version: ContentDigest,
    inputs: ContentDigest,
    causes: BTreeSet<UnknownCause>,
) -> Result<Evaluation, Error> {
    let mut item = evidence(obligation.id(), inputs, EvidenceClass::Unknown)?;
    item.unknown_causes = causes;
    let requirement = Requirement {
        pred: obligation.stable_requirement.pred.clone(),
        action: obligation.stable_requirement.action.clone(),
        principal: None,
        resource: None,
        candidates: BTreeSet::new(),
    };
    let task = assemble(obligation, requirement, policy_version, item)?;
    Ok(Evaluation {
        task,
        must_proved: false,
        dm: None,
    })
}

/// A read of a table the policy declares `reference`. It is proven only under
/// the declared-reference assumption: no guard is involved, so it carries no
/// fact origins, no path witness and none of the guard-proof assumptions.
pub(crate) fn declared_reference(
    obligation: Obligation,
    policy_version: ContentDigest,
    inputs: ContentDigest,
) -> Result<Evaluation, Error> {
    let mut item = evidence(
        obligation.id(),
        inputs,
        EvidenceClass::EstablishedUnderModel,
    )?;
    item.assumptions = BTreeSet::from([AssumptionId::DeclaredReferenceTable]);
    let requirement = Requirement {
        pred: obligation.stable_requirement.pred.clone(),
        action: obligation.stable_requirement.action.clone(),
        principal: Some(obligation.stable_requirement.principal_role.clone()),
        resource: Some(obligation.stable_requirement.resource_binding.clone()),
        candidates: BTreeSet::new(),
    };
    let task = assemble(obligation, requirement, policy_version, item)?;
    Ok(Evaluation {
        task,
        must_proved: false,
        dm: None,
    })
}

/// A read limited to rows whose declared owner is the caller. No guard is involved, so
/// the item is built anew, without fact origins, path witness or near misses.
pub(super) fn owned_rows(
    cx: &Context<'_>,
    analysis: &must::Analysis,
    goal: &Goal<'_>,
) -> Result<Evaluation, Error> {
    let mut item = body(cx, EvidenceClass::EstablishedUnderModel)?;
    item.assumptions = BTreeSet::from(AssumptionId::OWNER_PROOF);
    finish(cx, Some((analysis, goal)), item, false, None)
}

pub(super) fn unknown(
    cx: &Context<'_>,
    causes: impl IntoIterator<Item = UnknownCause>,
) -> Result<Evaluation, Error> {
    let mut item = body(cx, EvidenceClass::Unknown)?;
    item.unknown_causes.extend(causes);
    finish(cx, None, item, false, None)
}

struct Calls<'a> {
    model: CallModel<'a>,
    sites: BTreeMap<&'a SiteKey, (InstrRef, &'a Instr)>,
}

impl<'a> Calls<'a> {
    fn new(cx: &Context<'a>) -> Result<Self, Error> {
        let mut sites = BTreeMap::new();
        for block in cx.function.block_ids() {
            for (i, instr) in cx.function.blocks()[block.index()]
                .instrs()
                .iter()
                .enumerate()
            {
                if let Instr::Call { site, .. } = instr
                    && sites
                        .insert(
                            site,
                            (
                                InstrRef {
                                    block,
                                    index: i as u32,
                                },
                                instr,
                            ),
                        )
                        .is_some()
                {
                    return Err(Error::InvalidOrigin);
                }
            }
        }
        Ok(Self {
            model: CallModel::with_summaries(cx.policy, cx.summaries),
            sites,
        })
    }

    fn guard(
        &self,
        analysis: &must::Analysis,
        site: &SiteKey,
    ) -> Result<(&'a Guard, Vec<Option<Argument>>), Error> {
        let &(at, Instr::Call { callee, args, .. }) =
            self.sites.get(site).ok_or(Error::InvalidOrigin)?
        else {
            return Err(Error::InvalidOrigin);
        };
        let CallClass::Guard(guard) = self.model.classify(callee) else {
            return Err(Error::InvalidOrigin);
        };
        let vn = &analysis.values;
        let ret = vn
            .instr(at)
            .and_then(|v| v.def)
            .ok_or(Error::InvalidOrigin)?;
        let flow = Flow {
            projections: analysis.projections.get(&at).cloned().unwrap_or_default(),
            ..Flow::default()
        };
        let args = guard
            .establishes
            .args
            .iter()
            .map(|role| flow.bind(vn, at, args, ret, role))
            .collect();
        Ok((guard, args))
    }

    fn origin(
        &self,
        cx: &Context<'_>,
        analysis: &must::Analysis,
        site: &SiteKey,
    ) -> Result<FactOrigin, Error> {
        let &(at, instr) = self.sites.get(site).ok_or(Error::InvalidOrigin)?;
        if let Instr::Call { callee, .. } = instr
            && let CallClass::Summary(summary) = self.model.classify(callee)
        {
            // A helper's facts are named by the helper; its own guard
            // sites belong to another function.
            return Ok(FactOrigin {
                site: site.clone(),
                at: cx.location(Point::Instr(at))?,
                fact: format!("{}(..)", summary.key.qualified_symbol()),
            });
        }
        let (guard, args) = self.guard(analysis, site)?;
        let labels = args
            .into_iter()
            .map(|arg| match arg {
                Some(Argument::Value(id)) => Ok(analysis.values.label(id)),
                _ => Err(Error::InvalidOrigin),
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(FactOrigin {
            site: site.clone(),
            at: cx.location(Point::Instr(at))?,
            fact: format!("{}({})", guard.establishes.pred, labels.join(",")),
        })
    }
}

fn sites(origin: &OriginKey) -> impl Iterator<Item = &SiteKey> {
    let (guard, joined) = match origin {
        OriginKey::Guard(site) | OriginKey::Loader(site) => (Some(site), None),
        OriginKey::Join(all) => (None, Some(all)),
    };
    guard.into_iter().chain(joined.into_iter().flatten())
}

/// Closure only copies argument values and introduces constants. A
/// repeated variable can gain a match after selection only when two
/// distinct guard arguments share a possible input.
fn can_unify(vn: &ValueNumbering, args: &[Option<Argument>]) -> bool {
    let mut owner = BTreeMap::new();
    for arg in args {
        let Some(Argument::Value(root)) = arg else {
            continue;
        };
        let mut stack = vec![*root];
        while let Some(value) = stack.pop() {
            if let Some(previous) = owner.insert(value, *root) {
                if previous != *root {
                    return true;
                }
                continue;
            }
            if let Some(ValueKey::Phi(block, _)) = vn.value_key(value)
                && let Some(phi) = vn
                    .block(*block)
                    .and_then(|b| b.phis.iter().find(|p| p.value == value))
            {
                stack.extend(phi.inputs.iter().map(|i| i.value));
            }
        }
    }
    false
}

fn predicate_named(predicate: &veryn_core::fact::PredicateKind, name: &str) -> bool {
    use veryn_core::fact::PredicateKind;
    match predicate {
        PredicateKind::Custom(custom) => custom == name,
        other => format!("{other:?}") == name,
    }
}

/// MUST may have no unsupported marker when only one incoming edge
/// satisfies a repeated-variable premise. Only DM decides relevance.
fn needs_selection(
    cx: &Context<'_>,
    analysis: &must::Analysis,
    calls: &Calls<'_>,
) -> Result<bool, Error> {
    if !cx
        .policy
        .implications()
        .iter()
        .any(|r| r.unsupported_cause().is_some())
        && !cx
            .policy
            .predicates()
            .values()
            .any(|p| p.unsupported_cause().is_some())
    {
        return Ok(false);
    }
    let sources = Closure::new(cx.policy).conditional_sources();
    if sources.is_empty() {
        return Ok(false);
    }
    let sink = cx.sink.at;
    let relevant = dm::ancestors(&analysis.values, sink.block);
    for (site, (at, instr)) in &calls.sites {
        if !relevant.contains(&at.block) {
            continue;
        }
        let block = &cx.function.blocks()[at.block.index()];
        if (at.block != sink.block || at.index >= sink.index)
            && at.index as usize >= dm::relevant_end(block, &relevant)
        {
            continue;
        }
        // A helper that may establish a conditional source needs the same
        // path selection as the guard inside it.
        if let Instr::Call { callee, .. } = instr
            && let CallClass::Summary(summary) = calls.model.classify(callee)
            && (summary.is_unknown()
                || summary
                    .may_establish
                    .iter()
                    .map(|template| &template.predicate)
                    .chain(
                        summary
                            .establishes_on_normal_exit
                            .keys()
                            .map(|t| &t.predicate),
                    )
                    .any(|predicate| {
                        sources
                            .iter()
                            .any(|source| predicate_named(predicate, source))
                    }))
        {
            return Ok(true);
        }
        if let Instr::Call { callee, .. } = instr
            && let CallClass::Guard(guard) = calls.model.classify(callee)
            && sources.contains(guard.establishes.pred.as_str())
        {
            let (_, args) = calls.guard(analysis, site)?;
            if can_unify(&analysis.values, &args) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Only precompute bindings. The selected inputs and the edge on which
/// a delayed result is used are known to the path solver.
fn omissions<'a>(
    cx: &Context<'_>,
    analysis: &must::Analysis,
    state: &State,
    calls: &Calls<'a>,
) -> Result<dm::Omissions<'a>, Error> {
    let mut unbound = dm::Omissions::default();
    let closure = Closure::new(cx.policy);
    for issue in &state.unsupported {
        if let Unsupported::Unbound { site, .. } = issue {
            let (guard, args) = calls.guard(analysis, site)?;
            if closure.may_establish(guard, &args, "Equal", vec![None, None]) {
                unbound.equalities.insert(site.clone());
            }
            unbound.bindings.insert(site.clone(), (guard, args));
        }
    }
    Ok(unbound)
}

fn witness(
    cx: &Context<'_>,
    analysis: &must::Analysis,
    goal: &Goal<'_>,
    path: &[dm::Segment],
    misses: &BTreeSet<crate::vn::ValueId>,
) -> Result<PathWitness, Error> {
    let vn = &analysis.values;
    let resource = vn.label(goal.resource);
    let sink = cx.sink.at;
    let (read, mut local) = goal.read;
    let mut steps = Vec::new();
    let mut explained = false;
    for (i, segment) in path.iter().enumerate() {
        let block = segment.block;
        let mut previous = local.and_then(|l| vn.block(block)?.entry.get(l.index()).copied());
        for (n, instr) in cx.function.blocks()[block.index()]
            .instrs()
            .iter()
            .enumerate()
        {
            let at = InstrRef {
                block,
                index: n as u32,
            };
            if i + 1 == path.len() && at == sink {
                break;
            }
            if segment.kills.contains(&at) {
                let event = match instr {
                    Instr::IsNullish { .. } => "nullish test".to_owned(),
                    Instr::Await { .. } => "await".to_owned(),
                    Instr::FieldWrite { field, .. } => format!("field write to {}", field.as_str()),
                    _ => "fresh definition".to_owned(),
                };
                steps.push(WitnessStep {
                    at: cx.location(Point::Instr(at))?,
                    note: format!("{event} invalidated the permission for {resource}"),
                });
                explained = true;
            }
            // Later argument evaluation cannot reassign an element that
            // has already been captured in the literal array.
            if at == read {
                local = None;
            }
            if let Some(dm::Decision::RegionFailure(index)) = segment.decision
                && index == at.index
            {
                steps.push(WitnessStep {
                    at: cx.location(Point::Instr(at))?,
                    note: "completion unwind".to_owned(),
                });
                break;
            }
            if local.is_some() && instr.dst() == local {
                let current = vn.instr(at).and_then(|v| v.def);
                if let Some(old) = previous
                    && misses.contains(&old)
                    && current == Some(goal.resource)
                    && previous != current
                {
                    let location = cx.location(Point::Instr(at))?;
                    let note = format!(
                        "established on {}; sink resource is {resource} (reassigned at {}:{})",
                        vn.label(old),
                        location.line(),
                        location.column()
                    );
                    steps.push(WitnessStep { at: location, note });
                    explained = true;
                }
                previous = current;
            }
            // A region trace stores only its endpoint. Expand normal
            // decisions once here, in instruction order, for this witness.
            if let veryn_core::ir::Terminator::Region { marks, .. } =
                cx.function.blocks()[block.index()].terminator()
                && marks.binary_search(&at.index).is_ok()
            {
                steps.push(WitnessStep {
                    at: cx.location(Point::Instr(at))?,
                    note: "completion normal".to_owned(),
                });
            }
        }
        if let Some(decision) = segment.decision {
            let (point, note) = match decision {
                dm::Decision::RegionFailure(_) => continue,
                dm::Decision::Finally { enter, kind } => (
                    Point::Terminator(block),
                    format!("finally {} {kind}", if enter { "enter" } else { "resume" }),
                ),
                dm::Decision::Branch(branch) => {
                    (Point::Terminator(block), format!("branch {branch}"))
                }
                dm::Decision::Completion { at, normal } => (
                    Point::Instr(at),
                    if normal {
                        "completion normal"
                    } else {
                        "completion unwind"
                    }
                    .to_owned(),
                ),
            };
            steps.push(WitnessStep {
                at: cx.location(point)?,
                note,
            });
        }
    }
    if !explained {
        steps.push(WitnessStep {
            at: cx.location(Point::Instr(sink))?,
            note: format!("no derivation for {resource}"),
        });
    }
    Ok(PathWitness { steps })
}

pub(super) fn decide(
    cx: &Context<'_>,
    analysis: &must::Analysis,
    state: &State,
    goal: &Goal<'_>,
    limits: Limits,
    force: bool,
    joins_reference: bool,
) -> Result<Evaluation, Error> {
    let calls = Calls::new(cx)?;
    let proved = state.facts.keys().any(|fact| goal.matches(fact));
    let bound = Some((analysis, goal));
    // Check context and loader inputs even on a proof. Only a path on
    // which the dependency is relevant may activate it.
    let dependencies = state
        .unsupported
        .iter()
        .any(|issue| !matches!(issue, Unsupported::Unbound { .. }));
    let dm = if force || !proved || dependencies || needs_selection(cx, analysis, &calls)? {
        let unbound = omissions(cx, analysis, state, &calls)?;
        match dm::solve(cx, analysis, goal, limits, &unbound)? {
            Ok(result) => Some(result),
            Err(cause) => return unknown(cx, [cause]),
        }
    } else {
        None
    };

    // A direct guard cannot supply a missing loader argument. A clean
    // missing path elsewhere still witnesses absence unless context wins.
    let blocked = dm
        .as_ref()
        .filter(|outcome| outcome.needs_context || (proved && !outcome.loader_causes.is_empty()));
    let mut item = if let Some(outcome) = blocked {
        let mut item = body(cx, EvidenceClass::Unknown)?;
        if outcome.needs_context {
            item.unknown_causes.insert(UnknownCause::ContextUnsupported);
        }
        item.unknown_causes.extend(&outcome.loader_causes);
        item
    } else if proved {
        let mut item = body(cx, EvidenceClass::EstablishedUnderModel)?;
        if joins_reference {
            item.assumptions
                .insert(AssumptionId::DeclaredReferenceTable);
        }
        item
    } else {
        body(cx, EvidenceClass::Unknown)?
    };
    if blocked.is_none() && proved {
        for (fact, origins) in &state.facts {
            if goal.matches(fact) {
                for site in origins.keys().flat_map(sites) {
                    item.fact_origins.insert(calls.origin(cx, analysis, site)?);
                }
            }
        }
    } else if blocked.is_none()
        && let Some(outcome) = &dm
    {
        if let Some(path) = &outcome.missing {
            item.class = EvidenceClass::StaticCandidate;
            let mut misses = BTreeSet::new();
            for (fact, origins) in &state.facts {
                if let Some(other) = goal.covered(fact)
                    && !goal.candidates.contains(&other)
                {
                    misses.insert(other);
                    for site in origins.keys().flat_map(sites) {
                        let origin = calls.origin(cx, analysis, site)?;
                        item.near_misses.insert(NearMiss {
                            at: origin.at,
                            guard: origin.site,
                            covers: analysis.values.label(other).to_owned(),
                        });
                    }
                }
            }
            item.path_witness = Some(witness(cx, analysis, goal, path, &misses)?);
        } else {
            item.unknown_causes
                .extend(outcome.taints.iter().map(|t| t.cause));
            if item.unknown_causes.is_empty() {
                item.unknown_causes.insert(if outcome.join_loss {
                    UnknownCause::JoinApproximation
                } else {
                    UnknownCause::UnsupportedConstruct
                });
            }
        }
    }
    finish(cx, bound, item, proved, dm)
}
