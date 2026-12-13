//! Rust: call_expression with the callee in the function field, a
//! path-qualified function, a method receiver, a closure, the question mark
//! operator and a macro whose tokens are not resolved invocations.
use crate::{
    Case, Def, Edge, Neighbor, Occ, Op as O, Pin, Profile, Role as R, Site, at, edge, gap, site,
};

const RUN: &str = "// fake(1) is a comment lookalike
fn run(path: &str, n: i32) -> i32 {
    let mut total = 0;
    self.cfg.limit = n;
    let note = \"add(9)\";
    if path.is_empty() {
        return 0;
    } else {
        total = add(total, path.len());
    }
    for i in 0..n {
        total = add(total, inc(i));
    }
    let v = std::fs::read(path)?;
    println!(\"{}\", inc(note));
    let f = |x| add(x, total);
    return total;
}
";

#[rustfmt::skip]
const RUN_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, RUN, 0, "source_file", None, "", R::Other, None),
    /* 1 */ at(O::Function, "fn run(…\n}", 0, "function_item", None, "source_file", R::Other, Some(0)),
    /* 2 */ at(O::Name, "fn «run»(", 0, "identifier", Some("name"), "function_item", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(path: &str, n: i32)", 0, "parameters", Some("parameters"), "function_item", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«path»: &str", 0, "identifier", Some("pattern"), "parameter", R::Parameter, Some(3)),
    /* 5 */ at(O::Block, "{\n    let mut total…\n}", 0, "block", Some("body"), "function_item", R::Body, Some(1)),
    /* 6 */ at(O::Assign, "let mut total = 0;", 0, "let_declaration", None, "block", R::Other, Some(5)),
    /* 7 */ at(O::Name, "mut «total» = 0", 0, "identifier", Some("pattern"), "let_declaration", R::Target, Some(6)),
    /* 8 */ at(O::Literal, "total = «0»", 0, "integer_literal", Some("value"), "let_declaration", R::Value, Some(6)),
    /* 9 */ at(O::Assign, "self.cfg.limit = n", 0, "assignment_expression", None, "expression_statement", R::Other, Some(5)),
    /* 10 */ at(O::Member, "self.cfg.limit", 0, "field_expression", Some("left"), "assignment_expression", R::Target, Some(9)),
    /* 11 */ at(O::Member, "self.cfg", 0, "field_expression", Some("value"), "field_expression", R::Receiver, Some(10)),
    /* 12 */ at(O::Name, "self", 0, "self", Some("value"), "field_expression", R::Receiver, Some(11)),
    /* 13 */ at(O::Name, "self.«cfg»", 0, "field_identifier", Some("field"), "field_expression", R::Property, Some(11)),
    /* 14 */ at(O::Name, "cfg.«limit»", 0, "field_identifier", Some("field"), "field_expression", R::Property, Some(10)),
    /* 15 */ at(O::Name, "limit = «n»", 0, "identifier", Some("right"), "assignment_expression", R::Value, Some(9)),
    /* 16 */ at(O::Assign, "let note = \"add(9)\";", 0, "let_declaration", None, "block", R::Other, Some(5)),
    /* 17 */ at(O::Name, "let «note»", 0, "identifier", Some("pattern"), "let_declaration", R::Target, Some(16)),
    /* 18 */ at(O::Literal, "\"add(9)\"", 0, "string_literal", Some("value"), "let_declaration", R::Value, Some(16)),
    /* 19 */ at(O::Conditional, "if path.is_empty() {…path.len());\n    }", 0, "if_expression", None, "expression_statement", R::Other, Some(5)),
    /* 20 */ at(O::Call, "path.is_empty()", 0, "call_expression", Some("condition"), "if_expression", R::Test, Some(19)),
    /* 21 */ at(O::Member, "path.is_empty", 0, "field_expression", Some("function"), "call_expression", R::Callee, Some(20)),
    /* 22 */ at(O::Name, "«path».is_empty", 0, "identifier", Some("value"), "field_expression", R::Receiver, Some(21)),
    /* 23 */ at(O::Name, "is_empty", 0, "field_identifier", Some("field"), "field_expression", R::Property, Some(21)),
    /* 24 */ at(O::Arguments, "is_empty«()»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(20)),
    /* 25 */ at(O::Block, "{\n        return 0;\n    }", 0, "block", Some("consequence"), "if_expression", R::Then, Some(19)),
    /* 26 */ at(O::Return, "return 0", 0, "return_expression", None, "expression_statement", R::Other, Some(25)),
    /* 27 */ at(O::Literal, "return «0»", 0, "integer_literal", None, "return_expression", R::Value, Some(26)),
    /* 28 */ at(O::Block, "{\n        total = add(total, path.len());\n    }", 0, "block", None, "else_clause", R::Else, Some(19)),
    /* 29 */ at(O::Assign, "total = add(total, path.len())", 0, "assignment_expression", None, "expression_statement", R::Other, Some(28)),
    /* 30 */ at(O::Name, "«total» = add(total, path", 0, "identifier", Some("left"), "assignment_expression", R::Target, Some(29)),
    /* 31 */ at(O::Call, "add(total, path.len())", 0, "call_expression", Some("right"), "assignment_expression", R::Value, Some(29)),
    /* 32 */ at(O::Name, "«add»(total, path", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(31)),
    /* 33 */ at(O::Arguments, "(total, path.len())", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(31)),
    /* 34 */ at(O::Name, "add(«total», path", 0, "identifier", None, "arguments", R::Argument, Some(33)),
    /* 35 */ at(O::Call, "path.len()", 0, "call_expression", None, "arguments", R::Argument, Some(33)),
    /* 36 */ at(O::Member, "path.len", 0, "field_expression", Some("function"), "call_expression", R::Callee, Some(35)),
    /* 37 */ at(O::Name, "«path».len", 0, "identifier", Some("value"), "field_expression", R::Receiver, Some(36)),
    /* 38 */ at(O::Name, "path.«len»", 0, "field_identifier", Some("field"), "field_expression", R::Property, Some(36)),
    /* 39 */ at(O::Arguments, "len«()»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(35)),
    /* 40 */ at(O::Loop, "for i in 0..n {…\n    }", 0, "for_expression", None, "expression_statement", R::Other, Some(5)),
    /* 41 */ at(O::Name, "for «i» in", 0, "identifier", Some("pattern"), "for_expression", R::Target, Some(40)),
    /* 42 */ gap(O::Unsupported, "0..n", 0, "range_expression", Some("value"), "for_expression", R::Iterable, Some(40)),
    /* 43 */ at(O::Block, "{\n        total = add(total, inc(i));\n    }", 0, "block", Some("body"), "for_expression", R::Body, Some(40)),
    /* 44 */ at(O::Assign, "total = add(total, inc(i))", 0, "assignment_expression", None, "expression_statement", R::Other, Some(43)),
    /* 45 */ at(O::Name, "«total» = add(total, inc", 0, "identifier", Some("left"), "assignment_expression", R::Target, Some(44)),
    /* 46 */ at(O::Call, "add(total, inc(i))", 0, "call_expression", Some("right"), "assignment_expression", R::Value, Some(44)),
    /* 47 */ at(O::Name, "«add»(total, inc", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(46)),
    /* 48 */ at(O::Arguments, "(total, inc(i))", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(46)),
    /* 49 */ at(O::Name, "add(«total», inc", 0, "identifier", None, "arguments", R::Argument, Some(48)),
    /* 50 */ at(O::Call, "inc(i)", 0, "call_expression", None, "arguments", R::Argument, Some(48)),
    /* 51 */ at(O::Name, "«inc»(i)", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(50)),
    /* 52 */ at(O::Arguments, "inc«(i)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(50)),
    /* 53 */ at(O::Name, "inc(«i»)", 0, "identifier", None, "arguments", R::Argument, Some(52)),
    /* 54 */ at(O::Assign, "let v = std::fs::read(path)?;", 0, "let_declaration", None, "block", R::Other, Some(5)),
    /* 55 */ at(O::Name, "let «v» =", 0, "identifier", Some("pattern"), "let_declaration", R::Target, Some(54)),
    // The question mark operator is unmodeled; its operand call stays visible.
    /* 56 */ gap(O::Unsupported, "std::fs::read(path)?", 0, "try_expression", Some("value"), "let_declaration", R::Value, Some(54)),
    /* 57 */ at(O::Call, "std::fs::read(path)", 0, "call_expression", None, "try_expression", R::Value, Some(56)),
    /* 58 */ at(O::Member, "std::fs::read", 0, "scoped_identifier", Some("function"), "call_expression", R::Callee, Some(57)),
    /* 59 */ at(O::Member, "std::fs", 0, "scoped_identifier", Some("path"), "scoped_identifier", R::Receiver, Some(58)),
    /* 60 */ at(O::Name, "std", 0, "identifier", Some("path"), "scoped_identifier", R::Receiver, Some(59)),
    /* 61 */ at(O::Name, "std::«fs»", 0, "identifier", Some("name"), "scoped_identifier", R::Property, Some(59)),
    /* 62 */ at(O::Name, "fs::«read»", 0, "identifier", Some("name"), "scoped_identifier", R::Property, Some(58)),
    /* 63 */ at(O::Arguments, "read«(path)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(57)),
    /* 64 */ at(O::Name, "read(«path»)", 0, "identifier", None, "arguments", R::Argument, Some(63)),
    // Macro tokens are never resolved invocations, even when they spell one.
    /* 65 */ gap(O::Unsupported, "println!(\"{}\", inc(note))", 0, "macro_invocation", None, "expression_statement", R::Other, Some(5)),
    /* 66 */ at(O::Assign, "let f = |x| add(x, total);", 0, "let_declaration", None, "block", R::Other, Some(5)),
    /* 67 */ at(O::Name, "let «f» =", 0, "identifier", Some("pattern"), "let_declaration", R::Target, Some(66)),
    /* 68 */ at(O::Function, "|x| add(x, total)", 0, "closure_expression", Some("value"), "let_declaration", R::Value, Some(66)),
    /* 69 */ at(O::Parameters, "|x|", 0, "closure_parameters", Some("parameters"), "closure_expression", R::Other, Some(68)),
    /* 70 */ at(O::Name, "|«x»|", 0, "identifier", None, "closure_parameters", R::Parameter, Some(69)),
    /* 71 */ at(O::Call, "add(x, total)", 0, "call_expression", Some("body"), "closure_expression", R::Body, Some(68)),
    /* 72 */ at(O::Name, "«add»(x, total)", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(71)),
    /* 73 */ at(O::Arguments, "(x, total)", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(71)),
    /* 74 */ at(O::Name, "(«x», total)", 0, "identifier", None, "arguments", R::Argument, Some(73)),
    /* 75 */ at(O::Name, "(x, «total»)", 0, "identifier", None, "arguments", R::Argument, Some(73)),
    /* 76 */ at(O::Return, "return total", 0, "return_expression", None, "expression_statement", R::Other, Some(5)),
    /* 77 */ at(O::Name, "return «total»", 0, "identifier", None, "return_expression", R::Value, Some(76)),
];

#[rustfmt::skip]
const RUN_DEFS: &[Def] = &[
    Def { symbol: "run", disambiguator: 0, at: ("fn «run»(", 0), span: ("fn run(…\n}", 0) },
    Def { symbol: "run::<anon>", disambiguator: 0, at: ("|x| add", 0), span: ("|x| add(x, total)", 0) },
];

#[rustfmt::skip]
const RUN_SITES: &[Site] = &[
    Site { qualifier: Some("path"), ..site("run", "is_empty", 0, ("is_empty", 0), ("path.is_empty()", 0)) },
    site("run", "add", 0, ("«add»(total, path", 0), ("add(total, path.len())", 0)),
    Site { qualifier: Some("path"), ..site("run", "len", 0, ("path.«len»", 0), ("path.len()", 0)) },
    site("run", "add", 1, ("«add»(total, inc", 0), ("add(total, inc(i))", 0)),
    site("run", "inc", 0, ("«inc»(i)", 0), ("inc(i)", 0)),
    // The path qualifier is the whole static module path.
    Site { qualifier: Some("std::fs"), ..site("run", "read", 0, ("fs::«read»", 0), ("std::fs::read(path)", 0)) },
    site("run::<anon>", "add", 0, ("«add»(x, total)", 0), ("add(x, total)", 0)),
];

const PICK: &str = "fn pick(fns: &[fn(i32) -> i32]) -> i32 {
    let é = \"ü\"; mark(é);
    let g = Vec::new(inner(2));
    return fns[0](inner(1));
}
";

#[rustfmt::skip]
const PICK_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, PICK, 0, "source_file", None, "", R::Other, None),
    /* 1 */ at(O::Function, "fn pick(…\n}", 0, "function_item", None, "source_file", R::Other, Some(0)),
    /* 2 */ at(O::Name, "pick", 0, "identifier", Some("name"), "function_item", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(fns: &[fn(i32) -> i32])", 0, "parameters", Some("parameters"), "function_item", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«fns»:", 0, "identifier", Some("pattern"), "parameter", R::Parameter, Some(3)),
    /* 5 */ at(O::Block, "{\n    let é…\n}", 0, "block", Some("body"), "function_item", R::Body, Some(1)),
    /* 6 */ at(O::Assign, "let é = \"ü\";", 0, "let_declaration", None, "block", R::Other, Some(5)),
    /* 7 */ at(O::Name, "let «é»", 0, "identifier", Some("pattern"), "let_declaration", R::Target, Some(6)),
    /* 8 */ at(O::Literal, "\"ü\"", 0, "string_literal", Some("value"), "let_declaration", R::Value, Some(6)),
    /* 9 */ at(O::Call, "mark(é)", 0, "call_expression", None, "expression_statement", R::Other, Some(5)),
    /* 10 */ at(O::Name, "mark", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(9)),
    /* 11 */ at(O::Arguments, "(é)", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(9)),
    /* 12 */ at(O::Name, "(«é»)", 0, "identifier", None, "arguments", R::Argument, Some(11)),
    /* 13 */ at(O::Assign, "let g = Vec::new(inner(2));", 0, "let_declaration", None, "block", R::Other, Some(5)),
    /* 14 */ at(O::Name, "let «g»", 0, "identifier", Some("pattern"), "let_declaration", R::Target, Some(13)),
    /* 15 */ at(O::Call, "Vec::new(inner(2))", 0, "call_expression", Some("value"), "let_declaration", R::Value, Some(13)),
    /* 16 */ at(O::Member, "Vec::new", 0, "scoped_identifier", Some("function"), "call_expression", R::Callee, Some(15)),
    /* 17 */ at(O::Name, "Vec", 0, "identifier", Some("path"), "scoped_identifier", R::Receiver, Some(16)),
    /* 18 */ at(O::Name, "new", 0, "identifier", Some("name"), "scoped_identifier", R::Property, Some(16)),
    /* 19 */ at(O::Arguments, "(inner(2))", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(15)),
    /* 20 */ at(O::Call, "inner(2)", 0, "call_expression", None, "arguments", R::Argument, Some(19)),
    /* 21 */ at(O::Name, "inner", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(20)),
    /* 22 */ at(O::Arguments, "(2)", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(20)),
    /* 23 */ at(O::Literal, "(«2»)", 0, "integer_literal", None, "arguments", R::Argument, Some(22)),
    /* 24 */ at(O::Return, "return fns[0](inner(1))", 0, "return_expression", None, "expression_statement", R::Other, Some(5)),
    /* 25 */ at(O::Call, "fns[0](inner(1))", 0, "call_expression", None, "return_expression", R::Value, Some(24)),
    /* 26 */ gap(O::Unsupported, "fns[0]", 0, "index_expression", Some("function"), "call_expression", R::Callee, Some(25)),
    /* 27 */ at(O::Arguments, "(inner(1))", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(25)),
    /* 28 */ at(O::Call, "inner(1)", 0, "call_expression", None, "arguments", R::Argument, Some(27)),
    /* 29 */ at(O::Name, "inner", 1, "identifier", Some("function"), "call_expression", R::Callee, Some(28)),
    /* 30 */ at(O::Arguments, "(1)", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(28)),
    /* 31 */ at(O::Literal, "(«1»)", 0, "integer_literal", None, "arguments", R::Argument, Some(30)),
];

#[rustfmt::skip]
const PICK_SITES: &[Site] = &[
    site("pick", "mark", 0, ("mark", 0), ("mark(é)", 0)),
    Site { qualifier: Some("Vec"), ..site("pick", "new", 0, ("new", 0), ("Vec::new(inner(2))", 0)) },
    site("pick", "inner", 0, ("inner", 0), ("inner(2)", 0)),
    // An indexed callee has no name; the site starts at the callee.
    Site { hint: "<dynamic>", name: None, ..site("pick", "", 0, ("fns[0]", 0), ("fns[0](inner(1))", 0)) },
    site("pick", "inner", 1, ("inner", 1), ("inner(1)", 0)),
];

#[rustfmt::skip]
const EDGES: &[Edge] = &[
    edge("function_item", &["name"], R::Name),
    edge("function_item", &["body"], R::Body),
    edge("parameters", &["#*:parameter", "pattern"], R::Parameter),
    edge("let_declaration", &["pattern"], R::Target),
    edge("let_declaration", &["value"], R::Value),
    edge("assignment_expression", &["left"], R::Target),
    edge("assignment_expression", &["right"], R::Value),
    edge("field_expression", &["value"], R::Receiver),
    edge("field_expression", &["field"], R::Property),
    // A path qualifier is the receiver side of a scoped name.
    edge("scoped_identifier", &["path"], R::Receiver),
    edge("scoped_identifier", &["name"], R::Property),
    edge("call_expression", &["function"], R::Callee),
    edge("call_expression", &["arguments"], R::Arguments),
    edge("arguments", &["#*"], R::Argument),
    edge("if_expression", &["condition"], R::Test),
    edge("if_expression", &["consequence"], R::Then),
    edge("if_expression", &["alternative:else_clause", "#0:block"], R::Else),
    edge("for_expression", &["pattern"], R::Target),
    edge("for_expression", &["value"], R::Iterable),
    edge("for_expression", &["body"], R::Body),
    edge("return_expression", &["#0"], R::Value),
    edge("try_expression", &["#0"], R::Value),
    edge("closure_expression", &["body"], R::Body),
    edge("closure_parameters", &["#*"], R::Parameter),
];

pub(super) static PROFILE: Profile = Profile {
    extension: "rs",
    id: "rust",
    version: "0.24.2",
    language: || tree_sitter_rust::LANGUAGE.into(),
    records: &[
        Case {
            id: "rust-run",
            path: "src/demo.rs",
            source: RUN,
            ops: RUN_OPS,
            defs: RUN_DEFS,
            sites: RUN_SITES,
            pins: &[],
        },
        Case {
            id: "rust-pick",
            path: "src/dyn.rs",
            source: PICK,
            ops: PICK_OPS,
            defs: &[Def {
                symbol: "pick",
                disambiguator: 0,
                at: ("pick", 0),
                span: ("fn pick(…\n}", 0),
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
        path: "src/bad.rs",
        source: "fn broken(x: i32 {\n    mark(x);\n}\n",
    },
    missing_after: ("x: i32", 0),
    sibling: Neighbor {
        path: "lib/other.rs",
        source: "fn other() {\n    mark(2);\n}\n",
    },
    shared: "mark",
    edges: EDGES,
    receivers: &[("field_expression", "value"), ("scoped_identifier", "path")],
};
