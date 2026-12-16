//! Go on the shared tree-sitter route: the activated table, walk and
//! lowering pins, rejected families and receiver gates. Go has no fieldless
//! non-comment child under call_expression or selector_expression, so it has
//! no fieldless-operand test. It also hosts the wave-1 baseline digest test.

use std::collections::BTreeMap;
use veryn_core::{
    evidence::UnknownCause,
    id::{ContentDigest, RepoPath},
    ir::{Instr, Operand, Point},
};
use veryn_lang::{
    shared::{
        Field, Kind, MappedUnit, Role, adapter,
        lower::{Lowered, lower},
        map, validate_adapter,
    },
    universal::Grammar,
};

const G: Grammar = Grammar::Go;

fn path() -> RepoPath {
    RepoPath::new("demo").unwrap()
}

/// The real activated pipeline: the published adapter through the public map.
fn mapped(src: &str) -> MappedUnit {
    map(G, &path(), src.as_bytes()).unwrap()
}

/// The real activated pipeline: scope resolution and lowering through the public lower.
fn lowered(src: &str) -> Lowered {
    lower(G, &path(), src.as_bytes()).unwrap()
}

fn sequence(m: &MappedUnit) -> String {
    m.operations
        .iter()
        .map(|o| format!("{:?}/{:?}", o.kind, o.role))
        .collect::<Vec<_>>()
        .join(" ")
}

fn expand(prefix: &str, tail: &str) -> String {
    format!("{prefix} {tail}")
        .split_whitespace()
        .map(|v| if v == "T" { "Trivia/Token" } else { v })
        .collect::<Vec<_>>()
        .join(" ")
}

/// One table row: node, kind and (field, role, required) triples.
type Row = (&'static str, Kind, Vec<Field>);

fn table() -> Vec<Row> {
    adapter(G)
        .unwrap()
        .rules
        .iter()
        .map(|r| (r.node, r.kind, r.fields.to_vec()))
        .collect()
}

fn gap_pins(l: &Lowered) -> Vec<(Option<usize>, usize, &str)> {
    l.gaps
        .iter()
        .map(|gap| {
            assert_eq!(gap.cause, UnknownCause::UnsupportedConstruct);
            let i = gap.operation.unwrap();
            let op = &l.inventory.mapped.operations[i];
            assert_eq!(gap.location, op.location);
            (gap.owner, i, op.syntax.as_str())
        })
        .collect()
}

/// No committed site and no lowered call instruction anywhere in the unit.
fn no_committed_call(l: &Lowered, src: &str) {
    assert!(l.sites.iter().all(Option::is_none), "{src}");
    assert!(
        l.bodies
            .iter()
            .flat_map(|b| b.ir.blocks())
            .flat_map(|b| b.instrs())
            .all(|i| !matches!(i, Instr::Call { .. })),
        "{src}"
    );
}

/// Each unsupported diagnostic is UnsupportedConstruct; the rejected node is
/// Unsupported exactly once and is reported at its own location.
fn rejected(src: &str, node: &str, expected: &str) {
    let m = mapped(src);
    let actual = m
        .unsupported
        .iter()
        .map(|d| {
            assert_eq!(d.cause, UnknownCause::UnsupportedConstruct);
            assert_eq!(d.location.offset, d.span.start);
            format!("{}@{}..{}", d.syntax, d.span.start, d.span.end)
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(actual, expected, "{src}");
    let found = m
        .operations
        .iter()
        .filter(|o| o.syntax == node && o.kind == Kind::Unsupported)
        .collect::<Vec<_>>();
    assert_eq!(found.len(), 1, "{src}");
    assert!(
        m.unsupported.iter().any(|d| d.syntax == node
            && d.span == found[0].span
            && d.location == found[0].location)
    );
}
use veryn_lang::shared::{Hook, Order};

fn guards(member: bool) -> [String; 3] {
    let value = if member { "ws.id" } else { "ws" };
    [
        format!("package p\nfunc f(){{if check(user,ws) {{sink({value})}}}}"),
        format!("package p\nfunc f(){{if check(user,ws) {{return}};sink({value})}}"),
        format!("package p\nfunc f(){{if check(user,ws) {{sink({value})}} else {{return}}}}"),
    ]
}

#[test]
fn go_adapter_validates() {
    let a = adapter(G).expect("Go is activated");
    assert_eq!(a.grammar, G);
    assert_eq!(validate_adapter(a), Ok(()));
}

#[test]
fn go_table_equals_admitted_set() {
    use Role::*;
    let expected: Vec<Row> = vec![
        ("source_file", Kind::Module, vec![]),
        ("block", Kind::Block, vec![]),
        ("statement_list", Kind::Block, vec![]),
        ("identifier", Kind::Name, vec![]),
        ("field_identifier", Kind::Name, vec![]),
        ("true", Kind::Literal, vec![]),
        ("false", Kind::Literal, vec![]),
        ("comment", Kind::Trivia, vec![]),
        ("expression_statement", Kind::Transparent, vec![]),
        ("parenthesized_expression", Kind::Transparent, vec![]),
        ("expression_list", Kind::Transparent, vec![]),
        (
            "call_expression",
            Kind::Call,
            vec![("function", Callee, true), ("arguments", Arguments, true)],
        ),
        ("argument_list", Kind::Arguments, vec![]),
        (
            "selector_expression",
            Kind::Member,
            vec![("operand", Receiver, true), ("field", Property, true)],
        ),
        (
            "assignment_statement",
            Kind::Assign,
            vec![("left", Target, true), ("right", Value, true)],
        ),
        (
            "if_statement",
            Kind::Conditional,
            vec![
                ("condition", Test, true),
                ("consequence", Then, true),
                ("alternative", Else, false),
            ],
        ),
        ("return_statement", Kind::Return, vec![]),
        (
            "function_declaration",
            Kind::Function,
            vec![
                ("name", Name, true),
                ("parameters", Parameters, true),
                ("body", Body, true),
            ],
        ),
        ("parameter_list", Kind::Parameters, vec![]),
        (
            "parameter_declaration",
            Kind::Transparent,
            vec![("name", Parameter, true), ("type", Other, true)],
        ),
        ("type_identifier", Kind::Trivia, vec![]),
        ("package_clause", Kind::Trivia, vec![]),
    ];
    assert_eq!(table(), expected);
    assert_eq!(
        adapter(G).unwrap().hooks,
        [Hook {
            node: "expression_list",
            positions: &[(0, Value)],
            order: Order::Source,
        }]
    );
}

#[test]
fn go_guard_walk_pins() {
    let prefix = "Module/Root Trivia/Statement Trivia/Other Trivia/Other Function/Statement Trivia/Token Name/Name Parameters/Parameters T T Block/Body T Block/Statement Conditional/Statement T Call/Test Name/Callee Arguments/Arguments T Name/Argument T Name/Argument T Block/Then T Block/Statement";
    let tails = [
        "Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Member/Argument Name/Receiver T Name/Property T T T",
        "Return/Statement T T T Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Member/Argument Name/Receiver T Name/Property T T",
        "Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Member/Argument Name/Receiver T Name/Property T T T Block/Else T Block/Statement Return/Statement T T T",
    ];
    for (src, tail) in guards(true).iter().zip(tails) {
        assert_eq!(sequence(&mapped(src)), expand(prefix, tail), "{src}");
    }
    // panic may be shadowed. Keep both calls on the ordinary statement path.
    let go = mapped("package p\nfunc f(){panic(x);next()}");
    assert_eq!(
        go.index
            .calls
            .iter()
            .map(|c| c.name.as_deref())
            .collect::<Vec<_>>(),
        [Some("panic"), Some("next")]
    );
    let calls = go
        .operations
        .iter()
        .enumerate()
        .filter(|(_, op)| op.kind == Kind::Call)
        .map(|(i, op)| {
            let stmt = &go.operations[op.parent.unwrap()];
            assert_eq!((stmt.kind, stmt.role), (Kind::Transparent, Role::Statement));
            assert_eq!(go.operations[stmt.parent.unwrap()].syntax, "statement_list");
            (
                op.call,
                go.operand_order.iter().position(|&j| i == j).unwrap(),
                stmt.parent,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(calls.len(), 2);
    assert_eq!((calls[0].0, calls[1].0), (Some(0), Some(1)));
    assert_eq!(calls[0].2, calls[1].2);
    assert!(calls[0].1 < calls[1].1);
}

#[test]
fn go_guard_lowering_pins() {
    for src in &guards(false) {
        let l = lowered(src);
        // The package clause and `func` no longer gap; the free `user` does.
        assert_eq!(gap_pins(&l), [(Some(0), 19, "identifier")], "{src}");
        assert_eq!(l.sites, [None, None]);
        assert!(l.bodies.iter().all(|b| b.owner.is_none()));
    }
    // Bound parameters: the same guards commit both call sites in one body.
    for src in &guards(false) {
        let src = src.replace("func f()", "func f(user,ws T)");
        let l = lowered(&src);
        assert_eq!(gap_pins(&l), [], "{src}");
        let [Some((body, _)), Some((other, _))] = l.sites.as_slice() else {
            panic!("{src}: {:?}", l.sites)
        };
        assert_eq!(body, other, "{src}");
    }
}

#[test]
fn go_rejected_families_unsupported() {
    for (body, node, pins) in [
        (
            "defer f()",
            "defer_statement",
            "defer_statement@19..28 defer@19..24",
        ),
        ("go f()", "go_statement", "go_statement@19..25 go@19..21"),
        (
            "if x:=a; x {}",
            "if_statement",
            "if_statement@19..32 short_var_declaration@22..26 :=@23..25",
        ),
        (
            "x,y:=a,b",
            "short_var_declaration",
            "short_var_declaration@19..27 expression_list@19..22 :=@22..24 expression_list@24..27",
        ),
        (
            "select {}",
            "select_statement",
            "select_statement@19..28 select@19..25",
        ),
        (
            "switch x {}",
            "expression_switch_statement",
            "expression_switch_statement@19..30 switch@19..25",
        ),
        (
            "switch x.(type) {}",
            "type_switch_statement",
            "type_switch_statement@19..37 switch@19..25 type@29..33",
        ),
        ("return a,b", "expression_list", "expression_list@26..29"),
        (
            "if !check(user,ws) {return}",
            "unary_expression",
            "unary_expression@22..37 !@22..23",
        ),
    ] {
        rejected(&format!("package p\nfunc f(){{{body}}}"), node, pins);
    }
}

#[test]
fn go_receiver_and_operand_gates() {
    for (src, node, pins) in [
        (
            "package p\nfunc f(){f[int](x)}",
            "type_conversion_expression",
            "type_conversion_expression@19..28 generic_type@19..25 type_arguments@20..25 [@20..21 type_elem@21..24 ]@24..25",
        ),
        (
            "package p\nfunc f(){f[int,string](x,y)}",
            "call_expression",
            "call_expression@19..37 type_arguments@20..32 [@20..21 type_elem@21..24 type_elem@25..31 ]@31..32",
        ),
    ] {
        rejected(src, node, pins);
        no_committed_call(&lowered(src), src);
    }
}

/// The six wave-1 admission baseline cases, in their recorded order. Each
/// PIN line is `PIN <grammar> <map result> <lower result>`.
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
fn go_baseline_digests_unchanged() {
    // The wave-1 admission baseline recorded the SHA-256 of these PIN bytes
    // (its line format, six lines per grammar):
    //   Typescript 68dc0749ada1c041ad1a541279bd969adad15001e9a733315f871db677268aca
    //   Tsx        d8ab5be78b5df58622541d91bea95b985735d998b340feaf976aa2ad0b2391fe
    //   Python     35184765a147fbec1117eba19529562589123bec6fff2638ac739186c791a6fe
    // The pinned values below are the BLAKE3 of the same bytes, measured
    // before activation. Go is the one wave-1 file that hosts this test.
    // The Inventory Debug output later gained `export_diagnostics`; with that
    // field removed, these bytes still digest to the values measured before
    // activation (10317b49..., 14d3f6fb..., 172956fe...).
    // With Body's `declared_async` field removed, these bytes digest to
    // 9bb313c8..., 633f9f29... and 73eb75c5..., respectively.
    // SH-TAINT B re-pinned 25504ac1, 94ad2541, 0b70df46 (old prefixes): representation only. A gap now records its
    // reach, shown in the Gap Debug output; with reach hidden and the
    // stop-at-own-gap rule off, these bytes reproduce the previous pins.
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

// Resolve each copied argument before any later assignment can change its source.
fn call_parameters(l: &Lowered) -> Vec<Vec<usize>> {
    assert!(l.gaps.is_empty(), "{:?}", l.gaps);
    let ir = &l.bodies.iter().find(|b| b.owner == Some(0)).unwrap().ir;
    assert_eq!(ir.blocks().len(), 1);
    assert_eq!(ir.params().len(), 2);
    let mut values: BTreeMap<_, _> = ir.params().iter().copied().zip(0..).collect();
    let mut calls = Vec::new();
    for instr in ir.blocks()[0].instrs() {
        match instr {
            Instr::Assign {
                dst,
                src: Operand::Local(src),
            } => {
                values.insert(*dst, values[src]);
            }
            Instr::Call { args, .. } => calls.push(
                args.iter()
                    .map(|arg| {
                        let Operand::Local(id) = arg else {
                            panic!("{arg:?}")
                        };
                        values[id]
                    })
                    .collect(),
            ),
            _ => panic!("unexpected instruction: {instr:?}"),
        }
    }
    assert_eq!(calls.len(), l.sites.len());
    assert!(l.sites.iter().all(Option::is_some));
    calls
}

#[test]
fn wave1_go_direct_call() {
    for (first, second, order) in [("left", "right", [0, 1]), ("right", "left", [1, 0])] {
        let call = format!("pair({first}, {second})");
        let src = format!("package p\nfunc run(left, right T) {{ {call} }}");
        let l = lowered(&src);
        assert_eq!(call_parameters(&l), [order]);
        let (body, point) = l.sites[0].unwrap();
        let body = &l.bodies[body];
        let ops = &l.inventory.mapped.operations;
        let op = &ops[body.locations[&Point::Instr(point)].operation];
        assert_eq!(&src[op.span.clone()], call);
        let args: Vec<_> = ops
            .iter()
            .filter(|op| op.role == Role::Argument)
            .map(|op| &src[op.span.clone()])
            .collect();
        assert_eq!(args, [first, second]);
    }
}

fn refused_at(src: &str, syntax: &str, marker: &str) {
    let l = lowered(src);
    let pins = gap_pins(&l);
    let [(Some(0), _, node)] = pins.as_slice() else {
        panic!("{src}: {pins:?}");
    };
    assert_eq!(*node, syntax, "{src}");
    assert_eq!(
        l.gaps[0].location.offset,
        src.find(marker).unwrap(),
        "{src}"
    );
    no_committed_call(&l, src);
}

#[test]
fn wave1_go_reassignment() {
    for (old, new, order) in [("a", "b", [[0], [1]]), ("b", "a", [[1], [0]])] {
        let control = format!("package p\nfunc run(a, b T) {{ take({old}); take({new}) }}");
        assert_eq!(call_parameters(&lowered(&control)), order);
        // Scope resolution treats even a one-name expression_list target as
        // an unknown write, so it rejects the body including the earlier call.
        let src =
            format!("package p\nfunc run(a, b T) {{ take({old}); {old} = {new}; take({old}) }}");
        refused_at(&src, "call_expression", "take(");
        let write = format!("{old} = {new}");
        let src = format!("package p\nfunc run(a, b T) {{ {write}; take({old}) }}");
        refused_at(&src, "expression_list", &write);
    }
}

#[test]
fn wave1_go_nested_scope() {
    for (first, second) in [("a", "b"), ("b", "a")] {
        for stmt in [
            format!("{{ x := {first}; take(x) }}"),
            format!("{{ x := {first} }}; take(x)"),
            format!("{{ x := {first}; take(x) }}; {{ x := {second}; take(x) }}"),
        ] {
            let src = format!("package p\nfunc run(a, b T) {{ {stmt} }}");
            refused_at(&src, ":=", ":=");
        }
    }
}

#[test]
fn wave1_go_unsupported() {
    for (params, stmt) in [
        ("xs T", "f(xs...)"),
        ("a, b, x, y T", "x, y = a, b; take(x)"),
        ("a, b T", "a += b; take(a)"),
        ("a, b T", "take(nil)"),
    ] {
        let src = format!("package p\nfunc run({params}) {{ {stmt} }}");
        let l = lowered(&src);
        assert!(!gap_pins(&l).is_empty(), "{src}");
        no_committed_call(&l, &src);
    }
}
