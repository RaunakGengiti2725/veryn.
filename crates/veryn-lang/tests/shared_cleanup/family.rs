use super::{
    model::{
        Program,
        Stmt::{self, *},
        interpret, render,
    },
    *,
};
fn call(n: &str) -> Stmt {
    Call(n.into())
}
fn iff(c: &'static str, s: Stmt) -> Stmt {
    If(c, vec![s], vec![])
}
fn clean(p: Program, k: Stmt) -> Stmt {
    Try(p, None, Some(vec![k]))
}
fn shapes() -> Vec<Program> {
    let g = call("g");
    let s = call("s");
    let k = call("cleanup");
    let w = call("work");
    let r = iff("c", Exit("return"));
    let inner = clean(vec![r.clone(), g.clone()], call("c1"));
    vec![
        vec![clean(vec![g.clone()], k.clone()), s.clone()],
        vec![clean(vec![w.clone()], g.clone()), s.clone()],
        vec![clean(vec![r.clone(), g.clone()], k.clone()), s.clone()],
        vec![clean(vec![iff("c", g.clone())], k.clone()), s.clone()],
        vec![clean(vec![r, g.clone()], s.clone())],
        vec![g.clone(), clean(vec![w.clone()], s.clone())],
        vec![clean(vec![Exit("throw v")], k.clone()), s.clone()],
        vec![clean(vec![iff("c", Exit("throw v"))], k.clone()), s.clone()],
        vec![
            Loop(false, vec![clean(vec![Exit("throw v")], Exit("break"))]),
            s.clone(),
        ],
        vec![
            Loop(
                false,
                vec![
                    clean(
                        vec![
                            iff("d", Exit("break")),
                            iff("f", Exit("continue")),
                            g.clone(),
                        ],
                        k.clone(),
                    ),
                    call("s1"),
                ],
            ),
            call("s2"),
        ],
        vec![
            Loop(
                false,
                vec![clean(vec![w.clone(), g.clone()], Exit("break"))],
            ),
            s.clone(),
        ],
        vec![clean(vec![inner.clone()], call("c2")), s.clone()],
        vec![clean(vec![inner], s.clone())],
        vec![
            Try(
                vec![w.clone()],
                Some(vec![Exit("throw v")]),
                Some(vec![k.clone()]),
            ),
            g.clone(),
            s.clone(),
        ],
        vec![
            Try(
                vec![w, g.clone()],
                Some(vec![call("handle")]),
                Some(vec![k]),
            ),
            s.clone(),
        ],
        vec![
            clean(
                vec![call("w1"), call("w2"), g.clone(), call("w3")],
                call("k"),
            ),
            s.clone(),
        ],
        vec![
            Loop(true, vec![clean(vec![g, Exit("break")], call("k"))]),
            s,
        ],
    ]
}

fn compare(body: &Program, t6: bool) {
    for bound in [false, true] {
        let want = interpret(body, bound);
        for g in ALL {
            if bound && g == Python {
                continue;
            }
            let s = source(g, &render(body, false, bound), &render(body, true, false));
            let f = checked_ir(g, &s, t6, Some(&want));
            let got = paths_of(&f);
            eprintln!("{s} {got:?}");
            assert_eq!(got, want, "{s}\n{f}");
        }
    }
}
#[test]
pub(super) fn cleanup_shapes() {
    for (i, p) in shapes().into_iter().enumerate() {
        compare(&p, i == 6);
    }
    super::cleanup_return_payload_saved();
}
#[test]
pub(super) fn cleanup_iterator_continue() {
    let p = vec![
        Loop(true, vec![iff("c", Exit("continue")), call("g")]),
        call("s"),
    ];
    assert!(
        interpret(&p, false)
            .iter()
            .all(|path| !path.contains("close"))
    );
    compare(&p, false);
}

struct Generator(u64);
impl Generator {
    fn pick(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 32) as usize % n
    }
    fn program(&mut self, i: usize) -> Program {
        let mut name = 0;
        let mut fresh = || {
            name += 1;
            call(&format!("op{name}"))
        };
        let exit = |n: usize| Exit(["return", "return v", "throw v", "break", "continue"][n]);
        let jump = exit(self.pick(5));
        let alt = exit(self.pick(3));
        let arm = If(
            "d",
            vec![jump],
            if self.pick(2) == 0 {
                vec![]
            } else {
                vec![fresh()]
            },
        );
        let cleanup = if self.pick(2) == 0 {
            fresh()
        } else {
            iff("f", alt.clone())
        };
        let iter = self.pick(2) == 0;
        let cond = ["c", "d", "f"][self.pick(3)];
        match i % 8 {
            0 => vec![
                Loop(iter, vec![clean(vec![arm, fresh()], cleanup)]),
                fresh(),
            ],
            1 => vec![
                clean(vec![Loop(true, vec![arm, fresh()])], cleanup),
                fresh(),
            ],
            2 => vec![
                clean(vec![clean(vec![iff(cond, alt), fresh()], fresh())], cleanup),
                fresh(),
            ],
            3 => vec![
                clean(vec![fresh()], clean(vec![iff("d", alt), fresh()], cleanup)),
                fresh(),
            ],
            4 => vec![
                Loop(
                    true,
                    vec![Try(vec![fresh()], Some(vec![arm]), Some(vec![cleanup]))],
                ),
                fresh(),
            ],
            5 => vec![
                Try(
                    vec![Loop(iter, vec![clean(vec![arm], fresh())])],
                    Some(vec![fresh()]),
                    None,
                ),
                fresh(),
            ],
            6 => vec![
                clean(vec![fresh(), alt], Loop(iter, vec![arm, fresh()])),
                fresh(),
            ],
            _ => vec![
                Loop(iter, vec![clean(vec![iff(cond, alt), fresh()], arm)]),
                fresh(),
            ],
        }
    }
}
#[test]
fn cleanup_family() {
    let mut rng = Generator(0x38a1cbd5);
    let mut seen = Set::new();
    let mut counts = [0; 5];
    let (mut skipped, mut total, mut gaps, mut mismatches) = (0, 0, 0, 0);
    let mut first = None;
    for attempt in 0..5000 {
        if seen.len() >= 360 {
            break;
        }
        let body = rng.program(attempt);
        let ts = render(&body, false, false);
        if !seen.insert(ts.clone()) {
            continue;
        }
        let py = render(&body, true, false);
        let want = interpret(&body, false);
        if want.len() > 4096 {
            skipped += 1;
            continue;
        }
        total += want.len();
        let n = ts.matches("finally").count();
        for (count, feature) in counts.iter_mut().zip([
            n > 0,
            n > 1,
            n > 0 && (ts.contains("while") || ts.contains("for (")),
            want.iter().any(|s| s.contains("close")),
            want.iter()
                .any(|s| s.matches("enter ").count() > s.matches("resume ").count()),
        ]) {
            *count += usize::from(feature);
        }
        let mut mismatch = false;
        for g in ALL {
            let s = source(g, &ts, &py);
            let u = unit(g, &s);
            if !u.gaps.is_empty() {
                gaps += 1;
                eprintln!("gap {s} {:?}", u.gaps);
                mismatch = true;
                continue;
            }
            let f = &u.bodies.iter().find(|b| b.owner == Some(0)).unwrap().ir;
            let got = paths_of(f);
            if got != want {
                mismatch = true;
                if first.as_ref().is_none_or(|(len, _)| s.len() < *len) {
                    first = Some((
                        s.len(),
                        format!("{g:?} {s}\nexpected {want:?}\ngot {got:?}\n{f}"),
                    ));
                }
            }
        }
        mismatches += usize::from(mismatch);
    }
    let compared = seen.len() - skipped;
    let [finalizers, nested, loops, closes, overrides] = counts;
    eprintln!(
        "generated={} compared={compared} skipped={skipped} total_paths={total} finalizers={finalizers} nested={nested} loops_with_finalizers={loops} closes={closes} overrides={overrides} gapped_by_nested_finalizer={gaps} mismatches={mismatches}",
        seen.len()
    );
    assert!(compared >= 300 && counts.into_iter().all(|n| n >= 30));
    assert_eq!((gaps, mismatches), (0, 0), "{first:?}");
}
