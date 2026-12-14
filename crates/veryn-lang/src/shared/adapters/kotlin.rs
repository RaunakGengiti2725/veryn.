//! Kotlin shared-route table: exactly the productions the engine already
//! admits for Kotlin (module, call, arguments, name and member). Functions,
//! blocks, guards, returns, lambdas and literals stay unmapped, so every
//! Kotlin function body walks to Unsupported and its sinks stay Unknown.
use super::super::{Grammar, Kind, Role, Rule, VERSION};
use super::{Adapter, Hook, Order};

pub(super) static ADAPTER: Adapter = Adapter {
    grammar: Grammar::Kotlin,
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
        node: "call_expression",
        kind: Kind::Call,
        fields: &[],
    },
    Rule {
        node: "value_arguments",
        kind: Kind::Arguments,
        fields: &[],
    },
    Rule {
        node: "identifier",
        kind: Kind::Name,
        fields: &[],
    },
    Rule {
        node: "navigation_expression",
        kind: Kind::Member,
        fields: &[],
    },
];

// Every child of these productions is fieldless, so the operand roles come
// from source positions.
const HOOKS: &[Hook] = &[
    Hook {
        node: "call_expression",
        positions: &[(0, Role::Callee), (1, Role::Arguments)],
        order: Order::Source,
    },
    Hook {
        node: "navigation_expression",
        positions: &[(0, Role::Receiver), (1, Role::Property)],
        order: Order::Source,
    },
];
