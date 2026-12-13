//! Bash: a simple command is a call whose name is the `name` field. Its
//! arguments sit under the repeated field `argument` with no list node, so
//! they are selected without a shared argument role. A function body is a
//! compound statement. A command name that is an expansion or a substitution
//! is dynamic. `return` is a builtin command, so the index reports it as a
//! call named `return`.
use crate::{
    Case, Def, Edge, Neighbor, Observation, Occ, Op as O, Pin, Profile, Role as R, Site, at, edge,
    gap, site,
};

const RUN: &str = r#"# publish doc is a comment lookalike
publish_all() {
  local total=0
  total=$((total + 1))
  if [ -n "$doc" ]; then
    publish "$doc"
  else
    log "none"
  fi
  for d in "$@"; do
    publish "$d"
  done
  FOO=1 publish "$doc"
  $cmd "$doc"
  eval "publish $doc"
  x=$(publish "$doc")
  load | publish
  publish "$(load "$doc")" "$x"
  inner() {
    publish "$1"
  }
  return 0
}

function check {
  publish "$1"
}
"#;

#[rustfmt::skip]
const RUN_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, RUN, 0, "program", None, "", R::Other, None),
    /* 1 */ at(O::Function, "publish_all() {…\n}", 0, "function_definition", None, "program", R::Other, Some(0)),
    /* 2 */ at(O::Name, "publish_all", 0, "word", Some("name"), "function_definition", R::Name, Some(1)),
    /* 3 */ at(O::Block, "{\n  local…\n}", 0, "compound_statement", Some("body"), "function_definition", R::Body, Some(1)),
    /* 4 */ at(O::Assign, "total=0", 0, "variable_assignment", None, "declaration_command", R::Other, Some(3)),
    /* 5 */ at(O::Name, "«total»=0", 0, "variable_name", Some("name"), "variable_assignment", R::Target, Some(4)),
    /* 6 */ at(O::Literal, "total=«0»", 0, "number", Some("value"), "variable_assignment", R::Value, Some(4)),
    /* 7 */ at(O::Assign, "total=$((total + 1))", 0, "variable_assignment", None, "compound_statement", R::Other, Some(3)),
    /* 8 */ at(O::Name, "«total»=$((", 0, "variable_name", Some("name"), "variable_assignment", R::Target, Some(7)),
    // Arithmetic has no common operation.
    /* 9 */ gap(O::Unsupported, "$((total + 1))", 0, "arithmetic_expansion", Some("value"), "variable_assignment", R::Value, Some(7)),
    /* 10 */ at(O::Conditional, "if [ -n…\n  fi", 0, "if_statement", None, "compound_statement", R::Other, Some(3)),
    // A test command has no common operation.
    /* 11 */ gap(O::Unsupported, "[ -n \"$doc\" ]", 0, "test_command", Some("condition"), "if_statement", R::Test, Some(10)),
    // The then branch has no node of its own.
    /* 12 */ at(O::Call, "publish \"$doc\"", 0, "command", None, "if_statement", R::Other, Some(10)),
    /* 13 */ at(O::Name, "«publish» \"$doc\"", 0, "command_name", Some("name"), "command", R::Callee, Some(12)),
    // Arguments sit under a repeated field with no list node: no shared
    // argument role.
    /* 14 */ at(O::Literal, "publish «\"$doc\"»", 0, "string", Some("argument"), "command", R::Other, Some(12)),
    /* 15 */ at(O::Block, "else\n    log \"none\"\n", 0, "else_clause", None, "if_statement", R::Else, Some(10)),
    /* 16 */ at(O::Call, "log \"none\"", 0, "command", None, "else_clause", R::Other, Some(15)),
    /* 17 */ at(O::Name, "«log» \"none\"", 0, "command_name", Some("name"), "command", R::Callee, Some(16)),
    /* 18 */ at(O::Literal, "\"none\"", 0, "string", Some("argument"), "command", R::Other, Some(16)),
    /* 19 */ at(O::Loop, "for d in…\n  done", 0, "for_statement", None, "compound_statement", R::Other, Some(3)),
    /* 20 */ at(O::Name, "for «d» in", 0, "variable_name", Some("variable"), "for_statement", R::Target, Some(19)),
    /* 21 */ at(O::Literal, "\"$@\"", 0, "string", Some("value"), "for_statement", R::Iterable, Some(19)),
    /* 22 */ at(O::Block, "do\n    publish \"$d\"\n  done", 0, "do_group", Some("body"), "for_statement", R::Body, Some(19)),
    /* 23 */ at(O::Call, "publish \"$d\"", 0, "command", None, "do_group", R::Other, Some(22)),
    /* 24 */ at(O::Name, "«publish» \"$d\"", 0, "command_name", Some("name"), "command", R::Callee, Some(23)),
    /* 25 */ at(O::Literal, "publish «\"$d\"»", 0, "string", Some("argument"), "command", R::Other, Some(23)),
    // An assignment prefix belongs to the command and starts its span.
    /* 26 */ at(O::Call, "FOO=1 publish \"$doc\"", 0, "command", None, "compound_statement", R::Other, Some(3)),
    /* 27 */ at(O::Assign, "FOO=1", 0, "variable_assignment", None, "command", R::Other, Some(26)),
    /* 28 */ at(O::Name, "«FOO»=1", 0, "variable_name", Some("name"), "variable_assignment", R::Target, Some(27)),
    /* 29 */ at(O::Literal, "FOO=«1»", 0, "number", Some("value"), "variable_assignment", R::Value, Some(27)),
    /* 30 */ at(O::Name, "FOO=1 «publish»", 0, "command_name", Some("name"), "command", R::Callee, Some(26)),
    /* 31 */ at(O::Literal, "FOO=1 publish «\"$doc\"»", 0, "string", Some("argument"), "command", R::Other, Some(26)),
    // A command name read from a variable is dynamic.
    /* 32 */ at(O::Call, "$cmd \"$doc\"", 0, "command", None, "compound_statement", R::Other, Some(3)),
    /* 33 */ gap(O::Unsupported, "«$cmd» \"$doc\"", 0, "command_name", Some("name"), "command", R::Callee, Some(32)),
    /* 34 */ at(O::Literal, "$cmd «\"$doc\"»", 0, "string", Some("argument"), "command", R::Other, Some(32)),
    // eval is a call; the text it evaluates is a string, never a call.
    /* 35 */ at(O::Call, "eval \"publish $doc\"", 0, "command", None, "compound_statement", R::Other, Some(3)),
    /* 36 */ at(O::Name, "«eval» \"", 0, "command_name", Some("name"), "command", R::Callee, Some(35)),
    /* 37 */ at(O::Literal, "\"publish $doc\"", 0, "string", Some("argument"), "command", R::Other, Some(35)),
    /* 38 */ at(O::Assign, "x=$(publish \"$doc\")", 0, "variable_assignment", None, "compound_statement", R::Other, Some(3)),
    /* 39 */ at(O::Name, "«x»=$(", 0, "variable_name", Some("name"), "variable_assignment", R::Target, Some(38)),
    /* 40 */ at(O::Block, "$(publish \"$doc\")", 0, "command_substitution", Some("value"), "variable_assignment", R::Value, Some(38)),
    /* 41 */ at(O::Call, "$(«publish \"$doc\"»)", 0, "command", None, "command_substitution", R::Other, Some(40)),
    /* 42 */ at(O::Name, "$(«publish» \"$doc\")", 0, "command_name", Some("name"), "command", R::Callee, Some(41)),
    /* 43 */ at(O::Literal, "$(publish «\"$doc\"»)", 0, "string", Some("argument"), "command", R::Other, Some(41)),
    // Each side of a pipeline is a command of the enclosing function.
    /* 44 */ at(O::Call, "«load» | publish", 0, "command", None, "pipeline", R::Other, Some(3)),
    /* 45 */ at(O::Name, "«load» | publish", 0, "command_name", Some("name"), "command", R::Callee, Some(44)),
    /* 46 */ at(O::Call, "load | «publish»", 0, "command", None, "pipeline", R::Other, Some(3)),
    /* 47 */ at(O::Name, "load | «publish»", 0, "command_name", Some("name"), "command", R::Callee, Some(46)),
    // A substitution inside a quoted argument nests one command in another.
    /* 48 */ at(O::Call, "publish \"$(load…\"$x\"", 0, "command", None, "compound_statement", R::Other, Some(3)),
    /* 49 */ at(O::Name, "«publish» \"$(load", 0, "command_name", Some("name"), "command", R::Callee, Some(48)),
    /* 50 */ at(O::Literal, "publish «\"$(load \"$doc\")\"»", 0, "string", Some("argument"), "command", R::Other, Some(48)),
    /* 51 */ at(O::Call, "load \"$doc\"", 0, "command", None, "command_substitution", R::Other, Some(50)),
    /* 52 */ at(O::Name, "«load» \"$doc\"", 0, "command_name", Some("name"), "command", R::Callee, Some(51)),
    /* 53 */ at(O::Literal, "load «\"$doc\"»", 0, "string", Some("argument"), "command", R::Other, Some(51)),
    /* 54 */ at(O::Literal, "\"$x\"", 0, "string", Some("argument"), "command", R::Other, Some(48)),
    // A nested definition: its command belongs to it.
    /* 55 */ at(O::Function, "inner() {…\n  }", 0, "function_definition", None, "compound_statement", R::Other, Some(3)),
    /* 56 */ at(O::Name, "«inner»()", 0, "word", Some("name"), "function_definition", R::Name, Some(55)),
    /* 57 */ at(O::Block, "{\n    publish…\n  }", 0, "compound_statement", Some("body"), "function_definition", R::Body, Some(55)),
    /* 58 */ at(O::Call, "publish \"$1\"", 0, "command", None, "compound_statement", R::Other, Some(57)),
    /* 59 */ at(O::Name, "«publish» \"$1\"", 0, "command_name", Some("name"), "command", R::Callee, Some(58)),
    /* 60 */ at(O::Literal, "publish «\"$1\"»", 0, "string", Some("argument"), "command", R::Other, Some(58)),
    // return with a status is a builtin command.
    /* 61 */ at(O::Call, "return 0", 0, "command", None, "compound_statement", R::Other, Some(3)),
    /* 62 */ at(O::Name, "«return» 0", 0, "command_name", Some("name"), "command", R::Callee, Some(61)),
    /* 63 */ at(O::Literal, "return «0»", 0, "number", Some("argument"), "command", R::Other, Some(61)),
    /* 64 */ at(O::Function, "function check {…\n}", 0, "function_definition", None, "program", R::Other, Some(0)),
    /* 65 */ at(O::Name, "function «check»", 0, "word", Some("name"), "function_definition", R::Name, Some(64)),
    /* 66 */ at(O::Block, "{\n  publish \"$1\"\n}", 0, "compound_statement", Some("body"), "function_definition", R::Body, Some(64)),
    /* 67 */ at(O::Call, "publish \"$1\"", 1, "command", None, "compound_statement", R::Other, Some(66)),
    /* 68 */ at(O::Name, "«publish» \"$1\"", 1, "command_name", Some("name"), "command", R::Callee, Some(67)),
    /* 69 */ at(O::Literal, "publish «\"$1\"»", 1, "string", Some("argument"), "command", R::Other, Some(67)),
];

#[rustfmt::skip]
const RUN_DEFS: &[Def] = &[
    Def { symbol: "publish_all", disambiguator: 0, at: ("publish_all", 0), span: ("publish_all() {…\n}", 0) },
    Def { symbol: "publish_all::inner", disambiguator: 0, at: ("«inner»()", 0), span: ("inner() {…\n  }", 0) },
    Def { symbol: "check", disambiguator: 0, at: ("function «check»", 0), span: ("function check {…\n}", 0) },
];

#[rustfmt::skip]
const RUN_SITES: &[Site] = &[
    site("publish_all", "publish", 0, ("«publish» \"$doc\"", 0), ("publish \"$doc\"", 0)),
    site("publish_all", "log", 0, ("«log» \"none\"", 0), ("log \"none\"", 0)),
    site("publish_all", "publish", 1, ("«publish» \"$d\"", 0), ("publish \"$d\"", 0)),
    site("publish_all", "publish", 2, ("FOO=1 «publish»", 0), ("FOO=1 publish \"$doc\"", 0)),
    Site { hint: "<dynamic>", name: None, ..site("publish_all", "", 0, ("$cmd \"$doc\"", 0), ("$cmd \"$doc\"", 0)) },
    site("publish_all", "eval", 0, ("«eval» \"", 0), ("eval \"publish $doc\"", 0)),
    site("publish_all", "publish", 3, ("$(«publish» \"$doc\")", 0), ("$(«publish \"$doc\"»)", 0)),
    site("publish_all", "load", 0, ("«load» | publish", 0), ("«load» | publish", 0)),
    site("publish_all", "publish", 4, ("load | «publish»", 0), ("load | «publish»", 0)),
    site("publish_all", "publish", 5, ("«publish» \"$(load", 0), ("publish \"$(load…\"$x\"", 0)),
    site("publish_all", "load", 1, ("«load» \"$doc\"", 0), ("load \"$doc\"", 0)),
    site("publish_all::inner", "publish", 0, ("«publish» \"$1\"", 0), ("publish \"$1\"", 0)),
    site("publish_all", "return", 0, ("«return» 0", 0), ("return 0", 0)),
    site("check", "publish", 0, ("«publish» \"$1\"", 1), ("publish \"$1\"", 1)),
];

/// A two-byte ü precedes the call; two command names are dynamic, one of
/// them a substitution that holds a real call.
const PICK: &str = "pick() {
  s=\"ü\"; mark \"$s\"
  \"$cmd\" \"$1\"
  $(choose \"$1\") \"$s\"
}
";

#[rustfmt::skip]
const PICK_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, PICK, 0, "program", None, "", R::Other, None),
    /* 1 */ at(O::Function, "pick() {…\n}", 0, "function_definition", None, "program", R::Other, Some(0)),
    /* 2 */ at(O::Name, "«pick»()", 0, "word", Some("name"), "function_definition", R::Name, Some(1)),
    /* 3 */ at(O::Block, "{\n  s=…\n}", 0, "compound_statement", Some("body"), "function_definition", R::Body, Some(1)),
    /* 4 */ at(O::Assign, "s=\"ü\"", 0, "variable_assignment", None, "compound_statement", R::Other, Some(3)),
    /* 5 */ at(O::Name, "«s»=", 0, "variable_name", Some("name"), "variable_assignment", R::Target, Some(4)),
    /* 6 */ at(O::Literal, "\"ü\"", 0, "string", Some("value"), "variable_assignment", R::Value, Some(4)),
    /* 7 */ at(O::Call, "mark \"$s\"", 0, "command", None, "compound_statement", R::Other, Some(3)),
    /* 8 */ at(O::Name, "«mark» \"", 0, "command_name", Some("name"), "command", R::Callee, Some(7)),
    /* 9 */ at(O::Literal, "mark «\"$s\"»", 0, "string", Some("argument"), "command", R::Other, Some(7)),
    // A quoted expansion as the command name is dynamic.
    /* 10 */ at(O::Call, "\"$cmd\" \"$1\"", 0, "command", None, "compound_statement", R::Other, Some(3)),
    /* 11 */ gap(O::Unsupported, "«\"$cmd\"» \"$1\"", 0, "command_name", Some("name"), "command", R::Callee, Some(10)),
    /* 12 */ at(O::Literal, "\"$cmd\" «\"$1\"»", 0, "string", Some("argument"), "command", R::Other, Some(10)),
    // A substituted command name is unsupported; the call inside it is real.
    /* 13 */ at(O::Call, "$(choose \"$1\") \"$s\"", 0, "command", None, "compound_statement", R::Other, Some(3)),
    /* 14 */ gap(O::Unsupported, "$(choose \"$1\")", 0, "command_name", Some("name"), "command", R::Callee, Some(13)),
    /* 15 */ at(O::Call, "choose \"$1\"", 0, "command", None, "command_substitution", R::Other, Some(14)),
    /* 16 */ at(O::Name, "«choose» \"", 0, "command_name", Some("name"), "command", R::Callee, Some(15)),
    /* 17 */ at(O::Literal, "choose «\"$1\"»", 0, "string", Some("argument"), "command", R::Other, Some(15)),
    /* 18 */ at(O::Literal, "$(choose \"$1\") «\"$s\"»", 0, "string", Some("argument"), "command", R::Other, Some(13)),
];

#[rustfmt::skip]
const PICK_SITES: &[Site] = &[
    site("pick", "mark", 0, ("«mark» \"", 0), ("mark \"$s\"", 0)),
    Site { hint: "<dynamic>", name: None, ..site("pick", "", 0, ("\"$cmd\" \"$1\"", 0), ("\"$cmd\" \"$1\"", 0)) },
    Site { hint: "<dynamic>", name: None, ..site("pick", "", 1, ("$(choose \"$1\") \"$s\"", 0), ("$(choose \"$1\") \"$s\"", 0)) },
    site("pick", "choose", 0, ("«choose» \"", 0), ("choose \"$1\"", 0)),
];

/// A here-document whose body looks like a command, `source` and `.`, and
/// a command with two arguments.
const FORMS: &str = "forms() {
  cat <<EOF
publish doc
EOF
  source ./lib.sh
  . ./lib.sh
  publish \"$doc\" x
}
";

#[rustfmt::skip]
const FORMS_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, FORMS, 0, "program", None, "", R::Other, None),
    /* 1 */ at(O::Function, "forms() {…\n}", 0, "function_definition", None, "program", R::Other, Some(0)),
    /* 2 */ at(O::Name, "«forms»()", 0, "word", Some("name"), "function_definition", R::Name, Some(1)),
    /* 3 */ at(O::Block, "{\n  cat…\n}", 0, "compound_statement", Some("body"), "function_definition", R::Body, Some(1)),
    // The redirected command excludes its here-document.
    /* 4 */ at(O::Call, "«cat» <<EOF", 0, "command", Some("body"), "redirected_statement", R::Other, Some(3)),
    /* 5 */ at(O::Name, "«cat» <<EOF", 0, "command_name", Some("name"), "command", R::Callee, Some(4)),
    /* 6 */ at(O::Call, "source ./lib.sh", 0, "command", None, "compound_statement", R::Other, Some(3)),
    /* 7 */ at(O::Name, "«source» ./", 0, "command_name", Some("name"), "command", R::Callee, Some(6)),
    /* 8 */ at(O::Literal, "source «./lib.sh»", 0, "word", Some("argument"), "command", R::Other, Some(6)),
    /* 9 */ at(O::Call, ". ./lib.sh", 0, "command", None, "compound_statement", R::Other, Some(3)),
    /* 10 */ at(O::Name, "«.» ./lib.sh", 0, "command_name", Some("name"), "command", R::Callee, Some(9)),
    /* 11 */ at(O::Literal, ". «./lib.sh»", 0, "word", Some("argument"), "command", R::Other, Some(9)),
    /* 12 */ at(O::Call, "publish \"$doc\" x", 0, "command", None, "compound_statement", R::Other, Some(3)),
    /* 13 */ at(O::Name, "«publish» \"$doc\" x", 0, "command_name", Some("name"), "command", R::Callee, Some(12)),
    /* 14 */ at(O::Literal, "publish «\"$doc\"» x", 0, "string", Some("argument"), "command", R::Other, Some(12)),
    /* 15 */ at(O::Literal, "\"$doc\" «x»", 0, "word", Some("argument"), "command", R::Other, Some(12)),
];

#[rustfmt::skip]
const FORMS_SITES: &[Site] = &[
    site("forms", "cat", 0, ("«cat» <<EOF", 0), ("«cat» <<EOF", 0)),
    site("forms", "source", 0, ("«source» ./", 0), ("source ./lib.sh", 0)),
    site("forms", ".", 0, ("«.» ./lib.sh", 0), (". ./lib.sh", 0)),
    site("forms", "publish", 0, ("«publish» \"$doc\" x", 0), ("publish \"$doc\" x", 0)),
];

#[rustfmt::skip]
const EDGES: &[Edge] = &[
    edge("function_definition", &["name"], R::Name),
    edge("function_definition", &["body"], R::Body),
    edge("command", &["name"], R::Callee),
    edge("variable_assignment", &["name"], R::Target),
    edge("variable_assignment", &["value"], R::Value),
    edge("if_statement", &["condition"], R::Test),
    edge("if_statement", &["#*:else_clause"], R::Else),
    edge("for_statement", &["variable"], R::Target),
    edge("for_statement", &["value"], R::Iterable),
    edge("for_statement", &["body"], R::Body),
];

/// A comment and a single-quoted string holding command lookalikes.
const LOOKALIKES: &str = "# fake 1
ok() {
  s='fake 2'
  a \"$1\"
}
";

pub static PROFILE: Profile = Profile {
    extension: "sh",
    id: "bash",
    version: "0.25.1",
    language: || tree_sitter_bash::LANGUAGE.into(),
    records: &[
        Case {
            id: "bash-run",
            path: "bin/demo.sh",
            source: RUN,
            ops: RUN_OPS,
            defs: RUN_DEFS,
            sites: RUN_SITES,
            pins: &[],
        },
        Case {
            id: "bash-pick",
            path: "bin/pick.bash",
            source: PICK,
            ops: PICK_OPS,
            defs: &[Def {
                symbol: "pick",
                disambiguator: 0,
                at: ("«pick»()", 0),
                span: ("pick() {…\n}", 0),
            }],
            sites: PICK_SITES,
            // A two-byte ü precedes the command on this line.
            pins: &[
                Pin {
                    text: "mark \"$s\"",
                    nth: 0,
                    line: 2,
                    column: 11,
                },
                Pin {
                    text: "mark «\"$s\"»",
                    nth: 0,
                    line: 2,
                    column: 16,
                },
            ],
        },
        Case {
            id: "bash-forms",
            path: "bin/forms.sh",
            source: FORMS,
            ops: FORMS_OPS,
            defs: &[Def {
                symbol: "forms",
                disambiguator: 0,
                at: ("«forms»()", 0),
                span: ("forms() {…\n}", 0),
            }],
            sites: FORMS_SITES,
            pins: &[],
        },
    ],
    // The parenthesis after the name starts an error; the command that
    // touches it is the recovered prefix of the broken definition.
    malformed: Neighbor {
        path: "bin/bad.sh",
        source: "broken() {\n  mark \"$1\"\n  if then\n}\n",
    },
    missing_after: ("broken", 0),
    sibling: Neighbor {
        path: "app/other.sh",
        source: "other() {\n  mark 2\n}\n",
    },
    shared: "mark",
    edges: EDGES,
    receivers: &[],
    calleeless: &[],
    observations: &[Observation {
        id: "bash-lookalikes",
        path: "bin/look.sh",
        source: LOOKALIKES,
        note: "",
        complete: true,
        diagnostics: &[],
        defs: &[Def {
            symbol: "ok",
            disambiguator: 0,
            at: ("«ok»()", 0),
            span: ("ok() {…\n}", 0),
        }],
        sites: &[site("ok", "a", 0, ("«a» \"$1\"", 0), ("a \"$1\"", 0))],
    }],
};
