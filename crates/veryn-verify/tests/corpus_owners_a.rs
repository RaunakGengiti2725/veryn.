//! Binding coverage of the cross-language conformance corpus for Go, Java and
//! C#. Every scenario binding is tied to exactly one indexed terminal call at
//! the bound byte location, inside the bound entry, on the exact corpus path.
//! The calls of each entry are pinned by source line and callee spelling in
//! `corpus_owners_a/<grammar>.rs`; names, qualifiers, ordinals, spans and
//! locations are derived from those pins and the source bytes, never from the
//! index, and then compared with the index.
//!
//! This is syntax-only coverage. A guard call observed here is not evidence
//! that a fact holds, and nothing here reads or produces expected outcomes.
//!
//! Syntactic limits, recorded rather than modeled:
//! - The index qualifies callables by function name only. The bound owner
//!   (Go package, Java or C# class) is checked against the source text: one
//!   declaration whose extent contains every entry. The module key is never
//!   used as owner evidence.
//! - Java and C# report a qualifier only for a single identifier receiver; Go
//!   reports a dotted identifier chain. Other receivers have no qualifier.
//! - A callee that is not an identifier or `receiver.identifier` (an index
//!   expression) is dynamic and has no name. Java reflection names the
//!   reflective API method, never the checker, and stays dynamic.
//! - A shadowed checker has the checker's spelling. Syntax cannot tell them
//!   apart, so the call is pinned by spelling only.
//! - Go guards keep their `err != nil` test, pinned as text for later analysis.
//! - Call and brace extents come from a scanner that skips string and
//!   character literals and comments, not from a parser.
//! - A branch, loop or try pin names its block by an active header written
//!   once in the entry; the block is the brace after the header and its
//!   balanced close. An `else` block is the one directly after the block of
//!   its own `if`. A header or brace in a comment or literal anchors nothing.

mod corpus_owners_a {
    pub mod c;
    pub mod cpp;
    pub mod csharp;
    pub mod go;
    pub mod java;
    pub mod kotlin;
    pub mod rust;
    pub mod scala;
    pub mod swift;
}

use std::{collections::BTreeSet, fs, ops::Range, path::PathBuf};
use veryn_core::id::{RepoPath, SemanticKey, SiteKey};
use veryn_lang::universal::{Grammar, SourceKind, SyntaxIndex, classify, index, index_batch};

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

/// A brace block of an entry, found from an active header written exactly
/// once in the entry: outside comments and literals and token-bounded at
/// both ends. The block is the brace that follows the header, after only
/// whitespace and comments, up to its balanced close.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Block {
    /// The block of a header such as `if (x)`, a loop header or `try`.
    Head(&'static str),
    /// The `else` block that directly follows the block of this `if` header.
    Else(&'static str),
}

/// One call in an entry: the line of its start and its callee text as
/// written. `within` is a block of the entry that must contain the whole call.
#[derive(Clone, Copy, Debug)]
pub struct Pin {
    pub line: usize,
    pub callee: &'static str,
    pub role: Role,
    pub within: Option<Block>,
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
}

const fn pin(line: usize, callee: &'static str, role: Role) -> Pin {
    Pin {
        line,
        callee,
        role,
        within: None,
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
    DottedChain,
    Identifier,
}

pub struct Lang {
    pub grammar: &'static str,
    /// Text that starts every entry declaration, immediately before its name.
    pub decl: &'static str,
    /// Text that starts the owner declaration, immediately before its name,
    /// or `None` when entries are top-level functions with no declared owner.
    pub container: Option<&'static str>,
    /// The owner's extent is its brace block; otherwise the rest of the file.
    pub braced_container: bool,
    pub qualifier: Qualifier,
    pub nil_error: bool,
    /// A statement calling the terminal, appended to an opening-brace line.
    pub extra_terminal: &'static str,
    /// The same call inside a line comment.
    pub comment_terminal: &'static str,
    pub expects: &'static [Expect],
}

fn langs() -> [&'static Lang; 9] {
    [
        &corpus_owners_a::go::LANG,
        &corpus_owners_a::java::LANG,
        &corpus_owners_a::csharp::LANG,
        &corpus_owners_a::kotlin::LANG,
        &corpus_owners_a::rust::LANG,
        &corpus_owners_a::swift::LANG,
        &corpus_owners_a::c::LANG,
        &corpus_owners_a::cpp::LANG,
        &corpus_owners_a::scala::LANG,
    ]
}

/// The grammars bound before Kotlin, Rust and Swift. Their aggregate counts
/// are pinned separately at their earlier values.
const FIRST_WAVE: [&str; 3] = ["go", "java", "csharp"];

/// The grammars bound before C, C++ and Scala. Their aggregate counts are
/// pinned separately at their earlier values.
const BEFORE_WAVE_2A: [&str; 6] = ["go", "java", "csharp", "kotlin", "rust", "swift"];

type Check<T = ()> = Result<T, String>;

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
    /// `None` when the file declares no owner.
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
    let number = |c: &toml::Value, k: &str| usize::try_from(c[k].as_integer().unwrap()).unwrap();
    t["case"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| Binding {
            id: text(c, "id"),
            source: text(c, "source"),
            entry: text(c, "entry"),
            owner: c.get("owner").map(|v| v.as_str().unwrap().to_owned()),
            sink: text(c, "sink"),
            line: number(c, "line"),
            column: number(c, "column"),
            call_column: number(c, "call_column"),
            site: text(c, "site"),
            guard_call: text(c, "guard_call"),
            guard_symbol: text(c, "guard_symbol"),
            loader_symbol: c
                .get("loader_symbol")
                .map(|v| v.as_str().unwrap().to_owned()),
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
    let grammar = grammar_of(path)?;
    let p = RepoPath::new(path).map_err(|e| format!("{e:?}"))?;
    index(grammar, &p, source.as_bytes()).map_err(|e| format!("{path}: {e:?}"))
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

/// Skip a literal or comment starting at `i`, returning the index after it.
fn skip_trivia(bytes: &[u8], i: usize) -> Option<usize> {
    match bytes[i] {
        q @ (b'"' | b'\'' | b'`') => {
            let mut j = i + 1;
            while j < bytes.len() {
                if bytes[j] == b'\\' && q != b'`' {
                    j += 2;
                    continue;
                }
                if bytes[j] == q {
                    return Some(j + 1);
                }
                j += 1;
            }
            Some(bytes.len())
        }
        b'/' if bytes.get(i + 1) == Some(&b'/') => Some(
            bytes[i..]
                .iter()
                .position(|b| *b == b'\n')
                .map_or(bytes.len(), |p| i + p),
        ),
        b'/' if bytes.get(i + 1) == Some(&b'*') => Some(
            bytes[i + 2..]
                .windows(2)
                .position(|w| w == b"*/")
                .map_or(bytes.len(), |p| i + 2 + p + 2),
        ),
        _ => None,
    }
}

/// The index after the bracket that closes the one at `open`.
fn close(src: &str, open: usize) -> Check<usize> {
    let bytes = src.as_bytes();
    let (o, c) = match bytes[open] {
        b'(' => (b'(', b')'),
        b'{' => (b'{', b'}'),
        other => return Err(format!("no bracket at {open}: {:?}", other as char)),
    };
    let (mut depth, mut i) = (0usize, open);
    while i < bytes.len() {
        if let Some(next) = skip_trivia(bytes, i) {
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
fn in_trivia(src: &str, from: usize, at: usize) -> bool {
    let bytes = src.as_bytes();
    let mut i = from;
    while i < at {
        match skip_trivia(bytes, i) {
            Some(next) if next > at => return true,
            Some(next) => i = next,
            None => i += 1,
        }
    }
    false
}

/// Occurrences of `needle` in `src[range]` that start a token and lie outside
/// comments and literals.
fn tokens(src: &str, range: Range<usize>, needle: &str) -> Vec<usize> {
    src[range.clone()]
        .match_indices(needle)
        .map(|(i, _)| range.start + i)
        .filter(|&i| {
            let before = i.checked_sub(1).map(|j| src.as_bytes()[j]);
            !before.is_some_and(|b| is_ident(b) || b == b'.')
                && !in_trivia(src, range.start.min(i), i)
        })
        .collect()
}

/// The first byte at or after `i` that is not whitespace or a comment.
fn skip_space(src: &str, mut i: usize) -> usize {
    let bytes = src.as_bytes();
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
        } else if bytes[i] == b'/' && matches!(bytes.get(i + 1), Some(b'/' | b'*')) {
            i = skip_trivia(bytes, i).unwrap_or(bytes.len());
        } else {
            break;
        }
    }
    i
}

/// The one active occurrence of `head` in `range`, token-bounded at both ends.
fn header(src: &str, range: Range<usize>, head: &str) -> Check<usize> {
    let ends_ident = head.as_bytes().last().copied().is_some_and(is_ident);
    let hits: Vec<_> = tokens(src, range, head)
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
fn brace_after(src: &str, at: usize, what: &str) -> Check<Range<usize>> {
    let open = skip_space(src, at);
    ensure!(
        src.as_bytes().get(open) == Some(&b'{'),
        "{what:?} is not followed by its opening brace"
    );
    Ok(open..close(src, open)?)
}

/// The extent of a block of the entry, from its opening to its closing brace.
fn block(src: &str, entry: Range<usize>, sel: Block) -> Check<Range<usize>> {
    let (head, is_else) = match sel {
        Block::Head(h) => (h, false),
        Block::Else(h) => (h, true),
    };
    let at = header(src, entry.clone(), head)?;
    let mut r = brace_after(src, at + head.len(), head)?;
    if is_else {
        let e = skip_space(src, r.end);
        ensure!(
            src[e..].starts_with("else")
                && !src.as_bytes().get(e + 4).copied().is_some_and(is_ident),
            "the block of {head:?} has no else"
        );
        r = brace_after(src, e + 4, "else")?;
    }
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
}

fn simple_ident(s: &str) -> bool {
    !s.is_empty()
        && !s.as_bytes()[0].is_ascii_digit()
        && s.bytes().all(is_ident)
        && !matches!(s, "class" | "this" | "new" | "super")
}

/// Name and qualifier of a callee spelling under the grammar's receiver rule.
fn spelling(lang: &Lang, callee: &str) -> (Option<String>, Option<String>) {
    // C++ also qualifies a name with a namespace path: `access::name`.
    let split = match lang.grammar {
        "cpp" => callee
            .rsplit_once("::")
            .filter(|(_, n)| !n.contains('.'))
            .or_else(|| callee.rsplit_once('.')),
        _ => callee.rsplit_once('.'),
    };
    let (prefix, name) = match split {
        Some((p, n)) => (Some(p), n),
        None => (None, callee),
    };
    if !simple_ident(name) {
        return (None, None);
    }
    let qualifier = prefix.filter(|p| match lang.qualifier {
        Qualifier::DottedChain => p.split('.').all(simple_ident),
        Qualifier::Identifier => simple_ident(p),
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
        let starts = tokens(src, line, &format!("{}(", p.callee));
        let [start] = starts[..] else {
            return Err(format!(
                "{} occurrences of {:?} on line {}",
                starts.len(),
                p.callee,
                p.line
            ));
        };
        let open = start + p.callee.len();
        let end = close(src, open)?;
        let (name, qualifier) = spelling(lang, p.callee);
        let location = match &name {
            Some(n) => start + p.callee.len() - n.len(),
            None => start,
        };
        if let Some(sel) = p.within {
            let r = block(src, entry.clone(), sel)?;
            ensure!(
                r.start < start && end < r.end,
                "{:?} on line {} is outside {sel:?}",
                p.callee,
                p.line
            );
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
        });
    }
    out.sort_by_key(|d| (d.location, d.span.start));
    for i in 0..out.len() {
        let earlier = out[..i].iter().filter(|d| d.hint == out[i].hint).count();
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
    let decls = tokens(src, owner.clone(), &format!("{}{entry}(", lang.decl));
    let [decl] = decls[..] else {
        return Err(format!("{} declarations of {entry}", decls.len()));
    };
    let from = decl + lang.decl.len();
    // C entries all return `int`, as does the `int err` local of
    // `failure_exits`, so for C only a declaration that starts a line ends
    // the entry. An indented entry then joins the one before it, and its
    // calls fail that entry's exact pins.
    let end = tokens(src, from..owner.end, lang.decl)
        .into_iter()
        .find(|&at| lang.grammar != "c" || at == 0 || src.as_bytes()[at - 1] == b'\n')
        .unwrap_or(owner.end);
    Ok((from, decl..end))
}

/// The owner declaration's extent in source text. A grammar without a
/// declared owner binds no owner, and its extent is the whole file; an owner
/// bound where none is declared, or missing where one is, is a failure.
fn owner_extent(lang: &Lang, src: &str, owner: Option<&str>) -> Check<Range<usize>> {
    let all = 0..src.len();
    let (container, owner) = match (lang.container, owner) {
        (None, None) => return Ok(all),
        (Some(c), Some(o)) => (c, o),
        (None, Some(o)) => return Err(format!("owner {o} bound where no owner is declared")),
        (Some(c), None) => return Err(format!("no owner bound for a {c:?} declaration")),
    };
    let hits: Vec<_> = tokens(src, all, &format!("{container}{owner}"))
        .into_iter()
        .filter(|&i| {
            let after = i + container.len() + owner.len();
            !src.as_bytes().get(after).copied().is_some_and(is_ident)
        })
        .collect();
    let [at] = hits[..] else {
        return Err(format!("{} declarations of owner {owner}", hits.len()));
    };
    if !lang.braced_container {
        return Ok(at..src.len());
    }
    let open = at
        + src[at..]
            .find('{')
            .ok_or_else(|| format!("owner {owner} has no body"))?;
    Ok(at..close(src, open)?)
}

// ------------------------------------------------------------------ checks

/// Everything one binding needs from one indexed file.
struct Bound<'a> {
    key: SiteKey,
    def: &'a SemanticKey,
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
        !in_trivia(src, entry.start, at),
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
    let end = close(src, at + b.sink.len()).map_err(|e| format!("{id}: {e}"))?;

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
    Ok(Bound {
        key: call.key.clone(),
        def,
        calls,
        entry,
    })
}

/// The terminal's owning key is the bound entry, exactly, and the nearest
/// enclosing definition; the bound owner declaration contains the entry.
fn check_owner(lang: &Lang, b: &Binding, ix: &SyntaxIndex, bound: &Bound<'_>) -> Check {
    let id = &b.id;
    let path = corpus_path(lang, b);
    let owner = bound.key.function();
    ensure!(
        owner == bound.def
            && owner.qualified_symbol() == b.entry
            && owner.repo_path().as_str() == path,
        "{id}: terminal owner {} on {} is not the {} definition on {path}",
        owner.qualified_symbol(),
        owner.repo_path().as_str(),
        b.entry
    );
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
    let terminal = bound
        .calls
        .iter()
        .find(|c| c.role == Role::Terminal)
        .ok_or_else(|| format!("{id}: no terminal"))?;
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
        enclosing.len() == 1,
        "{id}: {} definitions enclose the terminal",
        enclosing.len()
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
        ensure!(
            c.span == d.span
                && c.location.offset == d.location
                && (c.location.line, c.location.column) == coords(src, d.location)
                && c.name == d.name
                && c.qualifier == d.qualifier
                && c.key.callee_hint() == d.hint
                && c.key.ordinal() == d.ordinal
                && c.key.function() == bound.def,
            "{id}: indexed {:?} {:?} q {:?} #{} at {:?} expected {d:?}",
            c.key.callee_hint(),
            c.name,
            c.qualifier,
            c.key.ordinal(),
            c.span
        );
    }
    let terminal = bound
        .calls
        .iter()
        .find(|c| c.role == Role::Terminal)
        .ok_or_else(|| format!("{id}: no terminal"))?;
    // C symbols name the header: `docflow/auth.h#require_publisher`.
    let checker = b
        .guard_symbol
        .rsplit(['.', ':', '/', '#'])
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
        match g.role {
            Role::Guard => ensure!(
                g.name.is_some(),
                "{id}: static checker-like call without a name"
            ),
            _ => ensure!(
                g.name.as_deref() != Some(checker),
                "{id}: dynamic call named as the checker {checker}"
            ),
        }
        if lang.nil_error {
            let rest = &src[g.span.end..line_text(src, coords(src, g.span.end).0)?.end];
            let next = line_text(src, coords(src, g.span.end).0 + 1)?;
            ensure!(
                rest.starts_with("; err != nil {")
                    || (rest.trim().is_empty() && src[next].trim() == "if err != nil {"),
                "{id}: {:?} lost its err != nil test",
                g.callee
            );
        }
    }
    // Other calls precede the terminal or are its arguments.
    for c in &bound.calls {
        ensure!(
            c.role == Role::Terminal
                || c.span.end <= terminal.span.start
                || (terminal.span.start < c.span.start && c.span.end < terminal.span.end),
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
            let name = symbol.rsplit(['.', '#']).next().unwrap_or_default();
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

#[test]
fn corpus_bound_sites() {
    let (mut keys, mut first, mut before) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    for c in load() {
        let mut mine = BTreeSet::new();
        for b in &c.bindings {
            let bound = check_site(c.lang, b, pins(c.lang, b), &c.source, &c.index).unwrap();
            mine.insert(bound.key.clone());
            if FIRST_WAVE.contains(&c.lang.grammar) {
                first.insert(bound.key.clone());
            }
            if BEFORE_WAVE_2A.contains(&c.lang.grammar) {
                before.insert(bound.key.clone());
            }
            keys.insert(bound.key);
        }
        eprintln!("{}: terminal site keys {}", c.lang.grammar, mine.len());
        assert_eq!(mine.len(), 20, "{}", c.lang.grammar);
    }
    assert_eq!(first.len(), 60);
    assert_eq!(before.len(), 120);
    assert_eq!(keys.len(), 180);
}

#[test]
fn corpus_owner_chains() {
    for c in load() {
        for b in &c.bindings {
            let bound = check_site(c.lang, b, pins(c.lang, b), &c.source, &c.index).unwrap();
            check_owner(c.lang, b, &c.index, &bound).unwrap();
            // No nested callable owns a terminal in this corpus.
            assert!(
                !bound.key.function().qualified_symbol().contains("::"),
                "{}",
                b.id
            );
        }
        let entries: BTreeSet<_> = c.bindings.iter().map(|b| &b.entry).collect();
        assert_eq!(entries.len(), 20, "{}", c.lang.grammar);
        assert_eq!(c.index.definitions.len(), 20, "{}", c.lang.grammar);
    }
}

#[test]
fn corpus_guard_calls() {
    for c in load() {
        let (mut guards, mut arms, mut dynamic, mut loaders, mut other) = (0, 0, 0, 0, 0);
        for b in &c.bindings {
            let p = pins(c.lang, b);
            let bound = check_site(c.lang, b, p, &c.source, &c.index).unwrap();
            check_calls(c.lang, b, &c.source, &c.index, &bound).unwrap();
            if c.lang.grammar == "c" {
                c_result_polarity(&b.id, &c.source, &bound.calls).unwrap();
                // The same calls with the denial test inverted are rejected.
                let entry = &c.source[bound.entry.clone()];
                let inverted = entry.replacen(" != 0) {", " == 0) {", 1).replacen(
                    "(err != 0)",
                    "(err == 0)",
                    1,
                );
                let mut edited = c.source.clone();
                edited.replace_range(bound.entry.clone(), &inverted);
                let err = c_result_polarity(&b.id, &edited, &bound.calls)
                    .expect_err("inverted denial test accepted");
                assert!(err.contains("!= 0 test"), "{}: {err}", b.id);
            }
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
            "{}: checker-like {guards} in arms or blocks {arms} dynamic {dynamic} loader {loaders} other {other}",
            c.lang.grammar
        );
        assert!(
            guards >= 20 && dynamic >= 1 && loaders == 3 && arms >= 5,
            "{}",
            c.lang.grammar
        );
        // Exact counts for the grammars bound after the first wave.
        let exact = match c.lang.grammar {
            "kotlin" => Some((21, 7, 1, 3, 7)),
            "rust" => Some((21, 5, 1, 3, 1)),
            "swift" => Some((21, 6, 1, 3, 2)),
            "c" => Some((21, 5, 1, 3, 1)),
            "cpp" => Some((21, 7, 1, 3, 2)),
            "scala" => Some((21, 7, 1, 3, 7)),
            _ => None,
        };
        if let Some(want) = exact {
            assert_eq!(
                (guards, arms, dynamic, loaders, other),
                want,
                "{}",
                c.lang.grammar
            );
        }
        let found = forbidden_syntax(c.lang.grammar, &c.source);
        assert!(found.is_empty(), "{}: {found:?}", c.lang.grammar);
    }
    forbidden_syntax_rules();
}

/// C reports a denial as a nonzero result: every checker-like call is tested
/// with `!= 0` on its own line, except `failure_exits`, which keeps the result
/// in `err` and tests it on the next line.
fn c_result_polarity(id: &str, src: &str, calls: &[Derived]) -> Check {
    for d in calls
        .iter()
        .filter(|d| matches!(d.role, Role::Guard | Role::Dynamic))
    {
        let (line, _) = coords(src, d.span.start);
        let text = &src[line_text(src, line)?];
        let rest = &src[d.span.end..line_text(src, line)?.end];
        if id == "failure_exits" {
            let next = &src[line_text(src, line + 1)?];
            ensure!(
                text == "    int err = require_publisher(user, doc);"
                    && next == "    if (err != 0) {",
                "{id}: {:?} lost its err != 0 test",
                d.callee
            );
        } else {
            ensure!(
                rest == " != 0) {",
                "{id}: {:?} lost its != 0 test",
                d.callee
            );
        }
    }
    Ok(())
}

/// Constructs the corpus must not contain, found in the raw source bytes
/// outside comments and literals: Swift subscripts and `#if`, Rust macro
/// invocations, attributes and closures, Kotlin annotations, and `forEach`
/// anywhere.
fn forbidden_syntax(grammar: &str, src: &str) -> Vec<String> {
    let bytes = src.as_bytes();
    let mut found = vec![];
    let top = include_block_end(src);
    let mut autos = 0;
    let mut i = 0;
    while i < bytes.len() {
        if let Some(next) = skip_trivia(bytes, i) {
            i = next;
            continue;
        }
        let prev = i.checked_sub(1).map(|j| bytes[j]);
        let rest = &src[i..];
        let hit = match grammar {
            "swift" => {
                (bytes[i] == b'[' && prev.is_some_and(|b| is_ident(b) || b == b')' || b == b']'))
                    || rest.starts_with("#if")
            }
            "rust" => {
                (bytes[i] == b'!' && prev.is_some_and(is_ident) && bytes.get(i + 1) != Some(&b'='))
                    || rest.starts_with("#[")
                    || rest.starts_with("#![")
                    || bytes[i] == b'|'
            }
            "kotlin" => bytes[i] == b'@',
            "c" | "cpp" => c_family_hit(grammar, src, i, top),
            "scala" => scala_hit(src, i),
            _ => false,
        } || (rest.starts_with("forEach") && !prev.is_some_and(is_ident));
        if hit {
            let (line, column) = coords(src, i);
            found.push(format!("{line}:{column}"));
        }
        if grammar == "cpp" && word_at(src, i, "auto") {
            autos += 1;
        }
        i += 1;
    }
    if autos > 1 {
        found.push(format!("{autos} auto tokens"));
    }
    // Raw rules scan every byte, comments and literals included, because the
    // token scan above skips them.
    for (at, _) in src.char_indices() {
        let rest = &src[at..];
        let hit = match grammar {
            "c" => rest.starts_with('\''),
            "cpp" => rest.starts_with('\'') || rest.starts_with("R\""),
            "scala" => {
                rest.starts_with('\'')
                    || rest.starts_with("\"\"\"")
                    || rest.strip_prefix("/*").is_some_and(|body| {
                        body.find("*/")
                            .is_some_and(|end| body[..end].contains("/*"))
                    })
            }
            _ => false,
        };
        if hit {
            let (line, column) = coords(src, at);
            found.push(format!("raw {line}:{column}"));
        }
    }
    found
}

/// Whether the token-bounded word `word` starts at `i`.
fn word_at(src: &str, i: usize, word: &str) -> bool {
    let bytes = src.as_bytes();
    src[i..].starts_with(word)
        && !i.checked_sub(1).is_some_and(|j| is_ident(bytes[j]))
        && !bytes.get(i + word.len()).is_some_and(|&b| is_ident(b))
}

/// The end of the leading block of comment, blank and `#include "` lines.
fn include_block_end(src: &str) -> usize {
    let mut at = 0;
    for line in src.split_inclusive('\n') {
        let t = line.trim();
        if !(t.is_empty() || t.starts_with("//") || line.starts_with("#include \"")) {
            break;
        }
        at += line.len();
    }
    at
}

/// C and C++ token rules, outside comments and literals.
fn c_family_hit(grammar: &str, src: &str, i: usize, top: usize) -> bool {
    let bytes = src.as_bytes();
    let prev = i.checked_sub(1).map(|j| bytes[j]);
    let next = bytes.get(i + 1).copied();
    let rest = &src[i..];
    let line_start = prev.is_none_or(|b| b == b'\n');
    let common = match bytes[i] {
        b'#' => !(i < top && line_start && rest.starts_with("#include \"")),
        b'&' => {
            grammar == "c"
                || !["Hooks ", "CheckTable ", "AccessDeniedException "]
                    .iter()
                    .any(|t| src[..i].ends_with(t))
        }
        b'*' => {
            // A declarator star: a space after a type word, then a name or `[`.
            let word = src[..i.saturating_sub(1)]
                .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .next()
                .unwrap_or("");
            !(prev == Some(b' ')
                && !word.is_empty()
                && word != "return"
                && next.is_some_and(|b| is_ident(b) || b == b'['))
        }
        _ => word_at(src, i, "goto"),
    };
    common
        || (grammar == "cpp"
            && (bytes[i] == b'<'
                || (bytes[i] == b'>' && prev != Some(b'-'))
                || (bytes[i] == b'['
                    && !prev.is_some_and(|b| is_ident(b) || b == b')' || b == b']'))
                || word_at(src, i, "template")
                || word_at(src, i, "operator")
                || (rest.starts_with("std::") && !prev.is_some_and(is_ident))
                || (word_at(src, i, "using") && rest.starts_with("using namespace"))))
}

/// Scala token rules, outside comments and literals.
fn scala_hit(src: &str, i: usize) -> bool {
    let bytes = src.as_bytes();
    let prev = i.checked_sub(1).map(|j| bytes[j]);
    let next = bytes.get(i + 1).copied();
    let rest = &src[i..];
    let line = src[..i].rfind('\n').map_or(0, |p| p + 1);
    let trimmed = src[line..].trim_start();
    // An interpolator: an identifier directly before a string.
    if is_ident(bytes[i]) && next == Some(b'"') {
        return true;
    }
    if [
        "implicit", "given", "using", "yield", "match", "then", "end",
    ]
    .iter()
    .any(|w| word_at(src, i, w))
    {
        return true;
    }
    match bytes[i] {
        b'@' => return true,
        b'=' if next == Some(b'>') => {
            return !(trimmed.starts_with("case ") || trimmed.starts_with("import "));
        }
        b'_' if !prev.is_some_and(is_ident) && !next.is_some_and(is_ident) => {
            return !(rest.starts_with("_:") && src[..i].ends_with("case "));
        }
        b'+' | b'*' | b'/' | b'%' | b'&' | b'|' | b'^' | b'!' | b'~' | b'?' | b'#' => {
            return true;
        }
        b'<' => return next != Some(b'-'),
        b'-' => return prev != Some(b'<'),
        b'>' => return prev != Some(b'='),
        _ => {}
    }
    // Two identifiers separated only by spaces: an infix or postfix call,
    // unless the first is a keyword that takes a following name.
    if is_ident(bytes[i]) && !bytes[i].is_ascii_digit() && !prev.is_some_and(is_ident) {
        let end = i + rest.bytes().take_while(|&b| is_ident(b)).count();
        let after = end + src[end..].bytes().take_while(|&b| b == b' ').count();
        let keywords = [
            "def", "val", "var", "case", "import", "package", "return", "catch", "try", "for",
            "if", "else", "new", "object",
        ];
        if after > end
            && bytes
                .get(after)
                .is_some_and(|&b| is_ident(b) && !b.is_ascii_digit())
            && !keywords.contains(&&src[i..end])
        {
            return true;
        }
    }
    false
}

/// The forbidden-syntax scan finds each construct and ignores comments,
/// literals, array literals and `!=`.
fn forbidden_syntax_rules() {
    for (grammar, text) in [
        ("swift", "try checks[kind](user, doc)"),
        ("swift", "f()[0]"),
        ("swift", "#if DEBUG\n#endif"),
        ("rust", "let v = vec![];"),
        ("rust", "#[cfg(test)]"),
        ("rust", "#![allow(x)]"),
        ("rust", "let f = |x| x;"),
        ("kotlin", "@Suppress(\"x\") fun f() {}"),
        ("kotlin", "xs.forEach { publish(it) }"),
        ("c", "char c = 'a';"),
        ("c", "int n = 1'000;"),
        ("c", "// 'a'"),
        ("c", "#define X 1"),
        ("c", "#if X\n#endif"),
        ("c", "#include \"a.h\"\nint f(void) {\n}\n#include \"b.h\""),
        ("c", "f(&doc);"),
        ("c", "if (a && b) {"),
        ("c", "publish(*doc);"),
        ("c", "return *doc;"),
        ("c", "x = a * b;"),
        ("c", "goto done;"),
        ("cpp", "f(&doc);"),
        ("cpp", "char c = 'a';"),
        ("cpp", "int n = 1'000;"),
        ("cpp", "#define X 1"),
        ("cpp", "publish(*doc);"),
        ("cpp", "goto done;"),
        ("cpp", "if (a < b) {"),
        ("cpp", "if (a > b) {"),
        ("cpp", "auto f = [&]() {};"),
        ("cpp", "auto f = []() {};"),
        ("cpp", "template <typename T> void f();"),
        ("cpp", "bool operator==(const A &a);"),
        ("cpp", "std::string s;"),
        ("cpp", "using namespace docflow;"),
        ("cpp", "auto s = R\"(x)\";"),
        ("cpp", "auto a = f();\nauto b = g();"),
        ("scala", "val c = 'a'"),
        ("scala", "// 'a'"),
        ("scala", "val s = \"\"\"x\"\"\""),
        ("scala", "/* /* */ x */"),
        ("scala", "val s = s\"x\""),
        ("scala", "val s = f\"x\""),
        ("scala", "val s = raw\"x\""),
        ("scala", "implicit val x = 1"),
        ("scala", "def f(using x: Int) = x"),
        ("scala", "given Int = 1"),
        ("scala", "for (x <- xs) yield x"),
        ("scala", "x match {"),
        ("scala", "if (x) then y"),
        ("scala", "end f"),
        ("scala", "@deprecated def f() = {}"),
        ("scala", "val f = (x: Int) => x"),
        ("scala", "xs.map(_.id)"),
        ("scala", "val n = a + b"),
        ("scala", "if (!ok) {"),
        ("scala", "val n = a - b"),
        ("scala", "if (a < b) {"),
        ("scala", "xs max ys"),
        ("scala", "doc id"),
    ] {
        assert!(
            !forbidden_syntax(grammar, text).is_empty(),
            "{grammar}: {text:?}"
        );
    }
    for (grammar, text) in [
        ("swift", "f([status, doc.id]); let x: [String] = []"),
        ("swift", "// checks[kind] #if"),
        ("rust", "if a != b { f(&[&x]) } // vec![]"),
        ("rust", "let s = \"#[x] y!\";"),
        ("kotlin", "val s = \"a@b\" // @x"),
        (
            "c",
            "// Inert.\n\n#include \"docflow/auth.h\"\n#include \"docflow/db.h\"\n",
        ),
        ("c", "const Document *doc = d;"),
        ("c", "f((const char *[]){status, doc->id});"),
        ("c", "f(const Document *const *queue);"),
        ("c", "if (a != b) { // a && *b #x goto\n}"),
        ("c", "f(\"a && *b # goto\");"),
        ("cpp", "void f(const Hooks &hooks);"),
        ("cpp", "} catch (const AccessDeniedException &denied) {"),
        ("cpp", "void f(const CheckTable &checks);"),
        ("cpp", "g(doc->id);"),
        ("cpp", "checks[kind](user, doc);"),
        ("cpp", "checks.at(kind)(user, doc);"),
        ("cpp", "auto f = g(); // auto"),
        ("scala", "f(List(\"x\"))"),
        ("scala", "case denied: AccessDeniedException => return"),
        ("scala", "case _: AccessDeniedException => ()"),
        (
            "scala",
            "import docflow.auth.{requirePublisher => mayPublish}",
        ),
        ("scala", "for (item <- queue) {"),
        ("scala", "var target: Document = null"),
        ("scala", "} catch {"),
        ("scala", "} else {"),
        ("scala", "/* a */ /* b */ val x = 1 // a + b @c"),
    ] {
        assert_eq!(
            forbidden_syntax(grammar, text),
            Vec::<String>::new(),
            "{grammar}: {text:?}"
        );
    }
}

#[test]
fn corpus_batch_equivalence() {
    let corpora = load();
    let broken_path = RepoPath::new("scratch/broken.go").unwrap();
    let broken = b"package scratch\n\nfunc Broken(x int {\n\tpublish(x)\n}\n".as_slice();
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
    for shift in 0..n {
        for reverse in [false, true] {
            let mut order: Vec<usize> = (0..n).map(|i| (i + shift) % n).collect();
            if reverse {
                order.reverse();
            }
            let batch: Vec<_> = order.iter().map(|&i| files[i]).collect();
            let out = index_batch(&batch);
            for (k, &i) in order.iter().enumerate() {
                assert_eq!(
                    out[k], single[i],
                    "shift {shift} reverse {reverse} file {i}"
                );
            }
        }
    }
    let Ok(bad) = &single[corpora.len()] else {
        panic!("malformed neighbor {:?}", single[corpora.len()]);
    };
    assert!(!bad.complete && !bad.diagnostics.is_empty());
    for (c, s) in corpora.iter().zip(&single) {
        assert_eq!(s.as_ref().unwrap(), &c.index, "{}", c.lang.grammar);
        for b in &c.bindings {
            check_case(c.lang, b, pins(c.lang, b), &c.source, s.as_ref().unwrap()).unwrap();
        }
    }
}

/// Insert `text` at the end of the opening-brace line of an entry.
fn insert_at_open(src: &str, entry_decl: usize, text: &str) -> (String, usize) {
    let open = entry_decl + src[entry_decl..].find('{').unwrap();
    let line = coords(src, open).0;
    let end = line_text(src, line).unwrap().end;
    let mut out = src.to_owned();
    out.insert_str(end, text);
    (out, line)
}

#[test]
fn corpus_rejects_drift() {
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
        let (straight, both, sql, loader_other) = (
            by("straight"),
            by("both_arms"),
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
        if m.call_column == m.column {
            // C's SQL terminal is unqualified, so the call already starts on
            // its name. The site takes in the preceding `return ` instead.
            m.call_column -= "return ".len();
            m.site.insert_str(0, "return ");
        } else {
            m.call_column = m.column;
            m.site = format!("{}(", m.sink);
        }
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
        let p = pins(lang, &both);
        let k = p.iter().rposition(|x| x.role == Role::Guard).unwrap();
        let dropped: Vec<_> = p
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != k)
            .map(|(_, x)| *x)
            .collect();
        reject(
            "dropped arm checker",
            run(&both, &dropped, &c.source, &c.index),
            "pinned",
        );
        let p = pins(lang, &loader_other);
        let k = p.iter().position(|x| x.role == Role::Loader).unwrap();
        let dropped: Vec<_> = p
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != k)
            .map(|(_, x)| *x)
            .collect();
        reject(
            "dropped loader",
            run(&loader_other, &dropped, &c.source, &c.index),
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

        // Source edits on the opening-brace line keep every bound line and column.
        let decl = |src: &str, entry: &str| src.find(&format!("{}{entry}(", lang.decl)).unwrap();
        let (comment, line) = insert_at_open(
            &c.source,
            decl(&c.source, &straight.entry),
            lang.comment_terminal,
        );
        let ix = index_at(&c.path, &comment).unwrap();
        assert_eq!(
            ix.calls.len(),
            c.index.calls.len(),
            "{g}: a comment lookalike was indexed"
        );
        run(&straight, pins(lang, &straight), &comment, &ix).unwrap();
        let mut m = straight.clone();
        m.line = line;
        let text = line_text(&comment, line).unwrap();
        let call = lang.comment_terminal.trim_start_matches(" // ");
        let start = text.start + comment[text.clone()].rfind(call).unwrap();
        m.call_column = start - text.start + 1;
        m.column = m.call_column + call.find(&format!("{}(", m.sink)).unwrap();
        m.site = call[..=call.find('(').unwrap()].to_owned();
        reject(
            "terminal in a comment",
            run(&m, pins(lang, &straight), &comment, &ix),
            "comment",
        );
        let (extra, _) = insert_at_open(
            &c.source,
            decl(&c.source, &straight.entry),
            lang.extra_terminal,
        );
        let ix = index_at(&c.path, &extra).unwrap();
        reject(
            "extra terminal",
            run(&straight, pins(lang, &straight), &extra, &ix),
            "terminals in the entry",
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
        let p: Vec<_> = pins(lang, &straight)
            .iter()
            .map(|x| {
                if x.role == Role::Guard {
                    Pin {
                        role: Role::Dynamic,
                        ..*x
                    }
                } else {
                    *x
                }
            })
            .collect();
        reject(
            "checker pinned as dynamic",
            run(&straight, &p, &c.source, &c.index),
            "named as the checker",
        );
        // Go keeps the error test after each checker-like call.
        if lang.nil_error {
            let from = decl(&c.source, &straight.entry);
            let at = from + c.source[from..].find("; err != nil {").unwrap();
            let mut edited = c.source.clone();
            edited.replace_range(at..at + 14, "; err == nil {");
            let ix = index_at(&c.path, &edited).unwrap();
            reject(
                "error test inverted",
                run(&straight, pins(lang, &straight), &edited, &ix),
                "err != nil",
            );
        }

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
        // An unqualified terminal (C) already has its name at the call start,
        // so its name location moves one byte into the name instead.
        ix.calls[k].location.offset = if ix.calls[k].location.offset == ix.calls[k].span.start {
            ix.calls[k].span.start + 1
        } else {
            ix.calls[k].span.start
        };
        reject(
            "indexed name location",
            run(&sql, pins(lang, &sql), &c.source, &ix),
            "indexed calls at the terminal",
        );
        let mut ix = c.index.clone();
        let loads: Vec<_> = (0..ix.calls.len())
            .filter(|&i| {
                ix.calls[i].key.function().qualified_symbol() == loader_other.entry
                    && ix.calls[i].key.ordinal() < 2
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
                    // An unqualified terminal (C) loses its first byte instead.
                    let bare = x.callee.rsplit('.').next().unwrap();
                    Pin {
                        callee: if bare == x.callee {
                            &x.callee[1..]
                        } else {
                            bare
                        },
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
        // An owner that is not the entry's container, or an owner bound in a
        // file that declares none.
        let mut m = straight.clone();
        match &straight.owner {
            Some(owner) => {
                m.owner = Some(flip(owner));
                reject(
                    "other owner",
                    run(&m, pins(lang, &straight), &c.source, &c.index),
                    "declarations",
                );
            }
            None => {
                m.owner = Some("cases".to_owned());
                reject(
                    "injected owner",
                    run(&m, pins(lang, &straight), &c.source, &c.index),
                    "where no owner is declared",
                );
            }
        }
        // A declared owner dropped from the binding (grammars bound after the
        // first wave; the first wave keeps its pinned count).
        let removed = lang.container.is_some() && !FIRST_WAVE.contains(&g);
        if removed {
            let mut m = straight.clone();
            m.owner = None;
            reject(
                "removed owner",
                run(&m, pins(lang, &straight), &c.source, &c.index),
                "no owner bound",
            );
        }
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
        let mut ix = c.index.clone();
        ix.calls[gk].span.end -= 1;
        reject(
            "indexed checker extent",
            run(&straight, pins(lang, &straight), &c.source, &ix),
            ": indexed \"",
        );
        let mut ix = c.index.clone();
        ix.calls[gk].qualifier = match ix.calls[gk].qualifier {
            Some(_) => None,
            None => Some("x".to_owned()),
        };
        reject(
            "indexed checker qualifier",
            run(&straight, pins(lang, &straight), &c.source, &ix),
            ": indexed \"",
        );
        let mut ix = c.index.clone();
        let old = ix.calls[gk].key.clone();
        ix.calls[gk].key = SiteKey::new(
            elsewhere.clone(),
            old.kind(),
            old.callee_hint(),
            old.ordinal(),
        );
        reject(
            "indexed checker owner",
            run(&straight, pins(lang, &straight), &c.source, &ix),
            ": indexed \"",
        );
        let mut ix = c.index.clone();
        ix.calls[gk].location.offset += 1;
        reject(
            "indexed checker location",
            run(&straight, pins(lang, &straight), &c.source, &ix),
            ": indexed \"",
        );
        let mut ix = c.index.clone();
        ix.calls[gk].location.column += 1;
        reject(
            "indexed checker coordinates",
            run(&straight, pins(lang, &straight), &c.source, &ix),
            ": indexed \"",
        );
        let mut ix = c.index.clone();
        ix.calls[gk].name = ix.calls[gk].name.as_deref().map(flip);
        reject(
            "indexed checker name",
            run(&straight, pins(lang, &straight), &c.source, &ix),
            ": indexed \"",
        );
        let mut ix = c.index.clone();
        let old = ix.calls[gk].key.clone();
        ix.calls[gk].key = SiteKey::new(
            old.function().clone(),
            old.kind(),
            flip(old.callee_hint()),
            old.ordinal(),
        );
        reject(
            "indexed checker hint",
            run(&straight, pins(lang, &straight), &c.source, &ix),
            ": indexed \"",
        );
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
            37 + usize::from(lang.nil_error)
                + usize::from(inner.is_some())
                + usize::from(removed)
                + 4 * n,
            "{g}"
        );
    }
}

/// Replace each `(from, to)` once inside one entry, without moving any line,
/// and reindex the whole file under the same path. The changed file must parse
/// cleanly and keep every call with its key and line, so a rejection cannot
/// come from a parse failure or a location shift.
fn edit_entry(c: &Corpus, entry: &str, edits: &[(&str, &str)]) -> (String, SyntaxIndex) {
    let g = c.lang.grammar;
    let mut src = c.source.clone();
    for &(from, to) in edits {
        assert!(!from.contains('\n') && !to.contains('\n'), "{g}: {from:?}");
        let (_, r) = entry_extent(c.lang, &src, entry, 0..src.len()).unwrap();
        let hits: Vec<_> = src[r.clone()].match_indices(from).collect();
        assert_eq!(hits.len(), 1, "{g} {entry}: {from:?}");
        let at = r.start + hits[0].0;
        src.replace_range(at..at + from.len(), to);
    }
    let ix = index_at(&c.path, &src).unwrap();
    assert!(
        ix.complete && ix.diagnostics.is_empty(),
        "{g} {entry} {edits:?}: {:?}",
        ix.diagnostics
    );
    assert_eq!(ix.calls.len(), c.index.calls.len(), "{g} {entry} {edits:?}");
    for (a, b) in ix.calls.iter().zip(&c.index.calls) {
        assert_eq!(a.key, b.key, "{g} {entry} {edits:?}");
        assert_eq!(a.location.line, b.location.line, "{g} {entry} {edits:?}");
    }
    assert_eq!(ix.definitions.len(), c.index.definitions.len(), "{g}");
    (src, ix)
}

#[test]
fn corpus_branch_extents() {
    block_extent_rules();
    let (mut totals, mut first, mut before) = ([0usize; 2], [0usize; 2], [0usize; 2]);
    for c in load() {
        let lang = c.lang;
        let g = lang.grammar;
        let (mut accepted, mut rejected) = (0, 0);
        let by = |id: &str| c.bindings.iter().find(|b| b.id == id).unwrap().clone();
        let unpinned =
            |p: &[Pin]| -> Vec<Pin> { p.iter().map(|x| Pin { within: None, ..*x }).collect() };
        // The original key, and the changed file bound with the unchanged pins.
        let mut accept = |what: &str, id: &str, edits: &[(&str, &str)]| {
            let b = by(id);
            let p = pins(lang, &b);
            let orig = check_case(lang, &b, p, &c.source, &c.index).unwrap();
            let (src, ix) = edit_entry(&c, &b.entry, edits);
            let key = check_case(lang, &b, p, &src, &ix)
                .unwrap_or_else(|e| panic!("{g}: {what} rejected: {e}"));
            assert_eq!(key, orig, "{g}: {what}");
            eprintln!("{g}: {what} accepted");
            accepted += 1;
        };
        // Rejected only through the block pins: without them the same
        // changed file binds, and the error names the block.
        let mut reject = |what: &str, id: &str, edits: &[(&str, &str)], p: &[Pin], reason: &str| {
            let b = by(id);
            let (src, ix) = edit_entry(&c, &b.entry, edits);
            check_case(lang, &b, &unpinned(p), &src, &ix)
                .unwrap_or_else(|e| panic!("{g}: {what} unpinned control: {e}"));
            let err =
                check_case(lang, &b, p, &src, &ix).expect_err(&format!("{g}: {what} accepted"));
            assert!(err.contains(reason), "{g}: {what}: {err}");
            eprintln!("{g}: {what} rejected: {err}");
            rejected += 1;
        };
        let p_one = pins(lang, &by("one_arm"));
        let p_both = pins(lang, &by("both_arms"));
        let literal = match g {
            "go" => "_ = \"if urgent {\"; {",
            "java" => "String h = \"if (urgent) {\"; {",
            "kotlin" | "scala" => "val h = \"if (urgent) {\"; if (true) {",
            "c" | "cpp" => "const char *h = \"if (urgent) {\"; {",
            "rust" => "let _h = \"if urgent {\"; {",
            "swift" => "let h = \"if urgent {\"; do {",
            _ => "var h = \"if (urgent)\";",
        };
        let (head, inactive, detached, clean, lookalike) = match g {
            "go" => (
                "if urgent {",
                "/* if urgent { */ {",
                "if urgent {}; {",
                "if urgent { /* ok */",
                "if urgent { _ = \"} else {\" // } else {",
            ),
            "java" => (
                "if (urgent) {",
                "/* if (urgent) { */ {",
                "if (urgent) {} {",
                "if (urgent) { /* ok */",
                "if (urgent) { String s = \"} else {\"; // } else {",
            ),
            "csharp" => (
                "if (urgent)",
                "/* if (urgent) */",
                "if (urgent) {}",
                "if (urgent) /* ok */",
                "if (urgent) // } else {",
            ),
            // Kotlin and Swift have no bare block: a brace alone opens a
            // lambda or closure, so a plain `if (true)` or `do` block stands in.
            "kotlin" => (
                "if (urgent) {",
                "/* if (urgent) { */ if (true) {",
                "if (urgent) {}; if (true) {",
                "if (urgent) { /* ok */",
                "if (urgent) { val s = \"} else {\"; // } else {",
            ),
            "scala" => (
                "if (urgent) {",
                "/* if (urgent) { */ if (true) {",
                "if (urgent) {}; if (true) {",
                "if (urgent) { /* ok */",
                "if (urgent) { val s = \"} else {\"; // } else {",
            ),
            "c" | "cpp" => (
                "if (urgent) {",
                "/* if (urgent) { */ {",
                "if (urgent) {} {",
                "if (urgent) { /* ok */",
                "if (urgent) { const char *s = \"} else {\"; // } else {",
            ),
            "rust" => (
                "if urgent {",
                "/* if urgent { */ {",
                "if urgent {} {",
                "if urgent { /* ok */",
                "if urgent { let _s = \"} else {\"; // } else {",
            ),
            "swift" => (
                "if urgent {",
                "/* if urgent { */ do {",
                "if urgent {}; do {",
                "if urgent { /* ok */",
                "if urgent { let s = \"} else {\"; // } else {",
            ),
            _ => panic!("foreign grammar {g}"),
        };

        // One arm: the header must be active and own the block of the call.
        reject(
            "inactive one_arm header",
            "one_arm",
            &[(head, inactive)],
            p_one,
            "0 active headers",
        );
        reject(
            "one_arm header in a literal",
            "one_arm",
            &[(head, literal)],
            p_one,
            "0 active headers",
        );
        reject(
            "detached one_arm body",
            "one_arm",
            &[(head, detached)],
            p_one,
            "outside",
        );
        accept("one_arm header with a comment", "one_arm", &[(head, clean)]);
        // A brace or else in a comment or literal closes nothing.
        accept("one_arm brace lookalikes", "one_arm", &[(head, lookalike)]);
        let as_else: Vec<_> = p_one
            .iter()
            .map(|x| match x.within {
                Some(Block::Head(h)) => Pin {
                    within: Some(Block::Else(h)),
                    ..*x
                },
                _ => *x,
            })
            .collect();
        reject(
            "else lookalike",
            "one_arm",
            &[(head, lookalike)],
            &as_else,
            "has no else",
        );
        reject(
            "else of an if without one",
            "one_arm",
            &[],
            &as_else,
            "has no else",
        );

        // Else: anchored to the block of its own if.
        let (else_from, else_detached, else_clean, else_inactive) = match g {
            "go" => (
                "} else {",
                "} else {}; {",
                "} else { /* ok */",
                "}; /* else */ {",
            ),
            "java" => (
                "} else {",
                "} else {} {",
                "} else { /* ok */",
                "} /* else */ {",
            ),
            "kotlin" | "scala" => (
                "} else {",
                "} else {}; if (true) {",
                "} else { /* ok */",
                "}; /* else */ if (true) {",
            ),
            "c" | "cpp" => (
                "} else {",
                "} else {} {",
                "} else { /* ok */",
                "} /* else */ {",
            ),
            "rust" => (
                "} else {",
                "} else {} {",
                "} else { /* ok */",
                "} /* else */ {",
            ),
            "swift" => (
                "} else {",
                "} else {}; do {",
                "} else { /* ok */",
                "}; /* else */ do {",
            ),
            _ => ("else", "else {}", "else /* ok */", "/* else */"),
        };
        // Only an `else` token may follow the block: not another statement
        // and not a longer identifier that starts with `else`.
        let not_else = match g {
            "go" => "}; {",
            "java" | "c" | "cpp" => "} ;;;; {",
            "kotlin" | "scala" => "}; if (true) {",
            "rust" => "}; {",
            "swift" => "}; do {",
            _ => ";;;;",
        };
        let mut labels = 0;
        for id in ["both_arms", "distinct_join"] {
            let p = pins(lang, &by(id));
            let cases = [
                ("detached else body", else_detached, "outside"),
                ("inactive else", else_inactive, "has no else"),
                ("statement in place of else", not_else, "has no else"),
            ];
            for (what, to, reason) in cases {
                reject(&format!("{what}, {id}"), id, &[(else_from, to)], p, reason);
            }
            // Go cannot place a label directly after the closing brace, and
            // Kotlin and Swift need a separator there. Rust uses an identifier
            // statement that starts with `else` in its place. The plain-text
            // rules below cover the identifier prefix for every grammar.
            let label = match g {
                "go" | "kotlin" | "scala" | "swift" => None,
                "java" | "c" | "cpp" => Some("} elsewhere: {"),
                "rust" => Some("} elsewhere; {"),
                _ => Some("elsewhere:"),
            };
            if let Some(label) = label {
                labels += 1;
                reject(
                    &format!("label lookalike of else, {id}"),
                    id,
                    &[(else_from, label)],
                    p,
                    "has no else",
                );
            }
            accept(
                &format!("else with a comment, {id}"),
                id,
                &[(else_from, else_clean)],
            );
            let first_as_else: Vec<_> = p
                .iter()
                .map(|x| match x.within {
                    Some(Block::Head(h)) => Pin {
                        within: Some(Block::Else(h)),
                        ..*x
                    },
                    _ => *x,
                })
                .collect();
            reject(
                &format!("then-arm checker owned by else, {id}"),
                id,
                &[],
                &first_as_else,
                "outside",
            );
        }
        let foreign_if: Vec<_> = pins(lang, &by("distinct_join"))
            .iter()
            .map(|x| match x.within {
                Some(Block::Else(_)) => Pin {
                    within: Some(Block::Else(head.trim_end_matches(" {"))),
                    ..*x
                },
                _ => *x,
            })
            .collect();
        reject(
            "else anchored to another entry's if",
            "distinct_join",
            &[],
            &foreign_if,
            "0 active headers",
        );

        // Ambiguous or braceless anchors fail explicitly.
        let ambiguous = match g {
            "go" => "auth.RequirePublisher(user, doc)",
            "java" | "kotlin" | "scala" | "swift" => "requirePublisher(user, doc)",
            "c" | "cpp" => "require_publisher(user, doc)",
            "rust" => "require_publisher(user, doc)",
            _ => "RequirePublisher(user, doc)",
        };
        let twice: Vec<_> = p_both
            .iter()
            .map(|x| match x.within {
                Some(_) => Pin {
                    within: Some(Block::Head(ambiguous)),
                    ..*x
                },
                _ => *x,
            })
            .collect();
        reject(
            "ambiguous header",
            "both_arms",
            &[],
            &twice,
            "2 active headers",
        );
        // A header is a whole token sequence, not a prefix of a longer name.
        let prefix: &'static str = match g {
            "go" | "rust" | "swift" => "if urg",
            _ => "if (urg",
        };
        let short: Vec<_> = p_one
            .iter()
            .map(|x| match x.within {
                Some(_) => Pin {
                    within: Some(Block::Head(prefix)),
                    ..*x
                },
                _ => *x,
            })
            .collect();
        reject(
            "header prefix of a longer name",
            "one_arm",
            &[],
            &short,
            "0 active headers",
        );
        let straight = by("straight");
        let braceless: Vec<_> = pins(lang, &straight)
            .iter()
            .map(|x| match x.role {
                Role::Guard => Pin {
                    within: Some(Block::Head(pins(lang, &straight).last().unwrap().callee)),
                    ..*x
                },
                _ => *x,
            })
            .collect();
        reject(
            "header without a brace",
            "straight",
            &[],
            &braceless,
            "opening brace",
        );

        // Loops: the terminal stays in the loop body.
        for id in ["stable_loop", "loop_rebound"] {
            let p = pins(lang, &by(id));
            let Some(Block::Head(h)) = p.iter().find_map(|x| x.within) else {
                panic!("{g}: {id} has no loop pin");
            };
            let (from, inactive, detached, clean) = if g == "csharp" {
                (
                    h.to_owned(),
                    format!("/* {h} */"),
                    format!("{h} {{}}"),
                    format!("{h} /* ok */"),
                )
            } else {
                let semi = if g == "go" { ";" } else { "" };
                let open = match g {
                    "kotlin" | "scala" => "; if (true) {",
                    "swift" => "; do {",
                    _ => " {",
                };
                let bare = open.trim_start_matches(';').trim_start();
                // Kotlin and Swift: a block comment that opens the line after
                // a call statement changes the parse, so the inactive header
                // follows the stand-in brace instead.
                let inactive = if matches!(g, "kotlin" | "scala" | "swift") {
                    format!("{bare} /* {h} {{ */")
                } else {
                    format!("/* {h} {{ */ {bare}")
                };
                (
                    format!("{h} {{"),
                    inactive,
                    format!("{h} {{}}{semi}{open}"),
                    format!("{h} {{ /* ok */"),
                )
            };
            reject(
                &format!("inactive {id} header"),
                id,
                &[(&from, &inactive)],
                p,
                "0 active headers",
            );
            reject(
                &format!("detached {id} body"),
                id,
                &[(&from, &detached)],
                p,
                "outside",
            );
            accept(
                &format!("{id} header with a comment"),
                id,
                &[(&from, &clean)],
            );
        }

        // Try blocks, where the grammar has them. Swift's is `do`.
        let try_word = if g == "swift" { "do" } else { "try" };
        let mut try_blocks = 0;
        for id in ["failure_exits", "failure_swallowed"] {
            let p = pins(lang, &by(id));
            if !p.iter().any(|x| x.within == Some(Block::Head(try_word))) {
                continue;
            }
            try_blocks += 1;
            let catch = if matches!(g, "java" | "kotlin" | "swift" | "cpp" | "scala") {
                let src =
                    &c.source[entry_extent(lang, &c.source, &by(id).entry, 0..c.source.len())
                        .unwrap()
                        .1];
                let at = src.find("} catch").unwrap();
                src[at..at + src[at..].find('\n').unwrap()].to_owned()
            } else {
                "catch (AccessDeniedException)".to_owned()
            };
            let own = |v: &[(&str, String)]| -> Vec<(String, String)> {
                v.iter()
                    .map(|(x, y)| ((*x).to_owned(), y.clone()))
                    .collect()
            };
            let inner = catch
                .strip_prefix("} ")
                .and_then(|x| x.strip_suffix(" {"))
                .unwrap_or_default()
                .to_owned();
            // Kotlin and Swift stand in `if (true)` or `if true` blocks for a
            // bare block, as above.
            let (try_head, inactive, detached, clean, fin) = match g {
                "java" => (
                    "try {",
                    own(&[
                        ("try {", "/* try */ {".to_owned()),
                        (&catch, format!("}} /* {inner} */ {{")),
                    ]),
                    own(&[
                        ("try {", "try {} finally {} {".to_owned()),
                        (&catch, "} {".to_owned()),
                    ]),
                    "try { /* ok */",
                    own(&[
                        ("try {", "try {} finally {".to_owned()),
                        (&catch, "} /* } catch */ {".to_owned()),
                    ]),
                ),
                "kotlin" => (
                    "try {",
                    own(&[
                        ("try {", "/* try */ if (true) {".to_owned()),
                        (&catch, format!("}}; /* {inner} */ if (true) {{")),
                    ]),
                    own(&[
                        ("try {", "try {} finally {}; if (true) {".to_owned()),
                        (&catch, "}; if (true) {".to_owned()),
                    ]),
                    "try { /* ok */",
                    own(&[
                        ("try {", "try {} finally {".to_owned()),
                        (&catch, "}; /* } catch */ if (true) {".to_owned()),
                    ]),
                ),
                // Scala catch blocks hold case clauses, so a `match` on a
                // stand-in value keeps them in a valid expression.
                "scala" => (
                    "try {",
                    own(&[
                        ("try {", "/* try */ if (true) {".to_owned()),
                        (&catch, format!("}}; /* {inner} */ null match {{")),
                    ]),
                    own(&[
                        ("try {", "try {} finally {}; if (true) {".to_owned()),
                        (&catch, "}; null match {".to_owned()),
                    ]),
                    "try { /* ok */",
                    own(&[
                        ("try {", "try {} finally {".to_owned()),
                        (&catch, "}; /* } catch */ null match {".to_owned()),
                    ]),
                ),
                // No finally: the checker moves into a catch-all handler
                // instead. The catch first: the new `try` text has a catch.
                "cpp" => (
                    "try {",
                    own(&[
                        ("try {", "/* try */ {".to_owned()),
                        (&catch, format!("}} /* {inner} */ {{")),
                    ]),
                    own(&[
                        (&catch, "} {".to_owned()),
                        ("try {", "try {} catch (...) {} {".to_owned()),
                    ]),
                    "try { /* ok */",
                    own(&[
                        (&catch, "} /* } catch */ {".to_owned()),
                        ("try {", "try {} catch (...) {".to_owned()),
                    ]),
                ),
                // No finally: the checker moves into the catch block instead.
                "swift" => (
                    "do {",
                    own(&[
                        ("do {", "/* do */ if true {".to_owned()),
                        (&catch, format!("}}; /* {inner} */ if true {{")),
                    ]),
                    // The catch first: the new `do` text has a catch of its own.
                    own(&[
                        (&catch, "}; if true {".to_owned()),
                        ("do {", "do {} catch {}; if true {".to_owned()),
                    ]),
                    "do { /* ok */",
                    own(&[
                        (&catch, "}; /* } catch */ if true {".to_owned()),
                        ("do {", "do {} catch {".to_owned()),
                    ]),
                ),
                _ => (
                    "try",
                    own(&[
                        ("try", "/* try */".to_owned()),
                        (&catch, format!("/* {catch} */")),
                    ]),
                    own(&[
                        ("try", "try {} finally {}".to_owned()),
                        (&catch, String::new()),
                    ]),
                    "try /* ok */",
                    own(&[
                        ("try", "try {} finally".to_owned()),
                        (&catch, "/* } catch */".to_owned()),
                    ]),
                ),
            };
            let borrow = |v: &[(String, String)]| -> Vec<(String, String)> { v.to_vec() };
            let (i, d, f) = (borrow(&inactive), borrow(&detached), borrow(&fin));
            let i: Vec<(&str, &str)> = i.iter().map(|(x, y)| (x.as_str(), y.as_str())).collect();
            let d: Vec<(&str, &str)> = d.iter().map(|(x, y)| (x.as_str(), y.as_str())).collect();
            let f: Vec<(&str, &str)> = f.iter().map(|(x, y)| (x.as_str(), y.as_str())).collect();
            reject(&format!("inactive {id} try"), id, &i, p, "0 active headers");
            reject(&format!("detached {id} try"), id, &d, p, "outside");
            // The checker moved into a finally (Swift: catch) block, the old
            // catch in a comment.
            reject(&format!("{id} checker in finally"), id, &f, p, "outside");
            accept(
                &format!("{id} try with a comment"),
                id,
                &[(try_head, clean)],
            );
        }

        eprintln!(
            "{g}: branch extents rejected {rejected} accepted {accepted} labels {labels} tries {try_blocks}"
        );
        let want_tries = match g {
            "go" | "rust" | "c" => 0,
            "swift" => 1,
            _ => 2,
        };
        assert_eq!(try_blocks, want_tries, "{g}");
        assert_eq!(
            labels,
            usize::from(!matches!(g, "go" | "kotlin" | "scala" | "swift")) * 2,
            "{g}"
        );
        // One arm 5, two else entries 8 or 10, foreign anchor 1, header
        // rules 3, loops 4, and three rejections per try block.
        assert_eq!(rejected, 21 + labels + 3 * try_blocks, "{g}");
        assert_eq!(accepted, 6 + try_blocks, "{g}");
        if FIRST_WAVE.contains(&g) {
            first[0] += rejected;
            first[1] += accepted;
        }
        if BEFORE_WAVE_2A.contains(&g) {
            before[0] += rejected;
            before[1] += accepted;
        }
        totals[0] += rejected;
        totals[1] += accepted;
    }
    assert_eq!(first, [21 + 29 + 29, 6 + 8 + 8]);
    assert_eq!(before, [21 + 29 + 29 + 27 + 23 + 24, 6 + 8 + 8 + 8 + 6 + 7]);
    // C, C++ and Scala: 23, 29 and 27 rejected; 6, 8 and 8 accepted.
    assert_eq!(
        totals,
        [
            21 + 29 + 29 + 27 + 23 + 24 + 23 + 29 + 27,
            6 + 8 + 8 + 8 + 6 + 7 + 6 + 8 + 8
        ]
    );
}

/// Block extents on plain text, for limits the corpus cannot show: a block
/// that leaves its entry, and the exact else and header token rules.
fn block_extent_rules() {
    let src = "if x {a()} else {b()} if xy {c()}";
    let all = 0..src.len();
    let at = |s: &str| src.find(s).unwrap();
    assert_eq!(
        block(src, all.clone(), Block::Head("if x")),
        Ok(at("{a")..at(" else"))
    );
    assert_eq!(
        block(src, all.clone(), Block::Else("if x")),
        Ok(at("{b")..at(" if xy"))
    );
    let cut = 0..at("b()");
    let err = block(src, cut, Block::Else("if x")).unwrap_err();
    assert!(err.contains("leaves the entry"), "{err}");
    let err = block("if xy {c()}", 0..11, Block::Head("if x")).unwrap_err();
    assert!(err.contains("0 active headers"), "{err}");
    for (text, reason) in [
        ("if x {a()} elsewhere {b()}", "has no else"),
        ("if x {a()} ;;;; {b()}", "has no else"),
        ("if x {a()} /* else */ {b()}", "has no else"),
        ("if x {a()} \"else\" {b()}", "has no else"),
        ("if x {a()} else if y {b()}", "opening brace"),
        ("if x {a()} else // {\n b()", "opening brace"),
        ("if x a() {b()}", "opening brace"),
        ("if x {a()} if x {b()}", "2 active headers"),
    ] {
        let err = block(text, 0..text.len(), Block::Else("if x")).unwrap_err();
        assert!(err.contains(reason), "{text:?}: {err}");
    }
    let text = "if x /* { */ // {\n {a(\"}\")} else /* } */ {b('}')}";
    let r = block(text, 0..text.len(), Block::Else("if x")).unwrap();
    assert_eq!(&text[r], "{b('}')}");
}
