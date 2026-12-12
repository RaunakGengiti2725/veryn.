use super::{Grammar, Kind, Role};
use std::{collections::BTreeSet, sync::OnceLock};
use tree_sitter::Query;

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
    "while_statement" => Loop ["condition": Test true, "body": Body true],
};

const TS: &[Rule] = table! {
    "program" => Module,
    "statement_block" => Block,
    "function_declaration" => Function ["name": Name true, "parameters": Parameters true, "body": Body true],
    "function_expression" => Function ["name": Name false, "parameters": Parameters true, "body": Body true],
    "method_definition" => Function ["name": Name true, "parameters": Parameters true, "body": Body true],
    "arrow_function" => Function ["parameter": Parameter false, "parameters": Parameters false, "body": Body true],
    "formal_parameters" => Parameters,
    "required_parameter" => Transparent ["pattern": Parameter true],
    "property_identifier" => Name,
    "number" => Literal,
    "null" => Literal,
    "string_fragment" => Trivia,
    "lexical_declaration" => Transparent,
    "variable_declaration" => Transparent,
    "variable_declarator" => Assign ["name": Target true, "value": Value true],
    "assignment_expression" => Assign ["left": Target true, "right": Value true],
    "member_expression" => Member ["object": Receiver true, "property": Property true],
    "call_expression" => Call ["function": Callee true, "arguments": Arguments true],
    "arguments" => Arguments,
    "else_clause" => Transparent,
    "for_in_statement" => Loop ["left": Target true, "right": Iterable true, "body": Body true],
    "for_statement" => Loop ["initializer": Initializer true, "condition": Test true, "increment": Increment false, "body": Body true],
};

const PY: &[Rule] = table! {
    "module" => Module,
    "block" => Block,
    "function_definition" => Function ["name": Name true, "parameters": Parameters true, "body": Body true],
    "lambda" => Function ["parameters": Parameters false, "body": Body true],
    "parameters" => Parameters,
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
    "elif_clause" => Conditional ["condition": Test true, "consequence": Then true],
    "for_statement" => Loop ["left": Target true, "right": Iterable true, "body": Body true, "alternative": Else false],
};

/// All languages use the same operation vocabulary. A grammar must opt in.
pub fn rules(grammar: Grammar) -> Option<&'static [Rule]> {
    static TYPESCRIPT: OnceLock<Vec<Rule>> = OnceLock::new();
    static PYTHON: OnceLock<Vec<Rule>> = OnceLock::new();
    let (cell, specific) = match grammar {
        Grammar::Typescript | Grammar::Tsx => (&TYPESCRIPT, TS),
        Grammar::Python => (&PYTHON, PY),
        _ => return None,
    };
    Some(cell.get_or_init(|| [COMMON, specific].concat()))
}

// Required operand pairs are an operation invariant, independent of the
// grammar's optional fields and of the dispatch table being validated.
fn required_operands(rule: &Rule) -> &'static [Role] {
    use Role::*;
    match rule.kind {
        Kind::Call => &[Callee, Arguments],
        Kind::Member => &[Receiver, Property],
        Kind::Assign => &[Target, Value],
        Kind::Conditional => &[Test, Then],
        Kind::Loop
            if rule.node == "for_in_statement" || rule.fields.iter().any(|f| f.0 == "right") =>
        {
            &[Target, Iterable, Body]
        }
        Kind::Loop => &[Test, Body],
        Kind::Function if matches!(rule.node, "arrow_function" | "lambda") => &[Body],
        Kind::Function => &[Parameters, Body],
        _ => &[],
    }
}

/// Validate an entire dispatch table. The versioned contract fixes the
/// required roles even where a field is optional in the grammar.
pub fn validate(grammar: Grammar, table: &[Rule]) -> Result<(), &'static str> {
    let expected = rules(grammar).ok_or("unmapped grammar")?;
    let language = grammar.language();
    let mut kinds = BTreeSet::new();
    let mut patterns = String::new();
    for rule in table {
        if !kinds.insert(rule.node) {
            return Err("duplicate dispatch");
        }
        let id = language.id_for_node_kind(rule.node, true);
        if !language.node_kind_is_named(id) || language.node_kind_for_id(id) != Some(rule.node) {
            return Err("unknown kind");
        }
        let contract = expected
            .iter()
            .find(|r| r.node == rule.node)
            .ok_or("unrecognized dispatch")?;
        if rule.kind != contract.kind {
            return Err("conflicting operation");
        }
        let mut fields = BTreeSet::new();
        let mut roles = Vec::new();
        for &(name, role, required) in rule.fields {
            if roles.contains(&role) {
                return Err("ambiguous role");
            }
            roles.push(role);
            if !fields.insert(name) {
                return Err("duplicate field");
            }
            if language.field_id_for_name(name).is_none() {
                return Err("unknown field");
            }
            // A global field id does not imply this production accepts the field.
            patterns.push_str(&format!("({} {}: (_))\n", rule.node, name));
            if !contract.fields.contains(&(name, role, required)) {
                return Err("invalid role or field");
            }
        }
        if rule.fields.len() != contract.fields.len()
            || required_operands(rule)
                .iter()
                .any(|role| !rule.fields.iter().any(|field| field.1 == *role && field.2))
        {
            return Err("missing field");
        }
    }
    if kinds.len() != expected.len() {
        return Err("missing dispatch");
    }
    Query::new(&language, &patterns).map_err(|_| "field invalid for node")?;
    Ok(())
}

pub(super) fn checked(grammar: Grammar) -> Option<&'static [Rule]> {
    static TS_VALID: OnceLock<bool> = OnceLock::new();
    static TSX_VALID: OnceLock<bool> = OnceLock::new();
    static PY_VALID: OnceLock<bool> = OnceLock::new();
    let valid = match grammar {
        Grammar::Typescript => &TS_VALID,
        Grammar::Tsx => &TSX_VALID,
        Grammar::Python => &PY_VALID,
        _ => return None,
    };
    let table = rules(grammar)?;
    (*valid.get_or_init(|| validate(grammar, table).is_ok())).then_some(table)
}
