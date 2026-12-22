//! SELECT with joins, through the public cold report. The key binds only from
//! a top-level WHERE equality qualified by the primary table; joined tables
//! are readable but never keyed. Only a joined table that the policy declares
//! `reference` leaves a proof; every other one keeps the site Unknown.
use veryn_core::{
    evidence::UnknownCause::{UnboundResource, UnsupportedSql},
    id::RepoPath,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{
        ResolvedClass::{EstablishedUnderModel, StaticCandidate},
        TaskState::{self, Resolved, Unknown},
    },
};
use veryn_lang::sql::{self, Dialect};
use veryn_verify::cold;

const POLICY: &str = r#"schema_version = 0

[[entrypoint]]
match = { file = "src/main.ts", export = "read" }
principal = "param:0"

[[guard]]
callee = { import = "./auth", name = "requirePublisher" }
kind = "throws"
establishes = { pred = "Publisher", args = ["arg:0", "arg:1"] }

[[implies]]
from = "Publisher(p, r)"
to = "Allowed(p, 'read', r)"

[[sink]]
callee = { import = "./db", name = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"

[sink.tables.documents]
key = "id"
action_for = { SELECT = "read" }
"#;

const SHARES: &str = r#"
[sink.tables.shares]
key = "id"
action_for = { SELECT = "read" }
"#;

const USERS: &str = r#"
[sink.tables.users]
key = "id"
action_for = { SELECT = "read" }
reference = { kinds = ["SELECT"], reason = "names are public" }
"#;

const JOIN_BODY: &str = "SELECT d.title FROM documents d JOIN users u ON u.id = d.owner_id";
const PROOF: TaskState = Resolved(EstablishedUnderModel);
const CANDIDATE: TaskState = Resolved(StaticCandidate);

fn unbound() -> TaskState {
    Unknown(vec![UnboundResource])
}

fn unsupported() -> TaskState {
    Unknown(vec![UnsupportedSql])
}

/// The state of the single obligation of `read`, which calls the guard on
/// `docId` and then runs `text` with `params`. Every case must keep exactly
/// one obligation at the call site: none vanish and none duplicate.
fn state(policy: &str, text: &str, params: &str) -> TaskState {
    let source = format!(
        r#"import {{ requirePublisher }} from "./auth";
import {{ query }} from "./db";
export async function read(user, docId, otherId, slug) {{
  requirePublisher(user, docId);
  await query("{text}", {params});
}}"#
    );
    let snapshot = Snapshot::new(
        [(
            RepoPath::new("src/main.ts").unwrap(),
            FileEntry::new(source.clone(), Language::TypeScript),
        )]
        .into(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), policy),
    );
    let report = cold::analyze(&snapshot).unwrap();
    let [finding] = report.obligations.as_slice() else {
        panic!(
            "expected exactly one obligation, found {}: {source}",
            report.obligations.len()
        )
    };
    // The source has one call, so the single obligation is that call site.
    assert_eq!(finding.task.obligation.site.ordinal(), 0, "{source}");
    finding.task.state.clone()
}

fn check(policy: &str, text: &str, params: &str, expected: TaskState) {
    assert_eq!(state(policy, text, params), expected, "{text}");
}

/// The key binds and the guard covers it. That is a proof only when the policy
/// declares the joined `users` too: the guard says nothing about its rows.
#[track_caller]
fn binds(policy: &str, text: &str) {
    check(policy, text, "[docId]", unsupported());
    check(&format!("{policy}{USERS}"), text, "[docId]", PROOF);
}

#[test]
fn join_key_on_primary_alias_binds() {
    binds(POLICY, &format!("{JOIN_BODY} WHERE d.id = $1"));
}

#[test]
fn join_key_on_primary_table_name_binds() {
    binds(
        POLICY,
        "SELECT documents.title FROM documents JOIN users ON users.id = documents.owner_id WHERE documents.id = $1",
    );
}

#[test]
fn inner_and_left_join_bind_like_join() {
    for join in ["INNER JOIN", "LEFT JOIN", "LEFT OUTER JOIN"] {
        binds(
            POLICY,
            &format!(
                "SELECT d.title FROM documents d {join} users u ON u.id = d.owner_id WHERE d.id = $1"
            ),
        );
    }
}

#[test]
fn key_only_on_joined_alias_is_missing_key() {
    check(
        POLICY,
        &format!("{JOIN_BODY} WHERE u.id = $1"),
        "[docId]",
        unbound(),
    );
    // Equal through the join is still not the primary key.
    check(
        POLICY,
        &format!("{JOIN_BODY} WHERE d.id = u.id AND u.id = $1"),
        "[docId]",
        unbound(),
    );
}

#[test]
fn bare_key_under_join_never_binds() {
    check(
        POLICY,
        &format!("{JOIN_BODY} WHERE id = $1"),
        "[docId]",
        unbound(),
    );
}

#[test]
fn on_clause_equality_never_binds() {
    for join in ["JOIN", "LEFT JOIN"] {
        check(
            POLICY,
            &format!(
                "SELECT d.title FROM documents d {join} users u ON d.id = $1 AND u.id = d.owner_id"
            ),
            "[docId]",
            unbound(),
        );
    }
}

#[test]
fn other_join_kinds_stay_unsupported() {
    let cases = [
        // Parsed by Postgres, then refused by the join rules.
        (
            "SELECT d.title FROM documents d RIGHT JOIN users u ON u.id = d.owner_id WHERE d.id = $1",
            sql::Error::UnsupportedSql,
        ),
        (
            "SELECT d.title FROM documents d RIGHT OUTER JOIN users u ON u.id = d.owner_id WHERE d.id = $1",
            sql::Error::UnsupportedSql,
        ),
        (
            "SELECT d.title FROM documents d FULL JOIN users u ON u.id = d.owner_id WHERE d.id = $1",
            sql::Error::UnsupportedSql,
        ),
        (
            "SELECT d.title FROM documents d CROSS JOIN users u WHERE d.id = $1",
            sql::Error::UnsupportedSql,
        ),
        (
            "SELECT d.title FROM documents d NATURAL JOIN users u WHERE d.id = $1",
            sql::Error::UnsupportedSql,
        ),
        (
            "SELECT d.title FROM documents d JOIN users u USING (owner_id) WHERE d.id = $1",
            sql::Error::UnsupportedSql,
        ),
        (
            "SELECT d.title FROM documents d, users u WHERE u.id = d.owner_id AND d.id = $1",
            sql::Error::UnsupportedSql,
        ),
        (
            "SELECT d.title FROM documents d JOIN (SELECT id FROM users) s ON s.id = d.owner_id WHERE d.id = $1",
            sql::Error::UnsupportedSql,
        ),
        (
            "SELECT d.title FROM documents d JOIN LATERAL (SELECT id FROM users) s ON s.id = d.owner_id WHERE d.id = $1",
            sql::Error::UnsupportedSql,
        ),
        // The parser accepts a JOIN without a constraint; it is refused by
        // the join rules, not as a syntax error.
        (
            "SELECT d.title FROM documents d JOIN users u WHERE d.id = $1",
            sql::Error::UnsupportedSql,
        ),
        // Two relations reachable by the same name.
        (
            "SELECT d.title FROM documents d JOIN users d ON d.id = d.owner_id WHERE d.id = $1",
            sql::Error::UnsupportedSql,
        ),
        (
            "SELECT documents.title FROM documents JOIN other.documents ON other.documents.id = documents.id WHERE documents.id = $1",
            sql::Error::UnsupportedSql,
        ),
    ];
    for (text, error) in cases {
        let parsed = sql::parse(Dialect::Postgres, text);
        let found = parsed.and_then(|p| sql::extract(&p, "id"));
        assert_eq!(found, Err(error), "{text}");
        check(POLICY, text, "[docId]", unsupported());
    }
}

#[test]
fn update_delete_with_join_stay_unsupported() {
    for text in [
        "UPDATE documents d SET title = $2 FROM users u WHERE u.id = d.owner_id AND d.id = $1",
        "DELETE FROM documents d USING users u WHERE u.id = d.owner_id AND d.id = $1",
    ] {
        assert_eq!(
            sql::parse(Dialect::Postgres, text).err(),
            Some(sql::Error::UnsupportedSql),
            "{text}"
        );
        let policy = POLICY.replace(
            "action_for = { SELECT = \"read\" }",
            "action_for = { SELECT = \"read\", UPDATE = \"read\", DELETE = \"read\" }",
        );
        check(&policy, text, "[docId, otherId]", unsupported());
    }
}

#[test]
fn unmapped_primary_with_policy_join_stays_unknown() {
    // `state` asserts exactly one obligation at the call site.
    check(
        POLICY,
        "SELECT a.note FROM audit_log a JOIN documents d ON d.id = a.doc_id WHERE a.id = $1",
        "[docId]",
        unsupported(),
    );
    // Schema-qualified joins of a policy table fail closed.
    check(
        POLICY,
        "SELECT a.note FROM audit_log a JOIN public.documents d ON d.id = a.doc_id WHERE a.id = $1",
        "[docId]",
        unsupported(),
    );
}

#[test]
fn joined_policy_table_stays_unknown() {
    let policy = format!("{POLICY}{SHARES}");
    for text in [
        "SELECT d.title FROM documents d JOIN shares s ON s.doc_id = d.id WHERE d.id = $1",
        "SELECT a.title FROM documents a JOIN documents b ON b.parent_id = a.id WHERE a.id = $1",
        "SELECT d.title FROM documents d JOIN public.documents p ON p.id = d.id WHERE d.id = $1",
    ] {
        check(&policy, text, "[docId]", unsupported());
    }
}

#[test]
fn join_wrong_row_is_candidate() {
    check(
        POLICY,
        &format!("{JOIN_BODY} WHERE d.id = $1"),
        "[otherId]",
        CANDIDATE,
    );
}

/// Every SQL text of the tests above, with the guard on `docId`: each keeps
/// exactly one obligation at the call site (`state` asserts it), and none
/// resolves except the admitted join shapes onto a declared table.
#[test]
fn every_join_case_keeps_its_obligation() {
    let policy = format!("{POLICY}{SHARES}");
    let texts = [
        format!("{JOIN_BODY} WHERE d.id = $1"),
        "SELECT documents.title FROM documents JOIN users ON users.id = documents.owner_id WHERE documents.id = $1".to_owned(),
        "SELECT d.title FROM documents d INNER JOIN users u ON u.id = d.owner_id WHERE d.id = $1".to_owned(),
        "SELECT d.title FROM documents d LEFT JOIN users u ON u.id = d.owner_id WHERE d.id = $1".to_owned(),
        format!("{JOIN_BODY} WHERE u.id = $1"),
        format!("{JOIN_BODY} WHERE id = $1"),
        "SELECT d.title FROM documents d JOIN users u ON d.id = $1 AND u.id = d.owner_id".to_owned(),
        "SELECT d.title FROM documents d RIGHT JOIN users u ON u.id = d.owner_id WHERE d.id = $1".to_owned(),
        "SELECT d.title FROM documents d FULL JOIN users u ON u.id = d.owner_id WHERE d.id = $1".to_owned(),
        "SELECT d.title FROM documents d CROSS JOIN users u WHERE d.id = $1".to_owned(),
        "SELECT d.title FROM documents d NATURAL JOIN users u WHERE d.id = $1".to_owned(),
        "SELECT d.title FROM documents d JOIN users u USING (owner_id) WHERE d.id = $1".to_owned(),
        "SELECT d.title FROM documents d, users u WHERE d.id = $1".to_owned(),
        "SELECT d.title FROM documents d JOIN LATERAL (SELECT id FROM users) s ON true WHERE d.id = $1".to_owned(),
        "UPDATE documents d SET title = $2 FROM users u WHERE u.id = d.owner_id AND d.id = $1".to_owned(),
        "DELETE FROM documents d USING users u WHERE u.id = d.owner_id AND d.id = $1".to_owned(),
        "SELECT a.note FROM audit_log a JOIN documents d ON d.id = a.doc_id WHERE a.id = $1".to_owned(),
        "SELECT d.title FROM documents d JOIN shares s ON s.doc_id = d.id WHERE d.id = $1".to_owned(),
        "SELECT a.title FROM documents a JOIN documents b ON b.parent_id = a.id WHERE a.id = $1".to_owned(),
    ];
    let proofs = |policy: &str| {
        let proven = |text: &&String| {
            let params = if text.contains("$2") {
                "[docId, otherId]"
            } else {
                "[docId]"
            };
            state(policy, text, params) == PROOF
        };
        texts.iter().filter(proven).count()
    };
    assert_eq!(proofs(&policy), 0);
    // Only the JOIN, no-alias JOIN, INNER JOIN and LEFT JOIN shapes prove.
    // The shares join and the self-join stay Unknown under this policy too.
    assert_eq!(proofs(&format!("{policy}{USERS}")), 4);
}

#[test]
fn join_alternate_key_binds_only_on_primary() {
    let policy = POLICY.replace(
        "key = \"id\"\n",
        "key = \"id\"\nalternate_keys = [\"slug\"]\n",
    );
    // The guard covers `docId`, which is passed as the slug value here.
    for filter in ["u.slug = $1", "slug = $1"] {
        check(
            &policy,
            &format!("{JOIN_BODY} WHERE {filter}"),
            "[docId]",
            unbound(),
        );
    }
    binds(&policy, &format!("{JOIN_BODY} WHERE d.slug = $1"));
    check(
        &policy,
        &format!("{JOIN_BODY} WHERE d.slug = $1"),
        "[slug]",
        CANDIDATE,
    );
}
