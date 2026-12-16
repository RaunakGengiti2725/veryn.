#[path = "support/guide.rs"]
mod guide;

use guide::{hidden, indent, paragraphs};
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
    time::SystemTime,
};

const GUIDE: &str = include_str!("../../../docs/policy-entrypoints.md");

fn blocks(guide: &str, title: &str) -> Vec<String> {
    let mut body = String::new();
    let mut fence = None;
    let mut comment = false;
    let mut code = Vec::new();
    for (number, line) in guide.lines().enumerate() {
        let text = line.trim();
        let block = indent(line) < 4;
        if let Some((mark, len, example)) = fence {
            if block && text.len() >= len && text.chars().all(|c| c == mark) {
                if example {
                    body.push_str(&format!("\n\0example: {}\n", code.join("\0")));
                }
                code.clear();
                body.push('\n');
                fence = None;
            } else {
                code.push(line);
            }
            continue;
        }
        if comment || (block && text.starts_with("<!--")) {
            comment = !text.contains("-->");
            body.push('\n');
            continue;
        }
        let len = text.chars().take_while(|c| text.starts_with(*c)).count();
        if block && len >= 3 && text.starts_with(['~', '`']) {
            fence = Some((
                text.chars().next().unwrap(),
                len,
                text[len..].trim() == "toml",
            ));
            body.push('\n');
        } else if block && text.starts_with('|') {
            body.push_str(&format!("\n|{number}{text}\n\n"));
        } else if block {
            body.push_str(line);
            body.push('\n');
        } else {
            body.push('\n');
        }
    }
    paragraphs(&body, title)
}

struct Project(PathBuf);

impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

impl Project {
    fn new(file: &str, source: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "entrypoint-guide-{}-{nonce}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let path = root.join(file);
        let parent = path.parent().unwrap();
        fs::create_dir_all(parent).unwrap();
        fs::write(parent.join("b.ts"), "export function save(item) {}\n").unwrap();
        fs::write(path, source).unwrap();
        Self(root)
    }

    fn run(&self, rule: &str) -> Output {
        let policy = format!(
            r#"schema_version = 0
{rule}
[[sink]]
callee = {{ import = "./b", name = "save" }}
action = "save"
resource = "arg:0"
"#
        );
        fs::write(self.0.join("policy.toml"), policy).unwrap();
        Command::new(env!("CARGO_BIN_EXE_veryn"))
            .current_dir(&self.0)
            .args(["analyze", ".", "--format", "json"])
            .output()
            .unwrap()
    }

    fn states(&self, rule: &str, expected: &[(String, Value)]) -> Result<(), String> {
        let out = self.run(rule);
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned());
        }
        let report: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
        let rows = report["obligations"]
            .as_array()
            .ok_or("missing obligations")?;
        if rows.len() != expected.len() {
            return Err(format!(
                "expected {} sinks, got {}",
                expected.len(),
                rows.len()
            ));
        }
        for (at, state) in expected {
            let row = rows
                .iter()
                .find(|row| row["site"]["at"] == *at)
                .ok_or_else(|| format!("missing {at}"))?;
            if row["state"] != *state {
                return Err(format!("{at}: expected {state}, got {}", row["state"]));
            }
        }
        Ok(())
    }
}

const TITLE: &str = "Policy entrypoints";
const KEYS: &str = "An `[[entrypoint]]` rule names the function whose sinks get obligations, with `match = { file, export }` or `match = { file, symbol }`.";
const ONLY: &str = "The key is allowed only together with `symbol`.";
const NONE: &str = "A value that names no function matches nothing, so the sinks stay outside every entrypoint and are `Unknown`.";
const ORDER: &str = "The disambiguator is the function's ordinal in source order among siblings with the same symbol, so adding a sibling handler before it shifts every later ordinal.";

fn check(guide: &str) -> Result<(), String> {
    let guide = &format!("#{guide}");
    let text = paragraphs(guide, TITLE).join(" ");
    for sentence in [
        KEYS,
        "Sibling closures share one qualified symbol: every anonymous handler inside `registerRoutes` is `registerRoutes::<anon>`.",
        "A `symbol` that names more than one function gives `Unknown` (UnsupportedResolution) for each of them.",
        "To name one sibling, add its `disambiguator`, a non-negative integer:",
        ONLY,
        NONE,
        ORDER,
        "Recheck these rules after such an edit.",
    ] {
        if text.matches(sentence).count() != 1 {
            return Err(format!("expected once: {sentence}"));
        }
    }
    let body = blocks(guide, TITLE);
    let examples: Vec<_> = body
        .iter()
        .filter_map(|s| s.strip_prefix("\0example: "))
        .collect();
    let [example] = examples.as_slice() else {
        return Err("expected one TOML block".into());
    };
    let rule = example.replace('\0', "\n");
    let lines: Vec<_> = rule.lines().collect();
    let ["[[entrypoint]]", matcher, "principal = \"param:0\""] = lines.as_slice() else {
        return Err("entrypoint keys".into());
    };
    let (file, rest) = matcher
        .strip_prefix("match = { file = \"")
        .and_then(|m| m.split_once("\", symbol = \""))
        .ok_or("match keys")?;
    if file != "src/routes/a.ts" {
        return Err("example file".into());
    }
    let (symbol, number) = rest
        .split_once("\", disambiguator = ")
        .ok_or("disambiguator key")?;
    if symbol != "registerRoutes::<anon>" {
        return Err("example symbol".into());
    }
    let ordinal = number
        .strip_suffix(" }")
        .and_then(|n| n.parse::<usize>().ok())
        .ok_or("ordinal")?;
    if ordinal != 1 {
        return Err("example ordinal".into());
    }
    let name = symbol.strip_suffix("::<anon>").unwrap();
    let cause = text
        .split_once("gives `Unknown` (")
        .unwrap()
        .1
        .split_once(')')
        .unwrap()
        .0;
    let selected = json!({"Resolved":"StaticCandidate"});
    let outside = json!({"Unknown":["InterproceduralNotSupported"]});
    let ambiguous = json!({"Unknown":[cause]});
    let header = format!("import {{ save }} from \"./b\";\nexport function {name}(router) {{\n");
    // Distinct columns identify the original siblings even after an insertion.
    let handler = |arg: &str| format!("  router.add((user,{arg}) => {{ save({arg}); }});\n");
    let source = format!("{header}{}{}}}\n", handler("first"), handler("second"));
    let expected = |source: &str, states: &[&Value]| {
        let sites: Vec<_> = source
            .lines()
            .enumerate()
            .filter_map(|(i, line)| {
                line.find("save(")
                    .map(|col| format!("{file}:{}:{}", i + 1, col + 1))
            })
            .collect();
        assert_eq!(sites.len(), states.len());
        sites
            .into_iter()
            .zip(states.iter().map(|s| (*s).clone()))
            .collect::<Vec<_>>()
    };
    let project = Project::new(file, &source);
    let key = format!(", disambiguator = {ordinal}");
    let bare = rule.replace(&key, "");
    project.states(&rule, &expected(&source, &[&outside, &selected]))?;
    project.states(
        &rule.replace(&key, ", disambiguator = 0"),
        &expected(&source, &[&selected, &outside]),
    )?;
    project.states(&bare, &expected(&source, &[&ambiguous, &ambiguous]))?;
    project.states(
        &rule.replace(&key, ", disambiguator = 9"),
        &expected(&source, &[&outside, &outside]),
    )?;
    let export = |rule: &str| {
        rule.replace(
            &format!("symbol = \"{symbol}\""),
            &format!("export = \"{name}\""),
        )
    };
    for invalid in [export(&rule), rule.replace(&key, ", disambiguator = -1")] {
        let out = project.run(&invalid);
        if out.status.code() != Some(1)
            || !out.stdout.is_empty()
            || !String::from_utf8_lossy(&out.stderr).contains("disambiguator")
        {
            return Err(format!("expected policy rejection: {out:?}"));
        }
    }
    let shifted = source.replacen(&header, &format!("{header}{}", handler("newItem")), 1);
    Project::new(file, &shifted)
        .states(&rule, &expected(&shifted, &[&outside, &selected, &outside]))?;
    let direct = format!("{header}  save(router);\n}}\n");
    Project::new(file, &direct).states(&export(&bare), &expected(&direct, &[&selected]))
}

#[test]
fn entrypoints_match_guide() {
    check(GUIDE).unwrap();
    check(&GUIDE.replace("\r\n", "\n").replace('\n', "\r\n")).unwrap();
}

#[test]
fn entrypoints_reject_drift() {
    let guide = GUIDE.replace("\r\n", "\n");
    let reject = |changed: String, reason: &str| {
        let err = check(&changed).unwrap_err();
        assert!(err.contains(reason), "{err}, expected {reason}");
    };
    for (old, new, reason) in [
        ("UnsupportedResolution", "DynamicCall", "for each"),
        ("for each", "for none", "for each"),
        ("gives `Unknown`", "gives `Conflict`", "for each"),
        ("allowed only together", "also allowed without", ONLY),
        ("names no function", "names a function", NONE),
        ("are `Unknown`", "are `Conflict`", NONE),
        ("shifts every", "does not shift any", ORDER),
        ("non-negative", "negative", "non-negative"),
        ("disambiguator = 1", "disambiguator = 0", "example ordinal"),
        ("file, export }", "file, export, alias }", KEYS),
        ("src/routes/a.ts", "src/routes/b.ts", "example file"),
        (
            "`registerRoutes::<anon>`",
            "`registerRoutes::other`",
            "Sibling closures",
        ),
        (
            "\"registerRoutes::<anon>\"",
            "\"registerRoutes::other\"",
            "example symbol",
        ),
        ("`[[entrypoint]]`", "`[[other]]`", KEYS),
        ("\n[[entrypoint]]", "\n[[other]]", "entrypoint keys"),
        ("param:0", "param:1", "entrypoint keys"),
        (
            "inside `registerRoutes`",
            "inside `register`",
            "Sibling closures",
        ),
        ("A `symbol` that", "An `export` that", "for each"),
        ("together with `symbol`", "together with `export`", ONLY),
        ("symbol = \"", "export = \"", "match keys"),
        (
            "add its `disambiguator`",
            "add its `ordinal`",
            "non-negative",
        ),
        ("disambiguator = 1", "ordinal = 1", "disambiguator key"),
    ] {
        reject(guide.replacen(old, new, 1), reason);
    }
    reject(
        guide.replace(
            "file, export }` or `match = { file, symbol",
            "file, symbol }` or `match = { file, export",
        ),
        KEYS,
    );
    let start = guide.find("```toml").unwrap();
    let end = guide[start..].find("\n```").unwrap() + start + 4;
    let block = &guide[start..end];
    for replacement in hidden(block) {
        reject(
            format!("{}\n\n{replacement}", guide.replace(block, "")),
            "expected one TOML block",
        );
    }
    for replacement in hidden(&format!(
        "{ONLY} {NONE} {ORDER} Recheck these rules after such an edit."
    )) {
        reject(format!("{}\n\n{replacement}", &guide[..end]), ONLY);
    }
}
