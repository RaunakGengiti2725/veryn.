//! Explicit normal and exceptional edges in inert, hand-built IR.
use super::*;
use veryn_verify::vn::ValueKey;

fn split(f: &mut Body) -> (BlockId, BlockId) {
    let normal = f.b.block();
    let unwind = f.b.block();
    f.end(Terminator::Completion { normal, unwind });
    (normal, unwind)
}

fn take(f: &mut Body, success: bool) {
    let (normal, unwind) = split(f);
    let (next, other) = if success {
        (normal, unwind)
    } else {
        (unwind, normal)
    };
    f.b.terminate(other, Terminator::Throw(Operand::This));
    f.at = next;
}

fn copy(f: &mut Body, src: LocalId) -> LocalId {
    let dst = f.b.temp();
    assign(f, dst, src);
    dst
}

fn check(f: &FunctionIr, text: &str) -> Evaluation {
    checked(f, text, &descriptor(f))
}

/// As [`check`], for a statement that binds the key column of the row. A check of the key
/// itself supports a proof only there, because the policy says what the value is.
fn check_key(f: &FunctionIr, text: &str) -> Evaluation {
    checked(f, text, &key_sink(f))
}

fn key_sink(f: &FunctionIr) -> Sink {
    let mut sink = descriptor(f);
    sink.resource = Resource::SqlKey {
        alternate: false,
        index: 0,
        table: "workspaces".into(),
        column: "id".into(),
        placeholder: 1,
    };
    sink
}

#[track_caller]
fn missing(result: &Evaluation, expected: &[(u32, u32, &str)]) {
    assert!(body(result).fact_origins.is_empty());
    let steps = candidate(result);
    assert_eq!(
        steps
            .iter()
            .map(|s| (s.at.line().get(), s.at.column().get(), s.note.as_str()))
            .collect::<Vec<_>>(),
        expected
    );
}

#[track_caller]
fn granted(result: &Evaluation, line: u32, ordinal: u32) {
    proof(result);
    assert_eq!(
        body(result)
            .fact_origins
            .iter()
            .map(|o| (o.at.clone(), o.site.callee_hint(), o.site.ordinal()))
            .collect::<Vec<_>>(),
        [(location(line, 5), "admin", ordinal)]
    );
}

/// Both passes find a proof from exactly these guards, given by line and ordinal, and only
/// the last question takes the answer away. See [`withheld`].
#[track_caller]
fn withheld_from(f: &FunctionIr, text: &str, result: &Evaluation, guards: &[(u32, u32)]) {
    withheld(result, UnknownCause::MayMutation);
    let a = run(f, text);
    let (at, args) = sink(f);
    let resource = value_at(&a.values, at, &args[0]).unwrap();
    let fact = allowed(a.values.param(0).unwrap(), resource);
    let origins = &a.before(at).unwrap().facts[&fact];
    let mut sites = BTreeSet::new();
    for origin in origins.keys() {
        match origin {
            OriginKey::Guard(site) => {
                sites.insert(site);
            }
            OriginKey::Join(all) => sites.extend(all),
            other => panic!("{other:?}"),
        }
    }
    let places = coordinates(f);
    let mut found = BTreeSet::new();
    for block in f.block_ids() {
        for (index, instr) in f.block(block).unwrap().instrs().iter().enumerate() {
            if let Instr::Call { site, .. } = instr
                && sites.contains(site)
            {
                let line = places[&point(block, index as u32)].line().get();
                found.insert((line, site.ordinal()));
            }
        }
    }
    assert_eq!(found, guards.iter().copied().collect());
}

fn budget(max: usize) -> Budget {
    Budget {
        max_transfers_per_fn: max,
    }
}

fn must_cost(f: &FunctionIr, text: &str, cost: usize) -> Analysis {
    let p = policy::parse(text).unwrap();
    assert_eq!(
        analyze(f, &p, budget(cost - 1)).unwrap_err(),
        UnknownCause::BudgetExceeded
    );
    analyze(f, &p, budget(cost)).unwrap()
}

#[test]
fn shared_handler_retains_all_sources_in_rpo_and_charges_each_once() {
    for n in [8, 9, 64] {
        let (mut linear, u, w) = basic();
        for _ in 0..n {
            linear.guard("admin", &[u, w]);
        }
        let straight = linear.finish();
        assert_eq!(straight.blocks().len(), 1);
        must_cost(&straight, ADMIN, n + 1);
        for reverse in [false, true] {
            let (mut f, u, w) = basic();
            let handler = f.b.block();
            let mut next: Vec<_> = (0..n).map(|_| f.b.block()).collect();
            if reverse {
                next.reverse();
            }
            let mut sources = Vec::new();
            for normal in next {
                sources.push(f.at);
                f.guard("admin", &[u, w]);
                f.end(Terminator::Completion {
                    normal,
                    unwind: handler,
                });
                f.at = normal;
            }
            f.b.terminate(handler, Terminator::Return(None));
            let normal = f.at;
            let f = f.finish();
            let cost = 2 * n + 2;
            let a = must_cost(&f, ADMIN, cost);
            let cfg = a.values.cfg();
            let edges: usize = f
                .blocks()
                .iter()
                .map(|b| b.terminator().successors().len())
                .sum();
            assert_eq!(cfg.rpo().len(), n + 2);
            assert_eq!(edges, 2 * n);
            assert_eq!(cfg.preds(handler), sources);
            assert_eq!(a.values.rounds(), 2);
            assert!(at_end(&a, normal).facts.contains_key(&requirement(&a)));
            assert!(at_end(&a, handler).facts.is_empty());
            eprintln!(
                "calls={n} reverse={reverse} blocks={} edges={edges} preds={} rounds={} MUST={cost}",
                cfg.rpo().len(),
                cfg.preds(handler).len(),
                a.values.rounds()
            );
        }
    }
}

#[test]
fn one_charge_per_operation_and_separate_join_states() {
    let f = program(|f, u, w| {
        f.guard("admin", &[u, w]);
        let (normal, unwind) = split(f);
        let join = f.b.block();
        for b in [normal, unwind] {
            f.b.terminate(b, Terminator::Goto(join));
        }
        f.at = join;
        for _ in 0..3 {
            copy(f, w);
        }
    });
    let a = must_cost(&f, ADMIN, 9);
    assert!(at_end(&a, f.entry()).facts.is_empty());
    for (cost, cap) in [(8, 2), (9, 2), (10, 1), (10, 2)] {
        let r = evaluate(
            &f,
            ADMIN,
            &descriptor(&f),
            Limits {
                transfers: budget(cost),
                max_dm_states: cap,
                max_finally_contexts: veryn_verify::budget::DEFAULT_MAX_FINALLY_CONTEXTS,
            },
        );
        if cost == 10 && cap == 2 {
            missing(
                &r,
                &[
                    (100, 5, "completion unwind"),
                    (163, 5, "no derivation for ws#0"),
                ],
            );
            let dm = r.dm.unwrap();
            assert_eq!((dm.sink_states, dm.max_states), (2, 2));
        } else {
            unknown(&r, UnknownCause::BudgetExceeded);
            assert!(r.dm.is_none());
        }
    }
}

#[test]
fn parallel_truth_edges_share_one_predecessor_but_both_transfer() {
    let f = program(|f, u, w| {
        let ok = f.guard("admin", &[u, w]);
        take(f, true);
        let join = f.b.block();
        f.branch(ok, join, join);
        f.at = join;
    });
    let rules = ADMIN.replace("throws", "returns_bool");
    let a = run(&f, &rules);
    let at = descriptor(&f).at;
    assert_eq!(a.values.cfg().preds(at.block).len(), 1);
    let result = check(&f, &rules);
    assert_eq!(result.dm.as_ref().unwrap().sink_states, 2);
    missing(
        &result,
        &[
            (100, 5, "completion normal"),
            (139, 3, "branch false"),
            (160, 5, "no derivation for ws#0"),
        ],
    );
}

fn point(block: BlockId, index: u32) -> Point {
    Point::Instr(InstrRef { block, index })
}

fn assert_split(a: &Analysis, f: &FunctionIr, block: BlockId, dst: LocalId) {
    let vn = &a.values;
    let b = f.block(block).unwrap();
    let Terminator::Completion { normal, unwind } = *b.terminator() else {
        unreachable!()
    };
    let at = InstrRef {
        block,
        index: b.instrs().len() as u32 - 1,
    };
    let def = vn.instr(at).unwrap().def.unwrap();
    let undef = vn.lookup(&ValueKey::Undef(dst)).unwrap();
    assert_ne!(def, undef);
    assert_eq!(vn.block(block).unwrap().exit[dst.index()], undef);
    assert_eq!(vn.block(normal).unwrap().entry[dst.index()], def);
    assert_eq!(vn.block(unwind).unwrap().entry[dst.index()], undef);
    assert!(!vn.is_escaped_at_exit(block, def));
    assert!(!vn.is_escaped_at_exit(unwind, def));
}

#[test]
fn an_ordinary_post_call_branch_would_leak_a_throwing_guard() {
    for mode in ["ordinary", "swallow", "rethrow", "before"] {
        let (mut f, u, w) = loaded();
        let dst = f.guard("admin", &[u, w]);
        let normal = f.b.block();
        let unwind = f.b.block();
        let join = f.b.block();
        if mode == "ordinary" {
            f.branch(dst, normal, unwind);
        } else {
            f.end(Terminator::Completion { normal, unwind });
        }
        f.b.terminate(
            unwind,
            if mode == "rethrow" {
                Terminator::Throw(Operand::This)
            } else {
                Terminator::Goto(join)
            },
        );
        f.b.terminate(normal, Terminator::Goto(join));
        f.at = join;
        save_call(&mut f, w);
        let f = f.finish();
        let text = if mode == "before" {
            ADMIN.replace("throws", "async_throws")
        } else {
            ADMIN.to_owned()
        };
        let a = run(&f, &text);
        let result = check(&f, &text);
        if mode != "ordinary" {
            assert_split(&a, &f, f.entry(), dst);
            assert!(at_end(&a, f.entry()).facts.is_empty());
            assert!(at_end(&a, unwind).facts.is_empty());
            assert_eq!(
                at_end(&a, normal).facts.contains_key(&row_requirement(&a)),
                mode != "before"
            );
        }
        match mode {
            "before" => missing(
                &result,
                &[
                    (100, 5, "completion normal"),
                    (160, 5, "no derivation for ws#0"),
                ],
            ),
            "swallow" => missing(
                &result,
                &[
                    (100, 5, "completion unwind"),
                    (160, 5, "no derivation for ws#0"),
                ],
            ),
            _ => granted(&result, 100, 0),
        }
    }
}

#[test]
fn distinct_throwing_predecessors_meet_without_erasing_prior_proof() {
    for earlier in [false, true] {
        let (mut f, u, w) = loaded();
        if earlier {
            f.guard("admin", &[u, w]);
        }
        let handler = f.b.block();
        let next = f.b.block();
        let done = f.b.block();
        f.guard("admin", &[u, w]);
        f.end(Terminator::Completion {
            normal: next,
            unwind: handler,
        });
        f.at = next;
        observe(&mut f, "read", &[w]);
        f.end(Terminator::Completion {
            normal: done,
            unwind: handler,
        });
        f.b.terminate(done, Terminator::Return(None));
        f.at = handler;
        save_call(&mut f, w);
        let f = f.finish();
        let policy = format!("{ADMIN}{CALLS}");
        let a = run(&f, &policy);
        assert_eq!(a.values.cfg().preds(handler), [f.entry(), next]);
        assert!(at_end(&a, next).facts.contains_key(&row_requirement(&a)));
        let r = check(&f, &policy);
        if earlier {
            // The price: a call stands between, on one of the two ways.
            withheld_from(&f, &policy, &r, &[(100, 0), (101, 1)]);
        } else {
            assert_eq!(r.dm.as_ref().unwrap().sink_states, 2);
            missing(
                &r,
                &[
                    (100, 5, "completion unwind"),
                    (120, 5, "no derivation for ws#0"),
                ],
            );
        }
    }
}

#[test]
fn escapes_clobbers_and_possible_mutation_reach_both_edges() {
    for mode in ["read", "change", "opaque", "method"] {
        for success in [false, true] {
            let (mut f, u, w) = basic();
            f.guard("admin", &[u, w]);
            let callee = if mode == "method" {
                Callee::Opaque {
                    reason: OpaqueReason::MethodOnValue,
                    name: mode.into(),
                    receiver: Some(Local(w)),
                }
            } else {
                import("./auth", mode, &[])
            };
            let dst = f.call(
                callee,
                SiteKind::Call,
                mode,
                if mode == "method" {
                    std::slice::from_ref(&u)
                } else {
                    std::slice::from_ref(&w)
                },
            );
            take(&mut f, success);
            let landing = f.at;
            let sink_block = f.b.block();
            f.end(Terminator::Goto(sink_block));
            f.at = sink_block;
            save_call(&mut f, w);
            let f = f.finish();
            let text = format!("{ADMIN}{CALLS}");
            let a = run(&f, &text);
            assert_split(&a, &f, f.entry(), dst);
            let vn = &a.values;
            let op = vn
                .instr(InstrRef {
                    block: f.entry(),
                    index: 1,
                })
                .unwrap();
            let escaped = mode != "read";
            let base = vn.param(1).unwrap();
            assert_eq!(op.clobbered.contains(&base), escaped);
            if mode == "method" {
                assert!(op.clobbered.contains(&vn.param(0).unwrap()));
            }
            assert_eq!(vn.is_escaped_at_exit(f.entry(), base), escaped);
            assert_eq!(vn.is_escaped_at_exit(landing, base), escaped);
            assert_eq!(
                vn.is_escaped_at_exit(landing, op.def.unwrap()),
                success && escaped
            );
            // The later opaque sink itself escapes the argument.
            assert!(vn.is_escaped_at_exit(sink_block, base));
            // It also gives away the caller objects, and a checker's result may be one.
            assert_eq!(vn.is_escaped_at_exit(sink_block, op.def.unwrap()), success);
            assert_eq!(
                at_end(&a, f.entry()).facts.contains_key(&requirement(&a)),
                !escaped
            );
            let result = check(&f, &text);
            match mode {
                // The price: no call may stand between, and the object is no loaded row.
                "read" => withheld(&result, UnknownCause::MayMutation),
                "change" => unknown(&result, UnknownCause::MayMutation),
                _ => unknown(&result, UnknownCause::OpaqueCall),
            }
            if escaped {
                let dm = result.dm.unwrap();
                assert!(!dm.definitely_missing());
                assert_eq!(dm.taints.first().unwrap().at, location(101, 5));
            }
        }
    }
}

#[test]
fn fulfilled_copy_unwind_meet_and_rethrow() {
    let text = ADMIN.replace("throws", "async_throws");
    for mode in ["success", "swallow", "ordinary", "failed call", "no await"] {
        let (mut f, u, w) = loaded();
        let p = f.guard("admin", &[u, w]);
        let failed_call = mode == "failed call";
        take(&mut f, !failed_call);
        let wait_block = f.at;
        if !failed_call && mode != "no await" {
            let one = copy(&mut f, p);
            let two = copy(&mut f, one);
            f.wait(if mode == "ordinary" { w } else { two });
            if mode == "swallow" {
                let (ok, err) = split(&mut f);
                let join = f.b.block();
                f.b.terminate(ok, Terminator::Goto(join))
                    .terminate(err, Terminator::Goto(join));
                f.at = join;
            } else {
                take(&mut f, true);
            }
        }
        save_call(&mut f, w);
        let f = f.finish();
        let a = run(&f, &text);
        assert_split(&a, &f, f.entry(), p);
        assert!(at_end(&a, f.entry()).facts.is_empty());
        let r = check(&f, &text);
        if !failed_call && mode != "no await" {
            assert!(a.before(point(wait_block, 2)).unwrap().facts.is_empty());
            assert!(at_end(&a, wait_block).facts.is_empty());
        }
        match mode {
            "success" => granted(&r, 100, 0),
            "failed call" => missing(
                &r,
                &[
                    (100, 5, "completion unwind"),
                    (140, 5, "no derivation for ws#0"),
                ],
            ),
            "no await" => missing(
                &r,
                &[
                    (100, 5, "completion normal"),
                    (120, 5, "no derivation for ws#0"),
                ],
            ),
            "swallow" => missing(
                &r,
                &[
                    (100, 5, "completion normal"),
                    (122, 5, "completion unwind"),
                    (200, 5, "no derivation for ws#0"),
                ],
            ),
            _ => missing(
                &r,
                &[
                    (100, 5, "completion normal"),
                    (122, 5, "completion normal"),
                    (160, 5, "no derivation for ws#0"),
                ],
            ),
        }
    }
}

#[test]
fn rejected_alias_leaves_only_the_independent_promise() {
    for reject_saved in [false, true] {
        let f = loaded_program(|f, u, w| {
            let p = f.guard("admin", &[u, w]);
            let original = f.b.local("original");
            assign(f, original, p);
            let saved = copy(f, original);
            let q = f.guard("admin", &[u, w]);
            assign(f, original, q);
            let (first, other) = if reject_saved {
                (saved, original)
            } else {
                (original, saved)
            };
            f.wait(first);
            take(f, false);
            f.wait(other);
            take(f, true);
        });
        let text = ADMIN.replace("throws", "async_throws");
        let r = check(&f, &text);
        if reject_saved {
            withheld_from(&f, &text, &r, &[(103, 1)]);
        } else {
            // The price: the second check stands between the first one and the statement.
            withheld_from(&f, &text, &r, &[(100, 0)]);
        }
    }
}

#[test]
fn fulfilled_boolean_needs_its_own_true_edge() {
    for mode in ["true", "false", "reject"] {
        let f = loaded_program(|f, u, w| {
            let p = f.guard("admin", &[u, w]);
            let b = f.wait(p);
            take(f, mode != "reject");
            if mode != "reject" {
                let c = copy(f, b);
                let yes = f.b.block();
                let no = f.b.block();
                f.branch(c, yes, no);
                let (keep, exit) = if mode == "true" { (yes, no) } else { (no, yes) };
                f.b.terminate(exit, Terminator::Return(None));
                f.at = keep;
            }
        });
        let r = check(&f, &ADMIN.replace("throws", "async_returns_bool"));
        match mode {
            "true" => granted(&r, 100, 0),
            "false" => missing(
                &r,
                &[
                    (101, 5, "completion normal"),
                    (139, 3, "branch false"),
                    (180, 5, "no derivation for ws#0"),
                ],
            ),
            _ => missing(
                &r,
                &[
                    (101, 5, "completion unwind"),
                    (140, 5, "no derivation for ws#0"),
                ],
            ),
        }
    }
}

fn choose(f: &mut Body, p: LocalId, q: LocalId) -> (LocalId, LocalId) {
    let first = f.b.local("first");
    let other = f.b.local("other");
    let (left, right, join) = fork(f);
    for (b, x, y) in [(left, p, q), (right, q, p)] {
        f.at = b;
        assign(f, first, x);
        assign(f, other, y);
        f.end(Terminator::Goto(join));
    }
    f.at = join;
    (first, other)
}

#[test]
fn phi_selection_can_disprove_missing_but_cannot_create_a_must_proof() {
    let text = ADMIN.replace("throws", "async_throws");
    for mode in ["both", "one", "opposite", "independent"] {
        let f = loaded_program(|f, u, w| {
            let p = f.guard("admin", &[u, w]);
            let q = if mode == "one" {
                w
            } else {
                f.guard("admin", &[u, w])
            };
            let r = f.guard("admin", &[u, w]);
            let (first, other) = choose(f, p, q);
            f.wait(first);
            let success = matches!(mode, "both" | "one");
            take(f, success);
            if !success {
                f.wait(if mode == "opposite" { other } else { r });
                take(f, true);
            }
        });
        let r = check(&f, &text);
        match mode {
            // The price: another wait stands between the check and its own wait.
            "independent" => withheld_from(&f, &text, &r, &[(102, 2)]),
            "one" => missing(
                &r,
                &[
                    (119, 3, "branch false"),
                    (160, 5, "completion normal"),
                    (180, 5, "no derivation for ws#0"),
                ],
            ),
            _ => {
                unknown(&r, UnknownCause::UnsupportedConstruct);
                let dm = r.dm.unwrap();
                assert_eq!(dm.sink_states, 2);
                assert!(!dm.definitely_missing());
            }
        }
    }
}

#[test]
fn reawait_never_restarts_a_consumed_guard_even_after_a_phi() {
    for kind in ["async_throws", "async_returns_bool"] {
        for selected in ["copy", "distinct", "alias", "independent"] {
            let f = loaded_program(|f, u, w| {
                let p = f.guard("admin", &[u, w]);
                let q = f.guard("admin", &[u, w]);
                let r = f.guard("admin", &[u, w]);
                let alias = copy(f, p);
                let first = match selected {
                    "copy" => alias,
                    "alias" => choose(f, p, alias).0,
                    _ => choose(f, alias, q).0,
                };
                f.wait(first);
                take(f, true);
                use_guard(f, if selected == "independent" { r } else { p }, kind);
            });
            let regular = ADMIN.replace("throws", kind);
            let sensitive = triggers("\"await\"").replace("throws", kind);
            let (line, ordinal) = if selected == "independent" {
                (102, 2)
            } else {
                (100, 0)
            };
            // The price, here and below: other waits and checks stand between.
            withheld_from(&f, &regular, &check(&f, &regular), &[(line, ordinal)]);
            let result = check(&f, &sensitive);
            if selected == "independent" {
                withheld_from(&f, &sensitive, &result, &[(line, ordinal)]);
            } else {
                let steps = candidate(&result);
                assert!(!result.must_proved);
                assert!(body(&result).fact_origins.is_empty());
                assert!(steps.iter().any(|s| s.note == "completion normal"));
                if selected == "distinct" {
                    assert_eq!(steps[0].note, "branch true");
                    assert_eq!(steps[0].at, location(119, 3));
                    assert_eq!(result.dm.as_ref().unwrap().sink_states, 2);
                }
                if selected == "copy" && kind == "async_throws" {
                    let a = run(&f, &sensitive);
                    assert!(
                        a.before(point(descriptor(&f).at.block, 0))
                            .unwrap()
                            .facts
                            .contains_key(&row_requirement(&a))
                    );
                    missing(
                        &result,
                        &[
                            (104, 5, "completion normal"),
                            (121, 5, "await invalidated the permission for ws#0"),
                        ],
                    );
                }
            }
        }
    }
}

#[test]
fn deferred_context_and_possible_mutation_depend_on_fulfillment() {
    for mode in ["context", "mutation", "write", "active"] {
        for success in [false, true] {
            let f = program(|f, u, w| {
                if mode == "active" {
                    f.guard("admin", &[u, w]);
                }
                let p = f.guard(
                    if mode == "context" {
                        "conditional"
                    } else {
                        "promise"
                    },
                    &[u, w],
                );
                if mode != "context" {
                    observe(f, "change", &[w]);
                }
                if mode == "write" {
                    f.write(w, "name", u);
                }
                f.wait(p);
                take(f, success);
            });
            let rules = format!(
                "{ADMIN}{CALLS}{}{}",
                CONDITIONAL.replace("returns_bool", "async_throws"),
                ASYNC
            );
            let r = check(&f, &rules);
            if mode == "active" || (success && mode == "mutation") {
                unknown(&r, UnknownCause::MayMutation);
            } else if success && mode == "context" {
                unknown(&r, UnknownCause::ContextUnsupported);
            } else {
                candidate(&r);
                assert!(r.dm.unwrap().taints.is_empty());
            }
        }
    }
}

const ASYNC: &str = r#"
[[guard]]
callee = { import = "./auth", name = "promise" }
kind = "async_throws"
establishes = { pred = "Admin", args = ["arg:0","arg:1"] }
"#;

#[test]
fn rejection_records_the_kill_before_unwind_even_if_success_reestablishes() {
    for success in [false, true] {
        let f = loaded_program(|f, u, w| {
            f.guard("admin", &[u, w]);
            let p = f.guard("promise", &[u, w]);
            f.wait(p);
            take(f, success);
        });
        let rules = format!("{}\n{ASYNC}", triggers("\"await\""));
        let a = run(&f, &rules);
        assert!(
            a.before(point(f.entry(), 4))
                .unwrap()
                .facts
                .contains_key(&row_requirement(&a))
        );
        assert!(at_end(&a, f.entry()).facts.is_empty());
        let r = check(&f, &rules);
        if success {
            proof(&r);
            assert_eq!(body(&r).fact_origins.len(), 1);
            assert_eq!(body(&r).fact_origins.first().unwrap().at, location(101, 5));
        } else {
            let stable = format!("{ADMIN}{ASYNC}");
            withheld_from(&f, &stable, &check(&f, &stable), &[(100, 0)]);
            missing(
                &r,
                &[
                    (102, 5, "await invalidated the permission for ws#0"),
                    (102, 5, "completion unwind"),
                ],
            );
        }
    }
}

fn fetch(f: &mut Body, args: &[LocalId]) -> LocalId {
    f.call(
        import("./db", "db", &["load"]),
        SiteKind::Call,
        "load",
        args,
    )
}

fn key_of(f: &mut Body, row: LocalId) -> LocalId {
    let dst = f.b.temp();
    f.push(Instr::FieldRead {
        dst,
        obj: Local(row),
        field: Field::new("id"),
    });
    dst
}

/// As [`candidates`], for [`check_key`], where a check of the row itself counts too.
#[track_caller]
fn key_candidates(r: &Evaluation, partner: Option<&str>) {
    let required = &r.task.requirement;
    let key = required.resource.clone().unwrap();
    let row = key.rsplit_once(".id@").unwrap().0.to_owned();
    let mut expected = BTreeSet::from([row, key]);
    if let Some(partner) = partner {
        assert!(expected.insert(partner.into()));
    }
    assert_eq!(required.candidates, expected);
}

#[track_caller]
fn candidates(r: &Evaluation, partner: Option<&str>) {
    let required = &r.task.requirement;
    let key = required.resource.clone().unwrap();
    let mut expected = BTreeSet::from([key]);
    if let Some(partner) = partner {
        assert!(expected.insert(partner.into()));
    }
    assert_eq!(required.candidates, expected);
}

#[test]
fn only_fulfilled_rows_supply_direct_key_equalities() {
    for mode in ["right", "wrong", "rejected", "phi", "failed call"] {
        let (mut f, u, i) = basic();
        let j = f.b.param("j");
        let k = f.b.param("k");
        let r = fetch(&mut f, &[k]);
        let p = fetch(&mut f, &[i]);
        let failed = mode == "failed call";
        take(&mut f, !failed);
        let row = if failed {
            f.wait(r)
        } else {
            let alias = copy(&mut f, p);
            let source = if mode == "phi" {
                let q = fetch(&mut f, &[j]);
                choose(&mut f, alias, q).0
            } else {
                alias
            };
            let a = f.wait(source);
            let ok = matches!(mode, "right" | "wrong");
            take(&mut f, ok);
            if ok { a } else { f.wait(r) }
        };
        let id = key_of(&mut f, row);
        let guarded = match mode {
            "right" => i,
            "wrong" => j,
            _ => k,
        };
        f.guard("admin", &[u, guarded]);
        save_call(&mut f, id);
        let f = f.finish();
        let text = format!("{ADMIN}{CALLS}");
        let a = run(&f, &text);
        assert_split(&a, &f, f.entry(), p);
        let result = check_key(&f, &text);
        let partner = if matches!(mode, "right" | "wrong") {
            "ws#0"
        } else {
            "k#0"
        };
        key_candidates(&result, Some(partner));
        let state = a.before(sink(&f).0).unwrap();
        let relations: Vec<_> = state
            .facts
            .iter()
            .filter(|(key, _)| key.predicate == Pred::Equal)
            .collect();
        assert_eq!(relations.len(), 1);
        let loader = if partner == "ws#0" { 1 } else { 0 };
        assert!(
            matches!(relations[0].1.first_key_value().unwrap().0, OriginKey::Loader(site) if site.ordinal()==loader)
        );
        if mode == "wrong" {
            candidate(&result);
            assert_eq!(body(&result).near_misses.len(), 1);
            assert_eq!(body(&result).near_misses.first().unwrap().covers, "j#0");
        } else {
            proof(&result);
            assert_eq!(body(&result).fact_origins.len(), 1);
            assert_eq!(
                body(&result)
                    .fact_origins
                    .first()
                    .unwrap()
                    .site
                    .callee_hint(),
                "admin"
            );
        }
    }
}

#[test]
fn failed_assignment_preserves_old_key_and_applies_suspension() {
    let (mut f, u, i) = basic();
    let j = f.b.param("j");
    let p = fetch(&mut f, &[i]);
    let row = f.wait(p);
    let old = key_of(&mut f, row);
    let saved = f.b.local("saved");
    assign(&mut f, saved, old);
    let q = fetch(&mut f, &[j]);
    let fresh = f.wait(q);
    let (ok, err) = split(&mut f);
    f.at = ok;
    let new_key = key_of(&mut f, fresh);
    assign(&mut f, saved, new_key);
    f.end(Terminator::Return(Some(Local(saved))));
    f.at = err;
    f.guard("admin", &[u, i]);
    save_call(&mut f, saved);
    let f = f.finish();
    for sensitive in [false, true] {
        let mut text = format!("{ADMIN}{CALLS}");
        if sensitive {
            text.push_str("\n[[predicate]]\nname=\"Equal\"\ninvalidated_by=[\"await\"]");
        }
        let a = run(&f, &text);
        assert_split(&a, &f, f.entry(), fresh);
        let vn = &a.values;
        let old = vn.block(f.entry()).unwrap().exit[old.index()];
        assert_eq!(vn.block(err).unwrap().entry[saved.index()], old);
        assert_ne!(vn.block(ok).unwrap().exit[saved.index()], old);
        let has_equal = |s: &State| s.facts.keys().any(|k| k.predicate == Pred::Equal);
        assert!(has_equal(a.before(point(f.entry(), 5)).unwrap()));
        assert_eq!(has_equal(at_end(&a, f.entry())), !sensitive);
        let result = check_key(&f, &text);
        if sensitive {
            key_candidates(&result, None);
            assert_eq!(candidate(&result)[0].note, "completion unwind");
        } else {
            // The price: another load stands between the load of the row and the check.
            withheld(&result, UnknownCause::MayMutation);
        }
    }
}

#[test]
fn saved_projection_and_current_key_have_independent_lifetimes() {
    for caller in [false, true] {
        for mode in ["unchanged", "distinct", "saved", "current"] {
            let (mut f, u, i) = basic();
            let j = object(&mut f, "j", caller);
            let p = fetch(&mut f, &[i]);
            let first = f.wait(p);
            take(&mut f, true);
            let saved = key_of(&mut f, first);
            if mode != "unchanged" {
                let obj = if mode == "distinct" {
                    let q = fetch(&mut f, &[j]);
                    f.wait(q)
                } else {
                    first
                };
                f.write(obj, "id", j);
            }
            let second = f.wait(p);
            take(&mut f, true);
            let current = key_of(&mut f, second);
            f.guard("admin", &[u, i]);
            save_call(&mut f, if mode == "saved" { saved } else { current });
            let f = f.finish();
            for keep in [false, true] {
                let mut text = format!("{ADMIN}{CALLS}");
                if keep {
                    text.push_str("\n[[predicate]]\nname=\"Equal\"\ninvalidated_by=[]");
                }
                let result = check_key(&f, &text);
                // Storing `j` gives away the caller objects, so the second await may change
                // `i`. That ends the loader's equality unless the policy keeps it.
                let linked = mode == "unchanged"
                    || (mode == "distinct" && (keep || !caller))
                    || (keep && mode == "saved");
                if linked {
                    // The price: a second wait stands between the load and the check.
                    withheld(&result, UnknownCause::MayMutation);
                } else {
                    if mode == "saved" {
                        candidates(&result, None);
                    } else {
                        key_candidates(&result, None);
                    }
                    candidate(&result);
                }
            }
        }
    }
}

#[test]
fn contextual_loader_diagnostics_require_a_selected_successful_row() {
    let text = format!(
        "{ADMIN}{}",
        CALLS.replace("[[loader]]", "[[loader]]\ncontext=[\"region\"]")
    );
    for mode in ["selected", "independent", "rejected"] {
        let (mut f, u, w) = basic();
        let other = f.b.param("other");
        let p = fetch(&mut f, &[]);
        let row = f.wait(p);
        take(&mut f, mode != "rejected");
        let selected = choose(&mut f, w, if mode == "selected" { row } else { other }).0;
        let id = key_of(&mut f, selected);
        f.guard("admin", &[u, id]);
        save_call(&mut f, id);
        let f = f.finish();
        let result = check_key(&f, &text);
        let dm = result.dm.as_ref().unwrap();
        assert_eq!(dm.sink_states, 2);
        if mode == "selected" {
            key_candidates(&result, None);
            let causes = BTreeSet::from([
                UnknownCause::ContextUnsupported,
                UnknownCause::UnboundResource,
            ]);
            assert_eq!(body(&result).unknown_causes, causes);
            assert!(body(&result).fact_origins.is_empty());
            assert_eq!(
                dm.taints.iter().map(|t| t.cause).collect::<BTreeSet<_>>(),
                causes
            );
            assert!(
                dm.taints.iter().all(|t| t.at == location(100, 5)
                    && t.site.as_ref().unwrap().callee_hint() == "load")
            );
        } else {
            // The price: the object is a parameter, and no loaded row.
            withheld(&result, UnknownCause::UnboundResource);
            assert!(dm.taints.is_empty());
        }
    }
}

#[test]
fn an_escaped_earlier_row_never_makes_a_failed_result_available() {
    let (mut f, u, i) = basic();
    let p = fetch(&mut f, &[i]);
    let previous = f.wait(p);
    f.write(u, "row", previous);
    let fresh = f.wait(p);
    let (ok, err) = split(&mut f);
    f.b.terminate(ok, Terminator::Return(Some(Local(fresh))));
    f.b.terminate(err, Terminator::Return(Some(Local(previous))));
    let f = f.b.finish().unwrap();
    let a = run(&f, &format!("{ADMIN}{CALLS}"));
    assert_split(&a, &f, f.entry(), fresh);
    let vn = &a.values;
    let old = vn.block(err).unwrap().entry[previous.index()];
    let result = vn.block(ok).unwrap().entry[fresh.index()];
    assert_ne!(old, result);
    assert!(vn.is_escaped_at_exit(err, old));
    assert!(vn.is_escaped_at_exit(ok, result));
}

#[test]
fn failed_revisit_distinguishes_the_previous_copy_from_the_fresh_result() {
    for mode in ["used", "unused", "unrelated", "matching", "wrong"] {
        let (mut f, u, w) = loaded();
        let other = f.b.param("other");
        let fallback = f.b.param("fallback");
        let saved = f.b.local("saved");
        let context = !matches!(mode, "matching" | "wrong");
        let initial = if context {
            fallback
        } else {
            f.guard("admin", &[u, w])
        };
        assign(&mut f, saved, initial);
        let header = f.b.block();
        f.end(Terminator::Goto(header));
        f.at = header;
        let key = if matches!(mode, "wrong" | "unrelated") {
            other
        } else {
            w
        };
        let p = f.guard(if context { "lookup" } else { "admin" }, &[u, key]);
        let (ok, err) = split(&mut f);
        f.at = ok;
        assign(&mut f, saved, if mode == "unused" { fallback } else { p });
        f.end(Terminator::Goto(header));
        f.at = err;
        f.wait(saved);
        take(&mut f, true);
        if context {
            f.guard("admin", &[u, w]);
        }
        save_call(&mut f, w);
        let f = f.finish();
        let text = if context {
            lookup_policy("async_throws", true)
        } else {
            ADMIN.replace("throws", "async_throws")
        };
        let a = run(&f, &text);
        assert_split(&a, &f, header, p);
        let result = check(&f, &text);
        let dm = result.dm.as_ref().unwrap();
        assert_eq!(result.must_proved, context);
        eprintln!(
            "saved={mode} state={:?} MUST={} missing={} sink_states={} max_states={} taints={}",
            result.task.state,
            result.must_proved,
            dm.definitely_missing(),
            dm.sink_states,
            dm.max_states,
            dm.taints.len()
        );
        match mode {
            "used" => {
                unknown(&result, UnknownCause::ContextUnsupported);
                assert_eq!(dm.taints.len(), 1);
                assert_eq!(dm.taints.first().unwrap().at, location(120, 5));
                assert_eq!(dm.sink_states, 2);
            }
            "matching" => {
                unknown(&result, UnknownCause::UnsupportedConstruct);
                assert!(!dm.definitely_missing());
                assert_eq!(dm.sink_states, 2);
            }
            "wrong" => missing(
                &result,
                &[
                    (120, 5, "completion normal"),
                    (120, 5, "completion unwind"),
                    (160, 5, "completion normal"),
                    (180, 5, "no derivation for ws#0"),
                ],
            ),
            _ => proof_but_for_the_user(&result),
        }
    }
}

#[test]
fn successful_revisit_keeps_old_and_new_promise_dependencies_separate() {
    let text = format!("{}{CALLS}", lookup_policy("async_throws", true));
    for varying in [false, true] {
        for order in ["w-other", "other-w", "w-w", "other-other"] {
            for mode in ["saved", "current", "fallback", "alias"] {
                let (mut f, u, w) = basic();
                let other = f.b.param("other");
                let fallback = f.b.param("fallback");
                let again = f.b.param("again");
                let saved = f.b.local("saved");
                let key = f.b.local("key");
                assign(&mut f, saved, fallback);
                assign(&mut f, key, if order.starts_with("w-") { w } else { other });
                let header = f.b.block();
                f.end(Terminator::Goto(header));
                f.at = header;
                let fresh = f.guard("lookup", &[u, key]);
                take(&mut f, true);
                let back = f.b.block();
                let exit = f.b.block();
                let condition = if varying {
                    f.call(import("./auth", "read", &[]), SiteKind::Call, "read", &[])
                } else {
                    again
                };
                f.branch(condition, back, exit);
                f.at = back;
                assign(&mut f, saved, fresh);
                assign(&mut f, key, if order.ends_with("-w") { w } else { other });
                f.end(Terminator::Goto(header));
                f.at = exit;
                let promise = match mode {
                    "current" => fresh,
                    "fallback" => fallback,
                    "alias" => copy(&mut f, saved),
                    _ => saved,
                };
                f.wait(promise);
                take(&mut f, true);
                f.guard("admin", &[u, w]);
                save_call(&mut f, w);
                let f = f.finish();
                let result = check(&f, &text);
                let dm = result.dm.as_ref().unwrap();
                assert!(result.must_proved);
                assert!(dm.max_states <= 3);
                eprintln!(
                    "varying={varying} order={order} use={mode} state={:?} taints={} states={}",
                    result.task.state,
                    dm.taints.len(),
                    dm.sink_states
                );
                if order == "other-other" || mode == "fallback" {
                    withheld(&result, UnknownCause::UnboundResource);
                    assert!(dm.taints.is_empty());
                } else {
                    unknown(&result, UnknownCause::ContextUnsupported);
                    assert_eq!(dm.taints.len(), 1);
                    assert_eq!(dm.taints.first().unwrap().at, location(120, 5));
                }
            }
        }
    }
}

fn limits_for(f: &FunctionIr, text: &str, name: &str) -> (usize, usize) {
    let policy = policy::parse(text).unwrap();
    let sink = descriptor(f);
    let must = (1..100)
        .find(|n| analyze(f, &policy, budget(*n)).is_ok())
        .unwrap();
    let analysis = must_cost(f, text, must);
    let run = |cost, cap| {
        evaluate(
            f,
            text,
            &sink,
            Limits {
                transfers: budget(cost),
                max_dm_states: cap,
                max_finally_contexts: veryn_verify::budget::DEFAULT_MAX_FINALLY_CONTEXTS,
            },
        )
    };
    let both = (must..100).find(|n| run(*n, 2).dm.is_some()).unwrap();
    let result = run(both, 2);
    let dm = result.dm.unwrap();
    assert_eq!((dm.sink_states, dm.max_states), (2, 2));
    unknown(&run(both - 1, 2), UnknownCause::BudgetExceeded);
    unknown(&run(both, 1), UnknownCause::BudgetExceeded);
    eprintln!(
        "shape={name} MUST={must} combined={both} rounds={} sink_states=2 max_states=2",
        analysis.values.rounds()
    );
    (must, both)
}

#[test]
fn completion_loop_repeats_decisions_and_orders_the_prior_kill() {
    let (mut f, u, w) = basic();
    f.guard("admin", &[u, w]);
    let header = f.b.block();
    f.end(Terminator::Goto(header));
    f.at = header;
    observe(&mut f, "read", &[w]);
    let (again, handler) = split(&mut f);
    f.at = again;
    f.wait(w);
    f.end(Terminator::Goto(header));
    f.at = handler;
    for _ in 0..3 {
        copy(&mut f, w);
    }
    save_call(&mut f, w);
    let f = f.finish();
    let text = format!("{}\n{CALLS}", triggers("\"await\""));
    let result = check(&f, &text);
    missing(
        &result,
        &[
            (120, 5, "completion normal"),
            (140, 5, "await invalidated the permission for ws#0"),
            (120, 5, "completion unwind"),
        ],
    );
    assert_eq!(limits_for(&f, &text, "loop"), (15, 16));
}

#[test]
fn only_an_earlier_visit_can_supply_the_fallible_sink_decision() {
    for again_normal in [false, true] {
        let (mut f, u, w) = loaded();
        f.guard("admin", &[u, w]);
        let header = f.b.block();
        f.end(Terminator::Goto(header));
        f.at = header;
        save_call(&mut f, w);
        let (ok, err) = split(&mut f);
        let (back, exit, note) = if again_normal {
            (ok, err, "completion normal")
        } else {
            (err, ok, "completion unwind")
        };
        f.b.terminate(exit, Terminator::Return(None));
        f.at = back;
        f.wait(w);
        f.end(Terminator::Goto(header));
        let f = f.b.finish().unwrap();
        let rule = "\n[[sink]]\ncallee={import=\"./db\",name=\"save\"}\naction=\"update\"\nresource=\"arg:0\"\n";
        // The price: on the way around, the write itself and a wait stand between.
        let stable = format!("{ADMIN}{rule}");
        withheld_from(&f, &stable, &check(&f, &stable), &[(100, 0)]);
        let text = format!("{}{rule}", triggers("\"await\""));
        let r = check(&f, &text);
        assert_eq!(r.dm.as_ref().unwrap().sink_states, 2);
        missing(
            &r,
            &[
                (120, 5, note),
                (
                    if again_normal { 140 } else { 160 },
                    5,
                    "await invalidated the permission for ws#0",
                ),
            ],
        );
    }
    let (mut f, _, w) = loaded();
    save_call(&mut f, w);
    take(&mut f, true);
    let f = f.finish();
    missing(&check(&f, ADMIN), &[(100, 5, "no derivation for ws#0")]);
}

#[test]
fn fresh_retry_proves_only_the_current_resource() {
    let text = ADMIN.replace("throws", "async_throws");
    for current_goal in [false, true] {
        let (mut f, u, w) = loaded();
        let key = f.b.param("otherId");
        let other = f.row("other", key);
        let current = f.b.local("current");
        assign(&mut f, current, w);
        let header = f.b.block();
        f.end(Terminator::Goto(header));
        f.at = header;
        let p = f.guard("admin", &[u, current]);
        take(&mut f, true);
        f.wait(p);
        let (done, retry) = split(&mut f);
        f.at = retry;
        assign(&mut f, current, other);
        f.end(Terminator::Goto(header));
        f.at = done;
        for _ in 0..3 {
            copy(&mut f, w);
        }
        save_call(&mut f, if current_goal { current } else { w });
        let f = f.finish();
        let r = check(&f, &text);
        if current_goal {
            granted(&r, 120, 0);
        } else {
            missing(
                &r,
                &[
                    (120, 5, "completion normal"),
                    (140, 5, "completion unwind"),
                    (120, 5, "completion normal"),
                    (140, 5, "completion normal"),
                    (183, 5, "no derivation for ws#0"),
                ],
            );
        }
        assert_eq!(
            limits_for(
                &f,
                &text,
                if current_goal {
                    "retry-current"
                } else {
                    "retry-old"
                }
            ),
            (20, 24)
        );
    }
}

#[test]
fn retry_loader_links_only_the_key_of_the_new_request() {
    let text = format!("{ADMIN}{CALLS}");
    for current_goal in [true, false] {
        let (mut f, u, i) = basic();
        let j = f.b.param("j");
        let current = f.b.local("current");
        assign(&mut f, current, i);
        let header = f.b.block();
        f.end(Terminator::Goto(header));
        f.at = header;
        let p = fetch(&mut f, &[current]);
        take(&mut f, true);
        let row = f.wait(p);
        let (success, retry) = split(&mut f);
        f.at = retry;
        assign(&mut f, current, j);
        f.end(Terminator::Goto(header));
        f.at = success;
        let id = key_of(&mut f, row);
        f.guard("admin", &[u, if current_goal { current } else { i }]);
        save_call(&mut f, id);
        let f = f.finish();
        let a = run(&f, &text);
        let active = a.values.block(header).unwrap().entry[current.index()];
        assert_eq!(
            a.values.value_key(active),
            Some(&ValueKey::Phi(header, current))
        );
        assert!(at_end(&a, retry).facts.is_empty());
        let r = check_key(&f, &text);
        key_candidates(&r, Some(a.values.label(active)));
        assert_eq!(r.dm.as_ref().unwrap().sink_states, 2);
        if current_goal {
            granted(&r, 181, 0);
        } else {
            let notes: Vec<_> = candidate(&r).iter().map(|s| s.note.as_str()).collect();
            assert_eq!(
                &notes[..4],
                [
                    "completion normal",
                    "completion unwind",
                    "completion normal",
                    "completion normal"
                ]
            );
            assert_eq!(body(&r).near_misses.first().unwrap().covers, "ws#0");
        }
    }
}

#[test]
fn delayed_results_follow_the_resource_saved_on_the_preceding_turn() {
    for mode in ["context", "fallback", "opposite", "matching", "fixed"] {
        let (mut f, u, w) = basic();
        let other = f.b.param("other");
        let fallback = f.b.param("fallback");
        let key = f.b.local("key");
        let saved_key = f.b.local("saved_key");
        let saved = f.b.local("saved");
        let context = !matches!(mode, "matching" | "fixed");
        let initial = if context {
            fallback
        } else {
            f.guard("admin", &[u, w])
        };
        assign(&mut f, saved, initial);
        assign(&mut f, saved_key, if context { other } else { w });
        assign(&mut f, key, w);
        let header = f.b.block();
        f.end(Terminator::Goto(header));
        f.at = header;
        let p = f.guard(if context { "lookup" } else { "admin" }, &[u, key]);
        let (back, err) = split(&mut f);
        f.at = back;
        assign(&mut f, saved, p);
        let previous = copy(&mut f, saved_key);
        if mode != "fixed" {
            assign(&mut f, saved_key, key);
        }
        assign(&mut f, key, if context { previous } else { other });
        f.end(Terminator::Goto(header));
        f.at = err;
        f.wait(if mode == "fallback" { fallback } else { saved });
        take(&mut f, true);
        let resource = if mode == "opposite" { key } else { saved_key };
        if context {
            f.guard("admin", &[u, resource]);
        }
        save_call(&mut f, resource);
        let f = f.finish();
        let rules = if context {
            lookup_policy("async_throws", true)
        } else {
            ADMIN.replace("throws", "async_throws")
        };
        let result = check(&f, &rules);
        let dm = result.dm.as_ref().unwrap();
        assert_eq!(result.must_proved, context);
        eprintln!(
            "swap={mode} state={:?} missing={} taints={} sink_states={} steps={:?}",
            result.task.state,
            dm.definitely_missing(),
            dm.taints.len(),
            dm.sink_states,
            body(&result).path_witness.as_ref().map(|p| p
                .steps
                .iter()
                .map(|s| s.note.as_str())
                .collect::<Vec<_>>())
        );
        match mode {
            "fallback" | "opposite" => {
                withheld(&result, UnknownCause::UnboundResource);
                assert!(dm.taints.is_empty());
            }
            "context" => {
                unknown(&result, UnknownCause::ContextUnsupported);
                assert_eq!(dm.taints.len(), 1);
                assert_eq!(dm.taints.first().unwrap().at, location(120, 5));
            }
            "matching" => {
                unknown(&result, UnknownCause::UnsupportedConstruct);
                assert!(!dm.definitely_missing());
            }
            _ => missing(
                &result,
                &[
                    (120, 5, "completion normal"),
                    (120, 5, "completion normal"),
                    (120, 5, "completion unwind"),
                    (160, 5, "completion normal"),
                    (180, 5, "no derivation for ws#0"),
                ],
            ),
        }
    }
}

#[test]
fn context_activated_before_retry_follows_the_producing_argument() {
    for kind in [
        "throws",
        "async_throws",
        "returns_bool",
        "async_returns_bool",
    ] {
        for mode in ["swap", "departed", "arrival", "third", "fixed", "false"] {
            if mode == "false" && !kind.ends_with("bool") {
                continue;
            }
            let (mut f, u, w) = basic();
            let other = f.b.param("other");
            let third = f.b.param("third");
            let key = f.b.local("key");
            let saved = f.b.local("saved_key");
            assign(&mut f, key, w);
            assign(&mut f, saved, if mode == "departed" { w } else { other });
            let header = f.b.block();
            f.end(Terminator::Goto(header));
            f.at = header;
            let mut result = f.guard("lookup", &[u, if mode == "third" { third } else { key }]);
            let (back, err) = split(&mut f);
            f.at = back;
            if kind.starts_with("async") {
                let promise = copy(&mut f, result);
                result = f.wait(promise);
                take(&mut f, true);
            }
            if kind.ends_with("bool") {
                let (yes, no) = (f.b.block(), f.b.block());
                f.branch(result, yes, no);
                let (retry, leave) = if mode == "false" {
                    (no, yes)
                } else {
                    (yes, no)
                };
                f.b.terminate(leave, Terminator::Return(None));
                f.at = retry;
            }
            match mode {
                "departed" => assign(&mut f, saved, other),
                "arrival" => assign(&mut f, saved, w),
                "fixed" => {}
                _ => {
                    let old = copy(&mut f, saved);
                    assign(&mut f, saved, key);
                    assign(&mut f, key, old);
                }
            }
            f.end(Terminator::Goto(header));
            f.at = err;
            f.guard("admin", &[u, saved]);
            save_call(&mut f, saved);
            let f = f.finish();
            let r = check(&f, &lookup_policy(kind, true));
            let dm = r.dm.as_ref().unwrap();
            assert!(r.must_proved && !dm.definitely_missing());
            if matches!(mode, "swap" | "arrival") {
                unknown(&r, UnknownCause::ContextUnsupported);
                assert_eq!(dm.taints.len(), 1);
                assert_eq!(dm.taints.first().unwrap().at, location(120, 5));
            } else {
                withheld(&r, UnknownCause::UnboundResource);
                assert!(dm.taints.is_empty());
            }
        }
    }
}

#[test]
fn established_before_retry_covers_only_the_resource_actually_checked() {
    for asynchronous in [false, true] {
        for mode in ["changed", "same", "untouched"] {
            let (mut f, u, w) = loaded();
            let other = f.b.param("other");
            let third = f.b.param("third");
            let saved = f.b.local("saved_key");
            let first = f.guard("admin", &[u, w]);
            if asynchronous {
                f.wait(first);
            }
            assign(&mut f, saved, w);
            let header = f.b.block();
            f.end(Terminator::Goto(header));
            f.at = header;
            let p = f.guard("admin", &[u, other]);
            let (back, err) = split(&mut f);
            f.at = back;
            if asynchronous {
                f.wait(p);
                take(&mut f, true);
            }
            let next = match mode {
                "changed" => other,
                "same" => w,
                _ => third,
            };
            let name = copy(&mut f, next);
            assign(&mut f, saved, name);
            f.end(Terminator::Goto(header));
            f.at = err;
            save_call(&mut f, saved);
            let rules = if asynchronous {
                ADMIN.replace("throws", "async_throws")
            } else {
                ADMIN.to_owned()
            };
            let f = f.finish();
            let r = check(&f, &rules);
            let dm = r.dm.as_ref().unwrap();
            assert!(dm.taints.is_empty());
            match mode {
                // The price: the check of the other row stands between, on every round.
                "same" => withheld_from(&f, &rules, &r, &[(100, 0)]),
                "changed" => {
                    unknown(&r, UnknownCause::UnsupportedConstruct);
                    assert!(!dm.definitely_missing());
                }
                _ => {
                    let mut expected = vec![(120, 5, "completion normal")];
                    if asynchronous {
                        expected.push((140, 5, "completion normal"));
                    }
                    expected.extend([
                        (120, 5, "completion unwind"),
                        (160, 5, "no derivation for phi(saved_key)@b1"),
                    ]);
                    missing(&r, &expected);
                }
            }
        }
    }
}

#[test]
fn retry_kill_notes_follow_the_eventual_sink_resource() {
    for mode in ["old", "new", "await", "recheck", "unrelated"] {
        let (mut f, u, w) = basic();
        let other = f.b.param("other");
        let third = f.b.param("third");
        let saved = f.b.local("saved_key");
        f.guard("admin", &[u, w]);
        assign(&mut f, saved, w);
        let header = f.b.block();
        f.end(Terminator::Goto(header));
        f.at = header;
        f.guard("admin", &[u, other]);
        let (back, err) = split(&mut f);
        f.at = back;
        if mode == "await" {
            f.wait(w);
        } else {
            let written = if matches!(mode, "old" | "unrelated") {
                w
            } else {
                other
            };
            f.write(written, "id", u);
            if mode == "recheck" {
                f.guard("admin", &[u, other]);
            }
        }
        assign(
            &mut f,
            saved,
            if mode == "unrelated" { third } else { other },
        );
        f.end(Terminator::Goto(header));
        f.at = err;
        save_call(&mut f, saved);
        let r = check(&f.finish(), &triggers("\"field_write\",\"await\""));
        match mode {
            "old" | "recheck" => {
                unknown(&r, UnknownCause::UnsupportedConstruct);
                assert!(!r.dm.as_ref().unwrap().definitely_missing());
            }
            "unrelated" => missing(
                &r,
                &[
                    (120, 5, "completion normal"),
                    (120, 5, "completion unwind"),
                    (160, 5, "no derivation for phi(saved_key)@b1"),
                ],
            ),
            _ => missing(
                &r,
                &[
                    (120, 5, "completion normal"),
                    (
                        140,
                        5,
                        if mode == "await" {
                            "await invalidated the permission for phi(saved_key)@b1"
                        } else {
                            "field write to id invalidated the permission for phi(saved_key)@b1"
                        },
                    ),
                    (120, 5, "completion unwind"),
                ],
            ),
        }
    }
}

#[test]
fn retry_invalidation_after_selection_distinguishes_an_untouched_key() {
    for invalidate in [false, true] {
        let (mut f, u, w) = basic();
        let other = f.b.param("other");
        let untouched = f.b.param("untouched");
        let saved = f.b.local("saved_key");
        f.guard("admin", &[u, w]);
        assign(&mut f, saved, w);
        let header = f.b.block();
        f.end(Terminator::Goto(header));
        f.at = header;
        f.guard("admin", &[u, other]);
        let (back, err) = split(&mut f);
        f.at = back;
        assign(&mut f, saved, other);
        f.end(Terminator::Goto(header));
        f.at = err;
        // The first unwind still selects w. Only a later unwind can
        // invalidate the grant that was active before the backedge.
        f.write(if invalidate { other } else { untouched }, "id", u);
        save_call(&mut f, saved);
        let f = f.finish();
        let rules = triggers("\"field_write\"");
        let r = check(&f, &rules);
        if invalidate {
            missing(
                &r,
                &[
                    (120, 5, "completion normal"),
                    (120, 5, "completion unwind"),
                    (
                        160,
                        5,
                        "field write to id invalidated the permission for phi(saved_key)@b1",
                    ),
                ],
            );
        } else {
            unknown(&r, UnknownCause::UnsupportedConstruct);
            assert!(!r.dm.as_ref().unwrap().definitely_missing());
        }
        assert_eq!(limits_for(&f, &rules, "retry-invalidation"), (16, 16));
    }
}

#[test]
fn only_a_completion_on_the_retry_cycle_keeps_distinct_input_scopes() {
    for position in ["before", "inside", "after"] {
        let (mut f, u, w) = basic();
        let exit_now = f.b.param("exit");
        let other = f.b.param("other");
        observe(&mut f, "opaque", &[u]);
        if position == "before" {
            observe(&mut f, "read", &[w]);
            take(&mut f, true);
        }
        let header = f.b.block();
        let back = f.b.block();
        let exit = f.b.block();
        f.end(Terminator::Goto(header));
        f.at = header;
        f.branch(exit_now, exit, back);
        f.at = back;
        f.guard("admin", &[u, w]);
        if position == "inside" {
            take(&mut f, true);
        }
        assign(&mut f, w, other);
        f.end(Terminator::Goto(header));
        f.at = exit;
        if position == "after" {
            observe(&mut f, "read", &[w]);
            take(&mut f, true);
        }
        save_call(&mut f, w);
        let r = check(&f.finish(), &format!("{ADMIN}{CALLS}"));
        let dm = r.dm.as_ref().unwrap();
        if position == "inside" {
            // On the first retry only the old key has been checked.
            unknown(&r, UnknownCause::OpaqueCall);
            assert!(!dm.definitely_missing());
            assert_eq!(dm.taints.first().unwrap().at, location(100, 5));
        } else {
            let branches: Vec<_> = candidate(&r)
                .iter()
                .filter(|step| step.note.starts_with("branch"))
                .map(|step| (step.at.clone(), step.note.as_str()))
                .collect();
            let at = location(119 + 20 * header.index() as u32, 3);
            assert_eq!(
                branches,
                [(at.clone(), "branch false"), (at, "branch true")]
            );
            assert_eq!(dm.max_states, 2);
        }
    }
}

#[test]
fn retry_context_reaches_a_later_merge_or_an_implicit_field_base() {
    for kind in ["throws", "async_throws"] {
        for projected in [false, true] {
            for departed in [false, true] {
                let (mut f, u, w) = basic();
                let other = f.b.param("other");
                let side = f.b.param("side");
                let key = f.b.local("key");
                let saved = f.b.local("saved");
                assign(&mut f, key, w);
                assign(&mut f, saved, if departed { w } else { other });
                let header = f.b.block();
                f.end(Terminator::Goto(header));
                f.at = header;
                let p = f.guard("lookup", &[u, key]);
                let (back, err) = split(&mut f);
                f.at = back;
                if kind == "async_throws" {
                    f.wait(p);
                    take(&mut f, true);
                }
                if departed {
                    assign(&mut f, saved, other);
                } else {
                    let old = copy(&mut f, saved);
                    assign(&mut f, saved, key);
                    assign(&mut f, key, old);
                }
                f.end(Terminator::Goto(header));
                f.at = err;
                let chosen = if projected {
                    key_of(&mut f, saved);
                    saved
                } else {
                    choose(&mut f, saved, side).0
                };
                f.guard("admin", &[u, chosen]);
                save_call(&mut f, chosen);
                let f = f.finish();
                let mut sink = descriptor(&f);
                if projected {
                    sink.resource = Resource::Argument {
                        index: 0,
                        field: Some("id".into()),
                    };
                }
                let r = checked(&f, &lookup_policy(kind, true), &sink);
                let dm = r.dm.as_ref().unwrap();
                assert!(r.must_proved && !dm.definitely_missing());
                if departed {
                    let cause = if !projected {
                        UnknownCause::UnboundResource
                    } else {
                        UnknownCause::MayMutation
                    };
                    withheld(&r, cause);
                    assert!(dm.taints.is_empty());
                } else {
                    unknown(&r, UnknownCause::ContextUnsupported);
                    assert_eq!(dm.taints.len(), 1);
                    assert_eq!(dm.taints.first().unwrap().at, location(120, 5));
                }
            }
        }
    }
}

#[test]
fn retry_grant_reaches_only_the_matching_arm_after_unwind() {
    for matching in [true, false] {
        let (mut f, u, w) = basic();
        let other = f.b.param("other");
        let third = f.b.param("third");
        let saved = f.b.local("saved");
        f.guard("admin", &[u, w]);
        assign(&mut f, saved, w);
        let header = f.b.block();
        f.end(Terminator::Goto(header));
        f.at = header;
        f.guard("admin", &[u, other]);
        let (back, err) = split(&mut f);
        f.at = back;
        assign(&mut f, saved, if matching { other } else { third });
        f.end(Terminator::Goto(header));
        f.at = err;
        let chosen = choose(&mut f, saved, w).0;
        save_call(&mut f, chosen);
        let r = check(&f.finish(), ADMIN);
        if matching {
            unknown(&r, UnknownCause::UnsupportedConstruct);
            assert!(!r.dm.as_ref().unwrap().definitely_missing());
        } else {
            missing(
                &r,
                &[
                    (120, 5, "completion normal"),
                    (120, 5, "completion unwind"),
                    (179, 3, "branch true"),
                    (220, 5, "no derivation for phi(first)@b6"),
                ],
            );
        }
    }
}

#[test]
fn saved_rows_and_keys_remember_their_own_fulfillment() {
    let rules = format!(
        "{ADMIN}{}",
        CALLS.replace("[[loader]]", "[[loader]]\ncontext=[\"region\"]")
    );
    for caller in [false, true] {
        for early in [false, true] {
            for mode in [
                "prior",
                "later",
                "unrelated",
                "replaced",
                "never",
                "unbound",
            ] {
                let (mut f, u, _) = basic();
                // The request needs context, so it gives its key away.
                let w = object(&mut f, "key", caller);
                let p = if mode == "unbound" {
                    fetch(&mut f, &[])
                } else {
                    fetch(&mut f, &[w])
                };
                let other = object(&mut f, "other_pending", caller);
                let fallback = object(&mut f, "fallback", caller);
                let current = f.b.local("current");
                let saved = f.b.local("saved");
                assign(
                    &mut f,
                    current,
                    if matches!(mode, "later" | "never") {
                        other
                    } else {
                        p
                    },
                );
                let initial = if early {
                    key_of(&mut f, fallback)
                } else {
                    fallback
                };
                assign(&mut f, saved, initial);
                let header = f.b.block();
                f.end(Terminator::Goto(header));
                f.at = header;
                let row = f.wait(current);
                let (back, err) = split(&mut f);
                f.at = back;
                let value = if early { key_of(&mut f, row) } else { row };
                let alias = copy(&mut f, value);
                assign(
                    &mut f,
                    saved,
                    if mode == "unrelated" { initial } else { alias },
                );
                if mode == "replaced" {
                    f.write(row, "id", u);
                }
                assign(&mut f, current, if mode == "later" { p } else { other });
                f.end(Terminator::Goto(header));
                f.at = err;
                let id = if early { saved } else { key_of(&mut f, saved) };
                f.guard("admin", &[u, id]);
                save_call(&mut f, id);
                let r = check(&f.finish(), &rules);
                let dm = r.dm.as_ref().unwrap();
                assert!(r.must_proved && !dm.definitely_missing());
                // The request also gives the caller objects away when its key is one.
                let untouched =
                    matches!(mode, "unrelated" | "never") || (mode == "replaced" && !early);
                if untouched && !caller {
                    // The price: a load that needs a context is an unknown call.
                    withheld(&r, UnknownCause::MayMutation);
                    assert!(dm.taints.is_empty());
                } else {
                    let mut causes = BTreeSet::from([UnknownCause::ContextUnsupported]);
                    if mode == "unbound" {
                        causes.insert(UnknownCause::UnboundResource);
                    }
                    assert_eq!(body(&r).unknown_causes, causes);
                    assert_eq!(
                        dm.taints.iter().map(|t| t.cause).collect::<BTreeSet<_>>(),
                        causes
                    );
                    // A local key is allocated before the request.
                    let line = if caller { 100 } else { 101 };
                    assert!(dm.taints.iter().all(|t| t.at == location(line, 5)));
                }
            }
        }
    }
}

#[test]
fn loader_replacement_affects_only_aliases_of_one_invocation() {
    let rules = format!("{ADMIN}{CALLS}");
    for mode in [
        "prior", "current", "saved", "reverse", "other", "key", "alias", "reawait", "failed",
    ] {
        let (mut f, u, w) = basic();
        let fallback = f.b.param("fallback");
        let saved = f.b.local("saved");
        let initial = if mode == "key" {
            key_of(&mut f, fallback)
        } else {
            fallback
        };
        assign(&mut f, saved, initial);
        let header = f.b.block();
        f.end(Terminator::Goto(header));
        f.at = header;
        let promise = fetch(&mut f, &[]);
        take(&mut f, true);
        let row = f.wait(promise);
        let (ok, failed) = split(&mut f);
        f.at = ok;
        let key = key_of(&mut f, row);
        let again = f.call(import("./auth", "read", &[]), SiteKind::Call, "read", &[]);
        let (back, done) = (f.b.block(), f.b.block());
        f.branch(again, back, done);
        f.at = back;
        let keep = copy(&mut f, if mode == "key" { key } else { row });
        assign(&mut f, saved, keep);
        f.end(Terminator::Goto(header));
        if mode == "failed" {
            f.b.terminate(done, Terminator::Return(None));
            f.at = failed;
        } else {
            f.b.terminate(failed, Terminator::Return(None));
            f.at = done;
            let target = match mode {
                "saved" | "reverse" => saved,
                "alias" => f.wait(promise),
                _ => row,
            };
            let alias = copy(&mut f, target);
            f.write(alias, if mode == "other" { "name" } else { "id" }, w);
        }
        let subject = match mode {
            "current" | "reverse" | "alias" => row,
            "reawait" => f.wait(promise),
            _ => saved,
        };
        let id = if mode == "key" {
            subject
        } else {
            key_of(&mut f, subject)
        };
        f.guard("admin", &[u, id]);
        save_call(&mut f, id);
        let r = check(&f.finish(), &rules);
        let dm = r.dm.as_ref().unwrap();
        assert!(r.must_proved && !dm.definitely_missing());
        if matches!(mode, "current" | "saved" | "alias" | "reawait") {
            // The price: the key of the row was written before the check, so it is no
            // stored key any more, under each of these names.
            withheld(&r, UnknownCause::UnboundResource);
            assert!(dm.taints.is_empty());
        } else {
            unknown(&r, UnknownCause::UnboundResource);
            assert_eq!(dm.taints.len(), 1);
            assert_eq!(dm.taints.first().unwrap().at, location(120, 5));
        }
    }
}

#[test]
fn projected_context_uses_the_selected_field_and_its_epoch() {
    for kind in ["throws", "async_throws"] {
        for mode in [
            "same",
            "different",
            "replaced",
            "sibling",
            "departed",
            "nested",
            "nested_other",
        ] {
            let (mut f, u, w) = basic();
            let other = f.b.param("other");
            let key = f.b.local("key");
            let saved = f.b.local("saved");
            assign(&mut f, key, w);
            assign(&mut f, saved, if mode == "departed" { w } else { other });
            let header = f.b.block();
            f.end(Terminator::Goto(header));
            f.at = header;
            let nested = mode.starts_with("nested");
            let pick = if nested { key_of(&mut f, key) } else { key };
            let value = f.b.temp();
            f.push(Instr::FieldRead {
                dst: value,
                obj: Local(pick),
                field: Field::new(if mode == "different" { "name" } else { "id" }),
            });
            let p = f.guard("lookup", &[u, value]);
            let (back, err) = split(&mut f);
            f.at = back;
            if kind == "async_throws" {
                f.wait(p);
                take(&mut f, true);
            }
            if matches!(mode, "replaced" | "sibling") {
                f.write(key, if mode == "sibling" { "name" } else { "id" }, u);
            }
            if mode == "departed" {
                assign(&mut f, saved, other);
            } else {
                let old = copy(&mut f, saved);
                assign(&mut f, saved, key);
                assign(&mut f, key, old);
            }
            f.end(Terminator::Goto(header));
            f.at = err;
            let saved = if nested {
                let inner = f.b.temp();
                f.push(Instr::FieldRead {
                    dst: inner,
                    obj: Local(saved),
                    field: Field::new(if mode == "nested" { "id" } else { "name" }),
                });
                inner
            } else {
                saved
            };
            key_of(&mut f, saved);
            f.guard("admin", &[u, saved]);
            save_call(&mut f, saved);
            let f = f.finish();
            let mut sink = descriptor(&f);
            sink.resource = Resource::Argument {
                index: 0,
                field: Some("id".into()),
            };
            let r = checked(&f, &lookup_policy(kind, true), &sink);
            let dm = r.dm.as_ref().unwrap();
            assert!(r.must_proved && !dm.definitely_missing());
            if matches!(mode, "same" | "sibling" | "nested") {
                unknown(&r, UnknownCause::ContextUnsupported);
                assert_eq!(dm.taints.len(), 1);
                assert_eq!(
                    dm.taints.first().unwrap().at,
                    location(if nested { 122 } else { 121 }, 5)
                );
            } else {
                let cause = if mode == "nested_other" {
                    UnknownCause::UnboundResource
                } else {
                    UnknownCause::MayMutation
                };
                withheld(&r, cause);
                assert!(dm.taints.is_empty());
            }
        }
    }
}

#[test]
fn only_a_write_through_the_guarded_invocation_kills_its_permission() {
    let rules = format!("{}{CALLS}", triggers("\"field_write\""));
    for prior in [false, true] {
        for mode in [
            "current",
            "saved",
            "reawait",
            "independent",
            "independent parameter",
            "none",
            "unguarded",
        ] {
            let (mut f, u, w) = basic();
            let other = f.b.param("other");
            let fallback = f.b.param("fallback");
            let independent = object(&mut f, "independent", mode != "independent");
            let request = f.b.local("request");
            let saved = f.b.local("saved");
            assign(&mut f, request, w);
            assign(&mut f, saved, fallback);
            if mode == "unguarded" {
                f.guard("admin", &[u, fallback]);
            }
            let header = f.b.block();
            f.end(Terminator::Goto(header));
            f.at = header;
            let p = fetch(&mut f, &[request]);
            take(&mut f, true);
            let row = f.wait(p);
            take(&mut f, true);
            let again = f.call(import("./auth", "read", &[]), SiteKind::Call, "read", &[]);
            let (retry, leave) = (f.b.block(), f.b.block());
            f.branch(again, retry, leave);
            f.at = retry;
            assign(&mut f, saved, row);
            assign(&mut f, request, other);
            f.end(Terminator::Goto(header));
            f.at = leave;
            let guard = if prior { saved } else { row };
            let target = match mode {
                "saved" => saved,
                "independent" | "independent parameter" => independent,
                "reawait" => f.wait(p),
                _ => row,
            };
            f.guard("admin", &[u, guard]);
            if !matches!(mode, "none" | "unguarded") {
                f.write(target, "id", w);
            }
            let subject = if mode == "unguarded" {
                if prior { row } else { saved }
            } else {
                guard
            };
            save_call(&mut f, subject);
            let r = check(&f.finish(), &rules);
            let dm = r.dm.as_ref().unwrap();
            if mode == "independent parameter" {
                // It may be the row a promise already held, so nothing is known.
                unknown(&r, UnknownCause::UnsupportedConstruct);
            } else if mode == "unguarded" {
                let steps = candidate(&r);
                assert!(steps.last().unwrap().note.starts_with("no derivation for "));
                assert!(!steps.iter().any(|s| s.note.contains("invalidated")));
            } else if mode == "independent" {
                // The price: no write of a named object may stand between.
                withheld(&r, UnknownCause::MayMutation);
            } else if mode == "none" && prior {
                // The price: before the first round it is an object of the caller.
                withheld(&r, UnknownCause::UnboundResource);
            } else if mode == "none" {
                proof(&r);
            } else if prior == (mode == "saved") {
                let steps = candidate(&r);
                let last = steps.last().unwrap();
                assert_eq!(
                    last.at,
                    location(if mode == "reawait" { 242 } else { 241 }, 5)
                );
                assert!(
                    last.note
                        .starts_with("field write to id invalidated the permission")
                );
            } else {
                unknown(&r, UnknownCause::UnsupportedConstruct);
                assert!(!dm.definitely_missing());
            }
        }
    }
}

fn retry_projection_write(kind: &str, reverse: bool, shift: bool, base: &str, write: &str) {
    fn item(f: &mut Body, obj: LocalId) -> LocalId {
        let dst = f.b.temp();
        f.push(Instr::FieldRead {
            dst,
            obj: Local(obj),
            field: Field::new("item"),
        });
        dst
    }

    let (mut f, u, w) = basic();
    let other = f.b.param("other");
    let third = f.b.param("third");
    let key = f.b.local("key");
    let saved = f.b.local("saved");
    assign(&mut f, key, w);
    assign(&mut f, saved, other);
    let header = f.b.block();
    f.end(Terminator::Goto(header));
    f.at = header;
    let nested = write != "direct";
    let source = if base == "fixed" { saved } else { key };
    let picked = if nested { item(&mut f, source) } else { source };
    let value = key_of(&mut f, picked);
    if base == "before" {
        // A saved read may already be stale when passed to the guard.
        if write == "parent" {
            f.write(key, "item", third);
        } else {
            f.write(picked, "id", third);
        }
    }
    let p = f.guard("lookup", &[u, value]);
    let (a, b) = (f.b.block(), f.b.block());
    let (normal, unwind) = if reverse { (b, a) } else { (a, b) };
    f.end(Terminator::Completion { normal, unwind });
    f.at = normal;
    if kind == "async_throws" {
        if base == "pending" {
            f.write(picked, "id", third);
        }
        let alias = copy(&mut f, p);
        f.wait(alias);
        take(&mut f, true);
    }
    if base != "fixed" {
        let prior = copy(&mut f, saved);
        assign(&mut f, saved, key);
        assign(&mut f, key, if shift { third } else { prior });
    }
    f.end(Terminator::Goto(header));

    f.at = unwind;
    let target = match base {
        "key" => Some(key),
        "initial" => Some(w),
        "saved" => Some(saved),
        "before" | "pending" | "captured" | "fixed" => None,
        _ => unreachable!(),
    };
    if let Some(target) = target {
        let target = copy(&mut f, target);
        match write {
            "direct" => f.write(target, "id", third),
            "parent" => f.write(target, "item", third),
            "sibling" => f.write(target, "sibling", third),
            "leaf" => {
                let child = item(&mut f, target);
                f.write(child, "id", third);
            }
            _ => unreachable!(),
        }
    }
    let mut subject = if nested { item(&mut f, saved) } else { saved };
    if matches!(base, "captured" | "fixed") {
        subject = copy(&mut f, subject);
        f.write(saved, "item", third);
        match write {
            "parent" => {}
            "leaf" => f.write(subject, "id", third),
            "refresh" => subject = item(&mut f, saved),
            "fresh_write" => {
                let fresh = item(&mut f, saved);
                f.write(fresh, "id", u);
            }
            _ => unreachable!(),
        }
    }
    key_of(&mut f, subject);
    f.guard("admin", &[u, subject]);
    save_call(&mut f, subject);
    let f = f.finish();
    let mut sink = descriptor(&f);
    sink.resource = Resource::Argument {
        index: 0,
        field: Some("id".into()),
    };
    let r = checked(&f, &lookup_policy(kind, true), &sink);
    let dm = r.dm.as_ref().unwrap();
    assert!(r.must_proved && !dm.definitely_missing());
    if matches!(base, "key" | "initial")
        || write == "sibling"
        || (matches!(base, "captured" | "fixed") && matches!(write, "parent" | "fresh_write"))
    {
        // After one success the current key can differ from saved.
        // After two successes even the initial key can differ from saved.
        unknown(&r, UnknownCause::ContextUnsupported);
        assert_eq!(dm.taints.len(), 1);
        let cause = dm.taints.first().unwrap();
        assert_eq!(cause.cause, UnknownCause::ContextUnsupported);
        assert_eq!(cause.at, location(if nested { 122 } else { 121 }, 5));
        assert_eq!(cause.site.as_ref().unwrap().callee_hint(), "lookup");
        assert!(cause.reached.is_empty());
    } else {
        let cause =
            if write == "refresh" || (matches!(base, "saved" | "before") && write != "direct") {
                UnknownCause::UnboundResource
            } else {
                UnknownCause::MayMutation
            };
        withheld(&r, cause);
        assert!(dm.taints.is_empty());
    }
}

#[test]
fn possible_field_write_keeps_context_until_the_selected_value_is_replaced() {
    for kind in ["throws", "async_throws"] {
        for reverse in [false, true] {
            for shift in [false, true] {
                for base in ["key", "initial", "saved", "before"] {
                    retry_projection_write(kind, reverse, shift, base, "direct");
                }
                if kind == "async_throws" {
                    retry_projection_write(kind, reverse, shift, "pending", "direct");
                }
            }
        }
    }
}

#[test]
fn nested_field_context_follows_the_selected_leaf_and_its_parent() {
    for kind in ["throws", "async_throws"] {
        for reverse in [false, true] {
            for shift in [false, true] {
                for base in ["key", "initial", "saved", "before"] {
                    for write in ["parent", "leaf"] {
                        retry_projection_write(kind, reverse, shift, base, write);
                    }
                }
                retry_projection_write(kind, reverse, shift, "saved", "sibling");
                for write in ["parent", "leaf", "refresh", "fresh_write"] {
                    retry_projection_write(kind, reverse, shift, "captured", write);
                }
            }
        }
    }
}

#[test]
fn captured_and_refreshed_children_of_a_fixed_base_stay_distinct() {
    for kind in ["throws", "async_throws"] {
        for reverse in [false, true] {
            for write in ["parent", "leaf", "refresh", "fresh_write"] {
                retry_projection_write(kind, reverse, false, "fixed", write);
            }
        }
    }
}

#[test]
fn a_captured_child_keeps_its_own_history_across_a_parent_store() {
    fn item(f: &mut Body, obj: LocalId) -> LocalId {
        let dst = f.b.temp();
        f.push(Instr::FieldRead {
            dst,
            obj: Local(obj),
            field: Field::new("item"),
        });
        dst
    }

    for kind in ["throws", "async_throws"] {
        for reverse in [false, true] {
            for source in ["receiver", "allocation", "joined", "fresh"] {
                for mode in ["copy", "fresh_write", "leaf", "refresh"] {
                    let (mut f, u, w) = basic();
                    let other = f.b.param("other");
                    let replacement = f.b.param("replacement");
                    let root = f.b.local("root");
                    match source {
                        "receiver" => f.push(Instr::Assign {
                            dst: root,
                            src: Operand::This,
                        }),
                        "allocation" => {
                            f.push(Instr::Alloc {
                                dst: root,
                                kind: AllocKind::Object,
                            });
                            f.write(root, "item", other);
                        }
                        "joined" => {
                            let cond = f.b.param("choose");
                            let (a, b, join) = (f.b.block(), f.b.block(), f.b.block());
                            f.branch(cond, a, b);
                            for (block, value) in [(a, w), (b, other)] {
                                f.at = block;
                                assign(&mut f, root, value);
                                f.end(Terminator::Goto(join));
                            }
                            f.at = join;
                        }
                        "fresh" => {}
                        _ => unreachable!(),
                    }
                    let header = f.b.block();
                    f.end(Terminator::Goto(header));
                    f.at = header;
                    if source == "fresh" {
                        // An allocation on each visit gets a different child.
                        let child = f.b.temp();
                        f.push(Instr::Alloc {
                            dst: child,
                            kind: AllocKind::Object,
                        });
                        f.push(Instr::Alloc {
                            dst: root,
                            kind: AllocKind::Object,
                        });
                        f.write(root, "item", child);
                    }
                    let picked = item(&mut f, root);
                    let value = key_of(&mut f, picked);
                    let p = f.guard("lookup", &[u, value]);
                    let (a, b) = (f.b.block(), f.b.block());
                    let (normal, unwind) = if reverse { (b, a) } else { (a, b) };
                    f.end(Terminator::Completion { normal, unwind });
                    f.at = normal;
                    if kind == "async_throws" {
                        let saved = copy(&mut f, p);
                        f.wait(saved);
                        take(&mut f, true);
                    }
                    f.end(Terminator::Goto(header));

                    f.at = unwind;
                    let child = item(&mut f, root);
                    let old = copy(&mut f, child);
                    f.write(root, "item", replacement);
                    let new = item(&mut f, root);
                    if mode == "fresh_write" {
                        f.write(new, "id", u);
                    } else if mode == "leaf" {
                        f.write(old, "id", u);
                    }
                    let subject = if mode == "refresh" { new } else { old };
                    key_of(&mut f, subject);
                    f.guard("admin", &[u, subject]);
                    save_call(&mut f, subject);
                    let f = f.finish();
                    let mut sink = descriptor(&f);
                    sink.resource = Resource::Argument {
                        index: 0,
                        field: Some("id".into()),
                    };
                    let r = checked(&f, &lookup_policy(kind, true), &sink);
                    let dm = r.dm.as_ref().unwrap();
                    assert!(r.must_proved && !dm.definitely_missing());
                    if source != "fresh" && matches!(mode, "copy" | "fresh_write") {
                        unknown(&r, UnknownCause::ContextUnsupported);
                        assert_eq!(dm.taints.len(), 1);
                        let cause = dm.taints.first().unwrap();
                        assert_eq!(
                            cause.at,
                            location(if source == "joined" { 182 } else { 122 }, 5)
                        );
                        assert_eq!(cause.site.as_ref().unwrap().callee_hint(), "lookup");
                        assert!(cause.reached.is_empty());
                    } else {
                        let cause = if mode == "refresh" {
                            UnknownCause::UnboundResource
                        } else {
                            UnknownCause::MayMutation
                        };
                        withheld(&r, cause);
                        assert!(dm.taints.is_empty());
                    }
                }
            }
        }
    }
}

#[test]
fn a_possible_escape_does_not_replace_a_captured_child() {
    fn item(f: &mut Body, obj: LocalId) -> LocalId {
        let dst = f.b.temp();
        f.push(Instr::FieldRead {
            dst,
            obj: Local(obj),
            field: Field::new("item"),
        });
        dst
    }

    for kind in ["throws", "async_throws"] {
        for reverse in [false, true] {
            for joined in [false, true] {
                for mode in [
                    "copy",
                    "fresh_write",
                    "leaf",
                    "refresh",
                    "unrelated",
                    "pending",
                ] {
                    if mode == "pending" && kind == "throws" {
                        continue;
                    }
                    let (mut f, user, first) = basic();
                    let second = f.b.param("second");
                    let third = f.b.param("third");
                    let select = f.b.param("select");
                    let root = f.b.local("root");
                    let bucket = f.b.temp();
                    f.push(Instr::Alloc {
                        dst: bucket,
                        kind: AllocKind::Object,
                    });
                    if joined {
                        f.write(bucket, "x", first);
                    }
                    let (a, b, join) = (f.b.block(), f.b.block(), f.b.block());
                    f.branch(select, a, b);
                    f.at = a;
                    if !joined {
                        f.write(bucket, "x", first);
                    }
                    assign(&mut f, root, first);
                    f.end(Terminator::Goto(join));
                    f.at = b;
                    assign(&mut f, root, if joined { second } else { first });
                    f.end(Terminator::Goto(join));
                    f.at = join;
                    let header = f.b.block();
                    f.end(Terminator::Goto(header));
                    f.at = header;
                    let source = if mode == "unrelated" { third } else { root };
                    let picked = item(&mut f, source);
                    let id = key_of(&mut f, picked);
                    let promise = f.guard("lookup", &[user, id]);
                    let (x, y) = (f.b.block(), f.b.block());
                    let (normal, unwind) = if reverse { (y, x) } else { (x, y) };
                    f.end(Terminator::Completion { normal, unwind });
                    f.at = normal;
                    if kind == "async_throws" && mode != "pending" {
                        f.wait(promise);
                        take(&mut f, true);
                    }
                    f.end(Terminator::Goto(header));

                    f.at = unwind;
                    let old = item(&mut f, root);
                    f.write(root, "item", third);
                    let fresh = item(&mut f, root);
                    if mode == "fresh_write" {
                        f.write(fresh, "id", user);
                    } else if mode == "leaf" {
                        f.write(old, "id", user);
                    }
                    let subject = if mode == "refresh" { fresh } else { old };
                    key_of(&mut f, subject);
                    f.guard("admin", &[user, subject]);
                    save_call(&mut f, subject);
                    let f = f.finish();
                    let mut sink = descriptor(&f);
                    sink.resource = Resource::Argument {
                        index: 0,
                        field: Some("id".into()),
                    };
                    let r = checked(&f, &lookup_policy(kind, true), &sink);
                    let dm = r.dm.as_ref().unwrap();
                    assert!(r.must_proved && !dm.definitely_missing());
                    if matches!(mode, "copy" | "fresh_write") {
                        unknown(&r, UnknownCause::ContextUnsupported);
                        assert_eq!(dm.taints.len(), 1);
                        let cause = dm.taints.first().unwrap();
                        assert_eq!(cause.at, location(182, 5));
                        assert_eq!(cause.site.as_ref().unwrap().callee_hint(), "lookup");
                        assert!(cause.reached.is_empty());
                    } else {
                        let cause = if mode == "refresh" {
                            UnknownCause::UnboundResource
                        } else {
                            UnknownCause::MayMutation
                        };
                        withheld(&r, cause);
                        assert!(dm.taints.is_empty());
                    }
                }
            }
        }
    }
}

#[test]
fn region_keeps_each_completed_intervals_invalidation() {
    let text = triggers("\"await\"");
    for reverse in [false, true] {
        for compact in [false, true] {
            let (mut f, u, w) = loaded();
            let mut targets = [f.b.block(), f.b.block()];
            if reverse {
                targets.reverse();
            }
            let [normal, unwind] = targets;
            f.b.terminate(unwind, Terminator::Throw(Operand::This));
            f.guard("admin", &[u, w]);
            f.wait(w);
            if !compact {
                let next = f.b.block();
                f.end(Terminator::Completion {
                    normal: next,
                    unwind,
                });
                f.at = next;
            }
            f.guard("admin", &[u, w]);
            f.wait(w);
            f.end(if compact {
                Terminator::Region {
                    marks: vec![3, 5],
                    normal,
                    unwind,
                }
            } else {
                Terminator::Completion { normal, unwind }
            });
            f.at = normal;
            save_call(&mut f, w);
            let f = f.finish();
            let result = check(&f, &text);
            let second = if compact { 103 } else { 161 };
            let kill = "await invalidated the permission for ws#0";
            missing(
                &result,
                &[
                    (101, 5, kill),
                    (101, 5, "completion normal"),
                    (second, 5, kill),
                    (second, 5, "completion normal"),
                ],
            );
            let stable = check(&f, ADMIN);
            // The price: a second check and two waits stand between.
            withheld_from(&f, ADMIN, &stable, &[(100, 0), (second - 1, 1)]);
        }
    }
}

/// What runs before the row is loaded. The tests of this file ask what of a permission is
/// left after such a history, and there something always stands between the check and the
/// statement, which costs the proof.
const HISTORIES: [&str; 14] = [
    "retry until failure",
    "retry with a saved key",
    "retry of a promise",
    "retry under a context",
    "two failures meet",
    "rejected promise",
    "second wait for a load",
    "copy of a row",
    "copy of a written row",
    "written row of another table",
    "load under a context",
    "merge of two rows",
    "child of a changed parent",
    "short circuit",
];

fn history(f: &mut Body, u: LocalId, mode: &str) {
    let key = f.b.param("key");
    let other = f.b.param("other_key");
    match mode {
        "retry until failure"
        | "retry with a saved key"
        | "retry of a promise"
        | "retry under a context" => {
            let current = f.b.local("current");
            let saved = f.b.local("saved");
            assign(f, current, key);
            assign(f, saved, other);
            let header = f.b.block();
            f.end(Terminator::Goto(header));
            f.at = header;
            let context = mode == "retry under a context";
            let p = if context {
                f.guard("lookup", &[other, current])
            } else {
                f.guard("later", &[u, current])
            };
            let (back, err) = split(f);
            f.at = back;
            if mode == "retry of a promise" {
                f.wait(p);
                take(f, true);
            }
            if mode != "retry until failure" {
                let old = copy(f, saved);
                assign(f, saved, current);
                assign(f, current, old);
            }
            f.end(Terminator::Goto(header));
            f.at = err;
        }
        "two failures meet" => {
            let (handler, next, done) = (f.b.block(), f.b.block(), f.b.block());
            f.guard("admin", &[u, key]);
            f.end(Terminator::Completion {
                normal: next,
                unwind: handler,
            });
            f.at = next;
            observe(f, "read", &[key]);
            f.end(Terminator::Completion {
                normal: done,
                unwind: handler,
            });
            f.b.terminate(done, Terminator::Return(None));
            f.at = handler;
        }
        "rejected promise" => {
            let p = f.guard("later", &[u, key]);
            f.wait(p);
            take(f, false);
        }
        "second wait for a load" => {
            let p = fetch(f, &[key]);
            f.wait(p);
            take(f, true);
            f.wait(p);
            take(f, true);
        }
        "copy of a row" | "copy of a written row" => {
            let p = fetch(f, &[key]);
            let row = f.wait(p);
            take(f, true);
            let old = copy(f, row);
            if mode == "copy of a written row" {
                f.write(old, "name", other);
            }
        }
        "written row of another table" | "load under a context" => {
            let context = mode == "load under a context";
            let name = if context { "regional" } else { "findNote" };
            let given: &[_] = if context { &[] } else { &[key] };
            let p = f.call(import("./db", name, &[]), SiteKind::Call, name, given);
            let row = f.wait(p);
            take(f, true);
            if !context {
                f.write(row, "name", other);
            }
        }
        "merge of two rows" => {
            let (p, q) = (fetch(f, &[key]), fetch(f, &[other]));
            let (a, b) = (f.wait(p), f.wait(q));
            choose(f, a, b);
        }
        "child of a changed parent" => {
            let root = object(f, "root", false);
            f.write(root, "item", key);
            let old = key_of(f, root);
            f.write(root, "item", other);
            f.write(root, "id", old);
        }
        "short circuit" => {
            let (more, join) = (f.b.block(), f.b.block());
            f.branch(key, join, more);
            f.at = more;
            f.guard("admin", &[u, other]);
            f.end(Terminator::Goto(join));
            f.at = join;
        }
        _ => unreachable!("{mode}"),
    }
}

/// The proving sister of the prices in this file: a row that is loaded and checked after the
/// history. Its harmful twins have the same history.
#[test]
fn a_row_loaded_and_checked_after_a_history_proves_and_its_twins_do_not() {
    let rules = format!("{}{CALLS}{BEFORE}", lookup_policy("throws", true));
    let mut wrong = Vec::new();
    for mode in HISTORIES {
        for end in [
            "right",
            "no check",
            "other row",
            "other user",
            "check before the load",
        ] {
            let (mut f, u, _) = basic();
            let (id, second) = (f.b.param("id"), f.b.param("second"));
            history(&mut f, u, mode);
            let stranger = f.b.param("stranger");
            let decoy = f.row("decoy", second);
            if end == "check before the load" {
                f.guard("admin", &[u, decoy]);
            }
            let row = f.row("row", id);
            match end {
                "right" => f.guard("admin", &[u, row]),
                "other row" => f.guard("admin", &[u, decoy]),
                "other user" => f.guard("admin", &[stranger, row]),
                _ => row,
            };
            save_call(&mut f, row);
            let r = check(&f.finish(), &rules);
            if mode == "copy of a written row" && end == "right" {
                // The price: a loader of the same table may return the written object again.
                withheld(&r, UnknownCause::UnboundResource);
                continue;
            }
            if mode == "retry under a context" && end == "right" {
                // The price: an unknown call that gets one object of the caller may reach the user.
                proof_but_for_the_user(&r);
                continue;
            }
            assert_eq!(r.must_proved, end == "right", "{mode}, {end}");
            let state = if end == "right" {
                ResolvedClass::EstablishedUnderModel
            } else {
                ResolvedClass::StaticCandidate
            };
            if r.task.state != TaskState::Resolved(state) {
                wrong.push((mode, end, r.task.state));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// What only [`history`] calls.
const BEFORE: &str = r#"
[[loader]]
callee = { import = "./db", name = "findNote" }
returns_row = { table = "notes", key_arg = 0 }
[[loader]]
callee = { import = "./db", name = "regional" }
returns_row = { table = "notes", key_arg = 0 }
context = ["region"]
[[guard]]
callee = { import = "./auth", name = "later" }
kind = "async_throws"
establishes = { pred = "Admin", args = ["arg:0","arg:1"] }
"#;

#[path = "region.rs"]
mod region;
