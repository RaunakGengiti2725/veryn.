//! Recursive helpers (A12b): the bounded fixpoint over a strongly connected
//! component of the call graph, run through the cold report path.
//!
//! TypeScript cases are the multi-member cases. Python mutual recursion
//! never forms a component (the earlier definition calls a name not yet
//! bound, so it has no IR), and Python helpers never deliver facts (G5-e),
//! so Python cases are self-recursive and never EUM. Programs use `n` and
//! `n.next` for the base case and the step, because arithmetic and
//! comparisons make a helper's IR partial and the helper ineligible.

use std::collections::BTreeSet;
use std::path::PathBuf;

use proptest::prelude::*;
use veryn_core::canon::to_compact_document;
use veryn_core::id::{RepoPath, SemanticKey};
use veryn_core::snapshot::{PolicySource, Snapshot};
use veryn_lang::universal::Grammar;
use veryn_verify::interproc::{
    DEFAULT_MAX_SCC_ITERS, callgraph, summary_census, summary_rendering,
};
use veryn_verify::{bind::shared, cold, policy};

use super::support::{
    self, Class, Fixture, Row, assert_refused, assert_stopped, cold_scheduled, one, report_bytes,
    summary_of,
};
use super::{PY_POLICY, TS_POLICY};

fn not_eum(rows: &[Row]) {
    assert!(!rows.is_empty(), "no obligation");
    for row in rows {
        assert_refused(row);
    }
}

/// Summary status of every helper of the fixture's first file, computed
/// once (`summary_of` reruns the whole census per symbol).
fn census_all(fixture: &Fixture) -> std::collections::BTreeMap<String, Option<bool>> {
    let parsed = policy::parse(fixture.policy).unwrap();
    let (file, text) = fixture.files[0];
    summary_census(
        &RepoPath::new(file).unwrap(),
        text.as_bytes(),
        &parsed,
        false,
    )
}

/// The rendered summary line of helper `symbol`.
fn summary_line<'a>(rendering: &'a str, symbol: &str) -> &'a str {
    let needle = format!("\"{symbol}\"");
    let mut lines = rendering.lines().filter(|l| l.contains(&needle));
    let line = lines
        .next()
        .unwrap_or_else(|| panic!("no {symbol}: {rendering}"));
    assert!(lines.next().is_none(), "{symbol} twice: {rendering}");
    line
}

fn rendering(fixture: &Fixture, bound: u32) -> String {
    let parsed = policy::parse(fixture.policy).unwrap();
    let (file, text) = fixture.files[0];
    summary_rendering(
        &RepoPath::new(file).unwrap(),
        text.as_bytes(),
        &parsed,
        bound,
    )
}

/// The shared-route report of a one-file Python fixture under `bound`.
fn python_report(fixture: &Fixture, bound: u32) -> veryn_core::report::Report {
    let [(file, text)] = fixture.files else {
        panic!("one file")
    };
    let configuration = Snapshot::new(
        Default::default(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), fixture.policy),
    );
    let mut inputs = cold::analyze(&configuration).unwrap().inputs;
    inputs.bounds.max_scc_iters = bound;
    let parsed = policy::parse(fixture.policy).unwrap();
    let path = RepoPath::new(file).unwrap();
    shared::report(Grammar::Python, &path, text.as_bytes(), &parsed, inputs).unwrap()
}

fn causes_of(report: &veryn_core::report::Report) -> Vec<BTreeSet<String>> {
    report
        .obligations
        .iter()
        .map(|f| match &f.task.state {
            veryn_core::task::TaskState::Unknown(causes) => {
                causes.iter().map(|c| format!("{c:?}")).collect()
            }
            other => BTreeSet::from([format!("{other:?}")]),
        })
        .collect()
}

// ---------------------------------------------------------------- test 1

fn fixture4_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/interproc/fixture4")
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn fixture4(lang: &str, version: u32) -> Fixture {
    let dir = fixture4_dir().join(lang).join(format!("v{version}"));
    let file = format!("docflow.{lang}");
    let policy = std::fs::read_to_string(dir.join("policy.toml")).unwrap();
    let text = std::fs::read_to_string(dir.join(&file)).unwrap();
    let files: &'static [(&'static str, &'static str)] =
        Box::leak(Box::new([(leak(format!("src/{file}")), leak(text))]));
    Fixture {
        policy: leak(policy),
        files,
    }
}

fn fixture4_report(lang: &str, fixture: &Fixture) -> String {
    match lang {
        "py" => to_compact_document(&python_report(fixture, DEFAULT_MAX_SCC_ITERS)),
        _ => String::from_utf8(report_bytes(fixture, None)).unwrap(),
    }
}

/// Spec fixture 4: v1 is the chain run → B → C with the sink in C, v2 adds
/// the back edge C → run (one component {run, B, C} in TypeScript), v3
/// removes B → C and the only sink in the cycle (the component splits).
/// Helper sinks are not lifted to the entry yet, so the sink in C is its
/// own obligation. Set VERYN_BLESS_SCC=1 to rewrite the goldens.
#[test]
fn scc_fixture4_goldens() {
    let bless = std::env::var("VERYN_BLESS_SCC").as_deref() == Ok("1");
    let golden = fixture4_dir().join("golden");
    let unlifted = |causes: &[&str]| {
        vec![Row {
            entry: "C".into(),
            sink: "publish#0".into(),
            class: Class::Unknown,
            causes: causes.iter().map(|c| c.to_string()).collect(),
        }]
    };
    let mut mismatched = Vec::new();
    for lang in ["ts", "py"] {
        for version in 1..=3 {
            let fixture = fixture4(lang, version);
            let rows = support::cold(&fixture);
            match version {
                // Python v2: `C` calls `run` before `run` is defined, so the
                // call has no IR and the row also carries UnsupportedConstruct.
                2 if lang == "py" => assert_eq!(
                    rows,
                    unlifted(&["InterproceduralNotSupported", "UnsupportedConstruct"]),
                    "py v2"
                ),
                // v1 has no recursion, so in TypeScript C's sink lifts
                // through the chain run -> B -> C. The hand-inlined twin is
                // `await requirePublisher(u, w); publish(w);`. Every fact of
                // the proof is there, the calls of the helpers stop it, and
                // C's own row is dropped (B is its only caller).
                1 if lang == "ts" => assert_eq!(
                    rows,
                    [Row {
                        entry: "run".into(),
                        sink: "publish#0".into(),
                        class: Class::Unknown,
                        causes: ["MayMutation".to_owned()].into(),
                    }],
                    "ts v1"
                ),
                // Python: B calls C before C is defined, so that call is not
                // a local call and nothing lifts. The row stays Unknown.
                1 => assert_eq!(rows, unlifted(&["InterproceduralNotSupported"]), "py v1"),
                // v2 is recursive through run, so nothing lifts.
                2 => assert_eq!(
                    rows,
                    unlifted(&["InterproceduralNotSupported"]),
                    "{lang} v{version}"
                ),
                _ => assert!(rows.is_empty(), "{lang} v3 deleted sink: {rows:?}"),
            }
            let report = fixture4_report(lang, &fixture);
            let summaries = rendering(&fixture, DEFAULT_MAX_SCC_ITERS);
            assert_eq!(report, fixture4_report(lang, &fixture), "{lang} v{version}");
            assert!(!summaries.contains("BudgetExceeded"), "{summaries}");
            for (ext, bytes) in [("report.json", &report), ("summaries.txt", &summaries)] {
                let path = golden.join(format!("{lang}-v{version}.{ext}"));
                if bless {
                    std::fs::write(&path, bytes).unwrap();
                } else if std::fs::read_to_string(&path).ok().as_ref() != Some(bytes) {
                    mismatched.push(path.display().to_string());
                }
            }
        }
    }
    assert!(mismatched.is_empty(), "golden mismatch: {mismatched:?}");
    // v2 merges {run, B, C} into one component: every member is summarized
    // by the fixpoint, none is Unknown.
    let v2 = fixture4("ts", 2);
    for symbol in ["run", "B", "C"] {
        assert_eq!(summary_of(&v2, symbol), Some(false), "{symbol}");
    }
}

// ---------------------------------------------------------------- test 2

#[test]
fn scc_mutual_recursion_guard_on_every_path() {
    let ts = ts!(
        "async function f(u, w, n) { await requirePublisher(u, w); if (n) { await g(u, w, n); } }\nasync function g(u, w, n) { await f(u, w, n.next); }\nexport async function run(user, doc, n) { await f(user, doc, n); publish(doc); }\n"
    );
    assert_eq!(summary_of(&ts, "f"), Some(false));
    assert_eq!(summary_of(&ts, "g"), Some(false));
    assert_stopped(&one(&ts), "MayMutation");
    // Python: `f` calls `g` before `g` is bound, so no component forms and
    // the call stays opaque.
    let py = py!(
        "def f(u, w, n):\n    require_publisher(u, w)\n    if n:\n        g(u, w, n)\n\ndef g(u, w, n):\n    f(u, w, n.next)\n\ndef run(user, doc, n):\n    f(user, doc, n)\n    publish(doc)\n"
    );
    let row = one(&py);
    assert_eq!(row.class, Class::Unknown, "{row:?}");
    assert!(row.causes.contains("OpaqueCall"), "{row:?}");
}

// ---------------------------------------------------------------- test 3

/// The guard is only on the base path; the recursive path establishes it
/// through the cycle. Needs the bottom start (kills mS1).
#[test]
fn scc_recursive_establishment_through_cycle() {
    let ts = ts!(
        "async function f(u, w, n) { if (n) { await f(u, w, n.next); } else { await requirePublisher(u, w); } }\nexport async function run(user, doc, n) { await f(user, doc, n); publish(doc); }\n"
    );
    assert_eq!(summary_of(&ts, "f"), Some(false));
    assert_stopped(&one(&ts), "MayMutation");
    let py = py!(
        "def f(u, w, n):\n    if n:\n        f(u, w, n.next)\n    else:\n        require_publisher(u, w)\n\ndef run(user, doc, n):\n    f(user, doc, n)\n    publish(doc)\n"
    );
    assert_eq!(summary_of(&py, "f"), Some(false));
    not_eum(&support::cold(&py));
}

// ---------------------------------------------------------------- test 4

/// A write to the guarded resource on a cycle path ({g, f2}) defeats the
/// fact; the same program without the write has it. Helper sinks are not
/// lifted, so the sink is in the caller.
#[test]
fn scc_cycle_kill_before_sink() {
    let killed = ts!(
        "async function f(u, w, n, x) { await requirePublisher(u, w); await g(u, w, n, x); }\nasync function g(u, w, n, x) { if (n) { w.tenantId = x; await f2(u, w, n.next, x); } }\nasync function f2(u, w, n, x) { await g(u, w, n, x); }\nexport async function run(user, doc, n, x) { await f(user, doc, n, x); publish(doc); }\n"
    );
    let control = ts!(
        "async function f(u, w, n, x) { await requirePublisher(u, w); await g(u, w, n, x); }\nasync function g(u, w, n, x) { if (n) { await f2(u, w, n.next, x); } }\nasync function f2(u, w, n, x) { await g(u, w, n, x); }\nexport async function run(user, doc, n, x) { await f(user, doc, n, x); publish(doc); }\n"
    );
    assert_eq!(summary_of(&control, "g"), Some(false));
    assert_stopped(&one(&control), "MayMutation");
    not_eum(&support::cold(&killed));
}

// ---------------------------------------------------------------- test 5

#[test]
fn scc_guard_missing_on_one_cycle_path() {
    let ts = ts!(
        "async function f(u, w, n) { await g(u, w, n); }\nasync function g(u, w, n) { if (n) { await requirePublisher(u, w); await f(u, w, n.next); } }\nexport async function run(user, doc, n) { await f(user, doc, n); publish(doc); }\n"
    );
    assert_eq!(summary_of(&ts, "g"), Some(false));
    not_eum(&support::cold(&ts));
}

// ---------------------------------------------------------------- test 6

/// A ring of `len` helpers h0 → h1 → … → h{len-1} → h0. Only h0 has a base
/// path, so a normal exit becomes reachable one member per iteration,
/// backwards around the ring: the ring needs about `len` iterations.
/// `sink_at` puts a sink inside that member; `write_at_base` makes the base
/// path write a field of the resource.
fn ring(len: usize, sink_at: Option<usize>, write_at_base: bool) -> Fixture {
    let mut src =
        String::from("import {requirePublisher} from './auth'; import {publish} from './store';\n");
    for i in 0..len {
        let next = (i + 1) % len;
        let sink = if sink_at == Some(i) {
            "publish(w); "
        } else {
            ""
        };
        if i == 0 {
            let write = if write_at_base {
                " else { w.tenantId = n; }"
            } else {
                ""
            };
            src.push_str(&format!(
                "async function h0(u, w, n) {{ {sink}if (n) {{ await h{next}(u, w, n.next); }}{write} }}\n"
            ));
        } else {
            src.push_str(&format!(
                "async function h{i}(u, w, n) {{ {sink}await h{next}(u, w, n); }}\n"
            ));
        }
    }
    src.push_str(
        "export async function run(user, doc, n) { await requirePublisher(user, doc); await h1(user, doc, n); publish(doc); }\n",
    );
    Fixture {
        policy: TS_POLICY,
        files: Box::leak(Box::new([("src/docflow.ts", leak(src))])),
    }
}

/// (a) A 70-member ring needs more than the default 64 iterations: every
/// member is Unknown(BudgetExceeded), the caller's obligation carries
/// BudgetExceeded, and the in-ring sink still has its obligation. A
/// 40-member ring converges. (b) A two-member component that needs three
/// iterations is BudgetExceeded at bound 2 and converges at bound 3; a
/// Python self-recursive helper that needs two is BudgetExceeded at bound 1.
#[test]
fn scc_budget_exceeded_is_unknown() {
    let big = ring(70, Some(5), false);
    let census = census_all(&big);
    for i in 0..70 {
        assert_eq!(census.get(&format!("h{i}")), Some(&Some(true)), "h{i}");
    }
    let rows = support::cold(&big);
    not_eum(&rows);
    let caller = rows.iter().find(|r| r.entry == "run").expect("caller row");
    assert_eq!(caller.class, Class::Unknown);
    assert!(caller.causes.contains("BudgetExceeded"), "{caller:?}");
    assert!(
        rows.iter()
            .any(|r| r.entry == "h5" && r.sink == "publish#0"),
        "in-ring sink dropped: {rows:?}"
    );
    let small = ring(40, None, false);
    let census = census_all(&small);
    for i in 0..40 {
        assert_eq!(census.get(&format!("h{i}")), Some(&Some(false)), "h{i}");
    }
    assert_stopped(&one(&small), "MayMutation");

    let pair = ts!(
        "async function f(u, w, n) { await requirePublisher(u, w); if (n) { await g(u, w, n); } }\nasync function g(u, w, n) { await f(u, w, n.next); }\nexport async function run(user, doc, n) { await f(user, doc, n); publish(doc); }\n"
    );
    let at2 = rendering(&pair, 2);
    for symbol in ["f", "g"] {
        let line = summary_line(&at2, symbol);
        assert!(line.contains("coverage: Unknown"), "{line}");
        assert!(line.contains("unknown_causes: {BudgetExceeded}"), "{line}");
    }
    let run = summary_line(&at2, "run");
    assert!(!run.contains("coverage: Unknown"), "{run}");
    assert!(!rendering(&pair, 3).contains("BudgetExceeded"));

    let py = py!(
        "def f(u, w, n):\n    if n:\n        f(u, w, n.next)\n    else:\n        require_publisher(u, w)\n\ndef run(user, doc, n):\n    f(user, doc, n)\n    publish(doc)\n"
    );
    let at1 = causes_of(&python_report(&py, 1));
    assert_eq!(at1.len(), 1);
    assert!(at1[0].contains("BudgetExceeded"), "{at1:?}");
    let converged = causes_of(&python_report(&py, DEFAULT_MAX_SCC_ITERS));
    assert!(!converged[0].contains("BudgetExceeded"), "{converged:?}");
}

// ---------------------------------------------------------------- test 7

/// At the budget, the iterate of h1 has not yet seen the write on h0's base
/// path, so publishing it would let the caller's guard survive the call
/// (EUM). The published summary is Unknown(BudgetExceeded). Kills mS2.
#[test]
fn scc_budget_never_publishes_partial() {
    let big = ring(70, None, true);
    let row = one(&big);
    assert_eq!(row.class, Class::Unknown, "{row:?}");
    assert!(row.causes.contains("BudgetExceeded"), "{row:?}");
    // The converged twin keeps the write and is not EUM either.
    not_eum(&support::cold(&ring(40, None, true)));
}

// ---------------------------------------------------------------- test 8

#[test]
fn scc_self_recursion_may_throw() {
    let ts = ts!(
        "async function h(n) { if (n) { await h(n.next); } }\nexport async function run(user, doc, n, other) { await requirePublisher(user, doc); try { await h(n); } catch (e) { doc = other; } publish(doc); }\n"
    );
    assert_eq!(summary_of(&ts, "h"), Some(false));
    not_eum(&support::cold(&ts));
}

// ---------------------------------------------------------------- test 9

/// A recursive helper with no reachable normal exit publishes the same empty
/// establishes as a helper that always throws. Kills mS7.
#[test]
fn scc_no_normal_exit_matches_always_throw() {
    let pairs = [
        (
            ts!(
                "async function loop(u, w) { await requirePublisher(u, w); await loop(u, w); }\nexport async function run(user, doc) { try { await loop(user, doc); } catch (e) {} publish(doc); }\n"
            ),
            ts!(
                "async function boom(u, w) { await requirePublisher(u, w); throw new Error(); }\nexport async function run(user, doc) { try { await boom(user, doc); } catch (e) {} publish(doc); }\n"
            ),
        ),
        (
            ts!(
                "async function loop(u, w) { await requirePublisher(u, w); await loop(u, w); }\nexport async function run(user, doc) { await loop(user, doc); publish(doc); }\n"
            ),
            ts!(
                "async function boom(u, w) { await requirePublisher(u, w); throw new Error(); }\nexport async function run(user, doc) { await boom(user, doc); publish(doc); }\n"
            ),
        ),
    ];
    for (looping, throwing) in &pairs {
        assert_eq!(summary_of(looping, "loop"), Some(false));
        let (l, t) = (one(looping), one(throwing));
        assert_eq!((&l.class, &l.causes), (&t.class, &t.causes), "{l:?} {t:?}");
        assert_refused(&l);
    }
}

// --------------------------------------------------------------- test 10

fn node(i: usize) -> SemanticKey {
    SemanticKey::new(RepoPath::new("a.ts").unwrap(), format!("n{i:02}"), 0).unwrap()
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, rng_seed: proptest::test_runner::RngSeed::Fixed(0xA12B), ..ProptestConfig::default() })]
    #[test]
    fn scc_tarjan_matches_reference(n in 1usize..=40, raw in proptest::collection::vec((0usize..40, 0usize..40), 0..120)) {
        let nodes: BTreeSet<SemanticKey> = (0..n).map(node).collect();
        let mut edges: std::collections::BTreeMap<SemanticKey, BTreeSet<SemanticKey>> = Default::default();
        let mut adj = vec![vec![false; n]; n];
        for (a, b) in raw {
            let (a, b) = (a % n, b % n);
            edges.entry(node(a)).or_default().insert(node(b));
            adj[a][b] = true;
        }
        // Reference: reflexive-transitive closure, then mutual reachability.
        let mut reach = adj.clone();
        for (i, row) in reach.iter_mut().enumerate() {
            row[i] = true;
        }
        for k in 0..n {
            for i in 0..n {
                if reach[i][k] {
                    for j in 0..n {
                        if reach[k][j] {
                            reach[i][j] = true;
                        }
                    }
                }
            }
        }
        let out = callgraph::components(&nodes, &edges);
        let index = |key: &SemanticKey| (0..n).find(|&i| node(i) == *key).unwrap();
        let mut seen = BTreeSet::new();
        let mut position = vec![0; n];
        for (c, component) in out.iter().enumerate() {
            for key in component {
                prop_assert!(seen.insert(key.clone()));
                position[index(key)] = c;
            }
            for a in component {
                for b in component {
                    prop_assert!(reach[index(a)][index(b)]);
                }
            }
        }
        prop_assert_eq!(seen.len(), n);
        for i in 0..n {
            for j in 0..n {
                if reach[i][j] && reach[j][i] {
                    prop_assert_eq!(position[i], position[j]);
                }
                // Callees first: an edge never points to a later component.
                if adj[i][j] {
                    prop_assert!(position[j] <= position[i]);
                }
            }
        }
    }
}

// --------------------------------------------------------------- test 11

/// Two cold runs, one and four workers, reversed declaration order (which
/// reverses the members of each component as lowered) give identical rows,
/// report bytes and summary rendering.
#[test]
fn scc_order_and_run_independence() {
    let forward = ts!(
        "async function f(u, w, n) { await requirePublisher(u, w); if (n) { await g(u, w, n); } }\nasync function g(u, w, n) { await f(u, w, n.next); }\nasync function h(n) { if (n) { await h(n.next); } }\nexport async function run(user, doc, n) { await f(user, doc, n); await h(n); publish(doc); }\n"
    );
    let reversed = ts!(
        "export async function run(user, doc, n) { await f(user, doc, n); await h(n); publish(doc); }\nasync function h(n) { if (n) { await h(n.next); } }\nasync function g(u, w, n) { await f(u, w, n.next); }\nasync function f(u, w, n) { await requirePublisher(u, w); if (n) { await g(u, w, n); } }\n"
    );
    let bytes = report_bytes(&forward, None);
    assert_eq!(bytes, report_bytes(&forward, None));
    assert_eq!(bytes, report_bytes(&forward, Some((1, 0))));
    assert_eq!(bytes, report_bytes(&forward, Some((4, 7))));
    assert_eq!(cold_scheduled(&forward, 4, 3), support::cold(&forward));
    assert_eq!(support::cold(&forward), support::cold(&reversed));
    assert_eq!(rendering(&forward, 64), rendering(&forward, 64));
    assert_eq!(rendering(&forward, 64), rendering(&reversed, 64));
    assert_stopped(&one(&forward), "MayMutation");
    let ring_a = rendering(&ring(30, None, true), 64);
    assert_eq!(ring_a, rendering(&ring(30, None, true), 64));
}

// --------------------------------------------------------------- D590 (4)

/// `g` never returns normally (its last statement calls itself), so its
/// iterate stays vacuous until convergence; the published summary is the
/// empty establishes set of a helper that always throws, never the vacuous
/// marker. A caller that calls `g` and then reaches its sink is therefore
/// not EUM. Kills mS8 (publishing the marker would make the sink after the
/// call dead and vacuously established).
#[test]
fn scc_vacuous_member_publishes_empty() {
    let ts = ts!(
        "async function f(u, w, n) { if (n) { await g(u, w, n.next); } }\nasync function g(u, w, n) { await requirePublisher(u, w); await f(u, w, n); await g(u, w, n); }\nexport async function run(user, doc, n) { await g(user, doc, n); publish(doc); }\n"
    );
    let census = census_all(&ts);
    assert_eq!(census.get("f"), Some(&Some(false)));
    assert_eq!(census.get("g"), Some(&Some(false)));
    let rendered = rendering(&ts, DEFAULT_MAX_SCC_ITERS);
    let line = summary_line(&rendered, "g");
    assert!(line.contains("coverage: Complete"), "{line}");
    assert!(line.contains("establishes_on_normal_exit: {}"), "{line}");
    not_eum(&support::cold(&ts));
}

/// The only normal path of `f` avoids `g`, which establishes the guard and
/// then never returns normally. A caller that swallows `f`'s exception and
/// reaches the sink has no guard on that path: not EUM. The unwind edge
/// after a vacuous call keeps the failure flow.
#[test]
fn scc_vacuous_path_caught_is_not_eum() {
    let ts = ts!(
        "async function f(u, w, n) { if (n) { await g(u, w, n); } }\nasync function g(u, w, n) { await requirePublisher(u, w); await f(u, w, n.next); await g(u, w, n); }\nexport async function run(user, doc, n) { try { await f(user, doc, n); } catch (e) {} publish(doc); }\n"
    );
    let census = census_all(&ts);
    assert_eq!(census.get("f"), Some(&Some(false)));
    assert_eq!(census.get("g"), Some(&Some(false)));
    not_eum(&support::cold(&ts));
}

// --------------------------------------------------------------- D593 (c)

/// The unguarded twin of `summary_complete_helper_guard_survives_nested_recursion`:
/// `check` only calls the never-returning `rec`. The caller's sink is not
/// EUM on the summary side or the inlined side, in both languages. Kills
/// mS9 (treating a callee with no normal exit as a dead continuation in
/// the caller would make the sink vacuously established).
#[test]
fn scc_nested_recursion_without_guard_is_not_eum() {
    let cases = [
        (
            ts!(
                "async function rec(u, w) { await rec(u, w); }\nasync function check(u, w) { await rec(u, w); }\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n"
            ),
            ts!(
                "async function rec(u, w) { await rec(u, w); }\nexport async function run(user, doc) { await rec(user, doc); publish(doc); }\n"
            ),
        ),
        (
            py!(
                "def rec(u, w):\n    rec(u, w)\n\ndef check(u, w):\n    rec(u, w)\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n"
            ),
            py!(
                "def rec(u, w):\n    rec(u, w)\n\ndef run(user, doc):\n    rec(user, doc)\n    publish(doc)\n"
            ),
        ),
    ];
    for (summary, inlined) in &cases {
        assert_eq!(summary_of(summary, "rec"), Some(false));
        assert_eq!(summary_of(summary, "check"), Some(false));
        not_eum(&support::cold(summary));
        not_eum(&support::cold(inlined));
    }
    // A sink after a merge: one branch awaits the guard, the other only
    // calls `check`. An unreachable sink is never EUM by itself, so the
    // straight-line cases above cannot show a dead continuation; here a
    // dead `check` branch would leave only the guarded branch at the merge.
    let merged = [
        ts!(
            "async function rec(u, w) { await rec(u, w); }\nasync function check(u, w) { await rec(u, w); }\nexport async function run(user, doc, n) { if (n) { await requirePublisher(user, doc); } else { await check(user, doc); } publish(doc); }\n"
        ),
        ts!(
            "async function rec(u, w) { await rec(u, w); }\nexport async function run(user, doc, n) { if (n) { await requirePublisher(user, doc); } else { await rec(user, doc); } publish(doc); }\n"
        ),
        py!(
            "def rec(u, w):\n    rec(u, w)\n\ndef check(u, w):\n    rec(u, w)\n\ndef run(user, doc, n):\n    if n:\n        require_publisher(user, doc)\n    else:\n        check(user, doc)\n    publish(doc)\n"
        ),
        py!(
            "def rec(u, w):\n    rec(u, w)\n\ndef run(user, doc, n):\n    if n:\n        require_publisher(user, doc)\n    else:\n        rec(user, doc)\n    publish(doc)\n"
        ),
    ];
    for fixture in &merged {
        not_eum(&support::cold(fixture));
    }
}
