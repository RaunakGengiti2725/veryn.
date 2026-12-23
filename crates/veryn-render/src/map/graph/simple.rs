//! The first screen of the local change map. Only labels supplied by the
//! renderer are translated. Paths, source text and saved evidence stay intact.
use super::{Card, Color, array, dossier, esc, pin};
use crate::map::{Assessment, CSS, CSS_HASH, Pill, finish_with_script, start_with_assets};
use Color::*;
use serde_json::Value;
use std::{collections::BTreeSet, fmt::Write};

const JS: &str = include_str!("simple.js");
const JS_HASH: &str = "uA4ujoEGCUPs4GyQn3tiX4LzVGOrWwn23mPsD+5RNJA=";

pub(super) fn finish(out: String) -> String {
    finish_with_script(out, JS)
}

// Component files can import source files without appearing in the graph.
// A skipped image or lockfile alone says nothing about this coverage.
pub(super) fn missing_components(doc: &Value, require_coverage: bool) -> bool {
    let component = |name: &str| matches!(name, "vue" | "svelte" | "astro");
    for side in ["base", "head"] {
        let mut covered = false;
        for scan in ["http", "rpc"] {
            if let Some(languages) = doc[scan][side]["coverage"]["not_scanned"].as_object() {
                covered = true;
                if languages.iter().any(|(lang, n)| component(lang) && n != 0) {
                    return true;
                }
            }
        }
        if require_coverage && !covered {
            return true;
        }
    }
    array(&doc["guard"]).iter().any(|file| {
        !matches!(file["reason"].as_str(), Some("binary" | "lockfile"))
            && file["path"]
                .as_str()
                .and_then(|path| path.rsplit_once('.'))
                .is_some_and(|(_, suffix)| component(&suffix.to_ascii_lowercase()))
    })
}

pub(super) fn partial(doc: &Value) -> bool {
    let graph = &doc["graph"];
    doc["importers_incomplete"] != false
        || missing_components(doc, true)
        || graph["counts"]["imports_unknown"] != 0
        || graph["counts"]["files_imports_not_read"] != 0
        || !graph["unknown"].as_array().is_some_and(Vec::is_empty)
        || array(&graph["nodes"])
            .iter()
            .any(|n| n["importers_state"] != "read")
}

fn stopped_graph(doc: &Value) -> bool {
    matches!(doc["timeout_stage"].as_str(), Some("graph" | "snapshot"))
        || doc["not_checked"]["snapshot"].is_string()
        || doc["not_checked"]["graph"].is_string()
        || array(&doc["graph"]["nodes"]).is_empty()
            && array(&doc["graph"]["unknown"])
                .iter()
                .any(|v| v["reason"] == "limit")
}

// Both names of a move identify one graph change. A Git-only path can
// reflect a mode change, so only the guard can say it was not read.
fn change_paths(doc: &Value) -> (BTreeSet<&str>, usize) {
    let mut listed: BTreeSet<_> = array(&doc["graph"]["nodes"])
        .iter()
        .filter(|node| node["hop"] == 0)
        .flat_map(|node| [node["path"].as_str(), node["old_path"].as_str()])
        .flatten()
        .collect();
    let graph_names = listed.len();
    if !stopped_graph(doc) {
        listed.extend(
            array(&doc["git_changes"])
                .iter()
                .filter_map(|row| row["path"].as_str()),
        );
    }
    let extra = listed.len() - graph_names;
    let unread = array(&doc["guard"])
        .iter()
        .filter_map(|row| row["path"].as_str())
        .filter(|path| listed.contains(path))
        .collect();
    (unread, extra)
}

fn changes(
    doc: &Value,
    lanes: &[Vec<Card<'_>>; 3],
    incomplete: bool,
    extra: usize,
    has_unread: bool,
) -> String {
    if stopped_graph(doc) {
        return match doc["git_changes"].as_array().map(Vec::len) {
            Some(1) => "1 file changed".into(),
            Some(n) if n > 1 => format!("{n} files changed"),
            _ => "Change count unavailable".into(),
        };
    }
    let listed = lanes[1].len();
    let count = &doc["graph"]["counts"]["files_changed"];
    // Above the graph limit a Git path may be one of the omitted nodes.
    // Its identity cannot be used to increase the recorded lower bound.
    const MAX_CHANGED_FILES: u64 = 2_000;
    if let Some(total) = count.as_u64().filter(|&total| total > MAX_CHANGED_FILES) {
        return format!("at least {total} files changed");
    }
    if count.as_u64() != Some(listed as u64) || (listed == 0 && !doc["timeout_stage"].is_null()) {
        return "Change count unavailable".into();
    }
    let n = listed + extra;
    if n == 0 {
        return "No changed files listed".into();
    }
    let files = if n == 1 {
        "1 file".to_string()
    } else {
        format!("{n} files")
    };
    if listed == 0 {
        let detail = if has_unread {
            "not read"
        } else {
            "no change of text found"
        };
        return format!("{files} changed, {detail}");
    }
    let dependents = lanes[0].len();
    let referent = if n == 1 { "it" } else { "them" };
    if dependents == 0 {
        return if incomplete {
            format!("{files} changed, could not tell which files depend on {referent}")
        } else {
            format!("{files} changed, no file found that depends on {referent}")
        };
    }
    let prefix = if incomplete { "at least " } else { "" };
    let others = if dependents == 1 {
        "1 file depends".to_string()
    } else {
        format!("{dependents} files depend")
    };
    format!("{files} changed, {prefix}{others} on {referent}")
}

fn limits(doc: &Value) -> Vec<String> {
    let gaps = doc["not_checked"].as_object();
    let mut notes: Vec<String> = Vec::new();
    if !doc["timeout_stage"].is_null() || gaps.is_some_and(|g| g.values().any(|v| v == "limit")) {
        notes.push("Stopped at the time limit".into());
    }
    let mut stopped = BTreeSet::new();
    if let Some(stage) = doc["timeout_stage"].as_str() {
        stopped.insert(stage);
    }
    if let Some(gaps) = gaps {
        stopped.extend(gaps.keys().map(String::as_str));
    }
    if stopped_graph(doc) {
        stopped.insert("graph");
    }
    for stage in stopped {
        let message = match stage {
            "snapshot" if doc["not_checked"][stage] == "no base found, name one" => {
                "No earlier version to compare"
            }
            "snapshot" => "Files not checked",
            "diff" => "Permission checks not completed",
            "http" => "Routes not checked",
            "rpc" => "Calls between services not checked",
            "graph" => "File dependencies not checked",
            _ => "Part of the change was not checked",
        };
        if !notes.iter().any(|note| note == message) {
            notes.push(message.to_owned());
        }
    }
    let diff = &doc["diff"];
    if diff.is_null() && doc["not_checked"].get("diff").is_none() {
        notes.push("Permission checks were not checked, there is no policy".into());
    } else if diff["head"]["policy_present"] == false {
        notes.push("Permission checks were not checked, the new version has no policy".into());
    } else if diff["base"]["policy_present"] == false {
        notes.push("Permission checks were not checked, there was no earlier policy".into());
    }
    if doc["diff"]["policy_changed"] == true
        || doc["diff"]["base"]["policy_present"] == false
            && doc["diff"]["head"]["policy_present"] == true
    {
        notes.push("Policy changed".into());
    }
    if doc["diff"]["comparable"] == false {
        notes.push("Could not compare permission checks".into());
    }
    if !matches!(
        doc["rollout_status"].as_str(),
        Some("checked" | "not_needed")
    ) {
        notes.push("Deployment order not checked".into());
    }
    notes
}

fn words<'a>(p: &'a Pill, rules: Option<&Value>) -> &'a str {
    match p.word.as_str() {
        "Established" => "In place under these rules",
        "Established by an earlier rule set" => match rules {
            Some(Value::Null) => "In place under your policy",
            Some(Value::String(name)) if name == "preview-1" => "In place under these rules",
            Some(Value::String(name)) if !name.trim().is_empty() => "Checked under earlier rules",
            _ => "Rule set not reported",
        },
        "Lost" => "No longer holds",
        "No longer established" => "Could not confirm the check",
        "New finding" | "Finding" => "Needs a look",
        "Unknown" | "Newly unknown" | "Not established" => "Could not tell",
        "Not comparable" => "Could not compare",
        "Absent" => "Not present",
        "Parsed" => "No broken connection found in what was read",
        "Rollout gap" => "Check deployment order",
        _ => &p.word,
    }
}

fn badge(out: &mut String, name: &str, tone: Color, value: &str) {
    write!(
        out,
        r#"<div data-tone="{}"><dt>{name}</dt><dd>{}</dd></div>"#,
        tone.as_str(),
        esc(value)
    )
    .unwrap();
}

fn check_incomplete(doc: &Value) -> bool {
    let diff = &doc["diff"];
    let has_issue = !array(&doc["issues"]).is_empty();
    (!has_issue && doc["clean"] != true)
        || !array(&doc["not_judged"]).is_empty()
        || diff["complete"] != true
        || diff["base"]["complete"] != true
        || diff["head"]["complete"] != true
}

fn coverage(doc: &Value) -> String {
    let (Some(unknown), Some(skipped), Some(ambiguous)) = (
        doc["unknown"].as_u64(),
        doc["skipped"].as_u64(),
        doc["ambiguous"].as_u64(),
    ) else {
        return if check_incomplete(doc) {
            "Check incomplete · Counts unavailable"
        } else {
            "Counts unavailable"
        }
        .into();
    };
    let total = u128::from(unknown) + u128::from(skipped) + u128::from(ambiguous);
    if total == 0 {
        return if check_incomplete(doc) {
            "Check incomplete"
        } else {
            "No open points reported"
        }
        .into();
    }
    let noun = if total == 1 { "point" } else { "points" };
    let mut summary = format!("{total} open {noun}");
    if check_incomplete(doc) {
        summary.push_str(" · Check incomplete");
    }
    if skipped > 0 {
        write!(summary, " · {skipped} skipped").unwrap();
    }
    if ambiguous > 0 {
        write!(summary, " · {ambiguous} with several matches").unwrap();
    }
    summary
}

fn location(item: &Value) -> &str {
    item["head"]["at"]
        .as_str()
        .or_else(|| item["base"]["at"].as_str())
        .unwrap_or("")
}

fn warning(out: &mut String, message: &str, at: &str, more: usize) {
    write!(out, r#"<p class="scope"><strong>{}</strong>"#, esc(message)).unwrap();
    if !at.is_empty() {
        write!(out, " <code>{}</code>", esc(at)).unwrap();
    }
    if more > 0 {
        write!(out, " and {more} more (veryn why)").unwrap();
    }
    out.push_str("</p>");
}

fn candidate(state: &Value) -> bool {
    matches!(
        state.as_str(),
        Some("StaticCandidate" | "ReproducedViolation" | "ReproducedRegression")
    )
}

fn confirmed_loss(entries: &[Value], at: &str) -> bool {
    // Multiple operations can share a location. Any uncertainty rules out
    // the stronger wording, including when the saved entry is absent.
    let mut matches = entries
        .iter()
        .filter(|e| e["class"] == "lost" && location(e) == at)
        .peekable();
    matches.peek().is_some() && matches.all(|e| candidate(&e["head"]["state"]))
}

fn warnings(out: &mut String, doc: &Value) {
    let issues = array(&doc["issues"]);
    let entries = array(&doc["diff"]["entries"]);
    if let Some(first) = issues.first() {
        let at = first["at"].as_str().unwrap_or("");
        let message = match first["kind"].as_str() {
            Some("lost") if confirmed_loss(entries, at) => {
                "Needs a look · A permission check no longer holds here"
            }
            Some("lost") => "Needs a look · veryn can no longer confirm the permission check here",
            Some("policy") => "Needs a look · Check the permission rules",
            Some("http" | "rpc" | "topic") => "Needs a look · A service connection may be broken",
            Some("rollout") => "Needs a look · Check the deployment order",
            _ => "Needs a look",
        };
        // A one-sided policy can produce both a change and a comparison issue.
        let policies = issues.iter().filter(|i| i["kind"] == "policy").count();
        let more = issues.len() - 1 - policies.saturating_sub(1);
        warning(out, message, at, more);
    }

    // The issue list can omit entries that already looked wrong before the
    // edit. Do not infer when a problem appeared from the new state alone.
    let listed: BTreeSet<_> = issues
        .iter()
        .map(|i| (i["kind"].as_str(), i["at"].as_str().unwrap_or("")))
        .collect();
    let empty = doc["empty_comparison"] == true;
    let open = !array(&doc["not_judged"]).is_empty();
    for previous in [true, false] {
        let mut missing = entries.iter().filter(|row| {
            row["attention"] == false
                && candidate(&row["head"]["state"])
                && (!empty && candidate(&row["base"]["state"])) == previous
                && !listed.contains(&(row["class"].as_str(), location(row)))
        });
        if let Some(first) = missing.next() {
            let n = 1 + missing.count();
            let label = match (previous, n) {
                (true, 1) => "permission check already looked missing before this change",
                (true, _) => "permission checks already looked missing before this change",
                (false, 1) => "permission check looks missing, veryn cannot say since when",
                (false, _) => "permission checks look missing, veryn cannot say since when",
            };
            let note = if previous && open {
                ", veryn cannot say if the change made it worse"
            } else {
                ""
            };
            warning(out, &format!("{n} {label}{note}"), location(first), 0);
        }
    }
    if let Some(n) = doc["already_unmatched"].as_u64().filter(|n| *n > 0) {
        let noun = if n == 1 { "call" } else { "calls" };
        let message = if empty {
            format!("{n} {noun} without a matching route")
        } else {
            format!("{n} {noun} already had no matching route before this change")
        };
        warning(out, &message, "", 0);
    }
}

fn label_cards(
    lanes: &mut [Vec<Card<'_>>; 3],
    allow_green: bool,
    rules: Option<&Value>,
    deleted: &BTreeSet<&str>,
) {
    for (index, lane) in lanes.iter_mut().enumerate() {
        for card in lane {
            if card.tone == Green && !allow_green {
                card.tone = Gray;
            }
            if index == 2 {
                card.title = match card.title.as_str() {
                    "Lost" => "Permission check no longer holds".into(),
                    "Established" if !allow_green => "Not checked".into(),
                    _ => card
                        .after
                        .as_ref()
                        .map_or_else(|| card.title.clone(), |p| esc(words(p, rules))),
                };
                for p in [&mut card.before, &mut card.after].into_iter().flatten() {
                    if p.color == Green && !allow_green {
                        p.color = Gray;
                        p.word = "Not checked".into();
                    } else {
                        p.word = words(p, rules).into();
                    }
                }
                card.label = match card.tone {
                    Red | Amber => "Needs a look",
                    Green => "Permission check",
                    Gray => "Could not tell",
                    _ => "Check details",
                }
                .into();
            } else {
                if index == 0
                    && card.node.is_some_and(|n| {
                        n["change"] == "none"
                            && n["id"].as_str().is_some_and(|id| deleted.contains(id))
                    })
                {
                    card.label = "Needs a look · still imports a deleted or moved file".into();
                    continue;
                }
                let kind = match card.node.map(|n| (&n["change"], &n["hop"])) {
                    Some((change, _)) if change == "added" => "Added",
                    Some((change, _)) if change == "renamed" => "Renamed",
                    Some((change, _)) if change == "deleted" => "Deleted",
                    Some((_, hop)) if hop == 1 => "Direct link",
                    Some((_, hop)) if hop == 2 => "Indirect link",
                    _ => "Changed",
                };
                card.label = match card.tone {
                    Red | Amber => format!("{kind} · Needs a look"),
                    Gray => format!("{kind} · Could not tell"),
                    Green => format!("{kind} · Check in place"),
                    _ => kind.into(),
                };
            }
        }
    }
}

pub(super) fn opening(
    doc: &Value,
    lanes: &mut [Vec<Card<'_>>; 3],
    evidence: &Assessment,
    incomplete: bool,
    deleted: &BTreeSet<&str>,
) -> String {
    let mut out = start_with_assets("Change map", CSS, CSS_HASH, JS_HASH);
    dossier::controls(&mut out, true);
    let mut notes = limits(doc);
    let (unread, extra) = change_paths(doc);
    let auth = &evidence.pills[1];
    let allow_green = auth.color == Green
        && doc["clean"] == true
        && notes.is_empty()
        && !incomplete
        && doc["already_unmatched"] == 0;
    let rules = doc.get("safety_rules");
    label_cards(lanes, allow_green, rules, deleted);
    write!(out,r#"</div></header><main class="wrap review" data-mode="Diff"><h1>{}</h1><section class="snapshot" data-snapshot="Diff"><div class="revisions">"#, changes(doc,lanes,incomplete,extra,!unread.is_empty())).unwrap();
    pin(&mut out, doc);
    out.push_str(r#"</div><dl class="trust">"#);
    let unchanged = array(&doc["diff"]["entries"])
        .iter()
        .filter(|e| {
            e["class"] == "unchanged"
                && e["head"]["state"] == "EstablishedUnderModel"
                && e["base"]["state"] == "EstablishedUnderModel"
        })
        .count();
    // Current reports have an explicit null rule set. Count the retained
    // entries just as the receipt does, without certifying the whole report.
    let diff = &doc["diff"];
    let neutral_count = rules == Some(&Value::Null)
        && diff["schema"] == "veryn.diff/0"
        && diff["policy_changed"] == false
        && diff["comparable"] == true
        && diff["base"]["policy_present"] == true
        && diff["head"]["policy_present"] == true;
    if (allow_green || neutral_count) && unchanged > 0 {
        let noun = if unchanged == 1 { "check" } else { "checks" };
        badge(
            &mut out,
            "Permission checks",
            if allow_green { Green } else { Neutral },
            &format!("{unchanged} permission {noun} still in place"),
        );
    }
    if auth.color != Green && !(neutral_count && unchanged > 0 && auth.color == Neutral) {
        badge(
            &mut out,
            "Permission checks",
            auth.color,
            words(auth, rules),
        );
    } else if auth.color == Green && !allow_green {
        badge(&mut out, "Permission checks", Gray, "Check incomplete");
    }
    let links = &evidence.pills[2];
    badge(
        &mut out,
        "Service connections",
        links.color,
        words(links, rules),
    );
    badge(&mut out, "What veryn could not tell", Gray, &coverage(doc));
    out.push_str("</dl>");
    warnings(&mut out, doc);
    if !unread.is_empty() {
        let paths = unread
            .iter()
            .map(|p| esc(p))
            .collect::<Vec<_>>()
            .join("</code>, <code>");
        write!(
            out,
            r#"<p class="scope">Changed but not read · <code>{paths}</code></p>"#
        )
        .unwrap();
    }
    if incomplete {
        notes.push(
            if lanes[0].is_empty() {
                "Could not tell which files depend on the changes"
            } else {
                "Other files may also depend on the changes"
            }
            .into(),
        );
    }
    if !notes.is_empty() {
        write!(out, r#"<p class="scope">{}</p>"#, notes.join(" · ")).unwrap();
    }
    out.push_str(r#"<div class="key"><span data-tone="blue">Changed</span><span data-tone="red">Needs a look</span><span data-tone="amber">Review</span><span data-tone="gray">Could not tell</span><span data-tone="neutral">Check details</span>"#);
    if allow_green {
        out.push_str(r#"<span data-tone="green">In place under these rules</span>"#);
    }
    out.push_str(
        r#"<small>Choose a card for details. Arrows point to imported files.</small></div>"#,
    );
    out
}
