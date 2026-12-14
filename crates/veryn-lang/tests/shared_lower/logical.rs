use super::*;
use veryn_lang::shared::{self, Kind, Role};

const TS: [Grammar; 2] = [Typescript, Tsx];
const OPS: [&str; 3] = ["??=", "||=", "&&="];

fn ir(g: Grammar, s: &str) -> FunctionIr {
    let u = unit(g, s, "");
    assert!(u.gaps.is_empty(), "{s} {:?}", u.gaps);
    assert!(u.sites.iter().all(Option::is_some));
    u.bodies
        .into_iter()
        .find(|b| b.owner == Some(0))
        .unwrap()
        .ir
}
pub(super) fn located(g: Grammar, s: &str, offset: usize) {
    let u = unit(g, s, s);
    branches::gap(&u);
    assert_eq!(
        u.gaps
            .iter()
            .find(|p| p.owner == Some(0))
            .unwrap()
            .location
            .offset,
        offset,
        "{s}"
    );
}

fn split(f: &FunctionIr, op: &str, old: LocalId) -> (usize, usize, LocalId) {
    let b = f.blocks();
    let Terminator::Branch { cond, then_, else_ } = b[0].terminator() else {
        panic!("{f}")
    };
    assert_eq!((then_.index(), else_.index()), (1, 2));
    if op == "??=" {
        assert!(
            matches!(b[0].instrs().last(),Some(Instr::IsNullish{src:Operand::Local(x),dst}) if *x==old && cond==&Operand::Local(*dst))
        );
    } else {
        assert_eq!(cond, &Operand::Local(old));
    }
    let (write, short) = if op == "||=" { (2, 1) } else { (1, 2) };
    for i in [write, short] {
        assert!(matches!(b[i].terminator(),Terminator::Goto(id) if id.index()==3));
    }
    let [
        Instr::Assign {
            dst,
            src: Operand::Local(x),
        },
    ] = b[short].instrs()
    else {
        panic!("{f}")
    };
    assert_eq!(*x, old);
    assert_ne!(*dst, old);
    assert!(!f.params().contains(dst));
    (write, short, *dst)
}

fn name(f: &FunctionIr, op: &str, x: LocalId) -> LocalId {
    let (write, _, join) = split(f, op, x);
    let [
        Instr::Assign {
            dst: arg,
            src: Operand::Local(d),
        },
        Instr::Call {
            dst, site, args, ..
        },
        Instr::Assign { dst: target, src },
        Instr::Assign { dst: j, src: v },
    ] = f.blocks()[write].instrs()
    else {
        panic!("{f}")
    };
    assert_eq!(site.callee_hint(), "check");
    assert_eq!(*d, *f.params().last().unwrap());
    assert_eq!(args, &[Operand::Local(*arg)]);
    assert_eq!((*target, *j), (x, join));
    assert_eq!(src, &Operand::Local(*dst));
    assert_eq!(v, src);
    join
}
pub(super) fn diamond(g: Grammar, s: &str, op: &str) {
    let f = ir(g, s);
    let b = f.blocks();
    assert_eq!(b.len(), 4);
    assert_eq!(b[0].instrs().len(), usize::from(op == "??="));
    let join = name(&f, op, f.params()[0]);
    assert!(b[3].instrs().is_empty());
    assert_eq!(
        b[3].terminator(),
        &Terminator::Return(Some(Operand::Local(join)))
    );
}
#[test]
fn logical_nullish_diamond() {
    for g in TS {
        diamond(g, "function f(x,d){return x ??= check(d);}", "??=");
    }
}
#[test]
fn logical_or_arms() {
    for g in TS {
        diamond(g, "function f(x,d){return x ||= check(d);}", "||=");
    }
}
#[test]
fn logical_and_arms() {
    for g in TS {
        diamond(g, "function f(x,d){return x &&= check(d);}", "&&=");
    }
}
#[test]
fn logical_write_on_assign_edge() {
    for g in TS {
        for op in OPS {
            let f = ir(
                g,
                &format!("function f(x,d){{x {op} check(d); if(x) return x;}}"),
            );
            let x = f.params()[0];
            name(&f, op, x);
            let b = &f.blocks()[3];
            assert!(
                matches!((b.instrs(),b.terminator()),([Instr::Assign{dst,src:Operand::Local(id)}],Terminator::Branch{cond:Operand::Local(c),..}) if *id==x && c==dst)
            );
            let f = ir(g, &format!("function f(a,k,x,v){{x {op} v;}}"));
            let x = f.params()[2];
            let (write, _, join) = split(&f, op, x);
            assert!(
                matches!(f.blocks()[write].instrs(),[Instr::Assign{dst:r,src:Operand::Local(v)},Instr::Assign{dst:id,src:Operand::Local(a)},Instr::Assign{dst:j,src:Operand::Local(b)}] if *v==f.params()[3] && *id==x && *j==join && a==r && b==r)
            );
            assert_eq!(f.blocks().len(), 4);
            assert_eq!(f.blocks()[3].terminator(), &Terminator::Return(None));
        }
    }
}
#[test]
fn logical_as_condition() {
    for g in TS {
        let f = ir(g, "function f(x,d){ if (x ??= check(d)) { sink(d); } }");
        let join = name(&f, "??=", f.params()[0]);
        assert!(
            matches!(f.blocks()[3].terminator(),Terminator::Branch{cond:Operand::Local(c),then_,..} if *c==join && matches!(f.block(*then_).unwrap().instrs().last(),Some(Instr::Call{site,..}) if site.callee_hint()=="sink"))
        );
    }
}
#[test]
fn logical_no_fold() {
    for g in TS {
        let f = ir(g, "function f(d){let x = 0; x ||= check(d);}");
        let [Instr::Assign { .. }, Instr::Assign { dst, .. }] = f.blocks()[0].instrs() else {
            panic!("{f}")
        };
        name(&f, "||=", *dst);
    }
}

// Successors are visited in truthy, falsy order. Ignore expression temporaries.
fn paths(f: &FunctionIr) -> Vec<String> {
    let mut pending = vec![(f.entry(), String::new())];
    let mut out = vec![];
    while let Some((id, mut trace)) = pending.pop() {
        let b = f.block(id).unwrap();
        for i in b.instrs() {
            match i {
                Instr::Call { site, .. } => trace.push_str(&format!(" {}()", site.callee_hint())),
                Instr::FieldRead { field, .. } => trace.push_str(&format!(" .{}", field.as_str())),
                Instr::FieldWrite { field, .. } => {
                    trace.push_str(&format!(" .{}=", field.as_str()))
                }
                Instr::Assign { dst, .. } if f.params().contains(dst) => {
                    trace.push_str(&format!(" p{}=", dst.index()))
                }
                Instr::Assign { .. } | Instr::IsNullish { .. } => {}
                _ => panic!("{i:?}"),
            }
        }
        match b.terminator() {
            Terminator::Return(_) => out.push(trace),
            Terminator::Branch { then_, else_, .. } => {
                pending.push((*else_, trace.clone()));
                pending.push((*then_, trace));
            }
            Terminator::Goto(next) => pending.push((*next, trace)),
            t => panic!("{t:?}"),
        }
    }
    out
}
#[test]
fn logical_nested() {
    for g in TS {
        let f = ir(g, "function f(a,b,d){a ||= b ||= check(d);}");
        assert_eq!(paths(&f), ["", " p0=", " check() p1= p0="]);
        for (block, p) in [(0, 0), (2, 1)] {
            assert!(
                matches!(f.blocks()[block].terminator(),Terminator::Branch{cond:Operand::Local(c),..} if *c==f.params()[p])
            );
        }
    }
}
#[test]
fn logical_differential() {
    for g in TS {
        for op in OPS {
            for v in ["d", "check(d)", "d.f"] {
                let actual = ir(g, &format!("function f(x,d){{return x {op} {v};}}"));
                let binary = op.trim_end_matches('=');
                let expanded = ir(
                    g,
                    &format!("function f(x,d){{return x {binary} (x = {v});}}"),
                );
                assert_eq!(paths(&actual), paths(&expanded), "{g:?} {op} {v}");
            }
        }
    }
}

#[test]
fn logical_member_target() {
    for g in TS {
        // Field writes prevent resolving unrelated free callees, even for plain assignment.
        located(g, "function f(o,d){o.f = 1; check(d);}", 25);
        located(g, "function f(o,d){o.f ??= check(d);}", 24);
    }
}
#[test]
fn logical_member_receiver_once() {
    for g in TS {
        located(g, "function f(g,d){g().f ||= check(d);}", 26);
    }
}

fn member(f: &FunctionIr, op: &str) {
    let b = f.blocks();
    let read = b[0]
        .instrs()
        .iter()
        .find(|i| matches!(i, Instr::FieldRead { .. }));
    let Some(Instr::FieldRead { obj, field, dst }) = read else {
        panic!("{f}")
    };
    assert_eq!(field.as_str(), "f");
    let (write, _, join) = split(f, op, *dst);
    let [
        ..,
        Instr::Call { site, dst: r, .. },
        Instr::FieldWrite {
            obj: o,
            field: key,
            val,
        },
        Instr::Assign { dst: j, src },
    ] = b[write].instrs()
    else {
        panic!("{f}")
    };
    assert_eq!(site.callee_hint(), "check");
    assert_eq!((o, key, *j), (obj, field, join));
    assert_eq!(val, &Operand::Local(*r));
    assert_eq!(src, val);
    assert_eq!(b.len(), 4);
    assert_eq!(b[3].terminator(), &Terminator::Return(None));
}
#[test]
fn logical_member_target_param() {
    for g in TS {
        let f = ir(g, "function f(o,d,check){o.f ??= check(d);}");
        assert_eq!(paths(&f), [" .f check() .f=", " .f"]);
        assert!(
            matches!(f.blocks()[0].instrs(),[Instr::Assign{dst,src:Operand::Local(o)},Instr::FieldRead{obj:Operand::Local(r),..},Instr::IsNullish{..}] if *o==f.params()[0] && dst==r)
        );
        member(&f, "??=");
    }
}
#[test]
fn logical_member_receiver_once_param() {
    for g in TS {
        let f = ir(g, "function f(g,d,check){g().f ||= check(d);}");
        assert_eq!(paths(&f), [" g() .f", " g() .f check() .f="]);
        assert!(
            matches!(f.blocks()[0].instrs(),[Instr::Assign{..},Instr::Call{dst,..},Instr::FieldRead{obj:Operand::Local(r),..}] if dst==r)
        );
        member(&f, "||=");
    }
}
fn regions(f: &FunctionIr, edges: &[&[usize]], expected: &[(usize, usize, usize)]) {
    assert_eq!(f.blocks().len(), edges.len());
    let mut actual = vec![];
    for (i, b) in f.blocks().iter().enumerate() {
        assert_eq!(
            b.terminator()
                .successors()
                .iter()
                .map(|id| id.index())
                .collect::<Vec<_>>(),
            edges[i]
        );
        if let Terminator::Region { marks, unwind, .. } = b.terminator() {
            for &m in marks {
                actual.push((i, m as usize, unwind.index()));
            }
        }
    }
    assert_eq!(actual, expected);
}
#[test]
fn logical_in_try() {
    for g in TS {
        located(
            g,
            "function f(o,u,d){ try { o.f ??= requireX(u,d); } catch {} sink(d); }",
            19,
        );
        let f = ir(
            g,
            "function f(x,u,d){ try { x ??= requireX(u,d); } catch {} sink(d); }",
        );
        regions(
            &f,
            &[&[1, 2], &[4, 3], &[5], &[6], &[5], &[7], &[7], &[]],
            &[(1, 2, 3)],
        );
        let b = f.blocks();
        assert!(matches!(b[0].instrs(), [Instr::IsNullish { .. }]));
        assert!(matches!(&b[1].instrs()[2],Instr::Call{site,..} if site.callee_hint()=="requireX"));
        assert!(matches!(b[2].instrs(), [Instr::Assign { .. }]));
        let sync = "function f(x,d){try{x ||= await check(d);}catch{}}";
        super::failures::try_gap(g, sync);
        let f = ir(g, &format!("async {sync}"));
        regions(
            &f,
            &[&[1, 2], &[4], &[5, 3], &[6], &[7], &[4], &[7], &[]],
            &[(2, 1, 3), (2, 2, 3)],
        );
        assert!(
            matches!(f.blocks()[2].instrs(),[_,Instr::Call{dst,..},Instr::Await{src:Operand::Local(v),..},..] if dst==v)
        );
    }
}
#[test]
fn logical_in_try_param() {
    for g in TS {
        let f = ir(
            g,
            "function f(o,u,d,requireX,sink){ try { o.f ??= requireX(u,d); } catch {} sink(d); }",
        );
        regions(
            &f,
            &[&[4, 1], &[7], &[5, 1], &[6], &[2, 3], &[6], &[8], &[8], &[]],
            &[(0, 1, 1), (2, 3, 1), (2, 4, 1)],
        );
        let b = f.blocks();
        let [
            _,
            Instr::FieldRead { obj, field, dst },
            Instr::IsNullish {
                src: Operand::Local(old),
                dst: test,
            },
        ] = b[0].instrs()
        else {
            panic!("{f}")
        };
        assert_eq!(field.as_str(), "f");
        assert_eq!(old, dst);
        assert!(
            matches!(b[4].terminator(),Terminator::Branch{cond:Operand::Local(c),..} if c==test)
        );
        assert!(
            matches!(b[2].instrs(),[_,_,_,Instr::Call{site,dst:r,..},Instr::FieldWrite{obj:o,field:k,val:Operand::Local(v)},Instr::Assign{..}] if site.callee_hint()=="requireX" && r==v && o==obj && k==field)
        );
        assert!(matches!(b[3].instrs(),[Instr::Assign{src:Operand::Local(x),..}] if x==old));
    }
}
#[test]
fn logical_reassign_alias() {
    for g in TS {
        located(
            g,
            r#"import {requirePublisher} from "./auth"; export function run(user,doc,other){ let c = requirePublisher; c &&= other; c(user, doc); }"#,
            86,
        );
    }
}
#[test]
fn logical_import_target() {
    for g in TS {
        let s = r#"import {check} from "./auth"; export function a(u,other){ check ||= other; } export function b(u){ check(u); }"#;
        let u = unit(g, s, "");
        assert_eq!(u.sites, [None]);
        assert_eq!(
            u.gaps
                .iter()
                .map(|p| (p.owner, p.location.offset, p.cause))
                .collect::<Vec<_>>(),
            [(None, 37), (Some(0), 58), (Some(1), 99)].map(|(owner, offset)| (
                owner,
                offset,
                UnknownCause::UnsupportedConstruct
            ))
        );
        assert!(
            u.inventory
                .lexical
                .references
                .iter()
                .any(|r| r.location.offset == 58 && r.write && &*r.key.name == "check")
        );
    }
}
#[test]
fn logical_target_is_write() {
    for g in TS {
        let plain = unit(g, "function f(x,v){x = v;}", "");
        let plain_refs = plain
            .inventory
            .lexical
            .references
            .iter()
            .filter(|r| &*r.key.name == "x")
            .collect::<Vec<_>>();
        let [left] = plain_refs.as_slice() else {
            panic!("{plain:?}")
        };
        let target = &plain.inventory.mapped.operations[left.operation];
        assert_eq!(target.role, Role::Target);
        assert_eq!(target.span, 16..17);
        for op in OPS {
            let s = format!("function f(x,v){{x {op} v;}}");
            let u = unit(g, &s, "");
            let l = &u.inventory.lexical;
            let refs = l
                .references
                .iter()
                .filter(|r| &*r.key.name == "x")
                .collect::<Vec<_>>();
            let [r] = refs.as_slice() else {
                panic!("{l:?}")
            };
            assert_eq!(r, left);
            assert_eq!(u.inventory.mapped.operations[r.operation].span, target.span);
            assert!(r.write);
            assert_eq!(r.location.offset, 16);
            assert_eq!(
                u.inventory.mapped.operations[r.operation].role,
                Role::Target
            );
            let decls = l
                .declarations
                .iter()
                .filter(|d| d.key.scope == r.key.scope && d.key.name == r.key.name)
                .collect::<Vec<_>>();
            let [d] = decls.as_slice() else {
                panic!("{l:?}")
            };
            assert_eq!(d.origin, scope::Origin::Parameter);
            assert_eq!(d.invalid, Some(scope::Reason::Written));
            assert_eq!(r.binding, Err(scope::Reason::Written));
        }
    }
}
#[test]
fn logical_tdz_and_const() {
    for g in TS {
        located(g, "function f(v){ x ??= v; let x = 1; }", 15);
        located(g, "function f(v){ const x = 1; x ||= v; }", 28);
        located(g, "function f(v){ let x; return x; }", 29);
        located(g, "function f(v){ let x; x ??= v; return x; }", 22);
        located(g, "function f(v){ x &&= v; }", 15);
    }
}
#[test]
fn logical_wrapped_targets() {
    for g in TS {
        for target in ["(x)", "x!", "(x as T)"] {
            let s = format!("function f(x,v){{{target} ??= v;}}");
            located(g, &s, s.find("??=").unwrap());
        }
    }
}
#[test]
fn logical_gaps() {
    for g in TS {
        for op in [
            "+=", "-=", "*=", "/=", "%=", "**=", "<<=", ">>=", ">>>=", "&=", "|=", "^=",
        ] {
            located(g, &format!("function f(x,v){{x {op} v;}}"), 18);
        }
        for op in OPS {
            located(g, &format!("function f(a,k,v){{a[k] {op} v;}}"), 19);
            located(g, &format!("function f(a,k,v){{a?.b {op} v;}}"), 23);
            located(g, &format!("function f(x,v){{(x?.a).b {op} v;}}"), 25);
        }
    }
    located(Python, "def f(x):\n x += 1", 13);
}
#[test]
fn logical_arith_identical() {
    // SH-TAINT B re-pinned aee39993, c053c219, 8090323a, f3295b15 (old prefixes): a gap now records its reach (Owner or
    // File), shown in the Gap Debug output, and a module-scope declaration
    // of a function is no longer invalidated by a gap owned by that function.
    // Frozen lexical inventory, gaps and sites for syntax with no rule.
    for g in ALL {
        for (s, expected) in [
            (
                "function f(x,v){x += v;}",
                "b3:6beab0772d16e177b75f37758db3af18bde91b7ae6afdb43913207acf65d2495",
            ),
            (
                "function f(a,k,v){a[k] ??= v;}",
                "b3:10456a21c499925c71d54d2062bcf8c952e7d8ac879d126fdf9b65f7ec020e68",
            ),
            (
                "function f(a,k,v){a?.b ??= v;}",
                "b3:c85683524594f0c77d960c5f73c56200b3cb5a5ea953c75e60b951a5a2075176",
            ),
            (
                "def f(x):\n x += 1",
                "b3:183574aab000d555d420f13630bf969b9c3e09b0756876de5969ba134a088932",
            ),
        ] {
            if s.starts_with("def") != (g == Python) {
                continue;
            }
            let u = unit(g, s, s);
            let bytes = format!("{:?}|{:?}|{:?}", u.inventory.lexical, u.gaps, u.sites);
            assert_eq!(
                veryn_core::id::ContentDigest::of_bytes(bytes.as_bytes()).to_string(),
                expected,
                "{g:?} {s} {bytes}"
            );
        }
    }
}
#[test]
fn logical_adapter() {
    let a = shared::adapter(Typescript).unwrap();
    for g in TS {
        let a = shared::adapter(g).unwrap();
        assert_eq!(a.version, "1");
        assert!(shared::validate_adapter(a).is_ok());
        let rule = a
            .rules
            .iter()
            .find(|r| r.kind == Kind::LogicalAssign)
            .unwrap();
        assert_eq!(
            rule.fields,
            &[("left", Role::Target, true), ("right", Role::Value, true)]
        );
    }
    for grammar in [Python, Java, Kotlin] {
        assert!(shared::validate_adapter(&shared::Adapter { grammar, ..*a }).is_err());
    }
}
