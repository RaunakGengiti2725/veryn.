use std::collections::BTreeMap;

const INSTALL: &str = include_str!("../../../docs/install.md");
const INDEX: &str = include_str!("../../../docs/README.md");
const GROUPS: [(&str, &[&str]); 4] = [
    (
        "Getting started",
        &[
            "install.md",
            "quickstart.md",
            "handler-guide.md",
            "npm.md",
            "ci.md",
        ],
    ),
    (
        "Reading saved output",
        &[
            "report-format.md",
            "versions.md",
            "grammars.md",
            "stats.md",
            "receipts.md",
            "statusline.md",
            "whyflow.md",
        ],
    ),
    (
        "Comparing runs",
        &["diff.md", "comment.md", "review.md", "identity-churn.md"],
    ),
    (
        "Checking the evidence",
        &[
            "evidence.md",
            "phase-a-exit.md",
            "determinism.md",
            "cold-baseline.md",
            "unknown-rate-real.md",
            "limits.md",
            "ir-python-sketch.md",
        ],
    ),
];

// A shorter or longer backtick run is literal text inside the span.
fn after_code(mut text: &str, width: usize) -> Option<&str> {
    while let Some(start) = text.find('`') {
        let run = &text[start..];
        text = run.trim_start_matches('`');
        if run.len() - text.len() == width {
            return Some(text);
        }
    }
    None
}

// Read the simple inline links used in these two guides. Keep repeated
// destinations so a duplicate cannot replace a missing page.
fn sections(text: &str) -> BTreeMap<String, Vec<String>> {
    let mut result = BTreeMap::<String, Vec<String>>::new();
    let mut heading = String::new();
    let mut fence: Option<&str> = None;
    let mut comment = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(marker) = fence {
            if trimmed.starts_with(marker) && trimmed.trim_end_matches(&marker[..1]).is_empty() {
                fence = None;
            }
            continue;
        }
        if !comment && (trimmed.starts_with("```") || trimmed.starts_with("~~~")) {
            let length = trimmed.len() - trimmed.trim_start_matches(&trimmed[..1]).len();
            fence = Some(&trimmed[..length]);
            continue;
        }
        let mut visible = String::new();
        let mut rest = line;
        while !rest.is_empty() {
            if comment {
                let Some((_, tail)) = rest.split_once("-->") else {
                    break;
                };
                comment = false;
                rest = tail;
            } else if let Some(tail) = rest.strip_prefix("<!--") {
                // Removing a comment must not turn ]<!-- ... -->( into ](.
                visible.push(' ');
                comment = true;
                rest = tail;
            } else if rest.starts_with('`') {
                let tail = rest.trim_start_matches('`');
                let width = rest.len() - tail.len();
                if let Some(after) = after_code(tail, width) {
                    visible.push(' ');
                    rest = after;
                } else {
                    visible.push_str(&rest[..width]);
                    rest = tail;
                }
            } else {
                let ch = rest.chars().next().unwrap();
                visible.push(ch);
                rest = &rest[ch.len_utf8()..];
            }
        }
        if visible.starts_with("    ") || visible.starts_with('\t') {
            continue;
        }
        if let Some(title) = visible.trim().strip_prefix("## ") {
            heading = title.trim().to_owned();
            continue;
        }
        if visible.trim_start().starts_with('#') {
            heading.clear();
        }
        let mut rest = visible.as_str();
        while let Some((before, label)) = rest.split_once('[') {
            rest = label;
            if before.ends_with('!') || before.ends_with('\\') {
                continue;
            }
            let Some((_, tail)) = label.split_once("](") else {
                break;
            };
            let Some((target, tail)) = tail.split_once(')') else {
                break;
            };
            result
                .entry(heading.clone())
                .or_default()
                .push(target.to_owned());
            rest = tail;
        }
    }
    result
}

fn check(install: &str, index: &str) -> Result<(), &'static str> {
    let inbound = sections(install);
    let count = inbound
        .get("Install with cargo")
        .into_iter()
        .flatten()
        .filter(|path| *path == "README.md")
        .count();
    if count != 1 {
        return Err("installation link");
    }
    let mut groups = sections(index);
    for (heading, pages) in GROUPS {
        let mut found = groups.remove(heading).ok_or(heading)?;
        let mut expected = pages.to_vec();
        found.sort_unstable();
        expected.sort_unstable();
        if found != expected {
            return Err(heading);
        }
    }
    if !groups.is_empty() {
        return Err("links outside guide groups");
    }
    Ok(())
}

#[test]
fn guide_index_reaches_topics() {
    check(INSTALL, INDEX).unwrap();
}

#[test]
fn guide_index_accepts_reordering() {
    let mut index = String::from("# veryn. guides\n");
    for (heading, pages) in GROUPS.iter().rev() {
        index.push_str(&format!("\n## {heading}\n\nChoose a topic.\n"));
        for page in pages.iter().rev() {
            index.push_str(&format!("- [Read more]({page}) for details.\n"));
        }
    }
    let install = "## Install with cargo\n\nSee [more topics](README.md) for details.";
    check(install, &index).unwrap();
    let beside =
        |link: &str| format!("``use `code` here`` <!-- note -->{link}<!-- note --> `more`");
    check(
        &install.replace(
            "[more topics](README.md)",
            &beside("[more topics](README.md)"),
        ),
        &index.replace("[Read more](npm.md)", &beside("[Read more](npm.md)")),
    )
    .unwrap();
}

#[test]
fn guide_index_rejects_drift() {
    let inbound = INSTALL
        .lines()
        .find(|line| line.contains("](README.md)"))
        .unwrap();
    let fenced = INSTALL.replace(inbound, &format!("```md\n{inbound}\n```"));
    assert!(fenced.contains("](README.md)"));
    for changed in [
        INSTALL.replace(inbound, ""),
        INSTALL.replace(inbound, &inbound.replace("(README.md)", "(../README.md)")),
        fenced,
        INSTALL.replace(inbound, &format!("<!--\n{inbound}\n-->")),
        INSTALL.replace(inbound, &format!("`{inbound}`")),
        INSTALL.replace(inbound, "![example](README.md)"),
        INSTALL.replace(inbound, "    [example](README.md)"),
        INSTALL.replace(inbound, &format!("## Other\n{inbound}")),
    ] {
        assert_eq!(check(&changed, INDEX), Err("installation link"));
    }

    let swapped = INDEX
        .replace("](npm.md)", "](@swap@)")
        .replace("](diff.md)", "](npm.md)")
        .replace("](@swap@)", "](diff.md)");
    let destinations = |text| {
        let mut pages: Vec<_> = sections(text).into_values().flatten().collect();
        pages.sort_unstable();
        pages
    };
    assert_eq!(destinations(INDEX), destinations(&swapped));
    assert_eq!(check(INSTALL, &swapped), Err("Getting started"));
    let duplicate = INDEX.replace("](npm.md)", "](ci.md)");
    assert_eq!(check(INSTALL, &duplicate), Err("Getting started"));
    let row = INDEX
        .lines()
        .find(|line| line.contains("](npm.md)"))
        .unwrap();
    let hidden = INDEX.replace(row, &format!("<!-- {row} -->"));
    assert_eq!(check(INSTALL, &hidden), Err("Getting started"));

    let mut failures = Vec::new();
    for (name, example) in [
        ("double", "``[the guide index](README.md)``"),
        ("split", "[the guide index]<!-- note -->(README.md)"),
        (
            "long",
            "Text `````a ` [the guide index](README.md) `` b`````",
        ),
    ] {
        let changed = INSTALL.replace(inbound, example);
        if check(&changed, INDEX) != Err("installation link") {
            failures.push((name, "install"));
        }
        let changed = INDEX.replace(
            row,
            &format!("- {}", example.replace("README.md", "npm.md")),
        );
        if check(INSTALL, &changed) != Err("Getting started") {
            failures.push((name, "index"));
        }
    }
    assert!(failures.is_empty(), "false links: {failures:?}");
}
