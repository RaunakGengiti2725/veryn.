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
            path.enter(vn, &goal, header, Some(from), &mut history);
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
