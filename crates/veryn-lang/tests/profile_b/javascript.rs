//! JavaScript: call_expression with the callee in the function field,
//! member receivers, destructuring, an arrow function and computed callees.
use crate::{
    Case, Def, Edge, Neighbor, Observation, Occ, Op as O, Pin, Profile, Role as R, Site, at, edge,
    gap, site,
};

const RUN: &str = "// fake(1) is a comment lookalike
function run(path, n) {
  let total = 0;
  this.cfg.limit = n;
  const note = \"add(9)\";
  const { size } = path;
  if (path === null) {
    return 0;
  } else {
    total = add(total, path.slice(size));
  }
  for (let i = 0; i < n; i++) {
    total = add(total, inc(i));
  }
  const twice = (v) => add(v, v);
  const cmp = a < b > (c);
  return total;
}
";

#[rustfmt::skip]
const RUN_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, RUN, 0, "program", None, "", R::Other, None),
    /* 1 */ at(O::Function, "function run(…\n}", 0, "function_declaration", None, "program", R::Other, Some(0)),
    /* 2 */ at(O::Name, "run", 0, "identifier", Some("name"), "function_declaration", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(path, n)", 0, "formal_parameters", Some("parameters"), "function_declaration", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«path», n)", 0, "identifier", None, "formal_parameters", R::Parameter, Some(3)),
    /* 5 */ at(O::Name, "(path, «n»)", 0, "identifier", None, "formal_parameters", R::Parameter, Some(3)),
    /* 6 */ at(O::Block, "{\n  let total…\n}", 0, "statement_block", Some("body"), "function_declaration", R::Body, Some(1)),
    /* 7 */ at(O::Assign, "total = 0", 0, "variable_declarator", None, "lexical_declaration", R::Other, Some(6)),
    /* 8 */ at(O::Name, "«total» = 0", 0, "identifier", Some("name"), "variable_declarator", R::Target, Some(7)),
    /* 9 */ at(O::Literal, "total = «0»", 0, "number", Some("value"), "variable_declarator", R::Value, Some(7)),
    /* 10 */ at(O::Assign, "this.cfg.limit = n", 0, "assignment_expression", None, "expression_statement", R::Other, Some(6)),
    /* 11 */ at(O::Member, "this.cfg.limit", 0, "member_expression", Some("left"), "assignment_expression", R::Target, Some(10)),
    /* 12 */ at(O::Member, "this.cfg", 0, "member_expression", Some("object"), "member_expression", R::Receiver, Some(11)),
    /* 13 */ at(O::Name, "this", 0, "this", Some("object"), "member_expression", R::Receiver, Some(12)),
    /* 14 */ at(O::Name, "this.«cfg»", 0, "property_identifier", Some("property"), "member_expression", R::Property, Some(12)),
    /* 15 */ at(O::Name, "cfg.«limit»", 0, "property_identifier", Some("property"), "member_expression", R::Property, Some(11)),
    /* 16 */ at(O::Name, "limit = «n»", 0, "identifier", Some("right"), "assignment_expression", R::Value, Some(10)),
    /* 17 */ at(O::Assign, "note = \"add(9)\"", 0, "variable_declarator", None, "lexical_declaration", R::Other, Some(6)),
    /* 18 */ at(O::Name, "«note» = ", 0, "identifier", Some("name"), "variable_declarator", R::Target, Some(17)),
    /* 19 */ at(O::Literal, "\"add(9)\"", 0, "string", Some("value"), "variable_declarator", R::Value, Some(17)),
    // Destructuring binds a property, not the whole value: unmodeled.
    /* 20 */ at(O::Assign, "{ size } = path", 0, "variable_declarator", None, "lexical_declaration", R::Other, Some(6)),
    /* 21 */ gap(O::Unsupported, "{ size }", 0, "object_pattern", Some("name"), "variable_declarator", R::Target, Some(20)),
    /* 22 */ at(O::Name, "} = «path»", 0, "identifier", Some("value"), "variable_declarator", R::Value, Some(20)),
    /* 23 */ at(O::Conditional, "if (path === null) {…size));\n  }", 0, "if_statement", None, "statement_block", R::Other, Some(6)),
    /* 24 */ gap(O::Unsupported, "(path === null)", 0, "parenthesized_expression", Some("condition"), "if_statement", R::Test, Some(23)),
    /* 25 */ at(O::Block, "{\n    return 0;\n  }", 0, "statement_block", Some("consequence"), "if_statement", R::Then, Some(23)),
    /* 26 */ at(O::Return, "return 0;", 0, "return_statement", None, "statement_block", R::Other, Some(25)),
    /* 27 */ at(O::Literal, "return «0»;", 0, "number", None, "return_statement", R::Value, Some(26)),
    // The else block sits one level down, inside else_clause.
    /* 28 */ at(O::Block, "{\n    total = add(total, path.slice(size));\n  }", 0, "statement_block", None, "else_clause", R::Else, Some(23)),
    /* 29 */ at(O::Assign, "total = add(total, path.slice(size))", 0, "assignment_expression", None, "expression_statement", R::Other, Some(28)),
    /* 30 */ at(O::Name, "«total» = add(total, path", 0, "identifier", Some("left"), "assignment_expression", R::Target, Some(29)),
    /* 31 */ at(O::Call, "add(total, path.slice(size))", 0, "call_expression", Some("right"), "assignment_expression", R::Value, Some(29)),
    /* 32 */ at(O::Name, "add", 1, "identifier", Some("function"), "call_expression", R::Callee, Some(31)),
    /* 33 */ at(O::Arguments, "(total, path.slice(size))", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(31)),
    /* 34 */ at(O::Name, "add(«total», path", 0, "identifier", None, "arguments", R::Argument, Some(33)),
    /* 35 */ at(O::Call, "path.slice(size)", 0, "call_expression", None, "arguments", R::Argument, Some(33)),
    /* 36 */ at(O::Member, "path.slice", 0, "member_expression", Some("function"), "call_expression", R::Callee, Some(35)),
    /* 37 */ at(O::Name, "«path».slice", 0, "identifier", Some("object"), "member_expression", R::Receiver, Some(36)),
    /* 38 */ at(O::Name, "slice", 0, "property_identifier", Some("property"), "member_expression", R::Property, Some(36)),
    /* 39 */ at(O::Arguments, "(size)", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(35)),
    /* 40 */ at(O::Name, "(«size»)", 0, "identifier", None, "arguments", R::Argument, Some(39)),
    /* 41 */ at(O::Loop, "for (let i = 0; i < n; i++) {…\n  }", 0, "for_statement", None, "statement_block", R::Other, Some(6)),
    /* 42 */ at(O::Assign, "i = 0", 0, "variable_declarator", None, "lexical_declaration", R::Initializer, Some(41)),
    /* 43 */ gap(O::Unsupported, "i < n", 0, "binary_expression", Some("condition"), "for_statement", R::Test, Some(41)),
    /* 44 */ gap(O::Unsupported, "i++", 0, "update_expression", Some("increment"), "for_statement", R::Increment, Some(41)),
    /* 45 */ at(O::Block, "{\n    total = add(total, inc(i));\n  }", 0, "statement_block", Some("body"), "for_statement", R::Body, Some(41)),
    /* 46 */ at(O::Assign, "total = add(total, inc(i))", 0, "assignment_expression", None, "expression_statement", R::Other, Some(45)),
    /* 47 */ at(O::Name, "«total» = add(total, inc", 0, "identifier", Some("left"), "assignment_expression", R::Target, Some(46)),
    /* 48 */ at(O::Call, "add(total, inc(i))", 0, "call_expression", Some("right"), "assignment_expression", R::Value, Some(46)),
    /* 49 */ at(O::Name, "add", 2, "identifier", Some("function"), "call_expression", R::Callee, Some(48)),
    /* 50 */ at(O::Arguments, "(total, inc(i))", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(48)),
    /* 51 */ at(O::Name, "add(«total», inc", 0, "identifier", None, "arguments", R::Argument, Some(50)),
    /* 52 */ at(O::Call, "inc(i)", 0, "call_expression", None, "arguments", R::Argument, Some(50)),
    /* 53 */ at(O::Name, "inc", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(52)),
    /* 54 */ at(O::Arguments, "(i)", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(52)),
    /* 55 */ at(O::Name, "inc(«i»)", 0, "identifier", None, "arguments", R::Argument, Some(54)),
    /* 56 */ at(O::Assign, "twice = (v) => add(v, v)", 0, "variable_declarator", None, "lexical_declaration", R::Other, Some(6)),
    /* 57 */ at(O::Name, "«twice» =", 0, "identifier", Some("name"), "variable_declarator", R::Target, Some(56)),
    /* 58 */ at(O::Function, "(v) => add(v, v)", 0, "arrow_function", Some("value"), "variable_declarator", R::Value, Some(56)),
    /* 59 */ at(O::Parameters, "«(v)» => add", 0, "formal_parameters", Some("parameters"), "arrow_function", R::Other, Some(58)),
    /* 60 */ at(O::Name, "(«v») =>", 0, "identifier", None, "formal_parameters", R::Parameter, Some(59)),
    /* 61 */ at(O::Call, "add(v, v)", 0, "call_expression", Some("body"), "arrow_function", R::Body, Some(58)),
    /* 62 */ at(O::Name, "add", 3, "identifier", Some("function"), "call_expression", R::Callee, Some(61)),
    /* 63 */ at(O::Arguments, "(v, v)", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(61)),
    /* 64 */ at(O::Name, "(«v», v)", 0, "identifier", None, "arguments", R::Argument, Some(63)),
    /* 65 */ at(O::Name, "(v, «v»)", 0, "identifier", None, "arguments", R::Argument, Some(63)),
    // Two comparisons in JavaScript; TSX reads the same bytes as a generic call.
    /* 66 */ at(O::Assign, "cmp = a < b > (c)", 0, "variable_declarator", None, "lexical_declaration", R::Other, Some(6)),
    /* 67 */ at(O::Name, "«cmp» =", 0, "identifier", Some("name"), "variable_declarator", R::Target, Some(66)),
    /* 68 */ gap(O::Unsupported, "a < b > (c)", 0, "binary_expression", Some("value"), "variable_declarator", R::Value, Some(66)),
    /* 69 */ at(O::Return, "return total;", 0, "return_statement", None, "statement_block", R::Other, Some(6)),
    /* 70 */ at(O::Name, "return «total»;", 0, "identifier", None, "return_statement", R::Value, Some(69)),
];

#[rustfmt::skip]
const RUN_DEFS: &[Def] = &[
    Def { symbol: "run", disambiguator: 0, at: ("run", 0), span: ("function run(…\n}", 0) },
    Def { symbol: "run::<anon>", disambiguator: 0, at: ("(v) => add", 0), span: ("(v) => add(v, v)", 0) },
];

#[rustfmt::skip]
const RUN_SITES: &[Site] = &[
    site("run", "add", 0, ("add", 1), ("add(total, path.slice(size))", 0)),
    Site { qualifier: Some("path"), ..site("run", "slice", 0, ("slice", 0), ("path.slice(size)", 0)) },
    site("run", "add", 1, ("add", 2), ("add(total, inc(i))", 0)),
    site("run", "inc", 0, ("inc", 0), ("inc(i)", 0)),
    site("run::<anon>", "add", 0, ("add", 3), ("add(v, v)", 0)),
];

const PICK: &str = "function pick(fns, obj, key) {
  const é = \"ü\"; mark(é);
  const out = fns[0](inner(1));
  return obj[key](inner(2));
}
";

#[rustfmt::skip]
const PICK_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, PICK, 0, "program", None, "", R::Other, None),
    /* 1 */ at(O::Function, "function pick(…\n}", 0, "function_declaration", None, "program", R::Other, Some(0)),
    /* 2 */ at(O::Name, "pick", 0, "identifier", Some("name"), "function_declaration", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(fns, obj, key)", 0, "formal_parameters", Some("parameters"), "function_declaration", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«fns», obj, key)", 0, "identifier", None, "formal_parameters", R::Parameter, Some(3)),
    /* 5 */ at(O::Name, "(fns, «obj», key)", 0, "identifier", None, "formal_parameters", R::Parameter, Some(3)),
    /* 6 */ at(O::Name, "(fns, obj, «key»)", 0, "identifier", None, "formal_parameters", R::Parameter, Some(3)),
    /* 7 */ at(O::Block, "{\n  const é…\n}", 0, "statement_block", Some("body"), "function_declaration", R::Body, Some(1)),
    /* 8 */ at(O::Assign, "é = \"ü\"", 0, "variable_declarator", None, "lexical_declaration", R::Other, Some(7)),
    /* 9 */ at(O::Name, "const «é»", 0, "identifier", Some("name"), "variable_declarator", R::Target, Some(8)),
    /* 10 */ at(O::Literal, "\"ü\"", 0, "string", Some("value"), "variable_declarator", R::Value, Some(8)),
    /* 11 */ at(O::Call, "mark(é)", 0, "call_expression", None, "expression_statement", R::Other, Some(7)),
    /* 12 */ at(O::Name, "mark", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(11)),
    /* 13 */ at(O::Arguments, "(é)", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(11)),
    /* 14 */ at(O::Name, "(«é»)", 0, "identifier", None, "arguments", R::Argument, Some(13)),
    /* 15 */ at(O::Assign, "out = fns[0](inner(1))", 0, "variable_declarator", None, "lexical_declaration", R::Other, Some(7)),
    /* 16 */ at(O::Name, "«out» =", 0, "identifier", Some("name"), "variable_declarator", R::Target, Some(15)),
    /* 17 */ at(O::Call, "fns[0](inner(1))", 0, "call_expression", Some("value"), "variable_declarator", R::Value, Some(15)),
    /* 18 */ gap(O::Unsupported, "fns[0]", 0, "subscript_expression", Some("function"), "call_expression", R::Callee, Some(17)),
    /* 19 */ at(O::Arguments, "(inner(1))", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(17)),
    /* 20 */ at(O::Call, "inner(1)", 0, "call_expression", None, "arguments", R::Argument, Some(19)),
    /* 21 */ at(O::Name, "inner", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(20)),
    /* 22 */ at(O::Arguments, "(1)", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(20)),
    /* 23 */ at(O::Literal, "(«1»)", 0, "number", None, "arguments", R::Argument, Some(22)),
    /* 24 */ at(O::Return, "return obj[key](inner(2));", 0, "return_statement", None, "statement_block", R::Other, Some(7)),
    /* 25 */ at(O::Call, "obj[key](inner(2))", 0, "call_expression", None, "return_statement", R::Value, Some(24)),
    /* 26 */ gap(O::Unsupported, "obj[key]", 0, "subscript_expression", Some("function"), "call_expression", R::Callee, Some(25)),
    /* 27 */ at(O::Arguments, "(inner(2))", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(25)),
    /* 28 */ at(O::Call, "inner(2)", 0, "call_expression", None, "arguments", R::Argument, Some(27)),
    /* 29 */ at(O::Name, "inner", 1, "identifier", Some("function"), "call_expression", R::Callee, Some(28)),
    /* 30 */ at(O::Arguments, "(2)", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(28)),
    /* 31 */ at(O::Literal, "(«2»)", 0, "number", None, "arguments", R::Argument, Some(30)),
];

#[rustfmt::skip]
const PICK_SITES: &[Site] = &[
    site("pick", "mark", 0, ("mark", 0), ("mark(é)", 0)),
    Site { hint: "<dynamic>", name: None, ..site("pick", "", 0, ("fns[0]", 0), ("fns[0](inner(1))", 0)) },
    site("pick", "inner", 0, ("inner", 0), ("inner(1)", 0)),
    Site { hint: "<dynamic>", name: None, ..site("pick", "", 1, ("obj[key]", 0), ("obj[key](inner(2))", 0)) },
    site("pick", "inner", 1, ("inner", 1), ("inner(2)", 0)),
];

#[rustfmt::skip]
const EDGES: &[Edge] = &[
    edge("function_declaration", &["name"], R::Name),
    edge("function_declaration", &["body"], R::Body),
    edge("formal_parameters", &["#*:identifier"], R::Parameter),
    edge("variable_declarator", &["name"], R::Target),
    edge("variable_declarator", &["value"], R::Value),
    edge("assignment_expression", &["left"], R::Target),
    edge("assignment_expression", &["right"], R::Value),
    edge("member_expression", &["object"], R::Receiver),
    edge("member_expression", &["property"], R::Property),
    edge("call_expression", &["function"], R::Callee),
    edge("call_expression", &["arguments"], R::Arguments),
    edge("arguments", &["#*"], R::Argument),
    edge("if_statement", &["condition"], R::Test),
    edge("if_statement", &["consequence"], R::Then),
    edge("if_statement", &["alternative:else_clause", "#0:statement_block"], R::Else),
    edge("for_statement", &["initializer:lexical_declaration", "#0:variable_declarator"], R::Initializer),
    edge("for_statement", &["condition"], R::Test),
    edge("for_statement", &["increment"], R::Increment),
    edge("for_statement", &["body"], R::Body),
    edge("return_statement", &["#0"], R::Value),
    edge("arrow_function", &["body"], R::Body),
];

/// Optional calls and optional members, pinned as observed.
const OPTIONAL: &str = "function opt(a, b) {
  a?.();
  b?.c(1);
}
";

pub static PROFILE: Profile = Profile {
    extension: "js",
    id: "javascript",
    version: "0.25.0",
    language: || tree_sitter_javascript::LANGUAGE.into(),
    records: &[
        Case {
            id: "javascript-run",
            path: "web/run.js",
            source: RUN,
            ops: RUN_OPS,
            defs: RUN_DEFS,
            sites: RUN_SITES,
            pins: &[],
        },
        Case {
            id: "javascript-pick",
            path: "web/pick.js",
            source: PICK,
            ops: PICK_OPS,
            defs: &[Def {
                symbol: "pick",
                disambiguator: 0,
                at: ("pick", 0),
                span: ("function pick(…\n}", 0),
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
        path: "web/bad.js",
        source: "function broken(x {\n  mark(x);\n}\n",
    },
    missing_after: ("(x", 0),
    sibling: Neighbor {
        path: "lib/other.js",
        source: "function other() {\n  mark(2);\n}\n",
    },
    shared: "mark",
    edges: EDGES,
    receivers: &[("member_expression", "object")],
    calleeless: &[],
    observations: &[Observation {
        id: "javascript-optional",
        path: "web/opt.js",
        source: OPTIONAL,
        note: "a?.() and b?.c() are indexed as plain calls although each runs only when its receiver is not nullish",
        complete: true,
        diagnostics: &[],
        defs: &[Def {
            symbol: "opt",
            disambiguator: 0,
            at: ("opt", 0),
            span: ("function opt(…\n}", 0),
        }],
        sites: &[
            site("opt", "a", 0, ("«a»?.()", 0), ("a?.()", 0)),
            Site {
                qualifier: Some("b"),
                ..site("opt", "c", 0, ("b?.«c»", 0), ("b?.c(1)", 0))
            },
        ],
    }],
};
