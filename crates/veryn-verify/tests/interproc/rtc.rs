//! Runs-to-completion flag (A12a-RTC): a summarized helper declared
//! non-async runs its whole body during the call, so its facts hold on the
//! call's success edge. Async helpers, generators, decorated defs and
//! lambdas never get that claim. Every case runs through the cold report
//! path; the positive cases are compared with their hand-inlined twins.

use veryn_core::id::RepoPath;
use veryn_lang::universal::Grammar;
use veryn_verify::interproc::{DEFAULT_MAX_SCC_ITERS, summary_rendering};
use veryn_verify::policy;

use super::support::{
    Class, Fixture, Gap, Row, assert_ineligible, assert_loaded_twin, assert_refused,
    assert_stopped, assert_summarized, assert_twin, assert_unreached, cold, cold_scheduled, one,
    shared_rows,
};
use super::{PY_POLICY, TS_SYNC_POLICY, TSX_POLICY};

/// The flag of `symbol`'s summary in the fixture's first file. The outer
/// `None` means no summary; otherwise the summary's coverage and its
/// `runs_to_completion` field, both as rendered.
fn flag(fixture: &Fixture, symbol: &str) -> Option<(String, String)> {
    let policy = policy::parse(fixture.policy).expect("policy");
    let (file, text) = fixture.files[0];
    let rendering = summary_rendering(
        &RepoPath::new(file).unwrap(),
        text.as_bytes(),
        &policy,
        DEFAULT_MAX_SCC_ITERS,
    );
    let needle = format!("qualified_symbol: \"{symbol}\",");
    let line = rendering.lines().find(|line| line.contains(&needle))?;
    let field = |name: &str| {
        let start = line.find(&format!("{name}: ")).expect(name) + name.len() + 2;
        let rest = &line[start..];
        let end = rest.find([',', ' ']).unwrap_or(rest.len());
        rest[..end].to_owned()
    };
    Some((field("coverage"), field("runs_to_completion")))
}

fn flag_of(fixture: &Fixture, symbol: &str) -> Option<String> {
    flag(fixture, symbol).map(|(_, rtc)| rtc)
}

/// Ineligible under C9: no summary, or an Unknown one without the flag.
fn assert_no_flag(fixture: &Fixture, symbol: &str) {
    match flag(fixture, symbol) {
        None => {}
        Some((coverage, rtc)) => {
            assert_eq!(coverage, "Unknown", "{symbol} has a live summary");
            assert_eq!(rtc, "None", "{symbol} flag");
        }
    }
}

fn not_eum(fixture: &Fixture) {
    let rows = cold(fixture);
    assert!(!rows.is_empty(), "no rows");
    for row in &rows {
        assert_refused(row);
    }
}

const TS_SYNC_HELPER: Fixture = tss!(
    "function check(u, w) { requirePublisher(u, w); }\nexport function run(user, doc) { check(user, doc); publish(doc); }\n"
);
const TS_SYNC_INLINED: Fixture =
    tss!("export function run(user, doc) { requirePublisher(user, doc); publish(doc); }\n");
const PY_SYNC_HELPER: Fixture = py!(
    "def check(u, w):\n    require_publisher(u, w)\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n"
);
const PY_SYNC_INLINED: Fixture =
    py!("def run(user, doc):\n    require_publisher(user, doc)\n    publish(doc)\n");
const TS_ASYNC_HELPER: Fixture = tss!(
    "async function check(u, w) { requirePublisher(u, w); }\nexport async function run(user, doc) { check(user, doc); publish(doc); }\n"
);
const PY_ASYNC_HELPER: Fixture = py!(
    "async def check(u, w):\n    require_publisher(u, w)\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n"
);
const PY_GENERATOR_HELPER: Fixture = py!(
    "def check(u, w):\n    require_publisher(u, w)\n    yield\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n"
);
const PY_DECORATED_HELPER: Fixture = py!(
    "def wrap(f):\n    return f\n\n@wrap\ndef check(u, w):\n    require_publisher(u, w)\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n"
);

const PY_RECURSIVE_HELPER: Fixture = py!(
    "def check(u, w, n):\n    require_publisher(u, w)\n    if n:\n        check(u, w, n)\n\ndef run(user, doc):\n    check(user, doc, 1)\n    publish(doc)\n"
);
const TS_RECURSIVE_HELPER: Fixture = tss!(
    "function check(u, w, n) { requirePublisher(u, w); if (n) { check(u, w, n); } }\nexport function run(user, doc) { check(user, doc, 1); publish(doc); }\n"
);

/// Test 1: a sync TS helper called without await completes the caller's
/// proof, exactly as its inlined twin does. The last rules then stop both,
/// and with a loaded row only the call of the helper does.
#[test]
fn rtc_ts_sync_helper_unawaited_establishes() {
    assert_summarized(&TS_SYNC_HELPER, "check");
    assert_stopped(&one(&TS_SYNC_INLINED), "UnboundResource");
    assert_stopped(&one(&TS_SYNC_HELPER), "MayMutation");
    assert_twin(&TS_SYNC_HELPER, &TS_SYNC_INLINED, Gap::None);
    assert_loaded_twin(&TS_SYNC_HELPER, &TS_SYNC_INLINED);
}

/// Test 2: the Python twin of test 1.
#[test]
fn rtc_py_sync_helper_unawaited_establishes() {
    assert_summarized(&PY_SYNC_HELPER, "check");
    assert_stopped(&one(&PY_SYNC_INLINED), "UnboundResource");
    assert_stopped(&one(&PY_SYNC_HELPER), "MayMutation");
    assert_twin(&PY_SYNC_HELPER, &PY_SYNC_INLINED, Gap::None);
    assert_loaded_twin(&PY_SYNC_HELPER, &PY_SYNC_INLINED);
}

/// Test 3: the async body runs during the call, but its throw becomes a
/// rejected promise, so the caller still reaches the sink.
#[test]
fn rtc_ts_async_helper_unawaited_not_eum() {
    not_eum(&TS_ASYNC_HELPER);
}

/// Test 4: calling an `async def` without await never runs its body.
#[test]
fn rtc_py_async_helper_unawaited_not_eum() {
    not_eum(&PY_ASYNC_HELPER);
}

/// Test 5: an async arrow called without await is not EUM. The sync arrow
/// bound by `const` is summarized, but TS lowering does not bind a call of
/// a module-level `const` from inside a function to it: the call is
/// Unknown(UnsupportedConstruct) at the call site, with or without the
/// flag, so no summary reaches it.
#[test]
fn rtc_ts_async_arrow_unawaited_not_eum() {
    not_eum(&tss!(
        "const check = async (u, w) => { requirePublisher(u, w); };\nexport async function run(user, doc) { check(user, doc); publish(doc); }\n"
    ));
    let sync = tss!(
        "const check = (u, w) => { requirePublisher(u, w); };\nexport function run(user, doc) { check(user, doc); publish(doc); }\n"
    );
    assert_eq!(flag_of(&sync, "check").as_deref(), Some("Some(true)"));
    let row = one(&sync);
    assert_eq!(row.class, Class::Unknown, "sync arrow");
    assert_eq!(row.causes, ["UnsupportedConstruct".to_owned()].into());
    assert_unreached(&sync, "check");
}

/// Test 6 (control): an awaited async helper delivers on the await.
#[test]
fn rtc_ts_awaited_async_helper_delivers() {
    let fixture = tss!(
        "async function check(u, w) { requirePublisher(u, w); }\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n"
    );
    assert_summarized(&fixture, "check");
    assert_stopped(&one(&fixture), "MayMutation");
}

/// Test 7: the success-edge establish never reaches the exception edge, so
/// a sink in the handler is not EUM.
#[test]
fn rtc_sync_helper_throw_edge_not_established() {
    not_eum(&tss!(
        "function check(u, w) { requirePublisher(u, w); }\nexport function run(user, doc) { try { check(user, doc); } catch (e) { publish(doc); } }\n"
    ));
    not_eum(&py!(
        "def check(u, w):\n    require_publisher(u, w)\n\ndef run(user, doc):\n    try:\n        check(user, doc)\n    except Exception:\n        publish(doc)\n"
    ));
}

/// Test 8: a generator def never runs its body during the call (C9).
#[test]
fn rtc_py_generator_helper_stays_opaque() {
    assert_ineligible(&PY_GENERATOR_HELPER, "check");
    not_eum(&PY_GENERATOR_HELPER);
}

/// Test 9: a decorated def binds whatever the decorator returns (C9).
#[test]
fn rtc_py_decorated_helper_stays_opaque() {
    assert_ineligible(&PY_DECORATED_HELPER, "check");
    not_eum(&PY_DECORATED_HELPER);
}

/// Test 10: a lambda has no declaration flag, so it gains nothing.
#[test]
fn rtc_py_lambda_flag_none() {
    let fixture = py!(
        "check = lambda u, w: require_publisher(u, w)\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n"
    );
    not_eum(&fixture);
    assert!(
        flag_of(&fixture, "check").is_none_or(|rtc| rtc == "None"),
        "lambda flag"
    );
}

/// Test 11: a TS generator never runs its body during the call (C9).
#[test]
fn rtc_ts_generator_helper_stays_opaque() {
    let fixture = tss!(
        "function* check(u, w) { requirePublisher(u, w); }\nexport function run(user, doc) { check(user, doc); publish(doc); }\n"
    );
    assert_no_flag(&fixture, "check");
    not_eum(&fixture);
}

/// Test 12: the flag is set when a summary is built, so a sync helper that
/// calls another sync helper composes.
#[test]
fn rtc_nested_sync_helpers_compose() {
    let fixture = tss!(
        "function b(u, w) { requirePublisher(u, w); }\nfunction a(u, w) { b(u, w); }\nexport function run(user, doc) { a(user, doc); publish(doc); }\n"
    );
    assert_eq!(flag_of(&fixture, "a").as_deref(), Some("Some(true)"));
    assert_stopped(&one(&fixture), "MayMutation");
    assert_twin(&fixture, &TS_SYNC_INLINED, Gap::None);
    assert_loaded_twin(&fixture, &TS_SYNC_INLINED);
    let python = py!(
        "def b(u, w):\n    require_publisher(u, w)\n\ndef a(u, w):\n    b(u, w)\n\ndef run(user, doc):\n    a(user, doc)\n    publish(doc)\n"
    );
    assert_stopped(&one(&python), "MayMutation");
    assert_twin(&python, &PY_SYNC_INLINED, Gap::None);
    assert_loaded_twin(&python, &PY_SYNC_INLINED);
}

const JS_POLICY: &str = policy!(
    "src/docflow.js",
    "./auth",
    "requirePublisher",
    "throws",
    "./store"
);

/// Test 13: summaries stay Python-only on the shared route, so the test-1
/// shape in TSX and JavaScript keeps its pre-flag verdict there: the
/// exported `run` binds in both grammars and the unsummarized `check` call is
/// opaque.
#[test]
fn rtc_unsummarized_grammars_unchanged() {
    const BODY: &str = "import {requirePublisher} from './auth'; import {publish} from './store';\nfunction check(u, w) { requirePublisher(u, w); }\nexport function run(user, doc) { check(user, doc); publish(doc); }\n";
    let cases = [
        (
            Grammar::Tsx,
            Fixture {
                policy: TSX_POLICY,
                files: &[("src/docflow.tsx", BODY)],
            },
        ),
        (
            Grammar::Javascript,
            Fixture {
                policy: JS_POLICY,
                files: &[("src/docflow.js", BODY)],
            },
        ),
    ];
    for (grammar, fixture) in &cases {
        let grammar = *grammar;
        let rows = shared_rows(fixture, grammar);
        let expected = Row {
            entry: "run".to_owned(),
            sink: "publish#0".to_owned(),
            class: Class::Unknown,
            causes: ["OpaqueCall".to_owned()].into(),
        };
        assert_eq!(rows, vec![expected], "{grammar:?}");
    }
}

/// Test 14 (verifier half): the summary flag itself.
#[test]
fn rtc_summary_flag_values() {
    assert_eq!(
        flag_of(&TS_SYNC_HELPER, "check").as_deref(),
        Some("Some(true)")
    );
    assert_eq!(
        flag_of(&PY_SYNC_HELPER, "check").as_deref(),
        Some("Some(true)")
    );
    assert_eq!(
        flag_of(&TS_ASYNC_HELPER, "check").as_deref(),
        Some("Some(false)")
    );
    assert_eq!(
        flag_of(&PY_ASYNC_HELPER, "check").as_deref(),
        Some("Some(false)")
    );
    assert_no_flag(&PY_GENERATOR_HELPER, "check");
    assert_no_flag(&PY_DECORATED_HELPER, "check");
    // Recursive members keep no flag: their summaries come from the bounded
    // fixpoint, which does not derive one.
    assert_eq!(
        flag_of(&PY_RECURSIVE_HELPER, "check").as_deref(),
        Some("None")
    );
    assert_eq!(
        flag_of(&TS_RECURSIVE_HELPER, "check").as_deref(),
        Some("None")
    );
    // An eligible sync helper whose summary is Unknown (it may return an
    // alias of its parameter) carries no flag either.
    let unknown = [
        tss!(
            "function same(w) { return w; }\nexport function run(user, doc) { same(doc); publish(doc); }\n"
        ),
        py!("def same(w):\n    return w\n\ndef run(user, doc):\n    same(doc)\n    publish(doc)\n"),
    ];
    for fixture in &unknown {
        let summary = flag(fixture, "same");
        assert_eq!(
            summary,
            Some(("Unknown".to_owned(), "None".to_owned())),
            "Unknown summary flag"
        );
    }
}

/// Test 15: `Lowered` never leaves its worker, and the flag gives the same
/// verdict under any pool width and schedule.
#[test]
fn rtc_parallel_route_matches_sequential() {
    let sequential = cold_scheduled(&TS_SYNC_HELPER, 1, 0);
    assert_stopped(&sequential[0], "MayMutation");
    for (threads, seed) in [(2, 1), (4, 7), (8, 42)] {
        assert_eq!(cold_scheduled(&TS_SYNC_HELPER, threads, seed), sequential);
    }
}

/// Recursive helpers keep `runs_to_completion == None` (the flag is not
/// derived inside the bounded fixpoint), so a sync recursive helper called
/// without await still never delivers: the verdict is the one before the
/// flag existed, and it is not EUM.
#[test]
fn rtc_recursive_helper_flag_none() {
    for fixture in [&PY_RECURSIVE_HELPER, &TS_RECURSIVE_HELPER] {
        assert_summarized(fixture, "check");
        not_eum(fixture);
    }
}

/// D626 soundness probe: a sync helper that calls an async helper without
/// awaiting it runs to completion itself, but the async body never runs
/// (Python) or throws into a promise nobody awaits (TS), so the guard never
/// reaches the caller.
#[test]
fn rtc_py_sync_wrapper_of_async_helper_not_eum() {
    let python = py!(
        "async def g(u, w):\n    require_publisher(u, w)\n\ndef h(u, w):\n    g(u, w)\n\ndef run(user, doc):\n    h(user, doc)\n    publish(doc)\n"
    );
    let ts = tss!(
        "async function g(u, w) { requirePublisher(u, w); }\nfunction h(u, w) { g(u, w); }\nexport function run(user, doc) { h(user, doc); publish(doc); }\n"
    );
    for fixture in [&python, &ts] {
        assert_eq!(flag_of(fixture, "g").as_deref(), Some("Some(false)"));
        assert_eq!(flag_of(fixture, "h").as_deref(), Some("Some(true)"));
        not_eum(fixture);
    }
}
