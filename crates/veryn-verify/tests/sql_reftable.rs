//! Declared reference tables: a SELECT of a table the policy declares
//! `reference` resolves under the declared-reference assumption alone, and
//! nothing else changes.
use std::{collections::BTreeSet, fs, path::Path};
use veryn_core::{
    evidence::{
        AssumptionId, EvidenceBody,
        UnknownCause::{UnboundResource, UnsupportedSql},
    },
    id::RepoPath,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{
        ResolvedClass::{EstablishedUnderModel, StaticCandidate},
        TaskState::{Resolved, Unknown},
        VerificationTask,
    },
};
use veryn_verify::{cold, policy};

const REF: &str = "reference = { kinds = [\"SELECT\"], reason = \"public catalogue\" }";
const ALT: &str = "alternate_keys = [\"handle\"]";

/// The policy with `ref_items` declared reference when `reference` is set,
/// and `profiles.handle` declared an alternate key when `alt` is set.
fn policy_text(reference: bool, alt: bool) -> String {
    format!(
        r#"schema_version = 0

[[entrypoint]]
match = {{ file = "src/main.ts", export = "lookup" }}
principal = "param:0"

[[guard]]
callee = {{ import = "./auth", name = "admin" }}
kind = "throws"
establishes = {{ pred = "Admin", args = ["arg:0", "arg:1"] }}

[[implies]]
from = "Admin(p, r)"
to = "Allowed(p, 'read', r)"

[[implies]]
from = "Admin(p, r)"
to = "Allowed(p, 'update', r)"

[[sink]]
callee = {{ import = "./db", name = "query" }}
sql_arg = 0
params_arg = 1
dialect = "postgres"

[sink.tables.ref_items]
key = "id"
action_for = {{ SELECT = "read", UPDATE = "update" }}
{}

[sink.tables.owned_records]
key = "owner_id"
action_for = {{ SELECT = "read" }}

[sink.tables.profiles]
key = "user_id"
action_for = {{ SELECT = "read" }}
{}
"#,
        if reference { REF } else { "" },
        if alt { ALT } else { "" },
    )
}

fn source(body: &str) -> String {
    format!(
        r#"import {{ admin }} from "./auth";
import {{ query }} from "./db";
export async function lookup(u, slug, id, xs, sql) {{
  {body}
}}"#
    )
}

fn tasks(policy: &str, body: &str) -> Vec<VerificationTask> {
    let snapshot = Snapshot::new(
        [(
            RepoPath::new("src/main.ts").unwrap(),
            FileEntry::new(source(body), Language::TypeScript),
        )]
        .into(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), policy),
    );
    cold::analyze(&snapshot)
        .unwrap()
        .obligations
        .into_iter()
        .map(|finding| finding.task)
        .collect()
}

/// The single task at the call site (test 11 for every caller).
fn one(policy: &str, body: &str) -> VerificationTask {
    let mut all = tasks(policy, body);
    assert_eq!(all.len(), 1, "expected exactly one obligation for {body}");
    all.pop().unwrap()
}

fn item(task: &VerificationTask) -> &EvidenceBody {
    let mut log = task.ledger.evidence_log();
    let body = log.next().unwrap().body();
    assert!(log.next().is_none());
    body
}

fn has_a5(task: &VerificationTask) -> bool {
    task.ledger.evidence_log().any(|item| {
        item.body()
            .assumptions
            .contains(&AssumptionId::DeclaredReferenceTable)
    })
}

/// The declared and undeclared verdicts for one body.
fn twins(body: &str) -> (VerificationTask, VerificationTask) {
    (
        one(&policy_text(true, false), body),
        one(&policy_text(false, false), body),
    )
}

fn assert_reference_eum(task: &VerificationTask, table: &str) {
    let binding = format!("sql-reference:{table}");
    assert_eq!(task.state, Resolved(EstablishedUnderModel));
    let body = item(task);
    assert_eq!(
        body.assumptions,
        BTreeSet::from([AssumptionId::DeclaredReferenceTable])
    );
    assert!(body.fact_origins.is_empty());
    assert!(body.path_witness.is_none());
    assert!(body.near_misses.is_empty());
    assert!(body.unknown_causes.is_empty());
    assert_eq!(task.obligation.stable_requirement.resource_binding, binding);
    assert_eq!(task.obligation.stable_requirement.action, "read");
    assert_eq!(task.requirement.resource.as_deref(), Some(binding.as_str()));
    assert_eq!(task.requirement.principal.as_deref(), Some("param:0"));
    assert_eq!(task.requirement.action, "read");
    assert!(task.requirement.candidates.is_empty());
}

fn assert_same(declared: &VerificationTask, undeclared: &VerificationTask, body: &str) {
    assert_eq!(declared.state, undeclared.state, "{body}");
    assert_eq!(
        declared.obligation.stable_requirement, undeclared.obligation.stable_requirement,
        "{body}"
    );
    assert_eq!(
        item(declared).unknown_causes,
        item(undeclared).unknown_causes,
        "{body}"
    );
    assert_ne!(declared.state, Resolved(EstablishedUnderModel), "{body}");
    assert!(!has_a5(declared), "{body}");
}

const BY_SLUG: &str = r#"await query("SELECT id FROM ref_items WHERE slug = $1", [slug]);"#;

#[test]
fn reftable_undeclared_stays_unbound() {
    let task = one(&policy_text(false, false), BY_SLUG);
    assert_eq!(task.state, Unknown(vec![UnboundResource]));
    assert_eq!(
        task.obligation.stable_requirement.resource_binding,
        "sql-unbound"
    );
    assert!(!has_a5(&task));
}

#[test]
fn reftable_declared_select_by_slug_is_eum_a5() {
    assert_reference_eum(&one(&policy_text(true, false), BY_SLUG), "ref_items");
}

#[test]
fn reftable_whole_table_select_is_eum_a5() {
    let body = r#"await query("SELECT id, name FROM ref_items", []);"#;
    assert_reference_eum(&one(&policy_text(true, false), body), "ref_items");
}

#[test]
fn reftable_unguarded_keyed_select() {
    let body = r#"await query("SELECT name FROM ref_items WHERE id = $1", [id]);"#;
    let (declared, undeclared) = twins(body);
    assert_reference_eum(&declared, "ref_items");
    assert_eq!(undeclared.state, Resolved(StaticCandidate));
    assert!(!has_a5(&undeclared));
}

#[test]
fn reftable_update_stays_keyed() {
    let body = r#"await query("UPDATE ref_items SET name = $1 WHERE id = $2", [slug, id]);"#;
    let (declared, undeclared) = twins(body);
    assert_eq!(undeclared.state, Resolved(StaticCandidate));
    assert_eq!(declared.state, undeclared.state);
    assert_eq!(
        declared.obligation.stable_requirement,
        undeclared.obligation.stable_requirement
    );
    assert!(!has_a5(&declared));
}

#[test]
fn reftable_owned_negatives_never_eum() {
    let declared = policy_text(true, false);
    for body in [
        r#"await query("SELECT * FROM owned_records WHERE subject_tag = $1", [slug]);"#,
        r#"await query("SELECT id FROM owned_records WHERE id = $1", [id]);"#,
        r#"await query("SELECT user_id FROM profiles WHERE handle = $1 AND user_id <> $2", [slug, id]);"#,
    ] {
        let task = one(&declared, body);
        assert_eq!(task.state, Unknown(vec![UnboundResource]), "{body}");
        assert!(!has_a5(&task), "{body}");
    }
    let body = r#"await query("SELECT user_id FROM profiles WHERE handle = $1 AND user_id <> $2", [slug, id]);"#;
    let task = one(&policy_text(true, true), body);
    assert_ne!(task.state, Resolved(EstablishedUnderModel));
    assert_eq!(task.state, Resolved(StaticCandidate));
    assert!(!has_a5(&task));
}

#[test]
fn reftable_requires_clean_causes() {
    for body in [
        r#"await query?.("SELECT id FROM ref_items WHERE slug = $1", [slug]);"#,
        r#"await query("SELECT id FROM ref_items WHERE slug = $1", ...xs);"#,
        r#"await query(sql, [slug]);"#,
        r#"await query("SELECT id FROM ref_items WHERE slug = $1", [slug, id]);"#,
    ] {
        let (declared, undeclared) = twins(body);
        assert_same(&declared, &undeclared, body);
    }
}

#[test]
fn reftable_unsupported_shape_stays_unknown() {
    let limit_all = r#"await query("SELECT id FROM ref_items WHERE slug = $1 LIMIT ALL", [slug]);"#;
    let (declared, undeclared) = twins(limit_all);
    assert_eq!(undeclared.state, Unknown(vec![UnsupportedSql]));
    assert_same(&declared, &undeclared, limit_all);
    // A join onto a table the policy does not map still reads the reference
    // table through a join, so it takes the keyed path like its twin.
    let unmapped_join = r#"await query("SELECT r.id FROM ref_items r JOIN catalogue c ON c.id = r.cat_id WHERE r.slug = $1", [slug]);"#;
    let (declared, undeclared) = twins(unmapped_join);
    assert_same(&declared, &undeclared, unmapped_join);
    for body in [
        r#"await query("SELECT r.id FROM ref_items r JOIN owned_records o ON o.owner_id = r.id WHERE r.slug = $1", [slug]);"#,
        r#"await query("SELECT x.id FROM catalogue x JOIN ref_items r ON r.id = x.ref_id WHERE x.id = $1", [id]);"#,
    ] {
        let (declared, undeclared) = twins(body);
        assert!(
            matches!(&undeclared.state, Unknown(causes) if causes.contains(&UnsupportedSql)),
            "{body}"
        );
        assert_same(&declared, &undeclared, body);
    }
}

#[test]
fn reftable_function_calls_stay_keyed() {
    for (sql, params) in [
        ("SELECT owner_secret($1) FROM ref_items", "[slug]"),
        (
            "SELECT id FROM ref_items WHERE slug = owner_secret($1)",
            "[slug]",
        ),
        (
            "SELECT id FROM ref_items ORDER BY owner_secret($1)",
            "[slug]",
        ),
        ("SELECT id FROM ref_items LIMIT owner_secret($1)", "[slug]"),
        ("SELECT priv.owner_secret($1) FROM ref_items", "[slug]"),
        (
            "SELECT CAST(owner_secret($1) AS text) FROM ref_items",
            "[slug]",
        ),
        (
            "SELECT query_to_xml($1, true, true, $2) FROM ref_items",
            "[slug, id]",
        ),
        ("SELECT delete_owner($1) FROM ref_items LIMIT 1", "[slug]"),
        ("SELECT priv.lower(slug) FROM ref_items", "[]"),
        ("SELECT \\\"lower\\\"(slug) FROM ref_items", "[]"),
        ("SELECT lower(owner_secret($1)) FROM ref_items", "[slug]"),
        // A cast to a user-defined type can run a user-defined function.
        ("SELECT CAST(slug AS priv.owner_type) FROM ref_items", "[]"),
        ("SELECT slug::owner_type FROM ref_items", "[]"),
    ] {
        let body = format!(r#"await query("{sql}", {params});"#);
        let (declared, undeclared) = twins(&body);
        assert_eq!(undeclared.state, Unknown(vec![UnboundResource]), "{body}");
        assert_same(&declared, &undeclared, &body);
    }
}

#[test]
fn reftable_row_lock_stays_keyed() {
    let body = r#"await query("SELECT id FROM ref_items WHERE slug = $1 FOR UPDATE", [slug]);"#;
    let (declared, undeclared) = twins(body);
    assert_eq!(undeclared.state, Unknown(vec![UnboundResource]));
    assert_same(&declared, &undeclared, body);
}

#[test]
fn reftable_listed_functions_resolve() {
    for body in [
        r#"await query("SELECT count(id) FROM ref_items", []);"#,
        r#"await query("SELECT COUNT(id) FROM ref_items", []);"#,
        r#"await query("SELECT id FROM ref_items WHERE lower(slug) = lower($1)", [slug]);"#,
        r#"await query("SELECT CAST(id AS text) FROM ref_items", []);"#,
    ] {
        assert_reference_eum(&one(&policy_text(true, false), body), "ref_items");
    }
}

/// A known limit, not a proof: PostgreSQL attribute notation can call
/// `owner_secret(ref_items)` through `ref_items.owner_secret` when the table
/// has no such column. Without a schema the name reads as a column. This pins
/// today's result so that a schema-aware check has to change it on purpose.
#[test]
fn reftable_attribute_notation_is_a_known_limit() {
    let (declared, undeclared) =
        twins(r#"await query("SELECT ref_items.owner_secret FROM ref_items", []);"#);
    assert_reference_eum(&declared, "ref_items");
    assert_eq!(undeclared.state, Unknown(vec![UnboundResource]));

    // The composite form is not a supported expression, so it never resolves.
    let (declared, undeclared) =
        twins(r#"await query("SELECT (ref_items).owner_secret FROM ref_items", []);"#);
    for task in [&declared, &undeclared] {
        assert_eq!(task.state, Unknown(vec![UnsupportedSql]));
        assert!(!has_a5(task));
    }
}

#[test]
fn reftable_policy_validation() {
    let base = policy_text(false, false);
    let with = |reference: &str| {
        base.replace(
            "action_for = { SELECT = \"read\", UPDATE = \"update\" }\n",
            &format!("action_for = {{ SELECT = \"read\", UPDATE = \"update\" }}\n{reference}\n"),
        )
    };
    assert!(policy::parse(&with(REF)).is_ok());
    for bad in [
        "reference = { kinds = [], reason = \"public\" }",
        "reference = { kinds = [\"UPDATE\"], reason = \"public\" }",
        "reference = { kinds = [\"SELECT\", \"UPDATE\"], reason = \"public\" }",
        "reference = { kinds = [\"DELETE\"], reason = \"public\" }",
        "reference = { kinds = [\"INSERT\"], reason = \"public\" }",
        "reference = { kinds = [\"SELECT\", \"SELECT\"], reason = \"public\" }",
        "reference = { kinds = [\"select\"], reason = \"public\" }",
        "reference = { kinds = [\"SELECT\"], reason = \"\" }",
        "reference = { kinds = [\"SELECT\"], reason = \"   \" }",
        "reference = { kinds = [\"SELECT\"] }",
        "reference = { reason = \"public\" }",
        "reference = { kinds = [\"SELECT\"], reason = \"public\", draft = true }",
        "reference = { kinds = \"SELECT\", reason = \"public\" }",
        "reference = true",
    ] {
        assert!(policy::parse(&with(bad)).is_err(), "{bad}");
    }
    // SELECT missing from action_for.
    let update_only = with(REF).replace(
        "action_for = { SELECT = \"read\", UPDATE = \"update\" }",
        "action_for = { UPDATE = \"update\" }",
    );
    assert!(policy::parse(&update_only).is_err());
    assert!(
        matches!(policy::parse(&with("reference = { kinds = [\"SELECT\"], reason = \"x\", extra = 1 }")),
        Err(policy::PolicyError::UnknownKey { key, .. }) if key == "extra")
    );
}

#[test]
fn reftable_digest_unchanged_without_reference() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut checked = 0;
    let mut dirs = vec![root];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            if path.file_name().is_none_or(|name| name != "policy.toml") {
                continue;
            }
            let text = fs::read_to_string(&path).unwrap();
            let Ok(policy) = policy::parse(&text) else {
                continue;
            };
            let declared = policy
                .sinks()
                .iter()
                .flat_map(|sink| sink.tables.values())
                .any(|table| table.reference.is_some());
            assert_eq!(
                policy.canonical_document().contains("\"reference\""),
                declared,
                "{path:?}"
            );
            if declared {
                continue;
            }
            let Ok(expected) = fs::read_to_string(path.with_file_name("expected.json")) else {
                continue;
            };
            if !expected.contains("\"policy_version\"") {
                continue;
            }
            assert!(
                expected.contains(&format!(r#""policy_version": "{}""#, policy.version())),
                "{path:?}"
            );
            checked += 1;
        }
    }
    assert!(checked >= 56, "{checked}");
    let version = |text: &str| *policy::parse(text).unwrap().version();
    assert_ne!(
        version(&policy_text(true, false)),
        version(&policy_text(false, false))
    );
    assert!(
        !policy::parse(&policy_text(false, false))
            .unwrap()
            .canonical_document()
            .contains("\"reference\"")
    );
}

#[test]
fn reftable_no_obligation_vanishes() {
    for body in [
        BY_SLUG,
        r#"await query("SELECT id, name FROM ref_items", []);"#,
        r#"await query("SELECT name FROM ref_items WHERE id = $1", [id]);"#,
        r#"await query("UPDATE ref_items SET name = $1 WHERE id = $2", [slug, id]);"#,
        r#"await query("SELECT id FROM ref_items WHERE slug = $1 LIMIT ALL", [slug]);"#,
        r#"await query?.("SELECT id FROM ref_items WHERE slug = $1", [slug]);"#,
        r#"await query(sql, [slug]);"#,
    ] {
        for (reference, alt) in [(true, false), (false, false), (true, true)] {
            assert_eq!(
                tasks(&policy_text(reference, alt), body).len(),
                1,
                "{body} {reference} {alt}"
            );
        }
    }
}

#[test]
fn guard_proof_eum_keeps_the_guard_assumptions() {
    let body = r#"admin(u, id);
  await query("SELECT name FROM profiles WHERE user_id = $1", [id]);"#;
    for reference in [true, false] {
        let task = one(&policy_text(reference, false), body);
        assert_eq!(task.state, Resolved(EstablishedUnderModel));
        assert_eq!(
            item(&task).assumptions,
            AssumptionId::GUARD_PROOF.iter().copied().collect()
        );
        assert!(
            !item(&task)
                .assumptions
                .contains(&AssumptionId::DeclaredReferenceTable)
        );
    }
    // A guarded keyed SELECT on the reference table itself still resolves by
    // declaration, never as a guard proof with A5 added.
    let body = r#"admin(u, id);
  await query("SELECT name FROM ref_items WHERE id = $1", [id]);"#;
    assert_reference_eum(&one(&policy_text(true, false), body), "ref_items");
    let task = one(&policy_text(false, false), body);
    assert_eq!(
        item(&task).assumptions,
        AssumptionId::GUARD_PROOF.iter().copied().collect()
    );
}
