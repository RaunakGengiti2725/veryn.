use std::collections::BTreeSet;

const GUIDE: &str = include_str!("../../../docs/wave1-syntax.md");
const RESULTS: &str = include_str!("../../../docs/conformance-blockers.md");
const TITLE: &str = "## Saved results by language";

// Headings and list items start new blocks, so an inline comment in
// preceding prose cannot hide them. Only track block comments and fences.
fn visible(text: &str) -> impl Iterator<Item = &str> {
    let mut fence: Option<(char, usize)> = None;
    let mut comment = false;
    let mut in_list = false;
    let mut paragraph = false;
    text.lines().filter_map(move |raw| {
        let line = raw.trim_start_matches(' ');
        if comment {
            comment = !line.contains("-->");
            return None;
        }
        // Both documents use flush-left "- " items. Blank lines can
        // separate an item from an indented fence in its content.
        let indent = raw.len() - line.len();
        let opens_fence = line.starts_with("~~~")
            || (line.starts_with("```") && !line.trim_start_matches('`').contains('`'));
        // Ordinary prose can continue a list paragraph without indentation
        // until a blank line or another block interrupts it.
        let prose = fence.is_none()
            && !opens_fence
            && !line.starts_with("<!--")
            && heading_parts(line).is_none()
            && !line.trim().is_empty();
        if in_list && indent < 2 && !line.trim().is_empty() && !(paragraph && prose) {
            // Leaving the item ends its fence. A dedented delimiter
            // can therefore open a new fence at the document level.
            in_list = false;
            fence = None;
        }
        paragraph = prose;
        if indent > 3 || line.starts_with('\t') {
            return None;
        }
        let line = line.trim_end();
        if let Some((ch, width)) = fence {
            if line.len() >= width && line.trim_start_matches(ch).is_empty() {
                fence = None;
            }
            return None;
        }
        if line.starts_with("<!--") {
            comment = !line.contains("-->");
            return None;
        }
        if opens_fence {
            let ch = char::from(line.as_bytes()[0]);
            fence = Some((ch, line.len() - line.trim_start_matches(ch).len()));
            return None;
        }
        if raw.starts_with("- ") {
            in_list = true;
        }
        Some(line)
    })
}

// Keep the heading level and text separate. A trailing note contributes
// no anchor text and a tab separates the opening hashes just like a space.
fn heading_parts(line: &str) -> Option<(usize, &str)> {
    let text = line.trim_start_matches('#');
    let level = line.len() - text.len();
    if !(1..=6).contains(&level) || !(text.is_empty() || text.starts_with([' ', '\t'])) {
        return None;
    }
    let mut text = text.trim();
    // Removing a note first could turn literal hashes into an ATX closing sequence.
    let bare = text.trim_end_matches('#');
    if bare.ends_with([' ', '\t']) {
        text = bare.trim_end();
    }
    while let Some((before, note)) = text.rsplit_once("<!--") {
        if !note.ends_with("-->") || note[..note.len() - 3].contains("-->") {
            break;
        }
        text = before.trim_end();
    }
    Some((level, text))
}

// For these ASCII ATX headings, punctuation such as the slash is
// discarded in the fragment. A different heading can claim the same URL.
fn fragment(line: &str) -> Option<String> {
    let (_, text) = heading_parts(line)?;
    Some(
        text.trim()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' '))
            .map(|c| {
                if c == ' ' {
                    '-'
                } else {
                    c.to_ascii_lowercase()
                }
            })
            .collect(),
    )
}

fn is_bullet(line: &str) -> bool {
    let Some((marker, _)) = line.split_once([' ', '\t']) else {
        return false;
    };
    matches!(marker, "-" | "*" | "+")
        || marker
            .strip_suffix(['.', ')'])
            .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

fn matches_guide(guide: &str, results: &str) -> bool {
    let mut ids = BTreeSet::new();
    let mut bullets = BTreeSet::new();
    let mut in_section = false;
    let mut seen = false;
    for line in visible(guide) {
        if let Some((1 | 2, _)) = heading_parts(line) {
            in_section = heading_parts(line) == heading_parts(TITLE);
            if in_section && seen {
                return false;
            }
            seen |= in_section;
        }
        if let Some(row) = line.strip_prefix("| `") {
            let Some((id, _)) = row.split_once("` |") else {
                return false;
            };
            if !ids.insert(id) {
                return false;
            }
        }
        if in_section && is_bullet(line) && !bullets.insert(line) {
            return false;
        }
    }
    let results: Vec<_> = visible(results)
        .filter_map(|line| fragment(line).map(|key| (key, line)))
        .collect();
    ids.len() == 5
        && ids.len() == bullets.len()
        && ids.iter().all(|id| {
            let bullet = format!("- [{id}](conformance-blockers.md#tree-sitter{id})");
            let heading = format!("tree-sitter/{id}");
            let key = format!("tree-sitter{id}");
            let mut targets = results.iter().filter(|(slug, _)| *slug == key);
            bullets.contains(bullet.as_str())
                && targets
                    .next()
                    .is_some_and(|(_, line)| heading_parts(line) == Some((2, heading.as_str())))
                && targets.next().is_none()
        })
}

#[test]
fn saved_links_match_guide() {
    assert!(matches_guide(GUIDE, RESULTS));
}

#[test]
fn saved_links_accept_reordering() {
    assert!(matches_guide(GUIDE, RESULTS));
    let prose = format!("Write `<!--` to begin a comment.\n\n{GUIDE}");
    assert!(matches_guide(&prose, RESULTS));
    let hidden = "<!--\n* [go](conformance-blockers.md#tree-sittergo)\n-->";
    assert!(matches_guide(&format!("{GUIDE}\n{hidden}"), RESULTS));
    assert!(matches_guide(
        GUIDE,
        &format!("<!--\n## tree-sittergo\n-->\n{RESULTS}")
    ));
    let mut lines: Vec<_> = GUIDE.lines().collect();
    for prefix in ["| `", "- ["] {
        let first = lines.iter().position(|l| l.starts_with(prefix)).unwrap();
        let last = lines.iter().rposition(|l| l.starts_with(prefix)).unwrap();
        let original = lines[first];
        lines.swap(first, last);
        assert_ne!(lines[first], original);
    }
    lines.push("\nSee the matrix for details.");
    let mut sections: Vec<_> = RESULTS.split("\n## ").collect();
    sections[1..].reverse();
    assert_ne!(sections.join("\n## "), RESULTS);
    assert!(matches_guide(&lines.join("\n"), &sections.join("\n## ")));
}

#[test]
fn saved_links_reject_drift() {
    assert!(matches_guide(GUIDE, RESULTS));
    let bullet = "- [go](conformance-blockers.md#tree-sittergo)";
    let heading = "## tree-sitter/go";
    for collision in ["## tree-sittergo", "### TREE-SITTER/GO", "# tree-sitter.go"] {
        let changed = RESULTS.replace(heading, &format!("{collision}\n{heading}"));
        assert!(!matches_guide(GUIDE, &changed), "{collision}");
    }
    for marker in ["*", "+", "-", "1.", "2)"] {
        let extra = format!("{GUIDE}\n{marker} [go](conformance-blockers.md#tree-sittergo)");
        assert!(!matches_guide(&extra, RESULTS), "{marker}");
    }
    assert!(!matches_guide(&format!("<!--\n{GUIDE}\n-->"), RESULTS));
    let swapped = GUIDE
        .replace("#tree-sittergo)", "#swap)")
        .replace("#tree-sitterjava)", "#tree-sittergo)")
        .replace("#swap)", "#tree-sitterjava)");
    // Both destinations still exist after the swap.
    for id in ["go", "java"] {
        assert!(swapped.contains(&format!("#tree-sitter{id})")));
        assert!(RESULTS.lines().any(|l| l == format!("## tree-sitter/{id}")));
    }
    assert!(!matches_guide(&swapped, RESULTS));
    let moved = format!("{bullet}\n\n{}", GUIDE.replace(bullet, ""));
    assert!(!matches_guide(&moved, RESULTS));
    assert!(!matches_guide(
        &GUIDE.replace("| `go` |", "| `other` |"),
        RESULTS
    ));
    for replacement in [
        String::new(),
        format!("{bullet}\n{bullet}"),
        bullet.replace("tree-sittergo", "tree-sitterjava"),
        bullet.replace("tree-sitter", "tree-sitter-"),
        bullet.replace("conformance-blockers.md", "other.md"),
        format!("## Other\n{bullet}"),
        format!("```\n{bullet}\n```"),
        format!("<!--\n{bullet}\n-->"),
        format!("    {bullet}"),
    ] {
        assert!(
            !matches_guide(&GUIDE.replace(bullet, &replacement), RESULTS),
            "{replacement}"
        );
    }
    for replacement in [
        String::new(),
        format!("{heading}\n{heading}"),
        format!("~~~\n{heading}\n~~~"),
        format!("<!--\n{heading}\n-->"),
    ] {
        assert!(
            !matches_guide(GUIDE, &RESULTS.replace(heading, &replacement)),
            "{replacement}"
        );
    }
    assert!(matches_guide(GUIDE, RESULTS));
}

#[test]
fn saved_links_distinguish_visible_headings() {
    let heading = "## tree-sitter/go";
    assert!(matches_guide(GUIDE, RESULTS));
    assert_eq!(RESULTS.matches(heading).count(), 1);
    for (shape, visible) in [
        ("@", true),
        ("    <!--\n@\n-->", true),
        ("\t<!--\n@\n-->", true),
        ("   <!--\n@\n-->", false),
        ("Text ``<!--``\n@\n-->", true),
        ("Text <!--\n@\n-->", true),
        ("~~~ text `x`\n@\n~~~", false),
        ("~~~\n    ~~~\n@\n~~~", false),
        ("~~~\n\t~~~\n@\n~~~", false),
        ("##\ttree-sitter/go", true),
        ("@ <!-- note -->", true),
        ("@<!-- note --> ##", true),
        ("@ ##<!-- note -->", false),
        ("@ <!-- note --> ##", true),
        ("@ ## <!-- note -->", false),
        ("~~~md\n@\n~~~", false),
        ("``` txt `x`\n@\n", true),
    ] {
        let replacement = format!("\n\n{}\n\n", shape.replace('@', heading));
        let single = RESULTS.replacen(heading, &replacement, 1);
        let paired = RESULTS.replacen(heading, &format!("{replacement}{heading}"), 1);
        assert_eq!(matches_guide(GUIDE, &single), visible, "single {shape:?}");
        assert_eq!(matches_guide(GUIDE, &paired), !visible, "paired {shape:?}");
    }
    assert!(matches_guide(GUIDE, RESULTS));
}

#[test]
fn saved_links_respect_list_fences() {
    let bullet = "- [go](conformance-blockers.md#tree-sittergo)";
    let heading = "## tree-sitter/go";
    for marker in ["~~~~", "````"] {
        let away = format!("Paragraph.\n\n  {marker}\n{marker}\n\n{heading}");
        assert!(matches_guide(GUIDE, &RESULTS.replace(heading, &away)));
        let ch = &marker[..1];
        for (prefix, shown) in [("", false), ("\n", true), ("\n  ", false)] {
            let replacement = format!(
                "{prefix}Paragraph.\n\n   {marker}{ch} md\n {marker}{ch}{ch}  \n\n{bullet}"
            );
            let changed = GUIDE.replace(bullet, &replacement);
            assert_eq!(
                matches_guide(&changed, RESULTS),
                shown,
                "continuation {replacement:?}"
            );
        }
        for open in 0..=3 {
            for close in 0..=3 {
                let pair = format!(
                    "{}{marker}\n{}{marker}\n\n",
                    " ".repeat(open),
                    " ".repeat(close)
                );
                let shown = !matches!((open, close), (2 | 3, 0 | 1));
                let guide = GUIDE.replace(bullet, &format!("{pair}{bullet}"));
                let results = RESULTS.replace(heading, &format!("{pair}{heading}"));
                assert_eq!(matches_guide(&guide, RESULTS), shown, "bullet {pair:?}");
                assert_eq!(matches_guide(GUIDE, &results), shown, "heading {pair:?}");
            }
        }
    }
}
