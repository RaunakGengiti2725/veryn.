use super::report::{display_path, finding, undecided, unflagged};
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

/// Findings from before a change that the comparison cannot judge.
fn unjudged(doc: &Value) -> Option<String> {
    let mut group = unflagged(doc).filter(|entry| undecided(doc) && finding(&entry["base"]));
    let at = display_path(text(&group.next()?["head"]["at"]));
    let n = 1 + group.count() as u64;
    Some(format!(
        "{n} permission check{} already looked missing before this change, veryn cannot say if the change made it worse{at}",
        plural(n)
    ))
}

fn prior(doc: &Value) -> Option<String> {
    let mut facts = Vec::new();
    for known in [true, false] {
        if known && undecided(doc) {
            continue;
        }
        let mut group = unflagged(doc).filter(|entry| finding(&entry["base"]) == known);
        if let Some(first) = group.next() {
            let n = 1 + group.count() as u64;
            let at = display_path(text(&first["head"]["at"]));
            facts.push(if known && doc["empty_comparison"] != true {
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
        facts.push(if doc["empty_comparison"] == true {
            format!("{calls} call{} without a matching route", plural(calls))
        } else {
            format!(
                "{calls} call{} had no matching route before this change either",
                plural(calls)
            )
        });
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

fn comparison(doc: &Value) -> &'static str {
    match text(&doc["base"]["label"]) {
        "HEAD" => " since your last commit",
        "" | "not checked" => "",
        _ => " on this branch",
    }
}

fn changed_files(n: u64, comparison: &str) -> String {
    format!("{n} file{} changed{comparison}", plural(n))
}

// Git may report just the old name of an unstaged move. A dependent
// (hop > 0) is not a changed file, even if Git reports a mode change there.
fn git_only_paths(doc: &Value) -> BTreeSet<&str> {
    let mut paths: BTreeSet<_> = rows(&doc["git_changes"])
        .iter()
        .filter_map(|entry| entry["path"].as_str())
        .collect();
    for node in rows(&doc["graph"]["nodes"]) {
        if node["hop"] == 0 {
            for key in ["path", "old_path"] {
                if let Some(path) = node[key].as_str() {
                    paths.remove(path);
                }
            }
        }
    }
    paths
}

// Component files are outside the import graph. They can appear in either
// service scan or be excluded by the guard before those scans run.
fn incomplete_imports(doc: &Value) -> bool {
    let counts = &doc["graph"]["counts"];
    if doc["importers_incomplete"] != false
        || counts["imports_unknown"] != 0
        || counts["files_imports_not_read"] != 0
    {
        return true;
    }
    let component = |lang: &str| matches!(lang, "vue" | "svelte" | "astro");
    for side in ["base", "head"] {
        let mut covered = false;
        for scan in ["http", "rpc"] {
            if let Some(langs) = doc[scan][side]["coverage"]["not_scanned"].as_object() {
                covered = true;
                if langs.iter().any(|(lang, n)| component(lang) && n != 0) {
                    return true;
                }
            }
        }
        if !covered {
            return true;
        }
    }
    rows(&doc["guard"]).iter().any(|file| {
        !matches!(text(&file["reason"]), "binary" | "lockfile")
            && text(&file["path"])
                .rsplit_once('.')
                .is_some_and(|(_, suffix)| component(&suffix.to_ascii_lowercase()))
    })
}

fn dependents(n: u64, partial: bool, changes: u64) -> String {
    let object = if changes == 1 { "it" } else { "them" };
    match (n, partial) {
        (0, true) => format!("could not tell which files depend on {object}"),
        (0, false) => format!("no file found that depends on {object}"),
        _ => {
            let bound = if partial { "at least " } else { "" };
            let verb = if n == 1 { "depends" } else { "depend" };
            format!("{bound}{n} file{} {verb} on {object}", plural(n))
        }
    }
}

// Module declarations can produce passage edges. For either kind, require
// a new unresolved import at the same unchanged location as the old edge.
fn deleted_imports(graph: &Value) -> BTreeMap<&str, BTreeSet<u64>> {
    let nodes = rows(&graph["nodes"]);
    let deleted: BTreeSet<_> = nodes
        .iter()
        .filter(|node| node["change"] == "deleted" || node["change"] == "renamed")
        .filter_map(|node| node["id"].as_str())
        .collect();
    if deleted.is_empty() {
        return BTreeMap::new();
    }
    let unchanged: BTreeMap<_, _> = nodes
        .iter()
        .filter(|node| node["change"] == "none")
        .filter_map(|node| Some((node["id"].as_str()?, node["path"].as_str()?)))
        .collect();
    let unresolved: BTreeSet<_> = rows(&graph["unknown"])
        .iter()
        .filter(|gap| gap["side"] == "head" && gap["reason"] == "unresolved_import")
        .filter_map(|gap| Some((gap["path"].as_str()?, gap["line"].as_u64()?)))
        .collect();
    let mut files = BTreeMap::<_, BTreeSet<_>>::new();
    for edge in rows(&graph["edges"]) {
        if edge["side"] != "base" {
            continue;
        }
        let (Some(from), Some(to)) = (edge["from"].as_str(), edge["to"].as_str()) else {
            continue;
        };
        let line = count(&edge["line"]);
        if line == 0 || !deleted.contains(to) || !unresolved.contains(&(from, line)) {
            continue;
        }
        if let Some(&path) = unchanged.get(from) {
            files.entry(path).or_default().insert(line);
        }
    }
    files
}

fn deleted_warning(graph: &Value) -> Option<String> {
    let files = deleted_imports(graph);
    let (path, lines) = files.first_key_value()?;
    let at = display_path(&format!("{path}:{}", lines.first()?));
    let mut warning = format!("  ! 1 file still imports a deleted or moved file{at}");
    if files.len() > 1 {
        warning.push_str(&format!(" and {} more", files.len() - 1));
    }
    Some(format!("{warning} (veryn why)"))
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
    let recorded = count(&doc["graph"]["counts"]["files_changed"]);
    let comparison = comparison(doc);
    // files_changed includes files beyond the node limit. Without their
    // identities we cannot tell which Git paths would count twice.
    let capped = recorded > veryn_lang::graph::MAX_CHANGED_FILES as u64;
    let extra = if capped {
        BTreeSet::new()
    } else {
        git_only_paths(doc)
    };
    let changes = recorded + extra.len() as u64;
    let bound = if capped { "at least " } else { "" };
    let git_count = doc["git_changes"]
        .as_array()
        .map(|files| files.len() as u64);
    let no_changes = changes == 0 && git_count == Some(0);
    let total = points(doc);
    let issue = issue(doc);
    let deleted = deleted_warning(&doc["graph"]);
    let prior = prior(doc);
    let unjudged = unjudged(doc);
    let reasons = gaps(doc);
    let folder = text(&doc["receipt"]).contains("no git, comparing folders");
    let empty = doc["empty_comparison"] == true;
    if !empty
        && !folder
        && (no_changes || recorded > 0)
        && issue.is_none()
        && deleted.is_none()
        && prior.is_none()
        && unjudged.is_none()
        && reasons.is_empty()
        && (doc["clean"] == true || total > 0)
    {
        let suffix = if total == 0 {
            String::new()
        } else {
            format!(" ({total} open point{})", plural(total))
        };
        if no_changes {
            return one(&format!("no changes{comparison}{suffix}"));
        }
        return one(&format!(
            "{bound}{}, nothing to flag in what was checked{suffix}",
            changed_files(changes, comparison)
        ));
    }

    let title = if empty {
        let next = if doc["has_parent"] == true {
            "run veryn check HEAD~1"
        } else {
            "there is no earlier commit here"
        };
        format!("nothing to compare, the last commit was not checked, {next}")
    } else if folder {
        "no Git repository, compared this folder with an empty one".into()
    } else if stopped_graph(doc) {
        match git_count {
            Some(n) if n > 0 => format!("at least {}", changed_files(n, comparison)),
            _ => "the check did not finish".into(),
        }
    } else if no_changes {
        format!("no changes{comparison}")
    } else if changes == 0 {
        format!("could not tell which files changed{comparison}")
    } else if recorded == 0 {
        let unread = rows(&doc["guard"])
            .iter()
            .any(|entry| extra.contains(text(&entry["path"])));
        let detail = if unread {
            "not read"
        } else {
            "no change of text found"
        };
        format!("{}, {detail}", changed_files(changes, comparison))
    } else {
        format!(
            "{bound}{}, {}",
            changed_files(changes, comparison),
            dependents(count(&doc["impacted"]), incomplete_imports(doc), changes)
        )
    };
    let mut lines = vec![format!("veryn. {title}")];
    lines.extend(issue);
    lines.extend(deleted);
    lines.extend(prior);
    let mut reasons: Vec<String> = reasons.into_iter().map(str::to_owned).collect();
    let diff = &doc["diff"];
    let incomplete = diff.is_object()
        && (diff["complete"] != true
            || diff["base"]["complete"] != true
            || diff["head"]["complete"] != true);
    let uncertain =
        !empty && unjudged.is_none() && rows(&doc["issues"]).is_empty() && doc["clean"] != true;
    if reasons.is_empty() && (total > 0 || uncertain || incomplete) {
        reasons.push("not everything could be checked".into());
    }
    if total > 0 {
        reasons.push(format!("{total} open point{}", plural(total)));
    }
    if let Some(fact) = unjudged {
        reasons.insert(0, fact);
    }
    if !reasons.is_empty() {
        lines.push(format!("  ? {} (veryn why)", reasons.join(", ")));
    }
    if let Some(path) = map {
        lines.push(format!("  {path}"));
    }
    // If every warning is present, share a line with the older findings.
    if lines.len() > 5 {
        let previous = lines.remove(3);
        lines[2].push_str(&previous);
    }
    let checks = retained(&doc["diff"]);
    if !empty && checks > 0 && lines.len() < 5 {
        lines.insert(
            1,
            format!(
                "  ✓ {checks} permission check{} still in place",
                plural(checks as u64)
            ),
        );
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
    if let Some(reason) = super::super::report::empty_reason(doc, false) {
        lines.push(reason);
    } else if !label.is_empty() && label != "not checked" {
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
    for (path, locations) in deleted_imports(&doc["graph"]) {
        for line in locations {
            let at = display_path(&format!("{path}:{line}"));
            lines.push(format!(
                "! This file still imports a deleted or moved file{at}"
            ));
        }
    }
    let open = undecided(doc);
    for entry in unflagged(doc) {
        let (mark, detail) = if doc["empty_comparison"] == true || !finding(&entry["base"]) {
            ("!", "looks missing, veryn cannot say since when")
        } else if open {
            (
                "?",
                "already looked missing before this change, veryn cannot say if the change made it worse",
            )
        } else {
            ("!", "already looked missing before this change")
        };
        lines.push(format!(
            "{mark} Permission check {detail}{}",
            display_path(text(&entry["head"]["at"]))
        ));
    }
    if open {
        lines.push(
            "veryn notices a lost check only where it confirmed one before the change.".into(),
        );
    }
    if count(&doc["already_unmatched"]) > 0 && doc["empty_comparison"] == true {
        lines.push(format!(
            "Calls without a matching route: {}",
            doc["already_unmatched"]
        ));
    } else if count(&doc["already_unmatched"]) > 0 {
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
