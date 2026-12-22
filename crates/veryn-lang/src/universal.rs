//! Syntax inventory only. Names and qualifiers are observations, never resolved bindings.
mod ktglue;
mod pylayout;
mod registry;
mod syntax;
mod terminators;
mod walk;

use crate::frontend;
pub use crate::prescan::{MAX_BYTES, MAX_DEPTH};
pub use registry::{Grammar, PARSER_VERSION, REGISTRY, SourceKind, classify};
use std::{
    ops::{ControlFlow, Range},
    time::Instant,
};
use tree_sitter::{ParseOptions, Parser, Tree};
use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SemanticKey, SiteKey},
};

pub const MAX_NODES: usize = 200_000;
pub const MAX_PROGRESS_CHECKS: usize = 100_000;
/// Bound the aggregate cost of duplicating paths and qualified names.
pub const MAX_KEY_BYTES: usize = 8 * 1024 * 1024;

/// A physical position in the original source buffer.
///
/// In this Ruby example, `é😀` occupies six bytes and `ab` occupies two.
/// The observed call starts four bytes farther along the UTF-8 line.
///
/// ```
/// use veryn_core::id::RepoPath;
/// use veryn_lang::universal::{Grammar, index};
///
/// let path = RepoPath::new("palette.rb").unwrap();
/// for label in ["é😀", "ab"] {
///     let prefix = format!("  label = \"{label}\"; ");
///     let source = format!("def draw\n{prefix}paint(7)\nend\n");
///     let syntax = index(Grammar::Ruby, &path, source.as_bytes()).unwrap();
///     let call = &syntax.calls[0];
///     assert_eq!(&source.as_bytes()[call.span.clone()], b"paint(7)");
///     assert_eq!(call.location.offset, source.find("paint(7)").unwrap());
///     assert_eq!(call.location.line, 2);
///     assert_eq!(call.location.column, prefix.len() + 1);
///     if !label.is_ascii() {
///         assert_ne!(call.location.column, prefix.chars().count() + 1);
///     }
/// }
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Location {
    /// Zero-based byte offset from the start of the original buffer.
    pub offset: usize,
    /// One-based physical line number.
    pub line: usize,
    /// One-based UTF-8 byte column.
    pub column: usize,
}
/// A definition observed in the source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Definition {
    pub key: SemanticKey,
    /// Start of the name token when available, otherwise the start of the definition node.
    pub location: Location,
    /// Half-open byte range of the entire definition node in the original source.
    pub span: Range<usize>,
}
/// A call observed in the source.
///
/// In this Ruby call, the name starts at `paint`. Slicing from that position
/// would omit the receiver and the dot. Use the span for the whole call.
///
/// ```
/// use veryn_core::id::RepoPath;
/// use veryn_lang::universal::{Grammar, index};
///
/// let path = RepoPath::new("palette.rb").unwrap();
/// let source = "def draw\n  brush.paint(7)\nend\n";
/// let syntax = index(Grammar::Ruby, &path, source.as_bytes()).unwrap();
///
/// let definition = &syntax.definitions[0];
/// let name = definition.location.offset;
/// assert_eq!(&source[definition.span.clone()], "def draw\n  brush.paint(7)\nend");
/// assert_eq!(&source[name..name + "draw".len()], "draw");
///
/// let call = &syntax.calls[0];
/// let target = call.location.offset;
/// assert_eq!(&source[call.span.clone()], "brush.paint(7)");
/// assert_eq!(&source[target..target + "paint".len()], "paint");
/// assert_eq!(&source[target..call.span.end], "paint(7)");
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Call {
    pub key: SiteKey,
    /// None denotes a dynamic target. No name is inferred from its arguments.
    pub name: Option<String>,
    /// Simple syntactic receiver, if available.
    pub qualifier: Option<String>,
    /// Start of the name token when available, otherwise the start of the callee expression.
    pub location: Location,
    /// Half-open byte range of the entire call node in the original source.
    pub span: Range<usize>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SuppressedCall {
    pub call: Call,
    pub cause: UnknownCause,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Diagnostic {
    pub cause: UnknownCause,
    pub location: Location,
}
#[derive(Clone, Eq, PartialEq)]
pub struct SyntaxIndex {
    pub grammar: Grammar,
    pub module: SemanticKey,
    pub definitions: Vec<Definition>,
    pub calls: Vec<Call>,
    /// Located observations only. Never participate in resolution or lowering.
    pub suppressed_calls: Vec<SuppressedCall>,
    pub diagnostics: Vec<Diagnostic>,
    pub complete: bool,
}

// Keep existing frontend snapshots stable when there are no extra observations.
impl std::fmt::Debug for SyntaxIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut index = f.debug_struct("SyntaxIndex");
        index
            .field("grammar", &self.grammar)
            .field("module", &self.module)
            .field("definitions", &self.definitions)
            .field("calls", &self.calls);
        if !self.suppressed_calls.is_empty() {
            index.field("suppressed_calls", &self.suppressed_calls);
        }
        index
            .field("diagnostics", &self.diagnostics)
            .field("complete", &self.complete)
            .finish()
    }
}

pub type Outcome = Result<SyntaxIndex, UnknownCause>;

pub fn index(grammar: Grammar, path: &RepoPath, bytes: &[u8]) -> Outcome {
    index_batch(&[(grammar, path, bytes)])
        .pop()
        .unwrap_or(Err(UnknownCause::FrontendPanic))
}

pub fn index_batch(files: &[(Grammar, &RepoPath, &[u8])]) -> Vec<Outcome> {
    with_index(files, |index, _| index)
}

pub(crate) fn with_index<T: Send>(
    files: &[(Grammar, &RepoPath, &[u8])],
    finish: impl FnMut(SyntaxIndex, tree_sitter::Node<'_>) -> T + Send,
) -> Vec<Result<T, UnknownCause>> {
    batch(files, parse, finish)
}

pub(crate) fn batch<T: Send>(
    files: &[(Grammar, &RepoPath, &[u8])],
    mut parser: impl FnMut(Grammar, &[u8]) -> Result<Tree, UnknownCause> + Send,
    mut finish: impl FnMut(SyntaxIndex, tree_sitter::Node<'_>) -> T + Send,
) -> Vec<Result<T, UnknownCause>> {
    let inputs: Vec<_> = files
        .iter()
        .map(|&(_, path, bytes)| (path, bytes))
        .collect();
    let mut grammars = files.iter().map(|f| f.0);
    frontend::worker(&inputs, move |path, bytes| {
        let grammar = grammars.next().ok_or(UnknownCause::FrontendPanic)?;
        let text = check(bytes)?;
        let tree = parser(grammar, bytes)?;
        let root = tree.root_node();
        let index = walk::collect(grammar, path, text, root)?;
        Ok(finish(index, root))
    })
}

// Tree-sitter uses a heap stack. Bound delimiter nesting conservatively even
// inside literals, then count actual CST depth and nodes independently.
pub(crate) fn check(bytes: &[u8]) -> Result<&str, UnknownCause> {
    if bytes.len() > MAX_BYTES {
        return Err(UnknownCause::SkippedFile);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| UnknownCause::SkippedFile)?;
    let mut depth = 0usize;
    for b in bytes {
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth > MAX_DEPTH {
            return Err(UnknownCause::DepthCap);
        }
    }
    Ok(text)
}

pub(crate) fn parse(grammar: Grammar, bytes: &[u8]) -> Result<Tree, UnknownCause> {
    parse_until(grammar, bytes, None)
}

/// A deadline makes the result depend on the speed of the machine, so nothing that
/// supports a proof may set one. Reaching it is [`UnknownCause::Timeout`].
pub(crate) fn parse_until(
    grammar: Grammar,
    bytes: &[u8],
    deadline: Option<Instant>,
) -> Result<Tree, UnknownCause> {
    if terminators::unsupported(grammar, bytes) {
        return Err(UnknownCause::ParseError);
    }
    let mut parser = Parser::new();
    parser
        .set_language(&grammar.language())
        .map_err(|_| UnknownCause::UnsupportedConstruct)?;
    let mut checks = 0;
    let mut late = false;
    let mut limit = |_: &tree_sitter::ParseState| {
        checks += 1;
        late = deadline.is_some_and(|at| Instant::now() >= at);
        if late || checks > MAX_PROGRESS_CHECKS {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let options = ParseOptions::new().progress_callback(&mut limit);
    let parsed = parser.parse_with_options(
        &mut |offset, _| bytes.get(offset..).unwrap_or_default(),
        None,
        Some(options),
    );
    let tree = parsed.ok_or(if late {
        UnknownCause::Timeout
    } else {
        UnknownCause::BudgetExceeded
    })?;
    if grammar == Grammar::Python && !pylayout::valid(&tree, bytes) {
        return Err(UnknownCause::ParseError);
    }
    if grammar == Grammar::Kotlin && ktglue::glued(&tree, bytes) {
        return Err(UnknownCause::ParseError);
    }
    Ok(tree)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_passed_deadline_stops_the_parser() {
        let text = "f(1)\n".repeat(20_000);
        let parse = |at| parse_until(Grammar::Python, text.as_bytes(), at).map(|_| ());
        assert_eq!(parse(Some(Instant::now())), Err(UnknownCause::Timeout));
        assert_eq!(parse(None), Ok(()));
    }
    #[test]
    fn caps_precede_dispatch_and_worker_survives_panic() {
        let p = RepoPath::new("sample.py").unwrap();
        let mut entered = Vec::new();
        let results = batch(
            &[
                (Grammar::Java, &p, &vec![b' '; MAX_BYTES + 1]),
                (Grammar::Go, &p, &vec![b'('; MAX_DEPTH + 1]),
                (Grammar::Rust, &p, &[255]),
                (Grammar::Lua, &p, b""),
                (Grammar::Python, &p, b"ok()"),
            ],
            |g, b| {
                entered.push(g);
                assert_ne!(g, Grammar::Lua);
                parse(g, b)
            },
            |index, _| index,
        );
        assert_eq!(entered, [Grammar::Lua, Grammar::Python]);
        assert_eq!(
            results[..4],
            [
                Err(UnknownCause::SkippedFile),
                Err(UnknownCause::DepthCap),
                Err(UnknownCause::SkippedFile),
                Err(UnknownCause::FrontendPanic)
            ]
        );
        assert_eq!(
            results[4].as_ref().unwrap().calls[0].name.as_deref(),
            Some("ok")
        );
    }
}
