//! Oxc route: a handler closure that reads a binding of an enclosing function
//! or of the module. An eligible captured read lowers to a fresh opaque value
//! (an `Unsupported` expression result with no operands), so the rest of the
//! body is still analyzed; anything the frontend cannot show initialized and
//! unaliased keeps the rejection. All sources are inert synthetic text
//! analyzed in memory.

use std::collections::BTreeMap;
use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SiteKind},
    ir::{Callee, FunctionIr, Instr, Terminator, UnsupportedReason},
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
const DB: &str = r#"export async function one(pool: unknown, sql: string, params: unknown[]): Promise<unknown> { return null; }
export async function load(id: string): Promise<any> { return null; }
export function makeLimits(): any { return null; }
export function makeCheck(): any { return null; }
export const db = { async execute(sql: string, params: unknown[]): Promise<unknown> { return null; } };
"#;

/// The guard, the two sink forms and the table, then one entry rule per
/// sibling handler closure.
fn policy(closures: u32) -> String {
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
            "[[entrypoint]]\nmatch = {{ file = \"src/r.ts\", symbol = \"{SYMBOL}\", disambiguator = {d} }}\nprincipal = \"param:0\"\n"
        ));
    }
    text
}

fn analyze(routes: &str, closures: u32) -> Report {
    let mut files = BTreeMap::new();
    for (name, text) in [
        ("src/auth.ts", AUTH),
        ("src/db.ts", DB),
        ("src/r.ts", routes),
    ] {
        files.insert(
            RepoPath::new(name).unwrap(),
            FileEntry::new(text, Language::TypeScript),
        );
    }
    let source = PolicySource::new(RepoPath::new("policy.toml").unwrap(), policy(closures));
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

/// The located unknown records of one closure as (line, column, cause).
fn records(report: &Report, closure: u32) -> Vec<(u32, u32, UnknownCause)> {
    report
        .unknowns
        .iter()
        .filter(|u| {
            u.function
                .as_ref()
                .is_some_and(|k| k.qualified_symbol() == SYMBOL && k.disambiguator() == closure)
        })
        .map(|u| {
            let at = u.at.as_ref().expect("a closure record is located");
            (at.line().get(), at.column().get(), u.cause)
        })
        .collect()
}

fn lower(src: &str) -> veryn_lang::ts::lower::Lowered {
    veryn_lang::ts::lower::file(&RepoPath::new("src/r.ts").unwrap(), src.as_bytes(), |_| {
        SiteKind::Call
    })
    .unwrap()
}

fn closure_ir(lowered: &veryn_lang::ts::lower::Lowered, closure: u32) -> &FunctionIr {
    lowered
        .module
        .functions()
        .iter()
        .find(|f| f.key().qualified_symbol() == SYMBOL && f.key().disambiguator() == closure)
        .unwrap()
}

/// 1-based (line, column) of the `nth` occurrence of `needle` in `text`.
fn position(text: &str, needle: &str, nth: usize) -> (u32, u32) {
    let at = text
        .match_indices(needle)
        .nth(nth)
        .unwrap_or_else(|| panic!("{needle} #{nth}"))
        .0;
    let line = text[..at].matches('\n').count() as u32 + 1;
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    (line, (at - start) as u32 + 1)
}

fn unknown(cause: UnknownCause) -> TaskState {
    TaskState::Unknown(vec![cause])
}

fn never_established(rows: &[(u32, TaskState)]) {
    assert!(rows.iter().all(|(_, s)| *s != EUM), "{rows:?}");
}

const HEAD: &str = "// Inert synthetic input for static analysis only.\nimport { one, db, load, makeLimits, makeCheck } from \"./db.js\";\nimport { requireOwner } from \"./auth.js\";\n";
const SQL: &str = "\"SELECT id FROM docs WHERE id = $1\"";

fn routes(module: &str, handlers: &[&str]) -> String {
    let mut text =
        format!("{HEAD}{module}export function registerRoutes(app: any, context: any) {{\n");
    for (i, body) in handlers.iter().enumerate() {
        text.push_str(&format!(
            "  app.get(\"/{i}\", async (request: any) => {{ {} }});\n",
            body.replace("SQL", SQL)
        ));
    }
    text.push_str("}\n");
    text
}

#[test]
fn capture_param_read_lowers() {
    let src = routes(
        "",
        &[
            "await one(context.pool, SQL, [request.params.id]);",
            "await one(request.pool, SQL, [request.params.id]);",
        ],
    );
    let report = analyze(&src, 2);
    assert_eq!(rows(&report), vec![(0, CANDIDATE), (1, CANDIDATE)]);
    // The read itself is the only located record: an opaque value, never a
    // stop. The no-capture control has none.
    assert_eq!(
        records(&report, 0),
        vec![{
            let (line, column) = position(&src, "context.pool", 0);
            (line, column, UnknownCause::UnsupportedConstruct)
        }]
    );
    assert_eq!(records(&report, 1), vec![]);
}

#[test]
fn capture_module_call_const_lowers() {
    // A type merged into the const name is not a second value declaration.
    let src = routes(
        "const Limits = makeLimits();\nconst Shape = makeLimits();\ntype Shape = { ok: boolean };\n",
        &[
            "const doc = await load(\"1\"); await requireOwner(request, doc); Limits.check(request.body); await one(request.pool, SQL, [doc.id]);",
            "const doc = await load(\"1\"); await requireOwner(request, doc); request.limits.check(request.body); await one(request.pool, SQL, [doc.id]);",
            "const doc = await load(\"1\"); await requireOwner(request, doc); Shape.check(request.body); await one(request.pool, SQL, [doc.id]);",
            "const doc = await load(\"1\"); Limits.check(request.body); await one(request.pool, SQL, [doc.id]);",
            "const doc = await load(\"1\"); request.limits.check(request.body); await one(request.pool, SQL, [doc.id]);",
            "const doc = await load(\"1\"); await requireOwner(request, doc); const limits = makeLimits(); limits.check(\"b\"); await one(request.pool, SQL, [doc.id]);",
            "const limits = makeLimits(); const doc = await load(\"1\"); limits.check(\"b\"); await one(request.pool, SQL, [doc.id]);",
            "const doc = await load(\"1\"); await requireOwner(request, doc); await one(request.pool, SQL, [doc.id]); const limits = makeLimits(); limits.check(\"b\");",
            "const limits = makeLimits(); const doc = await load(\"1\"); await requireOwner(request, doc); await one(request.pool, SQL, [doc.id]); limits.check(\"b\");",
        ],
    );
    let report = analyze(&src, 9);
    // A method that is given the body of the request may change the request, which is the user
    // here. A call to unknown code between the check and the write costs the result, and so does
    // `makeLimits` before an awaited check. After the write such calls cost nothing.
    let given = TaskState::Unknown(vec![UnknownCause::OpaqueCall]);
    let mut want: Vec<_> = (0..5).map(|row| (row, given.clone())).collect();
    let changed = unknown(UnknownCause::MayMutation);
    want.extend([(5, changed.clone()), (6, CANDIDATE), (7, EUM), (8, changed)]);
    assert_eq!(rows(&report), want);
}

#[test]
fn capture_reads_never_equal() {
    let src = routes(
        "const Doc = makeLimits();\n",
        &[
            "await requireOwner(request, context.doc); await one(request.pool, SQL, [context.doc]);",
            "await requireOwner(request, Doc); await one(request.pool, SQL, [Doc]);",
            "const doc = await load(\"1\"); await requireOwner(request, doc); await one(request.pool, SQL, [doc.id]);",
        ],
    );
    let report = analyze(&src, 3);
    let got = rows(&report);
    never_established(&got[..2]);
    assert_eq!(
        got,
        vec![
            (0, unknown(UnknownCause::UnboundResource)),
            (1, unknown(UnknownCause::UnboundResource)),
            (2, EUM)
        ]
    );
    // Each read is its own fresh definition: two instructions, two results.
    let lowered = lower(&src);
    for closure in [0, 1] {
        let function = closure_ir(&lowered, closure);
        let dsts: Vec<_> = function
            .blocks()
            .iter()
            .flat_map(|b| b.instrs())
            .filter_map(|i| match i {
                Instr::Unsupported {
                    dst: Some(dst),
                    reason: UnsupportedReason::CapturedRead,
                    operands,
                } if operands.is_empty() => Some(*dst),
                _ => None,
            })
            .collect();
        assert_eq!(dsts.len(), 2, "closure {closure}: {dsts:?}");
        assert_ne!(dsts[0], dsts[1], "closure {closure}");
    }
}

#[test]
fn capture_call_is_dynamic() {
    let src = routes(
        "const check = makeCheck();\n",
        &[
            "const doc = request.doc; await check(request, doc); await one(request.pool, SQL, [doc]);",
            "const doc = request.doc; await requireOwner(request, doc); check(request, doc); await one(request.pool, SQL, [doc]);",
        ],
    );
    let report = analyze(&src, 2);
    let got = rows(&report);
    never_established(&got);
    assert_eq!(
        got,
        vec![
            (0, unknown(UnknownCause::DynamicCall)),
            (1, unknown(UnknownCause::DynamicCall))
        ]
    );
}

#[test]
fn capture_import_alias_stays_rejected() {
    let src = routes(
        "const store = db;\nconst run = one;\nconst owner = requireOwner;\nconst inner = db.execute;\n",
        &[
            "const id = request.params.id; await store.execute(SQL, [id]);",
            "const id = request.params.id; await run(request.pool, SQL, [id]);",
            "const doc = request.doc; await owner(request, doc); await one(request.pool, SQL, [doc]);",
            "const id = request.params.id; await inner(SQL, [id]);",
        ],
    );
    let report = analyze(&src, 4);
    let got = rows(&report);
    never_established(&got);
    // The aliased sink calls are not index-resolved, so only the direct sink
    // in closure 2 is an obligation; it stays behind the rejected read.
    assert_eq!(got, vec![(2, unknown(UnknownCause::UnsupportedConstruct))]);
    // Never silence: each alias read is a located record in its closure.
    for (closure, needle) in [
        (0, "store.execute"),
        (1, "run("),
        (2, "owner("),
        (3, "inner("),
    ] {
        let (line, column) = position(&src, needle, 0);
        assert_eq!(
            records(&report, closure),
            vec![(line, column, UnknownCause::UnsupportedConstruct)],
            "closure {closure}"
        );
    }
    // The rejection ends the body at the read: the aliased call is never
    // lowered as a call on an opaque value, where the sink would be missed.
    let lowered = lower(&src);
    for closure in 0..4 {
        let function = closure_ir(&lowered, closure);
        assert!(
            function.blocks().iter().any(|b| matches!(
                b.terminator(),
                Terminator::Unknown(UnsupportedReason::Expression)
            )),
            "closure {closure}"
        );
        assert!(
            !function.blocks().iter().flat_map(|b| b.instrs()).any(|i| matches!(
                i,
                Instr::Call { callee: Callee::Opaque { name, .. } | Callee::Import { imported_name: name, .. }, .. }
                    if ["execute", "run", "owner", "inner", "one", "requireOwner"].contains(&name.as_str())
            ) || matches!(i, Instr::Call { callee: Callee::Dynamic(_), .. })),
            "closure {closure}"
        );
    }
}

#[test]
fn capture_write_stays_rejected() {
    let src = routes(
        "let count = makeLimits();\n",
        &[
            "count = count + 1; await one(request.pool, SQL, [request.params.id]);",
            "context = request; await one(request.pool, SQL, [request.params.id]);",
            "const n = count; count += 1; await one(request.pool, SQL, [request.params.id]);",
            // Only a nested closure writes it; the read itself is rejected.
            "const n = count; const reset = () => { count = 0; }; await one(request.pool, SQL, [request.params.id]);",
        ],
    );
    let report = analyze(&src, 4);
    let rejected = unknown(UnknownCause::UnsupportedConstruct);
    assert_eq!(
        rows(&report),
        (0..4).map(|d| (d, rejected.clone())).collect::<Vec<_>>()
    );
    let (line, column) = position(&src, "count; const reset", 0);
    assert_eq!(
        records(&report, 3),
        vec![(line, column, UnknownCause::UnsupportedConstruct)]
    );
}

#[test]
fn capture_written_elsewhere_stays_rejected() {
    // A write outside the handler can store an import into the binding
    // before the read: a module function, the enclosing function, or a
    // reassigned parameter. A fresh opaque read there would hide the sink.
    let src = format!(
        "{HEAD}let store = makeLimits();
let kept = makeLimits();
export function reset() {{ kept = db; }}
export function registerRoutes(app: any, context: any) {{
  store = db;
  context = db;
  app.get(\"/0\", async (request: any) => {{ await store.execute({SQL}, [request.params.id]); }});
  app.get(\"/1\", async (request: any) => {{ await context.execute({SQL}, [request.params.id]); }});
  app.get(\"/2\", async (request: any) => {{ await kept.execute({SQL}, [request.params.id]); }});
}}
"
    );
    let report = analyze(&src, 3);
    let got = rows(&report);
    never_established(&got);
    assert_eq!(got, vec![]);
    for (closure, needle) in [
        (0, "store.execute"),
        (1, "context.execute"),
        (2, "kept.execute"),
    ] {
        let (line, column) = position(&src, needle, 0);
        assert_eq!(
            records(&report, closure),
            vec![(line, column, UnknownCause::UnsupportedConstruct)],
            "closure {closure}"
        );
    }
    let lowered = lower(&src);
    for closure in 0..3 {
        let function = closure_ir(&lowered, closure);
        assert!(
            function.blocks().iter().any(|b| matches!(
                b.terminator(),
                Terminator::Unknown(UnsupportedReason::Expression)
            )),
            "closure {closure}"
        );
        assert!(
            !function
                .blocks()
                .iter()
                .flat_map(|b| b.instrs())
                .any(|i| matches!(i, Instr::Call { .. })),
            "closure {closure}"
        );
    }
}

#[test]
fn capture_require_binding_not_silent() {
    // A module binding of `require(...)` is linked to the loaded module, so
    // a fresh opaque read of it would cut the sink off from its import. Its
    // reads keep the rejection: no obligation, and a located record at the
    // read in every closure, never zero obligations with no record.
    let handlers = [
        "const d = dbm; await d.one(null, SQL, [request.params.id]);",
        "await dbm.one(null, SQL, [request.params.id]);",
        "await dbm.db.execute(SQL, [request.params.id]);",
        "await dbr.one(null, SQL, [request.params.id]);",
    ];
    let src = routes(
        "const dbm = require(\"./db.js\");\nconst dbr = await require(\"./db\");\n",
        &handlers,
    );
    let report = analyze(&src, 4);
    let got = rows(&report);
    never_established(&got);
    assert_eq!(got, vec![]);
    let lowered = lower(&src);
    for (closure, needle, nth) in [(0, "dbm", 1), (1, "dbm", 2), (2, "dbm", 3), (3, "dbr", 1)] {
        let (line, column) = position(&src, needle, nth);
        assert_eq!(
            records(&report, closure),
            vec![(line, column, UnknownCause::UnsupportedConstruct)],
            "closure {closure}"
        );
        assert!(
            closure_ir(&lowered, closure)
                .blocks()
                .iter()
                .any(|b| matches!(
                    b.terminator(),
                    Terminator::Unknown(UnsupportedReason::Expression)
                )),
            "closure {closure}"
        );
    }
    // Control: the same read of an ordinary call result lowers to a fresh
    // value, so the body continues past it.
    let src = routes("const dbm = makeCheck();\n", &handlers[..1]);
    let lowered = lower(&src);
    assert!(
        !closure_ir(&lowered, 0)
            .blocks()
            .iter()
            .any(|b| matches!(b.terminator(), Terminator::Unknown(_)))
    );
}

#[test]
fn capture_var_and_tdz_stay_rejected() {
    // A captured `var`, a module const declared after the closure text but
    // before the call site, a destructured binding, a defaulted parameter, a
    // for-of binding, a binding rewritten by iteration and a parameter
    // redeclared by `var` all keep the rejection.
    let src = format!(
        "{HEAD}export function registerRoutes(app: any, context: any, opts: any = makeCheck(), dup: any) {{
  var pool = makeLimits();
  const {{ db2 }} = makeCheck();
  var dup = makeLimits();
  app.get(\"/0\", async (request: any) => {{ await one(pool, {SQL}, [request.params.id]); }});
  app.get(\"/1\", async (request: any) => {{ await one(Later, {SQL}, [request.params.id]); }});
  app.get(\"/2\", async (request: any) => {{ await one(db2, {SQL}, [request.params.id]); }});
  app.get(\"/3\", async (request: any) => {{ await one(opts, {SQL}, [request.params.id]); }});
  for (const item of context.items) {{
    app.get(\"/4\", async (request: any) => {{ await one(item, {SQL}, [request.params.id]); }});
  }}
  let cur = makeLimits();
  for (cur of context.items) {{}}
  app.get(\"/5\", async (request: any) => {{ await one(cur, {SQL}, [request.params.id]); }});
  app.get(\"/6\", async (request: any) => {{ await one(dup, {SQL}, [request.params.id]); }});
}}
const Later = makeLimits();
"
    );
    let report = analyze(&src, 7);
    let rejected = unknown(UnknownCause::UnsupportedConstruct);
    assert_eq!(
        rows(&report),
        (0..7).map(|d| (d, rejected.clone())).collect::<Vec<_>>()
    );
    // Each closure stops at its own captured read.
    for (closure, needle) in [
        (0, "pool, "),
        (1, "Later, "),
        (2, "db2, "),
        (3, "opts, "),
        (4, "item, "),
        (5, "cur, "),
        (6, "dup, "),
    ] {
        let (line, column) = position(&src, needle, 0);
        assert_eq!(
            records(&report, closure),
            vec![(line, column, UnknownCause::UnsupportedConstruct)],
            "closure {closure}"
        );
    }
}

#[test]
fn capture_resource_from_capture_is_not_bound() {
    let src = routes(
        "",
        &[
            "await requireOwner(request, context.userId); await one(request.pool, SQL, [context.userId]);",
            "const id = context.userId; await requireOwner(request, id); await one(request.pool, SQL, [id]);",
        ],
    );
    let report = analyze(&src, 2);
    let got = rows(&report);
    never_established(&got);
    assert_eq!(
        got,
        vec![
            (0, unknown(UnknownCause::UnboundResource)),
            (1, unknown(UnknownCause::UnboundResource))
        ]
    );
}
