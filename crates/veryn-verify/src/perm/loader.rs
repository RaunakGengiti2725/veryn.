//! A loader describes a key on the fulfilled row. It has no guard
//! semantics. Only the exact promise can introduce an equality, while
//! any possible alias of its result can invalidate it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use veryn_core::evidence::UnknownCause;
use veryn_core::fact::{InvalidationKind, PredicateKind};
use veryn_core::id::SiteKey;
use veryn_core::ir::{Callee, Field, FunctionIr, Instr, InstrRef, Point};

use super::closure::triggers;
use super::compile::{LoaderSpreads, Resource};
use super::transfer::{CallClass, CallModel, Flow, affected, value_at};
use super::{Argument, FactKey, OriginKey, Triggers, Unsupported};
use crate::policy::{Policy, PolicyRule};
use crate::vn::{ValueId, ValueKey, ValueNumbering};

#[derive(Clone, Debug)]
pub(super) struct Load {
    pub at: InstrRef,
    pub site: SiteKey,
    field: Field,
    argument: Option<ValueId>,
    pub causes: BTreeSet<UnknownCause>,
    // Possible aliases are used for kills. Gen requires an exact source.
    keys: BTreeMap<ValueId, ValueId>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Loaders {
    calls: BTreeMap<ValueId, Load>,
    awaits: BTreeMap<ValueId, ValueId>,
    triggers: Triggers,
}

/// All declarations for this exact table must agree. A conditional rule
/// alone cannot supply an unconditional key.
pub(super) fn key<'a>(policy: &'a Policy, table: &str) -> Option<(&'a str, bool)> {
    let mut entries = policy.sinks().iter().filter_map(|sink| {
        let column = &sink.tables.get(table)?.key;
        Some((column.as_str(), sink.unsupported_cause().is_some()))
    });
    let (name, mut conditional) = entries.next()?;
    for (other, guarded) in entries {
        if other != name {
            return None;
        }
        conditional &= guarded;
    }
    Some((name, conditional))
}

impl Loaders {
    pub fn new(
        function: &FunctionIr,
        policy: &Policy,
        model: &CallModel<'_>,
        vn: &mut ValueNumbering,
        resource: Option<&Resource>,
        spreads: Option<&LoaderSpreads<'_>>,
    ) -> Self {
        let mut result = Self::default();
        if policy.loaders().is_empty() {
            return result;
        }
        let Some(equal) = policy.predicate("Equal") else {
            return result;
        };
        result.triggers = triggers(equal);
        for &block in vn.cfg().rpo() {
            let body = &function.blocks()[block.index()];
            for (index, instr) in body.instrs().iter().enumerate() {
                let at = InstrRef {
                    block,
                    index: index as u32,
                };
                let Some(dst) = vn.instr(at).and_then(|event| event.def) else {
                    continue;
                };
                if let Instr::Await { src, .. } = instr
                    && let Some(promise) = value_at(vn, Point::Instr(at), src)
                {
                    result.awaits.insert(dst, promise);
                }
                let Instr::Call {
                    site, callee, args, ..
                } = instr
                else {
                    continue;
                };
                let (loader, shifted, opaque) = match model.classify(callee) {
                    CallClass::Loader(rule) => (rule, false, false),
                    CallClass::Opaque if matches!(callee, Callee::Opaque { .. }) => {
                        let Some(&(rule, shifted)) = spreads.and_then(|map| map.get(site)) else {
                            continue;
                        };
                        (rule, shifted, true)
                    }
                    _ => continue,
                };
                let row = &loader.returns_row;
                let Some((name, conditional)) = key(policy, &row.table) else {
                    continue;
                };
                if let Some(Resource::SqlKey { table, column, .. }) = resource
                    && (table != &row.table || column != name)
                {
                    continue;
                }
                let argument = args
                    .get(row.key_arg as usize)
                    .and_then(|arg| value_at(vn, Point::Instr(at), arg))
                    .filter(|id| {
                        !shifted && !matches!(vn.value_key(*id), Some(ValueKey::Undef(_)))
                    });
                let mut causes = BTreeSet::new();
                if argument.is_none() {
                    causes.insert(UnknownCause::UnboundResource);
                }
                if conditional
                    || loader.unsupported_cause().is_some()
                    || equal.unsupported_cause().is_some()
                {
                    causes.insert(UnknownCause::ContextUnsupported);
                }
                // A closure given to the loader may get the row and change it
                // before the handler does, so the row's key is not known.
                if causes.is_empty()
                    && !opaque
                    && vn.instr(at).is_some_and(|events| events.opaque_call)
                {
                    causes.insert(UnknownCause::OpaqueCall);
                }
                // Even a later spread makes the emitted call opaque. Its
                // indexed identity can diagnose context but never prove a link.
                if opaque && causes.is_empty() {
                    continue;
                }
                result.calls.insert(
                    dst,
                    Load {
                        site: site.clone(),
                        at,
                        field: Field::new(name),
                        argument,
                        causes,
                        keys: BTreeMap::new(),
                    },
                );
            }
        }
        for &row in result.awaits.keys() {
            let sources: Vec<_> = vn.row_sources(row).collect();
            for promise in sources {
                if let Some(load) = result.calls.get_mut(&promise)
                    && load.causes.is_empty()
                    && let Some(projection) = vn.initial_projection(row, &load.field)
                {
                    load.keys.insert(row, projection);
                }
            }
        }
        result
    }

    /// DM binds the selected promise at fulfillment. A later use of
    /// the same await site can select a different promise.
    pub fn is_loader(&self, promise: ValueId) -> bool {
        self.calls.contains_key(&promise)
    }

    pub fn issue(&self, promise: ValueId, field: &Field) -> Option<&Load> {
        let load = self.calls.get(&promise)?;
        (field == &load.field && !load.causes.is_empty()).then_some(load)
    }

    pub fn invalidate(&self, flow: &mut Flow, vn: &ValueNumbering, at: InstrRef) {
        if self.calls.is_empty() {
            return;
        }
        let Some(event) = vn.instr(at) else { return };
        if !event.clobbered.is_empty() || !event.field_writes.is_empty() {
            // Even when a custom trigger preserves an old saved key, a
            // new await cannot link the current field to its previous value.
            flow.loaders.retain(|promise| {
                let load = &self.calls[promise];
                let changed = |id| {
                    self.triggers
                        .iter()
                        .any(|trigger| affected(vn, event, id, trigger))
                };
                !event.clobbered.contains(promise)
                    && !load.argument.is_some_and(changed)
                    && !load.keys.iter().any(|(&row, &projection)| {
                        event.clobbered.contains(&row)
                            || event.field_writes.contains(&(row, load.field.clone()))
                            || changed(projection)
                    })
            });
        }
    }

    pub fn generate(&self, flow: &mut Flow, vn: &ValueNumbering, at: InstrRef, dst: ValueId) {
        if self.calls.is_empty() {
            return;
        }
        if let Some(load) = self.calls.get(&dst) {
            if load.at != at {
                return;
            }
            if load.causes.is_empty() && !load.keys.is_empty() {
                flow.loaders.insert(dst);
            } else if !load.causes.is_empty() {
                Arc::make_mut(&mut flow.state)
                    .unsupported
                    .insert(Unsupported::LoaderKey {
                        site: load.site.clone(),
                    });
            }
            return;
        }
        if !vn.instr(at).is_some_and(|event| event.suspends) {
            return;
        }
        let Some(&promise) = self.awaits.get(&dst) else {
            return;
        };
        let active = flow.loaders.contains(&promise);
        // Any alternative may have been consumed by this suspension.
        // Only the exact, previously active source can generate a fact.
        if self.triggers.contains(&InvalidationKind::Await) {
            for source in vn.row_sources(dst) {
                flow.loaders.remove(&source);
            }
        }
        if !active {
            return;
        }
        let load = &self.calls[&promise];
        let (Some(arg), Some(&projection)) = (load.argument, load.keys.get(&dst)) else {
            return;
        };
        let fact = FactKey {
            predicate: PredicateKind::Equal,
            args: vec![Argument::Value(projection), Argument::Value(arg)],
        };
        Arc::make_mut(&mut flow.state)
            .facts
            .entry(fact)
            .or_default()
            .insert(OriginKey::Loader(load.site.clone()), self.triggers.clone());
    }
}
