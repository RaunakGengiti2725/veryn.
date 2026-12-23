//! A SELECT from a policy table that joins tables the policy declares
//! `reference`. The primary table's own key and guard decide, and a proof also
//! carries the declared-reference assumption. Every other join of a policy
//! table stays `Unknown([UnsupportedSql])`. Inert inputs.
use std::collections::BTreeSet;
use veryn_core::{
    evidence::{
        AssumptionId, EvidenceBody,
        UnknownCause::{MayMutation, UnboundResource, UnsupportedSql},
    },
    id::RepoPath,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{
        ResolvedClass::{EstablishedUnderModel, StaticCandidate},
        TaskState, VerificationTask,
    },
};
use veryn_lang::{sql, universal::Grammar};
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

fn unbound() -> TaskState {
    TaskState::Unknown(vec![UnboundResource])
}

/// `query` takes its parameters as an array, `queryv` as trailing arguments.
const RULES: &str = r#"schema_version = 0

[[entrypoint]]
match = { file = "FILE", export = "run" }
principal = "param:0"

[[guard]]
callee = { import = "auth", name = "admin" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }

[[implies]]
from = "Admin(p, r)"
to = "Allowed(p, 'read', r)"
"#;

/// `users` is in no policy. `notes` has no SELECT action.
const TABLES: &str = r#"
[[sink]]
callee = { import = "db", name = "NAME" }
sql_arg = 0
PARAMS = 1
dialect = "postgres"

[sink.tables.items]
key = "id"
action_for = { SELECT = "read", UPDATE = "read" }
ITEMS

[sink.tables.kinds]
key = "id"
action_for = { SELECT = "read" }
REFERENCE

[sink.tables."lab.colors"]
key = "id"
action_for = { SELECT = "read" }
REFERENCE

[sink.tables.shares]
key = "id"
action_for = { SELECT = "read" }

[sink.tables.notes]
key = "id"
action_for = { UPDATE = "read" }
EXTRA
"#;

const REFERENCE: &str = r#"reference = { kinds = ["SELECT"], reason = "public catalogue" }"#;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Declared {
    /// No table is declared `reference`.
    Nothing,
    /// `kinds` and `lab.colors` are.
    Catalogues,
    /// `kinds`, `lab.colors` and the primary table `items` are.
    ItemsToo,
    /// As `Catalogues`, beside a second table whose last name is `colors`.
    TwoColors,
    /// As `Catalogues`, beside a `reference` table and an undeclared one, both
    /// with a name of 63 bytes.
    LongName,
    /// As `LongName`, under the SQLite dialect.
    LongNameSqlite,
}
use Declared::{Catalogues, ItemsToo, LongName, LongNameSqlite, Nothing, TwoColors};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Route {
    Ts,
    Python,
}

/// Both languages, each with both parameter forms.
const FORMS: [(Route, bool); 4] = [
    (Route::Ts, false),
    (Route::Ts, true),
    (Route::Python, false),
    (Route::Python, true),
];

fn rules(declared: Declared, file: &str) -> String {
    let reference = if declared == Nothing { "" } else { REFERENCE };
    let items = if declared == ItemsToo { REFERENCE } else { "" };
    let extra = match declared {
        TwoColors => {
            "\n[sink.tables.\"old.colors\"]\nkey = \"id\"\naction_for = { SELECT = \"read\" }\n"
                .into()
        }
        LongName | LongNameSqlite => format!(
            "\n[sink.tables.{}]\nkey = \"id\"\naction_for = {{ SELECT = \"read\" }}\n{REFERENCE}\n\n[sink.tables.{}]\nkey = \"id\"\naction_for = {{ SELECT = \"read\" }}\n",
            "a".repeat(63),
            "b".repeat(63)
        ),
        _ => String::new(),
    };
    let dialect = if declared == LongNameSqlite {
        "sqlite"
    } else {
        "postgres"
    };
    let sinks: String = [("query", "params_arg"), ("queryv", "params_from_arg")]
        .iter()
        .map(|(name, form)| {
            TABLES
                .replace("NAME", name)
                .replace("PARAMS", form)
                .replace("ITEMS", items)
                .replace("REFERENCE", reference)
                .replace("EXTRA", &extra)
                .replace("postgres", dialect)
        })
        .collect();
    format!("{RULES}{sinks}").replace("FILE", file)
}

/// Every obligation of a handler `run(u, id, x)` that checks `guards` and then
/// runs `statement`, or calls a helper that runs it.
fn tasks(
    (route, varargs): (Route, bool),
    declared: Declared,
    guards: &[&str],
    statement: &str,
    params: &str,
    helper: bool,
) -> Vec<VerificationTask> {
    let quote = if statement.contains('"') { '\'' } else { '"' };
    let text = format!("{quote}{statement}{quote}");
    let call = match (varargs, params.is_empty()) {
        (true, true) => format!("queryv({text})"),
        (true, false) => format!("queryv({text}, {params})"),
        (false, _) => format!("query({text}, [{params}])"),
    };
    let (module, last) = match (helper, route) {
        (false, _) => (String::new(), call),
        (true, Route::Ts) => (
            format!("function load(id, x) {{\n  return {call};\n}}\n"),
            "load(id, x)".to_owned(),
        ),
        (true, Route::Python) => (
            format!("def load(id, x):\n    return {call}\n\n"),
            "load(id, x)".to_owned(),
        ),
    };
    let checks = |indent: &str, end: &str| -> String {
        guards
            .iter()
            .map(|g| format!("{indent}admin(u, {g}){end}\n"))
            .collect()
    };
    let (file, language, text) = match route {
        Route::Ts => (
            "a.ts",
            Language::TypeScript,
            format!(
                "import {{ admin }} from \"auth\";\nimport {{ query, queryv }} from \"db\";\n{module}export async function run(u, id, x) {{\n{}  return {last};\n}}\n",
                checks("  ", ";")
            ),
        ),
        Route::Python => (
            "a.py",
            Language::Python,
            format!(
                "from auth import admin\nfrom db import query, queryv\n\n{module}def run(u, id, x):\n{}    return {last}\n",
                checks("    ", "")
            ),
        ),
    };
    let rules = rules(declared, file);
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
    report.obligations.into_iter().map(|f| f.task).collect()
}

/// The single obligation of a statement in the handler itself.
#[track_caller]
fn one(
    form: (Route, bool),
    declared: Declared,
    guards: &[&str],
    statement: &str,
    params: &str,
) -> VerificationTask {
    let mut all = tasks(form, declared, guards, statement, params, false);
    assert_eq!(all.len(), 1, "{form:?} {declared:?}: {statement}");
    let task = all.pop().unwrap();
    // A statement the parser refuses names no table, so it has no action.
    let dialect = if declared == LongNameSqlite {
        sql::Dialect::Sqlite
    } else {
        sql::Dialect::Postgres
    };
    let parsed = sql::parse(dialect, statement);
    let action = if parsed.is_ok() { "read" } else { "?" };
    assert_eq!(
        task.obligation.stable_requirement.action, action,
        "{statement}"
    );
    task
}

fn evidence(task: &VerificationTask) -> &EvidenceBody {
    let mut log = task.ledger.evidence_log();
    let body = log.next().expect("evidence").body();
    assert!(log.next().is_none());
    body
}

fn binding(task: &VerificationTask) -> &str {
    &task.obligation.stable_requirement.resource_binding
}

fn guard_proof() -> BTreeSet<AssumptionId> {
    AssumptionId::GUARD_PROOF.into_iter().collect()
}

fn with_reference() -> BTreeSet<AssumptionId> {
    let mut all = guard_proof();
    all.insert(AssumptionId::DeclaredReferenceTable);
    all
}

/// The state in both languages and parameter forms, guarded on `id`, with the
/// assumptions each state has to carry.
#[track_caller]
fn check(declared: Declared, statement: &str, want: TaskState) {
    for form in FORMS {
        let task = one(form, declared, &["id"], statement, "id");
        assert_eq!(task.state, want, "{form:?} {declared:?}: {statement}");
        if want == PROOF {
            assert_eq!(
                evidence(&task).assumptions,
                with_reference(),
                "{form:?}: {statement}"
            );
            assert!(!evidence(&task).fact_origins.is_empty(), "{statement}");
        } else {
            assert!(evidence(&task).assumptions.is_empty(), "{statement}");
        }
    }
}

const KEYED: &str = "SELECT i.name FROM items i WHERE i.id = $1";
const JOIN: &str =
    "SELECT i.name, k.label FROM items i JOIN kinds k ON k.id = i.kind_id WHERE i.id = $1";

#[test]
fn ref_join_primary_key_and_assumptions() {
    for form in FORMS {
        let control = one(form, Catalogues, &["id"], KEYED, "id");
        assert_eq!(control.state, PROOF, "{form:?}");
        assert_eq!(evidence(&control).assumptions, guard_proof());

        for join in ["JOIN", "INNER JOIN", "LEFT JOIN"] {
            let text = JOIN.replace("JOIN", join);
            let task = one(form, Catalogues, &["id"], &text, "id");
            assert_eq!(task.state, PROOF, "{form:?}: {text}");
            assert_eq!(binding(&task), "sql-key:items.id<-$1");
            assert_eq!(binding(&task), binding(&control));
            assert_eq!(evidence(&task).assumptions, with_reference());
            let guards = |task: &VerificationTask| -> Vec<_> {
                let origins = &evidence(task).fact_origins;
                origins.iter().map(|origin| origin.at.clone()).collect()
            };
            assert!(!guards(&task).is_empty());
            assert_eq!(guards(&task), guards(&control), "the same guard decides");

            // Repeated evaluations agree, evidence identities included.
            let again = one(form, Catalogues, &["id"], &text, "id");
            assert_eq!(format!("{task:?}"), format!("{again:?}"));

            // The policy twin without the declaration.
            let twin = one(form, Nothing, &["id"], &text, "id");
            assert_eq!(twin.state, refused(), "{form:?}: {text}");
            assert_eq!(binding(&twin), "sql-unbound");

            // A joined table outside the policy is not declared either.
            let text = text.replace("kinds", "users");
            let other = one(form, Catalogues, &["id"], &text, "id");
            assert_eq!(other.state, refused(), "{form:?}: {text}");
            assert_eq!(binding(&other), binding(&control));
        }
    }
}

/// The second table has no action for SELECT (`notes`) or is not in the policy
/// (`users`). The guard covers the row of `items` only, so the read is not
/// proven. What the key alone decides stays: a finding and a missing key.
#[test]
fn undeclared_second_table_is_never_proven() {
    for name in ["notes", "users", "NOTES", "public.notes", "public.users"] {
        for join in ["JOIN", "INNER JOIN", "LEFT JOIN"] {
            let text = JOIN.replace("JOIN kinds", &format!("{join} {name}"));
            assert!(text.contains(&format!("{join} {name} k ON")), "{text}");
            for declared in [Nothing, Catalogues] {
                check(declared, &text, refused());
                check(declared, &text.replace("i.id =", "k.id ="), unbound());
            }
            for form in FORMS {
                for guards in [&["x"][..], &[]] {
                    let task = one(form, Catalogues, guards, &text, "id");
                    assert_eq!(task.state, CANDIDATE, "{form:?} {guards:?}: {text}");
                    assert_eq!(binding(&task), "sql-key:items.id<-$1");
                }
                // The statement in a helper, answered at its caller.
                let states = |guards: &[&str], text: &str| -> Vec<_> {
                    tasks(form, Catalogues, guards, text, "id", true)
                        .into_iter()
                        .map(|task| task.state)
                        .collect()
                };
                let keyed = states(&["id"], KEYED);
                assert!(keyed.contains(&in_helper()), "{form:?}: {keyed:?}");
                let joined = states(&["id"], &text);
                assert!(joined.contains(&refused()), "{form:?}: {text}");
                assert!(!joined.contains(&PROOF), "{form:?}: {text}");
                assert!(!joined.contains(&in_helper()), "{form:?}: {text}");
                let direct = one(form, Catalogues, &["id"], KEYED, "id").state;
                assert_eq!(direct, PROOF, "{form:?}");
                assert_eq!(states(&[], &text), states(&[], KEYED), "{form:?}: {text}");
            }
        }
    }
}

#[test]
fn ref_join_primary_still_checked() {
    for form in FORMS {
        // The wrong row, and no guard at all.
        for guards in [&["x"][..], &[]] {
            for text in [KEYED, JOIN] {
                let task = one(form, Catalogues, guards, text, "id");
                assert_eq!(task.state, CANDIDATE, "{form:?} {guards:?}: {text}");
                assert_eq!(binding(&task), "sql-key:items.id<-$1");
                assert!(evidence(&task).assumptions.is_empty());
                assert!(evidence(&task).path_witness.is_some());
            }
            let twin = one(form, Nothing, guards, JOIN, "id");
            assert_eq!(twin.state, refused(), "{form:?} {guards:?}");
        }
    }
}

#[test]
fn ref_join_key_provenance() {
    let from = "SELECT i.name FROM items i";
    let bare = "SELECT items.name FROM items JOIN kinds ON kinds.id = items.kind_id";
    let on = "k ON k.id = i.kind_id";
    for (text, want) in [
        (format!("{from} JOIN kinds {on} WHERE i.id = $1"), PROOF),
        (format!("{bare} WHERE items.id = $1"), PROOF),
        // A key of the joined table only, with and without aliases.
        (format!("{from} JOIN kinds {on} WHERE k.id = $1"), unbound()),
        (format!("{bare} WHERE kinds.id = $1"), unbound()),
        (
            format!("{from} JOIN kinds {on} WHERE i.id = k.id AND k.id = $1"),
            unbound(),
        ),
        // A key that names no table.
        (format!("{from} JOIN kinds {on} WHERE id = $1"), unbound()),
        // An equality that only decides what is joined.
        (
            format!("{from} JOIN kinds k ON i.id = $1 AND k.id = i.kind_id"),
            unbound(),
        ),
        (
            format!("{from} LEFT JOIN kinds k ON i.id = $1 AND k.id = i.kind_id"),
            unbound(),
        ),
        (
            format!("{from} JOIN kinds k USING (id) WHERE i.id = $1"),
            refused(),
        ),
        (
            format!("{from} RIGHT JOIN kinds {on} WHERE i.id = $1"),
            refused(),
        ),
        (
            format!("{from} FULL JOIN kinds {on} WHERE i.id = $1"),
            refused(),
        ),
        (
            format!("{from} CROSS JOIN kinds k WHERE i.id = $1"),
            refused(),
        ),
        (
            format!("{from} NATURAL JOIN kinds k WHERE i.id = $1"),
            refused(),
        ),
    ] {
        check(Catalogues, &text, want.clone());
        for form in FORMS {
            // Without the declaration nothing is proven.
            let twin = one(form, Nothing, &["id"], &text, "id");
            assert_eq!(twin.state, refused(), "{form:?}: {text}");
            // A table outside the policy gives the same answer, but no proof.
            let other = text.replace("kinds", "users");
            let task = one(form, Catalogues, &["id"], &other, "id");
            let want = if want == PROOF {
                refused()
            } else {
                want.clone()
            };
            assert_eq!(task.state, want, "{form:?}: {other}");
        }
    }
}

#[test]
fn ref_join_of_the_primary_with_itself() {
    let text = "SELECT i.name FROM items i JOIN items p ON p.id = i.parent_id WHERE i.id = $1";
    check(Catalogues, text, refused());
    check(ItemsToo, text, PROOF);
    check(
        ItemsToo,
        &text.replace("WHERE i.id", "WHERE p.id"),
        unbound(),
    );
}

#[test]
fn ref_join_preserves_obligation() {
    for primary in ["audit_log", "notes"] {
        let text = format!(
            "SELECT a.note FROM {primary} a JOIN kinds k ON k.id = a.kind_id WHERE a.id = $1"
        );
        check(Catalogues, &text, refused());
        check(Nothing, &text, refused());
    }
    // A reference table as the primary: the join takes it off the plain read,
    // so it needs its own key.
    let text =
        "SELECT k.label FROM kinds k JOIN lab.colors c ON c.id = k.color_id WHERE k.slug = $1";
    check(Catalogues, text, unbound());
    check(Nothing, text, refused());
    check(Catalogues, &text.replace("k.slug", "k.id"), PROOF);
}

#[test]
fn ref_join_all_tables() {
    let read = |joins: &[&str]| {
        let joins: String = joins
            .iter()
            .enumerate()
            .map(|(n, table)| format!(" JOIN {table} j{n} ON j{n}.id = i.ref{n}"))
            .collect();
        format!("SELECT i.name FROM items i{joins} WHERE i.id = $1")
    };
    let both = |declared, a: &str, b: &str, want: TaskState| {
        check(declared, &read(&[a, b]), want.clone());
        check(declared, &read(&[b, a]), want);
    };
    both(Catalogues, "kinds", "lab.colors", PROOF);
    both(Catalogues, "kinds", "users", refused());
    both(Catalogues, "kinds", "kinds", PROOF);
    // One joined policy table that is not declared.
    both(Catalogues, "kinds", "shares", refused());
    both(Catalogues, "kinds", "items", refused());
    both(Catalogues, "kinds", "notes", refused());
    // A name that fits a policy table only by case or by its last part.
    for name in [
        "Shares",
        "\"SHARES\"",
        "public.shares",
        "public.Shares",
        "Kinds",
        "public.kinds",
        "colors",
        "LAB.colors",
    ] {
        both(Catalogues, "kinds", name, refused());
    }
    // The same for a single join that today's comparison finds.
    for name in ["public.kinds", "colors", "old.colors", "\"lab.colors\""] {
        check(Catalogues, &read(&[name]), refused());
    }
    // An exact name whose last part also names another policy table.
    check(Catalogues, &read(&["lab.colors"]), PROOF);
    for name in ["lab.colors", "old.colors", "colors"] {
        check(TwoColors, &read(&[name]), refused());
    }
}

#[test]
fn ref_join_limits() {
    for form in FORMS {
        // A wrong number of parameters gives the answer of the read alone.
        for params in ["id, x", ""] {
            let control = one(form, Catalogues, &["id"], KEYED, params);
            let task = one(form, Catalogues, &["id"], JOIN, params);
            assert!(matches!(control.state, TaskState::Unknown(_)), "{form:?}");
            // Trailing arguments that are missing altogether leave no values
            // to check, so the join keeps the answer it has undeclared.
            let expected = if form.1 && params.is_empty() {
                let undeclared = one(form, Nothing, &["id"], JOIN, params).state;
                assert_eq!(
                    undeclared,
                    TaskState::Unknown(vec![UnboundResource, UnsupportedSql])
                );
                undeclared
            } else {
                control.state
            };
            assert_eq!(task.state, expected, "{form:?} [{params}]");
        }
        // A statement in a helper keeps the answer it has undeclared.
        let states = |declared, text| -> Vec<_> {
            tasks(form, declared, &["id"], text, "id", true)
                .into_iter()
                .map(|task| task.state)
                .collect()
        };
        let keyed = states(Catalogues, KEYED);
        assert!(keyed.contains(&in_helper()), "{form:?}: {keyed:?}");
        let direct = one(form, Catalogues, &["id"], KEYED, "id").state;
        assert_eq!(direct, PROOF, "{form:?}");
        let joined = states(Catalogues, JOIN);
        assert!(!joined.is_empty() && !joined.contains(&PROOF), "{form:?}");
        assert_eq!(joined, states(Nothing, JOIN), "{form:?}");
    }
    let from = "FROM items i JOIN kinds k ON k.id = i.kind_id WHERE i.id = $1";
    for text in [
        // A row lock, and code that the guard does not cover.
        format!("SELECT i.name {from} FOR UPDATE"),
        format!("SELECT i.name, secret(k.id) {from}"),
        format!("SELECT i.name::my_domain {from}"),
        "SELECT i.name FROM items i JOIN kinds k ON k.id = secret(i.id) WHERE i.id = $1".into(),
        // Not a SELECT.
        "UPDATE items i SET name = 'n' FROM kinds k WHERE k.id = i.kind_id AND i.id = $1".into(),
    ] {
        check(Catalogues, &text, refused());
        check(Nothing, &text, refused());
    }
    // Listed calls and casts stay provable.
    check(
        Catalogues,
        &format!("SELECT lower(i.name), k.label::text {from}"),
        PROOF,
    );
    // A plain read of a reference table rests on its declaration alone.
    for form in FORMS {
        let task = one(form, Catalogues, &[], "SELECT label FROM kinds", "");
        if form.1 {
            // No trailing argument at all: the parameter values are unknown.
            assert_eq!(task.state, unbound(), "{form:?}");
            assert_eq!(binding(&task), "sql-unbound");
            assert!(evidence(&task).assumptions.is_empty());
            continue;
        }
        assert_eq!(task.state, PROOF, "{form:?}");
        assert_eq!(binding(&task), "sql-reference:kinds");
        assert_eq!(
            evidence(&task).assumptions,
            BTreeSet::from([AssumptionId::DeclaredReferenceTable])
        );
        assert!(evidence(&task).fact_origins.is_empty());
    }
}

/// Unquoted names that differ only by letter case are one name, so no
/// qualifier of such a statement says which table it means.
#[test]
fn ref_join_visible_name_collision() {
    for text in [
        "SELECT i.name FROM items i JOIN kinds I ON I.id = i.kind_id WHERE i.id = $1",
        "SELECT I.name FROM items I JOIN kinds i ON i.id = I.kind_id WHERE I.id = $1",
        "SELECT i.name FROM items i LEFT JOIN kinds I ON I.id = i.kind_id WHERE i.id = $1",
        "SELECT i.name FROM items i JOIN kinds i ON i.id = i.kind_id WHERE i.id = $1",
        "SELECT items.name FROM items JOIN kinds ITEMS ON ITEMS.id = items.kind_id WHERE items.id = $1",
        "SELECT i.name FROM items i JOIN kinds k ON k.id = i.kind_id JOIN lab.colors K ON K.id = i.color_id WHERE i.id = $1",
        "SELECT i.name FROM items i JOIN lab.colors K ON K.id = i.color_id JOIN kinds k ON k.id = i.kind_id WHERE i.id = $1",
        "SELECT i.name FROM items i JOIN kinds k ON k.id = i.kind_id JOIN lab.colors I ON I.id = i.color_id WHERE i.id = $1",
        "SELECT colors.name FROM lab.colors JOIN kinds COLORS ON COLORS.id = colors.kind_id WHERE colors.id = $1",
        "SELECT i.name FROM items i JOIN lab.colors ON lab.colors.id = i.color_id JOIN kinds COLORS ON COLORS.id = i.kind_id WHERE i.id = $1",
    ] {
        check(Catalogues, text, refused());
        check(Nothing, text, refused());
    }
    // The same reads under names that differ.
    for text in [
        JOIN,
        "SELECT i.name FROM items i JOIN kinds K ON K.id = i.kind_id WHERE i.id = $1",
        "SELECT I.name FROM items I JOIN kinds k ON k.id = I.kind_id WHERE I.id = $1",
        "SELECT i.name FROM items i JOIN kinds k ON k.id = i.kind_id JOIN lab.colors C ON C.id = i.color_id WHERE i.id = $1",
        "SELECT colors.name FROM lab.colors JOIN kinds K ON K.id = colors.kind_id WHERE colors.id = $1",
        "SELECT i.name FROM items i JOIN lab.colors ON lab.colors.id = i.color_id JOIN kinds K ON K.id = i.kind_id WHERE i.id = $1",
    ] {
        check(Catalogues, text, PROOF);
        check(Nothing, text, refused());
        for form in FORMS {
            let task = one(form, Catalogues, &[], text, "id");
            assert_eq!(task.state, CANDIDATE, "{form:?}: {text}");
        }
    }
}

/// PostgreSQL cuts a name after 63 bytes. A longer name in a join can be the
/// name of another relation, so the statement is refused.
#[test]
fn ref_join_identifier_bound() {
    let long = "a".repeat(63);
    let short = "a".repeat(62);
    let undeclared = "b".repeat(63);
    let join = |primary: &str, table: &str, joined: &str| {
        format!(
            "SELECT {primary}.name FROM items {primary} JOIN {table} {joined} ON {joined}.id = {primary}.kind_id WHERE {primary}.id = $1"
        )
    };
    let refused_names = [
        // One visible name after the cut.
        join(&format!("{long}x"), "kinds", &format!("{long}y")),
        join("i", "kinds", &format!("{long}y")),
        // PostgreSQL reads the policy table of 63 bytes here.
        join("i", &format!("{long}x"), "k"),
        join("i", &format!("{long}x.kinds"), "k"),
        // Undeclared: refused under its own name and under the longer one.
        join("i", &undeclared, "k"),
        join("i", &format!("{undeclared}x"), "k"),
        // Outside ASCII.
        join("\u{e9}", "kinds", "\u{c9}"),
        join("i", "kind\u{e9}", "k"),
    ];
    for text in &refused_names {
        check(LongName, text, refused());
    }
    let proven = [
        join(&format!("{short}x"), "kinds", &format!("{short}y")),
        join("i", &long, "k"),
        join("i", "kinds", "k"),
    ];
    for text in &proven {
        check(LongName, text, PROOF);
        check(LongNameSqlite, &text.replace("$1", "?"), PROOF);
    }
    // SQLite keeps the whole name.
    let whole = join(&format!("{long}x"), "kinds", &format!("{long}y"));
    check(LongNameSqlite, &whole.replace("$1", "?"), PROOF);
    // Without a join the length of a name does not matter.
    let alone = format!("SELECT {long}x.name FROM items {long}x WHERE {long}x.id = $1");
    for form in FORMS {
        let task = one(form, LongName, &["id"], &alone, "id");
        assert_eq!(task.state, PROOF, "{form:?}");
        assert_eq!(evidence(&task).assumptions, guard_proof(), "{form:?}");
    }
}
