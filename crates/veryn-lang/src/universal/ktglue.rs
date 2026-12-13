//! Kotlin's parser can join adjacent statements across a block comment
//! without an error node, changing the apparent owner of a call.
use tree_sitter::{Node, Tree};

const CONTINUATIONS: &[&str] = &[
    "(", "[", "{", ",", ".", "?.", "::", "=", "+=", "-=", "*=", "/=", "%=", "+", "-", "*", "/",
    "%", "&&", "||", "?:", "==", "!=", "===", "!==", "<=", ">=", "..", "..<", "->", ";", ":",
];

const KEYWORDS: &[&str] = &[
    "as",
    "break",
    "class",
    "continue",
    "do",
    "else",
    "false",
    "for",
    "fun",
    "if",
    "in",
    "interface",
    "is",
    "null",
    "object",
    "package",
    "return",
    "super",
    "this",
    "throw",
    "true",
    "try",
    "typealias",
    "typeof",
    "val",
    "var",
    "when",
    "while",
];

fn separated(comment: Node<'_>, bytes: &[u8]) -> bool {
    let prefix = &bytes[..comment.start_byte()];
    prefix
        .iter()
        .rev()
        .take_while(|&&b| !matches!(b, b'\n' | b'\r'))
        .all(|b| matches!(b, b' ' | b'\t' | 0x0c))
        || bytes[comment.byte_range()]
            .iter()
            .any(|b| matches!(b, b'\n' | b'\r'))
}

fn statement_boundary(parent: Node<'_>) -> bool {
    matches!(
        parent.kind(),
        "source_file"
            | "block"
            | "lambda_literal"
            | "class_body"
            | "enum_class_body"
            | "when_expression"
            | "when_entry"
            | "if_expression"
            | "function_declaration"
            | "value_arguments"
            | "class_declaration"
            | "property_declaration"
            | "try_expression"
            | "ERROR"
    )
}

fn keyword_operator(expr: Node<'_>, bytes: &[u8]) -> bool {
    let mut cursor = expr.walk();
    expr.named_children(&mut cursor)
        .filter(|child| !matches!(child.kind(), "block_comment" | "line_comment"))
        .nth(1)
        .is_some_and(|op| {
            op.kind() == "identifier" && op.utf8_text(bytes).is_ok_and(|s| KEYWORDS.contains(&s))
        })
}

pub(super) fn glued(tree: &Tree, bytes: &[u8]) -> bool {
    let mut cursor = tree.walk();
    let mut can_end_statement = false;
    loop {
        let node = cursor.node();
        match node.kind() {
            // Treat comments as atomic; consecutive comments share the same previous token.
            "block_comment" => {
                if can_end_statement
                    && separated(node, bytes)
                    && !node.parent().is_some_and(statement_boundary)
                {
                    return true;
                }
            }
            "line_comment" => {}
            "infix_expression" if keyword_operator(node, bytes) => return true,
            _ if cursor.goto_first_child() => continue,
            _ if !node.is_missing() => {
                can_end_statement = node.is_named() || !CONTINUATIONS.contains(&node.kind());
            }
            _ => {}
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return false;
            }
        }
    }
}
