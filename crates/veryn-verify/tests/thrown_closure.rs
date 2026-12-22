//! A call may throw a closure, and the handler may give what it caught to a trusted call.
//! What the closure changes is then changed after the check, so no proof may survive it.
//! Every harmful row has a twin of the same shape that throws nothing harmful and stays a
//! proof, unless a step before the check costs it, see `changes_first`. All sources are inert synthetic text analyzed in memory.

use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, SourceFile, project::route_for,
    },
    task::{ResolvedClass, TaskState},
};
use veryn_verify::cold::{self, classify_project_path};

const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);

const POLICY: &str = r#"schema_version = 0
[[entrypoint]]
match = { file = "FILE", export = "run" }
principal = "param:0"
[[guard]]
callee = { GUARD }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { LATER }
kind = "async_throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
[[implies]]
from = "Admin(p,r)"
to = "Allowed(p,'update',r)"
[[sink]]
callee = { import = "dblib", name = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.t]
key = "id"
action_for = { UPDATE = "update" }
[[non_guard]]
callee = { import = "dblib", name = "calc" }
pure = true
[[loader]]
callee = { import = "dblib", name = "fetch" }
returns_row = { table = "t", key_arg = 0 }
"#;

const GUARD: &str = "admin(u, ws);";
const WRITE: &str = r#"query("UPDATE t SET x = $1 WHERE id = $2", [v, ws.id]);"#;
const PY_GUARD: &str = "admin(u, ws)";
const PY_WRITE: &str = r#"query("UPDATE t SET x = %s WHERE id = %s", [v, ws.id])"#;

/// A sink call that writes another table and is given `extra`.
fn log(extra: &str) -> String {
    format!(r#"query("INSERT INTO log(x) VALUES ($1)", [1], {extra});"#)
}

fn py_log(extra: &str) -> String {
    format!(r#"query("INSERT INTO log(x) VALUES (%s)", [1], {extra})"#)
}

/// The state of the last write in a file.
fn state(file: &str, source: &str) -> TaskState {
    let path = RepoPath::new(file).unwrap();
    let route = route_for(&path, classify_project_path(&path));
    let guard = r#"import = "authlib", name = "admin""#;
    let later = r#"import = "authlib", name = "adminLater""#;
    let mut policy = POLICY
        .replace("FILE", file)
        .replace("GUARD", guard)
        .replace("LATER", later);
    // These languages bind only guards that name them. The two guards above stay, because an
    // implication needs a guard of that form that establishes its predicate.
    let lang = match file.rsplit_once('.').unwrap().1 {
        "ts" => None,
        "js" => Some("javascript"),
        "py" => Some("python"),
        other => Some(other),
    };
    if let Some(lang) = lang {
        for (name, kind) in [("admin", "throws"), ("adminLater", "async_throws")] {
            policy.push_str(&format!(
                r#"[[guard]]
callee = {{ lang = "{lang}", module = "authlib", name = "{name}" }}
kind = "{kind}"
establishes = {{ pred = "Admin", args = ["arg:0", "arg:1"] }}
"#
            ));
        }
    }
    let snapshot = ProjectSnapshot::new(
        Some(PolicySource::new(
            RepoPath::new("veryn.policy.toml").unwrap(),
            policy,
        )),
        [(
            CapturedPath::from_bytes(file.as_bytes()),
            ProjectEntry::Captured(SourceFile::new(
                route.grammar().unwrap().clone(),
                source.as_bytes(),
            )),
        )]
        .into(),
        Default::default(),
    )
    .unwrap();
    let report = cold::analyze_project(&snapshot).unwrap();
    report
        .shared()
        .values()
        .inspect(|shared| assert_eq!(shared.failure, None, "{source}"))
        .filter_map(|shared| shared.report.as_ref())
        .chain(report.analysis())
        .flat_map(|report| &report.obligations)
        .last()
        .unwrap_or_else(|| panic!("no obligation: {source}"))
        .task
        .state
        .clone()
}

fn script(file: &str, helpers: &str, body: &str) -> TaskState {
    let source = format!(
        "import {{ admin, adminLater }} from \"authlib\";\nimport {{ query, calc, fetch }} from \"dblib\";\n\
         import {{ mystery, Mystery, cache }} from \"helpers\";\n{helpers}\n\
         export async function run(u, id, ws, other, flag, v) {{\n{body}\n}}\n"
    );
    state(file, &source)
}

/// Lines of Python, four spaces deeper.
fn deeper(lines: &[String]) -> Vec<String> {
    lines.iter().map(|line| format!("    {line}")).collect()
}

fn python(helpers: &str, body: &[String]) -> TaskState {
    let source = format!(
        "from authlib import admin\nfrom dblib import query, calc, fetch\n\
         from helpers import mystery, Mystery, Other\n{helpers}\n\
         async def run(u, id, ws, other, flag, v):\n{}\n",
        deeper(body).join("\n")
    );
    state("src/a.py", &source)
}

/// The policy of these tests names `calc` and `fetch` for TypeScript only. In the other
/// languages they are unknown code, which may have thrown a value that holds the row.
const CAUSE_UNKNOWN_CODE: &str = "unknown code in this language";
/// In Python the caught value may be `other`, which the inner handler raised. A parameter may
/// be, or hold, the row.
const CAUSE_PARAMETER: &str = "the caught value may be a parameter";
/// Measured, but not traced to its first step.
const CAUSE_NOT_KNOWN: &str = "cause not known";

/// KNOWN GAP, not a correct answer: rows that should be proofs but stay Unknown, each with its
/// cause. A row that is given a constant in place of the row is a proof in the same tests. A
/// row that gets its proof back fails [`check`] and must leave this table.
const LOST: &[(&str, &str)] = &[
    (
        "src/a.js try { mystery(ws); } catch (a) { return; } try { calc(1); } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
        CAUSE_UNKNOWN_CODE,
    ),
    (
        "src/a.tsx try { mystery(ws); } catch (a) { return; } try { calc(1); } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
        CAUSE_UNKNOWN_CODE,
    ),
    (
        "l = await fetch(id)\nmystery(ws)\ntry:\n    for i in l.items:\n        calc(1)\nexcept Exception as e:\n    admin(u, ws)\n    query(\"INSERT INTO log(x) VALUES (%s)\", [1], e)\n    query(\"UPDATE t SET x = %s WHERE id = %s\", [v, ws.id])",
        CAUSE_UNKNOWN_CODE,
    ),
    (
        "src/a.js const l = await fetch(id); mystery(ws); try { await l.ready; } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
        CAUSE_UNKNOWN_CODE,
    ),
    (
        "src/a.js const l = await fetch(id); mystery(ws); try { await l.ready; } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
        CAUSE_UNKNOWN_CODE,
    ),
    (
        "src/a.js const l = await fetch(id); mystery(ws); try { for (const i of l.a.items) { calc(1); } } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
        CAUSE_UNKNOWN_CODE,
    ),
    (
        "src/a.js const l = await fetch(id); mystery(ws); try { for (const i of l.a.items) { calc(1); } } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
        CAUSE_UNKNOWN_CODE,
    ),
    (
        "src/a.js const l = await fetch(id); mystery(ws); try { for (const i of l.items) { calc(1); } } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
        CAUSE_UNKNOWN_CODE,
    ),
    (
        "src/a.js const l = await fetch(id); mystery(ws); try { for (const i of l.items) { calc(1); } } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
        CAUSE_UNKNOWN_CODE,
    ),
    (
        "src/a.js const p = fetch(id); const a = await p; mystery(ws, a); const l = await p; try { calc(1); } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
        CAUSE_UNKNOWN_CODE,
    ),
    (
        "src/a.js const p = fetch(id); const a = await p; mystery(ws, a); const l = await p; try { calc(1); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
        CAUSE_UNKNOWN_CODE,
    ),
    (
        "src/a.tsx const l = await fetch(id); mystery(ws); try { await l.ready; } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
        CAUSE_UNKNOWN_CODE,
    ),
    (
        "src/a.tsx const l = await fetch(id); mystery(ws); try { await l.ready; } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
        CAUSE_UNKNOWN_CODE,
    ),
    (
        "src/a.tsx const l = await fetch(id); mystery(ws); try { for (const i of l.a.items) { calc(1); } } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
        CAUSE_UNKNOWN_CODE,
    ),
    (
        "src/a.tsx const l = await fetch(id); mystery(ws); try { for (const i of l.a.items) { calc(1); } } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
        CAUSE_UNKNOWN_CODE,
    ),
    (
        "src/a.tsx const l = await fetch(id); mystery(ws); try { for (const i of l.items) { calc(1); } } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
        CAUSE_UNKNOWN_CODE,
    ),
    (
        "src/a.tsx const l = await fetch(id); mystery(ws); try { for (const i of l.items) { calc(1); } } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
        CAUSE_UNKNOWN_CODE,
    ),
    (
        "src/a.tsx const p = fetch(id); const a = await p; mystery(ws, a); const l = await p; try { calc(1); } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
        CAUSE_UNKNOWN_CODE,
    ),
    (
        "src/a.tsx const p = fetch(id); const a = await p; mystery(ws, a); const l = await p; try { calc(1); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
        CAUSE_UNKNOWN_CODE,
    ),
    (
        "async function later(o) { throw () => { mystery(o); }; }\n try { await later(ws); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
        CAUSE_NOT_KNOWN,
    ),
    (
        "function held(o) { throw { f: () => { mystery(o); } }; }\n try { held(ws); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
        CAUSE_NOT_KNOWN,
    ),
    (
        "function thr(o) { throw () => { mystery(o); }; }\n try { thr(ws); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
        CAUSE_NOT_KNOWN,
    ),
    (
        "function thr(o) { throw () => { mystery(o); }; }\nfunction nested(o) { thr(o); }\n try { nested(ws); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
        CAUSE_NOT_KNOWN,
    ),
    (
        "tsx async function later(o) { throw () => 1; }\n try { await later(ws); } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
        CAUSE_NOT_KNOWN,
    ),
    (
        "tsx async function later(o) { throw () => 1; }\n try { await later(ws); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
        CAUSE_NOT_KNOWN,
    ),
    (
        "tsx function thr(o) { throw () => 1; }\n try { thr(ws); } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
        CAUSE_NOT_KNOWN,
    ),
    (
        "tsx function thr(o) { throw () => 1; }\n try { thr(ws); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
        CAUSE_NOT_KNOWN,
    ),
    (
        "tsx function thr(o) { throw () => 1; }\nfunction nested(o) { thr(o); }\n try { nested(ws); } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
        CAUSE_NOT_KNOWN,
    ),
    (
        "tsx function thr(o) { throw () => 1; }\nfunction nested(o) { thr(o); }\n try { nested(ws); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
        CAUSE_NOT_KNOWN,
    ),
    (
        "src/a.js async function ready(o) { await o.ready; }\nmystery(1); try { await ready(ws); } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
        CAUSE_NOT_KNOWN,
    ),
    (
        "src/a.js async function ready(o) { await o.ready; }\nmystery(1); try { await ready(ws); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
        CAUSE_NOT_KNOWN,
    ),
    (
        "src/a.js async function settle(p) { await p; }\nmystery(1); try { await settle(ws.ready); } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
        CAUSE_NOT_KNOWN,
    ),
    (
        "src/a.js async function settle(p) { await p; }\nmystery(1); try { await settle(ws.ready); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
        CAUSE_NOT_KNOWN,
    ),
    (
        "src/a.tsx async function ready(o) { await o.ready; }\nmystery(1); try { await ready(ws); } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
        CAUSE_NOT_KNOWN,
    ),
    (
        "src/a.tsx async function ready(o) { await o.ready; }\nmystery(1); try { await ready(ws); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
        CAUSE_NOT_KNOWN,
    ),
    (
        "src/a.tsx async function settle(p) { await p; }\nmystery(1); try { await settle(ws.ready); } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
        CAUSE_NOT_KNOWN,
    ),
    (
        "src/a.tsx async function settle(p) { await p; }\nmystery(1); try { await settle(ws.ready); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
        CAUSE_NOT_KNOWN,
    ),
    (
        "try:\n    try:\n        mystery(ws)\n    except:\n        raise other\nexcept Exception as e:\n    query(\"INSERT INTO log(x) VALUES (%s)\", [1], e)\nadmin(u, ws)\nquery(\"UPDATE t SET x = %s WHERE id = %s\", [v, ws.id])",
        CAUSE_PARAMETER,
    ),
    (
        "r = await load()\ntry:\n    calc(1)\nexcept Exception as e:\n    admin(u, r)\n    query(\"INSERT INTO log(x) VALUES (%s)\", [1], e)\n    query(\"UPDATE t SET x = %s WHERE id = %s\", [v, r.id])",
        CAUSE_NOT_KNOWN,
    ),
    (
        "r = await load()\ntry:\n    calc(1)\nexcept Exception as e:\n    query(\"INSERT INTO log(x) VALUES (%s)\", [1], e)\nadmin(u, r)\nquery(\"INSERT INTO log(x) VALUES (%s)\", [1], 1)\nquery(\"UPDATE t SET x = %s WHERE id = %s\", [v, r.id])",
        CAUSE_NOT_KNOWN,
    ),
    (
        "function put(o, w) { o.ws = w; }\nconst d = { a: 1 }; put(d, ws); try { mystery(1); } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
        CAUSE_NOT_KNOWN,
    ),
    (
        "function put(o, w) { o.ws = w; }\nconst d = { a: 1 }; put(d, ws); try { mystery(1); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
        CAUSE_NOT_KNOWN,
    ),
];

/// Correct rows whose proof is the price of a step before the check that [`changes_first`] does not
/// name: the row, or an object that may be the row, is stored, written or given away there by
/// another name or in a helper. The result of unknown code, a global and an object of the caller
/// that other code holds may all be the row.
const PRICED: &[&str] = &[
    " try { mystery(1); } catch (e) { cache.f = e; } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
    " try { mystery(1); } catch (e) { put(other, e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
    " try { mystery(1); } catch (e) { ws.err = e; } admin(u, ws); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
    "async function later(o) { throw () => { mystery(o); }; }\n try { await later(ws); } catch (e) {} admin(u, ws); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
    "async function load(i) { const r = await fetch(i); mystery(r); return r; }\nconst r = await load(id); try { calc(1); } catch (e) { admin(u, r); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, r.id]); }",
    "async function load(i) { const r = await fetch(i); mystery(r); return r; }\nconst r = await load(id); try { calc(1); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, r); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, r.id]);",
    "const box = mystery(1); try { mystery(1); } catch (e) { box.f = e; } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
    "const box = { a: 1 }; mystery(box); try { mystery(1); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], { m: e, b: box }); admin(u, ws); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); } ",
    "const box = {}; const o = made(box); o.h = () => 1; admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], box); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
    "const d = { a: 1 }; d.ws = ws; other.d = d; try { mystery(1); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
    "const d = { a: 1 }; other.d = d; d.ws = ws; try { mystery(1); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
    "const l = await fetch(id); ws.l = 1; mystery(1); try { for (const i of l) { calc(1); } } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
    "const l = await fetch(id); ws.l = 1; mystery(1); try { for (const i of l) { calc(1); } } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
    "const o = { a: 1 }; query(\"INSERT INTO log(x) VALUES ($1)\", [1], o); try { mystery(1); } catch (e) { o.f = e; } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
    "def attempt(row, o):\n    try:\n        try:\n            mystery(row)\n        except:\n            raise o\n    except:\n        pass\nattempt(ws, other)\nadmin(u, ws)\nquery(\"INSERT INTO log(x) VALUES (%s)\", [1], other)\nquery(\"UPDATE t SET x = %s WHERE id = %s\", [v, ws.id])",
    "function pick(o) { const r = { id: 1 }; o.ws = r; return r; }\nconst r = pick(other); try { calc(1); } catch (e) { admin(u, r); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, r.id]); }",
    "function pick(o) { const r = { id: 1 }; o.ws = r; return r; }\nconst r = pick(other); try { calc(1); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, r); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, r.id]);",
    "function put(b, o) { b.ws = o; }\nconst box = mystery(1); put(box, ws); try { calc(1); } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
    "function put(b, o) { b.ws = o; }\nconst box = mystery(1); put(box, ws); try { calc(1); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
    "function put(o, w) { o.ws = w; }\nput(other, ws); try { calc(1); } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
    "function put(o, w) { o.ws = w; }\nput(other, ws); try { calc(1); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
    "query(\"INSERT INTO log(x) VALUES ($1)\", [1], { a: other }); try { mystery(1); } catch (e) { other.f = e; } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
    "src/a.js const box = [1]; mystery(box); try { mystery(1); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], [e, box]); admin(u, ws); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); } ",
    "src/a.js try { mystery(1); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } try { calc(1); return; } catch {} admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
    "src/a.ts \ncache.ws = 1; try { mystery(1); } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
    "src/a.ts \ncache.ws = 1; try { mystery(1); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
    "src/a.ts \nconst box = mystery(1); box.part.ws = 1; try { mystery(1); } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
    "src/a.ts \nconst box = mystery(1); box.part.ws = 1; try { mystery(1); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
    "src/a.ts \nconst box = mystery(1); box.ws = 1; try { await box; } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
    "src/a.ts \nconst box = mystery(1); box.ws = 1; try { await box; } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
    "src/a.ts \nconst box = mystery(1); box.ws = 1; try { mystery(1); } catch (e) { admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
    "src/a.ts \nconst box = mystery(1); box.ws = 1; try { mystery(1); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
    "src/a.ts const box = [1]; mystery(box); try { mystery(1); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], [e, box]); admin(u, ws); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); } ",
    "src/a.ts function pick(o, f) { if (f) { throw o.err; } return o.id; }\nfunction outer(o, f) { pick(o, f); }\ntry { mystery(1); } catch (e) {} outer(ws, flag); admin(u, ws); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
    "src/a.ts function same(o) { return o; }\nfunction fail(o) { throw same(o); }\ntry { try { mystery(1); } catch (e) { if (flag) { fail(ws); } } } catch (a) { admin(u, ws); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); }",
    "src/a.tsx const box = [1]; mystery(box); try { mystery(1); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], [e, box]); admin(u, ws); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]); } ",
    "src/a.tsx try { mystery(1); } catch (e) { query(\"INSERT INTO log(x) VALUES ($1)\", [1], e); } try { calc(1); return; } catch {} admin(u, ws); query(\"INSERT INTO log(x) VALUES ($1)\", [1], 1); query(\"UPDATE t SET x = $1 WHERE id = $2\", [v, ws.id]);",
];

/// Whether a step before the last check changes the row, gives it to unknown code, or is an
/// `except` with a type on Python. Then the check may be about a changed row, see docs/limits.md.
fn changes_first(row: &str) -> bool {
    let check = row.rfind("admin(").max(row.rfind("adminLater("));
    let before = &row[..check.unwrap_or(row.len())];
    [
        "except Exception",
        "except KeyError",
        "mystery(ws",
        "Mystery(ws",
        "pass(ws",
        "ws.f = ",
        "ws.r = ",
        "Object.assign(ws",
    ]
    .iter()
    .any(|step| before.contains(step))
}

#[test]
fn known_gap_rows_that_lose_their_proof() {
    let rows: std::collections::BTreeSet<&str> = LOST.iter().map(|(row, _)| *row).collect();
    assert_eq!(rows.len(), LOST.len(), "a row is in the table twice");
    assert_eq!(LOST.len(), 42);
    let count = |cause: &str| LOST.iter().filter(|(_, of)| *of == cause).count();
    assert_eq!(
        [
            count(CAUSE_UNKNOWN_CODE),
            count(CAUSE_PARAMETER),
            count(CAUSE_NOT_KNOWN)
        ],
        [19, 1, 22]
    );
}

/// `proof` says that the program is correct. It has a proof, unless the row was changed or given
/// away before the check. Then it is Unknown for that one reason. Both are exact, so a row that
/// moves in either direction fails.
#[track_caller]
fn check(state: &TaskState, proof: bool, row: &str) {
    let lost = LOST.iter().find(|(known, _)| *known == row);
    if let (true, Some((_, cause))) = (proof, lost) {
        assert!(
            matches!(state, TaskState::Unknown(_)),
            "a lost row ({cause}) is a proof again, take it out of LOST: {row}"
        );
    } else if proof && (changes_first(row) || PRICED.contains(&row)) {
        let price = TaskState::Unknown(vec![UnknownCause::ContextUnsupported]);
        assert_eq!(*state, price, "{row}");
    } else if proof {
        assert_eq!(*state, PROOF, "{row}");
    } else {
        assert!(matches!(state, TaskState::Unknown(_)), "{row}\n{state:?}");
    }
}

/// The steps that [`changes_first`] names cost the proof only before the check. After the write
/// the same step costs nothing, and neither does a bare `except` on Python.
#[test]
fn step_before_the_check_costs_the_proof_and_after_the_write_it_does_not() {
    let price = TaskState::Unknown(vec![UnknownCause::ContextUnsupported]);
    for (file, step) in [
        ("src/a.ts", "mystery(ws);"),
        ("src/a.tsx", "mystery(ws);"),
        ("src/a.js", "mystery(ws);"),
        ("src/a.ts", "new Mystery(ws);"),
        ("src/a.ts", "ws.f = 1;"),
        ("src/a.ts", "Object.assign(ws, { f: 1 });"),
        ("src/a.ts", "const box = mystery(1); box.ws = 1;"),
        ("src/a.ts", "cache.ws = 1;"),
    ] {
        let before = script(file, "", &format!("{step} {GUARD} {WRITE}"));
        assert_eq!(before, price, "{file} {step}");
        let after = script(file, "", &format!("{GUARD} {WRITE} {step}"));
        assert_eq!(after, PROOF, "{file} {step}");
    }
    let check = [PY_GUARD.to_owned(), PY_WRITE.to_owned()];
    let typed = "try:\n    calc(1)\nexcept Exception:\n    pass";
    for step in ["mystery(ws)", typed] {
        let before = python("", &[lines(step), check.to_vec()].concat());
        assert_eq!(before, price, "{step}");
        let after = python("", &[check.to_vec(), lines(step)].concat());
        assert_eq!(after, PROOF, "{step}");
    }
    let bare = lines(&typed.replace(" Exception", ""));
    assert_eq!(python("", &[bare, check.to_vec()].concat()), PROOF);
}

/// What a handler does with the caught value: it is given to a call after the check, or
/// before it, and that call may keep it for a later one.
fn uses(before: &str, tried: &str) -> [String; 2] {
    let (e, one) = (log("e"), log("1"));
    [
        format!("{before} try {{ {tried} }} catch (e) {{ {GUARD} {e} {WRITE} }}"),
        format!("{before} try {{ {tried} }} catch (e) {{ {e} }} {GUARD} {one} {WRITE}"),
    ]
}

/// What follows a handler that gives the caught value to no call between check and write.
fn harmless(before: &str, tried: &str) -> [String; 2] {
    let e = log("e");
    [
        format!("{before} try {{ {tried} }} catch (e) {{}} {GUARD} {WRITE}"),
        format!("{before} try {{ {tried} }} catch (e) {{ {e} }} {GUARD} {WRITE}"),
    ]
}

/// Shapes with `X`, which is the row in the harmful row and a literal in its twin.
const UNKNOWN_CODE: &[(&str, &str)] = &[
    ("", "mystery(X);"),
    ("", "await mystery(X);"),
    ("const p = mystery(X);", "await p;"),
    ("mystery(X);", "mystery(1);"),
    ("", "for (const x of mystery(X)) { calc(1); }"),
    ("", "try { mystery(X); } catch (a) { throw a; }"),
    ("", "try { mystery(X); } catch { calc(1); } calc(2);"),
];

#[test]
fn function_that_unknown_code_throws() {
    for file in ["src/a.ts", "src/a.tsx", "src/a.js"] {
        for (before, tried) in UNKNOWN_CODE {
            for (value, proof) in [("ws", false), ("1", true)] {
                let [before, tried] = [before, tried].map(|part| part.replace('X', value));
                for body in uses(&before, &tried) {
                    check(&script(file, "", &body), proof, &format!("{file} {body}"));
                }
            }
            for body in harmless(&before.replace('X', "ws"), &tried.replace('X', "ws")) {
                check(&script(file, "", &body), true, &format!("{file} {body}"));
            }
        }
    }
}

/// The TypeScript lowering does not support `finally`, so only the others have such rows.
#[test]
fn function_that_passes_a_finally_block() {
    for file in ["src/a.tsx", "src/a.js"] {
        for tried in [
            "try { mystery(X); } finally { calc(2); }",
            "try { mystery(X); } finally { try { calc(1); } catch (a) { calc(2); } }",
        ] {
            for (value, proof) in [("ws", false), ("1", true)] {
                for body in uses("", &tried.replace('X', value)) {
                    check(&script(file, "", &body), proof, &format!("{file} {body}"));
                }
            }
        }
    }
}

/// `new` and a helper that calls unknown code have a twin that is a proof on TypeScript only.
#[test]
fn function_that_a_constructor_or_a_helper_lets_through() {
    let helper = "function pass(o) { mystery(o); }";
    for (helpers, tried) in [("", "new Mystery(X);"), (helper, "pass(X);")] {
        for (value, proof) in [("ws", false), ("1", true)] {
            for body in uses("", &tried.replace('X', value)) {
                check(&script("src/a.ts", helpers, &body), proof, &body);
            }
        }
        for body in harmless("", &tried.replace('X', "ws")) {
            check(&script("src/a.ts", helpers, &body), true, &body);
        }
    }
}

#[test]
fn function_that_a_helper_makes_and_throws() {
    for (function, proof) in [("() => { mystery(o); }", false), ("() => 1", true)] {
        for (helpers, tried) in [
            (
                format!("function thr(o) {{ throw {function}; }}"),
                "thr(ws);",
            ),
            (
                format!(
                    "function thr(o) {{ throw {function}; }}\nfunction nested(o) {{ thr(o); }}"
                ),
                "nested(ws);",
            ),
            (
                format!("function held(o) {{ throw {{ f: {function} }}; }}"),
                "held(ws);",
            ),
            (
                format!("async function later(o) {{ throw {function}; }}"),
                "await later(ws);",
            ),
        ] {
            for body in uses("", tried) {
                check(
                    &script("src/a.ts", &helpers, &body),
                    proof,
                    &format!("{helpers}\n{body}"),
                );
                if !tried.starts_with("held") {
                    let state = script("src/a.tsx", &helpers, &body);
                    check(&state, proof, &format!("tsx {helpers}\n{body}"));
                }
            }
            for body in harmless("", tried) {
                check(
                    &script("src/a.ts", &helpers, &body),
                    true,
                    &format!("{helpers}\n{body}"),
                );
            }
        }
    }
}

/// The handler is reached by the throw and by a call. Its value is then not known to be
/// the thrown one, but it may be.
#[test]
fn explicit_throw_that_shares_its_handler_with_a_call() {
    for (function, proof) in [("() => { mystery(ws); }", false), ("() => 1", true)] {
        let before = format!("const f = {function};");
        for tried in [
            "if (flag) { throw f; } calc(1);",
            "calc(1); throw f;",
            "try { calc(1); throw f; } finally { calc(2); }",
        ] {
            for body in uses(&before, tried) {
                check(&script("src/a.tsx", "", &body), proof, &body);
            }
        }
    }
}

/// The caught value reaches a later call through a name, an object, the row or an object of
/// unknown code.
#[test]
fn caught_value_that_is_stored_first() {
    let one = log("1");
    for (value, proof) in [("ws", false), ("1", true)] {
        let tried = format!("try {{ mystery({value}); }}");
        for body in [
            format!(
                "let x = 0; {tried} catch (e) {{ x = e; }} {GUARD} {} {WRITE}",
                log("x")
            ),
            format!(
                "{tried} catch (e) {{ {GUARD} {} {WRITE} }}",
                log("{ m: e }")
            ),
            format!(
                "{tried} catch (e) {{ ws.f = e; {GUARD} {} {WRITE} }}",
                log("ws")
            ),
        ] {
            check(&script("src/a.ts", "", &body), proof, &body);
        }
        // An earlier call already has the object, so the next one may run what it holds.
        for (before, store) in [
            (format!("const o = {{ a: 1 }}; {}", log("o")), "o.f = e;"),
            (log("ws"), "ws.f = e;"),
            (log("{ a: other }"), "other.f = e;"),
            ("const box = mystery(1);".to_owned(), "box.f = e;"),
        ] {
            let body = format!("{before} {tried} catch (e) {{ {store} }} {GUARD} {one} {WRITE}");
            check(&script("src/a.ts", "", &body), proof, &body);
        }
    }
}

/// A helper that reads what it caught has no summary, so its caller loses the check anyway.
/// The unit test `helper_reports_a_caught_function_it_gave_away` covers the report itself.
#[test]
fn helper_that_catches_and_logs_is_never_a_proof() {
    for tried in ["mystery(o);", "calc(1);"] {
        let helper = format!(
            "function logged(o) {{ try {{ {tried} }} catch (e) {{ {} }} }}",
            log("e")
        );
        let body = format!("logged(ws); {GUARD} {} {WRITE}", log("1"));
        check(
            &script("src/a.ts", &helper, &body),
            false,
            &format!("{helper}\n{body}"),
        );
    }
}

fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_owned).collect()
}

fn handler(before: &str, tried: &str, caught: &[String], after: &[String]) -> Vec<String> {
    let mut body = lines(before);
    body.push("try:".to_owned());
    body.extend(deeper(&lines(tried)));
    body.push("except Exception as e:".to_owned());
    body.extend(deeper(caught));
    body.extend_from_slice(after);
    body
}

#[test]
fn python_exception_that_unknown_code_throws() {
    let shapes = [
        ("", "mystery(X)"),
        ("", "await mystery(X)"),
        ("", "Mystery(X)"),
        ("p = mystery(X)", "await p"),
        ("mystery(X)", "mystery(1)"),
        ("", "for x in mystery(X):\n    calc(1)"),
        (
            "",
            "try:\n    mystery(X)\nexcept Exception as a:\n    raise a",
        ),
        ("", "try:\n    mystery(X)\nexcept Exception:\n    raise"),
        ("", "try:\n    mystery(X)\nexcept KeyError:\n    calc(1)"),
        (
            "",
            "try:\n    mystery(X)\nexcept Exception as a:\n    raise Other() from a",
        ),
        ("", "try:\n    mystery(X)\nfinally:\n    calc(2)"),
        // The new exception holds the one that was being handled.
        ("", "try:\n    mystery(X)\nexcept:\n    raise other"),
    ];
    let (guard, write) = (PY_GUARD.to_owned(), PY_WRITE.to_owned());
    for (before, tried) in shapes {
        for (value, proof) in [("ws", false), ("1", true)] {
            let [before, tried] =
                [before, tried].map(|part| part.replace("X)", &format!("{value})")));
            let inside = [guard.clone(), py_log("e"), write.clone()];
            let after = [guard.clone(), py_log("1"), write.clone()];
            for body in [
                handler(&before, &tried, &inside, &[]),
                handler(&before, &tried, &[py_log("e")], &after),
            ] {
                check(&python("", &body), proof, &body.join("\n"));
            }
        }
        let [before, tried] = [before, tried].map(|part| part.replace("X)", "ws)"));
        for caught in ["pass".to_owned(), py_log("e")] {
            let body = handler(&before, &tried, &[caught], &[guard.clone(), write.clone()]);
            check(&python("", &body), true, &body.join("\n"));
        }
    }
}

/// `EARLY` is a `try` that only a failure of its call leaves, so what comes after it is
/// reached through the failure state alone. The others join a branch with nothing to follow.
const ONE_PATH: &[&str] = &[
    "mystery(X); EARLY try { mystery(1); } catch (e) { GUARD LOG(e) WRITE }",
    "try { mystery(X); } catch (e) { EARLY GUARD LOG(e) WRITE }",
    "try { mystery(X); } catch (e) { LOG(e) } EARLY GUARD LOG(1) WRITE",
    "if (flag) { mystery(X); } try { mystery(1); } catch (e) { GUARD LOG(e) WRITE }",
    "try { mystery(X); calc(1); } catch (e) { GUARD LOG(e) WRITE }",
];
const ONE_PATH_FINALLY: &str =
    "try { try { mystery(X); } finally { EARLY } } catch (e) { GUARD LOG(e) WRITE }";

#[test]
fn caught_value_that_reaches_the_write_on_one_path_only() {
    for file in ["src/a.ts", "src/a.tsx", "src/a.js"] {
        // The TypeScript lowering does not support `finally`.
        let more = (file != "src/a.ts").then_some(&ONE_PATH_FINALLY);
        for shape in ONE_PATH.iter().chain(more) {
            for (value, proof) in [("ws", false), ("1", true)] {
                let body = shape
                    .replace('X', value)
                    .replace("EARLY", "try { calc(1); return; } catch {}")
                    .replace("GUARD", GUARD)
                    .replace("WRITE", WRITE)
                    .replace("LOG(e)", &log("e"))
                    .replace("LOG(1)", &log("1"));
                check(&script(file, "", &body), proof, &format!("{file} {body}"));
            }
        }
    }
}

/// The same on Python. A function cannot be raised there, so the rows with `thr` cover only
/// the code that all shared languages use.
#[test]
fn python_exception_that_reaches_the_write_on_one_path_only() {
    let early = |indent: &str| {
        [
            "try:",
            "    calc(1)",
            "    return",
            "except Exception:",
            "    pass",
        ]
        .map(|line| format!("{indent}{line}"))
        .join("\n")
    };
    let caught = "except Exception as e:\n    GUARD\n    LOG(e)\n    WRITE";
    let shapes = [
        format!("mystery(X)\n{}\ntry:\n    mystery(1)\n{caught}", early("")),
        format!(
            "try:\n    mystery(X)\nexcept Exception as e:\n{}\n    GUARD\n    LOG(e)\n    WRITE",
            early("    ")
        ),
        format!(
            "try:\n    mystery(X)\nexcept Exception as e:\n    LOG(e)\n{}\nGUARD\nLOG(1)\nWRITE",
            early("")
        ),
        format!("if flag:\n    mystery(X)\ntry:\n    mystery(1)\n{caught}"),
        format!("try:\n    mystery(X)\n    calc(1)\n{caught}"),
        format!(
            "try:\n    try:\n        mystery(X)\n    finally:\n{}\n{caught}",
            early("        ")
        ),
        format!(
            "try:\n    try:\n        thr(ws)\n    finally:\n{}\n{caught}",
            early("        ")
        ),
        format!("try:\n    thr(ws)\n    calc(1)\n{caught}"),
    ];
    for shape in &shapes {
        for (value, inner, proof) in [("ws", "mystery(o)", false), ("1", "return 1", true)] {
            let helper = if shape.contains("thr(") {
                format!("def thr(o):\n    def f():\n        {inner}\n    raise f")
            } else {
                String::new()
            };
            let body: Vec<String> = shape
                .replace("X)", &format!("{value})"))
                .replace("GUARD", PY_GUARD)
                .replace("WRITE", PY_WRITE)
                .replace("LOG(e)", &py_log("e"))
                .replace("LOG(1)", &py_log("1"))
                .lines()
                .map(str::to_owned)
                .collect();
            check(&python(&helper, &body), proof, &body.join("\n"));
        }
    }
}

/// The call that is given the caught value may keep the function in it and run it while the
/// handler waits for the check. A check that is not awaited leaves no such moment.
#[test]
fn caught_function_that_runs_during_an_awaited_check() {
    let e = log("e");
    for file in ["src/a.ts", "src/a.tsx", "src/a.js"] {
        for (guard, proof) in [("await adminLater(u, ws);", false), (GUARD, true)] {
            let body = format!("try {{ mystery(ws); }} catch (e) {{ {e} }} {guard} {WRITE}");
            check(&script(file, "", &body), proof, &format!("{file} {body}"));
        }
        // Without unknown code in the handler the awaited check proves the write too.
        let body =
            format!("try {{ calc(1); }} catch (e) {{ {e} }} await adminLater(u, ws); {WRITE}");
        check(&script(file, "", &body), true, &format!("{file} {body}"));
    }
}

/// A setter runs without a call. The function that it gets is put into an object which has no
/// name in the body of the setter, so any later call may find it there.
#[test]
fn function_that_a_setter_stores() {
    let made = "function made(b) { return { set h(x) { b.m = x; } }; }";
    for (helpers, start) in [
        ("", "const o = { set h(x) { box.m = x; } };"),
        (made, "const o = made(box);"),
    ] {
        for (function, proof) in [("() => { ws.id = other; }", false), ("() => 1", true)] {
            let body = format!(
                "const box = {{}}; {start} o.h = {function}; {GUARD} {} {WRITE}",
                log("box")
            );
            check(&script("src/a.ts", helpers, &body), proof, &body);
        }
    }
}

/// KNOWN GAP, not a correct answer: unknown code that made the row may have kept it, and
/// may throw a function that changes it. No object was given to that code, so nothing links
/// the function to the row. The assumption about given functions names this case, and the
/// same holds for a function that such code returns. A repair has to change this test.
#[test]
fn known_gap_function_over_a_row_that_unknown_code_made() {
    let (guard, write) = ("admin(u, x)", WRITE.replace("ws.id", "x.id"));
    let py_write = PY_WRITE.replace("ws.id", "x.id");
    for made in ["mystery(1)", "await mystery(1)"] {
        let (e, one) = (log("e"), log("1"));
        for body in [
            format!("const x = {made}; try {{ mystery(1); }} catch (e) {{ {guard}; {e} {write} }}"),
            format!(
                "const x = {made}; try {{ mystery(1); }} catch (e) {{ {e} }} {guard}; {one} {write}"
            ),
        ] {
            for file in ["src/a.ts", "src/a.tsx", "src/a.js"] {
                check(&script(file, "", &body), true, &format!("{file} {body}"));
            }
        }
        let (e, one) = (py_log("e"), py_log("1"));
        let start = format!("x = {made}\ntry:\n    mystery(1)\nexcept Exception as e:");
        for text in [
            format!("{start}\n    {guard}\n    {e}\n    {py_write}"),
            format!("{start}\n    {e}\n{guard}\n{one}\n{py_write}"),
        ] {
            let body: Vec<String> = text.lines().map(str::to_owned).collect();
            check(&python("", &body), true, &text);
        }
    }
}

const SCRIPTS: &[&str] = &["src/a.ts", "src/a.tsx", "src/a.js"];
const TYPESCRIPT: &[&str] = &["src/a.ts"];

/// Checks both ends of a handler for the row in place of `X`, and for a literal.
#[track_caller]
fn check_both(files: &[&str], helpers: &str, before: &str, tried: &str) {
    for file in files {
        for (value, proof) in [("ws", false), ("1", true)] {
            let [before, tried] = [before, tried].map(|part| part.replace('X', value));
            for body in uses(&before, &tried) {
                let row = format!("{file} {helpers}\n{body}");
                check(&script(file, helpers, &body), proof, &row);
            }
        }
    }
}

/// Checks both ends of a handler for `tried`, and for a twin whose `try` runs only a
/// modeled call. The twin has the same code before the `try`.
#[track_caller]
fn check_calls(helpers: &str, before: &str, tried: &str) {
    for (tried, proof) in [(tried, false), ("calc(1);", true)] {
        for body in uses(before, tried) {
            let row = format!("{helpers}\n{body}");
            check(&script("src/a.ts", helpers, &body), proof, &row);
        }
    }
}

/// Unknown code that was given the row can store a promise or a collection in it. An
/// `await` or a loop then runs code of that object, also in a helper.
#[test]
fn function_that_an_await_or_a_loop_lets_through() {
    for (helpers, tried) in [
        ("", "await ws.ready;"),
        ("", "for (const i of ws.items) { calc(1); }"),
        ("", "for (const i of ws) { calc(1); }"),
        ("", "await admin(u, ws);"),
        (
            "async function settle(p) { await p; }",
            "await settle(ws.ready);",
        ),
        (
            "async function ready(o) { await o.ready; }",
            "await ready(ws);",
        ),
        ("function same(o) { return o; }", "await same(ws.ready);"),
        (
            "async function same(o) { return o; }",
            "await same(ws.ready);",
        ),
        ("function get(o) { return o.ready; }", "await get(ws);"),
    ] {
        check_both(SCRIPTS, helpers, "mystery(X);", tried);
    }
    check_both(SCRIPTS, "", "const p = mystery(X);", "await p.ready;");
    for tried in [
        "for (const k in ws.items) { calc(1); }",
        "await calc(ws.ready);",
        "await { then: ws.then };",
    ] {
        check_both(TYPESCRIPT, "", "mystery(X);", tried);
    }
}

/// A result of a loader is harmless only while unknown code cannot reach it.
#[test]
fn loaded_or_own_value_that_unknown_code_can_change() {
    let list = "for (const i of l) { calc(1); }";
    let before = "mystery(X); const l = [1]; l.then = ws.then;";
    check_both(TYPESCRIPT, "", before, "await l;");
    for (harmful, twin) in [
        ("mystery({ l: l });", "mystery({ l: 1 });"),
        ("ws.l = l; mystery(ws);", "ws.l = 1; mystery(1);"),
    ] {
        for (given, proof) in [(harmful, false), (twin, true)] {
            for body in uses(&format!("const l = await fetch(id); {given}"), list) {
                check(&script("src/a.ts", "", &body), proof, &body);
            }
        }
    }
}

/// A field of a loaded row counts like the row itself. Unknown code can change it only if
/// it was given the row or a part of it, or if the handler stored something there.
#[test]
fn field_of_a_loaded_row_counts_like_the_row() {
    let load = "const l = await fetch(id);";
    let list = "for (const i of l.items) { calc(1); }";
    for file in SCRIPTS {
        for tried in [
            list,
            "for (const i of l.a.items) { calc(1); }",
            "await l.ready;",
        ] {
            for body in uses(&format!("{load} mystery(ws);"), tried) {
                check(&script(file, "", &body), true, &format!("{file} {body}"));
            }
        }
    }
    let first = "for (const i of l[0].items) { calc(1); }";
    for (before, tried) in [("mystery(ws);", first), ("l.items = 1; mystery(ws);", list)] {
        for body in uses(&format!("{load} {before}"), tried) {
            check(&script("src/a.ts", "", &body), true, &body);
        }
    }
    for before in [
        "mystery(ws); mystery(l);",
        "mystery(ws); mystery(l.items);",
        "mystery(ws); l.items = ws.items;",
        "l.items = ws.items; mystery(ws);",
        "mystery(ws); l.items = mystery(1);",
        "l.items = mystery(1); mystery(ws);",
        "mystery(ws); l.items.push(ws);",
        "mystery(ws); const c = l; c.items = ws.items;",
        "ws.l = l; mystery(ws);",
        "mystery(ws); ws.l = l;",
    ] {
        check_calls("", &format!("{load} {before}"), list);
    }
    // Both names are one object, and only the promise connects them.
    let twice = "const p = fetch(id); const a = await p; mystery(ws, a); const l = await p;";
    for file in SCRIPTS {
        for (tried, proof) in [(list, false), ("calc(1);", true)] {
            for body in uses(twice, tried) {
                check(&script(file, "", &body), proof, &format!("{file} {body}"));
            }
        }
    }
    // The price: every part that was given away counts as the whole row, and an element
    // that a loop takes out is not known.
    for (before, tried) in [
        ("mystery(ws); mystery(l.name);", list),
        (
            "mystery(ws);",
            "for (const i of l) { for (const t of i.tags) { calc(1); } }",
        ),
    ] {
        check_calls("", &format!("{load} {before}"), tried);
    }
    let raised = |given: &str| {
        lines(&format!(
            "l = await fetch(id)\nmystery({given})\ntry:\n    for i in l.items:\n        calc(1)\n\
             except Exception as e:\n    {PY_GUARD}\n    {}\n    {PY_WRITE}",
            py_log("e")
        ))
    };
    for (given, proof) in [("ws", true), ("l", false), ("l.items", false)] {
        let body = raised(given);
        check(&python("", &body), proof, &body.join("\n"));
    }
}

#[test]
fn function_that_the_result_of_a_constructor_lets_through() {
    for (before, tried) in [
        ("const m = new Mystery(X);", "await m;"),
        (
            "const m = new Mystery(X);",
            "for (const i of m) { calc(1); }",
        ),
        ("const m = new Mystery(X);", "calc(m[id]);"),
        ("const m = mystery(X);", "calc(m[id]);"),
        ("new Mystery(X);", "mystery(1);"),
    ] {
        check_both(TYPESCRIPT, "", before, tried);
    }
}

/// The row reaches unknown code through an object which that code made.
#[test]
fn row_that_is_stored_in_an_object_of_unknown_code() {
    let put = "function put(b, o) { b.ws = o; }";
    for (helpers, before, tried) in [
        ("", "const box = mystery(1); box.ws = X;", "mystery(1);"),
        (
            "",
            "const box = mystery(1); box.part.ws = X;",
            "mystery(1);",
        ),
        ("", "const box = mystery(1); box.ws = X;", "await box;"),
    ] {
        check_both(TYPESCRIPT, helpers, before, tried);
    }
    check_calls(put, "const box = mystery(1); put(box, ws);", "mystery(1);");
}

/// The row is stored where other code may have it, and no call is given it.
#[test]
fn row_that_is_stored_in_an_object_from_outside() {
    let put = "function put(o, w) { o.ws = w; }";
    for (helpers, before) in [
        ("", "cache.ws = X;"),
        ("", "other.ws = X;"),
        ("", "other.state.ws = X;"),
    ] {
        check_both(TYPESCRIPT, helpers, before, "mystery(1);");
    }
    // Which argument a helper stores is known, but not whether it also stores an object of
    // its own. So a literal costs the proof too.
    check_calls(put, "put(other, ws);", "mystery(1);");
    check_calls(put, "put(other, 1);", "mystery(1);");
    // An own object is an object too, so a literal in it is no twin.
    for before in [
        "const d = { a: 1 }; d.ws = ws; other.d = d;",
        "const d = { a: 1 }; other.d = d; d.ws = ws;",
    ] {
        for body in uses(before, "mystery(1);") {
            check(&script("src/a.ts", "", &body), false, &body);
        }
        for body in harmless(before, "mystery(1);") {
            check(&script("src/a.ts", "", &body), true, &body);
        }
    }
    // Nobody else has these objects, or nothing but a literal is stored.
    for (helpers, before) in [
        ("", "const d = { a: 1 }; d.ws = ws;"),
        (put, "const d = { a: 1 }; put(d, ws);"),
        ("", "other.n = 1;"),
        ("function zero(o) { o.n = 1; }", "zero(other);"),
        (
            "function pick(o) { const r = { id: 1 }; o.ws = r; return r; }",
            "const d = { a: 1 }; const r = pick(d);",
        ),
    ] {
        for body in uses(before, "mystery(1);") {
            let row = format!("{helpers}\n{body}");
            check(&script("src/a.ts", helpers, &body), true, &row);
        }
    }
}

/// An import is an object that unknown code has, and an `await` or a loop runs its code.
#[test]
fn imported_promise_or_list_lets_a_function_through() {
    for tried in ["await cache;", "for (const i of cache) { calc(1); }"] {
        check_both(TYPESCRIPT, "", "mystery(X);", tried);
    }
}

/// The caught value is stored where a later call may find it.
#[test]
fn caught_value_that_is_stored_outside() {
    let one = log("1");
    let put = "function put(o, w) { o.ws = w; }";
    let kept = |helpers: &str, before: &str, given: &str, store: &str| {
        let body = format!(
            "{before} try {{ mystery({given}); }} catch (e) {{ {store} }} {GUARD} {one} {WRITE}"
        );
        (script("src/a.ts", helpers, &body), body)
    };
    let own = "const d = { a: 1 };";
    for (helpers, before, store) in [
        ("", "", "cache.f = e;"),
        ("", "", "other.f = e;"),
        ("", "", "other.state.f = e;"),
        ("", "", "other.f = e.message;"),
        (put, "", "put(other, e);"),
        ("", own, "d.f = e; other.d = d;"),
    ] {
        for (given, proof) in [("ws", false), ("1", true)] {
            let (state, body) = kept(helpers, before, given, store);
            check(&state, proof, &body);
        }
    }
    // Other code has the object already when the value is put into it.
    let shared = format!("{own} other.d = d;");
    for (store, proof) in [("d.f = e;", false), ("d.f = 1;", true)] {
        let (state, body) = kept("", &shared, "ws", store);
        check(&state, proof, &body);
    }
    let (state, body) = kept("", own, "ws", "d.f = e;");
    check(&state, true, &body);
}

/// The caught value is put into an object of this function that a modeled call was given
/// before. The first of these calls may have kept the object, so a later call finds the value
/// there. The other rows show the cost: the object is also counted as known after a pure call,
/// the check itself, a list, a closure or a helper of the file got it.
#[test]
fn caught_value_that_is_stored_in_an_object_that_a_call_was_given() {
    let put = "function put(o, w) { o.ws = w; }";
    let end = format!("{GUARD} {} {WRITE}", log("1"));
    for shared in [
        log("d").as_str(),
        "calc(d);",
        "admin(u, d);",
        "const l = [d];",
        "const f = () => d;",
        "put(d, 1);",
    ] {
        for (store, proof) in [("d.f = e;", false), ("d.f = 1;", true)] {
            let body = format!(
                "const d = {{ a: 1 }}; {shared} try {{ mystery(ws); }} catch (e) {{ {store} }} {end}"
            );
            let row = format!("{put}\n{body}");
            check(&script("src/a.ts", put, &body), proof, &row);
        }
    }
}

/// `raise box.err` in a handler links the first exception to that error, and whoever has
/// the box can find it there.
#[test]
fn python_exception_that_is_linked_to_a_part_of_an_object() {
    for (raised, given) in [
        ("other.err", "other"),
        ("other.a.err", "other"),
        ("other.a.err", "other.a"),
    ] {
        for (value, proof) in [("ws", false), ("1", true)] {
            let inner = format!("try:\n    mystery({value})\nexcept:\n    raise {raised}");
            let caught = [PY_GUARD.to_owned(), py_log(given), PY_WRITE.to_owned()];
            let body = handler("", &inner, &caught, &[]);
            check(&python("", &body), proof, &body.join("\n"));
        }
    }
}

/// The raised value may be one of several, or a helper raises its argument.
#[test]
fn python_exception_that_is_linked_to_one_of_several_values() {
    let fail = "def fail(o):\n    raise o";
    let part = "def fail(o):\n    raise o.err";
    let late = "def fail(o):\n    mystery(1)\n    raise o";
    for (helpers, raised) in [
        ("", "raise other if flag else v"),
        ("", "raise other or v"),
        ("", "raise await other"),
        (fail, "fail(other)"),
        (part, "fail(other)"),
        (late, "fail(other)"),
    ] {
        for (value, proof) in [("ws", false), ("1", true)] {
            let inner = format!("try:\n    mystery({value})\nexcept:\n    {raised}");
            let caught = [PY_GUARD.to_owned(), py_log("other"), PY_WRITE.to_owned()];
            let body = handler("", &inner, &caught, &[]);
            let row = format!("{helpers}\n{}", body.join("\n"));
            check(&python(helpers, &body), proof, &row);
        }
    }
}

/// Only a part of the caught value is given to the call.
#[test]
fn part_of_a_caught_value() {
    let part = log("e.message");
    for file in SCRIPTS {
        for (value, proof) in [("ws", false), ("1", true)] {
            let body =
                format!("try {{ mystery({value}); }} catch (e) {{ {GUARD} {part} {WRITE} }}");
            check(&script(file, "", &body), proof, &format!("{file} {body}"));
        }
    }
    let (guard, write) = (PY_GUARD.to_owned(), PY_WRITE.to_owned());
    for (value, proof) in [("ws", false), ("1", true)] {
        let caught = [guard.clone(), py_log("e.args"), write.clone()];
        let body = handler("", &format!("mystery({value})"), &caught, &[]);
        check(&python("", &body), proof, &body.join("\n"));
    }
}

/// Ordinary code after unknown code was given the row. None of it runs what that stored.
#[test]
fn code_that_runs_nothing_of_unknown_code_keeps_its_proof() {
    for (helpers, before, tried) in [
        ("", "mystery(ws);", "calc(1);"),
        ("", "mystery(ws);", "await fetch(id);"),
        ("", "mystery(ws);", "await calc(1);"),
        ("", "mystery(ws);", "for (const i of [1, 2]) { calc(1); }"),
        (
            "",
            "const l = await fetch(id); mystery(ws);",
            "for (const i of l) { calc(1); }",
        ),
        (
            "",
            "mystery(ws);",
            r#"await query("INSERT INTO log(x) VALUES ($1)", [v]);"#,
        ),
    ] {
        for body in uses(before, tried) {
            check(
                &script("src/a.ts", helpers, &body),
                true,
                &format!("{helpers}\n{body}"),
            );
        }
    }
    // The write itself may be given the caught value.
    for file in SCRIPTS {
        for value in ["e", "e.message"] {
            let write = WRITE.replace("[v,", &format!("[{value},"));
            let body = format!("try {{ mystery(ws); }} catch (e) {{ {GUARD} {write} }}");
            check(&script(file, "", &body), true, &format!("{file} {body}"));
        }
    }
}

/// The price of the rule: what a helper of the file returns is not known to come from a
/// loader, so waiting for it counts like waiting for an object of unknown code. A helper
/// that ends with an `await` has no described body, so it counts as unknown code itself.
#[test]
fn awaited_helper_costs_the_proof() {
    let one = "async function one(i) { return await fetch(i); }";
    let two = format!("{one}\nasync function two(i) {{ return await one(i); }}");
    let plain = "async function one(i) { return fetch(i); }";
    for (helpers, tried) in [
        (one, "await one(id);"),
        (two.as_str(), "await two(id);"),
        (plain, "await one(id);"),
    ] {
        for (before, proof) in [("mystery(ws);", false), ("mystery(1);", helpers == plain)] {
            for body in uses(before, tried) {
                let row = format!("{helpers}\n{body}");
                check(&script("src/a.ts", helpers, &body), proof, &row);
            }
        }
        for body in harmless("mystery(ws);", tried) {
            let row = format!("{helpers}\n{body}");
            check(&script("src/a.ts", helpers, &body), true, &row);
        }
    }
}

/// A helper gives unknown code an object that it made or loaded itself, and returns it. No
/// argument shows that.
#[test]
fn row_that_a_helper_gave_away_before_it_returned_it() {
    for (helper, before) in [
        (
            "async function load() { const r = await fetch(1); mystery(r); return r; }",
            "const r = await load();",
        ),
        (
            "async function load(i) { const r = await fetch(i); mystery(r); return r; }",
            "const r = await load(1);",
        ),
        (
            "async function load(i) { const r = await fetch(i); mystery(r); return r; }",
            "const r = await load(id);",
        ),
        (
            "function make() { const r = { id: 1 }; mystery(r); return r; }",
            "const r = make();",
        ),
        (
            "function pick(o) { const r = { id: 1 }; o.ws = r; return r; }",
            "const r = pick(other);",
        ),
    ] {
        for (tried, proof) in [("mystery(1);", false), ("calc(1);", true)] {
            for body in uses(before, tried) {
                let body = body.replace("ws", "r");
                let row = format!("{helper}\n{body}");
                check(&script("src/a.ts", helper, &body), proof, &row);
            }
        }
    }
    // The helper stores its row in two arguments and returns nothing.
    let both = "function both(o, d) { const r = { id: 1 }; o.ws = r; d.ws = r; }";
    for (tried, proof) in [("mystery(1);", false), ("calc(1);", true)] {
        for body in uses("const d = { a: 1 }; both(other, d);", tried) {
            let body = body
                .replace("u, ws)", "u, d.ws)")
                .replace("ws.id", "d.ws.id");
            let row = format!("{both}\n{body}");
            check(&script("src/a.ts", both, &body), proof, &row);
        }
    }
}

#[test]
fn python_row_that_a_helper_gave_away_before_it_returned_it() {
    let load = "async def load():\n    r = await fetch(1)\n    mystery(r)\n    return r";
    let (guard, write) = (PY_GUARD.replace("ws", "r"), PY_WRITE.replace("ws", "r"));
    for (tried, proof) in [("mystery(1)", false), ("calc(1)", true)] {
        let inside = [guard.clone(), py_log("e"), write.clone()];
        let after = [guard.clone(), py_log("1"), write.clone()];
        for body in [
            handler("r = await load()", tried, &inside, &[]),
            handler("r = await load()", tried, &[py_log("e")], &after),
        ] {
            check(&python(load, &body), proof, &body.join("\n"));
        }
    }
}

/// Nobody was given the list, but it was stored where unknown code can find it.
#[test]
fn list_that_was_only_stored_lets_a_function_through() {
    for made in ["const l = [1];", "const l = await fetch(1);"] {
        for store in [
            "other.l = l;",
            "other.a.l = l;",
            "cache.l = l;",
            "const d = { l }; other.d = d;",
            "const d = { a: 1 }; other.d = d; d.l = l;",
        ] {
            for tried in [
                "for (const i of l) { calc(1); }",
                "await l;",
                "const n = `a ${l}`;",
            ] {
                for (store, proof) in [(store, false), ("other.n = 1;", true)] {
                    for body in uses(&format!("{made} {store} mystery(1);"), tried) {
                        check(&script("src/a.ts", "", &body), proof, &body);
                    }
                }
            }
        }
    }
}

/// A helper that only reads runs no code of others, but what it returns is asked itself.
#[test]
fn part_of_a_result_that_a_reading_helper_returns() {
    let get = "function get(o) { return o.ready; }";
    check_both(
        TYPESCRIPT,
        get,
        "const box = mystery(X);",
        "calc(get(box)[id]);",
    );
}

/// A helper that was given the row in the handler, before the check. None of these raises
/// its argument, so the row does not hold the caught value.
#[test]
fn helper_in_a_handler_that_raises_nothing() {
    for helper in [
        "function audit(o) { return o.id; }",
        "function audit(o) { mystery(o); }",
    ] {
        for body in [
            format!("try {{ mystery(ws); }} catch (e) {{ audit(ws); {GUARD} {WRITE} }}"),
            format!("try {{ mystery(ws); }} catch (e) {{ audit(ws); }} {GUARD} {WRITE}"),
        ] {
            let row = format!("{helper}\n{body}");
            check(&script("src/a.ts", helper, &body), true, &row);
        }
    }
}

/// The same after the handler, for a helper that returns its argument or a part of it. An
/// inner helper that raises nothing changes nothing.
#[test]
fn helper_after_a_handler_that_raises_nothing() {
    let part = "function audit(o) { return o.id; }";
    let whole = "function audit(o) { return o; }";
    let inner = "function part(o) { return o.id; }\nfunction audit(o) { part(o); return o; }";
    for helper in [part, whole, inner] {
        let body = format!("try {{ mystery(ws); }} catch (e) {{}} audit(ws); {GUARD} {WRITE}");
        let row = format!("{helper}\n{body}");
        check(&script("src/a.ts", helper, &body), true, &row);
    }
}

/// A helper raises its argument in a way that its summary does not name. In Python the
/// raised argument then holds the first exception.
#[test]
fn python_helper_that_may_raise_its_argument() {
    let pick = "def pick(o, f):\n    if f:\n        raise o\n    return o";
    let nested = format!("{pick}\ndef outer(o, f):\n    pick(o, f)");
    let returned = format!("{pick}\ndef outer(o, f):\n    pick(o, f)\n    return o");
    let handled = "def quiet(o):\n    try:\n        raise o\n    except:\n        pass";
    let promise = "async def g(o):\n    raise o\ndef f(o):\n    return g(o)";
    let result = "def same(o):\n    return o\ndef fail(o):\n    raise same(o)";
    for (helpers, call) in [
        (pick, "pick(other, flag)"),
        (returned.as_str(), "outer(other, flag)"),
        (nested.as_str(), "outer(other, flag)"),
        (handled, "quiet(other)"),
        (promise, "await f(other)"),
        (result, "fail(other)"),
    ] {
        for (value, proof) in [("ws", false), ("1", true)] {
            let inner = format!("try:\n    mystery({value})\nexcept:\n    {call}");
            // The second call can be reached only if the helper returns.
            let inside = [PY_GUARD.to_owned(), py_log("other"), PY_WRITE.to_owned()];
            let body = handler("", &inner, &inside, &inside);
            let row = format!("{helpers}\n{}", body.join("\n"));
            check(&python(helpers, &body), proof, &row);
        }
    }
}

/// A function that the handler defines is called as a value. Such a value may be any function,
/// and a function can raise what it captured.
#[test]
fn python_call_that_may_raise_what_it_can_reach() {
    let raiser = "def raiser(x):\n    raise x";
    let fail = "def fail():\n    raise other";
    let alias = "def fail():\n    raise other\nf = fail";
    let pick = "def pick(o, f):\n    f(o)\n    return o";
    let run = "def pick(o, f):\n    f()\n    return o";
    let make = "def make(o):\n    def g():\n        raise o\n    return g";
    let start = "def start(f):\n    f()";
    let both = "def start(f, x):\n    f(x)";
    let own = "def pick(o):\n    def g(x):\n        raise x\n    g(o)\n    return o";
    for (helpers, before, call) in [
        (pick, raiser, "pick(other, raiser)"),
        (both, raiser, "start(raiser, other)"),
        (own, "", "pick(other)"),
        ("", raiser, "raiser(other)"),
    ] {
        for (value, proof) in [("ws", false), ("1", true)] {
            let inner = format!("try:\n    mystery({value})\nexcept:\n    {call}");
            let inside = [PY_GUARD.to_owned(), py_log("other"), PY_WRITE.to_owned()];
            let body = handler(before, &inner, &inside, &inside);
            let row = format!("{helpers}\n{}", body.join("\n"));
            check(&python(helpers, &body), proof, &row);
        }
    }
    // A function that captures a value is not supported yet if the handler itself defines it,
    // so these rows have no twin that is a proof. They only show that there is no proof. In a
    // helper such a function is supported.
    for (helpers, before, call) in [
        (run, fail, "pick(1, fail)"),
        ("", fail, "fail()"),
        ("", alias, "f()"),
        // A helper made the function and returned it.
        (make, "f = make(other)", "f()"),
        // The function is given to a helper that runs it.
        (start, fail, "start(fail)"),
    ] {
        let inner = format!("try:\n    mystery(ws)\nexcept:\n    {call}");
        let inside = [PY_GUARD.to_owned(), py_log("other"), PY_WRITE.to_owned()];
        let body = handler(before, &inner, &inside, &inside);
        let row = format!("{helpers}\n{}", body.join("\n"));
        check(&python(helpers, &body), false, &row);
    }
    // A function of the module that is used as a value is not read yet, so these rows have
    // no twin. They only show that there is no proof.
    let pick = format!("{raiser}\n{pick}");
    for call in ["pick(other, raiser)", "f = raiser\n    f(other)"] {
        let inner = format!("try:\n    mystery(ws)\nexcept:\n    {call}");
        let inside = [PY_GUARD.to_owned(), py_log("other"), PY_WRITE.to_owned()];
        let body = handler("", &inner, &inside, &inside);
        check(&python(&pick, &body), false, &body.join("\n"));
    }
}

/// KNOWN GAP, not a correct answer: a function of the file that may raise is given to a
/// modeled call, or a coroutine that was made before the `try` is awaited in the handler. What
/// it raises holds the first exception, but only the call of a helper or of a value is followed.
/// The rows with a literal are correct. A repair has to change this test.
#[test]
fn known_gap_function_or_coroutine_that_raises_in_a_handler() {
    let raiser = "def raiser(x):\n    raise x";
    let later = "async def g(o):\n    raise o";
    let inner = "def pick(o, f):\n    if f:\n        raise o\n    return 1\n\
                 async def g(o):\n    return pick(o, 1)";
    for (helpers, before, call) in [
        ("", raiser, "calc(raiser, other)"),
        ("", raiser, "calc([raiser], other)"),
        (later, "p = g(other)", "await p"),
        (inner, "p = g(other)", "await p"),
    ] {
        for value in ["ws", "1"] {
            let inner = format!("try:\n    mystery({value})\nexcept:\n    {call}");
            let inside = [PY_GUARD.to_owned(), py_log("other"), PY_WRITE.to_owned()];
            let body = handler(before, &inner, &inside, &inside);
            let row = format!("{helpers}\n{}", body.join("\n"));
            check(&python(helpers, &body), true, &row);
        }
    }
}

/// KNOWN GAP, not a correct answer: a helper of the file has the `try` itself. It gives the row
/// to unknown code and raises its other argument while it handles the exception. The handler of
/// the caller, or the helper itself, catches that object again. The rows with a literal are
/// correct. A repair has to change this test.
#[test]
fn known_gap_helper_that_raises_an_argument_in_its_own_handler() {
    let raises =
        "def attempt(row, o):\n    try:\n        mystery(row)\n    except:\n        raise o";
    let quiet = "def attempt(row, o):\n    try:\n        try:\n            mystery(row)\n        \
                 except:\n            raise o\n    except:\n        pass";
    for value in ["ws", "1"] {
        let call = format!("attempt({value}, other)");
        let inside = [PY_GUARD.to_owned(), py_log("other"), PY_WRITE.to_owned()];
        let body = handler("", &call, &inside, &[]);
        let row = format!("{raises}\n{}", body.join("\n"));
        check(&python(raises, &body), true, &row);
        let body: Vec<String> = [call].into_iter().chain(inside).collect();
        let row = format!("{quiet}\n{}", body.join("\n"));
        check(&python(quiet, &body), true, &row);
    }
}

/// The raised value is the result of a call that was given the argument, or a helper waits for
/// a coroutine that raises it.
#[test]
fn python_raised_value_that_came_from_an_argument() {
    let same = "def same(o):\n    return o";
    let part = "def part(o):\n    return o.err";
    let fill = "def fill(o, e):\n    o.err = e";
    let later = "async def g(o):\n    raise o";
    let waits = format!("{later}\nasync def finish(p):\n    await p");
    for (helpers, before, raised) in [
        (same, "", "raise same(other)"),
        (same, "", "x = same(other)\n    raise x"),
        (part, "", "raise part(other)"),
        (waits.as_str(), "p = g(other)", "await finish(p)"),
        // The raised value is read out of a list that holds the argument.
        ("", "l = [other]", "raise l[0]"),
        // The result of a modeled call may be the argument.
        ("", "", "raise calc(other)"),
        // The helper put the argument into the object that the raised value is read from. The
        // twin is no proof today, so this row only shows that there is none.
        (fill, "fill(v, other)", "raise v.err"),
    ] {
        for (value, proof) in [("ws", false), ("1", true)] {
            if proof && helpers == fill {
                continue;
            }
            let inner = format!("try:\n    mystery({value})\nexcept:\n    {raised}");
            let inside = [PY_GUARD.to_owned(), py_log("other"), PY_WRITE.to_owned()];
            let body = handler(before, &inner, &inside, &inside);
            let row = format!("{helpers}\n{}", body.join("\n"));
            check(&python(helpers, &body), proof, &row);
        }
    }
}

/// Waiting for a loader in the handler links nothing, since no function of the file raises.
#[test]
fn python_loader_in_a_handler_keeps_the_proof() {
    let caught = [
        "l = await fetch(id)".to_owned(),
        PY_GUARD.to_owned(),
        py_log("l"),
        PY_WRITE.to_owned(),
    ];
    let body = handler("", "mystery(ws)", &caught, &[]);
    check(&python("", &body), true, &body.join("\n"));
}

/// None of these helpers raises its argument, so the row does not hold the caught value.
#[test]
fn python_helper_that_raises_nothing() {
    let part = "def audit(o):\n    return o.id";
    let whole = "def audit(o):\n    return o";
    let inner = "def part(o):\n    return o.id\ndef audit(o):\n    part(o)\n    return o";
    for helpers in [part, whole, inner] {
        let (guard, write) = (PY_GUARD.to_owned(), PY_WRITE.to_owned());
        let body = handler(
            "",
            "mystery(ws)",
            &["pass".to_owned()],
            &["audit(ws)".to_owned(), guard, write],
        );
        let row = format!("{helpers}\n{}", body.join("\n"));
        check(&python(helpers, &body), true, &row);
    }
}

/// The price of the rule on Python: a helper that may raise counts as one that raises its
/// arguments, even if it raises only an error of its own. A function that the handler
/// defines counts whatever it does.
#[test]
fn python_helper_that_may_raise_costs_the_proof() {
    let need = "def need(o):\n    if o.closed:\n        raise Other()";
    let save = "async def save(o):\n    await calc(o.id)";
    let show = "def show(x):\n    return x";
    for (helpers, before, call) in [
        (need, "", "need(ws)"),
        (save, "", "await save(ws)"),
        ("", show, "show(ws)"),
    ] {
        for (value, proof) in [("ws", false), ("1", true)] {
            let body = handler(
                before,
                &format!("mystery({value})"),
                &["pass".to_owned()],
                &[call.to_owned(), PY_GUARD.to_owned(), PY_WRITE.to_owned()],
            );
            let row = format!("{helpers}\n{}", body.join("\n"));
            check(&python(helpers, &body), proof, &row);
        }
    }
}

/// A `throw` in TypeScript, TSX or JavaScript changes nothing in the thrown value, so the
/// row does not hold the first exception and the check after it counts.
#[test]
fn throw_leaves_the_thrown_value_as_it_is() {
    let pick = "function pick(o, f) { if (f) { throw o.err; } return o.id; }";
    let nested = format!("{pick}\nfunction outer(o, f) {{ pick(o, f); }}");
    let result = "function same(o) { return o; }\nfunction fail(o) { throw same(o); }";
    let handled = "function quiet(o) { try { throw o; } catch { calc(1); } }";
    let need = "function need(o) { if (o.closed) { throw 1; } }";
    let save = "async function save(o) { await calc(o.id); }";
    for file in SCRIPTS {
        for (helpers, call) in [
            (pick, "pick(ws, flag);"),
            (nested.as_str(), "outer(ws, flag);"),
            (handled, "quiet(ws);"),
            (need, "need(ws);"),
            (save, "await save(ws);"),
            (result, "if (flag) { fail(ws); }"),
            ("", "throw ws;"),
        ] {
            // On the others a helper that calls an import costs the proof by itself.
            if file != &"src/a.ts" && [handled, save].contains(&helpers) {
                continue;
            }
            for value in ["ws", "1"] {
                let tried = format!("try {{ mystery({value}); }} catch (e)");
                // The last two leave the function, so they need a handler around them.
                let body = if call.contains("fail") || call.contains("throw") {
                    format!("try {{ {tried} {{ {call} }} }} catch (a) {{ {GUARD} {WRITE} }}")
                } else {
                    format!("{tried} {{}} {call} {GUARD} {WRITE}")
                };
                let row = format!("{file} {helpers}\n{body}");
                check(&script(file, helpers, &body), true, &row);
            }
        }
    }
}

/// The price of the rule: an earlier `try` that ran unknown code counts for a later `catch`
/// if its own `catch` goes on to the later code, even if the later `try` runs only modeled
/// calls.
#[test]
fn earlier_try_costs_a_later_catch_the_proof() {
    let e = log("e");
    for file in SCRIPTS {
        for (value, first, proof) in [("ws", "", false), ("ws", "return;", true), ("1", "", true)] {
            let body = format!(
                "try {{ mystery({value}); }} catch (a) {{ {first} }} \
                 try {{ calc(1); }} catch (e) {{ {GUARD} {e} {WRITE} }}"
            );
            check(&script(file, "", &body), proof, &format!("{file} {body}"));
        }
    }
}

/// The same on Python, where each of these runs a method of the object.
#[test]
fn python_exception_that_an_await_or_a_loop_lets_through() {
    let (guard, write) = (PY_GUARD.to_owned(), PY_WRITE.to_owned());
    for (helpers, tried) in [
        ("", "await ws.ready"),
        ("", "for i in ws.items:\n    calc(1)"),
        ("", "for i in ws:\n    calc(1)"),
        (
            "async def settle(p):\n    await p",
            "await settle(ws.ready)",
        ),
        ("async def ready(o):\n    await o.ready", "await ready(ws)"),
        ("def same(o):\n    return o", "await same(ws.ready)"),
        ("async def same(o):\n    return o", "await same(ws.ready)"),
    ] {
        for (value, proof) in [("ws", false), ("1", true)] {
            let before = format!("mystery({value})");
            let inside = [guard.clone(), py_log("e"), write.clone()];
            let after = [guard.clone(), py_log("1"), write.clone()];
            for body in [
                handler(&before, tried, &inside, &[]),
                handler(&before, tried, &[py_log("e")], &after),
            ] {
                let row = format!("{helpers}\n{}", body.join("\n"));
                check(&python(helpers, &body), proof, &row);
            }
        }
    }
}

/// Each construct here gives something that is no literal to unknown code by itself, so a
/// literal in place of the row is no twin. The twin gives the caught value to no call
/// between the check and the write. All rows were proofs before caught values were followed.
#[test]
fn construct_that_gives_the_row_away_by_itself() {
    for (before, tried) in [
        ("mystery(ws);", "const [a] = ws.items;"),
        ("mystery(ws);", "const a = [...ws.items];"),
        ("mystery(ws);", "calc(...ws.items);"),
        ("mystery(ws);", "ws.toString();"),
        ("", "const [a] = mystery(ws);"),
        ("", "await Promise.all([mystery(ws)]);"),
    ] {
        for body in uses(before, tried) {
            check(&script("src/a.ts", "", &body), false, &body);
        }
        for body in harmless(before, tried) {
            check(&script("src/a.ts", "", &body), true, &body);
        }
    }
    for file in ["src/a.tsx", "src/a.js"] {
        for body in uses("mystery(ws);", "ws.toString();") {
            check(&script(file, "", &body), false, &format!("{file} {body}"));
        }
        for body in harmless("mystery(ws);", "ws.toString();") {
            check(&script(file, "", &body), true, &format!("{file} {body}"));
        }
    }
    let (guard, write) = (PY_GUARD.to_owned(), PY_WRITE.to_owned());
    for tried in ["ws.refresh()", "str(ws)", "len(ws)"] {
        let given = [guard.clone(), py_log("e"), write.clone()];
        let earlier = [py_log("e"), guard.clone(), write.clone()];
        for (caught, proof) in [(given, false), (earlier, true)] {
            let body = handler("mystery(ws)", tried, &caught, &[]);
            check(&python("", &body), proof, &body.join("\n"));
        }
    }
}

/// Unknown code that was given the row can store a `toString` or a `valueOf` in it that
/// throws a function which changes the row. An operator runs it.
#[test]
fn function_that_an_operator_lets_through() {
    for operator in [
        "`a ${ws}`",
        "`a ${ws.name}`",
        "ws + 1",
        "ws.n + 1",
        "ws < 1",
        "ws == 1",
        "ws - 1",
        "-ws",
        "+ws",
    ] {
        check_both(
            TYPESCRIPT,
            "",
            "mystery(X);",
            &format!("const n = {operator};"),
        );
    }
    check_both(
        TYPESCRIPT,
        "",
        "const m = mystery(X);",
        "const n = `a ${m}`;",
    );
}

/// The operator stands in a helper of the file. Its summary says that it may change
/// anything, so the call counts as unknown code. A literal argument costs the proof too.
#[test]
fn operator_in_a_helper_counts_as_unknown_code() {
    for helper in [
        "function text(o) { return `a ${o}`; }",
        "function text(o) { return o < 1; }",
        "function text(o) { return -o; }",
    ] {
        for tried in ["const n = text(ws);", "const n = text(1);"] {
            for body in uses("mystery(ws);", tried) {
                let row = format!("{helper}\n{body}");
                check(&script("src/a.ts", helper, &body), false, &row);
            }
            for body in harmless("mystery(ws);", tried) {
                let row = format!("{helper}\n{body}");
                check(&script("src/a.ts", helper, &body), true, &row);
            }
        }
    }
}

/// These operands cannot run code of an object that unknown code changed.
#[test]
fn operator_that_runs_nothing_of_unknown_code() {
    for tried in [
        "const n = 1 + 2;",
        "const a = `a ${1}`; const n = `b ${a}`;",
        "const l = await fetch(id); const n = `a ${l}`;",
        "const l = await fetch(id); const n = `a ${l.name}`;",
        "const l = await fetch(id); const n = l.name + 1;",
    ] {
        for body in uses("mystery(ws);", tried) {
            check(&script("src/a.ts", "", &body), true, &body);
        }
    }
}

/// The price of the rule: the operands of most operators are not known, and a parameter may
/// be an object that unknown code has.
#[test]
fn operator_that_costs_the_proof() {
    for tried in [
        "const n = id === 1;",
        "const n = typeof id;",
        "const n = `a ${id}`;",
        "for (let i = 0; i < 3; i++) { calc(i + 1); }",
    ] {
        check_both(TYPESCRIPT, "", "mystery(X);", tried);
    }
}

/// A row of TypeScript whose `try` gives `value` to unknown code.
fn caught_row(before: &str, inside: &str, after: &str, value: &str) -> String {
    format!("{before} try {{ mystery({value}); }} catch (e) {{ {inside} }} {after}")
}

/// A check after a call that was given the caught value. The result of that call may be an
/// object of the caller only if what the call was given is connected with one. Then the
/// check may run what unknown code made, so the write is no proof.
#[test]
fn check_after_a_call_that_was_given_the_caught_value() {
    let (e, end) = (log("e"), format!("{GUARD} {WRITE}"));
    let result = format!("const r = {}", log("e").trim_end_matches(';'));
    let after_check = |code: &str| format!("{GUARD} {code} {WRITE}");
    // Each row stays Unknown, and its twin, where unknown code is given a constant, is a proof.
    let twins = [
        ("", format!("{result}; ws.r = r;"), end.clone()),
        (
            "",
            format!("{result}; Object.assign(ws, {{ r: r }});"),
            end.clone(),
        ),
        ("", log("e, ws"), end.clone()),
        ("", log("[ws.id], e"), end.clone()),
        (
            "const box = { a: 1 }; box.w = ws;",
            log("e, box"),
            end.clone(),
        ),
        ("const list = [ws];", log("e, list"), end.clone()),
        ("", e.clone(), after_check("calc(1);")),
        ("", e.clone(), format!("{GUARD} {GUARD} calc(1); {WRITE}")),
        ("", "ws.err = e;".to_owned(), end.clone()),
    ];
    for (before, inside, after) in &twins {
        for (value, proof) in [("ws", false), ("1", true)] {
            let body = caught_row(before, inside, after, value);
            check(&script("src/a.ts", "", &body), proof, &body);
        }
    }
    // The row reaches the logged object in another way than by a direct step, or the other
    // way round. Only the side that must stay Unknown is checked here.
    let put = "function put(o, w) { o.w = w; }";
    let unknown = [
        ("", "const box = { a: 1 }; put(box, ws);", log("e, box")),
        (
            "",
            "const box = { a: 1 }; Object.assign(box, { w: ws });",
            log("e, box"),
        ),
        ("", "const list = [1]; list.push(ws);", log("e, list")),
        ("", "const box = { a: {} }; box.a.w = ws;", log("e, box")),
        ("", "const box = { a: 1 }; put(ws, box);", log("e, box")),
        ("", "const box = { a: 1 }; ws.a.b = box;", log("e, box")),
        (
            "",
            "const box = { a: 1 }; ws.list.push(box);",
            log("e, box"),
        ),
    ];
    for (_, before, inside) in unknown {
        let body = caught_row(before, &inside, &end, "ws");
        let row = format!("{put}\n{body}");
        check(&script("src/a.ts", put, &body), false, &row);
    }
    // Only the caught value, constants and literals of this function reach the logging call.
    let proofs = [
        (String::new(), e.clone()),
        (String::new(), log(r#""text", e"#)),
        (String::new(), log("{ m: e }")),
        (String::new(), format!("{e} {e}")),
        (String::new(), format!("{result}; const q = {}", log("r"))),
        (String::new(), format!("{e} calc(1);")),
    ];
    for (before, inside) in &proofs {
        for value in ["ws", "1"] {
            let body = caught_row(before, inside, &end, value);
            check(&script("src/a.ts", "", &body), true, &body);
        }
    }
}

/// The row is stored through the result of a helper that returns a list with the object in
/// it. The helper itself stores nothing, so only what its result was made of connects the
/// two. The twin that stores a constant is Unknown today too, so it is not checked here.
#[test]
fn row_stored_through_what_a_helper_made_of_the_logged_object() {
    let both = "function both(a, o) { return [a, o]; }";
    let before = "const box = { a: 1 }; const l = both(1, box); l[1].f = ws;";
    let end = format!("{GUARD} {WRITE}");
    let body = caught_row(before, &log("e, box"), &end, "ws");
    for file in ["src/a.ts", "src/a.tsx", "src/a.js"] {
        let row = format!("{file} {both}\n{body}");
        check(&script(file, both, &body), false, &row);
    }
}

/// A literal of this function that unknown code was also given may hold the row, so the
/// logged value reaches an object of the caller.
#[test]
fn literal_that_unknown_code_was_given_is_no_private_value() {
    let end = format!("{GUARD} {WRITE}");
    let keep = "function keepError(o) { mystery(o); }";
    let rows = [
        ("const box = { a: 1 }; mystery(box);", log("e, box")),
        ("const box = { a: 1 }; mystery(box);", log("e, box.w")),
        ("const list = []; mystery(list);", log("e, list")),
        (
            "const box = { a: 1 };",
            format!("mystery(box); {}", log("e, box")),
        ),
        (
            "const box = { a: 1 };",
            format!("mystery(box); {}", log("e, box.w")),
        ),
        (
            "const box = { a: 1 };",
            format!("mystery(box); {}", log("e, [box]")),
        ),
        (
            "const box = { a: 1 };",
            format!("mystery({{ b: box }}); {}", log("e, box")),
        ),
        (
            "const box = { a: 1 };",
            format!("mystery(() => box); {}", log("e, box")),
        ),
        (
            "const box = { a: 1 };",
            format!("keepError(box); {}", log("e, box")),
        ),
    ];
    for (before, inside) in &rows {
        let body = caught_row(before, &format!("{inside} {end}"), "", "ws");
        check(
            &script("src/a.ts", keep, &body),
            false,
            &format!("{keep}\n{body}"),
        );
    }
    // Controls: the literal is only logged, or nothing but the caught value is.
    for inside in [log("e, box"), log("e")] {
        for value in ["ws", "1"] {
            let body = caught_row(
                "const box = { a: 1 };",
                &format!("{inside} {end}"),
                "",
                value,
            );
            check(&script("src/a.ts", "", &body), true, &body);
        }
    }
}

/// Known gap, assumption A7, and every proof of a row with `ws` in the `try` is wrong: a
/// modeled call before the check is given the caught value together with the row, or with an
/// object that holds the row or that unknown code was given, inside one object or list. That
/// call may run what unknown code put into the row. The test records today's answer, so a
/// change shows up here. Each twin, where unknown code in the `try` is given only a constant,
/// is a proof as well.
#[test]
fn known_gap_caught_value_logged_with_the_row_or_its_holder() {
    let end = format!("{GUARD} {WRITE}");
    // An object literal costs the proof on TSX and JavaScript by itself, so they have lists only.
    let objects = [
        ("", log("{ m: e, w: ws }")),
        (
            "const box = { a: 1 }; mystery(box);",
            log("{ m: e, b: box }"),
        ),
        ("const box = { a: 1 }; box.x = ws;", log("[e, box]")),
    ];
    let lists = [
        ("", log("[e, ws]")),
        ("const box = [1]; mystery(box);", log("[e, box]")),
    ];
    for value in ["ws", "1"] {
        for (before, inside) in &objects {
            let body = caught_row(before, &format!("{inside} {end}"), "", value);
            check(&script("src/a.ts", "", &body), true, &body);
        }
        for (before, inside) in &lists {
            let body = caught_row(before, &format!("{inside} {end}"), "", value);
            for file in SCRIPTS {
                check(&script(file, "", &body), true, &format!("{file} {body}"));
            }
        }
        let end = [PY_GUARD.to_owned(), PY_WRITE.to_owned()];
        for (before, inside) in [("", "[e, ws]"), ("box = [1]\nmystery(box)", "[e, box]")] {
            let body = handler(
                before,
                &format!("mystery({value})"),
                &[py_log(inside)],
                &end,
            );
            check(&python("", &body), true, &body.join("\n"));
        }
    }
}

/// Known gap, and every proof here is wrong: a modeled call after the check is given a value
/// that the caller passed, or that an imported function returned or threw although it was not
/// given the row. That value can be, or hold, a function that changes the row, because its
/// author may have had the row before. The write is still a proof in all four languages. The
/// test records today's answers, so a change shows up here. Each twin logs a constant.
#[test]
fn known_gap_function_that_the_caller_or_an_import_already_had() {
    // What stands before the check, or in a `try` around it, and what is logged after it.
    let forms = [
        ("", "", "other"),
        ("", "", "other.f"),
        ("x = await other", "", "x"),
        ("x = mystery(1)", "", "x"),
        ("", "await other", "e"),
        ("", "await mystery(1)", "e"),
    ];
    for (before, tried, used) in forms {
        for extra in [used, "1"] {
            let checked = format!("{GUARD} {} {WRITE}", log(extra));
            let body = if !tried.is_empty() {
                format!("try {{ {tried}; }} catch (e) {{ {checked} }}")
            } else if before.is_empty() {
                checked
            } else {
                format!("const {before}; {checked}")
            };
            for file in ["src/a.ts", "src/a.tsx", "src/a.js"] {
                check(&script(file, "", &body), true, &format!("{file} {body}"));
            }
            let checked = [PY_GUARD.to_owned(), py_log(extra), PY_WRITE.to_owned()];
            let body = if tried.is_empty() {
                lines(before).into_iter().chain(checked).collect()
            } else {
                handler("", tried, &checked, &[])
            };
            check(&python("", &body), true, &body.join("\n"));
        }
    }
}

/// Known gap, and the proof with the awaited check is wrong: a modeled call is given a function
/// of the caller, which may wait and change the row while the handler waits for the second
/// check. The twin makes that check with a synchronous guard, directly before the write, so
/// nothing can run in between, and its proof is right. The test records today's answers.
#[test]
fn known_gap_awaited_check_after_a_function_of_the_caller() {
    for second in ["await adminLater(u, ws)", "admin(u, ws)"] {
        let body = format!("{GUARD} {} {second}; {WRITE}", log("other.f"));
        for file in ["src/a.ts", "src/a.tsx", "src/a.js"] {
            check(&script(file, "", &body), true, &format!("{file} {body}"));
        }
        let body = [
            PY_GUARD.to_owned(),
            py_log("other.f"),
            second.to_owned(),
            PY_WRITE.to_owned(),
        ];
        let later = "from authlib import adminLater";
        check(&python(later, &body), true, &body.join("\n"));
    }
}

/// The promise is made before the `try`, so the call that made it cannot fail there. Only the
/// `await` lets through what the helper threw. The twin throws a number from the same places.
/// Python is in `python_exception_that_a_coroutine_from_before_the_try_raises`.
#[test]
fn function_that_a_promise_from_before_the_try_throws() {
    let throws = |thrown: &str| format!("async function later(o) {{ throw {thrown}; }}");
    for (before, tried) in [
        ("const p = later(ws);", "await p;"),
        ("const l = [later(ws)];", "await l[0];"),
        ("const b = { p: later(ws) };", "await b.p;"),
        ("const p = flag ? later(ws) : later(1);", "await p;"),
        ("const p = later(ws);", "await calc(1); await p;"),
    ] {
        let inside = format!("{GUARD} {} {WRITE}", log("e"));
        let body = format!("{before} try {{ {tried} }} catch (e) {{ {inside} }}");
        for (thrown, proof) in [("() => { mystery(o); }", false), ("1", true)] {
            let helper = throws(thrown);
            let row = format!("{helper}\n{body}");
            check(&script("src/a.ts", &helper, &body), proof, &row);
            // The twin was no proof in these languages when it was measured, so there the rows
            // only show that there is no proof.
            for file in ["src/a.tsx", "src/a.js"] {
                if !proof {
                    check(
                        &script(file, &helper, &body),
                        false,
                        &format!("{file} {row}"),
                    );
                }
            }
        }
    }
}

/// The same on Python, where the exception holds the function. These rows have no twin that is
/// a proof and only show that there is none.
#[test]
fn python_exception_that_a_coroutine_from_before_the_try_raises() {
    let later = "async def later(o):\n    e = Other()\n    e.f = lambda: mystery(o)\n    raise e";
    for (before, tried) in [
        ("p = later(ws)", "await p"),
        ("l = [later(ws)]", "await l[0]"),
        ("p = later(ws) if flag else later(1)", "await p"),
        ("p = later(ws)", "await calc(1)\nawait p"),
    ] {
        let inside = [PY_GUARD.to_owned(), py_log("e"), PY_WRITE.to_owned()];
        let body = handler(before, tried, &inside, &[]);
        check(&python(later, &body), false, &body.join("\n"));
    }
}

/// A second call fails while the first exception is handled. On Python the new exception holds
/// the first one, and with it the function. In TypeScript it does not, so there the rows show
/// the cost of the same rule. The twin throws a number first.
#[test]
fn failure_in_a_handler_carries_the_first_exception() {
    let inside = format!("{GUARD} {} {WRITE}", log("e"));
    let one = log("1");
    for second in [one.as_str(), "await fetch(id);"] {
        let body = format!(
            "try {{ try {{ bad(ws); }} catch (a) {{ {second} }} }} catch (e) {{ {inside} }}"
        );
        for (thrown, proof) in [("() => { mystery(o); }", false), ("1", true)] {
            let helper = format!("function bad(o) {{ throw {thrown}; }}");
            let row = format!("{helper}\n{body}");
            check(&script("src/a.ts", &helper, &body), proof, &row);
        }
    }
    // No twin of these is a proof, so they only show that there is none.
    let bad = "def bad(o):\n    e = Other()\n    e.f = lambda: mystery(o)\n    raise e";
    let one = py_log("1");
    for (how, second) in [
        ("except:", one.as_str()),
        ("except:", "await fetch(id)"),
        ("except:", "admin(u, 1)"),
        ("finally:", one.as_str()),
    ] {
        let tried = format!("try:\n    bad(ws)\n{how}\n    {second}");
        let inside = [PY_GUARD.to_owned(), py_log("e"), PY_WRITE.to_owned()];
        let body = handler("", &tried, &inside, &[]);
        check(&python(bad, &body), false, &body.join("\n"));
    }
}
