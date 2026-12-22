//! A function with a shared finalizer is analyzed like any other. These
//! rows once pinned the fail-closed placeholder; with identical input they
//! now pin the verdicts of the correlated analysis, which match the same
//! function without cleanup because both sinks run before the finalizer.
use veryn_core::{
    evidence::{Location, UnknownCause},
    id::{ContentDigest, RepoPath, SemanticKey, SiteKey, SiteKind},
    ir::*,
    task::{ResolvedClass, TaskState},
};
use veryn_verify::{
    budget::{Budget, Limits},
    perm::{compile::*, must},
    policy,
};

fn example(cleanup: bool) -> (FunctionIr, Vec<Sink>, Locations) {
    let file = RepoPath::new("example").unwrap();
    let key = SemanticKey::new(file.clone(), "f", 0).unwrap();
    let mut b = FunctionBuilder::new(key.clone());
    b.param("a");
    let x = b.param("x");
    let mut map = Locations::new();
    let mut sites = vec![];
    let start = b.entry();
    for index in 0..2 {
        let site = SiteKey::new(key.clone(), SiteKind::Call, "s", index);
        let dst = b.temp();
        b.push(
            start,
            Instr::Call {
                dst,
                site: site.clone(),
                callee: Callee::Import {
                    specifier: "opaque".into(),
                    imported_name: "s".into(),
                    member_path: vec![],
                },
                args: vec![Operand::Local(x)],
            },
        );
        let at = InstrRef {
            block: start,
            index,
        };
        map.insert(
            Point::Instr(at),
            Location::new(
                file.clone(),
                (index + 1).try_into().unwrap(),
                1u32.try_into().unwrap(),
            ),
        );
        sites.push(Sink {
            at,
            site,
            principal: policy::ParamRole {
                index: 0,
                fields: Vec::new(),
            },
            action: "test".into(),
            resource: Resource::Argument {
                index: 0,
                field: None,
            },
            opaque_sql: false,
        });
    }
    if cleanup {
        let body = b.block();
        let r = b.block();
        let f = b.finalizer(body, [body]);
        b.enter_finally(start, f, PendingKind::Return, r);
        b.exit_finally(body, f);
        b.terminate(r, Terminator::Return(None));
    } else {
        b.terminate(start, Terminator::Return(None));
    }
    let ir = b.finish().unwrap();
    for id in ir.block_ids() {
        map.insert(
            Point::Terminator(id),
            Location::new(
                file.clone(),
                3u32.try_into().unwrap(),
                1u32.try_into().unwrap(),
            ),
        );
    }
    (ir, sites, map)
}

#[test]
fn finally_placeholder_unknown() {
    let p = policy::parse("schema_version = 0").unwrap();
    for cleanup in [false, true] {
        let (ir, sites, map) = example(cleanup);
        for site in sites {
            for route in [check, check_with_dm] {
                let result = route(
                    &ir,
                    &p,
                    &site,
                    &map,
                    ContentDigest::snapshot("test"),
                    Limits::default(),
                )
                .unwrap();
                let task = result.task;
                let witness = task
                    .ledger
                    .evidence_log()
                    .next()
                    .unwrap()
                    .body()
                    .path_witness
                    .clone()
                    .map(|w| w.steps.into_iter().map(|s| s.note).collect::<Vec<_>>());
                if site.at.index == 0 {
                    assert_eq!(
                        task.state,
                        TaskState::Resolved(ResolvedClass::StaticCandidate),
                        "cleanup {cleanup}"
                    );
                    assert_eq!(witness, Some(vec!["no derivation for x#0".to_owned()]));
                } else {
                    assert_eq!(
                        task.state,
                        TaskState::Unknown(vec![UnknownCause::OpaqueCall]),
                        "cleanup {cleanup}"
                    );
                    assert_eq!(witness, None);
                }
            }
        }
    }
}

#[test]
fn finally_placeholder_analysis() {
    let p = policy::parse("schema_version = 0").unwrap();
    assert!(must::analyze(&example(false).0, &p, Budget::default()).is_ok());
    assert!(must::analyze(&example(true).0, &p, Budget::default()).is_ok());
}
