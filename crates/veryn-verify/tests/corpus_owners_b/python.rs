//! Python: module functions with indented suites, imported functions, a
//! renamed import, attribute calls on an imported object, try/except, a
//! subscript call and a shadowing local.
use crate::{Expect, Lang, Layout, Owner, Qualifier, dynamic, guard, loader, other, term};
use veryn_lang::universal::Grammar;

const G: &str = "require_publisher";
const P: &str = "publish";
const X: &str = "db.execute";
const L: &str = "db.load_document";

#[rustfmt::skip]
const EXPECTS: &[Expect] = &[
    Expect { id: "straight", pins: &[guard(9, G), term(10, P)] },
    Expect { id: "both_arms", pins: &[
        guard(15, G).within("if urgent:"),
        guard(17, G).within_else("if urgent:"),
        term(18, P),
    ] },
    Expect { id: "alias", pins: &[guard(23, G), term(24, P)] },
    Expect { id: "stable_loop", pins: &[guard(28, G), term(30, P).within("for _channel in channels:")] },
    Expect { id: "failure_exits", pins: &[guard(35, G).within("try:"), term(38, P)] },
    Expect { id: "imported_check", pins: &[guard(42, "ensure_publisher"), term(43, P)] },
    Expect { id: "sql_key", pins: &[guard(47, G), term(48, X)] },
    Expect { id: "loader_equal", pins: &[loader(52, L), guard(53, G), term(54, X)] },
    Expect { id: "wrong_resource", pins: &[guard(58, G), term(59, P)] },
    Expect { id: "wrong_principal", pins: &[guard(63, G), term(64, P)] },
    Expect { id: "one_arm", pins: &[guard(69, G).within("if urgent:"), term(70, P)] },
    Expect { id: "rebound", pins: &[guard(74, G), term(76, P)] },
    Expect { id: "loop_rebound", pins: &[guard(80, G), term(82, P).within("for item in queue:")] },
    Expect { id: "failure_swallowed", pins: &[guard(88, G).within("try:"), term(91, P)] },
    Expect { id: "sql_wrong_key", pins: &[guard(95, G), term(96, X)] },
    Expect { id: "loader_other", pins: &[loader(100, L), loader(101, L), guard(102, G), term(103, X)] },
    // The checker is chosen by a subscript: no name.
    Expect { id: "dynamic_call", pins: &[dynamic(107, "checks[kind]"), term(108, P)] },
    // A local of the checker's spelling, bound from a lookup.
    Expect { id: "shadowed_check", pins: &[other(112, "hooks.lookup"), guard(113, G), term(114, P)] },
    Expect { id: "distinct_join", pins: &[
        guard(119, G).within("if use_draft:"),
        guard(122, G).within_else("if use_draft:"),
        term(124, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[guard(128, G), term(129, X)] },
];

pub static LANG: Lang = Lang {
    grammar: "python",
    dispatch: Grammar::Python,
    decl: "def ",
    owner: Owner::File,
    layout: Layout::Indent { colon: true },
    separators: &["."],
    qualifier: Qualifier::DottedChain,
    hash_comments: true,
    slash_comments: false,
    triple_quotes: true,
    dispatchers: &[],
    extra_terminal: "; publish(doc)",
    comment_terminal: ("  # ", "publish(doc)"),
    expects: EXPECTS,
};
