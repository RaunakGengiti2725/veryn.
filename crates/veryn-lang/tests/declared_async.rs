use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SiteKind},
};
use veryn_lang::{shared::lower::lower, ts, universal::Grammar};

#[test]
fn declared_async_values() {
    let path = RepoPath::new("sample.ts").unwrap();
    for (src, expected) in [
        ("function f() {}", Some(false)),
        ("async function f() {}", Some(true)),
        ("const f = function() {};", Some(false)),
        ("const f = async function() {};", Some(true)),
        ("const f = () => 1;", Some(false)),
        ("const f = async () => 1;", Some(true)),
        ("function* f() {}", None),
        ("async function* f() {}", None),
        ("class C { f() {} }", None),
        ("class C { async f() {} }", None),
        ("class C { get f() { return 1; } }", None),
        ("class C { set f(x) {} }", None),
        ("class C { constructor() {} }", None),
        ("const o = { f() {} };", None),
    ] {
        let unit = ts::lower::file(&path, src.as_bytes(), |_| SiteKind::Call).unwrap();
        assert_eq!(unit.symbols.functions.len(), 2, "{src}");
        assert_eq!(
            unit.declared_async.len(),
            usize::from(expected.is_some()),
            "{src}"
        );
        assert_eq!(
            unit.declared_async
                .get(&unit.symbols.functions[1].key)
                .copied(),
            expected,
            "{src}"
        );
    }

    let path = RepoPath::new("sample.py").unwrap();
    for (src, expected) in [
        ("def f():\n return 1\n", Some(false)),
        ("async def f():\n return 1\n", Some(true)),
        ("def f():\n yield 1\n", Some(false)),
        ("@wrap\ndef f():\n return 1\n", Some(false)),
        ("f = lambda x: x\n", None),
    ] {
        let unit = lower(Grammar::Python, &path, src.as_bytes()).unwrap();
        let mapped = &unit.inventory.mapped;
        assert_eq!(mapped.index.definitions.len(), 1, "{src}");
        // No Body means no summary, so these owners can never claim runs_to_completion.
        if src.contains("yield") || src.starts_with('@') {
            let (owners, gaps) = if src.starts_with('@') {
                (vec![], vec![(None, 2, 1), (Some(0), 2, 1)])
            } else {
                (vec![None], vec![(Some(0), 2, 2)])
            };
            assert_eq!(
                unit.bodies.iter().map(|b| b.owner).collect::<Vec<_>>(),
                owners,
                "{src}"
            );
            assert!(
                unit.bodies.iter().all(|b| b.declared_async.is_none()),
                "{src}"
            );
            assert_eq!(
                unit.gaps
                    .iter()
                    .map(|g| (g.owner, g.location.line, g.location.column))
                    .collect::<Vec<_>>(),
                gaps,
                "{src}"
            );
            assert!(
                unit.gaps
                    .iter()
                    .all(|g| g.cause == UnknownCause::UnsupportedConstruct),
                "{src}"
            );
            continue;
        }
        assert!(unit.gaps.is_empty(), "{src} {:?}", unit.gaps);
        assert_eq!(unit.bodies.len(), 2, "{src}");
        assert!(
            unit.bodies
                .iter()
                .any(|b| b.owner.is_none() && b.declared_async.is_none()),
            "{src} {unit:?}"
        );
        assert!(
            unit.bodies
                .iter()
                .any(|b| b.owner == Some(0) && b.declared_async == expected),
            "{src} {unit:?}"
        );
    }
    for grammar in [Grammar::Typescript, Grammar::Tsx, Grammar::Javascript] {
        let unit = lower(grammar, &path, b"function f() { return 1; }").unwrap();
        assert!(unit.bodies.iter().any(|b| b.owner == Some(0)));
        assert!(unit.bodies.iter().all(|b| b.declared_async.is_none()));
    }
}

#[test]
fn declarations_are_keyed_independently() {
    let path = RepoPath::new("nested.ts").unwrap();
    let unit = ts::lower::file(
        &path,
        b"async function f() { function g() {} } function* h() {} const a = async () => 1; class C { m() {} }",
        |_| SiteKind::Call,
    )
    .unwrap();
    assert_eq!(
        unit.symbols
            .functions
            .iter()
            .map(|f| unit.declared_async.get(&f.key).copied())
            .collect::<Vec<_>>(),
        [None, Some(true), Some(false), None, Some(true), None]
    );

    let path = RepoPath::new("nested.py").unwrap();
    let unit = lower(
        Grammar::Python,
        &path,
        b"async def f():\n def g():\n  return 1\n return 2\ndef h():\n return 3\n",
    )
    .unwrap();
    assert_eq!(
        unit.bodies
            .iter()
            .filter_map(|b| b.owner.map(|i| (i, b.declared_async)))
            .collect::<std::collections::BTreeMap<_, _>>(),
        [(0, Some(true)), (1, Some(false)), (2, Some(false))].into()
    );
    assert!(unit.gaps.is_empty(), "{:?}", unit.gaps);
    assert_eq!(unit.bodies.len(), 4);
    for body in &unit.bodies {
        assert_eq!(body.declared_async, body.owner.map(|i| i == 0));
    }
}
