//! Definite-missing analysis for one bound obligation. A work item is a
//! reachable (block, semantic state). Predecessors, locations and particular
//! causes are annotations, so alternate explanations do not spend state slots.

use std::collections::{BTreeMap, BTreeSet};

use veryn_core::evidence::{Location, UnknownCause};
use veryn_core::fact::{InvalidationKind, PredicateKind};
use veryn_core::id::SiteKey;
use veryn_core::ir::{BlockId, Callee, Instr, InstrRef, Point, Terminator};

use super::closure::Closure;
use super::compile::{Context, Error, Goal, Resource};
use super::loader::Loaders;
use super::transfer::{
    CallClass, CallModel, Flow, Pending, Transfer, When, affected, killed, killed_with, value_at,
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

/// One segment of an entry-rooted path. The final segment stops at the sink.
#[derive(Clone, Debug)]
pub(super) struct Segment {
    pub block: BlockId,
    pub branch: Option<bool>,
    pub kill: Option<InstrRef>,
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

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Path {
    live: Facts,
    pending: Pending,
    dependencies: BTreeMap<ResultKey, GuardUse>,
    inputs: Inputs,
    // Promises whose key was definitely replaced on this path, plus the
    // projection ids of saved reads made after that replacement.
    replaced: BTreeSet<ValueId>,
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

/// A dependency is separate from a proof. It may wait for its own
/// promise or truthy edge even when the guard generated no facts.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct GuardUse {
    at: InstrRef,
    site: SiteKey,
    cause: UnknownCause,
    scopes: BTreeSet<Option<ValueId>>,
    equality: bool,
}

/// An incoming edge selects one value for each phi. Keep that selection
/// separate from MUST, whose facts still refer to the original VN ids.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Inputs(BTreeMap<ValueId, ValueId>);

impl Inputs {
    fn value(&self, id: ValueId) -> ValueId {
        self.0.get(&id).copied().unwrap_or(id)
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
        let mut resources = BTreeSet::new();
        let mut stack: Vec<_> = goal.candidates.iter().copied().collect();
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
    ) -> BTreeSet<Option<ValueId>> {
        let key = self.value(goal.resource);
        let direct = goal.candidates.iter().any(|id| {
            let v = self.value(*id);
            !matches!(vn.value_key(v), Some(ValueKey::Phi(..))) && applies(v)
        });
        if !matches!(vn.value_key(key), Some(ValueKey::Phi(..))) {
            return if direct {
                BTreeSet::from([None])
            } else {
                BTreeSet::new()
            };
        }
        self.resources(vn, goal)
            .into_iter()
            .filter(|id| {
                !matches!(vn.value_key(*id), Some(ValueKey::Phi(..))) && (direct || applies(*id))
            })
            .map(Some)
            .collect()
    }

    fn guarded(
        &self,
        vn: &ValueNumbering,
        goal: &Goal<'_>,
        facts: &Facts,
    ) -> BTreeSet<Option<ValueId>> {
        self.scopes(vn, goal, |id| {
            facts.keys().any(|f| self.covered(f, goal) == Some(id))
        })
    }

    /// VN includes every phi-connected base for a possible write. For a
    /// definite kill retain only aliases of the operand on this edge.
    fn write(
        &self,
        vn: &ValueNumbering,
        loaders: &Loaders,
        events: &InstrValues,
        at: InstrRef,
        instr: &Instr,
    ) -> Option<InstrValues> {
        let Instr::FieldWrite { obj, field, .. } = instr else {
            return None;
        };
        let base = value_at(vn, Point::Instr(at), obj)?;
        let mut field_writes = BTreeSet::from([(self.value(base), field.clone())]);
        let source = |row| loaders.source(row, |id| self.value(id));
        if let Some(promise) = source(base) {
            field_writes.extend(
                events
                    .field_writes
                    .iter()
                    .filter(|(row, _)| source(*row) == Some(promise))
                    .cloned(),
            );
        }
        Some(InstrValues {
            field_writes,
            ..events.clone()
        })
    }
}

type ResultKey = (ValueId, When);
type StateKey = (Path, BTreeSet<ResultKey>, BTreeSet<Option<ValueId>>);

/// Pending results may be invalidated by an impure non-guard before any
/// permission is live. Their sites matter only if the result is used.
#[derive(Clone, Default)]
struct History {
    active: BTreeSet<(Option<ValueId>, Taint)>,
    deferred: BTreeMap<ResultKey, BTreeSet<Taint>>,
    needs_context: bool,
}

impl History {
    fn merge(&mut self, incoming: Self) -> bool {
        let count = self.active.len();
        self.active.extend(incoming.active);
        let mut changed =
            self.active.len() != count || (incoming.needs_context && !self.needs_context);
        self.needs_context |= incoming.needs_context;
        for (key, notes) in incoming.deferred {
            let existing = self.deferred.entry(key).or_default();
            let count = existing.len();
            existing.extend(notes);
            changed |= count != existing.len();
        }
        changed
    }

    fn record(&mut self, scopes: &BTreeSet<Option<ValueId>>, cause: Taint) {
        for scope in scopes {
            self.needs_context |=
                scope.is_none() && cause.cause == UnknownCause::ContextUnsupported;
            self.active.insert((*scope, cause.clone()));
        }
    }

    fn select(&mut self, inputs: &Inputs, goal: &Goal<'_>) {
        if let Some(bound) = inputs.0.get(&goal.resource) {
            for (scope, note) in std::mem::take(&mut self.active) {
                if scope.is_none_or(|v| v == *bound) {
                    self.needs_context |= note.cause == UnknownCause::ContextUnsupported;
                    self.active.insert((None, note));
                }
            }
        }
    }
}

fn mentions(vn: &ValueNumbering, mut id: ValueId, fresh: ValueId) -> bool {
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

impl Path {
    fn enter(
        &mut self,
        vn: &ValueNumbering,
        goal: &Goal<'_>,
        block: BlockId,
        from: Option<BlockId>,
    ) {
        let Some(values) = vn.block(block) else {
            return;
        };
        // Resolve all right-hand sides in the predecessor before replacing
        // any bindings. In a loop several phis can refer to each other.
        let selected: Vec<_> = values
            .phis
            .iter()
            .filter_map(|phi| {
                let incoming = phi.inputs.iter().find(|i| i.from == from)?;
                Some((phi.value, self.inputs.value(incoming.value)))
            })
            .collect();
        for phi in &values.phis {
            self.redefine(vn, phi.value);
        }
        self.inputs.0.extend(selected);
        let inputs = &self.inputs;
        let bound: BTreeSet<_> = values.entry.iter().map(|id| inputs.value(*id)).collect();
        self.pending.retain(|(id, _), _| bound.contains(id));
        self.dependencies.retain(|(id, _), _| bound.contains(id));
        if !values.phis.is_empty() {
            let resources = inputs.resources(vn, goal);
            let retain =
                |fact: &FactKey, _: &mut super::Derivations| inputs.matches(fact, goal, &resources);
            self.live.retain(retain);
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
        self.replaced.retain(|id| !mentions(vn, *id, fresh));
        forget(&mut self.live);
        forget(&mut self.other);
        self.dependencies
            .retain(|(id, _), _| !mentions(vn, *id, fresh));
        self.pending.retain(|(id, _), facts| {
            forget(facts);
            !mentions(vn, *id, fresh) && !facts.is_empty()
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
            let resources = self.inputs.resources(vn, goal);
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
        let remove = |facts: &mut Facts| {
            facts.retain(|fact, origins| {
                origins.retain(|_, triggers| {
                    if events.field_writes.is_empty() {
                        !killed(vn, events, fact, triggers)
                    } else {
                        !killed_with(vn, events, fact, triggers, |id| inputs.value(id))
                    }
                });
                !origins.is_empty()
            })
        };
        // Possible mutation is not evidence that a live proof is absent.
        // It can, however, make a deferred result unsafe to establish later.
        if events.clobbered.is_empty() {
            remove(&mut self.live);
            remove(&mut self.other);
        }
        self.pending.retain(|key, facts| {
            if !events.clobbered.is_empty() && history.deferred.contains_key(key) {
                return true;
            }
            if !events.suspends || key.1 == When::Truthy {
                remove(facts);
            }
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
        let mut cause = UnknownCause::ContextUnsupported;
        let scopes = if let Some((_, args)) = self.unbound.bindings.get(site) {
            if guard.context.is_empty() {
                cause = UnknownCause::UnboundResource;
            }
            let args = inputs.arguments(args);
            inputs.scopes(vn, goal, |id| {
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
            inputs.scopes(vn, goal, |id| {
                flow.state.unsupported.iter().any(|issue| {
                    let Unsupported::Context { fact, .. } = issue else {
                        return false;
                    };
                    inputs.covered(fact, goal) == Some(id)
                        || (fact.predicate == PredicateKind::Equal
                            && fact.args.iter().any(
                                |arg| matches!(arg,Argument::Value(v) if inputs.value(*v)==id),
                            ))
                })
            })
        };
        let equality = self.unbound.equalities.contains(site);
        if scopes.is_empty() && !equality {
            return None;
        }
        Some((
            When::for_guard(guard.kind),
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
        let Some((promise, _)) = self
            .analysis
            .loaders
            .issues(row, field, |id| path.inputs.value(id))
        else {
            return;
        };
        if matches!(instr, Instr::FieldWrite { .. }) {
            path.replaced.insert(promise);
        } else if let Some(key) = events.def {
            if path.replaced.contains(&promise) {
                path.replaced.insert(key);
            } else {
                path.replaced.remove(&key);
            }
        }
    }

    // The value, its base, and the promise itself may each be selected
    // by a different phi. Resolve them only on the path reaching the sink.
    fn loader_issue(&self, path: &Path, out: &mut Outcome) -> Result<bool, Error> {
        let key = path.inputs.value(self.goal.resource);
        let Some(ValueKey::Proj { base, field, .. }) = self.transfer.vn.value_key(key) else {
            return Ok(false);
        };
        let Some((promise, load)) = self
            .analysis
            .loaders
            .issues(*base, field, |id| path.inputs.value(id))
        else {
            return Ok(false);
        };
        // A field role reads at the sink. Other roles use the value at the
        // original read, even if the row was subsequently overwritten.
        let implicit = matches!(
            self.cx.sink.resource,
            Resource::Argument { field: Some(_), .. }
        );
        if path
            .replaced
            .contains(&if implicit { promise } else { key })
        {
            return Ok(false);
        }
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
                    class if class.needs_context() || matches!(class, CallClass::NonGuard(_)) => {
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
                    CallClass::Opaque => UnknownCause::OpaqueCall,
                    _ => return Ok(()),
                };
                (cause, Some(site.clone()))
            }
            Instr::Unsupported { reason, .. } => (reason.unknown_cause(), None),
            _ => return Ok(()),
        };
        let reached = reached(vn, events, self.goal);
        if !reached.is_empty() {
            let scopes = path.inputs.scopes(vn, self.goal, |id| {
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

    fn step(
        &self,
        path: &mut Path,
        at: InstrRef,
        instr: &Instr,
        history: &mut History,
        join_loss: &mut bool,
    ) -> Result<(), Error> {
        let vn = self.transfer.vn;
        let Some(events) = vn.instr(at) else {
            return Ok(());
        };
        self.loader_access(path, at, instr, events);
        let write = path
            .inputs
            .write(vn, &self.analysis.loaders, events, at, instr);
        let events = write.as_ref().unwrap_or(events);
        self.taint(path, at, instr, events, history)?;
        if events.suspends || !events.clobbered.is_empty() || !events.field_writes.is_empty() {
            // Only a killed synthetic derivation with a surviving real
            // origin demonstrates loss from trigger union at a MUST join.
            if let Some(before) = self.analysis.before(Point::Instr(at)) {
                *join_loss |= path.live.iter().any(|(key, origins)| {
                    before.facts.get(key).is_some_and(|merged| {
                        merged.iter().any(|(origin, triggers)| {
                            matches!(origin, OriginKey::Join(_))
                                && killed(vn, events, key, triggers)
                        })
                    }) && origins
                        .values()
                        .any(|triggers| !killed(vn, events, key, triggers))
                });
            }
            path.invalidate(vn, events, history);
            history
                .deferred
                .retain(|key, _| path.pending.contains_key(key));
        }
        let Some(dst) = events.def else { return Ok(()) };
        if matches!(vn.value_key(dst),Some(ValueKey::Def(origin)) if *origin == at) {
            path.redefine(vn, dst);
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
            value_at(vn, Point::Instr(at), src).map(|id| path.inputs.value(id))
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
            self.transfer
                .generate(&mut gen_flow, at, instr, dst, |id| path.inputs.value(id));
            if let Some((when, usage)) = self.guard_use(&path.inputs, at, instr, &gen_flow) {
                if let Some(when) = when {
                    path.dependencies.insert((dst, when), usage);
                } else {
                    self.activate(path, history, &usage)?;
                }
            }
        }
        let resources = path.inputs.resources(vn, self.goal);
        let relevant = |fact: &FactKey, _: &mut super::Derivations| {
            path.inputs.matches(fact, self.goal, &resources)
                || (!self.unbound.equalities.is_empty()
                    && path.inputs.covered(fact, self.goal).is_some())
        };
        gen_flow.pending.retain(|_, facts| {
            facts.retain(relevant);
            !facts.is_empty()
        });
        path.pending = gen_flow.pending;
        let mut generated = gen_flow.state.facts.clone();
        generated.retain(relevant);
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
    path: Path,
    history: History,
    prev: Option<Prev>,
}

#[derive(Default)]
struct Work {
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
        node.path.enter(vn, goal, node.block, from);
        node.history.select(&node.path.inputs, goal);
        let entries = self.entries.entry(node.block).or_default();
        node.history
            .deferred
            .retain(|key, _| node.path.pending.contains_key(key));
        let key = (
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

    fn trace(&self, mut id: usize, last: Segment) -> Vec<Segment> {
        let mut steps = vec![last];
        while let Some(prev) = &self.nodes[id].prev {
            steps.push(prev.segment.clone());
            id = prev.parent;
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
        transfer: Transfer {
            vn,
            calls: CallModel::new(cx.policy),
            closure: Closure::new(cx.policy),
        },
    };
    let sink = cx.sink.at;
    let relevant = ancestors(vn, sink.block);
    let mut work = Work::default();
    let entry = Node {
        block: cx.function.entry(),
        path: Path::default(),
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
        let body = &cx.function.blocks()[block.index()];
        let mut path = node.path.clone();
        let mut history = node.history.clone();
        let mut segment = Segment {
            block,
            branch: None,
            kill: None,
        };
        let term = body.terminator();
        let targets = term.successors();
        let stop = block == sink.block && !targets.iter().any(|target| relevant.contains(target));
        let transfers = if stop {
            sink.index as usize
        } else {
            body.instrs().len() + 1
        };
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
                if path.live.is_empty() {
                    all_live = false;
                    let partner = solver.missing_partner(&path, &mut out)?;
                    if history.active.is_empty() && !partner && !loader_issue {
                        missing.insert(id, segment.clone());
                    }
                }
                out.taints
                    .extend(history.active.iter().map(|(_, note)| note.clone()));
                out.needs_context |= history.needs_context;
                sink_states.insert((path.clone(), loader_issue || !history.active.is_empty()));
                if stop {
                    break;
                }
            }
            let live = !path.live.is_empty();
            solver.step(&mut path, at, instr, &mut history, &mut out.join_loss)?;
            if live && path.live.is_empty() {
                segment.kill = Some(at);
            }
        }
        if stop {
            continue;
        }
        for (edge, target) in targets.into_iter().enumerate() {
            if !relevant.contains(&target) {
                continue;
            }
            let mut successor = path.clone();
            let mut causes = history.clone();
            if let Terminator::Branch { cond, .. } = term {
                segment.branch = Some(edge == 0);
                if edge == 0
                    && let Some(test) =
                        value_at(vn, Point::Terminator(block), cond).map(|id| path.inputs.value(id))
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
            let prev = Prev {
                parent: id,
                segment: segment.clone(),
                rank: (pos, edge),
            };
            let next = Node {
                block: target,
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
        out.missing = Some(work.trace(id, last.clone()));
    }
    out.join_loss &= all_live && !sink_states.is_empty();
    Ok(Ok(out))
}
