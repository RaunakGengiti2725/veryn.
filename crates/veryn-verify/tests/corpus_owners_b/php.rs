//! PHP: namespaced functions after the leading `<?php` tag, imported functions,
//! a renamed function import, static calls, a closure called through an array
//! element and a shadowing variable function.
use crate::{Expect, Lang, Layout, Owner, Qualifier, dynamic, guard, loader, other, term};
use veryn_lang::universal::Grammar;

const G: &str = "require_publisher";
const P: &str = "publish";
const X: &str = "Db::execute";
const L: &str = "Db::loadDocument";

#[rustfmt::skip]
const EXPECTS: &[Expect] = &[
    Expect { id: "straight", pins: &[guard(18, G), term(19, P)] },
    Expect { id: "both_arms", pins: &[
        guard(25, G).within("if ($urgent)"),
        guard(27, G).within_else("if ($urgent)"),
        term(29, P),
    ] },
    Expect { id: "alias", pins: &[guard(35, G), term(36, P)] },
    Expect { id: "stable_loop", pins: &[guard(41, G), term(43, P).within("foreach ($channels as $channel)")] },
    Expect { id: "failure_exits", pins: &[guard(50, G).within("try"), term(54, P)] },
    Expect { id: "imported_check", pins: &[guard(59, "ensure_publisher"), term(60, P)] },
    Expect { id: "sql_key", pins: &[guard(65, G), term(66, X)] },
    Expect { id: "loader_equal", pins: &[loader(71, L), guard(72, G), term(73, X)] },
    Expect { id: "wrong_resource", pins: &[guard(78, G), term(79, P)] },
    Expect { id: "wrong_principal", pins: &[guard(84, G), term(85, P)] },
    Expect { id: "one_arm", pins: &[guard(91, G).within("if ($urgent)"), term(93, P)] },
    Expect { id: "rebound", pins: &[guard(98, G), term(100, P)] },
    Expect { id: "loop_rebound", pins: &[guard(105, G), term(107, P).within("foreach ($queue as $item)")] },
    Expect { id: "failure_swallowed", pins: &[guard(115, G).within("try"), term(119, P)] },
    Expect { id: "sql_wrong_key", pins: &[guard(124, G), term(125, X)] },
    Expect { id: "loader_other", pins: &[loader(130, L), loader(131, L), guard(132, G), term(133, X)] },
    // The checker is chosen by an array element: no name.
    Expect { id: "dynamic_call", pins: &[dynamic(138, "$checks[$kind]"), term(139, P)] },
    // A variable function of the checker's spelling is a genuine dynamic
    // call in PHP: the callee is a variable, so the index gives it no name.
    Expect { id: "shadowed_check", pins: &[other(144, "$hooks->lookup"), dynamic(145, "$require_publisher"), term(146, P)] },
    Expect { id: "distinct_join", pins: &[
        guard(152, G).within("if ($useDraft)"),
        guard(155, G).within_else("if ($useDraft)"),
        term(158, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[guard(163, G), term(164, X)] },
];

pub static LANG: Lang = Lang {
    grammar: "php",
    dispatch: Grammar::Php,
    decl: "function ",
    owner: Owner::Namespace,
    layout: Layout::Braces,
    separators: &["::", "->"],
    qualifier: Qualifier::Variable,
    hash_comments: true,
    slash_comments: true,
    triple_quotes: false,
    dispatchers: &[],
    extra_terminal: " publish($doc);",
    comment_terminal: (" // ", "publish($doc);"),
    expects: EXPECTS,
};
