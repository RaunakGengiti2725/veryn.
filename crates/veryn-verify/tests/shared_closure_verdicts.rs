//! Verdicts for closures and captures on the shared route.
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

// Expected verdict for each publish sink of the entry owner `run`, in source
// order: E = Resolved(EstablishedUnderModel), S = Resolved(StaticCandidate),
// G = a located gap whose causes are exactly {UnsupportedConstruct},
// U(c) = Checked with state Unknown(c), whose evidence names exactly c.
// A sink inside a closure body belongs to the closure owner, not to `run`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum V {
    E,
    S,
    G,
    U(&'static [UnknownCause]),
}

const DYN: V = V::U(&[UnknownCause::DynamicCall]);
const OPQ: V = V::U(&[UnknownCause::OpaqueCall]);
// The parameter `x` is called with a closure, so `x` may hold it and may be the same
// object as another parameter. A later trusted call that gets a parameter can run it.
const DYN_OPQ: V = V::U(&[UnknownCause::DynamicCall, UnknownCause::OpaqueCall]);
const UNS: V = V::U(&[UnknownCause::UnsupportedConstruct]);
const INTERPROC: V = V::U(&[UnknownCause::InterproceduralNotSupported]);

// A function that the handler makes between the check and the sink may change the loaded row,
// also if nobody calls it.
const MUT: V = V::U(&[UnknownCause::MayMutation]);
// On the shared route a function that is made before the check takes the binding of the row.
const UNB: V = V::U(&[UnknownCause::UnboundResource]);
// The policy binds a field of the guard argument, so the call proves no action.
const GAM: V = V::U(&[UnknownCause::GuardActionMismatch]);

// The guard kind the policy declares for requirePublisher. The entry owner
// `run` is `async` exactly when the kind is AsyncThrows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum K {
    Throws,
    AsyncThrows,
}

// The policy: Plain checks Publisher(user, doc) at publish(doc); Field
// checks Publisher(user, doc.owner) at publish(doc.owner), with a Publisher
// predicate that field writes and alias mutation invalidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum P {
    Plain,
    Field,
}

// Row fields: name, guard kind, policy, TS and TSX body, Python body, TS and
// TSX verdicts, Python verdicts, Oxc states for the TS body. A body of None
// means the shape is not written in that language; its verdict slice is
// empty, and a row without a TS body has no Oxc states.
type Row = (
    &'static str,
    K,
    P,
    Option<&'static str>,
    Option<&'static str>,
    &'static [V],
    &'static [V],
    &'static [V],
);

const ROWS: &[Row] = &[
    (
        "C1 read_closure_before_guard",
        K::Throws,
        P::Plain,
        Some("const f = () => doc;\nrequirePublisher(user, doc);\npublish(doc);"),
        Some("f = lambda: doc\nrequire_publisher(user, doc)\npublish(doc)"),
        &[UNB],
        &[UNB],
        &[V::E],
    ),
    (
        "C2 read_closure_after_guard",
        K::Throws,
        P::Plain,
        Some("requirePublisher(user, doc);\nconst f = () => doc;\npublish(doc);"),
        Some("require_publisher(user, doc)\nf = lambda: doc\npublish(doc)"),
        &[MUT],
        &[MUT],
        &[MUT],
    ),
    (
        "C3 function_expression",
        K::Throws,
        P::Plain,
        Some("requirePublisher(user, doc);\nconst f = function () { return doc; };\npublish(doc);"),
        Some("require_publisher(user, doc)\ndef f():\n    return doc\npublish(doc)"),
        &[MUT],
        &[MUT],
        &[MUT],
    ),
    (
        "C4 nested_declaration",
        K::Throws,
        P::Plain,
        Some("requirePublisher(user, doc);\nfunction f() { return doc; }\npublish(doc);"),
        Some("def f():\n    return doc\nrequire_publisher(user, doc)\npublish(doc)"),
        &[V::G],
        &[UNB],
        &[UNS],
    ),
    (
        "C5 parameter_shadows_capture",
        K::Throws,
        P::Plain,
        Some("requirePublisher(user, doc);\nconst f = (doc) => { doc = x; };\npublish(doc);"),
        Some("require_publisher(user, doc)\ndef f(doc):\n    doc = x\npublish(doc)"),
        &[MUT],
        &[MUT],
        &[MUT],
    ),
    (
        "C6 local_shadows_capture",
        K::Throws,
        P::Plain,
        Some(
            "requirePublisher(user, doc);\nconst f = () => { let doc = x; doc = k; };\npublish(doc);",
        ),
        Some("require_publisher(user, doc)\ndef f():\n    doc = x\n    doc = k\npublish(doc)"),
        &[MUT],
        &[MUT],
        &[MUT],
    ),
    (
        "C7 nested_closure_reads",
        K::Throws,
        P::Plain,
        Some("requirePublisher(user, doc);\nconst f = () => () => doc;\npublish(doc);"),
        Some("require_publisher(user, doc)\nf = lambda: lambda: doc\npublish(doc)"),
        &[MUT],
        &[MUT],
        &[MUT],
    ),
    (
        "C8 sink_inside_closure",
        K::Throws,
        P::Plain,
        Some("requirePublisher(user, doc);\nconst f = () => publish(doc);\npublish(doc);"),
        Some("require_publisher(user, doc)\nf = lambda: publish(doc)\npublish(doc)"),
        &[MUT],
        &[MUT],
        &[MUT, INTERPROC],
    ),
    (
        "C9 guarded_sink_inside_closure",
        K::Throws,
        P::Plain,
        Some(
            "requirePublisher(user, doc);\nconst f = (d) => { requirePublisher(user, d); publish(d); };\npublish(doc);",
        ),
        Some(
            "require_publisher(user, doc)\ndef f(d):\n    require_publisher(user, d)\n    publish(d)\npublish(doc)",
        ),
        &[MUT],
        &[MUT],
        &[MUT, INTERPROC],
    ),
    (
        "C10 async_closure_after_await",
        K::AsyncThrows,
        P::Plain,
        Some("await requirePublisher(user, doc);\nconst f = async () => doc;\npublish(doc);"),
        Some("await require_publisher(user, doc)\nasync def f():\n    return doc\npublish(doc)"),
        &[MUT],
        &[MUT],
        &[MUT],
    ),
    (
        "C11 awaited_closure_after_await",
        K::AsyncThrows,
        P::Plain,
        Some(
            "await requirePublisher(user, doc);\nconst f = async () => { await null; };\nawait f();\npublish(doc);",
        ),
        Some(
            "await require_publisher(user, doc)\nasync def f():\n    await None\nawait f()\npublish(doc)",
        ),
        &[MUT],
        &[MUT],
        &[MUT],
    ),
    (
        "C12 field_closure_captures_other",
        K::Throws,
        P::Field,
        Some(
            "doc.owner;\nrequirePublisher(user, doc);\nconst f = () => user;\npublish(doc.owner);",
        ),
        Some("doc.owner\nrequire_publisher(user, doc)\nf = lambda: user\npublish(doc.owner)"),
        &[GAM],
        &[GAM],
        &[GAM],
    ),
    (
        "C13 field_closure_reads_field",
        K::Throws,
        P::Field,
        Some(
            "doc.owner;\nrequirePublisher(user, doc);\nconst f = () => doc.owner;\npublish(doc.owner);",
        ),
        Some("doc.owner\nrequire_publisher(user, doc)\nf = lambda: doc.owner\npublish(doc.owner)"),
        &[GAM],
        &[GAM],
        &[GAM],
    ),
    (
        "C14 field_opaque_call_without_capture",
        K::Throws,
        P::Field,
        Some("doc.owner;\nrequirePublisher(user, doc);\n(() => 1)();\npublish(doc.owner);"),
        Some("doc.owner\nrequire_publisher(user, doc)\n(lambda: 1)()\npublish(doc.owner)"),
        &[GAM],
        &[GAM],
        &[GAM],
    ),
    (
        "C15 field_closure_before_guard",
        K::Throws,
        P::Field,
        Some("doc.owner;\nconst f = () => doc;\nrequirePublisher(user, doc);\npublish(doc.owner);"),
        Some("doc.owner\nf = lambda: doc\nrequire_publisher(user, doc)\npublish(doc.owner)"),
        &[GAM],
        &[GAM],
        &[GAM],
    ),
    (
        "C16 constant_default",
        K::Throws,
        P::Plain,
        Some("requirePublisher(user, doc);\nconst f = (a = 1) => a;\npublish(doc);"),
        Some("require_publisher(user, doc)\ndef f(a=1):\n    return a\npublish(doc)"),
        &[MUT],
        &[MUT],
        &[MUT],
    ),
    (
        "C17 this_in_function_expression",
        K::Throws,
        P::Plain,
        Some(
            "requirePublisher(user, doc);\nconst f = function () { return this; };\npublish(doc);",
        ),
        None,
        &[MUT],
        &[],
        &[MUT],
    ),
    (
        "N1 guard_in_uncalled_closure",
        K::Throws,
        P::Plain,
        Some("const f = () => requirePublisher(user, doc);\npublish(doc);"),
        Some("f = lambda: require_publisher(user, doc)\npublish(doc)"),
        &[V::S],
        &[V::S],
        &[V::S],
    ),
    (
        "N2 guard_in_called_function_expression",
        K::Throws,
        P::Plain,
        Some("const f = function () { requirePublisher(user, doc); };\nf();\npublish(doc);"),
        Some("def f():\n    require_publisher(user, doc)\nf()\npublish(doc)"),
        &[DYN],
        &[DYN],
        &[OPQ],
    ),
    (
        "N3 guard_in_called_declaration",
        K::Throws,
        P::Plain,
        Some("f();\npublish(doc);\nfunction f() { requirePublisher(user, doc); }"),
        Some("(lambda: require_publisher(user, doc))()\npublish(doc)"),
        &[DYN],
        &[DYN],
        &[OPQ],
    ),
    (
        "N4 guard_in_callback",
        K::Throws,
        P::Plain,
        Some("x(() => requirePublisher(user, doc));\npublish(doc);"),
        Some("x(lambda: require_publisher(user, doc))\npublish(doc)"),
        &[DYN],
        &[DYN],
        &[DYN],
    ),
    (
        "N5 guard_in_then_callback",
        K::Throws,
        P::Plain,
        Some("k.then(() => requirePublisher(user, doc));\npublish(doc);"),
        Some("k.add_done_callback(lambda _: require_publisher(user, doc))\npublish(doc)"),
        &[OPQ],
        &[OPQ],
        &[OPQ],
    ),
    (
        "N6 guard_on_closure_parameter",
        K::Throws,
        P::Plain,
        Some("const f = (d) => requirePublisher(user, d);\nf(doc);\npublish(doc);"),
        Some("f = lambda d: require_publisher(user, d)\nf(doc)\npublish(doc)"),
        &[DYN],
        &[DYN],
        &[OPQ],
    ),
    (
        "N7 guard_in_returning_closure",
        K::Throws,
        P::Plain,
        Some(
            "const f = (u, d) => { requirePublisher(u, d); return d; };\nconst d = f(user, doc);\npublish(d);",
        ),
        Some(
            "def f(u, d):\n    require_publisher(u, d)\n    return d\nd = f(user, doc)\npublish(d)",
        ),
        &[DYN],
        &[DYN],
        // The helper returns its parameter, so its same-file summary is declined (it may alias caller memory) and recorded as InterproceduralNotSupported; the call stays opaque.
        &[V::U(&[
            UnknownCause::InterproceduralNotSupported,
            UnknownCause::OpaqueCall,
        ])],
    ),
    (
        "N8 destructuring_rebind_called",
        K::Throws,
        P::Plain,
        Some("requirePublisher(user, doc);\nconst f = () => { [doc] = x; };\nf();\npublish(doc);"),
        Some(
            "require_publisher(user, doc)\ndef f():\n    nonlocal doc\n    doc += x\nf()\npublish(doc)",
        ),
        &[V::G],
        &[V::G],
        &[UNS],
    ),
    (
        "N9 nested_rebind_called",
        K::Throws,
        P::Plain,
        Some(
            "requirePublisher(user, doc);\nconst f = () => () => { doc = x; };\nf()();\npublish(doc);",
        ),
        Some(
            "require_publisher(user, doc)\ndef f():\n    def g():\n        nonlocal doc\n        doc = x\n    return g\nf()()\npublish(doc)",
        ),
        &[V::G],
        &[V::G],
        &[UNS],
    ),
    (
        "N10 sink_on_closure_result",
        K::Throws,
        P::Plain,
        Some("requirePublisher(user, doc);\nconst f = () => 1;\npublish(f());"),
        Some("require_publisher(user, doc)\nf = lambda: 1\npublish(f())"),
        &[V::S],
        &[V::S],
        &[V::S],
    ),
    (
        "N11 update_rebind_called",
        K::Throws,
        P::Plain,
        Some("requirePublisher(user, doc);\nconst f = () => { doc++; };\nf();\npublish(doc);"),
        None,
        &[V::G],
        &[],
        &[UNS],
    ),
    (
        "N12 async_guard_closure_not_awaited",
        K::AsyncThrows,
        P::Plain,
        Some("const f = async () => { await requirePublisher(user, doc); };\nf();\npublish(doc);"),
        Some("async def f():\n    await require_publisher(user, doc)\nf()\npublish(doc)"),
        &[DYN],
        &[DYN],
        &[OPQ],
    ),
    (
        "N13 async_guard_closure_awaited",
        K::AsyncThrows,
        P::Plain,
        Some(
            "const f = async () => { await requirePublisher(user, doc); };\nawait f();\npublish(doc);",
        ),
        Some("async def f():\n    await require_publisher(user, doc)\nawait f()\npublish(doc)"),
        &[DYN],
        &[DYN],
        &[OPQ],
    ),
    (
        "N14 guard_promise_awaited_in_closure",
        K::AsyncThrows,
        P::Plain,
        Some(
            "const p = requirePublisher(user, doc);\nconst f = async () => { await null; };\nawait f();\npublish(doc);",
        ),
        Some(
            "p = require_publisher(user, doc)\nasync def f():\n    await None\nawait f()\npublish(doc)",
        ),
        &[V::S],
        &[V::S],
        &[V::S],
    ),
    (
        "N15 guard_in_awaited_callback",
        K::AsyncThrows,
        P::Plain,
        Some("await k.then(() => requirePublisher(user, doc));\npublish(doc);"),
        Some("await x(lambda: require_publisher(user, doc))\npublish(doc)"),
        &[OPQ],
        &[DYN],
        &[OPQ],
    ),
    (
        "N16 async_guard_on_closure_parameter",
        K::AsyncThrows,
        P::Plain,
        Some(
            "const f = async (d) => { await requirePublisher(user, d); };\nawait f(doc);\npublish(doc);",
        ),
        Some("async def f(d):\n    await require_publisher(user, d)\nawait f(doc)\npublish(doc)"),
        &[DYN],
        &[DYN],
        &[OPQ],
    ),
    (
        "N17 async_rebind_called",
        K::AsyncThrows,
        P::Plain,
        Some(
            "await requirePublisher(user, doc);\nconst f = async () => { doc = x; };\nawait f();\npublish(doc);",
        ),
        Some(
            "await require_publisher(user, doc)\nasync def f():\n    nonlocal doc\n    doc = x\nawait f()\npublish(doc)",
        ),
        &[V::G],
        &[V::G],
        &[UNS],
    ),
    (
        "N18 field_capture_passed_to_call",
        K::Throws,
        P::Field,
        Some("doc.owner;\nrequirePublisher(user, doc);\nx(() => doc);\npublish(doc.owner);"),
        Some("doc.owner\nrequire_publisher(user, doc)\nx(lambda: doc)\npublish(doc.owner)"),
        &[DYN_OPQ],
        &[DYN_OPQ],
        &[DYN],
    ),
    (
        "N19 field_write_through_closure_alias",
        K::Throws,
        P::Field,
        Some(
            "doc.owner;\nrequirePublisher(user, doc);\nconst f = () => { doc.owner = x; };\nconst g = f;\ng();\npublish(doc.owner);",
        ),
        Some(
            "doc.owner\nrequire_publisher(user, doc)\ndef f():\n    doc.owner = x\ng = f\ng()\npublish(doc.owner)",
        ),
        &[V::G],
        &[V::G],
        &[DYN],
    ),
    (
        "N20 field_capture_then_opaque_call",
        K::Throws,
        P::Field,
        Some(
            "doc.owner;\nrequirePublisher(user, doc);\nconst f = () => doc;\nx();\npublish(doc.owner);",
        ),
        Some("doc.owner\nrequire_publisher(user, doc)\nf = lambda: doc\nx()\npublish(doc.owner)"),
        &[DYN],
        &[DYN],
        &[DYN],
    ),
    (
        "N21 field_write_closure_before_guard",
        K::Throws,
        P::Field,
        Some(
            "doc.owner;\nconst f = () => { doc.owner = x; };\nrequirePublisher(user, doc);\nf();\npublish(doc.owner);",
        ),
        Some(
            "doc.owner\ndef f():\n    doc.owner = x\nrequire_publisher(user, doc)\nf()\npublish(doc.owner)",
        ),
        &[V::G],
        &[V::G],
        &[OPQ],
    ),
    (
        "N22 field_write_in_foreach_callback",
        K::Throws,
        P::Field,
        Some(
            "doc.owner;\nrequirePublisher(user, doc);\nk.forEach(() => { doc.owner = x; });\npublish(doc.owner);",
        ),
        Some("doc.owner\nrequire_publisher(user, doc)\nk.append(lambda: doc)\npublish(doc.owner)"),
        &[V::G],
        &[OPQ],
        &[OPQ],
    ),
    (
        "N23 field_write_in_nested_closure",
        K::Throws,
        P::Field,
        Some(
            "doc.owner;\nrequirePublisher(user, doc);\nconst f = () => () => { doc.owner = x; };\nf()();\npublish(doc.owner);",
        ),
        Some(
            "doc.owner\nrequire_publisher(user, doc)\ndef f():\n    def g():\n        doc.owner = x\n    return g\nf()()\npublish(doc.owner)",
        ),
        &[V::G],
        &[V::G],
        // f is summarized (no effects, returns a fresh closure), so the opaque cause goes away; the dynamic call on its result keeps the row Unknown.
        &[DYN],
    ),
    (
        "N24 field_write_through_captured_alias",
        K::Throws,
        P::Field,
        Some(
            "doc.owner;\nrequirePublisher(user, doc);\nconst d = doc;\nconst f = () => { d.owner = x; };\nf();\npublish(doc.owner);",
        ),
        Some(
            "doc.owner\nrequire_publisher(user, doc)\nd = doc\ndef f():\n    d.owner = x\nf()\npublish(doc.owner)",
        ),
        &[V::G],
        &[V::G],
        &[OPQ],
    ),
    (
        "N25 field_write_on_closure_parameter",
        K::Throws,
        P::Field,
        Some(
            "doc.owner;\nrequirePublisher(user, doc);\nconst f = (o) => { o.owner = x; };\nf(doc);\npublish(doc.owner);",
        ),
        Some(
            "doc.owner\nrequire_publisher(user, doc)\ndef f(o):\n    o.owner = x\nf(doc)\npublish(doc.owner)",
        ),
        &[V::G],
        &[V::G],
        &[OPQ],
    ),
    (
        "N26 field_capture_before_guard_then_call",
        K::Throws,
        P::Field,
        Some(
            "doc.owner;\nconst f = () => doc;\nrequirePublisher(user, doc);\nx();\npublish(doc.owner);",
        ),
        Some("doc.owner\nf = lambda: doc\nrequire_publisher(user, doc)\nx()\npublish(doc.owner)"),
        &[DYN],
        &[DYN],
        &[DYN],
    ),
    (
        "L1 called_read_closure",
        K::Throws,
        P::Plain,
        Some("requirePublisher(user, doc);\nconst f = () => doc;\nf();\npublish(doc);"),
        Some("require_publisher(user, doc)\nf = lambda: doc\nf()\npublish(doc)"),
        &[DYN],
        &[DYN],
        &[OPQ],
    ),
    // SH-TAINT B rule 5: the Python `f = lambda: doc` in the loop body is a
    // lexical gap owned by `run`, so the Python sink is a gap (no gap-free
    // form keeps the closure).
    (
        "L2 closure_in_for_of",
        K::Throws,
        P::Plain,
        Some(
            "for (const i of k) { const f = () => doc; }\nrequirePublisher(user, doc);\npublish(doc);",
        ),
        Some("for i in k:\n    f = lambda: doc\nrequire_publisher(user, doc)\npublish(doc)"),
        &[UNB],
        &[V::G],
        &[UNB],
    ),
    (
        "L3 closure_captures_loop_variable",
        K::Throws,
        P::Plain,
        Some(
            "for (const i of k) { const f = () => i; }\nrequirePublisher(user, doc);\npublish(doc);",
        ),
        Some("for i in k:\n    f = lambda: i\nrequire_publisher(user, doc)\npublish(doc)"),
        &[V::G],
        &[V::G],
        &[UNS],
    ),
    (
        "L4 read_closure_passed_to_call",
        K::Throws,
        P::Plain,
        Some("requirePublisher(user, doc);\nx(() => doc);\npublish(doc);"),
        Some("require_publisher(user, doc)\nx(lambda: doc)\npublish(doc)"),
        &[DYN_OPQ],
        &[DYN_OPQ],
        &[DYN],
    ),
    (
        "L5 closure_in_try",
        K::Throws,
        P::Plain,
        Some(
            "try {\n  requirePublisher(user, doc);\n  const f = () => doc;\n} catch (e) {\n  return;\n}\npublish(doc);",
        ),
        Some(
            "try:\n    require_publisher(user, doc)\n    f = lambda: doc\nexcept Exception:\n    return\npublish(doc)",
        ),
        &[MUT],
        &[MUT],
        &[MUT],
    ),
    (
        "L6 generator_closure",
        K::Throws,
        P::Plain,
        Some("requirePublisher(user, doc);\nconst f = function* () { yield doc; };\npublish(doc);"),
        Some("require_publisher(user, doc)\ndef f():\n    yield doc\npublish(doc)"),
        &[MUT],
        &[MUT],
        &[MUT],
    ),
    (
        "L7 non_constant_default",
        K::Throws,
        P::Plain,
        Some("requirePublisher(user, doc);\nconst f = (a = x()) => a;\npublish(doc);"),
        Some("require_publisher(user, doc)\ndef f(a=x()):\n    return a\npublish(doc)"),
        &[MUT],
        &[V::G],
        &[MUT],
    ),
    (
        "L8 async_generator_closure",
        K::AsyncThrows,
        P::Plain,
        Some(
            "await requirePublisher(user, doc);\nconst f = async function* () { yield doc; };\npublish(doc);",
        ),
        Some("await require_publisher(user, doc)\nasync def f():\n    yield doc\npublish(doc)"),
        &[MUT],
        &[MUT],
        &[MUT],
    ),
    (
        "L9 field_called_closure_captures_other",
        K::Throws,
        P::Field,
        Some(
            "doc.owner;\nrequirePublisher(user, doc);\nconst f = () => user;\nf();\npublish(doc.owner);",
        ),
        Some("doc.owner\nrequire_publisher(user, doc)\nf = lambda: user\nf()\npublish(doc.owner)"),
        &[DYN],
        &[DYN],
        &[OPQ],
    ),
    (
        "X1 later_definition",
        K::Throws,
        P::Plain,
        Some("requirePublisher(user, doc);\nconst f = () => doc;\ndoc = x;\npublish(doc);"),
        Some("require_publisher(user, doc)\nf = lambda: doc\ndoc = x\npublish(doc)"),
        &[V::G],
        &[V::G],
        &[UNS],
    ),
    (
        "X2 later_definition_on_back_edge",
        K::Throws,
        P::Plain,
        Some(
            "let d = doc;\nfor (const i of k) {\n  if (i) { d = x; } else { const f = () => d; }\n}\nrequirePublisher(user, d);\npublish(d);",
        ),
        Some(
            "d = doc\nfor i in k:\n    if i:\n        d = x\n    else:\n        f = lambda: d\nrequire_publisher(user, d)\npublish(d)",
        ),
        &[V::G],
        &[V::G],
        &[UNS],
    ),
    (
        "X3 later_definition_in_catch",
        K::Throws,
        P::Plain,
        Some(
            "let d = doc;\ntry {\n  const f = () => d;\n  x();\n} catch (e) {\n  d = k;\n}\nrequirePublisher(user, d);\npublish(d);",
        ),
        Some(
            "d = doc\ntry:\n    f = lambda: d\n    x()\nexcept Exception:\n    d = k\nrequire_publisher(user, d)\npublish(d)",
        ),
        &[V::G],
        &[V::G],
        &[UNS],
    ),
    (
        "X4 uninitialized_capture",
        K::Throws,
        P::Plain,
        Some("const f = () => d;\nlet d = doc;\nrequirePublisher(user, d);\npublish(d);"),
        Some("f = lambda: d\nd = doc\nrequire_publisher(user, d)\npublish(d)"),
        &[V::G],
        &[V::G],
        &[UNS],
    ),
    (
        "X5 declaration_reads_later_binding",
        K::Throws,
        P::Plain,
        Some("function f() { return d; }\nlet d = doc;\nrequirePublisher(user, d);\npublish(d);"),
        Some("def f():\n    return d\nd = doc\nrequire_publisher(user, d)\npublish(d)"),
        &[V::G],
        &[V::G],
        &[UNS],
    ),
    (
        "X6 direct_eval",
        K::Throws,
        P::Plain,
        Some("requirePublisher(user, doc);\nconst f = () => eval(x);\npublish(doc);"),
        Some("require_publisher(user, doc)\nf = lambda: eval(x)\npublish(doc)"),
        &[V::G],
        &[V::G],
        &[DYN],
    ),
    (
        "X7 rebind_not_called",
        K::Throws,
        P::Plain,
        Some("requirePublisher(user, doc);\nconst f = () => { doc = x; };\npublish(doc);"),
        Some("require_publisher(user, doc)\ndef f():\n    nonlocal doc\n    doc = x\npublish(doc)"),
        &[V::G],
        &[V::G],
        &[UNS],
    ),
    (
        "X8 later_definition_in_loop_body",
        K::Throws,
        P::Plain,
        Some(
            "let d = doc;\nwhile (k) {\n  const f = () => d;\n  d = x;\n}\nrequirePublisher(user, d);\npublish(d);",
        ),
        Some(
            "d = doc\nwhile k:\n    f = lambda: d\n    d = x\nrequire_publisher(user, d)\npublish(d)",
        ),
        &[V::G],
        &[V::G],
        &[UNS],
    ),
    (
        "G1 object_method_or_class_body",
        K::Throws,
        P::Plain,
        Some("requirePublisher(user, doc);\nconst o = { m() { return doc; } };\npublish(doc);"),
        Some(
            "require_publisher(user, doc)\nclass C:\n    def m(self):\n        return doc\npublish(doc)",
        ),
        &[MUT],
        &[V::G],
        &[MUT],
    ),
    (
        "G2 decorated_nested_def",
        K::Throws,
        P::Plain,
        None,
        Some("require_publisher(user, doc)\n@x\ndef f():\n    return doc\npublish(doc)"),
        &[],
        &[V::G],
        &[],
    ),
    (
        "G3 global_in_nested_def",
        K::Throws,
        P::Plain,
        None,
        Some("require_publisher(user, doc)\ndef f():\n    global y\n    y = doc\npublish(doc)"),
        &[],
        &[V::G],
        &[],
    ),
    (
        "G4 arguments_in_arrow",
        K::Throws,
        P::Plain,
        Some("requirePublisher(user, doc);\nconst f = () => arguments;\npublish(doc);"),
        None,
        &[V::G],
        &[],
        &[MUT],
    ),
];

// The Oxc route also reports the sink inside the closure body as an
// obligation of the entry; the shared adapter checks only the entry owner's
// own sinks.
const EXTRA_OXC: [&str; 2] = ["C8", "C9"];

const EUM: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const CANDIDATE: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);

// The Field policy's Publisher predicate: field writes and alias mutation
// invalidate the fact.
const FIELD_PREDICATE: &str =
    "[[predicate]]\nname = \"Publisher\"\ninvalidated_by = [\"field_write\", \"alias_mutation\"]\n";

/// The label of a row: the first word of its name.
fn label(name: &str) -> &str {
    name.split(' ').next().expect("a row name has a label")
}

/// The fixture policy with the guard kind and the checked argument chosen by
/// `k` and `p`.
fn config(g: Grammar, k: K, p: P) -> String {
    let base = fixtures::policy(g);
    assert!(
        base.contains("kind = \"throws\""),
        "the fixture policy declares a throws guard"
    );
    assert_eq!(
        base.matches("arg:1").count(),
        1,
        "the fixture policy names arg:1 exactly once"
    );
    let mut text = match k {
        K::Throws => base,
        K::AsyncThrows => base.replace("kind = \"throws\"", "kind = \"async_throws\""),
    };
    if p == P::Field {
        text = text.replace("arg:1", "arg:1.owner");
        text.push_str(FIELD_PREDICATE);
    }
    text
}

/// The rows of right programs. They load the row that they check, since an object of the caller
/// has no proof. The function in them costs the proof where it stands. `proving` moves it.
fn right(tag: &str) -> bool {
    tag.starts_with('C') || ["L2", "L5", "L6", "L7", "L8", "G1", "G4"].contains(&tag)
}

fn row_source(tag: &str, g: Grammar, body: &str, k: K) -> String {
    let text = if g == Python {
        py_source(body, k)
    } else {
        ts_source(body, k)
    };
    if right(tag) {
        fixtures::loaded(g, &text)
    } else {
        text
    }
}

fn ts_source(body: &str, k: K) -> String {
    let a = if k == K::AsyncThrows { "async " } else { "" };
    format!(
        "import {{ requirePublisher }} from \"./auth\";\nimport {{ publish }} from \"./store\";\nexport {a}function run(user, doc, x, k) {{\n  {body}\n}}\n"
    )
}

fn py_source(body: &str, k: K) -> String {
    let a = if k == K::AsyncThrows { "async " } else { "" };
    format!(
        "from docflow.auth import require_publisher\nfrom docflow.store import publish\n{a}def run(user, doc, x, k):\n    {}\n",
        body.replace('\n', "\n    ")
    )
}

/// One row in one grammar, with its expected verdicts.
struct Cell {
    label: &'static str,
    g: Grammar,
    source: String,
    policy: String,
    want: &'static [V],
}

impl Cell {
    fn exec(&self) -> Run {
        run(self.g, fixtures::path(self.g), &self.source, &self.policy)
    }
}

/// The cell of `row` in grammar `g`, or None when the row has no body in
/// that language.
fn row_cell(row: &Row, g: Grammar) -> Option<Cell> {
    let (name, k, p, ts, py, want_ts, want_py, _) = *row;
    let (source, want) = if g == Python {
        (row_source(label(name), g, py?, k), want_py)
    } else {
        (row_source(label(name), g, ts?, k), want_ts)
    };
    Some(Cell {
        label: label(name),
        g,
        source,
        policy: config(g, k, p),
        want,
    })
}

/// The policy of a row, with the whole row checked and sent. A `Field` row keeps its predicate,
/// so a field write still takes the fact away.
fn whole_config(g: Grammar, k: K, p: P) -> String {
    let mut text = config(g, k, P::Plain);
    if p == P::Field {
        text.push_str(FIELD_PREDICATE);
    }
    text
}

/// The right program of `row` with its function made after the sink, and its twin without the
/// check. None when the row has no body in that language.
fn proving(row: &Row, g: Grammar) -> Option<[String; 2]> {
    let (name, k, _, ts, py, ..) = *row;
    let tag = label(name);
    assert!(
        right(tag),
        "{name}: only a right program has a proving form"
    );
    let body = if g == Python { py? } else { ts? };
    let (mut checked, unchecked);
    if tag == "L5" {
        // The check stands in the `try`, and its twin goes on after a failed check.
        let made = if g == Python {
            "    f = lambda: doc\n"
        } else {
            "  const f = () => doc;\n"
        };
        assert_eq!(body.matches(made).count(), 1, "{name}");
        assert_eq!(body.matches("return").count(), 1, "{name}");
        checked = format!("{}\n{}", body.replace(made, ""), made.trim());
        unchecked = if g == Python {
            checked.replace("return", "pass")
        } else {
            checked.replace("return;", "")
        };
    } else {
        let is_check = |line: &&str| {
            let call = line.strip_prefix("await ").unwrap_or(line);
            [
                "requirePublisher(user, doc);",
                "require_publisher(user, doc)",
            ]
            .contains(&call)
        };
        let is_sink = |line: &&str| line.trim_end_matches(';').starts_with("publish(doc");
        let is_read = |line: &&str| line.trim_end_matches(';') == "doc.owner";
        let lines = body.lines().collect::<Vec<_>>();
        let one = |pick: &dyn Fn(&&str) -> bool| {
            let found = lines.iter().copied().filter(pick).collect::<Vec<_>>();
            assert_eq!(found.len(), 1, "{name} {g:?}");
            found[0]
        };
        let sink = one(&is_sink).replace("doc.owner", "doc");
        let mut rest = lines
            .iter()
            .copied()
            .filter(|line| !is_check(line) && !is_sink(line) && !is_read(line))
            .collect::<Vec<_>>()
            .join("\n");
        if tag == "C4" && g != Python {
            // A declaration is hoisted over the load, so it cannot capture the row.
            assert_eq!(rest.matches("return doc;").count(), 1, "{name}");
            rest = rest.replace("return doc;", "return user;");
        }
        let read = lines.iter().copied().find(is_read);
        let read = read.map_or(String::new(), |line| format!("{line}\n"));
        checked = format!("{read}{}\n{sink}\n{rest}", one(&is_check));
        unchecked = format!("{read}{sink}\n{rest}");
    }
    checked = row_source(tag, g, &checked, k);
    Some([checked, row_source(tag, g, &unchecked, k)])
}

fn all_cells(row: &Row) -> Vec<Cell> {
    fixtures::ALL
        .into_iter()
        .filter_map(|g| row_cell(row, g))
        .collect()
}

/// Every cell of every row whose label starts with `lead`.
fn row_cells(test: &str, lead: char, rows: usize, cells: usize) -> Vec<Cell> {
    let picked = ROWS
        .iter()
        .filter(|row| row.0.starts_with(lead))
        .collect::<Vec<_>>();
    assert_eq!(picked.len(), rows, "{test}: row count");
    let out = picked.into_iter().flat_map(all_cells).collect::<Vec<_>>();
    assert_eq!(out.len(), cells, "{test}: cell count");
    out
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
        cell.label,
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
                assert!(!is_eum(o), "FALSE PROOF {} {:?}", cell.label, cell.g);
            }
        }
    }
}

/// Checks every outcome of `r` against the exact meaning of its expected `V`.
fn check(cell: &Cell, r: &Run) {
    let g = cell.g;
    let tag = cell.label;
    assert_eq!(
        r.outcomes.len(),
        cell.want.len(),
        "{tag} {g:?} outcome count"
    );
    for (i, (o, v)) in r.outcomes.iter().zip(cell.want).enumerate() {
        let at = format!("{tag} {g:?} outcome {i}");
        if *v == V::G {
            let Outcome::Gap { site, causes } = o else {
                panic!("{at}: expected Gap, got {o:?}");
            };
            assert_eq!(
                causes,
                &BTreeSet::from([UnknownCause::UnsupportedConstruct]),
                "{at}: causes"
            );
            assert_eq!(site.callee_hint(), "publish", "{at}: gap callee");
            assert_eq!(site.function().qualified_symbol(), "run", "{at}: owner");
            continue;
        }
        let Outcome::Checked { site, task, .. } = o else {
            panic!("{at}: expected Checked, got {o:?}");
        };
        assert_eq!(site.function().qualified_symbol(), "run", "{at}: owner");
        let log = task.ledger.evidence_log().collect::<Vec<_>>();
        assert_eq!(log.len(), 1, "{at}: evidence entries");
        let body = log[0].body();
        match v {
            V::E => {
                assert_eq!(task.state, EUM, "{at}");
                assert!(body.unknown_causes.is_empty(), "{at}: unknown causes");
                assert!(body.path_witness.is_none(), "{at}: path witness");
                assert_eq!(body.fact_origins.len(), 1, "{at}: fact origins");
            }
            V::S => {
                assert_eq!(task.state, CANDIDATE, "{at}");
                assert!(body.unknown_causes.is_empty(), "{at}: unknown causes");
                assert!(body.fact_origins.is_empty(), "{at}: fact origins");
                let steps = body.path_witness.as_ref().map_or(0, |w| w.steps.len());
                assert!(steps >= 1, "{at}: path witness steps");
            }
            V::U(c) => {
                assert_eq!(task.state, TaskState::Unknown(c.to_vec()), "{at}");
                let want = c.iter().cloned().collect::<BTreeSet<_>>();
                assert_eq!(body.unknown_causes, want, "{at}: unknown causes");
                assert!(body.path_witness.is_none(), "{at}: path witness");
                assert!(body.fact_origins.is_empty(), "{at}: fact origins");
            }
            V::G => unreachable!("handled above"),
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
fn closure_controls() {
    verdicts(
        "closure_controls",
        &row_cells("closure_controls", 'C', 17, 50),
    );
}

#[test]
fn closure_never_prove() {
    verdicts(
        "closure_never_prove",
        &row_cells("closure_never_prove", 'N', 26, 77),
    );
}

/// Every right program of the table has a form that proves: the same function, made after the
/// sink. The same text without the check is a finding, so the check alone carries the proof.
/// These rows load with a plain call. A function that captures an awaited row costs the proof
/// after the sink too, on TSX and Python.
#[test]
fn closure_controls_prove_with_the_function_after_the_sink() {
    verdicts("closure_controls_prove", &proving_cells(true));
    verdicts("closure_controls_without_check", &proving_cells(false));
    let mut rows = 0;
    for row in ROWS.iter().filter(|row| right(label(row.0))) {
        let (name, k, p, .., want_ox) = *row;
        rows += 1;
        let policy = whole_config(Typescript, k, p);
        let [checked, unchecked] = proving(row, Typescript).expect("a right program has a TS body");
        for (text, first) in [(checked, EUM), (unchecked, CANDIDATE)] {
            let mut want = vec![first];
            want.extend(want_ox[1..].iter().map(|v| oxc_state(name, *v)));
            assert_eq!(oxc(&text, policy.clone()), want, "{name}: {text}");
        }
    }
    assert_eq!(rows, 24, "right programs");
}

/// The proving form of every right program, or its twin without the check.
fn proving_cells(with_check: bool) -> Vec<Cell> {
    let mut cells = Vec::new();
    for row in ROWS.iter().filter(|row| right(label(row.0))) {
        let (name, k, p, _, _, want_ts, want_py, _) = *row;
        for g in fixtures::ALL {
            let Some([checked, unchecked]) = proving(row, g) else {
                continue;
            };
            let gap = *(if g == Python { want_py } else { want_ts }) == [V::G];
            let hoisted = label(name) == "C4" && g != Python;
            cells.push(Cell {
                label: label(name),
                g,
                source: if with_check { checked } else { unchecked },
                policy: whole_config(g, k, p),
                want: match (gap && !hoisted, with_check) {
                    // A gap of the lexical scope stays one wherever the function stands.
                    (true, _) => &[V::G],
                    // A hoisted declaration is made before the check wherever it stands.
                    (_, true) if hoisted => &[UNB],
                    (_, true) => &[V::E],
                    (_, false) => &[V::S],
                },
            });
        }
    }
    assert_eq!(cells.len(), 24 * 2 + 22, "proving cells");
    cells
}

/// No false proof with a loaded row either, with the whole row checked and sent. Most of these
/// rows make a function before the sink, and that alone costs the proof here. The twins without
/// the check in `closure_controls_prove_with_the_function_after_the_sink` show a harm alone.
#[test]
fn closure_never_prove_with_a_loaded_row() {
    let mut runs = 0;
    for row in ROWS.iter().filter(|row| row.0.starts_with('N')) {
        let (name, k, p, ts, py, ..) = *row;
        for g in fixtures::ALL {
            let Some(body) = (if g == Python { py } else { ts }) else {
                continue;
            };
            let body = body.replace("publish(doc.owner)", "publish(doc)");
            let text = if g == Python {
                py_source(&body, k)
            } else {
                ts_source(&body, k)
            };
            let text = fixtures::loaded(g, &text);
            let policy = whole_config(g, k, p);
            let r = run(g, fixtures::path(g), &text, &policy);
            assert_eq!(r.outcomes.len(), 1, "{name} {g:?}");
            assert!(!is_eum(&r.outcomes[0]), "FALSE PROOF {name} {g:?}: {text}");
            runs += 1;
            if g == Typescript {
                let states = oxc(&text, policy);
                assert!(!states.is_empty(), "{name}: no Oxc state");
                assert!(!states.contains(&EUM), "OXC FALSE PROOF {name}: {text}");
            }
        }
    }
    assert_eq!(runs, 77, "loaded cells");
}

// Precision limits, not soundness pins: for example, calling a closure that
// only reads its captures is a dynamic call and makes the sink Unknown.
#[test]
fn closure_limitations() {
    verdicts(
        "closure_limitations",
        &row_cells("closure_limitations", 'L', 9, 27),
    );
}

#[test]
fn closure_stops() {
    let cells = row_cells("closure_stops", 'X', 8, 24);
    for cell in &cells {
        assert!(
            cell.want.iter().all(|v| *v == V::G),
            "{} {:?}: every stop cell is a gap",
            cell.label,
            cell.g
        );
    }
    verdicts("closure_stops", &cells);
}

#[test]
fn closure_deferred_gaps() {
    let cells = row_cells("closure_deferred_gaps", 'G', 4, 7);
    let mut lowered = 0;
    for cell in &cells {
        if cell.label == "G1" && matches!(cell.g, Typescript | Grammar::Tsx) {
            assert_eq!(cell.want, &[MUT]);
            lowered += 1;
        } else {
            assert!(
                cell.want.iter().all(|v| *v == V::G),
                "{} {:?}: every deferred cell is a gap",
                cell.label,
                cell.g
            );
        }
    }
    assert_eq!(lowered, 2);
    verdicts("closure_deferred_gaps", &cells);
}

type Step = (u32, u32, &'static str);

// Exact witness steps: label, TS and TSX steps, Python steps.
const PINS: &[(&str, &[Step], &[Step])] = &[
    (
        "N1",
        &[(5, 1, "no derivation for doc#0")],
        &[(5, 5, "no derivation for doc#0")],
    ),
    (
        "N10",
        &[(6, 1, "no derivation for %t#5")],
        &[(6, 5, "no derivation for %t#5")],
    ),
    (
        "N14",
        &[(7, 1, "no derivation for doc#0")],
        &[(8, 5, "no derivation for doc#0")],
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
fn closure_failure_sites() {
    let mut cells = Vec::new();
    let mut want = Vec::new();
    for (pin, ts, py) in PINS {
        let row = ROWS
            .iter()
            .find(|row| label(row.0) == *pin)
            .expect("a pinned row exists");
        for g in fixtures::ALL {
            cells.push(row_cell(row, g).expect("a pinned row has a body in every language"));
            want.push(if g == Python { *py } else { *ts });
        }
    }
    let runs = verdicts("closure_failure_sites", &cells);
    let mut checked = 0;
    for ((cell, r), steps) in cells.iter().zip(&runs).zip(want) {
        let at = format!("{} {:?}", cell.label, cell.g);
        assert_eq!(r.outcomes.len(), 1, "{at}: outcome count");
        let got = witness(&r.outcomes[0]);
        writeln!(
            std::io::stdout().lock(),
            "{:?} closure_failure_sites {} witness {got:?}",
            cell.g,
            cell.label
        )
        .unwrap();
        let steps = steps
            .iter()
            .map(|(l, c, n)| (*l, *c, (*n).to_string()))
            .collect::<Vec<_>>();
        assert_eq!(got, steps, "{at}: witness steps");
        checked += 1;
    }
    assert_eq!(checked, 9, "witness cells checked");
}

fn oxc(text: &str, policy: String) -> Vec<TaskState> {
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

/// The Oxc state that an expected `V` in the Oxc field stands for.
// The closure, or the function that is called, holds a caller object here, so
// running it may change any other parameter. The rows with the same labels in
// the main table give nothing of the caller away and keep their verdict.
// Label, guard kind, policy, TS body, Python body, shared and Oxc verdict.
type Given = (&'static str, K, P, &'static str, &'static str, V, V);
const GIVEN: &[Given] = &[
    (
        "C11",
        K::AsyncThrows,
        P::Plain,
        "await requirePublisher(user, doc);\nconst f = async () => { await x; };\nawait f();\npublish(doc);",
        "await require_publisher(user, doc)\nasync def f():\n    await x\nawait f()\npublish(doc)",
        V::U(&[UnknownCause::DynamicCall]),
        V::U(&[UnknownCause::OpaqueCall]),
    ),
    (
        "C14",
        K::Throws,
        P::Field,
        "doc.owner;\nrequirePublisher(user, doc);\nx();\npublish(doc.owner);",
        "doc.owner\nrequire_publisher(user, doc)\nx()\npublish(doc.owner)",
        V::U(&[UnknownCause::DynamicCall]),
        V::U(&[UnknownCause::DynamicCall]),
    ),
    (
        "N10",
        K::Throws,
        P::Plain,
        "requirePublisher(user, doc);\nconst f = () => doc;\npublish(f());",
        "require_publisher(user, doc)\nf = lambda: doc\npublish(f())",
        V::U(&[UnknownCause::DynamicCall]),
        V::U(&[UnknownCause::OpaqueCall]),
    ),
    (
        "N14",
        K::AsyncThrows,
        P::Plain,
        "const p = requirePublisher(user, doc);\nconst f = async () => { await p; };\nawait f();\npublish(doc);",
        "p = require_publisher(user, doc)\nasync def f():\n    await p\nawait f()\npublish(doc)",
        V::U(&[UnknownCause::DynamicCall]),
        V::U(&[UnknownCause::OpaqueCall]),
    ),
];

#[test]
fn closure_call_gives_caller_objects_away() {
    for (name, k, p, ts, py, shared, ox) in GIVEN {
        let cells = fixtures::ALL.map(|g| Cell {
            label: name,
            g,
            source: if g == Python {
                py_source(py, *k)
            } else {
                ts_source(ts, *k)
            },
            policy: config(g, *k, *p),
            want: std::slice::from_ref(shared),
        });
        verdicts("closure_call_gives_caller_objects_away", &cells);
        let states = oxc(&ts_source(ts, *k), config(Typescript, *k, *p));
        assert_eq!(states, [oxc_state(name, *ox)], "{name}");
    }
}

fn oxc_state(name: &str, v: V) -> TaskState {
    match v {
        V::E => EUM,
        V::S => CANDIDATE,
        V::U(c) => TaskState::Unknown(c.to_vec()),
        V::G => panic!("{name}: a gap is not an Oxc state"),
    }
}

#[test]
fn closure_oxc_states() {
    let mut extra = Vec::new();
    for row in ROWS {
        let (name, k, p, ts, _, want_ts, _, want_ox) = *row;
        let tag = label(name);
        let Some(body) = ts else {
            assert!(want_ox.is_empty(), "{name}: no TS body, no Oxc states");
            continue;
        };
        let states = oxc(
            &row_source(tag, Typescript, body, k),
            config(Typescript, k, p),
        );
        writeln!(std::io::stdout().lock(), "oxc {tag} {states:?}").unwrap();
        if tag.starts_with('N') {
            assert!(!states.contains(&EUM), "OXC FALSE PROOF {tag}");
        }
        let want = want_ox
            .iter()
            .map(|v| oxc_state(name, *v))
            .collect::<Vec<_>>();
        assert_eq!(states, want, "{name}");
        for (i, v) in want_ts.iter().enumerate() {
            if *v == V::E {
                assert_eq!(states.get(i), Some(&EUM), "SHARED PROVES ALONE {tag} {i}");
            }
        }
        if want_ox.len() != want_ts.len() {
            extra.push(tag);
        }
    }
    assert_eq!(extra, EXTRA_OXC, "rows whose Oxc state count differs");
}

fn labels(prefix: &str, first: u32, last: u32) -> Vec<String> {
    (first..=last).map(|i| format!("{prefix}{i}")).collect()
}

fn set_of(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

/// The labels of the rows that satisfy `pick`.
fn picked(pick: impl Fn(&Row) -> bool) -> BTreeSet<String> {
    ROWS.iter()
        .filter(|row| pick(row))
        .map(|row| label(row.0).to_string())
        .collect()
}

#[test]
fn closure_table_integrity() {
    // (a) Unique labels, exactly the five families.
    let all = ROWS.iter().map(|row| label(row.0)).collect::<Vec<_>>();
    let unique = all.iter().copied().collect::<BTreeSet<_>>();
    assert_eq!(unique.len(), all.len(), "labels are unique");
    let mut want = Vec::new();
    for (prefix, last) in [("C", 17), ("N", 26), ("L", 9), ("X", 8), ("G", 4)] {
        want.extend(labels(prefix, 1, last));
    }
    assert_eq!(ROWS.len(), 64, "row count");
    assert_eq!(
        unique
            .iter()
            .map(|s| (*s).to_string())
            .collect::<BTreeSet<_>>(),
        want.into_iter().collect::<BTreeSet<_>>(),
        "labels"
    );
    // Label, TS and TSX verdicts, Python verdicts, Oxc states.
    type Pin = (&'static str, &'static [V], &'static [V], &'static [V]);
    const LOWERED: &[Pin] = &[
        ("L2", &[UNB], &[V::G], &[UNB]),
        ("L5", &[MUT], &[MUT], &[MUT]),
        ("L6", &[MUT], &[MUT], &[MUT]),
        ("L8", &[MUT], &[MUT], &[MUT]),
        ("G1", &[MUT], &[V::G], &[MUT]),
    ];
    for &(id, ..) in LOWERED {
        assert_eq!(all.iter().filter(|&&tag| tag == id).count(), 1, "{id}");
    }
    for row in ROWS {
        let (name, _, _, ts, py, want_ts, want_py, want_ox) = *row;
        let tag = label(name);
        let slices = [want_ts, want_py];
        // (b) What each family may expect.
        if let Some(&(_, ts_pin, py_pin, ox_pin)) = LOWERED.iter().find(|r| r.0 == tag) {
            assert_eq!(want_ts, ts_pin, "{name}: lowered TS/TSX");
            assert_eq!(want_py, py_pin, "{name}: lowered Python");
            assert_eq!(want_ox, ox_pin, "{name}: lowered Oxc");
        } else {
            match &tag[..1] {
                // `closure_controls_prove_with_the_function_after_the_sink` holds the proof.
                "C" => {
                    assert!(right(tag), "{name}: a control has a proving form");
                    let costs: &[V] = match tag {
                        "C1" => &[UNB],
                        "C4" => &[V::G, UNB],
                        "C12" | "C13" | "C14" | "C15" => &[GAM],
                        _ => &[MUT],
                    };
                    assert!(
                        slices.iter().all(|s| s.iter().all(|v| costs.contains(v))),
                        "{name}: a control loses its proof for its own cause only"
                    );
                }
                "N" => assert!(
                    slices.iter().all(|s| !s.contains(&V::E)),
                    "{name}: never proves"
                ),
                "L" => assert!(
                    slices.iter().any(|s| s.iter().any(|v| *v != V::E)),
                    "{name}: a limitation has a non-E item"
                ),
                "X" | "G" => assert!(
                    slices.iter().all(|s| s.iter().all(|v| *v == V::G)),
                    "{name}: every item is a gap"
                ),
                other => panic!("{name}: unknown family {other}"),
            }
        }
        // (c) One sink in `run`.
        for s in slices {
            assert!(s.len() <= 1, "{name}: at most one item per slice");
        }
        // (d) The Oxc field holds states only.
        assert!(!want_ox.contains(&V::G), "{name}: no gap in the Oxc field");
        // A missing body has an empty slice.
        if ts.is_none() {
            assert!(want_ts.is_empty(), "{name}: no TS body, no TS items");
        }
        if py.is_none() {
            assert!(
                want_py.is_empty(),
                "{name}: no Python body, no Python items"
            );
        }
    }
    // (e) Missing bodies.
    assert_eq!(
        picked(|row| row.3.is_none()),
        set_of(&["G2", "G3"]),
        "rows without a TS body"
    );
    assert_eq!(
        picked(|row| row.4.is_none()),
        set_of(&["C17", "N11", "G4"]),
        "rows without a Python body"
    );
    // (f) Policies and guard kinds.
    let mut field = labels("C", 12, 15);
    field.extend(labels("N", 18, 26));
    field.push("L9".to_string());
    assert_eq!(
        picked(|row| row.2 == P::Field),
        field.into_iter().collect::<BTreeSet<_>>(),
        "Field policy rows"
    );
    let mut asynchronous = labels("C", 10, 11);
    asynchronous.extend(labels("N", 12, 17));
    asynchronous.push("L8".to_string());
    assert_eq!(
        picked(|row| row.1 == K::AsyncThrows),
        asynchronous.into_iter().collect::<BTreeSet<_>>(),
        "AsyncThrows rows"
    );
}

#[test]
fn closure_repeatable() {
    let mut cells = ROWS.iter().flat_map(all_cells).collect::<Vec<_>>();
    assert_eq!(cells.len(), 50 + 77 + 27 + 24 + 7, "cell count");
    cells.extend(proving_cells(true));
    cells.extend(proving_cells(false));
    for cell in &cells {
        let a = cell.exec();
        let b = cell.exec();
        assert_eq!(
            a.outcomes, b.outcomes,
            "{} {:?}: repeatable",
            cell.label, cell.g
        );
    }
}

/// The own-writes table knows an awaited local closure that writes nothing, so its call is no
/// dynamic call. The function itself stands between the check and the sink and costs the proof
/// in both cases, but for another cause. Without the table the call falls back to the bare call
/// model, which must stay Unknown (the safe default).
#[test]
fn closure_call_without_the_own_writes_table_stays_unknown() {
    let g = Typescript;
    let k = K::AsyncThrows;
    let src = ts_source(
        "await requirePublisher(user, doc);\nconst f = async () => { await null; };\nawait f();\npublish(doc);",
        k,
    );
    let src = fixtures::loaded(g, &src);
    let pol = config(g, k, P::Plain);
    let state = |r: &Run| -> TaskState {
        assert_eq!(r.outcomes.len(), 1, "one sink site: {}", summary(r));
        match &r.outcomes[0] {
            Outcome::Checked { task, .. } => task.state.clone(),
            _ => panic!("the sink site is checked: {}", summary(r)),
        }
    };
    let with_table = run(g, fixtures::path(g), &src, &pol);
    assert_eq!(
        state(&with_table),
        TaskState::Unknown(vec![UnknownCause::MayMutation]),
        "{}",
        summary(&with_table)
    );
    let bare = adapter::run_without_own_writes(g, fixtures::path(g), &src, &pol);
    assert_eq!(
        state(&bare),
        TaskState::Unknown(vec![UnknownCause::DynamicCall]),
        "{}",
        summary(&bare)
    );
}
