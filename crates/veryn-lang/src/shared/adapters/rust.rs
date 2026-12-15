//! Rust shared-route table: the module, call, arguments, name and member
//! productions, plus comments. Functions, blocks, statements, macros,
//! attributes, closures and literals stay unmapped, so every Rust function
//! body walks to Unsupported and its sinks stay Unknown.
use super::super::{Grammar, Kind, Role, Rule, VERSION};
use super::Adapter;

pub(super) static ADAPTER: Adapter = Adapter {
    grammar: Grammar::Rust,
    version: VERSION,
    rules: RULES,
    hooks: &[],
};

const RULES: &[Rule] = &[
    Rule {
        node: "source_file",
        kind: Kind::Module,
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
        node: "arguments",
        kind: Kind::Arguments,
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
        node: "field_expression",
        kind: Kind::Member,
        fields: &[
            ("value", Role::Receiver, true),
            ("field", Role::Property, true),
        ],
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
];
