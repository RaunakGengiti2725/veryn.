#[path = "support/guide.rs"]
mod guide;

use guide::{backticks, copy_dir, indent, paragraphs};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

use serde_json::Value;

const GUIDE: &str = include_str!("../../../docs/demo.md");

/// Fenced `sh` code blocks below the second-level heading `title`, using the
/// same Markdown visibility and heading rules as `paragraphs`.
fn section_sh_blocks(guide: &str, title: &str) -> Vec<Vec<String>> {
    let mut found = Vec::new();
    let mut inside = false;
    let mut fence: Option<(char, usize, bool, Vec<String>)> = None;
    let mut comment = false;
    let mut open = String::new();
    for line in guide.lines().chain([""]) {
        let text = line.trim();
        let block = indent(line) < 4;
        if let Some((mark, length, is_sh, mut lines)) = fence.take() {
            if block && text.len() >= length && text.chars().all(|c| c == mark) {
                if inside && is_sh {
                    found.push(lines);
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
        if !block && open.is_empty() {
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
        if !(text.is_empty() || opened.is_some() || hidden || hashes || underline) {
            if !open.is_empty() {
                open.push(' ');
            }
            open.push_str(text);
            continue;
        }

        let paragraph = std::mem::take(&mut open);
        if hashes && run('#') <= 2 {
            inside = run('#') == 2 && after.trim() == title;
        } else if underline {
            inside = run('-') > 0 && paragraph == title;
        }
        fence = opened;
        comment = hidden && !text.contains("-->");
    }
    found
}

fn parse_i32_after(text: &str, needle: &str) -> Option<i32> {
    let (_, tail) = text.split_once(needle)?;
    let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse().ok()
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn fresh_temp_dir(label: &str) -> PathBuf {
    static ID: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "demo-guide-{label}-{}-{}",
        std::process::id(),
        ID.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_veryn(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_veryn"))
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap()
}

fn demo_command_args(guide: &str) -> Result<Vec<String>, String> {
    let blocks = section_sh_blocks(guide, "Rerun it");
    let block = blocks
        .first()
        .ok_or_else(|| "missing sh code block in Rerun it section".to_owned())?;
    let cmd_line = block
        .iter()
        .map(|s| s.trim())
        .find(|s| s.starts_with("veryn "))
        .ok_or_else(|| "missing veryn command in Rerun it sh block".to_owned())?;
    Ok(cmd_line
        .split_whitespace()
        .skip(1)
        .map(str::to_owned)
        .collect())
}

fn quoted_value_after<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let (_, tail) = line.split_once(key)?;
    let (val, _) = tail.split_once('"')?;
    Some(val)
}

/// Parses `[[guard]]` entries from a `policy.toml` into `callee_name -> (pred, arity)`.
fn parse_policy_guards(policy: &str) -> Result<BTreeMap<String, (String, usize)>, String> {
    let mut guards = BTreeMap::new();
    for block in policy.split("[[guard]]").skip(1) {
        let mut callee_name: Option<String> = None;
        let mut pred_name: Option<String> = None;
        let mut arity: Option<usize> = None;
        for line in block.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') {
                break;
            }
            if trimmed.starts_with("callee")
                && let Some(name) = quoted_value_after(trimmed, "name = \"")
            {
                callee_name = Some(name.to_owned());
            } else if trimmed.starts_with("establishes") {
                if let Some(pred) = quoted_value_after(trimmed, "pred = \"") {
                    pred_name = Some(pred.to_owned());
                }
                if let Some((_, after_args)) = trimmed.split_once("args = [")
                    && let Some((inside, _)) = after_args.split_once(']')
                {
                    let count = inside
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .count();
                    arity = Some(count);
                }
            }
        }
        let callee = callee_name
            .ok_or_else(|| "missing callee name in [[guard]] block of policy.toml".to_owned())?;
        let pred =
            pred_name.ok_or_else(|| format!("missing establishes.pred for guard `{callee}`"))?;
        let args = arity.ok_or_else(|| format!("missing establishes.args for guard `{callee}`"))?;
        guards.insert(callee, (pred, args));
    }
    if guards.is_empty() {
        return Err("no [[guard]] blocks found in policy.toml".to_owned());
    }
    Ok(guards)
}

fn parse_call_signature(span: &str) -> Option<(&str, usize)> {
    let (name, rest) = span.split_once('(')?;
    let (args, _) = rest.split_once(')')?;
    let count = args
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .count();
    Some((name.trim(), count))
}

fn parse_branch_witness(json_bytes: &[u8]) -> Result<(String, i32, String), String> {
    let doc: Value = serde_json::from_slice(json_bytes)
        .map_err(|e| format!("failed to parse analyze JSON: {e}"))?;
    let steps = doc["obligations"][0]["evidence"][0]["path_witness"]["steps"]
        .as_array()
        .ok_or_else(|| "missing path_witness.steps in analyze JSON".to_owned())?;
    for step in steps {
        let Some(note) = step["note"].as_str() else {
            continue;
        };
        if note.starts_with("branch ") {
            let at = step["at"]
                .as_str()
                .ok_or_else(|| "missing `at` on branch witness step".to_owned())?;
            let mut parts = at.split(':');
            let repo_path = parts
                .next()
                .ok_or_else(|| format!("malformed witness location `{at}`"))?;
            let line: i32 = parts
                .next()
                .ok_or_else(|| format!("missing line in witness location `{at}`"))?
                .parse()
                .map_err(|_| format!("invalid line number in witness location `{at}`"))?;
            return Ok((note.to_owned(), line, repo_path.to_owned()));
        }
    }
    Err("no branch step found in path_witness.steps".to_owned())
}

fn branch_keyword_for_note(note: &str) -> Result<&'static str, String> {
    match note {
        "branch false" => Ok("else"),
        "branch true" => Ok("if"),
        other => Err(format!("unexpected branch witness note `{other}`")),
    }
}

fn parse_file_causes(stdout: &str, file_path: &str) -> Result<Vec<String>, String> {
    let prefix = format!("file path=\"{file_path}\" ");
    let line = stdout
        .lines()
        .find(|l| l.starts_with(&prefix))
        .ok_or_else(|| format!("no `file path=\"{file_path}\"` line in analyze output"))?;
    let (_, after) = line
        .split_once("causes={")
        .ok_or_else(|| format!("missing `causes={{...}}` on file line: {line}"))?;
    let (inside, _) = after
        .split_once('}')
        .ok_or_else(|| format!("unterminated `causes={{...}}` on file line: {line}"))?;
    let mut causes = Vec::new();
    let mut rest = inside;
    while let Some((_, tail)) = rest.split_once('"') {
        let Some((cause, after_quote)) = tail.split_once('"') else {
            break;
        };
        causes.push(cause.to_owned());
        rest = after_quote;
    }
    Ok(causes)
}

fn check_two_directories(guide: &str) -> Result<(), String> {
    let paras = paragraphs(guide, "The two directories");
    let first = paras
        .first()
        .ok_or_else(|| "missing opening paragraph in The two directories".to_owned())?;

    let base_rel = first
        .split_once(" is the base")
        .and_then(|(left, _)| backticks(left).last().copied())
        .ok_or_else(|| "missing base directory path in The two directories".to_owned())?;
    let head_rel = first
        .split_once(" is the base and ")
        .and_then(|(_, rest)| rest.split_once(" is the head"))
        .and_then(|(mid, _)| backticks(mid).first().copied())
        .ok_or_else(|| "missing head directory path in The two directories".to_owned())?;

    let root = repo_root();
    let base_dir = root.join(base_rel);
    let head_dir = root.join(head_rel);
    if !base_dir.is_dir() {
        return Err(format!("base directory does not exist: {base_rel}"));
    }
    if !head_dir.is_dir() {
        return Err(format!("head directory does not exist: {head_rel}"));
    }

    let same_sentence = first
        .split_once("Each holds the same ")
        .and_then(|(_, rest)| rest.split_once(". Only "))
        .map(|(s, _)| s)
        .ok_or_else(|| "missing identical-files sentence in The two directories".to_owned())?;
    let same_files = backticks(same_sentence);
    if same_files.is_empty() {
        return Err("no identical files listed in The two directories".to_owned());
    }
    for rel in &same_files {
        let a = fs::read(base_dir.join(rel))
            .map_err(|e| format!("missing {rel} in {base_rel}: {e}"))?;
        let b = fs::read(head_dir.join(rel))
            .map_err(|e| format!("missing {rel} in {head_rel}: {e}"))?;
        if a != b {
            return Err(format!(
                "file `{rel}` differs between {base_rel} and {head_rel}"
            ));
        }
    }

    let diff_file = first
        .split_once("Only `")
        .and_then(|(_, rest)| rest.split_once("` differs"))
        .map(|(s, _)| s)
        .ok_or_else(|| "missing differing file name in The two directories".to_owned())?;
    let a = fs::read(base_dir.join(diff_file))
        .map_err(|e| format!("missing {diff_file} in {base_rel}: {e}"))?;
    let b = fs::read(head_dir.join(diff_file))
        .map_err(|e| format!("missing {diff_file} in {head_rel}: {e}"))?;
    if a == b {
        return Err(format!(
            "differing file `{diff_file}` is identical between {base_rel} and {head_rel}"
        ));
    }

    let demo_args = demo_command_args(guide)?;
    if demo_args.len() < 3 || demo_args[1] != base_rel || demo_args[2] != head_rel {
        return Err(format!(
            "base/head directory mismatch: command has {:?}, prose says base `{base_rel}`, head `{head_rel}`",
            demo_args
        ));
    }

    let claimed_import = first
        .split_once("the import line names `")
        .and_then(|(_, rest)| rest.split_once('`'))
        .map(|(s, _)| s)
        .ok_or_else(|| "missing import line claim in The two directories".to_owned())?;
    let base_diff_src = String::from_utf8_lossy(&a);
    let head_diff_src = String::from_utf8_lossy(&b);
    let head_has_import = head_diff_src
        .lines()
        .any(|l| l.trim_start().starts_with("import ") && l.contains(claimed_import));
    let base_has_import = base_diff_src
        .lines()
        .any(|l| l.trim_start().starts_with("import ") && l.contains(claimed_import));
    if !head_has_import || base_has_import {
        return Err(format!(
            "import line mismatch: `{claimed_import}` head={head_has_import}, base={base_has_import}"
        ));
    }

    let policy = fs::read_to_string(base_dir.join("policy.toml"))
        .map_err(|e| format!("failed to read policy.toml: {e}"))?;
    let bullet_para = paras
        .iter()
        .find(|p| p.starts_with("- "))
        .ok_or_else(|| "missing policy bullets in The two directories".to_owned())?;
    let names = backticks(bullet_para);
    if names.is_empty() {
        return Err("no names quoted in policy bullets".to_owned());
    }
    for raw in names {
        let head = raw.split('(').next().unwrap_or(raw).trim();
        for part in head.split('.') {
            if !policy.contains(part) {
                return Err(format!(
                    "policy bullet name `{raw}` (token `{part}`) not found in policy.toml"
                ));
            }
        }
    }

    let head_policy = fs::read_to_string(head_dir.join("policy.toml"))
        .map_err(|e| format!("failed to read head policy.toml: {e}"))?;
    let base_guards = parse_policy_guards(&policy)?;
    let head_guards = parse_policy_guards(&head_policy)?;
    if base_guards != head_guards {
        return Err("guard definitions differ between base and head policy.toml".to_owned());
    }

    let mut checked_guards = 0usize;
    let mut search_from = 0usize;
    while let Some(rel_idx) = bullet_para[search_from..].find(" establishes ") {
        let idx = search_from + rel_idx;
        let left = &bullet_para[..idx];
        let right = &bullet_para[idx + " establishes ".len()..];
        let fn_span = backticks(left)
            .last()
            .copied()
            .ok_or_else(|| "missing guard call before `establishes`".to_owned())?;
        let pred_span = backticks(right)
            .first()
            .copied()
            .ok_or_else(|| "missing predicate after `establishes`".to_owned())?;
        let (fn_name, _) = parse_call_signature(fn_span)
            .ok_or_else(|| format!("malformed guard call `{fn_span}`"))?;
        let (claimed_pred, claimed_arity) = parse_call_signature(pred_span)
            .ok_or_else(|| format!("malformed established predicate `{pred_span}`"))?;
        let (actual_pred, actual_arity) = base_guards
            .get(fn_name)
            .ok_or_else(|| format!("guard `{fn_name}` not found in policy.toml"))?;
        if claimed_pred != actual_pred || claimed_arity != *actual_arity {
            return Err(format!(
                "policy guard `{fn_name}` establishes `{actual_pred}` (arity {actual_arity}) in policy.toml, guide says `{claimed_pred}` (arity {claimed_arity})"
            ));
        }
        checked_guards += 1;
        search_from = idx + " establishes ".len();
    }
    if checked_guards < base_guards.len() {
        return Err(format!(
            "guide checked {checked_guards} guard establishes claims, policy.toml has {}",
            base_guards.len()
        ));
    }

    let (_, after_for) = bullet_para
        .split_once("For an `")
        .or_else(|| bullet_para.split_once("For a `"))
        .ok_or_else(|| "missing SQL statement verb in policy bullets".to_owned())?;
    let (claimed_sql_verb, after_verb) = after_for
        .split_once("` on `")
        .ok_or_else(|| "missing table name after SQL verb in policy bullets".to_owned())?;
    let (claimed_table, after_table) = after_verb
        .split_once("`, it needs `Allowed(user, '")
        .ok_or_else(|| "missing Allowed action after table name in policy bullets".to_owned())?;
    let (claimed_action, _) = after_table
        .split_once('\'')
        .ok_or_else(|| "unterminated Allowed action in policy bullets".to_owned())?;
    let expected_mapping = format!("{claimed_sql_verb} = \"{claimed_action}\"");
    if !policy.contains(&expected_mapping)
        || !base_diff_src.contains(&format!("{claimed_sql_verb} {claimed_table}"))
    {
        return Err(format!(
            "SQL statement mismatch: guide claims `{claimed_sql_verb}` on `{claimed_table}` -> `{claimed_action}`"
        ));
    }

    Ok(())
}

fn check_rerun_and_output(guide: &str) -> Result<(), String> {
    let args = demo_command_args(guide)?;
    let exit_paras = paragraphs(guide, "Exit status");
    let exit_joined = exit_paras.join(" ");
    let expected_exit = parse_i32_after(&exit_joined, "exits with status `")
        .ok_or_else(|| "missing demo exit status in Exit status section".to_owned())?;

    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_veryn(&repo_root(), &arg_refs);
    let actual_exit = out.status.code().unwrap_or(-1);
    if actual_exit != expected_exit {
        return Err(format!(
            "demo command exited {actual_exit}, Exit status section says {expected_exit}"
        ));
    }
    let stdout = String::from_utf8(out.stdout).unwrap();
    let output_lines: Vec<&str> = stdout.lines().collect();

    let paras = paragraphs(guide, "Read the output line by line");
    if paras.is_empty() {
        return Err("missing Read the output line by line section".to_owned());
    }

    let mut quoted_items: Vec<(&str, bool)> = Vec::new();
    let mut finding_para: Option<&str> = None;
    let mut incomplete_para: Option<&str> = None;
    for p in &paras {
        if !p.starts_with('`') {
            continue;
        }
        if p.starts_with("`incomplete base: ...") {
            incomplete_para = Some(p.as_str());
            for span in backticks(p).into_iter().take(2) {
                if let Some(prefix) = span.strip_suffix("...") {
                    quoted_items.push((prefix, true));
                }
            }
        } else if let Some(first_span) = backticks(p).first().copied() {
            if first_span.starts_with("lost ") {
                finding_para = Some(p.as_str());
            }
            if let Some(prefix) = first_span.strip_suffix("...") {
                quoted_items.push((prefix, true));
            } else {
                quoted_items.push((first_span, false));
            }
        }
    }
    if quoted_items.is_empty() {
        return Err("no quoted output lines found in Read the output line by line".to_owned());
    }

    let mut last_idx: Option<usize> = None;
    for (needle, is_prefix) in quoted_items {
        let pos = output_lines.iter().position(|line| {
            if is_prefix {
                line.starts_with(needle)
            } else {
                *line == needle
            }
        });
        let idx =
            pos.ok_or_else(|| format!("quoted output line not found in real output: `{needle}`"))?;
        if let Some(prev) = last_idx
            && idx <= prev
        {
            return Err(format!(
                "quoted output line out of order: `{needle}` at line {idx} after line {prev}"
            ));
        }
        last_idx = Some(idx);
    }

    let finding = finding_para
        .ok_or_else(|| "missing finding paragraph in Read the output line by line".to_owned())?;
    let finding_line = backticks(finding)
        .first()
        .copied()
        .ok_or_else(|| "missing quoted finding line".to_owned())?;
    let location = finding_line
        .split_whitespace()
        .nth(1)
        .ok_or_else(|| "missing location in quoted finding line".to_owned())?;
    let loc_parts: Vec<&str> = location.split(':').collect();
    if loc_parts.len() != 3 {
        return Err(format!(
            "malformed location `{location}` in quoted finding line"
        ));
    }
    let quoted_line: i32 = loc_parts[1]
        .parse()
        .map_err(|_| format!("invalid line number in `{location}`"))?;
    let quoted_col: i32 = loc_parts[2]
        .parse()
        .map_err(|_| format!("invalid column number in `{location}`"))?;

    let prose_line = parse_i32_after(finding, "at line ")
        .ok_or_else(|| "missing prose line number in finding paragraph".to_owned())?;
    let prose_col = parse_i32_after(finding, ", column ")
        .ok_or_else(|| "missing prose column number in finding paragraph".to_owned())?;
    if quoted_line != prose_line || quoted_col != prose_col {
        return Err(format!(
            "line/column mismatch: quoted {quoted_line}:{quoted_col}, prose {prose_line}:{prose_col}"
        ));
    }

    // Verify base and head states in the finding prose against `veryn diff --format json`.
    let mut json_args = arg_refs.clone();
    json_args.extend(["--format", "json"]);
    let out_json = run_veryn(&repo_root(), &json_args);
    if out_json.status.code() != Some(expected_exit) {
        return Err(format!(
            "demo JSON command exited {:?}, expected {expected_exit}",
            out_json.status.code()
        ));
    }
    let diff_json: Value = serde_json::from_slice(&out_json.stdout)
        .map_err(|e| format!("failed to parse diff JSON: {e}"))?;
    let entry = diff_json["entries"]
        .as_array()
        .and_then(|arr| arr.first())
        .ok_or_else(|| "missing first entry in diff JSON".to_owned())?;
    let actual_base_state = entry["base"]["state"]
        .as_str()
        .ok_or_else(|| "missing base.state in diff JSON".to_owned())?;
    let actual_head_state = entry["head"]["state"]
        .as_str()
        .ok_or_else(|| "missing head.state in diff JSON".to_owned())?;

    let claimed_base_state = finding
        .split_once(" was `")
        .and_then(|(_, rest)| rest.split_once("` in the base"))
        .map(|(s, _)| s)
        .ok_or_else(|| "missing base state in finding prose".to_owned())?;
    let claimed_head_state = finding
        .split_once(" and is `")
        .and_then(|(_, rest)| rest.split_once("` in the head"))
        .map(|(s, _)| s)
        .ok_or_else(|| "missing head state in finding prose".to_owned())?;
    if claimed_base_state != actual_base_state || claimed_head_state != actual_head_state {
        return Err(format!(
            "base/head state mismatch: program says base `{actual_base_state}`, head `{actual_head_state}`; guide says base `{claimed_base_state}`, head `{claimed_head_state}`"
        ));
    }

    // Verify the `veryn analyze` single-side run, branch witness, gap cause, and head branch prose.
    if arg_refs.len() < 3 || arg_refs[0] != "diff" {
        return Err(format!("unexpected demo diff arguments: {arg_refs:?}"));
    }
    let base_rel = arg_refs[1];
    let head_rel = arg_refs[2];
    let root = repo_root();

    let out_analyze_base = run_veryn(&root, &["analyze", base_rel]);
    if !out_analyze_base.status.success() {
        return Err(format!(
            "analyze base exited {:?}",
            out_analyze_base.status.code()
        ));
    }
    let base_analyze_stdout = String::from_utf8(out_analyze_base.stdout).unwrap();

    let out_analyze_head = run_veryn(&root, &["analyze", head_rel]);
    if !out_analyze_head.status.success() {
        return Err(format!(
            "analyze head exited {:?}",
            out_analyze_head.status.code()
        ));
    }
    let head_analyze_stdout = String::from_utf8(out_analyze_head.stdout).unwrap();

    let out_analyze_head_json = run_veryn(&root, &["analyze", head_rel, "--format", "json"]);
    if !out_analyze_head_json.status.success() {
        return Err(format!(
            "analyze head JSON exited {:?}",
            out_analyze_head_json.status.code()
        ));
    }
    let (actual_branch_note, actual_branch_line, witness_file) =
        parse_branch_witness(&out_analyze_head_json.stdout)?;
    let actual_branch_kw = branch_keyword_for_note(&actual_branch_note)?;

    // Check Rerun it paragraph: `veryn analyze ...`, branch name, and (`branch false` at line 7).
    let rerun_paras = paragraphs(guide, "Rerun it");
    let analyze_para = rerun_paras
        .iter()
        .find(|p| p.contains("`veryn analyze "))
        .ok_or_else(|| "missing `veryn analyze` paragraph in Rerun it section".to_owned())?;
    let rerun_branch_kw = analyze_para
        .split_once("through the `")
        .and_then(|(_, rest)| rest.split_once("` branch"))
        .map(|(s, _)| s)
        .ok_or_else(|| "missing branch name in Rerun it analyze paragraph".to_owned())?;
    let (_, after_paren) = analyze_para
        .split_once("` branch (`")
        .ok_or_else(|| "missing parenthesized branch witness in Rerun it".to_owned())?;
    let (claimed_branch_note, after_note) = after_paren
        .split_once("` at line ")
        .ok_or_else(|| "missing `at line` in Rerun it branch witness".to_owned())?;
    let claimed_branch_line: i32 = after_note
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .map_err(|_| "missing branch line number in Rerun it".to_owned())?;
    if claimed_branch_note != actual_branch_note || claimed_branch_line != actual_branch_line {
        return Err(format!(
            "branch witness mismatch: program says `{actual_branch_note}` at line {actual_branch_line}, guide says `{claimed_branch_note}` at line {claimed_branch_line}"
        ));
    }
    let expected_witness_substr =
        format!("{actual_branch_note} at={witness_file}:{actual_branch_line}:");
    if !head_analyze_stdout.contains(&expected_witness_substr) {
        return Err(format!(
            "analyze summary missing expected witness `{expected_witness_substr}`"
        ));
    }
    if rerun_branch_kw != actual_branch_kw {
        return Err(format!(
            "Rerun it branch mismatch: program says `{actual_branch_kw}` ({actual_branch_note}), guide says `{rerun_branch_kw}`"
        ));
    }

    // Check `incomplete base: ...` paragraph file cause (e.g. `DefinitionSpanGap`) and method count.
    let incomplete = incomplete_para
        .ok_or_else(|| "missing incomplete paragraph in Read the output line by line".to_owned())?;
    let claimed_method_word = incomplete
        .split_once("for the ")
        .and_then(|(_, rest)| rest.split_once(" methods of `"))
        .map(|(s, _)| s)
        .ok_or_else(|| "missing method count in incomplete paragraph".to_owned())?;
    let claimed_method_count = match claimed_method_word {
        "one" => 1usize,
        "two" => 2,
        "three" => 3,
        "four" => 4,
        other => {
            return Err(format!(
                "unsupported method count word `{other}` in incomplete paragraph"
            ));
        }
    };
    let gap_file = incomplete
        .split_once(" in `")
        .and_then(|(_, rest)| rest.split_once("`. The report records"))
        .map(|(s, _)| s)
        .ok_or_else(|| "missing gap file path in incomplete paragraph".to_owned())?;
    let gap_src = fs::read_to_string(root.join(base_rel).join(gap_file))
        .map_err(|e| format!("failed to read `{gap_file}`: {e}"))?;
    let actual_method_count = gap_src
        .lines()
        .filter(|l| l.trim_start().starts_with("async ") && l.contains('('))
        .count();
    if actual_method_count != claimed_method_count {
        return Err(format!(
            "method count mismatch in `{gap_file}`: actual {actual_method_count}, guide says `{claimed_method_word}` ({claimed_method_count})"
        ));
    }
    let claimed_cause = incomplete
        .split_once("cause `")
        .and_then(|(_, rest)| rest.split_once("`)"))
        .map(|(s, _)| s)
        .ok_or_else(|| "missing gap cause in incomplete paragraph".to_owned())?;
    for (side_name, stdout) in [
        ("base", &base_analyze_stdout),
        ("head", &head_analyze_stdout),
    ] {
        let actual_causes = parse_file_causes(stdout, gap_file)?;
        if !actual_causes.iter().any(|c| c == claimed_cause) {
            return Err(format!(
                "{side_name} file `{gap_file}` causes {actual_causes:?} do not contain `{claimed_cause}`"
            ));
        }
    }

    // Check head branch prose in `Read the output line by line` bullet paragraph.
    let head_branch_para = paras
        .iter()
        .find(|p| p.contains("In the head, the `"))
        .ok_or_else(|| {
            "missing head branch explanation in Read the output line by line".to_owned()
        })?;
    let (_, after_head_branch) = head_branch_para
        .split_once("In the head, the `")
        .ok_or_else(|| "missing head branch name".to_owned())?;
    let (claimed_head_branch, after_branch_runs) = after_head_branch
        .split_once("` branch runs only `")
        .ok_or_else(|| "missing `branch runs only` clause".to_owned())?;
    let (claimed_head_call, _) = after_branch_runs
        .split_once('`')
        .ok_or_else(|| "unterminated call name in head branch explanation".to_owned())?;
    if claimed_head_branch != actual_branch_kw {
        return Err(format!(
            "head branch mismatch: witness `{actual_branch_note}` implies `{actual_branch_kw}` branch, guide says `{claimed_head_branch}`"
        ));
    }
    let head_src = fs::read_to_string(root.join(head_rel).join(&witness_file))
        .map_err(|e| format!("failed to read head witness file `{witness_file}`: {e}"))?;
    let call_line = head_src
        .lines()
        .find(|l| l.contains(claimed_head_call))
        .ok_or_else(|| format!("call `{claimed_head_call}` not found in head `{witness_file}`"))?;
    if !call_line.trim_start().starts_with(claimed_head_branch) {
        return Err(format!(
            "head `{witness_file}` line calling `{claimed_head_call}` is `{call_line}`, does not start with `{claimed_head_branch}`"
        ));
    }

    let base_branch_para = paras
        .iter()
        .find(|p| p.contains("In the base, the `"))
        .ok_or_else(|| {
            "missing base branch explanation in Read the output line by line".to_owned()
        })?;
    let (_, after_base_first) = base_branch_para
        .split_once("In the base, the `")
        .ok_or_else(|| "missing first base branch name".to_owned())?;
    let (base_kw1, after_kw1) = after_base_first
        .split_once("` branch runs `")
        .ok_or_else(|| "missing first base branch call".to_owned())?;
    let (base_call1, after_call1) = after_kw1
        .split_once("` and the `")
        .ok_or_else(|| "missing second base branch name".to_owned())?;
    let (base_kw2, after_kw2) = after_call1
        .split_once("` branch runs `")
        .ok_or_else(|| "missing second base branch call".to_owned())?;
    let (base_call2, _) = after_kw2
        .split_once('`')
        .ok_or_else(|| "unterminated second base branch call".to_owned())?;
    let base_src = fs::read_to_string(root.join(base_rel).join(&witness_file))
        .map_err(|e| format!("failed to read base witness file `{witness_file}`: {e}"))?;
    for (kw, call) in [(base_kw1, base_call1), (base_kw2, base_call2)] {
        let line = base_src
            .lines()
            .find(|l| l.contains(&format!("{call}(")))
            .ok_or_else(|| format!("base call `{call}` not found in `{witness_file}`"))?;
        if !line.trim_start().starts_with(kw) {
            return Err(format!(
                "base branch mismatch: `{call}` is on `{line}`, does not start with `{kw}`"
            ));
        }
    }

    let summary_closing_para = paras
        .iter()
        .find(|p| p.contains("The comparison needs attention"))
        .ok_or_else(|| "missing closing attention explanation".to_owned())?;
    let base_complete = diff_json["base"]["complete"]
        .as_bool()
        .ok_or_else(|| "missing base.complete in diff JSON".to_owned())?;
    let head_complete = diff_json["head"]["complete"]
        .as_bool()
        .ok_or_else(|| "missing head.complete in diff JSON".to_owned())?;
    let expected_completeness = if !base_complete && !head_complete {
        "because both sides are incomplete"
    } else {
        "because both sides are complete"
    };
    if !summary_closing_para.contains(expected_completeness) {
        return Err(format!(
            "completeness prose mismatch: program base.complete={base_complete} head.complete={head_complete}, expected `{expected_completeness}`"
        ));
    }

    Ok(())
}

fn check_exit_status_section(guide: &str) -> Result<(), String> {
    let paras = paragraphs(guide, "Exit status");
    if paras.is_empty() {
        return Err("missing Exit status section".to_owned());
    }
    let joined = paras.join(" ");
    let clean_code = parse_i32_after(&joined, "Status `")
        .ok_or_else(|| "missing clean status code in Exit status section".to_owned())?;
    let closing = joined
        .split_once("summary ends with `")
        .and_then(|(_, rest)| rest.split_once('`'))
        .map(|(s, _)| s)
        .ok_or_else(|| "missing closing sentence in Exit status section".to_owned())?;
    let io_code = parse_i32_after(&joined, "Status `1`")
        .map(|_| 1)
        .or_else(|| {
            joined
                .split_once("is an I/O or analysis error")
                .and_then(|(left, _)| backticks(left).last().copied())
                .and_then(|s| s.parse::<i32>().ok())
        })
        .ok_or_else(|| "missing I/O error status code in Exit status section".to_owned())?;
    let usage_code = joined
        .split_once("a usage error")
        .and_then(|(left, _)| backticks(left).last().copied())
        .and_then(|s| s.parse::<i32>().ok())
        .ok_or_else(|| "missing usage error status code in Exit status section".to_owned())?;

    // The last two runs below check that stdout is empty for both codes.
    if !joined.contains("a usage error; neither writes anything to stdout.") {
        return Err("missing rule: neither error writes to stdout".to_owned());
    }

    let root = repo_root();

    // Status 0: identical complete fixture pair -> closing sentence present
    let out_clean = run_veryn(
        &root,
        &["diff", "fixtures/ts/label_exit", "fixtures/ts/label_exit"],
    );
    if out_clean.status.code() != Some(clean_code) {
        return Err(format!(
            "clean diff exited {:?}, guide says {clean_code}",
            out_clean.status.code()
        ));
    }
    let clean_stdout = String::from_utf8(out_clean.stdout).unwrap();
    if !clean_stdout.trim_end().ends_with(closing) {
        return Err(format!(
            "clean diff did not end with closing sentence `{closing}`"
        ));
    }

    // Status 3 (demo run): closing sentence must NOT occur
    let out_demo = run_veryn(
        &root,
        &[
            "diff",
            "fixtures/ts/f03_alt_branch_join",
            "fixtures/ts/f03_twin",
        ],
    );
    let demo_stdout = String::from_utf8(out_demo.stdout).unwrap();
    if demo_stdout.contains(closing) {
        return Err("closing sentence appeared on non-zero exit run".to_owned());
    }

    // Status 1: I/O error -> empty stdout
    let missing = fresh_temp_dir("missing").join("does-not-exist");
    let out_io = run_veryn(
        &root,
        &["diff", missing.to_str().unwrap(), "fixtures/ts/label_exit"],
    );
    if out_io.status.code() != Some(io_code) {
        return Err(format!(
            "I/O error exited {:?}, guide says {io_code}",
            out_io.status.code()
        ));
    }
    if !out_io.stdout.is_empty() {
        return Err("I/O error wrote to stdout".to_owned());
    }

    // Status 64: usage error -> empty stdout
    let out_usage = run_veryn(&root, &["diff"]);
    if out_usage.status.code() != Some(usage_code) {
        return Err(format!(
            "usage error exited {:?}, guide says {usage_code}",
            out_usage.status.code()
        ));
    }
    if !out_usage.stdout.is_empty() {
        return Err("usage error wrote to stdout".to_owned());
    }

    Ok(())
}

fn check_unknown_without_policy(guide: &str) -> Result<(), String> {
    let paras = paragraphs(guide, "Unknown is never a pass");
    if paras.is_empty() {
        return Err("missing Unknown is never a pass section".to_owned());
    }
    let joined = paras.join(" ");
    let label = joined
        .split_once("labeled `")
        .and_then(|(_, rest)| rest.split_once('`'))
        .map(|(s, _)| s)
        .ok_or_else(|| "missing quoted label in Unknown is never a pass".to_owned())?;
    let expected_exit = parse_i32_after(&joined, "the command exits `")
        .ok_or_else(|| "missing exit status in Unknown is never a pass".to_owned())?;

    let tmp = fresh_temp_dir("no-policy");
    let no_policy = tmp.join("head");
    copy_dir(&repo_root().join("fixtures/ts/label_exit"), &no_policy);
    fs::remove_file(no_policy.join("policy.toml")).unwrap();

    let out = run_veryn(
        &repo_root(),
        &[
            "diff",
            "fixtures/ts/label_exit",
            no_policy.to_str().unwrap(),
        ],
    );
    let actual_exit = out.status.code().unwrap_or(-1);
    if actual_exit != expected_exit {
        return Err(format!(
            "side without policy exited {actual_exit}, guide says {expected_exit}"
        ));
    }
    let stdout = String::from_utf8(out.stdout).unwrap();
    if !stdout.contains(label) {
        return Err(format!(
            "side without policy output missing label `{label}`"
        ));
    }

    Ok(())
}

fn check_all(guide: &str) -> Result<(), String> {
    check_two_directories(guide)?;
    check_rerun_and_output(guide)?;
    check_exit_status_section(guide)?;
    check_unknown_without_policy(guide)?;
    Ok(())
}

#[test]
fn demo_guide_matches_program() {
    check_all(GUIDE).expect("docs/demo.md should match veryn diff");
    let crlf = GUIDE.replace("\r\n", "\n").replace('\n', "\r\n");
    check_all(&crlf).expect("CRLF copy of docs/demo.md should match");
}

#[test]
fn demo_guide_rejects_drift_and_hidden_text() {
    // The markers below use LF, so the variants start from LF text.
    let guide = GUIDE.replace("\r\n", "\n");
    // Controls for single sentences:
    // 1. lost=1 changed to lost=0
    let wrong_lost = guide.replace("lost=1", "lost=0");
    let err = check_rerun_and_output(&wrong_lost).unwrap_err();
    assert!(
        err.contains("quoted output line not found"),
        "unexpected error for lost=0: {err}"
    );

    // 2. status 3 changed to 2
    let wrong_status = guide.replace("exits with status `3`", "exits with status `2`");
    let err = check_rerun_and_output(&wrong_status).unwrap_err();
    assert!(
        err.contains("demo command exited 3, Exit status section says 2"),
        "unexpected error for status 2: {err}"
    );

    // 3. two quoted lines swapped
    let line_a = "`veryn. diff v0: comparison of two cold analyses, not a relational proof`";
    let line_b = "`comparable=true complete=false policy_changed=false`";
    let swapped = guide
        .replace(line_a, "__TMP_LINE__")
        .replace(line_b, line_a)
        .replace("__TMP_LINE__", line_b);
    let err = check_rerun_and_output(&swapped).unwrap_err();
    assert!(
        err.contains("quoted output line out of order"),
        "unexpected error for swapped lines: {err}"
    );

    // 4. 9:9 changed in the prose only
    let wrong_prose_loc = guide.replace("at line 9, column 9", "at line 9, column 8");
    let err = check_rerun_and_output(&wrong_prose_loc).unwrap_err();
    assert!(
        err.contains("line/column mismatch: quoted 9:9, prose 9:8"),
        "unexpected error for prose location mismatch: {err}"
    );

    // 5. head path replaced by base path
    let same_head = guide.replace(
        "`fixtures/ts/f03_twin` is the\nhead",
        "`fixtures/ts/f03_alt_branch_join` is the\nhead",
    );
    let err = check_two_directories(&same_head).unwrap_err();
    assert!(
        err.contains("differing file `src/workspace.ts` is identical"),
        "unexpected error for head==base: {err}"
    );

    // 6. Mandatory extra-item control: invented name added to policy bullets
    let extra_policy = guide.replace(
        "- `requireLogin(user)`",
        "- `inventedPolicyGuard(user)` is not in policy.toml.\n- `requireLogin(user)`",
    );
    let err = check_two_directories(&extra_policy).unwrap_err();
    assert!(
        err.contains("inventedPolicyGuard"),
        "unexpected error for invented policy name: {err}"
    );

    // 7. The stdout rule for the two error codes reversed
    let stdout_rule = "neither writes\nanything to stdout";
    assert!(guide.contains(stdout_rule));
    let both_write = guide.replace(stdout_rule, "both write\nto stdout");
    let err = check_exit_status_section(&both_write).unwrap_err();
    assert!(
        err.contains("missing rule: neither error writes to stdout"),
        "unexpected error for the stdout rule: {err}"
    );

    // Branch, gap cause and state controls (each verified in LF and CRLF through check_all):
    let assert_fails_lf_and_crlf =
        |needle: &str, replacement: &str, expected: &str, label: &str| {
            assert!(
                guide.contains(needle),
                "missing marker for {label}: {needle}"
            );
            let variant_lf = guide.replace(needle, replacement);
            assert_ne!(variant_lf, guide, "replacement had no effect for {label}");
            let err_lf = check_all(&variant_lf).unwrap_err();
            assert!(
                err_lf.contains(expected),
                "LF {label}: expected `{expected}`, got `{err_lf}`"
            );
            let variant_crlf = variant_lf.replace('\n', "\r\n");
            let err_crlf = check_all(&variant_crlf).unwrap_err();
            assert!(
                err_crlf.contains(expected),
                "CRLF {label}: expected `{expected}`, got `{err_crlf}`"
            );
        };

    // the `if` branch instead of the `else` branch runs only `requireLogin(user)`
    assert_fails_lf_and_crlf(
        "the `else` branch runs only\n  `requireLogin(user)`",
        "the `if` branch runs only\n  `requireLogin(user)`",
        "head branch mismatch",
        "other branch",
    );

    // the cause `ParseGap` instead of `DefinitionSpanGap`
    assert_fails_lf_and_crlf(
        "cause `DefinitionSpanGap`",
        "cause `ParseGap`",
        "do not contain `ParseGap`",
        "gap cause",
    );

    // base and head states swapped in "The obligation at line 9"
    assert_fails_lf_and_crlf(
        "`EstablishedUnderModel` in the base and is `StaticCandidate` in the head",
        "`StaticCandidate` in the base and is `EstablishedUnderModel` in the head",
        "base/head state mismatch",
        "swapped states",
    );

    // `requireLogin` establishes `WorkspaceAdmin`
    assert_fails_lf_and_crlf(
        "establishes only `Authenticated(user)`",
        "establishes only `WorkspaceAdmin(user, ws)`",
        "policy guard `requireLogin` establishes `Authenticated`",
        "login establishes WorkspaceAdmin",
    );

    // Branch witness line number drift
    assert_fails_lf_and_crlf(
        "`branch false` at line 7",
        "`branch false` at line 8",
        "branch witness mismatch",
        "branch line 8",
    );

    // Base if/else branch checks swapped
    assert_fails_lf_and_crlf(
        "the `if` branch runs\n  `requireServiceWrite` and the `else` branch runs `requireWorkspaceAdmin`",
        "the `else` branch runs\n  `requireServiceWrite` and the `if` branch runs `requireWorkspaceAdmin`",
        "base branch mismatch",
        "base if/else swapped",
    );

    // Import line names old guard
    assert_fails_lf_and_crlf(
        "the import line names `requireLogin`",
        "the import line names `requireWorkspaceAdmin`",
        "import line mismatch",
        "import names old guard",
    );

    // Method count drift in src/db.ts
    assert_fails_lf_and_crlf(
        "for the two methods of `db`",
        "for the three methods of `db`",
        "method count mismatch",
        "three methods of db",
    );

    // Base and head directories exchanged
    assert_fails_lf_and_crlf(
        "`fixtures/ts/f03_alt_branch_join` is the base and `fixtures/ts/f03_twin` is the\nhead",
        "`fixtures/ts/f03_twin` is the base and `fixtures/ts/f03_alt_branch_join` is the\nhead",
        "base/head directory mismatch",
        "base and head exchanged",
    );

    // SQL statement verb drift (DELETE instead of UPDATE)
    assert_fails_lf_and_crlf(
        "For an `UPDATE` on",
        "For a `DELETE` on",
        "SQL statement mismatch",
        "DELETE instead of UPDATE",
    );

    // Completeness prose drift (both sides complete)
    assert_fails_lf_and_crlf(
        "because both sides are incomplete",
        "because both sides are complete",
        "completeness prose mismatch",
        "both sides complete",
    );

    // Mandatory reader visibility controls on `Unknown is never a pass`:
    let target_para = "If veryn. cannot decide an obligation, for example because a call is dynamic,\n\
it reports `Unknown` with its causes. A side without a policy, or a language\n\
with no deep analysis yet, cannot be compared obligation by obligation; the\n\
summary then shows each side's syntax sink count labeled\n\
`Unknown(UnsupportedLanguage)` and the command exits `3`. A change that turns a\n\
decided obligation into `Unknown` is `new_unknown` or `lost`, and it needs\n\
attention.";
    assert!(guide.contains(target_para));

    // Only inside an HTML comment
    let in_comment = guide.replace(target_para, &format!("<!--\n{target_para}\n-->"));
    let err = check_unknown_without_policy(&in_comment).unwrap_err();
    assert!(
        err.contains("missing Unknown is never a pass section"),
        "unexpected error for HTML comment: {err}"
    );

    // Only inside an indented block
    let indented: String = target_para.lines().map(|l| format!("    {l}\n")).collect();
    let in_indent = guide.replace(target_para, &indented);
    let err = check_unknown_without_policy(&in_indent).unwrap_err();
    assert!(
        err.contains("missing Unknown is never a pass section"),
        "unexpected error for indented block: {err}"
    );

    // Only inside a fence of four backticks containing a line of three
    let in_four_fence = guide.replace(target_para, &format!("````md\n```\n{target_para}\n````"));
    let err = check_unknown_without_policy(&in_four_fence).unwrap_err();
    assert!(
        err.contains("missing Unknown is never a pass section"),
        "unexpected error for 4-backtick fence: {err}"
    );

    // Only after a new H1 at the end of the section
    let after_h1 = guide.replace(target_para, &format!("# Extra\n\n{target_para}"));
    let err = check_unknown_without_policy(&after_h1).unwrap_err();
    assert!(
        err.contains("missing Unknown is never a pass section"),
        "unexpected error for text after new H1: {err}"
    );

    // Only after a new H2 at the end of the section
    let after_h2 = guide.replace(target_para, &format!("## Extra\n\n{target_para}"));
    let err = check_unknown_without_policy(&after_h2).unwrap_err();
    assert!(
        err.contains("missing Unknown is never a pass section"),
        "unexpected error for text after new H2: {err}"
    );

    // Also verify section_sh_blocks visibility controls (HTML comment, 4-backtick fence)
    let sh_block = "```sh\nveryn diff fixtures/ts/f03_alt_branch_join fixtures/ts/f03_twin\necho \"exit status: $?\"\n```";
    assert!(guide.contains(sh_block));
    let sh_in_comment = guide.replace(sh_block, &format!("<!--\n{sh_block}\n-->"));
    let err = check_rerun_and_output(&sh_in_comment).unwrap_err();
    assert!(
        err.contains("missing sh code block"),
        "unexpected error for sh in comment: {err}"
    );
    let sh_in_four_fence = guide.replace(sh_block, &format!("````\n```\n{sh_block}\n````"));
    let err = check_rerun_and_output(&sh_in_four_fence).unwrap_err();
    assert!(
        err.contains("missing sh code block"),
        "unexpected error for sh in 4-backtick fence: {err}"
    );
}
