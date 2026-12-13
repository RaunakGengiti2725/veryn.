//! Evaluate structured statements directly. A failure has no value until
//! a bound catch or finalizer materializes it. Explicit throws already do.
use std::collections::BTreeSet;
#[derive(Clone)]
pub enum Stmt {
    Call(String),
    If(&'static str, Program, Program),
    Loop(bool, Program),
    Try(Program, Option<Program>, Option<Program>),
    Exit(&'static str),
}
pub type Program = Vec<Stmt>;
use Stmt::*;

pub fn render(body: &Program, py: bool, bound: bool) -> String {
    let mut lines = vec![];
    let suite = |head: &str, p: &Program| {
        let inner = render(p, py, bound);
        if py {
            format!("{head}:\n    {}", inner.replace('\n', "\n    "))
        } else {
            format!("{head} {{ {inner} }}")
        }
    };
    for s in body {
        match s {
            Call(n) => lines.push(format!("{n}(){}", if py { "" } else { ";" })),
            Exit(e) => lines.push(if py {
                e.replace("throw", "raise")
            } else {
                format!("{e};")
            }),
            If(c, y, n) => {
                lines.push(suite(
                    &if py {
                        format!("if {c}")
                    } else {
                        format!("if ({c})")
                    },
                    y,
                ));
                if !n.is_empty() {
                    lines.push(suite("else", n));
                }
            }
            Loop(iter, p) => lines.push(suite(
                match (*iter, py) {
                    (true, true) => "for x in xs",
                    (true, false) => "for (const x of xs)",
                    (false, true) => "while c",
                    (false, false) => "while (c)",
                },
                p,
            )),
            Try(p, h, k) => {
                lines.push(suite("try", p));
                if let Some(h) = h {
                    lines.push(suite(
                        if py {
                            "except"
                        } else if bound {
                            "catch (err)"
                        } else {
                            "catch"
                        },
                        h,
                    ));
                }
                if let Some(k) = k {
                    lines.push(suite("finally", k));
                }
            }
        }
    }
    if lines.is_empty() && py {
        "pass".into()
    } else {
        lines.join(if py { "\n" } else { " " })
    }
}

#[derive(Clone, Default)]
struct Trace {
    events: Vec<String>,
    exit: &'static str,
}
impl Trace {
    fn push(mut self, event: impl Into<String>) -> Self {
        self.events.push(event.into());
        self
    }
    fn end(mut self, e: &'static str) -> Self {
        self.exit = e;
        self
    }
    fn fail(&self, n: &str) -> Self {
        self.clone().push(format!("fail {n}")).end("failure")
    }
    fn thrown(&self) -> bool {
        matches!(self.exit, "failure" | "throw")
    }
}

fn eval(body: &Program, input: Trace, protected: bool, bound: bool) -> Vec<Trace> {
    let mut paths = vec![input];
    for s in body {
        let mut next = vec![];
        for p in paths {
            if !p.exit.is_empty() {
                next.push(p);
                continue;
            }
            match s {
                Call(n) => {
                    if protected {
                        next.push(p.fail(n));
                    }
                    next.push(p.push(format!("call {n}")));
                }
                Exit(e) => next.push(p.end(e.split_whitespace().next().unwrap())),
                If(_, y, n) => {
                    next.extend(eval(y, p.clone(), protected, bound));
                    next.extend(eval(n, p, protected, bound));
                }
                Loop(iter, suite) => {
                    let mut heads = vec![p];
                    for visit in 1..=3 {
                        let mut back = vec![];
                        for mut h in heads {
                            if *iter {
                                if protected {
                                    next.push(h.fail("step"));
                                    // The third visit cannot reuse the successful Region edge.
                                    if visit == 3 {
                                        continue;
                                    }
                                }
                                h = h.push("step");
                            }
                            next.push(h.clone());
                            if visit == 3 {
                                continue;
                            }
                            for mut q in eval(suite, h, protected, bound) {
                                if matches!(q.exit, "" | "continue") {
                                    back.push(q.end(""));
                                    continue;
                                }
                                if *iter {
                                    if protected {
                                        next.push(q.fail("close"));
                                    }
                                    q = q.push("close");
                                }
                                next.push(if q.exit == "break" { q.end("") } else { q });
                            }
                        }
                        heads = back;
                    }
                }
                Try(body, handler, cleanup) => {
                    let mut pending = vec![];
                    let outer = protected || cleanup.is_some();
                    let tried = eval(body, p, outer || handler.is_some(), bound);
                    let implicit = tried.iter().any(|q| q.exit == "failure");
                    for mut q in tried {
                        if let Some(h) = handler
                            && q.thrown()
                        {
                            if bound && implicit {
                                if outer {
                                    pending.push(q.fail("exc"));
                                }
                                q = q.push("exc");
                            }
                            pending.extend(eval(h, q.end(""), outer, bound));
                        } else {
                            pending.push(q);
                        }
                    }
                    for mut q in pending {
                        let Some(k) = cleanup else {
                            next.push(q);
                            continue;
                        };
                        if q.exit == "failure" {
                            if protected {
                                next.push(q.fail("exc"));
                            }
                            q = q.push("exc").end("throw");
                        }
                        let exit = q.exit;
                        let kind = if exit.is_empty() { "normal" } else { exit };
                        for r in eval(k, q.push(format!("enter {kind}")).end(""), protected, bound)
                        {
                            next.push(if r.exit.is_empty() {
                                r.push(format!("resume {kind}")).end(exit)
                            } else {
                                r
                            });
                        }
                    }
                }
            }
        }
        paths = next;
    }
    paths
}
pub fn interpret(body: &Program, bound: bool) -> BTreeSet<String> {
    eval(body, Trace::default(), false, bound)
        .into_iter()
        .map(|p| {
            let exit = if p.thrown() {
                "exit throw"
            } else {
                "exit return"
            };
            p.push(exit).events.join(", ")
        })
        .collect()
}
