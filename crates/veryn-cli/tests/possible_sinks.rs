//! A call that may be a policy sink is never left out in silence: it has an
//! obligation, or it is listed and the run is incomplete. Inert fixtures.
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    time::{SystemTime, UNIX_EPOCH},
};

const SQL: &str = r#"("UPDATE boards SET n = 1 WHERE id = $1", [req.id])"#;
const PY: &str = r#"("UPDATE boards SET n = 1 WHERE id = %s", (key,))"#;

/// A sink without a method, `./files.removeFile` as the handler sees it.
fn plain_policy(file: &str) -> String {
    let (module, name) = match file.ends_with(".py") {
        true => ("lib.files", "remove_file"),
        false => ("../files", "removeFile"),
    };
    format!(
        "schema_version = 0\n\n[[entrypoint]]\nmatch = {{ file = \"{file}\", export = \"run\" }}\nprincipal = \"param:0\"\n\n[[sink]]\ncallee = {{ import = \"{module}\", name = \"{name}\" }}\naction = \"delete\"\nresource = \"arg:0\"\n"
    )
}

fn policy(file: &str) -> String {
    let (module, method) = match file.ends_with(".py") {
        true => ("lib.db", "execute"),
        false => ("../db", "query"),
    };
    format!(
        "schema_version = 0\n\n[[entrypoint]]\nmatch = {{ file = \"{file}\", export = \"run\" }}\nprincipal = \"param:0\"\n\n[[sink]]\ncallee = {{ import = \"{module}\", name = \"db\", method = \"{method}\" }}\nsql_arg = 0\nparams_arg = 1\ndialect = \"postgres\"\n\n[sink.tables.boards]\nkey = \"id\"\naction_for = {{ UPDATE = \"update\" }}\n"
    )
}

/// `body` runs in the entry function after one call that matches the policy. `top`
/// stands between the imports and that function.
fn es(top: &str, body: &str) -> String {
    format!(
        "import {{ db }} from \"../db\";\n{top}\nexport async function run(req) {{\n  await db.query{SQL};\n{body}\n}}\n"
    )
}
fn py(top: &str, body: &str) -> String {
    format!(
        "from lib.db import db\n{top}\ndef run(req, key):\n    db.execute{PY}\n{body}\n    return 1\n"
    )
}

fn project(files: &[(&str, &str)]) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "veryn-possible-{}-{id}-{stamp}",
        std::process::id()
    ));
    for (name, body) in files {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }
    dir
}

fn analyze(file: &str, code: &str, args: &[&str]) -> Output {
    analyze_with(&policy(file), file, code, args)
}

fn analyze_with(policy: &str, file: &str, code: &str, args: &[&str]) -> Output {
    let root = project(&[("policy.toml", policy), (file, code)]);
    let o = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("analyze")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{o:?}\n{code}");
    o
}

fn report(file: &str, code: &str) -> Value {
    report_with(&policy(file), file, code)
}

fn report_with(policy: &str, file: &str, code: &str) -> Value {
    let o = analyze_with(policy, file, code, &["--coverage", "--format=json"]);
    serde_json::from_slice(&o.stdout).unwrap()
}

/// The names of the listed calls. A listed call must make its file, its language and
/// the run incomplete.
#[track_caller]
fn listed(r: &Value) -> Vec<String> {
    let c = &r["coverage"];
    let Some(list) = c.get("possible_sinks") else {
        return Vec::new();
    };
    assert_eq!(c["enumeration_complete"], false, "{r:#}");
    assert_eq!(c["lower_bound"], true, "{r:#}");
    assert_eq!(c["files"][0]["enumeration_complete"], false, "{r:#}");
    assert_eq!(c["languages"][0]["enumeration_complete"], false, "{r:#}");
    list.as_array()
        .unwrap()
        .iter()
        .map(|p| p["callee"].as_str().unwrap().to_owned())
        .collect()
}

fn sites(r: &Value) -> u64 {
    r["coverage"]["sink_sites"].as_u64().unwrap()
}

/// TypeScript: every form of a call on a receiver that is not known to be another thing.
#[test]
fn typescript_lists_each_unresolved_receiver() {
    let client = "  const client = await db.connect();\n";
    let rows = [
        ("connect", "", format!("{client}  await client.query{SQL};")),
        (
            "callback",
            "",
            format!("  await db.transaction(async (tx) => {{ await tx.query{SQL}; }});"),
        ),
        (
            "parameter",
            "async function save(client, req) {\n  await client.query$;\n}",
            "  await save(db, req);".into(),
        ),
        (
            "shadowed",
            "async function save(db, req) {\n  await db.query$;\n}",
            "  await save(db, req);".into(),
        ),
        (
            "destructured",
            "",
            format!("  const {{ query }} = db;\n  await query{SQL};"),
        ),
        (
            "alias",
            "",
            format!("  const other = db;\n  await other.query{SQL};"),
        ),
        (
            "field",
            "",
            format!(
                "  const box = {{ client: await db.connect() }};\n  await box.client.query{SQL};"
            ),
        ),
        (
            "no name",
            "",
            format!("  await (await db.connect()).query{SQL};"),
        ),
        (
            "then",
            "",
            format!("  await db.connect().then((c) => c.query{SQL});"),
        ),
        (
            "optional",
            "",
            format!("{client}  await client?.query{SQL};"),
        ),
        (
            "type argument",
            "",
            format!("{client}  await client.query<number>{SQL};"),
        ),
        (
            "type argument, no await",
            "",
            format!("{client}  return client.query<number>{SQL};"),
        ),
        (
            "type argument, void",
            "",
            format!("{client}  void client.query<number>{SQL};"),
        ),
        (
            "type argument, not",
            "",
            format!("{client}  if (!client.query<number>{SQL}) return;"),
        ),
        (
            "type argument, optional",
            "",
            format!("{client}  await client?.query<number>{SQL};"),
        ),
        (
            "type argument, brackets",
            "",
            format!("{client}  await client[\"query\"]<number>{SQL};"),
        ),
        (
            "type argument, cast",
            "",
            format!("{client}  await (client as any).query<number>{SQL};"),
        ),
        (
            "type argument, then",
            "",
            format!("{client}  await client.query<number>{SQL}.then((r) => r);"),
        ),
        (
            "type argument, name",
            "",
            format!("  const {{ query }} = db;\n  await query<number>{SQL};"),
        ),
        (
            "tagged",
            "",
            format!("{client}  await client.query`UPDATE boards SET n = 1`;"),
        ),
        (
            "nested",
            "",
            format!(
                "{client}  const inner = async () => {{ await client.query{SQL}; }};\n  await inner();"
            ),
        ),
        (
            "no entrypoint",
            "export async function job(client, req) {\n  await client.query$;\n}",
            String::new(),
        ),
        (
            "object literal",
            "",
            format!("  const store = {{ query: db.query }};\n  await store.query{SQL};"),
        ),
        (
            "class",
            "class Store {\n  async query(a, b) { return 1; }\n}",
            format!("  const store = new Store();\n  await store.query{SQL};"),
        ),
        (
            "class field",
            "class Store {\n  query = db.query;\n}",
            format!("  const store = new Store();\n  await store.query{SQL};"),
        ),
        (
            "constructor",
            "class Store {\n  constructor() { return db; }\n}",
            format!("  const store = new Store();\n  await store.query{SQL};"),
        ),
        (
            "shadowed Map",
            "class Map {\n  query = db.query;\n}",
            format!("  const m = new Map();\n  await m.query{SQL};"),
        ),
        (
            "reassigned",
            "",
            format!("  let m = new Map();\n  m = await db.connect();\n  await m.query{SQL};"),
        ),
        (
            "typed parameter",
            "async function save(client: Map<string, string>, req) {\n  await client.query$;\n}",
            String::new(),
        ),
        (
            "patched Map",
            "",
            format!("  const m: any = new Map();\n  m.query = db.query;\n  await m.query{SQL};"),
        ),
        (
            "no method of Map",
            "",
            format!("  const m: any = new Map();\n  await m.query{SQL};"),
        ),
        (
            "assigned Map",
            "",
            format!("  const m = Object.assign(new Map(), db);\n  await m.query{SQL};"),
        ),
        (
            "value of a Map",
            "",
            format!("  const m = new Map();\n  await m.get(\"client\").query{SQL};"),
        ),
        ("new sink", "", format!("  new db.query{SQL};")),
        (
            "new client",
            "",
            format!("{client}  new client.query{SQL};"),
        ),
        (
            "function and var",
            "function query(a: any, b: any) { return 1; }\nvar query: any = db.query;",
            format!("  await query{SQL};"),
        ),
        (
            "assigned function",
            "function query(a: any, b: any) { return 1; }\n(query as any) = db.query;",
            format!("  await query{SQL};"),
        ),
        (
            "shadowed function",
            "function query(a: any, b: any) { return 1; }\nasync function inner(query: any, req: any) {\n  await query$;\n}",
            "  await inner(db.query, req);".into(),
        ),
        (
            "namespace member",
            "namespace S { export const query: any = db.query; }",
            format!("  await S.query{SQL};"),
        ),
        (
            "function property",
            "function S() { return 1; }\nS.query = db.query;",
            format!("  await S.query{SQL};"),
        ),
        (
            "require",
            "const { db: d } = require(\"../db\");",
            format!("  await d.query{SQL};"),
        ),
        (
            "dynamic import",
            "",
            format!("  await (await import(\"../db\")).db.query{SQL};"),
        ),
        (
            "import alias",
            "import * as ns from \"../db\";\nimport q = ns.db;",
            format!("  await q.query{SQL};"),
        ),
        (
            "import require",
            "import d = require(\"../db\");",
            format!("  await d.db.query{SQL};"),
        ),
        (
            "inline require",
            "",
            format!("  await require(\"../db\").db.query{SQL};"),
        ),
        (
            "client kept in an import",
            "import { app } from \"../app\";",
            format!("  app.db = await db.connect();\n  await app.db.query{SQL};"),
        ),
        (
            "patched namespace",
            "namespace S { export function query(a: any, b: any) { return 1; } }\n(S as any).query = db.query;",
            format!("  await S.query{SQL};"),
        ),
        (
            "import hidden by a namespace",
            "import { app } from \"../app\";\nnamespace S { export const app: any = db; }\nnamespace S { app.query$; }",
            String::new(),
        ),
        (
            "wrapper",
            "import { Pool } from \"pg\";\nconst pool = new Pool();",
            format!("  await pool.query{SQL};"),
        ),
    ];
    for (name, top, body) in rows {
        let r = report("src/h/a.ts", &es(&top.replace('$', SQL), &body));
        assert_eq!(listed(&r), ["query"], "{name}: {r:#}");
        assert_eq!(sites(&r), 1, "{name}: {r:#}");
    }
}

/// The sink itself as a tag has no site in the TypeScript lowering.
#[test]
fn typescript_lists_the_sink_as_a_tag() {
    let r = report(
        "src/h/a.ts",
        &es("", "  await db.query`UPDATE boards SET n = 1`;"),
    );
    assert_eq!(listed(&r), ["query"], "{r:#}");
}

/// A target that is known to be another thing is not listed, and the run keeps its flag.
#[test]
fn typescript_known_targets_are_not_listed() {
    let search = "import { search } from \"../search\";";
    for (name, top, body) in [
        (
            "other import",
            search,
            format!("  await search.query{SQL};"),
        ),
        (
            "other import, optional",
            search,
            format!("  await search?.query{SQL};"),
        ),
        (
            "function of the file",
            "async function query(a, b) { return 1; }",
            format!("  await query{SQL};"),
        ),
    ] {
        let r = report("src/h/a.ts", &es(top, &body));
        assert!(listed(&r).is_empty(), "{name}: {r:#}");
        assert_eq!(sites(&r), 1, "{name}: {r:#}");
    }
}

/// The grammar and the deep analysis disagree about the span of these calls. That
/// makes the file incomplete, but a call that is known not to be the sink, or that has
/// its own obligation, is not listed.
#[test]
fn a_known_target_with_a_type_argument_is_not_listed() {
    for (name, top, body, count) in [
        (
            "other import",
            "import { search } from \"../search\";",
            format!("  await search.query<number>{SQL};"),
            1,
        ),
        (
            "function of the file",
            "async function query(a, b) { return 1; }",
            format!("  await query<number>{SQL};"),
            1,
        ),
        (
            "other name",
            "",
            format!("  const client = await db.connect();\n  await client.find<number>{SQL};"),
            1,
        ),
        (
            "the sink itself",
            "",
            format!("  await db.query<number>{SQL};"),
            2,
        ),
    ] {
        let r = report("src/h/a.ts", &es(top, &body));
        assert_eq!(
            r["coverage"]["possible_sinks"],
            Value::Null,
            "{name}: {r:#}"
        );
        assert_eq!(
            r["coverage"]["enumeration_complete"], false,
            "{name}: {r:#}"
        );
        assert_eq!(sites(&r), count, "{name}: {r:#}");
    }
}

/// The clauses for a call on an import, each with a row that no other clause lists.
/// TypeScript, TSX and JavaScript.
#[test]
fn imports_that_may_be_the_sink_are_listed() {
    let app = "import { app } from \"../app\";";
    let rows = [
        // The export of the entry, by a longer path.
        ("own path", "", "db.pool.query", 1),
        ("deeper path", "", "db.a.b.query", 1),
        // Another export of the module of the entry.
        ("export", "import { pool } from \"../db\";", "pool.query", 1),
        (
            "namespace",
            "import * as d from \"../db\";",
            "d.pool.query",
            1,
        ),
        ("default", "import d from \"../db\";", "d.query", 1),
        ("default path", "import d from \"../db\";", "d.db.query", 1),
        // A path on another module that no policy can name.
        ("other path", app, "app.db.query", 1),
        (
            "namespace path",
            "import * as a from \"../app\";",
            "a.x.y.query",
            1,
        ),
        // The export and method of the entry from another module string.
        (
            "extension",
            "import { db as d } from \"../db.js\";",
            "d.query",
            1,
        ),
        (
            "index",
            "import { db as d } from \"../db/index\";",
            "d.query",
            1,
        ),
        (
            "deeper",
            "import { db as d } from \"../../src/db\";",
            "d.query",
            1,
        ),
        (
            "path alias",
            "import { db as d } from \"@/db\";",
            "d.query",
            1,
        ),
        (
            "exported again",
            "import { db as d } from \"../store\";",
            "d.query",
            1,
        ),
        // A policy can name these, and they have another name.
        ("other import", app, "app.query", 0),
        (
            "other namespace",
            "import * as a from \"../app\";",
            "a.x.query",
            0,
        ),
        ("other method", "", "db.pool.close", 0),
        // KNOWN GAP, see docs/limits.md: exported again under another name.
        (
            "renamed",
            "import { database } from \"../store\";",
            "database.query",
            0,
        ),
    ];
    for ext in ["ts", "tsx", "js"] {
        let file = format!("src/h/a.{ext}");
        for (name, top, callee, want) in rows {
            let r = report(&file, &es(top, &format!("  await {callee}{SQL};")));
            assert_eq!(listed(&r).len(), want, "{ext} {name}: {r:#}");
            assert_eq!(sites(&r), 1, "{ext} {name}: {r:#}");
            if want == 0 {
                assert_eq!(
                    r["coverage"]["enumeration_complete"], true,
                    "{ext} {name}: {r:#}"
                );
            }
        }
        // The sink itself is a site and is not listed a second time.
        let r = report(&file, &es("", &format!("  await db.query{SQL};")));
        assert_eq!((listed(&r).len(), sites(&r)), (0, 2), "{ext}: {r:#}");
        // An optional link is listed or is an Unknown obligation, never neither.
        for (top, callee) in [
            ("", "db?.query"),
            ("", "db.pool?.query"),
            (app, "app?.db.query"),
        ] {
            let r = report(&file, &es(top, &format!("  await {callee}{SQL};")));
            assert_eq!(
                listed(&r).len() as u64 + sites(&r),
                2,
                "{ext} {callee}: {r:#}"
            );
        }
    }
}

#[test]
fn python_imports_that_may_be_the_sink_are_listed() {
    for (name, top, callee, want) in [
        ("own path", "", "db.pool", 1),
        ("export", "from lib.db import pool", "pool", 1),
        ("module", "from lib import db as d", "d.db.pool", 1),
        ("other path", "from lib.app import app", "app.db", 1),
        ("exported again", "from lib.store import db as d", "d", 1),
        ("other import", "from lib.app import app", "app", 0),
        ("renamed", "from lib.store import database", "database", 0),
    ] {
        let r = report("src/h/a.py", &py(top, &format!("    {callee}.execute{PY}")));
        assert_eq!(listed(&r).len(), want, "{name}: {r:#}");
        assert_eq!(sites(&r), 1, "{name}: {r:#}");
    }
    // The sink itself, and the sink through its module, which has an Unknown
    // obligation. Neither is listed a second time.
    for (top, callee) in [("", "db"), ("from lib import db as d", "d.db")] {
        let r = report("src/h/a.py", &py(top, &format!("    {callee}.execute{PY}")));
        assert_eq!((listed(&r).len(), sites(&r)), (0, 2), "{callee}: {r:#}");
    }
}

/// The source lines of the listed calls of one file, in order.
fn lines(r: &Value, file: &str) -> Vec<u64> {
    r["coverage"]["possible_sinks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["at"].as_str().unwrap().strip_prefix(&format!("{file}:")))
        .map(|at| at.split(':').next().unwrap().parse().unwrap())
        .collect()
}

/// An entry without a method: the exported name, or the name in the source for an
/// import of the module of the entry. An imported explicit sink has findings only on
/// TypeScript, so the other languages list the direct call in line 4 as well.
#[test]
fn a_function_entry_is_found_by_its_exported_name() {
    for ext in ["ts", "tsx", "js", "jsx"] {
        let file = format!("src/h/a.{ext}");
        let direct: &[u64] = if ext == "ts" { &[] } else { &[4] };
        for (name, top, callee, want) in [
            (
                "extension",
                "import { removeFile as rm } from \"../files.js\";",
                "rm",
                true,
            ),
            (
                "namespace",
                "import * as f from \"@/files\";",
                "f.removeFile",
                true,
            ),
            (
                "default object",
                "import f from \"../files\";",
                "f.removeFile",
                true,
            ),
            (
                "default",
                "import removeFile from \"../files\";",
                "removeFile",
                true,
            ),
            (
                "other name",
                "import { dropFile } from \"../files.js\";",
                "dropFile",
                false,
            ),
        ] {
            let first = if name == "default" {
                "sure"
            } else {
                "removeFile"
            };
            let code = format!(
                "import {{ removeFile as sure, removeFile{} }} from \"../files\";\n{top}\nexport async function run(req) {{\n  await {first}(req.a);\n  await {callee}(req.b);\n}}\n",
                if name == "default" { " as also" } else { "" }
            );
            let r = report_with(&plain_policy(&file), &file, &code);
            let mut lines_wanted = direct.to_vec();
            lines_wanted.extend(want.then_some(5));
            assert_eq!(lines(&r, &file), lines_wanted, "{ext} {name}: {r:#}");
            assert_eq!(sites(&r), u64::from(ext == "ts"), "{ext} {name}: {r:#}");
        }
    }
    let file = "src/h/a.py";
    for (name, top, callee, want) in [
        (
            "exported again",
            "from lib.store import remove_file as rm",
            "rm",
            true,
        ),
        ("module", "from lib import store", "store.remove_file", true),
        (
            "other name",
            "from lib.store import drop_file",
            "drop_file",
            false,
        ),
    ] {
        let code = format!(
            "from lib.files import remove_file\n{top}\ndef run(req, a, b):\n    remove_file(a)\n    {callee}(b)\n    return 1\n"
        );
        let r = report_with(&plain_policy(file), file, &code);
        let want: &[u64] = if want { &[4, 5] } else { &[4] };
        assert_eq!(lines(&r, file), want, "{name}: {r:#}");
        assert_eq!(sites(&r), 0, "{name}: {r:#}");
    }
}

/// An import of the module of the entry whose name in the file is the last name of the
/// entry, whatever it is called there.
#[test]
fn a_local_import_name_can_be_the_sink() {
    for ext in ["ts", "tsx", "js"] {
        let file = format!("src/h/a.{ext}");
        for (top, want) in [
            ("import query from \"../db\";", 1),
            ("import { q as query } from \"../db\";", 1),
            ("import { q as query } from \"../search\";", 0),
            // KNOWN GAP, see docs/limits.md.
            ("import query from \"../db.js\";", 0),
        ] {
            let r = report(&file, &es(top, &format!("  await query{SQL};")));
            assert_eq!(listed(&r).len(), want, "{ext} {top}: {r:#}");
            assert_eq!(sites(&r), 1, "{ext} {top}: {r:#}");
        }
    }
    for (module, want) in [("lib.db", 1), ("lib.search", 0)] {
        let top = format!("from {module} import run_sql as execute");
        let r = report("src/h/a.py", &py(&top, &format!("    execute{PY}")));
        assert_eq!((listed(&r).len(), sites(&r)), (want, 1), "{top}: {r:#}");
    }
}

/// One TypeScript file matches the entry, so the entry is not unmatched. The calls of a
/// second file in another language have no obligation and must be listed.
#[test]
fn an_explicit_sink_in_a_mixed_project_is_never_silent() {
    let first = "src/h/a.ts";
    let policy = plain_policy(first).replace(
        "name = \"removeFile\"",
        "name = \"files\", method = \"remove\"",
    );
    let matched = "import { files } from \"../files\";\nexport async function run(req) {\n  await files.remove(req.a);\n}\n";
    let es = |top: &str, body: &str| {
        format!(
            "import {{ files }} from \"../files\";\nimport {{ app }} from \"../app\";\n{top}\nexport async function other(req) {{\n  {body}\n}}\n"
        )
    };
    let mut rows = Vec::new();
    for ext in ["tsx", "js", "jsx"] {
        for (top, body, want) in [
            ("const c = files.open();", "c.remove(req.b);", true),
            ("", "req.c.remove(req.b);", true),
            ("", "files.remove(req.b);", true),
            ("", "files.pool.remove(req.b);", true),
            ("", "new files.remove(req.b);", true),
            ("", "files.remove`b`;", true),
            ("app.remove = files.remove;", "app.remove(req.b);", true),
            ("", "app.remove(req.b);", false),
            ("function remove(a) { return 1; }", "remove(req.b);", false),
        ] {
            rows.push((format!("src/h/b.{ext}"), es(top, body), want));
        }
    }
    for (top, body, want) in [
        ("c = files.open()", "c.remove(b)", true),
        ("", "req.remove(b)", true),
        ("", "files.remove(b)", true),
        ("", "files.pool.remove(b)", true),
        ("def remove(a): return 1", "remove(b)", false),
    ] {
        let code = format!(
            "from src.files import files\nimport os\n{top}\ndef other(req, b):\n    {body}\n"
        );
        rows.push(("src/h/b.py".into(), code, want));
    }
    for (file, code, want) in rows {
        let root = project(&[("policy.toml", &policy), (first, matched), (&file, &code)]);
        let o = Command::new(env!("CARGO_BIN_EXE_veryn"))
            .arg("analyze")
            .arg(root)
            .args(["--coverage", "--format=json"])
            .output()
            .unwrap();
        let r: Value = serde_json::from_slice(&o.stdout).unwrap();
        let c = &r["coverage"];
        let lines_wanted: &[u64] = if want { &[5] } else { &[] };
        assert_eq!(lines(&r, &file), lines_wanted, "{code}\n{r:#}");
        assert!(lines(&r, first).is_empty(), "{code}\n{r:#}");
        assert_eq!(c["enumeration_complete"], !want, "{code}\n{r:#}");
        for row in c["files"].as_array().unwrap() {
            let open = want && row["path"] == file.as_str();
            assert_eq!(row["enumeration_complete"], !open, "{code}\n{r:#}");
        }
    }
}

/// One imported entry, the same call in TypeScript, TSX, JavaScript and Python. Only
/// TypeScript is checked against that form of the entry, so the other calls are listed.
/// With the language form of the entry they are findings, and nothing is listed.
/// Known limit: if an `[[implies]]` table needs a guard that has no language form, the
/// other files are not analyzed. They are not complete, but the call is not named.
#[test]
fn one_entry_for_a_mixed_project_lists_the_languages_it_does_not_check() {
    let others = [
        ("src/b.js", "javascript", 4),
        ("src/c.py", "python", 4),
        ("src/d.tsx", "tsx", 4),
    ];
    let mut imported = String::from("schema_version = 0\n");
    for (file, export) in [
        ("src/a.ts", "export"),
        ("src/b.js", "export"),
        ("src/c.py", "symbol"),
        ("src/d.tsx", "export"),
    ] {
        imported.push_str(&format!(
            "[[entrypoint]]\nmatch = {{ file = \"{file}\", {export} = \"pay\" }}\nprincipal = \"param:0\"\n"
        ));
    }
    imported.push_str(
        r#"[[guard]]
callee = { import = "acl", name = "may" }
kind = "throws"
establishes = { pred = "May", args = ["arg:0", "arg:1"] }
[[implies]]
from = "May(p,r)"
to = "Allowed(p,'edit',r)"
[[sink]]
callee = { import = "store", name = "save" }
action = "edit"
resource = "arg:0"
[[loader]]
callee = { import = "store", name = "find" }
returns_row = { table = "items", key_arg = 0 }
"#,
    );
    let no_guards = imported.clone();
    for (_, lang, _) in others {
        imported.push_str(&format!(
            "[[guard]]\ncallee = {{ lang = \"{lang}\", module = \"acl\", name = \"may\" }}\nkind = \"throws\"\nestablishes = {{ pred = \"May\", args = [\"arg:0\", \"arg:1\"] }}\n"
        ));
    }
    let mut by_language = imported.clone();
    for (_, lang, _) in others {
        by_language.push_str(&format!(
            "[[sink]]\ncallee = {{ lang = \"{lang}\", module = \"store\", name = \"save\" }}\naction = \"edit\"\nresource = \"arg:0\"\n"
        ));
    }
    let open = "import { may } from \"acl\";\nimport { save } from \"store\";\nexport async function pay(user, row) {\n  await save(row);\n}\n";
    // The control loads its row, because a row from the caller gives no proof.
    let checked = "import { may } from \"acl\";\nimport { find, save } from \"store\";\nexport async function pay(user, id) {\n  const row = await find(id);\n  may(user, row);\n  await save(row);\n}\n";
    let python = "from acl import may\nfrom store import save\nasync def pay(user, row):\n    await save(row)\n";
    for (policy, open_files, listed) in [
        (&imported, true, true),
        (&by_language, false, false),
        (&no_guards, true, false),
    ] {
        let root = project(&[
            ("policy.toml", policy),
            ("src/a.ts", checked),
            ("src/b.js", open),
            ("src/c.py", python),
            ("src/d.tsx", open),
        ]);
        let o = Command::new(env!("CARGO_BIN_EXE_veryn"))
            .arg("analyze")
            .arg(root)
            .args(["--coverage", "--format=json"])
            .output()
            .unwrap();
        let r: Value = serde_json::from_slice(&o.stdout).unwrap();
        let checked = r["analysis"]["obligations"].as_array().unwrap();
        assert_eq!(checked.len(), 1, "{r:#}");
        assert_eq!(
            checked[0]["state"],
            json!({"Resolved": "EstablishedUnderModel"}),
            "{r:#}"
        );
        assert!(lines(&r, "src/a.ts").is_empty(), "{r:#}");
        assert_eq!(r["coverage"]["enumeration_complete"], !open_files, "{r:#}");
        for (file, _, line) in others {
            let shared = &r["shared"][file];
            if open_files && !listed {
                assert_eq!(shared["failure"], "Compile", "{file}\n{r:#}");
                assert!(lines(&r, file).is_empty(), "{file}\n{r:#}");
                continue;
            }
            let found = shared["report"]["obligations"].as_array().unwrap();
            if listed {
                assert_eq!(lines(&r, file), [line], "{file}\n{r:#}");
                assert!(found.is_empty(), "{file}\n{r:#}");
            } else {
                assert!(lines(&r, file).is_empty(), "{file}\n{r:#}");
                assert_eq!(found.len(), 1, "{file}\n{r:#}");
                assert_eq!(
                    found[0]["state"],
                    json!({"Resolved": "StaticCandidate"}),
                    "{file}\n{r:#}"
                );
            }
        }
        for row in r["coverage"]["files"].as_array().unwrap() {
            let open = open_files && row["path"] != "src/a.ts";
            assert_eq!(row["enumeration_complete"], !open, "{r:#}");
        }
    }
}

/// A language entry with a module: the same clauses, in files of its language only.
#[test]
fn a_language_entry_with_a_module_lists_its_aliases() {
    let entry = |lang: &str, file: &str, module: &str| {
        plain_policy(file).replace(
            &format!("import = \"{module}\""),
            &format!("lang = \"{lang}\", module = \"{module}\""),
        )
    };
    for (lang, ext, want) in [
        ("javascript", "js", true),
        ("tsx", "tsx", true),
        ("tsx", "js", false),
    ] {
        let file = format!("src/h/a.{ext}");
        let code = "import { removeFile } from \"../files\";\nimport { removeFile as r2 } from \"../files.js\";\nexport async function run(req) {\n  await removeFile(req.a);\n  await r2(req.b);\n}\n";
        let r = report_with(&entry(lang, &file, "../files"), &file, code);
        let lines_wanted: &[u64] = if want { &[5] } else { &[] };
        assert_eq!(lines(&r, &file), lines_wanted, "{lang} {ext}: {r:#}");
    }
    let code = "from lib.files import remove_file\nfrom lib.store import remove_file as r2\ndef run(req, a, b):\n    remove_file(a)\n    r2(b)\n";
    let r = report_with(
        &entry("python", "src/h/a.py", "lib.files"),
        "src/h/a.py",
        code,
    );
    assert_eq!(lines(&r, "src/h/a.py"), [5], "{r:#}");
    // The entry observes this call by its name, so it is an Unknown sink already and is
    // not listed a second time.
    let code = "import { removeFile } from \"../files.js\";\nexport async function run(req) {\n  await removeFile(req.b);\n}\n";
    let file = "src/h/a.js";
    let r = report_with(&entry("javascript", file, "../files"), file, code);
    let observed = r["shared"][file]["unmatched"].as_array().unwrap();
    assert_eq!((observed.len(), listed(&r).len()), (1, 0), "{r:#}");
}

/// `app.query` is a name of another module, but the file puts another method there.
/// TypeScript lists the call. The other languages have an Unknown obligation for it.
#[test]
fn a_written_member_of_an_import_is_never_silent() {
    let app = "import { app } from \"../app\";\n";
    for ext in ["ts", "tsx", "js"] {
        for write in [
            "app.query = db.query;",
            "app[\"query\"] = db.query;",
            "[app.query] = [db.query];",
            "function setup() { app.query = db.query; }",
        ] {
            let code = es(
                &format!("{app}{write}"),
                &format!("  await app.query{SQL};"),
            );
            let r = report(&format!("src/h/a.{ext}"), &code);
            let want = if ext == "ts" { (1, 1) } else { (0, 2) };
            assert_eq!((listed(&r).len(), sites(&r)), want, "{ext} {write}: {r:#}");
        }
    }
    for write in [
        "app.execute = db.execute",
        "setattr(app, \"execute\", db.execute)",
    ] {
        let code = py(
            &format!("from lib.app import app\n{write}"),
            &format!("    app.execute{PY}"),
        );
        let r = report("src/h/a.py", &code);
        assert_eq!((listed(&r).len(), sites(&r)), (0, 2), "{write}: {r:#}");
    }
}

/// An entry with a method that `Map` has: the container is no sink, the client is.
#[test]
fn a_method_of_a_builtin_container_is_not_listed() {
    let file = "src/h/a.ts";
    let policy = plain_policy(file).replace(
        "name = \"removeFile\"",
        "name = \"files\", method = \"delete\"",
    );
    let code = |body: &str| {
        format!(
            "import {{ files }} from \"../files\";\nexport async function run(req) {{\n  await files.delete(req.a);\n{body}\n}}\n"
        )
    };
    for (body, want) in [
        ("  const m = new Map();\n  m.delete(req.b);", 0),
        (
            "  const s = new URLSearchParams(req.q);\n  s.delete(\"b\");",
            0,
        ),
        (
            "  let m: any = new Map();\n  m = files;\n  m.delete(req.b);",
            1,
        ),
        (
            "  const m: any = new Map();\n  m.delete = files.delete;\n  m.delete(req.b);",
            1,
        ),
        ("  const m: any = files.open();\n  m.delete(req.b);", 1),
    ] {
        let r = report_with(&policy, file, &code(body));
        assert_eq!(listed(&r).len(), want, "{body}: {r:#}");
        assert_eq!(sites(&r), 1, "{body}: {r:#}");
    }
}

/// A misspelled entry: an unresolved call in another file has its last name and counts as
/// its match, so the entry is not listed as unmatched. The real call must be, by its
/// exported name (wrong import) or by its module (wrong name).
#[test]
fn a_misspelled_entry_lists_the_real_call() {
    let unrelated = [
        (
            "js",
            format!("export async function other(x, req) {{\n  await x.query{SQL};\n}}\n"),
        ),
        (
            "tsx",
            format!(
                "export async function other(x: any, req: any) {{\n  await x.query{SQL};\n}}\n"
            ),
        ),
        ("py", format!("def other(x, key):\n    x.query{PY}\n")),
    ];
    let code = format!(
        "import {{ db }} from \"../db\";\nexport async function run(req) {{\n  await db.query{SQL};\n}}\n"
    );
    for real in ["ts", "js"] {
        let file = format!("src/h/a.{real}");
        for (from, to) in [
            ("\"../db\"", "\"../dbb\""),
            ("name = \"db\"", "name = \"dbb\""),
        ] {
            let misspelled = policy(&file).replace(from, to);
            for (ext, text) in &unrelated {
                let other = format!("src/h/b.{ext}");
                let root = project(&[("policy.toml", &misspelled), (&file, &code), (&other, text)]);
                let o = Command::new(env!("CARGO_BIN_EXE_veryn"))
                    .arg("analyze")
                    .arg(root)
                    .args(["--coverage", "--format=json"])
                    .output()
                    .unwrap();
                let r: Value = serde_json::from_slice(&o.stdout).unwrap();
                let c = &r["coverage"];
                let at = c["possible_sinks"][0]["at"].as_str().unwrap_or("none");
                assert_eq!(at, format!("{file}:3:12"), "{to} {ext}: {r:#}");
                assert_eq!(c["enumeration_complete"], false, "{to} {ext}: {r:#}");
            }
        }
    }
}

/// A callee that the policy declares in another role is not listed.
#[test]
fn a_declared_non_guard_is_not_listed() {
    let file = "src/h/a.ts";
    let code = es(
        "import { pool } from \"../db\";",
        &format!("  await pool.query{SQL};"),
    );
    let declared = format!(
        "{}\n[[non_guard]]\ncallee = {{ import = \"../db\", name = \"pool\", method = \"query\" }}\n",
        policy(file)
    );
    let root = project(&[("policy.toml", &declared), (file, &code)]);
    let o = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("analyze")
        .arg(root)
        .args(["--coverage", "--format=json"])
        .output()
        .unwrap();
    let r: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(listed(&r).is_empty(), "{r:#}");
    assert_eq!(listed(&report(file, &code)), ["query"]);
}

/// The other deep languages report an unresolved receiver as an Unknown obligation. It is
/// a sink site and is not listed a second time.
#[test]
fn other_languages_keep_the_unknown_obligation() {
    let body = format!("  const client = await db.connect();\n  await client.query{SQL};");
    for (file, code) in [
        ("src/h/a.tsx", es("", &body)),
        ("src/h/a.js", es("", &body)),
        (
            "src/h/a.py",
            py(
                "",
                &format!("    client = db.connect()\n    client.execute{PY}"),
            ),
        ),
    ] {
        let r = report(file, &code);
        assert!(listed(&r).is_empty(), "{file}: {r:#}");
        assert_eq!(sites(&r), 2, "{file}: {r:#}");
        let all = r["shared"][file]["report"]["obligations"]
            .as_array()
            .unwrap();
        assert!(
            all.iter()
                .any(|o| o["state"] == json!({ "Unknown": ["OpaqueCall"] })),
            "{file}: {r:#}"
        );
    }
}

/// A project whose `src/h/a` calls the sink by its own name, so that the entry matches
/// and the run is complete without the other files. TypeScript has no `lang` entry.
fn report_beside(ext: &str, files: &[(&str, &str)]) -> Value {
    report_next_to(ext, false, files)
}

/// With `object` the sink is `db.query` and not a function.
#[track_caller]
fn report_next_to(ext: &str, object: bool, files: &[(&str, &str)]) -> Value {
    let (module, call) = match ext {
        "py" if object => (
            "src.db",
            "from src.db import db\ndef run(req):\n    db.query(req.a)\n",
        ),
        _ if object => (
            "../db",
            "import { db } from \"../db\";\nexport async function run(req) {\n  await db.query(req.a);\n}\n",
        ),
        "py" => (
            "src.files",
            "from src.files import removeFile\ndef run(req):\n    removeFile(req.a)\n",
        ),
        _ => (
            "../files",
            "import { removeFile } from \"../files\";\nexport async function run(req) {\n  await removeFile(req.a);\n}\n",
        ),
    };
    let name = match object {
        true => "name = \"db\", method = \"query\"",
        false => "name = \"removeFile\"",
    };
    let who = match ext {
        // Only an entry with `import` can name a method.
        _ if object => format!("import = \"{module}\""),
        "ts" => format!("import = \"{module}\""),
        "py" => format!("lang = \"python\", module = \"{module}\""),
        "js" => format!("lang = \"javascript\", module = \"{module}\""),
        _ => format!("lang = \"{ext}\", module = \"{module}\""),
    };
    let policy = format!(
        "schema_version = 0\n\n[[entrypoint]]\nmatch = {{ file = \"src/h/a.{ext}\", export = \"run\" }}\nprincipal = \"param:0\"\n\n[[sink]]\ncallee = {{ {who}, {name} }}\naction = \"delete\"\nresource = \"arg:0\"\n"
    );
    let first = format!("src/h/a.{ext}");
    let mut all = vec![("policy.toml", policy.as_str()), (first.as_str(), call)];
    all.extend(files);
    let o = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("analyze")
        .arg(project(&all))
        .args(["--coverage", "--format=json"])
        .output()
        .unwrap();
    assert!(o.status.success(), "{o:?}\n{files:?}");
    serde_json::from_slice(&o.stdout).unwrap()
}

/// `path:line name` of each listed call. The run is complete exactly if there is none.
#[track_caller]
fn places(r: &Value) -> Vec<String> {
    let list = listing(r);
    assert_eq!(
        r["coverage"]["enumeration_complete"],
        list.is_empty(),
        "{r:#}"
    );
    list
}

#[track_caller]
fn listing(r: &Value) -> Vec<String> {
    r["coverage"]["possible_sinks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            assert_eq!(p["entries"].as_array().unwrap().len(), 1, "{r:#}");
            let at = p["at"].as_str().unwrap().rsplit_once(':').unwrap().0;
            format!("{at} {}", p["callee"].as_str().unwrap())
        })
        .collect()
}

/// The listed calls outside `src/h/a`. On TSX and JavaScript the sink `db.query` has no
/// finding, so its call in `src/h/a` is always listed. The row of `file` is complete
/// exactly if nothing in it is listed.
#[track_caller]
fn places_beside(r: &Value, file: &str) -> Vec<String> {
    let mut list = places(r);
    list.retain(|p| !p.starts_with("src/h/a."));
    let rows = r["coverage"]["files"].as_array().unwrap();
    let row = rows.iter().find(|f| f["path"] == file).unwrap();
    let own = list.iter().any(|p| p.starts_with(&format!("{file}:")));
    assert_eq!(row["enumeration_complete"], json!(!own), "{r:#}");
    list
}

/// A method is a body that no engine lowers, so the call has no known target there.
/// Every form is compared by the exported name, and the same form of another export or
/// of another name elsewhere stays quiet.
#[test]
fn a_renamed_import_is_compared_by_its_exported_name() {
    let method = |top: &str, call: &str| {
        format!("{top}\nexport class K {{\n  async m(req) {{\n    await {call};\n  }}\n}}\n")
    };
    let function = |top: &str, call: &str| {
        format!("{top}\n\nexport async function m(req) {{\n  await {call};\n}}\n")
    };
    for ext in ["ts", "tsx", "js"] {
        let file = format!("src/h/b.{ext}");
        // On TypeScript a class method makes the file partial by itself, so only a
        // function shows there that the run is complete.
        let check = |top: &str, call: &str, want: bool| {
            let want = match want {
                true => vec![format!("{file}:4 rm")],
                false => vec![],
            };
            let r = report_beside(ext, &[(&file, &method(top, call))]);
            let seen = if ext == "ts" { listing(&r) } else { places(&r) };
            assert_eq!(seen, want, "{ext}: {top} {call}\n{r:#}");
            if ext == "ts" {
                let r = report_beside(ext, &[(&file, &function(top, call))]);
                assert_eq!(places(&r), want, "{ext}: {top} {call}\n{r:#}");
            }
        };
        for form in [
            "import { NAME as rm } from \"MODULE\";",
            "const { NAME: rm } = require(\"MODULE\");",
            "const { NAME: rm = null } = require(\"MODULE\");",
            "const rm = require(\"MODULE\").NAME;",
            "const { NAME: rm } = await import(\"MODULE\");",
            "const rm = (await import(\"MODULE\")).NAME;",
        ] {
            for (name, module, want) in [
                ("removeFile", "../files", true),
                ("removeFile", "./c", true),
                ("readFile", "../files", false),
                ("keep", "../other", false),
            ] {
                let top = form.replace("NAME", name).replace("MODULE", module);
                // The TypeScript engine knows the import itself and has an obligation.
                let known = ext == "ts" && top.starts_with("import") && module == "../files";
                check(&top, "rm(req.a)", want && !known);
            }
        }
        let top = "const { removeFile: rm } = require(\"../files\");";
        if ext == "js" {
            // Here `await (rm)(..)` is a call without a name, which is a gap of its own.
            let r = report_beside(ext, &[(&file, &method(top, "(rm)(req.a)"))]);
            assert_eq!(listing(&r), Vec::<String>::new(), "{r:#}");
            let rows = r["coverage"]["files"].as_array().unwrap();
            let row = rows.iter().find(|f| f["path"] == file).unwrap();
            assert_eq!(row["causes"], json!(["DynamicCall"]), "{r:#}");
            assert_eq!(row["enumeration_complete"], json!(false), "{r:#}");
        } else {
            check(top, "(rm)(req.a)", true);
        }
        // A call on a value is not a call of the import, and an import that is not
        // called is no call.
        let top = "import { removeFile as rm } from \"../files\"; const keep = (x) => x;";
        for call in ["req.rm(req.a)", "keep(req.a)"] {
            check(top, call, false);
        }
    }
    for (name, module, want) in [
        ("removeFile", "src.files", true),
        ("removeFile", "src.h.c", true),
        ("read_file", "src.files", false),
        ("keep", "src.other", false),
    ] {
        let code = format!(
            "from {module} import {name} as rm\nclass K:\n    def m(self, req):\n        rm(req.a)\n"
        );
        let r = report_beside("py", &[("src/h/b.py", &code)]);
        let want: &[&str] = if want { &["src/h/b.py:4 rm"] } else { &[] };
        assert_eq!(places(&r), want, "{module} {name}: {r:#}");
    }
}

/// The caller sees only the new name, so the file that gives it is listed.
#[test]
fn an_export_under_a_new_name_is_listed_where_it_stands() {
    for ext in ["ts", "tsx", "js"] {
        let file = format!("src/h/c.{ext}");
        let caller = format!("src/h/b.{ext}");
        for (form, line, new) in [
            ("export { NAME as erase } from \"../files\";\n", 1, "erase"),
            (
                "export { NAME as default } from \"../files\";\n",
                1,
                "default",
            ),
            (
                "import { NAME } from \"../files\";\nexport { NAME as erase };\n",
                2,
                "erase",
            ),
            (
                "import { NAME as x } from \"../files\";\nexport { x as erase };\n",
                2,
                "erase",
            ),
            (
                "import { NAME } from \"../files\";\nexport default NAME;\n",
                2,
                "default",
            ),
        ] {
            let import = match new {
                "default" => "import erase from \"./c\";",
                _ => "import { erase } from \"./c\";",
            };
            let code =
                format!("{import}\nexport async function g(req) {{\n  await erase(req.a);\n}}\n");
            for (name, want) in [("removeFile", true), ("readFile", false)] {
                let c = form.replace("NAME", name);
                let r = report_beside(ext, &[(&file, &c), (&caller, &code)]);
                let want = match want {
                    true => vec![format!("{file}:{line} {new}")],
                    false => vec![],
                };
                assert_eq!(places(&r), want, "{ext}: {c}\n{r:#}");
            }
        }
    }
    let caller = "from src.h.c import erase\ndef g(req):\n    erase(req.a)\n";
    for (name, want) in [("removeFile", true), ("read_file", false)] {
        let c = format!("X = 1\nfrom src.files import {name} as erase\n");
        let r = report_beside("py", &[("src/h/c.py", &c), ("src/h/b.py", caller)]);
        let want: &[&str] = if want { &["src/h/c.py:2 erase"] } else { &[] };
        assert_eq!(places(&r), want, "{name}: {r:#}");
    }
    // A method with the same name is not a call of the import.
    let c = "from src.files import removeFile as erase\ndef g(board):\n    board.erase(1)\n";
    for files in [
        &[("src/h/c.py", c)][..],
        &[("src/h/c.py", c), ("src/h/b.py", caller)],
    ] {
        let r = report_beside("py", files);
        assert_eq!(places(&r), ["src/h/c.py:1 erase"], "{r:#}");
    }
    // A Python file that calls the import is judged by the call, which has a finding.
    let c = "from src.files import removeFile as erase\ndef g(req):\n    erase(req.a)\n";
    let r = report_beside("py", &[("src/h/c.py", c)]);
    assert_eq!(places(&r), Vec::<String>::new(), "{r:#}");
    let r = report_beside("py", &[("src/h/c.py", c), ("src/h/b.py", caller)]);
    assert_eq!(places(&r), ["src/h/c.py:1 erase"], "{r:#}");
}

/// If the entry names a method, the file that gives its object a new name is listed.
#[test]
fn an_object_under_a_new_name_is_listed_where_it_stands() {
    for ext in ["ts", "tsx", "js"] {
        let file = format!("src/h/c.{ext}");
        for (form, place) in [
            (
                "export { NAME as database } from \"MODULE\";\n",
                "1 database",
            ),
            (
                "import { NAME } from \"MODULE\";\nexport { NAME as database };\n",
                "2 database",
            ),
            (
                "import { NAME as x } from \"MODULE\";\nexport { x as database };\n",
                "2 database",
            ),
            (
                "import { NAME } from \"MODULE\";\nexport default NAME;\n",
                "2 default",
            ),
        ] {
            for (name, module, want) in [
                ("db", "../db", true),
                ("db", "./d", true),
                ("pool", "../db", false),
                ("keep", "../other", false),
            ] {
                let c = form.replace("NAME", name).replace("MODULE", module);
                let r = report_next_to(ext, true, &[(&file, &c)]);
                let want = match want {
                    true => vec![format!("{file}:{place}")],
                    false => vec![],
                };
                assert_eq!(places_beside(&r, &file), want, "{ext}: {c}\n{r:#}");
            }
        }
    }
    for (name, want) in [("db", true), ("pool", false)] {
        let c = format!("from src.db import {name} as database\n");
        let r = report_next_to("py", true, &[("src/h/c.py", &c)]);
        let want: &[&str] = if want {
            &["src/h/c.py:1 database"]
        } else {
            &[]
        };
        assert_eq!(places_beside(&r, "src/h/c.py"), want, "{name}: {r:#}");
    }
    // A call through the object is judged where it stands, until another file imports it.
    let caller = "from src.h.c import database\ndef g(req):\n    database.query(req.a)\n";
    for call in ["database.query(req.a)", "(database).pool.close()"] {
        let c = format!("from src.db import db as database\ndef f(req):\n    {call}\n");
        let place = "src/h/c.py:1 database".to_owned();
        let r = report_next_to("py", true, &[("src/h/c.py", &c)]);
        assert!(!places(&r).contains(&place), "{call}: {r:#}");
        let r = report_next_to("py", true, &[("src/h/c.py", &c), ("src/h/b.py", caller)]);
        assert!(places(&r).contains(&place), "{call}: {r:#}");
    }
    // Another name that starts alike is no call through the object.
    let c = "from src.db import db as database\ndef f(databases):\n    databases.close()\n";
    let r = report_next_to("py", true, &[("src/h/c.py", c)]);
    assert_eq!(
        places_beside(&r, "src/h/c.py"),
        ["src/h/c.py:1 database"],
        "{r:#}"
    );
}

/// A Python file that calls the new name itself is listed only if another file may take
/// the name from it.
#[test]
fn a_python_import_that_another_file_takes_is_listed() {
    let c = "from src.files import removeFile as erase\ndef g(req):\n    erase(req.a)\n";
    for (file, other, top, want) in [
        (
            "src/h/c.py",
            "src/h/b.py",
            "from src.h.c import erase",
            true,
        ),
        (
            "src/h/c.py",
            "src/h/b.py",
            "from .c import x, erase as e",
            true,
        ),
        ("src/h/c.py", "src/h/b.py", "from .c import *", true),
        // It writes the name, but it takes another one.
        (
            "src/h/c.py",
            "src/h/b.py",
            "from .c import other\nerase = 1",
            false,
        ),
        ("src/h/c.py", "src/h/b.py", "from .c import other", false),
        ("src/h/c.py", "src/h/b.py", "from .d import erase", false),
        ("src/h/c.py", "src/h/b.py", "from .d import *", false),
        ("src/h/c.py", "src/h/b.py", "erase = 2 * 3", false),
        (
            "src/h/__init__.py",
            "src/b.py",
            "from src.h import erase",
            true,
        ),
        (
            "src/h/__init__.py",
            "src/h/b.py",
            "from . import erase",
            true,
        ),
        (
            "src/h/__init__.py",
            "src/h/k/b.py",
            "from .. import erase",
            true,
        ),
        (
            "src/h/__init__.py",
            "src/h/k/b.py",
            "from . import erase",
            false,
        ),
        (
            "src/h/__init__.py",
            "src/h/k/__init__.py",
            "from .. import *",
            true,
        ),
        ("__init__.py", "b.py", "from . import erase", true),
    ] {
        let r = report_beside("py", &[(file, c), (other, &format!("{top}\n"))]);
        let want = match want {
            true => vec![format!("{file}:1 erase")],
            false => vec![],
        };
        assert_eq!(places(&r), want, "{file}, {other}: {top}\n{r:#}");
        let rows = r["coverage"]["files"].as_array().unwrap();
        let row = rows.iter().find(|f| f["path"] == file).unwrap();
        assert_eq!(
            row["enumeration_complete"],
            json!(want.is_empty()),
            "{top}\n{r:#}"
        );
    }
    // The file itself is not another file.
    let own = format!("from c import erase as other\n{c}");
    let r = report_beside("py", &[("src/h/c.py", &own)]);
    assert_eq!(places(&r), Vec::<String>::new(), "{r:#}");
    // The module as a value. Which attribute of it is read is not followed.
    let use_of = |top: &str, code: &str| format!("{top}\ndef k(req):\n    {code}\n");
    for (file, top, code, want) in [
        ("src/h/c.py", "from src.h import c", "c.erase(req.a)", true),
        (
            "src/h/c.py",
            "from src.h import c as m",
            "m.erase(req.a)",
            true,
        ),
        ("src/h/c.py", "from . import c", "c.erase(req.a)", true),
        ("src/h/c.py", "import src.h.c", "src.h.c.erase(req.a)", true),
        ("src/h/c.py", "import src.h.c as m", "m.erase(req.a)", true),
        (
            "src/h/__init__.py",
            "from src import h",
            "h.erase(req.a)",
            true,
        ),
        ("src/h/c.py", "from src.h import c", "c.other(req.a)", false),
        ("src/h/c.py", "from src.h import c", "c.other(2 * 3)", false),
        ("src/h/c.py", "import src.h.c as m", "m.other(req.a)", false),
        ("src/h/c.py", "from src.h import d", "d.erase(req.a)", false),
        (
            "src/h/c.py",
            "import src.h.d",
            "src.h.d.erase(req.a)",
            false,
        ),
        ("src/h/c.py", "import src.c.d as c", "c.erase(req.a)", false),
    ] {
        let r = report_beside("py", &[(file, c), ("src/k/b.py", &use_of(top, code))]);
        let want = match want {
            true => vec![format!("{file}:1 erase")],
            false => vec![],
        };
        assert_eq!(places(&r), want, "{file}: {top}, {code}\n{r:#}");
    }
    // Both are asked for each import: this file writes the name of one and imports the
    // module of the other.
    let d = c.replace("erase", "wipe");
    let b = use_of("from src.h import c", "c.wipe(req.a)");
    let r = report_beside(
        "py",
        &[("src/h/c.py", c), ("src/h/d.py", &d), ("src/k/b.py", &b)],
    );
    assert_eq!(places(&r), Vec::<String>::new(), "{r:#}");
}

/// KNOWN GAP, see docs/limits.md: a method that is taken as a value is not seen, and the
/// run still calls itself complete. These rows pin the answer of today.
#[test]
fn a_method_taken_as_a_value_is_silent_today() {
    let client = "  const client = await db.connect();\n";
    for ext in ["ts", "tsx", "js"] {
        for body in [
            format!("{client}  const go = client.query;\n  await go{SQL};"),
            format!("{client}  const go = client.query.bind(client);\n  await go{SQL};"),
            format!(
                "{client}  await client.query.call(client, {}",
                SQL[1..].to_owned() + ";"
            ),
            "  req.list.map(db.query);".to_owned(),
        ] {
            let r = report(&format!("src/h/a.{ext}"), &es("", &body));
            assert_eq!(
                (listed(&r).len(), sites(&r)),
                (0, 1),
                "{ext}: {body}\n{r:#}"
            );
            assert_eq!(
                r["coverage"]["enumeration_complete"], true,
                "{ext}: {body}\n{r:#}"
            );
        }
    }
    // On TypeScript a change of an import through another call is not seen either.
    let r = report(
        "src/h/a.ts",
        &es(
            "import { app } from \"../app\";\nObject.assign(app, db);",
            &format!("  await app.query{SQL};"),
        ),
    );
    assert_eq!((listed(&r).len(), sites(&r)), (0, 1), "{r:#}");
    assert_eq!(r["coverage"]["enumeration_complete"], true, "{r:#}");
    for (top, body) in [
        (
            "",
            format!("    client = db.connect()\n    go = client.execute\n    go{PY}"),
        ),
        ("", "    list(map(db.execute, key))".to_owned()),
        (
            "from functools import partial",
            format!(
                "    client = db.connect()\n    go = partial(client.execute, {}\n    go()",
                &PY[1..]
            ),
        ),
    ] {
        let r = report("src/h/a.py", &py(top, &body));
        assert_eq!((listed(&r).len(), sites(&r)), (0, 1), "{body}\n{r:#}");
        assert_eq!(r["coverage"]["enumeration_complete"], true, "{body}\n{r:#}");
    }
}

/// Place and entry in every format, also without `--coverage`, where the TypeScript
/// report alone would read as clean.
#[test]
fn every_format_names_the_call() {
    let code = es(
        "",
        &format!("  const client = await db.connect();\n  await client.query{SQL};"),
    );
    let want = json!([{ "at": "src/h/a.ts:6:16", "callee": "query", "entries": ["sink[0] ../db.db.query"] }]);
    for args in [&["--format=json"][..], &["--coverage", "--format=json"]] {
        let r: Value = serde_json::from_slice(&analyze("src/h/a.ts", &code, args).stdout).unwrap();
        assert_eq!(r["coverage"]["possible_sinks"], want, "{r:#}");
    }
    let text = String::from_utf8(analyze("src/h/a.ts", &code, &[]).stdout).unwrap();
    assert!(
        text.contains("possible sink not checked: src/h/a.ts:6:16 query (sink[0] ../db.db.query)"),
        "{text}"
    );
    let gcc = analyze("src/h/a.ts", &code, &["--format=gcc"]);
    let gcc = String::from_utf8(gcc.stdout).unwrap();
    assert!(
        gcc.contains("possible sink not checked: src/h/a.ts:6:16 query (sink[0] ../db.db.query)"),
        "{gcc}"
    );
    let sarif = analyze("src/h/a.ts", &code, &["--format=sarif"]);
    let sarif: Value = serde_json::from_slice(&sarif.stdout).unwrap();
    let props = &sarif["runs"][0]["properties"]["veryn"];
    assert_eq!(props["possible_sinks"], want, "{props:#}");
    let reasons = props["incomplete"].as_array().unwrap();
    assert!(reasons.contains(&json!("possible_sinks")), "{props:#}");
}

/// `veryn diff` names the reason on the side that has the call, whichever side it is.
#[test]
fn diff_names_the_side() {
    let file = "src/h/a.ts";
    let clean = es("", "");
    let open = es(
        "",
        &format!("  const client = await db.connect();\n  await client.query{SQL};"),
    );
    let side = |code: &str| project(&[("policy.toml", &policy(file)), (file, code)]);
    for (base, head, with, without) in [
        (&open, &clean, "base", "head"),
        (&clean, &open, "head", "base"),
    ] {
        let o = Command::new(env!("CARGO_BIN_EXE_veryn"))
            .arg("diff")
            .args([side(base), side(head)])
            .arg("--format=json")
            .output()
            .unwrap();
        assert_eq!(o.status.code(), Some(3), "{o:?}");
        let r: Value = serde_json::from_slice(&o.stdout).unwrap();
        let has = |side: &str| {
            r[side]["incomplete"]
                .as_array()
                .unwrap()
                .contains(&json!("possible_sinks"))
        };
        assert!(has(with) && !has(without), "{r:#}");
    }
}
