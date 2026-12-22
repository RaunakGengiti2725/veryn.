//! A field write through a value that may be a heap object invalidates the
//! same field on every object the analysis has stored into, or read from, the
//! heap. Inert inputs; the permission checks run on the lowered IR.
use veryn_core::{
    evidence::UnknownCause as Cause,
    id::RepoPath,
    report::Finding,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState},
};
use veryn_lang::universal::Grammar;
use veryn_verify::{bind::shared, cold, policy};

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
/// A write that keeps its proof by the key of a loaded row. A whole object or a value without
/// a table, as in `save(a.id)`, does not say which row the check of `id` was about.
const UPDATE: &str = "query('UPDATE t SET x = ? WHERE id = ?',[v,a.id])";

fn source(module: &str, body: &str) -> String {
    format!(
        "import {{admin}} from './auth';
         import {{fetch,save,query}} from './db';
         {module}
         export async function run(u,id,other,flag,xs,v) {{\n{body}\n}}"
    )
}

fn analyze(rules: &str, module: &str, body: &str) -> Finding {
    let snapshot = Snapshot::new(
        [(
            RepoPath::new("a.ts").unwrap(),
            FileEntry::new(source(module, body), Language::TypeScript),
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

/// The three Equal invalidation policies: the default triggers, none, and
/// field writes to another column only.
fn policies() -> [String; 3] {
    [
        RULES.to_owned(),
        format!("{RULES}[[predicate]]\nname=\"Equal\"\ninvalidated_by=[]\n"),
        format!("{RULES}[[predicate]]\nname=\"Equal\"\ninvalidated_by=[\"field_write:name\"]\n"),
    ]
}

/// Checks the verdict under all three policies, with the evidence shape the
/// verdict implies.
fn check_in(module: &str, body: &str, state: TaskState) {
    for rules in policies() {
        let f = analyze(&rules, module, body);
        assert_eq!(f.task.state, state, "{body}\n{rules}");
        let evidence = f.task.ledger.evidence_log().next().unwrap().body();
        assert_eq!(evidence.path_witness.is_some(), state == MISS, "{body}");
        assert_eq!(!evidence.fact_origins.is_empty(), state == PROOF, "{body}");
    }
}

fn check(body: &str, state: TaskState) {
    check_in("", body, state);
}

/// A field write between the check and the write takes the proof away under every policy, and
/// the same field write at the end does not.
fn only_between_counts(head: &str, write: &str) {
    let lost = TaskState::Unknown(vec![Cause::MayMutation]);
    check(&format!("{head} admin(u,id); {write}; {UPDATE}"), lost);
    check(&format!("{head} admin(u,id); {UPDATE}; {write}"), PROOF);
}

/// Checks one expected verdict per policy, in `policies()` order.
fn check_each(body: &str, states: [TaskState; 3]) {
    for (rules, state) in policies().iter().zip(states) {
        let f = analyze(rules, "", body);
        assert_eq!(f.task.state, state, "{body}\n{rules}");
        let evidence = f.task.ledger.evidence_log().next().unwrap().body();
        assert_eq!(evidence.path_witness.is_some(), state == MISS, "{body}");
        assert_eq!(!evidence.fact_origins.is_empty(), state == PROOF, "{body}");
    }
}

#[test]
fn heap_alias_literal_store_write_kills() {
    // The false proof this fixes: o.r is a, so a.id is `other` at the sink.
    check(
        "const a=await fetch(id); const o={r:a}; o.r.id=other; admin(u,id); save(a.id)",
        MISS,
    );
}

#[test]
fn heap_alias_copied_field_read_write_kills() {
    check(
        "const a=await fetch(id); const o={r:a}; const c=o.r; c.id=other; admin(u,id); save(a.id)",
        MISS,
    );
}

#[test]
fn heap_alias_parameter_field_store_write_kills() {
    check(
        "const a=await fetch(id); xs.r=a; xs.r.id=other; admin(u,id); save(a.id)",
        MISS,
    );
}

#[test]
fn heap_alias_reverse_write_kills_heap_read() {
    // The write goes through the stored value; the guarded and sunk value is
    // read back through the heap.
    check(
        "const o={r:xs}; admin(u,o.r.id); xs.id=other; save(o.r.id)",
        MISS,
    );
}

#[test]
fn heap_alias_opaque_result_write_kills() {
    // `wrap` is not imported, so the call is opaque and its result may be a.
    // The call already makes the verdict Unknown, on main and with the
    // heap-alias rule, so the rule does not change it.
    let body = "const a=await fetch(id); const c=wrap(a); admin(u,id); c.id=other; save(a.id)";
    for rules in policies() {
        let f = analyze(&rules, "", body);
        assert_eq!(
            f.task.state,
            TaskState::Unknown(vec![Cause::OpaqueCall]),
            "{rules}"
        );
    }
}

#[test]
fn heap_alias_fresh_local_write_counts_only_between() {
    // A fresh object that never escaped cannot be the loaded row, but no field write may stand
    // between the check and the write.
    only_between_counts("const a=await fetch(id); const n={k:1};", "n.id=other");
    // The value of `save` names no table, so there the proof is lost in every order.
    check(
        "const a=await fetch(id); const n={k:1}; admin(u,id); save(a.id); n.id=other",
        TaskState::Unknown(vec![Cause::UnboundResource]),
    );
}

#[test]
fn heap_alias_other_field_write_counts_only_between() {
    // Only the written field is bumped, so the key projection stays current. Under the default
    // and the `field_write:name` triggers the Equal fact dies: the input `id` is escaped
    // through the loader call, so a write through the heap may reach `id.name`, and the
    // field-write trigger on a fact argument fires on that heap-alias write (D719). Without
    // triggers the fact stays, but the write between the load and the use of the key is not
    // allowed either. This is a precision cost, never a false proof.
    let lost = TaskState::Unknown(vec![Cause::MayMutation]);
    let head = "const a=await fetch(id); const o={r:a};";
    for sink in ["save(a.id)", UPDATE] {
        check_each(
            &format!("{head} o.r.name=other; admin(u,id); {sink}"),
            [MISS, lost.clone(), MISS],
        );
    }
    check(
        &format!("{head} admin(u,id); {UPDATE}; o.r.name=other"),
        PROOF,
    );
}

#[test]
fn heap_alias_direct_other_field_write_counts_only_between() {
    // The paired bound: with no stored reference, a write to another field between the load
    // and the use of the key gives the same answer under every policy.
    let lost = TaskState::Unknown(vec![Cause::MayMutation]);
    let head = "const a=await fetch(id);";
    check(&format!("{head} a.name=other; admin(u,id); {UPDATE}"), lost);
    only_between_counts(head, "a.name=other");
}

#[test]
fn heap_alias_distinct_parameters_boundary() {
    // Two parameters may be the same object, so a write to one invalidates
    // the same field of another.
    check("admin(u,other.id); xs.id=v; save(other.id)", MISS);
}

#[test]
fn heap_alias_distinct_direct_parameters_boundary() {
    // The same with the guarded and the written parameter exchanged.
    check("admin(u,xs.id); other.id=v; save(xs.id)", MISS);
}

#[test]
fn heap_alias_nested_chain_write_kills() {
    check(
        "const a=await fetch(id); const o2={s:a}; xs.r=o2; xs.r.s.id=other; admin(u,id); save(a.id)",
        MISS,
    );
}

#[test]
fn heap_alias_array_element_write_kills() {
    check(
        "const a=await fetch(id); const arr=[a]; arr[0].id=other; admin(u,id); save(a.id)",
        MISS,
    );
}

#[test]
fn heap_alias_shared_lanes_never_prove() {
    // The shared tree-sitter route does not model these writes yet, so it
    // reports them as unsupported. The controls prove, but only if the write names the table.
    let unsupported = TaskState::Unknown(vec![Cause::UnsupportedConstruct]);
    for rules in policies() {
        let ts = "const a=await fetch(id); const o={r:a}; o.r.id=other; admin(u,id); save(a.id)";
        assert_eq!(shared_state(Grammar::Typescript, &rules, ts), unsupported);
        let unbound = TaskState::Unknown(vec![Cause::UnboundResource]);
        for (sink, state) in [("save(a.id)", &unbound), (UPDATE, &PROOF)] {
            let ts = format!("const a=await fetch(id); admin(u,id); {sink}");
            assert_eq!(&shared_state(Grammar::Typescript, &rules, &ts), state);
            let py = format!("a = await fetch(id)\nadmin(u, id)\n{sink}");
            assert_eq!(&shared_state(Grammar::Python, &rules, &py), state);
        }
        for py in [
            "a = await fetch(id)\no = {'r': a}\no['r'].id = other\nadmin(u, id)\nsave(a.id)",
            "a = await fetch(id)\no = Box(a)\no.r.id = other\nadmin(u, id)\nsave(a.id)",
            "a = await fetch(id)\nxs.r = a\nxs.r.id = other\nadmin(u, id)\nsave(a.id)",
        ] {
            assert_eq!(
                shared_state(Grammar::Python, &rules, py),
                unsupported,
                "{py}"
            );
        }
    }
}

#[test]
fn heap_alias_summarized_callee_write_kills() {
    // SUMMARY_NOTE
    check_in(
        "function setId(p,x){ p.id=x; }",
        "const a=await fetch(id); const o={r:a}; setId(o.r,other); admin(u,id); save(a.id)",
        MISS,
    );
}

/// The verdict of `run` on the shared tree-sitter route for `g`.
fn shared_state(g: Grammar, rules: &str, body: &str) -> TaskState {
    let (file, text, rules) = match g {
        Grammar::Python => (
            "a.py",
            format!(
                "from auth import admin\nfrom db import fetch, save, query\nasync def run(u, id, other, flag, xs, v):\n    {}\n",
                body.replace('\n', "\n    ")
            ),
            rules
                .replace("./auth", "auth")
                .replace("./db", "db")
                .replace("a.ts", "a.py"),
        ),
        _ => ("a.ts", source("", body), rules.to_owned()),
    };
    let parsed = policy::parse(&rules).expect("policy");
    let path = RepoPath::new(file).unwrap();
    let policy_path = RepoPath::new("policy.toml").unwrap();
    let language = match g {
        Grammar::Python => Language::Python,
        _ => Language::TypeScript,
    };
    let case = Snapshot::new(
        [(path.clone(), FileEntry::new(text.as_str(), language))].into(),
        Default::default(),
        Default::default(),
        PolicySource::new(policy_path.clone(), rules.as_str()),
    );
    let configuration = Snapshot::new(
        Default::default(),
        Default::default(),
        Default::default(),
        PolicySource::new(policy_path, rules.as_str()),
    );
    let mut inputs = cold::analyze(&configuration).expect("configuration").inputs;
    inputs.snapshot = *case.digest();
    let report = shared::report(g, &path, text.as_bytes(), &parsed, inputs).expect("report");
    let mut states: Vec<TaskState> = report
        .obligations
        .iter()
        .filter(|f| f.task.obligation.site.function().qualified_symbol() == "run")
        .map(|f| f.task.state.clone())
        .collect();
    assert_eq!(states.len(), 1, "{g:?} {body}: {states:?}");
    states.pop().unwrap()
}
