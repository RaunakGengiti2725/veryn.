use super::*;

fn each(code: &str, check: impl Fn(&Body)) {
    for g in [Typescript, Tsx] {
        let u = unit(g, code, "");
        let b = u
            .bodies
            .iter()
            .find(|b| b.owner == Some(0))
            .unwrap_or_else(|| panic!("{g:?} {code} {:?}", u.gaps));
        for (n, entry) in u.sites.iter().enumerate() {
            let (owner, r) = entry.expect("reachable call");
            assert!(
                matches!(&u.bodies[owner].ir.blocks()[r.block.index()].instrs()[r.index as usize],Instr::Call{site,..} if site==&u.inventory.mapped.index.calls[n].key)
            );
        }
        check(b);
    }
}

fn expr(source: &str, check: impl Fn(&Body)) {
    each(&format!("function run(a,x,u,f){{return {source};}}"), check);
}

// Traverse in semantic successor order. Record observable operations and
// check that each branch consumes the immediately preceding pure test.
fn paths(b: &Body) -> Vec<String> {
    let mut pending = vec![(b.ir.entry(), String::new())];
    let mut paths = vec![];
    while let Some((id, mut trace)) = pending.pop() {
        let block = b.ir.block(id).unwrap();
        for instr in block.instrs() {
            match instr {
                Instr::Call { site, .. } => trace.push_str(&format!(" {}()", site.callee_hint())),
                Instr::FieldRead { field, .. } => trace.push_str(&format!(" .{}", field.as_str())),
                Instr::IsNullish { .. } => trace.push_str(" ?"),
                Instr::Assign {
                    src: Operand::Const(ConstValue::Undefined),
                    ..
                } => trace.push_str(" undefined"),
                Instr::Assign { .. } | Instr::Unsupported { .. } => {}
                _ => panic!("{instr:?}"),
            }
        }
        match block.terminator() {
            Terminator::Branch {
                cond: Operand::Local(c),
                then_,
                else_,
            } => {
                assert!(matches!(block.instrs().last(),Some(Instr::IsNullish{dst,..}) if dst==c));
                pending.push((*else_, trace.clone()));
                pending.push((*then_, trace));
            }
            Terminator::Goto(next) => pending.push((*next, trace)),
            Terminator::Return(_) => paths.push(trace),
            t => panic!("{t:?}"),
        }
    }
    paths
}

pub(super) fn check_diamond(b: &Body) {
    let [entry, yes, no, join] = b.ir.blocks() else {
        panic!()
    };
    let Some(Instr::IsNullish { dst, src }) = entry.instrs().last() else {
        panic!()
    };
    assert!(
        matches!(entry.terminator(),Terminator::Branch{cond:Operand::Local(c),then_,else_} if c==dst && then_.index()==1 && else_.index()==2)
    );
    let Terminator::Return(Some(Operand::Local(result))) = join.terminator() else {
        panic!()
    };
    assert!(matches!(no.instrs(),[Instr::Assign{dst,src:x}] if dst==result && x==src));
    assert!(
        matches!(yes.instrs(),[..,Instr::Call{dst,..},Instr::Assign{dst:d,src:Operand::Local(x)}] if d==result && dst==x)
    );
}

#[test]
fn nullish_diamond() {
    each("function f(a,d){return a ?? check(d);}", |b| {
        check_diamond(b);
        assert!(
            matches!(b.ir.blocks()[0].instrs(),[Instr::Assign{dst,src:Operand::Local(a)},Instr::IsNullish{src:Operand::Local(x),..}]if a.index()==0 && dst==x)
        );
        assert_eq!(paths(b), [" ? check()", " ?"]);
    });
}

#[test]
fn nullish_no_fold() {
    each("function f(){return 0 ?? compute();}", |b| {
        check_diamond(b);
        assert_eq!(paths(b), [" ? compute()", " ?"]);
    });
}

#[test]
fn nullish_left_once() {
    each("function f(){return g() ?? h();}", |b| {
        check_diamond(b);
        assert_eq!(paths(b), [" g() ? h()", " g() ?"]);
    });
}

#[test]
fn optional_member() {
    each("function f(a){return a?.b;}", |b| {
        assert_eq!(paths(b), [" ? undefined", " ? .b"]);
        let [_, skip, read, join] = b.ir.blocks() else {
            panic!()
        };
        let Terminator::Return(Some(Operand::Local(r))) = join.terminator() else {
            panic!()
        };
        assert!(
            matches!(skip.instrs(),[Instr::Assign{dst,src:Operand::Const(ConstValue::Undefined)}] if dst==r)
        );
        assert!(
            matches!(read.instrs(),[Instr::FieldRead{dst,..},Instr::Assign{dst:d,src:Operand::Local(v)}] if v==dst && d==r)
        );
    });
}

fn calls(b: &Body) -> Vec<&Callee> {
    b.ir.blocks()
        .iter()
        .flat_map(|bb| bb.instrs())
        .filter_map(|i| {
            if let Instr::Call { callee, .. } = i {
                Some(callee)
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn optional_calls() {
    for (s, full) in [
        ("f?.(x)", " ? f()"),
        ("a?.b(x)", " ? b()"),
        ("a.b?.(x)", " .b ? b()"),
    ] {
        expr(s, |b| {
            assert_eq!(
                paths(b),
                [
                    if s == "a.b?.(x)" {
                        " .b ? undefined"
                    } else {
                        " ? undefined"
                    },
                    full
                ]
            );
            let Instr::Assign { dst, .. } = &b.ir.blocks()[0].instrs()[0] else {
                panic!()
            };
            if s == "f?.(x)" {
                assert_eq!(calls(b), [&Callee::Dynamic(Operand::Local(*dst))]);
            } else {
                assert_eq!(
                    calls(b),
                    [&Callee::Opaque {
                        reason: OpaqueReason::MethodOnValue,
                        name: "b".into(),
                        receiver: Some(Operand::Local(*dst))
                    }]
                );
            }
        });
    }
    for (s, pre) in [("a?.save(go())", ""), ("a.save?.(go())", " .save")] {
        expr(s, |b| {
            assert_eq!(
                paths(b),
                [format!("{pre} ? undefined"), format!("{pre} ? go() save()")]
            )
        });
    }
}

#[test]
fn optional_chain_extent() {
    for (s, full) in [
        ("a?.b.check(u)", " ? .b check()"),
        ("a?.b.c.check(u)", " ? .b .c check()"),
        ("a?.b(x).check(u)", " ? b() check()"),
        ("a?.b.check(g(u))", " ? .b g() check()"),
    ] {
        expr(s, |b| assert_eq!(paths(b), [" ? undefined", full]));
    }
    expr("a?.b?.(g(u))", |b| {
        assert_eq!(
            paths(b),
            [" ? undefined", " ? .b ? undefined", " ? .b ? g() b()"]
        );
    });
    expr("a?.b(g(x?.y))", |b| {
        assert_eq!(
            paths(b),
            [" ? undefined", " ? ? undefined g() b()", " ? ? .y g() b()"]
        );
    });
    expr("a?.b?.check(u)", |b| {
        assert_eq!(
            paths(b),
            [" ? undefined", " ? .b ? undefined", " ? .b ? check()"]
        )
    });
}

#[test]
fn optional_chain_paren_break() {
    expr("(a?.b).check(u)", |b| {
        assert_eq!(paths(b), [" ? undefined check()", " ? .b check()"])
    });
}

#[test]
fn optional_chain_non_null() {
    expr("a?.b!.check(u)", |b| {
        assert_eq!(paths(b), [" ? undefined", " ? .b check()"])
    });
}

#[test]
fn optional_in_argument() {
    expr("g(a?.b)", |b| {
        assert_eq!(paths(b), [" ? undefined g()", " ? .b g()"])
    });
}

#[test]
fn optional_import_callee() {
    for (binding, call) in [("{check}", "check?.(u)"), ("* as auth", "auth?.check(u)")] {
        each(
            &format!("import {binding} from './auth'; export function f(u){{ {call}; }}"),
            |b| {
                assert_eq!(calls(b), [&import("./auth", "check", &[])]);
                assert_eq!(paths(b), [" ? undefined", " ? check()"]);
                assert!(
                    matches!(b.ir.blocks()[0].instrs(),[Instr::Unsupported{dst:Some(d),reason:UnsupportedReason::Expression,operands},Instr::IsNullish{src:Operand::Local(v),..}] if operands.is_empty() && d==v)
                );
            },
        );
    }
    each(
        "import * as auth from './auth'; function f(u){auth?.check?.(u);}",
        |b| {
            assert_eq!(calls(b), [&import("./auth", "check", &[])]);
            assert_eq!(paths(b), [" ? undefined", " ? ? undefined", " ? ? check()"]);
        },
    );
    each(
        "import {check} from './auth'; function f(u){check?.(g(u));}",
        |b| {
            assert_eq!(paths(b), [" ? undefined", " ? g() check()"]);
            assert_eq!(calls(b)[1], &import("./auth", "check", &[]));
        },
    );
}

#[test]
fn joined_callee_is_dynamic() {
    for source in [
        "import {requirePublisher} from './auth'; function f(fallback,user,doc){(requirePublisher ?? fallback)(user,doc);}",
        "function f(a,x){(a?.b)(x);}",
    ] {
        each(source, |b| {
            let [Callee::Dynamic(Operand::Local(id))] = calls(b)[..] else {
                panic!("{:?}", calls(b))
            };
            for arm in &b.ir.blocks()[1..3] {
                assert!(matches!(arm.instrs().last(),Some(Instr::Assign{dst,..}) if dst==id));
            }
            assert!(matches!(
                b.ir.blocks()[3].instrs().last(),
                Some(Instr::Call { .. })
            ));
        });
    }
}

#[test]
fn optional_gaps() {
    for g in [Typescript, Tsx] {
        for s in [
            "a?.[k]",
            "missing?.(x)",
            "delete a?.b",
            "x += v",
            "x **= v",
            "a[k] ??= v",
            "a?.b(await g())",
        ] {
            branches::gap(&unit(g, &format!("function f(a,k,x,v){{{s};}}"), ""));
        }
    }
    let u = unit(Kotlin, "a?.b()", "");
    // Kotlin is active with its legacy-admitted table; the safe call still
    // leaves the mapping incomplete and no body lowers.
    assert_eq!(
        u.inventory.mapped.mapping_version,
        Some(veryn_lang::shared::VERSION)
    );
    assert!(!u.inventory.mapped.complete && u.bodies.is_empty());
}

#[test]
fn nullish_python_unchanged() {
    let u = unit(Python, "", "def f(a,b):\n return a or b");
    let b = branches::graph(&u, &[&[2, 1], &[3], &[3], &[]], &[]);
    assert!(matches!(b.ir.blocks()[0].instrs(), [Instr::Assign { .. }]));
    assert!(
        matches!(b.ir.blocks()[1].instrs(),[Instr::Assign{src:Operand::Local(src),..},Instr::Assign{..}] if src.index()==1)
    );
}
