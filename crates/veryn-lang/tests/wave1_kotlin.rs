//! Kotlin on the shared tree-sitter route (option A): the activated table is
//! exactly the legacy admitted set (module, call, arguments, name, member).
//! Every Kotlin function body stays Unsupported, so nothing here can bind a
//! guard. The tests pin the Kotlin traps: trailing lambdas, safe calls,
//! receiver calls, rejected families and string templates.

use veryn_core::{
    evidence::UnknownCause,
    id::{ContentDigest, RepoPath},
};
use veryn_lang::{
    shared::{
        Adapter, Hook, Kind, Order, Role, Rule, adapter,
        lower::{Lowered, lower},
        map, validate_adapter,
    },
    universal::Grammar,
};

const G: Grammar = Grammar::Kotlin;

fn path() -> RepoPath {
    RepoPath::new("demo.kt").unwrap()
}

fn lowered(src: &str) -> Lowered {
    lower(G, &path(), src.as_bytes()).unwrap()
}

/// The byte span of `fragment`, which must occur once in `src`.
fn span(src: &str, fragment: &str) -> std::ops::Range<usize> {
    assert_eq!(src.matches(fragment).count(), 1, "{fragment} in {src}");
    let start = src.find(fragment).unwrap();
    start..start + fragment.len()
}

/// Diagnostics with exactly this node and span.
fn diagnostics_at(l: &Lowered, node: &str, at: &std::ops::Range<usize>) -> Vec<UnknownCause> {
    l.inventory
        .mapped
        .unsupported
        .iter()
        .filter(|u| u.syntax == node && u.span == *at)
        .map(|u| u.cause)
        .collect()
}

/// The operation with exactly this node and span.
fn kind_at(l: &Lowered, node: &str, at: &std::ops::Range<usize>) -> Kind {
    let ops: Vec<_> = l
        .inventory
        .mapped
        .operations
        .iter()
        .filter(|o| o.syntax == node && o.span == *at)
        .collect();
    assert_eq!(ops.len(), 1, "{node} {at:?}");
    ops[0].kind
}

#[test]
fn kotlin_adapter_validates() {
    let expected = &Adapter {
        grammar: G,
        version: "1",
        rules: &[
            Rule {
                node: "source_file",
                kind: Kind::Module,
                fields: &[],
            },
            Rule {
                node: "call_expression",
                kind: Kind::Call,
                fields: &[],
            },
            Rule {
                node: "value_arguments",
                kind: Kind::Arguments,
                fields: &[],
            },
            Rule {
                node: "identifier",
                kind: Kind::Name,
                fields: &[],
            },
            Rule {
                node: "navigation_expression",
                kind: Kind::Member,
                fields: &[],
            },
        ],
        hooks: &[
            Hook {
                node: "call_expression",
                positions: &[(0, Role::Callee), (1, Role::Arguments)],
                order: Order::Source,
            },
            Hook {
                node: "navigation_expression",
                positions: &[(0, Role::Receiver), (1, Role::Property)],
                order: Order::Source,
            },
        ],
    };
    assert_eq!(adapter(expected.grammar), Some(expected));
    assert_eq!(validate_adapter(adapter(G).unwrap()), Ok(()));
}

#[test]
fn kotlin_table_equals_admitted_set() {
    let rows: Vec<_> = adapter(G)
        .unwrap()
        .rules
        .iter()
        .map(|r| (r.node, r.kind))
        .collect();
    assert_eq!(
        rows,
        [
            ("source_file", Kind::Module),
            ("call_expression", Kind::Call),
            ("value_arguments", Kind::Arguments),
            ("identifier", Kind::Name),
            ("navigation_expression", Kind::Member),
        ]
    );
}

#[test]
fn kotlin_trailing_lambda_never_vanishes() {
    for (src, call, lambda) in [
        ("f(x) { sink(y) }", "f(x) { sink(y) }", "{ sink(y) }"),
        ("f { sink(y) }", "f { sink(y) }", "{ sink(y) }"),
        (
            "fun run() { f(x) { sink(y) } }",
            "f(x) { sink(y) }",
            "{ sink(y) }",
        ),
        (
            "fun run() { f { sink(y) } }",
            "f { sink(y) }",
            "{ sink(y) }",
        ),
    ] {
        let l = lowered(src);
        let m = &l.inventory.mapped;
        // The sink stays in the index and never gets a lowered site.
        let sinks: Vec<_> = (0..m.index.calls.len())
            .filter(|&i| m.index.calls[i].name.as_deref() == Some("sink"))
            .collect();
        assert_eq!(sinks.len(), 1, "{src}");
        assert_eq!(l.sites[sinks[0]], None, "{src}");
        // The lambda and its call are located gaps; nothing is complete.
        let at = span(src, lambda);
        for node in ["annotated_lambda", "lambda_literal"] {
            assert_eq!(kind_at(&l, node, &at), Kind::Unsupported, "{src}");
            assert_eq!(
                diagnostics_at(&l, node, &at),
                [UnknownCause::UnsupportedConstruct],
                "{src} {node}"
            );
        }
        let call = span(src, call);
        assert_eq!(
            kind_at(&l, "call_expression", &call),
            Kind::Unsupported,
            "{src}"
        );
        assert!(!m.complete && l.bodies.is_empty(), "{src}");
        // The lambda's own owner has a located gap.
        let lambda_owner = m
            .index
            .definitions
            .iter()
            .position(|d| d.key.qualified_symbol().ends_with("<anon>"))
            .unwrap_or_else(|| panic!("no lambda definition in {src}"));
        assert!(
            l.gaps
                .iter()
                .any(|g| g.owner == Some(lambda_owner)
                    && g.cause == UnknownCause::UnsupportedConstruct),
            "{src}"
        );
    }
}

#[test]
fn kotlin_safe_call_keeps_gap() {
    for (src, nav) in [("a?.b(x)", "a?.b"), ("fun run() { a?.b(x) }", "a?.b")] {
        let l = lowered(src);
        let at = span(src, nav);
        assert_eq!(kind_at(&l, "navigation_expression", &at), Kind::Unsupported);
        assert_eq!(
            diagnostics_at(&l, "navigation_expression", &at),
            [UnknownCause::UnsupportedConstruct],
            "{src}"
        );
        assert!(l.sites.iter().all(Option::is_none), "{src}");
        assert!(l.optional_calls.is_empty(), "{src}");
        assert!(!l.inventory.mapped.complete, "{src}");
    }
}

#[test]
fn kotlin_receiver_call_never_bare() {
    for src in ["ws.save(x)", "fun run() { ws.save(x) }"] {
        let l = lowered(src);
        let m = &l.inventory.mapped;
        let calls: Vec<_> = m
            .index
            .calls
            .iter()
            .map(|c| (c.name.as_deref(), c.qualifier.as_deref()))
            .collect();
        assert_eq!(calls, [(Some("save"), Some("ws"))], "{src}");
        // The callee of the call is the member, never a bare name.
        let call = m
            .operations
            .iter()
            .position(|o| o.syntax == "call_expression")
            .unwrap();
        let callees: Vec<_> = m
            .operations
            .iter()
            .filter(|o| o.parent == Some(call) && o.role == Role::Callee)
            .map(|o| (o.kind, o.syntax.as_str(), o.span.clone()))
            .collect();
        assert_eq!(
            callees,
            [(Kind::Member, "navigation_expression", span(src, "ws.save"))],
            "{src}"
        );
        // No body lowers, so no call reaches the IR at all.
        assert!(l.bodies.is_empty() && l.sites.iter().all(Option::is_none));
    }
}

#[test]
fn kotlin_rejected_families_unsupported() {
    for (src, node, fragment) in [
        (
            "when (x) { else -> sink(x) }",
            "when_expression",
            "when (x) { else -> sink(x) }",
        ),
        ("val y = x ?: return", "binary_expression", "x ?: return"),
        ("val y = !x", "unary_expression", "!x"),
        (
            "val l = { x: Int -> sink(x) }",
            "lambda_literal",
            "{ x: Int -> sink(x) }",
        ),
        ("fun run(x: Any) { throw x }", "throw_expression", "throw x"),
        ("val s = \"a$b\"", "string_literal", "\"a$b\""),
        ("if (x) sink(x)", "if_expression", "if (x) sink(x)"),
        ("fun f() {}", "function_declaration", "fun f() {}"),
        (
            "fun run(x: Int): Int { return x }",
            "return_expression",
            "return x",
        ),
    ] {
        let l = lowered(src);
        let at = span(src, fragment);
        assert_eq!(kind_at(&l, node, &at), Kind::Unsupported, "{src}");
        assert_eq!(
            diagnostics_at(&l, node, &at),
            [UnknownCause::UnsupportedConstruct],
            "{src}"
        );
        assert!(!l.inventory.mapped.complete && l.bodies.is_empty(), "{src}");
    }
    // Infix calls: the walker reports one root-located diagnostic (a known
    // coarse location), keeps the indexed call, and maps nothing.
    for (src, name, qualifier) in [
        ("val y = a to b", "to", "a"),
        ("val y = x shl 1", "shl", "x"),
    ] {
        let unit = map(G, &path(), src.as_bytes()).unwrap();
        assert!(!unit.complete && unit.operations.is_empty(), "{src}");
        let diagnostics: Vec<_> = unit
            .unsupported
            .iter()
            .map(|u| (u.cause, u.syntax.as_str(), u.span.clone()))
            .collect();
        assert_eq!(
            diagnostics,
            [(
                UnknownCause::UnsupportedConstruct,
                "source_file",
                0..src.len()
            )],
            "{src}"
        );
        let calls: Vec<_> = unit
            .index
            .calls
            .iter()
            .map(|c| (c.name.as_deref(), c.qualifier.as_deref()))
            .collect();
        assert_eq!(calls, [(Some(name), Some(qualifier))], "{src}");
    }
}

#[test]
fn kotlin_string_template_not_constant() {
    for src in ["sink(\"a$b\")", "sink(\"a${b}\")"] {
        let l = lowered(src);
        assert!(l.literals.is_empty(), "{src}");
        let at = span(src, &src[5..src.len() - 1]);
        assert_eq!(
            kind_at(&l, "string_literal", &at),
            Kind::Unsupported,
            "{src}"
        );
        assert!(
            !l.inventory
                .mapped
                .operations
                .iter()
                .any(|o| o.kind == Kind::Literal),
            "{src}"
        );
    }
}

const BASELINE_CASES: [&str; 6] = [
    "if (check(user,ws)) {sink(ws.id)} else {fallback()}",
    "function f(x){const g=()=>x;try{return g()}finally{done()}}",
    "def f(x):\n try:\n  return check(x)\n except Exception:\n  return x",
    "if check(user,ws):\n sink(ws.id)\nelse:\n return",
    "if x:\n",
    "",
];

fn baseline_pins(g: Grammar) -> String {
    let p = RepoPath::new("test").unwrap();
    BASELINE_CASES
        .iter()
        .map(|src| {
            format!(
                "PIN {g:?} {:?} {:?}\n",
                map(g, &p, src.as_bytes()),
                lower(g, &p, src.as_bytes())
            )
        })
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn kotlin_baseline_digests_unchanged() {
    // The wave-1 admission baseline recorded the SHA-256 of these PIN bytes
    // (its line format, six lines per grammar):
    //   Typescript 68dc0749ada1c041ad1a541279bd969adad15001e9a733315f871db677268aca
    //   Tsx        d8ab5be78b5df58622541d91bea95b985735d998b340feaf976aa2ad0b2391fe
    //   Python     35184765a147fbec1117eba19529562589123bec6fff2638ac739186c791a6fe
    // The pinned values below are the BLAKE3 of the same bytes, measured
    // before Kotlin activation. Kotlin activation keeps them.
    // The Inventory Debug output later gained `export_diagnostics`; with that
    // field removed, these bytes still digest to the values measured before
    // activation (10317b49..., 14d3f6fb..., 172956fe...).
    // With Body's `declared_async` field removed, these bytes digest to
    // 9bb313c8..., 633f9f29... and 73eb75c5..., respectively.
    // SH-TAINT B re-pinned 25504ac1, 94ad2541, 0b70df46 (old prefixes): representation only. A gap now records its
    // reach, shown in the Gap Debug output; with reach hidden and the
    // stop-at-own-gap rule off, these bytes reproduce the previous pins.
    // Parser-recovery sink reporting re-pinned b591c0c4, ab631724, a79466db
    // (old prefixes); these values equal the Go baseline test's pins.
    for (g, expected) in [
        (
            Grammar::Typescript,
            "fc577c240f6094cf21c6482704358310bf617696b8c19fb5782fecc2d7cf59a2",
        ),
        (
            Grammar::Tsx,
            "070b135bfde8863d7289505305340e0a400ef6083e8f07cb7bed1d04fb28a994",
        ),
        (
            Grammar::Python,
            "da69d1cafdd5ee285d7037b8505ece74d8de2caced0ec4c3327390a0717eee7c",
        ),
    ] {
        let pins = baseline_pins(g);
        assert_eq!(pins.lines().count(), BASELINE_CASES.len(), "{g:?}");
        assert_eq!(
            hex(ContentDigest::of_bytes(pins.as_bytes()).as_bytes()),
            expected,
            "{g:?}"
        );
    }
}
