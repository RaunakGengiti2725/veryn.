//! Lua: module-table functions `function M.<id>`, checkers called through a
//! required module local, a second local bound to the same module, guards
//! written `if not <check> then`, `ipairs` loops, an indexed call and a local
//! that shadows the module local.
use crate::{Expect, Lang, Layout, Owner, Qualifier, dynamic, guard, loader, other, term};
use veryn_lang::universal::Grammar;

const G: &str = "auth.require_publisher";
const P: &str = "store.publish";
const X: &str = "store.db.execute";
const L: &str = "store.db.load_document";

#[rustfmt::skip]
const EXPECTS: &[Expect] = &[
    Expect { id: "straight", pins: &[guard(9, G), term(12, P)] },
    Expect { id: "both_arms", pins: &[
        guard(17, G).within("if urgent then"),
        guard(21, G).within_else("if urgent then"),
        term(25, P),
    ] },
    Expect { id: "alias", pins: &[guard(30, G), term(33, P)] },
    Expect { id: "stable_loop", pins: &[
        guard(37, G),
        other(40, "ipairs"),
        term(41, P).within("for _, channel in ipairs(channels) do"),
    ] },
    // No exception: the checker's result is kept and tested.
    Expect { id: "failure_exits", pins: &[guard(49, G), term(53, P)] },
    Expect { id: "imported_check", pins: &[guard(57, "access.require_publisher"), term(60, P)] },
    Expect { id: "sql_key", pins: &[guard(64, G), term(67, X)] },
    Expect { id: "loader_equal", pins: &[loader(71, L), guard(75, G), term(78, X)] },
    Expect { id: "wrong_resource", pins: &[guard(82, G), term(85, P)] },
    Expect { id: "wrong_principal", pins: &[guard(89, G), term(92, P)] },
    Expect { id: "one_arm", pins: &[guard(97, G).within("if urgent then"), term(101, P)] },
    Expect { id: "rebound", pins: &[guard(105, G), term(109, P)] },
    Expect { id: "loop_rebound", pins: &[
        guard(113, G),
        other(116, "ipairs"),
        term(117, P).within("for _, item in ipairs(queue) do"),
    ] },
    Expect { id: "failure_swallowed", pins: &[guard(126, G), term(129, P)] },
    Expect { id: "sql_wrong_key", pins: &[guard(133, G), term(136, X)] },
    Expect { id: "loader_other", pins: &[
        loader(140, L),
        loader(144, L),
        guard(148, G),
        term(151, X),
    ] },
    // An indexed callee has no name.
    Expect { id: "dynamic_call", pins: &[dynamic(155, "checks[kind]"), term(158, P)] },
    // A local named like the checker's module, bound to a looked-up hook.
    Expect { id: "shadowed_check", pins: &[
        other(162, "hooks.lookup"),
        guard(163, G),
        term(166, P),
    ] },
    Expect { id: "distinct_join", pins: &[
        guard(172, G).within("if use_draft then"),
        guard(177, G).within_else("if use_draft then"),
        term(182, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[guard(186, G), term(189, X)] },
];

pub static LANG: Lang = Lang {
    grammar: "lua",
    dispatch: Grammar::Lua,
    decl: "function M.",
    owner: Owner::File,
    layout: Layout::Indent { colon: false },
    separators: &["."],
    qualifier: Qualifier::DottedChain,
    hash_comments: false,
    slash_comments: false,
    triple_quotes: false,
    dispatchers: &[],
    extra_terminal: " store.publish(doc)",
    comment_terminal: (" -- ", "store.publish(doc)"),
    expects: EXPECTS,
};
