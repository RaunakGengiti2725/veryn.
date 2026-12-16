#[path = "support/guide.rs"]
mod guide;

use guide::{backticks, copy_dir, indent, paragraphs, without_comments};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

const GUIDE: &str = include_str!("../../../docs/review.md");

struct IntroContent {
    paragraphs: Vec<String>,
    bullets: Vec<String>,
    sh_blocks: Vec<Vec<String>>,
}

/// Reads the opening section below the first H1 heading up to the next H1 or H2
/// heading (including Setext === or --- underlines), using the same visibility
/// rules as `paragraphs`.
fn intro_section(guide: &str) -> IntroContent {
    let mut found_paragraphs = Vec::new();
    let mut found_bullets = Vec::new();
    let mut found_sh = Vec::new();
    let mut started = false;
    let mut inside = false;
    let mut fence: Option<(char, usize, bool, Vec<String>)> = None;
    let mut comment = false;
    let mut open = String::new();
    let mut open_bullet = String::new();

    let flush_bullet = |buf: &mut String, out: &mut Vec<String>| {
        let item = std::mem::take(buf);
        if !item.is_empty() {
            out.push(without_comments(&item));
        }
    };

    for line in guide.lines().chain([""]) {
        let text = line.trim();
        let block = indent(line) < 4;
        if let Some((mark, length, is_sh, mut lines)) = fence.take() {
            if block && text.len() >= length && text.chars().all(|c| c == mark) {
                if inside && is_sh {
                    found_sh.push(lines);
                }
            } else {
                if inside && is_sh {
                    lines.push(line.to_owned());
                }
                fence = Some((mark, length, is_sh, lines));
            }
            continue;
        }
        if comment {
            comment = !text.contains("-->");
            continue;
        }
        if !block && open.is_empty() && open_bullet.is_empty() {
            continue;
        }

        let run = |mark: char| text.chars().take_while(|c| *c == mark).count();
        let opened = if !block {
            None
        } else if run('~') >= 3 {
            let info = text[run('~')..].trim();
            Some(('~', run('~'), info == "sh", Vec::new()))
        } else if run('`') >= 3 && !text[run('`')..].contains('`') {
            let info = text[run('`')..].trim();
            Some(('`', run('`'), info == "sh", Vec::new()))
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

        if inside
            && block
            && open.is_empty()
            && opened.is_none()
            && !hidden
            && !hashes
            && text.starts_with("- ")
        {
            flush_bullet(&mut open_bullet, &mut found_bullets);
            open_bullet.push_str(text);
            continue;
        }
        if inside
            && !open_bullet.is_empty()
            && !(text.is_empty() || opened.is_some() || hidden || hashes || underline)
        {
            open_bullet.push(' ');
            open_bullet.push_str(text);
            continue;
        }

        if !(text.is_empty() || opened.is_some() || hidden || hashes || underline) {
            if !open.is_empty() {
                open.push(' ');
            }
            open.push_str(text);
            continue;
        }

        let paragraph = std::mem::take(&mut open);
        let was_inside = inside;
        if was_inside {
            flush_bullet(&mut open_bullet, &mut found_bullets);
        } else {
            open_bullet.clear();
        }
        if hashes && run('#') <= 2 {
            if !started && run('#') == 1 {
                started = true;
                inside = true;
            } else {
                inside = false;
            }
        } else if underline {
            if !started && run('=') > 0 {
                started = true;
                inside = true;
            } else {
                inside = false;
            }
        }
        if was_inside && !underline && !paragraph.is_empty() {
            found_paragraphs.push(without_comments(&paragraph));
        }
        fence = opened;
        comment = hidden && !text.contains("-->");
    }

    IntroContent {
        paragraphs: found_paragraphs,
        bullets: found_bullets,
        sh_blocks: found_sh,
    }
}

fn parse_u64_after(text: &str, needle: &str) -> Option<u64> {
    let (_, tail) = text.split_once(needle)?;
    let digits: String = tail
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == ',')
        .filter(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse().ok()
    }
}

/// The Markdown budget in the source. The runs leave room for a slightly
/// different number, this comparison does not.
fn check_source_budget(budget: usize) -> Result<(), String> {
    let source = include_str!("../src/review.rs")
        .split_once("const LIMIT: usize = ")
        .and_then(|(_, rest)| rest.split_once(';'))
        .map(|(number, _)| number.replace('_', ""))
        .ok_or_else(|| "missing LIMIT in src/review.rs".to_owned())?;
    if source != budget.to_string() {
        return Err(format!("Markdown budget: source {source}, guide {budget}"));
    }
    Ok(())
}

fn fresh_temp_dir(label: &str) -> PathBuf {
    static ID: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "review-guide-{label}-{}-{}",
        std::process::id(),
        ID.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn run_veryn(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_veryn"))
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap()
}

fn make_real_diff(dir: &Path) -> (PathBuf, Value) {
    let fixtures = repo_root().join("fixtures/ts");
    copy_dir(&fixtures.join("f03_alt_branch_join"), &dir.join("base"));
    copy_dir(&fixtures.join("f03_twin"), &dir.join("head"));
    let out = run_veryn(dir, &["diff", "base", "head", "--format", "json"]);
    assert_eq!(out.status.code(), Some(3), "expected diff exit 3: {out:?}");
    let diff_path = dir.join("diff.json");
    fs::write(&diff_path, &out.stdout).unwrap();
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    (diff_path, doc)
}

fn check_sh_commands(guide: &str) -> Result<(), String> {
    let intro = intro_section(guide);
    let block = intro
        .sh_blocks
        .first()
        .ok_or_else(|| "missing sh code block in intro section".to_owned())?;
    let lines: Vec<&str> = block
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if lines.len() != 3 {
        return Err(format!(
            "expected 3 commands in sh block, got {}",
            lines.len()
        ));
    }

    let exit_para = intro
        .paragraphs
        .iter()
        .find(|p| p.contains("The first command can exit "))
        .ok_or_else(|| "missing exit paragraph in intro section".to_owned())?;
    let first_exit = parse_u64_after(exit_para, "The first command can exit ")
        .ok_or_else(|| "missing first command exit code in guide".to_owned())?
        as i32;
    let review_exit = parse_u64_after(exit_para, "The review command exits ")
        .ok_or_else(|| "missing review exit code in guide".to_owned())?
        as i32;

    let dir = fresh_temp_dir("sh");
    let fixtures = repo_root().join("fixtures/ts");
    copy_dir(&fixtures.join("f03_alt_branch_join"), &dir.join("base"));
    copy_dir(&fixtures.join("f03_twin"), &dir.join("head"));

    for (idx, line) in lines.iter().enumerate() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.first().copied() != Some("veryn") {
            return Err(format!(
                "command {} does not start with veryn: {line}",
                idx + 1
            ));
        }
        let (args, redirect) = if let Some(pos) = tokens.iter().position(|t| *t == ">") {
            let target = tokens
                .get(pos + 1)
                .ok_or_else(|| format!("missing redirect target in command: {line}"))?;
            (&tokens[1..pos], Some(*target))
        } else {
            (&tokens[1..], None)
        };
        let out = run_veryn(&dir, args);
        let code = out.status.code().unwrap_or(-1);
        let expected = if idx == 0 { first_exit } else { review_exit };
        if code != expected {
            return Err(format!(
                "command {} ({line}) exited {code}, guide says {expected}",
                idx + 1
            ));
        }
        if let Some(target) = redirect {
            fs::write(dir.join(target), &out.stdout).unwrap();
            let _: Value = serde_json::from_slice(&out.stdout)
                .map_err(|e| format!("command 1 output is not valid JSON: {e}"))?;
        } else if idx == 1 {
            if out.stdout.is_empty() {
                return Err("command 2 produced empty Markdown output".to_owned());
            }
        } else {
            let _: Value = serde_json::from_slice(&out.stdout)
                .map_err(|e| format!("command 3 output is not valid JSON: {e}"))?;
        }
    }
    Ok(())
}

fn check_exit_codes_and_budget(guide: &str) -> Result<(), String> {
    let intro = intro_section(guide);
    let exit_para = intro
        .paragraphs
        .iter()
        .find(|p| p.contains("for usage errors"))
        .ok_or_else(|| "missing exit-code paragraph in intro section".to_owned())?;

    let usage_code = parse_u64_after(exit_para, "It exits ")
        .ok_or_else(|| "missing usage exit code in guide".to_owned())? as i32;
    let input_code = parse_u64_after(exit_para, "for usage errors and ")
        .ok_or_else(|| "missing input error exit code in guide".to_owned())?
        as i32;
    let budget = parse_u64_after(exit_para, "exceeds the ")
        .ok_or_else(|| "missing Markdown budget number in guide".to_owned())?
        as usize;

    let codes = backticks(exit_para);
    for field in ["attention", "policy_attention", "policy_changed"] {
        if !codes.contains(&field) {
            return Err(format!("exit paragraph missing `{field}`"));
        }
    }

    // The runs below check that standard output is empty for both codes.
    if !exit_para.contains("Both errors leave standard output empty.") {
        return Err("missing rule: both errors leave standard output empty".to_owned());
    }

    let dir = fresh_temp_dir("exits");
    let (_, base_doc) = make_real_diff(&dir);

    let expect_error = |label: &str, out: Output, expected: i32| -> Result<(), String> {
        let code = out.status.code().unwrap_or(-1);
        if code != expected {
            return Err(format!("{label}: exited {code}, guide says {expected}"));
        }
        if !out.stdout.is_empty() {
            return Err(format!("{label}: stdout was not empty"));
        }
        Ok(())
    };

    // 1. Usage error
    expect_error("usage error", run_veryn(&dir, &["review"]), usage_code)?;

    // 2. Unreadable input
    let missing = dir.join("does-not-exist.json");
    expect_error(
        "unreadable input",
        run_veryn(&dir, &["review", "--for-agent", missing.to_str().unwrap()]),
        input_code,
    )?;

    // 3. Invalid JSON
    let bad_json = dir.join("bad.json");
    fs::write(&bad_json, "{not valid json").unwrap();
    expect_error(
        "invalid JSON",
        run_veryn(&dir, &["review", "--for-agent", bad_json.to_str().unwrap()]),
        input_code,
    )?;

    // 4. attention disagrees with entries
    let mut bad_attention = base_doc.clone();
    let cur = bad_attention["attention"].as_u64().unwrap();
    bad_attention["attention"] = json!(cur + 1);
    let bad_attention_path = dir.join("bad-attention.json");
    fs::write(&bad_attention_path, bad_attention.to_string()).unwrap();
    expect_error(
        "attention mismatch",
        run_veryn(
            &dir,
            &[
                "review",
                "--for-agent",
                bad_attention_path.to_str().unwrap(),
            ],
        ),
        input_code,
    )?;

    // 5. policy_attention differs from policy_changed
    let mut bad_policy = base_doc.clone();
    let pc = bad_policy["policy_changed"].as_bool().unwrap();
    bad_policy["policy_attention"] = json!(!pc);
    let bad_policy_path = dir.join("bad-policy.json");
    fs::write(&bad_policy_path, bad_policy.to_string()).unwrap();
    expect_error(
        "policy_attention mismatch",
        run_veryn(
            &dir,
            &["review", "--for-agent", bad_policy_path.to_str().unwrap()],
        ),
        input_code,
    )?;

    // 6. Comparison text over the Markdown budget (and just inside the budget)
    let mut over_budget = base_doc.clone();
    over_budget["comparison"] = json!("x".repeat(budget + 1));
    let over_path = dir.join("over-budget.json");
    fs::write(&over_path, over_budget.to_string()).unwrap();
    expect_error(
        "Markdown budget exceeded",
        run_veryn(
            &dir,
            &["review", "--for-agent", over_path.to_str().unwrap()],
        ),
        input_code,
    )?;

    let mut under_budget = base_doc;
    under_budget["comparison"] = json!("x".repeat(budget.saturating_sub(1_500)));
    let under_path = dir.join("under-budget.json");
    fs::write(&under_path, under_budget.to_string()).unwrap();
    let under_out = run_veryn(
        &dir,
        &["review", "--for-agent", under_path.to_str().unwrap()],
    );
    if under_out.status.code() != Some(0) {
        return Err(format!(
            "Markdown budget check: comparison of {} bytes failed with {:?}",
            budget.saturating_sub(1_500),
            under_out.status.code()
        ));
    }
    if under_out.stdout.len() > budget {
        return Err(format!(
            "Markdown output length {} exceeded guide budget {}",
            under_out.stdout.len(),
            budget
        ));
    }

    check_source_budget(budget)
}

fn check_json_contract(guide: &str) -> Result<(), String> {
    let intro = intro_section(guide);
    let json_para = intro
        .paragraphs
        .iter()
        .find(|p| p.contains("JSON uses `"))
        .ok_or_else(|| "missing JSON description paragraph in intro section".to_owned())?;

    let schema_name = json_para
        .split_once("JSON uses `")
        .and_then(|(_, rest)| rest.split_once('`'))
        .map(|(s, _)| s)
        .ok_or_else(|| "missing schema name in JSON paragraph".to_owned())?;

    let precede_sentence = json_para
        .split_once("The ")
        .and_then(|(_, rest)| rest.split_once("precede `data`"))
        .map(|(s, _)| s)
        .ok_or_else(|| "missing top-level field ordering sentence".to_owned())?;
    let before_data = backticks(precede_sentence);
    if before_data.is_empty() {
        return Err("no top-level fields named before `data`".to_owned());
    }

    let comparison_key = json_para
        .split_once("Inside `data`, `")
        .and_then(|(_, rest)| rest.split_once('`'))
        .map(|(s, _)| s)
        .ok_or_else(|| "missing `comparison` field name inside `data`".to_owned())?;

    let list_sentence = json_para
        .split_once("Each list has ")
        .map(|(_, rest)| rest)
        .ok_or_else(|| "missing list fields sentence".to_owned())?;
    let list_keys: BTreeSet<String> = backticks(list_sentence)
        .into_iter()
        .map(str::to_owned)
        .collect();
    if list_keys.len() != 2 {
        return Err(format!(
            "expected 2 list keys (entries, omitted), found {list_keys:?}"
        ));
    }

    let mut guide_lists = BTreeSet::new();
    for bullet in &intro.bullets {
        if let Some(first) = backticks(bullet).first() {
            guide_lists.insert((*first).to_owned());
        }
    }

    for section in ["Behavior delta", "Risky slices", "Fix recipes"] {
        let paras = paragraphs(guide, section);
        let mut found_in_section = false;
        for p in &paras {
            for token in backticks(p) {
                if let Some(name) = token.strip_prefix("data.") {
                    guide_lists.insert(name.to_owned());
                    found_in_section = true;
                }
            }
        }
        if !found_in_section {
            return Err(format!(
                "missing `data.<list>` reference in section `{section}`"
            ));
        }
    }

    let dir = fresh_temp_dir("json");
    let (diff_path, _) = make_real_diff(&dir);
    let out = run_veryn(
        &dir,
        &[
            "review",
            "--for-agent",
            diff_path.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    if !out.status.success() {
        return Err(format!("review --format json failed: {out:?}"));
    }
    let raw = String::from_utf8(out.stdout).unwrap();
    let doc: Value = serde_json::from_str(&raw).unwrap();

    if doc["schema"].as_str() != Some(schema_name) {
        return Err(format!(
            "schema mismatch: program={:?}, guide={schema_name:?}",
            doc["schema"]
        ));
    }

    let data_pos = raw
        .find("\"data\":")
        .ok_or_else(|| "missing `data` key in program JSON".to_owned())?;
    for field in &before_data {
        let needle = format!("\"{field}\":");
        let pos = raw.find(&needle).ok_or_else(|| {
            format!("top-level field `{field}` from guide missing in program JSON")
        })?;
        if pos >= data_pos {
            return Err(format!(
                "top-level field `{field}` does not precede `data` in program JSON"
            ));
        }
    }

    let mut guide_top: BTreeSet<&str> = before_data.iter().copied().collect();
    if guide_top.len() != before_data.len() || !guide_top.insert("data") {
        return Err(format!("top-level field named twice: {before_data:?}"));
    }
    let unnamed: Vec<_> = doc
        .as_object()
        .unwrap()
        .keys()
        .filter(|key| !guide_top.contains(key.as_str()))
        .collect();
    if !unnamed.is_empty() {
        return Err(format!("top-level fields in program only={unnamed:?}"));
    }

    let data_obj = doc["data"]
        .as_object()
        .ok_or_else(|| "program `data` is not an object".to_owned())?;
    let program_data_keys: BTreeSet<String> = data_obj.keys().cloned().collect();
    let mut guide_data_keys = guide_lists.clone();
    guide_data_keys.insert(comparison_key.to_owned());

    let missing_in_program: Vec<_> = guide_data_keys
        .difference(&program_data_keys)
        .cloned()
        .collect();
    let missing_in_guide: Vec<_> = program_data_keys
        .difference(&guide_data_keys)
        .cloned()
        .collect();
    if !missing_in_program.is_empty() || !missing_in_guide.is_empty() {
        return Err(format!(
            "data keys mismatch: in guide only={missing_in_program:?}, in program only={missing_in_guide:?}"
        ));
    }

    for list_name in &guide_lists {
        let obj = data_obj[list_name]
            .as_object()
            .ok_or_else(|| format!("data.{list_name} is not an object"))?;
        let actual_keys: BTreeSet<String> = obj.keys().cloned().collect();
        if actual_keys != list_keys {
            return Err(format!(
                "list keys mismatch for data.{list_name}: program={actual_keys:?}, guide={list_keys:?}"
            ));
        }
    }

    Ok(())
}

fn check_max_entries(guide: &str) -> Result<(), String> {
    let intro = intro_section(guide);
    let para = intro
        .paragraphs
        .iter()
        .find(|p| p.contains("`--max-entries`"))
        .ok_or_else(|| "missing `--max-entries` paragraph in intro section".to_owned())?;
    let default_limit = parse_u64_after(para, "(default ")
        .ok_or_else(|| "missing default --max-entries number in guide".to_owned())?
        as usize;
    let budget = parse_u64_after(para, "Markdown also stops at whole lines within ")
        .ok_or_else(|| "missing whole-line budget in guide".to_owned())? as usize;
    // The run with 0 below checks this rule.
    if !para.contains("Use zero for counts only.") {
        return Err("missing rule: use zero for counts only".to_owned());
    }
    if !para.contains("Counts always cover the full comparison.") {
        return Err("missing rule: counts always cover the full comparison".to_owned());
    }

    let dir = fresh_temp_dir("max");
    let (_, mut doc) = make_real_diff(&dir);
    let template = doc["entries"][0].clone();
    let total = default_limit + 5;
    let mut entries = Vec::with_capacity(total);
    for i in 0..total {
        let mut item = template.clone();
        item["id"] = json!(format!("obl-{i:03}"));
        entries.push(item);
    }
    doc["entries"] = Value::Array(entries);
    doc["attention"] = json!(total as u64);
    let big_path = dir.join("big.json");
    fs::write(&big_path, doc.to_string()).unwrap();

    // Default --max-entries (omitted flag)
    let out_default = run_veryn(
        &dir,
        &[
            "review",
            "--for-agent",
            big_path.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    if !out_default.status.success() {
        return Err(format!(
            "review default --max-entries failed: {out_default:?}"
        ));
    }
    let j_default: Value = serde_json::from_slice(&out_default.stdout).unwrap();
    let shown = j_default["data"]["needs_attention"]["entries"]
        .as_array()
        .unwrap()
        .len();
    let omitted = j_default["data"]["needs_attention"]["omitted"]
        .as_u64()
        .unwrap() as usize;
    if shown != default_limit || omitted != 5 {
        return Err(format!(
            "default --max-entries mismatch: program shown={shown} omitted={omitted}, guide default={default_limit}"
        ));
    }
    if j_default["attention"].as_u64() != Some(total as u64)
        || j_default["counts"]["lost"].as_u64() != Some(total as u64)
    {
        return Err("default --max-entries did not keep full counts".to_owned());
    }

    // --max-entries 0 gives counts only and counts stay complete
    let out_zero = run_veryn(
        &dir,
        &[
            "review",
            "--for-agent",
            big_path.to_str().unwrap(),
            "--format",
            "json",
            "--max-entries",
            "0",
        ],
    );
    if !out_zero.status.success() {
        return Err(format!("review --max-entries 0 failed: {out_zero:?}"));
    }
    let j_zero: Value = serde_json::from_slice(&out_zero.stdout).unwrap();
    for list in [
        "needs_attention",
        "gained",
        "open_unknowns",
        "reading_order",
        "behavior_delta",
        "risky_slices",
        "fix_recipes",
    ] {
        let len = j_zero["data"][list]["entries"].as_array().unwrap().len();
        if len != 0 {
            return Err(format!("--max-entries 0 left {len} entries in data.{list}"));
        }
    }
    if j_zero["data"]["needs_attention"]["omitted"].as_u64() != Some(total as u64)
        || j_zero["attention"].as_u64() != Some(total as u64)
        || j_zero["counts"]["lost"].as_u64() != Some(total as u64)
    {
        return Err("--max-entries 0 did not preserve complete counts".to_owned());
    }

    // Markdown with more entries than fit: no line is cut, and the next entry
    // would not have fitted.
    let many = 300;
    doc["entries"] = (0..many)
        .map(|i| {
            let mut item = template.clone();
            item["id"] = json!(format!("obl-{i:03}"));
            item
        })
        .collect();
    doc["attention"] = json!(many);
    fs::write(&big_path, doc.to_string()).unwrap();
    let path = big_path.to_str().unwrap();
    let out = run_veryn(
        &dir,
        &["review", "--for-agent", path, "--max-entries", "300"],
    );
    let text = String::from_utf8(out.stdout).unwrap();
    let rows: Vec<_> = text.lines().filter(|l| l.starts_with("- `obl-")).collect();
    let first = rows.first().ok_or("no entry in the Markdown brief")?;
    if rows.len() >= many
        || rows
            .iter()
            .enumerate()
            .any(|(i, row)| *row != first.replace("obl-000", &format!("obl-{i:03}")))
        || !text.contains(&format!("\n- {} omitted\n", many - rows.len()))
    {
        return Err(format!(
            "Markdown brief not cut at a whole line: {}",
            rows.len()
        ));
    }
    if text.len() > budget || budget - text.len() > first.len() + 1024 {
        return Err(format!(
            "whole-line budget: guide {budget}, output {}",
            text.len()
        ));
    }
    check_source_budget(budget)
}

fn check_list_rules(guide: &str) -> Result<(), String> {
    let intro_sec = intro_section(guide);
    let intro = intro_sec.paragraphs.join(" ");
    let intro_bullets = intro_sec.bullets.join(" ");
    let slices = paragraphs(guide, "Risky slices").join(" ");
    let recipes = paragraphs(guide, "Fix recipes").join(" ");
    let delta = paragraphs(guide, "Behavior delta").join(" ");
    for (section, rule) in [
        (
            &intro,
            "It runs no analysis, calls no model and makes no network requests.",
        ),
        (&intro, "`--max-entries` limits each list separately"),
        (&intro_bullets, "Removed entries use the base location."),
        (&intro, "The first three lists follow input order."),
        (&slices, "with (no slice) last."),
        (&slices, "A malformed `slice` value rejects the input."),
        (
            &slices,
            "uses the head side when there is one, otherwise the base side, and never takes a slice root from the other side.",
        ),
        (
            &recipes,
            "Only entries under **Needs attention** get a recipe.",
        ),
        (&delta, "It leaves out unchanged entries."),
        (&delta, "with missing resources last."),
    ] {
        if !section.contains(rule) {
            return Err(format!("missing rule: {rule}"));
        }
    }
    Ok(())
}

fn check_fix_recipes(guide: &str) -> Result<(), String> {
    let paras = paragraphs(guide, "Fix recipes");
    if paras.is_empty() {
        return Err("missing Fix recipes section".to_owned());
    }
    let joined = paras.join(" ");
    let none_kind = joined
        .split_once("An Unknown head gets `")
        .and_then(|(_, rest)| rest.split_once('`'))
        .map(|(s, _)| s)
        .ok_or_else(|| "missing Unknown head recipe value in Fix recipes section".to_owned())?;
    let other_kind = joined
        .split_once("An absent head or any other head state also gets `")
        .and_then(|(_, rest)| rest.split_once('`'))
        .map(|(s, _)| s)
        .ok_or_else(|| "missing absent head recipe value in Fix recipes section".to_owned())?;
    if !joined.contains("`data.fix_recipes`") || !joined.contains("`data.needs_attention`") {
        return Err(
            "Fix recipes section missing `data.fix_recipes` or `data.needs_attention`".to_owned(),
        );
    }

    let dir = fresh_temp_dir("recipes");
    let (_, mut doc) = make_real_diff(&dir);
    let mut lost_static = doc["entries"][0].clone();

    let mut new_unknown = lost_static.clone();
    new_unknown["id"] = json!("obl-unknown");
    new_unknown["class"] = json!("new_unknown");
    new_unknown["head"]["state"] = json!("Unknown");
    new_unknown["head"]["causes"] = json!(["DynamicCall"]);
    new_unknown["head"]["missing"] = json!([]);

    let mut removed = lost_static.clone();
    removed["id"] = json!("obl-removed");
    removed["class"] = json!("removed");
    removed["head"] = Value::Null;

    let mut bounded = lost_static.clone();
    bounded["id"] = json!("obl-bounded");
    bounded["head"]["state"] = json!("BoundedCheckCompleted");

    // Equal attention counts make the order of the roots observable. A head
    // with no root must not inherit the base root, unlike a removed entry.
    let root = |name: &str| json!({"repo_path":"app.ts","qualified_symbol":name,"disambiguator":0});
    lost_static["base"]["slice"] = root("old");
    lost_static["head"]["slice"] = root("current");
    new_unknown["base"]["slice"] = root("unused");
    new_unknown["head"]["slice"] = Value::Null;
    removed["base"]["slice"] = root("removed");
    bounded["head"]["slice"] = root("bounded");

    let mut unchanged = lost_static.clone();
    unchanged["id"] = json!("same");
    unchanged["class"] = json!("unchanged");
    unchanged["head"] = unchanged["base"].clone();
    unchanged["attention"] = json!(false);
    let mut entries = vec![
        lost_static.clone(),
        new_unknown,
        removed,
        bounded,
        unchanged,
    ];
    for i in 0..4 {
        let mut gained = lost_static.clone();
        gained["id"] = json!(format!("gain-{i}"));
        gained["class"] = json!("gained");
        gained["attention"] = json!(false);
        gained["base"] = lost_static["head"].clone();
        gained["head"] = lost_static["base"].clone();
        entries.push(gained);
    }
    doc["entries"] = Value::Array(entries);
    doc["attention"] = json!(4);
    let path = dir.join("recipes.json");
    fs::write(&path, doc.to_string()).unwrap();

    // Full run
    let out = run_veryn(
        &dir,
        &[
            "review",
            "--for-agent",
            path.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    if !out.status.success() {
        return Err(format!("review recipes run failed: {out:?}"));
    }
    let j: Value = serde_json::from_slice(&out.stdout).unwrap();
    let needs = j["data"]["needs_attention"]["entries"].as_array().unwrap();
    let recipes = j["data"]["fix_recipes"]["entries"].as_array().unwrap();
    let slices = j["data"]["risky_slices"]["entries"].as_array().unwrap();
    let expected = [
        root("bounded"),
        root("current"),
        root("removed"),
        Value::Null,
    ];
    if slices.len() != expected.len()
        || slices
            .iter()
            .zip(expected)
            .any(|(group, root)| group["attention"] != 1 || group.get("slice") != Some(&root))
    {
        return Err(format!("wrong slice side or tie order: {slices:?}"));
    }
    let groups = j["data"]["behavior_delta"]["entries"].as_array().unwrap();
    if j["counts"]["unchanged"] != 1
        || groups.len() != 1
        || groups[0]["total"] != 8
        || groups[0]["counts"]["unchanged"] != 0
    {
        return Err("behavior delta must exclude the unchanged entry".into());
    }
    if needs.len() != 4
        || j["data"]["gained"]["entries"].as_array().unwrap().len() != 4
        || recipes
            .iter()
            .any(|r| r["id"].as_str().unwrap().starts_with("gain-"))
    {
        return Err("only attention entries get recipes".into());
    }
    if needs.len() != recipes.len()
        || j["data"]["fix_recipes"]["omitted"] != j["data"]["needs_attention"]["omitted"]
    {
        return Err("fix_recipes count or omitted does not match needs_attention".to_owned());
    }
    for (n, r) in needs.iter().zip(recipes.iter()) {
        if n["id"] != r["id"] {
            return Err("fix_recipes does not match needs_attention by position".to_owned());
        }
    }
    if recipes[0]["kind"].as_str() == Some(none_kind) {
        return Err("StaticCandidate head unexpectedly got none recipe".to_owned());
    }
    if recipes[1]["kind"].as_str() != Some(none_kind) {
        return Err(format!(
            "Unknown head recipe kind {:?}, guide says {none_kind:?}",
            recipes[1]["kind"]
        ));
    }
    for (index, label) in [(2, "absent head"), (3, "other head state")] {
        if recipes[index]["kind"].as_str() != Some(other_kind) {
            return Err(format!(
                "{label} recipe kind {:?}, guide says {other_kind:?}",
                recipes[index]["kind"]
            ));
        }
    }

    // Verify malformed slice rejection, missing resources last, removed base location,
    // and input order preserved in needs_attention.
    let mut bad_slice = doc.clone();
    bad_slice["entries"][0]["head"]["slice"] = json!("not-an-object");
    let bad_slice_path = dir.join("bad_slice.json");
    fs::write(&bad_slice_path, bad_slice.to_string()).unwrap();
    let bad_out = run_veryn(
        &dir,
        &[
            "review",
            "--for-agent",
            bad_slice_path.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    if bad_out.status.code() != Some(65) || !bad_out.stdout.is_empty() {
        return Err(format!(
            "malformed slice should exit 65 with empty stdout, got {:?} stdout={}",
            bad_out.status.code(),
            bad_out.stdout.len()
        ));
    }

    let mut order_doc = doc.clone();
    let template = doc["entries"][0].clone();
    let mut e_z = template.clone();
    e_z["id"] = json!("obl-z");
    e_z["class"] = json!("lost");
    e_z["attention"] = json!(true);
    e_z["requirement"] =
        json!({"pred": "Allowed", "principal": "user", "action": "update", "resource": null});
    e_z["base"]["requirement"] = e_z["requirement"].clone();
    e_z["head"]["requirement"] = e_z["requirement"].clone();

    let mut e_a = template.clone();
    e_a["id"] = json!("obl-a");
    e_a["class"] = json!("lost");
    e_a["attention"] = json!(true);
    e_a["requirement"] = json!({"pred": "Allowed", "principal": "user", "action": "update", "resource": "workspaces"});
    e_a["base"]["requirement"] = e_a["requirement"].clone();
    e_a["head"]["requirement"] = e_a["requirement"].clone();

    let mut e_rem = template.clone();
    e_rem["id"] = json!("obl-m");
    e_rem["class"] = json!("removed");
    e_rem["attention"] = json!(true);
    e_rem["head"] = Value::Null;
    e_rem["base"]["at"] = json!("src/base_only.ts:9:9");

    order_doc["entries"] = json!([e_z, e_a, e_rem]);
    order_doc["attention"] = json!(3);
    let order_path = dir.join("order.json");
    fs::write(&order_path, order_doc.to_string()).unwrap();
    let order_out = run_veryn(
        &dir,
        &[
            "review",
            "--for-agent",
            order_path.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    if !order_out.status.success() {
        return Err(format!("review order check failed: {order_out:?}"));
    }
    let oj: Value = serde_json::from_slice(&order_out.stdout).unwrap();
    let ids: Vec<_> = oj["data"]["needs_attention"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_str().unwrap())
        .collect();
    if ids != ["obl-z", "obl-a", "obl-m"] {
        return Err(format!(
            "needs_attention did not follow input order: {ids:?}"
        ));
    }
    let files: Vec<_> = oj["data"]["reading_order"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["path"].as_str().unwrap())
        .collect();
    if !files.contains(&"src/base_only.ts") {
        return Err(format!(
            "reading_order did not use base location for removed entry: {files:?}"
        ));
    }
    let deltas = oj["data"]["behavior_delta"]["entries"].as_array().unwrap();
    let ws_pos = deltas
        .iter()
        .position(|g| g["action"] == "update" && g["resource"] == "workspaces");
    let null_pos = deltas
        .iter()
        .position(|g| g["action"] == "update" && g["resource"].is_null());
    match (ws_pos, null_pos) {
        (Some(w), Some(n)) if w < n => {}
        _ => {
            return Err(format!(
                "behavior_delta did not put missing resource last: {deltas:?}"
            ));
        }
    }

    // Capped run (--max-entries 3) verifies omitted count parity
    let out_cap = run_veryn(
        &dir,
        &[
            "review",
            "--for-agent",
            path.to_str().unwrap(),
            "--format",
            "json",
            "--max-entries",
            "3",
        ],
    );
    if !out_cap.status.success() {
        return Err(format!("review recipes capped run failed: {out_cap:?}"));
    }
    let j_cap: Value = serde_json::from_slice(&out_cap.stdout).unwrap();
    for list in ["needs_attention", "gained", "risky_slices"] {
        let capped = &j_cap["data"][list];
        if capped["entries"].as_array().unwrap().len() != 3 || capped["omitted"] != 1 {
            return Err(format!("{list} did not receive its own limit"));
        }
    }
    if j_cap["data"]["fix_recipes"]["entries"]
        .as_array()
        .unwrap()
        .len()
        != 3
        || j_cap["data"]["fix_recipes"]["omitted"].as_u64() != Some(1)
        || j_cap["data"]["needs_attention"]["omitted"].as_u64() != Some(1)
    {
        return Err("capped fix_recipes omitted count does not match needs_attention".to_owned());
    }

    Ok(())
}

fn check_all(guide: &str) -> Result<(), String> {
    check_list_rules(guide)?;
    check_sh_commands(guide)?;
    check_exit_codes_and_budget(guide)?;
    check_json_contract(guide)?;
    check_max_entries(guide)?;
    check_fix_recipes(guide)?;
    Ok(())
}

#[test]
fn review_guide_matches_program() {
    check_all(GUIDE).expect("docs/review.md should match veryn review");
    let crlf = GUIDE.replace("\r\n", "\n").replace('\n', "\r\n");
    check_all(&crlf).expect("CRLF copy of docs/review.md should match");
}

#[test]
fn review_guide_rejects_drift_and_hidden_text() {
    // The markers below use LF, so the variants start from LF text.
    let guide = GUIDE.replace("\r\n", "\n");
    for (old, new, reason) in [
        ("calls no\nmodel", "calls a\nmodel", "calls no model"),
        (
            "with (no slice) last",
            "with (no slice) first",
            "(no slice) last",
        ),
        (
            "uses the head side when there is one, otherwise the base side",
            "uses the base side when there is one, otherwise the head side",
            "uses the head side",
        ),
        (
            "Only entries under **Needs attention** get",
            "Only entries under **Gained** get",
            "Only entries under",
        ),
        (
            "limits each list separately",
            "limits all lists together",
            "limits each list",
        ),
        (
            "It leaves out unchanged entries",
            "It includes unchanged entries",
            "leaves out unchanged",
        ),
    ] {
        let changed = guide.replace(old, new);
        let err = check_list_rules(&changed).unwrap_err();
        assert!(err.contains(reason), "{reason}: {err}");
    }
    // Controls for single sentences:
    // 1. Codes 64 and 65 swapped
    let swapped_codes = guide.replace(
        "exits 64 for usage errors and 65 for",
        "exits 65 for usage errors and 64 for",
    );
    let err = check_exit_codes_and_budget(&swapped_codes).unwrap_err();
    assert!(
        err.contains("usage error: exited 64, guide says 65"),
        "unexpected error for swapped codes: {err}"
    );

    // 2. 50 changed to 40
    let wrong_default = guide.replace("(default 50)", "(default 40)");
    let err = check_max_entries(&wrong_default).unwrap_err();
    assert!(
        err.contains("default --max-entries mismatch"),
        "unexpected error for wrong default: {err}"
    );

    // 3. 32,000 changed to 30,000
    let wrong_budget = guide.replace("32,000-byte", "30,000-byte");
    let err = check_exit_codes_and_budget(&wrong_budget).unwrap_err();
    assert!(
        err.contains("Markdown budget exceeded: exited 0, guide says 65"),
        "unexpected error for wrong budget: {err}"
    );

    // 4. `omitted` renamed
    let renamed_omitted = guide.replace("an `omitted` count", "a `skipped` count");
    let err = check_json_contract(&renamed_omitted).unwrap_err();
    assert!(
        err.contains("list keys mismatch"),
        "unexpected error for renamed omitted: {err}"
    );

    // 5. One list name removed
    let removed_list = guide.replace("- `reading_order`", "- reading_order");
    let err = check_json_contract(&removed_list).unwrap_err();
    assert!(
        err.contains("in program only=[\"reading_order\"]"),
        "unexpected error for removed list: {err}"
    );

    // 6. Mandatory reverse control: extra invented list added
    let added_list = guide.replace(
        "- `gained` lists newly established protections.",
        "- `gained` lists newly established protections.\n- `invented_list` does not exist.",
    );
    let err = check_json_contract(&added_list).unwrap_err();
    assert!(
        err.contains("in guide only=[\"invented_list\"]"),
        "unexpected error for added list: {err}"
    );

    // 7. Rules and numbers that occur a second time in the guide
    type Check = fn(&str) -> Result<(), String>;
    let controls: [(Check, &str, &str, &str); 14] = [
        (
            check_max_entries,
            "within 32,000\nbytes",
            "within 30,000\nbytes",
            "whole-line budget: guide 30000",
        ),
        (
            check_max_entries,
            "within 32,000\nbytes",
            "within 32,500\nbytes",
            "source 32000, guide 32500",
        ),
        (
            check_exit_codes_and_budget,
            "32,000-byte",
            "32,500-byte",
            "source 32000, guide 32500",
        ),
        (
            check_max_entries,
            "zero for counts only",
            "zero for no limit",
            "missing rule: use zero",
        ),
        (
            check_exit_codes_and_budget,
            "Both errors leave",
            "Neither error leaves",
            "missing rule: both errors",
        ),
        (
            check_fix_recipes,
            "also gets `none`",
            "also gets `skip`",
            "absent head recipe kind",
        ),
        (
            check_json_contract,
            "`attention` and `counts`",
            "`attention` and counts",
            "top-level fields in program only=[\"counts\"]",
        ),
        (
            check_json_contract,
            "`attention` and `counts`",
            "`attention`, `owner` and `counts`",
            "top-level field `owner` from guide missing",
        ),
        (
            check_json_contract,
            "`attention` and `counts`",
            "`attention`, `verdict` and `counts`",
            "top-level field named twice",
        ),
        (
            check_max_entries,
            "Counts always cover the full comparison",
            "Counts cover only the listed entries",
            "missing rule: counts always cover the full comparison",
        ),
        (
            check_list_rules,
            "A malformed `slice` value rejects the input",
            "A malformed `slice` value is ignored",
            "missing rule: A malformed `slice` value rejects the input.",
        ),
        (
            check_list_rules,
            "with missing resources last",
            "with missing resources first",
            "missing rule: with missing resources last.",
        ),
        (
            check_list_rules,
            "entries use the base location",
            "entries use the head location",
            "missing rule: Removed entries use the base location.",
        ),
        (
            check_list_rules,
            "The first three lists follow input order",
            "The first three lists are sorted by ID",
            "missing rule: The first three lists follow input order.",
        ),
    ];
    for (check, from, to, want) in controls {
        assert_eq!(guide.matches(from).count(), 1, "{from}");
        let changed = guide.replace(from, to);
        for doc in [changed.replace('\n', "\r\n"), changed] {
            let err = check(&doc).unwrap_err();
            assert!(err.contains(want), "{to}: {err}");
        }
    }

    // Mandatory reader visibility controls (tested against `Fix recipes` via `paragraphs`
    // and against intro via `intro_section`):
    let target_para = "An Unknown head gets `none` until you resolve its causes. An absent head\n\
or any other head state also gets `none`. In JSON, `data.fix_recipes`\n\
matches `data.needs_attention` by position and has the same omitted count.";
    assert!(guide.contains(target_para));

    // Only inside an HTML comment
    let in_comment = guide.replace(target_para, &format!("<!--\n{target_para}\n-->"));
    let err = check_fix_recipes(&in_comment).unwrap_err();
    assert!(
        err.contains("missing Unknown head recipe value"),
        "unexpected error for HTML comment: {err}"
    );

    // Only inside an indented block
    let indented: String = target_para.lines().map(|l| format!("    {l}\n")).collect();
    let in_indent = guide.replace(target_para, &indented);
    let err = check_fix_recipes(&in_indent).unwrap_err();
    assert!(
        err.contains("missing Unknown head recipe value"),
        "unexpected error for indented block: {err}"
    );

    // Only inside a fence of four backticks containing a line of three
    let in_four_fence = guide.replace(target_para, &format!("````md\n```\n{target_para}\n````"));
    let err = check_fix_recipes(&in_four_fence).unwrap_err();
    assert!(
        err.contains("missing Unknown head recipe value"),
        "unexpected error for 4-backtick fence: {err}"
    );

    // Only after a new H1 at the end of the section
    let after_h1 = guide.replace(target_para, &format!("# Extra\n\n{target_para}"));
    let err = check_fix_recipes(&after_h1).unwrap_err();
    assert!(
        err.contains("missing Unknown head recipe value"),
        "unexpected error for text after new H1: {err}"
    );

    // Only after a new H2 at the end of the section
    let after_h2 = guide.replace(target_para, &format!("## Extra\n\n{target_para}"));
    let err = check_fix_recipes(&after_h2).unwrap_err();
    assert!(
        err.contains("missing Unknown head recipe value"),
        "unexpected error for text after new H2: {err}"
    );

    // Also verify intro_section visibility controls (HTML comment, 4-backtick fence, new H2)
    let sh_block = "```sh\n\
veryn diff base head --format json > diff.json\n\
veryn review --for-agent diff.json\n\
veryn review --for-agent diff.json --format json --max-entries 10\n\
```";
    assert!(guide.contains(sh_block));
    let sh_in_comment = guide.replace(sh_block, &format!("<!--\n{sh_block}\n-->"));
    let err = check_sh_commands(&sh_in_comment).unwrap_err();
    assert!(
        err.contains("missing sh code block"),
        "unexpected error for sh in comment: {err}"
    );
    let sh_in_four_fence = guide.replace(sh_block, &format!("````\n```\n{sh_block}\n````"));
    let err = check_sh_commands(&sh_in_four_fence).unwrap_err();
    assert!(
        err.contains("missing sh code block"),
        "unexpected error for sh in 4-backtick fence: {err}"
    );
}
