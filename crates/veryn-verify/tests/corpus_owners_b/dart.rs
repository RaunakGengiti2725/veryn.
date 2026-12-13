//! Dart: top-level functions, imported functions called bare, a prefixed
//! import, try/on, for-in loops, raw SQL strings, an indexed call and a
//! shadowing local.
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
    Expect { id: "stable_loop", pins: &[
        guard(27, G),
        term(29, P).within("for (final channel in channels)"),
    ] },
    Expect { id: "failure_exits", pins: &[guard(35, G).within("try"), term(39, P)] },
    Expect { id: "imported_check", pins: &[guard(43, "access.requirePublisher"), term(44, P)] },
    Expect { id: "sql_key", pins: &[guard(48, G), term(49, X)] },
    Expect { id: "loader_equal", pins: &[loader(53, L), guard(54, G), term(55, X)] },
    Expect { id: "wrong_resource", pins: &[guard(59, G), term(60, P)] },
    Expect { id: "wrong_principal", pins: &[guard(64, G), term(65, P)] },
    Expect { id: "one_arm", pins: &[guard(70, G).within("if (urgent)"), term(72, P)] },
    Expect { id: "rebound", pins: &[guard(77, G), term(79, P)] },
    Expect { id: "loop_rebound", pins: &[
        guard(84, G),
        term(86, P).within("for (final item in queue)"),
    ] },
    Expect { id: "failure_swallowed", pins: &[guard(93, G).within("try"), term(97, P)] },
    Expect { id: "sql_wrong_key", pins: &[guard(101, G), term(102, X)] },
    Expect { id: "loader_other", pins: &[
        loader(106, L),
        loader(107, L),
        guard(108, G),
        term(109, X),
    ] },
    // An indexed callee has no name.
    Expect { id: "dynamic_call", pins: &[dynamic(113, "checks[kind]"), term(114, P)] },
    // A local of the checker's spelling, bound to a looked-up hook.
    Expect { id: "shadowed_check", pins: &[
        other(118, "hooks.lookup"),
        guard(119, G),
        term(120, P),
    ] },
    Expect { id: "distinct_join", pins: &[
        guard(126, G).within("if (useDraft)"),
        guard(129, G).within_else("if (useDraft)"),
        term(132, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[guard(136, G), term(137, X)] },
];

pub static LANG: Lang = Lang {
    grammar: "dart",
    dispatch: Grammar::Dart,
    decl: "void ",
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
