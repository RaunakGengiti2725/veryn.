//! Go: package-level functions, qualified package calls, `if err := ...;
//! err != nil` guards and an index-expression dynamic callee.
use crate::{Expect, Lang, Qualifier, dynamic, guard, loader, other, term};

const G: &str = "auth.RequirePublisher";
const P: &str = "store.Publish";
const X: &str = "store.DB.Execute";
const L: &str = "store.DB.LoadDocument";

#[rustfmt::skip]
const EXPECTS: &[Expect] = &[
    Expect { id: "straight", pins: &[guard(11, G), term(14, P)] },
    Expect { id: "both_arms", pins: &[
        guard(19, G).within("if urgent"),
        guard(23, G).within_else("if urgent"),
        term(27, P),
    ] },
    Expect { id: "alias", pins: &[guard(32, G), term(35, P)] },
    Expect { id: "stable_loop", pins: &[guard(39, G), term(43, P).within("for range channels")] },
    Expect { id: "failure_exits", pins: &[guard(51, G), term(55, P)] },
    Expect { id: "imported_check", pins: &[guard(59, "access.RequirePublisher"), term(62, P)] },
    Expect { id: "sql_key", pins: &[guard(66, G), term(69, X)] },
    Expect { id: "loader_equal", pins: &[loader(73, L), guard(77, G), term(80, X)] },
    Expect { id: "wrong_resource", pins: &[guard(84, G), term(87, P)] },
    Expect { id: "wrong_principal", pins: &[guard(91, G), term(94, P)] },
    Expect { id: "one_arm", pins: &[guard(99, G).within("if urgent"), term(103, P)] },
    Expect { id: "rebound", pins: &[guard(107, G), term(111, P)] },
    Expect { id: "loop_rebound", pins: &[guard(115, G), term(119, P).within("for _, item := range queue")] },
    Expect { id: "failure_swallowed", pins: &[guard(128, G), term(131, P)] },
    Expect { id: "sql_wrong_key", pins: &[guard(135, G), term(138, X)] },
    Expect { id: "loader_other", pins: &[loader(142, L), loader(146, L), guard(150, G), term(153, X)] },
    Expect { id: "dynamic_call", pins: &[dynamic(157, "checks[kind]"), term(160, P)] },
    // The local `auth` shadows the package; the spelling is the same.
    Expect { id: "shadowed_check", pins: &[other(164, "hooks.Lookup"), guard(165, G), term(168, P)] },
    Expect { id: "distinct_join", pins: &[
        guard(174, G).within("if useDraft"),
        guard(179, G).within_else("if useDraft"),
        term(184, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[guard(188, G), term(191, X)] },
];

pub static LANG: Lang = Lang {
    grammar: "go",
    decl: "func ",
    container: Some("package "),
    braced_container: false,
    qualifier: Qualifier::DottedChain,
    nil_error: true,
    extra_terminal: " store.Publish(doc)",
    comment_terminal: " // store.Publish(doc)",
    expects: EXPECTS,
};
