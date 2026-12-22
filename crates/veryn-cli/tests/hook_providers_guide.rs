#[path = "support/guide.rs"]
mod guide;

use guide::{blocks, hidden, paragraphs};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, SystemTime},
};

const GUIDE: &str = include_str!("../../../docs/hooks.md");
const KEY: &str = "VERYN_HOOK_RECIPES";

struct Project(PathBuf);
impl Project {
    fn new(basic: bool) -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "veryn-provider-guide-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        if basic {
            for name in ["a.ts", "b.ts", "policy.toml"] {
                fs::copy(Path::new("tests/data/basic").join(name), dir.join(name)).unwrap();
            }
        }
        Self(dir.canonicalize().unwrap())
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn command() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_veryn"));
    cmd.env_remove(KEY);
    cmd
}
fn send(provider: &str, input: &[u8]) -> Output {
    let mut cmd = command();
    let mut child = cmd
        .args(["hook", provider])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

/// The data rows of the only table in `section`. The rows must be on consecutive
/// lines, with a blank line above the header and below the last row.
fn table(guide: &str, section: &str, columns: &[&str]) -> Result<Vec<Vec<String>>, String> {
    let mut rows = Vec::new();
    let mut numbers: Vec<usize> = Vec::new();
    for line in blocks(guide, section).iter().filter(|s| s.starts_with('|')) {
        let mut cells: Vec<_> = line
            .strip_prefix('|')
            .and_then(|s| s.strip_suffix('|'))
            .ok_or_else(|| format!("{section} row: {line}"))?
            .split('|')
            .map(|s| s.trim().to_owned())
            .collect();
        numbers.push(cells.remove(0).parse().unwrap());
        if cells.len() != columns.len() {
            return Err(format!("{section} row: {line}"));
        }
        rows.push(cells);
    }
    if rows.len() < 3 || rows[0] != columns || !rows[1].iter().all(|s| s == "---") {
        return Err(format!("{section} table"));
    }
    if numbers.windows(2).any(|pair| pair[0] + 1 != pair[1]) {
        return Err(format!("{section} rows are not consecutive"));
    }
    let blank = |number: usize| {
        let line = guide.lines().nth(number).unwrap_or_default();
        line.trim_matches([' ', '\t', '\r']).is_empty()
    };
    if !blank(numbers[0] - 1) || !blank(numbers[numbers.len() - 1] + 1) {
        return Err(format!("{section} table needs a blank line on each side"));
    }
    Ok(rows.split_off(2))
}
fn require(ok: bool, label: &str) -> Result<(), String> {
    if ok { Ok(()) } else { Err(label.into()) }
}
const SECTION: &str = "Provider support";
fn providers(guide: &str) -> Result<(), String> {
    let rows = table(guide, SECTION, &["Provider", "Support", "Documentation"])?;
    let project = Project::new(false);
    let init = |name: &str| {
        command()
            .args(["hooks", "init", name, "--print", "--dir"])
            .arg(&project.0)
            .output()
            .unwrap()
    };
    let bad = init("unknown");
    require(bad.status.code() == Some(64), "unknown provider")?;
    let usage = String::from_utf8(bad.stderr).unwrap();
    let mut expected = usage
        .split_once("veryn hooks init <")
        .and_then(|(_, s)| s.split_once('>'))
        .ok_or("usage")?
        .0
        .split('|')
        .collect::<Vec<_>>();
    expected.sort_unstable();
    // Compare the names with the dispatch arms as well as the printed usage.
    let mut dispatch = include_str!("../src/hook.rs")
        .lines()
        .filter_map(|line| {
            line.trim()
                .strip_prefix("Some(\"")?
                .split_once("\") => Provider::")
                .map(|(name, _)| name)
        })
        .collect::<Vec<_>>();
    dispatch.sort_unstable();
    let mut names = Vec::new();
    for row in &rows {
        let name = match row[0].split_once("](").map(|p| p.0) {
            Some("[Claude Code") => "claude",
            Some("[Cursor Agents Window") => "cursor",
            Some("[Codex") => "codex",
            Some("[OpenCode") => "opencode",
            _ => return Err("provider name".into()),
        };
        names.push(name);
        let out = init(name);
        require(out.status.success(), "provider preview")?;
        if name == "opencode" {
            require(
                row[1] == "Project plugin runs `veryn check --for-agent` after edits.",
                "support wording",
            )?;
            require(
                out.stdout == include_bytes!("../src/hook/opencode.js"),
                "provider settings",
            )?;
            continue;
        }
        let settings: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
        let support = row[1].split('`').collect::<Vec<_>>();
        let hooks = match (name, support.as_slice()) {
            (
                "cursor",
                [
                    "Records ",
                    after,
                    " paths and delivers context at ",
                    post,
                    " for ",
                    tool,
                    ".",
                ],
            ) => {
                json!({(*after):[{"command":"veryn hook cursor"}],(*post):[{"matcher":tool,"command":"veryn hook cursor"}]})
            }
            (
                "claude",
                [
                    "Supported for ",
                    first,
                    " and ",
                    second,
                    " before and after the tool runs.",
                ],
            ) => {
                let group = json!([{"matcher":format!("{first}|{second}"),"hooks":[{"type":"command","command":"veryn hook claude"}]}]);
                json!({"PreToolUse":group,"PostToolUse":group})
            }
            ("codex", ["Supports ", tool, " before and after the tool runs."]) => {
                let group = json!([{"matcher":tool,"hooks":[{"type":"command","command":"veryn hook codex","timeout":5}]}]);
                json!({"PreToolUse":group,"PostToolUse":group})
            }
            _ => return Err("support wording".into()),
        };
        require(settings["hooks"] == hooks, "provider settings")?;
    }
    names.sort_unstable();
    require(names == expected && names == dispatch, "provider set")
}

// The entire response must be a context envelope, never a permission decision.
fn answer(provider: &str, event: Value) -> Result<Option<String>, String> {
    let out = send(provider, event.to_string().as_bytes());
    require(
        out.status.success() && out.stderr.is_empty(),
        &format!("{provider}: {out:?}"),
    )?;
    if out.stdout.is_empty() {
        return Ok(None);
    }
    let doc: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let (context, expected) = if provider == "cursor" {
        let text = &doc["additional_context"];
        (text, json!({"additional_context":text}))
    } else {
        let text = &doc["hookSpecificOutput"]["additionalContext"];
        (
            text,
            json!({"hookSpecificOutput":{"hookEventName":event["hook_event_name"],"additionalContext":text}}),
        )
    };
    require(doc == expected, "permission decision")?;
    Ok(Some(context.as_str().ok_or("context string")?.into()))
}
fn edit(root: &Path, file: &str) -> Value {
    json!({"hook_event_name":"afterFileEdit","workspace_roots":[root],"conversation_id":"one","file_path":root.join(file)})
}
fn delivery(roots: &[&Path], id: &str) -> Result<Option<String>, String> {
    answer(
        "cursor",
        json!({"hook_event_name":"postToolUse","workspace_roots":roots,"conversation_id":id,"tool_name":"Write","tool_input":{}}),
    )
}
fn patch(root: &Path, kind: &str, headers: &str) -> Result<Option<String>, String> {
    answer(
        "codex",
        json!({"hook_event_name":kind,"tool_name":"apply_patch","cwd":root,"tool_input":{"command":format!("*** Begin Patch\n{headers}\n*** End Patch")}}),
    )
}
fn codex() -> Result<(), String> {
    let project = Project::new(true);
    for kind in ["PreToolUse", "PostToolUse"] {
        for (header, brief) in [
            ("*** Update File: a.ts", true),
            ("*** Delete File: a.ts", false),
            ("*** Add File: a.ts", kind == "PostToolUse"),
            (
                "*** Update File: old.ts\n*** Move to: a.ts",
                kind == "PostToolUse",
            ),
        ] {
            let out = patch(&project.0, kind, header)?;
            require(
                if brief {
                    out.is_some_and(|s| s.ends_with("\"a.ts\""))
                } else {
                    out.is_none()
                },
                header,
            )?;
        }
    }
    Ok(())
}
fn multiple() -> Result<(), String> {
    let project = Project::new(false);
    let root = &project.0;
    fs::create_dir(root.join(".git")).unwrap();
    for file in fs::read_dir("../../fixtures/universal/mixed").unwrap() {
        let file = file.unwrap();
        fs::copy(file.path(), root.join(file.file_name())).unwrap();
    }
    let files = [
        "workflow.rb",
        "workflow.py",
        "workflow.rb",
        "workflow.go",
        "workflow.php",
        "Workflow.cs",
    ];
    let mut headers = Vec::new();
    for file in files {
        require(
            answer("cursor", edit(root, file))?.is_none(),
            "edit acknowledgement",
        )?;
        headers.push(format!("*** Update File: {file}"));
    }
    for result in [
        delivery(&[root], "one")?,
        patch(root, "PostToolUse", &headers.join("\n"))?,
    ] {
        let context = result.ok_or("multi-file delivery")?;
        let lines = context.lines().collect::<Vec<_>>();
        require(
            lines.len() == 4 && lines[3] == "(+2 more files not briefed)",
            "delivery count",
        )?;
        for (line, name) in lines.iter().zip([files[0], files[1], files[3]]) {
            require(line.ends_with(&format!("\"{name}\"")), "delivery order")?;
        }
    }
    Ok(())
}
fn invalid_git(root: &Path) -> Result<(), String> {
    let out = send("cursor", edit(root, "a.ts").to_string().as_bytes());
    require(
        out.status.success()
            && !out.stderr.is_empty()
            && out.stdout.is_empty()
            && !root.join(".git/veryn").exists(),
        "invalid git directory",
    )
}
fn cursor(hours: u64, limit: usize) -> Result<(), String> {
    let bad = Project::new(true);
    fs::write(bad.0.join(".git"), "gitdir: elsewhere").unwrap();
    invalid_git(&bad.0)?;
    #[cfg(unix)]
    {
        let link = Project::new(true);
        let outside = Project::new(false);
        std::os::unix::fs::symlink(&outside.0, link.0.join(".git")).unwrap();
        invalid_git(&link.0)?;
    }
    let first = Project::new(true);
    let second = Project::new(true);
    let roots = [first.0.as_path(), second.0.as_path()];
    let queue = |root: &Path| root.join(".git/veryn/hooks/cursor");
    // Use deterministic timestamps in the recorded names for ordering, and
    // filesystem modification times for expiration. Neither needs a sleep.
    let record = |root: &Path, stamp: usize| -> Result<PathBuf, String> {
        fs::create_dir(root.join(".git")).unwrap();
        require(
            answer("cursor", edit(root, "a.ts"))?.is_none(),
            "afterFileEdit context",
        )?;
        let mut files = fs::read_dir(queue(root)).map_err(|e| e.to_string())?;
        let path = files.next().ok_or("record")?.unwrap().path();
        require(
            files.next().is_none() && fs::read(&path).unwrap() == b"a.ts\n",
            "relative record",
        )?;
        let prefix = path
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .split('-')
            .next()
            .unwrap();
        let target = queue(root).join(format!("{prefix}-{stamp}-1.path"));
        fs::rename(path, &target).unwrap();
        Ok(target)
    };
    let a = record(roots[0], 2)?;
    let b = record(roots[1], 1)?;
    require(
        delivery(&roots, "two")?.is_none() && a.exists() && b.exists(),
        "conversation",
    )?;
    let delivered = || -> Result<bool, String> {
        Ok(delivery(&roots, "one")?.is_some_and(|s| s.ends_with("\"a.ts\"")))
    };
    require(delivered()? && a.exists() && !b.exists(), "oldest record")?;
    let tie = queue(roots[1]).join(a.file_name().unwrap());
    fs::write(&tie, b"a.ts\n").unwrap();
    require(delivered()? && !a.exists() && tie.exists(), "workspace tie")?;
    let age = |seconds| {
        fs::File::open(&tie)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(seconds))
            .unwrap()
    };
    age(hours * 3600 + 60);
    require(
        delivery(&roots, "one")?.is_none() && tie.exists(),
        "expired record",
    )?;
    age(hours * 3600 - 60);
    require(delivered()? && !tie.exists(), "eligible record")?;
    let prefix = a
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .split('-')
        .next()
        .unwrap();
    for i in 0..=limit {
        fs::write(
            queue(roots[0]).join(format!("{prefix}-{i}-1.path")),
            b"a.ts\n",
        )
        .unwrap();
    }
    require(
        delivered()?
            && fs::read_dir(queue(roots[0])).unwrap().count() == 1
            && delivered()?
            && !delivered()?,
        "record limit",
    )
}
fn check(guide: &str) -> Result<(), String> {
    providers(guide)?;
    let text = paragraphs(guide, SECTION).join(" ");
    let number = |left: &str, right: &str| {
        text.split_once(left)
            .and_then(|(_, s)| s.split_once(right))
            .and_then(|(n, _)| n.parse::<usize>().ok())
            .ok_or_else(|| format!("missing {left}"))
    };
    let hours = number("ignores records older than ", " hours")?;
    let limit = number("consumes up to ", " records per delivery.")?;
    require(hours == 24, "expiry hours")?;
    require(limit == 64, "record count")?;
    for clause in [
        "Cursor and Codex each analyze one project per delivery.",
        "They return briefs for up to three distinct files in order and count any remaining files.",
        "Neither hook approves or blocks edits.",
        "In the Agents Window format (version 1), `afterFileEdit` provides an absolute `file_path` but accepts no context.",
        "The hook records the relative path under `.git/veryn/hooks/cursor/` in the one matching `workspace_roots` directory.",
        "This requires a real `.git` directory, not a file or symlink.",
        "The next `postToolUse` for `Write` in the same `conversation_id` delivers `additional_context`.",
        "With multiple roots, the oldest eligible record selects the project.",
        "Ties go to the first root in workspace order.",
        "Other projects wait for later writes.",
        "It uses `cwd` as the project root.",
        "`PreToolUse` and `PostToolUse` identify `apply_patch` by `tool_name`",
        "Before the edit, it briefs existing update paths. Afterward, it also includes additions and move destinations.",
        "Delete headers never request a brief.",
        "The hook returns `hookSpecificOutput.additionalContext` for the given `hook_event_name`, without a permission decision.",
    ] {
        require(text.contains(clause), clause)?;
    }
    multiple()?;
    cursor(hours as u64, limit)?;
    codex()
}
#[test]
fn provider_guide() {
    check(GUIDE).unwrap();
}
#[test]
fn drift() {
    let guide = GUIDE.replace("\r\n", "\n");
    check(&guide.replace('\n', "\r\n")).unwrap();
    let reject = |copy: String, why: &str| {
        assert!(copy != guide, "missing anchor: {why}");
        for doc in [copy.replace('\n', "\r\n"), copy] {
            let err = check(&doc)
                .err()
                .unwrap_or_else(|| panic!("accepted {why}"));
            assert!(err.contains(why), "{why}: {err}");
        }
    };
    for (from, to, why) in [
        ("to three distinct", "to four distinct", "They return"),
        ("It uses `cwd`", "It ignores `cwd`", "It uses `cwd`"),
        (
            "Other projects wait for later\nwrites.",
            "Other projects are delivered at once.",
            "Other projects wait",
        ),
        ("24 hours", "48 hours", "expiry hours"),
        (
            ".git/veryn/hooks/cursor/",
            ".git/veryn/hooks/other/",
            "The hook records",
        ),
        (
            "briefs existing update paths",
            "ignores existing update paths",
            "Before the edit",
        ),
        (
            "and move destinations",
            "but not move destinations",
            "Before the edit",
        ),
        (
            "`Edit` and `Write` before",
            "`Read` and `Write` before",
            "provider settings",
        ),
        (
            "`PreToolUse` and `PostToolUse` identify",
            "`Other` and `PostToolUse` identify",
            "`PreToolUse`",
        ),
        (
            "`PreToolUse` and `PostToolUse` identify",
            "`PreToolUse` and `Other` identify",
            "`PreToolUse`",
        ),
        ("64 records", "32 records", "record count"),
        (
            "Delete headers never",
            "Delete headers always",
            "Delete headers",
        ),
        ("each analyze one", "each analyze two", "Cursor and Codex"),
        ("Neither hook", "Each hook", "Neither hook"),
        ("accepts no context", "accepts context", "In the Agents"),
        (
            "not a file or symlink",
            "or a file or symlink",
            "This requires",
        ),
        (
            "without a permission",
            "with a permission",
            "The hook returns",
        ),
        ("oldest eligible", "newest eligible", "With multiple"),
        ("first root", "last root", "Ties go"),
        (
            "same `conversation_id`",
            "different `conversation_id`",
            "The next",
        ),
        (
            "`afterFileEdit` provides",
            "`postToolUse` provides",
            "In the Agents",
        ),
        ("next `postToolUse`", "next `afterFileEdit`", "The next"),
        (
            "for `Write` in the same",
            "for `Read` in the same",
            "The next",
        ),
        ("identify `apply_patch`", "identify `other`", "`PreToolUse`"),
        (
            "Supports `apply_patch`",
            "Supports `other`",
            "provider settings",
        ),
        (
            "`Edit` and `Write` before",
            "`Edit` and `Read` before",
            "provider settings",
        ),
        ("for `Write`. |", "for `Read`. |", "provider settings"),
        (
            "it also\nincludes additions",
            "it never\nincludes additions",
            "Before the edit",
        ),
    ] {
        reject(guide.replacen(from, to, 1), why);
    }
    reject(
        guide.replace(
            "Records `afterFileEdit` paths and delivers context at `postToolUse`",
            "Records `postToolUse` paths and delivers context at `afterFileEdit`",
        ),
        "provider settings",
    );
    reject(
        guide.replace(
            "Project plugin runs `veryn check --for-agent`",
            "Project plugin runs `veryn check --json`",
        ),
        "support wording",
    );
    let plugin = guide
        .lines()
        .find(|l| l.starts_with("| [OpenCode]"))
        .unwrap();
    reject(guide.replace(&format!("{plugin}\n"), ""), "provider set");
    let row = guide.lines().find(|l| l.starts_with("| [Codex]")).unwrap();
    reject(guide.replace(row, &format!("{row}\n{row}")), "provider set");
    reject(guide.replace(&format!("{row}\n"), ""), "provider set");
    reject(
        guide.replace(
            row,
            &format!("{row}\n| [Other](local) | Unsupported | None |"),
        ),
        "provider name",
    );
    let table = guide
        .split("\n\n")
        .find(|p| p.starts_with("| Provider |"))
        .unwrap();
    for line in table.lines().take(2) {
        reject(
            guide.replace(line, &format!("{line}|")),
            "Provider support row",
        );
        reject(
            guide.replace(line, &format!("|{line}")),
            "Provider support row",
        );
    }
    for replacement in hidden(table) {
        reject(guide.replace(table, &replacement), "Provider support table");
    }
    for gap in [
        "\n",
        "text\n",
        "<!-- hidden -->\n",
        "    code\n",
        "```\n```\n",
    ] {
        reject(
            guide.replace(row, &format!("{gap}{row}")),
            "not consecutive",
        );
    }
    reject(
        guide.replace("\n\n| Provider |", "\n| Provider |"),
        "blank line",
    );
    reject(
        guide.replace(&format!("{row}\n\n"), &format!("{row}\n")),
        "blank line",
    );
}
