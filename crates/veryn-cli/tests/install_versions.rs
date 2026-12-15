use std::collections::BTreeSet;

const TOOLCHAIN: &str = include_str!("../../../rust-toolchain.toml");
const WORKSPACE: &str = include_str!("../../../Cargo.toml");
const INSTALL: &str = include_str!("../../../docs/install.md");
const QUICKSTART: &str = include_str!("../../../docs/quickstart.md");

// Only the two simple numeric version declarations in the root manifests are supported.
fn version(file: &str, text: &str, section: &str, key: &str) -> Result<String, String> {
    let mut inside = false;
    let mut seen = false;
    let mut found = None;
    for (i, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap().trim();
        let error = || format!("{file}:{}: expected a single {key} in {section}", i + 1);
        if line.starts_with('[') {
            inside = line == section;
            if inside && seen {
                return Err(error());
            }
            seen |= inside;
            continue;
        }
        let (name, value) = line.split_once('=').unwrap_or((line, ""));
        if !name
            .split('.')
            .any(|part| part.trim().trim_matches(['"', '\'']) == key)
        {
            continue;
        }
        if !inside || name.trim() != key || found.is_some() {
            return Err(error());
        }
        let value = value
            .trim()
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .ok_or_else(error)?;
        let parts: Vec<_> = value.split('.').collect();
        if parts
            .iter()
            .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(error());
        }
        found = Some(match parts.len() {
            2 if key == "rust-version" => format!("{value}.0"),
            3 => value.to_owned(),
            _ => return Err(error()),
        });
    }
    found.ok_or_else(|| format!("{file}: missing {key} in {section}"))
}

fn span_end(text: &str, width: usize) -> Option<usize> {
    let mut rest = &text[width..];
    while let Some(start) = rest.find('`') {
        let run = &rest[start..];
        rest = run.trim_start_matches('`');
        if run.len() - rest.len() == width {
            return Some(text.len() - rest.len());
        }
    }
    None
}

#[derive(Default)]
enum Comment {
    #[default]
    None,
    Block,
    Inline,
}

fn ends_paragraph(raw: &str) -> bool {
    let line = raw.trim_start_matches(' ');
    if line.trim().is_empty() {
        return true;
    }
    if raw.len() - line.len() > 3 || line.starts_with('\t') {
        return false;
    }
    let title = line.trim_start_matches('#');
    let separated = |s: &str| s.is_empty() || s.starts_with([' ', '\t']);
    line.starts_with("<!--")
        || line.starts_with("~~~")
        || (line.starts_with("```") && !line.trim_start_matches('`').contains('`'))
        || ((1..=6).contains(&(line.len() - title.len())) && separated(title))
        || line.strip_prefix(['-', '*', '+']).is_some_and(separated)
}

impl Comment {
    fn visible(&mut self, line: &str, following: std::str::Lines<'_>) -> String {
        if matches!(self, Self::Block) || (matches!(self, Self::None) && line.starts_with("<!--")) {
            *self = if line.strip_prefix("<!--").unwrap_or(line).contains("-->") {
                Self::None
            } else {
                Self::Block
            };
            return String::new();
        }
        let mut visible = String::new();
        let mut rest = line;
        loop {
            if matches!(self, Self::Inline) {
                let Some((_, tail)) = rest.split_once("-->") else {
                    break;
                };
                rest = tail;
                *self = Self::None;
                visible.push(' ');
            }
            if rest.is_empty() {
                break;
            }
            if let Some(tail) = rest.strip_prefix("<!--")
                && (tail.contains("-->")
                    || following
                        .clone()
                        .take_while(|l| !ends_paragraph(l))
                        .any(|l| l.contains("-->")))
            {
                *self = Self::Inline;
                rest = tail;
                continue;
            }
            let ticks = rest.len() - rest.trim_start_matches('`').len();
            let len = if ticks == 0 {
                rest.chars().next().unwrap().len_utf8()
            } else {
                span_end(rest, ticks).unwrap_or(ticks)
            };
            visible.push_str(&rest[..len]);
            rest = &rest[len..];
        }
        visible
    }
}

fn examples(
    file: &str,
    text: &str,
    heading: Option<&str>,
    commands: &[(&str, &str)],
) -> Result<(), String> {
    let mut active = heading.is_none();
    let mut fence: Option<(&str, bool)> = None;
    let mut comment = Comment::None;
    let mut seen = BTreeSet::new();
    let mut lines = text.lines();
    let mut number = 0;
    while let Some(raw) = lines.next() {
        number += 1;
        let line = raw.trim_start_matches(' ');
        let indented = raw.len() - line.len() > 3 || line.starts_with('\t');
        let line = line.trim_end();
        if let Some((marker, shell)) = fence {
            if !indented
                && line.starts_with(marker)
                && line.bytes().all(|b| b == marker.as_bytes()[0])
            {
                fence = None;
                continue;
            }
            if !active || !shell {
                continue;
            }
        } else {
            if indented && matches!(comment, Comment::None) {
                continue;
            }
            if matches!(comment, Comment::None)
                && (line.starts_with("```") || line.starts_with("~~~"))
            {
                let len = line
                    .bytes()
                    .take_while(|b| *b == line.as_bytes()[0])
                    .count();
                let (marker, language) = line.split_at(len);
                if marker.starts_with('~') || !language.contains('`') {
                    fence = Some((marker, matches!(language.trim(), "sh" | "shell" | "bash")));
                    continue;
                }
            }
            let visible = comment.visible(line, lines.clone());
            let title = visible.trim_start_matches('#');
            let level = visible.len() - title.len();
            if let Some(expected) = heading
                && (1..=2).contains(&level)
                && (line.len() == level || line[level..].starts_with([' ', '\t']))
            {
                active = level == 2 && title.trim() == expected;
            }
            continue;
        }
        let mut words = line.split_whitespace();
        if words.next() != Some("cargo") {
            continue;
        }
        let first = words.next().unwrap_or_default();
        let selector = first.strip_prefix('+');
        let command = if selector.is_some() {
            words.next().unwrap_or_default()
        } else {
            first
        };
        if let Some(&(_, expected)) = commands.iter().find(|&&(name, _)| name == command) {
            if selector != Some(expected) {
                return Err(format!(
                    "{file}:{}: expected cargo +{expected} {command}, found {line}",
                    number
                ));
            }
            seen.insert(command);
        }
    }
    if fence.is_some() {
        return Err(format!("{file}: unclosed code fence"));
    }
    for &(command, _) in commands {
        if !seen.contains(command) {
            return Err(format!(
                "{file}:{}: missing cargo {command}",
                text.lines().count() + 1
            ));
        }
    }
    Ok(())
}

fn check(toolchain: &str, workspace: &str, install: &str, quick: &str) -> Result<(), String> {
    let pin = version("rust-toolchain.toml", toolchain, "[toolchain]", "channel")?;
    let min = version(
        "Cargo.toml",
        workspace,
        "[workspace.package]",
        "rust-version",
    )?;
    examples(
        "docs/install.md",
        install,
        None,
        &[("build", &pin), ("install", &pin), ("check", &min)],
    )?;
    examples(
        "docs/quickstart.md",
        quick,
        Some("1. Install"),
        &[("fetch", &pin), ("build", &pin), ("install", &pin)],
    )
}

#[test]
fn install_versions_match_manifests() {
    check(TOOLCHAIN, WORKSPACE, INSTALL, QUICKSTART).unwrap();
}

const PIN: &str = "# channel = \"old\"\n[toolchain]\ncomponents = []\nchannel=\"2.4.1\" # pinned";
const MIN: &str = "[workspace.package]\nrust-version = \"2.1\"\nedition = \"2024\"";
const GUIDE: &str = "```sh\ncargo +2.4.1 build\ncargo +2.4.1 install\ncargo +2.1.0 check\n```";
const QUICK: &str =
    "## 1. Install\n```sh\ncargo +2.4.1 fetch\ncargo +2.4.1 build\ncargo +2.4.1 install\n```";

#[test]
fn install_versions_accepts_new_releases() {
    let guide =
        format!("{GUIDE}\n```text\ncargo +old build\n```\n```sh\n# cargo install\ncargo test\n```");
    let quick = format!("{QUICK}\n## 2. Next\n```sh\ncargo +old fetch\n```");
    check(PIN, MIN, &guide, &quick).unwrap();
    check(
        "[toolchain]\nchannel = \"2.5.0\"\ncomponents = []",
        "[workspace.package]\nedition = \"2024\"\nrust-version = \"2.2.3\" # minimum",
        &GUIDE.replace("2.4.1", "2.5.0").replace("2.1.0", "2.2.3"),
        &QUICK.replace("2.4.1", "2.5.0"),
    )
    .unwrap();
}

#[test]
fn install_versions_ignores_hidden_examples() {
    let hidden = format!("<!--\n{GUIDE}\n-->");
    let quick = QUICK.replace("```sh", "<!--\n```sh") + "\n-->";
    assert!(check(PIN, MIN, &hidden, QUICK).is_err());
    assert!(check(PIN, MIN, GUIDE, &quick).is_err());
    let missing = GUIDE.replace("cargo +2.4.1 build", "");
    let one_line = format!("<!-- cargo +2.4.1 build -->\n{missing}");
    assert!(check(PIN, MIN, &one_line, QUICK).is_err());
    let guide = format!("<!-- note -->\n{GUIDE}\n<!--\n```sh\ncargo +old build\n```\n-->");
    check(PIN, MIN, &guide, QUICK).unwrap();
}

#[test]
fn install_versions_accepts_longer_fence_closers() {
    let guide = format!("{GUIDE}``  ");
    let quick = QUICK.replace("```", "~~~") + "~\t";
    check(PIN, MIN, &guide, &quick).unwrap();
    for invalid in ["``", "~~~", "``` extra", "````~"] {
        let open = GUIDE.strip_suffix("```").unwrap();
        assert!(check(PIN, MIN, &format!("{open}{invalid}"), QUICK).is_err());
    }
}

#[test]
fn install_versions_comment_boundaries() {
    let stale = "~~~sh\ncargo +0.0.0 build\n~~~";
    for prefix in [
        "See `<!--`.",
        "See ``a ` <!--``.",
        "See <!--",
        "See <!--\n",
        "See `<!--` <!-- ok -->",
    ] {
        let text = format!("{GUIDE}\n{prefix}\n{stale}");
        let line = GUIDE.lines().count() + prefix.split('\n').count() + 2;
        let err = check(PIN, MIN, &text, QUICK).unwrap_err();
        assert!(err.contains(&format!("docs/install.md:{line}:")), "{err}");
    }
    check(
        PIN,
        MIN,
        &format!("{GUIDE}\n<!--\n{stale}\n--> ```sh"),
        QUICK,
    )
    .unwrap();
    for prefix in ["Text <!-- `", "Text ` <!--", "Text <!--"] {
        let text = format!("{GUIDE}\n{prefix}\n{stale}\n--> ```sh");
        let error = check(PIN, MIN, &text, QUICK).unwrap_err();
        assert!(
            error.contains("docs/install.md:8: expected cargo +2.4.1 build"),
            "{error}"
        );
    }
    check(PIN, MIN, &format!("{GUIDE}\n<!--\n{stale}"), QUICK).unwrap();
    let visible = format!("See <!--\n\n{GUIDE}\n-->");
    check(PIN, MIN, &visible, QUICK).unwrap();
    check(PIN, MIN, &format!("See <!--\n{GUIDE}\n-->"), QUICK).unwrap();
    check(PIN, MIN, &format!("See <!--\nhidden -->\n{GUIDE}"), QUICK).unwrap();
    let mut comment = Comment::None;
    assert_eq!(comment.visible("See <!--", "hidden -->".lines()), "See ");
    assert_eq!(comment.visible("hidden -->", "".lines()), " ");
    for boundary in [
        "",
        "### heading",
        "- item",
        "* item",
        "+ item",
        "<!-- block -->",
    ] {
        let rest = format!("{boundary}\n`visible` -->");
        assert_eq!(comment.visible("Text <!--", rest.lines()), "Text <!--");
    }
}

#[test]
fn install_versions_block_boundaries() {
    for indent in ["    ", "\t", "  \t"] {
        assert!(check(PIN, MIN, &format!("{indent}{GUIDE}"), QUICK).is_err());
        assert!(check(PIN, MIN, GUIDE, &format!("{indent}{QUICK}")).is_err());
        assert!(
            check(
                PIN,
                MIN,
                &GUIDE.replace("\n```", &format!("\n{indent}```")),
                QUICK
            )
            .is_err()
        );
    }
    let guide = format!("   {}", GUIDE.replace("\n```", "\n   ````"));
    let quick = QUICK.replace("## 1. Install", "   ##\t1. Install <!-- note -->\n### More");
    check(PIN, MIN, &guide, &quick).unwrap();
    for title in [
        "#<!-- gap --># 1. Install",
        "##1. Install",
        "##<!-- gap -->1. Install",
        "## 1. Install\n##",
        "## 1. Install\n#\tNext",
    ] {
        assert!(check(PIN, MIN, GUIDE, &QUICK.replace("## 1. Install", title)).is_err());
    }
    for prose in ["```bad`info", "####### heading", "````txt\n<!--\n````"] {
        check(PIN, MIN, &format!("{prose}\n{GUIDE}"), QUICK).unwrap();
    }
}

#[test]
fn install_versions_rejects_drift() {
    // Both documents still contain every original literal when only a manifest moves.
    for (pin, min, expected) in [
        (
            PIN.replace("2.4.1", "2.5.0"),
            MIN.to_owned(),
            "docs/install.md:2: expected cargo +2.5.0 build",
        ),
        (
            PIN.to_owned(),
            MIN.replace("2.1", "2.2"),
            "docs/install.md:4: expected cargo +2.2.0 check",
        ),
    ] {
        assert!(
            check(&pin, &min, GUIDE, QUICK)
                .unwrap_err()
                .contains(expected)
        );
    }
    for pin in [
        PIN.replace("[toolchain]", "[other]"),
        format!("{PIN}\nchannel = \"2.4.1\""),
        PIN.replace("\"2.4.1\"", "'2.4.1'"),
        PIN.replace("2.4.1", "stable"),
    ] {
        assert!(
            check(&pin, MIN, GUIDE, QUICK)
                .unwrap_err()
                .contains("channel")
        );
    }
    for min in [
        MIN.replace("[workspace.package]", "[package]"),
        format!("{MIN}\nrust-version = \"2.1\""),
        MIN.replace("2.1", "2..1"),
        MIN.replace("\"2.1\"", "2.1"),
    ] {
        assert!(
            check(PIN, &min, GUIDE, QUICK)
                .unwrap_err()
                .contains("rust-version")
        );
    }
    for (text, commands, file) in [
        (GUIDE, ["build", "install", "check"], "docs/install.md"),
        (QUICK, ["fetch", "build", "install"], "docs/quickstart.md"),
    ] {
        for command in commands {
            let line = text.lines().find(|l| l.ends_with(command)).unwrap();
            let wrong = if command == "check" { "2.4.1" } else { "2.1.0" };
            let stale = format!("cargo +{wrong} {command}");
            for changed in [
                text.replace(line, ""),
                text.replace(line, &format!("cargo {command}")),
                text.replace(line, &stale),
                // The first occurrence remains valid in this case.
                format!("{text}\n```bash\n{stale}\n```"),
            ] {
                let result = if text == GUIDE {
                    check(PIN, MIN, &changed, QUICK)
                } else {
                    check(PIN, MIN, GUIDE, &changed)
                };
                let error = result.unwrap_err();
                assert!(
                    error.starts_with(file) && error.contains(command),
                    "{error}"
                );
            }
        }
    }
}
