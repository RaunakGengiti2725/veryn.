use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    ir::{Callee, Field, Instr, LocalName, Operand},
};
use veryn_lang::{
    shared::{Kind, lower::*},
    universal::Grammar::{self, *},
};

fn unit(g: Grammar, s: &str) -> Lowered {
    lower(g, &RepoPath::new("demo").unwrap(), s.as_bytes()).unwrap()
}
fn body(u: &Lowered, id: usize) -> &Body {
    u.bodies
        .iter()
        .find(|b| b.owner == Some(id))
        .unwrap_or_else(|| panic!("{:?} {:?}", u.gaps, u.inventory.mapped.unsupported))
}
fn twins(g: Grammar, a: &str, b: &str) {
    let (x, y) = (unit(g, a), unit(g, b));
    assert_eq!(body(&x, 0).ir, body(&y, 0).ir);
    assert_eq!(x.sites, y.sites);
    assert!(x.sites.iter().all(Option::is_some));
}
fn imports(b: &Body) -> Vec<(&str, &str)> {
    b.ir.blocks()
        .iter()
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
                // A method of an imported object is named by the method.
                let name = match &member_path[..] {
                    [] => imported_name.as_str(),
                    [method] => method.as_str(),
                    _ => panic!("{member_path:?}"),
                };
                Some((specifier.as_str(), name))
            }
            _ => None,
        })
        .collect()
}
fn shadow_call(u: &Lowered, name: &str, parameter: bool) {
    assert!(!u.gaps.iter().any(|g| g.owner == Some(0)), "{:?}", u.gaps);
    let b = body(u, 0);
    let n = u
        .inventory
        .mapped
        .index
        .calls
        .iter()
        .position(|c| c.name.as_deref() == Some(name))
        .unwrap();
    let (owner, r) = u.sites[n].unwrap();
    assert_eq!(u.bodies[owner].owner, Some(0));
    let ins = b.ir.blocks()[r.block.index()].instrs();
    let Instr::Call {
        callee: Callee::Dynamic(Operand::Local(tmp)),
        site,
        ..
    } = &ins[r.index as usize]
    else {
        panic!("{}", b.ir)
    };
    assert_eq!(site, &u.inventory.mapped.index.calls[n].key);
    assert!(ins[..r.index as usize].iter().any(|i| matches!(i,Instr::Assign{dst,src:Operand::Local(local)}
        if dst==tmp && b.ir.local_name(*local)==Some(&LocalName::Source(name.into())) && b.ir.params().contains(local)==parameter)));
}
fn gap(u: &Lowered, id: usize) {
    let g = u.gaps.iter().find(|g| g.owner == Some(id)).unwrap();
    assert_eq!(g.cause, UnknownCause::UnsupportedConstruct);
    assert_eq!(
        g.location,
        u.inventory.mapped.operations[g.operation.unwrap()].location
    );
    assert!(!u.bodies.iter().any(|b| b.owner == Some(id)));
}
#[test]
fn inert_ts_types() {
    for g in [Typescript, Tsx] {
        twins(
            g,
            "import {f} from 'm'; interface Box<T>{v:T} type Maybe<T> = T | undefined; function run<T>(a:T,b?:T):T {const x:T=a as T; return f<T>(x satisfies T,b!);}",
            "import {f} from 'm'; function run(a,b){const x=a; return f(x,b);}",
        );
        for callee in ["f!", "(f as F)", "(f satisfies F)"] {
            let u = unit(
                g,
                &format!("import {{f}} from 'm'; function run(a){{return {callee}(a);}}"),
            );
            assert_eq!(imports(body(&u, 0)), [("m", "f")]);
        }
        let new = unit(g, "function run(F){return new F<string>();}");
        assert!(
            new.inventory
                .mapped
                .operations
                .iter()
                .any(|o| o.syntax == "type_arguments" && o.kind == Kind::Trivia)
        );
        assert_eq!(new.inventory.mapped.index.calls.len(), 1);
        gap(&new, 0);
        let typed = unit(
            g,
            "import {f} from 'm'; function run<T>(a:T,b?:T):T {return f<T>(a as T,b!);}",
        );
        assert_eq!(imports(body(&typed, 0)), [("m", "f")]);
        let [
            Instr::Assign {
                src: veryn_core::ir::Operand::Local(a),
                dst: x,
            },
            Instr::Assign {
                src: veryn_core::ir::Operand::Local(b),
                dst: y,
            },
            Instr::Call { args, .. },
        ] = body(&typed, 0).ir.blocks()[0].instrs()
        else {
            panic!()
        };
        assert_eq!(body(&typed, 0).ir.params(), &[*a, *b]);
        assert_eq!(
            args,
            &[
                veryn_core::ir::Operand::Local(*x),
                veryn_core::ir::Operand::Local(*y)
            ]
        );
        for s in [
            "enum Color {A}",
            "declare function x():void;",
            "namespace N {}",
        ] {
            assert!(!unit(g, s).inventory.mapped.unsupported.is_empty());
        }
    }
}
#[test]
fn inert_python_noops() {
    twins(Python, "def run(): pass", "def run(): ...");
    let ok = unit(
        Python,
        "from m import check\ndef run(a: int)->bool:\n 'doc'\n pass\n ...\n b:int=a\n return check(b)",
    );
    assert_eq!(imports(body(&ok, 0)), [("m", "check")]);
    for s in [
        "def f(u=1): pass",
        "def f(u:int=1): pass",
        "def f(u:int=g()): pass",
    ] {
        gap(&unit(Python, s), 0);
    }
    twins(
        Python,
        "def run(a: list[int])->int:\n 'doc'\n pass\n ...\n b: int = a\n return b",
        "def run(a):\n 'doc'\n b = a\n return b",
    );
    for s in [
        "def f(u: g()): pass",
        "def f()->g(): pass",
        "def f():\n x: g() = 1",
        "from __future__ import annotations\ndef f(u:g()): pass",
    ] {
        let u = unit(Python, s);
        gap(&u, 0);
        assert!(
            u.inventory
                .mapped
                .operations
                .iter()
                .any(|o| o.syntax == "type" && o.kind == Kind::Unsupported)
        );
        assert!(
            u.inventory
                .mapped
                .operations
                .iter()
                .any(|o| o.call.is_some() && &s[o.span.clone()] == "g()")
        );
    }
    for ty in [
        "(lambda: 1)",
        "(x := 1)",
        "[x for x in xs]",
        "(await x)",
        "(yield x)",
    ] {
        let u = unit(Python, &format!("def f(u: {ty}): pass"));
        assert!(!u.inventory.mapped.unsupported.is_empty(), "{ty}");
    }
}
#[test]
fn inert_provenance_narrow() {
    for g in [Typescript, Tsx, Python] {
        let original = |extra: &str| {
            if g == Python {
                unit(
                    g,
                    &format!(
                        "from m import check, other\ntry:\n x=1 {extra}\nexcept:\n pass\ndef run(u): check(u)"
                    ),
                )
            } else {
                unit(
                    g,
                    &format!(
                        "import {{ check, other }} from 'm'; type check = number; interface other {{}} enum Color {{ A {extra} }} function run(u){{check(u);}}"
                    ),
                )
            }
        };
        // Keep the original unsupported-span controls on an exception group suite.
        // A supported except suite no longer makes comments into scope gaps.
        let run = |extra: &str| {
            let u = original(extra);
            if g != Python {
                return u;
            }
            if extra == "; check=1" {
                gap(&u, 0);
            } else {
                assert!(u.gaps.is_empty());
                assert_eq!(u.sites.len(), 1);
                assert!(u.sites[0].is_some());
                assert_eq!(imports(body(&u, 0)), [("m", "check")]);
            }
            unit(
                g,
                &format!(
                    "from m import check, other\ntry:\n x=1 {extra}\nexcept* T:\n pass\ndef run(u): check(u)"
                ),
            )
        };
        let shadow = if g == Python {
            "from m import check\ndef run(check): check(1)"
        } else {
            "import {check} from 'm'; function run(check?:T){check(1);}"
        };
        shadow_call(&unit(g, shadow), "check", true);
        let markers: &[&str] = if g == Python {
            &[
                "eval",
                "exec",
                "globals",
                "locals",
                "vars",
                "setattr",
                "delattr",
                "__dict__",
                "__builtins__",
                "builtins",
                "sys.modules",
                "importlib",
                "__import__",
            ]
        } else {
            &[
                "eval",
                "Function",
                "with",
                "globalThis",
                "window",
                "self",
                "Reflect",
                "Object.defineProperty",
                "Object.assign",
                "Object.setPrototypeOf",
                "Proxy",
                "import(",
                "require",
            ]
        };
        for marker in markers {
            gap(
                &run(&if g == Python {
                    format!("# {marker}")
                } else {
                    format!("/* {marker} */")
                }),
                0,
            );
        }
        let ok = run("");
        assert_eq!(imports(body(&ok, 0)), [("m", "check")]);
        for word in ["check", "precheck", "other", "eval", "unrelated"] {
            let bad = run(&if g == Python {
                format!("# {word}")
            } else {
                format!("/* {word} */")
            });
            if word == "unrelated" {
                assert_eq!(imports(body(&bad, 0)), [("m", "check")]);
            } else {
                gap(&bad, 0);
            }
        }
        for extra in if g == Python {
            ["; x='check'", "; check=1", "# importlib"]
        } else {
            ["= 'check'", "= check", "/* Reflect */"]
        } {
            gap(&run(extra), 0);
        }
    }
}
#[test]
fn inert_conformance_files() {
    for (g, bytes) in [
        (
            Typescript,
            include_bytes!("../../../fixtures/conformance/typescript/cases.ts").as_slice(),
        ),
        (
            Tsx,
            include_bytes!("../../../fixtures/conformance/tsx/cases.tsx").as_slice(),
        ),
        (
            Python,
            include_bytes!("../../../fixtures/conformance/python/cases.py").as_slice(),
        ),
    ] {
        let src = std::str::from_utf8(bytes).unwrap();
        let u = unit(g, src);
        let defs = &u.inventory.mapped.index.definitions;
        let (name, alias, auth, store, load) = if g == Python {
            (
                "require_publisher",
                "ensure_publisher",
                "docflow.auth",
                "docflow.store",
                "load_document",
            )
        } else {
            (
                "requirePublisher",
                "ensurePublisher",
                "./auth",
                "./store",
                "loadDocument",
            )
        };
        // Both try statements are mapped. The same-name local in owner
        // 17 still prevents unique resolution of the original import.
        let ops = &u.inventory.mapped.operations;
        assert!(
            !u.inventory
                .lexical
                .unsupported
                .iter()
                .any(|reason| ops[reason.operation.unwrap()].syntax == "try_statement")
        );
        let tries: Vec<_> = ops
            .iter()
            .filter(|o| o.kind == Kind::Try)
            .map(|o| {
                assert!(src[o.span.clone()].contains(name));
                o.owner
            })
            .collect();
        assert_eq!(tries, [Some(4), Some(13)]);
        assert!(if g == Python {
            name.contains("publish")
        } else {
            name.contains("require")
        });
        let declarations: Vec<_> = u
            .inventory
            .lexical
            .declarations
            .iter()
            .filter(|d| &*d.key.name == name)
            .map(|d| u.inventory.mapped.operations[d.operation].owner)
            .collect();
        assert_eq!(declarations, [None, Some(17)]);
        assert_eq!(defs.len(), 20);
        // Python: a bare except-type read of an import (`except
        // AccessDenied:`) is no longer an escape of its module, so the
        // Python functions are no longer gapped through the module. The two
        // try statements (owners 4 and 13) are lowered with typed handler
        // dispatch, so only distinct_join's (owner 18) conditional
        // assignments gap their own function. TypeScript: a function-local declaration
        // of the guard name stays local and a subscript callee is owned by its
        // function, so no function is gapped and only the module-level gap
        // remains. TSX matches TypeScript: its inert JSX banner is a value
        // gap (confined gap reach), so owner 17's call of the shadowing local
        // no longer gaps and its four calls (53 to 56) are mapped.
        let missing: &[usize] = match g {
            Python => &[18],
            _ => &[],
        };
        assert_eq!(u.gaps.len(), missing.len() + 1);
        assert_eq!(u.gaps[0].owner, None);
        for &i in missing {
            gap(&u, i);
        }
        let lowered: Vec<usize> = (0..u.inventory.mapped.index.calls.len()).collect();
        let expected: &[usize] = if g == Python {
            // Every site but those of the gapped owner 18 (57 to 61).
            &[
                0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22,
                23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43,
                44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 62, 63, 64,
            ]
        } else {
            &lowered
        };
        assert_eq!(
            u.sites
                .iter()
                .enumerate()
                .filter_map(|(i, s)| s.map(|_| i))
                .collect::<Vec<_>>(),
            expected
        );
        // The check-carrying bodies: owner 5 (alias import) and owner 16
        // (computed callee). Python lowers owner 16 and owner 17, whose
        // shadowing local carries no check.
        // Each loads its row first.
        let checked: &[[usize; 3]] = if g == Python {
            &[[50, 51, 52]]
        } else {
            &[[15, 16, 17], [50, 51, 52]]
        };
        let import = |module: &str, name: &str| Callee::Import {
            specifier: module.into(),
            imported_name: name.into(),
            member_path: vec![],
        };
        let loading = Callee::Import {
            specifier: store.into(),
            imported_name: "db".into(),
            member_path: vec![Field::new(load)],
        };
        assert_eq!(u.bodies.len(), defs.len() - missing.len());
        for pair in checked {
            let owner = if pair[0] == 15 { 5 } else { 16 };
            let b = body(&u, owner);
            let calls: Vec<_> =
                b.ir.blocks()
                    .iter()
                    .flat_map(|block| block.instrs())
                    .filter_map(|i| {
                        if let Instr::Call { callee, .. } = i {
                            Some(callee)
                        } else {
                            None
                        }
                    })
                    .collect();
            let first = if owner == 5 {
                import(auth, name)
            } else {
                let Instr::Unsupported {
                    reason: veryn_core::ir::UnsupportedReason::ComputedCallee,
                    dst: Some(dst),
                    ..
                } = b.ir.blocks()[0].instrs()[6]
                else {
                    panic!()
                };
                Callee::Dynamic(Operand::Local(dst))
            };
            assert_eq!(calls, [&loading, &first, &import(store, "publish")]);
            for (&n, callee) in pair.iter().zip(calls) {
                let (id, r) = u.sites[n].unwrap();
                assert_eq!(u.bodies[id].owner, Some(owner));
                assert!(
                    matches!(&b.ir.blocks()[r.block.index()].instrs()[r.index as usize],Instr::Call{callee:c,site,..} if c==callee && site==&u.inventory.mapped.index.calls[n].key)
                );
            }
        }
        // Removing the unrelated owners leaves the original entry bodies intact.
        let prefix = &src[..src
            .find(if g == Python {
                "def straight"
            } else {
                "type Check"
            })
            .unwrap()];
        for i in [0, 2, 5, 17] {
            let text = &src[defs[i].span.clone()];
            assert!(text.contains(if i == 5 { alias } else { name }));
            let source = format!("{prefix}\n{text}");
            let isolated = unit(g, &source);
            if i == 17 {
                let lexical = &isolated.inventory.lexical;
                assert!(
                    lexical
                        .references
                        .iter()
                        .any(|r| r.key.name.as_ref() == name && r.binding.is_ok())
                );
                shadow_call(&isolated, name, false);
                assert_eq!(
                    imports(body(&isolated, 0)),
                    [(store, load), (store, "publish")]
                );
            } else {
                assert_eq!(
                    imports(body(&isolated, 0)),
                    [(store, load), (auth, name), (store, "publish")]
                );
            }
        }
    }
}
