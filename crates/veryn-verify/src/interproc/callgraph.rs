//! The call graph between summarizable helpers, and its strongly connected
//! components in bottom-up order.
//!
//! Nodes are function keys. An edge `caller -> callee` exists for each call
//! whose target resolves to an eligible helper. A helper is eligible only
//! when calling its name runs the summarized body during the call (see the
//! module documentation of [`super`]); every other target stays opaque and
//! contributes no edge.

use std::collections::{BTreeMap, BTreeSet};

use veryn_core::id::SemanticKey;

/// Strongly connected components of `edges`, callees before callers.
/// Every node in `nodes` appears in exactly one component. Edges to keys
/// outside `nodes` are ignored. Iterative, so deep graphs cannot overflow
/// the stack.
pub fn components(
    nodes: &BTreeSet<SemanticKey>,
    edges: &BTreeMap<SemanticKey, BTreeSet<SemanticKey>>,
) -> Vec<Vec<SemanticKey>> {
    let order: Vec<&SemanticKey> = nodes.iter().collect();
    let position: BTreeMap<&SemanticKey, usize> =
        order.iter().enumerate().map(|(i, key)| (*key, i)).collect();
    let succ: Vec<Vec<usize>> = order
        .iter()
        .map(|key| {
            edges
                .get(*key)
                .into_iter()
                .flatten()
                .filter_map(|to| position.get(to).copied())
                .collect()
        })
        .collect();
    let n = order.len();
    let mut index = vec![usize::MAX; n];
    let mut low = vec![0; n];
    let mut on_stack = vec![false; n];
    let mut stack = Vec::new();
    let mut next = 0;
    let mut out = Vec::new();
    for root in 0..n {
        if index[root] != usize::MAX {
            continue;
        }
        // (node, next successor position)
        let mut frames = vec![(root, 0usize)];
        index[root] = next;
        low[root] = next;
        next += 1;
        stack.push(root);
        on_stack[root] = true;
        while let Some(&mut (node, ref mut child)) = frames.last_mut() {
            if let Some(&to) = succ[node].get(*child) {
                *child += 1;
                if index[to] == usize::MAX {
                    index[to] = next;
                    low[to] = next;
                    next += 1;
                    stack.push(to);
                    on_stack[to] = true;
                    frames.push((to, 0));
                } else if on_stack[to] {
                    low[node] = low[node].min(index[to]);
                }
                continue;
            }
            frames.pop();
            if let Some(&(parent, _)) = frames.last() {
                low[parent] = low[parent].min(low[node]);
            }
            if low[node] == index[node] {
                let mut component = Vec::new();
                while let Some(member) = stack.pop() {
                    on_stack[member] = false;
                    component.push(order[member].clone());
                    if member == node {
                        break;
                    }
                }
                component.sort();
                out.push(component);
            }
        }
    }
    out
}

/// Whether a component must be summarized as Unknown: more than one
/// member, or a member that calls itself.
pub fn is_recursive(
    component: &[SemanticKey],
    edges: &BTreeMap<SemanticKey, BTreeSet<SemanticKey>>,
) -> bool {
    component.len() > 1
        || component
            .iter()
            .any(|key| edges.get(key).is_some_and(|to| to.contains(key)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use veryn_core::id::RepoPath;

    fn key(name: &str) -> SemanticKey {
        SemanticKey::new(RepoPath::new("a.ts").unwrap(), name, 0).unwrap()
    }

    #[test]
    fn components_are_bottom_up_and_detect_cycles() {
        let (a, b, c, d) = (key("a"), key("b"), key("c"), key("d"));
        let nodes = BTreeSet::from([a.clone(), b.clone(), c.clone(), d.clone()]);
        let edges = BTreeMap::from([
            (a.clone(), BTreeSet::from([b.clone()])),
            (b.clone(), BTreeSet::from([c.clone()])),
            (c.clone(), BTreeSet::from([b.clone()])),
            (d.clone(), BTreeSet::from([d.clone()])),
        ]);
        let out = components(&nodes, &edges);
        let at = |k: &SemanticKey| out.iter().position(|c| c.contains(k)).unwrap();
        assert!(at(&b) < at(&a));
        assert_eq!(out[at(&b)], vec![b.clone(), c.clone()]);
        assert!(is_recursive(&out[at(&b)], &edges));
        assert!(is_recursive(&out[at(&d)], &edges));
        assert!(!is_recursive(&out[at(&a)], &edges));
        assert_eq!(out.iter().map(Vec::len).sum::<usize>(), 4);
    }
}
