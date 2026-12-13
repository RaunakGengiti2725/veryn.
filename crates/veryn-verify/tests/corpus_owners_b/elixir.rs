//! Elixir: `def` functions of one `defmodule`, an imported checker called
//! bare, an aliased module, `try`/`rescue`, `Enum` loops whose `fn` closures
//! own their calls, `apply` with a runtime function name and a shadowing
//! local called with `.( )`.
use crate::{Expect, Lang, Layout, Owner, Qualifier, dynamic, guard, loader, other, term};
use veryn_lang::universal::Grammar;

const G: &str = "require_publisher";
const P: &str = "Store.publish";
const X: &str = "Store.DB.execute";
const L: &str = "Store.DB.load_document";
const GET: &str = "Map.get";

#[rustfmt::skip]
const EXPECTS: &[Expect] = &[
    Expect { id: "straight", pins: &[guard(9, G), term(10, P)] },
    Expect { id: "both_arms", pins: &[
        guard(15, G).within("if urgent do"),
        guard(17, G).within_else("if urgent do"),
        term(19, P),
    ] },
    Expect { id: "alias", pins: &[guard(24, G), term(25, P)] },
    // The `fn` closure is its own callable and owns the terminal.
    Expect { id: "stable_loop", pins: &[
        guard(29, G),
        other(30, "Enum.each").fn_block(),
        term(31, P).nested(),
    ] },
    Expect { id: "failure_exits", pins: &[guard(37, G).within("try do"), term(41, P)] },
    Expect { id: "imported_check", pins: &[guard(46, "Auth.require_publisher"), term(47, P)] },
    Expect { id: "sql_key", pins: &[guard(51, G), term(52, X), other(52, GET)] },
    Expect { id: "loader_equal", pins: &[loader(56, L), guard(57, G), term(58, X)] },
    Expect { id: "wrong_resource", pins: &[guard(62, G), term(63, P)] },
    Expect { id: "wrong_principal", pins: &[guard(67, G), term(68, P)] },
    Expect { id: "one_arm", pins: &[guard(73, G).within("if urgent do"), term(75, P)] },
    Expect { id: "rebound", pins: &[guard(79, G), term(81, P)] },
    Expect { id: "loop_rebound", pins: &[
        guard(85, G),
        other(86, "Enum.reduce").fn_block(),
        term(87, P).nested(),
    ] },
    Expect { id: "failure_swallowed", pins: &[guard(94, G).within("try do"), term(98, P)] },
    Expect { id: "sql_wrong_key", pins: &[guard(102, G), term(103, X)] },
    Expect { id: "loader_other", pins: &[
        loader(107, L),
        loader(108, L),
        guard(109, G),
        term(110, X),
        other(110, GET),
    ] },
    // `apply` names the reflective dispatcher, never the checker.
    Expect { id: "dynamic_call", pins: &[dynamic(114, "apply"), term(115, P)] },
    // A local of the checker's spelling, called with `.( )`: the anonymous
    // call has no name, and only a single identifier receiver qualifies it.
    Expect { id: "shadowed_check", pins: &[
        other(119, "Map.get(hooks, :lookup)."),
        other(119, GET),
        dynamic(120, "require_publisher."),
        term(121, P),
    ] },
    Expect { id: "distinct_join", pins: &[
        guard(127, G).within("if use_draft do"),
        guard(130, G).within_else("if use_draft do"),
        term(133, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[guard(137, G), term(138, X), other(138, GET)] },
];

pub static LANG: Lang = Lang {
    grammar: "elixir",
    dispatch: Grammar::Elixir,
    decl: "def ",
    owner: Owner::DefModule,
    layout: Layout::Indent { colon: false },
    separators: &["."],
    qualifier: Qualifier::DottedChain,
    hash_comments: true,
    slash_comments: false,
    triple_quotes: false,
    dispatchers: &["apply"],
    extra_terminal: "; Store.publish(doc)",
    comment_terminal: (" # ", "Store.publish(doc)"),
    expects: EXPECTS,
};
