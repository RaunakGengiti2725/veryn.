//! Oxc route: `??`, optional chains and pure operators, checked at the
//! verdict level. A joined value, a call reached only through an optional
//! link, and an operator result must keep the precision their semantics
//! allow, and never more. All sources are inert synthetic text analyzed in
//! memory.

use std::collections::BTreeMap;
use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    report::Report,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState},
};
use veryn_verify::cold;

const EUM: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const CANDIDATE: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);

const AUTH: &str = "export function requireOwner(user: any, id: any): void {}\n";
const DB: &str = "export async function one(pool: any, sql: string, params: any[]): Promise<any> {\n  return null;\n}\n";

const POLICY: &str = r#"schema_version = 0
[[guard]]
callee = { import = "./auth", name = "requireOwner" }
kind = "throws"
establishes = { pred = "Owner", args = ["arg:0", "arg:1"] }
[[implies]]
from = "Owner(p, r)"
to = "Allowed(p, 'read', r)"
[[sink]]
callee = { import = "./db", name = "one" }
sql_arg = 1
params_arg = 2
dialect = "postgres"
[sink.tables.docs]
key = "id"
action_for = { SELECT = "read" }
[[entrypoint]]
match = { file = "app.ts", export = "run" }
principal = "param:0"
"#;

/// The guard then the sink on `docId`, the shape most cases start from.
const GUARDED: &str =
    "const docId = req.params.id; await requireOwner(user, docId); await one(pool, SQL, [docId]);";

/// The keyed query. It is passed as a literal at the sink: the Oxc route
/// does not resolve a `const` holding the SQL text (UnresolvedSql).
const SQL: &str = "\"SELECT id FROM docs WHERE id = $1\"";

/// The `app.ts` text of one case: extra imports, then `run` with `body`,
/// where `SQL` in `body` stands for the keyed query literal.
fn source(imports: &str, body: &str) -> String {
    format!(
        "// Inert synthetic input for static analysis only.\nimport {{ requireOwner }} from \"./auth\";\nimport {{ one }} from \"./db\";\n{imports}export async function run(user: any, req: any, maybe: any, hooks: any, pool: any) {{\n  {}\n}}\n",
        body.replace("SQL", SQL)
    )
}

/// One analyzed case: its source, its single obligation's state, and the
/// located unknown records of `run` as (line, column, cause).
struct Case {
    src: String,
    state: TaskState,
    records: Vec<(u32, u32, UnknownCause)>,
}

fn case_with(imports: &str, body: &str) -> Case {
    let src = source(imports, body);
    let mut files = BTreeMap::new();
    for (name, text) in [("auth.ts", AUTH), ("db.ts", DB), ("app.ts", src.as_str())] {
        files.insert(
            RepoPath::new(name).unwrap(),
            FileEntry::new(text, Language::TypeScript),
        );
    }
    let policy = PolicySource::new(RepoPath::new("policy.toml").unwrap(), POLICY.to_string());
    let report: Report = cold::analyze(&Snapshot::new(
        files,
        Default::default(),
        Default::default(),
        policy,
    ))
    .unwrap();
    assert!(
        report.unknowns.iter().all(|u| u.function.is_some()),
        "no file-level unknown in {body}: {:?}",
        report.unknowns
    );
    let [ob] = report.obligations.as_slice() else {
        panic!("one obligation in {body}: {:?}", report.obligations)
    };
    let records = report
        .unknowns
        .iter()
        .filter(|u| {
            u.function
                .as_ref()
                .is_some_and(|k| k.qualified_symbol() == "run")
        })
        .map(|u| {
            let at = u.at.as_ref().expect("a function record is located");
            (at.line().get(), at.column().get(), u.cause)
        })
        .collect();
    Case {
        state: ob.task.state.clone(),
        src,
        records,
    }
}

fn case(body: &str) -> Case {
    case_with("", body)
}

/// 1-based (line, column) of the first `needle` in `text`.
fn position(text: &str, needle: &str) -> (u32, u32) {
    let at = text.find(needle).unwrap_or_else(|| panic!("{needle}"));
    let line = text[..at].matches('\n').count() as u32 + 1;
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    (line, (at - start) as u32 + 1)
}

fn unknown(causes: &[UnknownCause]) -> TaskState {
    TaskState::Unknown(causes.to_vec())
}

const AUTH_NS: &str = "import * as auth from \"./auth\";\n";
const MISSING: &str = "import { load } from \"./missing\";\n";

/// A state that must not be a proof: pin it exactly and also say why.
fn never_proof(c: &Case, want: TaskState) {
    assert_ne!(c.state, EUM, "FALSE PROOF: {}", c.src);
    assert_eq!(c.state, want, "{}", c.src);
}

/// The one located UnsupportedConstruct record of `run`, at `needle`.
fn record_at(c: &Case, needle: &str) {
    let (line, column) = position(&c.src, needle);
    assert_eq!(
        c.records,
        vec![(line, column, UnknownCause::UnsupportedConstruct)],
        "{}",
        c.src
    );
}

#[test]
fn nullish_join_value() {
    // The joined value is the goal value only when both arms are guarded.
    let pos = case(
        "const id = req.params.id ?? req.query.id; await requireOwner(user, id); await one(pool, SQL, [id]);",
    );
    assert_eq!(pos.state, EUM, "{}", pos.src);
    assert_eq!(pos.records, vec![]);
    let neg = case(
        "const id = req.params.id ?? req.query.id; await requireOwner(user, req.params.id); await one(pool, SQL, [id]);",
    );
    never_proof(&neg, CANDIDATE);
    assert_eq!(neg.records, vec![]);
}

#[test]
fn nullish_right_runs_on_one_arm() {
    // The right operand runs only when the left is nullish, so the guard
    // inside it is not on every path to the sink.
    let right = case(
        "const docId = req.params.id; const ok = maybe ?? await requireOwner(user, docId); await one(pool, SQL, [docId]);",
    );
    never_proof(&right, CANDIDATE);
    assert_eq!(right.records, vec![]);
    let control = case(GUARDED);
    assert_eq!(control.state, EUM, "{}", control.src);
    assert_eq!(control.records, vec![]);
}

#[test]
fn optional_read_value() {
    let pos = case(
        "const id = req.params?.id; await requireOwner(user, id); await one(pool, SQL, [id]);",
    );
    assert_eq!(pos.state, EUM, "{}", pos.src);
    assert_eq!(pos.records, vec![]);
    // Two different optional reads are two different values.
    let neg =
        case("await requireOwner(user, req.params?.id); await one(pool, SQL, [req.query?.id]);");
    never_proof(&neg, CANDIDATE);
    assert_eq!(neg.records, vec![]);
}

#[test]
fn optional_call_runs_on_one_arm() {
    // An optional call is skipped when its callee is nullish, so the witness
    // path through the nullish arm reaches the sink unguarded.
    let direct = case(
        "const docId = req.params.id; await requireOwner?.(user, docId); await one(pool, SQL, [docId]);",
    );
    never_proof(&direct, CANDIDATE);
    record_at(&direct, "requireOwner?.(user, docId)");
    let member = case_with(
        AUTH_NS,
        "const docId = req.params.id; await auth?.requireOwner(user, docId); await one(pool, SQL, [docId]);",
    );
    never_proof(&member, CANDIDATE);
    record_at(&member, "auth?.requireOwner(user, docId)");
}

#[test]
fn optional_chain_bypasses_arguments() {
    // When `hooks` is nullish the arguments, and the guard in them, never run.
    let c = case(
        "const docId = req.params.id; hooks?.notify(await requireOwner(user, docId)); await one(pool, SQL, [docId]);",
    );
    never_proof(&c, CANDIDATE);
    assert_eq!(c.records, vec![]);
}

/// The packet's operator lines, then lines whose operand is the goal value
/// itself: only those detect an operator that would consume its operands.
const PURE: &[&str] = &[
    "const k = req.count * 2 - 1;",
    "const k = req.limit > 10;",
    "const k = req.a === req.b;",
    "const k = req.a == req.b;",
    "const k = req.a !== req.b;",
    "const k = (req.flags & 4) | 1;",
    "const k = typeof req.x === \"string\";",
    "const k = -req.n;",
    "const k = docId === \"x\";",
    "const k = typeof docId;",
    "const k = -docId;",
    "const k = docId > user;",
];

#[test]
fn pure_operators_keep_precision() {
    let control = case(GUARDED);
    assert_eq!(control.state, EUM, "{}", control.src);
    for line in PURE {
        // Between the check and the statement an operator costs the result: it may run a
        // method of its operand, such as `valueOf`. Before the check and after the statement
        // it costs nothing.
        for (body, state) in [
            (
                format!(
                    "const docId = req.params.id; {line} await requireOwner(user, docId); await one(pool, SQL, [docId]);"
                ),
                control.state.clone(),
            ),
            (
                format!(
                    "const docId = req.params.id; await requireOwner(user, docId); {line} await one(pool, SQL, [docId]);"
                ),
                unknown(&[UnknownCause::MayMutation]),
            ),
            (
                format!(
                    "const docId = req.params.id; await requireOwner(user, docId); await one(pool, SQL, [docId]); {line}"
                ),
                control.state.clone(),
            ),
        ] {
            let c = case(&body);
            assert_eq!(c.state, state, "{}", c.src);
            // The operator leaves only located records inside its own line.
            let (row, start) = position(&c.src, line);
            let end = start + line.len() as u32;
            assert!(!c.records.is_empty(), "{}", c.src);
            for (l, column, cause) in &c.records {
                assert_eq!(
                    (*l, *cause),
                    (row, UnknownCause::UnsupportedConstruct),
                    "{}",
                    c.src
                );
                assert!((start..end).contains(column), "{}", c.src);
            }
        }
    }
}

#[test]
fn pure_operator_never_establishes() {
    // A comparison is not a guard, even one that looks like an owner check.
    let c = case(
        "const doc = req.doc; if (doc.ownerId === user.id) { await one(pool, SQL, [doc.id]); }",
    );
    never_proof(&c, CANDIDATE);
    record_at(&c, "doc.ownerId === user.id");
}

#[test]
fn unchanged_forms() {
    // These forms are not part of the new lowering: the same pins hold with
    // and without it. The last two use the goal value as an operand.
    use UnknownCause::UnsupportedConstruct as Uc;
    let unknown_uc = unknown(&[Uc]);
    for (form, at) in [
        ("const k = \"a\" in req;", &["\"a\" in req"][..]),
        (
            "const k = req instanceof Object;",
            &["req instanceof Object", "Object;"][..],
        ),
        ("delete req.x;", &["delete req.x;"][..]),
        ("req.x ??= 1;", &["req.x ??= 1;"][..]),
        ("const k = docId in user;", &["docId in user"][..]),
        (
            "const k = docId instanceof Object;",
            &["docId instanceof Object", "Object;"][..],
        ),
    ] {
        let c = case(&format!(
            "const docId = req.params.id; await requireOwner(user, docId); {form} await one(pool, SQL, [docId]);"
        ));
        never_proof(&c, unknown_uc.clone());
        let want: Vec<_> = at
            .iter()
            .map(|needle| {
                let (line, column) = position(&c.src, needle);
                (line, column, Uc)
            })
            .collect();
        assert_eq!(c.records, want, "{}", c.src);
    }
    let concat = case(
        "const docId = req.params.id; await requireOwner(user, docId); await one(pool, \"SELECT id FROM docs WHERE id = \" + req.id, []);",
    );
    never_proof(&concat, unknown(&[UnknownCause::UnresolvedSql]));
    record_at(&concat, "\"SELECT id FROM docs WHERE id = \" + req.id");
}

#[test]
fn operand_calls_still_run() {
    // The unresolved import's call inside an operator still runs and still
    // makes the result unknown: the same OpaqueCall cause as the plain call.
    // The operator adds its own located record, as every pure operator does
    // (see pure_operators_keep_precision), so the cause set gains
    // UnsupportedConstruct; splitting the call out gives the same result.
    use UnknownCause::{OpaqueCall, UnsupportedConstruct};
    let plain = case_with(
        MISSING,
        "const docId = req.params.id; await requireOwner(user, docId); const n = await load(req); await one(pool, SQL, [docId]);",
    );
    never_proof(&plain, unknown(&[OpaqueCall]));
    assert_eq!(plain.records, vec![]);
    let inside = case_with(
        MISSING,
        "const docId = req.params.id; await requireOwner(user, docId); const n = (await load(req)) > 0; await one(pool, SQL, [docId]);",
    );
    never_proof(&inside, unknown(&[OpaqueCall, UnsupportedConstruct]));
    record_at(&inside, "(await load(req)) > 0");
    let split = case_with(
        MISSING,
        "const docId = req.params.id; await requireOwner(user, docId); const v = await load(req); const n = v > 0; await one(pool, SQL, [docId]);",
    );
    never_proof(&split, unknown(&[OpaqueCall, UnsupportedConstruct]));
    record_at(&split, "v > 0");
}
