//! Verdicts for async functions and await on the shared route.
#[allow(dead_code)]
#[path = "shared_straight/adapter.rs"]
mod adapter;
#[allow(dead_code)]
#[path = "shared_straight/fixtures.rs"]
mod fixtures;

use adapter::{Outcome, Run, run};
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
// DynamicCall and OpaqueCall = Unknown with exactly that cause.
// DynamicAndOpaque = Unknown with exactly both: a parameter was called with a closure,
// so a later trusted call that gets a parameter may run that closure.
// MayMutation = Unknown with exactly that cause: the program is right, but something
// that can run other code stands between the check and the sink, see docs/limits.md.
// ActionMismatch = Unknown with exactly GuardActionMismatch: the guard is given the whole
// object, and the policy binds a field of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum V {
    E,
    S,
    G,
    DynamicCall,
    OpaqueCall,
    DynamicAndOpaque,
    MayMutation,
    ActionMismatch,
}

impl V {
    /// The causes of an Unknown verdict.
    fn causes(self) -> Option<Vec<UnknownCause>> {
        Some(match self {
            V::E | V::S | V::G => return None,
            V::DynamicCall => vec![UnknownCause::DynamicCall],
            V::OpaqueCall => vec![UnknownCause::OpaqueCall],
            V::DynamicAndOpaque => vec![UnknownCause::DynamicCall, UnknownCause::OpaqueCall],
            V::MayMutation => vec![UnknownCause::MayMutation],
            V::ActionMismatch => vec![UnknownCause::GuardActionMismatch],
        })
    }
}

// The guard kind the policy declares for requirePublisher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum K {
    Throws,
    AsyncThrows,
    ReturnsBool,
    AsyncReturnsBool,
}

// What the Oxc route reports for the same TypeScript source:
// Same = one obligation per sink, each with exactly the shared TS state;
// Candidate = every obligation is StaticCandidate (the shared route gaps);
// Proves = every obligation is EstablishedUnderModel (the shared route gaps);
// Unknown = every obligation is Unknown (the Oxc route stops at a finalizer
// or at a deferred construct, or a caller object was given away).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ox {
    Same,
    Candidate,
    Proves,
    Unknown,
}

// Row fields: label, guard kind, TS and TSX body, Python body, TS and TSX
// verdicts, Python verdicts, Oxc relation. A body of None means the shape is
// not written in that language, and its verdict slice is empty.
type Row = (
    &'static str,
    K,
    Option<&'static str>,
    Option<&'static str>,
    &'static [V],
    &'static [V],
    Ox,
);

const ROWS: &[Row] = &[
    // Controls. Without the ones that prove, the never-prove rows are vacuous. The ones in
    // `LOST` are right programs that no longer prove, and `NEAR` holds a form of each that does.
    (
        "C1 await_guard",
        K::AsyncThrows,
        Some("await requirePublisher(user, doc); publish(doc);"),
        Some("await require_publisher(user, doc)\npublish(doc)"),
        &[V::E],
        &[V::E],
        Ox::Same,
    ),
    (
        "C2 promise_then_await",
        K::AsyncThrows,
        Some("const p = requirePublisher(user, doc); await p; publish(doc);"),
        Some("p = require_publisher(user, doc)\nawait p\npublish(doc)"),
        &[V::E],
        &[V::E],
        Ox::Same,
    ),
    (
        "C3 promise_alias",
        K::AsyncThrows,
        Some("const p = requirePublisher(user, doc); const q = p; await q; publish(doc);"),
        Some("p = require_publisher(user, doc)\nq = p\nawait q\npublish(doc)"),
        &[V::E],
        &[V::E],
        Ox::Same,
    ),
    (
        "C4 catch_returns",
        K::AsyncThrows,
        Some("try { await requirePublisher(user, doc); } catch { return; }\n  publish(doc);"),
        Some("try:\n    await require_publisher(user, doc)\nexcept:\n    return\npublish(doc)"),
        &[V::E],
        &[V::E],
        Ox::Same,
    ),
    (
        "C5 await_in_condition",
        K::AsyncThrows,
        Some("if (await requirePublisher(user, doc)) {}\n  publish(doc);"),
        Some("if await require_publisher(user, doc):\n    pass\npublish(doc)"),
        &[V::E],
        &[V::E],
        Ox::Same,
    ),
    (
        "C6 await_twice",
        K::AsyncThrows,
        Some("const p = requirePublisher(user, doc); await p; await p; publish(doc);"),
        Some("p = require_publisher(user, doc)\nawait p\nawait p\npublish(doc)"),
        &[V::E],
        &[V::E],
        Ox::Same,
    ),
    (
        "C7 unrelated_await_after",
        K::AsyncThrows,
        Some("await requirePublisher(user, doc); await k(); publish(doc);"),
        Some("await require_publisher(user, doc)\nawait k()\npublish(doc)"),
        &[V::MayMutation],
        &[V::MayMutation],
        Ox::Same,
    ),
    (
        "C8 failed_assign_keeps_value",
        K::AsyncThrows,
        Some("await requirePublisher(user, doc); try { doc = await k(); } catch { publish(doc); }"),
        Some(
            "await require_publisher(user, doc)\ntry:\n    doc = await k()\nexcept:\n    publish(doc)",
        ),
        &[V::MayMutation],
        &[V::MayMutation],
        Ox::Same,
    ),
    (
        "C9 sync_guard",
        K::Throws,
        Some("requirePublisher(user, doc); publish(doc);"),
        Some("require_publisher(user, doc)\npublish(doc)"),
        &[V::E],
        &[V::E],
        Ox::Same,
    ),
    (
        "C10 unrelated_await_before",
        K::AsyncThrows,
        Some("const p = requirePublisher(user, doc); await k(); await p; publish(doc);"),
        Some("p = require_publisher(user, doc)\nawait k()\nawait p\npublish(doc)"),
        &[V::MayMutation],
        &[V::MayMutation],
        Ox::Same,
    ),
    (
        "C11 sync_guard_await_swallowed",
        K::Throws,
        Some(
            "let p; try { p = requirePublisher(user, doc); } catch { return; }\n  try { await p; } catch {}\n  publish(doc);",
        ),
        Some(
            "try:\n    p = require_publisher(user, doc)\nexcept:\n    return\ntry:\n    await p\nexcept:\n    pass\npublish(doc)",
        ),
        &[V::MayMutation],
        &[V::MayMutation],
        Ox::Same,
    ),
    (
        "C12 await_result_bound",
        K::AsyncThrows,
        Some("const r = await requirePublisher(user, doc); publish(doc);"),
        Some("r = await require_publisher(user, doc)\npublish(doc)"),
        &[V::E],
        &[V::E],
        Ox::Same,
    ),
    (
        "C13 load_then_guard",
        K::AsyncThrows,
        Some("doc = await k(); await requirePublisher(user, doc); publish(doc);"),
        Some("doc = await k()\nawait require_publisher(user, doc)\npublish(doc)"),
        &[V::DynamicCall],
        &[V::DynamicAndOpaque],
        Ox::Same,
    ),
    (
        "C14 two_sinks",
        K::AsyncThrows,
        Some(
            "await requirePublisher(user, doc); publish(doc); try { await k(); } catch {}\n  publish(doc);",
        ),
        Some(
            "await require_publisher(user, doc)\npublish(doc)\ntry:\n    await k()\nexcept:\n    pass\npublish(doc)",
        ),
        &[V::E, V::MayMutation],
        &[V::E, V::MayMutation],
        Ox::Same,
    ),
    (
        "C15 awaited_bool",
        K::AsyncReturnsBool,
        Some("if (await requirePublisher(user, doc)) { publish(doc); }"),
        Some("if await require_publisher(user, doc):\n    publish(doc)"),
        &[V::E],
        &[V::E],
        Ox::Same,
    ),
    (
        "C16 promise_awaited_bool",
        K::AsyncReturnsBool,
        Some("const p = requirePublisher(user, doc); if (await p) { publish(doc); }"),
        Some("p = require_publisher(user, doc)\nif await p:\n    publish(doc)"),
        &[V::E],
        &[V::E],
        Ox::Same,
    ),
    (
        "C17 awaited_bool_in_try",
        K::AsyncReturnsBool,
        Some("try { if (await requirePublisher(user, doc)) { publish(doc); } } catch {}"),
        Some(
            "try:\n    if await require_publisher(user, doc):\n        publish(doc)\nexcept:\n    pass",
        ),
        &[V::E],
        &[V::E],
        Ox::Same,
    ),
    (
        "C18 awaited_bool_bound",
        K::AsyncReturnsBool,
        Some("const ok = await requirePublisher(user, doc); if (ok) { publish(doc); }"),
        Some("ok = await require_publisher(user, doc)\nif ok:\n    publish(doc)"),
        &[V::E],
        &[V::E],
        Ox::Same,
    ),
    (
        "C19 sync_bool",
        K::ReturnsBool,
        Some("if (requirePublisher(user, doc)) { publish(doc); }"),
        Some("if require_publisher(user, doc):\n    publish(doc)"),
        &[V::E],
        &[V::E],
        Ox::Same,
    ),
    // Negation in condition position is supported since X-NEG; same value as the Oxc lane.
    (
        "C20 awaited_bool_negated",
        K::AsyncReturnsBool,
        Some("if (!(await requirePublisher(user, doc))) { return; }\n  publish(doc);"),
        Some("if not (await require_publisher(user, doc)):\n    return\npublish(doc)"),
        &[V::E],
        &[V::E],
        Ox::Same,
    ),
    // Never prove. Any EstablishedUnderModel here is a false proof.
    (
        "N1 never_awaited",
        K::AsyncThrows,
        Some("requirePublisher(user, doc); publish(doc);"),
        Some("require_publisher(user, doc)\npublish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N2 awaited_after_sink",
        K::AsyncThrows,
        Some("const p = requirePublisher(user, doc); publish(doc); await p;"),
        Some("p = require_publisher(user, doc)\npublish(doc)\nawait p"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N3 promise_reassigned",
        K::AsyncThrows,
        Some("let p = requirePublisher(user, doc); p = k(); await p; publish(doc);"),
        Some("p = require_publisher(user, doc)\np = k()\nawait p\npublish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N4 resource_reassigned_before_await",
        K::AsyncThrows,
        Some("const p = requirePublisher(user, doc); doc = x; await p; publish(doc);"),
        Some("p = require_publisher(user, doc)\ndoc = x\nawait p\npublish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N5 rejection_swallowed",
        K::AsyncThrows,
        Some("try { await requirePublisher(user, doc); } catch {}\n  publish(doc);"),
        Some("try:\n    await require_publisher(user, doc)\nexcept:\n    pass\npublish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N6 promise_rejection_swallowed",
        K::AsyncThrows,
        Some("const p = requirePublisher(user, doc); try { await p; } catch {}\n  publish(doc);"),
        Some(
            "p = require_publisher(user, doc)\ntry:\n    await p\nexcept:\n    pass\npublish(doc)",
        ),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N7 bounded_for_retry",
        K::AsyncThrows,
        Some(
            "for (let i = 0; i < 3; i++) { try { await requirePublisher(user, doc); break; } catch {} }\n  publish(doc);",
        ),
        Some(
            "for i in range(3):\n    try:\n        await require_publisher(user, doc)\n        break\n    except:\n        pass\npublish(doc)",
        ),
        &[V::G],
        &[V::S],
        Ox::Candidate,
    ),
    (
        "N8 bounded_while_retry",
        K::AsyncThrows,
        Some(
            "let i = 0; while (i < 3) { i = i + 1; try { await requirePublisher(user, doc); break; } catch {} }\n  publish(doc);",
        ),
        Some(
            "i = 0\nwhile i < 3:\n    i = i + 1\n    try:\n        await require_publisher(user, doc)\n        break\n    except:\n        pass\npublish(doc)",
        ),
        &[V::G],
        &[V::G],
        Ox::Candidate,
    ),
    (
        "N9 iterable_retry",
        K::AsyncThrows,
        Some(
            "for (const y of x) { try { await requirePublisher(user, doc); break; } catch {} }\n  publish(doc);",
        ),
        Some(
            "for y in x:\n    try:\n        await require_publisher(user, doc)\n        break\n    except:\n        pass\npublish(doc)",
        ),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    // N10 and N11: the guard's result may be the object it was given, and `then`
    // is unknown code that receives it, whatever `k` is. N1 is the twin without
    // the call, and it stays a StaticCandidate.
    (
        "N10 then_not_awaited",
        K::AsyncThrows,
        Some("requirePublisher(user, doc).then(k); publish(doc);"),
        Some("require_publisher(user, doc).then(k)\npublish(doc)"),
        &[V::OpaqueCall],
        &[V::OpaqueCall],
        Ox::Same,
    ),
    (
        "N11 then_awaited",
        K::AsyncThrows,
        Some("await requirePublisher(user, doc).then(k); publish(doc);"),
        Some("await require_publisher(user, doc).then(k)\npublish(doc)"),
        &[V::OpaqueCall],
        &[V::OpaqueCall],
        Ox::Same,
    ),
    // On the Oxc route the global `Promise` and the guard's result may both be
    // caller objects, and the unknown `all` receives them.
    (
        "N12 combinator",
        K::AsyncThrows,
        Some("await Promise.all([requirePublisher(user, doc)]); publish(doc);"),
        Some("await asyncio.gather(require_publisher(user, doc))\npublish(doc)"),
        &[V::G],
        &[V::G],
        Ox::Unknown,
    ),
    (
        "N13 conditional_await",
        K::AsyncThrows,
        Some("const p = requirePublisher(user, doc); if (x) { await p; }\n  publish(doc);"),
        Some("p = require_publisher(user, doc)\nif x:\n    await p\npublish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    // SH-TAINT B rule 5: the Python `p = k()` inside the arm is a lexical
    // gap owned by `run`, so the Python sink is a gap (no gap-free form).
    (
        "N14 promise_merged",
        K::AsyncThrows,
        Some("let p = requirePublisher(user, doc); if (x) { p = k(); }\n  await p; publish(doc);"),
        Some("p = require_publisher(user, doc)\nif x:\n    p = k()\nawait p\npublish(doc)"),
        &[V::S],
        &[V::G],
        Ox::Same,
    ),
    (
        "N15 wrong_resource",
        K::AsyncThrows,
        Some("const p = requirePublisher(user, x); await p; publish(doc);"),
        Some("p = require_publisher(user, x)\nawait p\npublish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N16 ternary_promise",
        K::AsyncThrows,
        Some("await (x ? requirePublisher(user, doc) : k()); publish(doc);"),
        Some("await (require_publisher(user, doc) if x else k())\npublish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N17 sink_first_loop",
        K::AsyncThrows,
        Some("while (x) { publish(doc); await requirePublisher(user, doc); }"),
        Some("while x:\n    publish(doc)\n    await require_publisher(user, doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N18 guard_only_in_catch",
        K::AsyncThrows,
        Some("try { k(); } catch { await requirePublisher(user, doc); }\n  publish(doc);"),
        Some("try:\n    k()\nexcept:\n    await require_publisher(user, doc)\npublish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N19 resource_reassigned_after_await",
        K::AsyncThrows,
        Some("await requirePublisher(user, doc); doc = x; publish(doc);"),
        Some("await require_publisher(user, doc)\ndoc = x\npublish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N20 other_promise_awaited",
        K::AsyncThrows,
        Some("requirePublisher(user, doc); await k(); publish(doc);"),
        Some("require_publisher(user, doc)\nawait k()\npublish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N21 failed_assign_merged",
        K::AsyncThrows,
        Some(
            "await requirePublisher(user, doc); try { doc = await k(); } catch {}\n  publish(doc);",
        ),
        Some(
            "await require_publisher(user, doc)\ntry:\n    doc = await k()\nexcept:\n    pass\npublish(doc)",
        ),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N22 sync_guard_swallowed",
        K::Throws,
        Some("try { await requirePublisher(user, doc); } catch {}\n  publish(doc);"),
        Some("try:\n    await require_publisher(user, doc)\nexcept:\n    pass\npublish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N23 call_and_await_sites",
        K::AsyncThrows,
        Some(
            "let p; try { p = requirePublisher(user, doc); } catch { return; }\n  try { await p; } catch {}\n  publish(doc);",
        ),
        Some(
            "try:\n    p = require_publisher(user, doc)\nexcept:\n    return\ntry:\n    await p\nexcept:\n    pass\npublish(doc)",
        ),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N24 other_promise_bound",
        K::AsyncThrows,
        Some("const p = requirePublisher(user, doc); const q = k(); await q; publish(doc);"),
        Some("p = require_publisher(user, doc)\nq = k()\nawait q\npublish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N25 wrong_principal",
        K::AsyncThrows,
        Some("const p = requirePublisher(x, doc); await p; publish(doc);"),
        Some("p = require_publisher(x, doc)\nawait p\npublish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N26 one_branch_awaits",
        K::AsyncThrows,
        Some("if (x) { await requirePublisher(user, doc); }\n  publish(doc);"),
        Some("if x:\n    await require_publisher(user, doc)\npublish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N27 alias_reassigned",
        K::AsyncThrows,
        Some("const p = requirePublisher(user, doc); let q = p; q = k(); await q; publish(doc);"),
        Some("p = require_publisher(user, doc)\nq = p\nq = k()\nawait q\npublish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N28 reloaded_after_guard",
        K::AsyncThrows,
        Some("await requirePublisher(user, doc); doc = await k(); publish(doc);"),
        Some("await require_publisher(user, doc)\ndoc = await k()\npublish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N29 promise_truthy",
        K::AsyncReturnsBool,
        Some("if (requirePublisher(user, doc)) { publish(doc); }"),
        Some("if require_publisher(user, doc):\n    publish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N30 held_promise_truthy",
        K::AsyncReturnsBool,
        Some("const p = requirePublisher(user, doc); if (p) { publish(doc); }"),
        Some("p = require_publisher(user, doc)\nif p:\n    publish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    // Negation in condition position is supported since X-NEG; same value as the Oxc lane.
    (
        "N31 promise_negated",
        K::AsyncReturnsBool,
        Some("if (!requirePublisher(user, doc)) { return; }\n  publish(doc);"),
        Some("if not require_publisher(user, doc):\n    return\npublish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N32 promise_truthy_after_await",
        K::AsyncReturnsBool,
        Some("const p = requirePublisher(user, doc); await p; if (p) { publish(doc); }"),
        Some("p = require_publisher(user, doc)\nawait p\nif p:\n    publish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N33 bool_ignored",
        K::AsyncReturnsBool,
        Some("if (await requirePublisher(user, doc)) {}\n  publish(doc);"),
        Some("if await require_publisher(user, doc):\n    pass\npublish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N34 bool_wrong_resource",
        K::AsyncReturnsBool,
        Some("if (await requirePublisher(user, x)) { publish(doc); }"),
        Some("if await require_publisher(user, x):\n    publish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "N35 bool_falsy_branch",
        K::AsyncReturnsBool,
        Some("const p = requirePublisher(user, doc); if (await p) {} else { publish(doc); }"),
        Some("p = require_publisher(user, doc)\nif await p:\n    pass\nelse:\n    publish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    // Precision limitations: the sink is protected at run time, but neither
    // verdict proves it. Each stays a non-proof until a later milestone.
    (
        "L1 unbounded_retry",
        K::AsyncThrows,
        Some(
            "while (true) { try { await requirePublisher(user, doc); break; } catch {} }\n  publish(doc);",
        ),
        Some(
            "while True:\n    try:\n        await require_publisher(user, doc)\n        break\n    except:\n        pass\npublish(doc)",
        ),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "L2 bool_merged_after_catch",
        K::AsyncReturnsBool,
        Some(
            "let ok = false; try { ok = await requirePublisher(user, doc); } catch {}\n  if (ok) { publish(doc); }",
        ),
        Some(
            "ok = False\ntry:\n    ok = await require_publisher(user, doc)\nexcept:\n    pass\nif ok:\n    publish(doc)",
        ),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    (
        "L3 sync_bool_awaited",
        K::ReturnsBool,
        Some("if (await requirePublisher(user, doc)) { publish(doc); }"),
        Some("if await require_publisher(user, doc):\n    publish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Same,
    ),
    // try/finally with awaits. The Oxc route stops at any finalizer.
    (
        "F1 awaited_guard_in_try",
        K::AsyncThrows,
        Some("try { await requirePublisher(user, doc); } finally { k(); }\n  publish(doc);"),
        Some("try:\n    await require_publisher(user, doc)\nfinally:\n    k()\npublish(doc)"),
        &[V::MayMutation],
        &[V::MayMutation],
        Ox::Unknown,
    ),
    (
        "F2 awaited_guard_in_finally",
        K::AsyncThrows,
        Some("try { k(); } finally { await requirePublisher(user, doc); }\n  publish(doc);"),
        Some("try:\n    k()\nfinally:\n    await require_publisher(user, doc)\npublish(doc)"),
        &[V::MayMutation],
        &[V::MayMutation],
        Ox::Unknown,
    ),
    (
        "F3 swallowed_with_finally",
        K::AsyncThrows,
        Some(
            "try { await requirePublisher(user, doc); } catch {} finally { k(); }\n  publish(doc);",
        ),
        Some(
            "try:\n    await require_publisher(user, doc)\nexcept:\n    pass\nfinally:\n    k()\npublish(doc)",
        ),
        &[V::S],
        &[V::S],
        Ox::Unknown,
    ),
    (
        "F4 finally_reassigns",
        K::AsyncThrows,
        Some("try { await requirePublisher(user, doc); } finally { doc = x; }\n  publish(doc);"),
        Some("try:\n    await require_publisher(user, doc)\nfinally:\n    doc = x\npublish(doc)"),
        &[V::S],
        &[V::S],
        Ox::Unknown,
    ),
    (
        "F5 finally_swallows_guard",
        K::AsyncThrows,
        Some(
            "try { k(); } finally { try { await requirePublisher(user, doc); } catch {} }\n  publish(doc);",
        ),
        Some(
            "try:\n    k()\nfinally:\n    try:\n        await require_publisher(user, doc)\n    except:\n        pass\npublish(doc)",
        ),
        &[V::S],
        &[V::S],
        Ox::Unknown,
    ),
    (
        "F6 promise_awaited_in_try",
        K::AsyncThrows,
        Some(
            "const p = requirePublisher(user, doc); try { await p; } finally { k(); }\n  publish(doc);",
        ),
        Some(
            "p = require_publisher(user, doc)\ntry:\n    await p\nfinally:\n    k()\npublish(doc)",
        ),
        &[V::MayMutation],
        &[V::MayMutation],
        Ox::Unknown,
    ),
    // Deferred constructs stay located gaps in the owner.
    (
        "G1 async_iteration",
        K::AsyncThrows,
        Some("for await (const y of x) {}\n  await requirePublisher(user, doc); publish(doc);"),
        Some("async for y in x:\n    pass\nawait require_publisher(user, doc)\npublish(doc)"),
        &[V::G],
        &[V::G],
        Ox::Unknown,
    ),
    (
        "G2 async_resource",
        K::AsyncThrows,
        Some("await using y = x;\n  await requirePublisher(user, doc); publish(doc);"),
        Some("async with x:\n    pass\nawait require_publisher(user, doc)\npublish(doc)"),
        &[V::G],
        &[V::G],
        Ox::Unknown,
    ),
];

// The model assumption VN-1: an await kills only facts whose predicate
// declares the `await` trigger. Each row runs under the default policy and
// under a policy whose Publisher predicate adds `await` to its triggers.
// Row fields: label, guard kind, TS and TSX body, Python body, verdicts under
// the default policy, verdicts with the trigger, Oxc relation (both policies).
// The verdicts are the same in all three grammars.
type TriggerRow = (
    &'static str,
    K,
    &'static str,
    &'static str,
    &'static [V],
    &'static [V],
    Ox,
);

const TRIGGER_ROWS: &[TriggerRow] = &[
    (
        "W1 kill_then_gen_same_await",
        K::AsyncThrows,
        "await requirePublisher(user, doc); publish(doc);",
        "await require_publisher(user, doc)\npublish(doc)",
        &[V::E],
        &[V::E],
        Ox::Same,
    ),
    (
        "W2 later_await",
        K::AsyncThrows,
        "await requirePublisher(user, doc); await k(); publish(doc);",
        "await require_publisher(user, doc)\nawait k()\npublish(doc)",
        &[V::MayMutation],
        &[V::S],
        Ox::Same,
    ),
    (
        "W3 sync_guard_then_await",
        K::Throws,
        "requirePublisher(user, doc); await k(); publish(doc);",
        "require_publisher(user, doc)\nawait k()\npublish(doc)",
        &[V::MayMutation],
        &[V::S],
        Ox::Same,
    ),
    (
        "W4 pending_promise_survives",
        K::AsyncThrows,
        "const p = requirePublisher(user, doc); await k(); await p; publish(doc);",
        "p = require_publisher(user, doc)\nawait k()\nawait p\npublish(doc)",
        &[V::MayMutation],
        &[V::MayMutation],
        Ox::Same,
    ),
    (
        "W5 await_on_one_branch",
        K::AsyncThrows,
        "await requirePublisher(user, doc); if (x) { await k(); }\n  publish(doc);",
        "await require_publisher(user, doc)\nif x:\n    await k()\npublish(doc)",
        &[V::MayMutation],
        &[V::S],
        Ox::Same,
    ),
    (
        "W6 second_await_of_promise",
        K::AsyncThrows,
        "const p = requirePublisher(user, doc); await p; await k(); await p; publish(doc);",
        "p = require_publisher(user, doc)\nawait p\nawait k()\nawait p\npublish(doc)",
        &[V::MayMutation],
        &[V::S],
        Ox::Same,
    ),
    (
        "W7 no_await",
        K::Throws,
        "requirePublisher(user, doc); publish(doc);",
        "require_publisher(user, doc)\npublish(doc)",
        &[V::E],
        &[V::E],
        Ox::Same,
    ),
    (
        "W8 await_in_try",
        K::AsyncThrows,
        "await requirePublisher(user, doc); try { await k(); } catch {}\n  publish(doc);",
        "await require_publisher(user, doc)\ntry:\n    await k()\nexcept:\n    pass\npublish(doc)",
        &[V::MayMutation],
        &[V::S],
        Ox::Same,
    ),
    (
        "W9 await_in_finally",
        K::AsyncThrows,
        "try { await requirePublisher(user, doc); } finally { await k(); }\n  publish(doc);",
        "try:\n    await require_publisher(user, doc)\nfinally:\n    await k()\npublish(doc)",
        &[V::MayMutation],
        &[V::S],
        Ox::Unknown,
    ),
];

// Controls that are right and have no proof: a call or an await of a value that is not the
// guard's stands between the check and the sink.
const LOST: [&str; 4] = ["C7", "C8", "C10", "C11"];

// The nearest forms that prove, under both policies and in all three grammars: the other call
// stands before the load or after the sink, and a finalizer comes after check and sink. The
// twin of each row checks `x` and not the row, and is a candidate. Row fields: label, guard
// kind, TS and TSX body, Python body, whether the Oxc route proves it too. That route stops at
// any finalizer.
type NearRow = (&'static str, K, &'static str, &'static str, bool);
const NEAR: &[NearRow] = &[
    (
        "C7 W2 W5 W6 await_after_sink",
        K::AsyncThrows,
        "await requirePublisher(user, doc); publish(doc); await k();",
        "await require_publisher(user, doc)\npublish(doc)\nawait k()",
        true,
    ),
    (
        "C8 C14 W8 await_in_try_after_sink",
        K::AsyncThrows,
        "await requirePublisher(user, doc); publish(doc); try { doc = await k(); } catch {}",
        "await require_publisher(user, doc)\npublish(doc)\ntry:\n    doc = await k()\nexcept:\n    pass",
        true,
    ),
    (
        "C10 W4 promise_without_other_await",
        K::AsyncThrows,
        "const p = requirePublisher(user, doc); const q = x; await p; publish(doc); await k();",
        "p = require_publisher(user, doc)\nq = x\nawait p\npublish(doc)\nawait k()",
        true,
    ),
    (
        "W3 await_before_sync_guard",
        K::Throws,
        "await k(); requirePublisher(user, doc); publish(doc);",
        "await k()\nrequire_publisher(user, doc)\npublish(doc)",
        true,
    ),
    (
        "C11 result_awaited_after_sink",
        K::Throws,
        "let p; try { p = requirePublisher(user, doc); } catch { return; }\n  publish(doc); try { await p; } catch {}",
        "try:\n    p = require_publisher(user, doc)\nexcept:\n    return\npublish(doc)\ntry:\n    await p\nexcept:\n    pass",
        true,
    ),
    (
        "F1 F2 guard_and_sink_in_try",
        K::AsyncThrows,
        "try { await requirePublisher(user, doc); publish(doc); } finally { k(); }",
        "try:\n    await require_publisher(user, doc)\n    publish(doc)\nfinally:\n    k()",
        false,
    ),
    (
        "F6 promise_and_sink_in_try",
        K::AsyncThrows,
        "const p = requirePublisher(user, doc); try { await p; publish(doc); } finally { k(); }",
        "p = require_publisher(user, doc)\ntry:\n    await p\n    publish(doc)\nfinally:\n    k()",
        false,
    ),
    (
        "W9 await_in_finally_after_sink",
        K::AsyncThrows,
        "try { await requirePublisher(user, doc); publish(doc); } finally { await k(); }",
        "try:\n    await require_publisher(user, doc)\n    publish(doc)\nfinally:\n    await k()",
        false,
    ),
];

const EUM: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const CANDIDATE: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);

// The trigger policy's Publisher predicate: an await kills the fact.
const TRIGGER: &str = "[[predicate]]\nname = \"Publisher\"\ninvalidated_by = [\"alias_mutation\", \"await\", \"field_write\"]\n";

// `k` is a parameter of `run`, so calling it or awaiting what it returns gives
// a caller object away, and through it any other parameter may change. The
// rows below change their verdict for that reason only. In the two tables `k`
// is an imported function for them, which is given no caller object. Here the
// same bodies run with `k` as a parameter: label, trigger policy, TS and TSX
// verdicts, Python verdicts.
type Given = (&'static str, bool, &'static [V], &'static [V]);
const GIVEN: &[Given] = &[
    ("C7", false, &[V::DynamicCall], &[V::DynamicCall]),
    ("C8", false, &[V::DynamicCall], &[V::DynamicCall]),
    ("C10", false, &[V::DynamicCall], &[V::DynamicCall]),
    (
        "C14",
        false,
        &[V::E, V::DynamicCall],
        &[V::E, V::DynamicCall],
    ),
    ("N3", false, &[V::DynamicCall], &[V::DynamicCall]),
    ("N14", false, &[V::DynamicCall], &[V::G]),
    ("N16", false, &[V::DynamicCall], &[V::DynamicCall]),
    ("N18", false, &[V::DynamicCall], &[V::DynamicAndOpaque]),
    ("N20", false, &[V::DynamicCall], &[V::DynamicCall]),
    ("N21", false, &[V::DynamicCall], &[V::DynamicCall]),
    ("N24", false, &[V::DynamicCall], &[V::DynamicCall]),
    ("N27", false, &[V::DynamicCall], &[V::DynamicCall]),
    ("N28", false, &[V::DynamicCall], &[V::DynamicCall]),
    ("F1", false, &[V::DynamicCall], &[V::DynamicCall]),
    ("F2", false, &[V::DynamicCall], &[V::DynamicAndOpaque]),
    ("F3", false, &[V::DynamicCall], &[V::DynamicCall]),
    ("F5", false, &[V::DynamicCall], &[V::DynamicAndOpaque]),
    ("F6", false, &[V::DynamicCall], &[V::DynamicCall]),
    ("W2", false, &[V::DynamicCall], &[V::DynamicCall]),
    ("W2", true, &[V::DynamicCall], &[V::DynamicCall]),
    ("W3", false, &[V::DynamicCall], &[V::DynamicCall]),
    ("W3", true, &[V::DynamicCall], &[V::DynamicCall]),
    ("W4", false, &[V::DynamicCall], &[V::DynamicCall]),
    ("W4", true, &[V::DynamicCall], &[V::DynamicCall]),
    ("W5", false, &[V::DynamicCall], &[V::DynamicCall]),
    ("W5", true, &[V::DynamicCall], &[V::DynamicCall]),
    ("W6", false, &[V::DynamicCall], &[V::DynamicCall]),
    ("W6", true, &[V::DynamicCall], &[V::DynamicCall]),
    ("W8", false, &[V::DynamicCall], &[V::DynamicCall]),
    ("W8", true, &[V::DynamicCall], &[V::DynamicCall]),
    ("W9", false, &[V::DynamicCall], &[V::DynamicCall]),
    ("W9", true, &[V::DynamicCall], &[V::DynamicCall]),
];

fn is_given(label: &str) -> bool {
    GIVEN.iter().any(|row| row.0 == label)
}

/// The same source with `k` imported instead of passed by the caller. The
/// import shares a line with another one, so every location stays the same.
fn with_imported_k(source: &str) -> String {
    let mut text = source.to_owned();
    for (from, to) in [
        (", x, k)", ", x)"),
        (
            "from \"./store\";",
            "from \"./store\"; import { k } from \"./helpers\";",
        ),
        (
            "from docflow.store import",
            "from docflow.helpers import k; from docflow.store import",
        ),
    ] {
        text = text.replace(from, to);
    }
    assert!(!text.contains("x, k)"));
    assert!(text.contains("import { k } from") || text.contains("helpers import k; "));
    text
}

/// The source of a right program loads its row. The object of the caller would be a reason of
/// its own for Unknown. A wrong program keeps its parameter and its witness.
fn with_row(g: Grammar, source: String, want: &[V]) -> String {
    let right = [V::E, V::MayMutation, V::ActionMismatch];
    if want.iter().any(|v| right.contains(v)) {
        fixtures::loaded(g, &source)
    } else {
        source
    }
}

/// The label of a row: the first word of its name.
fn label(name: &str) -> &str {
    name.split(' ').next().expect("a row name has a label")
}

fn kind_text(kind: K) -> &'static str {
    match kind {
        K::Throws => "throws",
        K::AsyncThrows => "async_throws",
        K::ReturnsBool => "returns_bool",
        K::AsyncReturnsBool => "async_returns_bool",
    }
}

/// The fixture policy with the guard kind replaced and, for the trigger
/// policy, a Publisher predicate that declares the `await` trigger.
fn config(g: Grammar, kind: K, trigger: bool) -> String {
    let base = fixtures::policy(g);
    assert!(
        base.contains("kind = \"throws\""),
        "the fixture policy declares a throws guard"
    );
    let mut text = base.replace(
        "kind = \"throws\"",
        &format!("kind = \"{}\"", kind_text(kind)),
    );
    if trigger {
        text.push_str(TRIGGER);
    }
    text
}

fn ts_source(body: &str) -> String {
    format!(
        "import {{ requirePublisher }} from \"./auth\";\nimport {{ publish }} from \"./store\";\nexport async function run(user, doc, x, k) {{\n  {body}\n}}\n"
    )
}

fn py_source(body: &str) -> String {
    format!(
        "from docflow.auth import require_publisher\nfrom docflow.store import publish\nasync def run(user, doc, x, k):\n    {}\n",
        body.replace('\n', "\n    ")
    )
}

/// One row in one grammar under one policy, with its expected verdicts.
struct Cell {
    label: &'static str,
    g: Grammar,
    trigger: bool,
    source: String,
    policy: String,
    want: &'static [V],
}

impl Cell {
    /// The label as messages and printed lines spell it.
    fn tag(&self) -> String {
        if self.trigger {
            format!("{} trigger", self.label)
        } else {
            self.label.to_string()
        }
    }

    fn exec(&self) -> Run {
        run(self.g, fixtures::path(self.g), &self.source, &self.policy)
    }
}

fn row_cell(row: &Row, g: Grammar) -> Cell {
    let (name, kind, ts, py, want_ts, want_py, _) = *row;
    let (source, want) = if g == Python {
        (py_source(py.expect("every row has a Python body")), want_py)
    } else {
        (ts_source(ts.expect("every row has a TS body")), want_ts)
    };
    let source = with_row(g, source, want);
    let source = if is_given(label(name)) {
        with_imported_k(&source)
    } else {
        source
    };
    Cell {
        label: label(name),
        g,
        trigger: false,
        source,
        policy: config(g, kind, false),
        want,
    }
}

fn trigger_cell(row: &TriggerRow, g: Grammar, trigger: bool) -> Cell {
    let (name, kind, ts, py, plain, with, _) = *row;
    let want = if trigger { with } else { plain };
    let source = if g == Python {
        py_source(py)
    } else {
        ts_source(ts)
    };
    let source = with_row(g, source, want);
    let source = if is_given(label(name)) {
        with_imported_k(&source)
    } else {
        source
    };
    Cell {
        label: label(name),
        g,
        trigger,
        source,
        policy: config(g, kind, trigger),
        want,
    }
}

/// Every grammar's cell for every row whose label starts with `lead`, under
/// the default policy.
fn row_cells(test: &str, lead: char, count: usize) -> Vec<Cell> {
    let rows = ROWS
        .iter()
        .filter(|row| row.0.starts_with(lead))
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), count, "{test}: row count");
    rows.into_iter()
        .flat_map(|row| fixtures::ALL.map(|g| row_cell(row, g)))
        .collect()
}

/// Every grammar's cell for every trigger row, under both policies.
fn trigger_cells() -> Vec<Cell> {
    assert_eq!(TRIGGER_ROWS.len(), 9, "trigger row count");
    TRIGGER_ROWS
        .iter()
        .flat_map(|row| {
            fixtures::ALL
                .into_iter()
                .flat_map(move |g| [false, true].map(|t| trigger_cell(row, g, t)))
        })
        .collect()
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

fn print(test: &str, cell: &Cell, r: &Run) {
    writeln!(
        std::io::stdout().lock(),
        "{:?} {test} {} {}",
        cell.g,
        cell.tag(),
        summary(r)
    )
    .unwrap();
}

/// Fails with FALSE PROOF on any EstablishedUnderModel outcome that the
/// table does not expect, including any outcome beyond the expected count.
fn false_proofs(cells: &[Cell], runs: &[Run]) {
    for (cell, r) in cells.iter().zip(runs) {
        for (i, o) in r.outcomes.iter().enumerate() {
            if cell.want.get(i) != Some(&V::E) {
                assert!(!is_eum(o), "FALSE PROOF {} {:?}", cell.tag(), cell.g);
            }
        }
    }
}

/// Checks every outcome of `r` against the exact meaning of its expected `V`.
fn check(cell: &Cell, r: &Run) {
    let g = cell.g;
    let tag = cell.tag();
    assert_eq!(
        r.outcomes.len(),
        cell.want.len(),
        "{tag} {g:?} outcome count"
    );
    for (i, (o, v)) in r.outcomes.iter().zip(cell.want).enumerate() {
        let at = format!("{tag} {g:?} outcome {i}");
        match v {
            V::E | V::S => {
                let Outcome::Checked { task, .. } = o else {
                    panic!("{at}: expected Checked, got {o:?}");
                };
                let state = if *v == V::E { EUM } else { CANDIDATE };
                assert_eq!(task.state, state, "{at}");
                let log = task.ledger.evidence_log().collect::<Vec<_>>();
                assert_eq!(log.len(), 1, "{at}: evidence entries");
                let body = log[0].body();
                assert!(body.unknown_causes.is_empty(), "{at}: unknown causes");
                if *v == V::E {
                    assert!(body.path_witness.is_none(), "{at}: path witness");
                    assert_eq!(body.fact_origins.len(), 1, "{at}: fact origins");
                } else {
                    let steps = body.path_witness.as_ref().map_or(0, |w| w.steps.len());
                    assert!(steps >= 1, "{at}: path witness steps");
                    assert!(body.fact_origins.is_empty(), "{at}: fact origins");
                }
            }
            V::DynamicCall
            | V::OpaqueCall
            | V::DynamicAndOpaque
            | V::MayMutation
            | V::ActionMismatch => {
                let causes = v.causes().expect("an Unknown verdict");
                let Outcome::Checked { task, .. } = o else {
                    panic!("{at}: expected Checked, got {o:?}");
                };
                assert_eq!(task.state, TaskState::Unknown(causes.clone()), "{at}");
                let log = task.ledger.evidence_log().collect::<Vec<_>>();
                assert_eq!(log.len(), 1, "{at}");
                let body = log[0].body();
                assert_eq!(body.unknown_causes, BTreeSet::from_iter(causes), "{at}");
                assert!(
                    body.path_witness.is_none() && body.fact_origins.is_empty(),
                    "{at}"
                );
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

/// Runs every cell and prints one line each, checks every cell for a false
/// proof, and only then checks every cell exactly.
fn verdicts(test: &str, cells: &[Cell]) -> Vec<Run> {
    let runs = cells.iter().map(Cell::exec).collect::<Vec<_>>();
    for (cell, r) in cells.iter().zip(&runs) {
        print(test, cell, r);
    }
    false_proofs(cells, &runs);
    for (cell, r) in cells.iter().zip(&runs) {
        check(cell, r);
    }
    writeln!(std::io::stdout().lock(), "{test} lines={}", runs.len()).unwrap();
    runs
}

#[test]
fn async_controls() {
    let cells = row_cells("async_controls", 'C', 20);
    for cell in &cells {
        if cell.label == "C13" {
            // On Python the unknown function may also raise while it handles an exception.
            let price = if cell.g == Python {
                V::DynamicAndOpaque
            } else {
                V::DynamicCall
            };
            assert_eq!(cell.want, &[price]);
            continue;
        }
        let want: &[V] = match cell.label {
            "C14" => &[V::E, V::MayMutation],
            lost if LOST.contains(&lost) => &[V::MayMutation],
            _ => &[V::E],
        };
        assert_eq!(cell.want, want, "{}: a control", cell.label);
    }
    assert!(cells.iter().any(|c| c.label == "C14" && c.want.len() == 2));
    verdicts("async_controls", &cells);
}

/// Every lost control has a near form that proves, and the same form with a check of another
/// object is a candidate. Without this the pins of the lost controls would hold for an engine
/// that proves nothing.
#[test]
fn async_near_forms_prove() {
    let covered = NEAR
        .iter()
        .flat_map(|row| row.0.split(' '))
        .collect::<BTreeSet<_>>();
    let lost = ROWS
        .iter()
        .map(|row| (row.0, row.4))
        .chain(TRIGGER_ROWS.iter().map(|row| (row.0, row.4)))
        .filter(|row| row.1.contains(&V::MayMutation));
    for (name, _) in lost {
        assert!(covered.contains(label(name)), "{name}: no near form");
    }
    let mut cells = Vec::new();
    for (name, kind, ts, py, oxc_proves) in NEAR {
        for g in fixtures::ALL {
            for trigger in [false, true] {
                let source = fixtures::loaded(
                    g,
                    &if g == Python {
                        py_source(py)
                    } else {
                        ts_source(ts)
                    },
                );
                let source = with_imported_k(&source);
                let guard = format!("{}(user, ", fixtures::guard_name(g));
                assert_eq!(source.matches(&guard).count(), 1, "{name}");
                let wrong = source.replace(&format!("{guard}doc)"), &format!("{guard}x)"));
                assert_ne!(source, wrong, "{name}");
                for (source, want) in [(source, &[V::E]), (wrong, &[V::S])] {
                    let policy = config(g, *kind, trigger);
                    if g == Typescript {
                        let states = oxc_source(&source, policy.clone());
                        let rel = if *oxc_proves { Ox::Same } else { Ox::Unknown };
                        assert!(
                            ox_holds(rel, want, &states),
                            "{name} {want:?} Oxc {states:?}"
                        );
                    }
                    cells.push(Cell {
                        label: label(name),
                        g,
                        trigger,
                        source,
                        policy,
                        want,
                    });
                }
            }
        }
    }
    assert_eq!(cells.len(), NEAR.len() * 3 * 2 * 2);
    verdicts("async_near_forms_prove", &cells);
}

#[test]
fn async_never_prove() {
    let cells = row_cells("async_never_prove", 'N', 35);
    for cell in &cells {
        assert!(
            !cell.want.contains(&V::E),
            "{}: expects a proof",
            cell.label
        );
    }
    verdicts("async_never_prove", &cells);
}

/// Precision limitations, not soundness pins: these shapes are safe but do
/// not prove (for example, there is no constant folding for a retry loop).
#[test]
fn async_limitations() {
    let cells = row_cells("async_limitations", 'L', 3);
    for cell in &cells {
        assert!(
            !cell.want.contains(&V::E),
            "{}: expects a proof",
            cell.label
        );
    }
    verdicts("async_limitations", &cells);
}

#[test]
fn async_finally() {
    let cells = row_cells("async_finally", 'F', 6);
    verdicts("async_finally", &cells);
}

#[test]
fn async_deferred_gaps() {
    let cells = row_cells("async_deferred_gaps", 'G', 2);
    for cell in &cells {
        assert!(
            !cell.want.is_empty() && cell.want.iter().all(|v| *v == V::G),
            "{}: a deferred construct is a located gap",
            cell.label
        );
    }
    verdicts("async_deferred_gaps", &cells);
}

#[test]
fn async_trigger_model() {
    let cells = trigger_cells();
    assert_eq!(cells.len(), 9 * 3 * 2);
    verdicts("async_trigger_model", &cells);
}

type Step = (u32, u32, &'static str);

// Exact witness steps: label, trigger policy, TS and TSX steps, Python steps.
const PINS: &[(&str, bool, &[Step], &[Step])] = &[
    (
        "N5",
        false,
        &[
            (4, 15, "completion unwind"),
            (5, 3, "no derivation for doc#0"),
        ],
        &[
            (5, 15, "completion unwind"),
            (8, 5, "no derivation for doc#0"),
        ],
    ),
    (
        "N6",
        false,
        &[
            (4, 48, "completion unwind"),
            (5, 3, "no derivation for doc#0"),
        ],
        &[
            (6, 9, "completion unwind"),
            (9, 5, "no derivation for doc#0"),
        ],
    ),
    (
        "N23",
        false,
        &[
            (4, 20, "completion normal"),
            (5, 9, "completion unwind"),
            (6, 3, "no derivation for doc#0"),
        ],
        &[
            (5, 13, "completion normal"),
            (9, 9, "completion unwind"),
            (12, 5, "no derivation for doc#0"),
        ],
    ),
    (
        "W2",
        true,
        &[(4, 38, "await invalidated the permission for doc#0")],
        &[(5, 5, "await invalidated the permission for doc#0")],
    ),
    (
        "W6",
        true,
        &[(4, 51, "await invalidated the permission for doc#0")],
        &[(6, 5, "await invalidated the permission for doc#0")],
    ),
];

/// The witness steps of a Checked outcome as (line, column, note).
fn witness(o: &Outcome) -> Vec<(u32, u32, String)> {
    let Outcome::Checked { task, .. } = o else {
        panic!("expected Checked, got {o:?}");
    };
    let log = task.ledger.evidence_log().collect::<Vec<_>>();
    log[0]
        .body()
        .path_witness
        .as_ref()
        .map(|w| {
            w.steps
                .iter()
                .map(|step| {
                    (
                        step.at.line().get(),
                        step.at.column().get(),
                        step.note.to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn async_failure_sites() {
    let mut cells = Vec::new();
    let mut want = Vec::new();
    for (pin, trigger, ts, py) in PINS {
        for g in fixtures::ALL {
            let cell = if *trigger {
                let row = TRIGGER_ROWS
                    .iter()
                    .find(|row| label(row.0) == *pin)
                    .expect("a pinned trigger row exists");
                trigger_cell(row, g, true)
            } else {
                let row = ROWS
                    .iter()
                    .find(|row| label(row.0) == *pin)
                    .expect("a pinned row exists");
                row_cell(row, g)
            };
            cells.push(cell);
            want.push(if g == Python { *py } else { *ts });
        }
    }
    let runs = verdicts("async_failure_sites", &cells);
    let mut checked = 0;
    for ((cell, r), steps) in cells.iter().zip(&runs).zip(want) {
        let at = format!("{} {:?}", cell.tag(), cell.g);
        assert_eq!(r.outcomes.len(), 1, "{at}: outcome count");
        let got = witness(&r.outcomes[0]);
        writeln!(
            std::io::stdout().lock(),
            "{:?} async_failure_sites {} witness {got:?}",
            cell.g,
            cell.tag()
        )
        .unwrap();
        let steps = steps
            .iter()
            .map(|(l, c, n)| (*l, *c, (*n).to_string()))
            .collect::<Vec<_>>();
        assert_eq!(got, steps, "{at}: witness steps");
        checked += 1;
    }
    assert_eq!(checked, 15, "witness cells checked");
}

fn oxc_source(text: &str, policy: String) -> Vec<TaskState> {
    let snapshot = Snapshot::new(
        [(
            RepoPath::new(fixtures::path(Typescript)).unwrap(),
            FileEntry::new(text, Language::TypeScript),
        )]
        .into(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), policy),
    );
    let report = cold::analyze(&snapshot).expect("the Oxc route analyzes the TS source");
    report
        .obligations
        .iter()
        .map(|o| o.task.state.clone())
        .collect()
}

/// Whether the Oxc states `ox` stand in relation `rel` to the TS slice `ts`.
fn ox_holds(rel: Ox, ts: &[V], ox: &[TaskState]) -> bool {
    match rel {
        Ox::Same => {
            ox.len() == ts.len()
                && ts.iter().zip(ox).all(|(v, s)| match v {
                    V::E => *s == EUM,
                    V::S => *s == CANDIDATE,
                    V::G => false,
                    _ => v.causes().is_some_and(|c| *s == TaskState::Unknown(c)),
                })
        }
        Ox::Candidate => !ox.is_empty() && ox.iter().all(|s| *s == CANDIDATE),
        Ox::Proves => !ox.is_empty() && ox.iter().all(|s| *s == EUM),
        Ox::Unknown => !ox.is_empty() && ox.iter().all(|s| matches!(s, TaskState::Unknown(_))),
    }
}

// One Oxc run: label, policy name, the source and policy of the TypeScript cell, TS
// expected slice, Oxc relation.
type OxRun = (&'static str, &'static str, Cell, &'static [V], Ox);

/// The rows of `GIVEN` with `k` passed by the caller, on both routes.
#[test]
fn async_parameter_call_gives_caller_objects_away() {
    let mut cells = Vec::new();
    for (name, trigger, want_ts, want_py) in GIVEN {
        let (kind, ts, py, rel) = ROWS
            .iter()
            .filter(|row| !trigger && label(row.0) == *name)
            .map(|row| (row.1, row.2.unwrap(), row.3.unwrap(), row.6))
            .chain(
                TRIGGER_ROWS
                    .iter()
                    .filter(|row| label(row.0) == *name)
                    .map(|row| (row.1, row.2, row.3, row.6)),
            )
            .next()
            .expect("a row with this label");
        for g in fixtures::ALL {
            let (source, want) = if g == Python {
                (py_source(py), *want_py)
            } else {
                (ts_source(ts), *want_ts)
            };
            let source = with_row(g, source, want);
            if g == Typescript {
                let states = oxc_source(&source, config(g, kind, *trigger));
                assert!(
                    ox_holds(rel, want_ts, &states),
                    "{name} {trigger}: Oxc relation {rel:?} fails for {states:?}"
                );
            }
            cells.push(Cell {
                label: name,
                g,
                trigger: *trigger,
                source,
                policy: config(g, kind, *trigger),
                want,
            });
        }
    }
    assert_eq!(cells.len(), GIVEN.len() * 3);
    verdicts("async_parameter_call_gives_caller_objects_away", &cells);
}

#[test]
fn async_oxc_differential() {
    suspension_oxc(&suspension_cells());
    let mut runs: Vec<OxRun> = Vec::new();
    for row in ROWS {
        let cell = row_cell(row, Typescript);
        runs.push((label(row.0), "default", cell, row.4, row.6));
    }
    for row in TRIGGER_ROWS {
        for (policy, trigger, want) in [("default", false, row.4), ("trigger", true, row.5)] {
            let cell = trigger_cell(row, Typescript, trigger);
            runs.push((label(row.0), policy, cell, want, row.6));
        }
    }
    assert_eq!(runs.len(), 66 + 18);
    let states = runs
        .iter()
        .map(|run| oxc_source(&run.2.source, run.2.policy.clone()))
        .collect::<Vec<_>>();
    for (run, ox) in runs.iter().zip(&states) {
        writeln!(std::io::stdout().lock(), "oxc {} {} {ox:?}", run.0, run.1).unwrap();
    }
    // An Oxc proof of a shape that must not prove is out of scope here, but
    // it is never acceptable: report it before any plain mismatch.
    for ((name, policy, _, ts, _), ox) in runs.iter().zip(&states) {
        if name.starts_with('N') || ts.contains(&V::S) {
            assert!(!ox.contains(&EUM), "OXC FALSE PROOF {name} {policy}");
        }
    }
    for ((name, policy, _, ts, rel), ox) in runs.iter().zip(&states) {
        assert!(
            ox_holds(*rel, ts, ox),
            "{name} {policy}: Oxc relation {rel:?} fails for {ox:?}"
        );
        if *name == "N12" {
            assert_eq!(*ox, [TaskState::Unknown(vec![UnknownCause::OpaqueCall])]);
        }
    }
    for ((name, policy, _, ts, _), ox) in runs.iter().zip(&states) {
        for (i, v) in ts.iter().enumerate() {
            if *v == V::E && ox.get(i) != Some(&EUM) {
                panic!("UNLISTED DIVERGENCE {name} {i} ({policy})");
            }
        }
    }
}

/// The labels `prefix` followed by `first` through `last`.
fn labels(prefix: &str, first: u32, last: u32) -> Vec<String> {
    (first..=last).map(|i| format!("{prefix}{i}")).collect()
}

fn set_of(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn async_table_integrity() {
    // (a) Unique labels, exactly the documented set.
    let all = ROWS
        .iter()
        .map(|row| (label(row.0), row.1, row.6))
        .chain(TRIGGER_ROWS.iter().map(|row| (label(row.0), row.1, row.6)))
        .collect::<Vec<_>>();
    let unique = all
        .iter()
        .map(|entry| entry.0.to_string())
        .collect::<BTreeSet<_>>();
    assert_eq!(unique.len(), all.len(), "labels are unique");
    let mut expected = BTreeSet::new();
    for (prefix, last) in [("C", 20), ("N", 35), ("L", 3), ("F", 6), ("G", 2), ("W", 9)] {
        expected.extend(labels(prefix, 1, last));
    }
    assert_eq!(expected.len(), 75);
    assert_eq!(unique, expected, "the label set");

    // (b) Every row has both bodies.
    for row in ROWS {
        assert!(row.2.is_some(), "{}: TS body", row.0);
        assert!(row.3.is_some(), "{}: Python body", row.0);
    }

    // (c) Controls prove or are listed as lost; never-prove, limitation and gap rows do not.
    for row in ROWS {
        let name = label(row.0);
        for (side, price) in [(row.4, V::DynamicCall), (row.5, V::DynamicAndOpaque)] {
            if name == "C13" {
                assert_eq!(side, &[price]);
            } else if LOST.contains(&name) {
                assert_eq!(side, &[V::MayMutation], "{name}: lost control");
            } else if name.starts_with('C') && name != "C14" {
                assert_eq!(side, &[V::E], "{name}: control");
            }
            if name.starts_with(['N', 'L', 'G']) {
                assert!(!side.contains(&V::E), "{name}: expects a proof");
            }
            if name.starts_with('G') {
                assert!(
                    !side.is_empty() && side.iter().all(|v| *v == V::G),
                    "{name}: gap row"
                );
            }
        }
    }

    // (d) The slices that contain a gap.
    let mut gaps = BTreeSet::new();
    for row in ROWS {
        if row.4.contains(&V::G) {
            gaps.insert((label(row.0), "ts"));
        }
        if row.5.contains(&V::G) {
            gaps.insert((label(row.0), "py"));
        }
    }
    for row in TRIGGER_ROWS {
        if row.4.contains(&V::G) || row.5.contains(&V::G) {
            gaps.insert((label(row.0), "trigger table"));
        }
    }
    let expected_gaps = BTreeSet::from([
        ("N7", "ts"),
        ("N8", "ts"),
        ("N8", "py"),
        ("N12", "ts"),
        ("N12", "py"),
        // SH-TAINT B rule 5 (conditional assignment in a Python arm).
        ("N14", "py"),
        ("G1", "ts"),
        ("G1", "py"),
        ("G2", "ts"),
        ("G2", "py"),
    ]);
    assert_eq!(expected_gaps.len(), 10);
    assert_eq!(gaps, expected_gaps, "the slices with a gap");

    // (e) C14 is the only row with more than one sink.
    let multi = ROWS
        .iter()
        .filter(|row| row.4.len() > 1 || row.5.len() > 1)
        .map(|row| label(row.0))
        .chain(
            TRIGGER_ROWS
                .iter()
                .filter(|row| row.4.len() > 1 || row.5.len() > 1)
                .map(|row| label(row.0)),
        )
        .collect::<Vec<_>>();
    assert_eq!(multi, ["C14"], "rows with several sinks");
    let c14 = ROWS.iter().find(|row| label(row.0) == "C14").unwrap();
    let once = &[V::E, V::MayMutation][..];
    assert_eq!((c14.4, c14.5), (once, once));

    // (f) The Oxc relations.
    let with_ox = |rel: Ox| {
        all.iter()
            .filter(|entry| entry.2 == rel)
            .map(|entry| entry.0.to_string())
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(with_ox(Ox::Candidate), set_of(&["N7", "N8"]));
    assert_eq!(with_ox(Ox::Proves), BTreeSet::new());
    let mut unknown = BTreeSet::from_iter(labels("F", 1, 6));
    unknown.extend(set_of(&["G1", "G2", "W9", "N12"]));
    assert_eq!(with_ox(Ox::Unknown), unknown);
    let mut same = expected.clone();
    for name in with_ox(Ox::Candidate)
        .into_iter()
        .chain(with_ox(Ox::Proves))
        .chain(with_ox(Ox::Unknown))
    {
        same.remove(&name);
    }
    // 75 labels minus 2 Oxc Candidate rows minus 10 Oxc Unknown rows; no row is Oxc Proves (asserted above).
    assert_eq!(same.len(), 75 - 2 - 10);
    assert_eq!(with_ox(Ox::Same), same);

    // (g) The guard kinds.
    let with_kind = |kind: K| {
        all.iter()
            .filter(|entry| entry.1 == kind)
            .map(|entry| entry.0.to_string())
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(
        with_kind(K::Throws),
        set_of(&["C9", "C11", "N22", "W3", "W7"])
    );
    assert_eq!(with_kind(K::ReturnsBool), set_of(&["C19", "L3"]));
    let mut async_bool = BTreeSet::from_iter(labels("C", 15, 18));
    async_bool.extend(labels("N", 29, 35));
    async_bool.extend(set_of(&["C20", "L2"]));
    assert_eq!(with_kind(K::AsyncReturnsBool), async_bool);
    let mut async_throws = expected;
    for name in with_kind(K::Throws)
        .into_iter()
        .chain(with_kind(K::ReturnsBool))
        .chain(with_kind(K::AsyncReturnsBool))
    {
        async_throws.remove(&name);
    }
    assert_eq!(with_kind(K::AsyncThrows), async_throws);
}

#[test]
fn async_repeatable() {
    let mut cells = ROWS
        .iter()
        .flat_map(|row| fixtures::ALL.map(|g| row_cell(row, g)))
        .collect::<Vec<_>>();
    cells.extend(trigger_cells());
    assert_eq!(cells.len(), 66 * 3 + 9 * 3 * 2);
    for cell in &cells {
        let a = cell.exec();
        let b = cell.exec();
        assert_eq!(
            a.outcomes,
            b.outcomes,
            "{} {:?}: repeatable",
            cell.tag(),
            cell.g
        );
    }
}

// Compare the same source and policy on both TypeScript routes.
fn suspension_oxc(cells: &[Cell]) {
    for cell in cells.iter().filter(|c| c.g == Typescript) {
        let states = oxc_source(&cell.source, cell.policy.clone());
        assert!(
            ox_holds(Ox::Same, cell.want, &states),
            "{} Oxc {states:?}",
            cell.label
        );
    }
}

#[test]
fn c13_modeled_loader_control() {
    let cells = fixtures::ALL.map(|g| {
        let (source, module, loader) = if g == Python {
            (format!("from docflow.store import load_document\n{}", py_source("doc = await load_document(x)\nawait require_publisher(user, doc)\npublish(doc)")), "docflow.store", "load_document")
        } else {
            (format!("import {{ loadDocument }} from \"./store\";\n{}", ts_source("doc = await loadDocument(x); await requirePublisher(user, doc); publish(doc);")), "./store", "loadDocument")
        };
        let policy = config(g, K::AsyncThrows, false) + &format!("[[loader]]\ncallee = {{ import = \"{module}\", name = \"{loader}\" }}\nreturns_row = {{ table = \"documents\", key_arg = 0 }}\n");
        Cell { label: "modeled_loader", g, trigger: false, source, policy, want: &[V::E] }
    });
    suspension_oxc(&cells);
    verdicts("c13_modeled_loader_control", &cells);
}

#[test]
fn async_suspension_clobber() {
    verdicts("async_suspension_clobber", &suspension_cells());
}

fn suspension_cells() -> Vec<Cell> {
    enum Model {
        Default,
        Owner,
        Alias,
        Time,
    }
    let mut cells = Vec::new();
    for (label, model, body, want) in [
        (
            "A1",
            Model::Owner,
            "doc.owner; await requirePublisher(user, doc); publish(doc.owner);",
            &[V::ActionMismatch][..],
        ),
        (
            "A3",
            Model::Owner,
            "const p = x(() => x(doc)); doc.owner; await requirePublisher(user, doc); await p; publish(doc.owner);",
            &[V::DynamicAndOpaque][..],
        ),
        (
            "A3b",
            Model::Owner,
            "const p = x(doc); doc.owner; await requirePublisher(user, doc); await p; publish(doc.owner);",
            &[V::DynamicCall][..],
        ),
        (
            "A3c",
            Model::Owner,
            "x(doc); doc.owner; await requirePublisher(user, doc); await k; publish(doc.owner);",
            &[V::DynamicCall][..],
        ),
        (
            "C4",
            Model::Owner,
            "x(doc); doc.owner; await requirePublisher(user, doc); publish(doc.owner);",
            &[V::DynamicCall][..],
        ),
        (
            "C5",
            Model::Owner,
            "const p = x(doc); doc.owner; await requirePublisher(user, doc); other(); publish(doc.owner);",
            &[V::DynamicCall][..],
        ),
        (
            "C7",
            Model::Owner,
            "doc.owner; await requirePublisher(user, doc); await k; publish(doc.owner);",
            &[V::ActionMismatch][..],
        ),
        (
            "C8",
            Model::Default,
            "x(doc); await requirePublisher(user, doc); await k; publish(doc);",
            &[V::DynamicCall][..],
        ),
        (
            "M1",
            Model::Alias,
            "await requirePublisher(user, doc); await k; publish(doc);",
            &[V::MayMutation][..],
        ),
        (
            "M2",
            Model::Alias,
            "x(doc); await requirePublisher(user, doc); publish(doc);",
            &[V::DynamicCall][..],
        ),
        (
            "M3",
            Model::Alias,
            "x(doc); await requirePublisher(user, doc); await k; publish(doc);",
            &[V::DynamicCall][..],
        ),
        (
            "M4",
            Model::Alias,
            "x(doc); const p = requirePublisher(user, doc); await k; await p; publish(doc);",
            &[V::DynamicCall][..],
        ),
        (
            "M5",
            Model::Alias,
            "x(doc); const p = requirePublisher(user, doc); other(); await p; publish(doc);",
            &[V::DynamicCall][..],
        ),
        (
            "M7",
            Model::Time,
            "const p = requirePublisher(user, doc); await k; await p; publish(doc);",
            &[V::MayMutation][..],
        ),
        (
            "M8",
            Model::Time,
            "await requirePublisher(user, doc); await k; publish(doc);",
            &[V::S][..],
        ),
        (
            "M6",
            Model::Alias,
            "const p = requirePublisher(user, doc); await k; await p; publish(doc);",
            &[V::MayMutation][..],
        ),
        (
            "M9",
            Model::Alias,
            "await requirePublisher(user, doc); publish(doc); await k;",
            &[V::E][..],
        ),
        (
            "M10",
            Model::Time,
            "const p = requirePublisher(user, doc); await p; publish(doc); await k;",
            &[V::E][..],
        ),
        (
            "PM9",
            Model::Alias,
            "p = require_publisher(user, doc)\nawait p\npublish(doc)\nawait k",
            &[V::E][..],
        ),
        (
            "PA1",
            Model::Owner,
            "doc.owner\nawait require_publisher(user, doc)\npublish(doc.owner)",
            &[V::ActionMismatch][..],
        ),
        (
            "PA3b",
            Model::Owner,
            "p = x(doc)\ndoc.owner\nawait require_publisher(user, doc)\nawait p\npublish(doc.owner)",
            &[V::DynamicAndOpaque][..],
        ),
        (
            "PC4",
            Model::Owner,
            "x(doc)\ndoc.owner\nawait require_publisher(user, doc)\npublish(doc.owner)",
            &[V::DynamicAndOpaque][..],
        ),
        (
            "PC7",
            Model::Owner,
            "doc.owner\nawait require_publisher(user, doc)\nawait k\npublish(doc.owner)",
            &[V::ActionMismatch][..],
        ),
        (
            "PM2",
            Model::Alias,
            "x(doc)\nawait require_publisher(user, doc)\npublish(doc)",
            &[V::DynamicAndOpaque][..],
        ),
        (
            "PM3",
            Model::Alias,
            "x(doc)\nawait require_publisher(user, doc)\nawait k\npublish(doc)",
            &[V::DynamicAndOpaque][..],
        ),
        (
            "PM4",
            Model::Alias,
            "x(doc)\np = require_publisher(user, doc)\nawait k\nawait p\npublish(doc)",
            &[V::DynamicAndOpaque][..],
        ),
        (
            "PM6",
            Model::Alias,
            "p = require_publisher(user, doc)\nawait k\nawait p\npublish(doc)",
            &[V::MayMutation][..],
        ),
    ] {
        let grammars = if label.starts_with('P') {
            &[Python][..]
        } else {
            &[Typescript, Grammar::Tsx][..]
        };
        for &g in grammars {
            let source = if g == Python {
                py_source(body)
            } else {
                ts_source(body).replace("doc, x, k)", "doc, x, k, other)")
            };
            let source = with_row(g, source, want);
            let mut policy = config(g, K::AsyncThrows, false);
            let triggers = match model {
                Model::Default => None,
                Model::Owner => {
                    policy = policy.replace("arg:1", "arg:1.owner");
                    Some("\"field_write\", \"alias_mutation\"")
                }
                Model::Alias => Some("\"alias_mutation\""),
                Model::Time => Some("\"await\""),
            };
            if let Some(list) = triggers {
                policy += &format!(
                    "[[predicate]]\nname = \"Publisher\"\ninvalidated_by = [{list}]\n[[predicate]]\nname = \"Allowed\"\ninvalidated_by = []\n"
                );
            }
            cells.push(Cell {
                label,
                g,
                trigger: false,
                source,
                policy,
                want,
            });
        }
    }
    assert_eq!(cells.len(), 45);
    cells
}
