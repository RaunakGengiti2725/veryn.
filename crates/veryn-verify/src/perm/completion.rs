//! Exercise delayed state that a public verdict cannot distinguish.
use super::*;
use veryn_core::id::{RepoPath, SemanticKey, SiteKind};
use veryn_core::ir::{AllocKind, FunctionBuilder, Operand::Local};

#[test]
fn rejection_of_a_swapping_phi_retires_possible_or_selected_sources() {
    let file = RepoPath::new("loop.ts").unwrap();
    let key = SemanticKey::new(file.clone(), "run", 0).unwrap();
    let site = SiteKey::new(key.clone(), SiteKind::Guard, "admin", 0);
    let mut b = FunctionBuilder::new(key);
    let entry = b.entry();
    let (header, back, handler) = (b.block(), b.block(), b.block());
    let params = [b.param("p"), b.param("q"), b.param("r")];
    let (first, other, temp, result) = (b.local("first"), b.local("other"), b.temp(), b.temp());
    for (block, dst, src) in [
        (entry, first, params[0]),
        (entry, other, params[1]),
        (back, temp, first),
        (back, first, other),
        (back, other, temp),
    ] {
        b.push(
            block,
            Instr::Assign {
                dst,
                src: Local(src),
            },
        );
    }
    b.terminate(entry, Terminator::Goto(header));
    b.push(
        header,
        Instr::Await {
            dst: result,
            src: Local(first),
        },
    );
    b.terminate(
        header,
        Terminator::Completion {
            normal: back,
            unwind: handler,
        },
    );
    b.terminate(back, Terminator::Goto(header));
    let retained = b.temp();
    b.push(
        handler,
        Instr::Alloc {
            dst: retained,
            kind: AllocKind::Array(params.map(Local).to_vec()),
        },
    );
    b.terminate(handler, Terminator::Return(Some(Local(retained))));
    let f = b.finish().unwrap();
    let policy = crate::policy::parse("schema_version = 0").unwrap();
    let a = must::analyze(&f, &policy, crate::budget::Budget::default()).unwrap();
    let vn = &a.values;
    let [p, q, r] = [0, 1, 2].map(|i| vn.param(i).unwrap());
    let at = InstrRef {
        block: header,
        index: 0,
    };
    let selected = vn.read(Point::Instr(at), first).unwrap();
    let opposite = vn.block(header).unwrap().entry[other.index()];
    assert_eq!(vn.value_key(selected), Some(&ValueKey::Phi(header, first)));
    assert_eq!(vn.value_key(opposite), Some(&ValueKey::Phi(header, other)));
    let goal = Goal {
        principal: p,
        resource: r,
        candidates: BTreeSet::from([r]),
        action: "update",
        read: (at, None),
    };
    let fact = FactKey {
        predicate: PredicateKind::Allowed,
        args: vec![
            Argument::Value(p),
            Argument::Const("update".into()),
            Argument::Value(r),
        ],
    };
    let facts = Facts::from([(
        fact,
        BTreeMap::from([(OriginKey::Guard(site.clone()), BTreeSet::new())]),
    )]);
    let transfer = Transfer {
        vn,
        calls: CallModel::new(&policy),
        closure: Closure::new(&policy),
    };
    let note = Taint {
        cause: UnknownCause::MayMutation,
        at: Location::new(file, 1.try_into().unwrap(), 1.try_into().unwrap()),
        site: Some(site.clone()),
        reached: BTreeSet::new(),
    };
    let usage = GuardUse {
        at,
        site,
        cause: UnknownCause::ContextUnsupported,
        scopes: BTreeSet::from([None]),
        equality: false,
    };
    for when in [When::Await, When::AwaitThenBranch] {
        let mut flow = Flow::default();
        for id in [p, q, r] {
            flow.pending.insert((id, when), facts.clone());
            flow.loaders.insert(id);
        }
        let edges = transfer.edges(header, f.block(header).unwrap(), &a.loaders, flow.clone());
        assert_eq!((edges[0].0, edges[1].0), (back, handler));
        assert_eq!(edges[0].1, flow);
        assert_eq!(edges[1].1.loaders, BTreeSet::from([r]));
        assert_eq!(
            edges[1].1.pending,
            Pending::from([((r, when), facts.clone())])
        );
        assert!(edges[1].1.state.facts.is_empty());

        let mut path = Path {
            pending: flow.pending,
            ..Path::default()
        };
        let mut history = History::default();
        history.active.insert((None, note.clone()));
        for id in [p, q, r] {
            path.dependencies.insert((id, when), usage.clone());
            history
                .deferred
                .insert((id, when), BTreeSet::from([note.clone()]));
        }
        for (from, chosen, kept) in [(entry, p, q), (back, q, p), (back, p, q)] {
            path.enter(vn, &goal, header, Some(from), None, &mut history)
                .unwrap();
            assert_eq!(path.result(selected), chosen);
            assert_eq!(path.result(opposite), kept);
            for context_only in [false, true] {
                let mut rejected = path.clone();
                let mut causes = history.clone();
                if context_only {
                    rejected.pending.remove(&(chosen, when));
                    causes.deferred.remove(&(chosen, when));
                }
                rejected.reject(&mut causes, selected);
                let expected = BTreeSet::from([(kept, when), (r, when)]);
                assert_eq!(
                    rejected.pending.keys().copied().collect::<BTreeSet<_>>(),
                    expected
                );
                assert_eq!(
                    rejected
                        .dependencies
                        .keys()
                        .copied()
                        .collect::<BTreeSet<_>>(),
                    expected
                );
                assert_eq!(
                    causes.deferred.keys().copied().collect::<BTreeSet<_>>(),
                    expected
                );
                assert_eq!(causes.active, history.active);
            }
        }

        // Two names for one promise remain one delayed use. Once only
        // the saved name survives, reusing the producing site cannot erase it.
        let mut saved = Path::default();
        let mut notes = History::default();
        saved.dependencies.insert((p, when), usage.clone());
        saved.pending.insert((p, when), facts.clone());
        notes
            .deferred
            .insert((p, when), BTreeSet::from([note.clone()]));
        saved.carry(
            &[selected, opposite],
            &BTreeMap::from([(selected, p), (opposite, p)]),
            &mut notes,
        );
        assert_eq!(saved.result(selected), saved.result(opposite));
        assert_eq!(saved.pending.len(), 1);
        assert_eq!(saved.dependencies.len(), 1);
        assert_eq!(notes.deferred.len(), 1);
        saved.redefine(vn, p);
        assert_eq!(saved.dependencies[&(saved.result(selected), when)], usage);
        saved.reject(&mut notes, opposite);
        assert!(
            saved.dependencies.is_empty() && saved.pending.is_empty() && notes.deferred.is_empty()
        );
    }
}

// Measure DM directly. Its own smaller transfer limit would otherwise
// be hidden behind the whole-function MUST budget in the public check.
#[test]
fn region_charges_only_prefixes_that_can_reach_the_observation() {
    use crate::budget::Budget;
    use crate::perm::compile::Sink;
    use crate::policy::ParamRole;
    use veryn_core::id::ContentDigest;
    for reverse in [false, true] {
        for (shape, n) in [8, 9, 64]
            .into_iter()
            .flat_map(|n| ["linear", "split", "compact"].map(|s| (s, n)))
            .chain([("before", 3), ("after", 3)])
        {
            let key = SemanticKey::new(RepoPath::new("calls.ts").unwrap(), "f", 0).unwrap();
            let mut b = FunctionBuilder::new(key.clone());
            let mut at = b.entry();
            b.param("user");
            let w = b.param("ws");
            let retry = matches!(shape, "before" | "after");
            let sink_index = if shape == "before" { 1 } else { n };
            let mut targets: Vec<_> = (0..match shape {
                "linear" => 0,
                "split" => n + 1,
                _ => 2,
            })
                .map(|_| b.block())
                .collect();
            if reverse {
                targets.reverse();
            }
            let mut index = 0;
            let mut observed = None;
            for i in 0..=if retry { n + 5 } else { n } {
                let site = SiteKey::new(
                    key.clone(),
                    if i == sink_index {
                        SiteKind::Sink
                    } else {
                        SiteKind::Call
                    },
                    "read",
                    i as u32,
                );
                if i == sink_index {
                    observed = Some(Sink {
                        at: InstrRef { block: at, index },
                        site: site.clone(),
                        principal: ParamRole {
                            index: 0,
                            field: None,
                        },
                        resource: Resource::Argument {
                            index: 0,
                            field: None,
                        },
                        action: "update".into(),
                    });
                }
                let dst = b.temp();
                b.push(
                    at,
                    Instr::Call {
                        dst,
                        site,
                        callee: Callee::Import {
                            specifier: "./ops".into(),
                            imported_name: "read".into(),
                            member_path: vec![],
                        },
                        args: vec![Local(w)],
                    },
                );
                index += 1;
                if shape == "split" && i < n {
                    let normal = targets[i];
                    b.terminate(
                        at,
                        Terminator::Completion {
                            normal,
                            unwind: targets[n],
                        },
                    );
                    at = normal;
                    index = 0;
                } else if shape == "compact" && i + 1 == n {
                    b.terminate(
                        at,
                        Terminator::Region {
                            marks: (0..n as u32).collect(),
                            normal: targets[0],
                            unwind: targets[1],
                        },
                    );
                    at = targets[0];
                    index = 0;
                }
            }
            if retry {
                b.terminate(
                    at,
                    Terminator::Region {
                        marks: vec![0, 2],
                        normal: targets[0],
                        unwind: targets[1],
                    },
                );
                b.terminate(targets[1], Terminator::Goto(at));
                at = targets[0];
            } else if let Some(&handler) = targets.last() {
                b.terminate(handler, Terminator::Return(None));
            }
            b.terminate(at, Terminator::Return(None));
            let f = b.finish().unwrap();
            let policy=crate::policy::parse("schema_version=0\n[[non_guard]]\ncallee={import=\"./ops\",name=\"read\"}\npure=true").unwrap();
            let a = must::analyze(&f, &policy, Budget::default()).unwrap();
            let sink = observed.unwrap();
            let cx = Context {
                function: &f,
                policy: &policy,
                sink: &sink,
                locations: &BTreeMap::new(),
                inputs: ContentDigest::snapshot("calls"),
            };
            let resource = a.values.param(1).unwrap();
            let goal = Goal {
                principal: a.values.param(0).unwrap(),
                resource,
                candidates: BTreeSet::from([resource]),
                action: &sink.action,
                read: (sink.at, Some(w)),
            };
            let run = |cost, cap| {
                solve(
                    &cx,
                    &a,
                    &goal,
                    Limits {
                        transfers: Budget {
                            max_transfers_per_fn: cost,
                        },
                        max_dm_states: cap,
                    },
                    &Omissions::default(),
                )
                .unwrap()
            };
            let cost = match shape {
                "linear" => n,
                "split" => 2 * n,
                "compact" => n + 1,
                _ => 4,
            };
            let outcome = run(cost, 1).unwrap();
            assert!(outcome.definitely_missing());
            assert_eq!((outcome.sink_states, outcome.max_states), (1, 1));
            for (limit, cap) in [(cost - 1, 1), (cost, 0)] {
                assert_eq!(run(limit, cap).unwrap_err(), UnknownCause::BudgetExceeded);
            }
            eprintln!("shape={shape} n={n} reverse={reverse} DM={cost} max=1 sink=1");
        }
    }
}
