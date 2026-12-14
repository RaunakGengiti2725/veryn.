//! SQL sinks on the wave-1 hosts, driven through the shared route report
//! (`bind::shared::report`), the same way `sql_breadth.rs` drives Python.
//!
//! Readiness on this base: a sink can be proved only when its enclosing
//! function lowers and its call lowers to an exact Import callee. For the
//! wave-1 hosts that holds only for JavaScript functions that import their
//! database handle. Every JavaScript row below takes the tree-sitter
//! JavaScript grammar on the shared route (`Grammar::Javascript`); the array
//! parameter rows lower only because of the JavaScript `array` argument rule
//! (the `(Javascript, Arguments, "array")` production). Go and Ruby bodies,
//! C# top-level statements, Java and C# class methods, and PHP member and
//! scoped calls are not ready yet: `w1_sql_unlowered_hosts_never_proof`
//! keeps each of them present and never proved.
//!
//! The fixtures are inert synthetic sources for the analyzer's own verdict
//! tests.
#![allow(dead_code)]
#[path = "shared_bindings_e2e/harness.rs"]
mod harness;

use veryn_core::{
    id::RepoPath,
    report::{Inputs, Report},
    snapshot::{PolicySource, Snapshot},
};
use veryn_lang::{sql, universal::Grammar};
use veryn_verify::{bind::shared, cold, policy};

const PROOF: &str = "Proof";

/// How the sink rule names its parameters: `params_arg = N` (one array
/// argument) or `params_from_arg = N` (trailing arguments).
#[derive(Clone, Copy, Debug)]
enum Params {
    Arg(u32),
    From(u32),
}

/// One sink rule: the callee as `name` or `name.method` imported from
/// `./db`, the SQL text argument, the parameter form and the dialect.
#[derive(Clone, Copy, Debug)]
struct Sink {
    target: &'static str,
    sql_arg: u32,
    params: Params,
    dialect: &'static str,
}

const PG_QUERY: Sink = Sink {
    target: "pool.query",
    sql_arg: 0,
    params: Params::Arg(1),
    dialect: "postgres",
};

const SQLITE_GET: Sink = Sink {
    target: "db.get",
    sql_arg: 0,
    params: Params::From(1),
    dialect: "sqlite",
};

fn policy_text(file: &str, sink: Sink) -> String {
    let callee = match sink.target.split_once('.') {
        Some((name, method)) => format!("name = \"{name}\", method = \"{method}\""),
        None => format!("name = \"{}\"", sink.target),
    };
    let params = match sink.params {
        Params::Arg(n) => format!("params_arg = {n}"),
        Params::From(n) => format!("params_from_arg = {n}"),
    };
    format!(
        r#"schema_version = 0
[[entrypoint]]
match = {{ file = "{file}", symbol = "run" }}
principal = "param:0"
[[guard]]
callee = {{ import = "./auth", name = "admin" }}
kind = "throws"
establishes = {{ pred = "Admin", args = ["arg:0", "arg:1"] }}
[[implies]]
from = "Admin(p,r)"
to = "Allowed(p,'update',r)"
[[sink]]
callee = {{ import = "./db", {callee} }}
sql_arg = {sql_arg}
{params}
dialect = "{dialect}"
[sink.tables.workspaces]
key = "id"
action_for = {{ UPDATE = "update", DELETE = "update", SELECT = "update" }}
[sink.tables.projects]
key = "id"
parent_key = "workspace_id"
action_for = {{ INSERT = "update" }}
"#,
        sql_arg = sink.sql_arg,
        dialect = sink.dialect,
    )
}

/// Reference inputs from the cold route, as `sql_breadth.rs` does.
fn inputs(rules: &str) -> Inputs {
    let snapshot = Snapshot::new(
        Default::default(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), rules),
    );
    cold::analyze(&snapshot).unwrap().inputs
}

/// Runs one source and returns the report.
fn report(grammar: Grammar, ext: &str, source: &str, sink: Sink) -> Report {
    let file = format!("src/a.{ext}");
    let rules = policy_text(&file, sink);
    let parsed = policy::parse(&rules).unwrap();
    shared::report(
        grammar,
        &RepoPath::new(&file).unwrap(),
        source.as_bytes(),
        &parsed,
        inputs(&rules),
    )
    .unwrap()
}

/// The verdicts of every obligation, without locations.
fn verdicts(report: &Report) -> String {
    harness::summary(report)
        .split("; ")
        .map(|v| v.split_once(' ').map_or(v, |(_, s)| s).to_owned())
        .collect::<Vec<_>>()
        .join("; ")
}

/// An imported JavaScript function whose body is `body`. The guard covers
/// `(p, id)`; `other` is the wrong row and `xs` an unknown array.
fn js(body: &str) -> String {
    format!(
        "import {{admin}} from \"./auth\"; import {{pool, conn, db}} from \"./db\"; \
         export function run(p, id, other, xs, name) {{ admin(p, id); {body}; }}"
    )
}

fn js_verdict(sink: Sink, body: &str) -> String {
    verdicts(&report(Grammar::Javascript, "js", &js(body), sink))
}

/// Asserts one row and that it never proves when `proof` is false.
fn check(host: &str, row: &str, got: &str, want: &str) {
    assert_eq!(got, want, "{host} {row}");
    if want != PROOF {
        assert!(!got.contains(PROOF), "{host} {row}: EUM on a negative row");
    }
}

const SELECT_PG: &str = "\"SELECT id FROM workspaces WHERE id = $1\"";
const SELECT_Q: &str = "\"SELECT id FROM workspaces WHERE id = ?\"";

#[test]
fn w1_sql_select_correct_and_wrong_row() {
    // (host, row, sink, body, expected verdict)
    let rows: &[(&str, &str, Sink, String, &str)] = &[
        // JS-ARRAY array rule on the shared Javascript route.
        (
            "javascript node-postgres",
            "array correct",
            PG_QUERY,
            format!("pool.query({SELECT_PG}, [id])"),
            PROOF,
        ),
        (
            "javascript node-postgres",
            "array wrong row",
            PG_QUERY,
            format!("pool.query({SELECT_PG}, [other])"),
            "StaticCandidate",
        ),
        (
            "javascript node-postgres",
            "array extra element",
            PG_QUERY,
            format!("pool.query({SELECT_PG}, [id, other])"),
            "Unknown{UnsupportedSql}",
        ),
        (
            "javascript node-postgres",
            "array empty",
            PG_QUERY,
            format!("pool.query({SELECT_PG}, [])"),
            "Unknown{UnsupportedSql}",
        ),
        (
            "javascript node-postgres",
            "array spread",
            PG_QUERY,
            format!("pool.query({SELECT_PG}, [...xs])"),
            "Unknown{UnsupportedConstruct}",
        ),
        (
            "javascript node-postgres",
            "array alias",
            PG_QUERY,
            format!("const a = [id]; pool.query({SELECT_PG}, a)"),
            "Unknown{UnboundResource}",
        ),
        (
            "javascript node-postgres",
            "array push",
            PG_QUERY,
            format!("const a = []; a.push(other); pool.query({SELECT_PG}, a)"),
            "Unknown{UnboundResource}",
        ),
        (
            "javascript node-postgres",
            "$2 correct position",
            PG_QUERY,
            "pool.query(\"SELECT id FROM workspaces WHERE id = $2\", [other, id])".to_owned(),
            PROOF,
        ),
        (
            "javascript node-postgres",
            "$2 wrong position",
            PG_QUERY,
            "pool.query(\"SELECT id FROM workspaces WHERE id = $2\", [id, other])".to_owned(),
            "StaticCandidate",
        ),
        // Trailing arguments on the shared Javascript route (no array).
        (
            "javascript sqlite",
            "trailing correct",
            SQLITE_GET,
            format!("db.get({SELECT_Q}, id)"),
            PROOF,
        ),
        (
            "javascript sqlite",
            "trailing wrong row",
            SQLITE_GET,
            format!("db.get({SELECT_Q}, other)"),
            "StaticCandidate",
        ),
    ];
    assert!(!rows.is_empty());
    for (host, row, sink, body, want) in rows {
        check(host, row, &js_verdict(*sink, body), want);
    }
}

#[test]
fn w1_sql_delete_and_insert_parent_key() {
    let delete = "\"DELETE FROM workspaces WHERE id = $1\"";
    let insert = "\"INSERT INTO projects (workspace_id, name) VALUES ($1, $2)\"";
    let rows: &[(&str, &str, String, &str)] = &[
        // JS-ARRAY array rule on the shared Javascript route.
        ("javascript node-postgres", "DELETE correct", format!("pool.query({delete}, [id])"), PROOF),
        ("javascript node-postgres", "DELETE wrong row", format!("pool.query({delete}, [other])"), "StaticCandidate"),
        ("javascript node-postgres", "INSERT guarded parent", format!("pool.query({insert}, [id, name])"), PROOF),
        ("javascript node-postgres", "INSERT wrong parent", format!("pool.query({insert}, [other, name])"), "StaticCandidate"),
        ("javascript node-postgres", "INSERT parent is the unguarded column", format!("pool.query({insert}, [name, id])"), "StaticCandidate"),
        ("javascript node-postgres", "INSERT without parent column", "pool.query(\"INSERT INTO projects (name) VALUES ($1)\", [name])".to_owned(), "Unknown{UnboundResource}"),
        ("javascript node-postgres", "INSERT case-variant duplicate column", "pool.query(\"INSERT INTO projects (workspace_id, WORKSPACE_ID) VALUES ($1, $2)\", [id, other])".to_owned(), "Unknown{UnsupportedSql}"),
    ];
    assert!(!rows.is_empty());
    for (host, row, body, want) in rows {
        check(host, row, &js_verdict(PG_QUERY, body), want);
    }
}

#[test]
fn w1_sql_param_forms() {
    let at = |params| Sink { params, ..PG_QUERY };
    let get = |params| Sink {
        params,
        ..SQLITE_GET
    };
    // (host, row, sink, body, expected)
    let rows: &[(&str, &str, Sink, String, &str)] = &[
        // JS-ARRAY array rule on the shared Javascript route.
        (
            "javascript node-postgres",
            "array params_arg 1",
            at(Params::Arg(1)),
            format!("pool.query({SELECT_PG}, [id])"),
            PROOF,
        ),
        (
            "javascript node-postgres",
            "array index past the arguments",
            at(Params::Arg(2)),
            format!("pool.query({SELECT_PG}, [id])"),
            "Unknown{UnboundResource}",
        ),
        (
            "javascript node-postgres",
            "params_arg names the text",
            at(Params::Arg(0)),
            format!("pool.query({SELECT_PG}, [id])"),
            "Unknown{UnboundResource}",
        ),
        (
            "javascript node-postgres",
            "array under params_from_arg",
            at(Params::From(1)),
            format!("pool.query({SELECT_PG}, [id])"),
            "Unknown{UnboundResource}",
        ),
        (
            "javascript node-postgres",
            "bare identifier as the array",
            at(Params::Arg(1)),
            format!("pool.query({SELECT_PG}, xs)"),
            "Unknown{UnboundResource}",
        ),
        (
            "javascript node-postgres",
            "nested array",
            at(Params::Arg(1)),
            format!("pool.query({SELECT_PG}, [[id]])"),
            "Unknown{UnboundResource}",
        ),
        (
            "javascript node-postgres",
            "array hole",
            at(Params::Arg(1)),
            format!("pool.query({SELECT_PG}, [, id])"),
            "Unknown{UnsupportedConstruct}",
        ),
        // Trailing arguments on the shared Javascript route.
        (
            "javascript sqlite",
            "trailing params_from_arg 1",
            get(Params::From(1)),
            format!("db.get({SELECT_Q}, id)"),
            PROOF,
        ),
        (
            "javascript sqlite",
            "trailing index past the arguments",
            get(Params::From(2)),
            format!("db.get({SELECT_Q}, id)"),
            "Unknown{UnboundResource}",
        ),
    ];
    assert!(!rows.is_empty());
    for (host, row, sink, body, want) in rows {
        check(host, row, &js_verdict(*sink, body), want);
    }
    // Go's context-first form `db.QueryContext(ctx, text, args...)` is not
    // ready on this base (Go bodies do not lower); it is pinned in
    // `w1_sql_unlowered_hosts_never_proof`.
}

#[test]
fn w1_sql_two_call_forms_unknown() {
    // better-sqlite3 binds parameters on the statement the text call
    // returns, so the text call has no parameters of its own.
    let rows: &[(&str, &str, String)] = &[
        (
            "javascript sqlite",
            "prepare then get",
            format!("db.prepare({SELECT_Q}).get(id)"),
        ),
        (
            "javascript sqlite",
            "prepare then get, separate statements",
            format!("const s = db.prepare({SELECT_Q}); s.get(id)"),
        ),
    ];
    let sink = Sink {
        target: "db.prepare",
        ..SQLITE_GET
    };
    assert!(!rows.is_empty());
    for (host, row, body) in rows {
        let got = js_verdict(sink, body);
        check(host, row, &got, "Unknown{UnboundResource}");
    }
}

#[test]
fn w1_sql_unsupported_markers_unknown() {
    // SQL layer: these styles are UnsupportedMarker for SQLite.
    for marker in ["@id", ":id", "?1"] {
        let text = format!("SELECT id FROM workspaces WHERE id = {marker}");
        let got = sql::parse(sql::Dialect::Sqlite, &text).and_then(|p| sql::extract(&p, "id"));
        assert_eq!(got, Err(sql::Error::UnsupportedMarker), "sqlite {marker}");
    }
    // Report layer: the binder reports an unsupported marker as an unbound
    // resource.
    let rows: &[(&str, &str, Sink, String, &str)] = &[
        (
            "javascript sqlite",
            "@id marker",
            SQLITE_GET,
            "db.get(\"SELECT id FROM workspaces WHERE id = @id\", id)".to_owned(),
            "Unknown{UnboundResource}",
        ),
        (
            "javascript sqlite",
            ":id marker",
            SQLITE_GET,
            "db.get(\"SELECT id FROM workspaces WHERE id = :id\", id)".to_owned(),
            "Unknown{UnboundResource}",
        ),
        (
            "javascript sqlite",
            "mixed ? and $1",
            SQLITE_GET,
            "db.get(\"SELECT id FROM workspaces WHERE id = ? AND id = $1\", id, id)".to_owned(),
            "Unknown{UnsupportedSql}",
        ),
        (
            "javascript node-postgres",
            "dialect mismatch ? under postgres",
            PG_QUERY,
            format!("pool.query({SELECT_Q}, [id])"),
            "Unknown{UnsupportedSql}",
        ),
    ];
    for (host, row, sink, body, want) in rows {
        check(host, row, &js_verdict(*sink, body), want);
    }
}

#[test]
fn w1_sql_text_must_be_constant() {
    let rows: &[(&str, &str, Sink, &str, &str)] = &[
        (
            "javascript sqlite",
            "plain backticks",
            SQLITE_GET,
            "db.get(`SELECT id FROM workspaces WHERE id = ?`, id)",
            "Unknown{UnsupportedConstruct}",
        ),
        (
            "javascript sqlite",
            "substitution beside a real marker",
            SQLITE_GET,
            "db.get(`SELECT id FROM workspaces WHERE id = ${id} AND id = ?`, id)",
            "Unknown{UnsupportedConstruct}",
        ),
        (
            "javascript sqlite",
            "substituted value that looks like a marker",
            SQLITE_GET,
            "db.get(`SELECT id FROM workspaces WHERE id = ${\"?\"} AND id = ?`, id)",
            "Unknown{UnsupportedConstruct}",
        ),
        (
            // Dropping this substitution would leave valid SQL, so a decoder
            // that ignored substitutions would prove it.
            "javascript sqlite",
            "trailing substitution that leaves valid SQL when dropped",
            SQLITE_GET,
            "db.get(`SELECT id FROM workspaces WHERE id = ?${\"\"}`, id)",
            "Unknown{UnsupportedConstruct}",
        ),
        (
            "javascript sqlite",
            "concatenation",
            SQLITE_GET,
            "db.get(\"SELECT id FROM workspaces WHERE id = \" + id, id)",
            "Unknown{UnsupportedConstruct}",
        ),
        (
            "javascript node-postgres",
            "substitution beside $1",
            PG_QUERY,
            "pool.query(`SELECT id FROM workspaces WHERE id = ${\"$1\"} AND id = $1`, [id])",
            "Unknown{UnsupportedConstruct}",
        ),
        (
            "javascript node-postgres",
            "text from a variable",
            PG_QUERY,
            "const t = \"SELECT id FROM workspaces WHERE id = $1\"; pool.query(t, [id])",
            "Unknown{UnresolvedSql}",
        ),
    ];
    for (host, row, sink, body, want) in rows {
        check(host, row, &js_verdict(*sink, body), want);
    }
}

/// A sink in code the base cannot lower is present and never proved.
fn present_not_proof(host: &str, row: &str, report: &Report) {
    let got = verdicts(report);
    assert!(
        !got.contains(PROOF),
        "{host} {row}: EUM on an unlowered sink: {got}"
    );
    assert!(
        !report.obligations.is_empty() || !report.unknowns.is_empty(),
        "{host} {row}: the sink vanished from the report"
    );
    assert!(
        !report.obligations.is_empty(),
        "{host} {row}: no obligation: {got}"
    );
}

#[test]
fn w1_sql_unlowered_hosts_never_proof() {
    let s = |target, sql_arg, params, dialect| Sink {
        target,
        sql_arg,
        params,
        dialect,
    };
    let go = |b: &str| {
        format!(
            "package main\nfunc run(p, id, other, ctx, db, s string) {{\nadmin(p, id)\n{b}\n}}\n"
        )
    };
    let java = |b: &str| {
        format!(
            "class A {{ void run(Object p, Object id, Object other) {{ admin(p, id); {b}; }} }}"
        )
    };
    let cs_top = |b: &str| format!("admin(p, id); {b};");
    let cs_method = |b: &str| {
        format!(
            "class A {{ void run(object p, object id, object other) {{ admin(p, id); {b}; }} }}"
        )
    };
    let php = |b: &str| format!("<?php function run($p, $id, $other) {{ admin($p, $id); {b}; }}");
    let ruby = |b: &str| format!("def run(p, id, other)\nadmin(p, id)\n{b}\nend\n");
    let js_plain = |b: &str| format!("function run(p, id, other) {{ admin(p, id); {b}; }}");
    let pg = "\"SELECT id FROM workspaces WHERE id = $1\"";
    let q = "\"SELECT id FROM workspaces WHERE id = ?\"";
    let at = "\"SELECT id FROM workspaces WHERE id = @id\"";
    let rows: Vec<(&str, &str, Grammar, &str, String, Sink)> = vec![
        (
            "go",
            "QueryContext context first",
            Grammar::Go,
            "go",
            go(&format!("db.QueryContext(ctx, {pg}, id)")),
            s("db.QueryContext", 1, Params::From(2), "postgres"),
        ),
        (
            "go",
            "Exec",
            Grammar::Go,
            "go",
            go(&format!("db.Exec({pg}, id)")),
            s("db.Exec", 0, Params::From(1), "postgres"),
        ),
        (
            "go",
            "Prepare then Exec",
            Grammar::Go,
            "go",
            go(&format!("s, err := db.Prepare({pg})\ns.Exec(id)")),
            s("db.Prepare", 0, Params::From(1), "postgres"),
        ),
        (
            "java",
            "jdbc queryForList",
            Grammar::Java,
            "java",
            java(&format!("jdbc.queryForList({q}, id)")),
            s("jdbc.queryForList", 0, Params::From(1), "sqlite"),
        ),
        (
            "java",
            "prepareStatement then setObject",
            Grammar::Java,
            "java",
            java(&format!(
                "stmt = conn.prepareStatement({q}); stmt.setObject(1, id); stmt.executeQuery()"
            )),
            s("conn.prepareStatement", 0, Params::From(1), "sqlite"),
        ),
        (
            "csharp top-level",
            "Execute",
            Grammar::Csharp,
            "cs",
            cs_top(&format!("db.Execute({at}, id)")),
            s("db.Execute", 0, Params::From(1), "postgres"),
        ),
        (
            "csharp top-level",
            "SqlCommand then AddWithValue",
            Grammar::Csharp,
            "cs",
            cs_top(&format!(
                "cmd = new SqlCommand({at}); cmd.Parameters.AddWithValue(\"@id\", id); cmd.ExecuteNonQuery()"
            )),
            s("SqlCommand", 0, Params::From(1), "postgres"),
        ),
        (
            "csharp method",
            "Execute",
            Grammar::Csharp,
            "cs",
            cs_method(&format!("db.Execute({at}, id)")),
            s("db.Execute", 0, Params::From(1), "postgres"),
        ),
        (
            "csharp method",
            "SqlCommand then AddWithValue",
            Grammar::Csharp,
            "cs",
            cs_method(&format!(
                "cmd = new SqlCommand({at}); cmd.Parameters.AddWithValue(\"@id\", id); cmd.ExecuteNonQuery()"
            )),
            s("SqlCommand", 0, Params::From(1), "postgres"),
        ),
        (
            "php",
            "pg_query_params",
            Grammar::Php,
            "php",
            php(&format!("pg_query_params($c, {pg}, [$id])")),
            s("pg_query_params", 1, Params::Arg(2), "postgres"),
        ),
        (
            "php",
            "member execute_query",
            Grammar::Php,
            "php",
            php(&format!("$db->execute_query({q}, [$id])")),
            s("db.execute_query", 0, Params::Arg(1), "sqlite"),
        ),
        (
            "php",
            "scoped DB::select",
            Grammar::Php,
            "php",
            php(&format!("DB::select({q}, [$id])")),
            s("DB.select", 0, Params::Arg(1), "sqlite"),
        ),
        (
            "php",
            "PDO prepare then execute",
            Grammar::Php,
            "php",
            php(&format!("$s = $pdo->prepare({q}); $s->execute([$id])")),
            s("pdo.prepare", 0, Params::Arg(1), "sqlite"),
        ),
        (
            "ruby",
            "exec_params",
            Grammar::Ruby,
            "rb",
            ruby(&format!("conn.exec_params({pg}, [id])")),
            s("conn.exec_params", 0, Params::Arg(1), "postgres"),
        ),
        (
            "ruby",
            "execute trailing",
            Grammar::Ruby,
            "rb",
            ruby(&format!("db.execute({q}, id)")),
            s("db.execute", 0, Params::From(1), "sqlite"),
        ),
        (
            "ruby",
            "prepare then exec_prepared",
            Grammar::Ruby,
            "rb",
            ruby(&format!(
                "conn.prepare(\"q\", {pg})\nconn.exec_prepared(\"q\", [id])"
            )),
            s("conn.prepare", 1, Params::Arg(2), "postgres"),
        ),
        (
            "javascript without imports",
            "pool.query",
            Grammar::Javascript,
            "js",
            js_plain(&format!("pool.query({pg}, [id])")),
            PG_QUERY,
        ),
        (
            "javascript without imports",
            "db.get",
            Grammar::Javascript,
            "js",
            js_plain(&format!("db.get({q}, id)")),
            SQLITE_GET,
        ),
    ];
    let hosts: std::collections::BTreeSet<_> = rows.iter().map(|r| r.0).collect();
    assert!(hosts.len() >= 7, "{hosts:?}");
    for (host, row, grammar, ext, source, sink) in &rows {
        present_not_proof(host, row, &report(*grammar, ext, source, *sink));
    }
}
