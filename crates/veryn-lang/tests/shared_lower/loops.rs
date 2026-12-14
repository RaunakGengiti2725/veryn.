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
            // Rule 5: the `var` loop initializer is a lexical gap confined
            // to f, so f stops there.
            stopped(&u, 0, (1, 38));
            // Gap-free equivalent with the declaration hoisted: the original
            // CFG and site assertions are unchanged.
            let u = unit(
                g,
                "function f(start,test,step,work){var x;for(x=start();test(x);x=step(x)){work();}return x;}",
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
        if g == Python {
            // Rule 5: the assignment in the loop body is a lexical gap
            // confined to f, so f stops there. Python has no gap-free form.
            stopped(&u, 0, (2, 11));
            continue;
        }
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
        if g == Python {
            // Rule 5: the assignment in the loop body is a lexical gap
            // confined to f, so f stops there. Python has no gap-free form.
            stopped(&u, 0, (3, 3));
            continue;
        }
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
        let supported = unit(
            g,
            "function f(xs,x){for(x of xs)show(x);}",
            "def f(xs):\n for x in xs: show(x)",
        );
        assert!(supported.inventory.lexical.unsupported.is_empty());
        iterator(&supported, 0);
        let unresolved = unit(
            g,
            "function f(xs,x){for(x.attr of xs)show(x);}",
            "def f(xs):\n for x.attr in xs: show(x)",
        );
        assert!(!unresolved.inventory.lexical.unsupported.is_empty());
        located(&unresolved, if g == Python { (2, 2) } else { (1, 18) });
        let pattern = unit(
            g,
            "function f(xs,show){for(const [x] of xs)show(x);}",
            "def f(xs,show):\n for x in xs: show(x)\n else: return 2",
        );
        located(&pattern, if g == Python { (2, 2) } else { (1, 31) });
        if g != Python {
            located(
                &unit(g, "function f(xs,x,show){for(let [x] of xs)show(x);}", ""),
                (1, 31),
            );
            let initialized = unit(g, "function f(xs,x,show){while(x){let y=x;show(y);}}", "");
            assert!(initialized.inventory.lexical.unsupported.is_empty());
            assert!(initialized.gaps.is_empty(), "{:?}", initialized.gaps);
            assert!(initialized.bodies.iter().any(|b| b.owner == Some(0)));
            for src in [
                "for(x in xs)show(x);",
                "for(const x of xs){x=1;}",
                "for await(x of xs)show(x);",
                "for(let i=0;x;i=1)show(i);",
                "while(x){let y;y=x;show(y);}",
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
        if g == Python {
            // Rule 5: the assignment in the loop body is a lexical gap
            // confined to f, so f stops there. Python has no gap-free form.
            stopped(&u, 0, (4, 3));
            continue;
        }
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

// The element read and binding belong on the taken edge, even when
// the source never reads the target.
fn iterator(u: &Lowered, owner: usize) -> &FunctionIr {
    let ir = &u
        .bodies
        .iter()
        .find(|b| b.owner == Some(owner))
        .unwrap_or_else(|| panic!("{:?}", u.gaps))
        .ir;
    assert!(!u.gaps.iter().any(|g| g.owner == Some(owner)));
    assert_eq!(ir.blocks().len(), 4);
    for (block, edges) in ir.blocks().iter().zip(SIMPLE) {
        assert_eq!(
            block
                .terminator()
                .successors()
                .iter()
                .map(|id| id.index())
                .collect::<Vec<_>>(),
            *edges
        );
    }
    let [
        Instr::Unsupported {
            dst: Some(cond),
            reason: UnsupportedReason::ControlFlow,
            operands,
        },
    ] = ir.blocks()[1].instrs()
    else {
        panic!()
    };
    assert!(
        matches!(ir.blocks()[1].terminator(),Terminator::Branch{cond:Operand::Local(c),..} if c==cond)
    );
    assert!(matches!(ir.blocks()[2].instrs(),
        [Instr::Unsupported{dst:Some(value),reason:UnsupportedReason::Expression,operands:source},
        Instr::Assign{dst,src:Operand::Local(v)},..] if value==v && dst!=v && operands==source));
    ir
}

#[test]
fn lower_loop_target_after() {
    for g in ALL {
        gap(&unit(
            g,
            "function f(xs){for(var x of xs){show(x);}return x;}",
            "def f(xs):\n for x in xs: show(x)\n return x",
        ));
        let u = unit(
            g,
            "function f(x,xs){for(x of xs)show(x);return x;}",
            "def f(x,xs):\n for x in xs: show(x)\n return x",
        );
        let ir = iterator(&u, 0);
        assert!(
            matches!(&ir.blocks()[2].instrs()[1],Instr::Assign{dst,..} if *dst==ir.params()[0])
        );
        if g == Python {
            continue;
        }
        for s in [
            "function f(xs){for(const x of xs){}return x;}",
            "function f(xs){for(x of xs){}}",
            "let x=1;function f(xs){for(x of xs){}}",
            "import {x} from 'm';function f(xs){for(x of xs){}}",
            "function f(x){for(const x of x){}}",
            "function f(xs){const x=1;for(x of xs){}}",
        ] {
            gap(&unit(g, s, ""));
        }
        for s in [
            "function f(xs,show){for(const x of xs)show(x);}",
            "function f(xs,x,show){for(let x of xs)show(x);}",
            "function f(xs){for(var x of xs)show(x);}",
            "function f(xs){let x=1;for(x of xs)show(x);return x;}",
        ] {
            let u = unit(g, s, "");
            let ir = iterator(&u, 0);
            assert!(
                matches!(ir.blocks()[2].instrs(),[_,Instr::Assign{dst,..},..,Instr::Assign{src:Operand::Local(r),..},Instr::Call{..}] if dst==r)
            );
        }
        let u = unit(g, "function f(xs,x){for(let x of xs){x=1;}return x;}", "");
        let ir = iterator(&u, 0);
        assert!(
            matches!(&ir.blocks()[2].instrs()[1],Instr::Assign{dst,..} if *dst!=ir.params()[1])
        );
        assert!(
            matches!(ir.blocks()[3].instrs(),[Instr::Assign{src:Operand::Local(r),..}] if *r==ir.params()[1])
        );
    }
}

#[test]
fn lower_loop_target_shadow() {
    for g in ALL {
        for (ts, py, n) in [
            ("import {check} from 'm';", "from m import check\n", 0),
            (
                "function check(a,b){return a;}",
                "def check(a,b): return a\n",
                1,
            ),
        ] {
            let u = unit(
                g,
                &format!(
                    "{ts}function f(checks,user,doc){{for(const check of checks){{check(user,doc);}}check(user,doc);}}"
                ),
                &format!("{py}def f(checks,user,doc):\n for check in checks: check(user,doc)"),
            );
            let ir = iterator(&u, n);
            assert!(
                matches!(ir.blocks()[2].instrs(),[_,Instr::Assign{dst,..},Instr::Assign{src:Operand::Local(r),dst:c},_,_,Instr::Call{callee:Callee::Dynamic(Operand::Local(v)),..}] if dst==r && c==v)
            );
            if g != Python {
                let expected = if n == 0 {
                    import("m", "check", &[])
                } else {
                    Callee::Local(u.inventory.mapped.index.definitions[0].key.clone())
                };
                assert!(
                    matches!(ir.blocks()[3].instrs().last(),Some(Instr::Call{callee,..}) if *callee==expected)
                );
            }
        }
        if g == Python {
            gap(&unit(
                g,
                "",
                "from m import check\ndef f(checks,user,doc):\n for check in checks: check(user,doc)\n check(user,doc)",
            ));
        }
    }
}

#[test]
fn lower_loop_conformance_shapes() {
    const TS: &str =
        "import { requirePublisher } from './auth';\nimport { publish } from './store';\n";
    const PY: &str =
        "from docflow.auth import require_publisher\nfrom docflow.store import publish\n";
    for g in ALL {
        for (ts, py, rebound) in [
            (
                "export function stableLoop(user, doc, channels) {\n  requirePublisher(user, doc);\n  for (const _channel of channels) {\n    publish(doc);\n  }\n}",
                "def stable_loop(user, doc, channels):\n    require_publisher(user, doc)\n    for _channel in channels:\n        publish(doc)",
                false,
            ),
            (
                "export function loopRebound(user, doc, queue) {\n  requirePublisher(user, doc);\n  for (const item of queue) {\n    publish(doc);\n    doc = item;\n  }\n}",
                "def loop_rebound(user, doc, queue):\n    require_publisher(user, doc)\n    for item in queue:\n        publish(doc)\n        doc = item",
                true,
            ),
        ] {
            let u = unit(g, &format!("{TS}{ts}"), &format!("{PY}{py}"));
            let ir = iterator(&u, 0);
            if g == Python {
                assert!(u.gaps.is_empty(), "{:?}", u.gaps);
            } else {
                // Export wrappers still have a separate module gap.
                assert_eq!(u.gaps.len(), 1);
                let wrapper = &u.gaps[0];
                assert_eq!(wrapper.owner, None);
                assert_eq!(wrapper.cause, UnknownCause::UnsupportedConstruct);
                assert_eq!((wrapper.location.line, wrapper.location.column), (3, 8));
                let plain = unit(
                    g,
                    &format!("{TS}{}", ts.strip_prefix("export ").unwrap()),
                    "",
                );
                assert!(plain.gaps.is_empty(), "{:?}", plain.gaps);
                iterator(&plain, 0);
            }
            let doc = ir.params()[1];
            assert!(
                matches!(ir.blocks()[0].instrs(),[_,Instr::Assign{src:Operand::Local(d),..},Instr::Call{callee:Callee::Import{..},..},_] if *d==doc)
            );
            let [
                _,
                Instr::Assign { dst: item, .. },
                Instr::Assign {
                    dst: arg,
                    src: Operand::Local(d),
                },
                Instr::Call {
                    callee: Callee::Import { imported_name, .. },
                    args,
                    ..
                },
                rest @ ..,
            ] = ir.blocks()[2].instrs()
            else {
                panic!("{:?}", ir.blocks()[2])
            };
            assert_eq!(imported_name, "publish");
            assert_eq!(*d, doc);
            assert_eq!(args, &[Operand::Local(*arg)]);
            if rebound {
                assert!(
                    matches!(rest,[Instr::Assign{dst:v,src:Operand::Local(i)},Instr::Assign{dst:w,src:Operand::Local(r)}] if i==item && v==r && *w==doc)
                );
            } else {
                assert!(rest.is_empty());
            }
        }
    }
}

#[test]
fn lower_loop_nested_targets() {
    for g in [Typescript, Tsx] {
        let u = unit(
            g,
            "function f(xs,x){for(let x of xs){for(const x of xs){show(x);}show(x);}return x;}",
            "",
        );
        let ir = &u.bodies.iter().find(|b| b.owner == Some(0)).unwrap().ir;
        let blocks = ir.blocks();
        let slot = |n: usize| {
            let Instr::Assign { dst, .. } = blocks[n].instrs()[1] else {
                panic!()
            };
            dst
        };
        let (outer, inner) = (slot(2), slot(5));
        assert_ne!(outer, inner);
        assert_ne!(outer, ir.params()[1]);
        for (block, idx, id) in [(5, 2, inner), (6, 0, outer), (3, 0, ir.params()[1])] {
            assert!(
                matches!(blocks[block].instrs()[idx],Instr::Assign{src:Operand::Local(r),..} if r==id)
            );
        }
        let module = unit(g, "let xs=1;let x=1;for(x of xs)show(x);", "");
        assert!(
            module
                .gaps
                .iter()
                .any(|gap| gap.owner.is_none() && gap.cause == UnknownCause::UnsupportedConstruct)
        );
        assert!(module.bodies.is_empty());
        assert_eq!(module.sites, [None]);
    }
}

fn located(u: &Lowered, at: (usize, usize)) {
    gap(u);
    let loc = &u.gaps.iter().find(|g| g.owner == Some(0)).unwrap().location;
    assert_eq!((loc.line, loc.column), at);
}

#[test]
fn lower_loop_conditional_declarations() {
    for src in [
        "def f(xs):\n for item in xs: other=item\n show(xs)",
        "def f(xs):\n for item in xs: import other\n show(xs)",
        "def f(xs):\n for item in xs: from m import other\n show(xs)",
        "def f(xs):\n for item in xs:\n  def other(): return 1\n show(xs)",
        "def f(xs,doc):\n if xs: doc=xs\n show(doc)",
        "def f(xs,doc):\n while xs: doc=xs\n show(doc)",
    ] {
        let u = unit(Python, "", src);
        assert!(
            u.inventory
                .lexical
                .unsupported
                .iter()
                .any(|g| g.reason == scope::Reason::Unsupported)
        );
        gap(&u);
    }
}
