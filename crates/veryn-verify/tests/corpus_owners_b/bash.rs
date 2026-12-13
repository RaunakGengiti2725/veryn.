//! Bash: `function <id> {` functions, sourced checkers called as commands
//! with exit-status guards `if ! <check> ...; then`, `return` commands (each
//! an indexed call), loops over words, loaders in command substitutions, a
//! checker chosen by an array element and a local holding a command name.
use crate::{Expect, Lang, Layout, Owner, Pin, Qualifier, dynamic, guard, loader, other, term};
use veryn_lang::universal::Grammar;

const G: &str = "require_publisher";
const P: &str = "publish";
const X: &str = "execute";
const L: &str = "load_document";

// Every Bash call is a simple command: its words up to the end of the
// command.
const fn g(line: usize) -> Pin {
    guard(line, G).command()
}
const fn t(line: usize, callee: &'static str) -> Pin {
    term(line, callee).command()
}
const fn l(line: usize) -> Pin {
    loader(line, L).command()
}
const fn o(line: usize, callee: &'static str) -> Pin {
    other(line, callee).command()
}
/// `return <status>`, which the index reports as a call named `return`.
const fn r(line: usize) -> Pin {
    o(line, "return")
}

#[rustfmt::skip]
const EXPECTS: &[Expect] = &[
    Expect { id: "straight", pins: &[g(7), r(8), t(10, P)] },
    Expect { id: "both_arms", pins: &[
        g(16).within("if (( urgent )); then"),
        r(17),
        g(20).within_else("if (( urgent )); then"),
        r(21),
        t(24, P),
    ] },
    Expect { id: "alias", pins: &[g(30), r(31), t(33, P)] },
    // The returns after the terminal end the loop body and the function.
    Expect { id: "stable_loop", pins: &[
        g(38),
        r(39),
        t(42, P).within("for channel in $channels; do"),
        r(43),
        r(46),
    ] },
    // The checker's status is kept and tested.
    Expect { id: "failure_exits", pins: &[g(51), r(54), t(56, P)] },
    Expect { id: "imported_check", pins: &[g(61), r(62), t(64, P)] },
    Expect { id: "sql_key", pins: &[g(69), r(70), t(72, X)] },
    // The loader runs in a command substitution.
    Expect { id: "loader_equal", pins: &[l(78), r(79), g(81), r(82), t(84, X)] },
    Expect { id: "wrong_resource", pins: &[g(89), r(90), t(92, P)] },
    Expect { id: "wrong_principal", pins: &[g(97), r(98), t(100, P)] },
    Expect { id: "one_arm", pins: &[g(106).within("if (( urgent )); then"), r(107), t(110, P)] },
    Expect { id: "rebound", pins: &[g(115), r(116), t(119, P)] },
    Expect { id: "loop_rebound", pins: &[
        g(124),
        r(125),
        t(128, P).within("for item in $queue; do"),
        r(129),
        r(133),
    ] },
    // `:` is the empty command of the arm that ignores the failure.
    Expect { id: "failure_swallowed", pins: &[g(138), o(140, ":"), t(142, P)] },
    Expect { id: "sql_wrong_key", pins: &[g(147), r(148), t(150, X)] },
    Expect { id: "loader_other", pins: &[
        l(156),
        r(157),
        l(160),
        r(161),
        g(163),
        r(164),
        t(166, X),
    ] },
    // A command word built from an expansion has no name.
    Expect { id: "dynamic_call", pins: &[
        dynamic(171, "\"${checks[$kind]}\"").command(),
        r(172),
        t(174, P),
    ] },
    // A local of the checker's spelling holds a command name.
    Expect { id: "shadowed_check", pins: &[
        o(179, "hooks_lookup"),
        dynamic(180, "\"$require_publisher\"").command(),
        r(181),
        t(183, P),
    ] },
    Expect { id: "distinct_join", pins: &[
        g(190).within("if (( use_draft )); then"),
        r(191),
        g(195).within_else("if (( use_draft )); then"),
        r(196),
        t(200, P),
    ] },
    Expect { id: "sql_nonliteral", pins: &[g(205), r(206), t(208, X)] },
];

pub static LANG: Lang = Lang {
    grammar: "bash",
    dispatch: Grammar::Bash,
    decl: "function ",
    owner: Owner::File,
    layout: Layout::Indent { colon: false },
    separators: &[],
    qualifier: Qualifier::Identifier,
    hash_comments: true,
    slash_comments: false,
    triple_quotes: false,
    dispatchers: &[],
    extra_terminal: " publish \"$doc\"",
    comment_terminal: (" # ", "publish \"$doc\""),
    expects: EXPECTS,
};
