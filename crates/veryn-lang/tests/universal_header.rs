use veryn_core::{evidence::UnknownCause::UnsupportedConstruct, id::RepoPath};
use veryn_lang::universal::{Grammar, index};

type Input = (Grammar, &'static str);
const C: Input = (Grammar::C, "src/a.h");
const CPP: Input = (Grammar::Cpp, "src/a.hpp");
const NAMESPACE: &str = "namespace ns { void f(int x) { publish(x); } }\n";

fn check(
    (grammar, path): Input,
    src: &str,
    complete: bool,
    defs: &[&str],
    calls: &[(&str, &str, usize, usize)],
    unsupported: &[(usize, usize)],
) {
    let result = index(grammar, &RepoPath::new(path).unwrap(), src.as_bytes()).unwrap();
    let row = format!("{path}: {src:?}");
    assert_eq!(result.complete, complete, "{row}");
    assert_eq!(
        result
            .definitions
            .iter()
            .map(|d| d.key.qualified_symbol())
            .collect::<Vec<_>>(),
        defs,
        "{row}"
    );
    assert_eq!(
        result
            .calls
            .iter()
            .map(|c| (
                c.name.as_deref().unwrap(),
                c.key.function().qualified_symbol(),
                c.location.line,
                c.location.column,
            ))
            .collect::<Vec<_>>(),
        calls,
        "{row}"
    );
    assert_eq!(
        result
            .diagnostics
            .iter()
            .map(|d| (&d.cause, d.location.line, d.location.column,))
            .collect::<Vec<_>>(),
        unsupported
            .iter()
            .map(|&(l, c)| (&UnsupportedConstruct, l, c))
            .collect::<Vec<_>>(),
        "{row}"
    );
}

#[test]
fn header_definition_without_declarator() {
    for input in [C, (Grammar::C, "src/a.c")] {
        check(
            input,
            NAMESPACE,
            false,
            &["f"],
            &[("publish", "f", 1, 32)],
            &[(1, 1)],
        );
    }
    check(
        C,
        "namespace ns { int k; }\nvoid f(int x) { publish(x); }\n",
        false,
        &["f"],
        &[("publish", "f", 2, 17)],
        &[(1, 1)],
    );
    for input in [C, CPP] {
        check(
            input,
            "int value { check(1); }\n",
            false,
            &[],
            &[("check", "<module>", 1, 13)],
            &[(1, 1)],
        );
    }
}

#[test]
fn header_definitions_unchanged() {
    let single = |input, src, owner, name, line, col| {
        check(input, src, true, &[owner], &[(name, owner, line, col)], &[]);
    };
    single(
        C,
        "int f(void);\nstruct S { int x; };\nstatic inline int g(int x) { return check(x); }\n",
        "g",
        "check",
        3,
        37,
    );
    for (src, col) in [
        ("int f(a, b) int a; int b; { return check(a); }\n", 36),
        ("int *f(void) { return check(1); }\n", 23),
        ("int (*f(void))(int) { return check(1); }\n", 30),
        ("int (f)(void) { return check(1); }\n", 24),
        (
            "__attribute__((unused)) static int f(void) { return check(1); }\n",
            53,
        ),
    ] {
        single(C, src, "f", "check", 1, col);
    }
    single(
        C,
        "int DECL(f) { return check(1); }\n",
        "DECL",
        "check",
        1,
        22,
    );
    for (src, col) in [
        ("extern \"C\" { void f() { publish(1); } }\n", 25),
        ("void f() noexcept { publish(1); }\n", 21),
        ("constexpr int f() { return publish(1); }\n", 28),
        ("[[nodiscard]] int f() { return publish(1); }\n", 32),
    ] {
        single(C, src, "f", "publish", 1, col);
    }
    for (src, owner, col) in [
        (
            "struct S { operator bool() const { return check(1); } };\n",
            "<anon>",
            43,
        ),
        (
            "S::operator bool() const { return check(1); }\n",
            "<anon>",
            35,
        ),
        ("S::S() : x(1) { check(1); }\n", "S", 17),
        ("template<> void f<int>() { check(1); }\n", "f", 28),
        ("struct S { friend void g(S) { check(1); } };\n", "g", 31),
        (
            "struct S { S() = default; void m() { check(1); } };\n",
            "m",
            38,
        ),
        ("decltype(auto) f() { return check(1); }\n", "f", 29),
        (
            "int S::operator()(int x) { return check(x); }\n",
            "operator()",
            35,
        ),
        (
            "template<class T> requires C<T> void f(T x) { check(x); }\n",
            "f",
            47,
        ),
        (
            "struct D : B { void m() override final { check(1); } };\n",
            "m",
            42,
        ),
    ] {
        single(CPP, src, owner, "check", 1, col);
    }
    check(
        CPP,
        "int& f() { return g(check(1)); }\n",
        true,
        &["f"],
        &[("g", "f", 1, 19), ("check", "f", 1, 21)],
        &[],
    );
    check(
        CPP,
        "auto f() -> int& { return g(check(1)); }\n",
        true,
        &["f"],
        &[("g", "f", 1, 27), ("check", "f", 1, 29)],
        &[],
    );
    check(
        CPP,
        "void f() try { check(1); } catch (...) { publish(1); }\n",
        true,
        &["f"],
        &[("check", "f", 1, 16), ("publish", "f", 1, 42)],
        &[],
    );
    check(
        CPP,
        "int (S::*pm())() { return nullptr; }\n",
        true,
        &["pm"],
        &[],
        &[],
    );
    single(CPP, "S::~S() { cleanup(); }\n", "S", "cleanup", 1, 11);
    single(CPP, NAMESPACE, "f", "publish", 1, 32);
}

#[test]
fn header_orphan_conditional_directive() {
    for input in [C, CPP] {
        for (directive, diagnostics) in [
            ("#endif", &[(2, 1)][..]),
            ("#elif A", &[(2, 1), (4, 1)][..]),
            ("#else", &[(2, 1), (4, 1)][..]),
        ] {
            let suffix = if directive == "#endif" {
                ""
            } else {
                "#endif\n"
            };
            let src =
                format!("void f(){{publish(1);}}\n{directive}\nvoid g(){{check(1);}}\n{suffix}");
            check(
                input,
                &src,
                false,
                &["f", "g"],
                &[("publish", "f", 1, 10), ("check", "g", 3, 10)],
                diagnostics,
            );
        }
        for directive in ["#  endif", "#\telifdef X", "#elifndef X"] {
            let src = format!("void f(){{publish(1);}}\n{directive}\n");
            check(
                input,
                &src,
                false,
                &["f"],
                &[("publish", "f", 1, 10)],
                &[(2, 1)],
            );
        }
        check(
            input,
            "void f(){\n#endif\n publish(1);\n}\n",
            false,
            &["f"],
            &[("publish", "f", 3, 2)],
            &[(2, 1)],
        );
        check(
            input,
            "#ifdef A\nvoid g(){check(1);}\n#else\nvoid k(){check(2);}\n#endif\nvoid f(){publish(1);}\n",
            false,
            &["f"],
            &[("publish", "f", 6, 10)],
            &[(1, 1)],
        );
        for directive in ["#pragma once", "#undef X", "#error stop", "#line 5"] {
            let src = format!("{directive}\nvoid f(){{publish(1);}}\n");
            check(input, &src, true, &["f"], &[("publish", "f", 2, 10)], &[]);
        }
        check(
            input,
            "#ifndef H\n#define H\nvoid f(){publish(1);}\n#endif\n",
            true,
            &["f"],
            &[("publish", "f", 3, 10)],
            &[],
        );
    }
}
