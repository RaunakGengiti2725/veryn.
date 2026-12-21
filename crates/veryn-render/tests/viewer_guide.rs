const GUIDE: &str = include_str!("../../../docs/whyflow.md");
const TEMPLATE: &str = include_str!("../src/view3d.rs");
const CONTROLS: [(&str, &str); 3] = [
    ("prev", "Previous node"),
    ("next", "Next node"),
    ("reset", "Reset view"),
];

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

fn names_controls(guide: &str, template: &str) -> bool {
    let section = paragraphs(guide, "3D view");
    CONTROLS.iter().all(|(id, label)| {
        let attribute = format!(r#"id="{id}""#);
        let visible = template
            .split_once(&format!("<button {attribute}"))
            .and_then(|(_, button)| button.split_once('>'))
            .and_then(|(_, content)| content.split_once("</button>"))
            .map(|(text, _)| text);
        let emphasized = format!("**{label}**");
        section.iter().any(|text| text.contains(&emphasized))
            && template.matches(&attribute).count() == 1
            && visible == Some(*label)
    })
}

#[test]
fn viewer_guide_names_controls() {
    assert!(names_controls(GUIDE, TEMPLATE));
    let reworded = "# Guide\n## 3D view\nUse **Reset view**, **Next node** or **Previous node**.";
    assert!(names_controls(reworded, TEMPLATE));
}

#[test]
fn viewer_guide_rejects_misplaced_labels() {
    let moved = GUIDE.replace("**Previous node**", "Previous node").replace(
        "## Output and errors",
        "## Output and errors\n\n**Previous node**",
    );
    assert!(
        !names_controls(&moved, TEMPLATE),
        "label moved outside 3D view"
    );

    let duplicate = TEMPLATE.replace(
        r#"<button id="prev""#,
        r#"<button id="prev">Previous node</button><button id="prev""#,
    );
    assert!(!names_controls(GUIDE, &duplicate), "duplicate ID");

    let swapped = TEMPLATE
        .replace(">Previous node<", ">temporary<")
        .replace(">Next node<", ">Previous node<")
        .replace(">temporary<", ">Next node<");
    assert!(!names_controls(GUIDE, &swapped), "swapped labels");

    let attribute_only = TEMPLATE.replace(">Previous node</button>", ">Back</button>");
    assert!(!names_controls(GUIDE, &attribute_only), "attribute only");
}

fn indented(text: &str, width: usize) -> String {
    text.lines()
        .map(|line| format!("{}{line}\n", " ".repeat(width)))
        .collect()
}

#[test]
fn viewer_guide_reads_visible_text() {
    let text = GUIDE
        .split("\n\n")
        .find(|text| text.contains("**Previous node**"))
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
            if names_controls(&guide, TEMPLATE) != expected {
                wrong.push(format!("{case} ({ends})"));
            }
        }
    }
    assert!(wrong.is_empty(), "wrong result: {wrong:#?}");
}

const VIEWER: &str = include_str!("../src/view3d/viewer.js");

fn describes_captions(guide: &str, viewer: &str) -> bool {
    let section = paragraphs(guide, "3D view");
    let mut captions = section.iter().filter(|p| p.contains("same caption"));
    let Some(text) = captions.next() else {
        return false;
    };
    if captions.next().is_some()
        || !text.contains(
            "same caption, select each one to see its full single-line label in the details panel",
        )
        || !text.contains("up to 25 Unicode scalar values in full")
        || !text.contains("the first 22 followed by three ASCII periods (`...`)")
        || !text.contains("This can split an emoji between its code points")
    {
        return false;
    }

    // Only inspect the two branches in the scalar loop of shortCaption.
    let Some((_, body)) = viewer.split_once("function shortCaption(text) {") else {
        return false;
    };
    let mut lines = body
        .lines()
        .take(10)
        .map(str::trim)
        .take_while(|line| *line != "}");
    lines.any(|line| line == "for (const scalar of text) {")
        && lines.next() == Some("count++;")
        && lines.next() == Some(r#"if (count > 25) return text.slice(0, prefixEnd) + "...";"#)
        && lines.next() == Some("if (count <= 22) prefixEnd += scalar.length;")
}

#[test]
fn viewer_guide_caption_rule() {
    assert!(describes_captions(GUIDE, VIEWER));
    assert!(describes_captions(
        &GUIDE.replace('\n', "\r\n"),
        &VIEWER.replace('\n', "\r\n")
    ));
}

#[test]
fn viewer_guide_caption_drift() {
    let guide = GUIDE.replace("\r\n", "\n");
    let paragraph = guide
        .split("\n\n")
        .find(|p| p.contains("same caption"))
        .unwrap();
    let text = paragraph.lines().collect::<Vec<_>>().join(" ");
    assert!(describes_captions(&guide.replace(paragraph, &text), VIEWER));
    for (original, replacement) in [
        ("25 Unicode", "26 Unicode"),
        ("the first 22", "the first 23"),
        ("three ASCII periods", "one ellipsis"),
        ("`...`", "`…`"),
        ("select each one", "hover over each one"),
        ("full single-line label", "short caption"),
        ("details panel", "canvas"),
        ("can split an emoji", "preserves an emoji"),
    ] {
        let changed = guide.replace(paragraph, &text.replace(original, replacement));
        assert!(!describes_captions(&changed, VIEWER), "{original}");
    }
    for replacement in [
        format!("~~~text\n{paragraph}\n~~~"),
        format!("<!--\n{paragraph}\n-->"),
        format!("## Other\n\n{paragraph}"),
        format!("{paragraph}\n\n{paragraph}"),
        text.replace("The canvas", "\n\nThe canvas"),
    ] {
        let changed = guide.replace(paragraph, &replacement);
        assert!(!describes_captions(&changed, VIEWER), "{replacement}");
    }
    for (original, replacement) in [
        (
            "function shortCaption(text) {",
            "function shortCaption(text) {\n}\nfunction other(text) {",
        ),
        ("count > 25", "count >= 25"),
        ("count <= 22", "count <= 23"),
        (r#"+ "...";"#, r#"+ "…";"#),
    ] {
        let changed = VIEWER.replace(original, replacement);
        assert!(!describes_captions(&guide, &changed), "{original}");
    }
}

fn describes_shortcuts(guide: &str) -> bool {
    let section = paragraphs(guide, "3D view");
    let mentions = section
        .iter()
        .flat_map(|p| p.matches("Ctrl, Command or Alt"));
    mentions.count() == 1
        && section.windows(3).any(|group| {
            let advice = &group[1];
            group[0].contains("Left and Right to select nodes")
                && group[2].contains("same caption")
                && advice.contains("keys and scrolling work on their own")
                && advice.contains("can use Shift to type `+`")
                && advice.contains("If you hold Ctrl, Command or Alt while pressing")
                && advice.contains("keys or scrolling, the map leaves the input to the browser.")
        })
}

#[test]
fn viewer_guide_shortcut_advice() {
    let guide = GUIDE.replace("\r\n", "\n");
    assert!(describes_shortcuts(&guide));
    assert!(describes_shortcuts(&format!("{guide}\nUnrelated text.\n")));
    assert!(describes_shortcuts(&guide.replace('\n', "\r\n")));
}

#[test]
fn viewer_guide_shortcut_drift() {
    let guide = GUIDE.replace("\r\n", "\n");
    let paragraph = guide
        .split("\n\n")
        .find(|p| p.contains("Ctrl, Command or Alt"))
        .unwrap();
    let text = paragraph.lines().collect::<Vec<_>>().join(" ");
    assert!(describes_shortcuts(&guide.replace(paragraph, &text)));
    for changed in [
        text.replace("Ctrl, ", ""),
        text.replace(", Command", ""),
        text.replace(" or Alt", ""),
        text.replace("Shift", "Ctrl"),
        text.replace("browser", "map"),
        text.replace(" and scrolling", ""),
        text.replace(" or scrolling", ""),
        format!("{paragraph}\n\n{paragraph}"),
        format!("~~~text\n{paragraph}\n~~~"),
        text.replace("type `+`", "type `-`"),
    ]
    .map(|replacement| {
        assert_ne!(replacement, text);
        guide.replace(paragraph, &replacement)
    })
    .into_iter()
    .chain([format!("{}\n\n{paragraph}", guide.replace(paragraph, ""))])
    {
        assert_ne!(changed, guide);
        assert!(!describes_shortcuts(&changed));
        assert!(!describes_shortcuts(&changed.replace('\n', "\r\n")));
    }
}
