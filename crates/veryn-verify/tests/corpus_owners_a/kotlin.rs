//! Kotlin: top-level functions of one package, a renamed import, try/catch
//! with a thrown failure and a checker chosen by a call result.
use crate::{Expect, Lang, Qualifier, dynamic, guard, loader, other, term};

const G: &str = "requirePublisher";
const P: &str = "publish";
const X: &str = "db.execute";
const L: &str = "db.loadDocument";
const OF: &str = "listOf";

#[rustfmt::skip]
const EXPECTS: &[Expect] = &[
    Expect { id: "straight", pins: &[guard(15, G), term(16, P)] },
    Expect { id: "both_arms", pins: &[
        guard(21, G).within("if (urgent)"),
        guard(23, G).within_else("if (urgent)"),
        term(25, P),
    ] },
    Expect { id: "alias", pins: &[guard(30, G), term(31, P)] },
    Expect { id: "stable_loop", pins: &[guard(35, G), term(37, P).within("for (channel in channels)")] },
    Expect { id: "failure_exits", pins: &[guard(43, G).within("try"), term(47, P)] },
    // The renamed import is called by its local name.
    Expect { id: "imported_check", pins: &[guard(51, "mayPublish"), term(52, P)] },
    Expect { id: "sql_key", pins: &[guard(56, G), term(57, X), other(57, OF)] },
    Expect { id: "loader_equal", pins: &[loader(61, L), guard(62, G), term(63, X), other(63, OF)] },
    Expect { id: "wrong_resource", pins: &[guard(67, G), term(68, P)] },
    Expect { id: "wrong_principal", pins: &[guard(72, G), term(73, P)] },
    Expect { id: "one_arm", pins: &[guard(78, G).within("if (urgent)"), term(80, P)] },
    Expect { id: "rebound", pins: &[guard(85, G), term(87, P)] },
    Expect { id: "loop_rebound", pins: &[guard(92, G), term(94, P).within("for (item in queue)")] },
    Expect { id: "failure_swallowed", pins: &[guard(101, G).within("try"), term(105, P)] },
    Expect { id: "sql_wrong_key", pins: &[guard(109, G), term(110, X), other(110, OF)] },
    Expect { id: "loader_other", pins: &[loader(114, L), loader(115, L), guard(116, G), term(117, X), other(117, OF)] },
    // The callee is the result of a lookup call: dynamic, with no name.
    Expect { id: "dynamic_call", pins: &[
        other(121, "checks.getValue"),
        dynamic(121, "checks.getValue(kind)"),
        term(122, P),
    ] },
    // A local of the checker's spelling, bound from an opaque lookup.
    Expect { id: "shadowed_check", pins: &[other(126, "hooks.lookup"), guard(127, G), term(128, P)] },
    Expect { id: "distinct_join", pins: &[
        guard(134, G).within("if (useDraft)"),
        guard(137, G).within_else("if (useDraft)"),
        term(140, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[guard(144, G), term(145, X), other(145, OF)] },
];

pub static LANG: Lang = Lang {
    grammar: "kotlin",
    decl: "fun ",
    container: Some("package "),
    braced_container: false,
    qualifier: Qualifier::Identifier,
    nil_error: false,
    extra_terminal: " publish(doc);",
    comment_terminal: " // publish(doc);",
    expects: EXPECTS,
};
