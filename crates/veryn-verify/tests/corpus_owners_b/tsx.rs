//! TSX: the JavaScript cases with types, plus a type-only import, a function
//! type alias and a JSX element outside every entry, which add no call or
//! definition.
use crate::{Expect, Lang, Layout, Owner, Qualifier, dynamic, guard, loader, other, term};
use veryn_lang::universal::Grammar;

const G: &str = "requirePublisher";
const P: &str = "publish";
const X: &str = "db.execute";
const L: &str = "db.loadDocument";

#[rustfmt::skip]
const EXPECTS: &[Expect] = &[
    Expect { id: "straight", pins: &[guard(10, G), term(11, P)] },
    Expect { id: "both_arms", pins: &[
        guard(16, G).within("if (urgent)"),
        guard(18, G).within_else("if (urgent)"),
        term(20, P),
    ] },
    Expect { id: "alias", pins: &[guard(25, G), term(26, P)] },
    Expect { id: "stable_loop", pins: &[guard(30, G), term(32, P).within("for (const _channel of channels)")] },
    Expect { id: "failure_exits", pins: &[guard(38, G).within("try"), term(42, P)] },
    Expect { id: "imported_check", pins: &[guard(46, "ensurePublisher"), term(47, P)] },
    Expect { id: "sql_key", pins: &[guard(51, G), term(52, X)] },
    Expect { id: "loader_equal", pins: &[loader(56, L), guard(57, G), term(58, X)] },
    Expect { id: "wrong_resource", pins: &[guard(62, G), term(63, P)] },
    Expect { id: "wrong_principal", pins: &[guard(67, G), term(68, P)] },
    Expect { id: "one_arm", pins: &[guard(73, G).within("if (urgent)"), term(75, P)] },
    Expect { id: "rebound", pins: &[guard(79, G), term(81, P)] },
    Expect { id: "loop_rebound", pins: &[guard(85, G), term(87, P).within("for (const item of queue)")] },
    Expect { id: "failure_swallowed", pins: &[guard(94, G).within("try"), term(98, P)] },
    Expect { id: "sql_wrong_key", pins: &[guard(102, G), term(103, X)] },
    Expect { id: "loader_other", pins: &[loader(107, L), loader(108, L), guard(109, G), term(110, X)] },
    // The checker is chosen by an index expression: no name.
    Expect { id: "dynamic_call", pins: &[dynamic(114, "checks[kind]"), term(115, P)] },
    // A local of the checker's spelling, bound from a lookup.
    Expect { id: "shadowed_check", pins: &[other(119, "hooks.lookup"), guard(120, G), term(121, P)] },
    Expect { id: "distinct_join", pins: &[
        guard(127, G).within("if (useDraft)"),
        guard(130, G).within_else("if (useDraft)"),
        term(133, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[guard(137, G), term(138, X)] },
];

pub static LANG: Lang = Lang {
    grammar: "tsx",
    dispatch: Grammar::Tsx,
    decl: "function ",
    owner: Owner::File,
    layout: Layout::Braces,
    separators: &["."],
    qualifier: Qualifier::DottedChain,
    hash_comments: false,
    slash_comments: true,
    triple_quotes: false,
    dispatchers: &[],
    extra_terminal: " publish(doc);",
    comment_terminal: (" // ", "publish(doc);"),
    expects: EXPECTS,
};
