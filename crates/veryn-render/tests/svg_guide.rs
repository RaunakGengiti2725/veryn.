const GUIDE: &str = include_str!("../../../docs/whyflow.md");
const SECTION: &str = "## Read the diagram";
const FACTS: &[&str] = &[
    "SVG",
    "description",
    "`<desc>`",
    "`<title>`",
    "displayed cards",
    "obligations in this drawing",
    "not project-wide totals",
    "For project reports, the coverage summary follows these counts",
    "obligation ID counts once",
    "share a card",
    "it counts once",
    "excludes",
    "placeholder",
    "no obligations",
    "There is no guard data in this report.",
];

fn explains_counts(paragraph: &str) -> bool {
    let text = paragraph.split_whitespace().collect::<Vec<_>>().join(" ");
    FACTS.iter().all(|fact| text.contains(fact))
}

/// Columns of leading whitespace. A tab advances to the next multiple of four.
fn indent(line: &str) -> usize {
    line.chars()
        .take_while(|c| matches!(c, ' ' | '\t'))
        .fold(0, |width, c| {
            if c == '\t' {
                width / 4 * 4 + 4
            } else {
                width + 1
            }
        })
}

/// Removes closed HTML comments from the text of one paragraph.
fn without_comments(paragraph: &str) -> String {
    let mut text = paragraph.to_owned();
    while let Some(start) = text.find("<!--") {
        let Some(length) = text[start..].find("-->") else {
            break;
        };
        text.replace_range(start..start + length + 3, "");
    }
    text
}

/// The paragraphs a reader sees below the second-level heading `title`, each
/// joined to one line. Fences, HTML comments and indented code are left out.
fn paragraphs(guide: &str, title: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut inside = false;
    let mut fence = None;
    let mut comment = false;
    let mut open = String::new();
    for line in guide.lines().chain([""]) {
        let text = line.trim();
        let block = indent(line) < 4;
        if let Some((mark, length)) = fence {
            if block && text.len() >= length && text.chars().all(|c| c == mark) {
                fence = None;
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
            Some(('~', run('~')))
        } else if run('`') >= 3 && !text[run('`')..].contains('`') {
            Some(('`', run('`')))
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
        let was_inside = inside;
        if hashes && run('#') <= 2 {
            inside = run('#') == 2 && after.trim() == title;
        } else if underline {
            inside = run('-') > 0 && paragraph == title;
        }
        if was_inside && !underline && !paragraph.is_empty() {
            found.push(without_comments(&paragraph));
        }
        fence = opened;
        comment = hidden && !text.contains("-->");
    }
    found
}

fn has_explanation(guide: &str) -> bool {
    paragraphs(guide, SECTION.trim_start_matches("## "))
        .iter()
        .any(|text| explains_counts(text))
}

fn explanation() -> String {
    GUIDE
        .split("\n\n")
        .find(|text| explains_counts(text))
        .unwrap()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn svg_guide_explains_counts() {
    assert!(has_explanation(GUIDE));
}

#[test]
fn svg_guide_accepts_wraps() {
    let text = explanation();
    for paragraph in [text.clone(), text.replace(' ', "\n")] {
        let guide = format!(
            "## Output and errors\n\nOther prose.\n\n{SECTION}\n\nNotes.\n\n{paragraph}\n\n## 3D view"
        );
        assert!(has_explanation(&guide));
    }
}

#[test]
fn svg_guide_rejects_drift() {
    let text = explanation();
    let check = |case: &str, changed: String| {
        assert!(has_explanation(&format!("{SECTION}\n\n{text}")));
        assert!(
            !has_explanation(&format!("{SECTION}\n\n{changed}")),
            "{case}"
        );
    };
    for fact in FACTS {
        check(fact, text.replace(fact, ""));
    }
    check("moved", format!("## 3D view\n\n{text}"));
    check("fenced", format!("```text\n{text}\n```"));
    check("commented", format!("<!--\n{text}\n-->"));
    check("inline comment", format!("<!-- {text} -->"));
    check("placeholder included", text.replace("excludes", "includes"));
}

fn indented(text: &str, width: usize) -> String {
    text.lines()
        .map(|line| format!("{}{line}\n", " ".repeat(width)))
        .collect()
}

#[test]
fn svg_guide_reads_visible_text() {
    let text = GUIDE
        .split("\n\n")
        .find(|text| explains_counts(text))
        .unwrap();
    let (first, rest) = text.split_once('\n').unwrap();
    let (code, inner) = (indented(text, 4), indented(rest, 4));
    let cases = [
        // Hidden from a reader of the guide.
        (false, "comment", format!("<!--\n{text}\n-->")),
        (
            false,
            "comment with blanks",
            format!("<!--\n\n{text}\n\n-->"),
        ),
        (
            false,
            "comment in a paragraph",
            format!("Notes <!-- {text} --> end."),
        ),
        (false, "indented by 4", code.clone()),
        (
            false,
            "indented by a tab",
            format!("\t{}", text.replace('\n', "\n\t")),
        ),
        (false, "indented after a fence", format!("```\n```\n{code}")),
        (false, "tilde fence", format!("~~~\n\n{text}\n\n~~~")),
        (
            false,
            "shorter marker",
            format!("~~~~\n~~~\n\n{text}\n\n~~~~"),
        ),
        (
            false,
            "shorter backticks",
            format!("````\n```\n\n{text}\n\n````"),
        ),
        (false, "other marker", format!("~~~\n```\n\n{text}\n\n~~~")),
        (
            false,
            "marker with text",
            format!("```\n``` sh\n\n{text}\n\n```"),
        ),
        (
            false,
            "marker indented by 4",
            format!("```\n    ```\n\n{text}\n\n```"),
        ),
        (false, "fence without an end", format!("```\n\n{text}")),
        // Published in another section.
        (false, "new H1", format!("# Other\n\n{text}")),
        (false, "new H2", format!("## Other\n\n{text}")),
        (false, "underlined H1", format!("Other\n===\n\n{text}")),
        (false, "underlined H2", format!("Other\n---\n\n{text}")),
        // Visible in the section.
        (true, "unchanged", text.to_owned()),
        (true, "new H3", format!("### More\n\n{text}")),
        (true, "after a fence", format!("~~~~\n~~~~\n{text}")),
        (
            true,
            "longer closing marker",
            format!("```\n  `````  \n{text}"),
        ),
        (true, "after a comment", format!("<!--\nnote\n-->\n{text}")),
        (
            true,
            "after a short comment",
            format!("<!-- note -->\n{text}"),
        ),
        (true, "indented by 1", indented(text, 1)),
        (true, "indented by 3", indented(text, 3)),
        (true, "indented continuation", format!("{first}\n{inner}")),
        (true, "hash without a space", format!("#1 note\n{text}")),
    ];
    let mut wrong = Vec::new();
    for (expected, case, changed) in cases {
        let guide = GUIDE.replace(text, &changed);
        for (ends, guide) in [("CRLF", guide.replace('\n', "\r\n")), ("LF", guide)] {
            if has_explanation(&guide) != expected {
                wrong.push(format!("{case} ({ends})"));
            }
        }
    }
    assert!(wrong.is_empty(), "wrong result: {wrong:#?}");
}
