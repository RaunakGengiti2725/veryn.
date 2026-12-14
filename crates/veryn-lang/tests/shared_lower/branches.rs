use super::*;
use std::collections::BTreeMap;
use veryn_lang::shared::Role;

pub(super) fn graph<'a>(u: &'a Lowered, edges: &[&[usize]], sites: &[(usize, u32)]) -> &'a Body {
    let b = u
        .bodies
        .iter()
        .find(|b| b.owner == Some(0))
        .unwrap_or_else(|| panic!("{:?}", u.gaps));
    let ir = &b.ir;
    assert_eq!(ir.blocks().len(), edges.len());
    assert_eq!(ir.entry().index(), 0);
    let mut pred = vec![vec![]; edges.len()];
    let mut points = 0;
    for id in ir.block_ids() {
        let block = ir.block(id).unwrap();
        let term = block.terminator();
        let successors = term.successors();
        assert_eq!(
            successors.iter().map(|s| s.index()).collect::<Vec<_>>(),
            edges[id.index()]
        );
        assert!(matches!(
            (term, successors.len()),
            (Terminator::Branch { .. }, 2) | (Terminator::Goto(_), 1) | (Terminator::Return(_), 0)
        ));
        for s in successors {
            pred[s.index()].push(id.index());
        }
        let src = &b.locations[&Point::Terminator(id)];
        if matches!(term, Terminator::Branch { .. }) {
            assert!(matches!(
                u.inventory.mapped.operations[src.operation].role,
                Role::Test | Role::Left
            ));
        }
        points += 1;
        for (index, instr) in block.instrs().iter().enumerate() {
            let r = InstrRef {
                block: id,
                index: index as u32,
            };
            let op = &u.inventory.mapped.operations[b.locations[&Point::Instr(r)].operation];
            if let Instr::Call { site, .. } = instr {
                let n = op.call.unwrap();
                assert_eq!(site, &u.inventory.mapped.index.calls[n].key);
                assert_eq!(u.sites[n].unwrap().1, r);
            }
            points += 1;
        }
    }
    assert_eq!(points, b.locations.len());
    for src in b.locations.values() {
        assert_eq!(
            src.location,
            u.inventory.mapped.operations[src.operation].location
        );
    }
    for (id, p) in pred.iter().enumerate() {
        assert_eq!(
            p,
            &edges
                .iter()
                .enumerate()
                .filter_map(|(n, e)| e.contains(&id).then_some(n))
                .collect::<Vec<_>>()
        );
    }
    assert_eq!(
        u.sites
            .iter()
            .flatten()
            .map(|(i, r)| {
                assert_eq!(u.bodies[*i].owner, Some(0));
                (r.block.index(), r.index)
            })
            .collect::<Vec<_>>(),
        sites
    );
    b
}

fn arms(g: Grammar) -> (usize, usize) {
    if g == Python { (2, 1) } else { (1, 2) }
}
fn diamond<'a>(g: Grammar, u: &'a Lowered, sites: &[(usize, u32)]) -> &'a Body {
    let (a, b) = arms(g);
    graph(u, &[&[a, b], &[3], &[3], &[]], sites)
}

// Interpret both successors independently, tracking where the returned
// value came from. Follow semantic successor order irrespective of block ids.
fn paths(b: &Body) -> Vec<(Vec<usize>, String)> {
    let mut todo = vec![(b.ir.entry(), BTreeMap::new(), vec![])];
    let mut paths = vec![];
    while let Some((id, mut values, mut calls)) = todo.pop() {
        let block = b.ir.block(id).unwrap();
        let read = |values: &BTreeMap<LocalId, String>, v: &Operand| match v {
            Operand::Local(l) => values
                .get(l)
                .cloned()
                .unwrap_or_else(|| format!("p{}", l.index())),
            Operand::Const(ConstValue::Num(n)) => n.clone(),
            _ => panic!("{v:?}"),
        };
        for instr in block.instrs() {
            match instr {
                Instr::Assign { dst, src } => {
                    values.insert(*dst, read(&values, src));
                }
                Instr::Call { dst, .. } => {
                    calls.push(id.index());
                    values.insert(*dst, format!("call{}", id.index()));
                }
                _ => panic!("{instr:?}"),
            }
        }
        if let Terminator::Return(Some(v)) = block.terminator() {
            paths.push((calls, read(&values, v)));
            continue;
        }
        for next in block.terminator().successors().into_iter().rev() {
            todo.push((next, values.clone(), calls.clone()));
        }
    }
    paths
}
pub(super) fn gap(u: &Lowered) {
    assert!(u.gaps.iter().any(|g| g.owner == Some(0)));
    let g = u.gaps.iter().find(|g| g.owner == Some(0)).unwrap();
    assert_eq!(g.cause, UnknownCause::UnsupportedConstruct);
    assert_eq!(
        g.location,
        u.inventory.mapped.operations[g.operation.unwrap()].location
    );
    assert!(u.bodies.iter().all(|b| b.owner != Some(0)));
    assert!(u.sites.iter().all(Option::is_none));
}
#[test]
fn lower_branch_cfg() {
    for g in ALL {
        let u = unit(
            g,
            "function f(c){if(c){red();}else if(blue()){green();}else{grey();} end();}",
            "def f(c):\n if c: red()\n elif blue(): green()\n else: grey()\n end()",
        );
        let (a, b) = arms(g);
        let mut e: Vec<&[usize]> = vec![&[]; 7];
        let entry = [a, b];
        let nested = [a + 2, b + 2];
        e[0] = &entry;
        e[a] = &[6];
        e[b] = &nested;
        e[3] = &[5];
        e[4] = &[5];
        e[5] = &[6];
        graph(&u, &e, &[(a, 0), (b, 0), (a + 2, 0), (b + 2, 0), (6, 0)]);
    }
}
#[test]
fn lower_branch_short_circuit() {
    for g in ALL {
        let (a, b) = arms(g);
        for (ts, py, rhs) in [("&&", "and", a), ("||", "or", b)] {
            let u = unit(
                g,
                &format!("function f(){{return label() {ts} compute();}}"),
                &format!("def f():\n return label() {py} compute()"),
            );
            let body = diamond(g, &u, &[(0, 0), (rhs, 0)]);
            let outcomes = paths(body);
            assert_eq!(
                outcomes,
                [a, b].map(|id| if id == rhs {
                    (vec![0, id], format!("call{id}"))
                } else {
                    (vec![0], "call0".into())
                })
            );
        }
        let nested = unit(
            g,
            "function f(c){return c && (label() || compute());}",
            "def f(c):\n return c and (label() or compute())",
        );
        let entry = [a, b];
        let inner = [a + 2, b + 2];
        let mut edges: Vec<&[usize]> = vec![&[]; 7];
        edges[0] = &entry;
        edges[a] = &inner;
        edges[b] = &[6];
        edges[3] = &[5];
        edges[4] = &[5];
        edges[5] = &[6];
        let body = graph(&nested, &edges, &[(a, 0), (b + 2, 0)]);
        assert_eq!(
            paths(body),
            [
                (vec![a], format!("call{a}")),
                (vec![a, b + 2], format!("call{}", b + 2)),
                (vec![], "p0".into())
            ]
        );
        if g != Python {
            super::logical::diamond(g, "function f(a,d){return a ??= check(d);}", "??=");
            super::logical::located(g, "function f(a,d){return a += check(d);}", 25);
            for expr in ["0 ?? compute()", "a ?? check(d)"] {
                let code = format!("function f(a,d){{return {expr};}}");
                let u = unit(g, &code, "");
                let lowered = diamond(g, &u, &[(a, u32::from(expr.starts_with('a')))]);
                super::nullish::check_diamond(lowered);
                diamond(
                    g,
                    &unit(g, &code.replace("??", "||"), ""),
                    &[(b, u32::from(expr.starts_with('a')))],
                );
            }
        }
    }
}
#[test]
fn lower_branch_conditional_expr() {
    for g in ALL {
        let u = unit(
            g,
            "function f(){return pick()?red():blue();}",
            "def f():\n return red() if pick() else blue()",
        );
        let (a, b) = arms(g);
        let sites = if g == Python {
            [(a, 0), (0, 0), (b, 0)]
        } else {
            [(0, 0), (a, 0), (b, 0)]
        };
        let body = diamond(g, &u, &sites);
        assert_eq!(
            paths(body),
            [a, b].map(|id| (vec![0, id], format!("call{id}")))
        );
    }
}
#[test]
fn lower_branch_early_return() {
    for g in ALL {
        let u = unit(
            g,
            "function f(c){if(c)return first();return last();}",
            "def f(c):\n if c: return first()\n return last()",
        );
        let (a, b) = arms(g);
        let mut e: Vec<&[usize]> = vec![&[]; 4];
        let entry = [a, b];
        e[0] = &entry;
        e[b] = &[3];
        graph(&u, &e, &[(a, 0), (3, 0)]);
    }
}
#[test]
fn lower_branch_rebind() {
    for g in ALL {
        let u = unit(
            g,
            "function f(c,x){if(c){x=7;}else{x=x;}return x;}",
            "def f(c,x):\n if c: x=7\n else: x=x\n return x",
        );
        if g == Python {
            // Rule 5: the conditional assignment is a lexical gap confined to
            // f, so f stops there. Python has no gap-free form of it.
            stopped(&u, 0, (2, 8));
            continue;
        }
        assert_eq!(
            paths(diamond(g, &u, &[])),
            [(vec![], "7".into()), (vec![], "p1".into())]
        );
    }
}
#[test]
fn lower_branch_unreachable() {
    for g in ALL {
        let u = unit(
            g,
            "function f(c){if(c){return red();grey();}else{return blue();}pink();}",
            "def f(c):\n if c:\n  return red()\n  grey()\n else: return blue()\n pink()",
        );
        let (a, b) = arms(g);
        graph(&u, &[&[a, b], &[], &[]], &[(a, 0), (b, 0)]);
        assert_eq!(
            u.sites.iter().map(Option::is_some).collect::<Vec<_>>(),
            [true, false, true, false]
        );
    }
}
#[test]
fn lower_branch_definite_init() {
    for g in ALL {
        gap(&unit(
            g,
            "function f(c){let x;if(c){x=1;}else{return x;}return x;}",
            "def f(c):\n if c: x=1\n else: return x\n return x",
        ));
        for (ts, py) in [
            ("if(c){x=1;}", "if c: x=1"),
            ("if(c){c=0;}else{x=1;}", "if c: c=0\n else: x=1"),
        ] {
            let u = unit(
                g,
                &format!("function f(c){{let x;{ts}return x;}}"),
                &format!("def f(c):\n {py}\n return x"),
            );
            gap(&u);
            assert_eq!(
                u.inventory.mapped.operations[u
                    .gaps
                    .iter()
                    .find(|g| g.owner == Some(0))
                    .unwrap()
                    .operation
                    .unwrap()]
                .role,
                Role::Value
            );
        }
        let u = unit(
            g,
            "function f(c){let x;if(c){x=1;}else{x=2;}return x;}",
            "def f(c):\n if c: x=1\n else: x=2\n return x",
        );
        if g == Python {
            // Rule 5: the conditional assignment stops f (no gap-free form).
            stopped(&u, 0, (2, 8));
        } else {
            assert_eq!(
                paths(diamond(g, &u, &[])),
                [(vec![], "1".into()), (vec![], "2".into())]
            );
        }
        let u = unit(
            g,
            "function f(c){let x;if(c){return 1;}else{x=2;}return x;}",
            "def f(c):\n if c: return 1\n else: x=2\n return x",
        );
        if g == Python {
            // Rule 5: the conditional assignment stops f (no gap-free form).
            stopped(&u, 0, (3, 8));
            continue;
        }
        let (a, b) = arms(g);
        let mut e: Vec<&[usize]> = vec![&[]; 4];
        let entry = [a, b];
        e[0] = &entry;
        e[b] = &[3];
        assert_eq!(
            paths(graph(&u, &e, &[])),
            [(vec![], "1".into()), (vec![], "2".into())]
        );
    }
}
#[test]
fn lower_branch_gaps() {
    for g in ALL {
        let u = unit(
            g,
            "function f(c){if(c){while(c){compute();}}}",
            "def f(c):\n if c:\n  while c: compute()",
        );
        let (a, b) = arms(g);
        let entry = [a, b];
        let mut e: Vec<&[usize]> = vec![&[]; 7];
        e[0] = &entry;
        e[a] = &[3];
        e[b] = &[6];
        e[3] = &[4, 5];
        e[4] = &[3];
        e[5] = &[6];
        graph(&u, &e, &[(4, 0)]);
        gap(&unit(
            g,
            "function f(c){if(c){do{compute();}while(c);}}",
            "def f(c):\n if c:\n  while c: compute()\n  else: return 1",
        ));
        gap(&unit(
            g,
            "function f(c){if(c){eval('x');}else{label();}}",
            "def f(c):\n if c: eval('x')\n else: label()",
        ));
        if g != Python {
            for src in [
                "function f(c){if(c){let x=1;}return x;}",
                "function f(c){if(c){let c=1;}}",
                "function f(c){{const x=2;}x=1;}",
            ] {
                gap(&unit(g, src, ""))
            }
        }
    }
}
