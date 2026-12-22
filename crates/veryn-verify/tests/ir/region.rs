//! Compare shared regions to individual completion edges, retaining the
//! original source coordinates even when extra blocks change RPO labels.
use super::*;

fn targets(f: &mut Body, reverse: bool) -> [BlockId; 2] {
    let mut blocks = [f.b.block(), f.b.block()];
    if reverse {
        blocks.reverse();
    }
    blocks
}

fn reference(f: &FunctionIr) -> (FunctionIr, Locations, BTreeMap<InstrRef, InstrRef>) {
    let mut sources = BTreeMap::new();
    let mut b = FunctionBuilder::new(f.key().clone());
    for name in f.locals() {
        match name {
            LocalName::Source(name) => b.local(name),
            LocalName::Temp => b.temp(),
        };
    }
    for &id in f.params() {
        b.param_local(id);
    }
    for id in f.block_ids().skip(1) {
        assert_eq!(b.block(), id);
    }
    let original = coordinates(f);
    let mut map = Locations::new();
    for block in f.block_ids() {
        let body = f.block(block).unwrap();
        let mut at = block;
        let mut start = 0;
        for (i, instr) in body.instrs().iter().enumerate() {
            b.push(at, instr.clone());
            sources.insert(
                InstrRef {
                    block: at,
                    index: (i - start) as u32,
                },
                InstrRef {
                    block,
                    index: i as u32,
                },
            );
            map.insert(
                point(at, (i - start) as u32),
                original[&point(block, i as u32)].clone(),
            );
            if let Terminator::Region { normal, unwind, .. } = body.terminator()
                && body.completes(i)
            {
                let next = if i + 1 == body.instrs().len() {
                    *normal
                } else {
                    b.block()
                };
                b.terminate(
                    at,
                    Terminator::Completion {
                        normal: next,
                        unwind: *unwind,
                    },
                );
                map.insert(
                    Point::Terminator(at),
                    original[&point(block, i as u32)].clone(),
                );
                start = i + 1;
                at = next;
            }
        }
        let term = match body.terminator() {
            Terminator::Region { .. } if start == body.instrs().len() => continue,
            Terminator::Region { normal, .. } => Terminator::Goto(*normal),
            other => other.clone(),
        };
        b.terminate(at, term);
        map.insert(
            Point::Terminator(at),
            original[&Point::Terminator(block)].clone(),
        );
    }
    (b.finish().unwrap(), map, sources)
}

// Translate only entire phi labels for the same original block and local.
// In particular a field projection is not a phi, even if it starts with one.
struct Labels(BTreeMap<String, String>);

impl Labels {
    fn new(compact: &Analysis, split: &Analysis, sources: &BTreeMap<InstrRef, InstrRef>) -> Self {
        let mut labels = BTreeMap::new();
        for &block in compact.values.cfg().rpo() {
            for phi in &compact.values.block(block).unwrap().phis {
                let other = split
                    .values
                    .block(block)
                    .unwrap()
                    .phis
                    .iter()
                    .find(|p| p.local == phi.local)
                    .unwrap();
                let old = split.values.label(other.value);
                let new = compact.values.label(phi.value);
                assert!(labels.insert(old.to_owned(), new.to_owned()).is_none());
            }
        }
        // A split can also move a write to a new block. Require the
        // identical base definition, field and original write instruction.
        use veryn_verify::vn::Epoch;
        for (&old, &new) in sources {
            let Some(id) = split.values.instr(old).and_then(|v| v.def) else {
                continue;
            };
            let Some(ValueKey::Proj {
                base,
                field,
                epoch: Epoch::Write(write),
            }) = split.values.value_key(id)
            else {
                continue;
            };
            let ValueKey::Def(producer) = split.values.value_key(*base).unwrap() else {
                continue;
            };
            let original = compact.values.instr(new).unwrap().def.unwrap();
            let object = compact
                .values
                .lookup(&ValueKey::Def(sources[producer]))
                .unwrap();
            assert_eq!(
                compact.values.value_key(original),
                Some(&ValueKey::Proj {
                    base: object,
                    field: field.clone(),
                    epoch: Epoch::Write(sources[write])
                })
            );
            assert_eq!(split.values.label(*base), compact.values.label(object));
            labels.insert(
                split.values.label(id).to_owned(),
                compact.values.label(original).to_owned(),
            );
        }
        Self(labels)
    }
    fn label(&self, value: &str) -> String {
        self.0
            .get(value)
            .cloned()
            .unwrap_or_else(|| value.to_owned())
    }
    fn set(&self, values: &BTreeSet<String>) -> BTreeSet<String> {
        let mapped: BTreeSet<_> = values.iter().map(|v| self.label(v)).collect();
        assert_eq!(values.len(), mapped.len());
        mapped
    }
    fn note(&self, note: &str) -> String {
        if let Some((prefix, value)) = note.rsplit_once(" for ") {
            return format!("{prefix} for {}", self.label(value));
        }
        note.to_owned()
    }
}

#[test]
fn label_mapping_requires_whole_values_and_preserves_field_epochs() {
    let labels = Labels(BTreeMap::from([("phi(ws)@b3".into(), "phi(ws)@b2".into())]));
    for (old, new, valid) in [
        ("phi(ws)@b3", "phi(ws)@b2", true),
        ("phi(ws)@b3.id@0", "phi(ws)@b2.owner@0", false),
        ("phi(ws)@b3.id@0", "phi(ws)@b2.id@b1.2", false),
        ("phi(ws)@b30", "phi(ws)@b20", false),
        ("phi(x)@b3", "phi(ws)@b2", false),
    ] {
        assert_eq!(labels.label(old) == new, valid);
        assert_eq!(
            labels.note(&format!("no derivation for {old}")) == format!("no derivation for {new}"),
            valid
        );
        assert_eq!(
            labels.set(&BTreeSet::from([old.to_owned(), "other#0".into()]))
                == BTreeSet::from([new.to_owned(), "other#0".into()]),
            valid
        );
    }
}

fn paired(f: &FunctionIr, text: &str) -> Evaluation {
    paired_at(f, text, descriptor)
}

fn paired_at(f: &FunctionIr, text: &str, sink: fn(&FunctionIr) -> Sink) -> Evaluation {
    let compact = checked(f, text, &sink(f));
    let (split, map, sources) = reference(f);
    let policy = policy::parse(text).unwrap();
    let sink = sink(&split);
    let exact =
        compile::check_with_dm(&split, &policy, &sink, &map, inputs(), Limits::default()).unwrap();
    let regular =
        compile::check(&split, &policy, &sink, &map, inputs(), Limits::default()).unwrap();
    assert_eq!(regular.task, exact.task);
    assert_eq!(regular.must_proved, exact.must_proved);
    assert_eq!(compact.must_proved, exact.must_proved);
    assert_eq!(compact.task.state, exact.task.state, "{}", f.to_text());
    let a = compact.dm.as_ref().unwrap();
    let b = exact.dm.as_ref().unwrap();
    assert_eq!(a.definitely_missing(), b.definitely_missing());
    let labels = Labels::new(&run(f, text), &run(&split, text), &sources);
    let required = &exact.task.requirement;
    assert_eq!(
        compact.task.requirement.resource,
        required.resource.as_deref().map(|v| labels.label(v))
    );
    assert_eq!(
        compact.task.requirement.candidates,
        labels.set(&required.candidates)
    );
    assert_eq!(a.taints.len(), b.taints.len());
    let normalized = b
        .taints
        .iter()
        .cloned()
        .map(|mut t| {
            t.reached = labels.set(&t.reached);
            t
        })
        .collect();
    assert_eq!(a.taints, normalized);
    assert_eq!(body(&compact).fact_origins, body(&exact).fact_origins);
    assert_eq!(body(&compact).unknown_causes, body(&exact).unknown_causes);
    if a.definitely_missing() {
        let mut steps = candidate(&exact).to_vec();
        for step in &mut steps {
            step.note = labels.note(&step.note);
        }
        assert_eq!(candidate(&compact), steps, "{}", f.to_text());
    }
    compact
}

#[test]
fn regrant_and_uninterrupted_absence_have_distinct_histories() {
    for reverse in [false, true] {
        for renew in [false, true] {
            for n in [1, 2, 3, 8] {
                let (mut f, u, w) = basic();
                let [normal, unwind] = targets(&mut f, reverse);
                let mut marks = Vec::new();
                let mut expected = Vec::new();
                let mut i = 0;
                for j in 0..n {
                    if renew || j == 0 {
                        f.guard("admin", &[u, w]);
                        i += 1;
                        expected.push((100 + i, 5, "await invalidated the permission for ws#0"));
                    }
                    f.wait(w);
                    expected.push((100 + i, 5, "completion normal"));
                    marks.push(i);
                    i += 1;
                }
                f.end(Terminator::Region {
                    marks,
                    normal,
                    unwind,
                });
                f.b.terminate(unwind, Terminator::Throw(Operand::This));
                f.at = normal;
                save_call(&mut f, w);
                missing(&paired(&f.finish(), &triggers("\"await\"")), &expected);
            }
        }
    }
}

#[test]
fn only_the_later_failure_loses_the_grant_before_unwind() {
    for reverse in [false, true] {
        let (mut f, u, w) = loaded();
        let [normal, unwind] = targets(&mut f, reverse);
        f.guard("admin", &[u, w]);
        observe(&mut f, "read", &[w]);
        f.wait(w);
        f.guard("admin", &[u, w]);
        f.wait(w);
        f.end(Terminator::Region {
            marks: vec![3, 6],
            normal,
            unwind,
        });
        f.b.terminate(normal, Terminator::Return(None));
        f.at = unwind;
        save_call(&mut f, w);
        let f = f.finish();
        let r = paired(&f, &format!("{}\n{CALLS}", triggers("\"await\"")));
        missing(
            &r,
            &[
                (101, 5, "completion normal"),
                (104, 5, "await invalidated the permission for ws#0"),
                (104, 5, "completion unwind"),
            ],
        );
        // The price: a call, a wait and a second check stand between.
        let stable = paired(&f, &format!("{ADMIN}{CALLS}"));
        withheld(&stable, UnknownCause::MayMutation);
    }
}

#[test]
fn retry_selects_only_the_saved_resources_kills() {
    for reverse in [false, true] {
        for unrelated in [false, true] {
            let (mut f, u, w) = basic();
            let other = f.b.param("other");
            let saved = f.b.local("saved");
            f.guard("admin", &[u, w]);
            assign(&mut f, saved, w);
            let header = f.b.block();
            f.end(Terminator::Goto(header));
            f.at = header;
            let [normal, unwind] = targets(&mut f, reverse);
            f.guard("admin", &[u, other]);
            f.write(other, "id", u);
            observe(&mut f, "read", &[w]);
            let last = if unrelated { w } else { other };
            f.guard("admin", &[u, last]);
            f.write(last, "id", u);
            assign(&mut f, saved, other);
            f.end(Terminator::Region {
                marks: vec![0, 2],
                normal,
                unwind,
            });
            f.b.terminate(normal, Terminator::Goto(header));
            f.at = unwind;
            save_call(&mut f, saved);
            let r = paired(
                &f.finish(),
                &format!("{}\n{CALLS}", triggers("\"field_write\"")),
            );
            let loss = "field write to id invalidated the permission for phi(saved)@b1";
            let mut steps = vec![
                (120, 5, "completion normal"),
                (121, 5, loss),
                (122, 5, "completion normal"),
            ];
            if !unrelated {
                steps.push((124, 5, loss));
            }
            steps.push((120, 5, "completion unwind"));
            missing(&r, &steps);
        }
    }
}

#[test]
fn retry_selects_the_exact_failed_point_before_deduplication() {
    for reverse in [false, true] {
        for early in [true, false] {
            let (mut f, u, key) = basic();
            let other = f.b.param("other");
            let [normal, unwind] = targets(&mut f, reverse);
            let header = f.at;
            f.guard("admin", &[u, other]);
            assign(&mut f, key, other);
            observe(&mut f, "read", &[other]);
            f.end(Terminator::Region {
                marks: vec![0, 2],
                normal,
                unwind,
            });
            f.b.terminate(normal, Terminator::Return(None));
            f.at = unwind;
            save_call(&mut f, if early { key } else { other });
            f.end(Terminator::Goto(header));
            let f = f.b.finish().unwrap();
            let r = paired(&f, &format!("{ADMIN}{CALLS}"));
            let dm = r.dm.as_ref().unwrap();
            assert_eq!(
                (dm.sink_states, dm.max_states),
                if early { (5, 6) } else { (4, 4) }
            );
            eprintln!(
                "retry early={early} states={} max={} {:?}",
                dm.sink_states,
                dm.max_states,
                candidate(&r)
            );
            assert_eq!(candidate(&r)[0].note, "completion unwind");
            assert_eq!(candidate(&r)[0].at, location(100, 5));
        }
    }
}

#[test]
fn failure_selection_distinguishes_both_inputs_even_when_facts_agree() {
    for reverse in [false, true] {
        for guard_first in [false, true] {
            let (mut f, u, w) = basic();
            let other = f.b.param("other");
            let key = f.b.local("key");
            let [normal, unwind] = targets(&mut f, reverse);
            assign(&mut f, key, w);
            f.guard("admin", &[u, if guard_first { w } else { other }]);
            observe(&mut f, "read", &[key]);
            assign(&mut f, key, other);
            observe(&mut f, "read", &[key]);
            f.end(Terminator::Region {
                marks: vec![2, 4],
                normal,
                unwind,
            });
            f.b.terminate(normal, Terminator::Throw(Operand::This));
            f.at = unwind;
            save_call(&mut f, key);
            let r = paired(&f.finish(), &format!("{ADMIN}{CALLS}"));
            let steps = candidate(&r);
            assert_eq!(r.dm.as_ref().unwrap().sink_states, 2);
            if guard_first {
                assert_eq!(steps[0].note, "completion normal");
                assert_eq!(steps[0].at, location(102, 5));
            }
            let fail = &steps[usize::from(guard_first)];
            assert_eq!(fail.note, "completion unwind");
            assert_eq!(fail.at, location(if guard_first { 104 } else { 102 }, 5));
        }
    }
}

#[test]
fn compact_charges_one_full_visit_and_preserves_all_failures() {
    for reverse in [false, true] {
        for n in [8, 9, 64] {
            let (mut f, u, w) = basic();
            let [normal, unwind] = targets(&mut f, reverse);
            for _ in 0..n {
                f.guard("admin", &[u, w]);
            }
            f.end(Terminator::Region {
                marks: (0..n as u32).collect(),
                normal,
                unwind,
            });
            f.b.terminate(unwind, Terminator::Return(None));
            f.at = normal;
            let f = f.finish();
            let a = must_cost(&f, ADMIN, n + 3);
            let cfg = a.values.cfg();
            assert_eq!(cfg.rpo().len(), 3);
            assert_eq!(cfg.preds(unwind), [f.entry()]);
            assert_eq!(a.values.rounds(), 2);
            assert!(at_end(&a, unwind).facts.is_empty());
            assert!(at_end(&a, normal).facts.contains_key(&requirement(&a)));
            let owner = f.block(f.entry()).unwrap();
            assert_eq!(owner.terminator().successors().len(), 2);
            assert_eq!((0..n).filter(|&i| owner.completes(i)).count(), n);
            eprintln!(
                "compact n={n} reverse={reverse} blocks=3 edges=2 preds=1 rounds=2 MUST={}",
                n + 3
            );
        }
    }
}

#[test]
fn delayed_aliases_and_context_follow_the_completed_prefix() {
    for reverse in [false, true] {
        for mode in ["normal", "swallow", "context", "rejected", "independent"] {
            let (mut f, u, w) = loaded();
            let [normal, unwind] = targets(&mut f, reverse);
            let p = f.guard(
                if mode == "context" {
                    "conditional"
                } else {
                    "promise"
                },
                &[u, w],
            );
            let alias = copy(&mut f, p);
            let q = f.guard("promise", &[u, w]);
            f.wait(alias);
            observe(&mut f, "read", &[w]);
            f.end(Terminator::Region {
                marks: vec![5, 6],
                normal,
                unwind,
            });
            match mode {
                "swallow" => {
                    let join = f.b.block();
                    for at in [normal, unwind] {
                        f.b.terminate(at, Terminator::Goto(join));
                    }
                    f.at = join;
                }
                "rejected" | "independent" => {
                    f.b.terminate(normal, Terminator::Return(None));
                    f.at = unwind;
                    f.wait(if mode == "rejected" { p } else { q });
                }
                _ => {
                    f.b.terminate(unwind, Terminator::Throw(Operand::This));
                    f.at = normal;
                }
            }
            save_call(&mut f, w);
            let text = format!(
                "{ADMIN}{CALLS}{ASYNC}{}",
                CONDITIONAL.replace("returns_bool", "async_throws")
            );
            let r = paired(&f.finish(), &text);
            match mode {
                // The price: another check and a call stand between.
                "normal" => withheld(&r, UnknownCause::MayMutation),
                "context" => unknown(&r, UnknownCause::ContextUnsupported),
                "independent" => withheld(&r, UnknownCause::MayMutation),
                _ => assert_eq!(candidate(&r)[0].at, location(103, 5)),
            }
        }
    }
}

#[test]
fn loader_keys_are_available_only_after_success_and_before_replacement() {
    for reverse in [false, true] {
        for write in [false, true] {
            let (mut f, u, w) = basic();
            let [normal, unwind] = targets(&mut f, reverse);
            let request = fetch(&mut f, &[w]);
            let row = f.wait(request);
            if write {
                f.write(row, "id", u);
            }
            let id = key_of(&mut f, row);
            f.guard("admin", &[u, w]);
            f.end(Terminator::Region {
                marks: vec![0, 1],
                normal,
                unwind,
            });
            f.b.terminate(unwind, Terminator::Throw(Operand::This));
            f.at = normal;
            save_call(&mut f, id);
            let r = paired_at(&f.finish(), &format!("{ADMIN}{CALLS}"), key_sink);
            key_candidates(&r, (!write).then_some("ws#0"));
            if write {
                candidate(&r);
            } else {
                proof(&r);
            }
        }
    }
}

#[test]
fn shared_handler_meets_multiple_regions_and_preserves_prior_proof() {
    for reverse in [false, true] {
        for guarded in [false, true] {
            let (mut f, u, w) = loaded();
            let [left, right] = targets(&mut f, reverse);
            let [normal, unwind] = targets(&mut f, reverse);
            if guarded {
                f.guard("admin", &[u, w]);
            }
            f.branch(u, left, right);
            for source in [left, right] {
                f.at = source;
                observe(&mut f, "read", &[w]);
                f.guard("admin", &[u, w]);
                observe(&mut f, "read", &[w]);
                f.end(Terminator::Region {
                    marks: vec![0, 2],
                    normal,
                    unwind,
                });
            }
            f.b.terminate(normal, Terminator::Return(None));
            f.at = unwind;
            save_call(&mut f, w);
            let r = paired(&f.finish(), &format!("{ADMIN}{CALLS}"));
            if guarded {
                // The price: a call stands between, on each way.
                withheld(&r, UnknownCause::MayMutation);
            } else {
                let steps = candidate(&r);
                assert_eq!(steps[0].note, "branch true");
                assert_eq!(steps[1].note, "completion unwind");
            }
        }
    }
}

#[test]
fn retrying_failures_stop_at_the_last_relevant_instruction() {
    for reverse in [false, true] {
        for before in [false, true] {
            let (mut f, u, key) = basic();
            let other = f.b.param("other");
            let [normal, unwind] = targets(&mut f, reverse);
            let header = f.at;
            f.guard("admin", &[u, other]);
            if before {
                save_call(&mut f, key);
            }
            assign(&mut f, key, other);
            observe(&mut f, "read", &[other]);
            if !before {
                save_call(&mut f, key);
            }
            f.wait(key);
            f.guard("conditional", &[u, other]);
            f.end(Terminator::Region {
                marks: vec![0, if before { 3 } else { 2 }],
                normal,
                unwind,
            });
            f.b.terminate(normal, Terminator::Return(None));
            f.b.terminate(unwind, Terminator::Goto(header));
            let f = f.b.finish().unwrap();
            let text = format!(
                "{}\n{CALLS}{}",
                triggers("\"await\""),
                CONDITIONAL.replace("returns_bool", "throws")
            );
            let r = paired(&f, &text);
            if before {
                candidate(&r);
            } else {
                // The price: a call stands between, and the object is no loaded row.
                withheld(&r, UnknownCause::MayMutation);
            }
            for compact in [false, true] {
                let split = reference(&f).0;
                let ir = if compact { &f } else { &split };
                let must = if compact { 16 } else { 13 };
                let a = must_cost(ir, &text, must);
                let sink = descriptor(ir);
                let run = |cost, cap| {
                    evaluate(
                        ir,
                        &text,
                        &sink,
                        Limits {
                            transfers: budget(cost),
                            max_dm_states: cap,
                            max_finally_contexts:
                                veryn_verify::budget::DEFAULT_MAX_FINALLY_CONTEXTS,
                        },
                    )
                };
                let max = if before { 3 } else { 2 };
                let cost = if !compact && before { 21 } else { must };
                unknown(&run(cost - 1, max), UnknownCause::BudgetExceeded);
                unknown(&run(cost, max - 1), UnknownCause::BudgetExceeded);
                let out = run(cost, max).dm.unwrap();
                assert_eq!(out.max_states, max);
                assert_eq!(out.sink_states, if before { 3 } else { 1 });
                assert_eq!(a.values.rounds(), if before { 4 } else { 3 });
                eprintln!(
                    "cutoff before={before} compact={compact} reverse={reverse} must={must} combined={cost} max={max} sink={} rounds={}",
                    out.sink_states,
                    a.values.rounds()
                );
            }
        }
    }
}
