//! Go: short declaration, nil-error test, defer and multiple return.
use crate::{
    Case, Def, Edge, Neighbor, Occ, Op as O, Pin, Profile, Role as R, Site, at, edge, gap, site,
};

const RUN: &str = "package demo

// fake(1) is a comment lookalike
func Run(path string, n int) (int, error) {
\ttotal := 0
\tcfg.limit = n
\tnote := \"add(9)\"
\tdata, err := os.ReadFile(path)
\tif err != nil {
\t\treturn 0, err
\t} else {
\t\ttotal = add(total, len(data))
\t}
\tfor i := 0; i < n; i++ {
\t\ttotal = add(total, inc(i))
\t}
\tdefer log.Println(note)
\th := func(x int) int { return add(x, x) }
\treturn h(total), nil
}
";

#[rustfmt::skip]
const RUN_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, RUN, 0, "source_file", None, "", R::Other, None),
    /* 1 */ at(O::Function, "func Run(…\n}", 0, "function_declaration", None, "source_file", R::Other, Some(0)),
    /* 2 */ at(O::Name, "Run", 0, "identifier", Some("name"), "function_declaration", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(path string, n int)", 0, "parameter_list", Some("parameters"), "function_declaration", R::Other, Some(1)),
    /* 4 */ at(O::Name, "path", 0, "identifier", Some("name"), "parameter_declaration", R::Parameter, Some(3)),
    /* 5 */ at(O::Block, "{\n\ttotal := 0…\n}", 0, "block", Some("body"), "function_declaration", R::Body, Some(1)),
    /* 6 */ at(O::Assign, "total := 0", 0, "short_var_declaration", None, "statement_list", R::Other, Some(5)),
    /* 7 */ at(O::Name, "total", 0, "identifier", None, "expression_list", R::Target, Some(6)),
    /* 8 */ at(O::Literal, "0", 0, "int_literal", None, "expression_list", R::Value, Some(6)),
    /* 9 */ at(O::Assign, "cfg.limit = n", 0, "assignment_statement", None, "statement_list", R::Other, Some(5)),
    /* 10 */ at(O::Member, "cfg.limit", 0, "selector_expression", None, "expression_list", R::Target, Some(9)),
    /* 11 */ at(O::Name, "cfg", 0, "identifier", Some("operand"), "selector_expression", R::Receiver, Some(10)),
    /* 12 */ at(O::Name, "limit", 0, "field_identifier", Some("field"), "selector_expression", R::Property, Some(10)),
    /* 13 */ at(O::Name, "limit = «n»", 0, "identifier", None, "expression_list", R::Value, Some(9)),
    /* 14 */ at(O::Assign, "note := \"add(9)\"", 0, "short_var_declaration", None, "statement_list", R::Other, Some(5)),
    /* 15 */ at(O::Literal, "\"add(9)\"", 0, "interpreted_string_literal", None, "expression_list", R::Value, Some(14)),
    /* 16 */ at(O::Assign, "data, err := os.ReadFile(path)", 0, "short_var_declaration", None, "statement_list", R::Other, Some(5)),
    /* 17 */ at(O::Call, "os.ReadFile(path)", 0, "call_expression", None, "expression_list", R::Value, Some(16)),
    /* 18 */ at(O::Member, "os.ReadFile", 0, "selector_expression", Some("function"), "call_expression", R::Callee, Some(17)),
    /* 19 */ at(O::Name, "os", 0, "identifier", Some("operand"), "selector_expression", R::Receiver, Some(18)),
    /* 20 */ at(O::Name, "ReadFile", 0, "field_identifier", Some("field"), "selector_expression", R::Property, Some(18)),
    /* 21 */ at(O::Arguments, "(path)", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(17)),
    /* 22 */ at(O::Name, "(«path»)", 0, "identifier", None, "argument_list", R::Argument, Some(21)),
    /* 23 */ at(O::Conditional, "if err != nil {…len(data))\n\t}", 0, "if_statement", None, "statement_list", R::Other, Some(5)),
    /* 24 */ gap(O::Unsupported, "err != nil", 0, "binary_expression", Some("condition"), "if_statement", R::Test, Some(23)),
    /* 25 */ at(O::Block, "{\n\t\treturn 0, err\n\t}", 0, "block", Some("consequence"), "if_statement", R::Then, Some(23)),
    /* 26 */ at(O::Return, "return 0, err", 0, "return_statement", None, "statement_list", R::Other, Some(25)),
    /* 27 */ gap(O::Unsupported, "0, err", 0, "expression_list", None, "return_statement", R::Value, Some(26)),
    /* 28 */ at(O::Block, "{\n\t\ttotal = add(total, len(data))\n\t}", 0, "block", Some("alternative"), "if_statement", R::Else, Some(23)),
    /* 29 */ at(O::Assign, "total = add(total, len(data))", 0, "assignment_statement", None, "statement_list", R::Other, Some(28)),
    /* 30 */ at(O::Call, "add(total, len(data))", 0, "call_expression", None, "expression_list", R::Value, Some(29)),
    /* 31 */ at(O::Name, "add", 1, "identifier", Some("function"), "call_expression", R::Callee, Some(30)),
    /* 32 */ at(O::Arguments, "(total, len(data))", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(30)),
    /* 33 */ at(O::Name, "total", 2, "identifier", None, "argument_list", R::Argument, Some(32)),
    /* 34 */ at(O::Call, "len(data)", 0, "call_expression", None, "argument_list", R::Argument, Some(32)),
    /* 35 */ at(O::Name, "len", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(34)),
    /* 36 */ at(O::Arguments, "(data)", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(34)),
    /* 37 */ at(O::Name, "(«data»)", 0, "identifier", None, "argument_list", R::Argument, Some(36)),
    /* 38 */ at(O::Loop, "for i := 0; i < n; i++ {…\n\t}", 0, "for_statement", None, "statement_list", R::Other, Some(5)),
    /* 39 */ at(O::Assign, "i := 0", 0, "short_var_declaration", Some("initializer"), "for_clause", R::Initializer, Some(38)),
    /* 40 */ gap(O::Unsupported, "i < n", 0, "binary_expression", Some("condition"), "for_clause", R::Test, Some(38)),
    /* 41 */ gap(O::Unsupported, "i++", 0, "inc_statement", Some("update"), "for_clause", R::Increment, Some(38)),
    /* 42 */ at(O::Block, "{\n\t\ttotal = add(total, inc(i))\n\t}", 0, "block", Some("body"), "for_statement", R::Body, Some(38)),
    /* 43 */ at(O::Assign, "total = add(total, inc(i))", 0, "assignment_statement", None, "statement_list", R::Other, Some(42)),
    /* 44 */ at(O::Call, "add(total, inc(i))", 0, "call_expression", None, "expression_list", R::Value, Some(43)),
    /* 45 */ at(O::Name, "add", 2, "identifier", Some("function"), "call_expression", R::Callee, Some(44)),
    /* 46 */ at(O::Arguments, "(total, inc(i))", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(44)),
    /* 47 */ at(O::Name, "(«total», inc", 0, "identifier", None, "argument_list", R::Argument, Some(46)),
    /* 48 */ at(O::Call, "inc(i)", 0, "call_expression", None, "argument_list", R::Argument, Some(46)),
    /* 49 */ at(O::Name, "inc", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(48)),
    /* 50 */ at(O::Arguments, "(i)", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(48)),
    /* 51 */ at(O::Name, "inc(«i»)", 0, "identifier", None, "argument_list", R::Argument, Some(50)),
    /* 52 */ gap(O::Unsupported, "defer log.Println(note)", 0, "defer_statement", None, "statement_list", R::Other, Some(5)),
    /* 53 */ at(O::Call, "log.Println(note)", 0, "call_expression", None, "defer_statement", R::Other, Some(52)),
    /* 54 */ at(O::Member, "log.Println", 0, "selector_expression", Some("function"), "call_expression", R::Callee, Some(53)),
    /* 55 */ at(O::Name, "log", 0, "identifier", Some("operand"), "selector_expression", R::Receiver, Some(54)),
    /* 56 */ at(O::Name, "Println", 0, "field_identifier", Some("field"), "selector_expression", R::Property, Some(54)),
    /* 57 */ at(O::Arguments, "(note)", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(53)),
    /* 58 */ at(O::Name, "(«note»)", 0, "identifier", None, "argument_list", R::Argument, Some(57)),
    /* 59 */ at(O::Assign, "h := func(x int) int { return add(x, x) }", 0, "short_var_declaration", None, "statement_list", R::Other, Some(5)),
    /* 60 */ at(O::Function, "func(x int) int { return add(x, x) }", 0, "func_literal", None, "expression_list", R::Value, Some(59)),
    /* 61 */ at(O::Parameters, "(x int)", 0, "parameter_list", Some("parameters"), "func_literal", R::Other, Some(60)),
    /* 62 */ at(O::Name, "(«x» int)", 0, "identifier", Some("name"), "parameter_declaration", R::Parameter, Some(61)),
    /* 63 */ at(O::Block, "{ return add(x, x) }", 0, "block", Some("body"), "func_literal", R::Body, Some(60)),
    /* 64 */ at(O::Return, "return add(x, x)", 0, "return_statement", None, "statement_list", R::Other, Some(63)),
    /* 65 */ at(O::Call, "add(x, x)", 0, "call_expression", None, "expression_list", R::Value, Some(64)),
    /* 66 */ at(O::Name, "add", 3, "identifier", Some("function"), "call_expression", R::Callee, Some(65)),
    /* 67 */ at(O::Arguments, "(x, x)", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(65)),
    /* 68 */ at(O::Name, "(«x», x)", 0, "identifier", None, "argument_list", R::Argument, Some(67)),
    /* 69 */ at(O::Name, "(x, «x»)", 0, "identifier", None, "argument_list", R::Argument, Some(67)),
    /* 70 */ at(O::Return, "return h(total), nil", 0, "return_statement", None, "statement_list", R::Other, Some(5)),
    /* 71 */ gap(O::Unsupported, "h(total), nil", 0, "expression_list", None, "return_statement", R::Value, Some(70)),
    /* 72 */ at(O::Call, "h(total)", 0, "call_expression", None, "expression_list", R::Other, Some(71)),
    /* 73 */ at(O::Name, "«h»(total)", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(72)),
    /* 74 */ at(O::Arguments, "(total)", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(72)),
    /* 75 */ at(O::Name, "(«total»)", 0, "identifier", None, "argument_list", R::Argument, Some(74)),
    /* 76 */ at(O::Literal, "nil", 1, "nil", None, "expression_list", R::Other, Some(71)),
];

#[rustfmt::skip]
const RUN_DEFS: &[Def] = &[
    Def { symbol: "Run", disambiguator: 0, at: ("Run", 0), span: ("func Run(…\n}", 0) },
    Def { symbol: "Run::<anon>", disambiguator: 0, at: ("func(x int)", 0), span: ("func(x int) int { return add(x, x) }", 0) },
];

#[rustfmt::skip]
const RUN_SITES: &[Site] = &[
    Site { qualifier: Some("os"), ..site("Run", "ReadFile", 0, ("ReadFile", 0), ("os.ReadFile(path)", 0)) },
    site("Run", "add", 0, ("add", 1), ("add(total, len(data))", 0)),
    site("Run", "len", 0, ("len", 0), ("len(data)", 0)),
    site("Run", "add", 1, ("add", 2), ("add(total, inc(i))", 0)),
    site("Run", "inc", 0, ("inc", 0), ("inc(i)", 0)),
    Site { qualifier: Some("log"), ..site("Run", "Println", 0, ("Println", 0), ("log.Println(note)", 0)) },
    site("Run::<anon>", "add", 0, ("add", 3), ("add(x, x)", 0)),
    site("Run", "h", 0, ("«h»(total)", 0), ("h(total)", 0)),
];

const PICK: &str = "package demo

func Pick(fns []func(int) int) int {
\té := \"ü\"; mark(é)
\treturn fns[0](inner(1))
}
";

#[rustfmt::skip]
const PICK_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, PICK, 0, "source_file", None, "", R::Other, None),
    /* 1 */ at(O::Function, "func Pick(…\n}", 0, "function_declaration", None, "source_file", R::Other, Some(0)),
    /* 2 */ at(O::Name, "Pick", 0, "identifier", Some("name"), "function_declaration", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(fns []func(int) int)", 0, "parameter_list", Some("parameters"), "function_declaration", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«fns» []", 0, "identifier", Some("name"), "parameter_declaration", R::Parameter, Some(3)),
    /* 5 */ at(O::Block, "{\n…\n}", 0, "block", Some("body"), "function_declaration", R::Body, Some(1)),
    /* 6 */ at(O::Assign, "é := \"ü\"", 0, "short_var_declaration", None, "statement_list", R::Other, Some(5)),
    /* 7 */ at(O::Name, "«é» :=", 0, "identifier", None, "expression_list", R::Target, Some(6)),
    /* 8 */ at(O::Literal, "\"ü\"", 0, "interpreted_string_literal", None, "expression_list", R::Value, Some(6)),
    /* 9 */ at(O::Call, "mark(é)", 0, "call_expression", None, "expression_statement", R::Other, Some(5)),
    /* 10 */ at(O::Name, "mark", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(9)),
    /* 11 */ at(O::Arguments, "(é)", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(9)),
    /* 12 */ at(O::Name, "(«é»)", 0, "identifier", None, "argument_list", R::Argument, Some(11)),
    /* 13 */ at(O::Return, "return fns[0](inner(1))", 0, "return_statement", None, "statement_list", R::Other, Some(5)),
    /* 14 */ at(O::Call, "fns[0](inner(1))", 0, "call_expression", None, "expression_list", R::Value, Some(13)),
    /* 15 */ gap(O::Unsupported, "fns[0]", 0, "index_expression", Some("function"), "call_expression", R::Callee, Some(14)),
    /* 16 */ at(O::Arguments, "(inner(1))", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(14)),
    /* 17 */ at(O::Call, "inner(1)", 0, "call_expression", None, "argument_list", R::Argument, Some(16)),
    /* 18 */ at(O::Name, "inner", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(17)),
    /* 19 */ at(O::Arguments, "(1)", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(17)),
    /* 20 */ at(O::Literal, "(«1»)", 0, "int_literal", None, "argument_list", R::Argument, Some(19)),
];

#[rustfmt::skip]
const PICK_SITES: &[Site] = &[
    site("Pick", "mark", 0, ("mark", 0), ("mark(é)", 0)),
    Site { owner: "Pick", hint: "<dynamic>", ordinal: 0, name: None, qualifier: None, at: ("fns[0]", 0), span: ("fns[0](inner(1))", 0), gap: false },
    site("Pick", "inner", 0, ("inner", 0), ("inner(1)", 0)),
];

#[rustfmt::skip]
const EDGES: &[Edge] = &[
    edge("function_declaration", &["name"], R::Name),
    edge("function_declaration", &["body"], R::Body),
    edge("func_literal", &["body"], R::Body),
    edge("parameter_list", &["#*:parameter_declaration", "name"], R::Parameter),
    edge("short_var_declaration", &["left:expression_list", "#*"], R::Target),
    edge("short_var_declaration", &["right:expression_list", "#*"], R::Value),
    edge("assignment_statement", &["left:expression_list", "#*"], R::Target),
    edge("assignment_statement", &["right:expression_list", "#*"], R::Value),
    edge("selector_expression", &["operand"], R::Receiver),
    edge("selector_expression", &["field"], R::Property),
    edge("call_expression", &["function"], R::Callee),
    edge("call_expression", &["arguments"], R::Arguments),
    edge("argument_list", &["#*"], R::Argument),
    edge("if_statement", &["condition"], R::Test),
    edge("if_statement", &["consequence"], R::Then),
    edge("if_statement", &["alternative"], R::Else),
    // The clause is an unfielded wrapper that carries the three fields.
    edge("for_statement", &["#0:for_clause", "initializer"], R::Initializer),
    edge("for_statement", &["#0:for_clause", "condition"], R::Test),
    edge("for_statement", &["#0:for_clause", "update"], R::Increment),
    edge("for_statement", &["body"], R::Body),
    // One value is unwrapped; several stay a list.
    edge("return_statement", &["#0:expression_list"], R::Value),
    edge("return_statement", &["#0:expression_list", "#*"], R::Value),
];

pub static PROFILE: Profile = Profile {
    extension: "go",
    id: "go",
    version: "0.25.0",
    language: || tree_sitter_go::LANGUAGE.into(),
    records: &[
        Case {
            id: "go-run",
            path: "svc/run.go",
            source: RUN,
            ops: RUN_OPS,
            defs: RUN_DEFS,
            sites: RUN_SITES,
            pins: &[],
        },
        Case {
            id: "go-pick",
            path: "svc/pick.go",
            source: PICK,
            ops: PICK_OPS,
            defs: &[Def {
                symbol: "Pick",
                disambiguator: 0,
                at: ("Pick", 0),
                span: ("func Pick(…\n}", 0),
            }],
            sites: PICK_SITES,
            // Tab, two-byte é and two-byte ü precede the call on this line.
            pins: &[
                Pin {
                    text: "mark(é)",
                    nth: 0,
                    line: 4,
                    column: 14,
                },
                Pin {
                    text: "(«é»)",
                    nth: 0,
                    line: 4,
                    column: 19,
                },
            ],
        },
    ],
    malformed: Neighbor {
        path: "svc/broken.go",
        source: "package demo\n\nfunc Broken(x int {\n\tmark(x)\n}\n",
    },
    missing_after: ("x int", 0),
    sibling: Neighbor {
        path: "lib/other.go",
        source: "package lib\n\nfunc Other() {\n\tmark(2)\n}\n",
    },
    shared: "mark",
    edges: EDGES,
    receivers: &[("selector_expression", "operand")],
};
