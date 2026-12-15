use veryn_core::{
    evidence::UnknownCause::{self, DepthCap, UnsupportedConstruct},
    id::RepoPath,
    ir::{FunctionCoverage, Instr, Operand, Terminator, UnsupportedReason},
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
        Grammar::Php | Grammar::Kotlin | Grammar::Dart | Grammar::Lua | Grammar::Swift => 4,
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
        Grammar::Kotlin => format!("fun {name}(x: Any): Any {{ {body}return {x} }}\n"),
        Grammar::Scala => format!("def {name}(x:Int): Int = {{ {body}return {x} }}\n"),
        Grammar::C | Grammar::Cpp | Grammar::Dart => {
            format!("int {name}(int x) {{ {body}return {x}; }}\n")
        }
        Grammar::Swift => format!("func {name}(_ x: Int) -> Int {{ {body}return {x} }}\n"),
        Grammar::Elixir => format!("def {name}(x) do\n{body}{x}\nend\n"),
        Grammar::Bash => format!("function {name} {{ {body}echo $(({x})); }}\n"),
        Grammar::Lua => format!("function {name}(x) {body}return {x} end\n"),
        Grammar::Rust => format!("fn {name}(x: i64) -> i64 {{ {body}return {x}; }}\n"),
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

fn state(l: &Lowered, id: usize) -> Result<FunctionCoverage, UnknownCause> {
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
        ([coverage], []) => Ok(*coverage),
        ([], [cause]) => Err(*cause),
        _ => panic!("unexpected owner {id}: {bodies:?} {gaps:?}"),
    }
}

/// The state of an owner whose expression stays under the cap.
fn shallow(g: Grammar, edges: usize) -> Result<FunctionCoverage, UnknownCause> {
    match g {
        Grammar::Go
        | Grammar::Java
        | Grammar::Csharp
        | Grammar::Php
        | Grammar::Kotlin
        | Grammar::Rust => Err(UnsupportedConstruct),
        // A Ruby method commits, and its live end returns a fresh unknown
        // value, so its coverage is Partial. The deep fixture nests receiverless
        // `f(...)` calls, which stay unsupported.
        Grammar::Ruby if edges == 0 => Ok(FunctionCoverage::Partial),
        Grammar::Ruby => Err(UnsupportedConstruct),
        _ => Ok(FunctionCoverage::Complete),
    }
}

/// The owner's only body returns a fresh unknown value on its one live end.
fn assert_unknown_return(l: &Lowered, id: usize) {
    let bodies: Vec<_> = l.bodies.iter().filter(|b| b.owner == Some(id)).collect();
    let [body] = bodies[..] else {
        panic!("owner {id}: {} bodies", bodies.len())
    };
    let ends: Vec<_> = body
        .ir
        .blocks()
        .iter()
        .filter(|b| matches!(b.terminator(), Terminator::Return(_)))
        .collect();
    let [end] = ends[..] else {
        panic!("{:?}", body.ir)
    };
    let Terminator::Return(Some(Operand::Local(v))) = end.terminator() else {
        panic!("{:?}", body.ir)
    };
    let Some(Instr::Unsupported {
        dst: Some(dst),
        reason: UnsupportedReason::Expression,
        operands,
    }) = end.instrs().last()
    else {
        panic!("{:?}", body.ir)
    };
    assert_eq!(dst, v);
    assert!(operands.is_empty());
}

/// Mapped operations in the closure fixture. Go and C# reject the whole unit;
/// a Java lambda rejects only its owner, so the rest of the unit is mapped.
fn closure_operations(g: Grammar, outer: usize, inner: usize) -> usize {
    match (g, outer, inner) {
        (Grammar::Java, 65, 0) | (Grammar::Java, 0, 65) => 232,
        (Grammar::Java, 65, 64) => 415,
        (Grammar::Java, _, _) => panic!("unmeasured Java closure {outer} {inner}"),
        _ => 0,
    }
}

fn wave2(g: Grammar) -> bool {
    matches!(
        g,
        Grammar::Elixir
            | Grammar::Swift
            | Grammar::Bash
            | Grammar::Scala
            | Grammar::C
            | Grammar::Cpp
            | Grammar::Lua
            | Grammar::Dart
    )
}
// Mapping may expose syntax to the depth check even when no body lowers.
// Bash and Elixir definitions and nested Dart definitions reject the entire mapping.
fn assert_wave2(g: Grammar, l: &Lowered, edges: &[usize], nested: bool) {
    let ops = &l.inventory.mapped.operations;
    assert!(l.bodies.is_empty());
    assert_eq!(l.inventory.mapped.index.definitions.len(), edges.len());
    let rejected = matches!(g, Grammar::Bash | Grammar::Elixir) || (nested && g == Grammar::Dart);
    assert_eq!(ops.is_empty(), rejected, "{g:?}");
    let mut expected = vec![(None, UnsupportedConstruct)];
    for (id, &n) in edges.iter().enumerate() {
        if !rejected && n != 0 {
            assert_eq!(
                (0..ops.len())
                    .filter(|&i| ops[i].owner == Some(id))
                    .map(|i| depth::edges(ops, i))
                    .max(),
                Some(n),
                "{g:?} {id}"
            );
        }
        expected.push((
            Some(id),
            if !rejected && n > 64 {
                DepthCap
            } else {
                UnsupportedConstruct
            },
        ));
    }
    assert_eq!(
        l.gaps
            .iter()
            .map(|gap| (gap.owner, gap.cause))
            .collect::<Vec<_>>(),
        expected,
        "{g:?}"
    );
}
/// Rust depth is unreachable under the eight-row table: function_item takes the root fallback.
/// Pins the measured fail-closed values: no operations at all, the root and
/// every definition owner gap as UnsupportedConstruct, and no DepthCap.
fn assert_rust_unreachable(l: &Lowered, owners: usize) {
    assert!(l.inventory.mapped.operations.is_empty());
    assert!(l.bodies.is_empty());
    assert_eq!(l.inventory.mapped.index.definitions.len(), owners);
    let gaps: Vec<_> = l.gaps.iter().map(|gap| (gap.owner, gap.cause)).collect();
    let expected: Vec<_> = std::iter::once(None)
        .chain((0..owners).map(Some))
        .map(|owner| (owner, UnsupportedConstruct))
        .collect();
    assert_eq!(gaps, expected);
    assert!(l.gaps.iter().all(|gap| gap.cause != DepthCap));
}

#[test]
fn shared_depth_boundary_per_grammar() {
    for g in active() {
        for edges in [64, 65] {
            let l = run(g, function(g, "run", edges, ""));
            if wave2(g) {
                assert_wave2(g, &l, &[edges], false);
                continue;
            }
            if g == Grammar::Rust {
                assert_rust_unreachable(&l, 1);
                assert_eq!(state(&l, 0), Err(UnsupportedConstruct), "{edges}");
                continue;
            }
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
                    shallow(g, edges)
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
        if wave2(g) {
            assert_wave2(g, &alone, &[0], false);
            assert_wave2(g, &both, &[65, 0], false);
            continue;
        }
        if g == Grammar::Rust {
            assert_rust_unreachable(&alone, 1);
            assert_rust_unreachable(&both, 2);
            assert_eq!(state(&both, 0), Err(UnsupportedConstruct));
            assert_eq!(state(&both, 1), Err(UnsupportedConstruct));
            assert_eq!(state(&alone, 0), Err(UnsupportedConstruct));
            continue;
        }
        assert_eq!(state(&both, 0), Err(DepthCap), "{g:?}");
        assert_eq!(state(&alone, 0), shallow(g, 0), "{g:?}");
        assert_eq!(state(&both, 1), state(&alone, 0), "{g:?}");
        if g == Grammar::Ruby {
            assert_unknown_return(&alone, 0);
            assert_unknown_return(&both, 1);
        }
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
    // Class admission commits the Java module while the method and
    // the lambda remain gapped.
    if g == Grammar::Java {
        assert_eq!(l.bodies.len(), 1);
        let module = &l.bodies[0];
        assert_eq!(module.owner, None);
        assert_eq!(module.ir.blocks().len(), 1);
        let block = &module.ir.blocks()[0];
        assert!(block.instrs().is_empty());
        assert!(matches!(block.terminator(), Terminator::Return(None)));
    } else {
        assert!(l.bodies.is_empty());
    }
    let mapped = &l.inventory.mapped;
    assert_eq!(
        mapped.operations.len(),
        closure_operations(g, outer, inner),
        "{g:?} {outer} {inner}"
    );
    let gaps: Vec<_> = l.gaps.iter().map(|gap| (gap.owner, gap.cause)).collect();
    // Pinned precision defect, not intended semantics: the node-local Java
    // lambda is not yet an owner boundary for depth, so its edges are charged
    // to the enclosing method. Unknown either way.
    if g == Grammar::Java {
        assert_eq!(gaps, [(Some(0), DepthCap), (Some(1), UnsupportedConstruct)]);
        // Only the Java module body commits; every definition owner still gaps.
        assert_eq!(l.bodies.len(), 1);
        assert_eq!(l.bodies[0].owner, None);
        assert_eq!(l.sites, [None]);
        assert!(l.bodies[0].ir.blocks().iter().all(|b| {
            b.instrs().iter().all(|i| !matches!(i, Instr::Call { .. }))
                && matches!(b.terminator(), Terminator::Return(None))
        }));
        let owners = mapped.index.definitions.len();
        for id in 0..owners {
            assert!(
                l.gaps.iter().any(|gap| gap.owner == Some(id)),
                "Java owner {id} at {outer} {inner}"
            );
        }
        assert_eq!(owners, 2, "Java {outer} {inner}");
    } else {
        assert_eq!(
            gaps,
            [
                (None, UnsupportedConstruct),
                (Some(0), UnsupportedConstruct),
                (Some(1), UnsupportedConstruct)
            ]
        );
    }
    let owners: Vec<_> = mapped
        .index
        .calls
        .iter()
        .filter(|c| c.name.as_deref() == Some("publish"))
        .map(|c| c.key.function())
        .collect();
    assert_eq!(owners, [&mapped.index.definitions[1].key]);
    // No publish call commits a site: every owner gaps.
    for (i, call) in mapped.index.calls.iter().enumerate() {
        if call.name.as_deref() == Some("publish") {
            assert_eq!(l.sites[i], None, "{g:?}");
        }
    }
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
            if wave2(g) {
                assert_wave2(g, &l, &[outer, inner], true);
                continue;
            }
            if g == Grammar::Rust {
                assert_rust_unreachable(&l, 2);
                for id in 0..2 {
                    assert_eq!(state(&l, id), Err(UnsupportedConstruct), "{outer} {inner}");
                }
                continue;
            }
            for (id, edges) in [outer, inner].into_iter().enumerate() {
                assert_eq!(
                    state(&l, id),
                    if edges == 65 {
                        Err(DepthCap)
                    } else {
                        shallow(g, edges)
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
        if wave2(g) {
            assert_wave2(g, &l, &[0], false);
            continue;
        }
        if g == Grammar::Rust {
            assert_rust_unreachable(&l, 1);
            assert!(
                l.inventory
                    .mapped
                    .operations
                    .iter()
                    .all(|op| op.owner != Some(0))
            );
            continue;
        }
        let ops = &l.inventory.mapped.operations;
        let root = ops.iter().position(|op| op.owner == Some(0)).unwrap();
        assert_eq!(depth::edges(ops, root), 0);
    }
}
