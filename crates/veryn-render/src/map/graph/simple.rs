//! The first screen of the local change map. Only labels supplied by the
//! renderer are translated. Paths, source text and saved evidence stay intact.
use super::{Card, Color, array, dossier, esc, pin};
use crate::map::{Assessment, Pill, finish_with_script, start_with_assets};
use Color::*;
use serde_json::Value;
use std::{collections::BTreeSet, fmt::Write};

const CSS: &str = concat!(include_str!("../map.css"), include_str!("inline.css"));
const CSS_HASH: &str = "e2MPqlof7zcMY+Olhh4MeJoeq/HJzr973chPqi5Zcl4=";
const JS: &str = include_str!("simple.js");
const JS_HASH: &str = "SB4OMHJYGQvSZFdUcS8u9SgILuhEDd6VTFQf+vlxrVI=";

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
            "signals" => continue,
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

// Keep the scope of a negative observation beside the observation itself.
// A new file has no older body to compare and is outside this count.
fn unread_files(rows: &[Value]) -> Option<String> {
    let mut counts = [0usize; 6];
    for row in rows {
        let index = match row["reason"].as_str() {
            Some("new_file") => continue,
            Some("language") => 0,
            Some("parse_error") => 1,
            Some("too_large") => 2,
            Some("skipped") => 3,
            Some("test_file") => 4,
            _ => 5,
        };
        counts[index] += 1;
    }
    let total: usize = counts.iter().sum();
    if total == 0 {
        return None;
    }
    let descriptions = [
        "in another language",
        if counts[1] == 1 {
            "that does not parse"
        } else {
            "that do not parse"
        },
        "too large",
        "generated or binary",
        if counts[4] == 1 {
            "test file"
        } else {
            "test files"
        },
        "for another reason",
    ];
    let reasons = counts
        .into_iter()
        .zip(descriptions)
        .filter(|(n, _)| *n > 0)
        .map(|(n, reason)| format!("{n} {reason}"))
        .collect::<Vec<_>>()
        .join(", ");
    let noun = if total == 1 { "file was" } else { "files were" };
    Some(format!("{total} changed {noun} not compared: {reasons}."))
}

fn comparison(doc: &Value) -> (String, bool) {
    let Some(signals) = doc.get("signals") else {
        return (String::new(), false);
    };
    let read = &doc["signals_read"];
    let mut sentences = Vec::new();
    let mut incomplete = true;
    if doc["not_checked"].get("signals").is_some() || doc["timeout_stage"] == "signals" {
        sentences.push("The search for removed checks stopped at its limit.".to_owned());
    } else if !signals.is_array()
        || doc
            .get("signals_read")
            .is_some_and(|read| !read.is_object())
    {
        sentences.push("Check comparison unavailable.".to_owned());
    } else if let Some(n) = read["decided_by_policy"].as_u64().filter(|n| *n > 0) {
        sentences.push(if n == 1 {
            "1 change at a check was left to your policy.".to_owned()
        } else {
            format!("{n} changes at a check were left to your policy.")
        });
    } else if read["functions"] == 0 {
        incomplete = false;
        sentences.push("No changed function to compare for removed checks.".to_owned());
    } else {
        incomplete = false;
        if signals.as_array().is_some_and(Vec::is_empty)
            && read["decided_by_policy"].as_u64() == Some(0)
            && let Some(n) = read["functions"].as_u64().filter(|n| *n > 0)
        {
            let noun = if n == 1 { "function" } else { "functions" };
            sentences.push(format!(
                "No removed check seen before a write in the {n} {noun} compared."
            ));
        }
    }
    if let (Some(gone), Some(ambiguous)) = (read["gone"].as_u64(), read["ambiguous"].as_u64()) {
        let n = u128::from(gone) + u128::from(ambiguous);
        if n > 0 {
            let noun = if n == 1 { "function" } else { "functions" };
            sentences.push(format!("{n} {noun} could not be compared."));
            incomplete = true;
        }
    }
    if let Some(files) = unread_files(array(&read["not_read"])) {
        sentences.push(files);
        incomplete = true;
    }
    (sentences.join(" "), incomplete)
}

fn headline(doc: &Value, lanes: &[Vec<Card<'_>>; 3], summary: &str) -> String {
    let removed = array(&doc["signals"])
        .iter()
        .filter(|row| row["kind"] == "check_removed")
        .count();
    let functions = lanes[1]
        .iter()
        .filter(|card| !card.preview.is_empty())
        .filter_map(|card| card.node)
        .filter(|n| super::assessment::analyzed(n) && n["symbols_state"] == "read")
        .flat_map(|n| array(&n["symbols"]))
        .filter(|s| {
            matches!(s["kind"].as_str(), Some("function" | "method"))
                && matches!(s["change"].as_str(), Some("modified" | "added" | "deleted"))
                && s["name"].as_str().is_some_and(|s| !s.trim().is_empty())
        })
        .count();
    if removed == 0 && functions == 0 {
        return summary.to_owned();
    }
    let mut out = String::from(r#"<span class="metrics">"#);
    if removed > 0 {
        let noun = if removed == 1 { "check" } else { "checks" };
        write!(
            out,
            r#"<span class="loss"><strong>{removed}</strong> {noun} removed</span>"#
        )
        .unwrap();
    }
    if functions > 0 {
        let noun = if functions == 1 {
            "function"
        } else {
            "functions"
        };
        write!(
            out,
            r#"<span class="changed"><strong>{functions}</strong> {noun} changed</span>"#
        )
        .unwrap();
    }
    // Preserve the graph's exact lower bounds and any missing counts.
    for part in summary.split(", ") {
        out.push_str("<span>");
        for (i, word) in part.split_whitespace().enumerate() {
            if i != 0 {
                out.push(' ');
            }
            if word.parse::<usize>().is_ok() {
                write!(out, "<strong>{word}</strong>").unwrap();
            } else {
                out.push_str(word);
            }
        }
        out.push_str("</span>");
    }
    out.push_str("</span>");
    out
}

// A reason that explains one missing check must not hide a second gap.
fn only_missing_policy(doc: &Value) -> bool {
    let graph = &doc["graph"];
    let counts = &graph["counts"];
    doc.get("diff") == Some(&Value::Null)
        && doc["not_checked"].as_object().is_some_and(|g| g.is_empty())
        && doc["timeout_stage"].is_null()
        && ["unknown", "skipped", "ambiguous", "already_unmatched"]
            .iter()
            .all(|k| doc[*k] == 0)
        && doc["issues"].as_array().is_some_and(Vec::is_empty)
        && array(&doc["not_judged"]).is_empty()
        && array(&doc["guard"]).is_empty()
        && counts["files_skipped"] == 0
        && counts["files_changed"]
            == array(&graph["nodes"])
                .iter()
                .filter(|n| n["hop"] == 0)
                .count() as u64
        && array(&graph["nodes"])
            .iter()
            .all(|n| n["symbols_state"] == "read" && n["hunks_state"] == "complete")
        && ["http", "rpc"].iter().all(|scan| {
            ["base", "head"].iter().all(|side| {
                doc[*scan][*side]["coverage"]["not_scanned"]
                    .as_object()
                    .is_some_and(|rows| rows.values().all(|n| *n == 0))
            })
        })
}

fn check_incomplete(doc: &Value) -> bool {
    let diff = &doc["diff"];
    let has_issue = !array(&doc["issues"]).is_empty()
        || array(&doc["signals"]).iter().any(|item| {
            matches!(
                item["kind"].as_str(),
                Some("check_removed" | "check_moved" | "check_replaced")
            )
        });
    (!has_issue && doc["clean"] != true)
        || doc["not_checked"].get("signals").is_some()
        || doc["timeout_stage"] == "signals"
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
    // A signal can answer the question about worsening at one write.
    // It does not settle the earlier finding or establish complete coverage.
    let answered: BTreeSet<_> = array(&doc["signals_read"]["answered"])
        .iter()
        .filter_map(Value::as_str)
        .filter(|at| super::assessment::file(at).is_some())
        .collect();
    let open = array(&doc["not_judged"])
        .iter()
        .any(|row| row["at"].as_str().is_none_or(|at| !answered.contains(at)));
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
            if index == 2 && !card.preview.is_empty() {
                card.label = match card.tone {
                    Red => "Needs a look",
                    Neutral => "Check added",
                    _ => "Could not tell",
                }
                .into();
            } else if index == 2 {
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
    let (scope, incomplete_search) = comparison(doc);
    let (unread, extra) = change_paths(doc);
    let auth = &evidence.pills[1];
    let no_policy = !incomplete
        && !incomplete_search
        && notes.len() == 1
        && unread.is_empty()
        && extra == 0
        && auth.color == Gray
        && evidence.pills[2].color == Neutral
        && only_missing_policy(doc);
    let allow_green = auth.color == Green
        && array(&doc["signals"])
            .iter()
            .all(|item| item["kind"] == "check_added")
        && doc["clean"] == true
        && notes.is_empty()
        && !incomplete_search
        && !incomplete
        && doc["already_unmatched"] == 0;
    let rules = doc.get("safety_rules");
    label_cards(lanes, allow_green, rules, deleted);
    write!(out,r#"</div></header><main class="wrap review" data-mode="Diff"><h1>{}</h1><section class="snapshot" data-snapshot="Diff"><div class="revisions">"#, headline(doc,lanes,&changes(doc,lanes,incomplete,extra,!unread.is_empty()))).unwrap();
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
    if no_policy {
        badge(&mut out, "Permission rules", Gray, "No policy");
    } else if auth.color != Green && !(neutral_count && unchanged > 0 && auth.color == Neutral) {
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
    let status = if no_policy {
        "No policy to check against".to_owned()
    } else {
        coverage(doc)
    };
    badge(&mut out, "What veryn could not tell", Gray, &status);
    out.push_str("</dl>");
    if !scope.is_empty() {
        write!(out, r#"<p class="scope comparison">{}</p>"#, esc(&scope)).unwrap();
    }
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
    if lanes[1].iter().any(|card| !card.preview.is_empty()) {
        out.push_str(r#"<span class="minus">Removed</span><span class="plus">Added</span>"#);
    }
    if allow_green {
        out.push_str(r#"<span data-tone="green">In place under these rules</span>"#);
    }
    out.push_str(
        r#"<small>Choose a card for details. Arrows point to imported files.</small></div>"#,
    );
    out
}
