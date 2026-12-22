//! Other code of a project may have the request object of a handler and change it while the
//! handler waits: a hook for a timeout, in any file. A field that the handler reads again
//! after a wait may then name a row that nobody checked. Each such program stands beside a
//! twin that saves the value first or does not wait, and the twin is proved. All sources
//! are inert synthetic text.

use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, SourceFile, project::route_for,
    },
    task::{ResolvedClass, TaskState},
};
use veryn_verify::cold::{self, classify_project_path};

const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const FINDING: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);

const FILES: [&str; 4] = ["src/a.ts", "src/a.tsx", "src/a.js", "src/a.py"];

/// `may` checks at the call, `waitMay` when its promise is awaited.
const POLICY: &str = r#"schema_version = 0
[[entrypoint]]
match = { file = "FILE", KIND = "pay" }
principal = "param:0.user"
principal_id = "param:0.user.id"
[[implies]]
from = "May(p, r)"
to = "Allowed(p, 'update', r)"
[[implies]]
from = "May(p, r)"
to = "Allowed(p, 'read', r)"
[[non_guard]]
callee = { import = "store", name = "pause" }
pure = true
[[sink]]
callee = { import = "store", name = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.t]
key = "id"
action_for = { UPDATE = "update" }
[sink.tables.doc]
key = "user_id"
owner = { column = "user_id", actions = ["read"] }
action_for = { SELECT = "read" }
[[sink]]
callee = { import = "store", name = "save" }
action = "update"
resource = "arg:0"
[[sink]]
callee = { import = "store", name = "saveId" }
action = "update"
resource = "arg:0.id"
"#;

/// A policy with a loader gives no owner proof here, so only the rows about loads have one.
const LOADER: &str = r#"[[loader]]
callee = { import = "store", name = "load" }
returns_row = { table = "t", key_arg = 0 }
"#;

fn policy(file: &str, loads: bool) -> String {
    let lang = match file.rsplit_once('.').unwrap().1 {
        "tsx" => Some("tsx"),
        "js" => Some("javascript"),
        "py" => Some("python"),
        _ => None,
    };
    let kind = if file.ends_with(".py") {
        "symbol"
    } else {
        "export"
    };
    let mut policy = POLICY.replace("FILE", file).replace("KIND", kind);
    if loads {
        policy.push_str(LOADER);
    }
    if let Some(lang) = lang {
        for (name, resource) in [("save", "arg:0"), ("saveId", "arg:0.id")] {
            policy.push_str(&format!(
                "[[sink]]\ncallee = {{ lang = \"{lang}\", module = \"store\", name = \"{name}\" }}\naction = \"update\"\nresource = \"{resource}\"\n"
            ));
        }
    }
    for (name, kind) in [("may", "throws"), ("waitMay", "async_throws")] {
        let plain = format!(r#"import = "acl", name = "{name}""#);
        let named = lang.map(|lang| format!(r#"lang = "{lang}", module = "acl", name = "{name}""#));
        for callee in [Some(plain), named].into_iter().flatten() {
            policy.push_str(&format!(
                "[[guard]]\ncallee = {{ {callee} }}\nkind = \"{kind}\"\nestablishes = {{ pred = \"May\", args = [\"arg:0\", \"arg:1\"] }}\n"
            ));
        }
    }
    policy
}

const JS: &str = "import { may, waitMay } from \"acl\";\nimport { query, save, saveId, load, pause } from \"store\";\nimport { app, mystery } from \"./app\";\n";
const PY: &str = "from acl import may, waitMay\nfrom store import query, save, saveId, load, pause\nfrom app import app, mystery\n";

/// Text for one language. A step `let x = v` becomes a constant in JavaScript.
fn source(file: &str, before: &str, steps: &[&str]) -> String {
    if file.ends_with(".py") {
        let body: String = steps
            .iter()
            .map(|step| format!("    {}\n", step.strip_prefix("let ").unwrap_or(step)))
            .collect();
        format!("{PY}{before}\nasync def pay(request, reply):\n{body}")
    } else {
        let body: String = steps
            .iter()
            .map(|step| format!("  {};\n", step.replacen("let ", "const ", 1)))
            .collect();
        format!("{JS}{before}\nexport async function pay(request, reply) {{\n{body}}}\n")
    }
}

fn states(files: &[(&str, String)]) -> Vec<TaskState> {
    states_with(files, "param:0.user")
}

fn states_with(files: &[(&str, String)], principal: &str) -> Vec<TaskState> {
    let entries = files.iter().map(|(file, text)| {
        let path = RepoPath::new(file).unwrap();
        let route = route_for(&path, classify_project_path(&path));
        (
            CapturedPath::from_bytes(file.as_bytes()),
            ProjectEntry::Captured(SourceFile::new(
                route.grammar().unwrap().clone(),
                text.as_bytes(),
            )),
        )
    });
    let snapshot = ProjectSnapshot::new(
        Some(PolicySource::new(
            RepoPath::new("veryn.policy.toml").unwrap(),
            policy(
                files[0].0,
                files.iter().any(|(_, text)| text.contains("await load(")),
            )
            .replace(
                "principal = \"param:0.user\"",
                &format!("principal = \"{principal}\""),
            )
            .replace(
                "principal_id = \"param:0.user.id\"",
                &format!("principal_id = \"{principal}.id\""),
            ),
        )),
        entries.collect(),
        Default::default(),
    )
    .unwrap();
    let report = cold::analyze_project(&snapshot).unwrap();
    report
        .shared()
        .values()
        .inspect(|shared| assert_eq!(shared.failure, None, "{files:?}"))
        .filter_map(|shared| shared.report.as_ref())
        .chain(report.analysis())
        .flat_map(|report| &report.obligations)
        .map(|obligation| obligation.task.state.clone())
        .collect()
}

#[track_caller]
fn state(file: &str, before: &str, steps: &[&str]) -> TaskState {
    let text = source(file, before, steps);
    let mut found = states(&[(file, text.clone())]);
    assert_eq!(found.len(), 1, "{text}\n{found:?}");
    found.remove(0)
}

/// The same with the user as a parameter of its own.
#[track_caller]
fn plain_user(file: &str, steps: &[&str]) -> TaskState {
    let text = source(file, "", steps).replace("pay(request, reply)", "pay(user, request)");
    let mut found = states_with(&[(file, text.clone())], "param:0");
    assert_eq!(found.len(), 1, "{text}\n{found:?}");
    found.remove(0)
}

/// The checked object came from the caller, so it is not known to be the stored row.
fn unbound() -> TaskState {
    TaskState::Unknown(vec![UnknownCause::UnboundResource])
}

fn may_mutation() -> TaskState {
    TaskState::Unknown(vec![UnknownCause::MayMutation])
}

/// In every language the steps lose their proof only to a possible change, and the twin
/// keeps its proof.
#[track_caller]
fn changed(steps: &[&str], twin: &[&str]) {
    for file in FILES {
        assert_eq!(state(file, "", twin), PROOF, "{file} twin {twin:?}");
        assert_eq!(state(file, "", steps), may_mutation(), "{file} {steps:?}");
    }
}

const USER: &str = "let user = request.user";
const ID: &str = "let id = request.params.id";
const WAIT: &str = "await pause(1)";
const WRITE: &str = r#"await query("UPDATE t SET x = 1 WHERE id = $1", [request.params.id])"#;
const WRITE_ID: &str = r#"await query("UPDATE t SET x = 1 WHERE id = $1", [id])"#;
const OWN: &str = r#"await query("SELECT x FROM doc WHERE user_id = $1", [request.user.id])"#;

#[test]
fn key_is_read_again_after_a_wait() {
    let check = "may(request.user, request.params.id)";
    changed(&[check, WAIT, WRITE], &[check, WRITE]);
    changed(
        &[check, WAIT, WRITE],
        &[USER, ID, "may(user, id)", WRITE_ID, WAIT],
    );
}

/// The key passes through an object that the handler makes. No proof follows it there, and
/// the walk of the rule does not either, so a proof here would be wrong.
#[test]
fn key_in_an_own_object_is_read_again_after_a_wait() {
    let make = "let a = { id: request.params.id }";
    let again = "let b = { id: request.params.id }";
    let write = |key: &str| WRITE.replace("request.params.id", key);
    let (check, from_b) = ("may(request.user, a.id)", write("b.id"));
    for file in ["src/a.ts", "src/a.tsx", "src/a.js"] {
        for steps in [
            &[make, check, WAIT, WRITE][..],
            &[make, check, WAIT, again, &from_b],
            &["may(request.user, request.params.id)", WAIT, again, &from_b],
        ] {
            assert_ne!(state(file, "", steps), PROOF, "{file} {steps:?}");
        }
    }
}

#[test]
fn an_awaited_check_is_a_wait() {
    changed(
        &["await waitMay(request.user, request.params.id)", WRITE],
        &[USER, ID, "may(user, id)", WRITE_ID],
    );
    // Only the second read of the key differs from the twin.
    for file in FILES {
        let steps = ["await waitMay(user, request.params.id)", WRITE];
        assert_eq!(plain_user(file, &steps), may_mutation(), "{file}");
        let steps = [ID, "await waitMay(user, id)", WRITE_ID];
        assert_eq!(plain_user(file, &steps), PROOF, "{file}");
    }
}

/// The policy says that `may` throws at the call, but the handler awaits what it returns. Its
/// check may then come after the wait, so it may read another id from the user it was given.
#[test]
fn an_awaited_call_of_a_plain_check_is_a_wait() {
    let twin = [USER, ID, "may(user, id)", WRITE_ID];
    changed(&[ID, "await may(request.user, id)", WRITE_ID], &twin);
    changed(&[USER, ID, "await may(user, id)", WRITE_ID], &twin);
    changed(
        &[ID, "let c = may(request.user, id)", "await c", WRITE_ID],
        &twin,
    );
}

/// The helper checks what it was given, but it waits too, so a hook may have changed the user
/// before the check or the row after it. Only TypeScript follows these helpers.
#[test]
fn a_helper_that_waits_around_its_check() {
    const FILE: &str = "src/a.ts";
    let write = |key: &str| WRITE_ID.replace("[id]", &format!("[{key}]"));
    let (by_id, by_row) = (write("id"), write("p.id"));
    let id = "await save(request.user, request.params.id)";
    let row = "await save(request.user, request.params)";
    for (head, body, call) in [
        ("(u, id)", &["await waitMay(u, id)", &by_id][..], id),
        ("(u, id)", &[WAIT, "may(u, id)", &by_id], id),
        ("(u, id)", &["may(u, id)", WAIT, &by_id], id),
        ("(u, p)", &["may(u, p.id)", WAIT, &by_row], row),
        ("(u, p)", &[WAIT, "may(u, p.id)", &by_row], row),
    ] {
        // `save` is a sink of the policy, so the helper has another name.
        let helper = format!("async function store{head} {{ {}; }}", body.join("; "));
        let call = call.replace("save(", "store(");
        // The write inside of the helper is also reported by itself.
        let found = states(&[(FILE, source(FILE, &helper, &[&call]))]);
        assert!(!found.contains(&PROOF), "{helper} {found:?}");
        assert!(found.contains(&may_mutation()), "{helper} {found:?}");
    }
    let twin = [USER, ID, "may(user, id)", WRITE_ID];
    assert_eq!(state(FILE, "", &twin), PROOF);
}

/// The name still stands for the object that other code has, so a check that waits may read
/// another id from it.
#[test]
fn an_awaited_check_is_given_the_saved_user() {
    changed(
        &[USER, ID, "await waitMay(user, id)", WRITE_ID],
        &[USER, ID, "may(user, id)", WRITE_ID],
    );
}

/// A user that is a parameter of its own is taken not to change while a check runs. The
/// row is not: its id was read before the check waits.
#[test]
fn parameters_that_are_the_user_and_the_row() {
    let write = r#"query("UPDATE t SET x = 1 WHERE id = $1", [id])"#;
    for file in FILES {
        let program = |params: &str, steps: &[&str]| {
            let text = source(file, "", steps).replace("pay(request, reply)", params);
            let mut found = states_with(&[(file, text.clone())], "param:0");
            assert_eq!(found.len(), 1, "{text}");
            found.remove(0)
        };
        let steps = ["await waitMay(user, id)", write];
        assert_eq!(program("pay(user, id)", &steps), PROOF, "{file}");
        let read = "let id = doc.id";
        let steps = [read, "await waitMay(user, doc)", write];
        assert_eq!(program("pay(user, doc)", &steps), may_mutation(), "{file}");
        let steps = [read, "await waitMay(user, id)", write];
        assert_eq!(program("pay(user, doc)", &steps), PROOF, "{file}");
        let steps = [read, "may(user, doc)", write];
        assert_eq!(program("pay(user, doc)", &steps), unbound(), "{file}");
    }
}

/// The answer to a right program that waits for `pause` before its check. Only on TypeScript
/// can the policy say that `pause` changes nothing. An unknown call there costs the proof.
fn after_a_pause(file: &str) -> TaskState {
    if file == "src/a.ts" {
        PROOF
    } else {
        may_mutation()
    }
}

#[test]
fn key_is_read_before_the_wait_and_checked_after_it() {
    for file in FILES {
        let steps = [ID, WAIT, "may(user, request.params.id)", WRITE_ID];
        assert_eq!(plain_user(file, &steps), may_mutation(), "{file}");
        let steps = [ID, WAIT, "may(user, id)", WRITE_ID];
        assert_eq!(plain_user(file, &steps), after_a_pause(file), "{file}");
    }
}

#[test]
fn one_read_after_a_wait_is_one_value() {
    for file in FILES {
        let steps = [WAIT, ID, "may(user, id)", WRITE_ID];
        assert_eq!(plain_user(file, &steps), after_a_pause(file), "{file}");
        let steps = [WAIT, "may(user, request.params.id)", WRITE];
        assert_eq!(plain_user(file, &steps), after_a_pause(file), "{file}");
    }
}

/// The saved name still stands for the object of the request. A hook may have changed it
/// during any wait before the check. A user that is a parameter is taken to stay the same.
#[test]
fn a_check_after_a_wait_is_given_the_saved_user() {
    changed(
        &[USER, ID, WAIT, "may(user, id)", WRITE_ID],
        &[USER, ID, "may(user, id)", WRITE_ID, WAIT],
    );
    for file in FILES {
        let steps = [ID, WAIT, "may(user, id)", WRITE_ID];
        assert_eq!(plain_user(file, &steps), after_a_pause(file), "{file}");
    }
}

#[test]
fn a_saved_object_still_changes() {
    let write = r#"await query("UPDATE t SET x = 1 WHERE id = $1", [p.id])"#;
    let object = "let p = request.params";
    changed(
        &[object, "may(request.user, p.id)", WAIT, write],
        &[object, "may(request.user, p.id)", write],
    );
}

#[test]
fn principal_is_read_after_a_wait() {
    changed(
        &[ID, WAIT, "may(request.user, id)", WRITE_ID],
        &[ID, USER, "may(user, id)", WRITE_ID, WAIT],
    );
}

#[test]
fn check_is_given_the_object_with_the_key() {
    let write = r#"await query("UPDATE t SET x = 1 WHERE id = $1", [request.doc.id])"#;
    let doc = "let doc = request.doc";
    let saved = "let id = request.doc.id";
    changed(
        &["may(request.user, request.doc)", WAIT, write],
        &["may(request.user, request.doc.id)", write],
    );
    changed(
        &[USER, doc, "may(user, doc)", WAIT, write],
        &[USER, doc, "may(user, doc.id)", write],
    );
    // The check reads the id while it waits, so one that was read before is another one.
    changed(
        &[USER, saved, "await waitMay(user, request.doc)", WRITE_ID],
        &[USER, saved, "may(user, id)", WRITE_ID],
    );
    // Without a wait the object of the caller still is no stored row.
    for file in FILES {
        let steps = ["may(request.user, request.doc)", write];
        assert_eq!(state(file, "", &steps), unbound(), "{file}");
    }
}

#[test]
fn sink_is_given_the_object() {
    let (check, id) = (
        "may(request.user, request.doc)",
        "may(request.user, request.doc.id)",
    );
    let late = "await waitMay(request.user, request.doc)";
    // The policy says that this sink writes by the id.
    let sink = "await saveId(request.doc)";
    changed(&[check, WAIT, sink], &[id, sink]);
    changed(&[late, sink], &[id, sink]);
    changed(
        &["await waitMay(request.user, request.doc.id)", sink],
        &[id, sink],
    );
    // It does not say whether this one gets a row or its id. An object of the caller is no
    // stored row, and an id cannot be told from an object. So only a loaded row is proved.
    let sink = "await save(request.doc)";
    let whole = "may(request.user, request)";
    for file in FILES {
        for (steps, want) in [
            (&[check, WAIT, sink][..], may_mutation()),
            (&[late, sink], may_mutation()),
            (&[check, sink], unbound()),
            (&[whole, WAIT, "await save(request)"], may_mutation()),
            (&[whole, "await save(request)"], unbound()),
            (
                &[USER, ID, "may(user, id)", WAIT, "await save(id)"],
                may_mutation(),
            ),
            (&[USER, ID, "may(user, id)", "await save(id)"], unbound()),
        ] {
            assert_eq!(state(file, "", steps), want, "{file} {steps:?}");
        }
        let steps = [
            ID,
            "let row = await load(id)",
            "may(user, row)",
            "await save(row)",
        ];
        assert_eq!(plain_user(file, &steps), PROOF, "{file}");
    }
}

/// Loaders are followed on TypeScript only.
#[test]
fn a_loaded_row_is_not_shared() {
    let write = r#"await query("UPDATE t SET x = 1 WHERE id = $1", [row.id])"#;
    let load = "let row = await load(request.params.id)";
    {
        let file = "src/a.ts";
        for last in [write, "await save(row)"] {
            let steps = [load, "await waitMay(user, row)", last];
            assert_eq!(plain_user(file, &steps), PROOF, "{file} {steps:?}");
            // Any other call between the check and the write costs the proof.
            let steps = [load, "may(user, row)", WAIT, last];
            assert_eq!(plain_user(file, &steps), may_mutation(), "{file} {steps:?}");
        }
        // The row was loaded with the key as it was before the wait.
        let steps = [load, "may(user, row)", WRITE];
        assert_ne!(plain_user(file, &steps), PROOF, "{file}");
        let steps = [ID, "let row = await load(id)", "may(user, row)", WRITE_ID];
        assert_eq!(plain_user(file, &steps), PROOF, "{file}");
    }
}

/// Value numbering itself follows a row that the handler puts into the request. A statement
/// that names the row by its id then has no proof any more, because the row may have been
/// changed through the request. Storing it after the write costs nothing.
#[test]
fn a_loaded_row_that_is_stored_in_the_request() {
    let load = "let row = await load(id)";
    let check = "may(user, row)";
    let write = r#"await query("UPDATE t SET x = 1 WHERE id = $1", [row.id])"#;
    for store in [
        "request.doc = row",
        "let box = { row }",
        "request.list = [row]",
    ] {
        for last in ["await save(row)", "await saveId(row)", write, WRITE_ID] {
            let steps = [ID, load, store, check, WAIT, last];
            assert_ne!(plain_user("src/a.ts", &steps), PROOF, "{steps:?}");
        }
        let steps = [ID, load, store, WAIT, check, WRITE_ID];
        assert_ne!(plain_user("src/a.ts", &steps), PROOF, "{steps:?}");
        let steps = [ID, load, store, WAIT, check, write];
        assert_eq!(plain_user("src/a.ts", &steps), unbound(), "{steps:?}");
        for last in ["await save(row)", write] {
            let steps = [ID, load, check, last, store];
            assert_eq!(plain_user("src/a.ts", &steps), PROOF, "{steps:?}");
        }
    }
}

/// The two ways to keep the result that docs/limits.md names.
#[test]
fn the_documented_forms_stay_proved() {
    for file in FILES {
        let steps = [ID, "may(request.user, id)", WRITE_ID];
        assert_eq!(state(file, "", &steps), PROOF, "{file}");
    }
    // Loaders are followed on TypeScript only.
    let write = r#"await query("UPDATE t SET x = 1 WHERE id = $1", [row.id])"#;
    let steps = [
        "let row = await load(request.params.id)",
        "may(user, row)",
        write,
    ];
    assert_eq!(plain_user("src/a.ts", &steps), PROOF);
    let steps = [USER, steps[0], steps[1], steps[2]];
    assert_eq!(state("src/a.ts", "", &steps), may_mutation());
}

#[test]
fn owner_read_after_a_wait() {
    changed(&[WAIT, OWN], &[OWN]);
    let saved = r#"await query("SELECT x FROM doc WHERE user_id = $1", [me])"#;
    changed(
        &[USER, WAIT, "let me = user.id", saved],
        &["let me = request.user.id", saved, WAIT],
    );
}

#[test]
fn reads_in_two_rounds_of_a_loop() {
    let handler = |body: &str| {
        format!(
            "{JS}export async function pay(user, request) {{\nconst saved = request.params.id;\nlet more = true;\nwhile (more) {{\n{body}\nmore = false;\n}}\n}}\n"
        )
    };
    let file = "src/a.ts";
    let late = handler(&format!("may(user, request.params.id);\n{WRITE};\n{WAIT};"));
    let early = late
        .replace("request.params.id)", "saved)")
        .replace("[request.params.id]", "[saved]");
    for (text, twin) in [(late, false), (early, true)] {
        let found = states_with(&[(file, text.clone())], "param:0");
        assert_eq!(found.len(), 1, "{text}");
        if twin {
            assert_eq!(found[0], PROOF, "{text}");
        } else {
            assert_eq!(found[0], may_mutation(), "{text}");
        }
    }
}

#[test]
fn a_wait_on_one_branch() {
    let file = "src/a.ts";
    let handler = |branch: &str| {
        format!(
            "{JS}export async function pay(request, reply) {{\nconst id = request.params.id;\nif (reply.slow) {{ {branch} }}\nmay(request.user, id);\n{WRITE_ID};\n}}\n"
        )
    };
    let waits = handler("await pause(1);");
    let twin = handler("pause(1);");
    assert_eq!(states(&[(file, waits)]), [may_mutation()]);
    assert_eq!(states(&[(file, twin)]), [PROOF]);
}

/// The check, or the write, stands in a helper of the file. TypeScript and Python have
/// summaries of helpers. What a helper does around its check is not visible, so none of
/// these is proved, with a wait or without. The twin does both in the handler.
#[test]
fn helpers_read_the_request_themselves() {
    let check = "check(request.user, request.params)";
    let may = "may(request.user, request.params)";
    let put = "await put(request.params)";
    let update = r#"await query("UPDATE t SET x = 1 WHERE id = $1", [p.id])"#;
    for file in ["src/a.ts", "src/a.py"] {
        let helper = |head: &str, body: &[&str]| {
            if file.ends_with(".py") {
                let head = head.replace("function", "def");
                format!("{head}:\n    {}\n", body.join("\n    "))
            } else {
                format!("{head} {{ {}; }}", body.join("; "))
            }
        };
        let checks = helper("function check(u, p)", &["may(u, p)"]);
        let writes = helper("async function put(p)", &[update]);
        let rows: [(&str, &[&str]); 5] = [
            (&writes, &[may, put]),
            (&writes, &[may, WAIT, put]),
            (&checks, &[check, WRITE]),
            (&checks, &[check, WAIT, WRITE]),
            (&checks, &[WAIT, check, WRITE]),
        ];
        for (helper, steps) in rows {
            // Python also reports the write inside of the helper by itself.
            let found = states(&[(file, source(file, helper, steps))]);
            assert!(!found.contains(&PROOF), "{file} {steps:?} {found:?}");
            assert!(
                found.contains(&may_mutation()),
                "{file} {steps:?} {found:?}"
            );
        }
        let twin = ["may(request.user, request.params.id)", WRITE];
        assert_eq!(state(file, "", &twin), PROOF, "{file}");
        // The helper waits by itself before it reads the id.
        let late = helper("async function put(p)", &[WAIT, update]);
        let found = states(&[(file, source(file, &late, &[may, put]))]);
        assert!(
            !found.is_empty() && !found.contains(&PROOF),
            "{file} {found:?}"
        );
    }
}

/// The answer does not depend on the hook, on the file it stands in or on what it calls.
#[test]
fn where_the_hook_stands() {
    let bodies = [
        "request.params.id = \"2\"",
        "request.params = mystery(1)",
        "mystery(request)",
        "mystery(request.params)",
        "mystery(1)",
    ];
    for file in FILES {
        let (extension, python) = (file.rsplit_once('.').unwrap().1, file.ends_with(".py"));
        for body in bodies {
            let hook = if python {
                format!("def change(request):\n    {body}\n\napp.add_hook(\"onTimeout\", change)\n")
            } else {
                format!(
                    "async function change(request) {{ {body}; }}\napp.addHook(\"onTimeout\", change);\n"
                )
            };
            let steps = ["await waitMay(request.user, request.params.id)", WRITE];
            let same = states(&[(file, source(file, &hook, &steps))]);
            assert!(!same.contains(&PROOF), "{file} {body}: {same:?}");
            let other = format!("src/hooks.{extension}");
            let imports = if python { PY } else { JS };
            let both = states(&[
                (file, source(file, "", &steps)),
                (&other, format!("{imports}{hook}")),
            ]);
            assert_eq!(both, [may_mutation()], "{file} {body}");
        }
    }
}

/// Only a proof is taken away.
#[test]
fn a_missing_check_stays_a_finding() {
    for file in FILES {
        assert_eq!(state(file, "", &[WAIT, WRITE]), FINDING, "{file}");
        let other = "may(request.user, request.body.id)";
        assert_eq!(state(file, "", &[other, WAIT, WRITE]), FINDING, "{file}");
    }
}
