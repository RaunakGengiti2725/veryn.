//! Verdicts for try/finally, catch and loop exits on the shared route.
#[allow(dead_code)]
#[path = "shared_straight/adapter.rs"]
mod adapter;
#[allow(dead_code)]
#[path = "shared_straight/fixtures.rs"]
mod fixtures;

use adapter::{Outcome, Run, run};
use fixtures::{ALL, guard_name, path, policy};
use std::collections::BTreeSet;
use std::io::Write;
use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState},
};
use veryn_lang::universal::Grammar::{self, Python, Typescript};
use veryn_verify::cold;

// Expected verdict for each publish sink, in source order:
// E = Resolved(EstablishedUnderModel), S = Resolved(StaticCandidate),
// G = a located gap whose causes are exactly {UnsupportedConstruct},
// P = Unknown with the one cause ContextUnsupported. That is the price of an `except` with a type
// on Python, see docs/limits.md. The same row with a bare `except` is a proof.
// Row fields: label, TS and TSX body, Python body, TS and TSX verdicts,
// Python verdicts. A body of None means the shape is not written in that
// language, and its verdict slice is empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum V {
    E,
    S,
    G,
    P,
}

type Row = (
    &'static str,
    Option<&'static str>,
    Option<&'static str>,
    &'static [V],
    &'static [V],
);

const ROWS: &[Row] = &[
    (
        "T1 guard_in_try",
        Some("try { requirePublisher(user, doc); } finally { cleanup(); } publish(doc);"),
        Some("try: require_publisher(user, doc)\nfinally: cleanup()\npublish(doc)"),
        &[V::E],
        &[V::E],
    ),
    (
        "T2 guard_in_finalizer",
        Some("try { work(); } finally { requirePublisher(user, doc); } publish(doc);"),
        Some("try: work()\nfinally: require_publisher(user, doc)\npublish(doc)"),
        &[V::E],
        &[V::E],
    ),
    (
        "T3 early_return",
        Some(
            "try { if (c) { return; } requirePublisher(user, doc); } finally { cleanup(); } publish(doc);",
        ),
        Some(
            "try:\n if c: return\n require_publisher(user, doc)\nfinally: cleanup()\npublish(doc)",
        ),
        &[V::E],
        &[V::E],
    ),
    (
        "T4 missing_normal",
        Some(
            "try { if (c) { requirePublisher(user, doc); } } finally { cleanup(); } publish(doc);",
        ),
        Some("try:\n if c: require_publisher(user, doc)\nfinally: cleanup()\npublish(doc)"),
        &[V::S],
        &[V::S],
    ),
    (
        "T5 sink_in_finalizer",
        Some("try { if (c) { return; } requirePublisher(user, doc); } finally { publish(doc); }"),
        Some("try:\n if c: return\n require_publisher(user, doc)\nfinally: publish(doc)"),
        &[V::S],
        &[V::S],
    ),
    (
        "T6 sink_in_finalizer_guarded_before",
        Some("requirePublisher(user, doc); try { work(); } finally { publish(doc); }"),
        Some("require_publisher(user, doc)\ntry: work()\nfinally: publish(doc)"),
        &[V::E],
        &[V::E],
    ),
    (
        "T7 break_continue_in_loop",
        Some(
            "while (c) { try { if (d) { break; } if (v) { continue; } requirePublisher(user, doc); } finally { cleanup(); } publish(doc); } publish(doc);",
        ),
        Some(
            "while c:\n try:\n  if d: break\n  if v: continue\n  require_publisher(user, doc)\n finally: cleanup()\n publish(doc)\npublish(doc)",
        ),
        &[V::E, V::S],
        &[V::E, V::S],
    ),
    (
        "T8 break_overrides_throw",
        Some(
            "while (true) { try { work(); requirePublisher(user, doc); } finally { break; } } publish(doc);",
        ),
        Some(
            "while True:\n try:\n  work()\n  require_publisher(user, doc)\n finally: break\npublish(doc)",
        ),
        &[V::S],
        &[V::S],
    ),
    (
        "T9 throw_replaces_return",
        Some(
            "try { if (c) { return; } requirePublisher(user, doc); } finally { if (d) { throw v; } } publish(doc);",
        ),
        Some(
            "try:\n if c: return\n require_publisher(user, doc)\nfinally:\n if d: raise v\npublish(doc)",
        ),
        &[V::E],
        &[V::E],
    ),
    (
        "T10 conditional_override",
        Some(
            "try { if (c) { return; } requirePublisher(user, doc); } finally { if (d) { return; } } publish(doc);",
        ),
        Some(
            "try:\n if c: return\n require_publisher(user, doc)\nfinally:\n if d: return\npublish(doc)",
        ),
        &[V::E],
        &[V::E],
    ),
    (
        "T11 nested_return_two_levels",
        Some(
            "try { try { if (c) { return; } requirePublisher(user, doc); } finally { c1(); } } finally { c2(); } publish(doc);",
        ),
        Some(
            "try:\n try:\n  if c: return\n  require_publisher(user, doc)\n finally: c1()\nfinally: c2()\npublish(doc)",
        ),
        &[V::E],
        &[V::E],
    ),
    (
        "T12 labeled_break_two_finalizers",
        Some(
            "outer: while (true) { try { while (c) { try { if (d) { break outer; } requirePublisher(user, doc); } finally { c1(); } } } finally { c2(); } } publish(doc);",
        ),
        None,
        &[V::G],
        &[],
    ),
    (
        "T13 catch_rethrows_into_finally",
        Some(
            "try { work(); } catch (e) { throw e; } finally { cleanup(); } requirePublisher(user, doc); publish(doc);",
        ),
        Some(
            "try: work()\nexcept Exception as e: raise e\nfinally: cleanup()\nrequire_publisher(user, doc)\npublish(doc)",
        ),
        &[V::E],
        &[V::P],
    ),
    (
        "T15 bare_catch_rethrows_into_finally",
        Some(
            "try { work(); } catch (e) { throw e; } finally { cleanup(); } requirePublisher(user, doc); publish(doc);",
        ),
        Some(
            "try: work()\nexcept: raise\nfinally: cleanup()\nrequire_publisher(user, doc)\npublish(doc)",
        ),
        &[V::E],
        &[V::E],
    ),
    (
        "T14 caught_guard_failure",
        Some(
            "try { work(); requirePublisher(user, doc); } catch (e) { other(); } finally { cleanup(); } publish(doc);",
        ),
        Some(
            "try:\n work()\n require_publisher(user, doc)\nexcept: other()\nfinally: cleanup()\npublish(doc)",
        ),
        &[V::S],
        &[V::S],
    ),
    (
        "X1 swallow_guard_failure_catch_finally",
        Some(
            "try { requirePublisher(user, doc); } catch (e) { } finally { cleanup(); } publish(doc);",
        ),
        Some("try: require_publisher(user, doc)\nexcept: pass\nfinally: cleanup()\npublish(doc)"),
        &[V::S],
        &[V::S],
    ),
    (
        "X2 conditional_guard_in_finalizer",
        Some("try { work(); } finally { if (c) { requirePublisher(user, doc); } } publish(doc);"),
        Some("try: work()\nfinally:\n if c: require_publisher(user, doc)\npublish(doc)"),
        &[V::S],
        &[V::S],
    ),
    (
        "X3 do_while_break_swallows",
        Some(
            "do { try { requirePublisher(user, doc); } finally { break; } } while (c); publish(doc);",
        ),
        None,
        &[V::G],
        &[],
    ),
    (
        "X4 sink_in_catch_after_guard",
        Some(
            "try { requirePublisher(user, doc); if (c) { throw v; } } catch (e) { publish(doc); } finally { cleanup(); }",
        ),
        Some(
            "try:\n require_publisher(user, doc)\n if c: raise v\nexcept: publish(doc)\nfinally: cleanup()",
        ),
        &[V::S],
        &[V::S],
    ),
    (
        "X5 guard_in_finally_sink_in_outer_catch",
        Some(
            "try { try { work(); } finally { requirePublisher(user, doc); } } catch (e) { publish(doc); }",
        ),
        Some("try:\n try: work()\n finally: require_publisher(user, doc)\nexcept: publish(doc)"),
        &[V::S],
        &[V::S],
    ),
    (
        "X6 rethrow_to_outer_swallow",
        Some(
            "try { try { requirePublisher(user, doc); } catch (e) { throw e; } finally { cleanup(); } } catch (e2) { } publish(doc);",
        ),
        Some(
            "try:\n try: require_publisher(user, doc)\n except Exception as e: raise e\n finally: cleanup()\nexcept: pass\npublish(doc)",
        ),
        &[V::S],
        &[V::S],
    ),
    (
        "X7 inner_break_guarded_sink",
        Some(
            "while (c) { try { try { requirePublisher(user, doc); } finally { if (d) { break; } } publish(doc); } finally { cleanup(); } }",
        ),
        Some(
            "while c:\n try:\n  try: require_publisher(user, doc)\n  finally:\n   if d: break\n  publish(doc)\n finally: cleanup()",
        ),
        &[V::E],
        &[V::E],
    ),
    (
        "X8 for_of_break_after_guard",
        Some("for (const x of xs) { requirePublisher(user, doc); break; } publish(doc);"),
        Some("for x in xs:\n require_publisher(user, doc)\n break\npublish(doc)"),
        &[V::S],
        &[V::S],
    ),
    (
        "X9 guard_before_for_of_close",
        Some("requirePublisher(user, doc); for (const x of xs) { break; } publish(doc);"),
        Some("require_publisher(user, doc)\nfor x in xs: break\npublish(doc)"),
        &[V::E],
        &[V::E],
    ),
    (
        "X10 python_else_guard",
        None,
        Some(
            "try: work()\nexcept: return\nelse: require_publisher(user, doc)\nfinally: cleanup()\npublish(doc)",
        ),
        &[],
        &[V::G],
    ),
    (
        "X11 python_else_no_guard",
        None,
        Some(
            "try: require_publisher(user, doc)\nexcept: pass\nelse: pass\nfinally: pass\npublish(doc)",
        ),
        &[],
        &[V::G],
    ),
    (
        "X12 python_with_may_swallow",
        None,
        Some("with cm:\n require_publisher(user, doc)\npublish(doc)"),
        &[],
        &[V::G],
    ),
    (
        "X13 finally_return_in_loop_body_sink_after",
        Some(
            "for (const x of xs) { try { requirePublisher(user, doc); } finally { continue; } } publish(doc);",
        ),
        Some("for x in xs:\n try: require_publisher(user, doc)\n finally: continue\npublish(doc)"),
        &[V::S],
        &[V::S],
    ),
    (
        "X14 while_true_continue_swallow_then_sink",
        Some(
            "while (true) { try { if (c) { publish(doc); return; } requirePublisher(user, doc); } finally { continue; } }",
        ),
        Some(
            "while True:\n try:\n  if c:\n   publish(doc)\n   return\n  require_publisher(user, doc)\n finally: continue",
        ),
        &[V::S],
        &[V::S],
    ),
    (
        "D1 dead_sink_guarded",
        Some("requirePublisher(user, doc); try { throw v; } finally { cleanup(); } publish(doc);"),
        Some("require_publisher(user, doc)\ntry: raise v\nfinally: cleanup()\npublish(doc)"),
        &[V::G],
        &[V::G],
    ),
    (
        "D2 dead_sink_unguarded",
        Some("try { throw v; } finally { cleanup(); } publish(doc);"),
        Some("try: raise v\nfinally: cleanup()\npublish(doc)"),
        &[V::G],
        &[V::G],
    ),
    (
        "D3 live_sink_conditional_throw_unguarded",
        Some("try { if (c) { throw v; } } finally { cleanup(); } publish(doc);"),
        Some("try:\n if c: raise v\nfinally: cleanup()\npublish(doc)"),
        &[V::S],
        &[V::S],
    ),
    (
        "D4 live_sink_conditional_throw_guarded",
        Some(
            "requirePublisher(user, doc); try { if (c) { throw v; } } finally { cleanup(); } publish(doc);",
        ),
        Some(
            "require_publisher(user, doc)\ntry:\n if c: raise v\nfinally: cleanup()\npublish(doc)",
        ),
        &[V::E],
        &[V::E],
    ),
    (
        "D5 break_override_live_unguarded",
        Some("while (c) { try { throw v; } finally { break; } } publish(doc);"),
        Some("while c:\n try: raise v\n finally: break\npublish(doc)"),
        &[V::S],
        &[V::S],
    ),
    (
        "D6 dead_sink_plus_live_sink",
        Some(
            "if (d) { try { throw v; } finally { cleanup(); } publish(doc); } requirePublisher(user, doc); publish(doc);",
        ),
        Some(
            "if d:\n try: raise v\n finally: cleanup()\n publish(doc)\nrequire_publisher(user, doc)\npublish(doc)",
        ),
        &[V::G, V::E],
        &[V::G, V::E],
    ),
];

const EUM: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);

/// The label prefix, for example `T3` in `T3 early_return`.
fn prefix(label: &str) -> &str {
    label.split(' ').next().unwrap()
}

/// The full source for `g`, or None when the row has no body in that language.
fn source(g: Grammar, row: &Row) -> Option<String> {
    if g == Python {
        let body = row.2?;
        Some(format!(
            "from docflow.auth import require_publisher\nfrom docflow.store import publish\ndef run(user, doc, c, d, xs, v, cm):\n    {}\n",
            body.replace('\n', "\n    ")
        ))
    } else {
        let body = row.1?;
        Some(format!(
            "import {{ requirePublisher }} from \"./auth\";\nimport {{ publish }} from \"./store\";\nexport function run(user, doc, c, d, xs, v, cm) {{ {body} }}\n"
        ))
    }
}

fn expected(g: Grammar, row: &Row) -> &'static [V] {
    if g == Python { row.4 } else { row.3 }
}

fn exec(g: Grammar, src: &str) -> Run {
    run(g, path(g), src, &policy(g))
}

fn is_eum(o: &Outcome) -> bool {
    matches!(o, Outcome::Checked { task, .. } if task.state == EUM)
}

fn summary(r: &Run) -> String {
    let kinds = r
        .outcomes
        .iter()
        .map(|o| match o {
            Outcome::Checked { task, .. } => {
                let log = task.ledger.evidence_log().collect::<Vec<_>>();
                let causes = log
                    .iter()
                    .map(|e| format!("{:?}", e.body().unknown_causes))
                    .collect::<Vec<_>>()
                    .join(",");
                format!("Checked state={:?} causes=[{causes}]", task.state)
            }
            other => format!("{other:?}"),
        })
        .collect::<Vec<_>>()
        .join("; ");
    format!("{kinds} callee0={:?}", r.callee(0))
}

/// Checks every outcome of `r` against `want`. The false-proof check runs
/// first, over every outcome, including any outcome beyond `want`.
fn check(label: &str, g: Grammar, r: &Run, want: &[V]) {
    for (i, o) in r.outcomes.iter().enumerate() {
        if want.get(i) != Some(&V::E) {
            assert!(!is_eum(o), "FALSE PROOF {label} {g:?}");
        }
    }
    assert_eq!(r.outcomes.len(), want.len(), "{label} {g:?} outcome count");
    for (i, (o, v)) in r.outcomes.iter().zip(want).enumerate() {
        let at = format!("{label} {g:?} outcome {i}");
        match v {
            V::E | V::S => {
                let Outcome::Checked { task, .. } = o else {
                    panic!("{at}: expected Checked, got {o:?}");
                };
                let class = if *v == V::E {
                    ResolvedClass::EstablishedUnderModel
                } else {
                    ResolvedClass::StaticCandidate
                };
                assert_eq!(task.state, TaskState::Resolved(class), "{at}");
                let log = task.ledger.evidence_log().collect::<Vec<_>>();
                assert_eq!(log.len(), 1, "{at}: evidence entries");
                let body = log[0].body();
                assert!(body.unknown_causes.is_empty(), "{at}: unknown causes");
                if *v == V::E {
                    assert!(body.path_witness.is_none(), "{at}: path witness");
                    assert_eq!(body.fact_origins.len(), 1, "{at}: fact origins");
                } else {
                    assert!(body.path_witness.is_some(), "{at}: path witness");
                    assert!(body.fact_origins.is_empty(), "{at}: fact origins");
                }
            }
            V::P => {
                let Outcome::Checked { task, .. } = o else {
                    panic!("{at}: expected Checked, got {o:?}");
                };
                let price = TaskState::Unknown(vec![UnknownCause::ContextUnsupported]);
                assert_eq!(task.state, price, "{at}");
            }
            V::G => {
                let Outcome::Gap { site, causes } = o else {
                    panic!("{at}: expected Gap, got {o:?}");
                };
                assert_eq!(
                    causes,
                    &BTreeSet::from([UnknownCause::UnsupportedConstruct]),
                    "{at}: causes"
                );
                assert_eq!(site.callee_hint(), "publish", "{at}: gap callee");
            }
        }
    }
}

/// Runs and checks every row whose label starts with `lead`, in all grammars.
fn table(test: &str, lead: char, count: usize) {
    let rows = ROWS
        .iter()
        .filter(|row| row.0.starts_with(lead))
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), count, "{test}: row count");
    for row in rows {
        for g in ALL {
            let Some(src) = source(g, row) else {
                continue;
            };
            let r = exec(g, &src);
            writeln!(
                std::io::stdout().lock(),
                "{g:?} {test} {} {}",
                row.0,
                summary(&r)
            )
            .unwrap();
            check(row.0, g, &r, expected(g, row));
        }
    }
}

#[test]
fn finally_u1h_table() {
    table("finally_u1h_table", 'T', 15);
}

#[test]
fn finally_adversarial_table() {
    table("finally_adversarial_table", 'X', 14);
}

/// A sink after `try { throw v; } finally { cleanup(); }` is statically dead
/// and gives a located gap, never a proof. The live controls keep their
/// normal verdicts.
#[test]
fn finally_dead_sink_table() {
    table("finally_dead_sink_table", 'D', 6);
}

#[test]
fn finally_table_integrity() {
    let mut gaps = BTreeSet::new();
    for row in ROWS {
        if row.3.contains(&V::G) {
            gaps.insert((prefix(row.0), "Typescript"));
            gaps.insert((prefix(row.0), "Tsx"));
        }
        if row.4.contains(&V::G) {
            gaps.insert((prefix(row.0), "Python"));
        }
    }
    let mut want = BTreeSet::from([
        ("T12", "Typescript"),
        ("T12", "Tsx"),
        ("X3", "Typescript"),
        ("X3", "Tsx"),
        ("X10", "Python"),
        ("X11", "Python"),
        ("X12", "Python"),
    ]);
    for d in ["D1", "D2", "D6"] {
        for g in ["Typescript", "Tsx", "Python"] {
            want.insert((d, g));
        }
    }
    assert_eq!(want.len(), 16);
    assert_eq!(gaps, want);

    let no_ts = ROWS
        .iter()
        .filter(|row| row.1.is_none())
        .map(|row| prefix(row.0))
        .collect::<BTreeSet<_>>();
    assert_eq!(no_ts, BTreeSet::from(["X10", "X11", "X12"]));
    let no_py = ROWS
        .iter()
        .filter(|row| row.2.is_none())
        .map(|row| prefix(row.0))
        .collect::<BTreeSet<_>>();
    assert_eq!(no_py, BTreeSet::from(["T12", "X3"]));
    for row in ROWS {
        assert_eq!(row.1.is_none(), row.3.is_empty(), "{}", row.0);
        assert_eq!(row.2.is_none(), row.4.is_empty(), "{}", row.0);
    }

    let labels = ROWS.iter().map(|row| row.0).collect::<BTreeSet<_>>();
    assert_eq!(labels.len(), ROWS.len());
    let prefixes = ROWS.iter().map(|row| prefix(row.0)).collect::<Vec<_>>();
    let unique = prefixes.iter().copied().collect::<BTreeSet<_>>();
    assert_eq!(unique.len(), prefixes.len());
    let mut all = BTreeSet::new();
    for (lead, n) in [("T", 15), ("X", 14), ("D", 6)] {
        for i in 1..=n {
            all.insert(format!("{lead}{i}"));
        }
    }
    assert_eq!(all.len(), 35);
    assert_eq!(
        unique
            .iter()
            .map(|p| p.to_string())
            .collect::<BTreeSet<_>>(),
        all
    );
}

/// A statically dead call keeps no IR site. One character per call with the
/// name, in source order: `S` for a kept site, `N` for none.
#[test]
fn finally_dead_sink_sites() {
    let want = [
        ("D1", ["N", "S", "S"]),
        ("D2", ["N", "", "S"]),
        ("D3", ["S", "", "S"]),
        ("D4", ["S", "S", "S"]),
        ("D5", ["S", "", ""]),
        ("D6", ["NS", "S", "S"]),
    ];
    let rows = ROWS
        .iter()
        .filter(|row| row.0.starts_with('D'))
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), want.len());
    for (row, (label, sites)) in rows.into_iter().zip(want) {
        assert_eq!(prefix(row.0), label);
        for g in ALL {
            let src = source(g, row).expect("dead sink rows exist in every grammar");
            let r = exec(g, &src);
            let kept = |name: &str| {
                r.calls_named(name)
                    .into_iter()
                    .map(|i| {
                        if r.lowered.sites[i].is_some() {
                            'S'
                        } else {
                            'N'
                        }
                    })
                    .collect::<String>()
            };
            let got = [kept("publish"), kept(guard_name(g)), kept("cleanup")];
            writeln!(
                std::io::stdout().lock(),
                "{g:?} finally_dead_sink_sites {} {got:?}",
                row.0
            )
            .unwrap();
            assert_eq!(got, sites, "{} {g:?}", row.0);
        }
    }
}

#[test]
fn finally_repeatable() {
    for row in ROWS {
        for g in ALL {
            let Some(src) = source(g, row) else {
                continue;
            };
            let a = exec(g, &src);
            let b = exec(g, &src);
            assert_eq!(a.outcomes, b.outcomes, "{} {g:?}", row.0);
        }
    }
}

fn oxc(text: &str) -> veryn_core::report::Report {
    let snapshot = Snapshot::new(
        [(
            RepoPath::new(path(Typescript)).unwrap(),
            FileEntry::new(text, Language::TypeScript),
        )]
        .into(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), policy(Typescript)),
    );
    cold::analyze(&snapshot).unwrap()
}

/// A comparison report with the Oxc route on identical TypeScript bytes. The
/// Oxc route ends any `try` that has a `finally` at an exception-handling
/// unknown, so its states are printed and never pinned or compared. The only
/// assertion is that it never proves a row the shared table does not prove.
#[test]
fn finally_oxc_report() {
    let mut false_proofs = Vec::new();
    for row in ROWS {
        let Some(src) = source(Typescript, row) else {
            continue;
        };
        let shared = exec(Typescript, &src);
        let report = oxc(&src);
        let states = report
            .obligations
            .iter()
            .map(|f| format!("{:?}", f.task.state))
            .collect::<Vec<_>>()
            .join("; ");
        writeln!(
            std::io::stdout().lock(),
            "oxc {} {states} | shared {}",
            row.0,
            summary(&shared)
        )
        .unwrap();
        let proves = report.obligations.iter().any(|f| f.task.state == EUM);
        if proves && !row.3.contains(&V::E) {
            writeln!(std::io::stdout().lock(), "OXC FALSE PROOF {}", row.0).unwrap();
            false_proofs.push(row.0);
        }
    }
    assert!(false_proofs.is_empty(), "OXC FALSE PROOF {false_proofs:?}");
}
