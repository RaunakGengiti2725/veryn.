use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SemanticKey, SiteKey, SiteKind},
};
use veryn_lang::universal::{
    Grammar, MAX_BYTES, MAX_DEPTH, REGISTRY, SourceKind, classify, index, index_batch,
};
const CASES: &[(Grammar, &str, &str)] = &[
    (
        Grammar::Bash,
        "a.sh",
        r#"outer() { save; save; echo "fake()"; } # fake()"#,
    ),
    (
        Grammar::C,
        "a.c",
        r#"void outer(){save(); obj.save(); save; /* fake() */ }"#,
    ),
    (
        Grammar::Cpp,
        "a.cpp",
        r#"void outer(){save(); obj.save(); save; /* fake() */ }"#,
    ),
    (
        Grammar::Csharp,
        "a.cs",
        r#"class X { void outer(){save(); obj.save(); var s="fake()";} }"#,
    ),
    (
        Grammar::Dart,
        "a.dart",
        r#"void outer(){save(); obj.save(); var s="fake()";}"#,
    ),
    (
        Grammar::Elixir,
        "a.ex",
        r#"defmodule X do
 def outer() do
 save()
 Obj.save()
 "fake()"
 end
end"#,
    ),
    (
        Grammar::Go,
        "a.go",
        r#"package x
func outer(){save(); obj.save(); s := "fake()"}"#,
    ),
    (
        Grammar::Java,
        "a.java",
        r#"class X { void outer(){save(); obj.save(); String s="fake()";} }"#,
    ),
    (
        Grammar::Javascript,
        "a.js",
        r#"function outer(){save(); obj.save(); "fake()"; save;}"#,
    ),
    (
        Grammar::Kotlin,
        "a.kt",
        r#"fun outer(){save(); obj.save(); val s="fake()"}"#,
    ),
    (
        Grammar::Lua,
        "a.lua",
        r#"function outer() save(); obj.save(); local s="fake()" end"#,
    ),
    (
        Grammar::Php,
        "a.php",
        r#"<?php function outer(){save(); $obj->save(); "fake()";}"#,
    ),
    (
        Grammar::Python,
        "a.py",
        r#"def outer():
 save(); obj.save(); "fake()"; save"#,
    ),
    (
        Grammar::Ruby,
        "a.rb",
        r#"def outer()
 save(); obj.save(); "fake()"
end"#,
    ),
    (
        Grammar::Rust,
        "a.rs",
        r#"fn outer(){save(); obj.save(); "fake()"; save;}"#,
    ),
    (
        Grammar::Scala,
        "a.scala",
        r#"object X { def outer() = {save(); obj.save(); "fake()"} }"#,
    ),
    (
        Grammar::Swift,
        "a.swift",
        r#"func outer(){save(); obj.save(); let s="fake()"}"#,
    ),
    (
        Grammar::Tsx,
        "a.tsx",
        r#"function outer(){save(); obj.save(); return <div>fake()</div>;}"#,
    ),
    (
        Grammar::Typescript,
        "a.ts",
        r#"function outer(){save(); obj.save(); "fake()"; save;}"#,
    ),
];
fn path(s: &str) -> RepoPath {
    RepoPath::new(s).unwrap()
}
#[test]
fn all_grammars_use_real_syntax_and_physical_locations() {
    assert_eq!(REGISTRY.len(), 19);
    assert_eq!(REGISTRY, CASES.iter().map(|x| x.0).collect::<Vec<_>>());
    for &(g, p, s) in CASES {
        let p = path(p);
        assert_eq!(classify(&p), SourceKind::Grammar(g));
        let result = index(g, &p, s.as_bytes()).unwrap();
        assert!(result.complete, "{g:?} {result:?}");
        assert_eq!(result.definitions.len(), 1, "{g:?}");
        let owner = SemanticKey::new(p, "outer", 0).unwrap();
        assert_eq!(result.definitions[0].key, owner, "{g:?}");
        assert_eq!(
            result.calls.len(),
            if g == Grammar::Bash { 3 } else { 2 },
            "{g:?} {result:?}"
        );
        for (i, (offset, _)) in s.match_indices("save").take(2).enumerate() {
            let call = &result.calls[i];
            assert_eq!(
                call.key,
                SiteKey::new(owner.clone(), SiteKind::Call, "save", i as u32),
                "{g:?}"
            );
            assert_eq!(call.name.as_deref(), Some("save"));
            assert_eq!(call.location.offset, offset);
            let prefix = &s[..offset];
            assert_eq!(call.location.line, prefix.matches('\n').count() + 1);
            assert_eq!(
                call.location.column,
                prefix.rsplit('\n').next().unwrap().len() + 1
            );
            assert_eq!(
                call.qualifier.is_some(),
                i == 1 && g != Grammar::Bash,
                "{g:?}"
            );
            assert!(call.span.contains(&offset));
        }
    }
}

#[test]
fn registry_is_ordered_and_preserves_unknown_suffixes() {
    assert!(REGISTRY.windows(2).all(|p| p[0].id() < p[1].id()));
    for g in REGISTRY {
        for ext in g.extensions() {
            for spelling in [ext.to_string(), ext.to_ascii_uppercase()] {
                let expected = if matches!(spelling.as_str(), "C" | "H") {
                    Grammar::Cpp
                } else {
                    *g
                };
                assert_eq!(
                    classify(&path(&format!("dir.ts/a.{spelling}"))),
                    SourceKind::Grammar(expected)
                );
            }
        }
    }
    for name in ["index.d.ts", "index.D.MTS", "index.d.cts"] {
        assert_eq!(classify(&path(name)), SourceKind::Declaration);
    }
    assert_eq!(
        classify(&path("a.d.tsx")),
        SourceKind::Grammar(Grammar::Tsx)
    );
    assert_eq!(
        classify(&path("a/b.XyZ")),
        SourceKind::Unsupported(Some("XyZ".into()))
    );
    assert_eq!(
        classify(&path("a.py/script")),
        SourceKind::Unsupported(None)
    );
}
#[test]
fn each_parser_recovers_and_preserves_input_order() {
    let nesting = vec![b'('; MAX_DEPTH + 1];
    for &(g, p, s) in CASES {
        let p = path(p);
        let bad = if g == Grammar::Php {
            "<?php broken("
        } else {
            "broken("
        };
        let input = [
            (g, &p, bad.as_bytes()),
            (g, &p, &nesting[..]),
            (g, &p, s.as_bytes()),
        ];
        let a = index_batch(&input);
        let mut rev = input;
        rev.reverse();
        let b = index_batch(&rev);
        assert!(a.iter().eq(b.iter().rev()));
        let bad = a[0].as_ref().unwrap();
        assert!(!bad.complete, "{g:?}");
        assert_eq!(bad.diagnostics[0].cause, UnknownCause::ParseError);
        assert!(bad.calls.is_empty(), "{g:?} {bad:?}");
        assert_eq!(a[1], Err(UnknownCause::DepthCap));
        assert!(a[2].as_ref().unwrap().complete);
    }
}
#[test]
fn limits_and_encoding() {
    let p = path("a.py");
    assert!(
        index(Grammar::Python, &p, &vec![b' '; MAX_BYTES])
            .unwrap()
            .complete
    );
    assert_eq!(
        index(Grammar::Python, &p, &vec![b' '; MAX_BYTES + 1]),
        Err(UnknownCause::SkippedFile)
    );
    assert_eq!(
        index(Grammar::Python, &p, &[0xff]),
        Err(UnknownCause::SkippedFile)
    );
    let comment = format!("# {}", "(".repeat(MAX_DEPTH));
    assert!(
        index(Grammar::Python, &p, comment.as_bytes())
            .unwrap()
            .complete
    );
    assert_eq!(
        index(Grammar::Python, &p, format!("{comment}(").as_bytes()),
        Err(UnknownCause::DepthCap)
    );
    let deep = format!("{}x", "not ".repeat(MAX_DEPTH + 1));
    assert_eq!(
        index(Grammar::Python, &p, deep.as_bytes()),
        Err(UnknownCause::DepthCap)
    );
    assert_eq!(
        index(Grammar::Python, &p, "x\n".repeat(101_000).as_bytes()),
        Err(UnknownCause::BudgetExceeded)
    );
}
#[test]
fn distinct_owners_and_dynamic_calls() {
    let p = path("a.js");
    let s = "\u{feff}top();\r\nfunction f(){é.save(save()); save(); const x=()=>a[b](); const y=()=>save();}\r\nfunction f(){save();}";
    let result = index(Grammar::Javascript, &p, s.as_bytes()).unwrap();
    assert!(result.complete);
    let keys: Vec<_> = result
        .definitions
        .iter()
        .map(|d| (d.key.qualified_symbol(), d.key.disambiguator()))
        .collect();
    assert_eq!(
        keys,
        [("f", 0), ("f::<anon>", 0), ("f::<anon>", 1), ("f", 1)]
    );
    assert_eq!(result.calls.len(), 7);
    let c = &result.calls;
    assert_eq!(c[0].key.function(), &result.module);
    assert_eq!(c[0].location.column, 4);
    assert_eq!(c[1].location.column, "function f(){é.".len() + 1);
    assert_eq!(c[1].location.line, 2);
    assert_eq!(c[1].qualifier.as_deref(), Some("é"));
    assert_eq!(
        c[1..4].iter().map(|c| c.key.ordinal()).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    assert_eq!(c[4].name, None);
    for i in 4..7 {
        assert_eq!(c[i].key.function(), &result.definitions[i - 3].key);
    }
}
#[test]
fn intact_siblings_and_missing_tokens() {
    let r = index(
        Grammar::Javascript,
        &path("a.js"),
        b"function outer(){ good(); broken( ; }",
    )
    .unwrap();
    assert!(!r.complete);
    assert_eq!(r.calls.len(), 1);
    assert_eq!(r.calls[0].name.as_deref(), Some("good"));
    assert_eq!(r.calls[0].key.function().qualified_symbol(), "outer");
    assert_eq!(
        r.diagnostics[0].location.offset,
        "function outer(){ good(); broken(".len()
    );
    let r = index(Grammar::Python, &path("a.py"), b"good()\nbad(").unwrap();
    assert!(!r.complete);
    assert_eq!(r.calls.len(), 1);
    assert_eq!(r.diagnostics[0].location.line, 2);
}
#[test]
fn ts_and_tsx_dispatch_independently() {
    let p = path("a.tsx");
    let src = b"const view = <div/>;";
    assert!(index(Grammar::Tsx, &p, src).unwrap().complete);
    assert!(!index(Grammar::Typescript, &p, src).unwrap().complete);
}
#[test]
fn language_specific_references_and_calls() {
    for (g, s) in [
        (
            Grammar::Elixir,
            "import Foo\nx = &Foo.save/1\ndef run(), do: Foo.save(x)",
        ),
        (Grammar::Ruby, "require 'a'\nrequire_relative 'b'\nobj.save"),
        (
            Grammar::Javascript,
            "import x from 'a'; import('b'); obj.save();",
        ),
        (Grammar::Csharp, "class C {void f(){ obj?.save(); }}"),
        (Grammar::Dart, "void f(){obj?.save();}"),
        (Grammar::Kotlin, "fun f(){ save() { x } }"),
        (Grammar::Php, "<?php use Foo; $obj?->save();"),
        (Grammar::Rust, "fn f(){ x.save::<T>(); }"),
        (Grammar::Lua, "function obj:f() obj:save() end"),
    ] {
        let result = index(g, &path("src"), s.as_bytes()).unwrap();
        assert!(result.complete, "{g:?}");
        assert_eq!(result.calls.len(), 1, "{g:?} {result:?}");
        assert_eq!(result.calls[0].name.as_deref(), Some("save"), "{g:?}");
    }
}

#[test]
fn closures_own_their_calls() {
    for (g, s) in [
        (Grammar::Python, "def outer():\n return lambda: save()"),
        (Grammar::Go, "package x\nfunc outer(){ f:=func(){save()} }"),
        (Grammar::Rust, "fn outer(){let f=|| save();}"),
        (
            Grammar::Lua,
            "function outer() local f=function() save() end end",
        ),
        (Grammar::Ruby, "def outer; f = -> { save() }; end"),
        (
            Grammar::Java,
            "class X {void outer(){Runnable r=()->save();}}",
        ),
        (Grammar::Kotlin, "fun outer(){ val f={ save() } }"),
        (Grammar::Swift, "func outer(){ let f = { save() } }"),
        (Grammar::Php, "<?php function outer(){ $f = fn()=>save(); }"),
        (
            Grammar::Csharp,
            "class C {void outer(){Action f = () => save();}}",
        ),
        (Grammar::Cpp, "void outer(){auto f=[](){save();};}"),
        (Grammar::Dart, "class X {void outer(){var f=()=>save();}}"),
        (Grammar::Elixir, "def outer(), do: fn -> save() end"),
        (
            Grammar::Scala,
            "object X {def outer() = {val f = (x:Int) => save(x)}}",
        ),
        (Grammar::Javascript, "function outer(){const f=()=>save()}"),
        (Grammar::Typescript, "function outer(){const f=()=>save()}"),
        (Grammar::Tsx, "function outer(){const f=()=>save()}"),
    ] {
        let r = index(g, &path("src"), s.as_bytes()).unwrap();
        assert!(r.complete, "{g:?} {r:?}");
        assert_eq!(r.definitions.len(), 2, "{g:?}");
        assert_eq!(r.calls.len(), 1, "{g:?}");
        assert_eq!(
            r.calls[0].key.function().qualified_symbol(),
            "outer::<anon>",
            "{g:?}"
        );
    }
}

#[test]
fn receivers_do_not_leak_expressions_or_literal_arguments() {
    for (g, s) in [
        (
            Grammar::Javascript,
            "a.b.save(); factory('private').save(); table[key]();",
        ),
        (
            Grammar::Python,
            "a.b.save(); factory('private').save(); table[key]()",
        ),
    ] {
        let r = index(g, &path("src"), s.as_bytes()).unwrap();
        assert_eq!(
            r.calls
                .iter()
                .map(|c| c.name.as_deref())
                .collect::<Vec<_>>(),
            [Some("save"), Some("factory"), Some("save"), None]
        );
        assert_eq!(r.calls[0].qualifier.as_deref(), Some("a.b"));
        assert_eq!(r.calls[2].qualifier, None);
        assert!(!format!("{r:?}").contains("private"));
    }
}

#[test]
fn unsupported_regions_are_explicit() {
    for (g, s) in [
        (Grammar::Php, "inline fake() <?php good(); ?>"),
        (Grammar::Elixir, "quote do\n fake()\nend\ngood()"),
    ] {
        let r = index(g, &path("src"), s.as_bytes()).unwrap();
        assert!(!r.complete);
        assert_eq!(r.diagnostics[0].cause, UnknownCause::UnsupportedConstruct);
        assert_eq!(r.calls.len(), 1);
        assert_eq!(r.calls[0].name.as_deref(), Some("good"));
    }
}

#[test]
fn dart_local_and_cascade() {
    let r = index(
        Grammar::Dart,
        &path("a.dart"),
        b"void f(){void inner(){a();} obj..save();}",
    )
    .unwrap();
    assert_eq!(r.calls[0].key.function().qualified_symbol(), "f::inner");
    assert_eq!(r.calls[1].name.as_deref(), Some("save"));
}

#[test]
fn php_callable_references_are_not_invocations() {
    let src=b"<?php $a=store(...); $b=$obj->save(...); $c=C::put(...); store(...$args); $obj->save(...items()); C::put(...$args); $b();";
    let r = index(Grammar::Php, &path("a.php"), src).unwrap();
    assert!(r.complete);
    assert_eq!(
        r.calls
            .iter()
            .map(|c| c.name.as_deref())
            .collect::<Vec<_>>(),
        [
            Some("store"),
            Some("save"),
            Some("items"),
            Some("put"),
            None
        ]
    );
    assert_eq!(r.calls[0].key.ordinal(), 0);
}
#[test]
fn go_ambiguous_conversions_preserve_the_operand() {
    let src = "package p\nfunc run(){ pkg.Publish[T](inside()); f[Key,Value](a); x:=Box[T](value); after() }";
    let r = index(Grammar::Go, &path("a.go"), src.as_bytes()).unwrap();
    assert!(!r.complete);
    assert_eq!(
        r.calls
            .iter()
            .map(|c| c.name.as_deref())
            .collect::<Vec<_>>(),
        [Some("inside"), Some("after")]
    );
    assert_eq!(r.diagnostics.len(), 3);
    for (diag, needle) in r.diagnostics.iter().zip(["pkg.Publish", "f[Key", "Box[T]"]) {
        assert_eq!(diag.cause, UnknownCause::UnsupportedConstruct);
        assert_eq!(diag.location.offset, src.find(needle).unwrap());
    }
}
#[test]
fn cpp_dependent_names_and_qualified_paths() {
    let src =
        "void run(){ns::Store::save(data()); o.template write<T>(); ns::Store::put<T>(); (*fp)();}";
    let r = index(Grammar::Cpp, &path("a.cpp"), src.as_bytes()).unwrap();
    assert!(r.complete);
    assert_eq!(
        r.calls
            .iter()
            .map(|c| (c.qualifier.as_deref(), c.name.as_deref()))
            .collect::<Vec<_>>(),
        [
            (Some("ns::Store"), Some("save")),
            (None, Some("data")),
            (Some("o"), Some("write")),
            (Some("ns::Store"), Some("put")),
            (None, None)
        ]
    );
    for c in &r.calls[..4] {
        assert_eq!(
            c.location.offset,
            src.find(c.name.as_ref().unwrap()).unwrap()
        );
    }
}
#[test]
fn declarations_without_bodies_do_not_create_owners() {
    for (g, s) in [
        (
            Grammar::Java,
            "interface X {void decl(); default void run(){save(get());}}",
        ),
        (
            Grammar::Csharp,
            "abstract class C {public abstract void stub(); public int run()=>save(get());}",
        ),
        (
            Grammar::Php,
            "<?php interface I {public function fake();} class C {public function run(){save(get());}}",
        ),
        (
            Grammar::Go,
            "package p\nfunc decl()\nfunc run(){save(get())}",
        ),
        (
            Grammar::Scala,
            "trait X {def decl(): Int; def run(): Int = save(get())}",
        ),
        (
            Grammar::Kotlin,
            "interface X {\n fun decl()\n fun run() = save(get())\n}",
        ),
        (
            Grammar::Cpp,
            "class X {public: X()=default; void decl()=delete; void run(){save(get());}};",
        ),
        (
            Grammar::Dart,
            "abstract class X {void decl(); void run()=>save(get());}",
        ),
        (
            Grammar::Typescript,
            "declare function stub():void; function run(){save(get())}",
        ),
    ] {
        let r = index(g, &path("src"), s.as_bytes()).unwrap();
        assert!(r.complete, "{g:?} {r:?}");
        assert_eq!(r.definitions.len(), 1, "{g:?}");
        assert_eq!(r.definitions[0].key.qualified_symbol(), "run");
        assert_eq!(r.calls.len(), 2);
        for call in r.calls {
            assert_eq!(call.key.function(), &r.definitions[0].key);
        }
    }
}
