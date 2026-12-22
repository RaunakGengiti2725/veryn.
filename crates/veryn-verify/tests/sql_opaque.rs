//! A keyed SQL statement that calls a function, or casts to a type, outside
//! the built-in lists can run user-defined code that reads other rows. A
//! guard on the key does not cover that code, so a proof becomes
//! `Unknown([UnsupportedSql])`. Candidates and every other result are kept.
use veryn_core::{
    evidence::UnknownCause::{MayMutation, UnsupportedConstruct, UnsupportedSql},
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

fn opaque() -> TaskState {
    TaskState::Unknown(vec![UnsupportedSql])
}

/// `query` takes its parameters as an array, `queryv` as trailing arguments.
const POLICY: &str = r#"schema_version = 0

[[entrypoint]]
match = { file = "a.ts", export = "lookup" }
principal = "param:0"

[[guard]]
callee = { import = "auth", name = "admin" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }

[[implies]]
from = "Admin(p, r)"
to = "Allowed(p, 'read', r)"

[[implies]]
from = "Admin(p, r)"
to = "Allowed(p, 'write', r)"

[[sink]]
callee = { import = "db", name = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"

[sink.tables.profiles]
key = "user_id"
parent_key = "user_id"
action_for = { SELECT = "read", INSERT = "write", UPDATE = "write", DELETE = "write" }

[[sink]]
callee = { import = "db", name = "queryv" }
sql_arg = 0
params_from_arg = 1
dialect = "postgres"

[sink.tables.profiles]
key = "user_id"
parent_key = "user_id"
action_for = { SELECT = "read", INSERT = "write", UPDATE = "write", DELETE = "write" }
"#;

#[derive(Clone, Copy, Debug)]
enum Route {
    Ts,
    /// JavaScript on the shared route.
    Js,
}

/// The states of the obligations with entry point `lookup`, including those
/// lifted from a helper. `module` holds helper functions.
fn states(route: Route, module: &str, body: &str) -> Vec<TaskState> {
    let text = format!(
        "import {{ admin }} from \"auth\";\nimport {{ query, queryv }} from \"db\";\n{module}\nexport async function lookup(u, id, x) {{\n  {body}\n}}\n"
    );
    let (file, language) = match route {
        Route::Ts => ("a.ts", Language::TypeScript),
        Route::Js => ("a.js", Language::JavaScript),
    };
    let rules = POLICY.replace("a.ts", file);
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
        Route::Js => {
            let parsed = policy::parse(&rules).expect("policy");
            let configuration = Snapshot::new(
                Default::default(),
                Default::default(),
                Default::default(),
                source,
            );
            let mut inputs = cold::analyze(&configuration).expect("configuration").inputs;
            inputs.snapshot = *case.digest();
            shared::report(Grammar::Javascript, &path, text.as_bytes(), &parsed, inputs)
                .expect("report")
        }
    };
    report
        .obligations
        .into_iter()
        .filter(|f| f.task.obligation.slice_root.qualified_symbol() == "lookup")
        .map(|f| f.task.state)
        .collect()
}

#[track_caller]
fn check(route: Route, module: &str, body: &str, expected: TaskState) {
    assert_eq!(
        states(route, module, body),
        [expected],
        "{route:?}\n{module}\n{body}"
    );
}

const GUARD: &str = "admin(u, id);\n  ";

/// The call with the statement's one or two parameters, as an array or as
/// trailing arguments.
fn call(sql: &str, varargs: bool) -> String {
    let params = if sql.contains("$2") { "id, x" } else { "id" };
    if varargs {
        format!("return queryv(\"{sql}\", {params});")
    } else {
        format!("return query(\"{sql}\", [{params}]);")
    }
}

/// Statements with `F(..)` for the function under test.
const STATEMENTS: [&str; 10] = [
    "SELECT F($2) FROM profiles WHERE user_id = $1",
    "SELECT name FROM profiles WHERE user_id = $1 AND F(name) = $2",
    "SELECT name FROM profiles WHERE user_id = $1 ORDER BY F(name)",
    "INSERT INTO profiles (user_id, name) VALUES ($1, F($2))",
    "UPDATE profiles SET name = F($2) WHERE user_id = $1",
    "UPDATE profiles SET name = 'a' WHERE user_id = $1 AND F(name) = $2",
    "DELETE FROM profiles WHERE user_id = $1 AND F(name) = $2",
    "UPDATE profiles SET name = 'a' WHERE user_id = $1 RETURNING F($2)",
    "DELETE FROM profiles WHERE user_id = $1 RETURNING F($2)",
    "INSERT INTO profiles (user_id, name) VALUES ($1, 'a') RETURNING F($2)",
];

#[test]
fn unlisted_function_is_not_proven() {
    for statement in STATEMENTS {
        for varargs in [false, true] {
            for name in ["owner_secret", "app.lower", "\\\"lower\\\""] {
                let body = call(&statement.replace("F(", &format!("{name}(")), varargs);
                check(Route::Ts, "", &format!("{GUARD}{body}"), opaque());
            }
        }
    }
}

#[test]
fn unguarded_unlisted_function_stays_a_candidate() {
    for statement in STATEMENTS {
        for varargs in [false, true] {
            let body = call(&statement.replace("F(", "owner_secret("), varargs);
            check(Route::Ts, "", &body, CANDIDATE);
        }
    }
}

#[test]
fn listed_function_still_proves() {
    for statement in STATEMENTS {
        for varargs in [false, true] {
            let body = call(&statement.replace("F(", "lower("), varargs);
            check(Route::Ts, "", &format!("{GUARD}{body}"), PROOF);
        }
    }
}

#[test]
fn row_lock_keeps_its_verdict() {
    for (name, expected) in [("lower", PROOF), ("owner_secret", opaque())] {
        let sql = format!("SELECT {name}(name) FROM profiles WHERE user_id = $1 FOR UPDATE");
        check(
            Route::Ts,
            "",
            &format!("{GUARD}{}", call(&sql, false)),
            expected,
        );
    }
    let sql = "SELECT name FROM profiles WHERE user_id = $1 FOR UPDATE";
    for varargs in [false, true] {
        check(
            Route::Ts,
            "",
            &format!("{GUARD}{}", call(sql, varargs)),
            PROOF,
        );
        check(Route::Ts, "", &call(sql, varargs), CANDIDATE);
    }
}

#[test]
fn cast_to_an_unlisted_type_is_not_proven() {
    for (cast, expected) in [
        ("$2::secret_kind", opaque()),
        ("CAST($2 AS secret_kind)", opaque()),
        ("$2::text", PROOF),
        ("CAST($2 AS uuid)", PROOF),
    ] {
        for sql in [
            format!("SELECT name FROM profiles WHERE user_id = $1 AND name = {cast}"),
            format!("UPDATE profiles SET name = {cast} WHERE user_id = $1"),
        ] {
            let body = call(&sql, false);
            check(Route::Ts, "", &format!("{GUARD}{body}"), expected.clone());
            check(Route::Ts, "", &body, CANDIDATE);
        }
    }
}

#[test]
fn function_in_a_join_condition_is_not_proven() {
    // `users` is not in the policy, so the join alone already refuses the proof.
    // `sql_ref_join.rs` has the same calls beside a declared table.
    for (name, expected) in [("owner_secret", opaque()), ("lower", opaque())] {
        let sql = format!(
            "SELECT p.name FROM profiles p JOIN users q ON {name}(q.name) = p.name WHERE p.user_id = $1"
        );
        check(
            Route::Ts,
            "",
            &format!("{GUARD}{}", call(&sql, false)),
            expected,
        );
    }
}

/// `load` holds the statement and receives the key and the second value.
fn helper(name: &str, varargs: bool) -> String {
    let sql = format!("SELECT {name}($2) FROM profiles WHERE user_id = $1");
    format!("function load(id, x) {{\n  {}\n}}\n", call(&sql, varargs))
}

fn helper_case(
    route: Route,
    name: &str,
    varargs: bool,
    hops: bool,
    guarded: bool,
) -> Vec<TaskState> {
    let mut module = helper(name, varargs);
    let entry = if hops {
        module.push_str("function outer(id, x) {\n  return load(id, x);\n}\n");
        "outer"
    } else {
        "load"
    };
    let guard = if guarded { GUARD } else { "" };
    states(route, &module, &format!("{guard}return {entry}(id, x);"))
}

#[test]
fn helper_statement_is_not_proven_at_the_caller() {
    for varargs in [false, true] {
        let case = |name, guarded| helper_case(Route::Ts, name, varargs, false, guarded);
        assert_eq!(case("owner_secret", true), [opaque()], "{varargs}");
        assert_eq!(case("owner_secret", false), [CANDIDATE], "{varargs}");
        assert_eq!(case("lower", true), [in_helper()], "{varargs}");
        let listed = call("SELECT lower($2) FROM profiles WHERE user_id = $1", varargs);
        check(Route::Ts, "", &format!("{GUARD}{listed}"), PROOF);
    }
}

#[test]
fn helper_chain_statement_is_not_proven_at_the_caller() {
    let case = |name, guarded| helper_case(Route::Ts, name, false, true, guarded);
    assert_eq!(case("owner_secret", true), [opaque()]);
    assert_eq!(case("owner_secret", false), [CANDIDATE]);
    assert_eq!(case("lower", true), [in_helper()]);
}

#[test]
fn shared_route_matches() {
    for statement in &STATEMENTS[..5] {
        let unlisted = call(&statement.replace("F(", "owner_secret("), false);
        let listed = call(&statement.replace("F(", "lower("), false);
        check(Route::Js, "", &format!("{GUARD}{unlisted}"), opaque());
        check(Route::Js, "", &unlisted, CANDIDATE);
        check(Route::Js, "", &format!("{GUARD}{listed}"), PROOF);
    }
}

/// The shared route refuses the helper before the SQL check, so a guarded
/// caller is Unknown for a listed function too.
#[test]
fn shared_route_helper_is_refused_before_the_sql_check() {
    let case = |name, guarded| helper_case(Route::Js, name, false, false, guarded);
    let rows = [
        case("owner_secret", true),
        case("owner_secret", false),
        case("lower", true),
    ];
    let refused = TaskState::Unknown(vec![UnsupportedConstruct]);
    assert_eq!(rows, [[refused.clone()], [CANDIDATE], [refused]]);
}
