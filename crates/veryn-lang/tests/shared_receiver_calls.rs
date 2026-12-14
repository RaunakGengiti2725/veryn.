use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    ir::{Callee, Instr, OpaqueReason},
};
use veryn_lang::{
    shared::{
        Kind, Role,
        lower::{Lowered, lower},
        scope::{Import, Origin, Reason},
    },
    universal::Grammar::{self, *},
};

fn run(g: Grammar, s: &str) -> Lowered {
    lower(g, &RepoPath::new("demo").unwrap(), s.as_bytes()).unwrap()
}

const NESTED: &[(Grammar, &str)] = &[
    (Typescript, "recv().m(a(),b());"),
    (Java, "recv().m(a(),b());"),
    (Csharp, "recv().m(a(),b());"),
    (Php, "<?php recv()->m(a(),b());"),
    (Ruby, "recv().m(a(),b())"),
    (Go, "recv().m(a(),b())\n"),
];

#[test]
fn receiver_call_matches_typescript_shape() {
    let mut reference = None;
    for &(g, s) in NESTED {
        let u = run(g, s);
        let m = &u.inventory.mapped;
        assert!(m.unsupported.is_empty(), "{g:?} {:?}", m.unsupported);
        let shape: Vec<_> = m
            .operand_order
            .iter()
            .filter_map(|&i| {
                let o = &m.operations[i];
                if matches!(o.kind, Kind::Trivia | Kind::Module | Kind::Transparent) {
                    return None;
                }
                let mut root = o;
                while let Some(p) = root
                    .parent
                    .filter(|&p| m.operations[p].kind == Kind::Transparent)
                {
                    root = &m.operations[p];
                }
                Some((o.kind, root.role, &s[o.span.clone()]))
            })
            .collect();
        assert!(
            shape.contains(&(
                Kind::Member,
                Role::Callee,
                if g == Php { "recv()->m" } else { "recv().m" }
            )),
            "{g:?} {shape:?}"
        );
        let roles: Vec<_> = shape.iter().map(|&(k, r, _)| (k, r)).collect();
        assert_eq!(
            reference.get_or_insert_with(|| roles.clone()),
            &roles,
            "{g:?}"
        );
    }
}

#[test]
fn receiver_evaluated_before_arguments() {
    for &(g, s) in NESTED {
        let u = run(g, s);
        let m = &u.inventory.mapped;
        let order: Vec<_> = m
            .operand_order
            .iter()
            .map(|&i| &m.operations[i])
            .filter(|o| o.kind == Kind::Call)
            .map(|o| &s[o.span.clone()])
            .collect();
        assert_eq!(
            order,
            [
                "recv()",
                "a()",
                "b()",
                if g == Php {
                    "recv()->m(a(),b())"
                } else {
                    "recv().m(a(),b())"
                }
            ],
            "{g:?}"
        );
        if g == Csharp {
            continue;
        }
        if matches!(g, Php | Ruby) {
            assert_gap(&u, s, "recv()");
            continue;
        }
        assert_eq!(u.sites.iter().flatten().count(), 4);
        let calls: Vec<_> = u
            .bodies
            .iter()
            .flat_map(|b| b.ir.blocks())
            .flat_map(|b| b.instrs())
            .filter_map(|i| match i {
                Instr::Call { callee, .. } => Some(callee),
                _ => None,
            })
            .collect();
        assert!(
            matches!(calls.as_slice(),[Callee::Opaque{name:r,..},Callee::Opaque{name:a,..},Callee::Opaque{name:b,..},Callee::Opaque{name,reason:OpaqueReason::MethodOnValue,receiver:Some(_)}] if r=="recv" && a=="a" && b=="b" && name=="m"),
            "{g:?} {calls:?} {:?}",
            u.gaps
        );
    }
}

fn dynamic(g: Grammar, s: &str) {
    let u = run(g, s);
    let calls = &u.inventory.lexical.calls;
    assert_eq!(calls.len(), 1, "{s}");
    assert!(calls[0].property.is_some(), "{s}");
    assert_eq!(calls[0].target, Err(Reason::Dynamic), "{s}");
    assert!(calls[0].reference.is_none());
}
#[test]
fn ruby_constant_receiver_is_dynamic() {
    dynamic(Ruby, "Auth.check(x)");
}
#[test]
fn php_late_static_binding_is_dynamic() {
    for word in ["self", "static", "parent"] {
        let s = format!("<?php {word}::m($x);");
        dynamic(Php, &s);
        let u = run(Php, &s);
        assert_gap(&u, &s, word);
        let ops = &u.inventory.mapped.operations;
        let property = u.inventory.lexical.calls[0].property.unwrap();
        let receiver = ops.iter().find(|op| op.role == Role::Receiver).unwrap();
        assert_eq!(receiver.parent, ops[property].parent);
        assert_eq!(receiver.syntax, "relative_scope");
        assert_eq!(&s[receiver.span.clone()], word);
    }
}
fn reject(g: Grammar, s: &str, syntax: &str, fragment: &str) {
    let u = run(g, s);
    let diagnostics = &u.inventory.mapped.unsupported;
    assert_eq!(
        diagnostics
            .iter()
            .filter(|d| d.syntax == syntax
                && &s[d.span.clone()] == fragment
                && d.cause == veryn_core::evidence::UnknownCause::UnsupportedConstruct)
            .count(),
        1,
        "{s} {diagnostics:?}"
    );
    assert!(!u.gaps.is_empty(), "{s}");
    assert!(u.sites.iter().all(Option::is_none), "{s}");
}
#[test]
fn nullsafe_calls_follow_optional_or_reject() {
    reject(
        Php,
        "<?php recv()?->m();",
        "nullsafe_member_call_expression",
        "recv()?->m()",
    );
    reject(Ruby, "recv()&.m()", "call", "recv()&.m()");
}
#[test]
fn ruby_call_without_arguments_unchanged() {
    reject(Ruby, "ws.id", "call", "ws.id");
}
#[test]
fn dropped_operand_gate_still_rejects_other_layouts() {
    reject(Java, "recv().<T>m();", "method_invocation", "recv().<T>m()");
    reject(Php, "<?php C::m(...$x);", "variadic_unpacking", "...$x");
    reject(Php, "<?php C::m(&$x);", "reference_modifier", "&");
}

fn assert_gap(u: &Lowered, s: &str, fragment: &str) {
    assert_eq!(u.gaps.len(), 1, "{s} {:?}", u.gaps);
    let gap = &u.gaps[0];
    assert_eq!(gap.cause, UnknownCause::UnsupportedConstruct);
    assert_eq!(gap.owner, None);
    let op = &u.inventory.mapped.operations[gap.operation.unwrap()];
    assert_eq!(op.location, gap.location);
    assert_eq!(&s[op.span.clone()], fragment);
    assert!(u.sites.iter().all(Option::is_none));
    assert!(
        u.bodies
            .iter()
            .flat_map(|b| b.ir.blocks())
            .flat_map(|b| b.instrs())
            .all(|i| !matches!(i, Instr::Call { .. }))
    );
}

#[test]
fn nested_call_sites_follow_receiver_order() {
    for (g, s, outer) in [
        (Typescript, "recv().m(arg());", "recv().m(arg())"),
        (Java, "recv().m(arg());", "recv().m(arg())"),
        (Go, "recv().m(arg())\n", "recv().m(arg())"),
        (Php, "<?php recv()->m(arg());", "recv()->m(arg())"),
        (Ruby, "recv().m(arg())", "recv().m(arg())"),
    ] {
        let u = run(g, s);
        let m = &u.inventory.mapped;
        let order: Vec<_> = m
            .operand_order
            .iter()
            .map(|&i| &m.operations[i])
            .filter(|op| op.kind == Kind::Call)
            .map(|op| &s[op.span.clone()])
            .collect();
        assert_eq!(order, ["recv()", "arg()", outer]);
        assert_eq!(u.sites.len(), 3);
        if matches!(g, Php | Ruby) {
            assert_gap(&u, s, "recv()");
        } else {
            assert!(u.gaps.is_empty());
            assert_eq!(u.sites.iter().flatten().count(), 3);
        }
    }
}

fn php_use_gap(s: &str) {
    dynamic(Php, s);
    let u = run(Php, s);
    let call = &u.inventory.lexical.calls[0];
    let property = call.property.unwrap();
    let ops = &u.inventory.mapped.operations;
    assert_eq!(&s[ops[property].span.clone()], "publish");
    let member = ops[property].parent.unwrap();
    assert_eq!(ops[member].kind, Kind::Member);
    assert_eq!(ops[member].role, Role::Callee);
    assert_eq!(ops[member].parent, Some(call.operation));
    assert!(
        u.inventory
            .lexical
            .references
            .iter()
            .all(|r| r.operation != property)
    );
    assert_gap(&u, s, "use");
}

#[test]
fn php_scoped_call_with_use_stays_dynamic() {
    php_use_gap(r"<?php use Docflow\Store\Db; Db::publish($doc);");
}

#[test]
fn receiver_call_with_use_has_no_import_callee() {
    php_use_gap(r"<?php use Docflow\Store\Db; $db->publish($doc);");
}

// Imports and class wrappers can still block IR emission. Check lexical
// resolution independently so those gaps cannot hide a wrong receiver.
#[test]
fn java_static_receiver_resolves_import() {
    let s = "import com.example.docflow.auth.Access; Access.requirePublisher(user, doc);";
    let u = run(Java, s);
    let l = &u.inventory.lexical;
    assert_eq!(l.calls.len(), 1);
    let c = &l.calls[0];
    let r = &l.references[c.reference.unwrap()];
    let ops = &u.inventory.mapped.operations;
    assert_eq!(ops[r.operation].role, Role::Receiver);
    assert_eq!(&*r.key.name, "Access");
    let prop = &ops[c.property.unwrap()];
    assert_eq!(prop.parent, ops[r.operation].parent);
    assert_eq!(prop.role, Role::Property);
    assert_eq!(&s[prop.span.clone()], "requirePublisher");
    let d = &l.declarations[r.binding.unwrap()];
    assert_eq!(d.invalid, None);
    assert_eq!(
        d.origin,
        Origin::Import {
            module: "com.example.docflow.auth".into(),
            item: Import::Named("Access".into())
        }
    );
    assert_eq!(c.target, Err(Reason::UnknownValue));
}

#[test]
fn java_obscured_receiver_is_value() {
    use veryn_core::ir::Operand;
    for (src, shadowed) in [
        ("import p.C; class K {void f(T C){C.m();}}", true),
        ("import p.C; class K { void f(T x) { C.m(); } }", false),
    ] {
        let u = run(Java, src);
        let l = &u.inventory.lexical;
        assert_eq!(l.calls.len(), 1);
        let c = &l.calls[0];
        let r = &l.references[c.reference.unwrap()];
        assert_eq!(&*r.key.name, "C");
        assert_eq!(
            u.inventory.mapped.operations[r.operation].role,
            Role::Receiver
        );
        if !shadowed {
            assert_eq!(r.binding, Err(Reason::Captured));
            assert_eq!(c.target, Err(Reason::Captured));
            assert_eq!(u.sites, [None]);
            assert!(l.captures.iter().any(|capture| {
                capture.reference == c.reference.unwrap()
                    && matches!(
                        l.declarations[capture.declaration].origin,
                        Origin::Import { .. }
                    )
            }));
            continue;
        }
        assert_eq!(r.binding, Ok(1));
        assert_eq!(l.declarations[1].origin, Origin::Parameter);
        assert_eq!(c.target, Err(Reason::UnknownValue));
        assert!(l.captures.is_empty());
        let [Some((body, at))] = u.sites.as_slice() else {
            panic!("{:?}", u.sites)
        };
        assert_eq!((at.block.index(), at.index), (0, 1));
        let b = &u.bodies[*body];
        assert_eq!(b.owner, Some(0));
        assert_eq!(b.ir.key().qualified_symbol(), "f");
        assert_eq!(b.ir.key().disambiguator(), 0);
        assert_eq!(b.ir.params().len(), 1);
        assert_eq!(b.ir.params()[0].index(), 0);
        assert!(matches!(b.ir.blocks()[0].instrs(), [
            Instr::Assign { dst, src: Operand::Local(param) },
            Instr::Call { callee: Callee::Opaque {reason: OpaqueReason::MethodOnValue,
                name, receiver: Some(Operand::Local(recv))}, args, .. }
        ] if *param == b.ir.params()[0] && recv == dst && name == "m" && args.is_empty()));
        assert!(
            u.bodies
                .iter()
                .flat_map(|b| b.ir.blocks())
                .flat_map(|b| b.instrs())
                .all(|i| !matches!(
                    i,
                    Instr::Call {
                        callee: Callee::Import { .. },
                        ..
                    }
                ))
        );
    }
    for (class, reason) in [
        ("class K {void f(){T C; C.m();}}", Reason::Dynamic),
        ("class K {T C; void f(){C.m();}}", Reason::Dynamic),
    ] {
        let s = format!("import p.C; {class}");
        let u = run(Java, &s);
        let l = &u.inventory.lexical;
        assert_eq!(l.calls.len(), 1);
        let c = &l.calls[0];
        let r = &l.references[c.reference.unwrap()];
        assert_eq!(&*r.key.name, "C");
        assert_eq!(
            u.inventory.mapped.operations[r.operation].role,
            Role::Receiver
        );
        assert_eq!(r.binding, Err(reason), "{s}");
        assert_eq!(c.target, Err(reason), "{s}");
        assert!(u.sites.iter().all(Option::is_none));
    }
    for (g, s) in [
        (Java, "import p.C; class K extends B {void f(){C.m();}}"),
        (Java, "import p.C; class K implements I {void f(){C.m();}}"),
        (Csharp, "using C = N.T; class K : B {void F(){C.M();}}"),
    ] {
        let u = run(g, s);
        let l = &u.inventory.lexical;
        assert_eq!(l.calls.len(), 1);
        let c = &l.calls[0];
        let r = &l.references[c.reference.unwrap()];
        assert_eq!(&*r.key.name, "C");
        assert_eq!(
            u.inventory.mapped.operations[r.operation].role,
            Role::Receiver
        );
        assert_eq!(r.binding, Err(Reason::Dynamic), "{s}");
        assert_eq!(c.target, Err(Reason::Dynamic), "{s}");
        assert!(!l.captures.iter().any(|cap| matches!(
            l.declarations[cap.declaration].origin,
            Origin::Import { .. }
        )));
        assert_eq!(u.sites, [None]);
    }
}
