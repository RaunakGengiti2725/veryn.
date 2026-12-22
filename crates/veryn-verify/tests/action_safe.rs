//! A guard whose call carries a literal action, at an argument position its
//! policy entry does not bind, establishes nothing for an obligation that
//! needs a different declared action. Such an obligation is
//! Unknown([GuardActionMismatch]) at the guard call, never
//! EstablishedUnderModel. A matching literal, a literal that is not a
//! declared action is unchanged. A variable action is a mismatch too,
//! because the analysis cannot tell which action it names.
use veryn_core::{
    evidence::UnknownCause::{GuardActionMismatch, MayMutation, OpaqueCall, UnboundResource},
    id::RepoPath,
    report::Finding,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass::EstablishedUnderModel, TaskState},
};
use veryn_lang::universal::Grammar;
use veryn_verify::{bind::shared, cold, policy};

/// The guard binds the principal and the resource only, so the action at
/// argument 1 is dropped by the policy. Both `share` and `update` are
/// declared actions.
const POLICY_TEMPLATE: &str = r#"schema_version = 0

[[entrypoint]]
match = { file = "a.ts", export = "run" }
principal = "param:0"

[[guard]]
callee = { import = "./policies", name = "authorize" }
kind = "throws"
establishes = { pred = "Can", args = ["arg:0", "arg:2"] }

[[implies]]
from = "Can(p, r)"
to = "Allowed(p, 'share', r)"
{UPDATE_IMPLIED}

[[sink]]
callee = { import = "./models", name = "share" }
action = "share"
resource = "arg:0"

{UPDATE_SINK}
[[loader]]
callee = { import = "./models", name = "loadDoc" }
returns_row = { table = "docs", key_arg = 0 }
"#;

const UPDATE_IMPLIED: &str =
    "\n[[implies]]\nfrom = \"Can(p, r)\"\nto = \"Allowed(p, 'update', r)\"\n";

const UPDATE_SINK: &str = "\n[[sink]]\ncallee = { import = \"./models\", name = \"update\" }\naction = \"update\"\nresource = \"arg:0\"\n";

const ROLE_GUARD: &str = "\n[[guard]]\ncallee = { import = \"./policies\", name = \"requireRole\" }\nkind = \"throws\"\nestablishes = { pred = \"Role\", args = [\"arg:0\"] }\n";

static POLICY: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    POLICY_TEMPLATE
        .replace("{UPDATE_IMPLIED}", UPDATE_IMPLIED)
        .replace("{UPDATE_SINK}", UPDATE_SINK)
});

const PROOF: TaskState = TaskState::Resolved(EstablishedUnderModel);

fn mismatch() -> TaskState {
    TaskState::Unknown(vec![GuardActionMismatch])
}

/// The findings of `run` in language `g`, whose body is `body` (one
/// statement per line) after the helper definitions in `module`.
fn findings_with(policy: &str, g: Option<Grammar>, module: &str, body: &str) -> Vec<Finding> {
    let (file, text, rules, language) = match g {
        Some(Grammar::Python) => (
            "a.py",
            format!(
                "from policies import authorize\nfrom models import share, update, loadDoc\n{module}async def run(user, doc, flag):\n    {}\n",
                body.replace('\n', "\n    ")
            ),
            policy
                .replace("./policies", "policies")
                .replace("./models", "models")
                .replace("a.ts", "a.py"),
            Language::Python,
        ),
        _ => (
            "a.ts",
            format!(
                "import {{ authorize }} from \"./policies\";\nimport {{ share, update, loadDoc }} from \"./models\";\n{module}export async function run(user, doc, flag) {{\n  {}\n}}\n",
                body.replace('\n', "\n  ")
            ),
            policy.to_owned(),
            Language::TypeScript,
        ),
    };
    let path = RepoPath::new(file).unwrap();
    let policy_path = RepoPath::new("policy.toml").unwrap();
    let case = Snapshot::new(
        [(path.clone(), FileEntry::new(text.as_str(), language))].into(),
        Default::default(),
        Default::default(),
        PolicySource::new(policy_path.clone(), rules.as_str()),
    );
    let report = match g {
        Some(g) => {
            let parsed = policy::parse(&rules).expect("policy");
            let configuration = Snapshot::new(
                Default::default(),
                Default::default(),
                Default::default(),
                PolicySource::new(policy_path, rules.as_str()),
            );
            let mut inputs = cold::analyze(&configuration).expect("configuration").inputs;
            inputs.snapshot = *case.digest();
            shared::report(g, &path, text.as_bytes(), &parsed, inputs).expect("report")
        }
        None => cold::analyze(&case).expect("report"),
    };
    report
        .obligations
        .into_iter()
        .filter(|f| f.task.obligation.site.function().qualified_symbol() == "run")
        .collect()
}

/// The single finding of `run`, with its state and the locations of its
/// taints by cause.
fn findings(g: Option<Grammar>, module: &str, body: &str) -> Vec<Finding> {
    findings_with(&POLICY, g, module, body)
}

fn single(g: Option<Grammar>, module: &str, body: &str) -> (TaskState, Vec<String>) {
    single_with(&POLICY, g, module, body)
}

fn single_with(
    policy: &str,
    g: Option<Grammar>,
    module: &str,
    body: &str,
) -> (TaskState, Vec<String>) {
    let found = findings_with(policy, g, module, body);
    let [finding] = found.as_slice() else {
        panic!(
            "{g:?} {body}: expected one obligation, found {}",
            found.len()
        );
    };
    (finding.task.state.clone(), taints(finding))
}

fn taints(finding: &Finding) -> Vec<String> {
    finding
        .taints
        .iter()
        .map(|t| format!("{}@{}", t.cause, t.at))
        .collect()
}

/// The rows that prove check a loaded row. An object of the caller that goes
/// to an explicit sink is Unknown with `UnboundResource`, whatever the action.
const LOADED: &str = "const row = await loadDoc(flag);\n";
const LOADED_PY: &str = "row = await loadDoc(flag)\n";

fn at(location: &str) -> Vec<String> {
    vec![format!("GuardActionMismatch@{location}")]
}

#[test]
fn action_safe_mismatch_is_unknown() {
    let body = "authorize(user, \"update\", doc);\nshare(doc);";
    assert_eq!(single(None, "", body), (mismatch(), at("a.ts:4:3")));
}

#[test]
fn action_safe_mismatch_is_unknown_py() {
    let body = "authorize(user, \"update\", doc)\nshare(doc)";
    let g = Some(Grammar::Python);
    assert_eq!(single(g, "", body), (mismatch(), at("a.py:4:5")));
}

#[test]
fn action_safe_match_unchanged() {
    let body = |action: &str| format!("{LOADED}authorize(user, \"{action}\", row);\nshare(row);");
    assert_eq!(single(None, "", &body("share")), (PROOF, vec![]));
    assert_eq!(
        single(None, "", &body("update")),
        (mismatch(), at("a.ts:5:3"))
    );
    // The same call for an object of the caller names the right action, but
    // nothing says where the object comes from.
    let given = "authorize(user, \"share\", doc);\nshare(doc);";
    let unbound = TaskState::Unknown(vec![UnboundResource]);
    assert_eq!(single(None, "", given), (unbound, vec![]));
}

#[test]
fn action_safe_match_unchanged_py() {
    let g = Some(Grammar::Python);
    let body = |action: &str| format!("{LOADED_PY}authorize(user, \"{action}\", row)\nshare(row)");
    assert_eq!(single(g, "", &body("share")), (PROOF, vec![]));
    let TaskState::Unknown(causes) = single(g, "", &body("update")).0 else {
        panic!("the wrong action is not Unknown");
    };
    assert!(causes.contains(&GuardActionMismatch), "{causes:?}");
    let given = "authorize(user, \"share\", doc)\nshare(doc)";
    let unbound = TaskState::Unknown(vec![UnboundResource]);
    assert_eq!(single(g, "", given), (unbound, vec![]));
}

#[test]
fn action_safe_variable_is_unknown() {
    // The variable may name any action, also with a row that would prove.
    let body = "authorize(user, flag, doc);\nshare(doc);";
    assert_eq!(single(None, "", body), (mismatch(), at("a.ts:4:3")));
    let body = format!("{LOADED}authorize(user, flag, row);\nshare(row);");
    assert_eq!(single(None, "", &body), (mismatch(), at("a.ts:5:3")));
}

#[test]
fn action_safe_const_local_mismatch_is_unknown() {
    let body = "const a = \"update\";\nauthorize(user, a, doc);\nshare(doc);";
    assert_eq!(single(None, "", body), (mismatch(), at("a.ts:5:3")));
}

#[test]
fn action_safe_helper_mismatch_is_unknown() {
    let module = "def check(u, d):\n    authorize(u, \"update\", d)\n\n";
    let body = "check(user, doc)\nshare(doc)";
    // The helper's summary is Unknown, reported at the helper call.
    let unknown = TaskState::Unknown(vec![GuardActionMismatch, OpaqueCall]);
    let taints = vec![
        "GuardActionMismatch@a.py:7:5".to_owned(),
        "OpaqueCall@a.py:7:5".to_owned(),
    ];
    assert_eq!(
        single(Some(Grammar::Python), module, body),
        (unknown, taints)
    );
}

#[test]
fn action_safe_helper_match_is_no_mismatch() {
    // With one implied action a matching literal withholds nothing, so the
    // helper is no action mismatch. A check in a helper is still no proof:
    // the call of the helper may change the object after the check.
    let module = "def check(u, d):\n    authorize(u, \"share\", d)\n\n";
    let body = "check(user, doc)\nshare(doc)";
    let one = POLICY.replace(UPDATE_IMPLIED, "");
    assert_eq!(
        single_with(&one, Some(Grammar::Python), module, body),
        (TaskState::Unknown(vec![MayMutation]), vec![])
    );
}

#[test]
fn action_safe_helper_match_two_actions_is_unknown() {
    // Documented precision gap: a summary is computed once for every
    // caller, so the withheld "update" permission makes the helper Unknown
    // even for a "share" sink. Never EstablishedUnderModel, never silent.
    let module = "def check(u, d):\n    authorize(u, \"share\", d)\n\n";
    let body = "check(user, doc)\nshare(doc)";
    let unknown = TaskState::Unknown(vec![GuardActionMismatch, OpaqueCall]);
    assert_eq!(single(Some(Grammar::Python), module, body).0, unknown);
}

#[test]
fn action_safe_join_one_path_mismatch() {
    let body = "if (flag) {\n  authorize(user, \"share\", doc);\n} else {\n  authorize(user, \"update\", doc);\n}\nshare(doc);";
    assert_eq!(single(None, "", body), (mismatch(), at("a.ts:7:5")));
}

#[test]
fn action_safe_conflicting_literals_fail_closed() {
    // Two unbound arguments carry different declared actions: the call has
    // no single action, so it proves neither sink.
    let body = "authorize(user, \"update\", doc, \"share\");\nshare(doc);\nupdate(doc);";
    let found = findings(None, "", body);
    assert_eq!(found.len(), 2, "{body}");
    for finding in &found {
        assert_eq!(
            (finding.task.state.clone(), taints(finding)),
            (mismatch(), at("a.ts:4:3")),
            "{}",
            finding.at
        );
    }
}

#[test]
fn action_safe_matching_sink_still_proves() {
    // The withheld permission is only the other action: the update sink
    // after an "update" guard still proves.
    let body = format!("{LOADED}authorize(user, \"update\", row);\nupdate(row);");
    assert_eq!(single(None, "", &body), (PROOF, vec![]));
}

/// The exact action-dropping probe policy: only "share" is declared.
fn share_only() -> String {
    POLICY_TEMPLATE
        .replace("{UPDATE_IMPLIED}", "")
        .replace("{UPDATE_SINK}", "")
}

/// A principal-only guard beside the resource guard.
fn with_role_guard() -> String {
    format!("{}{ROLE_GUARD}", *POLICY)
}

#[test]
fn action_safe_non_action_literal_unchanged() {
    // A principal-only guard carries only declared actions, and "admin"
    // is none: the role literal changes nothing.
    let body = format!(
        "{LOADED}requireRole(user, \"admin\");\nauthorize(user, \"share\", row);\nshare(row);"
    );
    let module = "import { requireRole } from \"./policies\";\n";
    assert_eq!(
        single_with(&with_role_guard(), None, module, &body),
        (PROOF, vec![])
    );
}

#[test]
fn action_safe_non_action_literal_unchanged_py() {
    let body = format!(
        "{LOADED_PY}require_role(user, \"admin\")\nauthorize(user, \"share\", row)\nshare(row)"
    );
    let module = "from policies import require_role\n";
    let policy = with_role_guard().replace("requireRole", "require_role");
    assert_eq!(
        single_with(&policy, Some(Grammar::Python), module, &body),
        (PROOF, vec![])
    );
}

#[test]
fn action_safe_undeclared_literal_resource_guard_is_unknown() {
    // The guard binds a resource, so its unbound literal is its action even
    // though the policy never declares "update".
    let body = "authorize(user, \"update\", doc);\nshare(doc);";
    assert_eq!(
        single_with(&share_only(), None, "", body),
        (mismatch(), at("a.ts:4:3"))
    );
}

#[test]
fn action_safe_undeclared_literal_resource_guard_is_unknown_py() {
    let body = "authorize(user, \"update\", doc)\nshare(doc)";
    assert_eq!(
        single_with(&share_only(), Some(Grammar::Python), "", body),
        (mismatch(), at("a.py:4:5"))
    );
}
