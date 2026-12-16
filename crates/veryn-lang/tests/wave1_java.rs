//! Java on the shared tree-sitter route: the activated table, walk and
//! lowering pins, rejected families, receiver gates and fieldless operands.

use std::collections::BTreeMap;
use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    ir::{Callee, Instr, OpaqueReason, Operand, Point, Terminator, UnsupportedReason},
};
use veryn_lang::{
    shared::{
        Field, Kind, MappedUnit, Role, adapter,
        lower::{Lowered, lower},
        map, validate_adapter,
    },
    universal::Grammar,
};

const G: Grammar = Grammar::Java;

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

fn assert_branch(l: &Lowered, form: usize) {
    assert!(l.gaps.is_empty());
    let [Some((body, check)), Some((other, sink))] = l.sites.as_slice() else {
        panic!("{:?}", l.sites)
    };
    assert_eq!(body, other);
    let ir = &l.bodies[*body].ir;
    assert_eq!(ir.blocks().len(), 4);
    assert_eq!(check.block, ir.entry());
    assert_eq!(sink.block.index(), if form == 1 { 3 } else { 1 });
    for (site, name) in [(check, "check"), (sink, "sink")] {
        assert_eq!(
            l.inventory.mapped.index.calls[usize::from(name == "sink")]
                .name
                .as_deref(),
            Some(name)
        );
        assert!(matches!(
            ir.block(site.block).unwrap().instrs()[site.index as usize],
            Instr::Call { .. }
        ));
    }
    let dst = ir.blocks()[0].instrs()[check.index as usize].dst().unwrap();
    let Terminator::Branch { cond, then_, else_ } = ir.blocks()[0].terminator() else {
        panic!("{ir:?}")
    };
    assert_eq!(cond, &Operand::Local(dst));
    assert_eq!((then_.index(), else_.index()), (1, 2));
    for i in 1..=3 {
        let term = ir.blocks()[i].terminator();
        if i == 3 || (form == 1 && i == 1) || (form == 2 && i == 2) {
            assert!(matches!(term, Terminator::Return(None)), "{ir:?}");
        } else {
            assert!(
                matches!(term, Terminator::Goto(target) if target.index() == 3),
                "{ir:?}"
            );
        }
    }
}

#[test]
fn java_adapter_validates() {
    let a = adapter(G).expect("Java is activated");
    assert_eq!(a.grammar, G);
    assert_eq!(validate_adapter(a), Ok(()));
}

#[test]
fn java_table_equals_admitted_set() {
    use Role::*;
    let expected: Vec<Row> = vec![
        ("program", Kind::Module, vec![]),
        ("block", Kind::Block, vec![]),
        ("identifier", Kind::Name, vec![]),
        ("true", Kind::Literal, vec![]),
        ("false", Kind::Literal, vec![]),
        ("line_comment", Kind::Trivia, vec![]),
        ("block_comment", Kind::Trivia, vec![]),
        ("expression_statement", Kind::Transparent, vec![]),
        ("parenthesized_expression", Kind::Transparent, vec![]),
        (
            "method_invocation",
            Kind::Call,
            vec![
                ("object", Receiver, false),
                ("name", Callee, true),
                ("arguments", Arguments, true),
            ],
        ),
        ("argument_list", Kind::Arguments, vec![]),
        (
            "field_access",
            Kind::Member,
            vec![("object", Receiver, true), ("field", Property, true)],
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
        ("formal_parameters", Kind::Parameters, vec![]),
    ];
    assert_eq!(table(), expected);
    assert!(adapter(G).unwrap().hooks.is_empty());
}

#[test]
fn java_guard_walk_pins() {
    let prefix = "Module/Root Block/Statement Trivia/Other Trivia/Other Block/Other T Function/Statement Trivia/Other Trivia/Other Parameters/Parameters T T Block/Body T Conditional/Statement T Transparent/Test T Call/Value Name/Callee Arguments/Arguments T Name/Argument T Name/Argument T T Block/Then T";
    let tails = [
        "Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Member/Argument Name/Receiver T Name/Property T T T T T",
        "Return/Statement T T T Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Member/Argument Name/Receiver T Name/Property T T T T",
        "Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Member/Argument Name/Receiver T Name/Property T T T T Block/Else T Return/Statement T T T T T",
    ];
    for (src, tail) in guards(true).iter().zip(tails) {
        assert_eq!(sequence(&mapped(src)), expand(prefix, tail), "{src}");
    }
}

#[test]
fn java_guard_lowering_pins() {
    for src in &guards(false) {
        let l = lowered(src);
        assert_eq!(gap_pins(&l), [(Some(0), 22, "identifier")], "{src}");
        assert_eq!(l.sites, [None, None]);
        assert_eq!(l.bodies.iter().map(|b| b.owner).collect::<Vec<_>>(), [None]);
        assert_eq!(l.gaps[0].location.offset, 28);
    }
    // This parser-level control makes no claim about legal Java compilation units.
    // It pins the edges: the sink only on the true edge, Then and Else not swapped.
    assert_branch(&lowered("if (check()) { sink(); }"), 0);
}

#[test]
fn java_rejected_families_unsupported() {
    node_local_rejection(
        "new A();",
        "object_creation_expression",
        Some("A"),
        None,
        "f(x);",
        &[(None, Some("new"), 0)],
    );
    node_local_rejection(
        "take(x -> x);",
        "lambda_expression",
        Some("take"),
        Some((5..11, 5)),
        "take(f(x));",
        &[(None, Some("->"), 7), (Some(0), None, 5)],
    );
    for (src, node, pins) in [
        (
            "try (A a=b) {}",
            "try_with_resources_statement",
            "try_with_resources_statement@0..14 try@0..3 resource_specification@4..11 resource@5..10 type_identifier@5..6",
        ),
        (
            "for(A a:xs) {}",
            "enhanced_for_statement",
            "enhanced_for_statement@0..14 type_identifier@4..5",
        ),
        (
            "switch(x){default:break;}",
            "switch_expression",
            "switch_expression@0..25 switch@0..6 switch_block@9..25 switch_block_statement_group@10..24 switch_label@10..17 default@10..17 break_statement@18..24 break@18..23",
        ),
        (
            "assert x;",
            "assert_statement",
            "assert_statement@0..9 assert@0..6",
        ),
        (
            "synchronized(x) {}",
            "synchronized_statement",
            "synchronized_statement@0..18 synchronized@0..12",
        ),
        (
            "if(!check(user,ws)){return;}",
            "unary_expression",
            "unary_expression@3..18 !@3..4",
        ),
    ] {
        rejected(src, node, pins);
    }
}

#[test]
fn java_receiver_and_operand_gates() {
    assert_eq!(
        sequence(&mapped("ws.save(x);")),
        "Module/Root Transparent/Statement Call/Value Member/Callee Name/Receiver Trivia/Token Name/Property Arguments/Arguments Trivia/Token Name/Argument Trivia/Token Trivia/Token"
    );
    rejected(
        "ws.<T>save(x);",
        "method_invocation",
        "method_invocation@0..13 type_arguments@3..6 <@3..4 type_identifier@4..5 >@5..6",
    );
    for src in ["sink(new A());", "sink(ws.save(x));"] {
        let l = lowered(src);
        assert!(!l.gaps.is_empty(), "{src}");
        no_committed_call(&l, src);
    }
}

#[test]
fn java_fieldless_operand_unsupported() {
    // `super` after a qualifier has no field under field_access and method_invocation.
    fieldless("x = Outer.super.f;", "field_access");
    fieldless("Outer.super.m();", "method_invocation");
}

// Resolve copies at the point of each call, before later writes change the local.
fn call_parameters(l: &Lowered) -> Vec<Vec<usize>> {
    assert!(l.gaps.is_empty(), "{:?}", l.gaps);
    let ir = &l.bodies.iter().find(|b| b.owner == Some(0)).unwrap().ir;
    assert_eq!(ir.blocks().len(), 1);
    assert_eq!(ir.params().len(), 2);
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
            } if operands.is_empty() => assert!(receiver.replace(*dst).is_none()),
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
                            let Operand::Local(id) = arg else {
                                panic!("{arg:?}")
                            };
                            values[id]
                        })
                        .collect(),
                );
            }
            _ => panic!("unexpected instruction: {instr:?}"),
        }
    }
    assert!(receiver.is_none());
    assert_eq!(calls.len(), l.sites.len());
    assert!(l.sites.iter().all(Option::is_some));
    calls
}

#[test]
fn wave1_java_direct_call() {
    for (first, second, order) in [("left", "right", [0, 1]), ("right", "left", [1, 0])] {
        let call = format!("pair({first}, {second})");
        let src = format!("class T {{ void f(A left, A right) {{ {call}; }} }}");
        let l = lowered(&src);
        assert_eq!(call_parameters(&l), [order]);
        let (body, point) = l.sites[0].unwrap();
        let body = &l.bodies[body];
        let ops = &l.inventory.mapped.operations;
        let op = &ops[body.locations[&Point::Instr(point)].operation];
        let start = src.find(&call).unwrap();
        assert_eq!(op.span, start..start + call.len());
        let a = start + "pair(".len();
        let b = a + first.len() + 2;
        let spans: Vec<_> = ops
            .iter()
            .filter(|o| o.role == Role::Argument)
            .map(|o| o.span.clone())
            .collect();
        assert_eq!(spans, [a..a + first.len(), b..b + second.len()]);
    }
}

#[test]
fn wave1_java_nested_scope() {
    let src = "class T { void f(A a, A b) { { A x = a; } take(x); } }";
    let outside = lowered(src);
    assert!(!gap_pins(&outside).is_empty());
    no_committed_call(&outside, src);
    for (first, second, order) in [("a", "b", [[0], [1]]), ("b", "a", [[1], [0]])] {
        let src = format!(
            "class T {{ void f(A a, A b) {{ {{ A x = {first}; take(x); }} {{ A y = {second}; take(y); }} }} }}"
        );
        assert_eq!(call_parameters(&lowered(&src)), order);

        // The local table cannot yet represent distinct bindings with the same name.
        let repeated = src.replace("A y", "A x").replace("take(y)", "take(x)");
        let l = lowered(&repeated);
        let [gap] = l.gaps.as_slice() else {
            panic!("{repeated}: {:?}", l.gaps);
        };
        assert_eq!(gap.cause, UnknownCause::UnsupportedConstruct);
        assert_eq!(gap.owner, Some(0));
        assert_eq!(gap.location.offset, repeated.rfind("x =").unwrap());
        no_committed_call(&l, &repeated);
    }
}

#[test]
fn wave1_java_reassignment() {
    for (first, second, order) in [("a", "b", [[0], [1]]), ("b", "a", [[1], [0]])] {
        let src = format!(
            "class T {{ void f(A a, A b) {{ A x = {first}; take(x); x = {second}; take(x); }} }}"
        );
        assert_eq!(call_parameters(&lowered(&src)), order);
    }
}

#[test]
fn wave1_java_unsupported() {
    for stmt in [
        "A x = a, y = b; take(x);",
        "A x; take(x);",
        "take(\"\"\"\ntext\n\"\"\");",
    ] {
        let src = format!("class T {{ void f(A a, A b) {{ {stmt} }} }}");
        let l = lowered(&src);
        assert!(!gap_pins(&l).is_empty(), "{src}");
        no_committed_call(&l, &src);
    }
}
