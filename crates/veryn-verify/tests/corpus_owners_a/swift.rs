//! Swift: top-level functions with no declared owner, a module-qualified
//! checker, `try` guards, do/catch, `try?` and a checker chosen by a call
//! result (no subscript).
use crate::{Expect, Lang, Qualifier, dynamic, guard, loader, other, term};

const G: &str = "requirePublisher";
const P: &str = "publish";
const X: &str = "db.execute";
const L: &str = "db.loadDocument";

#[rustfmt::skip]
const EXPECTS: &[Expect] = &[
    Expect { id: "straight", pins: &[guard(6, G), term(7, P)] },
    Expect { id: "both_arms", pins: &[
        guard(12, G).within("if urgent"),
        guard(14, G).within_else("if urgent"),
        term(16, P),
    ] },
    Expect { id: "alias", pins: &[guard(21, G), term(22, P)] },
    Expect { id: "stable_loop", pins: &[guard(26, G), term(28, P).within("for _ in channels")] },
    Expect { id: "failure_exits", pins: &[guard(34, G).within("do"), term(38, P)] },
    // Swift has no symbol rename: the module-qualified checker.
    Expect { id: "imported_check", pins: &[guard(42, "Auth.requirePublisher"), term(43, P)] },
    Expect { id: "sql_key", pins: &[guard(47, G), term(48, X)] },
    Expect { id: "loader_equal", pins: &[loader(52, L), guard(53, G), term(54, X)] },
    Expect { id: "wrong_resource", pins: &[guard(58, G), term(59, P)] },
    Expect { id: "wrong_principal", pins: &[guard(63, G), term(64, P)] },
    Expect { id: "one_arm", pins: &[guard(69, G).within("if urgent"), term(71, P)] },
    Expect { id: "rebound", pins: &[guard(76, G), term(78, P)] },
    Expect { id: "loop_rebound", pins: &[guard(83, G), term(85, P).within("for item in queue")] },
    // `try?` discards the failure.
    Expect { id: "failure_swallowed", pins: &[guard(91, G), term(92, P)] },
    Expect { id: "sql_wrong_key", pins: &[guard(96, G), term(97, X)] },
    Expect { id: "loader_other", pins: &[loader(101, L), loader(102, L), guard(103, G), term(104, X)] },
    // The callee is the result of a lookup call: dynamic, with no name.
    Expect { id: "dynamic_call", pins: &[
        other(108, "checks.lookup"),
        dynamic(108, "(checks.lookup(kind))"),
        term(109, P),
    ] },
    // A local of the checker's spelling, bound from an opaque lookup.
    Expect { id: "shadowed_check", pins: &[other(113, "hooks.lookup"), guard(114, G), term(115, P)] },
    Expect { id: "distinct_join", pins: &[
        guard(121, G).within("if useDraft"),
        guard(124, G).within_else("if useDraft"),
        term(127, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[guard(131, G), term(132, X)] },
];

pub static LANG: Lang = Lang {
    grammar: "swift",
    decl: "func ",
    container: None,
    braced_container: false,
    qualifier: Qualifier::Identifier,
    nil_error: false,
    extra_terminal: " publish(doc);",
    comment_terminal: " // publish(doc);",
    expects: EXPECTS,
};
