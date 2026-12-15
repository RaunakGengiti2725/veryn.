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
    let (_, examples) = DOC.split_once("\nExamples:\n\n").unwrap();
    let listed: Vec<_> = examples
        .lines()
        .take_while(|line| !line.is_empty())
        .collect();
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
        assert_eq!(DOC.matches(old.as_str()).count(), 1, "{name}");
        let changed = DOC.replace(old.as_str(), &new);
        assert_ne!(changed, DOC, "{name}");
        let found = table(&changed).expect_err(name);
        assert!(found.starts_with(&error), "{name}: {found}");
    }
}
