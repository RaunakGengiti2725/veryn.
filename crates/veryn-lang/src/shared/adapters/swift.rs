//! Syntax only. Swift call suffixes are not simple argument lists.
use super::super::{Grammar, Kind, Rule, VERSION};
use super::Adapter;

pub(super) static ADAPTER: Adapter = Adapter {
    grammar: Grammar::Swift,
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
        node: "comment",
        kind: Kind::Trivia,
        fields: &[],
    },
    Rule {
        node: "multiline_comment",
        kind: Kind::Trivia,
        fields: &[],
    },
];
