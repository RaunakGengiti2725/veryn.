//! Elixir: `def`, `if`, `case`, `for` and `with` are all `call` nodes with
//! a target. A definition's name and parameters sit in the head call inside
//! its unfielded argument list; its body is the unfielded do block. A call's
//! argument list is an unfielded child too, so its arguments are selected
//! without a shared argument role. A remote call's target is a dot with the
//! module on the left. An anonymous function call `f.(x)` is dynamic.
use crate::{
    Case, Def, Edge, Neighbor, Observation, Occ, Op as O, Pin, Profile, Role as R, Site, at, edge,
    gap, site,
};
use veryn_core::evidence::UnknownCause;

const RUN: &str = "# fake(1) is a comment lookalike
defmodule Demo do
  def run(doc, n) do
    total = 0
    note = \"fake(2)\"
    if doc == nil do
      log(note)
    else
      total = add(total, Auth.size(inner(n)))
    end
    for x <- items(n) do
      add(x, total)
    end
    f = fn d -> publish(d) end
    publish doc
    total
  end

  defp helper(a) do
    add(a, 1)
  end
end
";

#[rustfmt::skip]
const RUN_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, RUN, 0, "source", None, "", R::Other, None),
    // The definition is a call to def; its head call holds name and parameters.
    /* 1 */ at(O::Function, "def run(doc, n) do…\n  end", 0, "call", None, "do_block", R::Other, Some(0)),
    /* 2 */ at(O::Name, "def «run»", 0, "identifier", Some("target"), "call", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "run«(doc, n)»", 0, "arguments", None, "call", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«doc», n)", 0, "identifier", None, "arguments", R::Parameter, Some(3)),
    /* 5 */ at(O::Name, "(doc, «n»)", 0, "identifier", None, "arguments", R::Parameter, Some(3)),
    /* 6 */ at(O::Block, "do\n    total = 0…\n  end", 0, "do_block", None, "call", R::Body, Some(1)),
    /* 7 */ at(O::Assign, "total = 0", 0, "binary_operator", None, "do_block", R::Other, Some(6)),
    /* 8 */ at(O::Name, "«total» = 0", 0, "identifier", Some("left"), "binary_operator", R::Target, Some(7)),
    /* 9 */ at(O::Literal, "total = «0»", 0, "integer", Some("right"), "binary_operator", R::Value, Some(7)),
    /* 10 */ at(O::Assign, "note = \"fake(2)\"", 0, "binary_operator", None, "do_block", R::Other, Some(6)),
    /* 11 */ at(O::Name, "«note» =", 0, "identifier", Some("left"), "binary_operator", R::Target, Some(10)),
    /* 12 */ at(O::Literal, "\"fake(2)\"", 0, "string", Some("right"), "binary_operator", R::Value, Some(10)),
    // if is a call to if; its do block has no then role of its own.
    /* 13 */ at(O::Conditional, "if doc == nil do…\n    end", 0, "call", None, "do_block", R::Other, Some(6)),
    // A comparison has no common operation.
    /* 14 */ gap(O::Unsupported, "doc == nil", 0, "binary_operator", None, "arguments", R::Other, Some(13)),
    /* 15 */ at(O::Block, "do\n      log(note)…\n    end", 0, "do_block", None, "call", R::Body, Some(13)),
    /* 16 */ at(O::Call, "log(note)", 0, "call", None, "do_block", R::Other, Some(15)),
    /* 17 */ at(O::Name, "log", 0, "identifier", Some("target"), "call", R::Callee, Some(16)),
    // Arguments sit in an unfielded list: no shared argument role.
    /* 18 */ at(O::Name, "log(«note»)", 0, "identifier", None, "arguments", R::Other, Some(16)),
    /* 19 */ at(O::Block, "else\n      total = add(total, Auth.size(inner(n)))\n", 0, "else_block", None, "do_block", R::Else, Some(15)),
    /* 20 */ at(O::Assign, "total = add(total, Auth.size(inner(n)))", 0, "binary_operator", None, "else_block", R::Other, Some(19)),
    /* 21 */ at(O::Name, "«total» = add", 0, "identifier", Some("left"), "binary_operator", R::Target, Some(20)),
    /* 22 */ at(O::Call, "add(total, Auth.size(inner(n)))", 0, "call", Some("right"), "binary_operator", R::Value, Some(20)),
    /* 23 */ at(O::Name, "add", 0, "identifier", Some("target"), "call", R::Callee, Some(22)),
    /* 24 */ at(O::Name, "add(«total», Auth", 0, "identifier", None, "arguments", R::Other, Some(22)),
    /* 25 */ at(O::Call, "Auth.size(inner(n))", 0, "call", None, "arguments", R::Other, Some(22)),
    /* 26 */ at(O::Member, "Auth.size", 0, "dot", Some("target"), "call", R::Callee, Some(25)),
    /* 27 */ at(O::Name, "«Auth».size", 0, "alias", Some("left"), "dot", R::Receiver, Some(26)),
    /* 28 */ at(O::Name, "Auth.«size»", 0, "identifier", Some("right"), "dot", R::Property, Some(26)),
    /* 29 */ at(O::Call, "inner(n)", 0, "call", None, "arguments", R::Other, Some(25)),
    /* 30 */ at(O::Name, "inner", 0, "identifier", Some("target"), "call", R::Callee, Some(29)),
    /* 31 */ at(O::Name, "inner(«n»)", 0, "identifier", None, "arguments", R::Other, Some(29)),
    /* 32 */ at(O::Loop, "for x <- items(n) do…\n    end", 0, "call", None, "do_block", R::Other, Some(6)),
    /* 33 */ at(O::Call, "items(n)", 0, "call", Some("right"), "binary_operator", R::Other, Some(32)),
    /* 34 */ at(O::Name, "items", 0, "identifier", Some("target"), "call", R::Callee, Some(33)),
    /* 35 */ at(O::Name, "items(«n»)", 0, "identifier", None, "arguments", R::Other, Some(33)),
    /* 36 */ at(O::Block, "do\n      add(x, total)\n    end", 0, "do_block", None, "call", R::Body, Some(32)),
    /* 37 */ at(O::Call, "add(x, total)", 0, "call", None, "do_block", R::Other, Some(36)),
    /* 38 */ at(O::Name, "add", 1, "identifier", Some("target"), "call", R::Callee, Some(37)),
    /* 39 */ at(O::Name, "(«x», total)", 0, "identifier", None, "arguments", R::Other, Some(37)),
    /* 40 */ at(O::Name, "(x, «total»)", 0, "identifier", None, "arguments", R::Other, Some(37)),
    /* 41 */ at(O::Assign, "f = fn d -> publish(d) end", 0, "binary_operator", None, "do_block", R::Other, Some(6)),
    /* 42 */ at(O::Name, "«f» = fn", 0, "identifier", Some("left"), "binary_operator", R::Target, Some(41)),
    /* 43 */ at(O::Function, "fn d -> publish(d) end", 0, "anonymous_function", Some("right"), "binary_operator", R::Value, Some(41)),
    /* 44 */ at(O::Parameters, "fn «d» ->", 0, "arguments", Some("left"), "stab_clause", R::Other, Some(43)),
    /* 45 */ at(O::Name, "fn «d» ->", 0, "identifier", None, "arguments", R::Parameter, Some(44)),
    /* 46 */ at(O::Block, "d -> «publish(d)»", 0, "body", Some("right"), "stab_clause", R::Body, Some(43)),
    /* 47 */ at(O::Call, "d -> «publish(d)»", 0, "call", None, "body", R::Other, Some(46)),
    /* 48 */ at(O::Name, "publish", 0, "identifier", Some("target"), "call", R::Callee, Some(47)),
    /* 49 */ at(O::Name, "publish(«d»)", 0, "identifier", None, "arguments", R::Other, Some(47)),
    // A local call without parentheses is explicit call syntax.
    /* 50 */ at(O::Call, "publish doc", 0, "call", None, "do_block", R::Other, Some(6)),
    /* 51 */ at(O::Name, "«publish» doc", 0, "identifier", Some("target"), "call", R::Callee, Some(50)),
    /* 52 */ at(O::Name, "publish «doc»", 0, "identifier", None, "arguments", R::Other, Some(50)),
    /* 53 */ at(O::Name, "«total»\n  end", 0, "identifier", None, "do_block", R::Other, Some(6)),
    /* 54 */ at(O::Function, "defp helper(a) do…\n  end", 0, "call", None, "do_block", R::Other, Some(0)),
    /* 55 */ at(O::Name, "defp «helper»", 0, "identifier", Some("target"), "call", R::Name, Some(54)),
    /* 56 */ at(O::Parameters, "helper«(a)»", 0, "arguments", None, "call", R::Other, Some(54)),
    /* 57 */ at(O::Name, "helper(«a»)", 0, "identifier", None, "arguments", R::Parameter, Some(56)),
    /* 58 */ at(O::Block, "do\n    add(a, 1)\n  end", 0, "do_block", None, "call", R::Body, Some(54)),
    /* 59 */ at(O::Call, "add(a, 1)", 0, "call", None, "do_block", R::Other, Some(58)),
    /* 60 */ at(O::Name, "add", 2, "identifier", Some("target"), "call", R::Callee, Some(59)),
    /* 61 */ at(O::Name, "(«a», 1)", 0, "identifier", None, "arguments", R::Other, Some(59)),
    /* 62 */ at(O::Literal, "(a, «1»)", 0, "integer", None, "arguments", R::Other, Some(59)),
];

#[rustfmt::skip]
const RUN_DEFS: &[Def] = &[
    Def { symbol: "run", disambiguator: 0, at: ("def «run»", 0), span: ("def run(doc, n) do…\n  end", 0) },
    Def { symbol: "run::<anon>", disambiguator: 0, at: ("fn d -> publish(d) end", 0), span: ("fn d -> publish(d) end", 0) },
    Def { symbol: "helper", disambiguator: 0, at: ("defp «helper»", 0), span: ("defp helper(a) do…\n  end", 0) },
];

#[rustfmt::skip]
const RUN_SITES: &[Site] = &[
    site("run", "log", 0, ("log", 0), ("log(note)", 0)),
    site("run", "add", 0, ("add", 0), ("add(total, Auth.size(inner(n)))", 0)),
    Site { qualifier: Some("Auth"), ..site("run", "size", 0, ("Auth.«size»", 0), ("Auth.size(inner(n))", 0)) },
    site("run", "inner", 0, ("inner", 0), ("inner(n)", 0)),
    site("run", "items", 0, ("items", 0), ("items(n)", 0)),
    site("run", "add", 1, ("add", 1), ("add(x, total)", 0)),
    site("run::<anon>", "publish", 0, ("publish", 0), ("publish(d)", 0)),
    site("run", "publish", 0, ("«publish» doc", 0), ("publish doc", 0)),
    site("helper", "add", 0, ("add", 2), ("add(a, 1)", 0)),
];

const PICK: &str = "def pick(b, fun) do
  s = \"ü\"; mark(s)
  fun.(b)
end
";

#[rustfmt::skip]
const PICK_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, PICK, 0, "source", None, "", R::Other, None),
    /* 1 */ at(O::Function, "def pick(b, fun) do…\nend", 0, "call", None, "source", R::Other, Some(0)),
    /* 2 */ at(O::Name, "def «pick»", 0, "identifier", Some("target"), "call", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "pick«(b, fun)»", 0, "arguments", None, "call", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«b», fun)", 0, "identifier", None, "arguments", R::Parameter, Some(3)),
    /* 5 */ at(O::Name, "(b, «fun»)", 0, "identifier", None, "arguments", R::Parameter, Some(3)),
    /* 6 */ at(O::Block, "do\n  s…\nend", 0, "do_block", None, "call", R::Body, Some(1)),
    /* 7 */ at(O::Assign, "s = \"ü\"", 0, "binary_operator", None, "do_block", R::Other, Some(6)),
    /* 8 */ at(O::Name, "«s» = ", 0, "identifier", Some("left"), "binary_operator", R::Target, Some(7)),
    /* 9 */ at(O::Literal, "\"ü\"", 0, "string", Some("right"), "binary_operator", R::Value, Some(7)),
    /* 10 */ at(O::Call, "mark(s)", 0, "call", None, "do_block", R::Other, Some(6)),
    /* 11 */ at(O::Name, "mark", 0, "identifier", Some("target"), "call", R::Callee, Some(10)),
    /* 12 */ at(O::Name, "mark(«s»)", 0, "identifier", None, "arguments", R::Other, Some(10)),
    // Calling an anonymous function: a dot with no right side, dynamic.
    /* 13 */ at(O::Call, "fun.(b)", 0, "call", None, "do_block", R::Other, Some(6)),
    /* 14 */ gap(O::Unsupported, "fun.", 0, "dot", Some("target"), "call", R::Callee, Some(13)),
    /* 15 */ at(O::Name, "«fun».(b)", 0, "identifier", Some("left"), "dot", R::Receiver, Some(14)),
    /* 16 */ at(O::Name, "fun.(«b»)", 0, "identifier", None, "arguments", R::Other, Some(13)),
];

#[rustfmt::skip]
const PICK_SITES: &[Site] = &[
    site("pick", "mark", 0, ("mark", 0), ("mark(s)", 0)),
    Site { hint: "<dynamic>", name: None, qualifier: Some("fun"), ..site("pick", "", 0, ("fun.(b)", 0), ("fun.(b)", 0)) },
];

const FORMS: &str = "defmodule Forms do
  def go(doc) do
    publish(doc)
    case doc do
      nil -> log(doc)
      _ -> publish(load(doc))
    end
    with {:ok, d} <- fetch(doc) do
      publish(d)
    end
    M.publish(doc)
  end
end
";

#[rustfmt::skip]
const FORMS_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, FORMS, 0, "source", None, "", R::Other, None),
    /* 1 */ at(O::Function, "def go(doc) do…\n  end", 0, "call", None, "do_block", R::Other, Some(0)),
    /* 2 */ at(O::Name, "def «go»", 0, "identifier", Some("target"), "call", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "go«(doc)»", 0, "arguments", None, "call", R::Other, Some(1)),
    /* 4 */ at(O::Name, "go(«doc»)", 0, "identifier", None, "arguments", R::Parameter, Some(3)),
    /* 5 */ at(O::Block, "do\n    publish(doc)…\n  end", 0, "do_block", None, "call", R::Body, Some(1)),
    /* 6 */ at(O::Call, "publish(doc)", 0, "call", None, "do_block", R::Other, Some(5)),
    /* 7 */ at(O::Name, "publish", 0, "identifier", Some("target"), "call", R::Callee, Some(6)),
    /* 8 */ at(O::Name, "publish(«doc»)", 0, "identifier", None, "arguments", R::Other, Some(6)),
    // case is a call to case; calls in its clauses belong to the definition.
    /* 9 */ at(O::Conditional, "case doc do…\n    end", 0, "call", None, "do_block", R::Other, Some(5)),
    /* 10 */ at(O::Name, "case «doc»", 0, "identifier", None, "arguments", R::Other, Some(9)),
    /* 11 */ at(O::Block, "do\n      nil…\n    end", 0, "do_block", None, "call", R::Body, Some(9)),
    /* 12 */ at(O::Call, "log(doc)", 0, "call", None, "body", R::Other, Some(11)),
    /* 13 */ at(O::Name, "log", 0, "identifier", Some("target"), "call", R::Callee, Some(12)),
    /* 14 */ at(O::Name, "log(«doc»)", 0, "identifier", None, "arguments", R::Other, Some(12)),
    /* 15 */ at(O::Call, "publish(load(doc))", 0, "call", None, "body", R::Other, Some(11)),
    /* 16 */ at(O::Name, "«publish»(load", 0, "identifier", Some("target"), "call", R::Callee, Some(15)),
    /* 17 */ at(O::Call, "load(doc)", 0, "call", None, "arguments", R::Other, Some(15)),
    /* 18 */ at(O::Name, "load", 0, "identifier", Some("target"), "call", R::Callee, Some(17)),
    /* 19 */ at(O::Name, "load(«doc»)", 0, "identifier", None, "arguments", R::Other, Some(17)),
    // with is a call to with; the call in its clause is real.
    /* 20 */ at(O::Conditional, "with {:ok, d} <- fetch(doc) do…\n    end", 0, "call", None, "do_block", R::Other, Some(5)),
    /* 21 */ at(O::Call, "fetch(doc)", 0, "call", Some("right"), "binary_operator", R::Other, Some(20)),
    /* 22 */ at(O::Name, "fetch", 0, "identifier", Some("target"), "call", R::Callee, Some(21)),
    /* 23 */ at(O::Name, "fetch(«doc»)", 0, "identifier", None, "arguments", R::Other, Some(21)),
    /* 24 */ at(O::Block, "do\n      publish(d)\n    end", 0, "do_block", None, "call", R::Body, Some(20)),
    /* 25 */ at(O::Call, "publish(d)", 0, "call", None, "do_block", R::Other, Some(24)),
    /* 26 */ at(O::Name, "«publish»(d)", 0, "identifier", Some("target"), "call", R::Callee, Some(25)),
    /* 27 */ at(O::Name, "publish(«d»)", 0, "identifier", None, "arguments", R::Other, Some(25)),
    /* 28 */ at(O::Call, "M.publish(doc)", 0, "call", None, "do_block", R::Other, Some(5)),
    /* 29 */ at(O::Member, "M.publish", 0, "dot", Some("target"), "call", R::Callee, Some(28)),
    /* 30 */ at(O::Name, "«M».publish", 0, "alias", Some("left"), "dot", R::Receiver, Some(29)),
    /* 31 */ at(O::Name, "M.«publish»", 0, "identifier", Some("right"), "dot", R::Property, Some(29)),
    /* 32 */ at(O::Name, "M.publish(«doc»)", 0, "identifier", None, "arguments", R::Other, Some(28)),
];

#[rustfmt::skip]
const FORMS_SITES: &[Site] = &[
    site("go", "publish", 0, ("publish", 0), ("publish(doc)", 0)),
    site("go", "log", 0, ("log", 0), ("log(doc)", 0)),
    site("go", "publish", 1, ("«publish»(load", 0), ("publish(load(doc))", 0)),
    site("go", "load", 0, ("load", 0), ("load(doc)", 0)),
    site("go", "fetch", 0, ("fetch", 0), ("fetch(doc)", 0)),
    site("go", "publish", 2, ("«publish»(d)", 0), ("publish(d)", 0)),
    Site { qualifier: Some("M"), ..site("go", "publish", 3, ("M.«publish»", 0), ("M.publish(doc)", 0)) },
];

#[rustfmt::skip]
const EDGES: &[Edge] = &[
    edge("call", &["target"], R::Callee),
    edge("call", &["#0:arguments", "#0:call", "target"], R::Name),
    edge("call", &["#1:do_block"], R::Body),
    edge("arguments", &["#*"], R::Parameter),
    edge("anonymous_function", &["#0:stab_clause", "right"], R::Body),
    edge("binary_operator", &["left"], R::Target),
    edge("binary_operator", &["right"], R::Value),
    edge("dot", &["left"], R::Receiver),
    edge("dot", &["right"], R::Property),
    edge("do_block", &["#*:else_block"], R::Else),
];

/// A comment, a string and a capture holding call lookalikes.
const LOOKALIKES: &str = "# fake(1)
defmodule L do
  def ok(x) do
    s = \"fake(2)\"
    c = &Auth.fake/2
    a(x)
  end
end
";

/// A quoted block is unsupported; the call inside it is not reported.
const QUOTE: &str = "def q(doc) do
  quote do
    publish(doc)
  end
end
";

pub static PROFILE: Profile = Profile {
    extension: "ex",
    id: "elixir",
    version: "0.3.5",
    language: || tree_sitter_elixir::LANGUAGE.into(),
    records: &[
        Case {
            id: "elixir-run",
            path: "lib/run.ex",
            source: RUN,
            ops: RUN_OPS,
            defs: RUN_DEFS,
            sites: RUN_SITES,
            pins: &[],
        },
        Case {
            id: "elixir-pick",
            path: "lib/pick.exs",
            source: PICK,
            ops: PICK_OPS,
            defs: &[Def {
                symbol: "pick",
                disambiguator: 0,
                at: ("def «pick»", 0),
                span: ("def pick(b, fun) do…\nend", 0),
            }],
            sites: PICK_SITES,
            // A two-byte ü precedes the call on this line.
            pins: &[
                Pin {
                    text: "mark(s)",
                    nth: 0,
                    line: 2,
                    column: 13,
                },
                Pin {
                    text: "mark(«s»)",
                    nth: 0,
                    line: 2,
                    column: 18,
                },
            ],
        },
        Case {
            id: "elixir-forms",
            path: "lib/forms.ex",
            source: FORMS,
            ops: FORMS_OPS,
            defs: &[Def {
                symbol: "go",
                disambiguator: 0,
                at: ("def «go»", 0),
                span: ("def go(doc) do…\n  end", 0),
            }],
            sites: FORMS_SITES,
            pins: &[],
        },
    ],
    // The parameter list is never closed.
    malformed: Neighbor {
        path: "lib/bad.ex",
        source: "def broken(x do\n  mark(x)\nend\n",
    },
    missing_after: ("end\n", 0),
    sibling: Neighbor {
        path: "app/other.ex",
        source: "def other() do\n  mark(2)\nend\n",
    },
    shared: "mark",
    edges: EDGES,
    receivers: &[("dot", "left")],
    calleeless: &[],
    observations: &[
        Observation {
            id: "elixir-lookalikes",
            path: "lib/look.ex",
            source: LOOKALIKES,
            note: "",
            complete: true,
            diagnostics: &[],
            defs: &[Def {
                symbol: "ok",
                disambiguator: 0,
                at: ("def «ok»", 0),
                span: ("def ok(x) do…\n  end", 0),
            }],
            sites: &[site("ok", "a", 0, ("«a»(x)", 0), ("a(x)", 0))],
        },
        Observation {
            id: "elixir-quote",
            path: "lib/quote.ex",
            source: QUOTE,
            note: "a quoted block is unsupported and its inner call is not reported",
            complete: false,
            diagnostics: &[(UnknownCause::UnsupportedConstruct, ("quote", 0))],
            defs: &[Def {
                symbol: "q",
                disambiguator: 0,
                at: ("def «q»", 0),
                span: ("def q(doc) do…\nend", 0),
            }],
            sites: &[],
        },
    ],
};
