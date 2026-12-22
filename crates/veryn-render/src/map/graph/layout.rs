//! Treat an import as undirected only for grouping. Its drawn direction never changes.
use super::{Card, Color, LIMIT, array};
use serde_json::Value;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

type Rank = (u8, u64, Reverse<usize>, Reverse<usize>, bool);
pub(super) type Block<'a> = [Vec<&'a Card<'a>>; 3];

pub(super) struct Layout<'a> {
    untouched: BTreeSet<&'a str>,
    group: BTreeMap<&'a str, usize>,
    incoming: BTreeMap<&'a str, BTreeSet<&'a str>>,
}

fn id<'a>(card: &Card<'a>) -> Option<&'a str> {
    card.node.and_then(|n| n["id"].as_str())
}

impl<'a> Layout<'a> {
    pub(super) fn new(graph: &'a Value) -> Self {
        let mut adjacent: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        let mut incoming: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for edge in array(&graph["edges"]) {
            let from = edge["from"].as_str().unwrap();
            let to = edge["to"].as_str().unwrap();
            adjacent.entry(from).or_default().push(to);
            adjacent.entry(to).or_default().push(from);
            if edge["kind"] == "import" {
                incoming.entry(to).or_default().insert(from);
            }
        }
        let mut group = BTreeMap::new();
        for (index, node) in array(&graph["nodes"]).iter().enumerate() {
            let mut pending = vec![node["id"].as_str().unwrap()];
            while let Some(key) = pending.pop() {
                if let std::collections::btree_map::Entry::Vacant(v) = group.entry(key) {
                    v.insert(index);
                    if let Some(links) = adjacent.get(key) {
                        pending.extend(links);
                    }
                }
            }
        }
        let untouched = array(&graph["nodes"])
            .iter()
            .filter(|n| n["change"] == "none")
            .filter_map(|n| n["id"].as_str())
            .collect();
        Self {
            group,
            incoming,
            untouched,
        }
    }

    fn rank(&self, card: &Card<'_>) -> Rank {
        let incoming = id(card).and_then(|key| self.incoming.get(key));
        let fan_in = incoming.map_or(0, BTreeSet::len);
        let unchanged = incoming.map_or(0, |files| files.intersection(&self.untouched).count());
        let hop = card.node.and_then(|n| n["hop"].as_u64()).unwrap_or(0);
        // Unavailable importer coverage does not by itself indicate a regression.
        let incomplete = card.node.is_some_and(|n| n["importers_state"] != "read");
        let priority = match card.tone {
            Color::Red => 0,
            Color::Amber => 1,
            Color::Gray if !incomplete => 2,
            _ => 3,
        };
        (
            priority,
            hop,
            Reverse(fan_in),
            Reverse(unchanged),
            incomplete,
        )
    }

    fn group(&self, c: &Card<'_>) -> usize {
        id(c)
            .and_then(|key| self.group.get(key))
            .copied()
            .unwrap_or(usize::MAX)
    }

    // At most six visible importers. Enumerate only orders that preserve risk,
    // distance and fan-in. Count inversions against the fixed changed-file lane.
    fn uncross(&self, block: &mut Block<'_>) {
        let mut targets = [0u8; LIMIT];
        for (i, caller) in block[0].iter().enumerate() {
            for (j, file) in block[1].iter().enumerate() {
                if id(file)
                    .and_then(|key| self.incoming.get(key))
                    .is_some_and(|set| set.contains(id(caller).unwrap()))
                {
                    targets[i] |= 1 << j;
                }
            }
        }
        let ranks: Vec<_> = block[0].iter().map(|c| self.rank(c)).collect();
        let mut order: Vec<_> = (0..ranks.len()).collect();
        let mut best = (u32::MAX, order.clone());
        minimize(&mut order, 0, &ranks, &targets, &mut best);
        let original = block[0].clone();
        for (slot, i) in block[0].iter_mut().zip(best.1) {
            *slot = original[i];
        }
    }
}

fn minimize(
    order: &mut [usize],
    start: usize,
    ranks: &[Rank],
    targets: &[u8; LIMIT],
    best: &mut (u32, Vec<usize>),
) {
    if best.0 == 0 {
        return;
    }
    if start == order.len() {
        let mut cost = 0;
        for (i, &a) in order.iter().enumerate() {
            for &b in &order[i + 1..] {
                for j in 0..LIMIT {
                    if targets[a] & (1 << j) != 0 {
                        cost += (targets[b] & ((1 << j) - 1)).count_ones();
                    }
                }
            }
        }
        if cost < best.0 {
            *best = (cost, order.to_vec());
        }
        return;
    }
    for i in start..order.len() {
        if ranks[order[i]] != ranks[order[start]] {
            break;
        }
        order.swap(start, i);
        minimize(order, start + 1, ranks, targets, best);
        order.swap(start, i);
    }
}

pub(super) fn blocks<'a>(layout: &Layout<'_>, lanes: &'a [Vec<Card<'a>>; 3]) -> Vec<Block<'a>> {
    let mut groups: BTreeMap<usize, Block<'a>> = BTreeMap::new();
    for (lane, cards) in lanes.iter().enumerate() {
        for c in cards.iter().take(LIMIT) {
            groups.entry(layout.group(c)).or_default()[lane].push(c);
        }
    }
    let mut blocks: Vec<_> = groups.into_values().collect();
    blocks.sort_by_key(|block| block.iter().flatten().map(|c| layout.rank(c)).min());
    for block in &mut blocks {
        layout.uncross(block);
    }
    blocks
}

pub(super) fn rank(layout: &Layout<'_>, lanes: &mut [Vec<Card<'_>>; 3]) {
    for group in lanes {
        group.sort_by_cached_key(|card| layout.rank(card));
    }
}
