//! Dart: a call is `call_expression` with the callee in the function field
//! and an argument list in the arguments field. A member callee keeps its
//! object as the receiver, also in the null-aware form `a?.b`. A function's
//! name and parameters sit in its signature and its block in its body. A
//! constructor call with `new` is `new_expression` with the class in the
//! type field. An index expression as callee is dynamic.
use crate::{
    Case, Def, Edge, Neighbor, Observation, Occ, Op as O, Pin, Profile, Role as R, Site, at, edge,
    gap, site,
};

const RUN: &str = "// fake(1) is a comment lookalike
int run(Doc doc, int n) {
  var total = 0;
  final note = 'fake(2)';
  if (doc == null) {
    return 0;
  } else {
    total = add(total, doc.size(inner(n)));
  }
  for (var i = 0; i < n; i++) {
    total = add(total, i);
  }
  final f = (x) => publish(x);
  f(doc);
  return total;
}
";

#[rustfmt::skip]
const RUN_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, RUN, 0, "source_file", None, "", R::Other, None),
    /* 1 */ at(O::Function, "int run(…\n}", 0, "function_declaration", None, "source_file", R::Other, Some(0)),
    /* 2 */ at(O::Name, "run", 0, "identifier", Some("name"), "function_signature", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(Doc doc, int n)", 0, "formal_parameter_list", Some("parameters"), "function_signature", R::Other, Some(1)),
    /* 4 */ at(O::Name, "Doc «doc»", 0, "identifier", Some("name"), "formal_parameter", R::Parameter, Some(3)),
    /* 5 */ at(O::Name, "int «n»", 0, "identifier", Some("name"), "formal_parameter", R::Parameter, Some(3)),
    /* 6 */ at(O::Block, "{\n  var total…return total;\n}", 0, "block", None, "function_body", R::Body, Some(1)),
    /* 7 */ at(O::Assign, "var total = 0", 0, "initialized_variable_declaration", None, "local_variable_declaration", R::Other, Some(6)),
    /* 8 */ at(O::Name, "var «total»", 0, "identifier", Some("name"), "initialized_variable_declaration", R::Target, Some(7)),
    /* 9 */ at(O::Literal, "total = «0»", 0, "decimal_integer_literal", Some("value"), "initialized_variable_declaration", R::Value, Some(7)),
    /* 10 */ at(O::Assign, "final note = 'fake(2)'", 0, "initialized_variable_declaration", None, "local_variable_declaration", R::Other, Some(6)),
    /* 11 */ at(O::Name, "final «note»", 0, "identifier", Some("name"), "initialized_variable_declaration", R::Target, Some(10)),
    /* 12 */ at(O::Literal, "'fake(2)'", 0, "string_literal", Some("value"), "initialized_variable_declaration", R::Value, Some(10)),
    /* 13 */ at(O::Conditional, "if (doc == null) {…inner(n)));\n  }", 0, "if_statement", None, "block", R::Other, Some(6)),
    // A comparison has no common operation.
    /* 14 */ gap(O::Unsupported, "doc == null", 0, "equality_expression", Some("condition"), "if_statement", R::Test, Some(13)),
    /* 15 */ at(O::Block, "{\n    return 0;\n  }", 0, "block", Some("consequence"), "if_statement", R::Then, Some(13)),
    /* 16 */ at(O::Return, "return 0;", 0, "return_statement", None, "block", R::Other, Some(15)),
    /* 17 */ at(O::Literal, "return «0»", 0, "decimal_integer_literal", None, "return_statement", R::Value, Some(16)),
    /* 18 */ at(O::Block, "{\n    total = add(total, doc.size(inner(n)));\n  }", 0, "block", Some("alternative"), "if_statement", R::Else, Some(13)),
    /* 19 */ at(O::Assign, "total = add(total, doc.size(inner(n)))", 0, "assignment_expression", None, "expression_statement", R::Other, Some(18)),
    /* 20 */ at(O::Name, "«total» = add(total, doc", 0, "identifier", None, "assignable_expression", R::Target, Some(19)),
    /* 21 */ at(O::Call, "add(total, doc.size(inner(n)))", 0, "call_expression", Some("right"), "assignment_expression", R::Value, Some(19)),
    /* 22 */ at(O::Name, "add", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(21)),
    /* 23 */ at(O::Arguments, "(total, doc.size(inner(n)))", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(21)),
    /* 24 */ at(O::Name, "add(«total», doc", 0, "identifier", None, "arguments", R::Argument, Some(23)),
    /* 25 */ at(O::Call, "doc.size(inner(n))", 0, "call_expression", None, "arguments", R::Argument, Some(23)),
    /* 26 */ at(O::Member, "doc.size", 0, "member_expression", Some("function"), "call_expression", R::Callee, Some(25)),
    /* 27 */ at(O::Name, "«doc».size", 0, "identifier", Some("object"), "member_expression", R::Receiver, Some(26)),
    /* 28 */ at(O::Name, "doc.«size»", 0, "identifier", Some("property"), "member_expression", R::Property, Some(26)),
    /* 29 */ at(O::Arguments, "(inner(n))", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(25)),
    /* 30 */ at(O::Call, "inner(n)", 0, "call_expression", None, "arguments", R::Argument, Some(29)),
    /* 31 */ at(O::Name, "inner", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(30)),
    /* 32 */ at(O::Arguments, "inner«(n)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(30)),
    /* 33 */ at(O::Name, "inner(«n»)", 0, "identifier", None, "arguments", R::Argument, Some(32)),
    /* 34 */ at(O::Loop, "for (var i = 0; i < n; i++) {…\n  }", 0, "for_statement", None, "block", R::Other, Some(6)),
    // A comparison has no common operation.
    /* 35 */ gap(O::Unsupported, "i < n", 0, "relational_expression", Some("condition"), "for_statement", R::Test, Some(34)),
    /* 36 */ at(O::Block, "{\n    total = add(total, i);\n  }", 0, "block", Some("body"), "for_statement", R::Body, Some(34)),
    /* 37 */ at(O::Assign, "total = add(total, i)", 0, "assignment_expression", None, "expression_statement", R::Other, Some(36)),
    /* 38 */ at(O::Name, "«total» = add(total, i)", 0, "identifier", None, "assignable_expression", R::Target, Some(37)),
    /* 39 */ at(O::Call, "add(total, i)", 0, "call_expression", Some("right"), "assignment_expression", R::Value, Some(37)),
    /* 40 */ at(O::Name, "add", 1, "identifier", Some("function"), "call_expression", R::Callee, Some(39)),
    /* 41 */ at(O::Arguments, "(total, i)", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(39)),
    /* 42 */ at(O::Name, "(«total», i)", 0, "identifier", None, "arguments", R::Argument, Some(41)),
    /* 43 */ at(O::Name, "(total, «i»)", 0, "identifier", None, "arguments", R::Argument, Some(41)),
    /* 44 */ at(O::Assign, "final f = (x) => publish(x)", 0, "initialized_variable_declaration", None, "local_variable_declaration", R::Other, Some(6)),
    /* 45 */ at(O::Name, "final «f»", 0, "identifier", Some("name"), "initialized_variable_declaration", R::Target, Some(44)),
    /* 46 */ at(O::Function, "(x) => publish(x)", 0, "function_expression", Some("value"), "initialized_variable_declaration", R::Value, Some(44)),
    /* 47 */ at(O::Parameters, "«(x)» =>", 0, "formal_parameter_list", Some("parameters"), "function_expression", R::Other, Some(46)),
    // A parameter without a type has no name field.
    /* 48 */ at(O::Name, "(«x») =>", 0, "identifier", None, "formal_parameter", R::Parameter, Some(47)),
    /* 49 */ at(O::Block, "=> publish(x)", 0, "function_expression_body", Some("body"), "function_expression", R::Body, Some(46)),
    /* 50 */ at(O::Call, "publish(x)", 0, "call_expression", None, "function_expression_body", R::Other, Some(49)),
    /* 51 */ at(O::Name, "publish", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(50)),
    /* 52 */ at(O::Arguments, "publish«(x)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(50)),
    /* 53 */ at(O::Name, "publish(«x»)", 0, "identifier", None, "arguments", R::Argument, Some(52)),
    /* 54 */ at(O::Call, "f(doc)", 0, "call_expression", None, "expression_statement", R::Other, Some(6)),
    /* 55 */ at(O::Name, "«f»(doc)", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(54)),
    /* 56 */ at(O::Arguments, "f«(doc)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(54)),
    /* 57 */ at(O::Name, "f(«doc»)", 0, "identifier", None, "arguments", R::Argument, Some(56)),
    /* 58 */ at(O::Return, "return total;", 0, "return_statement", None, "block", R::Other, Some(6)),
    /* 59 */ at(O::Name, "return «total»", 0, "identifier", None, "return_statement", R::Value, Some(58)),
];

#[rustfmt::skip]
const RUN_DEFS: &[Def] = &[
    Def { symbol: "run", disambiguator: 0, at: ("run", 0), span: ("int run(…\n}", 0) },
    Def { symbol: "run::<anon>", disambiguator: 0, at: ("(x) => publish(x)", 0), span: ("(x) => publish(x)", 0) },
];

#[rustfmt::skip]
const RUN_SITES: &[Site] = &[
    site("run", "add", 0, ("add", 0), ("add(total, doc.size(inner(n)))", 0)),
    Site { qualifier: Some("doc"), ..site("run", "size", 0, ("doc.«size»", 0), ("doc.size(inner(n))", 0)) },
    site("run", "inner", 0, ("inner", 0), ("inner(n)", 0)),
    site("run", "add", 1, ("add", 1), ("add(total, i)", 0)),
    site("run::<anon>", "publish", 0, ("publish", 0), ("publish(x)", 0)),
    site("run", "f", 0, ("«f»(doc)", 0), ("f(doc)", 0)),
];

const PICK: &str = "int pick(List fs, int b) {
  var s = 'ü'; mark(s);
  fs[key(b)](b);
  return 0;
}
";

#[rustfmt::skip]
const PICK_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, PICK, 0, "source_file", None, "", R::Other, None),
    /* 1 */ at(O::Function, "int pick(…\n}", 0, "function_declaration", None, "source_file", R::Other, Some(0)),
    /* 2 */ at(O::Name, "pick", 0, "identifier", Some("name"), "function_signature", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(List fs, int b)", 0, "formal_parameter_list", Some("parameters"), "function_signature", R::Other, Some(1)),
    /* 4 */ at(O::Name, "List «fs»", 0, "identifier", Some("name"), "formal_parameter", R::Parameter, Some(3)),
    /* 5 */ at(O::Name, "int «b»", 0, "identifier", Some("name"), "formal_parameter", R::Parameter, Some(3)),
    /* 6 */ at(O::Block, "{\n  var s…return 0;\n}", 0, "block", None, "function_body", R::Body, Some(1)),
    /* 7 */ at(O::Assign, "var s = 'ü'", 0, "initialized_variable_declaration", None, "local_variable_declaration", R::Other, Some(6)),
    /* 8 */ at(O::Name, "var «s»", 0, "identifier", Some("name"), "initialized_variable_declaration", R::Target, Some(7)),
    /* 9 */ at(O::Literal, "'ü'", 0, "string_literal", Some("value"), "initialized_variable_declaration", R::Value, Some(7)),
    /* 10 */ at(O::Call, "mark(s)", 0, "call_expression", None, "expression_statement", R::Other, Some(6)),
    /* 11 */ at(O::Name, "mark", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(10)),
    /* 12 */ at(O::Arguments, "mark«(s)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(10)),
    /* 13 */ at(O::Name, "mark(«s»)", 0, "identifier", None, "arguments", R::Argument, Some(12)),
    // A computed callee is unsupported; the call inside it is real.
    /* 14 */ at(O::Call, "fs[key(b)](b)", 0, "call_expression", None, "expression_statement", R::Other, Some(6)),
    /* 15 */ gap(O::Unsupported, "fs[key(b)]", 0, "index_expression", Some("function"), "call_expression", R::Callee, Some(14)),
    /* 16 */ at(O::Call, "key(b)", 0, "call_expression", Some("index"), "index_expression", R::Other, Some(15)),
    /* 17 */ at(O::Name, "key", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(16)),
    /* 18 */ at(O::Arguments, "key«(b)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(16)),
    /* 19 */ at(O::Name, "key(«b»)", 0, "identifier", None, "arguments", R::Argument, Some(18)),
    /* 20 */ at(O::Arguments, "fs[key(b)]«(b)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(14)),
    /* 21 */ at(O::Name, "fs[key(b)](«b»)", 0, "identifier", None, "arguments", R::Argument, Some(20)),
    /* 22 */ at(O::Return, "return 0;", 0, "return_statement", None, "block", R::Other, Some(6)),
    /* 23 */ at(O::Literal, "return «0»", 0, "decimal_integer_literal", None, "return_statement", R::Value, Some(22)),
];

#[rustfmt::skip]
const PICK_SITES: &[Site] = &[
    site("pick", "mark", 0, ("mark", 0), ("mark(s)", 0)),
    Site { hint: "<dynamic>", name: None, ..site("pick", "", 0, ("fs[key(b)](b)", 0), ("fs[key(b)](b)", 0)) },
    site("pick", "key", 0, ("key", 0), ("key(b)", 0)),
];

const FORMS: &str = "class Store {
  void open() {}
  int publish(Doc doc) {
    return add(doc.id, 1);
  }
}

void use(Store store, Doc doc) {
  store.publish(doc);
  store?.publish(doc);
  var a = Doc(1);
  var b = new Doc(2);
  int helper(int x) {
    return add(x, 1);
  }
}

Future<void> later(Doc doc) async {
  await publish(doc);
}
";

#[rustfmt::skip]
const FORMS_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, FORMS, 0, "source_file", None, "", R::Other, None),
    // A method's name and parameters sit one level deeper, in its signature.
    /* 1 */ at(O::Function, "void open() {}", 0, "method_declaration", None, "member_declaration", R::Other, Some(0)),
    /* 2 */ at(O::Name, "«open»()", 0, "identifier", Some("name"), "function_signature", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "open«()»", 0, "formal_parameter_list", Some("parameters"), "function_signature", R::Other, Some(1)),
    /* 4 */ at(O::Block, "{}", 0, "block", None, "function_body", R::Body, Some(1)),
    /* 5 */ at(O::Function, "int publish(Doc doc) {…\n  }", 0, "method_declaration", None, "member_declaration", R::Other, Some(0)),
    /* 6 */ at(O::Name, "int «publish»", 0, "identifier", Some("name"), "function_signature", R::Name, Some(5)),
    /* 7 */ at(O::Parameters, "publish«(Doc doc)»", 0, "formal_parameter_list", Some("parameters"), "function_signature", R::Other, Some(5)),
    /* 8 */ at(O::Name, "Doc «doc»", 0, "identifier", Some("name"), "formal_parameter", R::Parameter, Some(7)),
    /* 9 */ at(O::Block, "{\n    return add(doc.id, 1);\n  }", 0, "block", None, "function_body", R::Body, Some(5)),
    /* 10 */ at(O::Return, "return add(doc.id, 1);", 0, "return_statement", None, "block", R::Other, Some(9)),
    /* 11 */ at(O::Call, "add(doc.id, 1)", 0, "call_expression", None, "return_statement", R::Value, Some(10)),
    /* 12 */ at(O::Name, "add", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(11)),
    /* 13 */ at(O::Arguments, "(doc.id, 1)", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(11)),
    /* 14 */ at(O::Member, "doc.id", 0, "member_expression", None, "arguments", R::Argument, Some(13)),
    /* 15 */ at(O::Name, "«doc».id", 0, "identifier", Some("object"), "member_expression", R::Receiver, Some(14)),
    /* 16 */ at(O::Name, "doc.«id»", 0, "identifier", Some("property"), "member_expression", R::Property, Some(14)),
    /* 17 */ at(O::Literal, "(doc.id, «1»)", 0, "decimal_integer_literal", None, "arguments", R::Argument, Some(13)),
    /* 18 */ at(O::Function, "void use(…\n}", 0, "function_declaration", None, "source_file", R::Other, Some(0)),
    /* 19 */ at(O::Name, "«use»(", 0, "identifier", Some("name"), "function_signature", R::Name, Some(18)),
    /* 20 */ at(O::Parameters, "(Store store, Doc doc)", 0, "formal_parameter_list", Some("parameters"), "function_signature", R::Other, Some(18)),
    /* 21 */ at(O::Name, "Store «store»", 0, "identifier", Some("name"), "formal_parameter", R::Parameter, Some(20)),
    /* 22 */ at(O::Name, "Doc «doc»", 1, "identifier", Some("name"), "formal_parameter", R::Parameter, Some(20)),
    /* 23 */ at(O::Block, "{\n  store.publish…  }\n}", 0, "block", None, "function_body", R::Body, Some(18)),
    /* 24 */ at(O::Call, "store.publish(doc)", 0, "call_expression", None, "expression_statement", R::Other, Some(23)),
    /* 25 */ at(O::Member, "store.publish", 0, "member_expression", Some("function"), "call_expression", R::Callee, Some(24)),
    /* 26 */ at(O::Name, "«store».publish", 0, "identifier", Some("object"), "member_expression", R::Receiver, Some(25)),
    /* 27 */ at(O::Name, "store.«publish»", 0, "identifier", Some("property"), "member_expression", R::Property, Some(25)),
    /* 28 */ at(O::Arguments, "store.publish«(doc)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(24)),
    /* 29 */ at(O::Name, "store.publish(«doc»)", 0, "identifier", None, "arguments", R::Argument, Some(28)),
    // The null-aware member keeps the same receiver and property fields.
    /* 30 */ at(O::Call, "store?.publish(doc)", 0, "call_expression", None, "expression_statement", R::Other, Some(23)),
    /* 31 */ at(O::Member, "store?.publish", 0, "null_aware_member_expression", Some("function"), "call_expression", R::Callee, Some(30)),
    /* 32 */ at(O::Name, "«store»?.publish", 0, "identifier", Some("object"), "null_aware_member_expression", R::Receiver, Some(31)),
    /* 33 */ at(O::Name, "store?.«publish»", 0, "identifier", Some("property"), "null_aware_member_expression", R::Property, Some(31)),
    /* 34 */ at(O::Arguments, "store?.publish«(doc)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(30)),
    /* 35 */ at(O::Name, "store?.publish(«doc»)", 0, "identifier", None, "arguments", R::Argument, Some(34)),
    /* 36 */ at(O::Assign, "var a = Doc(1)", 0, "initialized_variable_declaration", None, "local_variable_declaration", R::Other, Some(23)),
    /* 37 */ at(O::Name, "var «a»", 0, "identifier", Some("name"), "initialized_variable_declaration", R::Target, Some(36)),
    /* 38 */ at(O::Call, "Doc(1)", 0, "call_expression", Some("value"), "initialized_variable_declaration", R::Value, Some(36)),
    /* 39 */ at(O::Name, "«Doc»(1)", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(38)),
    /* 40 */ at(O::Arguments, "Doc«(1)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(38)),
    /* 41 */ at(O::Literal, "Doc(«1»)", 0, "decimal_integer_literal", None, "arguments", R::Argument, Some(40)),
    /* 42 */ at(O::Assign, "var b = new Doc(2)", 0, "initialized_variable_declaration", None, "local_variable_declaration", R::Other, Some(23)),
    /* 43 */ at(O::Name, "var «b»", 0, "identifier", Some("name"), "initialized_variable_declaration", R::Target, Some(42)),
    // The call span includes `new`; the name is the class in the type field.
    /* 44 */ at(O::Call, "new Doc(2)", 0, "new_expression", Some("value"), "initialized_variable_declaration", R::Value, Some(42)),
    /* 45 */ at(O::Name, "new «Doc»", 0, "type", Some("type"), "new_expression", R::Callee, Some(44)),
    /* 46 */ at(O::Arguments, "Doc«(2)»", 0, "arguments", Some("arguments"), "new_expression", R::Arguments, Some(44)),
    /* 47 */ at(O::Literal, "Doc(«2»)", 0, "decimal_integer_literal", None, "arguments", R::Argument, Some(46)),
    // A local function has an unfielded signature and body.
    /* 48 */ at(O::Function, "int helper(…\n  }", 0, "local_function_declaration", None, "block", R::Other, Some(23)),
    /* 49 */ at(O::Name, "«helper»(", 0, "identifier", Some("name"), "function_signature", R::Name, Some(48)),
    /* 50 */ at(O::Parameters, "helper«(int x)»", 0, "formal_parameter_list", Some("parameters"), "function_signature", R::Other, Some(48)),
    /* 51 */ at(O::Name, "int «x»", 0, "identifier", Some("name"), "formal_parameter", R::Parameter, Some(50)),
    /* 52 */ at(O::Block, "{\n    return add(x, 1);\n  }", 0, "block", None, "function_body", R::Body, Some(48)),
    /* 53 */ at(O::Return, "return add(x, 1);", 0, "return_statement", None, "block", R::Other, Some(52)),
    /* 54 */ at(O::Call, "add(x, 1)", 0, "call_expression", None, "return_statement", R::Value, Some(53)),
    /* 55 */ at(O::Name, "add", 1, "identifier", Some("function"), "call_expression", R::Callee, Some(54)),
    /* 56 */ at(O::Arguments, "add«(x, 1)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(54)),
    /* 57 */ at(O::Name, "(«x», 1)", 0, "identifier", None, "arguments", R::Argument, Some(56)),
    /* 58 */ at(O::Literal, "(x, «1»)", 0, "decimal_integer_literal", None, "arguments", R::Argument, Some(56)),
    /* 59 */ at(O::Function, "Future<void> later(…\n}", 0, "function_declaration", None, "source_file", R::Other, Some(0)),
    /* 60 */ at(O::Name, "«later»(", 0, "identifier", Some("name"), "function_signature", R::Name, Some(59)),
    /* 61 */ at(O::Parameters, "later«(Doc doc)»", 0, "formal_parameter_list", Some("parameters"), "function_signature", R::Other, Some(59)),
    /* 62 */ at(O::Name, "Doc «doc»", 2, "identifier", Some("name"), "formal_parameter", R::Parameter, Some(61)),
    /* 63 */ at(O::Block, "{\n  await publish(doc);\n}", 0, "block", None, "function_body", R::Body, Some(59)),
    // The awaited call's span excludes `await`.
    /* 64 */ at(O::Call, "await «publish(doc)»", 0, "call_expression", None, "await_expression", R::Other, Some(63)),
    /* 65 */ at(O::Name, "await «publish»", 0, "identifier", Some("function"), "call_expression", R::Callee, Some(64)),
    /* 66 */ at(O::Arguments, "await publish«(doc)»", 0, "arguments", Some("arguments"), "call_expression", R::Arguments, Some(64)),
    /* 67 */ at(O::Name, "await publish(«doc»)", 0, "identifier", None, "arguments", R::Argument, Some(66)),
];

#[rustfmt::skip]
const FORMS_DEFS: &[Def] = &[
    Def { symbol: "open", disambiguator: 0, at: ("«open»()", 0), span: ("void open() {}", 0) },
    Def { symbol: "publish", disambiguator: 0, at: ("int «publish»", 0), span: ("int publish(Doc doc) {…\n  }", 0) },
    Def { symbol: "use", disambiguator: 0, at: ("«use»(", 0), span: ("void use(…\n}", 0) },
    Def { symbol: "use::helper", disambiguator: 0, at: ("«helper»(", 0), span: ("int helper(…\n  }", 0) },
    Def { symbol: "later", disambiguator: 0, at: ("«later»(", 0), span: ("Future<void> later(…\n}", 0) },
];

#[rustfmt::skip]
const FORMS_SITES: &[Site] = &[
    site("publish", "add", 0, ("add", 0), ("add(doc.id, 1)", 0)),
    Site { qualifier: Some("store"), ..site("use", "publish", 0, ("store.«publish»", 0), ("store.publish(doc)", 0)) },
    Site { qualifier: Some("store"), ..site("use", "publish", 1, ("store?.«publish»", 0), ("store?.publish(doc)", 0)) },
    site("use", "Doc", 0, ("«Doc»(1)", 0), ("Doc(1)", 0)),
    site("use", "Doc", 1, ("new «Doc»", 0), ("new Doc(2)", 0)),
    site("use::helper", "add", 0, ("add", 1), ("add(x, 1)", 0)),
    site("later", "publish", 0, ("await «publish»", 0), ("await «publish(doc)»", 0)),
];

#[rustfmt::skip]
const EDGES: &[Edge] = &[
    edge("function_declaration", &["signature", "name"], R::Name),
    edge("function_declaration", &["body", "#0:block"], R::Body),
    edge("method_declaration", &["signature", "#0", "name"], R::Name),
    edge("method_declaration", &["body", "#0:block"], R::Body),
    edge("local_function_declaration", &["#0", "name"], R::Name),
    edge("local_function_declaration", &["#1", "#0:block"], R::Body),
    edge("function_expression", &["body"], R::Body),
    edge("formal_parameter_list", &["#*", "name"], R::Parameter),
    edge("formal_parameter_list", &["#*", "#0:identifier"], R::Parameter),
    edge("initialized_variable_declaration", &["name"], R::Target),
    edge("initialized_variable_declaration", &["value"], R::Value),
    edge("assignment_expression", &["left", "#0"], R::Target),
    edge("assignment_expression", &["right"], R::Value),
    edge("member_expression", &["object"], R::Receiver),
    edge("member_expression", &["property"], R::Property),
    edge("null_aware_member_expression", &["object"], R::Receiver),
    edge("null_aware_member_expression", &["property"], R::Property),
    edge("call_expression", &["function"], R::Callee),
    edge("call_expression", &["arguments"], R::Arguments),
    edge("new_expression", &["type"], R::Callee),
    edge("new_expression", &["arguments"], R::Arguments),
    edge("arguments", &["#*"], R::Argument),
    edge("if_statement", &["condition"], R::Test),
    edge("if_statement", &["consequence"], R::Then),
    edge("if_statement", &["alternative"], R::Else),
    edge("for_statement", &["condition"], R::Test),
    edge("for_statement", &["body"], R::Body),
    edge("return_statement", &["#0"], R::Value),
];

/// A block comment and a raw multi-line string holding call lookalikes.
const LOOKALIKES: &str = "/* fake(1) */
var s = '''fake(2)''';
void ok() {
  a(1);
}
";

pub static PROFILE: Profile = Profile {
    extension: "dart",
    id: "dart",
    version: "0.3.0",
    language: || tree_sitter_dart::LANGUAGE.into(),
    records: &[
        Case {
            id: "dart-run",
            path: "lib/run.dart",
            source: RUN,
            ops: RUN_OPS,
            defs: RUN_DEFS,
            sites: RUN_SITES,
            pins: &[],
        },
        Case {
            id: "dart-pick",
            path: "lib/pick.dart",
            source: PICK,
            ops: PICK_OPS,
            defs: &[Def {
                symbol: "pick",
                disambiguator: 0,
                at: ("pick", 0),
                span: ("int pick(…\n}", 0),
            }],
            sites: PICK_SITES,
            // A two-byte ü precedes the call on this line.
            pins: &[
                Pin {
                    text: "mark(s)",
                    nth: 0,
                    line: 2,
                    column: 17,
                },
                Pin {
                    text: "mark(«s»)",
                    nth: 0,
                    line: 2,
                    column: 22,
                },
            ],
        },
        Case {
            id: "dart-forms",
            path: "lib/forms.dart",
            source: FORMS,
            ops: FORMS_OPS,
            defs: FORMS_DEFS,
            sites: FORMS_SITES,
            pins: &[],
        },
    ],
    // The statement missing its semicolon becomes an ERROR at its start.
    malformed: Neighbor {
        path: "lib/bad.dart",
        source: "int broken(int x) {\n  mark(x)\n}\n",
    },
    missing_after: ("{\n  ", 0),
    sibling: Neighbor {
        path: "app/other.dart",
        source: "void other() {\n  mark(2);\n}\n",
    },
    shared: "mark",
    edges: EDGES,
    receivers: &[
        ("member_expression", "object"),
        ("null_aware_member_expression", "object"),
    ],
    calleeless: &[],
    observations: &[Observation {
        id: "dart-lookalikes",
        path: "lib/lookalikes.dart",
        source: LOOKALIKES,
        note: "",
        complete: true,
        diagnostics: &[],
        defs: &[Def {
            symbol: "ok",
            disambiguator: 0,
            at: ("«ok»(", 0),
            span: ("void ok() {…\n}", 0),
        }],
        sites: &[site("ok", "a", 0, ("«a»(1)", 0), ("a(1)", 0))],
    }],
};
