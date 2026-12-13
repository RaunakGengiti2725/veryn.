//! Scala: call_expression with `function` and `arguments` fields, member
//! access through field_expression `value` and `field`, a block argument
//! holding a lambda, a selection without parentheses and a
//! for-comprehension. The selection without parentheses and the desugared
//! map/flatMap of the for-comprehension are explicit gaps: implicit calls are
//! outside the syntax model, so the index reports no call for them. Explicit
//! calls inside a for-comprehension are still indexed.
use crate::{
    Case, Def, Edge, Neighbor, Occ, Op as O, Pin, Profile, Role as R, Site, at, edge, gap, site,
};

const RUN: &str = "// fake(1) is a comment lookalike
def run(path: String, n: Int): Int = {
  var total = 0
  cfg.limit = n
  val note = \"add(9)\"
  if (path == null) {
    return 0
  } else {
    total = add(total, path.length())
  }
  while (total < n) {
    total = add(total, inc(n))
  }
  log.info(note)
  val size = note.length
  items.foreach { x => add(x, total) }
  val ys = for (x <- items) yield inc(x)
  return total
}
";

#[rustfmt::skip]
const RUN_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, RUN, 0, "compilation_unit", None, "", R::Other, None),
    /* 1 */ at(O::Function, "def run(…\n}", 0, "function_definition", None, "compilation_unit", R::Other, Some(0)),
    /* 2 */ at(O::Name, "def «run»(", 0, "identifier", Some("name"), "function_definition", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(path: String, n: Int)", 0, "parameters", Some("parameters"), "function_definition", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«path»: String", 0, "identifier", Some("name"), "parameter", R::Parameter, Some(3)),
    /* 5 */ at(O::Block, "{\n  var total…\n}", 0, "block", Some("body"), "function_definition", R::Body, Some(1)),
    /* 6 */ at(O::Assign, "var total = 0", 0, "var_definition", None, "block", R::Other, Some(5)),
    /* 7 */ at(O::Name, "var «total» = 0", 0, "identifier", Some("pattern"), "var_definition", R::Target, Some(6)),
    /* 8 */ at(O::Literal, "total = «0»", 0, "integer_literal", Some("value"), "var_definition", R::Value, Some(6)),
    /* 9 */ at(O::Assign, "cfg.limit = n", 0, "assignment_expression", None, "block", R::Other, Some(5)),
    /* 10 */ at(O::Member, "cfg.limit", 0, "field_expression", Some("left"), "assignment_expression", R::Target, Some(9)),
    /* 11 */ at(O::Name, "«cfg».limit", 0, "identifier", Some("value"), "field_expression", R::Receiver, Some(10)),
    /* 12 */ at(O::Name, "cfg.«limit»", 0, "identifier", Some("field"), "field_expression", R::Property, Some(10)),
    /* 13 */ at(O::Name, "limit = «n»", 0, "identifier", Some("right"), "assignment_expression", R::Value, Some(9)),
    /* 14 */ at(O::Assign, "val note = \"add(9)\"", 0, "val_definition", None, "block", R::Other, Some(5)),
    /* 15 */ at(O::Name, "val «note»", 0, "identifier", Some("pattern"), "val_definition", R::Target, Some(14)),
    /* 16 */ at(O::Literal, "\"add(9)\"", 0, "string", Some("value"), "val_definition", R::Value, Some(14)),
    /* 17 */ at(O::Conditional, "if (path == null) {…total, path.length())\n  }", 0, "if_expression", None, "block", R::Other, Some(5)),
    // An operator is a method call in Scala; comparisons stay undecided.
    /* 18 */ gap(O::Unsupported, "path == null", 0, "infix_expression", None, "parenthesized_expression", R::Test, Some(17)),
    /* 19 */ at(O::Block, "{\n    return 0\n  }", 0, "block", Some("consequence"), "if_expression", R::Then, Some(17)),
    /* 20 */ at(O::Return, "return 0", 0, "return_expression", None, "block", R::Other, Some(19)),
    /* 21 */ at(O::Literal, "return «0»", 0, "integer_literal", None, "return_expression", R::Value, Some(20)),
    /* 22 */ at(O::Block, "{\n    total = add(total, path.length())\n  }", 0, "block", Some("alternative"), "if_expression", R::Else, Some(17)),
    /* 23 */ at(O::Assign, "total = add(total, path.length())", 0, "assignment_expression", None, "block", R::Other, Some(22)),
    /* 24 */ at(O::Name, "«total» = add(total, path", 0, "identifier", Some("left"), "assignment_expression", R::Target, Some(23)),
    /* 25 */ at(O::Call, "add(total, path.length())", 0, "call_expression", Some("right"), "assignment_expression", R::Value, Some(23)),
    /* 26 */ at(O::Name, "«add»(total, path", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(25)),
    /* 27 */ at(O::Arguments, "(total, path.length())", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(25)),
    /* 28 */ at(O::Name, "add(«total», path", 0, "identifier", None, "arguments", R::Argument, Some(27)),
    /* 29 */ at(O::Call, "path.length()", 0, "call_expression", None, "arguments", R::Argument, Some(27)),
    /* 30 */ at(O::Member, "path.length", 0, "field_expression", Some("function"), "call_expression", R::Callee, Some(29)),
    /* 31 */ at(O::Name, "«path».length", 0, "identifier", Some("value"), "field_expression", R::Receiver, Some(30)),
    /* 32 */ at(O::Name, "path.«length»", 0, "identifier", Some("field"), "field_expression", R::Property, Some(30)),
    /* 33 */ at(O::Arguments, "length«()»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(29)),
    /* 34 */ at(O::Loop, "while (total < n) {…\n  }", 0, "while_expression", None, "block", R::Other, Some(5)),
    /* 35 */ gap(O::Unsupported, "total < n", 0, "infix_expression", None, "parenthesized_expression", R::Test, Some(34)),
    /* 36 */ at(O::Block, "{\n    total = add(total, inc(n))\n  }", 0, "block", Some("body"), "while_expression", R::Body, Some(34)),
    /* 37 */ at(O::Assign, "total = add(total, inc(n))", 0, "assignment_expression", None, "block", R::Other, Some(36)),
    /* 38 */ at(O::Name, "«total» = add(total, inc", 0, "identifier", Some("left"), "assignment_expression", R::Target, Some(37)),
    /* 39 */ at(O::Call, "add(total, inc(n))", 0, "call_expression", Some("right"), "assignment_expression", R::Value, Some(37)),
    /* 40 */ at(O::Name, "«add»(total, inc", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(39)),
    /* 41 */ at(O::Arguments, "(total, inc(n))", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(39)),
    /* 42 */ at(O::Name, "add(«total», inc", 0, "identifier", None, "arguments", R::Argument, Some(41)),
    /* 43 */ at(O::Call, "inc(n)", 0, "call_expression", None, "arguments", R::Argument, Some(41)),
    /* 44 */ at(O::Name, "«inc»(n)", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(43)),
    /* 45 */ at(O::Arguments, "inc«(n)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(43)),
    /* 46 */ at(O::Name, "inc(«n»)", 0, "identifier", None, "arguments", R::Argument, Some(45)),
    /* 47 */ at(O::Call, "log.info(note)", 0, "call_expression", None, "block", R::Other, Some(5)),
    /* 48 */ at(O::Member, "log.info", 0, "field_expression", Some("function"), "call_expression", R::Callee, Some(47)),
    /* 49 */ at(O::Name, "«log».info", 0, "identifier", Some("value"), "field_expression", R::Receiver, Some(48)),
    /* 50 */ at(O::Name, "log.«info»", 0, "identifier", Some("field"), "field_expression", R::Property, Some(48)),
    /* 51 */ at(O::Arguments, "info«(note)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(47)),
    /* 52 */ at(O::Name, "info(«note»)", 0, "identifier", None, "arguments", R::Argument, Some(51)),
    /* 53 */ at(O::Assign, "val size = note.length", 0, "val_definition", None, "block", R::Other, Some(5)),
    /* 54 */ at(O::Name, "val «size»", 0, "identifier", Some("pattern"), "val_definition", R::Target, Some(53)),
    // A method call without parentheses is a plain selection in the tree:
    // the index reports no call for it.
    /* 55 */ gap(O::Member, "note.length", 0, "field_expression", Some("value"), "val_definition", R::Value, Some(53)),
    /* 56 */ at(O::Name, "«note».length", 0, "identifier", Some("value"), "field_expression", R::Receiver, Some(55)),
    /* 57 */ at(O::Name, "note.«length»", 0, "identifier", Some("field"), "field_expression", R::Property, Some(55)),
    /* 58 */ at(O::Call, "items.foreach { x => add(x, total) }", 0, "call_expression", None, "block", R::Other, Some(5)),
    /* 59 */ at(O::Member, "items.foreach", 0, "field_expression", Some("function"), "call_expression", R::Callee, Some(58)),
    /* 60 */ at(O::Name, "«items».foreach", 0, "identifier", Some("value"), "field_expression", R::Receiver, Some(59)),
    /* 61 */ at(O::Name, "items.«foreach»", 0, "identifier", Some("field"), "field_expression", R::Property, Some(59)),
    // A block argument: the `arguments` field holds a block, not a list.
    /* 62 */ at(O::Arguments, "{ x => add(x, total) }", 0, "block", Some("arguments"), "call_expression", R::Arguments, Some(58)),
    // Immediate owner of the lambda is the block argument.
    /* 63 */ at(O::Function, "x => add(x, total)", 0, "lambda_expression", None, "block", R::Argument, Some(62)),
    /* 64 */ at(O::Name, "«x» => add", 0, "identifier", Some("parameters"), "lambda_expression", R::Parameter, Some(63)),
    /* 65 */ at(O::Call, "add(x, total)", 0, "call_expression", None, "lambda_expression", R::Body, Some(63)),
    /* 66 */ at(O::Name, "«add»(x, total)", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(65)),
    /* 67 */ at(O::Arguments, "add«(x, total)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(65)),
    /* 68 */ at(O::Name, "(«x», total)", 0, "identifier", None, "arguments", R::Argument, Some(67)),
    /* 69 */ at(O::Name, "(x, «total»)", 0, "identifier", None, "arguments", R::Argument, Some(67)),
    /* 70 */ at(O::Assign, "val ys = for (x <- items) yield inc(x)", 0, "val_definition", None, "block", R::Other, Some(5)),
    /* 71 */ at(O::Name, "val «ys»", 0, "identifier", Some("pattern"), "val_definition", R::Target, Some(70)),
    // A for-comprehension desugars to map or flatMap calls that have no
    // node; only the visible call in its body is indexed.
    /* 72 */ gap(O::Loop, "for (x <- items) yield inc(x)", 0, "for_expression", Some("value"), "val_definition", R::Value, Some(70)),
    /* 73 */ at(O::Call, "inc(x)", 0, "call_expression", Some("body"), "for_expression", R::Body, Some(72)),
    /* 74 */ at(O::Name, "«inc»(x)", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(73)),
    /* 75 */ at(O::Arguments, "inc«(x)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(73)),
    /* 76 */ at(O::Name, "inc(«x»)", 0, "identifier", None, "arguments", R::Argument, Some(75)),
    /* 77 */ at(O::Return, "return total", 0, "return_expression", None, "block", R::Other, Some(5)),
    /* 78 */ at(O::Name, "return «total»", 0, "identifier", None, "return_expression", R::Value, Some(77)),
];

#[rustfmt::skip]
const RUN_DEFS: &[Def] = &[
    Def { symbol: "run", disambiguator: 0, at: ("def «run»(", 0), span: ("def run(…\n}", 0) },
    Def { symbol: "run::<anon>", disambiguator: 0, at: ("x => add(x, total)", 0), span: ("x => add(x, total)", 0) },
];

#[rustfmt::skip]
const RUN_SITES: &[Site] = &[
    site("run", "add", 0, ("«add»(total, path", 0), ("add(total, path.length())", 0)),
    Site { qualifier: Some("path"), ..site("run", "length", 0, ("path.«length»", 0), ("path.length()", 0)) },
    site("run", "add", 1, ("«add»(total, inc", 0), ("add(total, inc(n))", 0)),
    site("run", "inc", 0, ("«inc»(n)", 0), ("inc(n)", 0)),
    Site { qualifier: Some("log"), ..site("run", "info", 0, ("log.«info»", 0), ("log.info(note)", 0)) },
    // The block argument is inside the call span.
    Site { qualifier: Some("items"), ..site("run", "foreach", 0, ("items.«foreach»", 0), ("items.foreach { x => add(x, total) }", 0)) },
    site("run::<anon>", "add", 0, ("«add»(x, total)", 0), ("add(x, total)", 0)),
    // Inside the for-comprehension the owner is still the function.
    site("run", "inc", 1, ("«inc»(x)", 0), ("inc(x)", 0)),
];

const PICK: &str = "def pick(b: Boolean, f: Int => Int, g: Int => Int): Int = {
  val é = \"ü\"; mark(é)
  val h = make(inner(2))
  h(3)
  return (if (b) f else g)(inner(1))
}
";

#[rustfmt::skip]
const PICK_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, PICK, 0, "compilation_unit", None, "", R::Other, None),
    /* 1 */ at(O::Function, "def pick(…\n}", 0, "function_definition", None, "compilation_unit", R::Other, Some(0)),
    /* 2 */ at(O::Name, "def «pick»(", 0, "identifier", Some("name"), "function_definition", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(b: Boolean, f: Int => Int, g: Int => Int)", 0, "parameters", Some("parameters"), "function_definition", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«b»: Boolean", 0, "identifier", Some("name"), "parameter", R::Parameter, Some(3)),
    /* 5 */ at(O::Block, "{\n  val é…\n}", 0, "block", Some("body"), "function_definition", R::Body, Some(1)),
    /* 6 */ at(O::Assign, "val é = \"ü\"", 0, "val_definition", None, "block", R::Other, Some(5)),
    /* 7 */ at(O::Name, "val «é»", 0, "identifier", Some("pattern"), "val_definition", R::Target, Some(6)),
    /* 8 */ at(O::Literal, "\"ü\"", 0, "string", Some("value"), "val_definition", R::Value, Some(6)),
    /* 9 */ at(O::Call, "mark(é)", 0, "call_expression", None, "block", R::Other, Some(5)),
    /* 10 */ at(O::Name, "«mark»(é)", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(9)),
    /* 11 */ at(O::Arguments, "mark«(é)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(9)),
    /* 12 */ at(O::Name, "mark(«é»)", 0, "identifier", None, "arguments", R::Argument, Some(11)),
    /* 13 */ at(O::Assign, "val h = make(inner(2))", 0, "val_definition", None, "block", R::Other, Some(5)),
    /* 14 */ at(O::Name, "val «h»", 0, "identifier", Some("pattern"), "val_definition", R::Target, Some(13)),
    /* 15 */ at(O::Call, "make(inner(2))", 0, "call_expression", Some("value"), "val_definition", R::Value, Some(13)),
    /* 16 */ at(O::Name, "«make»(", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(15)),
    /* 17 */ at(O::Arguments, "make«(inner(2))»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(15)),
    /* 18 */ at(O::Call, "inner(2)", 0, "call_expression", None, "arguments", R::Argument, Some(17)),
    /* 19 */ at(O::Name, "«inner»(2)", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(18)),
    /* 20 */ at(O::Arguments, "inner«(2)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(18)),
    /* 21 */ at(O::Literal, "inner(«2»)", 0, "integer_literal", None, "arguments", R::Argument, Some(20)),
    // Apply on a value: syntactically a call named by the value.
    /* 22 */ at(O::Call, "h(3)", 0, "call_expression", None, "block", R::Other, Some(5)),
    /* 23 */ at(O::Name, "«h»(3)", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(22)),
    /* 24 */ at(O::Arguments, "h«(3)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(22)),
    /* 25 */ at(O::Literal, "h(«3»)", 0, "integer_literal", None, "arguments", R::Argument, Some(24)),
    /* 26 */ at(O::Return, "return (if (b) f else g)(inner(1))", 0, "return_expression", None, "block", R::Other, Some(5)),
    /* 27 */ at(O::Call, "(if (b) f else g)(inner(1))", 0, "call_expression", None, "return_expression", R::Value, Some(26)),
    /* 28 */ gap(O::Unsupported, "(if (b) f else g)", 0, "parenthesized_expression", Some("function"), "call_expression", R::Callee, Some(27)),
    /* 29 */ at(O::Arguments, "g)«(inner(1))»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(27)),
    /* 30 */ at(O::Call, "inner(1)", 0, "call_expression", None, "arguments", R::Argument, Some(29)),
    /* 31 */ at(O::Name, "«inner»(1)", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(30)),
    /* 32 */ at(O::Arguments, "inner«(1)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(30)),
    /* 33 */ at(O::Literal, "inner(«1»)", 0, "integer_literal", None, "arguments", R::Argument, Some(32)),
];

#[rustfmt::skip]
const PICK_SITES: &[Site] = &[
    site("pick", "mark", 0, ("«mark»(é)", 0), ("mark(é)", 0)),
    site("pick", "make", 0, ("«make»(", 0), ("make(inner(2))", 0)),
    site("pick", "inner", 0, ("«inner»(2)", 0), ("inner(2)", 0)),
    // Apply on a value is an apply call; the name tier reports it under the
    // value's name and stays conservative about the target.
    site("pick", "h", 0, ("«h»(3)", 0), ("h(3)", 0)),
    // A conditional callee has no name; the site starts at the callee.
    Site { hint: "<dynamic>", name: None, ..site("pick", "", 0, ("(if (b) f else g)", 0), ("(if (b) f else g)(inner(1))", 0)) },
    site("pick", "inner", 1, ("«inner»(1)", 0), ("inner(1)", 0)),
];

#[rustfmt::skip]
const EDGES: &[Edge] = &[
    edge("function_definition", &["name"], R::Name),
    edge("function_definition", &["body"], R::Body),
    edge("parameters", &["#*:parameter", "name"], R::Parameter),
    edge("var_definition", &["pattern"], R::Target),
    edge("var_definition", &["value"], R::Value),
    edge("val_definition", &["pattern"], R::Target),
    edge("val_definition", &["value"], R::Value),
    edge("assignment_expression", &["left"], R::Target),
    edge("assignment_expression", &["right"], R::Value),
    edge("field_expression", &["value"], R::Receiver),
    edge("field_expression", &["field"], R::Property),
    edge("call_expression", &["function"], R::Callee),
    edge("call_expression", &["arguments"], R::Arguments),
    edge("arguments", &["#*"], R::Argument),
    // A block argument holding a lambda is one argument.
    edge("block", &["#0:lambda_expression"], R::Argument),
    edge("if_expression", &["condition:parenthesized_expression", "#0"], R::Test),
    edge("if_expression", &["consequence"], R::Then),
    edge("if_expression", &["alternative"], R::Else),
    edge("while_expression", &["condition:parenthesized_expression", "#0"], R::Test),
    edge("while_expression", &["body"], R::Body),
    edge("return_expression", &["#0"], R::Value),
    edge("lambda_expression", &["parameters:identifier"], R::Parameter),
    edge("lambda_expression", &["#0:call_expression"], R::Body),
    edge("for_expression", &["body"], R::Body),
];

pub(super) static PROFILE: Profile = Profile {
    extension: "scala",
    id: "scala",
    version: "0.26.14",
    language: || tree_sitter_scala::LANGUAGE.into(),
    records: &[
        Case {
            id: "scala-run",
            path: "svc/Demo.scala",
            source: RUN,
            ops: RUN_OPS,
            defs: RUN_DEFS,
            sites: RUN_SITES,
            pins: &[],
        },
        Case {
            id: "scala-pick",
            path: "svc/Dyn.sc",
            source: PICK,
            ops: PICK_OPS,
            defs: &[Def {
                symbol: "pick",
                disambiguator: 0,
                at: ("def «pick»(", 0),
                span: ("def pick(…\n}", 0),
            }],
            sites: PICK_SITES,
            // Two-byte é and two-byte ü precede the call on this line.
            pins: &[
                Pin {
                    text: "mark(é)",
                    nth: 0,
                    line: 2,
                    column: 18,
                },
                Pin {
                    text: "mark(«é»)",
                    nth: 0,
                    line: 2,
                    column: 23,
                },
            ],
        },
    ],
    malformed: Neighbor {
        path: "svc/Bad.scala",
        source: "def broken(x: Int = {\n  mark(x)\n}\n",
    },
    missing_after: ("mark(x)\n}", 0),
    sibling: Neighbor {
        path: "lib/Other.scala",
        source: "def other(): Unit = {\n  mark(2)\n}\n",
    },
    shared: "mark",
    edges: EDGES,
    receivers: &[("field_expression", "value")],
};
