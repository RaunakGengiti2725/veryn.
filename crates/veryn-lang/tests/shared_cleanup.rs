#[path = "../../veryn-core/tests/support/finally_paths.rs"]
mod paths;
use paths::{Action, Path, enumerate};
use std::collections::BTreeSet;
use veryn_core::{evidence::UnknownCause, id::RepoPath, ir::*};
use veryn_lang::{
    shared::lower::*,
    universal::Grammar::{self, *},
};
const ALL: [Grammar; 3] = [Typescript, Tsx, Python];
type Set = BTreeSet<String>;

/// Whether a loop step tests for a next element: only that result decides a branch.
fn decides(ir: &FunctionIr, dst: LocalId) -> bool {
    ir.blocks().iter().any(|b| {
        matches!(b.terminator(), Terminator::Branch { cond: Operand::Local(c), .. } if *c == dst)
    })
}

fn tokens(ir: &FunctionIr, p: &Path) -> Vec<String> {
    let mut out = vec![];
    for (step, &id) in p.blocks.iter().enumerate() {
        let b = ir.block(id).unwrap();
        for (n, op) in b.instrs().iter().enumerate() {
            let fail = p.failures.contains(&(step, n as u32));
            let token = match op {
                Instr::Call {
                    callee: Callee::Opaque { name, .. },
                    ..
                } => format!("{} {name}", if fail { "fail" } else { "call" }),
                Instr::Unsupported {
                    reason: UnsupportedReason::Iteration,
                    dst,
                    operands,
                } if dst.is_none_or(|d| decides(ir, d)) => {
                    assert_eq!(operands.len(), 1);
                    format!(
                        "{}{}",
                        if fail { "fail " } else { "" },
                        if dst.is_some() { "step" } else { "close" }
                    )
                }
                Instr::Unsupported {
                    reason: UnsupportedReason::ExceptionHandling,
                    operands,
                    ..
                } => {
                    assert!(operands.len() <= 1);
                    format!(
                        "{}{}",
                        if fail { "fail " } else { "" },
                        if operands.is_empty() { "exc" } else { "test" }
                    )
                }
                Instr::Unsupported {
                    reason: UnsupportedReason::Iteration,
                    dst: Some(_),
                    operands,
                } if operands.len() == 1 => {
                    if !fail {
                        continue;
                    }
                    assert_eq!(out.pop().as_deref(), Some("step"));
                    "fail step".into()
                }
                Instr::Unsupported { .. } | Instr::Call { .. } => panic!("{op:?}"),
                _ => {
                    assert!(!fail);
                    continue;
                }
            };
            out.push(token);
            if fail {
                break;
            }
        }
        for e in p.events.iter().filter(|e| e.step == step) {
            out.push(format!(
                "{} {}",
                if e.action == Action::Enter {
                    "enter"
                } else {
                    "resume"
                },
                e.kind
            ));
        }
        match b.terminator() {
            Terminator::Return(_) => out.push("exit return".into()),
            Terminator::Throw(_) => out.push("exit throw".into()),
            Terminator::Unknown(_) => out.push("exit unknown".into()),
            _ => {}
        }
    }
    out
}
fn source(g: Grammar, ts: &str, py: &str) -> String {
    if g == Python {
        format!(
            "def run(c, d, f, v, xs, ys, doc, other):\n {}",
            py.replace('\n', "\n ")
        )
    } else {
        format!("function run(c, d, f, v, xs, ys, doc, other) {{ {ts} }}")
    }
}
fn unit(g: Grammar, s: &str) -> Lowered {
    lower(g, &RepoPath::new("src/demo").unwrap(), s.as_bytes()).unwrap()
}
fn ir(g: Grammar, s: &str) -> FunctionIr {
    checked_ir(g, s, false, None)
}

fn checked_ir(g: Grammar, s: &str, t6: bool, oracle: Option<&Set>) -> FunctionIr {
    let u = unit(g, s);
    assert!(u.gaps.is_empty(), "{g:?} {s} {:?}", u.gaps);
    let calls = &u.inventory.mapped.index.calls;
    let expected = if t6 {
        vec![true, false]
    } else {
        vec![true; calls.len()]
    };
    let actual = u.sites.iter().map(Option::is_some).collect::<Vec<_>>();
    assert_eq!(actual, expected, "source reachability {s}");
    let mut emitted = std::collections::BTreeMap::new();
    for (owner, b) in u.bodies.iter().enumerate() {
        for block in b.ir.block_ids() {
            for (n, op) in b.ir.block(block).unwrap().instrs().iter().enumerate() {
                if matches!(op, Instr::Call { .. }) {
                    let r = InstrRef {
                        block,
                        index: n as u32,
                    };
                    let offset = b.locations[&Point::Instr(r)].location.offset;
                    assert!(
                        emitted.insert(offset, (owner, r)).is_none(),
                        "duplicate call {s}"
                    );
                }
            }
        }
    }
    for (site, call) in u.sites.iter().zip(calls) {
        assert_eq!(*site, emitted.remove(&call.span.start), "{s}");
        if let Some(paths) = oracle {
            let name = call.name.as_ref().unwrap();
            let reached = paths.iter().any(|path| {
                path.split(", ")
                    .any(|event| event == format!("call {name}") || event == format!("fail {name}"))
            });
            assert_eq!(
                site.is_some(),
                reached,
                "interpreter reachability {name} in {s}"
            );
        }
    }
    assert!(emitted.is_empty());
    let f = u
        .bodies
        .into_iter()
        .find(|b| b.owner == Some(0))
        .unwrap()
        .ir;
    assert_eq!(f.finalizers().len(), s.matches("finally").count(), "{s}");
    f
}
fn paths_of(f: &FunctionIr) -> Set {
    enumerate(f)
        .iter()
        .map(|p| tokens(f, p).join(", "))
        .collect()
}
fn exact(ts: &str, py: &str, want: &[&str]) {
    let expected: Set = want.iter().map(|x| x.to_string()).collect();
    assert_eq!(expected.len(), want.len());
    for g in ALL {
        let s = source(g, ts, py);
        let f = ir(g, &s);
        let got = paths_of(&f);
        eprintln!("{g:?} {s} {got:?}");
        assert_eq!(got, expected, "{s}\n{f}");
    }
}
#[test]
fn cleanup_r3_paths() {
    exact(
        "try { if (c) { return; } g(); } finally { k(); } s();",
        "try:\n if c: return\n g()\nfinally: k()\ns()",
        &[
            "enter return, call k, resume return, exit return",
            "call g, enter normal, call k, resume normal, call s, exit return",
            "fail g, exc, enter throw, call k, resume throw, exit throw",
        ],
    );
}
#[test]
fn cleanup_r8_paths() {
    exact(
        "while (c) { try { w(); g(); } finally { break; } } s();",
        "while c:\n try: w(); g()\n finally: break\ns()",
        &[
            "call s, exit return",
            "call w, call g, enter normal, call s, exit return",
            "fail w, exc, enter throw, call s, exit return",
            "call w, fail g, exc, enter throw, call s, exit return",
        ],
    );
}
#[test]
fn cleanup_r9_paths() {
    exact(
        "try { try { if (c) { return; } g(); } finally { k1(); } } finally { k2(); } s();",
        "try:\n try:\n  if c: return\n  g()\n finally: k1()\nfinally: k2()\ns()",
        &[
            "enter return, call k1, resume return, enter return, call k2, resume return, exit return",
            "enter return, fail k1, exc, enter throw, call k2, resume throw, exit throw",
            "call g, enter normal, call k1, resume normal, enter normal, call k2, resume normal, call s, exit return",
            "call g, enter normal, fail k1, exc, enter throw, call k2, resume throw, exit throw",
            "fail g, exc, enter throw, call k1, resume throw, enter throw, call k2, resume throw, exit throw",
            "fail g, exc, enter throw, fail k1, exc, enter throw, call k2, resume throw, exit throw",
            "fail g, fail exc, exc, enter throw, call k2, resume throw, exit throw",
        ],
    );
}
#[test]
fn cleanup_nested_finalizer_break_inside_loop() {
    let ts =
        "while (c) { try { g(); } finally { try { if (d) { break; } } finally { k(); } } } s();";
    let py = "while c:\n try: g()\n finally:\n  try:\n   if d: break\n  finally: k()\ns()";
    let normal = "call g, enter normal, enter normal, call k, resume normal, resume normal, ";
    let mut expected = Set::new();
    for n in 0..=2 {
        let prefix = normal.repeat(n);
        expected.insert(format!("{prefix}call s, exit return"));
        if n < 2 {
            for head in ["call g, enter normal", "fail g, exc, enter throw"] {
                expected.insert(format!(
                    "{prefix}{head}, enter break, call k, resume break, call s, exit return"
                ));
            }
            expected.insert(format!("{prefix}fail g, exc, enter throw, enter normal, call k, resume normal, resume throw, exit throw"));
        }
    }
    exact(
        ts,
        py,
        &expected.iter().map(String::as_str).collect::<Vec<_>>(),
    );
}
fn gap_nested(ts: &str, py: &str, ret: bool) {
    for g in ALL {
        let end = if ret {
            "finally { z(); }"
        } else {
            "catch (e) { h(); }"
        };
        let except = if ret { "finally: z()" } else { "except: h()" };
        let mut s = source(
            g,
            &format!(
                "try {{ try {{ g(); }} finally {{ try {{ {ts} }} finally {{ k(); }} }} }} {end}"
            ),
            &format!("try:\n try: g()\n finally:\n  try:\n   {py}\n  finally: k()\n{except}"),
        );
        let offset = s.rfind("try").unwrap();
        s.push_str(if g == Python {
            "\ndef sibling(): ok()"
        } else {
            "\nfunction sibling(){ ok(); }"
        });
        let u = unit(g, &s);
        let [gap] = u.gaps.as_slice() else {
            panic!("{s} {:?}", u.gaps)
        };
        assert_eq!(
            (gap.owner, gap.cause, gap.location.offset),
            (Some(0), UnknownCause::UnsupportedConstruct, offset),
            "{s}"
        );
        eprintln!("{g:?} gap at {offset}");
        assert!(!u.bodies.iter().any(|b| b.owner == Some(0)));
        let sibling = &u.bodies.iter().find(|b| b.owner == Some(1)).unwrap().ir;
        assert_eq!(
            paths_of(sibling),
            Set::from(["call ok, exit return".into()])
        );
    }
}
#[test]
fn cleanup_gap_return_through_nested_finalizer() {
    gap_nested("if (c) { return; }", "if c: return", true);
}
#[test]
fn cleanup_gap_valued_return_through_nested_finalizer() {
    gap_nested("if (c) { return v; }", "if c: return v", true);
}
#[test]
fn cleanup_gap_throw_through_nested_finalizer() {
    gap_nested("throw v;", "raise v", false);
}
#[test]
fn cleanup_gap_implicit_failure_through_nested_finalizer() {
    gap_nested("f();", "f()", false);
}
#[test]
fn cleanup_override_direct_return_bridge() {
    exact(
        "try { try { g(); } finally { return; } } finally { z(); }",
        "try:\n try: g()\n finally: return\nfinally: z()",
        &[
            "call g, enter normal, enter return, call z, resume return, exit return",
            "fail g, exc, enter throw, enter return, call z, resume return, exit return",
            "fail g, fail exc, exc, enter throw, call z, resume throw, exit throw",
        ],
    );
}
#[test]
fn cleanup_nested_finalizer_return_without_outer() {
    exact(
        "try { g(); } finally { try { if (c) { return; } } finally { k(); } }",
        "try: g()\nfinally:\n try:\n  if c: return\n finally: k()",
        &[
            "call g, enter normal, enter return, call k, resume return, exit return",
            "fail g, exc, enter throw, enter return, call k, resume return, exit return",
            "call g, enter normal, enter normal, call k, resume normal, resume normal, exit return",
            "fail g, exc, enter throw, enter normal, call k, resume normal, resume throw, exit throw",
        ],
    );
}
#[test]
fn cleanup_nested_finalizer_throw_without_outer() {
    exact(
        "try { g(); } finally { try { throw v; } finally { k(); } }",
        "try: g()\nfinally:\n try: raise v\n finally: k()",
        &[
            "call g, enter normal, enter throw, call k, resume throw, exit throw",
            "fail g, exc, enter throw, enter throw, call k, resume throw, exit throw",
        ],
    );
}
#[test]
fn cleanup_python_typed_except() {
    let f = ir(
        Python,
        "def run(E):\n try: g()\n except E: h()\n finally: k()\n s()",
    );
    let got = paths_of(&f);
    eprintln!("{got:?}");
    assert_eq!(got,Set::from([
        "call g, enter normal, call k, resume normal, call s, exit return",
        "fail g, exc, test, call h, enter normal, call k, resume normal, call s, exit return",
        "fail g, exc, test, fail h, exc, enter throw, call k, resume throw, exit throw",
        "fail g, exc, test, enter throw, call k, resume throw, exit throw",
        "fail g, exc, fail test, exc, enter throw, call k, resume throw, exit throw",
        "fail g, fail exc, exc, enter throw, call k, resume throw, exit throw"].map(String::from)),"{f}");
}
#[test]
fn cleanup_iterator_close() {
    exact(
        "for (const x of xs) { g(); break; } s();",
        "for x in xs:\n g()\n break\ns()",
        &[
            "step, call s, exit return",
            "step, call g, close, call s, exit return",
        ],
    );
    exact(
        "for (const x of xs) { try { g(); break; } finally { k(); } } s();",
        "for x in xs:\n try: g(); break\n finally: k()\ns()",
        &[
            "step, call s, exit return",
            "step, call g, enter break, call k, resume break, close, call s, exit return",
            "step, fail g, exc, enter throw, call k, resume throw, close, exit throw",
        ],
    );
    exact(
        "try { for (const x of xs) { g(); return; } } finally { k(); } s();",
        "try:\n for x in xs: g(); return\nfinally: k()\ns()",
        &[
            "fail step, exc, enter throw, call k, resume throw, exit throw",
            "step, enter normal, call k, resume normal, call s, exit return",
            "step, call g, close, enter return, call k, resume return, exit return",
            "step, call g, fail close, exc, enter throw, call k, resume throw, exit throw",
            "step, fail g, close, exc, enter throw, call k, resume throw, exit throw",
            "step, fail g, fail close, exc, enter throw, call k, resume throw, exit throw",
        ],
    );
}

#[path = "shared_cleanup/family.rs"]
mod family;
#[path = "shared_cleanup/model.rs"]
mod model;

#[test]
fn cleanup_override_ends_path() {
    for (ts, py, end) in [
        ("throw v;", "raise v", "throw"),
        ("return;", "return", "return"),
    ] {
        let mut paths = vec![];
        for (head, tail) in [
            ("enter return", "resume return, exit return"),
            ("call g, enter normal", "resume normal, call s, exit return"),
            ("fail g, exc, enter throw", "resume throw, exit throw"),
        ] {
            paths.push(format!("{head}, exit {end}"));
            paths.push(format!("{head}, {tail}"));
        }
        exact(
            &format!("try {{ if (c) {{ return; }} g(); }} finally {{ if (d) {{ {ts} }} }} s();"),
            &format!("try:\n if c: return\n g()\nfinally:\n if d: {py}\ns()"),
            &paths.iter().map(String::as_str).collect::<Vec<_>>(),
        );
    }
}
#[test]
fn cleanup_return_payload_saved() {
    for g in ALL {
        let s = source(
            g,
            "try { g(); return doc; } finally { doc = other; }",
            "try: g(); return doc\nfinally: doc = other",
        );
        let f = ir(g, &s);
        let doc = f.params()[6];
        let other = f.params()[7];
        let mut seen = false;
        for p in enumerate(&f) {
            let Some(e) = p
                .events
                .iter()
                .find(|e| e.kind == PendingKind::Return && e.action == Action::Enter)
            else {
                continue;
            };
            seen = true;
            let Terminator::Return(Some(Operand::Local(mut current))) =
                *f.block(*p.blocks.last().unwrap()).unwrap().terminator()
            else {
                panic!("{f}")
            };
            assert_ne!(current, doc);
            let mut writes = vec![];
            for b in &p.blocks[..=e.step] {
                writes.extend(f.block(*b).unwrap().instrs());
            }
            for instr in writes.into_iter().rev() {
                if current == doc {
                    break;
                }
                if let Instr::Assign {
                    dst,
                    src: Operand::Local(src),
                } = instr
                    && *dst == current
                {
                    assert_eq!(f.local_name(current), Some(&LocalName::Temp));
                    current = *src;
                }
            }
            assert_eq!(current, doc, "{f}");
            let body = &f.finalizers()[0].body;
            let mut src = doc;
            for instr in body
                .iter()
                .rev()
                .flat_map(|b| f.block(*b).unwrap().instrs().iter().rev())
            {
                if let Instr::Assign {
                    dst,
                    src: Operand::Local(id),
                } = instr
                    && *dst == src
                {
                    src = *id;
                }
            }
            assert_eq!(src, other, "{f}");
        }
        assert!(seen);
    }
}
#[test]
fn cleanup_no_duplication() {
    // ir() checks every call offset and the number of source sites and clauses.
    cleanup_r3_paths();
    cleanup_r8_paths();
    cleanup_r9_paths();
    cleanup_override_ends_path();
    family::cleanup_shapes();
    cleanup_iterator_close();
    family::cleanup_iterator_continue();
    cleanup_nested_iterator_close();
}

#[test]
fn cleanup_nested_iterator_close() {
    let mut want = vec![];
    let repeat = "step, step, enter normal, call k, resume normal, ";
    for n in 0..=2 {
        let prefix = repeat.repeat(n);
        want.push(format!("{prefix}step, call s, exit return"));
        if n < 2 {
            for end in [
                "fail step, exc, enter throw, call k, resume throw, close, exit throw",
                "step, fail close, exc, enter throw, call k, resume throw, close, exit throw",
                "step, close, enter return, call k, resume return, close, exit return",
            ] {
                want.push(format!("{prefix}step, {end}"));
            }
        }
    }
    exact(
        "for (const x of xs) { try { for (const y of ys) { return; } } finally { k(); } } s();",
        "for x in xs:\n try:\n  for y in ys: return\n finally: k()\ns()",
        &want.iter().map(String::as_str).collect::<Vec<_>>(),
    );
}

#[test]
fn cleanup_original_finally_controls() {
    for g in ALL {
        let (s, fail) = if g == Python {
            (
                "def run():\n try: a()\n finally: b()",
                "fail a, exc, enter throw, call b, resume throw, exit throw",
            )
        } else {
            (
                "function run(){try{a();}catch{}finally{b();}}",
                "fail a, enter normal, call b, resume normal, exit return",
            )
        };
        assert_eq!(
            paths_of(&ir(g, s)),
            Set::from([
                "call a, enter normal, call b, resume normal, exit return".into(),
                fail.into()
            ])
        );
    }
}

#[test]
fn cleanup_unsupported_kept() {
    for g in ALL {
        let py = g == Python;
        let rows = if py {
            vec![
                ("with xs: g()", 35, "with"),
                ("for x in xs: g()\nelse: s()", 35, "for_statement"),
                ("while c: g()\nelse: s()", 35, "while_statement"),
                ("try: g()\nexcept: h()\nelse: s()\nfinally: k()", 35, "try"),
                ("try: g()\nexcept* E: h()", 35, "try"),
                ("try: yield v\nfinally: k()", 35, "try"),
                ("try: await g()\nfinally: k()", 0, "async"),
            ]
        } else {
            vec![
                ("for(const x in xs){break}", 38, "for_in_statement"),
                ("lab: while(c){break lab}", 38, "statement_identifier"),
                ("using x=g();", 38, "using"),
                ("await using x=g();", 50, "using"),
                ("try{yield v}finally{k()}", 8, "*"),
                ("try{await g()}finally{k()}", 0, "async"),
                ("try{g()}catch({e}){h()}finally{k()}", 38, "try"),
                ("try{g()}catch({e}){h()}", 38, "try"),
            ]
        };
        for (body, offset, syntax) in rows {
            let a = if body.contains("await") { "async " } else { "" };
            let s = if py {
                format!(
                    "{a}def run(c,d,f,v,xs,ys,doc,other):\n {}\n",
                    body.replace('\n', "\n ")
                )
            } else {
                format!(
                    "{a}function{} run(c,d,f,v,xs,ys,doc,other){{{body}}}",
                    if body.contains("yield") { "*" } else { "" }
                )
            };
            let u = unit(g, &s);
            if body.starts_with("try") && body.contains("await") {
                assert!(u.gaps.is_empty(), "{s} {:?}", u.gaps);
                assert_eq!(
                    u.bodies.iter().map(|b| b.owner).collect::<Vec<_>>(),
                    [None, Some(0)]
                );
                let f = &u.bodies[1].ir;
                let entry = f.block(f.entry()).unwrap();
                assert!(matches!(
                    entry.instrs(),
                    [Instr::Call { .. }, Instr::Await { .. }]
                ));
                assert!(entry.completes(0) && entry.completes(1));
                let paths = enumerate(f);
                assert_eq!(paths.len(), 3);
                for (failures, kind) in [
                    (vec![], PendingKind::Normal),
                    (vec![(0, 0)], PendingKind::Throw),
                    (vec![(0, 1)], PendingKind::Throw),
                ] {
                    let path = paths.iter().find(|p| p.failures == failures).unwrap();
                    assert_eq!(
                        path.events
                            .iter()
                            .map(|e| (e.action, e.kind))
                            .collect::<Vec<_>>(),
                        [(Action::Enter, kind), (Action::Resume, kind)]
                    );
                    assert_eq!(
                        path.blocks
                            .iter()
                            .flat_map(|&b| f.block(b).unwrap().instrs())
                            .filter(
                                |op| matches!(op,Instr::Call{site,..} if site.callee_hint()=="k")
                            )
                            .count(),
                        1
                    );
                }
                continue;
            }
            let mut want = vec![];
            if offset <= 8 {
                want.push((
                    None,
                    UnknownCause::UnsupportedConstruct,
                    0,
                    if py {
                        "function_definition"
                    } else if offset == 8 {
                        "generator_function_declaration"
                    } else {
                        "function_declaration"
                    },
                ));
            }
            want.push((Some(0), UnknownCause::UnsupportedConstruct, offset, syntax));
            let got: Vec<_> = u
                .gaps
                .iter()
                .map(|x| {
                    (
                        x.owner,
                        x.cause,
                        x.location.offset,
                        u.inventory.mapped.operations[x.operation.unwrap()]
                            .syntax
                            .as_str(),
                    )
                })
                .collect();
            assert_eq!(got, want, "{s}");
        }
    }
}

#[path = "../../veryn-verify/src/perm/finally.rs"]
mod traversal;

// This fixture is acyclic. Traverse every structural edge the verifier
// accepts, retaining each failure mark separately.
fn verifier_paths(f: &FunctionIr) -> Set {
    let mut cfg = traversal::Finally::new(f, 32);
    let mut todo = vec![(f.entry(), vec![], Path::default())];
    let mut out = Set::new();
    while let Some((id, frames, mut p)) = todo.pop() {
        assert!(!p.blocks.contains(&id));
        let step = p.blocks.len();
        p.blocks.push(id);
        let b = f.block(id).unwrap();
        let term = b.terminator();
        match term {
            Terminator::EnterFinally {
                finalizer,
                kind,
                resume,
                ..
            } => p.events.push(paths::Event {
                step,
                action: Action::Enter,
                finalizer: *finalizer,
                kind: *kind,
                resume: *resume,
            }),
            Terminator::ExitFinally { .. } => {
                let &(finalizer, resume) = frames.last().unwrap();
                p.events.push(paths::Event {
                    step,
                    action: Action::Resume,
                    finalizer,
                    kind: cfg.kind(resume).unwrap(),
                    resume,
                });
            }
            Terminator::Return(_) | Terminator::Throw(_) => {
                out.insert(tokens(f, &p).join(", "));
            }
            _ => {}
        }
        for to in term.successors() {
            let Some(next) = cfg.edge(&frames, term, to).unwrap() else {
                continue;
            };
            if matches!(term,Terminator::Region{unwind,..} if *unwind==to) {
                for index in 0..b.instrs().len() {
                    if b.completes(index) {
                        let mut failed = p.clone();
                        failed.failures.push((step, index as u32));
                        todo.push((to, next.clone(), failed));
                    }
                }
            } else {
                todo.push((to, next, p.clone()));
            }
        }
    }
    out
}

fn paired(g: Grammar, bound: bool, explicit_only: bool) {
    let catch = if bound {
        "catch (e) { caught(e); }"
    } else {
        "catch { caught(); }"
    };
    let ts = if explicit_only {
        "try { try { throw v; } finally {} } catch (e) { caught(e); } after();".into()
    } else {
        format!(
            "try {{ try {{ if (c) throw v; }} finally {{ cleanup(); }} normal(); }} {catch} after();"
        )
    };
    let py = if explicit_only {
        "try:\n try: raise v\n finally: pass\nexcept: caught()\nafter()"
    } else {
        "try:\n try:\n  if c: raise v\n finally: cleanup()\n normal()\nexcept: caught()\nafter()"
    };
    let s = source(g, &ts, py);
    let u = unit(g, &s);
    let body = u
        .bodies
        .iter()
        .find(|b| b.owner == Some(0))
        .unwrap_or_else(|| panic!("{s} {:?}", u.gaps));
    let f = &body.ir;
    let at = |name: &str| {
        body.locations
            .iter()
            .find_map(|(point, loc)| match point {
                Point::Instr(r)
                    if loc.location.offset == s.find(name).unwrap()
                        && matches!(
                            f.block(r.block)?.instrs()[r.index as usize],
                            Instr::Call { .. }
                        ) =>
                {
                    Some(r.block)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{name} {s} {f}"))
    };
    let caught = at("caught(");
    assert_ne!(caught, at("after("));
    if !explicit_only {
        assert_ne!(caught, at("normal("));
    }
    let (start, resume) = f
        .block_ids()
        .find_map(|id| match f.block(id)?.terminator() {
            Terminator::EnterFinally {
                kind: PendingKind::Throw,
                resume,
                ..
            } => Some((id, *resume)),
            _ => None,
        })
        .unwrap();
    assert!(
        f.blocks()
            .iter()
            .all(|b| matches!(b.terminator(), Terminator::ExitFinally { .. })
                || !b.terminator().successors().contains(&resume))
    );
    let block = f.block(resume).unwrap();
    let [
        Instr::Assign {
            dst,
            src: Operand::Local(saved),
        },
    ] = block.instrs()
    else {
        panic!("{f}")
    };
    assert_eq!(
        f.local_name(*dst),
        Some(&LocalName::Source("#exception".into()))
    );
    let mut src = *saved;
    for op in f.block(start).unwrap().instrs().iter().rev() {
        if let Instr::Assign {
            dst,
            src: Operand::Local(id),
        } = op
            && *dst == src
        {
            assert_eq!(f.local_name(src), Some(&LocalName::Temp));
            src = *id;
        }
    }
    assert_eq!(src, f.params()[3], "copy must use snapshot of v: {f}");
    let Terminator::Goto(landing) = block.terminator() else {
        panic!("{f}")
    };
    assert_eq!(
        f.block(*landing).unwrap().terminator(),
        &Terminator::Goto(caught),
        "copy must reach caught through dispatch: {f}"
    );
    if bound {
        let binding = f
            .block(caught)
            .unwrap()
            .instrs()
            .iter()
            .find_map(|op| match op {
                Instr::Assign {
                    dst,
                    src: Operand::Local(id),
                } if f.local_name(*dst) == Some(&LocalName::Source("e".into())) => Some(*id),
                _ => None,
            })
            .unwrap();
        if explicit_only {
            assert_eq!(binding, *dst);
        } else {
            assert_ne!(binding, *dst);
            assert!(
                matches!(f.block(*landing).unwrap().instrs(),[Instr::Unsupported{dst:Some(id),reason:UnsupportedReason::ExceptionHandling,operands}] if *id==binding&&operands.is_empty()),
                "{f}"
            );
        }
    }
    let exc = if bound { "exc, " } else { "" };
    let expected = if explicit_only {
        Set::from(["enter throw, resume throw, call caught, call after, exit return".to_string()])
    } else {
        Set::from([
            format!(
                "enter throw, call cleanup, resume throw, {exc}call caught, call after, exit return"
            ),
            format!("enter throw, fail cleanup, {exc}call caught, call after, exit return"),
            format!("enter normal, fail cleanup, {exc}call caught, call after, exit return"),
            format!(
                "enter normal, call cleanup, resume normal, fail normal, {exc}call caught, call after, exit return"
            ),
            "enter normal, call cleanup, resume normal, call normal, call after, exit return"
                .into(),
        ])
    };
    let actual = paths_of(f);
    let verifier = verifier_paths(f);
    eprintln!(
        "{g:?} bound={bound} explicit_only={explicit_only} enumerator={actual:?} verifier={verifier:?}"
    );
    assert_eq!(actual, expected, "{f}");
    assert_eq!(verifier, expected);
}
#[test]
fn cleanup_throw_to_catch() {
    for g in ALL {
        paired(g, false, false);
        paired(g, g != Python, true);
        if g != Python {
            paired(g, true, false);
        }
    }
}
#[test]
fn cleanup_bound_catch_mixed_paths_payload_opaque() {
    for g in [Typescript, Tsx] {
        paired(g, true, false);
    }
}

#[test]
fn cleanup_continue_update() {
    for g in [Typescript, Tsx] {
        // The increment is reached only if the continue survives cleanup.
        for (body, reached) in [("break;", false), ("return;", false), ("x = 1;", true)] {
            let s = format!(
                "function run(c){{let x;for(init();c;show(x)){{try{{continue;}}finally{{{body}}}}}done();}}"
            );
            let u = unit(g, &s);
            assert!(u.gaps.is_empty(), "{s} {:?}", u.gaps);
            assert_eq!(
                u.sites.iter().map(Option::is_some).collect::<Vec<_>>(),
                [true, reached, true],
                "{s}"
            );
            let f = &u.bodies.iter().find(|b| b.owner == Some(0)).unwrap().ir;
            assert_eq!(
                paths_of(f).iter().any(|p| p.contains("call show")),
                reached,
                "{f}"
            );
        }
        let s = "function run(c,d){let x;for(init();c;show(x)){try{continue;}finally{if(d)x=1;}}}";
        assert!(!unit(g, s).gaps.is_empty());
    }
}
