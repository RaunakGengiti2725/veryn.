//! A-17T: the JavaScript shared-route table, activated with exactly the
//! wave-1 admitted rows. Every other node walks to Unsupported, which lowers
//! to an UnsupportedConstruct gap and can never support a proof.
use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    ir::{Instr, Operand, Terminator},
};
use veryn_lang::{
    shared::{Kind, MappedUnit, Role, adapter, lower, map, validate_adapter},
    universal::Grammar,
};

const G: Grammar = Grammar::Javascript;

fn path() -> RepoPath {
    RepoPath::new("demo.js").unwrap()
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
/// The three guard forms: positive, early-return (inverted twin), else.
fn guards(member: bool) -> [String; 3] {
    let value = if member { "ws.id" } else { "ws" };
    [
        format!("{{sink({value});}}"),
        format!("{{return;}}sink({value});"),
        format!("{{sink({value});}}else{{return;}}"),
    ]
    .map(|body| format!("function f(user,ws){{if(check(user,ws)){body}}}"))
}

#[test]
fn javascript_adapter_validates() {
    let a = adapter(G).expect("javascript is activated");
    assert_eq!(a.grammar, G);
    assert_eq!(validate_adapter(a), Ok(()));
}

/// One admitted table row: node kind, rule kind and the expected fields.
type AdmittedRow = (&'static str, Kind, &'static [(&'static str, Role, bool)]);

#[test]
fn javascript_table_equals_admitted_set() {
    // The wave-1 admitted set for JavaScript, copied row for row.
    let admitted: &[AdmittedRow] = &[
        ("program", Kind::Module, &[]),
        ("statement_block", Kind::Block, &[]),
        ("identifier", Kind::Name, &[]),
        ("property_identifier", Kind::Name, &[]),
        ("true", Kind::Literal, &[]),
        ("false", Kind::Literal, &[]),
        ("number", Kind::Literal, &[]),
        ("null", Kind::Literal, &[]),
        ("string", Kind::Literal, &[]),
        ("comment", Kind::Trivia, &[]),
        ("string_fragment", Kind::Trivia, &[]),
        ("expression_statement", Kind::Transparent, &[]),
        ("parenthesized_expression", Kind::Transparent, &[]),
        ("else_clause", Kind::Transparent, &[]),
        ("lexical_declaration", Kind::Transparent, &[]),
        ("variable_declaration", Kind::Transparent, &[]),
        (
            "call_expression",
            Kind::Call,
            &[
                ("function", Role::Callee, true),
                ("arguments", Role::Arguments, true),
            ],
        ),
        ("arguments", Kind::Arguments, &[]),
        (
            "member_expression",
            Kind::Member,
            &[
                ("object", Role::Receiver, true),
                ("property", Role::Property, true),
            ],
        ),
        (
            "assignment_expression",
            Kind::Assign,
            &[("left", Role::Target, true), ("right", Role::Value, true)],
        ),
        (
            "variable_declarator",
            Kind::Assign,
            &[("name", Role::Target, true), ("value", Role::Value, false)],
        ),
        (
            "if_statement",
            Kind::Conditional,
            &[
                ("condition", Role::Test, true),
                ("consequence", Role::Then, true),
                ("alternative", Role::Else, false),
            ],
        ),
        ("return_statement", Kind::Return, &[]),
        (
            "function_declaration",
            Kind::Function,
            &[
                ("name", Role::Name, true),
                ("parameters", Role::Parameters, true),
                ("body", Role::Body, true),
            ],
        ),
        ("formal_parameters", Kind::Parameters, &[]),
        (
            "unary_expression",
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
    assert_eq!(a.hooks[0].node, "else_clause");
    assert_eq!(a.hooks[0].positions, &[(0, Role::Body)]);
    assert_eq!(a.hooks[0].order, veryn_lang::shared::Order::Source);
}

#[test]
fn javascript_guard_walk_pins() {
    let prefix = "Module/Root Function/Statement T Name/Name Parameters/Parameters T Name/Parameter T Name/Parameter T Block/Body T Conditional/Statement T Transparent/Test T Call/Value Name/Callee Arguments/Arguments T Name/Argument T Name/Argument T T Block/Then T";
    let tails = [
        "Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Member/Argument Name/Receiver T Name/Property T T T T",
        "Return/Statement T T T Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Member/Argument Name/Receiver T Name/Property T T T",
        "Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Member/Argument Name/Receiver T Name/Property T T T Transparent/Else T Block/Body T Return/Statement T T T T",
    ];
    for (src, tail) in guards(true).iter().zip(tails) {
        let m = mapped(src);
        assert_eq!(sequence(&m), expand(prefix, tail), "{src}");
        assert!(m.unsupported.is_empty(), "{src}");
    }
}

/// Branch pins: the check result is the branch condition; the sink sits in
/// the Then block (forms 0 and 2) or after the join (form 1); the early
/// return sits on the true edge in form 1 and on the false edge in form 2.
fn assert_branch(l: &lower::Lowered, form: usize) {
    assert!(l.gaps.is_empty(), "{:?}", l.gaps);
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
fn javascript_guard_lowering_pins() {
    for (form, src) in guards(false).iter().enumerate() {
        assert_branch(&lowered(src), form);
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
fn javascript_rejected_families_unsupported() {
    for (src, node, pins) in [
        (
            "const a=<div/>;",
            "jsx_self_closing_element",
            "jsx_self_closing_element@8..14 <@8..9 />@12..14",
        ),
        (
            "const a=<div></div>;",
            "jsx_element",
            "jsx_element@8..19 jsx_opening_element@8..13 <@8..9 >@12..13 jsx_closing_element@13..19 </@13..15 >@18..19",
        ),
        (
            "function* f(){}",
            "generator_function_declaration",
            "generator_function_declaration@0..15 *@8..9",
        ),
        (
            "const g=function*(){};",
            "generator_function",
            "generator_function@8..21 *@16..17",
        ),
        ("new A();", "new_expression", "new_expression@0..7 new@0..3"),
        (
            "x?.y;",
            "member_expression",
            "member_expression@0..4 optional_chain@1..3",
        ),
        (
            "if(-check(user,ws)){return;}",
            "unary_expression",
            "unary_expression@3..18 -@3..4",
        ),
    ] {
        rejected(src, node, pins);
    }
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
fn javascript_fieldless_operand_unsupported() {
    // An HTML-like comment is a named extra. Measured with the pinned grammar,
    // these parse without error and attach it as a fieldless named child of
    // member_expression, in call position and in read position.
    for (src, span, bare, records) in [
        (
            "obj.\n--> n\npublish(x);\n",
            0..18,
            "publish",
            "member_expression@0..18 html_comment@5..10",
        ),
        (
            "let v = obj.\n--> n\nfield;\n",
            8..24,
            "field",
            "member_expression@8..24 html_comment@13..18",
        ),
        (
            "obj. <!-- n\npublish(x);\n",
            0..19,
            "publish",
            "member_expression@0..19 html_comment@5..11",
        ),
        (
            "let v = obj. <!-- n\nfield;\n",
            8..25,
            "field",
            "member_expression@8..25 html_comment@13..19",
        ),
    ] {
        fieldless(
            &mapped(src),
            &lowered(src),
            ("member_expression", span),
            bare,
            records,
        );
    }
}

#[test]
fn javascript_negated_condition() {
    let m = mapped("if(!check(user,ws)){return;}");
    let op = m
        .operations
        .iter()
        .find(|o| o.syntax == "unary_expression")
        .unwrap();
    assert_eq!((op.kind, op.span.clone()), (Kind::Not, 3..18));
    assert!(m.unsupported.is_empty());
    let l = lowered("function f(user,ws){if(!check(user,ws)){return;}sink(ws);}");
    assert!(l.gaps.is_empty(), "{:?}", l.gaps);
    let [Some((body, check)), Some((other, sink))] = l.sites.as_slice() else {
        panic!("{:?}", l.sites)
    };
    assert_eq!(body, other);
    let ir = &l.bodies[*body].ir;
    let entry = ir.block(ir.entry()).unwrap();
    assert_eq!(check.block, ir.entry());
    let dst = entry.instrs()[check.index as usize].dst().unwrap();
    let Terminator::Branch { cond, then_, else_ } = entry.terminator() else {
        panic!("{ir:?}")
    };
    assert_eq!(*cond, Operand::Local(dst));
    assert_eq!(
        ir.block(*then_).unwrap().terminator(),
        &Terminator::Goto(sink.block)
    );
    assert_eq!(
        ir.block(*else_).unwrap().terminator(),
        &Terminator::Return(None)
    );
}
