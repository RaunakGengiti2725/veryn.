use veryn_core::{
    evidence::UnknownCause::{self, DepthCap, UnsupportedConstruct},
    id::RepoPath,
    ir::FunctionCoverage,
};
use veryn_lang::{
    shared::{
        Kind, Operation, Role, adapter,
        lower::{Lowered, lower},
    },
    universal::{Grammar, Location, REGISTRY},
};

// Exercise the production measure without exposing a public lowering API.
#[path = "../src/shared/lower/depth.rs"]
mod depth;

fn active() -> Vec<Grammar> {
    let grammars: Vec<_> = REGISTRY
        .iter()
        .copied()
        .filter(|&g| adapter(g).is_some())
        .collect();
    assert!(!grammars.is_empty());
    grammars
}

fn expression(g: Grammar, edges: usize) -> String {
    if g == Grammar::Ruby {
        // Each call adds both a Call and an Arguments operation.
        return match edges {
            0 => "x".into(),
            64 | 65 => format!(
                "{}{}x{}",
                if edges == 65 { "y = " } else { "" },
                "f(".repeat(31),
                ")".repeat(31)
            ),
            _ => panic!("unexpected Ruby depth"),
        };
    }
    let base = match g {
        Grammar::Go => 5,
        Grammar::Php => 4,
        _ => 3,
    };
    let pairs = edges.saturating_sub(base);
    format!(
        "{}{}x{}",
        "(".repeat(pairs),
        if g == Grammar::Php { "$" } else { "" },
        ")".repeat(pairs)
    )
}

fn function(g: Grammar, name: &str, edges: usize, body: &str) -> String {
    let x = expression(g, edges);
    match g {
        Grammar::Python => {
            let indented = body
                .lines()
                .map(|s| format!("    {s}\n"))
                .collect::<String>();
            format!("def {name}(x):\n{indented}    return {x}\n")
        }
        Grammar::Javascript | Grammar::Typescript | Grammar::Tsx => {
            format!("function {name}(x) {{ {body}return {x}; }}\n")
        }
        Grammar::Go => format!("func {name}() {{ {body}return {x} }}\n"),
        Grammar::Csharp => format!("object {name}() {{ {body}return {x}; }}\n"),
        Grammar::Java => format!("Object {name}() {{ {body}return {x}; }}\n"),
        Grammar::Php => format!("function {name}() {{ {body}return {x}; }}\n"),
        Grammar::Ruby => format!("def {name}(x)\n{body} {x}\nend\n"),
        _ => panic!("no depth fixture for {g:?}"),
    }
}

fn run(g: Grammar, text: String) -> Lowered {
    let source = match g {
        Grammar::Go => format!("package p\n{text}"),
        Grammar::Java | Grammar::Csharp => format!("class C {{ {text} }}"),
        Grammar::Php => format!("<?php\n{text}"),
        _ => text,
    };
    let path = RepoPath::new(&format!("case.{}", g.extensions()[0])).unwrap();
    lower(g, &path, source.as_bytes()).unwrap()
}

fn state(l: &Lowered, id: usize) -> Result<(), UnknownCause> {
    let bodies: Vec<_> = l
        .bodies
        .iter()
        .filter(|b| b.owner == Some(id))
        .map(|b| b.ir.coverage())
        .collect();
    let gaps: Vec<_> = l
        .gaps
        .iter()
        .filter(|gap| gap.owner == Some(id))
        .map(|gap| gap.cause)
        .collect();
    match (&bodies[..], &gaps[..]) {
        ([FunctionCoverage::Complete], []) => Ok(()),
        ([], [cause]) => Err(*cause),
        _ => panic!("unexpected owner {id}: {bodies:?} {gaps:?}"),
    }
}

fn shallow(g: Grammar) -> Result<(), UnknownCause> {
    match g {
        Grammar::Go | Grammar::Java | Grammar::Csharp | Grammar::Php | Grammar::Ruby => {
            Err(UnsupportedConstruct)
        }
        _ => Ok(()),
    }
}

#[test]
fn shared_depth_boundary_per_grammar() {
    for g in active() {
        for edges in [64, 65] {
            let l = run(g, function(g, "run", edges, ""));
            let ops = &l.inventory.mapped.operations;
            let group: Vec<_> = (0..ops.len())
                .filter(|&i| ops[i].owner == Some(0))
                .collect();
            assert_eq!(
                group.iter().map(|&i| depth::edges(ops, i)).max(),
                Some(edges),
                "{g:?}"
            );
            assert_eq!(
                depth::check(ops, &group, Some(0)),
                if edges == 65 { Err(DepthCap) } else { Ok(()) }
            );
            assert_eq!(
                state(&l, 0),
                if edges == 65 {
                    Err(DepthCap)
                } else {
                    shallow(g)
                },
                "{g:?}"
            );
        }
    }
}

#[test]
fn shared_depth_sibling_stays_complete() {
    for g in active() {
        let sibling = function(g, "sibling", 0, "");
        let alone = run(g, sibling.clone());
        let both = run(g, function(g, "deep", 65, "") + &sibling);
        assert_eq!(state(&both, 0), Err(DepthCap), "{g:?}");
        assert_eq!(state(&alone, 0), shallow(g), "{g:?}");
        assert_eq!(state(&both, 1), state(&alone, 0), "{g:?}");
    }
}

fn unadmitted(g: Grammar, outer: usize, inner: usize) {
    let x = expression(g, inner);
    let closure = match g {
        Grammar::Go => format!("f := func() {{ publish(x); return {x} }}; "),
        Grammar::Java => format!("F f = () -> {{ publish(x); return {x}; }}; "),
        Grammar::Csharp => format!("F f = () => {{ publish(x); return {x}; }}; "),
        _ => unreachable!(),
    };
    let l = run(g, function(g, "outer", outer, &closure));
    assert!(l.bodies.is_empty());
    let mapped = &l.inventory.mapped;
    assert!(mapped.operations.is_empty());
    let gaps: Vec<_> = l.gaps.iter().map(|gap| (gap.owner, gap.cause)).collect();
    assert_eq!(
        gaps,
        [None, Some(0), Some(1)].map(|id| (id, UnsupportedConstruct))
    );
    let owners: Vec<_> = mapped
        .index
        .calls
        .iter()
        .filter(|c| c.name.as_deref() == Some("publish"))
        .map(|c| c.key.function())
        .collect();
    assert_eq!(owners, [&mapped.index.definitions[1].key]);
    assert_eq!(owners[0].qualified_symbol(), "outer::<anon>");
}

#[test]
fn shared_depth_resets_at_nested_function() {
    for g in active() {
        for (outer, inner) in [(65, 0), (65, 64), (0, 65)] {
            if matches!(g, Grammar::Go | Grammar::Java | Grammar::Csharp) {
                // Closures are indexed but not mapped. Neither owner may pass.
                unadmitted(g, outer, inner);
                continue;
            }
            let child = function(g, "child", inner, "");
            let l = run(g, function(g, "outer", outer, &child));
            for (id, edges) in [outer, inner].into_iter().enumerate() {
                assert_eq!(
                    state(&l, id),
                    if edges == 65 {
                        Err(DepthCap)
                    } else {
                        shallow(g)
                    },
                    "{g:?} owner {id} at {edges}"
                );
            }
        }
    }
}

#[test]
fn shared_depth_cap_is_64_edges() {
    assert_eq!(depth::DEPTH_CAP_EDGES, 64);
    for g in active() {
        let l = run(g, function(g, "run", 0, ""));
        let ops = &l.inventory.mapped.operations;
        let root = ops.iter().position(|op| op.owner == Some(0)).unwrap();
        assert_eq!(depth::edges(ops, root), 0);
    }
}
