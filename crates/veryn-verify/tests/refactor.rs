use Comparison::{Different, NotCompared, StructurallyEquivalent};
use std::collections::BTreeMap;
use veryn_core::{
    id::{RepoPath, SemanticKey, SiteKind},
    ir::{
        AllocKind, ConstValue, FunctionBuilder, FunctionIr, Instr, Operand, PendingKind,
        Terminator, UnsupportedReason,
    },
};
use veryn_lang::{shared::lower, ts, universal::Grammar};
use veryn_verify::refactor::{Body, Comparison, Input, MAX_BLOCKS, compare};

type Bodies<'a> = BTreeMap<SemanticKey, Body<'a>>;
fn input<'a>(m: &'a Bodies<'a>, name: &str) -> Input<'a> {
    Input {
        function: m
            .values()
            .find(|b| b.ir.key().qualified_symbol() == name)
            .copied(),
        closures: m,
    }
}
fn oxc(m: &ts::lower::Lowered) -> Bodies<'_> {
    m.module
        .functions()
        .iter()
        .map(|ir| {
            (
                ir.key().clone(),
                Body {
                    ir,
                    declared_async: m.declared_async.get(ir.key()).copied(),
                    has_gap: false,
                },
            )
        })
        .collect()
}
fn shared(m: &lower::Lowered) -> Bodies<'_> {
    m.bodies
        .iter()
        .filter(|b| b.owner.is_some())
        .map(|b| {
            (
                b.ir.key().clone(),
                Body {
                    ir: &b.ir,
                    declared_async: b.declared_async,
                    has_gap: m.gaps.iter().any(|g| g.owner == b.owner),
                },
            )
        })
        .collect()
}
fn pair(file: &str, a: &str, b: &str) -> Comparison {
    let path = RepoPath::new(file).unwrap();
    let check = |a: &Bodies<'_>, b: &Bodies<'_>| {
        let (x, y) = (input(a, "f"), input(b, "f"));
        let r = compare(x, y);
        assert_eq!(r, compare(x, y));
        assert_eq!(r, compare(y, x));
        r
    };
    if file != "m.ts" {
        let grammar = if file == "m.py" {
            Grammar::Python
        } else {
            Grammar::Javascript
        };
        let parse = |s: &str| lower::lower(grammar, &path, s.as_bytes()).unwrap();
        check(&shared(&parse(a)), &shared(&parse(b)))
    } else {
        let parse = |s: &str| ts::lower::file(&path, s.as_bytes(), |_| SiteKind::Call).unwrap();
        check(&oxc(&parse(a)), &oxc(&parse(b)))
    }
}
const JS: &str = "function f(x){return x;}";
const PY: &str = "def f(x):\n    return x\n";
#[test]
fn refactor_limit_export() {
    assert_eq!(
        pair("m.ts", JS, "export function f(x){return x;}"),
        StructurallyEquivalent
    );
}
#[test]
fn refactor_limit_parameter_type() {
    assert_eq!(
        pair("m.ts", JS, "function f(x: string){return x;}"),
        StructurallyEquivalent
    );
    assert_eq!(
        pair("m.py", PY, "def f(x: int):\n    return x\n"),
        StructurallyEquivalent
    );
}
#[test]
fn refactor_limit_return_type() {
    assert_eq!(
        pair("m.ts", JS, "function f(x): number{return x;}"),
        StructurallyEquivalent
    );
    assert_eq!(
        pair("m.py", PY, "def f(x) -> int:\n    return x\n"),
        StructurallyEquivalent
    );
}
#[test]
fn refactor_limit_type_parameters() {
    assert_eq!(
        pair("m.ts", JS, "function f<T>(x){return x;}"),
        StructurallyEquivalent
    );
}
#[test]
fn refactor_limit_decorator() {
    assert_eq!(
        pair("m.py", PY, "@mark\ndef f(x):\n    return x\n"),
        NotCompared("missing body")
    );
}
#[test]
fn refactor_limit_defaults_and_generators() {
    for (file, a, b) in [
        ("m.ts", JS, "function* f(x){return x;}"),
        ("m.ts", JS, "function f(x=1){return x;}"),
        ("m.py", PY, "def f(x=1):\n    return x\n"),
    ] {
        assert!(matches!(pair(file, a, b), NotCompared(_)));
    }
}
#[test]
fn async_declaration_without_await() {
    for (file, a, b) in [
        ("m.ts", JS, "async function f(x){return x;}"),
        ("m.py", PY, "async def f(x):\n    return x\n"),
    ] {
        assert!(matches!(pair(file,a,b),Different(d) if d.kind=="async"));
    }
}
#[test]
fn unknown_async_is_not_equal() {
    for (grammar, file) in [(Grammar::Javascript, "m.js"), (Grammar::Typescript, "m.ts")] {
        let parse =
            |s: &str| lower::lower(grammar, &RepoPath::new(file).unwrap(), s.as_bytes()).unwrap();
        let a = parse(JS);
        let b = parse("async function f(x){return x;}");
        assert_eq!(
            compare(input(&shared(&a), "f"), input(&shared(&b), "f")),
            NotCompared("async declaration not known")
        );
    }
}
fn cases(js: [&str; 2], py: [&str; 2], expected: fn(&Comparison) -> bool) {
    assert_eq!(
        pair("m.js", js[0], js[1]),
        NotCompared("async declaration not known")
    );
    for (file, [a, b]) in [("m.ts", js), ("m.py", py)] {
        let r = pair(file, a, b);
        assert!(expected(&r), "{file}: {a} vs {b}: {r:?}");
    }
}
fn changed(r: &Comparison) -> bool {
    matches!(r,Different(d) if !d.position.is_empty())
}
#[test]
fn renamed_and_reformatted() {
    cases(
        [
            "function f(x){const a=x;return a;}",
            "\n// moved\nfunction f(x) { const item = x; return item; }",
        ],
        [
            "def f(x):\n    a=x\n    return a\n",
            "\n# moved\ndef f(x):\n    item = x\n    return item\n",
        ],
        |r| *r == StructurallyEquivalent,
    );
}
#[test]
fn await_added() {
    cases(
        [
            "async function f(x){return x;}",
            "async function f(x){return await x;}",
        ],
        [
            "async def f(x):\n    return x\n",
            "async def f(x):\n    return await x\n",
        ],
        changed,
    );
}
#[test]
fn arguments_swapped() {
    cases(
        ["function f(x,y){g(x,y);}", "function f(x,y){g(y,x);}"],
        ["def f(x,y):\n    g(x,y)\n", "def f(x,y):\n    g(y,x)\n"],
        changed,
    );
}
#[test]
fn locals_swapped_once() {
    cases(
        [
            "function f(x,y){let a=x,b=y;g(a,b);}",
            "function f(x,y){let a=x,b=y;g(b,a);}",
        ],
        [
            "def f(x,y):\n    a=x\n    b=y\n    g(a,b)\n",
            "def f(x,y):\n    a=x\n    b=y\n    g(b,a)\n",
        ],
        changed,
    );
}
#[test]
fn branches_swapped() {
    cases(
        [
            "function f(x){if(x){a();}else{b();}}",
            "function f(x){if(x){b();}else{a();}}",
        ],
        [
            "def f(x):\n    if x:\n        a()\n    else:\n        b()\n",
            "def f(x):\n    if x:\n        b()\n    else:\n        a()\n",
        ],
        changed,
    );
}
#[test]
fn constant_changed() {
    cases(
        ["function f(){return 1;}", "function f(){return 2;}"],
        ["def f():\n    return 1\n", "def f():\n    return 2\n"],
        changed,
    );
}
#[test]
fn field_changed() {
    cases(
        ["function f(x){return x.a;}", "function f(x){return x.b;}"],
        ["def f(x):\n    return x.a\n", "def f(x):\n    return x.b\n"],
        changed,
    );
}
#[test]
fn callee_changed() {
    cases(
        ["function f(x){a(x);}", "function f(x){b(x);}"],
        ["def f(x):\n    a(x)\n", "def f(x):\n    b(x)\n"],
        changed,
    );
}
#[test]
fn guard_reordered() {
    cases(
        [
            "function f(x){check(x);use(x);}",
            "function f(x){use(x);check(x);}",
        ],
        [
            "def f(x):\n    check(x)\n    use(x)\n",
            "def f(x):\n    use(x)\n    check(x)\n",
        ],
        changed,
    );
}
#[test]
fn guard_removed() {
    cases(
        ["function f(x){check(x);use(x);}", "function f(x){use(x);}"],
        [
            "def f(x):\n    check(x)\n    use(x)\n",
            "def f(x):\n    use(x)\n",
        ],
        changed,
    );
}
#[test]
fn throw_added() {
    cases(
        [JS, "function f(x){throw x;}"],
        [PY, "def f(x):\n    raise x\n"],
        changed,
    );
}
#[test]
fn catch_changed() {
    cases(
        [
            "function f(x){try{g(x);}catch(e){a();}}",
            "function f(x){try{g(x);}catch(e){b();}}",
        ],
        [
            "def f(x):\n    try:\n        g(x)\n    except:\n        a()\n",
            "def f(x):\n    try:\n        g(x)\n    except:\n        b()\n",
        ],
        changed,
    );
}

#[test]
fn prototype_and_property() {
    let prototype = "function f(__proto__){return {__proto__: __proto__};}";
    for field in [
        "function f(__proto__){return {[\"__proto__\"]: __proto__};}",
        "function f(__proto__){return {__proto__};}",
    ] {
        assert_eq!(
            pair("m.ts", prototype, field),
            NotCompared("prototype write")
        );
    }
}

#[test]
fn refactor_limit_python_nested_default() {
    assert_eq!(
        pair(
            "m.py",
            "def f(v):\n    def h(a=1):\n        return a\n    return h\n",
            "def f(v):\n    def h(a=2):\n        return a\n    return h\n",
        ),
        StructurallyEquivalent
    );
}

#[test]
fn refactor_limit_python_list_tuple() {
    assert_eq!(
        pair(
            "m.py",
            "def f(x):\n    g([x])\n",
            "def f(x):\n    g((x,))\n",
        ),
        StructurallyEquivalent
    );
}

#[test]
fn opaque_object_literals() {
    let regex = "function f(){return /a/;}";
    for other in [
        "function f(){return /b/;}",
        "function f(){return /a/i;}",
        "function f(){return {};}",
    ] {
        assert_eq!(pair("m.ts", regex, other), NotCompared("opaque object"));
    }
    let object = "function f(){return {x: 1};}";
    assert_eq!(pair("m.ts", object, object), StructurallyEquivalent);
    assert_eq!(pair("m.ts", object, regex), NotCompared("opaque object"));
}

#[test]
fn except_type_changed() {
    // The type token is opaque, but the unsupported match already rules
    // out comparison before we inspect the allocation.
    assert_eq!(
        pair(
            "m.py",
            "def f():\n    try:\n        g()\n    except ValueError:\n        h()\n",
            "def f():\n    try:\n        g()\n    except TypeError:\n        h()\n",
        ),
        NotCompared("incomplete body")
    );
}

#[test]
fn source_closure_capture_changed() {
    let result = pair(
        "m.ts",
        "function f(a,b){return () => a;}",
        "function f(a,b){return () => b;}",
    );
    assert_eq!(result, NotCompared("incomplete body"));
}

// If a result here changes, pair captured locals in `walk` before accepting it.
#[test]
fn source_python_capture_swapped() {
    for (before, after, reason) in [
        (
            "def f(a, b):\n    def h():\n        return g(a, b)\n    return h\n",
            "def f(a, b):\n    def h():\n        return g(b, a)\n    return h\n",
            "incomplete body",
        ),
        (
            "def f(a, b):\n    return lambda: g(a, b)\n",
            "def f(a, b):\n    return lambda: g(b, a)\n",
            "async declaration not known",
        ),
    ] {
        assert_eq!(pair("m.py", before, after), NotCompared(reason));
    }
}

fn key(name: &str) -> SemanticKey {
    SemanticKey::new(RepoPath::new("m.ts").unwrap(), name, 0).unwrap()
}
fn body(ir: &FunctionIr) -> Body<'_> {
    Body {
        ir,
        declared_async: Some(false),
        has_gap: false,
    }
}
fn ir_pair(a: &FunctionIr, b: &FunctionIr) -> Comparison {
    let m = BTreeMap::new();
    compare(
        Input {
            function: Some(body(a)),
            closures: &m,
        },
        Input {
            function: Some(body(b)),
            closures: &m,
        },
    )
}
fn flag(x: bool) -> Operand {
    Operand::Const(ConstValue::Bool(x))
}

#[test]
fn await_operand_changed() {
    let build = |swap| {
        let mut b = FunctionBuilder::new(key("f"));
        let x = b.param("x");
        let y = b.param("y");
        let dst = b.temp();
        b.push(
            b.entry(),
            Instr::Await {
                dst,
                src: Operand::Local(if swap { y } else { x }),
            },
        );
        b.terminate(b.entry(), Terminator::Return(None));
        b.finish().unwrap()
    };
    assert!(
        matches!(ir_pair(&build(false),&build(true)),Different(d) if d.kind=="await" && d.position==[(0,0)])
    );
}

#[test]
fn two_locals_cannot_collapse() {
    let build = |same| {
        let mut b = FunctionBuilder::new(key("f"));
        let x = b.local("x");
        let y = b.local("y");
        for dst in [x, if same { x } else { y }] {
            b.push(
                b.entry(),
                Instr::Assign {
                    dst,
                    src: flag(true),
                },
            );
        }
        b.terminate(b.entry(), Terminator::Return(None));
        b.finish().unwrap()
    };
    assert!(changed(&ir_pair(&build(false), &build(true))));
}

#[test]
fn unwind_and_block_numbering() {
    let build = |reverse: bool, change: bool| {
        let mut b = FunctionBuilder::new(key(if reverse { "other" } else { "f" }));
        let (a, c) = (b.block(), b.block());
        let (normal, unwind) = if reverse { (c, a) } else { (a, c) };
        let dst = b.temp();
        b.push(
            b.entry(),
            Instr::Await {
                dst,
                src: flag(true),
            },
        );
        b.terminate(b.entry(), Terminator::Completion { normal, unwind })
            .terminate(normal, Terminator::Return(None))
            .terminate(unwind, Terminator::Throw(flag(change)));
        b.finish().unwrap()
    };
    assert_eq!(
        ir_pair(&build(false, false), &build(true, false)),
        StructurallyEquivalent
    );
    assert!(changed(&ir_pair(&build(false, false), &build(false, true))));
}

#[test]
fn finally_body_and_membership() {
    let build = |include: bool, value: bool| {
        let mut b = FunctionBuilder::new(key("f"));
        let entry = b.block();
        let tail = b.block();
        let resume = b.block();
        let f = b.finalizer(
            entry,
            if include {
                vec![entry, tail]
            } else {
                vec![entry]
            },
        );
        b.enter_finally(b.entry(), f, PendingKind::Return, resume)
            .terminate(entry, Terminator::Goto(tail))
            .terminate(tail, Terminator::Return(Some(flag(value))))
            .terminate(resume, Terminator::Return(None));
        b.finish().unwrap()
    };
    assert!(
        matches!(ir_pair(&build(false,false),&build(true,false)),Different(d) if d.kind=="finalizer body")
    );
    assert!(changed(&ir_pair(&build(true, false), &build(true, true))));
}

#[test]
fn unsupported_and_unknown() {
    let build = |mode| {
        let mut b = FunctionBuilder::new(key("f"));
        let reason = UnsupportedReason::ComputedRead;
        if mode == 1 {
            b.push(
                b.entry(),
                Instr::Unsupported {
                    dst: None,
                    reason,
                    operands: vec![],
                },
            );
        }
        b.terminate(
            b.entry(),
            if mode == 2 {
                Terminator::Unknown(reason)
            } else {
                Terminator::Return(None)
            },
        );
        b.finish().unwrap()
    };
    for n in [1, 2] {
        let x = build(n);
        for y in [build(0), build(n)] {
            assert_eq!(ir_pair(&x, &y), NotCompared("incomplete body"));
        }
    }
}

fn closure(name: &str, child: &str, second: bool) -> FunctionIr {
    let mut b = FunctionBuilder::new(key(name));
    let a = b.param("a");
    let c = b.param("c");
    let dst = b.temp();
    b.push(
        b.entry(),
        Instr::Alloc {
            dst,
            kind: AllocKind::Closure {
                func: key(child),
                captures: vec![if second { c } else { a }],
            },
        },
    );
    b.terminate(b.entry(), Terminator::Return(None));
    b.finish().unwrap()
}
#[test]
fn closure_capture_and_body() {
    let inner = |v| {
        let mut b = FunctionBuilder::new(key("inner"));
        b.terminate(b.entry(), Terminator::Return(Some(flag(v))));
        b.finish().unwrap()
    };
    let check = |capture, change| {
        let a = closure("f", "inner", false);
        let b = closure("f", "inner", capture);
        let x = inner(false);
        let y = inner(change);
        let left = BTreeMap::from([(key("f"), body(&a)), (key("inner"), body(&x))]);
        let right = BTreeMap::from([(key("f"), body(&b)), (key("inner"), body(&y))]);
        compare(input(&left, "f"), input(&right, "f"))
    };
    assert_eq!(check(false, false), StructurallyEquivalent);
    assert!(matches!(check(true,false),Different(d) if d.kind=="captures"));
    assert!(matches!(check(false,true),Different(d) if d.position==[(0,0),(0,0)]));
    let a = closure("f", "inner", false);
    assert_eq!(ir_pair(&a, &a), NotCompared("missing body"));
    let cycle = closure("f", "f", false);
    let m = BTreeMap::from([(key("f"), body(&cycle))]);
    assert_eq!(
        compare(input(&m, "f"), input(&m, "f")),
        NotCompared("closure depth limit")
    );
}

#[test]
fn size_limits() {
    let build = |blocks, ops| {
        let mut b = FunctionBuilder::new(key("f"));
        let dst = b.local("x");
        let mut at = b.entry();
        for _ in 0..ops {
            b.push(
                at,
                Instr::Assign {
                    dst,
                    src: flag(false),
                },
            );
        }
        for _ in 1..blocks {
            let next = b.block();
            b.terminate(at, Terminator::Goto(next));
            at = next;
        }
        b.terminate(at, Terminator::Return(None));
        b.finish().unwrap()
    };
    let max = lower::MAX_INSTRUCTIONS;
    let full = build(MAX_BLOCKS, max);
    assert_eq!(ir_pair(&full, &full), StructurallyEquivalent);
    assert_eq!(
        ir_pair(&full, &build(MAX_BLOCKS + 1, 0)),
        NotCompared("block limit")
    );
    assert_eq!(
        ir_pair(&full, &build(1, max + 1)),
        NotCompared("instruction limit")
    );
}

#[test]
fn refactor_limit_typescript_decorator() {
    let path = RepoPath::new("m.ts").unwrap();
    let a = b"class C { f(x) { return x; } }";
    let b = b"class C { @mark f(x) { return x; } }";
    let parse = |s: &[u8]| ts::lower::file(&path, s, |_| SiteKind::Call).unwrap();
    let lower = |s: &[u8]| lower::lower(Grammar::Typescript, &path, s).unwrap();
    let plain = parse(a);
    let decorated = parse(b);
    let left = oxc(&plain);
    let right = oxc(&decorated);
    assert_eq!(left[&key("C::f")].declared_async, None);
    assert!(right.is_empty());
    let x = lower(a);
    let y = lower(b);
    assert!(shared(&x).is_empty() && shared(&y).is_empty());
    for (l, r) in [(left, right), (shared(&x), shared(&y))] {
        assert_eq!(
            compare(input(&l, "C::f"), input(&r, "C::f")),
            NotCompared("missing body")
        );
    }
}

fn fixtures(check: impl Fn(&str, Bodies<'_>)) {
    let ts = include_bytes!("../../../fixtures/conformance/typescript/cases.ts");
    let js = include_bytes!("../../../fixtures/conformance/javascript/cases.js");
    let py = include_bytes!("../../../fixtures/conformance/python/cases.py");
    let m = ts::lower::file(&RepoPath::new("cases.ts").unwrap(), ts, |_| SiteKind::Call).unwrap();
    check("Oxc", oxc(&m));
    for (grammar, file, data) in [
        (Grammar::Typescript, "cases.ts", ts.as_slice()),
        (Grammar::Javascript, "cases.js", js.as_slice()),
        (Grammar::Python, "cases.py", py.as_slice()),
    ] {
        let m = lower::lower(grammar, &RepoPath::new(file).unwrap(), data).unwrap();
        check(file, shared(&m));
    }
}
#[test]
fn refactor_is_reflexive() {
    fixtures(|file, m| {
        assert!(!m.is_empty());
        let mut equivalent = 0;
        for &body in m.values() {
            let a = Input {
                function: Some(body),
                closures: &m,
            };
            match compare(a, a) {
                StructurallyEquivalent => {
                    assert!(
                        body.declared_async.is_some()
                            && !body.has_gap
                            && body.ir.unsupported().is_empty()
                    );
                    equivalent += 1;
                }
                NotCompared(reason) => assert!(
                    body.declared_async.is_none()
                        || body.has_gap
                        || !body.ir.unsupported().is_empty()
                        || matches!(
                            reason,
                            "unreachable blocks" | "missing body" | "opaque object"
                        ),
                    "{file}: {reason}"
                ),
                Different(d) => panic!("{file}: {d:?}"),
            }
        }
        eprintln!(
            "{file}: {equivalent} equivalent, {} not compared",
            m.len() - equivalent
        );
    });
}
#[test]
fn refactor_is_symmetric() {
    fixtures(|file, m| {
        for &a in m.values() {
            for &b in m.values() {
                let x = Input {
                    function: Some(a),
                    closures: &m,
                };
                let y = Input {
                    function: Some(b),
                    closures: &m,
                };
                assert_eq!(
                    compare(x, y),
                    compare(y, x),
                    "{file}: {:?} vs {:?}",
                    a.ir.key(),
                    b.ir.key()
                );
            }
        }
    });
}
