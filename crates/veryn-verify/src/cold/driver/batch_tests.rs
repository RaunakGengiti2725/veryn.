use super::*;
use std::{collections::BTreeMap, sync::Mutex};
use veryn_core::{
    evidence::UnknownCause,
    id::SiteKind,
    snapshot::{CapturedPath, FileEntry, Language, PolicySource, SkipReason},
};
use veryn_lang::{
    resolve::{
        ConfiguredEdges, Failure, classified::ClassifiedFailure, graph::ExportFailure,
        require::LoaderHost, require_members::Namespaces, worker::ResolutionInputs,
    },
    ts::lower,
};

const POLICY: &str = r#"schema_version=0
[[guard]]
callee = { import = "./bridge", name = "check" }
kind = "async_throws"
establishes = { pred = "ServiceWrite", args = ["arg:0", "arg:1"] }
"#;

fn path(name: &str) -> RepoPath {
    RepoPath::new(name).unwrap()
}

fn snapshot(files: &[(&str, &str)], policy: &str) -> Snapshot {
    Snapshot::new(
        files
            .iter()
            .map(|&(p, src)| {
                let lang = if p.ends_with(".py") {
                    Language::Python
                } else {
                    Language::TypeScript
                };
                (path(p), FileEntry::new(src, lang))
            })
            .collect(),
        [(CapturedPath::from_bytes(b"skip.ts"), SkipReason::TooLarge)].into(),
        [CapturedPath::from_bytes(b"excluded")].into(),
        PolicySource::new(path("policy.toml"), policy),
    )
}

fn mixed(implementation: &str) -> Snapshot {
    let source = r#"import {check} from "./bridge";
    import type {T} from "./impl";
    import {lost} from "./absent";
    function first(x:T){require(x);check(x,x);require('./bridge').check(x,x);lost();return;check(x,x)}
    function second(y){require(y)}
    function shadow(require,x){require(x)}
    function hidden(check){check()}
    "#;
    snapshot(
        &[
            ("a.ts", source),
            ("b.ts", source),
            ("bridge.ts", "export {check} from './impl'"),
            ("impl.ts", implementation),
            ("broken.ts", "const = ;"),
            ("d.d.ts", "declare function f():void"),
            ("other.py", "f()"),
        ],
        POLICY,
    )
}

// Supply the worker inputs directly, independently of settings.inputs and the driver.
fn reference(
    s: &Snapshot,
    hops: usize,
    edges: &ConfiguredEdges,
    ns: &Namespaces,
) -> BTreeMap<RepoPath, Result<veryn_lang::resolve::worker::WorkerBatch, ClassifiedFailure>> {
    let graph = ExportGraph::new(s);
    let parsed = policy::parse(POLICY).unwrap();
    let model = CallModel::new(&parsed);
    let classify = |call: &veryn_lang::symbols::Call| bind::classify(&model, call);
    let files: Vec<_> = s
        .files()
        .iter()
        .map(|(p, f)| (p, f.text().as_bytes()))
        .collect();
    let legacy = lower::batch(&files, classify);
    thread::scope(|scope| {
        thread::Builder::new()
            .stack_size(WORKER_STACK_SIZE)
            .spawn_scoped(scope, || {
                files
                    .iter()
                    .zip(legacy)
                    .map(|(&(p, _), old)| {
                        let host = if p.as_str() == "a.ts" {
                            LoaderHost::StableCommonJs(p)
                        } else {
                            LoaderHost::Unproven
                        };
                        let result = graph.resolve_on_worker(
                            ResolutionInputs {
                                importer: p,
                                configured: edges,
                                hop_limit: hops,
                                host,
                                namespaces: ns,
                            },
                            classify,
                        );
                        if let Ok(worker) = &result {
                            assert_eq!(worker.members.batch.calls.lowered, old.unwrap());
                        }
                        (p.clone(), result)
                    })
                    .collect()
            })
            .unwrap()
            .join()
            .unwrap()
    })
}

#[test]
fn full_evidence_matches_direct_workers_across_settings_and_snapshots() {
    let drivers = [1, 2, 8].map(|n| Driver::new(n).unwrap());
    let ns: Namespaces = [(path("a.ts"), path("bridge.ts"))].into_iter().collect();
    let mut previous = None;
    for implementation in [
        "export function check(a,b){}",
        "export function check(a,b){other(a)}",
    ] {
        let s = mixed(implementation);
        for (hops, marked) in [(1, false), (0, false), (1, true)] {
            let edges: ConfiguredEdges = marked
                .then(|| (path("bridge.ts"), "./impl".into()))
                .into_iter()
                .collect();
            let settings = ResolutionSettings::new(hops, edges.clone(), [path("a.ts")], ns.clone());
            let expected = reference(&s, hops, &edges, &ns);
            let serial = Driver::resolve_serial(&s, &settings).unwrap();
            assert_eq!(serial.settings_digest, settings.digest());
            assert_eq!(serial.outcomes, expected);
            for driver in &drivers {
                for seed in [None, Some(0), Some(1 << 63), Some(u64::MAX)] {
                    assert_eq!(
                        driver.resolve_parallel(&s, &settings, seed).unwrap(),
                        serial
                    );
                }
            }
            let a = expected[&path("a.ts")].as_ref().unwrap();
            let b = expected[&path("b.ts")].as_ref().unwrap();
            assert_eq!(a.dynamic.len(), 2);
            assert!(b.dynamic.is_empty());
            assert_eq!(a.dynamic[0].site.ordinal(), a.dynamic[1].site.ordinal());
            assert_ne!(a.dynamic[0].site.function(), a.dynamic[1].site.function());
            let rows = &a.members.batch.calls.rows;
            let guard = rows
                .iter()
                .find(|r| r.classified.site.kind() == SiteKind::Guard)
                .unwrap();
            let lookup = guard.original.lookup.as_ref().unwrap();
            assert!(rows.iter().any(|r| {
                r.original.lookup.as_ref().is_some_and(|l| {
                    l.target == Err(ExportFailure::Path(Failure::Missing))
                        && !l.trace[0].resolution.missing.is_empty()
                })
            }));
            if marked {
                assert_eq!(lookup.trace.len(), 2);
                assert_eq!(
                    lookup.target,
                    Err(ExportFailure::Path(Failure::Configuration))
                );
            } else if hops == 0 {
                assert_eq!(lookup.target, Err(ExportFailure::HopLimit));
            } else {
                assert!(lookup.target.is_ok());
                assert!(guard.matched.is_some());
                assert!(rows.iter().any(|r|r.classified.site.kind()==SiteKind::Guard && r.matched.is_none()));
                if let Some(old) = previous.replace(serial) {
                    assert_ne!(old.outcomes, expected);
                }
            }
            assert!(matches!(
                expected[&path("broken.ts")],
                Err(ClassifiedFailure::Importer(ExportFailure::Unindexable(_)))
            ));
            assert_eq!(
                expected[&path("d.d.ts")],
                Err(ClassifiedFailure::Importer(ExportFailure::Path(
                    Failure::Declaration
                )))
            );
            assert_eq!(
                expected[&path("other.py")],
                Err(ClassifiedFailure::Importer(ExportFailure::Path(
                    Failure::WrongLanguage(path("other.py"))
                )))
            );
        }
    }
}

fn settings() -> ResolutionSettings {
    ResolutionSettings::new(1, Default::default(), [], Default::default())
}

#[test]
fn schedule_and_merge_preserve_pairs_and_reuse_pool_threads() {
    let s = snapshot(
        &[
            ("a.ts", "one();two()"),
            ("b.ts", "new Thing()"),
            ("c.ts", "three()"),
            ("d.d.ts", "bad()"),
            ("e.py", "bad()"),
            ("f.ts", "const = ;"),
        ],
        POLICY,
    );
    let config = settings();
    let expected = Driver::resolve_serial(&s, &config).unwrap();
    let caller = thread::current().id();
    for width in [None, Some(1), Some(2), Some(8)] {
        let pool = width.map(|n| Driver::new(n).unwrap());
        let ids = || {
            pool.as_ref()
                .map(|driver| driver.pool.broadcast(|_| thread::current().id()))
        };
        let original = ids();
        for (seed, scheduled, merged) in [
            (None, "abcdef", "abcdef"),
            (Some(0), "ecfdab", "cafbde"),
            (Some(1 << 63), "dcfeab", "eadcfb"),
            (Some(u64::MAX), "dfabec", "cabedf"),
        ] {
            if width.is_none() && seed.is_some() {
                continue;
            }
            let events = Mutex::new(Vec::new());
            let result = resolve(&s, &config, pool.as_ref().map(|p| (p, seed)), |phase, p| {
                events
                    .lock()
                    .unwrap()
                    .push((phase, p.clone(), thread::current().id()));
            })
            .unwrap();
            assert_eq!(result, expected);
            assert_eq!(ids(), original);
            let mut order = String::new();
            let mut starts = String::new();
            let mut merges = String::new();
            let mut workers = BTreeMap::new();
            let mut calls = Vec::new();
            for (phase, p, id) in events.into_inner().unwrap() {
                let letter = p.as_str().chars().next().unwrap();
                match phase {
                    Phase::Scheduled => {
                        assert_eq!(id, caller);
                        assert!(starts.is_empty());
                        order.push(letter);
                    }
                    Phase::Started { width: n, worker } => {
                        assert_eq!(order, scheduled);
                        assert!(merges.is_empty());
                        assert_eq!(n, width.unwrap_or(1));
                        assert_ne!(id, caller);
                        if let Some(ids) = &original {
                            assert_eq!(ids[worker.unwrap()], id);
                        } else {
                            assert_eq!(worker, None);
                            assert!(workers.values().all(|v| *v == (worker, id)));
                        }
                        assert!(workers.insert(p, (worker, id)).is_none());
                        starts.push(letter);
                    }
                    Phase::Classifying { worker } => {
                        assert!(merges.is_empty());
                        assert_eq!(workers[&p], (worker, id));
                        calls.push(p);
                    }
                    Phase::Merging => {
                        assert_eq!(id, caller);
                        assert_eq!(workers.len(), 6);
                        merges.push(letter);
                    }
                }
            }
            assert_eq!(order, scheduled);
            assert_eq!(merges, merged);
            assert_eq!(
                workers.keys().collect::<Vec<_>>(),
                s.files().keys().collect::<Vec<_>>()
            );
            if width.unwrap_or(1) == 1 {
                assert_eq!(starts, scheduled);
            }
            calls.sort();
            assert_eq!(calls, [path("a.ts"), path("a.ts"), path("c.ts")]);
        }
    }
}

#[test]
fn serial_join_failure_is_distinct_from_per_file_recovery() {
    let s = snapshot(&[("a.ts", "first()"), ("b.ts", "next()")], POLICY);
    let config = settings();
    let started = resolve(&s, &config, None, |phase, _| {
        if matches!(phase, Phase::Started { .. }) {
            panic!("outside lowering")
        }
    });
    assert!(matches!(started, Err(ResolutionError::Join)));
    let mut expected = Driver::resolve_serial(&s, &config).unwrap();
    assert!(expected.outcomes.values().all(Result::is_ok));
    expected.outcomes.insert(
        path("a.ts"),
        Err(ClassifiedFailure::Lowering(UnknownCause::FrontendPanic)),
    );
    let pool = Driver::new(1).unwrap();
    for parallel in [None, Some((&pool, None))] {
        let result = resolve(&s, &config, parallel, |phase, p| {
            if matches!(phase, Phase::Classifying { .. }) && p.as_str() == "a.ts" {
                panic!("inside lowering")
            }
        })
        .unwrap();
        assert_eq!(result, expected);
    }
}

#[test]
fn invalid_policy_and_empty_inventory_schedule_nothing() {
    let pool = Driver::new(2).unwrap();
    let config = settings();
    for parallel in [None, Some((&pool, Some(0)))] {
        let invalid = snapshot(&[("a.ts", "a()")], "invalid");
        let empty = snapshot(&[], POLICY);
        let unexpected = |_: Phase, _: &RepoPath| panic!("unexpected event");
        assert!(matches!(
            resolve(&invalid, &config, parallel, unexpected),
            Err(ResolutionError::Policy(_))
        ));
        assert!(
            resolve(&empty, &config, parallel, unexpected)
                .unwrap()
                .outcomes
                .is_empty()
        );
    }
}
