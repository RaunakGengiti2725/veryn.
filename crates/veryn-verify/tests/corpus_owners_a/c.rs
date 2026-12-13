//! C: file-scope functions, a nonzero result as the denial, an indexed
//! function-pointer table as the dynamic callee and no symbol rename.
use crate::{Expect, Lang, Qualifier, dynamic, guard, loader, other, term};

const G: &str = "require_publisher";
const P: &str = "publish";
const X: &str = "execute";
const L: &str = "db_load_document";

#[rustfmt::skip]
const EXPECTS: &[Expect] = &[
    Expect { id: "straight", pins: &[guard(8, G), term(11, P)] },
    Expect { id: "both_arms", pins: &[
        guard(16, G).within("if (urgent)"),
        guard(20, G).within_else("if (urgent)"),
        term(24, P),
    ] },
    Expect { id: "alias", pins: &[guard(29, G), term(32, P)] },
    Expect { id: "stable_loop", pins: &[
        guard(36, G),
        term(40, P).within("for (size_t i = 0; i < channel_count; i++)"),
    ] },
    Expect { id: "failure_exits", pins: &[guard(48, G), term(52, P)] },
    Expect { id: "imported_check", pins: &[guard(56, G), term(59, P)] },
    Expect { id: "sql_key", pins: &[guard(63, G), term(66, X)] },
    Expect { id: "loader_equal", pins: &[loader(70, L), guard(74, G), term(77, X)] },
    Expect { id: "wrong_resource", pins: &[guard(81, G), term(84, P)] },
    Expect { id: "wrong_principal", pins: &[guard(88, G), term(91, P)] },
    Expect { id: "one_arm", pins: &[guard(96, G).within("if (urgent)"), term(100, P)] },
    Expect { id: "rebound", pins: &[guard(104, G), term(108, P)] },
    Expect { id: "loop_rebound", pins: &[
        guard(112, G),
        term(116, P).within("for (size_t i = 0; i < queue_count; i++)"),
    ] },
    Expect { id: "failure_swallowed", pins: &[guard(125, G), term(128, P)] },
    Expect { id: "sql_wrong_key", pins: &[guard(132, G), term(135, X)] },
    Expect { id: "loader_other", pins: &[
        loader(139, L),
        loader(143, L),
        guard(147, G),
        term(150, X),
    ] },
    Expect { id: "dynamic_call", pins: &[dynamic(154, "checks[kind]"), term(157, P)] },
    Expect { id: "shadowed_check", pins: &[other(161, "hooks_lookup"), guard(162, G), term(165, P)] },
    Expect { id: "distinct_join", pins: &[
        guard(171, G).within("if (use_draft)"),
        guard(176, G).within_else("if (use_draft)"),
        term(181, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[guard(185, G), term(188, X)] },
];

pub static LANG: Lang = Lang {
    grammar: "c",
    decl: "int ",
    container: None,
    braced_container: false,
    qualifier: Qualifier::Identifier,
    nil_error: false,
    extra_terminal: " publish(doc);",
    comment_terminal: " // publish(doc);",
    expects: EXPECTS,
};
