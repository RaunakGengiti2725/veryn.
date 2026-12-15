//! Syntax recognition does not imply function or call-site admission.
use veryn_core::{
    evidence::UnknownCause::{ParseError, UnsupportedConstruct},
    id::{ContentDigest, RepoPath},
};
use veryn_lang::{
    shared::{
        Kind, Role, adapter,
        lower::{Lowered, lower},
        map, validate_adapter,
    },
    universal::Grammar::{self, *},
};
const LANGS: [Grammar; 5] = [Scala, C, Cpp, Lua, Dart];
fn run(g: Grammar, src: &str) -> Lowered {
    lower(g, &RepoPath::new("test").unwrap(), src.as_bytes()).unwrap()
}

#[test]
fn wave2_tables_equal_admitted_set() {
    use Kind::*;
    for (g, module, call, args, member, callee, receiver, property) in [
        (
            Scala,
            "compilation_unit",
            "call_expression",
            "arguments",
            "field_expression",
            "function",
            "value",
            "field",
        ),
        (
            C,
            "translation_unit",
            "call_expression",
            "argument_list",
            "field_expression",
            "function",
            "argument",
            "field",
        ),
        (
            Cpp,
            "translation_unit",
            "call_expression",
            "argument_list",
            "field_expression",
            "function",
            "argument",
            "field",
        ),
        (
            Lua,
            "chunk",
            "function_call",
            "arguments",
            "dot_index_expression",
            "name",
            "table",
            "field",
        ),
        (
            Dart,
            "source_file",
            "call_expression",
            "arguments",
            "member_expression",
            "function",
            "object",
            "property",
        ),
    ] {
        let a = adapter(g).unwrap_or_else(|| panic!("{g:?}"));
        validate_adapter(a).unwrap();
        assert!(a.hooks.is_empty());
        let mut rows = vec![
            (module, Module),
            (call, Call),
            (args, Arguments),
            (member, Member),
            ("identifier", Name),
        ];
        if matches!(g, C | Cpp) {
            rows.push(("field_identifier", Name));
        }
        assert_eq!(a.rules.len(), rows.len());
        for (node, kind) in rows {
            let rule = a.rules.iter().find(|r| r.node == node).unwrap();
            assert_eq!(rule.kind, kind);
            let expected: &[(&str, Role, bool)] = match kind {
                Call => &[
                    (callee, Role::Callee, true),
                    ("arguments", Role::Arguments, true),
                ],
                Member => &[
                    (receiver, Role::Receiver, true),
                    (property, Role::Property, true),
                ],
                _ => &[],
            };
            assert_eq!(rule.fields, expected);
        }
    }
}

#[test]
fn wave2_top_level_shapes() {
    for g in LANGS {
        for src in ["run(x)", "a.run(x)"] {
            let u = run(g, src).inventory.mapped;
            if matches!(g, C | Cpp | Dart) {
                assert!(!u.complete);
                assert!(
                    u.unsupported
                        .iter()
                        .any(|x| x.cause == ParseError && x.span == (0..src.len())),
                    "{g:?}"
                );
                assert!(!u.operations.iter().any(|o| o.kind == Kind::Call));
                continue;
            }
            assert!(u.complete && u.unsupported.is_empty());
            let mut expected = vec![
                (Kind::Module, Role::Root, src),
                (Kind::Call, Role::Statement, src),
            ];
            if src.starts_with("a.") {
                expected.extend([
                    (Kind::Member, Role::Callee, "a.run"),
                    (Kind::Name, Role::Receiver, "a"),
                    (Kind::Name, Role::Property, "run"),
                ]);
            } else {
                expected.push((Kind::Name, Role::Callee, "run"));
            }
            expected.extend([
                (Kind::Arguments, Role::Arguments, "(x)"),
                (Kind::Name, Role::Argument, "x"),
            ]);
            assert_eq!(
                u.operations
                    .iter()
                    .filter(|o| o.kind != Kind::Trivia)
                    .map(|o| (o.kind, o.role, &src[o.span.clone()]))
                    .collect::<Vec<_>>(),
                expected,
                "{g:?}"
            );
        }
    }
}

#[test]
fn wave2_function_bodies_are_unsupported() {
    for g in LANGS {
        let src = match g {
            Scala => "def f(u:Int,x:Int) = { check(u,x); sink(x) }",
            Lua => "function f(u,x) check(u,x); sink(x) end",
            _ => "void f(int u,int x){check(u,x);sink(x);}",
        };
        let l = run(g, src);
        assert!(l.bodies.is_empty() && l.sites.iter().all(Option::is_none));
        assert_eq!(l.inventory.mapped.index.definitions.len(), 1);
        assert!(
            l.gaps.iter().any(|gap| gap.owner == Some(0)
                && gap.cause == UnsupportedConstruct
                && gap.location.offset < src.len()),
            "{g:?}"
        );
    }
}

#[test]
fn wave2_excluded_shapes_stay_gaps() {
    for (g, src, node) in [
        (Scala, "a check b", "compilation_unit"),
        (
            C,
            "#define CHECK(u,x) check(u,x)\nvoid f(){CHECK(u,x);}",
            "preproc_function_def",
        ),
        (Cpp, "void f(){ns::check(u,x);}", "qualified_identifier"),
        (Cpp, "void f(){check<T>(u,x);}", "template_function"),
        (Lua, "a:check(x)", "method_index_expression"),
        (
            Dart,
            "void f(){a?.check(x);}",
            "null_aware_member_expression",
        ),
        (Dart, "void f(){a..check(x);}", "source_file"),
    ] {
        let l = run(g, src);
        let u = &l.inventory.mapped;
        assert!(
            u.unsupported
                .iter()
                .any(|x| x.cause == UnsupportedConstruct && x.syntax == node),
            "{src} {:?}",
            u.unsupported
        );
        assert!(
            l.sites.iter().all(Option::is_none) && l.bodies.is_empty(),
            "{src}"
        );
        assert!(
            l.gaps.iter().any(|gap| gap.cause == UnsupportedConstruct),
            "{src}"
        );
        assert!(
            !u.operations.iter().any(|op| op.role == Role::Callee
                && matches!(op.kind, Kind::Name | Kind::Member)
                && !(g == C && &src[op.span.clone()] == "CHECK")),
            "{src}"
        );
    }
}

#[test]
fn wave2_parse_error_is_not_mapped() {
    for g in LANGS.into_iter().chain([Elixir, Bash]) {
        let u = run(g, "check(").inventory.mapped;
        assert!(
            !u.complete && u.unsupported.iter().any(|x| x.cause == ParseError),
            "{g:?}"
        );
        assert!(!u.operations.iter().any(|o| o.kind == Kind::Call));
    }
}

const BASELINE_CASES: [&str; 6] = [
    "if (check(user,ws)) {sink(ws.id)} else {fallback()}",
    "function f(x){const g=()=>x;try{return g()}finally{done()}}",
    "def f(x):\n try:\n  return check(x)\n except Exception:\n  return x",
    "if check(user,ws):\n sink(ws.id)\nelse:\n return",
    "if x:\n",
    "",
];

fn baseline_pins(g: Grammar) -> String {
    let p = RepoPath::new("test").unwrap();
    BASELINE_CASES
        .iter()
        .map(|src| {
            format!(
                "PIN {g:?} {:?} {:?}\n",
                map(g, &p, src.as_bytes()),
                lower(g, &p, src.as_bytes())
            )
        })
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn wave2_baseline_digests_unchanged() {
    for (g, expected) in [
        (
            Grammar::Typescript,
            "fc577c240f6094cf21c6482704358310bf617696b8c19fb5782fecc2d7cf59a2",
        ),
        (
            Grammar::Tsx,
            "070b135bfde8863d7289505305340e0a400ef6083e8f07cb7bed1d04fb28a994",
        ),
        (
            Grammar::Python,
            "da69d1cafdd5ee285d7037b8505ece74d8de2caced0ec4c3327390a0717eee7c",
        ),
    ] {
        let pins = baseline_pins(g);
        assert_eq!(pins.lines().count(), BASELINE_CASES.len(), "{g:?}");
        assert_eq!(
            hex(ContentDigest::of_bytes(pins.as_bytes()).as_bytes()),
            expected,
            "{g:?}"
        );
    }
}

#[test]
fn call_free_tables_equal_admitted_set() {
    use Kind::*;
    for (g, rows) in [
        (Bash, &[("program", Module), ("comment", Trivia)][..]),
        (
            Elixir,
            &[
                ("source", Module),
                ("comment", Trivia),
                ("arguments", Arguments),
                ("identifier", Name),
            ][..],
        ),
    ] {
        let a = adapter(g).unwrap_or_else(|| panic!("{g:?}"));
        validate_adapter(a).unwrap();
        assert!(a.hooks.is_empty());
        assert_eq!(a.rules.len(), rows.len());
        for &(node, kind) in rows {
            assert!(
                a.rules
                    .iter()
                    .any(|r| r.node == node && r.kind == kind && r.fields.is_empty())
            );
        }
    }
}

fn assert_no_call(g: Grammar, src: &str) {
    let l = run(g, src);
    let u = &l.inventory.mapped;
    assert!(u.index.complete && !u.complete, "{src}");
    assert!(
        !u.operations
            .iter()
            .any(|o| o.kind == Kind::Call || o.role == Role::Callee)
    );
    assert!(l.bodies.is_empty() && l.sites.iter().all(Option::is_none));
    assert!(
        l.gaps
            .iter()
            .any(|gap| gap.cause == UnsupportedConstruct && gap.location.offset < src.len()),
        "{src}"
    );
}
#[test]
fn elixir_definitions_are_not_calls() {
    for src in [
        "def check(u, x) do x end",
        "defmodule M do def check(u,x) do x end end",
        "if check(u, x) do sink(x) end",
        "case u do\n true -> sink(x)\nend",
        "check(u, x)",
    ] {
        assert_no_call(Elixir, src);
    }
}
#[test]
fn bash_commands_are_not_calls() {
    for src in [
        r#"check "$u" "$x" && sink "$x""#,
        r#"function f { sink "$x"; }"#,
        r#"x=$(check "$u")"#,
    ] {
        assert_no_call(Bash, src);
    }
}

#[test]
fn swift_table_is_syntax_only() {
    assert!(adapter(Swift).is_some());
    let a = adapter(Swift).unwrap();
    validate_adapter(a).unwrap();
    assert_eq!(a.grammar, Swift);
    assert_eq!(a.version, veryn_lang::shared::VERSION);
    assert!(a.hooks.is_empty());
    assert_eq!(a.rules.len(), 3);
    for (node, kind) in [
        ("source_file", Kind::Module),
        ("comment", Kind::Trivia),
        ("multiline_comment", Kind::Trivia),
    ] {
        assert!(
            a.rules
                .iter()
                .any(|r| r.node == node && r.kind == kind && r.fields.is_empty())
        );
    }
}
#[test]
fn swift_calls_stay_unmapped() {
    for src in [
        "run()",
        "a.f(x)",
        "f(g(x))",
        "a?.f(x)",
        "f { x in x }",
        "func f(_ x: Int) { sink(x) }",
        "#if DEBUG\nf(x)\n#endif\n",
    ] {
        let l = run(Swift, src);
        let u = &l.inventory.mapped;
        // The index explicitly records a conditional region as unsupported.
        if src.starts_with("#if") {
            assert!(!u.index.complete);
            let [gap] = u.index.diagnostics.as_slice() else {
                panic!("{:?}", u.index.diagnostics)
            };
            assert_eq!(gap.cause, UnsupportedConstruct);
            assert_eq!(gap.location.offset, 0);
        } else {
            assert!(u.index.complete, "{src}");
        }
        assert!(!u.complete);
        assert!(
            u.unsupported
                .iter()
                .all(|gap| gap.cause == UnsupportedConstruct)
        );
        assert!(
            u.unsupported
                .iter()
                .any(|gap| gap.cause == UnsupportedConstruct
                    && gap.location.offset < src.len()
                    && !gap.span.is_empty()
                    && gap.span.end <= src.len()),
            "{src}"
        );
        assert!(!u.operations.iter().any(|o| matches!(
            o.kind,
            Kind::Call | Kind::Function | Kind::Member
        ) || o.role == Role::Callee));
        assert!(
            l.bodies.is_empty()
                && l.sites.iter().all(Option::is_none)
                && l.optional_calls.is_empty()
        );
    }
}
#[test]
fn swift_malformed_keeps_parse_error() {
    let l = run(Swift, "check(");
    let u = &l.inventory.mapped;
    assert!(!u.index.complete && !u.complete);
    assert!(u.unsupported.iter().any(|gap| gap.cause == ParseError));
    assert!(l.bodies.is_empty() && l.sites.iter().all(Option::is_none));
}
#[test]
fn swift_comments_are_trivia() {
    for src in ["// check(x)", "/* sink(x) */"] {
        let u = run(Swift, src).inventory.mapped;
        assert!(
            u.index.complete && u.complete && u.unsupported.is_empty(),
            "{u:?}"
        );
        assert!(
            u.operations
                .iter()
                .any(|o| o.kind == Kind::Trivia && o.span == (0..src.len()))
        );
    }
}
