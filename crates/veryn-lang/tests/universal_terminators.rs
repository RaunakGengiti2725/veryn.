use veryn_core::{evidence::UnknownCause::ParseError, id::RepoPath};
use veryn_lang::shared::map_batch;
use veryn_lang::universal::{Grammar, Grammar::*, REGISTRY, index, index_batch};

fn expected(g: Grammar) -> &'static str {
    match g {
        Bash | Go | Ruby | Rust => "",
        Csharp => "\r\u{85}\u{2028}\u{2029}",
        Javascript | Typescript | Tsx => "\r\u{2028}\u{2029}",
        C | Cpp | Dart | Elixir | Java | Kotlin | Lua | Php | Python | Scala | Swift => "\r",
    }
}

fn path(g: Grammar) -> RepoPath {
    RepoPath::new(&format!("a.{}", g.extensions()[0])).unwrap()
}

fn function(g: Grammar, body: &str) -> String {
    let (start, end) = match g {
        Bash => ("outer() {", "}"),
        C | Cpp | Dart => ("void outer(){", "}"),
        Csharp | Java => ("class X { void outer(){", "} }"),
        Elixir => ("defmodule X do\n def outer() do", " end\nend"),
        Go => ("package x\nfunc outer(){", "}"),
        Javascript | Typescript | Tsx => ("function outer(){", "}"),
        Kotlin => ("fun outer(){", "}"),
        Lua => ("function outer()", "end"),
        Php => ("<?php function outer(){", "}"),
        Python => ("def outer():", ""),
        Ruby => ("def outer()", "end"),
        Rust => ("fn outer(){", "}"),
        Scala => ("object X { def outer() = {", "} }"),
        Swift => ("func outer(){", "}"),
    };
    format!("{start}\n {body}\n{end}\n")
}

fn row(g: Grammar, comment: bool, separator: &str) -> String {
    let (a, b) = match g {
        Bash => ("a", "b"),
        C | Cpp | Csharp | Dart | Java | Php | Rust => ("a();", "b();"),
        _ => ("a()", "b()"),
    };
    let first = match g {
        _ if !comment => a,
        Bash | Elixir | Python | Ruby => "# c",
        Lua => "-- c",
        _ => "// c",
    };
    function(g, &format!("{first}{separator} {b}"))
}

fn reject(g: Grammar, src: &str) {
    let p = path(g);
    let neighbor = RepoPath::new("neighbor.js").unwrap();
    let good = (Javascript, &neighbor, b"ok();".as_slice());
    let bad = (g, &p, src.as_bytes());
    assert_eq!(index(g, &p, bad.2), Err(ParseError), "{g:?} {src:?}");
    assert_eq!(map_batch(&[bad]), [Err(ParseError)], "{g:?} {src:?}");
    let valid = index(good.0, good.1, good.2).unwrap();
    assert!(valid.complete);
    assert_eq!(
        index_batch(&[bad, good]),
        [Err(ParseError), Ok(valid)],
        "{g:?} {src:?}"
    );
}

#[test]
fn terminators_reject_comment_rows() {
    for &g in REGISTRY {
        for x in expected(g).chars() {
            reject(g, &row(g, true, &x.to_string()));
        }
    }
}

#[test]
fn terminators_reject_between_rows() {
    for &g in REGISTRY {
        for x in expected(g).chars() {
            reject(g, &row(g, false, &x.to_string()));
            let mut src = row(g, false, "\n");
            src.push(x);
            reject(g, &src);
        }
    }
}

#[test]
fn terminators_reject_string_rows() {
    for &g in REGISTRY {
        if !expected(g).is_empty() {
            let body = match g {
                C | Cpp | Csharp | Dart | Java | Php => "a(\"x\ry\");",
                Python => "a(\"\"\"x\ry\"\"\")",
                _ => "a(\"x\ry\")",
            };
            reject(g, &function(g, body));
        }
    }
}

fn complete(g: Grammar, src: &str, names: &[&str]) {
    let p = path(g);
    let unit = index(g, &p, src.as_bytes()).unwrap();
    assert!(unit.complete, "{g:?} {src:?}: {:?}", unit.diagnostics);
    assert_eq!(unit.calls.len(), names.len(), "{g:?} {src:?}");
    for (call, name) in unit.calls.iter().zip(names) {
        assert_eq!(call.name.as_deref(), Some(*name));
        let owner = call.key.function();
        assert_eq!(owner.repo_path(), &p);
        assert_eq!(owner.qualified_symbol(), "outer");
        assert_eq!(owner.disambiguator(), 0);
    }
}

#[test]
fn terminators_crlf_controls() {
    for &g in REGISTRY {
        let lf = row(g, false, "\n");
        complete(g, &lf, &["a", "b"]);
        complete(g, &lf.replace('\n', "\r\n"), &["a", "b"]);
    }
}

#[test]
fn terminators_unaffected_grammars() {
    for g in [Bash, Go, Ruby, Rust] {
        for x in ["\r", "\u{2028}"] {
            complete(g, &row(g, true, x), &[]);
        }
    }
}

#[test]
fn terminators_utf8_controls() {
    for g in [Csharp, Javascript, Typescript] {
        for x in ["\u{c5}", "\u{145}", "\u{2018}"] {
            complete(g, &row(g, true, x), &[]);
        }
    }
}

#[test]
fn terminators_table_exhaustive() {
    assert_eq!(REGISTRY.len(), 19);
    for &g in REGISTRY {
        // Python's layout check independently rejects Unicode separators in comments.
        for x in ['\r', '\u{85}', '\u{2028}', '\u{2029}'] {
            let src = row(g, false, &x.to_string());
            if expected(g).contains(x) {
                reject(g, &src);
            } else {
                assert!(index(g, &path(g), src.as_bytes()).is_ok(), "{g:?} {x:?}");
            }
        }
    }
}

#[test]
fn terminators_python_unchanged() {
    for src in [
        "# c\rb()\n",
        "x = 1  # c\rb()\n",
        "a()\rb()",
        "a()\r",
        "s = \"\"\"a\rb\"\"\"\n",
    ] {
        reject(Python, src);
    }
    let p = path(Python);
    for (src, count) in [("a()\r\nb()\r\n", 2), ("def f():\r\n    pass\r\n", 0)] {
        let unit = index(Python, &p, src.as_bytes()).unwrap();
        assert!(unit.complete);
        assert_eq!(unit.calls.len(), count);
        assert_eq!(
            map_batch(&[(Python, &p, src.as_bytes())])[0]
                .as_ref()
                .unwrap()
                .index,
            unit
        );
    }
}
