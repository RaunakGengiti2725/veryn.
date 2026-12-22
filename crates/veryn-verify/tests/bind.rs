//! Static TypeScript and SQL inputs, analyzed through the cold path only.
use veryn_core::{
    evidence::{EvidenceBody, UnknownCause as Cause},
    id::RepoPath,
    report::{Finding, Report},
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState},
};
use veryn_verify::cold;

const RULES: &str = r#"schema_version = 0
[[entrypoint]]
match={file="app.ts",export="run"}
principal="param:0"
[[guard]]
callee={import="./auth",name="admin"}
kind="throws"
establishes={pred="Admin",args=["arg:0","arg:1"]}
[[implies]]
from="Admin(p,r)"
to="Allowed(p,'update',r)"
[[loader]]
callee={import="./db",name="fetch"}
returns_row={table="workspaces",key_arg=0}
[[sink]]
callee={import="./db",name="query"}
sql_arg=0
params_arg=1
dialect="sqlite"
[sink.tables.workspaces]
key="id"
action_for={UPDATE="update",DELETE="delete",SELECT="read",INSERT="create"}
"#;
const UPDATE: &str = "UPDATE workspaces SET name='new' WHERE id=?";
const SLOT: &str = "sql-key:workspaces.id<-$1";
const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const MISS: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);

/// `ws` is a row of the declared loader, because an object of the caller proves nothing. The
/// load stands on line 2, so a body starts on line 3.
fn analyze(policy: &str, body: &str) -> Report {
    let source = format!(
        "import {{admin}} from './auth'; import {{query,fetch,get,query as send}} from './db'; import {{query as wrong}} from './other';\nexport async function run(u,wsId,id,body,otherId,name,flag,xs) {{ const ws=await fetch(wsId);\n{body}\n}}"
    );
    let snapshot = Snapshot::new(
        [(
            RepoPath::new("app.ts").unwrap(),
            FileEntry::new(source, Language::TypeScript),
        )]
        .into(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), policy),
    );
    let report = cold::analyze(&snapshot).unwrap();
    for f in &report.obligations {
        assert_eq!(f.task.id, f.task.obligation.id());
        assert_eq!(
            f.task.state,
            f.task.ledger.aggregate(&report.inputs.digest()).state
        );
        assert_eq!(f.task.ledger.evidence_log().count(), 1);
        let e = evidence(f);
        assert_eq!(e.obligation, f.task.id);
        assert_eq!(e.inputs_digest, report.inputs.digest());
        assert_eq!(e.path_witness.is_some(), f.task.state == MISS, "{body}");
        assert_eq!(!e.fact_origins.is_empty(), f.task.state == PROOF, "{body}");
        if let TaskState::Unknown(causes) = &f.task.state {
            assert_eq!(e.unknown_causes, causes.iter().copied().collect());
            assert!(e.near_misses.is_empty());
            assert!(e.assumptions.is_empty());
        }
    }
    report
}

fn evidence(f: &Finding) -> &EvidenceBody {
    f.task.ledger.evidence_log().next().unwrap().body()
}

fn one(policy: &str, body: &str, state: TaskState) -> Finding {
    let mut r = analyze(policy, body);
    assert!(r.coverage.unmodeled_sinks.is_empty(), "{body}");
    assert_eq!(r.obligations.len(), 1, "{body}");
    let f = r.obligations.pop().unwrap();
    assert_eq!(f.task.state, state, "{body}");
    if state == PROOF || state == MISS {
        assert_eq!(f.task.requirement.principal.as_deref(), Some("u#0"));
        assert_eq!(
            f.task.obligation.stable_requirement.principal_role,
            "param:0"
        );
        let key = f.task.requirement.resource.as_ref().unwrap();
        assert!(f.task.requirement.candidates.contains(key));
    }
    f
}

fn unbound(policy: &str, body: &str, causes: &[Cause], action: &str, binding: &str) {
    let f = one(policy, body, TaskState::Unknown(causes.to_vec()));
    let stable = &f.task.obligation.stable_requirement;
    assert_eq!(stable.resource_binding, binding, "{body}");
    assert_eq!(stable.action, action, "{body}");
    assert_eq!(f.task.requirement.action, action);
    assert!(f.task.requirement.resource.is_none());
    assert!(f.task.requirement.candidates.is_empty());
    assert!(f.taints.is_empty());
}

#[test]
fn sql_dialects_select_key_by_slot_preserving_stable_identity_and_origin() {
    let mut identity = None;
    for (dialect, sql) in [
        ("sqlite", "UPDATE workspaces SET name=? WHERE id=?"),
        (
            "sqlite",
            "UPDATE workspaces SET name=? WHERE ?=id AND live=1",
        ),
        ("postgres", "UPDATE workspaces SET name=$1 WHERE id=$2"),
        (
            "postgres",
            "UPDATE workspaces SET name=$1 WHERE live=1 AND $2=id",
        ),
    ] {
        let rules = RULES.replace("sqlite", dialect);
        let body = format!("admin(u,ws);\n/*雪*/ query(\"{sql}\",[name,ws.id])");
        let f = one(&rules, &body, PROOF);
        let task = &f.task;
        assert_eq!(task.requirement.action, "update");
        assert_eq!(
            task.obligation.stable_requirement.resource_binding,
            "sql-key:workspaces.id<-$2"
        );
        assert_eq!(task.requirement.resource.as_deref(), Some("ws#0.id@0"));
        assert_eq!(
            task.requirement.candidates,
            ["ws#0".into(), "ws#0.id@0".into(), "wsId#0".into()].into()
        );
        assert_eq!(f.at.to_string(), "app.ts:4:9");
        assert_eq!(task.obligation.site.callee_hint(), "query");
        assert_eq!(task.obligation.site.ordinal(), 0);
        let e = evidence(&f);
        assert_eq!(e.fact_origins.len(), 1);
        let origin = e.fact_origins.first().unwrap();
        assert_eq!(origin.fact, "Admin(u#0,ws#0)");
        assert_eq!(origin.at.to_string(), "app.ts:3:1");
        assert_eq!(origin.site.callee_hint(), "admin");
        assert!(e.near_misses.is_empty());
        assert_eq!(*identity.get_or_insert(task.id), task.id);
    }
    let direct = one(
        RULES,
        &format!("admin(u,id); query(\"{UPDATE}\",[id])"),
        PROOF,
    );
    assert_ne!(identity.unwrap(), direct.task.id);
    assert_eq!(
        direct.task.obligation.stable_requirement.resource_binding,
        SLOT
    );
}

#[test]
fn sql_direct_loader_partner_and_wrong_row_witnesses() {
    for (dialect, marker) in [("sqlite", "?"), ("postgres", "$1")] {
        let policy = RULES.replace("sqlite", dialect);
        let sql = UPDATE.replace('?', marker);
        let call = |guard: &str, key: &str, state| {
            one(
                &policy,
                &format!(
                    "const other=await fetch(otherId); const row=await fetch(id);\n{guard}\nquery(\"{sql}\",[{key}])"
                ),
                state,
            )
        };
        let proved = call("admin(u,id);", "row.id", PROOF);
        assert_eq!(
            proved.task.requirement.candidates,
            ["id#0".into(), "row#0".into(), "row#0.id@0".into()].into()
        );
        assert_eq!(
            evidence(&proved).fact_origins.first().unwrap().fact,
            "Admin(u#0,id#0)"
        );
        let reverse = call("admin(u,row.id);", "id", PROOF);
        // The loaded row whose current key projection is MUST-equal to the
        // sink key is a candidate too.
        assert_eq!(
            reverse.task.requirement.candidates,
            ["id#0".into(), "row#0".into(), "row#0.id@0".into()].into()
        );
        // The price: another load between the load and the check costs the proof.
        one(
            &policy,
            &format!(
                "const row=await fetch(id); const other=await fetch(otherId);\nadmin(u,id);\nquery(\"{sql}\",[row.id])"
            ),
            TaskState::Unknown(vec![Cause::MayMutation]),
        );
        for (key, label, candidates) in [
            (
                "body.targetId",
                "body#0.targetId@0",
                ["body#0.targetId@0".into()].into(),
            ),
            (
                "other.id",
                "other#0.id@0",
                ["other#0.id@0".into(), "other#0".into(), "otherId#0".into()].into(),
            ),
        ] {
            let f = call("admin(u,ws);", key, MISS);
            assert_eq!(f.task.requirement.resource.as_deref(), Some(label));
            assert_eq!(f.task.requirement.candidates, candidates);
            let e = evidence(&f);
            assert_eq!(e.near_misses.len(), 1);
            let miss = e.near_misses.first().unwrap();
            assert_eq!(miss.covers, "ws#0");
            assert_eq!(miss.at.to_string(), "app.ts:4:1");
            assert_eq!(miss.guard.callee_hint(), "admin");
            let steps = &e.path_witness.as_ref().unwrap().steps;
            assert_eq!(steps.len(), 1);
            assert_eq!(steps[0].at, f.at);
            assert_eq!(steps[0].note, format!("no derivation for {label}"));
            assert_eq!(f.at.to_string(), "app.ts:5:1");
        }
        assert!(evidence(&call("", "row.id", MISS)).near_misses.is_empty());
        let other = call("admin(u,id);", "other.id", MISS);
        assert!(other.task.requirement.candidates.contains("otherId#0"));
        assert!(!other.task.requirement.candidates.contains("id#0"));
    }
}

#[test]
fn sql_target_and_statement_mapping_precede_params_or_extraction() {
    for statement in [
        "UPDATE other SET x=1 WHERE id=? OR y=2",
        "DELETE FROM workspaces WHERE id=?",
    ] {
        let r = analyze(
            &RULES.replace("DELETE=\"delete\",", ""),
            &format!("query(\"{statement}\")"),
        );
        assert!(r.obligations.is_empty());
        assert_eq!(r.coverage.unmodeled_sinks.len(), 1);
        let site = r.coverage.unmodeled_sinks.first().unwrap();
        assert_eq!(site.at.to_string(), "app.ts:3:1");
        assert_eq!(site.site.callee_hint(), "query");
    }
    // Another spelling of a policy table's name may mean that table.
    // These calls also have no parameter argument.
    for statement in [
        "UPDATE public.workspaces SET x=1 WHERE id=?",
        "UPDATE Workspaces SET x=1 WHERE id=?",
    ] {
        unbound(
            RULES,
            &format!("query(\"{statement}\")"),
            &[Cause::UnboundResource, Cause::UnsupportedSql],
            "update",
            "sql-unbound",
        );
    }
    let policy = RULES.replace("tables.workspaces", "tables.\"public.workspaces\"");
    let qualified = UPDATE.replace("workspaces", "public.workspaces");
    let f = one(
        &policy,
        &format!("admin(u,id);query(\"{qualified}\",[id])"),
        PROOF,
    );
    assert_eq!(
        f.task.obligation.stable_requirement.resource_binding,
        "sql-key:public.workspaces.id<-$1"
    );
    unbound(
        &policy,
        &format!("query(\"{UPDATE}\",[id])"),
        &[Cause::UnsupportedSql],
        "update",
        "sql-unbound",
    );
    for (stmt, action) in [
        ("SELECT name FROM workspaces WHERE id=?", "read"),
        ("DELETE FROM workspaces WHERE id=?", "delete"),
    ] {
        let f = one(RULES, &format!("admin(u,id);query(\"{stmt}\",[id])"), MISS);
        assert_eq!(f.task.requirement.action, action);
        assert!(evidence(&f).near_misses.is_empty());
    }
    unbound(
        RULES,
        "query('INSERT INTO workspaces(id) VALUES (?)',[id])",
        &[Cause::UnsupportedSql],
        "create",
        "sql-unbound",
    );
}

#[test]
fn sql_statement_counts_all_markers_and_repeated_postgres_slots() {
    let pg = RULES.replace("sqlite", "postgres");
    let body = |stmt: &str, args: &str| format!("admin(u,id); query(\"{stmt}\",{args})");
    for (dialect, stmt, params, stable) in [
        (
            &pg[..],
            "UPDATE workspaces SET v=$1 WHERE id=$3",
            "[name,id]",
            "sql-key:workspaces.id<-$3",
        ),
        (
            &pg[..],
            "UPDATE workspaces SET v=$3 WHERE id=$1",
            "[id,name]",
            SLOT,
        ),
        (
            RULES,
            "UPDATE workspaces SET v=? WHERE id=? AND v2=?",
            "[name,id]",
            "sql-key:workspaces.id<-$2",
        ),
        (RULES, UPDATE, "[id,name]", SLOT),
    ] {
        unbound(
            dialect,
            &body(stmt, params),
            &[Cause::UnsupportedSql],
            "update",
            stable,
        );
    }
    one(
        &pg,
        &body("UPDATE workspaces SET v=$1 WHERE id=$1", "[id]"),
        PROOF,
    );
    one(
        &pg,
        &body(
            "UPDATE workspaces SET v=$3 WHERE id=$1",
            "[id,otherId,name]",
        ),
        PROOF,
    );
    one(
        RULES,
        &body(
            "UPDATE workspaces SET v=? WHERE id=? AND v2=?",
            "[name,id,otherId]",
        ),
        PROOF,
    );
}

#[test]
fn sql_numeric_fields_on_calls_and_parameters_use_normalized_names() {
    let check = |base: &str, field: &str| {
        let body = format!(
            "const row=await fetch(id);const k={base}[{field}];admin(u,k);const copy=k;query(\"{UPDATE}\",[copy])"
        );
        // The answer of an unknown call has no known field, and a loaded row has its key only.
        if base == "get()" || (base == "row" && field != "'id'") {
            unbound(RULES, &body, &[Cause::UnboundResource], "update", SLOT);
        } else {
            let f = one(RULES, &body, PROOF);
            assert_eq!(f.task.obligation.stable_requirement.resource_binding, SLOT);
            assert_eq!(
                evidence(&f).fact_origins.first().unwrap().fact,
                format!(
                    "Admin(u#0,{})",
                    f.task.requirement.resource.as_deref().unwrap()
                )
            );
        }
    };
    for base in ["get()", "xs", "row"] {
        for key in [
            "0",
            "'0'",
            "4294967296",
            "'4294967296'",
            "0x100000000",
            "1.5",
            "'1.5'",
            "1e21",
            "'1e+21'",
            "1e309",
            "'Infinity'",
            "5e-324",
        ] {
            check(base, key);
        }
        for name in [
            "id",
            "00",
            "+1",
            "1.0",
            "-1",
            "-0",
            "NaN",
            "-Infinity",
            "1e21",
        ] {
            check(base, &format!("'{name}'"));
        }
    }
}

#[test]
fn sql_computed_keys_retain_independent_entry_and_context_causes() {
    for (rules, extra) in [
        (RULES.to_owned(), None),
        (
            RULES.replace("export=\"run\"", "export=\"other\""),
            Some(Cause::InterproceduralNotSupported),
        ),
        (
            RULES.replace("principal=", "context=[\"region\"]\nprincipal="),
            Some(Cause::ContextUnsupported),
        ),
        (
            RULES.replace("sql_arg=", "context=[\"region\"]\nsql_arg="),
            Some(Cause::ContextUnsupported),
        ),
    ] {
        let mut causes = extra.into_iter().collect::<Vec<_>>();
        let control = format!("query(\"{UPDATE}\",[xs[0]])");
        if extra.is_some() {
            unbound(&rules, &control, &causes, "update", SLOT);
        } else {
            one(&rules, &control, MISS);
        }
        causes.push(Cause::UnboundResource);
        for key in [
            "xs[id]",
            "get()[0]",
            "get()",
            "flag ? xs[id] : id",
            "flag ? id : get()[0]",
            "(flag ? xs : get())[0]",
        ] {
            let body = format!("const k={key};const copy=k;admin(u,k);query(\"{UPDATE}\",[copy])");
            unbound(&rules, &body, &causes, "update", SLOT);
        }
    }
    for expr in ["xs[id]", "get()[0]"] {
        let sql = "UPDATE workspaces SET v=? WHERE id=?";
        // The price: reading a computed key and an unknown call run code between the check and
        // the statement. Before the check they cost nothing.
        for (body, state) in [
            (
                format!("admin(u,ws);query('{sql}',[{expr},ws.id])"),
                TaskState::Unknown(vec![Cause::MayMutation]),
            ),
            (
                format!("const v={expr};admin(u,ws);query('{sql}',[v,ws.id])"),
                PROOF,
            ),
            (
                format!("const v={expr};admin(u,id);query('{sql}',[v,ws.id])"),
                MISS,
            ),
        ] {
            one(RULES, &body, state);
        }
    }
}

#[test]
fn sql_modeled_return_and_opaque_principal_helper_are_distinct() {
    let body = format!("const row=get(u,id);query(\"{UPDATE}\",[row.id])");
    let opaque = one(RULES, &body, TaskState::Unknown(vec![Cause::OpaqueCall]));
    assert!(opaque.taints.iter().any(|t| t.cause == Cause::OpaqueCall));
    let pure =
        format!("{RULES}\n[[non_guard]]\ncallee={{import=\"./db\",name=\"get\"}}\npure=true");
    one(&pure, &body, MISS);
    let checked = format!(
        "{RULES}\n[[guard]]\ncallee={{import=\"./db\",name=\"get\"}}\nkind=\"returns_checked\"\nestablishes={{pred=\"Admin\",args=[\"arg:0\",\"ret\"]}}"
    );
    // The price: veryn. does not know that the value such a guard returns is a stored row.
    for source in [&body, &body.replace("row.id", "row")] {
        one(
            &checked,
            source,
            TaskState::Unknown(vec![Cause::GuardActionMismatch]),
        );
        let awaited = source.replace("get(u,id)", "await get(u,id)");
        one(&checked, &awaited, MISS);
    }
    // The way out: load the row and check it with a guard that throws.
    let thrown = format!("const row=await fetch(id);admin(u,row);query(\"{UPDATE}\",[row.id])");
    let f = one(&checked, &thrown, PROOF);
    let origin = evidence(&f).fact_origins.first().unwrap();
    assert_eq!(origin.site.callee_hint(), "admin");
    one(
        &checked,
        &thrown.replace("admin(u,row)", "admin(u,ws)"),
        MISS,
    );
}

#[test]
fn sql_requires_direct_literals_and_supported_where_conjuncts() {
    for expr in [
        "stmt",
        "(name,stmt)",
        "(name,\"UPDATE workspaces SET x=1 WHERE id=?\")",
        "'UPDATE workspaces '+name",
        "`UPDATE workspaces SET x=${id} WHERE id=?`",
    ] {
        unbound(
            RULES,
            &format!("const stmt=\"{UPDATE}\";admin(u,id);query({expr},[id])"),
            &[Cause::UnresolvedSql],
            "?",
            "sql-unbound",
        );
    }
    for params in ["xs", "(name,[id])", "flag ? [id] : [otherId]", "[...xs]"] {
        unbound(
            RULES,
            &format!("admin(u,id);query(\"{UPDATE}\",{params})"),
            &[Cause::UnboundResource],
            "update",
            SLOT,
        );
    }
    for dialect in ["generic", "mysql"] {
        unbound(
            &RULES.replace("sqlite", dialect),
            &format!("query(\"{UPDATE}\",[id])"),
            &[Cause::UnsupportedSql],
            "?",
            "sql-unbound",
        );
    }
    for (clause, why) in [
        ("other=?", Cause::UnboundResource),
        ("id=1", Cause::UnboundResource),
        ("id=:key", Cause::UnboundResource),
        ("id=$1", Cause::UnsupportedSql),
        ("id==?", Cause::UnsupportedSql),
        ("id=? AND live==1", Cause::UnsupportedSql),
        ("id=? OR live=1", Cause::UnsupportedSql),
        ("id=? AND id=1", Cause::UnsupportedSql),
        (
            "id=? AND owner IN (SELECT id FROM other)",
            Cause::UnsupportedSql,
        ),
    ] {
        unbound(
            RULES,
            &format!("admin(u,id);query('UPDATE workspaces SET v=1 WHERE {clause}',[id])"),
            &[why],
            "update",
            "sql-unbound",
        );
    }
    unbound(
        RULES,
        &format!("query(\"{UPDATE}; {UPDATE}\",[id,id])"),
        &[Cause::UnsupportedSql],
        "?",
        "sql-unbound",
    );
    one(
        RULES,
        &format!(
            "admin(u,id);send((\"{UPDATE}\" as string)!,(([id] as const) satisfies readonly unknown[]))"
        ),
        PROOF,
    );
}

#[test]
fn sql_positions_are_independent_and_trailing_spread_cannot_authorize() {
    let reversed = RULES.replace("sql_arg=0\nparams_arg=1", "sql_arg=1\nparams_arg=0");
    for args in ["", "...xs", "...xs,name,[id]"] {
        unbound(
            RULES,
            &format!("query({args})"),
            &[Cause::UnboundResource, Cause::UnresolvedSql],
            "?",
            "sql-unbound",
        );
    }
    for args in ["[id]", "[id],...xs"] {
        unbound(
            &reversed,
            &format!("query({args})"),
            &[Cause::UnresolvedSql],
            "?",
            "sql-unbound",
        );
    }
    for end in ["", ",...xs,[id]"] {
        unbound(
            RULES,
            &format!("query(\"{UPDATE}\"{end})"),
            &[Cause::UnboundResource],
            "update",
            SLOT,
        );
    }
    for (policy, args) in [
        (RULES, format!("\"{UPDATE}\",[id]")),
        (&reversed, format!("[id],\"{UPDATE}\"")),
    ] {
        one(policy, &format!("admin(u,id);query({args})"), PROOF);
        for prefix in ["", "admin(u,id);"] {
            unbound(
                policy,
                &format!("{prefix}query({args},...xs)"),
                &[Cause::OpaqueCall],
                "update",
                SLOT,
            );
        }
    }
}

#[test]
fn sql_lowered_optional_call_binds_from_text_and_stays_unknown() {
    // A lowered optional call retains the literal SQL even when the call may be skipped.
    let f = one(
        RULES,
        &format!("query?.(\"{UPDATE}\",[id])"),
        TaskState::Unknown(vec![Cause::DynamicCall, Cause::UnsupportedConstruct]),
    );
    assert_eq!(f.at.to_string(), "app.ts:3:1");
    assert_eq!(f.task.obligation.stable_requirement.action, "update");
    assert_eq!(f.task.obligation.stable_requirement.resource_binding, SLOT);
    assert!(f.task.requirement.candidates.is_empty());

    let r = analyze(RULES, r#"query?.("SELECT * FROM other",[id])"#);
    assert!(r.obligations.is_empty());
    assert_eq!(r.coverage.unmodeled_sinks.len(), 1);
    let site = r.coverage.unmodeled_sinks.first().unwrap();
    assert_eq!(site.at.to_string(), "app.ts:3:1");
    assert_eq!(site.site.callee_hint(), "<dynamic>");
}

#[test]
fn sql_indexed_only_calls_have_locations_without_invented_roles() {
    for stmt in [UPDATE, "SELECT * FROM other"] {
        for body in [
            format!("query(\"{stmt}\",[,id])"),
            format!("try {{}} catch {{}} finally {{}}\nquery(\"{stmt}\",[id])"),
        ] {
            let f = one(
                RULES,
                &body,
                TaskState::Unknown(vec![Cause::UnsupportedConstruct]),
            );
            assert_eq!(
                f.at.to_string(),
                if body.starts_with("try") {
                    "app.ts:4:1"
                } else {
                    "app.ts:3:1"
                }
            );
            assert_eq!(f.task.obligation.stable_requirement.action, "?");
            assert_eq!(
                f.task.obligation.stable_requirement.resource_binding,
                "sql-unbound"
            );
            assert!(f.task.requirement.candidates.is_empty());
        }
    }
    for prefix in ["wrong", "new query", "const query=wrong;query"] {
        let r = analyze(RULES, &format!("{prefix}(\"{UPDATE}\",[id])"));
        assert!(r.obligations.is_empty() && r.coverage.unmodeled_sinks.is_empty());
    }
}

#[test]
fn sql_captures_original_values_before_later_elements_and_arguments() {
    for call in [
        format!("query(\"{UPDATE}\",[id],flag ? (id=otherId) : name)"),
        format!("query(\"{UPDATE} AND live=?\",[id,flag ? (id=otherId) : name])"),
    ] {
        for (guard, state) in [("id", PROOF), ("otherId", MISS)] {
            let f = one(RULES, &format!("admin(u,{guard});\n{call}"), state);
            assert_eq!(f.task.requirement.resource.as_deref(), Some("id#0"));
            assert_eq!(f.task.requirement.candidates, ["id#0".into()].into());
            if let Some(path) = &evidence(&f).path_witness {
                assert_eq!(path.steps.len(), 2);
                assert_eq!(path.steps[0].note, "branch true");
                assert_eq!(path.steps[1].note, "no derivation for id#0");
                assert_eq!(path.steps[1].at, f.at);
            }
        }
    }
    let f = one(
        RULES,
        &format!("admin(u,id);\nquery(\"{UPDATE}\",[flag ? id : otherId])"),
        MISS,
    );
    assert_eq!(
        f.task.requirement.resource.as_deref(),
        Some("phi(<join>)@b3")
    );
    let path = &evidence(&f).path_witness.as_ref().unwrap().steps;
    assert_eq!(path[0].note, "branch false");
    assert_eq!(path[1].note, "no derivation for phi(<join>)@b3");
    assert_eq!(path[1].at, f.at);
}

#[test]
fn sql_nested_calls_and_decoy_arrays_keep_their_own_allocation() {
    let f = one(
        RULES,
        &format!("admin(u,ws);query(\"{UPDATE}\",[ws.id],flag ? [otherId] : [id])"),
        PROOF,
    );
    assert_eq!(f.task.requirement.resource.as_deref(), Some("ws#0.id@0"));
    let body = format!(
        "admin(u,id);\nquery(\"{UPDATE}\",[id],flag ?\nquery(\"{UPDATE}\",[otherId]) :\nquery(\"{UPDATE}\",[id]))"
    );
    let r = analyze(RULES, &body);
    assert_eq!(r.obligations.len(), 3);
    assert!(r.coverage.unmodeled_sinks.is_empty());
    // The price: the inner statements run between the check and the outer one.
    for (i, (state, resource)) in [
        (TaskState::Unknown(vec![Cause::MayMutation]), None),
        (MISS, Some("otherId#0")),
        (PROOF, Some("id#0")),
    ]
    .into_iter()
    .enumerate()
    {
        let f = &r.obligations[i];
        assert_eq!(f.task.obligation.site.ordinal() as usize, i);
        assert_eq!(f.at.to_string(), format!("app.ts:{}:1", 4 + i));
        assert_eq!(f.task.state, state);
        assert_eq!(f.task.requirement.resource.as_deref(), resource);
    }
}

#[test]
fn sql_base_and_loader_partners_must_still_be_live_at_the_sink() {
    // A write of another field leaves the key, but the check is then about a changed row.
    let changed = TaskState::Unknown(vec![Cause::MayMutation]);
    let f = one(
        RULES,
        &format!("const saved=ws.id;ws.name=name;admin(u,ws);query(\"{UPDATE}\",[saved])"),
        changed,
    );
    assert_eq!(f.task.requirement.resource, None);
    for (write, late, state) in [
        ("", "ws.name=name;", PROOF),
        ("ws.id=otherId;", "", MISS),
        ("if (flag) ws.id=otherId;", "", MISS),
    ] {
        let f = one(
            RULES,
            &format!("const saved=ws.id;{write}admin(u,ws);query(\"{UPDATE}\",[saved]);{late}"),
            state.clone(),
        );
        assert_eq!(f.task.requirement.resource.as_deref(), Some("ws#0.id@0"));
        assert_eq!(
            f.task.requirement.candidates.contains("ws#0"),
            state == PROOF
        );
    }
    let f = one(
        RULES,
        &format!("admin(u,ws);query(\"{UPDATE}\",[ws.id],ws.id=otherId)"),
        MISS,
    );
    assert_eq!(f.task.requirement.candidates, ["ws#0.id@0".into()].into());

    for (write, state) in [
        ("", PROOF),
        ("row.id=otherId;", MISS),
        ("if (flag) row.id=otherId;", MISS),
    ] {
        let f = one(
            RULES,
            &format!(
                "const row=await fetch(id);const saved=row.id;{write}admin(u,id);query(\"{UPDATE}\",[saved])"
            ),
            state.clone(),
        );
        assert_eq!(f.task.requirement.resource.as_deref(), Some("row#0.id@0"));
        assert_eq!(
            f.task.requirement.candidates.contains("id#0"),
            state == PROOF
        );
        assert_eq!(
            f.task.requirement.candidates.contains("row#0"),
            state == PROOF
        );
    }
}

#[test]
fn protected_sql_empty_catch_preserves_binding_and_inventory() {
    for (prefix, state) in [("", MISS), ("admin(u,id);", PROOF)] {
        let body = format!("{prefix}try {{}} catch {{}}\nquery(\"{UPDATE}\",[id])");
        let f = one(RULES, &body, state);
        assert_eq!(f.at.to_string(), "app.ts:4:1");
        assert_eq!(f.task.obligation.stable_requirement.action, "update");
        assert_eq!(f.task.obligation.stable_requirement.resource_binding, SLOT);
        assert_eq!(f.task.requirement.candidates, ["id#0".into()].into());
    }
    let stmt = "SELECT * FROM other";
    let r = analyze(
        RULES,
        &format!("try {{}} catch {{}}\nquery(\"{stmt}\",[id])"),
    );
    assert!(r.obligations.is_empty());
    assert_eq!(r.coverage.unmodeled_sinks.len(), 1);
    let site = r.coverage.unmodeled_sinks.first().unwrap();
    assert_eq!(site.at.to_string(), "app.ts:4:1");
    assert_eq!(site.site.callee_hint(), "query");
    one(
        RULES,
        &format!("admin(u,id);try {{query(\"{UPDATE}\",[id])}} catch {{}}"),
        PROOF,
    );
}
