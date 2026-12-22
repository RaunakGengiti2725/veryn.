//! Relative policy callee selectors must denote one resolved module. A guard
//! selector such as `./auth` that names different modules from different
//! directories, or no module at all, must not establish anything.
//! All sources are inert synthetic text in an in-memory snapshot.

use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SiteKind},
    report::Report,
    snapshot::{
        CapturedPath, FileEntry, Language, PolicySource, ProjectEntry, ProjectSnapshot, Snapshot,
        SourceFile, project::route_for,
    },
    task::{ResolvedClass, TaskState},
};
use veryn_lang::{resolve::ResolutionSettings, universal::Grammar};
use veryn_verify::{
    bind::shared,
    cold::{self, Driver, Promotion, classify_project_path},
    policy,
};

const EUM: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);

fn policy_text(guard: &str, sink: &str, extra: &str) -> String {
    format!(
        r#"schema_version = 0
[[entrypoint]]
match = {{ file = "src/workspace.ts", export = "renameWorkspace" }}
principal = "param:0"
[[entrypoint]]
match = {{ file = "src/admin/routes.ts", export = "renameAdmin" }}
principal = "param:0"
[[guard]]
callee = {{ import = "{guard}", name = "requireWorkspaceAdmin" }}
kind = "async_throws"
establishes = {{ pred = "WorkspaceAdmin", args = ["arg:0", "arg:1"] }}
[[implies]]
from = "WorkspaceAdmin(p, r)"
to = "Allowed(p, 'update', r)"
[[loader]]
callee = {{ import = "@acme/rows", name = "loadWorkspace" }}
returns_row = {{ table = "workspaces", key_arg = 0 }}
[[sink]]
callee = {{ import = "{sink}", name = "saveWorkspace" }}
action = "update"
resource = "arg:0"
{extra}"#
    )
}

const AUTH: &str = "export async function requireWorkspaceAdmin(user, ws) {}\n";
const DB: &str = "export async function saveWorkspace(ws, data) {}\n";

fn source(name: &str, guard: Option<&str>, sink: &str) -> String {
    let mut text = String::new();
    if let Some(guard) = guard {
        text += &format!("import {{ requireWorkspaceAdmin }} from \"{guard}\";\n");
    }
    text += &format!("import {{ saveWorkspace }} from \"{sink}\";\n");
    text += "import { loadWorkspace } from \"@acme/rows\";\n";
    text += &format!("export async function {name}(user, id, name) {{\n");
    text += "    const ws = await loadWorkspace(id);\n";
    if guard.is_some() {
        text += "    await requireWorkspaceAdmin(user, ws);\n";
    }
    text += "    await saveWorkspace(ws, { name });\n}\n";
    text
}

type Files = Vec<(&'static str, String)>;

fn language(path: &str) -> Language {
    if path.ends_with(".py") {
        Language::Python
    } else if path.ends_with(".js") || path.ends_with(".mjs") || path.ends_with(".cjs") {
        Language::JavaScript
    } else {
        Language::TypeScript
    }
}

fn snapshot(files: &Files, policy: &str) -> Snapshot {
    Snapshot::new(
        files
            .iter()
            .map(|(p, t)| {
                (
                    RepoPath::new(p).unwrap(),
                    FileEntry::new(t.as_str(), language(p)),
                )
            })
            .collect(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), policy),
    )
}

fn project(files: &Files, policy: &str) -> ProjectSnapshot {
    let entries = files
        .iter()
        .map(|(file, text)| {
            let path = RepoPath::new(file).unwrap();
            let route = route_for(&path, classify_project_path(&path));
            let source = SourceFile::new(route.grammar().unwrap().clone(), text.as_bytes());
            (
                CapturedPath::from_bytes(file.as_bytes()),
                ProjectEntry::Captured(source),
            )
        })
        .collect();
    ProjectSnapshot::new(
        Some(PolicySource::new(
            RepoPath::new("veryn.policy.toml").unwrap(),
            policy,
        )),
        entries,
        Default::default(),
    )
    .unwrap()
}

/// (file, function, state) for every obligation, sorted.
fn states(report: &Report) -> Vec<(String, String, TaskState)> {
    let mut rows: Vec<_> = report
        .obligations
        .iter()
        .map(|f| {
            (
                f.at.path().as_str().to_owned(),
                f.task
                    .obligation
                    .site
                    .function()
                    .qualified_symbol()
                    .to_owned(),
                f.task.state.clone(),
            )
        })
        .collect();
    rows.sort_by(|a, b| {
        (&a.0, &a.1, format!("{:?}", a.2)).cmp(&(&b.0, &b.1, format!("{:?}", b.2)))
    });
    rows
}

/// Every production route: sequential, parallel and the project route.
fn all_routes(files: &Files, policy: &str) -> Vec<Vec<(String, String, TaskState)>> {
    let strict = snapshot(files, policy);
    let sequential = states(&cold::analyze(&strict).unwrap());
    let parallel = states(&Driver::new(2).unwrap().analyze(&strict, Some(7)).unwrap());
    let project = project(files, policy);
    let report = Driver::new(2)
        .unwrap()
        .analyze_project_observed(&project, None, |_, _| {})
        .unwrap();
    let project = states(report.analysis().unwrap());
    vec![sequential, parallel, project]
}

fn two_dirs(second_auth: bool) -> Files {
    let mut files = vec![
        (
            "src/workspace.ts",
            source("renameWorkspace", Some("./auth"), "./db"),
        ),
        (
            "src/admin/routes.ts",
            source("renameAdmin", Some("./auth"), "./db"),
        ),
        ("src/auth.ts", AUTH.to_owned()),
        ("src/db.ts", DB.to_owned()),
        ("src/admin/db.ts", DB.to_owned()),
    ];
    if second_auth {
        files.push(("src/admin/auth.ts", AUTH.to_owned()));
    }
    files
}

fn opaque() -> TaskState {
    TaskState::Unknown(vec![UnknownCause::OpaqueCall])
}
const STATIC: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);

/// Every route (sequential, parallel, project) gives exactly `expected`.
fn expect(routes: &[Vec<(String, String, TaskState)>], expected: &[(&str, &str, TaskState)]) {
    let expected: Vec<_> = expected
        .iter()
        .map(|(f, n, s)| ((*f).to_owned(), (*n).to_owned(), s.clone()))
        .collect();
    assert_eq!(routes.len(), 3);
    for route in routes {
        assert_eq!(route, &expected);
    }
}

#[test]
fn pol_res_ts_cross_dir_guard_is_not_eum() {
    let routes = all_routes(&two_dirs(true), &policy_text("./auth", "./db", ""));
    expect(
        &routes,
        &[
            ("src/admin/routes.ts", "renameAdmin", opaque()),
            ("src/workspace.ts", "renameWorkspace", opaque()),
        ],
    );
}

#[test]
fn pol_res_ts_unresolved_guard_is_not_eum() {
    let routes = all_routes(&two_dirs(false), &policy_text("./auth", "./db", ""));
    expect(
        &routes,
        &[
            ("src/admin/routes.ts", "renameAdmin", opaque()),
            ("src/workspace.ts", "renameWorkspace", opaque()),
        ],
    );
}

fn one_dir() -> Files {
    vec![
        (
            "src/workspace.ts",
            source("renameWorkspace", Some("./auth"), "./db"),
        ),
        ("src/auth.ts", AUTH.to_owned()),
        ("src/db.ts", DB.to_owned()),
    ]
}

#[test]
fn pol_res_ts_single_module_keeps_eum() {
    let routes = all_routes(&one_dir(), &policy_text("./auth", "./db", ""));
    expect(&routes, &[("src/workspace.ts", "renameWorkspace", EUM)]);
}

#[test]
fn pol_res_ts_other_spelling_is_conservative() {
    let files = vec![
        (
            "src/workspace.ts",
            source("renameWorkspace", Some("./auth"), "./db"),
        ),
        (
            "src/admin/routes.ts",
            source("renameAdmin", Some("../auth"), "./db"),
        ),
        ("src/auth.ts", AUTH.to_owned()),
        ("src/db.ts", DB.to_owned()),
        ("src/admin/db.ts", DB.to_owned()),
    ];
    let routes = all_routes(&files, &policy_text("./auth", "./db", ""));
    // routes.ts spells the guard "../auth", which the "./auth" rule does not
    // name, so its guard call is opaque (the precision cost of rule 6).
    expect(
        &routes,
        &[
            ("src/admin/routes.ts", "renameAdmin", opaque()),
            ("src/workspace.ts", "renameWorkspace", EUM),
        ],
    );
}

#[test]
fn pol_res_ts_missing_export_is_not_eum() {
    let files = vec![
        (
            "src/admin/routes.ts",
            source("renameAdmin", Some("./auth"), "./db"),
        ),
        (
            "src/admin/auth.ts",
            "export async function other(user, ws) {}\n".to_owned(),
        ),
        ("src/admin/db.ts", DB.to_owned()),
    ];
    let routes = all_routes(&files, &policy_text("./auth", "./db", ""));
    expect(&routes, &[("src/admin/routes.ts", "renameAdmin", opaque())]);
}

const NON_GUARD: &str = r#"[[non_guard]]
callee = { import = "./log", name = "note" }
pure = true
"#;

/// `note` runs before the awaited check, or between the check and the write.
fn with_note(name: &str, first: bool) -> String {
    let check = "await requireWorkspaceAdmin(user, ws);";
    let calls = if first {
        format!("note(\"rename\");\n    {check}")
    } else {
        format!("{check}\n    note(ws);")
    };
    format!(
        "import {{ requireWorkspaceAdmin }} from \"@acme/auth\";\nimport {{ saveWorkspace }} from \"@acme/db\";\nimport {{ note }} from \"./log\";\nimport {{ loadWorkspace }} from \"@acme/rows\";\nexport async function {name}(user, id, name) {{\n    const ws = await loadWorkspace(id);\n    {calls}\n    await saveWorkspace(ws, {{ name }});\n}}\n"
    )
}

#[test]
fn pol_res_ts_ambiguous_non_guard_is_opaque() {
    let log = "export function note(x) {}\n".to_owned();
    let policy = policy_text("@acme/auth", "@acme/db", NON_GUARD);
    let bare = policy_text("@acme/auth", "@acme/db", "");
    let changed = || TaskState::Unknown(vec![UnknownCause::MayMutation]);
    // Purity decides the proof: without the non_guard rule, or with a rule that two modules
    // match, the call is unknown code. Between the check and the write a pure call costs the
    // proof too, and the rule still shows in the cause.
    for (first, pure, unknown) in [(true, EUM, changed()), (false, changed(), opaque())] {
        let single = vec![
            ("src/workspace.ts", with_note("renameWorkspace", first)),
            ("src/log.ts", log.clone()),
        ];
        let mut twin = single.clone();
        twin.push(("src/admin/routes.ts", with_note("renameAdmin", first)));
        twin.push(("src/admin/log.ts", log.clone()));
        let row = "src/workspace.ts";
        expect(
            &all_routes(&single, &policy),
            &[(row, "renameWorkspace", pure)],
        );
        expect(
            &all_routes(&single, &bare),
            &[(row, "renameWorkspace", unknown.clone())],
        );
        expect(
            &all_routes(&twin, &policy),
            &[
                ("src/admin/routes.ts", "renameAdmin", unknown.clone()),
                (row, "renameWorkspace", unknown),
            ],
        );
    }
}

#[test]
fn pol_res_ts_ambiguous_sink_still_obligates() {
    let files = vec![
        (
            "src/workspace.ts",
            source("renameWorkspace", Some("./auth"), "./db"),
        ),
        ("src/admin/routes.ts", source("renameAdmin", None, "./db")),
        ("src/auth.ts", AUTH.to_owned()),
        ("src/db.ts", DB.to_owned()),
        ("src/admin/db.ts", DB.to_owned()),
    ];
    let routes = all_routes(&files, &policy_text("./auth", "./db", ""));
    // Both files keep their sink obligation; only the unguarded one is not EUM.
    expect(
        &routes,
        &[
            ("src/admin/routes.ts", "renameAdmin", STATIC),
            ("src/workspace.ts", "renameWorkspace", EUM),
        ],
    );
}

#[test]
fn pol_res_bare_specifier_unchanged() {
    let mut files = two_dirs(true);
    for (_, text) in files.iter_mut() {
        *text = text.replace("\"./auth\"", "\"@acme/auth\"");
    }
    let routes = all_routes(&files, &policy_text("@acme/auth", "./db", ""));
    expect(
        &routes,
        &[
            ("src/admin/routes.ts", "renameAdmin", EUM),
            ("src/workspace.ts", "renameWorkspace", EUM),
        ],
    );
}

#[test]
fn pol_res_restriction_is_seen_by_every_model() {
    let strict = snapshot(&two_dirs(true), &policy_text("./auth", "./db", ""));
    let bytes = |report: &Report| format!("{report:?}");
    let sequential = bytes(&cold::analyze(&strict).unwrap());
    let again = bytes(&cold::analyze(&strict).unwrap());
    let parallel = bytes(&Driver::new(3).unwrap().analyze(&strict, Some(11)).unwrap());
    assert_eq!(sequential, again);
    assert_eq!(sequential, parallel);
    // The name still appears as an opaque call site and in the function
    // inventory; what must be gone is a guard site for it.
    let guard_site = "kind: Guard, callee_hint: \"requireWorkspaceAdmin\"";
    assert!(
        sequential.contains("cause: OpaqueCall"),
        "the dropped guard call is opaque"
    );
    assert!(
        !sequential.contains(guard_site),
        "a dropped guard is still a guard site"
    );
    // Control: with one module the same needle is present, so the check is not vacuous.
    let single =
        bytes(&cold::analyze(&snapshot(&one_dir(), &policy_text("./auth", "./db", ""))).unwrap());
    assert!(single.contains(guard_site), "the needle never matches");
}

#[test]
fn pol_res_resolution_batch_sees_restriction() {
    let strict = snapshot(&two_dirs(true), &policy_text("./auth", "./db", ""));
    let settings = ResolutionSettings::new(8, Default::default(), [], Default::default());
    let batch = Driver::new(2)
        .unwrap()
        .resolve_parallel(&strict, &settings, Some(3))
        .unwrap();
    let guards: Vec<_> = batch
        .outcomes
        .iter()
        .filter_map(|(path, outcome)| {
            let rows = &outcome.as_ref().ok()?.members.batch.calls.rows;
            rows.iter()
                .any(|r| r.classified.site.kind() == SiteKind::Guard)
                .then(|| path.as_str().to_owned())
        })
        .collect();
    assert!(guards.is_empty(), "{guards:?}");
    // Control: one module, the guard is classified.
    let single = snapshot(&one_dir(), &policy_text("./auth", "./db", ""));
    let batch = Driver::resolve_serial(&single, &settings).unwrap();
    let rows = &batch.outcomes[&RepoPath::new("src/workspace.ts").unwrap()]
        .as_ref()
        .unwrap()
        .members
        .batch
        .calls
        .rows;
    assert!(
        rows.iter()
            .any(|r| r.classified.site.kind() == SiteKind::Guard)
    );
}

#[test]
fn pol_res_policy_version_is_the_written_one() {
    let text = policy_text("./auth", "./db", "");
    let written = *policy::parse(&text).unwrap().version();
    let strict = snapshot(&two_dirs(true), &text);
    let (restricted, report) = policy::selectors::restrict(&policy::parse(&text).unwrap(), &strict);
    assert!(!report["./auth"].single());
    assert_eq!(*restricted.version(), written);
    assert_eq!(
        cold::analyze(&strict).unwrap().inputs.policy_version,
        written
    );
    let parallel = Driver::new(2).unwrap().analyze(&strict, None).unwrap();
    assert_eq!(parallel.inputs.policy_version, written);
    let project = Driver::new(2)
        .unwrap()
        .analyze_project_observed(&project(&two_dirs(true), &text), None, |_, _| {})
        .unwrap();
    assert_eq!(project.analysis().unwrap().inputs.policy_version, written);
}

/// A `.js` importer of the selector in another directory is outside the strict
/// snapshot on the project route, but it still makes the selector ambiguous.
#[test]
fn pol_res_project_counts_every_captured_source() {
    let mut files = one_dir();
    files.push((
        "src/admin/routes.js",
        source("renameAdmin", Some("./auth"), "./db"),
    ));
    files.push(("src/admin/auth.js", AUTH.to_owned()));
    let report = Driver::new(2)
        .unwrap()
        .analyze_project_observed(
            &project(&files, &policy_text("./auth", "./db", "")),
            None,
            |_, _| {},
        )
        .unwrap();
    let rows = states(report.analysis().unwrap());
    // The .js importer is not analyzed on the strict route, but its "./auth"
    // names another module, so the guard rule is dropped for workspace.ts too.
    assert_eq!(
        rows,
        vec![(
            "src/workspace.ts".to_owned(),
            "renameWorkspace".to_owned(),
            opaque()
        )]
    );
}

fn shared_report(
    grammar: Grammar,
    file: &str,
    text: &str,
    policy: &policy::Policy,
    rules: &str,
) -> Report {
    let path = RepoPath::new(file).unwrap();
    let empty = Snapshot::new(
        Default::default(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), rules),
    );
    let inputs = cold::analyze(&empty).unwrap().inputs;
    shared::report(grammar, &path, text.as_bytes(), policy, inputs).unwrap()
}

fn js_rules(a: &str, b: &str) -> String {
    policy_text("./auth", "./db", "")
        .replace("src/workspace.ts", a)
        .replace("src/admin/routes.ts", b)
}

#[test]
fn pol_res_js_cross_dir_guard_is_not_eum() {
    let rules = js_rules("src/workspace.js", "src/admin/routes.js");
    let parsed = policy::parse(&rules).unwrap();
    let mut files: Files = vec![
        (
            "src/workspace.js",
            source("renameWorkspace", Some("./auth"), "./db"),
        ),
        ("src/auth.js", AUTH.to_owned()),
        ("src/db.js", DB.to_owned()),
    ];
    let (single, kept) = policy::selectors::restrict(&parsed, &snapshot(&files, &rules));
    // One module, but the TypeScript export index skips .js files
    // (Unindexable(SkippedFile)), so the export check fails closed even here.
    assert!(kept["./auth"].single(), "{kept:?}");
    assert_eq!(kept["./auth"].removed.len(), 1, "{kept:?}");
    let control = shared_report(
        Grammar::Javascript,
        "src/workspace.js",
        &files[0].1,
        &single,
        &rules,
    );
    files.push((
        "src/admin/routes.js",
        source("renameAdmin", Some("./auth"), "./db"),
    ));
    files.push(("src/admin/auth.js", AUTH.to_owned()));
    files.push(("src/admin/db.js", DB.to_owned()));
    let (restricted, dropped) = policy::selectors::restrict(&parsed, &snapshot(&files, &rules));
    assert_eq!(dropped["./auth"].modules.len(), 2, "{dropped:?}");
    assert_eq!(dropped["./auth"].removed.len(), 1, "{dropped:?}");
    let mut rows = vec![];
    for (file, i) in [("src/workspace.js", 0), ("src/admin/routes.js", 3)] {
        let as_written = shared_report(Grammar::Javascript, file, &files[i].1, &parsed, &rules);
        let after = shared_report(Grammar::Javascript, file, &files[i].1, &restricted, &rules);
        rows.push((states(&as_written), states(&after)));
    }
    // The exported functions bind on the shared JavaScript route, but the
    // route still cannot establish this cross-directory shape, so this is a
    // tripwire: the rows are pinned and none is EUM.
    let shared_unknown = || TaskState::Unknown(vec![UnknownCause::UnsupportedConstruct]);
    let row = |f: &str, n: &str| vec![(f.to_owned(), n.to_owned(), shared_unknown())];
    assert_eq!(states(&control), row("src/workspace.js", "renameWorkspace"));
    assert_eq!(
        rows[0],
        (
            row("src/workspace.js", "renameWorkspace"),
            row("src/workspace.js", "renameWorkspace")
        )
    );
    assert_eq!(
        rows[1],
        (
            row("src/admin/routes.js", "renameAdmin"),
            row("src/admin/routes.js", "renameAdmin")
        )
    );
}

#[test]
fn pol_res_ts_require_cross_dir_guard_is_not_eum() {
    let require = |name: &str| {
        format!(
            "import auth = require(\"./auth\");\nimport {{ saveWorkspace }} from \"./db\";\nexport async function {name}(user, ws, name) {{\n    await auth.requireWorkspaceAdmin(user, ws);\n    await saveWorkspace(ws, {{ name }});\n}}\n"
        )
    };
    let mut files = two_dirs(true);
    files[0].1 = require("renameWorkspace");
    files[1].1 = require("renameAdmin");
    let routes = all_routes(&files, &policy_text("./auth", "./db", ""));
    expect(
        &routes,
        &[
            ("src/admin/routes.ts", "renameAdmin", opaque()),
            ("src/workspace.ts", "renameWorkspace", opaque()),
        ],
    );
}

#[test]
fn pol_res_py_sibling_package_guard_is_not_eum() {
    let py = |name: &str| {
        format!(
            "from .auth import require_admin\nfrom .db import save_workspace\n\nasync def {name}(user, ws, name):\n    await require_admin(user, ws)\n    await save_workspace(ws, name)\n"
        )
    };
    let rules = policy_text(".auth", ".db", "")
        .replace("src/workspace.ts", "app/workspace.py")
        .replace("src/admin/routes.ts", "app/admin/routes.py")
        .replace("requireWorkspaceAdmin", "require_admin")
        .replace("saveWorkspace", "save_workspace")
        .replace("renameWorkspace", "rename_workspace")
        .replace("renameAdmin", "rename_admin");
    let parsed = policy::parse(&rules).unwrap();
    let auth = "async def require_admin(user, ws):\n    pass\n".to_owned();
    let db = "async def save_workspace(ws, name):\n    pass\n".to_owned();
    let mut files: Files = vec![
        ("app/__init__.py", String::new()),
        ("app/workspace.py", py("rename_workspace")),
        ("app/auth.py", auth.clone()),
        ("app/db.py", db.clone()),
    ];
    let (single, report) = policy::selectors::restrict(&parsed, &snapshot(&files, &rules));
    // The resolver finds app/auth.py, but no export graph covers Python
    // modules, so the export check fails closed and the guard is dropped.
    assert!(
        report[".auth"].single() && report[".auth"].removed.len() == 1,
        "{report:?}"
    );
    let control_routes = all_routes(&files, &rules);
    let as_written = shared_report(
        Grammar::Python,
        "app/workspace.py",
        &files[1].1,
        &parsed,
        &rules,
    );
    let control = shared_report(
        Grammar::Python,
        "app/workspace.py",
        &files[1].1,
        &single,
        &rules,
    );
    files.push(("app/admin/__init__.py", String::new()));
    files.push(("app/admin/routes.py", py("rename_admin")));
    files.push(("app/admin/auth.py", auth));
    files.push(("app/admin/db.py", db));
    let (restricted, _) = policy::selectors::restrict(&parsed, &snapshot(&files, &rules));
    let twin_routes = all_routes(&files, &rules);
    let admin = shared_report(
        Grammar::Python,
        "app/admin/routes.py",
        &files[5].1,
        &parsed,
        &rules,
    );
    let admin_after = shared_report(
        Grammar::Python,
        "app/admin/routes.py",
        &files[5].1,
        &restricted,
        &rules,
    );
    // These Python sources produce no obligation on the three strict routes,
    // and the shared route gives UnsupportedConstruct even as written, so no
    // control reaches EUM here: this row is a tripwire.
    for route in control_routes.iter().chain(&twin_routes) {
        assert!(route.is_empty(), "{route:?}");
    }
    let unsupported = |f: &str, n: &str| {
        vec![(
            f.to_owned(),
            n.to_owned(),
            TaskState::Unknown(vec![UnknownCause::UnsupportedConstruct]),
        )]
    };
    assert_eq!(
        states(&as_written),
        unsupported("app/workspace.py", "rename_workspace")
    );
    assert_eq!(
        states(&control),
        unsupported("app/workspace.py", "rename_workspace")
    );
    assert_eq!(
        states(&admin),
        unsupported("app/admin/routes.py", "rename_admin")
    );
    assert_eq!(
        states(&admin_after),
        unsupported("app/admin/routes.py", "rename_admin")
    );
}

/// Stop-condition probe: Ruby on the shared route with a relative guard
/// selector that names two files. Neither the policy as written nor the
/// restricted policy may give EUM.
#[test]
fn pol_res_rb_require_relative_probe_is_not_eum() {
    let rules = js_rules("src/workspace.rb", "src/admin/routes.rb");
    let parsed = policy::parse(&rules).unwrap();
    let rb = |name: &str| {
        format!(
            "require_relative \"./auth\"\nrequire_relative \"./db\"\n\ndef {name}(user, ws, name)\n  requireWorkspaceAdmin(user, ws)\n  saveWorkspace(ws, name)\nend\n"
        )
    };
    let auth = "def requireWorkspaceAdmin(user, ws)\nend\n".to_owned();
    let db = "def saveWorkspace(ws, name)\nend\n".to_owned();
    let files: Files = vec![
        ("src/workspace.rb", rb("renameWorkspace")),
        ("src/auth.rb", auth.clone()),
        ("src/db.rb", db.clone()),
        ("src/admin/routes.rb", rb("renameAdmin")),
        ("src/admin/auth.rb", auth),
        ("src/admin/db.rb", db),
    ];
    let (restricted, report) = policy::selectors::restrict_project(
        &parsed,
        &project(&files, &rules),
        snapshot(&files, &rules).policy(),
    );
    assert_eq!(report["./auth"].removed.len(), 1, "{report:?}");
    for (file, i) in [("src/workspace.rb", 0), ("src/admin/routes.rb", 3)] {
        for policy in [&parsed, &restricted] {
            let rows = states(&shared_report(
                Grammar::Ruby,
                file,
                &files[i].1,
                policy,
                &rules,
            ));
            // Measured: the shared Ruby route cannot establish this shape, so
            // the row is a tripwire pinned at its exact Unknown causes.
            let name = if i == 0 {
                "renameWorkspace"
            } else {
                "renameAdmin"
            };
            let unknown = TaskState::Unknown(vec![
                UnknownCause::InterproceduralNotSupported,
                UnknownCause::UnsupportedConstruct,
            ]);
            assert_eq!(
                rows,
                vec![(file.to_owned(), name.to_owned(), unknown)],
                "{file}"
            );
        }
    }
}

/// Neutral Python rules for the promoted shared route. `guard` and `sink` are
/// the `module` values. The legacy guard only defines the predicate.
fn promoted_py_rules(guard: &str, sink: &str) -> String {
    format!(
        r#"schema_version = 0
[[entrypoint]]
match = {{ file = "app/workspace.py", export = "rename_workspace" }}
principal = "param:0"
[[entrypoint]]
match = {{ file = "app/admin/routes.py", export = "rename_admin" }}
principal = "param:0"
[[guard]]
callee = {{ lang = "python", module = "{guard}", name = "require_admin" }}
kind = "throws"
establishes = {{ pred = "WorkspaceAdmin", args = ["arg:0", "arg:1"] }}
[[guard]]
callee = {{ import = "authlib", name = "require_admin" }}
kind = "throws"
establishes = {{ pred = "WorkspaceAdmin", args = ["arg:0", "arg:1"] }}
[[implies]]
from = "WorkspaceAdmin(p, r)"
to = "Allowed(p, 'update', r)"
[[loader]]
callee = {{ import = "acme.rows", name = "load_workspace" }}
returns_row = {{ table = "workspaces", key_arg = 0 }}
[[sink]]
callee = {{ lang = "python", module = "{sink}", name = "save_workspace" }}
action = "update"
resource = "arg:0"
"#
    )
}

fn promoted_py_route(guard: &str, sink: &str, name: &str) -> String {
    format!(
        "from {guard} import require_admin\nfrom {sink} import save_workspace\nfrom acme.rows import load_workspace\n\n\ndef {name}(user, key, name):\n    ws = load_workspace(key)\n    require_admin(user, ws)\n    save_workspace(ws, name)\n"
    )
}

/// (file, function, state) of every shared-route obligation.
fn promoted_states(files: &Files, rules: &str) -> Vec<(String, String, TaskState)> {
    let report = cold::analyze_project_promoted(
        &project(files, rules),
        &Promotion::explicit(&[Grammar::Python]),
    )
    .unwrap();
    let mut rows = Vec::new();
    for file in report.shared().values() {
        assert_eq!(file.failure, None);
        rows.extend(states(file.report.as_ref().unwrap()));
    }
    rows.sort_by(|a, b| {
        (&a.0, &a.1, format!("{:?}", a.2)).cmp(&(&b.0, &b.1, format!("{:?}", b.2)))
    });
    rows
}

/// Promoted Python on the shared route. The projected policy carries the
/// relative guard module `.auth`, which names app/auth.py from app/ and
/// app/admin/auth.py from app/admin/. Neither route may be EUM.
#[test]
fn pol_res_promoted_py_cross_dir_guard_is_not_eum() {
    let auth = "def require_admin(user, ws):\n    pass\n".to_owned();
    let db = "def save_workspace(ws, name):\n    pass\n".to_owned();
    let one = |guard: &str, sink: &str| -> Files {
        vec![
            ("app/__init__.py", String::new()),
            (
                "app/workspace.py",
                promoted_py_route(guard, sink, "rename_workspace"),
            ),
            ("app/auth.py", auth.clone()),
            ("app/db.py", db.clone()),
        ]
    };
    let mut twin = one(".auth", ".db");
    twin.push(("app/admin/__init__.py", String::new()));
    twin.push((
        "app/admin/routes.py",
        promoted_py_route(".auth", ".db", "rename_admin"),
    ));
    twin.push(("app/admin/auth.py", auth.clone()));
    twin.push(("app/admin/db.py", db.clone()));
    let unsupported = || TaskState::Unknown(vec![UnknownCause::UnsupportedConstruct]);
    let row = |f: &str, n: &str, s: TaskState| (f.to_owned(), n.to_owned(), s);
    // Control on the same route: an absolute module is not a relative
    // selector, the restriction keeps it, and the route establishes.
    assert_eq!(
        promoted_states(
            &one("app.auth", "app.db"),
            &promoted_py_rules("app.auth", "app.db")
        ),
        [row("app/workspace.py", "rename_workspace", EUM)]
    );
    // One module through `.auth`: the shared Python route does not establish
    // through a relative import today (UnsupportedConstruct), with or without
    // the restriction, so no relative control reaches EUM. These two rows are
    // a tripwire: once the route learns relative imports, the twin must stay
    // non-EUM because the restriction drops the two-module selector.
    assert_eq!(
        promoted_states(&one(".auth", ".db"), &promoted_py_rules(".auth", ".db")),
        [row("app/workspace.py", "rename_workspace", unsupported())]
    );
    let twin_rows = promoted_states(&twin, &promoted_py_rules(".auth", ".db"));
    assert!(twin_rows.iter().all(|r| r.2 != EUM), "{twin_rows:?}");
    assert_eq!(
        twin_rows,
        [
            row("app/admin/routes.py", "rename_admin", unsupported()),
            row("app/workspace.py", "rename_workspace", unsupported()),
        ]
    );
}
