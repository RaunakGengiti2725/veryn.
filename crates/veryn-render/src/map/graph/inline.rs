//! Plain map previews use only the recorded symbols and hunks. A declaration
//! line alone does not say which function contains an arbitrary edit.
use super::{array, assessment, esc};
use serde_json::Value;
use std::fmt::Write;

fn note(message: &str) -> String {
    format!(r#"<span class="source-note">{message}</span>"#)
}

struct Edit<'a> {
    side: usize,
    number: u32,
    code: &'a str,
}

fn lines(hunk: &Value) -> Option<Vec<Edit<'_>>> {
    let field = |key: &str| u32::try_from(hunk[key].as_u64()?).ok();
    let start = [field("base_start")?, field("head_start")?];
    let size = [field("base_lines")?, field("head_lines")?];
    let mut position = start;
    let mut edits = Vec::new();
    for line in hunk["lines"].as_array()? {
        let line = line.as_str()?;
        let side = match line.as_bytes().first()? {
            b'-' => 0,
            b'+' => 1,
            b' ' => {
                for n in &mut position {
                    *n = n.checked_add(1)?;
                }
                continue;
            }
            b'\\' if line == "\\ No newline at end of file" => continue,
            _ => return None,
        };
        let number = position[side];
        edits.push(Edit {
            side,
            number,
            code: &line[1..],
        });
        position[side] = number.checked_add(1)?;
    }
    for i in 0..2 {
        if (size[i] > 0 && start[i] == 0) || position[i] - start[i] != size[i] {
            return None;
        }
    }
    Some(edits)
}

// A decorator or middleware change can leave the function body byte-identical.
// Keep an explicit signal row even when the graph has no changed declaration.
fn extra_names<'a>(node: &Value, signals: &[&'a Value]) -> Vec<&'a str> {
    let mut names = Vec::new();
    for signal in signals {
        if let Some(name) = signal["function"].as_str().filter(|s| !s.trim().is_empty())
            && !names.contains(&name)
            && !array(&node["symbols"]).iter().any(|s| s["name"] == name)
        {
            names.push(name);
        }
    }
    names
}

fn function(node: &Value, signals: &[&Value], name: &str) -> Option<usize> {
    if name.trim().is_empty() {
        return None;
    }
    let symbols = array(&node["symbols"]);
    let mut candidates = symbols
        .iter()
        .enumerate()
        .filter(|(_, s)| s["name"] == name);
    if let Some((i, _)) = candidates.next() {
        return (node["symbols_state"] == "read" && candidates.next().is_none()).then_some(i);
    }
    extra_names(node, signals)
        .iter()
        .position(|n| *n == name)
        .map(|i| symbols.len() + i)
}

fn owner(node: &Value, signals: &[&Value], side: usize, number: u32) -> Option<usize> {
    // A decorator can precede the line of the name. An explicit owner wins
    // over any enclosing range, even if the owner cannot be placed.
    let mut exact = None;
    for signal in signals {
        for key in ["check", "now", "write"] {
            let site = &signal[key];
            if site["side"] == ["base", "head"][side] && site["line"] == number {
                let i = function(node, signals, signal["function"].as_str()?)?;
                if exact.is_some_and(|other| other != i) {
                    return None;
                }
                exact = Some(i);
            }
        }
    }
    if exact.is_some() || node["symbols_state"] != "read" {
        return exact;
    }
    let (start, end) = [
        ("base_line", "base_end_line"),
        ("head_line", "head_end_line"),
    ][side];
    let mut best = None;
    let mut tied = false;
    for (i, symbol) in array(&node["symbols"]).iter().enumerate() {
        let (Some(a), Some(b)) = (symbol[start].as_u64(), symbol[end].as_u64()) else {
            continue;
        };
        if a == 0 || !(a..=b).contains(&u64::from(number)) {
            continue;
        }
        match best {
            None => best = Some((a, b, i)),
            Some((lo, hi, _)) if a == lo && b == hi => tied = true,
            Some((lo, hi, _)) if a >= lo && b <= hi => {
                best = Some((a, b, i));
                tied = false;
            }
            Some((lo, hi, _)) if a <= lo && b >= hi => {}
            _ => return None,
        }
    }
    best.filter(|_| !tied).map(|(_, _, i)| i)
}

// Ordinary labels replace direction controls with spaces. In a code edit
// the position and identity of a hidden character matter to the reader.
fn source_text(code: &str) -> String {
    let mut visible = String::new();
    for ch in code.chars() {
        match ch {
            '\u{061c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => write!(visible, "⟦U+{:04X}⟧", u32::from(ch)).unwrap(),
            _ => visible.push(ch),
        }
    }
    visible.split('\t').map(esc).collect::<Vec<_>>().join("\t")
}

fn changes(node: &Value, signals: &[&Value]) -> String {
    if !assessment::analyzed(node) || !node["hunks"].is_array() || !node["symbols"].is_array() {
        return note("Changed source unavailable");
    }
    let symbols = array(&node["symbols"]);
    let extra = extra_names(node, signals);
    let unplaced = symbols.len() + extra.len();
    let mut groups = vec![String::new(); unplaced + 1];
    let mut missing = false;
    for hunk in array(&node["hunks"]) {
        let Some(edits) = lines(hunk) else {
            missing = true;
            continue;
        };
        for Edit { side, number, code } in edits {
            let i = owner(node, signals, side, number).unwrap_or(unplaced);
            let (class, sign) = [("removed", "−"), ("added", "+")][side];
            let code = source_text(code);
            write!(
                groups[i],
                r#"<span class="edit {class}"><span>{sign}{number}</span>{code}</span>"#
            )
            .unwrap();
        }
    }
    let mut out = String::new();
    let mut incomplete = node["symbols_state"] != "read";
    for (i, symbol) in symbols.iter().enumerate() {
        let name = symbol["name"].as_str().filter(|s| !s.trim().is_empty());
        let badge = match symbol["change"].as_str() {
            Some("modified") => Some(("modified", "±", "Changed")),
            Some("added") => Some(("added", "+", "Added")),
            Some("deleted") => Some(("removed", "−", "Removed")),
            _ => None,
        };
        if let (Some(name), Some((class, sign, label))) = (name, badge)
            && node["symbols_state"] != "parse_error"
        {
            let kind = symbol["kind"].as_str().unwrap_or("symbol");
            write!(out,r#"<span class="declaration {class}" data-unit="{i}"><span title="{label}">{sign}</span><bdi>{}</bdi><small>{}</small></span>"#,esc(name),esc(kind)).unwrap();
            out.push_str(&groups[i]);
        } else {
            incomplete = true;
            let rest = std::mem::take(&mut groups[i]);
            groups[unplaced].push_str(&rest);
        }
    }
    for (offset, name) in extra.iter().enumerate() {
        let i = symbols.len() + offset;
        write!(out,r#"<span class="declaration signal-unit" data-unit="{i}"><span>±</span><bdi>{}</bdi><small>Review</small></span>"#,esc(name)).unwrap();
        out.push_str(&groups[i]);
    }
    if incomplete {
        out.push_str(&note("Symbol list incomplete"));
    }
    let other = &groups[unplaced];
    if !other.is_empty() {
        if unplaced > 0 {
            out.push_str(&note("Other changes in this file"));
        }
        out.push_str(other);
    }
    if missing {
        out.push_str(&note("Changed lines unavailable"));
    }
    if node["hunks_state"] == "cut" {
        out.push_str(&note("Source excerpt truncated"));
    }
    out
}

fn imports<'a>(edges: impl IntoIterator<Item = &'a Value>) -> String {
    let mut names = std::collections::BTreeSet::new();
    for edge in edges {
        if edge["kind"] != "import" {
            continue;
        }
        let Some(side @ ("base" | "head" | "both")) = edge["side"].as_str() else {
            continue;
        };
        for name in array(&edge["names"]).iter().filter_map(Value::as_str) {
            if !name.trim().is_empty() {
                names.insert((side, name));
            }
        }
    }
    let mut out = String::new();
    for (side, name) in names {
        let (class, label) = match side {
            "base" => ("removed", "Imported before"),
            "head" => ("added", "Imports now"),
            // Even on a shared edge only the head names are recorded.
            _ => ("added", "Imports"),
        };
        if name == "default" {
            write!(
                out,
                r#"<span class="uses {class}"><span>{label} the default export</span></span>"#
            )
            .unwrap();
        } else {
            write!(
                out,
                r#"<span class="uses {class}"><span>{label}</span><bdi>{}</bdi></span>"#,
                esc(name)
            )
            .unwrap();
        }
    }
    out
}

pub(super) fn prepare<'a>(
    doc: &Value,
    lanes: &mut [Vec<super::Card<'a>>; 3],
    files: &std::collections::BTreeMap<&str, &'a Value>,
) {
    use std::collections::BTreeMap;
    let graph = &doc["graph"];
    let mut edges = BTreeMap::<_, Vec<_>>::new();
    for edge in array(&graph["edges"]) {
        if let Some(id) = edge["from"].as_str() {
            edges.entry(id).or_default().push(edge);
        }
    }
    for file in &mut lanes[0] {
        if let Some(n) = file
            .node
            .filter(|n| n["change"] == "none" && assessment::analyzed(n))
            && let Some(rows) = n["id"].as_str().and_then(|id| edges.get(id))
        {
            file.preview = imports(rows.iter().copied());
        }
    }
    let mut by_path = BTreeMap::<_, Vec<_>>::new();
    for signal in array(&doc["signals"]) {
        if let Some(path) = signal["path"].as_str() {
            by_path.entry(path).or_default().push(signal);
        }
    }
    let mut changed = BTreeMap::new();
    for file in &mut lanes[1] {
        if let Some(n) = file.node
            && let Some(path) = n["path"].as_str()
        {
            changed.insert(path, file.id);
            if doc.get("signals").is_none()
                && !array(&n["symbols"])
                    .iter()
                    .any(|s| s.get("base_end_line").is_some() || s.get("head_end_line").is_some())
            {
                continue;
            }
            file.preview = changes(n, by_path.get(path).map_or(&[], Vec::as_slice));
        }
    }
    for signal in array(&doc["signals"]) {
        let path = signal["path"].as_str().unwrap_or("");
        let at = signal["at"].as_str().unwrap_or("");
        let place = at.rsplit_once(':').filter(|(p, n)| {
            *p == path && !path.is_empty() && n.parse::<u32>().is_ok_and(|i| i > 0)
        });
        let name = signal["function"].as_str().filter(|s| !s.trim().is_empty());
        let text = signal["text"].as_str().filter(|s| !s.trim().is_empty());
        let tone = match signal["kind"].as_str() {
            Some("check_added") => super::Neutral,
            Some("check_removed" | "check_moved" | "check_replaced") => super::Red,
            _ => super::Gray,
        };
        let label = name.unwrap_or("Function unavailable");
        let reason = text.unwrap_or("Review details unavailable");
        let id = array(&graph["nodes"]).len() + lanes[2].len();
        let mut card = super::overlay(id, at, label, reason, tone, files);
        // Signal locations contain only a path and a line. They cannot go
        // through the column-aware parser for other kinds of findings.
        card.node = place.and_then(|_| files.get(path).copied());
        let mut link = String::new();
        if tone == super::Red
            && text.is_some()
            && let (Some(file), Some(node), Some(name)) = (changed.get(path), card.node, name)
            && assessment::analyzed(node)
            && let Some(i) = function(node, by_path.get(path).map_or(&[], Vec::as_slice), name)
        {
            write!(link, r#" data-file="n{file}" data-unit="{i}""#).unwrap();
        }
        card.preview = format!(
            r#"<span class="review-reason"{link}>{}</span>"#,
            esc(reason)
        );
        lanes[2].push(card);
    }
}

#[cfg(test)]
mod tests;
