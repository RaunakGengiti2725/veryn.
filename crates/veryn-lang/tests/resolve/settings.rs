use super::{FileEntry, Language, PolicySource, Snapshot, path};
use std::thread;
use veryn_core::{
    canon::to_compact_string,
    id::{SemanticKey, SiteKind::Guard},
};
use veryn_lang::{
    frontend::WORKER_STACK_SIZE,
    resolve::{
        ConfiguredEdges, Failure, ResolutionSettings,
        graph::{ExportFailure, ExportGraph},
        require::{Discovery, LoaderHost},
        require_members::Namespaces,
        worker::{ArgumentShape, ResolutionInputs},
    },
};

fn settings(
    limit: usize,
    edges: &[(&str, &str)],
    hosts: &[&str],
    grants: &[(&str, &str)],
) -> ResolutionSettings {
    ResolutionSettings::new(
        limit,
        edges
            .iter()
            .map(|&(a, s)| (path(a), s.to_owned()))
            .collect(),
        hosts.iter().copied().map(path),
        grants.iter().map(|&(a, p)| (path(a), path(p))).collect(),
    )
}

#[test]
fn canonical_records_and_digests() {
    check(
        settings(0, &[], &[], &[]),
        r#"{"schema":"veryn.resolver/0","hop_limit":0,"configured":{},"commonjs_hosts":[],"namespaces":{}}"#,
        "b3:79d48be285ad89b89b0270af1ad2de534f1e8ad7525392a0b52ab00ed47f9715",
    );
    check(
        settings(1, &[], &[], &[]),
        r#"{"schema":"veryn.resolver/0","hop_limit":1,"configured":{},"commonjs_hosts":[],"namespaces":{}}"#,
        "b3:7cd789c77f5c9a48467dd2335def223bde724098981a08d56f8b4c779503424c",
    );
    check(
        settings(4294967295, &[], &[], &[]),
        r#"{"schema":"veryn.resolver/0","hop_limit":4294967295,"configured":{},"commonjs_hosts":[],"namespaces":{}}"#,
        "b3:d69bf6c68b0370ef7df19b52e33ed1519012cd14d404a4fe9aa7eb7e6aa1cf69",
    );
    check(
        settings(
            1,
            &[("a.ts", "./P"), ("a.ts", "./p"), ("src/p.ts", "./q")],
            &[],
            &[],
        ),
        r#"{"schema":"veryn.resolver/0","hop_limit":1,"configured":{"a.ts":["./P","./p"],"src/p.ts":["./q"]},"commonjs_hosts":[],"namespaces":{}}"#,
        "b3:7c38c47dcc017fb0c47076bdaeee2944eee884131edbaad44b050a0314d5f9c1",
    );
    check(
        settings(1, &[], &["a.ts", "src/p.ts"], &[]),
        r#"{"schema":"veryn.resolver/0","hop_limit":1,"configured":{},"commonjs_hosts":["a.ts","src/p.ts"],"namespaces":{}}"#,
        "b3:6bc9ba79793bb8b0afa28f0490aced8d4c4a72a3a71ec59faae276bfac229a80",
    );
    check(
        settings(
            1,
            &[],
            &[],
            &[
                ("a.ts", "src/p.ts"),
                ("a.ts", "src/q.ts"),
                ("src/p.ts", "src/q.ts"),
            ],
        ),
        r#"{"schema":"veryn.resolver/0","hop_limit":1,"configured":{},"commonjs_hosts":[],"namespaces":{"a.ts":["src/p.ts","src/q.ts"],"src/p.ts":["src/q.ts"]}}"#,
        "b3:84ddebeae4c1ea493e7b66cb9eab22c0b3fa2a07298a58281639df99be6d79fb",
    );
    check(
        settings(
            1,
            &[("a.ts", "./P"), ("a.ts", "./p"), ("src/p.ts", "./q")],
            &["a.ts", "src/p.ts"],
            &[
                ("a.ts", "src/p.ts"),
                ("a.ts", "src/q.ts"),
                ("src/p.ts", "src/q.ts"),
            ],
        ),
        r#"{"schema":"veryn.resolver/0","hop_limit":1,"configured":{"a.ts":["./P","./p"],"src/p.ts":["./q"]},"commonjs_hosts":["a.ts","src/p.ts"],"namespaces":{"a.ts":["src/p.ts","src/q.ts"],"src/p.ts":["src/q.ts"]}}"#,
        "b3:0e6ee172b2609b84156d5fedf460e9c89ffd4ac06f87584f7db2728be1301397",
    );
    check(
        settings(
            1,
            &[
                ("a.ts", "./P"),
                ("a.ts", "./p"),
                ("src/p.ts", ""),
                ("src/p.ts", "./q"),
            ],
            &["a.ts", "src/p.ts"],
            &[
                ("a.ts", "src/p.ts"),
                ("a.ts", "src/q.ts"),
                ("src/p.ts", "src/q.ts"),
            ],
        ),
        r#"{"schema":"veryn.resolver/0","hop_limit":1,"configured":{"a.ts":["./P","./p"],"src/p.ts":["","./q"]},"commonjs_hosts":["a.ts","src/p.ts"],"namespaces":{"a.ts":["src/p.ts","src/q.ts"],"src/p.ts":["src/q.ts"]}}"#,
        "b3:5c922210077d99cbd882480a19493ce125e7d87d01592922819f89bb6d9b4535",
    );
    check(
        settings(
            1,
            &[("a.ts", "./P"), ("a.ts", "./p"), ("src/p.ts", "./q")],
            &["a.ts", "src/p.ts", "src/q.ts"],
            &[
                ("a.ts", "src/p.ts"),
                ("a.ts", "src/q.ts"),
                ("src/p.ts", "src/q.ts"),
            ],
        ),
        r#"{"schema":"veryn.resolver/0","hop_limit":1,"configured":{"a.ts":["./P","./p"],"src/p.ts":["./q"]},"commonjs_hosts":["a.ts","src/p.ts","src/q.ts"],"namespaces":{"a.ts":["src/p.ts","src/q.ts"],"src/p.ts":["src/q.ts"]}}"#,
        "b3:d4be96c4647603a39a7eb0b0241a12433e4bd999416f42abc8a53f6cf1685843",
    );
    check(
        settings(
            1,
            &[("a.ts", "./P"), ("a.ts", "./p"), ("src/p.ts", "./q")],
            &["a.ts", "src/p.ts"],
            &[
                ("a.ts", "src/p.ts"),
                ("a.ts", "src/q.ts"),
                ("src/p.ts", "src/q.ts"),
                ("src/q.ts", "src/p.ts"),
            ],
        ),
        r#"{"schema":"veryn.resolver/0","hop_limit":1,"configured":{"a.ts":["./P","./p"],"src/p.ts":["./q"]},"commonjs_hosts":["a.ts","src/p.ts"],"namespaces":{"a.ts":["src/p.ts","src/q.ts"],"src/p.ts":["src/q.ts"],"src/q.ts":["src/p.ts"]}}"#,
        "b3:6ee73f2f860527121e5463c2c46502857110e9cc938e649617d6b7519d4c4bd9",
    );
    check(
        settings(1, &[("a.ts", "bc"), ("b.ts", "a")], &[], &[]),
        r#"{"schema":"veryn.resolver/0","hop_limit":1,"configured":{"a.ts":["bc"],"b.ts":["a"]},"commonjs_hosts":[],"namespaces":{}}"#,
        "b3:c002807696fa74aea21ce2573cbd2d027e0d9432aa8b676c9a92044a2ffeddf5",
    );
    check(
        settings(1, &[("a.ts", "b"), ("b.ts", "ca")], &[], &[]),
        r#"{"schema":"veryn.resolver/0","hop_limit":1,"configured":{"a.ts":["b"],"b.ts":["ca"]},"commonjs_hosts":[],"namespaces":{}}"#,
        "b3:0a4ce403dafe7998fecce334a626c8b2cf9514e8c06d065d74ccfd5af1e6b268",
    );
    check(
        settings(
            2,
            &[
                ("a.ts", ""),
                ("a.ts", "\0\t\n\"\\"),
                ("a.ts", "é"),
                ("b.ts", "é"),
            ],
            &["b.ts", "β.ts"],
            &[("b.ts", "β.ts")],
        ),
        r#"{"schema":"veryn.resolver/0","hop_limit":2,"configured":{"a.ts":["","\u0000\t\n\"\\","é"],"b.ts":["é"]},"commonjs_hosts":["b.ts","β.ts"],"namespaces":{"b.ts":["β.ts"]}}"#,
        "b3:d3e1657d6a74a5c4a53ff32a64dfdf192b2c5dc208548da75168a316b2c462f0",
    );
    fn check(value: ResolutionSettings, bytes: &str, digest: &str) {
        assert_eq!(to_compact_string(&value), bytes);
        assert_eq!(value.digest().to_string(), digest);
    }
}

#[test]
fn identity_preserves_raw_order_and_exact_pairs() {
    let low = "\u{e000}.ts";
    let high = "\u{10000}.ts";
    let hosts = [high, low, "aA.ts", "a\".ts"];
    let edges = [
        (high, "é"),
        (low, "e\u{301}"),
        ("aA.ts", "x"),
        ("a\".ts", high),
        ("a\".ts", low),
        ("a\".ts", "é"),
        ("a\".ts", "e\u{301}"),
    ];
    let grants = [(low, high), (low, "aA.ts")];
    let original = settings(usize::MAX, &edges, &hosts, &grants);
    assert_eq!(original.inputs(&path("a.ts")).hop_limit, usize::MAX);
    let expected=r#"{"schema":"veryn.resolver/0","hop_limit":LIMIT,"configured":{"a\".ts":["é","é","LOW","HIGH"],"aA.ts":["x"],"LOW":["é"],"HIGH":["é"]},"commonjs_hosts":["a\".ts","aA.ts","LOW","HIGH"],"namespaces":{"LOW":["aA.ts","HIGH"]}}"#.replace("LIMIT",&usize::MAX.to_string()).replace("LOW",low).replace("HIGH",high);
    assert_eq!(to_compact_string(&original), expected);
    fn repeat<T: Copy>(v: &[T]) -> Vec<T> {
        v.iter().rev().chain(v).copied().collect()
    }
    let repeated = settings(
        usize::MAX,
        &repeat(&edges),
        &repeat(&hosts),
        &repeat(&grants),
    );
    assert_eq!(original, repeated);
    assert_eq!(original.digest(), repeated.digest());
    let reversed = settings(usize::MAX, &edges, &hosts, &[(high, low), grants[1]]);
    assert_ne!(original.digest(), reversed.digest());
    assert_ne!(settings(0, &[], &[], &[]).digest().to_string(), "none");
}

fn snapshot(src: &str) -> Snapshot {
    Snapshot::new(
        [
            ("a.ts", src),
            ("b.ts", src),
            ("p.ts", "export {f} from './q'"),
            ("q.ts", "export function f(){}"),
        ]
        .into_iter()
        .map(|(p, src)| (path(p), FileEntry::new(src, Language::TypeScript)))
        .collect(),
        Default::default(),
        Default::default(),
        PolicySource::new(path("policy.toml"), ""),
    )
}

fn worker() -> thread::Builder {
    thread::Builder::new().stack_size(WORKER_STACK_SIZE)
}

#[test]
fn forwarding_keeps_the_other_importers_edges() {
    let s = snapshot(
        "function outer(v){require('./p').f(); require(v)} function hidden(require,v){require(v)}",
    );
    let graph = ExportGraph::new(&s);
    let a = path("a.ts");
    let p = path("p.ts");
    let q = path("q.ts");
    thread::scope(|scope| {
        worker().spawn_scoped(scope,||{
 for (marker,expected) in [
 (None,Some(Ok(SemanticKey::new(q.clone(),"f",0).unwrap()))),
 (Some(("a.ts","./p")),None),
 (Some(("p.ts","./q")),Some(Err(ExportFailure::Path(Failure::Configuration)))),
 ]{
 let config=settings(1,marker.as_slice(),&["a.ts"],&[("a.ts","p.ts")]);
 let manual=ResolutionInputs{importer:&a,hop_limit:1,configured:&marker.into_iter().map(|(i,s)|(path(i),s.to_owned())).collect(),host:LoaderHost::StableCommonJs(&a),namespaces:&[(a.clone(),p.clone())].into_iter().collect()};
 let batch=graph.resolve_on_worker(config.inputs(&a),|_|Guard).unwrap();
 assert_eq!(batch,graph.resolve_on_worker(manual,|_|Guard).unwrap());
 let requests=&batch.members.batch.requests;
 assert_eq!(requests.len(),3);
 assert_eq!(requests[0].instruction.is_some(),expected.is_some());
 if expected.is_none(){assert!(matches!(&requests[0].discovery,Discovery::Path(r) if r.target==Err(Failure::Configuration)));}
 assert_eq!(requests[1].discovery,Discovery::Dynamic);
 assert_eq!(requests[2].discovery,Discovery::Withheld);
 assert_eq!(batch.dynamic.len(),1);
 assert_eq!(batch.dynamic[0].argument,ArgumentShape::Identifier);
 let member=&batch.members.members[0];
 assert_eq!(member.lookup.as_ref().map(|r|r.target.clone()),expected);
 assert_eq!(member.matched.as_ref().map(|m|m.target.clone()),expected.and_then(Result::ok));
 }
 }).unwrap().join().unwrap()
    });
}

#[test]
fn shared_settings_select_exact_hosts_and_first_modules() {
    let s = snapshot("require('./p').f();require(v)");
    let unrelated = snapshot("require('other')");
    let graph = ExportGraph::new(&s);
    let other = ExportGraph::new(&unrelated);
    let a = path("a.ts");
    let b = path("b.ts");
    let missing = path("missing.ts");
    for module in ["p.ts", "q.ts"] {
        let grants = [("a.ts", module), ("b.ts", module)];
        let config = settings(1, &[], &["b.ts"], &grants);
        let digest = config.digest();
        let unused = settings(1, &[("other.ts", "./unused")], &["b.ts"], &grants);
        assert_ne!(digest, unused.digest());
        let namespaces: Namespaces = [(a.clone(), path(module)), (b.clone(), path(module))]
            .into_iter()
            .collect();
        let edges = ConfiguredEdges::default();
        let run = |importer| {
            let host = if importer == &b {
                LoaderHost::StableCommonJs(&b)
            } else {
                LoaderHost::Unproven
            };
            let input = config.inputs(importer);
            assert_eq!(input.importer, importer);
            assert_eq!(input.host, host);
            assert_eq!(input.namespaces, &namespaces);
            assert_eq!(input.configured, &edges);
            let manual = ResolutionInputs {
                importer,
                hop_limit: 1,
                configured: &edges,
                host,
                namespaces: &namespaces,
            };
            let result = graph.resolve_on_worker(input, |_| Guard);
            assert_eq!(result, graph.resolve_on_worker(manual, |_| Guard));
            assert_eq!(
                result,
                graph.resolve_on_worker(unused.inputs(importer), |_| Guard)
            );
            if importer == &missing {
                assert!(result.is_err());
            } else {
                let batch = result.as_ref().unwrap();
                assert_eq!(batch.dynamic.len(), usize::from(importer == &b));
                assert_eq!(
                    batch.members.batch.requests[0].instruction.is_some(),
                    importer == &b
                );
                assert_eq!(
                    batch.members.members[0].lookup.is_some(),
                    importer == &b && module == "p.ts"
                );
            }
            result
        };
        thread::scope(|scope| {
            let first = worker()
                .spawn_scoped(scope, || [&a, &b, &missing].map(run))
                .unwrap();
            let second = worker()
                .spawn_scoped(scope, || [&missing, &b, &a].map(run))
                .unwrap();
            let mut reverse = second.join().unwrap();
            reverse.reverse();
            assert_eq!(first.join().unwrap(), reverse);
            worker()
                .spawn_scoped(scope, || {
                    other.resolve_on_worker(config.inputs(&b), |_| Guard)
                })
                .unwrap()
                .join()
                .unwrap()
                .unwrap();
        });
        assert_eq!(config.digest(), digest);
    }
}
