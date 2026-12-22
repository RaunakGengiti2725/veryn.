//! A guard that was given an object supports a write by a field of it only if the object
//! comes from a declared load. Inert inputs.
use std::collections::{BTreeMap, BTreeSet};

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
action_for = { UPDATE = "update", SELECT = "read" }

[sink.tables."crm.workspaces"]
key = "id"
action_for = { UPDATE = "update" }

[sink.tables.projects]
key = "id"
parent_key = "workspace_id"
alternate_keys = ["slug"]
action_for = { UPDATE = "update", INSERT = "update" }

[[sink]]
callee = { import = "dblib", name = "run" }
sql_arg = 1
params_arg = 2
dialect = "postgres"

[sink.tables.workspaces]
key = "id"
action_for = { UPDATE = "update" }

[[sink]]
callee = { import = "dblib", name = "removeProject" }
action = "update"
resource = "arg:0"

[[sink]]
callee = { import = "dblib", name = "store" }
action = "update"
resource = "arg:0.id"

[[sink]]
callee = { import = "dblib", name = "publish" }
action = "update"
resource = "arg:0"
"#;

const LOADER: &str = r#"
[[loader]]
callee = { import = "dblib", name = "db", method = "loadWorkspace" }
returns_row = { table = "workspaces", key_arg = 0 }

[[loader]]
callee = { import = "dblib", name = "db", method = "loadProject" }
returns_row = { table = "projects", key_arg = 0 }
"#;

/// The policy for `route`. Only TypeScript binds the loaders. The guard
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
    text += LOADER;
    if !lang.is_empty() {
        let callee = format!("lang = \"{lang}\", module = \"authlib\", name = \"{guard}\"");
        text += &GUARD.replace("CALLEE", &callee);
    }
    (text + RULES).replace("KIND", kind)
}

/// The handler with `body`, one statement per line.
fn source(route: Route, body: &str) -> String {
    let own: String = GIVERS
        .iter()
        .filter(|(name, _)| body.contains(&format!("{name}(")))
        .map(|(_, text)| format!("{text}\n"))
        .collect();
    let helpers = own + if route == Ts { HELPERS } else { "" };
    if route == Py {
        format!(
            "from authlib import require_workspace_admin\nimport json\nfrom dblib import db\nfrom other import parse_row, fetch_row, shared\n\n\nasync def update_workspace(user, ws_id, other_id, name, flag, other, tools):\n    {}\n",
            body.replace('\n', "\n    ")
        )
    } else {
        format!(
            "import {{ requireWorkspaceAdmin }} from \"authlib\";\nimport {{ db, run, removeProject, store, publish }} from \"dblib\";\nimport {{ parseRow, fetchRow, shared }} from \"./other\";\n{helpers}export async function updateWorkspace(user, wsId, otherId, name, flag, other, tools) {{\n{body}\n}}\n"
        )
    }
}

/// Helpers that load a row themselves, written into the file only if the handler calls them.
/// The name of one that gives its row to nobody ends in `_id` or is `g_need`.
const GIVERS: &[(&str, &str)] = &[
    (
        "g_err",
        "async function g_err(id) { const a = await db.loadWorkspace(id); if (a.off) { throw new Err(a); } }",
    ),
    (
        "g_err_id",
        "async function g_err_id(id) { const a = await db.loadWorkspace(id); if (a.off) { throw new Err(id); } }",
    ),
    (
        "g_need",
        "async function g_need(id) { const a = await db.loadWorkspace(id); if (!a) { throw new Error('none'); } return a; }",
    ),
    (
        "g_throw",
        "async function g_throw(id) { const a = await db.loadWorkspace(id); if (a.off) { throw a; } }",
    ),
    (
        "g_map",
        "const g_seen = new Map();\nasync function g_map(id) { const a = await db.loadWorkspace(id); g_seen.set(id, a); throw new Error('no'); }",
    ),
    (
        "g_map_id",
        "const g_ids = new Map();\nasync function g_map_id(id) { const a = await db.loadWorkspace(id); g_ids.set(id, 1); if (!a) { throw new Error('no'); } }",
    ),
    (
        "g_catch",
        "async function g_catch(id) { const a = await db.loadWorkspace(id); try { parseRow(1); } catch (e) { parseRow(a); } }",
    ),
    (
        "g_catch_id",
        "async function g_catch_id(id) { const a = await db.loadWorkspace(id); try { parseRow(1); } catch (e) { parseRow(id); } }",
    ),
    (
        "g_finally",
        "async function g_finally(id) { const a = await db.loadWorkspace(id); try { parseRow(1); } finally { parseRow(a); } }",
    ),
    (
        "g_finally_id",
        "async function g_finally_id(id) { const a = await db.loadWorkspace(id); try { parseRow(1); } finally { parseRow(id); } }",
    ),
    (
        "g_second",
        "function g_out(row) { parseRow(row); }\nasync function g_second(id) { const a = await db.loadWorkspace(id); g_out(a); }",
    ),
    (
        "g_second_id",
        "function g_none(row) { return row; }\nasync function g_second_id(id) { const a = await db.loadWorkspace(id); g_none(a); }",
    ),
    (
        "g_calls",
        "async function g_inner(id) { const a = await db.loadWorkspace(id); parseRow(a); }\nasync function g_calls(id) { await g_inner(id); }",
    ),
    (
        "g_calls_id",
        "async function g_quiet(id) { const a = await db.loadWorkspace(id); parseRow(id); }\nasync function g_calls_id(id) { await g_quiet(id); }",
    ),
    (
        "g_again",
        "async function g_again(id, n) { const a = await db.loadWorkspace(id); if (n) { parseRow(a); await g_again(id, 0); } }",
    ),
    (
        "g_object",
        "async function g_object(id) { const a = await db.loadWorkspace(id); parseRow({ a }); }",
    ),
    (
        "g_list",
        "async function g_list(id) { const a = await db.loadWorkspace(id); parseRow([a]); }",
    ),
    (
        "g_method",
        "async function g_method(id) { const a = await db.loadWorkspace(id); a.touch(); }",
    ),
    (
        "g_store",
        "async function g_store(id) { const a = await db.loadWorkspace(id); shared.row = a; }",
    ),
    (
        "g_closure",
        "async function g_closure(id) { const a = await db.loadWorkspace(id); shared.on(() => parseRow(a)); }",
    ),
    (
        "g_later",
        "function g_later(id) { shared.on(async () => { const a = await db.loadWorkspace(id); parseRow(a); }); }",
    ),
    (
        "g_later_id",
        "function g_later_id(id) { shared.on(async () => { const a = await db.loadWorkspace(id); parseRow(id); }); }",
    ),
    (
        "g_extra",
        "async function g_extra(id, box) { const a = await db.loadWorkspace(id, box); parseRow(box); }",
    ),
    (
        "g_promise",
        "async function g_promise(id) { const p = db.loadWorkspace(id); parseRow(p); await p; }",
    ),
    (
        "g_either",
        "async function g_either(id, row) { if (id) { return await db.loadWorkspace(id); } return row; }",
    ),
];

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

const HELPERS: &str = "async function audit(id) { const a = await db.loadWorkspace(id); parseRow(a); }\nasync function auditOne(id) { const a = await db.loadWorkspace(id); parseRow(1); }\nasync function show(id) { const a = await db.loadWorkspace(id); parseRow(a); return a; }\nasync function auditOther(id) { const a = await fetchRow(id); parseRow(a); }\nasync function touchOne(id) { const a = await db.loadWorkspace(id); a.owner = 7; }\nasync function touchBy(id, value) { const a = await db.loadWorkspace(id); a.owner = value; }\nfunction setOwner(row, value) { row.owner = value; }\nfunction setDeep(row, value) { setOwner(row, value); }\nfunction giveAway(row) { parseRow(row); }\nfunction ownerOf(row) { return row.owner; }\nasync function touchThrough(id, value) { const a = await db.loadWorkspace(id); setOwner(a, value); }\nasync function stored(id) { const a = await db.loadWorkspace(id); shared.row = a; return a; }\nasync function logged(id) { const a = await db.loadWorkspace(id); parseRow(1); return a; }\nasync function early(id) { const p = db.loadWorkspace(id); parseRow(p); return await p; }\nfunction sameRow(row) { return row; }\nasync function passed(id) { const a = await db.loadWorkspace(id); return sameRow(a); }\nasync function peek(id) { const a = await db.loadWorkspace(id); return a.name; }\nasync function find(id) { return await db.loadWorkspace(id); }\nasync function maybe(id, row) { if (id) { return row; } return await db.loadWorkspace(id); }\nasync function orNull(id) { const ws = await db.loadWorkspace(id); if (!ws) { return null; } return ws; }\nasync function change(user, row, name) { requireWorkspaceAdmin(user, row); await db.query(\"UPDATE workspaces SET name = $1 WHERE id = $2\", [name, row.id]); }\nasync function rename(row, name) { await db.query(\"UPDATE workspaces SET name = $1 WHERE id = $2\", [name, row.id]); }\n";

fn save(route: Route, key: &str) -> String {
    let end = if route == Py { "" } else { ";" };
    format!("await db.query(\"UPDATE workspaces SET name = $1 WHERE id = $2\", [name, {key}]){end}")
}

/// `load`, a check of `checked` and a write by `key`, in the spelling of the language.
fn row(route: Route, load: &str, checked: &str, key: &str) -> String {
    let guard = if route == Py {
        format!("require_workspace_admin(user, {checked})")
    } else {
        format!("requireWorkspaceAdmin(user, {checked});")
    };
    let parts = [load, &guard, &save(route, key)];
    let kept: Vec<_> = parts.into_iter().filter(|p| !p.is_empty()).collect();
    kept.join("\n")
}

/// Objects that do not come from a load, on TypeScript, with the checked object in `d`.
const OUTSIDE: &[&str] = &[
    "const d = other;",
    "const d = other.body;",
    "const d = other.input.row;",
    "const d = await other.json();",
    "const d = JSON.parse(name);",
    "const d = parseRow(name);",
    "const d = await fetchRow(wsId);",
    "const d = { id: wsId };",
    "const d = shared;",
    "const d = shared.row;",
    "const ws = await db.loadWorkspace(wsId); const d = ws.parent;",
    "const ws = await db.loadWorkspace(wsId); const d = flag ? ws : other;",
    "let d = other; if (flag) { d = await db.loadWorkspace(wsId); }",
    "const d = await maybe(wsId, other);",
    "const d = await db.query(\"UPDATE workspaces SET name = $1 WHERE id = $2 RETURNING id\", [name, wsId]);",
];

/// What the client sent, in the columns of a selected row.
const SENT_COLUMNS: &[&str] = &[
    "SELECT id, $2 AS owner FROM workspaces WHERE id = $1",
    "SELECT $1 AS id, $2 AS owner FROM workspaces",
    "SELECT id, $2 FROM workspaces WHERE id = $1",
    "SELECT id, 'x' AS owner FROM workspaces WHERE id = $1",
    "SELECT id, owner FROM workspaces WHERE id = $1 UNION ALL SELECT $1, $2",
    "SELECT * FROM (SELECT $1 AS id, $2 AS owner) workspaces",
    "WITH workspaces AS (SELECT $1 AS id, $2 AS owner) SELECT id, owner FROM workspaces",
    "SELECT * FROM workspaces JOIN (VALUES ($1, $2)) AS v (id, owner) ON true",
];

/// Objects that come from a load, on every path.
const LOADED: &[&str] = &[
    "const d = await db.loadWorkspace(wsId);",
    "const ws = await db.loadWorkspace(wsId); const d = ws;",
    "let d = await db.loadWorkspace(wsId); if (flag) { d = await db.loadWorkspace(otherId); }",
    "const box = { w: await db.loadWorkspace(wsId) }; const d = box.w;",
    "const d = await find(wsId);",
    "const d = await orNull(wsId);",
    "const r = await db.query(\"SELECT id, name FROM workspaces WHERE id = $1\", [wsId]); const d = r.rows[0];",
    "const r = await db.query(\"SELECT id, name FROM workspaces WHERE id = $1\", [wsId]); const d = r[0];",
];

fn all() -> Vec<(&'static str, Route, String)> {
    let mut rows = Vec::new();
    for load in OUTSIDE {
        rows.push(("outside", Ts, row(Ts, load, "d", "d.id")));
        rows.push(("key", Ts, row(Ts, load, "d.id", "d.id")));
        rows.push((
            "both",
            Ts,
            row(
                Ts,
                &format!("{load}\nrequireWorkspaceAdmin(user, d.id);"),
                "d",
                "d.id",
            ),
        ));
        rows.push(("none", Ts, format!("{load}\n{}", save(Ts, "d.id"))));
        rows.push((
            "field-sink",
            Ts,
            format!("{load}\nrequireWorkspaceAdmin(user, d);\nstore(d);"),
        ));
        rows.push((
            "whole-sink",
            Ts,
            format!("{load}\nrequireWorkspaceAdmin(user, d);\npublish(d);"),
        ));
        rows.push((
            "lifted",
            Ts,
            format!("{load}\nawait change(user, d, name);"),
        ));
    }
    for load in LOADED {
        rows.push(("loaded", Ts, row(Ts, load, "d", "d.id")));
        rows.push(("loaded-key", Ts, row(Ts, load, "d.id", "d.id")));
        rows.push(("loaded-none", Ts, format!("{load}\n{}", save(Ts, "d.id"))));
        rows.push((
            "loaded-field-sink",
            Ts,
            format!("{load}\nrequireWorkspaceAdmin(user, d);\nstore(d);"),
        ));
        rows.push((
            "loaded-whole-sink",
            Ts,
            format!("{load}\nrequireWorkspaceAdmin(user, d);\npublish(d);"),
        ));
        rows.push((
            "loaded-lifted",
            Ts,
            format!("{load}\nawait change(user, d, name);"),
        ));
    }
    for sql in SENT_COLUMNS {
        let load =
            format!("const r = await db.query(\"{sql}\", [wsId, name]); const d = r.rows[0];");
        rows.push(("sent-column", Ts, row(Ts, &load, "d", "d.id")));
    }
    for load in [
        "let d = null; if (flag) { d = await db.loadWorkspace(wsId); }",
        "const r = await db.query(\"SELECT * FROM workspaces WHERE id = $1\", [wsId]); const d = r.rows[0];",
    ] {
        rows.push(("loaded", Ts, row(Ts, load, "d", "d.id")));
    }
    rows.push(("holder-given-first", Ts, row(Ts, "const ws = await db.loadWorkspace(wsId); const box = {}; parseRow(box); box.w = ws; const d = box.w;", "d", "d.id")));
    rows.push(("row-field-whole-sink", Ts, "const ws = await db.loadWorkspace(wsId);\nrequireWorkspaceAdmin(user, ws.meta);\npublish(ws.meta);".into()));
    rows.push(("holder-given-later", Ts, row(Ts, "const ws = await db.loadWorkspace(wsId); const box = { w: ws }; parseRow(box); const d = box.w;", "d", "d.id")));
    for (name, body) in [
        (
            "key-written-whole-sink",
            "const ws = await db.loadWorkspace(wsId);\nws.id = other.body;\nrequireWorkspaceAdmin(user, ws.id);\npublish(ws.id);",
        ),
        (
            "equal-whole-sink",
            "if (other.body !== other.doc) { return; }\nrequireWorkspaceAdmin(user, other.doc);\npublish(other.body);",
        ),
        (
            "equal-loaded-whole-sink",
            "const ws = await db.loadWorkspace(wsId);\nif (other.body !== ws) { return; }\nrequireWorkspaceAdmin(user, ws);\npublish(ws);",
        ),
        (
            "caller-check-lifted",
            "const d = other.body;\nrequireWorkspaceAdmin(user, d);\nawait rename(d, name);",
        ),
        (
            "loaded-caller-check-lifted",
            "const d = await db.loadWorkspace(wsId);\nrequireWorkspaceAdmin(user, d);\nawait rename(d, name);",
        ),
        (
            "spread-statement",
            "const r = await db.query(...other.args, \"SELECT id, name FROM workspaces WHERE id = $1\", [wsId]); const d = r.rows[0];\nrequireWorkspaceAdmin(user, d);\nstore(d);",
        ),
    ] {
        rows.push((name, Ts, body.into()));
    }
    // A check of a row of one table and a write to another, each with its right twin.
    const W: &str = "const ws = await db.loadWorkspace(wsId);";
    const P: &str = "const p = await db.loadProject(otherId);";
    let set = |column: &str, key: &str| {
        format!(
            "await db.query(\"UPDATE projects SET name = $1 WHERE {column} = $2\", [name, {key}]);"
        )
    };
    let check = |value: &str| format!("requireWorkspaceAdmin(user, {value});");
    for route in [Ts, Js, Tsx] {
        for (name, parts) in [
            ("table-row", [W, &check("ws"), &set("id", "ws.id")]),
            ("table-key", [W, &check("ws.id"), &set("id", "ws.id")]),
            (
                "table-other-field",
                [P, &check("p.owner"), &set("id", "p.owner")],
            ),
            ("table-row-right", [P, &check("p"), &set("id", "p.id")]),
            ("table-key-right", [P, &check("p.id"), &set("id", "p.id")]),
            (
                "table-param-right",
                ["", &check("wsId"), &set("id", "wsId")],
            ),
            (
                "table-param-field-right",
                ["", &check("other.body.id"), &set("id", "other.body.id")],
            ),
            (
                "table-sent-json-key",
                [
                    "const d = await other.json();",
                    &check("d.id"),
                    &set("id", "d.id"),
                ],
            ),
            ("table-alternate", [P, &check("p"), &set("slug", "p.slug")]),
            (
                "table-alternate-param",
                ["", &check("name"), &set("slug", "name")],
            ),
            (
                "table-merge",
                [
                    "let d = await db.loadProject(otherId); if (flag) { d = await db.loadWorkspace(wsId); }",
                    &check("d"),
                    &set("id", "d.id"),
                ],
            ),
        ] {
            rows.push((name, route, parts.join("\n").trim().into()));
        }
    }
    for (name, body) in [
        ("table-key-stored", format!("{W}\n{P}\np.id = ws.id;\n{}\n{}", check("p"), set("id", "p.id"))),
        ("table-key-stored-on-one-path", format!("{W}\n{P}\nif (flag) {{ p.id = ws.id; }}\n{}\n{}", check("p"), set("id", "p.id"))),
        ("table-owner-stored", format!("{P}\np.owner = user.id;\n{}\n{}", check("p"), set("id", "p.id"))),
        ("table-row-given-before", format!("{P}\nparseRow(p);\n{}\n{}", check("p"), set("id", "p.id"))),
        ("table-holder-key", format!("{W}\nconst o = {{ id: ws.id }};\n{}\n{}", check("o.id"), set("id", "o.id"))),
        ("table-holder-key-price", format!("{P}\nconst o = {{ id: p.id }};\n{}\n{}", check("o.id"), set("id", "o.id"))),
        ("table-parent", format!("{}\nawait db.query(\"INSERT INTO projects (workspace_id, name) VALUES ($1, $2)\", [wsId, name]);", check("wsId"))),
        ("table-lifted", format!("{P}\n{}\nawait rename(p, name);", check("p"))),
        ("table-lifted-key", format!("{P}\n{}\nawait rename(p, name);", check("p.id"))),
        ("table-select", "const r = await db.query(\"SELECT id, name FROM workspaces WHERE id = $1\", [wsId]); const d = r.rows[0];\nrequireWorkspaceAdmin(user, d);\nawait db.query(\"UPDATE projects SET name = $1 WHERE id = $2\", [name, d.id]);".into()),
        ("table-helper", format!("const d = await find(wsId);\n{}\n{}", check("d"), set("id", "d.id"))),
    ] {
        rows.push((name, Ts, body));
    }
    for route in [Ts, Js, Tsx] {
        for (helper, _) in GIVERS {
            let right = helper.ends_with("_id") || *helper == "g_need";
            let name = if right { "giver-right" } else { "giver" };
            let call = match *helper {
                "g_again" => "await g_again(wsId, 1);".to_string(),
                "g_extra" => "await g_extra(wsId, other);".to_string(),
                "g_either" => "const a = await g_either(wsId, other);\nparseRow(a);".to_string(),
                _ => format!("await {helper}(wsId);"),
            };
            rows.push((
                name,
                route,
                row(route, &format!("{call}\n{W}"), "ws", "ws.id"),
            ));
            rows.push((
                if right {
                    "giver-after-load-right"
                } else {
                    "giver-after-load"
                },
                route,
                row(route, &format!("{W}\n{call}"), "ws", "ws.id"),
            ));
        }
        rows.push((
            "giver-returns-price",
            route,
            row(route, "const d = await g_need(wsId);", "d", "d.id"),
        ));
        // A local helper that loads for itself and whose result nobody else gets.
        rows.push((
            "giver-either-right",
            route,
            row(
                route,
                &format!("const a = await g_either(otherId, other);\n{W}"),
                "ws",
                "ws.id",
            ),
        ));
        rows.push((
            "giver-closure-in-handler",
            route,
            row(route, &format!("other.on(async () => {{ const a = await db.loadWorkspace(wsId); parseRow(a); }});\nawait fetchRow(1);\n{W}"), "ws", "ws.id"),
        ));
    }
    // Two parts of one loaded result may be the same object. The sink is a SQL statement or
    // an explicit one, for the object or for a field of it.
    for write in [set("id", "d.id"), "store(d);".into(), "publish(d);".into()] {
        for change in ["a.owner = user.id;", "q.a.owner = user.id;", "parseRow(a);"] {
            rows.push((
                "parts-changed",
                Ts,
                format!(
                    "const q = await db.loadWorkspace(wsId); const a = q.a; const d = q.r;\n{change}\n{}\n{write}",
                    check("d")
                ),
            ));
        }
    }
    // An alternate and a parent key: the bound value itself is checked, or a key that was
    // read from a row of some table.
    let insert = |key: &str| {
        format!(
            "await db.query(\"INSERT INTO projects (workspace_id, name) VALUES ($1, $2)\", [{key}, name]);"
        )
    };
    for route in [Ts, Js, Tsx] {
        for (name, load, key, parent) in [
            ("bound-parent-param-right", "", "wsId", true),
            ("bound-parent-param-field-right", "", "other.id", true),
            ("bound-alternate-param-field-right", "", "other.slug", false),
            ("bound-parent-key-of-own-table", P, "p.id", true),
            ("bound-alternate-key-of-other-table", W, "ws.id", false),
            ("bound-alternate-key-of-own-table", P, "p.id", false),
            ("bound-parent-loaded-price", W, "ws.id", true),
            ("bound-alternate-loaded-price", P, "p.slug", false),
            ("bound-parent-param-other-checked", "", "otherId", true),
        ] {
            let checked = if name == "bound-parent-param-other-checked" {
                "wsId"
            } else {
                key
            };
            let write = if parent {
                insert(key)
            } else {
                set("slug", key)
            };
            rows.push((
                name,
                route,
                [load, &check(checked), &write].join("\n").trim().into(),
            ));
        }
    }
    // An argument that the policy does not name may be an object that holds the row.
    let select = "SELECT id, name FROM workspaces WHERE id = $1";
    for route in [Ts, Js, Tsx] {
        for (name, load) in [
            (
                "extra-select",
                format!(
                    "const o = {{ row: 0 }};\nconst q = db.query(\"{select}\", [wsId], o);\nparseRow(o);\nconst d = q.rows[0];"
                ),
            ),
            (
                "extra-select-awaited",
                format!(
                    "const q = await db.query(\"{select}\", [wsId], other);\nparseRow(other);\nconst d = q.rows[0];"
                ),
            ),
            (
                "extra-select-constant-right",
                format!(
                    "const q = await db.query(\"{select}\", [wsId], true);\nconst d = q.rows[0];"
                ),
            ),
            (
                "extra-select-right",
                format!("const q = await db.query(\"{select}\", [wsId]);\nconst d = q.rows[0];"),
            ),
            (
                "extra-loader",
                "const d = await db.loadWorkspace(wsId, other);\nparseRow(other);".to_string(),
            ),
            (
                "extra-loader-constant-right",
                "const d = await db.loadWorkspace(wsId, true);".to_string(),
            ),
            (
                "extra-loader-right",
                "const d = await db.loadWorkspace(wsId);".to_string(),
            ),
            (
                "price-extra-loader-value",
                "const d = await db.loadWorkspace(wsId, name);".to_string(),
            ),
        ] {
            rows.push((name, route, row(route, &load, "d", "d.id")));
        }
    }
    rows.push(("extra-loader-key-whole-sink", Ts, "const ws = await db.loadWorkspace(wsId, other);\nparseRow(other);\nrequireWorkspaceAdmin(user, ws.id);\npublish(ws.id);".into()));
    for (name, load) in [
        (
            "extra-select-awaited",
            format!(
                "q = await db.query(\"{select}\", [ws_id], other)\nparse_row(other)\nd = q.rows[0]"
            ),
        ),
        (
            "extra-select-constant-right",
            format!("q = await db.query(\"{select}\", [ws_id], True)\nd = q.rows[0]"),
        ),
        (
            "extra-select-right",
            format!("q = await db.query(\"{select}\", [ws_id])\nd = q.rows[0]"),
        ),
        (
            "extra-loader",
            "d = await db.loadWorkspace(ws_id, other)\nparse_row(other)".to_string(),
        ),
        (
            "extra-loader-constant-right",
            "d = await db.loadWorkspace(ws_id, True)".to_string(),
        ),
        (
            "extra-loader-right",
            "d = await db.loadWorkspace(ws_id)".to_string(),
        ),
    ] {
        rows.push((name, Py, row(Py, &load, "d", "d.id")));
    }
    // The result itself is checked, and the changes stand at each place around the loads.
    let track = "parseRow(o);";
    let one = "SELECT id, name FROM workspaces WHERE id = $1";
    for (name, body) in [
        (
            "extra-select-whole",
            format!(
                "const o = {{ row: 0 }};\nconst d = db.query(\"{one}\", [wsId], o);\n{track}\n{}\n{}",
                check("d"),
                save(Ts, "d.id")
            ),
        ),
        (
            "extra-select-whole-awaited",
            format!(
                "const o = {{ row: 0 }};\nconst d = await db.query(\"{one}\", [wsId], o);\n{track}\n{}\n{}",
                check("d"),
                save(Ts, "d.id")
            ),
        ),
        (
            "price-select-whole",
            format!(
                "const d = await db.query(\"{one}\", [wsId]);\n{}\n{}",
                check("d"),
                save(Ts, "d.id")
            ),
        ),
        (
            "twin-given-between",
            format!(
                "const a = await db.loadWorkspace(wsId);\nparseRow(a);\nconst d = await db.loadWorkspace(wsId);\n{}\n{}",
                check("d"),
                save(Ts, "d.id")
            ),
        ),
        (
            "twin-given-after-write-right",
            format!(
                "const a = await db.loadWorkspace(wsId);\nconst d = await db.loadWorkspace(wsId);\n{}\n{}\nparseRow(a);",
                check("d"),
                save(Ts, "d.id")
            ),
        ),
    ] {
        rows.push((name, Ts, body));
    }
    // A helper loads the same row and changes it or gives it away. Known wrong result for
    // twin-in-helper-undeclared only: the policy says that a declared loader returns a new
    // object at every call, and a helper that gets the object from a call that the policy
    // does not declare is not seen. A helper that only writes a field (twin-in-helper-writes-*)
    // is not covered by this rule but by the one for changes before the check.
    for (name, load) in [
        (
            "twin-in-helper",
            "const d = await db.loadWorkspace(wsId);\nawait audit(wsId);",
        ),
        (
            "twin-in-helper-first",
            "await audit(wsId);\nconst d = await db.loadWorkspace(wsId);",
        ),
        (
            "twin-in-helper-right",
            "const d = await db.loadWorkspace(wsId);\nawait peek(wsId);",
        ),
        (
            "twin-in-helper-constant-right",
            "await auditOne(wsId);\nconst d = await db.loadWorkspace(wsId);",
        ),
        (
            "twin-in-helper-writes-constant",
            "await touchOne(wsId);\nconst d = await db.loadWorkspace(wsId);",
        ),
        (
            "twin-in-helper-writes-parameter",
            "await touchBy(wsId, user.id);\nconst d = await db.loadWorkspace(wsId);",
        ),
        (
            "twin-in-helper-writes-through-helper",
            "await touchThrough(wsId, user.id);\nconst d = await db.loadWorkspace(wsId);",
        ),
        (
            "twin-in-helper-returned",
            "await show(wsId);\nconst d = await db.loadWorkspace(wsId);",
        ),
        (
            "twin-in-helper-undeclared",
            "await auditOther(wsId);\nconst d = await db.loadWorkspace(wsId);",
        ),
        (
            "twin-written-between",
            "const a = await db.loadWorkspace(wsId);\na.owner = otherId;\nconst d = await db.loadWorkspace(wsId);",
        ),
        (
            "twin-written-by-helper",
            "const a = await db.loadWorkspace(wsId);\nsetOwner(a, otherId);\nconst d = await db.loadWorkspace(wsId);",
        ),
        (
            "twin-written-nested",
            "const a = await db.loadWorkspace(wsId);\na.team.owner = otherId;\nconst d = await db.loadWorkspace(wsId);",
        ),
        (
            "twin-written-second-name",
            "const a = await db.loadWorkspace(wsId);\nconst b = a;\nb.owner = otherId;\nconst d = await db.loadWorkspace(wsId);",
        ),
        (
            "twin-written-two-helpers-deep",
            "const a = await db.loadWorkspace(wsId);\nsetDeep(a, otherId);\nconst d = await db.loadWorkspace(wsId);",
        ),
        (
            "twin-given-by-helper",
            "const a = await db.loadWorkspace(wsId);\ngiveAway(a);\nconst d = await db.loadWorkspace(wsId);",
        ),
        (
            "twin-read-by-helper-right",
            "const a = await db.loadWorkspace(wsId);\nownerOf(a);\nconst d = await db.loadWorkspace(wsId);",
        ),
        (
            "twin-undeclared-given",
            "const a = await fetchRow(wsId);\nconst d = await db.loadWorkspace(wsId);\nparseRow(a);",
        ),
        (
            "twin-undeclared-written",
            "const a = await fetchRow(wsId);\nconst d = await db.loadWorkspace(wsId);\na.owner = user.id;",
        ),
        (
            "twin-undeclared-right",
            "const a = await fetchRow(wsId);\nconst d = await db.loadWorkspace(wsId);",
        ),
    ] {
        rows.push((name, Ts, row(Ts, load, "d", "d.id")));
    }
    // A method that the policy does not name returns the object, awaited and not.
    for route in [Ts, Js, Tsx] {
        for load in [
            "const d = shared.setOwner(wsId);",
            "const d = await shared.setOwner(wsId);",
        ] {
            rows.push(("undeclared-method", route, row(route, load, "d", "d.id")));
        }
    }
    for load in [
        "d = shared.setOwner(ws_id)",
        "d = await shared.setOwner(ws_id)",
    ] {
        rows.push(("undeclared-method", Py, row(Py, load, "d", "d.id")));
    }
    // The row is taken out of a list by a pattern, guarded and unguarded.
    for route in [Ts, Js, Tsx, Py] {
        let (word, end, id, call) = if route == Py {
            ("", "", "ws_id", "fetch_row")
        } else {
            ("const ", ";", "wsId", "fetchRow")
        };
        for (name, load) in [
            (
                "pattern-undeclared",
                format!("{word}[d] = await {call}({id}){end}"),
            ),
            (
                "pattern-select-right",
                format!(
                    "{word}[d] = await db.query(\"SELECT id, name FROM workspaces WHERE id = $1\", [{id}]){end}"
                ),
            ),
        ] {
            rows.push((name, route, row(route, &load, "d", "d.id")));
            let bare = format!("{load}\n{}", save(route, "d.id"));
            rows.push(("pattern-unguarded", route, bare));
        }
    }
    // Two loads may return the same object.
    for route in [Ts, Js, Tsx] {
        for (name, load) in [
            (
                "twin-given",
                "const a = await db.loadWorkspace(wsId);\nconst d = await db.loadWorkspace(wsId);\nparseRow(a);",
            ),
            (
                "twin-written",
                "const a = await db.loadWorkspace(wsId);\nconst d = await db.loadWorkspace(wsId);\na.owner = user.id;",
            ),
            (
                "twin-merged",
                "const a = await db.loadWorkspace(wsId);\nlet m = other;\nif (flag) { m = a; }\nconst d = await db.loadWorkspace(wsId);\nparseRow(m);",
            ),
            (
                "twin-part",
                "const a = await db.loadWorkspace(wsId);\nconst d = await db.loadWorkspace(wsId);\nparseRow(a.meta);",
            ),
            (
                "twin-holder",
                "const a = await db.loadWorkspace(wsId);\nconst d = await db.loadWorkspace(wsId);\nparseRow({ a });",
            ),
            (
                "twin-select",
                "const q = await db.query(\"SELECT id, name FROM workspaces WHERE id = $1\", [wsId]);\nconst d = await db.loadWorkspace(wsId);\nparseRow(q.rows[0]);",
            ),
            (
                "twin-right",
                "const a = await db.loadWorkspace(otherId);\nconst d = await db.loadWorkspace(wsId);",
            ),
            (
                "twin-other-table-price",
                "const a = await db.loadProject(otherId);\nconst d = await db.loadWorkspace(wsId);\nparseRow(a);",
            ),
        ] {
            rows.push((name, route, row(route, load, "d", "d.id")));
        }
    }
    for (name, load) in [
        (
            "twin-given",
            "a = await db.loadWorkspace(ws_id)\nd = await db.loadWorkspace(ws_id)\nparse_row(a)",
        ),
        (
            "twin-written",
            "a = await db.loadWorkspace(ws_id)\nd = await db.loadWorkspace(ws_id)\na.owner = user.id",
        ),
        (
            "twin-right",
            "a = await db.loadWorkspace(other_id)\nd = await db.loadWorkspace(ws_id)",
        ),
        (
            "twin-other-table-price",
            "a = await db.loadProject(other_id)\nd = await db.loadWorkspace(ws_id)\nparse_row(a)",
        ),
    ] {
        rows.push((name, Py, row(Py, load, "d", "d.id")));
    }
    // Who else holds the row or its promise, at each kind of load.
    let select = "db.query(\"SELECT id, name FROM workspaces WHERE id = $1\", [wsId])";
    let loads = [
        (Ts, "db.loadWorkspace(wsId)", "const d = await p;"),
        (Js, "db.loadWorkspace(wsId)", "const d = await p;"),
        (Tsx, "db.loadWorkspace(wsId)", "const d = await p;"),
        (Ts, "find(wsId)", "const d = await p;"),
        (Ts, select, "const q = await p; const d = q.rows[0];"),
    ];
    for (route, load, wait) in loads {
        for (name, body) in [
            (
                "held-promise-given",
                format!("const p = {load};\nparseRow(p);\n{wait}"),
            ),
            (
                "held-promise-stored",
                format!("const p = {load};\nshared.p = p;\n{wait}"),
            ),
            (
                "held-promise-in-object-given",
                format!("const p = {load};\nparseRow({{ p }});\n{wait}"),
            ),
            (
                "held-promise-captured",
                format!("const p = {load};\nconst f = () => parseRow(p);\nother.on(f);\n{wait}"),
            ),
            (
                "held-row-given",
                format!("const p = {load};\n{wait}\nparseRow(d);"),
            ),
            (
                "held-row-stored-then-await",
                format!("const p = {load};\n{wait}\nshared.row = d;\nawait fetchRow(1);"),
            ),
            (
                "held-row-captured-then-await",
                format!(
                    "const p = {load};\n{wait}\nconst f = () => {{ d.owner = 1; }};\nother.on(f);\nawait fetchRow(1);"
                ),
            ),
            (
                "held-row-listed-then-await",
                format!("const p = {load};\n{wait}\nshared.list = [d];\nawait fetchRow(1);"),
            ),
            (
                "held-guard-result-written",
                format!(
                    "const p = {load};\n{wait}\nconst g = requireWorkspaceAdmin(user, d);\ng.owner = otherId;"
                ),
            ),
            ("held-right", format!("const p = {load};\n{wait}")),
            (
                "held-await-between-right",
                format!("const p = {load};\n{wait}\nawait fetchRow(1);"),
            ),
            (
                "held-key-given-price",
                format!("const p = {load};\n{wait}\nparseRow(d.id);\nawait fetchRow(1);"),
            ),
            (
                "held-body-first-right",
                format!("const body = await other.json();\nconst p = {load};\n{wait}"),
            ),
            (
                "held-body-parsed-price",
                format!(
                    "const body = await other.json();\nparseRow(body);\nconst p = {load};\n{wait}"
                ),
            ),
            (
                "held-param-written-price",
                format!("const p = {load};\n{wait}\nother.seen = 1;"),
            ),
        ] {
            rows.push((name, route, row(route, &body, "d", "d.id")));
        }
        let awaited = format!(
            "const p = {load};\n{wait}\nawait requireWorkspaceAdmin(user, d);\n{}",
            save(route, "d.id")
        );
        rows.push(("held-guard-awaited-right", route, awaited));
    }
    for (name, load) in [
        ("held-helper-stores", "const d = await stored(wsId);"),
        ("held-helper-gives", "const d = await show(wsId);"),
        ("held-helper-gives-promise", "const d = await early(wsId);"),
        ("held-helper-passes-price", "const d = await passed(wsId);"),
        ("held-helper-logs-price", "const d = await logged(wsId);"),
        (
            "held-inert-result-given",
            "const a = await db.loadWorkspace(wsId);\nparseRow(ownerOf(a));\nconst d = await db.loadWorkspace(wsId);",
        ),
        (
            "held-inert-result-written",
            "const a = await db.loadWorkspace(wsId);\nconst b = ownerOf(a);\nb.owner = otherId;\nconst d = await db.loadWorkspace(wsId);",
        ),
    ] {
        rows.push((name, Ts, row(Ts, load, "d", "d.id")));
    }
    // Ids that a call returns, and a table under another schema, each counted apart.
    let schema =
        "await db.query(\"UPDATE crm.workspaces SET name = $1 WHERE id = $2\", [name, ws.id]);";
    for (name, body) in [
        (
            "price-number",
            format!(
                "const id = Number(wsId);\n{}\n{}",
                check("id"),
                set("id", "id")
            ),
        ),
        (
            "price-string",
            format!(
                "const id = String(other.params.id);\n{}\n{}",
                check("id"),
                set("id", "id")
            ),
        ),
        (
            "price-parse-int",
            format!(
                "const id = parseInt(wsId, 10);\n{}\n{}",
                check("id"),
                set("id", "id")
            ),
        ),
        (
            "price-unknown-call-key",
            format!(
                "const d = await fetchRow(wsId);\n{}\n{}",
                check("d.id"),
                set("id", "d.id")
            ),
        ),
        ("price-schema", format!("{W}\n{}\n{schema}", check("ws"))),
        // The rule of an explicit sink names no table, so nothing can be compared.
        (
            "explicit-other-table-key",
            format!("{W}\n{}\nremoveProject(ws.id);", check("ws.id")),
        ),
        (
            "explicit-other-table-row-checked",
            format!("{W}\n{}\nremoveProject(ws.id);", check("ws")),
        ),
        (
            "explicit-other-table-field",
            format!("{P}\n{}\nstore(p);", check("p")),
        ),
        (
            "spread-moves-statement",
            format!(
                "const r = await run(...other.args, \"SELECT id, name FROM workspaces WHERE id = $1\", [wsId]); const d = r.rows[0];\n{}\nstore(d);",
                check("d")
            ),
        ),
        (
            "spread-moves-statement-right",
            format!(
                "const r = await run(db, \"SELECT id, name FROM workspaces WHERE id = $1\", [wsId]); const d = r.rows[0];\n{}\nstore(d);",
                check("d")
            ),
        ),
    ] {
        rows.push((name, Ts, body));
    }
    // The object comes from a load, its key does not.
    rows.push((
        "key-overwritten",
        Ts,
        row(
            Ts,
            "const d = await db.loadWorkspace(wsId); d.id = otherId;",
            "d",
            "d.id",
        ),
    ));
    // The checked object is what the client sent, the write uses the row with its id.
    rows.push((
        "sent-then-loaded",
        Ts,
        row(
            Ts,
            "const d = await db.loadWorkspace(other.body.id);",
            "other.body",
            "d.id",
        ),
    ));
    rows.push(("id-param", Ts, row(Ts, "", "wsId", "wsId")));
    rows.push((
        "id-param-whole-sink",
        Ts,
        "requireWorkspaceAdmin(user, wsId);\npublish(wsId);".into(),
    ));
    rows.push(("id-field-whole-sink", Ts, "const ws = await db.loadWorkspace(wsId);\nrequireWorkspaceAdmin(user, ws.id);\npublish(ws.id);".into()));
    for route in [Js, Tsx] {
        for load in [
            "const d = other;",
            "const d = other.body;",
            "const d = await other.json();",
            "const d = JSON.parse(name);",
            "const d = parseRow(name);",
            "const d = await fetchRow(wsId);",
            "const d = await db.loadWorkspace(wsId);",
        ] {
            rows.push(("other-language", route, row(route, load, "d", "d.id")));
            rows.push((
                "other-language-key",
                route,
                row(route, load, "d.id", "d.id"),
            ));
        }
        rows.push((
            "other-language-select",
            route,
            row(route, LOADED[6], "d", "d.id"),
        ));
    }
    for load in [
        "d = other",
        "d = other.body",
        "d = await other.json()",
        "d = json.loads(name)",
        "d = parse_row(name)",
        "d = await fetch_row(ws_id)",
        "d = await db.loadWorkspace(ws_id)",
    ] {
        rows.push(("other-language", Py, row(Py, load, "d", "d.id")));
        rows.push(("other-language-key", Py, row(Py, load, "d.id", "d.id")));
    }
    rows
}

/// How many obligations of the rows with one name are a proof, a finding, and `Unknown` for
/// no other reason than `UnboundResource`. The rest is Unknown for other reasons.
///
/// A name that ends in `right` is a correct program. One with `price` is a correct program
/// that this rule may refuse. `explicit-other-table-*` rests on
/// the policy, because an explicit sink names no table. `twin-in-helper-undeclared` is a KNOWN
/// WRONG proof: a helper changes an object of a call that the policy does not declare, and
/// the assumption is that a declared loader returns a new object at every call.
///
/// A call between the check and the write, a helper that checks or writes, and an awaited
/// result of an undeclared call are Unknown for reasons of their own (`MayMutation`,
/// `ContextUnsupported`), so such rows are counted in no column. This is also why
/// `loaded-lifted` has no proof: check and write in a helper have no proving form here.
/// In `both` the second check is a call that may change what the first one saw, and the
/// object given to the second one has no known origin.
const EXPECTED: &[(&str, Route, [usize; 3])] = &[
    ("outside", Ts, [0, 1, 15]),
    ("key", Ts, [3, 1, 12]),
    ("both", Ts, [0, 1, 15]),
    ("none", Ts, [0, 9, 2]),
    ("field-sink", Ts, [0, 1, 10]),
    ("whole-sink", Ts, [0, 1, 13]),
    ("lifted", Ts, [0, 1, 0]),
    ("loaded", Ts, [7, 3, 1]),
    ("loaded-key", Ts, [5, 2, 1]),
    ("loaded-none", Ts, [0, 7, 1]),
    ("loaded-field-sink", Ts, [6, 2, 0]),
    ("loaded-whole-sink", Ts, [6, 2, 0]),
    ("loaded-lifted", Ts, [0, 2, 0]),
    ("sent-column", Ts, [0, 2, 9]),
    ("holder-given-first", Ts, [0, 0, 0]),
    ("row-field-whole-sink", Ts, [0, 0, 1]),
    ("holder-given-later", Ts, [0, 0, 0]),
    ("key-written-whole-sink", Ts, [0, 0, 1]),
    ("equal-whole-sink", Ts, [0, 1, 0]),
    ("equal-loaded-whole-sink", Ts, [1, 0, 0]),
    ("caller-check-lifted", Ts, [0, 0, 0]),
    ("loaded-caller-check-lifted", Ts, [0, 0, 0]),
    ("spread-statement", Ts, [0, 0, 1]),
    ("table-row", Ts, [0, 0, 1]),
    ("table-key", Ts, [0, 0, 1]),
    ("table-other-field", Ts, [0, 0, 1]),
    ("table-row-right", Ts, [1, 0, 0]),
    ("table-key-right", Ts, [1, 0, 0]),
    ("table-param-right", Ts, [1, 0, 0]),
    ("table-param-field-right", Ts, [1, 0, 0]),
    ("table-sent-json-key", Ts, [0, 0, 1]),
    ("table-alternate", Ts, [0, 1, 0]),
    ("table-alternate-param", Ts, [1, 0, 0]),
    ("table-merge", Ts, [0, 0, 1]),
    ("table-row", Js, [0, 0, 1]),
    ("table-key", Js, [0, 0, 1]),
    ("table-other-field", Js, [0, 0, 0]),
    ("table-row-right", Js, [1, 0, 0]),
    ("table-key-right", Js, [1, 0, 0]),
    ("table-param-right", Js, [1, 0, 0]),
    ("table-param-field-right", Js, [1, 0, 0]),
    ("table-sent-json-key", Js, [0, 0, 1]),
    ("table-alternate", Js, [0, 0, 0]),
    ("table-alternate-param", Js, [1, 0, 0]),
    ("table-merge", Js, [0, 0, 1]),
    ("table-row", Tsx, [0, 0, 1]),
    ("table-key", Tsx, [0, 0, 1]),
    ("table-other-field", Tsx, [0, 0, 0]),
    ("table-row-right", Tsx, [1, 0, 0]),
    ("table-key-right", Tsx, [1, 0, 0]),
    ("table-param-right", Tsx, [1, 0, 0]),
    ("table-param-field-right", Tsx, [1, 0, 0]),
    ("table-sent-json-key", Tsx, [0, 0, 1]),
    ("table-alternate", Tsx, [0, 0, 0]),
    ("table-alternate-param", Tsx, [1, 0, 0]),
    ("table-merge", Tsx, [0, 0, 1]),
    ("table-key-stored", Ts, [0, 0, 1]),
    ("table-key-stored-on-one-path", Ts, [0, 0, 1]),
    ("table-owner-stored", Ts, [0, 0, 1]),
    ("table-row-given-before", Ts, [0, 0, 1]),
    ("table-holder-key", Ts, [0, 0, 1]),
    ("table-holder-key-price", Ts, [0, 0, 1]),
    ("table-parent", Ts, [1, 0, 0]),
    ("table-lifted", Ts, [0, 0, 0]),
    ("table-lifted-key", Ts, [0, 0, 0]),
    ("table-select", Ts, [0, 1, 1]),
    ("table-helper", Ts, [0, 0, 1]),
    ("giver", Ts, [0, 0, 12]),
    ("giver-after-load", Ts, [0, 0, 12]),
    ("giver-right", Ts, [5, 0, 0]),
    ("giver-after-load-right", Ts, [5, 0, 0]),
    ("giver-returns-price", Ts, [0, 0, 0]),
    ("giver-either-right", Ts, [1, 0, 0]),
    ("giver-closure-in-handler", Ts, [0, 0, 0]),
    ("giver", Js, [0, 0, 0]),
    ("giver-after-load", Js, [0, 0, 0]),
    ("giver-right", Js, [0, 0, 0]),
    ("giver-after-load-right", Js, [0, 0, 0]),
    ("giver-returns-price", Js, [0, 0, 0]),
    ("giver-either-right", Js, [0, 0, 0]),
    ("giver-closure-in-handler", Js, [0, 0, 0]),
    ("giver", Tsx, [0, 0, 0]),
    ("giver-after-load", Tsx, [0, 0, 0]),
    ("giver-right", Tsx, [0, 0, 0]),
    ("giver-after-load-right", Tsx, [0, 0, 0]),
    ("giver-returns-price", Tsx, [0, 0, 0]),
    ("giver-either-right", Tsx, [0, 0, 0]),
    ("giver-closure-in-handler", Tsx, [0, 0, 0]),
    ("bound-parent-param-right", Ts, [1, 0, 0]),
    ("bound-parent-param-field-right", Ts, [1, 0, 0]),
    ("bound-alternate-param-field-right", Ts, [1, 0, 0]),
    ("bound-parent-key-of-own-table", Ts, [0, 0, 1]),
    ("bound-alternate-key-of-other-table", Ts, [0, 0, 1]),
    ("bound-alternate-key-of-own-table", Ts, [0, 0, 1]),
    ("bound-parent-loaded-price", Ts, [0, 0, 1]),
    ("bound-alternate-loaded-price", Ts, [0, 0, 1]),
    ("bound-parent-param-other-checked", Ts, [0, 1, 0]),
    ("bound-parent-param-right", Js, [1, 0, 0]),
    ("bound-parent-param-field-right", Js, [1, 0, 0]),
    ("bound-alternate-param-field-right", Js, [1, 0, 0]),
    ("bound-parent-key-of-own-table", Js, [0, 0, 0]),
    ("bound-alternate-key-of-other-table", Js, [0, 0, 0]),
    ("bound-alternate-key-of-own-table", Js, [0, 0, 0]),
    ("bound-parent-loaded-price", Js, [0, 0, 0]),
    ("bound-alternate-loaded-price", Js, [0, 0, 0]),
    ("bound-parent-param-other-checked", Js, [0, 1, 0]),
    ("bound-parent-param-right", Tsx, [1, 0, 0]),
    ("bound-parent-param-field-right", Tsx, [1, 0, 0]),
    ("bound-alternate-param-field-right", Tsx, [1, 0, 0]),
    ("bound-parent-key-of-own-table", Tsx, [0, 0, 0]),
    ("bound-alternate-key-of-other-table", Tsx, [0, 0, 0]),
    ("bound-alternate-key-of-own-table", Tsx, [0, 0, 0]),
    ("bound-parent-loaded-price", Tsx, [0, 0, 0]),
    ("bound-alternate-loaded-price", Tsx, [0, 0, 0]),
    ("bound-parent-param-other-checked", Tsx, [0, 1, 0]),
    ("extra-select", Ts, [0, 1, 1]),
    ("extra-select-awaited", Ts, [0, 1, 1]),
    ("extra-select-constant-right", Ts, [1, 1, 0]),
    ("extra-select-right", Ts, [1, 1, 0]),
    ("extra-loader", Ts, [0, 0, 1]),
    ("extra-loader-constant-right", Ts, [1, 0, 0]),
    ("extra-loader-right", Ts, [1, 0, 0]),
    ("price-extra-loader-value", Ts, [0, 0, 1]),
    ("extra-select", Js, [0, 0, 0]),
    ("extra-select-awaited", Js, [0, 0, 0]),
    ("extra-select-constant-right", Js, [0, 0, 0]),
    ("extra-select-right", Js, [0, 0, 0]),
    ("extra-loader", Js, [0, 0, 1]),
    ("extra-loader-constant-right", Js, [1, 0, 0]),
    ("extra-loader-right", Js, [1, 0, 0]),
    ("price-extra-loader-value", Js, [0, 0, 1]),
    ("extra-select", Tsx, [0, 0, 0]),
    ("extra-select-awaited", Tsx, [0, 0, 0]),
    ("extra-select-constant-right", Tsx, [0, 0, 0]),
    ("extra-select-right", Tsx, [0, 0, 0]),
    ("extra-loader", Tsx, [0, 0, 1]),
    ("extra-loader-constant-right", Tsx, [1, 0, 0]),
    ("extra-loader-right", Tsx, [1, 0, 0]),
    ("price-extra-loader-value", Tsx, [0, 0, 1]),
    ("extra-loader-key-whole-sink", Ts, [0, 0, 1]),
    ("extra-select-awaited", Py, [0, 0, 0]),
    ("extra-select-constant-right", Py, [0, 0, 0]),
    ("extra-select-right", Py, [0, 0, 0]),
    ("extra-loader", Py, [0, 0, 1]),
    ("extra-loader-constant-right", Py, [1, 0, 0]),
    ("extra-loader-right", Py, [1, 0, 0]),
    ("extra-select-whole", Ts, [0, 1, 1]),
    ("extra-select-whole-awaited", Ts, [0, 1, 1]),
    ("price-select-whole", Ts, [0, 1, 1]),
    ("twin-given-between", Ts, [0, 0, 1]),
    ("twin-given-after-write-right", Ts, [1, 0, 0]),
    ("twin-in-helper", Ts, [0, 0, 1]),
    ("twin-in-helper-first", Ts, [0, 0, 1]),
    ("twin-in-helper-right", Ts, [1, 0, 0]),
    ("twin-in-helper-constant-right", Ts, [1, 0, 0]),
    ("twin-in-helper-writes-constant", Ts, [0, 0, 1]),
    ("twin-in-helper-writes-parameter", Ts, [0, 0, 1]),
    ("twin-in-helper-writes-through-helper", Ts, [0, 0, 1]),
    ("twin-in-helper-returned", Ts, [0, 0, 1]),
    ("twin-in-helper-undeclared", Ts, [1, 0, 0]),
    ("twin-written-between", Ts, [0, 0, 1]),
    ("twin-written-by-helper", Ts, [0, 0, 1]),
    ("twin-written-nested", Ts, [0, 0, 1]),
    ("twin-written-second-name", Ts, [0, 0, 1]),
    ("twin-written-two-helpers-deep", Ts, [0, 0, 1]),
    ("twin-given-by-helper", Ts, [0, 0, 1]),
    ("twin-read-by-helper-right", Ts, [1, 0, 0]),
    ("twin-undeclared-given", Ts, [0, 0, 1]),
    ("twin-undeclared-written", Ts, [0, 0, 1]),
    ("twin-undeclared-right", Ts, [1, 0, 0]),
    ("undeclared-method", Ts, [0, 0, 2]),
    ("undeclared-method", Js, [0, 0, 2]),
    ("undeclared-method", Tsx, [0, 0, 2]),
    ("undeclared-method", Py, [0, 0, 2]),
    ("pattern-undeclared", Ts, [0, 0, 1]),
    ("pattern-unguarded", Ts, [0, 1, 2]),
    ("pattern-select-right", Ts, [0, 1, 1]),
    ("pattern-undeclared", Js, [0, 0, 0]),
    ("pattern-unguarded", Js, [0, 0, 0]),
    ("pattern-select-right", Js, [0, 0, 0]),
    ("pattern-undeclared", Tsx, [0, 0, 0]),
    ("pattern-unguarded", Tsx, [0, 0, 0]),
    ("pattern-select-right", Tsx, [0, 0, 0]),
    ("pattern-undeclared", Py, [0, 0, 0]),
    ("pattern-unguarded", Py, [0, 0, 0]),
    ("pattern-select-right", Py, [0, 0, 0]),
    ("twin-given", Ts, [0, 0, 1]),
    ("twin-written", Ts, [0, 0, 1]),
    ("twin-merged", Ts, [0, 0, 1]),
    ("twin-part", Ts, [0, 0, 1]),
    ("twin-holder", Ts, [0, 0, 1]),
    ("twin-select", Ts, [0, 1, 1]),
    ("twin-right", Ts, [1, 0, 0]),
    ("twin-other-table-price", Ts, [1, 0, 0]),
    ("twin-given", Js, [0, 0, 1]),
    ("twin-written", Js, [0, 0, 0]),
    ("twin-merged", Js, [0, 0, 1]),
    ("twin-part", Js, [0, 0, 1]),
    ("twin-holder", Js, [0, 0, 0]),
    ("twin-select", Js, [0, 0, 0]),
    ("twin-right", Js, [1, 0, 0]),
    ("twin-other-table-price", Js, [0, 0, 0]),
    ("twin-given", Tsx, [0, 0, 1]),
    ("twin-written", Tsx, [0, 0, 0]),
    ("twin-merged", Tsx, [0, 0, 1]),
    ("twin-part", Tsx, [0, 0, 1]),
    ("twin-holder", Tsx, [0, 0, 0]),
    ("twin-select", Tsx, [0, 0, 0]),
    ("twin-right", Tsx, [1, 0, 0]),
    ("twin-other-table-price", Tsx, [0, 0, 0]),
    ("twin-given", Py, [0, 0, 1]),
    ("twin-written", Py, [0, 0, 0]),
    ("twin-right", Py, [1, 0, 0]),
    ("twin-other-table-price", Py, [0, 0, 0]),
    ("held-promise-given", Ts, [0, 1, 3]),
    ("held-promise-stored", Ts, [0, 1, 3]),
    ("held-promise-in-object-given", Ts, [0, 1, 3]),
    ("held-promise-captured", Ts, [0, 1, 0]),
    ("held-row-given", Ts, [0, 1, 3]),
    ("held-row-stored-then-await", Ts, [0, 1, 3]),
    ("held-row-captured-then-await", Ts, [0, 1, 0]),
    ("held-row-listed-then-await", Ts, [0, 1, 3]),
    ("held-guard-result-written", Ts, [0, 1, 3]),
    ("held-right", Ts, [2, 1, 0]),
    ("held-await-between-right", Ts, [2, 1, 0]),
    ("held-key-given-price", Ts, [0, 1, 3]),
    ("held-body-first-right", Ts, [1, 0, 0]),
    ("held-body-parsed-price", Ts, [0, 0, 3]),
    ("held-param-written-price", Ts, [0, 1, 3]),
    ("held-guard-awaited-right", Ts, [1, 1, 0]),
    ("held-promise-given", Js, [0, 0, 1]),
    ("held-promise-stored", Js, [0, 0, 0]),
    ("held-promise-in-object-given", Js, [0, 0, 0]),
    ("held-promise-captured", Js, [0, 0, 0]),
    ("held-row-given", Js, [0, 0, 1]),
    ("held-row-stored-then-await", Js, [0, 0, 0]),
    ("held-row-captured-then-await", Js, [0, 0, 0]),
    ("held-row-listed-then-await", Js, [0, 0, 0]),
    ("held-guard-result-written", Js, [0, 0, 0]),
    ("held-right", Js, [1, 0, 0]),
    ("held-await-between-right", Js, [1, 0, 0]),
    ("held-key-given-price", Js, [0, 0, 1]),
    ("held-body-first-right", Js, [1, 0, 0]),
    ("held-body-parsed-price", Js, [0, 0, 1]),
    ("held-param-written-price", Js, [0, 0, 0]),
    ("held-guard-awaited-right", Js, [0, 0, 0]),
    ("held-promise-given", Tsx, [0, 0, 1]),
    ("held-promise-stored", Tsx, [0, 0, 0]),
    ("held-promise-in-object-given", Tsx, [0, 0, 0]),
    ("held-promise-captured", Tsx, [0, 0, 0]),
    ("held-row-given", Tsx, [0, 0, 1]),
    ("held-row-stored-then-await", Tsx, [0, 0, 0]),
    ("held-row-captured-then-await", Tsx, [0, 0, 0]),
    ("held-row-listed-then-await", Tsx, [0, 0, 0]),
    ("held-guard-result-written", Tsx, [0, 0, 0]),
    ("held-right", Tsx, [1, 0, 0]),
    ("held-await-between-right", Tsx, [1, 0, 0]),
    ("held-key-given-price", Tsx, [0, 0, 1]),
    ("held-body-first-right", Tsx, [1, 0, 0]),
    ("held-body-parsed-price", Tsx, [0, 0, 1]),
    ("held-param-written-price", Tsx, [0, 0, 0]),
    ("held-guard-awaited-right", Tsx, [0, 0, 0]),
    ("held-helper-stores", Ts, [0, 0, 0]),
    ("held-helper-logs-price", Ts, [0, 0, 0]),
    ("held-inert-result-given", Ts, [0, 0, 1]),
    ("held-inert-result-written", Ts, [0, 0, 1]),
    ("price-number", Ts, [0, 0, 1]),
    ("price-string", Ts, [0, 0, 1]),
    ("price-parse-int", Ts, [0, 0, 1]),
    ("price-unknown-call-key", Ts, [0, 0, 1]),
    ("price-schema", Ts, [0, 0, 1]),
    ("explicit-other-table-key", Ts, [1, 0, 0]),
    ("explicit-other-table-row-checked", Ts, [0, 1, 0]),
    ("explicit-other-table-field", Ts, [1, 0, 0]),
    ("spread-moves-statement", Ts, [0, 0, 1]),
    ("spread-moves-statement-right", Ts, [0, 0, 1]),
    ("key-overwritten", Ts, [0, 0, 1]),
    ("sent-then-loaded", Ts, [0, 0, 0]),
    ("id-param", Ts, [1, 0, 0]),
    ("id-param-whole-sink", Ts, [0, 0, 1]),
    ("id-field-whole-sink", Ts, [1, 0, 0]),
    ("other-language", Js, [1, 0, 5]),
    ("other-language-key", Js, [3, 0, 3]),
    ("other-language-select", Js, [0, 0, 0]),
    ("other-language", Tsx, [1, 0, 5]),
    ("other-language-key", Tsx, [3, 0, 3]),
    ("other-language-select", Tsx, [0, 0, 0]),
    ("other-language", Py, [1, 0, 6]),
    ("other-language-key", Py, [3, 0, 4]),
    ("parts-changed", Ts, [0, 0, 6]),
    ("held-helper-gives", Ts, [0, 0, 1]),
    ("held-helper-gives-promise", Ts, [0, 0, 1]),
    ("held-helper-passes-price", Ts, [0, 0, 1]),
];

#[test]
fn only_a_loaded_row_carries_the_check_to_its_key() {
    let mut found: BTreeMap<(&str, String), [usize; 3]> = BTreeMap::new();
    let mut bodies: BTreeMap<(&str, String), String> = BTreeMap::new();
    let unbound = TaskState::Unknown([UnknownCause::UnboundResource].into());
    for (name, route, body) in all() {
        let states = states_of(route, &body, &source(route, &body), &rules(route, &body));
        let key = (name, format!("{route:?}"));
        let counts = found.entry(key.clone()).or_default();
        for (count, state) in counts.iter_mut().zip([PROOF, FINDING, unbound.clone()]) {
            *count += states.iter().filter(|found| **found == state).count();
        }
        *bodies.entry(key).or_default() += &format!("  {states:?} {body:?}\n");
    }
    let expected: BTreeMap<(&str, String), [usize; 3]> = EXPECTED
        .iter()
        .map(|(name, route, counts)| ((*name, format!("{route:?}")), *counts))
        .collect();
    assert_eq!(expected.len(), EXPECTED.len(), "a name is pinned twice");
    let mut wrong = String::new();
    for key in found.keys().chain(expected.keys()).collect::<BTreeSet<_>>() {
        let (is, was) = (found.get(key), expected.get(key));
        if is != was {
            wrong += &format!(
                "{key:?}: {is:?}, expected {was:?}\n{}",
                bodies.get(key).map_or("", String::as_str)
            );
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}
