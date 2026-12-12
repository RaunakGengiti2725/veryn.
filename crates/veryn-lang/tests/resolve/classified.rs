use super::{Failure, FileEntry, Language, PolicySource, SkipReason, Snapshot, path, snapshot};
use std::sync::Mutex;
use veryn_core::{
    evidence::UnknownCause,
    id::{
        SemanticKey,
        SiteKind::{Call, Guard, Sink},
    },
    ir::{Instr, Point},
};
use veryn_lang::{
    resolve::{
        ConfiguredEdges,
        classified::{ClassifiedCalls, ClassifiedFailure},
        graph::{ExportFailure, ExportGraph},
    },
    symbols::ImportEligibility,
    ts::lower,
};

const MAIN: &str = "main.ts";
const LIB: &str = "export function f(){}";

fn files(src: &str, deps: &[(&str, &str)]) -> Snapshot {
    Snapshot::new(
        std::iter::once((MAIN, src))
            .chain(deps.iter().copied())
            .map(|(name, text)| {
                let lang = if name.ends_with(".js") {
                    Language::JavaScript
                } else {
                    Language::TypeScript
                };
                (path(name), FileEntry::new(text, lang))
            })
            .collect(),
        Default::default(),
        Default::default(),
        PolicySource::new(path("policy.toml"), ""),
    )
}

// Cross-check against two independent public operations, including the full
// source maps, coverage and all lookup failures, before inspecting any match.
fn checked(src: &str, s: &Snapshot, edges: &ConfiguredEdges) -> ClassifiedCalls {
    let graph = ExportGraph::new(s);
    let p = path(MAIN);
    let prior = graph.resolve_calls_with_configured(&p, 1, edges).unwrap();
    let ordinary = graph.resolve_calls(&p, 1).unwrap();
    let seen = Mutex::new(Vec::new());
    let result = graph
        .resolve_classified_calls(&p, 1, edges, |c| {
            let mut seen = seen.lock().unwrap();
            seen.push(c.clone());
            if seen.len() % 2 == 1 { Guard } else { Call }
        })
        .unwrap();
    let input: Vec<_> = prior
        .iter()
        .filter(|r| !r.call.construction)
        .map(|r| r.call.clone())
        .collect();
    assert_eq!(seen.into_inner().unwrap(), input);
    let reference = lower::file(&p, src.as_bytes(), |c| {
        if input.iter().position(|v| v == c).unwrap() % 2 == 0 {
            Guard
        } else {
            Call
        }
    })
    .unwrap();
    assert_eq!(result.lowered, reference);
    assert_eq!(result.rows.len(), prior.len());
    assert_eq!(result.rows.len(), reference.symbols.calls.len());
    for (i, row) in result.rows.iter().enumerate() {
        assert_eq!(row.original, prior[i]);
        let c = &reference.symbols.calls[i];
        assert_eq!(&row.classified, c);
        let mut copy = c.clone();
        copy.site = row.original.call.site.clone();
        assert_eq!(copy, row.original.call);
        if let Some(m) = &row.matched {
            assert_eq!(c.import_eligibility, ImportEligibility::Eligible);
            assert_eq!(
                row.original.lookup.as_ref().unwrap().target,
                Ok(m.target.clone())
            );
            let owner = c.site.function();
            let f = reference
                .module
                .functions()
                .iter()
                .find(|f| f.key() == owner)
                .unwrap();
            let at = m.instruction;
            let Instr::Call { site, callee, .. } =
                &f.block(at.block).unwrap().instrs()[at.index as usize]
            else {
                panic!()
            };
            assert_eq!(site, &c.site);
            assert_eq!(Some(callee), c.resolved.as_ref());
            let map = &reference.locations[owner];
            assert_eq!(map.points[&Point::Instr(at)], map.sites[site]);
            assert_eq!(map.sites[site].start, c.start);
        }
    }
    assert_eq!(graph.resolve_calls(&p, 1).unwrap(), ordinary);
    result
}

fn batch(src: &str) -> ClassifiedCalls {
    checked(
        src,
        &files(src, &[("a.ts", LIB), ("b.ts", LIB)]),
        &ConfiguredEdges::default(),
    )
}

#[test]
fn stale_keys_and_emission_order_select_different_imports() {
    let src = "import * as a from './a';\nimport * as b from './b';\nfunction first(){a.f(); b.f(); a.f(); b.f();}\nfunction nested(){a.f(b.f()); a.f()();}\nfunction exit(x){if(x){return; a.f();} b.f(); return; a.f();}\nfunction other(){a.f(); a.f(); new a.f(); b.f();}\n";
    let out = batch(src);
    let r = &out.rows;
    assert_eq!(r.len(), 15);
    assert_eq!(r[0].original.call.site, r[1].classified.site);
    assert_eq!(r[1].original.call.site, r[3].classified.site);
    assert_eq!(r[8].original.call.site, r[9].classified.site);
    assert!(r[13].classified.construction);
    assert_eq!(r[13].classified.site.kind(), Call);
    let expected = [
        (69, 74, Some((0, 0))),
        (76, 81, Some((0, 1))),
        (83, 88, Some((0, 2))),
        (90, 95, Some((0, 3))),
        (116, 126, Some((0, 1))),
        (120, 125, Some((0, 0))),
        (128, 135, None),
        (128, 133, Some((0, 2))),
        (169, 174, None),
        (177, 182, Some((2, 0))),
        (192, 197, None),
        (217, 222, Some((0, 0))),
        (224, 229, Some((0, 1))),
        (231, 240, None),
        (242, 247, Some((0, 4))),
    ];
    for (i, (start, end, at)) in expected.into_iter().enumerate() {
        let site = &r[i].classified.site;
        let owner = site.function();
        let loc = out.lowered.locations[owner].sites[site];
        assert_eq!((loc.start, loc.end), (start, end));
        assert_eq!(
            owner.qualified_symbol(),
            match i {
                0..=3 => "first",
                4..=7 => "nested",
                8..=10 => "exit",
                _ => "other",
            }
        );
        assert_eq!(
            r[i].matched
                .as_ref()
                .map(|m| (m.instruction.block.index(), m.instruction.index)),
            at
        );
        if matches!(i, 6 | 13) {
            assert!(r[i].original.lookup.is_none());
            continue;
        }
        let name = if matches!(i, 1 | 3 | 5 | 9 | 14) {
            "b.ts"
        } else {
            "a.ts"
        };
        assert_eq!(
            r[i].original.lookup.as_ref().unwrap().target,
            Ok(SemanticKey::new(path(name), "f", 0).unwrap())
        );
    }
}

#[test]
fn discovery_erasure_and_shadows_keep_rows_without_matches() {
    let out = batch(
        "import * as ns from './a'; import {f as alias} from './b';
    function bad(x){ns.f?.(); ns['f'](); ns.f(...x); alias.method(); x.f()}
    function shadow(alias){alias()} function local(){function f(){} f()}
    function ok(){alias() as { [alias()]: string }; ns.f()}",
    );
    assert_eq!(out.rows.len(), 10);
    for (i, row) in out.rows.iter().enumerate() {
        assert_eq!(row.original.lookup.is_some(), matches!(i, 7 | 9));
        assert_eq!(row.matched.is_some(), matches!(i, 7 | 9));
    }
    assert!(out.rows[0].classified.optional_import.is_some());
    for (i, reason) in [
        (1, ImportEligibility::Computed),
        (2, ImportEligibility::Spread),
        (3, ImportEligibility::Projection),
        (8, ImportEligibility::Erased),
    ] {
        assert_eq!(out.rows[i].classified.import_eligibility, reason);
    }
}

#[test]
fn forwarding_configuration_and_snapshot_winners_survive_classification() {
    let src = "import {f,missing} from './bar'; function run(){f();missing();return;f();missing()}";
    let bar = ("bar.ts", "export {f} from './lib'");
    let js = files(src, &[bar, ("lib.js", LIB), ("lib/index.ts", LIB)]);
    let blocked = checked(src, &js, &ConfiguredEdges::default());
    for i in [0, 2] {
        let lookup = blocked.rows[i].original.lookup.as_ref().unwrap();
        assert_eq!(
            lookup.target,
            Err(ExportFailure::Unindexable(UnknownCause::SkippedFile))
        );
        assert_eq!(lookup.trace.len(), 2);
        assert_eq!(lookup.trace[1].resolution.target, Ok(path("lib.js")));
        assert!(blocked.rows[i].matched.is_none());
    }
    for (deps, winner) in [
        (vec![bar, ("lib/index.ts", LIB)], "lib/index.ts"),
        (vec![bar, ("lib/index.ts", LIB), ("lib.ts", LIB)], "lib.ts"),
    ] {
        let s = files(src, &deps);
        let ordinary = checked(src, &s, &ConfiguredEdges::default());
        let edges = [(path("bar.ts"), "./lib".to_owned())].into_iter().collect();
        let stopped = checked(src, &s, &edges);
        assert_eq!(ordinary.rows.len(), 4);
        assert_eq!(stopped.lowered, ordinary.lowered);
        for (i, row) in ordinary.rows.iter().enumerate() {
            assert_eq!(row.matched.is_some(), i == 0, "{row:?}");
            let lookup = row.original.lookup.as_ref().unwrap();
            let blocked = &stopped.rows[i];
            assert!(blocked.matched.is_none());
            if i % 2 == 0 {
                assert_eq!(
                    lookup.target,
                    Ok(SemanticKey::new(path(winner), "f", 0).unwrap())
                );
                let failed = blocked.original.lookup.as_ref().unwrap();
                assert_eq!(
                    failed.target,
                    Err(ExportFailure::Path(Failure::Configuration))
                );
                assert_eq!(failed.trace.len(), 2);
                assert_eq!(failed.trace[0], lookup.trace[0]);
                assert_eq!(failed.trace[1].importer, path("bar.ts"));
            } else {
                assert_eq!(lookup.target, Err(ExportFailure::MissingExport));
                assert_eq!(blocked, row);
            }
        }
    }
}

#[test]
fn access_index_and_worker_failures_are_distinct() {
    let s = snapshot(
        &["x.py", "x.d.ts"],
        &[("large.ts", SkipReason::TooLarge)],
        &["vendor"],
    );
    let graph = ExportGraph::new(&s);
    for name in ["x.py", "x.d.ts", "large.ts", "vendor/x.ts", "gone.ts"] {
        let p = path(name);
        let err = graph.resolve_calls(&p, 0).unwrap_err();
        assert_eq!(
            graph.resolve_classified_calls(&p, 0, &Default::default(), |_| panic!()),
            Err(ClassifiedFailure::Importer(err))
        );
    }
    for (src, err) in [
        (
            "function broken(",
            ClassifiedFailure::Importer(ExportFailure::Unindexable(UnknownCause::ParseError)),
        ),
        (
            "f()",
            ClassifiedFailure::Lowering(UnknownCause::FrontendPanic),
        ),
    ] {
        let s = files(src, &[]);
        assert_eq!(
            ExportGraph::new(&s).resolve_classified_calls(
                &path(MAIN),
                0,
                &Default::default(),
                |_| panic!("classifier")
            ),
            Err(err)
        );
    }
}

#[test]
fn partial_owner_does_not_suppress_healthy_neighbor() {
    let src = "import {f} from './a'; function* gen(x){yield x; f()} function ok(){f()}";
    let s = files(src, &[("a.ts", LIB)]);
    let out = ExportGraph::new(&s)
        .resolve_classified_calls(&path(MAIN), 0, &Default::default(), |_| Sink)
        .unwrap();
    assert_eq!(
        out.lowered,
        lower::file(&path(MAIN), src.as_bytes(), |_| Sink).unwrap()
    );
    assert_eq!(out.rows.len(), 2);
    assert!(!out.lowered.module.functions()[0].unsupported().is_empty());
    assert!(out.rows[1].matched.is_some());
    assert_eq!(
        out.rows[1].classified.site.function().qualified_symbol(),
        "ok"
    );
}
