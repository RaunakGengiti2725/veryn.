#[path = "support/guide.rs"]
mod guide;

use guide::paragraphs;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::{Command, Output},
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

const GUIDE: &str = include_str!("../../../docs/comment.md");

fn between<'a>(text: &'a str, start: &str, end: &str) -> Result<&'a str, String> {
    text.split_once(start)
        .and_then(|(_, rest)| rest.split_once(end))
        .map(|(s, _)| s)
        .ok_or_else(|| format!("missing {start} ... {end}"))
}

fn number(text: &str) -> Result<usize, String> {
    text.replace(',', "")
        .parse()
        .map_err(|_| format!("invalid number {text}"))
}

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_veryn"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn report(dir: &Path, base: &str, head: &str) -> Value {
    fn copy(src: &Path, dst: &Path) {
        fs::create_dir_all(dst).unwrap();
        for entry in fs::read_dir(src).unwrap() {
            let entry = entry.unwrap();
            let target = dst.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), target).unwrap();
            }
        }
    }
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    for name in [base, head] {
        let target = dir.join(name);
        if !target.exists() {
            copy(&fixtures.join(name), &target);
        }
    }
    let output = run(dir, &["diff", base, head, "--format", "json"]);
    assert!(matches!(output.status.code(), Some(0 | 3)), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn render(dir: &Path, doc: &Value, extra: &[&str]) -> Result<String, String> {
    fs::write(dir.join("report.json"), doc.to_string()).unwrap();
    let out = run(dir, &[&["comment", "report.json"][..], extra].concat());
    if !out.status.success() {
        return Err(format!("comment: {}", String::from_utf8_lossy(&out.stderr)));
    }
    String::from_utf8(out.stdout).map_err(|e| e.to_string())
}

/// The cells of a table row. Only one pipe on each side is a border; one more
/// adds an empty cell, as it does in Markdown.
fn cells(row: &str) -> Vec<&str> {
    let row = row.strip_prefix('|').unwrap_or(row);
    let row = row.strip_suffix('|').unwrap_or(row);
    row.split('|').map(str::trim).collect()
}

fn exits(guide: &str, dir: &Path) -> Result<(), String> {
    // Separate table rows before paragraph folding so an indented row cannot
    // continue a preceding paragraph. The shared reader handles section bounds.
    // Each row keeps its line number in the guide as the first cell.
    let rows = guide
        .lines()
        .enumerate()
        .map(|(number, line)| {
            let row = line.trim_start();
            if row.starts_with('|') {
                format!("\n{}|{number}{row}\n", &line[..line.len() - row.len()])
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut codes = BTreeMap::new();
    let mut numbers: Vec<usize> = Vec::new();
    let mut heading = Vec::new();
    for row in paragraphs(&rows, "Exit status") {
        if !row.starts_with('|') {
            continue;
        }
        let cells = cells(&row);
        let [number, code, meaning] = cells.as_slice() else {
            return Err("malformed exit row".into());
        };
        numbers.push(number.parse().unwrap());
        if matches!((*code, *meaning), ("Code", "Meaning") | ("---", "---")) {
            heading.push((numbers.len(), code.to_string()));
            continue;
        }
        let key = meaning.split([';', ',']).next().unwrap();
        if matches!(key, "usage error" | "unreadable input")
            && !meaning.ends_with("; nothing is written to stdout")
        {
            return Err(format!("missing stdout rule for {key}"));
        }
        if codes.insert(key.to_owned(), code.to_string()).is_some() {
            return Err("duplicate exit row".into());
        }
    }
    if codes.len() != 4 {
        return Err("exit row count".into());
    }
    // A reader sees one table only if its lines follow each other directly,
    // with a blank line above the header and below the last row.
    if heading != [(1, "Code".to_owned()), (2, "---".to_owned())] {
        return Err("exit table header".into());
    }
    if numbers.windows(2).any(|pair| pair[0] + 1 != pair[1]) {
        return Err("exit rows are not consecutive".into());
    }
    let blank = |number: usize| {
        let line = guide.lines().nth(number).unwrap_or_default();
        line.trim_matches([' ', '\t', '\r']).is_empty()
    };
    if !blank(numbers[0] - 1) || !blank(numbers[numbers.len() - 1] + 1) {
        return Err("exit table needs a blank line on each side".into());
    }
    for (meaning, args) in [
        ("comment rendered", vec!["comment", "report.json"]),
        ("usage error", vec!["comment"]),
        ("unreadable input", vec!["comment", "missing.json"]),
        (
            "output write error",
            vec!["comment", "report.json", "--out", "."],
        ),
    ] {
        let output = run(dir, &args);
        let code = output.status.code().ok_or("terminated")?;
        if codes.get(meaning) != Some(&code.to_string())
            || (matches!(code, 64 | 65) && !output.stdout.is_empty())
        {
            return Err(format!("exit for {meaning}: {code}"));
        }
    }
    Ok(())
}

fn map(guide: &str, dir: &Path) -> Result<(String, String), String> {
    let flag = between(guide, "optional `", "` flag")?;
    let scheme = between(guide, "Only `", "` URLs")?;
    let limit = number(between(guide, "at most ", " bytes")?)?;
    let chars = between(guide, "ASCII letters, digits, and `", "` are accepted")?;
    if flag != "--map-url" || !(32..=8192).contains(&limit) {
        return Err("map arguments".into());
    }
    if scheme != "https://" {
        return Err("map scheme".into());
    }
    let prefix = format!("{scheme}example.invalid/");
    let url = format!("{prefix}{}", "a".repeat(limit.saturating_sub(prefix.len())));
    let probe = |url: &str| run(dir, &["comment", "report.json", flag, url]);
    if !probe(&url).status.success() {
        return Err("map limit".into());
    }
    for invalid in [
        format!("{url}a"),
        "http://example.invalid/".into(),
        format!("{prefix} "),
        format!("{prefix}\""),
    ] {
        let output = probe(&invalid);
        if output.status.code() != Some(64) || !output.stdout.is_empty() {
            return Err(format!("map rejection: {}", invalid.len()));
        }
    }
    // Probe both listed and omitted punctuation. Reuse the observed alphabet
    // across controls, never the list extracted from a previous guide.
    static ALLOWED: OnceLock<BTreeSet<char>> = OnceLock::new();
    let alphanumeric: String = ('!'..='~').filter(char::is_ascii_alphanumeric).collect();
    if !probe(&format!("{prefix}{alphanumeric}")).status.success() {
        return Err("map letters and digits".into());
    }
    let actual = ALLOWED.get_or_init(|| {
        ('!'..='~')
            .filter(|c| c.is_ascii_punctuation())
            .filter(|c| probe(&format!("{prefix}{c}")).status.success())
            .collect()
    });
    if chars.chars().collect::<BTreeSet<_>>() != *actual || chars.len() != actual.len() {
        return Err(format!("map characters: {actual:?}"));
    }
    Ok((flag.to_owned(), url))
}

fn check(guide: &str) -> Result<(), String> {
    // The marker is a literal code span, not an HTML comment.
    let protected = guide.replace("`<!-- ", "`&lt;!-- ");
    let text = paragraphs(&protected, "Output contract")
        .join(" ")
        .replace("`&lt;!-- ", "`<!-- ");
    let mut bullets = BTreeMap::new();
    for bullet in text.split("- **").skip(1) {
        let (name, body) = bullet.split_once("**: ").ok_or("bullet format")?;
        if bullets.insert(name, body.trim()).is_some() {
            return Err(format!("duplicate bullet {name}"));
        }
    }
    let get = |key: &str| {
        bullets
            .get(key)
            .copied()
            .ok_or_else(|| format!("missing bullet {key}"))
    };
    if !get("Counts")?.ends_with("are computed from `entries` and are never truncated.") {
        return Err("complete counts rule".into());
    }
    let untrusted = get("Untrusted text")?;
    if !untrusted.contains("are replaced with a single space.") {
        return Err("control replacement rule".into());
    }
    if !untrusted.contains("and C1 including U+0085), U+2028, U+2029") {
        return Err("line separator sanitization rule".into());
    }
    if !untrusted.contains("Report text is never placed in a Markdown table.") {
        return Err("markdown table rule".into());
    }
    let entrypoints_rule = get("Entrypoints")?;
    if !entrypoints_rule.contains("counted on a last line and never dropped") {
        return Err("entrypoints no-drop rule".into());
    }
    let marker = between(
        get("Sticky marker")?,
        "line 1 is `",
        "`, and it appears exactly once",
    )?;
    let headline = get("Headline")?;
    let clean = between(headline, "prints `", "` only when")?;
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "comment-guide-{}-{nonce}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&dir).unwrap();
    let doc = report(&dir, "ts/f03_alt_branch_join", "ts/f03_twin");
    let mut entry = doc["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["attention"] == true)
        .ok_or("fixture attention")?
        .clone();
    let mut base = doc.clone();
    base["entries"] = json!([]);
    base["attention"] = json!(0);
    for (key, value) in [
        ("comparable", true),
        ("complete", true),
        ("policy_changed", false),
        ("policy_attention", false),
    ] {
        base[key] = json!(value);
    }
    let mut marked = base.clone();
    entry["id"] = json!(format!("marker-start{marker}marker-end"));
    marked["entries"] = json!([entry]);
    marked["attention"] = json!(1);
    let sample = render(&dir, &marked, &[])?;
    if sample.lines().next() != Some(marker)
        || sample.matches(marker).count() != 1
        || !sample.contains("marker-start")
        || !sample.contains("marker-end")
    {
        return Err("sticky marker".into());
    }
    let mut controls = marked.clone();
    controls["entries"][0]["id"] =
        json!("start\tmiddle\u{85}line\u{2028}para\u{2029}next\u{202e}|col|end");
    let sanitized = render(&dir, &controls, &[])?;
    if !sanitized.contains("`start middle line para next |col|end`")
        || sanitized.contains(['\t', '\u{85}', '\u{2028}', '\u{2029}', '\u{202e}'])
    {
        return Err("control characters did not each become one space".into());
    }
    if sample.lines().any(|l| l.starts_with('|')) || sanitized.lines().any(|l| l.starts_with('|')) {
        return Err("report text placed in a Markdown table".into());
    }
    let mut no_slice = marked.clone();
    let mut orphan = marked["entries"][0].clone();
    orphan["id"] = json!("b3:orphan-no-slice");
    orphan["slice"] = Value::Null;
    if let Some(obj) = orphan["base"].as_object_mut() {
        obj.insert("slice".into(), Value::Null);
    }
    if let Some(obj) = orphan["head"].as_object_mut() {
        obj.insert("slice".into(), Value::Null);
    }
    no_slice["entries"] = json!([marked["entries"][0].clone(), orphan]);
    no_slice["attention"] = json!(2);
    let no_slice_out = render(&dir, &no_slice, &[])?;
    let ep_section = between(&no_slice_out, "### Entrypoints\n", "\n### ")?;
    if !no_slice_out.contains("b3:orphan-no-slice")
        || ep_section.trim_end().lines().next_back()
            != Some("- no entrypoint recorded (1 attention item)")
    {
        return Err("entries without an entrypoint were dropped or not last".into());
    }
    exits(guide, &dir)?;
    let conditions = between(
        headline,
        "only when ",
        ", and there are zero attention items.",
    )?;
    let (positive, negative) = conditions
        .split_once(" are true, ")
        .ok_or("headline flags")?;
    let negative = negative
        .strip_suffix(" are false")
        .ok_or("headline false flags")?;
    let mut flags = BTreeSet::new();
    for (clause, value) in [(positive, true), (negative, false)] {
        for name in clause.split(" and ") {
            let key = name.trim_matches('`');
            if base[key] != value || !flags.insert(key) {
                return Err(format!("headline condition {key}"));
            }
            let mut changed = base.clone();
            changed[key] = json!(!value);
            if render(&dir, &changed, &[])?.contains(clean) {
                return Err(format!("clean despite {key}"));
            }
        }
    }
    if flags.len() != 4 || sample.contains(clean) || !render(&dir, &base, &[])?.contains(clean) {
        return Err("clean headline".into());
    }

    // The policy sentence is the whole second section, before any list, and
    // occurs only with a changed policy.
    let policy = get("Policy change")?;
    let key = between(policy, "when `", "` is true")?;
    let sentence = between(policy, "the second section prints `", "` before any list")?;
    let changed = report(&dir, "universal/mixed", "ts/f03_alt_branch_join");
    let output = render(&dir, &changed, &[])?;
    let mut parts: Vec<Vec<&str>> = Vec::new();
    for line in output.lines().filter(|line| !line.is_empty()) {
        if line.starts_with('#') {
            parts.push(Vec::new());
        } else if let Some(part) = parts.last_mut() {
            part.push(line);
        }
    }
    if changed[key] != true
        || parts.get(1).is_none_or(|part| *part != [sentence])
        || parts[0].iter().any(|line| line.starts_with("- "))
        || sample.contains(sentence)
    {
        return Err(format!("policy section: {key}, {sentence}"));
    }

    let map_rule = get("Map link")?;
    let (flag, url) = map(map_rule, &dir)?;
    let mapped = render(&dir, &marked, &[&flag, &url])?;
    let order = get("Section order")?
        .split_once(". Each Needs attention")
        .ok_or("section order")?
        .0;
    let mut depth = 0;
    let labels: String = order
        .chars()
        .filter(|c| match c {
            '(' => {
                depth += 1;
                false
            }
            ')' => {
                depth -= 1;
                false
            }
            _ => depth == 0,
        })
        .collect();
    let mut sections: Vec<_> = labels
        .split(',')
        .map(|name| name.trim().trim_start_matches("and "))
        .collect();
    let map_name = between(map_rule, "`### ", "` section")?;
    let entry_name = between(get("Entrypoints")?, "`### ", "` section")?;
    let last = sections.len().checked_sub(1).ok_or("section order")?;
    if sections[0] != between(map_rule, "one link before ", ".")? || !mapped.contains(&url) {
        return Err("section order for map link".into());
    }
    sections.insert(last, entry_name);
    sections.insert(0, map_name);
    sections.insert(
        0,
        *bullets.get_key_value("Counts").ok_or("counts heading")?.0,
    );
    let headings: Vec<_> = mapped
        .lines()
        .filter_map(|line| line.strip_prefix("### "))
        .collect();
    if headings != sections {
        return Err(format!("section order: {headings:?} vs {sections:?}"));
    }

    let size = get("Size cap")?;
    if !size.contains("cut only at line boundaries.") {
        return Err("line boundary cut rule".into());
    }
    if !size.contains("The headline, counts, first section header, and limits line are never cut.")
    {
        return Err("never cut rule".into());
    }
    let cap = number(between(size, "at most ", " bytes")?)?;
    let cut = between(size, "ends with `", "`. The headline")?;
    let count = 1000;
    let mut large = base;
    large["entries"] = Value::Array(
        (0..count)
            .map(|i| {
                let mut copy = entry.clone();
                copy["id"] = json!(format!("b3:copy-{i:04}"));
                copy
            })
            .collect(),
    );
    large["attention"] = json!(count);
    let output = render(&dir, &large, &[])?;
    let attention = between(&output, "### Needs attention\n", "\n### ")?;
    let shown = attention.lines().filter(|s| s.starts_with("- ")).count();
    let longest = attention.lines().map(str::len).max().unwrap_or(0);
    // A one-sided upper bound would also accept an inflated limit. Allow
    // space for one unsplit row and the remaining section headers and notes.
    if output.len() > cap || cap - output.len() > longest + 1024 {
        return Err(format!(
            "size cap: {cap}, output {}, longest {longest}",
            output.len()
        ));
    }
    // The run leaves room for a slightly different limit, the source does not.
    let source = between(
        include_str!("../src/comment.rs"),
        "const MAX_BYTES: usize = ",
        ";",
    )?;
    if number(&source.replace('_', ""))? != cap {
        return Err(format!("size cap: {cap}, source {source}"));
    }
    let attention_rows: Vec<_> = attention.lines().filter(|s| s.starts_with("- ")).collect();
    let first_row = attention_rows.first().ok_or("no attention row")?;
    if attention_rows
        .iter()
        .enumerate()
        .any(|(i, row)| *row != first_row.replace("b3:copy-0000", &format!("b3:copy-{i:04}")))
    {
        return Err("cut inside a line".into());
    }
    let limits_section = output
        .split_once("\n### Limits\n\n")
        .map(|(_, rest)| rest.trim())
        .ok_or("missing limits line in cut output")?;
    if !output.contains("## veryn. diff:")
        || !output.contains("### Counts\n")
        || !output.contains("### Needs attention\n")
        || !limits_section.starts_with('`')
        || !limits_section.ends_with('`')
    {
        return Err("headline, counts, first section header, or limits line cut".into());
    }
    if shown == 0
        || shown >= count
        || attention.trim_end().lines().next_back()
            != Some(cut.replace(" N ", &format!(" {} ", count - shown)).as_str())
    {
        return Err(format!("cut list: {shown}"));
    }
    let counts = between(get("Counts")?, "class counts (", ") are computed")?;
    let expected = counts
        .split('`')
        .skip(1)
        .step_by(2)
        .map(|key| {
            let n = if entry["class"] == key { count } else { 0 };
            format!("{key}={n}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    if !output.lines().any(|line| line == expected) {
        return Err(format!("class counts: {expected}"));
    }
    Ok(())
}

#[test]
fn comment_contract() {
    check(GUIDE).unwrap();
    let guide = GUIDE.replace("\r\n", "\n");
    check(&guide.replace('\n', "\r\n")).unwrap();
}

#[test]
fn rejects_incorrect_contract() {
    // The markers below use LF, so the variants start from LF text.
    let guide = GUIDE.replace("\r\n", "\n");
    let swap = |a: &str, b: &str| {
        guide
            .replace(a, "TEMP_LABEL")
            .replace(b, a)
            .replace("TEMP_LABEL", b)
    };
    for (changed, reason) in [
        (
            guide.replace("never truncated", "sometimes truncated"),
            "complete counts rule",
        ),
        (
            guide.replace("are replaced with a single space", "are kept as they are"),
            "control replacement rule",
        ),
        (
            guide.replace("cut only at line\n  boundaries", "cut also inside lines"),
            "line boundary cut rule",
        ),
        (
            guide.replace(
                "section header, and limits line are never cut",
                "section header, and limits line can be cut",
            ),
            "never cut rule",
        ),
        (
            guide.replace(
                "and C1 including U+0085), U+2028, U+2029",
                "and C1 including U+0085), U+2029",
            ),
            "line separator sanitization rule",
        ),
        (
            guide.replace(
                "Report text is never placed in a Markdown",
                "Report text is always placed in a Markdown",
            ),
            "markdown table rule",
        ),
        (
            guide.replace("and never dropped", "and then dropped"),
            "entrypoints no-drop rule",
        ),
        (guide.replace("60,000", "65,000"), "size cap"),
        (
            guide.replace("60,000", "61,000"),
            "size cap: 61000, source 60_000",
        ),
        (
            guide.replace("policy changed: base and head", "policy changed: both"),
            "policy section",
        ),
        (
            guide.replace("when `policy_changed` is true", "when `complete` is true"),
            "policy section",
        ),
        (swap("Gained", "Open unknowns"), "section order"),
        (swap("| 64 |", "| 65 |"), "exit for usage error"),
        (guide.replace("-._~:", "-._:"), "map characters"),
        (
            guide.replace("veryn-comment v1", "veryn-comment v2"),
            "sticky marker",
        ),
        (
            guide.replace(
                "| 0 | comment rendered |",
                "| 0 | comment rendered |\n| 2 | extra |",
            ),
            "exit row count",
        ),
    ] {
        for text in [changed.replace('\n', "\r\n"), changed] {
            let error = check(&text).unwrap_err();
            assert!(error.contains(reason), "{reason}: {error}");
        }
    }
}

/// Markdown shows no table, or a shorter one, when its lines are separated.
#[test]
fn exit_table_must_be_unbroken() {
    // The markers below use LF, so the variants start from LF text.
    let guide = GUIDE.replace("\r\n", "\n");
    let apart = "exit rows are not consecutive";
    let sides = "exit table needs a blank line on each side";
    let extra = "malformed exit row";
    let last = "| 1 | output write error |";
    for (from, to, reason) in [
        ("|---|---|", "\n|---|---|", apart),
        ("| 0 |", "\n| 0 |", apart),
        ("| 64 |", "\n| 64 |", apart),
        ("| 1 |", "\n| 1 |", apart),
        ("| 1 |", "\nSome text.\n\n| 1 |", apart),
        ("| 1 |", "<!-- x -->\n| 1 |", apart),
        ("| Code | Meaning |\n|---|---|\n", "", "exit table header"),
        ("|---|---|\n", "", "exit table header"),
        ("| Code |", "| Status |", "exit row count"),
        ("| Meaning |", "| Meaning ||", extra),
        ("|---|---|", "|---|---||", extra),
        ("| Code |", "|| Code |", extra),
        ("|---|---|", "||---|---|", extra),
        ("| Code |", "Some text.\n| Code |", sides),
        (last, "| 1 | output write error |\nSome text.", sides),
    ] {
        assert_eq!(guide.matches(from).count(), 1, "{from}");
        let changed = guide.replace(from, to);
        for text in [changed.replace('\n', "\r\n"), changed] {
            assert_eq!(check(&text).unwrap_err(), reason, "{to:?}");
        }
    }
}

#[test]
fn requires_visible_exit_rows() {
    // The markers below use LF, so the variants start from LF text.
    let guide = GUIDE.replace("\r\n", "\n");
    let row = "| 1 | output write error |";
    for misplaced in [
        format!("<!--\n{row}\n-->"),
        format!("    {row}"),
        format!("````\n```\n{row}\n````"),
        format!("# Other\n\n{row}"),
        format!("## Other\n\n{row}"),
        format!("Other\n===\n\n{row}"),
        format!("Other\n---\n\n{row}"),
    ] {
        let changed = guide.replace(row, &misplaced);
        let error = check(&changed).unwrap_err();
        assert!(error.contains("exit row count"), "{error}");
    }
}
