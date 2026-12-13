use veryn_core::{
    evidence::UnknownCause::{self, ParseError, UnsupportedConstruct as UC},
    id::RepoPath,
};
use veryn_lang::universal::{Diagnostic, Grammar, Location, SyntaxIndex, index, index_batch};

const SOURCES: [(Grammar, &str); 2] = [(Grammar::C, "src/a.c"), (Grammar::Cpp, "src/a.cpp")];
const WRAP: &str = "static inline void wrap(int d) { publish(d); }\n";

fn location(s: &str, line: usize, column: usize) -> Location {
    let offset = s
        .split_inclusive('\n')
        .take(line - 1)
        .map(str::len)
        .sum::<usize>()
        + column
        - 1;
    Location {
        offset,
        line,
        column,
    }
}

fn expect(
    (g, path): (Grammar, &str),
    s: &str,
    diagnostics: &[(UnknownCause, usize, usize)],
    definitions: &[&str],
    publish: Option<(usize, usize, Option<&str>)>,
) -> SyntaxIndex {
    let i = index(g, &RepoPath::new(path).unwrap(), s.as_bytes()).unwrap();
    let expected: Vec<_> = diagnostics
        .iter()
        .map(|&(cause, line, col)| Diagnostic {
            cause,
            location: location(s, line, col),
        })
        .collect();
    assert_eq!(i.diagnostics, expected, "{g:?}: {s}");
    assert_eq!(i.complete, diagnostics.is_empty(), "{g:?}: {s}");
    let names: Vec<_> = i
        .definitions
        .iter()
        .map(|d| d.key.qualified_symbol())
        .collect();
    assert_eq!(names, definitions, "{g:?}: {s}");
    let calls: Vec<_> = i
        .calls
        .iter()
        .map(|c| {
            (
                c.name.as_deref(),
                c.location.clone(),
                c.qualifier.as_deref(),
            )
        })
        .collect();
    let expected: Vec<_> = publish
        .into_iter()
        .map(|(line, col, receiver)| (Some("publish"), location(s, line, col), receiver))
        .collect();
    assert_eq!(calls, expected, "{g:?}: {s}");
    i
}

#[test]
fn preproc_regions_hide() {
    for file in SOURCES {
        let path = RepoPath::new(file.1).unwrap();
        let mut inputs = Vec::new();
        let mut results = Vec::new();
        let mut check = |s: &'static str, diagnostics: &[_], names: &[&str], call| {
            inputs.push((file.0, &path, s.as_bytes()));
            results.push(Ok(expect(file, s, diagnostics, names, Some(call))));
        };
        check(
            "void f(int x) {\n#if 0\n    check(x);\n#endif\n    publish(x);\n}\n",
            &[(UC, 2, 1)],
            &["f"],
            (5, 5, None),
        );
        check(
            "#ifdef DEBUG\nvoid g(int x) { check(x); }\n#else\nvoid g(int x) { publish(x); }\n#endif\nvoid h(int x) { publish(x); }\n",
            &[(UC, 1, 1)],
            &["h"],
            (6, 17, None),
        );
        check(
            "#if defined(A)\n#ifndef B\nvoid g(int x) { check(x); }\n#endif\n#endif\nvoid h(int x) { publish(x); }\n",
            &[(UC, 1, 1)],
            &["h"],
            (6, 17, None),
        );
        check(
            "void h(int x) { publish(x); }\n#ifdef A\nvoid g(int x) { check(x); }\n",
            &[(UC, 2, 1), (ParseError, 3, 28)],
            &["h"],
            (1, 17, None),
        );
        if file.0 == Grammar::Cpp {
            check(
                "void f(Svc& svc, int x) {\n#ifdef A\n    svc.check(x);\n#endif\n    svc.publish(x);\n}\n",
                &[(UC, 2, 1)],
                &["f"],
                (5, 9, Some("svc")),
            );
        }
        assert_eq!(index_batch(&inputs), results);
    }
}

#[test]
fn preproc_include_guard() {
    for file in [(Grammar::C, "src/doc.h"), (Grammar::Cpp, "src/doc.hpp")] {
        let guard = format!(
            "/* doc */\n#ifndef DOC_H\n#define DOC_H\nvoid publish(int d);\n{WRAP}#endif /* DOC_H */\n"
        );
        expect(file, &guard, &[], &["wrap"], Some((5, 34, None)));
        expect(
            file,
            &format!("#pragma once\n{WRAP}"),
            &[],
            &["wrap"],
            Some((2, 34, None)),
        );
        let nested = guard.replace(
            "void publish",
            "#ifdef DEBUG\nstatic inline void dbg(int d) { check(d); }\n#endif\nvoid publish",
        );
        expect(file, &nested, &[(UC, 4, 1)], &["wrap"], Some((8, 34, None)));
    }
}

#[test]
fn preproc_guard_lookalikes() {
    let guard = format!("#ifndef DOC_H\n#define DOC_H\n{WRAP}#endif\n");
    for file in SOURCES {
        for s in [
            guard.replace("#define DOC_H", "#define OTHER"),
            guard.replace("#define DOC_H", "#define DOC_H 1"),
            guard.replace("#endif", "#else\n#endif"),
            guard.replace("#ifndef", "#ifdef"),
            guard.replace("#ifndef DOC_H", "#if !defined(DOC_H)"),
            guard.replace("#define", "publish(d);\n#define"),
        ] {
            expect(file, &s, &[(UC, 1, 1)], &[], None);
        }
        expect(
            file,
            &format!("{guard}void after(int d) {{ publish(d); }}\n"),
            &[(UC, 1, 1)],
            &["after"],
            Some((5, 21, None)),
        );
        expect(
            file,
            &format!("void before(int d);\n{guard}"),
            &[(UC, 2, 1)],
            &[],
            None,
        );
    }
}

#[test]
fn preproc_macro_definitions() {
    for file in SOURCES {
        for (definition, unsupported) in [
            ("CHECK(u) require_publisher(u)", true),
            ("LOG printf", true),
            ("CALL (publish)(x)", true),
            ("W L\"x\"", true),
            ("U u8\"x\"", true),
            ("EMPTY()", true),
            ("MAX 10", false),
            ("MASK (0x1Fu << 3)", false),
            ("NAME \"publish(x)\"", false),
            ("FLAG", false),
            ("F 1.5e+3f", false),
            ("CH '\\''", false),
            ("MAX2 10 // publish(x)", false),
            ("MAX3 10 /* publish(x) */", false),
            ("F2 .5P-2f", false),
            ("MORE \"ok\" + value", true),
        ] {
            let s = format!("#define {definition}\nvoid f(int x) {{ publish(x); }}\n");
            expect(
                file,
                &s,
                if unsupported { &[(UC, 1, 1)] } else { &[] },
                &["f"],
                Some((2, 17, None)),
            );
        }
        expect(
            file,
            "#if 0\n#define CHECK(u) require_publisher(u)\n#endif\n",
            &[(UC, 1, 1)],
            &[],
            None,
        );
    }
}

#[test]
fn preproc_other_grammars_unchanged() {
    for file in SOURCES {
        for prefix in ["/* #if 0 */", "const char* s = \"#if 0\";"] {
            expect(
                file,
                &format!("{prefix}\n{WRAP}"),
                &[],
                &["wrap"],
                Some((2, 34, None)),
            );
        }
    }
    expect(
        (Grammar::Python, "src/a.py"),
        "# #if 0\npublish(x)\n",
        &[],
        &[],
        Some((2, 1, None)),
    );
    expect(
        (Grammar::Rust, "src/a.rs"),
        "// #ifdef A\nfn f() { publish(x); }\n",
        &[],
        &["f"],
        Some((2, 10, None)),
    );
    expect(
        (Grammar::Swift, "src/a.swift"),
        "#if DEBUG\nfunc hidden() { check() }\n#endif\nfunc visible() { publish() }",
        &[(UC, 1, 1)],
        &["visible"],
        Some((4, 18, None)),
    );
    let cs = (Grammar::Csharp, "src/a.cs");
    expect(
        cs,
        "class C {\n#if DEBUG\nvoid hidden(){check();}\n#endif\nvoid visible(){publish();}\n}",
        &[(UC, 2, 1)],
        &["visible"],
        Some((5, 16, None)),
    );
    expect(
        cs,
        "// #ifdef A\nclass C {\nstring s = \"#ifdef A\";\nvoid visible(){publish();}\n}",
        &[],
        &["visible"],
        Some((4, 16, None)),
    );
}
