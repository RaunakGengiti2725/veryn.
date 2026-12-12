use super::{FileEntry, Language, PolicySource, Snapshot, path};
use std::{cell::Cell, thread};
use veryn_core::{
    evidence::UnknownCause,
    id::SiteKind::{Guard, Sink},
    ir::{Instr, Operand},
};
use veryn_lang::{
    frontend::WORKER_STACK_SIZE,
    resolve::{
        classified::ClassifiedFailure,
        graph::ExportGraph,
        require::LoaderHost,
        worker::{ArgumentShape, ResolutionInputs},
    },
};

fn snapshot(src: &str) -> Snapshot {
    Snapshot::new(
        [
            ("a.ts", src),
            ("p.ts", "export function f(){}"),
            ("bad.ts", "function ("),
            ("b.ts", "require(x);require('./bad').f()"),
        ]
        .into_iter()
        .map(|(p, s)| (path(p), FileEntry::new(s, Language::TypeScript)))
        .collect(),
        Default::default(),
        Default::default(),
        PolicySource::new(path("policy.toml"), ""),
    )
}

fn scoped<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    thread::scope(|s| {
        thread::Builder::new()
            .stack_size(WORKER_STACK_SIZE)
            .spawn_scoped(s, f)
            .unwrap()
            .join()
            .unwrap()
    })
}

#[test]
fn precise_carriers_survive_reassignment_and_partial_lowering() {
    let s = snapshot(
        r"function a(v,xs){let x=require(v);x=42;require((0,v));(require as any)(v!);require(...xs);require(v,...xs,v,...xs);require();require(v,x);require(v)();return;require(v)}
function b(v){require(require(v),'\uD800')}
function c(v){require('\uD800')}
function d(require,v){require(v)}
function e(v){require?.(v)}
function f(v){obj['require'](v)}
function g(v){require(v)}",
    );
    let g = ExportGraph::new(&s);
    let a = path("a.ts");
    let mut input = ResolutionInputs {
        importer: &a,
        configured: &Default::default(),
        namespaces: &Default::default(),
        host: LoaderHost::StableCommonJs(&a),
        hop_limit: 1,
    };
    let out = scoped(|| g.resolve_on_worker(input, |_| Guard)).unwrap();
    let calls = &out.members.batch.calls;
    let lower = &calls.lowered;
    let expected = [0, 1, 2, 3, 4, 5, 6, 8, 11, 16];
    assert_eq!(out.dynamic.len(), expected.len());
    for (d, i) in out.dynamic.iter().zip(expected) {
        assert_eq!(d.site, calls.rows[i].classified.site);
        let f = lower
            .module
            .functions()
            .iter()
            .find(|f| f.key() == d.site.function())
            .unwrap();
        let body = f.block(d.instruction.block).unwrap().instrs();
        let at = d.instruction.index as usize;
        let Instr::Call {
            dst, site, args, ..
        } = &body[at]
        else {
            panic!()
        };
        assert_eq!((site, *dst), (&d.site, d.dst));
        if i == 0 {
            assert_eq!(body[at + 1].dst(), Some(*dst));
        }
        if i <= 2 {
            assert!(matches!(args.as_slice(), [Operand::Local(_)]));
        }
        assert_eq!(
            d.argument,
            match i {
                1 => ArgumentShape::Expression,
                3 => ArgumentShape::Spread {
                    count: 1,
                    positions: vec![0]
                },
                4 => ArgumentShape::Spread {
                    count: 4,
                    positions: vec![1, 3]
                },
                5 => ArgumentShape::Empty,
                6 => ArgumentShape::Multiple(2),
                _ => ArgumentShape::Identifier,
            }
        );
    }
    assert!(
        out.members
            .batch
            .requests
            .iter()
            .all(|r| r.instruction.is_none())
    );
    let other = path("b.ts");
    for host in [LoaderHost::Unproven, LoaderHost::StableCommonJs(&other)] {
        input.host = host;
        assert!(
            scoped(|| g.resolve_on_worker(input, |_| Guard))
                .unwrap()
                .dynamic
                .is_empty()
        );
    }
}

#[test]
fn parallel_and_serial_batches_match_after_a_classifier_panic() {
    let s = snapshot(
        "import {f} from './p'; f(); new Box(); require('./p').f();require(v); require('./missing');",
    );
    let g = ExportGraph::new(&s);
    let ns = [(path("a.ts"), path("p.ts"))].into_iter().collect();
    let run = |reverse: bool| {
        let mut files = ["a.ts", "missing.ts", "bad.ts", "b.ts", "a.ts"];
        if reverse {
            files.reverse();
        }
        for name in files {
            let a = path(name);
            for marked in [false, true] {
                let edges = marked
                    .then(|| (a.clone(), "./p".to_owned()))
                    .into_iter()
                    .collect();
                let host = LoaderHost::StableCommonJs(&a);
                let input = ResolutionInputs {
                    importer: &a,
                    configured: &edges,
                    namespaces: &ns,
                    host,
                    hop_limit: 2,
                };
                if name == "a.ts" {
                    assert_eq!(
                        g.resolve_on_worker(input, |_| panic!("isolated")),
                        Err(ClassifiedFailure::Lowering(UnknownCause::FrontendPanic))
                    );
                }
                for alt in [false, true] {
                    let role = |i: usize| {
                        if alt && !i.is_multiple_of(2) {
                            Sink
                        } else {
                            Guard
                        }
                    };
                    let mut seen = Cell::new(0);
                    let n = &mut seen;
                    let prior = g.resolve_require_members(&a, 2, &edges, host, &ns, move |_| {
                        let i = n.get();
                        n.set(i + 1);
                        role(i)
                    });
                    let owner = thread::current().id();
                    let count = Cell::new(0);
                    let actual = g.resolve_on_worker(input, |_| {
                        assert_eq!(thread::current().id(), owner);
                        let i = count.get();
                        count.set(i + 1);
                        role(i)
                    });
                    assert_eq!(count.get(), seen.get());
                    assert_eq!(actual.as_ref().map(|r| &r.members), prior.as_ref());
                    if let Ok(batch) = actual {
                        assert_eq!(
                            count.get(),
                            batch
                                .members
                                .batch
                                .calls
                                .rows
                                .iter()
                                .filter(|r| !r.classified.construction)
                                .count()
                        );
                        assert_eq!(batch.dynamic.len(), 1);
                        if name == "a.ts" {
                            assert_eq!(batch.members.members[0].matched.is_some(), !marked);
                        }
                    } else {
                        assert!(matches!(name, "bad.ts" | "missing.ts"));
                    }
                }
            }
        }
    };
    scoped(|| run(false));
    thread::scope(|s| {
        for reverse in [true, false, true] {
            thread::Builder::new()
                .stack_size(WORKER_STACK_SIZE)
                .spawn_scoped(s, move || run(reverse))
                .unwrap();
        }
    });
}

#[test]
fn erased_rebound_and_imported_loaders_have_no_dynamic_carrier() {
    for src in [
        "interface A {[f(require(x))]:any}",
        "require(x); require=other;",
        "import {f as require} from './p'; require(x);",
    ] {
        let s = snapshot(src);
        let graph = ExportGraph::new(&s);
        let a = path("a.ts");
        let input = ResolutionInputs {
            importer: &a,
            configured: &Default::default(),
            host: LoaderHost::StableCommonJs(&a),
            namespaces: &Default::default(),
            hop_limit: 1,
        };
        let out = scoped(|| graph.resolve_on_worker(input, |_| Sink)).unwrap();
        assert!(out.dynamic.is_empty());
        assert_eq!(out.members.batch.requests.len(), 1);
        assert_eq!(
            out.members.batch.requests[0].discovery,
            veryn_lang::resolve::require::Discovery::Withheld
        );
        assert_eq!(
            out.members
                .batch
                .calls
                .rows
                .iter()
                .any(|r| r.matched.is_some()),
            src.starts_with("import")
        );
    }
}
