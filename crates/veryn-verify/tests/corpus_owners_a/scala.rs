//! Scala: top-level defs of one package, a renamed import, try/catch with a
//! thrown failure and a checker chosen by a call result.
use crate::{Expect, Lang, Qualifier, dynamic, guard, loader, other, term};

const G: &str = "requirePublisher";
const P: &str = "publish";
const X: &str = "db.execute";
const L: &str = "db.loadDocument";
const OF: &str = "List";

#[rustfmt::skip]
const EXPECTS: &[Expect] = &[
    Expect { id: "straight", pins: &[guard(15, G), term(16, P)] },
    Expect { id: "both_arms", pins: &[
        guard(21, G).within("if (urgent)"),
        guard(23, G).within_else("if (urgent)"),
        term(25, P),
    ] },
    Expect { id: "alias", pins: &[guard(30, G), term(31, P)] },
    Expect { id: "stable_loop", pins: &[guard(35, G), term(37, P).within("for (channel <- channels)")] },
    Expect { id: "failure_exits", pins: &[guard(43, G).within("try"), term(47, P)] },
    Expect { id: "imported_check", pins: &[guard(51, "mayPublish"), term(52, P)] },
    Expect { id: "sql_key", pins: &[guard(56, G), term(57, X), other(57, OF)] },
    Expect { id: "loader_equal", pins: &[
        loader(61, L),
        guard(62, G),
        term(63, X),
        other(63, OF),
    ] },
    Expect { id: "wrong_resource", pins: &[guard(67, G), term(68, P)] },
    Expect { id: "wrong_principal", pins: &[guard(72, G), term(73, P)] },
    Expect { id: "one_arm", pins: &[guard(78, G).within("if (urgent)"), term(80, P)] },
    Expect { id: "rebound", pins: &[guard(85, G), term(87, P)] },
    Expect { id: "loop_rebound", pins: &[guard(92, G), term(94, P).within("for (item <- queue)")] },
    Expect { id: "failure_swallowed", pins: &[guard(101, G).within("try"), term(106, P)] },
    Expect { id: "sql_wrong_key", pins: &[guard(110, G), term(111, X), other(111, OF)] },
    Expect { id: "loader_other", pins: &[
        loader(115, L),
        loader(116, L),
        guard(117, G),
        term(118, X),
        other(118, OF),
    ] },
    // The callee is the result of an apply call: dynamic, with no name. Both
    // calls start at `checks`; the index lists the outer call first.
    Expect { id: "dynamic_call", pins: &[dynamic(122, "checks(kind)"), other(122, "checks"), term(123, P)] },
    Expect { id: "shadowed_check", pins: &[other(127, "hooks.lookup"), guard(128, G), term(129, P)] },
    Expect { id: "distinct_join", pins: &[
        guard(135, G).within("if (useDraft)"),
        guard(138, G).within_else("if (useDraft)"),
        term(141, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[guard(145, G), term(146, X), other(146, OF)] },
];

pub static LANG: Lang = Lang {
    grammar: "scala",
    decl: "def ",
    container: Some("package "),
    braced_container: false,
    qualifier: Qualifier::Identifier,
    nil_error: false,
    extra_terminal: " publish(doc)",
    comment_terminal: " // publish(doc)",
    expects: EXPECTS,
};
