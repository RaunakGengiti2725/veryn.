use super::*;
use RequireOrigin::{HostCandidate as Yes, Unproven as No};

fn check(source: &str, expected: &[RequireOrigin]) {
    let out = lower(source);
    for map in out.locations.values() {
        assert!(map.requires.keys().eq(map.require_origins.keys()));
    }
    let actual: Vec<_> = out
        .symbols
        .calls
        .iter()
        .filter_map(|c| {
            out.locations[c.site.function()]
                .require_origins
                .get(&c.site)
                .copied()
        })
        .collect();
    assert_eq!(actual, expected, "{source}");
}

fn both(source: &str, expected: &[RequireOrigin]) {
    check(source, expected);
    check(
        &format!("import {{other}} from 'other'; {source}"),
        expected,
    );
}

#[test]
fn runtime_competitors_and_erased_uses_are_distinct_from_type_only_imports() {
    for src in [
        "import type {require} from 'p';",
        "import {type require} from 'p';",
        "type require = string;",
    ] {
        both(
            &format!("{src} interface A {{[f(require('p'))]:any}} require('p')"),
            &[No, Yes],
        );
    }
    for src in [
        "import {require} from 'p';",
        "declare const require:any;",
        "const require=f;",
    ] {
        both(&format!("{src} require('p')"), &[No]);
    }
    both(
        "function f(require:any){require('p')} function g(){require('p');var require=x} try{}catch(require){require('p')} require('p')",
        &[No, No, No, Yes],
    );
}

#[test]
fn unresolved_reopened_members_compete_in_either_order() {
    for (member, body) in [
        (
            "namespace N {export const require=f}",
            "namespace N {function g(){require('p')}}",
        ),
        ("enum N {require=1}", "enum N {X=require('p')}"),
        (
            "namespace A {export namespace B {export const require=f}} namespace N {export import B=A.B}",
            "namespace N.B {require('p')}",
        ),
    ] {
        for src in [format!("{member} {body}"), format!("{body} {member}")] {
            both(&format!("{src} require('p')"), &[No, Yes]);
        }
    }
    both(
        "namespace N {const require=f} namespace N {require('p')} require('p')",
        &[Yes, Yes],
    );
    both(
        "import type {require} from 'm';namespace N {export const require=f} namespace N {require('p')} require('p')",
        &[No, Yes],
    );
}

#[test]
fn unresolved_writes_anywhere_include_iteration_and_pattern_leaves() {
    for write in [
        "require=x;",
        "require+=x;",
        "require??=x;",
        "++require;",
        "require--;",
        "({require}=x);",
        "({a:require=x}=y);",
        "({...require}=x);",
        "[...require]=x;",
        "for(require of xs){}",
        "for(require in xs){}",
        "for({x:[...require]} of xs){}",
        "for((require as any) of xs){}",
        "async function f(){for await(require of xs){}}",
        "function f(){require=x}",
    ] {
        both(&format!("require('p');{write}require('p')"), &[No, No]);
        both(
            &format!("import type {{require}} from 'p';require('p');{write}"),
            &[No],
        );
    }
    both(
        "function f(require:any){require=x} for(let require of xs){require++} require('p')",
        &[Yes],
    );
    both(
        "require.x=x;obj[require]=x;({[require]:x}=y);for(require.x of xs){}require('p')",
        &[Yes],
    );
}

#[test]
fn delete_targets_and_potential_intrinsic_eval() {
    for target in ["require", "(require!)", "(require as any)"] {
        check(&format!("require('p');delete {target}"), &[No]);
    }
    check(
        "function f(require:any){delete require}require('p')",
        &[Yes],
    );
    both(
        "delete require.x;delete obj[require];delete obj[require('p')];require('p')",
        &[Yes, Yes],
    );
    both("require('p');function f(){(eval)(x)}", &[No]);
    both(
        "declare function eval(x:any):any;eval(x);require('p')",
        &[No],
    );
    check("function f(eval:any){eval(x)}require('p')", &[No]);
    check("const eval=()=>0;eval(x);require('p')", &[No]);
    both("eval?.(x);(0,eval)(x);obj.eval(x);require('p')", &[Yes]);
    for src in [
        "with(obj){require('p')}",
        "import {x} from 'p';function f(eval:any){eval(x)}require('p')",
        "import {x} from 'p';delete require;require('p')",
    ] {
        assert_eq!(
            file(&RepoPath::new("a.ts").unwrap(), src.as_bytes(), |_| {
                SiteKind::Call
            }),
            Err(UnknownCause::ParseError)
        );
    }
}

#[test]
fn missing_metadata_is_never_an_unresolved_reference() {
    let path = RepoPath::new("a.ts").unwrap();
    for src in ["require('p')", "import {other} from 'p';require('p')"] {
        check(src, &[Yes]);
        let out = parse::with_index(&path, src.as_bytes(), |sem, offset, symbols, bindings| {
            for node in sem.nodes().iter() {
                if let AstKind::IdentifierReference(i) = node.kind()
                    && i.name.as_str() == "require"
                {
                    i.reference_id.set(None);
                }
            }
            lower_module(&path, src.as_bytes(), sem, offset, symbols, bindings)
        })
        .unwrap();
        let key = &out.symbols.calls[0].site;
        let map = &out.locations[key.function()];
        assert_eq!(map.requires[key].binding, RequireBinding::MissingReference);
        assert_eq!(map.require_origins[key], No);
    }
}

#[test]
fn classification_keeps_inner_node_and_non_emitted_requests() {
    use std::cell::Cell;
    let src = "\u{feff}require('p')(); (require!)('\\ud800'); require(x); require?.('q'); function f(){return;require('dead')}";
    let n = Cell::new(0);
    let out = file(&RepoPath::new("a.ts").unwrap(), src.as_bytes(), move |_| {
        let i = n.get();
        n.set(i + 1);
        if i % 2 == 0 {
            SiteKind::Guard
        } else {
            SiteKind::Call
        }
    })
    .unwrap();
    let calls = &out.symbols.calls;
    assert_eq!(calls.len(), 6);
    assert_eq!(calls[0].start, 3);
    assert_eq!(calls[0].start, calls[1].start);
    for (c, expected) in
        calls
            .iter()
            .zip([None, Some(Yes), Some(Yes), Some(Yes), Some(No), Some(Yes)])
    {
        let map = &out.locations[c.site.function()];
        assert_eq!(map.require_origins.get(&c.site).copied(), expected);
        assert_eq!(map.requires.contains_key(&c.site), expected.is_some());
    }
    let map = &out.locations[calls[1].site.function()];
    assert_eq!(
        map.requires[&calls[2].site].argument,
        RequireArgument::Literal(None)
    );
    assert_eq!(
        map.requires[&calls[3].site].argument,
        RequireArgument::Dynamic { count: 1 }
    );
    assert!(
        !out.locations[calls[5].site.function()]
            .literals
            .contains_key(&calls[5].site)
    );
}
