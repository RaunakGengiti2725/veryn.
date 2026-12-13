//! Kotlin: call_expression with an unfielded callee, navigation without
//! fields, safe navigation, an Elvis fallback and a trailing lambda after an
//! argument list. Most operands are positional, so rules pin the position.
use crate::{
    Case, Def, Edge, Neighbor, Occ, Op as O, Pin, Profile, Role as R, Site, at, edge, gap, site,
};

const RUN: &str = "// fake(1) is a comment lookalike
fun run(path: String?, n: Int): Int {
    var total = 0
    cfg.limit = n
    val note = \"add(9)\"
    if (path == null) {
        return 0
    } else {
        total = add(total, path.length)
    }
    for (i in items) {
        total = add(total, inc(i))
    }
    val size = path?.trim() ?: fallback(note)
    log.info(note)
    items.fold(total) { acc, x -> add(acc, x) }
    return total
}
";

#[rustfmt::skip]
const RUN_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, RUN, 0, "source_file", None, "", R::Other, None),
    /* 1 */ at(O::Function, "fun run(…\n}", 0, "function_declaration", None, "source_file", R::Other, Some(0)),
    /* 2 */ at(O::Name, "fun «run»(", 0, "identifier", Some("name"), "function_declaration", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(path: String?, n: Int)", 0, "function_value_parameters", None, "function_declaration", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«path»: String?", 0, "identifier", None, "parameter", R::Parameter, Some(3)),
    /* 5 */ at(O::Block, "{\n    var total…\n}", 0, "function_body", None, "function_declaration", R::Body, Some(1)),
    /* 6 */ at(O::Assign, "var total = 0", 0, "property_declaration", None, "block", R::Other, Some(5)),
    /* 7 */ at(O::Name, "var «total» = 0", 0, "identifier", None, "variable_declaration", R::Target, Some(6)),
    /* 8 */ at(O::Literal, "total = «0»", 0, "number_literal", None, "property_declaration", R::Value, Some(6)),
    /* 9 */ at(O::Assign, "cfg.limit = n", 0, "assignment", None, "block", R::Other, Some(5)),
    /* 10 */ at(O::Member, "cfg.limit", 0, "navigation_expression", Some("left"), "assignment", R::Target, Some(9)),
    /* 11 */ at(O::Name, "«cfg».limit", 0, "identifier", None, "navigation_expression", R::Receiver, Some(10)),
    /* 12 */ at(O::Name, "cfg.«limit»", 0, "identifier", None, "navigation_expression", R::Property, Some(10)),
    /* 13 */ at(O::Name, "limit = «n»", 0, "identifier", Some("right"), "assignment", R::Value, Some(9)),
    /* 14 */ at(O::Assign, "val note = \"add(9)\"", 0, "property_declaration", None, "block", R::Other, Some(5)),
    /* 15 */ at(O::Name, "val «note»", 0, "identifier", None, "variable_declaration", R::Target, Some(14)),
    /* 16 */ at(O::Literal, "\"add(9)\"", 0, "string_literal", None, "property_declaration", R::Value, Some(14)),
    /* 17 */ at(O::Conditional, "if (path == null) {…path.length)\n    }", 0, "if_expression", None, "block", R::Other, Some(5)),
    /* 18 */ gap(O::Unsupported, "path == null", 0, "binary_expression", Some("condition"), "if_expression", R::Test, Some(17)),
    /* 19 */ at(O::Block, "{\n        return 0\n    }", 0, "block", None, "if_expression", R::Then, Some(17)),
    /* 20 */ at(O::Return, "return 0", 0, "return_expression", None, "block", R::Other, Some(19)),
    /* 21 */ at(O::Literal, "return «0»", 0, "number_literal", None, "return_expression", R::Value, Some(20)),
    /* 22 */ at(O::Block, "{\n        total = add(total, path.length)\n    }", 0, "block", None, "if_expression", R::Else, Some(17)),
    /* 23 */ at(O::Assign, "total = add(total, path.length)", 0, "assignment", None, "block", R::Other, Some(22)),
    /* 24 */ at(O::Name, "«total» = add(total, path", 0, "identifier", Some("left"), "assignment", R::Target, Some(23)),
    /* 25 */ at(O::Call, "add(total, path.length)", 0, "call_expression", Some("right"), "assignment", R::Value, Some(23)),
    /* 26 */ at(O::Name, "«add»(total, path", 0, "identifier", None, "call_expression", R::Callee, Some(25)),
    /* 27 */ at(O::Arguments, "(total, path.length)", 0, "value_arguments", None, "call_expression", R::Arguments, Some(25)),
    /* 28 */ at(O::Name, "add(«total», path", 0, "identifier", None, "value_argument", R::Argument, Some(27)),
    /* 29 */ at(O::Member, "path.length", 0, "navigation_expression", None, "value_argument", R::Argument, Some(27)),
    /* 30 */ at(O::Name, "«path».length", 0, "identifier", None, "navigation_expression", R::Receiver, Some(29)),
    /* 31 */ at(O::Name, "path.«length»", 0, "identifier", None, "navigation_expression", R::Property, Some(29)),
    /* 32 */ at(O::Loop, "for (i in items) {…\n    }", 0, "for_statement", None, "block", R::Other, Some(5)),
    /* 33 */ at(O::Name, "for («i» in", 0, "identifier", None, "variable_declaration", R::Target, Some(32)),
    /* 34 */ at(O::Name, "in «items»)", 0, "identifier", None, "for_statement", R::Iterable, Some(32)),
    /* 35 */ at(O::Block, "{\n        total = add(total, inc(i))\n    }", 0, "block", None, "for_statement", R::Body, Some(32)),
    /* 36 */ at(O::Assign, "total = add(total, inc(i))", 0, "assignment", None, "block", R::Other, Some(35)),
    /* 37 */ at(O::Name, "«total» = add(total, inc", 0, "identifier", Some("left"), "assignment", R::Target, Some(36)),
    /* 38 */ at(O::Call, "add(total, inc(i))", 0, "call_expression", Some("right"), "assignment", R::Value, Some(36)),
    /* 39 */ at(O::Name, "«add»(total, inc", 0, "identifier", None, "call_expression", R::Callee, Some(38)),
    /* 40 */ at(O::Arguments, "(total, inc(i))", 0, "value_arguments", None, "call_expression", R::Arguments, Some(38)),
    /* 41 */ at(O::Name, "add(«total», inc", 0, "identifier", None, "value_argument", R::Argument, Some(40)),
    /* 42 */ at(O::Call, "inc(i)", 0, "call_expression", None, "value_argument", R::Argument, Some(40)),
    /* 43 */ at(O::Name, "«inc»(i)", 0, "identifier", None, "call_expression", R::Callee, Some(42)),
    /* 44 */ at(O::Arguments, "inc«(i)»", 0, "value_arguments", None, "call_expression", R::Arguments, Some(42)),
    /* 45 */ at(O::Name, "inc(«i»)", 0, "identifier", None, "value_argument", R::Argument, Some(44)),
    /* 46 */ at(O::Assign, "val size = path?.trim() ?: fallback(note)", 0, "property_declaration", None, "block", R::Other, Some(5)),
    /* 47 */ at(O::Name, "val «size»", 0, "identifier", None, "variable_declaration", R::Target, Some(46)),
    // The Elvis operator is unmodeled; both operands stay visible, undecided.
    /* 48 */ gap(O::Unsupported, "path?.trim() ?: fallback(note)", 0, "binary_expression", None, "property_declaration", R::Value, Some(46)),
    /* 49 */ at(O::Call, "path?.trim()", 0, "call_expression", Some("left"), "binary_expression", R::Other, Some(48)),
    // Safe navigation: the access is conditional, which is unmodeled.
    /* 50 */ gap(O::Member, "path?.trim", 0, "navigation_expression", None, "call_expression", R::Callee, Some(49)),
    /* 51 */ at(O::Name, "«path»?.trim", 0, "identifier", None, "navigation_expression", R::Receiver, Some(50)),
    /* 52 */ at(O::Name, "?.«trim»", 0, "identifier", None, "navigation_expression", R::Property, Some(50)),
    /* 53 */ at(O::Arguments, "trim«()»", 0, "value_arguments", None, "call_expression", R::Arguments, Some(49)),
    /* 54 */ at(O::Call, "fallback(note)", 0, "call_expression", Some("right"), "binary_expression", R::Other, Some(48)),
    /* 55 */ at(O::Name, "«fallback»(", 0, "identifier", None, "call_expression", R::Callee, Some(54)),
    /* 56 */ at(O::Arguments, "fallback«(note)»", 0, "value_arguments", None, "call_expression", R::Arguments, Some(54)),
    /* 57 */ at(O::Name, "fallback(«note»)", 0, "identifier", None, "value_argument", R::Argument, Some(56)),
    /* 58 */ at(O::Call, "log.info(note)", 0, "call_expression", None, "block", R::Other, Some(5)),
    /* 59 */ at(O::Member, "log.info", 0, "navigation_expression", None, "call_expression", R::Callee, Some(58)),
    /* 60 */ at(O::Name, "«log».info", 0, "identifier", None, "navigation_expression", R::Receiver, Some(59)),
    /* 61 */ at(O::Name, "log.«info»", 0, "identifier", None, "navigation_expression", R::Property, Some(59)),
    /* 62 */ at(O::Arguments, "info«(note)»", 0, "value_arguments", None, "call_expression", R::Arguments, Some(58)),
    /* 63 */ at(O::Name, "info(«note»)", 0, "identifier", None, "value_argument", R::Argument, Some(62)),
    // A trailing lambda after an argument list: the index reports only the
    // inner invocation, whose span stops before the lambda.
    /* 64 */ gap(O::Call, "items.fold(total) { acc, x -> add(acc, x) }", 0, "call_expression", None, "block", R::Other, Some(5)),
    /* 65 */ at(O::Call, "items.fold(total)", 0, "call_expression", None, "call_expression", R::Callee, Some(64)),
    /* 66 */ at(O::Member, "items.fold", 0, "navigation_expression", None, "call_expression", R::Callee, Some(65)),
    /* 67 */ at(O::Name, "«items».fold", 0, "identifier", None, "navigation_expression", R::Receiver, Some(66)),
    /* 68 */ at(O::Name, "items.«fold»", 0, "identifier", None, "navigation_expression", R::Property, Some(66)),
    /* 69 */ at(O::Arguments, "fold«(total)»", 0, "value_arguments", None, "call_expression", R::Arguments, Some(65)),
    /* 70 */ at(O::Name, "fold(«total»)", 0, "identifier", None, "value_argument", R::Argument, Some(69)),
    // Immediate owner is annotated_lambda under the outer call.
    /* 71 */ at(O::Function, "{ acc, x -> add(acc, x) }", 0, "lambda_literal", None, "annotated_lambda", R::Other, Some(64)),
    /* 72 */ at(O::Parameters, "{ «acc, x» ->", 0, "lambda_parameters", None, "lambda_literal", R::Other, Some(71)),
    /* 73 */ at(O::Name, "{ «acc», x ->", 0, "identifier", None, "variable_declaration", R::Parameter, Some(72)),
    /* 74 */ at(O::Call, "add(acc, x)", 0, "call_expression", None, "lambda_literal", R::Body, Some(71)),
    /* 75 */ at(O::Name, "«add»(acc", 0, "identifier", None, "call_expression", R::Callee, Some(74)),
    /* 76 */ at(O::Arguments, "(acc, x)", 0, "value_arguments", None, "call_expression", R::Arguments, Some(74)),
    /* 77 */ at(O::Name, "(«acc», x)", 0, "identifier", None, "value_argument", R::Argument, Some(76)),
    /* 78 */ at(O::Name, "(acc, «x»)", 0, "identifier", None, "value_argument", R::Argument, Some(76)),
    /* 79 */ at(O::Return, "return total", 0, "return_expression", None, "block", R::Other, Some(5)),
    /* 80 */ at(O::Name, "return «total»", 0, "identifier", None, "return_expression", R::Value, Some(79)),
];

#[rustfmt::skip]
const RUN_DEFS: &[Def] = &[
    Def { symbol: "run", disambiguator: 0, at: ("fun «run»(", 0), span: ("fun run(…\n}", 0) },
    Def { symbol: "run::<anon>", disambiguator: 0, at: ("{ acc, x -> add(acc, x) }", 0), span: ("{ acc, x -> add(acc, x) }", 0) },
];

#[rustfmt::skip]
const RUN_SITES: &[Site] = &[
    site("run", "add", 0, ("«add»(total, path", 0), ("add(total, path.length)", 0)),
    site("run", "add", 1, ("«add»(total, inc", 0), ("add(total, inc(i))", 0)),
    site("run", "inc", 0, ("«inc»(i)", 0), ("inc(i)", 0)),
    // Safe navigation keeps the static receiver as the qualifier.
    Site { qualifier: Some("path"), ..site("run", "trim", 0, ("?.«trim»", 0), ("path?.trim()", 0)) },
    site("run", "fallback", 0, ("«fallback»(", 0), ("fallback(note)", 0)),
    Site { qualifier: Some("log"), ..site("run", "info", 0, ("log.«info»", 0), ("log.info(note)", 0)) },
    Site { qualifier: Some("items"), ..site("run", "fold", 0, ("items.«fold»", 0), ("items.fold(total)", 0)) },
    site("run::<anon>", "add", 0, ("«add»(acc", 0), ("add(acc, x)", 0)),
];

const PICK: &str = "fun pick(fns: List<(Int) -> Int>): Int {
    val é = \"ü\"; mark(é)
    val g = make(inner(2))
    return fns[0](inner(1))
}
";

#[rustfmt::skip]
const PICK_OPS: &[Occ] = &[
    /* 0 */ at(O::Module, PICK, 0, "source_file", None, "", R::Other, None),
    /* 1 */ at(O::Function, "fun pick(…\n}", 0, "function_declaration", None, "source_file", R::Other, Some(0)),
    /* 2 */ at(O::Name, "pick", 0, "identifier", Some("name"), "function_declaration", R::Name, Some(1)),
    /* 3 */ at(O::Parameters, "(fns: List<(Int) -> Int>)", 0, "function_value_parameters", None, "function_declaration", R::Other, Some(1)),
    /* 4 */ at(O::Name, "(«fns»:", 0, "identifier", None, "parameter", R::Parameter, Some(3)),
    /* 5 */ at(O::Block, "{\n    val é…\n}", 0, "function_body", None, "function_declaration", R::Body, Some(1)),
    /* 6 */ at(O::Assign, "val é = \"ü\"", 0, "property_declaration", None, "block", R::Other, Some(5)),
    /* 7 */ at(O::Name, "val «é»", 0, "identifier", None, "variable_declaration", R::Target, Some(6)),
    /* 8 */ at(O::Literal, "\"ü\"", 0, "string_literal", None, "property_declaration", R::Value, Some(6)),
    /* 9 */ at(O::Call, "mark(é)", 0, "call_expression", None, "block", R::Other, Some(5)),
    /* 10 */ at(O::Name, "mark", 0, "identifier", None, "call_expression", R::Callee, Some(9)),
    /* 11 */ at(O::Arguments, "(é)", 0, "value_arguments", None, "call_expression", R::Arguments, Some(9)),
    /* 12 */ at(O::Name, "(«é»)", 0, "identifier", None, "value_argument", R::Argument, Some(11)),
    /* 13 */ at(O::Assign, "val g = make(inner(2))", 0, "property_declaration", None, "block", R::Other, Some(5)),
    /* 14 */ at(O::Name, "val «g»", 0, "identifier", None, "variable_declaration", R::Target, Some(13)),
    /* 15 */ at(O::Call, "make(inner(2))", 0, "call_expression", None, "property_declaration", R::Value, Some(13)),
    /* 16 */ at(O::Name, "make", 0, "identifier", None, "call_expression", R::Callee, Some(15)),
    /* 17 */ at(O::Arguments, "(inner(2))", 0, "value_arguments", None, "call_expression", R::Arguments, Some(15)),
    /* 18 */ at(O::Call, "inner(2)", 0, "call_expression", None, "value_argument", R::Argument, Some(17)),
    /* 19 */ at(O::Name, "inner", 0, "identifier", None, "call_expression", R::Callee, Some(18)),
    /* 20 */ at(O::Arguments, "(2)", 0, "value_arguments", None, "call_expression", R::Arguments, Some(18)),
    /* 21 */ at(O::Literal, "(«2»)", 0, "number_literal", None, "value_argument", R::Argument, Some(20)),
    /* 22 */ at(O::Return, "return fns[0](inner(1))", 0, "return_expression", None, "block", R::Other, Some(5)),
    /* 23 */ at(O::Call, "fns[0](inner(1))", 0, "call_expression", None, "return_expression", R::Value, Some(22)),
    /* 24 */ gap(O::Unsupported, "fns[0]", 0, "index_expression", None, "call_expression", R::Callee, Some(23)),
    /* 25 */ at(O::Arguments, "(inner(1))", 0, "value_arguments", None, "call_expression", R::Arguments, Some(23)),
    /* 26 */ at(O::Call, "inner(1)", 0, "call_expression", None, "value_argument", R::Argument, Some(25)),
    /* 27 */ at(O::Name, "inner", 1, "identifier", None, "call_expression", R::Callee, Some(26)),
    /* 28 */ at(O::Arguments, "(1)", 0, "value_arguments", None, "call_expression", R::Arguments, Some(26)),
    /* 29 */ at(O::Literal, "(«1»)", 0, "number_literal", None, "value_argument", R::Argument, Some(28)),
];

#[rustfmt::skip]
const PICK_SITES: &[Site] = &[
    site("pick", "mark", 0, ("mark", 0), ("mark(é)", 0)),
    site("pick", "make", 0, ("make", 0), ("make(inner(2))", 0)),
    site("pick", "inner", 0, ("inner", 0), ("inner(2)", 0)),
    // An indexed callee has no name; the site starts at the callee.
    Site { hint: "<dynamic>", name: None, ..site("pick", "", 0, ("fns[0]", 0), ("fns[0](inner(1))", 0)) },
    site("pick", "inner", 1, ("inner", 1), ("inner(1)", 0)),
];

#[rustfmt::skip]
const EDGES: &[Edge] = &[
    edge("function_declaration", &["name"], R::Name),
    edge("function_declaration", &["#*:function_body"], R::Body),
    edge("function_value_parameters", &["#*:parameter", "#0:identifier"], R::Parameter),
    edge("property_declaration", &["#0:variable_declaration", "#0:identifier"], R::Target),
    edge("property_declaration", &["#1"], R::Value),
    edge("assignment", &["left"], R::Target),
    edge("assignment", &["right"], R::Value),
    // Navigation has no fields: the receiver is first, the name second.
    edge("navigation_expression", &["#0"], R::Receiver),
    edge("navigation_expression", &["#1:identifier"], R::Property),
    edge("call_expression", &["#0"], R::Callee),
    edge("call_expression", &["#1:value_arguments"], R::Arguments),
    edge("value_arguments", &["#*:value_argument", "#0"], R::Argument),
    edge("if_expression", &["condition"], R::Test),
    edge("if_expression", &["#0:block"], R::Then),
    edge("if_expression", &["#1:block"], R::Else),
    edge("for_statement", &["#0:variable_declaration", "#0:identifier"], R::Target),
    edge("for_statement", &["#1"], R::Iterable),
    edge("for_statement", &["#2:block"], R::Body),
    edge("return_expression", &["#0"], R::Value),
    edge("lambda_literal", &["#*:call_expression"], R::Body),
    edge("lambda_parameters", &["#*:variable_declaration", "#0:identifier"], R::Parameter),
];

pub(super) static PROFILE: Profile = Profile {
    extension: "kt",
    id: "kotlin",
    version: "1.1.0",
    language: || tree_sitter_kotlin_ng::LANGUAGE.into(),
    records: &[
        Case {
            id: "kotlin-run",
            path: "svc/Demo.kt",
            source: RUN,
            ops: RUN_OPS,
            defs: RUN_DEFS,
            sites: RUN_SITES,
            pins: &[],
        },
        Case {
            id: "kotlin-pick",
            path: "svc/Dyn.kts",
            source: PICK,
            ops: PICK_OPS,
            defs: &[Def {
                symbol: "pick",
                disambiguator: 0,
                at: ("pick", 0),
                span: ("fun pick(…\n}", 0),
            }],
            sites: PICK_SITES,
            // Two-byte é and two-byte ü precede the call on this line.
            pins: &[
                Pin {
                    text: "mark(é)",
                    nth: 0,
                    line: 2,
                    column: 20,
                },
                Pin {
                    text: "(«é»)",
                    nth: 0,
                    line: 2,
                    column: 25,
                },
            ],
        },
    ],
    malformed: Neighbor {
        path: "svc/Bad.kt",
        source: "fun broken(x: Int {\n    mark(x)\n}\n",
    },
    missing_after: ("x: Int", 0),
    sibling: Neighbor {
        path: "lib/Other.kt",
        source: "fun other() {\n    mark(2)\n}\n",
    },
    shared: "mark",
    edges: EDGES,
    // Navigation has no receiver field; positional receivers are checked
    // locally in the wave 1 tests.
    receivers: &[],
};

/// The portable SQL text of the conformance corpus is a plain Kotlin string:
/// `$1` and `$2` are not templates, because a template needs an identifier
/// start or `{` after the `$`. Under the pinned grammar a template is an
/// `interpolation` node, opened by the anonymous `$` or `${` token.
///
/// Limitation of the pinned grammar, recorded and not relied on: in an
/// ordinary double-quoted string the short form `$name` is plain
/// `string_content`, exactly like `$1`. The tree therefore proves only that
/// no `${` template is present, and the short form is excluded by the lexical
/// rule instead.
#[test]
fn conformance_sql_has_no_template() {
    const SQL: &str = "\"UPDATE documents SET status = $1 WHERE id = $2\"";
    const NAMED: [&str; 1] = ["interpolation"];
    const TOKENS: [&str; 2] = ["$", "${"];
    let language: tree_sitter::Language = tree_sitter_kotlin_ng::LANGUAGE.into();
    for kind in NAMED {
        assert_ne!(language.id_for_node_kind(kind, true), 0, "{kind}");
    }
    for kind in TOKENS {
        assert_ne!(language.id_for_node_kind(kind, false), 0, "{kind}");
    }
    let templates = |n: tree_sitter::Node<'_>| -> Vec<String> {
        let mut out: Vec<String> = crate::all_nodes(n)
            .into_iter()
            .filter(|d| d.id() != n.id())
            .filter(|d| {
                (d.is_named() && NAMED.contains(&d.kind()))
                    || (!d.is_named() && TOKENS.contains(&d.kind()))
            })
            .map(|d| d.kind().to_owned())
            .collect();
        out.sort();
        out
    };
    // Kotlin's lexical rule: a `$` starts a template when an identifier start
    // or `{` follows it.
    let lexical = |text: &str| -> usize {
        let b = text.as_bytes();
        (0..b.len())
            .filter(|&i| b[i] == b'$')
            .filter(|&i| {
                b.get(i + 1)
                    .is_some_and(|c| *c == b'{' || *c == b'_' || c.is_ascii_alphabetic())
            })
            .count()
    };
    let only_string = |source: &str| {
        let tree = crate::parse(&language, source).unwrap();
        assert!(!tree.root_node().has_error(), "{source:?}");
        let strings: Vec<_> = crate::all_nodes(tree.root_node())
            .into_iter()
            .filter(|n| matches!(n.kind(), "string_literal" | "multiline_string_literal"))
            .map(|n| (n.kind().to_owned(), templates(n)))
            .collect();
        assert_eq!(strings.len(), 1, "{source:?}");
        strings.into_iter().next().unwrap()
    };

    // Positive controls: the braced template in an ordinary string and the
    // short template in a multi-line string appear under the named kinds.
    assert_eq!(
        only_string("fun f() { val s = \"a ${y} b\" }\n"),
        (
            "string_literal".to_owned(),
            vec!["${".to_owned(), "interpolation".to_owned()]
        )
    );
    let (kind, found) = only_string("fun f() { val s = \"\"\"a $x b\"\"\" }\n");
    assert_eq!(kind, "multiline_string_literal");
    assert!(found.contains(&"interpolation".to_owned()), "{found:?}");
    // The recorded limitation: the short form in an ordinary string has no
    // template node. If the grammar starts to report one, this fails and the
    // tree check above becomes sufficient on its own.
    assert_eq!(
        only_string("fun f() { val s = \"a $x b\" }\n"),
        ("string_literal".to_owned(), vec![])
    );
    // The lexical rule finds both template forms and ignores `$1`.
    assert_eq!(lexical("a $x ${y} $_z $1 $ $"), 3);
    assert_eq!(lexical(SQL), 0);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/conformance/kotlin/cases.kt");
    let source = std::fs::read_to_string(path).unwrap();
    let tree = crate::parse(&language, &source).unwrap();
    assert!(!tree.root_node().has_error());
    let sql: Vec<_> = crate::all_nodes(tree.root_node())
        .into_iter()
        .filter(|n| n.kind().ends_with("string_literal"))
        .filter(|n| source[n.byte_range()].contains("UPDATE documents"))
        .collect();
    assert_eq!(sql.len(), 4);
    assert_eq!(source.matches("UPDATE documents").count(), 4);
    for n in sql {
        let text = &source[n.byte_range()];
        assert_eq!(n.kind(), "string_literal");
        assert_eq!(text, SQL);
        assert_eq!(templates(n), Vec::<String>::new(), "{}", n.to_sexp());
        assert_eq!(lexical(text), 0, "{text}");
    }
}
