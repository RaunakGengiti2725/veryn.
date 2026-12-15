//! Independent constraints on grammar-specific table entries.
use super::{Field, Grammar, Hook, Kind, Order, Role, Rule};
use Grammar::{Csharp, Go, Java, Javascript, Php, Ruby, Rust};

pub(super) fn wave(g: Grammar) -> bool {
    matches!(g, Go | Java | Csharp | Javascript | Php | Ruby | Rust)
}

/// Constructs that reject only the owner that contains them. The walker
/// consumes the index identities whose span equals the node's span and keeps
/// the node Unsupported; it never consumes by containment.
pub(super) fn node_local_fallback(g: Grammar, kind: &str) -> bool {
    matches!(
        (g, kind),
        (
            Java,
            "object_creation_expression"
                | "lambda_expression"
                | "field_declaration"
                | "constructor_declaration"
                | "static_initializer"
        ) | (
            Csharp,
            "constructor_declaration"
                | "destructor_declaration"
                | "field_declaration"
                | "property_declaration"
                | "indexer_declaration"
                | "event_field_declaration"
                | "event_declaration"
                | "operator_declaration"
        ) | (Csharp, "local_function_statement")
            | (
                Php,
                "member_call_expression"
                    | "nullsafe_member_call_expression"
                    | "scoped_call_expression"
            )
            | (Ruby, "do_block" | "block")
    )
}

pub(super) fn production(g: Grammar, r: &Rule) -> bool {
    use Kind::*;
    matches!(
        (g, r.kind, r.node),
        (Go, Module, "source_file")
            | (Csharp, Module, "compilation_unit")
            | (Java | Javascript | Php | Ruby, Module, "program")
            | (Rust, Module, "source_file")
            | (Rust, Name, "identifier" | "field_identifier")
            | (Rust, Arguments, "arguments")
            | (Rust, Call, "call_expression")
            | (Rust, Member, "field_expression")
            | (Rust, Trivia, "line_comment" | "block_comment")
            | (Go | Java | Csharp, Block, "block")
            | (Go, Block, "statement_list")
            | (Javascript, Block, "statement_block")
            | (Php, Block, "compound_statement")
            | (Ruby, Block, "body_statement" | "then" | "else")
            | (Go | Java | Csharp | Javascript | Ruby, Name, "identifier")
            | (Go, Name, "field_identifier")
            | (Javascript, Name, "property_identifier")
            | (Php, Name, "name" | "variable_name")
            | (Go | Java | Javascript | Ruby, Literal, "true" | "false")
            | (Csharp, Literal, "boolean_literal")
            | (Javascript, Literal, "number" | "string")
            | (Javascript | Php, Literal, "null")
            | (Php | Ruby, Literal, "integer")
            | (Go | Csharp | Javascript | Php | Ruby, Trivia, "comment")
            | (Go, Trivia, "type_identifier" | "package_clause")
            | (Go, Transparent, "parameter_declaration")
            | (Java, Trivia, "line_comment" | "block_comment")
            | (Javascript, Trivia, "string_fragment")
            | (Php, Trivia, "php_tag")
            | (
                Go | Java | Csharp | Javascript | Php,
                Transparent,
                "expression_statement" | "parenthesized_expression"
            )
            | (Go, Transparent, "expression_list")
            | (Csharp | Php, Transparent, "argument")
            | (Csharp, Transparent, "global_statement")
            | (Javascript | Php, Transparent, "else_clause")
            | (
                Javascript,
                Transparent,
                "lexical_declaration" | "variable_declaration"
            )
            | (Javascript, Not, "unary_expression")
            | (Php, Not, "unary_op_expression")
            | (Go | Javascript, Call, "call_expression")
            | (Java, Call, "method_invocation")
            | (Csharp, Call, "invocation_expression")
            | (
                Php,
                Call,
                "function_call_expression" | "member_call_expression" | "scoped_call_expression"
            )
            | (Ruby, Call, "call")
            | (Go | Java | Csharp | Ruby, Arguments, "argument_list")
            | (Javascript | Php, Arguments, "arguments")
            | (Javascript, Arguments, "array")
            | (Go, Member, "selector_expression")
            | (Java, Member, "field_access")
            | (Csharp | Php, Member, "member_access_expression")
            | (Javascript, Member, "member_expression")
            | (Go, Assign, "assignment_statement")
            | (
                Java | Csharp | Javascript | Php,
                Assign,
                "assignment_expression"
            )
            | (Javascript, Assign, "variable_declarator")
            | (Ruby, Assign, "assignment")
            | (
                Go | Java | Csharp | Javascript | Php,
                Conditional,
                "if_statement"
            )
            | (Ruby, Conditional, "if")
            | (
                Go | Java | Csharp | Javascript | Php,
                Return,
                "return_statement"
            )
            | (Ruby, Return, "return")
            | (Go | Javascript, Function, "function_declaration")
            | (Java | Csharp, Function, "method_declaration")
            | (Php, Function, "function_definition")
            | (Ruby, Function, "method")
            | (Go | Csharp, Parameters, "parameter_list")
            | (Java | Javascript | Php, Parameters, "formal_parameters")
            | (Ruby, Parameters, "method_parameters")
            | (Javascript, Try, "try_statement")
            | (Javascript, Handler, "catch_clause")
            | (Javascript, Transparent, "finally_clause")
            | (Javascript, Throw, "throw_statement")
            | (Javascript, Loop, "for_in_statement")
            | (Javascript, Await, "await_expression")
    )
}

// A table may reorder fields but cannot omit even an optional field:
// the role is required in the table when the syntax is present.
pub(super) fn operands(g: Grammar, r: &Rule, hook: Option<&Hook>) -> Result<(), &'static str> {
    use Role::*;
    let fields: &[Field] = match (g, r.kind, r.node) {
        (Javascript | Php, Kind::Not, _) => &[("argument", Value, true)],
        (Php, Kind::Call, "member_call_expression") => &[
            ("object", Receiver, true),
            ("name", Callee, true),
            ("arguments", Arguments, true),
        ],
        (Php, Kind::Call, "scoped_call_expression") => &[
            ("scope", Receiver, true),
            ("name", Callee, true),
            ("arguments", Arguments, true),
        ],
        (Go | Csharp | Javascript | Php | Rust, Kind::Call, _) => {
            &[("function", Callee, true), ("arguments", Arguments, true)]
        }
        (Java, Kind::Call, _) => &[
            ("object", Receiver, false),
            ("name", Callee, true),
            ("arguments", Arguments, true),
        ],
        (Ruby, Kind::Call, _) => &[
            ("receiver", Receiver, false),
            ("method", Callee, true),
            ("arguments", Arguments, true),
        ],
        (Go, Kind::Member, _) => &[("operand", Receiver, true), ("field", Property, true)],
        (Java, Kind::Member, _) => &[("object", Receiver, true), ("field", Property, true)],
        (Csharp, Kind::Member, _) => &[("expression", Receiver, true), ("name", Property, true)],
        (Php, Kind::Member, _) => &[("object", Receiver, true), ("name", Property, true)],
        (Rust, Kind::Member, _) => &[("value", Receiver, true), ("field", Property, true)],
        (Javascript, Kind::Member, _) => {
            &[("object", Receiver, true), ("property", Property, true)]
        }
        (Javascript, Kind::Assign, "variable_declarator") => {
            &[("name", Target, true), ("value", Value, false)]
        }
        (_, Kind::Assign, _) => &[("left", Target, true), ("right", Value, true)],
        (Php, Kind::Conditional, _) => &[
            ("condition", Test, true),
            ("body", Then, true),
            ("alternative", Else, false),
        ],
        (_, Kind::Conditional, _) => &[
            ("condition", Test, true),
            ("consequence", Then, true),
            ("alternative", Else, false),
        ],
        (Php, Kind::Transparent, "else_clause") => &[("body", Body, true)],
        (Javascript, Kind::Try, "try_statement") => &[
            ("body", Body, true),
            ("handler", Handler, false),
            ("finalizer", Finalizer, false),
        ],
        (Javascript, Kind::Handler, "catch_clause") => {
            &[("parameter", Binding, false), ("body", Body, true)]
        }
        (Javascript, Kind::Transparent, "finally_clause") => &[("body", Body, true)],
        (Javascript, Kind::Loop, "for_in_statement") => &[
            ("left", Target, true),
            ("right", Iterable, true),
            ("body", Body, true),
        ],
        // A Go parameter type is a static type and evaluates nothing.
        (Go, Kind::Transparent, "parameter_declaration") => {
            &[("name", Parameter, true), ("type", Other, true)]
        }
        (_, Kind::Function, _) => &[
            ("name", Name, true),
            ("parameters", Parameters, true),
            ("body", Body, true),
        ],
        _ => &[],
    };
    for (i, f) in r.fields.iter().enumerate() {
        if !fields.contains(f) || r.fields[..i].contains(f) {
            return Err("invalid or ambiguous field");
        }
    }
    if fields.len() != r.fields.len() {
        return Err("missing required operand");
    }
    let positions: &[(u8, Role)] = match (g, r.node) {
        (Go, "expression_list") | (Csharp | Php, "argument") | (Csharp, "global_statement") => {
            &[(0, Value)]
        }
        (Javascript, "else_clause") => &[(0, Body)],
        _ => &[],
    };
    if hook.map_or(&[][..], |h| h.positions) != positions {
        return Err("missing or unexpected position");
    }
    // The only admitted non-Source order: a JavaScript for-in/for-of loop
    // evaluates its iterable before it binds the target, as in the TS
    // baseline. That production must carry exactly this hook.
    if (g, r.kind, r.node) == (Javascript, Kind::Loop, "for_in_statement") {
        if hook.is_none_or(|h| h.order != Order::IterableFirst) {
            return Err("invalid operand order");
        }
    } else if hook.is_some_and(|h| h.order != Order::Source || positions.is_empty()) {
        return Err("invalid operand order");
    }
    Ok(())
}

#[cfg(test)]
mod body_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod method_tests;

pub(super) fn method_container(g: Grammar, syntax: &str) -> bool {
    matches!(
        (g, syntax),
        (Java, "class_body") | (Csharp, "declaration_list")
    )
}

pub(super) fn method_modifier(g: Grammar, parent: &str, token: &str) -> bool {
    matches!(
        (g, parent, token),
        (Java, "formal_parameter", "final")
            | (
                Java | Csharp,
                "class_declaration" | "method_declaration",
                "public" | "protected" | "private" | "static",
            )
            | (Java, "class_declaration" | "method_declaration", "final")
            | (
                Csharp,
                "class_declaration" | "method_declaration",
                "internal" | "sealed"
            )
            | (Csharp, "method_declaration", "virtual" | "override")
    )
}
