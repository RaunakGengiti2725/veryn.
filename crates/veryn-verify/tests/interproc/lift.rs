//! Helper-sink lifting (A12a-1b): a sink inside a same-file helper becomes
//! an obligation of each entry that reaches it, named by the call chain.
//! Each case runs through the cold report path.

use veryn_core::canon::to_compact_document;
use veryn_core::id::RepoPath;
use veryn_core::snapshot::{FileEntry, Language, PolicySource, Snapshot};
use veryn_lang::universal::Grammar;
use veryn_verify::{bind::shared, cold, policy};

use super::support::{Fixture, report_bytes};
use super::{PY_POLICY, TS_POLICY};

/// The shared-route report of a one-file Python fixture.
fn python_report(fixture: &Fixture) -> veryn_core::report::Report {
    let [(file, text)] = fixture.files else {
        panic!("one file")
    };
    let configuration = Snapshot::new(
        Default::default(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), fixture.policy),
    );
    let inputs = cold::analyze(&configuration).unwrap().inputs;
    let parsed = policy::parse(fixture.policy).unwrap();
    let path = RepoPath::new(file).unwrap();
    shared::report(Grammar::Python, &path, text.as_bytes(), &parsed, inputs).unwrap()
}

/// Every obligation id in a compact report document, in order.
fn obligation_ids(json: &str) -> Vec<String> {
    const KEY: &str = "\"obligation\":\"";
    json.match_indices(KEY)
        .map(|(i, m)| {
            let start = i + m.len();
            let end = start + json[start..].find('"').unwrap();
            json[start..end].to_string()
        })
        .collect()
}

const SQL_RULES: &str = "schema_version = 0\n[[entrypoint]]\nmatch={file=\"app.ts\",export=\"run\"}\nprincipal=\"param:0\"\n[[guard]]\ncallee={import=\"./auth\",name=\"admin\"}\nkind=\"throws\"\nestablishes={pred=\"Admin\",args=[\"arg:0\",\"arg:1\"]}\n[[implies]]\nfrom=\"Admin(p,r)\"\nto=\"Allowed(p,'update',r)\"\n[[sink]]\ncallee={import=\"./db\",name=\"query\"}\nsql_arg=0\nparams_arg=1\ndialect=\"sqlite\"\n[sink.tables.workspaces]\nkey=\"id\"\naction_for={UPDATE=\"update\",DELETE=\"delete\",SELECT=\"read\",INSERT=\"create\"}\n";

fn sql_report(source: &str) -> veryn_core::report::Report {
    let snapshot = Snapshot::new(
        [(
            RepoPath::new("app.ts").unwrap(),
            FileEntry::new(source, Language::TypeScript),
        )]
        .into(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), SQL_RULES),
    );
    cold::analyze(&snapshot).unwrap()
}

/// Entry-local sinks have an empty chain, so their obligation ids are the
/// ones measured before chains existed (canonical stability).
#[test]
fn summary_helper_sink_digest_pins() {
    let ts = ts!(
        "export async function run(user, doc) { await requirePublisher(user, doc); publish(doc); }\n"
    );
    let ts_ids = obligation_ids(&String::from_utf8(report_bytes(&ts, None)).unwrap());
    assert_eq!(
        ts_ids,
        ["b3:03b65121b4e9c0ece4e9572fe7bf93aab9fd20c793d82d0a2619b1f5170193a5"]
    );
    let py = py!("def run(user, doc):\n    require_publisher(user, doc)\n    publish(doc)\n");
    let py_ids = obligation_ids(&to_compact_document(&python_report(&py)));
    assert_eq!(
        py_ids,
        ["b3:5d7c0739a025b13495e8e904b0359e3089559675875d9ce09c4373c5448a7284"]
    );
    let source = "import {admin} from './auth'; import {query} from './db';\nexport async function run(u, id) {\nawait admin(u, id);\nawait query(\"UPDATE workspaces SET name='new' WHERE id=?\", [id]);\n}";
    let report = sql_report(source);
    let sql_ids: Vec<String> = report
        .obligations
        .iter()
        .map(|f| f.task.id.to_string())
        .collect();
    assert_eq!(
        sql_ids,
        ["b3:f573238507a4934a50ee84093840132c5a3890bbe66987aebb3e8c463d5452b2"]
    );
    assert_eq!(
        format!("{:?}", report.obligations[0].task.state),
        "Resolved(EstablishedUnderModel)"
    );
}

// ------------------------------------------------------------- helpers

use super::support::{
    Class, Gap, Row, assert_loaded_twin, assert_refused, assert_stopped, assert_twin, cold,
    cold_scheduled, loaded, with_report,
};

const SQL_HEAD: &str = "import {admin} from './auth'; import {query} from './db';\n";

macro_rules! sql {
    ($body:literal) => {
        Fixture {
            policy: SQL_RULES,
            files: &[(
                "app.ts",
                concat!(
                    "import {admin} from './auth'; import {query} from './db';\n",
                    $body
                ),
            )],
        }
    };
}

/// A policy whose guard establishes WorkspaceAdmin, which an await
/// invalidates (declared as in fixture f03).
const AWAIT_POLICY: &str = "schema_version = 0\n[[entrypoint]]\nmatch = { file = \"src/docflow.ts\", export = \"run\" }\nprincipal = \"param:0\"\n[[guard]]\ncallee = { import = \"./auth\", name = \"requireWorkspaceAdmin\" }\nkind = \"async_throws\"\nestablishes = { pred = \"WorkspaceAdmin\", args = [\"arg:0\", \"arg:1\"] }\n[[implies]]\nfrom = \"WorkspaceAdmin(p,r)\"\nto = \"Allowed(p,'publish',r)\"\n[[predicate]]\nname = \"WorkspaceAdmin\"\ninvalidated_by = [\"field_write\", \"alias_mutation\", \"await\"]\n[[sink]]\ncallee = { import = \"./store\", name = \"publish\" }\naction = \"publish\"\nresource = \"arg:0\"\n";

macro_rules! tsa {
    ($body:literal) => {
        Fixture {
            policy: AWAIT_POLICY,
            files: &[(
                "src/docflow.ts",
                concat!(
                    "import {requireWorkspaceAdmin} from './auth'; import {publish} from './store';\n",
                    $body
                ),
            )],
        }
    };
}

fn rows_at<'a>(rows: &'a [Row], entry: &str) -> Vec<&'a Row> {
    rows.iter().filter(|r| r.entry == entry).collect()
}

/// Python keeps the helper-rooted row (a module function is an attribute
/// anyone may call), so the twin compares the entry's rows only, and
/// separately checks that the helper row is still reported. As in
/// [`assert_twin`], a stopped proof is the same answer under either cause.
fn assert_py_twin(lifted: &Fixture, inlined: &Fixture) {
    let rows = cold(lifted);
    let at_run: Vec<Row> = rows_at(&rows, "run").into_iter().cloned().collect();
    let twin = cold(inlined);
    assert_eq!(at_run.len(), twin.len(), "entry rows\nall {rows:#?}");
    for (a, b) in at_run.iter().zip(&twin) {
        assert_eq!((&a.entry, &a.sink), (&b.entry, &b.sink), "keys");
        assert!(a == b || (a.stopped() && b.stopped()), "{a:?}\n{b:?}");
    }
    assert_eq!(rows.len(), at_run.len() + 1, "helper row kept\n{rows:#?}");
}

fn not_eum(rows: &[Row]) {
    assert!(!rows.is_empty(), "no obligation");
    for row in rows {
        assert_refused(row);
    }
}

/// (slice root, chain as (caller, ordinal), sink callee hint, id) per row.
type ChainRow = (String, Vec<(String, u32)>, String, String);

fn chains(fixture: &Fixture) -> Vec<ChainRow> {
    let mut out: Vec<_> = with_report(fixture, |report| {
        report
            .obligations
            .iter()
            .map(|f| {
                let ob = &f.task.obligation;
                (
                    ob.slice_root.qualified_symbol().to_owned(),
                    ob.site
                        .chain()
                        .iter()
                        .map(|l| (l.function().qualified_symbol().to_owned(), l.ordinal()))
                        .collect(),
                    format!(
                        "{}:{}",
                        ob.site.function().qualified_symbol(),
                        ob.site.callee_hint()
                    ),
                    f.task.id.to_string(),
                )
            })
            .collect()
    });
    out.sort();
    out
}

// ------------------------------------------------------------- packet tests

#[test]
fn summary_helper_sink_guarded_entry() {
    let lifted = sql!(
        "async function save(w) { await query(\"UPDATE workspaces SET name='new' WHERE id=?\", [w.id]); }\nexport async function run(u, w) { await admin(u, w); await save(w); }\n"
    );
    let inlined = sql!(
        "export async function run(u, w) { await admin(u, w); await query(\"UPDATE workspaces SET name='new' WHERE id=?\", [w.id]); }\n"
    );
    assert_stopped(&cold(&lifted)[0], "MayMutation");
    assert_twin(&lifted, &inlined, Gap::None);
    assert_eq!(
        chains(&lifted)
            .into_iter()
            .map(|(root, chain, site, _)| (root, chain, site))
            .collect::<Vec<_>>(),
        [(
            "run".to_owned(),
            vec![("run".to_owned(), 0)],
            "save:query".to_owned()
        )]
    );
    let _ = SQL_HEAD;
    let py = py!(
        "def save(w):\n    publish(w)\n\ndef run(user, doc):\n    require_publisher(user, doc)\n    save(doc)\n"
    );
    let py_inlined =
        py!("def run(user, doc):\n    require_publisher(user, doc)\n    publish(doc)\n");
    assert_py_twin(&py, &py_inlined);
    assert_loaded_twin(&py, &py_inlined);
}

#[test]
fn summary_helper_sink_unguarded_entry() {
    let lifted = sql!(
        "async function save(w) { await query(\"UPDATE workspaces SET name='new' WHERE id=?\", [w.id]); }\nexport async function run(u, w) { await save(w); }\n"
    );
    let inlined = sql!(
        "export async function run(u, w) { await query(\"UPDATE workspaces SET name='new' WHERE id=?\", [w.id]); }\n"
    );
    assert_eq!(cold(&lifted)[0].class, Class::StaticCandidate);
    assert_twin(&lifted, &inlined, Gap::None);
    let py = py!("def save(w):\n    publish(w)\n\ndef run(user, doc):\n    save(doc)\n");
    let py_inlined = py!("def run(user, doc):\n    publish(doc)\n");
    assert_py_twin(&py, &py_inlined);
}

#[test]
fn summary_helper_sink_guard_inside_helper() {
    let lifted = ts!(
        "async function save(u, w) { await requirePublisher(u, w); publish(w); }\nexport async function run(user, doc) { await save(user, doc); }\n"
    );
    let inlined = ts!(
        "export async function run(user, doc) { await requirePublisher(user, doc); publish(doc); }\n"
    );
    assert_stopped(&cold(&lifted)[0], "MayMutation");
    assert_twin(&lifted, &inlined, Gap::None);
    assert_loaded_twin(&lifted, &inlined);
    let py = py!(
        "def save(u, w):\n    require_publisher(u, w)\n    publish(w)\n\ndef run(user, doc):\n    save(user, doc)\n"
    );
    let py_inlined =
        py!("def run(user, doc):\n    require_publisher(user, doc)\n    publish(doc)\n");
    assert_py_twin(&py, &py_inlined);
    assert_loaded_twin(&py, &py_inlined);
}

#[test]
fn summary_helper_sink_wrong_principal_inside() {
    let lifted = ts!(
        "async function save(u, w) { await requirePublisher(u, w); publish(w); }\nexport async function run(user, doc, other) { await save(other, doc); }\n"
    );
    let inlined = ts!(
        "export async function run(user, doc, other) { await requirePublisher(other, doc); publish(doc); }\n"
    );
    not_eum(&cold(&lifted));
    not_eum(&cold(&inlined));
    let py = py!(
        "def save(u, w):\n    require_publisher(u, w)\n    publish(w)\n\ndef run(user, doc, other):\n    save(other, doc)\n"
    );
    not_eum(&cold(&py));
}

/// Also the killer of mI9 and mL1: the helper's write before its sink must
/// kill the entry's guard.
#[test]
fn summary_helper_sink_after_helper_kill() {
    let killed = ts!(
        "function save(w, x) { w.tenantId = x; publish(w); }\nexport async function run(user, doc, x) { await requirePublisher(user, doc); save(doc, x); }\n"
    );
    let control = ts!(
        "function save(w, x) { publish(w); }\nexport async function run(user, doc, x) { await requirePublisher(user, doc); save(doc, x); }\n"
    );
    let inlined = ts!(
        "export async function run(user, doc, x) { await requirePublisher(user, doc); doc.tenantId = x; publish(doc); }\n"
    );
    not_eum(&cold(&killed));
    not_eum(&cold(&inlined));
    assert_stopped(&cold(&control)[0], "MayMutation");
    let py = py!(
        "def save(w, x):\n    w.tenant_id = x\n    publish(w)\n\ndef run(user, doc, x):\n    require_publisher(user, doc)\n    save(doc, x)\n"
    );
    not_eum(&cold(&py));
}

#[test]
fn summary_helper_sink_non_param_resource() {
    let lifted = ts!(
        "function save(w) { const d = {}; publish(d); }\nexport async function run(user, doc) { await requirePublisher(user, doc); save(doc); }\n"
    );
    let rows = cold(&lifted);
    let [row] = rows.as_slice() else {
        panic!("{rows:#?}")
    };
    assert_eq!(row.class, Class::Unknown, "{row:?}");
    assert!(
        row.causes.contains("InterproceduralNotSupported"),
        "{row:?}"
    );
}

#[test]
fn summary_helper_sink_two_chains() {
    let lifted = ts!(
        "function save(w) { publish(w); }\nexport async function run(user, doc, other) { await requirePublisher(user, doc); save(doc); save(other); }\n"
    );
    let inlined = ts!(
        "export async function run(user, doc, other) { await requirePublisher(user, doc); publish(doc); publish(other); }\n"
    );
    let rows = cold(&lifted);
    assert_eq!(rows.len(), 2, "{rows:#?}");
    // One chain has the guarded row, the other a row without a guard.
    let tally = |rows: &[Row]| {
        let count = |f: &dyn Fn(&Row) -> bool| rows.iter().filter(|r| f(r)).count();
        (
            count(&|r| r.class == Class::Established),
            count(&|r| r.stopped()),
            count(&|r| r.class == Class::StaticCandidate),
        )
    };
    assert_eq!(tally(&rows), (0, 1, 1), "{rows:#?}");
    assert_eq!(tally(&cold(&inlined)), (0, 1, 1));
    assert_eq!(tally(&cold(&loaded(&lifted))), (0, 1, 1));
    assert_eq!(tally(&cold(&loaded(&inlined))), (1, 0, 1));
    let chains = chains(&lifted);
    assert_eq!(chains.len(), 2);
    assert_eq!(chains[0].1, vec![("run".to_owned(), 0)]);
    assert_eq!(chains[1].1, vec![("run".to_owned(), 1)]);
    assert_ne!(chains[0].3, chains[1].3, "distinct obligation ids");
    // Both findings are at the one sink location; neither is deduplicated.
    let locations = with_report(&lifted, |report| {
        report
            .obligations
            .iter()
            .map(|f| f.at.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(locations.len(), 2);
    assert_eq!(locations[0], locations[1]);
}

#[test]
fn summary_unreachable_helper_sink() {
    let ts = ts!(
        "function orphan(w) { publish(w); }\nexport async function run(user, doc) { await requirePublisher(user, doc); }\n"
    );
    let rows = cold(&ts);
    let [row] = rows.as_slice() else {
        panic!("{rows:#?}")
    };
    assert_eq!(row.entry, "orphan");
    assert_eq!(row.class, Class::Unknown);
    assert_eq!(
        row.causes,
        ["InterproceduralNotSupported".to_owned()].into()
    );
    let py = py!(
        "def orphan(w):\n    publish(w)\n\ndef run(user, doc):\n    require_publisher(user, doc)\n"
    );
    let rows = cold(&py);
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_eq!(rows[0].entry, "orphan");
    assert!(rows[0].causes.contains("InterproceduralNotSupported"));
}

/// f0 calls f1 twice, …, f8 calls f9 twice, and f9 sinks: 512 chains from
/// `run`, over the 256 lifted-obligation work bound.
#[test]
fn summary_lift_budget_exceeded() {
    let mut text =
        String::from("import {requirePublisher} from './auth'; import {publish} from './store';\n");
    for i in 0..9 {
        text.push_str(&format!(
            "function f{i}(w) {{ f{n}(w); f{n}(w); }}\n",
            n = i + 1
        ));
    }
    text.push_str("function f9(w) { publish(w); }\n");
    text.push_str(
        "export async function run(user, doc) { await requirePublisher(user, doc); f0(doc); }\n",
    );
    let files: &'static [(&'static str, &'static str)] = Box::leak(Box::new([(
        "src/docflow.ts",
        &*Box::leak(text.into_boxed_str()),
    )]));
    let fixture = Fixture {
        policy: TS_POLICY,
        files,
    };
    let rows = cold(&fixture);
    let lifted = rows_at(&rows, "run");
    assert!(!lifted.is_empty(), "{rows:#?}");
    assert!(lifted.len() <= 256, "{}", lifted.len());
    for row in &lifted {
        assert_eq!(row.class, Class::Unknown, "{row:?}");
        assert!(row.causes.contains("BudgetExceeded"), "{row:?}");
    }
    // The sink was not lifted on every chain, so it keeps its own row.
    assert_eq!(rows_at(&rows, "f9").len(), 1, "{rows:#?}");
    // A work bound, never recorded as an evidence bound.
    with_report(&fixture, |report| {
        for finding in &report.obligations {
            for item in finding.task.ledger.evidence_log() {
                assert!(item.body().bounds.is_none());
            }
        }
    });
}

// ------------------------------------------------------------- extra negatives

/// The guard runs after the sink inside the helper; the state after the
/// call must never be used.
#[test]
fn summary_helper_sink_guard_after_sink_is_not_eum() {
    let lifted = ts!(
        "async function save(u, w) { publish(w); await requirePublisher(u, w); }\nexport async function run(user, doc) { await save(user, doc); }\n"
    );
    let inlined = ts!(
        "export async function run(user, doc) { publish(doc); await requirePublisher(user, doc); }\n"
    );
    not_eum(&cold(&lifted));
    not_eum(&cold(&inlined));
}

// ------------------------------------------------------------- C1 (await)

#[test]
fn summary_unawaited_helper_sink_after_await_is_not_eum() {
    // Not awaited: the caller's write runs before the sink.
    let fire = ts!(
        "async function other() {}\nasync function h(w) { await other(); publish(w); }\nexport async function run(user, doc, o) { await requirePublisher(user, doc); h(doc); doc.owner = o; }\n"
    );
    let rows = cold(&fire);
    let lifted = rows_at(&rows, "run");
    assert_eq!(lifted.len(), 1, "{rows:#?}");
    assert_eq!(lifted[0].class, Class::Unknown, "{rows:#?}");
    assert_refused(lifted[0]);
    // Stored and awaited later: still not directly awaited.
    let stored = ts!(
        "async function other() {}\nasync function h(w) { await other(); publish(w); }\nexport async function run(user, doc, o) { await requirePublisher(user, doc); const p = h(doc); doc.owner = o; await p; }\n"
    );
    let rows = cold(&stored);
    let lifted = rows_at(&rows, "run");
    assert_eq!(lifted.len(), 1, "{rows:#?}");
    assert_eq!(lifted[0].class, Class::Unknown, "{rows:#?}");
    assert_refused(lifted[0]);
    // Control: awaited directly, and Publisher is not invalidated by await.
    let control = ts!(
        "async function other() {}\nasync function h(w) { await other(); publish(w); }\nexport async function run(user, doc, o) { await requirePublisher(user, doc); await h(doc); doc.owner = o; }\n"
    );
    let rows = cold(&control);
    assert_stopped(rows_at(&rows, "run")[0], "MayMutation");
}

#[test]
fn summary_helper_sink_after_helper_await_kills_await_predicate() {
    let awaits = tsa!(
        "async function other() {}\nasync function h(w) { await other(); publish(w); }\nexport async function run(user, doc) { await requireWorkspaceAdmin(user, doc); await h(doc); }\n"
    );
    let inlined = tsa!(
        "async function other() {}\nexport async function run(user, doc) { await requireWorkspaceAdmin(user, doc); await other(); publish(doc); }\n"
    );
    not_eum(
        &rows_at(&cold(&awaits), "run")
            .into_iter()
            .cloned()
            .collect::<Vec<_>>(),
    );
    not_eum(&cold(&inlined));
    let control = tsa!(
        "async function h(w) { publish(w); }\nexport async function run(user, doc) { await requireWorkspaceAdmin(user, doc); await h(doc); }\n"
    );
    assert_stopped(&cold(&control)[0], "MayMutation");
}

/// While the helper is suspended before its sink, other code may mutate any
/// value that has escaped, even for a predicate an await does not
/// invalidate. Today the escaping call also taints the path, so this pins
/// the outcome rather than the await's clobber alone.
#[test]
fn summary_helper_sink_after_helper_await_clobbers_escaped() {
    let lifted = ts!(
        "import {keep} from './cache';\nasync function other() {}\nasync function h(w) { await other(); publish(w); }\nexport async function run(user, doc) { keep(doc); await requirePublisher(user, doc); await h(doc); }\n"
    );
    let inlined = ts!(
        "import {keep} from './cache';\nasync function other() {}\nexport async function run(user, doc) { keep(doc); await requirePublisher(user, doc); await other(); publish(doc); }\n"
    );
    not_eum(
        &rows_at(&cold(&lifted), "run")
            .into_iter()
            .cloned()
            .collect::<Vec<_>>(),
    );
    not_eum(&cold(&inlined));
    // Control: nothing escaped, so the helper's await kills nothing.
    let control = ts!(
        "async function other() {}\nasync function h(w) { await other(); publish(w); }\nexport async function run(user, doc) { await requirePublisher(user, doc); await h(doc); }\n"
    );
    assert_stopped(rows_at(&cold(&control), "run")[0], "MayMutation");
}

/// A nested function is not a helper: it may share captured state with its
/// enclosing function, so its sink is never lifted, even when the entry
/// guards first. A top-level twin of the same code lifts, with a proof that
/// only the call of the helper stops.
#[test]
fn summary_nested_closure_sink_is_not_lifted() {
    let nested = ts!(
        "export async function run(user, doc) { await requirePublisher(user, doc); const f = (d) => publish(d); f(doc); }\n"
    );
    let rows = cold(&nested);
    not_eum(&rows);
    assert!(rows.iter().all(|r| r.entry != "run"), "{rows:#?}");
    let top = ts!(
        "function f(d) { publish(d); }\nexport async function run(user, doc) { await requirePublisher(user, doc); f(doc); }\n"
    );
    assert_eq!(
        cold(&top),
        [Row {
            entry: "run".into(),
            sink: "publish#0".into(),
            class: Class::Unknown,
            causes: ["MayMutation".to_owned()].into()
        }]
    );
}

/// The helper rebinds its parameter before the sink, so the sink's resource
/// is the caller's other argument, which the entry never guards.
#[test]
fn summary_helper_sink_after_helper_reassign() {
    let lifted = ts!(
        "function save(w, o) { w = o; publish(w); }\nexport async function run(user, doc, other) { await requirePublisher(user, doc); save(doc, other); }\n"
    );
    let inlined = ts!(
        "export async function run(user, doc, other) { await requirePublisher(user, doc); publish(other); }\n"
    );
    not_eum(&cold(&lifted));
    not_eum(&cold(&inlined));
}

/// An opaque call on the resource inside the helper, before an awaited SQL
/// sink, may mutate it: the entry's guard must not survive the call.
#[test]
fn summary_helper_sink_after_helper_opaque_call() {
    let lifted = sql!(
        "import {touch} from './x';\nasync function save(w) { touch(w); await query(\"UPDATE workspaces SET name='new' WHERE id=?\", [w.id]); }\nexport async function run(u, w) { await admin(u, w); await save(w); }\n"
    );
    let inlined = sql!(
        "import {touch} from './x';\nexport async function run(u, w) { await admin(u, w); touch(w); await query(\"UPDATE workspaces SET name='new' WHERE id=?\", [w.id]); }\n"
    );
    not_eum(&cold(&lifted));
    not_eum(&cold(&inlined));
}

// ------------------------------------------------------------- C2 (rule 10)

#[test]
fn summary_helper_sink_partial_entry_coverage() {
    let ts = ts!(
        "function h(w) { publish(w); }\nfunction g(w) { h(w); }\nexport async function run(user, doc) { await requirePublisher(user, doc); h(doc); }\n"
    );
    let rows = cold(&ts);
    assert_eq!(rows.len(), 2, "{rows:#?}");
    assert_stopped(rows_at(&rows, "run")[0], "MayMutation");
    let kept = rows_at(&rows, "h");
    assert_eq!(kept.len(), 1, "{rows:#?}");
    assert_eq!(kept[0].class, Class::Unknown);
    assert!(kept[0].causes.contains("InterproceduralNotSupported"));
}

#[test]
fn summary_helper_sink_value_reference_keeps_root() {
    let ts = ts!(
        "function h(w) { publish(w); }\nexport async function run(user, doc) { await requirePublisher(user, doc); h(doc); [doc].forEach(h); }\n"
    );
    let rows = cold(&ts);
    let kept = rows_at(&rows, "h");
    assert_eq!(kept.len(), 1, "{rows:#?}");
    assert_eq!(kept[0].class, Class::Unknown);
    assert_refused(kept[0]);
}

// ------------------------------------------------------------- D608 (5), Q3

/// Each helper sink is its helper-rooted row (kept or dropped) plus one
/// lifted row per chain, never a second row for the same chain.
#[test]
fn summary_helper_sink_row_count() {
    let dropped = ts!(
        "function h(w) { publish(w); }\nexport async function run(user, doc) { await requirePublisher(user, doc); h(doc); h(doc); }\n"
    );
    let rows = cold(&dropped);
    assert_eq!(rows.len(), 2, "{rows:#?}");
    assert!(rows.iter().all(|r| r.entry == "run"), "{rows:#?}");
    let exported = ts!(
        "export function h(w) { publish(w); }\nexport async function run(user, doc) { await requirePublisher(user, doc); h(doc); h(doc); }\n"
    );
    let rows = cold(&exported);
    assert_eq!(rows.len(), 3, "{rows:#?}");
    assert_eq!(rows_at(&rows, "run").len(), 2, "{rows:#?}");
    assert_eq!(rows_at(&rows, "h").len(), 1, "{rows:#?}");
    assert_eq!(rows_at(&rows, "h")[0].class, Class::Unknown);
    assert_refused(rows_at(&rows, "h")[0]);
    for row in rows_at(&rows, "run") {
        assert_stopped(row, "MayMutation");
    }
    let ids: std::collections::BTreeSet<_> = chains(&exported).into_iter().map(|c| c.3).collect();
    assert_eq!(ids.len(), 3);
}

/// Composition through two helpers, and recursion is never lifted.
#[test]
fn summary_helper_sink_nested_and_recursive() {
    let nested = ts!(
        "function h(w) { publish(w); }\nfunction g(w) { h(w); }\nexport async function run(user, doc) { await requirePublisher(user, doc); g(doc); }\n"
    );
    let rows = cold(&nested);
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_eq!(rows[0].entry, "run");
    assert_stopped(&rows[0], "MayMutation");
    assert_eq!(
        chains(&nested)[0].1,
        vec![("run".to_owned(), 0), ("g".to_owned(), 0)]
    );
    let recursive = ts!(
        "function h(w, n) { if (n) { h(w, n.next); } publish(w); }\nexport async function run(user, doc, n) { await requirePublisher(user, doc); h(doc, n); }\n"
    );
    let rows = cold(&recursive);
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_eq!(rows[0].entry, "h");
    assert_eq!(rows[0].class, Class::Unknown);
    assert_refused(&rows[0]);
}

#[test]
fn summary_helper_sink_determinism() {
    let fixture = ts!(
        "function h(w) { publish(w); }\nfunction g(w) { h(w); h(w); }\nexport async function run(user, doc) { await requirePublisher(user, doc); g(doc); h(doc); }\n"
    );
    let reversed = ts!(
        "export async function run(user, doc) { await requirePublisher(user, doc); g(doc); h(doc); }\nfunction g(w) { h(w); h(w); }\nfunction h(w) { publish(w); }\n"
    );
    let one = report_bytes(&fixture, None);
    assert_eq!(one, report_bytes(&fixture, Some((4, 7))));
    assert_eq!(one, report_bytes(&fixture, None));
    assert_eq!(cold(&fixture), cold_scheduled(&fixture, 4, 11));
    let mut a = cold(&fixture);
    let mut b = cold(&reversed);
    a.sort();
    b.sort();
    assert_eq!(a.len(), 3, "{a:#?}");
    assert_eq!(
        a.iter().map(|r| (&r.entry, &r.class)).collect::<Vec<_>>(),
        b.iter().map(|r| (&r.entry, &r.class)).collect::<Vec<_>>()
    );
}
