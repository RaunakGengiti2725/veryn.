//! If the call of a guard has an argument that the policy does not bind, only a string
//! constant there says which action the guard was asked for. Anything else is Unknown,
//! also where the action would be the right one, and also if the policy derives one action
//! only. Every row runs with one and with two derived actions. In the languages that
//! follow the program the action is the only cause of the Unknown, or the row would show
//! nothing. All sources are inert synthetic text analyzed in memory.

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

/// Extension and language id. TypeScript uses the imported names.
const LANGUAGES: [(&str, &str); 4] = [
    ("ts", ""),
    ("tsx", "tsx"),
    ("js", "javascript"),
    ("py", "python"),
];

const ALL: &str = "ts tsx js py";

/// The guard binds the user and the document. `actions` are the permissions it gives.
fn policy(ext: &str, lang: &str, kind: &str, doc: &str, actions: &[&str]) -> String {
    let key = if ext == "py" { "symbol" } else { "export" };
    let mut text = format!(
        "schema_version = 0\n[[entrypoint]]\nmatch = {{ file = \"src/a.{ext}\", {key} = \"run\" }}\nprincipal = \"param:0\"\n"
    );
    let callees = |module: &str, name: &str| {
        let mut all = vec![format!("import = \"{module}\", name = \"{name}\"")];
        if !lang.is_empty() {
            all.push(format!(
                "lang = \"{lang}\", module = \"{module}\", name = \"{name}\""
            ));
        }
        all
    };
    let doc = if doc == "ret" {
        doc.to_owned()
    } else {
        format!("arg:{doc}")
    };
    for callee in callees("policies", "authorize") {
        text += &format!(
            "[[guard]]\ncallee = {{ {callee} }}\nkind = \"{kind}\"\nestablishes = {{ pred = \"Can\", args = [\"arg:0\", \"{doc}\"] }}\n"
        );
    }
    for action in actions {
        text += &format!("[[implies]]\nfrom = \"Can(p, r)\"\nto = \"Allowed(p, '{action}', r)\"\n");
    }
    text + "[[sink]]\ncallee = { import = \"models\", name = \"db\", method = \"execute\" }\nsql_arg = 0\nparams_arg = 1\ndialect = \"postgres\"\n[sink.tables.documents]\nkey = \"id\"\naction_for = { UPDATE = \"share\" }\n"
}

/// `head` stands before the handler, `body` is its text, one statement per line. `doc` is
/// the id of a document. `share(x)` stands for the write of the document with the id `x`: a
/// statement by the checked id is the form that is a proof in every language, so that the
/// action decides.
fn source(ext: &str, head: &str, body: &str) -> String {
    let write = |text: &str| {
        ["doc", "d"].iter().fold(text.to_owned(), |text, id| {
            text.replace(
                &format!("share({id})"),
                &format!(
                    "db.execute(\"UPDATE documents SET shared = true WHERE id = $1\", [{id}])"
                ),
            )
        })
    };
    let (head, body) = (write(head), write(body));
    if ext == "py" {
        let body = body.replace('\n', "\n    ");
        format!(
            "from policies import authorize\nfrom models import db\n{head}\n\nasync def run(user, doc, flag, act):\n    {body}\n"
        )
    } else {
        format!(
            "import {{ authorize }} from \"policies\";\nimport {{ db }} from \"models\";\n{head}\nexport async function run(user, doc, flag, act) {{\n{body}\n}}\n"
        )
    }
}

fn states(ext: &str, policy: &str, source: &str) -> Vec<TaskState> {
    let path = RepoPath::new(&format!("src/a.{ext}")).unwrap();
    let route = route_for(&path, classify_project_path(&path));
    let snapshot = ProjectSnapshot::new(
        Some(PolicySource::new(
            RepoPath::new("veryn.policy.toml").unwrap(),
            policy,
        )),
        [(
            CapturedPath::from_bytes(path.as_str().as_bytes()),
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
    let report = match report.shared().get(&path) {
        Some(file) => file.report.as_ref(),
        None => report.analysis(),
    };
    report.map_or_else(Vec::new, |report| {
        let found = report.obligations.iter();
        found.map(|found| found.task.state.clone()).collect()
    })
}

struct Row {
    name: &'static str,
    kind: &'static str,
    /// The argument of the guard that is the document, or holds it in a field, or `ret`.
    doc: &'static str,
    /// Head and body in TypeScript, TSX and JavaScript, then in Python. `X` is the action.
    js: (&'static str, &'static str),
    py: (&'static str, &'static str),
    /// The languages in which nothing but the action stands against a proof.
    followed: &'static str,
}

/// The action is the argument between the user and the document.
const fn middle(
    name: &'static str,
    js: &'static str,
    py: &'static str,
    followed: &'static str,
) -> Row {
    Row {
        name,
        kind: "throws",
        doc: "2",
        js: ("", js),
        py: ("", py),
        followed,
    }
}

/// Runs every row with one and with two derived actions, in every language and with the
/// right and the wrong action, and lists all that fail.
#[track_caller]
fn check(rows: &[Row], expected: impl Fn(&str, &[TaskState]) -> bool) {
    let mut failed = Vec::new();
    for row in rows {
        for (ext, lang) in LANGUAGES {
            let (head, body) = if ext == "py" { row.py } else { row.js };
            let run = |action: &str, actions: &[&str]| {
                let policy = policy(ext, lang, row.kind, row.doc, actions);
                let text = |part: &str| part.replace('X', action);
                states(ext, &policy, &source(ext, &text(head), &text(body)))
            };
            let followed = row.followed.split(' ').any(|one| one == ext);
            for actions in [&["share"][..], &["share", "update"]] {
                for action in ["share", "update"] {
                    let found = run(action, actions);
                    let right = if followed {
                        expected(action, &found)
                    } else {
                        !found.is_empty() && !found.contains(&PROOF)
                    };
                    if !right {
                        failed.push(format!(
                            "{} {ext}, the policy derives {actions:?}, the call asks for {action}: {found:?}",
                            row.name
                        ));
                    }
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Unknown because of the action, and for no other reason.
fn mismatch(_: &str, states: &[TaskState]) -> bool {
    states == [TaskState::Unknown(vec![UnknownCause::GuardActionMismatch])]
}

/// The same at the call of a helper, whose summary is Unknown then.
fn mismatch_in_a_helper(_: &str, states: &[TaskState]) -> bool {
    let causes = vec![UnknownCause::GuardActionMismatch, UnknownCause::OpaqueCall];
    states == [TaskState::Unknown(causes)]
}

fn proof_if_right(action: &str, states: &[TaskState]) -> bool {
    match action {
        "share" => states == [PROOF],
        _ => mismatch(action, states),
    }
}

#[test]
fn a_string_constant_names_the_action() {
    check(
        &[
            middle(
                "literal",
                "authorize(user, \"X\", doc); share(doc);",
                "authorize(user, \"X\", doc)\nshare(doc)",
                ALL,
            ),
            middle(
                "local constant",
                "const a = \"X\"; authorize(user, a, doc); share(doc);",
                "a = \"X\"\nauthorize(user, a, doc)\nshare(doc)",
                ALL,
            ),
            middle(
                "saved id",
                "const d = doc; authorize(user, \"X\", d); share(d);",
                "d = doc\nauthorize(user, \"X\", d)\nshare(d)",
                ALL,
            ),
            Row {
                kind: "async_throws",
                ..middle(
                    "saved id, awaited",
                    "const d = doc; await authorize(user, \"X\", d); share(d);",
                    "d = doc\nawait authorize(user, \"X\", d)\nshare(d)",
                    ALL,
                )
            },
            Row {
                doc: "1",
                ..middle(
                    "literal after the document",
                    "authorize(user, doc, \"X\"); share(doc);",
                    "authorize(user, doc, \"X\")\nshare(doc)",
                    ALL,
                )
            },
            Row {
                kind: "async_throws",
                ..middle(
                    "awaited",
                    "await authorize(user, \"X\", doc); share(doc);",
                    "await authorize(user, \"X\", doc)\nshare(doc)",
                    ALL,
                )
            },
            Row {
                kind: "returns_bool",
                ..middle(
                    "answer",
                    "if (!authorize(user, \"X\", doc)) { return; } share(doc);",
                    "if not authorize(user, \"X\", doc):\n    return\nshare(doc)",
                    ALL,
                )
            },
        ],
        proof_if_right,
    );
}

/// The policy says that this call gives all its permissions, and no argument says less.
#[test]
fn a_call_without_an_action_argument_is_unchanged() {
    check(
        &[Row {
            doc: "1",
            ..middle(
                "direct",
                "authorize(user, doc); share(doc);",
                "authorize(user, doc)\nshare(doc)",
                ALL,
            )
        }],
        |_, states| states == [PROOF],
    );
}

/// A price: the same check in a helper is no proof, because the call of the helper may change
/// what was checked. The action is not the cause.
#[test]
fn a_check_in_a_helper_is_unknown_for_another_reason() {
    check(
        &[Row {
            doc: "1",
            js: (
                "function can(u, d) { authorize(u, d); }",
                "can(user, doc); share(doc);",
            ),
            py: (
                "def can(u, d):\n    authorize(u, d)",
                "can(user, doc)\nshare(doc)",
            ),
            ..middle("in a helper", "", "", "ts py")
        }],
        |_, states| states == [TaskState::Unknown(vec![UnknownCause::MayMutation])],
    );
}

#[test]
fn a_value_that_is_no_string_constant_names_no_action() {
    check(
        &[
            middle(
                "parameter",
                "authorize(user, act, doc); share(doc);",
                "authorize(user, act, doc)\nshare(doc)",
                ALL,
            ),
            middle(
                "property",
                "authorize(user, act.X, doc); share(doc);",
                "authorize(user, act.X, doc)\nshare(doc)",
                ALL,
            ),
            Row {
                js: (
                    "import { pick } from \"x\";",
                    "authorize(user, pick(), doc); share(doc);",
                ),
                py: (
                    "from x import pick",
                    "authorize(user, pick(), doc)\nshare(doc)",
                ),
                ..middle("result of a call", "", "", ALL)
            },
            middle(
                "choice",
                "authorize(user, flag ? \"X\" : \"read\", doc); share(doc);",
                "authorize(user, \"X\" if flag else \"read\", doc)\nshare(doc)",
                "ts tsx py",
            ),
            middle(
                "default",
                "authorize(user, act || \"X\", doc); share(doc);",
                "authorize(user, act or \"X\", doc)\nshare(doc)",
                "ts tsx py",
            ),
            middle(
                "set on a branch",
                "let a = \"read\"; if (flag) { a = \"X\"; } authorize(user, a, doc); share(doc);",
                "a = \"read\"\nif flag:\n    a = \"X\"\nauthorize(user, a, doc)\nshare(doc)",
                "ts tsx js",
            ),
            middle(
                "array",
                "authorize(user, [\"X\"], doc); share(doc);",
                "authorize(user, [\"X\"], doc)\nshare(doc)",
                ALL,
            ),
            middle(
                "number",
                "authorize(user, 2, doc); share(doc);",
                "authorize(user, 2, doc)\nshare(doc)",
                ALL,
            ),
            middle(
                "boolean",
                "authorize(user, true, doc); share(doc);",
                "authorize(user, True, doc)\nshare(doc)",
                ALL,
            ),
            middle(
                "null",
                "authorize(user, null, doc); share(doc);",
                "authorize(user, None, doc)\nshare(doc)",
                ALL,
            ),
            Row {
                doc: "1",
                ..middle(
                    "parameter after the document",
                    "authorize(user, doc, act); share(doc);",
                    "authorize(user, doc, act)\nshare(doc)",
                    ALL,
                )
            },
            // Every unbound argument has to be a string constant, not only one.
            middle(
                "literal and a parameter",
                "authorize(user, \"X\", doc, act); share(doc);",
                "authorize(user, \"X\", doc, act)\nshare(doc)",
                ALL,
            ),
            Row {
                kind: "async_throws",
                ..middle(
                    "awaited later",
                    "const q = authorize(user, act, doc); await q; share(doc);",
                    "q = authorize(user, act, doc)\nawait q\nshare(doc)",
                    ALL,
                )
            },
            Row {
                kind: "returns_bool",
                ..middle(
                    "answer",
                    "if (!authorize(user, act, doc)) { return; } share(doc);",
                    "if not authorize(user, act, doc):\n    return\nshare(doc)",
                    ALL,
                )
            },
        ],
        mismatch,
    );
}

/// These forms are followed in TypeScript only. Outside it they are Unknown anyway.
#[test]
fn an_imported_constant_or_an_object_names_no_action() {
    check(
        &[
            Row {
                js: (
                    "import { Actions } from \"actions\";",
                    "authorize(user, Actions.X, doc); share(doc);",
                ),
                py: (
                    "from actions import Actions",
                    "authorize(user, Actions.X, doc)\nshare(doc)",
                ),
                ..middle("imported constant", "", "", "ts")
            },
            Row {
                js: ("const A = \"X\";", "authorize(user, A, doc); share(doc);"),
                py: ("A = \"X\"", "authorize(user, A, doc)\nshare(doc)"),
                ..middle("constant of the module", "", "", "ts")
            },
            middle(
                "object",
                "authorize(user, { action: \"X\" }, doc); share(doc);",
                "authorize(user, {\"action\": \"X\"}, doc)\nshare(doc)",
                "ts",
            ),
            middle(
                "nested object",
                "authorize(user, { o: { action: \"X\" } }, doc); share(doc);",
                "authorize(user, {\"o\": {\"action\": \"X\"}}, doc)\nshare(doc)",
                "ts",
            ),
        ],
        mismatch,
    );
}

/// Here the object itself is a construct that is not supported. That is named as well, but
/// alone it did not stop a proof.
#[test]
fn an_object_that_is_not_read_names_no_action() {
    check(
        &[
            middle(
                "computed key",
                "authorize(user, { [act]: \"X\" }, doc); share(doc);",
                "authorize(user, {act: \"X\"}, doc)\nshare(doc)",
                "ts",
            ),
            middle(
                "object with a spread",
                "authorize(user, { ...act }, doc); share(doc);",
                "authorize(user, {**act}, doc)\nshare(doc)",
                "ts",
            ),
        ],
        |_, states| {
            let causes = vec![
                UnknownCause::GuardActionMismatch,
                UnknownCause::UnsupportedConstruct,
            ];
            states == [TaskState::Unknown(causes)]
        },
    );
}

/// A helper is read once for all its callers, so its parameter says nothing.
#[test]
fn a_helper_that_passes_the_action_on_names_none() {
    check(
        &[
            Row {
                js: (
                    "function can(u, a, d) { authorize(u, a, d); }",
                    "can(user, \"X\", doc); share(doc);",
                ),
                py: (
                    "def can(u, a, d):\n    authorize(u, a, d)",
                    "can(user, \"X\", doc)\nshare(doc)",
                ),
                ..middle("one helper", "", "", "ts py")
            },
            Row {
                js: (
                    "function can(u, a, d) { authorize(u, a, d); }\nfunction may(u, a, d) { can(u, a, d); }",
                    "may(user, \"X\", doc); share(doc);",
                ),
                py: (
                    "def can(u, a, d):\n    authorize(u, a, d)\n\ndef may(u, a, d):\n    can(u, a, d)",
                    "may(user, \"X\", doc)\nshare(doc)",
                ),
                ..middle("two helpers", "", "", "ts py")
            },
        ],
        mismatch_in_a_helper,
    );
}

/// The write stands in the helper too. In Python it also has an obligation without a user,
/// so the row names TypeScript only.
#[test]
fn a_helper_with_check_and_write_is_no_proof() {
    check(
        &[Row {
            js: (
                "function both(u, a, d) { authorize(u, a, d); share(d); }",
                "both(user, \"X\", doc);",
            ),
            py: (
                "def both(u, a, d):\n    authorize(u, a, d)\n    share(d)",
                "both(user, \"X\", doc)",
            ),
            ..middle("both", "", "", "ts")
        }],
        |_, states| matches!(states, [TaskState::Unknown(_)]),
    );
}

/// The policy binds a field of the argument, and another field may name the action. An
/// object is not read, so also the right action, or none at all, is Unknown.
#[test]
fn an_argument_with_a_bound_field_names_no_action() {
    let row = |name, js, py, followed| Row {
        doc: "1.doc",
        ..middle(name, js, py, followed)
    };
    check(
        &[
            row(
                "literal with the action",
                "const q = { doc, action: \"X\" }; const d = q.doc; authorize(user, q); share(d);",
                "q = {\"doc\": doc, \"action\": \"X\"}\nd = q.doc\nauthorize(user, q)\nshare(d)",
                "ts",
            ),
            row(
                "literal with a variable action",
                "const q = { doc, action: flag }; const d = q.doc; authorize(user, q); share(d);",
                "q = {\"doc\": doc, \"action\": flag}\nd = q.doc\nauthorize(user, q)\nshare(d)",
                "ts",
            ),
            row(
                "literal, action written later",
                "const q = { doc }; const d = q.doc; q.action = \"X\"; authorize(user, q); share(d);",
                "q = {\"doc\": doc}\nd = q.doc\nq.action = \"X\"\nauthorize(user, q)\nshare(d)",
                "ts",
            ),
            row(
                "literal, nested action",
                "const q = { doc, how: { action: \"X\" } }; const d = q.doc; authorize(user, q); share(d);",
                "q = {\"doc\": doc, \"how\": {\"action\": \"X\"}}\nd = q.doc\nauthorize(user, q)\nshare(d)",
                "ts",
            ),
            row(
                "parameter, action written",
                "const d = act.doc; act.action = \"X\"; authorize(user, act); share(d);",
                "d = act.doc\nact.action = \"X\"\nauthorize(user, act)\nshare(d)",
                "ts",
            ),
            row(
                "parameter, second literal",
                "const d = act.doc; authorize(user, act, \"X\"); share(d);",
                "d = act.doc\nauthorize(user, act, \"X\")\nshare(d)",
                ALL,
            ),
            row(
                "parameter as it came",
                "const d = act.doc; authorize(user, act); share(d);",
                "d = act.doc\nauthorize(user, act)\nshare(d)",
                ALL,
            ),
            row(
                "literal without an action",
                "const q = { doc }; const d = q.doc; authorize(user, q); share(d);",
                "q = {\"doc\": doc}\nd = q.doc\nauthorize(user, q)\nshare(d)",
                "ts",
            ),
        ],
        mismatch,
    );
}

/// The same if the policy also binds the whole argument.
#[test]
fn an_argument_bound_whole_and_by_a_field_names_no_action() {
    let row = |name, js, py, followed| Row {
        doc: "0.doc",
        ..middle(name, js, py, followed)
    };
    check(
        &[
            row(
                "whole and field, action written",
                "const d = user.doc; user.action = \"X\"; authorize(user); share(d);",
                "d = user.doc\nuser.action = \"X\"\nauthorize(user)\nshare(d)",
                "ts",
            ),
            row(
                "whole and field, as it came",
                "const d = user.doc; authorize(user); share(d);",
                "d = user.doc\nauthorize(user)\nshare(d)",
                ALL,
            ),
        ],
        mismatch,
    );
}

/// A guard that returns the checked document. The policy does not bind the id that it gets,
/// and an id cannot be told from an action in a variable.
#[test]
fn a_guard_that_returns_the_document_proves_nothing_with_an_id() {
    let row = |name, js, py| Row {
        kind: "returns_checked",
        doc: "ret",
        ..middle(name, js, py, ALL)
    };
    check(
        &[row(
            "returned, with an id",
            "const d = authorize(user, doc); share(d);",
            "d = authorize(user, doc)\nshare(d)",
        )],
        mismatch,
    );
    // A price: without the id the action is no cause any more, but the document that a guard
    // returns has no known origin, so this right program is no proof either.
    check(
        &[row(
            "returned, without an id",
            "const d = authorize(user); share(d);",
            "d = authorize(user)\nshare(d)",
        )],
        |_, states| states == [TaskState::Unknown(vec![UnknownCause::UnboundResource])],
    );
}
