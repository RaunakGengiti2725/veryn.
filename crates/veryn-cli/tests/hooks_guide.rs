#[path = "support/guide.rs"]
mod guide;

use guide::{hidden, indent, paragraphs};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

const GUIDE: &str = include_str!("../../../docs/hooks.md");
const KEY: &str = "VERYN_HOOK_RECIPES";

struct Project(PathBuf);
impl Project {
    fn new(basic: bool) -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "veryn-hooks-guide-{}-{}",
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
fn send(provider: &str, input: &[u8], recipes: Option<&str>) -> Output {
    let mut cmd = command();
    if let Some(v) = recipes {
        cmd.env(KEY, v);
    }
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

fn blocks(guide: &str, title: &str, language: &str) -> Vec<String> {
    let mut body = String::new();
    let mut fence = None;
    let mut comment = false;
    let mut code: Vec<&str> = Vec::new();
    for (number, line) in guide.lines().enumerate() {
        let text = line.trim();
        let block = indent(line) < 4;
        if let Some((mark, len, example)) = fence {
            if block && text.len() >= len && text.chars().all(|c| c == mark) {
                if example {
                    body.push_str(&format!("\n\0example: {}\n", code.join("\x1f")));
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
                text[len..].trim() == language,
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
fn examples(guide: &str, title: &str, language: &str) -> Vec<String> {
    blocks(guide, title, language)
        .into_iter()
        .filter_map(|s| s.strip_prefix("\0example: ").map(str::to_owned))
        .collect()
}
fn slot<'a>(text: &'a str, left: &str, right: &str) -> Result<&'a str, String> {
    text.split_once(left)
        .and_then(|(_, s)| s.split_once(right))
        .map(|(s, _)| s)
        .ok_or_else(|| format!("missing {left}"))
}
fn require(ok: bool, label: &str) -> Result<(), String> {
    if ok { Ok(()) } else { Err(label.into()) }
}

fn setup(guide: &str, tools: &str, hook: &str) -> Result<(), String> {
    for (title, providers) in [
        ("Set up Claude Code", &["claude"][..]),
        ("Set up Cursor or Codex", &["cursor", "codex"][..]),
    ] {
        let text = paragraphs(guide, title).join(" ");
        let commands = examples(guide, title, "sh");
        // Count visible claims before extracting a path: the first claim
        // alone cannot rule out a contradictory second paragraph.
        let claims: &[&str] = if providers == ["claude"] {
            &["Setup creates "]
        } else {
            require(
                text.contains(
                    "The first command previews the JSON. The second creates the project file.",
                ),
                "preview order",
            )?;
            &["Cursor reads ", "Codex reads "]
        };
        let paths = text.split_whitespace().filter(|word| {
            word.contains('/')
                && word
                    .trim_end_matches(['`', '.', ',', ';'])
                    .ends_with(".json")
        });
        require(
            paths.count() == providers.len()
                && claims.iter().all(|claim| text.matches(claim).count() == 1),
            "unique settings path",
        )?;
        require(
            text.contains("Use `--dir <project>` to "),
            "directory option",
        )?;
        require(commands.len() == providers.len(), "command pairs")?;
        require(
            text.contains("If the file exists, setup prints the snippet and exits 1."),
            "existing exit",
        )?;
        for (&provider, pair) in providers.iter().zip(commands) {
            let (left, right) = match provider {
                "claude" => (
                    "Preview does not write files. Setup creates `",
                    "` only if absent.",
                ),
                "cursor" => ("Cursor reads `", "`."),
                _ => ("Codex reads `", "` in a trusted project."),
            };
            let name = slot(&text, left, right)?;
            let project = Project::new(false);
            let root = &project.0;
            let (preview, create) = pair.split_once('\x1f').ok_or("command pair")?;
            require(
                create == format!("veryn hooks init {provider}")
                    && preview == format!("{create} --print"),
                "setup command",
            )?;
            let run = |line: &str| {
                command()
                    .args(line.split_ascii_whitespace().skip(1))
                    .arg("--dir")
                    .arg(root)
                    .output()
                    .unwrap()
            };
            let out = run(preview);
            require(
                out.status.success() && fs::read_dir(root).unwrap().count() == 0,
                "preview",
            )?;
            let settings: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
            if provider == "claude" {
                let group = json!([{"matcher":tools,"hooks":[{"type":"command","command":hook}]}]);
                require(
                    settings["hooks"] == json!({"PreToolUse":group,"PostToolUse":group}),
                    "matched tools",
                )?;
            }
            require(run(create).status.success(), "create")?;
            let dir = root.join(format!(".{provider}"));
            let path = dir.join(if provider == "claude" {
                "settings.json"
            } else {
                "hooks.json"
            });
            require(
                root.join(name) == path
                    && fs::read_dir(root).unwrap().count() == 1
                    && fs::read_dir(dir).unwrap().count() == 1
                    && fs::read(&path).unwrap() == out.stdout,
                "settings path",
            )?;
            fs::write(&path, b"existing settings").unwrap();
            let again = run(create);
            require(
                again.status.code() == Some(1)
                    && again.stdout == out.stdout
                    && fs::read(path).unwrap() == b"existing settings",
                "existing settings",
            )?;
        }
    }
    Ok(())
}
fn event(root: &Path, file: &str) -> Value {
    json!({"hook_event_name":"PreToolUse","cwd":root,"tool_name":"Edit","tool_input":{"file_path":root.join(file)}})
}
fn context(out: Output) -> Result<String, String> {
    require(
        out.status.success() && out.stderr.is_empty(),
        &format!("context: {out:?}"),
    )?;
    let doc: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let text = doc["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .ok_or("context")?;
    require(
        doc == json!({"hookSpecificOutput":{"hookEventName":"PreToolUse","additionalContext":text}}),
        "permission decision",
    )?;
    Ok(text.into())
}
fn unavailable(out: Output) -> Result<(), String> {
    require(
        out.status.success() && out.stdout.is_empty() && !out.stderr.is_empty(),
        &format!("diagnostic: {out:?}"),
    )
}
fn check(guide: &str) -> Result<(), String> {
    let title = "What the agent receives";
    let text = paragraphs(guide, title).join(" ");
    let tools = slot(&text, "Both `", "` run `")?.replace("` and `", "|");
    let hook = slot(&text, "` run `", "`.")?;
    let counts = slot(
        &text,
        "counts line to ",
        " UTF-8 bytes before the advisory prefix.",
    )?
    .parse::<usize>()
    .map_err(|_| "counts limit")?;
    let fix = slot(&text, "Each `fix:` line fits in ", " UTF-8 bytes.")?
        .parse::<usize>()
        .map_err(|_| "fix limit")?;
    require(counts == 400, "counts limit")?;
    require(fix == 400, "fix limit")?;
    let cap = slot(&text, "hook shows up to ", " `StaticCandidate` recipes")?;
    require(cap == "three", "recipe count")?;
    require(
        slot(&text, "those beyond the ", "-line limit.")? == cap,
        "omission count",
    )?;
    let mib = slot(&text, "input over ", " MiB and missing policy")?;
    require(mib == "1", "input limit")?;
    // src/hook.rs starts the deadline before reading stdin.
    require(
        text.contains("The five-second limit includes reading and validating the input.")
            && include_str!("../src/hook.rs")
                .contains("let deadline = Instant::now() + Duration::from_secs(5);"),
        "deadline",
    )?;
    for clause in [
        "It rejects `..` and symbolic links along the relative path.",
        "A new file may have no pre-edit brief because it does not exist yet.",
        "The hook returns no permission decision.",
        "Set `VERYN_HOOK_RECIPES=1` in the hook environment to include the same fix recipes",
        "recipes in source order, breaking ties by obligation ID.",
        "A final count includes both overlong recipes and those beyond the three-line limit.",
        "uses the event's `cwd` as the project root.",
        "It accepts an absolute `tool_input.file_path` inside that root.",
        "Recipes are off by default. Unset the variable or set it to `0` to turn them off. Any other value, including an empty string, makes the brief unavailable.",
        "The hook exits 0 even when context is unavailable.",
        "Errors, unsupported events, input over 1 MiB and missing policy produce no context and a diagnostic on stderr. Incorrect command syntax exits 64.",
    ] {
        require(text.contains(clause), clause)?;
    }
    setup(guide, &tools, hook)?;
    let project = Project::new(true);
    let root = &project.0;
    let example = slot(
        &text,
        "For example, editing `",
        "` in the basic test project adds this context:",
    )?;
    require(example == "a.ts", "example file")?;
    let input = event(root, example).to_string();
    let run = |recipes| send("claude", input.as_bytes(), recipes);
    let line = context(run(None))?;
    require(
        examples(guide, title, "text") == [line.as_str()],
        "quoted context",
    )?;
    require(context(run(Some("0")))? == line, "disabled recipes")?;
    for value in ["", "2"] {
        unavailable(run(Some(value)))?;
    }
    let outside = Project::new(true);
    for path in [outside.0.join(example), PathBuf::from(example)] {
        let mut other = event(root, example);
        other["tool_input"]["file_path"] = json!(path);
        unavailable(send("claude", other.to_string().as_bytes(), None))?;
    }
    for file in ["x/../a.ts", "new.ts"] {
        let out = send("claude", event(root, file).to_string().as_bytes(), None);
        if file == "new.ts" {
            require(out.status.success() && out.stdout.is_empty(), "new file")?;
        } else {
            unavailable(out)?;
        }
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root, root.join("linked")).unwrap();
        unavailable(send(
            "claude",
            event(root, "linked/a.ts").to_string().as_bytes(),
            None,
        ))?;
    }
    let mut unsupported = event(root, "a.ts");
    unsupported["hook_event_name"] = json!("Other");
    unavailable(send("claude", unsupported.to_string().as_bytes(), None))?;
    let empty = Project::new(false);
    fs::write(empty.0.join("a.ts"), "export const n = 1;").unwrap();
    unavailable(send(
        "claude",
        event(&empty.0, "a.ts").to_string().as_bytes(),
        None,
    ))?;
    require(
        command()
            .args(["hook", "claude", "--wrong"])
            .output()
            .unwrap()
            .status
            .code()
            == Some(64),
        "syntax",
    )?;
    let mut padded = input.as_bytes().to_vec();
    padded.resize(mib.parse::<usize>().unwrap() * 1024 * 1024, b' ');
    require(
        context(send("claude", &padded, None))? == line,
        "at input limit",
    )?;
    padded.push(b' ');
    unavailable(send("claude", &padded, None))?;
    boundaries(counts, fix, &line, root)
}
fn boundaries(counts: usize, fix: usize, line: &str, root: &Path) -> Result<(), String> {
    let source = fs::read_to_string(root.join("a.ts")).unwrap();
    let policy = fs::read_to_string(root.join("policy.toml")).unwrap();
    let base = line.strip_suffix(" \"a.ts\"").ok_or("label")?;
    let fields = base
        .strip_prefix("veryn. (advisory, not a review): ")
        .ok_or("prefix")?;
    for extra in [0, 1] {
        let project = Project::new(false);
        let dir = "d".repeat(140);
        let file = format!(
            "{dir}/{}.ts",
            "x".repeat(counts + extra - fields.len() - dir.len() - 7)
        );
        fs::create_dir(project.0.join(dir)).unwrap();
        fs::write(project.0.join(&file), &source).unwrap();
        fs::write(project.0.join("policy.toml"), policy.replace("a.ts", &file)).unwrap();
        let actual = context(send(
            "claude",
            event(&project.0, &file).to_string().as_bytes(),
            None,
        ))?;
        require(
            actual
                == if extra == 0 {
                    format!("{base} \"{file}\"")
                } else {
                    base.to_owned()
                },
            "counts boundary",
        )?;
    }
    let enabled = || {
        context(send(
            "claude",
            event(root, "a.ts").to_string().as_bytes(),
            Some("1"),
        ))
    };
    let first = enabled()?;
    let recipe = first
        .lines()
        .nth(1)
        .filter(|s| s.starts_with("fix:"))
        .ok_or("enabled recipes")?;
    fs::write(
        root.join("a.ts"),
        source.replace("save(other);", &["save(other);"; 5].join("\n  ")),
    )
    .unwrap();
    let all = enabled()?;
    require(
        all.lines().skip(1).collect::<Vec<_>>()
            == [
                recipe,
                &recipe.replace(":5:", ":6:"),
                &recipe.replace(":5:", ":7:"),
                "(+2 more fix recipes not shown)",
            ],
        "recipe cap",
    )?;
    for extra in [0, 1] {
        let resource = "x".repeat(fix + extra - recipe.len() + "other".len());
        fs::write(root.join("a.ts"), source.replace("other", &resource)).unwrap();
        let out = enabled()?;
        let next = out.lines().nth(1).ok_or("fix output")?;
        require(
            if extra == 0 {
                next.starts_with("fix:") && next.len() == fix
            } else {
                next == "(+1 more fix recipes not shown)"
            },
            "fix boundary",
        )?;
    }
    Ok(())
}
#[test]
fn hook_guide() {
    check(GUIDE).unwrap();
}
#[test]
fn drift() {
    let guide = GUIDE.replace("\r\n", "\n");
    check(&guide.replace('\n', "\r\n")).unwrap();
    let reject = |copy: String, why: &str| {
        assert_ne!(copy, guide, "missing anchor: {why}");
        for doc in [copy.replace('\n', "\r\n"), copy] {
            let err = check(&doc)
                .err()
                .unwrap_or_else(|| panic!("accepted {why}"));
            assert!(err.contains(why), "{why}: {err}");
        }
    };
    for (from, to, why) in [
        ("to 400", "to 500", "counts limit"),
        (
            "first command previews the JSON. The second creates",
            "second command previews the JSON. The first creates",
            "preview order",
        ),
        (
            "to include the same fix",
            "to leave out the same fix",
            "Set `VERYN",
        ),
        (
            "in source order",
            "in reverse source order",
            "recipes in source order",
        ),
        (
            "includes both overlong recipes",
            "excludes overlong recipes",
            "A final count",
        ),
        (
            "uses the event's",
            "ignores the event's",
            "uses the event's",
        ),
        (
            "an absolute `tool_input.file_path`",
            "a relative `tool_input.file_path`",
            "It accepts",
        ),
        ("inside that root", "outside that root", "It accepts"),
        ("editing `a.ts`", "editing `b.ts`", "example file"),
        ("in 400", "in 500", "fix limit"),
        ("to three", "to four", "recipe count"),
        ("three-line", "four-line", "omission count"),
        ("over 1 MiB", "over 2 MiB", "input limit"),
        ("five-second", "six-second", "deadline"),
        ("15:3", "15:4", "quoted context"),
        ("not a review", "a review", "quoted context"),
        ("VERYN_HOOK_RECIPES=1", "VERYN_HOOK_RECIPES=0", "Set `VERYN"),
        ("set it to `0`", "set it to `1`", "Recipes are off"),
        ("It rejects", "It accepts", "It rejects"),
        ("`Edit` and", "`Edit` and `Read` and", "matched tools"),
        ("not write\nfiles", "write files", "Preview"),
        ("only if absent", "even if present", "Preview"),
        ("no pre-edit", "a pre-edit", "A new file"),
        ("no permission", "a permission", "The hook returns"),
        ("produce no context", "produce context", "Errors"),
        ("Each `fix:`", "No `fix:`", "Each `fix:`"),
        ("exits 64", "exits 0", "Errors"),
        ("exits 0 even", "exits 1 even", "The hook exits"),
    ] {
        reject(guide.replacen(from, to, 1), why);
    }
    for (start, end, claim) in [
        (
            "## Set up Claude Code",
            "## Set up Cursor or Codex",
            "Setup creates `.cursor/hooks.json` only if absent.",
        ),
        (
            "## Set up Cursor or Codex",
            "## What the agent receives",
            "Cursor reads `.codex/hooks.json`.",
        ),
        (
            "## Set up Cursor or Codex",
            "## What the agent receives",
            "Codex reads `.cursor/hooks.json` in a trusted project.",
        ),
    ] {
        reject(
            guide.replace(start, &format!("{start}\n\n{claim}")),
            "unique settings path",
        );
        reject(
            guide.replace(end, &format!("{claim}\n\n{end}")),
            "unique settings path",
        );
        let hidden = guide.replace(
            end,
            &format!("<!--\n{claim}\n-->\n\n```\n{claim}\n```\n\n{end}"),
        );
        for doc in [hidden.replace('\n', "\r\n"), hidden] {
            setup(&doc, "Edit|Write", "veryn hook claude").unwrap();
        }
    }
    let wrapped = guide
        .replace("Setup creates ", "Setup creates\n")
        .replace("Cursor reads ", "Cursor\nreads ")
        .replace("Codex reads ", "Codex reads\n");
    for doc in [wrapped.replace('\n', "\r\n"), wrapped] {
        setup(&doc, "Edit|Write", "veryn hook claude").unwrap();
    }
    reject(
        guide
            .replace(".cursor/", ".swap/")
            .replace(".codex/", ".cursor/")
            .replace(".swap/", ".codex/"),
        "settings path",
    );
    for (i, _) in guide.match_indices("exits 1.").take(2) {
        let mut copy = guide.clone();
        copy.replace_range(i..i + 7, "exits 0");
        reject(copy, "existing exit");
    }
    for (i, _) in guide.match_indices("--dir <project>") {
        let mut copy = guide.clone();
        copy.replace_range(i..i + 5, "--root");
        reject(copy, "directory option");
    }
    let sentence = "Both `Edit` and `Write` run `veryn hook claude`.";
    for replacement in hidden(sentence) {
        reject(
            guide.replace(sentence, &format!("\n{replacement}\n\n")),
            "Both",
        );
    }
}
