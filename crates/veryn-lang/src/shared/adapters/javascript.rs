//! JavaScript shared-route table: exactly the wave-1 admitted production set.
//! Every node not listed here stays unmapped and walks to Unsupported.
use super::super::{Grammar, Kind, Role, Rule, VERSION};
use super::{Adapter, Hook, Order};

pub(super) static ADAPTER: Adapter = Adapter {
    grammar: Grammar::Javascript,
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
        node: "statement_block",
        kind: Kind::Block,
        fields: &[],
    },
    Rule {
        node: "identifier",
        kind: Kind::Name,
        fields: &[],
    },
    Rule {
        node: "property_identifier",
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
        node: "number",
        kind: Kind::Literal,
        fields: &[],
    },
    Rule {
        node: "null",
        kind: Kind::Literal,
        fields: &[],
    },
    Rule {
        node: "string",
        kind: Kind::Literal,
        fields: &[],
    },
    Rule {
        node: "comment",
        kind: Kind::Trivia,
        fields: &[],
    },
    Rule {
        node: "string_fragment",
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
        node: "else_clause",
        kind: Kind::Transparent,
        fields: &[],
    },
    Rule {
        node: "lexical_declaration",
        kind: Kind::Transparent,
        fields: &[],
    },
    Rule {
        node: "variable_declaration",
        kind: Kind::Transparent,
        fields: &[],
    },
    Rule {
        node: "await_expression",
        kind: Kind::Await,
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
        node: "arguments",
        kind: Kind::Arguments,
        fields: &[],
    },
    Rule {
        node: "array",
        kind: Kind::Arguments,
        fields: &[],
    },
    Rule {
        node: "member_expression",
        kind: Kind::Member,
        fields: &[
            ("object", Role::Receiver, true),
            ("property", Role::Property, true),
        ],
    },
    Rule {
        node: "assignment_expression",
        kind: Kind::Assign,
        fields: &[("left", Role::Target, true), ("right", Role::Value, true)],
    },
    Rule {
        node: "variable_declarator",
        kind: Kind::Assign,
        fields: &[("name", Role::Target, true), ("value", Role::Value, false)],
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
        node: "formal_parameters",
        kind: Kind::Parameters,
        fields: &[],
    },
    Rule {
        node: "unary_expression",
        kind: Kind::Not,
        fields: &[("argument", Role::Value, true)],
    },
    Rule {
        node: "try_statement",
        kind: Kind::Try,
        fields: &[
            ("body", Role::Body, true),
            ("handler", Role::Handler, false),
            ("finalizer", Role::Finalizer, false),
        ],
    },
    Rule {
        node: "catch_clause",
        kind: Kind::Handler,
        fields: &[
            ("parameter", Role::Binding, false),
            ("body", Role::Body, true),
        ],
    },
    Rule {
        node: "finally_clause",
        kind: Kind::Transparent,
        fields: &[("body", Role::Body, true)],
    },
    Rule {
        node: "throw_statement",
        kind: Kind::Throw,
        fields: &[],
    },
    Rule {
        node: "for_in_statement",
        kind: Kind::Loop,
        fields: &[
            ("left", Role::Target, true),
            ("right", Role::Iterable, true),
            ("body", Role::Body, true),
        ],
    },
];

const HOOKS: &[Hook] = &[
    Hook {
        node: "else_clause",
        positions: &[(0, Role::Body)],
        order: Order::Source,
    },
    Hook {
        node: "for_in_statement",
        positions: &[],
        order: Order::IterableFirst,
    },
];
