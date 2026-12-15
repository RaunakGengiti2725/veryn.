use veryn_core::{evidence::UnknownCause, id::RepoPath, ir::Instr};
use veryn_lang::{
    frontend::UastFrontend,
    shared::{
        adapter,
        lower::{Lowered, lower},
    },
    ts::TypeScript,
    universal::Grammar::{self, Python, Tsx, Typescript},
};

// Original call names in index order, followed by the exact marked indices.
type Row = (&'static str, &'static [&'static str], &'static [usize]);
const ROWS: &[Row] = &[
    ("f?.(x)", &["f"], &[0]),
    ("ns?.f(x)", &["f"], &[0]),
    ("a?.b.f(x)", &["f"], &[0]),
    ("a?.b(x).c(y)", &["b", "c"], &[0, 1]),
    ("f(a?.b)", &["f"], &[]),
    ("(ns?.f)(x)", &["f"], &[]),
    ("f(x)", &["f"], &[]),
    ("a.b?.(x)", &["b"], &[0]),
    ("f?.(g(x))", &["f", "g"], &[0]),
    ("const v = a ?? b; f(x)", &["f"], &[]),
    ("(a?.b)(x)", &["b"], &[0]),
    ("f(g?.(x))", &["f", "g"], &[1]),
    ("a?.b!.f(x)", &["f"], &[0]),
    ("return; f?.(x)", &["f"], &[]),
];
const PY: &[&str] = &[
    "f(x)",
    "ns.f(x)",
    "a.b.f(x)",
    "f(a if a is not None else b)",
];

fn unit(g: Grammar, code: &str) -> (String, Lowered) {
    let src = if g == Python {
        format!("def run(a,b,x,y,f,ns):\n {code}")
    } else {
        format!(
            "import * as ns from './m'; import {{ f, g }} from './m'; function run(a,b,x,y){{{code};}}"
        )
    };
    let path = RepoPath::new(&format!("x.{}", g.extensions()[0])).unwrap();
    let u = lower(g, &path, src.as_bytes()).unwrap();
    (src, u)
}

#[test]
fn optional_links_mark_their_calls() {
    for g in [Typescript, Tsx] {
        for &(code, names, marked) in ROWS {
            let (_, u) = unit(g, code);
            let calls = &u.inventory.mapped.index.calls;
            assert_eq!(
                calls
                    .iter()
                    .map(|c| c.name.as_deref().unwrap())
                    .collect::<Vec<_>>(),
                names,
                "{g:?} {code}"
            );
            assert_eq!(u.sites.len(), names.len());
            for site in &u.sites {
                assert_eq!(
                    site.is_some(),
                    !matches!(code, "(ns?.f)(x)" | "return; f?.(x)"),
                    "{g:?} {code}"
                );
            }
            assert_eq!(
                u.optional_calls,
                marked.iter().copied().collect(),
                "{g:?} {code}"
            );
        }
    }
}

#[test]
fn python_has_no_optional_calls() {
    for &code in PY {
        let (_, u) = unit(Python, code);
        assert_eq!(u.sites.len(), 1);
        assert!(u.optional_calls.is_empty(), "{code}");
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

#[test]
fn other_grammar_optional_links() {
    use Grammar::{Csharp, Dart, Kotlin, Php, Ruby, Swift};
    for (g, code) in [
        (Kotlin, "fun run() { a?.f(x) }"),
        (Csharp, "class A { void Run() { a?.F(x); } }"),
        (Swift, "a?.f(x)"),
        (Dart, "void run() { a?.f(x); }"),
        (Php, "<?php $a?->f($x);"),
        (Ruby, "a&.f(x)"),
    ] {
        let path = RepoPath::new(&format!("x.{}", g.extensions()[0])).unwrap();
        // Kotlin and Dart map syntax but do not lower function bodies.
        if WAVE1_ACTIVE.contains(&g) || matches!(g, Kotlin | Dart) {
            assert!(adapter(g).is_some(), "{g:?}");
        } else {
            assert!(adapter(g).is_none(), "{g:?}");
        }
        let u = lower(g, &path, code.as_bytes()).unwrap();
        assert!(
            u.gaps
                .iter()
                .any(|gap| gap.cause == UnknownCause::UnsupportedConstruct),
            "{g:?}"
        );
        assert!(u.sites.iter().all(Option::is_none), "{g:?}");
        assert!(u.optional_calls.is_empty(), "{g:?}");
    }
}

#[test]
fn optional_calls_match_oxc() {
    for g in [Typescript, Tsx] {
        for &(code, _, _) in ROWS {
            let (src, u) = unit(g, code);
            // Both fixtures use TypeScript syntax. Oxc's frontend accepts the .ts path.
            let mut calls = TypeScript
                .analyze(&[(&RepoPath::new("x.ts").unwrap(), src.as_bytes())])
                .pop()
                .unwrap()
                .unwrap()
                .calls;
            for (i, c) in u.inventory.mapped.index.calls.iter().enumerate() {
                // The two calls in a?.b(x).c(y) share a start and identical Oxc facts.
                let pos = calls
                    .iter()
                    .position(|o| o.start as usize == c.span.start)
                    .unwrap();
                let o = calls.remove(pos);
                let marked = u.optional_calls.contains(&i);
                let kept = u.sites[i].is_some();
                eprintln!(
                    "{g:?} {code} {i} @{} kept={kept} marked={marked} optional={:?} resolved={:?}",
                    o.start, o.optional_import, o.resolved
                );
                if kept && o.optional_import.is_some() {
                    assert!(marked, "{g:?} {code} {i}");
                }
                if marked {
                    assert!(o.resolved.is_none(), "{g:?} {code} {i}");
                }
            }
            assert!(calls.is_empty());
        }
    }
}

#[test]
fn optional_calls_are_kept_calls() {
    for (g, code) in [Typescript, Tsx]
        .into_iter()
        .flat_map(|g| ROWS.iter().map(move |r| (g, r.0)))
        .chain(PY.iter().map(|&code| (Python, code)))
    {
        let (_, u) = unit(g, code);
        for i in u.optional_calls {
            let (b, r) = u.sites[i].unwrap();
            assert!(
                matches!(
                    u.bodies[b].ir.block(r.block).unwrap().instrs()[r.index as usize],
                    Instr::Call { .. }
                ),
                "{g:?} {code} {i}"
            );
        }
    }
}
