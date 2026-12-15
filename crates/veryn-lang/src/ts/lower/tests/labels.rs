use super::*;

#[test]
fn labeled_initializer_capture() {
    for (body, stable) in [
        (
            "L:{if(c)break L;var run=()=>x;}const g=()=>run();g()",
            false,
        ),
        ("L:{if(c)break L;var run=()=>x;const g=()=>run();g()}", true),
        (
            "L:{if(c)break L;var run=()=>x;} {const run=()=>y;const g=()=>run();g()}",
            true,
        ),
        (
            "L:{if(c)break L;var run=()=>x;function g(){run()}g()}",
            false,
        ),
        (
            "L:{inner:{if(c)break L;var run=()=>x;}}const g=()=>run();g()",
            false,
        ),
        (
            "L:{const g=()=>run();g();if(c)break L;let run=()=>x;}",
            false,
        ),
        (
            "L:M:{if(c)break M;var run=()=>x;}const g=()=>run();g()",
            false,
        ),
        (
            "L:for(;x;){if(c)continue L;var run=()=>x;}const g=()=>run();g()",
            false,
        ),
        (
            "L:for(const v of x){var run=()=>x;}const g=()=>run();g()",
            false,
        ),
        (
            "L:{switch(c){default:break L}var run=()=>x;}const g=()=>run();g()",
            false,
        ),
        (
            "L:M:{if(c)break L;const run=()=>x;const g=()=>run();g()}",
            true,
        ),
    ] {
        let src = format!("function f(x,y,c){{{body}}}");
        let out = lower(&src);
        assert_eq!(out, lower(&src));
        let call = out
            .symbols
            .calls
            .iter()
            .find(|c| c.site.callee_hint() == "run")
            .unwrap();
        assert!(matches!(call.resolved, Some(Callee::Local(_))), "{body}");
        let f = out
            .module
            .functions()
            .iter()
            .find(|f| f.key() == call.site.function())
            .unwrap();
        let loc = out.locations[f.key()].sites[&call.site];
        assert_eq!(&src[loc.start as usize..loc.end as usize], "run()");
        assert_eq!(instructions(f).any(|i|matches!(i,Instr::Call{site,callee,..} if site==&call.site && Some(callee)==call.resolved.as_ref())),stable,"{body}");
        if !stable {
            assert!(matches!(
                f.block(f.entry()).unwrap().terminator(),
                Terminator::Unknown(_)
            ));
        }
    }
}

#[test]
fn original_label_sites() {
    for (src, count) in [
        (
            "import {save} from 'db';function f(x){label: {} save(x)}",
            1,
        ),
        (
            "import {save} from 'db'; function f(x,y,c){outer:while(c){break outer;}save(x)}",
            4,
        ),
    ] {
        let out = lower(src);
        assert_eq!(out, lower(src));
        let f = &out.module.functions()[0];
        assert_eq!(f.coverage(), FunctionCoverage::Complete);
        assert_eq!(f.blocks().len(), count);
        all_reachable(f);
        let [call] = out.symbols.calls.as_slice() else {
            panic!()
        };
        assert_eq!(call.site.function(), f.key());
        let loc = out.locations[f.key()].sites[&call.site];
        assert_eq!(&src[loc.start as usize..loc.end as usize], "save(x)");
        let end = at(f, "save");
        assert!(
            matches!(f.block(end).unwrap().instrs(),[Instr::Call{site,args,..}] if site==&call.site && args==&[Operand::Local(f.params()[0])])
        );
        assert!(edges(f, end).is_empty());
        if count == 1 {
            assert_eq!(f.entry(), end);
        } else {
            let [header] = edges(f, f.entry())[..] else {
                panic!()
            };
            let [body, exit] = edges(f, header)[..] else {
                panic!()
            };
            assert_eq!(exit, end);
            assert_eq!(edges(f, body), [end]);
        }
    }
}

#[test]
fn chains_resume_at_update_or_test_and_plain_jumps_ignore_blocks() {
    let out = sample(
        "A:B:for(;test();step()){L:{switch(x){case 1:switch(y){default:p();continue A}case 2:q();continue B;case 3:r();break;default:s();break A}t();break}dead()}L:{u();break L}save(x)",
    );
    let f = &out.module.functions()[0];
    all_reachable(f);
    let block = |n| at(f, n);
    for (from, to) in [
        ("p", "step"),
        ("q", "step"),
        ("r", "t"),
        ("s", "u"),
        ("t", "u"),
        ("u", "save"),
        ("step", "test"),
    ] {
        assert_eq!(edges(f, block(from)), [block(to)], "{from}");
    }
    assert_eq!(edges(f, block("test"))[1], block("u"));
    assert_eq!(out.locations[f.key()].sites.len(), 10);
    assert!(
        !instructions(f).any(|i| matches!(i,Instr::Call{site,..} if site.callee_hint()=="dead"))
    );
    let out = sample("A:do{L:{if(c){p();continue}q();continue A}}while(test());save(x)");
    let f = &out.module.functions()[0];
    for n in ["p", "q"] {
        assert_eq!(edges(f, at(f, n)), [at(f, "test")]);
    }
    assert_eq!(edges(f, at(f, "test"))[1], at(f, "save"));
    let out = sample("S:switch(x){default:while(c){p();break S}q()}save(x)");
    let f = &out.module.functions()[0];
    for n in ["p", "q"] {
        assert_eq!(edges(f, at(f, n)), [at(f, "save")]);
    }
}

#[test]
fn only_real_exits_reach_successors() {
    for (body, count, live) in [
        ("L:{for(;;){break L}}", 3, true),
        ("L:{for(;;){}break L}", 2, false),
        ("L:for(;;){continue L}", 3, false),
        ("L:{return;break L}", 1, false),
        ("L:{if(c)break L;return}", 4, true),
    ] {
        let out = sample(&format!("{body}save(x)"));
        let f = &out.module.functions()[0];
        all_reachable(f);
        assert_eq!(f.blocks().len(), count, "{body}");
        assert_eq!(out.locations[f.key()].sites.len(), 1);
        assert_eq!(
            instructions(f).any(|i| matches!(i,Instr::Call{site,..} if site.callee_hint()=="save")),
            live,
            "{body}"
        );
    }
}

#[test]
fn close_saved_iterators_innermost_first_only_on_exited_frames() {
    let out = sample(
        "O:for(x of x){K:{for(const k in c){for(y of y){x=c;y=c;if(c){a();continue O}if(c){b();break O}if(c){d();break K}if(c)return e();throw h()}}}tail()}save(x)",
    );
    let f = &out.module.functions()[0];
    all_reachable(f);
    let saved = |param| {
        let slots: Vec<_> = instructions(f)
            .filter_map(|i| match i {
                Instr::Assign {
                    dst,
                    src: Operand::Local(x),
                } if *x == param => Some(*dst),
                _ => None,
            })
            .collect();
        assert_eq!(slots.len(), 1);
        assert_ne!(slots[0], param);
        slots[0]
    };
    let outer = saved(f.params()[0]);
    let inner = saved(f.params()[1]);
    assert_ne!(outer, inner);
    for (name, expected) in [
        ("a", vec![inner]),
        ("b", vec![inner, outer]),
        ("d", vec![inner]),
        ("e", vec![inner, outer]),
        ("h", vec![inner, outer]),
        ("tail", vec![]),
    ] {
        let b = f.block(at(f, name)).unwrap();
        let [Instr::Call { .. }, cleanup @ ..] = b.instrs() else {
            panic!("{name}")
        };
        let actual: Vec<_> = cleanup
            .iter()
            .map(|i| {
                let Instr::Unsupported {
                    dst: None,
                    reason: Reason::ControlFlow,
                    operands,
                } = i
                else {
                    panic!()
                };
                let [Operand::Local(slot)] = operands.as_slice() else {
                    panic!()
                };
                *slot
            })
            .collect();
        assert_eq!(actual, expected, "{name}");
    }
    let [resume] = edges(f, at(f, "a"))[..] else {
        panic!()
    };
    assert!(f.block(resume).unwrap().instrs().is_empty());
    assert_eq!(edges(f, resume), edges(f, f.entry()));
    assert_eq!(edges(f, at(f, "tail")), [resume]);
    assert_eq!(edges(f, at(f, "b")), [at(f, "save")]);
    assert_eq!(edges(f, at(f, "d")), [at(f, "tail")]);
    assert!(matches!(
        f.block(at(f, "e")).unwrap().terminator(),
        Terminator::Return(_)
    ));
    assert!(matches!(
        f.block(at(f, "h")).unwrap().terminator(),
        Terminator::Throw(_)
    ));
}

#[test]
fn nonlocal_edges_preserve_var_and_capture_checks() {
    for name in ["run", "other"] {
        for body in [
            "L:{if(c){var NAME=y;break L}}run()",
            "L:while(c){run();for(;;){var NAME=y;continue L}}",
            "L:for(;;){if(c){var NAME=y;break L}break}run()",
        ] {
            let out = sample(&format!("var run=()=>{{}};{}", body.replace("NAME", name)));
            let f = &out.module.functions()[0];
            let block = f.block(at(f, "run")).unwrap();
            assert!(
                block
                    .instrs()
                    .iter()
                    .any(|i| matches!(i,Instr::Call{callee,..} if match callee {
                        Callee::Local(_)=>name=="other",Callee::Dynamic(_)=>name=="run",_=>false
                    })),
                "{name} {body}"
            );
        }
    }
    for (jump, slot, stop) in [
        ("continue", "x", true),
        ("break", "x", false),
        ("continue", "y", false),
    ] {
        let out = sample(&format!(
            "L:while(c){{for(;;){{x=y;const g=()=>{slot};{jump} L}}}}save(x)"
        ));
        let f = &out.module.functions()[0];
        assert!(!out.locations[f.key()].captures.is_empty());
        assert_eq!(
            f.blocks()
                .iter()
                .any(|b| b.terminator() == &Terminator::Unknown(Reason::Expression)),
            stop
        );
        assert_eq!(
            instructions(f).any(|i| matches!(i,Instr::Call{site,..} if site.callee_hint()=="save")),
            !stop
        );
    }
}

#[test]
fn invalid_jumps_cannot_escape_to_an_unrelated_target() {
    let path = RepoPath::new("src/labels.ts").unwrap();
    for body in [
        "L:{while(x){continue L}}",
        "L:{break}",
        "break missing",
        "L:while(x){function g(){break L}}",
        "L:L:while(x){break L}",
    ] {
        let src = format!("function f(x){{{body};save(x)}}");
        if let Ok(out) = file(&path, src.as_bytes(), |_| SiteKind::Call) {
            assert!(
                out.module.functions().iter().any(|f| f
                    .blocks()
                    .iter()
                    .any(|b| matches!(b.terminator(), Terminator::Unknown(_)))),
                "{body}"
            );
        }
    }
}

#[test]
fn captured_origins_match_the_initialized_function() {
    for (start, end) in [
        ("L:{if(x)break L;", "}"),
        ("L:K:{if(x)break L;", "}"),
        ("switch(x){case 0:", "}"),
        ("L:while(x){", "break L}"),
        ("L:for(;x;){B:{if(x)break B;", "}break L}"),
    ] {
        // The reverse declaration order is rejected before lowering.
        let rejected = format!(
            "function f(x,y){{{start}var run=()=>0;const g=()=>run();g();{end}function run(){{}}}}"
        );
        assert_eq!(
            file(
                &RepoPath::new("src/workspace.ts").unwrap(),
                rejected.as_bytes(),
                |_| SiteKind::Call
            )
            .unwrap_err(),
            UnknownCause::ParseError,
            "{rejected}"
        );
        // Ok gives the emitted ordinal. Err gives the indexed ordinal
        // that must be rejected by the nested owner.
        for (before, inside, after, expected) in [
            ("var run=()=>0;", "var run=y;", "", Err(0)),
            ("var run=()=>0;", "var other=y;", "", Ok(0)),
            ("function run(){}", "var run=y;", "", Err(0)),
            ("function run(){}", "var other=y;", "", Ok(0)),
            ("var run=()=>0;", "var run;", "", Ok(0)),
            ("function run(){}", "var run;", "", Ok(0)),
            ("", "var run=()=>0;", "var run=()=>1;", Err(1)),
            ("", "var other=y;", "var run=()=>1;", Err(0)),
            ("", "var run=()=>0;", "var run=y;", Err(0)),
            ("", "var run=()=>0;", "var other=()=>1;", Ok(0)),
            ("var run=y;", "var run=()=>1;", "", Ok(0)),
            ("var run=()=>0;", "const run=()=>1;", "", Ok(1)),
            ("var run=()=>0;", "var run=()=>1;", "", Ok(1)),
            ("var run=()=>0;", "var other=y;", "var run=y;", Err(0)),
        ] {
            let src = format!(
                "function f(x,y){{{before}{start}{inside}const g=()=>run();g();{end}{after}}}"
            );
            let out = lower(&src);
            assert_eq!(out, lower(&src));
            let mut calls = out
                .symbols
                .calls
                .iter()
                .filter(|c| c.site.callee_hint() == "run");
            let call = calls.next().unwrap();
            assert!(calls.next().is_none());
            let owner = call.site.function();
            assert_eq!(owner.qualified_symbol(), "f::g");
            assert_eq!(owner.disambiguator(), 0);
            assert_eq!(call.site.ordinal(), 0);
            let loc = out.locations[owner].sites[&call.site];
            assert_eq!(&src[loc.start as usize..loc.end as usize], "run()");
            let f = out
                .module
                .functions()
                .iter()
                .find(|f| f.key() == owner)
                .unwrap();
            let actual: Vec<_> = instructions(f)
                .filter_map(|i| match i {
                    Instr::Call { site, callee, .. } if site == &call.site => Some(callee),
                    _ => None,
                })
                .collect();
            let ordinal = match expected {
                Ok(n) | Err(n) => n,
            };
            let target = out
                .module
                .functions()
                .iter()
                .map(|f| f.key())
                .find(|k| k.qualified_symbol() == "f::run" && k.disambiguator() == ordinal)
                .unwrap();
            let local = Callee::Local(target.clone());
            assert_eq!(call.resolved.as_ref(), Some(&local), "{src}");
            if expected.is_ok() {
                assert_eq!(actual, [&local], "{src}");
            } else {
                assert!(actual.is_empty(), "{src} {actual:?}");
                assert!(
                    matches!(
                        f.block(f.entry()).unwrap().terminator(),
                        Terminator::Unknown(_)
                    ),
                    "{src}"
                );
            }
        }
    }
}

#[test]
fn label_entry_requires_initialization_before_closure_creation() {
    for (open, close) in [
        ("L:{", "break L}"),
        ("L:for(;;){", "break L}"),
        ("L:switch(x){default:", "break L}"),
    ] {
        for (args, decl, ordinal, stable) in [
            ("x", "function run(){}if(x){var run=()=>0;}", 1, false),
            ("x", "function run(){}var run=()=>0;", 1, true),
            ("x", "function run(){}if(x)var other=()=>0;", 0, true),
            ("x", "function run(){}var run;", 0, true),
            ("x", "function run(){}while(x)var run=()=>0;", 1, false),
            ("x,run", "if(x)var run=()=>0;", 0, false),
            ("x,run", "var run=()=>0;", 0, true),
            ("x", "if(x){}else var run=()=>0;", 0, false),
            ("x", "while(x){var run=()=>0;break}", 0, false),
            ("x", "for(;x;)var run=()=>0;", 0, false),
            ("x", "for(var y of x){var run=()=>0;break}", 0, false),
            ("x", "for(var y in x)var run=()=>0;", 0, false),
            ("x", "for(var run=()=>0;x;){break}", 0, true),
            ("x", "if(x)for(var run=()=>0;x;){break}", 0, false),
            ("x", "if(x){var other=()=>0;}var run=()=>0;", 0, true),
        ] {
            for (creation, name) in [
                ("const g=()=>run();", "f::g"),
                ("const g=()=>{const h=()=>run();h()};", "f::g::h"),
            ] {
                let src = format!("function f({args}){{{decl}{open}{creation}g();{close}}}");
                check_capture_entry(&src, name, ordinal, stable, true);
            }
        }
    }
    for (body, stable) in [
        ("if(x){var run=()=>0;L:{const g=()=>run();g()}}", true),
        (
            "while(x){var run=()=>0;L:{const g=()=>run();g()}break}",
            true,
        ),
        (
            "L:for(var run=()=>0;x;){const g=()=>run();g();break L}",
            true,
        ),
        ("L:{g()}var run=()=>0;function g(){run()}", false),
        (
            "if(x)for(var run=()=>0;x;){L:{const g=()=>run();g()}break}",
            true,
        ),
        ("function run(){}function g(){L:{run()}}g()", true),
    ] {
        check_capture_entry(&format!("function f(x){{{body}}}"), "f::g", 0, stable, true);
    }
    // Hoisting g captures the slot before its first write. The outer
    // function stops on that write, but the nested body is still indexed.
    check_capture_entry(
        "function f(x){var run=()=>0;function g(){L:{run()}}g()}",
        "f::g",
        0,
        false,
        false,
    );
}

fn check_capture_entry(src: &str, name: &str, ordinal: u32, stable: bool, live: bool) {
    let out = lower(src);
    assert_eq!(out, lower(src));
    let find = |symbol: &str, n| {
        out.module
            .functions()
            .iter()
            .find(|f| f.key().qualified_symbol() == symbol && f.key().disambiguator() == n)
            .unwrap_or_else(|| panic!("{src} {symbol} {n}"))
    };
    let owner = find(name, 0);
    let target = Callee::Local(find("f::run", ordinal).key().clone());
    let call = out
        .symbols
        .calls
        .iter()
        .find(|c| c.site.callee_hint() == "run")
        .unwrap();
    assert_eq!(call.site.function(), owner.key(), "{src}");
    assert_eq!(call.site.ordinal(), 0);
    assert_eq!(call.resolved.as_ref(), Some(&target), "{src}");
    let loc = out.locations[owner.key()].sites[&call.site];
    assert_eq!(&src[loc.start as usize..loc.end as usize], "run()");
    let outer = find("f", 0);
    assert_eq!(
        instructions(outer).any(|i| matches!(i,Instr::Call{site,..} if site.callee_hint()=="g")),
        live,
        "{src}"
    );
    if !live {
        assert_eq!(
            outer.block(outer.entry()).unwrap().terminator(),
            &Terminator::Unknown(Reason::Expression)
        );
    }
    let actual: Vec<_> = instructions(owner)
        .filter_map(|i| match i {
            Instr::Call { site, callee, .. } if site == &call.site => Some(callee),
            _ => None,
        })
        .collect();
    if stable {
        assert_eq!(actual, [&target], "{src}");
    } else {
        assert!(actual.is_empty(), "{src} {actual:?}");
        assert!(
            matches!(
                owner.block(owner.entry()).unwrap().terminator(),
                Terminator::Unknown(_)
            ),
            "{src}"
        );
    }
}

#[test]
fn label_patterns_distinguish_writes_from_reads_and_shadows() {
    for start in ["var run=()=>0;", "function run(){}"] {
        let check = |body: &str, stable: bool, assignment: bool, expected_unknown: bool| {
            let src = format!("function f(x,o){{{start}{body}}}");
            let out = lower(&src);
            assert_eq!(out, lower(&src));
            let find = |name| {
                out.module
                    .functions()
                    .iter()
                    .find(|f| f.key().qualified_symbol() == name && f.key().disambiguator() == 0)
                    .unwrap()
            };
            let outer = find("f");
            assert_eq!(
                outer
                    .blocks()
                    .iter()
                    .any(|b| matches!(b.terminator(), Terminator::Unknown(_))),
                expected_unknown,
                "{src}"
            );
            let owner = find("f::g");
            let target = Callee::Local(find("f::run").key().clone());
            let call = out
                .symbols
                .calls
                .iter()
                .find(|c| c.site.callee_hint() == "run")
                .unwrap();
            assert_eq!(call.site.function(), owner.key());
            assert_eq!(call.site.ordinal(), 0);
            let loc = out.locations[owner.key()].sites[&call.site];
            assert_eq!(&src[loc.start as usize..loc.end as usize], "run()");
            if !assignment || stable {
                assert_eq!(call.resolved.as_ref(), Some(&target), "{src}");
            }
            let actual: Vec<_> = instructions(owner)
                .filter_map(|i| match i {
                    Instr::Call { site, callee, .. } if site == &call.site => Some(callee),
                    _ => None,
                })
                .collect();
            if stable {
                assert_eq!(actual, [&target], "{src}");
            } else {
                assert!(actual.is_empty(), "{src} {actual:?}");
                assert!(
                    matches!(
                        owner.block(owner.entry()).unwrap().terminator(),
                        Terminator::Unknown(_)
                    ),
                    "{src}"
                );
            }
        };
        let capture = "const g=()=>run();g();";
        for pattern in [
            "{run}",
            "[run]",
            "{p:run}",
            "{a:[,{b:run}]}",
            "{run=()=>1}",
            "{...run}",
            "[...run]",
        ] {
            for stable in [false, true] {
                let pat = pattern.replace("run", if stable { "other" } else { "run" });
                for body in [
                    format!("L:{{var {pat}=o;{capture}}}"),
                    format!("L:for(var {pat} of o){{{capture}break L}}"),
                    format!("if(x){{var {pat}=o;}}L:{{{capture}}}"),
                    format!("for(var {pat} in o){{}}L:{{{capture}}}"),
                    format!("for(var {pat}=o;x;)break;L:{{{capture}}}"),
                ] {
                    check(&body, stable, false, true);
                }
            }
        }
        for stmt in [
            "var {run:a}=o;",
            "var {a=run}=o;",
            "var [a]=run;",
            "let {run}=o;",
            "let {run=0}=o;",
            "const [run]=o;",
            "for(const {run} of o)break;",
            "for(let [run] in o)break;",
        ] {
            check(
                &format!("if(x){{{stmt}}}L:{{{capture}}}"),
                true,
                false,
                // Plain object and array patterns lower without a stop.
                !matches!(stmt, "let {run}=o;" | "const [run]=o;"),
            );
        }
        for stmt in [
            "if(x)({p:run}=o);",
            "if(x)[run]=o;",
            "for({p:run} of o){}",
            "for([run] in o){}",
        ] {
            check(&format!("{stmt}L:{{{capture}}}"), false, true, true);
            check(
                &format!("{}L:{{{capture}}}", stmt.replace("run", "other")),
                true,
                true,
                true,
            );
        }
    }
}

#[test]
fn label_patterns_export_preserves_creation_order() {
    for prefix in ["", "export "] {
        for stable in [true, false] {
            let init = format!("{prefix}const run=()=>0;");
            let g = "export const g=()=>{L:{run()}};";
            let src = if stable {
                format!("{init}{g}")
            } else {
                format!("{g}{init}")
            };
            let out = lower(&src);
            assert_eq!(out, lower(&src));
            let owner = out
                .module
                .functions()
                .iter()
                .find(|f| f.key().qualified_symbol() == "g")
                .unwrap();
            let target = out
                .module
                .functions()
                .iter()
                .find(|f| f.key().qualified_symbol() == "run")
                .unwrap();
            assert_eq!(target.key().disambiguator(), 0);
            let call = &out.symbols.calls[0];
            assert_eq!(call.site.function(), owner.key());
            assert_eq!(call.resolved, Some(Callee::Local(target.key().clone())));
            let actual = instructions(owner).find_map(|i| match i {
                Instr::Call { site, callee, .. } if site == &call.site => Some(callee),
                _ => None,
            });
            assert_eq!(
                actual,
                stable.then_some(call.resolved.as_ref().unwrap()),
                "{src}"
            );
        }
    }
}
