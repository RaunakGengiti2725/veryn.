//! `docs/grammars.md` agrees with the grammar registry and with `classify`.
use std::{collections::BTreeSet, path::Path};
use veryn_core::id::RepoPath;
use veryn_lang::universal::{Grammar, REGISTRY, SourceKind, classify};

const DOC: &str = include_str!("../../../docs/grammars.md");
const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const HEADER: [&str; 2] = [
    "| Grammar ID | Suffixes | Grammar release | Example |",
    "| --- | --- | --- | --- |",
];

fn kind(path: &str) -> SourceKind {
    classify(&RepoPath::new(path).unwrap())
}

/// The whole row for `grammar` when its example is `cases.<ext>`.
fn row(grammar: Grammar, ext: &str) -> String {
    let id = grammar.id();
    let suffixes: Vec<_> = grammar
        .extensions()
        .iter()
        .map(|ext| format!("`.{ext}`"))
        .collect();
    format!(
        "| `{id}` | {} | {} | [cases.{ext}](../fixtures/conformance/{id}/cases.{ext}) |",
        suffixes.join(", "),
        grammar.version()
    )
}

/// Reads the only table in `doc`. Every line with a pipe belongs to it, and
/// every row must equal the registry's row in full, so no text is skipped.
/// Returns the example path of each grammar, relative to the repository root.
fn table(doc: &str) -> Result<Vec<(Grammar, String)>, String> {
    let lines: Vec<_> = doc.lines().collect();
    let piped = |line: &&str| line.contains('|');
    let start = lines.iter().position(piped).ok_or("no table")?;
    visible(&lines, start)?;
    // This guide separates tables with an ASCII blank line. Deliberately
    // exclude some valid layouts rather than parse inline Markdown.
    if start > 0 && !lines[start - 1].trim_matches([' ', '\t']).is_empty() {
        return Err(format!("missing boundary at line {}", start + 1));
    }
    let len = lines[start..].iter().take_while(|line| piped(line)).count();
    if lines[start + len..].iter().any(piped) {
        return Err("a table line is outside the table".into());
    }
    let rows = lines[start..start + len]
        .strip_prefix(&HEADER)
        .ok_or("unexpected header")?;
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for line in rows {
        let id = line.split('`').nth(1).unwrap_or_default();
        let grammar = *REGISTRY
            .iter()
            .find(|grammar| grammar.id() == id)
            .ok_or_else(|| format!("unknown grammar: {line}"))?;
        let ext = grammar
            .extensions()
            .iter()
            .find(|ext| *line == row(grammar, ext))
            .ok_or_else(|| format!("{id}: row differs from the registry: {line}"))?;
        if !seen.insert(grammar) {
            return Err(format!("{id}: duplicate row"));
        }
        out.push((grammar, format!("fixtures/conformance/{id}/cases.{ext}")));
    }
    match REGISTRY.iter().find(|grammar| !seen.contains(grammar)) {
        Some(grammar) => Err(format!("{}: missing row", grammar.id())),
        None => Ok(out),
    }
}

#[test]
fn grammar_guide_covers_registry() {
    let rows = table(DOC).unwrap();
    assert_eq!(rows.len(), REGISTRY.len());
}

#[test]
fn grammar_guide_examples_match_classify() {
    let unsupported = |suffix: Option<&str>| SourceKind::Unsupported(suffix.map(str::to_owned));
    let expected = [
        ("parser.c", SourceKind::Grammar(Grammar::C)),
        ("parser.C", SourceKind::Grammar(Grammar::Cpp)),
        ("parser.h", SourceKind::Grammar(Grammar::C)),
        ("parser.H", SourceKind::Grammar(Grammar::Cpp)),
        ("main.PY", SourceKind::Grammar(Grammar::Python)),
        ("run.exs", SourceKind::Grammar(Grammar::Elixir)),
        ("archive.test.js", SourceKind::Grammar(Grammar::Javascript)),
        ("index.d.ts", SourceKind::Declaration),
        ("index.D.MTS", SourceKind::Declaration),
        ("index.d.cts", SourceKind::Declaration),
        ("index.d.tsx", SourceKind::Grammar(Grammar::Tsx)),
        ("a.b.XyZ", unsupported(Some("XyZ"))),
        (".bashrc", unsupported(Some("bashrc"))),
        ("tools.py/script", unsupported(None)),
        ("Makefile", unsupported(None)),
    ];
    let mut lines = Vec::new();
    for (name, want) in expected {
        assert_eq!(kind(name), want, "{name}");
        lines.push(match want {
            SourceKind::Grammar(grammar) => format!("- `{name}`: `{}`", grammar.id()),
            SourceKind::Declaration => format!("- `{name}`: declaration"),
            SourceKind::Unsupported(Some(suffix)) => {
                format!("- `{name}`: unsupported, suffix `{suffix}`")
            }
            SourceKind::Unsupported(None) => format!("- `{name}`: unsupported, no suffix"),
        });
    }
    examples_visible(DOC).unwrap();
    let mut examples = DOC.lines();
    assert!(examples.position(|line| line == "Examples:").unwrap() > 0);
    assert_eq!(examples.next(), Some(""));
    let listed: Vec<_> = examples.take_while(|line| !line.is_empty()).collect();
    assert_eq!(listed, lines);
}

#[test]
fn grammar_guide_case_links_exist() {
    for (grammar, path) in table(DOC).unwrap() {
        assert_eq!(kind(&path), SourceKind::Grammar(grammar), "{path}");
        assert!(Path::new(ROOT).join(&path).is_file(), "missing {path}");
    }
}

#[test]
fn grammar_guide_rejects_drift() {
    table(DOC).unwrap();
    let doc = DOC.replace("\r\n", "\n");
    let doc = doc.as_str();
    let lua = row(Grammar::Lua, "lua");
    let go = row(Grammar::Go, "go");
    let differs = |id: &str| format!("{id}: row differs from the registry");
    for (name, old, new, error) in [
        (
            "wrong version",
            &lua,
            lua.replace(Grammar::Lua.version(), "9.9.9"),
            differs("lua"),
        ),
        (
            "added suffix",
            &lua,
            lua.replace("`.lua`", "`.lua`, `.luau`"),
            differs("lua"),
        ),
        (
            "removed suffix",
            &row(Grammar::Elixir, "ex"),
            row(Grammar::Elixir, "ex").replace(", `.exs`", ""),
            differs("elixir"),
        ),
        (
            "swapped link",
            &go,
            go.replace("/go/cases.go", "/java/cases.java"),
            differs("go"),
        ),
        (
            "trailing text in a cell",
            &go,
            go.replace("`.go` |", "`.go` and more |"),
            differs("go"),
        ),
        (
            "text after the row",
            &go,
            format!("{go} more"),
            differs("go"),
        ),
        (
            "missing row",
            &format!("{go}\n"),
            String::new(),
            "go: missing row".into(),
        ),
        (
            "duplicate row",
            &go,
            format!("{go}\n{go}"),
            "go: duplicate row".into(),
        ),
        (
            "unregistered row",
            &go,
            format!("{go}\n| `zig` | `.zig` | 1.0.0 | none |"),
            "unknown grammar".into(),
        ),
        (
            "row outside the table",
            &"\nExamples:\n".to_owned(),
            format!("\n{go}\n\nExamples:\n"),
            "a table line is outside the table".into(),
        ),
    ] {
        assert_eq!(doc.matches(old.as_str()).count(), 1, "{name}");
        let changed = doc.replace(old.as_str(), &new);
        assert_ne!(changed, doc, "{name}");
        let found = table(&changed).expect_err(name);
        assert!(found.starts_with(&error), "{name}: {found}");
    }
}

// Track only standalone fences and comments in the guide's top-level layout.
fn visible(lines: &[&str], index: usize) -> Result<(), String> {
    let mut comment = false;
    let mut fence = None;
    for &line in &lines[..index] {
        if comment {
            comment = !line.contains("-->");
            continue;
        }
        let body = line.trim_start_matches(' ');
        // Examples follows a dash list. A nonblank line outside its
        // two-space content can end a nested fence, turning the apparent
        // closer into a new opener. Check content as well as delimiters.
        if lines[index] == "Examples:"
            && matches!(fence, Some((_, _, 2..)))
            && line.len() - body.len() < 2
            && !body.trim_matches([' ', '\t']).is_empty()
        {
            return Err(format!("hidden at line {}", index + 1));
        }
        if line.len() - body.len() > 3 {
            continue;
        }
        if fence.is_none() && body.starts_with("<!--") {
            comment = !body.contains("-->");
            continue;
        }
        let Some(ch @ ('`' | '~')) = body.chars().next() else {
            continue;
        };
        let tail = body.trim_start_matches(ch);
        let width = body.len() - tail.len();
        if let Some((open, n, _)) = fence {
            if ch == open && width >= n && tail.trim_matches([' ', '\t']).is_empty() {
                fence = None;
            }
        } else if width >= 3 && (ch == '~' || !tail.contains('`')) {
            fence = Some((ch, width, line.len() - body.len()));
        }
    }
    if comment || fence.is_some() {
        return Err(format!("hidden at line {}", index + 1));
    }
    Ok(())
}

fn examples_visible(doc: &str) -> Result<(), String> {
    let lines: Vec<_> = doc.lines().collect();
    let mut markers = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| **line == "Examples:");
    let (index, _) = markers.next().ok_or("missing Examples marker")?;
    if markers.next().is_some() || lines.get(index + 1) != Some(&"") {
        return Err("duplicate marker or invalid separator".into());
    }
    visible(&lines, index)?;
    Ok(())
}

const HIDDEN: [(&str, &str); 4] = [
    ("<!--", "-->"),
    ("```", "```"),
    ("~~~", "~~~"),
    ("````\n```", "````"),
];

#[test]
fn grammar_guide_requires_visible_table() {
    let doc = DOC.replace("\r\n", "\n");
    let doc = doc.as_str();
    let start = doc.find(HEADER[0]).unwrap();
    let part = doc[start..].split_once("\n\n").unwrap().0;
    let count = |doc: &str| assert_eq!(table(doc).unwrap().len(), REGISTRY.len());
    count(part);
    count(&doc.replace('\n', "\r\n"));
    let rewrite =
        |prefix: &str, suffix: &str| doc.replace(part, &format!("{prefix}\n{part}\n\n{suffix}"));
    let reject = |doc: &str| {
        let line = doc.lines().position(|l| l == HEADER[0]).unwrap() + 1;
        assert!(table(doc).unwrap_err().ends_with(&format!("line {line}")));
    };
    for (open, close) in HIDDEN {
        for indent in ["", " ", "  ", "   "] {
            reject(&rewrite(&format!("{indent}{open}\n"), close));
            count(&rewrite(&format!("{indent}{open}\n{close}\n"), ""));
        }
    }
    for open in [
        "~~~\n```",
        "```\n~~~",
        "```rust",
        "~~~txt",
        "```\n``` extra",
        "<!--\n~~~",
        "~~~\n<!--\n-->",
    ] {
        reject(&rewrite(&format!("{open}\n"), ""));
    }
    for closed in [
        "~~~\n~~~",
        "<!--\n-->",
        "```\n<!--\n````",
        "    ~~~",
        "\t~~~",
        "```a`b",
    ] {
        count(&rewrite(&format!("{closed}\n"), ""));
    }
    for text in ["prose", "with `code`", "text <!--"] {
        for blank in ["", " ", "\t", " \t "] {
            count(&rewrite(&format!("{text}\n{blank}"), "-->"));
        }
        reject(&rewrite(text, "-->"));
        reject(&rewrite(&format!("{text}\n\u{a0}"), "-->"));
    }
    let mut lines: Vec<_> = part.lines().collect();
    lines[2..].reverse();
    count(&doc.replace(part, &lines.join("\n")));
    let other = part.replace("Grammar ID", "Other ID");
    assert!(table(&rewrite("<!--", &format!("-->\n\n{other}"))).is_err());
}

#[test]
fn grammar_guide_requires_visible_examples() {
    examples_visible(DOC).unwrap();
    let doc = DOC.replace("\r\n", "\n");
    let doc = doc.as_str();
    let marker = "Examples:";
    for (open, close) in [("~~~~", "~~~~"), ("````", "````"), ("~~~~~md", "~~~~~")] {
        for left in 2..=3 {
            for right in 2..=3 {
                for (content, hidden) in [
                    ("", false),
                    (" \t", false),
                    ("  text", false),
                    ("    text", false),
                    ("text", true),
                    (" text", true),
                    ("  first\nsecond", true),
                ] {
                    let prefix = format!("{:left$}{open}\n{content}\n{:right$}{close}\n\n", "", "");
                    let changed = doc.replace(marker, &format!("{prefix}{marker}"));
                    let found = examples_visible(&changed);
                    if hidden {
                        let line = changed.lines().position(|l| l == marker).unwrap() + 1;
                        assert_eq!(found, Err(format!("hidden at line {line}")), "{prefix:?}");
                    } else {
                        found.unwrap();
                    }
                }
            }
        }
        for left in 0..4 {
            for right in 0..4 {
                let prefix = format!("{:left$}{open}\n{:right$}{close}\n\n", "", "");
                let changed = doc.replace(marker, &format!("{prefix}{marker}"));
                let found = examples_visible(&changed);
                if left >= 2 && right < 2 {
                    let line = changed.lines().position(|l| l == marker).unwrap() + 1;
                    assert_eq!(found, Err(format!("hidden at line {line}")), "{prefix:?}");
                } else {
                    found.unwrap();
                }
            }
        }
    }
    let start = doc.find(marker).unwrap();
    let part = doc[start..].split_once("\n\n## ").unwrap().0;
    for (open, close) in HIDDEN {
        let changed = doc.replace(part, &format!("{open}\n\n{part}\n\n{close}"));
        let line = changed.lines().position(|l| l == marker).unwrap() + 1;
        assert_eq!(
            examples_visible(&changed),
            Err(format!("hidden at line {line}"))
        );
        examples_visible(&doc.replace(part, &format!("{open}\n{close}\n\n{part}"))).unwrap();
    }
    assert!(examples_visible(&format!("{doc}\n{marker}\n\n")).is_err());
    assert!(examples_visible(&doc.replace(marker, "")).is_err());
    assert!(examples_visible(&doc.replace("Examples:\n\n", "Examples:\n")).is_err());
}
