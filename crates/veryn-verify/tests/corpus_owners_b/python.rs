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
    Expect { id: "straight", pins: &[loader(9, L), guard(10, G), term(11, P)] },
    Expect { id: "both_arms", pins: &[
        loader(15, L),
        guard(17, G).within("if urgent:"),
        guard(19, G).within_else("if urgent:"),
        term(20, P),
    ] },
    Expect { id: "alias", pins: &[loader(24, L), guard(26, G), term(27, P)] },
    Expect { id: "stable_loop", pins: &[guard(31, G), term(33, P).within("for _channel in channels:")] },
    Expect { id: "failure_exits", pins: &[loader(37, L), guard(39, G).within("try:"), term(42, P)] },
    Expect { id: "imported_check", pins: &[loader(46, L), guard(47, "ensure_publisher"), term(48, P)] },
    Expect { id: "sql_key", pins: &[loader(52, L), guard(53, G), term(54, X)] },
    Expect { id: "loader_equal", pins: &[loader(58, L), guard(59, G), term(60, X)] },
    Expect { id: "wrong_resource", pins: &[loader(64, L), loader(65, L), guard(66, G), term(67, P)] },
    Expect { id: "wrong_principal", pins: &[loader(71, L), guard(72, G), term(73, P)] },
    Expect { id: "one_arm", pins: &[loader(77, L), guard(79, G).within("if urgent:"), term(80, P)] },
    Expect { id: "rebound", pins: &[loader(84, L), loader(85, L), guard(86, G), term(88, P)] },
    Expect { id: "loop_rebound", pins: &[guard(92, G), term(94, P).within("for item in queue:")] },
    Expect { id: "failure_swallowed", pins: &[loader(99, L), guard(101, G).within("try:"), term(104, P)] },
    Expect { id: "sql_wrong_key", pins: &[loader(108, L), guard(109, G), term(110, X)] },
    Expect { id: "loader_other", pins: &[loader(114, L), loader(115, L), guard(116, G), term(117, X)] },
    // The checker is chosen by a subscript: no name.
    Expect { id: "dynamic_call", pins: &[loader(121, L), dynamic(122, "checks[kind]"), term(123, P)] },
    // A local of the checker's spelling, bound from a lookup.
    Expect { id: "shadowed_check", pins: &[loader(127, L), other(128, "hooks.lookup"), guard(129, G), term(130, P)] },
    Expect { id: "distinct_join", pins: &[
        loader(134, L), loader(135, L),
        guard(137, G).within("if use_draft:"),
        guard(140, G).within_else("if use_draft:"),
        term(142, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[loader(146, L), guard(147, G), term(148, X)] },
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
