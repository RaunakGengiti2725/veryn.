use super::*;

pub(super) fn import(module: &str, name: &str, path: &[&str]) -> Callee {
    Callee::Import {
        specifier: module.into(),
        imported_name: name.into(),
        member_path: path.iter().map(|s| Field::new(*s)).collect(),
    }
}
pub(super) fn resolved(
    u: &Lowered,
    site: usize,
    owner: Option<usize>,
    expected: Callee,
    at: (usize, usize),
) {
    assert!(u.sites[site].is_some(), "missing site {site} {:?}", u.gaps);
    let (b, r) = u.sites[site].unwrap_or_else(|| panic!("missing {site} {:?}", u.gaps));
    let body = &u.bodies[b];
    assert_eq!(body.owner, owner);
    let loc = &body.locations[&Point::Instr(r)].location;
    assert_eq!((loc.line, loc.column), at);
    assert_eq!(r.block, body.ir.entry());
    let instructions = body.ir.blocks()[0].instrs();
    let Instr::Call {
        callee,
        args,
        site: key,
        ..
    } = &instructions[r.index as usize]
    else {
        panic!()
    };
    assert_eq!(key, &u.inventory.mapped.index.calls[site].key);
    assert_eq!(callee, &expected);
    if owner.is_none() {
        assert_eq!(args, &[Operand::Const(ConstValue::Num("1".into()))]);
        assert_eq!(r.index, 0);
    } else {
        let params = body.ir.params();
        assert_eq!(args.len(), params.len());
        let first = r.index as usize - params.len();
        for (n, param) in params.iter().enumerate() {
            let Instr::Assign { dst, src } = &instructions[first + n] else {
                panic!()
            };
            assert_eq!(*src, Operand::Local(*param));
            assert_eq!(args[n], Operand::Local(*dst));
        }
    }
}

fn run(g: Grammar, s: &str) -> Lowered {
    unit(g, s, s)
}

fn wrapper(g: Grammar, prefix: &str, export: &str, call: &str) -> String {
    if g == Python {
        format!("{prefix}\ndef run(u,d):\n    {call}(u,d)")
    } else {
        format!("{prefix}\n{export}function run(u,d){{\n    {call}(u,d);\n}}")
    }
}
fn positive(g: Grammar, prefix: &str, call: &str, expected: Callee) {
    for export in ["", "export ", "export default "] {
        let u = run(g, &wrapper(g, prefix, export, call));
        resolved(&u, 0, Some(0), expected.clone(), (3, 5));
        assert_eq!(u.sites[0].unwrap().1.index, 2);
        assert_eq!(
            u.inventory.lexical.calls[0].target,
            Err(if call.matches('.').count() > 1 {
                scope::Reason::Dynamic
            } else {
                scope::Reason::Captured
            })
        );
        if g == Python {
            break;
        }
    }
}

#[test]
fn lower_provenance_imports() {
    for g in [Typescript, Tsx] {
        for (prefix, call, name) in [
            ("import {x} from './m';", "x", "x"),
            ("import {x as y} from './m';", "y", "x"),
            ("import y from './m';", "y", "default"),
        ] {
            positive(g, prefix, call, import("./m", name, &[]));
            let module = run(g, &format!("{prefix}\n{call}(1);"));
            resolved(&module, 0, None, import("./m", name, &[]), (2, 1));
        }
    }
}
#[test]
fn lower_provenance_namespace() {
    for g in [Typescript, Tsx] {
        positive(g, "import * as ns from 'm';", "ns.x", import("m", "x", &[]));
        positive(
            g,
            "import * as ns from 'm';",
            "ns.a.b.c",
            import("m", "a", &["b", "c"]),
        );
        positive(
            g,
            "import {svc} from 'm';",
            "svc.check",
            import("m", "svc", &["check"]),
        );
    }
}
#[test]
fn lower_provenance_python() {
    for (prefix, call, module) in [
        ("from m import x", "x", "m"),
        ("from m import x as y", "y", "m"),
        ("import m", "m.x", "m"),
        ("import a.b as c", "c.x", "a.b"),
    ] {
        positive(Python, prefix, call, import(module, "x", &[]));
        let u = run(Python, &format!("{prefix}\n{call}(1)"));
        resolved(&u, 0, None, import(module, "x", &[]), (2, 1));
    }
}
#[test]
fn lower_provenance_local() {
    for g in ALL {
        let prefix = if g == Python {
            "def x(a): return a"
        } else {
            "function x(a){return a;}"
        };
        for export in ["", "export ", "export default "] {
            let u = run(g, &wrapper(g, prefix, export, "x"));
            resolved(
                &u,
                0,
                Some(1),
                Callee::Local(u.inventory.mapped.index.definitions[0].key.clone()),
                (3, 5),
            );
            body(&u, 0);
            if g == Python {
                break;
            }
        }
        if g != Python {
            let u = run(
                g,
                &wrapper(
                    g,
                    "function x(a:any):void; function x(a){return a;}",
                    "",
                    "x",
                ),
            );
            resolved(
                &u,
                0,
                Some(1),
                Callee::Local(u.inventory.mapped.index.definitions[0].key.clone()),
                (3, 5),
            );
        }
    }
}
#[test]
fn lower_provenance_exported() {
    for g in [Typescript, Tsx] {
        let plain = run(
            g,
            "import {x} from 'm'; function y(u){return u;} function run(u){x(u);y(u);publish(u);}",
        );
        for export in ["export ", "export default "] {
            let u = run(
                g,
                &format!(
                    "import {{x}} from 'm'; export function y(u){{return u;}} {export}function run(u){{x(u);y(u);publish(u);}}"
                ),
            );
            for n in [0, 1] {
                assert_eq!(body(&u, n).ir.blocks(), body(&plain, n).ir.blocks());
            }
            assert_eq!(
                u.sites.iter().map(|s| s.unwrap().1).collect::<Vec<_>>(),
                plain.sites.iter().map(|s| s.unwrap().1).collect::<Vec<_>>()
            );
            assert!(matches!(
                body(&u, 1).ir.blocks()[0].instrs().last(),
                Some(Instr::Call {
                    callee: Callee::Opaque {
                        reason: OpaqueReason::UnresolvedGlobal,
                        ..
                    },
                    ..
                })
            ));
        }
    }
}
#[test]
fn lower_computed_callee() {
    for g in ALL {
        for tail in ["", ".m"] {
            let u = unit(
                g,
                &format!("function f(checks,kind,user,doc){{checks[kind]{tail}(user,doc);}}"),
                &format!("def f(checks,kind,user,doc): checks[kind]{tail}(user,doc)"),
            );
            if tail == ".m" {
                // Rule 5: a subscript receiver of a member call is a lexical
                // gap confined to f, so f stops there; no gap-free form
                // exists. The direct subscript callee makes no lexical gap.
                stopped(&u, 0, if g == Python { (1, 30) } else { (1, 34) });
                continue;
            }
            let ir = &body(&u, 0).ir;
            let inst = ir.blocks()[0].instrs();
            let read = |i: usize, param: usize| {
                let Instr::Assign { src, dst } = &inst[i] else {
                    panic!()
                };
                assert_eq!(*src, Operand::Local(ir.params()[param]));
                Operand::Local(*dst)
            };
            let opaque = |i: usize, object, key| {
                let Instr::Unsupported {
                    reason,
                    dst: Some(dst),
                    operands,
                } = &inst[i]
                else {
                    panic!()
                };
                assert_eq!(*reason, UnsupportedReason::ComputedCallee);
                assert_eq!(operands, &[object, key]);
                Operand::Local(*dst)
            };
            let v = opaque(2, read(0, 0), read(1, 1));
            let Instr::Call {
                site, callee, args, ..
            } = &inst[5]
            else {
                panic!()
            };
            assert_eq!(*callee, Callee::Dynamic(v));
            assert_eq!(args, &[read(3, 2), read(4, 3)]);
            assert_eq!(*site, u.inventory.mapped.index.calls[0].key);
            assert_eq!(
                u.sites[0].unwrap().1,
                InstrRef {
                    block: ir.entry(),
                    index: 5
                }
            );
            assert_eq!(
                u.inventory.lexical.calls[0].target,
                Err(scope::Reason::Dynamic)
            );
        }
        let u = unit(
            g,
            "function f(checks,user,doc){checks.kind(user,doc);}",
            "def f(checks,user,doc): checks.kind(user,doc)",
        );
        assert!(matches!(
            body(&u, 0).ir.blocks()[0].instrs().last(),
            Some(Instr::Call {
                callee: Callee::Opaque {
                    reason: OpaqueReason::MethodOnValue,
                    ..
                },
                ..
            })
        ));
    }
}

// The marker pins the first unsupported operation within the call's owner.
fn excluded(g: Grammar, marked: &str) {
    let (before, after) = marked.split_once('|').unwrap();
    let src = format!("{before}{after}");
    let u = run(g, &src);
    let op = u
        .inventory
        .mapped
        .operations
        .iter()
        .rev()
        .find(|o| o.call.is_some())
        .unwrap();
    assert_eq!(u.sites[op.call.unwrap()], None, "{src}");
    let gap = u
        .gaps
        .iter()
        .find(|gap| gap.owner == op.owner)
        .unwrap_or_else(|| panic!("expected gap: {src}"));
    assert_eq!(gap.cause, UnknownCause::UnsupportedConstruct, "{src}");
    assert_eq!(gap.location.offset, before.len(), "{src} {gap:?}");
    assert_eq!(
        u.inventory.mapped.operations[gap.operation.unwrap()].location,
        gap.location
    );
    assert!(
        u.inventory
            .mapped
            .operations
            .iter()
            .filter(|o| o.owner == op.owner)
            .filter_map(|o| o.call)
            .all(|i| u.sites[i].is_none()),
        "{src}"
    );
}
#[test]
fn lower_provenance_exclusions() {
    for g in [Typescript, Tsx] {
        let good = "import {x} from 'm';";
        positive(g, good, "x", import("m", "x", &[]));
        for prefix in ["import type {x} from 'm';", "import {type x} from 'm';"] {
            let before = format!("{prefix} function run(u){{");
            let u = run(g, &format!("{before}x(u);}}"));
            assert!(
                !u.inventory
                    .lexical
                    .declarations
                    .iter()
                    .any(|d| d.key.name.as_ref() == "x")
            );
            assert!(!u.gaps.iter().any(|gap| gap.owner == Some(0)));
            assert_eq!(
                u.inventory.mapped.index.calls[0].location.offset,
                before.len()
            );
            let (b, r) = u.sites[0].unwrap();
            assert_eq!(u.bodies[b].owner, Some(0));
            assert!(matches!(
                &u.bodies[b].ir.blocks()[r.block.index()].instrs()[r.index as usize],
                Instr::Call {
                    callee: Callee::Opaque {
                        reason: OpaqueReason::UnresolvedGlobal,
                        ..
                    },
                    ..
                }
            ));
        }
        for prefix in [
            "import x = require('m');",
            "import {x} from 'm'; x=other;",
            "import {x} from 'm'; import {x} from 'n';",
            "import {x} from 'm'; function x(){}",
            "import {x} from 'm'; class x {}",
            "import {x} from 'm'; eval('');",
            "import {x} from 'm'; function outer(){function x(){}}",
            "function x(){} function x(){}",
            "function x(){} x=other;",
            "import {x} from 'm'; const alias=x;",
            "if(flag){function x(){}}",
            "const x=()=>1;",
            "let x=()=>1;",
            "function x(a:any):void;",
        ] {
            excluded(g, &format!("{prefix} function run(u){{|x(u);}}"));
        }
        shadow::marked(g, &format!("{good} function run(x){{|x(1);}}"), true);
        shadow::marked(
            g,
            &format!("{good} function run(){{let x=1; |x(1);}}"),
            false,
        );
        for rest in [
            "function run(){|x(1); let x=1;}",
            "function run(){|x(1);} x=other;",
            "function outer(){function run(){|x(1);}}",
            "function run(k){x|[k](1);}",
            "function run(k){x|[k].m(1);}",
        ] {
            excluded(g, &format!("{good} {rest}"));
        }
        shadow::marked(g, "function x(){} function run(x){|x(1);}", true);
        excluded(
            g,
            "import {x} from 'm'; export function run(){|x(1);} x=other;",
        );
        shadow::marked(
            g,
            "import {x} from 'm'; export function run(x){|x(1);}",
            true,
        );
        excluded(
            g,
            "import {x} from 'm'; eval(''); export function run(){|x(1);}",
        );
    }
    positive(Python, "from m import x", "x", import("m", "x", &[]));
    for prefix in [
        "from . import x",
        "if cond:\n from m import x",
        "try:\n from m import x\nexcept:\n pass",
        "from m import x\nfrom n import *",
        "from m import x\nfrom n import x",
        "from m import x\ndef x(): return 1",
        "from m import x\nclass x: pass",
        "from m import x\nx=other",
        "from m import x\ndel x",
        "from m import x\nexec('')",
        "from m import x\neval('1')",
        "from m import x\nglobals()['x']=other",
        "from m import x\nbuiltins.x=other",
        "if cond:\n def x(): return 1",
        "@dec\ndef x(): return 1",
        "def x(): return 1\nx=other",
        "def x(): return 1\ndef x(): return 2",
    ] {
        excluded(Python, &format!("{prefix}\ndef run(u): |x(u)"));
    }
    shadow::marked(Python, "from m import x\ndef run(x): |x(1)", true);
    shadow::marked(Python, "from m import x\ndef run():\n x=1\n |x(1)", false);
    for rest in [
        "def run(flag):\n if flag: x=1\n |x(1)",
        "def run(): |x(1)\nx=other",
        "def run():\n |global x\n x(1)",
        "def outer():\n def run():\n  |nonlocal x\n  x(1)",
        "def outer():\n def run(): |x(1)",
        "def run(k): x|[k](1)",
    ] {
        excluded(Python, &format!("from m import x\n{rest}"));
    }
    excluded(Python, "def run(u): |x(u)\nfrom m import x");
    excluded(Python, "|from m import x\nclass C:\n x(1)");
    shadow::marked(Python, "def x(): return 1\ndef run(x): |x(1)", true);
}

#[test]
fn lower_provenance_member_writes() {
    for g in [Typescript, Tsx] {
        for (prefix, call, target, writes) in [
            (
                "import {svc} from 'm';",
                "svc.check",
                import("m", "svc", &["check"]),
                &[
                    "svc.check=()=>{};",
                    "delete svc.check;",
                    "Object.assign(svc, {});",
                    "Object.defineProperty(svc,'check',desc);",
                    "svc.check+=f;",
                    "Object.assign(svc, f);",
                ][..],
            ),
            (
                "import * as ns from 'm';",
                "ns.check",
                import("m", "check", &[]),
                &["ns.check=f;"][..],
            ),
            (
                "import * as ns from 'm';",
                "ns.a.b",
                import("m", "a", &["b"]),
                &["ns.a=f;", "ns.a.b=f;"][..],
            ),
        ] {
            positive(g, prefix, call, target);
            for write in writes {
                excluded(
                    g,
                    &wrapper(g, &format!("{prefix} {write}"), "", &format!("|{call}")),
                );
            }
        }
    }
    positive(
        Python,
        "import auth",
        "auth.check",
        import("auth", "check", &[]),
    );
    for write in [
        "auth.check = lambda *a: None",
        "auth.check += f",
        "del auth.check",
        "setattr(auth,'check',f)",
    ] {
        excluded(
            Python,
            &wrapper(Python, &format!("import auth\n{write}"), "", "|auth.check"),
        );
    }
}
#[test]
fn lower_provenance_stability() {
    for g in ALL {
        let mut baseline = None;
        for prefix in if g == Python {
            ["", "# comment\n", "def sibling(): return 1\n", "# 雪\n"]
        } else {
            ["", "// comment\n", "function sibling(){}\n", "/* 雪 */\n"]
        } {
            let u = unit(
                g,
                &format!("{prefix}import {{x as y}} from 'm'; function run(u){{y(u); y(u);}}"),
                &format!("{prefix}from m import x as y\ndef run(u): y(u); y(u)"),
            );
            let mut keys = vec![];
            for (n, s) in u.sites.iter().enumerate() {
                let (b, r) = s.unwrap();
                let ir = &u.bodies[b].ir;
                assert_eq!(r.index, 1 + 2 * n as u32);
                let Instr::Call { site, callee, .. } = &ir.blocks()[0].instrs()[r.index as usize]
                else {
                    panic!()
                };
                assert_eq!(callee, &import("m", "x", &[]));
                keys.push(site.clone());
            }
            assert_eq!(keys.len(), 2);
            assert_ne!(keys[0], keys[1]);
            assert_eq!(baseline.get_or_insert(keys.clone()), &keys);
        }
    }
}
