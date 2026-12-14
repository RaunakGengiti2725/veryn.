//! JS-TRY-FOR: the JavaScript wave-1 table admits `try_statement`,
//! `catch_clause`, `finally_clause`, `throw_statement` and
//! `for_in_statement` with the TypeScript baseline fields and loop order.
//! For identical text the JavaScript lowering must equal the TypeScript
//! lowering on the shared route: the same bodies, the same IR, the same gaps.
//! Loop forms this change does not admit stay Unsupported for their owner.
use veryn_core::{evidence::UnknownCause, id::RepoPath};
use veryn_lang::{
    shared::{Kind, lower},
    universal::Grammar,
};

fn path() -> RepoPath {
    // One path for both grammars so that locations compare equal.
    RepoPath::new("demo").unwrap()
}

fn lowered(g: Grammar, src: &str) -> lower::Lowered {
    lower::lower(g, &path(), src.as_bytes()).unwrap()
}

/// Everything a verdict can read from a lowering, independent of syntax
/// operation numbering (TypeScript wraps parameters in `required_parameter`,
/// so operation indices differ while the semantics must not): each body's
/// owner and IR, each gap's owner, cause and position, and each kept call
/// site.
fn render(l: &lower::Lowered) -> String {
    let mut out = String::new();
    for b in &l.bodies {
        out.push_str(&format!("body {:?}\n{:?}\n", b.owner, b.ir));
    }
    for g in &l.gaps {
        out.push_str(&format!(
            "gap {:?} {:?} {}:{}\n",
            g.owner, g.cause, g.location.line, g.location.column
        ));
    }
    out.push_str(&format!("sites {:?}\n", l.sites));
    out
}

/// The gaps of a lowering as (owner, cause, line, column).
fn gaps(l: &lower::Lowered) -> Vec<(Option<usize>, UnknownCause, usize, usize)> {
    l.gaps
        .iter()
        .map(|g| (g.owner, g.cause, g.location.line, g.location.column))
        .collect()
}

/// Lower `src` as JavaScript and as TypeScript and require equal results.
fn twin(src: &str) -> lower::Lowered {
    let js = lowered(Grammar::Javascript, src);
    let ts = lowered(Grammar::Typescript, src);
    assert_eq!(render(&js), render(&ts), "{src}");
    js
}

macro_rules! cases {
    ($file:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/conformance/",
            $file
        ))
    };
}

#[test]
fn js_cases_have_no_lexical_gaps() {
    let l = lower::lower(
        Grammar::Javascript,
        &RepoPath::new("cases.js").unwrap(),
        cases!("javascript/cases.js"),
    )
    .unwrap();
    assert!(l.inventory.lexical.unsupported.is_empty());
    // No body owned by the try or loop functions keeps a construct gap.
    let names = [
        "stableLoop",
        "failureExits",
        "loopRebound",
        "failureSwallowed",
    ];
    for name in names {
        let def = l
            .inventory
            .mapped
            .index
            .definitions
            .iter()
            .position(|d| d.key.qualified_symbol() == name)
            .unwrap_or_else(|| panic!("{name}"));
        assert!(
            !l.gaps.iter().any(|g| g.owner == Some(def)
                && g.cause == UnknownCause::UnsupportedConstruct
                && g.operation.is_some_and(|o| {
                    let syntax = &l.inventory.mapped.operations[o].syntax;
                    matches!(
                        &**syntax,
                        "try_statement"
                            | "catch_clause"
                            | "finally_clause"
                            | "throw_statement"
                            | "for_in_statement"
                    )
                })),
            "{name}"
        );
    }
}

#[test]
fn js_try_shapes_lower_like_ts() {
    for src in [
        "function f(a){try{g(a);}catch(e){h(e);}}",
        "function f(a){try{g(a);}finally{h(a);}}",
        "function f(a){try{g(a);}catch(e){h(e);}finally{k(a);}}",
        "function f(a){try{g(a);}catch{h(a);}}",
        "function f(a){try{g(a);}catch({message}){h(message);}}",
        "function f(a){try{if(a){throw a;}g(a);}catch(e){throw e;}}",
        "function f(a){try{try{g(a);}catch(e){h(e);}}catch(e){k(e);}}",
        "function f(a){try{return g(a);}finally{return h(a);}}",
        "function f(a){try{g(a);}catch(e){return;}sink(a);}",
    ] {
        let l = twin(src);
        assert!(!l.bodies.is_empty(), "{src}");
    }
    // A try with a handler and a throw lowers without any construct gap.
    let l = twin("function f(a){try{g(a);}catch(e){throw e;}finally{h(a);}}");
    assert_eq!(gaps(&l), []);
}

#[test]
fn js_for_in_of_lower_like_ts() {
    for src in [
        "function f(xs){for(const x of xs){g(x);}}",
        "function f(xs){let x;for(x of xs){g(x);}}",
        "function f(o){for(let k in o){g(k);}}",
        "function f(){for(var x of h()){g(x);}}",
        "async function f(xs){for await(const x of xs){g(x);}}",
        "function f(es){for(const [k, v] of es){g(k, v);}}",
    ] {
        twin(src);
    }
    // The plain for-of loop lowers with no gap at all.
    let l = twin("function f(xs){for(const x of xs){g(x);}}");
    assert_eq!(gaps(&l), []);
}

#[test]
fn js_other_loops_stay_unsupported() {
    for (src, node) in [
        ("function f(a){for(;;){g(a);}}", "for_statement"),
        ("function f(a){while(a){g(a);}}", "while_statement"),
        ("function f(a){do{g(a);}while(a);}", "do_statement"),
        (
            "function f(xs){outer:for(const x of xs){g(x);}}",
            "labeled_statement",
        ),
    ] {
        let l = lowered(Grammar::Javascript, src);
        let def = l
            .inventory
            .mapped
            .index
            .definitions
            .iter()
            .position(|d| d.key.qualified_symbol() == "f")
            .unwrap();
        // The loop node itself walks to Unsupported ...
        assert!(
            l.inventory
                .mapped
                .operations
                .iter()
                .any(|o| o.syntax == node && o.kind == Kind::Unsupported),
            "{src}"
        );
        // ... and its owner keeps a construct gap, so it can never prove.
        assert!(
            l.gaps
                .iter()
                .any(|g| g.owner == Some(def) && g.cause == UnknownCause::UnsupportedConstruct),
            "{src}: {:?}",
            gaps(&l)
        );
    }
}
