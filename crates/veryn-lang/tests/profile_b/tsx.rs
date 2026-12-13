//! TSX: typed parameters through required_parameter, real JSX with calls in
//! attributes, an attribute arrow and a child expression, and computed callees.
use crate::{
    Case, Def, Edge, Neighbor, Observation, Occ, Op as O, Pin, Profile, Role as R, Site, at, edge,
    gap, site,
};

const RUN: &str = "// fake(1) is a comment lookalike
function Run(path: string, n: number) {
  let total = 0;
  this.cfg.limit = n;
  const note = \"add(9)\";
  if (path === null) {
    return 0;
  } else {
    total = add(total, path.slice(n));
  }
  for (let i = 0; i < n; i++) {
    total = add(total, inc(i));
  }
  const view = <Panel title={fmt(note)} onClick={() => add(total, total)}>{label(total)}</Panel>;
  return view;
}
";

#[rustfmt::skip]
const RUN_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, RUN, 0, "program", None, "", R::Other, None),
    /* 1 */ at(O::Function, "function Run(…\n}", 0, "function_declaration", None, "program", R::Other, Some(0)),
    /* 2 */ at(O::Name, "Run", 0, "identifier", Some("name"), "function_declaration", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(path: string, n: number)", 0, "formal_parameters", Some("parameters"), "function_declaration", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«path»: string", 0, "identifier", Some("pattern"), "required_parameter", R::Parameter, Some(3)),
    /* 5 */ at(O::Name, "«n»: number", 0, "identifier", Some("pattern"), "required_parameter", R::Parameter, Some(3)),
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
    /* 20 */ at(O::Conditional, "if (path === null) {…(n));\n  }", 0, "if_statement", None, "statement_block", R::Other, Some(6)),
    /* 21 */ gap(O::Unsupported, "(path === null)", 0, "parenthesized_expression", Some("condition"), "if_statement", R::Test, Some(20)),
    /* 22 */ at(O::Block, "{\n    return 0;\n  }", 0, "statement_block", Some("consequence"), "if_statement", R::Then, Some(20)),
    /* 23 */ at(O::Return, "return 0;", 0, "return_statement", None, "statement_block", R::Other, Some(22)),
    /* 24 */ at(O::Literal, "return «0»;", 0, "number", None, "return_statement", R::Value, Some(23)),
    /* 25 */ at(O::Block, "{\n    total = add(total, path.slice(n));\n  }", 0, "statement_block", None, "else_clause", R::Else, Some(20)),
    /* 26 */ at(O::Assign, "total = add(total, path.slice(n))", 0, "assignment_expression", None, "expression_statement", R::Other, Some(25)),
    /* 27 */ at(O::Name, "«total» = add(total, path", 0, "identifier", Some("left"), "assignment_expression", R::Target, Some(26)),
    /* 28 */ at(O::Call, "add(total, path.slice(n))", 0, "call_expression", Some("right"), "assignment_expression", R::Value, Some(26)),
    /* 29 */ at(O::Name, "add", 1, "identifier", Some("function"), "call_expression", R::Callee, Some(28)),
    /* 30 */ at(O::Arguments, "(total, path.slice(n))", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(28)),
    /* 31 */ at(O::Name, "add(«total», path", 0, "identifier", None, "arguments", R::Argument, Some(30)),
    /* 32 */ at(O::Call, "path.slice(n)", 0, "call_expression", None, "arguments", R::Argument, Some(30)),
    /* 33 */ at(O::Member, "path.slice", 0, "member_expression", Some("function"), "call_expression", R::Callee, Some(32)),
    /* 34 */ at(O::Name, "«path».slice", 0, "identifier", Some("object"), "member_expression", R::Receiver, Some(33)),
    /* 35 */ at(O::Name, "slice", 0, "property_identifier", Some("property"), "member_expression", R::Property, Some(33)),
    /* 36 */ at(O::Arguments, "slice«(n)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(32)),
    /* 37 */ at(O::Name, "slice(«n»)", 0, "identifier", None, "arguments", R::Argument, Some(36)),
    /* 38 */ at(O::Loop, "for (let i = 0; i < n; i++) {…\n  }", 0, "for_statement", None, "statement_block", R::Other, Some(6)),
    /* 39 */ at(O::Assign, "i = 0", 0, "variable_declarator", None, "lexical_declaration", R::Initializer, Some(38)),
    /* 40 */ gap(O::Unsupported, "i < n", 0, "binary_expression", Some("condition"), "for_statement", R::Test, Some(38)),
    /* 41 */ gap(O::Unsupported, "i++", 0, "update_expression", Some("increment"), "for_statement", R::Increment, Some(38)),
    /* 42 */ at(O::Block, "{\n    total = add(total, inc(i));\n  }", 0, "statement_block", Some("body"), "for_statement", R::Body, Some(38)),
    /* 43 */ at(O::Assign, "total = add(total, inc(i))", 0, "assignment_expression", None, "expression_statement", R::Other, Some(42)),
    /* 44 */ at(O::Name, "«total» = add(total, inc", 0, "identifier", Some("left"), "assignment_expression", R::Target, Some(43)),
    /* 45 */ at(O::Call, "add(total, inc(i))", 0, "call_expression", Some("right"), "assignment_expression", R::Value, Some(43)),
    /* 46 */ at(O::Name, "add", 2, "identifier", Some("function"), "call_expression", R::Callee, Some(45)),
    /* 47 */ at(O::Arguments, "(total, inc(i))", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(45)),
    /* 48 */ at(O::Name, "add(«total», inc", 0, "identifier", None, "arguments", R::Argument, Some(47)),
    /* 49 */ at(O::Call, "inc(i)", 0, "call_expression", None, "arguments", R::Argument, Some(47)),
    /* 50 */ at(O::Name, "inc", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(49)),
    /* 51 */ at(O::Arguments, "(i)", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(49)),
    /* 52 */ at(O::Name, "inc(«i»)", 0, "identifier", None, "arguments", R::Argument, Some(51)),
    // A JSX element renders a component: no common operation. Its
    // attribute, attribute arrow and child calls stay readable below it.
    /* 53 */ at(O::Assign, "view = <Panel…</Panel>", 0, "variable_declarator", None, "lexical_declaration", R::Other, Some(6)),
    /* 54 */ at(O::Name, "«view» =", 0, "identifier", Some("name"), "variable_declarator", R::Target, Some(53)),
    /* 55 */ gap(O::Unsupported, "<Panel…</Panel>", 0, "jsx_element", Some("value"), "variable_declarator", R::Value, Some(53)),
    /* 56 */ at(O::Call, "fmt(note)", 0, "call_expression", None, "jsx_expression", R::Other, Some(55)),
    /* 57 */ at(O::Name, "fmt", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(56)),
    /* 58 */ at(O::Arguments, "(note)", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(56)),
    /* 59 */ at(O::Name, "(«note»)", 0, "identifier", None, "arguments", R::Argument, Some(58)),
    /* 60 */ at(O::Function, "() => add(total, total)", 0, "arrow_function", None, "jsx_expression", R::Other, Some(55)),
    /* 61 */ at(O::Parameters, "«()» => add", 0, "formal_parameters", Some("parameters"), "arrow_function", R::Other, Some(60)),
    /* 62 */ at(O::Call, "add(total, total)", 0, "call_expression", Some("body"), "arrow_function", R::Body, Some(60)),
    /* 63 */ at(O::Name, "add", 3, "identifier", Some("function"), "call_expression", R::Callee, Some(62)),
    /* 64 */ at(O::Arguments, "(total, total)", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(62)),
    /* 65 */ at(O::Name, "(«total», total)", 0, "identifier", None, "arguments", R::Argument, Some(64)),
    /* 66 */ at(O::Name, "(total, «total»)", 0, "identifier", None, "arguments", R::Argument, Some(64)),
    /* 67 */ at(O::Call, "label(total)", 0, "call_expression", None, "jsx_expression", R::Other, Some(55)),
    /* 68 */ at(O::Name, "label", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(67)),
    /* 69 */ at(O::Arguments, "label«(total)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(67)),
    /* 70 */ at(O::Name, "label(«total»)", 0, "identifier", None, "arguments", R::Argument, Some(69)),
    /* 71 */ at(O::Return, "return view;", 0, "return_statement", None, "statement_block", R::Other, Some(6)),
    /* 72 */ at(O::Name, "return «view»;", 0, "identifier", None, "return_statement", R::Value, Some(71)),
];

#[rustfmt::skip]
const RUN_DEFS: &[Def] = &[
    Def { symbol: "Run", disambiguator: 0, at: ("Run", 0), span: ("function Run(…\n}", 0) },
    Def { symbol: "Run::<anon>", disambiguator: 0, at: ("() => add", 0), span: ("() => add(total, total)", 0) },
];

#[rustfmt::skip]
const RUN_SITES: &[Site] = &[
    site("Run", "add", 0, ("add", 1), ("add(total, path.slice(n))", 0)),
    Site { qualifier: Some("path"), ..site("Run", "slice", 0, ("slice", 0), ("path.slice(n)", 0)) },
    site("Run", "add", 1, ("add", 2), ("add(total, inc(i))", 0)),
    site("Run", "inc", 0, ("inc", 0), ("inc(i)", 0)),
    site("Run", "fmt", 0, ("fmt", 0), ("fmt(note)", 0)),
    site("Run::<anon>", "add", 0, ("add", 3), ("add(total, total)", 0)),
    site("Run", "label", 0, ("label", 0), ("label(total)", 0)),
];

const PICK: &str = "function pick(fns: Array<(x: number) => number>, obj: any, key: string) {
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
    /* 3 */ at(O::Parameters, "(fns: Array<(x: number) => number>, obj: any, key: string)", 0, "formal_parameters", Some("parameters"), "function_declaration", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«fns»: Array", 0, "identifier", Some("pattern"), "required_parameter", R::Parameter, Some(3)),
    /* 5 */ at(O::Name, "«obj»: any", 0, "identifier", Some("pattern"), "required_parameter", R::Parameter, Some(3)),
    /* 6 */ at(O::Name, "«key»: string", 0, "identifier", Some("pattern"), "required_parameter", R::Parameter, Some(3)),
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
    edge("formal_parameters", &["#*:required_parameter", "pattern"], R::Parameter),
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

/// Optional calls, an optional member and calls in a self-closing element's
/// attribute and spread attribute, pinned as observed.
const OPTIONAL: &str = "function opt(a: any) {
  a?.(1);
  a?.b(2);
  return <A on={go(3)} {...spread(4)} />;
}
";

pub static PROFILE: Profile = Profile {
    extension: "tsx",
    id: "tsx",
    version: "0.23.2",
    language: || tree_sitter_typescript::LANGUAGE_TSX.into(),
    records: &[
        Case {
            id: "tsx-run",
            path: "ui/Run.tsx",
            source: RUN,
            ops: RUN_OPS,
            defs: RUN_DEFS,
            sites: RUN_SITES,
            pins: &[],
        },
        Case {
            id: "tsx-pick",
            path: "ui/Pick.tsx",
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
        path: "ui/Bad.tsx",
        source: "function broken(x: number {\n  mark(x);\n}\n",
    },
    missing_after: ("x: number", 0),
    sibling: Neighbor {
        path: "lib/Other.tsx",
        source: "function Other() {\n  return <div>{mark(2)}</div>;\n}\n",
    },
    shared: "mark",
    edges: EDGES,
    receivers: &[("member_expression", "object")],
    calleeless: &[],
    observations: &[Observation {
        id: "tsx-optional-jsx",
        path: "ui/Opt.tsx",
        source: OPTIONAL,
        note: "a?.(1) and a?.b(2) are indexed as plain calls although each runs only when its receiver is not nullish; the <A /> element itself is no call site",
        complete: true,
        diagnostics: &[],
        defs: &[Def {
            symbol: "opt",
            disambiguator: 0,
            at: ("opt", 0),
            span: ("function opt(…\n}", 0),
        }],
        sites: &[
            site("opt", "a", 0, ("«a»?.(1)", 0), ("a?.(1)", 0)),
            Site {
                qualifier: Some("a"),
                ..site("opt", "b", 0, ("a?.«b»", 0), ("a?.b(2)", 0))
            },
            site("opt", "go", 0, ("go", 0), ("go(3)", 0)),
            site("opt", "spread", 0, ("spread", 0), ("spread(4)", 0)),
        ],
    }],
};
