//! Ruby: every send is a call with the name in the method field, attribute
//! reads and setters included. Command form without parentheses, an each
//! block, public_send, an implicit return value and `recv.(args)` without a
//! callee.
use crate::{
    Case, Def, Edge, Neighbor, Observation, Occ, Op as O, Pin, Profile, Role as R, Site, at, edge,
    gap, site,
};

const RUN: &str = "# fake(1) is a comment lookalike
def run(path, n)
  total = 0
  self.cfg.limit = n
  note = \"add(9)\"
  if path.nil?
    return 0
  else
    total = add(total, path.size)
  end
  for i in 0...n
    total = add(total, inc(i))
  end
  items.each do |x|
    puts x
  end
  log.info note
  total
end
";

#[rustfmt::skip]
const RUN_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, RUN, 0, "program", None, "", R::Other, None),
    /* 1 */ at(O::Function, "def run(…\nend", 0, "method", None, "program", R::Other, Some(0)),
    /* 2 */ at(O::Name, "run", 0, "identifier", Some("name"), "method", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(path, n)", 0, "method_parameters", Some("parameters"), "method", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«path», n)", 0, "identifier", None, "method_parameters", R::Parameter, Some(3)),
    /* 5 */ at(O::Name, "(path, «n»)", 0, "identifier", None, "method_parameters", R::Parameter, Some(3)),
    /* 6 */ at(O::Block, "total = 0…\n  total", 0, "body_statement", Some("body"), "method", R::Body, Some(1)),
    /* 7 */ at(O::Assign, "total = 0", 0, "assignment", None, "body_statement", R::Other, Some(6)),
    /* 8 */ at(O::Name, "«total» = 0", 0, "identifier", Some("left"), "assignment", R::Target, Some(7)),
    /* 9 */ at(O::Literal, "total = «0»", 0, "integer", Some("right"), "assignment", R::Value, Some(7)),
    // An attribute write is a setter call whose receiver is another call.
    /* 10 */ at(O::Assign, "self.cfg.limit = n", 0, "assignment", None, "body_statement", R::Other, Some(6)),
    /* 11 */ at(O::Call, "self.cfg.limit", 0, "call", Some("left"), "assignment", R::Target, Some(10)),
    /* 12 */ at(O::Call, "self.cfg", 0, "call", Some("receiver"), "call", R::Receiver, Some(11)),
    /* 13 */ at(O::Name, "self", 0, "self", Some("receiver"), "call", R::Receiver, Some(12)),
    /* 14 */ at(O::Name, "self.«cfg»", 0, "identifier", Some("method"), "call", R::Callee, Some(12)),
    /* 15 */ at(O::Name, "cfg.«limit»", 0, "identifier", Some("method"), "call", R::Callee, Some(11)),
    /* 16 */ at(O::Name, "limit = «n»", 0, "identifier", Some("right"), "assignment", R::Value, Some(10)),
    /* 17 */ at(O::Assign, "note = \"add(9)\"", 0, "assignment", None, "body_statement", R::Other, Some(6)),
    /* 18 */ at(O::Name, "«note» = ", 0, "identifier", Some("left"), "assignment", R::Target, Some(17)),
    /* 19 */ at(O::Literal, "\"add(9)\"", 0, "string", Some("right"), "assignment", R::Value, Some(17)),
    /* 20 */ at(O::Conditional, "if path.nil?…\n  end", 0, "if", None, "body_statement", R::Other, Some(6)),
    /* 21 */ at(O::Call, "path.nil?", 0, "call", Some("condition"), "if", R::Test, Some(20)),
    /* 22 */ at(O::Name, "«path».nil?", 0, "identifier", Some("receiver"), "call", R::Receiver, Some(21)),
    /* 23 */ at(O::Name, "nil?", 0, "identifier", Some("method"), "call", R::Callee, Some(21)),
    /* 24 */ at(O::Block, "nil?«\n    return 0»", 0, "then", Some("consequence"), "if", R::Then, Some(20)),
    /* 25 */ at(O::Return, "return 0", 0, "return", None, "then", R::Other, Some(24)),
    /* 26 */ at(O::Literal, "return «0»", 0, "integer", None, "argument_list", R::Value, Some(25)),
    /* 27 */ at(O::Block, "else\n    total = add(total, path.size)", 0, "else", Some("alternative"), "if", R::Else, Some(20)),
    /* 28 */ at(O::Assign, "total = add(total, path.size)", 0, "assignment", None, "else", R::Other, Some(27)),
    /* 29 */ at(O::Name, "«total» = add(total, path", 0, "identifier", Some("left"), "assignment", R::Target, Some(28)),
    /* 30 */ at(O::Call, "add(total, path.size)", 0, "call", Some("right"), "assignment", R::Value, Some(28)),
    /* 31 */ at(O::Name, "add", 1, "identifier", Some("method"), "call", R::Callee, Some(30)),
    /* 32 */ at(O::Arguments, "(total, path.size)", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(30)),
    /* 33 */ at(O::Name, "add(«total», path", 0, "identifier", None, "argument_list", R::Argument, Some(32)),
    /* 34 */ at(O::Call, "path.size", 0, "call", None, "argument_list", R::Argument, Some(32)),
    /* 35 */ at(O::Name, "«path».size", 0, "identifier", Some("receiver"), "call", R::Receiver, Some(34)),
    /* 36 */ at(O::Name, "size", 0, "identifier", Some("method"), "call", R::Callee, Some(34)),
    /* 37 */ at(O::Loop, "for i in 0...n…\n  end", 0, "for", None, "body_statement", R::Other, Some(6)),
    /* 38 */ at(O::Name, "for «i» in", 0, "identifier", Some("pattern"), "for", R::Target, Some(37)),
    /* 39 */ gap(O::Unsupported, "0...n", 0, "range", None, "in", R::Iterable, Some(37)),
    /* 40 */ at(O::Block, "0...n«\n    total = add(total, inc(i))\n  end»", 0, "do", Some("body"), "for", R::Body, Some(37)),
    /* 41 */ at(O::Assign, "total = add(total, inc(i))", 0, "assignment", None, "do", R::Other, Some(40)),
    /* 42 */ at(O::Name, "«total» = add(total, inc", 0, "identifier", Some("left"), "assignment", R::Target, Some(41)),
    /* 43 */ at(O::Call, "add(total, inc(i))", 0, "call", Some("right"), "assignment", R::Value, Some(41)),
    /* 44 */ at(O::Name, "add", 2, "identifier", Some("method"), "call", R::Callee, Some(43)),
    /* 45 */ at(O::Arguments, "(total, inc(i))", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(43)),
    /* 46 */ at(O::Name, "add(«total», inc", 0, "identifier", None, "argument_list", R::Argument, Some(45)),
    /* 47 */ at(O::Call, "inc(i)", 0, "call", None, "argument_list", R::Argument, Some(45)),
    /* 48 */ at(O::Name, "inc", 0, "identifier", Some("method"), "call", R::Callee, Some(47)),
    /* 49 */ at(O::Arguments, "(i)", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(47)),
    /* 50 */ at(O::Name, "inc(«i»)", 0, "identifier", None, "argument_list", R::Argument, Some(49)),
    // A block passed to each: a callable with no argument list on the call.
    /* 51 */ at(O::Call, "items.each do |x|…\n  end", 0, "call", None, "body_statement", R::Other, Some(6)),
    /* 52 */ at(O::Name, "items", 0, "identifier", Some("receiver"), "call", R::Receiver, Some(51)),
    /* 53 */ at(O::Name, "each", 0, "identifier", Some("method"), "call", R::Callee, Some(51)),
    /* 54 */ at(O::Function, "do |x|…\n  end", 0, "do_block", Some("block"), "call", R::Other, Some(51)),
    /* 55 */ at(O::Parameters, "|x|", 0, "block_parameters", Some("parameters"), "do_block", R::Other, Some(54)),
    /* 56 */ at(O::Name, "|«x»|", 0, "identifier", None, "block_parameters", R::Parameter, Some(55)),
    // Command form: the body, the call and the argument list share spans.
    /* 57 */ at(O::Block, "puts x", 0, "body_statement", Some("body"), "do_block", R::Body, Some(54)),
    /* 58 */ at(O::Call, "puts x", 0, "call", None, "body_statement", R::Other, Some(57)),
    /* 59 */ at(O::Name, "puts", 0, "identifier", Some("method"), "call", R::Callee, Some(58)),
    /* 60 */ at(O::Arguments, "puts «x»", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(58)),
    /* 61 */ at(O::Name, "puts «x»", 0, "identifier", None, "argument_list", R::Argument, Some(60)),
    /* 62 */ at(O::Call, "log.info note", 0, "call", None, "body_statement", R::Other, Some(6)),
    /* 63 */ at(O::Name, "log", 0, "identifier", Some("receiver"), "call", R::Receiver, Some(62)),
    /* 64 */ at(O::Name, "info", 0, "identifier", Some("method"), "call", R::Callee, Some(62)),
    /* 65 */ at(O::Arguments, "info «note»", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(62)),
    /* 66 */ at(O::Name, "info «note»", 0, "identifier", None, "argument_list", R::Argument, Some(65)),
    // The last expression is the implicit return value: unmodeled.
    /* 67 */ gap(O::Name, "  «total»\nend", 0, "identifier", None, "body_statement", R::Other, Some(6)),
];

#[rustfmt::skip]
const RUN_DEFS: &[Def] = &[
    Def { symbol: "run", disambiguator: 0, at: ("run", 0), span: ("def run(…\nend", 0) },
    Def { symbol: "run::<anon>", disambiguator: 0, at: ("do |x|", 0), span: ("do |x|…\n  end", 0) },
];

#[rustfmt::skip]
const RUN_SITES: &[Site] = &[
    Site { qualifier: Some("self"), ..site("run", "cfg", 0, ("self.«cfg»", 0), ("self.cfg", 0)) },
    // Observed: the setter limit= is named limit, and its call receiver is dropped.
    Site { gap: true, ..site("run", "limit", 0, ("cfg.«limit»", 0), ("self.cfg.limit", 0)) },
    Site { qualifier: Some("path"), ..site("run", "nil?", 0, ("nil?", 0), ("path.nil?", 0)) },
    site("run", "add", 0, ("add", 1), ("add(total, path.size)", 0)),
    Site { qualifier: Some("path"), ..site("run", "size", 0, ("size", 0), ("path.size", 0)) },
    site("run", "add", 1, ("add", 2), ("add(total, inc(i))", 0)),
    site("run", "inc", 0, ("inc", 0), ("inc(i)", 0)),
    Site { qualifier: Some("items"), ..site("run", "each", 0, ("each", 0), ("items.each do |x|…\n  end", 0)) },
    site("run::<anon>", "puts", 0, ("puts", 0), ("puts x", 0)),
    Site { qualifier: Some("log"), ..site("run", "info", 0, ("info", 0), ("log.info note", 0)) },
];

const PICK: &str = "def pick(fns, obj, name)
  é = \"ü\"; mark(é)
  out = fns[0].call(inner(1))
  obj.public_send(name, inner(2))
  fns.(inner(3))
end
";

#[rustfmt::skip]
const PICK_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, PICK, 0, "program", None, "", R::Other, None),
    /* 1 */ at(O::Function, "def pick(…\nend", 0, "method", None, "program", R::Other, Some(0)),
    /* 2 */ at(O::Name, "pick", 0, "identifier", Some("name"), "method", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(fns, obj, name)", 0, "method_parameters", Some("parameters"), "method", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«fns», obj", 0, "identifier", None, "method_parameters", R::Parameter, Some(3)),
    /* 5 */ at(O::Name, "fns, «obj», name)", 0, "identifier", None, "method_parameters", R::Parameter, Some(3)),
    /* 6 */ at(O::Name, "obj, «name»)", 0, "identifier", None, "method_parameters", R::Parameter, Some(3)),
    /* 7 */ at(O::Block, "é = …(inner(3))", 0, "body_statement", Some("body"), "method", R::Body, Some(1)),
    /* 8 */ at(O::Assign, "é = \"ü\"", 0, "assignment", None, "body_statement", R::Other, Some(7)),
    /* 9 */ at(O::Name, "«é» = ", 0, "identifier", Some("left"), "assignment", R::Target, Some(8)),
    /* 10 */ at(O::Literal, "\"ü\"", 0, "string", Some("right"), "assignment", R::Value, Some(8)),
    /* 11 */ at(O::Call, "mark(é)", 0, "call", None, "body_statement", R::Other, Some(7)),
    /* 12 */ at(O::Name, "mark", 0, "identifier", Some("method"), "call", R::Callee, Some(11)),
    /* 13 */ at(O::Arguments, "(é)", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(11)),
    /* 14 */ at(O::Name, "(«é»)", 0, "identifier", None, "argument_list", R::Argument, Some(13)),
    /* 15 */ at(O::Assign, "out = fns[0].call(inner(1))", 0, "assignment", None, "body_statement", R::Other, Some(7)),
    /* 16 */ at(O::Name, "«out» =", 0, "identifier", Some("left"), "assignment", R::Target, Some(15)),
    /* 17 */ at(O::Call, "fns[0].call(inner(1))", 0, "call", Some("right"), "assignment", R::Value, Some(15)),
    /* 18 */ gap(O::Unsupported, "fns[0]", 0, "element_reference", Some("receiver"), "call", R::Receiver, Some(17)),
    /* 19 */ at(O::Name, "fns[0].«call»", 0, "identifier", Some("method"), "call", R::Callee, Some(17)),
    /* 20 */ at(O::Arguments, "(inner(1))", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(17)),
    /* 21 */ at(O::Call, "inner(1)", 0, "call", None, "argument_list", R::Argument, Some(20)),
    /* 22 */ at(O::Name, "inner", 0, "identifier", Some("method"), "call", R::Callee, Some(21)),
    /* 23 */ at(O::Arguments, "(1)", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(21)),
    /* 24 */ at(O::Literal, "(«1»)", 0, "integer", None, "argument_list", R::Argument, Some(23)),
    /* 25 */ at(O::Call, "obj.public_send(name, inner(2))", 0, "call", None, "body_statement", R::Other, Some(7)),
    /* 26 */ at(O::Name, "«obj».public_send", 0, "identifier", Some("receiver"), "call", R::Receiver, Some(25)),
    /* 27 */ at(O::Name, "public_send", 0, "identifier", Some("method"), "call", R::Callee, Some(25)),
    /* 28 */ at(O::Arguments, "(name, inner(2))", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(25)),
    /* 29 */ at(O::Name, "(«name», inner", 0, "identifier", None, "argument_list", R::Argument, Some(28)),
    /* 30 */ at(O::Call, "inner(2)", 0, "call", None, "argument_list", R::Argument, Some(28)),
    /* 31 */ at(O::Name, "inner", 1, "identifier", Some("method"), "call", R::Callee, Some(30)),
    /* 32 */ at(O::Arguments, "(2)", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(30)),
    /* 33 */ at(O::Literal, "(«2»)", 0, "integer", None, "argument_list", R::Argument, Some(32)),
    // Calling a callable value: no callee in the tree at all.
    /* 34 */ at(O::Call, "fns.(inner(3))", 0, "call", None, "body_statement", R::Other, Some(7)),
    /* 35 */ at(O::Name, "«fns».(", 0, "identifier", Some("receiver"), "call", R::Receiver, Some(34)),
    /* 36 */ at(O::Arguments, "(inner(3))", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(34)),
    /* 37 */ at(O::Call, "inner(3)", 0, "call", None, "argument_list", R::Argument, Some(36)),
    /* 38 */ at(O::Name, "inner", 2, "identifier", Some("method"), "call", R::Callee, Some(37)),
    /* 39 */ at(O::Arguments, "(3)", 0, "argument_list", Some("arguments"), "call", R::Arguments, Some(37)),
    /* 40 */ at(O::Literal, "(«3»)", 0, "integer", None, "argument_list", R::Argument, Some(39)),
];

#[rustfmt::skip]
const PICK_SITES: &[Site] = &[
    site("pick", "mark", 0, ("mark", 0), ("mark(é)", 0)),
    // A static method name on a dynamic receiver: no qualifier.
    site("pick", "call", 0, ("fns[0].«call»", 0), ("fns[0].call(inner(1))", 0)),
    site("pick", "inner", 0, ("inner", 0), ("inner(1)", 0)),
    // Observed: public_send dispatches on its first argument, the index names public_send.
    Site { qualifier: Some("obj"), gap: true, ..site("pick", "public_send", 0, ("public_send", 0), ("obj.public_send(name, inner(2))", 0)) },
    site("pick", "inner", 1, ("inner", 1), ("inner(2)", 0)),
    Site { hint: "<dynamic>", name: None, qualifier: Some("fns"), ..site("pick", "", 0, ("«fns».(", 0), ("fns.(inner(3))", 0)) },
    site("pick", "inner", 2, ("inner", 2), ("inner(3)", 0)),
];

#[rustfmt::skip]
const EDGES: &[Edge] = &[
    edge("method", &["name"], R::Name),
    edge("method", &["body"], R::Body),
    edge("method_parameters", &["#*:identifier"], R::Parameter),
    edge("assignment", &["left"], R::Target),
    edge("assignment", &["right"], R::Value),
    edge("call", &["receiver"], R::Receiver),
    edge("call", &["method"], R::Callee),
    edge("call", &["arguments"], R::Arguments),
    edge("argument_list", &["#*"], R::Argument),
    edge("if", &["condition"], R::Test),
    edge("if", &["consequence"], R::Then),
    edge("if", &["alternative"], R::Else),
    edge("return", &["#0:argument_list", "#0"], R::Value),
    edge("for", &["pattern"], R::Target),
    edge("for", &["value:in", "#0"], R::Iterable),
    edge("for", &["body"], R::Body),
    edge("block_parameters", &["#*:identifier"], R::Parameter),
    edge("do_block", &["body"], R::Body),
];

/// A =begin/=end comment and data after __END__, pinned as observed.
const DOC: &str = "=begin
fake(1)
=end
def ok
  a(1)
end
__END__
b(2)
";

pub static PROFILE: Profile = Profile {
    extension: "rb",
    id: "ruby",
    version: "0.23.1",
    language: || tree_sitter_ruby::LANGUAGE.into(),
    records: &[
        Case {
            id: "ruby-run",
            path: "lib/run.rb",
            source: RUN,
            ops: RUN_OPS,
            defs: RUN_DEFS,
            sites: RUN_SITES,
            pins: &[],
        },
        Case {
            id: "ruby-pick",
            path: "lib/pick.rb",
            source: PICK,
            ops: PICK_OPS,
            defs: &[Def {
                symbol: "pick",
                disambiguator: 0,
                at: ("pick", 0),
                span: ("def pick(…\nend", 0),
            }],
            sites: PICK_SITES,
            // Two-byte é and two-byte ü precede the call on this line.
            pins: &[
                Pin {
                    text: "mark(é)",
                    nth: 0,
                    line: 2,
                    column: 14,
                },
                Pin {
                    text: "(«é»)",
                    nth: 0,
                    line: 2,
                    column: 19,
                },
            ],
        },
    ],
    malformed: Neighbor {
        path: "lib/bad.rb",
        source: "def broken(x\n  mark(x)\nend\n",
    },
    missing_after: ("(x", 0),
    sibling: Neighbor {
        path: "app/other.rb",
        source: "def other\n  mark(2)\nend\n",
    },
    shared: "mark",
    edges: EDGES,
    receivers: &[("call", "receiver")],
    calleeless: &[("call", "method")],
    observations: &[Observation {
        id: "ruby-begin-end-data",
        path: "lib/doc.rb",
        source: DOC,
        note: "",
        complete: true,
        diagnostics: &[],
        defs: &[Def {
            symbol: "ok",
            disambiguator: 0,
            at: ("ok", 0),
            span: ("def ok…\nend", 0),
        }],
        sites: &[site("ok", "a", 0, ("«a»(1)", 0), ("a(1)", 0))],
    }],
};
