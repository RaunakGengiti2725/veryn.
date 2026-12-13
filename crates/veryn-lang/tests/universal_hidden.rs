use veryn_core::{evidence::UnknownCause, id::RepoPath};
use veryn_lang::universal::{Diagnostic, Grammar, Location, SyntaxIndex, index};

const SWIFT: &[(&str, Option<&str>, Option<&str>)] = &[
    ("fns[0]", None, None),
    ("arr[0]", None, None),
    ("fns[0](d)", None, None),
    ("f(x)", Some("f"), None),
    ("obj.f(x)", Some("f"), Some("obj")),
    ("list.map { $0 }", Some("map"), Some("list")),
];
const MACROS: &[(&str, bool)] = &[
    (r#"println!("{}", check(x))"#, true),
    ("my_macro!(check(x))", true),
    ("vec![f(x)]", true),
    ("outer!({[path::f /* comment */ (x)]})", true),
    (r#"println!("{}", check::<u8>(x))"#, true),
    (r#"println!("{}", x.check::<u8>(y))"#, true),
    (r#"println!("{}", (check)(x))"#, true),
    (r#"println!("{}", fns[0](x))"#, true),
    (r#"println!("{}", t.0(x))"#, true),
    (r#"println!("{}", r#check(x))"#, true),
    (r#"println!("{}", x?(y))"#, true),
    (r#"println!("{}", inner!(x))"#, false),
    (r#"println!("x")"#, false),
    (r#"format!("{x}")"#, false),
    ("vec![1, 2]", false),
    (r#"log!("check(x)", (x))"#, false),
];
const RUN: &str = r#"// fake(1) is a comment lookalike
fn run(path: &str, n: i32) -> i32 {
    let mut total = 0;
    self.cfg.limit = n;
    let note = "add(9)";
    if path.is_empty() {
        return 0;
    } else {
        total = add(total, path.len());
    }
    for i in 0..n {
        total = add(total, inc(i));
    }
    let v = std::fs::read(path)?;
    println!("{}", inc(note));
    let f = |x| add(x, total);
    return total;
}
"#;

fn inventory(g: Grammar, source: &str) -> SyntaxIndex {
    index(g, &RepoPath::new("src/demo.rs").unwrap(), source.as_bytes()).unwrap()
}

fn expect(i: &SyntaxIndex, s: &str, marker: Option<&str>) {
    let diagnostics: Vec<_> = marker
        .into_iter()
        .map(|text| {
            let offset = s.find(text).unwrap();
            let prefix = &s[..offset];
            Diagnostic {
                cause: UnknownCause::UnsupportedConstruct,
                location: Location {
                    offset,
                    line: prefix.matches('\n').count() + 1,
                    column: prefix.rsplit('\n').next().unwrap().len() + 1,
                },
            }
        })
        .collect();
    assert_eq!(i.diagnostics, diagnostics, "{s}");
    assert_eq!(i.complete, marker.is_none(), "{s}");
}

#[test]
fn index_swift_subscript_not_call() {
    for &(s, name, qualifier) in SWIFT {
        let i = inventory(Grammar::Swift, s);
        expect(&i, s, None);
        if s.ends_with(']') {
            assert!(i.calls.is_empty(), "{s}");
        } else {
            assert_eq!(i.calls.len(), 1, "{s}");
            let c = &i.calls[0];
            assert_eq!(
                (c.name.as_deref(), c.qualifier.as_deref()),
                (name, qualifier)
            );
            assert_eq!(c.span, 0..s.len());
            assert_eq!(c.location.offset, s.find(name.unwrap_or("fns")).unwrap());
        }
    }
}

#[test]
fn index_rust_macro_calls_incomplete() {
    for &(body, hidden) in MACROS {
        let s = format!("fn t() {{ {body}; }}");
        let i = inventory(Grammar::Rust, &s);
        expect(&i, &s, hidden.then_some(body));
        assert!(i.calls.is_empty());
        assert_eq!(i.definitions.len(), 1);
        assert_eq!(i.definitions[0].key.qualified_symbol(), "t");
        assert_eq!(i.definitions[0].span, 0..s.len());
    }
}

#[test]
fn index_rust_profile_run_macro() {
    let i = inventory(Grammar::Rust, RUN);
    expect(&i, RUN, Some("println!"));
    let start = RUN.find("println!").unwrap();
    let span = start..start + RUN[start..].find(';').unwrap();
    assert!(!i.calls.iter().any(|c| span.contains(&c.location.offset)));
    let control = RUN.replace("inc(note)", "note");
    expect(&inventory(Grammar::Rust, &control), &control, None);
}

fn regions(mut case: impl FnMut(Grammar, &str, Option<&str>, &[&str])) {
    use Grammar::*;
    for attr in ["#[cfg(any())]", "#[cfg_attr(x, cfg(y))]", ""] {
        let s = format!("fn t() {{ {attr} check(x); publish(x); }}");
        if attr.is_empty() {
            case(Rust, &s, None, &["check", "publish"]);
        } else {
            case(Rust, &s, Some(attr), &["publish"]);
        }
    }
    for attr in ["#[core::prelude::v1::cfg(test)]", "#[r#cfg(test)]"] {
        let s = format!("{attr} fn g() {{ check(1); }} fn h() {{ publish(1); }}");
        case(Rust, &s, Some(attr), &["publish"]);
    }
    case(
        Rust,
        "#[cfg(test)] mod tests { fn t() { check(1); } }\nfn f(){publish(1);}",
        Some("#[cfg"),
        &["publish"],
    );
    case(
        Rust,
        "mod tests { fn t() { check(1); } }\nfn f(){publish(1);}",
        None,
        &["check", "publish"],
    );
    case(
        Rust,
        "fn t(){ f(#[cfg(x)] check()); publish(); }",
        Some("#[cfg"),
        &["f", "publish"],
    );
    for body in [
        "#[cfg(x)] /* note */ #[allow(unused)] check();",
        "match x { #[cfg(x)] _ => check(), }",
        "let value = S { #[cfg(x)] x: check() };",
        "{ #![cfg(x)] check(); }",
    ] {
        let s = format!("fn t() {{ {body} publish(); }}");
        case(Rust, &s, Some("#"), &["publish"]);
    }
    case(
        Swift,
        "func f() {\nlet a = foo\n#if DEBUG\n.check()\n#endif\npublish(1)\n}\n",
        Some("#if"),
        &["publish"],
    );
    case(Swift, "#if DEBUG\ncheck()\npublish()", Some("#if"), &[]);
    case(
        Swift,
        "#if false\ncheck(d)\n#endif\npublish(d)",
        Some("#if"),
        &["publish"],
    );
    case(
        Swift,
        "#if false\ncheck(d)\n#elseif X\nalt()\n#else\n#if Y\ninner()\n#endif\nstillHidden()\n#endif\npublish(d)",
        Some("#if"),
        &["publish"],
    );
    case(Swift, "check(d)\npublish(d)", None, &["check", "publish"]);
    case(
        Swift,
        "func f() {\nrun {\n#if DEBUG\ncheck(1)\n#endif\n}\npublish(1)\n}\n",
        Some("#if"),
        &["run", "publish"],
    );
    case(
        Csharp,
        "class C {void F(){\n#if DEBUG\nCheck(d);\n#endif\nPublish(d);\n}}",
        Some("#if"),
        &["Publish"],
    );
    case(
        Csharp,
        "class C {void F(){\n#if DEBUG\nCheck(d);\n#elif X\nAlt();\n#else\nOther();\n#endif\nPublish(d);\n}}",
        Some("#if"),
        &["Publish"],
    );
    case(
        Csharp,
        "class C {void F(){\nCheck(d);\nPublish(d);\n}}",
        None,
        &["Check", "Publish"],
    );
    for tag in [
        "//go:build linux",
        "// +build linux",
        "//go:builder linux",
        "",
    ] {
        let s = format!("{tag}\n\npackage p\nfunc f(){{check();publish()}}");
        let marker = matches!(tag, "//go:build linux" | "// +build linux").then_some(tag);
        case(Go, &s, marker, &["check", "publish"]);
    }
    case(
        Go,
        "package p\n//go:build linux\nfunc f(){check();publish()}",
        None,
        &["check", "publish"],
    );
}

#[test]
fn index_hidden_review() {
    let s = "class C { void F(int x) { switch (x) {\n#if DEBUG\ncase 1: Check(1); break;\n#endif\ndefault: Publish(1); break; } } }\n";
    let i = inventory(Grammar::Csharp, s);
    assert!(!i.complete);
    assert_eq!(i.diagnostics.len(), 3);
    assert_eq!(
        i.diagnostics
            .iter()
            .filter(|d| d.cause == UnknownCause::ParseError)
            .count(),
        2
    );
    assert!(i.diagnostics.contains(&Diagnostic {
        cause: UnknownCause::UnsupportedConstruct,
        location: Location {
            offset: s.find("#if").unwrap(),
            line: 2,
            column: 1
        },
    }));
    assert_eq!(i.calls.len(), 1);
    assert_eq!(i.calls[0].name.as_deref(), Some("Publish"));
    assert_eq!(i.calls[0].location.offset, s.find("Publish").unwrap());
    stable(Grammar::Csharp, s);
    for (g, s) in [
        (
            Grammar::Swift,
            "#if DEBUG\nfunc hidden() { check() }\n#endif\nfunc visible() { publish() }",
        ),
        (
            Grammar::Csharp,
            "class C {\n#if DEBUG\nvoid hidden(){check();}\n#endif\nvoid visible(){publish();}\n}",
        ),
    ] {
        let i = inventory(g, s);
        expect(&i, s, Some("#if"));
        assert_eq!(i.calls.len(), 1);
        assert_eq!(i.calls[0].name.as_deref(), Some("publish"));
        let region = s.find("#if").unwrap()..s.find("#endif").unwrap();
        assert!(
            i.definitions
                .iter()
                .all(|d| !region.contains(&d.location.offset))
        );
        assert!(
            i.definitions
                .iter()
                .any(|d| d.location.offset == s.find("visible").unwrap())
        );
        stable(g, s);
    }
}

#[test]
fn index_conditional_regions() {
    regions(|g, s, marker, names| {
        let i = inventory(g, s);
        expect(&i, s, marker);
        let got: Vec<_> = i.calls.iter().map(|c| c.name.as_deref().unwrap()).collect();
        assert_eq!(got, names, "{s}");
        if s.starts_with("#[cfg(test)]") {
            assert_eq!(i.definitions.len(), 1);
            assert_eq!(i.definitions[0].key.qualified_symbol(), "f");
        }
    });
}

fn stable(g: Grammar, s: &str) {
    let prefix = match g {
        Grammar::Rust => "// prefix\nconst _: &str = \"é\";\n",
        Grammar::Swift => "// prefix\nlet label = \"é\"\n",
        Grammar::Csharp => "// prefix\nclass Label {const string S = \"é\";}\n",
        // Go permits only comments and blank lines before a build tag.
        Grammar::Go => "// prefix\n// \"é\"\n",
        _ => unreachable!(),
    };
    let mut expected = inventory(g, s);
    let shift = |at: &mut Location| {
        at.offset += prefix.len();
        at.line += 2;
    };
    for d in &mut expected.diagnostics {
        shift(&mut d.location);
    }
    for c in &mut expected.calls {
        shift(&mut c.location);
        c.span.start += prefix.len();
        c.span.end += prefix.len();
    }
    for d in &mut expected.definitions {
        shift(&mut d.location);
        d.span.start += prefix.len();
        d.span.end += prefix.len();
    }
    assert_eq!(inventory(g, &format!("{prefix}{s}")), expected, "{s}");
}

#[test]
fn index_hidden_stability() {
    for &(s, _, _) in SWIFT {
        stable(Grammar::Swift, s);
    }
    for &(body, _) in MACROS {
        stable(Grammar::Rust, &format!("fn t() {{ {body}; }}"));
    }
    stable(Grammar::Rust, RUN);
    stable(Grammar::Rust, &RUN.replace("inc(note)", "note"));
    regions(|g, s, _, _| stable(g, s));
}
