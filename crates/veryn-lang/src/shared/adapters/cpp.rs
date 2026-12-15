//! Syntax only. Function definitions and bodies remain unsupported.
use super::super::{Grammar, Kind, Role, Rule, VERSION};
use super::Adapter;

pub(super) static ADAPTER: Adapter = Adapter {
    grammar: Grammar::Cpp,
    version: VERSION,
    rules: RULES,
    hooks: &[],
};

const RULES: &[Rule] = &[
    Rule {
        node: "translation_unit",
        kind: Kind::Module,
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
        node: "field_expression",
        kind: Kind::Member,
        fields: &[
            ("argument", Role::Receiver, true),
            ("field", Role::Property, true),
        ],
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
];
