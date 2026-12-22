//! Closure of a single guard. Policy rules have exactly one premise and the
//! predicate graph is acyclic. Closing only the new derivation avoids reviving
//! a killed fact from an old premise when an unrelated guard fires.

use std::collections::{BTreeMap, BTreeSet};

use veryn_core::fact::{InvalidationKind, PredicateKind};
use veryn_core::id::SiteKey;

use super::{Argument, FactKey, OriginKey, State, Triggers, Unsupported};
use crate::policy::{BuiltinPredicate, Guard, Implication, Policy, PolicyRule, Term, Trigger};
use crate::vn::ValueId;

pub(super) fn triggers(info: &crate::policy::PredicateInfo) -> Triggers {
    info.invalidated_by
        .iter()
        .map(|trigger| match trigger {
            Trigger::AliasMutation => InvalidationKind::AliasMutation,
            Trigger::Await => InvalidationKind::Await,
            Trigger::FieldWrite(field) => InvalidationKind::FieldWrite(field.clone()),
        })
        .collect()
}

fn predicate(name: &str) -> PredicateKind {
    match BuiltinPredicate::from_name(name) {
        Some(BuiltinPredicate::Allowed) => PredicateKind::Allowed,
        Some(BuiltinPredicate::Authenticated) => PredicateKind::Authenticated,
        Some(BuiltinPredicate::MemberOf) => PredicateKind::MemberOf,
        Some(BuiltinPredicate::Equal) => PredicateKind::Equal,
        Some(BuiltinPredicate::WithinRoot) => PredicateKind::WithinRoot,
        Some(BuiltinPredicate::InTx) => PredicateKind::InTx,
        None => PredicateKind::Custom(name.to_owned()),
    }
}

/// Match a whole premise, including constants and repeated variables.
fn apply(
    rule: &Implication,
    args: &[Argument],
    select: impl Fn(ValueId) -> ValueId,
) -> Option<Vec<Argument>> {
    if rule.from.args.len() != args.len() {
        return None;
    }
    let mut bindings = BTreeMap::new();
    for (term, arg) in rule.from.args.iter().zip(args) {
        match term {
            Term::Const(text) if matches!(arg, Argument::Const(actual) if actual == text) => {}
            Term::Var(name) => {
                let previous = bindings.insert(name, arg);
                // Compare the selected inputs, retaining the original
                // handles in facts for defining-point invalidation.
                if previous.is_some_and(|bound| match (bound, arg) {
                    (Argument::Value(x), Argument::Value(y)) => select(*x) != select(*y),
                    _ => bound != arg,
                }) {
                    return None;
                }
            }
            _ => return None,
        }
    }
    rule.to
        .args
        .iter()
        .map(|term| match term {
            Term::Var(name) => bindings.get(name).copied().cloned(),
            Term::Const(text) => Some(Argument::Const(text.clone())),
        })
        .collect()
}

pub(super) struct Closure<'a> {
    policy: &'a Policy,
    rules: Vec<&'a Implication>,
    actions: BTreeSet<&'a str>,
}

impl<'a> Closure<'a> {
    pub(super) fn new(policy: &'a Policy) -> Self {
        Self {
            policy,
            rules: policy.implications_in_closure_order(),
            actions: policy.declared_actions(),
        }
    }

    /// Whether a string literal names an action the policy declares.
    pub(super) fn is_action(&self, text: &str) -> bool {
        self.actions.contains(text)
    }

    /// Whether the guard's fact reaches a permission, so that the guard binds
    /// a resource: a conclusion's variables all occur in its premise and only
    /// action positions may hold constants, so a permission's resource is
    /// always one of the guard's own roles.
    pub(super) fn binds_resource(&self, guard: &Guard) -> bool {
        let mut reached = BTreeSet::from([guard.establishes.pred.as_str()]);
        for rule in &self.rules {
            if reached.contains(rule.from.pred.as_str()) {
                reached.insert(rule.to.pred.as_str());
            }
        }
        reached.contains("Allowed")
    }

    /// A guard call that carries literal actions establishes no permission
    /// for any other action. Each withheld permission is recorded instead,
    /// so a consumer reports the mismatch rather than a missing guard.
    pub(super) fn withhold(state: &mut State, site: &SiteKey, carried: &BTreeSet<String>) {
        if carried.is_empty() {
            return;
        }
        let other = |fact: &FactKey| {
            fact.predicate == PredicateKind::Allowed
                && matches!(fact.args.get(1), Some(Argument::Const(action))
                    if carried.len() > 1 || !carried.contains(action))
        };
        let withheld: Vec<FactKey> = state.facts.keys().filter(|f| other(f)).cloned().collect();
        for fact in withheld {
            state.facts.remove(&fact);
            state.unsupported.insert(Unsupported::ActionMismatch {
                site: site.clone(),
                fact,
            });
        }
    }

    fn needs_context(&self, pred: &str) -> bool {
        self.policy
            .predicate(pred)
            .is_some_and(|info| info.unsupported_cause().is_some())
    }

    /// Guard predicates with a chain to a permission or equality through
    /// a conditional implication or predicate. This is only a prefilter.
    pub(super) fn conditional_sources(&self) -> BTreeSet<&'a str> {
        let mut relevant = BTreeSet::from(["Allowed", "Equal"]);
        let mut conditional = BTreeSet::new();
        for rule in self.rules.iter().rev() {
            let from = rule.from.pred.as_str();
            let to = rule.to.pred.as_str();
            if relevant.contains(to) {
                relevant.insert(from);
                if rule.unsupported_cause().is_some()
                    || self.needs_context(to)
                    || conditional.contains(to)
                {
                    conditional.insert(from);
                }
            }
        }
        conditional
    }

    /// Work backwards from a required atom for relevance only. A missing
    /// guard argument is a wildcard here and can never generate a proof.
    pub(super) fn may_establish(
        &self,
        guard: &Guard,
        args: &[Option<Argument>],
        predicate: &'static str,
        target: Vec<Option<Argument>>,
    ) -> bool {
        let mut required = BTreeMap::<&str, BTreeSet<Vec<Option<Argument>>>>::new();
        required.entry(predicate).or_default().insert(target);
        for rule in self.rules.iter().rev() {
            let Some(patterns) = required.get(rule.to.pred.as_str()) else {
                continue;
            };
            let mut predecessors = BTreeSet::new();
            for pattern in patterns {
                let mut bindings = BTreeMap::new();
                let matches = rule.to.args.iter().zip(pattern).all(|(term, arg)| {
                    let Some(arg) = arg else { return true };
                    match term {
                        Term::Const(text) => matches!(arg, Argument::Const(c) if c == text),
                        Term::Var(name) => bindings.insert(name, arg).is_none_or(|old| old == arg),
                    }
                });
                if matches {
                    predecessors.insert(
                        rule.from
                            .args
                            .iter()
                            .map(|term| match term {
                                Term::Var(name) => bindings.get(name).copied().cloned(),
                                Term::Const(text) => Some(Argument::Const(text.clone())),
                            })
                            .collect::<Vec<_>>(),
                    );
                }
            }
            required
                .entry(&rule.from.pred)
                .or_default()
                .extend(predecessors);
        }
        required
            .get(guard.establishes.pred.as_str())
            .is_some_and(|patterns| {
                patterns.iter().any(|pattern| {
                    pattern
                        .iter()
                        .zip(args)
                        .all(|(need, actual)| need.is_none() || actual.is_none() || need == actual)
                })
            })
    }

    pub(super) fn generate(
        &self,
        guard: &Guard,
        site: &SiteKey,
        args: Vec<Argument>,
        select: impl Fn(ValueId) -> ValueId + Copy,
    ) -> State {
        let pred = guard.establishes.pred.as_str();
        let mut state = State::default();
        // Policy validation guarantees an effective trigger set for every guard.
        let Some(info) = self.policy.predicate(pred) else {
            return state;
        };

        // Keep supported and unsupported paths distinct, even if two chains
        // converge on the very same atom. An atom holds the triggers of every
        // predicate on its way, so an entry for a derived predicate counts too.
        // Two chains to one atom share the origin of the guard, and so their triggers.
        let mut atoms = BTreeMap::<&str, BTreeMap<(Vec<Argument>, bool), Triggers>>::new();
        let unsupported = guard.unsupported_cause().is_some() || self.needs_context(pred);
        atoms
            .entry(pred)
            .or_default()
            .insert((args, unsupported), triggers(info));
        for rule in &self.rules {
            let (Some(inputs), Some(to)) = (
                atoms.get(rule.from.pred.as_str()),
                self.policy.predicate(&rule.to.pred),
            ) else {
                continue;
            };
            let own = triggers(to);
            let needs_context =
                rule.unsupported_cause().is_some() || self.needs_context(&rule.to.pred);
            let outputs: Vec<_> = inputs
                .iter()
                .filter_map(|((args, blocked), held)| {
                    let output = apply(rule, args, select)?;
                    Some(((output, *blocked || needs_context), held | &own))
                })
                .collect();
            let derived = atoms.entry(&rule.to.pred).or_default();
            for (atom, held) in outputs {
                derived.entry(atom).or_default().extend(held);
            }
        }
        for (name, instances) in atoms {
            for ((args, blocked), triggers) in instances {
                let fact = FactKey {
                    predicate: predicate(name),
                    args,
                };
                if blocked {
                    state.unsupported.insert(Unsupported::Context {
                        site: site.clone(),
                        fact,
                    });
                } else {
                    state
                        .facts
                        .entry(fact)
                        .or_default()
                        .insert(OriginKey::Guard(site.clone()), triggers);
                }
            }
        }
        state
    }
}
