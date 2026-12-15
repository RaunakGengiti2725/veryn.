use super::*;

#[test]
fn empty_switch_preserves_indexed_save() {
    let src = "import {save} from 'db';function f(x){switch(x){} save(x)}";
    let out = lower(src);
    let f = &out.module.functions()[0];
    assert_eq!(f.blocks().len(), 1);
    assert_eq!(f.coverage(), FunctionCoverage::Complete);
    let [call] = out.symbols.calls.as_slice() else {
        panic!()
    };
    let loc = out.locations[f.key()].sites[&call.site];
    assert_eq!(&src[loc.start as usize..loc.end as usize], "save(x)");
    assert!(
        matches!(f.block(f.entry()).unwrap().instrs(),[Instr::Call{site,args,..}] if site==&call.site && args==&[Operand::Local(f.params()[0])])
    );
}

fn sample(body: &str) -> Lowered {
    let source = format!("function f(x,y,c){{{body}}}");
    let out = lower(&source);
    assert_eq!(out, lower(&source));
    out
}

#[test]
fn switch_captured_calls_require_an_initialized_binding() {
    for kind in ["const", "let", "var"] {
        for (body, stable) in [
            (
                "switch(x){case 1: DECL case 2: const g=()=>run();g();break}",
                false,
            ),
            ("switch(x){case 1: DECL case (()=>run()): break}", false),
            ("switch(x){case 1: const g=()=>run(); DECL g();}", false),
            ("switch(x){case 1: DECL function g(){run()} g();}", false),
            ("switch(x){case 1: DECL const g=()=>run();g();break}", true),
            (
                "switch(x){case 1: DECL switch(y){case 2: const g=()=>run();g()}}",
                true,
            ),
            (
                "switch(x){case 1: switch(y){case 2: DECL case 3: const g=()=>run();g()}}",
                false,
            ),
            (
                "switch(x){case 1: DECL case 2: {const run=()=>{};const g=()=>run();g()}}",
                true,
            ),
        ]
        .into_iter()
        .chain((kind == "var").then_some(("switch(x){case 1: DECL }const g=()=>run();g()", false)))
        {
            let src = body.replace("DECL", &format!("{kind} run=()=>{{}};"));
            let out = sample(&src);
            let call = out
                .symbols
                .calls
                .iter()
                .find(|c| c.site.callee_hint() == "run")
                .unwrap();
            let f = out
                .module
                .functions()
                .iter()
                .find(|f| f.key() == call.site.function())
                .unwrap();
            assert!(matches!(call.resolved, Some(Callee::Local(_))), "{src}");
            let loc = out.locations[f.key()].sites[&call.site];
            let full = format!("function f(x,y,c){{{src}}}");
            assert_eq!(&full[loc.start as usize..loc.end as usize], "run()");
            let emitted=instructions(f).any(|i|matches!(i,Instr::Call{site,callee,..} if site==&call.site && Some(callee)==call.resolved.as_ref()));
            assert_eq!(emitted, stable, "{src}");
            if !stable {
                assert_eq!(out.locations[f.key()].captures.len(), 1, "{src}");
                assert!(matches!(
                    f.block(f.entry()).unwrap().terminator(),
                    Terminator::Unknown(_)
                ));
            }
        }
    }
}

fn at(f: &FunctionIr, name: &str) -> BlockId {
    let sites: Vec<_> = f
        .block_ids()
        .filter(|&b| {
            f.block(b)
                .unwrap()
                .instrs()
                .iter()
                .any(|i| matches!(i,Instr::Call{site,..} if site.callee_hint()==name))
        })
        .collect();
    assert_eq!(sites.len(), 1, "{name}");
    sites[0]
}

fn edges(f: &FunctionIr, b: BlockId) -> Vec<BlockId> {
    f.block(b).unwrap().terminator().successors()
}

fn reachable(f: &FunctionIr, count: usize) {
    let mut seen = BTreeSet::new();
    let mut todo = vec![f.entry()];
    while let Some(b) = todo.pop() {
        if seen.insert(b) {
            todo.extend(edges(f, b));
        }
    }
    assert_eq!(seen.len(), count);
    assert_eq!(f.blocks().len(), count);
}

#[test]
fn selection_is_separate_from_fallthrough() {
    let out = sample("switch(source()){case first():a();default:b();case last():d();break}tail()");
    let f = &out.module.functions()[0];
    reachable(f, 6);
    let block = |name| at(f, name);
    assert_eq!(block("source"), f.entry());
    assert_eq!(block("first"), f.entry());
    assert_eq!(edges(f, f.entry()), [block("a"), block("last")]);
    assert_eq!(edges(f, block("last")), [block("d"), block("b")]);
    for (from, to) in [("a", "b"), ("b", "d"), ("d", "tail")] {
        assert_eq!(edges(f, block(from)), [block(to)]);
    }
    assert_eq!(out.locations[f.key()].sites.len(), 7);
    assert_eq!(
        instructions(f)
            .filter(|i| matches!(i, Instr::Call { .. }))
            .count(),
        7
    );
    let out = sample("switch(x){case 0:case false:hit();}tail()");
    let f = &out.module.functions()[0];
    reachable(f, 5);
    let first = edges(f, f.entry());
    assert_eq!(edges(f, first[0]), [at(f, "hit")]);
    assert_eq!(edges(f, first[1]), [at(f, "hit"), at(f, "tail")]);
    assert_eq!(edges(f, at(f, "hit")), [at(f, "tail")]);
    for b in [f.entry(), first[1]] {
        let block = f.block(b).unwrap();
        let Instr::Unsupported {
            dst: Some(test),
            operands,
            reason: Reason::Expression,
        } = block.instrs().last().unwrap()
        else {
            panic!()
        };
        assert_eq!(operands, &[]);
        assert!(
            matches!(block.terminator(),Terminator::Branch{cond:Operand::Local(id),..} if id==test)
        );
    }
    let out = sample("switch(source()){default:hit()}tail()");
    let f = &out.module.functions()[0];
    reachable(f, 2);
    assert_eq!(edges(f, f.entry()), [at(f, "hit")]);
    assert_eq!(at(f, "hit"), at(f, "tail"));
}

#[test]
fn discriminant_survives_test_writes_and_terminating_arms() {
    let out =
        sample("switch(x){case x=y:return yes();case x:throw err();default:return no()}dead()");
    let f = &out.module.functions()[0];
    reachable(f, 5);
    let [x, y, _] = f.params() else { panic!() };
    let Instr::Assign {
        dst: saved,
        src: Operand::Local(input),
    } = &f.block(f.entry()).unwrap().instrs()[0]
    else {
        panic!()
    };
    assert_eq!(input, x);
    assert_ne!(saved, x);
    assert!(
        matches!(&f.block(f.entry()).unwrap().instrs()[1],Instr::Assign{dst,src:Operand::Local(src)} if dst==x && src==y)
    );
    let second = edges(f, f.entry())[1];
    // The comparisons name no operand. The discriminant is saved before the first
    // test can write `x`, and nothing writes the saved copy afterwards.
    for b in [f.entry(), second] {
        assert!(
            matches!(f.block(b).unwrap().instrs().last(),Some(Instr::Unsupported{reason:Reason::Expression,operands,..}) if operands.is_empty())
        );
    }
    assert_eq!(
        instructions(f).filter(|i| i.dst() == Some(*saved)).count(),
        1
    );
    assert_eq!(edges(f, second), [at(f, "err"), at(f, "no")]);
    for name in ["yes", "no"] {
        assert!(matches!(
            f.block(at(f, name)).unwrap().terminator(),
            Terminator::Return(Some(_))
        ));
    }
    assert!(matches!(
        f.block(at(f, "err")).unwrap().terminator(),
        Terminator::Throw(_)
    ));
    assert_eq!(out.locations[f.key()].sites.len(), 4);
    assert!(
        !instructions(f).any(|i| matches!(i,Instr::Call{site,..} if site.callee_hint()=="dead"))
    );
}

#[test]
fn nested_switch_break_and_continue_use_distinct_frames() {
    let out = sample(
        "for(;test();step()){switch(x){case 1:switch(y){case 2:skip();continue;default:inner();break}outer();break;default:while(c){stop();break}done();}after()}tail()",
    );
    let f = &out.module.functions()[0];
    let block = |name| at(f, name);
    for (from, to) in [
        ("skip", "step"),
        ("step", "test"),
        ("inner", "outer"),
        ("outer", "after"),
        ("stop", "done"),
        ("done", "after"),
        ("after", "step"),
    ] {
        assert_eq!(edges(f, block(from)), [block(to)], "{from}");
    }
    assert_eq!(edges(f, block("test"))[1], block("tail"));
    let out = sample(
        "for(const i of x){switch(y){case 1:skip();continue;case 2:stop();break;default:return end()}after();break}tail()",
    );
    let f = &out.module.functions()[0];
    let block = |name| at(f, name);
    let closes = |name| {
        f.block(block(name))
            .unwrap()
            .instrs()
            .iter()
            .filter(|i| matches!(i, Instr::Unsupported { dst: None, .. }))
            .count()
    };
    let [resume] = edges(f, block("skip"))[..] else {
        panic!()
    };
    assert!(f.block(resume).unwrap().instrs().is_empty());
    assert_eq!(edges(f, resume), edges(f, f.entry()));
    assert_eq!(edges(f, block("stop")), [block("after")]);
    assert_eq!(edges(f, block("after")), [block("tail")]);
    assert_eq!(
        [
            closes("skip"),
            closes("stop"),
            closes("after"),
            closes("end")
        ],
        [0, 0, 1, 1]
    );
}

#[test]
fn lexical_initialization_cannot_leak_between_clauses() {
    for body in [
        "switch(x){case 1:let a=x;case 2:use(a)}",
        "switch(x){case 1:const a=()=>{};case 2:a()}",
        "switch(x){case a: use(x);break;default:let a=x}",
        "switch(x){case 1:let a=x;case 2:const g=()=>a;use(g)}",
    ] {
        let out = sample(body);
        let f = &out.module.functions()[0];
        assert!(
            f.blocks()
                .iter()
                .any(|b| matches!(b.terminator(), Terminator::Unknown(_))),
            "{body}"
        );
        assert_eq!(out.locations[f.key()].sites.len(), 1);
        assert!(!instructions(f).any(|i| matches!(i, Instr::Call { .. })));
    }
    let out = sample("switch(x){case 1:let x=y;use(x);break;default:other(y)}tail(x)");
    let f = &out.module.functions()[0];
    let x = f.params()[0];
    assert!(
        matches!(&f.block(f.entry()).unwrap().instrs()[0],Instr::Assign{src:Operand::Local(id),..} if *id==x)
    );
    assert!(instructions(f).any(|i|matches!(i,Instr::Call{site,args,..} if site.callee_hint()=="use" && args!=&[Operand::Local(x)])));
    assert!(instructions(f).any(|i|matches!(i,Instr::Call{site,args,..} if site.callee_hint()=="tail" && args==&[Operand::Local(x)])));
}

#[test]
fn switch_var_targets_merge_at_body_exit_and_loop_header() {
    for target in ["run", "other"] {
        for body in [
            "switch(x){case 1:var NAME=y;case 2:run()}",
            "switch(x){case 1:var NAME=y;break}run()",
            "while(c){run();switch(x){case 1:var NAME=y;break}}",
        ] {
            let out = sample(&format!(
                "var run=()=>{{}};{}",
                body.replace("NAME", target)
            ));
            let f = &out.module.functions()[0];
            let calls: Vec<_> = instructions(f)
                .filter_map(|i| match i {
                    Instr::Call { callee, .. } => Some(callee),
                    _ => None,
                })
                .collect();
            assert_eq!(calls.len(), 1);
            assert!(
                matches!(calls[0],Callee::Local(_) if target=="other")
                    || matches!(calls[0],Callee::Dynamic(_) if target=="run"),
                "{target} {body}"
            );
        }
    }
}
