//! Rust: top-level functions with no declared owner, a renamed `use`, `?` on
//! a `Result` checker, a discarded result and an indexed checker table.
use crate::{Expect, Lang, Qualifier, dynamic, guard, loader, other, term};

const G: &str = "require_publisher";
const P: &str = "publish";
const X: &str = "db.execute";
const L: &str = "db.load_document";

#[rustfmt::skip]
const EXPECTS: &[Expect] = &[
    Expect { id: "straight", pins: &[guard(7, G), term(8, P)] },
    Expect { id: "both_arms", pins: &[
        guard(14, G).within("if urgent"),
        guard(16, G).within_else("if urgent"),
        term(18, P),
    ] },
    Expect { id: "alias", pins: &[guard(24, G), term(25, P)] },
    Expect { id: "stable_loop", pins: &[guard(30, G), term(32, P).within("for _channel in channels")] },
    // `?` returns the failure: no block, like Go.
    Expect { id: "failure_exits", pins: &[guard(38, G), term(39, P)] },
    // The renamed `use` is called by its local name.
    Expect { id: "imported_check", pins: &[guard(44, "may_publish"), term(45, P)] },
    Expect { id: "sql_key", pins: &[guard(50, G), term(51, X)] },
    Expect { id: "loader_equal", pins: &[loader(56, L), guard(57, G), term(58, X)] },
    Expect { id: "wrong_resource", pins: &[guard(63, G), term(64, P)] },
    Expect { id: "wrong_principal", pins: &[guard(69, G), term(70, P)] },
    Expect { id: "one_arm", pins: &[guard(76, G).within("if urgent"), term(78, P)] },
    Expect { id: "rebound", pins: &[guard(83, G), term(85, P)] },
    Expect { id: "loop_rebound", pins: &[guard(90, G), term(92, P).within("for item in queue")] },
    // `let _ =` discards the failure.
    Expect { id: "failure_swallowed", pins: &[guard(99, G), term(100, P)] },
    Expect { id: "sql_wrong_key", pins: &[guard(105, G), term(106, X)] },
    Expect { id: "loader_other", pins: &[loader(111, L), loader(112, L), guard(113, G), term(114, X)] },
    // An index expression callee is dynamic, with no name.
    Expect { id: "dynamic_call", pins: &[dynamic(119, "checks[kind]"), term(120, P)] },
    // A local of the checker's spelling, bound from an opaque lookup.
    Expect { id: "shadowed_check", pins: &[other(125, "hooks.lookup"), guard(126, G), term(127, P)] },
    Expect { id: "distinct_join", pins: &[
        guard(134, G).within("if use_draft"),
        guard(137, G).within_else("if use_draft"),
        term(140, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[guard(145, G), term(146, X)] },
];

pub static LANG: Lang = Lang {
    grammar: "rust",
    decl: "pub fn ",
    container: None,
    braced_container: false,
    qualifier: Qualifier::DottedChain,
    nil_error: false,
    extra_terminal: " publish(doc);",
    comment_terminal: " // publish(doc);",
    expects: EXPECTS,
};
