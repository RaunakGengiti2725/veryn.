//! C#: static methods of one static class, `using static` calls,
//! a type-alias qualified checker, try/catch and an indexed delegate call.
use crate::{Expect, Lang, Qualifier, dynamic, guard, loader, other, term};

const G: &str = "RequirePublisher";
const P: &str = "Publish";
const X: &str = "Db.Execute";
const L: &str = "Db.LoadDocument";

#[rustfmt::skip]
const EXPECTS: &[Expect] = &[
    Expect { id: "straight", pins: &[guard(16, G), term(17, P)] },
    Expect { id: "both_arms", pins: &[
        guard(24, G).within("if (urgent)"),
        guard(28, G).within_else("if (urgent)"),
        term(30, P),
    ] },
    Expect { id: "alias", pins: &[guard(36, G), term(37, P)] },
    Expect { id: "stable_loop", pins: &[guard(42, G), term(45, P).within("foreach (string channel in channels)")] },
    Expect { id: "failure_exits", pins: &[guard(53, G).within("try"), term(59, P)] },
    Expect { id: "imported_check", pins: &[guard(64, "PublishAccess.RequirePublisher"), term(65, P)] },
    Expect { id: "sql_key", pins: &[guard(70, G), term(71, X)] },
    Expect { id: "loader_equal", pins: &[loader(76, L), guard(77, G), term(78, X)] },
    Expect { id: "wrong_resource", pins: &[guard(83, G), term(84, P)] },
    Expect { id: "wrong_principal", pins: &[guard(89, G), term(90, P)] },
    Expect { id: "one_arm", pins: &[guard(97, G).within("if (urgent)"), term(99, P)] },
    Expect { id: "rebound", pins: &[guard(104, G), term(106, P)] },
    Expect { id: "loop_rebound", pins: &[guard(111, G), term(114, P).within("foreach (Document item in queue)")] },
    Expect { id: "failure_swallowed", pins: &[guard(123, G).within("try"), term(129, P)] },
    Expect { id: "sql_wrong_key", pins: &[guard(134, G), term(135, X)] },
    Expect { id: "loader_other", pins: &[loader(140, L), loader(141, L), guard(142, G), term(143, X)] },
    Expect { id: "dynamic_call", pins: &[dynamic(148, "checks[kind]"), term(149, P)] },
    // A local delegate of the checker's spelling, called with the same syntax.
    Expect { id: "shadowed_check", pins: &[other(154, "hooks.Lookup"), guard(155, G), term(156, P)] },
    Expect { id: "distinct_join", pins: &[
        guard(164, G).within("if (useDraft)"),
        guard(169, G).within_else("if (useDraft)"),
        term(172, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[guard(177, G), term(178, X)] },
];

pub static LANG: Lang = Lang {
    grammar: "csharp",
    decl: "internal static void ",
    container: Some("class "),
    braced_container: true,
    qualifier: Qualifier::Identifier,
    nil_error: false,
    extra_terminal: " Publish(doc);",
    comment_terminal: " // Publish(doc);",
    expects: EXPECTS,
};
