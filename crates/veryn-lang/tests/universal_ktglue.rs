use std::ops::Range;
use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SemanticKey, SiteKey, SiteKind},
};
use veryn_lang::{
    shared::map_batch,
    universal::{
        Call, Definition, Diagnostic, Grammar, Location, MAX_DEPTH, SyntaxIndex, index, index_batch,
    },
};

const KT: &str = "src/a.kt";
type Valid = (&'static str, &'static str, usize, &'static [&'static str]);

const fn loc(offset: usize, line: usize, column: usize) -> Location {
    Location {
        offset,
        line,
        column,
    }
}

fn reject(name: &str, src: &str) {
    let path = RepoPath::new(KT).unwrap();
    let file = (Grammar::Kotlin, &path, src.as_bytes());
    assert_eq!(
        index(file.0, file.1, file.2),
        Err(UnknownCause::ParseError),
        "{name}"
    );
    assert_eq!(
        map_batch(&[file]),
        [Err(UnknownCause::ParseError)],
        "{name}"
    );
}

#[test]
fn ktglue_rejects_comment_glue() {
    // The old repro index put `a` at (14, 2:5) and a phantom `x` at (32, 3:15).
    for &(name, src) in GLUED {
        reject(name, src);
    }
}

#[test]
fn ktglue_rejects_recovered_glue() {
    for &(name, src) in RECOVERED {
        reject(name, src);
    }
}

#[test]
fn ktglue_accepted_over_reports() {
    for &(name, src) in OVER_REPORTS {
        reject(name, src);
    }
}

/// The shared route activates exactly these wave-1 grammars.
const WAVE1_ACTIVE: [Grammar; 6] = [
    Grammar::Go,
    Grammar::Java,
    Grammar::Csharp,
    Grammar::Javascript,
    Grammar::Php,
    Grammar::Ruby,
];

fn mapped(name: &str, grammar: Grammar, path: &RepoPath, src: &str) -> SyntaxIndex {
    let result =
        index(grammar, path, src.as_bytes()).unwrap_or_else(|err| panic!("{name}: {err:?}"));
    let unit = map_batch(&[(grammar, path, src.as_bytes())])
        .pop()
        .unwrap()
        .unwrap();
    assert_eq!(unit.index, result, "{src}");
    if WAVE1_ACTIVE.contains(&grammar) {
        // Activated wave-1 control grammars have shared mapping rules.
        assert!(unit.mapping_version.is_some(), "{src}");
        // Measured: the Java control declares a field, which stays unmapped.
        assert!(!unit.complete, "{src}");
    } else if matches!(grammar, Grammar::Kotlin | Grammar::Scala) {
        // Each has only its legacy-admitted rules (module, call, arguments,
        // name, member). Measured: every example here declares a function or
        // other unmapped node, so the mapping stays incomplete.
        assert!(unit.mapping_version.is_some(), "{src}");
        assert!(!unit.complete, "{src}");
    } else if grammar == Grammar::Rust {
        // Rust has only its admitted rules. Measured: every example here
        // declares a function, which falls back to the root: no operations
        // and one UnsupportedConstruct, while the universal index keeps the
        // definition and both calls.
        assert!(unit.mapping_version.is_some(), "{src}");
        assert!(!unit.complete, "{src}");
        assert!(unit.operations.is_empty(), "{src}");
        assert_eq!(unit.unsupported.len(), 1, "{src}");
        assert_eq!(
            unit.unsupported[0].cause,
            UnknownCause::UnsupportedConstruct,
            "{src}"
        );
        assert_eq!(result.definitions.len(), 1, "{src}");
        assert_eq!(
            result
                .calls
                .iter()
                .map(|c| c.span.start)
                .collect::<Vec<_>>(),
            [21, 43],
            "{src}"
        );
    } else {
        // Swift maps only the module and comments, leaving the function incomplete.
        assert_eq!(grammar, Grammar::Swift);
        assert_eq!(unit.mapping_version, Some("1"), "{src}");
        assert!(!unit.complete, "{src}");
    }
    result
}

#[test]
fn ktglue_accepts_valid() {
    let path = RepoPath::new(KT).unwrap();
    for &(name, src, defs, calls) in VALID {
        let i = mapped(name, Grammar::Kotlin, &path, src);
        assert!(i.complete && i.diagnostics.is_empty(), "{name}: {i:?}");
        assert_eq!(i.definitions.len(), defs, "{name}");
        let actual: Vec<_> = i.calls.iter().map(|c| c.name.as_deref().unwrap()).collect();
        assert_eq!(actual, calls, "{name}");
        let locations: &[Location] = match name {
            "own_line" => &[loc(4, 1, 5), loc(14, 2, 5), loc(43, 4, 14)],
            "else" => &[loc(4, 1, 5), loc(23, 2, 14), loc(48, 3, 20)],
            "dot_tail" => &[loc(4, 1, 5), loc(14, 2, 5), loc(37, 3, 17)],
            "getter" => &[],
            _ => continue,
        };
        let actual = i
            .definitions
            .iter()
            .map(|d| &d.location)
            .chain(i.calls.iter().map(|c| &c.location));
        assert!(actual.eq(locations), "{name}: {i:?}");
    }
}

struct Pin {
    name: &'static str,
    grammar: Grammar,
    src: &'static str,
    complete: bool,
    defs: &'static [(&'static str, Location, Range<usize>)],
    calls: &'static [(&'static str, &'static str, Location)],
    error: Option<Location>,
}

fn check_pin(pin: &Pin) {
    let path = RepoPath::new(if pin.grammar == Grammar::Kotlin {
        KT
    } else {
        pin.name
    })
    .unwrap();
    let key = |name: &str| SemanticKey::new(path.clone(), name, 0).unwrap();
    let expected = SyntaxIndex {
        suppressed_calls: match pin.name {
            "init_val" => Some(("<module>", loc(21, 2, 12))),
            "not" | "string" => Some(("<module>", loc(14, 2, 5))),
            "src/a.swift" => Some(("f", loc(15, 2, 5))),
            _ => None,
        }
        .into_iter()
        .map(|(owner, location)| veryn_lang::universal::SuppressedCall {
            cause: UnknownCause::ParseError,
            call: Call {
                key: SiteKey::new(key(owner), SiteKind::Call, "a", 0),
                name: Some("a".into()),
                qualifier: None,
                span: location.offset..location.offset + 3,
                location,
            },
        })
        .collect(),
        grammar: pin.grammar,
        module: key("<module>"),
        complete: pin.complete,
        definitions: pin
            .defs
            .iter()
            .map(|(name, location, span)| Definition {
                key: key(name),
                location: location.clone(),
                span: span.clone(),
            })
            .collect(),
        calls: pin
            .calls
            .iter()
            .map(|(owner, name, location)| Call {
                key: SiteKey::new(key(owner), SiteKind::Call, *name, 0),
                name: Some((*name).into()),
                qualifier: None,
                location: location.clone(),
                span: location.offset..location.offset + name.len() + 2,
            })
            .collect(),
        diagnostics: pin
            .error
            .iter()
            .map(|location| Diagnostic {
                cause: UnknownCause::ParseError,
                location: location.clone(),
            })
            .collect(),
    };
    assert_eq!(
        mapped(pin.name, pin.grammar, &path, pin.src),
        expected,
        "{}",
        pin.name
    );
}

#[test]
fn ktglue_honest_errors_unchanged() {
    for pin in HONEST {
        check_pin(pin);
    }
}

#[test]
fn ktglue_batch_and_other_grammars() {
    for pin in OTHER {
        check_pin(pin);
    }
    let kt = RepoPath::new(KT).unwrap();
    let py = RepoPath::new("src/a.py").unwrap();
    let java = RepoPath::new("src/A.java").unwrap();
    let mut files: Vec<_> = GLUED
        .iter()
        .chain(RECOVERED)
        .chain(OVER_REPORTS)
        .map(|row| row.1)
        .chain(HONEST.iter().map(|row| row.src))
        .chain(VALID.iter().map(|row| row.1))
        .map(|src| (Grammar::Kotlin, &kt, src.as_bytes()))
        .collect();
    files.insert(1, (Grammar::Python, &py, b"def f(): pass\n"));
    files.push((Grammar::Java, &java, b"class A {}\n"));
    let expected: Vec<_> = files.iter().map(|&(g, p, b)| index(g, p, b)).collect();
    assert!(expected[1].as_ref().unwrap().complete);
    assert!(expected.last().unwrap().as_ref().unwrap().complete);
    assert_eq!(index_batch(&files), expected);
}

#[test]
fn ktglue_deep_input() {
    let depth = MAX_DEPTH - 10;
    let value = format!("val v = {}1{}", "(".repeat(depth), ")".repeat(depth));
    let i = mapped(
        "deep_ok",
        Grammar::Kotlin,
        &RepoPath::new(KT).unwrap(),
        &format!("{value}\n"),
    );
    assert!(
        i.complete && i.diagnostics.is_empty() && i.calls.is_empty() && i.definitions.is_empty()
    );
    reject(
        "deep",
        &format!("fun f() {{\n    {value}\n    /* */ -b()\n}}\n"),
    );
}
const GLUED: &[(&str, &str)] = &[
    ("repro", "fun f() {\n    a()\n    /* */ if (x) {}\n}\n"),
    (
        "if_body",
        "fun f() {\n    a()\n    /* x */ if (x) { b() }\n}\n",
    ),
    (
        "while",
        "fun f() {\n    a()\n    /* x */ while (x) { b() }\n}\n",
    ),
    (
        "for",
        "fun f() {\n    a()\n    /* x */ for (i in xs) { b() }\n}\n",
    ),
    (
        "do",
        "fun f() {\n    a()\n    /* x */ do { b() } while (x)\n}\n",
    ),
    (
        "try",
        "fun f() {\n    a()\n    /* x */ try { b() } finally { c() }\n}\n",
    ),
    ("throw", "fun f() {\n    a()\n    /* x */ throw E()\n}\n"),
    (
        "val_prev",
        "fun f() {\n    val z = 1\n    /* x */ if (true) { b() }\n}\n",
    ),
    (
        "val_after",
        "fun f() {\n    a()\n    /* x */ val y = b()\n}\n",
    ),
    (
        "var_after",
        "fun f() {\n    a()\n    /* x */ var y = b()\n}\n",
    ),
    (
        "class_fun",
        "class C {\n    val p = 1\n    /** d */ fun g() { b() }\n}\n",
    ),
    ("top_fun", "val p = 1\n/** d */ fun g() { b() }\n"),
    ("top_fun_call", "val p = a()\n/* x */ fun g() { b() }\n"),
    (
        "top_class",
        "val p = 1\n/** d */ class D { fun g() { b() } }\n",
    ),
    (
        "top_obj",
        "val p = 1\n/** d */ object O { fun g() { b() } }\n",
    ),
    ("minus", "fun f() {\n    val z = a()\n    /* */ -b()\n}\n"),
    ("paren", "fun f() {\n    a()\n    /* */ (x)\n}\n"),
    ("index", "fun f() {\n    val z = a\n    /* */ [1]\n}\n"),
    (
        "lambda_arg",
        "fun f() {\n    val g = h\n    /* */ { b() }\n}\n",
    ),
    ("ref", "fun f() {\n    a()\n    /* */ ::b\n}\n"),
    (
        "prev_type",
        "fun f() {\n    val x: List<Int> = l\n    /* */ -b()\n}\n",
    ),
    (
        "prev_gt",
        "fun f() {\n    val x = a > c\n    /* */ if (x) { b() }\n}\n",
    ),
    (
        "nested_lambda",
        "fun f() {\n    run {\n        a()\n        /* x */ if (x) { b() }\n    }\n}\n",
    ),
    (
        "kdoc",
        "fun f() {\n    a()\n    /** d */ if (x) { b() }\n}\n",
    ),
    (
        "two_comments",
        "fun f() {\n    a()\n    /* x */ /* y */ if (x) { b() }\n}\n",
    ),
    (
        "ml_comment",
        "fun f() {\n    a()\n    /* x\n    y */ if (x) { b() }\n}\n",
    ),
    (
        "after_brace",
        "fun f() {\n    if (y) { a() }\n    /* x */ if (x) { b() }\n}\n",
    ),
    ("tab", "fun f() {\n\ta()\n\t/* */ if (x) {}\n}\n"),
    (
        "ml_from_prev",
        "fun f() {\n    a() /* x\n */ if (x) { b() }\n}\n",
    ),
    (
        "lam_mlprev",
        "fun f() {\n    val g = h /* x\n */ { b() }\n}\n",
    ),
    ("minus_mlprev", "fun f() {\n    a() /* x\n */ -b()\n}\n"),
    (
        "form_feed",
        "fun f() {\n    a()\n\u{c}    /* x */ if (x) { b() }\n}\n",
    ),
    (
        "ff_minus",
        "fun f() {\n    val z = a()\n\u{c}    /* x */ -b()\n}\n",
    ),
    (
        "lone_cr",
        "fun f() {\r    val z = a()\r    /* x */ -b()\r}\r",
    ),
    (
        "crlf",
        "fun f() {\r\n    a()\r\n    /* x */ if (x) { b() }\r\n}\r\n",
    ),
    ("one_line_kw", "fun f() {\n    a() if (x) { b() }\n}\n"),
    (
        "one_line_while",
        "fun f() {\n    a() while (x) { b() }\n}\n",
    ),
];

const RECOVERED: &[(&str, &str)] = &[
    (
        "when",
        "fun f() {\n    a()\n    /* x */ when (k) { 1 -> b() }\n}\n",
    ),
    ("assign", "fun f() {\n    a()\n    /* */ x = b()\n}\n"),
    ("preinc", "fun f() {\n    a()\n    /* */ ++i\n}\n"),
    ("this_call", "fun f() {\n    a()\n    /* */ this.b()\n}\n"),
    ("super_call", "fun f() {\n    a()\n    /* */ super.b()\n}\n"),
    ("obj", "fun f() {\n    a()\n    /* */ object : X {}\n}\n"),
    (
        "ann_kdoc_obj",
        "@Ann\n/** d */\nobject O { fun g() { b() } }\n",
    ),
];

const OVER_REPORTS: &[(&str, &str)] = &[
    // Valid Kotlin; reject conservatively because the comment precedes a continuation.
    ("chain", "fun f() {\n    foo()\n        /* c */ .bar()\n}\n"),
    // Valid Kotlin; reject conservatively because the comment precedes a continuation.
    (
        "safe_chain",
        "fun f() {\n    foo()\n        /* c */ ?.bar()\n}\n",
    ),
    // Valid Kotlin; reject conservatively because the comment precedes a continuation.
    (
        "elvis",
        "fun f() {\n    val y = a()\n        /* c */ ?: b()\n}\n",
    ),
    // Valid Kotlin; reject conservatively because the comment precedes a continuation.
    (
        "and_lead",
        "fun f() {\n    val y = a()\n        /* c */ && b()\n}\n",
    ),
    // Valid Kotlin; reject conservatively because the comment precedes a continuation.
    (
        "or_lead",
        "fun f() {\n    val y = a()\n        /* c */ || b()\n}\n",
    ),
];

const VALID: &[Valid] = &[
    (
        "no_comment",
        "fun f() {\n    a()\n    if (x) { b() }\n}\n",
        1,
        &["a", "b"],
    ),
    (
        "own_line",
        "fun f() {\n    a()\n    /* x */\n    if (x) { b() }\n}\n",
        1,
        &["a", "b"],
    ),
    (
        "line_comment",
        "fun f() {\n    a()\n    // x\n    if (x) { b() }\n}\n",
        1,
        &["a", "b"],
    ),
    (
        "semicolon",
        "fun f() {\n    a();\n    /* x */ if (x) { b() }\n}\n",
        1,
        &["a", "b"],
    ),
    (
        "trailing_prev",
        "fun f() {\n    a() /* c */\n    if (x) { b() }\n}\n",
        1,
        &["a", "b"],
    ),
    (
        "first_in_body",
        "fun f() {\n    /* x */ if (x) { b() }\n}\n",
        1,
        &["b"],
    ),
    ("first_in_file", "/** d */ fun g() { b() }\n", 1, &["b"]),
    (
        "class_first",
        "class C {\n    /** d */ fun g() { b() }\n}\n",
        1,
        &["b"],
    ),
    (
        "args",
        "fun f() {\n    a(\n        /* x */ u,\n        /* y */ v\n    )\n}\n",
        1,
        &["a"],
    ),
    (
        "when_entries",
        "fun f(k: Int) {\n    when (k) {\n        1 -> a()\n        /* x */ 2 -> b()\n    }\n}\n",
        1,
        &["a", "b"],
    ),
    (
        "when_else",
        "fun f(k: Int) {\n    when {\n        k > 1 -> a()\n        /* c */ else -> b()\n    }\n}\n",
        1,
        &["a", "b"],
    ),
    ("enum", "enum class E {\n    A,\n    /* x */ B\n}\n", 0, &[]),
    (
        "enum_comma",
        "enum class E {\n    A\n    /* x */ , B\n}\n",
        0,
        &[],
    ),
    (
        "else",
        "fun f() {\n    if (x) { a() }\n    /* x */ else { b() }\n}\n",
        1,
        &["a", "b"],
    ),
    (
        "if_body",
        "fun f() {\n    if (x)\n        /* x */ a()\n}\n",
        1,
        &["a"],
    ),
    (
        "annotation",
        "@Deprecated(\"x\")\n/** d */ fun g() { b() }\n",
        1,
        &["b"],
    ),
    (
        "ann_kdoc_class",
        "@Serializable\n/** d */\nclass C(val a: Int)\n",
        0,
        &[],
    ),
    (
        "getter",
        "class C {\n    val x: Int\n        /* c */ get() = 1\n}\n",
        0,
        &[],
    ),
    (
        "setter",
        "class C {\n    var x: Int = 0\n        /* c */ set(v) { field = v }\n}\n",
        0,
        &[],
    ),
    (
        "catch",
        "fun f() {\n    try { a() }\n    /* c */ catch (e: E) { b() }\n}\n",
        1,
        &["a", "b"],
    ),
    (
        "finally",
        "fun f() {\n    try { a() }\n    /* c */ finally { b() }\n}\n",
        1,
        &["a", "b"],
    ),
    (
        "and_tail",
        "fun f() {\n    val y = a() &&\n        /* c */ b()\n}\n",
        1,
        &["a", "b"],
    ),
    (
        "dot_tail",
        "fun f() {\n    foo().\n        /* c */ bar()\n}\n",
        1,
        &["foo", "bar"],
    ),
    (
        "cond",
        "fun f() {\n    if (a &&\n        /* c */ b) { c() }\n}\n",
        1,
        &["c"],
    ),
    (
        "sig",
        "fun g(\n    a: Int,\n    /* c */ b: Int\n) { h() }\n",
        1,
        &["h"],
    ),
    (
        "ctor_params",
        "class C(\n    val a: Int, // x\n    /* y */ val b: Int\n)\n",
        0,
        &[],
    ),
    ("fn_expr", "fun f() =\n    /* c */ b()\n", 1, &["b"]),
    (
        "midline_bin",
        "fun f() {\n    val y = a() /* c */ + b()\n}\n",
        1,
        &["a", "b"],
    ),
    (
        "midline_nav",
        "fun f() {\n    foo() /* c */ .bar()\n}\n",
        1,
        &["foo", "bar"],
    ),
    (
        "ml_trailing",
        "fun f() {\n    val y = a() /* x\n y */\n    b()\n}\n",
        1,
        &["a", "b"],
    ),
    (
        "ml_own",
        "fun f() {\n    a()\n    /* x\n y */\n    b()\n}\n",
        1,
        &["a", "b"],
    ),
    (
        "crlf_ok",
        "fun f() {\r\n    a()\r\n    /* x */\r\n    if (x) { b() }\r\n}\r\n",
        1,
        &["a", "b"],
    ),
    (
        "file_kdoc_two",
        "/** d */\nfun g() { b() }\n\n/** e */\nfun h() { c() }\n",
        2,
        &["b", "c"],
    ),
    (
        "class_two_kdoc",
        "class C {\n    /** d */\n    fun g() { b() }\n\n    /** e */\n    fun h() { c() }\n}\n",
        2,
        &["b", "c"],
    ),
    (
        "class_val_kdoc",
        "class C {\n    /** d */\n    val p = 1\n\n    /** e */\n    fun h() { c() }\n}\n",
        1,
        &["c"],
    ),
    (
        "import_kdoc_fun",
        "package p\n\nimport a.b\n\n/** d */\nfun g() { b() }\n",
        1,
        &["b"],
    ),
    (
        "import_comment",
        "package p\n\nimport a.b\n/* c */ import a.c\n\nfun g() { b() }\n",
        1,
        &["b"],
    ),
    // Alphanumeric infix calls are explicit call syntax and are recorded.
    (
        "infix_legit",
        "fun f(xs: List<Int>, x: Any) {\n    if (1 in xs) { a() }\n    val y = x as Int\n    val z = x is Int\n    val w = 1 until 3\n    val p = a to this\n    val q = b and true\n    val q2 = true and b\n    val q3 = x to null\n    val r = 1 !in xs\n}\n",
        1,
        &["a", "until", "to", "and", "and", "to"],
    ),
    (
        "backtick",
        "fun f() {\n    val p = a `if` b\n}\n",
        1,
        &["`if`"],
    ),
];

const HONEST: &[Pin] = &[
    Pin {
        name: "return",
        grammar: Grammar::Kotlin,
        src: "fun f() {\n    a()\n    /* x */ return\n}\n",
        complete: false,
        defs: &[("f", loc(4, 1, 5), 0..38)],
        calls: &[("f", "a", loc(14, 2, 5))],
        error: Some(loc(30, 3, 13)),
    },
    Pin {
        name: "plain_call",
        grammar: Grammar::Kotlin,
        src: "fun f() {\n    a()\n    /* x */ b()\n}\n",
        complete: false,
        defs: &[("f", loc(4, 1, 5), 0..35)],
        calls: &[("f", "a", loc(14, 2, 5))],
        error: Some(loc(30, 3, 13)),
    },
    Pin {
        name: "init_val",
        grammar: Grammar::Kotlin,
        src: "class C {\n    init { a() }\n    /* */ val q = b()\n}\n",
        complete: false,
        defs: &[],
        calls: &[("<module>", "b", loc(45, 3, 19))],
        error: Some(loc(14, 2, 5)),
    },
    Pin {
        name: "not",
        grammar: Grammar::Kotlin,
        src: "fun f() {\n    a()\n    /* */ !b()\n}\n",
        complete: false,
        defs: &[],
        calls: &[],
        error: Some(loc(0, 1, 1)),
    },
    Pin {
        name: "string",
        grammar: Grammar::Kotlin,
        src: "fun f() {\n    a()\n    /* */ \"s\"\n}\n",
        complete: false,
        defs: &[],
        calls: &[],
        error: Some(loc(0, 1, 1)),
    },
    Pin {
        name: "break",
        grammar: Grammar::Kotlin,
        src: "fun f() {\n    while (true) {\n        a()\n        /* */ break\n    }\n}\n",
        complete: false,
        defs: &[("f", loc(4, 1, 5), 0..68)],
        calls: &[("f", "a", loc(37, 3, 9))],
        error: Some(loc(55, 4, 15)),
    },
    Pin {
        name: "after_fun",
        grammar: Grammar::Kotlin,
        src: "fun h() { a() }\n/** d */ fun g() { b() }\n",
        complete: false,
        defs: &[("h", loc(4, 1, 5), 0..15), ("g", loc(29, 2, 14), 25..40)],
        calls: &[("h", "a", loc(10, 1, 11)), ("g", "b", loc(35, 2, 20))],
        error: Some(loc(0, 1, 1)),
    },
    Pin {
        name: "after_class",
        grammar: Grammar::Kotlin,
        src: "class C {\n    fun h() {}\n}\n/** d */ fun g() { b() }\n",
        complete: false,
        defs: &[("h", loc(18, 2, 9), 14..24), ("g", loc(40, 4, 14), 36..51)],
        calls: &[("g", "b", loc(46, 4, 20))],
        error: Some(loc(0, 1, 1)),
    },
];

const OTHER: &[Pin] = &[
    Pin {
        name: "src/A.java",
        grammar: Grammar::Java,
        src: "class C {\n    int x = a()\n        /* c */ + b();\n}\n",
        complete: true,
        defs: &[],
        calls: &[
            ("<module>", "a", loc(22, 2, 13)),
            ("<module>", "b", loc(44, 3, 19)),
        ],
        error: None,
    },
    Pin {
        name: "src/a.rs",
        grammar: Grammar::Rust,
        src: "fn f() {\n    let y = a()\n        /* c */ + b();\n}\n",
        complete: true,
        defs: &[("f", loc(3, 1, 4), 0..49)],
        calls: &[("f", "a", loc(21, 2, 13)), ("f", "b", loc(43, 3, 19))],
        error: None,
    },
    Pin {
        name: "src/a.swift",
        grammar: Grammar::Swift,
        src: "func f() {\n    a()\n    /* x */ if x { b() }\n}\n",
        complete: false,
        defs: &[("f", loc(5, 1, 6), 0..45)],
        calls: &[("f", "b", loc(38, 3, 20))],
        error: Some(loc(15, 2, 5)),
    },
    Pin {
        name: "src/a.scala",
        grammar: Grammar::Scala,
        src: "object O {\n  def f() = {\n    a()\n    /* x */ if (x) { b() }\n  }\n}\n",
        complete: true,
        defs: &[("f", loc(17, 2, 7), 13..63)],
        calls: &[("f", "a", loc(29, 3, 5)), ("f", "b", loc(54, 4, 22))],
        error: None,
    },
];
