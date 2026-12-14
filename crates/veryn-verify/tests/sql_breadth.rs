//! SQL breadth on the Python shared route: DELETE, INSERT with a policy
//! parent key, psycopg placeholder styles, and the cases that must stay
//! Unknown. Every Python row runs the same policy through the TypeScript
//! reference route first, so both routes are pinned side by side where the
//! statement is the same.
#![allow(dead_code)]
#[path = "shared_bindings_e2e/harness.rs"]
mod harness;

use harness::{Lang, source, summary};
use veryn_core::{
    id::RepoPath,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
};
use veryn_verify::{bind::shared, cold, policy};

/// The sink shape for one row: `params_arg = 1`, or the varargs form
/// `params_from_arg = N`.
#[derive(Clone, Copy)]
enum Params {
    Arg,
    From(u32),
}

/// Builds the policy for one route. The `projects` table names its parent
/// key only when `parent_key` is true, so the same INSERT can be measured
/// with and without the new key.
fn policy_text(lang: Lang, dialect: &str, params: Params, parent_key: bool) -> String {
    let (auth, db, query, file) = match lang {
        Lang::Py => ("docflow.auth", "docflow.store.db", "execute", "src/a.py"),
        _ => ("./auth", "./db", "query", "src/a.ts"),
    };
    let params = match params {
        Params::Arg => "params_arg = 1".to_owned(),
        Params::From(n) => format!("params_from_arg = {n}"),
    };
    let parent = if parent_key {
        "parent_key = \"workspace_id\"\n"
    } else {
        ""
    };
    format!(
        r#"schema_version = 0
[[entrypoint]]
match = {{ file = "{file}", export = "run" }}
principal = "param:0"
[[guard]]
callee = {{ import = "{auth}", name = "admin" }}
kind = "throws"
establishes = {{ pred = "Admin", args = ["arg:0", "arg:1"] }}
[[implies]]
from = "Admin(p,r)"
to = "Allowed(p,'update',r)"
[[sink]]
callee = {{ import = "{db}", name = "{query}" }}
sql_arg = 0
{params}
dialect = "{dialect}"
[sink.tables.workspaces]
key = "id"
action_for = {{ UPDATE = "update", DELETE = "update", SELECT = "update" }}
[sink.tables.projects]
key = "id"
{parent}action_for = {{ INSERT = "update" }}
"#
    )
}

struct Row {
    dialect: &'static str,
    params: Params,
    parent_key: bool,
}

const PG: Row = Row {
    dialect: "postgres",
    params: Params::Arg,
    parent_key: false,
};

impl Row {
    const fn parent(mut self) -> Self {
        self.parent_key = true;
        self
    }

    const fn params_from_arg(mut self, n: u32) -> Self {
        self.params = Params::From(n);
        self
    }

    /// Runs `body` on `lang` and returns the one-line verdict summary.
    fn run(&self, lang: Lang, body: &str) -> String {
        let text = source(lang, body, "", false, harness::PY_STORE);
        let path = RepoPath::new(match lang {
            Lang::Py => "src/a.py",
            _ => "src/a.ts",
        })
        .unwrap();
        let ts_policy = policy_text(Lang::Ts, self.dialect, self.params, self.parent_key);
        let files = match lang {
            Lang::Py => Default::default(),
            _ => [(
                path.clone(),
                FileEntry::new(text.as_str(), Language::TypeScript),
            )]
            .into(),
        };
        let snapshot = Snapshot::new(
            files,
            Default::default(),
            Default::default(),
            PolicySource::new(RepoPath::new("policy.toml").unwrap(), ts_policy.as_str()),
        );
        let reference = cold::analyze(&snapshot).unwrap();
        if lang != Lang::Py {
            return summary(&reference);
        }
        let rules = policy_text(Lang::Py, self.dialect, self.params, self.parent_key);
        let parsed = policy::parse(&rules).unwrap();
        let report = shared::report(
            veryn_lang::universal::Grammar::Python,
            &path,
            text.as_bytes(),
            &parsed,
            reference.inputs.clone(),
        )
        .unwrap();
        summary(&report)
    }

    fn py(&self, body: &str) -> String {
        self.run(Lang::Py, body)
    }

    fn ts(&self, body: &str) -> String {
        self.run(Lang::Ts, body)
    }
}

const GUARD_PY: &str = "admin(u, ws.id)\n";

fn py(stmt: &str) -> String {
    format!("{GUARD_PY}{stmt}")
}

#[test]
fn py_sql_delete_correct_row() {
    assert_eq!(
        PG.py(&py(
            "execute(\"DELETE FROM workspaces WHERE id = $1\", (ws.id,))"
        )),
        "7:5 Proof"
    );
    assert_eq!(
        PG.py(&py(
            "execute(\"DELETE FROM workspaces WHERE id = %s\", (ws.id,))"
        )),
        "7:5 Proof"
    );
}

#[test]
fn py_sql_delete_wrong_row() {
    assert_eq!(
        PG.py(&py(
            "execute(\"DELETE FROM workspaces WHERE id = $1\", (otherId,))"
        )),
        "7:5 StaticCandidate"
    );
    assert_eq!(
        PG.py(&py(
            "execute(\"DELETE FROM workspaces WHERE id = %s\", (otherId,))"
        )),
        "7:5 StaticCandidate"
    );
}

#[test]
fn py_sql_psycopg_styles() {
    // `%s` on a Python host is normalized to `$n` with an exact offset map.
    assert_eq!(
        PG.py(&py(
            "execute(\"UPDATE workspaces SET name = %s WHERE id = %s\", (name, ws.id))"
        )),
        "7:5 Proof"
    );
    assert_eq!(
        PG.py(&py(
            "execute(\"UPDATE workspaces SET name = %s WHERE id = %s\", (ws.id, otherId))"
        )),
        "7:5 StaticCandidate"
    );
    // `%(name)s`: the marker identity is exact, but the dict literal that
    // carries the values degrades the whole unit on the shared route before
    // the SQL binder runs (engine follow-up SH-DEG). Pinned as measured;
    // never Proof.
    assert_eq!(
        PG.py(&py(
            "execute(\"UPDATE workspaces SET name = %(name)s WHERE id = %(id)s\", {\"name\": name, \"id\": ws.id})"
        )),
        "7:5 Unknown{InterproceduralNotSupported, UnsupportedConstruct}"
    );
    assert_eq!(
        PG.py(&py(
            "execute(\"UPDATE workspaces SET name = %(name)s WHERE id = %(id)s\", {\"name\": name, \"id\": otherId})"
        )),
        "7:5 Unknown{InterproceduralNotSupported, UnsupportedConstruct}"
    );
    // `:name` (sqlite named style) has the same value-side limit.
    let sqlite = Row {
        dialect: "sqlite",
        ..PG
    };
    assert_eq!(
        sqlite.py(&py(
            "execute(\"UPDATE workspaces SET name = :name WHERE id = :id\", {\"name\": name, \"id\": ws.id})"
        )),
        "7:5 Unknown{InterproceduralNotSupported, UnsupportedConstruct}"
    );
}

#[test]
fn py_sql_psycopg_no_params_unknown() {
    // Without a params argument psycopg performs no substitution, so `%s`
    // stays literal text and the key cannot be bound.
    assert_eq!(
        PG.py(&py("execute(\"DELETE FROM workspaces WHERE id = %s\")")),
        "7:5 Unknown{UnboundResource, UnsupportedSql}"
    );
}

#[test]
fn py_sql_psycopg_percent_escape_binds_right_slot() {
    // `%%` is a literal percent sign and takes no parameter slot, so the
    // `%s` after it is the first parameter.
    assert_eq!(
        PG.py(&py(
            "execute(\"UPDATE workspaces SET name = name || '%%' WHERE id = %s\", (ws.id,))"
        )),
        "7:5 Unknown{UnboundResource}",
        "a `%` inside a quoted literal is refused as an unsupported marker, even when escaped"
    );
    // `name = %s` takes slot 1 and the key `%s` slot 2; `%%` takes none.
    let modulo = |a: &str, b: &str| {
        py(&format!(
            "execute(\"UPDATE workspaces SET n = n %% 7, name = %s WHERE id = %s\", ({a}, {b}))"
        ))
    };
    assert_eq!(PG.py(&modulo("name", "ws.id")), "7:5 Proof");
    assert_eq!(PG.py(&modulo("ws.id", "otherId")), "7:5 StaticCandidate");
    assert_eq!(PG.py(&modulo("ws.id", "name")), "7:5 StaticCandidate");
}

#[test]
fn py_sql_psycopg_marker_in_quote_or_comment_unknown() {
    for (stmt, want) in [
        (
            "execute(\"DELETE FROM workspaces WHERE id = %s AND name = '%s'\", (ws.id,))",
            "7:5 Unknown{UnboundResource}",
        ),
        (
            "execute(\"DELETE FROM workspaces WHERE id = %s -- %s\", (ws.id,))",
            "7:5 Unknown{UnsupportedSql}",
        ),
        (
            "execute(\"DELETE FROM workspaces WHERE id = %s /* %s */\", (ws.id,))",
            "7:5 Unknown{UnsupportedSql}",
        ),
    ] {
        assert_eq!(PG.py(&py(stmt)), want, "{stmt}");
    }
}

#[test]
fn py_sql_insert_parent_key() {
    let insert = |value: &str, tail: &str| {
        py(&format!(
            "execute(\"INSERT INTO projects (workspace_id, name) VALUES ($1, $2){tail}\", ({value}, name))"
        ))
    };
    let pg = PG.parent();
    assert_eq!(pg.py(&insert("ws.id", "")), "7:5 Proof");
    assert_eq!(pg.py(&insert("otherId", "")), "7:5 StaticCandidate");
    assert_eq!(pg.py(&insert("ws.id", " RETURNING id")), "7:5 Proof");
    assert_eq!(
        pg.py(&insert("otherId", " RETURNING id")),
        "7:5 StaticCandidate"
    );
    // The parent column is missing, or carries a literal instead of a marker.
    let out = pg.py(&py(
        "execute(\"INSERT INTO projects (name) VALUES ($1)\", (name,))",
    ));
    assert_eq!(out, "7:5 Unknown{UnboundResource}");
    let out = pg.py(&py(
        "execute(\"INSERT INTO projects (workspace_id, name) VALUES (7, $1)\", (name,))",
    ));
    assert_eq!(out, "7:5 Unknown{UnboundResource}");
}

#[test]
fn sql_insert_without_policy_parent_key_unknown_both_routes() {
    // Without `parent_key` in the policy, INSERT stays unsupported on both
    // routes, exactly as before this change.
    let ts = "admin(u, ws.id)\nawait query(\"INSERT INTO projects (workspace_id, name) VALUES ($1, $2)\", [ws.id, name]);";
    let py_body =
        py("execute(\"INSERT INTO projects (workspace_id, name) VALUES ($1, $2)\", (ws.id, name))");
    assert_eq!(PG.ts(ts), "7:9 Unknown{UnsupportedSql}");
    assert_eq!(PG.py(&py_body), "7:5 Unknown{UnsupportedSql}");
}

#[test]
fn py_sql_select_for_update() {
    assert_eq!(
        PG.py(&py(
            "execute(\"SELECT name FROM workspaces WHERE id = $1 FOR UPDATE\", (ws.id,))"
        )),
        "7:5 Proof"
    );
    assert_eq!(
        PG.py(&py(
            "execute(\"SELECT name FROM workspaces WHERE id = $1 FOR UPDATE\", (otherId,))"
        )),
        "7:5 StaticCandidate"
    );
}

#[test]
fn py_sql_varargs_params_from_arg() {
    let stmt = |a: &str, b: &str| {
        py(&format!(
            "execute(\"UPDATE workspaces SET name = $1 WHERE id = $2\", {a}, {b})"
        ))
    };
    let pg = PG.params_from_arg(1);
    assert_eq!(pg.py(&stmt("name", "ws.id")), "7:5 Proof");
    assert_eq!(pg.py(&stmt("ws.id", "otherId")), "7:5 StaticCandidate");
    // Too few or too many trailing arguments: the slot map is not exact.
    let out = pg.py(&py(
        "execute(\"UPDATE workspaces SET name = $1 WHERE id = $2\", name)",
    ));
    assert_eq!(out, "7:5 Unknown{UnboundResource}");
    let out = pg.py(&py(
        "execute(\"UPDATE workspaces SET name = $1 WHERE id = $2\", name, ws.id, x)",
    ));
    assert_eq!(out, "7:5 Unknown{UnboundResource}");
}

fn parse_err(text: &str) -> String {
    format!("{:?}", policy::parse(text).unwrap_err())
}

#[test]
fn policy_sql_keys_are_optional_and_change_the_digest() {
    let base = policy_text(Lang::Ts, "postgres", Params::Arg, false);
    let parent = policy_text(Lang::Ts, "postgres", Params::Arg, true);
    let varargs = policy_text(Lang::Ts, "postgres", Params::From(1), false);
    let base_version = *policy::parse(&base).unwrap().version();
    let parent_version = *policy::parse(&parent).unwrap().version();
    let varargs_version = *policy::parse(&varargs).unwrap().version();
    assert_ne!(base_version, parent_version);
    assert_ne!(base_version, varargs_version);
    assert_ne!(parent_version, varargs_version);
    // Reparsing is stable, so the digest depends only on the keys present.
    assert_eq!(*policy::parse(&base).unwrap().version(), base_version);
}

#[test]
fn policy_sql_keys_reject_invalid_values() {
    let base = policy_text(Lang::Ts, "postgres", Params::Arg, true);
    let varargs = policy_text(Lang::Ts, "postgres", Params::From(1), true);
    let cases = [
        (
            base.replace("params_arg = 1", "params_arg = 1\nparams_from_arg = 2"),
            "cannot be combined with params_arg",
        ),
        (
            varargs.replace("params_from_arg = 1", "params_from_arg = 1\narity = 3"),
            "cannot be combined with arity",
        ),
        (
            varargs.replace("params_from_arg = 1", "params_from_arg = 0"),
            "must be greater than sql_arg",
        ),
        (
            base.replace(
                "action_for = { INSERT = \"update\" }",
                "action_for = { UPDATE = \"update\" }",
            ),
            "requires an INSERT entry in action_for",
        ),
        (
            base.replace(
                "parent_key = \"workspace_id\"",
                "parent_key = \"workspace id\"",
            ),
            "InvalidName",
        ),
        (
            base.replace("parent_key = \"workspace_id\"", "parent_key = 3"),
            "parent_key",
        ),
        (base.replace("parent_key =", "parent_keys ="), "UnknownKey"),
        (
            varargs.replace("params_from_arg = 1", "params_from_arg = -1"),
            "params_from_arg",
        ),
    ];
    for (text, want) in cases {
        let err = parse_err(&text);
        assert!(err.contains(want), "{want}: {err}");
    }
}

#[test]
fn sql_modulo_key_never_proof_both_routes() {
    // A modulo on either side of the key comparison means the row key is not
    // the guarded value, so the binding must never prove.
    let ts = |stmt: &str| format!("admin(u, ws.id)\nawait query(\"{stmt}\", [ws.id]);");
    let rows = [
        (
            "DELETE FROM workspaces WHERE id % 2 = $1",
            "DELETE FROM workspaces WHERE id %% 2 = %s",
        ),
        (
            "DELETE FROM workspaces WHERE id = $1 % 1000",
            "DELETE FROM workspaces WHERE id = %s %% 1000",
        ),
    ];
    for (t, p) in rows {
        assert_eq!(PG.ts(&ts(t)), "7:9 Unknown{UnboundResource}", "{t}");
        let body = py(&format!("execute(\"{p}\", (ws.id,))"));
        assert_eq!(PG.py(&body), "7:5 Unknown{UnboundResource}", "{p}");
    }
    // Control: the same statement without the modulo proves on both routes.
    assert_eq!(
        PG.ts(&ts("DELETE FROM workspaces WHERE id = $1")),
        "7:9 Proof"
    );
    assert_eq!(
        PG.py(&py(
            "execute(\"DELETE FROM workspaces WHERE id = %s\", (ws.id,))"
        )),
        "7:5 Proof"
    );
}
