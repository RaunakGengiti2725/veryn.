use super::{
    CapturedPath, Failure, FileEntry, Language, PolicySource, ReadErrorKind, Request, Resolver,
    SkipReason, Snapshot, path,
};
use veryn_core::id::SiteKind::{Call, Guard};
use veryn_lang::{
    resolve::{
        ConfiguredEdges,
        graph::ExportGraph,
        require::{Discovery, LoaderHost, RequireBatch},
    },
    ts::lower::{RequireArgument, RequireOrigin},
};

fn files(src: &str, others: &[&str], blocked: &[(&str, SkipReason)]) -> Snapshot {
    Snapshot::new(
        std::iter::once(("a.ts", src))
            .chain(others.iter().map(|n| (*n, "export const x=0;")))
            .map(|(n, s)| (path(n), FileEntry::new(s, Language::TypeScript)))
            .collect(),
        blocked
            .iter()
            .map(|(n, r)| (CapturedPath::from_bytes(n.as_bytes()), *r))
            .collect(),
        Default::default(),
        PolicySource::new(path("policy.toml"), ""),
    )
}

fn discover(s: &Snapshot) -> RequireBatch {
    let p = path("a.ts");
    ExportGraph::new(s)
        .resolve_require_calls(
            &p,
            0,
            &Default::default(),
            LoaderHost::StableCommonJs(&p),
            |_| Call,
        )
        .unwrap()
}

#[test]
fn host_is_importer_specific_and_configuration_uses_decoded_text() {
    let src = "\u{feff}function f(){/*λ*/require(('./p' as string));require('.\\x2fp');require('./p')();require('./q');return;require('./dead');}";
    let s = files(src, &["p.ts", "q.ts", "dead.ts", "other.ts"], &[]);
    let p = path("a.ts");
    let other = path("other.ts");
    let g = ExportGraph::new(&s);
    for marked in [false, true] {
        let edges: ConfiguredEdges =
            [(if marked { p.clone() } else { other.clone() }, "./p".into())]
                .into_iter()
                .collect();
        let baseline = g.resolve_classified_calls(&p, 0, &edges, |_| Call).unwrap();
        for host in [
            LoaderHost::default(),
            LoaderHost::StableCommonJs(&other),
            LoaderHost::StableCommonJs(&p),
        ] {
            let batch = g
                .resolve_require_calls(&p, 0, &edges, host, |_| Call)
                .unwrap();
            assert_eq!(batch.calls, baseline);
            assert_eq!(batch.requests.len(), 5);
            assert_eq!(baseline.rows.len(), 6);
            assert_eq!(
                baseline.rows[2].classified.start,
                baseline.rows[3].classified.start
            );
            for (n, row) in batch.requests.iter().enumerate() {
                let i = [0, 1, 3, 4, 5][n];
                let c = &baseline.rows[i].classified;
                assert_eq!(row.site, c.site);
                assert_eq!(row.site.ordinal(), n as u32);
                assert_eq!(row.location.start, c.start);
                assert!(
                    src[row.location.start as usize..row.location.end as usize]
                        .starts_with("require(")
                );
                assert_eq!(row.origin, RequireOrigin::HostCandidate);
                if host != LoaderHost::StableCommonJs(&p) {
                    assert_eq!(row.discovery, Discovery::Withheld);
                    assert!(row.instruction.is_none());
                    continue;
                }
                let spec = ["./p", "./p", "./p", "./q", "./dead"][n];
                let req = if marked && n < 3 {
                    Request::Configured
                } else {
                    Request::Script(spec)
                };
                let lookup = Resolver::new(&s).resolve(&p, req);
                assert_eq!(row.instruction.is_some(), lookup.target.is_ok() && n != 4);
                assert_eq!(row.discovery, Discovery::Path(lookup));
                assert!(baseline.rows[i].matched.is_none());
            }
        }
    }
}

#[test]
fn alternating_roles_and_partial_emissions_survive_malformed_literals() {
    let s = files(
        r"require('./p');require('\uD800');require('./p');",
        &["p.ts"],
        &[],
    );
    let p = path("a.ts");
    let mut count = std::cell::Cell::new(0);
    let counter = &mut count;
    let batch = ExportGraph::new(&s)
        .resolve_require_calls(
            &p,
            0,
            &Default::default(),
            LoaderHost::StableCommonJs(&p),
            move |_| {
                let n = counter.get();
                counter.set(n + 1);
                if n % 2 == 0 { Guard } else { Call }
            },
        )
        .unwrap();
    assert_eq!(count.get(), 3);
    let [first, bad, last] = batch.requests.as_slice() else {
        panic!()
    };
    assert_eq!(first.site.kind(), Guard);
    assert_eq!(bad.site.kind(), Call);
    assert_eq!(last.site.kind(), Guard);
    assert_eq!(last.site.ordinal(), 1);
    assert_eq!(bad.discovery, Discovery::MalformedLiteral);
    assert_eq!(first.discovery, last.discovery);
    assert!(first.instruction.is_some() && bad.instruction.is_none() && last.instruction.is_none());
}

#[test]
fn dynamic_optional_shadowed_and_reassigned_are_distinct() {
    let s = files(
        "require(x); require(...xs); require('./p',x); require?.('./p'); function f(require){require('./p')} new require('./p'); obj.require('./p');",
        &["p.ts"],
        &[],
    );
    let b = discover(&s);
    assert_eq!(b.requests.len(), 5);
    for r in &b.requests[..3] {
        assert_eq!(r.discovery, Discovery::Dynamic);
        assert!(matches!(
            r.request.argument,
            RequireArgument::Dynamic { .. }
        ));
    }
    assert!(b.requests[3].request.optional);
    assert!(
        b.requests[3..]
            .iter()
            .all(|r| r.discovery == Discovery::Withheld)
    );
    assert!(b.requests.iter().all(|r| r.instruction.is_none()));
    for src in [
        "require('./p');require=other;",
        "declare function require(x:string):void;require('./p');",
    ] {
        let b = discover(&files(src, &["p.ts"], &[]));
        assert_eq!(b.requests.len(), 1);
        assert_eq!(b.requests[0].discovery, Discovery::Withheld);
    }
}

#[test]
fn bound_import_retains_its_ordinary_export_lookup() {
    let s = Snapshot::new(
        [
            ("a.ts", "import {require} from './lib'; require('./p');"),
            ("lib.ts", "export function require(){}"),
            ("p.ts", ""),
        ]
        .into_iter()
        .map(|(n, t)| (path(n), FileEntry::new(t, Language::TypeScript)))
        .collect(),
        Default::default(),
        Default::default(),
        PolicySource::new(path("policy.toml"), ""),
    );
    let b = discover(&s);
    assert_eq!(b.requests[0].discovery, Discovery::Withheld);
    assert!(b.calls.rows[0].matched.is_some());
    let b = discover(&files(
        "import type {T} from './lib';require('./p');",
        &["p.ts"],
        &[],
    ));
    assert!(b.requests[0].instruction.is_some());
}

#[test]
fn path_winners_and_ordered_misses_follow_the_snapshot() {
    let src = "require('./p');require('../x');require('bare');require('./missing');";
    for names in [&["p/index.ts"][..], &["p/index.ts", "p.ts"], &[]] {
        let s = files(src, names, &[]);
        let b = discover(&s);
        assert_eq!(b.requests.len(), 4);
        for (row, spec) in b.requests.iter().zip(["./p", "../x", "bare", "./missing"]) {
            let expected = Resolver::new(&s).resolve(&path("a.ts"), Request::Script(spec));
            assert_eq!(row.instruction.is_some(), expected.target.is_ok());
            assert_eq!(row.discovery, Discovery::Path(expected));
        }
    }
    for reason in [
        SkipReason::TooLarge,
        SkipReason::ReadError(ReadErrorKind::PermissionDenied),
    ] {
        let b = discover(&files(src, &["p/index.ts"], &[("p.ts", reason)]));
        let Discovery::Path(res) = &b.requests[0].discovery else {
            panic!()
        };
        assert_eq!(res.target, Err(Failure::Skipped(path("p.ts"), reason)));
        assert!(res.missing.is_empty());
        assert!(b.requests[0].instruction.is_none());
    }
}

#[test]
fn erased_requests_are_withheld_and_nested_arguments_keep_their_own_site() {
    let s = files(
        "import type {require} from './lib'; interface A {[f(require('./p'))]:any} require(require('./p'));",
        &["p.ts"],
        &[],
    );
    let batch = discover(&s);
    let [erased, outer, inner] = batch.requests.as_slice() else {
        panic!()
    };
    assert_eq!(erased.discovery, Discovery::Withheld);
    assert_eq!(erased.origin, RequireOrigin::Unproven);
    assert_eq!(outer.discovery, Discovery::Dynamic);
    assert!(matches!(&inner.discovery, Discovery::Path(r) if r.target == Ok(path("p.ts"))));
    assert!(erased.instruction.is_none() && outer.instruction.is_none());
    assert!(outer.location.start < inner.location.start && inner.location.end < outer.location.end);
}

#[test]
fn absent_importer_fails_before_the_classifier_runs() {
    let s = files("require('./p')", &["p.ts"], &[]);
    let graph = ExportGraph::new(&s);
    let p = path("absent.ts");
    let expected = graph
        .resolve_classified_calls(&p, 0, &Default::default(), |_| panic!())
        .unwrap_err();
    assert_eq!(
        graph
            .resolve_require_calls(
                &p,
                0,
                &Default::default(),
                LoaderHost::StableCommonJs(&p),
                |_| panic!()
            )
            .unwrap_err(),
        expected
    );
}
