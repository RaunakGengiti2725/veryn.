//! Per-grammar bindings of the shared scenarios to idiomatic source cases.
//!
//! These checks are byte facts only: coordinates, token boundaries, spelling and
//! occurrence. They are not a language parser. Syntax-level ownership and the
//! actual call shape remain separate checks against the integrated parser.

use std::collections::{BTreeMap, BTreeSet};

use toml::{Table, Value};

use super::catalog::{Catalog, text};

/// The bound grammars and their source basenames, in grammar id order.
pub(super) const SOURCES: [(&str, &str); 19] = [
    ("bash", "cases.sh"),
    ("c", "cases.c"),
    ("cpp", "cases.cpp"),
    ("csharp", "cases.cs"),
    ("dart", "cases.dart"),
    ("elixir", "cases.ex"),
    ("go", "cases.go"),
    ("java", "cases.java"),
    ("kotlin", "cases.kt"),
    ("javascript", "cases.js"),
    ("lua", "cases.lua"),
    ("php", "cases.php"),
    ("python", "cases.py"),
    ("ruby", "cases.rb"),
    ("rust", "cases.rs"),
    ("scala", "cases.scala"),
    ("swift", "cases.swift"),
    ("tsx", "cases.tsx"),
    ("typescript", "cases.ts"),
];

/// Files at the corpus root besides the grammar directories. `matrix.tsv` is
/// the generated result matrix, checked against a fresh run by the harness.
pub(super) const ROOT_FILES: [&str; 3] = ["README.md", "matrix.tsv", "scenarios.toml"];

/// A corpus layout: its bound grammars with their source basenames, its root
/// files and the reviewed context pin of each bound grammar.
#[derive(Debug, Clone, Copy)]
pub(super) struct Profile {
    pub(super) sources: &'static [(&'static str, &'static str)],
    pub(super) root_files: &'static [&'static str],
    pub(super) pins: &'static [(&'static str, &'static str)],
}

/// The cross-language conformance corpus.
pub(super) const CONFORMANCE: Profile = Profile {
    sources: &SOURCES,
    root_files: &ROOT_FILES,
    pins: &CONTEXT_PINS,
};

/// The paired soundness corpus binds JavaScript, Python, TSX and TypeScript.
#[allow(dead_code)]
pub(super) const S1_SOURCES: [(&str, &str); 4] = [
    ("javascript", "cases.js"),
    ("python", "cases.py"),
    ("tsx", "cases.tsx"),
    ("typescript", "cases.ts"),
];

/// Reviewed context pins of the soundness corpus, computed as for [`CONTEXT_PINS`].
#[allow(dead_code)]
pub(super) const S1_PINS: [(&str, &str); 4] = [
    (
        "javascript",
        "7f9ea35c94e87fd3546d5b37bc00d024bef451b6993ded376a7ff3f008e219f7",
    ),
    (
        "python",
        "2244ff954a6cd747ef5e81337c87733e3852f2d39e479a653da18f062e022eca",
    ),
    (
        "tsx",
        "00794a661ae581bd5b8d1d5d6cce43e3d9cfb86a8b84ad63ce1e5f09cd3d7fb1",
    ),
    (
        "typescript",
        "d81294f1f634630b0b6b84a4fab191199e06579fc4632e84cefd92795e374fa1",
    ),
];

/// The paired soundness corpus.
#[allow(dead_code)]
pub(super) const S1: Profile = Profile {
    sources: &S1_SOURCES,
    root_files: &ROOT_FILES,
    pins: &S1_PINS,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Case {
    pub(super) id: String,
    pub(super) source: String,
    pub(super) entry: String,
    pub(super) owner: Option<String>,
    pub(super) policy: String,
    pub(super) sink: String,
    /// One-based line of the terminal name.
    pub(super) line: usize,
    /// One-based UTF-8 byte column of the terminal name's first byte.
    pub(super) column: usize,
    /// One-based UTF-8 byte column where the whole call expression starts.
    pub(super) call_column: usize,
    pub(super) site: String,
    pub(super) sink_symbol: String,
    pub(super) guard_symbol: String,
    pub(super) guard_call: String,
    pub(super) guard_origin: Option<String>,
    pub(super) loader_symbol: Option<String>,
    /// Derived, not read: every `(line, column)` where the whole `guard_call`
    /// spelling starts a call (`guard_call` then `(`, token-bounded) inside this
    /// case's entry and before its terminal. These are the only sites a proof
    /// origin may name. Never taken from an observation.
    pub(super) guard_sites: Vec<(usize, usize)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Bindings {
    pub(super) grammar: String,
    pub(super) source: String,
    /// Cases keyed by scenario id.
    pub(super) cases: BTreeMap<String, Case>,
}

impl Bindings {
    pub(super) fn case(&self, id: &str) -> Option<&Case> {
        self.cases.get(id)
    }
}

const REQUIRED: [&str; 12] = [
    "call_column",
    "column",
    "entry",
    "guard_call",
    "guard_symbol",
    "id",
    "line",
    "policy",
    "sink",
    "sink_symbol",
    "site",
    "source",
];
const OPTIONAL: [&str; 3] = ["guard_origin", "loader_symbol", "owner"];

/// Grammars whose handlers load the row they check, so that a proof has a
/// bound resource.
pub(super) const LOADING: [&str; 4] = ["javascript", "python", "tsx", "typescript"];

/// The expected source basename for a bound grammar.
pub(super) fn source_name(grammar: &str) -> Option<&'static str> {
    SOURCES
        .iter()
        .find(|(g, _)| *g == grammar)
        .map(|(_, source)| *source)
}

/// Parse one grammar's `bindings.toml` and check it against its source bytes.
pub(super) fn parse(
    grammar: &str,
    text_in: &str,
    source: &[u8],
    catalog: &Catalog,
) -> Result<Bindings, String> {
    parse_with(&CONFORMANCE, grammar, text_in, source, catalog)
}

/// [`parse`] under a corpus profile: the source basename and the context pin
/// come from `profile`.
pub(super) fn parse_with(
    profile: &Profile,
    grammar: &str,
    text_in: &str,
    source: &[u8],
    catalog: &Catalog,
) -> Result<Bindings, String> {
    let at = |e: String| format!("{grammar}/bindings.toml: {e}");
    let basename = profile
        .sources
        .iter()
        .find(|(g, _)| *g == grammar)
        .map(|(_, source)| *source)
        .ok_or_else(|| at("unbound grammar".into()))?;
    let doc: Table = text_in
        .parse()
        .map_err(|e| at(format!("invalid TOML: {e}")))?;
    let keys: Vec<&str> = doc.keys().map(String::as_str).collect();
    if keys != ["case", "grammar", "schema_version"] {
        return Err(at(format!("top-level keys {keys:?}")));
    }
    match doc.get("schema_version") {
        Some(Value::Integer(1)) => {}
        other => return Err(at(format!("schema_version {other:?}, want 1"))),
    }
    let declared = text(&doc, "grammar").map_err(at)?;
    if declared != grammar {
        return Err(at(format!("wrong grammar {declared:?}")));
    }
    let src =
        std::str::from_utf8(source).map_err(|e| at(format!("{basename} is not UTF-8: {e}")))?;
    if !src.ends_with('\n') {
        return Err(at(format!("{basename} must end with a newline")));
    }
    check_line_breaks(src).map_err(at)?;
    let lines = Lines::new(src);
    let Some(Value::Array(rows)) = doc.get("case") else {
        return Err(at("case must be an array of tables".into()));
    };
    let mut cases = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        let Value::Table(row) = row else {
            return Err(at(format!("case #{index}: not a table")));
        };
        let case = parse_case(index, row).map_err(at)?;
        let where_ = |e: String| at(format!("case {}: {e}", case.id));
        let scenario = catalog
            .get(&case.id)
            .ok_or_else(|| where_("foreign scenario id".into()))?;
        if case.source != basename {
            return Err(where_(format!(
                "source {:?}, want {basename:?}",
                case.source
            )));
        }
        if case.policy != scenario.policy() {
            return Err(where_(format!(
                "policy {:?}, want {:?}",
                case.policy,
                scenario.policy()
            )));
        }
        let terminal = if case.policy == "docflow.publish" {
            "publish"
        } else {
            "execute"
        };
        if !case.sink.eq_ignore_ascii_case(terminal) || !is_ident(&case.sink) {
            return Err(where_(format!(
                "sink {:?} is not the {terminal} terminal",
                case.sink
            )));
        }
        // A lane whose handlers load their row may name the loader in any case;
        // the owner tests compare the field with the loader calls in the source.
        if case.loader_symbol.is_none() && case.policy == "docflow.loader"
            || case.loader_symbol.is_some()
                && case.policy != "docflow.loader"
                && !LOADING.contains(&grammar)
        {
            return Err(where_(
                "loader_symbol belongs to the loader cases and the loading grammars".into(),
            ));
        }
        if case.guard_origin.is_none() != scenario.dynamic_guard() {
            return Err(where_(
                "guard_origin is absent exactly for the computed-dispatch case".into(),
            ));
        }
        check_terminal(grammar, &lines, &case).map_err(where_)?;
        if cases.insert(case.id.clone(), case).is_some() {
            return Err(at(format!("case #{index}: duplicate scenario id")));
        }
    }
    for id in catalog.sorted_ids() {
        if !cases.contains_key(id) {
            return Err(at(format!("missing case {id}")));
        }
    }
    check_file(profile, grammar, &lines, &mut cases).map_err(at)?;
    Ok(Bindings {
        grammar: grammar.to_owned(),
        source: basename.to_owned(),
        cases,
    })
}

fn parse_case(index: usize, row: &Table) -> Result<Case, String> {
    let id = text(row, "id").map_err(|e| format!("case #{index}: {e}"))?;
    let at = |e: String| format!("case {id}: {e}");
    for key in row.keys() {
        if key == "expected" || key == "causes" || key == "evidence" {
            return Err(at(format!("expected outcome override {key:?}")));
        }
        if !REQUIRED.contains(&key.as_str()) && !OPTIONAL.contains(&key.as_str()) {
            return Err(at(format!("unknown field {key:?}")));
        }
    }
    let optional = |key: &str| -> Result<Option<String>, String> {
        if row.contains_key(key) {
            text(row, key).map(Some).map_err(at)
        } else {
            Ok(None)
        }
    };
    Ok(Case {
        source: text(row, "source").map_err(at)?,
        entry: text(row, "entry").map_err(at)?,
        owner: optional("owner")?,
        policy: text(row, "policy").map_err(at)?,
        sink: text(row, "sink").map_err(at)?,
        line: position(row, "line").map_err(at)?,
        column: position(row, "column").map_err(at)?,
        call_column: position(row, "call_column").map_err(at)?,
        site: text(row, "site").map_err(at)?,
        sink_symbol: text(row, "sink_symbol").map_err(at)?,
        guard_symbol: text(row, "guard_symbol").map_err(at)?,
        guard_call: text(row, "guard_call").map_err(at)?,
        guard_origin: optional("guard_origin")?,
        loader_symbol: optional("loader_symbol")?,
        guard_sites: Vec::new(),
        id,
    })
}

/// A one-based positive integer.
fn position(row: &Table, key: &str) -> Result<usize, String> {
    match row.get(key) {
        Some(Value::Integer(n)) => match usize::try_from(*n) {
            Ok(n) if n >= 1 => Ok(n),
            _ => Err(format!("{key} {n} is not a one-based position")),
        },
        Some(other) => Err(format!(
            "{key} must be an integer, found {}",
            other.type_str()
        )),
        None => Err(format!("missing {key}")),
    }
}

/// A character that ends a line or controls text in some grammar: every
/// Unicode control (Cc: NUL, TAB, LF, VT, FF, CR, DEL, U+0080..U+009F with
/// NEL U+0085) and the line and paragraph separators (Zl U+2028, Zp U+2029).
/// ECMAScript ends a line comment at U+2028 and U+2029, C# also at U+0085, so
/// such a character inside free text can turn the rest of a line into code.
pub(super) fn breaks_line(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

/// No line of a source holds a line terminator or control character other
/// than its `\n` and tabs. A tab is whitespace in every bound grammar; the
/// free text parts of a checked line reject it too (see [`breaks_line`]).
fn check_line_breaks(src: &str) -> Result<(), String> {
    for (n, line) in src.split('\n').enumerate() {
        if let Some(c) = line.chars().find(|&c| c != '\t' && breaks_line(c)) {
            return Err(format!(
                "line {} holds a line terminator or control character U+{:04X}",
                n + 1,
                u32::from(c)
            ));
        }
    }
    Ok(())
}

/// Source text with byte offsets of each line. A line excludes its `\n`.
pub(super) struct Lines<'a> {
    src: &'a str,
    /// (start, end) byte offsets of each line.
    spans: Vec<(usize, usize)>,
}

impl<'a> Lines<'a> {
    pub(super) fn new(src: &'a str) -> Self {
        let mut spans = Vec::new();
        let mut start = 0;
        for (i, b) in src.bytes().enumerate() {
            if b == b'\n' {
                spans.push((start, i));
                start = i + 1;
            }
        }
        if start < src.len() {
            spans.push((start, src.len()));
        }
        Self { src, spans }
    }

    fn line(&self, line: usize) -> Option<&'a str> {
        let &(start, end) = self.spans.get(line.checked_sub(1)?)?;
        self.src.get(start..end)
    }

    fn count(&self) -> usize {
        self.spans.len()
    }
}

/// Bytes that may continue an identifier. Non-ASCII bytes count as identifier
/// bytes so that no boundary is ever assumed inside a multibyte name.
fn ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80
}

/// Bytes that join a receiver or qualifier to a member name.
fn accessor_byte(b: u8) -> bool {
    matches!(b, b'.' | b':' | b'>' | b'\\')
}

fn is_ident(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(ident_byte)
}

/// Exact terminal coordinates: the name at `column`, the whole call at
/// `call_column`, both on `line`, on character and token boundaries, with
/// `site` running from the call start through the grammar's call opener
/// after the name (see [`call_open`]).
fn check_terminal(grammar: &str, lines: &Lines<'_>, case: &Case) -> Result<(), String> {
    let line = lines
        .line(case.line)
        .ok_or_else(|| format!("line {} is out of range (1..={})", case.line, lines.count()))?;
    let bytes = line.as_bytes();
    let call = case.call_column - 1;
    let name = case.column - 1;
    let site_end = call
        .checked_add(case.site.len())
        .ok_or("site end overflows")?;
    let name_end = name
        .checked_add(case.sink.len())
        .ok_or("name end overflows")?;
    if site_end > bytes.len() || name_end >= bytes.len() {
        return Err(format!(
            "column {} or call_column {} is out of range on line {} ({} bytes)",
            case.column,
            case.call_column,
            case.line,
            bytes.len()
        ));
    }
    for offset in [call, name, name_end, site_end] {
        if !line.is_char_boundary(offset) {
            return Err(format!(
                "byte offset {} on line {} is not a character boundary",
                offset + 1,
                case.line
            ));
        }
    }
    let open = call_open(grammar);
    let Some(stripped) = case.site.strip_suffix(open) else {
        return Err(format!("site {:?} must end with {open:?}", case.site));
    };
    if !stripped.ends_with(case.sink.as_str()) {
        return Err(format!(
            "site {:?} does not end with the sink {:?}",
            case.site, case.sink
        ));
    }
    let expect_name = call
        .checked_add(stripped.len())
        .and_then(|n| n.checked_sub(case.sink.len()))
        .ok_or("site arithmetic overflows")?;
    if name != expect_name {
        return Err(format!(
            "crossed coordinates: column {} with call_column {} and site {:?} puts the name at {}",
            case.column,
            case.call_column,
            case.site,
            expect_name + 1
        ));
    }
    if line.get(call..site_end) != Some(case.site.as_str()) {
        return Err(format!(
            "site {:?} is not at {}:{}",
            case.site, case.line, case.call_column
        ));
    }
    if line.get(name..name_end) != Some(case.sink.as_str()) {
        return Err(format!(
            "terminal {:?} is not at {}:{}",
            case.sink, case.line, case.column
        ));
    }
    if call > 0
        && bytes
            .get(call - 1)
            .is_some_and(|&b| ident_byte(b) || accessor_byte(b))
    {
        return Err(format!(
            "call start {}:{} is not a token boundary",
            case.line, case.call_column
        ));
    }
    if name > call && !bytes.get(name - 1).copied().is_some_and(accessor_byte) {
        return Err(format!(
            "terminal {}:{} does not follow a member accessor",
            case.line, case.column
        ));
    }
    if !line
        .get(name_end..)
        .is_some_and(|after| after.starts_with(open))
    {
        return Err(format!(
            "terminal {:?} is not followed by {open:?}",
            case.sink
        ));
    }
    Ok(())
}

/// Token-bounded occurrences of `needle`, as (line, column), one-based.
fn occurrences(lines: &Lines<'_>, needle: &str) -> Vec<(usize, usize)> {
    let mut hits = Vec::new();
    for n in 1..=lines.count() {
        let Some(line) = lines.line(n) else { continue };
        let bytes = line.as_bytes();
        for (i, _) in line.match_indices(needle) {
            let bounded = i == 0
                || bytes
                    .get(i - 1)
                    .is_some_and(|&b| !ident_byte(b) && !accessor_byte(b));
            if bounded {
                hits.push((n, i + 1));
            }
        }
    }
    hits
}

/// File-level checks: distinct coordinates, every terminal occurrence bound,
/// entries spelled once in the source and each terminal between its own entry
/// and the next bound entry. Last, the lexical context of every checked call
/// (see [`check_context`]).
fn check_file(
    profile: &Profile,
    grammar: &str,
    lines: &Lines<'_>,
    cases: &mut BTreeMap<String, Case>,
) -> Result<(), String> {
    let mut coords = BTreeSet::new();
    let mut entries = BTreeMap::new();
    let mut owners = BTreeSet::new();
    for case in cases.values() {
        if !coords.insert((case.line, case.column)) {
            return Err(format!(
                "case {}: terminal coordinate {}:{} is bound twice",
                case.id, case.line, case.column
            ));
        }
        if !is_ident(&case.entry) {
            return Err(format!(
                "case {}: entry {:?} is not an identifier",
                case.id, case.entry
            ));
        }
        let defs = occurrences(lines, &entry_needle(grammar, &case.entry));
        let [(def_line, _)] = defs[..] else {
            return Err(format!(
                "case {}: entry {:?} is spelled {} times in the source, want 1",
                case.id,
                case.entry,
                defs.len()
            ));
        };
        if entries.insert(def_line, case.id.clone()).is_some() {
            return Err(format!(
                "case {}: entry shares a line with another entry",
                case.id
            ));
        }
        owners.insert(case.owner.as_deref());
        for (what, needle) in [
            ("guard_call", Some(&case.guard_call)),
            ("guard_origin", case.guard_origin.as_ref()),
        ] {
            if let Some(needle) = needle
                && !lines.src.contains(needle.as_str())
            {
                return Err(format!(
                    "case {}: {what} {needle:?} is not in the source",
                    case.id
                ));
            }
        }
    }
    if owners.len() != 1 {
        return Err(format!("owner differs between cases: {owners:?}"));
    }
    let callees = bound_callees(grammar, cases);
    let starts: Vec<(usize, String)> = entries.into_iter().collect();
    for (k, (def_line, id)) in starts.iter().enumerate() {
        let def_line = *def_line;
        let next = starts.get(k + 1).map_or(usize::MAX, |(line, _)| *line);
        let Some(case) = cases.get_mut(id) else {
            continue;
        };
        if !(def_line < case.line && case.line < next) {
            return Err(format!(
                "case {id}: terminal line {} is outside entry {:?} (line {def_line} up to {next})",
                case.line, case.entry
            ));
        }
        let call = format!("{}{}", case.guard_call, call_open(grammar));
        case.guard_sites = occurrences(lines, &call)
            .into_iter()
            .filter(|&(line, column)| {
                def_line < line
                    && (line < case.line || (line == case.line && column < case.call_column))
                    && reviewed_call(
                        grammar,
                        lines,
                        &callees,
                        (line, column),
                        call.len(),
                        "guard",
                    )
                    .is_some()
            })
            .collect();
        if case.guard_sites.is_empty() {
            return Err(format!(
                "case {id}: no call of guard_call {:?} inside entry {:?} before its terminal",
                case.guard_call, case.entry
            ));
        }
    }
    let mut sites: BTreeMap<&str, usize> = BTreeMap::new();
    for case in cases.values() {
        *sites.entry(case.site.as_str()).or_default() += 1;
    }
    for (site, bound) in sites {
        let found = occurrences(lines, site).len();
        if found != bound {
            return Err(format!(
                "site {site:?} occurs {found} times in the source but {bound} are bound"
            ));
        }
    }
    check_context(profile, grammar, lines, &callees, cases)
}

// ---------------------------------------------------------------------------
// Reviewed context of checked calls.
//
// Spelling and coordinates alone cannot tell a call from the same bytes inside
// a comment, a string, a template, markup, a type or overload signature or
// other text that holds no call. This is not a parser. It accepts only the
// reviewed line forms of these fixtures and pins everything else:
//
// 1. A checked call (each eligible guard site and each bound terminal) starts
//    after spaces or tabs, at most one closed `/* ... */` comment in the
//    C-family grammars, and then exactly one reviewed prefix for its grammar.
// 2. Its line continues with exactly one reviewed suffix for its grammar (the
//    arguments, `)` and statement end as the reviewed sources spell them).
//    After that, the line may hold only a line comment, an inert single-line
//    string statement or another call of a bound callee in reviewed form.
// 3. Every other line of the source is pinned, by line number and exact
//    bytes, in [`CONTEXT_PINS`]: entries, conditions, loops, handlers,
//    closers, imports and declarations stay exactly as reviewed.
//
// A guard occurrence that fails 1 or 2 is not eligible as a proof origin; a
// bound terminal that fails them is an invalid binding.
// ---------------------------------------------------------------------------

/// The text that opens a call's arguments after the callee: a space for Bash,
/// whose commands take words, and `(` everywhere else. Sites end with it.
pub(super) fn call_open(grammar: &str) -> &'static str {
    match grammar {
        "bash" => " ",
        "dart" | "elixir" | "lua" => "(",
        _ => "(",
    }
}

/// The text that finds an entry's definition in the source: Bash spells
/// `function <id> {`, Lua `function M.<id>(` (a member of the module table),
/// and every other grammar `<id>(`.
fn entry_needle(grammar: &str, entry: &str) -> String {
    match grammar {
        "bash" => format!("function {entry} {{"),
        "lua" => format!("M.{entry}("),
        "dart" | "elixir" => format!("{entry}("),
        _ => format!("{entry}("),
    }
}

/// Grammars where `/* ... */` is a block comment.
pub(super) fn block_comments(grammar: &str) -> bool {
    matches!(
        grammar,
        "c" | "cpp"
            | "csharp"
            | "dart"
            | "go"
            | "java"
            | "javascript"
            | "kotlin"
            | "php"
            | "rust"
            | "scala"
            | "swift"
            | "tsx"
            | "typescript"
    )
}

/// Grammars where block comments nest, so `/* /* */` leaves the outer
/// comment open.
pub(super) fn nested_comments(grammar: &str) -> bool {
    matches!(grammar, "dart" | "kotlin" | "rust" | "scala" | "swift")
}

/// The line comment marker accepted at the end of a checked line.
pub(super) fn line_comment(grammar: &str) -> &'static str {
    match grammar {
        "python" | "ruby" | "elixir" | "bash" => "#",
        "lua" => "--",
        "dart" => "//",
        _ => "//",
    }
}

/// Grammars whose reviewed statements do not end in `;`, so anything after a
/// call on the same line starts with an explicit `; `.
pub(super) fn needs_separator(grammar: &str) -> bool {
    matches!(
        grammar,
        "go" | "kotlin" | "python" | "ruby" | "scala" | "swift" | "elixir" | "lua" | "bash"
    )
}

/// Reviewed text between the indentation and a checked call, per grammar.
fn reviewed_prefixes(grammar: &str) -> &'static [&'static str] {
    match grammar {
        "bash" => &["", "if ! "],
        "c" => &["", "if (", "int err = ", "return "],
        "dart" => &[""],
        "elixir" => &["", "_ -> "],
        "go" => &["", "err := ", "if err := ", "return "],
        "lua" => &["", "if not ", "local ok = ", "return "],
        "rust" => &["", "let _ = "],
        "swift" => &["", "try ", "try? "],
        _ => &[""],
    }
}

/// Reviewed text after a checked call's `(`, per grammar: the arguments, the
/// closing parenthesis and the statement end exactly as the reviewed sources
/// spell them.
const REVIEWED_SUFFIXES: [(&str, &[&str]); 19] = [
    (
        "bash",
        &[
            "\"$doc\"",
            "\"$doc\"; then",
            "\"$reviewer\" \"$doc\"; then",
            "\"$statement\" \"$status\" \"$doc\"",
            "\"$target\"",
            "\"$user\" \"$doc\"",
            "\"$user\" \"$doc\"; then",
            "\"$user\" \"$draft\"; then",
            "'UPDATE documents SET status = $1 WHERE id = $2' \"$status\" \"$doc\"",
            "'UPDATE documents SET status = $1 WHERE id = $2' \"$status\" \"$doc_id\"",
            "'UPDATE documents SET status = $1 WHERE id = $2' \"$status\" \"$other\"",
            "'UPDATE documents SET status = $1 WHERE id = $2' \"$status\" \"$target_id\"",
        ],
    ),
    (
        "c",
        &[
            "\"UPDATE documents SET status = $1 WHERE id = $2\", (const char *[]){status, doc->id});",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", (const char *[]){status, doc_id});",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", (const char *[]){status, other->id});",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", (const char *[]){status, target_id});",
            "doc) != 0) {",
            "doc);",
            "reviewer, doc) != 0) {",
            "statement, (const char *[]){status, doc->id});",
            "target);",
            "user, doc) != 0) {",
            "user, doc);",
            "user, draft) != 0) {",
        ],
    ),
    (
        "cpp",
        &[
            "\"UPDATE documents SET status = $1 WHERE id = $2\", {status, doc->id});",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", {status, doc_id});",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", {status, other->id});",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", {status, target_id});",
            "doc);",
            "reviewer, doc);",
            "statement, {status, doc->id});",
            "target);",
            "user, doc);",
            "user, draft);",
            "user, target);",
        ],
    ),
    (
        "csharp",
        &[
            "\"UPDATE documents SET status = $1 WHERE id = $2\", new object[] { status, doc.Id });",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", new object[] { status, docId });",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", new object[] { status, other.Id });",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", new object[] { status, targetId });",
            "doc);",
            "reviewer, doc);",
            "statement, new object[] { status, doc.Id });",
            "target);",
            "user, doc);",
            "user, draft);",
        ],
    ),
    (
        "dart",
        &[
            "doc);",
            "r\"UPDATE documents SET status = $1 WHERE id = $2\", [status, doc.id]);",
            "r\"UPDATE documents SET status = $1 WHERE id = $2\", [status, docId]);",
            "r\"UPDATE documents SET status = $1 WHERE id = $2\", [status, other.id]);",
            "r\"UPDATE documents SET status = $1 WHERE id = $2\", [status, targetId]);",
            "reviewer, doc);",
            "statement, [status, doc.id]);",
            "target);",
            "user, doc);",
            "user, draft);",
            "user, target);",
        ],
    ),
    (
        "elixir",
        &[
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, doc.id])",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, other.id])",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, doc_id])",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, target_id])",
            "Auth, kind, [user, doc])",
            "current)",
            "doc)",
            "reviewer, doc)",
            "statement, [status, doc.id])",
            "target)",
            "user, doc)",
            "user, draft)",
        ],
    ),
    (
        "go",
        &[
            "\"UPDATE documents SET status = $1 WHERE id = $2\", []any{status, doc.ID})",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", []any{status, docID})",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", []any{status, other.ID})",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", []any{status, targetID})",
            "doc)",
            "doc); err != nil {",
            "reviewer, doc); err != nil {",
            "statement, []any{status, doc.ID})",
            "target)",
            "user, doc)",
            "user, doc); err != nil {",
            "user, draft); err != nil {",
        ],
    ),
    (
        "java",
        &[
            "\"UPDATE documents SET status = $1 WHERE id = $2\", List.of(status, doc.id));",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", List.of(status, docId));",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", List.of(status, other.id));",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", List.of(status, targetId));",
            "doc);",
            "null, user, doc);",
            "reviewer, doc);",
            "statement, List.of(status, doc.id));",
            "target);",
            "user, doc);",
            "user, draft);",
        ],
    ),
    (
        "javascript",
        &[
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, doc.id]);",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, docId]);",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, other.id]);",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, targetId]);",
            "doc);",
            "reviewer, doc);",
            "statement, [status, doc.id]);",
            "target);",
            "user, doc);",
            "user, draft);",
        ],
    ),
    (
        "kotlin",
        &[
            "\"UPDATE documents SET status = $1 WHERE id = $2\", listOf(status, doc.id))",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", listOf(status, docId))",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", listOf(status, other.id))",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", listOf(status, targetId))",
            "doc)",
            "reviewer, doc)",
            "statement, listOf(status, doc.id))",
            "target)",
            "user, doc)",
            "user, draft)",
            "user, target)",
        ],
    ),
    (
        "lua",
        &[
            "\"UPDATE documents SET status = $1 WHERE id = $2\", {status, doc.id})",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", {status, doc_id})",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", {status, other.id})",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", {status, target_id})",
            "doc)",
            "doc) then",
            "reviewer, doc) then",
            "statement, {status, doc.id})",
            "target)",
            "user, doc)",
            "user, doc) then",
            "user, draft) then",
        ],
    ),
    (
        "php",
        &[
            "$doc);",
            "$reviewer, $doc);",
            "$statement, [$status, $doc->id]);",
            "$target);",
            "$user, $doc);",
            "$user, $draft);",
            "'UPDATE documents SET status = $1 WHERE id = $2', [$status, $doc->id]);",
            "'UPDATE documents SET status = $1 WHERE id = $2', [$status, $docId]);",
            "'UPDATE documents SET status = $1 WHERE id = $2', [$status, $other->id]);",
            "'UPDATE documents SET status = $1 WHERE id = $2', [$status, $targetId]);",
        ],
    ),
    (
        "python",
        &[
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, doc.id])",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, doc_id])",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, other.id])",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, target_id])",
            "doc)",
            "reviewer, doc)",
            "statement, [status, doc.id])",
            "target)",
            "user, doc)",
            "user, draft)",
        ],
    ),
    (
        "ruby",
        &[
            "'UPDATE documents SET status = $1 WHERE id = $2', [status, doc.id])",
            "'UPDATE documents SET status = $1 WHERE id = $2', [status, doc_id])",
            "'UPDATE documents SET status = $1 WHERE id = $2', [status, other.id])",
            "'UPDATE documents SET status = $1 WHERE id = $2', [status, target_id])",
            "doc)",
            "kind, user, doc)",
            "reviewer, doc)",
            "statement, [status, doc.id])",
            "target)",
            "user, doc)",
            "user, doc) if urgent",
            "user, draft)",
        ],
    ),
    (
        "rust",
        &[
            "\"UPDATE documents SET status = $1 WHERE id = $2\", &[&status, &doc.id]);",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", &[&status, &doc_id]);",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", &[&status, &other.id]);",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", &[&status, &target_id]);",
            "doc);",
            "reviewer, doc)?;",
            "statement, &[&status, &doc.id]);",
            "target);",
            "user, &doc)?;",
            "user, doc);",
            "user, doc)?;",
            "user, draft)?;",
        ],
    ),
    (
        "scala",
        &[
            "\"UPDATE documents SET status = $1 WHERE id = $2\", List(status, doc.id))",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", List(status, docId))",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", List(status, other.id))",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", List(status, targetId))",
            "doc)",
            "reviewer, doc)",
            "statement, List(status, doc.id))",
            "target)",
            "user, doc)",
            "user, draft)",
            "user, target)",
        ],
    ),
    (
        "swift",
        &[
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, doc.id])",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, docId])",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, other.id])",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, targetId])",
            "doc)",
            "reviewer, doc)",
            "statement, [status, doc.id])",
            "target)",
            "user, doc)",
            "user, draft)",
            "user, target)",
        ],
    ),
    (
        "tsx",
        &[
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, doc.id]);",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, docId]);",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, other.id]);",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, targetId]);",
            "doc);",
            "reviewer, doc);",
            "statement, [status, doc.id]);",
            "target);",
            "user, doc);",
            "user, draft);",
        ],
    ),
    (
        "typescript",
        &[
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, doc.id]);",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, docId]);",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, other.id]);",
            "\"UPDATE documents SET status = $1 WHERE id = $2\", [status, targetId]);",
            "doc);",
            "reviewer, doc);",
            "statement, [status, doc.id]);",
            "target);",
            "user, doc);",
            "user, draft);",
        ],
    ),
];

pub(super) fn reviewed_suffixes(grammar: &str) -> &'static [&'static str] {
    REVIEWED_SUFFIXES
        .iter()
        .find(|(g, _)| *g == grammar)
        .map_or(&[], |(_, s)| *s)
}

/// The byte length of one closed single-line string at the start of `text`:
/// a quote, inert content (no quote, `\`, `{`, `}`, `#`, line terminator or
/// control character, see [`breaks_line`]) and the same
/// quote, not doubled. Bash and Lua have none: a Bash string in command
/// position is a command name, and a Lua string is no statement. A Dart `$`
/// interpolates, so Dart strings must not hold one.
fn inert_string(grammar: &str, text: &str) -> Option<usize> {
    if matches!(grammar, "bash" | "lua") {
        return None;
    }
    let bytes = text.as_bytes();
    let quote = *bytes.first()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let len = bytes[1..].iter().position(|&c| c == quote)?;
    let content = &bytes[1..=len];
    if content.is_empty()
        || content
            .iter()
            .any(|c| matches!(c, b'"' | b'\'' | b'\\' | b'{' | b'}' | b'#'))
        || (grammar == "dart" && content.contains(&b'$'))
        || text[1..=len].contains(breaks_line)
    {
        return None;
    }
    let end = len + 2;
    (bytes.get(end) != Some(&quote)).then_some(end)
}

/// The text after a checked call's `(`: one reviewed suffix, then only
/// reviewed neighbors (see [`reviewed_rest`]). Returns the longest suffix that
/// fits, which the context pin then fixes per checked call.
pub(super) fn reviewed_tail(
    grammar: &str,
    tail: &str,
    callees: &BTreeSet<String>,
) -> Option<&'static str> {
    reviewed_suffixes(grammar)
        .iter()
        .copied()
        .filter(|suffix| {
            tail.strip_prefix(suffix)
                .is_some_and(|rest| reviewed_rest(grammar, rest, callees, 0))
        })
        .max_by_key(|suffix| suffix.len())
}

/// What may follow a reviewed suffix on the same line: nothing, a line comment
/// (no `\`, `?`, line terminator or control character), or, after a space (`; ` in grammars without `;`
/// statements), an inert string statement or another bound callee's call in
/// reviewed form, then the same again.
fn reviewed_rest(grammar: &str, rest: &str, callees: &BTreeSet<String>, depth: usize) -> bool {
    if rest.is_empty() {
        return true;
    }
    let spaced = rest.trim_start_matches(' ');
    if spaced.len() < rest.len()
        && let Some(comment) = spaced.strip_prefix(line_comment(grammar))
    {
        // A Lua `--[` may open a long-bracket comment that runs past the
        // line end and hides the code after it, so it is never reviewed.
        return !comment.contains(['\\', '?'])
            && !comment.contains(breaks_line)
            && !(grammar == "lua" && comment.starts_with('['));
    }
    if depth >= 4 {
        return false;
    }
    let item = if needs_separator(grammar) {
        rest.strip_prefix("; ")
    } else {
        rest.strip_prefix(' ')
    };
    let Some(item) = item else {
        return false;
    };
    if let Some(end) = inert_string(grammar, item) {
        let after = &item[end..];
        let after = if needs_separator(grammar) {
            after
        } else {
            after.strip_prefix(';').unwrap_or("\u{0}")
        };
        return reviewed_rest(grammar, after, callees, depth + 1);
    }
    callees.iter().any(|callee| {
        item.strip_prefix(callee.as_str())
            .and_then(|s| s.strip_prefix(call_open(grammar)))
            .is_some_and(|tail| {
                reviewed_suffixes(grammar).iter().any(|suffix| {
                    tail.strip_prefix(suffix)
                        .is_some_and(|r| reviewed_rest(grammar, r, callees, depth + 1))
                })
            })
    })
}

/// The text before a checked call is indentation, at most one closed block
/// comment in the C-family grammars, then exactly one reviewed prefix.
/// Returns the indentation and the reviewed prefix, which the context pin
/// then fixes per checked call.
pub(super) fn reviewed_prefix<'p>(grammar: &str, prefix: &'p str) -> Option<(&'p str, &'p str)> {
    let mut rest = prefix.trim_start_matches([' ', '\t']);
    let indent = &prefix[..prefix.len() - rest.len()];
    if block_comments(grammar)
        && let Some(open) = rest.strip_prefix("/*")
    {
        let end = open.find("*/")?;
        if open[..end].contains(['\\', '?']) || open[..end].contains(breaks_line) {
            return None;
        }
        // In a nesting grammar the first `*/` closes only the inner comment,
        // so the call after it would still be commented out.
        if nested_comments(grammar) && open[..end].contains("/*") {
            return None;
        }
        rest = open[end + 2..].trim_start_matches([' ', '\t']);
    }
    reviewed_prefixes(grammar)
        .contains(&rest)
        .then_some((indent, rest))
}

/// Every callee a checked line may call: each case's `guard_call` and the
/// callee part of each terminal `site`.
fn bound_callees(grammar: &str, cases: &BTreeMap<String, Case>) -> BTreeSet<String> {
    let mut callees = BTreeSet::new();
    for case in cases.values() {
        callees.insert(case.guard_call.clone());
        if let Some(callee) = case.site.strip_suffix(call_open(grammar)) {
            callees.insert(callee.to_owned());
        }
    }
    callees
}

/// The reviewed form of one checked call: line, indentation, prefix and
/// suffix. Pinned with the context.
type Form = (usize, String, &'static str, String, &'static str);

/// A call spelled `width` bytes from `line:column` through its `(` sits in a
/// reviewed line form: a reviewed prefix before it and a reviewed tail after.
fn reviewed_call(
    grammar: &str,
    lines: &Lines<'_>,
    callees: &BTreeSet<String>,
    (line, column): (usize, usize),
    width: usize,
    kind: &'static str,
) -> Option<Form> {
    let text = lines.line(line)?;
    let start = column.checked_sub(1)?;
    let prefix = text.get(..start)?;
    let tail = text.get(start.checked_add(width)?..)?;
    let (indent, keyword) = reviewed_prefix(grammar, prefix)?;
    let suffix = reviewed_tail(grammar, tail, callees)?;
    Some((line, indent.to_owned(), kind, keyword.to_owned(), suffix))
}

/// Reviewed context pins: BLAKE3 over the line count, every line that holds
/// no checked call (by one-based line number and exact bytes) and the reviewed
/// form of every checked call (line, indentation, kind, prefix and suffix).
pub(super) const CONTEXT_PINS: [(&str, &str); 19] = [
    (
        "bash",
        "a49a31f19bec92978fcbae8c80495a93d7c9bd37ffafa341a5e070426256c18c",
    ),
    (
        "dart",
        "2e8cd9d363479d447cca4cb2abe48c4dd89b745431924e6cba913acd5ba0759a",
    ),
    (
        "elixir",
        "f2f3dd31042dd14ae4d4466b17d0a9c68b92593827ce8ee828c7c23b7daed363",
    ),
    (
        "lua",
        "f3b8eb48b2b99107f16d9ed8636a00721a73c1fe5e3518646ded64a967aabd07",
    ),
    (
        "c",
        "d27f8048571a9246d68bfae141a6d89b962409677a8a314b95f66e3280e6bc9e",
    ),
    (
        "cpp",
        "fcd5417aee39edb9d3762ea9b0aefd8fe95d46ed7a1db77f5b2b1810343c4ffe",
    ),
    (
        "scala",
        "33154f3ee6a9489f24cc94270858839c038cd78108c5d563872cf305cb868779",
    ),
    (
        "csharp",
        "87f80bc0eb39b4c36123570a7b348e5ff627af84f4485c2dc68066bb2a17173a",
    ),
    (
        "go",
        "13d3c97e90019ef1478e1bc391024bc3471d08a4ccbe16b8ead3a9374e21257f",
    ),
    (
        "java",
        "a04984b86e58f214e2c17b2687cd8e667e3702936027fd356447f3ffc199f489",
    ),
    (
        "javascript",
        "82747098f2f73f5d017a419dea9cb532ad19ee6efefceae7b4998947ce2a7032",
    ),
    (
        "kotlin",
        "3487f4df382feaaa79f96c0d735204c8060cb5855edc8d24cf966855708469b8",
    ),
    (
        "php",
        "d9000ad8e31993997c56739e2cfe3abccc13e805adb49ebb3a0974f2ddbc2733",
    ),
    (
        "python",
        "6475df63f66a184ac13d6986d96f1cbf2adc372cff56ec44bca358b167a26746",
    ),
    (
        "ruby",
        "f7501ea31822912ced62dead21dde673423fad75c5de228bf47335e98285d03d",
    ),
    (
        "rust",
        "87becb3beba0994fb476ff3d75c3869abf83f97266a1a8b209b0a499306af5fb",
    ),
    (
        "swift",
        "ede33714d488b16d445ba69d8656c5e1e1bddd864388739421e524e564d8fc78",
    ),
    (
        "tsx",
        "aebcd2eadf5b722caee7bec3177fce752eaf8592c72878a1224340186e93f8aa",
    ),
    (
        "typescript",
        "61734ac2130cdf98dff9b40e2bfe8288a55992a2e57da9867d7bce7cf62088aa",
    ),
];

/// The digest a context pin covers, and how many lines it pins whole.
pub(super) fn context_digest(lines: &Lines<'_>, forms: &BTreeSet<Form>) -> (usize, String) {
    let checked: BTreeSet<usize> = forms.iter().map(|f| f.0).collect();
    let mut hasher = blake3::Hasher::new();
    let put = |h: &mut blake3::Hasher, bytes: &[u8]| {
        h.update(&(bytes.len() as u64).to_le_bytes());
        h.update(bytes);
    };
    hasher.update(&(lines.count() as u64).to_le_bytes());
    let mut pinned = 0;
    for n in 1..=lines.count() {
        let Some(text) = lines.line(n) else { continue };
        if checked.contains(&n) {
            continue;
        }
        pinned += 1;
        hasher.update(&(n as u64).to_le_bytes());
        put(&mut hasher, text.as_bytes());
    }
    for (line, indent, kind, keyword, suffix) in forms {
        hasher.update(&(*line as u64).to_le_bytes());
        for part in [indent.as_str(), kind, keyword.as_str(), suffix] {
            put(&mut hasher, part.as_bytes());
        }
    }
    (pinned, hasher.finalize().to_hex().to_string())
}

/// Terminals in reviewed line forms, then the reviewed context pin.
fn check_context(
    profile: &Profile,
    grammar: &str,
    lines: &Lines<'_>,
    callees: &BTreeSet<String>,
    cases: &BTreeMap<String, Case>,
) -> Result<(), String> {
    let mut forms = BTreeSet::new();
    for case in cases.values() {
        let at = (case.line, case.call_column);
        let Some(form) = reviewed_call(grammar, lines, callees, at, case.site.len(), "terminal")
        else {
            let text = lines.line(case.line).unwrap_or_default();
            return Err(format!(
                "case {}: terminal {}:{} is not in a reviewed code line form ({text:?})",
                case.id, case.line, case.call_column
            ));
        };
        forms.insert(form);
        for &site in &case.guard_sites {
            let width = case.guard_call.len() + call_open(grammar).len();
            let form = reviewed_call(grammar, lines, callees, site, width, "guard")
                .ok_or_else(|| format!("case {}: guard site {site:?} lost its form", case.id))?;
            forms.insert(form);
        }
    }
    let (pinned, digest) = context_digest(lines, &forms);
    let pin = profile
        .pins
        .iter()
        .find(|(g, _)| *g == grammar)
        .map(|(_, pin)| *pin);
    if pin != Some(digest.as_str()) {
        return Err(format!(
            "context of {pinned} lines without a checked call or of a checked call's form has digest {digest}, not the reviewed pin"
        ));
    }
    Ok(())
}

/// Every bound grammar, read from a memory snapshot of the corpus directory.
///
/// The snapshot maps `/`-separated relative paths to bytes. It must hold exactly
/// the root files and one bindings and source pair per bound grammar.
pub(super) fn parse_corpus(
    corpus: &BTreeMap<String, Vec<u8>>,
    catalog: &Catalog,
) -> Result<Vec<Bindings>, String> {
    parse_corpus_with(&CONFORMANCE, corpus, catalog)
}

/// [`parse_corpus`] under a corpus profile: its root files, bound grammars and
/// context pins.
pub(super) fn parse_corpus_with(
    profile: &Profile,
    corpus: &BTreeMap<String, Vec<u8>>,
    catalog: &Catalog,
) -> Result<Vec<Bindings>, String> {
    let mut want: BTreeSet<String> = profile.root_files.iter().map(|f| (*f).to_owned()).collect();
    for (grammar, source) in profile.sources {
        want.insert(format!("{grammar}/bindings.toml"));
        want.insert(format!("{grammar}/{source}"));
    }
    for path in corpus.keys() {
        if !want.contains(path) {
            return Err(format!("foreign path {path:?} in the corpus"));
        }
    }
    if let Some(path) = want.iter().find(|p| !corpus.contains_key(*p)) {
        return Err(format!("missing path {path:?} in the corpus"));
    }
    let mut out = Vec::with_capacity(profile.sources.len());
    for (grammar, source) in profile.sources {
        let get = |name: String| corpus.get(&name).ok_or(format!("missing {name}"));
        let toml_bytes = get(format!("{grammar}/bindings.toml"))?;
        let toml_text = std::str::from_utf8(toml_bytes)
            .map_err(|e| format!("{grammar}/bindings.toml is not UTF-8: {e}"))?;
        let src = get(format!("{grammar}/{source}"))?;
        out.push(parse_with(profile, grammar, toml_text, src, catalog)?);
    }
    Ok(out)
}
