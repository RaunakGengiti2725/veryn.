//! A loaded row covers the SQL key argument it was loaded by. Inert inputs;
//! the permission checks run on the lowered IR.
use veryn_core::{
    evidence::UnknownCause as Cause,
    id::RepoPath,
    report::Finding,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState},
};
use veryn_verify::cold;

const RULES: &str = r#"schema_version = 0
[[entrypoint]]
match = { file="a.ts", export="run" }
principal = "param:0"
[[guard]]
callee = { import="./auth", name="admin" }
kind = "throws"
establishes = { pred="Admin", args=["arg:0","arg:1"] }
[[implies]]
from = "Admin(p,r)"
to = "Allowed(p,'update',r)"
[[sink]]
callee = { import="./db", name="save" }
action = "update"
resource = "arg:0"
[[loader]]
callee = { import="./db", name="fetch" }
arity = 3
returns_row = { table="t", key_arg=0 }
[[sink]]
callee = { import="./db", name="query" }
sql_arg = 0
params_arg = 1
dialect = "sqlite"
[sink.tables.t]
key = "id"
action_for = { UPDATE="update" }
"#;

const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const MISS: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);

/// The keyed update; `KEY` is replaced by the bound key expression.
const SQL: &str = "query(\"UPDATE t SET x = ? WHERE id = ?\", [v, KEY])";

fn sql(key: &str) -> String {
    SQL.replace("KEY", key)
}

fn source(body: &str) -> String {
    format!(
        "import {{admin,equal}} from './auth';
         import {{fetch,fetch as get,db,save,query}} from './db';
         import {{fetch as wrong}} from './other';
         export async function run(u,id,other,flag,xs,v) {{\n{body}\n}}"
    )
}

fn analyze(rules: &str, body: &str) -> Finding {
    let snapshot = Snapshot::new(
        [(
            RepoPath::new("a.ts").unwrap(),
            FileEntry::new(source(body), Language::TypeScript),
        )]
        .into(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), rules),
    );
    let mut report = cold::analyze(&snapshot).unwrap();
    assert_eq!(report.obligations.len(), 1, "{body}");
    report.obligations.pop().unwrap()
}

fn check(rules: &str, body: &str, state: TaskState) -> Finding {
    let f = analyze(rules, body);
    assert_eq!(f.task.state, state, "{body}");
    let evidence = f.task.ledger.evidence_log().next().unwrap().body();
    assert_eq!(evidence.path_witness.is_some(), state == MISS, "{body}");
    assert_eq!(!evidence.fact_origins.is_empty(), state == PROOF, "{body}");
    f
}

fn guarded(key: &str) -> String {
    format!("const a=await fetch(id); admin(u,a); {}", sql(key))
}

#[test]
fn loader_row_guard_covers_key_argument() {
    for (load, rules) in [
        ("await fetch(id)", RULES.to_owned()),
        ("await get(id,1,2,3)", RULES.to_owned()),
        (
            "await db.fetch(id)",
            RULES.replace("name=\"fetch\"", "name=\"db\",method=\"fetch\""),
        ),
    ] {
        let body = format!("const a={load}; admin(u,a); {}", sql("id"));
        let f = check(&rules, &body, PROOF);
        let candidates = &f.task.requirement.candidates;
        assert!(candidates.contains("id#0"), "{body}: {candidates:?}");
        assert!(candidates.contains("a#0"), "{body}: {candidates:?}");
    }
    // The loader is also given objects of the caller, one of which may come back as the row.
    let given = "await get(id,other,flag,xs)";
    let unbound = TaskState::Unknown(vec![Cause::UnboundResource]);
    check(
        RULES,
        &format!("const a={given}; admin(u,a); {}", sql("id")),
        unbound,
    );
    // Rebinding the variable after the guard changes neither the guarded row
    // nor its key, and a second load by the same key is the same row key.
    for body in [
        format!("let a=await fetch(id); admin(u,a); a=xs; {}", sql("id")),
        format!(
            "const a=await fetch(id); const b=await fetch(id); admin(u,b); {}",
            sql("id")
        ),
    ] {
        check(RULES, &body, PROOF);
    }
}

#[test]
fn loader_row_negatives_stay_static_candidate() {
    for body in [
        // a. no await
        format!("const a=fetch(id); admin(u,a); {}", sql("id")),
        // b. different row
        format!(
            "const a=await fetch(id); const b=await fetch(other); admin(u,b); {}",
            sql("id")
        ),
        // c. key reassigned after the load
        format!(
            "const a=await fetch(id); id=other; admin(u,a); {}",
            sql("id")
        ),
        // d. row key mutated
        format!(
            "const a=await fetch(id); a.id=other; admin(u,a); {}",
            sql("id")
        ),
        // e. conditional load
        format!(
            "let a=xs; if(flag) a=await fetch(id); admin(u,a); {}",
            sql("id")
        ),
        // f. wrong principal
        format!("const a=await fetch(id); admin(other,a); {}", sql("id")),
        // g. guard on another field
        format!("const a=await fetch(id); admin(u,a.name); {}", sql("id")),
        // h. guard before the load on an unrelated row
        format!("admin(u,xs); const a=await fetch(id); {}", sql("id")),
        // Extra kills: an alias write, opaque calls, and changes after the guard.
        format!(
            "const a=await fetch(id); const c=a; c.id=other; admin(u,a); {}",
            sql("id")
        ),
        format!(
            "const a=await fetch(id); equal(a,a); admin(u,a); {}",
            sql("id")
        ),
        format!(
            "const a=await fetch(id); wrong(a); admin(u,a); {}",
            sql("id")
        ),
        format!(
            "const a=await fetch(id); admin(u,a); a.id=other; {}",
            sql("id")
        ),
        format!(
            "const a=await fetch(id); admin(u,a); id=other; {}",
            sql("id")
        ),
        guarded("other"),
    ] {
        check(RULES, &body, MISS);
    }
    // An opaque call on a parameter may change the key through it.
    let body = format!(
        "const a=await fetch(id); xs.f(a); admin(u,a); {}",
        sql("id")
    );
    let f = analyze(RULES, &body);
    assert_eq!(f.task.state, TaskState::Unknown(vec![Cause::OpaqueCall]));
    // i. wrong loader import: the call is opaque, so the verdict is Unknown.
    let body = format!("const a=await wrong(id); admin(u,a); {}", sql("id"));
    let f = analyze(RULES, &body);
    assert_eq!(f.task.state, TaskState::Unknown(vec![Cause::OpaqueCall]));
}

#[test]
fn loader_row_wrong_column_is_not_a_candidate() {
    let wrong = "query(\"UPDATE t SET x = ? WHERE name = ?\", [v, id])";
    let guarded = analyze(
        RULES,
        &format!("const a=await fetch(id); admin(u,a); {wrong}"),
    );
    let unrelated = analyze(
        RULES,
        &format!("const a=await fetch(id); admin(u,xs); {wrong}"),
    );
    let unbound = TaskState::Unknown(vec![Cause::UnboundResource]);
    assert_eq!(guarded.task.state, unbound);
    assert_eq!(unrelated.task.state, unbound);
}

#[test]
fn loader_row_argument_resource_unchanged() {
    check(RULES, "const a=await fetch(id); admin(u,a); save(id)", MISS);
}

#[test]
fn loader_row_sync_control() {
    // A synchronous load gives no key equality, so the guard on the row does
    // not cover the key argument.
    check(
        RULES,
        &format!("const a=fetch(id); admin(u,a); {}", sql("id")),
        MISS,
    );
    // Keyed by the row's own projection, the proof is by row identity and
    // needs no loader fact.
    check(
        RULES,
        &format!("const a=fetch(id); admin(u,a); {}", sql("a.id")),
        PROOF,
    );
}

/// The three Equal invalidation policies: the default triggers, none, and
/// field writes to another column only.
fn policies() -> [String; 3] {
    [
        RULES.to_owned(),
        format!("{RULES}[[predicate]]\nname=\"Equal\"\ninvalidated_by=[]\n"),
        format!("{RULES}[[predicate]]\nname=\"Equal\"\ninvalidated_by=[\"field_write:name\"]\n"),
    ]
}

#[test]
fn loader_row_currency_is_trigger_independent() {
    let q = sql("id");
    let bodies = [
        // a. direct write
        format!("const a=await fetch(id); a.id=other; admin(u,a); {q}"),
        // b. phi alias write
        format!("const a=await fetch(id); let b=xs; if(flag) b=a; b.id=other; admin(u,a); {q}"),
        // c. heap alias write
        format!("const a=await fetch(id); const o={{r:a}}; o.r.id=other; admin(u,a); {q}"),
        // d. escape then await clobber
        format!("const a=await fetch(id); xs.r=a; await other; admin(u,a); {q}"),
        // e. write after the sink in a loop
        format!("const a=await fetch(id); while(flag){{ admin(u,a); {q}; a.id=other; }}"),
    ];
    for rules in policies() {
        for body in &bodies {
            check(&rules, body, MISS);
        }
        check(&rules, &guarded("id"), PROOF);
    }
}

/// `xs` is the row with the key `id`, so the guard on `xs` covers the write. The proof needs both
/// calls, and the later one stands between the earlier one and the write, in either order. So it
/// is Unknown for that reason, and no form of such a proof is left. A guard on the key itself
/// needs only the last call.
#[track_caller]
fn partner_is_lost(rules: &str) {
    let q = sql("id");
    let late = TaskState::Unknown(vec![Cause::MayMutation]);
    for body in [
        format!("equal(xs.id,id); admin(u,xs); {q}"),
        format!("admin(u,xs); equal(xs.id,id); {q}"),
        format!("const a=await fetch(other); equal(a.id,id); admin(u,a); {q}"),
    ] {
        check(rules, &body, late.clone());
    }
    check(rules, &format!("equal(xs.id,id); admin(u,id); {q}"), PROOF);
}

#[test]
fn loader_row_guard_equal_partner() {
    let rules = format!(
        r#"{RULES}
[[guard]]
callee = {{ import="./auth", name="equal" }}
kind = "throws"
establishes = {{ pred="Equal", args=["arg:0","arg:1"] }}
"#
    );
    let q = sql("id");
    partner_is_lost(&rules);
    let no_kill = format!("{rules}[[predicate]]\nname=\"Equal\"\ninvalidated_by=[]\n");
    let f = analyze(
        &no_kill,
        &format!("equal(xs.id,id); xs.id=other; admin(u,xs); {q}"),
    );
    assert_ne!(f.task.state, PROOF);
}

#[test]
fn loader_row_partner_must_be_the_key_column() {
    let rules = format!(
        r#"{RULES}
[[guard]]
callee = {{ import="./auth", name="equal" }}
kind = "throws"
establishes = {{ pred="Equal", args=["arg:0","arg:1"] }}
"#
    );
    let q = sql("id");
    // A partner projection of another column does not make its row a
    // candidate: the guard on `xs` covers the row, not the key argument.
    check(
        &rules,
        &format!("equal(xs.name,id); admin(u,xs); {q}"),
        MISS,
    );
    // The same shape on the key column is no miss (the control).
    partner_is_lost(&rules);
}

/// The entry-epoch requirement on a partner projection, kept meaningful
/// should `row_key_is_stable` ever be relaxed: a key written before the
/// equality check never makes its row a candidate, directly or through an
/// alias (the heap-alias write rule).
#[test]
fn loader_row_write_before_equal_never_proves() {
    let rules = format!(
        r#"{RULES}
[[guard]]
callee = {{ import="./auth", name="equal" }}
kind = "throws"
establishes = {{ pred="Equal", args=["arg:0","arg:1"] }}
"#
    );
    let q = sql("id");
    for write in ["xs.id=other;", "const y=xs; y.id=other;"] {
        for sink in ["save(xs.id)".to_owned(), q.clone()] {
            let body = format!("{write} equal(xs.id,id); admin(u,xs); {sink}");
            let f = analyze(&rules, &body);
            assert_ne!(f.task.state, PROOF, "{body}");
        }
    }
}
