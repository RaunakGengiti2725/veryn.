//! An UPDATE that assigns a key column of its table moves the row: to another
//! id, or to another owner. The guard covers the row the WHERE clause selects
//! and not the new value, so a proof becomes `Unknown([UnsupportedSql])`.
//! Findings and every other result are kept. Inert inputs.
use veryn_core::{
    evidence::UnknownCause::{MayMutation, UnsupportedSql},
    id::RepoPath,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{
        ResolvedClass::{EstablishedUnderModel, StaticCandidate},
        TaskState,
    },
};
use veryn_lang::universal::Grammar;
use veryn_verify::{bind::shared, cold, policy};

const PROOF: TaskState = TaskState::Resolved(EstablishedUnderModel);
const CANDIDATE: TaskState = TaskState::Resolved(StaticCandidate);

/// The answer for a right statement that a helper of the file runs. Only a check and a
/// statement that both stand in the handler leave a proof.
fn in_helper() -> TaskState {
    TaskState::Unknown(vec![MayMutation])
}

fn refused() -> TaskState {
    TaskState::Unknown(vec![UnsupportedSql])
}

/// `query` takes its parameters as an array, `queryv` as trailing arguments.
const POLICY: &str = r#"schema_version = 0

[[entrypoint]]
match = { file = "FILE", export = "run" }
principal = "param:0"

[[guard]]
callee = { import = "auth", name = "admin" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }

[[implies]]
from = "Admin(p, r)"
to = "Allowed(p, 'write', r)"

[[sink]]
callee = { import = "db", name = "query" }
sql_arg = 0
params_arg = 1
dialect = "DIALECT"

[sink.tables.projects]
ROLES
action_for = { SELECT = "write", INSERT = "write", UPDATE = "write", DELETE = "write" }

[[sink]]
callee = { import = "db", name = "queryv" }
sql_arg = 0
params_from_arg = 1
dialect = "DIALECT"

[sink.tables.projects]
ROLES
action_for = { SELECT = "write", INSERT = "write", UPDATE = "write", DELETE = "write" }
"#;

/// The usual roles: the row's own id, and the column that says who owns it.
const ROLES: &str = "key = \"id\"\nparent_key = \"workspace_id\"";
const ALTERNATE: &str = "key = \"id\"\nalternate_keys = [\"workspace_id\"]";
const ONLY_KEY: &str = "key = \"id\"";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Route {
    Ts,
    Python,
}
const ROUTES: [Route; 2] = [Route::Ts, Route::Python];

#[derive(Clone, Copy)]
struct Setup<'a> {
    dialect: &'a str,
    roles: &'a str,
}
const POSTGRES: Setup<'_> = Setup {
    dialect: "postgres",
    roles: ROLES,
};
const SQLITE: Setup<'_> = Setup {
    dialect: "sqlite",
    roles: ROLES,
};

/// The states of the obligations with entry point `run`, including those
/// lifted from a helper. `guards` are the arguments the handler checks,
/// `helper` puts the statement into a function of its own.
fn states(
    route: Route,
    setup: Setup<'_>,
    guards: &[&str],
    statement: &str,
    params: &str,
    varargs: bool,
    helper: bool,
) -> Vec<TaskState> {
    // A literal with the other quotes, so that no statement needs an escape.
    let quote = if statement.contains('"') { '\'' } else { '"' };
    let sql = format!("{quote}{statement}{quote}");
    let call = if varargs {
        format!("queryv({sql}, {params})")
    } else {
        format!("query({sql}, [{params}])")
    };
    let (file, language, text) = match route {
        Route::Ts => {
            let checks: String = guards
                .iter()
                .map(|g| format!("  admin(u, {g});\n"))
                .collect();
            let (module, last) = if helper {
                (
                    format!("function write(id, x) {{\n  return {call};\n}}\n"),
                    "write(id, x)".to_owned(),
                )
            } else {
                (String::new(), call)
            };
            (
                "a.ts",
                Language::TypeScript,
                format!(
                    "import {{ admin }} from \"auth\";\nimport {{ query, queryv }} from \"db\";\n{module}export async function run(u, id, x) {{\n{checks}  return {last};\n}}\n"
                ),
            )
        }
        Route::Python => {
            let checks: String = guards
                .iter()
                .map(|g| format!("    admin(u, {g})\n"))
                .collect();
            let (module, last) = if helper {
                (
                    format!("def write(id, x):\n    return {call}\n\n"),
                    "write(id, x)".to_owned(),
                )
            } else {
                (String::new(), call)
            };
            (
                "a.py",
                Language::Python,
                format!(
                    "from auth import admin\nfrom db import query, queryv\n\n{module}def run(u, id, x):\n{checks}    return {last}\n"
                ),
            )
        }
    };
    let rules = POLICY
        .replace("FILE", file)
        .replace("DIALECT", setup.dialect)
        .replace("ROLES", setup.roles);
    let path = RepoPath::new(file).unwrap();
    let source = PolicySource::new(RepoPath::new("policy.toml").unwrap(), rules.as_str());
    let case = Snapshot::new(
        [(path.clone(), FileEntry::new(text.as_str(), language))].into(),
        Default::default(),
        Default::default(),
        source.clone(),
    );
    let report = match route {
        Route::Ts => cold::analyze(&case).expect("report"),
        Route::Python => {
            let parsed = policy::parse(&rules).expect("policy");
            let configuration = Snapshot::new(
                Default::default(),
                Default::default(),
                Default::default(),
                source,
            );
            let mut inputs = cold::analyze(&configuration).expect("configuration").inputs;
            inputs.snapshot = *case.digest();
            shared::report(Grammar::Python, &path, text.as_bytes(), &parsed, inputs)
                .expect("report")
        }
    };
    report
        .obligations
        .into_iter()
        .filter(|f| f.task.obligation.slice_root.qualified_symbol() == "run")
        .map(|f| f.task.state)
        .collect()
}

/// One statement on both routes and with both parameter forms.
#[track_caller]
fn check(setup: Setup<'_>, guards: &[&str], statement: &str, params: &str, want: TaskState) {
    for route in ROUTES {
        for varargs in [false, true] {
            assert_eq!(
                states(route, setup, guards, statement, params, varargs, false),
                std::slice::from_ref(&want),
                "{route:?} varargs={varargs} guards={guards:?}\n{}\n{statement}",
                setup.roles,
            );
        }
    }
}

/// Refused with the guard for the old row, and a finding without it.
#[track_caller]
fn moves(setup: Setup<'_>, statement: &str, params: &str) {
    check(setup, &["id"], statement, params, refused());
    check(setup, &[], statement, params, CANDIDATE);
}

const RENAME: &str = "UPDATE projects SET name = $2 WHERE id = $1";
const MOVE: &str = "UPDATE projects SET workspace_id = $2 WHERE id = $1";

#[test]
fn update_of_another_column_stays_proven() {
    check(POSTGRES, &["id"], RENAME, "id, x", PROOF);
    check(POSTGRES, &[], RENAME, "id, x", CANDIDATE);
}

#[test]
fn moved_row_is_not_proven() {
    check(POSTGRES, &["id"], MOVE, "id, x", refused());
    // The new owner is checked as well. The model does not read that yet.
    check(POSTGRES, &["id", "x"], MOVE, "id, x", refused());
}

#[test]
fn moved_row_without_its_guard_stays_a_finding() {
    check(POSTGRES, &[], MOVE, "id, x", CANDIDATE);
    check(POSTGRES, &["x"], MOVE, "id, x", CANDIDATE);
}

#[test]
fn move_of_all_rows_of_an_owner_is_not_proven() {
    let setup = Setup {
        roles: ALTERNATE,
        ..POSTGRES
    };
    let statement = "UPDATE projects SET workspace_id = $2 WHERE workspace_id = $1";
    moves(setup, statement, "id, x");
}

#[test]
fn insert_for_an_unchecked_owner_stays_a_finding() {
    let statement = "INSERT INTO projects (workspace_id, name) VALUES ($1, $2)";
    check(POSTGRES, &["id"], statement, "x, id", CANDIDATE);
    check(POSTGRES, &["id"], statement, "id, x", PROOF);
}

#[test]
fn assigned_key_alone_is_not_proven() {
    let setup = Setup {
        roles: ONLY_KEY,
        ..POSTGRES
    };
    moves(setup, "UPDATE projects SET id = $2 WHERE id = $1", "id, x");
    // The same value again is refused as well: no special case.
    moves(
        setup,
        "UPDATE projects SET id = $1, name = $2 WHERE id = $1",
        "id, x",
    );
}

#[test]
fn assigned_parent_key_alone_is_not_proven() {
    moves(POSTGRES, MOVE, "id, x");
    moves(
        POSTGRES,
        "UPDATE projects SET workspace_id = workspace_id, name = $2 WHERE id = $1",
        "id, x",
    );
}

#[test]
fn assigned_alternate_key_alone_is_not_proven() {
    let setup = Setup {
        roles: "key = \"id\"\nparent_key = \"workspace_id\"\nalternate_keys = [\"slug\", \"code\"]",
        ..POSTGRES
    };
    for column in ["slug", "code"] {
        let statement = format!("UPDATE projects SET {column} = $2 WHERE id = $1");
        moves(setup, &statement, "id, x");
    }
}

#[test]
fn assigned_key_is_seen_at_every_position() {
    for list in [
        "workspace_id = $2, name = 'a', size = 1",
        "name = 'a', workspace_id = $2, size = 1",
        "name = 'a', size = 1, workspace_id = $2",
    ] {
        let statement = format!("UPDATE projects SET {list} WHERE id = $1");
        moves(POSTGRES, &statement, "id, x");
    }
}

#[test]
fn every_new_value_counts() {
    for value in ["'w1'", "NULL", "7", "lower(name)", "coalesce($2, name)"] {
        let params = if value.contains("$2") { "id, x" } else { "id" };
        for end in ["", " RETURNING id"] {
            let statement =
                format!("UPDATE projects SET workspace_id = {value} WHERE id = $1{end}");
            moves(POSTGRES, &statement, params);
        }
    }
}

#[test]
fn column_names_ignore_ascii_case() {
    for column in ["Workspace_ID", "WORKSPACE_ID"] {
        let statement = format!("UPDATE projects SET {column} = ? WHERE id = ?");
        check(SQLITE, &["id"], &statement, "x, id", refused());
        check(SQLITE, &[], &statement, "x, id", CANDIDATE);
        let statement = format!("UPDATE projects SET {column} = $2 WHERE id = $1");
        moves(POSTGRES, &statement, "id, x");
    }
    let statement = "UPDATE projects SET workspace_id = ? WHERE id = ?";
    check(SQLITE, &["id"], statement, "x, id", refused());
    let statement = "UPDATE projects SET name = ? WHERE id = ?";
    check(SQLITE, &["id"], statement, "x, id", PROOF);
}

/// In SQLite these names write an `INTEGER PRIMARY KEY` too.
#[test]
fn sqlite_row_id_names_are_the_key() {
    for column in ["rowid", "_rowid_", "oid", "ROWID"] {
        let statement = format!("UPDATE projects SET {column} = ? WHERE id = ?");
        check(SQLITE, &["id"], &statement, "x, id", refused());
        check(SQLITE, &[], &statement, "x, id", CANDIDATE);
    }
    // PostgreSQL has no such alias.
    for column in ["rowid", "_rowid_", "oid"] {
        let statement = format!("UPDATE projects SET {column} = $2 WHERE id = $1");
        check(POSTGRES, &["id"], &statement, "id, x", PROOF);
    }
}

/// The policy names the key by a row id name. The UPDATE can then set it under the name of the
/// `INTEGER PRIMARY KEY` column, which the policy does not say, so every column may be it.
#[test]
fn sqlite_update_under_a_row_id_key_is_not_proven() {
    for key in ["rowid", "_rowid_", "oid", "ROWID"] {
        let roles = format!("key = \"{key}\"");
        let setup = Setup {
            roles: &roles,
            ..SQLITE
        };
        for set in ["doc_id = ?", "id = ?", "name = ?", "name = 'a', doc_id = ?"] {
            let statement = format!("UPDATE projects SET {set} WHERE {key} = ?");
            check(setup, &["id"], &statement, "x, id", refused());
            check(setup, &[], &statement, "x, id", CANDIDATE);
        }
        // Nothing is set here.
        for statement in ["DELETE FROM projects", "SELECT name FROM projects"] {
            let statement = format!("{statement} WHERE {key} = ?");
            check(setup, &["id"], &statement, "id", PROOF);
            check(setup, &[], &statement, "id", CANDIDATE);
        }
    }
}

/// The same for a row id name among the other keys, whichever key the statement selects by.
#[test]
fn sqlite_update_beside_a_row_id_name_is_not_proven() {
    for (roles, by) in [
        ("key = \"slug\"\nalternate_keys = [\"rowid\"]", "rowid"),
        ("key = \"slug\"\nalternate_keys = [\"rowid\"]", "slug"),
        (
            "key = \"slug\"\nalternate_keys = [\"code\", \"OID\"]",
            "slug",
        ),
        ("key = \"rowid\"\nalternate_keys = [\"slug\"]", "slug"),
        ("key = \"slug\"\nparent_key = \"_rowid_\"", "slug"),
    ] {
        let setup = Setup { roles, ..SQLITE };
        let statement = format!("UPDATE projects SET id = ? WHERE {by} = ?");
        check(setup, &["id"], &statement, "x, id", refused());
        check(setup, &[], &statement, "x, id", CANDIDATE);
    }
}

/// The way out: the policy names the `INTEGER PRIMARY KEY` column itself.
#[test]
fn sqlite_key_by_its_own_name_keeps_the_proof() {
    let setup = Setup {
        roles: "key = \"doc_id\"",
        ..SQLITE
    };
    let statement = "UPDATE projects SET name = ? WHERE doc_id = ?";
    check(setup, &["id"], statement, "x, id", PROOF);
    check(setup, &[], statement, "x, id", CANDIDATE);
    let statement = "UPDATE projects SET doc_id = ? WHERE doc_id = ?";
    check(setup, &["id"], statement, "x, id", refused());
    check(setup, &[], statement, "x, id", CANDIDATE);
}

/// In PostgreSQL these are ordinary column names.
#[test]
fn postgres_key_with_a_row_id_name_keeps_the_proof() {
    for key in ["rowid", "_rowid_", "oid"] {
        let roles = format!("key = \"{key}\"");
        let setup = Setup {
            roles: &roles,
            ..POSTGRES
        };
        let statement = format!("UPDATE projects SET name = $2 WHERE {key} = $1");
        check(setup, &["id"], &statement, "id, x", PROOF);
        let statement = format!("UPDATE projects SET {key} = $2 WHERE {key} = $1");
        check(setup, &["id"], &statement, "id, x", refused());
    }
}

#[test]
fn moved_row_in_a_helper_is_not_proven_at_the_caller() {
    for route in ROUTES {
        for varargs in [false, true] {
            let case = |statement, guards: &[&str]| {
                states(route, POSTGRES, guards, statement, "id, x", varargs, true)
            };
            assert_eq!(case(MOVE, &["id"]), [refused()], "{route:?} {varargs}");
            assert_eq!(case(MOVE, &[]), [CANDIDATE], "{route:?} {varargs}");
            assert_eq!(case(RENAME, &["id"]), [in_helper()], "{route:?} {varargs}");
            let direct = states(route, POSTGRES, &["id"], RENAME, "id, x", varargs, false);
            assert_eq!(direct, [PROOF], "{route:?} {varargs}");
        }
    }
}

#[test]
fn column_the_policy_does_not_name_stays_proven() {
    let setup = Setup {
        roles: ONLY_KEY,
        ..POSTGRES
    };
    check(setup, &["id"], MOVE, "id, x", PROOF);
    check(setup, &[], MOVE, "id, x", CANDIDATE);
}

#[test]
fn statements_that_only_read_the_column_stay_proven() {
    for (statement, params) in [
        (
            "DELETE FROM projects WHERE id = $1 AND workspace_id = $2",
            "id, x",
        ),
        ("SELECT workspace_id FROM projects WHERE id = $1", "id"),
        (
            "UPDATE projects SET name = workspace_id WHERE id = $1",
            "id",
        ),
        (
            "UPDATE projects SET name = $2 WHERE id = $1 AND workspace_id = 'w1' RETURNING workspace_id",
            "id, x",
        ),
    ] {
        check(POSTGRES, &["id"], statement, params, PROOF);
        check(POSTGRES, &[], statement, params, CANDIDATE);
    }
}

#[test]
fn forms_without_a_known_column_stay_unknown() {
    for statement in [
        "UPDATE projects SET (workspace_id, name) = ($2, $2) WHERE id = $1",
        "UPDATE projects SET \"workspace_id\" = $2 WHERE id = $1",
        "UPDATE projects SET projects.workspace_id = $2 WHERE id = $1",
        "UPDATE projects SET workspace_id = o.id FROM other o WHERE projects.id = $1 AND o.id = $2",
        "INSERT INTO projects (workspace_id, name) VALUES ($1, $2) ON CONFLICT (id) DO UPDATE SET workspace_id = $2",
        "WITH moved AS (UPDATE projects SET workspace_id = $2 WHERE id = $1 RETURNING id) SELECT id FROM moved",
    ] {
        check(POSTGRES, &["id"], statement, "id, x", refused());
    }
}
