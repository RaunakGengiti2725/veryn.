#[path = "shared_lower/export_forms.rs"]
mod export_forms;
use veryn_core::{evidence::UnknownCause, id::RepoPath, ir::*};
use veryn_lang::{
    shared::{lower::*, scope},
    universal::Grammar::{self, *},
};

#[path = "shared_lower/branches.rs"]
mod branches;
#[path = "shared_lower/exports.rs"]
mod exports;
#[path = "shared_lower/failures.rs"]
mod failures;
#[path = "shared_lower/logical.rs"]
mod logical;
#[path = "shared_lower/loops.rs"]
mod loops;
#[path = "shared_lower/nullish.rs"]
mod nullish;
#[path = "shared_lower/provenance.rs"]
mod provenance;
use provenance::{import, resolved};
const ALL: [Grammar; 3] = [Typescript, Tsx, Python];
fn unit(g: Grammar, ts: &str, py: &str) -> Lowered {
    let bytes = if g == Python { py } else { ts }.as_bytes();
    let path = RepoPath::new("src/demo").unwrap();
    let u = lower(g, &path, bytes).unwrap();
    // D722: lowering may re-key a call to the name of its import binding. The
    // inventory must still equal the scope inventory, except that a re-keyed
    // call keeps its function and kind, and its lowered site has an import
    // callee whose selected name equals the new hint.
    let mut expect = scope::resolve(g, &path, bytes).unwrap();
    let (got, want) = (
        &u.inventory.mapped.index.calls,
        &mut expect.mapped.index.calls,
    );
    assert_eq!(got.len(), want.len());
    for (i, (c, w)) in got.iter().zip(want.iter_mut()).enumerate() {
        if c.key == w.key {
            continue;
        }
        assert_eq!(c.key.function(), w.key.function(), "call {i}");
        assert_eq!(c.key.kind(), w.key.kind(), "call {i}");
        let callee = u.sites[i].and_then(|(b, at)| {
            match u.bodies[b]
                .ir
                .block(at.block)?
                .instrs()
                .get(at.index as usize)
            {
                Some(Instr::Call { callee, .. }) => Some(callee),
                _ => None,
            }
        });
        let Some(Callee::Import {
            imported_name,
            member_path,
            ..
        }) = callee
        else {
            panic!(
                "call {i} re-keyed to {:?} without an import callee: {callee:?}",
                c.key
            );
        };
        let name = member_path
            .last()
            .map_or(imported_name.as_str(), Field::as_str);
        assert_eq!(c.key.callee_hint(), name, "call {i}");
        w.key = c.key.clone();
    }
    let keys: std::collections::BTreeSet<_> = got.iter().map(|c| &c.key).collect();
    assert_eq!(keys.len(), got.len(), "duplicate call keys after re-keying");
    assert_eq!(u.inventory, expect);
    u
}
fn body(u: &Lowered, n: usize) -> &Body {
    let b = u
        .bodies
        .iter()
        .find(|b| b.owner == Some(n))
        .unwrap_or_else(|| panic!("{:?}", u.gaps));
    assert_eq!(b.ir.key(), &u.inventory.mapped.index.definitions[n].key);
    assert_eq!(b.locations.len(), b.ir.blocks()[0].instrs().len() + 1);
    for s in b.locations.values() {
        assert_eq!(
            s.location,
            u.inventory.mapped.operations[s.operation].location
        );
    }
    b
}
/// Rule 5 (confined gap subtree stop): a lexical gap confined to plain
/// function `n` stops `n`, located at the gap, with no body for `n`.
fn stopped(u: &Lowered, n: usize, at: (usize, usize)) {
    assert!(u.bodies.iter().all(|b| b.owner != Some(n)), "{:?}", u.gaps);
    let gap = u
        .gaps
        .iter()
        .find(|g| g.owner == Some(n))
        .unwrap_or_else(|| panic!("{:?}", u.gaps));
    assert_eq!(gap.cause, UnknownCause::UnsupportedConstruct);
    assert_eq!((gap.location.line, gap.location.column), at, "{:?}", u.gaps);
    assert!(
        u.inventory
            .lexical
            .unsupported
            .iter()
            .any(|g| matches!(g.reach, scope::Reach::Owner(_))),
        "{:?}",
        u.inventory.lexical.unsupported
    );
}
#[test]
fn lower_values() {
    for g in ALL {
        let u = unit(
            g,
            "function f(a,b){let label=a; label=b; return label.text;}",
            "def f(a,b):\n label=a\n label=b\n return label.text",
        );
        let ir = &body(&u, 0).ir;
        let block = &ir.blocks()[0];
        let [
            Instr::Assign {
                dst: x,
                src: Operand::Local(a),
            },
            Instr::Assign {
                dst: l,
                src: Operand::Local(y),
            },
            Instr::Assign {
                dst: z,
                src: Operand::Local(b),
            },
            Instr::Assign {
                dst: m,
                src: Operand::Local(w),
            },
            Instr::Assign {
                dst: r,
                src: Operand::Local(n),
            },
            Instr::FieldRead {
                dst,
                obj: Operand::Local(o),
                field,
            },
        ] = block.instrs()
        else {
            panic!("{ir}")
        };
        assert_eq!(ir.params(), &[*a, *b]);
        assert_eq!((x, l, z, m, r), (y, m, w, n, o));
        assert_eq!(field.as_str(), "text");
        assert_eq!(
            block.terminator(),
            &Terminator::Return(Some(Operand::Local(*dst)))
        );
        let u = unit(
            g,
            "function f(){return 'blue';}",
            "def f():\n return 'blue'",
        );
        assert_eq!(
            body(&u, 0).ir.blocks()[0].terminator(),
            &Terminator::Return(Some(Operand::Const(ConstValue::Str("blue".into()))))
        );
    }
}
#[test]
fn lower_order() {
    for g in ALL {
        let u = unit(
            g,
            "function f(){return join(left(1),right(2));}",
            "def f():\n return join(left(1),right(2))",
        );
        let ir = &body(&u, 0).ir;
        let [
            Instr::Call {
                dst: l,
                callee: Callee::Opaque { name: left, .. },
                ..
            },
            Instr::Call {
                dst: r,
                callee: Callee::Opaque { name: right, .. },
                ..
            },
            Instr::Call { args, .. },
        ] = ir.blocks()[0].instrs()
        else {
            panic!("{ir}")
        };
        assert_eq!((left.as_str(), right.as_str()), ("left", "right"));
        assert_eq!(args, &[Operand::Local(*l), Operand::Local(*r)]);
        let receiver = unit(
            g,
            "function f(){palette().paint(mix());}",
            "def f():\n palette().paint(mix())",
        );
        let block = &body(&receiver, 0).ir.blocks()[0];
        let [
            Instr::Call { dst: obj, .. },
            Instr::Call { dst: color, .. },
            Instr::Call {
                callee:
                    Callee::Opaque {
                        receiver: Some(Operand::Local(actual)),
                        name,
                        ..
                    },
                args,
                ..
            },
        ] = block.instrs()
        else {
            panic!("{block:?}")
        };
        assert_eq!(obj, actual);
        assert_eq!(name, "paint");
        assert_eq!(args, &[Operand::Local(*color)]);
        assert_eq!(block.terminator(), &Terminator::Return(None));
        let computed = unit(
            g,
            "function f(){choose()(mix());}",
            "def f():\n choose()(mix())",
        );
        let block = &body(&computed, 0).ir.blocks()[0];
        let [
            Instr::Call { dst: fun, .. },
            Instr::Call { dst: arg, .. },
            Instr::Call {
                callee: Callee::Dynamic(Operand::Local(actual)),
                args,
                ..
            },
        ] = block.instrs()
        else {
            panic!("{block:?}")
        };
        assert_eq!(fun, actual);
        assert_eq!(args, &[Operand::Local(*arg)]);
        if g != Python {
            let u = unit(g, "function f(a,b){join(a,a=b);}", "");
            let ir = &body(&u, 0).ir;
            let [
                Instr::Assign {
                    dst: x,
                    src: Operand::Local(a),
                },
                Instr::Assign { dst: y, .. },
                Instr::Assign { dst: z, .. },
                Instr::Call { args, .. },
            ] = ir.blocks()[0].instrs()
            else {
                panic!("{ir}")
            };
            assert_eq!(a, z);
            assert_ne!(x, z);
            assert_eq!(args, &[Operand::Local(*x), Operand::Local(*y)]);
        }
    }
}
#[test]
fn lower_owners() {
    for g in ALL {
        let u = unit(
            g,
            "function f(){function g(){inner();} return outer(); late();}",
            "def f():\n def g():\n  inner()\n return outer()\n late()",
        );
        for (i, start, name) in [(0, 1, "outer"), (1, 0, "inner")] {
            let ir = &body(&u, i).ir;
            assert!(
                matches!(&ir.blocks()[0].instrs()[start..],[Instr::Call{callee:Callee::Opaque{name:n,..},..}] if n==name)
            );
        }
        assert!(
            matches!(&body(&u,0).ir.blocks()[0].instrs()[0],Instr::Alloc{kind:AllocKind::Closure{func,captures},..} if func.qualified_symbol()=="f::g" && captures.is_empty())
        );
        assert_eq!(u.sites.len(), 3);
        assert_eq!(u.sites.iter().filter(|s| s.is_none()).count(), 1);
        assert!(u.sites[2].is_none());
    }
}
#[test]
fn lower_sites() {
    for g in ALL {
        let a = unit(
            g,
            "function f(){draw(1);draw(2);}",
            "def f():\n draw(1);draw(2)",
        );
        let b = unit(
            g,
            "function other(){} function f(){/*雪*/draw(1);draw(2);}",
            "def other():\n return\ndef f():\n '雪';draw(1);draw(2)",
        );
        assert_ne!(
            a.inventory.mapped.index.calls[0].key,
            a.inventory.mapped.index.calls[1].key
        );
        for (i, c) in b.inventory.mapped.index.calls.iter().enumerate() {
            assert_eq!(a.inventory.mapped.index.calls[i].key, c.key);
            let (n, r) = b.sites[i].unwrap();
            let body = &b.bodies[n];
            let s = &body.locations[&Point::Instr(r)];
            assert_eq!(s.location, c.location);
            let prefix = if g == Python {
                " '雪';"
            } else {
                "function other(){} function f(){/*雪*/"
            };
            assert_eq!(s.location.column, prefix.len() + 1 + i * "draw(1);".len());
            assert_eq!(s.location.line, if g == Python { 4 } else { 1 });
            assert_eq!(b.inventory.mapped.operations[s.operation].call, Some(i));
            assert!(
                matches!(&body.ir.blocks()[0].instrs()[r.index as usize],Instr::Call{site,..} if site==&c.key)
            );
        }
    }
}
#[test]
fn lower_imports() {
    for g in ALL {
        let u = unit(
            g,
            "import {paint as draw} from 'art'; function f(){draw();}",
            "from art import paint as draw\ndef f():\n draw()",
        );
        assert!(u.inventory.lexical.declarations.iter().any(|d| &*d.key.name=="draw" && matches!(&d.origin,scope::Origin::Import{module,item:scope::Import::Named(n)} if &**module=="art" && &**n=="paint")));
        assert_eq!(
            u.inventory.lexical.calls[0].target,
            Err(scope::Reason::Captured)
        );
        resolved(
            &u,
            0,
            Some(0),
            import("art", "paint", &[]),
            if g == Python { (3, 2) } else { (1, 49) },
        );
    }
}

fn call_gap(u: &Lowered, owner: Option<usize>, at: (usize, usize)) {
    let mapped = &u.inventory.mapped;
    let (i, op) = mapped
        .operations
        .iter()
        .enumerate()
        .find(|(_, op)| {
            op.owner == owner && op.call.is_some() && (op.location.line, op.location.column) == at
        })
        .unwrap_or_else(|| panic!("{at:?} {:?}", mapped.index.calls));
    assert_eq!(u.sites[op.call.unwrap()], None);
    assert!(u.bodies.iter().all(|b| b.owner != owner));
    assert!(
        u.gaps.iter().any(|gap| gap.owner == owner
            && gap.operation == Some(i)
            && gap.location == op.location
            && gap.cause == UnknownCause::UnsupportedConstruct),
        "{:?}",
        u.gaps
    );
}

#[test]
fn lower_callee_bindings() {
    for g in ALL {
        let u = unit(g, "function f(u){ print(u); }", "def f(u):\n    print(u)");
        assert!(matches!(body(&u, 0).ir.blocks()[0].instrs().last(),
            Some(Instr::Call { callee: Callee::Opaque { reason: OpaqueReason::UnresolvedGlobal, name, receiver: None }, .. }) if name == "print"));
        let nested = unit(
            g,
            "function f(u){ function check(x){ return x; }\n    check(u); }",
            "def f(u):\n    def check(x):\n        return x\n    check(u)",
        );
        let [
            Instr::Alloc {
                dst,
                kind: AllocKind::Closure { func, captures },
            },
            Instr::Assign {
                dst: tmp,
                src: Operand::Local(src),
            },
            _,
            Instr::Call { .. },
        ] = body(&nested, 0).ir.blocks()[0].instrs()
        else {
            panic!()
        };
        assert_eq!(func.qualified_symbol(), "f::check");
        assert!(captures.is_empty());
        assert_eq!(dst, src);
        resolved(
            &nested,
            0,
            Some(0),
            Callee::Dynamic(Operand::Local(*tmp)),
            (if g == Python { 4 } else { 2 }, 5),
        );
        body(&nested, 1);
        let module = unit(
            g,
            "function check(x){ return x; }\ncheck(1);",
            "def check(x): return x\ncheck(1)",
        );
        resolved(
            &module,
            0,
            None,
            Callee::Local(module.inventory.mapped.index.definitions[0].key.clone()),
            (2, 1),
        );
        let sibling = unit(
            g,
            "function f(u){\n    check(u); }\nfunction check(x){ return x; }",
            "def f(u):\n    check(u)\ndef check(x): return x",
        );
        if g == Python {
            call_gap(&sibling, Some(0), (2, 5));
        } else {
            resolved(
                &sibling,
                0,
                Some(0),
                Callee::Local(sibling.inventory.mapped.index.definitions[1].key.clone()),
                (2, 5),
            );
        }
        let outer = unit(
            g,
            "function outer(check){ function f(u){\n    check(u); } }",
            "def outer(check):\n    def f(u):\n        check(u)",
        );
        assert_eq!(outer.sites, [None]);
        let child = body(&outer, 1);
        assert_eq!(
            child.ir.blocks()[0].terminator(),
            &Terminator::Unknown(UnsupportedReason::Expression)
        );
        let stop = &child.locations[&Point::Terminator(child.ir.entry())];
        assert_eq!(
            (stop.location.line, stop.location.column),
            if g == Python { (3, 9) } else { (2, 5) }
        );
        assert_eq!(
            outer.inventory.mapped.operations[stop.operation].span,
            if g == Python { 40..45 } else { 42..47 }
        );
        if g != Python {
            let dynamic = unit(g, r#"function f(u){ eval("x"); check(u); }"#, "");
            assert_eq!(dynamic.sites, [None, None]);
            assert!(dynamic.bodies.iter().all(|b| b.owner != Some(0)));
            assert!(dynamic.gaps.iter().any(|gap| gap.owner == Some(0)
                && gap.cause == UnknownCause::UnsupportedConstruct
                && (gap.location.line, gap.location.column) == (1, 16)));
        }
        let prefixes: &[&str] = if g == Python {
            &[
                "from art import check",
                "check = 1",
                "class check: pass",
                "from art import *",
                "exec('')",
                "eval('1')",
            ]
        } else {
            &[
                "import { check } from './art';",
                "const check = 1;",
                "var check = 1;",
                "class check {}",
                "declare function check(x: any): void;",
                "eval('1');",
            ]
        };
        for prefix in prefixes {
            let u = unit(
                g,
                &format!("{prefix}\nfunction f(u){{\n    check(u); }}"),
                &format!("{prefix}\ndef f(u):\n    check(u)"),
            );
            if prefix == &prefixes[0] {
                resolved(
                    &u,
                    0,
                    Some(0),
                    import(if g == Python { "art" } else { "./art" }, "check", &[]),
                    (3, 5),
                );
            } else {
                call_gap(&u, Some(0), (3, 5));
            }
        }
    }
}
#[test]
fn lower_gaps() {
    for g in ALL {
        let u = unit(
            g,
            "function f(x){draw();if(x){return 1;} next();} function g(){return 2;}",
            "def f(x):\n draw()\n if x: return 1\n next()\ndef g():\n return 2",
        );
        let b = branches::graph(
            &u,
            if g == Python {
                &[&[2, 1], &[3], &[], &[]]
            } else {
                &[&[1, 2], &[], &[3], &[]]
            },
            &[(0, 0), (3, 0)],
        );
        let entry = b.ir.entry();
        assert!(matches!(
            b.ir.blocks()[0].terminator(),
            Terminator::Branch {
                cond: Operand::Local(_),
                ..
            }
        ));
        assert_eq!(
            u.inventory.mapped.operations[b.locations[&Point::Terminator(entry)].operation].role,
            veryn_lang::shared::Role::Test
        );
        assert!(matches!(
            b.ir.blocks()[if g == Python { 2 } else { 1 }].terminator(),
            Terminator::Return(Some(_))
        ));
        body(&u, 1);
        let u = unit(
            g,
            "function f(x){draw();while(x){next();}} function g(){return 2;}",
            "def f(x):\n draw()\n while x: next()\ndef g():\n return 2",
        );
        branches::graph(&u, loops::SIMPLE, &[(0, 0), (2, 0)]);
        body(&u, 1);
        let u = unit(
            g,
            "function f(x){draw();do{next();}while(x);} function g(){return 2;}",
            "def f(x):\n draw()\n while x: next()\n else: return 1\ndef g():\n return 2",
        );
        let gap = u.gaps.iter().find(|a| a.owner == Some(0)).unwrap();
        assert_eq!(
            (gap.location.line, gap.location.column),
            if g == Python { (3, 2) } else { (1, 22) }
        );
        assert!(u.gaps.iter().any(|a| a.owner == Some(0)
            && a.operation.is_some()
            && a.cause == UnknownCause::UnsupportedConstruct));
        assert!(u.bodies.iter().all(|b| b.owner != Some(0)));
        assert_eq!(u.sites, [None, None]);
        body(&u, 1);
        let unresolved = unit(
            g,
            "function f(){return absent;}",
            "def f():\n return absent",
        );
        assert!(unresolved.gaps.iter().any(|gap| gap.owner == Some(0)));
        let early = unit(g, "function f(){x=1;let x=2;}", "def f():\n show(x)\n x=2");
        assert!(early.gaps.iter().any(|gap| gap.owner == Some(0)));
        if g != Python {
            let dynamic = unit(g, "function f(){import('colors');show();}", "");
            assert_eq!(dynamic.unindexed.len(), 1);
            assert_eq!(dynamic.sites, [None]);
            assert!(dynamic.gaps.iter().any(|gap| gap.owner == Some(0)));
        }
    }
}
#[test]
fn lower_limits() {
    for g in ALL {
        for count in [MAX_INSTRUCTIONS, MAX_INSTRUCTIONS + 1] {
            let u = unit(
                g,
                &format!(
                    "function f(){{{}}} function g(){{return 1;}}",
                    "go();".repeat(count)
                ),
                &format!("def f():\n{}def g():\n return 1", " go()\n".repeat(count)),
            );
            body(&u, 1);
            assert_eq!(u.sites.len(), count);
            if count == MAX_INSTRUCTIONS {
                assert_eq!(body(&u, 0).ir.blocks()[0].instrs().len(), count);
            } else {
                assert!(
                    u.gaps
                        .iter()
                        .any(|a| a.owner == Some(0) && a.cause == UnknownCause::BudgetExceeded)
                );
                assert!(u.sites.iter().all(Option::is_none));
            }
        }
    }
}

#[path = "shared_lower/shadow.rs"]
mod shadow;
