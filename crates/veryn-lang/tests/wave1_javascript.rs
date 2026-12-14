//! A-17T: the JavaScript shared-route table, activated with exactly the
//! wave-1 admitted rows. Every other node walks to Unsupported, which lowers
//! to an UnsupportedConstruct gap and can never support a proof.
use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    ir::{AllocKind, FunctionIr, Instr, LocalId, Operand, Terminator},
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
        ("await_expression", Kind::Await, &[]),
        (
            "call_expression",
            Kind::Call,
            &[
                ("function", Role::Callee, true),
                ("arguments", Role::Arguments, true),
            ],
        ),
        ("arguments", Kind::Arguments, &[]),
        ("array", Kind::Arguments, &[]),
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
        (
            "try_statement",
            Kind::Try,
            &[
                ("body", Role::Body, true),
                ("handler", Role::Handler, false),
                ("finalizer", Role::Finalizer, false),
            ],
        ),
        (
            "catch_clause",
            Kind::Handler,
            &[
                ("parameter", Role::Binding, false),
                ("body", Role::Body, true),
            ],
        ),
        (
            "finally_clause",
            Kind::Transparent,
            &[("body", Role::Body, true)],
        ),
        ("throw_statement", Kind::Throw, &[]),
        (
            "for_in_statement",
            Kind::Loop,
            &[
                ("left", Role::Target, true),
                ("right", Role::Iterable, true),
                ("body", Role::Body, true),
            ],
        ),
    ];
    let a = adapter(G).unwrap();
    let rows = a
        .rules
        .iter()
        .map(|r| (r.node, r.kind, r.fields))
        .collect::<Vec<_>>();
    assert_eq!(rows, admitted);
    assert_eq!(a.hooks.len(), 2);
    assert_eq!(a.hooks[0].node, "else_clause");
    assert_eq!(a.hooks[0].positions, &[(0, Role::Body)]);
    assert_eq!(a.hooks[0].order, veryn_lang::shared::Order::Source);
    assert_eq!(a.hooks[1].node, "for_in_statement");
    assert_eq!(a.hooks[1].positions, &[]);
    assert_eq!(a.hooks[1].order, veryn_lang::shared::Order::IterableFirst);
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

/// Follows plain local copies back to the local that produced the value.
fn origin(ir: &FunctionIr, mut local: LocalId) -> LocalId {
    while let Some(src) = ir
        .blocks()
        .iter()
        .flat_map(|b| b.instrs())
        .find_map(|i| match i {
            Instr::Assign {
                dst,
                src: Operand::Local(src),
            } if *dst == local => Some(*src),
            _ => None,
        })
    {
        local = src;
    }
    local
}

/// The elements of the array allocated into `local`, if one is.
fn array_of(ir: &FunctionIr, local: LocalId) -> Option<&[Operand]> {
    ir.blocks()
        .iter()
        .flat_map(|b| b.instrs())
        .find_map(|i| match i {
            Instr::Alloc {
                dst,
                kind: AllocKind::Array(elements),
            } if *dst == origin(ir, local) => Some(elements.as_slice()),
            _ => None,
        })
}

/// The single committed call: its body and its argument locals.
fn committed_call(l: &lower::Lowered) -> (&FunctionIr, Vec<LocalId>) {
    let [Some((body, site))] = l.sites.as_slice() else {
        panic!("{:?} {:?}", l.sites, l.gaps)
    };
    let ir = &l.bodies[*body].ir;
    let Instr::Call { args, .. } = &ir.block(site.block).unwrap().instrs()[site.index as usize]
    else {
        panic!("{ir:?}")
    };
    let args = args
        .iter()
        .map(|a| match a {
            Operand::Local(local) => *local,
            other => panic!("{other:?}"),
        })
        .collect();
    (ir, args)
}

/// Pins a call whose array argument lowers: no gap, two arguments, the first
/// is the `text` parameter and the second an array of exactly the `id`
/// parameter (each `[name]` nesting level adds one array).
fn array_call(src: &str, text: usize, id: usize, depth: usize) {
    let m = mapped(src);
    assert!(
        m.operations
            .iter()
            .filter(|o| o.syntax == "array")
            .all(|o| o.kind == Kind::Arguments),
        "{src}"
    );
    assert!(!m.unsupported.iter().any(|d| d.syntax == "array"), "{src}");
    let l = lowered(src);
    assert!(l.gaps.is_empty(), "{src} {:?}", l.gaps);
    let (ir, args) = committed_call(&l);
    assert_eq!(args.len(), 2, "{src}");
    let params = ir.params();
    assert_eq!(origin(ir, args[0]), params[text], "{src}");
    let mut value = args[1];
    for _ in 0..depth {
        let elements = array_of(ir, value).unwrap_or_else(|| panic!("{src} {ir:?}"));
        let [Operand::Local(element)] = elements else {
            panic!("{src} {elements:?}")
        };
        value = *element;
    }
    assert_eq!(origin(ir, value), params[id], "{src}");
}

/// Pins a call argument the table does not admit: the node walks to
/// Unsupported with exactly one UnsupportedConstruct located at it, the
/// listed records in order, one lowering gap at `gap`, and no committed call.
fn unsupported_argument(
    src: &str,
    node: (&str, std::ops::Range<usize>),
    records: &str,
    gap: usize,
) {
    let m = mapped(src);
    let ops = m
        .operations
        .iter()
        .filter(|o| o.syntax == node.0 && o.span == node.1)
        .collect::<Vec<_>>();
    assert_eq!(ops.len(), 1, "{src}");
    assert_eq!(ops[0].kind, Kind::Unsupported, "{src}");
    let at = m
        .unsupported
        .iter()
        .filter(|d| d.span == ops[0].span && d.location == ops[0].location)
        .collect::<Vec<_>>();
    assert_eq!(at.len(), 1, "{src}");
    assert_eq!(
        (at[0].syntax.as_str(), at[0].cause),
        (node.0, UnknownCause::UnsupportedConstruct)
    );
    let actual = m
        .unsupported
        .iter()
        .map(|d| format!("{}@{}..{}", d.syntax, d.span.start, d.span.end))
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(actual, records, "{src}");
    assert!(!m.complete, "{src}");
    let l = lowered(src);
    let gaps = l
        .gaps
        .iter()
        .map(|g| (g.cause, g.location.offset))
        .collect::<Vec<_>>();
    assert_eq!(gaps, [(UnknownCause::UnsupportedConstruct, gap)], "{src}");
    assert!(l.sites.iter().all(Option::is_none), "{src}");
    assert!(
        l.bodies
            .iter()
            .flat_map(|b| b.ir.blocks())
            .flat_map(|b| b.instrs())
            .all(|i| !matches!(i, Instr::Call { .. } | Instr::Alloc { .. })),
        "{src}"
    );
}

#[test]
fn javascript_array_argument_lowers() {
    // The receiver is a parameter or an import, so the call itself resolves.
    array_call(
        "function f(pool, text, id) { pool.query(text, [id]); }",
        1,
        2,
        1,
    );
    array_call(
        "import { db } from './db';\nfunction f(text, id) { db.get(text, [id]); }",
        0,
        1,
        1,
    );
    array_call("function f(text, id) { query(text, [id,]); }", 0, 1, 1);
    // A free global receiver keeps its own gap at the receiver, exactly as
    // `pool.query(text, id)` does without an array; the array adds none.
    for src in [
        "function f(text, id) { pool.query(text, [id]); }",
        "function f(text, id) { pool.query(text, id); }",
    ] {
        let m = mapped(src);
        assert!(m.complete && m.unsupported.is_empty(), "{src}");
        let l = lowered(src);
        let gaps = l
            .gaps
            .iter()
            .map(|g| (g.cause, g.location.offset))
            .collect::<Vec<_>>();
        assert_eq!(gaps, [(UnknownCause::UnsupportedConstruct, 23)], "{src}");
        assert_eq!(l.sites, [None], "{src}");
    }
}

#[test]
fn javascript_array_spread_unsupported() {
    unsupported_argument(
        "function g(text, ids) { f(text, [...ids]); }",
        ("array", 32..40),
        "array@32..40 [@32..33 spread_element@33..39 ...@33..36 ]@39..40",
        32,
    );
}

#[test]
fn javascript_array_hole_unsupported() {
    for (src, span, records) in [
        (
            "function g(text, id) { f(text, [, id]); }",
            31..37,
            "array@31..37 [@31..32 ]@36..37",
        ),
        (
            "function g(text, id) { f(text, [id, , id]); }",
            31..41,
            "array@31..41 [@31..32 ]@40..41",
        ),
    ] {
        unsupported_argument(src, ("array", span.clone()), records, span.start);
    }
}

#[test]
fn javascript_array_value_lowers() {
    let src = "function g(text, id) { const a = [id]; f(text, a); }";
    let m = mapped(src);
    assert!(m.complete && m.unsupported.is_empty());
    let array = m.operations.iter().find(|o| o.syntax == "array").unwrap();
    assert_eq!((array.kind, array.role), (Kind::Arguments, Role::Value));
    array_call(src, 0, 1, 1);
}

#[test]
fn javascript_nested_array_lowers() {
    // The generic array check admits any expression element, and the inner
    // array is itself an admitted row, so it lowers to an array of an array.
    array_call("function g(text, id) { f(text, [[id]]); }", 0, 1, 2);
}

#[test]
fn javascript_object_argument_stays_unsupported() {
    // Object literals are out of scope: the base outcome, unchanged. The
    // lowering gap sits at the shorthand property inside the object.
    unsupported_argument(
        "function g(text, id) { f(text, {id}); }",
        ("object", 31..35),
        "object@31..35 shorthand_property_identifier@32..34",
        32,
    );
}
