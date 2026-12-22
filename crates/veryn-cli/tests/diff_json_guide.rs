#[path = "support/guide.rs"]
mod guide;

use guide::{hidden, indent, without_comments};
use serde_json::Value;
use std::collections::BTreeSet;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::SystemTime,
};

const GUIDE: &str = include_str!("../../../docs/diff.md");

/// The paragraphs a reader sees below the second-level heading `title`, each
/// joined to one line. Fences, HTML comments and indented code are left out.
fn paragraphs(guide: &str, title: &str) -> Vec<String> {
    blocks(guide, title)
        .iter()
        .map(|block| without_comments(&joined(block)))
        .collect()
}

fn joined(block: &str) -> String {
    block.lines().map(str::trim).collect::<Vec<_>>().join(" ")
}

/// The same paragraphs with their line breaks and indentation.
fn blocks(guide: &str, title: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut inside = false;
    let mut fence = None;
    let mut comment = false;
    let mut open = String::new();
    for line in guide.lines().chain([""]) {
        let text = line.trim();
        let block = indent(line) < 4;
        if let Some((mark, length)) = fence {
            if block && text.len() >= length && text.chars().all(|c| c == mark) {
                fence = None;
            }
            continue;
        }
        if comment {
            comment = !text.contains("-->");
            continue;
        }
        if !block && open.is_empty() {
            continue;
        }

        let run = |mark: char| text.chars().take_while(|c| *c == mark).count();
        let opened = if !block {
            None
        } else if run('~') >= 3 {
            Some(('~', run('~')))
        } else if run('`') >= 3 && !text[run('`')..].contains('`') {
            Some(('`', run('`')))
        } else {
            None
        };
        let hidden = block && text.starts_with("<!--");
        let after = &text[run('#')..];
        let hashes = block
            && (1..=6).contains(&run('#'))
            && (after.is_empty() || after.starts_with([' ', '\t']));
        let underline = block
            && !open.is_empty()
            && !text.is_empty()
            && (run('=') == text.len() || run('-') == text.len());
        if !(text.is_empty() || opened.is_some() || hidden || hashes || underline) {
            if !open.is_empty() {
                open.push('\n');
            }
            open.push_str(line.trim_end());
            continue;
        }

        let paragraph = std::mem::take(&mut open);
        let was_inside = inside;
        if hashes && run('#') <= 2 {
            inside = run('#') == 2 && after.trim() == title;
        } else if underline {
            inside = run('-') > 0 && joined(&paragraph) == title;
        }
        if was_inside && !underline && !paragraph.is_empty() {
            found.push(paragraph);
        }
        fence = opened;
        comment = hidden && !text.contains("-->");
    }
    found
}

struct Fixtures(PathBuf);

impl Fixtures {
    fn new(names: &[&str]) -> Self {
        fn copy(from: &Path, to: &Path) {
            fs::create_dir(to).unwrap();
            for entry in fs::read_dir(from).unwrap() {
                let entry = entry.unwrap();
                let target = to.join(entry.file_name());
                if entry.file_type().unwrap().is_dir() {
                    copy(&entry.path(), &target);
                } else {
                    fs::copy(entry.path(), target).unwrap();
                }
            }
        }
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "diff-guide-{}-{nonce}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/ts");
        for name in names {
            copy(&fixtures.join(name), &dir.join(name));
        }
        Self(dir)
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_veryn"))
            .current_dir(&self.0)
            .arg("diff")
            .args(args)
            .output()
            .unwrap()
    }
}

impl Drop for Fixtures {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn quoted(text: &str) -> Vec<&str> {
    text.split('`')
        .skip(1)
        .step_by(2)
        .take(text.matches('`').count() / 2)
        .collect()
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> Result<&'a str, String> {
    text.split_once(start)
        .and_then(|(_, s)| s.split_once(end))
        .map(|(body, _)| body)
        .ok_or_else(|| format!("missing {start} ... {end}"))
}

fn completeness(guide: &str) -> Result<(), String> {
    // diff.rs lines 455-519: the last argument of each flag call in the
    // side builder is a string literal. ParseError occurs in two conditions.
    let source = include_str!("../src/diff.rs");
    let builder = between(source, "let mut flag =", "Side {")?;
    let mut expected = BTreeSet::new();
    for call in builder.split("flag(").skip(1) {
        let args = call.split_once(");").ok_or("unfinished flag")?.0;
        let reason = args
            .trim()
            .trim_end_matches(',')
            .rsplit_once(',')
            .ok_or("reason argument")?
            .1
            .trim();
        let literal = reason
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .ok_or("nonliteral reason")?;
        expected.insert(literal);
    }
    let body = paragraphs(guide, "Completeness");
    let mut named: Vec<_> = body
        .iter()
        .filter(|p| p.starts_with("- "))
        .flat_map(|p| quoted(p))
        .collect();
    let text = body.join(" ");
    named.push(
        between(&text, "but `", "` keeps it incomplete").map_err(|_| "reason in shared prose")?,
    );
    let unique: BTreeSet<_> = named.iter().copied().collect();
    if unique != expected || named.len() != unique.len() {
        return Err(format!("reason list: {named:?} vs {expected:?}"));
    }
    Ok(())
}

struct Comparison {
    doc: Value,
    summary: String,
    exit: i32,
}

fn comparisons() -> &'static [Comparison; 3] {
    static RUNS: OnceLock<[Comparison; 3]> = OnceLock::new();
    RUNS.get_or_init(|| {
        let (clean, candidate, unknown, incomplete) = (
            "loop_guard",
            "f06_rebind_cold_v2",
            "u_dynamic_call",
            "f03_alt_branch_join",
        );
        let fixtures = Fixtures::new(&[clean, candidate, unknown, incomplete]);
        [
            (clean, clean),
            (candidate, unknown),
            (incomplete, incomplete),
        ]
        .map(|(base, head)| {
            let json = |n: &str| fixtures.run(&[base, head, "--format", "json", "--threads", n]);
            let first = json("1");
            for repeated in [json("4"), json("1")] {
                assert_eq!(first.status, repeated.status);
                assert_eq!(first.stdout, repeated.stdout);
            }
            let summary = fixtures.run(&[base, head]);
            assert_eq!(first.status, summary.status);
            Comparison {
                doc: serde_json::from_slice(&first.stdout).unwrap(),
                summary: String::from_utf8(summary.stdout).unwrap(),
                exit: first.status.code().unwrap(),
            }
        })
    })
}

fn keys(value: &Value, names: &[&str], level: &str) -> Result<(), String> {
    if names.iter().collect::<BTreeSet<_>>().len() != names.len() {
        return Err(format!("duplicate {level} key"));
    }
    for key in names {
        if value.get(*key).is_none() {
            return Err(format!("missing {level} key {key}"));
        }
    }
    Ok(())
}

fn exact_keys(value: &Value, names: &[&str], level: &str) -> Result<(), String> {
    keys(value, names, level)?;
    let actual = value.as_object().ok_or_else(|| format!("{level} object"))?;
    if let Some(key) = actual.keys().find(|k| !names.contains(&k.as_str())) {
        return Err(format!("{level} field without a name in the guide: {key}"));
    }
    Ok(())
}

/// The keys of `value` that `select` accepts.
fn keys_where(value: &Value, select: impl Fn(&str, &Value) -> bool) -> BTreeSet<&str> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, field)| select(key, field))
        .map(|(key, _)| key.as_str())
        .collect()
}

fn fields(text: &str, reasons: &str, doc: &Value) -> Result<(), String> {
    let schema = between(text, "writes schema `", "`")?;
    if doc["schema"] != schema {
        return Err("schema name".into());
    }
    let header = between(text, "The header holds ", " and the attention count.")?;
    let mut names = quoted(header);
    names.push(between(text, "the `", "` count stays")?);
    let actual: BTreeSet<_> = doc
        .as_object()
        .ok_or("header object")?
        .keys()
        .map(String::as_str)
        .filter(|k| !matches!(*k, "schema" | "entries" | "counts" | "base" | "head"))
        .collect();
    if names.len() != actual.len() || names.iter().copied().collect::<BTreeSet<_>>() != actual {
        return Err(format!("header fields: {names:?} vs {actual:?}"));
    }
    let sides = between(text, "Each side records its ", " Entries are ordered")?;
    let digests = quoted(between(sides, "input digests (", ")")?);
    if digests.len() != 4 {
        return Err("side digests".into());
    }
    let entry_fields = between(text, "Each entry carries ", " and two sides (")?;
    let (outer, requirement) = entry_fields.split_once(" (").ok_or("entry requirement")?;
    let required = requirement.strip_suffix(')').ok_or("requirement fields")?;
    let requirement_keys = quoted(required);
    let mut entry_keys = quoted(outer);
    let entry_sides = quoted(between(text, "and two sides (", "), each with")?);
    entry_keys.extend(&entry_sides);
    if requirement_keys.len() != 4
        || !text.contains(
            "each with the state, Unknown causes, site, slice root and missing explanation.",
        )
    {
        return Err("entry description".into());
    }
    if !sides.contains(" and its sink counts (") || !sides.ends_with(").") {
        return Err("side sink counts".into());
    }
    let sink_counts = quoted(between(sides, " and its sink counts (", ")")?);
    let mut side_keys = quoted(sides);
    side_keys.push(reasons);
    let slice_keys = quoted(between(text, "from the analysis report (", ");")?);
    if slice_keys.len() != 3 {
        return Err("slice fields".into());
    }
    for side in ["base", "head"] {
        exact_keys(&doc[side], &side_keys, "side")?;
        if digests.iter().any(|key| {
            !matches!(
                *key,
                "project_digest" | "policy_digest" | "policy_version" | "snapshot"
            )
        }) {
            return Err("side digest name".into());
        }
        let actual = keys_where(&doc[side], |key, _| key.contains("sink"));
        if sink_counts.iter().copied().collect::<BTreeSet<_>>() != actual {
            return Err(format!("sink count names: {sink_counts:?} vs {actual:?}"));
        }
        for phrase in [
            "whether it has a policy (`policy_present`)",
            "and a deep report (`deep_analysis`)",
            "whether it is `complete` and the reasons if not",
            "its number of compared `obligations`",
        ] {
            if !sides.contains(phrase) {
                return Err(format!("side field meaning: {phrase}"));
            }
        }
        for entry in doc["entries"].as_array().ok_or("entries array")? {
            exact_keys(entry, &entry_keys, "entry")?;
            // The two names must be the sides themselves, not only some entry fields.
            let actual = keys_where(entry, |_, field| field.get("state").is_some());
            if entry_sides.iter().copied().collect::<BTreeSet<_>>() != actual {
                return Err(format!("entry side names: {entry_sides:?} vs {actual:?}"));
            }
            exact_keys(&entry["requirement"], &requirement_keys, "requirement")?;
            exact_keys(
                &entry[side],
                &["state", "causes", "at", "slice", "missing"],
                "entry side",
            )?;
            exact_keys(&entry[side]["slice"], &slice_keys, "slice")?;
        }
    }
    Ok(())
}

/// The fields that the guide calls null for an unmatched shared sink are null
/// in a real comparison with such a sink, and no other entry field is.
fn unmatched(text: &str) -> Result<(), String> {
    static ENTRY: OnceLock<Value> = OnceLock::new();
    let entry = ENTRY.get_or_init(|| {
        let fixtures = Fixtures::new(&[]);
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/universal/mixed");
        for file in fs::read_dir(root).unwrap() {
            let file = file.unwrap();
            fs::copy(file.path(), fixtures.0.join(file.file_name())).unwrap();
        }
        let out = fixtures.run(&[".", ".", "--format", "json"]);
        let mut doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        doc["entries"][0].take()
    });
    let named: BTreeSet<_> = quoted(between(text, "could not match, ", " null.")?)
        .into_iter()
        .collect();
    for side in ["base", "head"] {
        let fields = [entry, &entry[side]].map(|v| v.as_object().unwrap());
        let null: BTreeSet<_> = fields
            .into_iter()
            .flatten()
            .filter(|(_, value)| value.is_null())
            .map(|(key, _)| key.as_str())
            .collect();
        if null != named {
            return Err(format!("null fields: {named:?} vs {null:?}"));
        }
    }
    Ok(())
}

/// The cells of a table row with one pipe on each side. An extra pipe is a cell.
fn cells(row: &str) -> Option<Vec<&str>> {
    let row = row.trim().strip_prefix('|')?.strip_suffix('|')?;
    Some(row.split('|').map(str::trim).collect())
}

/// The class names of the only table in "Classes", in the order of its rows. A
/// table is one paragraph, so its lines are consecutive in the guide.
fn class_table(guide: &str) -> Result<Vec<String>, String> {
    let mut tables: Vec<_> = blocks(guide, "Classes")
        .into_iter()
        .filter(|block| block.lines().any(|line| line.trim().starts_with('|')))
        .collect();
    let table = tables.pop().ok_or("class table is missing")?;
    if !tables.is_empty() {
        return Err("class table is not one block".into());
    }
    if table.contains("<!--") || table.lines().any(|line| indent(line) >= 4) {
        return Err("class table is partly hidden".into());
    }
    let mut rows = Vec::new();
    for line in table.lines() {
        match cells(line) {
            Some(row) if row.len() == 3 => rows.push(row),
            _ => return Err(format!("class table row: {line}")),
        }
    }
    let dashes = |cell: &&str| {
        let cell = cell.strip_prefix(':').unwrap_or(cell);
        let cell = cell.strip_suffix(':').unwrap_or(cell);
        !cell.is_empty() && cell.chars().all(|c| c == '-')
    };
    let [header, delimiter, rows @ ..] = rows.as_slice() else {
        return Err("class table has no delimiter".into());
    };
    if *header != ["Class", "Rule", "Needs attention"] {
        return Err(format!("class table header: {header:?}"));
    }
    if !delimiter.iter().all(dashes) {
        return Err(format!("class table delimiter: {delimiter:?}"));
    }
    let mut classes = Vec::new();
    for row in rows {
        let name = row[0]
            .strip_prefix('`')
            .and_then(|s| s.strip_suffix('`'))
            .ok_or_else(|| format!("class table name: {}", row[0]))?
            .to_owned();
        if classes.contains(&name) {
            return Err(format!("class table repeats {name}"));
        }
        classes.push(name);
    }
    Ok(classes)
}

fn ordering(guide: &str, text: &str) -> Result<(), String> {
    if !text.contains("Entries are ordered by class in the table order, then by id.") {
        return Err("entry order".into());
    }
    if !text.contains("belongs to and is never used for matching.") {
        return Err("slice matching".into());
    }
    let classes = class_table(guide)?;
    static ORDERED: OnceLock<Value> = OnceLock::new();
    let doc = ORDERED.get_or_init(|| {
        let names = ["loop_guard", "cp01_workspace_family"];
        let out = Fixtures::new(&names).run(&[names[0], names[1], "--format", "json"]);
        serde_json::from_slice(&out.stdout).unwrap()
    });
    let mut order = Vec::new();
    for entry in doc["entries"].as_array().ok_or("ordered entries")? {
        let rank = classes
            .iter()
            .position(|name| entry["class"] == *name)
            .ok_or("class rank")?;
        order.push((rank, entry["id"].as_str().ok_or("entry id")?));
    }
    // The class boundary must disagree with global id order.
    if !order.windows(2).all(|p| p[0] < p[1])
        || !order.windows(2).any(|p| p[0].0 == p[1].0)
        || !order.windows(2).any(|p| p[0].1 > p[1].1)
    {
        return Err("class and id sequence".into());
    }
    Ok(())
}

fn check(guide: &str) -> Result<(), String> {
    completeness(guide)?;
    let body = paragraphs(guide, "Completeness").join(" ");
    let reasons = between(&body, "JSON lists the reasons under `", "`")?;
    let text = paragraphs(guide, "JSON").join(" ");
    if !text.contains(
        "For a `changed` entry, `attention` is true only for `Unknown` to `StaticCandidate`.",
    ) {
        return Err("changed attention rule".into());
    }
    ordering(guide, &text)?;
    for run in comparisons() {
        fields(&text, reasons, &run.doc)?;
    }
    unmatched(&text)?;
    let equal = between(&text, "` always equals `", "`")?;
    let field = text
        .split_once("` always equals")
        .and_then(|(s, _)| s.rsplit_once('`'))
        .ok_or("policy equality")?
        .1;
    if (field, equal) != ("policy_attention", "policy_changed") {
        return Err("policy equality fields".into());
    }
    let condition = between(&text, "the clean condition is exit ", ". Each side")?;
    let (exit, expression) = condition
        .split_once(", which is the same as ")
        .ok_or("clean condition")?;
    let conditions = quoted(expression);
    let [comparable, complete, policy, attention] = conditions.as_slice() else {
        return Err("clean fields".into());
    };
    let (predicate, count) = expression.rsplit_once(' ').ok_or("clean count")?;
    if *policy != field
        || *attention != "attention"
        || !matches!(
            (*comparable, *complete),
            ("comparable", "complete") | ("complete", "comparable")
        )
        || predicate
            != format!("`{comparable}` and `{complete}` true, `{policy}` false and `{attention}`")
    {
        return Err("clean predicate".into());
    }
    let sentence = between(
        &text,
        "the summary prints `",
        "` right after the flags line",
    )?;
    let policy_entry_class = between(
        &text,
        "followed by one line per ",
        " entry in the attention line format",
    )?;
    let summary_text = paragraphs(guide, "Summary").join(" ");
    let summary_policy_class = between(
        &summary_text,
        "the policy line and ",
        " entries when the policy changed",
    )?;
    let changed_exit = between(&text, "so it always exits ", ".")?;
    if !text.contains("The bytes are the same for every `--threads` value and every run.") {
        return Err("thread determinism".into());
    }
    for (index, run) in comparisons().iter().enumerate() {
        let doc = &run.doc;
        if doc[field] != doc[equal] || doc[field] != (index == 1) {
            return Err("policy equality".into());
        }
        let clean = doc[*comparable] == true
            && doc[*complete] == true
            && doc[*policy] == false
            && doc[*attention].as_u64() == count.parse::<u64>().ok();
        if clean != (run.exit == 0) || exit != "0" || clean != (index == 0) {
            return Err("clean condition".into());
        }
        if index == 1
            && (run.exit != 3
                || changed_exit != run.exit.to_string()
                || !run
                    .summary
                    .lines()
                    .nth(1)
                    .is_some_and(|line| line.starts_with("comparable="))
                || run.summary.lines().nth(2) != Some(sentence))
        {
            return Err("policy summary".into());
        }
    }
    static POLICY_GAINED: OnceLock<(Value, String)> = OnceLock::new();
    let (gained_doc, gained_summary) = POLICY_GAINED.get_or_init(|| {
        let fixtures = Fixtures::new(&["f03_twin", "f03_alt_branch_join"]);
        let base_policy = fixtures.0.join("f03_twin/policy.toml");
        let policy_text = fs::read_to_string(&base_policy).unwrap().replace(
            "invalidated_by = [\"field_write\", \"alias_mutation\", \"await\"]",
            "invalidated_by = [\"field_write\", \"alias_mutation\"]",
        );
        fs::write(&base_policy, policy_text).unwrap();
        let json = fixtures.run(&["f03_twin", "f03_alt_branch_join", "--format", "json"]);
        let summary = fixtures.run(&["f03_twin", "f03_alt_branch_join"]);
        (
            serde_json::from_slice(&json.stdout).unwrap(),
            String::from_utf8(summary.stdout).unwrap(),
        )
    });
    let summary_lines: Vec<_> = gained_summary.lines().collect();
    let policy_idx = summary_lines
        .iter()
        .position(|line| *line == sentence)
        .ok_or("policy summary sentence")?;
    for claimed_class in [policy_entry_class, summary_policy_class] {
        let class_count = gained_doc["entries"]
            .as_array()
            .ok_or("policy gained entries")?
            .iter()
            .filter(|e| e["class"] == claimed_class)
            .count();
        let printed_class_lines = summary_lines[policy_idx + 1..]
            .iter()
            .take_while(|line| line.starts_with(&format!("{claimed_class} ")))
            .count();
        if gained_doc["policy_changed"] != true
            || class_count == 0
            || printed_class_lines != class_count
        {
            return Err(format!("policy gained lines: {claimed_class}"));
        }
    }
    Ok(())
}

fn active_delimiter(guide: &str) -> String {
    let lines: Vec<_> = guide.lines().collect();
    let header_idx = lines
        .iter()
        .position(|line| line.trim() == "| Class | Rule | Needs attention |")
        .expect("visible class table header");
    format!("{}\n", lines[header_idx + 1])
}

#[test]
fn diff_json_matches_guide() {
    check(GUIDE).unwrap();
    let guide = GUIDE.replace("\r\n", "\n");
    check(&guide.replace('\n', "\r\n")).unwrap();
    // Alignment is a choice of the guide.
    let delimiter = active_delimiter(&guide);
    assert_eq!(guide.matches(&delimiter).count(), 1);
    for other in [
        "|---|---|---|\n",
        "|:---|:---:|---:|\n",
        "| --- | - | :-: |\n",
    ] {
        let aligned = guide.replace(&delimiter, other);
        check(&aligned).unwrap();
        check(&aligned.replace('\n', "\r\n")).unwrap();
    }
}

#[test]
fn diff_json_rejects_drift() {
    // The markers below use LF, so the variants start from LF text.
    let guide = GUIDE.replace("\r\n", "\n");
    let reject = |changed: String, why: &str| {
        for doc in [changed.replace('\n', "\r\n"), changed] {
            let error = check(&doc).expect_err(why);
            assert!(error.contains(why), "{why}: {error}");
        }
    };
    reject(
        guide.replace(
            "true only for `Unknown` to `StaticCandidate`",
            "always false",
        ),
        "changed attention rule",
    );
    let list = between(&guide, "the summary prints them:\n\n", "\n\n").unwrap();
    for changed in hidden(list) {
        reject(guide.replace(list, &changed), "reason");
    }
    reject(guide.replace("`no_policy`, ", ""), "reason list");
    reject(
        guide.replace(list, &format!("{list}\n- `invented`")),
        "reason list",
    );
    reject(guide.replace("`complete`", "`finished`"), "header fields");
    reject(
        guide.replace("`attention` 0", "`attention` 1"),
        "clean condition",
    );
    reject(
        guide.replace("`policy_version`", "`version`"),
        "missing side key",
    );
    reject(
        guide.replace("policy changed: base", "policy changed: old"),
        "policy summary",
    );
    reject(
        guide.replace(
            "followed by one line per gained entry",
            "followed by one line per lost entry",
        ),
        "policy gained lines",
    );
    reject(
        guide.replace(
            "the policy line and gained entries when the policy changed",
            "the policy line and lost entries when the policy changed",
        ),
        "policy gained lines",
    );
    for (from, to, why) in [
        (
            "(`policy_present`)",
            "(policy_present)",
            "side field without a name in the guide: policy_present",
        ),
        (
            "(`deep_analysis`)",
            "",
            "side field without a name in the guide: deep_analysis",
        ),
        (
            "compared `obligations`",
            "compared `obligations`, `owner`",
            "missing side key owner",
        ),
        (
            "reasons under\n`incomplete`",
            "reasons under\n`reasons`",
            "missing side key reasons",
        ),
        (" and its sink counts", "", "side sink counts"),
        (
            "`sink_sites`, ",
            "",
            "side field without a name in the guide: sink_sites",
        ),
        (
            ", `syntax_sinks`\n",
            " \n",
            "side field without a name in the guide: syntax_sinks",
        ),
        (
            "and `unanalyzed_sink_sites`)",
            "`extra`)",
            "missing side key extra",
        ),
        (
            "and `unanalyzed_sink_sites`)",
            " )",
            "side field without a name in the guide: unanalyzed_sink_sites",
        ),
        (
            "`attention`, `callee_hint`",
            "`callee_hint`",
            "entry field without a name in the guide: attention",
        ),
        (
            "`attention`, `callee_hint`",
            "`attention`, `invented`, `callee_hint`",
            "missing entry key invented",
        ),
        (
            "is never used for matching",
            "is used for matching",
            "slice matching",
        ),
        (
            "by class in the table order, then by id",
            "by id, then by class in the table order",
            "entry order",
        ),
        (
            "`requirement` and `slice` are null",
            "`slice` is null",
            "null fields",
        ),
        (
            "`requirement` and `slice` are null",
            "`requirement`, `slice` and `missing` are null",
            "null fields",
        ),
    ] {
        assert_eq!(guide.matches(from).count(), 1, "{from}");
        reject(guide.replace(from, to), why);
    }
    let exchange = |a: &str, b: &str| {
        assert_eq!(guide.matches(a).count(), 1, "{a}");
        assert_eq!(guide.matches(b).count(), 1, "{b}");
        let (name_a, name_b) = (quoted(a)[0], quoted(b)[0]);
        guide
            .replace(a, &a.replace(name_a, "\0"))
            .replace(b, &b.replace(name_b, name_a))
            .replace('\0', name_b)
    };
    for (a, b, why) in [
        ("carries `id`", "sides (`base`", "entry side names"),
        ("`callee_hint`,", "and `head`)", "entry side names"),
        (
            "counts (`sink_sites`",
            "compared `obligations`",
            "sink count names",
        ),
        (
            "(`policy_present`)",
            "(`deep_analysis`)",
            "side field meaning",
        ),
        (
            "it is `complete`",
            "compared `obligations`",
            "side field meaning",
        ),
    ] {
        reject(exchange(a, b), why);
    }
    let delimiter = active_delimiter(&guide);
    let delim = delimiter.as_str();
    let blank_delim = format!("\n{delim}");
    let prose_delim = format!("Some prose.\n{delim}");
    let comment_delim = format!("<!-- x -->\n{delim}");
    let indented_delim = format!("    {delim}");
    let row = "| `lost` |";
    let last = "| `unchanged` | same state | no |\n";
    let (broken, cut) = ("class table row", "class table is not one block");
    for (from, to, why) in [
        (delim, "|wrong|wrong|\n", broken),
        (delim, "|wrong|wrong|wrong|\n", "class table delimiter"),
        (delim, "|---||---|\n", "class table delimiter"),
        (delim, "|---|:|---|\n", "class table delimiter"),
        (delim, "|---|-:-|---|\n", "class table delimiter"),
        (delim, "|---|---|\n", broken),
        (delim, "|---|---|---||\n", broken),
        (delim, "||---|---|---|\n", broken),
        (delim, "", "class table delimiter"),
        (delim, blank_delim.as_str(), cut),
        (delim, prose_delim.as_str(), broken),
        (delim, comment_delim.as_str(), cut),
        (
            delim,
            indented_delim.as_str(),
            "class table is partly hidden",
        ),
        ("| Needs attention |", "| Needs attention ||", broken),
        ("| Class | Rule |", "| Rule | Class |", "class table header"),
        ("| Class | Rule |", "Some prose.\n| Class | Rule |", broken),
        (row, "\n| `lost` |", cut),
        (row, "Some prose.\n| `lost` |", broken),
        (row, "```\ncode\n```\n| `lost` |", cut),
        (row, "| `added` |", "class table repeats added"),
        (row, "| lost |", "class table name"),
        (
            last,
            "| `unchanged` | same state | no |\nSome prose.\n",
            broken,
        ),
        (
            last,
            "| `unchanged` | same state | no |\n\n| `x` | x | no |\n",
            cut,
        ),
    ] {
        assert_eq!(guide.matches(from).count(), 1, "{from}");
        reject(guide.replace(from, to), why);
    }
    let table = between(&guide, "first matching rule wins:\n\n", "\n\n").unwrap();
    for changed in hidden(table) {
        reject(guide.replace(table, &changed), "class table is missing");
    }
}
