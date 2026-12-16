use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("canonicalize repo root")
}

fn guide_text() -> String {
    let path = repo_root().join("docs/sarif.md");
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn run_veryn(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .current_dir(repo_root())
        .args(args)
        .output()
        .expect("spawn veryn");
    assert_eq!(
        out.status.code(),
        Some(0),
        "veryn {args:?} failed: status={:?}, stderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.stderr.is_empty(),
        "unexpected stderr for {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("utf8 stdout")
}

fn run_sarif_raw(dir: &Path, extra: &[&str]) -> String {
    let dir_str = dir.to_str().expect("utf8 dir path");
    let mut args = vec!["analyze", dir_str, "--format", "sarif"];
    args.extend_from_slice(extra);
    run_veryn(&args)
}

fn strip_html_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 4..];
        if let Some(end) = after.find("-->") {
            rest = &after[end + 3..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

/// Returns visible non-fenced lines from markdown text (ignoring HTML comments and
/// fenced code blocks whose opening fence is matched by a closing fence).
fn visible_prose_lines(markdown: &str) -> Vec<String> {
    let clean = strip_html_comments(markdown);
    let raw_lines: Vec<&str> = clean.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < raw_lines.len() {
        let trimmed = raw_lines[i].trim_start();
        if let Some((fence_char, fence_len)) = parse_fence_open(trimmed)
            && let Some(close_idx) = find_fence_close(&raw_lines, i + 1, fence_char, fence_len)
        {
            i = close_idx + 1;
            continue;
        }
        out.push(raw_lines[i].to_owned());
        i += 1;
    }
    out
}

fn parse_fence_open(trimmed: &str) -> Option<(char, usize)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    if count < 3 {
        return None;
    }
    if first == '`' && trimmed[count..].contains('`') {
        return None;
    }
    Some((first, count))
}

fn find_fence_close(
    lines: &[&str],
    start: usize,
    fence_char: char,
    min_len: usize,
) -> Option<usize> {
    for (offset, line) in lines[start..].iter().enumerate() {
        let trimmed = line.trim_start();
        let count = trimmed.chars().take_while(|&c| c == fence_char).count();
        if count >= min_len && trimmed[count..].trim().is_empty() {
            return Some(start + offset);
        }
    }
    None
}

fn section_lines(guide: &str, heading: &str) -> Result<Vec<String>, String> {
    let target = format!("## {heading}");
    let lines = visible_prose_lines(guide);
    let mut inside = false;
    let mut out = Vec::new();
    for line in lines {
        let trimmed = line.trim();
        if trimmed == target {
            inside = true;
            continue;
        }
        if inside && (trimmed.starts_with("## ") || trimmed.starts_with("# ")) {
            break;
        }
        if inside {
            out.push(line);
        }
    }
    if out.is_empty() {
        return Err(format!("missing section heading '## {heading}'"));
    }
    Ok(out)
}

fn backtick_spans(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('`') {
        let after = &rest[start + 1..];
        if let Some(end) = after.find('`') {
            out.push(after[..end].to_owned());
            rest = &after[end + 1..];
        } else {
            break;
        }
    }
    out
}

fn english_word_to_usize(word: &str) -> Option<usize> {
    match word.to_ascii_lowercase().as_str() {
        "zero" => Some(0),
        "one" => Some(1),
        "two" => Some(2),
        "three" => Some(3),
        "four" => Some(4),
        "five" => Some(5),
        "six" => Some(6),
        "seven" => Some(7),
        "eight" => Some(8),
        "nine" => Some(9),
        "ten" => Some(10),
        "eleven" => Some(11),
        "twelve" => Some(12),
        _ => word.parse::<usize>().ok(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RuleRow {
    index: usize,
    rule_id: String,
    source: String,
    kind: String,
    level: String,
}

fn parse_rule_table(guide: &str) -> Result<(Vec<RuleRow>, usize), String> {
    let lines = section_lines(guide, "Rules, kinds and levels")?;
    let mut table_lines = Vec::new();
    let mut in_table = false;
    for line in &lines {
        let trimmed = line.trim();
        if trimmed.starts_with('|') && trimmed.ends_with('|') {
            in_table = true;
            table_lines.push(trimmed.to_owned());
        } else if in_table {
            break;
        }
    }
    if table_lines.len() < 3 {
        return Err("rule table missing or has no body rows".into());
    }
    let header_cells: Vec<String> = table_lines[0]
        .trim_matches('|')
        .split('|')
        .map(|s| s.trim().to_owned())
        .collect();
    if header_cells != ["ruleIndex", "ruleId", "Source", "kind", "level"] {
        return Err(format!("unexpected rule table header: {header_cells:?}"));
    }

    let mut rows = Vec::new();
    for line in &table_lines[2..] {
        let cells: Vec<String> = line
            .trim_matches('|')
            .split('|')
            .map(|s| s.trim().to_owned())
            .collect();
        if cells.len() != 5 {
            return Err(format!("expected 5 columns in rule row: {line}"));
        }
        let index = cells[0]
            .parse::<usize>()
            .map_err(|e| format!("invalid ruleIndex {:?}: {e}", cells[0]))?;
        rows.push(RuleRow {
            index,
            rule_id: cells[1].clone(),
            source: cells[2].clone(),
            kind: cells[3].clone(),
            level: cells[4].clone(),
        });
    }

    let joined = lines.join(" ");
    let needle = "The driver always lists all ";
    let after = joined
        .split_once(needle)
        .ok_or_else(|| format!("missing sentence containing {needle:?}"))?
        .1;
    let count_word = after
        .split_whitespace()
        .next()
        .ok_or_else(|| "missing rule count word after 'lists all'".to_owned())?;
    let declared_count = english_word_to_usize(count_word)
        .ok_or_else(|| format!("unrecognized rule count word {count_word:?}"))?;

    Ok((rows, declared_count))
}

struct FixtureRun {
    name: String,
    sarif: Value,
}

fn existing_fixture_runs() -> &'static [FixtureRun] {
    static RUNS: OnceLock<Vec<FixtureRun>> = OnceLock::new();
    RUNS.get_or_init(|| {
        let root = repo_root();
        let ts_dir = root.join("fixtures/ts");
        let mut dirs: Vec<PathBuf> = fs::read_dir(&ts_dir)
            .expect("read fixtures/ts")
            .map(|e| e.unwrap().path())
            .collect();
        dirs.sort();
        let mut out = Vec::new();
        for dir in dirs {
            let name = dir.file_name().unwrap().to_str().unwrap().to_owned();
            let raw_legacy = run_sarif_raw(&dir, &[]);
            out.push(FixtureRun {
                name: format!("{name} legacy"),
                sarif: serde_json::from_str(&raw_legacy).expect("parse legacy sarif"),
            });
            let raw_project = run_sarif_raw(&dir, &["--coverage"]);
            out.push(FixtureRun {
                name: format!("{name} project"),
                sarif: serde_json::from_str(&raw_project).expect("parse project sarif"),
            });
        }
        let mixed = root.join("fixtures/universal/mixed");
        let raw_mixed = run_sarif_raw(&mixed, &[]);
        out.push(FixtureRun {
            name: "mixed".into(),
            sarif: serde_json::from_str(&raw_mixed).expect("parse mixed sarif"),
        });
        out
    })
}

fn sample_deep_raw() -> &'static str {
    static RAW: OnceLock<String> = OnceLock::new();
    RAW.get_or_init(|| {
        let dir = repo_root().join("fixtures/ts/f03_alt_branch_join");
        run_sarif_raw(&dir, &[])
    })
}

/// Rule table rows equal tool.driver.rules in order, ids, ruleIndex 0..11,
/// and row count equals the word "twelve".
fn check_rule_table(guide: &str) -> Result<(), String> {
    let (rows, declared_count) = parse_rule_table(guide)?;
    if rows.len() != declared_count {
        return Err(format!(
            "rule table row count {} does not match declared word count {}",
            rows.len(),
            declared_count
        ));
    }
    for (pos, row) in rows.iter().enumerate() {
        if row.index != pos {
            return Err(format!(
                "ruleIndex mismatch at position {pos}: row {} has ruleIndex {}",
                row.rule_id, row.index
            ));
        }
    }

    let sarif: Value =
        serde_json::from_str(sample_deep_raw()).map_err(|e| format!("parse sample SARIF: {e}"))?;
    let driver_rules = sarif["runs"][0]["tool"]["driver"]["rules"]
        .as_array()
        .ok_or_else(|| "missing runs[0].tool.driver.rules".to_owned())?;
    let actual_ids: Vec<&str> = driver_rules
        .iter()
        .map(|r| r["id"].as_str().unwrap_or(""))
        .collect();
    let guide_ids: Vec<&str> = rows.iter().map(|r| r.rule_id.as_str()).collect();
    if guide_ids != actual_ids {
        return Err(format!(
            "tool.driver.rules order/ids mismatch: guide={guide_ids:?}, actual={actual_ids:?}"
        ));
    }
    Ok(())
}

/// kind and level of each row equal the results of real runs over the
/// existing fixtures that tests/sarif.rs uses. Returns the list of unseen rule ids.
fn check_fixture_kinds_and_levels(guide: &str) -> Result<Vec<String>, String> {
    let (rows, _) = parse_rule_table(guide)?;
    let by_id: BTreeMap<&str, &RuleRow> = rows.iter().map(|r| (r.rule_id.as_str(), r)).collect();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    for run in existing_fixture_runs() {
        let results = run.sarif["runs"][0]["results"]
            .as_array()
            .ok_or_else(|| format!("missing results array in {}", run.name))?;
        for res in results {
            let rule_id = res["ruleId"]
                .as_str()
                .ok_or_else(|| format!("missing ruleId in {}", run.name))?;
            let row = by_id.get(rule_id).ok_or_else(|| {
                format!(
                    "result ruleId {rule_id:?} not in guide table ({})",
                    run.name
                )
            })?;
            let rule_index = res["ruleIndex"]
                .as_u64()
                .ok_or_else(|| format!("missing ruleIndex in {}", run.name))?
                as usize;
            if rule_index != row.index {
                return Err(format!(
                    "ruleIndex mismatch for {rule_id} in {}: guide={}, actual={rule_index}",
                    run.name, row.index
                ));
            }
            let kind = res["kind"].as_str().unwrap_or("");
            let level = res["level"].as_str().unwrap_or("");
            if kind != row.kind || level != row.level {
                return Err(format!(
                    "kind/level mismatch for {rule_id} in {}: guide=({}, {}), actual=({kind}, {level})",
                    run.name, row.kind, row.level
                ));
            }
            seen.insert(rule_id.to_owned());
        }
    }

    let unseen: Vec<String> = rows
        .iter()
        .filter(|r| !seen.contains(&r.rule_id))
        .map(|r| r.rule_id.clone())
        .collect();
    Ok(unseen)
}

/// Only rows 0 and 1 have kind pass. Every row whose kind is not fail has
/// level none, as stated by the sentence under the table.
fn check_table_invariants(guide: &str) -> Result<(), String> {
    let (rows, _) = parse_rule_table(guide)?;
    let lines = section_lines(guide, "Rules, kinds and levels")?;
    let prose = lines
        .iter()
        .filter(|l| !l.trim().starts_with('|'))
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");

    let (_, after_kind_not) = prose
        .split_once("every result whose kind is not ")
        .ok_or_else(|| "missing sentence 'every result whose kind is not ...'".to_owned())?;
    let rule_spans = backtick_spans(after_kind_not);
    if rule_spans.len() < 2 {
        return Err("missing backticked kind/level tokens in non-fail rule sentence".into());
    }
    let fail_kind = &rule_spans[0];
    let non_fail_level = &rule_spans[1];

    let (_, after_only) = prose
        .split_once("Only the ")
        .ok_or_else(|| "missing sentence 'Only the <n> proof classes are ever ...'".to_owned())?;
    let pass_count_word = after_only
        .split_whitespace()
        .next()
        .ok_or_else(|| "missing proof class count word".to_owned())?;
    let pass_count = english_word_to_usize(pass_count_word)
        .ok_or_else(|| format!("unrecognized proof class count {pass_count_word:?}"))?;
    let pass_spans = backtick_spans(after_only);
    let pass_kind = pass_spans
        .first()
        .ok_or_else(|| "missing backticked pass kind".to_owned())?;

    for row in &rows {
        let should_be_pass = row.index < pass_count;
        if (row.kind == *pass_kind) != should_be_pass {
            return Err(format!(
                "pass kind invariant violated on row {} ({}): kind={:?}, expected pass only on rows 0..{pass_count}",
                row.index, row.rule_id, row.kind
            ));
        }
        if row.kind != *fail_kind && row.level != *non_fail_level {
            return Err(format!(
                "non-fail level invariant violated on row {} ({}): kind={:?}, level={:?}, expected level={:?}",
                row.index, row.rule_id, row.kind, row.level, non_fail_level
            ));
        }
    }
    Ok(())
}

/// Checks that every JSON object in the raw serialized JSON text has keys in strictly
/// ascending lexicographical order.
fn check_raw_json_sorted_keys(raw: &str) -> Result<(), String> {
    let bytes = raw.as_bytes();
    let mut pos = 0usize;

    fn skip_ws(b: &[u8], p: &mut usize) {
        while *p < b.len() && b[*p].is_ascii_whitespace() {
            *p += 1;
        }
    }

    fn parse_string(b: &[u8], p: &mut usize) -> Result<String, String> {
        if *p >= b.len() || b[*p] != b'"' {
            return Err(format!("expected '\"' at byte {}", *p));
        }
        let start = *p;
        *p += 1;
        while *p < b.len() {
            match b[*p] {
                b'\\' => *p += 2,
                b'"' => {
                    *p += 1;
                    let slice = std::str::from_utf8(&b[start..*p])
                        .map_err(|e| format!("utf8 string: {e}"))?;
                    return serde_json::from_str::<String>(slice)
                        .map_err(|e| format!("decode json string: {e}"));
                }
                _ => *p += 1,
            }
        }
        Err("unterminated json string".into())
    }

    fn parse_value(b: &[u8], p: &mut usize) -> Result<(), String> {
        skip_ws(b, p);
        if *p >= b.len() {
            return Err("unexpected eof".into());
        }
        match b[*p] {
            b'{' => {
                *p += 1;
                skip_ws(b, p);
                if *p < b.len() && b[*p] == b'}' {
                    *p += 1;
                    return Ok(());
                }
                let mut prev_key: Option<String> = None;
                loop {
                    skip_ws(b, p);
                    let key = parse_string(b, p)?;
                    if let Some(prev) = &prev_key
                        && key <= *prev
                    {
                        return Err(format!("unsorted object keys: {prev:?} before {key:?}"));
                    }
                    prev_key = Some(key);
                    skip_ws(b, p);
                    if *p >= b.len() || b[*p] != b':' {
                        return Err(format!("expected ':' at byte {}", *p));
                    }
                    *p += 1;
                    parse_value(b, p)?;
                    skip_ws(b, p);
                    if *p < b.len() && b[*p] == b',' {
                        *p += 1;
                    } else if *p < b.len() && b[*p] == b'}' {
                        *p += 1;
                        return Ok(());
                    } else {
                        return Err(format!("expected ',' or '}}' at byte {}", *p));
                    }
                }
            }
            b'[' => {
                *p += 1;
                skip_ws(b, p);
                if *p < b.len() && b[*p] == b']' {
                    *p += 1;
                    return Ok(());
                }
                loop {
                    parse_value(b, p)?;
                    skip_ws(b, p);
                    if *p < b.len() && b[*p] == b',' {
                        *p += 1;
                    } else if *p < b.len() && b[*p] == b']' {
                        *p += 1;
                        return Ok(());
                    } else {
                        return Err(format!("expected ',' or ']' at byte {}", *p));
                    }
                }
            }
            b'"' => {
                let _ = parse_string(b, p)?;
                Ok(())
            }
            _ => {
                while *p < b.len()
                    && !matches!(b[*p], b',' | b'}' | b']' | b' ' | b'\n' | b'\r' | b'\t')
                {
                    *p += 1;
                }
                Ok(())
            }
        }
    }

    parse_value(bytes, &mut pos)?;
    Ok(())
}

fn contains_any_key(val: &Value, forbidden: &[&str]) -> Option<String> {
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                if forbidden.contains(&k.as_str()) {
                    return Some(k.clone());
                }
                if let Some(found) = contains_any_key(v, forbidden) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => arr.iter().find_map(|v| contains_any_key(v, forbidden)),
        _ => None,
    }
}

/// Envelope ($schema, version, name, 1 run, no startColumn, sorted keys,
/// no timestamps, no invocations, no originalUriBaseIds).
fn check_envelope(guide: &str) -> Result<(), String> {
    let env_text = section_lines(guide, "Envelope")?.join(" ");
    let loc_text = section_lines(guide, "Locations")?.join(" ");

    let (_, after_schema) = env_text
        .split_once("`$schema` is ")
        .ok_or_else(|| "missing `$schema` bullet in Envelope".to_owned())?;
    let schema_val = backtick_spans(after_schema)
        .into_iter()
        .next()
        .ok_or_else(|| "missing `$schema` value".to_owned())?;

    let (_, after_version) = env_text
        .split_once("`version` is ")
        .ok_or_else(|| "missing `version` in Envelope".to_owned())?;
    let version_val = backtick_spans(after_version)
        .into_iter()
        .next()
        .ok_or_else(|| "missing `version` value".to_owned())?;

    let (_, after_runs) = env_text
        .split_once("`runs` holds exactly ")
        .ok_or_else(|| "missing `runs` count in Envelope".to_owned())?;
    let run_count_word = after_runs
        .split_whitespace()
        .next()
        .ok_or_else(|| "missing run count word".to_owned())?;
    let expected_runs = english_word_to_usize(run_count_word)
        .ok_or_else(|| format!("unrecognized run count {run_count_word:?}"))?;

    let (_, after_driver) = env_text
        .split_once("`tool.driver.name` is ")
        .ok_or_else(|| "missing `tool.driver.name` in Envelope".to_owned())?;
    let driver_name = backtick_spans(after_driver)
        .into_iter()
        .next()
        .ok_or_else(|| "missing `tool.driver.name` value".to_owned())?;

    let (_, after_no_ts) = env_text
        .split_once("There are no timestamps, ")
        .ok_or_else(|| "missing no-timestamps/invocations sentence in Envelope".to_owned())?;
    let forbidden_env = backtick_spans(after_no_ts);
    if forbidden_env.len() < 2 {
        return Err("missing forbidden keys after 'There are no timestamps,'".into());
    }

    let (_, after_never_emits) = loc_text
        .split_once("veryn never emits ")
        .ok_or_else(|| "missing 'veryn never emits' sentence in Locations".to_owned())?;
    let forbidden_col = backtick_spans(after_never_emits)
        .into_iter()
        .next()
        .ok_or_else(|| "missing forbidden column key in Locations".to_owned())?;

    let raw = sample_deep_raw();
    check_raw_json_sorted_keys(raw)?;
    let sarif: Value = serde_json::from_str(raw).map_err(|e| format!("parse SARIF: {e}"))?;

    if sarif["$schema"].as_str() != Some(schema_val.as_str()) {
        return Err(format!(
            "$schema mismatch: guide={schema_val:?}, actual={:?}",
            sarif["$schema"]
        ));
    }
    if sarif["version"].as_str() != Some(version_val.as_str()) {
        return Err(format!(
            "version mismatch: guide={version_val:?}, actual={:?}",
            sarif["version"]
        ));
    }
    let runs = sarif["runs"]
        .as_array()
        .ok_or_else(|| "missing runs array".to_owned())?;
    if runs.len() != expected_runs {
        return Err(format!(
            "runs count mismatch: guide={expected_runs}, actual={}",
            runs.len()
        ));
    }
    if runs[0]["tool"]["driver"]["name"].as_str() != Some(driver_name.as_str()) {
        return Err(format!(
            "tool.driver.name mismatch: guide={driver_name:?}, actual={:?}",
            runs[0]["tool"]["driver"]["name"]
        ));
    }

    let mut forbidden: Vec<&str> = vec![
        forbidden_env[0].as_str(),
        forbidden_env[1].as_str(),
        forbidden_col.as_str(),
        "startTimeUtc",
        "endTimeUtc",
        "timeUtc",
        "timestamp",
    ];
    forbidden.sort_unstable();
    forbidden.dedup();
    if let Some(found) = contains_any_key(&sarif, &forbidden) {
        return Err(format!(
            "forbidden envelope/location key emitted: {found:?}"
        ));
    }

    // Confirm same input gives identical bytes (no timestamps).
    let dir = repo_root().join("fixtures/ts/f03_alt_branch_join");
    let raw_again = run_sarif_raw(&dir, &[]);
    if raw != raw_again {
        return Err("repeated run produced different bytes (possible timestamp)".into());
    }
    Ok(())
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "veryn-sarif-guide-{prefix}-{}-{id}-{nanos}",
            std::process::id()
        ));
        fs::create_dir(&path).expect("create temp dir");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The three URI examples ("src/a b.ts", "a:b.ts", "é.ts") are taken from
/// the guide and checked with real files of those names.
fn check_uri_examples(guide: &str) -> Result<Vec<String>, String> {
    let loc_text = section_lines(guide, "Locations")?.join(" ");
    let (_, after_example) = loc_text
        .split_once("For example ")
        .ok_or_else(|| "missing 'For example' URI examples sentence in Locations".to_owned())?;
    let spans = backtick_spans(after_example);
    if spans.len() < 6 {
        return Err(format!(
            "expected 3 (path, uri) example pairs in Locations, found {} backticked spans",
            spans.len()
        ));
    }
    let pairs: Vec<(String, String)> = (0..3)
        .map(|i| (spans[i * 2].clone(), spans[i * 2 + 1].clone()))
        .collect();

    let policy = include_str!("../../../fixtures/universal/mixed/policy.toml");
    let mut skipped_by_fs = Vec::new();

    for (rel_path, expected_uri) in &pairs {
        let tmp = TempDir::new("uri");
        fs::write(tmp.0.join("policy.toml"), policy)
            .map_err(|e| format!("write policy.toml: {e}"))?;
        let target = tmp.0.join(rel_path);
        if let Some(parent) = target.parent()
            && let Err(err) = fs::create_dir_all(parent)
        {
            skipped_by_fs.push(format!("{rel_path} ({err})"));
            continue;
        }
        let mut file = match fs::File::create_new(&target) {
            Ok(f) => f,
            Err(err) => {
                skipped_by_fs.push(format!("{rel_path} ({err})"));
                continue;
            }
        };
        file.write_all(b"publishDraft(x);\n")
            .map_err(|e| format!("write {rel_path:?}: {e}"))?;
        drop(file);

        let raw = run_sarif_raw(&tmp.0, &[]);
        let sarif: Value = serde_json::from_str(&raw).map_err(|e| format!("parse SARIF: {e}"))?;
        let uris: Vec<String> = sarif["runs"][0]["results"]
            .as_array()
            .unwrap_or(&Vec::new())
            .iter()
            .filter_map(|r| {
                r.get("locations")?
                    .get(0)?
                    .get("physicalLocation")?
                    .get("artifactLocation")?
                    .get("uri")?
                    .as_str()
                    .map(str::to_owned)
            })
            .collect();
        if !uris.iter().any(|u| u == expected_uri) {
            return Err(format!(
                "URI example mismatch for {rel_path:?}: guide expects {expected_uri:?}, actual URIs={uris:?}"
            ));
        }
    }

    Ok(skipped_by_fs)
}

/// The counters in the list for a single directory are exactly the keys of
/// runs[0].properties.veryn of such a run.
fn check_single_dir_counters(guide: &str) -> Result<(), String> {
    let lines = section_lines(guide, "Run properties")?;
    let mut bullet = String::new();
    let mut capturing = false;
    for line in &lines {
        let trimmed = line.trim();
        if trimmed.starts_with("- Single-directory deep report:") {
            capturing = true;
            bullet.push_str(trimmed);
            continue;
        }
        if capturing {
            if trimmed.starts_with("- ") || trimmed.is_empty() {
                break;
            }
            bullet.push(' ');
            bullet.push_str(trimmed);
        }
    }
    if bullet.is_empty() {
        return Err("missing '- Single-directory deep report:' bullet in Run properties".into());
    }
    let guide_counters = backtick_spans(&bullet);
    let guide_set: BTreeSet<String> = guide_counters.iter().cloned().collect();
    if guide_set.len() != guide_counters.len() {
        return Err(format!(
            "duplicate counter in guide list: {guide_counters:?}"
        ));
    }

    let sarif: Value =
        serde_json::from_str(sample_deep_raw()).map_err(|e| format!("parse sample SARIF: {e}"))?;
    let props = sarif["runs"][0]["properties"]["veryn"]
        .as_object()
        .ok_or_else(|| "missing runs[0].properties.veryn object".to_owned())?;
    let actual_set: BTreeSet<String> = props.keys().cloned().collect();

    if guide_set != actual_set {
        let missing: Vec<_> = actual_set.difference(&guide_set).cloned().collect();
        let extra: Vec<_> = guide_set.difference(&actual_set).cloned().collect();
        return Err(format!(
            "runs[0].properties.veryn counter mismatch: missing_from_guide={missing:?}, extra_in_guide={extra:?}"
        ));
    }
    for (k, v) in props {
        if v.as_u64().is_none() {
            return Err(format!("counter {k:?} is not an integer: {v:?}"));
        }
    }
    Ok(())
}

/// Rules that never occur in cold runs over the existing fixtures used by `tests/sarif.rs`;
/// for these, `check_rule_table` verifies id and order in `tool.driver.rules`.
const UNSEEN_RULES: [&str; 5] = [
    "veryn.BoundedCheckCompleted",
    "veryn.ReproducedViolation",
    "veryn.ReproducedRegression",
    "veryn.Conflict",
    "veryn.Unresolved",
];

#[test]
fn sarif_guide_matches_program() {
    let guide = guide_text();
    check_rule_table(&guide).expect("rule table");
    let unseen = check_fixture_kinds_and_levels(&guide).expect("fixture kinds and levels");
    assert_eq!(
        unseen, UNSEEN_RULES,
        "unexpected set of unseen rules across existing fixtures"
    );
    check_table_invariants(&guide).expect("table invariants");
    check_envelope(&guide).expect("envelope");
    let skipped_uris = check_uri_examples(&guide).expect("URI examples");
    check_single_dir_counters(&guide).expect("single-dir counters");

    eprintln!("sarif_guide unseen rules (id and order checked): {unseen:?}");
    if !skipped_uris.is_empty() {
        eprintln!("sarif_guide URI examples refused by filesystem: {skipped_uris:?}");
    }
}

#[test]
fn sarif_guide_controls_reject_mutations() {
    let guide = guide_text();

    // Control 1: two rows swapped (row 2 and row 3).
    let row2 = "| 2 | veryn.StaticCandidate | obligation | fail | warning |";
    let row3 = "| 3 | veryn.ReproducedViolation | obligation | fail | warning |";
    let swapped = guide
        .replacen(row2, "__ROW2__", 1)
        .replacen(row3, row2, 1)
        .replacen("__ROW2__", row3, 1);
    assert_ne!(swapped, guide);
    let err = check_rule_table(&swapped).expect_err("swapped rows must fail");
    assert!(
        err.contains("ruleIndex mismatch"),
        "expected ruleIndex mismatch error, got: {err}"
    );

    // Also test swapping only the ruleIds (keeping indices 2 and 3) to catch order mismatch.
    let swapped_ids = guide
        .replacen("veryn.StaticCandidate", "__ID2__", 1)
        .replacen("veryn.ReproducedViolation", "veryn.StaticCandidate", 1)
        .replacen("__ID2__", "veryn.ReproducedViolation", 1);
    let err_ids = check_rule_table(&swapped_ids).expect_err("swapped ruleIds must fail");
    assert!(
        err_ids.contains("tool.driver.rules order/ids mismatch"),
        "expected order/ids mismatch error, got: {err_ids}"
    );

    // Control 2: pass written into the row of veryn.Unknown.
    let unknown_row = "| 5 | veryn.Unknown | obligation `Unknown(causes)`, or a syntax-only sink in an unsupported language | open | none |";
    let unknown_pass_row = "| 5 | veryn.Unknown | obligation `Unknown(causes)`, or a syntax-only sink in an unsupported language | pass | none |";
    let unknown_pass = guide.replacen(unknown_row, unknown_pass_row, 1);
    assert_ne!(unknown_pass, guide);
    let err = check_table_invariants(&unknown_pass).expect_err("veryn.Unknown=pass must fail");
    assert!(
        err.contains("pass kind invariant violated") && err.contains("veryn.Unknown"),
        "expected pass invariant error for veryn.Unknown, got: {err}"
    );
    let err_run = check_fixture_kinds_and_levels(&unknown_pass)
        .expect_err("veryn.Unknown=pass must also fail real fixture check");
    assert!(
        err_run.contains("kind/level mismatch") && err_run.contains("veryn.Unknown"),
        "expected kind/level mismatch for veryn.Unknown, got: {err_run}"
    );

    // Control 3: level warning in the row of veryn.Conflict.
    let conflict_row = "| 6 | veryn.Conflict | obligation | review | none |";
    let conflict_warn_row = "| 6 | veryn.Conflict | obligation | review | warning |";
    let conflict_warn = guide.replacen(conflict_row, conflict_warn_row, 1);
    assert_ne!(conflict_warn, guide);
    let err = check_table_invariants(&conflict_warn).expect_err("veryn.Conflict=warning must fail");
    assert!(
        err.contains("non-fail level invariant violated") && err.contains("veryn.Conflict"),
        "expected non-fail level error for veryn.Conflict, got: {err}"
    );

    // Control 4: a counter removed from the single-directory list.
    let removed_counter = guide.replacen(" and\n  `obligations`.", ".", 1);
    assert_ne!(removed_counter, guide);
    let err = check_single_dir_counters(&removed_counter).expect_err("removed counter must fail");
    assert!(
        err.contains("runs[0].properties.veryn counter mismatch") && err.contains("obligations"),
        "expected missing obligations counter error, got: {err}"
    );

    // Control 5: one %XX changed in the URI examples.
    let bad_uri = guide.replacen("src/a%20b.ts", "src/a%21b.ts", 1);
    assert_ne!(bad_uri, guide);
    let err = check_uri_examples(&bad_uri).expect_err("changed %XX must fail");
    assert!(
        err.contains("URI example mismatch") && err.contains("src/a%21b.ts"),
        "expected URI example mismatch for src/a%21b.ts, got: {err}"
    );
}
