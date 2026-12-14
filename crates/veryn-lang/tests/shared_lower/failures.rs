use super::*;

fn ir(u: &Lowered) -> &FunctionIr {
    let b = u
        .bodies
        .iter()
        .find(|b| b.owner == Some(0))
        .unwrap_or_else(|| panic!("{:?} {:?}", u.gaps, u.inventory.mapped.unsupported));
    assert_eq!(
        b.locations.len(),
        b.ir.blocks()
            .iter()
            .map(|b| b.instrs().len() + 1)
            .sum::<usize>()
    );
    &b.ir
}
fn gap(g: Grammar, s: &str) {
    let u = unit(g, s, s);
    let problem = u
        .gaps
        .iter()
        .find(|x| x.owner == Some(0))
        .unwrap_or_else(|| panic!("{}", ir(&u)));
    assert_eq!(problem.cause, UnknownCause::UnsupportedConstruct);
    assert!(u.sites.iter().all(Option::is_none));
    assert!(!u.bodies.iter().any(|b| b.owner == Some(0)));
}
pub(super) fn try_gap(g: Grammar, s: &str) {
    try_gap_at(g, s, "try_statement");
}
fn try_gap_at(g: Grammar, s: &str, syntax: &str) {
    gap(g, s);
    let u = unit(g, s, s);
    let problem = u.gaps.iter().find(|x| x.owner == Some(0)).unwrap();
    assert_eq!(problem.location.offset, s.find("try").unwrap());
    assert_eq!(
        u.inventory.mapped.operations[problem.operation.unwrap()].syntax,
        syntax
    );
}
fn each(s: &str, check: impl Fn(&FunctionIr)) {
    for g in [Typescript, Tsx] {
        let u = unit(g, s, "");
        check(ir(&u));
    }
}
fn py(s: &str) -> FunctionIr {
    ir(&unit(Python, "", s)).clone()
}

fn graph(f: &FunctionIr, edges: &[&[usize]]) {
    assert_eq!(f.blocks().len(), edges.len(), "{f}");
    for (b, want) in f.blocks().iter().zip(edges) {
        assert_eq!(
            b.terminator()
                .successors()
                .iter()
                .map(|x| x.index())
                .collect::<Vec<_>>(),
            *want,
            "{f}"
        );
    }
}
fn marks(f: &FunctionIr) -> Vec<(usize, usize, usize)> {
    let mut out = vec![];
    for (b, block) in f.blocks().iter().enumerate() {
        if let Terminator::Region { marks, unwind, .. } = block.terminator() {
            for &i in marks {
                out.push((b, i as usize, unwind.index()));
            }
        }
    }
    out
}
fn instructions(f: &FunctionIr) -> impl Iterator<Item = &Instr> {
    f.blocks().iter().flat_map(|b| b.instrs())
}

#[test]
fn ts_try_marks_every_failure_point() {
    // Rule 5: the member write `ws.name = name` is a Written lexical gap
    // confined to run, so run stops, located at the enclosing try. No
    // gap-free form of a member write exists, so the former CFG and mark
    // assertions have no equivalent input.
    let src = "function run(user,ws,name,viaService,requireLogin,sink){try { requireLogin(user); ws.name = name; const t = viaService.flag.on; } catch { sink(ws) }}";
    for g in [Typescript, Tsx] {
        stopped(&unit(g, src, src), 0, (1, 57));
    }
}

#[test]
fn ts_try_unwind_prefix() {
    for g in [Typescript, Tsx] {
        gap(
            g,
            "function run(x){let y;try{a();y=x;b();}catch{return y;}}",
        );
        gap(g, "function run(x){let y;try{y=a();}catch{return y;}}");
    }
    each(
        "function run(x){let y;try{y=x;a();b();}catch{return y;}}",
        |f| assert_eq!(marks(f), [(0, 2, 1), (0, 3, 1)]),
    );
}

#[test]
fn ts_catch_skipped_when_nonthrowing() {
    each("function run(x){try{return x;}catch{sink(x);}}", |f| {
        graph(f, &[&[]]);
        assert!(matches!(
            f.blocks()[0].terminator(),
            Terminator::Return(Some(_))
        ));
    });
}
#[test]
fn ts_throw_explicit_payload() {
    each("function run(x){try{throw x;}catch(e){return e;}}", |f| {
        graph(f, &[&[1], &[2], &[]]);
        let [
            Instr::Assign { dst: a, .. },
            Instr::Assign {
                dst: p,
                src: Operand::Local(b),
            },
        ] = f.blocks()[0].instrs()
        else {
            panic!("{f}")
        };
        assert_eq!(a, b);
        assert!(
            matches!(f.blocks()[2].instrs(),[Instr::Assign{src:Operand::Local(q),..},Instr::Assign{..}] if q==p)
        );
    });
    each(
        "function run(x){try{a();throw x;}catch(e){return e;}}",
        |f| {
            assert!(
                matches!(f.blocks()[1].instrs(),[Instr::Unsupported{reason:UnsupportedReason::ExceptionHandling,operands,..}] if operands.is_empty()),
                "{f}"
            );
        },
    );
}

#[test]
fn ts_catch_var_shadow() {
    each(
        "function run(x){try{throw x;}catch(e){var e=x;return e;}}",
        |f| {
            let ids: Vec<_> = f
                .local_ids()
                .filter(|&i| f.local_name(i) == Some(&LocalName::Source("e".into())))
                .collect();
            assert_eq!(ids.len(), 2);
            assert!(
                matches!(f.blocks()[2].instrs(),[Instr::Assign{dst,..},_,Instr::Assign{dst:d,..},Instr::Assign{src:Operand::Local(s),..}] if dst==d && dst==s && dst==&ids[1]),
                "{f}"
            );
        },
    );
    for g in [Typescript, Tsx] {
        gap(g, "function run(x){try{a();var e=x;}catch(e){}return e;}");
        gap(
            g,
            "function run(x){try{throw x;}catch(e){var e=x;}return e;}",
        );
    }
}
#[test]
fn ts_reachable_shadow() {
    for g in [Typescript, Tsx] {
        let u = unit(
            g,
            "import {requirePublisher} from './auth'; import {publish} from './store'; export function run(user,doc,hooks){try{f();}catch(requirePublisher){requirePublisher(user,doc);}}",
            "",
        );
        let f = ir(&u);
        graph(f, &[&[2, 1], &[3], &[4], &[4], &[]]);
        assert_eq!(marks(f), [(0, 0, 1)]);
        let (_, r) = u.sites[1].unwrap();
        assert_eq!((r.block.index(), r.index), (3, 4));
        let [
            Instr::Assign { dst: id, .. },
            Instr::Assign {
                dst: a,
                src: Operand::Local(b),
            },
            _,
            _,
            Instr::Call {
                callee: Callee::Dynamic(Operand::Local(c)),
                ..
            },
        ] = f.blocks()[3].instrs()
        else {
            panic!("{f}")
        };
        assert_eq!(a, c);
        assert_eq!(id, b);
        assert_eq!(
            f.local_name(*id),
            Some(&LocalName::Source("requirePublisher".into()))
        );
    }
}
#[test]
fn ts_nested_try_rethrow() {
    each(
        "function run(x){try{try{a();}catch(e){throw e;}}catch{sink(x);}}",
        |f| {
            assert_eq!(marks(f), [(0, 0, 1), (1, 0, 3)], "{f}");
            assert_eq!(f.blocks()[4].terminator().successors()[0].index(), 3);
            assert!(
                !f.blocks()
                    .iter()
                    .any(|b| matches!(b.terminator(), Terminator::Throw(_)))
            );
        },
    );
}
#[test]
fn ts_swallow_vs_exit() {
    for (s, exits) in [("", false), ("return;", true)] {
        each(
            &format!("function run(){{try{{a();}}catch{{{s}}}b();}}"),
            |f| {
                let h = &f.blocks()[3];
                assert_eq!(matches!(h.terminator(), Terminator::Return(None)), exits);
                assert_eq!(h.terminator().successors().len(), usize::from(!exits));
                assert!(matches!(f.blocks()[4].instrs(), [Instr::Call { .. }]));
            },
        );
    }
}
#[test]
fn ts_finally_gap() {
    for g in [Typescript, Tsx] {
        try_gap_at(
            g,
            "function run(){try{a();}catch({e}){}finally{b();}}",
            "try",
        );
    }
}
#[test]
fn ts_destructured_catch_gap() {
    for g in [Typescript, Tsx] {
        try_gap_at(g, "function run(){try{a();}catch({e}){b(e);}}", "try");
    }
}
#[test]
fn ts_try_loop_break() {
    each(
        "function run(xs){try{for(const x of xs){a(x);break;}}catch{return;}}",
        |f| {
            assert_eq!(marks(f).len(), 5, "{f}");
            assert_eq!(
                instructions(f)
                    .filter(|i| matches!(i, Instr::Unsupported { .. }))
                    .count(),
                4
            );
            assert_eq!(
                instructions(f)
                    .filter(|i| matches!(i, Instr::Call { .. }))
                    .count(),
                1
            );
        },
    );
    for exit in ["break", "continue", "return"] {
        each(
            &format!("function run(x){{while(x){{try{{a();{exit};}}catch{{return;}}}}}}"),
            |f| assert_eq!(marks(f).len(), 1),
        );
    }
}
#[test]
fn ts_try_undeclared_read_gap() {
    for g in [Typescript, Tsx] {
        try_gap(g, "function run(){try{return missing;}catch{b();}}");
    }
}
#[test]
fn tsx_try_parity() {
    let s = "function run(x){try{a(x);}catch(e){throw e;}}";
    let a = unit(Typescript, s, "");
    let b = unit(Tsx, s, "");
    assert_eq!(marks(ir(&a)), marks(ir(&b)));
    assert_eq!(ir(&a).blocks(), ir(&b).blocks());
}

#[test]
fn py_typed_except_dispatch() {
    let f = py("def run(KeyError):\n try: a()\n except KeyError: return");
    graph(&f, &[&[2, 1], &[3, 4], &[5], &[], &[], &[]]);
    let [
        Instr::Unsupported {
            dst: Some(payload), ..
        },
        Instr::Assign {
            dst: ty,
            src: Operand::Local(k),
        },
        Instr::Unsupported {
            dst: Some(m),
            reason: UnsupportedReason::ExceptionHandling,
            operands,
        },
    ] = f.blocks()[1].instrs()
    else {
        panic!("{f}")
    };
    assert_eq!(*k, f.params()[0]);
    assert_eq!(operands, &[Operand::Local(*ty)]);
    assert!(
        matches!(f.blocks()[1].terminator(),Terminator::Branch{cond:Operand::Local(c),..} if c==m)
    );
    assert_eq!(
        f.blocks()[4].terminator(),
        &Terminator::Throw(Operand::Local(*payload))
    );
    // A type name that is not a local (a builtin or an import) is read only
    // by the two-way match: it gets an infallible opaque token, while the
    // payload and the match stay fallible Unsupported instructions.
    for s in [
        "def run():\n try: a()\n except KeyError: return",
        "from docflow.auth import AccessDenied\ndef run():\n try: a()\n except AccessDenied: return",
    ] {
        let f = py(s);
        graph(&f, &[&[2, 1], &[3, 4], &[5], &[], &[], &[]]);
        let [
            Instr::Unsupported {
                dst: Some(payload),
                reason: UnsupportedReason::ExceptionHandling,
                ..
            },
            Instr::Alloc {
                dst: ty,
                kind: AllocKind::Object,
            },
            Instr::Unsupported {
                dst: Some(m),
                reason: UnsupportedReason::ExceptionHandling,
                operands,
            },
        ] = f.blocks()[1].instrs()
        else {
            panic!("{f}")
        };
        assert_eq!(operands, &[Operand::Local(*ty)]);
        assert!(
            matches!(f.blocks()[1].terminator(),Terminator::Branch{cond:Operand::Local(c),..} if c==m)
        );
        assert_eq!(
            f.blocks()[4].terminator(),
            &Terminator::Throw(Operand::Local(*payload))
        );
    }
}
#[test]
fn py_except_chain_order() {
    let f =
        py("def run(A,B,x):\n try: raise x\n except A: return\n except B: return\n except: return");
    let mut index = 1;
    for param in f.params().iter().take(2) {
        let block = &f.blocks()[index];
        assert!(
            matches!(block.instrs(),[Instr::Assign{src:Operand::Local(p),..},Instr::Unsupported{..}] if p==param),
            "{f}"
        );
        let Terminator::Branch { else_, .. } = block.terminator() else {
            panic!("{f}")
        };
        index = else_.index();
    }
    assert!(matches!(
        f.blocks()[index].terminator(),
        Terminator::Goto(_)
    ));
    assert!(
        !f.blocks()
            .iter()
            .any(|b| matches!(b.terminator(), Terminator::Throw(_)))
    );
    let nested = py("def run(T,x):\n try:\n  try: raise x\n  except T.a: return\n except: return");
    assert_eq!(marks(&nested), [(1, 1, 2), (1, 2, 2)], "{nested}");
    assert!(
        !nested
            .blocks()
            .iter()
            .any(|b| matches!(b.terminator(), Terminator::Throw(_)))
    );
}
#[test]
fn py_subscript_attribute_fail() {
    let f = py("def run(d,k,o):\n try: v = d[k]; w = o.a\n except: return");
    assert_eq!(marks(&f), [(0, 2, 1), (0, 5, 1)], "{f}");
    assert!(matches!(
        f.blocks()[0].instrs()[2],
        Instr::Unsupported { .. }
    ));
    assert!(matches!(f.blocks()[0].instrs()[5], Instr::FieldRead { .. }));
}
#[test]
fn py_except_as_unbinds() {
    gap(
        Python,
        "def run(T,e):\n try: a()\n except T as e: b(e)\n return e",
    );
    gap(
        Python,
        "def run(T,e):\n try:\n  try: a()\n  except T as e: raise e\n except: return e",
    );
    let f = py("def run(T,e):\n try: a()\n except T as e: return e\n return e");
    assert_eq!(
        f.blocks()
            .iter()
            .filter(|b| matches!(b.terminator(), Terminator::Return(Some(_))))
            .count(),
        2
    );
}
#[test]
fn py_try_else() {
    let f = py("def run():\n try: a()\n except: b()\n else: c()");
    graph(&f, &[&[2, 1], &[3], &[4], &[4], &[]]);
    assert_eq!(marks(&f), [(0, 0, 1)]);
    for (block, expected) in [(2, "c"), (3, "b")] {
        assert!(
            matches!(f.blocks()[block].instrs(),[Instr::Call{callee:Callee::Opaque{name,..},..}] if name==expected)
        );
    }
    let f = py("def run():\n try:\n  try: a()\n  except: return\n  else: c()\n except: return");
    let m = marks(&f);
    assert_eq!(m.len(), 2);
    assert_ne!(m[0].2, m[1].2);
}
#[test]
fn py_raise_forms() {
    let f = py("def run():\n raise");
    assert!(
        matches!(f.blocks()[0].instrs(),[Instr::Unsupported{dst:Some(p),..}] if f.blocks()[0].terminator()==&Terminator::Throw(Operand::Local(*p)))
    );
    let f = py("def run():\n raise a() from b()");
    let [
        Instr::Call {
            dst,
            callee: Callee::Opaque { name: a, .. },
            ..
        },
        Instr::Call {
            callee: Callee::Opaque { name: b, .. },
            ..
        },
    ] = f.blocks()[0].instrs()
    else {
        panic!("{f}")
    };
    assert_eq!((a.as_str(), b.as_str()), ("a", "b"));
    assert_eq!(
        f.blocks()[0].terminator(),
        &Terminator::Throw(Operand::Local(*dst))
    );
    let f = py("def run(x):\n try: raise x\n except: raise");
    graph(&f, &[&[1], &[2], &[]]);
    assert!(matches!(f.blocks()[2].terminator(), Terminator::Throw(_)));
}
#[test]
fn py_finally_gap() {
    try_gap_at(
        Python,
        "def run(E):\n try: a()\n except* E: pass\n finally: b()",
        "try",
    );
}
#[test]
fn py_except_star_gap() {
    try_gap_at(Python, "def run(T):\n try: a()\n except* T: b()", "try");
}
#[test]
fn py_try_unbound_read_gap() {
    try_gap(Python, "def run():\n try: return x\n except: b()");
    try_gap(Python, "def run():\n try: return x\n except: b()\n x=1");
}
#[test]
fn py_truthiness_not_marked() {
    // D269: implicit truthiness hooks are outside the model.
    // Rule 5: the conditional assignment `y=not x` is a lexical gap confined
    // to run, so run stops there (Python has no gap-free form of it).
    let src = "def run(x,y):\n try:\n  if x: y=not x\n  while y: break\n  return x and y or (y if x else x)\n except: raise";
    stopped(&unit(Python, src, src), 0, (2, 2));
    // The same truthiness tests without the conditional assignment.
    let f = py(
        "def run(x,y):\n try:\n  if x: pass\n  while y: break\n  return x and y or (y if x else not x)\n except: raise",
    );
    assert!(marks(&f).is_empty());
    assert_eq!(
        f.blocks()
            .iter()
            .filter(|b| matches!(b.terminator(), Terminator::Branch { .. }))
            .count(),
        6
    );
    assert!(instructions(&f).all(|i| matches!(i, Instr::Assign { .. })));
}
#[test]
fn failures_stable_owners() {
    for g in ALL {
        let s = if g == Python {
            "def run(x):\n try: a(x)\n except: return"
        } else {
            "function run(x){try{a(x);}catch{return;}}"
        };
        let a = unit(g, s, s);
        for prefix in [
            "",
            if g == Python {
                "# unrelated\n"
            } else {
                "// unrelated\n"
            },
        ] {
            let edit = format!("{prefix}{s}");
            let b = unit(g, &edit, &edit);
            assert_eq!(ir(&a).key(), ir(&b).key());
            assert_eq!(ir(&a).to_text(), ir(&b).to_text());
        }
    }
}
#[test]
fn ts_try_optional_member_marks() {
    each(
        "function run(x,ws){try { const t = x?.y; } catch { sink(ws); }}",
        |f| {
            assert_eq!(marks(f), [(2, 0, 3)], "{f}");
            assert!(matches!(f.blocks()[2].instrs()[0], Instr::FieldRead { .. }));
            assert!(matches!(
                f.blocks()[0].instrs().last(),
                Some(Instr::IsNullish { .. })
            ));
            assert!(matches!(
                f.blocks()[1].instrs(),
                [Instr::Assign {
                    src: Operand::Const(ConstValue::Undefined),
                    ..
                }]
            ));
        },
    );
}
#[test]
fn ts_try_optional_call_marks() {
    let sync = "function run(g,u,ws){try { await g?.(u); } catch { sink(ws); }}";
    for g in [Typescript, Tsx] {
        try_gap(g, sync);
    }
    each(&format!("async {sync}"), |f| {
        assert_eq!(marks(f), [(2, 1, 3), (4, 0, 3)], "{f}");
        assert!(matches!(f.blocks()[2].instrs()[1], Instr::Call { .. }));
        assert!(matches!(f.blocks()[4].instrs()[0], Instr::Await { .. }));
        graph(
            f,
            &[&[1, 2], &[4], &[5, 3], &[7], &[6, 3], &[4], &[8], &[8], &[]],
        );
    });
}
#[test]
fn ts_try_nullish_coalesce_marks() {
    each(
        "function run(a,u,ws){try { const v = a ?? h(u); } catch { sink(ws); }}",
        |f| {
            assert_eq!(marks(f), [(1, 1, 3)], "{f}");
            assert!(matches!(f.blocks()[1].instrs()[1], Instr::Call { .. }));
            assert_eq!(f.blocks()[0].terminator().successors()[0].index(), 1);
        },
    );
}
#[test]
fn ts_try_nonthrowing_nullish_skips_handler() {
    each(
        "function run(a,b,ws){try { const v = a ?? b; } catch { sink(ws); }}",
        |f| {
            graph(f, &[&[1, 2], &[3], &[3], &[]]);
            assert!(marks(f).is_empty());
            assert!(!instructions(f).any(Instr::fallible));
        },
    );
}

#[test]
fn py_loop_alias_deletion() {
    for exit in ["break", "continue", "b(e)"] {
        gap(
            Python,
            &format!("def run(T,e,x):\n while x:\n  try: a()\n  except T as e: {exit}\n return e"),
        );
    }
    gap(
        Python,
        "def run(T,e):\n while e:\n  try: a()\n  except T as e: continue",
    );
    py("def run(T,e,x):\n while x:\n  try: a()\n  except T as e: break\n e=x\n return e");
}

#[test]
fn py_unresolved_type_marker_is_inert() {
    for (prefix, ty) in [
        ("", "KeyError"),
        ("from auth import AccessDenied\n", "AccessDenied"),
    ] {
        let s = format!(
            "{prefix}from m import check\ndef f(x):\n try: # eval\n  raise x\n except {ty}: return\ndef h(): check()"
        );
        let u = unit(Python, "", &s);
        // The non-local handler type now lowers (opaque type token), so the
        // marker comment leaves no gap at all in f.
        assert!(u.gaps.iter().all(|x| x.owner != Some(0)), "{:?}", u.gaps);
        assert!(u.bodies.iter().any(|b| b.owner == Some(0)));
        resolved(
            &u,
            0,
            Some(1),
            import("m", "check", &[]),
            (s.lines().count(), 10),
        );
    }
}
fn rejected_cases() -> Vec<(Grammar, String)> {
    let mut cases = vec![];
    for g in [Typescript, Tsx] {
        for clause in ["catch([e]){}", "catch({e}){}"] {
            cases.push((g, format!("import {{check}} from 'm'; function f(x){{try{{ /* Reflect */ throw x; }}{clause}}} function h(){{check();}}")));
        }
    }
    for clause in ["except* T: return", "except* T as e: return"] {
        cases.push((Python, format!("from m import check\ndef f(x,T):\n try: # eval\n  raise x\n {clause}\ndef h(): check()")));
    }
    cases
}
fn projection(u: &Lowered) -> String {
    let l = &u.inventory.lexical;
    format!(
        "{:?}|{:?}|{:?}|{:?}",
        l.unsupported, l.references, u.gaps, u.sites
    )
}

#[test]
fn rejected_try_preserves_lexical_and_lowering_bytes() {
    // SH-TAINT B re-pinned 619da16c, d71db4a0, e65fe809, 9b7a3c9d (old prefixes): representation only. A gap now records its
    // reach, shown in the Gap Debug output; with reach hidden and the
    // stop-at-own-gap rule off, these bytes reproduce the previous pins.
    // Original unsupported syntax projections in TS, TSX and Python order.
    let expected = [
        "b3:1af7ad38300472e571bd97299930d84afa13d922b0548e28e82e6a68db33edb0",
        "b3:06c67a3bb783bdcf91d96fcca8c93f880e85cf49bc406c7a65bdd6a721e07f29",
        "b3:1af7ad38300472e571bd97299930d84afa13d922b0548e28e82e6a68db33edb0",
        "b3:06c67a3bb783bdcf91d96fcca8c93f880e85cf49bc406c7a65bdd6a721e07f29",
        "b3:baee88688a883d104a1ba8f5426e466d905f9b217878922398e0c845c108a8f9",
        "b3:d66813d3014a5bf4902ea4279f03ec94ba35ebfdee7f41b5ceb6ea1614b35f23",
    ];
    let cases = rejected_cases();
    assert_eq!(cases.len(), expected.len());
    for ((g, s), digest) in cases.into_iter().zip(expected) {
        let u = unit(g, &s, &s);
        assert_eq!(u.sites, [None]);
        assert!(u.gaps.iter().any(|x| x.owner == Some(1)));
        let bytes = projection(&u);
        assert_eq!(
            veryn_core::id::ContentDigest::of_bytes(bytes.as_bytes()).to_string(),
            digest,
            "{g:?} {s} {bytes}"
        );
        let clean = s.replace("Reflect", "comment").replace("eval", "note");
        let v = unit(g, &clean, &clean);
        let (b, r) = v.sites[0].unwrap();
        assert_eq!(v.bodies[b].owner, Some(1));
        assert!(
            matches!(&v.bodies[b].ir.blocks()[r.block.index()].instrs()[r.index as usize],Instr::Call{callee,..} if *callee==import("m","check",&[]))
        );
    }
}

#[test]
fn py_skipped_handler_still_checks_type() {
    try_gap(Python, "def f(x):\n try: return x\n except Missing: return");
    let f = py("def f(x,T):\n try: return x\n except T: return");
    graph(&f, &[&[]]);
}
