//! Project the recorded state without interpreting the underlying program.
mod layout;
mod paint;

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EdgeClass {
    Established,
    Bounded,
    Observed,
    Possible,
    Convention,
    Conflict,
    Unknown,
    Unresolved,
}

fn state(value: &Value) -> (EdgeClass, String) {
    use EdgeClass::*;
    if value == "Unresolved" {
        return (Unresolved, "Unresolved".into());
    }
    let fallback = || (Unknown, "unrecognized state".into());
    let Some(object) = value.as_object().filter(|o| o.len() == 1) else {
        return fallback();
    };
    if let Some(class) = object.get("Resolved").and_then(Value::as_str) {
        let style = match class {
            "EstablishedUnderModel" => Established,
            "BoundedCheckCompleted" => Bounded,
            "ReproducedRegression" | "ReproducedViolation" => Observed,
            "StaticCandidate" => Possible,
            _ => return fallback(),
        };
        return (style, class.to_owned());
    }
    for (name, style) in [("Unknown", Unknown), ("Conflict", Conflict)] {
        if let Some(items) = value[name].as_array() {
            return (
                style,
                format!(
                    "{name}: {}",
                    items.iter().map(display).collect::<Vec<_>>().join(", ")
                ),
            );
        }
    }
    fallback()
}

fn display(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_owned)
}

#[derive(Ord, PartialOrd, Eq, PartialEq, Clone, Debug)]
pub(crate) enum Node {
    Entrypoint(String),
    Guard(String),
    Assumption(String, String),
    NoData,
    Sink(String),
}

impl Node {
    pub(crate) fn lane(&self) -> usize {
        match self {
            Self::Entrypoint(_) => 0,
            Self::Sink(_) => 2,
            _ => 1,
        }
    }
}

pub(crate) struct Edge {
    pub(crate) id: String,
    pub(crate) root: Node,
    pub(crate) via: BTreeSet<Node>,
    pub(crate) sink: Node,
    pub(crate) class: EdgeClass,
    pub(crate) label: String,
    pub(crate) advisory: bool,
}

#[derive(Default)]
pub(crate) struct Graph {
    pub(crate) labels: BTreeMap<Node, [String; 2]>,
    pub(crate) edges: BTreeMap<String, Edge>,
}

pub(crate) const NO_DATA: &str = "no guard data in this report";

impl Graph {
    pub(crate) fn add(&mut self, item: &Value) -> Result<(), String> {
        let id = item["id"]
            .as_str()
            .ok_or("missing obligation id")?
            .to_owned();
        let entry = &item["slice_root"];
        let site = &item["site"];
        if entry.is_null() || site["at"].is_null() {
            return Err("missing slice root or site location".into());
        }
        let root = Node::Entrypoint(entry.to_string());
        let sink = Node::Sink(serde_json::to_string(&(&site["at"], &site["callee_hint"])).unwrap());
        self.labels.insert(
            root.clone(),
            [
                entry
                    .get("qualified_symbol")
                    .map_or_else(|| display(entry), display),
                entry["repo_path"].as_str().unwrap_or_default().to_owned(),
            ],
        );
        self.labels.insert(
            sink.clone(),
            [display(&site["callee_hint"]), display(&site["at"])],
        );
        let mut via = BTreeSet::new();
        let mut advisory = false;
        for evidence in item["evidence"].as_array().into_iter().flatten() {
            advisory |= evidence["class"] == "ConventionDeviation";
            for fact in evidence["fact_origins"].as_array().into_iter().flatten() {
                let (at, site) = (&fact["at"], &fact["site"]);
                if at.is_null() || site.is_null() {
                    return Err("missing guard location or site".into());
                }
                let node = Node::Guard(serde_json::to_string(&(at, site)).unwrap());
                self.labels.insert(
                    node.clone(),
                    [
                        format!("guard fact: {}", display(&site["callee_hint"])),
                        display(at),
                    ],
                );
                via.insert(node);
            }
            let checks = evidence["assumption_checks"].as_object();
            let names = evidence["assumptions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .chain(
                    checks
                        .into_iter()
                        .flat_map(|map| map.keys().map(String::as_str)),
                );
            for name in names {
                let check = checks
                    .and_then(|map| map.get(name))
                    .map_or_else(|| "unchecked".into(), display);
                let node = Node::Assumption(name.into(), check.clone());
                self.labels
                    .insert(node.clone(), [format!("assumption: {name}"), check]);
                via.insert(node);
            }
        }
        if via.is_empty() {
            via.insert(Node::NoData);
        }
        let (class, label) = state(&item["state"]);
        let edge = Edge {
            id: id.clone(),
            root,
            via,
            sink,
            class,
            label,
            advisory,
        };
        if self.edges.insert(id, edge).is_some() {
            return Err("duplicate obligation id".into());
        }
        Ok(())
    }
}

/// An SVG built only from validated layout and escaped report text.
pub struct Svg(String);

impl Svg {
    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn into_string(self) -> String {
        self.0
    }
}

pub fn svg(bytes: &[u8]) -> Result<Svg, String> {
    let report: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if report["schema"] == "veryn.analysis/1" {
        if report.get("shared").is_some() {
            return Err("the SVG view does not support shared route reports".into());
        }
        let project = crate::view3d::project_report(&report)?;
        return finish(project.graph, project.summary.as_deref());
    }
    if report["schema"] != "veryn.analysis/0" {
        return Err("expected veryn.analysis/0".into());
    }
    let mut graph = Graph::default();
    for item in report["obligations"]
        .as_array()
        .ok_or("expected an obligations array")?
    {
        graph.add(item)?;
    }
    finish(graph, None)
}

fn finish(mut graph: Graph, summary: Option<&str>) -> Result<Svg, String> {
    if graph.edges.is_empty()
        || graph
            .edges
            .values()
            .any(|edge| edge.via.contains(&Node::NoData))
    {
        graph
            .labels
            .insert(Node::NoData, [NO_DATA.into(), String::new()]);
    }
    let boxes = layout::place(&graph)?;
    Ok(Svg(paint::draw(&graph, &boxes, summary)))
}

const STYLE: &str = "body{background:#eef2f5;color:#183249;font:16px sans-serif;margin:24px}label{margin-right:24px}section{overflow:auto;margin-top:16px}#before:checked~.after,#after:checked~.before{display:none}";
const HASH: &str = "nea+X3IXO6D9/Rpwlryff53xkaWpmRiOgaSpHBKqHFo=";

pub fn html(after: &Svg, before: Option<&Svg>) -> String {
    let mut page = format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'sha256-{HASH}'; img-src 'none'; connect-src 'none'; form-action 'none'; base-uri 'none'"><title>WhyFlow</title><style>{STYLE}</style></head><body>"#
    );
    if let Some(before) = before {
        page.push_str(r#"<input type="radio" id="before" name="view"><label for="before">Before</label><input type="radio" id="after" name="view" checked><label for="after">After</label><section class="before">"#);
        page.push_str(before.as_str());
        page.push_str("</section>");
    }
    page.push_str("<section class=\"after\">");
    page.push_str(after.as_str());
    page.push_str("</section></body></html>\n");
    page
}
