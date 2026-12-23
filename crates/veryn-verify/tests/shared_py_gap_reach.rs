//! Inert source strings. Check both the owner of a gap and unrelated sinks.
use std::collections::BTreeMap;
use veryn_core::{
    evidence::UnknownCause as Cause,
    id::RepoPath,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState},
};
use veryn_lang::universal::Grammar::{self, Javascript, Python, Tsx, Typescript};
use veryn_verify::{bind::shared, cold, policy};

const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const MISS: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);
fn unsupported() -> TaskState {
    TaskState::Unknown(vec![Cause::UnsupportedConstruct])
}

/// The loader rule of the conformance policy. The cases of the corpus load their row.
const PY_LOADER: &str = r#"[[loader]]
callee = { import = "docflow.store", name = "db", method = "load_document" }
returns_row = { table = "documents", key_arg = 0 }
"#;

fn run(g: Grammar, text: &str, entries: &[&str]) -> BTreeMap<String, TaskState> {
    run_with(g, text, entries, "")
}

fn run_with(g: Grammar, text: &str, entries: &[&str], loader: &str) -> BTreeMap<String, TaskState> {
    let (file, language) = match g {
        Python => ("cases.py", Language::Python),
        Javascript => ("cases.js", Language::JavaScript),
        Typescript => ("cases.ts", Language::TypeScript),
        Tsx => ("cases.tsx", Language::TypeScript),
        _ => unreachable!(),
    };
    let (auth, guard, store) = if g == Python {
        ("docflow.auth", "require_publisher", "docflow.store")
    } else {
        ("./auth", "requirePublisher", "./store")
    };
    let mut rules = String::from("schema_version = 0\n");
    for entry in entries {
        rules.push_str(&format!(
            "[[entrypoint]]\nmatch = {{ file = \"{file}\", export = \"{entry}\" }}\nprincipal = \"param:0\"\n",
        ));
    }
    rules.push_str(&format!(
        r#"[[guard]]
callee = {{ import = "{auth}", name = "{guard}" }}
kind = "throws"
establishes = {{ pred = "CanPublish", args = ["arg:0", "arg:1"] }}
[[implies]]
from = "CanPublish(p,r)"
to = "Allowed(p,'publish',r)"
[[loader]]
callee = {{ import = "{store}", name = "load" }}
returns_row = {{ table = "docs", key_arg = 0 }}
[[sink]]
callee = {{ import = "{store}", name = "publish" }}
action = "publish"
resource = "arg:0"
"#
    ));
    rules.push_str(loader);
    let parsed = policy::parse(&rules).unwrap();
    let path = RepoPath::new(file).unwrap();
    let source = || PolicySource::new(RepoPath::new("policy.toml").unwrap(), rules.as_str());
    let case = Snapshot::new(
        [(path.clone(), FileEntry::new(text, language))].into(),
        Default::default(),
        Default::default(),
        source(),
    );
    let configuration = Snapshot::new(
        Default::default(),
        Default::default(),
        Default::default(),
        source(),
    );
    let mut inputs = cold::analyze(&configuration).unwrap().inputs;
    inputs.snapshot = *case.digest();
    let report = shared::report(g, &path, text.as_bytes(), &parsed, inputs).unwrap();
    let mut states = BTreeMap::new();
    for finding in &report.obligations {
        let name = finding.task.obligation.site.function().qualified_symbol();
        if entries.contains(&name) {
            assert!(
                states
                    .insert(name.to_owned(), finding.task.state.clone())
                    .is_none()
            );
        }
    }
    states
}

const HEAD: &str = "from docflow.auth import require_publisher
from docflow.store import db, load, publish, registry
";
/// A correct function. Its row is loaded, so only a gap of the file can cost its proof.
const STRAIGHT: &str = "async def g(user, doc_id):
    doc = await load(doc_id)
    require_publisher(user, doc)
    publish(doc)
";

fn pair(sibling: &str, trigger: &str) -> BTreeMap<String, TaskState> {
    run(
        Python,
        &format!("{HEAD}\n{sibling}\n{trigger}\n"),
        &["g", "f"],
    )
}

#[test]
fn py_gap_nested_loader_read_is_confined() {
    let states = pair(
        STRAIGHT,
        "def f(user, doc_id, flag):
    if flag:
        doc = db.load_document(doc_id)
        require_publisher(user, doc)
        publish(doc)",
    );
    assert_eq!(states["g"], PROOF);
    assert_eq!(states["f"], unsupported());
}

#[test]
fn py_gap_nested_loader_other_is_confined() {
    let states = pair(
        "def g(user, doc, draft):
    require_publisher(user, draft)
    publish(doc)",
        "def f(user, doc_id, other_id):
    if True:
        doc = db.load_document(doc_id)
        other = db.load_document(other_id)
        require_publisher(user, doc)
        publish(other)",
    );
    assert_eq!(states["g"], MISS);
    assert_eq!(states["f"], unsupported());
}

#[test]
fn py_gap_nested_shadow_is_confined() {
    let states = pair(
        STRAIGHT,
        r#"def f(user, doc, hooks, flag):
    if flag:
        require_publisher = hooks.lookup("publisher")
        require_publisher(user, doc)
        publish(doc)"#,
    );
    assert_eq!(states["g"], PROOF);
    assert_eq!(states["f"], unsupported());
}

// Other gaps can mask a change to this one in the final verdict.
fn assert_file_assignment(prefix: &str, assignment: &str) {
    use veryn_lang::shared::{lower::lower, scope::Reach};
    let text = format!("{HEAD}\n{prefix}\n    if flag:\n        {assignment}\n");
    let unit = lower(Python, &RepoPath::new("cases.py").unwrap(), text.as_bytes()).unwrap();
    let inventory = &unit.inventory;
    let reaches: Vec<_> = inventory
        .lexical
        .unsupported
        .iter()
        .filter_map(|gap| {
            let op = &inventory.mapped.operations[gap.operation?];
            (op.syntax == "assignment" && &text[op.span.clone()] == assignment).then_some(gap.reach)
        })
        .collect();
    let count = if assignment.contains("[id]") { 2 } else { 1 };
    assert_eq!(reaches, vec![Reach::File; count], "{text}");
}

#[test]
fn py_gap_only_allows_the_receiver_occurrence() {
    for assignment in [
        "doc = db.load_document(db)",
        "doc = db.db(id)",
        "doc = db.load_document(other(id))",
        "doc = db.load_document(id, key=id)",
        "doc = db.load_document((other := id))",
        "doc = db.load_document(sys)",
    ] {
        assert_file_assignment("def f(user, id, flag, sys):", assignment);
    }
}

#[test]
fn py_gap_global_write_stays_file_wide() {
    assert_file_assignment(
        "def f(user, id, flag):\n    global doc",
        "doc = db.load_document(id)",
    );
    let states = pair(
        STRAIGHT,
        r#"def f(user, hooks, flag):
    global require_publisher
    if flag:
        require_publisher = hooks.lookup("x")"#,
    );
    assert_eq!(states["g"], unsupported());
}

const QUALIFIED: &str = "import docflow.auth as auth

async def g(user, doc_id):
    doc = await load(doc_id)
    auth.require_publisher(user, doc)
    publish(doc)";

#[test]
fn py_gap_module_attribute_write_stays_file_wide() {
    for write in [
        "auth.require_publisher = db.load_document(id)",
        "registry[id] = db.load_document(id)",
        "user.field = db.load_document(id)",
        "user[id] = db.load_document(id)",
    ] {
        assert_file_assignment(
            "import docflow.auth as auth\n\ndef f(user, id, flag):",
            write,
        );
    }
    for (sibling, write) in [
        (QUALIFIED, "auth.require_publisher = fake"),
        (
            r#"async def g(user, doc_id):
    doc = await load(doc_id)
    registry["publisher"](user, doc)
    publish(doc)"#,
            r#"registry["publisher"] = fake"#,
        ),
    ] {
        let states = pair(
            sibling,
            &format!("def f(user, fake, flag):\n    if flag:\n        {write}"),
        );
        assert_eq!(states["g"], unsupported(), "{write}");
    }
}

#[test]
fn py_gap_globals_and_setattr_stay_file_wide() {
    for (sibling, write) in [
        (STRAIGHT, r#"globals()["require_publisher"] = fake"#),
        (QUALIFIED, r#"setattr(auth, "require_publisher", fake)"#),
    ] {
        let states = pair(
            sibling,
            &format!("def f(user, fake, flag):\n    if flag:\n        {write}"),
        );
        let expected = if sibling == QUALIFIED {
            TaskState::Unknown(vec![
                Cause::UnsupportedConstruct,
                Cause::UnsupportedResolution,
            ])
        } else {
            unsupported()
        };
        assert_eq!(states["g"], expected, "{write}");
    }
}

#[test]
fn py_gap_nonlocal_stays_file_wide() {
    let states = pair(
        STRAIGHT,
        "def f(user, doc, flag):
    def h():
        nonlocal doc
        if flag:
            doc = user
    h()
    require_publisher(user, doc)
    publish(doc)",
    );
    assert_eq!(states["g"], unsupported());
    assert_eq!(states["f"], unsupported());
}

#[test]
fn py_gap_ts_unchanged() {
    let text = r#"import { requirePublisher } from "./auth";
import { db, load, publish } from "./store";
export async function g(user, id) {
    const doc = await load(id);
    requirePublisher(user, doc);
    publish(doc);
}
export function f(user, id, flag) {
    if (flag) {
        let doc = db.loadDocument(id);
        requirePublisher(user, doc);
        publish(doc);
    }
}"#;
    for grammar in [Typescript, Tsx, Javascript] {
        let states = run(grammar, text, &["f", "g"]);
        // The policy does not declare the loader of `f`, so its row may be any object.
        let unbound = TaskState::Unknown(vec![Cause::UnboundResource]);
        assert_eq!(states["f"], unbound);
        assert_eq!(states["g"], PROOF);
    }
}

#[test]
fn py_gap_r217_repro() {
    let base = include_str!("../../../fixtures/conformance/python/cases.py");
    for (context, condition, extra) in [(1, "True", ""), (2, "flag", ", flag")] {
        for (name, args, body) in [
            (
                "shadowed_check",
                "doc, hooks",
                r#"require_publisher = hooks.lookup("publisher")
        require_publisher(user, doc)
        publish(doc)"#,
            ),
            (
                "loader_equal",
                "doc_id, status",
                r#"doc = db.load_document(doc_id)
        require_publisher(user, doc)
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, doc_id])"#,
            ),
            (
                "loader_other",
                "doc_id, other_id, status",
                r#"doc = db.load_document(doc_id)
        other = db.load_document(other_id)
        require_publisher(user, doc)
        db.execute("UPDATE documents SET status = $1 WHERE id = $2", [status, other.id])"#,
            ),
        ] {
            let text = format!(
                "{base}\n\ndef {name}_c{context}(user, {args}{extra}):\n    if {condition}:\n        {body}\n"
            );
            let states = run_with(Python, &text, &["straight", "wrong_resource"], PY_LOADER);
            assert_eq!(states["straight"], PROOF, "{name} c{context}");
            assert_eq!(states["wrong_resource"], MISS, "{name} c{context}");
        }
    }
}

/// An async `f` that loads its document inside the given block.
fn awaited(block: &str) -> String {
    format!(
        "async def f(user, doc_id, flag, items):\n{block}        doc = await db.load_document(doc_id)
        require_publisher(user, doc)
        publish(doc)"
    )
}

const WITH: &str = "    with items:\n";

/// `f` loads its document inside one block of each confined kind.
fn awaited_blocks() -> [(&'static str, String); 4] {
    [
        ("if", "    if flag:\n"),
        ("else", "    if flag:\n        pass\n    else:\n"),
        ("for", "    for item in items:\n"),
        ("while", "    while flag:\n"),
    ]
    .map(|(kind, block)| (kind, awaited(block)))
}

#[test]
fn py_gap_nested_awaited_loader_read_is_confined() {
    for (kind, trigger) in awaited_blocks() {
        let states = pair(STRAIGHT, &trigger);
        assert_eq!(states["g"], PROOF, "{kind}");
        assert_eq!(states["f"], unsupported(), "{kind}");
    }
}

#[test]
fn py_gap_awaited_missing_guard_is_not_proved() {
    for (kind, trigger) in awaited_blocks() {
        let states = pair("def g(user, doc):\n    publish(doc)", &trigger);
        assert_eq!(states["g"], MISS, "{kind}");
        assert_eq!(states["f"], unsupported(), "{kind}");
    }
}

/// `with` is in the marker list of the shared resolver, so any `with` block
/// keeps every export of the file Unknown, whatever its body holds. This pins
/// that limit; it is not caused by `await` or by the loader call.
#[test]
fn py_gap_with_block_stays_file_wide() {
    let load = "await db.load_document(doc_id)";
    let trigger = awaited(WITH);
    assert!(trigger.contains(load));
    for trigger in [
        trigger.clone(),
        trigger.replace("async ", "").replace("await ", ""),
        trigger.replace("async ", "").replace(load, "doc_id"),
    ] {
        let states = pair(STRAIGHT, &trigger);
        assert_eq!(states["g"], unsupported(), "{trigger}");
        assert_eq!(states["f"], unsupported(), "{trigger}");
    }
}

/// Each assignment gap with this text has file reach. Another gap in the file
/// can hide a wrong reach from the verdict, so check the reach as well.
fn assert_awaited_stays_file(prefix: &str, assignment: &str) {
    use veryn_lang::shared::{lower::lower, scope::Reach};
    let trigger = format!("{prefix}\n    if flag:\n        {assignment}\n    publish(user)");
    let text = format!("{HEAD}\n{STRAIGHT}\n{trigger}\n");
    let unit = lower(Python, &RepoPath::new("cases.py").unwrap(), text.as_bytes()).unwrap();
    let operations = &unit.inventory.mapped.operations;
    let reaches: Vec<_> = unit
        .inventory
        .lexical
        .unsupported
        .iter()
        .filter(|gap| {
            gap.operation.is_some_and(|i| {
                let op = &operations[i];
                op.syntax == "assignment" && &text[op.span.clone()] == assignment
            })
        })
        .map(|gap| gap.reach)
        .collect();
    assert!(!reaches.is_empty(), "{text}");
    assert!(reaches.iter().all(|r| *r == Reach::File), "{text}");
    let states = pair(STRAIGHT, &trigger);
    assert_eq!(states["g"], unsupported(), "{text}");
}

#[test]
fn py_gap_awaited_receiver_negatives_stay_file_wide() {
    const ASYNC: &str = "async def f(user, doc_id, flag):";
    for assignment in [
        "x = await await db.load_document(doc_id)",
        "x = await (db.load_document(doc_id))",
        "x = await db[doc_id]",
        "x = await db.inner.load_document(doc_id)",
        "x = await db.load_document(registry)",
        "x = await db.load_document(doc=doc_id)",
        "registry.x = await db.load_document(doc_id)",
        // Every name but the receiver is local here, so only the argument,
        // target and wrapper checks keep these file-wide.
        "x = await db.load_document(doc_id.key)",
        "user.x = await db.load_document(doc_id)",
        "x = not db.load_document(doc_id)",
        "x = -db.load_document(doc_id)",
        "x = (db.load_document(doc_id))",
    ] {
        assert_awaited_stays_file(ASYNC, assignment);
    }
    assert_awaited_stays_file(
        &format!("{ASYNC}\n    global db"),
        "x = await db.load_document(doc_id)",
    );
}

#[test]
fn py_gap_awaited_receiver_matches_sync_twin() {
    let sibling = format!("db = other\n\n{STRAIGHT}");
    let with = [("with", awaited(WITH))];
    for (kind, trigger) in awaited_blocks().into_iter().chain(with) {
        let sync = trigger.replace("async ", "").replace("await ", "");
        assert!(!sync.contains("async") && !sync.contains("await"));
        let states = pair(&sibling, &trigger);
        assert_eq!(states.len(), 2, "{kind}");
        assert_eq!(states, pair(&sibling, &sync), "{kind}");
    }
}
