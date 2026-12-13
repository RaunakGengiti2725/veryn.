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
    Expect { id: "straight", pins: &[guard(7, G), term(8, P)] },
    Expect { id: "both_arms", pins: &[
        guard(13, G).within("if (urgent)"),
        guard(15, G).within_else("if (urgent)"),
        term(17, P),
    ] },
    Expect { id: "alias", pins: &[guard(22, G), term(23, P)] },
    Expect { id: "stable_loop", pins: &[guard(27, G), term(29, P).within("for (const _channel of channels)")] },
    Expect { id: "failure_exits", pins: &[guard(35, G).within("try"), term(39, P)] },
    Expect { id: "imported_check", pins: &[guard(43, "ensurePublisher"), term(44, P)] },
    Expect { id: "sql_key", pins: &[guard(48, G), term(49, X)] },
    Expect { id: "loader_equal", pins: &[loader(53, L), guard(54, G), term(55, X)] },
    Expect { id: "wrong_resource", pins: &[guard(59, G), term(60, P)] },
    Expect { id: "wrong_principal", pins: &[guard(64, G), term(65, P)] },
    Expect { id: "one_arm", pins: &[guard(70, G).within("if (urgent)"), term(72, P)] },
    Expect { id: "rebound", pins: &[guard(76, G), term(78, P)] },
    Expect { id: "loop_rebound", pins: &[guard(82, G), term(84, P).within("for (const item of queue)")] },
    Expect { id: "failure_swallowed", pins: &[guard(91, G).within("try"), term(95, P)] },
    Expect { id: "sql_wrong_key", pins: &[guard(99, G), term(100, X)] },
    Expect { id: "loader_other", pins: &[loader(104, L), loader(105, L), guard(106, G), term(107, X)] },
    // The checker is chosen by an index expression: no name.
    Expect { id: "dynamic_call", pins: &[dynamic(111, "checks[kind]"), term(112, P)] },
    // A local of the checker's spelling, bound from a lookup.
    Expect { id: "shadowed_check", pins: &[other(116, "hooks.lookup"), guard(117, G), term(118, P)] },
    Expect { id: "distinct_join", pins: &[
        guard(124, G).within("if (useDraft)"),
        guard(127, G).within_else("if (useDraft)"),
        term(130, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[guard(134, G), term(135, X)] },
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
