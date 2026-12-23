//! Evidence shared by the receipt, offline view and exported card.
use Color::*;
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Color {
    Red,
    Amber,
    Gray,
    Blue,
    Neutral,
    Green,
}
impl Color {
    pub fn as_str(self) -> &'static str {
        match self {
            Red => "red",
            Amber => "amber",
            Gray => "gray",
            Blue => "blue",
            Neutral => "neutral",
            Green => "green",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pill {
    pub key: &'static str,
    pub color: Color,
    pub word: String,
    pub reason: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assessment {
    pub pills: [Pill; 4],
    pub rollout: Option<Pill>,
}

impl Pill {
    pub(super) fn new(key: &'static str, color: Color, word: impl Into<String>) -> Self {
        Self {
            key,
            color,
            word: word.into(),
            reason: String::new(),
        }
    }
    fn reason(mut self, value: &str) -> Self {
        self.reason = value.into();
        self
    }
}

const PROOF: &str = "EstablishedUnderModel";
const EARLIER: &str = "Established by an earlier rule set";
const AUTH: &str = "auth_policy";
const LINKS: &str = "boundary_links";
const UNCHECKED: &str = "Not checked";

/// Each side is an operation record. Pass None only for an operation known to be
/// absent in a recorded report. For a missing base report use Some(&Value::Null)
/// so a finding is not called new. A missing head report is never a removal.
pub fn operation(base: Option<&Value>, head: Option<&Value>, safety_rules: Option<&str>) -> Pill {
    let prev = base.and_then(|v| v["state"].as_str());
    let state = head.and_then(|v| v["state"].as_str());
    let (color, word) = match state {
        _ if head.is_some_and(Value::is_null) => (Gray, UNCHECKED),
        _ if head.is_none() && base.is_some() => (Amber, "Removed"),
        Some(PROOF) if safety_rules == Some("preview-1") => (Green, "Established"),
        Some(PROOF) => (Neutral, EARLIER),
        Some("StaticCandidate" | "ReproducedViolation" | "ReproducedRegression") => {
            if prev == Some(PROOF) {
                (Red, "Lost")
            } else if base.is_none() {
                (Red, "New finding")
            } else {
                (Amber, "Finding")
            }
        }
        _ if prev == Some(PROOF) => (Amber, "No longer established"),
        Some("Unknown")
            if base.is_none()
                || matches!(
                    prev,
                    Some("StaticCandidate" | "BoundedCheckCompleted" | "Conflict")
                ) =>
        {
            (Amber, "Newly unknown")
        }
        Some("Unknown") => (Gray, "Unknown"),
        Some("BoundedCheckCompleted" | "Conflict") => {
            (if base.is_none() { Amber } else { Gray }, "Not established")
        }
        _ => (Gray, UNCHECKED),
    };
    Pill::new(AUTH, color, word)
}

pub(super) fn file(location: &str) -> Option<&str> {
    let mut parts = location.rsplitn(3, ':');
    parts.next()?.parse::<u64>().ok()?;
    parts.next()?.parse::<u64>().ok()?;
    parts.next().filter(|p| !p.is_empty())
}

pub(super) fn analyzed(node: &Value) -> bool {
    let Some(path) = node["path"].as_str() else {
        return false;
    };
    let name = path.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
    !name.starts_with(".env")
        && ![".d.ts", ".d.mts", ".d.cts"]
            .iter()
            .any(|s| name.ends_with(s))
        && matches!(
            node["language"].as_str(),
            Some(
                "bash"
                    | "c"
                    | "cpp"
                    | "csharp"
                    | "dart"
                    | "elixir"
                    | "go"
                    | "java"
                    | "javascript"
                    | "kotlin"
                    | "lua"
                    | "php"
                    | "python"
                    | "ruby"
                    | "rust"
                    | "scala"
                    | "swift"
                    | "tsx"
                    | "typescript"
            )
        )
        && matches!(
            node["symbols_state"].as_str(),
            Some("read" | "parse_error" | "partial")
        )
        && matches!(node["hunks_state"].as_str(), Some("complete" | "cut"))
}

fn gap(doc: &Value) -> Option<&'static str> {
    let d = &doc["diff"];
    let c = &doc["graph"]["counts"];
    if doc["schema"] != "veryn.dossier/0"
        || d["schema"] != "veryn.diff/0"
        || !["comparable", "complete", "policy_changed"]
            .iter()
            .all(|k| d[*k].is_boolean())
        || d["head"]["policy_present"] != true
        || !d["base"]["policy_present"].is_boolean()
    {
        return Some(UNCHECKED);
    }
    if d["policy_changed"] == true || d["base"]["policy_present"] == false {
        return Some("Policy changed");
    }
    if d["comparable"] != true {
        return Some("Not comparable");
    }
    if d["complete"] != true
        || d["head"]["complete"] != true
        || d["base"]["complete"] != true
        || !["unknown", "ambiguous", "skipped"]
            .iter()
            .all(|k| doc[*k] == 0)
        || !["base", "head"].iter().all(|side| {
            d[*side]["deep_analysis"] == true
                && d[*side]["incomplete"].as_array().is_some_and(Vec::is_empty)
        })
        || c["files_imports_not_read"] != 0
        || c["files_skipped"] != 0
        || c["imports_unknown"] != 0
        || !doc["graph"]["unknown"]
            .as_array()
            .is_some_and(Vec::is_empty)
    {
        return Some("Incomplete");
    }
    None
}

pub(super) fn result(doc: &Value, row: &Value) -> Pill {
    if doc["diff"]["schema"] != "veryn.diff/0" {
        return Pill::new(AUTH, Gray, UNCHECKED);
    }
    let side = |key: &str| match row.get(key) {
        Some(Value::Null) if doc["diff"][key].is_object() => None,
        Some(v) if doc["diff"][key].is_object() => Some(v),
        _ => Some(&Value::Null),
    };
    let mut pill = operation(side("base"), side("head"), doc["safety_rules"].as_str());
    if pill.color == Green {
        if let Some(reason) = gap(doc) {
            return Pill::new(AUTH, Gray, reason);
        }
        if !row["head"]["at"]
            .as_str()
            .is_some_and(|at| file(at).is_some())
            || !matches!(
                row["class"].as_str(),
                Some("unchanged" | "added" | "gained" | "changed")
            )
            || row["attention"] != false
            || row["id"].as_str().is_none_or(str::is_empty)
            || !row["base"].is_object() && row.get("base") != Some(&Value::Null)
        {
            return Pill::new(AUTH, Gray, UNCHECKED);
        }
        pill.reason = "Established under the policy and the stated assumptions".into();
    }
    pill
}

fn auth(doc: &Value) -> Pill {
    let d = &doc["diff"];
    let gray = |word| Pill::new(AUTH, Gray, word);
    let Some(rows) = d["entries"]
        .as_array()
        .filter(|_| d["schema"] == "veryn.diff/0")
    else {
        return gray(UNCHECKED);
    };
    let worst = rows.iter().map(|r| result(doc, r)).min_by_key(|p| p.color);
    if let Some(p) = worst.as_ref().filter(|p| p.color <= Amber) {
        return p.clone().reason(gap(doc).unwrap_or(""));
    }
    if let Some(reason) = gap(doc) {
        return gray(reason);
    }
    let Some(nodes) = doc["graph"]["nodes"].as_array() else {
        return gray(UNCHECKED);
    };
    let mut files = BTreeSet::new();
    let mut ids = BTreeSet::new();
    for row in rows {
        if let Some(path) = row["head"]["at"].as_str().and_then(file) {
            files.insert(path);
        }
        if !ids.insert(row["id"].as_str()) {
            return gray(UNCHECKED);
        }
    }
    let changed: Vec<_> = nodes.iter().filter(|n| n["hop"] == 0).collect();
    if rows.is_empty() || changed.is_empty() {
        return gray("Nothing to check");
    }
    if changed.iter().any(|n| {
        n["language"].as_str().is_none_or(str::is_empty) || n["symbols_state"] == "not_supported"
    }) {
        return gray(UNCHECKED);
    }
    if changed.iter().any(|n| {
        !analyzed(n)
            || n["symbols_state"] != "read"
            || n["hunks_state"] != "complete"
            || n["importers_state"] != "read"
            || !n["same_package"].is_u64()
            || !n["symbols"].is_array()
            || !n["hunks"].is_array()
    }) {
        return gray("Incomplete");
    }
    if changed
        .iter()
        .any(|n| n["path"].as_str().is_none_or(|p| !files.contains(p)))
    {
        return gray("Nothing to check");
    }
    if let Some(p) = worst.as_ref().filter(|p| p.color != Green) {
        return p.clone();
    }
    if doc["graph"]["counts"]["files_changed"] != changed.len() as u64
        || d["head"]["obligations"] != rows.len() as u64
        || d["attention"] != 0
        || !doc["issues"].as_array().is_some_and(Vec::is_empty)
        || doc.get("signals").is_some_and(|signals| {
            !signals
                .as_array()
                .is_some_and(|rows| rows.iter().all(|row| row["kind"] == "check_added"))
        })
        || !changed
            .iter()
            .all(|n| matches!(n["change"].as_str(), Some("added" | "modified" | "renamed")))
    {
        return gray("Incomplete");
    }
    worst.unwrap_or_else(|| gray(UNCHECKED))
}

pub(super) fn issue(doc: &Value, issue: &Value) -> Pill {
    match issue["kind"].as_str() {
        Some("http" | "rpc" | "topic") => Pill::new(LINKS, Red, "Broken link"),
        Some("rollout")
            if doc["rollout_status"] == "checked"
                && doc["rollout"]["schema"] == "veryn.rollout/0" =>
        {
            Pill::new("rollout", Amber, "Rollout gap")
        }
        _ => Pill::new(AUTH, Gray, UNCHECKED),
    }
}

fn links(doc: &Value) -> Pill {
    let Some(issues) = doc["issues"].as_array() else {
        return Pill::new(LINKS, Gray, UNCHECKED);
    };
    let broken = issues.iter().filter(|i| issue(doc, i).key == LINKS).count();
    if broken > 0 {
        return Pill::new(LINKS, Red, format!("{broken} broken"));
    }
    if !["head", "base"].iter().all(|side| {
        doc["http"][*side]["schema"] == "veryn.links/0"
            && doc["rpc"][*side]["schema"] == "veryn.links-rpc/0"
    }) {
        return Pill::new(LINKS, Gray, UNCHECKED);
    }
    if ["unknown", "ambiguous", "skipped", "already_unmatched"]
        .iter()
        .any(|k| doc[*k] != 0)
    {
        return Pill::new(LINKS, Gray, "Unknown");
    }
    Pill::new(LINKS, Neutral, "Parsed")
}

fn rollout(doc: &Value) -> Option<Pill> {
    if doc["rollout_status"] == "not_needed" {
        return None;
    }
    if doc["rollout_status"] == "checked"
        && doc["rollout"]["schema"] == "veryn.rollout/0"
        && let Some(issues) = doc["issues"].as_array()
    {
        let gaps = issues
            .iter()
            .filter(|i| issue(doc, i).color == Amber)
            .count();
        return Some(Pill::new(
            "rollout",
            if gaps > 0 { Amber } else { Neutral },
            format!("{gaps} reported gaps"),
        ));
    }
    Some(Pill::new("rollout", Gray, UNCHECKED))
}

/// The receipt, HTML and share card use the same state and label for each check.
pub fn assessment(doc: &Value) -> Assessment {
    let keys = ["blast_radius", AUTH, LINKS, "coverage"];
    let mut pills = keys.map(|key| Pill::new(key, Gray, UNCHECKED));
    if doc["schema"] != "veryn.dossier/0" {
        return Assessment {
            pills,
            rollout: Some(Pill::new("rollout", Gray, UNCHECKED)),
        };
    }
    let c = &doc["graph"]["counts"];
    let unread = c["files_imports_not_read"].as_u64();
    let skipped = c["files_skipped"].as_u64();
    if let (Some(changed), Some(callers), Some(unknown)) = (
        c["files_changed"].as_u64(),
        c["callers_hop1"]
            .as_u64()
            .and_then(|a| a.checked_add(c["callers_hop2"].as_u64()?)),
        c["imports_unknown"].as_u64(),
    ) {
        let limited = doc["graph"]["nodes"]
            .as_array()
            .is_none_or(|nodes| nodes.iter().any(|n| n["importers_state"] != "read"))
            || unread != Some(0)
            || skipped != Some(0)
            || unknown > 0;
        let count = if limited && callers == 0 {
            "importers not determined".into()
        } else {
            format!("at least {callers} importers")
        };
        let mut radius = format!("{changed} files · {count} · {unknown} unknown imports");
        if skipped != Some(0) || unread != Some(0) {
            let display = |n: Option<u64>| n.map_or_else(|| "?".into(), |v| v.to_string());
            radius.push_str(&format!(
                " · {} skipped · imports not read in {} files",
                display(skipped),
                display(unread)
            ));
        }
        pills[0] = Pill::new(keys[0], if limited { Gray } else { Blue }, radius);
    }
    pills[1] = auth(doc);
    pills[2] = links(doc);
    if let (Some(scanned), Some(skipped), Some(unknown), Some(ambiguous)) = (
        c["files_scanned"].as_u64(),
        c["files_skipped"].as_u64(),
        doc["unknown"].as_u64(),
        doc["ambiguous"].as_u64(),
    ) {
        let mut coverage = format!(
            "{scanned} scanned · {skipped} skipped · {unknown} unknown · {ambiguous} ambiguous"
        );
        match unread {
            Some(0) => (),
            Some(n) => coverage.push_str(&format!(
                " · imports not read in {n} file{}",
                if n == 1 { "" } else { "s" }
            )),
            None => coverage.push_str(" · import coverage not recorded"),
        }
        pills[3] = Pill::new(
            keys[3],
            if skipped > 0
                || unknown > 0
                || ambiguous > 0
                || unread != Some(0)
                || c["imports_unknown"] != 0
            {
                Gray
            } else {
                Neutral
            },
            coverage,
        );
    }
    if pills[3].word == UNCHECKED
        && let Some(count) = unread.filter(|n| *n > 0)
    {
        pills[3].reason = format!(
            "Imports not read in {count} file{}",
            if count == 1 { "" } else { "s" }
        );
    }
    Assessment {
        pills,
        rollout: rollout(doc),
    }
}
