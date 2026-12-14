//! Java shared-route table: exactly the wave-1 admitted production set.
//! Every node not listed here stays unmapped and walks to Unsupported.
use super::super::{Grammar, Kind, Role, Rule, VERSION};
use super::{Adapter, Hook};

pub(super) static ADAPTER: Adapter = Adapter {
    grammar: Grammar::Java,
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
        node: "block",
        kind: Kind::Block,
        fields: &[],
    },
    Rule {
        node: "identifier",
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
        node: "line_comment",
        kind: Kind::Trivia,
        fields: &[],
    },
    Rule {
        node: "block_comment",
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
        node: "method_invocation",
        kind: Kind::Call,
        fields: &[
            ("object", Role::Receiver, false),
            ("name", Role::Callee, true),
            ("arguments", Role::Arguments, true),
        ],
    },
    Rule {
        node: "argument_list",
        kind: Kind::Arguments,
        fields: &[],
    },
    Rule {
        node: "field_access",
        kind: Kind::Member,
        fields: &[
            ("object", Role::Receiver, true),
            ("field", Role::Property, true),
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
        node: "method_declaration",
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
];

const HOOKS: &[Hook] = &[];
