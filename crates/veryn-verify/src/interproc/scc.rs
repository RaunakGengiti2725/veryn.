//! Summaries of a recursive component by a bounded fixpoint.
//!
//! Every member starts at bottom: no completed execution, so it establishes
//! every fact on its (unreachable) normal exits, has no effects and cannot
//! throw. Each full iteration recomputes every member from the previous
//! iterate of all members (calls inside the component) and the final
//! summaries of helpers outside it, then joins the result with the member's
//! previous iterate in the conservative direction. The iterates therefore
//! only lose facts and gain effects, so a stable iterate is a sound
//! post-fixpoint. Iteration order inside the component cannot matter.
//!
//! A component that is still changing when the iteration bound is spent
//! gets Unknown summaries with `BudgetExceeded` for every member; no
//! intermediate iterate is ever published. A member whose normal exits are
//! all unreachable at the fixpoint publishes an empty establishes set, as a
//! helper that always throws does, and every recursive member may throw.

use std::collections::{BTreeMap, BTreeSet};

use veryn_core::evidence::UnknownCause;
use veryn_core::id::SemanticKey;
use veryn_core::ir::{Callee, FunctionIr};

use super::summary::summarize_one;
use super::{BehaviorSummary, Coverage, OpaqueReach, Summaries};
use crate::policy::Policy;

/// Final summaries of the members of one recursive component, in member
/// order. `outer` holds the final summaries of every helper outside it.
pub(super) fn fixpoint(
    members: &[&FunctionIr],
    policy: &Policy,
    outer: &Summaries,
    max_iters: u32,
) -> Vec<BehaviorSummary> {
    let mut current: BTreeMap<SemanticKey, BehaviorSummary> = members
        .iter()
        .map(|function| (function.key().clone(), bottom(function.key().clone())))
        .collect();
    let mut iterations = 0;
    while iterations < max_iters {
        iterations += 1;
        let mut scope = outer.clone();
        for (key, summary) in &current {
            scope.insert(Callee::Local(key.clone()), summary.clone());
        }
        let mut changed = false;
        let mut next = BTreeMap::new();
        for function in members {
            let key = function.key();
            let previous = &current[key];
            let mut joined = join(previous, summarize_one(function, policy, &scope));
            // Recursion can exhaust the stack: an exceptional exit that
            // establishes nothing.
            joined.may_throw = true;
            changed |= joined != *previous;
            next.insert(key.clone(), joined);
        }
        current = next;
        if !changed {
            return current.into_values().map(publish).collect();
        }
    }
    current
        .into_keys()
        .map(|key| BehaviorSummary::unknown(key, BTreeSet::from([UnknownCause::BudgetExceeded])))
        .collect()
}

/// The summary a caller may use. A vacuous iterate's establishes stand for
/// every fact; published, they are empty.
pub(super) fn publish(mut summary: BehaviorSummary) -> BehaviorSummary {
    if summary.coverage == Coverage::Vacuous {
        summary.coverage = Coverage::Complete;
        summary.establishes_on_normal_exit.clear();
    }
    summary
}

/// No completed execution.
fn bottom(key: SemanticKey) -> BehaviorSummary {
    BehaviorSummary {
        key,
        coverage: Coverage::Vacuous,
        unknown_causes: BTreeSet::new(),
        establishes_on_normal_exit: BTreeMap::new(),
        may_establish: BTreeSet::new(),
        opaque_reach: OpaqueReach::default(),
        writes: BTreeSet::new(),
        escapes: BTreeSet::new(),
        throws_params: BTreeSet::new(),
        returns_rejection: BTreeSet::new(),
        clobbers_escaped: false,
        fresh_result: true,
        // Iterated: all three only grow, and a component that does not settle is unknown,
        // which sets them.
        gives_closure: false,
        result_kept: false,
        keeps_closure: false,
        may_effects: Default::default(),
        may_throw: false,
        awaits: false,
        runs_to_completion: None,
    }
}

/// `previous` and `new` combined so that the result claims no more than
/// either: facts on every normal exit are intersected (a vacuous side
/// claims every fact), everything a caller must assume is united, and
/// Unknown absorbs.
fn join(previous: &BehaviorSummary, new: BehaviorSummary) -> BehaviorSummary {
    if previous.is_unknown() || new.is_unknown() {
        let causes = previous
            .unknown_causes
            .iter()
            .chain(&new.unknown_causes)
            .cloned()
            .collect();
        return BehaviorSummary::unknown(new.key, causes);
    }
    let vacuous = |s: &BehaviorSummary| s.coverage == Coverage::Vacuous;
    let coverage = if vacuous(previous) && vacuous(&new) {
        Coverage::Vacuous
    } else {
        Coverage::Complete
    };
    let establishes_on_normal_exit = match (vacuous(previous), vacuous(&new)) {
        (true, _) => new.establishes_on_normal_exit,
        (false, true) => previous.establishes_on_normal_exit.clone(),
        (false, false) => {
            let mut left = previous.establishes_on_normal_exit.clone();
            left.retain(
                |fact, triggers| match new.establishes_on_normal_exit.get(fact) {
                    Some(more) => {
                        triggers.extend(more.iter().cloned());
                        true
                    }
                    None => false,
                },
            );
            left
        }
    };
    BehaviorSummary {
        key: new.key,
        coverage,
        unknown_causes: union(&previous.unknown_causes, new.unknown_causes),
        establishes_on_normal_exit,
        may_establish: union(&previous.may_establish, new.may_establish),
        opaque_reach: OpaqueReach {
            params: union(&previous.opaque_reach.params, new.opaque_reach.params),
            heap: previous.opaque_reach.heap || new.opaque_reach.heap,
            causes: union(&previous.opaque_reach.causes, new.opaque_reach.causes),
        },
        writes: union(&previous.writes, new.writes),
        escapes: union(&previous.escapes, new.escapes),
        throws_params: union(&previous.throws_params, new.throws_params),
        returns_rejection: union(&previous.returns_rejection, new.returns_rejection),
        clobbers_escaped: previous.clobbers_escaped || new.clobbers_escaped,
        fresh_result: previous.fresh_result && new.fresh_result,
        gives_closure: previous.gives_closure || new.gives_closure,
        result_kept: previous.result_kept || new.result_kept,
        keeps_closure: previous.keeps_closure || new.keeps_closure,
        may_effects: previous.may_effects | new.may_effects,
        may_throw: previous.may_throw || new.may_throw,
        awaits: previous.awaits || new.awaits,
        runs_to_completion: (previous.runs_to_completion == new.runs_to_completion)
            .then_some(new.runs_to_completion)
            .flatten(),
    }
}

fn union<T: Ord + Clone>(a: &BTreeSet<T>, b: BTreeSet<T>) -> BTreeSet<T> {
    a.iter().cloned().chain(b).collect()
}

#[cfg(test)]
mod tests {
    use veryn_core::id::RepoPath;

    use super::*;
    use crate::interproc::callgraph::components;

    fn key(i: usize) -> SemanticKey {
        SemanticKey::new(RepoPath::new("a.ts").unwrap(), format!("n{i:06}"), 0).unwrap()
    }

    /// Component detection is iterative: a 100,000-node chain (callees
    /// first, one component each) and a 100,000-node ring (one component)
    /// on the default test thread stack do not overflow it.
    #[test]
    fn scc_deep_chain_no_stack_overflow() {
        const N: usize = 100_000;
        let nodes: BTreeSet<SemanticKey> = (0..N).map(key).collect();
        let mut chain: BTreeMap<SemanticKey, BTreeSet<SemanticKey>> = (0..N - 1)
            .map(|i| (key(i), BTreeSet::from([key(i + 1)])))
            .collect();
        let out = components(&nodes, &chain);
        assert_eq!(out.len(), N);
        assert_eq!(out[0], vec![key(N - 1)]);
        assert_eq!(out[N - 1], vec![key(0)]);
        chain.insert(key(N - 1), BTreeSet::from([key(0)]));
        let ring = components(&nodes, &chain);
        assert_eq!(ring.len(), 1);
        assert_eq!(ring[0].len(), N);
    }
}
