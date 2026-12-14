use super::{Grammar, Kind, Role, adapter};
use std::sync::OnceLock;

/// A named child field, its operand role and whether it must be present.
pub type Field = (&'static str, Role, bool);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rule {
    pub node: &'static str,
    pub kind: Kind,
    pub fields: &'static [Field],
}

macro_rules! table {
    ($($node:literal => $kind:ident $( [$( $field:literal : $role:ident $needed:literal ),*] )?),* $(,)?) => {
        &[$(Rule { node: $node, kind: Kind::$kind, fields: &[$($(($field,Role::$role,$needed)),*)?] }),*]
    };
}

const COMMON: &[Rule] = table! {
    "identifier" => Name,
    "expression_statement" => Transparent,
    "parenthesized_expression" => Transparent,
    "return_statement" => Return,
    "string" => Literal,
    "comment" => Trivia,
    "true" => Literal,
    "false" => Literal,
    "if_statement" => Conditional ["condition": Test true, "consequence": Then true, "alternative": Else false],
    "break_statement" => Break,
    "continue_statement" => Continue,
};

const TS: &[Rule] = table! {
    "unary_expression" => Not ["argument": Value true],
    "try_statement" => Try ["body": Body true, "handler": Handler false, "finalizer": Finalizer false],
    "finally_clause" => Transparent ["body": Body true],
    "catch_clause" => Handler ["parameter": Binding false, "body": Body true],
    "throw_statement" => Throw,
    "await_expression" => Await,
    "program" => Module,
    "array" => Arguments,
    "object" => Arguments,
    "generator_function" => Function ["name": Name false, "parameters": Parameters true, "body": Body true],
    "while_statement" => Loop ["condition": Test true, "body": Body true],
    "statement_block" => Block,
    "function_declaration" => Function ["name": Name true, "parameters": Parameters true, "body": Body true],
    "function_expression" => Function ["name": Name false, "parameters": Parameters true, "body": Body true],
    "method_definition" => Function ["name": Name true, "parameters": Parameters true, "body": Body true],
    "arrow_function" => Function ["parameter": Parameter false, "parameters": Parameters false, "body": Body true],
    "formal_parameters" => Parameters,
    "optional_parameter" => Transparent ["pattern": Parameter true],
    "as_expression" => Transparent,
    "satisfies_expression" => Transparent,
    "non_null_expression" => Transparent,
    "required_parameter" => Transparent ["pattern": Parameter true],
    "property_identifier" => Name,
    "number" => Literal,
    "null" => Literal,
    "string_fragment" => Trivia,
    "lexical_declaration" => Transparent,
    "variable_declaration" => Transparent,
    "ternary_expression" => Conditional ["condition": Test true, "consequence": Then true, "alternative": Else true],
    "augmented_assignment_expression" => LogicalAssign ["left": Target true, "right": Value true],
    "binary_expression" => ShortCircuit ["left": Left true, "right": Right true],
    "variable_declarator" => Assign ["name": Target true, "value": Value false],
    "assignment_expression" => Assign ["left": Target true, "right": Value true],
    "member_expression" => Member ["object": Receiver true, "property": Property true],
    "call_expression" => Call ["function": Callee true, "arguments": Arguments true],
    "arguments" => Arguments,
    "else_clause" => Transparent,
    "for_in_statement" => Loop ["left": Target true, "right": Iterable true, "body": Body true],
    "for_statement" => Loop ["initializer": Initializer true, "condition": Test true, "increment": Increment false, "body": Body true],
};

const PY: &[Rule] = table! {
    "try_statement" => Try ["body": Body true],
    "finally_clause" => Transparent,
    "as_pattern" => Transparent ["alias": Binding true],
    "as_pattern_target" => Transparent,
    "except_clause" => Handler ["value": ExceptionType false],
    "raise_statement" => Throw ["cause": Cause false],
    "subscript" => Subscript ["value": Receiver true, "subscript": Value true],
    "not_operator" => Not ["argument": Value true],
    "module" => Module,
    "list" => Arguments,
    "tuple" => Arguments,
    "default_parameter" => Transparent ["name": Parameter true, "value": Value true],
    "while_statement" => Loop ["condition": Test true, "body": Body true, "alternative": Else false],
    "block" => Block,
    "await" => Await,
    "function_definition" => Function ["name": Name true, "parameters": Parameters true, "body": Body true],
    "lambda" => Function ["parameters": Parameters false, "body": Body true],
    "parameters" => Parameters,
    "typed_parameter" => Transparent,
    "lambda_parameters" => Parameters,
    "integer" => Literal,
    "float" => Literal,
    "none" => Literal,
    "string_start" => Trivia,
    "string_end" => Trivia,
    "string_content" => Trivia,
    "assignment" => Assign ["left": Target true, "right": Value true],
    "attribute" => Member ["object": Receiver true, "attribute": Property true],
    "call" => Call ["function": Callee true, "arguments": Arguments true],
    "argument_list" => Arguments,
    "else_clause" => Transparent ["body": Body true],
    "conditional_expression" => Conditional,
    "boolean_operator" => ShortCircuit ["left": Left true, "right": Right true],
    "elif_clause" => Conditional ["condition": Test true, "consequence": Then true],
    "for_statement" => Loop ["left": Target true, "right": Iterable true, "body": Body true, "alternative": Else false],
};

/// All languages use the same operation vocabulary. A grammar must opt in.
pub(super) fn baseline(grammar: Grammar) -> Option<&'static [Rule]> {
    static TYPESCRIPT: OnceLock<Vec<Rule>> = OnceLock::new();
    static PYTHON: OnceLock<Vec<Rule>> = OnceLock::new();
    let (cell, specific) = match grammar {
        Grammar::Typescript | Grammar::Tsx => (&TYPESCRIPT, TS),
        Grammar::Python => (&PYTHON, PY),
        _ => return None,
    };
    Some(cell.get_or_init(|| [COMMON, specific].concat()))
}

pub fn rules(grammar: Grammar) -> Option<&'static [Rule]> {
    Some(adapter(grammar)?.rules)
}

/// Validate a complete replacement, allowing declaration reordering.
pub fn validate(grammar: Grammar, table: &[Rule]) -> Result<(), &'static str> {
    let expected = rules(grammar).ok_or("unmapped grammar")?;
    if table.len() != expected.len() {
        return Err("missing or duplicate dispatch");
    }
    for original in expected {
        let rule = table
            .iter()
            .find(|r| r.node == original.node)
            .ok_or("missing dispatch")?;
        if original.kind != rule.kind
            || original.fields.len() != rule.fields.len()
            || !original
                .fields
                .iter()
                .all(|field| rule.fields.contains(field))
        {
            return Err("invalid operation or operands");
        }
    }
    Ok(())
}
