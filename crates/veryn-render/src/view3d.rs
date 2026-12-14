//! Offline perspective view of the same obligations as WhyFlow.
use crate::whyflow::{EdgeClass, Graph, NO_DATA, Node};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const SCRIPT: &str = include_str!("view3d/viewer.js");
const STYLE: &str = include_str!("view3d/viewer.css");
const SCRIPT_HASH: &str = "ejcHWscQL8VjbF9m98VW+M0E6LXUfgrE5ZU2Lm1mg5g=";
const STYLE_HASH: &str = "YwsQkzjjv6bPp3dT3xQfCrAUAxAhbh4UikIc34sGTD8=";

pub struct Report(Graph);

pub struct Diff {
    comparable: bool,
    complete: bool,
    policy_changed: bool,
    entries: Vec<Mark>,
}

struct Mark {
    id: String,
    class: String,
    attention: bool,
}

pub fn diff(bytes: &[u8]) -> Result<Diff, String> {
    let value: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if value["schema"] != "veryn.diff/0" {
        return Err("expected veryn.diff/0".into());
    }
    let flag = |key: &str| {
        value[key]
            .as_bool()
            .ok_or_else(|| format!("expected boolean {key}"))
    };
    let mut entries = Vec::new();
    for item in value["entries"]
        .as_array()
        .ok_or("expected an entries array")?
    {
        let id = item["id"].as_str().ok_or("expected string entry id")?;
        let class = item["class"]
            .as_str()
            .ok_or("expected string entry class")?;
        let state = match item.get("head") {
            Some(Value::Null) => None,
            Some(head) => Some(head["state"].as_str().ok_or("expected string head state")?),
            None => return Err("missing entry head".into()),
        };
        let attention = matches!(class, "lost" | "removed" | "new_unknown")
            || (class == "added" && state != Some("EstablishedUnderModel"));
        entries.push(Mark {
            id: id.into(),
            class: class.into(),
            attention,
        });
    }
    // A duplicate ID must not let a gained mark hide a loss on the same path.
    entries.sort_unstable_by(|a, b| {
        (&a.id, !a.attention, &a.class).cmp(&(&b.id, !b.attention, &b.class))
    });
    Ok(Diff {
        comparable: flag("comparable")?,
        complete: flag("complete")?,
        policy_changed: flag("policy_changed")?,
        entries,
    })
}

impl Diff {
    fn annotate(&self, edges: &mut [Value]) -> Vec<Value> {
        // A single obligation can have multiple paths, including advisory paths.
        let mut first = BTreeMap::new();
        let mut placed = vec![false; self.entries.len()];
        for (index, mark) in self.entries.iter().enumerate() {
            first.entry(mark.id.as_str()).or_insert(index);
        }
        for edge in edges {
            let mark = first.get(edge["id"].as_str().unwrap()).map(|&index| {
                placed[index] = true;
                &self.entries[index]
            });
            edge["diff"] = json!(mark.map_or("", |m| m.class.as_str()));
            edge["attention"] = json!(mark.is_some_and(|m| m.attention));
        }
        self.entries
            .iter()
            .zip(placed)
            .filter(|(_, used)| !used)
            .map(|(m, _)| json!({"id":m.id,"class":m.class,"attention":m.attention}))
            .collect()
    }
}

pub fn report(bytes: &[u8]) -> Result<Report, String> {
    let value: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if value["schema"] != "veryn.analysis/0" {
        return Err("expected veryn.analysis/0".into());
    }
    let mut graph = Graph::default();
    for item in value["obligations"]
        .as_array()
        .ok_or("expected an obligations array")?
    {
        graph.add(item)?;
    }
    if graph.edges.is_empty() || graph.edges.values().any(|e| e.via.contains(&Node::NoData)) {
        graph
            .labels
            .insert(Node::NoData, [NO_DATA.into(), String::new()]);
    }
    Ok(Report(graph))
}

// Match individual paths, not just obligation IDs: one of several guards
// can disappear while the obligation and its other guards survive.
type PathKey<'a> = (&'a str, [usize; 3], bool);

fn paths<'a>(
    graph: &'a Graph,
    index: &BTreeMap<&Node, usize>,
) -> BTreeMap<PathKey<'a>, (EdgeClass, &'a str)> {
    let mut paths = BTreeMap::new();
    for edge in graph.edges.values() {
        for mid in &edge.via {
            let path = [index[&edge.root], index[mid], index[&edge.sink]];
            paths.insert(
                (edge.id.as_str(), path, false),
                (edge.class, edge.label.as_str()),
            );
            if edge.advisory {
                paths.insert(
                    (edge.id.as_str(), path, true),
                    (EdgeClass::Convention, "advisory"),
                );
            }
        }
    }
    paths
}

fn weaker(old: EdgeClass, new: EdgeClass) -> bool {
    use EdgeClass::*;
    match old {
        Established => new != Established,
        Bounded => !matches!(new, Established | Bounded),
        Observed | Possible => {
            matches!(new, Unknown | Conflict | Unresolved) || (old == Observed && new == Possible)
        }
        Unknown | Conflict | Unresolved | Convention => false,
    }
}

pub fn model(after: &Report, before: Option<&Report>) -> Value {
    model_with_diff(after, before, None)
}

pub fn model_with_diff(after: &Report, before: Option<&Report>, diff: Option<&Diff>) -> Value {
    let mut labels: BTreeMap<&Node, &[String; 2]> = BTreeMap::new();
    if let Some(before) = before {
        labels.extend(&before.0.labels);
    }
    labels.extend(&after.0.labels);
    let mut counts = [0usize; 3];
    for node in labels.keys() {
        counts[node.lane()] += 1;
    }
    let mut ranks = [0; 3];
    let mut index = BTreeMap::new();
    let mut nodes = Vec::new();
    for (node, label) in labels {
        index.insert(node, nodes.len());
        let kind = match node {
            Node::Entrypoint(_) => "Entrypoint",
            Node::Guard(_) => "Guard",
            Node::Assumption(..) => "Assumption",
            Node::NoData => "No data",
            Node::Sink(_) => "Sink",
        };
        let layer = node.lane();
        let rank = ranks[layer];
        ranks[layer] += 1;
        let side = (counts[layer] - 1).isqrt() + 1;
        let axis = |i: usize| (2.0 * i as f64 + 1.0 - side as f64) / side as f64;
        nodes.push(json!({"kind":kind, "label":label, "layer":layer,
            "x":axis(rank % side), "y":([1,0,-1][layer]), "z":axis(rank / side)}));
    }
    let mut old = before.map(|r| paths(&r.0, &index)).unwrap_or_default();
    let mut edges = Vec::new();
    for (key, (class, label)) in paths(&after.0, &index) {
        let previous = old.remove(&key);
        let change = match previous {
            Some((prior, _)) if weaker(prior, class) => "lost",
            None if before.is_some() => "gained",
            _ => "",
        };
        let mut edge = json!({"id":key.0, "path":key.1, "class":format!("{class:?}"),
            "label":label, "change":change, "beforeOnly":false,
            "previous":previous.map(|(_, state)| state)});
        if before.is_some() {
            edge["previousClass"] = json!(previous.map(|(prior, _)| format!("{prior:?}")));
        }
        edges.push(edge);
    }
    for ((id, path, _), (_, label)) in old {
        edges.push(json!({"id":id, "path":path, "class":"Removed",
            "previous":label, "change":"lost", "beforeOnly":true}));
    }
    let comparison = diff.map(|d| {
        json!({"comparable":d.comparable,"complete":d.complete,
        "policy_changed":d.policy_changed})
    });
    let unplaced = diff.map(|d| d.annotate(&mut edges)).unwrap_or_default();
    json!({"nodes":nodes,"edges":edges,"comparison":comparison,"unplaced":unplaced})
}

pub fn html(after: &Report, before: Option<&Report>) -> String {
    html_with_diff(after, before, None)
}

pub fn html_with_diff(after: &Report, before: Option<&Report>, diff: Option<&Diff>) -> String {
    let toggle = if before.is_some() {
        r#"<div><button id="show-after" aria-pressed="true">After</button><button id="show-before" aria-pressed="false">Before</button></div>"#
    } else {
        ""
    };
    let data = model_with_diff(after, before, diff)
        .to_string()
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'sha256-{SCRIPT_HASH}'; style-src 'sha256-{STYLE_HASH}'; img-src 'none'; connect-src 'none'; form-action 'none'; base-uri 'none'">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>WhyFlow | 3D view</title><style>{STYLE}</style><script>{SCRIPT}</script></head>
<body><header><h1>WhyFlow <small>3D</small></h1>{toggle}<button id="reset">Reset view</button></header>
<main><section><canvas tabindex="0" aria-label="Obligation paths" aria-describedby="help"></canvas>
<p id="help">Drag to rotate. Scroll or press + and - to zoom. Select a node or use the arrow keys.</p></section>
<aside><div><button id="prev" aria-label="Previous node">Back</button><button id="next">Next node</button></div>
<p id="notice"></p><pre id="unplaced"></pre>
<article aria-live="polite"><small id="kind"></small><h2 id="name"></h2><p id="location"></p><pre id="details"></pre></article></aside></main>
<script type="application/json" id="veryn-data">{data}</script></body></html>"#
    )
}
