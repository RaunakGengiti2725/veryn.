//! C++: the C call and declarator shapes plus member calls through `.` and
//! `->`, a namespace-qualified callee, a template callee, a lambda and an
//! operator expression. An overloaded operator is a call the syntax cannot
//! see, so every operator expression is an explicit gap. A template callee
//! is selected like a member: its `name` field is the terminal and the
//! template arguments are not an operand.
use crate::{
    Case, Def, Edge, Neighbor, Occ, Op as O, Profile, Role as R, Site, at, edge, gap, site,
};

const RUN: &str = "// fake(1) is a comment lookalike
int run(Svc& svc, Svc* ptr, int n) {
    int total = 0;
    cfg.limit = n;
    const char *note = \"add(9)\";
    if (n == 0) {
        return 0;
    } else {
        total = add(total, svc.size());
    }
    for (int i = 0; i < n; i++) {
        total = add(total, inc(i));
    }
    ptr->info(note);
    total = ns::scale(total);
    total = cast<int>(total);
    auto f = [&](int x) { return add(x, total); };
    auto r = svc + total;
    return total;
}
";

#[rustfmt::skip]
const RUN_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, RUN, 0, "translation_unit", None, "", R::Other, None),
    /* 1 */ at(O::Function, "int run(…\n}", 0, "function_definition", None, "translation_unit", R::Other, Some(0)),
    /* 2 */ at(O::Name, "int «run»(", 0, "identifier", Some("declarator"), "function_declarator", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(Svc& svc, Svc* ptr, int n)", 0, "parameter_list", Some("parameters"), "function_declarator", R::Other, Some(1)),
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
    /* 17 */ at(O::Conditional, "if (n == 0) {…total, svc.size());\n    }", 0, "if_statement", None, "compound_statement", R::Other, Some(5)),
    /* 18 */ gap(O::Unsupported, "n == 0", 0, "binary_expression", Some("value"), "condition_clause", R::Test, Some(17)),
    /* 19 */ at(O::Block, "{\n        return 0;\n    }", 0, "compound_statement", Some("consequence"), "if_statement", R::Then, Some(17)),
    /* 20 */ at(O::Return, "return 0;", 0, "return_statement", None, "compound_statement", R::Other, Some(19)),
    /* 21 */ at(O::Literal, "return «0»", 0, "number_literal", None, "return_statement", R::Value, Some(20)),
    /* 22 */ at(O::Block, "{\n        total = add(total, svc.size());\n    }", 0, "compound_statement", None, "else_clause", R::Else, Some(17)),
    /* 23 */ at(O::Assign, "total = add(total, svc.size())", 0, "assignment_expression", None, "expression_statement", R::Other, Some(22)),
    /* 24 */ at(O::Name, "«total» = add(total, svc", 0, "identifier", Some("left"), "assignment_expression", R::Target, Some(23)),
    /* 25 */ at(O::Call, "add(total, svc.size())", 0, "call_expression", Some("right"), "assignment_expression", R::Value, Some(23)),
    /* 26 */ at(O::Name, "«add»(total, svc", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(25)),
    /* 27 */ at(O::Arguments, "(total, svc.size())", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(25)),
    /* 28 */ at(O::Name, "add(«total», svc", 0, "identifier", None, "argument_list", R::Argument, Some(27)),
    // Member call through `.`.
    /* 29 */ at(O::Call, "svc.size()", 0, "call_expression", None, "argument_list", R::Argument, Some(27)),
    /* 30 */ at(O::Member, "svc.size", 0, "field_expression", Some("function"), "call_expression", R::Callee, Some(29)),
    /* 31 */ at(O::Name, "«svc».size", 0, "identifier", Some("argument"), "field_expression", R::Receiver, Some(30)),
    /* 32 */ at(O::Name, "svc.«size»", 0, "field_identifier", Some("field"), "field_expression", R::Property, Some(30)),
    /* 33 */ at(O::Arguments, "size«()»", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(29)),
    /* 34 */ at(O::Loop, "for (int i = 0; i < n; i++) {…\n    }", 0, "for_statement", None, "compound_statement", R::Other, Some(5)),
    /* 35 */ at(O::Assign, "int i = 0;", 0, "declaration", Some("initializer"), "for_statement", R::Initializer, Some(34)),
    /* 36 */ at(O::Name, "int «i» = 0", 0, "identifier", Some("declarator"), "init_declarator", R::Target, Some(35)),
    /* 37 */ at(O::Literal, "i = «0»", 0, "number_literal", Some("value"), "init_declarator", R::Value, Some(35)),
    /* 38 */ gap(O::Unsupported, "i < n", 0, "binary_expression", Some("condition"), "for_statement", R::Test, Some(34)),
    /* 39 */ at(O::Assign, "i++", 0, "update_expression", Some("update"), "for_statement", R::Increment, Some(34)),
    /* 40 */ at(O::Block, "{\n        total = add(total, inc(i));\n    }", 0, "compound_statement", Some("body"), "for_statement", R::Body, Some(34)),
    /* 41 */ at(O::Assign, "total = add(total, inc(i))", 0, "assignment_expression", None, "expression_statement", R::Other, Some(40)),
    /* 42 */ at(O::Name, "«total» = add(total, inc", 0, "identifier", Some("left"), "assignment_expression", R::Target, Some(41)),
    /* 43 */ at(O::Call, "add(total, inc(i))", 0, "call_expression", Some("right"), "assignment_expression", R::Value, Some(41)),
    /* 44 */ at(O::Name, "«add»(total, inc", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(43)),
    /* 45 */ at(O::Arguments, "(total, inc(i))", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(43)),
    /* 46 */ at(O::Name, "add(«total», inc", 0, "identifier", None, "argument_list", R::Argument, Some(45)),
    /* 47 */ at(O::Call, "inc(i)", 0, "call_expression", None, "argument_list", R::Argument, Some(45)),
    /* 48 */ at(O::Name, "«inc»(i)", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(47)),
    /* 49 */ at(O::Arguments, "inc«(i)»", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(47)),
    /* 50 */ at(O::Name, "inc(«i»)", 0, "identifier", None, "argument_list", R::Argument, Some(49)),
    // Member call through `->`.
    /* 51 */ at(O::Call, "ptr->info(note)", 0, "call_expression", None, "expression_statement", R::Other, Some(5)),
    /* 52 */ at(O::Member, "ptr->info", 0, "field_expression", Some("function"), "call_expression", R::Callee, Some(51)),
    /* 53 */ at(O::Name, "«ptr»->info", 0, "identifier", Some("argument"), "field_expression", R::Receiver, Some(52)),
    /* 54 */ at(O::Name, "ptr->«info»", 0, "field_identifier", Some("field"), "field_expression", R::Property, Some(52)),
    /* 55 */ at(O::Arguments, "info«(note)»", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(51)),
    /* 56 */ at(O::Name, "info(«note»)", 0, "identifier", None, "argument_list", R::Argument, Some(55)),
    // Qualified call: the namespace scope is the qualifier.
    /* 57 */ at(O::Assign, "total = ns::scale(total)", 0, "assignment_expression", None, "expression_statement", R::Other, Some(5)),
    /* 58 */ at(O::Name, "«total» = ns", 0, "identifier", Some("left"), "assignment_expression", R::Target, Some(57)),
    /* 59 */ at(O::Call, "ns::scale(total)", 0, "call_expression", Some("right"), "assignment_expression", R::Value, Some(57)),
    /* 60 */ at(O::Member, "ns::scale", 0, "qualified_identifier", Some("function"), "call_expression", R::Callee, Some(59)),
    /* 61 */ at(O::Name, "«ns»::scale", 0, "namespace_identifier", Some("scope"), "qualified_identifier", R::Receiver, Some(60)),
    /* 62 */ at(O::Name, "ns::«scale»", 0, "identifier", Some("name"), "qualified_identifier", R::Property, Some(60)),
    /* 63 */ at(O::Arguments, "scale«(total)»", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(59)),
    /* 64 */ at(O::Name, "scale(«total»)", 0, "identifier", None, "argument_list", R::Argument, Some(63)),
    // Template call: the name field is the terminal.
    /* 65 */ at(O::Assign, "total = cast<int>(total)", 0, "assignment_expression", None, "expression_statement", R::Other, Some(5)),
    /* 66 */ at(O::Name, "«total» = cast", 0, "identifier", Some("left"), "assignment_expression", R::Target, Some(65)),
    /* 67 */ at(O::Call, "cast<int>(total)", 0, "call_expression", Some("right"), "assignment_expression", R::Value, Some(65)),
    /* 68 */ at(O::Member, "cast<int>", 0, "template_function", Some("function"), "call_expression", R::Callee, Some(67)),
    /* 69 */ at(O::Name, "«cast»<int>", 0, "identifier", Some("name"), "template_function", R::Property, Some(68)),
    /* 70 */ at(O::Arguments, "cast<int>«(total)»", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(67)),
    /* 71 */ at(O::Name, "cast<int>(«total»)", 0, "identifier", None, "argument_list", R::Argument, Some(70)),
    /* 72 */ at(O::Assign, "auto f = [&](int x) { return add(x, total); };", 0, "declaration", None, "compound_statement", R::Other, Some(5)),
    /* 73 */ at(O::Name, "auto «f» =", 0, "identifier", Some("declarator"), "init_declarator", R::Target, Some(72)),
    // Immediate owner of the lambda is the init_declarator value.
    /* 74 */ at(O::Function, "[&](int x) { return add(x, total); }", 0, "lambda_expression", Some("value"), "init_declarator", R::Value, Some(72)),
    /* 75 */ at(O::Parameters, "[&]«(int x)»", 0, "parameter_list", Some("parameters"), "abstract_function_declarator", R::Other, Some(74)),
    /* 76 */ at(O::Name, "(int «x»)", 0, "identifier", Some("declarator"), "parameter_declaration", R::Parameter, Some(75)),
    /* 77 */ at(O::Block, "{ return add(x, total); }", 0, "compound_statement", Some("body"), "lambda_expression", R::Body, Some(74)),
    /* 78 */ at(O::Return, "return add(x, total);", 0, "return_statement", None, "compound_statement", R::Other, Some(77)),
    /* 79 */ at(O::Call, "add(x, total)", 0, "call_expression", None, "return_statement", R::Value, Some(78)),
    /* 80 */ at(O::Name, "«add»(x, total)", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(79)),
    /* 81 */ at(O::Arguments, "add«(x, total)»", 0, "argument_list", Some("arguments"), "call_expression", R::Arguments, Some(79)),
    /* 82 */ at(O::Name, "(«x», total)", 0, "identifier", None, "argument_list", R::Argument, Some(81)),
    /* 83 */ at(O::Name, "(x, «total»)", 0, "identifier", None, "argument_list", R::Argument, Some(81)),
    /* 84 */ at(O::Assign, "auto r = svc + total;", 0, "declaration", None, "compound_statement", R::Other, Some(5)),
    /* 85 */ at(O::Name, "auto «r» =", 0, "identifier", Some("declarator"), "init_declarator", R::Target, Some(84)),
    // An operator expression may call an overloaded operator: the index
    // reports no call for it.
    /* 86 */ gap(O::Unsupported, "svc + total", 0, "binary_expression", Some("value"), "init_declarator", R::Value, Some(84)),
    /* 87 */ at(O::Return, "return total;", 0, "return_statement", None, "compound_statement", R::Other, Some(5)),
    /* 88 */ at(O::Name, "return «total»", 0, "identifier", None, "return_statement", R::Value, Some(87)),
];

#[rustfmt::skip]
const RUN_DEFS: &[Def] = &[
    Def { symbol: "run", disambiguator: 0, at: ("int «run»(", 0), span: ("int run(…\n}", 0) },
    Def { symbol: "run::<anon>", disambiguator: 0, at: ("[&](int x)", 0), span: ("[&](int x) { return add(x, total); }", 0) },
];

#[rustfmt::skip]
const RUN_SITES: &[Site] = &[
    site("run", "add", 0, ("«add»(total, svc", 0), ("add(total, svc.size())", 0)),
    Site { qualifier: Some("svc"), ..site("run", "size", 0, ("svc.«size»", 0), ("svc.size()", 0)) },
    site("run", "add", 1, ("«add»(total, inc", 0), ("add(total, inc(i))", 0)),
    site("run", "inc", 0, ("«inc»(i)", 0), ("inc(i)", 0)),
    Site { qualifier: Some("ptr"), ..site("run", "info", 0, ("ptr->«info»", 0), ("ptr->info(note)", 0)) },
    Site { qualifier: Some("ns"), ..site("run", "scale", 0, ("ns::«scale»", 0), ("ns::scale(total)", 0)) },
    site("run", "cast", 0, ("«cast»<int>", 0), ("cast<int>(total)", 0)),
    site("run::<anon>", "add", 0, ("«add»(x, total)", 0), ("add(x, total)", 0)),
];

#[rustfmt::skip]
const EDGES: &[Edge] = &[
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
    edge("qualified_identifier", &["scope:namespace_identifier"], R::Receiver),
    edge("qualified_identifier", &["name"], R::Property),
    edge("template_function", &["name"], R::Property),
    edge("call_expression", &["function"], R::Callee),
    edge("call_expression", &["arguments"], R::Arguments),
    edge("argument_list", &["#*"], R::Argument),
    edge("if_statement", &["condition:condition_clause", "value"], R::Test),
    edge("if_statement", &["consequence"], R::Then),
    edge("if_statement", &["alternative:else_clause", "#0:compound_statement"], R::Else),
    edge("for_statement", &["initializer"], R::Initializer),
    edge("for_statement", &["condition"], R::Test),
    edge("for_statement", &["update"], R::Increment),
    edge("for_statement", &["body"], R::Body),
    edge("return_statement", &["#0"], R::Value),
    edge("lambda_expression", &["body"], R::Body),
];

pub(super) static PROFILE: Profile = Profile {
    extension: "cpp",
    id: "cpp",
    version: "0.23.4",
    language: || tree_sitter_cpp::LANGUAGE.into(),
    records: &[
        Case {
            id: "cpp-run",
            path: "src/demo.cpp",
            source: RUN,
            ops: RUN_OPS,
            defs: RUN_DEFS,
            sites: RUN_SITES,
            pins: &[],
        },
        // The C pick source is also valid C++ and keeps the same tree shape.
        Case {
            id: "cpp-pick",
            path: "src/dyn.hpp",
            source: super::c::PICK_SOURCE,
            ops: super::c::PICK_OPS,
            defs: super::c::PICK_DEFS,
            sites: super::c::PICK_SITES,
            pins: super::c::PICK_PINS,
        },
    ],
    malformed: Neighbor {
        path: "src/bad.cc",
        source: "int broken(int x {\n    mark(x);\n}\n",
    },
    missing_after: ("int x", 0),
    sibling: Neighbor {
        path: "lib/other.cxx",
        source: "void other() {\n    mark(2);\n}\n",
    },
    shared: "mark",
    edges: EDGES,
    receivers: &[
        ("field_expression", "argument"),
        ("qualified_identifier", "scope"),
    ],
};
