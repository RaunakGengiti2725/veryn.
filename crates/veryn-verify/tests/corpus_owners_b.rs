//! Binding coverage of the cross-language conformance corpus for JavaScript,
//! TSX, PHP, Ruby and Python. Every scenario binding is tied to exactly one
//! indexed terminal call at the bound byte location, inside the bound entry,
//! on the exact corpus path. The calls of each entry are pinned by source
//! line and callee spelling in `corpus_owners_b/<grammar>.rs`; names,
//! qualifiers, ordinals, owners, spans and locations are derived from those
//! pins and the source bytes, never from the index, and then compared with
//! the index.
//!
//! This is syntax-only coverage. A guard call observed here is not evidence
//! that a fact holds, and nothing here reads or produces expected outcomes.
//!
//! Syntactic limits, recorded rather than modeled:
//! - The index qualifies callables by the chain of enclosing callables only.
//!   A bound owner (PHP namespace, Ruby module chain) is checked against the
//!   source text: the innermost container whose extent contains every entry.
//!   JavaScript, TSX and Python bindings name no owner. The module key is
//!   never used as owner evidence.
//! - Qualifiers: JavaScript, TSX and Python report a dotted identifier chain;
//!   Ruby reports a single identifier or constant receiver (`Store`, not
//!   `Store::DB`); PHP reports a single name or variable (`Db`, `$hooks`).
//!   Other receivers have no qualifier.
//! - A callee that is not an identifier or `receiver<sep>identifier` (an
//!   index expression, or a PHP variable function such as
//!   `$require_publisher(...)`) is dynamic and has no name. Ruby `public_send`
//!   names the reflective dispatcher, never the checker, and stays dynamic.
//! - A shadowed checker spelled like the checker cannot be told apart from it
//!   by syntax, so it is pinned by spelling only.
//! - A Ruby `do ... end` block passed to a call is its own anonymous callable:
//!   calls inside it are owned by `<entry>::<anon>`, with their own ordinals.
//! - Ruby calls without parentheses (`doc.id`) are calls; their span is the
//!   callee text. A call with a `do` block spans through the block's `end`.
//! - Call and brace extents come from a scanner that skips string literals
//!   and comments, not from a parser. Python and Ruby blocks are indentation
//!   suites: the lines after the header line that are indented deeper than
//!   it, up to the first non-blank line indented no deeper. A Python suite
//!   written on its header line (`if x: pass`) is not modeled and is empty.
//! - A branch, loop or try pin names its block by an active header written
//!   once in the entry. An `else` block directly follows the block of its own
//!   `if`. A Ruby modifier (`call if x`) is pinned as the exact text after
//!   the call on its line. A header in a comment or literal anchors nothing.

mod corpus_owners_b {
    pub mod javascript;
    pub mod php;
    pub mod python;
    pub mod ruby;
    pub mod tsx;
}

use std::{collections::BTreeSet, fs, ops::Range, path::PathBuf};
use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SemanticKey, SiteKey},
};
use veryn_lang::universal::{Call, Grammar, SourceKind, SyntaxIndex, classify, index, index_batch};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    /// The checker-like call of the binding, spelled exactly `guard_call`.
    Guard,
    /// The checker-like call of the binding, chosen at run time.
    Dynamic,
    /// The bound terminal effect.
    Terminal,
    /// The loader of a loader binding.
    Loader,
    Other,
}

/// A block of an entry, found from an active header written exactly once in
/// the entry: outside comments and literals and token-bounded at both ends.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Block {
    /// The block of a header such as `if (x)`, a loop header or `try`.
    Head(&'static str),
    /// The `else` block that directly follows the block of this `if` header.
    Else(&'static str),
    /// A Ruby statement modifier: exactly this text, after one space, ends
    /// the call's line.
    Modifier(&'static str),
}

/// How a call's extent is written.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Shape {
    /// `callee(` up to its balanced `)`.
    Paren,
    /// A Ruby call without arguments or parentheses: the callee text alone.
    Bare,
    /// A Ruby call with a `do ... end` block, through the block's `end`.
    DoBlock,
}

/// One call in an entry: the line of its start and its callee text as
/// written. `within` is a block of the entry that must contain the whole
/// call. `nested` calls are owned by the entry's one `do` block.
#[derive(Clone, Copy, Debug)]
pub struct Pin {
    pub line: usize,
    pub callee: &'static str,
    pub role: Role,
    pub within: Option<Block>,
    pub shape: Shape,
    pub nested: bool,
}

impl Pin {
    pub const fn within(self, head: &'static str) -> Self {
        Self {
            within: Some(Block::Head(head)),
            ..self
        }
    }
    pub const fn within_else(self, head: &'static str) -> Self {
        Self {
            within: Some(Block::Else(head)),
            ..self
        }
    }
    pub const fn modifier(self, text: &'static str) -> Self {
        Self {
            within: Some(Block::Modifier(text)),
            ..self
        }
    }
    pub const fn bare(self) -> Self {
        Self {
            shape: Shape::Bare,
            ..self
        }
    }
    pub const fn do_block(self) -> Self {
        Self {
            shape: Shape::DoBlock,
            ..self
        }
    }
    pub const fn nested(self) -> Self {
        Self {
            nested: true,
            ..self
        }
    }
}

const fn pin(line: usize, callee: &'static str, role: Role) -> Pin {
    Pin {
        line,
        callee,
        role,
        within: None,
        shape: Shape::Paren,
        nested: false,
    }
}

pub const fn guard(line: usize, callee: &'static str) -> Pin {
    pin(line, callee, Role::Guard)
}
pub const fn dynamic(line: usize, callee: &'static str) -> Pin {
    pin(line, callee, Role::Dynamic)
}
pub const fn term(line: usize, callee: &'static str) -> Pin {
    pin(line, callee, Role::Terminal)
}
pub const fn loader(line: usize, callee: &'static str) -> Pin {
    pin(line, callee, Role::Loader)
}
pub const fn other(line: usize, callee: &'static str) -> Pin {
    pin(line, callee, Role::Other)
}

/// Every call of one entry, in source order.
#[derive(Clone, Copy, Debug)]
pub struct Expect {
    pub id: &'static str,
    pub pins: &'static [Pin],
}

/// Which receivers the index spells as a qualifier.
#[derive(Clone, Copy, Debug)]
pub enum Qualifier {
    /// A chain of identifiers joined by `.`.
    DottedChain,
    /// One identifier or constant.
    Identifier,
    /// One name, or one `$` variable.
    Variable,
}

/// How blocks are delimited.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Layout {
    Braces,
    /// Indentation suites; `colon` when a header line must end with `:`.
    Indent {
        colon: bool,
    },
}

/// What a binding's `owner` names.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Owner {
    /// No owner field; the whole file contains the entries.
    File,
    /// `namespace A\B;`, extending to the end of the file.
    Namespace,
    /// A chain of nested `module A` ... `module B` blocks, written `A::B`.
    Modules,
}

pub struct Lang {
    pub grammar: &'static str,
    /// The grammar the corpus path must be dispatched to.
    pub dispatch: Grammar,
    /// Text that starts every entry declaration, immediately before its name.
    pub decl: &'static str,
    pub owner: Owner,
    pub layout: Layout,
    /// Receiver separators, any of which may precede a callee name.
    pub separators: &'static [&'static str],
    pub qualifier: Qualifier,
    pub hash_comments: bool,
    pub slash_comments: bool,
    pub triple_quotes: bool,
    /// Named reflective dispatchers: a call of one is dynamic, never a checker.
    pub dispatchers: &'static [&'static str],
    /// A statement calling the terminal, appended to the guard line of
    /// `straight` without moving any line.
    pub extra_terminal: &'static str,
    /// A comment marker and the terminal call written after it.
    pub comment_terminal: (&'static str, &'static str),
    pub expects: &'static [Expect],
}

fn langs() -> [&'static Lang; 5] {
    [
        &corpus_owners_b::javascript::LANG,
        &corpus_owners_b::tsx::LANG,
        &corpus_owners_b::php::LANG,
        &corpus_owners_b::ruby::LANG,
        &corpus_owners_b::python::LANG,
    ]
}

type Check<T = ()> = Result<T, String>;

/// One in-memory change to an indexed call, given another definition key.
type IndexDrift = fn(&mut Call, &SemanticKey);

macro_rules! ensure {
    ($cond:expr, $($msg:tt)+) => {
        if !$cond {
            return Err(format!($($msg)+));
        }
    };
}

// ---------------------------------------------------------------- reading

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/conformance")
}

fn table(path: PathBuf) -> toml::Table {
    fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .parse()
        .unwrap()
}

/// Scenario ids in order. No other scenario field is read.
fn scenario_ids() -> Vec<String> {
    let t = table(corpus().join("scenarios.toml"));
    assert_eq!(t["schema_version"].as_integer(), Some(1));
    t["scenario"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap().to_owned())
        .collect()
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Binding {
    id: String,
    source: String,
    entry: String,
    owner: Option<String>,
    sink: String,
    line: usize,
    column: usize,
    call_column: usize,
    site: String,
    guard_call: String,
    guard_symbol: String,
    loader_symbol: Option<String>,
}

fn bindings(lang: &Lang) -> Vec<Binding> {
    let t = table(corpus().join(lang.grammar).join("bindings.toml"));
    assert_eq!(t["schema_version"].as_integer(), Some(1));
    assert_eq!(t["grammar"].as_str(), Some(lang.grammar));
    let text = |c: &toml::Value, k: &str| c[k].as_str().unwrap().to_owned();
    let optional = |c: &toml::Value, k: &str| c.get(k).map(|v| v.as_str().unwrap().to_owned());
    let number = |c: &toml::Value, k: &str| usize::try_from(c[k].as_integer().unwrap()).unwrap();
    t["case"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| Binding {
            id: text(c, "id"),
            source: text(c, "source"),
            entry: text(c, "entry"),
            owner: optional(c, "owner"),
            sink: text(c, "sink"),
            line: number(c, "line"),
            column: number(c, "column"),
            call_column: number(c, "call_column"),
            site: text(c, "site"),
            guard_call: text(c, "guard_call"),
            guard_symbol: text(c, "guard_symbol"),
            loader_symbol: optional(c, "loader_symbol"),
        })
        .collect()
}

/// The exact corpus path of a binding's source.
fn corpus_path(lang: &Lang, b: &Binding) -> String {
    format!("fixtures/conformance/{}/{}", lang.grammar, b.source)
}

fn read_source(path: &str) -> String {
    let full = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path);
    fs::read_to_string(full).unwrap()
}

fn grammar_of(path: &str) -> Check<Grammar> {
    let p = RepoPath::new(path).map_err(|e| format!("{e:?}"))?;
    match classify(&p) {
        SourceKind::Grammar(g) => Ok(g),
        other => Err(format!("{path} classified as {other:?}")),
    }
}

fn index_at(path: &str, source: &str) -> Check<SyntaxIndex> {
    index_outcome(path, source).map_err(|e| format!("{path}: {e:?}"))
}

/// The raw index outcome, so a caller can tell a whole-file parse error from
/// a harness failure. A path the harness cannot classify is a harness bug.
fn index_outcome(path: &str, source: &str) -> Result<SyntaxIndex, UnknownCause> {
    let grammar = grammar_of(path).unwrap();
    let p = RepoPath::new(path).unwrap();
    index(grammar, &p, source.as_bytes())
}

/// The rejection probes whose edited source CPython itself rejects. Only
/// these may pass `parse_error_ok` to `rejecting`.
const PARSE_ERROR_PROBES: &[&str] = &["arm dedented"];

/// What a drift probe that expects a rejection may see when it indexes an
/// edited source. A whole-file `ParseError` counts as a rejection by itself
/// only on Python and only when `parse_error_ok` is set, which a probe does
/// only when CPython itself rejects its edited source (such layouts may be
/// refused by the index). A probe whose edit is valid Python passes `false`,
/// so an index that refuses valid Python fails the probe instead of being
/// counted as a rejection. Every other grammar and every other cause is a
/// harness failure. Acceptance probes never come through here: they require
/// `Ok`. The probes allowed to set `parse_error_ok` are pinned in
/// `PARSE_ERROR_PROBES`, so setting it on any other probe is a failure.
fn rejecting(
    lang: &Lang,
    what: &str,
    parse_error_ok: bool,
    outcome: Result<SyntaxIndex, UnknownCause>,
) -> Check<Result<SyntaxIndex, &'static str>> {
    if parse_error_ok && !PARSE_ERROR_PROBES.contains(&what) {
        return Err(format!(
            "{}: {what}: only a probe whose edit CPython rejects may accept a ParseError",
            lang.grammar
        ));
    }
    match outcome {
        Ok(ix) => Ok(Ok(ix)),
        Err(UnknownCause::ParseError) if parse_error_ok && lang.grammar == "python" => {
            Ok(Err("ParseError"))
        }
        Err(e) => Err(format!(
            "{}: {what}: edited source not indexed: {e:?}",
            lang.grammar
        )),
    }
}

/// `rejecting` on synthetic outcomes: only Python with `parse_error_ok` set
/// by an allowlisted probe turns a whole-file `ParseError` into a rejection;
/// Python without the flag, every other grammar with or without it, and every
/// other cause stay a failure, a probe outside the allowlist cannot set the
/// flag, and an index otherwise passes through unchanged.
fn rejecting_rules() {
    use corpus_owners_b::{javascript, php, python, ruby, tsx};
    let ok = index_outcome("scratch/ok.py", "x = 1\n").unwrap();
    for lang in [
        &javascript::LANG,
        &tsx::LANG,
        &php::LANG,
        &ruby::LANG,
        &python::LANG,
    ] {
        let g = lang.grammar;
        // A probe outside the allowlist may not set the flag at all.
        rejecting(lang, "control", true, Ok(ok.clone())).expect_err(g);
        rejecting(lang, "control", true, Err(UnknownCause::ParseError)).expect_err(g);
        for (flag, what) in [
            (false, "control"),
            (false, "arm dedented"),
            (true, "arm dedented"),
        ] {
            assert_eq!(
                rejecting(lang, what, flag, Ok(ok.clone())),
                Ok(Ok(ok.clone())),
                "{g} {flag}"
            );
            let parse = rejecting(lang, what, flag, Err(UnknownCause::ParseError));
            if flag && g == "python" {
                assert_eq!(parse, Ok(Err("ParseError")), "{g}");
            } else {
                let err = parse.expect_err(g);
                assert!(err.contains("ParseError"), "{g} {flag}: {err}");
            }
            for cause in [UnknownCause::FrontendPanic, UnknownCause::DepthCap] {
                rejecting(lang, what, flag, Err(cause)).expect_err(g);
            }
        }
    }
}

// ------------------------------------------------------- source arithmetic

fn line_start(src: &str, line: usize) -> Check<usize> {
    ensure!(line >= 1, "line {line}");
    if line == 1 {
        return Ok(0);
    }
    src.match_indices('\n')
        .nth(line - 2)
        .map(|(i, _)| i + 1)
        .ok_or_else(|| format!("no line {line}"))
}

fn line_text(src: &str, line: usize) -> Check<Range<usize>> {
    let start = line_start(src, line)?;
    let end = src[start..].find('\n').map_or(src.len(), |i| start + i);
    Ok(start..end)
}

/// One-based line and one-based UTF-8 byte column of a byte offset.
fn coords(src: &str, offset: usize) -> (usize, usize) {
    let prefix = &src.as_bytes()[..offset];
    let line = 1 + prefix.iter().filter(|b| **b == b'\n').count();
    let start = prefix
        .iter()
        .rposition(|b| *b == b'\n')
        .map_or(0, |i| i + 1);
    (line, offset - start + 1)
}

/// Byte offset of a one-based line and byte column within that line.
fn offset_of(src: &str, line: usize, column: usize) -> Check<usize> {
    let range = line_text(src, line)?;
    ensure!(
        column >= 1 && range.start + column - 1 < range.end,
        "column {column} is outside line {line}"
    );
    Ok(range.start + column - 1)
}

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// A byte that continues a name or receiver chain, so a token cannot start
/// right after it: `.`, `::`, `->`, `$`, `\` and `@` included.
fn continues(b: u8) -> bool {
    is_ident(b) || matches!(b, b'.' | b':' | b'>' | b'$' | b'\\' | b'@')
}

/// Leading spaces and tabs of the line starting at `start`.
fn indent(src: &str, start: usize) -> usize {
    src.as_bytes()[start..]
        .iter()
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count()
}

/// Skip a literal or comment starting at `i`, returning the index after it.
fn skip_trivia(lang: &Lang, bytes: &[u8], i: usize) -> Option<usize> {
    let b = bytes[i];
    let next = bytes.get(i + 1).copied();
    if lang.triple_quotes && matches!(b, b'"' | b'\'') && bytes[i..].starts_with(&[b, b, b]) {
        let close = [b, b, b];
        return Some(
            bytes[i + 3..]
                .windows(3)
                .position(|w| w == close)
                .map_or(bytes.len(), |p| i + 3 + p + 3),
        );
    }
    let line_end = || {
        bytes[i..]
            .iter()
            .position(|b| *b == b'\n')
            .map_or(bytes.len(), |p| i + p)
    };
    match b {
        b'"' | b'\'' | b'`' => {
            let mut j = i + 1;
            while j < bytes.len() {
                if bytes[j] == b'\\' {
                    j += 2;
                    continue;
                }
                if bytes[j] == b {
                    return Some(j + 1);
                }
                j += 1;
            }
            Some(bytes.len())
        }
        b'#' if lang.hash_comments => Some(line_end()),
        b'/' if lang.slash_comments && next == Some(b'/') => Some(line_end()),
        b'/' if lang.slash_comments && next == Some(b'*') => Some(
            bytes[i + 2..]
                .windows(2)
                .position(|w| w == b"*/")
                .map_or(bytes.len(), |p| i + 2 + p + 2),
        ),
        _ => None,
    }
}

/// The index after the bracket that closes the one at `open`.
fn close(lang: &Lang, src: &str, open: usize) -> Check<usize> {
    let bytes = src.as_bytes();
    let (o, c) = match bytes[open] {
        b'(' => (b'(', b')'),
        b'{' => (b'{', b'}'),
        other => return Err(format!("no bracket at {open}: {:?}", other as char)),
    };
    let (mut depth, mut i) = (0usize, open);
    while i < bytes.len() {
        if let Some(next) = skip_trivia(lang, bytes, i) {
            i = next;
            continue;
        }
        if bytes[i] == o {
            depth += 1;
        } else if bytes[i] == c {
            depth -= 1;
            if depth == 0 {
                return Ok(i + 1);
            }
        }
        i += 1;
    }
    Err(format!("unclosed bracket at {open}"))
}

/// True when `at` is inside a comment or literal, scanning from `from`.
fn in_trivia(lang: &Lang, src: &str, from: usize, at: usize) -> bool {
    let bytes = src.as_bytes();
    let mut i = from;
    while i < at {
        match skip_trivia(lang, bytes, i) {
            Some(next) if next > at => return true,
            Some(next) => i = next,
            None => i += 1,
        }
    }
    false
}

/// Occurrences of `needle` in `src[range]` that start a token and lie outside
/// comments and literals.
fn tokens(lang: &Lang, src: &str, range: Range<usize>, needle: &str) -> Vec<usize> {
    src[range.clone()]
        .match_indices(needle)
        .map(|(i, _)| range.start + i)
        .filter(|&i| {
            let before = i.checked_sub(1).map(|j| src.as_bytes()[j]);
            !before.is_some_and(continues) && !in_trivia(lang, src, range.start.min(i), i)
        })
        .collect()
}

/// The first byte at or after `i` that is not whitespace or a comment.
fn skip_space(lang: &Lang, src: &str, mut i: usize) -> usize {
    let bytes = src.as_bytes();
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
        } else if !matches!(bytes[i], b'"' | b'\'' | b'`')
            && let Some(next) = skip_trivia(lang, bytes, i)
        {
            i = next;
        } else {
            break;
        }
    }
    i
}

/// The one active occurrence of `head` in `range`, token-bounded at both ends.
fn header(lang: &Lang, src: &str, range: Range<usize>, head: &str) -> Check<usize> {
    let ends_ident = head.as_bytes().last().copied().is_some_and(is_ident);
    let hits: Vec<_> = tokens(lang, src, range, head)
        .into_iter()
        .filter(|&i| {
            !(ends_ident
                && src
                    .as_bytes()
                    .get(i + head.len())
                    .copied()
                    .is_some_and(is_ident))
        })
        .collect();
    let [at] = hits[..] else {
        return Err(format!(
            "{} active headers {head:?} in the entry",
            hits.len()
        ));
    };
    Ok(at)
}

/// The brace block that follows `at` after only whitespace and comments.
fn brace_after(lang: &Lang, src: &str, at: usize, what: &str) -> Check<Range<usize>> {
    let open = skip_space(lang, src, at);
    ensure!(
        src.as_bytes().get(open) == Some(&b'{'),
        "{what:?} is not followed by its opening brace"
    );
    Ok(open..close(lang, src, open)?)
}

/// The indentation suite of the line containing `at`: from the end of that
/// line to the start of the first later non-blank, non-comment line that is
/// indented no deeper. Returns the suite and the offset of that closing
/// line's first token.
fn suite(lang: &Lang, src: &str, at: usize, what: &str) -> Check<(Range<usize>, usize)> {
    let line = coords(src, at).0;
    let head = line_text(src, line)?;
    let depth = indent(src, head.start);
    if lang.layout == (Layout::Indent { colon: true }) {
        ensure!(
            src[at..head.end].trim_end().ends_with(':'),
            "{what:?} does not open an indented suite"
        );
    }
    let mut body = false;
    for l in line + 1.. {
        let r = line_text(src, l).map_err(|_| format!("{what:?} has no closing line"))?;
        let t = src[r.clone()].trim();
        if t.is_empty() || (lang.hash_comments && t.starts_with('#')) {
            continue;
        }
        let d = indent(src, r.start);
        if d <= depth {
            ensure!(body, "{what:?} has an empty suite");
            return Ok((head.end..r.start, r.start + d));
        }
        body = true;
    }
    unreachable!()
}

/// True when `word` is written at `at` as a whole token.
fn word_at(src: &str, at: usize, word: &str) -> bool {
    src[at..].starts_with(word)
        && !src
            .as_bytes()
            .get(at + word.len())
            .copied()
            .is_some_and(is_ident)
}

/// The extent of a block of the entry.
fn block(lang: &Lang, src: &str, entry: Range<usize>, sel: Block) -> Check<Range<usize>> {
    let (head, is_else) = match sel {
        Block::Head(h) => (h, false),
        Block::Else(h) => (h, true),
        Block::Modifier(m) => return Err(format!("modifier {m:?} has no block")),
    };
    let at = header(lang, src, entry.clone(), head)?;
    let r = match lang.layout {
        Layout::Braces => {
            let mut r = brace_after(lang, src, at + head.len(), head)?;
            if is_else {
                let e = skip_space(lang, src, r.end);
                ensure!(word_at(src, e, "else"), "the block of {head:?} has no else");
                r = brace_after(lang, src, e + 4, "else")?;
            }
            r
        }
        Layout::Indent { colon } => {
            let (mut r, closing) = suite(lang, src, at, head)?;
            if is_else {
                let line = line_text(src, coords(src, closing).0)?;
                let want = if colon { "else:" } else { "else" };
                ensure!(
                    src[closing..line.end].trim_end() == want,
                    "the block of {head:?} has no else"
                );
                r = suite(lang, src, closing, "else")?.0;
            }
            r
        }
    };
    ensure!(r.end <= entry.end, "the block of {head:?} leaves the entry");
    Ok(r)
}

// ------------------------------------------------------- derived expectations

/// A call derived from a pin and the source bytes alone.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Derived {
    role: Role,
    callee: &'static str,
    span: Range<usize>,
    location: usize,
    name: Option<String>,
    qualifier: Option<String>,
    hint: String,
    ordinal: u32,
    nested: bool,
    /// The `do ... end` block of a `DoBlock` call.
    block: Option<Range<usize>>,
}

fn simple_ident(s: &str) -> bool {
    !s.is_empty()
        && !s.as_bytes()[0].is_ascii_digit()
        && s.bytes().all(is_ident)
        && !matches!(s, "class" | "this" | "new" | "super")
}

/// Name and qualifier of a callee spelling under the grammar's receiver rule.
fn spelling(lang: &Lang, callee: &str) -> (Option<String>, Option<String>) {
    let split = lang
        .separators
        .iter()
        .filter_map(|sep| callee.rfind(sep).map(|i| (i, sep.len())))
        .max();
    let (prefix, name) = match split {
        Some((i, n)) => (Some(&callee[..i]), &callee[i + n..]),
        None => (None, callee),
    };
    if !simple_ident(name) {
        return (None, None);
    }
    let qualifier = prefix.filter(|p| match lang.qualifier {
        Qualifier::DottedChain => p.split('.').all(simple_ident),
        Qualifier::Identifier => simple_ident(p),
        Qualifier::Variable => simple_ident(p.strip_prefix('$').unwrap_or(p)),
    });
    (Some(name.to_owned()), qualifier.map(str::to_owned))
}

fn derive(lang: &Lang, src: &str, entry: Range<usize>, pins: &[Pin]) -> Check<Vec<Derived>> {
    let mut out: Vec<Derived> = vec![];
    for p in pins {
        let line = line_text(src, p.line)?;
        ensure!(
            line.start >= entry.start && line.end <= entry.end,
            "pin line {} is outside the entry",
            p.line
        );
        let needle = match p.shape {
            Shape::Paren => format!("{}(", p.callee),
            Shape::Bare => p.callee.to_owned(),
            Shape::DoBlock => format!("{} do", p.callee),
        };
        let starts: Vec<_> = tokens(lang, src, line.clone(), &needle)
            .into_iter()
            .filter(|&i| match p.shape {
                Shape::Paren => true,
                Shape::Bare => !src
                    .as_bytes()
                    .get(i + needle.len())
                    .is_some_and(|&b| continues(b) || b == b'('),
                Shape::DoBlock => word_at(src, i + p.callee.len() + 1, "do"),
            })
            .collect();
        let [start] = starts[..] else {
            return Err(format!(
                "{} occurrences of {:?} on line {}",
                starts.len(),
                p.callee,
                p.line
            ));
        };
        let (end, do_range) = match p.shape {
            Shape::Paren => (close(lang, src, start + p.callee.len())?, None),
            Shape::Bare => (start + p.callee.len(), None),
            Shape::DoBlock => {
                let open = start + p.callee.len() + 1;
                let (_, closing) = suite(lang, src, open, p.callee)?;
                ensure!(
                    word_at(src, closing, "end"),
                    "the do block of {:?} does not close with end",
                    p.callee
                );
                (closing + 3, Some(open..closing + 3))
            }
        };
        let (name, qualifier) = spelling(lang, p.callee);
        let location = match &name {
            Some(n) => start + p.callee.len() - n.len(),
            None => start,
        };
        match p.within {
            Some(Block::Modifier(m)) => ensure!(
                src[end..line.end] == format!(" {m}"),
                "{:?} on line {} is not under the modifier {m:?}",
                p.callee,
                p.line
            ),
            Some(sel) => {
                let r = block(lang, src, entry.clone(), sel)?;
                ensure!(
                    r.start < start && end <= r.end,
                    "{:?} on line {} is outside {sel:?}",
                    p.callee,
                    p.line
                );
            }
            None => {}
        }
        let hint = name.clone().unwrap_or_else(|| "<dynamic>".to_owned());
        out.push(Derived {
            role: p.role,
            callee: p.callee,
            span: start..end,
            location,
            name,
            qualifier,
            hint,
            ordinal: 0,
            nested: p.nested,
            block: do_range,
        });
    }
    // Nested calls lie in the entry's one do block; no other call does.
    let blocks: Vec<_> = out.iter().filter_map(|d| d.block.clone()).collect();
    ensure!(blocks.len() <= 1, "{} do blocks in the entry", blocks.len());
    for d in &out {
        let inside = blocks
            .first()
            .is_some_and(|b| b.start < d.span.start && d.span.end <= b.end);
        ensure!(
            inside == d.nested,
            "{:?} at {:?} is {} the do block but pinned {}",
            d.callee,
            d.span,
            if inside { "inside" } else { "outside" },
            if d.nested { "nested" } else { "unnested" }
        );
    }
    out.sort_by_key(|d| (d.location, d.span.start));
    for i in 0..out.len() {
        let earlier = out[..i]
            .iter()
            .filter(|d| d.hint == out[i].hint && d.nested == out[i].nested)
            .count();
        out[i].ordinal = u32::try_from(earlier).unwrap();
    }
    Ok(out)
}

/// The entry's declaration name offset and textual extent: from its unique
/// declaration to the next declaration or the owner's end.
fn entry_extent(
    lang: &Lang,
    src: &str,
    entry: &str,
    owner: Range<usize>,
) -> Check<(usize, Range<usize>)> {
    let decls = tokens(lang, src, owner.clone(), &format!("{}{entry}(", lang.decl));
    let [decl] = decls[..] else {
        return Err(format!("{} declarations of {entry}", decls.len()));
    };
    let from = decl + lang.decl.len();
    let end = tokens(lang, src, from..owner.end, lang.decl)
        .first()
        .copied()
        .unwrap_or(owner.end);
    Ok((from, decl..end))
}

/// The one active `head name` declaration in `range`, token-bounded.
fn container(lang: &Lang, src: &str, range: Range<usize>, head: &str, name: &str) -> Check<usize> {
    let hits: Vec<_> = tokens(lang, src, range, &format!("{head}{name}"))
        .into_iter()
        .filter(|&i| {
            let after = src.as_bytes().get(i + head.len() + name.len()).copied();
            !after.is_some_and(|b| is_ident(b) || b == b'\\' || b == b':')
        })
        .collect();
    let [at] = hits[..] else {
        return Err(format!("{} declarations of owner {head}{name}", hits.len()));
    };
    Ok(at)
}

/// The bound owner's extent in source text: the innermost container named by
/// the binding, with no further container of the same kind inside it.
fn owner_extent(lang: &Lang, src: &str, owner: Option<&str>) -> Check<Range<usize>> {
    let all = 0..src.len();
    match (lang.owner, owner) {
        (Owner::File, None) => Ok(all),
        (Owner::File, Some(o)) => Err(format!("unexpected owner {o:?}")),
        (_, None) => Err("no owner".to_owned()),
        (Owner::Namespace, Some(o)) => {
            let at = container(lang, src, all, "namespace ", o)?;
            ensure!(
                src[at + 10 + o.len()..].starts_with(';'),
                "namespace {o} is not a statement"
            );
            let inner = tokens(lang, src, at + 10..src.len(), "namespace ");
            ensure!(inner.is_empty(), "owner {o} contains another namespace");
            Ok(at..src.len())
        }
        (Owner::Modules, Some(o)) => {
            let (mut r, mut at) = (all, 0);
            for part in o.split("::") {
                at = container(lang, src, r.clone(), "module ", part)?;
                let (_, closing) = suite(lang, src, at, part)?;
                ensure!(word_at(src, closing, "end"), "module {part} does not close");
                let start = line_start(src, coords(src, at).0)?;
                r = start..closing + 3;
            }
            let inner = tokens(lang, src, at + 7..r.end, "module ");
            ensure!(inner.is_empty(), "owner {o} contains another module");
            Ok(r)
        }
    }
}

// ------------------------------------------------------------------ checks

/// Everything one binding needs from one indexed file.
struct Bound<'a> {
    key: SiteKey,
    def: &'a SemanticKey,
    /// The definition of the entry's `do` block, when it has one.
    block: Option<&'a SemanticKey>,
    calls: Vec<Derived>,
    entry: Range<usize>,
}

fn expect_for<'l>(lang: &'l Lang, id: &str) -> Check<&'l Expect> {
    lang.expects
        .iter()
        .find(|e| e.id == id)
        .ok_or_else(|| format!("no pins for {id}"))
}

/// The terminal: exactly one indexed call at the bound name token and call
/// start, with the bound spelling and the call's real extent.
fn check_site<'a>(
    lang: &Lang,
    b: &Binding,
    pins: &[Pin],
    src: &str,
    ix: &'a SyntaxIndex,
) -> Check<Bound<'a>> {
    let id = &b.id;
    ensure!(
        ix.complete && ix.diagnostics.is_empty(),
        "{id}: index incomplete {:?}",
        ix.diagnostics
    );
    let path = corpus_path(lang, b);
    let owner = owner_extent(lang, src, b.owner.as_deref()).map_err(|e| format!("{id}: {e}"))?;
    let (name_at, entry) =
        entry_extent(lang, src, &b.entry, owner).map_err(|e| format!("{id}: {e}"))?;
    let calls = derive(lang, src, entry.clone(), pins).map_err(|e| format!("{id}: {e}"))?;

    let at = offset_of(src, b.line, b.column).map_err(|e| format!("{id}: {e}"))?;
    let start = offset_of(src, b.line, b.call_column).map_err(|e| format!("{id}: {e}"))?;
    ensure!(
        entry.start <= start && at < entry.end,
        "{id}: bound terminal is outside entry {}",
        b.entry
    );
    ensure!(
        !in_trivia(lang, src, entry.start, at),
        "{id}: bound terminal is inside a comment or literal"
    );
    ensure!(
        src[at..].starts_with(&format!("{}(", b.sink)) && !is_ident(src.as_bytes()[at - 1]),
        "{id}: no {:?} call token at {}:{}",
        b.sink,
        b.line,
        b.column
    );
    ensure!(
        b.site.ends_with(&format!("{}(", b.sink))
            && src[start..].starts_with(&b.site)
            && start + b.site.len() == at + b.sink.len() + 1,
        "{id}: site {:?} does not span {}:{} to the terminal",
        b.site,
        b.line,
        b.call_column
    );
    let end = close(lang, src, at + b.sink.len()).map_err(|e| format!("{id}: {e}"))?;

    let terminals: Vec<_> = calls.iter().filter(|c| c.role == Role::Terminal).collect();
    let [t] = terminals[..] else {
        return Err(format!("{id}: {} pinned terminals", terminals.len()));
    };
    ensure!(
        t.span == (start..end) && t.location == at && t.name.as_deref() == Some(&*b.sink),
        "{id}: pinned terminal {t:?} differs from the binding at {start}..{end}"
    );

    let hits: Vec<_> = ix
        .calls
        .iter()
        .filter(|c| c.location.offset == at)
        .collect();
    let [call] = hits[..] else {
        return Err(format!(
            "{id}: {} indexed calls at the terminal",
            hits.len()
        ));
    };
    ensure!(
        call.span == (start..end),
        "{id}: indexed terminal span {:?} expected {:?}",
        call.span,
        start..end
    );
    ensure!(
        (call.location.line, call.location.column) == (b.line, b.column)
            && coords(src, at) == (b.line, b.column),
        "{id}: indexed terminal at {}:{}",
        call.location.line,
        call.location.column
    );
    ensure!(
        call.name.as_deref() == Some(&*b.sink) && call.key.callee_hint() == b.sink,
        "{id}: indexed terminal name {:?}",
        call.name
    );
    ensure!(
        call.qualifier == t.qualifier,
        "{id}: indexed qualifier {:?} spelled {:?}",
        call.qualifier,
        t.qualifier
    );
    ensure!(
        call.key.function().repo_path().as_str() == path,
        "{id}: terminal key on {} expected {path}",
        call.key.function().repo_path().as_str()
    );
    let in_entry: Vec<_> = ix
        .calls
        .iter()
        .filter(|c| entry.start <= c.span.start && c.span.end <= entry.end)
        .filter(|c| c.name.as_deref() == Some(&*b.sink))
        .collect();
    ensure!(
        in_entry.len() == 1,
        "{id}: {} {} terminals in the entry",
        in_entry.len(),
        b.sink
    );
    let def = ix
        .definitions
        .iter()
        .find(|d| d.location.offset == name_at)
        .map(|d| &d.key)
        .ok_or_else(|| format!("{id}: no indexed definition at the {} declaration", b.entry))?;
    // Other definitions that start inside the entry are exactly its do blocks.
    let inner: Vec<_> = ix
        .definitions
        .iter()
        .filter(|d| &d.key != def && entry.start < d.span.start && d.span.start < entry.end)
        .collect();
    let blocks: Vec<_> = calls.iter().filter_map(|c| c.block.clone()).collect();
    ensure!(
        inner.len() == blocks.len(),
        "{id}: {} nested definitions in the entry, {} do blocks pinned",
        inner.len(),
        blocks.len()
    );
    let block = match (&inner[..], &blocks[..]) {
        ([d], [r]) => {
            let symbol = format!("{}::<anon>", b.entry);
            ensure!(
                d.span == *r && d.location.offset == r.start && d.key.qualified_symbol() == symbol,
                "{id}: nested definition {} at {:?} is not the do block {r:?} of {}",
                d.key.qualified_symbol(),
                d.span,
                b.entry
            );
            Some(&d.key)
        }
        _ => None,
    };
    Ok(Bound {
        key: call.key.clone(),
        def,
        block,
        calls,
        entry,
    })
}

/// The terminal's owning key is the bound entry, exactly, or the entry's
/// do block when the terminal is nested in it, and that owner is the nearest
/// enclosing definition; the bound owner declaration contains the entry.
fn check_owner(lang: &Lang, b: &Binding, ix: &SyntaxIndex, bound: &Bound<'_>) -> Check {
    let id = &b.id;
    let path = corpus_path(lang, b);
    let terminal = bound
        .calls
        .iter()
        .find(|c| c.role == Role::Terminal)
        .ok_or_else(|| format!("{id}: no terminal"))?;
    let (expected, symbol) = if terminal.nested {
        let block = bound
            .block
            .ok_or_else(|| format!("{id}: nested terminal without a do block"))?;
        (block, format!("{}::<anon>", b.entry))
    } else {
        (bound.def, b.entry.clone())
    };
    let owner = bound.key.function();
    ensure!(
        owner == expected
            && owner.qualified_symbol() == symbol
            && owner.repo_path().as_str() == path,
        "{id}: terminal owner {} on {} is not the {symbol} definition on {path}",
        owner.qualified_symbol(),
        owner.repo_path().as_str()
    );
    ensure!(owner != &ix.module, "{id}: terminal owned by the module");
    let named: Vec<_> = ix
        .definitions
        .iter()
        .filter(|d| d.key.qualified_symbol() == b.entry)
        .collect();
    let [def] = named[..] else {
        return Err(format!(
            "{id}: {} definitions named {}",
            named.len(),
            b.entry
        ));
    };
    ensure!(
        def.span.start <= terminal.span.start && terminal.span.end <= def.span.end,
        "{id}: definition span {:?} does not contain the terminal",
        def.span
    );
    ensure!(
        def.span.start == bound.entry.start && def.span.end <= bound.entry.end,
        "{id}: definition span {:?} is not the declared extent {:?}",
        def.span,
        bound.entry
    );
    let enclosing: Vec<_> = ix
        .definitions
        .iter()
        .filter(|d| d.span.start <= terminal.span.start && terminal.span.end <= d.span.end)
        .collect();
    ensure!(
        enclosing.len() == 1 + usize::from(terminal.nested),
        "{id}: {} definitions enclose the terminal",
        enclosing.len()
    );
    let nearest = enclosing
        .iter()
        .min_by_key(|d| d.span.len())
        .map(|d| &d.key);
    ensure!(
        nearest == Some(expected),
        "{id}: the nearest enclosing definition is not the terminal owner"
    );
    // The bound owner contains the entry: the entry declaration is searched
    // only inside the owner's extent, and the definition span is that extent.
    Ok(())
}

/// Every call of the entry, pinned and derived from the source, equals the
/// indexed calls of that entry: no missing, extra or reordered site.
fn check_calls(lang: &Lang, b: &Binding, src: &str, ix: &SyntaxIndex, bound: &Bound<'_>) -> Check {
    let id = &b.id;
    let entry = &bound.entry;
    let actual: Vec<_> = ix
        .calls
        .iter()
        .filter(|c| entry.start <= c.span.start && c.span.end <= entry.end)
        .collect();
    ensure!(
        actual.len() == bound.calls.len(),
        "{id}: {} indexed calls in the entry, {} pinned",
        actual.len(),
        bound.calls.len()
    );
    let mut sorted = actual.clone();
    sorted.sort_by_key(|c| (c.location.offset, c.span.start));
    for (c, d) in sorted.iter().zip(&bound.calls) {
        let owner = if d.nested {
            bound.block
        } else {
            Some(bound.def)
        };
        ensure!(
            c.span == d.span
                && c.location.offset == d.location
                && (c.location.line, c.location.column) == coords(src, d.location)
                && c.name == d.name
                && c.qualifier == d.qualifier
                && c.key.callee_hint() == d.hint
                && c.key.ordinal() == d.ordinal
                && Some(c.key.function()) == owner,
            "{id}: indexed {:?} {:?} q {:?} #{} of {} at {:?} expected {d:?}",
            c.key.callee_hint(),
            c.name,
            c.qualifier,
            c.key.ordinal(),
            c.key.function().qualified_symbol(),
            c.span
        );
    }
    let terminal = bound
        .calls
        .iter()
        .find(|c| c.role == Role::Terminal)
        .ok_or_else(|| format!("{id}: no terminal"))?;
    let checker = b
        .guard_symbol
        .rsplit(['.', ':', '/', '#', '\\'])
        .next()
        .unwrap_or_default();
    let guards: Vec<_> = bound
        .calls
        .iter()
        .filter(|c| matches!(c.role, Role::Guard | Role::Dynamic))
        .collect();
    ensure!(!guards.is_empty(), "{id}: no checker-like call");
    for g in &guards {
        ensure!(
            g.callee == b.guard_call,
            "{id}: checker-like call {:?} is not guard_call {:?}",
            g.callee,
            b.guard_call
        );
        ensure!(
            g.span.end <= terminal.span.start,
            "{id}: checker-like call {:?} does not precede the terminal",
            g.callee
        );
        let dispatch = g
            .name
            .as_deref()
            .is_some_and(|n| lang.dispatchers.contains(&n));
        match g.role {
            Role::Guard => {
                ensure!(
                    g.name.is_some(),
                    "{id}: static checker-like call without a name"
                );
                ensure!(
                    !dispatch,
                    "{id}: {:?} names a reflective dispatcher",
                    g.callee
                );
            }
            _ => {
                ensure!(
                    g.name.as_deref() != Some(checker),
                    "{id}: dynamic call named as the checker {checker}"
                );
                ensure!(
                    g.name.is_none() || dispatch,
                    "{id}: dynamic call {:?} has a static name",
                    g.callee
                );
            }
        }
    }
    // Other calls precede the terminal, are its arguments, or carry the do
    // block that contains it.
    for c in &bound.calls {
        let t = &terminal.span;
        ensure!(
            c.role == Role::Terminal
                || c.span.end <= t.start
                || (t.start < c.span.start && c.span.end < t.end)
                || (terminal.nested
                    && c.block
                        .as_ref()
                        .is_some_and(|r| r.start < t.start && t.end <= r.end)),
            "{id}: {:?} follows the terminal",
            c.callee
        );
    }
    let loaders: Vec<_> = bound
        .calls
        .iter()
        .filter(|c| c.role == Role::Loader)
        .collect();
    match &b.loader_symbol {
        Some(symbol) => {
            let name = symbol
                .rsplit(['.', ':', '#', '\\'])
                .next()
                .unwrap_or_default();
            ensure!(
                !loaders.is_empty() && loaders.iter().all(|l| l.name.as_deref() == Some(name)),
                "{id}: loader calls {loaders:?} for {symbol}"
            );
        }
        None => ensure!(
            loaders.is_empty(),
            "{id}: loader call without a loader binding"
        ),
    }
    Ok(())
}

/// All checks for one binding against one indexed file.
fn check_case(
    lang: &Lang,
    b: &Binding,
    pins: &[Pin],
    src: &str,
    ix: &SyntaxIndex,
) -> Check<SiteKey> {
    let bound = check_site(lang, b, pins, src, ix)?;
    check_owner(lang, b, ix, &bound)?;
    check_calls(lang, b, src, ix, &bound)?;
    Ok(bound.key)
}

struct Corpus {
    lang: &'static Lang,
    bindings: Vec<Binding>,
    path: String,
    source: String,
    index: SyntaxIndex,
}

fn load() -> Vec<Corpus> {
    let ids = scenario_ids();
    assert_eq!(ids.len(), 20);
    langs()
        .into_iter()
        .map(|lang| {
            let bindings = bindings(lang);
            let bound: Vec<_> = bindings.iter().map(|b| b.id.clone()).collect();
            assert_eq!(bound, ids, "{}: bound ids", lang.grammar);
            let pinned: Vec<_> = lang.expects.iter().map(|e| e.id.to_owned()).collect();
            assert_eq!(pinned, ids, "{}: pinned ids", lang.grammar);
            let sources: BTreeSet<_> = bindings.iter().map(|b| b.source.clone()).collect();
            assert_eq!(sources.len(), 1, "{}", lang.grammar);
            let path = corpus_path(lang, &bindings[0]);
            assert_eq!(grammar_of(&path), Ok(lang.dispatch), "{path}");
            let source = read_source(&path);
            let index = index_at(&path, &source).unwrap();
            Corpus {
                lang,
                bindings,
                path,
                source,
                index,
            }
        })
        .collect()
}

fn pins<'l>(lang: &'l Lang, b: &Binding) -> &'l [Pin] {
    expect_for(lang, &b.id).unwrap().pins
}

// ------------------------------------------------------------------- tests

/// Exact calls outside every entry, by name: Ruby's `include Auth` is owned
/// by the module key. Imports, the TSX type alias and the JSX element add
/// none.
fn outside_calls(lang: &Lang) -> &'static [&'static str] {
    match lang.grammar {
        "ruby" => &["include"],
        _ => &[],
    }
}

#[test]
fn corpus_bound_sites() {
    let mut keys = BTreeSet::new();
    for c in load() {
        let mut mine = BTreeSet::new();
        for b in &c.bindings {
            let bound = check_site(c.lang, b, pins(c.lang, b), &c.source, &c.index).unwrap();
            mine.insert(bound.key.clone());
            keys.insert(bound.key);
        }
        eprintln!("{}: terminal site keys {}", c.lang.grammar, mine.len());
        assert_eq!(mine.len(), 20, "{}", c.lang.grammar);
    }
    assert_eq!(keys.len(), 100);
}

#[test]
fn corpus_owner_chains() {
    for c in load() {
        let g = c.lang.grammar;
        let mut nested = 0;
        for b in &c.bindings {
            let bound = check_site(c.lang, b, pins(c.lang, b), &c.source, &c.index).unwrap();
            check_owner(c.lang, b, &c.index, &bound).unwrap();
            let symbol = bound.key.function().qualified_symbol();
            if symbol.contains("::") {
                // Only a Ruby `do` block owns a terminal, one level deep.
                assert_eq!(symbol, format!("{}::<anon>", b.entry), "{g} {}", b.id);
                nested += 1;
            }
            assert_eq!(
                b.owner.is_some(),
                c.lang.owner != Owner::File,
                "{g} {}",
                b.id
            );
        }
        let expected_nested = if g == "ruby" { 2 } else { 0 };
        eprintln!("{g}: terminals owned by a nested block {nested}");
        assert_eq!(nested, expected_nested, "{g}");
        let entries: BTreeSet<_> = c.bindings.iter().map(|b| &b.entry).collect();
        assert_eq!(entries.len(), 20, "{g}");
        assert_eq!(c.index.definitions.len(), 20 + expected_nested, "{g}");
        // The module key is a fixed placeholder and never a binding's owner.
        assert_eq!(c.index.module.qualified_symbol(), "<module>", "{g}");
        assert_eq!(c.index.module.repo_path().as_str(), c.path, "{g}");
        // Calls outside every entry are exactly the expected module-level ones.
        let extents: Vec<_> = c
            .bindings
            .iter()
            .map(|b| {
                let owner = owner_extent(c.lang, &c.source, b.owner.as_deref()).unwrap();
                entry_extent(c.lang, &c.source, &b.entry, owner).unwrap().1
            })
            .collect();
        let outside: Vec<_> = c
            .index
            .calls
            .iter()
            .filter(|k| {
                !extents
                    .iter()
                    .any(|e| e.start <= k.span.start && k.span.end <= e.end)
            })
            .collect();
        let names: Vec<_> = outside
            .iter()
            .map(|k| k.name.as_deref().unwrap_or(""))
            .collect();
        assert_eq!(names, outside_calls(c.lang), "{g}");
        assert!(
            outside.iter().all(|k| k.key.function() == &c.index.module),
            "{g}"
        );
        assert!(
            c.index
                .calls
                .iter()
                .filter(|k| k.key.function() == &c.index.module)
                .count()
                == outside.len(),
            "{g}"
        );
    }
}

#[test]
fn corpus_guard_calls() {
    for c in load() {
        let g = c.lang.grammar;
        let (mut guards, mut arms, mut dynamic, mut loaders, mut other) = (0, 0, 0, 0, 0);
        for b in &c.bindings {
            let p = pins(c.lang, b);
            let bound = check_site(c.lang, b, p, &c.source, &c.index).unwrap();
            check_calls(c.lang, b, &c.source, &c.index, &bound).unwrap();
            for d in &bound.calls {
                match d.role {
                    Role::Guard => guards += 1,
                    Role::Dynamic => dynamic += 1,
                    Role::Loader => loaders += 1,
                    Role::Other => other += 1,
                    Role::Terminal => {}
                }
            }
            arms += p
                .iter()
                .filter(|x| x.role == Role::Guard && x.within.is_some())
                .count();
        }
        eprintln!(
            "{g}: checker-like {guards} in arms or blocks {arms} dynamic {dynamic} loader {loaders} other {other}"
        );
        // PHP calls its shadowing local as a variable function: dynamic.
        // Ruby adds two `each` calls and three `id` calls without parentheses.
        let expected = match g {
            "php" => (20, 7, 2, 3, 1),
            "ruby" => (21, 7, 1, 3, 6),
            _ => (21, 7, 1, 3, 1),
        };
        assert_eq!((guards, arms, dynamic, loaders, other), expected, "{g}");
    }
}

#[test]
fn corpus_batch_equivalence() {
    let corpora = load();
    let broken_path = RepoPath::new("scratch/broken.py").unwrap();
    let broken = b"def broken(x:\n    publish(x)\n".as_slice();
    let paths: Vec<_> = corpora
        .iter()
        .map(|c| RepoPath::new(&c.path).unwrap())
        .collect();
    let mut files: Vec<(Grammar, &RepoPath, &[u8])> = corpora
        .iter()
        .zip(&paths)
        .map(|(c, p)| (grammar_of(&c.path).unwrap(), p, c.source.as_bytes()))
        .collect();
    files.push((
        grammar_of(broken_path.as_str()).unwrap(),
        &broken_path,
        broken,
    ));
    let single: Vec<_> = files.iter().map(|&(g, p, s)| index(g, p, s)).collect();
    let n = files.len();
    assert_eq!(n, 6);
    for shift in 0..n {
        for reverse in [false, true] {
            let mut order: Vec<usize> = (0..n).map(|i| (i + shift) % n).collect();
            if reverse {
                order.reverse();
            }
            let batch: Vec<_> = order.iter().map(|&i| files[i]).collect();
            let out = index_batch(&batch);
            assert_eq!(out.len(), n);
            for (k, &i) in order.iter().enumerate() {
                assert_eq!(
                    out[k], single[i],
                    "shift {shift} reverse {reverse} file {i}"
                );
            }
        }
    }
    let Ok(bad) = &single[n - 1] else {
        panic!("malformed neighbor {:?}", single[n - 1]);
    };
    assert!(!bad.complete && !bad.diagnostics.is_empty());
    for (c, s) in corpora.iter().zip(&single) {
        assert_eq!(s.as_ref().unwrap(), &c.index, "{}", c.lang.grammar);
        for b in &c.bindings {
            check_case(c.lang, b, pins(c.lang, b), &c.source, s.as_ref().unwrap()).unwrap();
        }
    }
}

/// Append `text` to the end of a line.
fn append_to_line(src: &str, line: usize, text: &str) -> String {
    let end = line_text(src, line).unwrap().end;
    let mut out = src.to_owned();
    out.insert_str(end, text);
    out
}

/// Replace each `(from, to)` exactly once inside one entry (or the whole file
/// for an empty entry name) without adding or removing a line, and reindex
/// under the same path. Completeness and the index outcome are checked by
/// the caller (see `rejecting`).
fn edit(
    c: &Corpus,
    entry: &str,
    edits: &[(&str, &str)],
) -> (String, Result<SyntaxIndex, UnknownCause>) {
    let g = c.lang.grammar;
    let mut src = c.source.clone();
    for &(from, to) in edits {
        assert_eq!(
            from.matches('\n').count(),
            to.matches('\n').count(),
            "{g}: {from:?}"
        );
        let r = if entry.is_empty() {
            0..src.len()
        } else {
            let b = c.bindings.iter().find(|b| b.entry == entry).unwrap();
            let owner = owner_extent(c.lang, &src, b.owner.as_deref()).unwrap();
            entry_extent(c.lang, &src, entry, owner).unwrap().1
        };
        let hits: Vec<_> = src[r.clone()].match_indices(from).collect();
        assert_eq!(hits.len(), 1, "{g} {entry}: {from:?}");
        let at = r.start + hits[0].0;
        src.replace_range(at..at + from.len(), to);
    }
    let outcome = index_outcome(&c.path, &src);
    (src, outcome)
}

/// The scanner and block rules on small inputs, per layout.
fn block_extent_rules() {
    let ruby = &corpus_owners_b::ruby::LANG;
    let python = &corpus_owners_b::python::LANG;
    let js = &corpus_owners_b::javascript::LANG;
    let php = &corpus_owners_b::php::LANG;
    // `#` is a comment in Ruby, Python and PHP, not in JavaScript.
    let src = "x # f(\n";
    for lang in [ruby, python, php] {
        assert!(in_trivia(lang, src, 0, 4), "{}", lang.grammar);
    }
    assert!(!in_trivia(js, src, 0, 4));
    // A Python triple-quoted string hides quotes and calls.
    let src = "\"\"\"a \" f( \"\"\" g(\n";
    assert!(in_trivia(python, src, 0, 7));
    assert!(!in_trivia(python, src, 0, 14));
    assert_eq!(tokens(python, src, 0..src.len(), "f("), Vec::<usize>::new());
    // Indentation suites end at the first line indented no deeper.
    let src = "def f():\n    if a:\n        g()\n\n        # c\n    else:\n        h()\n    k()\n";
    let entry = 0..src.len();
    let head = block(python, src, entry.clone(), Block::Head("if a:")).unwrap();
    assert_eq!(src[head].trim(), "g()\n\n        # c");
    let other = block(python, src, entry.clone(), Block::Else("if a:")).unwrap();
    assert_eq!(src[other].trim(), "h()");
    let err = block(python, src, entry.clone(), Block::Head("if b:")).unwrap_err();
    assert!(err.contains("0 active headers"), "{err}");
    let src = "def f():\n    if a: g()\n    k()\n";
    let err = block(python, src, 0..src.len(), Block::Head("if a:")).unwrap_err();
    assert!(err.contains("does not open an indented suite"), "{err}");
    let src = "def f\n  if a\n  end\nend\n";
    let err = block(ruby, src, 0..src.len(), Block::Head("if a")).unwrap_err();
    assert!(err.contains("empty suite"), "{err}");
    let src = "def f\n  if a\n    g\n  elsif b\n    h\n  end\nend\n";
    let err = block(ruby, src, 0..src.len(), Block::Else("if a")).unwrap_err();
    assert!(err.contains("has no else"), "{err}");
    let err = block(ruby, src, 0..12, Block::Head("if a")).unwrap_err();
    assert!(err.contains("leaves the entry"), "{err}");
    // Brace blocks skip braces in literals and comments.
    let src = "function f() { if (a) { g('}'); /* } */ } else { h(); } }";
    let r = block(js, src, 0..src.len(), Block::Head("if (a)")).unwrap();
    assert_eq!(&src[r], "{ g('}'); /* } */ }");
    let r = block(js, src, 0..src.len(), Block::Else("if (a)")).unwrap();
    assert_eq!(&src[r], "{ h(); }");
}

#[test]
fn corpus_rejects_drift() {
    block_extent_rules();
    rejecting_rules();
    let mut total = 0;
    for c in load() {
        let lang = c.lang;
        let g = lang.grammar;
        let mut killed = 0;
        let mut reject = |what: &str, result: Check<SiteKey>, reason: &str| {
            let err = result.expect_err(&format!("{g}: {what} accepted"));
            assert!(err.contains(reason), "{g}: {what}: {err}");
            eprintln!("{g}: {what} rejected: {err}");
            killed += 1;
        };
        let by = |id: &str| c.bindings.iter().find(|b| b.id == id).unwrap().clone();
        let run =
            |b: &Binding, p: &[Pin], src: &str, ix: &SyntaxIndex| check_case(lang, b, p, src, ix);
        let (straight, both, one, sql, loader_other) = (
            by("straight"),
            by("both_arms"),
            by("one_arm"),
            by("sql_key"),
            by("loader_other"),
        );
        // Clean controls.
        for b in &c.bindings {
            run(b, pins(lang, b), &c.source, &c.index).unwrap();
        }

        // Swapped entries.
        let mut m = straight.clone();
        m.entry.clone_from(&both.entry);
        reject(
            "swapped entry",
            run(&m, pins(lang, &straight), &c.source, &c.index),
            "outside",
        );
        // Terminal position of a different entry.
        let mut m = straight.clone();
        (m.line, m.column, m.call_column) = (both.line, both.column, both.call_column);
        reject(
            "terminal of another entry",
            run(&m, pins(lang, &straight), &c.source, &c.index),
            "outside entry",
        );
        // Call start on the name of a qualified call, or past an unqualified one.
        let mut m = sql.clone();
        m.call_column = m.column;
        m.site = format!("{}(", m.sink);
        reject(
            "call start on the name",
            run(&m, pins(lang, &sql), &c.source, &c.index),
            "pinned terminal",
        );
        let mut m = straight.clone();
        m.call_column += 1;
        reject(
            "call start shifted",
            run(&m, pins(lang, &straight), &c.source, &c.index),
            "site",
        );
        // Case drift in the sink, the entry and the checker spelling.
        let flip = |s: &str| {
            let mut out: Vec<char> = s.chars().collect();
            let k = out.iter().position(|ch| ch.is_alphabetic()).unwrap();
            out[k] = if out[k].is_uppercase() {
                out[k].to_ascii_lowercase()
            } else {
                out[k].to_ascii_uppercase()
            };
            out.into_iter().collect::<String>()
        };
        let mut m = straight.clone();
        m.sink = flip(&m.sink);
        reject(
            "sink case drift",
            run(&m, pins(lang, &straight), &c.source, &c.index),
            "call token",
        );
        let mut m = straight.clone();
        m.entry = flip(&m.entry);
        reject(
            "entry case drift",
            run(&m, pins(lang, &straight), &c.source, &c.index),
            "declarations",
        );
        let mut m = straight.clone();
        m.guard_call = flip(&m.guard_call);
        reject(
            "guard case drift",
            run(&m, pins(lang, &straight), &c.source, &c.index),
            "guard_call",
        );
        // A byte offset in the whitespace before the call.
        let mut m = straight.clone();
        let at = offset_of(&c.source, m.line, m.call_column).unwrap();
        assert_eq!(c.source.as_bytes()[at - 1], b' ', "{g}");
        (m.column, m.call_column) = (m.call_column - 1, m.call_column - 1);
        reject(
            "offset in whitespace",
            run(&m, pins(lang, &straight), &c.source, &c.index),
            "call token",
        );
        // A dropped branch-local checker or loader origin.
        let drop = |p: &[Pin], k: usize| -> Vec<Pin> {
            p.iter()
                .enumerate()
                .filter(|(i, _)| *i != k)
                .map(|(_, x)| *x)
                .collect()
        };
        let p = pins(lang, &both);
        let k = p.iter().rposition(|x| x.role == Role::Guard).unwrap();
        reject(
            "dropped arm checker",
            run(&both, &drop(p, k), &c.source, &c.index),
            "pinned",
        );
        let p = pins(lang, &loader_other);
        let k = p.iter().position(|x| x.role == Role::Loader).unwrap();
        reject(
            "dropped loader",
            run(&loader_other, &drop(p, k), &c.source, &c.index),
            "pinned",
        );
        // A checker pinned in the wrong arm.
        let p = pins(lang, &both);
        let mut swapped: Vec<_> = p.to_vec();
        let arms: Vec<_> = (0..p.len()).filter(|&i| p[i].within.is_some()).collect();
        (swapped[arms[0]].within, swapped[arms[1]].within) = (p[arms[1]].within, p[arms[0]].within);
        reject(
            "checker in the other arm",
            run(&both, &swapped, &c.source, &c.index),
            "outside",
        );

        // Source edits on the guard line keep every bound line and column.
        let guard_line = pins(lang, &straight)
            .iter()
            .find(|x| x.role == Role::Guard)
            .unwrap()
            .line;
        let (marker, call) = lang.comment_terminal;
        let comment = append_to_line(&c.source, guard_line, &format!("{marker}{call}"));
        let ix = index_at(&c.path, &comment).unwrap();
        assert_eq!(
            ix.calls.len(),
            c.index.calls.len(),
            "{g}: a comment lookalike was indexed"
        );
        run(&straight, pins(lang, &straight), &comment, &ix).unwrap();
        let mut m = straight.clone();
        m.line = guard_line;
        let text = line_text(&comment, guard_line).unwrap();
        let start = text.start + comment[text.clone()].rfind(call).unwrap();
        m.call_column = start - text.start + 1;
        m.column = m.call_column + call.find(&format!("{}(", m.sink)).unwrap();
        m.site = call[..=call.find('(').unwrap()].to_owned();
        reject(
            "terminal in a comment",
            run(&m, pins(lang, &straight), &comment, &ix),
            "comment",
        );
        let extra = append_to_line(&c.source, guard_line, lang.extra_terminal);
        let ix = index_at(&c.path, &extra).unwrap();
        assert!(ix.complete, "{g}: extra terminal does not parse");
        reject(
            "extra terminal",
            run(&straight, pins(lang, &straight), &extra, &ix),
            "terminals in the entry",
        );
        // A header lookalike in a comment anchors nothing: still accepted.
        let head = pins(lang, &one)
            .iter()
            .find_map(|x| match x.within {
                Some(Block::Head(h) | Block::Modifier(h)) => Some(h),
                _ => None,
            })
            .unwrap();
        let line = pins(lang, &one).last().unwrap().line;
        let lookalike = append_to_line(&c.source, line, &format!("{marker}{head}"));
        let ix = index_at(&c.path, &lookalike).unwrap();
        assert_eq!(
            run(&one, pins(lang, &one), &lookalike, &ix),
            run(&one, pins(lang, &one), &c.source, &c.index),
            "{g}: header lookalike in a comment"
        );

        // The same bytes under a distinct valid path prefix.
        let elsewhere = format!("x/{}", c.path);
        let ix = index_at(&elsewhere, &c.source).unwrap();
        assert_eq!(ix.calls.len(), c.index.calls.len(), "{g}");
        reject(
            "distinct path prefix",
            run(&straight, pins(lang, &straight), &c.source, &ix),
            "terminal key on",
        );

        // A real checker pinned as dynamic must not carry the checker's name.
        let as_role = |p: &[Pin], from: Role, to: Role| -> Vec<Pin> {
            p.iter()
                .map(|x| {
                    if x.role == from {
                        Pin { role: to, ..*x }
                    } else {
                        *x
                    }
                })
                .collect()
        };
        reject(
            "checker pinned as dynamic",
            run(
                &straight,
                &as_role(pins(lang, &straight), Role::Guard, Role::Dynamic),
                &c.source,
                &c.index,
            ),
            "named as the checker",
        );

        // Index-side drift on the same bytes: one indexed fact changed in memory.
        let at = |b: &Binding| offset_of(&c.source, b.line, b.column).unwrap();
        let slot = |ix: &SyntaxIndex, b: &Binding| {
            ix.calls
                .iter()
                .position(|x| x.location.offset == at(b))
                .unwrap()
        };
        let k = slot(&c.index, &straight);
        let mut ix = c.index.clone();
        ix.calls[k].span.end -= 1;
        reject(
            "indexed extent",
            run(&straight, pins(lang, &straight), &c.source, &ix),
            "indexed terminal span",
        );
        let mut ix = c.index.clone();
        ix.calls[k].qualifier = match ix.calls[k].qualifier {
            Some(_) => None,
            None => Some("x".to_owned()),
        };
        reject(
            "indexed qualifier",
            run(&straight, pins(lang, &straight), &c.source, &ix),
            "indexed qualifier",
        );
        let mut ix = c.index.clone();
        ix.calls[k].name = Some(flip(&straight.sink));
        reject(
            "indexed name",
            run(&straight, pins(lang, &straight), &c.source, &ix),
            "indexed terminal name",
        );
        let mut ix = c.index.clone();
        let elsewhere = ix
            .definitions
            .iter()
            .find(|d| d.key.qualified_symbol() == both.entry)
            .unwrap()
            .key
            .clone();
        let old = ix.calls[k].key.clone();
        ix.calls[k].key = SiteKey::new(
            elsewhere.clone(),
            old.kind(),
            old.callee_hint(),
            old.ordinal(),
        );
        reject(
            "indexed owner",
            run(&straight, pins(lang, &straight), &c.source, &ix),
            "terminal owner",
        );
        let mut ix = c.index.clone();
        let k = slot(&ix, &sql);
        ix.calls[k].location.offset = ix.calls[k].span.start;
        reject(
            "indexed name location",
            run(&sql, pins(lang, &sql), &c.source, &ix),
            "indexed calls at the terminal",
        );
        let mut ix = c.index.clone();
        let loads: Vec<_> = (0..ix.calls.len())
            .filter(|&i| {
                ix.calls[i].key.function().qualified_symbol() == loader_other.entry
                    && pins(lang, &loader_other).iter().any(|p| {
                        p.role == Role::Loader
                            && ix.calls[i].name.as_deref() == spelling(lang, p.callee).0.as_deref()
                    })
            })
            .collect();
        assert_eq!(loads.len(), 2, "{g}");
        let (a, b) = (
            ix.calls[loads[0]].key.clone(),
            ix.calls[loads[1]].key.clone(),
        );
        ix.calls[loads[0]].key =
            SiteKey::new(a.function().clone(), a.kind(), a.callee_hint(), b.ordinal());
        ix.calls[loads[1]].key =
            SiteKey::new(b.function().clone(), b.kind(), b.callee_hint(), a.ordinal());
        reject(
            "indexed ordinals swapped",
            run(&loader_other, pins(lang, &loader_other), &c.source, &ix),
            "indexed",
        );

        // Site spelling drift ahead of an unchanged name and call start.
        let mut m = sql.clone();
        m.site = flip(&m.site);
        reject(
            "site spelling drift",
            run(&m, pins(lang, &sql), &c.source, &c.index),
            "site",
        );
        // A callee pinned without its receiver is not a call token.
        let p: Vec<_> = pins(lang, &sql)
            .iter()
            .map(|x| {
                if x.role == Role::Terminal {
                    Pin {
                        callee: x.callee.rsplit(['.', ':', '>']).next().unwrap(),
                        ..*x
                    }
                } else {
                    *x
                }
            })
            .collect();
        reject(
            "callee without its receiver",
            run(&sql, &p, &c.source, &c.index),
            "occurrences",
        );
        // An owner that is not the entry's container.
        let mut m = straight.clone();
        let reason = match &m.owner {
            Some(o) => {
                m.owner = Some(flip(o));
                "declarations"
            }
            None => {
                m.owner = Some("Elsewhere".to_owned());
                "unexpected owner"
            }
        };
        reject(
            "other owner",
            run(&m, pins(lang, &straight), &c.source, &c.index),
            reason,
        );
        // Indexed facts of the checker call, not the terminal.
        let checker = spelling(
            lang,
            pins(lang, &straight)
                .iter()
                .find(|x| x.role == Role::Guard)
                .unwrap()
                .callee,
        )
        .0;
        let gk = c
            .index
            .calls
            .iter()
            .position(|x| {
                x.key.function().qualified_symbol() == straight.entry && x.name == checker
            })
            .unwrap();
        let checker_drift: [(&str, IndexDrift); 7] = [
            ("indexed checker extent", |x, _| x.span.end -= 1),
            ("indexed checker qualifier", |x, _| {
                x.qualifier = match x.qualifier {
                    Some(_) => None,
                    None => Some("x".to_owned()),
                };
            }),
            ("indexed checker owner", |x, other| {
                x.key = SiteKey::new(
                    other.clone(),
                    x.key.kind(),
                    x.key.callee_hint(),
                    x.key.ordinal(),
                );
            }),
            ("indexed checker location", |x, _| x.location.offset += 1),
            ("indexed checker coordinates", |x, _| x.location.column += 1),
            ("indexed checker name", |x, _| {
                x.name = x.name.as_deref().map(|n| format!("{n}x"));
            }),
            ("indexed checker hint", |x, _| {
                x.key = SiteKey::new(
                    x.key.function().clone(),
                    x.key.kind(),
                    format!("{}x", x.key.callee_hint()),
                    x.key.ordinal(),
                );
            }),
        ];
        for (what, change) in checker_drift {
            let mut ix = c.index.clone();
            change(&mut ix.calls[gk], &elsewhere);
            reject(
                what,
                run(&straight, pins(lang, &straight), &c.source, &ix),
                ": indexed \"",
            );
        }
        // A loader call kept without its loader binding.
        let mut m = loader_other.clone();
        m.loader_symbol = None;
        reject(
            "loader without binding",
            run(&m, pins(lang, &loader_other), &c.source, &c.index),
            "loader call",
        );
        let mut m = loader_other.clone();
        m.loader_symbol = m.loader_symbol.map(|l| format!("{l}s"));
        reject(
            "other loader symbol",
            run(&m, pins(lang, &loader_other), &c.source, &c.index),
            "loader calls",
        );
        // Indexed terminal coordinates, definition extent, an extra enclosing
        // definition and an incomplete index.
        let k = slot(&c.index, &straight);
        let mut ix = c.index.clone();
        ix.calls[k].location.column += 1;
        reject(
            "indexed coordinates",
            run(&straight, pins(lang, &straight), &c.source, &ix),
            "indexed terminal at",
        );
        let mut ix = c.index.clone();
        let d = ix
            .definitions
            .iter()
            .position(|d| d.key.qualified_symbol() == straight.entry)
            .unwrap();
        ix.definitions[d].span.start += 1;
        reject(
            "indexed definition extent",
            run(&straight, pins(lang, &straight), &c.source, &ix),
            "declared extent",
        );
        let mut ix = c.index.clone();
        let mut outer = ix.definitions.last().unwrap().clone();
        outer.span = 0..c.source.len();
        ix.definitions.push(outer);
        reject(
            "extra enclosing definition",
            run(&straight, pins(lang, &straight), &c.source, &ix),
            "enclose",
        );
        let mut ix = c.index.clone();
        ix.complete = false;
        reject(
            "incomplete index",
            run(&straight, pins(lang, &straight), &c.source, &ix),
            "incomplete",
        );
        // The else arm rewritten as another conditional on the same line.
        let (from, to, reason) = match lang.layout {
            Layout::Braces => ("} else {", "} else if (1) {", "opening brace"),
            Layout::Indent { colon: true } => ("else:", "elif 1:", "has no else"),
            Layout::Indent { colon: false } => ("else", "elsif 1", "has no else"),
        };
        let (src, ix) = edit(&c, &both.entry, &[(from, to)]);
        // The edit is valid in every grammar, so a ParseError never counts.
        match rejecting(lang, "else arm rewritten", false, ix).unwrap() {
            Ok(ix) => {
                assert!(ix.complete, "{g}: rewritten else does not parse");
                reject(
                    "else arm rewritten",
                    run(&both, pins(lang, &both), &src, &ix),
                    reason,
                );
            }
            Err(cause) => unreachable!("{g}: else arm rewritten: {cause}"),
        }

        // A checker-like call inside the terminal's arguments does not precede it.
        let inner = pins(lang, &sql)
            .iter()
            .position(|x| x.role == Role::Other && x.line == sql.line);
        if let Some(i) = inner {
            let mut m = sql.clone();
            m.guard_call = pins(lang, &sql)[i].callee.to_owned();
            let p: Vec<_> = pins(lang, &sql)
                .iter()
                .enumerate()
                .map(|(j, x)| match (j == i, x.role) {
                    (true, _) => Pin {
                        role: Role::Guard,
                        ..*x
                    },
                    (false, Role::Guard) => Pin {
                        role: Role::Other,
                        ..*x
                    },
                    _ => *x,
                })
                .collect();
            reject(
                "checker inside the terminal",
                run(&m, &p, &c.source, &c.index),
                "does not precede",
            );
        }

        // Grammar-specific forms.
        let specific = match g {
            "javascript" | "tsx" => {
                // TSX bytes need the TSX grammar: as TypeScript the JSX
                // element does not parse, and the case is not accepted.
                let as_ts = c.path.replace(".tsx", ".ts").replace(".js", ".ts");
                let ix = index_at(&as_ts, &c.source).unwrap();
                if g == "tsx" {
                    assert!(c.source.contains("<p className=\"draft-banner\">Draft</p>"));
                    reject(
                        "tsx bytes as typescript",
                        run(&straight, pins(lang, &straight), &c.source, &ix),
                        "incomplete",
                    );
                } else {
                    assert!(ix.complete, "{g}: plain JavaScript parses as TypeScript");
                    reject(
                        "javascript bytes on a typescript path",
                        run(&straight, pins(lang, &straight), &c.source, &ix),
                        "terminal key on",
                    );
                }
                1
            }
            "php" => {
                assert!(c.source.starts_with("<?php\n"), "{g}: leading tag");
                // Text before the leading tag, and no leading tag at all.
                let (src, ix) = edit(&c, "", &[("<?php", "x<?php")]);
                let ix = rejecting(lang, "text before the leading tag", false, ix)
                    .unwrap()
                    .unwrap();
                reject(
                    "text before the leading tag",
                    run(&straight, pins(lang, &straight), &src, &ix),
                    "incomplete",
                );
                let (src, ix) = edit(&c, "", &[("<?php", "     ")]);
                let ix = rejecting(lang, "no leading tag", false, ix)
                    .unwrap()
                    .unwrap();
                reject(
                    "no leading tag",
                    run(&straight, pins(lang, &straight), &src, &ix),
                    "incomplete",
                );
                // The variable function is dynamic, never a named checker.
                let shadowed = by("shadowed_check");
                reject(
                    "variable function pinned as a checker",
                    run(
                        &shadowed,
                        &as_role(pins(lang, &shadowed), Role::Dynamic, Role::Guard),
                        &c.source,
                        &c.index,
                    ),
                    "without a name",
                );
                // A namespace prefix and a missing owner.
                let mut m = straight.clone();
                m.owner = Some("Docflow".to_owned());
                reject(
                    "namespace prefix as owner",
                    run(&m, pins(lang, &straight), &c.source, &c.index),
                    "declarations of owner",
                );
                let mut m = straight.clone();
                m.owner = None;
                reject(
                    "missing owner",
                    run(&m, pins(lang, &straight), &c.source, &c.index),
                    "no owner",
                );
                5
            }
            "ruby" => {
                let stable = by("stable_loop");
                let p = pins(lang, &stable);
                // The nested terminal pinned as owned by the entry.
                let unnested: Vec<_> = p
                    .iter()
                    .map(|x| Pin {
                        nested: false,
                        ..*x
                    })
                    .collect();
                reject(
                    "nested terminal pinned unnested",
                    run(&stable, &unnested, &c.source, &c.index),
                    "inside the do block",
                );
                // The index giving the block's terminal to the entry.
                let k = slot(&c.index, &stable);
                let mut ix = c.index.clone();
                let entry_key = ix
                    .definitions
                    .iter()
                    .find(|d| d.key.qualified_symbol() == stable.entry)
                    .unwrap()
                    .key
                    .clone();
                let old = ix.calls[k].key.clone();
                ix.calls[k].key =
                    SiteKey::new(entry_key, old.kind(), old.callee_hint(), old.ordinal());
                reject(
                    "block terminal owned by the entry",
                    run(&stable, p, &c.source, &ix),
                    "terminal owner",
                );
                // The do block missing from the index.
                let mut ix = c.index.clone();
                ix.definitions
                    .retain(|d| d.key.qualified_symbol() != format!("{}::<anon>", stable.entry));
                reject(
                    "do block not indexed",
                    run(&stable, p, &c.source, &ix),
                    "nested definitions",
                );
                // An unnested terminal pinned as nested.
                let nested: Vec<_> = pins(lang, &straight)
                    .iter()
                    .map(|x| Pin { nested: true, ..*x })
                    .collect();
                reject(
                    "unnested terminal pinned nested",
                    run(&straight, &nested, &c.source, &c.index),
                    "outside the do block",
                );
                // The modifier changed on the same line.
                let (src, ix) = edit(&c, &one.entry, &[(" if urgent", " unless urgent")]);
                let ix = rejecting(lang, "modifier changed", false, ix)
                    .unwrap()
                    .unwrap();
                assert!(ix.complete, "{g}");
                reject(
                    "modifier changed",
                    run(&one, pins(lang, &one), &src, &ix),
                    "not under the modifier",
                );
                // public_send stays dynamic.
                let dynamic = by("dynamic_call");
                reject(
                    "public_send pinned as a checker",
                    run(
                        &dynamic,
                        &as_role(pins(lang, &dynamic), Role::Dynamic, Role::Guard),
                        &c.source,
                        &c.index,
                    ),
                    "reflective dispatcher",
                );
                // A call without parentheses left unpinned.
                let p = pins(lang, &sql);
                let k = p.iter().position(|x| x.shape == Shape::Bare).unwrap();
                reject(
                    "bare call unpinned",
                    run(&sql, &drop(p, k), &c.source, &c.index),
                    "indexed calls in the entry",
                );
                // The outer module, a reversed chain and a missing owner.
                for (owner, reason) in [
                    (Some("Docflow"), "contains another module"),
                    (Some("PublishingCases::Docflow"), "declarations of owner"),
                    (None, "no owner"),
                ] {
                    let mut m = straight.clone();
                    m.owner = owner.map(str::to_owned);
                    reject(
                        &format!("owner {owner:?}"),
                        run(&m, pins(lang, &straight), &c.source, &c.index),
                        reason,
                    );
                }
                10
            }
            "python" => {
                // The terminal dedented out of its function: owned by the
                // module, though textually before the next declaration.
                let (src, ix) = edit(
                    &c,
                    &straight.entry,
                    &[("    publish(doc)", "publish(doc)    ")],
                );
                // Valid Python, so the index must not refuse it.
                let what = "terminal dedented out of the function";
                match rejecting(lang, what, false, ix).unwrap() {
                    Ok(ix) => {
                        assert!(ix.complete, "{g}");
                        let mut m = straight.clone();
                        (m.column, m.call_column) = (1, 1);
                        reject(
                            what,
                            run(&m, pins(lang, &straight), &src, &ix),
                            "terminal owner",
                        );
                    }
                    Err(cause) => unreachable!("{g}: {what}: {cause}"),
                }
                // The arm's suite moved onto its header line.
                let (src, ix) = edit(
                    &c,
                    &one.entry,
                    &[
                        ("    if urgent:", "    if urgent: pass"),
                        ("        require_publisher", "    require_publisher"),
                    ],
                );
                // Valid Python, so the index must not refuse it.
                let what = "arm suite on the header line";
                match rejecting(lang, what, false, ix).unwrap() {
                    Ok(ix) => {
                        assert!(ix.complete, "{g}");
                        reject(
                            what,
                            run(&one, pins(lang, &one), &src, &ix),
                            "does not open an indented suite",
                        );
                    }
                    Err(cause) => unreachable!("{g}: {what}: {cause}"),
                }
                // A dedented arm body. CPython rejects this layout, but
                // tree-sitter-python recovers from it without an error node,
                // so the index may report it complete (the suite rule rejects
                // it), incomplete, or refuse the file with a ParseError.
                let (src, ix) = edit(
                    &c,
                    &one.entry,
                    &[("        require_publisher", "    require_publisher")],
                );
                // CPython rejects this edit, so only here may a ParseError count.
                match rejecting(lang, "arm dedented", true, ix).unwrap() {
                    Ok(ix) => {
                        let reason = if ix.complete {
                            "has an empty suite"
                        } else {
                            "incomplete"
                        };
                        eprintln!("{g}: dedented arm indexed complete {}", ix.complete);
                        reject(
                            "arm dedented",
                            run(&one, pins(lang, &one), &src, &ix),
                            reason,
                        );
                    }
                    Err(cause) => {
                        eprintln!("{g}: dedented arm refused by the index: {cause}");
                        reject("arm dedented", Err(cause.to_owned()), cause);
                    }
                }
                3
            }
            _ => unreachable!(),
        };

        // Every binding: the next entry's name, the next binding's position,
        // a call start one byte late and a name token one byte early.
        let n = c.bindings.len();
        for (i, b) in c.bindings.iter().enumerate() {
            let next = &c.bindings[(i + 1) % n];
            let p = pins(lang, b);
            let mut m = b.clone();
            m.entry.clone_from(&next.entry);
            reject(
                "swapped entry, every case",
                run(&m, p, &c.source, &c.index),
                "outside",
            );
            let mut m = b.clone();
            (m.line, m.column, m.call_column) = (next.line, next.column, next.call_column);
            m.site.clone_from(&next.site);
            reject(
                "position of the next case",
                run(&m, p, &c.source, &c.index),
                "outside entry",
            );
            let mut m = b.clone();
            m.call_column += 1;
            reject(
                "late call start, every case",
                run(&m, p, &c.source, &c.index),
                "site",
            );
            let mut m = b.clone();
            m.column -= 1;
            reject(
                "early name token, every case",
                run(&m, p, &c.source, &c.index),
                "call token",
            );
        }

        eprintln!("{g}: drift rejected {killed}");
        assert_eq!(
            killed,
            38 + usize::from(inner.is_some()) + specific + 4 * n,
            "{g}"
        );
        total += killed;
    }
    eprintln!("drift rejected in total {total}");
}
