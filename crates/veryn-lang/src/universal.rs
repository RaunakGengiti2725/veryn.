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
    cell::Cell,
    ops::{ControlFlow, Range},
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};
use tree_sitter::{ParseOptions, Parser, Tree};
use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SemanticKey, SiteKey},
};

pub const MAX_NODES: usize = 200_000;
pub const MAX_PROGRESS_CHECKS: usize = 100_000;
/// Text for one request of the lexer. It may look ahead from every place, often to the end
/// of the file, and the parser counts no operation for that.
const PIECE: usize = 1024;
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
    parse_within(grammar, bytes, MAX_PROGRESS_CHECKS, None, None)
}

/// The end of a run, and whether it stopped any work.
pub(crate) struct Deadline {
    at: Option<Instant>,
    missed: AtomicBool,
}

impl Deadline {
    pub(crate) fn new(at: Option<Instant>) -> Self {
        Self {
            at,
            missed: AtomicBool::new(false),
        }
    }

    /// Whoever gets the error has to give up its work.
    pub(crate) fn check(&self) -> Result<(), UnknownCause> {
        if self.at.is_some_and(|at| Instant::now() >= at) {
            self.missed.store(true, Ordering::Relaxed);
            return Err(UnknownCause::Timeout);
        }
        Ok(())
    }

    pub(crate) fn missed(&self) -> bool {
        self.missed.load(Ordering::Relaxed)
    }
}

/// Gives up when the parser asks to go on more than `steps` times, or for a piece of the
/// text more than `reads` times. Both are counted and not timed, so the answer depends on
/// the text and never on the machine. Without `reads` the lexer gets all the text at once.
///
/// A deadline makes the answer depend on the machine as well, so nothing that supports a
/// proof may set one. Reaching it is [`UnknownCause::Timeout`].
pub(crate) fn parse_within(
    grammar: Grammar,
    bytes: &[u8],
    steps: usize,
    reads: Option<usize>,
    deadline: Option<&Deadline>,
) -> Result<Tree, UnknownCause> {
    if terminators::unsupported(grammar, bytes) {
        return Err(UnknownCause::ParseError);
    }
    // For half a character the parser asks again, and it reads the answer without a look at
    // its length. So a piece holds whole characters, which only valid text has.
    if reads.is_some() && std::str::from_utf8(bytes).is_err() {
        return Err(UnknownCause::SkippedFile);
    }
    let mut parser = Parser::new();
    parser
        .set_language(&grammar.language())
        .map_err(|_| UnknownCause::UnsupportedConstruct)?;
    // The first reason to give up stays. The parser may ask again before it ends.
    let stop = Cell::new(None);
    let go_on = |within: bool| {
        if stop.get().is_none() {
            stop.set(if within {
                deadline.and_then(|deadline| deadline.check().err())
            } else {
                Some(UnknownCause::BudgetExceeded)
            });
        }
        stop.get().is_none()
    };
    let mut checks = 0;
    let mut limit = |_: &tree_sitter::ParseState| {
        checks += 1;
        if go_on(checks <= steps) {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    };
    let mut requests = 0;
    let mut input = |offset: usize, _: tree_sitter::Point| {
        let rest = bytes.get(offset..).unwrap_or_default();
        let Some(reads) = reads else { return rest };
        requests += 1;
        if !go_on(requests <= reads) {
            return Default::default();
        }
        let end = (PIECE..rest.len()).find(|&at| rest[at] & 0xc0 != 0x80);
        &rest[..end.unwrap_or(rest.len())]
    };
    let options = ParseOptions::new().progress_callback(&mut limit);
    let parsed = parser.parse_with_options(&mut input, None, Some(options));
    // No more text looks like the end of the file, so there can be a tree of a part of it.
    if let Some(cause) = stop.get() {
        return Err(cause);
    }
    let tree = parsed.ok_or(UnknownCause::BudgetExceeded)?;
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
    /// Every node, so that two trees are equal only if they say the same.
    fn nodes(tree: &Tree) -> Vec<(u16, Range<usize>)> {
        let mut found = Vec::new();
        let mut open = vec![tree.root_node()];
        while let Some(node) = open.pop() {
            found.push((node.kind_id(), node.byte_range()));
            open.extend(node.children(&mut node.walk()));
        }
        found
    }
    #[test]
    fn the_work_of_a_parse_depends_on_the_text_and_not_on_the_machine() {
        // Counted on macOS. Linux has to agree, and so has a machine under load.
        for (grammar, line, steps, reads) in [
            (Grammar::Go, "var _ = f(1)\n", 801, 33),
            (Grammar::Python, "f(1)\n", 501, 17),
            (Grammar::Rust, "const _: A = f(1);\n", 721, 65),
            (Grammar::Typescript, "f(1);\n", 541, 19),
            // The lexer follows each of these quotes to the end of the text.
            (Grammar::Rust, "r#\" ", 121, 10_845),
        ] {
            let text = line.repeat(2_000);
            let parse = |steps, reads| {
                parse_within(grammar, text.as_bytes(), steps, Some(reads), None).map(|_| ())
            };
            std::thread::scope(|scope| {
                for _ in 0..4 {
                    scope.spawn(|| {
                        // No parse inherits the work of the one before it.
                        for _ in 0..2 {
                            assert_eq!(parse(steps, reads), Ok(()), "{grammar:?}");
                            for less in [parse(steps - 1, reads), parse(steps, reads - 1)] {
                                assert_eq!(less, Err(UnknownCause::BudgetExceeded), "{grammar:?}");
                            }
                        }
                    });
                }
            });
        }
    }
    #[test]
    fn a_part_of_a_text_is_never_taken_for_all_of_it() {
        for &grammar in REGISTRY {
            let line = "a = \"\u{e9}\u{1f600}\" // \u{e9}\n";
            let text = line.repeat(4 * PIECE / line.len());
            // Some piece would end inside a character.
            assert!((1..4).any(|i| !text.is_char_boundary(i * PIECE)));
            let parse = |reads| {
                parse_within(grammar, text.as_bytes(), MAX_PROGRESS_CHECKS, reads, None)
                    .map(|tree| nodes(&tree))
            };
            let enough = (0..1_000)
                .find(|&reads| parse(Some(reads)) != Err(UnknownCause::BudgetExceeded))
                .unwrap();
            assert!(enough > text.len() / PIECE, "{grammar:?}");
            assert_eq!(parse(Some(enough)), parse(None), "{grammar:?}");
        }
        let half = parse_within(Grammar::Go, b"\"\xe2", 1, Some(1), None).map(|_| ());
        assert_eq!(half, Err(UnknownCause::SkippedFile));
    }
    #[test]
    fn a_passed_deadline_stops_the_parser_and_is_remembered() {
        let now = Instant::now();
        let later = now.checked_add(std::time::Duration::from_secs(3_600));
        // Without a limit for reads only a step can see the deadline, and one line is too
        // short for a step.
        for (lines, steps, reads) in [(20_000, 0, None), (1, MAX_PROGRESS_CHECKS, Some(0))] {
            let text = "f(1)\n".repeat(lines);
            let parse = |at, steps, reads| {
                let deadline = Deadline::new(at);
                let end = parse_within(
                    Grammar::Python,
                    text.as_bytes(),
                    steps,
                    reads,
                    Some(&deadline),
                );
                (end.map(|_| ()), deadline.missed())
            };
            let enough = reads.map(|_| 100);
            let late = (Err(UnknownCause::Timeout), true);
            assert_eq!(parse(Some(now), MAX_PROGRESS_CHECKS, enough), late);
            for at in [None, later] {
                assert_eq!(parse(at, MAX_PROGRESS_CHECKS, enough), (Ok(()), false));
                // A limit is no deadline.
                let limit = (Err(UnknownCause::BudgetExceeded), false);
                assert_eq!(parse(at, steps, reads), limit);
            }
        }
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
