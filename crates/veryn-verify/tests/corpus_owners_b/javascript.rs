//! JavaScript: exported functions, a renamed import, member calls on an
//! imported object, try/catch, an index-expression call and a shadowing local.
use crate::{Expect, Lang, Layout, Owner, Qualifier, dynamic, guard, loader, other, term};
use veryn_lang::universal::Grammar;

const G: &str = "requirePublisher";
const P: &str = "publish";
const X: &str = "db.execute";
const L: &str = "db.loadDocument";

#[rustfmt::skip]
const EXPECTS: &[Expect] = &[
    Expect { id: "straight", pins: &[loader(7, L), guard(8, G), term(9, P)] },
    Expect { id: "both_arms", pins: &[
        loader(13, L),
        guard(15, G).within("if (urgent)"),
        guard(17, G).within_else("if (urgent)"),
        term(19, P),
    ] },
    Expect { id: "alias", pins: &[loader(23, L), guard(25, G), term(26, P)] },
    Expect { id: "stable_loop", pins: &[guard(30, G), term(32, P).within("for (const _channel of channels)")] },
    Expect { id: "failure_exits", pins: &[loader(37, L), guard(39, G).within("try"), term(43, P)] },
    Expect { id: "imported_check", pins: &[loader(47, L), guard(48, "ensurePublisher"), term(49, P)] },
    Expect { id: "sql_key", pins: &[loader(53, L), guard(54, G), term(55, X)] },
    Expect { id: "loader_equal", pins: &[loader(59, L), guard(60, G), term(61, X)] },
    Expect { id: "wrong_resource", pins: &[loader(65, L), loader(66, L), guard(67, G), term(68, P)] },
    Expect { id: "wrong_principal", pins: &[loader(72, L), guard(73, G), term(74, P)] },
    Expect { id: "one_arm", pins: &[loader(78, L), guard(80, G).within("if (urgent)"), term(82, P)] },
    Expect { id: "rebound", pins: &[loader(86, L), loader(87, L), guard(88, G), term(90, P)] },
    Expect { id: "loop_rebound", pins: &[guard(94, G), term(96, P).within("for (const item of queue)")] },
    Expect { id: "failure_swallowed", pins: &[loader(102, L), guard(104, G).within("try"), term(108, P)] },
    Expect { id: "sql_wrong_key", pins: &[loader(112, L), guard(113, G), term(114, X)] },
    Expect { id: "loader_other", pins: &[loader(118, L), loader(119, L), guard(120, G), term(121, X)] },
    // The checker is chosen by an index expression: no name.
    Expect { id: "dynamic_call", pins: &[loader(125, L), dynamic(126, "checks[kind]"), term(127, P)] },
    // A local of the checker's spelling, bound from a lookup.
    Expect { id: "shadowed_check", pins: &[loader(131, L), other(132, "hooks.lookup"), guard(133, G), term(134, P)] },
    Expect { id: "distinct_join", pins: &[
        loader(138, L), loader(139, L),
        guard(142, G).within("if (useDraft)"),
        guard(145, G).within_else("if (useDraft)"),
        term(148, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[loader(152, L), guard(153, G), term(154, X)] },
];

pub static LANG: Lang = Lang {
    grammar: "javascript",
    dispatch: Grammar::Javascript,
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
