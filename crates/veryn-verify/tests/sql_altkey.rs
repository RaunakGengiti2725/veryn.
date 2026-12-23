//! Policy-selected SQL identifiers, through the public cold report.
use std::{fs, path::Path};
use veryn_core::{
    evidence::UnknownCause::{MayMutation, UnboundResource, UnsupportedSql},
    id::RepoPath,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{
        ResolvedClass::{EstablishedUnderModel, StaticCandidate},
        TaskState::{self, Resolved, Unknown},
    },
};
use veryn_verify::{cold, policy};

const POLICY: &str = include_str!("../../../fixtures/sql/sql_select_altkey_guarded/policy.toml");
const ALT: &str = "alternate_keys = [\"slug\"]";
const BY_SLUG: &str = "slug = $1";

fn check(policy: &str, guard: &str, filter: &str, params: &str, state: TaskState, binding: &str) {
    let source = format!(
        r#"import {{ admin }} from "./auth";
import {{ query }} from "./db";
export async function lookup(u, slug, other, id, plan) {{
  admin(u, {guard});
  await query("SELECT title FROM plans WHERE {filter}", {params});
}}"#
    );
    assert_report(policy, &source, state, binding);
}

fn assert_report(policy: &str, source: &str, state: TaskState, binding: &str) {
    let snapshot = Snapshot::new(
        [(
            RepoPath::new("src/main.ts").unwrap(),
            FileEntry::new(source, Language::TypeScript),
        )]
        .into(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), policy),
    );
    let report = cold::analyze(&snapshot).unwrap();
    let [finding] = report.obligations.as_slice() else {
        panic!("expected one obligation for {source}")
    };
    assert_eq!(finding.task.state, state, "{source}");
    assert_eq!(
        finding.task.obligation.stable_requirement.resource_binding, binding,
        "{source}"
    );
}

const SLUG: &str = "sql-key:plans.slug<-$1";

#[test]
fn altkey_undeclared_stays_missing_key() {
    check(
        &POLICY.replace(ALT, ""),
        "slug",
        BY_SLUG,
        "[slug]",
        Unknown(vec![UnboundResource]),
        "sql-unbound",
    );
}

#[test]
fn altkey_declared_guarded_proves() {
    check(
        POLICY,
        "slug",
        BY_SLUG,
        "[slug]",
        Resolved(EstablishedUnderModel),
        SLUG,
    );
    check(
        &POLICY.replace("params_arg", "params_from_arg"),
        "slug",
        BY_SLUG,
        "slug",
        Resolved(EstablishedUnderModel),
        SLUG,
    );
}

#[test]
fn altkey_declared_wrong_value_is_candidate() {
    check(
        POLICY,
        "other",
        BY_SLUG,
        "[slug]",
        Resolved(StaticCandidate),
        SLUG,
    );
}

#[test]
fn altkey_guard_on_row_key_does_not_cover_slug() {
    check(
        POLICY,
        "plan.id",
        BY_SLUG,
        "[plan.slug]",
        Resolved(StaticCandidate),
        SLUG,
    );
}

#[test]
fn altkey_key_still_preferred() {
    let filter = "slug = $1 AND id = $2";
    for (guard, verdict) in [("id", EstablishedUnderModel), ("slug", StaticCandidate)] {
        check(
            POLICY,
            guard,
            filter,
            "[slug, id]",
            Resolved(verdict),
            "sql-key:plans.id<-$2",
        );
    }
}

#[test]
fn altkey_projection_requires_exact_value() {
    check(
        POLICY,
        "plan",
        BY_SLUG,
        "[plan.slug]",
        Resolved(StaticCandidate),
        SLUG,
    );
    check(
        POLICY,
        "plan.slug",
        BY_SLUG,
        "[plan.slug]",
        Resolved(EstablishedUnderModel),
        SLUG,
    );
    // A check of the whole row covers its key and no other column. The row is loaded: a
    // caller can fill in an object that it passes.
    let policy = format!(
        "{POLICY}\n[[loader]]\ncallee = {{ import = \"./db\", name = \"find\" }}\nreturns_row = {{ table = \"plans\", key_arg = 0 }}\n"
    );
    for (filter, param, state, binding) in [
        (
            "id",
            "id",
            Resolved(EstablishedUnderModel),
            "sql-key:plans.id<-$1",
        ),
        ("slug", "slug", Resolved(StaticCandidate), SLUG),
        (
            "id",
            "owner",
            Resolved(StaticCandidate),
            "sql-key:plans.id<-$1",
        ),
    ] {
        let source = format!(
            r#"import {{ admin }} from "./auth";
import {{ find, query }} from "./db";
export async function lookup(u, id) {{
  const plan = await find(id);
  admin(u, plan);
  await query("SELECT title FROM plans WHERE {filter} = $1", [plan.{param}]);
}}"#
        );
        assert_report(&policy, &source, state, binding);
    }
    // The same with the object of the caller.
    check(
        POLICY,
        "plan",
        "id = $1",
        "[plan.id]",
        Unknown(vec![UnboundResource]),
        "sql-key:plans.id<-$1",
    );
}

#[test]
fn no_obligation_vanishes() {
    check(
        POLICY,
        "slug",
        "id = 7 AND slug = $1",
        "[slug]",
        Resolved(EstablishedUnderModel),
        SLUG,
    );
    for filter in [
        "id = $1 AND id = $2 AND slug = $1",
        "slug = $1 AND slug = $2",
    ] {
        check(
            POLICY,
            "slug",
            filter,
            "[slug, id]",
            Unknown(vec![UnsupportedSql]),
            "sql-unbound",
        );
    }
    check(
        POLICY,
        "slug",
        "other = $1",
        "[slug]",
        Unknown(vec![UnboundResource]),
        "sql-unbound",
    );
}

#[test]
fn altkey_declared_order_controls_binding_and_digest() {
    let a = POLICY.replace(ALT, r#"alternate_keys = ["slug", "code"]"#);
    let b = POLICY.replace(ALT, r#"alternate_keys = ["code", "slug"]"#);
    let version = |text| *policy::parse(text).unwrap().version();
    assert_ne!(version(&a), version(&b));
    assert_ne!(version(POLICY), version(&POLICY.replace(ALT, "")));
    let filter = "code = $2 AND slug = $1";
    check(
        &a,
        "slug",
        filter,
        "[slug, other]",
        Resolved(EstablishedUnderModel),
        SLUG,
    );
    check(
        &b,
        "slug",
        filter,
        "[slug, other]",
        Resolved(StaticCandidate),
        "sql-key:plans.code<-$2",
    );
}

#[test]
fn invalid_declarations_rejected() {
    for value in [
        r#"["id"]"#,
        r#"["ID"]"#,
        r#"["slug", "slug"]"#,
        r#"["slug", "Slug"]"#,
        r#"["a.b"]"#,
        r#"[""]"#,
        "[]",
        "42",
        "[1]",
    ] {
        assert!(
            policy::parse(&POLICY.replace(ALT, &format!("alternate_keys = {value}"))).is_err(),
            "{value}"
        );
    }
    let base = POLICY.replace(ALT, "");
    let draft = r#"[[draft]]
callee = { import = "./db", name = "query" }
table = "plans"
alternate_keys = ["slug"]"#;
    assert!(matches!(policy::parse(&format!("{base}\n{draft}")),
        Err(policy::PolicyError::UnknownKey { key, .. }) if key == "draft"));
    // A declared reference table is a valid key of the table it ends.
    let reference = r#"reference = { kinds = ["SELECT"], reason = "public" }"#;
    let parsed = policy::parse(&format!("{base}\n{reference}")).expect("reference");
    let declared = parsed.sinks()[0].tables["plans"]
        .reference
        .as_ref()
        .expect("plans reference");
    assert_eq!(
        declared.kinds,
        std::collections::BTreeSet::from([policy::StatementKind::Select])
    );
    assert_eq!(declared.reason, "public");
    let update = r#"reference = { kinds = ["UPDATE"], reason = "public" }"#;
    assert!(matches!(policy::parse(&format!("{base}\n{update}")),
        Err(policy::PolicyError::InvalidSinkKey { at, reason })
            if at == "sink[0].tables.plans.reference.kinds[0]"
                && reason == "a reference table only admits SELECT"));
}

#[test]
fn policy_digest_unchanged_without_new_keys() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut checked = 0;
    for dir in ["ts", "sql"] {
        for entry in fs::read_dir(root.join(dir)).unwrap() {
            let path = entry.unwrap().path();
            if !path.is_dir() {
                continue;
            }
            let text = fs::read_to_string(path.join("policy.toml")).unwrap();
            let policy = policy::parse(&text).unwrap();
            if policy
                .sinks()
                .iter()
                .flat_map(|sink| sink.tables.values())
                .any(|table| !table.alternate_keys.is_empty())
            {
                continue;
            }
            let expected = fs::read_to_string(path.join("expected.json")).unwrap();
            assert!(
                expected.contains(&format!(r#""policy_version": "{}""#, policy.version())),
                "{path:?}"
            );
            checked += 1;
        }
    }
    assert!(checked >= 56);
}

#[test]
fn altkey_helper_requires_exact_value() {
    for (guard, verdict) in [
        ("plan", Resolved(StaticCandidate)),
        // Right, but the statement stands in a helper, which leaves no proof.
        ("plan.slug", Unknown(vec![MayMutation])),
    ] {
        let source = format!(
            r#"import {{ admin }} from "./auth";
import {{ query }} from "./db";
async function read(plan) {{
  await query("SELECT title FROM plans WHERE slug = $1", [plan.slug]);
}}
export async function lookup(u, plan) {{
  admin(u, {guard});
  await read(plan);
}}"#
        );
        assert_report(POLICY, &source, verdict, "arg-role:arg:0.slug");
    }
}

#[test]
fn altkey_insert_still_requires_parent() {
    let insert = POLICY.replace("SELECT =", "INSERT =");
    let source = r#"import { admin } from "./auth";
import { query } from "./db";
export async function lookup(u, slug, owner) {
  admin(u, slug);
  await query("INSERT INTO plans (slug, owner) VALUES ($1, $2)", [slug, owner]);
}"#;
    assert_report(
        &insert,
        source,
        Unknown(vec![UnsupportedSql]),
        "sql-unbound",
    );
    let parent = format!("{insert}\nparent_key = \"owner\"\n");
    assert_report(
        &parent,
        source,
        Resolved(StaticCandidate),
        "sql-key:plans.owner<-$2",
    );
    assert_report(
        &parent,
        &source.replace("admin(u, slug)", "admin(u, owner)"),
        Resolved(EstablishedUnderModel),
        "sql-key:plans.owner<-$2",
    );
}
