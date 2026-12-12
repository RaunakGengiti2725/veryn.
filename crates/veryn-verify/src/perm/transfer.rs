//! Call classification and instruction/edge transfer. Value numbering owns
//! escape, clobber and phi-alias decisions. Site hints have no semantic role.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use veryn_core::fact::{InvalidationKind, MayEffectMask};
use veryn_core::id::SiteKey;
use veryn_core::ir::{
    BlockId, Callee, Field, FunctionIr, Instr, InstrRef, Operand, Point, Terminator,
};

use super::closure::Closure;
use super::{Argument, FactKey, Facts, State, Triggers, Unsupported};
use crate::policy::{
    ArgRole, CalleePattern, Guard, GuardKind, Loader, NonGuard, Policy, PolicyRule, SqlSink,
    StatementKind,
};
use crate::vn::{self, CallEffect, InstrValues, ValueId, ValueKey, ValueNumbering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallClass<'a> {
    Guard(&'a Guard),
    Loader(&'a Loader),
    Sink(&'a SqlSink),
    NonGuard(&'a NonGuard),
    Opaque,
}

impl CallClass<'_> {
    fn needs_context(self) -> bool {
        match self {
            Self::Guard(rule) => rule.unsupported_cause().is_some(),
            Self::Loader(rule) => rule.unsupported_cause().is_some(),
            Self::Sink(rule) => rule.unsupported_cause().is_some(),
            Self::NonGuard(rule) => rule.unsupported_cause().is_some(),
            Self::Opaque => false,
        }
    }

    fn effect(self) -> CallEffect {
        match self {
            // Conditional rules cannot justify a no-effect exemption.
            class if class.needs_context() => CallEffect::Opaque,
            // No arguments-only mutation class in VN. A non-pure non-guard
            // conservatively clobbers escaped values too.
            Self::NonGuard(rule) if !rule.pure => CallEffect::Opaque,
            Self::Opaque => CallEffect::Opaque,
            _ => CallEffect::NoEffect,
        }
    }

    fn mask(self) -> MayEffectMask {
        let mut mask = match self {
            Self::Guard(_) => MayEffectMask::GUARD_CALL,
            Self::Loader(_) => MayEffectMask::DB_READ,
            Self::Sink(sink) => sink
                .tables
                .values()
                .flat_map(|table| table.action_for.keys())
                .fold(MayEffectMask::default(), |bits, kind| {
                    bits | match kind {
                        StatementKind::Select => MayEffectMask::DB_READ,
                        StatementKind::Insert | StatementKind::Update | StatementKind::Delete => {
                            MayEffectMask::DB_WRITE
                        }
                    }
                }),
            Self::NonGuard(_) | Self::Opaque => MayEffectMask::default(),
        };
        if self.effect() == CallEffect::Opaque {
            mask = mask | MayEffectMask::OPAQUE_CALL;
        }
        mask
    }
}

/// Only an exact import binding and member path can select a policy rule.
pub struct CallModel<'a>(BTreeMap<Callee, CallClass<'a>>);

impl<'a> CallModel<'a> {
    pub fn new(policy: &'a Policy) -> Self {
        let mut rules = BTreeMap::new();
        let mut add = |pattern: &CalleePattern, class| {
            let callee = Callee::Import {
                specifier: pattern.import.clone(),
                imported_name: pattern.name.clone(),
                member_path: pattern.method.iter().map(Field::new).collect(),
            };
            rules.insert(callee, class);
        };
        for guard in policy.guards() {
            add(&guard.callee, CallClass::Guard(guard));
        }
        for loader in policy.loaders() {
            add(&loader.callee, CallClass::Loader(loader));
        }
        for sink in policy.sinks() {
            add(&sink.callee, CallClass::Sink(sink));
        }
        for rule in policy.non_guards() {
            add(&rule.callee, CallClass::NonGuard(rule));
        }
        Self(rules)
    }

    pub fn classify(&self, callee: &Callee) -> CallClass<'a> {
        self.0.get(callee).copied().unwrap_or(CallClass::Opaque)
    }

    /// An independent summary over reachable calls. A SQL rule can describe
    /// multiple possible operations; no statement parsing is needed here.
    pub(super) fn effects(&self, function: &FunctionIr, cfg: &vn::Cfg) -> MayEffectMask {
        cfg.rpo()
            .iter()
            .flat_map(|id| function.blocks()[id.index()].instrs())
            .fold(MayEffectMask::default(), |mask, instr| {
                let Instr::Call { callee, .. } = instr else {
                    return mask;
                };
                mask | self.classify(callee).mask()
            })
    }
}

impl vn::CallModel for CallModel<'_> {
    fn effect(&self, callee: &Callee, _: &SiteKey) -> CallEffect {
        self.classify(callee).effect()
    }
}

/// Resolve an operand at its use, including copies of guard results.
pub fn value_at(vn: &ValueNumbering, at: Point, operand: &Operand) -> Option<ValueId> {
    match operand {
        Operand::Local(local) => vn.read(at, *local),
        Operand::Const(value) => vn.lookup(&ValueKey::Const(value.clone())),
        Operand::This => vn.lookup(&ValueKey::This),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum When {
    Await,
    AwaitThenBranch,
    Truthy,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Flow {
    pub state: Arc<State>,
    /// Delayed proofs must also survive any intervening invalidations.
    pub pending: BTreeMap<(ValueId, When), Facts>,
    /// Only projections supplied by VN and still current on every path.
    pub projections: BTreeMap<(ValueId, Field), ValueId>,
}

impl Flow {
    /// A settled promise can be awaited along more than one path. Keep the
    /// delayed derivation until a matching mutation invalidates it. For an
    /// await-sensitive predicate, a second await is itself such an event.
    fn awaited(&mut self, promise: ValueId, when: When) -> Option<Facts> {
        let generated = self.pending.get(&(promise, when))?.clone();
        if generated.values().any(|origins| {
            origins
                .values()
                .any(|triggers| triggers.contains(&InvalidationKind::Await))
        }) {
            // All conclusions of this one guard inherit its triggers.
            self.pending.remove(&(promise, when));
        }
        Some(generated)
    }

    fn establish(&mut self, generated: Facts) {
        let state = Arc::make_mut(&mut self.state);
        for (fact, origins) in generated {
            state.facts.entry(fact).or_default().extend(origins);
        }
    }

    fn bind(
        &self,
        vn: &ValueNumbering,
        at: InstrRef,
        args: &[Operand],
        ret: ValueId,
        role: &ArgRole,
    ) -> Option<Argument> {
        let value = match role {
            ArgRole::Ret => ret,
            ArgRole::Arg { index, field } => {
                let base = value_at(vn, Point::Instr(at), args.get(*index as usize)?)?;
                match field {
                    Some(field) => *self.projections.get(&(base, Field::new(field)))?,
                    None => base,
                }
            }
        };
        Some(Argument::Value(value))
    }
}

/// Check value dependencies of projections. VN has already expanded each
/// write to all affected bases. A projection depends only on its own field
/// of the base, including when that projection is nested or feeds a phi.
fn affected(
    vn: &ValueNumbering,
    events: &InstrValues,
    value: ValueId,
    trigger: &InvalidationKind,
) -> bool {
    let matches_field = |field: &Field| {
        matches!(trigger, InvalidationKind::FieldWrite(name)
            if name.as_deref().is_none_or(|name| name == field.as_str()))
    };
    if events
        .field_writes
        .iter()
        .any(|(base, field)| *base == value && matches_field(field))
    {
        return true;
    }
    let mut seen = BTreeSet::new();
    let mut pending = vec![value];
    while let Some(next) = pending.pop() {
        if !seen.insert(next) {
            continue;
        }
        if *trigger == InvalidationKind::AliasMutation && events.clobbered.contains(&next) {
            return true;
        }
        match vn.value_key(next) {
            Some(ValueKey::Proj { base, field, .. }) => {
                if matches_field(field) && events.field_writes.contains(&(*base, field.clone())) {
                    return true;
                }
                pending.push(*base);
            }
            Some(ValueKey::Phi(block, local)) => {
                if let Some(phi) = vn
                    .block(*block)
                    .and_then(|b| b.phis.iter().find(|phi| phi.local == *local))
                {
                    pending.extend(phi.inputs.iter().map(|input| input.value));
                }
            }
            _ => {}
        }
    }
    false
}

fn killed(vn: &ValueNumbering, events: &InstrValues, fact: &FactKey, triggers: &Triggers) -> bool {
    triggers.iter().any(|trigger| match trigger {
        InvalidationKind::Reassign => false,
        InvalidationKind::Await => events.suspends,
        InvalidationKind::AliasMutation if events.clobbered.is_empty() => false,
        InvalidationKind::FieldWrite(_) if events.field_writes.is_empty() => false,
        _ => fact
            .args
            .iter()
            .any(|arg| matches!(arg, Argument::Value(id) if affected(vn, events, *id, trigger))),
    })
}

fn kill(flow: &mut Flow, vn: &ValueNumbering, events: &InstrValues) {
    if !events.suspends && events.clobbered.is_empty() && events.field_writes.is_empty() {
        return;
    }
    let remove = |facts: &mut Facts| {
        facts.retain(|fact, origins| {
            origins.retain(|_, triggers| !killed(vn, events, fact, triggers));
            !origins.is_empty()
        });
    };
    remove(&mut Arc::make_mut(&mut flow.state).facts);
    for ((_, when), facts) in &mut flow.pending {
        // A promise's fact has no suspension lifetime until it is awaited.
        if !events.suspends || *when == When::Truthy {
            remove(facts);
        }
    }
    flow.projections
        .retain(|key, _| !events.clobbered.contains(&key.0) && !events.field_writes.contains(key));
}

pub(super) struct Transfer<'a> {
    pub vn: &'a ValueNumbering,
    pub calls: CallModel<'a>,
    pub closure: Closure<'a>,
}

impl Transfer<'_> {
    pub fn step(&self, flow: &mut Flow, at: InstrRef, instr: &Instr) {
        let Some(events) = self.vn.instr(at) else {
            return;
        };
        if let Instr::Call { callee, site, .. } = instr
            && self.calls.classify(callee).needs_context()
        {
            let state = Arc::make_mut(&mut flow.state);
            state
                .unsupported
                .insert(Unsupported::ConditionalCall { site: site.clone() });
            for (fact, origins) in &state.facts {
                if origins
                    .values()
                    .any(|triggers| killed(self.vn, events, fact, triggers))
                {
                    state.unsupported.insert(Unsupported::Context {
                        site: site.clone(),
                        fact: fact.clone(),
                    });
                }
            }
        }
        kill(flow, self.vn, events);
        let Some(dst) = events.def else { return };
        match instr {
            Instr::FieldRead { field, obj, .. } => {
                if let Some(base) = value_at(self.vn, Point::Instr(at), obj) {
                    flow.projections.insert((base, field.clone()), dst);
                }
            }
            Instr::Call {
                callee, args, site, ..
            } => {
                let CallClass::Guard(guard) = self.calls.classify(callee) else {
                    return;
                };
                let mut bound = Vec::new();
                for role in &guard.establishes.args {
                    let Some(arg) = flow.bind(self.vn, at, args, dst, role) else {
                        Arc::make_mut(&mut flow.state)
                            .unsupported
                            .insert(Unsupported::Unbound {
                                site: site.clone(),
                                role: role.clone(),
                            });
                        return;
                    };
                    bound.push(arg);
                }
                let mut generated = self.closure.generate(guard, site, bound);
                // Record possible dependencies at the call. A later phi can
                // lose the exact promise/boolean without ruling out its use.
                if !generated.unsupported.is_empty() {
                    Arc::make_mut(&mut flow.state)
                        .unsupported
                        .append(&mut generated.unsupported);
                }
                let generated = generated.facts;
                let when = match guard.kind {
                    GuardKind::Throws | GuardKind::ReturnsChecked => {
                        return flow.establish(generated);
                    }
                    GuardKind::AsyncThrows => When::Await,
                    GuardKind::AsyncReturnsBool => When::AwaitThenBranch,
                    GuardKind::ReturnsBool => When::Truthy,
                };
                flow.pending.insert((dst, when), generated);
            }
            Instr::Await { src, .. } => {
                let Some(promise) = value_at(self.vn, Point::Instr(at), src) else {
                    return;
                };
                if let Some(generated) = flow.awaited(promise, When::Await) {
                    flow.establish(generated);
                }
                if let Some(generated) = flow.awaited(promise, When::AwaitThenBranch) {
                    flow.pending.insert((dst, When::Truthy), generated);
                }
            }
            _ => {}
        }
    }

    pub fn edges(&self, block: BlockId, term: &Terminator, flow: Flow) -> Vec<(BlockId, Flow)> {
        match term {
            Terminator::Goto(target) => vec![(*target, flow)],
            Terminator::Branch { cond, then_, else_ } => {
                let mut truthy = flow.clone();
                if let Some(id) = value_at(self.vn, Point::Terminator(block), cond)
                    && let Some(generated) = flow.pending.get(&(id, When::Truthy))
                {
                    truthy.establish(generated.clone());
                }
                // Preserve both edges even when they have the same destination.
                vec![(*then_, truthy), (*else_, flow)]
            }
            Terminator::Return(_) | Terminator::Throw(_) | Terminator::Unknown(_) => Vec::new(),
        }
    }
}
