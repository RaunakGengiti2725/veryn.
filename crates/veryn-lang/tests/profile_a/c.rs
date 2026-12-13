//! C: call_expression with `function` and `arguments` fields, member access
//! through field_expression `argument` and `field` for both `.` and `->`,
//! declarators that nest the declared name, and callees with no name. C
//! has no nested callable. An identifier callee written in macro style is a
//! syntactic observation only: the index cannot tell a macro from a
//! function, so such a site is never a resolved invocation. Preprocessor
//! regions and macro definitions are pinned locally in the wave 2 tests,
//! never in these clean records.
use crate::{
    Case, Def, Edge, Neighbor, Occ, Op as O, Pin, Profile, Role as R, Site, at, edge, gap, site,
};

const RUN: &str = "// fake(1) is a comment lookalike
int run(const char *path, int n) {
    int total = 0;
    cfg.limit = n;
    const char *note = \"add(9)\";
    if (path == 0) {
        return 0;
    } else {
        total = add(total, strlen(path));
    }
    for (int i = 0; i < n; i++) {
        total = add(total, inc(i));
    }
    LOG_INFO(note);
    ops->apply(total);
    out.write(note);
    (*fp)(total);
    return total;
}
";

#[rustfmt::skip]
const RUN_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, RUN, 0, "translation_unit", None, "", R::Other, None),
    /* 1 */ at(O::Function, "int run(…\n}", 0, "function_definition", None, "translation_unit", R::Other, Some(0)),
    /* 2 */ at(O::Name, "int «run»(", 0, "identifier", Some("declarator"), "function_declarator", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(const char *path, int n)", 0, "parameter_list", Some("parameters"), "function_declarator", R::Other, Some(1)),
    /* 4 */ at(O::Name, "int «n»)", 0, "identifier", Some("declarator"), "parameter_declaration", R::Parameter, Some(3)),
    /* 5 */ at(O::Block, "{\n    int total…\n}", 0, "compound_statement", Some("body"), "function_definition", R::Body, Some(1)),
    /* 6 */ at(O::Assign, "int total = 0;", 0, "declaration", None, "compound_statement", R::Other, Some(5)),
    /* 7 */ at(O::Name, "int «total» = 0", 0, "identifier", Some("declarator"), "init_declarator", R::Target, Some(6)),
    /* 8 */ at(O::Literal, "total = «0»", 0, "number_literal", Some("value"), "init_declarator", R::Value, Some(6)),
    /* 9 */ at(O::Assign, "cfg.limit = n", 0, "assignment_expression", None, "expression_statement", R::Other, Some(5)),
    /* 10 */ at(O::Member, "cfg.limit", 0, "field_expression", Some("left"), "assignment_expression", R::Target, Some(9)),
    /* 11 */ at(O::Name, "«cfg».limit", 0, "identifier", Some("argument"), "field_expression", R::Receiver, Some(10)),
    /* 12 */ at(O::Name, "cfg.«limit»", 0, "field_identifier", Some("field"), "field_expression", R::Property, Some(10)),
    /* 13 */ at(O::Name, "limit = «n»", 0, "identifier", Some("right"), "assignment_expression", R::Value, Some(9)),
    /* 14 */ at(O::Assign, "const char *note = \"add(9)\";", 0, "declaration", None, "compound_statement", R::Other, Some(5)),
    /* 15 */ at(O::Name, "*«note» =", 0, "identifier", Some("declarator"), "pointer_declarator", R::Target, Some(14)),
    /* 16 */ at(O::Literal, "\"add(9)\"", 0, "string_literal", Some("value"), "init_declarator", R::Value, Some(14)),
    /* 17 */ at(O::Conditional, "if (path == 0) {…total, strlen(path));\n    }", 0, "if_statement", None, "compound_statement", R::Other, Some(5)),
    /* 18 */ gap(O::Unsupported, "path == 0", 0, "binary_expression", None, "parenthesized_expression", R::Test, Some(17)),
    /* 19 */ at(O::Block, "{\n        return 0;\n    }", 0, "compound_statement", Some("consequence"), "if_statement", R::Then, Some(17)),
    /* 20 */ at(O::Return, "return 0;", 0, "return_statement", None, "compound_statement", R::Other, Some(19)),
    /* 21 */ at(O::Literal, "return «0»", 0, "number_literal", None, "return_statement", R::Value, Some(20)),
    /* 22 */ at(O::Block, "{\n        total = add(total, strlen(path));\n    }", 0, "compound_statement", None, "else_clause", R::Else, Some(17)),
    /* 23 */ at(O::Assign, "total = add(total, strlen(path))", 0, "assignment_expression", None, "expression_statement", R::Other, Some(22)),
    /* 24 */ at(O::Name, "«total» = add(total, strlen", 0, "identifier", Some("left"), "assignment_expression", R::Target, Some(23)),
    /* 25 */ at(O::Call, "add(total, strlen(path))", 0, "call_expression", Some("right"), "assignment_expression", R::Value, Some(23)),
    /* 26 */ at(O::Name, "«add»(total, strlen", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(25)),
    /* 27 */ at(O::Arguments, "(total, strlen(path))", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(25)),
    /* 28 */ at(O::Name, "add(«total», strlen", 0, "identifier", None, "argument_list", R::Argument, Some(27)),
    /* 29 */ at(O::Call, "strlen(path)", 0, "call_expression", None, "argument_list", R::Argument, Some(27)),
    /* 30 */ at(O::Name, "«strlen»(", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(29)),
    /* 31 */ at(O::Arguments, "strlen«(path)»", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(29)),
    /* 32 */ at(O::Name, "strlen(«path»)", 0, "identifier", None, "argument_list", R::Argument, Some(31)),
    /* 33 */ at(O::Loop, "for (int i = 0; i < n; i++) {…\n    }", 0, "for_statement", None, "compound_statement", R::Other, Some(5)),
    /* 34 */ at(O::Assign, "int i = 0;", 0, "declaration", Some("initializer"), "for_statement", R::Initializer, Some(33)),
    /* 35 */ at(O::Name, "int «i» = 0", 0, "identifier", Some("declarator"), "init_declarator", R::Target, Some(34)),
    /* 36 */ at(O::Literal, "i = «0»", 0, "number_literal", Some("value"), "init_declarator", R::Value, Some(34)),
    /* 37 */ gap(O::Unsupported, "i < n", 0, "binary_expression", Some("condition"), "for_statement", R::Test, Some(33)),
    /* 38 */ at(O::Assign, "i++", 0, "update_expression", Some("update"), "for_statement", R::Increment, Some(33)),
    /* 39 */ at(O::Block, "{\n        total = add(total, inc(i));\n    }", 0, "compound_statement", Some("body"), "for_statement", R::Body, Some(33)),
    /* 40 */ at(O::Assign, "total = add(total, inc(i))", 0, "assignment_expression", None, "expression_statement", R::Other, Some(39)),
    /* 41 */ at(O::Name, "«total» = add(total, inc", 0, "identifier", Some("left"), "assignment_expression", R::Target, Some(40)),
    /* 42 */ at(O::Call, "add(total, inc(i))", 0, "call_expression", Some("right"), "assignment_expression", R::Value, Some(40)),
    /* 43 */ at(O::Name, "«add»(total, inc", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(42)),
    /* 44 */ at(O::Arguments, "(total, inc(i))", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(42)),
    /* 45 */ at(O::Name, "add(«total», inc", 0, "identifier", None, "argument_list", R::Argument, Some(44)),
    /* 46 */ at(O::Call, "inc(i)", 0, "call_expression", None, "argument_list", R::Argument, Some(44)),
    /* 47 */ at(O::Name, "«inc»(i)", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(46)),
    /* 48 */ at(O::Arguments, "inc«(i)»", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(46)),
    /* 49 */ at(O::Name, "inc(«i»)", 0, "identifier", None, "argument_list", R::Argument, Some(48)),
    // Macro style: the parser sees an ordinary call. Syntactic observation
    // only, never a resolved invocation.
    /* 50 */ at(O::Call, "LOG_INFO(note)", 0, "call_expression", None, "expression_statement", R::Other, Some(5)),
    /* 51 */ at(O::Name, "«LOG_INFO»(", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(50)),
    /* 52 */ at(O::Arguments, "LOG_INFO«(note)»", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(50)),
    /* 53 */ at(O::Name, "LOG_INFO(«note»)", 0, "identifier", None, "argument_list", R::Argument, Some(52)),
    /* 54 */ at(O::Call, "ops->apply(total)", 0, "call_expression", None, "expression_statement", R::Other, Some(5)),
    /* 55 */ at(O::Member, "ops->apply", 0, "field_expression", Some("function"), "call_expression", R::Callee, Some(54)),
    /* 56 */ at(O::Name, "«ops»->apply", 0, "identifier", Some("argument"), "field_expression", R::Receiver, Some(55)),
    /* 57 */ at(O::Name, "ops->«apply»", 0, "field_identifier", Some("field"), "field_expression", R::Property, Some(55)),
    /* 58 */ at(O::Arguments, "apply«(total)»", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(54)),
    /* 59 */ at(O::Name, "apply(«total»)", 0, "identifier", None, "argument_list", R::Argument, Some(58)),
    /* 60 */ at(O::Call, "out.write(note)", 0, "call_expression", None, "expression_statement", R::Other, Some(5)),
    /* 61 */ at(O::Member, "out.write", 0, "field_expression", Some("function"), "call_expression", R::Callee, Some(60)),
    /* 62 */ at(O::Name, "«out».write", 0, "identifier", Some("argument"), "field_expression", R::Receiver, Some(61)),
    /* 63 */ at(O::Name, "out.«write»", 0, "field_identifier", Some("field"), "field_expression", R::Property, Some(61)),
    /* 64 */ at(O::Arguments, "write«(note)»", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(60)),
    /* 65 */ at(O::Name, "write(«note»)", 0, "identifier", None, "argument_list", R::Argument, Some(64)),
    // A call through a function pointer: dynamic.
    /* 66 */ at(O::Call, "(*fp)(total)", 0, "call_expression", None, "expression_statement", R::Other, Some(5)),
    /* 67 */ gap(O::Unsupported, "(*fp)", 0, "parenthesized_expression", Some("function"), "call_expression", R::Callee, Some(66)),
    /* 68 */ at(O::Arguments, "fp)«(total)»", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(66)),
    /* 69 */ at(O::Name, "fp)(«total»)", 0, "identifier", None, "argument_list", R::Argument, Some(68)),
    /* 70 */ at(O::Return, "return total;", 0, "return_statement", None, "compound_statement", R::Other, Some(5)),
    /* 71 */ at(O::Name, "return «total»", 0, "identifier", None, "return_statement", R::Value, Some(70)),
];

#[rustfmt::skip]
const RUN_SITES: &[Site] = &[
    site("run", "add", 0, ("«add»(total, strlen", 0), ("add(total, strlen(path))", 0)),
    site("run", "strlen", 0, ("«strlen»(", 0), ("strlen(path)", 0)),
    site("run", "add", 1, ("«add»(total, inc", 0), ("add(total, inc(i))", 0)),
    site("run", "inc", 0, ("«inc»(i)", 0), ("inc(i)", 0)),
    // A macro and a function are indistinguishable without the
    // preprocessor; the name is syntax only.
    Site { gap: true, ..site("run", "LOG_INFO", 0, ("«LOG_INFO»(", 0), ("LOG_INFO(note)", 0)) },
    // A C member call always goes through a function pointer field; the
    // name is the field, not a resolved function.
    Site { qualifier: Some("ops"), gap: true, ..site("run", "apply", 0, ("ops->«apply»", 0), ("ops->apply(total)", 0)) },
    Site { qualifier: Some("out"), gap: true, ..site("run", "write", 0, ("out.«write»", 0), ("out.write(note)", 0)) },
    Site { hint: "<dynamic>", name: None, ..site("run", "", 0, ("(*fp)", 0), ("(*fp)(total)", 0)) },
];

const PICK: &str = "int pick(int k) {
    const char *e = \"ü\"; mark(e);
    int g = make(inner(2));
    return fns[k](inner(1));
}
";

#[rustfmt::skip]
pub(super) const PICK_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, PICK, 0, "translation_unit", None, "", R::Other, None),
    /* 1 */ at(O::Function, "int pick(…\n}", 0, "function_definition", None, "translation_unit", R::Other, Some(0)),
    /* 2 */ at(O::Name, "int «pick»(", 0, "identifier", Some("declarator"), "function_declarator", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(int k)", 0, "parameter_list", Some("parameters"), "function_declarator", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(int «k»)", 0, "identifier", Some("declarator"), "parameter_declaration", R::Parameter, Some(3)),
    /* 5 */ at(O::Block, "{\n    const…\n}", 0, "compound_statement", Some("body"), "function_definition", R::Body, Some(1)),
    /* 6 */ at(O::Assign, "const char *e = \"ü\";", 0, "declaration", None, "compound_statement", R::Other, Some(5)),
    /* 7 */ at(O::Name, "*«e» =", 0, "identifier", Some("declarator"), "pointer_declarator", R::Target, Some(6)),
    /* 8 */ at(O::Literal, "\"ü\"", 0, "string_literal", Some("value"), "init_declarator", R::Value, Some(6)),
    /* 9 */ at(O::Call, "mark(e)", 0, "call_expression", None, "expression_statement", R::Other, Some(5)),
    /* 10 */ at(O::Name, "«mark»(e)", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(9)),
    /* 11 */ at(O::Arguments, "mark«(e)»", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(9)),
    /* 12 */ at(O::Name, "mark(«e»)", 0, "identifier", None, "argument_list", R::Argument, Some(11)),
    /* 13 */ at(O::Assign, "int g = make(inner(2));", 0, "declaration", None, "compound_statement", R::Other, Some(5)),
    /* 14 */ at(O::Name, "int «g» =", 0, "identifier", Some("declarator"), "init_declarator", R::Target, Some(13)),
    /* 15 */ at(O::Call, "make(inner(2))", 0, "call_expression", Some("value"), "init_declarator", R::Value, Some(13)),
    /* 16 */ at(O::Name, "«make»(", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(15)),
    /* 17 */ at(O::Arguments, "make«(inner(2))»", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(15)),
    /* 18 */ at(O::Call, "inner(2)", 0, "call_expression", None, "argument_list", R::Argument, Some(17)),
    /* 19 */ at(O::Name, "«inner»(2)", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(18)),
    /* 20 */ at(O::Arguments, "inner«(2)»", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(18)),
    /* 21 */ at(O::Literal, "inner(«2»)", 0, "number_literal", None, "argument_list", R::Argument, Some(20)),
    /* 22 */ at(O::Return, "return fns[k](inner(1));", 0, "return_statement", None, "compound_statement", R::Other, Some(5)),
    /* 23 */ at(O::Call, "fns[k](inner(1))", 0, "call_expression", None, "return_statement", R::Value, Some(22)),
    /* 24 */ gap(O::Unsupported, "fns[k]", 0, "subscript_expression", Some("function"), "call_expression", R::Callee, Some(23)),
    /* 25 */ at(O::Arguments, "]«(inner(1))»", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(23)),
    /* 26 */ at(O::Call, "inner(1)", 0, "call_expression", None, "argument_list", R::Argument, Some(25)),
    /* 27 */ at(O::Name, "«inner»(1)", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(26)),
    /* 28 */ at(O::Arguments, "inner«(1)»", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(26)),
    /* 29 */ at(O::Literal, "inner(«1»)", 0, "number_literal", None, "argument_list", R::Argument, Some(28)),
];

#[rustfmt::skip]
pub(super) const PICK_SITES: &[Site] = &[
    site("pick", "mark", 0, ("«mark»(e)", 0), ("mark(e)", 0)),
    site("pick", "make", 0, ("«make»(", 0), ("make(inner(2))", 0)),
    site("pick", "inner", 0, ("«inner»(2)", 0), ("inner(2)", 0)),
    // A subscripted callee has no name; the site starts at the callee.
    Site { hint: "<dynamic>", name: None, ..site("pick", "", 0, ("fns[k]", 0), ("fns[k](inner(1))", 0)) },
    site("pick", "inner", 1, ("«inner»(1)", 0), ("inner(1)", 0)),
];

pub(super) const PICK_DEFS: &[Def] = &[Def {
    symbol: "pick",
    disambiguator: 0,
    at: ("int «pick»(", 0),
    span: ("int pick(…\n}", 0),
}];

// The two-byte ü precedes the call on this line.
pub(super) const PICK_PINS: &[Pin] = &[
    Pin {
        text: "mark(e)",
        nth: 0,
        line: 2,
        column: 27,
    },
    Pin {
        text: "mark(«e»)",
        nth: 0,
        line: 2,
        column: 32,
    },
];

pub(super) const PICK_SOURCE: &str = PICK;

#[rustfmt::skip]
const EDGES: &[Edge] = &[
    // The declared name is nested in the function declarator.
    edge("function_definition", &["declarator:function_declarator", "declarator:identifier"], R::Name),
    edge("function_definition", &["body"], R::Body),
    edge("parameter_list", &["#*:parameter_declaration", "declarator:identifier"], R::Parameter),
    edge("declaration", &["declarator:init_declarator", "declarator:identifier"], R::Target),
    edge("declaration", &["declarator:init_declarator", "declarator:pointer_declarator", "declarator:identifier"], R::Target),
    edge("declaration", &["declarator:init_declarator", "value"], R::Value),
    edge("assignment_expression", &["left"], R::Target),
    edge("assignment_expression", &["right"], R::Value),
    edge("field_expression", &["argument"], R::Receiver),
    edge("field_expression", &["field"], R::Property),
    edge("call_expression", &["function"], R::Callee),
    edge("call_expression", &["arguments"], R::Arguments),
    edge("argument_list", &["#*"], R::Argument),
    edge("if_statement", &["condition:parenthesized_expression", "#0"], R::Test),
    edge("if_statement", &["consequence"], R::Then),
    edge("if_statement", &["alternative:else_clause", "#0:compound_statement"], R::Else),
    edge("for_statement", &["initializer"], R::Initializer),
    edge("for_statement", &["condition"], R::Test),
    edge("for_statement", &["update"], R::Increment),
    edge("for_statement", &["body"], R::Body),
    edge("return_statement", &["#0"], R::Value),
];

pub(super) static PROFILE: Profile = Profile {
    extension: "c",
    id: "c",
    version: "0.24.2",
    language: || tree_sitter_c::LANGUAGE.into(),
    records: &[
        Case {
            id: "c-run",
            path: "src/demo.c",
            source: RUN,
            ops: RUN_OPS,
            defs: &[Def {
                symbol: "run",
                disambiguator: 0,
                at: ("int «run»(", 0),
                span: ("int run(…\n}", 0),
            }],
            sites: RUN_SITES,
            pins: &[],
        },
        // A `.h` header routes to the C grammar.
        Case {
            id: "c-pick",
            path: "src/dyn.h",
            source: PICK,
            ops: PICK_OPS,
            defs: PICK_DEFS,
            sites: PICK_SITES,
            pins: PICK_PINS,
        },
    ],
    malformed: Neighbor {
        path: "src/bad.c",
        source: "int broken(int x {\n    mark(x);\n}\n",
    },
    missing_after: ("int x", 0),
    sibling: Neighbor {
        path: "lib/other.c",
        source: "void other(void) {\n    mark(2);\n}\n",
    },
    shared: "mark",
    edges: EDGES,
    receivers: &[("field_expression", "argument")],
};
