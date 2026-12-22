use super::report::display_path;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

fn rows(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn count(v: &Value) -> u64 {
    v.as_u64().unwrap_or_default()
}
fn plural(n: u64) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn retained(diff: &Value) -> usize {
    if diff["policy_changed"] != false
        || diff["comparable"] != true
        || ["base", "head"]
            .iter()
            .any(|s| diff[*s]["policy_present"] != true)
    {
        return 0;
    }
    rows(&diff["entries"])
        .iter()
        .filter(|e| {
            e["class"] == "unchanged"
                && e["base"]["state"] == "EstablishedUnderModel"
                && e["head"]["state"] == "EstablishedUnderModel"
        })
        .count()
}

fn finding(side: &Value) -> bool {
    matches!(
        text(&side["state"]),
        "StaticCandidate" | "ReproducedViolation" | "ReproducedRegression"
    )
}

fn unflagged(doc: &Value) -> impl Iterator<Item = &Value> {
    rows(&doc["diff"]["entries"])
        .iter()
        .filter(|entry| entry["attention"] == false && finding(&entry["head"]))
}

fn prior(doc: &Value) -> Option<String> {
    let mut facts = Vec::new();
    for known in [true, false] {
        let mut group = unflagged(doc).filter(|entry| finding(&entry["base"]) == known);
        if let Some(first) = group.next() {
            let n = 1 + group.count() as u64;
            let at = display_path(text(&first["head"]["at"]));
            facts.push(if known {
                format!(
                    "{n} permission check{} already looked missing before this change{at}",
                    plural(n)
                )
            } else {
                format!(
                    "{n} permission check{} look{} missing, veryn cannot say since when{at}",
                    plural(n),
                    if n == 1 { "s" } else { "" }
                )
            });
        }
    }
    let calls = count(&doc["already_unmatched"]);
    if calls > 0 {
        facts.push(format!(
            "{calls} call{} had no matching route before this change either",
            plural(calls)
        ));
    }
    (!facts.is_empty()).then(|| format!("  ! {} (veryn why)", facts.join(", ")))
}

// combine emits each attention entry before policy and service issues, in
// document order. Positions can repeat, so a location is not a unique key.
fn reason(doc: &Value, first: &Value, entry: Option<&Value>) -> &'static str {
    match text(&first["kind"]) {
        "lost" if entry.is_some_and(|e| e["class"] == "lost" && finding(&e["head"])) => {
            "a permission check no longer holds here"
        }
        "lost" => "veryn can no longer confirm the permission check here",
        "policy" if doc["diff"]["policy_changed"] == true => "the permission policy changed",
        "policy" => "could not compare permissions",
        "http" | "rpc" | "topic" => "a call no longer has a matching receiver",
        "rollout" => "check whether old and new versions work together",
        _ => "review the change to permissions",
    }
}

fn issue(doc: &Value) -> Option<String> {
    let mut policy_seen = false;
    let mut issues = rows(&doc["issues"]).iter().filter(|i| {
        if i["kind"] != "policy" {
            return true;
        }
        !std::mem::replace(&mut policy_seen, true)
    });
    let first = issues.next()?;
    let more = issues.count();
    let at = display_path(text(&first["at"]));
    let entry = rows(&doc["diff"]["entries"])
        .iter()
        .find(|e| e["attention"] == true);
    let reason = reason(doc, first, entry);
    let mut line = format!("  ! 1 needs a look{at}  {reason}");
    if more > 0 {
        line.push_str(&format!(" and {more} more (veryn why)"));
    }
    Some(line)
}

fn points(doc: &Value) -> u64 {
    count(&doc["unknown"]) + count(&doc["skipped"]) + count(&doc["ambiguous"])
}

fn stopped_graph(doc: &Value) -> bool {
    matches!(text(&doc["timeout_stage"]), "snapshot" | "graph")
        || doc["not_checked"]["snapshot"].is_string()
        || !doc["graph"]["nodes"].is_array()
        || !doc["graph"]["edges"].is_array()
        || !doc["graph"]["counts"]["files_changed"].is_u64()
}

fn gaps(doc: &Value) -> Vec<&'static str> {
    let mut reasons = Vec::new();
    if !doc["timeout_stage"].is_null() {
        reasons.push("stopped at the time limit");
    }
    let diff = &doc["diff"];
    if diff.is_null() && doc["not_checked"].get("diff").is_none() {
        reasons.push("permission checks were not checked, there is no policy");
    }
    if let Some(stages) = doc["not_checked"].as_object() {
        for stage in stages.keys() {
            reasons.push(match stage.as_str() {
                "diff" => "permissions not compared",
                "http" => "routes not checked",
                "rpc" => "calls between services not checked",
                "snapshot" => "could not read the change",
                _ => "part of the check did not finish",
            });
        }
    }
    if diff["head"]["policy_present"] == false {
        reasons.push("permission checks were not checked, the new version has no policy");
    } else if diff["base"]["policy_present"] == false {
        reasons.push("permission checks were not checked, there was no earlier policy");
    }
    if stopped_graph(doc) {
        reasons.push("file dependencies not checked");
    } else if doc["importers_incomplete"] == true {
        reasons.push("some dependencies could not be checked");
    }
    reasons
}

pub(super) fn render(doc: &Value, map: Option<String>) -> String {
    let failed = map.as_deref() == Some("map could not be written");
    let one = |msg: &str| {
        if failed {
            format!("veryn. {msg}, map could not be written")
        } else {
            format!("veryn. {msg}")
        }
    };
    let snapshot = &doc["not_checked"]["snapshot"];
    if snapshot == super::super::NO_BASE {
        return one("? no single common base with the default branch (veryn why)");
    }
    if snapshot == "parse_error" {
        return one("? could not read the project, the check stopped (veryn why)");
    }
    let changes = count(&doc["graph"]["counts"]["files_changed"]);
    let changed = format!("{changes} file{} changed", plural(changes));
    let total = points(doc);
    let issue = issue(doc);
    let prior = prior(doc);
    let reasons = gaps(doc);
    let folder = text(&doc["receipt"]).contains("no git, comparing folders");
    if !folder
        && issue.is_none()
        && prior.is_none()
        && reasons.is_empty()
        && (doc["clean"] == true || total > 0)
    {
        let suffix = if total == 0 {
            String::new()
        } else {
            format!(" ({total} open point{})", plural(total))
        };
        if changes == 0 {
            return one(&format!("no changes{suffix}"));
        }
        return one(&format!(
            "{changed}, nothing to flag in what was checked{suffix}"
        ));
    }

    let depend = count(&doc["impacted"]);
    let bound = if doc["importers_incomplete"] == true {
        "at least "
    } else {
        ""
    };
    let mut title = format!(
        "veryn. {changed}, {bound}{depend} file{} depend{} on {}",
        plural(depend),
        if depend == 1 { "s" } else { "" },
        if changes == 1 { "it" } else { "them" }
    );
    if changes == 0
        && !folder
        && doc["timeout_stage"].is_null()
        && doc["not_checked"].as_object().is_some_and(|g| g.is_empty())
    {
        title = "veryn. no changes".into();
    }
    if stopped_graph(doc) {
        title = match doc["git_changes"].as_array().map(Vec::len) {
            Some(n) if n > 0 => format!("veryn. at least {n} file{} changed", plural(n as u64)),
            _ => "veryn. the check did not finish".into(),
        };
    }
    let mut lines = vec![title];
    lines.extend(issue);
    lines.extend(prior);
    let mut reasons: Vec<String> = reasons.into_iter().map(str::to_owned).collect();
    let diff = &doc["diff"];
    let incomplete = diff.is_object()
        && (diff["complete"] != true
            || diff["base"]["complete"] != true
            || diff["head"]["complete"] != true);
    let uncertain = rows(&doc["issues"]).is_empty() && doc["clean"] != true;
    if reasons.is_empty() && (total > 0 || uncertain || incomplete) {
        reasons.push("not everything could be checked".into());
    }
    if total > 0 {
        reasons.push(format!("{total} open point{}", plural(total)));
    }
    if !reasons.is_empty() {
        lines.push(format!("  ? {} (veryn why)", reasons.join(", ")));
    }
    if let Some(path) = map {
        lines.push(format!("  {path}"));
    }
    let checks = retained(&doc["diff"]);
    if checks > 0 && lines.len() < 5 {
        lines.insert(
            1,
            format!(
                "  ✓ {checks} permission check{} still in place",
                plural(checks as u64)
            ),
        );
    }
    if folder {
        lines[0] = "veryn. no Git repository, compared this folder with an empty one".into();
    }
    lines.join("\n")
}

#[derive(Default)]
struct Group<'a> {
    count: usize,
    places: Vec<&'a str>,
}

// Match report::combine: per side, count a sender once per link kind
// and use the larger missed-file count from the two scans per language.
fn scan_reasons(doc: &Value, side: &str, lines: &mut Vec<String>) -> u64 {
    let mut total = 0;
    let mut missed = BTreeMap::new();
    for (field, label) in [
        ("syntax_sinks", "possible writes"),
        ("unanalyzed_sink_sites", "writes not analyzed"),
    ] {
        let n = count(&doc["diff"][side][field]);
        if n > 0 {
            lines.push(format!("{side}  {label} ({n})"));
            total += n;
        }
    }
    for (scan, label, groups) in [
        ("http", "HTTP", &["route", "client"][..]),
        (
            "rpc",
            "RPC",
            &["rpc_server", "rpc_client", "producer", "consumer"][..],
        ),
    ] {
        let report = &doc[scan][side];
        for &name in groups {
            let mut group = Group::default();
            for row in rows(&report[name]) {
                if row["status"] != "static" {
                    group.add(text(&row["at"]));
                }
            }
            if group.count > 0 {
                total += group.count as u64;
                lines.push(format!(
                    "{side}  {label} {name} ({}){}",
                    group.count,
                    group.examples()
                ));
            }
        }
        let mut seen = BTreeSet::new();
        let mut links = Group::default();
        for link in rows(&report["link"]) {
            let from = link["from"]
                .as_str()
                .unwrap_or_else(|| text(&link["client"]));
            if link["status"] == "ambiguous" && seen.insert((text(&link["kind"]), from)) {
                links.add(from);
            }
        }
        if links.count > 0 {
            total += links.count as u64;
            lines.push(format!(
                "{side}  ambiguous {label} links ({}){}",
                links.count,
                links.examples()
            ));
        }
        if let Some(languages) = report["coverage"]["not_scanned"].as_object() {
            for (lang, n) in languages {
                let previous = missed.entry(lang).or_insert(0);
                *previous = (*previous).max(count(n));
            }
        }
    }
    for (lang, n) in missed {
        if n > 0 {
            lines.push(format!(
                "{side}  not scanned: {} ({n})",
                crate::summary::escape(lang)
            ));
            total += n;
        }
    }
    total
}

pub(super) fn why(doc: &Value) -> String {
    let mut lines = vec![text(&doc["receipt"]).to_owned()];
    let label = text(&doc["base"]["label"]);
    if !label.is_empty() && label != "not checked" {
        lines.push(format!(
            "Comparing against {}.",
            crate::summary::escape(label)
        ));
    }
    let mut entries = rows(&doc["diff"]["entries"])
        .iter()
        .filter(|e| e["attention"] == true);
    for item in rows(&doc["issues"]) {
        let entry = entries.next();
        let detail = if item["kind"] == "lost" {
            reason(doc, item, entry)
        } else {
            text(&item["hint"])
        };
        lines.push(format!(
            "! {}{}",
            crate::summary::escape(detail),
            display_path(text(&item["at"]))
        ));
    }
    for entry in unflagged(doc) {
        let detail = if finding(&entry["base"]) {
            "already looked missing before this change"
        } else {
            "looks missing, veryn cannot say since when"
        };
        lines.push(format!(
            "! Permission check {detail}{}",
            display_path(text(&entry["head"]["at"]))
        ));
    }
    if count(&doc["already_unmatched"]) > 0 {
        lines.push(format!(
            "Calls without a matching route before this change: {}",
            doc["already_unmatched"]
        ));
    }
    lines.extend(gaps(doc).into_iter().map(String::from));
    if let Some(stages) = doc["not_checked"].as_object() {
        for (stage, reason) in stages {
            lines.push(format!(
                "{}  {}",
                crate::summary::escape(stage),
                crate::summary::escape(text(reason))
            ));
        }
    }
    let mut groups = BTreeMap::<(&str, &str), Group<'_>>::new();
    let mut explained = 0;
    let diff = &doc["diff"];
    for side in ["base", "head"] {
        explained += scan_reasons(doc, side, &mut lines);
        for reason in rows(&diff[side]["incomplete"]) {
            lines.push(format!("{side}  {}", crate::summary::escape(text(reason))));
        }
        for entry in rows(&diff["entries"]) {
            let state = &entry[side];
            // One state can have several explanations but only one open point.
            let causes = rows(&state["causes"]);
            let notes = rows(&state["missing"]);
            if !state.is_null() && !finding(state) && state["state"] != "EstablishedUnderModel" {
                explained += 1;
                if causes.is_empty() && notes.is_empty() {
                    groups
                        .entry((side, "permission check not confirmed"))
                        .or_default()
                        .add(text(&state["at"]));
                }
            }
            for cause in causes.iter().chain(notes) {
                groups
                    .entry((side, text(cause)))
                    .or_default()
                    .add(text(&state["at"]));
            }
        }
    }
    for (kind, items) in [
        ("skipped", &doc["guard"]),
        ("import", &doc["graph"]["unknown"]),
    ] {
        for row in rows(items) {
            explained += 1;
            groups
                .entry((kind, text(&row["reason"])))
                .or_default()
                .add(text(&row["path"]));
        }
    }
    for ((kind, reason), group) in groups {
        let examples = group.examples();
        lines.push(format!(
            "{kind}  {} ({}){examples}",
            crate::summary::escape(reason),
            group.count
        ));
    }
    let other = points(doc).saturating_sub(explained);
    if other > 0 {
        lines.push(format!("other ({other}), see veryn --json"));
    }
    lines.push("Assumptions for permission checks under policy.toml:".into());
    lines.push(
        "  The user named by the policy is the signed-in user throughout the operation.".into(),
    );
    lines.push("  Checks, lookups and writes behave as declared. The policy describes the rules you intend.".into());
    lines.push("File dependencies show possible connections. They do not prove a call.".into());
    lines.push("all of them: veryn --json".into());
    lines.join("\n")
}

impl<'a> Group<'a> {
    fn examples(&self) -> String {
        self.places.iter().map(|at| display_path(at)).collect()
    }

    fn add(&mut self, at: &'a str) {
        self.count += 1;
        if self.places.len() < 3 && !self.places.contains(&at) {
            self.places.push(at);
        }
    }
}

#[cfg(test)]
mod tests;
