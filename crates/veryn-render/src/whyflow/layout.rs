use super::{Graph, Node};
use std::collections::BTreeMap;

pub(super) const PITCH: usize = 440;
pub(super) const WIDTH: usize = 326;
pub(super) const HEIGHT: usize = 68;

#[derive(Clone)]
pub(super) struct Card {
    pub x: usize,
    pub y: usize,
    pub lines: [String; 2],
}

fn cells(text: &str) -> usize {
    text.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

pub(super) fn shorten(text: &str) -> String {
    let flat = text.replace(['\n', '\r', '\t'], " ");
    if cells(&flat) <= 37 {
        return flat;
    }
    let mut line = String::new();
    for c in flat.chars() {
        if cells(&line) + if c.is_ascii() { 1 } else { 2 } > 34 {
            break;
        }
        line.push(c);
    }
    line.push_str("...");
    line
}

fn validate(cards: &BTreeMap<&Node, Card>) -> Result<(), String> {
    let mut lanes = [vec![], vec![], vec![]];
    for (node, card) in cards {
        let lane = node.lane();
        if card.x < lane * PITCH || card.x + WIDTH > (lane + 1) * PITCH {
            return Err("node outside its lane".into());
        }
        if card.lines.iter().any(|line| cells(line) * 8 + 28 > WIDTH) {
            return Err("label exceeds its box".into());
        }
        lanes[lane].push(card.y);
    }
    for lane in &mut lanes {
        lane.sort_unstable();
        if lane.windows(2).any(|ys| ys[0] + HEIGHT > ys[1]) {
            return Err("overlapping nodes".into());
        }
    }
    Ok(())
}

pub(super) fn place(graph: &Graph) -> Result<BTreeMap<&Node, Card>, String> {
    let mut lanes = [vec![], vec![], vec![]];
    let mut rank = BTreeMap::new();
    let mut neighbors = BTreeMap::<&Node, Vec<&Node>>::new();
    for node in graph.labels.keys() {
        let lane = &mut lanes[node.lane()];
        rank.insert(node, lane.len());
        lane.push(node);
    }
    for edge in graph.edges.values() {
        for mid in &edge.via {
            for end in [&edge.root, &edge.sink] {
                neighbors.entry(end).or_default().push(mid);
                neighbors.entry(mid).or_default().push(end);
            }
        }
    }
    // Compare rational means without floating-point rounding or unstable ties.
    for i in [1, 2, 1, 0, 1, 2, 1, 0] {
        let mut centers = BTreeMap::new();
        for &node in &lanes[i] {
            let adjacent = neighbors.get(node).map_or(&[][..], Vec::as_slice);
            let sum = adjacent.iter().map(|n| rank[n] as u128).sum::<u128>();
            centers.insert(node, (sum, adjacent.len().max(1) as u128));
        }
        lanes[i].sort_by(|a, b| {
            let ((x, y), (u, v)) = (centers[a], centers[b]);
            (x * v).cmp(&(u * y)).then(a.cmp(b))
        });
        for (row, &node) in lanes[i].iter().enumerate() {
            rank.insert(node, row);
        }
    }
    let cards = rank
        .into_iter()
        .map(|(node, row)| {
            (
                node,
                Card {
                    x: node.lane() * PITCH + (PITCH - WIDTH) / 2,
                    y: 162 + row * 88,
                    lines: graph.labels[node].each_ref().map(|s| shorten(s)),
                },
            )
        })
        .collect();
    validate(&cards)?;
    Ok(cards)
}

#[test]
fn whyflow_overlap_validation_rejects_overlap() {
    let a = Node::NoData;
    let b = Node::Guard("test".into());
    let card = Card {
        x: PITCH + 12,
        y: 162,
        lines: Default::default(),
    };
    let mut cards = BTreeMap::from([(&a, card.clone()), (&b, card)]);
    assert!(validate(&cards).is_err());
    let other = cards.get_mut(&b).unwrap();
    other.y += HEIGHT;
    other.lines[0] = "x".repeat(38);
    assert!(validate(&cards).is_err());
    cards.get_mut(&b).unwrap().lines[0].clear();
    assert!(validate(&cards).is_ok());
    cards.get_mut(&b).unwrap().x = 0;
    assert!(validate(&cards).is_err());
}
