use std::ops::Range;
use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SemanticKey, SiteKey, SiteKind},
};
use veryn_lang::universal::{Call, Diagnostic, Grammar, Grammar::*, Location, SyntaxIndex, index};

const EXEC: &str = "object A {\n  def f(db: Db, q: String) = db execute q\n}\n";
const MAX: &str = "object A {\n  def f(total: Int, n: Int) = total max n\n}\n";
const TICK: &str = "object A {\n  def f(a: A, b: B) = a `max` b\n}\n";
const CHAIN: &str = "object A {\n  def f(xs: L) = xs map g filter h\n}\n";
const POST: &str = "object A {\n  def f(x: Int) = x toString\n}\n";
const KT: &str = "fun f(db: Db, q: String) {\n    db execute q\n}\n";
const TO: &str = "fun f(a: A, b: B) = a to b\n";
const SHL: &str = "fun f(a: Int) = a shl 2\n";

fn inventory(g: Grammar, source: &str) -> SyntaxIndex {
    index(g, &RepoPath::new("sample").unwrap(), source.as_bytes()).unwrap()
}

fn call(
    name: &str,
    receiver: Option<&str>,
    (offset, line, column): (usize, usize, usize),
    span: Range<usize>,
) -> Call {
    let owner = SemanticKey::new(RepoPath::new("sample").unwrap(), "f", 0).unwrap();
    Call {
        key: SiteKey::new(owner, SiteKind::Call, name, 0),
        name: Some(name.into()),
        qualifier: receiver.map(str::to_owned),
        location: Location {
            offset,
            line,
            column,
        },
        span,
    }
}

fn check(g: Grammar, source: &str, calls: &[Call]) {
    let i = inventory(g, source);
    assert_eq!(i.calls, calls, "{source}");
    assert_eq!(i.diagnostics, [], "{source}");
    assert!(i.complete, "{source}");
}

#[test]
fn infix_scala_alphanumeric_is_call() {
    check(
        Scala,
        EXEC,
        &[call("execute", Some("db"), (43, 2, 33), 40..52)],
    );
    check(
        Scala,
        MAX,
        &[call("max", Some("total"), (47, 2, 37), 41..52)],
    );
    check(
        Scala,
        TICK,
        &[call("`max`", Some("a"), (35, 2, 25), 33..42)],
    );
    check(
        Scala,
        CHAIN,
        &[
            call("map", Some("xs"), (31, 2, 21), 28..36),
            call("filter", None, (37, 2, 27), 28..45),
        ],
    );
}

#[test]
fn infix_scala_postfix_is_call() {
    check(
        Scala,
        POST,
        &[call("toString", Some("x"), (31, 2, 21), 29..39)],
    );
}

#[test]
fn infix_kotlin_is_call() {
    check(
        Kotlin,
        KT,
        &[call("execute", Some("db"), (34, 2, 8), 31..43)],
    );
    check(Kotlin, TO, &[call("to", Some("a"), (22, 1, 23), 20..26)]);
    check(Kotlin, SHL, &[call("shl", Some("a"), (18, 1, 19), 16..23)]);
}

#[test]
fn infix_matches_member_form() {
    for (g, source, expr, member) in [
        (Scala, EXEC, "db execute q", "db.execute(q)"),
        (Scala, MAX, "total max n", "total.max(n)"),
        (Scala, TICK, "a `max` b", "a.`max`(b)"),
        (Scala, CHAIN, "xs map g filter h", "xs.map(g).filter(h)"),
        (Scala, POST, "x toString", "x.toString()"),
        (Kotlin, KT, "db execute q", "db.execute(q)"),
        (Kotlin, TO, "a to b", "a.to(b)"),
        (Kotlin, SHL, "a shl 2", "a.shl(2)"),
        (
            Kotlin,
            "fun f() {\n    val p = a `if` b\n}\n",
            "a `if` b",
            "a.`if`(b)",
        ),
        (
            Kotlin,
            "fun f() = conn() execute q\n",
            "conn() execute q",
            "conn().execute(q)",
        ),
        (
            Scala,
            "def f(xs: L, db: Db) = xs.foreach(x => db execute x)\n",
            "db execute x",
            "db.execute(x)",
        ),
        (
            Kotlin,
            "fun f(xs: L, db: Db) { xs.forEach { x -> db execute x } }\n",
            "db execute x",
            "db.execute(x)",
        ),
    ] {
        let sites = |s: &str| {
            let i = inventory(g, s);
            assert_eq!(i.diagnostics, [], "{s}");
            assert!(i.complete, "{s}");
            if expr == "db execute x" {
                assert_eq!(i.calls.len(), 2);
                assert_eq!(i.calls[1].key.function().qualified_symbol(), "f::<anon>");
            }
            i.calls
                .into_iter()
                .map(|c| (c.name, c.qualifier, c.key))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            sites(source),
            sites(&source.replace(expr, member)),
            "{source}"
        );
    }
}

#[test]
fn infix_with_comments_is_call() {
    for (g, source, start, column) in [(Scala, EXEC, 40, 33), (Kotlin, KT, 31, 8)] {
        for (expr, shift) in [("db /* c */ execute q", 8), ("db execute /* c */ q", 0)] {
            check(
                g,
                &source.replace("db execute q", expr),
                &[call(
                    "execute",
                    Some("db"),
                    (start + 3 + shift, 2, column + shift),
                    start..start + 20,
                )],
            );
        }
    }
    check(
        Scala,
        &POST.replace("x toString", "x /* c */ toString"),
        &[call("toString", Some("x"), (39, 2, 29), 29..47)],
    );
    check(
        Kotlin,
        &KT.replace("execute q", "execute load(q)"),
        &[
            call("execute", Some("db"), (34, 2, 8), 31..49),
            call("load", None, (42, 2, 16), 42..49),
        ],
    );
    check(
        Kotlin,
        &KT.replace("db execute", "conn() execute"),
        &[
            call("conn", None, (31, 2, 5), 31..37),
            call("execute", None, (38, 2, 12), 31..47),
        ],
    );
}

#[test]
fn infix_fail_closed() {
    let i = inventory(Scala, "object A {\n  def f() = conn() ++\n}\n");
    assert!(!i.complete);
    assert_eq!(
        i.diagnostics,
        [Diagnostic {
            cause: UnknownCause::UnsupportedConstruct,
            location: Location {
                offset: 23,
                line: 2,
                column: 13
            },
        }]
    );
    assert_eq!(i.calls, [call("conn", None, (23, 2, 13), 23..29)]);
}

#[test]
fn infix_symbolic_unchanged() {
    // Symbolic infix operators are outside the explicit call syntax model.
    for op in ["+", "::"] {
        check(Scala, &TICK.replace("`max`", op), &[]);
    }
    for expr in ["a in b", "a + b", "a..b", "a is B", "a ?: b"] {
        check(Kotlin, &TO.replace("a to b", expr), &[]);
    }
}

#[test]
fn infix_other_grammars_unchanged() {
    check(Swift, "let n = a + b\n", &[]);
    check(Ruby, "n = a + b\n", &[]);
    check(Elixir, "n = a + b\n", &[]);
}
