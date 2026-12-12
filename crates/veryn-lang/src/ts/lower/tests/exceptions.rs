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
            _ => panic!(),
        }
        assert_ne!(instr.dst(), Some(f.params()[0]));
    }
    assert_eq!(names, ["new Box", "inner", "use", "await", "load", "await"]);
    for &index in &[marks[3], marks[4]] {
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
                reason: Reason::ControlFlow,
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
            let cleanup = f
                .block_ids()
                .filter(|&id| !closes(f.block(id).unwrap()).is_empty())
                .collect::<Vec<_>>();
            let [id] = cleanup.as_slice() else {
                panic!("{}", out.module.to_text())
            };
            let block = f.block(*id).unwrap();
            assert_eq!(closes(block), expected);
            let Terminator::Goto(catch) = block.terminator() else {
                panic!()
            };
            let handler = f.block(*catch).unwrap();
            assert!(
                matches!(handler.instrs().last(),Some(Instr::Call{site,..}) if site.callee_hint()=="recover")
            );
            if explicit {
                let Instr::Assign {
                    dst: payload,
                    src: Operand::Local(value),
                } = &block.instrs()[block.instrs().len() - expected.len() - 1]
                else {
                    panic!()
                };
                assert_eq!(*value, f.params()[2]);
                assert!(
                    matches!(handler.instrs()[0],Instr::Assign{src:Operand::Local(src),..} if src==*payload)
                );
            } else {
                assert!(f.blocks().iter().any(|b|matches!(b.terminator(),Terminator::Region{marks,unwind,..} if marks.len()==2 && unwind==id)));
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
    for body in [
        "try{get()}catch(k){if(z){var k=()=>x;}k();}",
        "try{get()}catch(k){k();var k=()=>x;}",
        "try{get()}catch(k){if(z){var k=()=>x;}const f=()=>k();}",
    ] {
        let out = sample(body);
        let f = &out.module.functions()[0];
        let reason = if body.contains("const f") {
            Reason::Expression
        } else {
            Reason::ControlFlow
        };
        assert!(
            f.blocks()
                .iter()
                .any(|b| matches!(b.terminator(),Terminator::Unknown(r) if *r==reason)),
            "{body}"
        );
        assert!(
            !instructions(f).any(|i| matches!(i,Instr::Call{site,..} if site.callee_hint()=="k"))
        );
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
