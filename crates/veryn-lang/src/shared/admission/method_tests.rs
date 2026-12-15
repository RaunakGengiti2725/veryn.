use super::super::*;
use super::tests::lowered;
use Grammar::*;
use veryn_core::ir::{Callee, Instr, OpaqueReason, Terminator};

#[test]
fn e1d_each_method_is_its_own_owner() {
    for g in [Java, Csharp] {
        let l = lowered(g, "class A { void f(){} } class B { void f(){} }");
        assert!(l.gaps.is_empty(), "{g:?} {:?}", l.gaps);
        assert_eq!(
            l.bodies.iter().map(|b| b.owner).collect::<Vec<_>>(),
            [None, Some(0), Some(1)]
        );
        for (n, b) in l.bodies.iter().enumerate() {
            assert_eq!(b.ir.blocks().len(), 1);
            assert!(b.ir.blocks()[0].instrs().is_empty());
            assert!(matches!(
                b.ir.blocks()[0].terminator(),
                Terminator::Return(None)
            ));
            if n != 0 {
                let d = &l.inventory.mapped.index.definitions[n - 1];
                assert_eq!(d.key.disambiguator() as usize, n - 1);
                assert_eq!(d.key.qualified_symbol(), "f");
            }
        }
        assert!(l.inventory.lexical.declarations.is_empty());
        assert!(l.inventory.mapped.complete);
        for src in [
            "class A { void f(int a){} void f(String a){} }",
            "class A { void f(){a();} void g(){b();} }",
            "class A { void f(){a();} } class B { void f(){b();} }",
        ] {
            let l = lowered(g, src);
            assert!(l.gaps.is_empty(), "{src}");
            assert_eq!(l.bodies.len(), 3);
            for (n, d) in l.inventory.mapped.index.definitions.iter().enumerate() {
                let different = src.contains("void g") && n == 1;
                assert_eq!(d.key.qualified_symbol(), if different { "g" } else { "f" });
                assert_eq!(
                    d.key.disambiguator() as usize,
                    if different { 0 } else { n }
                );
                assert_eq!(&d.key, l.bodies[n + 1].ir.key());
                assert_eq!(l.bodies[n + 1].owner, Some(n));
                if !src.contains("int a") {
                    assert_eq!(l.sites[n].unwrap().0, n + 1);
                    assert!(
                        l.inventory
                            .mapped
                            .operations
                            .iter()
                            .any(|o| o.call == Some(n) && o.owner == Some(n))
                    );
                }
            }
        }
    }
}

#[test]
fn e1d_sibling_call_never_resolves() {
    for g in [Java, Csharp] {
        for sibling in ["void g(T u) {}", "static void g(T u) {}", ""] {
            let l = lowered(
                g,
                &format!("class A {{ {sibling} void f(T u) {{ g(u); sink(u); }} }}"),
            );
            assert!(l.gaps.is_empty(), "{g:?} {:?}", l.gaps);
            assert!(
                l.inventory
                    .lexical
                    .declarations
                    .iter()
                    .all(|d| d.origin == scope::Origin::Parameter)
            );
            assert_eq!(l.sites.len(), 2);
            for (site, expected) in l.sites.iter().zip(["g", "sink"]) {
                let (body, loc) = site.unwrap();
                let b = &l.bodies[body];
                assert_eq!(b.owner, Some(usize::from(!sibling.is_empty())));
                assert!(
                    matches!(&b.ir.block(loc.block).unwrap().instrs()[loc.index as usize],
                    Instr::Call{callee:Callee::Opaque{reason:OpaqueReason::MethodOnValue,name,receiver:Some(_)},..} if name==expected)
                );
            }
        }
    }
}

#[test]
fn e1d_sibling_method_shadows_static_import() {
    use scope::{Origin, Reason};
    for (classes, barrier) in [
        ("class T {void m(){} void f(){m();}}", Reason::Dynamic),
        (
            "class T {void m(){}} class U {void f(){m();}}",
            Reason::Captured,
        ),
    ] {
        let src = format!("import static p.C.m; {classes}");
        let l = lowered(Java, &src);
        let lexical = &l.inventory.lexical;
        assert_eq!(lexical.calls.len(), 1);
        let call = &lexical.calls[0];
        let r = call.reference.unwrap();
        assert_eq!(&*lexical.references[r].key.name, "m");
        if barrier == Reason::Dynamic {
            assert!(
                !lexical.captures.iter().any(|c| matches!(
                    lexical.declarations[c.declaration].origin,
                    Origin::Import { .. }
                )),
                "{src}"
            );
        }
        assert_eq!(lexical.references[r].binding, Err(barrier), "{src}");
        assert_eq!(call.target, Err(barrier), "{src}");
        assert_eq!(
            lexical.captures.iter().any(|c| c.reference == r
                && matches!(
                    lexical.declarations[c.declaration].origin,
                    Origin::Import { .. }
                )),
            barrier == Reason::Captured,
            "{src}"
        );
        assert!(
            !l.bodies
                .iter()
                .flat_map(|b| b.ir.blocks())
                .flat_map(|b| b.instrs())
                .any(|i| matches!(
                    i,
                    Instr::Call {
                        callee: Callee::Import { .. },
                        ..
                    }
                )),
            "{src}"
        );
    }
}

fn methods_commit(g: Grammar) {
    parameter_copy(g, "T a,T b", "b", 1);
    if g == Csharp {
        parameter_copy(g, "Foo x", "x", 0);
    }
    for (form, s) in super::tests::guards(g, false).iter().enumerate() {
        let head = if g == Java {
            "class A { void f(T user,T ws)"
        } else {
            "class A { void F(T user,T ws)"
        };
        let l = lowered(g, &s.replace("class T { void f()", head));
        super::tests::assert_branch(&l, form);
        assert_eq!(l.bodies[l.sites[0].unwrap().0].owner, Some(0));
    }
    for ty in if g == Java {
        &["T"][..]
    } else {
        &["T", "var"][..]
    } {
        let src = format!(
            "class A {{ void f(T user) {{ {ty} ws = load(); if (check(ws)) {{ sink(ws); }} }} }}"
        );
        let l = lowered(g, &src);
        assert!(
            l.gaps.is_empty(),
            "{src} {:?} {:?}",
            l.gaps,
            l.inventory.mapped.unsupported
        );
        assert_eq!(
            l.sites
                .iter()
                .map(|s| s.unwrap().1.block.index())
                .collect::<Vec<_>>(),
            [0, 0, 1]
        );
    }
}
#[test]
fn e1d_java_methods_commit() {
    methods_commit(Java);
}
#[test]
fn e1d_csharp_methods_commit() {
    methods_commit(Csharp);
}

#[test]
fn e1d_return_integer_literal_is_decimal_only() {
    use veryn_core::ir::{ConstValue, Operand};
    for g in [Java, Csharp] {
        for n in ["1", "0", "10", "1L", "1_0", "0x1", "010", "0b1"] {
            let src = format!("class A {{ int f() {{ return {n}; }} }}");
            let l = lowered(g, &src);
            if matches!(n, "1" | "0" | "10") {
                assert!(l.gaps.is_empty(), "{g:?} {src} {:?}", l.gaps);
                assert!(
                    matches!(l.bodies[1].ir.blocks()[0].terminator(),Terminator::Return(Some(Operand::Const(ConstValue::Num(v)))) if v==n)
                );
            } else {
                assert_eq!(l.gaps.len(), 1, "{g:?} {src}");
                assert_eq!(l.gaps[0].owner, Some(0));
                assert_eq!(l.gaps[0].cause, UnknownCause::UnsupportedConstruct);
                assert_eq!(l.gaps[0].location.offset as usize, src.find(n).unwrap());
            }
        }
    }
}

#[test]
fn e1d_fallthrough_returns() {
    use veryn_core::ir::{Operand, UnsupportedReason};
    for g in [Java, Csharp] {
        for ty in ["void", "int"] {
            let n = if ty == "void" { "" } else { "1" };
            let src = format!("class A {{ {ty} f(T u) {{ if (check(u)) {{ return {n}; }} }} }}");
            let l = lowered(g, &src);
            assert!(l.gaps.is_empty(), "{g:?} {src} {:?}", l.gaps);
            let blocks = l.bodies[1].ir.blocks();
            assert_eq!(blocks.len(), 4);
            let end = &blocks[3];
            if ty == "void" {
                assert!(matches!(end.terminator(), Terminator::Return(None)));
            } else {
                assert!(
                    matches!(end.instrs(),[Instr::Unsupported{dst:Some(d),reason:UnsupportedReason::Expression,operands}] if operands.is_empty() && matches!(end.terminator(),Terminator::Return(Some(Operand::Local(v))) if d==v))
                );
            }
        }
    }
}

#[test]
fn e1d_csharp_local_scope() {
    for ty in ["T", "var"] {
        for body in [
            format!("{ty} ws = load(); sink(ws);"),
            format!("if (c) {{ {ty} ws = load(); sink(ws); }}"),
        ] {
            let src = format!("class A {{ void F(bool c) {{ {body} }} }}");
            let l = lowered(Csharp, &src);
            assert!(l.gaps.is_empty(), "{src} {:?}", l.gaps);
            assert_eq!(l.sites.len(), 2);
            for site in &l.sites {
                assert_eq!(l.bodies[site.unwrap().0].owner, Some(0));
            }
        }
        // A plain block has no branch join to mask a leaked declaration.
        for prefix in ["if (c)", ""] {
            let src = format!(
                "class A {{ void F(bool c) {{ {prefix} {{ {ty} ws = load(); }} sink(ws); }} }}"
            );
            let l = lowered(Csharp, &src);
            assert_eq!(l.sites, [None, None], "{src}");
            assert_eq!(l.gaps[0].owner, Some(0));
            assert_eq!(l.gaps[0].location.offset as usize, src.rfind("ws").unwrap());
        }
    }
}
#[test]
fn e1d_csharp_local_rejections() {
    for stmt in [
        "using var ws = load();",
        "await using var ws = load();",
        "const bool ws = true;",
        "ref T ws = ref x;",
        "T* ws = load();",
        "scoped T ws = load();",
    ] {
        let src = format!("class A {{ void F(T x) {{ {stmt} sink(ws); }} }}");
        let l = lowered(Csharp, &src);
        assert!(
            l.gaps
                .iter()
                .any(|g| g.owner == Some(0) && g.cause == UnknownCause::UnsupportedConstruct),
            "{src} {:?}",
            l.gaps
        );
        assert!(l.sites.iter().all(Option::is_none), "{src}");
        assert!(
            l.inventory.mapped.operations.iter().any(|o| matches!(
                o.syntax.as_str(),
                "local_declaration_statement" | "variable_declaration"
            ) && o.kind == Kind::Unsupported),
            "{src}"
        );
    }
}

#[test]
fn e1d_module_and_class_lower_nothing() {
    let l = lowered(
        Java,
        "package p; import q.B; class A { void f(T user,T ws){ if(check(user,ws)){sink(ws);} } }",
    );
    super::tests::assert_branch(&l, 0);
    let m = &l.bodies[0];
    assert_eq!(m.owner, None);
    assert_eq!(m.ir.blocks().len(), 1);
    assert!(m.ir.blocks()[0].instrs().is_empty());
    assert!(matches!(
        m.ir.blocks()[0].terminator(),
        Terminator::Return(None)
    ));
    assert!(l.sites.iter().all(|s| s.unwrap().0 == 1));
    assert_eq!(l.inventory.lexical.declarations.len(), 3);
    let l = lowered(
        Csharp,
        "namespace N { class A { void F(T user, T ws) { if (check(user,ws)) { sink(ws); } } } }",
    );
    assert!(l.bodies.is_empty());
    assert_eq!(l.sites, [None, None]);
    assert_eq!(
        l.gaps
            .iter()
            .map(|g| (g.owner, g.location.offset))
            .collect::<Vec<_>>(),
        [(None, 24), (Some(0), 24)]
    );
}

#[test]
fn e1d_java_callee_namespace() {
    for arg in ["Runnable check, T u", "T u"] {
        let decl = if arg == "T u" {
            "Runnable check = load();"
        } else {
            ""
        };
        let s = format!("class A {{ void m({arg}) {{ {decl} if (check(u)) {{ sink(u); }} }} }}");
        let l = lowered(Java, &s);
        assert_eq!(l.gaps.len(), 1);
        assert_eq!(l.gaps[0].owner, Some(0));
        assert_eq!(l.gaps[0].cause, UnknownCause::UnsupportedConstruct);
        assert_eq!(
            l.gaps[0].location.offset as usize,
            s.find("check(u)").unwrap()
        );
        assert!(l.sites.iter().all(Option::is_none));
    }
    let l = lowered(Csharp, "class A { void m(Runnable check,T u){check(u);} }");
    assert!(l.gaps.is_empty());
    assert!(matches!(
        l.bodies[1].ir.blocks()[0].instrs().last(),
        Some(Instr::Call {
            callee: Callee::Dynamic(_),
            ..
        })
    ));
}

#[test]
fn e1d_static_import_never_selects_a_target() {
    for (g, prefix, offset) in [
        (Java, "import static p.C.m;", 18),
        (Csharp, "using static N.T;", 0),
    ] {
        let l = lowered(g, &format!("{prefix} class T {{void f(){{m();}}}}"));
        assert_eq!(l.gaps.len(), 1);
        assert_eq!(
            (l.gaps[0].owner, l.gaps[0].location.offset, l.gaps[0].cause),
            (None, offset, UnknownCause::UnsupportedConstruct)
        );
        let (b, at) = l.sites[0].unwrap();
        assert_eq!(l.bodies[b].owner, Some(0));
        assert!(
            matches!(&l.bodies[b].ir.blocks()[0].instrs()[at.index as usize],Instr::Call{callee:Callee::Opaque{reason:OpaqueReason::MethodOnValue,name,receiver:Some(_)},..} if name=="m")
        );
    }
}

fn rejected(g: Grammar, method: &str, at: &str, body: bool) {
    let s = format!("class A {{ {method} void ok(T u){{sink(u);}} }}");
    let l = lowered(g, &s);
    assert_eq!(l.gaps.len(), 1, "{s} {:?}", l.gaps);
    let gap = &l.gaps[0];
    assert_eq!(
        (gap.cause, gap.owner, gap.location.offset as usize),
        (
            UnknownCause::UnsupportedConstruct,
            body.then_some(0),
            s.find(at).unwrap()
        ),
        "{s}"
    );
    let op = &l.inventory.mapped.operations[gap.operation.unwrap()];
    assert_eq!(op.kind, Kind::Unsupported, "{s}");
    assert_eq!(op.location, gap.location);
    let (b, _) = l.sites.last().unwrap().unwrap();
    assert_eq!(l.bodies[b].owner, Some(usize::from(body)));
    assert_eq!(l.bodies[b].ir.key().qualified_symbol(), "ok");
    assert_eq!(l.sites.iter().flatten().count(), 1);
    assert_eq!(l.bodies.len(), 1 + usize::from(body));
}

#[test]
fn e1d_modifier_allowlist() {
    for g in [Java, Csharp] {
        let class = if g == Java {
            &["public", "protected", "private", "static", "final"][..]
        } else {
            &[
                "public",
                "protected",
                "private",
                "static",
                "internal",
                "sealed",
            ][..]
        };
        for m in class {
            let l = lowered(g, &format!("{m} class A {{ void f(){{}} }}"));
            assert!(l.gaps.is_empty(), "{g:?} {m}");
            assert_eq!(l.bodies.len(), 2);
        }
        let extra = if g == Java {
            &["@Override", "@Override public"][..]
        } else {
            &["virtual", "override"][..]
        };
        for m in class.iter().chain(extra) {
            let l = lowered(g, &format!("class A {{ {m} void f(){{}} void ok(){{}} }}"));
            assert!(l.gaps.is_empty(), "{g:?} {m} {:?}", l.gaps);
            assert_eq!(l.bodies.len(), 3);
        }
        let bad = if g == Java {
            &[
                "@PreAuthorize(\"x\")",
                "@Secured(\"x\")",
                "@Deprecated",
                "@Override()",
                "@other.Override",
                "synchronized",
                "default",
                "strictfp",
                "volatile",
                "transient",
            ][..]
        } else {
            &[
                "[Authorize]",
                "[AllowAnonymous]",
                "[Obsolete]",
                "async",
                "unsafe",
                "partial",
                "new",
                "readonly",
                "volatile",
            ][..]
        };
        for m in bad {
            rejected(g, &format!("{m} void f(){{}}"), m, true);
        }
        for m in ["abstract", if g == Java { "native" } else { "extern" }] {
            rejected(g, &format!("{m} void f();"), m, false);
        }
    }
    rejected(Java, "public @Deprecated void f(){}", "@Deprecated", true);
}

#[test]
fn e1d_rejected_forms() {
    for g in [Java, Csharp] {
        let params = if g == Java {
            &["T... u", "A this", "T u[]", "@Deprecated T u"][..]
        } else {
            &[
                "ref T u",
                "out T u",
                "in T u",
                "params T[] u",
                "this T u",
                "scoped T u",
                "T u = null",
                "[Obsolete] T u",
            ][..]
        };
        for p in params {
            rejected(g, &format!("void f({p}){{}}"), p, true);
        }
        rejected(g, "void f();", ";", false);
        let containers = if g == Java {
            &["enum A { ; void f(){} }", "abstract class A { void f(){} }"][..]
        } else {
            &[
                "partial class A { void f(){} }",
                "class A(T x) { void f(){} }",
                "class A : B(x) { void f(){} }",
                "struct A { void f(){} }",
                "enum A { X }",
            ][..]
        };
        for s in containers.iter().chain(&[
            "class A<T> { void f(){} }",
            "interface A { void f(){} }",
            "record A() { void f(){} }",
        ]) {
            let l = lowered(g, s);
            assert!(l.bodies.is_empty(), "{s}");
            assert_eq!(l.gaps.len(), 1 + l.inventory.mapped.index.definitions.len());
            assert!(
                l.gaps
                    .iter()
                    .all(|g| g.cause == UnknownCause::UnsupportedConstruct),
                "{s} {:?}",
                l.gaps
            );
        }
        for stmt in [
            "T x;",
            "T x = load(), y = load();",
            "T x[] = load();",
            "this.m();",
            if g == Java { "super.m();" } else { "base.m();" },
        ] {
            let l = lowered(g, &format!("class A {{void f(){{{stmt}}}}}"));
            assert!(l.bodies.iter().all(|b| b.owner.is_none()), "{g:?} {stmt}");
            assert!(l.sites.iter().all(Option::is_none));
            assert!(!l.gaps.is_empty());
        }
    }
    rejected(Java, "<T> void f(){}", "<T>", true);
    rejected(Java, "void f()[] {}", "[]", true);
    rejected(Csharp, "void f<T>(){}", "<T>", true);
    rejected(Csharp, "void f<T>() where T : B {}", "<T>", true);
    rejected(Csharp, "T f() => x;", "=>", true);
    for (g, s) in [
        (
            Java,
            "class A extends B implements I { void f(final T u) throws E { sink(u); } }",
        ),
        (Csharp, "class A : B, I { void f(T u){sink(u);} }"),
    ] {
        let l = lowered(g, s);
        assert!(l.gaps.is_empty(), "{s} {:?}", l.gaps);
        assert_eq!(l.sites[0].unwrap().0, 1);
    }
}

#[test]
fn e1d_type_positions_positional() {
    let s = "class A { void F(user u) { sink(user); } }";
    let l = lowered(Csharp, s);
    let occurrences = l
        .inventory
        .mapped
        .operations
        .iter()
        .filter(|o| &s[o.span.clone()] == "user")
        .map(|o| o.kind)
        .collect::<Vec<_>>();
    assert_eq!(occurrences, [Kind::Trivia, Kind::Transparent, Kind::Name]);
    assert_eq!(l.gaps[0].location.offset, 32);
    assert_eq!(l.sites, [None]);
    for (g, ty) in [(Java, "List<@Ann(call()) T>"), (Csharp, "T[call()]")] {
        let l = lowered(g, &format!("class A {{ void f({ty} x){{}} }}"));
        assert!(l.inventory.mapped.operations.is_empty());
        assert_eq!(l.sites, [None]);
        assert!(l.bodies.is_empty());
        assert_eq!(l.gaps.len(), 2);
        assert!(
            l.gaps
                .iter()
                .all(|g| g.cause == UnknownCause::UnsupportedConstruct && g.operation.is_none())
        );
    }
    parameter_copy(Csharp, "Foo x", "x", 0);
}

fn parameter_copy(g: Grammar, params: &str, arg: &str, index: usize) {
    use veryn_core::ir::Operand;
    let s = format!("class A {{ void F({params}) {{ sink({arg}); }} }}");
    let l = lowered(g, &s);
    assert!(l.gaps.is_empty(), "{s}");
    assert_eq!(l.inventory.lexical.declarations.len(), index + 1);
    assert!(
        l.inventory
            .mapped
            .operations
            .iter()
            .all(|o| o.kind != Kind::Name || &s[o.span.clone()] != "Foo")
    );
    let ir = &l.bodies[1].ir;
    assert_eq!(ir.params().len(), index + 1);
    assert!(
        matches!(ir.blocks()[0].instrs(),[Instr::Assign{dst,src:Operand::Local(src)},Instr::Unsupported{..},Instr::Call{args,..}]
        if *src==ir.params()[index] && args.as_slice()==[Operand::Local(*dst)])
    );
}

#[test]
fn e1d_member_rejection_node_local() {
    for (g, member, nested, defined) in [
        (Java, "A() { init(); }", 1, true),
        (Csharp, "A() { init(); }", 1, true),
        (Csharp, "~A(){ done(); }", 1, true),
        (Java, "T g = load();", 1, false),
        (Csharp, "T g = load();", 1, false),
        (Java, "static { init(); }", 1, false),
        (Java, "{ init(); }", 1, false),
        (Csharp, "T P { get { return read(); } }", 1, false),
        (Csharp, "T this[int i] { get { return read(); } }", 1, false),
        (Csharp, "event D E;", 0, false),
        (
            Csharp,
            "event D E { add { sub(); } remove { unsub(); } }",
            2,
            false,
        ),
        (
            Csharp,
            "public static A operator +(A x, A y) { return sum(x,y); }",
            1,
            false,
        ),
    ] {
        let s = format!("class A {{ {member} void f(T u) {{ if (check(u)) {{ sink(u); }} }} }}");
        let l = lowered(g, &s);
        let m = &l.inventory.mapped;
        assert_eq!(l.bodies.len(), 1, "{s} {:?}", l.gaps);
        let f = usize::from(defined);
        assert_eq!(l.bodies[0].owner, Some(f));
        assert_eq!(l.bodies[0].ir.key().qualified_symbol(), "f");
        assert_eq!(l.gaps.len(), 1 + f, "{s}");
        for (n, gap) in l.gaps.iter().enumerate() {
            assert_eq!(gap.owner, n.checked_sub(1));
            let op = &m.operations[gap.operation.unwrap()];
            assert_eq!(op.kind, Kind::Unsupported);
            assert_eq!(&s[op.span.clone()], member, "{s}");
            assert_eq!(gap.cause, UnknownCause::UnsupportedConstruct);
            assert_eq!(gap.location, op.location);
        }
        if defined {
            assert_eq!(m.index.definitions[0].key.qualified_symbol(), "A");
        }
        assert_eq!(l.sites.len(), nested + 2);
        assert!(l.sites[..nested].iter().all(Option::is_none));
        assert_eq!(
            l.sites[nested..]
                .iter()
                .map(|s| s.unwrap().1.block.index())
                .collect::<Vec<_>>(),
            [0, 1]
        );
        for i in 0..nested {
            let op = m.operations.iter().find(|o| o.call == Some(i)).unwrap();
            assert_eq!(op.owner, defined.then_some(0));
        }
    }
}

#[test]
fn e1d_nested_identity_probes() {
    for g in [Java, Csharp] {
        let l = lowered(g, "class A { void f() { new B(sink(x)); } }");
        assert_eq!(l.sites, [None, None]);
        assert!(l.bodies.iter().all(|b| b.owner.is_none()));
        assert_eq!(l.gaps.last().unwrap().owner, Some(0));
        assert_eq!(l.inventory.mapped.operations.is_empty(), g == Csharp);
        for (s, owner) in [
            ("class A { int g = sink(x); void f() {} }", 0),
            (
                "class A { class B { void h() { sink(x); } } void f() {} }",
                1,
            ),
        ] {
            let l = lowered(g, s);
            assert_eq!(l.sites, [None]);
            assert_eq!(l.bodies.len(), 1);
            assert_eq!(l.bodies[0].owner, Some(owner));
            assert_eq!(l.gaps.len(), 1 + owner);
            let call = l
                .inventory
                .mapped
                .operations
                .iter()
                .find(|o| o.call == Some(0))
                .unwrap();
            assert_eq!(call.owner, owner.checked_sub(1));
            assert_eq!(&s[call.span.clone()], "sink(x)");
        }
    }
}

#[test]
fn receiver_evaluated_before_arguments_in_method() {
    for g in [Java, Csharp] {
        let l = lowered(g, "class A { void f(){recv().m(a(),b());} }");
        assert!(l.gaps.is_empty());
        assert_eq!(l.sites.len(), 4);
        assert!(l.sites.iter().all(|s| s.unwrap().0 == 1));
        let calls: Vec<_> = l.bodies[1].ir.blocks()[0]
            .instrs()
            .iter()
            .filter_map(|i| match i {
                Instr::Call {
                    callee:
                        Callee::Opaque {
                            name,
                            reason: OpaqueReason::MethodOnValue,
                            receiver: Some(_),
                        },
                    ..
                } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(calls, ["recv", "a", "b", "m"]);
    }
}

#[test]
fn e1d_baseline_unchanged() {
    let path = RepoPath::new("demo").unwrap();
    for (g, s) in [
        (Typescript, "class A { f(u: T) { sink(u); } }"),
        (Tsx, "class A { f(u: T) { return <X x={u}/>; } }"),
        (Python, "class A:\n def f(self, u):\n  sink(u)\n"),
    ] {
        let walk = map(g, &path, s.as_bytes());
        let ir = lower::lower(g, &path, s.as_bytes());
        let digest = |s: String| veryn_core::id::ContentDigest::of_bytes(s.as_bytes()).to_string();
        let w = digest(format!("{walk:?}"));
        let l = digest(format!("{ir:?}"));
        let expected = match g {
            Typescript => (
                "b3:0446df2663883af9e4f8d018770887e84b26d7f31ee63a6abdb0247e9359b04d",
                "b3:f1425c67eea5947bb5aa1626087c5ad691f41104f7e62ddedfe8e7f2506b7b02",
            ),
            Tsx => (
                "b3:0355649bb71a74b4d7d6032bb6d55cfd7a5394691d5ad42c32166f76760660ca",
                "b3:c80555df3cfc042afa93f9a5bc244ae26c19e880bc671fe524556d1d17ba2181",
            ),
            Python => (
                "b3:031504ca3add9edd3103b5480a5f6d3375a51b63ca1fe91effa4d9c1c161e739",
                "b3:b20affcd2265e7e89759544547d728c6be00b6409e4cb14051685c47ce98e5d7",
            ),
            _ => unreachable!(),
        };
        assert_eq!((w.as_str(), l.as_str()), expected, "{g:?}");
    }
}

/// The binding of a reference, if one was found.
type Binding = Option<Result<usize, scope::Reason>>;

/// The `Callee::Import` targets in lowering order, and the binding of the
/// first reference spelled `name`.
fn static_import(g: Grammar, src: &str, name: &str) -> (Vec<(String, String)>, Binding) {
    let l = lowered(g, src);
    let targets = l
        .bodies
        .iter()
        .flat_map(|b| b.ir.blocks())
        .flat_map(|b| b.instrs())
        .filter_map(|i| match i {
            Instr::Call {
                callee:
                    Callee::Import {
                        specifier,
                        imported_name,
                        member_path,
                    },
                ..
            } => {
                assert!(member_path.is_empty(), "{src}");
                Some((specifier.clone(), imported_name.to_string()))
            }
            _ => None,
        })
        .collect();
    let binding = l
        .inventory
        .lexical
        .references
        .iter()
        .find(|r| &*r.key.name == name)
        .map(|r| r.binding);
    (targets, binding)
}

const IMPORT_M: &str = "import static p.C.m;";
const STATIC_F: &str = "static void f(int a){ m(a); }";

fn admitted(src: &str) {
    assert_eq!(
        static_import(Java, src, "m").0,
        [("p.C".to_owned(), "m".to_owned())],
        "{src}"
    );
}

#[test]
fn wave1_s_java_import_identity() {
    let src = "import static p.q.A.check; import static p.r.B.publish; \
        final class T { static void f(U u, D d){ check(u, d); publish(d); } }";
    let l = lowered(Java, src);
    assert!(l.gaps.is_empty(), "{:?}", l.gaps);
    let calls: Vec<(&Callee, &Vec<veryn_core::ir::Operand>)> = l
        .bodies
        .iter()
        .flat_map(|b| b.ir.blocks())
        .flat_map(|b| b.instrs())
        .filter_map(|i| match i {
            Instr::Call { callee, args, .. } => Some((callee, args)),
            _ => None,
        })
        .collect();
    let [(check, check_args), (publish, publish_args)] = calls.as_slice() else {
        panic!("{calls:?}");
    };
    assert!(
        matches!(check, Callee::Import { specifier, imported_name, member_path }
        if specifier == "p.q.A" && &**imported_name == "check" && member_path.is_empty())
    );
    assert!(
        matches!(publish, Callee::Import { specifier, imported_name, member_path }
        if specifier == "p.r.B" && &**imported_name == "publish" && member_path.is_empty())
    );
    // Arity and argument order: check(u, d) reads two distinct values.
    assert_eq!(check_args.len(), 2);
    assert_eq!(publish_args.len(), 1);
    assert_ne!(check_args[0], check_args[1]);
    // `check(u, d)` and `publish(d)`: the second argument of the first call and
    // the only argument of the second call read the same parameter.
    let read = |arg: &veryn_core::ir::Operand| {
        l.bodies
            .iter()
            .flat_map(|b| b.ir.blocks())
            .flat_map(|b| b.instrs())
            .find_map(|i| match i {
                Instr::Assign { dst, src } if *arg == veryn_core::ir::Operand::Local(*dst) => {
                    Some(src.clone())
                }
                _ => None,
            })
            .expect("an argument reads a parameter")
    };
    assert_eq!(read(&check_args[1]), read(&publish_args[0]));
    assert_ne!(read(&check_args[0]), read(&publish_args[0]));
    for (site, offset) in l.sites.iter().zip([
        src.find("check(u").unwrap(),
        src.find("publish(d)").unwrap(),
    ]) {
        let (b, at) = site.unwrap();
        assert_eq!(l.bodies[b].owner, Some(0));
        let Instr::Call { .. } =
            &l.bodies[b].ir.block(at.block).unwrap().instrs()[at.index as usize]
        else {
            panic!("{src}");
        };
        assert!(
            l.inventory
                .mapped
                .operations
                .iter()
                .any(|o| o.syntax == "method_invocation" && o.span.start == offset)
        );
    }
    // The imported owner is part of the identity.
    assert_eq!(
        static_import(Java, &src.replace("p.q.A.check", "p.q.Z.check"), "check").0,
        [
            ("p.q.Z".to_owned(), "check".to_owned()),
            ("p.r.B".to_owned(), "publish".to_owned())
        ]
    );
}

#[test]
fn wave1_s_java_scope_barriers() {
    use scope::Reason::*;
    admitted(&format!("{IMPORT_M} final class T {{ {STATIC_F} }}"));
    admitted(&format!(
        "{IMPORT_M} public final class T {{ static void g(){{}} {STATIC_F} }}"
    ));
    // Every field declaration is a member-level gap: the file stays gapped.
    assert_eq!(
        static_import(
            Java,
            &format!("{IMPORT_M} final class T {{ static int k; {STATIC_F} }}"),
            "m"
        ),
        (vec![], Some(Err(Unsupported)))
    );
    for (src, binding) in [
        // instance-method twin
        (format!("{IMPORT_M} final class T {{ void f(int a){{ m(a); }} }}"), Some(Err(Captured))),
        // sibling overload, same-name field
        (format!("{IMPORT_M} final class T {{ static void m(int x, int y){{}} {STATIC_F} }}"), Some(Err(Dynamic))),
        (format!("{IMPORT_M} final class T {{ static int m; {STATIC_F} }}"), Some(Err(Dynamic))),
        // local and parameter of that spelling
        (format!("{IMPORT_M} final class T {{ static void f(int a){{ int m = 1; m(a); }} }}"), Some(Err(Dynamic))),
        (format!("{IMPORT_M} final class T {{ static void f(int m){{ m(m); }} }}"), Some(Ok(1))),
        // nested host, extends host, implements host, type parameters
        (format!("{IMPORT_M} final class O {{ static final class T {{ {STATIC_F} }} }}"), Some(Err(Dynamic))),
        (format!("{IMPORT_M} final class T extends B {{ {STATIC_F} }}"), Some(Err(Dynamic))),
        (format!("{IMPORT_M} final class T implements I {{ {STATIC_F} }}"), Some(Err(Dynamic))),
        (format!("{IMPORT_M} final class T<X> {{ {STATIC_F} }}"), Some(Err(Unsupported))),
        // Object method name
        ("import static p.C.toString; final class T { static void f(int a){ m(a); toString(a); } }".to_owned(), Some(Err(Unbound))),
        // star import alone, star beside the single import
        (format!("import static p.C.*; final class T {{ {STATIC_F} }}"), Some(Err(Dynamic))),
        (format!("{IMPORT_M} import static p.D.*; final class T {{ {STATIC_F} }}"), Some(Err(Captured))),
        // duplicate import, type-import collision
        (format!("{IMPORT_M} import static p.D.m; final class T {{ {STATIC_F} }}"), Some(Err(Conflict))),
        (format!("{IMPORT_M} import q.m; final class T {{ {STATIC_F} }}"), Some(Err(Conflict))),
        // Unicode escape, malformed qualifier
        (format!("import static p.\\u0043.m; final class T {{ {STATIC_F} }}"), Some(Err(Unsupported))),
        (format!("import static p..C.m; final class T {{ {STATIC_F} }}"), Some(Err(Unsupported))),
        // record host with a component of that name, enum host
        (format!("{IMPORT_M} record T(int m) {{ {STATIC_F} }}"), Some(Err(Dynamic))),
        (format!("{IMPORT_M} enum T {{ A; {STATIC_F} }}"), Some(Err(Dynamic))),
        // anonymous class body that declares the name, lambda body
        (format!("{IMPORT_M} final class T {{ static void f(int a){{ new Object(){{ void m(int x){{}} void g(){{ m(1); }} }}; }} }}"), Some(Err(Dynamic))),
        (format!("{IMPORT_M} final class T {{ static void f(int a){{ Runnable r = () -> m(a); }} }}"), Some(Err(Captured))),
    ] {
        assert_eq!(static_import(Java, &src, "m"), (vec![], binding), "{src}");
    }
}

#[test]
fn java_static_import_same_name_member_blocks() {
    for member in [
        "static void m(int x, int y, int z){}",
        "void m(){}",
        "private static int m(String s){ return 0; }",
    ] {
        let src = format!("{IMPORT_M} final class T {{ {member} {STATIC_F} }}");
        assert_eq!(static_import(Java, &src, "m").0, vec![], "{src}");
    }
}

/// One use that cannot be admitted leaves every use of the import opaque.
#[test]
fn java_static_import_mixed_uses_block() {
    for other in [
        "void g(int a){ m(a); }",
        "static void g(int a){ Runnable r = () -> m(a); }",
    ] {
        for body in [format!("{STATIC_F} {other}"), format!("{other} {STATIC_F}")] {
            let src = format!("{IMPORT_M} final class T {{ {body} }}");
            assert_eq!(static_import(Java, &src, "m").0, vec![], "{src}");
        }
    }
    // An anonymous class body in a sibling method cannot change what the call
    // in `f` means, and the call inside that body gets no target of its own.
    admitted(&format!(
        "{IMPORT_M} final class T {{ {STATIC_F} static void g(int a){{ new Object(){{ void h(){{ m(1); }} }}; }} }}"
    ));
}

#[test]
fn java_static_import_sibling_body_gap_admits() {
    admitted(&format!(
        "{IMPORT_M} final class T {{ static void g(){{ try {{ }} catch (E e) {{ }} }} {STATIC_F} }}"
    ));
    admitted(&format!(
        "{IMPORT_M} final class T {{ static void g(){{ for (String s : xs) {{ }} }} {STATIC_F} }}"
    ));
    // A constructor body is not a `block`; its gaps keep the file gapped.
    assert_eq!(
        static_import(
            Java,
            &format!(
                "{IMPORT_M} final class T {{ T(){{ for (String s : xs) {{ }} }} {STATIC_F} }}"
            ),
            "m"
        )
        .0,
        vec![]
    );
}

#[test]
fn java_static_import_local_class_same_name_admits() {
    admitted(&format!(
        "{IMPORT_M} final class T {{ static void g(){{ class L {{ void m(int x){{}} }} }} {STATIC_F} }}"
    ));
}

#[test]
fn java_static_import_gap_placements_block() {
    use scope::Reason::Unsupported;
    for other in [
        // field initializer, initializer block, member-level nested class,
        // class header, member header
        "final class O { static String k = \"x\"; }",
        "final class O { static { g(\"x\"); } }",
        "final class O { static class N { void g(){ try { } catch (E e) { } } } }",
        "@A(\"x\") final class O { }",
        "final class O { static void g(@A(\"x\") int y){} }",
    ] {
        let src = format!("{IMPORT_M} {other} final class T {{ {STATIC_F} }}");
        assert_eq!(
            static_import(Java, &src, "m"),
            (vec![], Some(Err(Unsupported))),
            "{src}"
        );
    }
    admitted(&format!(
        "{IMPORT_M} final class O {{ static void g(){{ String k = \"x\"; }} }} final class T {{ {STATIC_F} }}"
    ));
}

/// Java decodes a Unicode escape before it recognizes comments, so the text
/// after one can be code that the parse shows as a comment. No static import
/// binds in a file that contains a backslash followed by `u`.
#[test]
fn java_static_import_unicode_escape_blocks() {
    use scope::Reason::Unsupported;
    let file = |before: &str, member: &str, tail: &str| {
        format!(
            "{before}{IMPORT_M}\nfinal class T {{\n{member}\nstatic void f(int a, int b){{ m(a); {tail}\n }}\n}}\n"
        )
    };
    for src in [
        // A hidden member of the same name.
        file("", r"// \u000a static void m(int x){}", ""),
        // A hidden write after the call: line feed, carriage return, several u.
        file("", "", r"// \u000a a = b;"),
        file("", "", r"// \u000d a = b;"),
        file("", "", r"// \uuu000a a = b;"),
        // A block comment closed by an escaped asterisk.
        file("", "", r"/* \u002a/ a = b; /* */"),
        // A hidden import above the package line.
        file("// \\u000a import static p.D.m;\npackage q;\n", "", ""),
        // An escape in a string, and an escaped backslash, are refused too.
        file("", "", r#"String s = "caf\u00e9";"#),
        file("", "", r"// \\u000a a = b;"),
    ] {
        assert!(src.contains(r"\u"), "{src}");
        assert_eq!(
            static_import(Java, &src, "m"),
            (vec![], Some(Err(Unsupported))),
            "{src}"
        );
    }
    // Controls: no escape, an ordinary comment in each place, CRLF endings.
    let plain = file("", "", "");
    let comments = file(
        "// import static p.D.m;\npackage q;\n",
        "// static void m(int x){}",
        "/* a = b; */ // a = b;",
    );
    admitted(&plain);
    admitted(&comments);
    admitted(&comments.replace('\n', "\r\n"));
}

#[test]
fn wave1_s_csharp_static_boundary() {
    use scope::Reason::*;
    let call = "class T { static void f(int a){ m(a); } }";
    let l = lowered(Csharp, call);
    let (b, _) = l.sites[0].unwrap();
    assert_eq!((l.bodies[b].owner, l.sites.len()), (Some(0), 1));
    for (usings, binding) in [
        ("", Err(Dynamic)),
        ("using static N.T;", Err(Dynamic)),
        ("using static N.T; using static N.U;", Err(Dynamic)),
        ("using X = N.T;", Err(Dynamic)),
        ("global using static N.T;", Err(Dynamic)),
    ] {
        let src = format!("{usings} {call}");
        assert_eq!(
            static_import(Csharp, &src, "m"),
            (vec![], Some(binding)),
            "{src}"
        );
        let l = lowered(Csharp, &src);
        let (b, at) = l.sites[0].unwrap();
        assert!(
            matches!(&l.bodies[b].ir.blocks()[0].instrs()[at.index as usize],
                Instr::Call { callee: Callee::Opaque { reason: OpaqueReason::MethodOnValue, name, .. }, .. } if name == "m"),
            "{src}"
        );
    }
}

/// Python decodes a file with the encoding that a comment on line 1 or 2
/// declares, and some encodings turn text in a comment into code. The whole
/// file is then one gap, unless the encoding reads the same text as UTF-8.
#[test]
fn python_source_encoding_blocks() {
    let gaps = |src: &str| {
        lowered(Python, src)
            .inventory
            .lexical
            .unsupported
            .iter()
            .filter(|g| g.operation.is_none())
            .cloned()
            .collect::<Vec<_>>()
    };
    let file_gap = [scope::Gap {
        operation: None,
        reason: scope::Reason::Unsupported,
        reach: scope::Reach::File,
    }];
    let body = "def f(a):\n    g(a)\n";
    let accent = "def f(a):\n    g(a, 'caf\u{e9}')\n";
    let refused = [
        // Names, in any spelling. Harmless unknown names are refused too.
        format!("# -*- coding: utf-7 -*-\n{body}"),
        format!("# -*- coding: UTF_7 -*-\n{body}"),
        format!("# coding=u7\n{body}"),
        format!("# coding: unicode_escape\n{body}"),
        format!("# coding: raw_unicode_escape\n{body}"),
        format!("# coding: cp1252\n{body}"),
        format!("# coding: utf-8-unix\n{body}"),
        // Line 2, after a comment, an empty line and a docstring.
        format!("#!/usr/bin/env python3\n# coding: utf-7\n{body}"),
        format!("\n# coding: utf-7\n{body}"),
        format!("\"\"\"d\"\"\"\n# coding: utf-7\n{body}"),
        // Other forms of the comment line.
        format!("# vim: set fileencoding=utf-7 :\n{body}"),
        format!("\x0c\t# coding: utf-7\n{body}"),
        format!("# coding:\t utf-7\n{body}"),
        format!("# coding: ! coding: utf-7\n{body}"),
        format!("\u{feff}# coding: utf-7\n{body}"),
        format!("#\n# coding: utf-7\n{body}").replace('\n', "\r\n"),
        // These agree with UTF-8 on ASCII text only.
        format!("# coding: latin-1\n{accent}"),
        format!("# coding: ascii\n{accent}"),
    ];
    for src in &refused {
        assert_eq!(gaps(src), file_gap, "{src:?}");
    }
    let admitted = [
        body.to_owned(),
        accent.to_owned(),
        format!("# coding: utf-8\n{accent}"),
        format!("# coding: UTF8\n{body}"),
        format!("# coding: utf_8\n{body}"),
        format!("# coding: latin-1\n{body}"),
        format!("# coding: ISO_8859-1\n{body}"),
        format!("# coding=us-ascii\n{body}"),
        format!("# coding standards apply\n{body}"),
        format!("#\n#\n# coding: utf-7\n{body}"),
        format!("#\n#\n# coding: utf-7\n{body}").replace('\n', "\r\n"),
        format!("x = dict(encoding=\"utf-7\")\n{body}"),
    ];
    for src in &admitted {
        assert_eq!(gaps(src), [], "{src:?}");
    }
}
