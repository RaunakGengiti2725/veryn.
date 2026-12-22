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
    Expect { id: "straight", pins: &[loader(10, L), guard(11, G), term(12, P)] },
    Expect { id: "both_arms", pins: &[
        loader(16, L),
        guard(18, G).within("if (urgent)"),
        guard(20, G).within_else("if (urgent)"),
        term(22, P),
    ] },
    Expect { id: "alias", pins: &[loader(26, L), guard(28, G), term(29, P)] },
    Expect { id: "stable_loop", pins: &[guard(33, G), term(35, P).within("for (const _channel of channels)")] },
    Expect { id: "failure_exits", pins: &[loader(40, L), guard(42, G).within("try"), term(46, P)] },
    Expect { id: "imported_check", pins: &[loader(50, L), guard(51, "ensurePublisher"), term(52, P)] },
    Expect { id: "sql_key", pins: &[loader(56, L), guard(57, G), term(58, X)] },
    Expect { id: "loader_equal", pins: &[loader(62, L), guard(63, G), term(64, X)] },
    Expect { id: "wrong_resource", pins: &[loader(68, L), loader(69, L), guard(70, G), term(71, P)] },
    Expect { id: "wrong_principal", pins: &[loader(75, L), guard(76, G), term(77, P)] },
    Expect { id: "one_arm", pins: &[loader(81, L), guard(83, G).within("if (urgent)"), term(85, P)] },
    Expect { id: "rebound", pins: &[loader(89, L), loader(90, L), guard(91, G), term(93, P)] },
    Expect { id: "loop_rebound", pins: &[guard(97, G), term(99, P).within("for (const item of queue)")] },
    Expect { id: "failure_swallowed", pins: &[loader(105, L), guard(107, G).within("try"), term(111, P)] },
    Expect { id: "sql_wrong_key", pins: &[loader(115, L), guard(116, G), term(117, X)] },
    Expect { id: "loader_other", pins: &[loader(121, L), loader(122, L), guard(123, G), term(124, X)] },
    // The checker is chosen by an index expression: no name.
    Expect { id: "dynamic_call", pins: &[loader(128, L), dynamic(129, "checks[kind]"), term(130, P)] },
    // A local of the checker's spelling, bound from a lookup.
    Expect { id: "shadowed_check", pins: &[loader(134, L), other(135, "hooks.lookup"), guard(136, G), term(137, P)] },
    Expect { id: "distinct_join", pins: &[
        loader(141, L), loader(142, L),
        guard(145, G).within("if (useDraft)"),
        guard(148, G).within_else("if (useDraft)"),
        term(151, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[loader(155, L), guard(156, G), term(157, X)] },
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
