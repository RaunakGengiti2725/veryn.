//! A-17T: the PHP shared-route table, activated with exactly the wave-1
//! admitted rows. Every other node walks to Unsupported, which lowers to an
//! UnsupportedConstruct gap and can never support a proof.
use veryn_core::{evidence::UnknownCause, id::RepoPath, ir::Instr};
use veryn_lang::{
    shared::{Kind, MappedUnit, Order, Role, adapter, lower, map, validate_adapter},
    universal::Grammar,
};

const G: Grammar = Grammar::Php;

fn path() -> RepoPath {
    RepoPath::new("demo.php").unwrap()
}
fn mapped(src: &str) -> MappedUnit {
    map(G, &path(), src.as_bytes()).unwrap()
}
fn lowered(src: &str) -> lower::Lowered {
    lower::lower(G, &path(), src.as_bytes()).unwrap()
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
fn gap_pins(l: &lower::Lowered) -> Vec<(Option<usize>, usize, &str)> {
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
/// No call at all is lowered: the receiver-bearing or rejected call never
/// becomes a call of its bare method name.
fn no_calls_lowered(src: &str) {
    let l = lowered(src);
    assert!(!l.gaps.is_empty(), "{src}");
    assert!(l.sites.iter().all(Option::is_none));
    assert!(
        l.bodies
            .iter()
            .flat_map(|b| b.ir.blocks())
            .flat_map(|b| b.instrs())
            .all(|i| !matches!(i, Instr::Call { .. }))
    );
}

/// The three guard forms: positive, early-return (inverted twin), else.
fn guards(member: bool) -> [String; 3] {
    let value = if member { "$ws->id" } else { "$ws" };
    [
        format!("{{sink({value});}}"),
        format!("{{return;}}sink({value});"),
        format!("{{sink({value});}}else{{return;}}"),
    ]
    .map(|body| format!("<?php function f(){{if(check($user,$ws)){body}}}"))
}

#[test]
fn php_adapter_validates() {
    let a = adapter(G).expect("php is activated");
    assert_eq!(a.grammar, G);
    assert_eq!(validate_adapter(a), Ok(()));
}

/// One admitted table row: node kind, rule kind and the expected fields.
type AdmittedRow = (&'static str, Kind, &'static [(&'static str, Role, bool)]);

#[test]
fn php_table_equals_admitted_set() {
    // The wave-1 admitted set for PHP, copied row for row.
    let admitted: &[AdmittedRow] = &[
        ("program", Kind::Module, &[]),
        ("compound_statement", Kind::Block, &[]),
        ("name", Kind::Name, &[]),
        ("variable_name", Kind::Name, &[]),
        ("null", Kind::Literal, &[]),
        ("integer", Kind::Literal, &[]),
        ("comment", Kind::Trivia, &[]),
        ("php_tag", Kind::Trivia, &[]),
        ("expression_statement", Kind::Transparent, &[]),
        ("parenthesized_expression", Kind::Transparent, &[]),
        ("argument", Kind::Transparent, &[]),
        (
            "else_clause",
            Kind::Transparent,
            &[("body", Role::Body, true)],
        ),
        (
            "function_call_expression",
            Kind::Call,
            &[
                ("function", Role::Callee, true),
                ("arguments", Role::Arguments, true),
            ],
        ),
        (
            "member_call_expression",
            Kind::Call,
            &[
                ("object", Role::Receiver, true),
                ("name", Role::Callee, true),
                ("arguments", Role::Arguments, true),
            ],
        ),
        (
            "scoped_call_expression",
            Kind::Call,
            &[
                ("scope", Role::Receiver, true),
                ("name", Role::Callee, true),
                ("arguments", Role::Arguments, true),
            ],
        ),
        ("arguments", Kind::Arguments, &[]),
        (
            "member_access_expression",
            Kind::Member,
            &[
                ("object", Role::Receiver, true),
                ("name", Role::Property, true),
            ],
        ),
        (
            "assignment_expression",
            Kind::Assign,
            &[("left", Role::Target, true), ("right", Role::Value, true)],
        ),
        (
            "if_statement",
            Kind::Conditional,
            &[
                ("condition", Role::Test, true),
                ("body", Role::Then, true),
                ("alternative", Role::Else, false),
            ],
        ),
        ("return_statement", Kind::Return, &[]),
        (
            "function_definition",
            Kind::Function,
            &[
                ("name", Role::Name, true),
                ("parameters", Role::Parameters, true),
                ("body", Role::Body, true),
            ],
        ),
        ("formal_parameters", Kind::Parameters, &[]),
        (
            "unary_op_expression",
            Kind::Not,
            &[("argument", Role::Value, true)],
        ),
    ];
    let a = adapter(G).unwrap();
    let rows = a
        .rules
        .iter()
        .map(|r| (r.node, r.kind, r.fields))
        .collect::<Vec<_>>();
    assert_eq!(rows, admitted);
    assert_eq!(a.hooks.len(), 1);
    assert_eq!(a.hooks[0].node, "argument");
    assert_eq!(a.hooks[0].positions, &[(0, Role::Value)]);
    assert_eq!(a.hooks[0].order, Order::Source);
}

#[test]
fn php_guard_walk_pins() {
    let prefix = "Module/Root Trivia/Statement Function/Statement T Name/Name Parameters/Parameters T T Block/Body T Conditional/Statement T Transparent/Test T Call/Value Name/Callee Arguments/Arguments T Transparent/Argument Name/Value Unsupported/Token Name/Other T Transparent/Argument Name/Value Unsupported/Token Name/Other T T Block/Then T";
    let tails = [
        "Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Transparent/Argument Member/Value Name/Receiver Unsupported/Token Name/Other Unsupported/Token Name/Property T T T T",
        "Return/Statement T T T Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Transparent/Argument Member/Value Name/Receiver Unsupported/Token Name/Other Unsupported/Token Name/Property T T T",
        "Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Transparent/Argument Member/Value Name/Receiver Unsupported/Token Name/Other Unsupported/Token Name/Property T T T Transparent/Else T Block/Body T Return/Statement T T T T",
    ];
    for (src, tail) in guards(true).iter().zip(tails) {
        assert_eq!(sequence(&mapped(src)), expand(prefix, tail), "{src}");
    }
}

#[test]
fn php_guard_lowering_pins() {
    // Honest Unknown: without PHP name references, the `$` token of the
    // first variable stays an UnsupportedConstruct in the function body.
    for src in guards(false) {
        let l = lowered(&src);
        assert_eq!(gap_pins(&l), [(Some(0), 20, "$")], "{src}");
        assert_eq!(l.sites, [None, None]);
        assert!(l.bodies.iter().all(|b| b.owner.is_none()));
    }
}

/// One UnsupportedConstruct per rejected construct, at that node, with the
/// listed unsupported spans in order.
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
    assert!(!m.complete, "{src}");
    let l = lowered(src);
    assert!(
        l.gaps
            .iter()
            .any(|g| g.cause == UnknownCause::UnsupportedConstruct),
        "{src}"
    );
}

#[test]
fn php_rejected_families_unsupported() {
    node_local_rejection(
        "<?php $x?->f();",
        "nullsafe_member_call_expression",
        Some("f"),
        None,
        "<?php f();",
        &[(None, Some("$"), 6)],
    );
    assert_eq!(
        sequence(&mapped("<?php A::f();")),
        "Module/Root Trivia/Statement Transparent/Statement Call/Value Member/Callee Name/Receiver Trivia/Token Name/Property Arguments/Arguments Trivia/Token Trivia/Token Trivia/Token"
    );
    for (src, node, pins) in [
        (
            "$x?->y;",
            "nullsafe_member_access_expression",
            "nullsafe_member_access_expression@6..12 $@6..7 ?->@8..11",
        ),
        (
            "include 'a';",
            "include_expression",
            "include_expression@6..17 include@6..13 string@14..17 string_content@15..16",
        ),
        (
            "include_once 'a';",
            "include_once_expression",
            "include_once_expression@6..22 include_once@6..18 string@19..22 string_content@20..21",
        ),
        (
            "require 'a';",
            "require_expression",
            "require_expression@6..17 require@6..13 string@14..17 string_content@15..16",
        ),
        (
            "require_once 'a';",
            "require_once_expression",
            "require_once_expression@6..22 require_once@6..18 string@19..22 string_content@20..21",
        ),
        (
            "goto x;",
            "goto_statement",
            "goto_statement@6..13 goto@6..10",
        ),
        (
            "list($x,$y)=$a;",
            "list_literal",
            "assignment_expression@6..20 list_literal@6..17 list@6..10 $@11..12 $@14..15 $@18..19",
        ),
        (
            "if(-check($user,$ws)){return;}",
            "unary_op_expression",
            "unary_op_expression@9..26 -@9..10 $@16..17 $@22..23",
        ),
    ] {
        rejected(&format!("<?php {src}"), node, pins);
    }
}

#[test]
fn php_receiver_and_operand_gates() {
    assert_eq!(
        sequence(&mapped("<?php $ws->save($x);")),
        "Module/Root Trivia/Statement Transparent/Statement Call/Value Member/Callee Name/Receiver Unsupported/Token Name/Other Trivia/Token Name/Property Arguments/Arguments Trivia/Token Transparent/Argument Name/Value Unsupported/Token Name/Other Trivia/Token Trivia/Token"
    );
    no_calls_lowered("<?php sink($ws->save($x));");
}

/// Case (ii) gate: a named child with no field under a Call or Member node
/// rejects that node. Pins: the node walks to Unsupported, exactly one
/// UnsupportedConstruct is located at it, and no call is committed.
fn fieldless(
    m: &MappedUnit,
    l: &lower::Lowered,
    (node, span): (&str, std::ops::Range<usize>),
    bare: &str,
    records: &str,
) {
    let ops = m
        .operations
        .iter()
        .filter(|o| o.syntax == node && o.span == span)
        .collect::<Vec<_>>();
    assert_eq!(ops.len(), 1, "{node}");
    assert_eq!(ops[0].kind, Kind::Unsupported, "{node}");
    let at = m
        .unsupported
        .iter()
        .filter(|d| d.span == ops[0].span && d.location == ops[0].location)
        .collect::<Vec<_>>();
    assert_eq!(at.len(), 1, "{node}");
    assert_eq!(
        (at[0].syntax.as_str(), at[0].cause),
        (node, UnknownCause::UnsupportedConstruct)
    );
    let actual = m
        .unsupported
        .iter()
        .map(|d| format!("{}@{}..{}", d.syntax, d.span.start, d.span.end))
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(actual, records);
    assert!(!m.complete);
    assert!(!l.gaps.is_empty());
    assert!(
        l.gaps
            .iter()
            .all(|g| g.cause == UnknownCause::UnsupportedConstruct)
    );
    for (i, call) in l.inventory.mapped.index.calls.iter().enumerate() {
        if call.name.as_deref() == Some(bare) {
            assert_eq!(l.sites[i], None, "{bare} committed");
        }
    }
    assert!(l.sites.iter().all(Option::is_none));
    assert!(
        l.bodies
            .iter()
            .flat_map(|b| b.ir.blocks())
            .flat_map(|b| b.instrs())
            .all(|i| !matches!(i, Instr::Call { .. }))
    );
}

#[test]
fn php_fieldless_operand_unsupported() {
    // Inline HTML between PHP tags is a named extra (text_interpolation).
    // Measured with the pinned grammar, after `->` it parses without error as
    // a fieldless named child of member_access_expression. In the nested
    // form only the outer member is rejected; the inner `$a->b` stays mapped.
    for (src, span, bare, records) in [
        (
            "<?php $v = $obj-> ?>t<?php field;\n",
            11..32,
            "field",
            "assignment_expression@6..32 $@6..7 member_access_expression@11..32 $@11..12 ->@15..17 text_interpolation@18..26 php_end_tag@18..20 text@20..21",
        ),
        (
            "<?php $v = $a->b-> ?>t<?php c;\n",
            11..29,
            "c",
            "assignment_expression@6..29 $@6..7 member_access_expression@11..29 $@11..12 ->@13..15 ->@16..18 text_interpolation@19..27 php_end_tag@19..21 text@21..22",
        ),
    ] {
        fieldless(
            &mapped(src),
            &lowered(src),
            ("member_access_expression", span),
            bare,
            records,
        );
    }
}

#[test]
fn php_negated_condition() {
    use veryn_core::ir::{Operand, Terminator};
    let m = mapped("<?php if(!check($user,$ws)){return;}");
    let op = m
        .operations
        .iter()
        .find(|o| o.syntax == "unary_op_expression")
        .unwrap();
    assert_eq!((op.kind, op.span.clone()), (Kind::Not, 9..26));
    assert_eq!(
        m.unsupported
            .iter()
            .map(|u| (u.syntax.as_str(), u.span.clone()))
            .collect::<Vec<_>>(),
        [("$", 16..17), ("$", 22..23)]
    );
    // Variable references and unqualified calls still have independent gaps.
    // Exercise both successors using an operand the PHP route can lower.
    use veryn_core::ir::ConstValue;
    for (prefix, inverted) in [("", false), ("!", true), ("!!", false)] {
        let l = lowered(&format!(
            "<?php function f(){{if({prefix}1){{return;}}return 1;}}"
        ));
        assert!(l.gaps.is_empty(), "{:?}", l.gaps);
        let ir = &l.bodies.iter().find(|b| b.owner == Some(0)).unwrap().ir;
        let Terminator::Branch { cond, then_, else_ } = ir.block(ir.entry()).unwrap().terminator()
        else {
            panic!("{ir:?}")
        };
        assert_eq!(*cond, Operand::Const(ConstValue::Num("1".into())));
        let (early, continuation) = if inverted {
            (else_, then_)
        } else {
            (then_, else_)
        };
        assert_eq!(
            ir.block(*early).unwrap().terminator(),
            &Terminator::Return(None)
        );
        let Terminator::Goto(join) = ir.block(*continuation).unwrap().terminator() else {
            panic!("{ir:?}")
        };
        assert_eq!(
            ir.block(*join).unwrap().terminator(),
            &Terminator::Return(Some(cond.clone()))
        );
    }
}

#[test]
fn wave1_php_direct_call_order() {
    for (src, values) in [
        ("<?php f(1, 2);", ["1", "2"]),
        ("<?php f(2, 1);", ["2", "1"]),
    ] {
        let m = mapped(src);
        assert!(m.unsupported.is_empty());
        assert_eq!(m.index.calls.len(), 1);
        assert_eq!(m.index.calls[0].name.as_deref(), Some("f"));
        let call = &m.operations[3];
        assert_eq!(
            (call.kind, call.call, call.span.clone()),
            (Kind::Call, Some(0), 6..13)
        );
        let arguments: Vec<_> = m
            .operand_order
            .iter()
            .copied()
            .filter(|&i| m.operations[i].role == Role::Argument)
            .collect();
        assert_eq!(arguments, [7, 10]);
        for ((i, span), value) in arguments.into_iter().zip([8..9, 11..12]).zip(values) {
            let arg = &m.operations[i];
            assert_eq!(arg.span, span);
            let literal = &m.operations[i + 1];
            assert_eq!((literal.kind, literal.parent), (Kind::Literal, Some(i)));
            assert_eq!(literal.span, span);
            assert_eq!(&src[span], value);
        }
        let l = lowered(src);
        assert_eq!(gap_pins(&l), [(None, 7, "argument")]);
        assert_eq!(l.gaps[0].location.offset, 8);
        no_calls_lowered(src);
    }
}

#[test]
fn wave1_php_variable_boundary() {
    for original in guards(false) {
        for src in [original.replace("$user,$ws", "$ws,$user"), original] {
            let l = lowered(&src);
            assert_eq!(gap_pins(&l), [(Some(0), 20, "$")]);
            assert_eq!(l.gaps[0].location.offset, src.find('$').unwrap());
            assert_eq!(l.sites, [None, None]);
            no_calls_lowered(&src);
        }
    }
}

#[test]
fn wave1_php_receiver_boundary() {
    let direct = "<?php f();";
    let m = mapped(direct);
    assert!(m.unsupported.is_empty());
    assert_eq!(m.index.calls.len(), 1);
    assert_eq!(m.index.calls[0].name.as_deref(), Some("f"));
    let call = &m.operations[3];
    assert_eq!(
        (call.kind, call.call, call.span.clone()),
        (Kind::Call, Some(0), 6..9)
    );
    let l = lowered(direct);
    assert_eq!(gap_pins(&l), [(None, 3, "function_call_expression")]);
    assert_eq!(l.gaps[0].location.offset, 6);
    no_calls_lowered(direct);

    for (src, syntax, kind, id, span, dollar) in [
        (
            "<?php $x->f();",
            "member_call_expression",
            Kind::Call,
            Some(0),
            6..13,
            6,
        ),
        (
            "<?php $x?->f();",
            "nullsafe_member_call_expression",
            Kind::Unsupported,
            None,
            6..14,
            5,
        ),
    ] {
        let m = mapped(src);
        assert_eq!(m.index.calls.len(), 1);
        assert_eq!(m.index.calls[0].name.as_deref(), Some("f"));
        let op = &m.operations[3];
        assert_eq!(
            (op.syntax.as_str(), op.kind, op.call, op.span.clone()),
            (syntax, kind, id, span)
        );
        assert!(
            !m.operations
                .iter()
                .any(|o| o.syntax == "function_call_expression")
        );
        let l = lowered(src);
        assert_eq!(gap_pins(&l), [(None, dollar, "$")]);
        assert_eq!(l.gaps[0].location.offset, 6);
        no_calls_lowered(src);
    }
}

#[test]
fn wave1_php_recovery_boundary() {
    let intact = mapped("<?php f(1, 2);");
    assert!(intact.unsupported.is_empty());
    assert_eq!(intact.index.calls.len(), 1);
    let src = "<?php f(1, 2;";
    let m = mapped(src);
    assert!(m.index.calls.is_empty());
    assert!(!m.operations.iter().any(|o| o.kind == Kind::Call));
    assert!(
        m.unsupported
            .iter()
            .any(|d| d.cause == UnknownCause::ParseError && d.syntax == ")" && d.span == (12..12))
    );
    let l = lowered(src);
    assert_eq!(gap_pins(&l), [(None, 12, ")")]);
    assert_eq!(l.gaps[0].location.offset, 12);
    no_calls_lowered(src);
}
