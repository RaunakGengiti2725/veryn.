use super::*;
use RequireArgument::{Dynamic, Literal};
use RequireBinding::{Bound, MissingReference, Unresolved};

fn literal(value: &str) -> RequireArgument {
    Literal(Some(value.to_owned()))
}

fn requests(source: &str) -> Vec<RequireSite> {
    let output = lower(source);
    let mut sites = Vec::new();
    for map in output.locations.values() {
        for (key, request) in &map.requires {
            sites.push((map.sites[key].start, request.clone()));
        }
    }
    sites.sort_by_key(|(start, _)| *start);
    sites.into_iter().map(|(_, request)| request).collect()
}

#[test]
fn same_start_and_optional_chains_keep_the_inner_site() {
    let source = "require('a')(); require('a'); require('a')?.();";
    let output = lower(source);
    let map = output.locations.values().next().unwrap();
    assert_eq!(map.sites.len(), 5);
    assert_eq!(map.requires.len(), 3);
    for (site, location) in &map.sites {
        let direct = site.callee_hint() == "require";
        let expected = if direct {
            [(0, 12), (16, 28), (30, 42)][site.ordinal() as usize]
        } else {
            [(0, 14), (30, 46)][site.ordinal() as usize]
        };
        assert_eq!((location.start, location.end), expected);
        assert_eq!(map.requires.contains_key(site), direct);
        if direct {
            assert_eq!(
                map.requires[site],
                RequireSite {
                    binding: Unresolved,
                    optional: false,
                    argument: literal("a")
                }
            );
        }
        let emitted = output
            .module
            .functions()
            .iter()
            .flat_map(|f| f.blocks())
            .flat_map(|b| b.instrs())
            .any(|i| matches!(i,Instr::Call{site:k,..} if k==site));
        assert_eq!(emitted, location.start != 30);
        assert_eq!(map.literals.contains_key(site), direct && emitted);
    }
    let sites =
        requests("require?.('x'); require('x')?.p; require?.('x')(); (require as any)?.('x')");
    assert_eq!(
        sites.iter().map(|r| r.optional).collect::<Vec<_>>(),
        [true, false, true, true]
    );
    assert!(sites.iter().all(|r| r.argument == literal("x")));
}

#[test]
fn property_construction_alias_and_indirect_calls_stay_indexed() {
    let output = lower(
        "obj.require('x'); obj['require']('x'); require.resolve('x'); new require('x'); (0,require)('x'); const r=require; r('x'); (obj.require as any)('x')",
    );
    let map = output.locations.values().next().unwrap();
    assert_eq!(map.sites.len(), 7);
    assert!(map.requires.is_empty());
}

#[test]
fn classification_is_applied_once_before_attaching_syntax() {
    let n = std::cell::Cell::new(0);
    let source = "obj.require('x'); require('a'); require('b');";
    let output = file(
        &RepoPath::new("a.ts").unwrap(),
        source.as_bytes(),
        move |_| {
            let i = n.get();
            n.set(i + 1);
            [SiteKind::Sink, SiteKind::Guard, SiteKind::Sink][i]
        },
    )
    .unwrap();
    let map = output.locations.values().next().unwrap();
    assert_eq!(map.sites.len(), 3);
    assert_eq!(map.requires.len(), 2);
    for (site, loc) in &map.sites {
        assert_eq!(site.callee_hint(), "require");
        let (kind, ordinal, arg) = match loc.start {
            0 => (SiteKind::Sink, 0, None),
            18 => (SiteKind::Guard, 0, Some(literal("a"))),
            32 => (SiteKind::Sink, 1, Some(literal("b"))),
            _ => panic!("unexpected site"),
        };
        assert_eq!((site.kind(), site.ordinal()), (kind, ordinal));
        assert_eq!(map.requires.get(site).map(|r| &r.argument), arg.as_ref());
    }
}

#[test]
fn transparent_wrappers_and_cooked_text_preserve_literal_shape() {
    let source = r#"((require as any)!)((('a\x62' as const) satisfies string)); (<any>require)(<string>'c');
        (require!)('d'); require(('e' as string),); requ\u0069re('a\u0000b'); require(''); require('\uD800');
        require('\uD83D\uDE00'); require('😀'); require('�'); require('\\uD800');"#;
    let args: Vec<_> = requests(source).into_iter().map(|r| r.argument).collect();
    assert_eq!(
        args,
        [
            literal("ab"),
            literal("c"),
            literal("d"),
            literal("e"),
            literal("a\0b"),
            literal(""),
            Literal(None),
            literal("😀"),
            literal("😀"),
            literal("�"),
            literal(r"\uD800")
        ]
    );
}

#[test]
fn a_first_literal_is_insufficient_and_templates_are_dynamic() {
    let source = "require('a'); require(); require('a',2); require(...['a']); require(x); require('a'+x); require(`a`); require(`a${x}`); require('a',...xs); require(<string>(x,'a'));";
    let output = lower(source);
    let map = output.locations.values().next().unwrap();
    assert_eq!(map.requires.len(), 10);
    for (site, r) in &map.requires {
        let i = site.ordinal() as usize;
        let count = [1, 0, 2, 1, 1, 1, 1, 1, 2, 1][i];
        assert_eq!(
            r.argument,
            if i == 0 {
                literal("a")
            } else {
                Dynamic { count }
            }
        );
        let spread = match i {
            3 => Some(vec![0]),
            8 => Some(vec![1]),
            _ => None,
        };
        assert_eq!(map.spread.get(site), spread.as_ref());
        if i == 2 {
            assert_eq!(map.literals[site][&0].kind, LiteralKind::String);
        }
    }
}

#[test]
fn binding_follows_semantic_references_including_hoisting_and_tdz() {
    assert_eq!(RequireBinding::from_reference(None), MissingReference);
    let bindings = |s| {
        requests(s)
            .into_iter()
            .map(|r| r.binding)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        bindings(
            "require('a'); function f(require){require('b'); function g(){require('c')}} require('d');"
        ),
        [Unresolved, Bound, Bound, Unresolved]
    );
    assert_eq!(
        bindings(
            "function f(){ require('a'); var require; } function g(){require('b'); function require(){} }"
        ),
        [Bound, Bound]
    );
    assert_eq!(
        bindings(
            "function f(){require('a'); {require('b'); let require;} try{}catch(require){require('c')} require('d')}"
        ),
        [Unresolved, Bound, Bound, Unresolved]
    );
    assert_eq!(
        bindings("declare function require(x:string):any; require('a');"),
        [Bound]
    );
    assert_eq!(
        bindings("import type {require} from './types'; require('a');"),
        [Unresolved]
    );
    assert_eq!(
        bindings("import {require} from './x'; require('a');"),
        [Bound]
    );
}

#[test]
fn syntax_survives_erasure_defaults_unsupported_and_unreachable_code() {
    for (source, owner, spans) in [
        (
            "declare class C { [require('x')](): void; } require('y');",
            "<module>",
            &[(19, 31), (44, 56)][..],
        ),
        (
            "function f(x=require('a')){require('b'); return; require('c')}",
            "f",
            &[(13, 25), (27, 39), (49, 61)],
        ),
        (
            "function f(){try{}finally{} require('x');}",
            "f",
            &[(28, 40)],
        ),
        (
            "\u{feff}const π='é'; require('雪'); require('雪');",
            "<module>",
            &[(18, 32), (34, 48)],
        ),
    ] {
        let output = lower(source);
        let (_, map) = output
            .locations
            .iter()
            .find(|(key, _)| key.qualified_symbol() == owner)
            .unwrap();
        assert_eq!(map.requires.len(), spans.len());
        for site in map.requires.keys() {
            let loc = map.sites[site];
            assert_eq!((loc.start, loc.end), spans[site.ordinal() as usize]);
            assert_eq!(site.function().qualified_symbol(), owner);
        }
    }
}

#[test]
fn a_depth_capped_owner_retains_the_index_without_emitted_literals() {
    let source = format!(
        "function deep(){{return {}require('a'){};}}",
        "(".repeat(64),
        ")".repeat(64)
    );
    let output = lower(&source);
    let deep = &output.symbols.functions[1].key;
    assert_eq!(
        output.module.coverage().not_lowered.get(deep),
        Some(&UnknownCause::DepthCap)
    );
    let map = &output.locations[deep];
    assert!(map.literals.is_empty());
    assert_eq!(map.requires.len(), 1);
    let (key, request) = map.requires.first_key_value().unwrap();
    assert_eq!(request.argument, literal("a"));
    assert_eq!(key.function(), deep);
    assert!(map.sites.contains_key(key));
}
