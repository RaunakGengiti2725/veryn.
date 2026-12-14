//! Go shared-route table: exactly the wave-1 admitted production set.
//! Every node not listed here stays unmapped and walks to Unsupported.
use super::super::{Grammar, Kind, Role, Rule, VERSION};
use super::{Adapter, Hook, Order};

pub(super) static ADAPTER: Adapter = Adapter {
    grammar: Grammar::Go,
    version: VERSION,
    rules: RULES,
    hooks: HOOKS,
};

const RULES: &[Rule] = &[
    Rule {
        node: "source_file",
        kind: Kind::Module,
        fields: &[],
    },
    Rule {
        node: "block",
        kind: Kind::Block,
        fields: &[],
    },
    Rule {
        node: "statement_list",
        kind: Kind::Block,
        fields: &[],
    },
    Rule {
        node: "identifier",
        kind: Kind::Name,
        fields: &[],
    },
    Rule {
        node: "field_identifier",
        kind: Kind::Name,
        fields: &[],
    },
    Rule {
        node: "true",
        kind: Kind::Literal,
        fields: &[],
    },
    Rule {
        node: "false",
        kind: Kind::Literal,
        fields: &[],
    },
    Rule {
        node: "comment",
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
        node: "expression_list",
        kind: Kind::Transparent,
        fields: &[],
    },
    Rule {
        node: "call_expression",
        kind: Kind::Call,
        fields: &[
            ("function", Role::Callee, true),
            ("arguments", Role::Arguments, true),
        ],
    },
    Rule {
        node: "argument_list",
        kind: Kind::Arguments,
        fields: &[],
    },
    Rule {
        node: "selector_expression",
        kind: Kind::Member,
        fields: &[
            ("operand", Role::Receiver, true),
            ("field", Role::Property, true),
        ],
    },
    Rule {
        node: "assignment_statement",
        kind: Kind::Assign,
        fields: &[("left", Role::Target, true), ("right", Role::Value, true)],
    },
    Rule {
        node: "if_statement",
        kind: Kind::Conditional,
        fields: &[
            ("condition", Role::Test, true),
            ("consequence", Role::Then, true),
            ("alternative", Role::Else, false),
        ],
    },
    Rule {
        node: "return_statement",
        kind: Kind::Return,
        fields: &[],
    },
    Rule {
        node: "function_declaration",
        kind: Kind::Function,
        fields: &[
            ("name", Role::Name, true),
            ("parameters", Role::Parameters, true),
            ("body", Role::Body, true),
        ],
    },
    Rule {
        node: "parameter_list",
        kind: Kind::Parameters,
        fields: &[],
    },
    Rule {
        node: "parameter_declaration",
        kind: Kind::Transparent,
        fields: &[("name", Role::Parameter, true), ("type", Role::Other, true)],
    },
    Rule {
        node: "type_identifier",
        kind: Kind::Trivia,
        fields: &[],
    },
    Rule {
        node: "package_clause",
        kind: Kind::Trivia,
        fields: &[],
    },
];

const HOOKS: &[Hook] = &[Hook {
    node: "expression_list",
    positions: &[(0, Role::Value)],
    order: Order::Source,
}];
