//! C#: member access, conditional access, using and lambda. Arguments are
//! wrapped in argument nodes, unlike Go and Java.
use crate::{
    Case, Def, Edge, Neighbor, Occ, Op as O, Pin, Profile, Role as R, Site, at, edge, gap, site,
};

const RUN: &str = "class Demo {
    // fake(1) is a comment lookalike
    int Run(string path, int n) {
        int total = 0;
        this.cfg.limit = n;
        var note = \"add(9)\";
        if (path == null) {
            return 0;
        } else {
            total = Add(total, path.Length);
        }
        for (int i = 0; i < n; i++) {
            total = Add(total, Inc(i));
        }
        using (var f = Open(path)) {
            f?.Flush(note);
        }
        Func<int, int> h = x => Add(x, x);
        return h(total);
    }
}
";

#[rustfmt::skip]
const RUN_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, RUN, 0, "compilation_unit", None, "", R::Other, None),
    /* 1 */ at(O::Function, "int Run(…\n    }", 0, "method_declaration", None, "declaration_list", R::Other, Some(0)),
    /* 2 */ at(O::Name, "Run", 0, "identifier", Some("name"), "method_declaration", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(string path, int n)", 0, "parameter_list", Some("parameters"), "method_declaration", R::Other, Some(1)),
    /* 4 */ at(O::Name, "string «path»", 0, "identifier", Some("name"), "parameter", R::Parameter, Some(3)),
    /* 5 */ at(O::Block, "{\n        int total…\n    }", 0, "block", Some("body"), "method_declaration", R::Body, Some(1)),
    /* 6 */ at(O::Assign, "total = 0", 0, "variable_declarator", None, "variable_declaration", R::Other, Some(5)),
    /* 7 */ at(O::Name, "«total» = 0", 0, "identifier", Some("name"), "variable_declarator", R::Target, Some(6)),
    /* 8 */ at(O::Literal, "total = «0»", 0, "integer_literal", None, "variable_declarator", R::Value, Some(6)),
    /* 9 */ at(O::Assign, "this.cfg.limit = n", 0, "assignment_expression", None, "expression_statement", R::Other, Some(5)),
    /* 10 */ at(O::Member, "this.cfg.limit", 0, "member_access_expression", Some("left"), "assignment_expression", R::Target, Some(9)),
    /* 11 */ at(O::Member, "this.cfg", 0, "member_access_expression", Some("expression"), "member_access_expression", R::Receiver, Some(10)),
    /* 12 */ gap(O::Name, "this", 0, "this", Some("expression"), "member_access_expression", R::Receiver, Some(11)),
    /* 13 */ at(O::Name, "cfg", 0, "identifier", Some("name"), "member_access_expression", R::Property, Some(11)),
    /* 14 */ at(O::Name, "limit", 0, "identifier", Some("name"), "member_access_expression", R::Property, Some(10)),
    /* 15 */ at(O::Name, "limit = «n»", 0, "identifier", Some("right"), "assignment_expression", R::Value, Some(9)),
    /* 16 */ at(O::Assign, "note = \"add(9)\"", 0, "variable_declarator", None, "variable_declaration", R::Other, Some(5)),
    /* 17 */ at(O::Literal, "\"add(9)\"", 0, "string_literal", None, "variable_declarator", R::Value, Some(16)),
    /* 18 */ at(O::Conditional, "if (path == null) {…path.Length);\n        }", 0, "if_statement", None, "block", R::Other, Some(5)),
    /* 19 */ gap(O::Unsupported, "path == null", 0, "binary_expression", Some("condition"), "if_statement", R::Test, Some(18)),
    /* 20 */ at(O::Block, "{\n            return 0;\n        }", 0, "block", Some("consequence"), "if_statement", R::Then, Some(18)),
    /* 21 */ at(O::Return, "return 0;", 0, "return_statement", None, "block", R::Other, Some(20)),
    /* 22 */ at(O::Literal, "return «0»;", 0, "integer_literal", None, "return_statement", R::Value, Some(21)),
    /* 23 */ at(O::Block, "{\n            total = Add(total, path.Length);\n        }", 0, "block", Some("alternative"), "if_statement", R::Else, Some(18)),
    /* 24 */ at(O::Assign, "total = Add(total, path.Length)", 0, "assignment_expression", None, "expression_statement", R::Other, Some(23)),
    /* 25 */ at(O::Name, "«total» = Add(total, path", 0, "identifier", Some("left"), "assignment_expression", R::Target, Some(24)),
    /* 26 */ at(O::Call, "Add(total, path.Length)", 0, "invocation_expression", Some("right"), "assignment_expression", R::Value, Some(24)),
    /* 27 */ at(O::Name, "Add", 0, "identifier", Some("function"), "invocation_expression", R::Callee, Some(26)),
    /* 28 */ at(O::Arguments, "(total, path.Length)", 0, "argument_list", Some("arguments"), "invocation_expression", R::Arguments, Some(26)),
    /* 29 */ at(O::Name, "Add(«total», path", 0, "identifier", None, "argument", R::Argument, Some(28)),
    /* 30 */ at(O::Member, "path.Length", 0, "member_access_expression", None, "argument", R::Argument, Some(28)),
    /* 31 */ at(O::Name, "«path».Length", 0, "identifier", Some("expression"), "member_access_expression", R::Receiver, Some(30)),
    /* 32 */ at(O::Name, "Length", 0, "identifier", Some("name"), "member_access_expression", R::Property, Some(30)),
    /* 33 */ at(O::Loop, "for (int i = 0; i < n; i++) {…\n        }", 0, "for_statement", None, "block", R::Other, Some(5)),
    /* 34 */ at(O::Assign, "int «i = 0»", 0, "variable_declarator", None, "variable_declaration", R::Initializer, Some(33)),
    /* 35 */ gap(O::Unsupported, "i < n", 0, "binary_expression", Some("condition"), "for_statement", R::Test, Some(33)),
    /* 36 */ gap(O::Unsupported, "i++", 0, "postfix_unary_expression", Some("update"), "for_statement", R::Increment, Some(33)),
    /* 37 */ at(O::Block, "{\n            total = Add(total, Inc(i));\n        }", 0, "block", Some("body"), "for_statement", R::Body, Some(33)),
    /* 38 */ at(O::Assign, "total = Add(total, Inc(i))", 0, "assignment_expression", None, "expression_statement", R::Other, Some(37)),
    /* 39 */ at(O::Call, "Add(total, Inc(i))", 0, "invocation_expression", Some("right"), "assignment_expression", R::Value, Some(38)),
    /* 40 */ at(O::Name, "Add", 1, "identifier", Some("function"), "invocation_expression", R::Callee, Some(39)),
    /* 41 */ at(O::Arguments, "(total, Inc(i))", 0, "argument_list", Some("arguments"), "invocation_expression", R::Arguments, Some(39)),
    /* 42 */ at(O::Name, "Add(«total», Inc", 0, "identifier", None, "argument", R::Argument, Some(41)),
    /* 43 */ at(O::Call, "Inc(i)", 0, "invocation_expression", None, "argument", R::Argument, Some(41)),
    /* 44 */ at(O::Name, "Inc", 0, "identifier", Some("function"), "invocation_expression", R::Callee, Some(43)),
    /* 45 */ at(O::Arguments, "(i)", 0, "argument_list", Some("arguments"), "invocation_expression", R::Arguments, Some(43)),
    /* 46 */ at(O::Name, "Inc(«i»)", 0, "identifier", None, "argument", R::Argument, Some(45)),
    /* 47 */ gap(O::Unsupported, "using (var f = Open(path)) {…\n        }", 0, "using_statement", None, "block", R::Other, Some(5)),
    /* 48 */ at(O::Assign, "f = Open(path)", 0, "variable_declarator", None, "variable_declaration", R::Other, Some(47)),
    /* 49 */ at(O::Call, "Open(path)", 0, "invocation_expression", None, "variable_declarator", R::Value, Some(48)),
    /* 50 */ at(O::Name, "Open", 0, "identifier", Some("function"), "invocation_expression", R::Callee, Some(49)),
    /* 51 */ at(O::Arguments, "(path)", 0, "argument_list", Some("arguments"), "invocation_expression", R::Arguments, Some(49)),
    /* 52 */ at(O::Name, "(«path»)", 0, "identifier", None, "argument", R::Argument, Some(51)),
    /* 53 */ at(O::Block, "{\n            f?.Flush(note);\n        }", 0, "block", Some("body"), "using_statement", R::Body, Some(47)),
    /* 54 */ at(O::Call, "f?.Flush(note)", 0, "invocation_expression", None, "expression_statement", R::Other, Some(53)),
    /* 55 */ at(O::Member, "f?.Flush", 0, "conditional_access_expression", Some("function"), "invocation_expression", R::Callee, Some(54)),
    /* 56 */ at(O::Name, "«f»?.Flush", 0, "identifier", Some("condition"), "conditional_access_expression", R::Receiver, Some(55)),
    /* 57 */ gap(O::Member, ".Flush", 0, "member_binding_expression", None, "conditional_access_expression", R::Property, Some(55)),
    /* 58 */ at(O::Name, "Flush", 0, "identifier", Some("name"), "member_binding_expression", R::Property, Some(57)),
    /* 59 */ at(O::Arguments, "(note)", 0, "argument_list", Some("arguments"), "invocation_expression", R::Arguments, Some(54)),
    /* 60 */ at(O::Name, "(«note»)", 0, "identifier", None, "argument", R::Argument, Some(59)),
    /* 61 */ at(O::Assign, "h = x => Add(x, x)", 0, "variable_declarator", None, "variable_declaration", R::Other, Some(5)),
    /* 62 */ at(O::Function, "x => Add(x, x)", 0, "lambda_expression", None, "variable_declarator", R::Value, Some(61)),
    /* 63 */ at(O::Name, "«x» => Add", 0, "implicit_parameter", Some("parameters"), "lambda_expression", R::Parameter, Some(62)),
    /* 64 */ at(O::Call, "Add(x, x)", 0, "invocation_expression", Some("body"), "lambda_expression", R::Body, Some(62)),
    /* 65 */ at(O::Name, "Add", 2, "identifier", Some("function"), "invocation_expression", R::Callee, Some(64)),
    /* 66 */ at(O::Arguments, "(x, x)", 0, "argument_list", Some("arguments"), "invocation_expression", R::Arguments, Some(64)),
    /* 67 */ at(O::Name, "(«x», x)", 0, "identifier", None, "argument", R::Argument, Some(66)),
    /* 68 */ at(O::Name, "(x, «x»)", 0, "identifier", None, "argument", R::Argument, Some(66)),
    /* 69 */ at(O::Return, "return h(total);", 0, "return_statement", None, "block", R::Other, Some(5)),
    /* 70 */ at(O::Call, "h(total)", 0, "invocation_expression", None, "return_statement", R::Value, Some(69)),
    /* 71 */ at(O::Name, "«h»(total)", 0, "identifier", Some("function"), "invocation_expression", R::Callee, Some(70)),
    /* 72 */ at(O::Arguments, "(total)", 0, "argument_list", Some("arguments"), "invocation_expression", R::Arguments, Some(70)),
    /* 73 */ at(O::Name, "(«total»)", 0, "identifier", None, "argument", R::Argument, Some(72)),
];

#[rustfmt::skip]
const RUN_DEFS: &[Def] = &[
    Def { symbol: "Run", disambiguator: 0, at: ("Run", 0), span: ("int Run(…\n    }", 0) },
    Def { symbol: "Run::<anon>", disambiguator: 0, at: ("x => Add", 0), span: ("x => Add(x, x)", 0) },
];

#[rustfmt::skip]
const RUN_SITES: &[Site] = &[
    site("Run", "Add", 0, ("Add", 0), ("Add(total, path.Length)", 0)),
    site("Run", "Add", 1, ("Add", 1), ("Add(total, Inc(i))", 0)),
    site("Run", "Inc", 0, ("Inc", 0), ("Inc(i)", 0)),
    site("Run", "Open", 0, ("Open", 0), ("Open(path)", 0)),
    // The conditional receiver is reported like a plain receiver.
    Site { qualifier: Some("f"), ..site("Run", "Flush", 0, ("Flush", 0), ("f?.Flush(note)", 0)) },
    site("Run::<anon>", "Add", 0, ("Add", 2), ("Add(x, x)", 0)),
    site("Run", "h", 0, ("«h»(total)", 0), ("h(total)", 0)),
];

const PICK: &str = "class Dyn {
    int Pick(Func<int, int>[] fns) {
        var é = \"ü\"; Mark(é);
        return fns[0](Inner(1));
    }
}
";

#[rustfmt::skip]
const PICK_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, PICK, 0, "compilation_unit", None, "", R::Other, None),
    /* 1 */ at(O::Function, "int Pick(…\n    }", 0, "method_declaration", None, "declaration_list", R::Other, Some(0)),
    /* 2 */ at(O::Name, "Pick", 0, "identifier", Some("name"), "method_declaration", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(Func<int, int>[] fns)", 0, "parameter_list", Some("parameters"), "method_declaration", R::Other, Some(1)),
    /* 4 */ at(O::Name, "[] «fns»)", 0, "identifier", Some("name"), "parameter", R::Parameter, Some(3)),
    /* 5 */ at(O::Block, "{\n        var…\n    }", 0, "block", Some("body"), "method_declaration", R::Body, Some(1)),
    /* 6 */ at(O::Assign, "é = \"ü\"", 0, "variable_declarator", None, "variable_declaration", R::Other, Some(5)),
    /* 7 */ at(O::Name, "var «é»", 0, "identifier", Some("name"), "variable_declarator", R::Target, Some(6)),
    /* 8 */ at(O::Literal, "\"ü\"", 0, "string_literal", None, "variable_declarator", R::Value, Some(6)),
    /* 9 */ at(O::Call, "Mark(é)", 0, "invocation_expression", None, "expression_statement", R::Other, Some(5)),
    /* 10 */ at(O::Name, "Mark", 0, "identifier", Some("function"), "invocation_expression", R::Callee, Some(9)),
    /* 11 */ at(O::Arguments, "(é)", 0, "argument_list", Some("arguments"), "invocation_expression", R::Arguments, Some(9)),
    /* 12 */ at(O::Name, "(«é»)", 0, "identifier", None, "argument", R::Argument, Some(11)),
    /* 13 */ at(O::Return, "return fns[0](Inner(1));", 0, "return_statement", None, "block", R::Other, Some(5)),
    /* 14 */ at(O::Call, "fns[0](Inner(1))", 0, "invocation_expression", None, "return_statement", R::Value, Some(13)),
    /* 15 */ gap(O::Unsupported, "fns[0]", 0, "element_access_expression", Some("function"), "invocation_expression", R::Callee, Some(14)),
    /* 16 */ at(O::Arguments, "(Inner(1))", 0, "argument_list", Some("arguments"), "invocation_expression", R::Arguments, Some(14)),
    /* 17 */ at(O::Call, "Inner(1)", 0, "invocation_expression", None, "argument", R::Argument, Some(16)),
    /* 18 */ at(O::Name, "Inner", 0, "identifier", Some("function"), "invocation_expression", R::Callee, Some(17)),
    /* 19 */ at(O::Arguments, "(1)", 0, "argument_list", Some("arguments"), "invocation_expression", R::Arguments, Some(17)),
    /* 20 */ at(O::Literal, "(«1»)", 0, "integer_literal", None, "argument", R::Argument, Some(19)),
];

#[rustfmt::skip]
const PICK_SITES: &[Site] = &[
    site("Pick", "Mark", 0, ("Mark", 0), ("Mark(é)", 0)),
    Site { owner: "Pick", hint: "<dynamic>", ordinal: 0, name: None, qualifier: None, at: ("fns[0]", 0), span: ("fns[0](Inner(1))", 0), gap: false },
    site("Pick", "Inner", 0, ("Inner", 0), ("Inner(1)", 0)),
];

#[rustfmt::skip]
const EDGES: &[Edge] = &[
    edge("method_declaration", &["name"], R::Name),
    edge("method_declaration", &["body"], R::Body),
    edge("parameter_list", &["#*:parameter", "name"], R::Parameter),
    edge("variable_declarator", &["name"], R::Target),
    // The grammar omits a field for the initial value.
    edge("variable_declarator", &["#0"], R::Value),
    edge("assignment_expression", &["left"], R::Target),
    edge("assignment_expression", &["right"], R::Value),
    edge("member_access_expression", &["expression"], R::Receiver),
    edge("member_access_expression", &["name"], R::Property),
    edge("conditional_access_expression", &["condition"], R::Receiver),
    edge("conditional_access_expression", &["#0:member_binding_expression"], R::Property),
    edge("member_binding_expression", &["name"], R::Property),
    edge("invocation_expression", &["function"], R::Callee),
    edge("invocation_expression", &["arguments"], R::Arguments),
    edge("argument_list", &["#*:argument", "#0"], R::Argument),
    edge("if_statement", &["condition"], R::Test),
    edge("if_statement", &["consequence"], R::Then),
    edge("if_statement", &["alternative"], R::Else),
    edge("for_statement", &["initializer:variable_declaration", "#0"], R::Initializer),
    edge("for_statement", &["condition"], R::Test),
    edge("for_statement", &["update"], R::Increment),
    edge("for_statement", &["body"], R::Body),
    edge("return_statement", &["#0"], R::Value),
    edge("lambda_expression", &["parameters:implicit_parameter"], R::Parameter),
    edge("lambda_expression", &["body"], R::Body),
    edge("using_statement", &["body"], R::Body),
];

pub static PROFILE: Profile = Profile {
    extension: "cs",
    id: "csharp",
    version: "0.24.0",
    language: || tree_sitter_c_sharp::LANGUAGE.into(),
    records: &[
        Case {
            id: "csharp-run",
            path: "svc/Demo.cs",
            source: RUN,
            ops: RUN_OPS,
            defs: RUN_DEFS,
            sites: RUN_SITES,
            pins: &[],
        },
        Case {
            id: "csharp-pick",
            path: "svc/Dyn.cs",
            source: PICK,
            ops: PICK_OPS,
            defs: &[Def {
                symbol: "Pick",
                disambiguator: 0,
                at: ("Pick", 0),
                span: ("int Pick(…\n    }", 0),
            }],
            sites: PICK_SITES,
            // Two-byte é and two-byte ü precede the call on this line.
            pins: &[
                Pin {
                    text: "Mark(é)",
                    nth: 0,
                    line: 3,
                    column: 24,
                },
                Pin {
                    text: "(«é»)",
                    nth: 0,
                    line: 3,
                    column: 29,
                },
            ],
        },
    ],
    malformed: Neighbor {
        path: "svc/Bad.cs",
        source: "class Bad {\n    void Broken(int x {\n        Mark(x);\n    }\n}\n",
    },
    missing_after: ("int x", 0),
    sibling: Neighbor {
        path: "lib/Other.cs",
        source: "class Other {\n    void Call() {\n        Mark(2);\n    }\n}\n",
    },
    shared: "Mark",
    edges: EDGES,
    receivers: &[
        ("member_access_expression", "expression"),
        ("conditional_access_expression", "condition"),
    ],
};
