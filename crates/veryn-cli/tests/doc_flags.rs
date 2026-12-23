use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command as ProcessCommand;
use std::sync::atomic::{AtomicU64, Ordering};

type Cli = BTreeMap<String, (BTreeSet<String>, BTreeSet<String>)>;

#[derive(Debug, PartialEq, Eq)]
struct Command {
    line: usize,
    sub: String,
    flags: Vec<String>,
    formats: Vec<String>,
}

fn banner() -> String {
    let bin = env!("CARGO_BIN_EXE_veryn");
    let first = ProcessCommand::new(bin)
        .args(["help", "all"])
        .output()
        .expect("run veryn help all");
    assert_eq!(
        first.status.code(),
        Some(0),
        "expected exit 0 from `veryn help all`, got {:?}: {}",
        first.status.code(),
        String::from_utf8_lossy(&first.stderr)
    );
    let second = ProcessCommand::new(bin)
        .arg("hooks")
        .output()
        .expect("run veryn hooks with no further args");
    assert_eq!(
        second.status.code(),
        Some(64),
        "expected exit 64 from `veryn hooks`, got {:?}: {}",
        second.status.code(),
        String::from_utf8_lossy(&second.stderr)
    );
    assert!(first.stderr.is_empty());
    let full = String::from_utf8(first.stdout).expect("utf-8 stdout from `veryn help all`");
    let second_err = String::from_utf8(second.stderr).expect("utf-8 stderr from `veryn hooks`");
    format!("{full}\n{second_err}")
}

fn extract_flags(s: &str) -> Vec<String> {
    let mut flags = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i..].starts_with(b"--") && bytes[i + 2].is_ascii_lowercase() {
            let mut j = i + 3;
            while j < bytes.len()
                && (bytes[j].is_ascii_lowercase() || bytes[j].is_ascii_digit() || bytes[j] == b'-')
            {
                j += 1;
            }
            flags.push(s[i..j].to_string());
            i = j;
        } else {
            i += 1;
        }
    }
    flags
}

fn cli(banner: &str) -> Cli {
    let mut map: Cli = BTreeMap::new();
    for line in banner.lines() {
        let mut cursor = line;
        let Some(after) = (loop {
            let Some(pos) = cursor.find("veryn ") else {
                break None;
            };
            let rest = &cursor[pos + "veryn ".len()..];
            if rest.as_bytes().first().is_some_and(u8::is_ascii_lowercase) {
                break Some(rest);
            }
            cursor = rest;
        }) else {
            continue;
        };

        let sub_len = after
            .bytes()
            .take_while(|b| b.is_ascii_lowercase() || *b == b'-')
            .count();
        if sub_len == 0 {
            continue;
        }
        let sub = after[..sub_len].to_string();
        let rest = &after[sub_len..];
        let entry = map.entry(sub).or_default();

        for flag in extract_flags(rest) {
            entry.0.insert(flag);
        }

        let mut fmt_cursor = rest;
        while let Some(pos) = fmt_cursor.find("--format ") {
            let after_fmt = &fmt_cursor[pos + "--format ".len()..];
            let token = after_fmt.split(' ').next().unwrap_or("");
            let cleaned: String = token
                .chars()
                .filter(|c| !matches!(c, '<' | '>' | '[' | ']'))
                .collect();
            for piece in cleaned.split('|') {
                if !piece.is_empty() {
                    entry.1.insert(piece.to_string());
                }
            }
            fmt_cursor = after_fmt;
        }
    }
    map
}

fn walk_markdown(root: &Path) -> Vec<PathBuf> {
    fn visit(dir: &Path, out: &mut Vec<PathBuf>) {
        let entries =
            fs::read_dir(dir).unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display()));
        for entry in entries {
            let entry = entry.unwrap_or_else(|e| panic!("dir entry in {}: {e}", dir.display()));
            let path = entry.path();
            let file_type = entry
                .file_type()
                .unwrap_or_else(|e| panic!("file_type {}: {e}", path.display()));
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if file_type.is_dir() {
                if name_str == "target" || name_str.starts_with('.') {
                    continue;
                }
                visit(&path, out);
            } else if file_type.is_file() && path.extension() == Some(OsStr::new("md")) {
                out.push(path);
            }
        }
    }

    let mut files = Vec::new();
    visit(root, &mut files);
    files.sort();
    files
}

fn inline_span(text: &str, width: usize) -> Option<(&str, &str)> {
    let body = &text[width..];
    let mut rest = body;
    while let Some(index) = rest.find('`') {
        let run = &rest[index..];
        rest = run.trim_start_matches('`');
        if run.len() - rest.len() == width {
            return Some((&body[..body.len() - run.len()], rest));
        }
    }
    None
}

fn heading(line: &str) -> bool {
    let title = line.trim_start_matches('#');
    (1..=6).contains(&(line.len() - title.len()))
        && (title.is_empty() || title.starts_with([' ', '\t']))
}

fn ends_paragraph(raw: &str) -> bool {
    let line = raw.trim_start_matches(' ');
    if line.trim().is_empty() {
        return true;
    }
    if raw.len() - line.len() > 3 || line.starts_with('\t') {
        return false;
    }
    line.starts_with("<!--")
        || line.starts_with("~~~")
        || (line.starts_with("```") && !line.trim_start_matches('`').contains('`'))
        || heading(line)
        || line
            .strip_prefix(['-', '*', '+'])
            .is_some_and(|tail| tail.is_empty() || tail.starts_with([' ', '\t']))
}

fn code(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut lines = text.lines().enumerate().peekable();
    while let Some((idx, line)) = lines.next() {
        let start = line.trim_start_matches(' ');
        if line.len() - start.len() > 3 || start.starts_with('\t') {
            continue;
        }
        if let Some(after) = start.strip_prefix("<!--") {
            if !after.contains("-->") {
                lines.by_ref().find(|(_, l)| l.contains("-->"));
            }
            continue;
        }
        if start.starts_with("```") || start.starts_with("~~~") {
            let marker = start.as_bytes()[0] as char;
            let info = start.trim_start_matches(marker);
            let width = start.len() - info.len();
            if marker == '~' || !info.contains('`') {
                for (i, body) in lines.by_ref() {
                    let close = body.trim_start_matches(' ');
                    let suffix = close.trim_start_matches(marker);
                    if body.len() - close.len() <= 3
                        && close.len() - suffix.len() >= width
                        && suffix.trim().is_empty()
                    {
                        break;
                    }
                    out.push((i + 1, body.to_owned()));
                }
                continue;
            }
        }
        if start.is_empty() {
            continue;
        }
        // Keep line breaks until each span has been attributed to its opening line.
        let mut paragraph = start.to_owned();
        if !heading(start) {
            while let Some((_, next)) = lines.next_if(|(_, s)| !ends_paragraph(s)) {
                paragraph.push('\n');
                paragraph.push_str(next.trim_start());
            }
        }
        let mut rest = paragraph.as_str();
        while let Some(open) = rest.find(['`', '<']) {
            rest = &rest[open..];
            if let Some(after) = rest.strip_prefix("<!--") {
                rest = after.split_once("-->").map_or(after, |(_, tail)| tail);
            } else if let Some(after) = rest.strip_prefix('<') {
                rest = after;
            } else {
                let after = rest.trim_start_matches('`');
                let width = rest.len() - after.len();
                if let Some((span, tail)) = inline_span(rest, width) {
                    let before = &paragraph[..paragraph.len() - rest.len()];
                    let number = idx + 1 + before.matches('\n').count();
                    out.push((number, span.replace('\n', " ")));
                    rest = tail;
                } else {
                    rest = after;
                }
            }
        }
    }
    out
}

fn cut_tail(rest: &str) -> &str {
    const SEPS: [&str; 5] = [" | ", "&&", ";", " > ", " 2>"];
    let cut = SEPS
        .iter()
        .filter_map(|sep| rest.find(sep))
        .min()
        .unwrap_or(rest.len());
    &rest[..cut]
}

fn extract_formats(tail: &str) -> Vec<String> {
    let mut formats = Vec::new();
    let bytes = tail.as_bytes();
    let mut i = 0;
    while i + "--format".len() < bytes.len() {
        if bytes[i..].starts_with(b"--format ") || bytes[i..].starts_with(b"--format=") {
            let after = &tail[i + "--format".len() + 1..];
            let len = after.bytes().take_while(|b| b.is_ascii_lowercase()).count();
            if len > 0 {
                formats.push(after[..len].to_string());
            }
            i += "--format".len() + 1 + len;
        } else {
            i += 1;
        }
    }
    formats
}

fn commands(text: &str) -> Vec<Command> {
    let mut out = Vec::new();
    for (line, snippet) in code(text) {
        let mut start = 0;
        while let Some(rel) = snippet[start..].find("veryn ") {
            let pos = start + rel;
            start = pos + "veryn ".len();
            let prev_ok = match snippet[..pos].chars().next_back() {
                None => true,
                Some(c) => c.is_whitespace() || matches!(c, '/' | '$' | '('),
            };
            if !prev_ok {
                continue;
            }
            let after = &snippet[start..];
            let sub_len = after
                .bytes()
                .take_while(|b| b.is_ascii_lowercase() || *b == b'-')
                .count();
            if sub_len == 0 {
                continue;
            }
            let sub = after[..sub_len].to_string();
            let tail = cut_tail(&after[sub_len..]);
            let flags = extract_flags(tail);
            let formats = extract_formats(tail);
            out.push(Command {
                line,
                sub,
                flags,
                formats,
            });
        }
    }
    out
}

fn check(root: &Path, cli: &Cli) -> (usize, usize, Vec<String>) {
    let files = walk_markdown(root);
    let mut cmd_count = 0usize;
    let mut errors = Vec::new();
    let mut seen_subs = BTreeSet::new();
    let mut seen_flags = BTreeSet::new();

    for path in &files {
        let rel = path
            .strip_prefix(root)
            .expect("walked path under root")
            .to_string_lossy()
            .replace('\\', "/");
        let text =
            fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        for cmd in commands(&text) {
            cmd_count += 1;
            let Some((allowed_flags, allowed_formats)) = cli.get(&cmd.sub) else {
                errors.push(format!(
                    "{rel}:{}: veryn {}: unknown subcommand",
                    cmd.line, cmd.sub
                ));
                continue;
            };
            seen_subs.insert(cmd.sub.clone());
            for flag in &cmd.flags {
                if allowed_flags.contains(flag) {
                    seen_flags.insert(flag.clone());
                } else {
                    errors.push(format!(
                        "{rel}:{}: veryn {}: unknown flag {flag}",
                        cmd.line, cmd.sub
                    ));
                }
            }
            for fmt in &cmd.formats {
                if !allowed_formats.contains(fmt) {
                    errors.push(format!(
                        "{rel}:{}: veryn {}: unknown format {fmt}",
                        cmd.line, cmd.sub
                    ));
                }
            }
        }
    }

    for sub in cli.keys() {
        if !seen_subs.contains(sub) {
            errors.push(format!("undocumented subcommand {sub}"));
        }
    }

    let all_flags: BTreeSet<&str> = cli
        .values()
        .flat_map(|(flags, _)| flags.iter().map(String::as_str))
        .collect();
    for flag in all_flags {
        if !seen_flags.contains(flag) {
            errors.push(format!("undocumented flag {flag}"));
        }
    }

    (files.len(), cmd_count, errors)
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "veryn-doc-flags-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn entry(flags: &[&str], formats: &[&str]) -> (BTreeSet<String>, BTreeSet<String>) {
    (
        flags.iter().map(|s| (*s).to_string()).collect(),
        formats.iter().map(|s| (*s).to_string()).collect(),
    )
}

#[test]
fn doc_flags_match_cli() {
    let parsed = cli(&banner());
    // The banner lists subcommands, not standalone options. Register each
    // option only after running it, with no additional flags or formats.
    let mut documented = parsed.clone();
    for option in ["--version", "--help"] {
        let out = ProcessCommand::new(env!("CARGO_BIN_EXE_veryn"))
            .arg(option)
            .output()
            .unwrap();
        assert!(out.status.success() && out.stderr.is_empty() && !out.stdout.is_empty());
        if option == "--help" {
            let short = cli(std::str::from_utf8(&out.stdout).unwrap());
            assert_eq!(
                short.keys().map(String::as_str).collect::<Vec<_>>(),
                ["open", "setup", "why"]
            );
            for (cmd, options) in short {
                assert_eq!(options, entry(&[], &[]));
                assert!(documented.insert(cmd, options).is_none());
            }
        }
        documented.entry(option.into()).or_default();
    }
    // banner() executed help all.
    assert!(documented.insert("help".into(), entry(&[], &[])).is_none());
    // A policy-free folder outside Git gives the agent an incomplete result.
    let project = TempDir::new("agent");
    fs::write(project.0.join("one.ts"), "export const one = 1;").unwrap();
    let out = ProcessCommand::new(env!("CARGO_BIN_EXE_veryn"))
        .current_dir(&project.0)
        .env(
            "GIT_CEILING_DIRECTORIES",
            project.0.canonicalize().unwrap().parent().unwrap(),
        )
        .arg("--agent")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(4), "{out:?}");
    assert!(out.stderr.is_empty() && !out.stdout.is_empty());
    assert!(
        documented
            .insert("--agent".into(), entry(&[], &[]))
            .is_none()
    );
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let (files, cmds, errors) = check(root, &documented);
    eprintln!(
        "doc_flags: files={files} commands={cmds} subcommands={}",
        parsed.len()
    );
    assert!(
        errors.is_empty(),
        "doc flag mismatches:\n{}",
        errors.join("\n")
    );
    assert!(
        files >= 80,
        "expected at least 80 markdown files, got {files}"
    );
    assert!(cmds >= 60, "expected at least 60 commands, got {cmds}");
    assert!(
        parsed.len() >= 10,
        "expected at least 10 subcommands, got {}",
        parsed.len()
    );
}

#[test]
fn doc_flags_parse_usage() {
    let expected: Cli = BTreeMap::from([
        (
            "analyze".to_string(),
            entry(
                &[
                    "--coverage",
                    "--format",
                    "--pretty",
                    "--threads",
                    "--stats-out",
                ],
                &["json", "summary", "gcc", "sarif"],
            ),
        ),
        (
            "diff".to_string(),
            entry(
                &[
                    "--format",
                    "--pretty",
                    "--threads",
                    "--before-out",
                    "--after-out",
                ],
                &["summary", "json"],
            ),
        ),
        (
            "view".to_string(),
            entry(&["--before", "--diff", "--dossier", "--out"], &[]),
        ),
        ("comment".to_string(), entry(&["--map-url", "--out"], &[])),
        (
            "review".to_string(),
            entry(
                &["--for-agent", "--format", "--max-entries"],
                &["markdown", "json"],
            ),
        ),
        (
            "init".to_string(),
            entry(&["--force", "--from", "--print"], &[]),
        ),
        (
            "check".to_string(),
            entry(
                &["--budget", "--staged", "--json", "--for-agent", "--view"],
                &[],
            ),
        ),
        ("links".to_string(), entry(&["--rpc"], &[])),
        ("receipts".to_string(), entry(&["--max-groups"], &[])),
        ("explain".to_string(), entry(&[], &[])),
        (
            "witness".to_string(),
            entry(&["--format"], &["text", "json"]),
        ),
        ("statusline".to_string(), entry(&["--report"], &[])),
        (
            "shadow".to_string(),
            entry(&["--bot", "--format"], &["summary", "json"]),
        ),
        ("hook".to_string(), entry(&[], &[])),
        ("hooks".to_string(), entry(&["--dir", "--print"], &[])),
    ]);
    assert_eq!(cli(&banner()), expected);
}

#[test]
fn doc_flags_extractor_reads_code_only() {
    let text = "\
veryn is fast and veryn analyze runs offline
`veryn analyze . --format json`
```sh
$ ./target/release/veryn diff a b --pretty | jq --raw-output .
```
`crates/veryn-cli` and `.veryn/config`
`veryn witness r.json abc --format=json`
`veryn analyze <dir> [--coverage] [--format <json|summary>]`
";
    let expected = vec![
        Command {
            line: 2,
            sub: "analyze".to_string(),
            flags: vec!["--format".to_string()],
            formats: vec!["json".to_string()],
        },
        Command {
            line: 4,
            sub: "diff".to_string(),
            flags: vec!["--pretty".to_string()],
            formats: vec![],
        },
        Command {
            line: 7,
            sub: "witness".to_string(),
            flags: vec!["--format".to_string()],
            formats: vec!["json".to_string()],
        },
        Command {
            line: 8,
            sub: "analyze".to_string(),
            flags: vec!["--coverage".to_string(), "--format".to_string()],
            formats: vec![],
        },
    ];
    assert_eq!(commands(text), expected);
}

#[test]
fn doc_flags_paragraph_boundaries() {
    for boundary in [
        "",
        "### heading",
        "- item",
        "* item",
        "+ item",
        "<!-- block -->",
    ] {
        let doc = format!("Text <!--\n{boundary}\n`visible` -->");
        assert_eq!(code(&doc), [(3, "visible".into())], "{boundary}");
    }
    for marker in ["~~~", "```"] {
        let doc = format!("Text <!--\n{marker}sh\nveryn analyze . --bad\n{marker}\n`visible` -->");
        assert_eq!(
            code(&doc),
            [(3, "veryn analyze . --bad".into()), (5, "visible".into())]
        );
    }
    assert_eq!(
        code("Text <!-- hidden\n`fake` --> `visible`"),
        [(2, "visible".into())]
    );
}

#[test]
fn doc_flags_wrapped_spans() {
    let tmp = TempDir::new("wrapped");
    let path = tmp.0.join("wrapped.md");
    let help = Cli::from([("analyze".to_owned(), entry(&["--pretty"], &[]))]);
    let wrong = "See `veryn analyze .\n--bad` and `after`";
    let fixed = "See ``veryn analyze .\n--pretty`` and `after`";
    assert_eq!(
        code(wrong),
        [(1, "veryn analyze . --bad".into()), (2, "after".into())]
    );
    fs::write(&path, wrong).unwrap();
    let (_, count, errors) = check(&tmp.0, &help);
    assert_eq!(count, 1);
    assert!(
        errors
            .iter()
            .any(|e| e == "wrapped.md:1: veryn analyze: unknown flag --bad")
    );
    fs::write(path, fixed).unwrap();
    assert_eq!(check(&tmp.0, &help), (1, 1, vec![]));
    for tail in ["\n--bad`", "# --bad`", "- --bad`", "~~~\n--bad`\n~~~"] {
        assert!(commands(&format!("See `veryn analyze .\n{tail}")).is_empty());
    }
}

#[test]
fn doc_flags_delimited_examples() {
    let tmp = TempDir::new("delimiters");
    let help = Cli::from([("analyze".to_owned(), entry(&["--pretty"], &[]))]);
    let doc = "~~~sh\nveryn analyze . --bad-block\n~~~\nSee ``veryn analyze . --bad-span``.\n`veryn analyze . --pretty`";
    let path = tmp.0.join("examples.md");
    fs::write(&path, doc).unwrap();
    let (_, count, errors) = check(&tmp.0, &help);
    assert_eq!(
        errors,
        [
            "examples.md:2: veryn analyze: unknown flag --bad-block",
            "examples.md:4: veryn analyze: unknown flag --bad-span",
        ]
    );
    assert_eq!(count, 3);
    fs::write(
        path,
        doc.replace("--bad-block", "--pretty")
            .replace("--bad-span", "--pretty"),
    )
    .unwrap();
    assert_eq!(check(&tmp.0, &help), (1, 3, vec![]));
}

#[test]
fn doc_flags_fence_widths() {
    let doc = "veryn prose\n   ~~~~sh\n~~~\n~~~~ suffix\n````\n    ~~~~\n# <!--\n   ~~~~~ \n`after`\n```sh\n  body  \n```\nveryn prose";
    let expected = [
        (3, "~~~"),
        (4, "~~~~ suffix"),
        (5, "````"),
        (6, "    ~~~~"),
        (7, "# <!--"),
        (9, "after"),
        (11, "  body  "),
    ];
    assert_eq!(code(doc), expected.map(|(n, s)| (n, s.to_string())));
    for prefix in ["    ~~~", "\t```", "  \t~~~", "```bad`info"] {
        assert!(code(&format!("{prefix}\nveryn prose")).is_empty());
    }
    assert_eq!(code("~~~\nveryn body"), [(2, "veryn body".into())]);
}

#[test]
fn doc_flags_inline_widths() {
    let doc = "`one` ``two ` shorter``\n<!-- `fake` --> `hidden`\nSee <!-- `fake` --> `three`\n<!--\n`fake`\n--> `hidden`\n`<!--` ``four``\nText <!-- `fake`\nmore --> `five`\nText <!-- `six`\n\n--> `seven`\n` unmatched ``eight``";
    let expected = [
        (1, "one"),
        (1, "two ` shorter"),
        (3, "three"),
        (7, "<!--"),
        (7, "four"),
        (9, "five"),
        (10, "six"),
        (12, "seven"),
        (13, "eight"),
    ];
    assert_eq!(code(doc), expected.map(|(n, s)| (n, s.to_string())));
    assert!(code("<!--\n`never visible`").is_empty());
    assert_eq!(code("`veryn`<!-- note -->` analyze`").len(), 2);
    assert!(commands("`veryn`<!-- note -->` analyze`").is_empty());
}

#[test]
fn doc_flags_rejects_mismatches() {
    let tmp = TempDir::new("rejects");
    let synthetic_banner = "\
usage: veryn analyze <dir> [--format <json|summary>] [--pretty]
usage: veryn view <r.json> --out <p>
usage: veryn receipts <r.json> [--max-groups <n>]
usage: veryn init <dir>
";
    let parsed = cli(synthetic_banner);
    let doc = "\
```sh
veryn analyze . --format json
veryn analyze . --frobnicate
veryn analyze . --format yaml
veryn frob x
veryn view r.json --max-groups 3 --out v.svg
veryn --versoin
```
";
    fs::write(tmp.0.join("a.md"), doc).expect("write a.md");
    let (files, cmds, errors) = check(&tmp.0, &parsed);
    assert_eq!(files, 1);
    assert_eq!(cmds, 6);
    let expected_errors = vec![
        "a.md:3: veryn analyze: unknown flag --frobnicate".to_string(),
        "a.md:4: veryn analyze: unknown format yaml".to_string(),
        "a.md:5: veryn frob: unknown subcommand".to_string(),
        "a.md:6: veryn view: unknown flag --max-groups".to_string(),
        "a.md:7: veryn --versoin: unknown subcommand".to_string(),
        "undocumented subcommand init".to_string(),
        "undocumented subcommand receipts".to_string(),
        "undocumented flag --max-groups".to_string(),
        "undocumented flag --pretty".to_string(),
    ];
    assert_eq!(errors, expected_errors);
}

#[test]
fn short_form_typos_and_unlisted_flags_are_rejected() {
    let tmp = TempDir::new("short-forms");
    fs::write(
        tmp.0.join("commands.md"),
        "```sh\nveryn opne\nveryn open --force\n```\n",
    )
    .unwrap();
    let (_, cmds, errors) = check(&tmp.0, &cli("  veryn open     Open the last map"));
    assert_eq!(cmds, 2);
    assert_eq!(
        errors,
        [
            "commands.md:2: veryn opne: unknown subcommand",
            "commands.md:3: veryn open: unknown flag --force"
        ]
    );
}
