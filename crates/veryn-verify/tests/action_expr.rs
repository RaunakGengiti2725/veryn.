//! A guard call whose action, at an argument its policy entry does not bind,
//! is written as an expression rather than a plain literal. For a guard that binds a resource, a
//! concatenation, a template with substitutions or any other unmodeled
//! expression there withholds the permission for every action, even when
//! its text would name the needed action: the analysis cannot read the text
//! (the lowering keeps no operator and drops template text). A plain
//! variable and any object literal withhold it as well, because only a string
//! constant that stands at the argument itself names an action.
use veryn_core::{
    evidence::UnknownCause::{GuardActionMismatch, UnsupportedConstruct},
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
const POLICY: &str = r#"schema_version = 0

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

[[implies]]
from = "Can(p, r)"
to = "Allowed(p, 'update', r)"

[[sink]]
callee = { import = "./models", name = "share" }
action = "share"
resource = "arg:0"

[[sink]]
callee = { import = "./models", name = "update" }
action = "update"
resource = "arg:0"

[[loader]]
callee = { import = "./models", name = "loadDoc" }
returns_row = { table = "docs", key_arg = 0 }
"#;

/// A principal-only guard beside the resource guard.
const ROLE_GUARD: &str = "\n[[guard]]\ncallee = { import = \"./policies\", name = \"requireRole\" }\nkind = \"throws\"\nestablishes = { pred = \"Role\", args = [\"arg:0\"] }\n";

const PROOF: TaskState = TaskState::Resolved(EstablishedUnderModel);

fn mismatch() -> TaskState {
    TaskState::Unknown(vec![GuardActionMismatch])
}

#[derive(Clone, Copy)]
enum Route {
    /// TypeScript on the legacy route.
    Ts,
    /// JavaScript on the shared route, with bare module specifiers.
    Js,
    /// Python on the shared route.
    Py,
}

/// The findings of `run`, whose body is `body` (one statement per line)
/// after the imports and the extra lines in `module`.
fn findings_with(policy: &str, route: Route, module: &str, body: &str) -> Vec<Finding> {
    let (file, text, rules, language, grammar) = match route {
        Route::Py => (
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
            Some(Grammar::Python),
        ),
        Route::Js => (
            "a.js",
            format!(
                "import {{ authorize }} from \"policies\";\nimport {{ share, update, loadDoc }} from \"models\";\n{module}export async function run(user, doc, flag) {{\n  {}\n}}\n",
                body.replace('\n', "\n  ")
            ),
            policy
                .replace("./policies", "policies")
                .replace("./models", "models")
                .replace("a.ts", "a.js"),
            Language::JavaScript,
            Some(Grammar::Javascript),
        ),
        Route::Ts => (
            "a.ts",
            format!(
                "import {{ authorize }} from \"./policies\";\nimport {{ share, update, loadDoc }} from \"./models\";\n{module}export async function run(user, doc, flag) {{\n  {}\n}}\n",
                body.replace('\n', "\n  ")
            ),
            policy.to_owned(),
            Language::TypeScript,
            None,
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
    let report = match grammar {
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

/// The single finding of `run`: its state and its taints by cause.
fn single_with(policy: &str, route: Route, module: &str, body: &str) -> (TaskState, Vec<String>) {
    let found = findings_with(policy, route, module, body);
    let [finding] = found.as_slice() else {
        panic!("{body}: expected one obligation, found {}", found.len());
    };
    let taints = finding
        .taints
        .iter()
        .map(|t| format!("{}@{}", t.cause, t.at))
        .collect();
    (finding.task.state.clone(), taints)
}

fn single(route: Route, body: &str) -> (TaskState, Vec<String>) {
    single_with(POLICY, route, "", body)
}

/// A `+` with an operand of unknown origin may run that operand's own
/// conversion, so it adds its own cause. It is still never a proof.
fn converted() -> (TaskState, Vec<String>) {
    (
        TaskState::Unknown(vec![GuardActionMismatch, UnsupportedConstruct]),
        vec![
            "GuardActionMismatch@a.ts:4:3".to_owned(),
            "UnsupportedConstruct@a.ts:4:19".to_owned(),
        ],
    )
}

fn at(location: &str) -> Vec<String> {
    vec![format!("GuardActionMismatch@{location}")]
}

/// `requireRole(user, <arg>)` before a matching resource guard of a loaded row.
fn role_case(arg: &str) -> (TaskState, Vec<String>) {
    let policy = format!("{POLICY}{ROLE_GUARD}");
    let module = "import { requireRole } from \"./policies\";\n";
    let call = if arg.is_empty() {
        "requireRole(user);".to_owned()
    } else {
        format!("requireRole(user, {arg});")
    };
    let body = format!(
        "const row = await loadDoc(flag);\n{call}\nauthorize(user, \"share\", row);\nshare(row);"
    );
    single_with(&policy, Route::Ts, module, &body)
}

#[test]
fn action_expr_concat_mismatch_is_unknown() {
    let body = "authorize(user, \"up\" + \"date\", doc);\nshare(doc);";
    assert_eq!(single(Route::Ts, body), (mismatch(), at("a.ts:4:3")));
}

#[test]
fn action_expr_concat_nested_mismatch_is_unknown() {
    let body = "authorize(user, (\"u\" + \"p\") + (\"da\" + \"te\"), doc);\nshare(doc);";
    assert_eq!(single(Route::Ts, body), (mismatch(), at("a.ts:4:3")));
}

#[test]
fn action_expr_concat_match_is_unknown() {
    // The text would name "share", but the analysis cannot read it: an
    // unmodeled expression withholds every action.
    let body = "authorize(user, \"sh\" + \"are\", doc);\nshare(doc);";
    assert_eq!(single(Route::Ts, body), (mismatch(), at("a.ts:4:3")));
}

#[test]
fn action_expr_concat_variable_is_unknown() {
    let body = "authorize(user, \"up\" + flag, doc);\nshare(doc);";
    assert_eq!(single(Route::Ts, body), converted());
}

#[test]
fn action_expr_template_subst_is_unknown() {
    // The lowering drops the template text "up", so a fold would read
    // "share" here; the real text is "upshare".
    let body = "authorize(user, `up${\"share\"}`, doc);\nshare(doc);";
    assert_eq!(single(Route::Ts, body), (mismatch(), at("a.ts:4:3")));
}

#[test]
fn action_expr_expression_non_resource_unchanged() {
    assert_eq!(role_case(""), (PROOF, vec![]));
    assert_eq!(role_case("\"a\" + \"b\""), role_case(""));
}

#[test]
fn action_expr_object_mismatch_is_unknown() {
    let body = "authorize(user, { action: \"update\" }, doc);\nshare(doc);";
    assert_eq!(single(Route::Ts, body), (mismatch(), at("a.ts:4:3")));
}

#[test]
fn action_expr_object_undeclared_action_is_unknown() {
    // The guard binds a resource, so any property text is a carried action,
    // even one the policy never declares.
    let body = "authorize(user, { action: \"archive\" }, doc);\nshare(doc);";
    assert_eq!(single(Route::Ts, body), (mismatch(), at("a.ts:4:3")));
}

#[test]
fn action_expr_object_match_is_unknown() {
    // Another property may decide what the guard checks, so an object names
    // no action, even when one of its texts is the right one.
    let body = "authorize(user, { action: \"share\" }, doc);\nshare(doc);";
    assert_eq!(single(Route::Ts, body), (mismatch(), at("a.ts:4:3")));
}

#[test]
fn action_expr_object_concat_mismatch_is_unknown() {
    let body = "authorize(user, { action: \"up\" + \"date\" }, doc);\nshare(doc);";
    assert_eq!(single(Route::Ts, body), (mismatch(), at("a.ts:4:3")));
}

#[test]
fn action_expr_object_nested_is_unknown() {
    // The nested "update" is not read, but the object names no action.
    let body = "authorize(user, { opts: { action: \"update\" } }, doc);\nshare(doc);";
    assert_eq!(single(Route::Ts, body), (mismatch(), at("a.ts:4:3")));
}

#[test]
fn action_expr_object_non_action_unchanged() {
    assert_eq!(role_case("{ mode: \"strict\" }"), (PROOF, vec![]));
}

#[test]
fn action_expr_object_branch_write_is_unknown() {
    // A property written on one path only still counts: every constant
    // write to the object anywhere in the function is a carried text.
    for init in ["{ mode: \"x\" }", "{ action: \"share\" }"] {
        let body = format!(
            "let o = {init};\nif (flag) {{\n  o.action = \"update\";\n}}\nauthorize(user, o, doc);\nshare(doc);"
        );
        assert_eq!(
            single(Route::Ts, &body),
            (mismatch(), at("a.ts:8:3")),
            "{init}"
        );
    }
    // Without the branch write the object names no action either.
    let body = "let o = { action: \"share\" };\nauthorize(user, o, doc);\nshare(doc);";
    assert_eq!(single(Route::Ts, body), (mismatch(), at("a.ts:5:3")));
}

/// The shared lowering refuses the function before the action check runs, so
/// these rows pin a fail-closed class and do not exercise that check.
fn refused() -> (TaskState, Vec<String>) {
    (TaskState::Unknown(vec![UnsupportedConstruct]), vec![])
}

#[test]
fn action_expr_concat_mismatch_is_unknown_js() {
    // The plain matching literal proves, so the guard binds on this route and
    // the concatenation alone causes the Unknown, whatever its text.
    let plain = "const row = await loadDoc(flag);\nauthorize(user, \"share\", row);\nshare(row);";
    assert_eq!(single(Route::Js, plain), (PROOF, vec![]));
    for action in ["\"up\" + \"date\"", "\"sh\" + \"are\""] {
        let body = format!("authorize(user, {action}, doc);\nshare(doc);");
        assert_eq!(single(Route::Js, &body), refused(), "{action}");
    }
}

#[test]
fn action_expr_object_mismatch_is_unknown_js() {
    for action in ["update", "share"] {
        let body = format!("authorize(user, {{ action: \"{action}\" }}, doc);\nshare(doc);");
        assert_eq!(single(Route::Js, &body), refused(), "{action}");
    }
}

#[test]
fn action_expr_concat_mismatch_py() {
    let plain = "row = await loadDoc(flag)\nauthorize(user, \"share\", row)\nshare(row)";
    assert_eq!(single(Route::Py, plain), (PROOF, vec![]));
    let body = "authorize(user, \"up\" + \"date\", doc)\nshare(doc)";
    assert_eq!(single(Route::Py, body), refused());
}

#[test]
fn action_expr_dict_mismatch_py() {
    let body = "authorize(user, {\"action\": \"update\"}, doc)\nshare(doc)";
    assert_eq!(single(Route::Py, body), refused());
}
