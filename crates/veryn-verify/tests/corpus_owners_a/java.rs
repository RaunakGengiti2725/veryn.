//! Java: static methods of one class, static imports called unqualified, a
//! class-qualified checker, try/catch and a reflective dynamic call.
use crate::{Expect, Lang, Qualifier, dynamic, guard, loader, other, term};

const G: &str = "requirePublisher";
const P: &str = "publish";
const X: &str = "db.execute";
const L: &str = "db.loadDocument";
const OF: &str = "List.of";

#[rustfmt::skip]
const EXPECTS: &[Expect] = &[
    Expect { id: "straight", pins: &[guard(18, G), term(19, P)] },
    Expect { id: "both_arms", pins: &[
        guard(24, G).within("if (urgent)"),
        guard(26, G).within_else("if (urgent)"),
        term(28, P),
    ] },
    Expect { id: "alias", pins: &[guard(33, G), term(34, P)] },
    Expect { id: "stable_loop", pins: &[guard(38, G), term(40, P).within("for (String channel : channels)")] },
    Expect { id: "failure_exits", pins: &[guard(46, G).within("try"), term(50, P)] },
    Expect { id: "imported_check", pins: &[guard(54, "Access.requirePublisher"), term(55, P)] },
    Expect { id: "sql_key", pins: &[guard(59, G), term(60, X), other(60, OF)] },
    Expect { id: "loader_equal", pins: &[loader(64, L), guard(65, G), term(66, X), other(66, OF)] },
    Expect { id: "wrong_resource", pins: &[guard(70, G), term(71, P)] },
    Expect { id: "wrong_principal", pins: &[guard(75, G), term(76, P)] },
    Expect { id: "one_arm", pins: &[guard(81, G).within("if (urgent)"), term(83, P)] },
    Expect { id: "rebound", pins: &[guard(87, G), term(89, P)] },
    Expect { id: "loop_rebound", pins: &[guard(93, G), term(95, P).within("for (Document item : queue)")] },
    Expect { id: "failure_swallowed", pins: &[guard(102, G).within("try"), term(106, P)] },
    Expect { id: "sql_wrong_key", pins: &[guard(110, G), term(111, X), other(111, OF)] },
    Expect { id: "loader_other", pins: &[loader(115, L), loader(116, L), guard(117, G), term(118, X), other(118, OF)] },
    // Reflection: the checker is chosen by a runtime name. The outer call is
    // the reflective API, never the checker.
    Expect { id: "dynamic_call", pins: &[
        other(122, "Access.class.getMethod"),
        dynamic(122, "Access.class.getMethod(kind, User.class, Document.class).invoke"),
        term(123, P),
    ] },
    // A local of the checker's spelling, called through its interface method.
    Expect { id: "shadowed_check", pins: &[other(127, "hooks.lookup"), guard(128, "requirePublisher.check"), term(129, P)] },
    Expect { id: "distinct_join", pins: &[
        guard(135, G).within("if (useDraft)"),
        guard(138, G).within_else("if (useDraft)"),
        term(141, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[guard(145, G), term(146, X), other(146, OF)] },
];

pub static LANG: Lang = Lang {
    grammar: "java",
    decl: "static void ",
    container: Some("class "),
    braced_container: true,
    qualifier: Qualifier::Identifier,
    nil_error: false,
    extra_terminal: " publish(doc);",
    comment_terminal: " // publish(doc);",
    expects: EXPECTS,
};
