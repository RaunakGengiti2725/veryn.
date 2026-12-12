use super::{Failure, FileEntry, Language, PolicySource, Snapshot, path};
use veryn_core::id::{
    SemanticKey,
    SiteKind::{Call, Guard},
};
use veryn_lang::resolve::{
    ConfiguredEdges,
    graph::{ExportFailure, ExportGraph},
    require::{Discovery, LoaderHost},
    require_members::{MemberBatch, Namespaces},
};

fn snapshot(src: &str, files: &[(&str, &str)]) -> Snapshot {
    Snapshot::new(
        std::iter::once(("a.ts", src))
            .chain(files.iter().copied())
            .map(|(n, s)| (path(n), FileEntry::new(s, Language::TypeScript)))
            .collect(),
        Default::default(),
        Default::default(),
        PolicySource::new(path("policy.toml"), ""),
    )
}

fn run(s: &Snapshot, hops: usize, edges: &ConfiguredEdges, ns: &Namespaces) -> MemberBatch {
    let a = path("a.ts");
    let g = ExportGraph::new(s);
    let host = LoaderHost::StableCommonJs(&a);
    let mut total = std::cell::Cell::new(0usize);
    let count = &mut total;
    let b = g
        .resolve_require_members(&a, hops, edges, host, ns, move |_| {
            let i = count.get();
            count.set(i + 1);
            if i.is_multiple_of(2) { Guard } else { Call }
        })
        .unwrap();
    assert_eq!(
        total.get(),
        b.batch
            .calls
            .rows
            .iter()
            .filter(|r| !r.classified.construction)
            .count()
    );
    let c = std::cell::Cell::new(0usize);
    assert_eq!(
        b.batch,
        g.resolve_require_calls(&a, hops, edges, host, move |_| {
            let i = c.get();
            c.set(i + 1);
            if i.is_multiple_of(2) { Guard } else { Call }
        })
        .unwrap()
    );
    b
}

fn namespace(a: &str, p: &str) -> Namespaces {
    [(path(a), path(p))].into_iter().collect()
}

const P: &str = "export function f(){}";
#[test]
fn namespace_must_cover_importer_and_first_winner() {
    let s = snapshot(
        "function x(){require('./p').f()}",
        &[("p.ts", "export {f} from './leaf'"), ("leaf.ts", P)],
    );
    for ns in [
        Namespaces::default(),
        namespace("other.ts", "p.ts"),
        namespace("a.ts", "leaf.ts"),
    ] {
        let b = run(&s, 1, &Default::default(), &ns);
        assert!(b.batch.requests[0].instruction.is_some());
        assert!(b.members[0].lookup.is_none() && b.members[0].matched.is_none());
    }
    let b = run(&s, 1, &Default::default(), &namespace("a.ts", "p.ts"));
    assert_eq!(
        b.members[0].matched.as_ref().unwrap().target,
        SemanticKey::new(path("leaf.ts"), "f", 0).unwrap()
    );
}

#[test]
fn receiver_survives_argument_branch_and_never_uses_either_argument() {
    let s = snapshot(
        "function test(b){require('./p').f(b ? require('./q').f() : require('./q').f())}",
        &[("p.ts", P), ("q.ts", P)],
    );
    let ns = [(path("a.ts"), path("p.ts")), (path("a.ts"), path("q.ts"))]
        .into_iter()
        .collect();
    let b = run(&s, 0, &Default::default(), &ns);
    assert_eq!(b.members.len(), 3);
    for (j, row) in b.members.iter().enumerate() {
        assert_eq!(row.loader, b.batch.requests[j].site);
        let matched = row.matched.as_ref().unwrap();
        assert_eq!(
            matched.target,
            SemanticKey::new(path(if j == 0 { "p.ts" } else { "q.ts" }), "f", 0).unwrap()
        );
        if j == 0 {
            assert_ne!(
                matched.instruction.block,
                b.batch.requests[0].instruction.unwrap().block
            );
        }
    }
}

#[test]
fn explicit_default_escaped_wrappers_and_composed_calls() {
    let s = snapshot(
        "\u{feff}function f(){((require('.\\x2fp') as any).\\u0066)()();require('./p').default();require('./p');return;require('./p').f();}",
        &[(
            "p.ts",
            "export function f(){} export default function g(){}",
        )],
    );
    let b = run(&s, 0, &Default::default(), &namespace("a.ts", "p.ts"));
    assert_eq!(b.members.len(), 3);
    assert_eq!(b.batch.requests.len(), 4);
    assert_eq!(b.members[0].site, b.batch.calls.rows[1].classified.site);
    for (j, key) in ["f", "g", "f"].into_iter().enumerate() {
        let m = &b.members[j];
        assert_eq!(
            m.lookup.as_ref().unwrap().target,
            Ok(SemanticKey::new(path("p.ts"), key, 0).unwrap())
        );
        assert_eq!(m.matched.is_some(), j != 2);
    }
}

#[test]
fn nested_argument_failure_preserves_loader_and_outer_discovery() {
    let s = snapshot(r"function t(){require('./p').f('\uD800')}", &[("p.ts", P)]);
    let b = run(&s, 0, &Default::default(), &namespace("a.ts", "p.ts"));
    assert!(b.batch.requests[0].instruction.is_some());
    assert!(b.members[0].lookup.as_ref().unwrap().target.is_ok());
    assert!(b.members[0].matched.is_none());
}

#[test]
fn unsupported_selection_preserves_requests_without_authorizing_a_method() {
    for src in [
        "(0,require('./p')).f()",
        "require('./p')?.f()",
        "require('./p').f?.()",
        "new (require('./p').f)()",
        "require('./p')['f']()",
        "require('./p')[k]()",
        "require('./p').f(...xs)",
        "(0,require('./p').f)()",
        "require('./p').x.f()",
        "const x=require('./p');x.f()",
        "const {f}=require('./p');f()",
    ] {
        let s = snapshot(src, &[("p.ts", P)]);
        let b = run(&s, 0, &Default::default(), &namespace("a.ts", "p.ts"));
        assert_eq!(b.batch.requests.len(), 1, "{src}");
        assert!(b.members.is_empty(), "{src}");
    }
}

#[test]
fn untrusted_loader_and_nonliteral_never_consult_exports() {
    let ns = namespace("a.ts", "p.ts");
    for src in [
        "function f(require){require('./p').f()}",
        "require(x).f()",
        "require(...xs).f()",
        r"require('\uD800').f()",
        "require('./p',1).f()",
        "require('./missing').f()",
    ] {
        let s = snapshot(src, &[("p.ts", P)]);
        let b = run(&s, 0, &Default::default(), &ns);
        assert_eq!(b.batch.requests.len(), 1);
        assert_eq!(b.members.len(), 1);
        assert!(b.members[0].lookup.is_none() && b.members[0].matched.is_none());
    }
    let s = snapshot("require('./p').f()", &[("p.ts", P)]);
    let a = path("a.ts");
    let other = path("other.ts");
    for host in [LoaderHost::default(), LoaderHost::StableCommonJs(&other)] {
        let b = ExportGraph::new(&s)
            .resolve_require_members(&a, 0, &Default::default(), host, &ns, |_| Call)
            .unwrap();
        assert_eq!(b.batch.requests[0].discovery, Discovery::Withheld);
        assert!(b.members[0].lookup.is_none() && b.members[0].matched.is_none());
    }
}

#[test]
fn direct_and_forwarded_configuration_and_graph_boundaries() {
    let ns = namespace("a.ts", "p.ts");
    let src = "require('./p').f()";
    for (p, q, hops, edge, expected) in [
        ("export {f} from './q'", P, 0, None, ExportFailure::HopLimit),
        (
            "export {f} from './q'",
            P,
            1,
            Some(("p.ts", "./q")),
            ExportFailure::Path(Failure::Configuration),
        ),
        (
            "export {f} from './q'",
            "export {f} from './p'",
            2,
            None,
            ExportFailure::Cycle,
        ),
        (
            "export {f} from './absent'",
            P,
            1,
            None,
            ExportFailure::Path(Failure::Missing),
        ),
        (
            "export function g(){}",
            P,
            1,
            None,
            ExportFailure::MissingExport,
        ),
        (
            "export function (",
            P,
            1,
            None,
            ExportFailure::Unindexable(veryn_core::evidence::UnknownCause::ParseError),
        ),
    ] {
        let s = snapshot(src, &[("p.ts", p), ("q.ts", q)]);
        let edges = edge
            .map(|(a, s)| (path(a), s.to_owned()))
            .into_iter()
            .collect();
        let b = run(&s, hops, &edges, &ns);
        let lookup = b.members[0].lookup.as_ref().unwrap();
        assert_eq!(lookup.target, Err(expected));
        assert_eq!(
            *lookup,
            ExportGraph::new(&s).resolve_with_configured(&path("a.ts"), "./p", "f", hops, &edges)
        );
        assert!(b.members[0].matched.is_none());
    }
    let s = snapshot(src, &[("p.ts", P)]);
    let edges = [(path("a.ts"), "./p".to_owned())].into_iter().collect();
    let b = run(&s, 1, &edges, &ns);
    assert!(
        matches!(&b.batch.requests[0].discovery, Discovery::Path(r) if r.target == Err(Failure::Configuration) && r.missing.is_empty())
    );
    assert!(b.members[0].lookup.is_none() && b.members[0].matched.is_none());
}

#[test]
fn equal_literals_in_different_owners_and_unreachable_sites_stay_distinct() {
    let s = snapshot(
        "function first(){require('./p').f(require('./p'));require('./p').f()}function other(){require('./p').f();return;require('./p').f()}",
        &[("p.ts", P)],
    );
    let b = run(&s, 0, &Default::default(), &namespace("a.ts", "p.ts"));
    assert_eq!(b.members.len(), 4);
    assert_eq!(b.batch.requests.len(), 5);
    for (member, index) in b.members.iter().zip([0, 2, 3, 4]) {
        assert_eq!(member.loader, b.batch.requests[index].site);
        assert_eq!(member.loader.function(), member.site.function());
        assert_eq!(member.matched.is_some(), index != 4);
        assert!(member.lookup.as_ref().unwrap().target.is_ok());
    }
    assert_ne!(b.members[0].site.function(), b.members[2].site.function());
}
