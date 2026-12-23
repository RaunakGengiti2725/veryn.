//! Named declarations of one file, and what happened to them between two versions.

use super::{Change, Symbol, SymbolsState, count};
use crate::universal::{self, Deadline, Grammar, SyntaxIndex};
use std::{collections::BTreeMap, ops::Range};
use tree_sitter::Node;
use veryn_core::{evidence::UnknownCause, id::RepoPath};

pub(crate) struct Declaration {
    pub(crate) name: String,
    pub(crate) kind: &'static str,
    pub(crate) line: u32,
    pub(crate) span: Range<usize>,
}

type File<'a> = Option<(&'a RepoPath, &'a str)>;

/// Symbols that were added, deleted or whose own bytes differ.
pub(super) fn compare(
    grammar: Grammar,
    base: File<'_>,
    head: File<'_>,
    deadline: &Deadline,
) -> Result<(Vec<Symbol>, SymbolsState), UnknownCause> {
    let mut state = SymbolsState::Read;
    let mut sides = [vec![], vec![]];
    for (side, file) in sides.iter_mut().zip([base, head]) {
        let Some((path, text)) = file else { continue };
        let read = universal::batch(
            &[(grammar, path, text.as_bytes())],
            |grammar, bytes| super::parse(grammar, bytes, deadline),
            |index, root| {
                let broken = index
                    .diagnostics
                    .iter()
                    .any(|d| d.cause == UnknownCause::ParseError);
                let partial = !index.complete;
                (declarations(grammar, &index, root, text), broken, partial)
            },
        )
        .pop();
        // A comparison with an unread side would call every symbol new.
        let (found, broken, partial) = read.unwrap_or(Err(UnknownCause::FrontendPanic))?;
        if broken {
            return Err(UnknownCause::ParseError);
        }
        if partial {
            state = SymbolsState::Partial;
        }
        *side = found;
    }
    let texts = [base, head].map(|file| file.map_or("", |(_, text)| text));
    Ok((changes(&sides, texts), state))
}

/// The line of the last character of a declaration. The span of some grammars also holds
/// the blank lines behind it. `breaks` are the places of all line breaks.
fn end_line(text: &str, breaks: &[usize], span: &Range<usize>) -> u32 {
    let end = span.start + text[span.clone()].trim_end().len();
    count(breaks.partition_point(|&b| b < end) + 1)
}

fn changes(sides: &[Vec<Declaration>; 2], texts: [&str; 2]) -> Vec<Symbol> {
    let breaks = texts.map(|text| text.match_indices('\n').map(|(i, _)| i).collect::<Vec<_>>());
    let end = |s: usize, d: &Declaration| end_line(texts[s], &breaks[s], &d.span);
    let mut groups = BTreeMap::<(&str, &str), [Vec<&Declaration>; 2]>::new();
    for (s, side) in sides.iter().enumerate() {
        for symbol in side {
            groups.entry((&symbol.name, symbol.kind)).or_default()[s].push(symbol);
        }
    }
    let mut symbols = Vec::new();
    for ((name, kind), [mut old, mut new]) in groups {
        // Take out equal ones first, so that one new overload does not mark all others.
        old.retain(|a| {
            let text = &texts[0][a.span.clone()];
            let equal = new.iter().position(|b| texts[1][b.span.clone()] == *text);
            equal.map(|i| new.remove(i)).is_none()
        });
        for i in 0..old.len().max(new.len()) {
            let (a, b) = (old.get(i), new.get(i));
            symbols.push(Symbol {
                base_end_line: a.map(|d| end(0, d)),
                base_line: a.map(|s| s.line),
                change: match (a, b) {
                    (Some(_), Some(_)) => Change::Modified,
                    (Some(_), None) => Change::Deleted,
                    _ => Change::Added,
                },
                head_end_line: b.map(|d| end(1, d)),
                head_line: b.map(|s| s.line),
                kind,
                name: name.to_owned(),
            });
        }
    }
    symbols.sort_by(|a, b| {
        let key = |s: &Symbol| (s.head_line.or(s.base_line), s.change);
        key(a)
            .cmp(&key(b))
            .then_with(|| (&a.name, a.kind).cmp(&(&b.name, b.kind)))
    });
    symbols
}

/// Functions come from the shared index. It lists nothing else, so types and the
/// top-level values of scripts are added here from their declaration nodes.
pub(crate) fn declarations(
    grammar: Grammar,
    index: &SyntaxIndex,
    root: Node<'_>,
    text: &str,
) -> Vec<Declaration> {
    let mut found: Vec<Declaration> = index
        .definitions
        .iter()
        .filter_map(|d| {
            let own = d.key.qualified_symbol().rsplit("::").next()?;
            (own != "<anon>").then(|| Declaration {
                name: own.to_owned(),
                kind: "function",
                line: count(d.location.line),
                span: d.span.clone(),
            })
        })
        .collect();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if let Some((kind, name)) = declaration(grammar, node)
            && let Some(own) = text.get(name.byte_range())
        {
            found.push(Declaration {
                name: own.to_owned(),
                kind,
                line: count(name.start_position().row + 1),
                span: node.byte_range(),
            });
        }
        let mut cursor = node.walk();
        stack.extend(node.named_children(&mut cursor));
    }
    // Outer declarations first. Equal spans keep the type before the function.
    found.sort_by_key(|d| (d.span.start, usize::MAX - d.span.end, d.kind == "function"));
    qualify(grammar, &mut found);
    found
}

fn qualify(grammar: Grammar, found: &mut [Declaration]) {
    let separator = match grammar {
        Grammar::Rust | Grammar::Cpp | Grammar::Php => "::",
        _ => ".",
    };
    let mut open: Vec<usize> = Vec::new();
    for i in 0..found.len() {
        while open.last().is_some_and(|&outer| {
            found[outer].span.end < found[i].span.end
                || found[outer].span.end <= found[i].span.start
        }) {
            open.pop();
        }
        if let Some(&outer) = open.last() {
            let container = matches!(
                found[outer].kind,
                "class" | "impl" | "interface" | "object" | "struct" | "trait" | "enum"
            );
            if container && found[i].kind == "function" {
                found[i].kind = "method";
            }
            found[i].name = format!("{}{separator}{}", found[outer].name, found[i].name);
        }
        open.push(i);
    }
}

fn declaration<'a>(grammar: Grammar, node: Node<'a>) -> Option<(&'static str, Node<'a>)> {
    let field = |key: &str| node.child_by_field_name(key);
    let kind = match node.kind() {
        "class_declaration" | "abstract_class_declaration" | "class_definition" | "class" => {
            "class"
        }
        // Without a body these only refer to a type.
        "class_specifier" if field("body").is_some() => "class",
        "struct_specifier" if field("body").is_some() => "struct",
        "enum_specifier" if field("body").is_some() => "enum",
        "interface_declaration" => "interface",
        "trait_item" | "trait_definition" | "trait_declaration" => "trait",
        "type_alias_declaration" | "type_item" | "type_spec" => "type",
        "enum_declaration" | "enum_item" | "enum_definition" => "enum",
        "struct_item" | "struct_declaration" => "struct",
        "object_declaration" | "object_definition" => "object",
        "mod_item" | "module" if grammar != Grammar::Python => "module",
        "const_item" | "static_item" => "constant",
        "impl_item" => return Some(("impl", field("type")?)),
        "public_field_definition" | "field_definition" => {
            let name = field("name").or_else(|| field("property"))?;
            return function_value(node).then_some(("function", name));
        }
        "variable_declarator" if script(grammar) && top_level(node) => {
            let name = field("name").filter(|n| n.kind() == "identifier")?;
            let kind = if function_value(node) {
                "function"
            } else {
                "variable"
            };
            return Some((kind, name));
        }
        _ => return None,
    };
    Some((kind, field("name")?))
}

fn script(grammar: Grammar) -> bool {
    matches!(
        grammar,
        Grammar::Javascript | Grammar::Typescript | Grammar::Tsx
    )
}

fn function_value(node: Node<'_>) -> bool {
    node.child_by_field_name("value").is_some_and(|value| {
        matches!(
            value.kind(),
            "arrow_function" | "function_expression" | "generator_function"
        )
    })
}

fn top_level(declarator: Node<'_>) -> bool {
    let statement = declarator.parent().and_then(|list| list.parent());
    let outer = match statement {
        Some(node) if node.kind() == "export_statement" => node.parent(),
        other => other,
    };
    outer.is_some_and(|node| node.kind() == "program")
}
