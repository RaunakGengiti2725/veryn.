//! Oxc route: array-pattern declarations and catch bindings reached only by
//! implicit failures lower to fresh opaque values (an `Unsupported` result),
//! so the rest of a handler closure is still analyzed. Mixed catch paths and
//! every other destructuring shape keep the rejection. All sources are inert
//! synthetic text analyzed in memory.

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
const SYMBOL: &str = "registerRoutes::<anon>";

const AUTH: &str =
    "export async function requireOwner(user: unknown, doc: unknown): Promise<void> {}\n";
const AUTH_JS: &str = "export async function requireOwner(user, doc) {}\n";
const DB: &str = r#"export async function one(pool: unknown, sql: string, params: unknown[]): Promise<unknown> { return null; }
export async function load(id: string): Promise<any> { return null; }
export function makeLimits(): any { return null; }
export function makeCheck(): any { return null; }
export const db = { async execute(sql: string, params: unknown[]): Promise<unknown> { return null; } };
"#;
const DB_JS: &str = r#"export async function one(pool, sql, params) { return null; }
export async function load(id) { return null; }
export function makeLimits() { return null; }
export function makeCheck() { return null; }
export const db = { async execute(sql, params) { return null; } };
"#;

/// The guard, the two sink forms and the table, then one entry rule per
/// sibling handler closure.
fn policy(closures: u32, ext: &str) -> String {
    let mut text = String::from(
        r#"schema_version = 0
[[guard]]
callee = { import = "./auth.js", name = "requireOwner" }
kind = "async_throws"
establishes = { pred = "Owner", args = ["arg:0", "arg:1"] }
[[implies]]
from = "Owner(p, r)"
to = "Allowed(p, 'read', r)"
[[loader]]
callee = { import = "./db.js", name = "load" }
returns_row = { table = "docs", key_arg = 0 }
[[sink]]
callee = { import = "./db.js", name = "one" }
sql_arg = 1
params_arg = 2
dialect = "postgres"
[sink.tables.docs]
key = "id"
action_for = { SELECT = "read" }
[[sink]]
callee = { import = "./db.js", name = "db", method = "execute" }
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.docs]
key = "id"
action_for = { SELECT = "read" }
"#,
    );
    for d in 0..closures {
        text.push_str(&format!(
            "[[entrypoint]]\nmatch = {{ file = \"src/r.{ext}\", symbol = \"{SYMBOL}\", disambiguator = {d} }}\nprincipal = \"param:0\"\n"
        ));
    }
    text
}

fn analyze_as(routes: &str, closures: u32, ext: &str) -> Report {
    let mut files = BTreeMap::new();
    let (auth, db, language) = if ext == "js" {
        (AUTH_JS, DB_JS, Language::JavaScript)
    } else {
        (AUTH, DB, Language::TypeScript)
    };
    for (name, text) in [("auth", auth), ("db", db), ("r", routes)] {
        files.insert(
            RepoPath::new(&format!("src/{name}.{ext}")).unwrap(),
            FileEntry::new(text, language),
        );
    }
    let source = PolicySource::new(RepoPath::new("policy.toml").unwrap(), policy(closures, ext));
    cold::analyze(&Snapshot::new(
        files,
        Default::default(),
        Default::default(),
        source,
    ))
    .unwrap()
}

/// Each obligation as (closure disambiguator, state), sorted.
fn rows(report: &Report) -> Vec<(u32, TaskState)> {
    let mut rows: Vec<_> = report
        .obligations
        .iter()
        .map(|f| {
            let root = &f.task.obligation.slice_root;
            assert_eq!(root.qualified_symbol(), SYMBOL, "{f:?}");
            (root.disambiguator(), f.task.state.clone())
        })
        .collect();
    rows.sort_by_key(|(d, s)| (*d, format!("{s:?}")));
    rows
}

/// The causes of the located unknown records of one closure.
fn causes(report: &Report, closure: u32) -> Vec<UnknownCause> {
    report
        .unknowns
        .iter()
        .filter(|u| {
            u.function
                .as_ref()
                .is_some_and(|k| k.qualified_symbol() == SYMBOL && k.disambiguator() == closure)
        })
        .map(|u| u.cause)
        .collect()
}

const HEAD: &str = "// Inert synthetic input for static analysis only.\nimport { one, load } from \"./db.js\";\nimport { requireOwner } from \"./auth.js\";\n";
const SQL: &str = "\"SELECT id FROM docs WHERE id = $1\"";

fn routes(ext: &str, handlers: &[&str]) -> String {
    let (app, request) = if ext == "js" {
        ("app, context", "request")
    } else {
        ("app: any, context: any", "request: any")
    };
    let mut text = format!("{HEAD}export function registerRoutes({app}) {{\n");
    for (i, body) in handlers.iter().enumerate() {
        text.push_str(&format!(
            "  app.get(\"/{i}\", async ({request}) => {{ {} }});\n",
            body.replace("SQL", SQL)
        ));
    }
    text.push_str("}\n");
    text
}

/// One handler closure per body, analyzed in one file; the state of each.
fn states(ext: &str, bodies: &[&str]) -> (Vec<TaskState>, Report) {
    let report = analyze_as(&routes(ext, bodies), bodies.len() as u32, ext);
    let rows = rows(&report);
    assert_eq!(rows.len(), bodies.len(), "one sink per closure: {rows:?}");
    for (i, (d, _)) in rows.iter().enumerate() {
        assert_eq!(*d, i as u32, "{rows:?}");
    }
    (rows.into_iter().map(|(_, s)| s).collect(), report)
}

/// The state of one handler under a guard that is not awaited.
fn sync_guard_state(body: &str) -> TaskState {
    let text = routes("ts", &[body]);
    let auth = AUTH.replace("async ", "").replace("Promise<void>", "void");
    let mut files = BTreeMap::new();
    for (name, text) in [("auth", auth.as_str()), ("db", DB), ("r", &text)] {
        files.insert(
            RepoPath::new(&format!("src/{name}.ts")).unwrap(),
            FileEntry::new(text, Language::TypeScript),
        );
    }
    let policy = policy(1, "ts").replace("\"async_throws\"", "\"throws\"");
    let report = cold::analyze(&Snapshot::new(
        files,
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), policy),
    ))
    .unwrap();
    let mut rows = rows(&report);
    assert_eq!(rows.len(), 1, "{rows:?}");
    rows.pop().unwrap().1
}

fn unknowns(causes: &[UnknownCause]) -> TaskState {
    TaskState::Unknown(causes.to_vec())
}

fn unknown(cause: UnknownCause) -> TaskState {
    TaskState::Unknown(vec![cause])
}

fn never_established(states: &[TaskState]) {
    assert!(states.iter().all(|s| *s != EUM), "{states:?}");
}

const ARRAY_GUARDED: &str = "const [x, y] = await loadPair(request.params.id); const doc = await load(\"1\"); await requireOwner(request, doc); await one(request.pool, SQL, [doc.id]);";
const CATCH_GUARDED: &str = "try { await risky(); } catch (err) { log(err); } const doc = await load(\"1\"); await requireOwner(request, doc); await one(request.pool, SQL, [doc.id]);";

const ARRAY_AFTER: &str = "const doc = await load(\"1\"); await requireOwner(request, doc); await one(request.pool, SQL, [doc.id]); const [x, y] = await loadPair(request.params.id);";
const CATCH_AFTER: &str = "const doc = await load(\"1\"); await requireOwner(request, doc); await one(request.pool, SQL, [doc.id]); try { await risky(); } catch (err) { log(err); }";

/// The state of one handler under the awaited guard.
fn state(body: &str) -> TaskState {
    states("ts", &[body]).0.pop().unwrap()
}

/// Unknown code runs before an awaited guard, so the user may have changed by the write.
fn between() -> TaskState {
    unknown(UnknownCause::MayMutation)
}

#[test]
fn f5c_array_pattern_proves_when_guarded() {
    // `loadPair` is given a part of the request, and it may change any other
    // part while the guard is awaited. Taking its answer apart runs unknown code
    // too, which costs the result before an awaited guard.
    let local = ARRAY_GUARDED.replace("request.params.id", "\"1\"");
    let (states, report) = states("ts", &[ARRAY_GUARDED, &local]);
    let given = unknowns(&[UnknownCause::OpaqueCall, UnknownCause::UnsupportedConstruct]);
    assert_eq!(states, vec![given, between()], "{:?}", causes(&report, 1));
    assert_eq!(state(ARRAY_AFTER), EUM);
    // With the values saved first, a guard that does not suspend and a pattern over a list
    // of the handler, nothing can change between the guard and the read.
    let saved = "const user = request; const pool = request.pool; const doc = await load(\"1\"); const [x, y] = await loadPair(\"1\"); requireOwner(user, doc); await one(pool, SQL, [doc.id]);";
    let own = saved.replace("await loadPair(\"1\")", "[1, 2]");
    assert_eq!(sync_guard_state(&own), EUM);
    let unguarded = own.replace("requireOwner(user, doc); ", "");
    assert_eq!(sync_guard_state(&unguarded), CANDIDATE);
    // The answer of unknown code may hold the row.
    let bound = unknown(UnknownCause::UnboundResource);
    assert_eq!(sync_guard_state(saved), bound);
    // The price: a call that is given a part of the request may change the user or the row
    // before the guard, also without the pattern.
    let given = saved.replace("loadPair(\"1\")", "loadPair(request.params.id)");
    let context = unknown(UnknownCause::ContextUnsupported);
    assert_eq!(sync_guard_state(&given), bound);
    let plain = given.replace("const [x, y]", "const pair");
    assert_eq!(sync_guard_state(&plain), context);
}

#[test]
fn f5c_array_pattern_missing_guard_is_candidate() {
    let (states, _) = states(
        "ts",
        &[
            "const [x, y] = await loadPair(request.params.id); const doc = await load(\"1\"); await one(request.pool, SQL, [doc.id]);",
            // Nothing of the caller is given away here.
            "const [x, y] = await loadPair(\"1\"); const doc = await load(\"1\"); await one(request.pool, SQL, [doc.id]);",
        ],
    );
    assert_eq!(
        states,
        vec![
            unknowns(&[UnknownCause::OpaqueCall, UnknownCause::UnsupportedConstruct]),
            CANDIDATE
        ]
    );
}

#[test]
fn f5c_array_pattern_wrong_resource_is_candidate() {
    let (states, _) = states(
        "ts",
        &[
            "const [x, y] = await loadPair(request.params.id); const doc = await load(\"1\"); await requireOwner(request, request.other); await one(request.pool, SQL, [doc.id]);",
            // Nothing of the caller is given away here.
            "const [x, y] = await loadPair(\"1\"); const doc = await load(\"1\"); await requireOwner(request, request.other); await one(request.pool, SQL, [doc.id]);",
        ],
    );
    assert_eq!(
        states,
        vec![
            unknowns(&[UnknownCause::OpaqueCall, UnknownCause::UnsupportedConstruct]),
            CANDIDATE
        ]
    );
}

#[test]
fn f5c_array_pattern_values_never_equal() {
    let (states, _) = states(
        "ts",
        &[
            "const [a, b] = load(); await requireOwner(request, a); await one(request.pool, SQL, [b]);",
            "const pair = load(); const [a] = pair; const [b] = pair; await requireOwner(request, a); await one(request.pool, SQL, [b]);",
        ],
    );
    never_established(&states);
    // Each element is a fresh escaped value that no request input names, so
    // the sink key binds to no resource: Unknown, never a proof.
    assert_eq!(states, vec![unknown(UnknownCause::UnboundResource); 2]);
}

#[test]
fn f5c_catch_implicit_proves_when_guarded() {
    // The caught value may hold a caller object, and `log` is given it.
    let local = CATCH_GUARDED.replace("log(err)", "log(\"failed\")");
    let (states, report) = states("ts", &[CATCH_GUARDED, &local]);
    let given = unknowns(&[UnknownCause::DynamicCall, UnknownCause::OpaqueCall]);
    assert_eq!(states, vec![given, between()], "{:?}", causes(&report, 1));
    // The catch binding itself costs nothing: a declared load in the `try` and an empty
    // handler, or the whole statement after the write.
    let own = "try { await load(\"2\"); } catch (err) { } const doc = await load(\"1\"); await requireOwner(request, doc); await one(request.pool, SQL, [doc.id]);";
    assert_eq!(state(own), EUM);
    let unguarded = own.replace("await requireOwner(request, doc); ", "");
    assert_eq!(state(&unguarded), CANDIDATE);
    assert_eq!(state(CATCH_AFTER), EUM);
    let saved = "const user = request; const pool = request.pool; const doc = await load(\"1\"); try { await risky(); } catch (err) { log(\"failed\"); } requireOwner(user, doc); await one(pool, SQL, [doc.id]);";
    assert_eq!(sync_guard_state(saved), EUM);
    // The price: `risky` may throw the request itself, and `log` may change it before the guard.
    let given = saved.replace("log(\"failed\")", "log(err)");
    let context = unknown(UnknownCause::ContextUnsupported);
    assert_eq!(sync_guard_state(&given), context);
}

#[test]
fn f5c_catch_implicit_missing_guard_is_candidate() {
    let (states, _) = states(
        "ts",
        &[
            "try { await risky(); } catch (err) { log(err); } const doc = await load(\"1\"); await one(request.pool, SQL, [doc.id]);",
        ],
    );
    assert_eq!(states, vec![CANDIDATE]);
}

#[test]
fn f5c_catch_payload_key_never_proves() {
    let (states, _) = states(
        "ts",
        &[
            "const doc = await load(\"1\"); await requireOwner(request, doc); try { await risky(); } catch (err) { await one(request.pool, SQL, [err.id]); }",
        ],
    );
    never_established(&states);
    // The payload is an unknown escaped value, so its field binds to no
    // request resource: Unknown, never a proof.
    assert_eq!(states, vec![unknown(UnknownCause::UnboundResource)]);
}

#[test]
fn f5c_catch_reassignment_invalidates() {
    let (states, _) = states(
        "ts",
        &[
            "let doc = await load(\"1\"); await requireOwner(request, doc); try { await risky(); } catch (err) { log(err); doc = request.other; } await one(request.pool, SQL, [doc.id]);",
            // Nothing of the caller is given away here.
            "let doc = await load(\"1\"); await requireOwner(request, doc); try { await risky(); } catch (err) { log(\"failed\"); doc = request.other; } await one(request.pool, SQL, [doc.id]);",
        ],
    );
    never_established(&states);
    assert_eq!(states, vec![unknown(UnknownCause::OpaqueCall), CANDIDATE]);
}

#[test]
fn f5c_catch_mixed_paths_stay_unknown() {
    let (states, report) = states(
        "ts",
        &[
            "const doc = await load(\"1\"); try { if (request.c) throw doc; await risky(); } catch (err) { log(err); } await requireOwner(request, doc); await one(request.pool, SQL, [doc.id]);",
        ],
    );
    assert_eq!(
        states,
        vec![TaskState::Unknown(vec![UnknownCause::UnsupportedConstruct])]
    );
    assert!(!causes(&report, 0).is_empty());
}

#[test]
fn f5c_js_array_pattern_and_catch_twins() {
    // Measured: this cold route records every JavaScript file as
    // SkippedFile, so a JavaScript twin yields no obligation and never a
    // proof. The fixes apply to the TypeScript (Oxc) route only; the
    // TypeScript states are the tests above.
    let report = analyze_as(&routes("js", &[ARRAY_GUARDED, CATCH_GUARDED]), 2, "js");
    assert!(report.obligations.is_empty());
    let skipped: Vec<_> = report
        .unknowns
        .iter()
        .map(|u| (u.path.as_str().to_string(), u.cause))
        .collect();
    assert_eq!(
        skipped,
        ["src/auth.js", "src/db.js", "src/r.js"]
            .map(|p| (p.to_string(), UnknownCause::SkippedFile))
            .to_vec()
    );
    // The SkippedFile records themselves: each one is a file-level record
    // (no function, no location) for a file the inventory still lists.
    assert!(
        report
            .unknowns
            .iter()
            .all(|u| u.function.is_none() && u.at.is_none()),
        "{:?}",
        report.unknowns
    );
    assert_eq!(
        report.coverage.files,
        ["src/auth.js", "src/db.js", "src/r.js"].map(|p| RepoPath::new(p).unwrap())
    );
    assert!(report.coverage.skipped_files.is_empty());
}

#[test]
fn f5c_catch_payload_alias_write_never_proves() {
    // The thrown value may be the resource itself, so a write through the
    // payload after the guard may change the guarded key: never a proof.
    let (states, _) = states(
        "ts",
        &[
            "const doc = await load(\"1\"); try { await risky(doc); } catch (err) { await requireOwner(request, doc.id); err.id = request.other; await one(request.pool, SQL, [doc.id]); }",
        ],
    );
    never_established(&states);
    assert_eq!(
        states,
        vec![TaskState::Unknown(vec![
            UnknownCause::OpaqueCall,
            UnknownCause::UnsupportedConstruct
        ])]
    );
}

#[test]
fn f5c_catch_after_throwing_guard_is_candidate() {
    // The handler runs only when the guard threw, so it never establishes.
    let (states, _) = states(
        "ts",
        &[
            "const doc = await load(\"1\"); try { await requireOwner(request, doc); } catch (err) { await one(request.pool, SQL, [doc.id]); }",
        ],
    );
    never_established(&states);
    assert_eq!(states, vec![CANDIDATE]);
}
