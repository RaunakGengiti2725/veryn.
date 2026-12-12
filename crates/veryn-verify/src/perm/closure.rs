//! Closure of a single guard. Policy rules have exactly one premise and the
//! predicate graph is acyclic. Closing only the new derivation avoids reviving
//! a killed fact from an old premise when an unrelated guard fires.

use std::collections::{BTreeMap, BTreeSet};

use veryn_core::fact::{InvalidationKind, PredicateKind};
use veryn_core::id::SiteKey;

use super::{Argument, FactKey, OriginKey, State, Triggers, Unsupported};
use crate::policy::{BuiltinPredicate, Guard, Implication, Policy, PolicyRule, Term, Trigger};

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
fn apply(rule: &Implication, args: &[Argument]) -> Option<Vec<Argument>> {
    if rule.from.args.len() != args.len() {
        return None;
    }
    let mut bindings = BTreeMap::new();
    for (term, arg) in rule.from.args.iter().zip(args) {
        match term {
            Term::Const(text) if matches!(arg, Argument::Const(actual) if actual == text) => {}
            Term::Var(name) => {
                let previous = bindings.insert(name, arg);
                if previous.is_some_and(|bound| bound != arg) {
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
}

impl<'a> Closure<'a> {
    pub(super) fn new(policy: &'a Policy) -> Self {
        Self {
            policy,
            rules: policy.implications_in_closure_order(),
        }
    }

    fn needs_context(&self, pred: &str) -> bool {
        self.policy
            .predicate(pred)
            .is_some_and(|info| info.unsupported_cause().is_some())
    }

    pub(super) fn generate(&self, guard: &Guard, site: &SiteKey, args: Vec<Argument>) -> State {
        let pred = guard.establishes.pred.as_str();
        let mut state = State::default();
        // Policy validation guarantees an effective trigger set for every guard.
        let Some(info) = self.policy.predicate(pred) else {
            return state;
        };
        let triggers: Triggers = info
            .invalidated_by
            .iter()
            .map(|trigger| match trigger {
                Trigger::AliasMutation => InvalidationKind::AliasMutation,
                Trigger::Await => InvalidationKind::Await,
                Trigger::FieldWrite(field) => InvalidationKind::FieldWrite(field.clone()),
            })
            .collect();

        // Keep supported and unsupported paths distinct, even if two chains
        // converge on the very same atom.
        let mut atoms = BTreeMap::<&str, BTreeSet<(Vec<Argument>, bool)>>::new();
        let unsupported = guard.unsupported_cause().is_some() || self.needs_context(pred);
        atoms.entry(pred).or_default().insert((args, unsupported));
        for rule in &self.rules {
            let Some(inputs) = atoms.get(rule.from.pred.as_str()) else {
                continue;
            };
            let needs_context =
                rule.unsupported_cause().is_some() || self.needs_context(&rule.to.pred);
            let outputs: Vec<_> = inputs
                .iter()
                .filter_map(|(args, blocked)| {
                    apply(rule, args).map(|output| (output, *blocked || needs_context))
                })
                .collect();
            atoms.entry(&rule.to.pred).or_default().extend(outputs);
        }
        for (name, instances) in atoms {
            for (args, blocked) in instances {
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
                        .insert(OriginKey::Guard(site.clone()), triggers.clone());
                }
            }
        }
        state
    }
}
