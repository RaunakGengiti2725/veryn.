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
use super::finally::{Finally, Frames};
use super::loader::Loaders;
use super::transfer::{CallClass, CallModel, Flow, Judge, Projections, Transfer};
use super::{Facts, OriginKey, State, Triggers};
use crate::budget::{Budget, DEFAULT_MAX_FINALLY_CONTEXTS};
use crate::interproc::{Coverage, NO_SUMMARIES, Summaries};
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
    pub(super) judge: Judge,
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

/// The principals that are read from a field of a parameter: the supplied one, or without
/// one those of the entry rules that name this function.
fn principal_roles(
    function: &FunctionIr,
    policy: &Policy,
    supplied: Option<&ParamRole>,
) -> Vec<ParamRole> {
    let key = function.key();
    let declared = policy.entrypoints().iter().filter(|rule| {
        let (EntryTarget::Export(name) | EntryTarget::Symbol(name)) = &rule.target;
        supplied.is_none() && &rule.file == key.repo_path() && name == key.qualified_symbol()
    });
    let mut roles = Vec::new();
    for role in declared.map(|rule| &rule.principal).chain(supplied) {
        if !role.fields.is_empty() && !roles.contains(role) {
            roles.push(role.clone());
        }
    }
    roles
}

/// The state at entry knows the value of each principal of `roles`. The numbering was given
/// the same list. A value that it did not see is left out and not made here: no write would
/// count as a change of it.
fn entry_flow(values: &ValueNumbering, roles: &[ParamRole]) -> Flow {
    let mut entry = Flow::default();
    for role in roles {
        if let [name] = role.fields.as_slice()
            && let Some(base) = values.param(role.index)
            && let Some(value) = values.entry_path(role)
        {
            entry.projections.insert((base, Field::new(name)), value);
        }
    }
    entry
}

/// Meet of the states of every context that reaches one point.
fn meet_states(states: BTreeMap<Frames, Arc<State>>) -> Option<Arc<State>> {
    let mut states = states.into_values();
    let first = states.next()?;
    Some(states.fold(first, |mut left, right| {
        let state = Arc::make_mut(&mut left);
        state.unsupported.extend(right.unsupported.iter().cloned());
        meet(&mut state.facts, &right.facts);
        left
    }))
}

/// Run value numbering with policy-classified calls and solve the reachable
/// CFG in reverse postorder. Both limits fail closed, with no partial facts.
/// Each block is solved once per finalizer context (perm::finally): flows
/// join only within one context, and a point's state is the meet over every
/// context that reaches it.
pub fn analyze(
    function: &FunctionIr,
    policy: &Policy,
    budget: Budget,
) -> Result<Analysis, UnknownCause> {
    with_principal(
        function,
        policy,
        budget,
        DEFAULT_MAX_FINALLY_CONTEXTS,
        None,
        &[],
        None,
        None,
        None,
        &NO_SUMMARIES,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn with_principal(
    function: &FunctionIr,
    policy: &Policy,
    mut budget: Budget,
    max_contexts: usize,
    principal: Option<&ParamRole>,
    paths: &[ParamRole],
    projection: Option<vn::Projection>,
    resource: Option<&Resource>,
    spreads: Option<&LoaderSpreads<'_>>,
    summaries: &Summaries,
) -> Result<Analysis, UnknownCause> {
    let calls = CallModel::with_summaries(policy, summaries).for_handler(principal.is_some());
    let point = projection.as_ref().map(|query| query.at);
    let roles = principal_roles(function, policy, principal);
    let mut paths = paths.to_vec();
    for role in &roles {
        if !paths.contains(role) {
            paths.push(role.clone());
        }
    }
    let (mut values, observed) =
        vn::number_with_projection(function, &calls, vn::Limits::default(), &paths, projection)
            .map_err(|vn::VnError::BudgetExceeded { .. }| UnknownCause::BudgetExceeded)?;
    let entry = entry_flow(&values, &roles);
    let loaders = Loaders::new(function, policy, &calls, &mut values, resource, spreads);
    let mut projections = BTreeMap::new();
    let cfg = values.cfg();
    let judge = Judge {
        strict: summaries.leaves_out_changed(),
        helper: principal.is_none(),
        principal: principal.map(|role| role.index),
    };
    let transfer = Transfer {
        function,
        vn: &values,
        calls,
        closure: Closure::new(policy),
        judge,
    };
    let mut finally = Finally::new(function, max_contexts);
    type Edges = Vec<(BlockId, Frames, Flow)>;
    let mut exits: BTreeMap<(BlockId, Frames), Edges> = BTreeMap::new();
    let mut before: BTreeMap<Point, BTreeMap<Frames, Arc<State>>> = BTreeMap::new();
    let mut seen: BTreeMap<InstrRef, BTreeMap<Frames, Projections>> = BTreeMap::new();
    let mut work = BTreeSet::from([(0, Frames::new())]);
    while let Some((position, frames)) = work.pop_first() {
        let block = cfg.rpo()[position];
        let body = &function.blocks()[block.index()];
        budget.charge(body.instrs().len() + 1)?;
        let mut incoming = (block == function.entry() && frames.is_empty())
            .then_some(&entry)
            .into_iter()
            .chain(
                cfg.preds(block)
                    .iter()
                    .flat_map(|pred| {
                        exits
                            .range((*pred, Frames::new())..)
                            .take_while(move |((from, _), _)| from == pred)
                            .flat_map(|(_, edges)| edges)
                    })
                    .filter_map(|(target, context, flow)| {
                        (*target == block && *context == frames).then_some(flow)
                    }),
            );
        let Some(first) = incoming.next() else {
            continue;
        };
        let mut flow = incoming.fold(first.clone(), intersect);
        let mut failures = Vec::new();
        let mut completion_failure = None;
        // A call to a recursive helper's vacuous iterate (see
        // `interproc::scc`) never returns normally: the rest of the block
        // and its normal edges are unreachable.
        let mut dead = false;
        for (index, instr) in body.instrs().iter().enumerate() {
            // The IR builder bounds the instruction count by u32::MAX.
            let at = InstrRef {
                block,
                index: index as u32,
            };
            before
                .entry(Point::Instr(at))
                .or_default()
                .insert(frames.clone(), flow.state.clone());
            if matches!(instr, veryn_core::ir::Instr::Call { .. }) {
                seen.entry(at)
                    .or_default()
                    .insert(frames.clone(), flow.projections.clone());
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
            if let veryn_core::ir::Instr::Call { callee, .. } = instr
                && let CallClass::Summary(summary) = transfer.calls.classify(callee)
                && summary.coverage == Coverage::Vacuous
            {
                dead = true;
                break;
            }
            if !split || matches!(body.terminator(), Terminator::Region { .. }) {
                transfer.success(&mut flow, &loaders, at, instr);
            }
        }
        let mut edges = if dead {
            match (completion_failure, body.terminator()) {
                // `edges` orders the normal edge before the unwind edge.
                (Some(failed), Terminator::Completion { .. }) => {
                    vec![transfer.edges(block, body, &loaders, failed).swap_remove(1)]
                }
                _ => Vec::new(),
            }
        } else {
            before
                .entry(Point::Terminator(block))
                .or_default()
                .insert(frames.clone(), flow.state.clone());
            let mut edges = transfer.edges(block, body, &loaders, flow);
            if let (Some(failed), Terminator::Completion { .. }) =
                (completion_failure, body.terminator())
            {
                edges[1].1 = failed;
            }
            edges
        };
        edges.extend(failures);
        let term = body.terminator();
        let mut correlated = Vec::with_capacity(edges.len());
        for (target, flow) in edges {
            if let Some(context) = finally.edge(&frames, term, target)? {
                correlated.push((target, context, flow));
            }
        }
        // A reachable finalizer terminator always continues somewhere.
        if correlated.is_empty()
            && matches!(
                term,
                Terminator::EnterFinally { .. } | Terminator::ExitFinally { .. }
            )
        {
            return Err(UnknownCause::UnsupportedConstruct);
        }
        let key = (block, frames);
        if exits.get(&key) != Some(&correlated) {
            for (target, context, _) in &correlated {
                if let Some(next) = cfg.position(*target) {
                    work.insert((next as usize, context.clone()));
                }
            }
            exits.insert(key, correlated);
        }
    }
    let before: BTreeMap<_, _> = before
        .into_iter()
        .filter_map(|(point, states)| Some((point, meet_states(states)?)))
        .collect();
    for (at, contexts) in seen {
        let mut contexts = contexts.into_values();
        if let Some(mut first) = contexts.next() {
            for other in contexts {
                first.retain(|key, value| other.get(key) == Some(value));
            }
            projections.insert(at, first);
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
    let effects = transfer.calls.effects(function, &values);
    Ok(Analysis {
        values,
        before,
        effects,
        projections,
        loaders,
        judge,
    })
}

#[cfg(test)]
mod tests {
    use veryn_core::fact::PredicateKind;
    use veryn_core::id::{RepoPath, SemanticKey, SiteKey, SiteKind};
    use veryn_core::ir::{Callee, FunctionBuilder, Instr, Operand};

    use super::*;

    /// How many facts about `ctx.user` are left after `event`. The function never reads
    /// `ctx.user` itself, only the guard's role and the principal name it.
    fn facts_after(event: &str, supplied: bool) -> usize {
        let key = SemanticKey::new(RepoPath::new("a.ts").unwrap(), "run", 0).unwrap();
        let mut b = FunctionBuilder::new(key.clone());
        let entry = b.entry();
        let ctx = Operand::Local(b.param("ctx"));
        let other = Operand::Local(b.param("other"));
        let dst = b.temp();
        b.push(
            entry,
            Instr::Call {
                dst,
                callee: Callee::Import {
                    specifier: "./auth".into(),
                    imported_name: "login".into(),
                    member_path: vec![],
                },
                args: vec![ctx.clone()],
                site: SiteKey::new(key, SiteKind::Guard, "login", 0),
            },
        );
        let write = |obj: &Operand, field| Instr::FieldWrite {
            obj: obj.clone(),
            field: Field::new(field),
            val: other.clone(),
        };
        match event {
            "nothing" => {}
            "own object" => {
                let dst = b.temp();
                let kind = veryn_core::ir::AllocKind::Object;
                b.push(entry, Instr::Alloc { dst, kind });
                b.push(entry, write(&Operand::Local(dst), "role"));
            }
            "the user" => {
                b.push(entry, write(&ctx, "user"));
            }
            "same parameter" => {
                b.push(entry, write(&ctx, "role"));
            }
            "other parameter" => {
                b.push(entry, write(&other, "role"));
            }
            _ => unreachable!("{event}"),
        }
        b.terminate(entry, Terminator::Return(None));
        let function = b.finish().unwrap();
        let rule = "[[entrypoint]]\nmatch = { file = \"a.ts\", export = \"run\" }\n\
                    principal = \"param:0.user\"\n";
        let policy = crate::policy::parse(&format!(
            "schema_version = 0\n{}[[guard]]\ncallee = {{ import = \"./auth\", name = \"login\" }}\n\
             kind = \"throws\"\nestablishes = {{ pred = \"Authenticated\", args = [\"arg:0.user\"] }}\n",
            if supplied { "" } else { rule }
        ))
        .unwrap();
        let role = ParamRole {
            index: 0,
            fields: vec!["user".into()],
        };
        let analysis = with_principal(
            &function,
            &policy,
            Budget::default(),
            DEFAULT_MAX_FINALLY_CONTEXTS,
            supplied.then_some(&role),
            &[],
            None,
            None,
            None,
            &NO_SUMMARIES,
        )
        .unwrap();
        let state = analysis.before(Point::Terminator(entry)).unwrap();
        let of_user =
            |fact: &&super::super::FactKey| fact.predicate == PredicateKind::Authenticated;
        state.facts.keys().filter(of_user).count()
    }

    #[test]
    fn a_write_that_may_change_an_unread_principal_ends_its_facts() {
        for supplied in [false, true] {
            for (event, left) in [
                ("nothing", 1),
                ("own object", 1),
                ("the user", 0),
                // `ctx` may be its own `ctx.user`, and `other` may be `ctx.user` too.
                ("same parameter", 0),
                ("other parameter", 0),
            ] {
                assert_eq!(facts_after(event, supplied), left, "{event}, {supplied}");
            }
        }
    }
}
