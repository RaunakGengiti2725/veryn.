//! C++: file-scope functions with using-declarations, a namespace alias for
//! the imported checker, try/catch with a thrown failure and a checker chosen
//! by a call result.
use crate::{Expect, Lang, Qualifier, dynamic, guard, loader, other, term};

const G: &str = "require_publisher";
const P: &str = "publish";
const X: &str = "db.execute";
const L: &str = "db.load_document";

#[rustfmt::skip]
const EXPECTS: &[Expect] = &[
    Expect { id: "straight", pins: &[guard(20, G), term(21, P)] },
    Expect { id: "both_arms", pins: &[
        guard(26, G).within("if (urgent)"),
        guard(28, G).within_else("if (urgent)"),
        term(30, P),
    ] },
    Expect { id: "alias", pins: &[guard(35, G), term(36, P)] },
    Expect { id: "stable_loop", pins: &[
        guard(40, G),
        term(42, P).within("for (Channel channel : channels)"),
    ] },
    Expect { id: "failure_exits", pins: &[guard(48, G).within("try"), term(52, P)] },
    Expect { id: "imported_check", pins: &[guard(56, "access::require_publisher"), term(57, P)] },
    Expect { id: "sql_key", pins: &[guard(61, G), term(62, X)] },
    Expect { id: "loader_equal", pins: &[loader(66, L), guard(67, G), term(68, X)] },
    Expect { id: "wrong_resource", pins: &[guard(72, G), term(73, P)] },
    Expect { id: "wrong_principal", pins: &[guard(77, G), term(78, P)] },
    Expect { id: "one_arm", pins: &[guard(83, G).within("if (urgent)"), term(85, P)] },
    Expect { id: "rebound", pins: &[guard(90, G), term(92, P)] },
    Expect { id: "loop_rebound", pins: &[
        guard(97, G),
        term(99, P).within("for (const Document *item : queue)"),
    ] },
    Expect { id: "failure_swallowed", pins: &[guard(106, G).within("try"), term(110, P)] },
    Expect { id: "sql_wrong_key", pins: &[guard(114, G), term(115, X)] },
    Expect { id: "loader_other", pins: &[
        loader(119, L),
        loader(120, L),
        guard(121, G),
        term(122, X),
    ] },
    Expect { id: "dynamic_call", pins: &[
        other(126, "checks.at"),
        dynamic(126, "checks.at(kind)"),
        term(127, P),
    ] },
    Expect { id: "shadowed_check", pins: &[other(131, "hooks.lookup"), guard(132, G), term(133, P)] },
    Expect { id: "distinct_join", pins: &[
        guard(139, G).within("if (use_draft)"),
        guard(142, G).within_else("if (use_draft)"),
        term(145, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[guard(149, G), term(150, X)] },
];

pub static LANG: Lang = Lang {
    grammar: "cpp",
    decl: "void ",
    container: None,
    braced_container: false,
    qualifier: Qualifier::Identifier,
    nil_error: false,
    extra_terminal: " publish(doc);",
    comment_terminal: " // publish(doc);",
    expects: EXPECTS,
};
