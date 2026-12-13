//! Swift: call_expression with an unfielded callee and a call_suffix, labeled
//! arguments, optional chaining, a trailing closure owned by the call suffix
//! and an unmodeled try. The grammar reuses the name field for parameter
//! names, parameter types and the return type, so name rules pin the kind.
use crate::{
    Case, Def, Edge, Neighbor, Occ, Op as O, Pin, Profile, Role as R, Site, at, edge, gap, site,
};

const RUN: &str = "// fake(1) is a comment lookalike
func run(path: String?, n: Int) -> Int {
    var total = 0
    self.cfg.limit = n
    let note = \"add(9)\"
    if n == 0 {
        return 0
    } else {
        total = add(total, to: scale(by: n))
    }
    for i in items {
        total = add(total, inc(i))
    }
    let size = path?.uppercased()
    log.info(note)
    let r = try? load(inc(n))
    items.map(inc) { add(total, $0) }
    return total
}
";

#[rustfmt::skip]
const RUN_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, RUN, 0, "source_file", None, "", R::Other, None),
    /* 1 */ at(O::Function, "func run(…\n}", 0, "function_declaration", None, "source_file", R::Other, Some(0)),
    /* 2 */ at(O::Name, "func «run»(", 0, "simple_identifier", Some("name"), "function_declaration", R::Name, Some(1)),
    // No parameter list node: each parameter is a direct child.
    /* 3 */ at(O::Name, "(«path»: String?", 0, "simple_identifier", Some("name"), "parameter", R::Parameter, Some(1)),
    /* 4 */ at(O::Block, "{\n    var total…\n}", 0, "function_body", Some("body"), "function_declaration", R::Body, Some(1)),
    /* 5 */ at(O::Assign, "var total = 0", 0, "property_declaration", None, "statements", R::Other, Some(4)),
    /* 6 */ at(O::Name, "var «total» = 0", 0, "simple_identifier", Some("bound_identifier"), "pattern", R::Target, Some(5)),
    /* 7 */ at(O::Literal, "total = «0»", 0, "integer_literal", Some("value"), "property_declaration", R::Value, Some(5)),
    /* 8 */ at(O::Assign, "self.cfg.limit = n", 0, "assignment", None, "statements", R::Other, Some(4)),
    /* 9 */ at(O::Member, "self.cfg.limit", 0, "navigation_expression", None, "directly_assignable_expression", R::Target, Some(8)),
    /* 10 */ at(O::Member, "self.cfg", 0, "navigation_expression", Some("target"), "navigation_expression", R::Receiver, Some(9)),
    /* 11 */ at(O::Name, "self", 0, "self_expression", Some("target"), "navigation_expression", R::Receiver, Some(10)),
    /* 12 */ at(O::Name, "self.«cfg»", 0, "simple_identifier", Some("suffix"), "navigation_suffix", R::Property, Some(10)),
    /* 13 */ at(O::Name, "cfg.«limit»", 0, "simple_identifier", Some("suffix"), "navigation_suffix", R::Property, Some(9)),
    /* 14 */ at(O::Name, "limit = «n»", 0, "simple_identifier", Some("result"), "assignment", R::Value, Some(8)),
    /* 15 */ at(O::Assign, "let note = \"add(9)\"", 0, "property_declaration", None, "statements", R::Other, Some(4)),
    /* 16 */ at(O::Name, "let «note»", 0, "simple_identifier", Some("bound_identifier"), "pattern", R::Target, Some(15)),
    /* 17 */ at(O::Literal, "\"add(9)\"", 0, "line_string_literal", Some("value"), "property_declaration", R::Value, Some(15)),
    /* 18 */ at(O::Conditional, "if n == 0 {…scale(by: n))\n    }", 0, "if_statement", None, "statements", R::Other, Some(4)),
    /* 19 */ gap(O::Unsupported, "n == 0", 0, "equality_expression", Some("condition"), "if_statement", R::Test, Some(18)),
    // Branch statements run to the closing brace, trailing indentation included.
    /* 20 */ at(O::Block, "{\n        «return 0\n    »}", 0, "statements", None, "if_statement", R::Then, Some(18)),
    /* 21 */ at(O::Return, "return 0", 0, "control_transfer_statement", None, "statements", R::Other, Some(20)),
    /* 22 */ at(O::Literal, "return «0»", 0, "integer_literal", Some("result"), "control_transfer_statement", R::Value, Some(21)),
    /* 23 */ at(O::Block, "«total = add(total, to: scale(by: n))\n    »}", 0, "statements", None, "if_statement", R::Else, Some(18)),
    /* 24 */ at(O::Assign, "total = add(total, to: scale(by: n))", 0, "assignment", None, "statements", R::Other, Some(23)),
    /* 25 */ at(O::Name, "«total» = add(total, to", 0, "simple_identifier", None, "directly_assignable_expression", R::Target, Some(24)),
    /* 26 */ at(O::Call, "add(total, to: scale(by: n))", 0, "call_expression", Some("result"), "assignment", R::Value, Some(24)),
    /* 27 */ at(O::Name, "«add»(total, to", 0, "simple_identifier", None, "call_expression", R::Callee, Some(26)),
    /* 28 */ at(O::Arguments, "(total, to: scale(by: n))", 0, "value_arguments", None, "call_suffix", R::Arguments, Some(26)),
    /* 29 */ at(O::Name, "add(«total», to", 0, "simple_identifier", Some("value"), "value_argument", R::Argument, Some(28)),
    // The label `to` is not an operand; the value is the nested call.
    /* 30 */ at(O::Call, "to: «scale(by: n)»", 0, "call_expression", Some("value"), "value_argument", R::Argument, Some(28)),
    /* 31 */ at(O::Name, "«scale»(by", 0, "simple_identifier", None, "call_expression", R::Callee, Some(30)),
    /* 32 */ at(O::Arguments, "scale«(by: n)»", 0, "value_arguments", None, "call_suffix", R::Arguments, Some(30)),
    /* 33 */ at(O::Name, "by: «n»", 0, "simple_identifier", Some("value"), "value_argument", R::Argument, Some(32)),
    /* 34 */ at(O::Loop, "for i in items {…\n    }", 0, "for_statement", None, "statements", R::Other, Some(4)),
    /* 35 */ at(O::Name, "for «i» in", 0, "simple_identifier", Some("bound_identifier"), "pattern", R::Target, Some(34)),
    /* 36 */ at(O::Name, "in «items» {", 0, "simple_identifier", Some("collection"), "for_statement", R::Iterable, Some(34)),
    /* 37 */ at(O::Block, "«total = add(total, inc(i))\n    »}", 0, "statements", None, "for_statement", R::Body, Some(34)),
    /* 38 */ at(O::Assign, "total = add(total, inc(i))", 0, "assignment", None, "statements", R::Other, Some(37)),
    /* 39 */ at(O::Name, "«total» = add(total, inc", 0, "simple_identifier", None, "directly_assignable_expression", R::Target, Some(38)),
    /* 40 */ at(O::Call, "add(total, inc(i))", 0, "call_expression", Some("result"), "assignment", R::Value, Some(38)),
    /* 41 */ at(O::Name, "«add»(total, inc", 0, "simple_identifier", None, "call_expression", R::Callee, Some(40)),
    /* 42 */ at(O::Arguments, "(total, inc(i))", 0, "value_arguments", None, "call_suffix", R::Arguments, Some(40)),
    /* 43 */ at(O::Name, "add(«total», inc", 0, "simple_identifier", Some("value"), "value_argument", R::Argument, Some(42)),
    /* 44 */ at(O::Call, "inc(i)", 0, "call_expression", Some("value"), "value_argument", R::Argument, Some(42)),
    /* 45 */ at(O::Name, "«inc»(i)", 0, "simple_identifier", None, "call_expression", R::Callee, Some(44)),
    /* 46 */ at(O::Arguments, "inc«(i)»", 0, "value_arguments", None, "call_suffix", R::Arguments, Some(44)),
    /* 47 */ at(O::Name, "inc(«i»)", 0, "simple_identifier", Some("value"), "value_argument", R::Argument, Some(46)),
    /* 48 */ at(O::Assign, "let size = path?.uppercased()", 0, "property_declaration", None, "statements", R::Other, Some(4)),
    /* 49 */ at(O::Name, "let «size»", 0, "simple_identifier", Some("bound_identifier"), "pattern", R::Target, Some(48)),
    /* 50 */ at(O::Call, "path?.uppercased()", 0, "call_expression", Some("value"), "property_declaration", R::Value, Some(48)),
    // Optional chaining: the access is conditional, which is unmodeled.
    /* 51 */ gap(O::Member, "path?.uppercased", 0, "navigation_expression", None, "call_expression", R::Callee, Some(50)),
    /* 52 */ at(O::Name, "«path»?.uppercased", 0, "simple_identifier", Some("target"), "navigation_expression", R::Receiver, Some(51)),
    /* 53 */ at(O::Name, "uppercased", 0, "simple_identifier", Some("suffix"), "navigation_suffix", R::Property, Some(51)),
    /* 54 */ at(O::Arguments, "uppercased«()»", 0, "value_arguments", None, "call_suffix", R::Arguments, Some(50)),
    /* 55 */ at(O::Call, "log.info(note)", 0, "call_expression", None, "statements", R::Other, Some(4)),
    /* 56 */ at(O::Member, "log.info", 0, "navigation_expression", None, "call_expression", R::Callee, Some(55)),
    /* 57 */ at(O::Name, "«log».info", 0, "simple_identifier", Some("target"), "navigation_expression", R::Receiver, Some(56)),
    /* 58 */ at(O::Name, "log.«info»", 0, "simple_identifier", Some("suffix"), "navigation_suffix", R::Property, Some(56)),
    /* 59 */ at(O::Arguments, "info«(note)»", 0, "value_arguments", None, "call_suffix", R::Arguments, Some(55)),
    /* 60 */ at(O::Name, "info(«note»)", 0, "simple_identifier", Some("value"), "value_argument", R::Argument, Some(59)),
    /* 61 */ at(O::Assign, "let r = try? load(inc(n))", 0, "property_declaration", None, "statements", R::Other, Some(4)),
    /* 62 */ at(O::Name, "let «r»", 0, "simple_identifier", Some("bound_identifier"), "pattern", R::Target, Some(61)),
    // An unmodeled try still exposes its operand call.
    /* 63 */ gap(O::Unsupported, "try? load(inc(n))", 0, "try_expression", Some("value"), "property_declaration", R::Value, Some(61)),
    /* 64 */ at(O::Call, "load(inc(n))", 0, "call_expression", Some("expr"), "try_expression", R::Value, Some(63)),
    /* 65 */ at(O::Name, "«load»(", 0, "simple_identifier", None, "call_expression", R::Callee, Some(64)),
    /* 66 */ at(O::Arguments, "load«(inc(n))»", 0, "value_arguments", None, "call_suffix", R::Arguments, Some(64)),
    /* 67 */ at(O::Call, "inc(n)", 0, "call_expression", Some("value"), "value_argument", R::Argument, Some(66)),
    /* 68 */ at(O::Name, "«inc»(n)", 0, "simple_identifier", None, "call_expression", R::Callee, Some(67)),
    /* 69 */ at(O::Arguments, "inc«(n)»", 0, "value_arguments", None, "call_suffix", R::Arguments, Some(67)),
    /* 70 */ at(O::Name, "inc(«n»)", 0, "simple_identifier", Some("value"), "value_argument", R::Argument, Some(69)),
    /* 71 */ at(O::Call, "items.map(inc) { add(total, $0) }", 0, "call_expression", None, "statements", R::Other, Some(4)),
    /* 72 */ at(O::Member, "items.map", 0, "navigation_expression", None, "call_expression", R::Callee, Some(71)),
    /* 73 */ at(O::Name, "«items».map", 0, "simple_identifier", Some("target"), "navigation_expression", R::Receiver, Some(72)),
    /* 74 */ at(O::Name, "items.«map»", 0, "simple_identifier", Some("suffix"), "navigation_suffix", R::Property, Some(72)),
    /* 75 */ at(O::Arguments, "map«(inc)»", 0, "value_arguments", None, "call_suffix", R::Arguments, Some(71)),
    /* 76 */ at(O::Name, "(«inc»)", 0, "simple_identifier", Some("value"), "value_argument", R::Argument, Some(75)),
    // The trailing closure belongs to the call suffix, beside the argument
    // list, so it is no argument slot. It stays inside the call span.
    /* 77 */ at(O::Function, "{ add(total, $0) }", 0, "lambda_literal", None, "call_suffix", R::Other, Some(71)),
    /* 78 */ at(O::Call, "add(total, $0)", 0, "call_expression", None, "statements", R::Other, Some(77)),
    /* 79 */ at(O::Name, "«add»(total, $0", 0, "simple_identifier", None, "call_expression", R::Callee, Some(78)),
    /* 80 */ at(O::Arguments, "(total, $0)", 0, "value_arguments", None, "call_suffix", R::Arguments, Some(78)),
    /* 81 */ at(O::Name, "(«total», $0)", 0, "simple_identifier", Some("value"), "value_argument", R::Argument, Some(80)),
    /* 82 */ at(O::Name, "«$0»)", 0, "simple_identifier", Some("value"), "value_argument", R::Argument, Some(80)),
    /* 83 */ at(O::Return, "return total", 0, "control_transfer_statement", None, "statements", R::Other, Some(4)),
    /* 84 */ at(O::Name, "return «total»", 0, "simple_identifier", Some("result"), "control_transfer_statement", R::Value, Some(83)),
];

#[rustfmt::skip]
const RUN_DEFS: &[Def] = &[
    Def { symbol: "run", disambiguator: 0, at: ("func «run»(", 0), span: ("func run(…\n}", 0) },
    Def { symbol: "run::<anon>", disambiguator: 0, at: ("{ add(total, $0) }", 0), span: ("{ add(total, $0) }", 0) },
];

#[rustfmt::skip]
const RUN_SITES: &[Site] = &[
    site("run", "add", 0, ("«add»(total, to", 0), ("add(total, to: scale(by: n))", 0)),
    site("run", "scale", 0, ("«scale»(by", 0), ("scale(by: n)", 0)),
    site("run", "add", 1, ("«add»(total, inc", 0), ("add(total, inc(i))", 0)),
    site("run", "inc", 0, ("«inc»(i)", 0), ("inc(i)", 0)),
    // Optional chaining keeps the static receiver as the qualifier.
    Site { qualifier: Some("path"), ..site("run", "uppercased", 0, ("uppercased", 0), ("path?.uppercased()", 0)) },
    Site { qualifier: Some("log"), ..site("run", "info", 0, ("log.«info»", 0), ("log.info(note)", 0)) },
    site("run", "load", 0, ("«load»(", 0), ("load(inc(n))", 0)),
    site("run", "inc", 1, ("«inc»(n)", 0), ("inc(n)", 0)),
    // The call span includes the trailing closure.
    Site { qualifier: Some("items"), ..site("run", "map", 0, ("items.«map»", 0), ("items.map(inc) { add(total, $0) }", 0)) },
    site("run::<anon>", "add", 0, ("«add»(total, $0", 0), ("add(total, $0)", 0)),
];

const PICK: &str = "func pick(fns: [(Int) -> Int]) -> Int {
    let é = \"ü\"; mark(é)
    let g = make(inner(2))
    return (f ?? g)(inner(1))
}
";

#[rustfmt::skip]
const PICK_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, PICK, 0, "source_file", None, "", R::Other, None),
    /* 1 */ at(O::Function, "func pick(…\n}", 0, "function_declaration", None, "source_file", R::Other, Some(0)),
    /* 2 */ at(O::Name, "pick", 0, "simple_identifier", Some("name"), "function_declaration", R::Name, Some(1)),
    /* 3 */ at(O::Name, "(«fns»:", 0, "simple_identifier", Some("name"), "parameter", R::Parameter, Some(1)),
    /* 4 */ at(O::Block, "{\n    let é…\n}", 0, "function_body", Some("body"), "function_declaration", R::Body, Some(1)),
    /* 5 */ at(O::Assign, "let é = \"ü\"", 0, "property_declaration", None, "statements", R::Other, Some(4)),
    /* 6 */ at(O::Name, "let «é»", 0, "simple_identifier", Some("bound_identifier"), "pattern", R::Target, Some(5)),
    /* 7 */ at(O::Literal, "\"ü\"", 0, "line_string_literal", Some("value"), "property_declaration", R::Value, Some(5)),
    /* 8 */ at(O::Call, "mark(é)", 0, "call_expression", None, "statements", R::Other, Some(4)),
    /* 9 */ at(O::Name, "mark", 0, "simple_identifier", None, "call_expression", R::Callee, Some(8)),
    /* 10 */ at(O::Arguments, "(é)", 0, "value_arguments", None, "call_suffix", R::Arguments, Some(8)),
    /* 11 */ at(O::Name, "(«é»)", 0, "simple_identifier", Some("value"), "value_argument", R::Argument, Some(10)),
    /* 12 */ at(O::Assign, "let g = make(inner(2))", 0, "property_declaration", None, "statements", R::Other, Some(4)),
    /* 13 */ at(O::Name, "let «g»", 0, "simple_identifier", Some("bound_identifier"), "pattern", R::Target, Some(12)),
    /* 14 */ at(O::Call, "make(inner(2))", 0, "call_expression", Some("value"), "property_declaration", R::Value, Some(12)),
    /* 15 */ at(O::Name, "make", 0, "simple_identifier", None, "call_expression", R::Callee, Some(14)),
    /* 16 */ at(O::Arguments, "(inner(2))", 0, "value_arguments", None, "call_suffix", R::Arguments, Some(14)),
    /* 17 */ at(O::Call, "inner(2)", 0, "call_expression", Some("value"), "value_argument", R::Argument, Some(16)),
    /* 18 */ at(O::Name, "inner", 0, "simple_identifier", None, "call_expression", R::Callee, Some(17)),
    /* 19 */ at(O::Arguments, "(2)", 0, "value_arguments", None, "call_suffix", R::Arguments, Some(17)),
    /* 20 */ at(O::Literal, "(«2»)", 0, "integer_literal", Some("value"), "value_argument", R::Argument, Some(19)),
    /* 21 */ at(O::Return, "return (f ?? g)(inner(1))", 0, "control_transfer_statement", None, "statements", R::Other, Some(4)),
    /* 22 */ at(O::Call, "(f ?? g)(inner(1))", 0, "call_expression", Some("result"), "control_transfer_statement", R::Value, Some(21)),
    /* 23 */ gap(O::Unsupported, "(f ?? g)", 0, "tuple_expression", None, "call_expression", R::Callee, Some(22)),
    /* 24 */ at(O::Arguments, "(inner(1))", 0, "value_arguments", None, "call_suffix", R::Arguments, Some(22)),
    /* 25 */ at(O::Call, "inner(1)", 0, "call_expression", Some("value"), "value_argument", R::Argument, Some(24)),
    /* 26 */ at(O::Name, "inner", 1, "simple_identifier", None, "call_expression", R::Callee, Some(25)),
    /* 27 */ at(O::Arguments, "(1)", 0, "value_arguments", None, "call_suffix", R::Arguments, Some(25)),
    /* 28 */ at(O::Literal, "(«1»)", 0, "integer_literal", Some("value"), "value_argument", R::Argument, Some(27)),
];

#[rustfmt::skip]
const PICK_SITES: &[Site] = &[
    site("pick", "mark", 0, ("mark", 0), ("mark(é)", 0)),
    site("pick", "make", 0, ("make", 0), ("make(inner(2))", 0)),
    site("pick", "inner", 0, ("inner", 0), ("inner(2)", 0)),
    // A parenthesized callee has no name; the site starts at the callee.
    Site { hint: "<dynamic>", name: None, ..site("pick", "", 0, ("(f ?? g)", 0), ("(f ?? g)(inner(1))", 0)) },
    site("pick", "inner", 1, ("inner", 1), ("inner(1)", 0)),
];

#[rustfmt::skip]
const EDGES: &[Edge] = &[
    edge("function_declaration", &["name:simple_identifier"], R::Name),
    edge("function_declaration", &["#*:parameter", "name:simple_identifier"], R::Parameter),
    edge("function_declaration", &["body"], R::Body),
    edge("property_declaration", &["name:pattern", "bound_identifier"], R::Target),
    edge("property_declaration", &["value"], R::Value),
    edge("assignment", &["target:directly_assignable_expression", "#0"], R::Target),
    edge("assignment", &["result"], R::Value),
    edge("navigation_expression", &["target"], R::Receiver),
    edge("navigation_expression", &["suffix:navigation_suffix", "suffix"], R::Property),
    edge("call_expression", &["#0"], R::Callee),
    edge("call_expression", &["#1:call_suffix", "#0:value_arguments"], R::Arguments),
    edge("value_arguments", &["#*:value_argument", "value"], R::Argument),
    edge("if_statement", &["condition"], R::Test),
    edge("if_statement", &["#0:statements"], R::Then),
    // Position 1 is the named else keyword.
    edge("if_statement", &["#2:statements"], R::Else),
    edge("for_statement", &["item:pattern", "bound_identifier"], R::Target),
    edge("for_statement", &["collection"], R::Iterable),
    edge("for_statement", &["#0:statements"], R::Body),
    edge("control_transfer_statement", &["result"], R::Value),
    edge("try_expression", &["expr"], R::Value),
];

pub(super) static PROFILE: Profile = Profile {
    extension: "swift",
    id: "swift",
    version: "0.7.4",
    language: || tree_sitter_swift::LANGUAGE.into(),
    records: &[
        Case {
            id: "swift-run",
            path: "app/Demo.swift",
            source: RUN,
            ops: RUN_OPS,
            defs: RUN_DEFS,
            sites: RUN_SITES,
            pins: &[],
        },
        Case {
            id: "swift-pick",
            path: "app/Dyn.swift",
            source: PICK,
            ops: PICK_OPS,
            defs: &[Def {
                symbol: "pick",
                disambiguator: 0,
                at: ("pick", 0),
                span: ("func pick(…\n}", 0),
            }],
            sites: PICK_SITES,
            // Two-byte é and two-byte ü precede the call on this line.
            pins: &[
                Pin {
                    text: "mark(é)",
                    nth: 0,
                    line: 2,
                    column: 20,
                },
                Pin {
                    text: "(«é»)",
                    nth: 0,
                    line: 2,
                    column: 25,
                },
            ],
        },
    ],
    malformed: Neighbor {
        path: "app/Bad.swift",
        source: "func broken(x: Int {\n    mark(x)\n}\n",
    },
    missing_after: ("x: Int", 0),
    sibling: Neighbor {
        path: "lib/Other.swift",
        source: "func other() {\n    mark(2)\n}\n",
    },
    shared: "mark",
    edges: EDGES,
    receivers: &[("navigation_expression", "target")],
};
