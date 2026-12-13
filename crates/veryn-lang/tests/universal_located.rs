use veryn_core::{evidence::UnknownCause, id::RepoPath};
use veryn_lang::universal::{Diagnostic, Grammar, Location, REGISTRY, SyntaxIndex, index};

const AFTER_DECLARATION: [(&str, usize); 2] = [
    ("fun h() { a() }\n/** d */ fun g() { b() }\n", 20),
    ("fun h() { a() }\n/* d */ fun g() { b() }\n", 19),
];

fn kotlin(source: &str) -> SyntaxIndex {
    index(
        Grammar::Kotlin,
        &RepoPath::new("src/m.kt").unwrap(),
        source.as_bytes(),
    )
    .unwrap()
}

fn check_sites(i: &SyntaxIndex, line: usize, column: usize) {
    let definitions: Vec<_> = i
        .definitions
        .iter()
        .map(|d| d.key.qualified_symbol())
        .collect();
    let calls: Vec<_> = i
        .calls
        .iter()
        .map(|c| {
            (
                c.name.as_deref(),
                c.key.function().qualified_symbol(),
                c.location.line,
                c.location.column,
            )
        })
        .collect();
    assert_eq!(definitions, ["h", "g"]);
    assert_eq!(
        calls,
        [(Some("a"), "h", 1, 11), (Some("b"), "g", line, column)]
    );
}

#[test]
fn located_kotlin_doc_after_declaration() {
    for (source, column) in AFTER_DECLARATION {
        let i = kotlin(source);
        assert!(!i.complete);
        assert_eq!(
            i.diagnostics,
            [Diagnostic {
                cause: UnknownCause::ParseError,
                location: Location {
                    offset: 0,
                    line: 1,
                    column: 1
                },
            }]
        );
        check_sites(&i, 2, column);
    }
}

#[test]
fn located_kotlin_controls() {
    for (source, line) in [
        ("fun h() { a() }\n/** d */\nfun g() { b() }\n", 3),
        ("fun h() { a() }\nfun g() { b() }\n", 2),
    ] {
        let i = kotlin(source);
        assert!(i.complete && i.diagnostics.is_empty());
        check_sites(&i, line, 11);
    }
}

fn sample(g: Grammar) -> &'static str {
    use Grammar::*;
    match g {
        Bash => "f() {\n# d\na; b\n}\n",
        C | Cpp => "void f(void) {\n// d\na(); /* d */ b();\n}\n",
        Csharp | Java => "class T { void f() {\n// d\na(); /* d */ b();\n} }\n",
        Dart => "void f() {\n// d\na(); /* d */ b();\n}\n",
        Elixir => "defmodule T do\ndef f do\n# d\na()\nb()\nend\nend\n",
        Go => "package p\nfunc f() {\n// d\na(); /* d */ b()\n}\n",
        Javascript | Tsx | Typescript => "function f() {\n// d\na(); /* d */ b();\n}\n",
        Kotlin => "fun f() {\n// d\na(); /* d */ b()\n}\n",
        Lua => "function f()\n-- d\na(); --[[ d ]] b()\nend\n",
        Php => "<?php function f() {\n// d\na(); /* d */ b();\n}\n",
        Python => "def f():\n    # d\n    a()\n    b()\n",
        Ruby => "def f\n# d\na()\n=begin\nd\n=end\nb()\nend\n",
        Rust => "fn f() {\n// d\na(); /* d */ b();\n}\n",
        Scala => "object T { def f() = {\n// d\na(); /* d */ b()\n} }\n",
        Swift => "func f() {\n// d\na(); /* d */ b()\n}\n",
    }
}

#[test]
fn located_invariant_sweep() {
    for &g in REGISTRY {
        let source = sample(g);
        let comment = match g {
            Grammar::Bash | Grammar::Elixir | Grammar::Python => "# d\n",
            Grammar::Lua => "--[[ d ]]",
            Grammar::Ruby => "=begin\nd\n=end\n",
            _ => "/* d */",
        };
        let path = RepoPath::new(&format!("src/m.{}", g.extensions()[0])).unwrap();
        let control = index(g, &path, source.as_bytes()).unwrap();
        assert!(control.complete && control.diagnostics.is_empty(), "{g:?}");
        assert!(
            !control.definitions.is_empty() && control.calls.len() >= 2,
            "{g:?}"
        );

        let mut inputs = 0;
        let mut ok = 0;
        let mut check = |s: &str| {
            inputs += 1;
            if let Ok(i) = index(g, &path, s.as_bytes()) {
                ok += 1;
                assert!(i.complete || !i.diagnostics.is_empty(), "{g:?}: {s:?}");
            }
        };
        for at in source
            .char_indices()
            .map(|(at, _)| at)
            .chain([source.len()])
        {
            let (left, right) = source.split_at(at);
            check(left);
            check(&format!("{left}{comment}{right}"));
        }
        if g == Grammar::Kotlin {
            for (s, _) in AFTER_DECLARATION {
                check(s);
            }
        }
        eprintln!("{g:?}: {inputs} inputs, {ok} Ok");
    }
}

#[test]
fn located_existing_rows_unchanged() {
    for (source, column) in AFTER_DECLARATION {
        check_sites(&kotlin(source), 2, column);
    }
}
