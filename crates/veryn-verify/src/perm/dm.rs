//! Definite-missing analysis for one bound obligation. A work item is a
//! reachable (block, semantic state). Predecessors, locations and particular
//! causes are annotations, so alternate explanations do not spend state slots.

use std::collections::{BTreeMap, BTreeSet};

use veryn_core::evidence::{Location, UnknownCause};
use veryn_core::fact::{InvalidationKind, PredicateKind};
use veryn_core::id::SiteKey;
use veryn_core::ir::{BlockId, Callee, Instr, InstrRef, PendingKind, Point, Terminator};

use super::closure::Closure;
use super::compile::{Context, Error, Goal, Resource};
use super::finally::{Finally, Frames};
use super::transfer::{
    CallClass, CallModel, Flow, Pending, Transfer, When, affected, killed, killed_with, mentions,
    value_at,
};
use super::{Argument, FactKey, Facts, OriginKey, Unsupported, must};
use crate::budget::Limits;
use crate::policy::Guard;
use crate::vn::{InstrValues, ValueId, ValueKey, ValueNumbering};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Taint {
    pub cause: UnknownCause,
    pub at: Location,
    pub site: Option<SiteKey>,
    pub reached: BTreeSet<String>,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Decision {
    Branch(bool),
    RegionFailure(u32),
    Completion {
        at: InstrRef,
        normal: bool,
    },
    /// Entering a shared finalizer, or resuming the pending completion
    /// that entered it, at the block's terminator.
    Finally {
        enter: bool,
        kind: PendingKind,
    },
}

/// One segment of an entry-rooted path. The final segment stops at the sink.
#[derive(Clone, Debug)]
pub(super) struct Segment {
    pub block: BlockId,
    pub decision: Option<Decision>,
    pub kills: BTreeSet<InstrRef>,
    prefix: Option<usize>,
    interval: Kills,
}

#[derive(Clone, Debug, Default)]
struct Kills {
    kill: Option<InstrRef>,
    // Resolve these annotations only when reconstructing a missing path.
    scoped_kills: BTreeMap<ValueId, InstrRef>,
}

enum Coverage {
    Bound(bool),
    Scoped(BTreeSet<ValueId>),
}

impl Kills {
    fn record_kills(&mut self, at: InstrRef, before: &Coverage, after: Coverage) {
        match (before, after) {
            (Coverage::Bound(true), Coverage::Bound(false)) => self.kill = Some(at),
            (Coverage::Scoped(old), Coverage::Scoped(new)) => {
                for &id in old.difference(&new) {
                    self.scoped_kills.insert(id, at);
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub taints: BTreeSet<Taint>,
    pub sink_states: usize,
    pub max_states: usize,
    pub(super) missing: Option<Vec<Segment>>,
    pub(super) join_loss: bool,
    pub(super) needs_context: bool,
    pub(super) loader_causes: BTreeSet<UnknownCause>,
}

impl Outcome {
    pub fn definitely_missing(&self) -> bool {
        self.missing.is_some()
    }
}

/// One loader invocation can have several live names, including its
/// promise and repeated awaits. The site alone cannot distinguish retries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Loaded {
    site: ValueId,
    alias: ValueId,
    row: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Path {
    live: Facts,
    pending: Pending,
    dependencies: BTreeMap<ResultKey, GuardUse>,
    // Each delayed result is keyed by one live name. Unlike a static Def,
    // a loop-carried copy can coexist with the next result from its site.
    aliases: BTreeMap<ValueId, ValueId>,
    inputs: Inputs,
    // Successful loader rows and explicit key reads retain the promise
    // selected at production. Copies share VN ids until a phi rebinds them.
    loads: BTreeMap<ValueId, Loaded>,
    keys: BTreeMap<ValueId, ValueId>,
    // Only used when an omitted role could supply a direct Equal edge.
    // These permissions can explain uncertainty, never satisfy the goal.
    other: Facts,
    omissions: BTreeSet<(SiteKey, InstrRef)>,
}

#[derive(Default)]
pub(super) struct Omissions<'a> {
    pub bindings: BTreeMap<SiteKey, (&'a Guard, Vec<Option<Argument>>)>,
    pub equalities: BTreeSet<SiteKey>,
}

/// A field dependency can be retired by a definite replacement of that
/// field. A dependency on the object itself survives the same write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Scope {
    Object(ValueId),
    Field(ValueId, ValueId),
}

impl Scope {
    fn base(self) -> ValueId {
        match self {
            Self::Object(id) | Self::Field(id, _) => id,
        }
    }
}

/// A dependency is separate from a proof. It may wait for its own
/// promise or truthy edge even when the guard generated no facts.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct GuardUse {
    at: InstrRef,
    site: SiteKey,
    cause: UnknownCause,
    scopes: BTreeSet<Option<Scope>>,
    equality: bool,
}

/// An incoming edge selects one value for each phi. Keep that selection
/// separate from MUST, whose facts still refer to the original VN ids.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Inputs {
    selected: BTreeMap<ValueId, ValueId>,
    // Explicit field read -> selected subject and matching goal prefix.
    // These track possible dependencies only, never permission facts.
    reads: BTreeMap<ValueId, (ValueId, ValueId)>,
    // A captured prefix still refers to the old object after a store.
    // Later reads from its container no longer name that prefix.
    detached: BTreeSet<(ValueId, ValueId)>,
    // Field dependencies can also outlive a store on a stable base.
    // Tracking these must not enable retry-specific permission generation.
    projection: Option<ValueId>,
    // The resource phi can be selected again before we observe the sink.
    retry: Option<ValueId>,
}

impl Inputs {
    fn value(&self, id: ValueId) -> ValueId {
        self.selected.get(&id).copied().unwrap_or(id)
    }

    // Keep facts for possible later visits, but never expand a guard's
    // own arguments into alternatives.
    fn targets(&self) -> &Self {
        static UNSELECTED: Inputs = Inputs {
            selected: BTreeMap::new(),
            reads: BTreeMap::new(),
            detached: BTreeSet::new(),
            projection: None,
            retry: None,
        };
        if self.retry.is_some() {
            &UNSELECTED
        } else {
            self
        }
    }

    // A saved row can have the same static Def as the current row.
    // Preserve its live name until determining the actual alias group.
    fn binding(&self, loads: &BTreeMap<ValueId, Loaded>, id: ValueId) -> ValueId {
        if loads.get(&id).is_some_and(|load| load.row) {
            id
        } else {
            self.value(id)
        }
    }

    fn scope(&self, goal: &Goal<'_>) -> ValueId {
        self.value(self.retry.or(self.projection).unwrap_or(goal.resource))
    }

    fn arguments(&self, args: &[Option<Argument>]) -> Vec<Option<Argument>> {
        args.iter()
            .map(|arg| match arg {
                Some(Argument::Value(id)) => Some(Argument::Value(self.value(*id))),
                _ => arg.clone(),
            })
            .collect()
    }

    /// Before the merge, retain derivations for possible inputs. After
    /// taking the edge, only the selected input can answer this goal.
    fn resources(&self, vn: &ValueNumbering, goal: &Goal<'_>) -> BTreeSet<ValueId> {
        self.expand(vn, goal.candidates.iter().copied().collect())
    }

    // An opaque call can advance the epoch of a possibly escaped
    // alias without changing the field. For diagnostics, follow the
    // selected base across epochs until an executed store replaces
    // the field. Permission facts still require exact VN identity.
    fn read_field(&mut self, vn: &ValueNumbering, goal: &Goal<'_>, value: ValueId) {
        let Some(root) = self.projection else { return };
        let Some(ValueKey::Proj { base, field, .. }) = vn.value_key(value) else {
            return;
        };
        self.reads.remove(&value);
        let mut target = goal.resource;
        while target != root {
            let Some(ValueKey::Proj {
                base: parent,
                field: name,
                ..
            }) = vn.value_key(target)
            else {
                break;
            };
            if field == name
                && let Some(subject) = self.projection_base(*parent, *base)
            {
                if value == target {
                    self.detached.remove(&(subject, target));
                }
                if !self.detached.contains(&(subject, target)) {
                    self.reads.insert(value, (subject, target));
                }
                break;
            }
            target = *parent;
        }
    }

    fn projection_base(&self, target: ValueId, value: ValueId) -> Option<ValueId> {
        let id = self.value(value);
        if Some(target) == self.projection {
            return Some(id);
        }
        let &(subject, path) = self.reads.get(&id)?;
        (path == target).then_some(subject)
    }

    fn writes_field(
        &self,
        events: &InstrValues,
        subject: ValueId,
        base: ValueId,
        field: &veryn_core::ir::Field,
    ) -> bool {
        events.field_writes.iter().any(|(row, written)| {
            written == field && self.projection_base(base, *row) == Some(subject)
        })
    }

    // A store to a parent made after reading the sink's actual base
    // cannot redirect that saved reference. Writes through the saved
    // reference itself still replace its fields.
    fn replaced(
        &self,
        vn: &ValueNumbering,
        goal: &Goal<'_>,
        events: &InstrValues,
        subject: ValueId,
        mut target: ValueId,
    ) -> bool {
        while let Some(ValueKey::Proj { base, field, .. }) = vn.value_key(target) {
            if target != goal.resource && self.reads.get(&target) == Some(&(subject, target)) {
                break;
            }
            if self.writes_field(events, subject, *base, field) {
                return true;
            }
            target = *base;
        }
        false
    }

    fn expand(&self, vn: &ValueNumbering, mut stack: Vec<ValueId>) -> BTreeSet<ValueId> {
        let mut resources = BTreeSet::new();
        while let Some(id) = stack.pop() {
            let selected = self.value(id);
            if resources.insert(selected)
                && let Some(ValueKey::Phi(block, _)) = vn.value_key(selected)
                && let Some(phi) = vn
                    .block(*block)
                    .and_then(|b| b.phis.iter().find(|p| p.value == selected))
            {
                stack.extend(phi.inputs.iter().map(|i| i.value));
            }
        }
        resources
    }

    fn covered(&self, fact: &FactKey, goal: &Goal<'_>) -> Option<ValueId> {
        goal.covered_with(fact, |id| self.value(id))
    }

    fn matches(&self, fact: &FactKey, goal: &Goal<'_>, resources: &BTreeSet<ValueId>) -> bool {
        self.covered(fact, goal)
            .is_some_and(|id| resources.contains(&id))
    }

    // Until the sink resource's phi is selected, a guard or mutation on
    // one input must not change uncertainty about the other inputs.
    // None denotes the already bound obligation.
    fn scopes(
        &self,
        vn: &ValueNumbering,
        goal: &Goal<'_>,
        applies: impl Fn(ValueId) -> bool,
    ) -> BTreeSet<Option<Scope>> {
        let targets = self.targets();
        let key = targets.value(self.retry.unwrap_or(goal.resource));
        let direct = goal.candidates.iter().any(|id| {
            let v = targets.value(*id);
            !matches!(vn.value_key(v), Some(ValueKey::Phi(..))) && applies(v)
        });
        if !matches!(vn.value_key(key), Some(ValueKey::Phi(..))) {
            return if direct {
                BTreeSet::from([None])
            } else {
                BTreeSet::new()
            };
        }
        targets
            .expand(vn, vec![key])
            .into_iter()
            .filter(|id| {
                !matches!(vn.value_key(*id), Some(ValueKey::Phi(..))) && (direct || applies(*id))
            })
            .map(|id| Some(Scope::Object(id)))
            .collect()
    }

    fn guarded(
        &self,
        vn: &ValueNumbering,
        goal: &Goal<'_>,
        facts: &Facts,
    ) -> BTreeSet<Option<Scope>> {
        self.scopes(vn, goal, |id| {
            facts.keys().any(|f| self.covered(f, goal) == Some(id))
        })
    }

    /// VN includes every phi-connected base for a possible write. For a
    /// definite kill retain only aliases of the operand on this edge.
    fn write(
        &self,
        vn: &ValueNumbering,
        loads: &BTreeMap<ValueId, Loaded>,
        events: &InstrValues,
        at: InstrRef,
        instr: &Instr,
    ) -> Option<InstrValues> {
        let Instr::FieldWrite { obj, field, .. } = instr else {
            return None;
        };
        let base = value_at(vn, Point::Instr(at), obj)?;
        let field_writes = if let Some(source) = loads.get(&base).filter(|l| l.row) {
            loads
                .iter()
                .filter(|(_, load)| load.row && load.alias == source.alias)
                .map(|(&row, _)| (row, field.clone()))
                .collect()
        } else {
            BTreeSet::from([(self.value(base), field.clone())])
        };
        Some(InstrValues {
            field_writes,
            ..events.clone()
        })
    }
}

type ResultKey = (ValueId, When);
type StateKey = (Frames, Path, BTreeSet<ResultKey>, BTreeSet<Option<Scope>>);

/// Pending results may be invalidated by an impure non-guard before any
/// permission is live. Their sites matter only if the result is used.
#[derive(Clone, Default)]
struct History {
    active: BTreeSet<(Option<Scope>, Taint)>,
    deferred: BTreeMap<ResultKey, BTreeSet<Taint>>,
    join_loss: BTreeSet<Option<Scope>>,
}

impl History {
    fn merge(&mut self, incoming: Self) -> bool {
        let count = self.active.len();
        self.active.extend(incoming.active);
        let lost = self.join_loss.len();
        self.join_loss.extend(incoming.join_loss);
        let mut changed = self.active.len() != count || self.join_loss.len() != lost;
        for (key, notes) in incoming.deferred {
            let existing = self.deferred.entry(key).or_default();
            let count = existing.len();
            existing.extend(notes);
            changed |= count != existing.len();
        }
        changed
    }

    fn record(&mut self, scopes: &BTreeSet<Option<Scope>>, cause: Taint) {
        for scope in scopes {
            self.active.insert((*scope, cause.clone()));
        }
    }

    fn select(&mut self, inputs: &Inputs, goal: &Goal<'_>) {
        if inputs.retry.is_none()
            && let Some(bound) = inputs.selected.get(&goal.resource)
        {
            for (scope, note) in std::mem::take(&mut self.active) {
                if scope.is_none_or(|v| v.base() == *bound) {
                    self.active.insert((None, note));
                }
            }
        }
    }

    // Observing a sink must not permanently bind a scope. The same
    // instruction may execute again with a different incoming resource.
    fn observe(&self, resource: ValueId, out: &mut Outcome) -> bool {
        let applies = |scope: &Option<Scope>| scope.is_none_or(|v| v.base() == resource);
        out.join_loss |= self.join_loss.iter().any(applies);
        let mut tainted = false;
        for (scope, note) in &self.active {
            if applies(scope) {
                tainted = true;
                out.needs_context |= note.cause == UnknownCause::ContextUnsupported;
                out.taints.insert(note.clone());
            }
        }
        tainted
    }
}

impl Path {
    fn coverage(&self, vn: &ValueNumbering, goal: &Goal<'_>) -> Coverage {
        if let Some(row) = self.loads.get(&goal.resource).filter(|load| load.row) {
            return Coverage::Bound(self.live.keys().any(|fact| {
                goal.covered_with(fact, |id| self.inputs.binding(&self.loads, id))
                    .is_some_and(|id| {
                        self.loads
                            .get(&id)
                            .is_some_and(|other| other.row && other.alias == row.alias)
                            || (id != goal.resource && goal.candidates.contains(&id))
                    })
            }));
        }
        if self.inputs.retry.is_none() {
            return Coverage::Bound(!self.live.is_empty());
        }
        // The common single-key case needs only the actual live facts.
        // A direct equality partner may cover several possible inputs.
        let resources = if goal.candidates.len() == 1 {
            self.live
                .keys()
                .filter_map(|fact| self.inputs.covered(fact, goal))
                .collect()
        } else {
            self.inputs
                .guarded(vn, goal, &self.live)
                .into_iter()
                .flatten()
                .map(Scope::base)
                .collect()
        };
        Coverage::Scoped(resources)
    }

    fn result(&self, id: ValueId) -> ValueId {
        self.aliases.get(&id).copied().unwrap_or(id)
    }

    /// Rename all delayed state simultaneously. The predecessor's name
    /// survives when still live, otherwise use a selected phi. Two copies
    /// share a key even across a swap. No unbounded generation counter.
    fn carry(
        &mut self,
        entry: &[ValueId],
        incoming: &BTreeMap<ValueId, ValueId>,
        history: &mut History,
    ) {
        if incoming.is_empty() && self.aliases.is_empty() {
            if !self.pending.is_empty() || !self.dependencies.is_empty() {
                let bound: BTreeSet<_> = entry.iter().copied().collect();
                self.pending.retain(|(id, _), _| bound.contains(id));
                self.dependencies.retain(|(id, _), _| bound.contains(id));
            }
            return;
        }
        let active: BTreeSet<_> = self
            .pending
            .keys()
            .chain(self.dependencies.keys())
            .map(|k| k.0)
            .collect();
        if active.is_empty() {
            self.aliases.clear();
            history.deferred.clear();
            return;
        }
        let mut names = BTreeMap::new();
        let mut aliases = BTreeMap::new();
        for &id in entry {
            let old = self.result(incoming.get(&id).copied().unwrap_or(id));
            if active.contains(&old) {
                aliases.insert(id, old);
                if id == old {
                    names.insert(old, id);
                } else {
                    names.entry(old).or_insert(id);
                }
            }
        }
        aliases.retain(|id, key| {
            *key = names[key];
            id != key
        });
        self.aliases = aliases;

        fn rename<T>(map: &mut BTreeMap<ResultKey, T>, names: &BTreeMap<ValueId, ValueId>) {
            *map = std::mem::take(map)
                .into_iter()
                .filter_map(|((old, when), value)| Some(((*names.get(&old)?, when), value)))
                .collect();
        }
        rename(&mut self.pending, &names);
        rename(&mut self.dependencies, &names);
        rename(&mut history.deferred, &names);
    }

    /// The actual incoming value, even if the await reads a phi. A
    /// contextual dependency need not have a corresponding pending fact.
    fn reject(&mut self, history: &mut History, promise: ValueId) {
        let selected = self.result(promise);
        for when in [When::Await, When::AwaitThenBranch] {
            let key = (selected, when);
            self.pending.remove(&key);
            self.dependencies.remove(&key);
            history.deferred.remove(&key);
        }
    }

    fn enter(
        &mut self,
        vn: &ValueNumbering,
        goal: &Goal<'_>,
        block: BlockId,
        from: Option<BlockId>,
        failure: Option<u32>,
        history: &mut History,
    ) -> Result<(), UnknownCause> {
        let values = vn.block(block).ok_or(UnknownCause::UnsupportedConstruct)?;
        // Resolve all right-hand sides in the predecessor before replacing
        // any bindings. In a loop several phis can refer to each other.
        // Every phi uses the same entry/RPO/site order. Locate this
        // arrival once, even when the handler has many live columns.
        let mut incoming = BTreeMap::new();
        if let Some(first) = values.phis.first() {
            let rank = |source: Option<BlockId>| source.and_then(|b| vn.cfg().position(b));
            let slot = first
                .inputs
                .binary_search_by_key(&(rank(from), failure), |i| (rank(i.from), i.failure))
                .map_err(|_| UnknownCause::UnsupportedConstruct)?;
            for phi in &values.phis {
                incoming.insert(phi.value, phi.inputs[slot].value);
            }
        }
        let selected: Vec<_> = incoming
            .iter()
            .map(|(&phi, &input)| (phi, self.inputs.value(input)))
            .collect();
        let carried = |map: &BTreeMap<ValueId, ValueId>| {
            incoming
                .iter()
                .filter_map(|(&phi, input)| Some((phi, *map.get(input)?)))
                .collect::<Vec<_>>()
        };
        let entry = vn.handler_inputs(block).unwrap_or(&values.entry);
        let loads: BTreeMap<_, _> = if self.loads.is_empty() {
            BTreeMap::new()
        } else {
            entry
                .iter()
                .filter_map(|id| {
                    let source = incoming.get(id).unwrap_or(id);
                    Some((*id, *self.loads.get(source)?))
                })
                .collect()
        };
        let keys = carried(&self.keys);
        self.carry(entry, &incoming, history);
        for phi in &values.phis {
            self.redefine(vn, phi.value);
        }
        self.loads = loads;
        self.name_loads();
        self.keys.extend(keys);
        self.inputs.selected.extend(selected);
        let inputs = &self.inputs;
        if inputs.retry.is_none() && !values.phis.is_empty() {
            let resources = inputs.resources(vn, goal);
            let retain =
                |fact: &FactKey, _: &mut super::Derivations| inputs.matches(fact, goal, &resources);
            self.live.retain(retain);
        }
        Ok(())
    }

    /// Pick a live representative before reusing any definition id. This
    /// partitions the finite set of VN names without an iteration counter.
    fn name_loads(&mut self) {
        let mut names = BTreeMap::new();
        for (&name, load) in &mut self.loads {
            load.alias = *names.entry(load.alias).or_insert(name);
        }
    }

    /// A Def or Phi id names its site, which a loop can execute repeatedly.
    /// A copy is not a definition. Pending keys and arguments must both be fresh.
    fn redefine(&mut self, vn: &ValueNumbering, fresh: ValueId) {
        let forget = |facts: &mut Facts| {
            facts.retain(|fact, _| {
                !fact
                    .args
                    .iter()
                    .any(|arg| matches!(arg, Argument::Value(v) if mentions(vn,*v,fresh)))
            });
        };
        self.keys.remove(&fresh);
        forget(&mut self.live);
        forget(&mut self.other);
        // Phi result keys have already been rebound from the incoming edge.
        let definition = !matches!(vn.value_key(fresh), Some(ValueKey::Phi(..)));
        let redefined = |id| definition && mentions(vn, id, fresh);
        self.dependencies.retain(|(id, _), _| !redefined(*id));
        self.pending.retain(|(id, _), facts| {
            forget(facts);
            !redefined(*id) && !facts.is_empty()
        });
    }

    fn establish(
        &mut self,
        vn: &ValueNumbering,
        goal: &Goal<'_>,
        facts: Facts,
        history: &mut History,
        saved: Option<ResultKey>,
    ) {
        if !facts.is_empty() {
            if let Some(notes) = saved.and_then(|key| history.deferred.get(&key)).cloned() {
                let scopes = self.inputs.guarded(vn, goal, &facts);
                for note in notes {
                    history.record(&scopes, note);
                }
                return;
            }
            if !history.active.is_empty() {
                let scopes = self.inputs.guarded(vn, goal, &facts);
                // A later supported guard clears uncertainty about absence.
                // It cannot discharge a relevant context requirement.
                history.active.retain(|(scope, note)| {
                    note.cause == UnknownCause::ContextUnsupported || !scopes.contains(scope)
                });
            }
            let resources = self.inputs.targets().resources(vn, goal);
            for (fact, origins) in facts {
                if self.inputs.matches(&fact, goal, &resources) {
                    self.live.entry(fact).or_default().extend(origins);
                } else {
                    self.other.entry(fact).or_default().extend(origins);
                }
            }
        }
    }

    fn invalidate(&mut self, vn: &ValueNumbering, events: &InstrValues, history: &mut History) {
        let inputs = &self.inputs;
        // Pending promises have no suspension lifetime yet, but mutation still applies.
        let mutation = events.suspends.then(|| InstrValues {
            suspends: false,
            ..events.clone()
        });
        let remove = |facts: &mut Facts, events: &InstrValues| {
            facts.retain(|fact, origins| {
                origins.retain(|_, triggers| {
                    if events.field_writes.is_empty() {
                        !killed(vn, events, fact, triggers)
                    } else {
                        !killed_with(vn, events, fact, triggers, |id| {
                            inputs.binding(&self.loads, id)
                        })
                    }
                });
                !origins.is_empty()
            })
        };
        // Possible mutation is not evidence that a live proof is absent.
        // It can, however, make a deferred result unsafe to establish later.
        if events.clobbered.is_empty() {
            remove(&mut self.live, events);
            remove(&mut self.other, events);
        } else if events.suspends {
            // Time passed even when mutation is only possible.
            let suspension = InstrValues {
                suspends: true,
                ..Default::default()
            };
            remove(&mut self.live, &suspension);
            remove(&mut self.other, &suspension);
        }
        self.pending.retain(|key, facts| {
            // A deferred result carries a note, never a permission (see establish).
            if !events.clobbered.is_empty() && history.deferred.contains_key(key) {
                return true;
            }
            remove(
                facts,
                if key.1 == When::Truthy {
                    events
                } else {
                    mutation.as_ref().unwrap_or(events)
                },
            );
            !facts.is_empty()
        });
    }
}

pub(super) fn reached(
    vn: &ValueNumbering,
    events: &InstrValues,
    goal: &Goal<'_>,
) -> BTreeSet<ValueId> {
    goal.values()
        .filter(|id| affected(vn, events, *id, &InvalidationKind::AliasMutation))
        .collect()
}

struct Solver<'a> {
    cx: &'a Context<'a>,
    analysis: &'a must::Analysis,
    transfer: Transfer<'a>,
    goal: &'a Goal<'a>,
    unbound: &'a Omissions<'a>,
    // An earlier selection of a loop phi does not limit which resource
    // a delayed guard may be used for on a later turn.
    possible_resources: BTreeSet<ValueId>,
}

impl Solver<'_> {
    fn activate(
        &self,
        path: &mut Path,
        history: &mut History,
        usage: &GuardUse,
    ) -> Result<(), Error> {
        if usage.equality {
            path.omissions.insert((usage.site.clone(), usage.at));
        }
        if !usage.scopes.is_empty() {
            history.record(
                &usage.scopes,
                Taint {
                    cause: usage.cause,
                    at: self.cx.location(Point::Instr(usage.at))?,
                    site: Some(usage.site.clone()),
                    reached: BTreeSet::new(),
                },
            );
            // A delayed use may be on the far side of a resource phi.
            history.select(&path.inputs, self.goal);
        }
        Ok(())
    }

    fn guard_use(
        &self,
        inputs: &Inputs,
        at: InstrRef,
        instr: &Instr,
        flow: &Flow,
    ) -> Option<(Option<When>, GuardUse)> {
        if flow.state.unsupported.is_empty() {
            return None;
        }
        let Instr::Call { callee, site, .. } = instr else {
            return None;
        };
        let CallClass::Guard(guard) = self.transfer.calls.classify(callee) else {
            return None;
        };
        let goal = self.goal;
        let vn = self.transfer.vn;
        let when = When::for_guard(guard.kind);
        let possible = Inputs::default();
        // A delayed result can be used after the next backedge. A
        // fulfilled result can also survive to a later sink visit.
        let targets =
            if when.is_some() && matches!(vn.value_key(goal.resource), Some(ValueKey::Phi(..))) {
                &possible
            } else {
                inputs
            };
        let mut cause = UnknownCause::ContextUnsupported;
        let scopes = if let Some((_, args)) = self.unbound.bindings.get(site) {
            if guard.context.is_empty() {
                cause = UnknownCause::UnboundResource;
            }
            let args = inputs.arguments(args);
            targets.scopes(vn, goal, |id| {
                self.transfer.closure.may_establish(
                    guard,
                    &args,
                    "Allowed",
                    vec![
                        Some(Argument::Value(goal.principal)),
                        Some(Argument::Const(goal.action.into())),
                        Some(Argument::Value(id)),
                    ],
                )
            })
        } else {
            // A permission withheld at this call for carrying a different
            // literal action depends on the call like a context requirement.
            let withheld = |issue: &'_ Unsupported| match issue {
                Unsupported::Context { fact, .. } => Some((fact.clone(), false)),
                Unsupported::ActionMismatch { site: at, fact } if at == site => {
                    Some((fact.clone(), true))
                }
                _ => None,
            };
            let covering = |mismatch: bool| {
                flow.state.unsupported.iter().any(|issue| {
                    withheld(issue).is_some_and(|(fact, kind)| {
                        kind == mismatch && inputs.covered(&fact, goal).is_some()
                    })
                })
            };
            if covering(true) && !covering(false) {
                cause = UnknownCause::GuardActionMismatch;
            }
            let projection = inputs.projection;
            let mut scopes = targets.scopes(vn, goal, |id| {
                flow.state.unsupported.iter().any(|issue| {
                    let Some((fact, _)) = withheld(issue) else {
                        return false;
                    };
                    let fact = &fact;
                    (inputs.covered(fact, goal) == Some(id)
                        // A tracked read must retire with its scope, even if
                        // its static name happens to equal the sink's.
                        && ((inputs.retry.is_none() && !inputs.reads.contains_key(&id))
                            || projection.is_none()
                            || !matches!(vn.value_key(id), Some(ValueKey::Proj { .. }))))
                        || (fact.predicate == PredicateKind::Equal
                            && fact.args.iter().any(
                                |arg| matches!(arg,Argument::Value(v) if inputs.value(*v)==id),
                            ))
                })
            });
            // A read through one phi and a later read through another
            // may use the same selected object. Bind the base at the
            // producing call, including for delayed guard activation.
            if let Some(root) = projection {
                let subjects = inputs.targets().expand(vn, vec![root]);
                for issue in &flow.state.unsupported {
                    if let Some((fact, _)) = withheld(issue)
                        && let Some(id) = inputs.covered(&fact, goal)
                    {
                        for &target in &goal.candidates {
                            if matches!(vn.value_key(target), Some(ValueKey::Proj { .. }))
                                && let Some(subject) = inputs.projection_base(target, id)
                                && subjects.contains(&subject)
                            {
                                scopes.insert(Some(Scope::Field(subject, target)));
                            }
                        }
                    }
                }
            }
            scopes
        };
        let equality = self.unbound.equalities.contains(site);
        if scopes.is_empty() && !equality {
            return None;
        }
        Some((
            when,
            GuardUse {
                at,
                site: site.clone(),
                cause,
                scopes,
                equality,
            },
        ))
    }

    /// Test both orientations against an actual live permission on this
    /// path. Never extend candidates, chain equalities or use a wildcard
    /// as evidence that a permission exists.
    fn missing_partner(&self, path: &Path, out: &mut Outcome) -> Result<bool, Error> {
        let mut found = false;
        for (site, at) in &path.omissions {
            let Some((guard, args)) = self.unbound.bindings.get(site) else {
                continue;
            };
            let args = path.inputs.arguments(args);
            let key = path.inputs.value(self.goal.resource);
            let relevant = path
                .other
                .keys()
                .chain(path.live.keys())
                .filter_map(|f| path.inputs.covered(f, self.goal))
                .any(|other| {
                    [(key, other), (other, key)].into_iter().any(|(x, y)| {
                        self.transfer.closure.may_establish(
                            guard,
                            &args,
                            "Equal",
                            vec![Some(Argument::Value(x)), Some(Argument::Value(y))],
                        )
                    })
                });
            if relevant {
                found = true;
                out.needs_context |= !guard.context.is_empty();
                out.taints.insert(Taint {
                    cause: UnknownCause::UnboundResource,
                    at: self.cx.location(Point::Instr(*at))?,
                    site: Some(site.clone()),
                    reached: BTreeSet::new(),
                });
            }
        }
        Ok(found)
    }

    // A joined epoch alone cannot tell whether this edge wrote the key.
    // A later write cannot change the provenance of a previously saved read.
    fn loader_access(&self, path: &mut Path, at: InstrRef, instr: &Instr, events: &InstrValues) {
        let (obj, field) = match instr {
            Instr::FieldWrite { obj, field, .. } | Instr::FieldRead { obj, field, .. } => {
                (obj, field)
            }
            _ => return,
        };
        let Some(row) = value_at(self.transfer.vn, Point::Instr(at), obj) else {
            return;
        };
        let source = path
            .loads
            .get(&row)
            .copied()
            .filter(|load| load.row && self.analysis.loaders.issue(load.site, field).is_some());
        if matches!(instr, Instr::FieldWrite { .. }) {
            if let Some(source) = source {
                // Retire this invocation, including reawaits of its promise.
                // Copies of a prior key and other invocations are independent.
                path.loads.retain(|_, l| l.alias != source.alias);
            }
        } else if let Some(key) = events.def {
            path.keys.remove(&key);
            if let Some(source) = source {
                path.keys.insert(key, source.site);
            }
        }
    }

    fn loader_issue(&self, path: &Path, out: &mut Outcome) -> Result<bool, Error> {
        let key = path.inputs.value(self.goal.resource);
        let Some(ValueKey::Proj { base, field, .. }) = self.transfer.vn.value_key(key) else {
            return Ok(false);
        };
        // A field role reads at the sink. An explicit projection reads at
        // its own instruction and can be carried independently of the row.
        let source = match self.cx.sink.resource {
            Resource::Argument { field: Some(_), .. } => {
                path.loads.get(base).filter(|l| l.row).map(|l| &l.site)
            }
            _ => path.keys.get(&self.goal.resource),
        };
        let Some(load) = source.and_then(|p| self.analysis.loaders.issue(*p, field)) else {
            return Ok(false);
        };
        out.needs_context |= load.causes.contains(&UnknownCause::ContextUnsupported);
        out.loader_causes.extend(&load.causes);
        for &cause in &load.causes {
            out.taints.insert(Taint {
                cause,
                at: self.cx.location(Point::Instr(load.at))?,
                site: Some(load.site.clone()),
                reached: BTreeSet::new(),
            });
        }
        Ok(true)
    }

    fn taint(
        &self,
        path: &mut Path,
        at: InstrRef,
        instr: &Instr,
        events: &InstrValues,
        history: &mut History,
    ) -> Result<(), Error> {
        let vn = self.transfer.vn;
        if let Instr::Call { callee, site, .. } = instr
            && let CallClass::Summary(summary) = self.transfer.calls.classify(callee)
        {
            // A helper that may establish a fact on some path, or whose
            // behavior is unknown, never yields a definitely-missing path
            // through its call.
            let causes: BTreeSet<UnknownCause> = if summary.is_unknown() {
                summary.unknown_causes.clone()
            } else if self.summary_may_cover(summary, at, instr) {
                BTreeSet::from([UnknownCause::InterproceduralNotSupported])
            } else {
                summary.unknown_causes.clone()
            };
            for cause in causes {
                history.record(
                    &BTreeSet::from([None]),
                    Taint {
                        cause,
                        at: self.cx.location(Point::Instr(at))?,
                        site: Some(site.clone()),
                        reached: BTreeSet::new(),
                    },
                );
            }
        }
        if events.clobbered.is_empty() {
            return Ok(());
        }
        let mut requires_live = false;
        let (cause, site) = match instr {
            Instr::Call { callee, site, .. } => {
                let cause = match self.transfer.calls.classify(callee) {
                    class if class.needs_context() && !matches!(class, CallClass::Guard(_)) => {
                        UnknownCause::ContextUnsupported
                    }
                    // A pure rule clobbers only through a closure it was given; see below.
                    class
                        if class.needs_context()
                            || matches!(class, CallClass::NonGuard(rule) if !rule.pure) =>
                    {
                        requires_live = true;
                        let cause = if class.needs_context() {
                            UnknownCause::ContextUnsupported
                        } else {
                            UnknownCause::MayMutation
                        };
                        for (key, facts) in &path.pending {
                            if facts.iter().all(|(fact, origins)| {
                                origins.values().all(|t| killed(vn, events, fact, t))
                            }) {
                                history.deferred.entry(*key).or_default().insert(Taint {
                                    cause,
                                    at: self.cx.location(Point::Instr(at))?,
                                    site: Some(site.clone()),
                                    reached: reached(vn, events, self.goal)
                                        .into_iter()
                                        .map(|v| vn.label(v).to_owned())
                                        .collect(),
                                });
                            }
                        }
                        if !path.live.iter().any(|(fact, origins)| {
                            origins.values().any(|t| killed(vn, events, fact, t))
                        }) {
                            return Ok(());
                        }
                        cause
                    }
                    CallClass::Opaque if matches!(callee, Callee::Dynamic(_)) => {
                        UnknownCause::DynamicCall
                    }
                    CallClass::Opaque | CallClass::Summary(_) => UnknownCause::OpaqueCall,
                    // A trusted call clobbers only when it can run a closure.
                    CallClass::Guard(_)
                    | CallClass::Loader(_)
                    | CallClass::Sink(_)
                    | CallClass::Explicit(_)
                    | CallClass::NonGuard(_)
                        if events.opaque_call || events.runs_kept =>
                    {
                        UnknownCause::OpaqueCall
                    }
                    CallClass::Guard(_)
                    | CallClass::Loader(_)
                    | CallClass::Sink(_)
                    | CallClass::Explicit(_)
                    | CallClass::NonGuard(_) => return Ok(()),
                };
                (cause, Some(site.clone()))
            }
            Instr::Await { .. } => (UnknownCause::DynamicCall, None),
            Instr::Unsupported { reason, .. } => (reason.unknown_cause(), None),
            _ => return Ok(()),
        };
        let reached = reached(vn, events, self.goal);
        if !reached.is_empty() {
            // An await can invoke an unknown thenable. Attribute only a mutation
            // loss on this scope, never expiration by the await trigger alone.
            let mutation = events.suspends.then(|| InstrValues {
                suspends: false,
                ..events.clone()
            });
            let mut scopes = path.inputs.scopes(vn, self.goal, |id| {
                if let Some(mutation) = &mutation {
                    let lost = |facts: &Facts| {
                        facts.iter().any(|(fact, origins)| {
                            path.inputs.covered(fact, self.goal) == Some(id)
                                && origins.values().any(|t| killed(vn, mutation, fact, t))
                        })
                    };
                    return (reached.contains(&self.goal.principal)
                        || affected(vn, events, id, &InvalidationKind::AliasMutation))
                        && (lost(&path.live)
                            || path.pending.iter().any(|(key, facts)| {
                                !history.deferred.contains_key(key) && lost(facts)
                            }));
                }
                if requires_live {
                    path.live.iter().any(|(fact, origins)| {
                        path.inputs.covered(fact, self.goal) == Some(id)
                            && origins.values().any(|t| killed(vn, events, fact, t))
                    })
                } else {
                    reached.contains(&self.goal.principal)
                        || affected(vn, events, id, &InvalidationKind::AliasMutation)
                }
            });
            if events.suspends {
                scopes.retain(|scope| {
                    !history
                        .active
                        .iter()
                        .any(|(active, _)| active.is_none() || active == scope)
                });
            }
            history.record(
                &scopes,
                Taint {
                    cause,
                    at: self.cx.location(Point::Instr(at))?,
                    site,
                    reached: reached
                        .into_iter()
                        .map(|id| vn.label(id).to_owned())
                        .collect(),
                },
            );
        }
        Ok(())
    }

    /// Whether some path of the helper may establish the goal fact. A root
    /// the caller cannot name matches any value.
    fn summary_may_cover(
        &self,
        summary: &crate::interproc::BehaviorSummary,
        at: InstrRef,
        instr: &Instr,
    ) -> bool {
        use crate::interproc::Root;
        use veryn_core::fact::PredicateKind;
        let Instr::Call { args, .. } = instr else {
            return true;
        };
        let vn = self.transfer.vn;
        let value = |root: &Root| match root {
            Root::Param(index) => args
                .get(*index as usize)
                .and_then(|operand| value_at(vn, Point::Instr(at), operand)),
            Root::Field(..) | Root::Const(_) | Root::Literal(_) => None,
        };
        let matches = |args: &[Option<&Root>]| {
            let [principal, action, resource] = args else {
                return true;
            };
            let principal_ok = principal
                .and_then(value)
                .is_none_or(|id| id == self.goal.principal);
            let action_ok = match action {
                Some(Root::Literal(atom)) => atom == self.goal.action,
                _ => true,
            };
            let resource_ok = resource
                .and_then(value)
                .is_none_or(|id| id == self.goal.resource || self.goal.candidates.contains(&id));
            principal_ok && action_ok && resource_ok
        };
        summary
            .may_establish
            .iter()
            .filter(|t| t.predicate == PredicateKind::Allowed)
            .any(|t| matches(&t.args.iter().map(Option::as_ref).collect::<Vec<_>>()))
            || summary
                .establishes_on_normal_exit
                .keys()
                .filter(|t| t.predicate == PredicateKind::Allowed)
                .any(|t| matches(&t.args.iter().map(Some).collect::<Vec<_>>()))
    }

    fn effects(
        &self,
        path: &mut Path,
        at: InstrRef,
        instr: &Instr,
        history: &mut History,
    ) -> Result<(), Error> {
        let vn = self.transfer.vn;
        let Some(events) = vn.instr(at) else {
            return Ok(());
        };
        let write = path.inputs.write(vn, &path.loads, events, at, instr);
        let events = write.as_ref().unwrap_or(events);
        if !events.field_writes.is_empty() {
            let keep = |scope: &Option<Scope>| match *scope {
                Some(Scope::Field(subject, target)) => {
                    !path.inputs.replaced(vn, self.goal, events, subject, target)
                }
                _ => true,
            };
            history.active.retain(|(scope, _)| keep(scope));
            for usage in path.dependencies.values_mut() {
                usage.scopes.retain(keep);
            }
            let stale = path
                .inputs
                .reads
                .iter()
                .filter_map(|(&id, &(subject, target))| {
                    (!keep(&Some(Scope::Field(subject, target)))).then_some(id)
                })
                .collect::<Vec<_>>();
            for id in stale {
                path.inputs.reads.remove(&id);
            }
            for (&id, &(subject, target)) in &path.inputs.reads {
                if id == target
                    && id != self.goal.resource
                    && let Some(ValueKey::Proj { base, field, .. }) = vn.value_key(id)
                    && path.inputs.writes_field(events, subject, *base, field)
                {
                    path.inputs.detached.insert((subject, id));
                }
            }
        } else if matches!(instr, Instr::FieldRead { .. })
            && let Some(id) = events.def
        {
            path.inputs.read_field(vn, self.goal, id);
        }
        self.taint(path, at, instr, events, history)?;
        if events.suspends || !events.clobbered.is_empty() || !events.field_writes.is_empty() {
            // Only a killed synthetic derivation with a surviving real
            // origin demonstrates loss from trigger union at a MUST join.
            if let Some(before) = self.analysis.before(Point::Instr(at)) {
                for (key, origins) in &path.live {
                    let lost = |fact: &FactKey, merged: &super::Derivations| {
                        merged.iter().any(|(origin, triggers)| {
                            matches!(origin, OriginKey::Join(_))
                                && killed(vn, events, fact, triggers)
                        })
                    };
                    let scope = if path.inputs.retry.is_some() {
                        // A concrete DM argument can still be a phi in MUST.
                        let Some(resource) = path.inputs.covered(key, self.goal) else {
                            continue;
                        };
                        if !before.facts.iter().any(|(fact, merged)| {
                            path.inputs.covered(fact, self.goal) == Some(resource)
                                && lost(fact, merged)
                        }) {
                            continue;
                        }
                        Some(Scope::Object(resource))
                    } else {
                        if !before
                            .facts
                            .get(key)
                            .is_some_and(|merged| lost(key, merged))
                        {
                            continue;
                        }
                        None
                    };
                    if origins.values().any(|t| !killed(vn, events, key, t)) {
                        history.join_loss.insert(scope);
                    }
                }
            }
            path.invalidate(vn, events, history);
            history
                .deferred
                .retain(|key, _| path.pending.contains_key(key));
        }
        self.loader_access(path, at, instr, events);
        Ok(())
    }

    fn success(
        &self,
        path: &mut Path,
        at: InstrRef,
        instr: &Instr,
        history: &mut History,
    ) -> Result<(), Error> {
        let vn = self.transfer.vn;
        let Some(dst) = vn.instr(at).and_then(|event| event.def) else {
            return Ok(());
        };
        // A failed revisit never overwrites the previous successful value.
        // The unwind entry binds Undef for the temporary, but a different
        // local can still hold a copy selected by a loop phi.
        if matches!(vn.value_key(dst),Some(ValueKey::Def(origin)) if *origin == at) {
            path.redefine(vn, dst);
            // A new successful evaluation replaces a direct definition.
            // A saved result selected through a phi has its own lifetime.
            if path.inputs.projection == Some(dst) {
                let keep = |scope: &Option<Scope>| !matches!(scope, Some(Scope::Field(base, _)) if *base == dst);
                history.active.retain(|(scope, _)| keep(scope));
                for usage in path.dependencies.values_mut() {
                    usage.scopes.retain(keep);
                }
                path.inputs.reads.retain(|_, (base, _)| *base != dst);
                path.inputs.detached.retain(|(base, _)| *base != dst);
            }
            if path.loads.remove(&dst).is_some() {
                path.name_loads();
            }
            history
                .deferred
                .retain(|key, _| path.pending.contains_key(key));
        }
        if !matches!(instr, Instr::Call { .. } | Instr::Await { .. }) {
            return Ok(());
        }

        // The shared generator runs in an empty state to distinguish a fresh
        // proof (even of the same fact) from a surviving live derivation.
        let mut gen_flow = Flow {
            pending: std::mem::take(&mut path.pending),
            projections: self
                .analysis
                .projections
                .get(&at)
                .cloned()
                .unwrap_or_default(),
            ..Flow::default()
        };
        let awaited = if let Instr::Await { src, .. } = instr {
            value_at(vn, Point::Instr(at), src).map(|id| {
                if let Some(&source) = path.loads.get(&id) {
                    path.loads.insert(
                        dst,
                        Loaded {
                            row: true,
                            ..source
                        },
                    );
                }
                path.result(id)
            })
        } else {
            None
        };
        if let Some(promise) = awaited {
            gen_flow.await_result(promise, dst);
            if let Some(usage) = path.dependencies.get(&(promise, When::Await)).cloned() {
                self.activate(path, history, &usage)?;
            }
            if let Some(usage) = path
                .dependencies
                .get(&(promise, When::AwaitThenBranch))
                .cloned()
            {
                path.dependencies.insert((dst, When::Truthy), usage);
            }
        } else {
            if self.analysis.loaders.is_loader(dst) {
                path.loads.insert(
                    dst,
                    Loaded {
                        site: dst,
                        alias: dst,
                        row: false,
                    },
                );
            }
            self.transfer.generate(
                &mut gen_flow,
                at,
                instr,
                dst,
                path.inputs.retry.is_some(),
                |id| path.inputs.binding(&path.loads, id),
            );
            if let Some((when, usage)) = self.guard_use(&path.inputs, at, instr, &gen_flow) {
                if let Some(when) = when {
                    path.dependencies.insert((dst, when), usage);
                } else {
                    self.activate(path, history, &usage)?;
                }
            }
        }
        let selected;
        let resources = if path.inputs.retry.is_some() {
            &self.possible_resources
        } else {
            selected = path.inputs.resources(vn, self.goal);
            &selected
        };
        let relevant = |fact: &FactKey, targets: &BTreeSet<ValueId>| {
            path.inputs
                .covered(fact, self.goal)
                .is_some_and(|id| targets.contains(&id) || !self.unbound.equalities.is_empty())
        };
        gen_flow.pending.retain(|_, facts| {
            facts.retain(|fact, _| relevant(fact, &self.possible_resources));
            !facts.is_empty()
        });
        path.pending = gen_flow.pending;
        let mut generated = gen_flow.state.facts.clone();
        generated.retain(|fact, _| relevant(fact, resources));
        if let Some(promise) = awaited
            && path.pending.contains_key(&(dst, When::Truthy))
            && let Some(notes) = history
                .deferred
                .get(&(promise, When::AwaitThenBranch))
                .cloned()
        {
            history.deferred.insert((dst, When::Truthy), notes);
        }
        path.establish(
            vn,
            self.goal,
            generated,
            history,
            awaited.map(|id| (id, When::Await)),
        );
        history
            .deferred
            .retain(|key, _| path.pending.contains_key(key));
        Ok(())
    }
}

#[derive(Clone)]
struct Prev {
    parent: usize,
    segment: Segment,
    rank: (u32, usize),
}

struct Node {
    block: BlockId,
    /// Finalizer context. States in different contexts never merge.
    frames: Frames,
    path: Path,
    history: History,
    prev: Option<Prev>,
}

#[derive(Default)]
struct Work {
    // Persistent chain of nonempty intervals. An exceptional edge shares
    // its successful prefix without cloning all earlier annotations.
    prefixes: Vec<(Option<usize>, Kills)>,
    nodes: Vec<Node>,
    entries: BTreeMap<BlockId, BTreeMap<StateKey, usize>>,
    queue: BTreeSet<(u32, usize)>,
}

impl Work {
    fn reaches_parent(nodes: &[Node], mut parent: usize, child: usize) -> bool {
        loop {
            if parent == child {
                return true;
            }
            let Some(prev) = &nodes[parent].prev else {
                return false;
            };
            parent = prev.parent;
        }
    }

    fn enqueue(
        &mut self,
        vn: &ValueNumbering,
        goal: &Goal<'_>,
        mut node: Node,
        limit: usize,
    ) -> Result<(), UnknownCause> {
        let Some(pos) = vn.cfg().position(node.block) else {
            return Ok(());
        };
        let from = node.prev.as_ref().map(|prev| prev.segment.block);
        let failure = match node.prev.as_ref().and_then(|p| p.segment.decision) {
            Some(Decision::RegionFailure(index)) => Some(index),
            _ => None,
        };
        node.path
            .enter(vn, goal, node.block, from, failure, &mut node.history)?;
        node.history.select(&node.path.inputs, goal);
        let entries = self.entries.entry(node.block).or_default();
        node.history
            .deferred
            .retain(|key, _| node.path.pending.contains_key(key));
        let key = (
            node.frames.clone(),
            node.path.clone(),
            node.history.deferred.keys().copied().collect(),
            node.history
                .active
                .iter()
                .map(|(scope, _)| *scope)
                .collect(),
        );
        if let Some(&id) = entries.get(&key) {
            if let (Some(old), Some(next)) = (&self.nodes[id].prev, &node.prev)
                && next.rank < old.rank
                && !Self::reaches_parent(&self.nodes, next.parent, id)
            {
                self.nodes[id].prev = node.prev;
            }
            if self.nodes[id].history.merge(node.history) {
                self.queue.insert((pos, id));
            }
        } else {
            if entries.len() >= limit {
                return Err(UnknownCause::BudgetExceeded);
            }
            let id = self.nodes.len();
            entries.insert(key, id);
            self.nodes.push(node);
            self.queue.insert((pos, id));
        }
        Ok(())
    }

    fn trace(&self, mut id: usize, last: Segment, resource: ValueId) -> Vec<Segment> {
        let mut steps = vec![last];
        while let Some(prev) = &self.nodes[id].prev {
            steps.push(prev.segment.clone());
            id = prev.parent;
        }
        for step in &mut steps {
            let mut current = Some((step.prefix, &step.interval));
            while let Some((prefix, interval)) = current {
                if let Some(at) = interval
                    .scoped_kills
                    .get(&resource)
                    .copied()
                    .or(interval.kill)
                {
                    step.kills.insert(at);
                }
                current = prefix.map(|id| {
                    let (prev, kills) = &self.prefixes[id];
                    (*prev, kills)
                });
            }
        }
        steps.reverse();
        steps
    }
}

/// Restrict propagation to the reverse slice of the sink. A back edge
/// from the sink is relevant because the same site can execute again.
pub(super) fn ancestors(vn: &ValueNumbering, sink: BlockId) -> BTreeSet<BlockId> {
    let mut seen = BTreeSet::new();
    let mut next = vec![sink];
    while let Some(block) = next.pop() {
        if seen.insert(block) {
            next.extend(vn.cfg().preds(block));
        }
    }
    seen
}

/// The implicit field can be nested below a captured reference.
fn projection_root(vn: &ValueNumbering, goal: &Goal<'_>) -> Option<ValueId> {
    let ValueKey::Proj { base, .. } = vn.value_key(goal.resource)? else {
        return None;
    };
    if !goal.candidates.contains(base) {
        return None;
    }
    let mut root = *base;
    while let Some(ValueKey::Proj { base, .. }) = vn.value_key(root) {
        root = *base;
    }
    Some(root)
}

/// A later merge or an implicit field can hide the retry phi. Walk
/// the candidate inputs and find a completion in the same strongly
/// connected component as a contributing phi. Visiting the transpose
/// in CFG reverse postorder keeps this bounded even for nested loops.
fn completion_retry(cx: &Context<'_>, vn: &ValueNumbering, selector: ValueId) -> Option<ValueId> {
    if !matches!(vn.value_key(selector), Some(ValueKey::Phi(..))) {
        return None;
    }
    let headers: BTreeSet<_> = Inputs::default()
        .expand(vn, vec![selector])
        .iter()
        .filter_map(|&id| match vn.value_key(id) {
            Some(ValueKey::Phi(block, _)) => Some(*block),
            _ => None,
        })
        .collect();
    let mut seen = BTreeSet::new();
    for &root in vn.cfg().rpo() {
        if !seen.insert(root) {
            continue;
        }
        let mut next = vec![root];
        let (mut header, mut completion, mut cycle) = (false, false, false);
        while let Some(block) = next.pop() {
            header |= headers.contains(&block);
            completion |= matches!(
                cx.function.blocks()[block.index()].terminator(),
                Terminator::Completion { .. } | Terminator::Region { .. }
            );
            for &pred in vn.cfg().preds(block) {
                cycle |= pred == block;
                if seen.insert(pred) {
                    cycle = true;
                    next.push(pred);
                }
            }
        }
        if cycle && completion && header {
            return Some(selector);
        }
    }
    None
}

/// Exclusive end of work that can reach another observation. A region
/// may retry only via its early failures, leaving its suffix irrelevant.
pub(super) fn relevant_end(body: &veryn_core::ir::Block, relevant: &BTreeSet<BlockId>) -> usize {
    match body.terminator() {
        Terminator::Region {
            marks,
            normal,
            unwind,
        } if !relevant.contains(normal) => {
            if relevant.contains(unwind) {
                marks.last().map_or(0, |&i| i as usize + 1)
            } else {
                0
            }
        }
        term if term.successors().iter().any(|b| relevant.contains(b)) => body.instrs().len() + 1,
        _ => 0,
    }
}

pub(super) fn solve(
    cx: &Context<'_>,
    analysis: &must::Analysis,
    goal: &Goal<'_>,
    mut limits: Limits,
    unbound: &Omissions<'_>,
) -> Result<Result<Outcome, UnknownCause>, Error> {
    let vn = &analysis.values;
    let solver = Solver {
        cx,
        analysis,
        goal,
        unbound,
        possible_resources: Inputs::default().resources(vn, goal),
        transfer: Transfer {
            function: cx.function,
            vn,
            calls: CallModel::with_summaries(cx.policy, cx.summaries),
            closure: Closure::new(cx.policy),
            judge: analysis.judge,
        },
    };
    let sink = cx.sink.at;
    let relevant = ancestors(vn, sink.block);
    let mut work = Work::default();
    let mut path = Path::default();
    let projection = projection_root(vn, goal);
    path.inputs.retry = completion_retry(cx, vn, projection.unwrap_or(goal.resource));
    path.inputs.projection = projection;
    let mut finally = Finally::new(cx.function, limits.max_finally_contexts);
    let entry = Node {
        block: cx.function.entry(),
        frames: Frames::new(),
        path,
        history: History::default(),
        prev: None,
    };
    if let Err(cause) = work.enqueue(vn, goal, entry, limits.max_dm_states) {
        return Ok(Err(cause));
    }
    let mut out = Outcome::default();
    let mut missing = BTreeMap::new();
    let mut sink_states = BTreeSet::new();
    let mut all_live = true;
    while let Some((pos, id)) = work.queue.pop_first() {
        let node = &work.nodes[id];
        let block = node.block;
        let frames = node.frames.clone();
        let body = &cx.function.blocks()[block.index()];
        let mut path = node.path.clone();
        let mut history = node.history.clone();
        let mut segment = Segment {
            block,
            decision: None,
            kills: BTreeSet::new(),
            prefix: None,
            interval: Kills::default(),
        };
        let mut completion = None;
        let term = body.terminator();
        let targets = term.successors();
        let end = relevant_end(body, &relevant);
        let stop = block == sink.block && end <= sink.index as usize;
        let transfers = if stop { sink.index as usize } else { end };
        if let Err(cause) = limits.transfers.charge(transfers) {
            return Ok(Err(cause));
        }
        for (index, instr) in body.instrs().iter().enumerate() {
            let at = InstrRef {
                block,
                index: index as u32,
            };
            if at == sink {
                let loader_issue = solver.loader_issue(&path, &mut out)?;
                let resource = path.inputs.scope(goal);
                let tainted = history.observe(resource, &mut out);
                let covered = match path.coverage(vn, goal) {
                    Coverage::Bound(live) => live,
                    Coverage::Scoped(scopes) => scopes.contains(&resource),
                };
                if !covered {
                    all_live = false;
                    let partner = solver.missing_partner(&path, &mut out)?;
                    if !tainted && !partner && !loader_issue {
                        missing.insert(id, segment.clone());
                    }
                }
                sink_states.insert((path.clone(), loader_issue || tainted));
                if stop {
                    break;
                }
            }
            let live = path.coverage(vn, goal);
            // A failed field write stores nothing: its unwind edge leaves
            // from the path before the write's effects.
            let unstored = (body.completes(index) && matches!(instr, Instr::FieldWrite { .. }))
                .then(|| (path.clone(), history.clone()));
            solver.effects(&mut path, at, instr, &mut history)?;
            if body.completes(index) {
                let Terminator::Region { unwind, .. } = term else {
                    completion = Some((at, instr, live, unstored));
                    break;
                };
                if relevant.contains(unwind) {
                    let (mut failed, mut causes) =
                        unstored.unwrap_or_else(|| (path.clone(), history.clone()));
                    if let Instr::Await { src, .. } = instr
                        && let Some(promise) = value_at(vn, Point::Instr(at), src)
                    {
                        failed.reject(&mut causes, promise);
                    }
                    let mut prefix = segment.clone();
                    prefix.decision = Some(Decision::RegionFailure(at.index));
                    prefix
                        .interval
                        .record_kills(at, &live, failed.coverage(vn, goal));
                    let context = match finally.edge(&frames, term, *unwind) {
                        Ok(Some(context)) => context,
                        // A failure edge is ordinary; never drop it silently.
                        Ok(None) => return Ok(Err(UnknownCause::UnsupportedConstruct)),
                        Err(cause) => return Ok(Err(cause)),
                    };
                    let next = Node {
                        block: *unwind,
                        frames: context,
                        path: failed,
                        history: causes,
                        prev: Some(Prev {
                            parent: id,
                            segment: prefix,
                            rank: (pos, index + 1),
                        }),
                    };
                    if let Err(cause) = work.enqueue(vn, goal, next, limits.max_dm_states) {
                        return Ok(Err(cause));
                    }
                }
                if !stop && index + 1 == end {
                    break;
                }
            }
            solver.success(&mut path, at, instr, &mut history)?;
            segment
                .interval
                .record_kills(at, &live, path.coverage(vn, goal));
            if body.completes(index)
                && (segment.interval.kill.is_some() || !segment.interval.scoped_kills.is_empty())
            {
                let previous = segment.prefix.replace(work.prefixes.len());
                work.prefixes
                    .push((previous, std::mem::take(&mut segment.interval)));
            }
        }
        if stop || end <= body.instrs().len() {
            continue;
        }
        for (edge, target) in targets.into_iter().enumerate() {
            if edge != 0 && matches!(term, Terminator::Region { .. }) {
                continue;
            }
            if !relevant.contains(&target) {
                continue;
            }
            // Only the current context's continuation is a real path.
            let context = match finally.edge(&frames, term, target) {
                Ok(Some(context)) => context,
                Ok(None) => continue,
                Err(cause) => return Ok(Err(cause)),
            };
            let normal = edge == 0;
            let (mut successor, mut causes) = match &completion {
                Some((_, _, _, Some(unstored))) if !normal => unstored.clone(),
                _ => (path.clone(), history.clone()),
            };
            let mut segment = segment.clone();
            if let Some((at, instr, ref live, _)) = completion {
                segment.decision = Some(Decision::Completion { at, normal });
                if normal {
                    solver.success(&mut successor, at, instr, &mut causes)?;
                } else if let Instr::Await { src, .. } = instr
                    && let Some(id) = value_at(vn, Point::Instr(at), src)
                {
                    successor.reject(&mut causes, id);
                }
                // Normal generation can mask a kill on the unwind edge.
                segment
                    .interval
                    .record_kills(at, live, successor.coverage(vn, goal));
            } else if let Terminator::Branch { cond, .. } = term {
                segment.decision = Some(Decision::Branch(edge == 0));
                if edge == 0
                    && let Some(test) =
                        value_at(vn, Point::Terminator(block), cond).map(|id| path.result(id))
                {
                    if let Some(usage) = path.dependencies.get(&(test, When::Truthy)) {
                        solver.activate(&mut successor, &mut causes, usage)?;
                    }
                    if let Some(facts) = path.pending.get(&(test, When::Truthy)) {
                        successor.establish(
                            vn,
                            goal,
                            facts.clone(),
                            &mut causes,
                            Some((test, When::Truthy)),
                        );
                    }
                }
            }
            match term {
                Terminator::EnterFinally { kind, .. } => {
                    segment.decision = Some(Decision::Finally {
                        enter: true,
                        kind: *kind,
                    });
                }
                Terminator::ExitFinally { .. } => {
                    // `edge` succeeded, so the top frame is this body's.
                    let Some(kind) = frames.last().and_then(|(_, resume)| finally.kind(*resume))
                    else {
                        return Ok(Err(UnknownCause::UnsupportedConstruct));
                    };
                    segment.decision = Some(Decision::Finally { enter: false, kind });
                }
                _ => {}
            }
            let prev = Prev {
                parent: id,
                segment,
                rank: (pos, edge),
            };
            let next = Node {
                block: target,
                frames: context,
                path: successor,
                history: causes,
                prev: Some(prev),
            };
            if let Err(cause) = work.enqueue(vn, goal, next, limits.max_dm_states) {
                return Ok(Err(cause));
            }
        }
    }
    out.max_states = work
        .entries
        .values()
        .map(BTreeMap::len)
        .max()
        .unwrap_or_default();
    out.sink_states = sink_states.len();
    if let Some((&id, last)) = missing
        .iter()
        .min_by_key(|(id, _)| work.nodes[**id].prev.as_ref().map(|p| p.rank))
    {
        let resource = work.nodes[id].path.inputs.scope(goal);
        out.missing = Some(work.trace(id, last.clone(), resource));
    }
    out.join_loss &= all_live && !sink_states.is_empty();
    Ok(Ok(out))
}

#[cfg(test)]
#[path = "completion.rs"]
mod completion;
