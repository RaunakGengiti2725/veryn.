//! A statement can name a policy table in another case, or with or without its
//! schema. veryn does not know the schema, so it cannot tell whether that is
//! the same table: the call keeps an obligation, `Unknown([UnsupportedSql])`,
//! and is neither proven nor a finding. Inert inputs.
use veryn_core::{
    evidence::UnknownCause::{InterproceduralNotSupported, MayMutation, UnsupportedSql},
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

TABLES
[[sink]]
callee = { import = "db", name = "queryv" }
sql_arg = 0
params_from_arg = 1
dialect = "DIALECT"

TABLES"#;

/// One table block with an action for every kind of statement.
fn table(name: &str) -> String {
    table_for(
        name,
        "SELECT = \"write\", INSERT = \"write\", UPDATE = \"write\", DELETE = \"write\"",
    )
}

/// One table block with the given actions. The name is a quoted TOML key, so
/// that a schema stays part of it.
fn table_for(name: &str, actions: &str) -> String {
    // The policy accepts a parent key only beside an INSERT action.
    let parent = if actions.contains("INSERT") {
        "parent_key = \"workspace_id\"\n"
    } else {
        ""
    };
    format!("[sink.tables.\"{name}\"]\nkey = \"id\"\n{parent}action_for = {{ {actions} }}\n")
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Route {
    Ts,
    Python,
}
const ROUTES: [Route; 2] = [Route::Ts, Route::Python];

/// The function, the action and the state of every obligation in the file. `guards` are the arguments the handler checks,
/// `helper` puts the statement into a function of its own.
fn obligations(
    route: Route,
    tables: &str,
    guards: &[&str],
    statement: &str,
    params: &str,
    varargs: bool,
    helper: bool,
) -> Vec<(String, String, TaskState)> {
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
        .replace("DIALECT", "postgres")
        .replace("TABLES", tables);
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
        .map(|f| {
            let root = f.task.obligation.slice_root.qualified_symbol().to_owned();
            let action = f.task.obligation.stable_requirement.action;
            (root, action, f.task.state)
        })
        .collect()
}

/// [`obligations`] without the actions.
fn states(
    route: Route,
    tables: &str,
    guards: &[&str],
    statement: &str,
    params: &str,
    varargs: bool,
    helper: bool,
) -> Vec<(String, TaskState)> {
    obligations(route, tables, guards, statement, params, varargs, helper)
        .into_iter()
        .map(|(root, _, state)| (root, state))
        .collect()
}

/// One statement on both routes, with both parameter forms, in the handler and
/// in a helper. `want` and `in_helper` are the obligations of the two cases. A proof in
/// `in_helper` stands for a right statement: only a check and a statement that both stand
/// in the handler leave a proof, so there the answer is Unknown.
#[track_caller]
fn check(
    tables: &str,
    guards: &[&str],
    (statement, params): (&str, &str),
    want: &[(&str, TaskState)],
    in_helper: &[(&str, TaskState)],
) {
    for route in ROUTES {
        for varargs in [false, true] {
            for (helper, want) in [(false, want), (true, in_helper)] {
                let mut want = want.to_vec();
                for (_, state) in want.iter_mut().filter(|(_, s)| helper && *s == PROOF) {
                    *state = TaskState::Unknown(vec![MayMutation]);
                }
                // Python keeps the obligation of the helper beside the one
                // lifted to its caller; TypeScript replaces it.
                if helper && route == Route::Python && want.iter().any(|(f, _)| *f == "run") {
                    let own = TaskState::Unknown(vec![InterproceduralNotSupported]);
                    want.push(("write", own));
                }
                let found = states(route, tables, guards, statement, params, varargs, helper);
                let found: Vec<_> = found.iter().map(|(f, s)| (f.as_str(), s.clone())).collect();
                assert_eq!(
                    found, want,
                    "{route:?} varargs={varargs} helper={helper} guards={guards:?}\n{tables}\n{statement}",
                );
            }
        }
    }
}

/// Unknown with the guard and without it: never a proof, never a finding. A
/// helper keeps the obligation itself, since its statement is not lifted.
#[track_caller]
fn unclear(tables: &str, statement: &str, params: &str) {
    let own = TaskState::Unknown(vec![InterproceduralNotSupported, UnsupportedSql]);
    for guards in [&["id"][..], &[]] {
        check(
            tables,
            guards,
            (statement, params),
            &[("run", refused())],
            &[("write", own.clone())],
        );
    }
}

/// Judged by its guard.
#[track_caller]
fn judged(tables: &str, statement: &str, params: &str) {
    let want = [("run", PROOF)];
    check(tables, &["id"], (statement, params), &want, &want);
    let want = [("run", CANDIDATE)];
    check(tables, &[], (statement, params), &want, &want);
}

/// The guard is judged, but it does not cover all that the statement reads.
#[track_caller]
fn unproven(tables: &str, statement: &str, params: &str) {
    let want = [("run", refused())];
    check(tables, &["id"], (statement, params), &want, &want);
    let want = [("run", CANDIDATE)];
    check(tables, &[], (statement, params), &want, &want);
}

/// Not a statement on a policy table.
#[track_caller]
fn unrelated(tables: &str, statement: &str, params: &str) {
    check(tables, &["id"], (statement, params), &[], &[]);
    check(tables, &[], (statement, params), &[], &[]);
}

/// Every kind of statement on the table `name`.
fn statements(name: &str) -> [(String, &'static str); 4] {
    [
        (
            format!("UPDATE {name} SET name = $2 WHERE id = $1"),
            "id, x",
        ),
        (format!("DELETE FROM {name} WHERE id = $1"), "id"),
        (format!("SELECT name FROM {name} WHERE id = $1"), "id"),
        (
            format!("INSERT INTO {name} (workspace_id, name) VALUES ($1, $2)"),
            "id, x",
        ),
    ]
}

#[test]
fn exact_name_is_judged() {
    for name in ["projects", "public.projects"] {
        for (statement, params) in statements(name) {
            judged(&table(name), &statement, params);
        }
    }
}

#[test]
fn other_case_is_unknown() {
    for name in ["PROJECTS", "Projects"] {
        for (statement, params) in statements(name) {
            unclear(&table("projects"), &statement, params);
        }
    }
    unclear(
        &table("Projects"),
        "DELETE FROM projects WHERE id = $1",
        "id",
    );
    let upper = "UPDATE PROJECTS SET name = $2 WHERE ID = $1";
    unclear(&table("projects"), upper, "id, x");
}

#[test]
fn schema_on_one_side_only_is_unknown() {
    for name in ["public.projects", "app.public.projects", "Public.PROJECTS"] {
        for (statement, params) in statements(name) {
            unclear(&table("projects"), &statement, params);
        }
    }
    for (statement, params) in statements("projects") {
        unclear(&table("public.projects"), &statement, params);
    }
    let longer = "DELETE FROM app.public.projects WHERE id = $1";
    unclear(&table("public.projects"), longer, "id");
}

#[test]
fn other_schema_or_other_name_has_no_obligation() {
    for (policy, name) in [
        ("public.projects", "audit.projects"),
        ("projects", "old_projects"),
        ("old_projects", "projects"),
        ("projects", "projects.items"),
    ] {
        for (statement, params) in statements(name) {
            unrelated(&table(policy), &statement, params);
        }
    }
}

#[test]
fn exact_name_wins_over_another_spelling() {
    // Both orders: the other spelling sorts before and after the exact one.
    for other in ["Projects", "public.projects", "a.projects"] {
        let tables = format!("{}{}", table(other), table("projects"));
        for (statement, params) in statements("projects") {
            judged(&tables, &statement, params);
        }
    }
}

#[test]
fn exact_name_without_an_action_stays_without_an_obligation() {
    let tables = format!(
        "{}{}",
        table("public.projects"),
        table_for("projects", "SELECT = \"write\"")
    );
    unrelated(&tables, "DELETE FROM projects WHERE id = $1", "id");
}

#[test]
fn two_other_spellings_give_one_obligation() {
    let tables = format!("{}{}", table("a.projects"), table("b.projects"));
    unclear(&tables, "DELETE FROM projects WHERE id = $1", "id");
    // The first table has no action for this kind, the second has one.
    let tables = format!(
        "{}{}",
        table_for("a.projects", "SELECT = \"write\""),
        table("b.projects")
    );
    unclear(&tables, "DELETE FROM projects WHERE id = $1", "id");
}

/// The tables are taken in name order, whatever their order in the policy.
#[test]
fn first_other_spelling_gives_the_action() {
    let first = table_for("a.projects", "DELETE = \"write\"");
    let second = table_for("b.projects", "DELETE = \"read\"");
    let sql = "DELETE FROM projects WHERE id = $1";
    for tables in [format!("{first}{second}"), format!("{second}{first}")] {
        for route in ROUTES {
            assert_eq!(
                obligations(route, &tables, &["id"], sql, "id", false, false),
                [("run".to_owned(), "write".to_owned(), refused())],
                "{route:?}\n{tables}"
            );
        }
    }
}

#[test]
fn other_spelling_without_an_action_has_no_obligation() {
    let tables = table_for("projects", "SELECT = \"write\"");
    unrelated(&tables, "DELETE FROM PROJECTS WHERE id = $1", "id");
    unrelated(&tables, "DELETE FROM public.projects WHERE id = $1", "id");
}

#[test]
fn reference_table_under_another_spelling_is_unknown() {
    let tables = format!(
        "{}reference = {{ kinds = [\"SELECT\"], reason = \"public catalogue\" }}\n",
        table("projects")
    );
    // The exact name needs no guard.
    let exact = "SELECT name FROM projects WHERE id = $1";
    for route in ROUTES {
        assert_eq!(
            states(route, &tables, &[], exact, "id", false, false),
            [("run".to_owned(), PROOF)]
        );
    }
    unclear(&tables, "SELECT name FROM PROJECTS WHERE id = $1", "id");
    unclear(
        &tables,
        "SELECT name FROM public.projects WHERE id = $1",
        "id",
    );
}

#[test]
fn joined_table_under_another_spelling_is_unknown() {
    let join = |name: &str| {
        format!("SELECT o.name FROM other o JOIN {name} p ON p.id = o.id WHERE o.id = $1")
    };
    for (policy, name) in [
        ("projects", "projects"),
        ("projects", "public.projects"),
        ("projects", "PROJECTS"),
        ("projects", "public.PROJECTS"),
        // The last part alone is enough for a join, as before.
        ("public.projects", "audit.projects"),
    ] {
        unclear(&table(policy), &join(name), "id");
    }
    unrelated(&table("projects"), &join("old_projects"), "id");
}

/// The primary table is guarded, so only the joined table can keep the read
/// from being proven.
#[test]
fn join_beside_a_guarded_table_ignores_case() {
    let join = |name: &str| {
        format!("SELECT i.name FROM items i JOIN {name} s ON s.a = i.a WHERE i.id = $1")
    };
    let undeclared = format!("{}{}", table("items"), table("shares"));
    let declared = format!(
        "{undeclared}reference = {{ kinds = [\"SELECT\"], reason = \"public catalogue\" }}\n"
    );
    // Without the join the guard counts. A table outside the policy is not taken
    // for `shares`: a missing guard is still found.
    judged(&undeclared, "SELECT name FROM items WHERE id = $1", "id");
    unproven(&undeclared, &join("others"), "id");
    unproven(&undeclared, &join("old_shares"), "id");
    for name in [
        "shares",
        "SHARES",
        "Shares",
        "public.shares",
        "public.SHARES",
    ] {
        unclear(&undeclared, &join(name), "id");
    }
    // Only the exact name counts as the declared one.
    for route in ROUTES {
        for varargs in [false, true] {
            assert_eq!(
                states(
                    route,
                    &declared,
                    &["id"],
                    &join("shares"),
                    "id",
                    varargs,
                    false
                ),
                [("run".to_owned(), PROOF)]
            );
        }
    }
    for name in ["SHARES", "Shares", "public.shares", "public.SHARES"] {
        unclear(&declared, &join(name), "id");
    }
    // The policy writes the name in capitals, the statement does not.
    let capitals = format!("{}{}", table("items"), table("SHARES"));
    unclear(&capitals, &join("shares"), "id");
    // A quoted name with a dot in it is compared like the written parts.
    let schema = format!("{}{}", table("items"), table("public.shares"));
    for name in [r#""public.shares""#, r#""public.SHARES""#, "audit.shares"] {
        unclear(&schema, &join(name), "id");
    }
    // Every join is looked at, not only the first.
    unclear(
        &undeclared,
        "SELECT i.name FROM items i JOIN others o ON o.a = i.a JOIN SHARES s ON s.a = i.a WHERE i.id = $1",
        "id",
    );
}
