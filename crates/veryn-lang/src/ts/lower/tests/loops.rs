use super::*;
#[path = "iteration.rs"]
mod iteration;
#[path = "labels.rs"]
mod labels;

fn sample(body: &str) -> Lowered {
    lower(&format!(
        "import {{save}} from 'db'; function f(x,y,c){{{body}}}"
    ))
}

fn edges(f: &FunctionIr, b: BlockId) -> Vec<BlockId> {
    f.block(b).unwrap().terminator().successors()
}

fn at(f: &FunctionIr, name: &str) -> BlockId {
    let found: Vec<_> = f
        .block_ids()
        .filter(|&b| {
            f.block(b)
                .unwrap()
                .instrs()
                .iter()
                .any(|i| matches!(i, Instr::Call{site,..} if site.callee_hint()==name))
        })
        .collect();
    assert_eq!(found.len(), 1, "{name}");
    found[0]
}

fn all_reachable(f: &FunctionIr) {
    let mut seen = BTreeSet::new();
    let mut stack = vec![f.entry()];
    while let Some(b) = stack.pop() {
        if seen.insert(b) {
            stack.extend(edges(f, b));
        }
    }
    assert_eq!(seen.len(), f.blocks().len());
}

#[test]
fn original_loop_sites_and_reachability() {
    for (statement, count, emitted) in [("while(x){}", 4, true), ("for(;;){}", 2, false)] {
        let s = format!("import {{save}} from 'db';function f(x){{{statement} save(x)}}");
        let out = lower(&s);
        let f = &out.module.functions()[0];
        assert_eq!(f.coverage(), FunctionCoverage::Complete);
        assert_eq!(f.blocks().len(), count);
        all_reachable(f);
        let site = &out.symbols.calls.last().unwrap().site;
        assert_eq!(site.callee_hint(), "save");
        let loc = out.locations[f.key()].sites[site];
        assert_eq!(&s[loc.start as usize..loc.end as usize], "save(x)");
        let h = edges(f, f.entry())[0];
        if emitted {
            let branch = edges(f, h);
            assert_eq!(branch.len(), 2);
            assert_eq!(edges(f, branch[0]), [h]);
            assert_eq!(branch[1], at(f, "save"));
            assert!(instructions(f).any(|i| matches!(i,Instr::Call{site:s,..} if s==site)));
        } else {
            assert_eq!(edges(f, h), [h]);
            assert!(instructions(f).all(|i| !matches!(i, Instr::Call { .. })));
        }
    }
}

#[test]
fn nested_targets_and_condition_effects() {
    let out = sample(
        "for(start();first()&&second();step()){while(inner()){if(c)continue;break;} if(x)continue;break;}save(x)",
    );
    let f = &out.module.functions()[0];
    all_reachable(f);
    let (a, b, i, u, end) = (
        at(f, "first"),
        at(f, "second"),
        at(f, "inner"),
        at(f, "step"),
        at(f, "save"),
    );
    assert_eq!(at(f, "start"), f.entry());
    assert_eq!(edges(f, f.entry()), [a]);
    assert_eq!(edges(f, a), [b, end]);
    assert_eq!(edges(f, b)[1], end);
    assert_eq!(edges(f, edges(f, b)[0]), [i]);
    let inner = edges(f, i);
    let arms = edges(f, inner[0]);
    assert_eq!(edges(f, edges(f, arms[0])[0]), [i]);
    assert_eq!(edges(f, arms[1]), [inner[1]]);
    let outer = edges(f, inner[1]);
    assert_eq!(edges(f, outer[0]), [u]);
    assert_eq!(edges(f, outer[1]), [end]);
    assert_eq!(edges(f, u), [a]);
}

#[test]
fn mandatory_body_and_only_live_repeats() {
    for abrupt in ["return x", "throw x", "continue"] {
        let out = sample(&format!("do{{if(c)break;{abrupt};}}while(check());save(x)"));
        let f = &out.module.functions()[0];
        all_reachable(f);
        let body = edges(f, f.entry())[0];
        let arms = edges(f, body);
        let end = at(f, "save");
        assert_eq!(edges(f, arms[0]), [end]);
        assert!(
            out.locations[f.key()]
                .sites
                .keys()
                .any(|s| s.callee_hint() == "check")
        );
        if abrupt == "continue" {
            let test = at(f, "check");
            assert_eq!(edges(f, arms[1]), [test]);
            assert_eq!(edges(f, test)[1], end);
            assert_eq!(edges(f, edges(f, test)[0]), [body]);
        } else {
            assert!(edges(f, arms[1]).is_empty());
            assert!(
                !instructions(f)
                    .any(|i| matches!(i,Instr::Call{site,..} if site.callee_hint()=="check"))
            );
        }
    }
    let out = sample("for(;;step()){return x;}save(x)");
    let f = &out.module.functions()[0];
    assert_eq!(out.locations[f.key()].sites.len(), 2);
    assert!(!instructions(f).any(|i| matches!(i, Instr::Call { .. })));
}

#[test]
fn discarded_updates_overwrite_the_old_slot() {
    for update in ["i++", "i--", "++i", "--i"] {
        let out = sample(&format!("for(let i=x;c;{update}){{if(i)continue;save(i)}}"));
        let f = &out.module.functions()[0];
        all_reachable(f);
        let mut matched = 0;
        for b in f.blocks() {
            for pair in b.instrs().windows(2) {
                if let [
                    Instr::Unsupported {
                        dst: Some(value),
                        reason: Reason::Expression,
                        operands,
                    },
                    Instr::Assign {
                        dst,
                        src: Operand::Local(src),
                    },
                ] = pair
                {
                    assert_eq!(operands, &[Operand::Local(*dst)]);
                    assert_eq!(value, src);
                    assert_ne!(dst, src);
                    matched += 1;
                }
            }
        }
        assert_eq!(matched, 1);
    }
    for update in ["x.i++", "x=y++", "other++"] {
        let out = sample(&format!("for(;c;{update}){{}}save(x)"));
        let f = &out.module.functions()[0];
        assert!(
            f.blocks()
                .iter()
                .any(|b| b.terminator() == &Terminator::Unknown(Reason::Expression))
        );
        assert!(!instructions(f).any(|i| matches!(i, Instr::Call { .. })));
    }
}

#[test]
fn repeated_var_targets_are_checked_before_the_first_call() {
    for (body, stable) in [
        ("var run=()=>{};while(c){run();var run;}", true),
        ("var run=()=>{};while(c){run();var run=y;}", false),
        ("for(var run=()=>{};c;run=y){run()}", false),
        ("for(var run=()=>{};c;){run()}", true),
        ("var run=()=>{};do{run();run=y}while(c)", false),
        ("while(c){var run=()=>{};run()}", true),
    ] {
        let out = sample(body);
        let f = &out.module.functions()[0];
        assert!(instructions(f).any(|i|matches!(i,Instr::Call{callee,site,..} if site.callee_hint()=="run" && match callee {
            Callee::Local(_)=>stable,Callee::Dynamic(_)=>!stable,_=>false
        })),"{body}: {}",out.module.to_text());
    }
    let out = sample("while(c){run();var run;}save(x)");
    assert!(
        out.module.functions()[0]
            .blocks()
            .iter()
            .any(|b| b.terminator() == &Terminator::Unknown(Reason::ControlFlow))
    );
}

#[test]
fn capture_checks_include_enclosing_back_edges() {
    for (body, stops) in [
        ("while(c){x=y;const g=()=>x;}", true),
        ("while(c){do{x=y;const g=()=>x;break}while(c)}", true),
        ("while(c){x=y;const g=()=>x;break}", false),
        ("while(c){x=y;const g=()=>y;}", false),
        ("do{x=y;const g=()=>x;}while(c)", true),
        ("while(c){function g(){return x} x=y;}", true),
    ] {
        let out = sample(&format!("{body}save(x)"));
        let f = &out.module.functions()[0];
        assert!(!out.locations[f.key()].captures.is_empty());
        assert!(
            out.locations[f.key()]
                .sites
                .keys()
                .any(|s| s.callee_hint() == "save")
        );
        assert_eq!(
            f.blocks()
                .iter()
                .any(|b| b.terminator() == &Terminator::Unknown(Reason::Expression)),
            stops,
            "{body}"
        );
        assert_eq!(
            instructions(f).any(|i| matches!(i,Instr::Call{site,..} if site.callee_hint()=="save")),
            !stops,
            "{body}"
        );
    }
}

#[test]
fn other_controls_stay_unsupported() {
    for body in [
        "for(const [i] of x){}",
        "for(x.i in y){}",
        "outer:for(x.i in y){break outer;}",
    ] {
        let out = sample(&format!("{body}save(x)"));
        let f = &out.module.functions()[0];
        assert_eq!(out.locations[f.key()].sites.len(), 1);
        assert_eq!(
            f.block(f.entry()).unwrap().terminator(),
            &Terminator::Unknown(Reason::ControlFlow)
        );
        assert!(!instructions(f).any(|i| matches!(i, Instr::Call { .. })));
    }
}

#[test]
fn initializer_captures_use_the_whole_lexical_scope() {
    for kind in ["let", "const"] {
        for (body, forward) in [
            (format!("{kind} g=()=>v,v=x;save(g)"), true),
            (format!("for({kind} g=()=>v,v=x;c;){{save(g);break}}"), true),
            (
                format!("for({kind} v=x,g=()=>v;c;){{save(g);break}}"),
                false,
            ),
        ] {
            let src = format!("import {{save}} from 'db';function f(x,c){{{body}}}");
            let out = lower(&src);
            let f = &out.module.functions()[0];
            let map = &out.locations[f.key()];
            assert_eq!(map.captures.len(), 1, "{body}");
            let loc = map.captures[0];
            assert_eq!(loc.start as usize, src.find("v=x").unwrap());
            assert_eq!(&src[loc.start as usize..loc.end as usize], "v");
            assert!(instructions(f).any(|i|matches!(i,Instr::Alloc{kind:AllocKind::Closure{captures,..},..} if captures.len()==1)));
            assert!(map.sites.keys().any(|s| s.callee_hint() == "save"));
            assert_eq!(
                instructions(f)
                    .any(|i| matches!(i,Instr::Call{site,..} if site.callee_hint()=="save")),
                !forward
            );
            if forward {
                assert_eq!(
                    f.block(f.entry()).unwrap().terminator(),
                    &Terminator::Unknown(Reason::Expression)
                );
            } else {
                assert_eq!(f.coverage(), FunctionCoverage::Complete);
                all_reachable(f);
            }
        }
    }
}

#[test]
fn immutable_updates_never_feed_a_back_edge() {
    for step in ["i++", "--i", "++i", "i--"] {
        for body in [
            format!("for(const i=0;c;{step}){{save(i)}}"),
            format!("const i=0;for(;c;{step}){{save(i)}}"),
        ] {
            let out = sample(&body);
            let f = &out.module.functions()[0];
            let b = at(f, "save");
            let block = f.block(b).unwrap();
            assert_eq!(
                block.terminator(),
                &Terminator::Unknown(Reason::Expression),
                "{body}"
            );
            assert!(
                !block
                    .instrs()
                    .iter()
                    .any(|i| matches!(i, Instr::Assign { .. }))
            );
            assert!(edges(f, b).is_empty());
        }
        for body in [
            format!("const i=0;for(let i=x;c;{step}){{save(i)}}"),
            format!("let i=0;for(;c;{step}){{save(i)}}"),
        ] {
            let out = sample(&body);
            let f = &out.module.functions()[0];
            let b = at(f, "save");
            assert_eq!(edges(f, b), edges(f, f.entry()), "{body}");
            let block = f.block(b).unwrap();
            assert!(matches!(block.instrs().last(), Some(Instr::Assign { .. })));
        }
        let out = sample(&format!("for(const i=0;c;{step}){{break}}save(x)"));
        let f = &out.module.functions()[0];
        let arms = edges(f, edges(f, f.entry())[0]);
        assert_eq!(edges(f, arms[0]), [at(f, "save")]);
        assert_eq!(f.coverage(), FunctionCoverage::Complete);
    }
}

#[test]
fn immutable_assignments_preserve_rhs_without_writing_the_binding() {
    for kind in ["const", "let"] {
        let immutable = kind == "const";
        for body in [
            format!("for({kind} i=x;c;i=step()){{save(i)}}"),
            format!("{kind} i=x;for(;c;i=step()){{save(i)}}"),
            format!("for({kind} i=x;c;){{save(i);i=step()}}"),
            format!("{kind} i=x;while(i=step()){{save(i)}}"),
            format!("{kind} i=x;while(c){{(i as number)=step()}}"),
            format!("{kind} i=x;i=step()"),
        ] {
            let src = format!("function f(x,c){{{body};after()}}");
            let out = lower(&src);
            let f = &out.module.functions()[0];
            let map = &out.locations[f.key()];
            let mut calls = instructions(f).filter_map(|i| match i {
                Instr::Call { dst, site, .. } if site.callee_hint() == "step" => Some((dst, site)),
                _ => None,
            });
            let (result, site) = calls.next().unwrap();
            assert!(calls.next().is_none(), "{body}");
            let loc = map.sites[site];
            assert_eq!(&src[loc.start as usize..loc.end as usize], "step()");
            let binding = instructions(f)
                .find_map(|i| match i {
                    Instr::Assign { dst, .. } => Some(dst),
                    _ => None,
                })
                .unwrap();
            assert_eq!(binding != result, immutable, "{body}");
            assert!(map.sites.keys().any(|s| s.callee_hint() == "after"));
            assert_eq!(
                instructions(f)
                    .any(|i| matches!(i,Instr::Call{site,..} if site.callee_hint()=="after")),
                !immutable,
                "{body}"
            );
            if immutable {
                let b = f.block(at(f, "step")).unwrap();
                assert_eq!(
                    b.terminator(),
                    &Terminator::Unknown(Reason::Expression),
                    "{body}"
                );
                assert!(
                    matches!(b.instrs().last(),Some(Instr::Call{site,..}) if site.callee_hint()=="step")
                );
            } else {
                assert_eq!(f.coverage(), FunctionCoverage::Complete);
                all_reachable(f);
            }
        }
    }
}

#[test]
fn plain_writes_respect_shadowing_properties_and_dead_updates() {
    for body in [
        "for(const i=x;c;i=y){save(i)}",
        "const i=x;for(;c;i=y){save(i)}",
        "for(const i=x;c;){save(i);i=y}",
    ] {
        let out = sample(body);
        let f = &out.module.functions()[0];
        let b = f.block(at(f, "save")).unwrap();
        assert_eq!(b.terminator(), &Terminator::Unknown(Reason::Expression));
        assert!(!b.instrs().iter().any(|i| matches!(i, Instr::Assign { .. })));
    }
    for (body, dead, field) in [
        ("const i=x;for(let i=y;c;i=step()){save(i)}", false, false),
        ("for(const i=x;c;i.value=step()){save(i)}", false, true),
        ("for(const i=x;c;i=step()){break}save(x)", true, false),
    ] {
        let out = sample(body);
        let f = &out.module.functions()[0];
        assert_eq!(f.coverage(), FunctionCoverage::Complete);
        all_reachable(f);
        assert!(
            out.locations[f.key()]
                .sites
                .keys()
                .any(|s| s.callee_hint() == "step")
        );
        assert_eq!(
            instructions(f)
                .filter(|i| matches!(i,Instr::Call{site,..} if site.callee_hint()=="step"))
                .count(),
            usize::from(!dead)
        );
        assert_eq!(
            instructions(f).any(|i| matches!(i, Instr::FieldWrite { .. })),
            field
        );
        if !dead {
            assert_eq!(edges(f, at(f, "step")), edges(f, f.entry()));
        }
    }
}
