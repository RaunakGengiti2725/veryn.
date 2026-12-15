use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SiteKind},
    ir::{Instr, UnsupportedReason as Reason},
    report::Report,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState},
};
use veryn_lang::ts::lower;
use veryn_verify::cold;

const RULES: &str = r#"schema_version = 0
[[entrypoint]]
match={file="app.ts",export="run"}
principal="param:0"
[[guard]]
callee={import="./auth",name="requireOwner"}
kind="throws"
establishes={pred="Owner",args=["arg:0","arg:1"]}
[[implies]]
from="Owner(p,r)"
to="Allowed(p,'read',r)"
[[sink]]
callee={import="./db",name="one"}
sql_arg=1
params_arg=2
dialect="postgres"
[sink.tables.docs]
key="id"
action_for={SELECT="read"}
"#;
const PARAMS: &str = "principal,request,src,pool,arr,xs";
const MISS: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);
const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);

fn source(params: &str, body: &str, key: &str) -> String {
    format!(
        "import {{one,load}} from './db'; import {{requireOwner}} from './auth';\n\
         export function run({params}) {{\n{body}\n\
         one(pool, \"SELECT id FROM docs WHERE id = $1\", [{key}]);\n}}"
    )
}

fn analyze(text: &str) -> Report {
    let report = analyze_with_rules(text, RULES);
    assert_eq!(report.obligations.len(), 1, "{text}");
    report
}

fn analyze_with_rules(text: &str, rules: &str) -> Report {
    let snapshot = Snapshot::new(
        [(
            RepoPath::new("app.ts").unwrap(),
            FileEntry::new(text, Language::TypeScript),
        )]
        .into(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), rules),
    );
    cold::analyze(&snapshot).unwrap()
}

fn protected_source(binding: &str, handler: &str) -> String {
    format!(
        "import {{one}} from './db'; import {{requireOwner}} from './auth';
         export async function run(principal, ws, pool) {{
             try {{
                 {binding}
                 await requireOwner(principal, ws.id);
                 await one(pool, 'SELECT id FROM docs WHERE id = $1', [id]);
             }} {handler}
         }}"
    )
}

#[test]
fn destruct_inside_try_matches_twin() {
    // The Oxc route stops at any finalizer, even for an explicit field read.
    for (handler, expected) in [
        ("catch (e) {}", PROOF),
        (
            "finally {}",
            TaskState::Unknown(vec![UnknownCause::UnsupportedConstruct]),
        ),
    ] {
        let twin = analyze(&protected_source("const id = ws.id;", handler));
        assert_eq!(twin.obligations[0].task.state, expected, "{handler}");
        let report = analyze(&protected_source("const {id} = ws;", handler));
        assert_eq!(
            report.obligations[0].task.state,
            twin.obligations[0].task.state
        );
        assert_eq!(report.unknowns, twin.unknowns);
    }
}

#[test]
fn destruct_in_try_keeps_other_functions() {
    let text = protected_source("const {id} = ws;", "catch (e) {}")
        + "export function other(principal, id, pool) {
               requireOwner(principal, id);
               one(pool, 'SELECT id FROM docs WHERE id = $1', [id]);
           }";
    let rules = format!(
        "{RULES}\n[[entrypoint]]\nmatch={{file=\"app.ts\",export=\"other\"}}\nprincipal=\"param:0\"\n"
    );
    let report = analyze_with_rules(&text, &rules);
    assert_eq!(report.obligations.len(), 2, "{:?}", report.unknowns);
    assert!(report.obligations.iter().all(|o| o.task.state == PROOF));
    assert!(report.unknowns.is_empty());
}

fn check(body: &str, key: &str, expected: TaskState) {
    let report = analyze(&source(PARAMS, body, key));
    assert_eq!(
        report.obligations[0].task.state, expected,
        "{body} => {key}"
    );
    assert!(report.unknowns.is_empty(), "{body}: {:?}", report.unknowns);
}

#[test]
fn destruct_shorthand_binds_field() {
    check("const { id } = request.params;", "id", MISS);
    let text = "import {save} from 'db';function f(x){const {a}=x; save(x)}";
    let lowered = lower::file(&RepoPath::new("app.ts").unwrap(), text.as_bytes(), |_| {
        SiteKind::Call
    })
    .unwrap();
    let f = &lowered.module.functions()[0];
    assert!(f.unsupported().is_empty());
    let mut instrs = f.blocks().iter().flat_map(|b| b.instrs());
    assert!(instrs.any(|i| matches!(i, Instr::FieldRead { field, .. } if field.as_str() == "a")));
    assert!(instrs.any(|i| matches!(i, Instr::Call { site, .. } if site.callee_hint() == "save")));
}

#[test]
fn destruct_as_assertion_binds_field() {
    for init in [
        "request.params as { id: string }",
        "request.params!",
        "request.params satisfies {id: string}",
    ] {
        check(&format!("const {{ id }} = {init};"), "id", MISS);
    }
}

#[test]
fn destruct_guard_then_sink_proves() {
    let body = "const { user, docId, otherId } = request.body; requireOwner(principal, docId);";
    check(body, "docId", PROOF);
    check(body, "otherId", MISS);
    check(
        "const { user, docId } = request.body; requireOwner(user, docId);",
        "docId",
        MISS,
    );
}

#[test]
fn destruct_rename_reads_the_key() {
    for pattern in ["a: x, b: y", "'a': x, 'b': y"] {
        let body = format!("const {{ {pattern} }} = src; requireOwner(principal, x);");
        check(&body, "y", MISS);
        check(&body, "src.a", PROOF);
    }
}

#[test]
fn destruct_rebound_stays_negative() {
    check(
        "let { docId } = request.body; requireOwner(principal, docId); docId = request.query.other;",
        "docId",
        MISS,
    );
}

#[test]
fn destruct_rejected_shapes_unchanged() {
    use Reason::{ControlFlow, Destructuring};
    for (params, body, reason, at) in [
        (PARAMS, "const { a = 1 } = src;", Destructuring, "3:7"),
        (PARAMS, "const { a, ...r } = src;", Destructuring, "3:7"),
        (PARAMS, "const { b: { a } } = src;", Destructuring, "3:7"),
        (PARAMS, "const { ['a']: a } = src;", Destructuring, "3:7"),
        (PARAMS, "const { 0: a } = src;", Destructuring, "3:7"),
        (PARAMS, "var { a } = src;", Destructuring, "3:5"),
        (PARAMS, "for (const { a } of xs) {}", ControlFlow, "3:6"),
        (
            PARAMS,
            "for (const { a } = src; false;) {}",
            Destructuring,
            "3:12",
        ),
        ("principal,{ a },src,pool", "", Destructuring, "2:31"),
        (PARAMS, "let a; ({ a } = src);", Destructuring, "3:9"),
    ] {
        let text = source(params, body, "src.id");
        let report = analyze(&text);
        let lowered = lower::file(&RepoPath::new("app.ts").unwrap(), text.as_bytes(), |_| {
            SiteKind::Call
        })
        .unwrap();
        let sites = lowered.module.functions()[0].unsupported();
        assert!(
            !sites.is_empty() && sites.iter().all(|site| site.reason == reason),
            "{text}"
        );
        assert_eq!(
            report.obligations[0].task.state,
            TaskState::Unknown(vec![UnknownCause::UnsupportedConstruct])
        );
        assert_eq!(report.unknowns.len(), 1);
        let unknown = report.unknowns.iter().next().unwrap();
        assert_eq!(unknown.cause, UnknownCause::UnsupportedConstruct);
        assert_eq!(
            unknown.at.as_ref().unwrap().to_string(),
            format!("app.ts:{at}")
        );
    }
}

#[test]
fn destruct_mixed_declaration_list() {
    // Array-pattern declarations lower element by element, so an unguarded
    // read is a candidate instead of a stop. Each element is still an opaque
    // destructuring result, so the report keeps one unknown at the element.
    // Reading the elements of a parameter gives it away, and it may reach `src`.
    let given = TaskState::Unknown(vec![UnknownCause::UnsupportedConstruct]);
    for (body, key, at, state) in [
        ("const [a] = arr;", "src.id", "app.ts:3:8", given.clone()),
        ("const { a } = src, [b] = arr;", "a", "app.ts:3:21", given),
        ("const [a] = [1];", "src.id", "app.ts:3:8", MISS),
        ("const { a } = src, [b] = [1];", "a", "app.ts:3:21", MISS),
    ] {
        let report = analyze(&source(PARAMS, body, key));
        assert_eq!(report.obligations[0].task.state, state, "{body}");
        assert_eq!(report.unknowns.len(), 1, "{body}");
        let unknown = report.unknowns.iter().next().unwrap();
        assert_eq!(unknown.cause, UnknownCause::UnsupportedConstruct, "{body}");
        assert_eq!(unknown.at.as_ref().unwrap().to_string(), at, "{body}");
    }
}

#[test]
fn destruct_tdz_is_local_to_the_function() {
    let text = source(PARAMS, "const { id } = id;", "id");
    let report = analyze(&text);
    assert_eq!(
        report.obligations[0].task.state,
        TaskState::Unknown(vec![UnknownCause::UnsupportedConstruct])
    );
    let lowered = lower::file(&RepoPath::new("app.ts").unwrap(), text.as_bytes(), |_| {
        SiteKind::Call
    })
    .unwrap();
    assert!(
        lowered.module.functions()[0]
            .unsupported()
            .iter()
            .any(|site| site.reason == Reason::ControlFlow)
    );
}

#[test]
fn destruct_initializer_evaluated_once() {
    for pattern in ["id", "id, name"] {
        let text = source(
            PARAMS,
            &format!("const {{ {pattern} }} = load(request);"),
            "id",
        );
        let lowered = lower::file(&RepoPath::new("app.ts").unwrap(), text.as_bytes(), |_| {
            SiteKind::Call
        })
        .unwrap();
        let f = &lowered.module.functions()[0];
        let calls = f
            .blocks()
            .iter()
            .flat_map(|b| b.instrs())
            .filter(|i| matches!(i, Instr::Call { site, .. } if site.callee_hint() == "load"))
            .count();
        assert_eq!(calls, 1);
    }
}
