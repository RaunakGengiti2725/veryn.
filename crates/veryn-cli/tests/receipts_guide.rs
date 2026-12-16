use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

fn guide() -> String {
    fs::read_to_string(Path::new(ROOT).join("docs/receipts.md")).unwrap()
}

fn scratch() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("receipts-guide-{}-{id}", std::process::id()));
        match fs::create_dir(&path) {
            Ok(()) => return path,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("{e}"),
        }
    }
}

/// Whether a line has at most three leading spaces, as a fence needs.
fn shallow(line: &str) -> bool {
    !line.starts_with("    ") && !line.trim_start_matches(' ').starts_with('\t')
}

// Only the guide's prose and its first complete sh example are inputs.
fn visible(text: &str) -> Result<(String, Vec<&str>), String> {
    let mut prose = String::new();
    let mut commands = Vec::new();
    let mut found_sh = false;
    let mut comment = false;
    let mut fence = None;
    for line in text.lines() {
        if let Some((mark, length, capture)) = fence {
            let text = line.trim();
            if shallow(line) && text.len() >= length && text.chars().all(|c| c == mark) {
                fence = None;
            } else if capture {
                commands.push(line);
            }
            continue;
        }
        let mut rest = line;
        let mut shown = String::new();
        loop {
            if comment {
                let Some((_, tail)) = rest.split_once("-->") else {
                    break;
                };
                comment = false;
                rest = tail;
            } else if let Some((head, tail)) = rest.split_once("<!--") {
                shown.push_str(head);
                rest = tail;
                comment = true;
            } else {
                shown.push_str(rest);
                break;
            }
        }
        let trimmed = line.trim();
        let mark = trimmed.chars().next().unwrap_or(' ');
        let length = trimmed.chars().take_while(|c| *c == mark).count();
        if shown.trim() == trimmed
            && shallow(line)
            && length >= 3
            && (mark == '~' || (mark == '`' && !trimmed[length..].contains('`')))
        {
            let capture = !found_sh && trimmed[length..].trim() == "sh";
            found_sh |= capture;
            fence = Some((mark, length, capture));
        } else {
            prose.push_str(&shown);
            prose.push('\n');
        }
    }
    if fence.is_some() || commands.len() != 3 {
        return Err("expected a complete three-command sh block".into());
    }
    Ok((prose, commands))
}

fn between<'a>(text: &'a str, before: &str, after: &str) -> Result<&'a str, String> {
    text.split_once(before)
        .and_then(|(_, rest)| rest.split_once(after))
        .map(|(value, _)| value)
        .ok_or_else(|| format!("missing text between {before} and {after}"))
}

fn number(word: &str) -> Result<usize, String> {
    match word {
        "three" => Ok(3),
        "seven" => Ok(7),
        "eight" => Ok(8),
        _ => word
            .parse()
            .map_err(|_| format!("unexpected number: {word}")),
    }
}

fn run(args: &[&str], file: &Path, code: i32, case: &str) -> Result<String, String> {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_veryn"));
    cmd.current_dir(ROOT);
    for arg in args {
        if *arg == "report.json" {
            cmd.arg(file);
        } else {
            cmd.arg(arg);
        }
    }
    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.code() != Some(code) {
        return Err(format!("{case}: expected exit {code}, got {out:?}"));
    }
    String::from_utf8(out.stdout).map_err(|e| e.to_string())
}

fn check(text: &str) -> Result<(), String> {
    let (prose, commands) = visible(text)?;
    let words: Vec<_> = commands
        .iter()
        .map(|line| line.split_whitespace().collect::<Vec<_>>())
        .collect();
    let [analyze, receipts, explain] = words.as_slice() else {
        unreachable!()
    };
    // Do not execute arbitrary arguments from a modified guide.
    if analyze
        != &[
            "veryn",
            "analyze",
            "fixtures/ts/cp01_workspace_family",
            "--format",
            "json",
            ">",
            "report.json",
        ]
        || receipts != &["veryn", "receipts", "report.json"]
        || !matches!(explain.as_slice(), ["veryn", "explain", "report.json", _])
    {
        return Err("unexpected example command".into());
    }
    let prefix = explain[3];
    let exits = prose
        .split_once("## Exit codes\n")
        .ok_or("missing exit codes")?
        .1;
    let code = |reason: &str| -> Result<i32, String> {
        let line = exits
            .lines()
            .find(|line| line.starts_with("- `") && line.contains(reason))
            .ok_or_else(|| format!("missing exit bullet: {reason}"))?;
        between(line, "- `", "`:")?
            .parse()
            .map_err(|_| "invalid exit code".into())
    };
    let success = code("displayed the report or obligation")?;
    let invalid = code("file, report schema, required fields or obligation ID")?;
    let usage = code("command arguments and `--max-groups` range")?;
    let flat = prose.split_whitespace().collect::<Vec<_>>().join(" ");
    let first = between(&flat, "The first group points to `", "`")?;
    let selected = between(&flat, "different obligation, `", "`")?;
    let state = between(&flat, "whose state is `", "`")?;
    let minimum = number(between(
        &flat,
        "prefix with at least ",
        " characters after `b3:`",
    )?)?;
    let digits = prefix.strip_prefix("b3:").ok_or("missing b3: prefix")?;
    if digits.len() != minimum
        || digits.is_empty()
        || !digits.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return Err("prefix length or encoding".into());
    }
    let dir = scratch();
    let report = dir.join("report.json");
    let raw = run(&analyze[1..5], &report, 0, "analyze")?;
    fs::write(&report, &raw).unwrap();
    let groups = run(&receipts[1..], &report, success, "receipts")?;
    let detail = run(&explain[1..], &report, success, "example prefix")?;
    if groups
        .lines()
        .nth(1)
        .and_then(|line| line.rsplit_once(" in "))
        .map(|(_, name)| name)
        != Some(first)
    {
        return Err(format!("first group function: {groups}"));
    }
    let root = detail
        .lines()
        .find_map(|line| line.strip_prefix("slice_root: "))
        .ok_or("missing slice root")?;
    let root: Value = serde_json::from_str(root).map_err(|e| e.to_string())?;
    if root["qualified_symbol"] != selected || first == selected {
        return Err(format!("selected function: {root}"));
    }
    if !detail
        .lines()
        .any(|line| line.strip_prefix("state: ") == Some(state))
        || !groups
            .lines()
            .zip(groups.lines().skip(1))
            .any(|(header, site)| {
                header.split_whitespace().nth(1) == Some(state)
                    && site
                        .rsplit_once(" in ")
                        .is_some_and(|(_, name)| name == selected)
            })
    {
        return Err(format!("selected state: {detail}\n{groups}"));
    }
    run(
        &["explain", "report.json", &prefix[..prefix.len() - 1]],
        &report,
        invalid,
        "short prefix",
    )?;
    let low = number(between(&flat, "accepts integers from ", " through")?)?;
    let high = number(between(&flat, " through ", ".")?)?;
    for (limit, expected) in [
        (low, success),
        (high, success),
        (low.checked_sub(1).ok_or("lower limit")?, usage),
        (high.checked_add(1).ok_or("upper limit")?, usage),
    ] {
        run(
            &[
                "receipts",
                "report.json",
                "--max-groups",
                &limit.to_string(),
            ],
            &report,
            expected,
            &format!("max-groups {limit}"),
        )?;
    }
    run(
        &receipts[1..],
        &dir.join("missing.json"),
        invalid,
        "missing report",
    )?;
    run(
        &["explain", "report.json", "b3:ffffffffffffffff"],
        &report,
        invalid,
        "unknown ID",
    )?;
    let mut doc: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    let other = dir.join("other.json");
    let mut bad = doc.clone();
    bad.as_object_mut().unwrap().remove("obligations");
    fs::write(&other, bad.to_string()).unwrap();
    run(&receipts[1..], &other, invalid, "required field")?;
    bad = doc.clone();
    bad["schema"] = json!("other");
    fs::write(&other, bad.to_string()).unwrap();
    run(&receipts[1..], &other, invalid, "unsupported schema")?;
    let project = run(
        &["analyze", "fixtures/universal/mixed", "--format", "json"],
        &other,
        0,
        "project report",
    )?;
    let project_doc: Value = serde_json::from_str(&project).map_err(|e| e.to_string())?;
    if project_doc["schema"] != between(&flat, "Project reports (`", "`)")? {
        return Err(format!("project schema: {}", project_doc["schema"]));
    }
    fs::write(&other, project).unwrap();
    run(&receipts[1..], &other, invalid, "project report")?;
    let count = number(between(&flat, "shows up to ", " groups")?)?;
    let sites = number(between(&flat, " groups and ", " example sites per group")?)?;
    let rows = doc["obligations"]
        .as_array_mut()
        .ok_or("missing obligations")?;
    let template = rows.first().ok_or("empty report")?.clone();
    rows.clear();
    for group in 0..9 {
        for site in 0..5 {
            let mut row = template.clone();
            row["id"] = json!(format!("b3:{:064x}", rows.len()));
            row["site"]["callee_hint"] = json!(format!("callee{group}"));
            row["slice_root"]["qualified_symbol"] = json!(format!("example{group}_{site}"));
            rows.push(row);
        }
    }
    fs::write(&other, doc.to_string()).unwrap();
    let out = run(&receipts[1..], &other, success, "expanded report")?;
    let mut shown = Vec::new();
    for line in out.lines() {
        if line.contains(" obligation(s)") && line.starts_with(|c: char| c.is_ascii_digit()) {
            shown.push(0);
        } else if line.contains(" in example") {
            *shown.last_mut().ok_or("site without group")? += 1;
        }
    }
    if count >= 9
        || shown.len() != count
        || !out.contains(&format!("+ {} more group(s)", 9 - count))
    {
        return Err(format!("group cap: {out}"));
    }
    if shown.iter().any(|&n| n != sites) {
        return Err(format!("site cap: {out}"));
    }
    Ok(())
}

#[test]
fn receipts_guide_matches_cli() {
    check(&guide()).unwrap();
}

#[test]
fn receipts_guide_rejects_drift() {
    // The markers below use LF, so the variants start from LF text.
    let text = guide().replace("\r\n", "\n");
    for (from, to, reason) in [
        (
            "Unknown:DynamicCall",
            "Unknown:OpaqueCall",
            "selected state",
        ),
        ("renameWrongResource", "renameJoin", "first group function"),
        ("renameDynamic", "renameJoin", "selected function"),
        ("through 50", "through 60", "max-groups 60"),
        ("b3:0eff03c9", "b3:0eff03c8", "example prefix"),
        ("seven groups", "eight groups", "group cap"),
        ("three example sites", "seven example sites", "site cap"),
        ("```sh", "````sh", "complete three-command"),
    ] {
        let err = check(&text.replacen(from, to, 1)).unwrap_err();
        assert!(err.contains(reason), "{from}: {err}");
    }
    let hidden = text
        .replace("```sh", "<!--\n```sh")
        .replace("b3:0eff03c9\n```", "b3:0eff03c9\n```\n-->");
    assert!(
        check(&hidden)
            .unwrap_err()
            .contains("complete three-command")
    );
    let swapped = text
        .replace("- `2`:", "- `X`:")
        .replace("- `64`:", "- `2`:")
        .replace("- `X`:", "- `64`:");
    let err = check(&swapped).unwrap_err();
    assert!(err.contains("short prefix: expected exit 64"), "{err}");
}

#[test]
fn receipts_guide_reads_shell_fence() {
    // The markers below use LF, so the variants start from LF text.
    let text = guide().replace("\r\n", "\n");
    let (before, rest) = text.split_once("```sh\n").unwrap();
    let (body, after) = rest.split_once("\n```\n").unwrap();
    let original = visible(&text).unwrap();
    assert_eq!(original.1.len(), 3);
    let mut cases = Vec::new();
    for spaces in 0..6 {
        let pad = " ".repeat(spaces);
        let complete = spaces < 4;
        cases.push((
            complete,
            format!("opening fence indented by {spaces}"),
            format!("{pad}```sh"),
            "```".to_owned(),
        ));
        cases.push((
            complete,
            format!("closing fence indented by {spaces}"),
            "```sh".into(),
            format!("{pad}```"),
        ));
        cases.push((
            complete,
            format!("both fences indented by {spaces}"),
            format!("{pad}```sh"),
            format!("{pad}```"),
        ));
    }
    for (complete, case, open, close) in [
        (true, "closing fence of four", "```sh", "````"),
        (true, "closing fence of five", "```sh", "`````"),
        (true, "space after the closing fence", "```sh", "```  "),
        (true, "tilde fences", "~~~sh", "~~~~"),
        (false, "closing fence of two", "```sh", "``"),
        (
            false,
            "closing fence shorter than the opening one",
            "````sh",
            "```",
        ),
        (false, "closing fence of tildes", "```sh", "~~~"),
        (false, "text after the closing fence", "```sh", "``` end"),
        (false, "closing fence indented by a tab", "```sh", "\t```"),
    ] {
        cases.push((complete, case.into(), open.into(), close.into()));
    }
    let mut wrong = Vec::new();
    for (complete, case, open, close) in cases {
        let changed = format!("{before}{open}\n{body}\n{close}\n{after}");
        match visible(&changed) {
            Ok(found) if complete && found == original => {}
            Err(error) if !complete && error.contains("complete three-command") => {}
            result => wrong.push(format!(
                "{case}: {:?}",
                result.map(|(_, commands)| commands)
            )),
        }
    }
    assert!(wrong.is_empty(), "wrong result: {wrong:#?}");
}
