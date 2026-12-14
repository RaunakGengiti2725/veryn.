//! Ruby shared-route table: exactly the wave-1 admitted production set.
//! Every node not listed here stays unmapped and walks to Unsupported.
use super::super::{Grammar, Kind, Role, Rule, VERSION};
use super::{Adapter, Hook};

pub(super) static ADAPTER: Adapter = Adapter {
    grammar: Grammar::Ruby,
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
        node: "body_statement",
        kind: Kind::Block,
        fields: &[],
    },
    Rule {
        node: "then",
        kind: Kind::Block,
        fields: &[],
    },
    Rule {
        node: "else",
        kind: Kind::Block,
        fields: &[],
    },
    Rule {
        node: "identifier",
        kind: Kind::Name,
        fields: &[],
    },
    Rule {
        node: "integer",
        kind: Kind::Literal,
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
        node: "call",
        kind: Kind::Call,
        fields: &[
            ("receiver", Role::Receiver, false),
            ("method", Role::Callee, true),
            ("arguments", Role::Arguments, true),
        ],
    },
    Rule {
        node: "argument_list",
        kind: Kind::Arguments,
        fields: &[],
    },
    Rule {
        node: "assignment",
        kind: Kind::Assign,
        fields: &[("left", Role::Target, true), ("right", Role::Value, true)],
    },
    Rule {
        node: "if",
        kind: Kind::Conditional,
        fields: &[
            ("condition", Role::Test, true),
            ("consequence", Role::Then, true),
            ("alternative", Role::Else, false),
        ],
    },
    Rule {
        node: "return",
        kind: Kind::Return,
        fields: &[],
    },
    Rule {
        node: "method",
        kind: Kind::Function,
        fields: &[
            ("name", Role::Name, true),
            ("parameters", Role::Parameters, true),
            ("body", Role::Body, true),
        ],
    },
    Rule {
        node: "method_parameters",
        kind: Kind::Parameters,
        fields: &[],
    },
];

const HOOKS: &[Hook] = &[];
