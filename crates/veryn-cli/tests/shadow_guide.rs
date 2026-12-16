use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn guide() -> String {
    fs::read_to_string(root().join("docs/shadow.md")).unwrap()
}

fn temp() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    loop {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "shadow-guide-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::create_dir(&path) {
            Ok(()) => return path,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("{e}"),
        }
    }
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_veryn"))
        .current_dir(root())
        .args(args)
        .output()
        .unwrap()
}

fn between<'a>(s: &'a str, start: &str, end: &str) -> Result<&'a str, String> {
    s.split_once(start)
        .and_then(|(_, rest)| rest.split_once(end))
        .map(|(value, _)| value)
        .ok_or_else(|| format!("missing {start} ... {end}"))
}

// Keep prose separate from code: a table inside an example is not the field table.
#[derive(Default)]
struct Guide {
    prose: String,
    blocks: BTreeMap<String, String>,
}

fn visible(text: &str) -> Result<Guide, String> {
    let mut guide = Guide::default();
    let mut lines = text.lines();
    let mut hidden = false;
    while let Some(line) = lines.next() {
        if !hidden && let Some(lang) = line.strip_prefix("```") {
            let mut block = String::new();
            loop {
                let next = lines
                    .next()
                    .ok_or_else(|| format!("unclosed {lang} fence"))?;
                if next == "```" {
                    break;
                }
                block.push_str(next);
                block.push('\n');
            }
            guide.blocks.entry(lang.to_owned()).or_insert(block);
            continue;
        }
        let mut rest = line;
        loop {
            if hidden {
                let Some((_, tail)) = rest.split_once("-->") else {
                    break;
                };
                hidden = false;
                rest = tail;
            } else if let Some((before, tail)) = rest.split_once("<!--") {
                guide.prose.push_str(before);
                hidden = true;
                rest = tail;
            } else {
                guide.prose.push_str(rest);
                break;
            }
        }
        guide.prose.push('\n');
    }
    Ok(guide)
}

fn check_fields(prose: &str, doc: &Value) -> Result<(), String> {
    let table = between(prose, "| Field or rule | Meaning |\n", "\n\n")?;
    let mut fields = BTreeMap::new();
    for line in table.lines() {
        let Some(row) = line.strip_prefix("| `") else {
            continue;
        };
        let (name, meaning) = row.split_once("` | ").ok_or("invalid field row")?;
        if fields.insert(name, meaning).is_some() {
            return Err(format!("duplicate field {name}"));
        }
    }
    let prs = doc["prs"].as_array().ok_or("missing PRs")?;
    if prs.is_empty() || doc["total"]["prs"] != prs.len() {
        return Err("PR count".into());
    }
    for (total, row) in prs
        .iter()
        .map(|pr| (false, pr))
        .chain([(true, &doc["total"])])
    {
        let object = row.as_object().ok_or("missing count object")?;
        for &key in fields.keys() {
            let expected = match key {
                "diff" => !total,
                "incomplete_diffs" | "paths_disjoint" => total,
                _ => true,
            };
            if object.contains_key(key) != expected {
                return Err(format!("field level: {key}"));
            }
        }
        for (key, value) in object {
            // The table describes the tally, not the size of the PR array.
            if (value.is_number() || key == "diff" || key == "paths_disjoint")
                && !(total && key == "prs")
                && !fields.contains_key(key.as_str())
            {
                return Err(format!("missing row for {key}"));
            }
        }
    }
    Ok(())
}

fn check(guide: &str) -> Result<(), String> {
    let Guide { prose, blocks } = visible(guide)?;
    let commands: Vec<_> = blocks
        .get("sh")
        .ok_or("missing sh block")?
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>())
        .collect();
    let [summary, json_args] = commands.as_slice() else {
        return Err("expected two commands".into());
    };
    let ["veryn", "shadow", fixture, "--bot", bot] = summary.as_slice() else {
        return Err("summary command".into());
    };
    if json_args != &[summary.as_slice(), &["--format", "json"]].concat() {
        return Err("JSON command".into());
    }
    if !fixture.starts_with("fixtures/shadow/") || fixture.contains("..") {
        return Err("fixture path".into());
    }
    let success = run(&summary[1..]);
    let output = run(&json_args[1..]);
    if !success.status.success() || !output.status.success() {
        return Err("sample exit".into());
    }
    let doc: Value = serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
    if doc["schema"] != between(&prose, "JSON (`", "`)")? {
        return Err("schema".into());
    }
    check_fields(&prose, &doc)?;

    let dir = temp();
    let path = dir.to_str().unwrap();
    let failure = run(&["shadow", path, "--bot", bot]);
    let invalid = run(&["shadow", path]);
    let exits = prose.split_once("## Exit codes\n").ok_or("exit section")?.1;
    for (description, output, expected) in [
        ("The command wrote the tally", &success, 0),
        ("An input or output error occurred", &failure, 1),
        ("The arguments were invalid", &invalid, 64),
    ] {
        let line = exits
            .lines()
            .find(|s| s.starts_with("- `") && s.contains(description))
            .ok_or("exit description")?;
        let code = between(line, "- `", "`: ")?;
        if output.status.code() != Some(expected) || code != expected.to_string() {
            return Err(format!(
                "exit {expected}: guide {code}, program {}",
                output.status
            ));
        }
    }
    if !failure.stdout.is_empty() {
        return Err("partial tally".into());
    }

    let example = blocks.get("json").ok_or("missing JSON example")?;
    let sentence = prose.split_whitespace().collect::<Vec<_>>().join(" ");
    let hit = between(
        &sentence,
        "This comment matches a finding on line ",
        " of `",
    )?;
    let file = between(&sentence, " of `", "` in the same PR.")?;
    let miss = between(&sentence, "A finding on line ", " does not match")?;
    let rule = between(&prose, "| `diff` | First applicable status: ", ". |")?;
    let mut statuses = Vec::new();
    for clause in rule.split(", ") {
        let status = between(clause, "`", "`")?;
        let condition = clause.replace(&format!("`{status}`"), "{}");
        statuses.push((status, condition));
    }
    if statuses.len() != 4 {
        return Err("diff status list".into());
    }
    let mut report: Value = serde_json::from_slice(
        &fs::read(root().join(fixture).join("pr-1/veryn-diff.json")).unwrap(),
    )
    .unwrap();
    let mut expected = Vec::new();
    for comparable in [false, true] {
        for policy in [true, false] {
            for complete in [false, true] {
                let index = expected.len();
                let line = if index % 2 == 0 { hit } else { miss };
                let pr = dir.join(index.to_string());
                fs::create_dir(&pr).unwrap();
                report["comparable"] = json!(comparable);
                report["policy_changed"] = json!(policy);
                report["policy_attention"] = json!(policy);
                report["complete"] = json!(complete);
                report["entries"][0]["head"]["at"] = json!(format!("{file}:{line}:1"));
                fs::write(pr.join("veryn-diff.json"), report.to_string()).unwrap();
                fs::write(pr.join("bot-comments.json"), example).unwrap();
                let mut selected = None;
                for (word, condition) in &statuses {
                    let applies = match condition.as_str() {
                        "{} if `comparable` is false" => !comparable,
                        "{} if the policy changed" => policy,
                        "{} if `complete` is false" => !complete,
                        "otherwise {}" => true,
                        _ => return Err(format!("diff condition: {condition}")),
                    };
                    if applies {
                        selected = Some(*word);
                        break;
                    }
                }
                expected.push((line, selected.ok_or("no applicable status")?));
            }
        }
    }
    // Two findings for one comment distinguish the two "both" rows.
    let pair = dir.join("pair");
    fs::create_dir(&pair).unwrap();
    report["entries"][0]["head"]["at"] = json!(format!("{file}:{hit}:1"));
    let mut other = report["entries"][0].clone();
    other["id"] = json!("other");
    report["entries"].as_array_mut().unwrap().push(other);
    fs::write(pair.join("veryn-diff.json"), report.to_string()).unwrap();
    fs::write(pair.join("bot-comments.json"), example).unwrap();
    let result = run(&["shadow", path, "--bot", bot, "--format", "json"]);
    if !result.status.success() {
        return Err(format!(
            "example: {}",
            String::from_utf8_lossy(&result.stderr)
        ));
    }
    let tally: Value = serde_json::from_slice(&result.stdout).map_err(|e| e.to_string())?;
    let pair = &tally["prs"][expected.len()];
    for (i, (line, status)) in expected.into_iter().enumerate() {
        let pr = &tally["prs"][i];
        if pr["diff"] != status {
            return Err(format!("diff order: {status} vs {}", pr["diff"]));
        }
        if pr["findings"] != 1
            || pr["bot_comments"] != 1
            || pr["entries"][0]["matched_comments"] != usize::from(i % 2 == 0)
        {
            return Err(format!("example match on line {line}"));
        }
    }
    for (meaning, count) in [
        ("Findings with at least one matching bot comment.", 2),
        ("Placed bot comments with at least one matching finding.", 1),
    ] {
        let row = prose
            .lines()
            .find(|row| row.ends_with(&format!("| {meaning} |")))
            .ok_or_else(|| format!("missing definition: {meaning}"))?;
        let key = between(row, "| `", "` |")?;
        if pair[key] != count {
            return Err(format!("wrong definition for {key}"));
        }
    }
    Ok(())
}

#[test]
fn documented_shadow() {
    check(&guide()).unwrap();
}

#[test]
fn rejects_incorrect_shadow_guide() {
    let text = guide();
    let swap = |a: &str, b: &str| {
        text.replace(a, "PLACEHOLDER")
            .replace(b, a)
            .replace("PLACEHOLDER", b)
    };
    for (changed, reason) in [
        (
            text.replace("`veryn_only`", "`renamed`"),
            "field level: renamed",
        ),
        (
            swap("`findings_both`", "`comments_both`"),
            "wrong definition",
        ),
        (swap("line 5", "line 7"), "example match on line 7"),
        (swap("`not_comparable`", "`policy_changed`"), "diff order"),
        (text.replace("- `1`:", "- `2`:"), "exit 1"),
        (
            text.replace("```json", "<!--\n```json")
                .replace("This comment", "-->\nThis comment"),
            "missing JSON example",
        ),
        (text.replace("]\n```", "]\n``"), "unclosed json fence"),
    ] {
        let error = check(&changed).unwrap_err();
        assert!(error.contains(reason), "{reason}: {error}");
    }
}
