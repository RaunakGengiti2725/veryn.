//! Interprocedural summaries (A12a-1): every case runs through the cold
//! report path and is compared with its hand-inlined twin.
#[path = "interproc/support.rs"]
mod support;

use support::{
    Class, Fixture, Gap, Row, assert_ineligible, assert_loaded_twin, assert_refused,
    assert_stopped, assert_summarized, assert_twin, loaded, one, shared_rows, summary_of,
};
use veryn_lang::universal::Grammar;

macro_rules! policy {
    ($file:literal, $auth:literal, $guard:literal, $kind:literal, $store:literal) => {
        concat!(
            "schema_version = 0\n[[entrypoint]]\nmatch = { file = \"",
            $file,
            "\", export = \"run\" }\nprincipal = \"param:0\"\n[[guard]]\ncallee = { import = \"",
            $auth,
            "\", name = \"",
            $guard,
            "\" }\nkind = \"",
            $kind,
            "\"\nestablishes = { pred = \"Publisher\", args = [\"arg:0\", \"arg:1\"] }\n",
            "[[implies]]\nfrom = \"Publisher(p,r)\"\nto = \"Allowed(p,'publish',r)\"\n",
            "[[sink]]\ncallee = { import = \"",
            $store,
            "\", name = \"publish\" }\naction = \"publish\"\nresource = \"arg:0\"\n"
        )
    };
}
const TS_POLICY: &str = policy!(
    "src/docflow.ts",
    "./auth",
    "requirePublisher",
    "async_throws",
    "./store"
);
const PY_POLICY: &str = policy!(
    "src/docflow.py",
    "docflow.auth",
    "require_publisher",
    "throws",
    "docflow.store"
);

macro_rules! ts {
    ($body:literal) => {
        Fixture {
            policy: TS_POLICY,
            files: &[(
                "src/docflow.ts",
                concat!(
                    "import {requirePublisher} from './auth'; import {publish} from './store';\n",
                    $body
                ),
            )],
        }
    };
}
macro_rules! py {
    ($body:literal) => {
        Fixture {
            policy: PY_POLICY,
            files: &[(
                "src/docflow.py",
                concat!("from docflow.auth import require_publisher\nfrom docflow.store import publish\n", $body),
            )],
        }
    };
}

#[test]
fn summary_helper_guard_establishes_for_caller() {
    let cases = [
        (
            ts!(
                "async function check(u, w) { await requirePublisher(u, w); }\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n"
            ),
            ts!(
                "export async function run(user, doc) { await requirePublisher(user, doc); publish(doc); }\n"
            ),
        ),
        (
            py!(
                "def check(u, w):\n    require_publisher(u, w)\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n"
            ),
            py!("def run(user, doc):\n    require_publisher(user, doc)\n    publish(doc)\n"),
        ),
    ];
    // The Python helper is declared synchronous, so it runs to completion
    // during the call and delivers on the call's success edge (G5-e closed).
    for ((summary, inlined), cause) in cases.iter().zip(["MayMutation", "UnboundResource"]) {
        assert_stopped(&one(inlined), cause);
        assert_stopped(&one(summary), "MayMutation");
        assert_twin(summary, inlined, Gap::None);
        assert_loaded_twin(summary, inlined);
    }
}

const TS_SYNC_POLICY: &str = policy!(
    "src/docflow.ts",
    "./auth",
    "requirePublisher",
    "throws",
    "./store"
);

macro_rules! tss {
    ($body:literal) => {
        Fixture {
            policy: TS_SYNC_POLICY,
            files: &[(
                "src/docflow.ts",
                concat!(
                    "import {requirePublisher} from './auth'; import {publish} from './store';\n",
                    $body
                ),
            )],
        }
    };
}

const TSX_POLICY: &str = policy!(
    "src/docflow.tsx",
    "./auth",
    "requirePublisher",
    "throws",
    "./store"
);

macro_rules! tsx {
    ($body:literal) => {
        Fixture {
            policy: TSX_POLICY,
            files: &[(
                "src/docflow.tsx",
                concat!(
                    "import {requirePublisher} from './auth'; import {publish} from './store';\n",
                    $body
                ),
            )],
        }
    };
}

/// The loaded form proves nothing by itself: without the check, and with a
/// check of another loaded row, no language has a proof.
#[test]
fn summary_loaded_row_still_needs_its_check() {
    let unchecked = [
        ts!("export async function run(user, doc) { publish(doc); }\n"),
        tss!("export function run(user, doc) { publish(doc); }\n"),
        py!("def run(user, doc):\n    publish(doc)\n"),
    ];
    for fixture in &unchecked {
        assert_refused(&one(&loaded(fixture)));
    }
    let other = [
        ts!(
            "export async function run(user, doc, o) { const x = await loadDoc(o); await requirePublisher(user, x); publish(doc); }\n"
        ),
        tss!(
            "export function run(user, doc, o) { const x = loadDoc(o); requirePublisher(user, x); publish(doc); }\n"
        ),
        py!(
            "def run(user, doc, o):\n    x = loadDoc(o)\n    require_publisher(user, x)\n    publish(doc)\n"
        ),
    ];
    for fixture in &other {
        assert_refused(&one(&loaded(fixture)));
    }
    for body in [
        tsx!("export function run(user, doc) { publish(doc); }\n"),
        tsx!(
            "export function run(user, doc, o) { const x = loadDoc(o); requirePublisher(user, x); publish(doc); }\n"
        ),
    ] {
        let rows = shared_rows(&loaded(&body), Grammar::Tsx);
        assert_eq!(rows.len(), 1, "{rows:#?}");
        assert_refused(&rows[0]);
    }
}

#[test]
fn summary_always_throwing_helper_establishes_nothing() {
    let cases = [
        (
            ts!(
                "async function boom(u, w) { await requirePublisher(u, w); throw new Error('x'); }\nexport async function run(user, doc) { try { await boom(user, doc); } catch (e) {} publish(doc); }\n"
            ),
            ts!(
                "export async function run(user, doc) { try { await requirePublisher(user, doc); throw new Error('x'); } catch (e) {} publish(doc); }\n"
            ),
        ),
        (
            py!(
                "def boom(u, w):\n    require_publisher(u, w)\n    raise ValueError()\n\ndef run(user, doc):\n    try:\n        boom(user, doc)\n    except Exception:\n        pass\n    publish(doc)\n"
            ),
            py!(
                "def run(user, doc):\n    try:\n        require_publisher(user, doc)\n        raise ValueError()\n    except Exception:\n        pass\n    publish(doc)\n"
            ),
        ),
    ];
    for (summary, inlined) in &cases {
        let row = one(summary);
        assert_refused(&row);
        assert_refused(&one(inlined));
        assert_twin(summary, inlined, Gap::PartialEstablishment);
    }
}

/// Asserts the twin rule and that neither side is a proof or a proof that only
/// the last rules stop, also with a loaded row, where the correct inlined code
/// proves.
fn not_eum(cases: &[(Fixture, Fixture)], gaps: [Gap; 2]) {
    assert_eq!(cases.len(), 2, "one TypeScript and one Python case");
    for ((summary, inlined), gap) in cases.iter().zip(gaps) {
        let twin = support::cold(inlined);
        for row in support::cold(summary).iter().chain(&twin) {
            assert_refused(row);
        }
        assert_twin(summary, inlined, gap);
        for fixture in [summary, inlined] {
            for row in &support::cold(&loaded(fixture)) {
                assert_refused(row);
            }
        }
    }
}

#[test]
fn summary_helper_guard_wrong_principal() {
    not_eum(
        &[
            (
                ts!(
                    "async function check(u, w) { await requirePublisher(u, w); }\nexport async function run(user, doc, other) { await check(other, doc); publish(doc); }\n"
                ),
                ts!(
                    "export async function run(user, doc, other) { await requirePublisher(other, doc); publish(doc); }\n"
                ),
            ),
            (
                py!(
                    "def check(u, w):\n    require_publisher(u, w)\n\ndef run(user, doc, other):\n    check(other, doc)\n    publish(doc)\n"
                ),
                py!(
                    "def run(user, doc, other):\n    require_publisher(other, doc)\n    publish(doc)\n"
                ),
            ),
        ],
        [Gap::None, Gap::None],
    );
}

#[test]
fn summary_helper_guard_swapped_args() {
    not_eum(
        &[
            (
                ts!(
                    "async function check(w, u) { await requirePublisher(u, w); }\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n"
                ),
                ts!(
                    "export async function run(user, doc) { await requirePublisher(doc, user); publish(doc); }\n"
                ),
            ),
            (
                py!(
                    "def check(w, u):\n    require_publisher(u, w)\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n"
                ),
                py!("def run(user, doc):\n    require_publisher(doc, user)\n    publish(doc)\n"),
            ),
        ],
        [Gap::None, Gap::None],
    );
}

#[test]
fn summary_helper_mutation_kills_fact() {
    not_eum(
        &[
            (
                ts!(
                    "function touch(w) { w.tenantId = 1; }\nexport async function run(user, doc) { await requirePublisher(user, doc); touch(doc); publish(doc); }\n"
                ),
                ts!(
                    "export async function run(user, doc) { await requirePublisher(user, doc); doc.tenantId = 1; publish(doc); }\n"
                ),
            ),
            (
                py!(
                    "def touch(w):\n    w.tenant_id = 1\n\ndef run(user, doc):\n    require_publisher(user, doc)\n    touch(doc)\n    publish(doc)\n"
                ),
                py!(
                    "def run(user, doc):\n    require_publisher(user, doc)\n    doc.tenant_id = 1\n    publish(doc)\n"
                ),
            ),
        ],
        [Gap::None, Gap::None],
    );
}

#[test]
fn summary_helper_escape_then_opaque() {
    let cases = [
        (
            ts!(
                "import {refresh} from './other';\nconst cache = {};\nfunction keep(w) { cache.w = w; }\nexport async function run(user, doc) { await requirePublisher(user, doc); keep(doc); refresh(); publish(doc); }\n"
            ),
            ts!(
                "import {refresh} from './other';\nconst cache = {};\nexport async function run(user, doc) { await requirePublisher(user, doc); cache.w = doc; refresh(); publish(doc); }\n"
            ),
        ),
        (
            py!(
                "from docflow.other import refresh\nCACHE = {}\n\ndef keep(w):\n    CACHE['w'] = w\n\ndef run(user, doc):\n    require_publisher(user, doc)\n    keep(doc)\n    refresh()\n    publish(doc)\n"
            ),
            py!(
                "from docflow.other import refresh\nCACHE = {}\n\ndef run(user, doc):\n    require_publisher(user, doc)\n    CACHE['w'] = doc\n    refresh()\n    publish(doc)\n"
            ),
        ),
    ];
    // Both helpers store into module state, which lowers Partial.
    assert_ineligible(&cases[0].0, "keep");
    assert_ineligible(&cases[1].0, "keep");
    not_eum(&cases, [Gap::IneligibleHelperOpaque, Gap::None]);
}

#[test]
fn summary_unawaited_async_helper() {
    let f = ts!(
        "async function check(u, w) { await requirePublisher(u, w); }\nexport async function run(user, doc) { check(user, doc); publish(doc); }\n"
    );
    assert_refused(&one(&f));
}

#[test]
fn summary_swallowed_helper_guard() {
    not_eum(
        &[
            (
                ts!(
                    "async function check(u, w) { await requirePublisher(u, w); }\nexport async function run(user, doc) { try { await check(user, doc); } catch (e) {} publish(doc); }\n"
                ),
                ts!(
                    "export async function run(user, doc) { try { await requirePublisher(user, doc); } catch (e) {} publish(doc); }\n"
                ),
            ),
            (
                py!(
                    "def check(u, w):\n    require_publisher(u, w)\n\ndef run(user, doc):\n    try:\n        check(user, doc)\n    except Exception:\n        pass\n    publish(doc)\n"
                ),
                py!(
                    "def run(user, doc):\n    try:\n        require_publisher(user, doc)\n    except Exception:\n        pass\n    publish(doc)\n"
                ),
            ),
        ],
        [Gap::PartialEstablishment, Gap::PartialEstablishment],
    );
}

#[test]
fn summary_helper_catches_guard_failure() {
    let cases = [
        (
            ts!(
                "async function check(u, w) { try { await requirePublisher(u, w); } catch (e) {} }\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n"
            ),
            ts!(
                "export async function run(user, doc) { try { await requirePublisher(user, doc); } catch (e) {} publish(doc); }\n"
            ),
        ),
        (
            py!(
                "def check(u, w):\n    try:\n        require_publisher(u, w)\n    except Exception:\n        pass\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n"
            ),
            py!(
                "def run(user, doc):\n    try:\n        require_publisher(user, doc)\n    except Exception:\n        pass\n    publish(doc)\n"
            ),
        ),
    ];
    assert_summarized(&cases[0].0, "check");
    assert_ineligible(&cases[1].0, "check");
    not_eum(
        &cases,
        [Gap::PartialEstablishment, Gap::IneligibleHelperOpaque],
    );
}

#[test]
fn summary_partial_helper_guard() {
    not_eum(
        &[
            (
                ts!(
                    "async function check(u, w, f) { if (f) { await requirePublisher(u, w); } }\nexport async function run(user, doc, flag) { await check(user, doc, flag); publish(doc); }\n"
                ),
                ts!(
                    "export async function run(user, doc, flag) { if (flag) { await requirePublisher(user, doc); } publish(doc); }\n"
                ),
            ),
            (
                py!(
                    "def check(u, w, f):\n    if f:\n        require_publisher(u, w)\n\ndef run(user, doc, flag):\n    check(user, doc, flag)\n    publish(doc)\n"
                ),
                py!(
                    "def run(user, doc, flag):\n    if flag:\n        require_publisher(user, doc)\n    publish(doc)\n"
                ),
            ),
        ],
        [Gap::PartialEstablishment, Gap::PartialEstablishment],
    );
}

#[test]
fn summary_helper_opaque_call() {
    not_eum(
        &[
            (
                ts!(
                    "import {refresh} from './other';\nfunction check(w) { refresh(); }\nexport async function run(user, doc) { check(doc); publish(doc); }\n"
                ),
                ts!(
                    "import {refresh} from './other';\nexport async function run(user, doc) { refresh(); publish(doc); }\n"
                ),
            ),
            (
                py!(
                    "from docflow.other import refresh\n\ndef check(w):\n    refresh()\n\ndef run(user, doc):\n    check(doc)\n    publish(doc)\n"
                ),
                py!(
                    "from docflow.other import refresh\n\ndef run(user, doc):\n    refresh()\n    publish(doc)\n"
                ),
            ),
        ],
        [Gap::None, Gap::None],
    );
}

#[test]
fn summary_unknown_helper_makes_caller_unknown() {
    let cases = [
        (
            ts!(
                "async function check(u, w) { try { await requirePublisher(u, w); } catch (e) {} finally {} }\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n"
            ),
            ts!(
                "export async function run(user, doc) { try { await requirePublisher(user, doc); } catch (e) {} finally {} publish(doc); }\n"
            ),
        ),
        (
            py!(
                "def check(u, w):\n    try:\n        require_publisher(u, w)\n    finally:\n        pass\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n"
            ),
            py!(
                "def run(user, doc):\n    try:\n        require_publisher(user, doc)\n    finally:\n        pass\n    publish(doc)\n"
            ),
        ),
    ];
    // Both helpers have partial IR (try/finally), so neither is summarized
    // and each call stays an opaque call (C9). In TypeScript the inlined
    // twin is Unknown too. In Python the inlined twin has the fact; the
    // summary side stays Unknown(OpaqueCall), a precision loss, never a
    // false EstablishedUnderModel.
    let (ts_case, py_case) = (&cases[0], &cases[1]);
    assert_ineligible(&ts_case.0, "check");
    assert_ineligible(&py_case.0, "check");
    let (s, i) = (one(&ts_case.0), one(&ts_case.1));
    assert_eq!(
        (&s.class, &i.class),
        (&Class::Unknown, &Class::Unknown),
        "{s:?} {i:?}"
    );
    assert_refused(&s);
    assert_refused(&i);
    assert_twin(&ts_case.0, &ts_case.1, Gap::IneligibleHelperOpaque);
    let (s, i) = (one(&py_case.0), one(&py_case.1));
    assert_eq!(s.class, Class::Unknown);
    assert_stopped(&i, "MayMutation");
    assert_eq!(s.causes.into_iter().collect::<Vec<_>>(), ["OpaqueCall"]);
}

/// The guard is only inside a recursive helper that never returns
/// normally. The converged summary is Complete with empty establishes, so
/// the summary side is Unknown; the inlined twin awaits the guard in the
/// caller itself, and the helper (no writes, no escapes) clobbers nothing,
/// so the twin has the whole proof, which only the call of the helper stops.
/// That proof does not come from a vacuous exit: the vacuous iterate is never
/// published and the caller's normal continuation stays live. Each twin
/// without its caller guard is refused.
#[test]
fn summary_recursive_helper_guard_only_in_callee_is_unknown() {
    let cases = [
        // Self recursion; the twin inlines one unrolling.
        (
            ts!(
                "async function check(u, w) { await requirePublisher(u, w); await check(u, w); }\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n"
            ),
            ts!(
                "async function check(u, w) { await requirePublisher(u, w); await check(u, w); }\nexport async function run(user, doc) { await requirePublisher(user, doc); await check(user, doc); publish(doc); }\n"
            ),
        ),
        // A two-function cycle.
        (
            ts!(
                "async function a(u, w) { await requirePublisher(u, w); await b(u, w); }\nasync function b(u, w) { await a(u, w); }\nexport async function run(user, doc) { await a(user, doc); publish(doc); }\n"
            ),
            ts!(
                "async function a(u, w) { await requirePublisher(u, w); await b(u, w); }\nasync function b(u, w) { await a(u, w); }\nexport async function run(user, doc) { await requirePublisher(user, doc); await b(user, doc); publish(doc); }\n"
            ),
        ),
        (
            py!(
                "def check(u, w):\n    require_publisher(u, w)\n    check(u, w)\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n"
            ),
            py!(
                "def check(u, w):\n    require_publisher(u, w)\n    check(u, w)\n\ndef run(user, doc):\n    require_publisher(user, doc)\n    check(user, doc)\n    publish(doc)\n"
            ),
        ),
        (
            py!(
                "def a(u, w):\n    require_publisher(u, w)\n    b(u, w)\n\ndef b(u, w):\n    a(u, w)\n\ndef run(user, doc):\n    a(user, doc)\n    publish(doc)\n"
            ),
            py!(
                "def a(u, w):\n    require_publisher(u, w)\n    b(u, w)\n\ndef b(u, w):\n    a(u, w)\n\ndef run(user, doc):\n    require_publisher(user, doc)\n    b(user, doc)\n    publish(doc)\n"
            ),
        ),
    ];
    // Rows 1 to 3: the summary side is Unknown(InterproceduralNotSupported)
    // and the inlined twin has the whole proof, which only the call of the
    // helper after the guard stops.
    for (summary, inlined) in &cases[..3] {
        let (s, i) = (one(summary), one(inlined));
        assert_eq!(s.class, Class::Unknown, "{s:?}");
        assert_eq!(
            s.causes.iter().map(String::as_str).collect::<Vec<_>>(),
            ["InterproceduralNotSupported"],
            "{s:?}"
        );
        assert_stopped(&i, "MayMutation");
        assert_twin(summary, inlined, Gap::SyncHelperNotDelivered);
    }
    // Paired negatives: the inlined twins without the caller guard.
    let unguarded = [
        ts!(
            "async function check(u, w) { await requirePublisher(u, w); await check(u, w); }\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n"
        ),
        ts!(
            "async function a(u, w) { await requirePublisher(u, w); await b(u, w); }\nasync function b(u, w) { await a(u, w); }\nexport async function run(user, doc) { await b(user, doc); publish(doc); }\n"
        ),
        py!(
            "def check(u, w):\n    require_publisher(u, w)\n    check(u, w)\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n"
        ),
    ];
    for fixture in &unguarded {
        let row = one(fixture);
        assert_refused(&row);
    }
    // Row 4: the Python two-function cycle never forms: `a` calls `b`
    // before `b` is defined, which leaves `a` without IR, so the call to
    // `a` stays an opaque call.
    let (s, i) = (one(&cases[3].0), one(&cases[3].1));
    assert_eq!(
        (&s.class, &i.class),
        (&Class::Unknown, &Class::Unknown),
        "{s:?} {i:?}"
    );
    assert!(s.causes.contains("OpaqueCall"), "{s:?}");
    assert_refused(&i);
}

#[test]
fn summary_caller_reassign_after_helper() {
    not_eum(
        &[
            (
                ts!(
                    "import {load} from './other';\nasync function check(u, w) { await requirePublisher(u, w); }\nexport async function run(user, doc) { await check(user, doc); doc = load(); publish(doc); }\n"
                ),
                ts!(
                    "import {load} from './other';\nexport async function run(user, doc) { await requirePublisher(user, doc); doc = load(); publish(doc); }\n"
                ),
            ),
            (
                py!(
                    "from docflow.other import load\n\ndef check(u, w):\n    require_publisher(u, w)\n\ndef run(user, doc):\n    check(user, doc)\n    doc = load()\n    publish(doc)\n"
                ),
                py!(
                    "from docflow.other import load\n\ndef run(user, doc):\n    require_publisher(user, doc)\n    doc = load()\n    publish(doc)\n"
                ),
            ),
        ],
        [Gap::None, Gap::None],
    );
}

#[test]
fn summary_helper_passes_param_to_opaque() {
    not_eum(
        &[
            (
                ts!(
                    "import {refresh} from './other';\nfunction check(w) { refresh(w); }\nexport async function run(user, doc) { check(doc); publish(doc); }\n"
                ),
                ts!(
                    "import {refresh} from './other';\nexport async function run(user, doc) { refresh(doc); publish(doc); }\n"
                ),
            ),
            (
                py!(
                    "from docflow.other import refresh\n\ndef check(w):\n    refresh(w)\n\ndef run(user, doc):\n    check(doc)\n    publish(doc)\n"
                ),
                py!(
                    "from docflow.other import refresh\n\ndef run(user, doc):\n    refresh(doc)\n    publish(doc)\n"
                ),
            ),
        ],
        [Gap::None, Gap::None],
    );
}

const TS_TWO: &str = concat!(
    policy!(
        "src/docflow.ts",
        "./auth",
        "requirePublisher",
        "async_throws",
        "./store"
    ),
    "[[entrypoint]]\nmatch = { file = \"src/docflow.ts\", export = \"run2\" }\nprincipal = \"param:0\"\n"
);
const PY_TWO: &str = concat!(
    policy!(
        "src/docflow.py",
        "docflow.auth",
        "require_publisher",
        "throws",
        "docflow.store"
    ),
    "[[entrypoint]]\nmatch = { file = \"src/docflow.py\", export = \"run2\" }\nprincipal = \"param:0\"\n"
);

#[test]
fn summary_one_summary_two_callers() {
    let cases = [
        (
            Fixture {
                policy: TS_TWO,
                files: &[(
                    "src/docflow.ts",
                    "import {requirePublisher} from './auth'; import {publish} from './store';\nasync function check(u, w) { await requirePublisher(u, w); }\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\nexport async function run2(user, doc, other) { await check(other, doc); publish(doc); }\n",
                )],
            },
            Fixture {
                policy: TS_TWO,
                files: &[(
                    "src/docflow.ts",
                    "import {requirePublisher} from './auth'; import {publish} from './store';\nexport async function run(user, doc) { await requirePublisher(user, doc); publish(doc); }\nexport async function run2(user, doc, other) { await requirePublisher(other, doc); publish(doc); }\n",
                )],
            },
        ),
        (
            Fixture {
                policy: PY_TWO,
                files: &[(
                    "src/docflow.py",
                    "from docflow.auth import require_publisher\nfrom docflow.store import publish\n\ndef check(u, w):\n    require_publisher(u, w)\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n\ndef run2(user, doc, other):\n    check(other, doc)\n    publish(doc)\n",
                )],
            },
            Fixture {
                policy: PY_TWO,
                files: &[(
                    "src/docflow.py",
                    "from docflow.auth import require_publisher\nfrom docflow.store import publish\n\ndef run(user, doc):\n    require_publisher(user, doc)\n    publish(doc)\n\ndef run2(user, doc, other):\n    require_publisher(other, doc)\n    publish(doc)\n",
                )],
            },
        ),
    ];
    for ((summary, inlined), cause) in cases.iter().zip(["MayMutation", "UnboundResource"]) {
        for (fixture, cause) in [(inlined, cause), (summary, "MayMutation")] {
            let rows = support::cold(fixture);
            let [run, run2] = rows.as_slice() else {
                panic!("expected two rows, got {rows:#?}")
            };
            assert_eq!((run.entry.as_str(), run2.entry.as_str()), ("run", "run2"));
            assert_stopped(run, cause);
            assert_eq!(run2.class, Class::StaticCandidate, "{run2:?}");
        }
        assert_twin(summary, inlined, Gap::None);
    }
}

// Fixture 6: the entry file is byte-identical; only the re-export binding changes.
const F6_ENTRY: &str = "import {check} from './checks'; import {publish} from './store';\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n";
const F6_POLICY: &str = policy!(
    "src/docflow.ts",
    "./auth",
    "requirePublisher",
    "async_throws",
    "./store"
);

/// Fixture 6 with same-file summaries only: both bindings of the imported
/// `check` stay opaque, so the entry file's verdict cannot flip on a
/// re-export it does not see.
#[test]
fn summary_fixture6_imported_helpers_stay_opaque() {
    let v1 = Fixture {
        policy: F6_POLICY,
        files: &[
            ("src/docflow.ts", F6_ENTRY),
            (
                "src/checks.ts",
                "export {guarded as check} from './impl';\n",
            ),
            (
                "src/impl.ts",
                "import {requirePublisher} from './auth';\nasync function ping(u, w) {}\nexport async function guarded(u, w) { await requirePublisher(u, w); }\nexport async function pure(u, w) { await ping(u, w); }\n",
            ),
        ],
    };
    let v2 = Fixture {
        policy: F6_POLICY,
        files: &[
            ("src/docflow.ts", F6_ENTRY),
            ("src/checks.ts", "export {pure as check} from './impl';\n"),
            (
                "src/impl.ts",
                "import {requirePublisher} from './auth';\nasync function ping(u, w) {}\nexport async function guarded(u, w) { await requirePublisher(u, w); }\nexport async function pure(u, w) { await ping(u, w); }\n",
            ),
        ],
    };
    for fixture in [&v1, &v2] {
        let row = one(fixture);
        assert_eq!(
            (row.class, row.causes.into_iter().collect::<Vec<_>>()),
            opaque()
        );
    }
}

#[test]
fn summary_py_cross_file_helper_is_unknown() {
    let f = py!(
        "from docflow.checks import check\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n"
    );
    let row = one(&f);
    assert_eq!(
        (row.class, row.causes.into_iter().collect::<Vec<_>>()),
        (Class::Unknown, vec!["OpaqueCall".to_owned()])
    );
}

#[test]
fn summary_determinism() {
    let fixtures = [
        Fixture {
            policy: F6_POLICY,
            files: &[
                ("src/docflow.ts", F6_ENTRY),
                (
                    "src/checks.ts",
                    "export {guarded as check} from './impl';\n",
                ),
                (
                    "src/impl.ts",
                    "import {requirePublisher} from './auth';\nexport async function guarded(u, w) { await requirePublisher(u, w); }\n",
                ),
            ],
        },
        ts!(
            "async function a(u, w) { await requirePublisher(u, w); }\nasync function b(u, w) { await a(u, w); }\nexport async function run(user, doc) { await b(user, doc); publish(doc); }\n"
        ),
    ];
    for f in &fixtures {
        let first = support::report_bytes(f, None);
        let rows = support::cold(f);
        for threads in [1, 2, 4] {
            for seed in 0..4 {
                assert_eq!(first, support::report_bytes(f, Some((threads, seed))));
                assert_eq!(rows, support::cold_scheduled(f, threads, seed));
            }
        }
    }
}

/// A helper with no escaped values of its own still clobbers the
/// caller's escaped heap when it makes an opaque call. Kills mI19.
#[test]
fn summary_caller_escaped_fact_helper_opaque_clobbers() {
    let cases = [
        (
            ts!(
                "import {refresh} from './other';\nfunction helper() { refresh(); }\nexport async function run(user, doc) { const d = {v: doc}; await requirePublisher(user, d); doc.k = d; helper(); publish(d); }\n"
            ),
            ts!(
                "import {refresh} from './other';\nexport async function run(user, doc) { const d = {v: doc}; await requirePublisher(user, d); doc.k = d; refresh(); publish(d); }\n"
            ),
        ),
        (
            py!(
                "from docflow.other import leak, refresh\n\ndef helper():\n    refresh()\n\ndef run(user, doc):\n    leak(doc)\n    require_publisher(user, doc)\n    helper()\n    publish(doc)\n"
            ),
            py!(
                "from docflow.other import leak, refresh\n\ndef run(user, doc):\n    leak(doc)\n    require_publisher(user, doc)\n    refresh()\n    publish(doc)\n"
            ),
        ),
    ];
    // Control: the same caller with an empty helper keeps the fact, so the
    // TypeScript case above discriminates. The call of the helper alone then
    // stops the proof. In Python the row is given away after the write, which
    // does not matter.
    let controls = [
        ts!(
            "import {refresh} from './other';\nfunction helper() { }\nexport async function run(user, doc) { const o = {}; const d = {v: 1}; await requirePublisher(user, d); o.k = d; helper(); publish(d); }\n"
        ),
        py!(
            "from docflow.other import leak\n\ndef helper():\n    pass\n\ndef run(user, doc):\n    require_publisher(user, doc)\n    helper()\n    publish(doc)\n    leak(doc)\n"
        ),
    ];
    for control in &controls {
        assert_summarized(control, "helper");
        assert_stopped(&one(control), "MayMutation");
    }
    let leaked_before = py!(
        "from docflow.other import leak\n\ndef helper():\n    pass\n\ndef run(user, doc):\n    leak(doc)\n    require_publisher(user, doc)\n    helper()\n    publish(doc)\n"
    );
    assert_summarized(&leaked_before, "helper");
    // Given away before the check. This row does not tell the two apart any
    // more: the call of the empty helper stops the proof with the same cause.
    assert_stopped(&one(&leaked_before), "MayMutation");
    // The same caller with an opaque call, in the helper and in place: only
    // that call takes the proof away.
    let opaque = [
        ts!(
            "import {refresh} from './other';\nfunction helper() { refresh(); }\nexport async function run(user, doc) { const o = {}; const d = {v: 1}; await requirePublisher(user, d); o.k = d; helper(); publish(d); }\n"
        ),
        ts!(
            "import {refresh} from './other';\nfunction helper() { }\nexport async function run(user, doc) { const o = {}; const d = {v: 1}; await requirePublisher(user, d); o.k = d; refresh(); publish(d); }\n"
        ),
    ];
    for case in &opaque {
        assert_summarized(case, "helper");
        assert_refused(&one(case));
    }
    // A write to a parameter may change the principal, so here even the empty
    // helper leaves no proof.
    let written = ts!(
        "import {refresh} from './other';\nfunction helper() { }\nexport async function run(user, doc) { const d = {v: doc}; await requirePublisher(user, d); doc.k = d; helper(); publish(d); }\n"
    );
    assert_summarized(&written, "helper");
    let row = one(&written);
    assert_eq!(row.class, Class::Unknown, "{row:?}");
    assert_eq!(row.causes, ["DynamicCall".to_owned()].into(), "{row:?}");
    for (summary, _) in &cases {
        assert_summarized(summary, "helper");
    }
    not_eum(&cases, [Gap::None, Gap::None]);
}

/// Complete-IR variants of the cases whose first helper is ineligible:
/// each helper here gets a summary. The guard in `check` survives its call
/// of the never-returning recursive `rec`.
#[test]
fn summary_complete_helper_guard_survives_nested_recursion() {
    let cases = [
        (
            ts!(
                "async function rec(u, w) { await rec(u, w); }\nasync function check(u, w) { await requirePublisher(u, w); await rec(u, w); }\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n"
            ),
            ts!(
                "async function rec(u, w) { await rec(u, w); }\nexport async function run(user, doc) { await requirePublisher(user, doc); await rec(user, doc); publish(doc); }\n"
            ),
        ),
        (
            py!(
                "def rec(u, w):\n    rec(u, w)\n\ndef check(u, w):\n    require_publisher(u, w)\n    rec(u, w)\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n"
            ),
            py!(
                "def rec(u, w):\n    rec(u, w)\n\ndef run(user, doc):\n    require_publisher(user, doc)\n    rec(user, doc)\n    publish(doc)\n"
            ),
        ),
    ];
    let (ts, py) = (&cases[0], &cases[1]);
    for (summary, _) in &cases {
        // Both helpers are summarized: `rec` converges to an empty summary
        // that may throw and writes nothing.
        assert_summarized(summary, "check");
        assert_eq!(summary_of(summary, "rec"), Some(false));
    }
    // TypeScript: `check` itself awaits the guard before calling `rec`, and
    // `rec` clobbers nothing, so the guard survives on `check`'s normal exit
    // exactly as it does in the inlined twin. The normal continuation is
    // live (a vacuous iterate is never published), so this is not a
    // vacuous establishment; the unguarded negative is
    // `scc_nested_recursion_without_guard_is_not_eum`.
    // The calls of the helpers stop the proof on both sides.
    assert_stopped(&one(&ts.0), "MayMutation");
    assert_stopped(&one(&ts.1), "MayMutation");
    assert_twin(&ts.0, &ts.1, Gap::None);
    // Python: `check` calls the guard in its own body, then the recursive
    // `rec` (whose flag stays None). `check` is declared synchronous and is
    // not recursive, so it runs to completion during the call and delivers
    // its own guard on the call's success edge, like the inlined twin.
    assert_stopped(&one(&py.0), "MayMutation");
    assert_stopped(&one(&py.1), "MayMutation");
    assert_twin(&py.0, &py.1, Gap::None);
}

#[test]
fn summary_complete_helper_escape_then_opaque() {
    let cases = [
        (
            ts!(
                "import {leak, refresh} from './other';\nfunction keep(w) { leak(w); }\nexport async function run(user, doc) { await requirePublisher(user, doc); keep(doc); refresh(); publish(doc); }\n"
            ),
            ts!(
                "import {leak, refresh} from './other';\nexport async function run(user, doc) { await requirePublisher(user, doc); leak(doc); refresh(); publish(doc); }\n"
            ),
        ),
        (
            py!(
                "from docflow.other import leak, refresh\n\ndef keep(w):\n    leak(w)\n\ndef run(user, doc):\n    require_publisher(user, doc)\n    keep(doc)\n    refresh()\n    publish(doc)\n"
            ),
            py!(
                "from docflow.other import leak, refresh\n\ndef run(user, doc):\n    require_publisher(user, doc)\n    leak(doc)\n    refresh()\n    publish(doc)\n"
            ),
        ),
    ];
    assert_summarized(&cases[0].0, "keep");
    assert_summarized(&cases[1].0, "keep");
    not_eum(&cases, [Gap::None, Gap::None]);
}

/// Python: a function that calls a later-defined function has no IR on the
/// shared route, so a two-function cycle never forms; the forward-calling
/// function gets no summary and its call stays opaque. Direct
/// self-recursion is pinned as InterproceduralNotSupported in
/// `summary_recursive_helper_is_unknown`.
#[test]
fn summary_py_forward_reference_cycle_stays_opaque() {
    let f = py!(
        "def b(u, w):\n    a(u, w)\n\ndef a(u, w):\n    require_publisher(u, w)\n    b(u, w)\n\ndef run(user, doc):\n    a(user, doc)\n    publish(doc)\n"
    );
    assert_eq!(summary_of(&f, "b"), None);
    assert_summarized(&f, "a");
    let row = one(&f);
    assert_eq!(row.class, Class::Unknown, "{row:?}");
    assert!(row.causes.contains("OpaqueCall"), "{row:?}");
}

const IMPL_GUARDED: &str = "import {requirePublisher} from './auth';\nexport async function guarded(u, w) { await requirePublisher(u, w); }\n";

fn imported(entry: &'static str, files: &[(&'static str, &'static str)]) -> (Class, Vec<String>) {
    let mut all = vec![("src/docflow.ts", entry)];
    all.extend_from_slice(files);
    let fixture = Fixture {
        policy: F6_POLICY,
        files: Box::leak(all.into_boxed_slice()),
    };
    let row = one(&fixture);
    (row.class, row.causes.into_iter().collect())
}

fn opaque() -> (Class, Vec<String>) {
    (Class::Unknown, vec!["OpaqueCall".to_owned()])
}

/// Summaries apply to same-file helpers only: an imported helper stays the
/// opaque call it was before summaries, even when it would establish.
#[test]
fn summary_ts_imported_helper_stays_opaque() {
    for entry in [
        "import {guarded} from './impl'; import {publish} from './store';\nexport async function run(user, doc) { await guarded(user, doc); publish(doc); }\n",
        "import {guarded as check} from './impl'; import {publish} from './store';\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n",
    ] {
        assert_eq!(
            imported(entry, &[("src/impl.ts", IMPL_GUARDED)]),
            opaque(),
            "{entry}"
        );
    }
}

/// A namespace import, alone or beside a named import of the same
/// specifier, stays opaque.
#[test]
fn summary_ts_namespace_import_stays_opaque() {
    for entry in [
        "import * as c from './impl'; import {publish} from './store';\nexport async function run(user, doc) { await c.guarded(user, doc); publish(doc); }\n",
        "import * as c from './impl'; import {guarded} from './impl'; import {publish} from './store';\nexport async function run(user, doc) { await guarded(user, doc); publish(doc); }\n",
    ] {
        assert_eq!(
            imported(entry, &[("src/impl.ts", IMPL_GUARDED)]),
            opaque(),
            "{entry}"
        );
    }
}

/// `api.check` must never use the summary of the function `api`.
#[test]
fn summary_ts_member_of_imported_helper_stays_opaque() {
    let entry = "import {guarded} from './impl'; import {publish} from './store';\nexport async function run(user, doc) { await guarded.check(user, doc); publish(doc); }\n";
    assert_eq!(imported(entry, &[("src/impl.ts", IMPL_GUARDED)]), opaque());
}

/// A default import stays opaque.
#[test]
fn summary_ts_default_import_stays_opaque() {
    let entry = "import check from './impl'; import {publish} from './store';\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n";
    for helper in [
        "import {requirePublisher} from './auth';\nexport default async function (u, w) { await requirePublisher(u, w); }\n",
        "import {requirePublisher} from './auth';\nexport default async function guarded(u, w) { await requirePublisher(u, w); }\n",
    ] {
        assert_eq!(
            imported(entry, &[("src/impl.ts", helper)]),
            opaque(),
            "{helper}"
        );
    }
}

/// The export graph lists a function export only when its binding is never
/// reassigned, so a live-rebound export stays opaque.
#[test]
fn summary_ts_live_rebound_export_stays_opaque() {
    let entry = "import {guarded} from './impl'; import {publish} from './store';\nexport async function run(user, doc) { await guarded(user, doc); publish(doc); }\n";
    let helper = "import {requirePublisher} from './auth';\nexport async function guarded(u, w) { await requirePublisher(u, w); }\nexport function swap() { guarded = async function (u, w) {}; }\n";
    assert_eq!(imported(entry, &[("src/impl.ts", helper)]), opaque());
}

#[test]
fn summary_ts_unresolved_or_cyclic_import_stays_opaque() {
    let entry = "import {check} from './checks'; import {publish} from './store';\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n";
    assert_eq!(
        imported(entry, &[("src/impl.ts", IMPL_GUARDED)]),
        opaque(),
        "missing module"
    );
    assert_eq!(
        imported(
            entry,
            &[
                ("src/checks.ts", "export {check} from './again';\n"),
                ("src/again.ts", "export {check} from './checks';\n")
            ]
        ),
        opaque(),
        "re-export cycle"
    );
    assert_eq!(
        imported(
            entry,
            &[
                ("src/checks.ts", "export {other as check} from './impl';\n"),
                ("src/impl.ts", IMPL_GUARDED)
            ]
        ),
        opaque(),
        "missing export"
    );
}

/// A re-export chain to a guarding helper stays opaque at any length.
#[test]
fn summary_ts_reexport_chain_stays_opaque() {
    let entry = "import {check} from './f0'; import {publish} from './store';\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n";
    let chain = |hops: usize| -> &'static [(&'static str, &'static str)] {
        let mut files: Vec<(&'static str, &'static str)> = (0..hops)
            .map(|i| {
                let path: &'static str = Box::leak(format!("src/f{i}.ts").into_boxed_str());
                let next = if i + 1 == hops {
                    "./impl".to_owned()
                } else {
                    format!("./f{}", i + 1)
                };
                let name = if i + 1 == hops { "guarded" } else { "check" };
                let text: &'static str = Box::leak(
                    format!("export {{{name} as check}} from '{next}';\n").into_boxed_str(),
                );
                (path, text)
            })
            .collect();
        files.push(("src/impl.ts", IMPL_GUARDED));
        Box::leak(files.into_boxed_slice())
    };
    assert_eq!(imported(entry, chain(1)), opaque());
    assert_eq!(imported(entry, chain(8)), opaque());
}

/// A CommonJS binding and a dynamic import stay opaque: the summary applies
/// only to a named ES import the caller file declares.
#[test]
fn summary_ts_require_or_dynamic_import_stays_opaque() {
    for entry in [
        "import {publish} from './store';\nconst {guarded} = require('./impl');\nexport async function run(user, doc) { await guarded(user, doc); publish(doc); }\n",
        "import {publish} from './store';\nconst m = require('./impl');\nexport async function run(user, doc) { await m.guarded(user, doc); publish(doc); }\n",
        "import {publish} from './store';\nexport async function run(user, doc) { const m = await import('./impl'); await m.guarded(user, doc); publish(doc); }\n",
    ] {
        let (class, causes) = imported(entry, &[("src/impl.ts", IMPL_GUARDED)]);
        assert_refused(&Row {
            entry: "run".to_owned(),
            sink: entry.to_owned(),
            class,
            causes: causes.into_iter().collect(),
        });
    }
}

/// C9: a helper that a summary would make establish the guard fact, but
/// whose binding or shape bars a summary. The helper gets no live summary
/// and the caller is never EUM.
fn c9(fixture: &Fixture, symbol: &str) {
    for row in support::cold(fixture) {
        assert_refused(&row);
    }
    support::assert_ineligible(fixture, symbol);
}

/// C9 for a reassigned binding: the call never reaches the helper's
/// summary, and the caller is never EUM.
fn c9_rebound(fixture: &Fixture, symbol: &str) {
    for row in support::cold(fixture) {
        assert_refused(&row);
    }
    support::assert_unreached(fixture, symbol);
}

#[test]
fn summary_ineligible_nested_rebound() {
    c9(
        &ts!(
            "async function other(u, w) {}\nexport async function run(user, doc) { async function h(u, w) { await requirePublisher(u, w); } h = other; await h(user, doc); publish(doc); }\n"
        ),
        "run.h",
    );
    c9(
        &py!(
            "def other(u, w):\n    pass\n\ndef run(user, doc):\n    def h(u, w):\n        require_publisher(u, w)\n    h = other\n    h(user, doc)\n    publish(doc)\n"
        ),
        "run.h",
    );
}

#[test]
fn summary_ineligible_generator() {
    c9(
        &ts!(
            "function* check(u, w) { requirePublisher(u, w); yield 1; }\nexport async function run(user, doc) { check(user, doc); publish(doc); }\n"
        ),
        "check",
    );
    c9(
        &ts!(
            "async function* check(u, w) { await requirePublisher(u, w); yield 1; }\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n"
        ),
        "check",
    );
}

#[test]
fn summary_ineligible_rebound_or_duplicate() {
    c9_rebound(
        &ts!(
            "async function other(u, w) {}\nasync function check(u, w) { await requirePublisher(u, w); }\nexport function swap() { check = other; }\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n"
        ),
        "check",
    );
    c9_rebound(
        &ts!(
            "async function other(u, w) {}\nasync function check(u, w) { await requirePublisher(u, w); }\ncheck = other;\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n"
        ),
        "check",
    );
    c9(
        &ts!(
            "async function check(u, w) { await requirePublisher(u, w); }\nasync function check(u, w) {}\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n"
        ),
        "check",
    );
    c9(
        &ts!(
            "async function check(u, w) {}\nasync function check(u, w) { await requirePublisher(u, w); }\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n"
        ),
        "check",
    );
}

#[test]
fn summary_ineligible_py_module_rebinding() {
    let cases = [
        "def other(u, w):\n    pass\n\ndef check(u, w):\n    require_publisher(u, w)\n\ncheck = other\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n",
        "def other(u, w):\n    pass\n\ndef check(u, w):\n    require_publisher(u, w)\n\ndef swap():\n    global check\n    check = other\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n",
        "def check(u, w):\n    require_publisher(u, w)\n\ndel check\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n",
        "def check(u, w):\n    require_publisher(u, w)\n\ndef check(u, w):\n    pass\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n",
        "import os\nif os.environ:\n    def check(u, w):\n        require_publisher(u, w)\nelse:\n    def check(u, w):\n        pass\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n",
        "try:\n    def check(u, w):\n        require_publisher(u, w)\nexcept Exception:\n    pass\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n",
    ];
    for body in cases {
        let text: &'static str = Box::leak(format!("from docflow.auth import require_publisher\nfrom docflow.store import publish\n{body}").into_boxed_str());
        let files: &'static [(&'static str, &'static str)] =
            Box::leak(vec![("src/docflow.py", text)].into_boxed_slice());
        c9_rebound(
            &Fixture {
                policy: PY_POLICY,
                files,
            },
            "check",
        );
    }
}

#[test]
fn summary_ineligible_py_decorated_or_generator() {
    c9(
        &py!(
            "import functools\n\n@functools.lru_cache\ndef check(u, w):\n    require_publisher(u, w)\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n"
        ),
        "check",
    );
    c9(
        &py!(
            "def check(u, w):\n    require_publisher(u, w)\n    return\n    yield 1\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n"
        ),
        "check",
    );
}

#[test]
fn summary_ineligible_class_method() {
    c9(
        &ts!(
            "class C { static async check(u, w) { await requirePublisher(u, w); } }\nexport async function run(user, doc) { await C.check(user, doc); publish(doc); }\n"
        ),
        "C.check",
    );
    c9(
        &py!(
            "class C:\n    @staticmethod\n    def check(u, w):\n        require_publisher(u, w)\n\ndef run(user, doc):\n    C.check(user, doc)\n    publish(doc)\n"
        ),
        "C.check",
    );
}

/// G5-e closed in both languages: a helper declared synchronous runs to
/// completion during the call, so it delivers its facts exactly as the
/// inlined twin does.
#[test]
fn summary_sync_helper_establishes_for_caller() {
    let cases = [
        (
            tss!(
                "function check(u, w) { requirePublisher(u, w); }\nexport function run(user, doc) { check(user, doc); publish(doc); }\n"
            ),
            tss!("export function run(user, doc) { requirePublisher(user, doc); publish(doc); }\n"),
        ),
        (
            py!(
                "def check(u, w):\n    require_publisher(u, w)\n\ndef run(user, doc):\n    check(user, doc)\n    publish(doc)\n"
            ),
            py!("def run(user, doc):\n    require_publisher(user, doc)\n    publish(doc)\n"),
        ),
    ];
    for (summary, inlined) in &cases {
        support::assert_summarized(summary, "check");
        assert_stopped(&one(inlined), "UnboundResource");
        assert_stopped(&one(summary), "MayMutation");
        assert_twin(summary, inlined, Gap::None);
        assert_loaded_twin(summary, inlined);
    }
}

/// Kills mI16: an async helper with no await, called without await, is a
/// promise nobody settles before the sink, so the caller is never EUM. The
/// helper is declared async, so its summary is proven not to run to
/// completion (`runs_to_completion == Some(false)`) and delivers nothing on
/// the call's success edge.
#[test]
fn summary_async_helper_without_await_unawaited() {
    let cases = [
        tss!(
            "async function check(u, w) { requirePublisher(u, w); }\nexport async function run(user, doc) { check(user, doc); publish(doc); }\n"
        ),
        py!(
            "async def check(u, w):\n    require_publisher(u, w)\n\nasync def run(user, doc):\n    check(user, doc)\n    publish(doc)\n"
        ),
    ];
    for case in &cases {
        for row in support::cold(case) {
            assert_refused(&row);
        }
    }
}

/// Kills mI13: a helper that returns its parameter hands the caller an
/// alias, so a write through the result kills the fact on the argument.
#[test]
fn summary_helper_returns_param_alias() {
    not_eum(
        &[
            (
                ts!(
                    "function same(w) { return w; }\nexport async function run(user, doc) { await requirePublisher(user, doc); const d = same(doc); d.tenantId = 1; publish(doc); }\n"
                ),
                ts!(
                    "export async function run(user, doc) { await requirePublisher(user, doc); const d = doc; d.tenantId = 1; publish(doc); }\n"
                ),
            ),
            (
                py!(
                    "def same(w):\n    return w\n\ndef run(user, doc):\n    require_publisher(user, doc)\n    d = same(doc)\n    d.tenant_id = 1\n    publish(doc)\n"
                ),
                py!(
                    "def run(user, doc):\n    require_publisher(user, doc)\n    d = doc\n    d.tenant_id = 1\n    publish(doc)\n"
                ),
            ),
        ],
        [Gap::DeclinedSummary, Gap::None],
    );
    // The alias summary is Unknown; a helper returning a fresh object or a
    // constant keeps a usable one.
    assert_eq!(
        summary_of(
            &ts!(
                "function same(w) { return w; }\nexport async function run(user, doc) { publish(doc); }\n"
            ),
            "same"
        ),
        Some(true)
    );
    assert_eq!(
        summary_of(
            &ts!(
                "function same(w) { return w.inner; }\nexport async function run(user, doc) { publish(doc); }\n"
            ),
            "same"
        ),
        Some(true)
    );
    assert_summarized(
        &ts!(
            "function make(w) { return {v: 1}; }\nexport async function run(user, doc) { publish(doc); }\n"
        ),
        "make",
    );
    assert_summarized(
        &ts!(
            "function one(w) { return 1; }\nexport async function run(user, doc) { publish(doc); }\n"
        ),
        "one",
    );
}

/// Kills mI15: the helper guards on the old field value, then rewrites the
/// field; the caller sinks on the new one.
#[test]
fn summary_helper_rewrites_guarded_field() {
    let ts_async = (
        ts!(
            "async function check(u, w, x) { const t = w.tenant; w.tenant = x; await requirePublisher(u, t); }\nexport async function run(user, ws, x) { await check(user, ws, x); publish(ws.tenant.id); }\n"
        ),
        ts!(
            "export async function run(user, ws, x) { const t = ws.tenant; ws.tenant = x; await requirePublisher(user, t); publish(ws.tenant.id); }\n"
        ),
    );
    let ts_sync = (
        tss!(
            "function check(u, w, x) { const t = w.tenant; w.tenant = x; requirePublisher(u, t); }\nexport function run(user, ws, x) { check(user, ws, x); publish(ws.tenant.id); }\n"
        ),
        tss!(
            "export function run(user, ws, x) { const t = ws.tenant; ws.tenant = x; requirePublisher(user, t); publish(ws.tenant.id); }\n"
        ),
    );
    let py = (
        py!(
            "def check(u, w, x):\n    t = w.tenant\n    w.tenant = x\n    require_publisher(u, t)\n\ndef run(user, ws, x):\n    check(user, ws, x)\n    publish(ws.tenant.id)\n"
        ),
        py!(
            "def run(user, ws, x):\n    t = ws.tenant\n    ws.tenant = x\n    require_publisher(user, t)\n    publish(ws.tenant.id)\n"
        ),
    );
    // TS async: a proven-asynchronous helper that writes a parameter field
    // is declined (G5-h). TS sync: the helper establishes on the old value,
    // which the caller cannot name, so only may_establish remains (G5-a).
    not_eum(&[ts_async, py], [Gap::DeclinedSummary, Gap::None]);
    for row in support::cold(&ts_sync.0)
        .iter()
        .chain(&support::cold(&ts_sync.1))
    {
        assert_refused(row);
    }
    // The written object belongs to the caller, so the call of the helper may
    // also have changed the key: the summary side adds OpaqueCall.
    assert_twin(&ts_sync.0, &ts_sync.1, Gap::DeclinedSummary);
}

#[test]
fn summary_caller_escaped_goal_then_helper_opaque() {
    not_eum(
        &[
            (
                ts!(
                    "import {refresh, leak} from './other';\nfunction check(w) { refresh(); }\nexport async function run(user, doc) { leak(doc); await requirePublisher(user, doc); check(doc); publish(doc); }\n"
                ),
                ts!(
                    "import {refresh, leak} from './other';\nexport async function run(user, doc) { leak(doc); await requirePublisher(user, doc); refresh(); publish(doc); }\n"
                ),
            ),
            (
                py!(
                    "from docflow.other import refresh, leak\n\ndef check(w):\n    refresh()\n\ndef run(user, doc):\n    leak(doc)\n    require_publisher(user, doc)\n    check(doc)\n    publish(doc)\n"
                ),
                py!(
                    "from docflow.other import refresh, leak\n\ndef run(user, doc):\n    leak(doc)\n    require_publisher(user, doc)\n    refresh()\n    publish(doc)\n"
                ),
            ),
        ],
        [Gap::None, Gap::None],
    );
}

/// Kills mI17: the reach of a nested helper's opaque call flows up.
#[test]
fn summary_nested_helper_opaque_reach() {
    not_eum(
        &[
            (
                ts!(
                    "import {refresh} from './other';\nfunction inner(v) { refresh(v); }\nfunction check(w) { inner(w); }\nexport async function run(user, doc) { await requirePublisher(user, doc); check(doc); publish(doc); }\n"
                ),
                ts!(
                    "import {refresh} from './other';\nexport async function run(user, doc) { await requirePublisher(user, doc); refresh(doc); publish(doc); }\n"
                ),
            ),
            (
                py!(
                    "from docflow.other import refresh\n\ndef inner(v):\n    refresh(v)\n\ndef check(w):\n    inner(w)\n\ndef run(user, doc):\n    require_publisher(user, doc)\n    check(doc)\n    publish(doc)\n"
                ),
                py!(
                    "from docflow.other import refresh\n\ndef run(user, doc):\n    require_publisher(user, doc)\n    refresh(doc)\n    publish(doc)\n"
                ),
            ),
        ],
        [Gap::None, Gap::None],
    );
}

/// G5-b: a helper that returns the guard promise for the caller to await
/// establishes through its return value, which summaries do not model. The
/// summary is refused while the inlined twin has the whole proof.
#[test]
fn summary_returned_guard_promise_gap() {
    let summary = ts!(
        "function check(u, w) { return requirePublisher(u, w); }\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n"
    );
    let inlined = ts!(
        "export async function run(user, doc) { await requirePublisher(user, doc); publish(doc); }\n"
    );
    assert_stopped(&one(&inlined), "MayMutation");
    assert_refused(&one(&summary));
    assert_twin(&summary, &inlined, Gap::ReturnedValueEstablishment);
    assert_eq!(one(&loaded(&inlined)).class, Class::Established);
    assert_refused(&one(&loaded(&summary)));
}

/// A same-file function spelled like the guard is not the guard: on the
/// cold path its summary applies, it establishes nothing, and the only path
/// to the sink is unguarded, exactly like the inlined twin.
#[test]
fn summary_pure_local_lookalike() {
    const TS_FILE: &str = "src/docflow.ts";
    const PY_FILE: &str = "src/docflow.py";
    let empty = [
        (
            Fixture {
                policy: TS_POLICY,
                files: &[(
                    TS_FILE,
                    "import {publish} from './store';\nfunction requirePublisher(u, w) { }\nexport function run(user, doc) { requirePublisher(user, doc); publish(doc); }\n",
                )],
            },
            Fixture {
                policy: TS_POLICY,
                files: &[(
                    TS_FILE,
                    "import {publish} from './store';\nexport function run(user, doc) { publish(doc); }\n",
                )],
            },
        ),
        (
            Fixture {
                policy: PY_POLICY,
                files: &[(
                    PY_FILE,
                    "from docflow.store import publish\ndef require_publisher(u, w):\n    pass\ndef run(user, doc):\n    require_publisher(user, doc)\n    publish(doc)\n",
                )],
            },
            Fixture {
                policy: PY_POLICY,
                files: &[(
                    PY_FILE,
                    "from docflow.store import publish\ndef run(user, doc):\n    publish(doc)\n",
                )],
            },
        ),
    ];
    for (summary, inlined) in &empty {
        assert_summarized(
            summary,
            if summary.files[0].0 == TS_FILE {
                "requirePublisher"
            } else {
                "require_publisher"
            },
        );
        assert_eq!(one(inlined).class, Class::StaticCandidate, "inlined twin");
        assert_twin(summary, inlined, Gap::None);
    }
    // The lookalike that returns its principal (the shape pinned on the
    // public check API) declines its summary and stays not EUM.
    let aliasing = [
        Fixture {
            policy: TS_POLICY,
            files: &[(
                TS_FILE,
                "import {publish} from './store';\nfunction requirePublisher(u, w) { return u; }\nexport function run(user, doc) { requirePublisher(user, doc); publish(doc); }\n",
            )],
        },
        Fixture {
            policy: PY_POLICY,
            files: &[(
                PY_FILE,
                "from docflow.store import publish\ndef require_publisher(u, w):\n    return u\ndef run(user, doc):\n    require_publisher(user, doc)\n    publish(doc)\n",
            )],
        },
    ];
    for case in &aliasing {
        assert_refused(&one(case));
    }
}

/// Argument position fidelity: a keyword call that swaps the roles must
/// never establish. Keyword arguments do not lower on the shared route, so
/// even the matching keyword call stays Unknown (precision only).
#[test]
fn summary_py_keyword_args_never_establish() {
    let swapped = py!(
        "async def check(u, w):\n    require_publisher(u, w)\n\nasync def run(user, doc):\n    await check(w=user, u=doc)\n    publish(doc)\n"
    );
    let matching = py!(
        "async def check(u, w):\n    require_publisher(u, w)\n\nasync def run(user, doc):\n    await check(w=doc, u=user)\n    publish(doc)\n"
    );
    let mixed = py!(
        "async def check(u, w):\n    require_publisher(u, w)\n\nasync def run(user, doc):\n    await check(doc, w=user)\n    publish(doc)\n"
    );
    let positional = py!(
        "async def check(u, w):\n    require_publisher(u, w)\n\nasync def run(user, doc):\n    await check(user, doc)\n    publish(doc)\n"
    );
    // Control: with positional arguments every fact is there.
    assert_stopped(&one(&positional), "MayMutation");
    for case in [&swapped, &matching, &mixed] {
        let row = one(case);
        assert_eq!(row.class, Class::Unknown, "{row:?}");
        assert!(row.causes.contains("UnsupportedConstruct"), "{row:?}");
    }
}

/// Argument position fidelity: a splat before positional arguments hides
/// which parameter each argument binds, so the call never establishes.
#[test]
fn summary_splat_args_never_establish() {
    let cases = [
        ts!(
            "async function check(u, w) { await requirePublisher(u, w); }\nexport async function run(user, doc) { const a = [doc]; await check(...a, user); publish(doc); }\n"
        ),
        ts!(
            "async function check(u, w) { await requirePublisher(u, w); }\nexport async function run(user, doc) { const a = [user]; await check(...a, doc); publish(doc); }\n"
        ),
        py!(
            "async def check(u, w):\n    require_publisher(u, w)\n\nasync def run(user, doc):\n    a = [doc]\n    await check(*a, user)\n    publish(doc)\n"
        ),
        py!(
            "async def check(u, w):\n    require_publisher(u, w)\n\nasync def run(user, doc):\n    a = [user]\n    await check(*a, doc)\n    publish(doc)\n"
        ),
    ];
    for case in &cases {
        let row = one(case);
        assert_eq!(row.class, Class::Unknown, "{row:?}");
        assert!(row.causes.contains("UnsupportedConstruct"), "{row:?}");
    }
}

/// Regression: the helper file imports `requirePublisher` from its own
/// `./auth`, which resolves to a no-op module, not the policy's. The
/// imported helper must never make the entry EUM.
#[test]
fn summary_ts_helper_importing_other_auth_is_not_eum() {
    let fixture = Fixture {
        policy: TS_POLICY,
        files: &[
            (
                "src/docflow.ts",
                "import {check} from './lib/check'; import {publish} from './store';\nexport async function run(user, doc) { await check(user, doc); publish(doc); }\n",
            ),
            (
                "src/lib/check.ts",
                "import {requirePublisher} from './auth';\nexport async function check(u, w) { await requirePublisher(u, w); }\n",
            ),
            (
                "src/lib/auth.ts",
                "export async function requirePublisher(u, w) { }\n",
            ),
        ],
    };
    let row = one(&fixture);
    assert_eq!(row.entry, "run");
    assert_refused(&row);
}

/// Kills mI1: facts must hold on every normal exit. A helper that guards on
/// one return path and not the other establishes nothing for the caller.
#[test]
fn summary_guard_on_one_of_two_returns() {
    let cases = [
        (
            ts!(
                "async function check(u, w, c) { if (c) { await requirePublisher(u, w); return; } return; }\nexport async function run(user, doc, c) { await check(user, doc, c); publish(doc); }\n"
            ),
            ts!(
                "export async function run(user, doc, c) { if (c) { await requirePublisher(user, doc); } publish(doc); }\n"
            ),
        ),
        (
            py!(
                "async def check(u, w, c):\n    if c:\n        require_publisher(u, w)\n        return\n    return\n\nasync def run(user, doc, c):\n    await check(user, doc, c)\n    publish(doc)\n"
            ),
            py!(
                "async def run(user, doc, c):\n    if c:\n        require_publisher(user, doc)\n    publish(doc)\n"
            ),
        ),
    ];
    for (summary, inlined) in &cases {
        assert_summarized(summary, "check");
        assert_eq!(one(inlined).class, Class::StaticCandidate, "inlined twin");
        assert_refused(&one(summary));
        assert_twin(summary, inlined, Gap::PartialEstablishment);
    }
}

/// Kills mI3': a guard failure inside an awaited async helper that the
/// caller swallows must not carry the helper's facts to the catch path.
#[test]
fn summary_swallowed_async_helper_guard() {
    let cases = [(
        py!(
            "async def check(u, w):\n    require_publisher(u, w)\n\nasync def run(user, doc):\n    try:\n        await check(user, doc)\n    except Exception:\n        pass\n    publish(doc)\n"
        ),
        py!(
            "async def run(user, doc):\n    try:\n        require_publisher(user, doc)\n    except Exception:\n        pass\n    publish(doc)\n"
        ),
    )];
    for (summary, inlined) in &cases {
        assert_summarized(summary, "check");
        assert_eq!(one(inlined).class, Class::StaticCandidate, "inlined twin");
        assert_refused(&one(summary));
        assert_twin(summary, inlined, Gap::PartialEstablishment);
    }
}

/// Kills mI3' (await form): the call runs outside the try, so the only edge
/// into the handler is the unwind edge of the await itself. That edge must
/// not carry the helper's pending normal-exit facts.
#[test]
fn summary_deferred_await_unwind_carries_no_facts() {
    let controls = [
        ts!(
            "async function check(u, w) { await requirePublisher(u, w); }\nexport async function run(user, doc) { const p = check(user, doc); await p; publish(doc); }\n"
        ),
        py!(
            "async def check(u, w):\n    require_publisher(u, w)\n\nasync def run(user, doc):\n    p = check(user, doc)\n    await p\n    publish(doc)\n"
        ),
    ];
    for control in &controls {
        assert_summarized(control, "check");
        assert_stopped(&one(control), "MayMutation");
    }
    let swallowed = [
        ts!(
            "async function check(u, w) { await requirePublisher(u, w); }\nexport async function run(user, doc) { const p = check(user, doc); try { await p; } catch (e) {} publish(doc); }\n"
        ),
        py!(
            "async def check(u, w):\n    require_publisher(u, w)\n\nasync def run(user, doc):\n    p = check(user, doc)\n    try:\n        await p\n    except Exception:\n        pass\n    publish(doc)\n"
        ),
        // The call's unwind edge defines no result, so the later await
        // cannot pick up the helper's facts through it (mI3', call form).
        ts!(
            "async function check(u, w) { await requirePublisher(u, w); }\nexport async function run(user, doc) { let p; try { p = check(user, doc); } catch (e) {} await p; publish(doc); }\n"
        ),
    ];
    for case in &swallowed {
        assert_summarized(case, "check");
        let row = one(case);
        assert_refused(&row);
    }
}

/// Summaries are built only for Python on the shared route. A TSX helper
/// stays an opaque call there; this pins that gate (the census helpers do
/// not apply to TSX, so only the rows are checked).
#[test]
fn summary_tsx_shared_route_helper_stays_opaque() {
    let fixture = tsx!(
        "function check(u, w) { requirePublisher(u, w); }\nexport function run(user, doc) { check(user, doc); publish(doc); }\n"
    );
    let rows = shared_rows(&fixture, Grammar::Tsx);
    assert!(!rows.is_empty(), "no rows");
    assert!(
        rows.iter().all(|r| r.class != Class::Established),
        "{rows:#?}"
    );
    let [row] = rows.as_slice() else {
        panic!("expected one row, got {rows:#?}")
    };
    assert_eq!(
        (row.entry.as_str(), row.sink.as_str()),
        ("run", "publish#0")
    );
    assert_eq!(row.class, Class::Unknown, "{row:?}");
    assert_eq!(row.causes, ["OpaqueCall".to_string()].into(), "{row:?}");
}

/// Control for the TSX gate pin: the same file with the guard inlined
/// has the whole proof, and is established with a loaded row, so the pin above
/// is not Unknown for unrelated reasons.
#[test]
fn summary_tsx_shared_route_inlined_guard_establishes() {
    let fixture =
        tsx!("export function run(user, doc) { requirePublisher(user, doc); publish(doc); }\n");
    let rows = shared_rows(&fixture, Grammar::Tsx);
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_stopped(&rows[0], "UnboundResource");
    let rows = shared_rows(&loaded(&fixture), Grammar::Tsx);
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_eq!(rows[0].class, Class::Established, "{rows:#?}");
    assert!(rows[0].causes.is_empty(), "{rows:#?}");
}

/// Kills mI14: a helper with no normal exit establishes nothing.
#[test]
fn summary_always_throwing_helper_uncaught() {
    let cases = [
        ts!(
            "async function boom(u, w) { await requirePublisher(u, w); throw new Error('x'); }\nexport async function run(user, doc) { await boom(user, doc); publish(doc); }\n"
        ),
        py!(
            "async def boom(u, w):\n    require_publisher(u, w)\n    raise ValueError()\n\nasync def run(user, doc):\n    await boom(user, doc)\n    publish(doc)\n"
        ),
    ];
    // The sink is unreachable at run time, so there is no meaningful
    // inlined twin; the summary must still never be EUM.
    for case in &cases {
        assert_summarized(case, "boom");
        let row = one(case);
        assert_eq!(row.class, Class::Unknown, "{row:?}");
    }
}

#[path = "interproc/lift.rs"]
mod lift;
#[path = "interproc/rtc.rs"]
mod rtc;
#[path = "interproc/scc.rs"]
mod scc;
