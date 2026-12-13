use super::*;
use branches::{gap, graph};
pub(super) const SIMPLE: &[&[usize]] = &[&[1], &[2, 3], &[1], &[]];

#[test]
fn lower_loop_cfg() {
    for g in ALL {
        let u = unit(
            g,
            "function f(x){while(test(x)){work();}done();}",
            "def f(x):\n while test(x): work()\n done()",
        );
        graph(&u, SIMPLE, &[(1, 1), (2, 0), (3, 0)]);
        if g != Python {
            let u = unit(
                g,
                "function f(start,test,step,work){for(var x=start();test(x);x=step(x)){work();}return x;}",
                "",
            );
            graph(
                &u,
                &[&[1], &[2, 3], &[4], &[], &[1]],
                &[(0, 1), (1, 2), (4, 2), (2, 1)],
            );
            let u = unit(
                g,
                "function f(x){for(x=start();test(x);x=step(x)){work();}done();}",
                "",
            );
            graph(
                &u,
                &[&[1], &[2, 3], &[4], &[], &[1]],
                &[(0, 0), (1, 1), (4, 1), (2, 0), (3, 0)],
            );
        }
    }
}

#[test]
fn lower_loop_zero_trip() {
    for g in ALL {
        let u = unit(
            g,
            "function f(x){while(x){work();}done();}",
            "def f(x):\n while x: work()\n done()",
        );
        let b = graph(&u, SIMPLE, &[(2, 0), (3, 0)]);
        let mut at = b.ir.entry();
        let mut calls = vec![];
        for expected in [0, 1, 3] {
            assert_eq!(at.index(), expected);
            let block = b.ir.block(at).unwrap();
            for instr in block.instrs() {
                if let Instr::Call { site, .. } = instr {
                    calls.push(site);
                }
            }
            match block.terminator() {
                Terminator::Goto(id) => at = *id,
                Terminator::Branch { else_, .. } => at = *else_,
                Terminator::Return(_) => break,
                _ => panic!(),
            }
        }
        assert_eq!(calls, [&u.inventory.mapped.index.calls[1].key]);
    }
}

#[test]
fn lower_loop_break_continue() {
    for g in ALL {
        let u = unit(
            g,
            "function f(x,y){while(x){if(y)continue;break;}done();}",
            "def f(x,y):\n while x:\n  if y: continue\n  break\n done()",
        );
        let branch = if g == Python { [5, 4] } else { [4, 5] };
        let (a, b) = if g == Python { (5, 4) } else { (4, 5) };
        let mut edges: Vec<&[usize]> = vec![&[1], &[2, 3], &branch, &[], &[], &[], &[3]];
        edges[a] = &[1];
        edges[b] = &[6];
        graph(&u, &edges, &[(3, 0)]);
        let u = unit(
            g,
            "function f(x,y){while(x){while(y){break;}continue;}}",
            "def f(x,y):\n while x:\n  while y: break\n  continue",
        );
        graph(&u, &[&[1], &[2, 3], &[4], &[], &[5, 6], &[6], &[1]], &[]);
        if g != Python {
            let u = unit(g, "function f(x){for(init();x;step()){continue;}}", "");
            graph(&u, &[&[1], &[2, 3], &[4], &[], &[1]], &[(0, 0), (4, 0)]);
        }
    }
}

#[test]
fn lower_loop_back_edge_write() {
    for g in ALL {
        let u = unit(
            g,
            "function f(x,compute){while(x){x=compute();}}",
            "def f(x,compute):\n while x: x=compute()",
        );
        let b = graph(&u, SIMPLE, &[(2, 1)]);
        let mut at = b.ir.entry();
        let mut written = None;
        for n in [0, 1, 2, 1] {
            assert_eq!(at.index(), n);
            let block = b.ir.block(at).unwrap();
            if n == 2 {
                let [
                    Instr::Assign { .. },
                    Instr::Call { dst, .. },
                    Instr::Assign {
                        dst: slot,
                        src: Operand::Local(value),
                    },
                ] = block.instrs()
                else {
                    panic!()
                };
                assert_eq!(dst, value);
                written = Some(slot);
            }
            if let Some(slot) = written
                && n == 1
            {
                let [
                    Instr::Assign {
                        dst,
                        src: Operand::Local(read),
                    },
                ] = block.instrs()
                else {
                    panic!()
                };
                assert_eq!(slot, read);
                assert!(
                    matches!(block.terminator(),Terminator::Branch{cond:Operand::Local(id),..} if id==dst)
                );
            }
            at = block.terminator().successors()[0];
        }
        assert!(written.is_some());
    }
}

#[test]
fn lower_loop_iterator() {
    for g in ALL {
        let u = unit(
            g,
            "function f(x,items,show){for(x of items()){show(x);}}",
            "def f(items,show):\n for x in items(): show(x)",
        );
        let b = u
            .bodies
            .iter()
            .find(|b| b.owner == Some(0))
            .unwrap_or_else(|| panic!("{:?}", u.gaps));
        let blocks = b.ir.blocks();
        assert_eq!(blocks.len(), 4);
        let mut sites = vec![];
        for (i, block) in blocks.iter().enumerate() {
            assert_eq!(
                block
                    .terminator()
                    .successors()
                    .iter()
                    .map(|s| s.index())
                    .collect::<Vec<_>>(),
                SIMPLE[i]
            );
            for (j, ins) in block.instrs().iter().enumerate() {
                if let Instr::Call { site, .. } = ins {
                    let n = sites.len();
                    assert_eq!(&u.inventory.mapped.index.calls[n].key, site);
                    let r = u.sites[n].unwrap().1;
                    assert_eq!((r.block.index(), r.index as usize), (i, j));
                    sites.push((i, j));
                }
            }
        }
        assert_eq!(sites, [(0, 1), (2, 4)]);
        let Instr::Call { dst, .. } = &blocks[0].instrs()[1] else {
            panic!()
        };
        let Instr::Unsupported {
            dst: Some(cond),
            reason: UnsupportedReason::ControlFlow,
            operands,
        } = &blocks[1].instrs()[0]
        else {
            panic!()
        };
        assert_eq!(operands, &[Operand::Local(*dst)]);
        assert!(
            matches!(blocks[1].terminator(),Terminator::Branch{cond:Operand::Local(id),..} if id==cond)
        );
        let [
            Instr::Unsupported {
                dst: Some(item),
                reason: UnsupportedReason::Expression,
                operands,
            },
            Instr::Assign {
                dst: slot,
                src: Operand::Local(v),
            },
            _,
            Instr::Assign {
                dst: arg,
                src: Operand::Local(read),
            },
            Instr::Call { args, .. },
        ] = blocks[2].instrs()
        else {
            panic!()
        };
        assert_eq!(operands, &[Operand::Local(*dst)]);
        assert_eq!(item, v);
        assert_eq!(slot, read);
        assert_eq!(args, &[Operand::Local(*arg)]);
    }
}

#[test]
fn lower_loop_definite_init() {
    for g in ALL {
        gap(&unit(
            g,
            "function f(c){let x;while(c){x=1;}return x;}",
            "def f(c):\n while c: x=1\n return x",
        ));
        gap(&unit(
            g,
            "function f(xs){let x;for(x of xs){break;}return x;}",
            "def f(xs):\n for x in xs: break\n return x",
        ));
        let u = unit(
            g,
            "function f(c,x){while(c){x=1;break;}return x;}",
            "def f(c,x):\n while c:\n  x=1\n  break\n return x",
        );
        graph(&u, &[&[1], &[2, 3], &[3], &[]], &[]);
        if g != Python {
            gap(&unit(
                g,
                "function f(c){let x;for(init();c;show(x)){if(c)continue;x=1;}}",
                "",
            ));
            let u = unit(
                g,
                "function f(c){let x;for(x=1;c;show(x)){continue;}return x;}",
                "",
            );
            graph(&u, &[&[1], &[2, 3], &[4], &[], &[1]], &[(4, 1)]);
        }
    }
}

#[test]
fn lower_loop_unreachable() {
    for g in ALL {
        let u = unit(
            g,
            "function f(c){while(c){break;dead();}live();}",
            "def f(c):\n while c:\n  break\n  dead()\n live()",
        );
        graph(&u, &[&[1], &[2, 3], &[3], &[]], &[(3, 0)]);
        assert_eq!(u.sites[0], None);
        if g != Python {
            let u = unit(g, "function f(c){for(init();c;dead()){break;}live();}", "");
            graph(&u, &[&[1], &[2, 3], &[3], &[]], &[(0, 0), (3, 0)]);
            assert_eq!(u.sites[1], None);
        }
    }
}

#[test]
fn lower_loop_gaps() {
    for g in ALL {
        let unresolved = unit(
            g,
            "function f(xs,x){for(x of xs)show(x);}",
            "def f(xs):\n for x in xs: show(x)",
        );
        assert!(!unresolved.inventory.lexical.unsupported.is_empty());
        gap(&unresolved);
        gap(&unit(
            g,
            "function f(xs,show){for(const x of xs)show(x);}",
            "def f(xs,show):\n for x in xs: show(x)\n else: return 2",
        ));
        if g != Python {
            for src in [
                "for(x in xs)show(x);",
                "for(let x of xs)show(x);",
                "for(let i=0;x;i=1)show(i);",
                "while(x){let y=x;show(y);}",
                "outer: while(x){break outer;}",
                "outer: while(x){continue outer;}",
                "do{show(x);}while(x);",
            ] {
                gap(&unit(g, &format!("function f(xs,x,show){{{src}}}"), ""));
            }
        }
    }
}

#[test]
fn lower_loop_provenance_back_edge() {
    for g in ALL {
        let u = unit(
            g,
            "import {paint} from 'art';function f(c){while(c){paint();}}",
            "from art import paint\ndef f(c):\n while c: paint()",
        );
        let b = graph(&u, SIMPLE, &[(2, 0)]);
        assert!(
            matches!(&b.ir.blocks()[2].instrs()[0],Instr::Call{callee,..} if *callee==import("art","paint",&[]))
        );
        let u = unit(
            g,
            "import {paint} from 'art';function f(c,other){while(c){paint();paint=other;paint();}}",
            "from art import paint\ndef f(c,other):\n while c:\n  paint()\n  paint=other\n  paint()",
        );
        assert_eq!(u.sites, [None, None]);
        gap(&u);
        let u = unit(
            g,
            "function f(c,paint,other){while(c){paint();paint=other;paint();}}",
            "def f(c,paint,other):\n while c:\n  paint()\n  paint=other\n  paint()",
        );
        let b = graph(&u, SIMPLE, &[(2, 1), (2, 5)]);
        let block = b.ir.blocks()[2].instrs();
        for i in [1, 5] {
            assert!(matches!(
                block[i],
                Instr::Call {
                    callee: Callee::Dynamic(_),
                    ..
                }
            ));
        }
    }
}
