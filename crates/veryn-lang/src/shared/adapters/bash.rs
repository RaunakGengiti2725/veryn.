//! Syntax only. Commands lack a distinct argument list.
use super::super::{Grammar, Kind, Rule, VERSION};
use super::Adapter;

pub(super) static ADAPTER: Adapter = Adapter {
    grammar: Grammar::Bash,
    version: VERSION,
    rules: RULES,
    hooks: &[],
};

const RULES: &[Rule] = &[
    Rule {
        node: "program",
        kind: Kind::Module,
        fields: &[],
    },
    Rule {
        node: "comment",
        kind: Kind::Trivia,
        fields: &[],
    },
];
