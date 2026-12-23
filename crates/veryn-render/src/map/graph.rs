//! Layout uses fixed card slots. Only an explicit import can create an edge.
mod inline;
mod layout;
mod simple;
use super::{dossier, esc, finish, start, text};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

const LIMIT: usize = 6;
const LANES: [&str; 3] = [
    "Importers",
    "Changed Modules &amp; Guards",
    "Downstream Impact &amp; Sinks",
];

use super::{
    Color,
    assessment::{self, issue, result},
    line_safe,
};
use Color::*;

struct Card<'a> {
    id: usize,
    node: Option<&'a Value>,
    tone: Color,
    title: String,
    path: String,
    label: String,
    reason: String,
    preview: String,
    before: Option<super::Pill>,
    after: Option<super::Pill>,
}

fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
fn number(v: &Value) -> String {
    v.as_u64()
        .map_or_else(|| "not recorded".into(), |n| n.to_string())
}

// A past edge alone cannot establish that the importer still refers to the
// deleted file. Require an unresolved import at the same unchanged location.
fn deleted_dependencies(graph: &Value, plain: bool) -> BTreeSet<&str> {
    let deleted: BTreeSet<_> = array(&graph["nodes"])
        .iter()
        .filter(|n| n["change"] == "deleted" || (plain && n["change"] == "renamed"))
        .filter_map(|n| n["id"].as_str())
        .collect();
    let unresolved: BTreeSet<_> = array(&graph["unknown"])
        .iter()
        .filter(|g| g["side"] == "head" && g["reason"] == "unresolved_import")
        .filter_map(|g| Some((g["path"].as_str()?, g["line"].as_u64()?)))
        .collect();
    array(&graph["edges"])
        .iter()
        .filter(|edge| (plain || edge["kind"] == "import") && edge["side"] == "base")
        .filter_map(|edge| {
            let from = edge["from"].as_str()?;
            let line = edge["line"].as_u64()?;
            (line > 0
                && deleted.contains(edge["to"].as_str()?)
                && unresolved.contains(&(from, line)))
            .then_some(from)
        })
        .collect()
}

fn file_card<'a>(i: usize, n: &'a Value, unknown: bool) -> Result<(usize, Card<'a>), String> {
    let path = n["path"]
        .as_str()
        .filter(|p| !p.is_empty())
        .ok_or("missing node path")?;
    let hop = n["hop"]
        .as_u64()
        .filter(|&v| v <= 2)
        .ok_or("invalid import hop")?;
    let change = match n["change"].as_str() {
        Some("modified") => "Changed",
        Some("added") => "Added",
        Some("deleted") => "Deleted",
        Some("renamed") => "Renamed",
        Some("none") if hop == 1 => "1 hop",
        Some("none") if hop == 2 => "2 hops",
        _ => "Unknown",
    };
    let importers = match n["importers_state"].as_str() {
        Some("read") => "",
        Some("partial") => "importers partially determined",
        _ => "importers not determined",
    };
    let (tone, label) = if !importers.is_empty() {
        (Gray, format!("{change} · {importers}"))
    } else if unknown
        || change == "Unknown"
        || n["symbols_state"] != "read"
        || n["hunks_state"] != "complete"
    {
        (Gray, format!("{change} · Unknown"))
    } else if hop == 0 {
        (Blue, change.to_owned())
    } else {
        (Neutral, change.to_owned())
    };
    let name = path.rsplit('/').next().unwrap_or(path);
    let reason = if hop == 0 {
        format!("{change} module")
    } else {
        format!(
            "Untouched file linked by {hop} import hop(s). An import does not establish a call."
        )
    };
    Ok((
        usize::from(hop == 0),
        Card {
            id: i,
            preview: String::new(),
            before: None,
            after: None,
            node: Some(n),
            tone,
            title: esc(name),
            path: esc(path),
            label,
            reason,
        },
    ))
}

fn importer_summary(node: &Value, counts: &Value, n: usize, incomplete: bool) -> String {
    let mut gaps = Vec::new();
    for (key, one, many) in [
        ("imports_unknown", "import unknown", "imports unknown"),
        ("files_skipped", "file skipped", "files skipped"),
        (
            "files_imports_not_read",
            "file with imports not read",
            "files with imports not read",
        ),
    ] {
        match counts[key].as_u64() {
            Some(0) => (),
            Some(v) => gaps.push(format!("{v} {}", if v == 1 { one } else { many })),
            None => gaps.push(format!("{many} not recorded")),
        }
    }
    // The graph stops at two hops. It also omits paths through Python
    // packages and Rust modules beyond the first hop.
    let covered = node["hop"] == 0
        || (node["hop"] == 1
            && node["language"]
                .as_str()
                .is_some_and(|lang| !matches!(lang, "python" | "rust")));
    let read = covered && node["importers_state"] == "read";
    let package = node["same_package"].as_u64();
    let mut label = if n == 0 {
        if read
            && !incomplete
            && package.is_some()
            && !["imports_unknown", "files_skipped", "files_imports_not_read"]
                .iter()
                .any(|k| !counts[*k].is_u64())
        {
            "No importers found".to_string()
        } else {
            "Importers not determined".to_string()
        }
    } else {
        let prefix = if read && gaps.is_empty() && !incomplete {
            ""
        } else {
            "at least "
        };
        let noun = if n == 1 {
            "file imports"
        } else {
            "files import"
        };
        let suffix = if read {
            ""
        } else {
            "; other importers not determined"
        };
        format!("{prefix}{n} {noun} it{suffix}")
    };
    if !gaps.is_empty() {
        write!(label, "; {}", gaps.join(", ")).unwrap();
    }
    if let Some(count) = package.filter(|v| *v > 0) {
        write!(
            label,
            "; {count} more {} in this package can use it without an import",
            if count == 1 { "file" } else { "files" }
        )
        .unwrap();
    }
    label
}

fn source(out: &mut String, node: &Value) {
    if let Some(old) = node["old_path"].as_str() {
        write!(out, "<p>Previous path <code>{}</code></p>", esc(old)).unwrap();
    }
    if !assessment::analyzed(node) || !node["hunks"].is_array() || !node["symbols"].is_array() {
        out.push_str(match node["hunks_state"].as_str() {
            Some("not_shown") => "<p>Content not shown because this file was not analyzed.</p>",
            Some("binary") => "<p>Binary file. No text excerpt.</p>",
            _ => "<p>Unknown source coverage. No analyzed source available.</p>",
        });
        return;
    }
    for symbol in array(&node["symbols"]) {
        write!(
            out,
            "<p><code>{}</code> · {} · line {} → {}</p>",
            text(&symbol["name"]),
            text(&symbol["change"]),
            number(&symbol["base_line"]),
            number(&symbol["head_line"])
        )
        .unwrap();
    }
    let hunks = array(&node["hunks"]);
    if node["hunks_state"] != "complete" || hunks.is_empty() {
        out.push_str(match node["hunks_state"].as_str() {
            Some("cut") => "<p>Source excerpt truncated.</p>",
            _ => "<p>No changed lines recorded for this file.</p>",
        });
    }
    for hunk in hunks {
        write!(
            out,
            r#"<div class="hunk"><h3>Before · {}:{} &nbsp; After · {}:{}</h3><pre>"#,
            text(
                node.get("old_path")
                    .filter(|v| v.is_string())
                    .unwrap_or(&node["path"])
            ),
            number(&hunk["base_start"]),
            text(&node["path"]),
            number(&hunk["head_start"])
        )
        .unwrap();
        for line in array(&hunk["lines"]) {
            let Some(line) = line.as_str() else {
                out.push_str("Unknown line\n");
                continue;
            };
            let class = match line.as_bytes().first() {
                Some(b'+') => "insert",
                Some(b'-') => "delete",
                _ => "context",
            };
            let code = line.split('\t').map(esc).collect::<Vec<_>>().join("\t");
            write!(out, r#"<span class="{class}">{code}</span>"#).unwrap();
        }
        out.push_str("</pre></div>");
    }
}

fn card(out: &mut String, c: &Card<'_>, compact: bool) {
    let kind = if compact { "compact-node" } else { "node" };
    let change = c.node.and_then(|n| n["change"].as_str()).unwrap_or("");
    let absent = match change {
        "added" => "Before",
        "deleted" => "After",
        _ => "",
    };
    write!(out,r#"<button class="{kind}" data-open="n{}" data-tone="{}" data-absent="{absent}" title="{}""#,c.id,c.tone.as_str(),c.path).unwrap();
    if c.before.is_none()
        && c.node
            .is_some_and(|n| n["hop"] == 0 && c.path == text(&n["path"]))
    {
        out.push_str(" data-change");
    }
    for (side, state) in [("before", &c.before), ("after", &c.after)] {
        if let Some(p) = state {
            write!(
                out,
                r#" data-{side}="{}" data-{side}-tone="{}""#,
                esc(&p.word),
                p.color.as_str()
            )
            .unwrap();
        }
    }
    if change == "renamed"
        && c.after.is_none()
        && let Some(old) = c.node.and_then(|v| v["old_path"].as_str())
    {
        write!(out, r#" data-old="{}""#, esc(old)).unwrap();
    }
    write!(
        out,
        r#"><span class="node-label">{}</span><b>{}</b><code>{}</code>"#,
        c.label, c.title, c.path
    )
    .unwrap();
    if !c.preview.is_empty() {
        write!(out, r#"<span class="preview">{}</span>"#, c.preview).unwrap();
    }
    out.push_str("</button>");
}

fn worst_color(colors: impl Iterator<Item = Color>) -> Color {
    colors.min().unwrap_or(Gray)
}

#[test]
fn overflow_color_does_not_depend_on_order() {
    for (expected, other) in [
        (Red, Gray),
        (Amber, Gray),
        (Gray, Blue),
        (Blue, Neutral),
        (Neutral, Green),
        (Gray, Green),
    ] {
        let colors = std::iter::repeat_n(other, 20).chain([expected]);
        assert_eq!(worst_color(colors.clone()), expected);
        assert_eq!(worst_color(colors.rev()), expected);
    }
}

fn overflow(out: &mut String, cards: &[Card<'_>], lane: usize, plain: bool) {
    if cards.is_empty() {
        return;
    }
    let noun = if plain {
        ["dependent files", "changed files", "checks"][lane]
    } else {
        ["untouched importers", "changed files", "impacts"][lane]
    };
    let worst = worst_color(cards.iter().map(|c| c.tone));
    write!(
        out,
        r#"<details class="more" data-tone="{}"{}><summary>+{} {noun}"#,
        worst.as_str(),
        if plain && lane != 0 && cards.iter().any(|c| !c.preview.is_empty()) {
            " open"
        } else {
            ""
        },
        cards.len()
    )
    .unwrap();
    let labels = if plain {
        [(Red, "to review"), (Amber, "to check"), (Gray, "unclear")]
    } else {
        [(Red, "findings"), (Amber, "attention"), (Gray, "Unknown")]
    };
    for (tone, word) in labels {
        let n = cards.iter().filter(|c| c.tone == tone).count();
        if n > 0 {
            write!(out, " · {n} {word}").unwrap();
        }
    }
    out.push_str("</summary>");
    for c in cards {
        card(out, c, true);
    }
    out.push_str("</details>");
}

fn edge_label(edge: &Value) -> (&'static str, String) {
    let (class, verb) = match edge["kind"].as_str() {
        Some("import") => ("import", "imports".into()),
        Some("passage") => ("passage", "loads on the way".into()),
        _ => ("other", text(&edge["kind"])),
    };
    let history = match (class, edge["side"].as_str()) {
        ("import", Some("base")) => " · imported it before",
        (_, Some("base")) => " · before only",
        (_, Some("head")) => " · after only",
        _ => " · both versions",
    };
    (
        class,
        format!(
            "{}:{} {verb} {}{history}",
            text(&edge["from"]),
            number(&edge["line"]),
            text(&edge["to"])
        ),
    )
}

fn paths(
    out: &mut String,
    graph: &Value,
    positions: &BTreeMap<&str, (usize, usize, usize)>,
    height: usize,
) {
    write!(out,r#"<svg class="wires" width="100%" height="{height}" viewBox="0 0 1000 {height}" preserveAspectRatio="none" aria-label="Recorded connections">"#).unwrap();
    let mut labels = BTreeSet::new();
    for edge in array(&graph["edges"]) {
        let (Some(from), Some(to)) = (edge["from"].as_str(), edge["to"].as_str()) else {
            continue;
        };
        let (Some(&(a, r, i)), Some(&(b, s, j))) = (positions.get(from), positions.get(to)) else {
            continue;
        };
        let side = match edge["side"].as_str() {
            Some("base") => "Before",
            Some("head") => "After",
            Some("both") => "Both",
            _ => continue,
        };
        let (x, y) = (a * 350 + 20, b * 350 + 20);
        let (x1, x2, c1, c2) = if a == b {
            (x, x, x - 20, x - 20)
        } else if a < b {
            (x + 260, y, x + 326, y - 66)
        } else {
            (x, y + 260, x - 66, y + 326)
        };
        let (y1, y2) = (r * 118 + 57, s * 118 + 61);
        let (class, label) = edge_label(edge);
        let mid = (y1 + y2) / 2;
        let label_x = if a == b { x - 10 } else { 325 };
        let caption = if class == "import" && labels.insert((label_x, mid)) {
            if a == b {
                format!(
                    r#"<text transform="translate({label_x} {mid}) rotate(-90)" text-anchor="middle">imports</text>"#
                )
            } else {
                format!(
                    r#"<text x="{label_x}" y="{}" text-anchor="middle">imports</text>"#,
                    mid - 6
                )
            }
        } else {
            String::new()
        };
        let marker = match class {
            "import" => {
                let tail = if c2 < x2 { x2 - 10 } else { x2 + 10 };
                format!(
                    r#"<polygon class="arrow" points="{x2},{y2} {tail},{} {tail},{}"/>"#,
                    y2 - 5,
                    y2 + 5
                )
            }
            "passage" => format!(r#"<circle cx="{x2}" cy="{y2}" r="3"/>"#),
            _ => String::new(),
        };
        write!(out,r#"<g class="{class}" role="button" tabindex="0" data-open="n{i}" data-peer="n{j}" data-side="{side}" aria-label="{label}"><title>{label}</title><path d="M{x1} {y1} C{c1} {y1} {c2} {y2} {x2} {y2}"/>{marker}{caption}</g>"#).unwrap();
    }
    out.push_str("</svg>");
}

fn pin(out: &mut String, doc: &Value) {
    for (side, label) in [("base", "Before"), ("head", "After")] {
        let rev = &doc[side];
        let commit = rev["commit"]
            .as_str()
            .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()));
        write!(
            out,
            "<span>{label} <b>{}</b> <code>{}</code></span>",
            text(&rev["label"]),
            commit.unwrap_or("not pinned")
        )
        .unwrap();
    }
}

fn overlay<'a>(
    id: usize,
    at: &str,
    label: &str,
    reason: &str,
    tone: Color,
    files: &BTreeMap<&str, &'a Value>,
) -> Card<'a> {
    let node = assessment::file(at)
        .and_then(|path| files.get(path))
        .copied();
    Card {
        id,
        preview: String::new(),
        before: None,
        after: None,
        node,
        tone,
        title: esc(label),
        path: if at.is_empty() {
            "No location recorded".into()
        } else {
            esc(at)
        },
        label: match tone {
            Red => "Review required",
            Amber => "Needs attention",
            Green => "Auth policy",
            _ => "Recorded evidence",
        }
        .to_string(),
        reason: esc(reason),
    }
}

fn overlays<'a>(
    doc: &Value,
    files: &BTreeMap<&str, &'a Value>,
    cards: &mut Vec<Card<'a>>,
    start: usize,
    auth: Color,
) {
    let mut placed = BTreeSet::new();

    if doc["diff"]["schema"] == "veryn.diff/0" {
        for row in array(&doc["diff"]["entries"]) {
            let mut pill = result(doc, row);
            if pill.color == Green && auth != Green {
                pill = super::Pill::new("auth_policy", Gray, "Not checked");
                pill.reason = "The comparison does not establish complete coverage.".into();
            }
            let at = row["head"]["at"]
                .as_str()
                .or_else(|| row["base"]["at"].as_str())
                .unwrap_or("");
            let class = row["class"].as_str().unwrap_or("");
            placed.insert((class, at));
            let mut reason = format!(
                "{} · {class}",
                row["callee_hint"].as_str().unwrap_or("Operation")
            );
            for (name, key) in [("Before", "base"), ("After", "head")] {
                let entry = &row[key];
                if let Some(at) = entry["at"].as_str() {
                    write!(reason, " · {name} {at}").unwrap();
                }
                for field in ["causes", "missing"] {
                    for value in array(&entry[field]).iter().filter_map(Value::as_str) {
                        write!(reason, " · {field} {value}").unwrap();
                    }
                }
            }
            if !pill.reason.is_empty() {
                write!(reason, " · {}", pill.reason).unwrap();
            }
            let mut card = overlay(
                start + cards.len(),
                at,
                &pill.word,
                &reason,
                pill.color,
                files,
            );
            let side = |key: &str| {
                if !doc["diff"][key].is_object() || row.get(key).is_none() {
                    return super::Pill::new("auth_policy", Gray, "Not checked");
                }
                if row[key].is_null() {
                    return super::Pill::new("auth_policy", Neutral, "Absent");
                }
                if key == "head" && row[key]["state"] == "EstablishedUnderModel" {
                    return pill.clone();
                }
                assessment::operation(Some(&Value::Null), Some(&row[key]), None)
            };
            card.before = Some(side("base"));
            card.after = Some(side("head"));
            cards.push(card);
        }
    }
    for item in array(&doc["issues"]) {
        let at = item["at"].as_str().unwrap_or("");
        let kind = item["kind"].as_str().unwrap_or("");
        if placed.contains(&(kind, at)) && !at.is_empty() {
            continue;
        }
        let pill = issue(doc, item);
        let reason = format!(
            "{kind} · {}",
            item["hint"].as_str().unwrap_or("No reason recorded")
        );
        cards.push(overlay(
            start + cards.len(),
            at,
            &pill.word,
            &reason,
            pill.color,
            files,
        ));
    }
}

fn badges(out: &mut String, evidence: &super::Assessment) {
    out.push_str(r#"<dl class="trust">"#);
    for p in evidence.pills.iter().chain(evidence.rollout.iter()) {
        let name = match p.key {
            "blast_radius" => "Blast Radius",
            "auth_policy" => "Auth Policy · Experimental",
            "boundary_links" => "Boundary Links · Experimental",
            "coverage" => "Coverage / Unknowns",
            _ => "Rollout Skew · Experimental",
        };
        write!(
            out,
            r#"<div data-tone="{}"><dt>{name}</dt><dd>{}</dd>"#,
            p.color.as_str(),
            esc(&p.word)
        )
        .unwrap();
        if !p.reason.is_empty() {
            write!(out, "<small>{}</small>", esc(&p.reason)).unwrap();
        }
        out.push_str("</div>");
    }
    out.push_str("</dl>");
}

fn unknowns(out: &mut String, doc: &Value, coverage: &str, plain: bool) {
    let graph = &doc["graph"];
    let mut details = String::new();
    let entries = array(&graph["unknown"]);
    let mut listed = entries.len() as u64;
    for entry in entries {
        write!(
            details,
            "<p><code>{}:{}</code> · {} · {}</p>",
            text(&entry["path"]),
            number(&entry["line"]),
            text(&entry["side"]),
            text(&entry["reason"])
        )
        .unwrap();
    }
    for (side, version) in [("base", "Before"), ("head", "After")] {
        for (key, group, label) in [
            ("http", "route", "HTTP route"),
            ("http", "client", "HTTP client"),
            ("rpc", "rpc_server", "RPC server"),
            ("rpc", "rpc_client", "RPC client"),
            ("rpc", "producer", "Producer"),
            ("rpc", "consumer", "Consumer"),
        ] {
            for item in array(&doc[key][side][group])
                .iter()
                .filter(|row| row["status"] != "static")
            {
                let cause = item["cause"]
                    .as_str()
                    .or_else(|| item["status"].as_str())
                    .unwrap_or("Unknown");
                write!(
                    details,
                    "<p>{version} · {label} · <code>{}</code> · {}</p>",
                    text(&item["at"]),
                    esc(cause)
                )
                .unwrap();
                listed += 1;
            }
        }
    }
    let reported = doc["unknown"].as_u64();
    let total = reported.unwrap_or_default().max(listed);
    if plain && reported == Some(0) && listed == 0 && graph["unknown"].is_array() {
        return;
    }
    let title = if reported.is_none() && listed == 0 || plain && total == 0 {
        "Count not recorded".into()
    } else {
        format!("{total} unresolved entries")
    };
    write!(
        out,
        r#"<details class="index unknowns"><summary>{} · {title}</summary><p>{}</p>"#,
        if plain {
            "What veryn could not tell"
        } else {
            "Unknowns"
        },
        esc(coverage)
    )
    .unwrap();
    if !graph["unknown"].is_array() {
        out.push_str("<p>Graph entries not recorded.</p>");
    }
    out.push_str(&details);
    if total > listed {
        let remaining = total - listed;
        let noun = if remaining == 1 {
            "unknown"
        } else {
            "unknowns"
        };
        write!(
            out,
            "<p>{remaining} additional {noun} without itemized evidence in this panel.</p>"
        )
        .unwrap();
    } else if reported.is_some_and(|n| n < listed) {
        out.push_str("<p>Counts disagree. More entries are recorded than the receipt reports.</p>");
    }
    out.push_str("</details>");
}

fn columns(
    out: &mut String,
    graph: &Value,
    layout: &layout::Layout<'_>,
    lanes: &[Vec<Card<'_>>; 3],
    plain: bool,
) {
    out.push_str(r#"<div class="board" tabindex="0" role="region" aria-label="Change graph"><div class="grid"><div class="lane-names">"#);
    let labels = if plain {
        ["Files that depend on it", "Changed files", "What to check"]
    } else {
        LANES
    };
    for label in labels {
        write!(out, "<h2>{label}</h2>").unwrap();
    }
    out.push_str("</div>");
    let mut groups = layout::blocks(layout, lanes);
    if groups.is_empty() {
        groups.push(Default::default());
    }
    for (index, block) in groups.iter().enumerate() {
        let mut positions = BTreeMap::new();
        let mut rows = 1;
        for (lane, cards) in block.iter().enumerate() {
            rows = rows.max(cards.len());
            if lane == 2 {
                continue;
            }
            for (r, c) in cards.iter().enumerate() {
                if let Some(id) = c.node.and_then(|n| n["id"].as_str()) {
                    positions.insert(id, (lane, r, c.id));
                }
            }
        }
        write!(
            out,
            r#"<div class="lane-body cluster" role="group" aria-label="Change group {}">"#,
            index + 1
        )
        .unwrap();
        paths(out, graph, &positions, rows * 118);
        for (lane, cards) in block.iter().enumerate() {
            out.push_str(r#"<div class="lane">"#);
            if index == 0 && lanes[lane].is_empty() {
                out.push_str(match lane {
                    0 if plain => "<p>No dependent files listed</p>",
                    0 => "<p>See Blast Radius and Coverage for the limits of this scan.</p>",
                    1 if plain => "<p>No file cards available</p>",
                    1 => "<p>No changes recorded</p>",
                    _ => "<p>Not checked</p>",
                });
            }
            for c in cards {
                card(out, c, false);
            }
            out.push_str("</div>");
        }
        out.push_str("</div>");
    }
    if lanes.iter().any(|lane| lane.len() > LIMIT) {
        out.push_str(r#"<div class="lane-body overflow">"#);
        for (lane, cards) in lanes.iter().enumerate() {
            out.push_str(r#"<div class="lane">"#);
            overflow(out, cards.get(LIMIT..).unwrap_or_default(), lane, plain);
            out.push_str("</div>");
        }
        out.push_str("</div>");
    }
    out.push_str("</div></div>");
}

pub(super) fn render(doc: &Value) -> Result<String, String> {
    render_map(doc, false)
}

pub(super) fn render_simple(doc: &Value) -> Result<String, String> {
    render_map(doc, true)
}

fn render_map(doc: &Value, plain: bool) -> Result<String, String> {
    if doc["schema"] != "veryn.dossier/0" {
        return Err("expected veryn.dossier/0".into());
    }
    let graph = &doc["graph"];
    let nodes = graph["nodes"].as_array().ok_or("missing graph nodes")?;
    let edges = graph["edges"].as_array().ok_or("missing graph edges")?;
    let mut importers: [BTreeMap<&str, BTreeSet<&str>>; 2] = Default::default();
    for e in edges {
        if e["kind"] == "import"
            && let (Some(from), Some(to)) = (e["from"].as_str(), e["to"].as_str())
        {
            for (side, opposite) in ["head", "base"].iter().enumerate() {
                if e["side"] != *opposite {
                    importers[side].entry(to).or_default().insert(from);
                }
            }
        }
    }
    let mut lanes: [Vec<Card<'_>>; 3] = Default::default();
    let mut ids = BTreeSet::new();
    let mut files = BTreeMap::new();
    let deleted = deleted_dependencies(graph, plain);
    let gaps: BTreeSet<_> = array(&graph["unknown"])
        .iter()
        .filter_map(|v| v["path"].as_str())
        .collect();
    for (i, n) in nodes.iter().enumerate() {
        let id = n["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("missing node id")?;
        let path = n["path"].as_str().ok_or("missing node path")?;
        if !ids.insert(id) || files.insert(path, n).is_some() {
            return Err("duplicate graph node".into());
        }
        let (lane, mut c) = file_card(i, n, gaps.contains(path))?;
        if lane == 0 && n["change"] == "none" && deleted.contains(id) {
            c.tone = Amber;
            if plain {
                c.reason = "This unchanged file still imports a deleted or moved file. The import at that line is now unresolved.".into();
            } else {
                c.label = format!("{} · imports a deleted file", c.label);
                c.reason="This unchanged file imported a file that was deleted. The import at that line is now unresolved.".into();
            }
        }
        lanes[lane].push(c);
    }
    for edge in edges {
        if edge["kind"].as_str().is_none_or(str::is_empty)
            || !["from", "to"]
                .iter()
                .all(|k| edge[*k].as_str().is_some_and(|s| ids.contains(s)))
            || !matches!(edge["side"].as_str(), Some("base" | "head" | "both"))
        {
            return Err("invalid graph edge".into());
        }
    }
    let evidence = assessment::assessment(doc);
    overlays(
        doc,
        &files,
        &mut lanes[2],
        nodes.len(),
        evidence.pills[1].color,
    );
    if plain {
        inline::prepare(doc, &mut lanes, &files);
    }
    let mut by_file = BTreeMap::new();
    for card in &lanes[2] {
        if let Some(path) = card.node.and_then(|n| n["path"].as_str()) {
            let worst = by_file.entry(path).or_insert(card.tone);
            *worst = (*worst).min(card.tone);
        }
    }
    for card in lanes[..2].iter_mut().flatten() {
        if let Some(tone) = card
            .node
            .and_then(|n| n["path"].as_str())
            .and_then(|p| by_file.get(p))
        {
            if *tone <= Gray {
                card.tone = card.tone.min(*tone);
                let word = match tone {
                    Red => "Finding",
                    Amber => "Attention",
                    _ => "Unknown",
                };
                if !card.label.contains(word) {
                    card.label = format!("{word} · {}", card.label);
                }
            } else if *tone == Green
                && card.tone != Gray
                && card
                    .node
                    .is_some_and(|n| assessment::analyzed(n) && n["same_package"].is_u64())
            {
                card.tone = Green;
                card.label.push_str(" · Established");
            }
        }
    }
    let layout = layout::Layout::new(graph);
    layout::rank(&layout, &mut lanes);
    let counts = &graph["counts"];
    let incomplete = if plain {
        simple::partial(doc)
    } else {
        // Older reports can lack coverage. A stopped scan records why it is missing.
        // A limit can omit changed files above the graph cap or files the graph
        // did not reach before its deadline.
        simple::missing_components(doc, doc["not_checked"]["http"].is_string())
            || array(&graph["unknown"])
                .iter()
                .any(|row| row["reason"] == "limit")
    };
    let mut out = if plain {
        simple::opening(doc, &mut lanes, &evidence, incomplete, &deleted)
    } else {
        let mut out = start("Change review");
        dossier::controls(&mut out, true);
        out.push_str(r#"</div></header><main class="wrap review"><h1>Change review</h1><section class="snapshot" data-snapshot="Diff"><div class="revisions">"#);
        pin(&mut out, doc);
        out.push_str("</div>");
        badges(&mut out, &evidence);
        let unread = &counts["files_imports_not_read"];
        let label = match (incomplete, unread.as_u64()) {
            (true, Some(0)) => "not determined".to_owned(),
            (true, Some(n)) => format!("at least {n}"),
            _ => number(unread),
        };
        write!(out,r#"<p class="scope">Comparison across both versions · {} external imports · Files with imports not read · {label}</p>"#,number(&counts["imports_external"])).unwrap();
        out.push_str(r#"<div class="key"><span data-tone="blue">Changed</span><span data-tone="green">Established</span><span data-tone="red">Finding</span><span data-tone="amber">Attention</span><span data-tone="gray">Unknown</span><small>Arrows point to imported files. Dots mark files loaded on the way.</small></div>"#);
        out
    };
    if edges
        .iter()
        .any(|e| e["side"] == "base" && e["kind"] == "import")
    {
        out.push_str(r#"<p class="history">Dashed line · imported it before</p>"#);
    }
    columns(&mut out, graph, &layout, &lanes, plain);
    for card in lanes[2]
        .iter()
        .filter(|c| c.node.is_none() && c.preview.is_empty())
    {
        write!(out,r#"<button class="unplaced" data-open="n{}" data-tone="{}">Unplaced · {} <code>{}</code></button>"#,card.id,card.tone.as_str(),card.title,card.path).unwrap();
    }
    let brief = doc["brief"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(line_safe);
    out.push_str(r#"<p class="privacy">This file contains project source code. Review it before sharing.</p>"#);
    if let Some(brief) = brief.as_ref() {
        let action = if array(&doc["issues"])
            .iter()
            .any(|issue| issue["kind"].as_str().is_some_and(|kind| !kind.is_empty()))
        {
            "Copy Fix Prompt"
        } else {
            "Copy review notes"
        };
        write!(out,r#"<div class="fix"><button class="copy-fix" hidden>{action}</button><textarea readonly hidden aria-label="Fix prompt">{}</textarea></div>"#,esc(brief)).unwrap();
    }
    if !edges.is_empty() {
        write!(
            out,
            r#"<details class="index"><summary>All {} recorded connections</summary>"#,
            edges.len()
        )
        .unwrap();
        let ids: BTreeMap<_, _> = nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n["id"].as_str().unwrap(), i))
            .collect();
        for e in edges {
            let from = e["from"].as_str().unwrap();
            let to = e["to"].as_str().unwrap();
            write!(
                out,
                r#"<button data-open="n{}" data-peer="n{}" data-side="{}">{}</button>"#,
                ids[from],
                ids[to],
                match e["side"].as_str() {
                    Some("base") => "Before",
                    Some("head") => "After",
                    _ => "Both",
                },
                edge_label(e).1
            )
            .unwrap();
        }
        out.push_str("</details>");
    }
    unknowns(&mut out, doc, &evidence.pills[3].word, plain);
    out.push_str(r#"</section><dialog aria-label="Source and evidence"><form method="dialog"><button aria-label="Close source">Close</button></form><h2>Source and evidence</h2><div class="pins">"#);
    pin(&mut out, doc);
    out.push_str(r#"</div><div class="drawer"></div></dialog>"#);
    let index: BTreeMap<_, _> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n["path"].as_str().unwrap(), i))
        .collect();
    for c in lanes.iter().flatten() {
        write!(
            out,
            r#"<template id="n{}"><article data-tone="{}"><h3>{}</h3><code>{}</code><p>{}</p>"#,
            c.id,
            c.tone.as_str(),
            c.title,
            c.path,
            c.reason
        )
        .unwrap();
        if let (Some(b), Some(a)) = (&c.before, &c.after) {
            write!(
                out,
                "<p>Before · {}<br>After · {}</p>",
                esc(&b.word),
                esc(&a.word)
            )
            .unwrap();
        }
        if let Some(n) = c.node {
            if c.id < nodes.len() {
                let id = n["id"].as_str().unwrap();
                for (index, side) in ["Before", "After"].iter().enumerate() {
                    if matches!(
                        (index, n["change"].as_str()),
                        (0, Some("added")) | (1, Some("deleted"))
                    ) {
                        continue;
                    }
                    let count = importers[index].get(id).map_or(0, BTreeSet::len);
                    write!(
                        out,
                        r#"<div data-version="{side}"><p>{side}</p><p>{}</p></div>"#,
                        if plain && count == 0 && incomplete {
                            "Could not tell which files depend on this file".to_owned()
                        } else {
                            importer_summary(n, counts, count, incomplete)
                        }
                    )
                    .unwrap();
                }
                source(&mut out, n);
            } else {
                write!(
                    out,
                    r#"<span data-related="n{}"></span>"#,
                    index[n["path"].as_str().unwrap()]
                )
                .unwrap();
            }
        } else {
            out.push_str("<p>No source for this location in the report.</p>");
        }
        out.push_str("</article></template>");
    }
    Ok(if plain {
        simple::finish(out)
    } else {
        finish(out)
    })
}
