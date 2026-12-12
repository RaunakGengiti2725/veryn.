//! Java: method_invocation with the callee in the name field, qualified
//! receiver, lambda and try/finally.
use crate::{
    Case, Def, Edge, Neighbor, Occ, Op as O, Pin, Profile, Role as R, Site, at, edge, gap, site,
};

const RUN: &str = "class Demo {
    // fake(1) is a comment lookalike
    int run(String path, int n) {
        int total = 0;
        this.cfg.limit = n;
        String note = \"add(9)\";
        if (path == null) {
            return 0;
        } else {
            total = add(total, path.length());
        }
        for (int i = 0; i < n; i++) {
            total = add(total, inc(i));
        }
        try {
            java.util.Objects.requireNonNull(path);
        } finally {
            log.info(note);
        }
        Runnable r = () -> add(total, total);
        return total;
    }
}
";

#[rustfmt::skip]
const RUN_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, RUN, 0, "program", None, "", R::Other, None),
    /* 1 */ at(O::Function, "int run(…\n    }", 0, "method_declaration", None, "class_body", R::Other, Some(0)),
    /* 2 */ at(O::Name, "run", 0, "identifier", Some("name"), "method_declaration", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(String path, int n)", 0, "formal_parameters", Some("parameters"), "method_declaration", R::Other, Some(1)),
    /* 4 */ at(O::Name, "String «path»", 0, "identifier", Some("name"), "formal_parameter", R::Parameter, Some(3)),
    /* 5 */ at(O::Block, "{\n        int total…\n    }", 0, "block", Some("body"), "method_declaration", R::Body, Some(1)),
    /* 6 */ at(O::Assign, "total = 0", 0, "variable_declarator", Some("declarator"), "local_variable_declaration", R::Other, Some(5)),
    /* 7 */ at(O::Name, "«total» = 0", 0, "identifier", Some("name"), "variable_declarator", R::Target, Some(6)),
    /* 8 */ at(O::Literal, "total = «0»", 0, "decimal_integer_literal", Some("value"), "variable_declarator", R::Value, Some(6)),
    /* 9 */ at(O::Assign, "this.cfg.limit = n", 0, "assignment_expression", None, "expression_statement", R::Other, Some(5)),
    /* 10 */ at(O::Member, "this.cfg.limit", 0, "field_access", Some("left"), "assignment_expression", R::Target, Some(9)),
    /* 11 */ at(O::Member, "this.cfg", 0, "field_access", Some("object"), "field_access", R::Receiver, Some(10)),
    /* 12 */ at(O::Name, "this", 0, "this", Some("object"), "field_access", R::Receiver, Some(11)),
    /* 13 */ at(O::Name, "cfg", 0, "identifier", Some("field"), "field_access", R::Property, Some(11)),
    /* 14 */ at(O::Name, "limit", 0, "identifier", Some("field"), "field_access", R::Property, Some(10)),
    /* 15 */ at(O::Name, "limit = «n»", 0, "identifier", Some("right"), "assignment_expression", R::Value, Some(9)),
    /* 16 */ at(O::Assign, "note = \"add(9)\"", 0, "variable_declarator", Some("declarator"), "local_variable_declaration", R::Other, Some(5)),
    /* 17 */ at(O::Literal, "\"add(9)\"", 0, "string_literal", Some("value"), "variable_declarator", R::Value, Some(16)),
    /* 18 */ at(O::Conditional, "if (path == null) {…path.length());\n        }", 0, "if_statement", None, "block", R::Other, Some(5)),
    /* 19 */ gap(O::Unsupported, "(path == null)", 0, "parenthesized_expression", Some("condition"), "if_statement", R::Test, Some(18)),
    /* 20 */ at(O::Block, "{\n            return 0;\n        }", 0, "block", Some("consequence"), "if_statement", R::Then, Some(18)),
    /* 21 */ at(O::Return, "return 0;", 0, "return_statement", None, "block", R::Other, Some(20)),
    /* 22 */ at(O::Literal, "return «0»;", 0, "decimal_integer_literal", None, "return_statement", R::Value, Some(21)),
    /* 23 */ at(O::Block, "{\n            total = add(total, path.length());\n        }", 0, "block", Some("alternative"), "if_statement", R::Else, Some(18)),
    /* 24 */ at(O::Assign, "total = add(total, path.length())", 0, "assignment_expression", None, "expression_statement", R::Other, Some(23)),
    /* 25 */ at(O::Name, "«total» = add(total, path", 0, "identifier", Some("left"), "assignment_expression", R::Target, Some(24)),
    /* 26 */ at(O::Call, "add(total, path.length())", 0, "method_invocation", Some("right"), "assignment_expression", R::Value, Some(24)),
    /* 27 */ at(O::Name, "add", 1, "identifier", Some("name"), "method_invocation", R::Callee, Some(26)),
    /* 28 */ at(O::Arguments, "(total, path.length())", 0, "argument_list", Some("arguments"), "method_invocation", R::Arguments, Some(26)),
    /* 29 */ at(O::Name, "add(«total», path", 0, "identifier", None, "argument_list", R::Argument, Some(28)),
    /* 30 */ at(O::Call, "path.length()", 0, "method_invocation", None, "argument_list", R::Argument, Some(28)),
    /* 31 */ at(O::Name, "«path».length", 0, "identifier", Some("object"), "method_invocation", R::Receiver, Some(30)),
    /* 32 */ at(O::Name, "length", 0, "identifier", Some("name"), "method_invocation", R::Callee, Some(30)),
    /* 33 */ at(O::Arguments, "length«()»", 0, "argument_list", Some("arguments"), "method_invocation", R::Arguments, Some(30)),
    /* 34 */ at(O::Loop, "for (int i = 0; i < n; i++) {…\n        }", 0, "for_statement", None, "block", R::Other, Some(5)),
    /* 35 */ at(O::Assign, "int «i = 0»", 0, "variable_declarator", Some("declarator"), "local_variable_declaration", R::Initializer, Some(34)),
    /* 36 */ gap(O::Unsupported, "i < n", 0, "binary_expression", Some("condition"), "for_statement", R::Test, Some(34)),
    /* 37 */ gap(O::Unsupported, "i++", 0, "update_expression", Some("update"), "for_statement", R::Increment, Some(34)),
    /* 38 */ at(O::Block, "{\n            total = add(total, inc(i));\n        }", 0, "block", Some("body"), "for_statement", R::Body, Some(34)),
    /* 39 */ at(O::Assign, "total = add(total, inc(i))", 0, "assignment_expression", None, "expression_statement", R::Other, Some(38)),
    /* 40 */ at(O::Call, "add(total, inc(i))", 0, "method_invocation", Some("right"), "assignment_expression", R::Value, Some(39)),
    /* 41 */ at(O::Name, "add", 2, "identifier", Some("name"), "method_invocation", R::Callee, Some(40)),
    /* 42 */ at(O::Arguments, "(total, inc(i))", 0, "argument_list", Some("arguments"), "method_invocation", R::Arguments, Some(40)),
    /* 43 */ at(O::Name, "add(«total», inc", 0, "identifier", None, "argument_list", R::Argument, Some(42)),
    /* 44 */ at(O::Call, "inc(i)", 0, "method_invocation", None, "argument_list", R::Argument, Some(42)),
    /* 45 */ at(O::Name, "inc", 0, "identifier", Some("name"), "method_invocation", R::Callee, Some(44)),
    /* 46 */ at(O::Arguments, "(i)", 0, "argument_list", Some("arguments"), "method_invocation", R::Arguments, Some(44)),
    /* 47 */ at(O::Name, "inc(«i»)", 0, "identifier", None, "argument_list", R::Argument, Some(46)),
    /* 48 */ gap(O::Unsupported, "try {…log.info(note);\n        }", 0, "try_statement", None, "block", R::Other, Some(5)),
    /* 49 */ at(O::Block, "{\n            java…;\n        }", 0, "block", Some("body"), "try_statement", R::Body, Some(48)),
    /* 50 */ at(O::Call, "java.util.Objects.requireNonNull(path)", 0, "method_invocation", None, "expression_statement", R::Other, Some(49)),
    /* 51 */ at(O::Member, "java.util.Objects", 0, "field_access", Some("object"), "method_invocation", R::Receiver, Some(50)),
    /* 52 */ at(O::Member, "java.util", 0, "field_access", Some("object"), "field_access", R::Receiver, Some(51)),
    /* 53 */ at(O::Name, "«java».util", 0, "identifier", Some("object"), "field_access", R::Receiver, Some(52)),
    /* 54 */ at(O::Name, "java.«util»", 0, "identifier", Some("field"), "field_access", R::Property, Some(52)),
    /* 55 */ at(O::Name, "Objects", 0, "identifier", Some("field"), "field_access", R::Property, Some(51)),
    /* 56 */ at(O::Name, "requireNonNull", 0, "identifier", Some("name"), "method_invocation", R::Callee, Some(50)),
    /* 57 */ at(O::Arguments, "(path)", 0, "argument_list", Some("arguments"), "method_invocation", R::Arguments, Some(50)),
    /* 58 */ at(O::Name, "(«path»)", 0, "identifier", None, "argument_list", R::Argument, Some(57)),
    /* 59 */ gap(O::Unsupported, "finally {…\n        }", 0, "finally_clause", None, "try_statement", R::Other, Some(48)),
    /* 60 */ at(O::Block, "{\n            log.info(note);\n        }", 0, "block", None, "finally_clause", R::Body, Some(59)),
    /* 61 */ at(O::Call, "log.info(note)", 0, "method_invocation", None, "expression_statement", R::Other, Some(60)),
    /* 62 */ at(O::Name, "log", 0, "identifier", Some("object"), "method_invocation", R::Receiver, Some(61)),
    /* 63 */ at(O::Name, "info", 0, "identifier", Some("name"), "method_invocation", R::Callee, Some(61)),
    /* 64 */ at(O::Arguments, "(note)", 0, "argument_list", Some("arguments"), "method_invocation", R::Arguments, Some(61)),
    /* 65 */ at(O::Name, "(«note»)", 0, "identifier", None, "argument_list", R::Argument, Some(64)),
    /* 66 */ at(O::Assign, "r = () -> add(total, total)", 0, "variable_declarator", Some("declarator"), "local_variable_declaration", R::Other, Some(5)),
    /* 67 */ at(O::Function, "() -> add(total, total)", 0, "lambda_expression", Some("value"), "variable_declarator", R::Value, Some(66)),
    /* 68 */ at(O::Parameters, "«()» -> add", 0, "formal_parameters", Some("parameters"), "lambda_expression", R::Other, Some(67)),
    /* 69 */ at(O::Call, "add(total, total)", 0, "method_invocation", Some("body"), "lambda_expression", R::Body, Some(67)),
    /* 70 */ at(O::Name, "add", 3, "identifier", Some("name"), "method_invocation", R::Callee, Some(69)),
    /* 71 */ at(O::Arguments, "(total, total)", 0, "argument_list", Some("arguments"), "method_invocation", R::Arguments, Some(69)),
    /* 72 */ at(O::Name, "(«total», total)", 0, "identifier", None, "argument_list", R::Argument, Some(71)),
    /* 73 */ at(O::Name, "(total, «total»)", 0, "identifier", None, "argument_list", R::Argument, Some(71)),
    /* 74 */ at(O::Return, "return total;", 0, "return_statement", None, "block", R::Other, Some(5)),
    /* 75 */ at(O::Name, "return «total»;", 0, "identifier", None, "return_statement", R::Value, Some(74)),
];

#[rustfmt::skip]
const RUN_DEFS: &[Def] = &[
    Def { symbol: "run", disambiguator: 0, at: ("run", 0), span: ("int run(…\n    }", 0) },
    Def { symbol: "run::<anon>", disambiguator: 0, at: ("() -> add", 0), span: ("() -> add(total, total)", 0) },
];

#[rustfmt::skip]
const RUN_SITES: &[Site] = &[
    site("run", "add", 0, ("add", 1), ("add(total, path.length())", 0)),
    Site { qualifier: Some("path"), ..site("run", "length", 0, ("length", 0), ("path.length()", 0)) },
    site("run", "add", 1, ("add", 2), ("add(total, inc(i))", 0)),
    site("run", "inc", 0, ("inc", 0), ("inc(i)", 0)),
    // Observed: the static qualified receiver java.util.Objects is dropped.
    Site { gap: true, ..site("run", "requireNonNull", 0, ("requireNonNull", 0), ("java.util.Objects.requireNonNull(path)", 0)) },
    Site { qualifier: Some("log"), ..site("run", "info", 0, ("info", 0), ("log.info(note)", 0)) },
    site("run::<anon>", "add", 0, ("add", 3), ("add(total, total)", 0)),
];

const PICK: &str = "class Dyn {
    int pick(java.util.function.IntUnaryOperator[] fns) {
        String é = \"ü\"; mark(é);
        java.util.function.IntSupplier s = make(inner(2))::getAsInt;
        return fns[0].applyAsInt(inner(1));
    }
}
";

#[rustfmt::skip]
const PICK_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, PICK, 0, "program", None, "", R::Other, None),
    /* 1 */ at(O::Function, "int pick(…\n    }", 0, "method_declaration", None, "class_body", R::Other, Some(0)),
    /* 2 */ at(O::Name, "pick", 0, "identifier", Some("name"), "method_declaration", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(java.util.function.IntUnaryOperator[] fns)", 0, "formal_parameters", Some("parameters"), "method_declaration", R::Other, Some(1)),
    /* 4 */ at(O::Name, "[] «fns»)", 0, "identifier", Some("name"), "formal_parameter", R::Parameter, Some(3)),
    /* 5 */ at(O::Block, "{\n        String…\n    }", 0, "block", Some("body"), "method_declaration", R::Body, Some(1)),
    /* 6 */ at(O::Assign, "é = \"ü\"", 0, "variable_declarator", Some("declarator"), "local_variable_declaration", R::Other, Some(5)),
    /* 7 */ at(O::Name, "String «é»", 0, "identifier", Some("name"), "variable_declarator", R::Target, Some(6)),
    /* 8 */ at(O::Literal, "\"ü\"", 0, "string_literal", Some("value"), "variable_declarator", R::Value, Some(6)),
    /* 9 */ at(O::Call, "mark(é)", 0, "method_invocation", None, "expression_statement", R::Other, Some(5)),
    /* 10 */ at(O::Name, "mark", 0, "identifier", Some("name"), "method_invocation", R::Callee, Some(9)),
    /* 11 */ at(O::Arguments, "(é)", 0, "argument_list", Some("arguments"), "method_invocation", R::Arguments, Some(9)),
    /* 12 */ at(O::Name, "(«é»)", 0, "identifier", None, "argument_list", R::Argument, Some(11)),
    /* 13 */ at(O::Assign, "s = make(inner(2))::getAsInt", 0, "variable_declarator", Some("declarator"), "local_variable_declaration", R::Other, Some(5)),
    /* 14 */ gap(O::Unsupported, "make(inner(2))::getAsInt", 0, "method_reference", Some("value"), "variable_declarator", R::Value, Some(13)),
    /* 15 */ at(O::Call, "make(inner(2))", 0, "method_invocation", None, "method_reference", R::Other, Some(14)),
    /* 16 */ at(O::Name, "make", 0, "identifier", Some("name"), "method_invocation", R::Callee, Some(15)),
    /* 17 */ at(O::Arguments, "(inner(2))", 0, "argument_list", Some("arguments"), "method_invocation", R::Arguments, Some(15)),
    /* 18 */ at(O::Call, "inner(2)", 0, "method_invocation", None, "argument_list", R::Argument, Some(17)),
    /* 19 */ at(O::Name, "inner", 0, "identifier", Some("name"), "method_invocation", R::Callee, Some(18)),
    /* 20 */ at(O::Arguments, "(2)", 0, "argument_list", Some("arguments"), "method_invocation", R::Arguments, Some(18)),
    /* 21 */ at(O::Literal, "(«2»)", 0, "decimal_integer_literal", None, "argument_list", R::Argument, Some(20)),
    /* 22 */ at(O::Name, "getAsInt", 0, "identifier", None, "method_reference", R::Property, Some(14)),
    /* 23 */ at(O::Return, "return fns[0].applyAsInt(inner(1));", 0, "return_statement", None, "block", R::Other, Some(5)),
    /* 24 */ at(O::Call, "fns[0].applyAsInt(inner(1))", 0, "method_invocation", None, "return_statement", R::Value, Some(23)),
    /* 25 */ gap(O::Unsupported, "fns[0]", 0, "array_access", Some("object"), "method_invocation", R::Receiver, Some(24)),
    /* 26 */ at(O::Name, "applyAsInt", 0, "identifier", Some("name"), "method_invocation", R::Callee, Some(24)),
    /* 27 */ at(O::Arguments, "(inner(1))", 0, "argument_list", Some("arguments"), "method_invocation", R::Arguments, Some(24)),
    /* 28 */ at(O::Call, "inner(1)", 0, "method_invocation", None, "argument_list", R::Argument, Some(27)),
    /* 29 */ at(O::Name, "inner", 1, "identifier", Some("name"), "method_invocation", R::Callee, Some(28)),
    /* 30 */ at(O::Arguments, "(1)", 0, "argument_list", Some("arguments"), "method_invocation", R::Arguments, Some(28)),
    /* 31 */ at(O::Literal, "(«1»)", 0, "decimal_integer_literal", None, "argument_list", R::Argument, Some(30)),
];

#[rustfmt::skip]
const PICK_SITES: &[Site] = &[
    site("pick", "mark", 0, ("mark", 0), ("mark(é)", 0)),
    site("pick", "make", 0, ("make", 0), ("make(inner(2))", 0)),
    site("pick", "inner", 0, ("inner", 0), ("inner(2)", 0)),
    // A static method name on a dynamic receiver: no qualifier.
    site("pick", "applyAsInt", 0, ("applyAsInt", 0), ("fns[0].applyAsInt(inner(1))", 0)),
    site("pick", "inner", 1, ("inner", 1), ("inner(1)", 0)),
];

#[rustfmt::skip]
const EDGES: &[Edge] = &[
    edge("method_declaration", &["name"], R::Name),
    edge("method_declaration", &["body"], R::Body),
    edge("formal_parameters", &["#*:formal_parameter", "name"], R::Parameter),
    edge("variable_declarator", &["name"], R::Target),
    edge("variable_declarator", &["value"], R::Value),
    edge("assignment_expression", &["left"], R::Target),
    edge("assignment_expression", &["right"], R::Value),
    edge("field_access", &["object"], R::Receiver),
    edge("field_access", &["field"], R::Property),
    edge("method_invocation", &["object"], R::Receiver),
    edge("method_invocation", &["name"], R::Callee),
    edge("method_invocation", &["arguments"], R::Arguments),
    edge("argument_list", &["#*"], R::Argument),
    edge("if_statement", &["condition"], R::Test),
    edge("if_statement", &["consequence"], R::Then),
    edge("if_statement", &["alternative"], R::Else),
    edge("for_statement", &["init:local_variable_declaration", "declarator"], R::Initializer),
    edge("for_statement", &["condition"], R::Test),
    edge("for_statement", &["update"], R::Increment),
    edge("for_statement", &["body"], R::Body),
    edge("return_statement", &["#0"], R::Value),
    edge("lambda_expression", &["body"], R::Body),
    edge("try_statement", &["body"], R::Body),
    edge("finally_clause", &["#0:block"], R::Body),
    // The grammar has no fields here; the name follows `::`.
    edge("method_reference", &["#1:identifier"], R::Property),
];

pub static PROFILE: Profile = Profile {
    extension: "java",
    id: "java",
    version: "0.23.5",
    language: || tree_sitter_java::LANGUAGE.into(),
    records: &[
        Case {
            id: "java-run",
            path: "svc/Demo.java",
            source: RUN,
            ops: RUN_OPS,
            defs: RUN_DEFS,
            sites: RUN_SITES,
            pins: &[],
        },
        Case {
            id: "java-pick",
            path: "svc/Dyn.java",
            source: PICK,
            ops: PICK_OPS,
            defs: &[Def {
                symbol: "pick",
                disambiguator: 0,
                at: ("pick", 0),
                span: ("int pick(…\n    }", 0),
            }],
            sites: PICK_SITES,
            // Two-byte é and two-byte ü precede the call on this line.
            pins: &[
                Pin {
                    text: "mark(é)",
                    nth: 0,
                    line: 3,
                    column: 27,
                },
                Pin {
                    text: "(«é»)",
                    nth: 0,
                    line: 3,
                    column: 32,
                },
            ],
        },
    ],
    malformed: Neighbor {
        path: "svc/Bad.java",
        source: "class Bad {\n    void broken(int x {\n        mark(x);\n    }\n}\n",
    },
    missing_after: ("int x", 0),
    sibling: Neighbor {
        path: "lib/Other.java",
        source: "class Other {\n    void other() {\n        mark(2);\n    }\n}\n",
    },
    shared: "mark",
    edges: EDGES,
    receivers: &[("field_access", "object"), ("method_invocation", "object")],
};
