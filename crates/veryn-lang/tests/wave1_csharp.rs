//! C# on the shared tree-sitter route: the activated table, walk and
//! lowering pins, rejected families and fieldless operands.

use std::collections::BTreeMap;
use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    ir::{Callee, Instr, OpaqueReason, Operand, Point, UnsupportedReason},
};
use veryn_lang::{
    shared::{
        Field, Kind, MappedUnit, Role, adapter,
        lower::{Lowered, lower},
        map, validate_adapter,
    },
    universal::Grammar,
};

const G: Grammar = Grammar::Csharp;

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

// Node-local (D487): the walk consumes only the identity whose span equals
// the node's span, keeps the node Unsupported with one diagnostic at the
// node, and rejects only the owner that contains it, never the whole unit.
fn node_local_rejection(
    src: &str,
    node: &str,
    call: Option<&str>,
    definition: Option<(std::ops::Range<usize>, usize)>,
    control: &str,
    gaps: &[(Option<usize>, Option<&str>, usize)],
) {
    let m = mapped(src);
    assert_eq!(m.operations[0].kind, Kind::Module, "{src}");
    let at: Vec<_> = m.operations.iter().filter(|op| op.syntax == node).collect();
    assert_eq!(at.len(), 1, "{src}");
    let op = at[0];
    assert_eq!((op.kind, op.call), (Kind::Unsupported, None), "{src}");
    assert!(
        !m.operations
            .iter()
            .any(|o| o.span == op.span && matches!(o.kind, Kind::Call | Kind::Function)),
        "{src}"
    );
    assert_eq!(
        m.unsupported
            .iter()
            .filter(|u| u.syntax == node)
            .map(|u| (u.cause, u.location.clone(), u.span.clone()))
            .collect::<Vec<_>>(),
        [(
            UnknownCause::UnsupportedConstruct,
            op.location.clone(),
            op.span.clone()
        )],
        "{src}"
    );
    assert!(m.index.complete);
    assert_eq!(
        m.index
            .calls
            .iter()
            .map(|c| c.name.as_deref().unwrap())
            .collect::<Vec<_>>(),
        call.into_iter().collect::<Vec<_>>()
    );
    assert_eq!(
        m.index
            .definitions
            .iter()
            .map(|d| &d.span)
            .collect::<Vec<_>>(),
        definition.iter().map(|d| &d.0).collect::<Vec<_>>()
    );
    let l = lowered(src);
    assert!(l.bodies.is_empty(), "{src}");
    let actual = l
        .gaps
        .iter()
        .map(|gap| {
            assert_eq!(gap.cause, UnknownCause::UnsupportedConstruct);
            (
                gap.owner,
                gap.operation
                    .map(|i| l.inventory.mapped.operations[i].syntax.as_str()),
                gap.location.offset,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(actual, gaps, "{src}");
    let ok = mapped(control);
    assert_eq!(ok.operations[0].kind, Kind::Module);
    assert!(
        ok.operations
            .iter()
            .any(|op| op.kind == Kind::Call && op.call.is_some()),
        "{control}"
    );
}

/// A fieldless named child that is not a comment makes the Call or Member node
/// Unsupported, with exactly one UnsupportedConstruct at that node, and nothing
/// commits a call to the bare method or property name.
fn fieldless(src: &str, node: &str) {
    let m = mapped(src);
    let found = m
        .operations
        .iter()
        .filter(|o| o.syntax == node)
        .collect::<Vec<_>>();
    assert_eq!(found.len(), 1, "{src}: {}", sequence(&m));
    assert_eq!(found[0].kind, Kind::Unsupported, "{src}");
    let at = m
        .unsupported
        .iter()
        .filter(|d| d.syntax == node && d.span == found[0].span && d.location == found[0].location)
        .collect::<Vec<_>>();
    assert_eq!(at.len(), 1, "{src}: {:?}", m.unsupported);
    assert_eq!(at[0].cause, UnknownCause::UnsupportedConstruct);
    assert!(!m.complete, "{src}");
    no_committed_call(&lowered(src), src);
}
fn guards(member: bool) -> [String; 3] {
    let value = if member { "ws.id" } else { "ws" };
    [
        format!("{{sink({value});}}"),
        format!("{{return;}}sink({value});"),
        format!("{{sink({value});}}else{{return;}}"),
    ]
    .map(|body| format!("class T {{ void f(){{if(check(user,ws)){body}}} }}"))
}

#[test]
fn csharp_adapter_validates() {
    let a = adapter(G).expect("C# is activated");
    assert_eq!(a.grammar, G);
    assert_eq!(validate_adapter(a), Ok(()));
}

#[test]
fn csharp_table_equals_admitted_set() {
    use Role::*;
    let expected: Vec<Row> = vec![
        ("compilation_unit", Kind::Module, vec![]),
        ("block", Kind::Block, vec![]),
        ("identifier", Kind::Name, vec![]),
        ("boolean_literal", Kind::Literal, vec![]),
        ("comment", Kind::Trivia, vec![]),
        ("expression_statement", Kind::Transparent, vec![]),
        ("parenthesized_expression", Kind::Transparent, vec![]),
        ("argument", Kind::Transparent, vec![]),
        ("global_statement", Kind::Transparent, vec![]),
        (
            "invocation_expression",
            Kind::Call,
            vec![("function", Callee, true), ("arguments", Arguments, true)],
        ),
        ("argument_list", Kind::Arguments, vec![]),
        (
            "member_access_expression",
            Kind::Member,
            vec![("expression", Receiver, true), ("name", Property, true)],
        ),
        (
            "assignment_expression",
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
            "method_declaration",
            Kind::Function,
            vec![
                ("name", Name, true),
                ("parameters", Parameters, true),
                ("body", Body, true),
            ],
        ),
        ("parameter_list", Kind::Parameters, vec![]),
    ];
    assert_eq!(table(), expected);
    assert_eq!(
        adapter(G).unwrap().hooks,
        [
            Hook {
                node: "argument",
                positions: &[(0, Value)],
                order: Order::Source,
            },
            Hook {
                node: "global_statement",
                positions: &[(0, Value)],
                order: Order::Source,
            },
        ]
    );
}

#[test]
fn csharp_guard_walk_pins() {
    let prefix = "Module/Root Block/Statement Trivia/Other Trivia/Other Block/Other T Function/Statement Trivia/Other Trivia/Other Parameters/Parameters T T Block/Body T Conditional/Statement T T Call/Test Name/Callee Arguments/Arguments T Transparent/Argument Name/Value T Transparent/Argument Name/Value T T Block/Then T";
    let tails = [
        "Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Transparent/Argument Member/Value Name/Receiver T Name/Property T T T T T",
        "Return/Statement T T T Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Transparent/Argument Member/Value Name/Receiver T Name/Property T T T T",
        "Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Transparent/Argument Member/Value Name/Receiver T Name/Property T T T T Block/Else T Return/Statement T T T T T",
    ];
    for (src, tail) in guards(true).iter().zip(tails) {
        assert_eq!(sequence(&mapped(src)), expand(prefix, tail), "{src}");
    }
}

#[test]
fn csharp_guard_lowering_pins() {
    for src in &guards(false) {
        let l = lowered(src);
        assert_eq!(gap_pins(&l), [(Some(0), 22, "identifier")], "{src}");
        assert_eq!(l.sites, [None, None]);
        assert_eq!(l.bodies.iter().map(|b| b.owner).collect::<Vec<_>>(), [None]);
        assert_eq!(l.gaps[0].location.offset, 28);
    }
}

// Follow each copy at the time it executes, including temporary reads of locals.
fn call_parameters(l: &Lowered) -> Vec<Vec<usize>> {
    let ir = &l.bodies.iter().find(|b| b.owner == Some(0)).unwrap().ir;
    assert_eq!(ir.blocks().len(), 1);
    let mut values: BTreeMap<_, _> = ir.params().iter().copied().zip(0..).collect();
    let mut calls = Vec::new();
    let mut receiver = None;
    for instr in ir.blocks()[0].instrs() {
        match instr {
            Instr::Assign {
                dst,
                src: Operand::Local(src),
            } => {
                values.insert(*dst, values[src]);
            }
            Instr::Unsupported {
                dst: Some(dst),
                reason: UnsupportedReason::Expression,
                operands,
            } => {
                assert!(operands.is_empty());
                assert!(receiver.replace(*dst).is_none());
            }
            Instr::Call {
                callee:
                    Callee::Opaque {
                        reason: OpaqueReason::MethodOnValue,
                        receiver: Some(Operand::Local(local)),
                        ..
                    },
                args,
                ..
            } => {
                assert_eq!(receiver.take(), Some(*local));
                calls.push(
                    args.iter()
                        .map(|arg| {
                            let Operand::Local(local) = arg else {
                                panic!("{arg:?}")
                            };
                            values[local]
                        })
                        .collect(),
                );
            }
            _ => panic!("unexpected instruction in copy-only method: {instr:?}"),
        }
    }
    assert!(receiver.is_none());
    calls
}

#[test]
fn wave1_csharp_direct_call() {
    for (args, order) in [("left, right", [0, 1]), ("right, left", [1, 0])] {
        let src = format!("class T {{ void F(A left, A right) {{ Pair({args}); }} }}");
        let l = lowered(&src);
        assert!(l.gaps.is_empty(), "{:?}", l.gaps);
        let [Some((body, point))] = l.sites.as_slice() else {
            panic!("{:?}", l.sites);
        };
        let body = &l.bodies[*body];
        let ops = &l.inventory.mapped.operations;
        let call = &ops[body.locations[&Point::Instr(*point)].operation];
        assert_eq!(&src[call.span.clone()], format!("Pair({args})"));
        let spans: Vec<_> = ops
            .iter()
            .filter(|op| op.role == Role::Argument)
            .map(|op| &src[op.span.clone()])
            .collect();
        assert_eq!(spans, args.split(", ").collect::<Vec<_>>());
        assert!(matches!(
            body.ir.block(point.block).unwrap().instrs()[point.index as usize],
            Instr::Call { .. }
        ));
        assert_eq!(call_parameters(&l), [order]);
    }
}

#[test]
fn wave1_csharp_nested_scope() {
    let inside = lowered("class T { void F(A a) { { A x = a; Take(x); } } }");
    assert!(inside.gaps.is_empty(), "{:?}", inside.gaps);
    assert!(matches!(inside.sites.as_slice(), [Some(_)]));
    let src = "class T { void F(A a) { { A x = a; } Take(x); } }";
    let outside = lowered(src);
    assert!(!gap_pins(&outside).is_empty());
    no_committed_call(&outside, src);
}

#[test]
fn wave1_csharp_sibling_declarations_currently_conflict() {
    // The resolver currently treats C# variable_declaration like JavaScript var.
    // Both names land in the function scope instead of separate sibling scopes.
    for (first, second) in [("a", "b"), ("b", "a")] {
        let src = format!(
            "class T {{ void F(A a, A b) {{ {{ A x = {first}; Take(x); }} {{ A x = {second}; Take(x); }} }} }}"
        );
        let siblings = lowered(&src);
        assert!(
            matches!(gap_pins(&siblings).as_slice(), [(Some(0), _, "identifier")]),
            "{src}: {:?}",
            siblings.gaps
        );
        assert_eq!(siblings.gaps[0].location.offset, src.find("x =").unwrap());
        no_committed_call(&siblings, &src);
    }
}

#[test]
fn wave1_csharp_reassignment() {
    for (first, second, order) in [("a", "b", [0, 1]), ("b", "a", [1, 0])] {
        let src = format!(
            "class T {{ void F(A a, A b) {{ A x = {first}; Take(x); x = {second}; Take(x); }} }}"
        );
        let l = lowered(&src);
        assert!(l.gaps.is_empty(), "{:?}", l.gaps);
        assert_eq!(call_parameters(&l), order.map(|i| [i]));
    }
}

#[test]
fn wave1_csharp_unsupported() {
    for body in [
        "Take(ref a);",
        "Take(out a);",
        "Take(value: a);",
        "A x = a, y = a; Take(x);",
    ] {
        let src = format!("class T {{ void F(A a) {{ {body} }} }}");
        let l = lowered(&src);
        assert!(!gap_pins(&l).is_empty(), "{src}");
        no_committed_call(&l, &src);
    }
}

#[test]
fn csharp_rejected_families_unsupported() {
    node_local_rejection(
        "void f() {}",
        "local_function_statement",
        None,
        Some((0..11, 5)),
        "f(x);",
        &[(None, Some("predefined_type"), 0), (Some(0), None, 5)],
    );
    for (src, node, pins) in [
        (
            "using(x) {}",
            "using_statement",
            "using_statement@0..11 using@0..5",
        ),
        (
            "using var a=x;",
            "local_declaration_statement",
            "local_declaration_statement@0..14 using@0..5 variable_declaration@6..13 implicit_type@6..9 variable_declarator@10..13",
        ),
        (
            "x?.y();",
            "conditional_access_expression",
            "conditional_access_expression@0..4 ?@1..2 member_binding_expression@2..4",
        ),
        (
            "await f();",
            "await_expression",
            "await_expression@0..9 await@0..5",
        ),
        (
            "x = y ?? throw e;",
            "throw_expression",
            "binary_expression@4..16 ??@6..8 throw_expression@9..16 throw@9..14",
        ),
        (
            "if(x is A a) {}",
            "is_pattern_expression",
            "is_pattern_expression@3..11 is@5..7 declaration_pattern@8..11",
        ),
        ("f(out x);", "out", "out@2..5"),
        (
            "lock(x) {}",
            "lock_statement",
            "lock_statement@0..10 lock@0..4",
        ),
        (
            "if(!check(user,ws)){return;}",
            "prefix_unary_expression",
            "prefix_unary_expression@3..18 !@3..4",
        ),
    ] {
        rejected(src, node, pins);
    }
}

#[test]
fn csharp_fieldless_operand_unsupported() {
    // Every named preprocessor extra can sit between the receiver and `.B`
    // (member access) or between the callee and `()` (invocation).
    for directive in [
        "#pragma warning disable",
        "#pragma warning restore CS0168",
        "#region r",
        "#endregion",
        "#line 5",
        "#nullable enable",
        "#error e",
        "#warning w",
        "#define X",
        "#undef X",
    ] {
        fieldless(
            &format!("a\n{directive}\n.B();\n"),
            "member_access_expression",
        );
        fieldless(&format!("a.B\n{directive}\n();\n"), "invocation_expression");
    }
}
