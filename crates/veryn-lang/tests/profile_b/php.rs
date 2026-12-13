//! PHP: variable_name identifiers, wrapped arguments, member calls with the
//! callee in the name field, a namespace-qualified function, an arrow
//! function, include, and variable calls.
use crate::{
    Case, Def, Edge, Neighbor, Observation, Occ, Op as O, Pin, Profile, Role as R, Site, at, edge,
    gap, site,
};

const RUN: &str = "<?php
// fake(1) is a comment lookalike
function run($path, $n) {
    $total = 0;
    $this->cfg->limit = $n;
    $note = \"add(9)\";
    if ($path === null) {
        return 0;
    } else {
        $total = add($total, strlen($path));
    }
    for ($i = 0; $i < $n; $i++) {
        $total = add($total, inc($i));
    }
    \\App\\Util\\audit($note);
    $log->info($note);
    $twice = fn($v) => add($v, $v);
    include 'helpers.php';
    return $total;
}
";

#[rustfmt::skip]
const RUN_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, RUN, 0, "program", None, "", R::Other, None),
    /* 1 */ at(O::Function, "function run(…\n}", 0, "function_definition", None, "program", R::Other, Some(0)),
    /* 2 */ at(O::Name, "run", 0, "name", Some("name"), "function_definition", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "($path, $n)", 0, "formal_parameters", Some("parameters"), "function_definition", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«$path», $n)", 0, "variable_name", Some("name"), "simple_parameter", R::Parameter, Some(3)),
    /* 5 */ at(O::Name, "($path, «$n»)", 0, "variable_name", Some("name"), "simple_parameter", R::Parameter, Some(3)),
    /* 6 */ at(O::Block, "{\n    $total…\n}", 0, "compound_statement", Some("body"), "function_definition", R::Body, Some(1)),
    /* 7 */ at(O::Assign, "$total = 0", 0, "assignment_expression", None, "expression_statement", R::Other, Some(6)),
    /* 8 */ at(O::Name, "«$total» = 0", 0, "variable_name", Some("left"), "assignment_expression", R::Target, Some(7)),
    /* 9 */ at(O::Literal, "$total = «0»", 0, "integer", Some("right"), "assignment_expression", R::Value, Some(7)),
    /* 10 */ at(O::Assign, "$this->cfg->limit = $n", 0, "assignment_expression", None, "expression_statement", R::Other, Some(6)),
    /* 11 */ at(O::Member, "$this->cfg->limit", 0, "member_access_expression", Some("left"), "assignment_expression", R::Target, Some(10)),
    /* 12 */ at(O::Member, "$this->cfg", 0, "member_access_expression", Some("object"), "member_access_expression", R::Receiver, Some(11)),
    /* 13 */ at(O::Name, "$this", 0, "variable_name", Some("object"), "member_access_expression", R::Receiver, Some(12)),
    /* 14 */ at(O::Name, "$this->«cfg»", 0, "name", Some("name"), "member_access_expression", R::Property, Some(12)),
    /* 15 */ at(O::Name, "cfg->«limit»", 0, "name", Some("name"), "member_access_expression", R::Property, Some(11)),
    /* 16 */ at(O::Name, "limit = «$n»", 0, "variable_name", Some("right"), "assignment_expression", R::Value, Some(10)),
    /* 17 */ at(O::Assign, "$note = \"add(9)\"", 0, "assignment_expression", None, "expression_statement", R::Other, Some(6)),
    /* 18 */ at(O::Name, "«$note» = ", 0, "variable_name", Some("left"), "assignment_expression", R::Target, Some(17)),
    /* 19 */ at(O::Literal, "\"add(9)\"", 0, "encapsed_string", Some("right"), "assignment_expression", R::Value, Some(17)),
    /* 20 */ at(O::Conditional, "if ($path === null) {…($path));\n    }", 0, "if_statement", None, "compound_statement", R::Other, Some(6)),
    /* 21 */ gap(O::Unsupported, "($path === null)", 0, "parenthesized_expression", Some("condition"), "if_statement", R::Test, Some(20)),
    /* 22 */ at(O::Block, "{\n        return 0;\n    }", 0, "compound_statement", Some("body"), "if_statement", R::Then, Some(20)),
    /* 23 */ at(O::Return, "return 0;", 0, "return_statement", None, "compound_statement", R::Other, Some(22)),
    /* 24 */ at(O::Literal, "return «0»;", 0, "integer", None, "return_statement", R::Value, Some(23)),
    /* 25 */ at(O::Block, "{\n        $total = add($total, strlen($path));\n    }", 0, "compound_statement", Some("body"), "else_clause", R::Else, Some(20)),
    /* 26 */ at(O::Assign, "$total = add($total, strlen($path))", 0, "assignment_expression", None, "expression_statement", R::Other, Some(25)),
    /* 27 */ at(O::Name, "«$total» = add($total, strlen", 0, "variable_name", Some("left"), "assignment_expression", R::Target, Some(26)),
    /* 28 */ at(O::Call, "add($total, strlen($path))", 0, "function_call_expression", Some("right"), "assignment_expression", R::Value, Some(26)),
    /* 29 */ at(O::Name, "add", 1, "name", Some("function"), "function_call_expression", R::Callee, Some(28)),
    /* 30 */ at(O::Arguments, "($total, strlen($path))", 0, "arguments", Some("arguments"), "function_call_expression", R::Arguments, Some(28)),
    /* 31 */ at(O::Name, "add(«$total», strlen", 0, "variable_name", None, "argument", R::Argument, Some(30)),
    /* 32 */ at(O::Call, "strlen($path)", 0, "function_call_expression", None, "argument", R::Argument, Some(30)),
    /* 33 */ at(O::Name, "strlen", 0, "name", Some("function"), "function_call_expression", R::Callee, Some(32)),
    /* 34 */ at(O::Arguments, "strlen«($path)»", 0, "arguments", Some("arguments"), "function_call_expression", R::Arguments, Some(32)),
    /* 35 */ at(O::Name, "strlen(«$path»)", 0, "variable_name", None, "argument", R::Argument, Some(34)),
    /* 36 */ at(O::Loop, "for ($i = 0; $i < $n; $i++) {…\n    }", 0, "for_statement", None, "compound_statement", R::Other, Some(6)),
    /* 37 */ at(O::Assign, "$i = 0", 0, "assignment_expression", Some("initialize"), "for_statement", R::Initializer, Some(36)),
    /* 38 */ at(O::Name, "«$i» = 0", 0, "variable_name", Some("left"), "assignment_expression", R::Target, Some(37)),
    /* 39 */ at(O::Literal, "$i = «0»", 0, "integer", Some("right"), "assignment_expression", R::Value, Some(37)),
    /* 40 */ gap(O::Unsupported, "$i < $n", 0, "binary_expression", Some("condition"), "for_statement", R::Test, Some(36)),
    /* 41 */ gap(O::Unsupported, "$i++", 0, "update_expression", Some("update"), "for_statement", R::Increment, Some(36)),
    /* 42 */ at(O::Block, "{\n        $total = add($total, inc($i));\n    }", 0, "compound_statement", Some("body"), "for_statement", R::Body, Some(36)),
    /* 43 */ at(O::Assign, "$total = add($total, inc($i))", 0, "assignment_expression", None, "expression_statement", R::Other, Some(42)),
    /* 44 */ at(O::Name, "«$total» = add($total, inc", 0, "variable_name", Some("left"), "assignment_expression", R::Target, Some(43)),
    /* 45 */ at(O::Call, "add($total, inc($i))", 0, "function_call_expression", Some("right"), "assignment_expression", R::Value, Some(43)),
    /* 46 */ at(O::Name, "add", 2, "name", Some("function"), "function_call_expression", R::Callee, Some(45)),
    /* 47 */ at(O::Arguments, "($total, inc($i))", 0, "arguments", Some("arguments"), "function_call_expression", R::Arguments, Some(45)),
    /* 48 */ at(O::Name, "add(«$total», inc", 0, "variable_name", None, "argument", R::Argument, Some(47)),
    /* 49 */ at(O::Call, "inc($i)", 0, "function_call_expression", None, "argument", R::Argument, Some(47)),
    /* 50 */ at(O::Name, "inc", 0, "name", Some("function"), "function_call_expression", R::Callee, Some(49)),
    /* 51 */ at(O::Arguments, "inc«($i)»", 0, "arguments", Some("arguments"), "function_call_expression", R::Arguments, Some(49)),
    /* 52 */ at(O::Name, "inc(«$i»)", 0, "variable_name", None, "argument", R::Argument, Some(51)),
    // A namespace-qualified function: the prefix is a static receiver.
    /* 53 */ at(O::Call, "\\App\\Util\\audit($note)", 0, "function_call_expression", None, "expression_statement", R::Other, Some(6)),
    /* 54 */ at(O::Member, "\\App\\Util\\audit", 0, "qualified_name", Some("function"), "function_call_expression", R::Callee, Some(53)),
    /* 55 */ at(O::Name, "App\\Util", 0, "namespace_name", Some("prefix"), "qualified_name", R::Receiver, Some(54)),
    /* 56 */ at(O::Name, "audit", 0, "name", None, "qualified_name", R::Property, Some(54)),
    /* 57 */ at(O::Arguments, "audit«($note)»", 0, "arguments", Some("arguments"), "function_call_expression", R::Arguments, Some(53)),
    /* 58 */ at(O::Name, "audit(«$note»)", 0, "variable_name", None, "argument", R::Argument, Some(57)),
    /* 59 */ at(O::Call, "$log->info($note)", 0, "member_call_expression", None, "expression_statement", R::Other, Some(6)),
    /* 60 */ at(O::Name, "$log", 0, "variable_name", Some("object"), "member_call_expression", R::Receiver, Some(59)),
    /* 61 */ at(O::Name, "info", 0, "name", Some("name"), "member_call_expression", R::Callee, Some(59)),
    /* 62 */ at(O::Arguments, "info«($note)»", 0, "arguments", Some("arguments"), "member_call_expression", R::Arguments, Some(59)),
    /* 63 */ at(O::Name, "info(«$note»)", 0, "variable_name", None, "argument", R::Argument, Some(62)),
    /* 64 */ at(O::Assign, "$twice = fn($v) => add($v, $v)", 0, "assignment_expression", None, "expression_statement", R::Other, Some(6)),
    /* 65 */ at(O::Name, "«$twice» =", 0, "variable_name", Some("left"), "assignment_expression", R::Target, Some(64)),
    /* 66 */ at(O::Function, "fn($v) => add($v, $v)", 0, "arrow_function", Some("right"), "assignment_expression", R::Value, Some(64)),
    /* 67 */ at(O::Parameters, "fn«($v)»", 0, "formal_parameters", Some("parameters"), "arrow_function", R::Other, Some(66)),
    /* 68 */ at(O::Name, "fn(«$v»)", 0, "variable_name", Some("name"), "simple_parameter", R::Parameter, Some(67)),
    /* 69 */ at(O::Call, "add($v, $v)", 0, "function_call_expression", Some("body"), "arrow_function", R::Body, Some(66)),
    /* 70 */ at(O::Name, "add", 3, "name", Some("function"), "function_call_expression", R::Callee, Some(69)),
    /* 71 */ at(O::Arguments, "($v, $v)", 0, "arguments", Some("arguments"), "function_call_expression", R::Arguments, Some(69)),
    /* 72 */ at(O::Name, "(«$v», $v)", 0, "variable_name", None, "argument", R::Argument, Some(71)),
    /* 73 */ at(O::Name, "($v, «$v»)", 0, "variable_name", None, "argument", R::Argument, Some(71)),
    // Including a file runs its code: no common operation, no call site.
    /* 74 */ gap(O::Unsupported, "include 'helpers.php'", 0, "include_expression", None, "expression_statement", R::Other, Some(6)),
    /* 75 */ at(O::Return, "return $total;", 0, "return_statement", None, "compound_statement", R::Other, Some(6)),
    /* 76 */ at(O::Name, "return «$total»;", 0, "variable_name", None, "return_statement", R::Value, Some(75)),
];

#[rustfmt::skip]
const RUN_DEFS: &[Def] = &[
    Def { symbol: "run", disambiguator: 0, at: ("run", 0), span: ("function run(…\n}", 0) },
    Def { symbol: "run::<anon>", disambiguator: 0, at: ("fn($v) => add", 0), span: ("fn($v) => add($v, $v)", 0) },
];

#[rustfmt::skip]
const RUN_SITES: &[Site] = &[
    site("run", "add", 0, ("add", 1), ("add($total, strlen($path))", 0)),
    site("run", "strlen", 0, ("strlen", 0), ("strlen($path)", 0)),
    site("run", "add", 1, ("add", 2), ("add($total, inc($i))", 0)),
    site("run", "inc", 0, ("inc", 0), ("inc($i)", 0)),
    // Observed: the static namespace prefix App\Util is dropped.
    Site { gap: true, ..site("run", "audit", 0, ("audit", 0), ("\\App\\Util\\audit($note)", 0)) },
    Site { qualifier: Some("$log"), ..site("run", "info", 0, ("info", 0), ("$log->info($note)", 0)) },
    site("run::<anon>", "add", 0, ("add", 3), ("add($v, $v)", 0)),
];

const PICK: &str = "<?php
function pick($fns, $obj, $m) {
    $é = \"ü\"; mark($é);
    $out = $fns[0](inner(1));
    $m(3);
    return $obj->$m(inner(2));
}
";

#[rustfmt::skip]
const PICK_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, PICK, 0, "program", None, "", R::Other, None),
    /* 1 */ at(O::Function, "function pick(…\n}", 0, "function_definition", None, "program", R::Other, Some(0)),
    /* 2 */ at(O::Name, "pick", 0, "name", Some("name"), "function_definition", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "($fns, $obj, $m)", 0, "formal_parameters", Some("parameters"), "function_definition", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«$fns», $obj", 0, "variable_name", Some("name"), "simple_parameter", R::Parameter, Some(3)),
    /* 5 */ at(O::Name, "$fns, «$obj», $m)", 0, "variable_name", Some("name"), "simple_parameter", R::Parameter, Some(3)),
    /* 6 */ at(O::Name, "$obj, «$m»)", 0, "variable_name", Some("name"), "simple_parameter", R::Parameter, Some(3)),
    /* 7 */ at(O::Block, "{\n    $é…\n}", 0, "compound_statement", Some("body"), "function_definition", R::Body, Some(1)),
    /* 8 */ at(O::Assign, "$é = \"ü\"", 0, "assignment_expression", None, "expression_statement", R::Other, Some(7)),
    /* 9 */ at(O::Name, "«$é» = ", 0, "variable_name", Some("left"), "assignment_expression", R::Target, Some(8)),
    /* 10 */ at(O::Literal, "\"ü\"", 0, "encapsed_string", Some("right"), "assignment_expression", R::Value, Some(8)),
    /* 11 */ at(O::Call, "mark($é)", 0, "function_call_expression", None, "expression_statement", R::Other, Some(7)),
    /* 12 */ at(O::Name, "mark", 0, "name", Some("function"), "function_call_expression", R::Callee, Some(11)),
    /* 13 */ at(O::Arguments, "($é)", 0, "arguments", Some("arguments"), "function_call_expression", R::Arguments, Some(11)),
    /* 14 */ at(O::Name, "(«$é»)", 0, "variable_name", None, "argument", R::Argument, Some(13)),
    /* 15 */ at(O::Assign, "$out = $fns[0](inner(1))", 0, "assignment_expression", None, "expression_statement", R::Other, Some(7)),
    /* 16 */ at(O::Name, "«$out» =", 0, "variable_name", Some("left"), "assignment_expression", R::Target, Some(15)),
    /* 17 */ at(O::Call, "$fns[0](inner(1))", 0, "function_call_expression", Some("right"), "assignment_expression", R::Value, Some(15)),
    /* 18 */ gap(O::Unsupported, "$fns[0]", 0, "subscript_expression", Some("function"), "function_call_expression", R::Callee, Some(17)),
    /* 19 */ at(O::Arguments, "(inner(1))", 0, "arguments", Some("arguments"), "function_call_expression", R::Arguments, Some(17)),
    /* 20 */ at(O::Call, "inner(1)", 0, "function_call_expression", None, "argument", R::Argument, Some(19)),
    /* 21 */ at(O::Name, "inner", 0, "name", Some("function"), "function_call_expression", R::Callee, Some(20)),
    /* 22 */ at(O::Arguments, "(1)", 0, "arguments", Some("arguments"), "function_call_expression", R::Arguments, Some(20)),
    /* 23 */ at(O::Literal, "(«1»)", 0, "integer", None, "argument", R::Argument, Some(22)),
    // A variable function call: the callee is a runtime value.
    /* 24 */ at(O::Call, "$m(3)", 0, "function_call_expression", None, "expression_statement", R::Other, Some(7)),
    /* 25 */ gap(O::Unsupported, "«$m»(3)", 0, "variable_name", Some("function"), "function_call_expression", R::Callee, Some(24)),
    /* 26 */ at(O::Arguments, "$m«(3)»", 0, "arguments", Some("arguments"), "function_call_expression", R::Arguments, Some(24)),
    /* 27 */ at(O::Literal, "(«3»)", 0, "integer", None, "argument", R::Argument, Some(26)),
    /* 28 */ at(O::Return, "return $obj->$m(inner(2));", 0, "return_statement", None, "compound_statement", R::Other, Some(7)),
    /* 29 */ at(O::Call, "$obj->$m(inner(2))", 0, "member_call_expression", None, "return_statement", R::Value, Some(28)),
    /* 30 */ at(O::Name, "return «$obj»", 0, "variable_name", Some("object"), "member_call_expression", R::Receiver, Some(29)),
    // A variable method name on a static receiver.
    /* 31 */ gap(O::Unsupported, "->«$m»(", 0, "variable_name", Some("name"), "member_call_expression", R::Callee, Some(29)),
    /* 32 */ at(O::Arguments, "(inner(2))", 0, "arguments", Some("arguments"), "member_call_expression", R::Arguments, Some(29)),
    /* 33 */ at(O::Call, "inner(2)", 0, "function_call_expression", None, "argument", R::Argument, Some(32)),
    /* 34 */ at(O::Name, "inner", 1, "name", Some("function"), "function_call_expression", R::Callee, Some(33)),
    /* 35 */ at(O::Arguments, "(2)", 0, "arguments", Some("arguments"), "function_call_expression", R::Arguments, Some(33)),
    /* 36 */ at(O::Literal, "(«2»)", 0, "integer", None, "argument", R::Argument, Some(35)),
];

#[rustfmt::skip]
const PICK_SITES: &[Site] = &[
    site("pick", "mark", 0, ("mark", 0), ("mark($é)", 0)),
    Site { hint: "<dynamic>", name: None, ..site("pick", "", 0, ("$fns[0]", 0), ("$fns[0](inner(1))", 0)) },
    site("pick", "inner", 0, ("inner", 0), ("inner(1)", 0)),
    Site { hint: "<dynamic>", name: None, ..site("pick", "", 1, ("«$m»(3)", 0), ("$m(3)", 0)) },
    Site { hint: "<dynamic>", name: None, qualifier: Some("$obj"), ..site("pick", "", 2, ("->«$m»(", 0), ("$obj->$m(inner(2))", 0)) },
    site("pick", "inner", 1, ("inner", 1), ("inner(2)", 0)),
];

#[rustfmt::skip]
const EDGES: &[Edge] = &[
    edge("function_definition", &["name"], R::Name),
    edge("function_definition", &["body"], R::Body),
    edge("formal_parameters", &["#*:simple_parameter", "name"], R::Parameter),
    edge("assignment_expression", &["left"], R::Target),
    edge("assignment_expression", &["right"], R::Value),
    edge("member_access_expression", &["object"], R::Receiver),
    edge("member_access_expression", &["name"], R::Property),
    edge("member_call_expression", &["object"], R::Receiver),
    edge("member_call_expression", &["name"], R::Callee),
    edge("member_call_expression", &["arguments"], R::Arguments),
    edge("function_call_expression", &["function"], R::Callee),
    edge("function_call_expression", &["arguments"], R::Arguments),
    // Each argument is wrapped; the operand is the wrapper's only child.
    edge("arguments", &["#*:argument", "#0"], R::Argument),
    edge("qualified_name", &["prefix:namespace_name"], R::Receiver),
    edge("qualified_name", &["#0:name"], R::Property),
    edge("if_statement", &["condition"], R::Test),
    edge("if_statement", &["body"], R::Then),
    edge("if_statement", &["alternative:else_clause", "body"], R::Else),
    edge("for_statement", &["initialize"], R::Initializer),
    edge("for_statement", &["condition"], R::Test),
    edge("for_statement", &["update"], R::Increment),
    edge("for_statement", &["body"], R::Body),
    edge("return_statement", &["#0"], R::Value),
    edge("arrow_function", &["body"], R::Body),
];

/// Bytes after __halt_compiler(); are data, not code.
const HALT: &str = "<?php
function ok() {
    a(1);
}
__halt_compiler();
b(2); fake(3);
";

pub static PROFILE: Profile = Profile {
    extension: "php",
    id: "php",
    version: "0.25.2",
    language: || tree_sitter_php::LANGUAGE_PHP.into(),
    records: &[
        Case {
            id: "php-run",
            path: "app/run.php",
            source: RUN,
            ops: RUN_OPS,
            defs: RUN_DEFS,
            sites: RUN_SITES,
            pins: &[],
        },
        Case {
            id: "php-pick",
            path: "app/pick.php",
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
                    text: "mark($é)",
                    nth: 0,
                    line: 3,
                    column: 17,
                },
                Pin {
                    text: "(«$é»)",
                    nth: 0,
                    line: 3,
                    column: 22,
                },
            ],
        },
    ],
    malformed: Neighbor {
        path: "app/bad.php",
        source: "<?php\nfunction broken($x {\n    mark($x);\n}\n",
    },
    missing_after: ("($x", 0),
    sibling: Neighbor {
        path: "lib/other.php",
        source: "<?php\nfunction other() {\n    mark(2);\n}\n",
    },
    shared: "mark",
    edges: EDGES,
    receivers: &[
        ("member_access_expression", "object"),
        ("member_call_expression", "object"),
        // The prefix field also labels the leading and separating backslashes.
        ("qualified_name", "prefix:namespace_name"),
    ],
    calleeless: &[],
    observations: &[Observation {
        id: "php-halt-compiler",
        path: "app/halt.php",
        source: HALT,
        note: "b(2) and fake(3) after __halt_compiler(); are indexed as module calls although those bytes are data, and the file is still complete",
        complete: true,
        diagnostics: &[],
        defs: &[Def {
            symbol: "ok",
            disambiguator: 0,
            at: ("ok", 0),
            span: ("function ok(…\n}", 0),
        }],
        sites: &[
            site("ok", "a", 0, ("«a»(1)", 0), ("a(1)", 0)),
            site(
                "<module>",
                "__halt_compiler",
                0,
                ("__halt_compiler", 0),
                ("__halt_compiler()", 0),
            ),
            site("<module>", "b", 0, ("«b»(2)", 0), ("b(2)", 0)),
            site("<module>", "fake", 0, ("fake", 0), ("fake(3)", 0)),
        ],
    }],
};
