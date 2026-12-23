//! Call classification and instruction/edge transfer. Value numbering owns
//! escape, clobber and phi-alias decisions. Site hints have no semantic role.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use veryn_core::fact::{InvalidationKind, MayEffectMask};
use veryn_core::id::{SemanticKey, SiteKey};
use veryn_core::ir::{
    AllocKind, BlockId, Callee, ConstValue, Field, FunctionIr, Instr, InstrRef, Operand, Point,
    Terminator, UnsupportedReason,
};

use super::closure::Closure;
use super::loader::Loaders;
use super::{Argument, FactKey, Facts, State, Triggers, Unsupported};
use crate::interproc::{BehaviorSummary, OwnWrites, Summaries};
use crate::policy::{
    ArgRole, CalleePattern, ExplicitSink, Guard, GuardKind, Loader, NonGuard, Policy, PolicyRule,
    SqlSink, StatementKind,
};
use crate::vn::{self, CallEffect, InstrValues, ValueId, ValueKey, ValueNumbering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallClass<'a> {
    Guard(&'a Guard),
    Loader(&'a Loader),
    Sink(&'a SqlSink),
    Explicit(&'a ExplicitSink),
    NonGuard(&'a NonGuard),
    /// A helper lowered in this run, with its behavior summary.
    Summary(&'a BehaviorSummary),
    Opaque,
}

impl CallClass<'_> {
    pub(super) fn needs_context(self) -> bool {
        match self {
            Self::Guard(rule) => rule.unsupported_cause().is_some(),
            Self::Loader(rule) => rule.unsupported_cause().is_some(),
            Self::Explicit(rule) => rule.unsupported_cause().is_some(),
            Self::Sink(rule) => rule.unsupported_cause().is_some(),
            Self::NonGuard(rule) => rule.unsupported_cause().is_some(),
            Self::Summary(_) | Self::Opaque => false,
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
            Self::Summary(summary) if !summary.is_effect_free() => CallEffect::Opaque,
            Self::Summary(_)
            | Self::Guard(_)
            | Self::Loader(_)
            | Self::Sink(_)
            | Self::Explicit(_)
            | Self::NonGuard(_) => CallEffect::NoEffect,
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
            Self::Summary(summary) => summary.may_effects,
            Self::Explicit(_) | Self::NonGuard(_) | Self::Opaque => MayEffectMask::default(),
        };
        if self.effect() == CallEffect::Opaque {
            mask = mask | MayEffectMask::OPAQUE_CALL;
        }
        mask
    }
}

/// Only an exact import binding and member path can select a policy rule.
pub struct CallModel<'a> {
    policy: &'a Policy,
    rules: BTreeMap<Callee, CallClass<'a>>,
    /// Says which closures are inert. Without it none is.
    summaries: Option<&'a Summaries>,
    /// Whether the function is numbered as a handler, so that no code of the file follows it.
    is_handler: bool,
}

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
        for sink in policy.explicit_sinks() {
            add(&sink.callee, CallClass::Explicit(sink));
        }
        for sink in policy.sinks() {
            add(&sink.callee, CallClass::Sink(sink));
        }
        for rule in policy.non_guards() {
            add(&rule.callee, CallClass::NonGuard(rule));
        }
        Self {
            policy,
            rules,
            summaries: None,
            is_handler: false,
        }
    }

    /// Policy rules always win over a helper summary.
    pub fn with_summaries(policy: &'a Policy, summaries: &'a Summaries) -> Self {
        let mut model = Self::new(policy);
        model.summaries = Some(summaries);
        for (callee, summary) in summaries.iter() {
            model
                .rules
                .entry(callee.clone())
                .or_insert(CallClass::Summary(summary));
        }
        model
    }

    /// The same model for the function of an entry point.
    pub(super) fn for_handler(mut self, is_handler: bool) -> Self {
        self.is_handler = is_handler;
        self
    }

    /// See [`Summaries::starts_at_call`].
    pub(super) fn starts_at_call(&self, callee: &Callee) -> bool {
        matches!(callee, Callee::Local(key)
            if self.summaries.is_some_and(|summaries| summaries.starts_at_call(key)))
    }

    /// Whether the policy names the callee as a loader, also one that the policy of this
    /// language does not bind, or as a SQL sink.
    pub(crate) fn is_load(&self, policy: &Policy, callee: &Callee) -> bool {
        match self.classify(callee) {
            CallClass::Loader(_) | CallClass::Sink(_) => true,
            CallClass::Opaque => policy.row_table(callee).is_some(),
            _ => false,
        }
    }

    /// See [`Summaries::loads`]. Without summaries nothing is known about a helper.
    pub(super) fn loads(&self, helper: &SemanticKey) -> bool {
        self.summaries.is_none_or(|known| known.loads(helper))
    }

    /// See [`Summaries::gives_load`].
    pub(super) fn gives_load(&self, helper: &SemanticKey) -> bool {
        self.summaries.is_none_or(|known| known.gives_load(helper))
    }

    /// See [`Summaries::returns_load`]. A policy rule for the name wins, as in `classify`.
    pub(super) fn returns_load(&self, callee: &Callee) -> Option<&'a BTreeSet<String>> {
        match (callee, self.classify(callee)) {
            (Callee::Local(key), CallClass::Summary(_)) => self.summaries?.returns_load(key),
            _ => None,
        }
    }

    pub fn classify(&self, callee: &Callee) -> CallClass<'a> {
        self.rules.get(callee).copied().unwrap_or(CallClass::Opaque)
    }

    /// An independent summary over reachable calls. A SQL rule can describe
    /// multiple possible operations; no statement parsing is needed here.
    pub(crate) fn effects(&self, function: &FunctionIr, vn: &ValueNumbering) -> MayEffectMask {
        vn.cfg()
            .rpo()
            .iter()
            .flat_map(|&block| {
                let instrs = function.blocks()[block.index()].instrs();
                (0u32..)
                    .zip(instrs)
                    .map(move |(index, instr)| (InstrRef { block, index }, instr))
            })
            .fold(MayEffectMask::default(), |mask, (at, instr)| {
                let Instr::Call { callee, .. } = instr else {
                    return mask;
                };
                let mask = mask | self.classify(callee).mask();
                // A trusted call that can run a closure runs unknown code.
                if vn
                    .instr(at)
                    .is_some_and(|events| events.opaque_call || events.runs_kept)
                {
                    mask | MayEffectMask::OPAQUE_CALL
                } else {
                    mask
                }
            })
    }
}

impl vn::CallModel for CallModel<'_> {
    fn effect(&self, callee: &Callee, _: &SiteKey) -> CallEffect {
        self.classify(callee).effect()
    }

    fn is_inert(&self, closure: &SemanticKey) -> bool {
        self.summaries
            .is_some_and(|summaries| summaries.is_inert(closure))
    }

    fn is_check(&self, callee: &Callee) -> bool {
        matches!(self.classify(callee), CallClass::Guard(_))
    }

    /// A pure rule runs only what it is given, and an inert helper runs nothing.
    fn runs_kept(&self, callee: &Callee) -> bool {
        match (callee, self.classify(callee)) {
            (_, CallClass::NonGuard(rule)) => !rule.pure,
            (Callee::Local(key), CallClass::Summary(_)) => !vn::CallModel::is_inert(self, key),
            _ => true,
        }
    }

    fn gives_no_closure(&self, helper: &SemanticKey) -> bool {
        self.summaries
            .is_some_and(|summaries| summaries.gives_no_closure(helper))
    }

    fn only_passes_on(&self, helper: &SemanticKey) -> bool {
        self.summaries
            .is_some_and(|summaries| summaries.only_passes_on(helper))
    }

    fn allocates_no_closure(&self, helper: &SemanticKey) -> bool {
        self.summaries
            .is_some_and(|summaries| summaries.allocates_no_closure(helper))
    }

    fn keeps_captures_in(&self, closure: &SemanticKey) -> bool {
        self.summaries
            .is_some_and(|summaries| summaries.keeps_captures_in(closure))
    }

    fn links_captures_only(&self, closure: &SemanticKey) -> bool {
        self.summaries
            .is_some_and(|summaries| summaries.links_captures_only(closure))
    }

    fn returns_row(&self, callee: &Callee) -> bool {
        matches!(self.classify(callee), CallClass::Loader(_))
    }

    fn is_declared_load(&self, callee: &Callee) -> bool {
        self.policy.row_table(callee).is_some()
    }

    /// A guard may return the object that it checked, and so may any other call that is
    /// given one. A loader and a SQL sink return what the database has. A helper of the file
    /// may return anything, so it never counts here.
    fn returns_own(&self, callee: &Callee, args: &[Operand]) -> bool {
        let literals = || args.iter().all(|arg| matches!(arg, Operand::Const(_)));
        match self.classify(callee) {
            CallClass::Loader(_) | CallClass::Sink(_) => {
                args.iter().enumerate().all(|(index, arg)| {
                    matches!(arg, Operand::Const(_))
                        || !vn::CallModel::keeps_argument(self, callee, index)
                })
            }
            CallClass::NonGuard(rule) => rule.pure && literals(),
            CallClass::Explicit(_) => literals(),
            _ => false,
        }
    }

    fn keeps_argument(&self, callee: &Callee, index: usize) -> bool {
        let is = |known: u32| usize::try_from(known) == Ok(index);
        match self.classify(callee) {
            CallClass::Sink(sink) => {
                !is(sink.sql_arg)
                    && !sink.params_arg.is_some_and(is)
                    && !sink
                        .params_from_arg
                        .is_some_and(|from| usize::try_from(from).is_ok_and(|from| index >= from))
            }
            CallClass::Loader(loader) => !is(loader.returns_row.key_arg),
            _ => false,
        }
    }

    fn own_writes(&self, function: &SemanticKey) -> OwnWrites {
        self.summaries.map_or_else(OwnWrites::unknown, |summaries| {
            summaries.own_writes(function)
        })
    }

    fn constructor_writes(&self, name: &str) -> OwnWrites {
        self.summaries.map_or_else(OwnWrites::unknown, |summaries| {
            summaries.constructor_writes(name)
        })
    }

    fn raises_nothing(&self, helper: &SemanticKey) -> bool {
        self.summaries
            .is_some_and(|summaries| summaries.raises_nothing(helper))
    }

    fn strictly_quiet(&self, helper: &SemanticKey) -> bool {
        self.summaries
            .is_some_and(|summaries| summaries.strictly_quiet(helper))
    }

    fn safe_in_handler(&self, helper: &SemanticKey) -> bool {
        self.summaries
            .is_some_and(|summaries| summaries.safe_in_handler(helper))
    }

    fn gives_extra(&self, helper: &SemanticKey) -> bool {
        self.summaries
            .is_some_and(|summaries| summaries.gives_extra(helper))
    }

    fn checks_argument(&self, callee: &Callee, index: usize) -> bool {
        let is = |known: u32| usize::try_from(known) == Ok(index);
        match self.classify(callee) {
            CallClass::Guard(guard) if guard.establishes.pred != EQUAL => guard
                .establishes
                .args
                .iter()
                .any(|role| matches!(role, ArgRole::Arg { index, .. } if is(*index))),
            CallClass::Explicit(_) => true,
            _ => false,
        }
    }

    fn returns_checked(&self, callee: &Callee) -> bool {
        matches!(self.classify(callee), CallClass::Guard(guard)
            if guard.establishes.args.contains(&ArgRole::Ret))
    }

    fn may_ask(&self, callee: &Callee) -> bool {
        !matches!(
            self.classify(callee),
            CallClass::Opaque | CallClass::NonGuard(_) | CallClass::Loader(_)
        )
    }

    fn is_followed(&self) -> bool {
        !self.is_handler
    }

    fn uses_objects(&self, function: &SemanticKey) -> bool {
        self.summaries
            .is_none_or(|summaries| summaries.uses_objects(function))
    }

    fn leaves_out_changed(&self) -> bool {
        self.summaries.is_some_and(Summaries::leaves_out_changed)
    }

    fn summary(&self, callee: &Callee) -> Option<&BehaviorSummary> {
        match self.classify(callee) {
            CallClass::Summary(summary) => Some(summary),
            _ => None,
        }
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

impl When {
    pub(super) fn for_guard(kind: GuardKind) -> Option<Self> {
        match kind {
            GuardKind::Throws | GuardKind::ReturnsChecked => None,
            GuardKind::AsyncThrows => Some(Self::Await),
            GuardKind::AsyncReturnsBool => Some(Self::AwaitThenBranch),
            GuardKind::ReturnsBool => Some(Self::Truthy),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Flow {
    pub state: Arc<State>,
    /// Delayed proofs must also survive any intervening invalidations.
    pub pending: Pending,
    /// Loader promises whose original key relation has survived on all paths.
    pub loaders: BTreeSet<ValueId>,
    /// Only projections supplied by VN and still current on every path.
    pub projections: Projections,
}

pub(super) type Pending = BTreeMap<(ValueId, When), Facts>;
pub(super) type Projections = BTreeMap<(ValueId, Field), ValueId>;

pub(super) fn mentions(vn: &ValueNumbering, mut id: ValueId, fresh: ValueId) -> bool {
    loop {
        if id == fresh {
            return true;
        }
        match vn.value_key(id) {
            Some(ValueKey::Proj { base, .. }) => id = *base,
            _ => return false,
        }
    }
}

impl Flow {
    /// Loop iterations reuse a static definition id. Forget the previous
    /// binding and its derived fields before either completion is observed.
    fn redefine(&mut self, vn: &ValueNumbering, dst: ValueId) {
        let stale = |id| mentions(vn, id, dst);
        let forget = |facts: &mut Facts| {
            facts.retain(|fact, _| {
                !fact
                    .args
                    .iter()
                    .any(|arg| matches!(arg, Argument::Value(id) if stale(*id)))
            });
        };
        forget(&mut Arc::make_mut(&mut self.state).facts);
        self.pending.retain(|(id, _), facts| {
            forget(facts);
            !stale(*id) && !facts.is_empty()
        });
        self.loaders.remove(&dst);
        self.projections
            .retain(|(base, _), id| !stale(*base) && !stale(*id));
    }

    /// No phi input is selected in MUST. Walk the converged inputs once,
    /// including cyclic phis. Copies already have their source's value id.
    fn retire_sources(&mut self, vn: &ValueNumbering, promise: ValueId, rejected: bool) {
        let mut work = vec![promise];
        let mut seen = BTreeSet::new();
        while let Some(id) = work.pop() {
            if !seen.insert(id) {
                continue;
            }
            for when in [When::Await, When::AwaitThenBranch] {
                let key = (id, when);
                if rejected || self.pending.get(&key).is_some_and(Self::await_sensitive) {
                    self.pending.remove(&key);
                }
            }
            if rejected {
                self.loaders.remove(&id);
            }
            if let Some(ValueKey::Phi(block, _)) = vn.value_key(id)
                && let Some(phi) = vn
                    .block(*block)
                    .and_then(|b| b.phis.iter().find(|p| p.value == id))
            {
                work.extend(phi.inputs.iter().map(|input| input.value));
            }
        }
    }

    fn await_sensitive(facts: &Facts) -> bool {
        facts.values().any(|origins| {
            origins
                .values()
                .any(|triggers| triggers.contains(&InvalidationKind::Await))
        })
    }

    /// A settled promise can be awaited along more than one path. Keep the
    /// delayed derivation until a matching mutation invalidates it. For an
    /// await-sensitive predicate, a second await is itself such an event.
    fn awaited(&mut self, promise: ValueId, when: When) -> Option<Facts> {
        let generated = self.pending.get(&(promise, when))?.clone();
        if Self::await_sensitive(&generated) {
            // Any conclusion of the guard can be the sensitive one. All of them go.
            self.pending.remove(&(promise, when));
        }
        Some(generated)
    }

    pub(super) fn await_result(&mut self, promise: ValueId, dst: ValueId) {
        if let Some(generated) = self.awaited(promise, When::Await) {
            self.establish(generated);
        }
        if let Some(generated) = self.awaited(promise, When::AwaitThenBranch) {
            self.pending.insert((dst, When::Truthy), generated);
        }
    }

    fn establish(&mut self, generated: Facts) {
        let state = Arc::make_mut(&mut self.state);
        for (fact, origins) in generated {
            state.facts.entry(fact).or_default().extend(origins);
        }
    }

    pub(super) fn bind(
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
pub(super) fn affected(
    vn: &ValueNumbering,
    events: &InstrValues,
    value: ValueId,
    trigger: &InvalidationKind,
) -> bool {
    affected_with(vn, events, value, trigger, std::convert::identity)
}

fn affected_with(
    vn: &ValueNumbering,
    events: &InstrValues,
    value: ValueId,
    trigger: &InvalidationKind,
    select: impl Fn(ValueId) -> ValueId,
) -> bool {
    let matches_field = |field: &Field| {
        matches!(trigger, InvalidationKind::FieldWrite(name)
            if name.as_deref().is_none_or(|name| name == field.as_str()))
    };
    if events
        .field_writes
        .iter()
        .any(|(base, field)| *base == select(value) && matches_field(field))
    {
        return true;
    }
    let mut seen = BTreeSet::new();
    let mut pending = vec![value];
    while let Some(next) = pending.pop() {
        let next = select(next);
        if !seen.insert(next) {
            continue;
        }
        if *trigger == InvalidationKind::AliasMutation && events.clobbered.contains(&next) {
            return true;
        }
        match vn.value_key(next) {
            Some(ValueKey::Proj { base, field, .. }) => {
                if matches_field(field)
                    && events
                        .field_writes
                        .contains(&(select(*base), field.clone()))
                {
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

pub(super) fn killed(
    vn: &ValueNumbering,
    events: &InstrValues,
    fact: &FactKey,
    triggers: &Triggers,
) -> bool {
    killed_with(vn, events, fact, triggers, std::convert::identity)
}

/// Use a selected phi input for path-specific field dependencies, including
/// phis nested under projections. MUST leaves phi values unselected.
pub(super) fn killed_with(
    vn: &ValueNumbering,
    events: &InstrValues,
    fact: &FactKey,
    triggers: &Triggers,
    select: impl Fn(ValueId) -> ValueId + Copy,
) -> bool {
    triggers.iter().any(|trigger| match trigger {
        InvalidationKind::Reassign => false,
        InvalidationKind::Await => events.suspends,
        InvalidationKind::AliasMutation if events.clobbered.is_empty() => false,
        InvalidationKind::FieldWrite(_) if events.field_writes.is_empty() => false,
        _ => fact
            .args
            .iter()
            .any(|arg| matches!(arg, Argument::Value(id) if affected_with(vn, events, *id, trigger, select))),
    })
}

fn kill(flow: &mut Flow, vn: &ValueNumbering, events: &InstrValues) {
    if !events.suspends && events.clobbered.is_empty() && events.field_writes.is_empty() {
        return;
    }
    // Pending promises have no suspension lifetime yet, but mutation still applies.
    let mutation = events.suspends.then(|| InstrValues {
        suspends: false,
        ..events.clone()
    });
    let remove = |facts: &mut Facts, events: &InstrValues| {
        facts.retain(|fact, origins| {
            origins.retain(|_, triggers| !killed(vn, events, fact, triggers));
            !origins.is_empty()
        });
    };
    remove(&mut Arc::make_mut(&mut flow.state).facts, events);
    for ((_, when), facts) in &mut flow.pending {
        remove(
            facts,
            if *when == When::Truthy {
                events
            } else {
                mutation.as_ref().unwrap_or(events)
            },
        );
    }
    flow.projections
        .retain(|key, _| !events.clobbered.contains(&key.0) && !events.field_writes.contains(key));
}

/// Two distinct texts no single action can equal: carried for an unmodeled
/// expression, they withhold every constant action (see `Closure::withhold`).
const UNMODELED_ACTION: [&str; 2] = ["<unmodeled expression>", "<unmodeled expression 2>"];

/// What an unbound guard argument carries.
enum Carried {
    /// A string constant.
    Text(String),
    /// The result of an expression the lowering does not model.
    Expression,
    /// An object literal, by its allocation's value.
    Object(ValueId),
    /// Anything else: a variable, a parameter, a call result.
    Unchecked,
}

pub(super) struct Transfer<'a> {
    pub function: &'a FunctionIr,
    pub vn: &'a ValueNumbering,
    pub calls: CallModel<'a>,
    pub closure: Closure<'a>,
    pub judge: Judge,
}

/// How an analysis treats a check of a value that may have been changed before it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Judge {
    /// Whether such a check is left out, see [`Summaries::strict`].
    pub strict: bool,
    /// Whether the function is analyzed as a helper, where two parameters may be one
    /// object of its caller. In the handler they are two objects.
    pub helper: bool,
    /// The parameter that the principal is or is read from, in the handler.
    pub principal: Option<u32>,
}

impl Judge {
    /// Whether a bound argument may have been changed before the call. Asked only for the
    /// second answer: the first one counts every check.
    ///
    /// A merged value has marks of its own, which cover every path to the merge. The input
    /// that one path selects for it is not asked: its marks are joined over all paths, so
    /// the search for an unchecked path would contradict the proof.
    ///
    /// A check that two values are `equal` compares them as they are at the check, and the
    /// write uses the same value. So a parameter that only an unknown call was given does
    /// not count there, unless the principal is read from it.
    pub fn is_stale(&self, vn: &ValueNumbering, at: InstrRef, arg: &Argument, equal: bool) -> bool {
        if !self.strict {
            return false;
        }
        let Argument::Value(id) = arg else {
            return false;
        };
        vn.instr(at).is_none_or(|events| {
            let is_plain = equal
                && !self.helper
                && matches!(vn.value_key(*id), Some(ValueKey::Param(index))
                    if self.principal.is_some_and(|principal| principal != *index))
                && !events.stale_by_write.contains(id);
            // A field that got its value only after this call was numbered, such as the
            // principal of the policy, is judged like the object that it is read from.
            let mut id = *id;
            while id.index() >= events.asked_of
                && let Some(ValueKey::Proj { base, .. }) = vn.value_key(id)
            {
                id = *base;
            }
            events.stale.contains(&id) && !is_plain
                || self.helper && events.stale_in_helper.contains(&id)
        })
    }
}

/// The predicate of a check that two values are equal.
const EQUAL: &str = "Equal";

impl Transfer<'_> {
    pub fn effects(&self, flow: &mut Flow, at: InstrRef, instr: &Instr, split: bool) {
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
        // Only a fresh result can carry a stale fact from an earlier visit.
        // A field read's value is a projection shared with every read of
        // the same field at the same epoch, so a failure point must not
        // forget the facts those reads established.
        if split
            && let Some(dst) = events.def
            && matches!(self.vn.value_key(dst), Some(ValueKey::Def(origin)) if *origin == at)
        {
            flow.redefine(self.vn, dst);
        }
    }

    pub fn success(&self, flow: &mut Flow, loaders: &Loaders, at: InstrRef, instr: &Instr) {
        if let Some(dst) = self.vn.instr(at).and_then(|event| event.def) {
            self.generate(flow, at, instr, dst, false, std::convert::identity);
            loaders.generate(flow, self.vn, at, dst);
        }
    }

    /// Literal actions carried by a guard call at argument positions that no
    /// role of the guard binds: string constants, written or proven by value
    /// numbering, and the string-constant properties of an object literal
    /// passed there (top level only). A guard that binds a resource carries
    /// any such text; any other guard carries only a text naming a declared
    /// action.
    ///
    /// For a guard that binds a resource, an unbound argument (or a top-level
    /// property of an object literal there) that is the result of an
    /// unmodeled expression, such as a concatenation or a template with
    /// substitutions, has no text the analysis can read. Such a call carries
    /// two distinct markers, so like two different literals it withholds the
    /// permission for every action, even one the text might name.
    ///
    /// Every other unbound argument of such a guard that is no string constant
    /// withholds in the same way: a variable, a parameter, a call result, a
    /// number or any object, also if the policy derives one action only. A call
    /// without an unbound argument names no action and is not affected.
    ///
    /// An argument of which the policy binds a field is unbound too, also if it
    /// binds the whole argument as well: another field of the same object may
    /// name the action.
    fn carried(&self, guard: &Guard, at: InstrRef, args: &[Operand]) -> BTreeSet<String> {
        let roles = &guard.establishes.args;
        let by_field = |at: u32| {
            roles
                .iter()
                .any(|role| matches!(role, ArgRole::Arg { index, field: Some(_) } if *index == at))
        };
        let bound: BTreeSet<u32> = roles
            .iter()
            .filter_map(|role| match role {
                ArgRole::Arg { index, .. } if !by_field(*index) => Some(*index),
                _ => None,
            })
            .collect();
        let resource = self.closure.binds_resource(guard);
        let mut texts = Vec::new();
        let mut unmodeled = false;
        for (_, operand) in (0u32..)
            .zip(args)
            .filter(|(index, _)| !bound.contains(index))
        {
            match self.carried_value(Point::Instr(at), operand) {
                Carried::Text(text) => texts.push(text),
                _ if resource => unmodeled = true,
                Carried::Expression => unmodeled = true,
                Carried::Object(object) => {
                    for (text, expression) in self.object_texts(object) {
                        match text {
                            Some(text) => texts.push(text),
                            None => unmodeled |= expression,
                        }
                    }
                }
                Carried::Unchecked => {}
            }
        }
        let mut carried: BTreeSet<String> = texts
            .into_iter()
            .filter(|text| resource || self.closure.is_action(text))
            .collect();
        if resource && unmodeled {
            carried.extend(UNMODELED_ACTION.map(str::to_owned));
        }
        carried
    }

    /// What one operand carries at `at`.
    fn carried_value(&self, at: Point, operand: &Operand) -> Carried {
        if let Operand::Const(ConstValue::Str(text)) = operand {
            return Carried::Text(text.clone());
        }
        let Some(id) = value_at(self.vn, at, operand) else {
            return Carried::Unchecked;
        };
        match self.vn.value_key(id) {
            Some(ValueKey::Const(ConstValue::Str(text))) => Carried::Text(text.clone()),
            Some(ValueKey::Def(def)) => match self.instr(*def) {
                Some(Instr::Unsupported {
                    reason: UnsupportedReason::Expression | UnsupportedReason::Operator,
                    ..
                }) => Carried::Expression,
                Some(Instr::Alloc {
                    kind: AllocKind::Object,
                    ..
                }) => Carried::Object(id),
                _ => Carried::Unchecked,
            },
            _ => Carried::Unchecked,
        }
    }

    /// The values written to the top-level fields of the object literal
    /// `object` anywhere in the reachable function, regardless of order or
    /// path: more texts only withhold more. Each item is the text of a string
    /// constant, or `None` with whether the value is an unmodeled expression.
    /// Nested objects and non-constant values are not read.
    fn object_texts(&self, object: ValueId) -> Vec<(Option<String>, bool)> {
        let mut found = Vec::new();
        for &block in self.vn.cfg().rpo() {
            let body = &self.function.blocks()[block.index()];
            for (index, instr) in body.instrs().iter().enumerate() {
                let Instr::FieldWrite { obj, val, .. } = instr else {
                    continue;
                };
                let point = Point::Instr(InstrRef {
                    block,
                    index: index as u32,
                });
                if value_at(self.vn, point, obj) != Some(object) {
                    continue;
                }
                found.push(match self.carried_value(point, val) {
                    Carried::Text(text) => (Some(text), false),
                    Carried::Expression => (None, true),
                    Carried::Object(_) | Carried::Unchecked => (None, false),
                });
            }
        }
        found
    }

    fn instr(&self, at: InstrRef) -> Option<&Instr> {
        self.function
            .blocks()
            .get(at.block.index())?
            .instrs()
            .get(at.index as usize)
    }

    /// DM uses the same guard bindings, closure and deferred-result rules,
    /// after applying its own definite kills and may-effect taints.
    pub(super) fn generate(
        &self,
        flow: &mut Flow,
        at: InstrRef,
        instr: &Instr,
        dst: ValueId,
        retry: bool,
        select: impl Fn(ValueId) -> ValueId + Copy,
    ) {
        match instr {
            Instr::FieldRead { field, obj, .. } => {
                if let Some(base) = value_at(self.vn, Point::Instr(at), obj) {
                    flow.projections.insert((base, field.clone()), dst);
                }
            }
            Instr::Call {
                callee, args, site, ..
            } => {
                let guard = match self.calls.classify(callee) {
                    CallClass::Guard(guard) => guard,
                    CallClass::Summary(summary) => {
                        return self.summary_facts(flow, at, args, site, dst, summary, select);
                    }
                    _ => return,
                };
                let mut bound = Vec::new();
                let mut stale = false;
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
                    let equal = guard.establishes.pred == EQUAL;
                    stale |= self.is_stale(at, &arg, equal);
                    // Delayed guards and completed retries keep their
                    // producing argument. Otherwise keep the original VN
                    // handle for defining-point invalidation.
                    bound.push(match arg {
                        Argument::Value(id) if retry || When::for_guard(guard.kind).is_some() => {
                            Argument::Value(select(id))
                        }
                        _ => arg,
                    });
                }
                let mut generated = self.closure.generate(guard, site, bound, select);
                Closure::withhold(&mut generated, site, &self.carried(guard, at, args));
                // Record possible dependencies at the call. A later phi can
                // lose the exact promise/boolean without ruling out its use.
                if !generated.unsupported.is_empty() {
                    Arc::make_mut(&mut flow.state)
                        .unsupported
                        .append(&mut generated.unsupported);
                }
                let mut generated = generated.facts;
                self.run_callbacks(&mut generated, at, false);
                if stale {
                    return;
                }
                let Some(when) = When::for_guard(guard.kind) else {
                    return flow.establish(generated);
                };
                flow.pending.insert((dst, when), generated);
            }
            Instr::Await { src, .. } => {
                let Some(promise) = value_at(self.vn, Point::Instr(at), src) else {
                    return;
                };
                flow.await_result(promise, dst);
                // Only an exact promise establishes a fact. Any selected
                // input of a phi may have used up its suspension lifetime.
                if matches!(self.vn.value_key(promise), Some(ValueKey::Phi(..))) {
                    flow.retire_sources(self.vn, promise, false);
                }
            }
            _ => {}
        }
    }

    /// See [`Judge::is_stale`].
    fn is_stale(&self, at: InstrRef, arg: &Argument, equal: bool) -> bool {
        self.judge.is_stale(self.vn, at, arg, equal)
    }

    /// Facts a summarized helper establishes on every normal exit, in the
    /// caller's values. Field roots use the caller's current projections,
    /// which the call's own effects have already invalidated where the
    /// helper writes or clobbers them. A fact with any root the caller
    /// cannot name is dropped.
    #[allow(clippy::too_many_arguments)]
    fn summary_facts(
        &self,
        flow: &mut Flow,
        at: InstrRef,
        args: &[Operand],
        site: &SiteKey,
        dst: ValueId,
        summary: &BehaviorSummary,
        select: impl Fn(ValueId) -> ValueId + Copy,
    ) {
        if summary.is_unknown() || summary.establishes_on_normal_exit.is_empty() {
            return;
        }
        let synchronous = summary.runs_to_completion == Some(true);
        let proven_async = summary.awaits || summary.runs_to_completion == Some(false);
        let mut generated = Facts::new();
        for (template, triggers) in &summary.establishes_on_normal_exit {
            // A helper of unknown kind delivers at an await of its result,
            // after a suspension the fact may not survive.
            if !synchronous && !proven_async && triggers.contains(&InvalidationKind::Await) {
                continue;
            }
            let Some(bound) = template
                .args
                .iter()
                .map(|root| self.instantiate(flow, at, args, root))
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            // Left out for a value that the caller may have changed before the call.
            let equal = template.predicate == super::PredicateKind::Equal;
            if bound.iter().any(|arg| self.is_stale(at, arg, equal)) {
                continue;
            }
            let bound = bound
                .into_iter()
                .map(|arg| match arg {
                    Argument::Value(id) if !synchronous => Argument::Value(select(id)),
                    other => other,
                })
                .collect();
            generated.insert(
                FactKey {
                    predicate: template.predicate.clone(),
                    args: bound,
                },
                BTreeMap::from([(super::OriginKey::Guard(site.clone()), triggers.clone())]),
            );
        }
        self.run_callbacks(&mut generated, at, true);
        if generated.is_empty() {
            return;
        }
        if synchronous {
            flow.establish(generated);
        } else {
            flow.pending.insert((dst, When::Await), generated);
        }
    }

    /// A trusted call that was given a closure may run it after its own check. The
    /// call's facts are therefore established first, and then its own events apply
    /// to them, also to facts that only a later await delivers. A closure that an earlier
    /// call kept is assumed to run before a guard checks, but a helper may call something
    /// else after its check.
    fn run_callbacks(&self, generated: &mut Facts, at: InstrRef, helper: bool) {
        let Some(events) = self
            .vn
            .instr(at)
            .filter(|events| events.opaque_call || helper && events.runs_kept)
        else {
            return;
        };
        generated.retain(|fact, origins| {
            origins.retain(|_, triggers| !killed(self.vn, events, fact, triggers));
            !origins.is_empty()
        });
    }

    fn instantiate(
        &self,
        flow: &Flow,
        at: InstrRef,
        args: &[Operand],
        root: &crate::interproc::Root,
    ) -> Option<Argument> {
        use crate::interproc::Root;
        match root {
            Root::Literal(atom) => Some(Argument::Const(atom.clone())),
            Root::Const(value) => self
                .vn
                .lookup(&ValueKey::Const(value.clone()))
                .map(Argument::Value),
            Root::Param(_) | Root::Field(..) => self
                .instantiate_value(flow, at, args, root)
                .map(Argument::Value),
        }
    }

    fn instantiate_value(
        &self,
        flow: &Flow,
        at: InstrRef,
        args: &[Operand],
        root: &crate::interproc::Root,
    ) -> Option<ValueId> {
        use crate::interproc::Root;
        match root {
            Root::Param(index) => value_at(self.vn, Point::Instr(at), args.get(*index as usize)?),
            Root::Field(base, field) => {
                let base = self.instantiate_value(flow, at, args, base)?;
                flow.projections.get(&(base, field.clone())).copied()
            }
            Root::Const(_) | Root::Literal(_) => None,
        }
    }

    pub fn failure(&self, mut flow: Flow, at: InstrRef, instr: &Instr) -> Flow {
        if let Instr::Await { src, .. } = instr
            && let Some(id) = value_at(self.vn, Point::Instr(at), src)
        {
            flow.retire_sources(self.vn, id, true);
        }
        flow
    }

    pub fn edges(
        &self,
        block: BlockId,
        body: &veryn_core::ir::Block,
        loaders: &Loaders,
        flow: Flow,
    ) -> Vec<(BlockId, Flow)> {
        match body.terminator() {
            Terminator::Completion { normal, unwind } => {
                // IR validation guarantees a final call or await.
                let index = body.instrs().len() - 1;
                let at = InstrRef {
                    block,
                    index: index as u32,
                };
                let instr = &body.instrs()[index];
                let mut success = flow.clone();
                self.success(&mut success, loaders, at, instr);
                vec![(*normal, success), (*unwind, self.failure(flow, at, instr))]
            }
            Terminator::Region { normal, .. } => vec![(*normal, flow)],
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
            // Structural edges. Callers keep only the edge that the
            // current context selects (perm::finally); an ExitFinally offers
            // every resume, never none.
            Terminator::EnterFinally { entry, .. } => vec![(*entry, flow)],
            Terminator::ExitFinally { resumes, .. } => resumes
                .iter()
                .map(|resume| (*resume, flow.clone()))
                .collect(),
            Terminator::Return(_) | Terminator::Throw(_) | Terminator::Unknown(_) => Vec::new(),
        }
    }
}
