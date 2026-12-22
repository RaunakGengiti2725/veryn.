//! A listed SQL function counts as the built-in only with a number of arguments
//! that the built-in takes. With another number it is a function of the database
//! or the application, which the guard does not cover, so a guarded statement
//! is `Unknown([UnsupportedSql])` and an unguarded one stays a candidate. All
//! SQL here is inert synthetic text.
use veryn_core::{
    evidence::UnknownCause::UnsupportedSql,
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

[sink.tables.projects]
key = "id"
parent_key = "workspace_id"
action_for = { SELECT = "write", INSERT = "write", UPDATE = "write", DELETE = "write" }

[[sink]]
callee = { import = "db", name = "queryv" }
sql_arg = 0
params_from_arg = 1
dialect = "DIALECT"

[sink.tables.projects]
key = "id"
parent_key = "workspace_id"
action_for = { SELECT = "write", INSERT = "write", UPDATE = "write", DELETE = "write" }
"#;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Route {
    Ts,
    Tsx,
    Js,
    Python,
}
const ROUTES: [Route; 4] = [Route::Ts, Route::Tsx, Route::Js, Route::Python];

const DIALECTS: [&str; 2] = ["postgres", "sqlite"];

/// The states of the obligations with entry point `run`. `guards` are the
/// arguments the handler checks.
fn states(
    declared: &str,
    route: Route,
    dialect: &str,
    guards: &[&str],
    statement: &str,
    params: &str,
    varargs: bool,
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
        Route::Ts | Route::Tsx | Route::Js => {
            let (file, language) = match route {
                Route::Tsx => ("a.tsx", Language::TypeScript),
                Route::Js => ("a.js", Language::JavaScript),
                _ => ("a.ts", Language::TypeScript),
            };
            let checks: String = guards
                .iter()
                .map(|g| format!("  admin(u, {g});\n"))
                .collect();
            (
                file,
                language,
                format!(
                    "import {{ admin }} from \"auth\";\nimport {{ query, queryv }} from \"db\";\nexport async function run(u, id, x) {{\n{checks}  return {call};\n}}\n"
                ),
            )
        }
        Route::Python => {
            let checks: String = guards
                .iter()
                .map(|g| format!("    admin(u, {g})\n"))
                .collect();
            (
                "a.py",
                Language::Python,
                format!(
                    "from auth import admin\nfrom db import query, queryv\n\ndef run(u, id, x):\n{checks}    return {call}\n"
                ),
            )
        }
    };
    let rules = declared.replace("FILE", file).replace("DIALECT", dialect);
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
        Route::Tsx | Route::Js | Route::Python => {
            let grammar = match route {
                Route::Tsx => Grammar::Tsx,
                Route::Js => Grammar::Javascript,
                _ => Grammar::Python,
            };
            let parsed = policy::parse(&rules).expect("policy");
            let configuration = Snapshot::new(
                Default::default(),
                Default::default(),
                Default::default(),
                source,
            );
            let mut inputs = cold::analyze(&configuration).expect("configuration").inputs;
            inputs.snapshot = *case.digest();
            shared::report(grammar, &path, text.as_bytes(), &parsed, inputs).expect("report")
        }
    };
    report
        .obligations
        .into_iter()
        .filter(|f| f.task.obligation.slice_root.qualified_symbol() == "run")
        .map(|f| f.task.state)
        .collect()
}

/// The states of `SELECT call`, with and without the guard, in every language and with
/// both parameter forms.
#[track_caller]
fn check(dialect: &str, call: &str, guarded: &TaskState) {
    let mark = if dialect == "sqlite" { "?" } else { "$1" };
    for statement in [
        format!("SELECT {call} FROM projects WHERE id = {mark}"),
        format!("UPDATE projects SET name = {call} WHERE id = {mark}"),
        format!("DELETE FROM projects WHERE id = {mark} AND size = {call}"),
    ] {
        for route in ROUTES {
            for varargs in [false, true] {
                for (guards, want) in [(&["id"][..], guarded), (&[], &CANDIDATE)] {
                    assert_eq!(
                        states(POLICY, route, dialect, guards, &statement, "id", varargs),
                        std::slice::from_ref(want),
                        "{route:?} {dialect} varargs={varargs} guards={guards:?}\n{statement}",
                    );
                }
            }
        }
    }
}

#[test]
fn a_built_in_with_its_number_of_arguments_keeps_the_proof() {
    for dialect in DIALECTS {
        for call in [
            "abs(size)",
            "coalesce(name, 'a')",
            "coalesce(name, 'a', 'b')",
            "concat(name)",
            "concat(name, 'a', 'b')",
            "length(name)",
            "lower(name)",
            "nullif(size, 1)",
            "round(size)",
            "round(size, 1)",
            "upper(name)",
        ] {
            check(dialect, call, &PROOF);
        }
    }
    check("postgres", "coalesce(name)", &PROOF);
    check("sqlite", "max(size, 1)", &PROOF);
    check("sqlite", "min(size, 1)", &PROOF);
}

#[test]
fn another_number_of_arguments_is_no_built_in() {
    for dialect in DIALECTS {
        for call in [
            "abs()",
            "abs(size, 1)",
            "avg(size, 1)",
            "ceil()",
            "coalesce()",
            "concat()",
            "count(size, 1)",
            "floor()",
            "length(name, 1)",
            "lower()",
            "lower(name, 1)",
            "max()",
            "min()",
            "nullif(size)",
            "nullif(size, 1, 2)",
            "round()",
            "round(size, 1, 2)",
            "sum(size, 1)",
            "upper()",
            "upper(name, 1)",
        ] {
            check(dialect, call, &refused());
        }
    }
    check("postgres", "max(size, 1)", &refused());
    check("postgres", "min(size, 1)", &refused());
    check("sqlite", "coalesce(name)", &refused());
}
