//! A fact that an implication derives ends with the events of every predicate on its way:
//! that of the guard, each one between, and its own. Such a row has a twin that stays a
//! proof, and a control with the same event and without the entry, or it would show
//! nothing. An `await` of another value or a field write between the check and the write costs the
//! proof in any case, so there the control is Unknown and the row with the entry is a finding.
//! A second `await` of the settled check costs nothing without an entry, so that control still
//! proves. They run in TypeScript, TSX, JavaScript and Python; `is_followed` names the
//! programs that a language does not follow. All sources are inert synthetic text analyzed
//! in memory.

use veryn_core::{
    evidence::UnknownCause as Cause,
    id::RepoPath,
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, SourceFile, project::route_for,
    },
    task::{ResolvedClass, TaskState},
};
use veryn_verify::cold::{self, classify_project_path};

const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);

/// Extension and language id. TypeScript uses the imported guard.
const LANGUAGES: [(&str, &str); 4] = [
    ("ts", ""),
    ("tsx", "tsx"),
    ("js", "javascript"),
    ("py", "python"),
];

const CHAIN: &str = "May(p, r) > Admin(p, r); Admin(p, r) > Allowed(p, 'edit', r)";
const AWAIT: &str = "\"alias_mutation\", \"field_write\", \"await\"";
const DEFAULT: &str = "\"alias_mutation\", \"field_write\"";

/// `rules` is `from > to; from > to`, `entries` are predicates with their triggers.
fn policy(ext: &str, lang: &str, kind: &str, rules: &str, entries: &[(&str, &str)]) -> String {
    let key = if ext == "py" { "symbol" } else { "export" };
    let mut text = format!(
        "schema_version = 0\n[[entrypoint]]\nmatch = {{ file = \"src/a.{ext}\", {key} = \"pay\" }}\nprincipal = \"param:0\"\n"
    );
    let mut guard = |callee: &str, kind: &str, pred: &str| {
        text += &format!(
            "[[guard]]\ncallee = {{ {callee} }}\nkind = \"{kind}\"\nestablishes = {{ pred = \"{pred}\", args = [\"arg:0\", \"arg:1\"] }}\n"
        );
    };
    // The guards of A, B and Admin are never called. They only define the predicates.
    for (name, pred) in [("may", "May"), ("a", "A"), ("b", "B"), ("adm", "Admin")] {
        let kind = if name == "may" { kind } else { "throws" };
        guard(&format!("import = \"acl\", name = \"{name}\""), kind, pred);
        if !lang.is_empty() {
            let callee = format!("lang = \"{lang}\", module = \"acl\", name = \"{name}\"");
            guard(&callee, kind, pred);
        }
    }
    for rule in rules.split("; ") {
        let (from, to) = rule.split_once(" > ").unwrap();
        text += &format!("[[implies]]\nfrom = \"{from}\"\nto = \"{to}\"\n");
    }
    for (name, triggers) in entries {
        text += &format!("[[predicate]]\nname = \"{name}\"\ninvalidated_by = [{triggers}]\n");
    }
    text + "[[sink]]\ncallee = { import = \"store\", name = \"run\" }\nsql_arg = 0\nparams_arg = 1\ndialect = \"postgres\"\n[sink.tables.inv]\nkey = \"id\"\naction_for = { UPDATE = \"edit\", DELETE = \"drop\" }\n"
}

/// The statements of a handler, one word each.
fn line(python: bool, word: &str) -> &str {
    match (python, word) {
        (false, "check") => "may(user, row);",
        (true, "check") => "may(user, row)",
        (false, "promise") => "const q = may(user, row);",
        (true, "promise") => "q = may(user, row)",
        (false, "settle") => "await q;",
        (true, "settle") => "await q",
        (false, "wait") => "await ready;",
        (true, "wait") => "await ready",
        (false, "x") => "row.x = 1;",
        (true, "x") => "row.x = 1",
        (false, "y") => "row.y = 1;",
        (true, "y") => "row.y = 1",
        (false, "can") => "can(user, row);",
        (true, "can") => "can(user, row)",
        (false, "await can") => "await can(user, row);",
        (true, "await can") => "await can(user, row)",
        (false, "twice") => "both(user, row, row);",
        (true, "twice") => "both(user, row, row)",
        (false, "put") => "put(row);",
        (true, "put") => "put(row)",
        (false, "edit") => "await run(\"UPDATE inv SET total = 1 WHERE id = $1\", [row]);",
        (true, "edit") => "run(\"UPDATE inv SET total = 1 WHERE id = %s\", (row,))",
        (false, "drop") => "await run(\"DELETE FROM inv WHERE id = $1\", [row]);",
        (true, "drop") => "run(\"DELETE FROM inv WHERE id = %s\", (row,))",
        _ => panic!("{word}"),
    }
}

const HELPERS: [(&str, &str, &str); 7] = [
    ("", "", ""),
    (
        "sync",
        "function can(u, r) { may(u, r); }\n",
        "def can(u, r):\n    may(u, r)\n\n",
    ),
    (
        "async",
        "async function can(u, r) { may(u, r); }\n",
        "async def can(u, r):\n    may(u, r)\n\n",
    ),
    // Not marked async, but it hands on the promise of the guard.
    (
        "returns",
        "function can(u, r) { return may(u, r); }\n",
        "def can(u, r):\n    return may(u, r)\n\n",
    ),
    (
        "deep",
        "function one(u, r) { may(u, r); }\nfunction can(u, r) { one(u, r); }\n",
        "def one(u, r):\n    may(u, r)\n\ndef can(u, r):\n    one(u, r)\n\n",
    ),
    (
        "both",
        "function both(u, r, s) { may(u, r); may(u, s); }\n",
        "def both(u, r, s):\n    may(u, r)\n    may(u, s)\n\n",
    ),
    (
        "sink",
        "function put(r) { run(\"UPDATE inv SET total = 1 WHERE id = $1\", [r]); }\n",
        "def put(r):\n    run(\"UPDATE inv SET total = 1 WHERE id = %s\", (r,))\n\n",
    ),
];

fn source(ext: &str, helper: &str, words: &[&str]) -> String {
    let python = ext == "py";
    let (_, js, py) = HELPERS.iter().find(|row| row.0 == helper).unwrap();
    let body = words.iter().map(|word| line(python, word));
    if python {
        let body: String = body.map(|line| format!("    {line}\n")).collect();
        format!(
            "from acl import may\nfrom store import run\n\n{py}async def pay(user, row, ready):\n{body}"
        )
    } else {
        let body: String = body.map(|line| format!("  {line}\n")).collect();
        format!(
            "import {{ may }} from \"acl\";\nimport {{ run }} from \"store\";\n{js}export async function pay(user, row, ready) {{\n{body}}}\n"
        )
    }
}

/// The state of every obligation. None without a report or an obligation.
fn states(ext: &str, policy: &str, source: &str) -> Option<Vec<TaskState>> {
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
        Some(file) => file.report.as_ref()?,
        None => report.analysis()?,
    };
    let states = report.obligations.iter().map(|found| &found.task.state);
    (states.len() > 0).then(|| states.cloned().collect())
}

/// The answer for every write of a handler that the analysis follows.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Want {
    Proof,
    /// The write is right, but the row may have changed since the check: an `await`, a field
    /// write or a helper stands between. Unknown for exactly this cause.
    Lost,
    /// The fact ended, or the check does not count, so the write is a finding.
    Ended,
}
use Want::{Ended, Lost, Proof};

impl Want {
    fn state(self) -> TaskState {
        match self {
            Proof => PROOF,
            Lost => TaskState::Unknown(vec![Cause::MayMutation]),
            Ended => TaskState::Resolved(ResolvedClass::StaticCandidate),
        }
    }
}

struct Row {
    name: &'static str,
    kind: &'static str,
    rules: &'static str,
    entries: &'static [(&'static str, &'static str)],
    helper: &'static str,
    /// Each handler, and the answer for its write.
    handlers: &'static [(&'static [&'static str], Want)],
}

const PLAIN: Row = Row {
    name: "",
    kind: "throws",
    rules: CHAIN,
    entries: &[],
    helper: "",
    handlers: &[],
};

/// Whether the analysis follows such a program in this language at all. Outside TypeScript a
/// field write is not supported. A helper is followed in TypeScript and Python only, and in
/// Python a write in a helper has an obligation of its own, without a user. All of them are
/// Unknown with and without an entry, so there a row pins only that there is no proof.
fn is_followed(ext: &str, helper: &str, words: &[&str]) -> bool {
    let writes_field = words.iter().any(|word| ["x", "y"].contains(word));
    let followed = helper.is_empty() || ext == "py" && helper != "sink";
    ext == "ts" || followed && !writes_field
}

/// Every row in every language, so that one run shows all that fail.
#[track_caller]
fn check(rows: &[Row]) {
    let mut failed = Vec::new();
    for row in rows {
        for (ext, lang) in LANGUAGES {
            let policy = policy(ext, lang, row.kind, row.rules, row.entries);
            for &(words, want) in row.handlers {
                let source = source(ext, row.helper, words);
                let got = states(ext, &policy, &source);
                let holds = got.as_ref().is_some_and(|states| {
                    if is_followed(ext, row.helper, words) {
                        states.iter().all(|state| *state == want.state())
                    } else {
                        !states.contains(&PROOF)
                    }
                });
                if !holds {
                    failed.push(format!(
                        "{} {ext} {words:?}: {got:?}, want {want:?}",
                        row.name
                    ));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

const NEVER: &[(&[&str], Want)] = &[
    (&["check", "edit"], Proof),
    (&["wait", "check", "edit"], Proof),
    (&["check", "wait", "edit"], Ended),
];

/// The same with a guard that is awaited, where the event is a second `await` of its promise.
const TWICE: &[(&[&str], Want)] = &[
    (&["promise", "settle", "edit"], Proof),
    (&["promise", "settle", "settle", "edit"], Ended),
];

/// An entry counts wherever its predicate is on the way to the permission.
#[test]
fn an_await_ends_a_fact_through_every_predicate_on_its_way() {
    check(&[
        Row {
            name: "no entry",
            handlers: &[
                (&["check", "edit"], Proof),
                (&["wait", "check", "edit"], Proof),
                (&["check", "wait", "edit"], Lost),
                (&["check", "x", "edit"], Ended),
            ],
            ..PLAIN
        },
        Row {
            name: "guard",
            entries: &[("May", AWAIT)],
            handlers: NEVER,
            ..PLAIN
        },
        Row {
            name: "middle",
            entries: &[("Admin", AWAIT)],
            handlers: NEVER,
            ..PLAIN
        },
        Row {
            name: "last",
            entries: &[("Allowed", AWAIT)],
            handlers: NEVER,
            ..PLAIN
        },
    ]);
}

#[test]
fn a_field_write_counts_for_the_predicate_that_names_it() {
    check(&[
        Row {
            name: "x on the last",
            entries: &[("May", ""), ("Admin", ""), ("Allowed", "\"field_write:x\"")],
            handlers: &[
                (&["check", "x", "edit"], Ended),
                (&["check", "y", "edit"], Lost),
            ],
            ..PLAIN
        },
        // A predicate without an entry has the default list, also behind an empty one.
        Row {
            name: "empty on the guard",
            entries: &[("May", ""), ("Admin", "")],
            handlers: &[
                (&["check", "edit"], Proof),
                (&["check", "x", "edit"], Ended),
            ],
            ..PLAIN
        },
        Row {
            name: "empty on all",
            entries: &[("May", ""), ("Admin", ""), ("Allowed", "")],
            handlers: &[(&["check", "x", "edit"], Lost)],
            ..PLAIN
        },
    ]);
}

/// The permission to drop comes from May alone, the one to edit through Admin.
#[test]
fn a_trigger_ends_only_the_facts_behind_it() {
    check(&[Row {
        name: "two permissions",
        rules: "May(p, r) > Allowed(p, 'drop', r); May(p, r) > Admin(p, r); Admin(p, r) > Allowed(p, 'edit', r)",
        entries: &[("Admin", AWAIT)],
        handlers: &[
            (&["check", "drop"], Proof),
            (&["check", "wait", "drop"], Lost),
            (&["check", "edit"], Proof),
            (&["check", "wait", "edit"], Ended),
        ],
        ..PLAIN
    }]);
}

/// One guard call is one origin, so the fact ends with the events of both chains. The
/// place of a chain in the policy and in the order of the rules does not matter.
#[test]
fn two_chains_to_one_fact_share_their_triggers() {
    const A_FIRST: &str = "May(p, r) > A(p, r); May(p, r) > B(p, r); A(p, r) > Allowed(p, 'edit', r); B(p, r) > Allowed(p, 'edit', r)";
    const B_FIRST: &str = "May(p, r) > B(p, r); May(p, r) > A(p, r); B(p, r) > Allowed(p, 'edit', r); A(p, r) > Allowed(p, 'edit', r)";
    const APART: &[(&str, &str)] = &[
        ("May", ""),
        ("A", "\"await\""),
        ("B", "\"field_write:x\""),
        ("Allowed", ""),
    ];
    const EITHER: &[(&[&str], Want)] = &[
        (&["check", "edit"], Proof),
        (&["check", "wait", "edit"], Ended),
        (&["check", "x", "edit"], Ended),
        (&["check", "y", "edit"], Lost),
    ];
    let row = |name, rules, entries, handlers| Row {
        name,
        rules,
        entries,
        handlers,
        ..PLAIN
    };
    const NONE: &[(&str, &str)] = &[("May", ""), ("A", ""), ("B", ""), ("Allowed", "")];
    const WAIT: &[(&[&str], Want)] = &[
        (&["wait", "check", "edit"], Proof),
        (&["check", "wait", "edit"], Lost),
    ];
    const BOTH: &[(&[&str], Want)] = &[
        (&["check", "wait", "edit"], Lost),
        (&["check", "x", "edit"], Lost),
    ];
    check(&[
        row("control", A_FIRST, &[], WAIT),
        row("control, B first", B_FIRST, &[], WAIT),
        row("control, all empty", A_FIRST, NONE, BOTH),
        row("control, all empty, B first", B_FIRST, NONE, BOTH),
        row("await on A", A_FIRST, &[("A", AWAIT)], NEVER),
        row("await on B", A_FIRST, &[("B", AWAIT)], NEVER),
        row("await on A, B first", B_FIRST, &[("A", AWAIT)], NEVER),
        row("await on B, B first", B_FIRST, &[("B", AWAIT)], NEVER),
        row("await and x", A_FIRST, APART, EITHER),
        row("await and x, B first", B_FIRST, APART, EITHER),
    ]);
    // Without an entry the second await of the check costs nothing in either order.
    let twice = |name, rules, entries, handlers| Row {
        kind: "async_throws",
        ..row(name, rules, entries, handlers)
    };
    const SETTLED: &[(&[&str], Want)] = &[(&["promise", "settle", "settle", "edit"], Proof)];
    check(&[
        twice("awaited, control", A_FIRST, &[], SETTLED),
        twice("awaited, control, B first", B_FIRST, &[], SETTLED),
        twice("awaited, A", A_FIRST, &[("A", AWAIT)], TWICE),
        twice("awaited, B", A_FIRST, &[("B", AWAIT)], TWICE),
        twice("awaited, A, B first", B_FIRST, &[("A", AWAIT)], TWICE),
        twice("awaited, B, B first", B_FIRST, &[("B", AWAIT)], TWICE),
    ]);
}

#[test]
fn a_helper_hands_the_triggers_on() {
    const LAST: &[(&str, &str)] = &[("Allowed", AWAIT)];
    let row = |name, helper, handlers| Row {
        name,
        helper,
        entries: LAST,
        handlers,
        ..PLAIN
    };
    const CAN: &[(&[&str], Want)] = &[
        (&["can", "edit"], Lost),
        (&["can", "wait", "edit"], Ended),
        (&["can", "x", "edit"], Ended),
    ];
    let control = |name, helper, handlers| Row {
        name,
        helper,
        handlers,
        ..PLAIN
    };
    check(&[
        control(
            "control, helper",
            "sync",
            &[(&["can", "wait", "edit"], Lost)],
        ),
        control("control, deep", "deep", &[(&["can", "wait", "edit"], Lost)]),
        control(
            "control, async",
            "async",
            &[(&["await can", "wait", "edit"], Lost)],
        ),
        control(
            "control, two parameters",
            "both",
            &[(&["twice", "wait", "edit"], Lost)],
        ),
        control(
            "control, write in a helper",
            "sink",
            &[(&["check", "wait", "put"], Lost)],
        ),
        row("check in a helper", "sync", CAN),
        row("check two helpers deep", "deep", CAN),
        row(
            "check in an async helper",
            "async",
            &[
                (&["await can", "edit"], Lost),
                (&["await can", "wait", "edit"], Ended),
            ],
        ),
        row(
            "one row for two parameters",
            "both",
            &[
                (&["twice", "edit"], Lost),
                (&["twice", "wait", "edit"], Ended),
            ],
        ),
        row(
            "write in a helper",
            "sink",
            &[
                (&["check", "put"], Lost),
                (&["check", "wait", "put"], Ended),
            ],
        ),
    ]);
}

/// The first await of the promise delivers the facts, the second one is an event.
#[test]
fn a_second_await_of_the_check_is_an_event() {
    check(&[
        Row {
            name: "no entry",
            kind: "async_throws",
            handlers: &[(&["promise", "settle", "settle", "edit"], Proof)],
            ..PLAIN
        },
        // The own trigger of the guard's predicate counts on main too.
        Row {
            name: "guard",
            kind: "async_throws",
            entries: &[("May", AWAIT)],
            handlers: TWICE,
            ..PLAIN
        },
        Row {
            name: "last",
            kind: "async_throws",
            entries: &[("Allowed", AWAIT)],
            handlers: TWICE,
            ..PLAIN
        },
        Row {
            name: "middle",
            kind: "async_throws",
            entries: &[("Admin", AWAIT)],
            handlers: TWICE,
            ..PLAIN
        },
        // The fact that needs only May was delivered before and stays.
        Row {
            name: "two permissions",
            kind: "async_throws",
            rules: "May(p, r) > Allowed(p, 'drop', r); May(p, r) > Admin(p, r); Admin(p, r) > Allowed(p, 'edit', r)",
            entries: &[("May", DEFAULT), ("Admin", AWAIT)],
            handlers: &[
                (&["promise", "settle", "settle", "drop"], Proof),
                (&["promise", "settle", "settle", "edit"], Ended),
            ],
            ..PLAIN
        },
    ]);
}

/// Such a helper is not credited with the check at all, with or without an entry. The rows
/// pin that, they do not show that the entry counts.
#[test]
fn a_helper_that_returns_the_promise_of_the_check() {
    check(&[
        Row {
            name: "no entry",
            kind: "async_throws",
            helper: "returns",
            handlers: &[
                (&["await can", "edit"], Ended),
                (&["await can", "wait", "edit"], Ended),
            ],
            ..PLAIN
        },
        Row {
            name: "last",
            kind: "async_throws",
            helper: "returns",
            entries: &[("Allowed", AWAIT)],
            handlers: &[
                (&["await can", "edit"], Ended),
                (&["await can", "wait", "edit"], Ended),
            ],
            ..PLAIN
        },
    ]);
}
