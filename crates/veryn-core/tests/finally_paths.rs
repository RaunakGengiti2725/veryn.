//! Opaque control-flow fixtures. No source execution or semantic call model.
#[path = "support/finally_paths.rs"]
mod paths;
use PendingKind::*;
use Terminator::{Branch, EnterFinally, ExitFinally, Goto};
use paths::{Action, Path, enumerate};
use std::collections::BTreeSet;
use veryn_core::{
    id::{RepoPath, SemanticKey, SiteKey, SiteKind},
    ir::*,
};

fn builder() -> FunctionBuilder {
    FunctionBuilder::new(key())
}
fn key() -> SemanticKey {
    SemanticKey::new(RepoPath::new("example").unwrap(), "f", 0).unwrap()
}
fn call(b: &mut FunctionBuilder, at: BlockId, name: &str, n: u32) {
    let dst = b.temp();
    b.push(
        at,
        Instr::Call {
            dst,
            callee: Callee::Dynamic(Operand::This),
            site: SiteKey::new(key(), SiteKind::Call, name, n),
            args: vec![],
        },
    );
}
fn branch(b: &mut FunctionBuilder, at: BlockId, yes: BlockId, no: BlockId) {
    b.terminate(
        at,
        Branch {
            cond: Operand::This,
            then_: yes,
            else_: no,
        },
    );
}
fn route(
    b: &mut FunctionBuilder,
    mut at: BlockId,
    chain: &[FinalizerId],
    kind: PendingKind,
    to: BlockId,
) {
    for &f in chain {
        let resume = b.block();
        b.enter_finally(at, f, kind, resume);
        at = resume;
    }
    b.terminate(
        at,
        match kind {
            Return => Terminator::Return(None),
            Throw => Terminator::Throw(Operand::This),
            _ => Goto(to),
        },
    );
}
fn checked(ir: &FunctionIr) -> Vec<Path> {
    let paths = enumerate(ir);
    assert!(!paths.is_empty());
    for path in &paths {
        let mut stack = vec![];
        for (step, edge) in path.blocks.windows(2).enumerate() {
            let term = ir.block(edge[0]).unwrap().terminator();
            assert!(term.successors().contains(&edge[1]));
            let mut events = path.events.iter().filter(|e| e.step == step);
            match term {
                EnterFinally {
                    finalizer,
                    kind,
                    resume,
                    ..
                } => {
                    let e = events.next().unwrap();
                    assert_eq!(
                        (e.action, e.finalizer, e.kind, e.resume),
                        (Action::Enter, *finalizer, *kind, *resume)
                    );
                    stack.push((*finalizer, *kind, *resume));
                }
                ExitFinally { finalizer, .. } => {
                    let e = events.next().unwrap();
                    assert_eq!(e.action, Action::Resume);
                    assert_eq!(stack.pop(), Some((*finalizer, e.kind, edge[1])));
                    assert_eq!((e.finalizer, e.resume), (*finalizer, edge[1]));
                }
                _ => {
                    while let Some(&(f, _, _)) = stack.last() {
                        if ir.finalizers()[f.index()].body.contains(&edge[1]) {
                            break;
                        }
                        stack.pop();
                    }
                }
            }
            assert!(events.next().is_none());
        }
        assert!(
            ir.block(*path.blocks.last().unwrap())
                .unwrap()
                .terminator()
                .successors()
                .is_empty()
        );
    }
    paths
}

// Upper case enters, lower case resumes. Table index identifies the body.
fn sequences(ir: &FunctionIr, expected: &[&str]) -> Vec<Path> {
    let paths = checked(ir);
    let actual: BTreeSet<String> = paths
        .iter()
        .map(|p| {
            p.events
                .iter()
                .map(|e| {
                    let c = match e.kind {
                        Normal => 'N',
                        PendingKind::Return => 'R',
                        PendingKind::Throw => 'T',
                        Break => 'B',
                        Continue => 'C',
                    };
                    format!(
                        "{}{}",
                        if e.action == Action::Enter {
                            c
                        } else {
                            c.to_ascii_lowercase()
                        },
                        e.finalizer.index()
                    )
                })
                .collect()
        })
        .collect();
    assert_eq!(actual, expected.iter().map(|s| s.to_string()).collect());
    paths
}

#[derive(Clone, Copy)]
enum Override {
    None,
    Returns,
    Breaks,
    Throws,
    Conditional,
}

fn family(mask: u8, depth: usize, mode: Override) -> FunctionIr {
    let mut b = builder();
    let mut at = b.entry();
    let end = b.block();
    b.terminate(end, Terminator::Return(None));
    let chain: Vec<_> = (0..depth)
        .map(|_| {
            let body = b.block();
            let exit = b.block();
            let f = b.finalizer(body, [body, exit]);
            call(&mut b, body, "cleanup", body.index() as u32);
            match mode {
                Override::None => {
                    b.terminate(body, Goto(exit));
                }
                Override::Returns => {
                    b.terminate(body, Terminator::Return(None));
                }
                Override::Throws => {
                    b.terminate(body, Terminator::Throw(Operand::This));
                }
                Override::Breaks => {
                    b.terminate(body, Goto(end));
                }
                Override::Conditional => {
                    let abrupt = b.block();
                    b.terminate(abrupt, Terminator::Return(None));
                    branch(&mut b, body, abrupt, exit);
                }
            }
            b.exit_finally(exit, f);
            f
        })
        .collect();
    let mut kinds = [
        Normal,
        PendingKind::Return,
        PendingKind::Throw,
        Break,
        Continue,
    ]
    .into_iter()
    .enumerate()
    .filter(|(i, _)| mask & (1 << i) != 0)
    .peekable();
    while let Some((_, kind)) = kinds.next() {
        let site = if kinds.peek().is_some() {
            let yes = b.block();
            let next = b.block();
            branch(&mut b, at, yes, next);
            at = next;
            yes
        } else {
            at
        };
        let target = b.block();
        b.terminate(target, Goto(end));
        route(&mut b, site, &chain, kind, target);
    }
    b.finish().unwrap()
}

#[test]
fn finally_paths_family() {
    let mut count = 0;
    let mut total = 0;
    for mask in 1u8..32 {
        for depth in 1..=2 {
            for mode in [
                Override::None,
                Override::Returns,
                Override::Breaks,
                Override::Throws,
                Override::Conditional,
            ] {
                let ir = family(mask, depth, mode);
                let paths = checked(&ir);
                let conditional = matches!(mode, Override::Conditional);
                assert_eq!(
                    paths.len(),
                    mask.count_ones() as usize * if conditional { depth + 1 } else { 1 }
                );
                for p in &paths {
                    match mode {
                        Override::None => assert_eq!(p.events.len(), depth * 2),
                        Override::Conditional => {
                            assert!([1, 3, depth * 2].contains(&p.events.len()))
                        }
                        _ => assert_eq!(p.events.len(), 1),
                    }
                }
                count += 1;
                total += paths.len();
            }
        }
    }
    // A cleanup nested inside another cleanup has two live frames at once.
    let mut b = builder();
    let root = b.entry();
    let outer = b.block();
    let inner = b.block();
    let after = b.block();
    let leave = b.block();
    let out = b.block();
    let f = b.finalizer(outer, [outer, after, leave]);
    let g = b.finalizer(inner, [inner]);
    b.enter_finally(root, f, PendingKind::Return, out)
        .enter_finally(outer, g, Normal, after)
        .exit_finally(inner, g)
        .terminate(after, Goto(leave))
        .exit_finally(leave, f)
        .terminate(out, Terminator::Return(None));
    let nested = sequences(&b.finish().unwrap(), &["R0N1n1r0"]);
    use std::io::Write;
    writeln!(
        std::io::stdout().lock(),
        "family: {count} graphs, {total} paths; nested body: 1 graph, {} paths",
        nested.len()
    )
    .unwrap();
    assert_eq!((count, total), (310, 1040));
}

#[test]
fn finally_paths_nested_return_and_labeled_break() {
    let ir = family(2 | 8, 2, Override::None);
    sequences(&ir, &["R0r0R1r1", "B0b0B1b1"]);
}

#[test]
fn finally_paths_conditional_override() {
    let ir = family(3, 1, Override::Conditional);
    let paths = sequences(&ir, &["N0n0", "N0", "R0r0", "R0"]);
    for p in paths {
        if p.events.len() == 1 {
            assert!(matches!(
                ir.block(*p.blocks.last().unwrap()).unwrap().terminator(),
                Terminator::Return(None)
            ))
        }
    }
}

/// Try and cleanup calls, optional early return, one shared s() site,
/// and the same control flow forwarded through two cleanup bodies.
#[test]
fn finally_paths_call_placement() {
    for shape in [
        "try", "cleanup", "early", "optional", "inside", "before", "nested", "outer", "replace",
    ] {
        let mut b = builder();
        let start = b.entry();
        let end = b.block();
        let normal = b.block();
        let body = b.block();
        let exit = b.block();
        let f = b.finalizer(body, [body, exit]);
        let mut chain = vec![f];
        if matches!(shape, "nested" | "outer") {
            let outer = b.block();
            let g = b.finalizer(outer, [outer]);
            call(
                &mut b,
                outer,
                if shape == "outer" { "s" } else { "cleanup" },
                1,
            );
            b.exit_finally(outer, g);
            chain.push(g);
        }
        if shape == "before" {
            call(&mut b, start, "g", 0);
        }
        if !matches!(shape, "inside" | "before" | "outer") {
            call(&mut b, end, "s", 0);
        }
        b.terminate(end, Terminator::Return(None));
        let expected: &[&str] = match shape {
            "try" => {
                call(&mut b, start, "g", 0);
                b.terminate(start, Goto(normal));
                &["N0n0"]
            }
            "cleanup" | "before" => {
                let failed = b.block();
                call(&mut b, start, "work", 0);
                b.terminate(
                    start,
                    Terminator::Completion {
                        normal,
                        unwind: failed,
                    },
                );
                route(&mut b, failed, &chain, Throw, end);
                &["N0n0", "T0t0"]
            }
            "optional" => {
                let yes = b.block();
                branch(&mut b, start, yes, normal);
                call(&mut b, yes, "g", 0);
                b.terminate(yes, Goto(normal));
                &["N0n0"]
            }
            _ => {
                let early = b.block();
                branch(&mut b, start, early, normal);
                route(&mut b, early, &chain, Return, end);
                call(&mut b, normal, "g", 0);
                match shape {
                    "nested" | "outer" => &["R0r0R1r1", "N0n0N1n1"],
                    "replace" => &["R0", "N0", "R0r0", "N0n0"],
                    _ => &["R0r0", "N0n0"],
                }
            }
        };
        route(&mut b, normal, &chain, Normal, end);
        if shape == "replace" {
            let abrupt = b.block();
            branch(&mut b, body, abrupt, exit);
            b.terminate(abrupt, Terminator::Throw(Operand::This));
        } else {
            call(
                &mut b,
                body,
                match shape {
                    "cleanup" => "g",
                    "inside" | "before" => "s",
                    _ => "cleanup",
                },
                0,
            );
            b.terminate(body, Goto(exit));
        }
        b.exit_finally(exit, f);
        let ir = b.finish().unwrap();
        let paths = sequences(&ir, expected);
        assert_eq!(
            ir.blocks()
                .iter()
                .flat_map(Block::instrs)
                .filter(|i| matches!(i,Instr::Call{site,..} if site.callee_hint()=="s"))
                .count(),
            1
        );
        for p in paths {
            if shape == "replace" && p.events.len() == 1 {
                assert!(matches!(
                    ir.block(*p.blocks.last().unwrap()).unwrap().terminator(),
                    Terminator::Throw(_)
                ))
            }
            if p.events[0].kind == Return {
                assert!(!p.blocks.contains(&end))
            }
        }
    }
}

#[test]
fn finally_paths_throw_and_override() {
    for replace in [false, true] {
        let mut b = builder();
        let start = b.entry();
        let body = b.block();
        let end = b.block();
        let f = b.finalizer(body, [body]);
        call(&mut b, end, "s", 0);
        b.terminate(end, Terminator::Return(None));
        if replace {
            let normal = b.block();
            let failed = b.block();
            call(&mut b, start, "work", 0);
            b.terminate(
                start,
                Terminator::Completion {
                    normal,
                    unwind: failed,
                },
            );
            call(&mut b, normal, "g", 0);
            route(&mut b, normal, &[f], Normal, end);
            route(&mut b, failed, &[f], Throw, end);
            b.terminate(body, Goto(end));
        } else {
            route(&mut b, start, &[f], Throw, end);
            call(&mut b, body, "cleanup", 0);
            b.exit_finally(body, f);
        }
        let ir = b.finish().unwrap();
        for p in sequences(&ir, if replace { &["N0", "T0"] } else { &["T0t0"] }) {
            assert_eq!(p.blocks.last() == Some(&end), replace);
        }
    }
}

#[test]
fn finally_paths_catch_and_region() {
    for shape in ["throw", "other", "region"] {
        let mut b = builder();
        let start = b.entry();
        let body = b.block();
        let normal = b.block();
        let failed = b.block();
        let end = b.block();
        let f = b.finalizer(body, [body]);
        call(&mut b, start, "work", 0);
        if shape == "region" {
            call(&mut b, start, "work", 1);
            call(&mut b, start, "g", 0);
            call(&mut b, start, "work", 2);
            b.terminate(
                start,
                Terminator::Region {
                    marks: vec![0, 1, 3],
                    normal,
                    unwind: failed,
                },
            );
        } else {
            b.terminate(
                start,
                Terminator::Completion {
                    normal,
                    unwind: failed,
                },
            );
        }
        if shape == "other" {
            call(&mut b, failed, "other", 0);
        }
        route(&mut b, normal, &[f], Normal, end);
        route(
            &mut b,
            failed,
            &[f],
            if shape == "other" { Normal } else { Throw },
            end,
        );
        call(&mut b, body, "cleanup", 0);
        b.exit_finally(body, f);
        if shape == "throw" {
            call(&mut b, end, "g", 0);
        }
        call(&mut b, end, "s", 0);
        b.terminate(end, Terminator::Return(None));
        let ir = b.finish().unwrap();
        let paths = sequences(
            &ir,
            if shape == "other" {
                &["N0n0"]
            } else {
                &["N0n0", "T0t0"]
            },
        );
        if shape == "region" {
            assert_eq!(paths.len(), 4);
            assert_eq!(
                paths
                    .iter()
                    .flat_map(|p| p.failures.iter().copied())
                    .collect::<BTreeSet<_>>(),
                BTreeSet::from([(0, 0), (0, 1), (0, 3)])
            );
        } else {
            assert_eq!(paths.len(), 2);
        }
    }
}

#[test]
fn finally_paths_payload() {
    for field in [false, true] {
        let mut b = builder();
        let doc = b.param("doc");
        let other = b.param("other");
        let saved = b.temp();
        let start = b.entry();
        let body = b.block();
        let resume = b.block();
        let f = b.finalizer(body, [body]);
        call(&mut b, start, "g", 0);
        b.push(
            start,
            Instr::Assign {
                dst: saved,
                src: Operand::Local(doc),
            },
        );
        b.enter_finally(start, f, Return, resume);
        if field {
            b.push(
                body,
                Instr::FieldWrite {
                    obj: Operand::Local(saved),
                    field: Field::new("value"),
                    val: Operand::Local(other),
                },
            );
            let dst = b.temp();
            b.push(
                body,
                Instr::Call {
                    dst,
                    callee: Callee::Dynamic(Operand::This),
                    args: vec![Operand::Local(doc)],
                    site: SiteKey::new(key(), SiteKind::Call, "s", 0),
                },
            );
        } else {
            b.push(
                body,
                Instr::Assign {
                    dst: doc,
                    src: Operand::Local(other),
                },
            );
        }
        b.exit_finally(body, f);
        b.terminate(resume, Terminator::Return(Some(Operand::Local(saved))));
        let ir = b.finish().unwrap();
        let paths = sequences(&ir, &["R0r0"]);
        assert_eq!(paths[0].blocks, [start, body, resume]);
        assert_eq!(
            ir.block(resume).unwrap().terminator(),
            &Terminator::Return(Some(Operand::Local(saved)))
        );
    }
}

#[test]
fn finally_paths_loop_and_iterator() {
    for iterator in [false, true] {
        let mut b = builder();
        let head = b.entry();
        let inside = b.block();
        let end = b.block();
        let body = b.block();
        let f = b.finalizer(body, [body]);
        branch(&mut b, head, inside, end);
        call(&mut b, body, if iterator { "close" } else { "cleanup" }, 0);
        b.exit_finally(body, f);
        call(&mut b, end, "s", 1);
        b.terminate(end, Terminator::Return(None));
        if iterator {
            let stop = b.block();
            branch(&mut b, inside, stop, head);
            route(&mut b, stop, &[f], Break, end);
            sequences(&b.finish().unwrap(), &["", "B0b0"]);
        } else {
            let stop = b.block();
            let again = b.block();
            let test = b.block();
            let normal = b.block();
            let after = b.block();
            branch(&mut b, inside, stop, test);
            branch(&mut b, test, again, normal);
            route(&mut b, stop, &[f], Break, end);
            route(&mut b, again, &[f], Continue, head);
            call(&mut b, normal, "g", 0);
            route(&mut b, normal, &[f], Normal, after);
            call(&mut b, after, "s", 0);
            b.terminate(after, Goto(head));
            sequences(
                &b.finish().unwrap(),
                &[
                    "", "B0b0", "C0c0", "N0n0", "C0c0B0b0", "C0c0C0c0", "C0c0N0n0", "N0n0B0b0",
                    "N0n0C0c0", "N0n0N0n0",
                ],
            );
        }
    }
}

#[test]
fn finally_paths_failure_overrides_only_its_arm() {
    let mut b = builder();
    let start = b.entry();
    let body = b.block();
    let exit = b.block();
    let fail = b.block();
    let resume = b.block();
    let f = b.finalizer(body, [body, exit]);
    b.enter_finally(start, f, Return, resume);
    call(&mut b, body, "cleanup", 0);
    b.terminate(
        body,
        Terminator::Completion {
            normal: exit,
            unwind: fail,
        },
    );
    b.exit_finally(exit, f)
        .terminate(fail, Terminator::Throw(Operand::This))
        .terminate(resume, Terminator::Return(None));
    let ir = b.finish().unwrap();
    for path in sequences(&ir, &["R0", "R0r0"]) {
        if path.failures.is_empty() {
            assert_eq!(path.blocks, [start, body, exit, resume]);
        } else {
            assert_eq!(path.blocks, [start, body, fail]);
        }
    }
}

#[test]
fn finally_paths_labeled_loop_exit() {
    let mut b = builder();
    let outer = b.entry();
    let inner = b.block();
    let test = b.block();
    let leave = b.block();
    let done = b.block();
    let first = b.block();
    let second = b.block();
    let f = b.finalizer(first, [first]);
    let g = b.finalizer(second, [second]);
    branch(&mut b, outer, inner, done);
    branch(&mut b, inner, test, done);
    branch(&mut b, test, leave, inner);
    route(&mut b, leave, &[f, g], Break, done);
    for (i, body, id) in [(0, first, f), (1, second, g)] {
        call(&mut b, body, "cleanup", i);
        b.exit_finally(body, id);
    }
    call(&mut b, done, "s", 0);
    b.terminate(done, Terminator::Return(None));
    let ir = b.finish().unwrap();
    let paths = sequences(&ir, &["", "B0b0B1b1"]);
    assert!(paths.iter().all(|p| p.blocks.last() == Some(&done)));
}
