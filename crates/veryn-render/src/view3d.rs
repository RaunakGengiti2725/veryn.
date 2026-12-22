//! Offline perspective view of the same obligations as WhyFlow.
use crate::whyflow::{EdgeClass, Graph, NO_DATA, Node};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const SCRIPT: &str = include_str!("view3d/viewer.js");
const STYLE: &str = include_str!("view3d/viewer.css");
const SCRIPT_HASH: &str = "/iGj2D0QywmKc/dA8WKG62jLEkH1YZrd2X0uNuhrGzs=";
const PROJECT_SCRIPT_HASH: &str = "pjzCeFnDTJqVWgEr8AIcjoit+1OOUqG0tLqhyOy1PNQ=";
const STYLE_HASH: &str = "PHGW5U9vFor591P8oDOsH7Q9KYn5gOxqboI8eRT7FPU=";

pub struct Report {
    pub(crate) graph: Graph,
    details: BTreeMap<String, Value>,
    pub(crate) summary: Option<String>,
    pub(crate) incomplete: bool,
}

pub struct Diff {
    pub(crate) comparable: bool,
    pub(crate) complete: bool,
    pub(crate) policy_changed: bool,
    pub(crate) entries: Vec<Mark>,
}

pub(crate) struct Mark {
    pub(crate) id: String,
    pub(crate) class: String,
    pub(crate) attention: bool,
    pub(crate) root: Option<Value>,
}

pub fn diff(bytes: &[u8]) -> Result<Diff, String> {
    fn root(item: &Value, side: &str) -> Result<Option<Value>, String> {
        let slice = &item[side]["slice"];
        if slice.is_null() {
            return Ok(None);
        }
        let invalid = || format!("invalid slice on {side}");
        if slice.as_object().map(serde_json::Map::len) != Some(3) {
            return Err(invalid());
        }
        let path = slice["repo_path"].as_str().ok_or_else(invalid)?;
        let symbol = slice["qualified_symbol"].as_str().ok_or_else(invalid)?;
        let disambiguator = slice["disambiguator"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(invalid)?;
        let text = format!("{symbol} in {path} #{disambiguator}");
        Ok(Some(json!({"side":side,"text":line_safe(&text)})))
    }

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
        // Validate both sides, even when only one can supply the label.
        let base = root(item, "base")?;
        let head = root(item, "head")?;
        let state = match item.get("head") {
            Some(Value::Null) => None,
            Some(head) => Some(head["state"].as_str().ok_or("expected string head state")?),
            None => return Err("missing entry head".into()),
        };
        let attention = matches!(class, "lost" | "removed" | "new_unknown")
            || (class == "changed"
                && item["base"]["state"] == "Unknown"
                && state == Some("StaticCandidate"))
            || (class == "added" && state != Some("EstablishedUnderModel"));
        entries.push(Mark {
            id: id.into(),
            class: class.into(),
            attention,
            root: if state.is_some() { head } else { base },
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
            .map(|(m, _)| {
                let mut row = json!({"id":m.id,"class":m.class,"attention":m.attention});
                if let Some(root) = &m.root {
                    row["root"] = root.clone();
                }
                row
            })
            .collect()
    }
}

// Keep report text on its own line without changing the raw filter key.
pub(crate) fn line_safe(s: &str) -> String {
    s.replace(
        |c: char| {
            c.is_control()
                || matches!(c,
        '\u{2028}' | '\u{2029}' | '\u{061c}' | '\u{200e}' | '\u{200f}' |
        '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        },
        " ",
    )
}

fn quoted(value: Option<&str>, missing: &str) -> String {
    value.map_or_else(|| missing.to_owned(), |s| serde_json::to_string(s).unwrap())
}

fn detail(item: &Value, class: EdgeClass) -> Value {
    let req = &item["requirement"];
    let stable = &item["stable_requirement"];
    let field = |key: &str| req[key].as_str().or_else(|| stable[key].as_str());
    let check = field("pred")
        .map(str::to_owned)
        .or_else(|| (!req["pred"].is_null()).then(|| req["pred"].to_string()));
    let action = field("action");
    let resource = req["resource"].as_str();
    let evidence: Vec<_> = item["evidence"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| {
            let class = e["class"].as_str().unwrap_or("(no class)");
            let checker = e["checker"].as_str().unwrap_or("(no checker)");
            line_safe(&format!("{class} / {checker}"))
        })
        .collect();
    let hint = match class {
        EdgeClass::Observed | EdgeClass::Possible => format!(
            "advisory: add a check of {} for {} on {} on every path from {} to {}; rerun veryn analyze to decide",
            quoted(check.as_deref(), "(no predicate)"),
            quoted(action, "(no action)"),
            quoted(resource, "(no resource)"),
            quoted(
                item["slice_root"]["qualified_symbol"].as_str(),
                "(no symbol)"
            ),
            quoted(item["site"]["at"].as_str(), "(no site)"),
        ),
        EdgeClass::Established => "none; counts as passing under the model for this display".into(),
        EdgeClass::Bounded => "none; counts as passing only within its recorded bounds".into(),
        EdgeClass::Unknown => "none; Unknown is not a pass; resolve its causes first".into(),
        EdgeClass::Conflict => "none; Conflict is not a pass".into(),
        _ => "none; this state is not a pass".into(),
    };
    let check = check.as_deref().unwrap_or("(no predicate)");
    json!({"check":check,"checkText":line_safe(check),"action":action,
        "principal":req["principal"].as_str(),"resource":resource,"evidence":evidence,"hint":line_safe(&hint)})
}

fn deep_clean(deep: &Value) -> bool {
    let coverage = &deep["coverage"];
    [
        &coverage["skipped_files"],
        &coverage["unmodeled_sinks"],
        &coverage["unknown_functions"],
        &deep["unknowns"],
    ]
    .iter()
    .all(|items| items.as_array().is_some_and(Vec::is_empty))
        && deep["functions"]
            .as_array()
            .is_some_and(|functions| functions.iter().all(|f| f["coverage"] == "Complete"))
}

// Only fixed vocabulary and integer counts enter the HTML header.
fn project_summary(
    project: &Value,
    sinks: usize,
    failed: usize,
    unmatched: usize,
) -> (String, bool) {
    let c = &project["coverage"];
    let deep = &project["analysis"];
    let guards = project["syntax_guards"].as_array().map(Vec::len);
    let policy = match project["policy_status"].as_str() {
        Some("loaded") => "loaded",
        Some("no policy") => "no policy",
        _ => "unknown",
    };
    let shared = project["shared"].as_object();
    let complete = shared.is_none_or(|files| {
        failed == 0 && unmatched == 0 && files.values().all(|file| deep_clean(&file["report"]))
    }) && project["inputs"]["policy_present"] == true
        && policy == "loaded"
        && guards.is_some()
        && sinks == 0
        && c["matching_available"] == true
        && c["enumeration_complete"] == true
        && c["lower_bound"] == false
        && c.get("unmatched_policy_entries")
            .is_none_or(|entries| entries.as_array().is_some_and(Vec::is_empty))
        && ["unanalyzed_sink_sites", "dynamic_calls", "unmatched_calls"]
            .iter()
            .all(|key| c[*key].as_u64() == Some(0))
        && c["files"].as_array().is_some_and(|files| {
            files.iter().all(|file| {
                file["status"] == "indexed"
                    && file["enumeration_complete"] == true
                    && file["causes"].as_array().is_some_and(Vec::is_empty)
            })
        })
        && deep_clean(deep);
    let status = if complete { "complete" } else { "partial" };
    let sites = c["unanalyzed_sink_sites"]
        .as_u64()
        .map_or_else(|| "unknown".into(), |n| n.to_string());
    let guards = guards.map_or_else(|| "unknown".into(), |n| n.to_string());
    let counts = shared.map_or_else(String::new, |files| format!(
        " | Shared files: {} | Failed shared files: {failed} | Unmatched shared sinks: {unmatched}", files.len()
    ));
    let note = if deep.is_null() && shared.is_none_or(|files| files.len() == failed) {
        " | No deep analysis ran."
    } else {
        ""
    };
    let summary = format!(
        "Coverage: {status} | Policy: {policy} | Syntax-only sinks: {sinks} | Unanalyzed sink sites: {sites} | Syntax guards (not drawn): {guards}{counts}{note}"
    );
    (summary, !complete)
}

pub(crate) fn project_report(project: &Value) -> Result<Report, String> {
    let sinks = project["syntax_sinks"]
        .as_array()
        .ok_or("expected a syntax_sinks array")?;
    let mut report = match project
        .get("analysis")
        .ok_or("expected an analysis member")?
    {
        Value::Null => Report {
            graph: Graph::default(),
            details: BTreeMap::new(),
            summary: None,
            incomplete: true,
        },
        deep => deep_report(deep)?,
    };
    let mut failed = 0;
    let mut unmatched = 0;
    if let Some(shared) = project.get("shared") {
        const INVALID: &str = "invalid shared route report";
        let files = shared
            .as_object()
            .filter(|files| !files.is_empty())
            .ok_or(INVALID)?;
        for (path, file) in files {
            let fields = file.as_object().filter(|f| f.len() == 4).ok_or(INVALID)?;
            let grammar = file["grammar"].as_str().ok_or(INVALID)?;
            let rows = file["unmatched"].as_array().ok_or(INVALID)?;
            match (fields.get("report"), fields.get("failure")) {
                (Some(inner @ Value::Object(_)), Some(Value::Null)) => {
                    add_obligations(inner, &mut report.graph, &mut report.details)
                        .map_err(|reason| format!("{INVALID}: {reason}"))?;
                }
                (Some(Value::Null), Some(Value::String(failure)))
                    if matches!(failure.as_str(), "Compile" | "Panic") =>
                {
                    failed += 1;
                    let key = json!([path, grammar, failure]);
                    report.graph.labels.insert(
                        Node::Sink(format!("shared-file:{key}")),
                        [
                            format!("{grammar}: analysis failed ({failure})"),
                            path.clone(),
                        ],
                    );
                }
                _ => return Err(INVALID.into()),
            }
            unmatched += rows.len();
            let mut ordinals = BTreeMap::new();
            for row in rows {
                let language = row["language"].as_str().ok_or(INVALID)?;
                let callee = row["callee"].as_str().ok_or(INVALID)?;
                let at = row["at"].as_str().ok_or(INVALID)?;
                let causes = row["causes"]
                    .as_array()
                    .filter(|list| !list.is_empty() && list.iter().all(Value::is_string))
                    .ok_or(INVALID)?;
                let mut key = json!([
                    path,
                    language,
                    row["site"],
                    at,
                    callee,
                    row["start"],
                    row["end"],
                    causes
                ]);
                let ordinal = ordinals.entry(key.to_string()).or_insert(0usize);
                key.as_array_mut().unwrap().push(json!(*ordinal));
                *ordinal += 1;
                report.graph.labels.insert(
                    Node::Sink(format!("shared:{key}")),
                    [format!("{language}: {callee}"), at.into()],
                );
            }
        }
        // Recompute the placeholder after merging, not once per empty report.
        report.graph.labels.remove(&Node::NoData);
        if report
            .graph
            .edges
            .values()
            .any(|e| e.via.contains(&Node::NoData))
        {
            report
                .graph
                .labels
                .insert(Node::NoData, [NO_DATA.into(), String::new()]);
        }
    }
    let (summary, incomplete) = project_summary(project, sinks.len(), failed, unmatched);
    report.summary = Some(summary);
    report.incomplete = incomplete;
    let mut ordinals = BTreeMap::new();
    for sink in sinks {
        let language = sink["language"]
            .as_str()
            .ok_or("expected a syntax sink language")?;
        let callee = sink["callee"]
            .as_str()
            .ok_or("expected a syntax sink callee")?;
        let at = sink["at"]
            .as_str()
            .ok_or("expected a syntax sink location")?;
        let site = &sink["site"];
        let start = &sink["start"];
        let end = &sink["end"];
        let ordinal = ordinals
            .entry(json!([language, site, at, callee, start, end]).to_string())
            .or_insert(0usize);
        let key = json!([language, site, at, callee, start, end, *ordinal]);
        *ordinal += 1;
        report.graph.labels.insert(
            Node::Sink(format!("syntax:{key}")),
            [format!("{language}: {callee}"), at.into()],
        );
    }
    if report.graph.labels.is_empty() {
        report
            .graph
            .labels
            .insert(Node::NoData, [NO_DATA.into(), String::new()]);
    }
    Ok(report)
}

pub fn report(bytes: &[u8]) -> Result<Report, String> {
    let value: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    from_value(&value)
}

pub(crate) fn from_value(value: &Value) -> Result<Report, String> {
    if value["schema"] == "veryn.analysis/1" {
        return project_report(value);
    }
    deep_report(value)
}

fn add_obligations(
    value: &Value,
    graph: &mut Graph,
    details: &mut BTreeMap<String, Value>,
) -> Result<(), String> {
    if value["schema"] != "veryn.analysis/0" {
        return Err("expected veryn.analysis/0".into());
    }
    for item in value["obligations"]
        .as_array()
        .ok_or("expected an obligations array")?
    {
        graph.add(item)?;
        let edge = &graph.edges[item["id"].as_str().unwrap()];
        details.insert(edge.id.clone(), detail(item, edge.class));
    }
    Ok(())
}

fn deep_report(value: &Value) -> Result<Report, String> {
    let mut graph = Graph::default();
    let mut details = BTreeMap::new();
    add_obligations(value, &mut graph, &mut details)?;
    if graph.edges.is_empty() || graph.edges.values().any(|e| e.via.contains(&Node::NoData)) {
        graph
            .labels
            .insert(Node::NoData, [NO_DATA.into(), String::new()]);
    }
    Ok(Report {
        graph,
        details,
        summary: None,
        incomplete: !deep_clean(value),
    })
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

pub(crate) enum UnknownSink {
    Syntax,
    Shared,
    File,
}

pub(crate) fn unknown_sink(key: &str) -> Option<(UnknownSink, String)> {
    if key.starts_with("syntax:") {
        return Some((UnknownSink::Syntax, "UnsupportedLanguage".into()));
    }
    if let Some(raw) = key.strip_prefix("shared:") {
        let parts: Value = serde_json::from_str(raw).expect("serialized unmatched sink");
        let causes: Vec<_> = parts[7]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        return Some((UnknownSink::Shared, causes.join(", ")));
    }
    let raw = key.strip_prefix("shared-file:")?;
    let parts: Value = serde_json::from_str(raw).expect("serialized failed file");
    let cause = if parts[2] == "Compile" {
        "UnsupportedResolution"
    } else {
        "FrontendPanic"
    };
    Some((UnknownSink::File, cause.into()))
}

pub fn model_with_diff(after: &Report, before: Option<&Report>, diff: Option<&Diff>) -> Value {
    let mut labels: BTreeMap<&Node, &[String; 2]> = BTreeMap::new();
    if let Some(before) = before {
        labels.extend(&before.graph.labels);
    }
    labels.extend(&after.graph.labels);
    let mut counts = [0usize; 3];
    for node in labels.keys() {
        counts[node.lane()] += 1;
    }
    let mut ranks = [0; 3];
    let mut index = BTreeMap::new();
    let mut nodes = Vec::new();
    let mut roots = Vec::new();
    for (node, label) in labels {
        index.insert(node, nodes.len());
        let kind = match node {
            Node::Entrypoint(key) => {
                let entry: Value = serde_json::from_str(key).expect("serialized slice root");
                let mut text = format!("{} in {}", label[0], label[1]);
                if let Some(d) = entry["disambiguator"].as_u64() {
                    text.push_str(&format!(" #{d}"));
                }
                roots.push(json!({"value":nodes.len(),"text":line_safe(&text)}));
                "Entrypoint"
            }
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
        let mut point = json!({"kind":kind, "label":label, "layer":layer,
            "x":axis(rank % side), "y":([1,0,-1][layer]), "z":axis(rank / side)});
        if let Node::Sink(key) = node
            && let Some((kind, cause)) = unknown_sink(key)
        {
            point["syntax"] = json!(true);
            point["key"] = json!(key);
            point["class"] = json!("Unknown");
            point["cause"] = json!(cause);
            if matches!(kind, UnknownSink::File) {
                point["kind"] = json!("File");
            }
            point["inBefore"] = json!(before.is_some_and(|r| r.graph.labels.contains_key(node)));
            point["inAfter"] = json!(after.graph.labels.contains_key(node));
        }
        nodes.push(point);
    }
    let mut old = before.map(|r| paths(&r.graph, &index)).unwrap_or_default();
    let mut edges = Vec::new();
    for (key, (class, label)) in paths(&after.graph, &index) {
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
    let keys: BTreeSet<_> = after
        .details
        .values()
        .chain(before.into_iter().flat_map(|r| r.details.values()))
        .filter_map(|d| d["check"].as_str())
        .collect();
    let checks: Vec<_> = keys
        .into_iter()
        .map(|key| json!({"value":key,"text":line_safe(key)}))
        .collect();
    json!({"nodes":nodes,"edges":edges,"comparison":comparison,"unplaced":unplaced,
        "details":after.details,"detailsBefore":before.map(|r| &r.details),"checks":checks,"roots":roots})
}

pub fn html(after: &Report, before: Option<&Report>) -> String {
    html_with_diff(after, before, None)
}

pub fn html_with_diff(after: &Report, before: Option<&Report>, diff: Option<&Diff>) -> String {
    let mut header = String::new();
    if let Some(summary) = &after.summary {
        let prefix = if before.is_some() { "After: " } else { "" };
        header.push_str(&format!("<div>{prefix}{summary}</div>"));
    }
    if let Some(summary) = before.and_then(|r| r.summary.as_ref()) {
        header.push_str(&format!("<div>Before: {summary}</div>"));
    }
    // Preserve the legacy viewer and its CSP byte for byte on /0-only pages.
    let project_script;
    let (script, script_hash) = if header.is_empty() {
        (SCRIPT, SCRIPT_HASH)
    } else {
        project_script = SCRIPT.replace(
            r##"active ? "#ffbe43" : "#183249""##,
            r##"nodes[i].syntax ? colors.Unknown : active ? "#ffbe43" : "#183249""##,
        ).replace(
            "byId(\"details\").textContent = edges.filter",
            r#"byId("details").textContent = node.syntax ? `Unknown (${oneLine(node.cause)})\n${node.inAfter && node.inBefore ? "Both reports" : node.inBefore ? "Before only" : "After"}` : edges.filter"#,
        );
        (project_script.as_str(), PROJECT_SCRIPT_HASH)
    };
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
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'sha256-{script_hash}'; style-src 'sha256-{STYLE_HASH}'; img-src 'none'; connect-src 'none'; form-action 'none'; base-uri 'none'">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>WhyFlow | 3D view</title><style>{STYLE}</style><script>{script}</script></head>
<body><header><h1>WhyFlow <small>3D</small></h1>{header}{toggle}<label>Check <select id="check"><option value="">All checks</option></select></label><label>Entrypoint <select id="root"></select></label><button id="reset">Reset view</button></header>
<main><section><canvas tabindex="0" aria-label="Obligation paths" aria-describedby="help"></canvas>
<p id="help">Drag to rotate or scroll to zoom. With the map focused, use Left and Right to select a node, Up and Down to rotate, and + or - to zoom.</p></section>
<aside><div><button id="prev" aria-label="Previous node">Previous node</button><button id="next">Next node</button></div>
<p id="notice"></p><pre id="unplaced"></pre><p id="filtered"></p>
<article aria-live="polite"><small id="kind"></small><h2 id="name"></h2><p id="location"></p><pre id="details"></pre></article></aside></main>
<script type="application/json" id="veryn-data">{data}</script></body></html>"#
    )
}
