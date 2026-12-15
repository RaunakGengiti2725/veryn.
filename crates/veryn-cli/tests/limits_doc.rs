use veryn_core::{canon::to_compact_string, evidence::UnknownCause, report::project::SyntaxState};

const DOC: &str = include_str!("../../../docs/limits.md");
const README: &str = include_str!("../../../README.md");

fn section<'a>(doc: &'a str, heading: &str) -> &'a str {
    let start = doc
        .find(heading)
        .unwrap_or_else(|| panic!("missing heading {heading}"));
    let after = &doc[start + heading.len()..];
    let after = after.strip_prefix('\n').unwrap_or(after);
    match after.find("\n## ") {
        Some(end) => &after[..end],
        None => after,
    }
}

#[test]
fn limits_doc_lists_every_unknown_cause() {
    let body = section(DOC, "## Unknown causes");
    let mut names = Vec::new();
    for line in body.lines().filter(|line| line.starts_with("| `")) {
        let cells: Vec<&str> = line
            .trim()
            .strip_prefix('|')
            .and_then(|s| s.strip_suffix('|'))
            .unwrap_or_else(|| panic!("malformed table row: {line}"))
            .split('|')
            .map(str::trim)
            .collect();
        assert_eq!(cells.len(), 3, "expected 3 cells in row: {line}");
        let name = cells[0]
            .strip_prefix('`')
            .and_then(|s| s.strip_suffix('`'))
            .unwrap_or_else(|| panic!("cause cell must be backticked: {}", cells[0]));
        names.push(name);
        for (idx, cell) in [cells[1], cells[2]].into_iter().enumerate() {
            assert!(!cell.is_empty(), "empty cell {idx} for {name}");
            assert!(
                cell.ends_with('.'),
                "cell {idx} for {name} must end with '.': {cell}"
            );
            for banned in ["TODO", "TBD", "will be"] {
                assert!(
                    !cell.contains(banned),
                    "cell {idx} for {name} contains {banned:?}: {cell}"
                );
            }
        }
    }

    let mut expected: Vec<&str> = UnknownCause::ALL.iter().map(|c| c.as_str()).collect();
    expected.sort_unstable();
    assert_eq!(names.len(), 20);
    assert_eq!(names, expected);
}

#[test]
fn limits_doc_names_every_syntax_state() {
    let body = section(DOC, "## Syntax-only sinks");
    let variants = [SyntaxState::UnknownUnsupportedLanguage];
    for variant in variants {
        let label = match variant {
            SyntaxState::UnknownUnsupportedLanguage => "Unknown(UnsupportedLanguage)",
        };
        assert!(
            body.contains(label),
            "Syntax-only sinks section must contain {label}"
        );
    }
    let compact = to_compact_string(&SyntaxState::UnknownUnsupportedLanguage);
    assert!(
        body.contains(&compact),
        "Syntax-only sinks section must contain canonical JSON {compact}"
    );
}

#[test]
fn limits_doc_headings_are_fixed() {
    let headings: Vec<&str> = DOC
        .lines()
        .filter(|line| line.starts_with("# ") || line.starts_with("## "))
        .collect();
    assert_eq!(
        headings,
        vec![
            "# Limits and Unknown results",
            "## Unknown causes",
            "## Syntax-only sinks",
            "## What Unknown does not mean",
        ]
    );
}

#[test]
fn limits_doc_makes_no_safety_claims() {
    let exception_prefix = "- veryn. never calls code";
    let banned = [
        "safe",
        "secure",
        "verified",
        "proven",
        "guarantee",
        "guaranteed",
    ];
    let mut exception_count = 0usize;
    for (line_no, line) in DOC.lines().enumerate() {
        if line.starts_with(exception_prefix) {
            exception_count += 1;
            continue;
        }
        for word in line.split(|c: char| !c.is_ascii_alphanumeric()) {
            let lower = word.to_ascii_lowercase();
            assert!(
                !banned.contains(&lower.as_str()),
                "forbidden word {word:?} on line {}: {line}",
                line_no + 1
            );
        }
    }
    assert_eq!(
        exception_count, 1,
        "exception bullet must occur exactly once"
    );
}

#[test]
fn readme_links_limits_doc() {
    let expected = "- [docs/limits.md](docs/limits.md) lists every Unknown cause, when it appears and what you can change.";
    let body = section(README, "## Honest limits");
    let last_bullet = body
        .lines()
        .rfind(|line| line.starts_with("- "))
        .expect("Honest limits section must contain bullets");
    assert_eq!(last_bullet, expected);
    assert_eq!(
        README.matches(expected).count(),
        1,
        "limits doc bullet must occur exactly once in README.md"
    );
}
