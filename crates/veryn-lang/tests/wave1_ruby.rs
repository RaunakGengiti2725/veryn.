//! A-17T: the Ruby shared-route table, activated with exactly the wave-1
//! admitted rows. Every other node walks to Unsupported, which lowers to an
//! UnsupportedConstruct gap and can never support a proof.
use std::ops::Range;
use veryn_core::{evidence::UnknownCause, id::RepoPath, ir::Instr};
use veryn_lang::{
    shared::{Kind, MappedUnit, Role, Unsupported, adapter, lower, map, validate_adapter},
    universal::{Grammar, Location},
};

const G: Grammar = Grammar::Ruby;

fn path() -> RepoPath {
    RepoPath::new("demo.rb").unwrap()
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
fn location(offset: usize) -> Location {
    Location {
        offset,
        line: 1,
        column: offset + 1,
    }
}
/// A construct rejected at the root: the whole unit is one Unsupported record
/// at the root node, nothing is lowered, and the control snippet still maps.
fn root_rejection(
    src: &str,
    call: Option<&str>,
    definition: Option<(Range<usize>, usize)>,
    control: &str,
) {
    let m = mapped(src);
    assert!(!m.complete && m.operations.is_empty() && m.operand_order.is_empty());
    assert_eq!(
        m.unsupported,
        [Unsupported {
            syntax: "program".into(),
            span: 0..src.len(),
            location: location(0),
            cause: UnknownCause::UnsupportedConstruct
        }]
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
    assert!(l.bodies.is_empty());
    assert_eq!(l.sites, vec![None; usize::from(call.is_some())]);
    let mut gaps = vec![(None, location(0))];
    if let Some((_, offset)) = definition {
        gaps.push((Some(0), location(offset)));
    }
    assert_eq!(
        l.gaps
            .iter()
            .map(|gap| {
                assert_eq!(gap.cause, UnknownCause::UnsupportedConstruct);
                assert_eq!(gap.operation, None);
                (gap.owner, gap.location.clone())
            })
            .collect::<Vec<_>>(),
        gaps
    );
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
fn guards() -> [String; 3] {
    [
        "sink(ws)\nend",
        "return\nend\nsink(ws)",
        "sink(ws)\nelse\nreturn\nend",
    ]
    .map(|body| format!("def f(user,ws)\nif check(user,ws)\n{body}\nend"))
}

#[test]
fn ruby_adapter_validates() {
    let a = adapter(G).expect("ruby is activated");
    assert_eq!(a.grammar, G);
    assert_eq!(validate_adapter(a), Ok(()));
}

/// One admitted table row: node kind, rule kind and the expected fields.
type AdmittedRow = (&'static str, Kind, &'static [(&'static str, Role, bool)]);

#[test]
fn ruby_table_equals_admitted_set() {
    // The wave-1 admitted set for Ruby, copied row for row.
    let admitted: &[AdmittedRow] = &[
        ("program", Kind::Module, &[]),
        ("body_statement", Kind::Block, &[]),
        ("then", Kind::Block, &[]),
        ("else", Kind::Block, &[]),
        ("identifier", Kind::Name, &[]),
        ("integer", Kind::Literal, &[]),
        ("true", Kind::Literal, &[]),
        ("false", Kind::Literal, &[]),
        ("comment", Kind::Trivia, &[]),
        (
            "call",
            Kind::Call,
            &[
                ("method", Role::Callee, true),
                ("arguments", Role::Arguments, true),
            ],
        ),
        ("argument_list", Kind::Arguments, &[]),
        (
            "assignment",
            Kind::Assign,
            &[("left", Role::Target, true), ("right", Role::Value, true)],
        ),
        (
            "if",
            Kind::Conditional,
            &[
                ("condition", Role::Test, true),
                ("consequence", Role::Then, true),
                ("alternative", Role::Else, false),
            ],
        ),
        ("return", Kind::Return, &[]),
        (
            "method",
            Kind::Function,
            &[
                ("name", Role::Name, true),
                ("parameters", Role::Parameters, true),
                ("body", Role::Body, true),
            ],
        ),
        ("method_parameters", Kind::Parameters, &[]),
    ];
    let a = adapter(G).unwrap();
    let rows = a
        .rules
        .iter()
        .map(|r| (r.node, r.kind, r.fields))
        .collect::<Vec<_>>();
    assert_eq!(rows, admitted);
    assert!(a.hooks.is_empty());
}

#[test]
fn ruby_guard_walk_pins() {
    let prefix = "Module/Root Function/Statement T Name/Name Parameters/Parameters T Name/Parameter T Name/Parameter T Block/Body Conditional/Statement T Call/Test Name/Callee Arguments/Arguments T Name/Argument T Name/Argument T Block/Then";
    let tails = [
        "Call/Statement Name/Callee Arguments/Arguments T Name/Argument T Unsupported/Token Unsupported/Token",
        "Return/Statement T Unsupported/Token Call/Statement Name/Callee Arguments/Arguments T Name/Argument T Unsupported/Token",
        "Call/Statement Name/Callee Arguments/Arguments T Name/Argument T Block/Else T Return/Statement T Unsupported/Token Unsupported/Token",
    ];
    for (src, tail) in guards().iter().zip(tails) {
        assert_eq!(sequence(&mapped(src)), expand(prefix, tail), "{src}");
    }
    // A receiver-bearing argument is Unsupported, never a bare `id` call.
    assert_eq!(
        sequence(&mapped("sink(ws.id)")),
        "Module/Root Call/Statement Name/Callee Arguments/Arguments Trivia/Token Unsupported/Argument Name/Other Trivia/Token Name/Callee Trivia/Token"
    );
    let ruby = lowered("def f(x)\nreturn x\nend");
    let ops = &ruby.inventory.mapped.operations;
    let ret = ops.iter().position(|o| o.kind == Kind::Return).unwrap();
    assert!(
        ops.iter()
            .any(|o| o.parent == Some(ret) && o.role == Role::Value && o.kind == Kind::Arguments)
    );
    assert!(ruby.bodies.iter().all(|b| b.owner.is_none()));
    assert_eq!(gap_pins(&ruby), [(Some(0), 13, "end")]);
}

#[test]
fn ruby_guard_lowering_pins() {
    // The keyword `end` token stays an UnsupportedConstruct inside the method,
    // so no Ruby body is lowered and no site is committed.
    for (form, src) in guards().iter().enumerate() {
        let l = lowered(src);
        assert_eq!(
            gap_pins(&l),
            [(Some(0), [28, 24, 32][form], "end")],
            "{src}"
        );
        assert_eq!(l.sites, [None, None]);
        assert!(l.bodies.iter().all(|b| b.owner.is_none()));
    }
}

/// One UnsupportedConstruct per rejected construct, at that node, with the
/// listed unsupported spans in order. Ruby keyword nodes that share their
/// name with their keyword token produce a node record and a token record.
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
        .enumerate()
        .filter(|(_, o)| o.syntax == node && o.kind == Kind::Unsupported)
        .collect::<Vec<_>>();
    let paired = matches!(
        node,
        "retry" | "begin" | "rescue" | "ensure" | "yield" | "unless"
    );
    assert_eq!(found.len(), if paired { 2 } else { 1 }, "{src}");
    if paired {
        assert_ne!(found[0].0, found[1].0);
        assert_ne!(found[0].1.role, Role::Token);
        assert_eq!(found[1].1.role, Role::Token);
        assert_eq!(found[1].1.parent, Some(found[0].0));
    }
    for (_, op) in found {
        assert!(
            m.unsupported
                .iter()
                .any(|d| d.syntax == node && d.span == op.span && d.location == op.location)
        );
    }
    assert!(!m.complete, "{src}");
}

#[test]
fn ruby_rejected_families_unsupported() {
    root_rejection("f do x end", Some("f"), Some((2..10, 2)), "f(x)");
    root_rejection("f { x }", Some("f"), Some((2..7, 2)), "f(x)");
    for (src, node, pins) in [
        ("begin x end", "begin", "begin@0..11 begin@0..5 end@8..11"),
        (
            "begin x; rescue; y end",
            "rescue",
            "begin@0..22 begin@0..5 rescue@9..18 rescue@9..15 end@19..22",
        ),
        (
            "begin x; ensure; y end",
            "ensure",
            "begin@0..22 begin@0..5 ensure@9..18 ensure@9..15 empty_statement@15..16 end@19..22",
        ),
        ("yield x", "yield", "yield@0..7 yield@0..5"),
        (
            "unless x then y end",
            "unless",
            "unless@0..19 unless@0..6 then@9..13 end@16..19",
        ),
        ("x if y", "if_modifier", "if_modifier@0..6"),
        (
            "x unless y",
            "unless_modifier",
            "unless_modifier@0..10 unless@2..8",
        ),
        ("x while y", "while_modifier", "while_modifier@0..9"),
        (
            "x until y",
            "until_modifier",
            "until_modifier@0..9 until@2..7",
        ),
        (
            "x rescue y",
            "rescue_modifier",
            "rescue_modifier@0..10 rescue@2..8",
        ),
        ("retry", "retry", "retry@0..5 retry@0..5"),
        (
            "if not check(user,ws) then return end",
            "unary",
            "unary@3..21 not@3..6 then@22..26 end@34..37",
        ),
        (
            "if !check(user,ws) then return end",
            "unary",
            "unary@3..18 !@3..4 then@19..23 end@31..34",
        ),
    ] {
        rejected(src, node, pins);
    }
}

#[test]
fn ruby_receiver_and_operand_gates() {
    for (src, pins) in [
        ("ws.save(x)", "call@0..10"),
        ("ws&.save(x)", "call@0..11 &.@2..4"),
        ("ws.id", "call@0..5"),
    ] {
        rejected(src, "call", pins);
    }
    no_calls_lowered("sink(ws.save(x))");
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
fn ruby_fieldless_operand_unsupported() {
    // A heredoc body is a named extra. Measured with the pinned grammar, a
    // body that ends between a receiver call and `.publish` parses without
    // error as a fieldless named child of the outer call.
    // The receiver call `load(..)` is Unsupported too, for its heredoc_beginning.
    for (src, span, records) in [
        (
            "load(<<~T)\n  body\nT\n  .publish(y)\n",
            0..33,
            "call@0..33 call@0..10 heredoc_beginning@5..9 heredoc_body@10..19 heredoc_content@10..18 heredoc_end@18..19",
        ),
        (
            "load(<<~T)\n  body\nT\n  &.publish(y)\n",
            0..34,
            "call@0..34 call@0..10 heredoc_beginning@5..9 heredoc_body@10..19 heredoc_content@10..18 heredoc_end@18..19 &.@22..24",
        ),
    ] {
        assert_eq!(heredoc_children(src).2, 1, "{src}");
        fieldless(
            &mapped(src),
            &lowered(src),
            ("call", span),
            "publish",
            records,
        );
    }
}

/// Walks the real parse tree. Returns whether a `call` with no `receiver`
/// field has a fieldless named `heredoc_body` child, how many calls have no
/// receiver, and how many fieldless `heredoc_body` children any call has.
fn heredoc_children(src: &str) -> (bool, usize, usize) {
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_ruby::LANGUAGE.into())
        .unwrap();
    let tree = parser.parse(src, None).unwrap();
    let (mut found, mut receiverless, mut any) = (false, 0, 0);
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        let mut cursor = node.walk();
        let children = node.children(&mut cursor).collect::<Vec<_>>();
        if node.kind() == "call" {
            let bare = node.child_by_field_name("receiver").is_none();
            receiverless += usize::from(bare);
            for (i, child) in children.iter().enumerate() {
                if child.is_named()
                    && child.kind() == "heredoc_body"
                    && node.field_name_for_child(i as u32).is_none()
                {
                    any += 1;
                    found |= bare;
                }
            }
        }
        stack.extend(children);
    }
    (found, receiverless, any)
}

#[test]
fn ruby_heredoc_body_placements() {
    // D523: Ruby mA7b is equivalent for the current table only because every
    // measured fieldless heredoc_body sits under a call with a receiver, and
    // the Call row rejects receivers. These receiverless placements put the
    // body elsewhere; a grammar change that moves it under such a call fails.
    for (src, receiverless, records, gaps, sites) in [
        (
            "a = <<~T; publish \\\n  body\nT\n  (x)\n",
            1,
            "heredoc_beginning@4..8 heredoc_body@26..28 heredoc_content@26..27 heredoc_end@27..28 parenthesized_statements@31..34",
            vec![(None, Some(4), 4)],
            vec![None],
        ),
        (
            "a = <<~T; publish \\\n  body\nT\n  x\n",
            1,
            "heredoc_beginning@4..8 heredoc_body@26..28 heredoc_content@26..27 heredoc_end@27..28",
            vec![(None, Some(4), 4)],
            vec![None],
        ),
        (
            "a = <<~T; publish(\n  body\nT\n  x)\n",
            1,
            "heredoc_beginning@4..8 heredoc_body@18..27 heredoc_content@18..26 heredoc_end@26..27",
            vec![(None, Some(4), 4)],
            vec![None],
        ),
        (
            "a = <<~T; publish x,\n  body\nT\n  y\n",
            1,
            "heredoc_beginning@4..8 heredoc_body@20..29 heredoc_content@20..28 heredoc_end@28..29",
            vec![(None, Some(4), 4)],
            vec![None],
        ),
        (
            "publish <<~T, (\n  body\nT\n  y)\n",
            1,
            "heredoc_beginning@8..12 parenthesized_statements@14..29 heredoc_body@15..24 heredoc_content@15..23 heredoc_end@23..24",
            vec![(None, Some(4), 8)],
            vec![None],
        ),
        (
            "a = <<~T; publish(x) {\n  body\nT\n  }\n",
            1,
            "program@0..36",
            vec![(None, None, 0), (Some(0), None, 21)],
            vec![None],
        ),
        (
            // `publish.(..)` has the receiver `publish`, so no call here is receiverless.
            "a = <<~T; publish.(\n  body\nT\n  x)\n",
            0,
            "heredoc_beginning@4..8 call@10..33 heredoc_body@19..28 heredoc_content@19..27 heredoc_end@27..28",
            vec![(None, Some(4), 4)],
            vec![None],
        ),
        (
            // A parse error: the continuation after `(x)` is not a call.
            "a = <<~T; publish(x)\\\n  body\nT\n\n",
            1,
            "program@0..32 heredoc_beginning@4..8 call@10..28 ERROR@17..20 argument_list@17..20 (@17..18 identifier@18..19 )@19..20 heredoc_body@28..30 heredoc_content@28..29 heredoc_end@29..30",
            vec![(None, Some(4), 4)],
            vec![],
        ),
    ] {
        assert_eq!(heredoc_children(src), (false, receiverless, 0), "{src}");
        let m = mapped(src);
        let actual = m
            .unsupported
            .iter()
            .map(|d| format!("{}@{}..{}", d.syntax, d.span.start, d.span.end))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(actual, records, "{src}");
        assert!(!m.complete, "{src}");
        let l = lowered(src);
        assert_eq!(
            l.gaps
                .iter()
                .map(|g| {
                    assert_eq!(g.cause, UnknownCause::UnsupportedConstruct);
                    (g.owner, g.operation, g.location.offset)
                })
                .collect::<Vec<_>>(),
            gaps,
            "{src}"
        );
        assert_eq!(l.sites, sites, "{src}");
        assert!(l.bodies.is_empty(), "{src}");
    }
    // Control: the detector finds the case (ii) child, which sits under the
    // receiver-bearing outer call and not under the receiverless `load(..)`.
    assert_eq!(
        heredoc_children("load(<<~T)\n  body\nT\n  .publish(y)\n"),
        (false, 1, 1)
    );
}

/// A receiver-bearing call is Unsupported at the call node and commits no call.
fn receiver_rejected(src: &str, span: Range<usize>, bare: &str) {
    let m = mapped(src);
    let call = m
        .operations
        .iter()
        .find(|o| o.syntax == "call" && o.span == span)
        .unwrap();
    assert_eq!(call.kind, Kind::Unsupported, "{src}");
    assert_eq!(
        m.unsupported
            .iter()
            .filter(|d| d.syntax == "call" && d.span == span && d.location == call.location)
            .count(),
        1,
        "{src}"
    );
    let l = lowered(src);
    assert!(!l.gaps.is_empty(), "{src}");
    for (i, c) in l.inventory.mapped.index.calls.iter().enumerate() {
        if c.name.as_deref() == Some(bare) {
            assert_eq!(l.sites[i], None, "{src}");
        }
    }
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

#[test]
fn ruby_receiver_calls_rejected() {
    // D523: the Ruby mA7b equivalence rests on the Call row rejecting every
    // receiver. ruby_receiver_and_operand_gates pins the unsupported records
    // of ws.save(x) and ws&.save(x); this adds the lowering side and the
    // heredoc case (ii) snippet. A later table that admits a Ruby receiver
    // must kill mA7b with ruby_fieldless_operand_unsupported instead.
    receiver_rejected("ws.save(x)", 0..10, "save");
    receiver_rejected("ws&.save(x)", 0..11, "save");
    receiver_rejected("load(<<~T)\n  body\nT\n  .publish(y)\n", 0..33, "publish");
    receiver_rejected("load(<<~T)\n  body\nT\n  &.publish(y)\n", 0..34, "publish");
}
