//! An offline authorization map. A row is a recorded operation, never a verdict
//! for the whole route. Keep the evidence usable without JavaScript.
mod assessment;
pub use assessment::{Assessment, Color, Pill, assessment, operation};
mod dossier;
mod graph;

use crate::{
    view3d::{self, line_safe, unknown_sink},
    whyflow::{Edge, EdgeClass, Graph, Node},
};
use serde_json::Value;
use std::{collections::BTreeMap, fmt::Write};

const CSS: &str = include_str!("map/map.css");
const JS: &str = include_str!("map/map.js");
const CSS_HASH: &str = "sY43hWMhTWwvMPids754ip3yvDVVSZfDns1MO6WlrTA=";
const JS_HASH: &str = "g8e6ypf/3bun4EzkaCAl3SKscWjlqh1rOb+lsp9EOEY=";

// Only escaped strings from the report enter HTML. Status keys, icons and
// element names are fixed here, including when the input is unrecognized.
fn esc(s: &str) -> String {
    line_safe(s)
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => esc(s),
        _ => esc(&value.to_string()),
    }
}

fn icon(path: &str) -> String {
    format!(
        r#"<svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="{path}"/></svg>"#
    )
}

const ROUTE: &str = "M5 3v12a4 4 0 0 0 4 4h6M5 10h6a5 5 0 0 0 5-5V3m-3 3 3-3 3 3m-7 10 3 3-3 3";
const DATABASE: &str =
    "M4 6c0-4.7 16-4.7 16 0s-16 4.7-16 0v12c0 4.7 16 4.7 16 0V6M4 12c0 4.7 16 4.7 16 0";
const CHEVRON: &str = "m9 6 6 6-6 6";
// Order routes by the most urgent operation they contain.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum State {
    Finding,
    Unknown,
    Other,
    Established,
}

impl State {
    fn badge(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Established => ("established", "Established", "M5 12l5 5 9-10"),
            Self::Finding => ("finding", "Finding", "M12 5v9m0 4v1"),
            Self::Unknown => (
                "unknown",
                "Unknown",
                "M8 9a4 4 0 1 1 6 3.5c-1.6.9-2 1.4-2 2.5m0 3v1",
            ),
            Self::Other => ("other", "Other", "M6 12h12"),
        }
    }
}

fn unknown_reason(reason: &str) -> String {
    format!(
        "{}<small>See docs/limits.md for context.</small>",
        esc(reason)
    )
}

struct Operation<'a> {
    state: State,
    label: String,
    check: String,
    target: String,
    row_key: Option<String>,
    sink: String,
    at: String,
    action: String,
    item: &'a Value,
    edge: Option<&'a Edge>,
}

impl<'a> Operation<'a> {
    fn new(item: &'a Value, graph: &'a Graph) -> Self {
        // from_value has already checked every obligation and its identity.
        let edge = &graph.edges[item["id"].as_str().unwrap()];
        let state = match edge.class {
            EdgeClass::Established if !edge.advisory => State::Established,
            EdgeClass::Possible | EdgeClass::Observed => State::Finding,
            EdgeClass::Unknown => State::Unknown,
            _ => State::Other,
        };
        let guards: Vec<_> = edge
            .via
            .iter()
            .filter(|n| matches!(n, Node::Guard(_)))
            .map(|n| graph.labels[n][0].trim_start_matches("guard fact: "))
            .collect();
        let binding = item["stable_requirement"]["resource_binding"]
            .as_str()
            .unwrap_or("");
        let check = match guards.as_slice() {
            _ if state == State::Unknown => {
                unknown_reason(edge.label.strip_prefix("Unknown: ").unwrap_or(&edge.label))
            }
            [one] => esc(one),
            [_, _, ..] => format!("{} guard sites", guards.len()),
            [] if state == State::Established && binding.starts_with("sql-reference:") => {
                "Reference table".into()
            }
            [] if state == State::Established => "Under the policy model".into(),
            [] if state == State::Finding => "Permission not established".into(),
            [] => esc(&edge.label),
        };
        let [callee, at] = &graph.labels[&edge.sink];
        // SQL bindings carry a table or a column. Do not infer one from a
        // function name when the report has no binding.
        let sql_key = binding
            .strip_prefix("sql-key:")
            .and_then(|s| s.split_once("<-"))
            .map(|(key, _)| key);
        let selector = sql_key
            .and_then(|key| key.rsplit_once('.'))
            .filter(|(table, column)| !table.is_empty() && !column.is_empty());
        let target = selector
            .map(|(table, _)| table)
            .or(sql_key)
            .or_else(|| binding.strip_prefix("sql-reference:"))
            .filter(|s| !s.is_empty())
            .unwrap_or(callee);
        let action = item["requirement"]["action"]
            .as_str()
            .or_else(|| item["stable_requirement"]["action"].as_str())
            .unwrap_or("Call");
        let label = if edge.advisory {
            format!("{} · Convention advisory", esc(&edge.label))
        } else {
            esc(&edge.label)
        };
        Self {
            state,
            label,
            check,
            target: esc(target),
            row_key: selector.map(|(_, column)| esc(column)),
            sink: esc(callee),
            at: esc(at),
            action: esc(action),
            item,
            edge: Some(edge),
        }
    }

    fn flow(&self, out: &mut String) {
        let (key, status, mark) = self.state.badge();
        let badge = if self.state == State::Other {
            self.label.as_str()
        } else {
            status
        };
        let selector = self.row_key.as_ref().map_or_else(String::new, |column| {
            format!("<small>Row chosen by {column}</small>")
        });
        write!(out,r#"<span class="flow" data-state="{key}">
<span class="connector"></span>
<span class="check card" title="{}"><span class="mark">{}</span><span class="copy"><strong>{badge}</strong><small>{}</small></span></span>
<span class="connector"></span>
<span class="sink card"><span class="glyph">{}</span><span class="copy"><b>{}</b>{selector}<small>{}</small></span><span class="action">{}</span></span>
</span>"#,self.label,icon(mark),self.check,icon(DATABASE),self.target,self.at,self.action).unwrap();
    }

    fn detail(&self, out: &mut String) {
        let (key, _, _) = self.state.badge();
        let item = self.item;
        let events = || item["evidence"].as_array().into_iter().flatten();
        let witnesses = || {
            events().flat_map(|event| {
                event["path_witness"]["steps"]
                    .as_array()
                    .into_iter()
                    .flatten()
            })
        };
        let finding_path = self.state == State::Finding && witnesses().next().is_some();
        write!(
            out,
            r#"<section data-state="{key}"><h3>{} <code>{}</code></h3>"#,
            self.label, self.at
        )
        .unwrap();
        if self.state == State::Finding {
            dossier::prompt(
                out,
                serde_json::json!({
                    "file":item["slice_root"]["repo_path"],"symbol":item["slice_root"]["qualified_symbol"],
                    "at":item["site"]["at"],"permission":item["requirement"]["pred"],
                    "action":item["requirement"]["action"],"class":item["state"]["Resolved"],
                    "cause":item["taints"][0]["cause"],
                }),
            );
        }
        if finding_path {
            out.push_str(
                "<p>The model found a path to this operation without the required check.</p>",
            );
        }
        out.push_str("<ul>");
        for e in events() {
            if let Some(origins) = e["fact_origins"].as_array().filter(|v| !v.is_empty()) {
                out.push_str("<li><b>Recorded guard sites</b><div class=\"guards\">");
                for origin in origins {
                    write!(
                        out,
                        "<div><b>{}</b><code>{}</code><small>{}</small></div>",
                        text(&origin["site"]["callee_hint"]),
                        text(&origin["at"]),
                        text(&origin["fact"])
                    )
                    .unwrap();
                }
                out.push_str("</div></li>");
            }
            for miss in e["near_misses"].as_array().into_iter().flatten() {
                step(
                    out,
                    "Other check",
                    &miss["at"],
                    &miss["guard"]["callee_hint"],
                    &miss["covers"],
                );
            }
        }
        if finding_path {
            out.push_str("<li><b>Path without the check</b>");
            for s in witnesses() {
                write!(out, " <code>{}</code>", text(&s["at"])).unwrap();
            }
            out.push_str("</li>");
        }
        for t in item["taints"].as_array().into_iter().flatten() {
            step(out, "Uncertainty", &t["at"], &t["cause"], &Value::Null);
        }
        write!(
            out,
            "<li><b>Operation</b> <code>{}</code> · {} · {}</li></ul>",
            self.at, self.sink, self.action
        )
        .unwrap();
        if let Some(edge) = self.edge {
            out.push_str(
                "<details class=\"model\"><summary>Model details and assumptions</summary>",
            );
            for s in witnesses() {
                write!(
                    out,
                    "<small>Witness <code>{}</code> · {}</small>",
                    text(&s["at"]),
                    text(&s["note"])
                )
                .unwrap();
            }
            let req = &item["requirement"];
            for (name, value) in [
                ("Principal", &req["principal"]),
                ("Resource", &req["resource"]),
                ("Binding", &item["stable_requirement"]["resource_binding"]),
            ] {
                if !value.is_null() {
                    write!(
                        out,
                        "<span class=\"meta\">{name} <code>{}</code></span>",
                        text(value)
                    )
                    .unwrap();
                }
            }
            if edge.via.contains(&Node::NoData) {
                out.push_str("<p>No guard data in this report.</p>");
            }
            for n in &edge.via {
                if let Node::Assumption(name, check) = n {
                    write!(
                        out,
                        "<div class=\"assumption\">Assumption <code>{}</code> · {}</div>",
                        esc(name),
                        esc(check)
                    )
                    .unwrap();
                }
            }
            write!(
                out,
                "<p>Obligation <code>{}</code></p></details>",
                esc(&edge.id)
            )
            .unwrap();
        }
        out.push_str("</section>");
    }
}

fn step(out: &mut String, name: &str, at: &Value, value: &Value, note: &Value) {
    write!(
        out,
        "<li><b>{name}</b> <code>{}</code> · {} {}</li>",
        text(at),
        text(value),
        text(note)
    )
    .unwrap();
}

fn routes<'a>(
    doc: &'a Value,
    graph: &'a Graph,
) -> BTreeMap<(String, String, String), Vec<Operation<'a>>> {
    let mut rows: BTreeMap<_, Vec<_>> = BTreeMap::new();
    let primary = if doc["schema"] == "veryn.analysis/1" {
        &doc["analysis"]
    } else {
        doc
    };
    let shared = doc["shared"]
        .as_object()
        .into_iter()
        .flat_map(|map| map.values())
        .filter(|_| doc["schema"] == "veryn.analysis/1")
        .map(|file| &file["report"]);
    for part in std::iter::once(primary).chain(shared) {
        for item in part["obligations"].as_array().into_iter().flatten() {
            let root = &item["slice_root"];
            let name = root["qualified_symbol"]
                .as_str()
                .unwrap_or("Unnamed handler");
            let mut title = esc(name);
            if let Some(n) = root["disambiguator"]
                .as_u64()
                .filter(|&n| n != 0 || name.contains("<anon>"))
            {
                write!(title, " #{n}").unwrap();
            }
            rows.entry((text(&root["repo_path"]), title, root.to_string()))
                .or_default()
                .push(Operation::new(item, graph));
        }
    }
    for (node, [name, at]) in &graph.labels {
        let Node::Sink(id) = node else { continue };
        if let Some((kind, reason)) = unknown_sink(id) {
            let file = match kind {
                view3d::UnknownSink::File => at.as_str(),
                _ => at.rsplitn(3, ':').nth(2).unwrap_or(at),
            };
            let why = esc(&reason);
            rows.entry((esc(file), "Route unavailable".into(), String::new()))
                .or_default()
                .push(Operation {
                    state: State::Unknown,
                    label: format!("Unknown · {why}"),
                    check: unknown_reason(&reason),
                    target: esc(name),
                    row_key: None,
                    sink: esc(name),
                    at: esc(at),
                    action: "Unanalyzed".into(),
                    item: &Value::Null,
                    edge: None,
                });
        }
    }
    rows
}

/// Render both saved report schemas using the same validation as the 3D view.
pub fn html(bytes: &[u8]) -> Result<String, String> {
    let doc: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if doc["schema"] == "veryn.dossier/0" {
        graph::render(&doc)
    } else {
        page(&doc, None, None)
    }
}

/// Open a change report on its three lanes with a plain-language summary.
pub fn simple(bytes: &[u8]) -> Result<String, String> {
    let doc: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    graph::render_simple(&doc)
}

/// Render a standalone change graph from a saved dossier.
pub fn dossier(bytes: &[u8]) -> Result<String, String> {
    let doc: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    graph::render(&doc)
}

/// Show two saved analyses, optionally annotated by a recorded diff.
pub fn comparison(after: &[u8], before: &[u8], diff: Option<&[u8]>) -> Result<String, String> {
    let diff = diff.map(view3d::diff).transpose()?;
    comparison_with_diff(after, before, diff.as_ref())
}

/// Use an already validated diff when the caller also supports the 3D view.
pub fn comparison_with_diff(
    after: &[u8],
    before: &[u8],
    diff: Option<&view3d::Diff>,
) -> Result<String, String> {
    let doc: Value = serde_json::from_slice(after).map_err(|e| e.to_string())?;
    let before: Value = serde_json::from_slice(before).map_err(|e| e.to_string())?;
    page(&doc, Some(&before), diff)
}

fn page(
    after: &Value,
    before: Option<&Value>,
    diff: Option<&view3d::Diff>,
) -> Result<String, String> {
    let mut out = start("Authorization map");
    dossier::controls(&mut out, before.is_some());
    out.push_str(r#"</div></header><main class="wrap"><h1>Authorization map</h1>"#);
    snapshot(&mut out, after, "After", before.is_some(), diff)?;
    if let Some(before) = before {
        snapshot(&mut out, before, "Before", true, diff)?;
    }
    Ok(finish(out))
}

fn start(title: &str) -> String {
    start_with_assets(title, CSS, CSS_HASH, JS_HASH)
}

fn start_with_assets(title: &str, css: &str, css_hash: &str, js_hash: &str) -> String {
    format!(
        r#"<!doctype html>
<html lang="en" class="dark"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'sha256-{css_hash}'; script-src 'sha256-{js_hash}'; base-uri 'none'; form-action 'none'; connect-src 'none'">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title} · veryn.</title><style>{css}</style></head>
<body><header><div class="wrap"><span class="logo">{}veryn<span>.</span></span><span class="file">Offline report</span>
"#,
        icon("M3 5l8 14L21 3M4 13l5 8M14 21l7-11")
    )
}

fn finish(out: String) -> String {
    finish_with_script(out, JS)
}

fn finish_with_script(mut out: String, script: &str) -> String {
    writeln!(out, "</main><script>{script}</script></body></html>").unwrap();
    out
}

fn snapshot(
    out: &mut String,
    doc: &Value,
    side: &str,
    paired: bool,
    diff: Option<&view3d::Diff>,
) -> Result<(), String> {
    let report = view3d::from_value(doc)?;
    let rows = routes(doc, &report.graph);
    let mut counts = BTreeMap::new();
    for op in rows.values().flatten() {
        *counts.entry(op.state).or_insert(0usize) += 1;
    }
    let total = counts.values().sum::<usize>();
    let unit = if total == 1 {
        "operation"
    } else {
        "operations"
    };
    let name = if paired { side } else { "Overview" };
    write!(out,r#"<section class="snapshot" data-snapshot="{side}"><div class="heading"><h2>{name}</h2><span class="count" role="status">{total} {unit}</span></div>"#).unwrap();
    dossier::trust(out, doc, report.incomplete, &counts, paired, diff);
    if paired {
        dossier::changes(out, diff, &report.graph);
    }
    if report.incomplete {
        out.push_str(r#"<p class="notice partial"><strong>This scan is incomplete.</strong> Some files or calls were not analyzed. An established row speaks only for its own operation.</p>"#);
    } else if report.summary.is_none() {
        out.push_str(r#"<p class="notice">This report does not say whether the whole project was analyzed. Use <code>veryn analyze --coverage --format json</code>.</p>"#);
    }
    if let Some(s) = &report.summary {
        write!(out, "<p class=\"coverage\">{}</p>", esc(s)).unwrap();
    }
    if rows.is_empty() {
        out.push_str("<section class=\"empty\"><h2>No operations to map</h2>");
        if doc["policy_status"] == "no policy" {
            out.push_str("<p>This is a source inventory. Add a reviewed <code>policy.toml</code> and run <code>veryn analyze</code> again to check access.</p>");
        } else {
            out.push_str("<p>The report has no recorded operations. This does not establish that access is checked.</p>");
        }
        out.push_str("</section>");
        inventory(out, doc);
    } else {
        write!(out,r#"<div class="tools"><label hidden>{}<input type="search" placeholder="Search routes or files" aria-label="Search routes or files" autocomplete="off"></label>
<div class="filters" role="group" aria-label="Filter by result"><button data-filter="all" aria-pressed="true">All</button>"#,icon("M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0zm-2 5 6 6")).unwrap();
        for state in [
            State::Established,
            State::Finding,
            State::Unknown,
            State::Other,
        ] {
            let (key, name, mark) = state.badge();
            let count = counts.get(&state).copied().unwrap_or_default();
            if state == State::Other && count == 0 {
                continue;
            }
            write!(out,r#"<button data-filter="{key}" aria-pressed="false"><span class="mark">{}</span>{name} <b>{}</b></button>"#,icon(mark),count).unwrap();
        }
        out.push_str(r#"</div></div><div class="diagram"><div class="columns"><span>Routes &amp; handlers</span><span>Checks</span><span>Sensitive operations</span></div>"#);
        // Stable sorting preserves the file and handler order within each group.
        let mut ordered: Vec<_> = rows.into_iter().collect();
        ordered.sort_by_cached_key(|(_, ops)| ops.iter().map(|op| op.state).min());
        for ((file, title, _), ops) in ordered {
            write!(out,r#"<details class="route"><summary><span class="entry card"><span class="glyph">{}</span><span class="copy"><b>{title}</b><small>{file}</small></span>{}</span><span class="lanes">"#,icon(ROUTE),icon(CHEVRON)).unwrap();
            for op in &ops {
                op.flow(out);
            }
            write!(
                out,
                r#"</span></summary><div class="path"><h2>Code path <code>{title}</code></h2>"#
            )
            .unwrap();
            for op in &ops {
                op.detail(out);
            }
            out.push_str("</div></details>");
        }
        out.push_str(r#"<p class="none" hidden>No matching routes. Try a different name or filter.</p></div>
<footer>Open a route to see its code path. Established applies only under the policy model. A finding needs review. Unknown is never a pass.</footer>"#);
    }
    out.push_str("</section>");
    Ok(())
}

fn inventory(out: &mut String, doc: &Value) {
    let Some(languages) = doc["coverage"]["languages"]
        .as_array()
        .filter(|a| !a.is_empty())
    else {
        return;
    };
    out.push_str("<table><caption>Source inventory</caption><thead><tr><th>Language</th><th>Files</th><th>Functions</th><th>Sites</th></tr></thead><tbody>");
    for row in languages {
        out.push_str("<tr>");
        for key in ["language", "files", "functions", "sink_sites"] {
            write!(out, "<td>{}</td>", text(&row[key])).unwrap();
        }
        out.push_str("</tr>");
    }
    out.push_str("</tbody></table>");
}
