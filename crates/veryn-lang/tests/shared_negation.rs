use veryn_core::{evidence::UnknownCause, id::RepoPath, ir::*};
use veryn_lang::{
    shared::lower::{Lowered, lower},
    universal::Grammar::{self, *},
};
const BASE: [Grammar; 4] = [Typescript, Tsx, Python, Javascript];

fn unit(g: Grammar, stmt: &str) -> Lowered {
    let src = if g == Python {
        format!("def f(ws):\n {stmt}")
    } else {
        format!("function f(ws){{ {stmt} }}")
    };
    lower(g, &RepoPath::new("src/demo").unwrap(), src.as_bytes()).unwrap()
}

fn guard(g: Grammar, test: &str) -> String {
    if g == Python {
        format!("if {test}: return\n sink(ws)")
    } else {
        format!("if ({test}) return; sink(ws);")
    }
}

fn gap(g: Grammar, stmt: &str, col: usize) {
    let u = unit(g, stmt);
    let [err] = u.gaps.as_slice() else {
        panic!("{g:?} {stmt} {:?}", u.gaps)
    };
    assert_eq!(err.cause, UnknownCause::UnsupportedConstruct);
    let ops = &u.inventory.mapped.operations;
    // A rejected operator token alone can have the same location as its
    // parent. The unary production itself must stay unsupported.
    assert!(
        !ops.iter().any(|op| matches!(
            op.kind,
            veryn_lang::shared::Kind::Not | veryn_lang::shared::Kind::Subscript
        )),
        "{g:?} {stmt}"
    );
    assert_eq!(
        (err.location.line, err.location.column),
        (if g == Python { 2 } else { 1 }, col),
        "{g:?} {stmt}"
    );
    assert!(!u.bodies.iter().any(|b| b.owner == Some(0)));
}

fn edges(g: Grammar, test: &str, true_reaches_sink: bool) {
    let u = unit(g, &guard(g, test));
    assert!(u.gaps.is_empty(), "{g:?} {test} {:?}", u.gaps);
    let ir = &u.bodies.iter().find(|b| b.owner == Some(0)).unwrap().ir;
    let first = ir.block(ir.entry()).unwrap();
    let Some(Instr::Call { dst, site, .. }) = first.instrs().last() else {
        panic!("{first:?}")
    };
    assert_eq!(site.callee_hint(), "check");
    let Terminator::Branch { cond, then_, else_ } = first.terminator() else {
        panic!("{first:?}")
    };
    assert_eq!(*cond, Operand::Local(*dst));
    let calls = |mut id: BlockId| {
        let mut names = Vec::new();
        for _ in 0..ir.blocks().len() {
            let b = ir.block(id).unwrap();
            for i in b.instrs() {
                if let Instr::Call { site, .. } = i {
                    names.push(site.callee_hint());
                }
            }
            match b.terminator() {
                Terminator::Goto(next) => id = *next,
                Terminator::Return(None) => return names,
                t => panic!("unexpected terminator {t:?}"),
            }
        }
        panic!("cycle")
    };
    let (sink, ret) = if true_reaches_sink {
        (then_, else_)
    } else {
        (else_, then_)
    };
    assert_eq!(calls(*sink), ["sink"]);
    assert!(calls(*ret).is_empty());
}

#[test]
fn non_negated_guard_edges() {
    for g in BASE {
        edges(g, "check(ws)", false);
    }
}
#[test]
fn negation_operator_dispatch_is_exact() {
    for g in BASE {
        for op in ["-", "~", "typeof "] {
            if g == Python && op == "typeof " {
                continue;
            }
            gap(
                g,
                &guard(g, &format!("{op}check(ws)")),
                if g == Python { 5 } else { 21 },
            );
        }
    }
}
#[test]
fn value_position_negation_unchanged() {
    for g in BASE {
        for (ts, tc, py, pc) in [
            ("let ok=!check(ws);", 24, "ok=not check(ws)", 5),
            ("return !check(ws);", 24, "return not check(ws)", 9),
            ("use(!ws);", 21, "use(not ws)", 6),
            (
                "if(check(!ws)) return; sink(ws);",
                26,
                "if check(not ws): return\n sink(ws)",
                11,
            ),
            (
                "return ws && !check(ws);",
                30,
                "return ws and not check(ws)",
                16,
            ),
        ] {
            if g == Python {
                gap(g, py, pc)
            } else if g != Javascript || !ts.contains("&&") {
                gap(g, ts, tc)
            }
        }
    }
}
#[test]
fn unprotected_subscript_unchanged() {
    gap(Python, "if ws[0]: return\n sink(ws)", 7);
}
#[test]
fn protected_not_unchanged() {
    let u = unit(
        Python,
        "try:\n  if not check(ws): return\n except: return\n sink(ws)",
    );
    assert!(u.gaps.is_empty());
    let ir = &u.bodies.iter().find(|b| b.owner == Some(0)).unwrap().ir;
    assert!(matches!(
        ir.block(ir.entry()).unwrap().terminator(),
        Terminator::Region { .. }
    ));
    assert_eq!(
        ir.blocks()
            .iter()
            .filter(|b| matches!(b.terminator(), Terminator::Branch { .. }))
            .count(),
        2
    );
    for g in [Typescript, Tsx] {
        gap(
            g,
            "try {if (!check(ws)) return;} catch {return;} sink(ws);",
            17,
        );
    }
}

#[test]
fn negation_inverts_branch_edges() {
    for g in BASE {
        edges(
            g,
            if g == Python {
                "not check(ws)"
            } else {
                "!check(ws)"
            },
            true,
        );
    }
}
#[test]
fn double_negation_swaps_twice() {
    for g in BASE {
        edges(
            g,
            if g == Python {
                "not not check(ws)"
            } else {
                "!!check(ws)"
            },
            false,
        );
    }
}

// Trace only boolean calls and copies in these acyclic examples. In particular,
// check that a bypassed right operand is never evaluated.
fn trace(g: Grammar, stmt: &str, a: bool, b: bool) -> Vec<String> {
    let l = unit(g, stmt);
    assert!(l.gaps.is_empty(), "{g:?} {stmt} {:?}", l.gaps);
    let ir = &l.bodies.iter().find(|b| b.owner == Some(0)).unwrap().ir;
    let mut block = ir.entry();
    let mut calls = Vec::new();
    let mut values = std::collections::BTreeMap::new();
    let read = |values: &std::collections::BTreeMap<LocalId, bool>, op: &Operand| match op {
        Operand::Local(id) => values[id],
        Operand::Const(ConstValue::Bool(v)) => *v,
        _ => panic!("{op:?}"),
    };
    for _ in 0..ir.blocks().len() {
        let current = ir.block(block).unwrap();
        for instr in current.instrs() {
            let (dst, v) = match instr {
                Instr::Call { dst, site, .. } => {
                    calls.push(site.callee_hint().to_owned());
                    (
                        dst,
                        match site.callee_hint() {
                            "a" => a,
                            "b" => b,
                            "sink" => true,
                            n => panic!("{n}"),
                        },
                    )
                }
                Instr::Assign { dst, src } => (dst, read(&values, src)),
                _ => panic!("{instr:?}"),
            };
            values.insert(*dst, v);
        }
        block = match current.terminator() {
            Terminator::Return(_) => return calls,
            Terminator::Goto(next) => *next,
            Terminator::Branch { cond, then_, else_ } => {
                if read(&values, cond) {
                    *then_
                } else {
                    *else_
                }
            }
            other => panic!("{other:?}"),
        };
    }
    panic!("cycle")
}

#[test]
fn negated_conjunction_follows_split() {
    for g in [Typescript, Tsx, Python] {
        for a in [false, true] {
            for b in [false, true] {
                for (ts, py, right, reaches) in [
                    ("!(a() && b())", "not (a() and b())", a, a && b),
                    ("!a() || !b()", "not a() or not b()", a, a && b),
                    ("a() && !b()", "a() and not b()", a, !a || b),
                    ("!(a() || b())", "not (a() or b())", !a, a || b),
                ] {
                    let stmt =
                        guard(g, if g == Python { py } else { ts }).replace("sink(ws)", "sink()");
                    let mut expected = vec!["a"];
                    if right {
                        expected.push("b")
                    }
                    if reaches {
                        expected.push("sink")
                    }
                    assert_eq!(trace(g, &stmt, a, b), expected, "{g:?} {stmt} {a} {b}");
                }
            }
        }
    }
}

#[test]
fn loop_and_ternary_conditions_swap() {
    for g in [Typescript, Tsx, Python] {
        for (ts, py) in [
            (
                "while(!a()){return;} sink();",
                "while not a(): return\n sink()",
            ),
            (
                "return !a()?b():sink();",
                "return b() if not a() else sink()",
            ),
        ] {
            let stmt = if g == Python { py } else { ts };
            assert_eq!(trace(g, stmt, true, false), ["a", "sink"]);
            let expected = if ts.starts_with("while") {
                vec!["a"]
            } else {
                vec!["a", "b"]
            };
            assert_eq!(trace(g, stmt, false, false), expected);
        }
    }
}

#[test]
fn parentheses_and_comments_preserve_polarity() {
    for g in [Typescript, Tsx, Javascript] {
        edges(g, "(! /* operand */ (check(ws)))", true);
    }
    edges(Python, "(not (check(ws)))", true);
}

#[test]
fn negation_does_not_spread_to_nested_values() {
    for g in [Typescript, Tsx, Python] {
        for (ts, py) in [
            ("if (!a(!ws)) return;", "if not a(not ws): return"),
            (
                "if (a() ? !ws : ws) return;",
                "if (not ws if a() else ws): return",
            ),
            ("return a() || !ws;", "return a() or not ws"),
        ] {
            let stmt = if g == Python { py } else { ts };
            let u = unit(g, stmt);
            let [err] = u.gaps.as_slice() else {
                panic!("{g:?} {stmt} {:?}", u.gaps)
            };
            let offset = stmt
                .rfind(if g == Python { "not ws" } else { "!ws" })
                .unwrap();
            assert_eq!(
                (err.cause, err.location.line, err.location.column),
                (
                    UnknownCause::UnsupportedConstruct,
                    if g == Python { 2 } else { 1 },
                    offset + if g == Python { 2 } else { 17 }
                ),
                "{g:?} {stmt}"
            );
        }
    }
}
