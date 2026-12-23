#[allow(dead_code)]
#[path = "shared_straight/adapter.rs"]
mod adapter;
#[allow(dead_code)]
#[path = "shared_straight/fixtures.rs"]
mod fixtures;
use adapter::{Outcome, run};
use veryn_core::evidence::UnknownCause;
use veryn_core::task::{
    ResolvedClass::{EstablishedUnderModel, StaticCandidate},
    TaskState,
};
use veryn_lang::universal::Grammar::Python;

#[test]
fn cleanup_no_false_proof() {
    let rows = [
        (
            "N1",
            "try { requirePublisher(user, doc); } finally { publish(doc); }",
            "try: require_publisher(user, doc)\nfinally: publish(doc)",
        ),
        (
            "N2",
            "try { g(); requirePublisher(user, doc); } catch (err) { } finally { } publish(doc);",
            "try: g(); require_publisher(user, doc)\nexcept: pass\nfinally: pass\npublish(doc)",
        ),
        (
            "N3",
            "try { if (c) { return; } requirePublisher(user, doc); } finally { publish(doc); }",
            "try:\n if c: return\n require_publisher(user, doc)\nfinally: publish(doc)",
        ),
        (
            "N4",
            "while (c) { try { work(); requirePublisher(user, doc); } finally { break; } } publish(doc);",
            "while c:\n try: work(); require_publisher(user, doc)\n finally: break\npublish(doc)",
        ),
        (
            "N5",
            "try { work(); requirePublisher(user, doc); } catch (err) { handle(); } finally { cleanup(); } publish(doc);",
            "try: work(); require_publisher(user, doc)\nexcept: handle()\nfinally: cleanup()\npublish(doc)",
        ),
        (
            "N6",
            "try { if (c) { requirePublisher(user, doc); } } finally { cleanup(); } publish(doc);",
            "try:\n if c: require_publisher(user, doc)\nfinally: cleanup()\npublish(doc)",
        ),
        (
            "P0",
            "requirePublisher(user, doc); publish(doc);",
            "require_publisher(user, doc); publish(doc)",
        ),
    ];
    for g in fixtures::ALL {
        for (name, ts, py) in rows {
            let want = if name == "P0" {
                EstablishedUnderModel
            } else {
                StaticCandidate
            };
            assert_eq!(
                verdict(g, name, ts, py, "user, doc, c", name == "P0"),
                Some(TaskState::Resolved(want))
            );
        }
    }
}

/// `args` holds `doc`. A row that must prove loads it, see [`fixtures::loaded`].
fn verdict(
    g: veryn_lang::universal::Grammar,
    name: &str,
    ts: &str,
    py: &str,
    args: &str,
    load: bool,
) -> Option<TaskState> {
    let s = if g == Python {
        format!(
            "from docflow.auth import require_publisher\nfrom docflow.store import publish\ndef run({args}):\n    {}\n",
            py.replace('\n', "\n    ")
        )
    } else {
        format!(
            "import {{ requirePublisher }} from \"./auth\";\nimport {{ publish }} from \"./store\";\nexport function run({args}) {{\n{ts} }}\n"
        )
    };
    let s = if load { fixtures::loaded(g, &s) } else { s };
    let r = run(g, fixtures::path(g), &s, &fixtures::policy(g));
    match r.outcomes.as_slice() {
        [Outcome::Checked { task, .. }] => {
            eprintln!("{g:?} {name} {:?}", task.state);
            Some(task.state.clone())
        }
        [Outcome::Gap { causes, .. }] => {
            eprintln!("{g:?} {name} gap {causes:?} {:?}", r.lowered.gaps);
            None
        }
        _ => panic!("{s} {:?}", r.outcomes),
    }
}

#[test]
fn cleanup_handler_sinks() {
    let mut mismatches = vec![];
    for (body, ts, py) in [
        (
            "close",
            "try { for (const x of xs) { try { return; } finally { k(); } } } catch { SINK; }",
            "try:\n    for x in xs:\n        try:\n            return\n        finally:\n            k()\nexcept:\n    SINK",
        ),
        (
            "copy",
            "try { try { if (c) { throw v; } } finally { k(); } } catch (e) { SINK; }",
            "try:\n    try:\n        if c:\n            raise v\n    finally:\n        k()\nexcept:\n    SINK",
        ),
    ] {
        for (suffix, guarded, sink) in [
            ("pair", false, "publish(user, doc)"),
            ("wrong_resource", true, "publish(user, doc)"),
            ("open", false, "publish(doc)"),
            ("guarded", true, "publish(doc)"),
        ] {
            let row = format!("{body}_{suffix}");
            let ts_guard = if guarded {
                "requirePublisher(user, doc); "
            } else {
                ""
            };
            let py_guard = if guarded {
                "require_publisher(user, doc)\n"
            } else {
                ""
            };
            let ts = format!("{ts_guard}{}", ts.replace("SINK", sink));
            let py = format!("{py_guard}{}", py.replace("SINK", sink));
            // Correct, but `k()` runs between the check and the write.
            let want = if suffix == "guarded" {
                TaskState::Unknown(vec![UnknownCause::MayMutation])
            } else {
                TaskState::Resolved(StaticCandidate)
            };
            for g in fixtures::ALL {
                if verdict(
                    g,
                    &row,
                    &ts,
                    &py,
                    "user, doc, c, xs, v",
                    suffix == "guarded",
                ) != Some(want.clone())
                {
                    mismatches.push((row.clone(), g));
                }
            }
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:?}");
}
