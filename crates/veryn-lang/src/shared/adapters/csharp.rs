//! C# shared-route table: exactly the wave-1 admitted production set.
//! Every node not listed here stays unmapped and walks to Unsupported.
use super::super::{Grammar, Kind, Role, Rule, VERSION};
use super::{Adapter, Hook, Order};

pub(super) static ADAPTER: Adapter = Adapter {
    grammar: Grammar::Csharp,
    version: VERSION,
    rules: RULES,
    hooks: HOOKS,
};

const RULES: &[Rule] = &[
    Rule {
        node: "compilation_unit",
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
        node: "boolean_literal",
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
        node: "argument",
        kind: Kind::Transparent,
        fields: &[],
    },
    Rule {
        node: "global_statement",
        kind: Kind::Transparent,
        fields: &[],
    },
    Rule {
        node: "invocation_expression",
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
        node: "member_access_expression",
        kind: Kind::Member,
        fields: &[
            ("expression", Role::Receiver, true),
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
        node: "parameter_list",
        kind: Kind::Parameters,
        fields: &[],
    },
];

const HOOKS: &[Hook] = &[
    Hook {
        node: "argument",
        positions: &[(0, Role::Value)],
        order: Order::Source,
    },
    Hook {
        node: "global_statement",
        positions: &[(0, Role::Value)],
        order: Order::Source,
    },
];
