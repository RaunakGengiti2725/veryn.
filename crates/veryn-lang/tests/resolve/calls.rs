use super::{
    FileEntry, Language, PROBES, PolicySource, SkipReason, Snapshot, path, paths, snapshot,
};
use veryn_core::{
    evidence::UnknownCause,
    id::{SemanticKey, SiteKey, SiteKind},
    ir::{Callee, FunctionIr, Instr},
};
use veryn_lang::{
    resolve::{
        Failure,
        calls::CallResolution,
        graph::{ExportFailure, ExportGraph, Lookup},
    },
    symbols::ImportEligibility::*,
    ts::lower,
};

const MAIN: &str = "src/main.ts";
const LIB: (&str, &str) = (
    "src/b.ts",
    "export function f(){} export default function run(){}",
);

fn sources(files: &[(&str, &str)]) -> Snapshot {
    Snapshot::new(
        files
            .iter()
            .map(|&(name, text)| {
                let language = if name.ends_with(".js") {
                    Language::JavaScript
                } else {
                    Language::TypeScript
                };
                (path(name), FileEntry::new(text, language))
            })
            .collect(),
        Default::default(),
        Default::default(),
        PolicySource::new(path("policy.toml"), ""),
    )
}

fn key(module: &str, name: &str, ordinal: u32) -> SemanticKey {
    SemanticKey::new(path(module), name, ordinal).unwrap()
}

fn batch(graph: &ExportGraph<'_>, limit: usize) -> Vec<CallResolution> {
    let importer = path(MAIN);
    let calls = graph.resolve_calls(&importer, limit).unwrap();
    let index = graph.index(&importer).unwrap().as_ref().unwrap();
    assert_eq!(calls.len(), index.calls.len());
    for (result, original) in calls.iter().zip(&index.calls) {
        assert_eq!(&result.call, original);
        assert_eq!(
            result.lookup.is_some(),
            original.import_eligibility == Eligible
        );
    }
    calls
}

fn calls<const N: usize>(source: &str) -> [CallResolution; N] {
    let snapshot = sources(&[(MAIN, source), LIB]);
    batch(&ExportGraph::new(&snapshot), 0).try_into().unwrap()
}

fn emitted_calls(f: &FunctionIr) -> Vec<(&SiteKey, &Callee)> {
    f.blocks()
        .iter()
        .flat_map(|b| b.instrs())
        .filter_map(|instr| match instr {
            Instr::Call { site, callee, .. } => Some((site, callee)),
            _ => None,
        })
        .collect()
}

#[test]
fn wrapped_projections_use_the_local_root_before_graph_restrictions() {
    for (declaration, blocked) in [
        ("namespace N {export const g=1}", true),
        (
            "namespace X.C {export const g=1} namespace N {export import A=X.C}",
            true,
        ),
        ("namespace N.A {export type g=number}", false),
    ] {
        let source = format!(
            "import * as g from './b'; import * as ok from './b'; {declaration}
             namespace N.A {{export function use(x,xs){{
                ((g! as any).f!).save(x); ok.f.save(x);
                (g as any).f.save(x,...xs); g['f'].save(x,...xs);
             }}}}"
        );
        let rows = calls::<4>(&source);
        let out = lower::file(&path(MAIN), source.as_bytes(), |_| SiteKind::Sink).unwrap();
        let owner = key(MAIN, "N::A::use", 0);
        let f = out
            .module
            .functions()
            .iter()
            .find(|f| f.key() == &owner)
            .unwrap();
        let emitted = emitted_calls(f);
        let root = if blocked { NamespaceShadow } else { Projection };
        assert_eq!(emitted.len(), 4);
        assert_eq!(out.symbols.calls.len(), 4);
        for (i, reason) in [root, Projection, root, Computed].into_iter().enumerate() {
            let indexed = &rows[i].call;
            let classified = &out.symbols.calls[i];
            let (site, callee) = emitted[i];
            assert_eq!(rows[i].lookup, None);
            assert_eq!(indexed.resolved, rows[1].call.resolved);
            assert_eq!(indexed.import_eligibility, reason);
            assert_eq!(classified.import_eligibility, reason);
            assert_eq!(classified.resolved, indexed.resolved);
            assert_eq!(site, &classified.site);
            assert_eq!(
                site,
                &SiteKey::new(owner.clone(), SiteKind::Sink, "save", i as u32)
            );
            let map = &out.locations[&owner];
            assert_eq!(map.sites[site].start, indexed.start);
            if i >= 2 {
                assert_eq!(map.spread[site], [1]);
            }
            match (i, blocked) {
                (3, _) => assert!(matches!(callee, Callee::Dynamic(_))),
                (0 | 2, true) => assert!(matches!(
                    callee,
                    Callee::Opaque {
                        receiver: Some(_),
                        ..
                    }
                )),
                (2, false) => assert!(matches!(callee, Callee::Opaque { receiver: None, .. })),
                _ => assert_eq!(Some(callee), indexed.resolved.as_ref()),
            }
        }
    }
}

#[test]
fn ambiguous_and_attributed_imports_never_borrow_a_clean_alias() {
    use veryn_core::ir::{OpaqueReason, Operand, UnsupportedReason};
    for declaration in [
        "import {f as g} from './b' with {};",
        "import {f as g} from './b'; var g=0;",
        "import {f as g} from './b'; namespace g {export const x=1}",
    ] {
        let src = format!(
            "{declaration} import {{f as ok}} from './b';
             function use(w,xs){{g(w);ok(w);g.save(w);ok.save(w);g(w,...xs)}}"
        );
        let out = lower::file(&path(MAIN), src.as_bytes(), |_| SiteKind::Guard).unwrap();
        let f = out
            .module
            .functions()
            .iter()
            .find(|f| f.key().qualified_symbol() == "use")
            .unwrap();
        let emitted = emitted_calls(f);
        assert_eq!(emitted.len(), 5);
        assert_eq!(out.symbols.calls.len(), 5);
        for (i, (site, callee)) in emitted.iter().copied().enumerate() {
            let call = &out.symbols.calls[i];
            assert_eq!(&call.site, site);
            assert_eq!(site.kind(), SiteKind::Guard);
            assert_eq!(site.ordinal(), [0, 1, 0, 1, 2][i]);
            assert_eq!(
                call.resolved,
                out.symbols.calls[if i == 2 || i == 3 { 3 } else { 1 }].resolved
            );
            if i == 1 || i == 3 {
                assert!(call.import_eligibility.has_runtime_origin());
                assert_eq!(Some(callee), call.resolved.as_ref());
            } else {
                assert_eq!(call.import_eligibility, UnprovenBinding);
                assert!(matches!(callee, Callee::Opaque { .. }));
                let Callee::Opaque {
                    reason,
                    name,
                    receiver,
                } = callee
                else {
                    unreachable!()
                };
                if i == 2 {
                    assert_eq!(*reason, OpaqueReason::MethodOnValue);
                    assert_eq!(name, "save");
                } else {
                    assert_eq!(*reason, OpaqueReason::UnresolvedGlobal);
                    assert_eq!(name, "g");
                }
                if i == 2 || declaration.contains("var g") {
                    let Some(Operand::Local(value)) = receiver else {
                        panic!("missing protected value")
                    };
                    let mut before = f.blocks()[0]
                        .instrs()
                        .iter()
                        .take_while(|inst| !matches!(inst, Instr::Call {site: s, ..} if s == site));
                    assert!(before.any(|inst| matches!(inst, Instr::Unsupported {
                        dst: Some(id), reason: UnsupportedReason::Expression, ..
                    } if id == value)));
                } else {
                    assert_eq!(*receiver, None);
                }
            }
        }
    }
}

#[test]
fn merged_enum_members_block_method_origins_inside_nested_functions_only() {
    for (member, expected) in [("g", EnumShadow), ("h", Projection)] {
        let src = format!(
            "import {{f as g}} from './b'; enum E {{{member}=1}}
             enum E {{v=(()=>g.save())()}} function outside(){{g.save()}}"
        );
        let out = lower::file(&path(MAIN), src.as_bytes(), |_| SiteKind::Call).unwrap();
        let sites: Vec<_> = out
            .symbols
            .calls
            .iter()
            .filter(|c| c.site.callee_hint() == "save")
            .collect();
        assert_eq!(sites.len(), 2);
        for (site, reason) in sites.into_iter().zip([expected, Projection]) {
            assert_eq!(site.import_eligibility, reason);
            let f = out
                .module
                .functions()
                .iter()
                .find(|f| f.key() == site.site.function())
                .unwrap();
            let emitted = emitted_calls(f);
            assert_eq!(emitted.len(), 1);
            assert_eq!(emitted[0].0, &site.site);
            assert_eq!(
                matches!(emitted[0].1, Callee::Import { .. }),
                reason == Projection
            );
        }
    }
}

fn lookup(result: &CallResolution) -> &Lookup {
    result.lookup.as_ref().unwrap()
}

#[test]
fn direct_alias_default_and_namespace_retain_the_runtime_name() {
    let results = calls::<5>(
        "\u{feff}import d, {f, f as alias} from './b'; import * as ns from './b';
         function use(){f(); (alias as any)(); d(); ns.f(); (ns!).default()}",
    );
    for (result, (name, terminal, ordinal)) in results.iter().zip([
        ("f", "f", 0),
        ("f", "f", 1),
        ("default", "run", 0),
        ("f", "f", 2),
        ("default", "run", 1),
    ]) {
        let site = &result.call.site;
        assert_eq!(site.function(), &key(MAIN, "use", 0));
        assert_eq!(site.callee_hint(), name);
        assert_eq!(site.ordinal(), ordinal);
        assert_eq!(
            result.call.resolved,
            Some(Callee::Import {
                specifier: "./b".into(),
                imported_name: name.into(),
                member_path: vec![],
            })
        );
        let found = lookup(result);
        assert_eq!(found.target, Ok(key(LIB.0, terminal, 0)));
        assert_eq!(found.trace.len(), 1);
        let step = &found.trace[0];
        assert_eq!(step.importer, path(MAIN));
        assert_eq!(step.specifier, "./b");
        assert_eq!(step.name, name);
        assert_eq!(step.resolution.target, Ok(path(LIB.0)));
        assert!(step.resolution.missing.is_empty());
    }
}

#[test]
fn identical_offsets_and_discovery_metadata_do_not_establish_the_import_origin() {
    for (blocked, plain, offset) in [
        (
            "import {f} from './b' with {}; f()",
            "import {f} from './b'        ; f()",
            31,
        ),
        (
            "import {f} from './b'; var f=0; f()",
            "import {f} from './b'; var g=0; f()",
            32,
        ),
    ] {
        let [bad] = calls(blocked);
        let [good] = calls(plain);
        assert_eq!(good.call.start, offset);
        assert_eq!(lookup(&good).target, Ok(key(LIB.0, "f", 0)));
        assert_eq!(bad.lookup, None);
        let mut expected = good.call;
        expected.import_eligibility = UnprovenBinding;
        expected.unproven_target = true;
        assert_eq!(bad.call, expected);
    }
}

#[test]
fn the_attribute_belongs_to_one_alias_in_either_order() {
    for (first, second) in [("a", "b"), ("b", "a")] {
        for (left, right) in [(" with {}", "        "), ("        ", " with {}")] {
            let source = format!(
                "import {{f as {first}}} from './b'{left}; import {{f as {second}}} from './b'{right}; a(); b()"
            );
            let results = calls::<2>(&source);
            assert_eq!(results[0].call.resolved, results[1].call.resolved);
            let rejected = if left.trim().is_empty() {
                second
            } else {
                first
            };
            for (i, result) in results.iter().enumerate() {
                assert_eq!(result.call.start, [72, 77][i]);
                assert_eq!(result.call.site.ordinal(), i as u32);
                if ["a", "b"][i] == rejected {
                    assert_eq!(result.call.import_eligibility, UnprovenBinding);
                    assert_eq!(result.lookup, None);
                } else {
                    assert_eq!(lookup(result).target, Ok(key(LIB.0, "f", 0)));
                }
            }
        }
    }
}

#[test]
fn erased_types_can_coexist_but_runtime_conflicts_and_writes_cannot() {
    for declaration in [
        "interface f {}",
        "type f=number;",
        "namespace f{export type T=number}",
    ] {
        for source in [
            format!("{declaration} import {{f}} from './b'; f()"),
            format!("import {{f}} from './b'; {declaration} f()"),
        ] {
            let [result] = calls(&source);
            assert_eq!(lookup(&result).target, Ok(key(LIB.0, "f", 0)), "{source}");
        }
    }
    for source in [
        "var f=0; import {f} from './b'; f()",
        "import {f} from './b'; namespace f{export const n=0} f()",
        "import {f} from './b'; for (var f of xs) {} f()",
        "import {f} from './b'; f(); f=other",
        "import {f} from './b'; function write(){f=other} f()",
        "import defer * as ns from './b'; ns.f()",
        "import source value from './b'; value()",
        "import * as ns from './b' with {}; ns.f()",
        "import type {f} from './b'; f()",
        "import {type f} from './b'; f()",
    ] {
        let [result] = calls(source);
        assert_eq!(result.lookup, None, "{source}");
    }
    let [written, untouched] = calls("import {f as a, f as b} from './b'; a=other; a(); b()");
    assert_eq!(written.lookup, None);
    assert_eq!(lookup(&untouched).target, Ok(key(LIB.0, "f", 0)));
}

#[test]
fn projections_discovery_and_shadowed_or_local_hints_never_trigger_lookup() {
    let sites = calls::<12>(
        "import d, {f} from './b'; import * as ns from './b';
         f.f(); ns.f.f(); d.f(); f?.(); ns?.f(); new f(); ns(); ns[k]();
         function shadow(f){f()} function local(){var f=()=>0; f(); f=other}
         function run(){} run(); f()",
    );
    assert!(sites[..11].iter().all(|result| result.lookup.is_none()));
    for site in &sites[..3] {
        assert_eq!(site.call.import_eligibility, Projection);
        assert!(
            matches!(&site.call.resolved, Some(Callee::Import { member_path, .. }) if member_path.len() == 1)
        );
    }
    for site in &sites[3..5] {
        assert!(site.call.resolved.is_none());
        assert!(matches!(
            site.call.optional_import,
            Some(Callee::Import { .. })
        ));
    }
    assert!(sites[5].call.construction);
    assert!(sites[5..10].iter().all(|s| s.call.resolved.is_none()));
    assert!(matches!(sites[10].call.resolved, Some(Callee::Local(_))));
    assert_eq!(lookup(&sites[11]).target, Ok(key(LIB.0, "f", 0)));
}

#[test]
fn identical_namespace_sites_depend_on_invocation_syntax() {
    let [plain] = calls("import * as ns from './b'; ns.f(x)");
    assert_eq!(plain.call.start, 27);
    assert_eq!(lookup(&plain).target, Ok(key(LIB.0, "f", 0)));
    for (expression, reason) in [
        ("ns['f'](x)", Computed),
        ("ns[`f`](x)", Computed),
        ("ns.f(...x)", Spread),
        ("ns.f(x,...y)", Spread),
    ] {
        let [result] = calls(&format!("import * as ns from './b'; {expression}"));
        let mut expected = plain.call.clone();
        expected.import_eligibility = reason;
        assert_eq!(result.call, expected);
        assert_eq!(result.lookup, None);
    }
}

#[test]
fn computed_and_spread_keep_their_index_identity_and_conservative_emitted_callees() {
    let source =
        "import * as ns from './b'; function use(x) { ns.f(x); ns['f'](x); ns.f(...x); ns.f(x) }";
    let results = calls::<4>(source);
    assert_eq!(
        results.each_ref().map(|r| r.call.import_eligibility),
        [Eligible, Computed, Spread, Eligible]
    );
    assert!(
        results
            .iter()
            .all(|r| r.call.resolved == results[0].call.resolved)
    );
    assert_eq!(
        results.each_ref().map(|r| r.call.site.ordinal()),
        [0, 1, 2, 3]
    );
    assert_eq!(results[0].lookup, results[3].lookup);
    assert_eq!(lookup(&results[0]).target, Ok(key(LIB.0, "f", 0)));

    let out = lower::file(&path(MAIN), source.as_bytes(), |call| {
        if call.import_eligibility == Eligible {
            SiteKind::Guard
        } else {
            SiteKind::Sink
        }
    })
    .unwrap();
    let f = &out.module.functions()[0];
    let emitted = emitted_calls(f);
    assert_eq!(emitted.len(), 4);
    assert_eq!(out.symbols.calls.len(), 4);
    for (i, classified) in out.symbols.calls.iter().enumerate() {
        let original = &results[i].call;
        let (site, _) = emitted[i];
        assert_eq!(site, &classified.site);
        assert_eq!(site.function(), original.site.function());
        assert_eq!(
            site.kind(),
            [
                SiteKind::Guard,
                SiteKind::Sink,
                SiteKind::Sink,
                SiteKind::Guard
            ][i]
        );
        assert_eq!(site.ordinal(), [0, 0, 1, 1][i]);
        assert_eq!(site.callee_hint(), "f");
        assert_eq!(out.locations[f.key()].sites[site].start, original.start);
        assert_eq!(classified.import_eligibility, original.import_eligibility);
        assert_eq!(classified.resolved, original.resolved);
    }
    assert_eq!(Some(emitted[0].1), results[0].call.resolved.as_ref());
    assert!(matches!(emitted[1].1, Callee::Dynamic(_)));
    assert!(matches!(emitted[2].1, Callee::Opaque { .. }));
    assert_eq!(out.locations[f.key()].spread[emitted[2].0], [0]);
    assert_eq!(emitted[3].1, emitted[0].1);
}

#[test]
fn nested_calls_at_one_offset_are_independent_of_emission_order() {
    let source = "import {f} from './b'; function use(){f()()}";
    let [outer, inner] = calls(source);
    assert_eq!(outer.call.start, inner.call.start);
    assert_ne!(outer.call.site, inner.call.site);
    assert_eq!(outer.lookup, None);
    assert_eq!(lookup(&inner).target, Ok(key(LIB.0, "f", 0)));
    let out = lower::file(&path(MAIN), source.as_bytes(), |_| SiteKind::Call).unwrap();
    let f = &out.module.functions()[0];
    let map = &out.locations[f.key()].sites;
    assert_eq!(map[&outer.call.site].end, map[&inner.call.site].end + 2);
    let emitted = emitted_calls(f);
    assert_eq!(emitted.len(), 2);
    assert_eq!(
        emitted[0],
        (&inner.call.site, inner.call.resolved.as_ref().unwrap())
    );
    assert_eq!(emitted[1].0, &outer.call.site);
    assert!(matches!(emitted[1].1, Callee::Dynamic(_)));
}

#[test]
fn a_stale_local_hint_and_an_unemitted_import_are_not_proof_of_an_ir_call() {
    let source = "import {f} from './b'; function use(x,y){var run=()=>{}; switch(x){case 1:var run=y;break}run(); return; f()}";
    let [local, unreachable] = calls(source);
    assert!(matches!(local.call.resolved, Some(Callee::Local(_))));
    assert_eq!(local.lookup, None);
    assert_eq!(lookup(&unreachable).target, Ok(key(LIB.0, "f", 0)));
    let out = lower::file(&path(MAIN), source.as_bytes(), |_| SiteKind::Call).unwrap();
    let f = &out.module.functions()[0];
    let emitted = emitted_calls(f);
    assert_eq!(emitted.len(), 1);
    assert_eq!(emitted[0].0, &local.call.site);
    assert!(matches!(emitted[0].1, Callee::Dynamic(_)));
    assert!(
        out.locations[f.key()]
            .sites
            .contains_key(&unreachable.call.site)
    );
}

#[test]
fn one_import_change_selects_a_distinct_key_despite_the_same_site_and_display_name() {
    let files = [
        ("red/lib.ts", "export function f(){}"),
        ("tan/lib.ts", "{const f=()=>0} export function f(){}"),
    ];
    let resolve = |dir: &str| {
        let source = format!("import {{f}} from '../{dir}/lib'; f()");
        let mut entries = [files[0], files[1], (MAIN, source.as_str())];
        let original = sources(&entries);
        entries.reverse();
        let reordered = sources(&entries);
        let a = batch(&ExportGraph::new(&original), 0);
        assert_eq!(a, batch(&ExportGraph::new(&reordered), 0));
        assert_eq!(a.len(), 1);
        a.into_iter().next().unwrap()
    };
    let red = resolve("red");
    let tan = resolve("tan");
    assert_eq!(red.call.site, tan.call.site);
    assert_eq!(red.call.start, tan.call.start);
    assert_eq!(lookup(&red).target, Ok(key("red/lib.ts", "f", 0)));
    assert_eq!(lookup(&tan).target, Ok(key("tan/lib.ts", "f", 1)));
    assert_eq!(red, resolve("red"));
}

#[test]
fn forwarding_preserves_every_edge_at_the_exact_bound_and_on_exhaustion() {
    let snapshot = sources(&[
        (MAIN, "import {check as run} from './auth'; run()"),
        (
            "src/auth/index.ts",
            "export {default as check} from '../../lib/barrel'",
        ),
        (
            "lib/barrel/index.ts",
            "import {f as action} from '../../api/unit'; export {action as default}",
        ),
        (
            "api/unit.ts",
            "{const impl=()=>0} const impl=()=>1; export {impl as f}",
        ),
        ("src/unit.ts", "export function f(){}"),
    ]);
    let graph = ExportGraph::new(&snapshot);
    let resolve = |limit| batch(&graph, limit).pop().unwrap().lookup.unwrap();
    let full = resolve(2);
    assert_eq!(full.target, Ok(key("api/unit.ts", "impl", 1)));
    assert_eq!(
        full,
        graph.resolve(&path(MAIN), "./auth", "check", usize::MAX)
    );
    assert_eq!(full.trace.len(), 3);
    assert_eq!(full.trace[0].resolution.missing, paths(&PROBES[..6]));
    assert_eq!(
        full.trace[1].resolution.missing,
        paths(&[
            "lib/barrel.ts",
            "lib/barrel.tsx",
            "lib/barrel.js",
            "lib/barrel.mjs",
            "lib/barrel.cjs",
            "lib/barrel.jsx",
        ])
    );
    assert!(full.trace[2].resolution.missing.is_empty());
    for (step, (importer, request, name, selected)) in full.trace.iter().zip([
        (MAIN, "./auth", "check", "src/auth/index.ts"),
        (
            "src/auth/index.ts",
            "../../lib/barrel",
            "default",
            "lib/barrel/index.ts",
        ),
        ("lib/barrel/index.ts", "../../api/unit", "f", "api/unit.ts"),
    ]) {
        assert_eq!(step.importer, path(importer));
        assert_eq!(step.specifier, request);
        assert_eq!(step.name, name);
        assert_eq!(step.resolution.target, Ok(path(selected)));
    }
    for limit in [0, 1] {
        let short = resolve(limit);
        assert_eq!(short.target, Err(ExportFailure::HopLimit));
        assert_eq!(short.trace, full.trace[..=limit]);
    }
}

#[test]
fn changing_a_name_or_a_nearer_file_replaces_both_positive_and_negative_results() {
    use ExportFailure::*;
    let entry = (MAIN, "import {f} from './auth'; f()");
    let fallback = ("src/auth/index.ts", "export function f(){}");
    let resolve = |files: &[(&str, &str)]| {
        let snapshot = sources(files);
        batch(&ExportGraph::new(&snapshot), 0)
            .pop()
            .unwrap()
            .lookup
            .unwrap()
    };
    let absent = resolve(&[entry]);
    assert_eq!(absent.target, Err(Path(Failure::Missing)));
    assert_eq!(absent.trace[0].resolution.missing, paths(&PROBES));
    let original = resolve(&[entry, fallback]);
    assert_eq!(original.target, Ok(key(fallback.0, "f", 0)));
    assert_eq!(original.trace[0].resolution.missing, paths(&PROBES[..6]));
    let near = "src/auth.ts";
    let missing = (near, "export function g(){}");
    let wrong = resolve(&[entry, fallback, missing]);
    assert_eq!(wrong.target, Err(MissingExport));
    let found = resolve(&[entry, fallback, (near, fallback.1)]);
    assert_eq!(found.target, Ok(key(near, "f", 0)));
    assert_eq!(found.trace, wrong.trace);
    assert_eq!(resolve(&[entry, fallback, missing]), wrong);
    for (file, text, failure) in [
        (near, "export const f=0", Opaque),
        (
            near,
            "export function f(",
            Unindexable(UnknownCause::ParseError),
        ),
        (
            "src/auth.js",
            fallback.1,
            Unindexable(UnknownCause::SkippedFile),
        ),
    ] {
        let blocked = resolve(&[entry, fallback, (file, text)]);
        assert_eq!(blocked.target, Err(failure));
        assert_eq!(blocked.trace.len(), 1);
        assert_eq!(blocked.trace[0].resolution.target, Ok(path(file)));
        let index = PROBES
            .iter()
            .position(|&candidate| candidate == file)
            .unwrap();
        assert_eq!(blocked.trace[0].resolution.missing, paths(&PROBES[..index]));
    }
    assert_eq!(resolve(&[entry, fallback]), original);
    assert_eq!(resolve(&[entry]), absent);
}

#[test]
fn cycles_and_bare_requests_stay_distinct_from_unsupported_sites() {
    let snapshot = sources(&[
        (
            MAIN,
            "import {f} from './a'; import {g} from 'pkg'; f(); g(); g?.()",
        ),
        ("src/a.ts", "export {g as f} from './b'"),
        ("src/b.ts", "export {f as g} from './a'"),
        ("src/pkg.ts", "export function g(){}"),
    ]);
    let results = batch(&ExportGraph::new(&snapshot), usize::MAX);
    assert_eq!(results.len(), 3);
    let cycle = lookup(&results[0]);
    assert_eq!(cycle.target, Err(ExportFailure::Cycle));
    assert_eq!(
        cycle
            .trace
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        ["f", "g", "f"]
    );
    let package = lookup(&results[1]);
    assert_eq!(
        package.target,
        Err(ExportFailure::Path(Failure::BareSpecifier))
    );
    assert_eq!(package.trace.len(), 1);
    assert_eq!(package.trace[0].specifier, "pkg");
    assert!(package.trace[0].resolution.missing.is_empty());
    assert_eq!(results[2].lookup, None);
}

#[test]
fn unavailable_importers_do_not_look_like_empty_source_files() {
    let files = snapshot(
        &[MAIN, "x.py", "x.d.ts"],
        &[("large.ts", SkipReason::TooLarge)],
        &["vendor"],
    );
    let graph = ExportGraph::new(&files);
    assert_eq!(graph.resolve_calls(&path(MAIN), 0), Ok(vec![]));
    for (name, reason) in [
        ("gone.ts", Failure::MissingImporter),
        ("x.py", Failure::WrongLanguage(path("x.py"))),
        ("x.d.ts", Failure::Declaration),
        (
            "large.ts",
            Failure::Skipped(path("large.ts"), SkipReason::TooLarge),
        ),
        ("vendor/x.ts", Failure::Excluded(path("vendor"))),
    ] {
        assert_eq!(
            graph.resolve_calls(&path(name), 0),
            Err(ExportFailure::Path(reason))
        );
    }
    let bad = sources(&[(MAIN, "function broken(")]);
    assert_eq!(
        ExportGraph::new(&bad).resolve_calls(&path(MAIN), 0),
        Err(ExportFailure::Unindexable(UnknownCause::ParseError))
    );
}

const IMPORT_FORMS: [(&str, &str); 2] = [
    ("import {f} from './b';", "f()"),
    ("import * as n from './b';", "n.f()"),
];

#[test]
fn erased_keys_keep_the_site_without_requesting_any_lookup() {
    for (template, runtime) in [
        ("interface I { [k(CALL)]: string }", false),
        ("interface I { [CALL]: string }", false),
        ("interface I { [CALL](): void }", false),
        ("type I = { [CALL]: string };", false),
        ("type I = { [CALL](): void };", false),
        ("declare class C { [CALL](): void }", false),
        ("abstract class C { abstract [CALL](): void }", false),
        ("class C { declare [CALL]: string }", false),
        ("class C { [CALL](): void; m(){} }", false),
        ("declare var item: { [CALL]: string };", false),
        ("namespace N { export type I = { [CALL](): void } }", false),
        ("function g(): { [CALL]: string } {return {}}", false),
        ("function g(p:{ [CALL]: string }){}", false),
        ("declare namespace N { interface I{[CALL]: string} }", false),
        ("const obj = { [k(CALL)]: 1 };", true),
        ("const obj = { [CALL]: 0 };", true),
        ("function g(){return CALL}", true),
        ("function g(){return; CALL}", true),
        ("class C { [CALL]() {} }", true),
        ("abstract class C { [CALL]() {} }", true),
        ("class C { @CALL declare x: number }", true),
        ("const u=CALL as string;", true),
        ("const u=CALL satisfies string;", true),
        ("const u=(CALL)!;", true),
    ] {
        for (import, call) in IMPORT_FORMS {
            let body = template.replace("CALL", call);
            let source = format!("{import} {body} function keep(){{{call}}}");
            let snapshot = sources(&[(MAIN, &source), LIB]);
            let all = batch(&ExportGraph::new(&snapshot), 0);
            let mut matching = all
                .iter()
                .filter(|r| source[r.call.start as usize..].starts_with(call));
            let first = matching.next().unwrap();
            let keep = matching.next().unwrap();
            assert!(matching.next().is_none());
            assert_eq!(lookup(keep).target, Ok(key(LIB.0, "f", 0)));
            assert_eq!(first.call.resolved, keep.call.resolved, "{source}");
            if runtime {
                assert_eq!(first.lookup, keep.lookup, "{source}");
            } else {
                assert_eq!(first.call.import_eligibility, Erased, "{source}");
                assert_eq!(first.lookup, None, "{source}");
            }
        }
    }
}

#[test]
fn equal_offset_method_keys_depend_on_the_presence_of_a_body() {
    for (import, call) in IMPORT_FORMS {
        let [signature] = calls(&format!("{import} class C {{ [{call}](): void; m(){{}} }}"));
        let [body] = calls(&format!("{import} class C {{ [{call}]() {{}} }}"));
        assert_eq!(signature.lookup, None);
        assert_eq!(lookup(&body).target, Ok(key(LIB.0, "f", 0)));
        let mut same = body.call;
        same.import_eligibility = Erased;
        assert_eq!(signature.call, same);
    }
}

#[test]
fn expression_and_type_sides_of_assertions_keep_distinct_ordinals_and_locations() {
    for operator in ["as", "satisfies"] {
        let source = format!(
            "import {{f}} from './b'; function use(){{f() {operator} {{ [f()]: string }}; f()}}"
        );
        let [first, erased, last] = calls(&source);
        assert_eq!(lookup(&first).target, Ok(key(LIB.0, "f", 0)));
        assert_eq!(last.lookup, first.lookup);
        assert_eq!(erased.lookup, None);
        assert_eq!(erased.call.import_eligibility, Erased);
        let out = lower::file(&path(MAIN), source.as_bytes(), |_| SiteKind::Call).unwrap();
        let f = &out.module.functions()[0];
        for (i, row) in [&first, &erased, &last].into_iter().enumerate() {
            assert_eq!(out.symbols.calls[i], row.call);
            assert_eq!(row.call.site.ordinal(), i as u32);
            assert_eq!(
                out.locations[f.key()].sites[&row.call.site].start,
                row.call.start
            );
        }
        let emitted = emitted_calls(f);
        assert_eq!(emitted.len(), 2);
        assert_eq!(emitted[0].0, &first.call.site);
        assert_eq!(emitted[1].0, &last.call.site);
        let missing = sources(&[(MAIN, &source)]);
        let rows = batch(&ExportGraph::new(&missing), 0);
        assert!(lookup(&rows[0]).target.is_err());
        assert_eq!(rows[1].lookup, None);
        assert_eq!(rows[2].lookup, rows[0].lookup);
    }
}

fn check_namespace_pair(declaration: &str, scope: &str, shadowed: bool) {
    for (import, call) in [
        ("import {f as g} from './b';", "g()"),
        ("import * as g from './b';", "g.f()"),
    ] {
        let user = format!("namespace {scope} {{ export function use(){{{call}; other()}} }}");
        for (first, second) in [(declaration, user.as_str()), (user.as_str(), declaration)] {
            let source = format!(
                "{import} import {{f as other}} from './b'; {first} {second} function outside(){{{call}}}"
            );
            let [inside, other, outside] = calls(&source);
            assert_eq!(lookup(&outside).target, Ok(key(LIB.0, "f", 0)));
            assert_eq!(other.lookup, outside.lookup, "{source}");
            assert_eq!(inside.call.resolved, outside.call.resolved, "{source}");
            if shadowed {
                assert_eq!(inside.call.import_eligibility, NamespaceShadow, "{source}");
                assert_eq!(inside.lookup, None, "{source}");
            } else {
                assert_eq!(inside.lookup, outside.lookup, "{source}");
            }
        }
    }
}

#[test]
fn only_runtime_exports_shadow_the_import_base_in_reopened_namespaces() {
    for (member, shadowed) in [
        ("export function g(){}", true),
        ("export const g=()=>3", true),
        ("export const a=0, {nested:[g]}=obj", true),
        ("export const {g: local}=obj", false),
        ("export class g {}", true),
        ("export enum g { A }", true),
        ("export namespace g {export const n=0}", true),
        ("export import g = A.f", true),
        ("function x(){} export {x as g}", true),
        ("type x=string; export type {x as g}", false),
        ("interface x{} export {type x as g}", false),
        ("function g(){} export {g as x}", false),
        ("export type g=number", false),
        ("export interface g{}", false),
        ("export namespace g {export type T=number}", false),
        ("export function f(){}", false),
        ("function g(){}", false),
        ("", false),
    ] {
        for scope in ["N", "N.A", "N.A.B"] {
            check_namespace_pair(
                &format!("namespace {scope} {{ {member} }}"),
                scope,
                shadowed,
            );
        }
    }
}

#[test]
fn namespace_paths_share_public_children_and_keep_private_children_local() {
    for (declaration, scope, shadowed) in [
        (
            "namespace N {export namespace A {export const g=0}}",
            "N.A",
            true,
        ),
        (
            "namespace N {namespace A {export const g=0} export {A}}",
            "N.A",
            true,
        ),
        ("namespace N {namespace A {export const g=0}}", "N.A", false),
        ("declare namespace N {function g(): void}", "N", true),
        ("declare namespace N {interface g{}}", "N", false),
        ("namespace N {export const g=0}", "N.A.B", true),
        ("namespace N.A {export const g=0}", "N.A.B", true),
        ("namespace N.A {export const g=0}", "M.A", false),
        ("namespace N.A {export const g=0}", "N.B", false),
        ("namespace N.A {export const g=0}", "N", false),
        ("namespace N.g {export const n=0}", "N", true),
        ("namespace N.g {export type T=number}", "N", false),
    ] {
        check_namespace_pair(declaration, scope, shadowed);
    }
    let [private, public, outside] = calls(
        "import {f as g} from './b';
         namespace N {
            namespace A {export const g=0}
            namespace A {export function use(){g()}}
         }
         namespace N { export namespace A {export function use(){g()}} }
         g()",
    );
    assert_eq!(private.call.import_eligibility, NamespaceShadow);
    assert_eq!(private.lookup, None);
    assert_eq!(lookup(&outside).target, Ok(key(LIB.0, "f", 0)));
    assert_eq!(public.lookup, outside.lookup);
}

#[test]
fn mixed_erased_shadowed_and_runtime_calls_share_neither_eligibility_nor_identity() {
    let source = "import {f as g, f as h} from './b';
        namespace N.A {export const g=0}
        namespace N {export namespace A {
            export function use(){type T = { [h()]: string }; g(); h()}
        }}
        g()";
    let [erased, shadowed, good, outside] = calls(source);
    assert_eq!(erased.call.import_eligibility, Erased);
    assert_eq!(erased.lookup, None);
    assert_eq!(shadowed.call.import_eligibility, NamespaceShadow);
    assert_eq!(shadowed.lookup, None);
    assert_eq!(lookup(&outside).target, Ok(key(LIB.0, "f", 0)));
    assert_eq!(good.lookup, outside.lookup);
    let out = lower::file(&path(MAIN), source.as_bytes(), |_| SiteKind::Call).unwrap();
    let rows = [erased, shadowed, good, outside];
    for (original, indexed) in rows.iter().zip(&out.symbols.calls) {
        assert_eq!(original.call, *indexed);
        assert_eq!(indexed.resolved, rows[3].call.resolved);
        assert_eq!(
            out.locations[indexed.site.function()].sites[&indexed.site].start,
            indexed.start
        );
    }
    assert_eq!(out.symbols.calls.len(), rows.len());
    assert_eq!(rows.each_ref().map(|r| r.call.site.ordinal()), [0, 1, 2, 0]);
}

#[test]
fn numeric_enum_receiver_does_not_call_the_imported_to_string() {
    for member in ["g", "'g'", r#""\u0067""#, "['g']", "[`g`]"] {
        for (namespace, shadow) in [("N", true), ("M", false)] {
            let source = format!(
                "import * as g from './b'; import {{toString as clean}} from './b';
                 namespace {namespace} {{export enum E {{ {member}=1 }} }}
                 namespace N {{export enum E {{ v=(g.toString(), clean(), 1) }} }}
                 function outside(){{g.toString()}}"
            );
            let out = lower::file(&path(MAIN), source.as_bytes(), |_| SiteKind::Call).unwrap();
            assert_eq!(out.symbols.calls.len(), 3);
            for present in [true, false] {
                let mut files = vec![(MAIN, source.as_str())];
                if present {
                    files.push((LIB.0, "export function toString(){return '1'}"));
                }
                let snapshot = sources(&files);
                let graph = ExportGraph::new(&snapshot);
                let rows = batch(&graph, 0);
                assert_eq!(rows.len(), 3);
                for (i, row) in rows.iter().enumerate() {
                    assert_eq!(row.call, out.symbols.calls[i]);
                    let site = &row.call.site;
                    let owner = if i == 2 { "outside" } else { "<module>" };
                    assert_eq!(site.function(), &key(MAIN, owner, 0));
                    assert_eq!(site.ordinal(), [0, 1, 0][i]);
                    let span = out.locations[site.function()].sites[site];
                    assert_eq!(span.start, row.call.start);
                    assert_eq!(
                        &source[span.start as usize..span.end as usize],
                        if i == 1 { "clean()" } else { "g.toString()" }
                    );
                    assert_eq!(row.call.resolved, rows[2].call.resolved);
                }
                let reference = graph.resolve(&path(MAIN), "./b", "toString", 0);
                if present {
                    assert_eq!(reference.target, Ok(key(LIB.0, "toString", 0)));
                } else {
                    assert_eq!(reference.target, Err(ExportFailure::Path(Failure::Missing)));
                    assert!(!reference.trace[0].resolution.missing.is_empty());
                }
                assert_eq!(lookup(&rows[1]), &reference);
                assert_eq!(lookup(&rows[2]), &reference);
                if shadow {
                    assert_eq!(rows[0].call.import_eligibility, EnumShadow);
                    assert_eq!(rows[0].lookup, None);
                } else {
                    assert_eq!(lookup(&rows[0]), &reference);
                }
            }
        }
    }
}

fn check_enum_pair(decl: &str, usage: &str, wrapper: &str, shadow: bool) {
    for (import, call) in [
        ("import {f as g} from './b';", "g()"),
        ("import * as g from './b';", "g.f()"),
    ] {
        for (first, second) in [(decl, usage), (usage, decl)] {
            let pair = format!("{first} {second}").replace("CALL", call);
            let body = if wrapper.is_empty() {
                pair
            } else {
                format!("{wrapper} {{{pair}}}")
            };
            let source = format!("{import} {body} function outside(){{{call}}}");
            let snapshot = sources(&[(MAIN, &source), LIB]);
            let rows = batch(&ExportGraph::new(&snapshot), 0);
            let sites = rows
                .iter()
                .filter(|r| source[r.call.start as usize..].starts_with(call))
                .collect::<Vec<_>>();
            assert_eq!(sites.len(), 2, "{source}");
            assert_eq!(lookup(sites[1]).target, Ok(key(LIB.0, "f", 0)));
            if shadow {
                assert_eq!(sites[0].lookup, None, "{source}");
            } else {
                assert_eq!(sites[0].lookup, sites[1].lookup, "{source}");
            }
        }
    }
}

#[test]
fn enum_members_follow_lexical_scope_through_nested_calls() {
    let decl = "enum E {g=1}";
    let usage = "enum E {v=CALL}";
    check_enum_pair("", "enum E {g=1,v=CALL}", "", true);
    check_enum_pair(decl, usage, "function local()", true);
    check_enum_pair(decl, "enum E {v=k(CALL)}", "", true);
    check_enum_pair(
        decl,
        "enum E {v=(()=>{enum F {i=CALL} return 1})()}",
        "",
        true,
    );
    check_enum_pair("enum E {'other'=1}", usage, "", false);
    check_enum_pair("enum F {g=1}", usage, "", false);
    check_enum_pair(decl, "function local(){enum E {v=CALL}}", "", false);
    check_enum_pair(
        "function left(){enum E {g=1}}",
        "function right(){enum E {v=CALL}}",
        "",
        false,
    );
}

#[test]
fn public_enums_merge_only_inside_their_own_namespace_path() {
    let public = "namespace N {export enum E {g=1}}";
    let private = "namespace N {enum E {g=1}}";
    let usage = "namespace N {export enum E {v=CALL}}";
    let local = "namespace N {enum E {v=CALL}}";
    check_enum_pair(public, usage, "", true);
    check_enum_pair(public, local, "", false);
    check_enum_pair(private, usage, "", false);
    check_enum_pair(private, local, "", false);
    check_enum_pair("enum E {g=1}", "enum E {v=CALL}", "namespace N", true);
    check_enum_pair(public, "namespace N {export function u(){CALL}}", "", false);
    let nested = "namespace N.A {export enum E {v=CALL}}";
    check_enum_pair(
        "namespace N {export namespace A {export enum E {g=1}}}",
        nested,
        "",
        true,
    );
    check_enum_pair(
        "namespace N {namespace A {export enum E {g=1}}}",
        nested,
        "",
        false,
    );
    check_enum_pair("namespace M.A {export enum E {g=1}}", nested, "", false);
    let alias = "namespace N {namespace X {export enum E {g=1}} export {X as A}}";
    check_enum_pair(alias, nested, "", true);
    check_enum_pair(alias, "namespace N.B {export enum E {v=CALL}}", "", false);
}

#[test]
fn renamed_namespaces_only_shadow_through_their_public_runtime_paths() {
    // The parser accepts these ambiguous export lists. Restrict the
    // affected public paths even when TypeScript would reject the merge.
    let direct = "namespace N {namespace X {export function g(){}} export {X as A}}";
    let nested = "namespace N {namespace X.C {export const g=1} export {X as A}}";
    for (declaration, scope, shadow) in [
        (direct, "N.A", true),
        (direct, "N.A.C", true),
        (direct, "N", false),
        (direct, "N.X", false),
        (direct, "N.B", false),
        (nested, "N.A", false),
        (nested, "N.A.C", true),
        (nested, "N.A.C.D", true),
        (nested, "N.A.B", false),
        (nested, "M.A.C", false),
        (
            "namespace N {namespace X {export const h=1; export {X as C}} export {X as A}}",
            "N.A.C.C",
            false,
        ),
        (
            "namespace N {namespace X {function h(){} export {h as g}} export {X as A}}",
            "N.A",
            true,
        ),
        (
            "namespace N {namespace X {function g(){} export const h=1} export {X as A}}",
            "N.A",
            false,
        ),
        (
            "namespace N {namespace X {export type g=number} export {X as A}}",
            "N.A",
            false,
        ),
        (
            "namespace N {namespace X {export interface g{} export const h=1} export {X as A}}",
            "N.A",
            false,
        ),
        (
            "namespace N {namespace X {export const g=1} export type {X as A}}",
            "N.A",
            false,
        ),
    ] {
        check_namespace_pair(declaration, scope, shadow);
    }
}

fn check_link_pair(declaration: &str, scope: &str, shadow: bool) {
    for (import, call) in [
        ("import {f as g} from './b';", "g()"),
        ("import * as g from './b';", "g.f()"),
    ] {
        let user = format!("namespace {scope} {{export function use(){{{call}; clean()}}}}");
        for (first, second) in [(declaration, user.as_str()), (user.as_str(), declaration)] {
            let source = format!(
                "{import} import {{f as clean}} from './b'; {first} {second} function outside(){{{call}}}"
            );
            let out = lower::file(&path(MAIN), source.as_bytes(), |_| SiteKind::Call).unwrap();
            for present in [true, false] {
                let mut files = vec![(MAIN, source.as_str())];
                if present {
                    files.push(LIB);
                }
                let snapshot = sources(&files);
                let graph = ExportGraph::new(&snapshot);
                let reference = graph.resolve(&path(MAIN), "./b", "f", 0);
                if present {
                    assert_eq!(reference.target, Ok(key(LIB.0, "f", 0)));
                } else {
                    assert_eq!(reference.target, Err(ExportFailure::Path(Failure::Missing)));
                    assert!(!reference.trace[0].resolution.missing.is_empty());
                }
                let rows = batch(&graph, 0);
                assert_eq!(rows.len(), 3, "{source}");
                assert_eq!(
                    rows[0].lookup.as_ref(),
                    (!shadow).then_some(&reference),
                    "{source}"
                );
                if shadow {
                    assert_eq!(rows[0].call.import_eligibility, NamespaceShadow, "{source}");
                }
                assert_eq!(lookup(&rows[1]), &reference, "{source}");
                assert_eq!(lookup(&rows[2]), &reference, "{source}");
                assert_eq!(rows[0].call.resolved, rows[2].call.resolved);
                for (i, row) in rows.iter().enumerate() {
                    assert_eq!(out.symbols.calls[i], row.call);
                    let site = &row.call.site;
                    assert_eq!(
                        out.locations[site.function()].sites[site].start,
                        row.call.start
                    );
                }
            }
        }
    }
}

#[test]
fn import_equals_follows_only_the_named_public_path() {
    let direct = "namespace N {namespace X {export function g(){}} export import A=X}";
    for (decl, scope, shadow) in [
        (direct, "N.A", true),
        (direct, "N.A.C", true),
        (direct, "N.X", false),
        (direct, "N.B", false),
        (direct, "N", false),
        (
            "namespace N {namespace X {export const g=1} import Y=X; export {Y as A}}",
            "N.A",
            true,
        ),
        (
            "namespace N {namespace X {export const g=1} import Y=X; export type {Y as A}}",
            "N.A",
            false,
        ),
        (
            "namespace N {namespace X {export const g=1} import A=X}",
            "N.A",
            false,
        ),
        (
            "namespace N {namespace X {export interface g{} export const h=1} export import A=X}",
            "N.A",
            false,
        ),
        (
            "namespace X.C.D {export const g=1} import Y=X; namespace N {export import A=Y.C.D}",
            "N.A",
            true,
        ),
        (
            "namespace X.C.D {export const g=1} import Y=X; namespace N {export import A=Y.C}",
            "N.A",
            false,
        ),
    ] {
        check_link_pair(decl, scope, shadow);
    }
    let alias = "namespace N {namespace X {export enum E {g=1}} export import A=X}";
    check_enum_pair(alias, "namespace N.A {export enum E {v=CALL}}", "", true);
    check_enum_pair(alias, "namespace N.A {export enum F {v=CALL}}", "", false);
    check_link_pair(alias, "N.A", false);
}

#[test]
fn alias_sources_consult_private_then_public_then_outer_values() {
    for (decl, shadow) in [
        (
            "namespace X {export const g=1} namespace N {export import A=X}",
            true,
        ),
        (
            "namespace X {export const g=1} namespace N {export namespace X {export const h=1}} namespace N {export import A=X}",
            false,
        ),
        (
            "namespace N {export namespace X {export const g=1}} namespace N {export import A=X}",
            true,
        ),
        (
            "namespace N {export namespace X {export const g=1}} namespace N {export {X as A}}",
            true,
        ),
        (
            "namespace N {export namespace X {export const g=1}} namespace N {namespace X {export const h=1} export import A=X}",
            false,
        ),
        (
            "namespace N {export namespace X {export const g=1}} namespace N {const X=1; export import A=X}",
            false,
        ),
        (
            "namespace N {namespace X {export const g=1}} namespace N {export import A=X}",
            false,
        ),
    ] {
        check_link_pair(decl, "N.A", shadow);
    }
    check_link_pair(
        "namespace N.B {export namespace X {export const g=1}} namespace N.B {export import A=X}",
        "N.B.A",
        true,
    );
}

#[test]
fn alias_cycles_propagate_only_grounded_members() {
    for cycle in [
        "namespace N {export import A=N.A}",
        "namespace N {export import A=B; export import B=A}",
        "namespace N {export import A=N.B; export import B=N.A}",
    ] {
        check_link_pair(cycle, "N.A", false);
        for (member, shadow) in [("g", true), ("h", false)] {
            let ground = format!(
                "namespace N {{namespace X {{export const {member}=1}} export import A=X}}"
            );
            for decl in [format!("{cycle} {ground}"), format!("{ground} {cycle}")] {
                check_link_pair(&decl, "N.A", shadow);
                if cycle.contains("B=") {
                    check_link_pair(&decl, "N.B", shadow);
                }
            }
        }
    }
}

#[test]
fn ambient_export_lists_control_only_the_immediate_body() {
    for (decl, scope, shadow) in [
        (
            "declare namespace N {function g():void; export {g as other}}",
            "N",
            false,
        ),
        (
            "declare namespace N {function g():void; export {}}",
            "N",
            false,
        ),
        (
            "declare namespace N {function g():void; type T=number; export type {T}}",
            "N",
            false,
        ),
        (
            "declare namespace N {function g():void; export const h:number}",
            "N",
            true,
        ),
        (
            "declare namespace N {export function g():void; export {g as other}}",
            "N",
            true,
        ),
        (
            "declare namespace N {function h():void; export {h as g}}",
            "N",
            true,
        ),
        (
            "declare namespace N {namespace X {function g():void} export {X as A}}",
            "N.A",
            true,
        ),
        (
            "declare namespace N {namespace X {function g():void} export {X as A}}",
            "N.X",
            false,
        ),
        (
            "declare namespace N {namespace A {function g():void; export {g as h}}}",
            "N.A",
            false,
        ),
        (
            "declare namespace N {namespace A {function h():void; export {h as g}}}",
            "N.A",
            true,
        ),
        ("declare namespace N {import g=X.f}", "N", false),
        ("declare namespace N {export import g=X.f}", "N", true),
    ] {
        check_link_pair(decl, scope, shadow);
    }
}

#[test]
fn named_exports_follow_competing_public_values_and_respect_private_sources() {
    for (binding, export, shadow) in [
        ("export import X=Y", "export {X as A}", true),
        ("import X=Y", "export {X as A}", false),
        ("export import X=Y", "export type {X as A}", false),
        ("export import X=Y", "export {type X as A}", false),
        (
            "export namespace X {export const h=1}",
            "export {X as A}",
            true,
        ),
        ("namespace X {export const h=1}", "export {X as A}", false),
    ] {
        let decl = format!(
            "namespace N {{{binding}; {export}}} namespace N.X {{export function g(){{}}}} namespace Y {{export const h=1}}"
        );
        check_link_pair(&decl, "N.A", shadow);
    }
    // The original target of X still competes when the reopening is harmless.
    check_link_pair(
        "namespace N {export import X=Y; export {X as A}} namespace N.X {export const h=1} namespace Y {export const g=1}",
        "N.A",
        true,
    );
}

#[test]
fn named_and_import_equals_cycles_forward_only_reachable_members() {
    for (aliases, public) in [
        ("export import X=A; export {X as A}", true),
        ("export import X=A; export import A=X", true),
        (
            "export import X=A; export {X as B}; export import A=B",
            true,
        ),
        ("import X=A; export {X as A}", false),
        ("import X=A; export {X as B}; export import A=B", false),
        ("export import X=A; export {X as B}", false),
    ] {
        let decl = format!("namespace N {{{aliases}}}");
        check_link_pair(&decl, "N.A", false);
        for (member, shadow) in [("g", public), ("h", false)] {
            let ground = format!("namespace N.X {{export const {member}=1}}");
            check_link_pair(&format!("{decl} {ground}"), "N.A", shadow);
            check_link_pair(&format!("{ground} {decl}"), "N.A", shadow);
        }
    }
}

#[test]
fn same_name_exports_do_not_hide_their_own_enclosing_source() {
    for (source, shadow) in [
        ("export {X}", true),
        ("export {X as X}", true),
        ("namespace X {export const h=1} export {X}", false),
        ("import X=Y; export {X}", false),
        ("export type {X}", false),
    ] {
        let decl = format!(
            "namespace X {{export const g=1}} namespace Y {{export const h=1}} namespace N {{{source}}}"
        );
        check_link_pair(&decl, "N.X", shadow);
    }
}

#[test]
fn forwarded_children_and_enums_keep_the_original_call_sites() {
    let decl = "namespace N {export import X=A; export {X as A}}
                namespace N.X.C {export const g=1}
                namespace N.X {export enum E {g=1}}";
    check_link_pair(decl, "N.A.C", true);
    check_link_pair(decl, "N.A.D", false);
    check_link_pair(decl, "N.A", false);
    check_enum_pair(decl, "namespace N.A {export enum E {v=CALL}}", "", true);
    check_enum_pair(decl, "namespace N.A {export enum F {v=CALL}}", "", false);

    let source = format!(
        "import * as g from './b'; {decl}
         namespace N.A {{export enum E {{v=g.f()}}}}
         namespace N.A.C {{export function use(){{g.f()}}}}
         namespace N.A {{export function use(){{g.f()}}}}"
    );
    let out = lower::file(&path(MAIN), source.as_bytes(), |_| SiteKind::Call).unwrap();
    let rows = calls::<3>(&source);
    for (i, (owner, eligibility)) in [
        ("<module>", EnumShadow),
        ("N::A::C::use", NamespaceShadow),
        ("N::A::use", Eligible),
    ]
    .into_iter()
    .enumerate()
    {
        let call = &rows[i].call;
        assert_eq!(call, &out.symbols.calls[i]);
        assert_eq!(call.import_eligibility, eligibility);
        assert_eq!(call.site.function(), &key(MAIN, owner, 0));
        assert_eq!(call.site.ordinal(), 0);
        assert_eq!(
            call.resolved,
            Some(Callee::Import {
                specifier: "./b".into(),
                imported_name: "f".into(),
                member_path: vec![],
            })
        );
        let span = out.locations[call.site.function()].sites[&call.site];
        assert_eq!(span.start, call.start);
        assert_eq!(&source[span.start as usize..span.end as usize], "g.f()");
    }
    assert_eq!(rows[0].lookup, None);
    assert_eq!(rows[1].lookup, None);
    assert_eq!(lookup(&rows[2]).target, Ok(key(LIB.0, "f", 0)));
}

#[test]
fn alias_sources_follow_every_reopened_owner_and_keep_lexical_precedence() {
    for export in ["export import B=C", "export {C as B}"] {
        for (local, shadow) in [
            ("", true),
            ("namespace C {export const h=1}", false),
            ("export namespace C {export const h=1}", true),
        ] {
            let decl = format!(
                "namespace X.C {{export const g=1}} namespace N {{export import A=X}}
                 namespace N.A {{{local} {export}}}"
            );
            check_link_pair(&decl, "N.A.B", shadow);
            check_link_pair(&decl, "N.A.S", false);
        }
    }
    check_link_pair(
        "namespace X.C {export const g=1} namespace N {export import A=X}
         namespace N.A {namespace C {export const h=1} export import B=N.A.C}",
        "N.A.B",
        true,
    );
    for (path, shadow) in [("X.C", true), ("X.D.C", false)] {
        // A private D starts its own path, but can still find C through A.
        check_enum_pair(
            &format!("namespace {path} {{export const g=1}} namespace N {{export import A=X}}"),
            "namespace N.A {namespace D {export import B=C; export namespace B {export function use(){CALL}}}}",
            "",
            shadow,
        );
    }
}

#[test]
fn aliases_propagate_across_multiple_owners_suffixes_and_enum_bodies() {
    for (member, shadow) in [("g", true), ("h", false)] {
        let decl = format!(
            "namespace X.D.C.E {{export const {member}=1}}
             namespace N {{export import A=Y; export import Y=A}}
             namespace N.Y {{export import D=X.D}}
             namespace N.A.D {{export {{C as B}}; export import F=C.E}}
             namespace N.A.D.B {{export import G=E}}"
        );
        for scope in ["N.A.D.B.E", "N.A.D.B.G", "N.A.D.F"] {
            check_link_pair(&decl, scope, shadow);
        }
        check_link_pair(&decl, "N.A.D.B", false);
    }
    let decl = "namespace X.C {export enum E {g=1}} namespace N {export import A=X}
                namespace N.A {import Y=C; export {Y as B}}";
    check_enum_pair(decl, "namespace N.A.B {export enum E {v=CALL}}", "", true);
    check_enum_pair(decl, "namespace N.A.B {export enum F {v=CALL}}", "", false);
    check_link_pair(decl, "N.A.B", false);
}

#[test]
fn a_reopening_cannot_publish_back_into_its_source_or_a_sibling_alias() {
    let aliases = "namespace N {export import A=X; export import U=X}
                   namespace N.A {export import B=C}";
    for ground in [
        "namespace X.C {export const g=1}",
        "namespace X.C {export const h=1} namespace N.A.B {export const g=1}",
    ] {
        let decl = format!("{ground} {aliases}");
        check_link_pair(&decl, "N.A.B", true);
        check_link_pair(&decl, "X.B", false);
        check_link_pair(&decl, "N.U.B", false);
    }
    let decl = format!(
        "namespace X.C {{export const h=1}} {aliases} namespace N.A.B {{export const g=1}}"
    );
    check_link_pair(&decl, "X.C", false);
    check_link_pair(&decl, "N.A.C", false);
}

#[test]
fn nearer_runtime_names_retract_outer_fallbacks_even_without_namespace_targets() {
    for (near, shadow) in [
        ("export const C=1", false),
        ("export function C(){}", false),
        ("export namespace C {export const h=1}", false),
        ("export type C=number", true),
        ("const C=1", true),
    ] {
        let decl = format!(
            "namespace C {{export const g=1}} namespace X {{{near}; export const k=1}}
             namespace N {{export import A=X}} namespace N.A {{export import B=C}}"
        );
        check_link_pair(&decl, "N.A.B", shadow);
    }
    // The first pass can reach C.D. Removing outer C must restore the
    // fallback to outer D and discard any members inherited from C.D.
    for (inner, outer, shadow) in [("g", "h", false), ("h", "g", true)] {
        let decl = format!(
            "namespace C.D {{export const {inner}=1}} namespace D {{export const {outer}=1}}
             namespace X {{export const C=1}} namespace N {{export import A=X}}
             namespace N.A {{export import B=C}} namespace N.A.B {{export import Y=D}}"
        );
        check_link_pair(&decl, "N.A.B.Y", shadow);
    }
}

#[test]
fn cycles_through_missing_names_keep_only_possible_competitors() {
    for (outer, inner, shadow) in [("g", "h", true), ("h", "g", true), ("h", "k", false)] {
        let source = format!(
            "namespace C {{export const {outer}=1; export namespace C {{export const {inner}=1}}}}"
        );
        let cycle = "namespace N {export import A=N.A.B} namespace N.A {export import B=C}";
        for decl in [format!("{source} {cycle}"), format!("{cycle} {source}")] {
            check_link_pair(&decl, "N.A.B", shadow);
            check_link_pair(&decl, "N.S", false);
        }
    }
}

#[test]
fn alternative_owners_preserve_occurrences_hints_and_coordinates() {
    for (import, call) in [
        ("import {f as g} from './b';", "g()"),
        ("import * as g from './b';", "g.f()"),
    ] {
        let user = format!("namespace N.A.B {{export function use(){{{call}; clean(); {call}}}}}");
        let decl = "namespace X.C {export const g=1} namespace N {export import A=X}
                    namespace N.A {export import B=C}";
        for (left, right) in [(user.as_str(), decl), (decl, user.as_str())] {
            let source =
                format!("\u{feff}{import} import {{f as clean}} from './b'; {left} {right}");
            let out = lower::file(&path(MAIN), source.as_bytes(), |_| SiteKind::Call).unwrap();
            assert_eq!(out.symbols.calls.len(), 3);
            let rows = calls::<3>(&source);
            for (i, row) in rows.iter().enumerate() {
                assert_eq!(row.call, out.symbols.calls[i]);
                let site = &row.call.site;
                assert_eq!(site.function(), &key(MAIN, "N::A::B::use", 0));
                assert_eq!(site.callee_hint(), "f");
                assert_eq!(site.ordinal(), i as u32);
                assert_eq!(row.call.resolved, rows[1].call.resolved);
                let span = out.locations[site.function()].sites[site];
                assert_eq!(span.start, row.call.start);
                assert_eq!(
                    &source[span.start as usize..span.end as usize],
                    if i == 1 { "clean()" } else { call }
                );
            }
            assert_eq!(rows[0].lookup, None);
            assert_eq!(lookup(&rows[1]).target, Ok(key(LIB.0, "f", 0)));
            assert_eq!(rows[2].lookup, None);
        }
    }
}
