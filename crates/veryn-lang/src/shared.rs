//! Shared syntax operations. Mapping describes containment and operands only.
//! It neither resolves bindings nor implies execution or a verdict.
mod adapters;
mod admission;
pub mod lower;
mod rules;
pub mod scope;
mod walk;

use crate::{
    frontend,
    universal::{self, Grammar, Location, SyntaxIndex},
};
pub use adapters::{Adapter, Hook, Order, adapter, validate_adapter};
pub use rules::{Field, Rule, rules, validate};
use std::ops::Range;
use veryn_core::{evidence::UnknownCause, id::RepoPath};

pub const VERSION: &str = "1";
/// Includes anonymous tokens. Each node produces at most one record and
/// one parent edge. Identities reference the already bounded syntax index.
pub const MAX_MAPPING_NODES: usize = 32_768;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Module,
    Function,
    Parameters,
    Block,
    Name,
    Literal,
    Assign,
    Member,
    Call,
    Arguments,
    Conditional,
    /// Adapter dispatch only. The walker specializes it from the operator token.
    ShortCircuit,
    /// Adapter dispatch only. The walker specializes it from the operator token.
    LogicalAssign,
    AndAssign,
    OrAssign,
    NullishAssign,
    And,
    Or,
    Nullish,
    Try,
    Handler,
    Throw,
    Await,
    Subscript,
    Not,
    Return,
    Loop,
    Break,
    Continue,
    Transparent,
    Trivia,
    Unsupported,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Finalizer,
    Handler,
    ExceptionType,
    Binding,
    Cause,
    Root,
    Statement,
    Name,
    Parameter,
    Parameters,
    Body,
    Target,
    Value,
    Receiver,
    Property,
    Callee,
    Arguments,
    Argument,
    Left,
    Right,
    Test,
    Then,
    Else,
    Iterable,
    Initializer,
    Increment,
    Token,
    Other,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Operation {
    pub kind: Kind,
    pub syntax: String,
    pub span: Range<usize>,
    pub location: Location,
    /// Index in operations. Parents precede their children.
    pub parent: Option<usize>,
    pub role: Role,
    /// Index in index.definitions, or None for the module.
    pub owner: Option<usize>,
    /// Index in index.calls, including unresolved invocations.
    pub call: Option<usize>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Unsupported {
    pub cause: UnknownCause,
    pub syntax: String,
    pub location: Location,
    pub span: Range<usize>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MappedUnit {
    pub index: SyntaxIndex,
    pub grammar_version: &'static str,
    pub mapping_version: Option<&'static str>,
    pub complete: bool,
    pub operations: Vec<Operation>,
    /// Postorder operation indices. Operands precede their consumer, including
    /// nested callees and arguments. This is not a control-flow trace.
    pub operand_order: Vec<usize>,
    pub unsupported: Vec<Unsupported>,
}
pub type Outcome = Result<MappedUnit, UnknownCause>;

pub fn map(grammar: Grammar, path: &RepoPath, bytes: &[u8]) -> Outcome {
    map_batch(&[(grammar, path, bytes)])
        .pop()
        .unwrap_or(Err(UnknownCause::FrontendPanic))
}

pub fn map_batch(files: &[(Grammar, &RepoPath, &[u8])]) -> Vec<Outcome> {
    universal::with_index(files, finish)
}

fn finish(index: SyntaxIndex, root: tree_sitter::Node<'_>) -> MappedUnit {
    finish_with(index, root, walk::collect)
}

fn finish_with<'a>(
    index: SyntaxIndex,
    root: tree_sitter::Node<'a>,
    collect: impl FnOnce(&SyntaxIndex, tree_sitter::Node<'a>) -> Result<walk::Output, UnknownCause>,
) -> MappedUnit {
    let grammar = index.grammar;
    let mapping_version = rules(grammar).map(|_| VERSION);
    let mapped = frontend::recover(|| collect(&index, root));
    let (operations, operand_order, unsupported) = match mapped {
        Ok(data) => data,
        Err(cause) => (vec![], vec![], vec![walk::diagnostic(root, cause)]),
    };
    MappedUnit {
        complete: index.complete && unsupported.is_empty() && mapping_version.is_some(),
        index,
        grammar_version: grammar.version(),
        mapping_version,
        operations,
        operand_order,
        unsupported,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_adapter_preserves_index() {
        let path = RepoPath::new("input.swift").unwrap();
        let bytes = b"run()";
        let expected = universal::index(Grammar::Swift, &path, bytes).unwrap();
        assert!(expected.complete);
        let files = [(Grammar::Swift, &path, bytes.as_slice())];
        let result = universal::with_index(&files, |index, root| {
            finish_with(index, root, |_, _| Err(UnknownCause::UnsupportedConstruct))
        });
        let failed = result[0].as_ref().unwrap();
        assert_eq!(failed.index, expected);
        assert!(!failed.complete);
        assert!(failed.operations.is_empty());
        assert!(failed.operand_order.is_empty());
        assert_eq!(failed.unsupported.len(), 1);
        let gap = &failed.unsupported[0];
        assert_eq!(gap.cause, UnknownCause::UnsupportedConstruct);
        assert_eq!(gap.syntax, "source_file");
        assert_eq!(gap.span, 0..bytes.len());
        assert_eq!(gap.location.offset, 0);
    }

    #[test]
    fn shared_mapping_panic_keeps_index_and_diagnostics() {
        let p = RepoPath::new("input").unwrap();
        let bytes = b"ok()\nbroken(";
        let expected = universal::index(Grammar::Python, &p, bytes).unwrap();
        let files = [
            (Grammar::Python, &p, bytes.as_slice()),
            (Grammar::Tsx, &p, b"next()"),
        ];
        let result = universal::with_index(&files, |index, root| {
            if index.grammar == Grammar::Python {
                finish_with(index, root, |_, _| panic!("synthetic mapper failure"))
            } else {
                finish(index, root)
            }
        });
        let failed = result[0].as_ref().unwrap();
        assert!(!failed.complete);
        assert_eq!(failed.index, expected);
        assert!(!failed.index.diagnostics.is_empty());
        assert_eq!(failed.unsupported[0].cause, UnknownCause::FrontendPanic);
        assert!(result[1].as_ref().unwrap().complete);
    }

    #[test]
    fn shared_parse_once_and_skip_rejected_inputs() {
        let p = RepoPath::new("input").unwrap();
        let mut parses = vec![];
        let files = [
            (Grammar::Tsx, &p, b"const a=<div/>;".as_slice()),
            (Grammar::Python, &p, &[0xff]),
            (
                Grammar::Typescript,
                &p,
                &vec![b'('; universal::MAX_DEPTH + 1],
            ),
            (Grammar::Python, &p, &vec![b' '; universal::MAX_BYTES + 1]),
            (Grammar::Python, &p, b"go()"),
        ];
        let result = universal::batch(
            &files,
            |g, b| {
                parses.push(g);
                universal::parse(g, b)
            },
            finish,
        );
        assert_eq!(parses, [Grammar::Tsx, Grammar::Python]);
        assert_eq!(result, map_batch(&files));
        assert_eq!(result[4].as_ref().unwrap().index.calls.len(), 1);
    }
}
