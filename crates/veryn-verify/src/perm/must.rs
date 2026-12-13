//! Forward MUST fixed point. Missing incoming edges are unreachable (the
//! identity for intersection). A single reachable edge keeps all derivations.
//! At a real join only facts on every edge survive, each with one conservative
//! derivation that any incoming invalidation can kill.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use veryn_core::evidence::UnknownCause;
use veryn_core::fact::MayEffectMask;
use veryn_core::ir::{BlockId, Field, FunctionIr, InstrRef, Point, Terminator};

use super::closure::Closure;
use super::compile::{LoaderSpreads, Resource};
use super::loader::Loaders;
use super::transfer::{CallModel, Flow, Projections, Transfer};
use super::{Facts, OriginKey, State, Triggers};
use crate::budget::Budget;
use crate::policy::{EntryTarget, ParamRole, Policy};
use crate::vn::{self, ValueNumbering};

/// A converged result. Value IDs in facts belong to this numbering.
#[derive(Clone, Debug)]
pub struct Analysis {
    pub values: ValueNumbering,
    pub effects: MayEffectMask,
    before: BTreeMap<Point, Arc<State>>,
    /// Current projection bindings at calls, for the shared guard and sink roles.
    pub(super) projections: BTreeMap<InstrRef, Projections>,
    pub(super) loaders: Loaders,
}

impl Analysis {
    /// State immediately before the instruction or terminator. Unreachable
    /// points have no state, distinct from a reachable point with no proofs.
    /// A completion terminator shows only effects common to both outcomes.
    pub fn before(&self, point: Point) -> Option<&State> {
        self.before.get(&point).map(Arc::as_ref)
    }
}

fn meet(left: &mut Facts, right: &Facts) {
    left.retain(|fact, origins| {
        let Some(other) = right.get(fact) else {
            return false;
        };
        let mut sites = BTreeSet::new();
        let mut triggers = Triggers::new();
        for (origin, incoming) in origins.iter().chain(other) {
            match origin {
                OriginKey::Guard(site) | OriginKey::Loader(site) => {
                    sites.insert(site.clone());
                }
                OriginKey::Join(joined) => sites.extend(joined.iter().cloned()),
            }
            triggers.extend(incoming.iter().cloned());
        }
        *origins = BTreeMap::from([(OriginKey::Join(sites), triggers)]);
        true
    });
}

fn intersect(mut left: Flow, right: &Flow) -> Flow {
    let state = Arc::make_mut(&mut left.state);
    state
        .unsupported
        .extend(right.state.unsupported.iter().cloned());
    meet(&mut state.facts, &right.state.facts);
    left.loaders.retain(|id| right.loaders.contains(id));
    left.pending.retain(|key, pending| {
        let Some(other) = right.pending.get(key) else {
            return false;
        };
        meet(pending, other);
        true
    });
    left.projections
        .retain(|key, value| right.projections.get(key) == Some(value));
    left
}

fn entry_flow(values: &mut ValueNumbering, policy: &Policy, extra: Option<&ParamRole>) -> Flow {
    let mut entry = Flow::default();
    let principals = policy
        .entrypoints()
        .iter()
        .filter_map(|rule| {
            // A supplied principal has already been selected by the caller.
            if extra.is_some() {
                return None;
            }
            let (EntryTarget::Export(name) | EntryTarget::Symbol(name)) = &rule.target;
            if &rule.file != values.key().repo_path() || name != values.key().qualified_symbol() {
                return None;
            }
            Some(&rule.principal)
        })
        .collect::<Vec<_>>();
    for principal in principals.into_iter().chain(extra) {
        if let Some(field) = principal.field.as_ref().map(Field::new)
            && let Some(base) = values.param(principal.index)
            && let Some(value) = values.entry_proj(principal.index, &field)
        {
            entry.projections.insert((base, field), value);
        }
    }
    entry
}

/// Run value numbering with policy-classified calls and solve the reachable
/// CFG in reverse postorder. Both limits fail closed, with no partial facts.
pub fn analyze(
    function: &FunctionIr,
    policy: &Policy,
    budget: Budget,
) -> Result<Analysis, UnknownCause> {
    super::compile::supported_control(function)?;
    with_principal(function, policy, budget, None, None, None, None)
}

pub(super) fn with_principal(
    function: &FunctionIr,
    policy: &Policy,
    mut budget: Budget,
    principal: Option<&ParamRole>,
    projection: Option<vn::Projection>,
    resource: Option<&Resource>,
    spreads: Option<&LoaderSpreads<'_>>,
) -> Result<Analysis, UnknownCause> {
    let calls = CallModel::new(policy);
    let point = projection.as_ref().map(|query| query.at);
    let (mut values, observed) =
        vn::number_with_projection(function, &calls, vn::Limits::default(), projection)
            .map_err(|vn::VnError::BudgetExceeded { .. }| UnknownCause::BudgetExceeded)?;
    let entry = entry_flow(&mut values, policy, principal);
    let loaders = Loaders::new(function, policy, &calls, &mut values, resource, spreads);
    let mut projections = BTreeMap::new();
    let cfg = values.cfg();
    let transfer = Transfer {
        vn: &values,
        calls,
        closure: Closure::new(policy),
    };
    let mut exits: Vec<Vec<(BlockId, Flow)>> = vec![Vec::new(); function.blocks().len()];
    let mut before = BTreeMap::new();
    let mut work = BTreeSet::from([0]);
    while let Some(position) = work.pop_first() {
        let block = cfg.rpo()[position];
        let body = &function.blocks()[block.index()];
        budget.charge(body.instrs().len() + 1)?;
        let mut incoming = (block == function.entry())
            .then_some(&entry)
            .into_iter()
            .chain(
                cfg.preds(block)
                    .iter()
                    .flat_map(|pred| &exits[pred.index()])
                    .filter_map(|(target, flow)| (*target == block).then_some(flow)),
            );
        let Some(first) = incoming.next() else {
            continue;
        };
        let mut flow = incoming.fold(first.clone(), intersect);
        let mut failures = Vec::new();
        let mut completion_failure = None;
        for (index, instr) in body.instrs().iter().enumerate() {
            // The IR builder bounds the instruction count by u32::MAX.
            let at = InstrRef {
                block,
                index: index as u32,
            };
            before.insert(Point::Instr(at), flow.state.clone());
            if matches!(instr, veryn_core::ir::Instr::Call { .. }) {
                projections.insert(at, flow.projections.clone());
            }
            let split = body.completes(index);
            // A failed field write stores nothing: its handler sees the
            // flow before the write's kills and loader invalidation.
            let unstored = (split && matches!(instr, veryn_core::ir::Instr::FieldWrite { .. }))
                .then(|| flow.clone());
            transfer.effects(&mut flow, at, instr, split);
            loaders.invalidate(&mut flow, &values, at);
            if split && let Terminator::Region { unwind, .. } = body.terminator() {
                let failed = unstored.clone().unwrap_or_else(|| flow.clone());
                failures.push((*unwind, transfer.failure(failed, at, instr)));
            }
            if let (Some(failed), Terminator::Completion { .. }) = (unstored, body.terminator()) {
                completion_failure = Some(transfer.failure(failed, at, instr));
            }
            if !split || matches!(body.terminator(), Terminator::Region { .. }) {
                transfer.success(&mut flow, &loaders, at, instr);
            }
        }
        before.insert(Point::Terminator(block), flow.state.clone());
        let mut edges = transfer.edges(block, body, &loaders, flow);
        if let (Some(failed), Terminator::Completion { .. }) =
            (completion_failure, body.terminator())
        {
            // `edges` orders the normal edge before the unwind edge.
            edges[1].1 = failed;
        }
        edges.extend(failures);
        if exits[block.index()] != edges {
            for (target, _) in &edges {
                if let Some(next) = cfg.position(*target) {
                    work.insert(next as usize);
                }
            }
            exits[block.index()] = edges;
        }
    }
    // This observation belongs to the sink only. Never lend an implicit
    // field read to another guard or use it to revive a stale saved key.
    if let (Some(at), Some(id)) = (point, observed)
        && let Some(vn::ValueKey::Proj { base, field, .. }) = values.value_key(id)
    {
        projections
            .entry(at)
            .or_default()
            .insert((*base, field.clone()), id);
    }
    let effects = transfer.calls.effects(function, cfg);
    Ok(Analysis {
        values,
        before,
        effects,
        projections,
        loaders,
    })
}
