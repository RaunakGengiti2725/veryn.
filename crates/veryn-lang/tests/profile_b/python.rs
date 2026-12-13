//! Python: call with the callee in the function field, attribute receivers,
//! a default parameter, chained assignment targets, a comprehension, an empty
//! suite, and callees that are a subscript or another call's result.
use crate::{
    Case, Def, Edge, Neighbor, Observation, Occ, Op as O, Pin, Profile, Role as R, Site, at, edge,
    gap, site,
};

const RUN: &str = "# fake(1) is a comment lookalike
def run(path, n=3):
    total = 0
    self.cfg.limit = n
    a = b = n
    note = \"add(9)\"
    if path is None:
        return 0
    else:
        total = add(total, len(path))
    for i in range(n):
        total = add(total, inc(i))
    sq = [inc(x) for x in range(n)]
    twice = lambda v: add(v, v)
    def inner(v):
        pass
    log.info(note)
    return total
";

#[rustfmt::skip]
const RUN_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, RUN, 0, "module", None, "", R::Other, None),
    /* 1 */ at(O::Function, "def run(…return total", 0, "function_definition", None, "module", R::Other, Some(0)),
    /* 2 */ at(O::Name, "run", 0, "identifier", Some("name"), "function_definition", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(path, n=3)", 0, "parameters", Some("parameters"), "function_definition", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«path», n", 0, "identifier", None, "parameters", R::Parameter, Some(3)),
    /* 5 */ at(O::Name, "«n»=3", 0, "identifier", Some("name"), "default_parameter", R::Parameter, Some(3)),
    /* 6 */ at(O::Literal, "n=«3»", 0, "integer", Some("value"), "default_parameter", R::Initializer, Some(3)),
    /* 7 */ at(O::Block, "total = 0…return total", 0, "block", Some("body"), "function_definition", R::Body, Some(1)),
    /* 8 */ at(O::Assign, "total = 0", 0, "assignment", None, "expression_statement", R::Other, Some(7)),
    /* 9 */ at(O::Name, "«total» = 0", 0, "identifier", Some("left"), "assignment", R::Target, Some(8)),
    /* 10 */ at(O::Literal, "total = «0»", 0, "integer", Some("right"), "assignment", R::Value, Some(8)),
    /* 11 */ at(O::Assign, "self.cfg.limit = n", 0, "assignment", None, "expression_statement", R::Other, Some(7)),
    /* 12 */ at(O::Member, "self.cfg.limit", 0, "attribute", Some("left"), "assignment", R::Target, Some(11)),
    /* 13 */ at(O::Member, "self.cfg", 0, "attribute", Some("object"), "attribute", R::Receiver, Some(12)),
    /* 14 */ at(O::Name, "self", 0, "identifier", Some("object"), "attribute", R::Receiver, Some(13)),
    /* 15 */ at(O::Name, "self.«cfg»", 0, "identifier", Some("attribute"), "attribute", R::Property, Some(13)),
    /* 16 */ at(O::Name, "cfg.«limit»", 0, "identifier", Some("attribute"), "attribute", R::Property, Some(12)),
    /* 17 */ at(O::Name, "limit = «n»", 0, "identifier", Some("right"), "assignment", R::Value, Some(11)),
    // Chained targets nest: the value of a = ... is the assignment b = n.
    /* 18 */ at(O::Assign, "a = b = n", 0, "assignment", None, "expression_statement", R::Other, Some(7)),
    /* 19 */ at(O::Name, "«a» = b", 0, "identifier", Some("left"), "assignment", R::Target, Some(18)),
    /* 20 */ at(O::Assign, "b = n", 0, "assignment", Some("right"), "assignment", R::Value, Some(18)),
    /* 21 */ at(O::Name, "«b» = n", 0, "identifier", Some("left"), "assignment", R::Target, Some(20)),
    /* 22 */ at(O::Name, "b = «n»", 0, "identifier", Some("right"), "assignment", R::Value, Some(20)),
    /* 23 */ at(O::Assign, "note = \"add(9)\"", 0, "assignment", None, "expression_statement", R::Other, Some(7)),
    /* 24 */ at(O::Name, "«note» = ", 0, "identifier", Some("left"), "assignment", R::Target, Some(23)),
    /* 25 */ at(O::Literal, "\"add(9)\"", 0, "string", Some("right"), "assignment", R::Value, Some(23)),
    /* 26 */ at(O::Conditional, "if path is None:…len(path))", 0, "if_statement", None, "block", R::Other, Some(7)),
    /* 27 */ gap(O::Unsupported, "path is None", 0, "comparison_operator", Some("condition"), "if_statement", R::Test, Some(26)),
    // A one-statement suite spans exactly its statement.
    /* 28 */ at(O::Block, "return 0", 0, "block", Some("consequence"), "if_statement", R::Then, Some(26)),
    /* 29 */ at(O::Return, "return 0", 0, "return_statement", None, "block", R::Other, Some(28)),
    /* 30 */ at(O::Literal, "return «0»", 0, "integer", None, "return_statement", R::Value, Some(29)),
    /* 31 */ at(O::Block, "total = add(total, len(path))", 0, "block", Some("body"), "else_clause", R::Else, Some(26)),
    /* 32 */ at(O::Assign, "total = add(total, len(path))", 0, "assignment", None, "expression_statement", R::Other, Some(31)),
    /* 33 */ at(O::Name, "«total» = add(total, len", 0, "identifier", Some("left"), "assignment", R::Target, Some(32)),
    /* 34 */ at(O::Call, "add(total, len(path))", 0, "call", Some("right"), "assignment", R::Value, Some(32)),
    /* 35 */ at(O::Name, "add", 1, "identifier", Some("function"), "call", R::Callee, Some(34)),
    /* 36 */ at(O::Arguments, "(total, len(path))", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(34)),
    /* 37 */ at(O::Name, "add(«total», len", 0, "identifier", None, "argument_list", R::Argument, Some(36)),
    /* 38 */ at(O::Call, "len(path)", 0, "call", None, "argument_list", R::Argument, Some(36)),
    /* 39 */ at(O::Name, "len", 0, "identifier", Some("function"), "call", R::Callee, Some(38)),
    /* 40 */ at(O::Arguments, "len«(path)»", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(38)),
    /* 41 */ at(O::Name, "len(«path»)", 0, "identifier", None, "argument_list", R::Argument, Some(40)),
    /* 42 */ at(O::Loop, "for i in range(n):…inc(i))", 0, "for_statement", None, "block", R::Other, Some(7)),
    /* 43 */ at(O::Name, "for «i» in", 0, "identifier", Some("left"), "for_statement", R::Target, Some(42)),
    /* 44 */ at(O::Call, "range(n)", 0, "call", Some("right"), "for_statement", R::Iterable, Some(42)),
    /* 45 */ at(O::Name, "range", 0, "identifier", Some("function"), "call", R::Callee, Some(44)),
    /* 46 */ at(O::Arguments, "range«(n)»", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(44)),
    /* 47 */ at(O::Name, "range(«n»)", 0, "identifier", None, "argument_list", R::Argument, Some(46)),
    /* 48 */ at(O::Block, "total = add(total, inc(i))", 0, "block", Some("body"), "for_statement", R::Body, Some(42)),
    /* 49 */ at(O::Assign, "total = add(total, inc(i))", 0, "assignment", None, "expression_statement", R::Other, Some(48)),
    /* 50 */ at(O::Name, "«total» = add(total, inc", 0, "identifier", Some("left"), "assignment", R::Target, Some(49)),
    /* 51 */ at(O::Call, "add(total, inc(i))", 0, "call", Some("right"), "assignment", R::Value, Some(49)),
    /* 52 */ at(O::Name, "add", 2, "identifier", Some("function"), "call", R::Callee, Some(51)),
    /* 53 */ at(O::Arguments, "(total, inc(i))", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(51)),
    /* 54 */ at(O::Name, "add(«total», inc", 0, "identifier", None, "argument_list", R::Argument, Some(53)),
    /* 55 */ at(O::Call, "inc(i)", 0, "call", None, "argument_list", R::Argument, Some(53)),
    /* 56 */ at(O::Name, "inc", 0, "identifier", Some("function"), "call", R::Callee, Some(55)),
    /* 57 */ at(O::Arguments, "(i)", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(55)),
    /* 58 */ at(O::Name, "inc(«i»)", 0, "identifier", None, "argument_list", R::Argument, Some(57)),
    // A comprehension is its own iteration: unmodeled, calls readable inside.
    /* 59 */ at(O::Assign, "sq = [inc(x) for x in range(n)]", 0, "assignment", None, "expression_statement", R::Other, Some(7)),
    /* 60 */ at(O::Name, "«sq» =", 0, "identifier", Some("left"), "assignment", R::Target, Some(59)),
    /* 61 */ gap(O::Unsupported, "[inc(x) for x in range(n)]", 0, "list_comprehension", Some("right"), "assignment", R::Value, Some(59)),
    /* 62 */ at(O::Call, "inc(x)", 0, "call", Some("body"), "list_comprehension", R::Other, Some(61)),
    /* 63 */ at(O::Name, "inc", 1, "identifier", Some("function"), "call", R::Callee, Some(62)),
    /* 64 */ at(O::Arguments, "(x)", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(62)),
    /* 65 */ at(O::Name, "inc(«x»)", 0, "identifier", None, "argument_list", R::Argument, Some(64)),
    /* 66 */ at(O::Call, "range(n)", 1, "call", Some("right"), "for_in_clause", R::Other, Some(61)),
    /* 67 */ at(O::Name, "range", 1, "identifier", Some("function"), "call", R::Callee, Some(66)),
    /* 68 */ at(O::Arguments, "range«(n)»", 1, "argument_list", Some("arguments"), "call", R::Arguments, Some(66)),
    /* 69 */ at(O::Name, "range(«n»)", 1, "identifier", None, "argument_list", R::Argument, Some(68)),
    /* 70 */ at(O::Assign, "twice = lambda v: add(v, v)", 0, "assignment", None, "expression_statement", R::Other, Some(7)),
    /* 71 */ at(O::Name, "«twice» =", 0, "identifier", Some("left"), "assignment", R::Target, Some(70)),
    /* 72 */ at(O::Function, "lambda v: add(v, v)", 0, "lambda", Some("right"), "assignment", R::Value, Some(70)),
    /* 73 */ at(O::Parameters, "lambda «v»:", 0, "lambda_parameters", Some("parameters"), "lambda", R::Other, Some(72)),
    /* 74 */ at(O::Name, "lambda «v»:", 0, "identifier", None, "lambda_parameters", R::Parameter, Some(73)),
    /* 75 */ at(O::Call, "add(v, v)", 0, "call", Some("body"), "lambda", R::Body, Some(72)),
    /* 76 */ at(O::Name, "add", 3, "identifier", Some("function"), "call", R::Callee, Some(75)),
    /* 77 */ at(O::Arguments, "(v, v)", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(75)),
    /* 78 */ at(O::Name, "(«v», v)", 0, "identifier", None, "argument_list", R::Argument, Some(77)),
    /* 79 */ at(O::Name, "(v, «v»)", 0, "identifier", None, "argument_list", R::Argument, Some(77)),
    // A nested definition whose suite holds only pass.
    /* 80 */ at(O::Function, "def inner(v):\n        pass", 0, "function_definition", None, "block", R::Other, Some(7)),
    /* 81 */ at(O::Name, "inner", 0, "identifier", Some("name"), "function_definition", R::Name, Some(80)),
    /* 82 */ at(O::Parameters, "(v)", 0, "parameters", Some("parameters"), "function_definition", R::Other, Some(80)),
    /* 83 */ at(O::Name, "(«v»)", 0, "identifier", None, "parameters", R::Parameter, Some(82)),
    /* 84 */ at(O::Block, "pass", 0, "block", Some("body"), "function_definition", R::Body, Some(80)),
    /* 85 */ at(O::Call, "log.info(note)", 0, "call", None, "expression_statement", R::Other, Some(7)),
    /* 86 */ at(O::Member, "log.info", 0, "attribute", Some("function"), "call", R::Callee, Some(85)),
    /* 87 */ at(O::Name, "log", 0, "identifier", Some("object"), "attribute", R::Receiver, Some(86)),
    /* 88 */ at(O::Name, "info", 0, "identifier", Some("attribute"), "attribute", R::Property, Some(86)),
    /* 89 */ at(O::Arguments, "(note)", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(85)),
    /* 90 */ at(O::Name, "(«note»)", 0, "identifier", None, "argument_list", R::Argument, Some(89)),
    /* 91 */ at(O::Return, "return total", 0, "return_statement", None, "block", R::Other, Some(7)),
    /* 92 */ at(O::Name, "return «total»", 0, "identifier", None, "return_statement", R::Value, Some(91)),
];

#[rustfmt::skip]
const RUN_DEFS: &[Def] = &[
    Def { symbol: "run", disambiguator: 0, at: ("run", 0), span: ("def run(…return total", 0) },
    Def { symbol: "run::<anon>", disambiguator: 0, at: ("lambda v", 0), span: ("lambda v: add(v, v)", 0) },
    Def { symbol: "run::inner", disambiguator: 0, at: ("inner", 0), span: ("def inner(v):\n        pass", 0) },
];

#[rustfmt::skip]
const RUN_SITES: &[Site] = &[
    site("run", "add", 0, ("add", 1), ("add(total, len(path))", 0)),
    site("run", "len", 0, ("len", 0), ("len(path)", 0)),
    site("run", "range", 0, ("range", 0), ("range(n)", 0)),
    site("run", "add", 1, ("add", 2), ("add(total, inc(i))", 0)),
    site("run", "inc", 0, ("inc", 0), ("inc(i)", 0)),
    site("run", "inc", 1, ("inc", 1), ("inc(x)", 0)),
    site("run", "range", 1, ("range", 1), ("range(n)", 1)),
    site("run::<anon>", "add", 0, ("add", 3), ("add(v, v)", 0)),
    Site { qualifier: Some("log"), ..site("run", "info", 0, ("info", 0), ("log.info(note)", 0)) },
];

const PICK: &str = "def pick(fns, obj, name):
    é = \"ü\"; mark(é)
    out = fns[0](inner(1))
    return getattr(obj, name)(inner(2))
";

#[rustfmt::skip]
const PICK_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, PICK, 0, "module", None, "", R::Other, None),
    /* 1 */ at(O::Function, "def pick(…(inner(2))", 0, "function_definition", None, "module", R::Other, Some(0)),
    /* 2 */ at(O::Name, "pick", 0, "identifier", Some("name"), "function_definition", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(fns, obj, name)", 0, "parameters", Some("parameters"), "function_definition", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«fns», obj", 0, "identifier", None, "parameters", R::Parameter, Some(3)),
    /* 5 */ at(O::Name, "fns, «obj», name)", 0, "identifier", None, "parameters", R::Parameter, Some(3)),
    /* 6 */ at(O::Name, "obj, «name»):", 0, "identifier", None, "parameters", R::Parameter, Some(3)),
    /* 7 */ at(O::Block, "é = …(inner(2))", 0, "block", Some("body"), "function_definition", R::Body, Some(1)),
    /* 8 */ at(O::Assign, "é = \"ü\"", 0, "assignment", None, "expression_statement", R::Other, Some(7)),
    /* 9 */ at(O::Name, "«é» = ", 0, "identifier", Some("left"), "assignment", R::Target, Some(8)),
    /* 10 */ at(O::Literal, "\"ü\"", 0, "string", Some("right"), "assignment", R::Value, Some(8)),
    /* 11 */ at(O::Call, "mark(é)", 0, "call", None, "expression_statement", R::Other, Some(7)),
    /* 12 */ at(O::Name, "mark", 0, "identifier", Some("function"), "call", R::Callee, Some(11)),
    /* 13 */ at(O::Arguments, "(é)", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(11)),
    /* 14 */ at(O::Name, "(«é»)", 0, "identifier", None, "argument_list", R::Argument, Some(13)),
    /* 15 */ at(O::Assign, "out = fns[0](inner(1))", 0, "assignment", None, "expression_statement", R::Other, Some(7)),
    /* 16 */ at(O::Name, "«out» =", 0, "identifier", Some("left"), "assignment", R::Target, Some(15)),
    /* 17 */ at(O::Call, "fns[0](inner(1))", 0, "call", Some("right"), "assignment", R::Value, Some(15)),
    /* 18 */ gap(O::Unsupported, "fns[0]", 0, "subscript", Some("function"), "call", R::Callee, Some(17)),
    /* 19 */ at(O::Arguments, "(inner(1))", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(17)),
    /* 20 */ at(O::Call, "inner(1)", 0, "call", None, "argument_list", R::Argument, Some(19)),
    /* 21 */ at(O::Name, "inner", 0, "identifier", Some("function"), "call", R::Callee, Some(20)),
    /* 22 */ at(O::Arguments, "(1)", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(20)),
    /* 23 */ at(O::Literal, "(«1»)", 0, "integer", None, "argument_list", R::Argument, Some(22)),
    /* 24 */ at(O::Return, "return getattr(obj, name)(inner(2))", 0, "return_statement", None, "block", R::Other, Some(7)),
    // The callee is the result of getattr: dynamic, while getattr itself is a call.
    /* 25 */ at(O::Call, "getattr(obj, name)(inner(2))", 0, "call", None, "return_statement", R::Value, Some(24)),
    /* 26 */ at(O::Call, "getattr(obj, name)", 0, "call", Some("function"), "call", R::Callee, Some(25)),
    /* 27 */ at(O::Name, "getattr", 0, "identifier", Some("function"), "call", R::Callee, Some(26)),
    /* 28 */ at(O::Arguments, "(obj, name)", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(26)),
    /* 29 */ at(O::Name, "(«obj», name)", 0, "identifier", None, "argument_list", R::Argument, Some(28)),
    /* 30 */ at(O::Name, "(obj, «name»)", 0, "identifier", None, "argument_list", R::Argument, Some(28)),
    /* 31 */ at(O::Arguments, "(inner(2))", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(25)),
    /* 32 */ at(O::Call, "inner(2)", 0, "call", None, "argument_list", R::Argument, Some(31)),
    /* 33 */ at(O::Name, "inner", 1, "identifier", Some("function"), "call", R::Callee, Some(32)),
    /* 34 */ at(O::Arguments, "(2)", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(32)),
    /* 35 */ at(O::Literal, "(«2»)", 0, "integer", None, "argument_list", R::Argument, Some(34)),
];

#[rustfmt::skip]
const PICK_SITES: &[Site] = &[
    site("pick", "mark", 0, ("mark", 0), ("mark(é)", 0)),
    Site { hint: "<dynamic>", name: None, ..site("pick", "", 0, ("fns[0]", 0), ("fns[0](inner(1))", 0)) },
    site("pick", "inner", 0, ("inner", 0), ("inner(1)", 0)),
    Site { hint: "<dynamic>", name: None, ..site("pick", "", 1, ("getattr", 0), ("getattr(obj, name)(inner(2))", 0)) },
    site("pick", "getattr", 0, ("getattr", 0), ("getattr(obj, name)", 0)),
    site("pick", "inner", 1, ("inner", 1), ("inner(2)", 0)),
];

#[rustfmt::skip]
const EDGES: &[Edge] = &[
    edge("function_definition", &["name"], R::Name),
    edge("function_definition", &["body"], R::Body),
    edge("parameters", &["#*:identifier"], R::Parameter),
    edge("parameters", &["#*:default_parameter", "name"], R::Parameter),
    edge("parameters", &["#*:default_parameter", "value"], R::Initializer),
    edge("assignment", &["left"], R::Target),
    edge("assignment", &["right"], R::Value),
    edge("attribute", &["object"], R::Receiver),
    edge("attribute", &["attribute"], R::Property),
    edge("call", &["function"], R::Callee),
    edge("call", &["arguments"], R::Arguments),
    edge("argument_list", &["#*"], R::Argument),
    edge("if_statement", &["condition"], R::Test),
    edge("if_statement", &["consequence"], R::Then),
    edge("if_statement", &["alternative:else_clause", "body"], R::Else),
    edge("for_statement", &["left"], R::Target),
    edge("for_statement", &["right"], R::Iterable),
    edge("for_statement", &["body"], R::Body),
    edge("return_statement", &["#0"], R::Value),
    edge("lambda", &["body"], R::Body),
    edge("lambda_parameters", &["#*:identifier"], R::Parameter),
];

/// Code that never runs: if False, and if TYPE_CHECKING at runtime.
const DEAD: &str = "from typing import TYPE_CHECKING
if False:
    dead(1)
if TYPE_CHECKING:
    typed(2)
";

pub static PROFILE: Profile = Profile {
    extension: "py",
    id: "python",
    version: "0.25.0",
    language: || tree_sitter_python::LANGUAGE.into(),
    records: &[
        Case {
            id: "python-run",
            path: "pkg/run.py",
            source: RUN,
            ops: RUN_OPS,
            defs: RUN_DEFS,
            sites: RUN_SITES,
            pins: &[],
        },
        Case {
            id: "python-pick",
            path: "pkg/pick.py",
            source: PICK,
            ops: PICK_OPS,
            defs: &[Def {
                symbol: "pick",
                disambiguator: 0,
                at: ("pick", 0),
                span: ("def pick(…(inner(2))", 0),
            }],
            sites: PICK_SITES,
            // Two-byte é and two-byte ü precede the call on this line.
            pins: &[
                Pin {
                    text: "mark(é)",
                    nth: 0,
                    line: 2,
                    column: 16,
                },
                Pin {
                    text: "(«é»)",
                    nth: 0,
                    line: 2,
                    column: 21,
                },
            ],
        },
    ],
    // The unclosed argument list leaves one error starting at the call.
    malformed: Neighbor {
        path: "pkg/bad.py",
        source: "def broken(x):\n    mark(x\n",
    },
    missing_after: ("(x):\n    ", 0),
    sibling: Neighbor {
        path: "lib/other.py",
        source: "def other():\n    mark(2)\n",
    },
    shared: "mark",
    edges: EDGES,
    receivers: &[("attribute", "object")],
    calleeless: &[],
    observations: &[Observation {
        id: "python-dead-branches",
        path: "pkg/dead.py",
        source: DEAD,
        note: "dead(1) under if False and typed(2) under if TYPE_CHECKING are indexed as module calls although neither runs (syntax only)",
        complete: true,
        diagnostics: &[],
        defs: &[],
        sites: &[
            site("<module>", "dead", 0, ("dead", 0), ("dead(1)", 0)),
            site("<module>", "typed", 0, ("typed", 0), ("typed(2)", 0)),
        ],
    }],
};
