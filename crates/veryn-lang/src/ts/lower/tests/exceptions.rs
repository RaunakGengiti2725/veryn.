use super::*;

#[test]
fn protected_growth() {
    for n in [8, 9, 64] {
        let out = lower(&format!(
            "function f(){{try{{{}}}catch{{}}}}",
            "g();".repeat(n)
        ));
        let f = &out.module.functions()[0];
        let Terminator::Region { marks, unwind, .. } = f.blocks()[0].terminator() else {
            panic!("{}", out.module.to_text())
        };
        assert_eq!(*marks, (0..n as u32).collect::<Vec<_>>());
        let edges: Vec<_> = f
            .blocks()
            .iter()
            .flat_map(|b| b.terminator().successors())
            .collect();
        assert_eq!(edges.iter().filter(|b| *b == unwind).count(), 1);
        assert_eq!(
            (
                f.blocks().len(),
                edges.len(),
                instructions(f)
                    .filter(|i| matches!(i, Instr::Call { .. }))
                    .count()
            ),
            (4, 4, n)
        );
    }
}

fn sample(body: &str) -> Lowered {
    let source = format!("async function f(x,y,z){{{body}}}");
    let out = lower(&source);
    assert_eq!(out, lower(&source));
    out
}

#[test]
fn protected_locations_order_and_metadata() {
    let source = "async function f(x,y,z){start();try{x=await use(new Box(x),inner(y),'literal',[z],...z);x=load();await x}catch(e){recover(x)}done()}";
    let out = lower(source);
    let f = &out.module.functions()[0];
    let map = &out.locations[f.key()];
    let b = f.block(f.entry()).unwrap();
    let Terminator::Region { marks, unwind, .. } = b.terminator() else {
        panic!()
    };
    let mut sites = BTreeSet::new();
    let mut names = vec![];
    for &index in marks {
        let at = InstrRef {
            block: f.entry(),
            index,
        };
        let loc = map.points[&Point::Instr(at)];
        let text = &source[loc.start as usize..loc.end as usize];
        let instr = &b.instrs()[index as usize];
        match instr {
            Instr::Call { site, .. } => {
                assert_eq!(map.sites[site], loc);
                assert!(sites.insert(site));
                names.push(site.callee_hint());
                if site.callee_hint() == "use" {
                    assert_eq!(map.spread[site], [4]);
                    assert_eq!(
                        map.literals[site][&2],
                        LiteralArg {
                            call: at,
                            kind: LiteralKind::String
                        }
                    );
                    let dense = map.literals[site][&3];
                    assert_eq!(dense.call, at);
                    assert!(
                        matches!(dense.kind,LiteralKind::DenseArray(a) if a.block==at.block && a.index<index)
                    );
                }
            }
            Instr::Await { .. } => {
                assert!(text.starts_with("await "));
                names.push("await");
            }
            // Spreading a non-iterable throws before the call (D261).
            Instr::Unsupported {
                reason: Reason::SpreadArgument,
                ..
            } => {
                assert_eq!(text, "...z");
                names.push("spread");
            }
            _ => panic!(),
        }
        assert_ne!(instr.dst(), Some(f.params()[0]));
    }
    assert_eq!(
        names,
        [
            "new Box", "inner", "spread", "use", "await", "load", "await"
        ]
    );
    for &index in &[marks[4], marks[5]] {
        assert!(
            matches!(&b.instrs()[index as usize+1],Instr::Assign{dst,src:Operand::Local(src)} if *dst==f.params()[0] && Some(*src)==b.instrs()[index as usize].dst())
        );
    }
    assert_eq!(map.sites.len(), 7);
    assert_eq!(
        instructions(f)
            .filter(|i| matches!(i, Instr::Call { .. }))
            .count(),
        7
    );
    assert!(
        matches!(f.block(*unwind).unwrap().instrs(),[Instr::Call{site,..}] if site.callee_hint()=="recover")
    );
    assert_eq!(
        f.blocks()
            .iter()
            .filter(|b| matches!(b.terminator(), Terminator::Region { .. }))
            .count(),
        1
    );
}

#[test]
fn protected_only_reachable_handlers_and_no_spurious_join() {
    for (body, blocks, calls) in [
        ("try{}catch{dead()}live()", 1, 1),
        ("try{return x}catch{dead()}dead()", 1, 0),
        ("try{throw x}catch(e){return e}dead()", 2, 0),
        ("try{return g()}catch{return y}dead()", 3, 1),
        ("try{g()}catch{throw y}live()", 3, 2),
    ] {
        let out = sample(body);
        let f = &out.module.functions()[0];
        assert_eq!(f.blocks().len(), blocks, "{body}");
        assert_eq!(
            instructions(f)
                .filter(|i| matches!(i, Instr::Call { .. }))
                .count(),
            calls
        );
        assert!(
            instructions(f)
                .all(|i| !matches!(i,Instr::Call{site,..} if site.callee_hint()=="dead"))
        );
        assert_eq!(f.coverage(), FunctionCoverage::Complete);
    }
    for body in ["try{}catch({x}){}", "try{}catch([x]){}", "try{}finally{}"] {
        let out = sample(body);
        assert!(matches!(
            out.module.functions()[0].blocks()[0].terminator(),
            Terminator::Unknown(Reason::ExceptionHandling)
        ));
    }
}

#[test]
fn protected_var_target_comes_from_the_failure_prefix() {
    for (body, stable) in [
        ("var run=()=>x;try{var run=g()}catch{run()}", true),
        ("var run=()=>x;try{g();var run=y}catch{run()}", true),
        ("var run=()=>x;try{g();var run=y;h()}catch{run()}", false),
        ("var run=()=>x;try{g();var run=y}catch{}run()", false),
        ("try{g();var run=()=>x}catch{const f=()=>run()}", false),
        ("try{var run=()=>x;const f=()=>run();g()}catch{}", true),
    ] {
        let out = sample(body);
        let found=out.module.functions().iter().flat_map(instructions).any(|i|matches!(i,Instr::Call{site,callee:Callee::Local(_),..} if site.callee_hint()=="run"));
        assert_eq!(found, stable, "{body} {}", out.module.to_text());
    }
}

#[test]
fn protected_direct_eval_stops_pending_regions_and_handlers() {
    let out = sample("try{if(x){g();eval('')}else{side()}}catch{recover()}done()");
    let f = &out.module.functions()[0];
    assert_eq!(out.locations[f.key()].sites.len(), 5);
    assert_eq!(
        instructions(f)
            .filter(|i| matches!(i, Instr::Call { .. }))
            .count(),
        2
    );
    assert!(f.blocks().iter().all(|b| matches!(
        b.terminator(),
        Terminator::Unknown(Reason::DynamicCode)
            | Terminator::Branch { .. }
            | Terminator::Region { .. }
    )));
}

fn closes(block: &Block) -> Vec<LocalId> {
    block
        .instrs()
        .iter()
        .filter_map(|i| match i {
            Instr::Unsupported {
                dst: None,
                reason: Reason::Iteration,
                operands,
            } => {
                let [Operand::Local(local)] = operands.as_slice() else {
                    panic!()
                };
                Some(*local)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn protected_cleanup_crosses_only_exited_iterators() {
    for (kind, second) in [("of", true), ("in", false)] {
        for explicit in [true, false] {
            let op = if explicit { "throw z" } else { "g();h()" };
            let out = sample(&format!(
                "try{{for(x of x)for(y {kind} y){{{op}}}}}catch(e){{recover({})}}",
                if explicit { "e" } else { "z" }
            ));
            let f = &out.module.functions()[0];
            let saved = |arg| {
                instructions(f)
                    .find_map(|i| match i {
                        Instr::Assign {
                            dst,
                            src: Operand::Local(src),
                        } if *src == f.params()[arg] => Some(*dst),
                        _ => None,
                    })
                    .unwrap()
            };
            let expected = if second {
                vec![saved(1), saved(0)]
            } else {
                vec![saved(0)]
            };
            // Every loop test and step inside the try is also a failure
            // point (D261). Key each region by its first marked instruction:
            // the loop (outer or inner, by the saved source it reads) and the
            // failure point (test or step). Each one unwinds to its own
            // cleanup, which closes exactly the iterators entered so far,
            // innermost first, and nothing else.
            let point = |b: &Block, mark: u32| match &b.instrs()[mark as usize] {
                Instr::Unsupported {
                    dst: Some(dst),
                    reason: Reason::Iteration,
                    operands,
                } => {
                    let [Operand::Local(src)] = operands.as_slice() else {
                        panic!("{}", out.module.to_text())
                    };
                    let level = if *src == saved(0) {
                        "outer"
                    } else if *src == saved(1) {
                        "inner"
                    } else {
                        panic!("{}", out.module.to_text())
                    };
                    // Only the test's result decides a branch.
                    let tests = f.blocks().iter().any(|b| {
                        matches!(b.terminator(), Terminator::Branch { cond: Operand::Local(c), .. } if c == dst)
                    });
                    let kind = if tests { "test" } else { "step" };
                    (level, kind)
                }
                _ => panic!("{}", out.module.to_text()),
            };
            let mut unwinds = std::collections::BTreeMap::new();
            for b in f.blocks() {
                if let Terminator::Region { marks, unwind, .. } = b.terminator() {
                    let key = point(b, marks[0]);
                    assert!(
                        unwinds.insert(key, *unwind).is_none(),
                        "{}",
                        out.module.to_text()
                    );
                }
            }
            let closed = unwinds
                .iter()
                .map(|(&key, &id)| {
                    let block = f.block(id).unwrap();
                    // A cleanup block holds only its closes.
                    assert_eq!(
                        block.instrs().len(),
                        closes(block).len(),
                        "{}",
                        out.module.to_text()
                    );
                    (key, closes(block))
                })
                .collect::<std::collections::BTreeMap<_, _>>();
            let outer = vec![saved(0)];
            assert_eq!(
                closed,
                std::collections::BTreeMap::from([
                    (("inner", "step"), expected.clone()),
                    (("inner", "test"), expected.clone()),
                    (("outer", "step"), outer.clone()),
                    (("outer", "test"), outer),
                ]),
                "{}",
                out.module.to_text()
            );
            // The explicit throw closes inline in its own block, after the
            // payload copy, so the cleanup blocks are exactly the four
            // unwind targets plus that block, and no other block closes.
            let thrown = f.block_ids().filter(|&id| {
                f.block(id).unwrap().instrs().iter().any(|i| {
                    matches!(i, Instr::Assign { src: Operand::Local(src), .. } if *src == f.params()[2])
                })
            });
            let cleanup = unwinds
                .values()
                .copied()
                .chain(thrown)
                .collect::<BTreeSet<_>>();
            assert_eq!(
                cleanup.len(),
                4 + usize::from(explicit),
                "{}",
                out.module.to_text()
            );
            assert!(
                f.block_ids()
                    .filter(|&id| !closes(f.block(id).unwrap()).is_empty())
                    .all(|id| cleanup.contains(&id)),
                "{}",
                out.module.to_text()
            );
            let cleanup = cleanup.into_iter().collect::<Vec<_>>();
            // Every cleanup reaches the same handler. An explicit throw
            // after a marked step leaves through the region's normal edge,
            // which goes straight to the handler.
            let target = |id: BlockId| match f.block(id).unwrap().terminator() {
                Terminator::Goto(target) => *target,
                Terminator::Region { normal, .. } => match f.block(*normal).unwrap().terminator() {
                    Terminator::Goto(target) => *target,
                    _ => panic!("{}", out.module.to_text()),
                },
                _ => panic!("{}", out.module.to_text()),
            };
            let targets = cleanup
                .iter()
                .map(|&id| target(id))
                .collect::<BTreeSet<_>>();
            assert_eq!(targets.len(), 1, "{}", out.module.to_text());
            let id = if explicit {
                cleanup.iter().find(|&&id| {
                    f.block(id).unwrap().instrs().iter().any(|i| {
                        matches!(i, Instr::Assign { src: Operand::Local(src), .. } if *src == f.params()[2])
                    })
                })
            } else {
                // The cleanup reached from the body's two calls.
                f.blocks().iter().find_map(|b| match b.terminator() {
                    Terminator::Region { marks, unwind, .. }
                        if marks
                            .iter()
                            .filter(|&&m| matches!(b.instrs()[m as usize], Instr::Call { .. }))
                            .count()
                            == 2 =>
                    {
                        cleanup.iter().find(|&&id| id == *unwind)
                    }
                    _ => None,
                })
            };
            let Some(id) = id else {
                panic!("{}", out.module.to_text())
            };
            let block = f.block(*id).unwrap();
            assert_eq!(closes(block), expected);
            let handler = f.block(target(*id)).unwrap();
            if explicit {
                // The loop test and step are implicit failure points, so
                // the catch binding stays opaque (D127) and reading it
                // fails closed instead of reading the explicit payload.
                assert!(matches!(
                    handler.terminator(),
                    Terminator::Unknown(Reason::ControlFlow)
                ));
                assert!(handler.instrs().is_empty());
                let Instr::Assign {
                    dst: payload,
                    src: Operand::Local(value),
                } = &block.instrs()[block.instrs().len() - expected.len() - 1]
                else {
                    panic!()
                };
                assert_eq!(*value, f.params()[2]);
                assert!(!instructions(f).any(|i| matches!(i, Instr::Assign { src: Operand::Local(src), .. } if src == payload)));
            } else {
                assert!(
                    matches!(handler.instrs().last(),Some(Instr::Call{site,..}) if site.callee_hint()=="recover")
                );
                assert!(f.blocks().iter().any(|b|matches!(b.terminator(),Terminator::Region{marks,unwind,..} if marks.len()==3 && unwind==id)));
            }
        }
    }
    for op in ["throw x", "g()"] {
        let out = sample(&format!(
            "outer:for(x of y){{try{{{op}}}catch{{continue outer}}}}"
        ));
        let f = &out.module.functions()[0];
        assert!(f.blocks().iter().all(|b| closes(b).is_empty()));
        let out = sample(&format!(
            "outer:for(x of y){{try{{{op}}}catch{{break outer}}}}"
        ));
        let f = &out.module.functions()[0];
        assert_eq!(f.blocks().iter().flat_map(closes).count(), 1);
    }
}

#[test]
fn protected_handler_uses_the_outer_target_and_keeps_closure_effects() {
    for branches in ["if(z)g();else h()", "if(z)h();else g()"] {
        let out = sample(&format!(
            "try{{try{{{branches}}}catch{{retry()}}}}catch{{recover()}}"
        ));
        let f = &out.module.functions()[0];
        let block = |name: &str| {
            f.block_ids()
                .find(|&id| {
                    f.block(id)
                        .unwrap()
                        .instrs()
                        .iter()
                        .any(|i| matches!(i,Instr::Call{site,..} if site.callee_hint()==name))
                })
                .unwrap()
        };
        for (from, to) in [("g", "retry"), ("h", "retry"), ("retry", "recover")] {
            assert!(
                matches!(f.block(block(from)).unwrap().terminator(),Terminator::Region{unwind,..} if *unwind==block(to))
            );
        }
        assert_eq!(
            instructions(f)
                .filter(|i| matches!(i, Instr::Call { .. }))
                .count(),
            4
        );
    }
    for body in [
        "try{g(()=>x);x=y}catch{save(x)}",
        "try{g(()=>x)}catch{x=y}save(x)",
        "while(z){try{x=y;g()}catch{use(()=>x)}}",
    ] {
        let out = sample(body);
        let f = &out.module.functions()[0];
        assert!(instructions(f).any(|i|matches!(i,Instr::Alloc{kind:AllocKind::Closure{captures,..},..} if captures==&[f.params()[0]])));
        assert!(
            f.blocks()
                .iter()
                .any(|b| matches!(b.terminator(), Terminator::Unknown(Reason::Expression)))
        );
    }
}

#[test]
fn protected_catch_callable_follows_the_executed_initializer() {
    for (body, expected) in [
        ("try{throw y}catch(k){k();var k=()=>x;}", None),
        ("try{throw y}catch(k){if(q){var k=()=>x;}k();}", None),
        ("try{throw y}catch(k){var k=()=>x;k();}", Some(0)),
        ("try{throw y}catch(k){while(q){k();var k=()=>x;}}", None),
        (
            "try{throw y}catch(k){var k=()=>x;for(var k of z){k();}}",
            None,
        ),
        (
            "try{throw y}catch(k){var k=()=>x;for(var k of z){}k();}",
            None,
        ),
        ("try{throw y}catch(k){var k=()=>x;k=y;k();}", None),
        (
            "try{throw y}catch(k){var k=()=>x;try{get();k=y;get()}catch{k()}}",
            None,
        ),
        ("var k=()=>x;try{throw y}catch(k){var k;k();}", None),
        ("var k=()=>x;try{throw y}catch(k){var k;}k();", Some(0)),
        (
            "var k=()=>x;try{throw y}catch(k){var k=()=>y;}k();",
            Some(0),
        ),
        (
            "var k=()=>x;try{throw y}catch(k){var k=()=>y;k();}",
            Some(1),
        ),
        ("try{get()}catch(k){var k=()=>x;k();}", Some(0)),
        (
            "try{get()}catch(k){var k=()=>x;for(var k of z){k();}}",
            None,
        ),
        (
            "try{get()}catch(k){var k=()=>x;for(var k in z){}k();}",
            None,
        ),
        (
            "try{get()}catch(k){var k=()=>x;for(var j in z){k();}}",
            Some(0),
        ),
        (
            "try{throw y}catch(k){var k=()=>x;while(q){k();var k=y;}}",
            None,
        ),
        ("try{throw y}catch(k){while(q){var k=()=>x;k();}}", Some(0)),
        (
            "try{throw y}catch(k){if(q){var k=()=>x;}else return;k();}",
            Some(0),
        ),
        (
            "try{throw y}catch(k){try{get();var k=()=>x;}catch{k()}}",
            None,
        ),
        (
            "try{throw y}catch(k){try{get();var k=()=>x;get();}catch{k()}}",
            None,
        ),
        (
            "try{throw y}catch(k){try{var k=()=>x;get();}catch{k()}}",
            Some(0),
        ),
        (
            "try{throw y}catch(k){var k=()=>x;for(var k in z){k();}}",
            None,
        ),
        (
            "try{throw y}catch(k){var k=()=>x;for(var k in z){}k();}",
            None,
        ),
        (
            "try{throw y}catch(k){var k=()=>x;try{var k=await get()}catch{k()}}",
            Some(0),
        ),
        (
            "try{throw y}catch(k){var k=()=>x;try{var k=await get();get()}catch{k()}}",
            None,
        ),
        (
            "try{throw y}catch(k){var k=()=>x;try{var k=get()}catch{k()}}",
            Some(0),
        ),
        (
            "try{throw y}catch(k){var k=()=>x;try{var k=get();g()}catch{k()}}",
            None,
        ),
        (
            "try{throw y}catch(k){var k=()=>x;try{k=get()}catch{k()}}",
            Some(0),
        ),
        (
            "try{throw y}catch(k){var k=()=>x;try{k=get();g()}catch{k()}}",
            None,
        ),
        (
            "try{throw y}catch(k){var k=()=>x;try{k=await get()}catch{k()}}",
            Some(0),
        ),
        (
            "try{get()}catch(k){var k=()=>x;try{k=get(k=y)}catch{k()}}",
            None,
        ),
        (
            "try{throw y}catch(k){var k=()=>x;try{k=await get();g()}catch{k()}}",
            None,
        ),
        ("try{throw y}catch(k){var k=()=>x;while(q){k();k=y;}}", None),
        (
            "try{get()}catch(k){var k=()=>x;for(var k of z){}k();}",
            None,
        ),
    ] {
        let out = lower(&format!("export async function f(x,y,z,p,q){{{body}}}"));
        let f = out
            .module
            .functions()
            .iter()
            .find(|f| f.key().qualified_symbol() == "f")
            .unwrap();
        let hits = instructions(f)
            .filter_map(|i| match i {
                Instr::Call { site, callee, .. } if site.callee_hint() == "k" => Some(callee),
                _ => None,
            })
            .collect::<Vec<_>>();
        match (expected, hits.as_slice()) {
            (None, [Callee::Dynamic(Operand::Local(_))]) => {}
            (Some(n), [Callee::Local(key)]) => {
                assert_eq!(key.qualified_symbol(), "f::k", "{body}");
                assert_eq!(key.disambiguator(), n, "{body}");
            }
            _ => panic!(
                "{body} expected {expected:?}, got {hits:?} {}",
                out.module.to_text()
            ),
        }
    }
}

#[test]
fn protected_catch_callable_capture_requires_a_stable_definition() {
    for (body, stable) in [
        ("try{throw y}catch(k){const f=()=>k();var k=()=>x;}", false),
        (
            "try{throw y}catch(k){if(z){var k=()=>x;}const f=()=>k();}",
            false,
        ),
        ("try{throw y}catch(k){var k=()=>x;const f=()=>k();}", true),
        ("try{get()}catch(k){var k=()=>x;const f=()=>k();}", true),
        (
            "try{get()}catch(k){var k=()=>x;for(var k of z){const f=()=>k();}}",
            false,
        ),
    ] {
        let out = sample(body);
        let nested = out
            .module
            .functions()
            .iter()
            .find(|f| f.key().qualified_symbol() == "f::f")
            .unwrap();
        let local=instructions(nested).any(|i|matches!(i,Instr::Call{callee:Callee::Local(key),..} if key.qualified_symbol()=="f::k" && key.disambiguator()==0));
        assert_eq!(local, stable, "{body} {}", out.module.to_text());
        if !stable {
            assert!(
                nested
                    .blocks()
                    .iter()
                    .any(|b| matches!(b.terminator(), Terminator::Unknown(_))),
                "{body}"
            );
        }
    }
    let captured = sample("try{throw y}catch(k){const f2=()=>k();var k=()=>x;}");
    for name in ["f", "f::f2"] {
        let func = captured
            .module
            .functions()
            .iter()
            .find(|f| f.key().qualified_symbol() == name)
            .unwrap();
        assert!(
            func.blocks()
                .iter()
                .any(|b| matches!(b.terminator(), Terminator::Unknown(Reason::Expression)))
        );
        assert!(
            !instructions(func)
                .any(|i| matches!(i,Instr::Call{site,..} if site.callee_hint()=="k"))
        );
    }
    assert!(captured.module.to_text().contains("captures (k$1)"));
    // Only implicit failures reach these handlers, so `k` holds an unknown
    // escaped payload (F5-CONSTRUCT-2) until a `var` initializer may have
    // run. The call is never resolved to the closure: it stays dynamic.
    for body in [
        "try{get()}catch(k){if(z){var k=()=>x;}k();}",
        "try{get()}catch(k){k();var k=()=>x;}",
        "try{get()}catch(k){if(z){var k=()=>x;}const f=()=>k();}",
    ] {
        let out = sample(body);
        let f = &out.module.functions()[0];
        assert!(
            instructions(f).any(|i| matches!(i, Instr::Unsupported { reason: Reason::ExceptionHandling, operands, .. } if operands.is_empty())),
            "{body}"
        );
        for func in out.module.functions() {
            assert!(
                !instructions(func).any(|i| matches!(i, Instr::Call { site, callee: Callee::Local(_), .. } if site.callee_hint() == "k")),
                "{body}\n{}",
                out.module.to_text()
            );
        }
    }
}

#[test]
fn protected_catch_closure_assignment_sets_only_the_direct_target() {
    for source in ["throw y", "get()"] {
        let out = sample(&format!(
            "try{{{source}}}catch(k){{k=()=>x;k();k.method();}}"
        ));
        let f = &out.module.functions()[0];
        let key = instructions(f)
            .find_map(|i| match i {
                Instr::Alloc {
                    kind: AllocKind::Closure { func, .. },
                    ..
                } => Some(func),
                _ => None,
            })
            .unwrap();
        assert!(instructions(f).any(|i|matches!(i,Instr::Call{callee:Callee::Local(id),site,..} if site.callee_hint()=="k" && id==key)));
        assert!(instructions(f).any(|i| matches!(
            i,
            Instr::Call {
                callee: Callee::Opaque {
                    reason: OpaqueReason::MethodOnValue,
                    ..
                },
                ..
            }
        )));
    }
}

/// The protected block and its region marks, for a try body lowered into the
/// entry block. Panics with the IR text when the shape differs.
fn entry_region(out: &Lowered) -> (&FunctionIr, &Block, Vec<u32>, BlockId) {
    let f = &out.module.functions()[0];
    let b = f.block(f.entry()).unwrap();
    let Terminator::Region { marks, unwind, .. } = b.terminator() else {
        panic!("{}", out.module.to_text())
    };
    (f, b, marks.clone(), *unwind)
}

#[test]
fn ts_try_marks_field_access() {
    // The probe body: a guard call, a field write that kills the fact, then
    // a read chain that throws when `s` is undefined.
    let out = sample("try{check(x);x.name=y;const t=z.flag.on}catch{sink(x)}");
    let (f, b, marks, unwind) = entry_region(&out);
    let kind = |i: &Instr| match i {
        Instr::Call { site, .. } => format!("call {}", site.callee_hint()),
        Instr::FieldWrite { field, .. } => format!("write {}", field.as_str()),
        Instr::FieldRead { field, .. } => format!("read {}", field.as_str()),
        other => panic!("unexpected mark {other:?}"),
    };
    let marked: Vec<_> = marks
        .iter()
        .map(|&m| kind(&b.instrs()[m as usize]))
        .collect();
    assert_eq!(marked, ["call check", "write name", "read flag", "read on"]);
    // Every fallible instruction in the block is marked; copies are not.
    for (index, instr) in b.instrs().iter().enumerate() {
        assert_eq!(
            marks.contains(&(index as u32)),
            instr.fallible(),
            "{}",
            out.module.to_text()
        );
    }
    // One region, so every mark has an edge to the one handler entry.
    assert_eq!(
        f.blocks()
            .iter()
            .filter(|b| matches!(b.terminator(), Terminator::Region { .. }))
            .count(),
        1
    );
    assert!(b.terminator().successors().contains(&unwind));
    assert!(
        matches!(f.block(unwind).unwrap().instrs(), [Instr::Call { site, .. }] if site.callee_hint() == "sink")
    );
}

#[test]
fn ts_try_marks_computed_read() {
    let out = sample("try{x.name=y;const t=z[y]}catch{sink(x)}");
    let (_, b, marks, _) = entry_region(&out);
    let computed = b
        .instrs()
        .iter()
        .position(|i| {
            matches!(
                i,
                Instr::Unsupported {
                    reason: Reason::ComputedRead,
                    ..
                }
            )
        })
        .unwrap_or_else(|| panic!("{}", out.module.to_text()));
    assert!(
        marks.contains(&(computed as u32)),
        "{}",
        out.module.to_text()
    );
    assert!(
        matches!(b.instrs()[marks[0] as usize], Instr::FieldWrite { .. }),
        "{}",
        out.module.to_text()
    );
}

#[test]
fn ts_try_marks_unresolved_global() {
    // Reading an undeclared global throws a ReferenceError.
    let out = sample("try{x.name=y;const t=notDeclaredAnywhere}catch{sink(x)}");
    let (_, b, marks, _) = entry_region(&out);
    let unresolved: Vec<_> = b
        .instrs()
        .iter()
        .enumerate()
        .filter(|(_, i)| matches!(i, Instr::Unsupported { .. }))
        .map(|(index, _)| index as u32)
        .collect();
    assert!(!unresolved.is_empty(), "{}", out.module.to_text());
    for index in unresolved {
        assert!(marks.contains(&index), "{}", out.module.to_text());
    }
}

#[test]
fn ts_field_access_outside_try_is_unmarked() {
    // Negative control: without a handler nothing is a failure point.
    let out = sample("check(x);x.name=y;const t=z.flag.on;sink(x)");
    let f = &out.module.functions()[0];
    assert!(f.blocks().iter().all(|b| !matches!(
        b.terminator(),
        Terminator::Region { .. } | Terminator::Completion { .. }
    )));
}

#[test]
fn ts_try_keeps_copies_and_allocations_unmarked() {
    // Only copies and allocations of plain operands: no failure point, no
    // handler entry (the catch is unreachable).
    let out = sample("try{const a=x;const o={};const l=[a]}catch{sink(x)}");
    let f = &out.module.functions()[0];
    assert!(
        f.blocks()
            .iter()
            .all(|b| !matches!(b.terminator(), Terminator::Region { .. })),
        "{}",
        out.module.to_text()
    );
    assert!(
        !instructions(f)
            .any(|i| matches!(i, Instr::Call { site, .. } if site.callee_hint() == "sink"))
    );
}
