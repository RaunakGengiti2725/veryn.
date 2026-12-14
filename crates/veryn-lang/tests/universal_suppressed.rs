use veryn_core::{
    evidence::UnknownCause::{ParseError, UnsupportedConstruct},
    id::{RepoPath, SiteKey, SiteKind},
};
use veryn_lang::universal::{
    Call,
    Grammar::{self, *},
    Location, SyntaxIndex, index,
};

fn read(g: Grammar, s: &str) -> SyntaxIndex {
    index(
        g,
        &RepoPath::new(&format!("case.{}", g.extensions()[0])).unwrap(),
        s.as_bytes(),
    )
    .unwrap()
}

#[test]
fn error_subtree_call_is_suppressed_not_indexed() {
    let s = "class C { companion object { fun m() { sink(1) } } }";
    let i = read(Kotlin, s);
    assert!(i.calls.is_empty());
    assert_eq!(i.suppressed_calls.len(), 1);
    let c = &i.suppressed_calls[0];
    assert_eq!(c.cause, ParseError);
    assert_eq!(c.call.key.function(), &i.module);
    assert_eq!(c.call.name.as_deref(), Some("sink"));
    assert_eq!(
        c.call.location,
        Location {
            offset: 39,
            line: 1,
            column: 40
        }
    );
}

#[test]
fn unsupported_role_call_is_suppressed() {
    for (s, cause) in [
        ("quote do\n sink(1)\nend", UnsupportedConstruct),
        ("quote do\n sink(1,,2)\nend", ParseError),
    ] {
        let i = read(Elixir, s);
        assert!(i.calls.is_empty());
        assert_eq!(i.suppressed_calls.len(), 1);
        assert_eq!(i.suppressed_calls[0].call.name.as_deref(), Some("sink"));
        assert_eq!(i.suppressed_calls[0].cause, cause);
    }
}

#[test]
fn kotlin_generic_call_is_suppressed() {
    for expr in ["sink<Int>(x)", "val y = sink<Int>(x)", "db.sink<Int>(x)"] {
        let s = format!("fun r(x: Int) {{ {expr} }}");
        let i = read(Kotlin, &s);
        assert!(i.calls.is_empty());
        assert_eq!(i.suppressed_calls.len(), 1);
        let c = &i.suppressed_calls[0];
        assert_eq!(c.cause, UnsupportedConstruct);
        assert_eq!(c.call.location.offset, s.find("sink").unwrap());
        assert_eq!(c.call.name.as_deref(), Some("sink"));
        assert_eq!(
            c.call.qualifier.as_deref(),
            expr.starts_with("db.").then_some("db")
        );
    }
}

#[test]
fn kotlin_comparison_is_not_a_call() {
    // Spacing cannot disambiguate this shape. Only a suppressed observation is safe.
    let i = read(Kotlin, "fun r() { a < b > (c) }");
    assert!(i.calls.is_empty());
    assert_eq!(i.suppressed_calls.len(), 1);
    assert_eq!(i.suppressed_calls[0].call.name.as_deref(), Some("a"));
    for e in ["x < y", "x < y > z", "x + y > (z)"] {
        let i = read(Kotlin, &format!("fun r() {{ {e} }}"));
        assert!(i.calls.is_empty() && i.suppressed_calls.is_empty());
    }
}

#[test]
fn go_generic_conversion_only() {
    let i = read(
        Go,
        "package p\nfunc f(){db.sink[int](inner()); int(x); []byte(x)}",
    );
    assert_eq!(i.suppressed_calls.len(), 1, "{i:?}");
    let c = &i.suppressed_calls[0];
    assert_eq!(c.call.qualifier.as_deref(), Some("db"));
    assert_eq!(c.call.name.as_deref(), Some("sink"));
    assert_eq!(c.cause, UnsupportedConstruct);
    assert!(i.calls.iter().any(|c| c.name.as_deref() == Some("inner")));
}

#[test]
fn ordinary_calls_unchanged() {
    for g in [Python, Javascript, Typescript, Kotlin] {
        let i = read(g, "sink(x)");
        assert_eq!(
            i.calls,
            [Call {
                key: SiteKey::new(i.module.clone(), SiteKind::Call, "sink", 0),
                name: Some("sink".into()),
                qualifier: None,
                location: Location {
                    offset: 0,
                    line: 1,
                    column: 1
                },
                span: 0..7
            }]
        );
        assert!(i.suppressed_calls.is_empty());
    }
    let i = read(Python, "sink(1,,2)\nsink(3)\n");
    assert_eq!(i.calls.len(), 1);
    assert_eq!(
        i.calls[0].key,
        SiteKey::new(i.module.clone(), SiteKind::Call, "sink", 0)
    );
    assert_eq!(
        i.suppressed_calls[0].call.key,
        SiteKey::new(i.module, SiteKind::Call, "sink", 1)
    );
}

#[test]
fn recovery_keeps_the_named_token_in_each_grammar() {
    for (g, s) in [
        (Bash, "sink $( )"),
        (C, "void f(){sink(1,,2);}"),
        (Cpp, "void f(){sink(1,,2);}"),
        (Csharp, "class A{void F(){sink(1,,2);}}"),
        (Dart, "void f(){sink(1 + );}"),
        (Elixir, "defmodule M do\n def f(x), do: sink(1,,2)\nend"),
        (Go, "package p\nfunc f(){sink(1,,2)}"),
        (Java, "class A{void f(){sink(1,,2);}}"),
        (Javascript, "function f(){sink(1 2);}"),
        (Kotlin, "fun f(){ sink(1,,2) }"),
        (Lua, "function f() sink(1,,2) end"),
        (Php, "<?php function f(){sink(1,,2);}"),
        (Python, "def f():\n    sink(1,,2)"),
        (Ruby, "def f\n sink(1,,2)\nend"),
        (Rust, "fn f(){sink(1,,2);}"),
        (Scala, "def f = { sink(1,,2) }"),
        (Swift, "func f(){ sink(1,,2) }"),
        (Tsx, "function f(){sink(1 2);}"),
        (Typescript, "function f(){sink(1 2);}"),
    ] {
        let i = read(g, s);
        let named = i
            .suppressed_calls
            .iter()
            .filter(|c| c.call.name.as_deref() == Some("sink"))
            .collect::<Vec<_>>();
        assert_eq!(named.len(), 1, "{i:?}");
        assert_eq!(named[0].cause, ParseError);
        assert_eq!(named[0].call.location.offset, s.find("sink").unwrap());
        assert!(!i.calls.iter().any(|c| c.name.as_deref() == Some("sink")));
    }
    let i = read(Elixir, "quote do\n def sink(x), do: x\nend");
    assert!(i.suppressed_calls.is_empty(), "{i:?}");
}
