//! Syntax only. Function definitions and bodies remain unsupported.
use super::super::{Grammar, Kind, Role, Rule, VERSION};
use super::Adapter;

pub(super) static ADAPTER: Adapter = Adapter {
    grammar: Grammar::Lua,
    version: VERSION,
    rules: RULES,
    hooks: &[],
};

const RULES: &[Rule] = &[
    Rule {
        node: "chunk",
        kind: Kind::Module,
        fields: &[],
    },
    Rule {
        node: "function_call",
        kind: Kind::Call,
        fields: &[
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
        node: "dot_index_expression",
        kind: Kind::Member,
        fields: &[
            ("table", Role::Receiver, true),
            ("field", Role::Property, true),
        ],
    },
    Rule {
        node: "identifier",
        kind: Kind::Name,
        fields: &[],
    },
];
