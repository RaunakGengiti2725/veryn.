use veryn_core::id::RepoPath;
use veryn_lang::{
    shared::lower::*,
    universal::Grammar::{self, *},
};
const ALL: [Grammar; 3] = [Typescript, Tsx, Python];
type Pair = (&'static str, &'static str);
fn unit(g: Grammar, s: &str) -> Lowered {
    lower(g, &RepoPath::new("src/demo").unwrap(), s.as_bytes()).unwrap()
}
fn owner(g: Grammar, (ts, py): Pair, asynchronous: bool) -> Body {
    let prefix = if asynchronous { "async " } else { "" };
    let args = "c, d, f, v, xs, ys, doc, other, u";
    let s = if g == Python {
        format!("{prefix}def run({args}):\n {}", py.replace('\n', "\n "))
    } else {
        format!("{prefix}function run({args}) {{ {ts} }}")
    };
    let u = unit(g, &s);
    assert!(
        u.gaps.is_empty(),
        "{g:?} {s} {:?} {:?}",
        u.gaps,
        u.inventory.mapped.unsupported
    );
    assert!(u.sites.iter().all(Option::is_some));
    u.bodies.into_iter().find(|b| b.owner == Some(0)).unwrap()
}
#[test]
fn async_owner_matches_sync() {
    for g in ALL {
        for row in [
            ("g(u,d);", "g(u,d)"),
            ("if(c){g()}else{s()}", "if c: g()\nelse: s()"),
            ("while(c){break;}", "while c: break"),
            ("try{a()}catch{h()}", "try: a()\nexcept: h()"),
            ("try{a()}finally{k()}", "try: a()\nfinally: k()"),
            ("return d;", "return d"),
        ] {
            assert_eq!(
                owner(g, row, true).ir.to_string(),
                owner(g, row, false).ir.to_string()
            );
        }
    }
}

#[path = "../../veryn-core/tests/support/finally_paths.rs"]
mod interpreter;
#[path = "shared_async/paths.rs"]
mod paths;
use paths::{Paths, trace};
use veryn_core::{evidence::UnknownCause, ir::*};

const STRAIGHT: Pair = ("await g(u, d); s(d)", "await g(u, d); s(d)");
const CLEANUP: Pair = (
    "try { await g(u, d); s(d) } finally { k() }",
    "try: await g(u, d); s(d)\nfinally: k()",
);
const LOCAL: Pair = (
    "const p = g(u, d); await p; s(d)",
    "p = g(u, d); await p; s(d)",
);
const REBOUND: Pair = (
    "let p = g(u, d); p = o(); await p; s(d)",
    "p = g(u, d); p = o(); await p; s(d)",
);
const WRITE: Pair = ("d = await load(); s(d)", "d = await load(); s(d)");
const TRY: Pair = (
    "try { await g(u, d) } catch (err) { h() } s(d)",
    "try: await g(u, d)\nexcept: h()\ns(d)",
);
const CATCH: Pair = (
    "try { a() } catch (err) { await g(u, d) } s(d)",
    "try: a()\nexcept: await g(u, d)\ns(d)",
);
const FINALLY: Pair = (
    "try { a() } finally { await g(u, d) } s(d)",
    "try: a()\nfinally: await g(u, d)\ns(d)",
);
const OVERRIDE: Pair = (
    "try { try { return; } finally { await g(u, d) } } catch (err) { h() } s(d)",
    "try:\n try: return\n finally: await g(u, d)\nexcept: h()\ns(d)",
);
const LOOP: Pair = (
    "for (const x of xs) { await g(u, x); if (c) break; } s(d)",
    "for x in xs:\n await g(u, x)\n if c: break\ns(d)",
);

fn set(rows: &[&str]) -> Paths {
    let s: Paths = rows.iter().map(|x| x.to_string()).collect();
    assert_eq!(s.len(), rows.len());
    s
}
#[test]
fn async_repeatable() {
    for g in ALL {
        for row in [
            STRAIGHT, CLEANUP, LOCAL, REBOUND, WRITE, TRY, CATCH, FINALLY, OVERRIDE, LOOP,
        ] {
            assert_eq!(
                owner(g, row, true).ir.to_string(),
                owner(g, row, true).ir.to_string()
            );
        }
    }
}
#[test]
fn await_straight() {
    for g in ALL {
        let sync = owner(g, ("g(u, d); s(d)", "g(u, d); s(d)"), false);
        let t = trace(&sync.ir);
        assert_eq!(t.explicit, set(&["call g, call s, exit return"]));
        assert_eq!(
            t.all(),
            set(&[
                "call g, call s, exit return",
                "fail g, exit throw",
                "call g, fail s, exit throw"
            ])
        );
        for row in [STRAIGHT, LOCAL] {
            let t = trace(&owner(g, row, true).ir);
            assert_eq!(t.explicit, set(&["call g, await, call s, exit return"]));
            assert_eq!(
                t.all(),
                set(&[
                    "call g, await, call s, exit return",
                    "fail g, exit throw",
                    "call g, fail await, exit throw",
                    "call g, await, fail s, exit throw"
                ])
            );
        }
    }
}
fn copy_chain(row: Pair, rebound: bool) {
    for g in ALL {
        let f = owner(g, row, true).ir;
        assert_eq!(f.blocks().len(), 1);
        let ops = f.blocks()[0].instrs();
        let result = |i: usize, name: &str| {
            let Instr::Call { site, dst, .. } = &ops[i] else {
                panic!("{f}")
            };
            assert_eq!(site.callee_hint(), name);
            *dst
        };
        let guard = result(2, "g");
        let Instr::Assign {
            dst: p,
            src: Operand::Local(first),
        } = ops[3]
        else {
            panic!("{f}")
        };
        assert_eq!(first, guard);
        assert_eq!(f.local_name(p), Some(&LocalName::Source("p".into())));
        let at = if rebound {
            let replacement = result(4, "o");
            assert_ne!(guard, replacement);
            assert_eq!(
                ops[5],
                Instr::Assign {
                    dst: p,
                    src: Operand::Local(replacement)
                }
            );
            6
        } else {
            4
        };
        let Instr::Assign {
            dst,
            src: Operand::Local(source),
        } = ops[at]
        else {
            panic!("{f}")
        };
        assert_eq!(source, p);
        assert_eq!(f.local_name(dst), Some(&LocalName::Temp));
        assert_eq!(ops.iter().filter(|op| op.dst() == Some(dst)).count(), 1);
        assert!(matches!(ops[at+1],Instr::Await{src:Operand::Local(v),..} if v==dst));
        assert_eq!(
            ops.iter().filter(|op| op.dst() == Some(p)).count(),
            1 + usize::from(rebound)
        );
    }
}
#[test]
fn await_promise_local() {
    copy_chain(LOCAL, false)
}
#[test]
fn await_reassigned_promise() {
    copy_chain(REBOUND, true)
}
#[test]
fn await_no_early_write() {
    for g in ALL {
        let f = owner(g, WRITE, true).ir;
        assert_eq!(f.blocks().len(), 1);
        let d = f.params()[1];
        let ops = f.blocks()[0].instrs();
        let [
            Instr::Call { dst: promise, .. },
            Instr::Await {
                src: Operand::Local(src),
                dst,
            },
            Instr::Assign {
                dst: slot,
                src: Operand::Local(value),
            },
            Instr::Assign {
                src: Operand::Local(read),
                ..
            },
            Instr::Call { .. },
        ] = ops
        else {
            panic!("{f}")
        };
        assert_eq!(promise, src);
        assert_eq!(dst, value);
        assert_eq!((*slot, *read), (d, d));
        assert!(ops[..2].iter().all(|op| op.dst() != Some(d)));
        assert_eq!(
            trace(&f).all(),
            set(&[
                "fail load, exit throw",
                "call load, fail await, exit throw",
                "call load, await, fail s, exit throw",
                "call load, await, call s, exit return"
            ])
        );
    }
}

// Only unmarked exception materialization may be removed. Explicit unwind
// failures, including failure of a handler's type test, remain observable.
fn exact(f: &FunctionIr, raw: Paths, projected: Paths, dropped: Paths) {
    let t = trace(f);
    let all = t.all();
    assert_eq!(all, raw.union(&dropped).cloned().collect(), "{f}");
    let materialization: Paths = t
        .implicit
        .iter()
        .filter(|p| p.ends_with("fail exc, exit throw"))
        .cloned()
        .collect();
    assert_eq!(materialization.len(), dropped.len());
    assert_eq!(materialization, dropped);
    assert!(t.explicit.is_disjoint(&materialization));
    let kept: Paths = all.difference(&materialization).cloned().collect();
    assert_eq!(kept, raw);
    let got: Paths = kept
        .iter()
        .map(|p| {
            p.split(", ")
                .filter(|&e| e != "exc")
                .collect::<Vec<_>>()
                .join(", ")
        })
        .collect();
    assert_eq!(got, projected);
}
#[test]
fn await_finalizer_routes() {
    let raw = [
        "call g, await, call s, enter normal, call k, resume normal, exit return",
        "call g, await, call s, enter normal, fail k, exit throw",
        "fail g, exc, enter throw, call k, resume throw, exit throw",
        "fail g, exc, enter throw, fail k, exit throw",
        "call g, fail await, exc, enter throw, call k, resume throw, exit throw",
        "call g, fail await, exc, enter throw, fail k, exit throw",
        "call g, await, fail s, exc, enter throw, call k, resume throw, exit throw",
        "call g, await, fail s, exc, enter throw, fail k, exit throw",
    ];
    let projected = [
        "call g, await, call s, enter normal, call k, resume normal, exit return",
        "call g, await, call s, enter normal, fail k, exit throw",
        "fail g, enter throw, call k, resume throw, exit throw",
        "fail g, enter throw, fail k, exit throw",
        "call g, fail await, enter throw, call k, resume throw, exit throw",
        "call g, fail await, enter throw, fail k, exit throw",
        "call g, await, fail s, enter throw, call k, resume throw, exit throw",
        "call g, await, fail s, enter throw, fail k, exit throw",
    ];
    for g in ALL {
        exact(
            &owner(g, CLEANUP, true).ir,
            set(&raw),
            set(&projected),
            set(&[
                "fail g, fail exc, exit throw",
                "call g, fail await, fail exc, exit throw",
                "call g, await, fail s, fail exc, exit throw",
            ]),
        );
        exact(
            &owner(
                g,
                (
                    "try { g(u, d); s(d) } finally { k() }",
                    "try: g(u, d); s(d)\nfinally: k()",
                ),
                false,
            )
            .ir,
            set(&[
                "call g, call s, enter normal, call k, resume normal, exit return",
                "call g, call s, enter normal, fail k, exit throw",
                raw[2],
                raw[3],
                "call g, fail s, exc, enter throw, call k, resume throw, exit throw",
                "call g, fail s, exc, enter throw, fail k, exit throw",
            ]),
            set(&[
                "call g, call s, enter normal, call k, resume normal, exit return",
                "call g, call s, enter normal, fail k, exit throw",
                projected[2],
                projected[3],
                "call g, fail s, enter throw, call k, resume throw, exit throw",
                "call g, fail s, enter throw, fail k, exit throw",
            ]),
            set(&[
                "fail g, fail exc, exit throw",
                "call g, fail s, fail exc, exit throw",
            ]),
        );
    }
}

fn handler_paths(f: &FunctionIr, success: &[&str], failures: &[&str], binding: bool, typed: bool) {
    let mut raw = set(success);
    let mut projected = set(success);
    let mut dropped = Paths::new();
    for prefix in failures {
        if binding {
            dropped.insert(format!("{prefix}, fail exc, exit throw"));
        }
        let mut suffixes = vec![
            "call h, call s, exit return",
            "call h, fail s, exit throw",
            "fail h, exit throw",
        ];
        if typed {
            raw.insert(format!("{prefix}, exc, fail test, exit throw"));
            projected.insert(format!("{prefix}, fail test, exit throw"));
            suffixes.push("exit throw");
        }
        for suffix in suffixes {
            let landing = match (binding, typed) {
                (true, true) => "exc, test, ",
                (true, false) => "exc, ",
                (false, false) => "",
                _ => unreachable!(),
            };
            raw.insert(format!("{prefix}, {landing}{suffix}"));
            let check = if typed { "test, " } else { "" };
            projected.insert(format!("{prefix}, {check}{suffix}"));
        }
    }
    exact(f, raw, projected, dropped);
}
#[test]
fn await_in_try() {
    for g in ALL {
        handler_paths(
            &owner(g, TRY, true).ir,
            &[
                "call g, await, call s, exit return",
                "call g, await, fail s, exit throw",
            ],
            &["fail g", "call g, fail await"],
            g != Python,
            false,
        );
        handler_paths(
            &owner(
                g,
                (
                    "try { g(u, d) } catch (err) { h() } s(d)",
                    "try: g(u, d)\nexcept: h()\ns(d)",
                ),
                false,
            )
            .ir,
            &["call g, call s, exit return", "call g, fail s, exit throw"],
            &["fail g"],
            g != Python,
            false,
        );
    }
}
#[test]
fn await_in_catch() {
    for g in ALL {
        let mut raw = set(&["call a, call s, exit return", "call a, fail s, exit throw"]);
        let mut projected = raw.clone();
        for suffix in [
            "fail g, exit throw",
            "call g, fail await, exit throw",
            "call g, await, call s, exit return",
            "call g, await, fail s, exit throw",
        ] {
            let head = if g == Python { "fail a" } else { "fail a, exc" };
            raw.insert(format!("{head}, {suffix}"));
            projected.insert(format!("fail a, {suffix}"));
        }
        exact(
            &owner(g, CATCH, true).ir,
            raw,
            projected,
            if g == Python {
                Paths::new()
            } else {
                set(&["fail a, fail exc, exit throw"])
            },
        );
    }
}
#[test]
fn await_in_finally() {
    for g in ALL {
        for asynchronous in [false, true] {
            let row = if asynchronous {
                FINALLY
            } else {
                (
                    "try { a() } finally { g(u, d) } s(d)",
                    "try: a()\nfinally: g(u, d)\ns(d)",
                )
            };
            let mut raw = Paths::new();
            let mut projected = Paths::new();
            for (head, visible, resume) in [
                (
                    "call a, enter normal",
                    "call a, enter normal",
                    "resume normal, call s, exit return",
                ),
                (
                    "call a, enter normal",
                    "call a, enter normal",
                    "resume normal, fail s, exit throw",
                ),
                (
                    "fail a, exc, enter throw",
                    "fail a, enter throw",
                    "resume throw, exit throw",
                ),
            ] {
                let call = if asynchronous {
                    "call g, await"
                } else {
                    "call g"
                };
                raw.insert(format!("{head}, {call}, {resume}"));
                projected.insert(format!("{visible}, {call}, {resume}"));
                raw.insert(format!("{head}, fail g, exit throw"));
                projected.insert(format!("{visible}, fail g, exit throw"));
                if asynchronous {
                    raw.insert(format!("{head}, call g, fail await, exit throw"));
                    projected.insert(format!("{visible}, call g, fail await, exit throw"));
                }
            }
            exact(
                &owner(g, row, asynchronous).ir,
                raw,
                projected,
                set(&["fail a, fail exc, exit throw"]),
            );
        }
    }
}
fn pending_return(f: &FunctionIr, asynchronous: bool, binding: bool, typed: bool) {
    if asynchronous {
        handler_paths(
            f,
            &["enter return, call g, await, resume return, exit return"],
            &["enter return, fail g", "enter return, call g, fail await"],
            binding,
            typed,
        );
    } else {
        handler_paths(
            f,
            &["enter return, call g, resume return, exit return"],
            &["enter return, fail g"],
            binding,
            typed,
        );
    }
}
#[test]
fn await_overrides_return() {
    for g in ALL {
        pending_return(&owner(g, OVERRIDE, true).ir, true, g != Python, false);
        pending_return(
            &owner(
                g,
                (
                    "try { try { return; } finally { g(u, d) } } catch (err) { h() } s(d)",
                    "try:\n try: return\n finally: g(u, d)\nexcept: h()\ns(d)",
                ),
                false,
            )
            .ir,
            false,
            g != Python,
            false,
        );
    }
    for (a, w, offset) in [("", "", 45), ("async ", "await ", 51)] {
        let s = format!(
            "{a}def run(c, d, f, v, xs, ys, doc, other, u):\n try:\n  try: return\n  finally: {w}g(u, d)\n except Exception as err: h()\n s(d)"
        );
        let u = unit(Python, &s);
        let [gap] = u.gaps.as_slice() else {
            panic!("{:?}", u.gaps)
        };
        assert_eq!(
            (gap.owner, gap.cause),
            (Some(0), UnknownCause::UnsupportedConstruct)
        );
        assert_eq!(
            (gap.location.offset, gap.location.line, gap.location.column),
            (offset, 2, 2)
        );
        assert_eq!(
            u.inventory.mapped.operations[gap.operation.unwrap()].syntax,
            "try_statement"
        );
        assert!(u.bodies.iter().all(|b| b.owner.is_none()));
    }
}
#[test]
fn await_typed_handler() {
    for (a, w) in [("", ""), ("async ", "await ")] {
        let s = format!(
            "{a}def run(c, d, f, v, xs, ys, doc, other, u, Exception):\n try:\n  try: return\n  finally: {w}g(u, d)\n except Exception as err: h()\n s(d)"
        );
        let u = unit(Python, &s);
        assert!(u.gaps.is_empty());
        let f = &u.bodies.iter().find(|b| b.owner == Some(0)).unwrap().ir;
        pending_return(f, !a.is_empty(), true, true);
    }
}
#[test]
fn await_in_loop() {
    let mut want = Paths::new();
    for n in 0..=2 {
        let prefix = "step, call g, await, ".repeat(n);
        for suffix in [
            "fail step, exit throw",
            "step, call s, exit return",
            "step, fail s, exit throw",
        ] {
            want.insert(format!("{prefix}{suffix}"));
        }
        if n < 2 {
            for suffix in [
                "step, fail g, exit throw",
                "step, call g, fail await, exit throw",
                "step, call g, await, fail close, exit throw",
                "step, call g, await, close, call s, exit return",
                "step, call g, await, close, fail s, exit throw",
            ] {
                want.insert(format!("{prefix}{suffix}"));
            }
        }
    }
    for g in ALL {
        let f = owner(g, LOOP, true).ir;
        assert_eq!(trace(&f).all(), want, "{f}");
    }
}
#[test]
fn await_spans_distinct() {
    for g in ALL {
        let s = if g == Python {
            "async def run(u, d):\n try: await g(u, d)\n except: pass"
        } else {
            "async function run(u, d){try{await g(u, d)}catch{}}"
        };
        let u = unit(g, s);
        assert!(u.gaps.is_empty());
        let b = u.bodies.iter().find(|b| b.owner == Some(0)).unwrap();
        let entry = b.ir.entry();
        let block = b.ir.block(entry).unwrap();
        assert!(
            matches!(block.terminator(),Terminator::Region{marks,normal,unwind} if marks==&[2,3] && normal!=unwind)
        );
        for (index, want) in [(2, "g(u, d)"), (3, "await g(u, d)")] {
            let source = &b.locations[&Point::Instr(InstrRef {
                block: entry,
                index,
            })];
            let op = &u.inventory.mapped.operations[source.operation];
            assert_eq!(&s[op.span.clone()], want);
            assert_eq!(source.location.offset, s.find(want).unwrap());
        }
    }
}
#[test]
fn async_closure_owners() {
    for g in ALL {
        let rows = if g == Python {
            vec![
                ("async def f():\n async def h(): await g()", 1, 1, 1),
                ("async def f():\n def h(): pass", 1, 0, 0),
            ]
        } else {
            vec![
                ("const f=async()=>await g()", 0, 1, 1),
                ("const f=async function(){await g()}", 0, 1, 1),
                ("async function f(){async function h(){await g()}}", 1, 1, 1),
                ("async function f(){function h(){}}", 1, 0, 0),
                ("async function f(){return ()=>g()}", 1, 1, 0),
            ]
        };
        for (s, id, calls, awaits) in rows {
            let u = unit(g, s);
            assert!(u.gaps.is_empty(), "{s} {:?}", u.gaps);
            let child = u.bodies.iter().find(|b| b.owner == Some(id)).unwrap();
            let parent = u
                .bodies
                .iter()
                .find(|b| b.owner == id.checked_sub(1))
                .unwrap();
            assert!(
                matches!(parent.ir.blocks()[0].instrs().first(),Some(Instr::Alloc{kind:AllocKind::Closure{func,captures},..}) if func==child.ir.key() && captures.is_empty())
            );
            assert_eq!(u.sites.len(), calls);
            assert!(
                u.sites
                    .iter()
                    .all(|x| x.is_some_and(|(b, _)| u.bodies[b].owner == Some(id)))
            );
            assert_eq!(
                child
                    .ir
                    .blocks()
                    .iter()
                    .flat_map(|b| b.instrs())
                    .filter(|i| matches!(i, Instr::Await { .. }))
                    .count(),
                awaits
            );
        }
    }
}
#[test]
fn async_deferred_gaps() {
    for g in ALL {
        let rows = if g == Python {
            vec![
                ("def f(): await g()", Some(0), 9..14),
                ("def f():\n try: await g()\n except: pass", Some(0), 10..38),
                ("await g()", None, 0..5),
                ("async def f(): yield x", Some(0), 15..20),
                ("async def f():\n async with a: pass", Some(0), 16..21),
                ("async def f():\n async for x in xs: pass", Some(0), 16..21),
                (
                    "async def f(): return [x async for x in xs]",
                    Some(0),
                    22..23,
                ),
                ("async def f(): return lambda: await g()", Some(0), 22..39),
                ("async def f(): return lambda: await g()", Some(1), 30..35),
                ("async lambda: await g()", Some(0), 14..19),
                ("class C:\n async def f(self): await g()", Some(0), 10..15),
                ("class C:\n await g()", None, 0..5),
                ("async def f():\n def h(): await g()", Some(0), 16..34),
                ("async def f():\n def h(): await g()", Some(1), 25..30),
                ("@d\nasync def f(): pass", Some(0), 3..8),
            ]
        } else {
            vec![
                ("function f(){await g()}", Some(0), 13..18),
                ("function f(){try{await g()}catch{}}", Some(0), 13..34),
                ("await g()", None, 0..5),
                (
                    "async function f(){for await(const x of xs){}}",
                    Some(0),
                    23..28,
                ),
                ("async function f(){using x=g()}", Some(0), 19..24),
                ("async function f(){await using x=g()}", Some(0), 25..30),
                ("async function* f(){yield x}", Some(0), 0..5),
                ("async function f(){yield x}", Some(0), 19..24),
                ("class C{async f(){await g()}}", Some(0), 8..13),
                ("class C{ x=await g() }", None, 0..5),
                (
                    "async function f(){function h(){await g()}}",
                    Some(0),
                    19..42,
                ),
                (
                    "async function f(){function h(){await g()}}",
                    Some(1),
                    32..37,
                ),
            ]
        };
        for (s, id, span) in rows {
            let u = unit(g, s);
            assert!(!u.bodies.iter().any(|b| b.owner == id), "{g:?} {s}");
            let gap = u.gaps.iter().find(|x| x.owner == id).unwrap();
            let op = &u.inventory.mapped.operations[gap.operation.unwrap()];
            assert_eq!(gap.cause, UnknownCause::UnsupportedConstruct, "{g:?} {s}");
            assert_eq!(gap.location.offset, span.start, "{g:?} {s}");
            assert_eq!(op.span, span, "{g:?} {s}");
        }
    }
}
#[test]
fn await_expression_positions() {
    for g in ALL {
        for row in [
            ("return await g();", "return await g()"),
            ("s(await g());", "s(await g())"),
            ("return await (await g());", "return await (await g())"),
            ("if(await g()){s(d)}", "if await g(): s(d)"),
        ] {
            let body = owner(g, row, true);
            let count = body
                .ir
                .blocks()
                .iter()
                .flat_map(|b| b.instrs())
                .filter(|i| matches!(i, Instr::Await { .. }))
                .count();
            assert_eq!(count, row.0.matches("await").count());
        }
    }
}
