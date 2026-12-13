//! Lua: a call is `function_call` with the callee in the name field and an
//! argument list in the arguments field, also for the sugar forms without
//! parentheses. Dot and colon callees keep their table as the receiver.
//! Functions named `M.f` and `M:m` are indexed under their last name only.
//! A bracket callee and a call of a call result are dynamic.
use crate::{
    Case, Def, Edge, Neighbor, Observation, Occ, Op as O, Pin, Profile, Role as R, Site, at, edge,
    gap, site,
};

const RUN: &str = "-- fake(1) is a comment lookalike
local M = {}

local function run(doc, n)
  local total = 0
  local note = \"fake(2)\"
  M.count = n
  if doc == nil then
    return 0
  else
    total = add(total, M.size(inner(n)))
  end
  for i = 1, n do
    total = add(total, i)
  end
  local f = function(a) return publish(a) end
  return total
end
";

#[rustfmt::skip]
const RUN_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, RUN, 0, "chunk", None, "", R::Other, None),
    /* 1 */ at(O::Function, "local function run…\nend", 0, "function_declaration", Some("local_declaration"), "chunk", R::Other, Some(0)),
    /* 2 */ at(O::Name, "run", 0, "identifier", Some("name"), "function_declaration", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(doc, n)", 0, "parameters", Some("parameters"), "function_declaration", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«doc», n)", 0, "identifier", Some("name"), "parameters", R::Parameter, Some(3)),
    /* 5 */ at(O::Name, "(doc, «n»)", 0, "identifier", Some("name"), "parameters", R::Parameter, Some(3)),
    /* 6 */ at(O::Block, "local total = 0…return total", 0, "block", Some("body"), "function_declaration", R::Body, Some(1)),
    // A local declaration wraps an assignment statement.
    /* 7 */ at(O::Assign, "total = 0", 0, "assignment_statement", None, "variable_declaration", R::Other, Some(6)),
    /* 8 */ at(O::Name, "«total» = 0", 0, "identifier", Some("name"), "variable_list", R::Target, Some(7)),
    /* 9 */ at(O::Literal, "total = «0»", 0, "number", Some("value"), "expression_list", R::Value, Some(7)),
    /* 10 */ at(O::Assign, "note = \"fake(2)\"", 0, "assignment_statement", None, "variable_declaration", R::Other, Some(6)),
    /* 11 */ at(O::Name, "«note» = ", 0, "identifier", Some("name"), "variable_list", R::Target, Some(10)),
    /* 12 */ at(O::Literal, "\"fake(2)\"", 0, "string", Some("value"), "expression_list", R::Value, Some(10)),
    /* 13 */ at(O::Assign, "M.count = n", 0, "assignment_statement", None, "block", R::Other, Some(6)),
    /* 14 */ at(O::Member, "M.count", 0, "dot_index_expression", Some("name"), "variable_list", R::Target, Some(13)),
    /* 15 */ at(O::Name, "«M».count", 0, "identifier", Some("table"), "dot_index_expression", R::Receiver, Some(14)),
    /* 16 */ at(O::Name, "M.«count»", 0, "identifier", Some("field"), "dot_index_expression", R::Property, Some(14)),
    /* 17 */ at(O::Name, "count = «n»", 0, "identifier", Some("value"), "expression_list", R::Value, Some(13)),
    /* 18 */ at(O::Conditional, "if doc == nil then…\n  end", 0, "if_statement", None, "block", R::Other, Some(6)),
    // A comparison has no common operation.
    /* 19 */ gap(O::Unsupported, "doc == nil", 0, "binary_expression", Some("condition"), "if_statement", R::Test, Some(18)),
    /* 20 */ at(O::Block, "return 0", 0, "block", Some("consequence"), "if_statement", R::Then, Some(18)),
    /* 21 */ at(O::Return, "return 0", 0, "return_statement", None, "block", R::Other, Some(20)),
    /* 22 */ at(O::Literal, "return «0»", 0, "number", None, "expression_list", R::Value, Some(21)),
    /* 23 */ at(O::Block, "else\n    total = add(total, M.size(inner(n)))", 0, "else_statement", Some("alternative"), "if_statement", R::Else, Some(18)),
    /* 24 */ at(O::Assign, "total = add(total, M.size(inner(n)))", 0, "assignment_statement", None, "block", R::Other, Some(23)),
    /* 25 */ at(O::Name, "«total» = add(total, M", 0, "identifier", Some("name"), "variable_list", R::Target, Some(24)),
    /* 26 */ at(O::Call, "add(total, M.size(inner(n)))", 0, "function_call", Some("value"), "expression_list", R::Value, Some(24)),
    /* 27 */ at(O::Name, "add", 0, "identifier", Some("name"), "function_call", R::Callee, Some(26)),
    /* 28 */ at(O::Arguments, "(total, M.size(inner(n)))", 0, "arguments", Some("arguments"), "function_call", R::Arguments, Some(26)),
    /* 29 */ at(O::Name, "add(«total», M", 0, "identifier", None, "arguments", R::Argument, Some(28)),
    /* 30 */ at(O::Call, "M.size(inner(n))", 0, "function_call", None, "arguments", R::Argument, Some(28)),
    /* 31 */ at(O::Member, "M.size", 0, "dot_index_expression", Some("name"), "function_call", R::Callee, Some(30)),
    /* 32 */ at(O::Name, "«M».size", 0, "identifier", Some("table"), "dot_index_expression", R::Receiver, Some(31)),
    /* 33 */ at(O::Name, "M.«size»", 0, "identifier", Some("field"), "dot_index_expression", R::Property, Some(31)),
    /* 34 */ at(O::Arguments, "(inner(n))", 0, "arguments", Some("arguments"), "function_call", R::Arguments, Some(30)),
    /* 35 */ at(O::Call, "inner(n)", 0, "function_call", None, "arguments", R::Argument, Some(34)),
    /* 36 */ at(O::Name, "inner", 0, "identifier", Some("name"), "function_call", R::Callee, Some(35)),
    /* 37 */ at(O::Arguments, "inner«(n)»", 0, "arguments", Some("arguments"), "function_call", R::Arguments, Some(35)),
    /* 38 */ at(O::Name, "inner(«n»)", 0, "identifier", None, "arguments", R::Argument, Some(37)),
    /* 39 */ at(O::Loop, "for i = 1, n do…\n  end", 0, "for_statement", None, "block", R::Other, Some(6)),
    // A numeric for clause has no common operation.
    /* 40 */ gap(O::Unsupported, "i = 1, n", 0, "for_numeric_clause", Some("clause"), "for_statement", R::Other, Some(39)),
    /* 41 */ at(O::Block, "total = add(total, i)", 0, "block", Some("body"), "for_statement", R::Body, Some(39)),
    /* 42 */ at(O::Assign, "total = add(total, i)", 0, "assignment_statement", None, "block", R::Other, Some(41)),
    /* 43 */ at(O::Name, "«total» = add(total, i)", 0, "identifier", Some("name"), "variable_list", R::Target, Some(42)),
    /* 44 */ at(O::Call, "add(total, i)", 0, "function_call", Some("value"), "expression_list", R::Value, Some(42)),
    /* 45 */ at(O::Name, "add", 1, "identifier", Some("name"), "function_call", R::Callee, Some(44)),
    /* 46 */ at(O::Arguments, "(total, i)", 0, "arguments", Some("arguments"), "function_call", R::Arguments, Some(44)),
    /* 47 */ at(O::Name, "(«total», i)", 0, "identifier", None, "arguments", R::Argument, Some(46)),
    /* 48 */ at(O::Name, "(total, «i»)", 0, "identifier", None, "arguments", R::Argument, Some(46)),
    /* 49 */ at(O::Assign, "f = function(a) return publish(a) end", 0, "assignment_statement", None, "variable_declaration", R::Other, Some(6)),
    /* 50 */ at(O::Name, "«f» = function", 0, "identifier", Some("name"), "variable_list", R::Target, Some(49)),
    /* 51 */ at(O::Function, "function(a) return publish(a) end", 0, "function_definition", Some("value"), "expression_list", R::Value, Some(49)),
    /* 52 */ at(O::Parameters, "function«(a)»", 0, "parameters", Some("parameters"), "function_definition", R::Other, Some(51)),
    /* 53 */ at(O::Name, "function(«a»)", 0, "identifier", Some("name"), "parameters", R::Parameter, Some(52)),
    /* 54 */ at(O::Block, "return publish(a)", 0, "block", Some("body"), "function_definition", R::Body, Some(51)),
    /* 55 */ at(O::Return, "return publish(a)", 0, "return_statement", None, "block", R::Other, Some(54)),
    /* 56 */ at(O::Call, "publish(a)", 0, "function_call", None, "expression_list", R::Value, Some(55)),
    /* 57 */ at(O::Name, "publish", 0, "identifier", Some("name"), "function_call", R::Callee, Some(56)),
    /* 58 */ at(O::Arguments, "publish«(a)»", 0, "arguments", Some("arguments"), "function_call", R::Arguments, Some(56)),
    /* 59 */ at(O::Name, "publish(«a»)", 0, "identifier", None, "arguments", R::Argument, Some(58)),
    /* 60 */ at(O::Return, "return total", 0, "return_statement", None, "block", R::Other, Some(6)),
    /* 61 */ at(O::Name, "return «total»", 0, "identifier", None, "expression_list", R::Value, Some(60)),
];

#[rustfmt::skip]
const RUN_DEFS: &[Def] = &[
    Def { symbol: "run", disambiguator: 0, at: ("run", 0), span: ("local function run…\nend", 0) },
    Def { symbol: "run::<anon>", disambiguator: 0, at: ("function(a)", 0), span: ("function(a) return publish(a) end", 0) },
];

#[rustfmt::skip]
const RUN_SITES: &[Site] = &[
    site("run", "add", 0, ("add", 0), ("add(total, M.size(inner(n)))", 0)),
    Site { qualifier: Some("M"), ..site("run", "size", 0, ("M.«size»", 0), ("M.size(inner(n))", 0)) },
    site("run", "inner", 0, ("inner", 0), ("inner(n)", 0)),
    site("run", "add", 1, ("add", 1), ("add(total, i)", 0)),
    site("run::<anon>", "publish", 0, ("publish", 0), ("publish(a)", 0)),
];

const PICK: &str = "local function pick(t, k, chunk)
  local s = \"ü\"; mark(s)
  t[key(k)](chunk)
  load(chunk)()
  pcall(publish, chunk)
end
";

#[rustfmt::skip]
const PICK_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, PICK, 0, "chunk", None, "", R::Other, None),
    /* 1 */ at(O::Function, "local function pick(…\nend", 0, "function_declaration", Some("local_declaration"), "chunk", R::Other, Some(0)),
    /* 2 */ at(O::Name, "pick", 0, "identifier", Some("name"), "function_declaration", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(t, k, chunk)", 0, "parameters", Some("parameters"), "function_declaration", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«t», k", 0, "identifier", Some("name"), "parameters", R::Parameter, Some(3)),
    /* 5 */ at(O::Name, "t, «k», chunk", 0, "identifier", Some("name"), "parameters", R::Parameter, Some(3)),
    /* 6 */ at(O::Name, "k, «chunk»)", 0, "identifier", Some("name"), "parameters", R::Parameter, Some(3)),
    /* 7 */ at(O::Block, "local s = …pcall(publish, chunk)", 0, "block", Some("body"), "function_declaration", R::Body, Some(1)),
    /* 8 */ at(O::Assign, "s = \"ü\"", 0, "assignment_statement", None, "variable_declaration", R::Other, Some(7)),
    /* 9 */ at(O::Name, "«s» = ", 0, "identifier", Some("name"), "variable_list", R::Target, Some(8)),
    /* 10 */ at(O::Literal, "\"ü\"", 0, "string", Some("value"), "expression_list", R::Value, Some(8)),
    /* 11 */ at(O::Call, "mark(s)", 0, "function_call", None, "block", R::Other, Some(7)),
    /* 12 */ at(O::Name, "mark", 0, "identifier", Some("name"), "function_call", R::Callee, Some(11)),
    /* 13 */ at(O::Arguments, "mark«(s)»", 0, "arguments", Some("arguments"), "function_call", R::Arguments, Some(11)),
    /* 14 */ at(O::Name, "mark(«s»)", 0, "identifier", None, "arguments", R::Argument, Some(13)),
    // A computed callee is unsupported; the call inside it is real.
    /* 15 */ at(O::Call, "t[key(k)](chunk)", 0, "function_call", None, "block", R::Other, Some(7)),
    /* 16 */ gap(O::Unsupported, "t[key(k)]", 0, "bracket_index_expression", Some("name"), "function_call", R::Callee, Some(15)),
    /* 17 */ at(O::Call, "key(k)", 0, "function_call", Some("field"), "bracket_index_expression", R::Other, Some(16)),
    /* 18 */ at(O::Name, "key", 0, "identifier", Some("name"), "function_call", R::Callee, Some(17)),
    /* 19 */ at(O::Arguments, "key«(k)»", 0, "arguments", Some("arguments"), "function_call", R::Arguments, Some(17)),
    /* 20 */ at(O::Name, "key(«k»)", 0, "identifier", None, "arguments", R::Argument, Some(19)),
    /* 21 */ at(O::Arguments, "t[key(k)]«(chunk)»", 0, "arguments", Some("arguments"), "function_call", R::Arguments, Some(15)),
    /* 22 */ at(O::Name, "t[key(k)](«chunk»)", 0, "identifier", None, "arguments", R::Argument, Some(21)),
    // Calling the result of a call: the callee is a call.
    /* 23 */ at(O::Call, "load(chunk)()", 0, "function_call", None, "block", R::Other, Some(7)),
    /* 24 */ at(O::Call, "load(chunk)", 0, "function_call", Some("name"), "function_call", R::Callee, Some(23)),
    /* 25 */ at(O::Name, "load", 0, "identifier", Some("name"), "function_call", R::Callee, Some(24)),
    /* 26 */ at(O::Arguments, "load«(chunk)»", 0, "arguments", Some("arguments"), "function_call", R::Arguments, Some(24)),
    /* 27 */ at(O::Name, "load(«chunk»)", 0, "identifier", None, "arguments", R::Argument, Some(26)),
    /* 28 */ at(O::Arguments, "load(chunk)«()»", 0, "arguments", Some("arguments"), "function_call", R::Arguments, Some(23)),
    // A function value passed to pcall is an argument, not a call.
    /* 29 */ at(O::Call, "pcall(publish, chunk)", 0, "function_call", None, "block", R::Other, Some(7)),
    /* 30 */ at(O::Name, "pcall", 0, "identifier", Some("name"), "function_call", R::Callee, Some(29)),
    /* 31 */ at(O::Arguments, "(publish, chunk)", 0, "arguments", Some("arguments"), "function_call", R::Arguments, Some(29)),
    /* 32 */ at(O::Name, "(«publish», chunk)", 0, "identifier", None, "arguments", R::Argument, Some(31)),
    /* 33 */ at(O::Name, "(publish, «chunk»)", 0, "identifier", None, "arguments", R::Argument, Some(31)),
];

#[rustfmt::skip]
const PICK_SITES: &[Site] = &[
    site("pick", "mark", 0, ("mark", 0), ("mark(s)", 0)),
    Site { hint: "<dynamic>", name: None, ..site("pick", "", 0, ("t[key(k)](chunk)", 0), ("t[key(k)](chunk)", 0)) },
    site("pick", "key", 0, ("key", 0), ("key(k)", 0)),
    Site { hint: "<dynamic>", name: None, ..site("pick", "", 1, ("load(chunk)()", 0), ("load(chunk)()", 0)) },
    site("pick", "load", 0, ("load", 0), ("load(chunk)", 0)),
    site("pick", "pcall", 0, ("pcall", 0), ("pcall(publish, chunk)", 0)),
];

const FORMS: &str = "local M = {}
function M.f(a)
  M.f(a)
  obj:publish(a)
  publish \"doc\"
  publish { id = 1 }
  return add(a, 1)
end
function M:m(a)
  return self:publish(a)
end
return M
";

#[rustfmt::skip]
const FORMS_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, FORMS, 0, "chunk", None, "", R::Other, None),
    /* 1 */ at(O::Function, "function M.f(a)…\nend", 0, "function_declaration", None, "chunk", R::Other, Some(0)),
    // A dotted function name: the index keeps only the last name.
    /* 2 */ at(O::Member, "function «M.f»", 0, "dot_index_expression", Some("name"), "function_declaration", R::Name, Some(1)),
    /* 3 */ at(O::Name, "function «M».f", 0, "identifier", Some("table"), "dot_index_expression", R::Receiver, Some(2)),
    /* 4 */ at(O::Name, "function M.«f»", 0, "identifier", Some("field"), "dot_index_expression", R::Property, Some(2)),
    /* 5 */ at(O::Parameters, "M.f«(a)»", 0, "parameters", Some("parameters"), "function_declaration", R::Other, Some(1)),
    /* 6 */ at(O::Name, "M.f(«a»)", 0, "identifier", Some("name"), "parameters", R::Parameter, Some(5)),
    /* 7 */ at(O::Block, "M.f(a)\n  obj…return add(a, 1)", 0, "block", Some("body"), "function_declaration", R::Body, Some(1)),
    /* 8 */ at(O::Call, "M.f(a)", 1, "function_call", None, "block", R::Other, Some(7)),
    /* 9 */ at(O::Member, "M.f", 1, "dot_index_expression", Some("name"), "function_call", R::Callee, Some(8)),
    /* 10 */ at(O::Name, "«M».f", 1, "identifier", Some("table"), "dot_index_expression", R::Receiver, Some(9)),
    /* 11 */ at(O::Name, "M.«f»", 1, "identifier", Some("field"), "dot_index_expression", R::Property, Some(9)),
    /* 12 */ at(O::Arguments, "M.f«(a)»", 1, "arguments", Some("arguments"), "function_call", R::Arguments, Some(8)),
    /* 13 */ at(O::Name, "M.f(«a»)", 1, "identifier", None, "arguments", R::Argument, Some(12)),
    // A colon call: the table is the receiver, apart from the argument list.
    /* 14 */ at(O::Call, "obj:publish(a)", 0, "function_call", None, "block", R::Other, Some(7)),
    /* 15 */ at(O::Member, "obj:publish", 0, "method_index_expression", Some("name"), "function_call", R::Callee, Some(14)),
    /* 16 */ at(O::Name, "«obj»:publish", 0, "identifier", Some("table"), "method_index_expression", R::Receiver, Some(15)),
    /* 17 */ at(O::Name, "obj:«publish»", 0, "identifier", Some("method"), "method_index_expression", R::Property, Some(15)),
    /* 18 */ at(O::Arguments, "obj:publish«(a)»", 0, "arguments", Some("arguments"), "function_call", R::Arguments, Some(14)),
    /* 19 */ at(O::Name, "obj:publish(«a»)", 0, "identifier", None, "arguments", R::Argument, Some(18)),
    // Call sugar: a string or table argument without parentheses.
    /* 20 */ at(O::Call, "publish \"doc\"", 0, "function_call", None, "block", R::Other, Some(7)),
    /* 21 */ at(O::Name, "«publish» \"doc\"", 0, "identifier", Some("name"), "function_call", R::Callee, Some(20)),
    /* 22 */ at(O::Arguments, "\"doc\"", 0, "arguments", Some("arguments"), "function_call", R::Arguments, Some(20)),
    /* 23 */ at(O::Literal, "\"doc\"", 0, "string", None, "arguments", R::Argument, Some(22)),
    /* 24 */ at(O::Call, "publish { id = 1 }", 0, "function_call", None, "block", R::Other, Some(7)),
    /* 25 */ at(O::Name, "«publish» {", 0, "identifier", Some("name"), "function_call", R::Callee, Some(24)),
    /* 26 */ at(O::Arguments, "{ id = 1 }", 0, "arguments", Some("arguments"), "function_call", R::Arguments, Some(24)),
    /* 27 */ at(O::Literal, "{ id = 1 }", 0, "table_constructor", None, "arguments", R::Argument, Some(26)),
    /* 28 */ at(O::Return, "return add(a, 1)", 0, "return_statement", None, "block", R::Other, Some(7)),
    /* 29 */ at(O::Call, "add(a, 1)", 0, "function_call", None, "expression_list", R::Value, Some(28)),
    /* 30 */ at(O::Name, "add", 0, "identifier", Some("name"), "function_call", R::Callee, Some(29)),
    /* 31 */ at(O::Arguments, "(a, 1)", 0, "arguments", Some("arguments"), "function_call", R::Arguments, Some(29)),
    /* 32 */ at(O::Name, "(«a», 1)", 0, "identifier", None, "arguments", R::Argument, Some(31)),
    /* 33 */ at(O::Literal, "(a, «1»)", 0, "number", None, "arguments", R::Argument, Some(31)),
    /* 34 */ at(O::Function, "function M:m(a)…\nend", 0, "function_declaration", None, "chunk", R::Other, Some(0)),
    /* 35 */ at(O::Member, "M:m", 0, "method_index_expression", Some("name"), "function_declaration", R::Name, Some(34)),
    /* 36 */ at(O::Name, "«M»:m", 0, "identifier", Some("table"), "method_index_expression", R::Receiver, Some(35)),
    /* 37 */ at(O::Name, "M:«m»", 0, "identifier", Some("method"), "method_index_expression", R::Property, Some(35)),
    /* 38 */ at(O::Parameters, "M:m«(a)»", 0, "parameters", Some("parameters"), "function_declaration", R::Other, Some(34)),
    /* 39 */ at(O::Name, "M:m(«a»)", 0, "identifier", Some("name"), "parameters", R::Parameter, Some(38)),
    /* 40 */ at(O::Block, "return self:publish(a)", 0, "block", Some("body"), "function_declaration", R::Body, Some(34)),
    /* 41 */ at(O::Return, "return self:publish(a)", 0, "return_statement", None, "block", R::Other, Some(40)),
    /* 42 */ at(O::Call, "self:publish(a)", 0, "function_call", None, "expression_list", R::Value, Some(41)),
    /* 43 */ at(O::Member, "self:publish", 0, "method_index_expression", Some("name"), "function_call", R::Callee, Some(42)),
    /* 44 */ at(O::Name, "«self»:publish", 0, "identifier", Some("table"), "method_index_expression", R::Receiver, Some(43)),
    /* 45 */ at(O::Name, "self:«publish»", 0, "identifier", Some("method"), "method_index_expression", R::Property, Some(43)),
    /* 46 */ at(O::Arguments, "self:publish«(a)»", 0, "arguments", Some("arguments"), "function_call", R::Arguments, Some(42)),
    /* 47 */ at(O::Name, "self:publish(«a»)", 0, "identifier", None, "arguments", R::Argument, Some(46)),
];

#[rustfmt::skip]
const FORMS_DEFS: &[Def] = &[
    // Observed: the table qualifier M is dropped from both names.
    Def { symbol: "f", disambiguator: 0, at: ("M.«f»", 0), span: ("function M.f(a)…\nend", 0) },
    Def { symbol: "m", disambiguator: 0, at: ("M:«m»", 0), span: ("function M:m(a)…\nend", 0) },
];

#[rustfmt::skip]
const FORMS_SITES: &[Site] = &[
    Site { qualifier: Some("M"), ..site("f", "f", 0, ("M.«f»", 1), ("M.f(a)", 1)) },
    Site { qualifier: Some("obj"), ..site("f", "publish", 0, ("obj:«publish»", 0), ("obj:publish(a)", 0)) },
    site("f", "publish", 1, ("«publish» \"doc\"", 0), ("publish \"doc\"", 0)),
    site("f", "publish", 2, ("«publish» {", 0), ("publish { id = 1 }", 0)),
    site("f", "add", 0, ("add", 0), ("add(a, 1)", 0)),
    Site { qualifier: Some("self"), ..site("m", "publish", 0, ("self:«publish»", 0), ("self:publish(a)", 0)) },
];

#[rustfmt::skip]
const EDGES: &[Edge] = &[
    edge("function_declaration", &["name"], R::Name),
    edge("function_declaration", &["body"], R::Body),
    edge("function_definition", &["body"], R::Body),
    edge("parameters", &["name"], R::Parameter),
    edge("assignment_statement", &["#0:variable_list", "name"], R::Target),
    edge("assignment_statement", &["#1:expression_list", "value"], R::Value),
    edge("dot_index_expression", &["table"], R::Receiver),
    edge("dot_index_expression", &["field"], R::Property),
    edge("method_index_expression", &["table"], R::Receiver),
    edge("method_index_expression", &["method"], R::Property),
    edge("function_call", &["name"], R::Callee),
    edge("function_call", &["arguments"], R::Arguments),
    edge("arguments", &["#*"], R::Argument),
    edge("if_statement", &["condition"], R::Test),
    edge("if_statement", &["consequence"], R::Then),
    edge("if_statement", &["alternative"], R::Else),
    edge("return_statement", &["#0:expression_list", "#0"], R::Value),
    edge("for_statement", &["body"], R::Body),
];

/// A long comment and a long string holding call lookalikes.
const LONG: &str = "--[[
fake(1)
]]
local s = [[fake(2)]]
local function ok()
  a(1)
end
";

pub static PROFILE: Profile = Profile {
    extension: "lua",
    id: "lua",
    version: "0.5.0",
    language: || tree_sitter_lua::LANGUAGE.into(),
    records: &[
        Case {
            id: "lua-run",
            path: "lib/run.lua",
            source: RUN,
            ops: RUN_OPS,
            defs: RUN_DEFS,
            sites: RUN_SITES,
            pins: &[],
        },
        Case {
            id: "lua-pick",
            path: "lib/pick.lua",
            source: PICK,
            ops: PICK_OPS,
            defs: &[Def {
                symbol: "pick",
                disambiguator: 0,
                at: ("pick", 0),
                span: ("local function pick(…\nend", 0),
            }],
            sites: PICK_SITES,
            // A two-byte ü precedes the call on this line.
            pins: &[
                Pin {
                    text: "mark(s)",
                    nth: 0,
                    line: 2,
                    column: 19,
                },
                Pin {
                    text: "mark(«s»)",
                    nth: 0,
                    line: 2,
                    column: 24,
                },
            ],
        },
        Case {
            id: "lua-forms",
            path: "lib/forms.lua",
            source: FORMS,
            ops: FORMS_OPS,
            defs: FORMS_DEFS,
            sites: FORMS_SITES,
            pins: &[],
        },
    ],
    malformed: Neighbor {
        path: "lib/bad.lua",
        source: "local function broken(x\n  mark(x)\nend\n",
    },
    missing_after: ("(x", 0),
    sibling: Neighbor {
        path: "app/other.lua",
        source: "local function other()\n  mark(2)\nend\n",
    },
    shared: "mark",
    edges: EDGES,
    receivers: &[
        ("dot_index_expression", "table"),
        ("method_index_expression", "table"),
    ],
    calleeless: &[],
    observations: &[Observation {
        id: "lua-long-brackets",
        path: "lib/long.lua",
        source: LONG,
        note: "",
        complete: true,
        diagnostics: &[],
        defs: &[Def {
            symbol: "ok",
            disambiguator: 0,
            at: ("ok", 0),
            span: ("local function ok()…\nend", 0),
        }],
        sites: &[site("ok", "a", 0, ("«a»(1)", 0), ("a(1)", 0))],
    }],
};
