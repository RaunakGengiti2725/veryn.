use std::collections::BTreeSet;
use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SemanticKey, SiteKey, SiteKind},
    ir::{Point, Terminator, UnsupportedReason},
};
use veryn_lang::{
    shared::{
        lower::{Lowered, lower},
        map,
    },
    universal::Grammar::{self, *},
};

fn path() -> RepoPath {
    RepoPath::new("a.ts").unwrap()
}
fn key(name: &str, n: u32) -> SemanticKey {
    SemanticKey::new(path(), name.to_owned(), n).unwrap()
}
fn unit(g: Grammar, s: &str) -> Lowered {
    let run = || lower(g, &path(), s.as_bytes()).unwrap();
    let u = run();
    assert_eq!(format!("{u:?}"), format!("{:?}", run()));
    let defs = &u.inventory.mapped.index.definitions;
    assert_eq!(
        defs.iter().map(|d| &d.key).collect::<BTreeSet<_>>().len(),
        defs.len()
    );
    u
}
fn keys(u: &Lowered) -> Vec<SemanticKey> {
    u.inventory
        .mapped
        .index
        .definitions
        .iter()
        .map(|d| d.key.clone())
        .collect()
}
#[test]
fn closure_owner_keys() {
    for g in [Typescript, Tsx] {
        let s = "function run(doc){const a=()=>doc; const b=function(){}; const c=function named(){}; function nested(){} opaque(()=>1,()=>2); const m=()=>()=>doc;}";
        let u = unit(g, s);
        assert_eq!(
            keys(&u),
            [
                key("run", 0),
                key("run::a", 0),
                key("run::b", 0),
                key("run::c", 0),
                key("run::nested", 0),
                key("run::<anon>", 0),
                key("run::<anon>", 1),
                key("run::m", 0),
                key("run::m::<anon>", 0)
            ]
        );
    }
    let u = unit(
        Python,
        "def run():\n    def g(): pass\n    def g(): pass\n    a=lambda: 1\n    b=lambda: 2",
    );
    assert_eq!(
        keys(&u),
        [
            key("run", 0),
            key("run::g", 0),
            key("run::g", 1),
            key("run::<anon>", 0),
            key("run::<anon>", 1)
        ]
    );
}
#[test]
fn closure_identity_displacement() {
    for g in [Typescript, Tsx] {
        for (s, expected, calls, blocked) in [
            (
                "const f = function(){g()}",
                vec![key("f", 0)],
                vec![(0, "g")],
                false,
            ),
            (
                "const a = function run(){g()}; function run(){sink()}",
                vec![key("run", 0), key("run", 1)],
                vec![(0, "g"), (1, "sink")],
                true,
            ),
            (
                "function run(){sink()}\nconst a = function run(){g()}",
                vec![key("run", 0), key("a", 0)],
                vec![(0, "sink"), (1, "g")],
                false,
            ),
        ] {
            let u = unit(g, s);
            let index = &u.inventory.mapped.index;
            if blocked {
                assert_eq!(keys(&u)[1], key("run", 1));
                let parent = u.bodies.iter().find(|b| b.owner.is_none()).unwrap();
                let block = parent.ir.blocks().first().unwrap();
                assert_eq!(
                    block.terminator(),
                    &Terminator::Unknown(UnsupportedReason::Expression)
                );
                let src = &parent.locations[&Point::Terminator(parent.ir.entry())];
                assert_eq!(u.inventory.mapped.operations[src.operation].span, 10..29);
            }
            assert_eq!(keys(&u), expected, "{s}");
            let raw = map(g, &path(), s.as_bytes()).unwrap();
            let oxc =
                veryn_lang::ts::lower::file(&path(), s.as_bytes(), |_| SiteKind::Call).unwrap();
            for (j, (d, name)) in calls.into_iter().enumerate() {
                let site = SiteKey::new(expected[d].clone(), SiteKind::Call, name, 0);
                assert_eq!(index.calls[j].key, site);
                let owner = if blocked && d == 0 {
                    key("a", 0)
                } else if blocked {
                    key("run", 0)
                } else {
                    expected[d].clone()
                };
                assert!(oxc.locations[&owner].sites.contains_key(&SiteKey::new(
                    owner.clone(),
                    SiteKind::Call,
                    name,
                    0
                )));
                if blocked {
                    assert_eq!(index.calls[j].key, raw.index.calls[j].key);
                    if d == 0 {
                        let gap = u.gaps.iter().find(|x| x.owner == Some(0)).unwrap();
                        assert_eq!(gap.cause, UnknownCause::UnsupportedConstruct);
                        assert_eq!(
                            u.inventory.mapped.operations[gap.operation.unwrap()].span,
                            10..29
                        );
                        assert_eq!(u.sites[j], None);
                        continue;
                    }
                }
                assert!(u.sites[j].is_some(), "{s} {:?}", u.gaps);
            }
        }
    }
}

#[test]
fn closure_alloc_captures() {
    use veryn_core::ir::{AllocKind, Instr};
    for g in [Typescript, Tsx, Python] {
        let py = g == Python;
        let src = if py {
            "def run(x,y):\n a=lambda: 1\n b=lambda: y\n c=lambda: use(y,x,y)\n m=lambda: lambda: x"
        } else {
            "function run(x,y){const a=()=>1; const b=()=>y; const c=()=>use(y,x,y); const m=()=>()=>x;}"
        };
        let u = unit(g, src);
        let allocs = |owner| {
            let b = u
                .bodies
                .iter()
                .find(|b| b.owner == Some(owner))
                .unwrap_or_else(|| panic!("{g:?} {:?}", u.gaps));
            b.ir.blocks()
                .iter()
                .flat_map(|b| b.instrs())
                .filter_map(|instr| {
                    if let Instr::Alloc {
                        kind: AllocKind::Closure { func, captures },
                        ..
                    } = instr
                    {
                        Some((
                            func.clone(),
                            captures.iter().map(|id| id.index()).collect::<Vec<_>>(),
                        ))
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        };
        let f = |name, n| {
            if py {
                key("run::<anon>", n)
            } else {
                key(name, 0)
            }
        };
        assert_eq!(
            allocs(0),
            vec![
                (f("run::a", 0), vec![]),
                (f("run::b", 1), vec![1]),
                (f("run::c", 2), vec![0, 1]),
                (f("run::m", 3), vec![0])
            ]
        );
    }
}

#[test]
fn empty_statement_keeps_provenance_gap() {
    for g in [Typescript, Tsx] {
        let u = unit(g, "function run(){sink()}; const a = function run(){g()}");
        assert_eq!(u.sites, [None, None]);
        for d in [0, 1] {
            assert!(
                u.gaps
                    .iter()
                    .any(|x| x.owner == Some(d) && x.cause == UnknownCause::UnsupportedConstruct)
            );
        }
    }
}

#[test]
fn closure_parameter_shadow() {
    for g in [Typescript, Tsx] {
        for prefix in ["", "async "] {
            let src =
                format!("import {{x}} from 'm'; function run(x){{const f={prefix}()=>x(1);}}");
            let u = unit(g, &src);
            for b in &u.bodies {
                for ins in b.ir.blocks().iter().flat_map(|b| b.instrs()) {
                    assert!(
                        !matches!(
                            ins,
                            veryn_core::ir::Instr::Call {
                                callee: veryn_core::ir::Callee::Import { .. },
                                ..
                            }
                        ),
                        "{ins:?}"
                    );
                }
            }
            let b = u.bodies.iter().find(|b| b.owner == Some(1)).unwrap();
            assert_eq!(
                b.ir.blocks()[0].terminator(),
                &Terminator::Unknown(UnsupportedReason::Expression)
            );
            assert_eq!(u.sites, [None]);
        }
    }
}

fn gap(u: &Lowered, id: usize, span: std::ops::Range<usize>) {
    assert!(
        u.bodies.iter().all(|b| b.owner != Some(id)),
        "{:?}",
        keys(u)
    );
    let g = u.gaps.iter().find(|g| g.owner == Some(id)).unwrap();
    assert_eq!(g.cause, UnknownCause::UnsupportedConstruct);
    assert_eq!(g.location.offset, span.start);
    assert_eq!(
        u.inventory.mapped.operations[g.operation.unwrap()].span,
        span
    );
}
fn stopped(u: &Lowered, id: usize, span: std::ops::Range<usize>, reason: UnsupportedReason) {
    let b = u
        .bodies
        .iter()
        .find(|b| b.owner == Some(id))
        .unwrap_or_else(|| panic!("{:?}", u.gaps));
    let entry = b.ir.entry();
    assert_eq!(
        b.ir.blocks()[entry.index()].terminator(),
        &Terminator::Unknown(reason)
    );
    let i = b.locations[&Point::Terminator(entry)].operation;
    assert_eq!(u.inventory.mapped.operations[i].span, span);
}

#[test]
fn deferred_ancestors() {
    for g in [Typescript, Tsx] {
        for (prefix, suffix) in [
            ("class C {f=", "}"),
            ("const C=class {f=", "}"),
            ("class C {m(){return ", "}}"),
            ("class C {get m(){return ", "}}"),
            ("class C {set m(x){x=", "}}"),
            ("class C {static {const f=", "}}"),
            ("@d(", ") class C{}"),
            ("function* f(){return ", "}"),
            ("async function* f(){return ", "}"),
            ("const f=function*(){return ", "}"),
            ("async function f(){for await(const x of xs){", "}}"),
            ("async function f(){using x=", ";}"),
            ("async function f(){await using x=", ";}"),
        ] {
            deferred(g, prefix, "()=>1", suffix);
        }
        deferred(g, "class C {f=", "function(){return 1}", "}");
    }
    deferred(Tsx, "function f(){return <A b={", "()=>1", "}/>;}");
    deferred(Tsx, "const a=<A>{", "()=>1", "}</A>");
    for (prefix, suffix) in [
        ("class C:\n f=", ""),
        ("async def f():\n async with a:\n  x=", ""),
        ("async def f():\n async for a in b:\n  x=", ""),
        ("def f():\n yield 1\n x=", ""),
        ("async def f():\n x=", "\n yield 1"),
        ("@d(", ")\ndef f(): pass"),
        ("@d\ndef f():\n x=", ""),
    ] {
        deferred(Python, prefix, "lambda:1", suffix);
    }
    let u = unit(Python, "def f():\n @d\n def h(): pass");
    gap(&u, 1, 14..27);
    assert!(u.sites.is_empty());
    let control = unit(Python, "def f():\n def h(): pass");
    assert!(control.gaps.is_empty());
}
fn deferred(g: Grammar, prefix: &str, child: &str, suffix: &str) {
    let src = format!("{prefix}{child}{suffix}");
    let u = unit(g, &src);
    let span = prefix.len()..prefix.len() + child.len();
    let id = u
        .inventory
        .mapped
        .index
        .definitions
        .iter()
        .position(|d| d.span == span)
        .unwrap_or_else(|| panic!("{src}"));
    gap(&u, id, span);
    assert!(u.sites.iter().all(Option::is_none), "{src}");
    let control = unit(
        g,
        &format!("{}{child}", if g == Python { "x=" } else { "const x=" }),
    );
    assert!(control.gaps.is_empty(), "{src} {:?}", control.gaps);
}

#[test]
fn global_depth_one() {
    let u = unit(Python, "def f():\n def h():\n  global x");
    stopped(&u, 0, 10..29, UnsupportedReason::Expression);
    gap(&u, 1, 21..27);
}
#[test]
fn global_depth_two() {
    let u = unit(Python, "def f():\n def h():\n  def k():\n   global x");
    stopped(&u, 0, 10..41, UnsupportedReason::Expression);
    stopped(&u, 1, 21..41, UnsupportedReason::Expression);
    gap(&u, 2, 33..39);
    let control = unit(Python, "def f():\n def h():\n  def k():\n   pass");
    assert!(control.gaps.is_empty());
}

#[test]
fn deferred_field() {
    deferred(Typescript, "class C {f=", "()=>1", "}");
}
#[test]
fn deferred_jsx() {
    deferred(Tsx, "function f(){return <A b={", "()=>1", "}/>;}");
}
#[test]
fn deferred_method() {
    deferred(Tsx, "class C {m(){return ", "()=>1", "}}");
}
#[test]
fn deferred_decorator() {
    gap(&unit(Python, "def f():\n @d\n def h(): pass"), 1, 14..27);
}

fn ts_stop(prefix: &str, closure: &str, suffix: &str, reason: UnsupportedReason) {
    let s = format!("{prefix}{closure}{suffix}");
    let expected = prefix.len()..prefix.len() + closure.len();
    let oxc = veryn_lang::ts::lower::file(&path(), s.as_bytes(), |_| SiteKind::Call).unwrap();
    let f = oxc
        .module
        .functions()
        .iter()
        .find(|f| f.key().qualified_symbol() == "run")
        .unwrap();
    let point = Point::Terminator(f.entry());
    let loc = &oxc.locations[f.key()].points[&point];
    assert_eq!(
        f.blocks()[f.entry().index()].terminator(),
        &Terminator::Unknown(reason),
        "{s}"
    );
    assert_eq!(loc.start as usize..loc.end as usize, expected, "{s}");
    for g in [Typescript, Tsx] {
        stopped(&unit(g, &s), 0, expected.clone(), reason);
    }
}
#[test]
fn closure_rebind_stops() {
    for write in ["x = 1", "x += 1", "x++", "[x] = ys"] {
        for inner in ["", "()=>"] {
            ts_stop(
                "function run(x,ys){const f=",
                &format!("()=>{inner}{{{write};}}"),
                ";}",
                UnsupportedReason::Expression,
            );
        }
    }
    let u = unit(Python, "def run(x):\n def g():\n  nonlocal x\n  x = 1");
    stopped(&u, 0, 13..42, UnsupportedReason::Expression);
}
#[test]
fn closure_direct_eval_stops() {
    for child in ["()=>eval('x')", "()=>()=>eval('x')"] {
        ts_stop(
            "function run(x){const f=",
            child,
            ";}",
            UnsupportedReason::DynamicCode,
        );
    }
    for child in ["lambda:eval('x')", "lambda:lambda:eval('x')"] {
        stopped(
            &unit(Python, &format!("def run(x):\n f={child}")),
            0,
            15..15 + child.len(),
            UnsupportedReason::DynamicCode,
        );
    }
}
#[test]
fn closure_uninitialized_capture_stops() {
    ts_stop(
        "function run(){const f=",
        "()=>x",
        "; let x=1;}",
        UnsupportedReason::Expression,
    );
    ts_stop(
        "function run(){let x=1; ",
        "function f(){return x;}",
        "}",
        UnsupportedReason::Expression,
    );
}

#[test]
fn closure_iife_and_callback() {
    use veryn_core::ir::{AllocKind, Callee, Instr, Operand};
    for g in [Typescript, Tsx, Python] {
        for callback in [false, true] {
            let s = match (g, callback) {
                (Python, false) => "def run(u,d):\n (lambda: g(u,d))()",
                (Python, true) => "def run(u,d):\n [d].forEach(lambda x: g(u,x))",
                (_, false) => "function run(u,d){(()=>g(u,d))()}",
                (_, true) => "function run(u,d){[d].forEach(x=>g(u,x))}",
            };
            let u = unit(g, s);
            assert!(u.gaps.is_empty(), "{s} {:?}", u.gaps);
            let parent = u.bodies.iter().find(|b| b.owner == Some(0)).unwrap();
            let instrs = parent.ir.blocks()[0].instrs();
            let [
                ..,
                Instr::Alloc {
                    dst,
                    kind: AllocKind::Closure { func, captures },
                },
                Instr::Call { callee, args, .. },
            ] = instrs
            else {
                panic!("{}", parent.ir)
            };
            assert_eq!(func, &key("run::<anon>", 0));
            assert_eq!(
                captures.as_slice(),
                &parent.ir.params()[..if callback { 1 } else { 2 }]
            );
            if callback {
                assert!(
                    matches!(callee,Callee::Opaque{name,receiver:Some(_),..} if name=="forEach")
                );
                assert_eq!(args, &[Operand::Local(*dst)]);
            } else {
                assert_eq!(callee, &Callee::Dynamic(Operand::Local(*dst)));
                assert!(args.is_empty());
            }
            assert_eq!(u.sites.iter().flatten().count(), 1);
        }
    }
}
#[test]
fn closure_python_definition_time() {
    let decorated = unit(Python, "def f():\n @d\n def h(): pass");
    gap(&decorated, 0, 10..11);
    gap(&decorated, 1, 14..27);
    for value in ["1", "2.5", "'s'", "None", "True", "False"] {
        let u = unit(Python, &format!("def f():\n def h(x={value}): return x"));
        assert!(u.gaps.is_empty(), "{value} {:?}", u.gaps);
        assert_eq!(
            u.bodies
                .iter()
                .find(|b| b.owner == Some(1))
                .unwrap()
                .ir
                .params()
                .len(),
            1
        );
    }
    let u = unit(Python, "def f():\n def h(x=g()): pass");
    gap(&u, 0, 10..28);
    assert_eq!(u.sites, [None]);
}

#[test]
fn definition_defaults() {
    let u = unit(Python, "def f():\n def h(x=g()): pass");
    gap(&u, 0, 10..28);
    gap(&u, 1, 16..21);
    assert_eq!(u.sites, [None]);
    for params in [
        "x=-1",
        "x=name",
        "x=a.b",
        "x=[1]",
        "x=f'{n}'",
        "x='a' 'b'",
        "x='a\\n'",
        "x='''a'''",
        "*,x=g()",
        "x=g(),/",
    ] {
        let s = format!("def f():\n def h({params}): pass");
        let u = unit(Python, &s);
        gap(&u, 0, 10..s.len());
        assert!(u.gaps.iter().any(|g| g.owner == Some(1)));
        assert!(u.sites.iter().all(Option::is_none));
    }
    for g in [Typescript, Tsx] {
        let u = unit(g, "function f(){const h=(x = g()) => 1;}");
        gap(&u, 1, 22..29);
        assert!(u.bodies.iter().any(|b| b.owner == Some(0)));
        assert_eq!(u.sites, [None]);
    }
}
#[test]
fn definition_annotations() {
    for sig in ["(x: T)", "(x:T=1)", "(*args:T)", "(**kwargs:T)", "(x) -> T"] {
        let s = format!("def f():\n def h{sig}: pass");
        let u = unit(Python, &s);
        gap(&u, 0, 10..s.len());
        assert!(u.gaps.iter().any(|g| g.owner == Some(1)));
    }
}
#[test]
fn definition_lambda() {
    let u = unit(Python, "def f():\n return lambda x=g(): 1");
    gap(&u, 0, 17..32);
    gap(&u, 1, 24..29);
    assert_eq!(u.sites, [None]);
    let u = unit(Python, "def f():\n return lambda x=1: 1");
    assert!(u.gaps.is_empty(), "{:?}", u.gaps);
    assert_eq!(u.bodies.len(), 3);
}
#[test]
fn definition_depth() {
    let u = unit(Python, "def f():\n def h():\n  def k(x=g()): pass");
    gap(&u, 0, 10..39);
    gap(&u, 1, 21..39);
    gap(&u, 2, 27..32);
    assert_eq!(u.sites, [None]);
}

#[path = "../../veryn-core/tests/support/finally_paths.rs"]
mod interpreter;
#[path = "shared_async/paths.rs"]
mod paths;

fn function(u: &Lowered, id: usize) -> &veryn_core::ir::FunctionIr {
    &u.bodies
        .iter()
        .find(|b| b.owner == Some(id))
        .unwrap_or_else(|| panic!("{:?}", u.gaps))
        .ir
}
#[test]
fn closure_later_definition_stops() {
    for g in [Typescript, Tsx, Python] {
        for (ts, py) in [
            ("x=2;", "x=2"),
            ("if(c){x=2;}", "if c: x=2"),
            (
                "try { g(); } catch (e) { x = 1; }",
                "try: g()\n except: x=1",
            ),
            ("try { g(); } finally { x=1; }", "try: g()\n finally: x=1"),
        ] {
            let (prefix, child, suffix) = if g == Python {
                ("def run(x,c):\n ", "def f(): return x", format!("\n {py}"))
            } else {
                ("function run(x,c){const f=", "()=>x", format!("; {ts}}}"))
            };
            let src = format!("{prefix}{child}{suffix}");
            let u = unit(g, &src);
            if g == Python && py == "if c: x=2" {
                // Rule 5: the conditional assignment is a lexical gap
                // confined to run, so run and the nested f stop there.
                let at = src.rfind("x=2").unwrap();
                gap(&u, 0, at..at + 3);
                gap(&u, 1, at..at + 3);
                continue;
            }
            stopped(
                &u,
                0,
                prefix.len()..prefix.len() + child.len(),
                UnsupportedReason::Expression,
            );
        }
        let before = if g == Python {
            "def run(x):\n x=2\n def g(): return x"
        } else {
            "function run(x){x=2; const f=()=>x;}"
        };
        let u = unit(g, before);
        assert!(matches!(
            function(&u, 0).blocks()[0].terminator(),
            Terminator::Return(_)
        ));
    }
}

#[test]
fn closure_loop_later_write() {
    let child = "() => x.owner";
    for g in [Typescript, Tsx] {
        for initial in ["", " = null"] {
            let prefix = format!(
                "function run(user,ys){{let x = load(); let f{initial}; for (const y of ys) {{ x = load(); requirePublisher(user, x); if (f) {{ opaque(f); }} publish(x); f = "
            );
            let s = format!("{prefix}{child}; }} }}");
            let u = unit(g, &s);
            if initial.is_empty() {
                let start = prefix.find("if (f)").unwrap() + 4;
                gap(&u, 0, start..start + 1);
            } else {
                stopped(
                    &u,
                    0,
                    prefix.len()..prefix.len() + child.len(),
                    UnsupportedReason::Expression,
                );
            }
        }
    }
    for g in [Typescript, Tsx, Python] {
        let (prefix, child, suffix) = if g == Python {
            (
                "def run(x,ys):\n for y in ys:\n  x=y\n  f=",
                "lambda: x",
                "",
            )
        } else {
            (
                "function run(x,ys){let f=null; for(const y of ys){x=y; f=",
                "()=>x",
                ";}}",
            )
        };
        let u = unit(g, &format!("{prefix}{child}{suffix}"));
        if g == Python {
            // Rule 5: the assignment in the loop body is a lexical gap
            // confined to run, so run and the lambda stop at it. Python
            // has no gap-free form of it.
            let at = prefix.rfind("f=").unwrap();
            let end = prefix.len() + child.len();
            gap(&u, 0, at..end);
            gap(&u, 1, at..end);
            continue;
        }
        stopped(
            &u,
            0,
            prefix.len()..prefix.len() + child.len(),
            UnsupportedReason::Expression,
        );
    }
}

#[test]
fn closure_body_owner() {
    for g in [Typescript, Tsx, Python] {
        for (ts, py) in [
            ("const f=(c)=>{g();}", "def f(c): g()"),
            (
                "const f=(c)=>{if(c){g()}else{s()}}",
                "def f(c):\n  if c: g()\n  else: s()",
            ),
        ] {
            let src = if g == Python {
                format!("def run():\n {py}")
            } else {
                format!("function run(){{{ts}}}")
            };
            let u = unit(g, &src);
            let parent = function(&u, 0);
            let child = function(&u, 1);
            let paths = interpreter::enumerate(parent);
            assert_eq!(paths.len(), 1);
            assert_eq!(paths[0].blocks, [parent.entry()]);
            assert!(paths[0].failures.is_empty());
            assert!(
                parent
                    .blocks()
                    .iter()
                    .flat_map(|b| b.instrs())
                    .all(|op| !matches!(op, veryn_core::ir::Instr::Call { .. }))
            );
            let count = if ts.contains("if") { 2 } else { 1 };
            assert_eq!(u.sites.len(), count);
            for site in &u.sites {
                assert_eq!(u.bodies[site.unwrap().0].owner, Some(1));
            }
            assert_eq!(paths::trace(child).all().len(), 2 * count);
        }
    }
}

#[test]
fn closure_async() {
    for g in [Typescript, Tsx, Python] {
        let rows: &[&str] = if g == Python {
            &["async def run():\n async def f(u,d):\n  await g(u,d)\n  s(d)"]
        } else {
            &[
                "async function run(){const f=async(u,d)=>{await g(u,d);s(d)}}",
                "async function run(){const f=async function(u,d){await g(u,d);s(d)}}",
                "async function run(){async function f(u,d){await g(u,d);s(d)}}",
            ]
        };
        for src in rows {
            let u = unit(g, src);
            assert!(u.gaps.is_empty(), "{src} {:?}", u.gaps);
            let t = paths::trace(function(&u, 1));
            assert_eq!(
                t.explicit,
                ["call g, await, call s, exit return".to_string()].into()
            );
            assert_eq!(
                t.all(),
                [
                    "call g, await, call s, exit return",
                    "fail g, exit throw",
                    "call g, fail await, exit throw",
                    "call g, await, fail s, exit throw"
                ]
                .map(str::to_string)
                .into()
            );
        }
    }
}

#[test]
fn python_method_owners() {
    for (src, span) in [
        ("class C:\n def f(self): pass", 10..27),
        ("class C:\n def f(self): g()", 23..26),
        ("class C:\n async def f(self): await g()", 10..15),
        ("@dec\ndef f(): g()", 14..17),
        ("@dec\ndef f(): pass", 5..18),
        ("class C:\n def f(self):\n  def h(): g()\n  h()", 10..43),
    ] {
        let u = unit(Python, src);
        gap(&u, 0, span);
        assert!(u.sites.iter().all(Option::is_none));
        if src.contains("def h") {
            gap(&u, 1, 25..37);
        }
    }
    let nested = unit(Python, "def run():\n class C:\n  def f(self): g()");
    gap(&nested, 0, 12..17);
    gap(&nested, 1, 23..39);
    assert_eq!(nested.sites, [None]);
    for src in ["def f(self): pass", "def f(self): g()"] {
        let u = unit(Python, src);
        assert!(u.gaps.is_empty());
        assert_eq!(function(&u, 0).key(), &key("f", 0));
        assert_eq!(
            function(&u, 0).blocks()[0].terminator(),
            &Terminator::Return(None)
        );
        assert_eq!(
            u.sites.iter().flatten().count(),
            usize::from(src.contains("g()"))
        );
    }
}

#[test]
fn closure_deferred_gaps() {
    for g in [Typescript, Tsx] {
        for (s, id, span) in [
            ("function run(){const f=()=>this;}", 1, 27..31),
            ("function run(){const f=()=>arguments;}", 1, 27..36),
            ("function run(){const f=function*(){yield 1}}", 1, 31..32),
            (
                "function run(){const f=async function*(){yield 1}}",
                1,
                23..28,
            ),
            ("function run(){const o={f(){g()}}}", 1, 24..32),
            ("class C{m(){g()}}", 0, 8..16),
            ("class C{get x(){return 1}}", 0, 8..11),
            ("class C{set x(v){g(v)}}", 0, 8..11),
            ("function run(){const f=()=>{yield 1}}", 1, 28..33),
        ] {
            gap(&unit(g, s), id, span);
        }
    }
    gap(&unit(Python, "def run():\n def f(): yield 1"), 1, 21..26);
    gap(
        &unit(Python, "def run():\n async def f(): yield 1"),
        1,
        27..32,
    );
}

fn checker(u: &Lowered, id: usize) -> &veryn_core::ir::Callee {
    function(u, id)
        .blocks()
        .iter()
        .flat_map(|b| b.instrs())
        .find_map(|i| match i {
            veryn_core::ir::Instr::Call { callee, .. } => Some(callee),
            _ => None,
        })
        .unwrap()
}

#[test]
fn closure_unsafe_names() {
    use veryn_core::ir::{Callee, Instr};
    for g in [Typescript, Tsx, Python] {
        for captured in [true, false] {
            for imported in [true, false] {
                let src = if g == Python {
                    let binding = if imported {
                        "require_publisher"
                    } else {
                        "other"
                    };
                    let child = if captured {
                        "f=lambda:check(user,doc)\n "
                    } else {
                        ""
                    };
                    format!(
                        "from docflow.auth import require_publisher\nfrom docflow.store import publish\ndef run(user,doc,other):\n check={binding}\n {child}check(user,doc)\n publish(doc)"
                    )
                } else {
                    let binding = if imported {
                        "requirePublisher"
                    } else {
                        "other"
                    };
                    let child = if captured {
                        "const f=()=>check(user,doc); "
                    } else {
                        ""
                    };
                    format!(
                        "import {{requirePublisher}} from './auth'; import {{publish}} from './store'; export function run(user,doc,other){{const check={binding}; {child}check(user,doc); publish(doc)}}"
                    )
                };
                let u = unit(g, &src);
                if imported {
                    gap(&u, 0, if g == Python { 109..126 } else { 122..138 });
                } else {
                    assert!(matches!(checker(&u, 0), Callee::Dynamic(_)));
                }
                if captured {
                    let at = src.find("check(user").unwrap();
                    stopped(&u, 1, at..at + 5, UnsupportedReason::Expression);
                    assert!(
                        function(&u, 1)
                            .blocks()
                            .iter()
                            .flat_map(|b| b.instrs())
                            .all(|i| !matches!(i, Instr::Call { .. }))
                    );
                }
            }
        }
    }
}

#[test]
fn closure_import_shadowing() {
    use veryn_core::ir::Callee;
    for g in [Typescript, Tsx] {
        for (prefix, wait) in [("", ""), ("async ", "await ")] {
            for (outer, id) in [
                ("function run(x){F}", 1),
                ("function run(){F let x=other;}", 1),
                ("function run(){F var x=other;}", 1),
                ("function run(){F function x(){}}", 1),
                ("function run(){try{g()}catch(x){F}}", 1),
                ("function run(){{let x=other; F}}", 1),
                ("function run(x){function mid(){F}}", 2),
            ] {
                let child = format!("const f={prefix}(u,d)=>{{{wait}x(u,d);publish(d);}};");
                let src = format!(
                    "import {{x}} from './auth'; import {{publish}} from './store'; {}",
                    outer.replace('F', &child)
                );
                let at = src.find("x(u,d)").unwrap();
                let u = unit(g, &src);
                stopped(&u, id, at..at + 1, UnsupportedReason::Expression);
                assert!(
                    function(&u, id)
                        .blocks()
                        .iter()
                        .all(|b| b.instrs().is_empty())
                );
            }
            let src = format!(
                "import {{x}} from './auth'; function run(){{const f={prefix}(u,d)=>{{{wait}x(u,d);}};}}"
            );
            assert!(
                matches!(checker(&unit(g,&src),1),Callee::Import{imported_name,..} if imported_name=="x")
            );
            assert!(matches!(
                checker(&unit(g, &src.replace("(u,d)", "(x,d)")), 1),
                Callee::Dynamic(_)
            ));
            let local = src.replace("import {x} from './auth';", "function x(){}");
            let at = local.find("x(u,d)").unwrap();
            gap(&unit(g, &local), 2, at..at + 6);
        }
    }
    for (body, id) in [
        ("def run(x):\n f=lambda u,d:x(u,d)", 1),
        ("def run():\n f=lambda u,d:x(u,d)\n x=other", 1),
        ("def run(x):\n def mid():\n  f=lambda u,d:x(u,d)", 2),
    ] {
        let src = format!("from docflow.auth import x\n{body}");
        let at = src.find("x(u,d)").unwrap();
        stopped(
            &unit(Python, &src),
            id,
            at..at + 1,
            UnsupportedReason::Expression,
        );
    }
    gap(
        &unit(
            Python,
            "from docflow.auth import x\ndef run():\n f=[lambda u,d:x(u,d) for x in xs]",
        ),
        1,
        53..59,
    );
    let src = "from docflow.auth import x\ndef run():\n f=lambda u,d:x(u,d)";
    assert!(
        matches!(checker(&unit(Python,src),1),Callee::Import{imported_name,..} if imported_name=="x")
    );
    assert!(matches!(
        checker(&unit(Python, &src.replace("u,d", "x,d")), 1),
        Callee::Dynamic(_)
    ));
}
#[test]
fn pattern_writes() {
    let prefix = "function run(x,ys,o,e){const f=";
    for inner in ["", "()=>"] {
        for write in [
            "({x} = ys)",
            "({x = 1} = ys)",
            "({a: {x}} = ys)",
            "({a:x} = ys)",
            "for (x of ys) {}",
            "for (x in o) {}",
            "for ({x} of ys) {}",
            "for ([x] of ys) {}",
            "try {} catch ({x}) {} x=e",
            "for (let {x} of ys) {} x=e",
        ] {
            ts_stop(
                prefix,
                &format!("()=>{inner}{{{write}}}"),
                ";}",
                UnsupportedReason::Expression,
            );
        }
        let closure = format!("()=>{inner}{{(<any>x) = e}}");
        let s = format!("{prefix}{closure};}}");
        let span = prefix.len()..prefix.len() + closure.len();
        stopped(
            &unit(Typescript, &s),
            0,
            span.clone(),
            UnsupportedReason::Expression,
        );
        let oxc = veryn_lang::ts::lower::file(&path(), s.as_bytes(), |_| SiteKind::Call).unwrap();
        let f = oxc
            .module
            .functions()
            .iter()
            .find(|f| f.key().qualified_symbol() == "run")
            .unwrap();
        assert_eq!(
            f.blocks()[f.entry().index()].terminator(),
            &Terminator::Unknown(UnsupportedReason::Expression)
        );
        let loc = &oxc.locations[f.key()].points[&Point::Terminator(f.entry())];
        assert_eq!(loc.start as usize..loc.end as usize, span);
    }
}

fn closure_slots(ir: &veryn_core::ir::FunctionIr) -> Vec<Vec<usize>> {
    use veryn_core::ir::{AllocKind, Instr};
    ir.blocks()
        .iter()
        .flat_map(|b| b.instrs())
        .filter_map(|ins| {
            if let Instr::Alloc {
                kind: AllocKind::Closure { captures, .. },
                ..
            } = ins
            {
                Some(captures.iter().map(|id| id.index()).collect())
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn pattern_locals() {
    for inner in ["", "()=>"] {
        for (stmt, slots) in [
            ("const {x} = ys", vec![1]),
            ("const {x = 1} = ys", vec![1]),
            ("for (const x of ys) {}", vec![1]),
            ("for (let {x} of ys) {}", vec![1]),
            ("({x}) => x", vec![]),
            ("try {} catch ({x}) {}", vec![]),
        ] {
            let s = format!("function run(x,ys){{const f=()=>{inner}{{{stmt}}};}}");
            let oxc =
                veryn_lang::ts::lower::file(&path(), s.as_bytes(), |_| SiteKind::Call).unwrap();
            let f = oxc
                .module
                .functions()
                .iter()
                .find(|f| f.key().qualified_symbol() == "run")
                .unwrap();
            assert_eq!(
                f.blocks()[f.entry().index()].terminator(),
                &Terminator::Return(None),
                "{s}"
            );
            for g in [Typescript, Tsx] {
                let u = unit(g, &s);
                let ir = function(&u, 0);
                assert_eq!(
                    ir.blocks()[0].terminator(),
                    &Terminator::Return(None),
                    "{s}"
                );
                assert_eq!(closure_slots(ir), std::slice::from_ref(&slots), "{s}");
                assert_eq!(
                    u.inventory
                        .lexical
                        .declarations
                        .iter()
                        .filter(|d| &*d.key.name == "x")
                        .count(),
                    2,
                    "{s}"
                );
            }
        }
    }
}
#[test]
fn shorthand_reads() {
    for g in [Typescript, Tsx] {
        for expr in ["()=>({x})", "()=>({x, y: 1})", "()=>()=>({x})"] {
            let s = format!("function run(x){{const f={expr};}}");
            let u = unit(g, &s);
            assert_eq!(closure_slots(function(&u, 0)), [vec![0]]);
            let at = s.find("{x").unwrap() + 1;
            gap(
                &u,
                if expr.starts_with("()=>()=>") { 2 } else { 1 },
                at..at + 1,
            );
        }
        gap(
            &unit(
                g,
                "function run(doc){let undefined = doc; const f=()=>undefined;}",
            ),
            0,
            22..31,
        );
        for expr in ["[,d]", "[...d]"] {
            gap(
                &unit(g, &format!("function run(d){{{expr}.forEach(x=>g(x))}}")),
                0,
                16..17,
            );
        }
        let expr = r"()=>{({\u0078}=ys)}";
        stopped(
            &unit(g, &format!("function run(x){{const f={expr};}}")),
            0,
            24..24 + expr.len(),
            UnsupportedReason::Expression,
        );
    }
    gap(
        &unit(Python, "def run(d):\n [*d].forEach(lambda x:g(x))"),
        0,
        13..14,
    );
}
