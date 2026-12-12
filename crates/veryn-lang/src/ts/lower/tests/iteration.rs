use super::*;

fn closes(f: &FunctionIr, b: BlockId) -> Vec<LocalId> {
    f.block(b)
        .unwrap()
        .instrs()
        .iter()
        .filter_map(|i| {
            if let Instr::Unsupported {
                dst: None,
                reason: Reason::ControlFlow,
                operands,
            } = i
            {
                let [Operand::Local(source)] = operands.as_slice() else {
                    panic!()
                };
                Some(*source)
            } else {
                None
            }
        })
        .collect()
}

fn saved(f: &FunctionIr, b: BlockId) -> LocalId {
    let Instr::Assign { dst, .. } = f.block(b).unwrap().instrs().last().unwrap() else {
        panic!()
    };
    *dst
}

#[test]
fn iteration_branches_on_availability_before_binding() {
    for body in ["for(const i of x){}", "for(const i in x){}"] {
        let src = format!("import {{save}} from 'db'; function f(x,y,c){{{body}save(x)}}");
        let out = sample(&format!("{body}save(x)"));
        assert_eq!(out, lower(&src));
        let f = &out.module.functions()[0];
        assert_eq!(f.coverage(), FunctionCoverage::Partial);
        assert_eq!(f.blocks().len(), 4);
        all_reachable(f);
        let map = &out.locations[f.key()];
        let [call] = out.symbols.calls.as_slice() else {
            panic!()
        };
        assert_eq!(map.sites.len(), 1);
        let loc = map.sites[&call.site];
        assert_eq!(&src[loc.start as usize..loc.end as usize], "save(x)");
        let source = saved(f, f.entry());
        let input = f.params()[0];
        assert_ne!(source, input);
        assert!(
            matches!(f.block(f.entry()).unwrap().instrs(),[Instr::Assign{src:Operand::Local(x),..}] if *x==input)
        );
        let h = edges(f, f.entry())[0];
        let header = f.block(h).unwrap();
        let [
            Instr::Unsupported {
                dst: Some(available),
                reason: Reason::ControlFlow,
                operands,
            },
        ] = header.instrs()
        else {
            panic!()
        };
        assert_eq!(operands, &[Operand::Local(source)]);
        let Terminator::Branch { cond, then_, else_ } = header.terminator() else {
            panic!()
        };
        assert_eq!(cond, &Operand::Local(*available));
        assert_eq!(*else_, at(f, "save"));
        assert!(
            matches!(f.block(*else_).unwrap().instrs(),[Instr::Call{site,args,..}] if site==&call.site && args==&[Operand::Local(input)])
        );
        let [
            Instr::Unsupported {
                dst: Some(value),
                reason: Reason::Expression,
                operands,
            },
            Instr::Assign { dst, src },
        ] = f.block(*then_).unwrap().instrs()
        else {
            panic!()
        };
        assert_eq!(operands, &[Operand::Local(source)]);
        assert_ne!(available, value);
        assert_eq!(src, &Operand::Local(*value));
        assert_ne!(*dst, input);
        assert_eq!(edges(f, *then_), [h]);
        assert_eq!(f.unsupported().len(), 2);
    }
}

#[test]
fn source_is_saved_once_even_when_target_reuses_parameter() {
    for op in ["of", "in"] {
        for decl in ["var ", ""] {
            let out = sample(&format!("for({decl}x {op} x){{save(x)}}"));
            let f = &out.module.functions()[0];
            let x = f.params()[0];
            let source = saved(f, f.entry());
            assert!(
                matches!(f.block(f.entry()).unwrap().instrs(),[Instr::Assign{src:Operand::Local(id),..}] if *id==x)
            );
            assert_ne!(source, x);
            let b = at(f, "save");
            assert!(
                matches!(f.block(b).unwrap().instrs(),[Instr::Unsupported{operands,..},Instr::Assign{dst,..},Instr::Call{args,..}] if operands==&[Operand::Local(source)] && *dst==x && args==&[Operand::Local(x)])
            );
            assert_eq!(edges(f, b), edges(f, f.entry()));
        }
        for rhs in ["source()", "x"] {
            let out = sample(&format!("for(let i {op} {rhs}){{x=y;save(i)}}"));
            let f = &out.module.functions()[0];
            let source = saved(f, f.entry());
            assert_eq!(
                instructions(f)
                    .filter(|i| matches!(i,Instr::Call{site,..} if site.callee_hint()=="source"))
                    .count(),
                usize::from(rhs == "source()")
            );
            if rhs == "source()" {
                assert_eq!(at(f, "source"), f.entry());
            }
            assert_eq!(instructions(f).filter(|i|matches!(i,Instr::Unsupported{operands,..} if operands==&[Operand::Local(source)])).count(),2);
            assert!(instructions(f).any(|i|matches!(i,Instr::Assign{dst,src:Operand::Local(v)} if *dst==f.params()[0] && *v==f.params()[1])));
        }
    }
}

#[test]
fn lexical_rhs_is_uninitialized_and_captures_are_checked_on_repeats() {
    for decl in ["let", "const"] {
        for (rhs, reason) in [("x", Reason::ControlFlow), ("()=>x", Reason::Expression)] {
            let out = sample(&format!("for({decl} x of {rhs}){{}}save(x)"));
            let f = &out.module.functions()[0];
            assert_eq!(
                f.block(f.entry()).unwrap().terminator(),
                &Terminator::Unknown(reason)
            );
            let map = &out.locations[f.key()];
            assert_eq!(map.captures.len(), usize::from(rhs != "x"));
            assert_eq!(map.sites.len(), 1);
            assert!(!instructions(f).any(|i| matches!(i, Instr::Call { .. })));
        }
    }
    for (body, stop) in [
        ("for(let i of x){const g=()=>i;continue}", true),
        ("for(let i of x){const g=()=>i;break}", false),
        ("for(let i of x){const g=()=>y;}", false),
        ("while(c){for(var i in x){const g=()=>i;break}}", true),
        ("for(let i of ()=>x){break}", false),
    ] {
        let out = sample(body);
        let f = &out.module.functions()[0];
        assert_eq!(out.locations[f.key()].captures.len(), 1);
        assert_eq!(
            f.blocks()
                .iter()
                .any(|b| b.terminator() == &Terminator::Unknown(Reason::Expression)),
            stop,
            "{body}"
        );
    }
}

#[test]
fn iteration_writes_invalidate_enclosing_var_targets() {
    for op in ["of", "in"] {
        for (target, stable) in [
            ("var run", false),
            ("run", false),
            ("let run", true),
            ("var other", true),
        ] {
            let out = sample(&format!(
                "var run=()=>{{}};while(c){{run();for({target} {op} x){{break}}}}run()"
            ));
            let f = &out.module.functions()[0];
            let calls: Vec<_> = instructions(f)
                .filter_map(|i| match i {
                    Instr::Call { callee, site, .. } if site.callee_hint() == "run" => Some(callee),
                    _ => None,
                })
                .collect();
            assert_eq!(calls.len(), 2);
            for callee in calls {
                assert!(
                    matches!(callee,Callee::Local(_) if stable)
                        || matches!(callee,Callee::Dynamic(_) if !stable),
                    "{target} {op}"
                );
            }
        }
        let out = sample(&format!(
            "var run=()=>{{}};for(var run {op} x){{run()}}run()"
        ));
        assert_eq!(
            instructions(&out.module.functions()[0])
                .filter(|i| matches!(
                    i,
                    Instr::Call {
                        callee: Callee::Dynamic(_),
                        ..
                    }
                ))
                .count(),
            2
        );
    }
}

#[test]
fn only_break_of_the_current_for_of_closes_it() {
    for op in ["of", "in"] {
        let out = sample(&format!(
            "for(let i {op} x){{while(y){{break}}if(c)continue;break}}save(x)"
        ));
        let f = &out.module.functions()[0];
        all_reachable(f);
        let h = edges(f, f.entry())[0];
        let arms = edges(f, h);
        assert_eq!(arms[1], at(f, "save"));
        let nested = edges(f, arms[0])[0];
        let inner = edges(f, nested);
        assert_eq!(edges(f, inner[0]), [inner[1]]);
        let jump = edges(f, inner[1]);
        assert_eq!(edges(f, edges(f, jump[0])[0]), [h]);
        assert_eq!(edges(f, jump[1]), [arms[1]]);
        for b in f.block_ids() {
            let expected = if op == "of" && b == jump[1] {
                vec![saved(f, f.entry())]
            } else {
                vec![]
            };
            assert_eq!(closes(f, b), expected);
        }
    }
}

#[test]
fn conditional_exit_operands_precede_inner_then_outer_close() {
    for abrupt in ["return", "throw"] {
        let out = sample(&format!(
            "for(let i of x){{for(let k in i){{for(let j of y){{{abrupt} c?yes():no()}}}}}}"
        ));
        let f = &out.module.functions()[0];
        all_reachable(f);
        let outer = saved(f, f.entry());
        let first = edges(f, edges(f, f.entry())[0])[0];
        let second = edges(f, edges(f, first)[0])[0];
        let inner = saved(f, second);
        let join = edges(f, at(f, "yes"))[0];
        assert_eq!(edges(f, at(f, "no")), [join]);
        assert_eq!(closes(f, join), [inner, outer]);
        assert!(f.block_ids().all(|b| b == join || closes(f, b).is_empty()));
        let term = f.block(join).unwrap().terminator();
        assert!(
            matches!(term,Terminator::Return(Some(_)) if abrupt=="return")
                || matches!(term,Terminator::Throw(_) if abrupt=="throw")
        );
    }
}

#[test]
fn nonlocal_and_unsupported_iteration_remain_indexed_only() {
    for body in [
        "for await(const i of x){}",
        "for(using i of x){}",
        "const i=x;for(i of y){}",
        "for(other in x){}",
        "for(const {i} of x){}",
    ] {
        let out = lower(&format!("async function f(x,y){{{body}save(x)}}"));
        let f = &out.module.functions()[0];
        assert_eq!(out.locations[f.key()].sites.len(), 1);
        assert!(matches!(
            f.block(f.entry()).unwrap().terminator(),
            Terminator::Unknown(_)
        ));
        assert!(!instructions(f).any(|i| matches!(i, Instr::Call { .. })));
    }
}

#[test]
fn captured_iteration_writes_override_static_call_hints() {
    let define = "const g=()=>run();";
    for op in ["in", "of"] {
        for (before, inside, after) in [
            (define, "g();", ""),
            ("", "const g=()=>run();g();", ""),
            ("", "", "const g=()=>run();g();"),
        ] {
            for target in ["var run", "var other", "let run", "run"] {
                let body = format!(
                    "var run=()=>{{}};var run;{before}for({target} {op} x){{{inside}break}}{after}"
                );
                let out = sample(&body);
                assert_eq!(out, sample(&body));
                let g = out
                    .module
                    .functions()
                    .iter()
                    .find(|f| f.key().qualified_symbol() == "f::g")
                    .unwrap();
                let map = &out.locations[g.key()];
                let call = out
                    .symbols
                    .calls
                    .iter()
                    .find(|c| c.site.function() == g.key())
                    .unwrap();
                assert_eq!(call.site.callee_hint(), "run");
                assert_eq!(map.sites[&call.site].end - map.sites[&call.site].start, 5);
                let shadow = target == "let run" && !inside.is_empty() && before.is_empty();
                let indexed = target != "run" && !shadow;
                assert_eq!(
                    matches!(call.resolved, Some(Callee::Local(_))),
                    indexed,
                    "{body}"
                );
                if indexed && target != "var run" {
                    assert!(instructions(g).any(|i|matches!(i,Instr::Call{callee,site,..} if site==&call.site && Some(callee)==call.resolved.as_ref())), "{body}");
                } else {
                    assert_eq!(map.captures.len(), 1, "{body}");
                    assert!(
                        !instructions(g).any(|i| matches!(i, Instr::Call { .. })),
                        "{body}"
                    );
                }
            }
        }
        // The owning function still knows the initializer at the source call.
        let out = sample(&format!(
            "var run=()=>x;for(var run {op} run()){{break}}run()"
        ));
        let f = &out.module.functions()[0];
        let calls: Vec<_> = instructions(f)
            .filter_map(|i| match i {
                Instr::Call { callee, .. } => Some(callee),
                _ => None,
            })
            .collect();
        assert!(matches!(
            calls.as_slice(),
            [Callee::Local(_), Callee::Dynamic(_)]
        ));
    }
}
