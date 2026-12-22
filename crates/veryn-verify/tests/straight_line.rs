//! Between a check and the statement that it allows there may be nothing that can run other
//! code or write a field. A wrong form has a twin with the same step after the statement,
//! so no row can pass for another reason.
//! All sources are inert synthetic text analyzed in memory.

use veryn_core::{
    id::RepoPath,
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, SourceFile, project::route_for,
    },
    task::{ResolvedClass, TaskState, VerificationTask},
};
use veryn_verify::cold::{self, classify_project_path};

use Kind::{Cost, Hit, Open, Stay};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Was a wrong proof.
    Hit,
    /// A right proof that is lost, a named price.
    Cost,
    /// Is right as it is.
    Stay,
    /// KNOWN WRONG: a proof that should not be one. A named limit, pinned so that a change
    /// is seen. Never a reason to call the form safe.
    Open,
}

struct Row {
    kind: Kind,
    name: &'static str,
    /// The name of a change in [`POLICIES`], or empty.
    policy: &'static str,
    /// Empty if the form exists only in Python.
    js: &'static str,
    /// Empty if the form does not exist in Python.
    py: &'static str,
    /// The answers in the order of [`FILES`], `-` without a program.
    want: [&'static str; 4],
}

const FILES: [&str; 4] = ["src/a.ts", "src/a.tsx", "src/a.js", "src/a.py"];

const POLICY: &str = r#"schema_version = 0
[[entrypoint]]
match = { file = "FILE", export = "run" }
principal = "param:0.user"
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
"#;

const POLICIES: &[(&str, &str, &str)] = &[
    ("unnamed", r#"table = "workspaces""#, r#"table = "teams""#),
    (
        "slug",
        r#"[sink.tables.workspaces]
key = "id""#,
        r#"[sink.tables.workspaces]
key = "slug""#,
    ),
    (
        "both",
        r#"[sink.tables.workspaces]
key = "id""#,
        r#"[sink.tables.workspaces]
key = "slug"
alternate_keys = ["id"]"#,
    ),
    (
        "explicit",
        "[[sink]]\n",
        r#"[[sink]]
callee = { import = "dblib", name = "save" }
action = "update"
resource = "arg:0"
[[sink]]
"#,
    ),
    ("itself", r#""param:0.user""#, r#""param:0""#),
    (
        "alternate",
        r#"[sink.tables.workspaces]
key = "id""#,
        r#"[sink.tables.workspaces]
key = "id"
alternate_keys = ["slug"]"#,
    ),
    (
        "case",
        r#"[sink.tables.workspaces]
key = "id""#,
        r#"[sink.tables.workspaces]
key = "ID""#,
    ),
    (
        "case of the target",
        r#"[sink.tables.projects]
key = "id""#,
        r#"[sink.tables.projects]
key = "ID""#,
    ),
    (
        "insert",
        r#"key = "workspace_id"
action_for = { UPDATE = "update" }"#,
        r#"key = "workspace_id"
parent_key = "workspace_id"
action_for = { UPDATE = "update", INSERT = "update" }"#,
    ),
    (
        "kept",
        "[[implies]]\n",
        r#"[[predicate]]
name = "Editor"
invalidated_by = []
[[predicate]]
name = "Allowed"
invalidated_by = []
[[implies]]
"#,
    ),
    (
        "bool",
        "[[sink]]\n",
        r#"[[guard]]
callee = { import = "authlib", name = "can" }
kind = "returns_bool"
establishes = { pred = "Editor", args = ["arg:0", "arg:1"] }
[[sink]]
"#,
    ),
    (
        "later bool",
        "[[sink]]\n",
        r#"[[guard]]
callee = { import = "authlib", name = "can" }
kind = "async_returns_bool"
establishes = { pred = "Editor", args = ["arg:0", "arg:1"] }
[[sink]]
"#,
    ),
    ("later", r#"kind = "throws""#, r#"kind = "async_throws""#),
    (
        "owner",
        r#"[[loader]]
callee = { import = "dblib", name = "getW" }
returns_row = { table = "workspaces", key_arg = 0 }
"#,
        "",
    ),
    (
        "owner",
        r#"[[loader]]
callee = { import = "dblib", name = "getP" }
returns_row = { table = "projects", key_arg = 0 }
"#,
        "",
    ),
    (
        "owner",
        r#"principal = "param:0.user"
"#,
        r#"principal = "param:0.user"
principal_id = "param:0.user.id"
"#,
    ),
    (
        "owner",
        "[sink.tables.settings]\n",
        r#"[sink.tables.docs]
key = "owner_id"
alternate_keys = ["id"]
owner = { column = "owner_id", actions = ["read"] }
action_for = { SELECT = "read" }
[sink.tables.settings]
"#,
    ),
];

/// Helpers of the file, each added if a row uses its name.
const HELPERS_JS: &[(&str, &str)] = &[
    (
        "loadThrow(",
        r#"async function loadThrow(k) { const r = await getP(k); if (r == null) { throw new Error("none"); } return r; }"#,
    ),
    (
        "loadOwn(",
        r#"class None extends Error {}
async function loadOwn(k) { const r = await getP(k); if (r == null) { throw new None("none"); } return r; }"#,
    ),
    (
        "loadText(",
        "async function loadText(k) { return await getP(String(k)); }",
    ),
    (
        "loadTrim(",
        "async function loadTrim(k) { return await getP(k.trim()); }",
    ),
    (
        "loadLog(",
        r#"async function loadLog(k) { const r = await getP(k); console.log("loaded"); return r; }"#,
    ),
    (
        "loadVia(",
        "async function loadVia(k) { const w = await getW(k); return await getP(w.projectId); }",
    ),
    (
        "loadWrong(",
        "async function loadWrong(k) { const w = await getW(k); const r = await getP(w.projectId); if (r == null) { return null; } return w; }",
    ),
    (
        "loadData(",
        "async function loadData(k) { const r = await getW(k); return { data: r }; }",
    ),
    (
        "loadPData(",
        "async function loadPData(k) { const r = await getP(k); return { data: r }; }",
    ),
    ("setId(", "function setId(b, i) { b.id = i; }"),
    ("fillAll(", "function fillAll(b, r) { b.id = r.id; }"),
    (
        "both(",
        "function both(r, w) { return { id: r.id, name: w.name }; }",
    ),
    ("pick(", "function pick(a, r) { return r; }"),
    (
        "named(",
        "async function named(k) { return await getW(k); }",
    ),
    ("second(", "function second(a, r) { return r; }"),
    (
        "same2(",
        "function inner(r) { return r; }\nfunction same2(r) { return inner(r); }",
    ),
    ("sameLater(", "async function sameLater(r) { return r; }"),
    (
        "maybe(",
        "function maybe(r, o, c) { if (c) { return r; } return o; }",
    ),
    (
        "load2(",
        "async function first(k) { return await getW(k); }\nasync function load2(k) { return await first(k); }",
    ),
    (
        "loadP2(",
        "async function first(k) { return await getP(k); }\nasync function loadP2(k) { return await first(k); }",
    ),
    (
        "loadOr(",
        "async function loadOr(k, c, o) { if (c) { return await getW(k); } return o; }",
    ),
    (
        "loadPOr(",
        "async function loadPOr(k, c, o) { if (c) { return await getP(k); } return o; }",
    ),
    (
        "loadFor(",
        "async function loadFor(w) { return await getP(w.projectId); }",
    ),
    (
        "loadBy(",
        "async function loadBy(k) { return await strange(k); }",
    ),
    (
        "saveId(",
        r#"async function saveId(id, c) { await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id]); }"#,
    ),
    (
        "saveRow(",
        r#"async function saveRow(r, c) { await query("UPDATE projects SET c = $1 WHERE id = $2", [c, r.id]); }"#,
    ),
    ("check(", "function check(u, r) { may(u, r); }"),
    ("same(", "function same(r) { return r; }"),
    ("mk(", "function mk(r) { return { o: r }; }"),
    ("fill(", "function fill(b, r) { b.o = r; }"),
    ("load(", "async function load(k) { return await getW(k); }"),
    (
        "loadP(",
        "async function loadP(k) { return await getP(k); }",
    ),
    ("Box(", "class Box { constructor(b, r) { b.o = r; } }"),
    ("touch(", "function touch(b) { b.seen = 1; }"),
    ("loadT(", "function loadT(i) { return getP(i); }"),
    ("loadTW(", "function loadTW(i) { return getW(i); }"),
    (
        "loadNot(",
        r#"async function loadNot(k) { const r = await getP(k); if (!r) { throw new Error("none"); } return r; }"#,
    ),
    (
        "loadNotOwn(",
        r#"class Gone extends Error {}
async function loadNotOwn(k) { const r = await getP(k); if (!r) { throw new Gone("none"); } return r; }"#,
    ),
    (
        "twiceW(",
        "async function twiceW(k) { return await getW(k); }",
    ),
    (
        "twiceP(",
        "async function twiceP(k) { return await getP(k); }",
    ),
    ("fillFlat(", "function fillFlat(b, r) { b.row.id = r.id; }"),
    (
        "fillDeep(",
        "function fillDeep(b, r) { b.box.row.id = r.id; }",
    ),
    ("wrap(", "function wrap(r) { return { row: r }; }"),
    (
        "fillLater(",
        "async function fillLater(q, r) { const b = await q; b.id = r.id; }",
    ),
    (
        "fillBy(",
        "function fillBy(f, r) { const b = f(); b.id = r.id; }",
    ),
    ("poke(", "function poke(b, i) { b.id = i; }"),
    ("Late(", "class Late { constructor(b, i) { b.id = i; } }"),
    ("Field(", "class Field { x = strange(1); }"),
    (
        "doIt(",
        r#"async function doIt(u, p, c) { may(u, p); await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]); }"#,
    ),
    (
        "Acc(",
        "class Acc { constructor(x, v) { this.x = x; this.v = v; } get t() { this.x.id = this.v; return 1; } }",
    ),
];
const HELPERS_PY: &[(&str, &str)] = &[
    (
        "loadThrow(",
        r#"async def loadThrow(k):
    r = await getP(k)
    if r is None:
        raise ValueError("none")
    return r"#,
    ),
    (
        "loadOwn(",
        r#"class Missing(Exception):
    pass
async def loadOwn(k):
    r = await getP(k)
    if r is None:
        raise Missing("none")
    return r"#,
    ),
    (
        "loadText(",
        "async def loadText(k):\n    return await getP(str(k))",
    ),
    (
        "loadTrim(",
        "async def loadTrim(k):\n    return await getP(k.strip())",
    ),
    (
        "loadLog(",
        r#"async def loadLog(k):
    r = await getP(k)
    print("loaded")
    return r"#,
    ),
    (
        "loadVia(",
        "async def loadVia(k):\n    w = await getW(k)\n    return await getP(w.projectId)",
    ),
    (
        "loadWrong(",
        "async def loadWrong(k):\n    w = await getW(k)\n    r = await getP(w.projectId)\n    if r is None:\n        return None\n    return w",
    ),
    ("setId(", "def setId(b, i):\n    b.id = i"),
    ("fillAll(", "def fillAll(b, r):\n    b.id = r.id"),
    ("pick(", "def pick(a, r):\n    return r"),
    (
        "named(",
        "async def named(k):\n    return await getW(key=k)",
    ),
    ("second(", "def second(a, r):\n    return r"),
    (
        "same2(",
        "def inner(r):\n    return r\ndef same2(r):\n    return inner(r)",
    ),
    ("sameLater(", "async def sameLater(r):\n    return r"),
    (
        "maybe(",
        "def maybe(r, o, c):\n    if c:\n        return r\n    return o",
    ),
    (
        "load2(",
        "async def first(k):\n    return await getW(k)\nasync def load2(k):\n    return await first(k)",
    ),
    (
        "loadP2(",
        "async def first(k):\n    return await getP(k)\nasync def loadP2(k):\n    return await first(k)",
    ),
    (
        "loadOr(",
        "async def loadOr(k, c, o):\n    if c:\n        return await getW(k)\n    return o",
    ),
    (
        "loadPOr(",
        "async def loadPOr(k, c, o):\n    if c:\n        return await getP(k)\n    return o",
    ),
    (
        "loadFor(",
        "async def loadFor(w):\n    return await getP(w.projectId)",
    ),
    (
        "loadBy(",
        "async def loadBy(k):\n    return await strange(k)",
    ),
    (
        "saveId(",
        r#"async def saveId(id, c):
    await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id])"#,
    ),
    (
        "saveRow(",
        r#"async def saveRow(r, c):
    await query("UPDATE projects SET c = $1 WHERE id = $2", [c, r.id])"#,
    ),
    ("check(", "def check(u, r):\n    may(u, r)"),
    ("same(", "def same(r):\n    return r"),
    ("load(", "async def load(k):\n    return await getW(k)"),
    ("loadP(", "async def loadP(k):\n    return await getP(k)"),
    (
        "Obj(",
        "class Obj:\n    def __init__(self, id):\n        self.id = id",
    ),
    ("touch(", "def touch(b):\n    b.seen = 1"),
    ("loadT(", "def loadT(i):\n    return getP(i)"),
    ("loadTW(", "def loadTW(i):\n    return getW(i)"),
    (
        "loadNot(",
        r#"async def loadNot(k):
    r = await getP(k)
    if not r:
        raise ValueError("none")
    return r"#,
    ),
    (
        "loadNotOwn(",
        r#"class Gone(Exception):
    pass
async def loadNotOwn(k):
    r = await getP(k)
    if not r:
        raise Gone("none")
    return r"#,
    ),
    (
        "twiceW(",
        "async def twiceW(k):\n    return await getP(k)\nasync def twiceW(k):\n    return await getW(k)",
    ),
    (
        "twiceP(",
        "async def twiceP(k):\n    return await getW(k)\nasync def twiceP(k):\n    return await getP(k)",
    ),
    ("wrap(", "def wrap(r):\n    return [r]"),
    (
        "fillLater(",
        "async def fillLater(q, r):\n    b = await q\n    b.id = r.id",
    ),
    ("fillBy(", "def fillBy(f, r):\n    b = f()\n    b.id = r.id"),
    ("asyncio.", "import asyncio"),
    ("poke(", "def poke(b, i):\n    b.id = i"),
    (
        "doIt(",
        r#"async def doIt(u, p, c):
    may(u, p)
    await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
    ),
];

fn policy_for(file: &str, user_is_field: bool, change: &str) -> String {
    let mut text = POLICY.replace("FILE", file);
    if !user_is_field {
        text = text.replace("param:0.user", "param:0");
    }
    for (_, old, new) in POLICIES.iter().filter(|(name, ..)| *name == change) {
        assert_eq!(text.matches(old).count(), 1, "{old}");
        text = text.replace(old, new);
    }
    let lang = match file.rsplit_once('.') {
        Some((_, "tsx")) => "tsx",
        Some((_, "js")) => "javascript",
        Some((_, "py")) => "python",
        _ => return text,
    };
    text = text.replace(
        r#"{ import = "dblib", name = "save" }"#,
        &format!(r#"{{ lang = "{lang}", module = "dblib", name = "save" }}"#),
    );
    let may = if change == "later" {
        "async_throws"
    } else {
        "throws"
    };
    let can = if change == "later bool" {
        "async_returns_bool"
    } else {
        "returns_bool"
    };
    let mut guards = vec![("need", "returns_checked", "ret"), ("may", may, "arg:1")];
    if change.ends_with("bool") {
        guards.push(("can", can, "arg:1"));
    }
    for (name, kind, row) in guards {
        text += &format!(
            r#"[[guard]]
callee = {{ lang = "{lang}", module = "authlib", name = "{name}" }}
kind = "{kind}"
establishes = {{ pred = "Editor", args = ["arg:0", "{row}"] }}
"#
        );
    }
    text
}

fn source(python: bool, user: &str, body: &str) -> String {
    let helpers = if python { HELPERS_PY } else { HELPERS_JS };
    let used: String = helpers
        .iter()
        .filter(|(name, _)| body.contains(name))
        .map(|(_, text)| format!("{text}\n"))
        .collect();
    if python {
        let lines: String = body.lines().map(|line| format!("    {line}\n")).collect();
        format!(
            "from authlib import can, may, need\nfrom dblib import query, getW, getP, db, save\nfrom lib import strange\n{used}async def run({user}, k, j, c, row):\n{lines}"
        )
    } else {
        format!(
            "import {{ can, may, need }} from \"authlib\";\nimport {{ query, getW, getP, db, save }} from \"dblib\";\nimport {{ strange }} from \"lib\";\n{used}export async function run({user}, k, j, c, row) {{\n{body}\n}}\n"
        )
    }
}

fn tasks(file: &str, js: &str, body: &str, change: &str) -> Vec<VerificationTask> {
    let request = js.contains("request");
    let user = if request { "request" } else { "user" };
    let source = source(file.ends_with(".py"), user, body);
    let path = RepoPath::new(file).unwrap();
    let route = route_for(&path, classify_project_path(&path));
    let snapshot = ProjectSnapshot::new(
        Some(PolicySource::new(
            RepoPath::new("veryn.policy.toml").unwrap(),
            policy_for(file, request, change),
        )),
        [(
            CapturedPath::from_bytes(file.as_bytes()),
            ProjectEntry::Captured(SourceFile::new(
                route.grammar().unwrap().clone(),
                source.as_bytes(),
            )),
        )]
        .into(),
        Default::default(),
    )
    .unwrap();
    let report = cold::analyze_project(&snapshot).unwrap();
    report
        .shared()
        .values()
        .inspect(|shared| assert_eq!(shared.failure, None, "{source}"))
        .filter_map(|shared| shared.report.as_ref())
        .chain(report.analysis())
        .flat_map(|report| &report.obligations)
        .map(|finding| finding.task.clone())
        .collect()
}

fn word(state: &TaskState) -> String {
    match state {
        TaskState::Resolved(ResolvedClass::EstablishedUnderModel) => "PROOF".to_owned(),
        TaskState::Resolved(ResolvedClass::StaticCandidate) => "FINDING".to_owned(),
        TaskState::Unknown(causes) => {
            let causes: Vec<_> = causes.iter().map(|cause| cause.as_str()).collect();
            causes.join("+")
        }
        other => format!("{other:?}"),
    }
}

/// The answers of all obligations of the program, sorted.
fn answer(file: &str, row: &Row) -> String {
    let body = if file.ends_with(".py") {
        row.py
    } else {
        row.js
    };
    if body.is_empty() {
        return "-".to_owned();
    }
    let tasks = tasks(file, row.js, body, row.policy);
    let mut words: Vec<_> = tasks.iter().map(|task| word(&task.state)).collect();
    words.sort();
    words.join(" & ")
}

/// Every row of one kind in one language. All wrong rows are named, not only the first.
fn check(kind: Kind, language: usize) {
    let rows: Vec<_> = ROWS.iter().filter(|row| row.kind == kind).collect();
    assert!(!rows.is_empty());
    let wrong: Vec<_> = rows
        .iter()
        .filter_map(|row| {
            let got = answer(FILES[language], row);
            let want = row.want[language];
            (got != want).then(|| format!("{}: {got}, not {want}", row.name))
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "{}\n{}",
        FILES[language],
        wrong.join("\n")
    );
}

macro_rules! checks {
    ($($name:ident: $kind:ident $language:literal,)*) => {
        $(#[test]
        fn $name() {
            check($kind, $language);
        })*
    };
}

checks! {
    a_wrong_row_is_no_proof_in_typescript: Hit 0,
    a_wrong_row_is_no_proof_in_tsx: Hit 1,
    a_wrong_row_is_no_proof_in_javascript: Hit 2,
    a_wrong_row_is_no_proof_in_python: Hit 3,
    a_right_answer_stays_in_typescript: Stay 0,
    a_right_answer_stays_in_tsx: Stay 1,
    a_right_answer_stays_in_javascript: Stay 2,
    a_right_answer_stays_in_python: Stay 3,
    named_price_in_typescript: Cost 0,
    named_price_in_tsx: Cost 1,
    named_price_in_javascript: Cost 2,
    named_price_in_python: Cost 3,
    known_wrong_result_in_typescript: Open 0,
    known_wrong_result_in_tsx: Open 1,
    known_wrong_result_in_javascript: Open 2,
    known_wrong_result_in_python: Open 3,
}

const ROWS: &[Row] = &[
    Row {
        kind: Hit,
        name: "guard returned its argument, field set",
        policy: "",
        js: r#"const p = await getP(j);
const q = may(user, p);
q.id = k;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
q = may(user, p)
q.id = k
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "guard returned its argument, field set, after the write",
        policy: "",
        js: r#"const p = await getP(j);
const q = may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
q.id = k;"#,
        py: r#"p = await getP(j)
q = may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
q.id = k"#,
        want: [
            "PROOF",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "guard returned its argument, helper",
        policy: "",
        js: r#"const p = await getP(j);
const q = may(user, p);
poke(q, k);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
q = may(user, p)
poke(q, k)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "FINDING",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "guard returned its argument, helper, after the write",
        policy: "",
        js: r#"const p = await getP(j);
const q = may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
poke(q, k);"#,
        py: r#"p = await getP(j)
q = may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
poke(q, k)"#,
        want: [
            "PROOF",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "guard returned its argument, unknown call",
        policy: "",
        js: r#"const p = await getP(j);
const q = may(user, p);
strange(q, k);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
q = may(user, p)
strange(q, k)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["OpaqueCall", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Stay,
        name: "guard returned its argument, unknown call, after the write",
        policy: "",
        js: r#"const p = await getP(j);
const q = may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
strange(q, k);"#,
        py: r#"p = await getP(j)
q = may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
strange(q, k)"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Hit,
        name: "checked through the result, first name changed",
        policy: "",
        js: r#"const p = await getP(j);
const q = may(user, p);
may(user, q);
p.id = k;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, q.id]);"#,
        py: r#"p = await getP(j)
q = may(user, p)
may(user, q)
p.id = k
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, q.id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Cost,
        name: "checked through the result, first name changed, after the write",
        policy: "",
        js: r#"const p = await getP(j);
const q = may(user, p);
may(user, q);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, q.id]);
p.id = k;"#,
        py: r#"p = await getP(j)
q = may(user, p)
may(user, q)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, q.id])
p.id = k"#,
        want: [
            "UnboundResource",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "cached row, field set",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
may(user, p);
b.id = k;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
may(user, p)
b.id = k
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "cached row, field set, after the write",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
b.id = k;"#,
        py: r#"p = await getP(j)
b = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
b.id = k"#,
        want: [
            "PROOF",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "cached row, helper",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
may(user, p);
poke(b, k);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
may(user, p)
poke(b, k)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "FINDING",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "cached row, helper, after the write",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
poke(b, k);"#,
        py: r#"p = await getP(j)
b = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
poke(b, k)"#,
        want: [
            "PROOF",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "cached row, unknown call",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
may(user, p);
strange(b, k);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
may(user, p)
strange(b, k)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["OpaqueCall", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Stay,
        name: "cached row, unknown call, after the write",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
strange(b, k);"#,
        py: r#"p = await getP(j)
b = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
strange(b, k)"#,
        want: [
            "PROOF",
            "ContextUnsupported",
            "ContextUnsupported",
            "ContextUnsupported",
        ],
    },
    Row {
        kind: Hit,
        name: "loader returned a part of the request",
        policy: "",
        js: r#"const b = await getP(j);
may(user, row);
b.id = k;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id]);"#,
        py: r#"b = await getP(j)
may(user, row)
b.id = k
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Cost,
        name: "loader returned a part of the request, after the write",
        policy: "",
        js: r#"const b = await getP(j);
may(user, row);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id]);
b.id = k;"#,
        py: r#"b = await getP(j)
may(user, row)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id])
b.id = k"#,
        want: [
            "UnboundResource",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "loader returned a part of the request, key checked, after the write",
        policy: "",
        js: r#"const b = await getP(j);
may(user, row.id);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id]);
b.id = k;"#,
        py: r#"b = await getP(j)
may(user, row.id)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id])
b.id = k"#,
        want: [
            "PROOF",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "loader returned the user",
        policy: "",
        js: r#"const b = await getW(k);
may(user, row);
b.id = k;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id]);"#,
        py: r#"b = await getW(k)
may(user, row)
b.id = k
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Cost,
        name: "loader returned the user, after the write",
        policy: "",
        js: r#"const b = await getW(k);
may(user, row);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id]);
b.id = k;"#,
        py: r#"b = await getW(k)
may(user, row)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id])
b.id = k"#,
        want: [
            "UnboundResource",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "loader returned the user, key checked, after the write",
        policy: "",
        js: r#"const b = await getW(k);
may(user, row.id);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id]);
b.id = k;"#,
        py: r#"b = await getW(k)
may(user, row.id)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id])
b.id = k"#,
        want: [
            "PROOF",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "unknown call returned the row",
        policy: "",
        js: r#"const b = strange(j);
const p = await getP(j);
may(user, p);
b.id = k;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"b = strange(j)
p = await getP(j)
may(user, p)
b.id = k
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Cost,
        name: "unknown call returned the row, after the write",
        policy: "",
        js: r#"const b = strange(j);
const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
b.id = k;"#,
        py: r#"b = strange(j)
p = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
b.id = k"#,
        want: [
            "ContextUnsupported",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "function returned by an unknown call",
        policy: "",
        js: r#"const p = await getP(j);
const f = strange(p);
may(user, p);
f();
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
f = strange(p)
may(user, p)
f()
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["DynamicCall", "DynamicCall", "DynamicCall", "DynamicCall"],
    },
    Row {
        kind: Cost,
        name: "function returned by an unknown call, after the write",
        policy: "",
        js: r#"const p = await getP(j);
const f = strange(p);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
f();"#,
        py: r#"p = await getP(j)
f = strange(p)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
f()"#,
        want: [
            "UnboundResource",
            "UnboundResource",
            "UnboundResource",
            "UnboundResource",
        ],
    },
    Row {
        kind: Hit,
        name: "function returned by an unknown call, given nothing",
        policy: "",
        js: r#"const p = await getP(j);
const f = strange(j);
may(user, p);
f();
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
f = strange(j)
may(user, p)
f()
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["DynamicCall", "DynamicCall", "DynamicCall", "DynamicCall"],
    },
    Row {
        kind: Stay,
        name: "function returned by an unknown call, given nothing, after the write",
        policy: "",
        js: r#"const p = await getP(j);
const f = strange(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
f();"#,
        py: r#"p = await getP(j)
f = strange(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
f()"#,
        want: [
            "PROOF",
            "ContextUnsupported",
            "ContextUnsupported",
            "ContextUnsupported",
        ],
    },
    Row {
        kind: Hit,
        name: "function in the result of the check",
        policy: "",
        js: r#"const p = await getP(j);
const q = may(user, p);
q.run();
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
q = may(user, p)
q.run()
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["OpaqueCall", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Stay,
        name: "function in the result of the check, after the write",
        policy: "",
        js: r#"const p = await getP(j);
const q = may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
q.run();"#,
        py: r#"p = await getP(j)
q = may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
q.run()"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Hit,
        name: "function thrown by an unknown call",
        policy: "",
        js: r#"const p = await getP(j);
let f = null;
try { strange(p); } catch (e) { f = e; }
may(user, p);
f();
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
f = None
try:
    strange(p)
except Exception as e:
    f = e
may(user, p)
f()
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "DynamicCall+OpaqueCall+UnsupportedConstruct",
            "DynamicCall+OpaqueCall+UnsupportedConstruct",
            "DynamicCall+OpaqueCall+UnsupportedConstruct",
            "DynamicCall+OpaqueCall+UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "function thrown by an unknown call, after the write",
        policy: "",
        js: r#"const p = await getP(j);
let f = null;
try { strange(p); } catch (e) { f = e; }
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
f();"#,
        py: r#"p = await getP(j)
f = None
try:
    strange(p)
except Exception as e:
    f = e
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
f()"#,
        want: [
            "OpaqueCall+UnsupportedConstruct",
            "OpaqueCall+UnsupportedConstruct",
            "OpaqueCall+UnsupportedConstruct",
            "OpaqueCall+UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "own closure called",
        policy: "",
        js: r#"const p = await getP(j);
const f = () => { p.id = k; };
may(user, p);
f();
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: "",
        want: [
            "OpaqueCall",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "-",
        ],
    },
    Row {
        kind: Stay,
        name: "own closure called, after the write",
        policy: "",
        js: r#"const p = await getP(j);
const f = () => { p.id = k; };
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
f();"#,
        py: "",
        want: ["PROOF", "UnsupportedConstruct", "UnsupportedConstruct", "-"],
    },
    Row {
        kind: Hit,
        name: "imported function called",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
strange();
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
may(user, p)
strange()
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["MayMutation", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Stay,
        name: "imported function called, after the write",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
strange();"#,
        py: r#"p = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
strange()"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Cost,
        name: "logger called",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
console.log("x");
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
may(user, p)
print("x")
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "OpaqueCall",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "OpaqueCall",
        ],
    },
    Row {
        kind: Stay,
        name: "logger called, after the write",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
console.log("x");"#,
        py: r#"p = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
print("x")"#,
        want: [
            "PROOF",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "PROOF",
        ],
    },
    Row {
        kind: Hit,
        name: "callback in a statement",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
await query("SELECT c FROM workspaces WHERE id = $1", [() => { p.id = k; }]);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: "",
        want: [
            "OpaqueCall & UnboundResource",
            "UnsupportedConstruct & UnsupportedConstruct",
            "UnsupportedConstruct & UnsupportedConstruct",
            "-",
        ],
    },
    Row {
        kind: Stay,
        name: "callback in a statement, after the write",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
await query("SELECT c FROM workspaces WHERE id = $1", [() => { p.id = k; }]);"#,
        py: "",
        want: [
            "PROOF & UnboundResource",
            "UnsupportedConstruct & UnsupportedConstruct",
            "UnsupportedConstruct & UnsupportedConstruct",
            "-",
        ],
    },
    Row {
        kind: Hit,
        name: "constructor",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
new Late(p, k);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: "",
        want: [
            "OpaqueCall",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "-",
        ],
    },
    Row {
        kind: Stay,
        name: "constructor, after the write",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
new Late(p, k);"#,
        py: "",
        want: ["PROOF", "UnsupportedConstruct", "UnsupportedConstruct", "-"],
    },
    Row {
        kind: Hit,
        name: "constructor through another name",
        policy: "",
        js: r#"const p = await getP(j);
const B = Late;
may(user, p);
new B(p, k);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: "",
        want: [
            "OpaqueCall",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "-",
        ],
    },
    Row {
        kind: Stay,
        name: "constructor through another name, after the write",
        policy: "",
        js: r#"const p = await getP(j);
const B = Late;
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
new B(p, k);"#,
        py: "",
        want: ["PROOF", "UnsupportedConstruct", "UnsupportedConstruct", "-"],
    },
    Row {
        kind: Hit,
        name: "constructor with a field that runs code",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
new Field(1);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: "",
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "-",
        ],
    },
    Row {
        kind: Stay,
        name: "constructor with a field that runs code, after the write",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
new Field(1);"#,
        py: "",
        want: ["PROOF", "UnsupportedConstruct", "UnsupportedConstruct", "-"],
    },
    Row {
        kind: Hit,
        name: "computed write",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
p[c] = k;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
may(user, p)
p[c] = k
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "computed write, after the write",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
p[c] = k;"#,
        py: r#"p = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
p[c] = k"#,
        want: [
            "PROOF",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "conversion in a template",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
const s = `${row.view}`;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
may(user, p)
s = f"{row.view}"
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "conversion in a template, after the write",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
const s = `${row.view}`;"#,
        py: r#"p = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
s = f"{row.view}""#,
        want: [
            "PROOF",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "conversion in a comparison",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
const s = row.view < 3;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
may(user, p)
s = row.view < 3
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "conversion in a comparison, after the write",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
const s = row.view < 3;"#,
        py: r#"p = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
s = row.view < 3"#,
        want: [
            "PROOF",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "another await",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
await c;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
may(user, p)
await c
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["MayMutation", "DynamicCall", "DynamicCall", "DynamicCall"],
    },
    Row {
        kind: Stay,
        name: "another await, after the write",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
await c;"#,
        py: r#"p = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
await c"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Cost,
        name: "another load",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
const w = await getW(k);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
may(user, p)
w = await getW(k)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["MayMutation", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Stay,
        name: "another load, after the write",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
const w = await getW(k);"#,
        py: r#"p = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
w = await getW(k)"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Open,
        name: "getter",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
const v = row.view;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
may(user, p)
v = row.view
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Stay,
        name: "getter, after the write",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
const v = row.view;"#,
        py: r#"p = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
v = row.view"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Hit,
        name: "declared call before the check gets the row and a function of the caller",
        policy: "",
        js: r#"const p = await getP(j);
query("INSERT INTO log (x) VALUES ($1)", [1], p, c);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
query("INSERT INTO log (x) VALUES ($1)", [1], p, c)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "UnboundResource",
            "UnboundResource",
            "UnboundResource",
        ],
    },
    Row {
        kind: Hit,
        name: "declared call before the check gets the row and an object of the caller",
        policy: "",
        js: r#"const p = await getP(j);
query("INSERT INTO log (x) VALUES ($1)", [1], p, row);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
query("INSERT INTO log (x) VALUES ($1)", [1], p, row)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "UnboundResource",
            "UnboundResource",
            "UnboundResource",
        ],
    },
    Row {
        kind: Hit,
        name: "declared call before the check gets the row in its list and a function of the caller",
        policy: "",
        js: r#"const p = await getP(j);
query("INSERT INTO log (x) VALUES ($1)", [p], c);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
query("INSERT INTO log (x) VALUES ($1)", [p], c)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["MayMutation", "MayMutation", "MayMutation", "MayMutation"],
    },
    Row {
        kind: Hit,
        name: "declared call before the check gets the row in its list, a later one a function of the caller",
        policy: "",
        js: r#"const p = await getP(j);
query("INSERT INTO log (x) VALUES ($1)", [p]);
query("INSERT INTO log (x) VALUES ($1)", [1], c);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
query("INSERT INTO log (x) VALUES ($1)", [p])
query("INSERT INTO log (x) VALUES ($1)", [1], c)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["MayMutation", "MayMutation", "MayMutation", "MayMutation"],
    },
    Row {
        kind: Hit,
        name: "declared call before the check gets the row, a later one a function of the caller",
        policy: "",
        js: r#"const p = await getP(j);
query("INSERT INTO log (x) VALUES ($1)", [1], p);
query("INSERT INTO log (x) VALUES ($1)", [1], c);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
query("INSERT INTO log (x) VALUES ($1)", [1], p)
query("INSERT INTO log (x) VALUES ($1)", [1], c)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "UnboundResource",
            "UnboundResource",
            "UnboundResource",
        ],
    },
    Row {
        kind: Stay,
        name: "declared call before the check gets the id in its list and a function of the caller",
        policy: "",
        js: r#"const p = await getP(j);
query("INSERT INTO log (x) VALUES ($1)", [p.id], c);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
query("INSERT INTO log (x) VALUES ($1)", [p.id], c)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Stay,
        name: "declared call after the write gets the row and a function of the caller",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
query("INSERT INTO log (x) VALUES ($1)", [1], p, c);"#,
        py: r#"p = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
query("INSERT INTO log (x) VALUES ($1)", [1], p, c)"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Stay,
        name: "declared call before the check gets only a function of the caller",
        policy: "",
        js: r#"const p = await getP(j);
query("INSERT INTO log (x) VALUES ($1)", [1], c);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
query("INSERT INTO log (x) VALUES ($1)", [1], c)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Stay,
        name: "one check in each branch",
        policy: "",
        js: r#"const p = await getP(j);
if (c) { may(user, p); } else { may(user, p); }
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
if c is None:
    may(user, p)
else:
    may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["PROOF", "PROOF", "PROOF", "UnsupportedConstruct"],
    },
    Row {
        kind: Hit,
        name: "one check in each branch, a change behind one",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
if (c) { may(user, p); b.id = k; } else { may(user, p); }
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
if c is None:
    may(user, p)
    b.id = k
else:
    may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "change on one path",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
may(user, p);
if (c) { b.id = k; }
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
may(user, p)
if c is None:
    b.id = k
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "plain branch between",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
let v = 1;
if (c) { v = 2; }
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
may(user, p)
v = 1
if c is None:
    v = 2
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["PROOF", "PROOF", "PROOF", "UnsupportedConstruct"],
    },
    Row {
        kind: Cost,
        name: "checked again after the change",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
may(user, p);
b.id = k;
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
may(user, p)
b.id = k
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "UnboundResource",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "key checked, its row changed after the write",
        policy: "",
        js: r#"const p = await getP(j);
const id = p.id;
may(user, id);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id]);
p.id = k;"#,
        py: r#"p = await getP(j)
id = p.id
may(user, id)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id])
p.id = k"#,
        want: [
            "PROOF",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "in a loop, change after the write",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
may(user, p);
for (const x of c) { await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]); b.id = k; }"#,
        py: r#"p = await getP(j)
b = await getP(j)
may(user, p)
for x in c:
    await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
    b.id = k"#,
        want: [
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Cost,
        name: "write in a loop",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
for (const x of c) { await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]); }"#,
        py: r#"p = await getP(j)
may(user, p)
for x in c:
    await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "check and write in a loop",
        policy: "",
        js: r#"const p = await getP(j);
for (const x of c) { may(user, p); await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]); }"#,
        py: r#"p = await getP(j)
for x in c:
    may(user, p)
    await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "PROOF",
            "ContextUnsupported",
            "ContextUnsupported",
            "ContextUnsupported",
        ],
    },
    Row {
        kind: Cost,
        name: "write after a loop",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
for (const x of c) { }
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
may(user, p)
for x in c:
    pass
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "yes or no guard",
        policy: "bool",
        js: r#"const p = await getP(j);
if (!can(user, p)) { return; }
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
if not can(user, p):
    return
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Stay,
        name: "yes or no guard, awaited",
        policy: "later bool",
        js: r#"const p = await getP(j);
if (!(await can(user, p))) { return; }
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
if not await can(user, p):
    return
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["PROOF", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Stay,
        name: "yes or no guard, answer in a local",
        policy: "later bool",
        js: r#"const p = await getP(j);
const ok = await can(user, p);
if (!ok) { return; }
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
ok = await can(user, p)
if not ok:
    return
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["PROOF", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Hit,
        name: "a second guard whose answer is ignored",
        policy: "bool",
        js: r#"const p = await getP(j);
const b = await getP(j);
may(user, p);
b.id = k;
const ok = can(user, p);
let v = 1;
if (ok) { v = 2; }
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
may(user, p)
b.id = k
ok = can(user, p)
v = 1
if ok:
    v = 2
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "check with await",
        policy: "later",
        js: r#"const p = await getP(j);
await may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
await may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["PROOF", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Stay,
        name: "key in a local",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
const id = p.id;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id]);"#,
        py: r#"p = await getP(j)
may(user, p)
id = p.id
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id])"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Stay,
        name: "key read before the check",
        policy: "",
        js: r#"const p = await getP(j);
const id = p.id;
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id]);"#,
        py: r#"p = await getP(j)
id = p.id
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id])"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Stay,
        name: "values in a local list",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
const v = [c, p.id];
await query("UPDATE projects SET c = $1 WHERE id = $2", v);"#,
        py: r#"p = await getP(j)
may(user, p)
v = [c, p.id]
await query("UPDATE projects SET c = $1 WHERE id = $2", v)"#,
        want: [
            "UnboundResource",
            "UnboundResource",
            "UnboundResource",
            "UnboundResource",
        ],
    },
    Row {
        kind: Cost,
        name: "test for null between",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
if (c === null) { return; }
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
may(user, p)
if c is None:
    return
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "test of a value between",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
if (!c) { return; }
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: "",
        want: ["PROOF", "PROOF", "PROOF", "-"],
    },
    Row {
        kind: Cost,
        name: "test of a value between, Python",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
may(user, p)
if not c:
    return
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["PROOF", "PROOF", "PROOF", "MayMutation"],
    },
    Row {
        kind: Cost,
        name: "comparison between",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
if (c > 3) { return; }
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
may(user, p)
if c > 3:
    return
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Cost,
        name: "own object between",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
const o = { id: p.id };
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, o.id]);"#,
        py: "",
        want: [
            "FINDING",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "-",
        ],
    },
    Row {
        kind: Stay,
        name: "check and write inside a try",
        policy: "",
        js: r#"const p = await getP(j);
try { may(user, p); await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]); } catch (e) { return; }"#,
        py: r#"p = await getP(j)
try:
    may(user, p)
    await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
except Exception:
    return"#,
        want: ["PROOF", "PROOF", "PROOF", "ContextUnsupported"],
    },
    Row {
        kind: Cost,
        name: "check in a helper",
        policy: "",
        js: r#"const p = await getP(j);
check(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
check(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["MayMutation", "OpaqueCall", "OpaqueCall", "MayMutation"],
    },
    Row {
        kind: Cost,
        name: "write in a helper",
        policy: "",
        js: "const p = await getP(j);\nmay(user, p);\nawait saveRow(p, c);",
        py: "p = await getP(j)\nmay(user, p)\nawait saveRow(p, c)",
        want: [
            "MayMutation",
            "InterproceduralNotSupported & UnsupportedConstruct",
            "InterproceduralNotSupported & UnsupportedConstruct",
            "InterproceduralNotSupported & MayMutation",
        ],
    },
    Row {
        kind: Cost,
        name: "check and write in a helper",
        policy: "",
        js: "const p = await getP(j);\nawait doIt(user, p, c);",
        py: "p = await getP(j)\nawait doIt(user, p, c)",
        want: [
            "MayMutation",
            "InterproceduralNotSupported & OpaqueCall",
            "InterproceduralNotSupported & OpaqueCall",
            "InterproceduralNotSupported & MayMutation",
        ],
    },
    Row {
        kind: Hit,
        name: "linked by load, key checked, field set before the check",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
b.id = k;
may(user, j);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
b.id = k
may(user, j)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "linked by load, key checked, unknown call before the check",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
strange(b, k);
may(user, j);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
strange(b, k)
may(user, j)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["OpaqueCall", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Cost,
        name: "linked by load, key checked, two loads, no change",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
may(user, j);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
may(user, j)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["MayMutation", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Stay,
        name: "linked by load, key checked, one load, no change",
        policy: "",
        js: r#"const p = await getP(j);
may(user, j);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
may(user, j)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["PROOF", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Hit,
        name: "linked by load, row checked, field set before the check",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
b.id = k;
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
b.id = k
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "linked by load, row checked, unknown call before the check",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
strange(b, k);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
strange(b, k)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j])"#,
        want: ["OpaqueCall", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Cost,
        name: "linked by load, row checked, two loads, no change",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j])"#,
        want: ["MayMutation", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Stay,
        name: "linked by load, row checked, one load, no change",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j]);"#,
        py: r#"p = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j])"#,
        want: ["PROOF", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Hit,
        name: "linked by load, key of the row checked, field set before the check",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
b.id = k;
may(user, p.id);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
b.id = k
may(user, p.id)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "linked by load, key of the row checked, unknown call before the check",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
strange(b, k);
may(user, p.id);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
strange(b, k)
may(user, p.id)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j])"#,
        want: ["OpaqueCall", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Cost,
        name: "linked by load, key of the row checked, two loads, no change",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
may(user, p.id);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
may(user, p.id)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j])"#,
        want: ["MayMutation", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Stay,
        name: "linked by load, key of the row checked, one load, no change",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p.id);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j]);"#,
        py: r#"p = await getP(j)
may(user, p.id)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j])"#,
        want: ["PROOF", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Hit,
        name: "linked by key read before the check, field set before the check",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
const id = p.id;
b.id = k;
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
id = p.id
b.id = k
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "linked by key read before the check, unknown call before the check",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
const id = p.id;
strange(b, k);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
id = p.id
strange(b, k)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id])"#,
        want: ["MayMutation", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Stay,
        name: "linked by key read before the check, two loads, no change",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
const id = p.id;
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
id = p.id
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id])"#,
        want: [
            "PROOF",
            "ContextUnsupported",
            "ContextUnsupported",
            "ContextUnsupported",
        ],
    },
    Row {
        kind: Stay,
        name: "linked by key read before the check, one load, no change",
        policy: "",
        js: r#"const p = await getP(j);
const id = p.id;
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id]);"#,
        py: r#"p = await getP(j)
id = p.id
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id])"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Hit,
        name: "linked by checked key read before, field set before the check",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
const id = p.id;
b.id = k;
may(user, id);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
id = p.id
b.id = k
may(user, id)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "linked by checked key read before, unknown call before the check",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
const id = p.id;
strange(b, k);
may(user, id);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
id = p.id
strange(b, k)
may(user, id)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["MayMutation", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Stay,
        name: "linked by checked key read before, two loads, no change",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
const id = p.id;
may(user, id);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
id = p.id
may(user, id)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "PROOF",
            "UnboundResource",
            "UnboundResource",
            "UnboundResource",
        ],
    },
    Row {
        kind: Stay,
        name: "linked by checked key read before, one load, no change",
        policy: "",
        js: r#"const p = await getP(j);
const id = p.id;
may(user, id);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
id = p.id
may(user, id)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Hit,
        name: "getter of another object",
        policy: "",
        js: r#"const p = await getP(j);
const b = { get t() { p.id = k; return 1; } };
may(user, p);
const t = b.t;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
class B:
    @property
    def t(self):
        p.id = k
        return 1
b = B()
may(user, p)
t = b.t
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "getter of another object, before the check",
        policy: "",
        js: r#"const p = await getP(j);
const b = { get t() { p.id = k; return 1; } };
const t = b.t;
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
class B:
    @property
    def t(self):
        p.id = k
        return 1
b = B()
t = b.t
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "PROOF",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "getter of another object, destructured",
        policy: "",
        js: r#"const p = await getP(j);
const b = { get t() { p.id = k; return 1; } };
may(user, p);
const { t } = b;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: "",
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "-",
        ],
    },
    Row {
        kind: Stay,
        name: "getter of another object, destructured, before the check",
        policy: "",
        js: r#"const p = await getP(j);
const b = { get t() { p.id = k; return 1; } };
const { t } = b;
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: "",
        want: ["PROOF", "UnsupportedConstruct", "UnsupportedConstruct", "-"],
    },
    Row {
        kind: Hit,
        name: "setter of another object",
        policy: "",
        js: r#"const p = await getP(j);
const b = { set t(v) { p.id = k; } };
may(user, p);
b.t = 1;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: "",
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "-",
        ],
    },
    Row {
        kind: Stay,
        name: "setter of another object, before the check",
        policy: "",
        js: r#"const p = await getP(j);
const b = { set t(v) { p.id = k; } };
b.t = 1;
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: "",
        want: ["PROOF", "UnsupportedConstruct", "UnsupportedConstruct", "-"],
    },
    Row {
        kind: Hit,
        name: "getter of a class",
        policy: "",
        js: r#"const p = await getP(j);
const b = new Acc(p, k);
may(user, p);
const t = b.t;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: "",
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "-",
        ],
    },
    Row {
        kind: Cost,
        name: "getter of a class, before the check",
        policy: "",
        js: r#"const p = await getP(j);
const b = new Acc(p, k);
const t = b.t;
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: "",
        want: [
            "UnboundResource",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "-",
        ],
    },
    Row {
        kind: Stay,
        name: "getter of a class that was not given the row, before the check",
        policy: "",
        js: r#"const p = await getP(j);
const b = new Acc(c, k);
const t = b.t;
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: "",
        want: ["PROOF", "UnsupportedConstruct", "UnsupportedConstruct", "-"],
    },
    Row {
        kind: Hit,
        name: "getter of an imported object",
        policy: "",
        js: r#"const p = await getP(j);
strange.row = p;
may(user, p);
const t = strange.t;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: "",
        want: [
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "-",
        ],
    },
    Row {
        kind: Cost,
        name: "getter of an imported object, before the check",
        policy: "",
        js: r#"const p = await getP(j);
strange.row = p;
const t = strange.t;
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: "",
        want: [
            "UnboundResource",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "-",
        ],
    },
    Row {
        kind: Stay,
        name: "getter of an imported object that was not given the row, before the check",
        policy: "",
        js: r#"const p = await getP(j);
const t = strange.t;
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: "",
        want: ["PROOF", "UnsupportedConstruct", "UnsupportedConstruct", "-"],
    },
    Row {
        kind: Hit,
        name: "getter in the list of the statement",
        policy: "",
        js: r#"const p = await getP(j);
const b = { get t() { p.id = k; return 1; } };
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [b.t, p.id]);"#,
        py: "",
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "-",
        ],
    },
    Row {
        kind: Stay,
        name: "field of a loaded row in the list of the statement",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [p.name, p.id]);"#,
        py: r#"p = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [p.name, p.id])"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Stay,
        name: "field of a parameter in the list of the statement",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [row.name, p.id]);"#,
        py: r#"p = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [row.name, p.id])"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Hit,
        name: "awaited check, unknown call before the load",
        policy: "later",
        js: r#"strange();
const p = await getP(j);
await may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"strange()
p = await getP(j)
await may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["MayMutation", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Cost,
        name: "awaited check, logger before the load",
        policy: "later",
        js: r#"console.log("x");
const p = await getP(j);
await may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"print("x")
p = await getP(j)
await may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "OpaqueCall",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "OpaqueCall",
        ],
    },
    Row {
        kind: Stay,
        name: "awaited check, another declared load before",
        policy: "later",
        js: r#"const w = await getW(k);
const p = await getP(j);
await may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"w = await getW(k)
p = await getP(j)
await may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["PROOF", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Stay,
        name: "own rows",
        policy: "owner",
        js: r#"await query("SELECT c FROM docs WHERE owner_id = $1", [request.user.id]);"#,
        py: r#"await query("SELECT c FROM docs WHERE owner_id = $1", [request.user.id])"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Hit,
        name: "own rows, unknown call before",
        policy: "owner",
        js: r#"strange();
await query("SELECT c FROM docs WHERE owner_id = $1", [request.user.id]);"#,
        py: r#"strange()
await query("SELECT c FROM docs WHERE owner_id = $1", [request.user.id])"#,
        want: ["MayMutation", "MayMutation", "MayMutation", "MayMutation"],
    },
    Row {
        kind: Stay,
        name: "own rows, unknown call after",
        policy: "owner",
        js: r#"await query("SELECT c FROM docs WHERE owner_id = $1", [request.user.id]);
strange();"#,
        py: r#"await query("SELECT c FROM docs WHERE owner_id = $1", [request.user.id])
strange()"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Cost,
        name: "own rows, a check before",
        policy: "owner",
        js: r#"may(request.user, j);
await query("SELECT c FROM docs WHERE owner_id = $1", [request.user.id]);"#,
        py: r#"may(request.user, j)
await query("SELECT c FROM docs WHERE owner_id = $1", [request.user.id])"#,
        want: ["MayMutation", "MayMutation", "MayMutation", "MayMutation"],
    },
    Row {
        kind: Stay,
        name: "own rows, the id of another",
        policy: "owner",
        js: r#"await query("SELECT c FROM docs WHERE owner_id = $1", [request.params.id]);"#,
        py: r#"await query("SELECT c FROM docs WHERE owner_id = $1", [request.params.id])"#,
        want: ["FINDING", "FINDING", "FINDING", "FINDING"],
    },
    Row {
        kind: Hit,
        name: "unknown call before the check, the user from the request",
        policy: "",
        js: r#"strange();
may(request.user, j);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j]);"#,
        py: r#"strange()
may(request.user, j)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j])"#,
        want: ["MayMutation", "MayMutation", "MayMutation", "MayMutation"],
    },
    Row {
        kind: Hit,
        name: "unknown wait before the check, the user from the request",
        policy: "",
        js: r#"await c;
may(request.user, j);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j]);"#,
        py: r#"await c
may(request.user, j)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j])"#,
        want: ["MayMutation", "MayMutation", "MayMutation", "MayMutation"],
    },
    Row {
        kind: Stay,
        name: "no call before the check, the user from the request",
        policy: "",
        js: r#"may(request.user, j);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j]);
strange();"#,
        py: r#"may(request.user, j)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j])
strange()"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Hit,
        name: "unknown call before the check, the checked and the written value from the request",
        policy: "",
        js: r#"strange();
may(user, row);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id]);"#,
        py: r#"strange()
may(user, row)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id])"#,
        want: ["MayMutation", "MayMutation", "MayMutation", "MayMutation"],
    },
    Row {
        kind: Hit,
        name: "unknown wait before the check, the checked and the written value from the request",
        policy: "",
        js: r#"await c;
may(user, row);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id]);"#,
        py: r#"await c
may(user, row)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id])"#,
        want: ["MayMutation", "MayMutation", "MayMutation", "MayMutation"],
    },
    Row {
        kind: Cost,
        name: "no call before the check, the checked and the written value from the request",
        policy: "",
        js: r#"may(user, row);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id]);
strange();"#,
        py: r#"may(user, row)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id])
strange()"#,
        want: [
            "UnboundResource",
            "UnboundResource",
            "UnboundResource",
            "UnboundResource",
        ],
    },
    Row {
        kind: Stay,
        name: "no call before the check, the key of the row",
        policy: "",
        js: r#"may(user, row.id);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id]);
strange();"#,
        py: r#"may(user, row.id)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row.id])
strange()"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Hit,
        name: "unknown call before the check, everything from the request",
        policy: "",
        js: r#"strange();
may(request.user, request.doc);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, request.doc.id]);"#,
        py: r#"strange()
may(request.user, request.doc)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, request.doc.id])"#,
        want: ["MayMutation", "MayMutation", "MayMutation", "MayMutation"],
    },
    Row {
        kind: Hit,
        name: "unknown wait before the check, everything from the request",
        policy: "",
        js: r#"await c;
may(request.user, request.doc);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, request.doc.id]);"#,
        py: r#"await c
may(request.user, request.doc)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, request.doc.id])"#,
        want: ["MayMutation", "MayMutation", "MayMutation", "MayMutation"],
    },
    Row {
        kind: Cost,
        name: "no call before the check, everything from the request",
        policy: "",
        js: r#"may(request.user, request.doc);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, request.doc.id]);
strange();"#,
        py: r#"may(request.user, request.doc)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, request.doc.id])
strange()"#,
        want: [
            "UnboundResource",
            "UnboundResource",
            "UnboundResource",
            "UnboundResource",
        ],
    },
    Row {
        kind: Stay,
        name: "no call before the check, the key from the request",
        policy: "",
        js: r#"may(request.user, request.doc.id);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, request.doc.id]);
strange();"#,
        py: r#"may(request.user, request.doc.id)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, request.doc.id])
strange()"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Cost,
        name: "logger before the check, everything from the request",
        policy: "",
        js: r#"console.log("x");
may(request.user, request.doc);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, request.doc.id]);"#,
        py: r#"print("x")
may(request.user, request.doc)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, request.doc.id])"#,
        want: [
            "OpaqueCall",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "MayMutation",
        ],
    },
    Row {
        kind: Stay,
        name: "unknown call before the check, plain parameters",
        policy: "",
        js: r#"strange();
may(user, j);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j]);"#,
        py: r#"strange()
may(user, j)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, j])"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Stay,
        name: "unknown call before the load, plain user",
        policy: "",
        js: r#"strange();
const p = await getP(j);
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"strange()
p = await getP(j)
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Hit,
        name: "statement awaited late, field set",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
const q = query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
p.id = k;
await q;"#,
        py: r#"p = await getP(j)
may(user, p)
q = query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
p.id = k
await q"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "statement awaited at once by name, field set after",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
const q = query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
await q;
p.id = k;"#,
        py: r#"p = await getP(j)
may(user, p)
q = query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
await q
p.id = k"#,
        want: [
            "PROOF",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "statement awaited late, unknown call",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
const q = query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
strange(p);
await q;"#,
        py: r#"p = await getP(j)
may(user, p)
q = query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
strange(p)
await q"#,
        want: ["MayMutation", "MayMutation", "MayMutation", "MayMutation"],
    },
    Row {
        kind: Stay,
        name: "statement awaited at once by name, unknown call after",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
const q = query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
await q;
strange(p);"#,
        py: r#"p = await getP(j)
may(user, p)
q = query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
await q
strange(p)"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Hit,
        name: "statement as a task",
        policy: "",
        js: "",
        py: r#"p = await getP(j)
may(user, p)
q = query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
t = asyncio.create_task(q)
strange(p)
await t"#,
        want: ["-", "-", "-", "MayMutation"],
    },
    Row {
        kind: Hit,
        name: "statement given to another call",
        policy: "",
        js: "",
        py: r#"p = await getP(j)
may(user, p)
q = query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
strange(q)"#,
        want: ["-", "-", "-", "MayMutation"],
    },
    Row {
        kind: Hit,
        name: "statement returned late",
        policy: "",
        js: "",
        py: r#"p = await getP(j)
may(user, p)
q = query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
strange(p)
return q"#,
        want: ["-", "-", "-", "MayMutation"],
    },
    Row {
        kind: Stay,
        name: "statement returned at once",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
return query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
may(user, p)
return query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Stay,
        name: "statement never awaited",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);
strange(p);"#,
        py: r#"p = await getP(j)
may(user, p)
query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
strange(p)"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Hit,
        name: "change in a finally",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
may(user, p);
try { const v = p.name; } finally { b.id = k; }
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
may(user, p)
try:
    v = p.name
finally:
    b.id = k
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "change in a catch",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
may(user, p);
try { const v = p.name; } catch (e) { b.id = k; }
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
may(user, p)
try:
    v = p.name
except Exception:
    b.id = k
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Cost,
        name: "a finally that changes nothing",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
let v = 1;
try { v = p.name; } finally { v = 2; }
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
may(user, p)
try:
    v = p.name
finally:
    v = 2
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "UnsupportedConstruct",
            "MayMutation",
            "MayMutation",
            "MayMutation",
        ],
    },
    Row {
        kind: Hit,
        name: "unknown call in a finally",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
let v = 1;
try { v = p.name; } finally { strange(); }
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
may(user, p)
try:
    v = p.name
finally:
    strange()
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "UnsupportedConstruct",
            "OpaqueCall",
            "OpaqueCall",
            "OpaqueCall",
        ],
    },
    Row {
        kind: Hit,
        name: "unknown call in a catch",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
let v = 1;
try { v = p.name; } catch (e) { strange(); }
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
may(user, p)
try:
    v = p.name
except Exception:
    strange()
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "OpaqueCall+UnsupportedConstruct",
            "OpaqueCall+UnsupportedConstruct",
            "OpaqueCall+UnsupportedConstruct",
        ],
    },
    Row {
        kind: Cost,
        name: "result given to a call",
        policy: "",
        js: "",
        py: r#"p = await getP(j)
may(user, p)
rows = query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
return strange(rows)"#,
        want: ["-", "-", "-", "MayMutation"],
    },
    Row {
        kind: Cost,
        name: "result returned later",
        policy: "",
        js: "",
        py: r#"p = await getP(j)
may(user, p)
rows = query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
v = p.name
return rows"#,
        want: ["-", "-", "-", "MayMutation"],
    },
    Row {
        kind: Cost,
        name: "field of the result",
        policy: "",
        js: "",
        py: r#"p = await getP(j)
may(user, p)
rows = query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
return rows.count"#,
        want: ["-", "-", "-", "ContextUnsupported"],
    },
    Row {
        kind: Hit,
        name: "async loop before the check, everything from the request",
        policy: "",
        js: r#"for await (const x of c) { }
may(request.user, request.doc);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, request.doc.id]);"#,
        py: r#"async for x in c:
    pass
may(request.user, request.doc)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, request.doc.id])"#,
        want: [
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Cost,
        name: "plain loop before the check, everything from the request",
        policy: "",
        js: r#"for (const x of c) { }
may(request.user, request.doc);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, request.doc.id]);"#,
        py: r#"for x in c:
    pass
may(request.user, request.doc)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, request.doc.id])"#,
        want: [
            "UnboundResource",
            "UnboundResource",
            "UnboundResource",
            "UnboundResource",
        ],
    },
    Row {
        kind: Stay,
        name: "plain loop before the check, the key from the request",
        policy: "",
        js: r#"for (const x of c) { }
may(request.user, request.doc.id);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, request.doc.id]);"#,
        py: r#"for x in c:
    pass
may(request.user, request.doc.id)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, request.doc.id])"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Stay,
        name: "array pattern before the check",
        policy: "",
        js: r#"const p = await getP(j);
const [a, b] = c;
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
a, b = c
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "PROOF",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "array pattern, no check",
        policy: "",
        js: r#"const p = await getP(j);
const [a, b] = c;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
a, b = c
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "array pattern of a call, no check",
        policy: "",
        js: r#"const [x, y] = await loadPair("1");
const doc = request.doc;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, doc]);"#,
        py: r#"x, y = await loadPair("1")
doc = request.doc
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, doc])"#,
        want: [
            "FINDING",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Cost,
        name: "array pattern of a call before the check",
        policy: "",
        js: r#"const [x, y] = await loadPair("1");
const doc = request.doc;
may(request.user, doc);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, doc]);"#,
        py: r#"x, y = await loadPair("1")
doc = request.doc
may(request.user, doc)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, doc])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "array pattern of a call before the check, plain parameters",
        policy: "",
        js: r#"const [x, y] = await loadPair("1");
may(user, row);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row]);"#,
        py: r#"x, y = await loadPair("1")
may(user, row)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, row])"#,
        want: [
            "PROOF",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Cost,
        name: "null test after the load, key checked, strict",
        policy: "",
        js: r#"const p = await getP(j);
if (p === null) { return; }
may(user, j);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
if p is None:
    return
may(user, j)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "null test after the load, row checked, strict",
        policy: "",
        js: r#"const p = await getP(j);
if (p === null) { return; }
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
if p is None:
    return
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "PROOF",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Cost,
        name: "null test after the load, key checked, loose",
        policy: "",
        js: r#"const p = await getP(j);
if (p == null) { return; }
may(user, j);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
if p is None:
    return
may(user, j)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "null test after the load, row checked, loose",
        policy: "",
        js: r#"const p = await getP(j);
if (p == null) { return; }
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
if p is None:
    return
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "PROOF",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "null test after the load, key checked, truth",
        policy: "",
        js: r#"const p = await getP(j);
if (!p) { return; }
may(user, j);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
if not p:
    return
may(user, j)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["PROOF", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Stay,
        name: "null test after the load, row checked, truth",
        policy: "",
        js: r#"const p = await getP(j);
if (!p) { return; }
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
if not p:
    return
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Stay,
        name: "object literal in the statement",
        policy: "explicit",
        js: "const p = await getP(j);\nmay(user, p);\nawait save(p, { c: c });",
        py: r#"p = await getP(j)
may(user, p)
await save(p, {"c": c})"#,
        want: [
            "PROOF",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "object literal with fields of the row and the request",
        policy: "explicit",
        js: "const p = await getP(j);\nmay(user, p);\nawait save(p, { c: row.name, d: { e: p.name } });",
        py: "",
        want: ["PROOF", "UnsupportedConstruct", "UnsupportedConstruct", "-"],
    },
    Row {
        kind: Hit,
        name: "object literal in the statement, change before it",
        policy: "explicit",
        js: "const p = await getP(j);\nconst b = await getP(j);\nmay(user, p);\nb.id = k;\nawait save(p, { c: c });",
        py: r#"p = await getP(j)
b = await getP(j)
may(user, p)
b.id = k
await save(p, {"c": c})"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "setter in a literal that is written at once",
        policy: "",
        js: r#"const p = await getP(j);
may(user, p);
({ set t(v) { p.id = k; } }).t = 1;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: "",
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "-",
        ],
    },
    Row {
        kind: Hit,
        name: "setter in a literal, the check in the value",
        policy: "",
        js: r#"const p = await getP(j);
({ set t(v) { p.id = k; } }).t = may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: "",
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "-",
        ],
    },
    Row {
        kind: Hit,
        name: "literal with a call in it",
        policy: "explicit",
        js: "const p = await getP(j);\nmay(user, p);\nawait save(p, { c: strange(j) });",
        py: "",
        want: [
            "OpaqueCall",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "-",
        ],
    },
    Row {
        kind: Hit,
        name: "merged key, changed before the check",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
let id = p.id;
if (c) { id = p.id; }
b.id = k;
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
id = p.id
if c is None:
    id = p.id
b.id = k
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "merged key",
        policy: "",
        js: r#"const p = await getP(j);
let id = p.id;
if (c) { id = p.id; }
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id]);"#,
        py: r#"p = await getP(j)
id = p.id
if c is None:
    id = p.id
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id])"#,
        want: ["PROOF", "PROOF", "PROOF", "UnsupportedConstruct"],
    },
    Row {
        kind: Hit,
        name: "conditional key, changed before the check",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
const id = c ? p.id : p.id;
b.id = k;
may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
id = p.id if c is None else p.id
b.id = k
may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "load started and awaited apart, a change after the wait",
        policy: "",
        js: r#"const b = await getP(j);
const h = getP(j);
const p = await h;
b.id = k;
may(user, j);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"b = await getP(j)
h = getP(j)
p = await h
b.id = k
may(user, j)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Stay,
        name: "load started and awaited apart",
        policy: "",
        js: r#"const h = getP(j);
const p = await h;
may(user, j);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"h = getP(j)
p = await h
may(user, j)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["PROOF", "OpaqueCall", "OpaqueCall", "OpaqueCall"],
    },
    Row {
        kind: Hit,
        name: "unknown call in the arguments of an awaited check",
        policy: "later",
        js: r#"const p = await getP(j);
await may(user, p, strange());
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
await may(user, p, strange())
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "GuardActionMismatch",
            "GuardActionMismatch+OpaqueCall",
            "GuardActionMismatch+OpaqueCall",
            "GuardActionMismatch+OpaqueCall",
        ],
    },
    Row {
        kind: Hit,
        name: "unknown call before an awaited check of a parameter",
        policy: "later",
        js: r#"strange();
await may(user, k);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, k]);"#,
        py: r#"strange()
await may(user, k)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, k])"#,
        want: ["MayMutation", "MayMutation", "MayMutation", "MayMutation"],
    },
    Row {
        kind: Stay,
        name: "no call before an awaited check of a parameter",
        policy: "later",
        js: r#"await may(user, k);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, k]);"#,
        py: r#"await may(user, k)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, k])"#,
        want: ["PROOF", "PROOF", "PROOF", "PROOF"],
    },
    Row {
        kind: Hit,
        name: "import iterated before an awaited check",
        policy: "later",
        js: r#"const p = await getP(j);
for (const x of strange) { }
await may(user, p);
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
for x in strange:
    pass
await may(user, p)
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "literal with a change of a cached row in it",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
may(user, p);
const o = { a: 1, d: (b.id = k) };
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: "",
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "-",
        ],
    },
    Row {
        kind: Hit,
        name: "literal with a prototype whose getter is read",
        policy: "",
        js: r#"const p = await getP(j);
const b = { get t() { p.id = k; return 1; } };
may(user, p);
const o = { __proto__: b };
const t = o.t;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: "",
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "-",
        ],
    },
    Row {
        kind: Cost,
        name: "test of a parameter between, then return",
        policy: "",
        js: "",
        py: r#"p = await getP(j)
may(user, p)
if c:
    return
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["-", "-", "-", "MayMutation"],
    },
    Row {
        kind: Hit,
        name: "write in a helper, cached row changed before it",
        policy: "",
        js: "const p = await getP(j);\nconst b = await getP(j);\nmay(user, p);\nb.id = k;\nawait saveRow(p, c);",
        py: "p = await getP(j)\nb = await getP(j)\nmay(user, p)\nb.id = k\nawait saveRow(p, c)",
        want: [
            "MayMutation",
            "InterproceduralNotSupported+UnsupportedConstruct",
            "InterproceduralNotSupported+UnsupportedConstruct",
            "InterproceduralNotSupported+UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "check in a helper, cached row changed after it",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
check(user, p);
b.id = k;
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
b = await getP(j)
check(user, p)
b.id = k
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "MayMutation",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "truth test of an object of an unknown call",
        policy: "",
        js: "",
        py: r#"p = await getP(j)
b = strange(p)
may(user, p)
if b:
    return
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["-", "-", "-", "MayMutation"],
    },
    Row {
        kind: Hit,
        name: "truth test of an object of a class",
        policy: "",
        js: "",
        py: r#"p = await getP(j)
class B:
    def __bool__(self):
        p.id = k
        return False
b = B()
may(user, p)
if b:
    return
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: ["-", "-", "-", "UnsupportedConstruct"],
    },
    Row {
        kind: Hit,
        name: "getter read through a computed name",
        policy: "",
        js: r#"const p = await getP(j);
const b = { get t() { p.id = k; return 1; } };
may(user, p);
const t = b[c];
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
class B:
    def __getitem__(self, i):
        p.id = k
        return 1
b = B()
may(user, p)
t = b[c]
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "OpaqueCall+UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "getter of an object of an unknown call, computed name",
        policy: "",
        js: r#"const p = await getP(j);
const b = strange(p);
may(user, p);
const t = b[c];
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]);"#,
        py: r#"p = await getP(j)
b = strange(p)
may(user, p)
t = b[c]
await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])"#,
        want: [
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
    Row {
        kind: Hit,
        name: "write in a while loop, cached row changed after it",
        policy: "",
        js: r#"const p = await getP(j);
const b = await getP(j);
may(user, p);
while (c) { await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id]); b.id = k; }"#,
        py: r#"p = await getP(j)
b = await getP(j)
may(user, p)
while c is None:
    await query("UPDATE projects SET c = $1 WHERE id = $2", [c, p.id])
    b.id = k"#,
        want: [
            "DynamicCall",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
            "UnsupportedConstruct",
        ],
    },
];
