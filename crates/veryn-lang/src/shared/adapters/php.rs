//! PHP shared-route table: exactly the wave-1 admitted production set.
//! Every node not listed here stays unmapped and walks to Unsupported.
use super::super::{Grammar, Kind, Role, Rule, VERSION};
use super::{Adapter, Hook, Order};

pub(super) static ADAPTER: Adapter = Adapter {
    grammar: Grammar::Php,
    version: VERSION,
    rules: RULES,
    hooks: HOOKS,
};

const RULES: &[Rule] = &[
    Rule {
        node: "program",
        kind: Kind::Module,
        fields: &[],
    },
    Rule {
        node: "compound_statement",
        kind: Kind::Block,
        fields: &[],
    },
    Rule {
        node: "name",
        kind: Kind::Name,
        fields: &[],
    },
    Rule {
        node: "variable_name",
        kind: Kind::Name,
        fields: &[],
    },
    Rule {
        node: "null",
        kind: Kind::Literal,
        fields: &[],
    },
    Rule {
        node: "integer",
        kind: Kind::Literal,
        fields: &[],
    },
    Rule {
        node: "comment",
        kind: Kind::Trivia,
        fields: &[],
    },
    Rule {
        node: "php_tag",
        kind: Kind::Trivia,
        fields: &[],
    },
    Rule {
        node: "expression_statement",
        kind: Kind::Transparent,
        fields: &[],
    },
    Rule {
        node: "parenthesized_expression",
        kind: Kind::Transparent,
        fields: &[],
    },
    Rule {
        node: "argument",
        kind: Kind::Transparent,
        fields: &[],
    },
    Rule {
        node: "else_clause",
        kind: Kind::Transparent,
        fields: &[("body", Role::Body, true)],
    },
    Rule {
        node: "function_call_expression",
        kind: Kind::Call,
        fields: &[
            ("function", Role::Callee, true),
            ("arguments", Role::Arguments, true),
        ],
    },
    Rule {
        node: "member_call_expression",
        kind: Kind::Call,
        fields: &[
            ("object", Role::Receiver, true),
            ("name", Role::Callee, true),
            ("arguments", Role::Arguments, true),
        ],
    },
    Rule {
        node: "scoped_call_expression",
        kind: Kind::Call,
        fields: &[
            ("scope", Role::Receiver, true),
            ("name", Role::Callee, true),
            ("arguments", Role::Arguments, true),
        ],
    },
    Rule {
        node: "arguments",
        kind: Kind::Arguments,
        fields: &[],
    },
    Rule {
        node: "member_access_expression",
        kind: Kind::Member,
        fields: &[
            ("object", Role::Receiver, true),
            ("name", Role::Property, true),
        ],
    },
    Rule {
        node: "assignment_expression",
        kind: Kind::Assign,
        fields: &[("left", Role::Target, true), ("right", Role::Value, true)],
    },
    Rule {
        node: "if_statement",
        kind: Kind::Conditional,
        fields: &[
            ("condition", Role::Test, true),
            ("body", Role::Then, true),
            ("alternative", Role::Else, false),
        ],
    },
    Rule {
        node: "return_statement",
        kind: Kind::Return,
        fields: &[],
    },
    Rule {
        node: "function_definition",
        kind: Kind::Function,
        fields: &[
            ("name", Role::Name, true),
            ("parameters", Role::Parameters, true),
            ("body", Role::Body, true),
        ],
    },
    Rule {
        node: "formal_parameters",
        kind: Kind::Parameters,
        fields: &[],
    },
    Rule {
        node: "unary_op_expression",
        kind: Kind::Not,
        fields: &[("argument", Role::Value, true)],
    },
];

const HOOKS: &[Hook] = &[Hook {
    node: "argument",
    positions: &[(0, Role::Value)],
    order: Order::Source,
}];
