use super::{
    Failure, FileEntry, Language, PolicySource, Resolution, SkipReason, Snapshot, path, snapshot,
};
use veryn_lang::resolve::{
    ConfiguredEdges,
    graph::{ExportFailure, ExportGraph, Lookup, Step},
};

const MAIN: &str = "src/main.ts";

fn sources(files: &[(&str, &str)]) -> Snapshot {
    Snapshot::new(
        files
            .iter()
            .map(|&(p, text)| (path(p), FileEntry::new(text, Language::TypeScript)))
            .collect(),
        Default::default(),
        Default::default(),
        PolicySource::new(path("policy.toml"), ""),
    )
}

fn marked(importer: &str, specifier: &str) -> ConfiguredEdges {
    [(path(importer), specifier.to_owned())]
        .into_iter()
        .collect()
}

fn stopped(ordinary: &Lookup, index: usize) -> Lookup {
    let mut trace = ordinary.trace[..=index].to_vec();
    trace[index].resolution = Resolution {
        target: Err(Failure::Configuration),
        missing: vec![],
        packages: vec![],
    };
    Lookup {
        target: Err(ExportFailure::Path(Failure::Configuration)),
        trace,
    }
}

#[test]
fn every_reached_edge_uses_its_own_importer_and_semantic_text() {
    for (first, second, names) in [
        (
            "export {run} from './b'",
            "export {run} from './c'",
            ["run"; 3],
        ),
        (
            r"import {go as local} from './\u0062'; export {local as start}",
            "export {run as go} from './c'",
            ["start", "go", "run"],
        ),
    ] {
        let s = sources(&[
            (MAIN, "import {run, start} from './a'"),
            ("src/a.ts", first),
            ("src/b.ts", second),
            ("src/c.ts", "export function run(){}"),
        ]);
        let graph = ExportGraph::new(&s);
        let lookup = |limit, edges: &ConfiguredEdges| {
            graph.resolve_with_configured(&path(MAIN), "./a", names[0], limit, edges)
        };
        let ordinary = graph.resolve(&path(MAIN), "./a", names[0], 2);
        assert!(ordinary.target.is_ok());
        assert_eq!(ordinary.trace.len(), 3);
        assert_eq!(lookup(2, &ConfiguredEdges::default()), ordinary);
        for (i, (importer, spec)) in [(MAIN, "./a"), ("src/a.ts", "./b"), ("src/b.ts", "./c")]
            .into_iter()
            .enumerate()
        {
            let step = &ordinary.trace[i];
            assert_eq!(step.importer, path(importer));
            assert_eq!(step.specifier, spec);
            assert_eq!(step.name, names[i]);
            let edges = marked(importer, spec);
            assert_eq!(lookup(i, &edges), stopped(&ordinary, i));
            if i > 0 {
                assert_eq!(
                    lookup(i - 1, &edges),
                    Lookup {
                        target: Err(ExportFailure::HopLimit),
                        trace: ordinary.trace[..i].to_vec()
                    }
                );
            }
            assert_eq!(lookup(2, &marked("src/c.ts", spec)), ordinary);
            assert_eq!(lookup(2, &marked(importer, &format!("./{spec}"))), ordinary);
        }
        assert_eq!(lookup(2, &marked("src/a.ts", r"./\u0062")), ordinary);
        assert_eq!(graph.resolve(&path(MAIN), "./a", names[0], 2), ordinary);
    }
}

#[test]
fn repeated_markers_apply_to_all_names_but_only_exact_pairs() {
    let s = sources(&[
        (MAIN, ""),
        ("src/other.ts", ""),
        ("src/a.ts", "export function f(){} export function g(){}"),
    ]);
    let graph = ExportGraph::new(&s);
    let pairs = [
        (path(MAIN), "other".to_owned()),
        (path(MAIN), "./a".to_owned()),
        (path("src/other.ts"), "pkg".to_owned()),
        (path(MAIN), "./a".to_owned()),
    ];
    let edges: ConfiguredEdges = pairs.iter().cloned().collect();
    assert_eq!(edges, pairs.into_iter().rev().collect());
    for (from, spec, name, hit) in [
        (MAIN, "./a", "f", true),
        (MAIN, "./a", "g", true),
        (MAIN, "././a", "g", false),
        ("src/other.ts", "./a", "f", false),
        ("src/other.ts", "pkg", "f", true),
        (MAIN, "pkg", "f", false),
    ] {
        let ordinary = graph.resolve(&path(from), spec, name, 0);
        if spec == "pkg" {
            assert_eq!(
                ordinary.target,
                Err(ExportFailure::Path(Failure::BareSpecifier))
            );
        } else {
            assert!(ordinary.target.is_ok());
        }
        let result = graph.resolve_with_configured(&path(from), spec, name, 0, &edges);
        assert_eq!(result, if hit { stopped(&ordinary, 0) } else { ordinary });
    }
}

#[test]
fn access_failures_precede_configuration() {
    let s = snapshot(&[], &[("src/link", SkipReason::Symlink)], &["vendor"]);
    let graph = ExportGraph::new(&s);
    for (from, failure) in [
        (MAIN, Failure::MissingImporter),
        (
            "src/link/a.ts",
            Failure::Skipped(path("src/link"), SkipReason::Symlink),
        ),
        ("vendor/a.ts", Failure::Excluded(path("vendor"))),
    ] {
        let edges = marked(from, "./x");
        let lookup = graph.resolve_with_configured(&path(from), "./x", "run", 0, &edges);
        assert_eq!(
            lookup.trace,
            [Step {
                importer: path(from),
                specifier: "./x".into(),
                name: "run".into(),
                resolution: Resolution {
                    target: Err(failure.clone()),
                    missing: vec![],
                    packages: vec![]
                }
            }]
        );
        assert_eq!(lookup.target, Err(ExportFailure::Path(failure.clone())));
        assert_eq!(
            graph.resolve_calls_with_configured(&path(from), 0, &edges),
            Err(ExportFailure::Path(failure))
        );
    }
}

#[test]
fn unreachable_markers_preserve_opaque_and_cycle_boundaries() {
    let s = sources(&[
        (MAIN, ""),
        (
            "src/a.ts",
            "export * from './hidden'; export {loop} from './b'",
        ),
        ("src/b.ts", "export {loop} from './a'"),
    ]);
    let graph = ExportGraph::new(&s);
    for (name, error) in [("f", ExportFailure::Opaque), ("loop", ExportFailure::Cycle)] {
        let ordinary = graph.resolve(&path(MAIN), "./a", name, usize::MAX);
        assert_eq!(ordinary.target, Err(error));
        assert_eq!(
            graph.resolve_with_configured(
                &path(MAIN),
                "./a",
                name,
                usize::MAX,
                &marked("src/a.ts", "./hidden")
            ),
            ordinary
        );
    }
}

#[test]
fn call_batches_only_consult_markers_after_eligibility() {
    let s = sources(&[
        (MAIN, r"import {start as f} from './\u0061'; f(); f?.();"),
        ("src/a.ts", "export {run as start} from './b'"),
        ("src/b.ts", "export function run(){}"),
    ]);
    let graph = ExportGraph::new(&s);
    let ordinary = graph.resolve_calls(&path(MAIN), 1).unwrap();
    assert_eq!(ordinary.len(), 2);
    let lookup = ordinary[0].lookup.as_ref().unwrap();
    assert!(lookup.target.is_ok());
    assert!(ordinary[1].lookup.is_none());
    assert_eq!(
        graph
            .resolve_calls_with_configured(&path(MAIN), 1, &ConfiguredEdges::default())
            .unwrap(),
        ordinary
    );
    for (i, edges) in [marked(MAIN, "./a"), marked("src/a.ts", "./b")]
        .iter()
        .enumerate()
    {
        let mut expected = ordinary.clone();
        expected[0].lookup = Some(stopped(lookup, i));
        assert_eq!(
            graph
                .resolve_calls_with_configured(&path(MAIN), 1, edges)
                .unwrap(),
            expected
        );
    }
    assert_eq!(graph.resolve_calls(&path(MAIN), 1).unwrap(), ordinary);
}
