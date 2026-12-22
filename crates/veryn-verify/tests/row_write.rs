//! Which object a checked key stands for. A guard that checks an object says
//! something about the stored row with its key only if the object is that row,
//! or holds nothing but the key. An object that the handler fills itself is
//! neither: a check of it reads what the handler put there.
//!
//! The key that a statement takes from a checked object counts only if a declared loader returned
//! that object. For any other object the answer is `UnboundResource`, also for a correct handler.
//! Each such row stands beside one that is still a proof.
//!
//! The refused shapes assert only that there is no proof; the exact refusal is
//! not fixed here. Each test checks all its rows before it fails and lists
//! every wrong row with its state. Inert inputs.
use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, SourceFile, project::route_for,
    },
    task::{
        ResolvedClass::{EstablishedUnderModel, StaticCandidate},
        TaskState,
    },
};
use veryn_verify::cold::{analyze_project, classify_project_path};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Route {
    Ts,
    Js,
    Tsx,
    Py,
}
use Route::{Js, Py, Ts, Tsx};

const PROOF: TaskState = TaskState::Resolved(EstablishedUnderModel);
const FINDING: TaskState = TaskState::Resolved(StaticCandidate);

const GUARD: &str = r#"
[[guard]]
callee = { CALLEE }
kind = "KIND"
establishes = { pred = "WorkspaceAdmin", args = ["arg:0", "arg:1"] }
"#;

const RULES: &str = r#"
[[implies]]
from = "WorkspaceAdmin(p, r)"
to = "Allowed(p, 'update', r)"

[[predicate]]
name = "WorkspaceAdmin"
invalidated_by = ["field_write", "alias_mutation", "await"]

[[sink]]
callee = { import = "dblib", name = "db", method = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"

[sink.tables.workspaces]
key = "id"
action_for = { UPDATE = "update" }

[[sink]]
callee = { import = "dblib", name = "store" }
action = "update"
resource = "arg:0.id"
"#;

const LOADER: &str = r#"
[[loader]]
callee = { import = "dblib", name = "db", method = "loadWorkspace" }
returns_row = { table = "workspaces", key_arg = 0 }
"#;

/// The policy for `route`. Loader rules exist only for TypeScript. The guard
/// is asynchronous when `body` awaits it and synchronous otherwise.
fn rules(route: Route, body: &str) -> String {
    let kind = if body.contains("await require") {
        "async_throws"
    } else {
        "throws"
    };
    let (file, entry, guard, lang) = match route {
        Ts => ("a.ts", "updateWorkspace", "requireWorkspaceAdmin", ""),
        Js => (
            "a.js",
            "updateWorkspace",
            "requireWorkspaceAdmin",
            "javascript",
        ),
        Tsx => ("a.tsx", "updateWorkspace", "requireWorkspaceAdmin", "tsx"),
        Py => (
            "a.py",
            "update_workspace",
            "require_workspace_admin",
            "python",
        ),
    };
    let mut text = format!(
        "schema_version = 0\n\n[[entrypoint]]\nmatch = {{ file = \"{file}\", export = \"{entry}\" }}\nprincipal = \"param:0\"\n"
    );
    text += &GUARD.replace(
        "CALLEE",
        &format!("import = \"authlib\", name = \"{guard}\""),
    );
    if lang.is_empty() {
        text += LOADER;
    } else {
        let callee = format!("lang = \"{lang}\", module = \"authlib\", name = \"{guard}\"");
        text += &GUARD.replace("CALLEE", &callee);
    }
    (text + RULES).replace("KIND", kind)
}

/// The handler with `body`, one statement per line.
fn source(route: Route, body: &str) -> String {
    if route == Py {
        format!(
            "from authlib import require_workspace_admin\nfrom dblib import db\n\n\nasync def update_workspace(user, ws_id, other_id, name, flag, other, tools):\n    {}\n",
            body.replace('\n', "\n    ")
        )
    } else {
        format!(
            "import {{ requireWorkspaceAdmin }} from \"authlib\";\nimport {{ db, store }} from \"dblib\";\nimport {{ touch }} from \"./other\";\nexport async function updateWorkspace(user, wsId, otherId, name, flag, other, tools) {{\n{body}\n}}\n"
        )
    }
}

/// The state of the only obligation of the handler, from the project
/// analysis that the CLI runs.
fn state(route: Route, body: &str) -> TaskState {
    state_of(route, body, &source(route, body), &rules(route, body))
}

fn state_of(route: Route, body: &str, text: &str, policy: &str) -> TaskState {
    let found = states_of(route, body, text, policy);
    let [state] = found.as_slice() else {
        panic!("{route:?}, {} obligations: {body}", found.len());
    };
    state.clone()
}

/// The states of all obligations of the file.
fn states_of(route: Route, body: &str, text: &str, policy: &str) -> Vec<TaskState> {
    let file = match route {
        Ts => "a.ts",
        Js => "a.js",
        Tsx => "a.tsx",
        Py => "a.py",
    };
    let path = RepoPath::new(file).unwrap();
    let kind = route_for(&path, classify_project_path(&path));
    let grammar = kind.grammar().expect("grammar").clone();
    let entry = ProjectEntry::Captured(SourceFile::new(grammar, text.as_bytes()));
    let snapshot = ProjectSnapshot::new(
        Some(PolicySource::new(
            RepoPath::new("policy.toml").unwrap(),
            policy,
        )),
        [(CapturedPath::from_bytes(file.as_bytes()), entry)].into(),
        Default::default(),
    )
    .unwrap();
    let report = analyze_project(&snapshot).expect("report");
    assert_eq!(report.shared_failures().count(), 0, "{route:?}: {body}");
    let legacy = report.analysis().map_or(&[][..], |r| &r.obligations);
    let shared = report.shared().values().filter_map(|f| f.report.as_ref());
    legacy
        .iter()
        .chain(shared.flat_map(|r| &r.obligations))
        .map(|finding| finding.task.state.clone())
        .collect()
}

/// Check every row, then fail once with all rows that are wrong.
fn check(proven: bool, rows: impl IntoIterator<Item = (Route, String)>) {
    let mut wrong = Vec::new();
    let mut count = 0;
    for (route, body) in rows {
        count += 1;
        let found = state(route, &body);
        if (found == PROOF) != proven {
            wrong.push(format!(
                "{route:?} {found:?}: {}",
                body.replace('\n', " | ")
            ));
        }
    }
    assert!(count > 0, "no rows");
    let want = if proven { "lost proof" } else { "false proof" };
    assert!(
        wrong.is_empty(),
        "{want}, {} of {count} rows:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// Check that `cause` alone is the answer of every row, then fail once with all wrong rows.
fn unknown(cause: UnknownCause, rows: impl IntoIterator<Item = (Route, String)>) {
    let want = TaskState::Unknown(vec![cause]);
    let mut wrong = Vec::new();
    let mut count = 0;
    for (route, body) in rows {
        count += 1;
        let found = state(route, &body);
        if found != want {
            wrong.push(format!(
                "{route:?} {found:?}: {}",
                body.replace('\n', " | ")
            ));
        }
    }
    assert!(count > 0, "no rows");
    assert!(
        wrong.is_empty(),
        "expected {want:?}, {} of {count} rows:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// The handler filled the checked object. That is no proof, and also not the `UnboundResource`
/// of an object that holds nothing but the key.
fn filled(rows: impl IntoIterator<Item = (Route, String)>) {
    let harmless = TaskState::Unknown(vec![UnknownCause::UnboundResource]);
    let mut wrong = Vec::new();
    let mut count = 0;
    for (route, body) in rows {
        count += 1;
        let found = state(route, &body);
        if found == PROOF || found == harmless {
            wrong.push(format!(
                "{route:?} {found:?}: {}",
                body.replace('\n', " | ")
            ));
        }
    }
    assert!(count > 0, "no rows");
    assert!(
        wrong.is_empty(),
        "{} of {count}:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// The checked object is no row of a declared loader, so its key is not linked to the check.
fn unbound(rows: impl IntoIterator<Item = (Route, String)>) {
    unknown(UnknownCause::UnboundResource, rows);
}

const LOAD: &str = "const ws = await db.loadWorkspace(wsId);";

fn save(key: &str) -> String {
    format!("await db.query(\"UPDATE workspaces SET name = $1 WHERE id = $2\", [name, {key}]);")
}

/// The non-empty statements, one per line.
fn lines(parts: &[&str]) -> String {
    let kept: Vec<_> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
    kept.join("\n")
}

/// A guard that is not awaited on `checked`, then the sink with `key`.
fn checked(prefix: &str, checked: &str, key: &str) -> (Route, String) {
    let guard = format!("requireWorkspaceAdmin(user, {checked});");
    (Ts, lines(&[prefix, &guard, &save(key)]))
}

// An object that the handler builds is no stored row. A check of it reads the
// fields that the handler put there.
const BUILT: &str = "{ id: wsId, ownerId: user.id }";

#[test]
fn object_built_by_the_handler_is_not_a_row() {
    let mut rows = Vec::new();
    for prefix in [
        "const d = BUILT;",
        "const d = { id: wsId }; d.ownerId = user.id;",
        "const d = { id: wsId }; const e = d; e.ownerId = user.id;",
        "const d = { id: wsId }; if (flag) { d.ownerId = user.id; }",
        "const ws = await db.loadWorkspace(wsId); const d = flag ? ws : BUILT;",
        "const d = await BUILT;",
        "const box = { w: BUILT }; const d = box.w;",
        "const ws = await db.loadWorkspace(wsId); ws.w = BUILT; const d = ws.w;",
        "if (flag) { other.w = BUILT; } const d = other.w;",
        "const list = [BUILT]; const d = list[0];",
        "const list = [[BUILT]]; const d = list[0][0];",
        "const box = { l: [BUILT] }; const d = box.l[0];",
        "const list = [BUILT]; const b = flag ? list : other; const d = b[0];",
        "const box = { w: BUILT }; const b = flag ? box : other; const d = b.w;",
    ] {
        rows.push(checked(&prefix.replace("BUILT", BUILT), "d", "d.id"));
    }
    filled(rows);
}

/// A guard that ran earlier says nothing about what a later guard reads. The
/// field is written after the first guard and before the one that counts.
#[test]
fn object_filled_after_an_earlier_guard_is_not_a_row() {
    let fill = "d.ownerId = user.id;";
    let first = [
        "requireWorkspaceAdmin(user, d);",
        "requireWorkspaceAdmin(user, otherId);",
        "if (flag) { requireWorkspaceAdmin(user, otherId); }",
    ];
    let object = "const d = { id: wsId };";
    let after = |make: &str, last: &str| {
        first.map(|guard| checked(&format!("{make} {guard} {last}"), "d", "d.id"))
    };
    // The handler filled the object that it built, so its check is worth nothing.
    for (route, body) in after(object, fill) {
        assert_eq!(state(route, &body), FINDING, "{body}");
    }
    unbound(after(object, ""));
    // A loaded row is proven until the handler fills it.
    let row = "const d = await db.loadWorkspace(wsId);";
    check(false, after(row, fill));
    check(true, after(row, ""));
}

/// An asynchronous guard may read the object until it is awaited. The policy
/// here names no event that ends its fact, so only the rule for built objects
/// can refuse the write.
#[test]
fn object_filled_while_its_guard_is_pending_is_not_a_row() {
    let policy = rules(Ts, "await require").replace(
        "invalidated_by = [\"field_write\", \"alias_mutation\", \"await\"]",
        "invalidated_by = []\n[[predicate]]\nname = \"Allowed\"\ninvalidated_by = []",
    );
    assert_eq!(policy.matches("invalidated_by = []").count(), 2);
    let found = |make: &str, fill: &str| {
        let body = lines(&[
            make,
            "const p = requireWorkspaceAdmin(user, d);",
            fill,
            "await p;",
            &save("d.id"),
        ]);
        state_of(Ts, &body, &source(Ts, &body), &policy)
    };
    let fill = "d.ownerId = user.id;";
    let object = "const d = { id: wsId };";
    assert_eq!(found(object, fill), FINDING);
    assert_eq!(
        found(object, ""),
        TaskState::Unknown(vec![UnknownCause::UnboundResource])
    );
    let row = "const d = await db.loadWorkspace(wsId);";
    assert_ne!(found(row, fill), PROOF);
    assert_eq!(found(row, ""), PROOF);
}

#[test]
fn control_object_that_stands_for_its_key_stays_proven() {
    let built = format!("const d = {BUILT};");
    let object = "const d = { id: wsId };";
    let other = "const e = {}; e.x = 1;";
    let row = |rest: &str| format!("{LOAD}\n{rest}");
    let boxed = row(&format!("const box = {{ w: ws, by: {BUILT} }};"));
    let done = |checked: &str, key: &str| {
        let guard = format!("requireWorkspaceAdmin(user, {checked});");
        (Ts, lines(&[object, &guard, &save(key), "d.done = 1;"]))
    };
    // The key itself is checked, or a loaded row under one name.
    check(
        true,
        [
            checked(object, "wsId", "wsId"),
            checked(&built, "wsId", "wsId"),
            checked(&format!("{object} {other}"), "wsId", "wsId"),
            done("wsId", "wsId"),
            checked(&row("const list = [ws];"), "ws", "ws.id"),
            checked(&row("const box = { l: [ws] };"), "ws", "ws.id"),
            checked(&format!("{boxed} const d = box.w;"), "d", "d.id"),
        ],
    );
    // Correct handlers too, but no loader returned the object that gives the key.
    unbound([
        checked(object, "d", "d.id"),
        checked(&format!("{object} {other}"), "d", "d.id"),
        done("d", "d.id"),
    ]);
    // Correct as well. The key is read a second time, from a container or a built object.
    unknown(
        UnknownCause::MayMutation,
        [
            checked(&built, "d.id", "d.id"),
            checked(&row("const list = [ws];"), "list[0]", "list[0].id"),
            checked(&row("const box = { l: [ws] };"), "box.l[0]", "box.l[0].id"),
            checked(&boxed, "box.w", "box.w.id"),
        ],
    );
}

/// The object `d` that `prefix` makes is guarded, then used as the row of a
/// sink and as the key of a statement.
fn both_sinks(prefix: &str) -> [(Route, String); 2] {
    let guard = "requireWorkspaceAdmin(user, d);";
    [
        (Ts, lines(&[prefix, guard, "store(d);"])),
        checked(prefix, "d", "d.id"),
    ]
}

fn refuse(prefixes: &[&str]) {
    let rows = prefixes
        .iter()
        .flat_map(|prefix| both_sinks(&prefix.replace("BUILT", BUILT)));
    filled(rows);
}

/// Control for `refuse`: both sinks are proven for a loaded row.
#[test]
fn control_loaded_row_is_proven_at_both_sinks() {
    check(true, both_sinks("const d = await db.loadWorkspace(wsId);"));
}

#[test]
fn built_object_from_a_global_function_is_not_a_row() {
    refuse(&[
        "const d = Object.freeze(BUILT);",
        "const d = Object.seal(BUILT);",
        "const d = Object(BUILT);",
        "const d = structuredClone(BUILT);",
        "const d = await Promise.resolve(BUILT);",
        "const d = JSON.parse(JSON.stringify(BUILT));",
        "const d = Object.create(BUILT);",
    ]);
}

/// The policy declares neither function, so what it returns is no loaded row. The loaded row
/// itself is proven.
#[test]
fn loaded_row_from_a_global_function_is_unknown() {
    let row = |of: &str| checked(&format!("{LOAD}\nconst d = {of};"), "d", "d.id");
    unbound(["Object.freeze(ws)", "structuredClone(ws)"].map(row));
    check(true, [row("ws")]);
}

#[test]
fn object_mixed_by_a_global_function_is_not_a_row() {
    refuse(&[
        "const ws = await db.loadWorkspace(wsId); const d = Object.assign({}, ws, other);",
        "const ws = await db.loadWorkspace(wsId); const d = Object.assign(ws, other);",
        "const d = Object.assign({ id: wsId }, other);",
    ]);
}

#[test]
fn built_object_from_a_method_of_its_array_is_not_a_row() {
    refuse(&[
        "const d = [BUILT].find((x) => true);",
        "const d = [BUILT].pop();",
    ]);
    // Here the key of the statement has the answer of a harmless object. Only the other sink
    // still shows that the handler filled this one.
    let [object, key] = both_sinks(&format!("const d = [{BUILT}].map((x) => x)[0];"));
    filled([object]);
    unbound([key]);
}

#[test]
fn array_that_becomes_an_object_is_not_a_row() {
    let pairs = "[[\"id\", wsId], [\"ownerId\", user.id]]";
    let mut rows = vec![format!("const d = Object.fromEntries({pairs});")];
    for method in [
        "map((x) => x)",
        "filter((x) => x)",
        "slice()",
        "concat([])",
        "map((x) => x).filter((x) => x)",
    ] {
        rows.extend([
            format!("const d = Object.fromEntries({pairs}.{method});"),
            format!("const p = {pairs}; const q = p.{method}; const d = Object.fromEntries(q);"),
            format!("const b = {{ w: Object.fromEntries({pairs}.{method}) }}; const d = b.w;"),
            format!("const b = {{ p: {pairs} }}; const d = Object.fromEntries(b.p.{method});"),
        ]);
    }
    refuse(&rows.iter().map(String::as_str).collect::<Vec<_>>());
}

/// Nothing here says that the handler filled the object itself, but no rule declares the call.
#[test]
fn object_from_entries_of_a_parameter_is_unknown() {
    let row = |of: &str| checked(&format!("const d = {of};"), "d", "d.id");
    unbound(
        [
            "other",
            "Object.fromEntries(other)",
            "Object.fromEntries(other.map((x) => x))",
        ]
        .map(row),
    );
    // The key of a parameter is proven where the check is given the key.
    check(true, [checked("const d = other;", "d.id", "d.id")]);
}

/// Accepted losses (R595, R602). Each is correct code that the rules for built
/// objects refuse, beside a form that stays proven.
#[test]
fn correct_copies_and_wrapped_queries_are_unknown() {
    let load = "const load = async (q) => { return await other.find(q); };";
    for (body, proven, cause) in [
        (
            "const d = { ...ws };",
            "const d = ws;",
            UnknownCause::UnsupportedConstruct,
        ),
        (
            "const d = Object.assign({}, ws);",
            "const d = ws;",
            UnknownCause::OpaqueCall,
        ),
        (
            "const d = await loadRow(other, wsId);",
            "const d = await db.loadWorkspace(wsId);",
            UnknownCause::OpaqueCall,
        ),
        (
            "LOAD const d = await load({ id: wsId, active: true });",
            "const load = (i) => db.loadWorkspace(i); const d = await load(wsId);",
            UnknownCause::OpaqueCall,
        ),
    ] {
        let row = |text: &str| {
            let text = text.replace("LOAD", load);
            checked(
                &if text.contains("ws;") || text.contains("ws)") || text.contains("ws }") {
                    format!("{LOAD}\n{text}")
                } else {
                    text
                },
                "d",
                "d.id",
            )
        };
        let (route, text) = row(body);
        assert_eq!(
            state(route, &text),
            TaskState::Unknown(vec![cause]),
            "{text}"
        );
        check(true, [row(proven)]);
    }
}

#[test]
fn object_with_spread_content_is_not_a_row() {
    refuse(&[
        "const ws = await db.loadWorkspace(wsId); const d = { ...ws, ...other };",
        "const d = { ...other, id: wsId };",
        "const d = { id: wsId, ...other };",
    ]);
}

#[test]
fn object_with_a_computed_field_is_not_a_row() {
    refuse(&[
        "const d = { id: wsId }; d[flag] = user.id;",
        "const d = { id: wsId, [flag]: user.id };",
        "const d = { id: wsId }; const e = d; e[flag] = user.id;",
        "const d = { id: wsId }; const e = flag ? d : other; e[name] = user.id;",
    ]);
}

#[test]
fn other_forms_of_a_built_object_are_not_a_row() {
    refuse(&[
        "const d = { id: wsId, get ownerId() { return user.id; } };",
        "const d = { id: wsId, owns() { return true; } };",
        "const d = (BUILT as any);",
        "const ws = await db.loadWorkspace(wsId); const d = ws ?? BUILT;",
        "const { d } = { d: BUILT };",
    ]);
}

/// The helper built the object, and its summary does not name the fields it
/// wrote. That is a limit of the analysis, not a finding about the handler.
#[test]
fn object_built_by_a_helper_is_unknown() {
    let (route, body) = checked(
        "const make = (i) => ({ id: i }); const d = make(wsId);",
        "d",
        "d.id",
    );
    assert_eq!(
        state(route, &body),
        TaskState::Unknown(vec![UnknownCause::InterproceduralNotSupported]),
        "{body}"
    );
}

/// Check the exact state of every object `d` at both sinks, then fail once
/// with all rows that are wrong.
fn expect_at_both_sinks(want: &TaskState, prefixes: &[&str]) {
    let mut wrong = Vec::new();
    for prefix in prefixes {
        for (route, body) in both_sinks(&prefix.replace("BUILT", BUILT)) {
            let found = state(route, &body);
            if found != *want {
                wrong.push(format!("{found:?}: {}", body.replace('\n', " | ")));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "expected {want:?}, {} wrong rows:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// A call of an undeclared name may load the row or mix its arguments. A
/// handler that loads this way may be correct, so this is no finding.
#[test]
fn row_of_an_undeclared_load_on_one_branch_is_unknown() {
    expect_at_both_sinks(
        &TaskState::Unknown(vec![UnknownCause::OpaqueCall]),
        &[
            "const d = await cache?.find(wsId, other);",
            "const d = await cache?.find({ where: { id: wsId } });",
            "const d = flag ? await cache.find(wsId, other) : null;",
            "let d; if (flag) { d = await cache.find(wsId, other); }",
            "const d = flag ? await loadRow(wsId, other) : null;",
        ],
    );
}

/// What the handler puts in the object itself decides, also where another
/// branch loads the object through an undeclared name.
#[test]
fn object_built_on_one_branch_stays_a_finding() {
    expect_at_both_sinks(
        &FINDING,
        &[
            "const d = BUILT;",
            "const d = flag ? BUILT : null;",
            "const d = flag ? BUILT : await db.loadWorkspace(wsId);",
            "const d = flag ? BUILT : await cache.find(wsId);",
            "const d = flag ? await cache.find(wsId) : BUILT;",
            "const d = flag ? BUILT : await cache.find(wsId, other);",
            "const d = flag ? await cache.find(wsId, other) : BUILT;",
            "const b = BUILT; const d = flag ? b : Object.freeze(b);",
            "const b = BUILT; const d = flag ? Object.freeze(b) : b;",
        ],
    );
}

/// The same container is reached directly and behind an undeclared call. The
/// direct way decides, whichever branch comes first. The key of such an element
/// has no binding as a statement parameter, so only one sink is checked.
#[test]
fn built_element_reached_directly_and_behind_a_call_stays_a_finding() {
    for pick in [
        "flag ? l[0] : Object.freeze(l)[0]",
        "flag ? Object.freeze(l)[0] : l[0]",
        "flag ? l[name] : Object.freeze(l)[name]",
        "flag ? Object.freeze(l)[name] : l[name]",
    ] {
        let load = format!("const l = [{BUILT}]; const d = {pick};");
        let body = lines(&[&load, "requireWorkspaceAdmin(user, d);", "store(d);"]);
        assert_eq!(state(Ts, &body), FINDING, "{body}");
    }
}

/// An unknown load does not hide that the right check is missing.
#[test]
fn unchecked_row_of_an_undeclared_load_stays_a_finding() {
    let load = "const d = flag ? await cache.find(wsId, other) : null;";
    for guard in ["", "requireWorkspaceAdmin(user, otherId);"] {
        for sink in ["store(d);".to_owned(), save("d.id")] {
            let body = lines(&[load, guard, &sink]);
            assert_eq!(state(Ts, &body), FINDING, "{body}");
        }
    }
}

/// A helper that passes only the key to the sink needs a check of the key. A
/// check of the object does not cover it, whoever made the object.
#[test]
fn key_passed_on_by_a_helper_needs_its_own_check() {
    let policy = rules(Ts, "").replace("resource = \"arg:0.id\"", "resource = \"arg:0\"");
    assert!(policy.contains("resource = \"arg:0\""));
    let helpers = "function make(i) { return { id: i }; }\nfunction put(r) { store(r.id); }\n";
    let states = |load: &str, checked: &str| {
        let body = format!("{load}\nrequireWorkspaceAdmin(user, {checked});\nput(d);");
        let text = source(Ts, &body).replace("export async", &format!("{helpers}export async"));
        states_of(Ts, &body, &text, &policy)
    };
    for load in [
        "const d = await db.loadWorkspace(wsId);",
        "const d = make(wsId);",
    ] {
        let object = states(load, "d");
        assert!(object.contains(&FINDING), "{load} {object:?}");
        assert!(!object.contains(&PROOF), "{load} {object:?}");
    }
    // With the check of the key the call of the helper still stands between, but nothing is
    // missing. Without the helper it is a proof.
    let load = "const d = await db.loadWorkspace(wsId);";
    let between = TaskState::Unknown(vec![UnknownCause::MayMutation]);
    assert_eq!(states(load, "d.id"), [between]);
    let direct = |checked: &str| {
        let body = format!("{load}\nrequireWorkspaceAdmin(user, {checked});\nstore(d.id);");
        states_of(Ts, &body, &source(Ts, &body), &policy)
    };
    assert_eq!(direct("d.id"), [PROOF]);
    assert_eq!(direct("d"), [FINDING]);
}

/// Both limits are named where both matter.
#[test]
fn object_of_a_helper_or_an_undeclared_load_names_both_causes() {
    expect_at_both_sinks(
        &TaskState::Unknown(vec![
            UnknownCause::InterproceduralNotSupported,
            UnknownCause::OpaqueCall,
        ]),
        &[
            "const make = (i) => ({ id: i }); const d = flag ? make(wsId) : await cache?.find(wsId, other);",
        ],
    );
}

/// What a load without a rule returns is no loaded row. The same load is proven with a rule, also
/// where it is given an object that describes the query: that object is not the row that comes
/// back. An async function of the handler around a declared load costs the proof, and so does a
/// second argument of the loader or a row that is only a part of what the loader returned.
#[test]
fn row_of_an_undeclared_load_is_unknown() {
    for (undeclared, declared) in [
        (
            "const d = await other.find({ id: wsId, active: true });",
            "const d = await db.loadWorkspace({ id: wsId, active: true });",
        ),
        (
            "const d = await other.find({ where: { id: wsId }, take: 1 });",
            "const d = await db.loadWorkspace({ where: { id: wsId }, take: 1 });",
        ),
        (
            "const d = await other.find(wsId, { lock: true });",
            "const d = await db.loadWorkspace({ id: wsId, lock: true });",
        ),
        (
            "const d = other.find(wsId, { lock: true });",
            "const d = db.loadWorkspace({ id: wsId, lock: true });",
        ),
        (
            "const d = await touch(wsId, { lock: true });",
            "const d = await db.loadWorkspace({ id: wsId, lock: true });",
        ),
        (
            "const d = (await other.find({ id: wsId, active: true })) ?? (await db.loadWorkspace(wsId));",
            "const d = (await db.loadWorkspace({ id: wsId, active: true })) ?? (await db.loadWorkspace(wsId));",
        ),
        (
            "const make = (i) => ({ id: i, active: true }); const d = await other.find(make(wsId));",
            "const make = (i) => ({ id: i, active: true }); const d = await db.loadWorkspace(make(wsId));",
        ),
        (
            "const q = await other.query({ text: \"x\", values: [wsId] }); const d = q.rows[0];",
            "const d = await db.loadWorkspace({ text: \"x\", values: [wsId] });",
        ),
        (
            "const q = await other.query(\"x\", [wsId]); const d = q.rows.find((x) => x.id);",
            "const q = { row: await db.loadWorkspace(wsId) }; const d = q.row;",
        ),
        (
            "const load = async (q) => { return await other.find(q); }; const d = await load([wsId]);",
            "const load = (i) => db.loadWorkspace(i); const d = await load(wsId);",
        ),
        (
            "const load = async (i) => { return await db.loadWorkspace(i); }; const d = await load(wsId);",
            "const load = (i) => db.loadWorkspace(i); const d = await load(wsId);",
        ),
    ] {
        let row = checked(undeclared, "d", "d.id");
        if undeclared.contains("db.loadWorkspace(i)") {
            // The loader is declared, but the function around it is async.
            unknown(UnknownCause::ContextUnsupported, [row]);
        } else {
            unbound([row]);
        }
        check(true, [checked(declared, "d", "d.id")]);
    }
    unbound(
        [
            "const d = await db.loadWorkspace(wsId, { lock: true });",
            "const d = db.loadWorkspace(wsId, { lock: true });",
            "const q = await db.loadWorkspace({ text: \"x\", values: [wsId] }); const d = q.rows[0];",
            "const q = await db.loadWorkspace(wsId); const d = q.rows;",
        ]
        .map(|load| checked(load, "d", "d.id")),
    );
}

/// These languages refuse every object that the handler builds. A change of
/// the shared lowering must not open them without the rules above.
#[test]
fn built_object_is_not_a_row_in_other_languages() {
    let python = |checked: &str| {
        let body = format!(
            "d = {{\"id\": ws_id, \"owner_id\": user.id}}\nrequire_workspace_admin(user, {checked})\nawait db.query(\"UPDATE workspaces SET name = $1 WHERE id = $2\", [name, ws_id])"
        );
        (Py, body)
    };
    let script = |route: Route| {
        let (_, body) = checked(&format!("const d = {BUILT};"), "d", "d.id");
        (route, body)
    };
    check(false, [script(Tsx), script(Js), python("d")]);
    let plain = |route: Route| (route, checked("", "wsId", "wsId").1);
    let body = "require_workspace_admin(user, ws_id)\nawait db.query(\"UPDATE workspaces SET name = $1 WHERE id = $2\", [name, ws_id])";
    check(true, [plain(Tsx), plain(Js), (Py, body.to_owned())]);
}
