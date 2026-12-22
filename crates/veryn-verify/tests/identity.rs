//! Stable identities across edits to inert TypeScript snapshots.
use std::{fs, path::Path};
use veryn_core::{
    evidence::UnknownCause,
    fact::{MayEffectMask, PredicateKind},
    id::{RepoPath, SemanticKey, SiteKey, SiteKind},
    ir::{Callee, LocalName},
    report::{Finding, Report},
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{Obligation, ResolvedClass, StableRequirement, TaskState},
};
use veryn_lang::ts::lower;
use veryn_verify::{
    budget::Budget,
    cold,
    perm::{
        must,
        transfer::{CallClass, CallModel},
    },
    policy,
};

const ENTRY: &str = "src/workspace.ts";
const JOIN: &str = "f03_alt_branch_join";
const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const MISS: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);

fn snapshot(name: &str, edit: impl FnOnce(&str) -> String) -> Snapshot {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/ts")).join(name);
    let mut files = std::collections::BTreeMap::new();
    for item in fs::read_dir(root.join("src")).unwrap() {
        let path = item.unwrap().path();
        let key = RepoPath::new(path.strip_prefix(&root).unwrap().to_str().unwrap()).unwrap();
        files.insert(
            key,
            FileEntry::new(fs::read_to_string(path).unwrap(), Language::TypeScript),
        );
    }
    let entry = files.get_mut(&RepoPath::new(ENTRY).unwrap()).unwrap();
    *entry = FileEntry::new(edit(entry.text()), Language::TypeScript);
    Snapshot::new(
        files,
        Default::default(),
        Default::default(),
        PolicySource::new(
            RepoPath::new("policy.toml").unwrap(),
            fs::read_to_string(root.join("policy.toml")).unwrap(),
        ),
    )
}

fn original(name: &str) -> Snapshot {
    snapshot(name, str::to_owned)
}
fn entry(s: &Snapshot) -> &str {
    s.files()[&RepoPath::new(ENTRY).unwrap()].text()
}
fn analyze(s: &Snapshot) -> Report {
    let r = cold::analyze(s).unwrap();
    assert_eq!(r.inputs.snapshot, *s.digest());
    assert!(r.unknowns.is_empty() && r.coverage.unmodeled_sinks.is_empty());
    for f in &r.obligations {
        assert_eq!(f.task.id, f.task.obligation.id());
        assert_eq!(
            f.task.ledger.aggregate(&r.inputs.digest()).state,
            f.task.state
        );
        assert_eq!(f.task.ledger.evidence_log().count(), 1);
    }
    r
}
fn expected(slot: u32, ordinal: u32) -> Obligation {
    let root = SemanticKey::new(RepoPath::new(ENTRY).unwrap(), "updateWorkspace", 0).unwrap();
    Obligation {
        site: SiteKey::new(root.clone(), SiteKind::Sink, "query", ordinal),
        slice_root: root,
        stable_requirement: StableRequirement {
            pred: PredicateKind::Allowed,
            action: "update".into(),
            principal_role: "param:0".into(),
            resource_binding: format!("sql-key:workspaces.id<-${slot}"),
        },
    }
}
fn one(r: &Report, state: TaskState, line: u32, slot: u32) -> &Finding {
    let [f] = r.obligations.as_slice() else {
        panic!("one sink required")
    };
    assert_eq!(f.task.obligation, expected(slot, 0));
    assert_eq!(f.task.state, state);
    assert_eq!((f.at.line().get(), f.at.column().get()), (line, 9));
    let evidence = f.task.ledger.evidence_log().next().unwrap().body();
    assert_eq!(evidence.path_witness.is_some(), state == MISS);
    assert_eq!(!evidence.fact_origins.is_empty(), state == PROOF);
    f
}

#[test]
fn unrelated_edit_moves_the_join_without_changing_the_obligation() {
    let base = original(JOIN);
    let edit = original("f03_alt_branch_join_edit");
    let twin = original("f03_twin");
    assert_eq!(
        entry(&edit),
        entry(&base).replace("  if (", "  const unrelated = 1;\n  if (")
    );
    assert_ne!(base.digest(), edit.digest());
    assert_eq!(base.policy().text(), edit.policy().text());
    assert_eq!(base.policy().text(), twin.policy().text());
    let a = analyze(&base);
    let b = analyze(&edit);
    let c = analyze(&twin);
    let first = one(&a, PROOF, 9, 2);
    let shifted = one(&b, PROOF, 10, 2);
    let negative = one(&c, MISS, 9, 2);
    assert_eq!(first.task.id, shifted.task.id);
    assert_eq!(first.task.id, negative.task.id);
    assert_eq!(first.task.obligation, shifted.task.obligation);
    assert_eq!(first.task.requirement, shifted.task.requirement);
    for f in [first, shifted] {
        assert_eq!(
            f.task
                .ledger
                .evidence_log()
                .next()
                .unwrap()
                .body()
                .fact_origins
                .len(),
            2
        );
    }
    let edited_twin = snapshot("f03_twin", |s| {
        s.replace("  if (", "  const unrelated = 1;\n  if (")
    });
    assert_eq!(
        one(&analyze(&edited_twin), MISS, 10, 2).task.id,
        shifted.task.id
    );
}

#[test]
fn sql_slot_changes_identity_even_for_the_same_row() {
    let original = analyze(&original(JOIN));
    let swapped = snapshot(JOIN, |s| {
        s.replace("name = $1 WHERE id = $2", "name = $2 WHERE id = $1")
            .replace("[name, ws.id]", "[ws.id, name]")
    });
    let changed = analyze(&swapped);
    let a = one(&original, PROOF, 9, 2);
    let b = one(&changed, PROOF, 9, 1);
    assert_ne!(original.inputs.snapshot, changed.inputs.snapshot);
    assert_eq!(
        original.inputs.policy_version,
        changed.inputs.policy_version
    );
    assert_eq!(a.task.requirement, b.task.requirement);
    assert_eq!(a.task.obligation.site, b.task.obligation.site);
    assert_ne!(a.task.id, b.task.id);
}

#[test]
fn repeated_query_gets_a_distinct_ordinal() {
    let base = analyze(&original(JOIN));
    let repeated = snapshot(JOIN, |s| {
        let line = s.lines().find(|l| l.contains("db.query")).unwrap();
        s.replace(line, &format!("{line}\n{line}"))
    });
    let report = analyze(&repeated);
    let [first, second] = report.obligations.as_slice() else {
        panic!("two distinct sites required")
    };
    assert_eq!(first.task.id, one(&base, PROOF, 9, 2).task.id);
    assert_eq!(first.task.obligation, expected(2, 0));
    assert_eq!(second.task.obligation, expected(2, 1));
    assert_eq!(first.task.state, PROOF);
    // The first query is given values of the caller, so the suspension after it
    // may have changed the guarded row.
    assert_eq!(
        second.task.state,
        TaskState::Unknown(vec![UnknownCause::DynamicCall])
    );
    assert_eq!((first.at.line().get(), second.at.line().get()), (9, 10));
    assert_ne!(first.task.id, second.task.id);
}

#[test]
fn reassignment_changes_the_row_without_an_intervening_await() {
    let pair = |change| {
        snapshot("f02_reassign_invalidates", |s| {
            s.replace(
                "  await require",
                "  const other = await db.loadWorkspace(second);\n  await require",
            )
            .replace(
                "  ws = await db.loadWorkspace(second);",
                if change { "  ws = other;" } else { "" },
            )
        })
    };
    let retained = pair(false);
    let reassigned = pair(true);
    assert_eq!(retained.policy().text(), reassigned.policy().text());
    assert_eq!(
        entry(&retained),
        entry(&reassigned).replace("  ws = other;", "")
    );
    let a = analyze(&retained);
    let b = analyze(&reassigned);
    let old = one(&a, PROOF, 9, 2);
    let new = one(&b, MISS, 9, 2);
    assert_eq!(old.task.id, new.task.id);
    assert_eq!(old.task.requirement.resource.as_deref(), Some("ws#0.id@0"));
    assert_eq!(
        new.task.requirement.resource.as_deref(),
        Some("other#0.id@0")
    );
}

fn effects(snapshot: &Snapshot, guard: &str) -> MayEffectMask {
    let policy = policy::parse(snapshot.policy().text()).unwrap();
    let model = CallModel::new(&policy);
    let lowered = lower::file(
        &RepoPath::new(ENTRY).unwrap(),
        entry(snapshot).as_bytes(),
        |call| match model.classify(call.resolved.as_ref().unwrap()) {
            CallClass::Guard(_) => SiteKind::Guard,
            CallClass::Loader(_) => SiteKind::Loader,
            CallClass::Sink(_) => SiteKind::Sink,
            other => panic!("unexpected call {other:?}"),
        },
    )
    .unwrap();
    let root = &lowered.symbols.exports["updateWorkspace"];
    assert_eq!(root, &expected(2, 0).slice_root);
    let f = lowered
        .module
        .functions()
        .iter()
        .find(|f| f.key() == root)
        .unwrap();
    let params = f
        .params()
        .iter()
        .map(|id| f.local_name(*id).unwrap().clone())
        .collect::<Vec<_>>();
    assert_eq!(
        params,
        ["user", "wsId", "name"].map(|s| LocalName::Source(s.into()))
    );
    let [load, check, query] = lowered.symbols.calls.as_slice() else {
        panic!("expected load, check and query")
    };
    for (call, module, import, name, kind, place) in [
        (
            load,
            "./db",
            "db",
            "loadWorkspace",
            SiteKind::Loader,
            (4, 20),
        ),
        (check, guard, "check", "check", SiteKind::Guard, (5, 9)),
        (query, "./db", "db", "query", SiteKind::Sink, (6, 9)),
    ] {
        let Some(Callee::Import {
            specifier,
            imported_name,
            member_path,
        }) = &call.resolved
        else {
            panic!("unresolved call")
        };
        assert_eq!(specifier, module);
        assert_eq!(imported_name, import);
        if kind == SiteKind::Guard {
            assert!(member_path.is_empty());
        } else {
            assert_eq!(member_path.as_slice(), [veryn_core::ir::Field::new(name)]);
        }
        assert_eq!(call.site, SiteKey::new(root.clone(), kind, name, 0));
        let loc = &lowered.locations[root].sites[&call.site];
        assert_eq!((loc.line, loc.column), place);
    }
    must::analyze(f, &policy, Budget::default())
        .unwrap()
        .effects
}

#[test]
fn rebinding_the_guard_changes_the_verdict_with_identical_effects() {
    let admin = original("f06_rebind_cold_v1");
    let login = original("f06_rebind_cold_v2");
    assert_eq!(admin.policy().text(), login.policy().text());
    assert_eq!(entry(&admin).replace("./admin", "./login"), entry(&login));
    assert_eq!(admin.files().len(), 4);
    assert_eq!(login.files().len(), 4);
    for path in ["src/admin.ts", "src/login.ts", "src/db.ts"] {
        let path = RepoPath::new(path).unwrap();
        assert_eq!(admin.files()[&path].text(), login.files()[&path].text());
    }
    assert_ne!(admin.digest(), login.digest());
    let mask = MayEffectMask::DB_READ | MayEffectMask::GUARD_CALL | MayEffectMask::DB_WRITE;
    let a = effects(&admin, "./admin");
    let b = effects(&login, "./login");
    assert_eq!(a, mask);
    assert_eq!(b, mask);
    assert_eq!(a, b);
    let proof = analyze(&admin);
    let candidate = analyze(&login);
    assert_eq!(
        one(&proof, PROOF, 6, 2).task.id,
        one(&candidate, MISS, 6, 2).task.id
    );
}
