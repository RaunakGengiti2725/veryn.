//! Ruby: methods of a nested module, a mixed-in checker called bare, a
//! fully qualified checker, `do` blocks that own their calls, calls without
//! parentheses, a statement modifier, `public_send` and a shadowing local
//! called through `call`.
use crate::{Expect, Lang, Layout, Owner, Qualifier, dynamic, guard, loader, other, term};
use veryn_lang::universal::Grammar;

const G: &str = "require_publisher";
const P: &str = "Store.publish";
const X: &str = "Store::DB.execute";
const L: &str = "Store::DB.load_document";

#[rustfmt::skip]
const EXPECTS: &[Expect] = &[
    Expect { id: "straight", pins: &[guard(13, G), term(14, P)] },
    Expect { id: "both_arms", pins: &[
        guard(19, G).within("if urgent"),
        guard(21, G).within_else("if urgent"),
        term(23, P),
    ] },
    Expect { id: "alias", pins: &[guard(28, G), term(29, P)] },
    // The `each` block is its own callable and owns the terminal.
    Expect { id: "stable_loop", pins: &[
        guard(33, G),
        other(34, "channels.each").do_block(),
        term(35, P).nested(),
    ] },
    Expect { id: "failure_exits", pins: &[guard(41, G).within("begin"), term(45, P)] },
    Expect { id: "imported_check", pins: &[guard(49, "Docflow::Auth.require_publisher"), term(50, P)] },
    Expect { id: "sql_key", pins: &[guard(54, G), term(55, X), other(55, "doc.id").bare()] },
    Expect { id: "loader_equal", pins: &[loader(59, L), guard(60, G), term(61, X)] },
    Expect { id: "wrong_resource", pins: &[guard(65, G), term(66, P)] },
    Expect { id: "wrong_principal", pins: &[guard(70, G), term(71, P)] },
    Expect { id: "one_arm", pins: &[guard(75, G).modifier("if urgent"), term(76, P)] },
    Expect { id: "rebound", pins: &[guard(80, G), term(82, P)] },
    Expect { id: "loop_rebound", pins: &[
        guard(86, G),
        other(87, "queue.each").do_block(),
        term(88, P).nested(),
    ] },
    Expect { id: "failure_swallowed", pins: &[guard(95, G).within("begin"), term(99, P)] },
    Expect { id: "sql_wrong_key", pins: &[guard(103, G), term(104, X)] },
    Expect { id: "loader_other", pins: &[
        loader(108, L),
        loader(109, L),
        guard(110, G),
        term(111, X),
        other(111, "other.id").bare(),
    ] },
    // Reflection: the checker is chosen by a runtime symbol. The call names
    // the dispatcher, never the checker.
    Expect { id: "dynamic_call", pins: &[dynamic(115, "Auth.public_send"), term(116, P)] },
    // A local of the checker's spelling, called through `call`.
    Expect { id: "shadowed_check", pins: &[
        other(120, "hooks.lookup"),
        guard(121, "require_publisher.call"),
        term(122, P),
    ] },
    Expect { id: "distinct_join", pins: &[
        guard(128, G).within("if use_draft"),
        guard(131, G).within_else("if use_draft"),
        term(134, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[guard(138, G), term(139, X), other(139, "doc.id").bare()] },
];

pub static LANG: Lang = Lang {
    grammar: "ruby",
    dispatch: Grammar::Ruby,
    decl: "def ",
    owner: Owner::Modules,
    layout: Layout::Indent { colon: false },
    separators: &["."],
    qualifier: Qualifier::Identifier,
    hash_comments: true,
    slash_comments: false,
    triple_quotes: false,
    dispatchers: &["public_send", "send", "__send__"],
    extra_terminal: "; Store.publish(doc)",
    comment_terminal: (" # ", "Store.publish(doc)"),
    expects: EXPECTS,
};
