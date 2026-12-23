//! Rows that need more than one of the rules against wrong proofs, and one row for each rule.
//! Each harmful program stands beside a right twin. All sources are inert synthetic text.

use veryn_core::{
    id::RepoPath,
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, SourceFile, project::route_for,
    },
    task::{ResolvedClass, TaskState},
};
use veryn_verify::cold::{self, classify_project_path};

const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const FILES: [&str; 4] = ["src/a.ts", "src/a.tsx", "src/a.js", "src/a.py"];

struct Row {
    name: &'static str,
    /// The steps in TypeScript and in Python.
    harmful: [&'static str; 2],
    right: [&'static str; 2],
    /// Whether the harmful program was wrongly proved before these rules, for each of
    /// [`FILES`]. Where it was not, the row shows nothing.
    wrong_before: [bool; 4],
    /// Whether the right twin is proved. Where it is not, that is a known price.
    proved: [bool; 4],
}

const POLICIES: [&str; 4] = [
    r#"schema_version = 0
[[entrypoint]]
match = { file = "src/a.ts", export = "run" }
principal = "param:0"
[[guard]]
callee = { import = "authlib", name = "may" }
kind = "throws"
establishes = { pred = "Editor", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { import = "authlib", name = "need" }
kind = "returns_checked"
establishes = { pred = "Editor", args = ["arg:0", "ret"] }
[[implies]]
from = "Editor(p,r)"
to = "Allowed(p,'update',r)"
[[loader]]
callee = { import = "dblib", name = "getW" }
returns_row = { table = "workspaces", key_arg = 0 }
[[loader]]
callee = { import = "dblib", name = "getP" }
returns_row = { table = "projects", key_arg = 0 }
[[sink]]
callee = { import = "dblib", name = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.workspaces]
key = "id"
action_for = { UPDATE = "update", DELETE = "update", SELECT = "update" }
[sink.tables.projects]
key = "id"
action_for = { UPDATE = "update", DELETE = "update", SELECT = "update" }
[sink.tables."crm.projects"]
key = "id"
action_for = { UPDATE = "update" }
[sink.tables."crm.workspaces"]
key = "id"
action_for = { UPDATE = "update" }
[sink.tables.settings]
key = "workspace_id"
action_for = { UPDATE = "update" }
[[guard]]
callee = { import = "authlib", name = "act" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { import = "authlib", name = "both" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:0.doc"] }
[[guard]]
callee = { import = "authlib", name = "box" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:1.doc"] }
[[implies]]
from = "Act(p, r)"
to = "Allowed(p, 'update', r)"
[[implies]]
from = "Act(p, r)"
to = "Allowed(p, 'share', r)"
"#,
    r#"schema_version = 0
[[entrypoint]]
match = { file = "src/a.tsx", export = "run" }
principal = "param:0"
[[guard]]
callee = { import = "authlib", name = "may" }
kind = "throws"
establishes = { pred = "Editor", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { import = "authlib", name = "need" }
kind = "returns_checked"
establishes = { pred = "Editor", args = ["arg:0", "ret"] }
[[implies]]
from = "Editor(p,r)"
to = "Allowed(p,'update',r)"
[[loader]]
callee = { import = "dblib", name = "getW" }
returns_row = { table = "workspaces", key_arg = 0 }
[[loader]]
callee = { import = "dblib", name = "getP" }
returns_row = { table = "projects", key_arg = 0 }
[[sink]]
callee = { import = "dblib", name = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.workspaces]
key = "id"
action_for = { UPDATE = "update", DELETE = "update", SELECT = "update" }
[sink.tables.projects]
key = "id"
action_for = { UPDATE = "update", DELETE = "update", SELECT = "update" }
[sink.tables."crm.projects"]
key = "id"
action_for = { UPDATE = "update" }
[sink.tables."crm.workspaces"]
key = "id"
action_for = { UPDATE = "update" }
[sink.tables.settings]
key = "workspace_id"
action_for = { UPDATE = "update" }
[[guard]]
callee = { lang = "tsx", module = "authlib", name = "need" }
kind = "returns_checked"
establishes = { pred = "Editor", args = ["arg:0", "ret"] }
[[guard]]
callee = { lang = "tsx", module = "authlib", name = "may" }
kind = "throws"
establishes = { pred = "Editor", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { import = "authlib", name = "act" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { lang = "tsx", module = "authlib", name = "act" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { import = "authlib", name = "both" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:0.doc"] }
[[guard]]
callee = { lang = "tsx", module = "authlib", name = "both" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:0.doc"] }
[[guard]]
callee = { import = "authlib", name = "box" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:1.doc"] }
[[guard]]
callee = { lang = "tsx", module = "authlib", name = "box" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:1.doc"] }
[[implies]]
from = "Act(p, r)"
to = "Allowed(p, 'update', r)"
[[implies]]
from = "Act(p, r)"
to = "Allowed(p, 'share', r)"
"#,
    r#"schema_version = 0
[[entrypoint]]
match = { file = "src/a.js", export = "run" }
principal = "param:0"
[[guard]]
callee = { import = "authlib", name = "may" }
kind = "throws"
establishes = { pred = "Editor", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { import = "authlib", name = "need" }
kind = "returns_checked"
establishes = { pred = "Editor", args = ["arg:0", "ret"] }
[[implies]]
from = "Editor(p,r)"
to = "Allowed(p,'update',r)"
[[loader]]
callee = { import = "dblib", name = "getW" }
returns_row = { table = "workspaces", key_arg = 0 }
[[loader]]
callee = { import = "dblib", name = "getP" }
returns_row = { table = "projects", key_arg = 0 }
[[sink]]
callee = { import = "dblib", name = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.workspaces]
key = "id"
action_for = { UPDATE = "update", DELETE = "update", SELECT = "update" }
[sink.tables.projects]
key = "id"
action_for = { UPDATE = "update", DELETE = "update", SELECT = "update" }
[sink.tables."crm.projects"]
key = "id"
action_for = { UPDATE = "update" }
[sink.tables."crm.workspaces"]
key = "id"
action_for = { UPDATE = "update" }
[sink.tables.settings]
key = "workspace_id"
action_for = { UPDATE = "update" }
[[guard]]
callee = { lang = "javascript", module = "authlib", name = "need" }
kind = "returns_checked"
establishes = { pred = "Editor", args = ["arg:0", "ret"] }
[[guard]]
callee = { lang = "javascript", module = "authlib", name = "may" }
kind = "throws"
establishes = { pred = "Editor", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { import = "authlib", name = "act" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { lang = "javascript", module = "authlib", name = "act" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { import = "authlib", name = "both" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:0.doc"] }
[[guard]]
callee = { lang = "javascript", module = "authlib", name = "both" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:0.doc"] }
[[guard]]
callee = { import = "authlib", name = "box" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:1.doc"] }
[[guard]]
callee = { lang = "javascript", module = "authlib", name = "box" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:1.doc"] }
[[implies]]
from = "Act(p, r)"
to = "Allowed(p, 'update', r)"
[[implies]]
from = "Act(p, r)"
to = "Allowed(p, 'share', r)"
"#,
    r#"schema_version = 0
[[entrypoint]]
match = { file = "src/a.py", export = "run" }
principal = "param:0"
[[guard]]
callee = { import = "authlib", name = "may" }
kind = "throws"
establishes = { pred = "Editor", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { import = "authlib", name = "need" }
kind = "returns_checked"
establishes = { pred = "Editor", args = ["arg:0", "ret"] }
[[implies]]
from = "Editor(p,r)"
to = "Allowed(p,'update',r)"
[[loader]]
callee = { import = "dblib", name = "getW" }
returns_row = { table = "workspaces", key_arg = 0 }
[[loader]]
callee = { import = "dblib", name = "getP" }
returns_row = { table = "projects", key_arg = 0 }
[[sink]]
callee = { import = "dblib", name = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.workspaces]
key = "id"
action_for = { UPDATE = "update", DELETE = "update", SELECT = "update" }
[sink.tables.projects]
key = "id"
action_for = { UPDATE = "update", DELETE = "update", SELECT = "update" }
[sink.tables."crm.projects"]
key = "id"
action_for = { UPDATE = "update" }
[sink.tables."crm.workspaces"]
key = "id"
action_for = { UPDATE = "update" }
[sink.tables.settings]
key = "workspace_id"
action_for = { UPDATE = "update" }
[[guard]]
callee = { lang = "python", module = "authlib", name = "need" }
kind = "returns_checked"
establishes = { pred = "Editor", args = ["arg:0", "ret"] }
[[guard]]
callee = { lang = "python", module = "authlib", name = "may" }
kind = "throws"
establishes = { pred = "Editor", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { import = "authlib", name = "act" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { lang = "python", module = "authlib", name = "act" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { import = "authlib", name = "both" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:0.doc"] }
[[guard]]
callee = { lang = "python", module = "authlib", name = "both" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:0.doc"] }
[[guard]]
callee = { import = "authlib", name = "box" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:1.doc"] }
[[guard]]
callee = { lang = "python", module = "authlib", name = "box" }
kind = "throws"
establishes = { pred = "Act", args = ["arg:0", "arg:1.doc"] }
[[implies]]
from = "Act(p, r)"
to = "Allowed(p, 'update', r)"
[[implies]]
from = "Act(p, r)"
to = "Allowed(p, 'share', r)"
"#,
];

const JS: &str = r#"import { act, both, box, may, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
"#;
const PY: &str = r#"from authlib import act, both, box, may, need
from dblib import query, getW, getP, db, save
from lib import strange
async def run(user, k, j, c, row):
    "#;

/// Gives its argument to unknown code.
const NOTE: [&str; 2] = [
    "function note(o) { strange(o); }\n",
    "def note(o):\n    strange(o)\n",
];

fn source(language: usize, steps: [&str; 2]) -> String {
    let python = language == 3;
    let body = steps[usize::from(python)];
    let (head, start) = if python {
        (PY, "async def run(")
    } else {
        (JS, "export async function run(")
    };
    let note = if body.contains("note(") {
        NOTE[usize::from(python)]
    } else {
        ""
    };
    let head = head.replace(start, &format!("{note}{start}"));
    if python {
        format!("{head}{}\n", body.replace('\n', "\n    "))
    } else {
        format!("{head}{body}\n}}\n")
    }
}

/// The answer for the one write of the program.
fn state(language: usize, steps: [&str; 2]) -> TaskState {
    state_of(
        language,
        POLICIES[language].to_owned(),
        source(language, steps),
    )
}

fn state_of(language: usize, policy: String, text: String) -> TaskState {
    let path = RepoPath::new(FILES[language]).unwrap();
    let route = route_for(&path, classify_project_path(&path));
    let snapshot = ProjectSnapshot::new(
        Some(PolicySource::new(
            RepoPath::new("veryn.policy.toml").unwrap(),
            policy,
        )),
        [(
            CapturedPath::from_bytes(FILES[language].as_bytes()),
            ProjectEntry::Captured(SourceFile::new(
                route.grammar().unwrap().clone(),
                text.as_bytes(),
            )),
        )]
        .into(),
        Default::default(),
    )
    .unwrap();
    let report = cold::analyze_project(&snapshot).unwrap();
    let mut found: Vec<_> = report
        .shared()
        .values()
        .inspect(|shared| assert_eq!(shared.failure, None, "{text}"))
        .filter_map(|shared| shared.report.as_ref())
        .chain(report.analysis())
        .flat_map(|report| &report.obligations)
        .map(|obligation| obligation.task.state.clone())
        .collect();
    assert_eq!(found.len(), 1, "{text}\n{found:?}");
    found.remove(0)
}

/// Every row in one language. All wrong rows are named, not only the first.
fn check(language: usize) {
    let mut wrong = Vec::new();
    for row in ROWS {
        let harmful = state(language, row.harmful);
        if !matches!(harmful, TaskState::Unknown(_)) {
            let before = row.wrong_before[language];
            wrong.push(format!("{}: {harmful:?}, wrong before: {before}", row.name));
        }
        let right = state(language, row.right);
        if (right == PROOF) != row.proved[language] {
            wrong.push(format!("{}, right twin: {right:?}", row.name));
        }
    }
    assert!(
        wrong.is_empty(),
        "{}\n{}",
        FILES[language],
        wrong.join("\n")
    );
}

#[test]
fn typescript() {
    check(0);
}

#[test]
fn tsx() {
    check(1);
}

#[test]
fn javascript() {
    check(2);
}

#[test]
fn python() {
    check(3);
}

const ROWS: &[Row] = &[
    // PORT 13
    Row {
        name: "a row is given to unknown code before its check",
        harmful: [
            r#"const p = await getP(j);
strange(p);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
            r#"p = await getP(j)
strange(p)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        ],
        right: [
            r#"const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
            r#"p = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        ],
        wrong_before: [true, true, true, true],
        proved: [true, true, true, true],
    },
    // CALLER-ROW
    Row {
        name: "a second load of a changed row is checked",
        harmful: [
            r#"const b = await getP(j);
b.id = k;
const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
            r#"b = await getP(j)
b.id = k
p = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        ],
        right: [
            r#"const b = await getP(j);
const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
            r#"b = await getP(j)
p = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        ],
        wrong_before: [true, false, false, false],
        proved: [true, false, false, false],
    },
    // GUARD-ACTION
    Row {
        name: "the action of the check is a variable",
        harmful: [
            r#"const p = await getP(j);
act(user, p, c);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
            r#"p = await getP(j)
act(user, p, c)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        ],
        right: [
            r#"const p = await getP(j);
act(user, p, "update");
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
            r#"p = await getP(j)
act(user, p, "update")
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        ],
        wrong_before: [true, true, true, true],
        proved: [true, true, true, true],
    },
    // HOOK-BESIDE
    Row {
        name: "the key of the request is read again after a wait",
        harmful: [
            r#"may(user, row.id);
const p = await getP(j);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id]);"#,
            r#"may(user, row.id)
p = await getP(j)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id])"#,
        ],
        right: [
            r#"const id = row.id;
may(user, id);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id]);"#,
            r#"id = row.id
may(user, id)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id])"#,
        ],
        wrong_before: [true, false, false, false],
        proved: [true, true, true, true],
    },
    // STRAIGHT-LINE
    Row {
        name: "a cached row changes between check and write",
        harmful: [
            r#"const b = await getP(j);
const p = await getP(j);
may(user, p);
b.id = k;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
            r#"b = await getP(j)
p = await getP(j)
may(user, p)
b.id = k
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        ],
        right: [
            r#"const b = await getP(j);
const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
b.id = k;"#,
            r#"b = await getP(j)
p = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
b.id = k"#,
        ],
        wrong_before: [true, false, false, false],
        proved: [true, false, false, false],
    },
    // CALLER-ROW + HOOK-BESIDE
    Row {
        name: "the loaded key of a request goes through a helper beside a wait",
        harmful: [
            r#"may(user, row.id);
const p = await getP(j);
note(p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id]);"#,
            r#"may(user, row.id)
p = await getP(j)
note(p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id])"#,
        ],
        right: [
            r#"const id = row.id;
may(user, id);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id]);
note(id);"#,
            r#"id = row.id
may(user, id)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id])
note(id)"#,
        ],
        wrong_before: [true, false, false, false],
        proved: [true, true, true, true],
    },
    // GUARD-ACTION + CALLER-ROW
    Row {
        name: "a field role in the guard, the action is written into the object",
        harmful: [
            r#"const d = row.doc;
row.action = k;
box(user, row);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, d.id]);"#,
            r#"d = row.doc
row.action = k
box(user, row)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, d.id])"#,
        ],
        right: [
            r#"const p = await getP(j);
act(user, p, "update");
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
            r#"p = await getP(j)
act(user, p, "update")
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        ],
        wrong_before: [true, false, false, false],
        proved: [true, true, true, true],
    },
    // GUARD-ACTION + PORT 13
    Row {
        name: "a field role in the guard with a changed row",
        harmful: [
            r#"const p = await getP(j);
const d = p.doc;
p.action = k;
box(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, d.id]);"#,
            r#"p = await getP(j)
d = p.doc
p.action = k
box(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, d.id])"#,
        ],
        right: [
            r#"const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
            r#"p = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        ],
        wrong_before: [true, false, false, false],
        proved: [true, true, true, true],
    },
    // STRAIGHT-LINE + CALLER-ROW
    Row {
        name: "a loop between check and write changes a cached row",
        harmful: [
            r#"const b = await getP(j);
const p = await getP(j);
may(user, p);
for (const x of c) { b.id = k; }
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
            r#"b = await getP(j)
p = await getP(j)
may(user, p)
for x in c:
    b.id = k
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        ],
        right: [
            r#"const p = await getP(j);
for (const x of c) { may(user, p); await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]); }"#,
            r#"p = await getP(j)
for x in c:
    may(user, p)
    await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        ],
        wrong_before: [true, false, false, false],
        proved: [true, false, false, false],
    },
    // GUARD-ACTION + STRAIGHT-LINE
    Row {
        name: "a variable action before a write in a loop",
        harmful: [
            r#"const p = await getP(j);
for (const x of c) { act(user, p, k); await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]); }"#,
            r#"p = await getP(j)
for x in c:
    act(user, p, k)
    await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        ],
        right: [
            r#"const p = await getP(j);
for (const x of c) { act(user, p, "update"); await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]); }"#,
            r#"p = await getP(j)
for x in c:
    act(user, p, "update")
    await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        ],
        wrong_before: [true, true, true, true],
        proved: [true, false, false, false],
    },
    // GUARD-ACTION
    Row {
        name: "the same object as it came",
        harmful: [
            r#"const d = user.doc;
both(user);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, d.id]);"#,
            r#"d = user.doc
both(user)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, d.id])"#,
        ],
        right: [
            r#"const id = row.id;
act(user, id, "update");
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id]);"#,
            r#"id = row.id
act(user, id, "update")
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id])"#,
        ],
        wrong_before: [false, false, false, true],
        proved: [true, true, true, true],
    },
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Want {
    Proof,
    /// `Unknown`, for any cause.
    NoProof,
    Finding,
}

/// One program with a policy of its own.
struct Case {
    name: &'static str,
    language: usize,
    policy: &'static str,
    want: Want,
    source: &'static str,
}

#[test]
fn rows_with_a_policy_of_their_own() {
    let mut wrong = Vec::new();
    for case in CASES {
        let (_, edits) = VARIANTS
            .iter()
            .find(|(name, _)| *name == case.policy)
            .unwrap();
        let mut policy = POLICIES[case.language].to_owned();
        for (old, new) in *edits {
            assert!(policy.contains(old), "{old}");
            policy = policy.replacen(old, new, 1);
        }
        let state = state_of(case.language, policy, case.source.to_owned());
        let got = match state {
            PROOF => Want::Proof,
            TaskState::Resolved(ResolvedClass::StaticCandidate) => Want::Finding,
            TaskState::Unknown(_) => Want::NoProof,
            _ => panic!("{}: {state:?}", case.name),
        };
        if got != case.want {
            wrong.push(format!("{} {}: {state:?}", FILES[case.language], case.name));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

type Edits = &'static [(&'static str, &'static str)];

/// Changes of [`POLICIES`], each at the first place.
const VARIANTS: &[(&str, Edits)] = &[
    ("plain", &[]),
    (
        "kept",
        &[(
            r#"[[implies]]
"#,
            r#"[[predicate]]
name = "Editor"
invalidated_by = []
[[predicate]]
name = "Allowed"
invalidated_by = []
[[implies]]
"#,
        )],
    ),
    (
        "view",
        &[(
            r#"[[implies]]
"#,
            r#"[[guard]]
callee = { import = "authlib", name = "view" }
kind = "throws"
establishes = { pred = "View", args = ["arg:0", "arg:1"] }
[[predicate]]
name = "Editor"
invalidated_by = []
[[predicate]]
name = "View"
invalidated_by = ["await"]
[[predicate]]
name = "Allowed"
invalidated_by = []
[[implies]]
from = "View(p,r)"
to = "Allowed(p,'update',r)"
[[implies]]
"#,
        )],
    ),
    (
        "view, settings loader",
        &[
            (
                r#"[[implies]]
"#,
                r#"[[guard]]
callee = { import = "authlib", name = "view" }
kind = "throws"
establishes = { pred = "View", args = ["arg:0", "arg:1"] }
[[predicate]]
name = "Editor"
invalidated_by = []
[[predicate]]
name = "View"
invalidated_by = ["await"]
[[predicate]]
name = "Allowed"
invalidated_by = []
[[implies]]
from = "View(p,r)"
to = "Allowed(p,'update',r)"
[[implies]]
"#,
            ),
            (
                r#"returns_row = { table = "projects""#,
                r#"returns_row = { table = "settings""#,
            ),
        ],
    ),
    (
        "alias",
        &[(
            r#"[[implies]]
"#,
            r#"[[predicate]]
name = "Editor"
invalidated_by = ["alias_mutation"]
[[predicate]]
name = "Allowed"
invalidated_by = []
[[implies]]
"#,
        )],
    ),
    (
        "owner",
        &[
            (
                r#"principal = "param:0"
"#,
                r#"principal = "param:0"
principal_id = "param:0.id"
"#,
            ),
            (
                r#"[sink.tables.settings]
"#,
                r#"[sink.tables.doc]
key = "user_id"
alternate_keys = ["id"]
owner = { column = "user_id", actions = ["read"] }
action_for = { SELECT = "read" }
[sink.tables.settings]
"#,
            ),
        ],
    ),
    (
        "owner, no loader",
        &[
            (
                r#"principal = "param:0"
"#,
                r#"principal = "param:0"
principal_id = "param:0.id"
"#,
            ),
            (
                r#"[sink.tables.settings]
"#,
                r#"[sink.tables.doc]
key = "user_id"
alternate_keys = ["id"]
owner = { column = "user_id", actions = ["read"] }
action_for = { SELECT = "read" }
[sink.tables.settings]
"#,
            ),
            (
                r#"[[loader]]
callee = { import = "dblib", name = "getW" }
returns_row = { table = "workspaces", key_arg = 0 }
"#,
                r#""#,
            ),
            (
                r#"[[loader]]
callee = { import = "dblib", name = "getP" }
returns_row = { table = "projects", key_arg = 0 }
"#,
                r#""#,
            ),
        ],
    ),
];

const CASES: &[Case] = &[
    Case {
        name: "J1, harmful",
        language: 0,
        policy: "kept",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const w = await getW(k);
const p = await getP(j);
may(user, w);
strange({ box: { row: w } }, p);
await query("UPDATE workspaces SET c = $1 WHERE id = $2", [c, w.id]);
}
"#,
    },
    Case {
        name: "J1 twin, right, a price",
        language: 0,
        policy: "kept",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const w = await getW(k);
const p = await getP(j);
may(user, w);
strange({ box: { row: w } }, 1);
await query("UPDATE workspaces SET c = $1 WHERE id = $2", [c, w.id]);
}
"#,
    },
    Case {
        name: "J2, harmful",
        language: 0,
        policy: "plain",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
const w = p.workspace_id;
may(user, p);
strange(w);
may(user, w);
await query("UPDATE settings SET c = $1 WHERE workspace_id = $2", [c, w]);
}
"#,
    },
    Case {
        name: "J2 twin, right, a price",
        language: 0,
        policy: "plain",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
const w = p.workspace_id;
may(user, p);
may(user, w);
await query("UPDATE settings SET c = $1 WHERE workspace_id = $2", [c, w]);
}
"#,
    },
    Case {
        name: "J3, harmful",
        language: 0,
        policy: "view",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
const w = p.workspace_id;
may(user, p);
view(user, w);
await c;
await query("UPDATE settings SET c = $1 WHERE workspace_id = $2", [c, w]);
}
"#,
    },
    Case {
        name: "J3 twin 1, right, a price",
        language: 0,
        policy: "view",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
const w = p.workspace_id;
may(user, p);
view(user, w);
await query("UPDATE settings SET c = $1 WHERE workspace_id = $2", [c, w]);
}
"#,
    },
    Case {
        name: "J3 twin 2, right, a price",
        language: 0,
        policy: "view, settings loader",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
const w = p.workspace_id;
may(user, p);
view(user, w);
await c;
await query("UPDATE settings SET c = $1 WHERE workspace_id = $2", [c, w]);
}
"#,
    },
    Case {
        name: "J4, harmful",
        language: 0,
        policy: "view",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
view(user, p);
strange(p);
may(user, p);
await c;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
}
"#,
    },
    Case {
        name: "J4 twin 1, right, a price",
        language: 0,
        policy: "view",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
view(user, p);
may(user, p);
await c;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
}
"#,
    },
    Case {
        name: "J4 twin 2, right, a price",
        language: 0,
        policy: "view",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
view(user, p);
strange(p);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
}
"#,
    },
    Case {
        name: "J5, harmful",
        language: 0,
        policy: "alias",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
const box1 = { o: p };
const id = box1.o.id;
may(user, box1.o);
strange(p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id]);
}
"#,
    },
    Case {
        name: "J5, harmful",
        language: 3,
        policy: "alias",
        want: Want::NoProof,
        source: r#"from authlib import act, both, box, may, view, need
from dblib import query, getW, getP, db, save
from lib import strange
async def run(user, k, j, c, row):
    p = await getP(j)
    box1 = {"o": p}
    id = box1["o"].id
    may(user, box1["o"])
    strange(p)
    await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id])
"#,
    },
    Case {
        name: "J5 twin, right, a price",
        language: 0,
        policy: "alias",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
const box1 = { o: p };
const id = box1.o.id;
may(user, box1.o);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id]);
}
"#,
    },
    Case {
        name: "J5 twin, right, a price",
        language: 3,
        policy: "alias",
        want: Want::NoProof,
        source: r#"from authlib import act, both, box, may, view, need
from dblib import query, getW, getP, db, save
from lib import strange
async def run(user, k, j, c, row):
    p = await getP(j)
    box1 = {"o": p}
    id = box1["o"].id
    may(user, box1["o"])
    await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id])
"#,
    },
    Case {
        name: "J7a, harmful",
        language: 0,
        policy: "owner",
        want: Want::Finding,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
await query("SELECT title FROM doc WHERE user_id = $1", [user.id]);
}
"#,
    },
    Case {
        name: "J7a, harmful",
        language: 1,
        policy: "owner",
        want: Want::Finding,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
await query("SELECT title FROM doc WHERE user_id = $1", [user.id]);
}
"#,
    },
    Case {
        name: "J7a, harmful",
        language: 2,
        policy: "owner",
        want: Want::Finding,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
await query("SELECT title FROM doc WHERE user_id = $1", [user.id]);
}
"#,
    },
    Case {
        name: "J7a, harmful",
        language: 3,
        policy: "owner",
        want: Want::Finding,
        source: r#"from authlib import act, both, box, may, view, need
from dblib import query, getW, getP, db, save
from lib import strange
async def run(user, k, j, c, row):
    await query("SELECT title FROM doc WHERE user_id = $1", [user.id])
"#,
    },
    Case {
        name: "J7a twin, right",
        language: 0,
        policy: "owner, no loader",
        want: Want::Proof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
await query("SELECT title FROM doc WHERE user_id = $1", [user.id]);
}
"#,
    },
    Case {
        name: "J7a twin, right",
        language: 1,
        policy: "owner, no loader",
        want: Want::Proof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
await query("SELECT title FROM doc WHERE user_id = $1", [user.id]);
}
"#,
    },
    Case {
        name: "J7a twin, right",
        language: 2,
        policy: "owner, no loader",
        want: Want::Proof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
await query("SELECT title FROM doc WHERE user_id = $1", [user.id]);
}
"#,
    },
    Case {
        name: "J7a twin, right",
        language: 3,
        policy: "owner, no loader",
        want: Want::Proof,
        source: r#"from authlib import act, both, box, may, view, need
from dblib import query, getW, getP, db, save
from lib import strange
async def run(user, k, j, c, row):
    await query("SELECT title FROM doc WHERE user_id = $1", [user.id])
"#,
    },
    Case {
        name: "J7b, harmful",
        language: 0,
        policy: "owner",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const w = await getW(k);
may(user, w);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, w.id]);
}
"#,
    },
    Case {
        name: "J7b, harmful",
        language: 1,
        policy: "owner",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const w = await getW(k);
may(user, w);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, w.id]);
}
"#,
    },
    Case {
        name: "J7b, harmful",
        language: 2,
        policy: "owner",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const w = await getW(k);
may(user, w);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, w.id]);
}
"#,
    },
    Case {
        name: "J7b, harmful",
        language: 3,
        policy: "owner",
        want: Want::NoProof,
        source: r#"from authlib import act, both, box, may, view, need
from dblib import query, getW, getP, db, save
from lib import strange
async def run(user, k, j, c, row):
    w = await getW(k)
    may(user, w)
    await query("UPDATE projects SET c = $1 WHERE id = $2", [c, w.id])
"#,
    },
    Case {
        name: "J7b twin, right",
        language: 0,
        policy: "owner",
        want: Want::Proof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
}
"#,
    },
    Case {
        name: "J7b twin, right",
        language: 1,
        policy: "owner",
        want: Want::Proof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
}
"#,
    },
    Case {
        name: "J7b twin, right",
        language: 2,
        policy: "owner",
        want: Want::Proof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
}
"#,
    },
    Case {
        name: "J7b twin, right",
        language: 3,
        policy: "owner",
        want: Want::Proof,
        source: r#"from authlib import act, both, box, may, view, need
from dblib import query, getW, getP, db, save
from lib import strange
async def run(user, k, j, c, row):
    p = await getP(j)
    may(user, p)
    await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
"#,
    },
    Case {
        name: "J8 harmful twin, harmful",
        language: 0,
        policy: "plain",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
async function get(k) { return await getW(k); }
export async function run(user, k, j, c, row) {
const w = await get(k);
may(user, w);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, w.id]);
}
"#,
    },
    Case {
        name: "J8 harmful twin, harmful",
        language: 3,
        policy: "plain",
        want: Want::NoProof,
        source: r#"from authlib import act, both, box, may, view, need
from dblib import query, getW, getP, db, save
from lib import strange
async def get(k):
    return await getW(k)
async def run(user, k, j, c, row):
    w = await get(k)
    may(user, w)
    await query("UPDATE projects SET c = $1 WHERE id = $2", [c, w.id])
"#,
    },
    Case {
        name: "J9 two parts of one result, one written before the check, harmful",
        language: 0,
        policy: "plain",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
const a = p.a;
const r = p.r;
a.ownerId = k;
may(user, r);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, r.id]);
}
"#,
    },
    Case {
        name: "J9 two parts of one result, one given away before the check, harmful",
        language: 0,
        policy: "plain",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
const a = p.a;
const r = p.r;
strange(a);
may(user, r);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, r.id]);
}
"#,
    },
    Case {
        name: "J9 two parts of one result, one written between, harmful",
        language: 0,
        policy: "plain",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
const a = p.a;
const r = p.r;
may(user, r);
a.ownerId = k;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, r.id]);
}
"#,
    },
    Case {
        name: "J9 twin, nothing changed, right, a price",
        language: 0,
        policy: "plain",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
const a = p.a;
const r = p.r;
may(user, r);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, r.id]);
}
"#,
    },
    Case {
        name: "J9 twin, the row itself, right",
        language: 0,
        policy: "plain",
        want: Want::Proof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
const a = p.a;
strange(a);
}
"#,
    },
    Case {
        name: "J9 twin, the row itself, right",
        language: 1,
        policy: "plain",
        want: Want::Proof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
const a = p.a;
strange(a);
}
"#,
    },
    Case {
        name: "J9 twin, the row itself, right",
        language: 2,
        policy: "plain",
        want: Want::Proof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
const a = p.a;
strange(a);
}
"#,
    },
    Case {
        name: "J9 twin, the row itself, right",
        language: 3,
        policy: "plain",
        want: Want::Proof,
        source: r#"from authlib import act, both, box, may, view, need
from dblib import query, getW, getP, db, save
from lib import strange
async def run(user, k, j, c, row):
    p = await getP(j)
    may(user, p)
    await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
    a = p.a
    strange(a)
"#,
    },
    Case {
        name: "J8, right, a price",
        language: 0,
        policy: "plain",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
async function get(k) { return await getW(k); }
export async function run(user, k, j, c, row) {
const w = await get(k);
may(user, w);
await query("UPDATE workspaces SET c = $1 WHERE id = $2", [c, w.id]);
}
"#,
    },
    Case {
        name: "J8, right, a price",
        language: 3,
        policy: "plain",
        want: Want::NoProof,
        source: r#"from authlib import act, both, box, may, view, need
from dblib import query, getW, getP, db, save
from lib import strange
async def get(k):
    return await getW(k)
async def run(user, k, j, c, row):
    w = await get(k)
    may(user, w)
    await query("UPDATE workspaces SET c = $1 WHERE id = $2", [c, w.id])
"#,
    },
    // A `toString` or a getter of the file throws a function that changes the row, and a guard
    // may run what was caught. A function of the file is called with `new` by a second name.
    Case {
        name: "J10, a thrown function from toString",
        language: 0,
        policy: "plain",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
const o = { toString: () => { throw () => { p.id = k; }; } };
try { const s = `${o}`; } catch (e) { may(user, p); need(e); await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]); }
}
"#,
    },
    Case {
        name: "J10, a thrown function from toString, right",
        language: 0,
        policy: "plain",
        want: Want::Proof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
const o = { toString: () => { throw () => { p.id = k; }; } };
try { const s = `${o}`; } catch (e) { need(e); }
}
"#,
    },
    Case {
        name: "J11, a thrown function from a getter",
        language: 0,
        policy: "plain",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
const o = { get size() { throw () => { p.id = k; }; } };
try { const s = o.size; } catch (e) { may(user, p); need(e); await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]); }
}
"#,
    },
    Case {
        name: "J11, a thrown function from a getter, right",
        language: 0,
        policy: "plain",
        want: Want::Proof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
export async function run(user, k, j, c, row) {
const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
const o = { get size() { throw () => { p.id = k; }; } };
try { const s = o.size; } catch (e) { need(e); }
}
"#,
    },
    Case {
        name: "J12, new by a second name",
        language: 0,
        policy: "plain",
        want: Want::NoProof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
function Repo(r) { r.id = 2; }
const K = Repo;
export async function run(user, k, j, c, row) {
const p = await getP(j);
const me = strange(1);
may(user, p);
new K(me);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
}
"#,
    },
    Case {
        name: "J12, new by a second name, right",
        language: 0,
        policy: "plain",
        want: Want::Proof,
        source: r#"import { act, both, box, may, view, need } from "authlib";
import { query, getW, getP, db, save } from "dblib";
import { strange } from "lib";
function Repo(r) { r.id = 2; }
const K = Repo;
export async function run(user, k, j, c, row) {
const p = await getP(j);
const me = strange(1);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
new K(me);
}
"#,
    },
];
