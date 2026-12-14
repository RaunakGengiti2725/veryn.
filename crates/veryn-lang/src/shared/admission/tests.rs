use super::super::{
    adapters::{check, production_allowed},
    *,
};
use Grammar::*;
use veryn_core::ir::{Instr, Operand, Terminator};

macro_rules! table {
    ($($node:literal => $kind:ident $( [$( $field:literal : $role:ident $needed:literal ),*] )?),* $(,)?) => {
        &[$(Rule { node: $node, kind: Kind::$kind, fields: &[$($(($field,Role::$role,$needed)),*)?] }),*]
    };
}

const CANDIDATES: &[Adapter] = &[
    Adapter {
        grammar: Go,
        version: VERSION,
        rules: table! {
            "source_file" => Module,
            "block" => Block,
            "statement_list" => Block,
            "identifier" => Name,
            "field_identifier" => Name,
            "true" => Literal,
            "false" => Literal,
            "comment" => Trivia,
            "expression_statement" => Transparent,
            "parenthesized_expression" => Transparent,
            "expression_list" => Transparent,
            "call_expression" => Call ["function": Callee true, "arguments": Arguments true],
            "argument_list" => Arguments,
            "selector_expression" => Member ["operand": Receiver true, "field": Property true],
            "assignment_statement" => Assign ["left": Target true, "right": Value true],
            "if_statement" => Conditional ["condition": Test true, "consequence": Then true, "alternative": Else false],
            "return_statement" => Return,
            "function_declaration" => Function ["name": Name true, "parameters": Parameters true, "body": Body true],
            "parameter_list" => Parameters,
            "parameter_declaration" => Transparent ["name": Parameter true, "type": Other true],
            "type_identifier" => Trivia,
            "package_clause" => Trivia,
        },
        hooks: &[Hook {
            node: "expression_list",
            positions: &[(0, Role::Value)],
            order: Order::Source,
        }],
    },
    Adapter {
        grammar: Java,
        version: VERSION,
        rules: table! {
            "program" => Module,
            "block" => Block,
            "identifier" => Name,
            "true" => Literal,
            "false" => Literal,
            "line_comment" => Trivia,
            "block_comment" => Trivia,
            "expression_statement" => Transparent,
            "parenthesized_expression" => Transparent,
            "method_invocation" => Call ["object": Receiver false, "name": Callee true, "arguments": Arguments true],
            "argument_list" => Arguments,
            "field_access" => Member ["object": Receiver true, "field": Property true],
            "assignment_expression" => Assign ["left": Target true, "right": Value true],
            "if_statement" => Conditional ["condition": Test true, "consequence": Then true, "alternative": Else false],
            "return_statement" => Return,
            "method_declaration" => Function ["name": Name true, "parameters": Parameters true, "body": Body true],
            "formal_parameters" => Parameters,
        },
        hooks: &[],
    },
    Adapter {
        grammar: Csharp,
        version: VERSION,
        rules: table! {
            "compilation_unit" => Module,
            "block" => Block,
            "identifier" => Name,
            "boolean_literal" => Literal,
            "comment" => Trivia,
            "expression_statement" => Transparent,
            "parenthesized_expression" => Transparent,
            "argument" => Transparent,
            "global_statement" => Transparent,
            "invocation_expression" => Call ["function": Callee true, "arguments": Arguments true],
            "argument_list" => Arguments,
            "member_access_expression" => Member ["expression": Receiver true, "name": Property true],
            "assignment_expression" => Assign ["left": Target true, "right": Value true],
            "if_statement" => Conditional ["condition": Test true, "consequence": Then true, "alternative": Else false],
            "return_statement" => Return,
            "method_declaration" => Function ["name": Name true, "parameters": Parameters true, "body": Body true],
            "parameter_list" => Parameters,
        },
        hooks: &[
            Hook {
                node: "argument",
                positions: &[(0, Role::Value)],
                order: Order::Source,
            },
            Hook {
                node: "global_statement",
                positions: &[(0, Role::Value)],
                order: Order::Source,
            },
        ],
    },
    Adapter {
        grammar: Javascript,
        version: VERSION,
        rules: table! {
            "program" => Module,
            "statement_block" => Block,
            "identifier" => Name,
            "property_identifier" => Name,
            "true" => Literal,
            "false" => Literal,
            "number" => Literal,
            "null" => Literal,
            "string" => Literal,
            "comment" => Trivia,
            "string_fragment" => Trivia,
            "expression_statement" => Transparent,
            "parenthesized_expression" => Transparent,
            "else_clause" => Transparent,
            "lexical_declaration" => Transparent,
            "variable_declaration" => Transparent,
            "await_expression" => Await,
            "call_expression" => Call ["function": Callee true, "arguments": Arguments true],
            "arguments" => Arguments,
            "array" => Arguments,
            "member_expression" => Member ["object": Receiver true, "property": Property true],
            "assignment_expression" => Assign ["left": Target true, "right": Value true],
            "variable_declarator" => Assign ["name": Target true, "value": Value false],
            "if_statement" => Conditional ["condition": Test true, "consequence": Then true, "alternative": Else false],
            "return_statement" => Return,
            "function_declaration" => Function ["name": Name true, "parameters": Parameters true, "body": Body true],
            "formal_parameters" => Parameters,
            "unary_expression" => Not ["argument": Value true],
            "try_statement" => Try ["body": Body true, "handler": Handler false, "finalizer": Finalizer false],
            "catch_clause" => Handler ["parameter": Binding false, "body": Body true],
            "finally_clause" => Transparent ["body": Body true],
            "throw_statement" => Throw,
            "for_in_statement" => Loop ["left": Target true, "right": Iterable true, "body": Body true],
        },
        hooks: &[
            Hook {
                node: "else_clause",
                positions: &[(0, Role::Body)],
                order: Order::Source,
            },
            Hook {
                node: "for_in_statement",
                positions: &[],
                order: Order::IterableFirst,
            },
        ],
    },
    Adapter {
        grammar: Php,
        version: VERSION,
        rules: table! {
            "program" => Module,
            "compound_statement" => Block,
            "name" => Name,
            "variable_name" => Name,
            "null" => Literal,
            "integer" => Literal,
            "comment" => Trivia,
            "php_tag" => Trivia,
            "expression_statement" => Transparent,
            "parenthesized_expression" => Transparent,
            "argument" => Transparent,
            "else_clause" => Transparent ["body": Body true],
            "function_call_expression" => Call ["function": Callee true, "arguments": Arguments true],
            "member_call_expression" => Call ["object": Receiver true, "name": Callee true, "arguments": Arguments true],
            "scoped_call_expression" => Call ["scope": Receiver true, "name": Callee true, "arguments": Arguments true],
            "arguments" => Arguments,
            "member_access_expression" => Member ["object": Receiver true, "name": Property true],
            "assignment_expression" => Assign ["left": Target true, "right": Value true],
            "if_statement" => Conditional ["condition": Test true, "body": Then true, "alternative": Else false],
            "return_statement" => Return,
            "function_definition" => Function ["name": Name true, "parameters": Parameters true, "body": Body true],
            "formal_parameters" => Parameters,
            "unary_op_expression" => Not ["argument": Value true],
        },
        hooks: &[Hook {
            node: "argument",
            positions: &[(0, Role::Value)],
            order: Order::Source,
        }],
    },
    Adapter {
        grammar: Ruby,
        version: VERSION,
        rules: table! {
            "program" => Module,
            "body_statement" => Block,
            "then" => Block,
            "else" => Block,
            "identifier" => Name,
            "integer" => Literal,
            "true" => Literal,
            "false" => Literal,
            "comment" => Trivia,
            "call" => Call ["receiver": Receiver false, "method": Callee true, "arguments": Arguments true],
            "argument_list" => Arguments,
            "assignment" => Assign ["left": Target true, "right": Value true],
            "if" => Conditional ["condition": Test true, "consequence": Then true, "alternative": Else false],
            "return" => Return,
            "method" => Function ["name": Name true, "parameters": Parameters true, "body": Body true],
            "method_parameters" => Parameters,
        },
        hooks: &[],
    },
];
#[test]
fn wave1_minimal_candidates_admitted() {
    assert_eq!(CANDIDATES.len(), 6);
    for a in CANDIDATES {
        assert_eq!(check(a), Ok(()), "{:?}", a.grammar);
    }
}
#[test]
fn wave1_cross_grammar_productions_rejected() {
    const PAIRS: &[(Grammar, &[&str])] = &[
        (
            Go,
            &[
                "binary_expression",
                "break_statement",
                "continue_statement",
                "for_statement",
                "method_declaration",
            ],
        ),
        (
            Java,
            &[
                "binary_expression",
                "break_statement",
                "catch_clause",
                "continue_statement",
                "finally_clause",
                "for_statement",
                "string_fragment",
                "ternary_expression",
                "throw_statement",
                "try_statement",
                "variable_declarator",
                "while_statement",
            ],
        ),
        (
            Csharp,
            &[
                "as_expression",
                "attribute",
                "await_expression",
                "binary_expression",
                "break_statement",
                "catch_clause",
                "conditional_expression",
                "continue_statement",
                "finally_clause",
                "for_statement",
                "string_content",
                "throw_statement",
                "try_statement",
                "variable_declaration",
                "variable_declarator",
                "while_statement",
            ],
        ),
        (
            Javascript,
            &[
                "arrow_function",
                "augmented_assignment_expression",
                "binary_expression",
                "break_statement",
                "continue_statement",
                "for_statement",
                "function_expression",
                "method_definition",
                "ternary_expression",
                "while_statement",
            ],
        ),
        (
            Php,
            &[
                "arrow_function",
                "attribute",
                "augmented_assignment_expression",
                "binary_expression",
                "break_statement",
                "catch_clause",
                "conditional_expression",
                "continue_statement",
                "finally_clause",
                "float",
                "for_statement",
                "method_declaration",
                "string",
                "string_content",
                "try_statement",
                "while_statement",
            ],
        ),
        (
            Ruby,
            &[
                "array",
                "as_pattern",
                "block",
                "float",
                "lambda",
                "lambda_parameters",
                "module",
                "optional_parameter",
                "string",
                "string_content",
            ],
        ),
        (Typescript, &["module"]),
        (Tsx, &["module"]),
        (Python, &["expression_list", "global_statement"]),
    ];
    let mut count = 0;
    for &(g, names) in PAIRS {
        let target = candidate(g);
        let language = g.language();
        for &node in names {
            count += 1;
            let id = language.id_for_node_kind(node, true);
            assert!(language.node_kind_is_named(id));
            assert_eq!(language.node_kind_for_id(id), Some(node));
            let rule = CANDIDATES
                .iter()
                .chain([Typescript, Tsx, Python].map(candidate))
                .find_map(|a| a.rule(node))
                .unwrap();
            let mut rules = target.rules.to_vec();
            rules.push(*rule);
            assert_eq!(
                check(&Adapter {
                    rules: rules.leak(),
                    ..*target
                }),
                Err("invalid operation for production"),
                "{g:?} {node}"
            );
        }
    }
    // The JavaScript try, catch, finally, throw and for-in/for-of
    // productions are admitted (79 before), then JavaScript await (74 before).
    assert_eq!(count, 73);
}

/// `IterableFirst` is admitted for exactly one wave-1 production: the
/// JavaScript `for_in_statement` loop, which must carry it. Any other grammar
/// or JavaScript node with that order is rejected by the order check itself.
#[test]
fn admission_rejects_iterable_first_hook_elsewhere() {
    use super::operands;
    let hook = |node, order| Hook {
        node,
        positions: &[],
        order,
    };
    let rule = |node, kind| Rule {
        node,
        kind,
        fields: &[],
    };
    for (g, node, kind) in [
        (Go, "for_statement", Kind::Loop),
        (Java, "enhanced_for_statement", Kind::Loop),
        (Csharp, "foreach_statement", Kind::Loop),
        (Php, "foreach_statement", Kind::Loop),
        (Ruby, "for", Kind::Loop),
        (Javascript, "for_statement", Kind::Loop),
        (Javascript, "while_statement", Kind::Loop),
        (Javascript, "for_in_statement", Kind::Block),
        (Javascript, "statement_block", Kind::Block),
    ] {
        let h = hook(node, Order::IterableFirst);
        assert_eq!(
            operands(g, &rule(node, kind), Some(&h)),
            Err("invalid operand order"),
            "{g:?} {node} {kind:?}"
        );
    }
    let fields: &[Field] = &[
        ("left", Role::Target, true),
        ("right", Role::Iterable, true),
        ("body", Role::Body, true),
    ];
    let js = Rule {
        node: "for_in_statement",
        kind: Kind::Loop,
        fields,
    };
    let order = |h: Option<&Hook>| operands(Javascript, &js, h);
    assert_eq!(
        order(Some(&hook("for_in_statement", Order::IterableFirst))),
        Ok(())
    );
    for o in [Order::Source, Order::ChainedValueFirst] {
        assert_eq!(
            order(Some(&hook("for_in_statement", o))),
            Err("invalid operand order"),
            "{o:?}"
        );
    }
    // The loop must carry the hook: Source order would bind the target first.
    assert_eq!(order(None), Err("invalid operand order"));
    let positioned = Hook {
        node: "for_in_statement",
        positions: &[(0, Role::Body)],
        order: Order::IterableFirst,
    };
    assert_eq!(
        order(Some(&positioned)),
        Err("missing or unexpected position")
    );
    // The same fields under another grammar are not an admitted layout.
    for g in [Go, Java, Csharp, Php, Ruby] {
        assert_eq!(
            operands(
                g,
                &js,
                Some(&hook("for_in_statement", Order::IterableFirst))
            ),
            Err("invalid or ambiguous field"),
            "{g:?}"
        );
    }
    // The published JavaScript table carries exactly that hook.
    let a = adapter(Javascript).unwrap();
    assert_eq!(
        a.hook("for_in_statement"),
        Some(&hook("for_in_statement", Order::IterableFirst))
    );
    assert_eq!(a.rule("for_in_statement").map(|r| r.fields), Some(fields));
}
pub(super) fn candidate(g: Grammar) -> &'static Adapter {
    CANDIDATES
        .iter()
        .find(|a| a.grammar == g)
        .or_else(|| adapter(g))
        .unwrap()
}

fn invalid(edit: impl Fn(&mut Rule), expected: &str) {
    for a in CANDIDATES {
        for kind in [Kind::Call, Kind::Member] {
            if kind == Kind::Member && a.grammar == Ruby {
                continue;
            }
            let mut rules = a.rules.to_vec();
            edit(rules.iter_mut().find(|r| r.kind == kind).unwrap());
            assert_eq!(
                check(&Adapter {
                    rules: rules.leak(),
                    ..*a
                }),
                Err(expected),
                "{:?} {kind:?}",
                a.grammar
            );
        }
    }
}
#[test]
fn wave1_wrong_kind_rejected() {
    invalid(
        |r| {
            r.kind = if r.kind == Kind::Call {
                Kind::Member
            } else {
                Kind::Call
            }
        },
        "invalid operation for production",
    );
}
#[test]
fn wave1_wrong_field_role_rejected() {
    invalid(
        |r| {
            let mut fields = r.fields.to_vec();
            fields[0].1 = if fields[0].1 == Role::Callee {
                Role::Receiver
            } else {
                Role::Callee
            };
            r.fields = fields.leak();
        },
        "invalid or ambiguous field",
    );
    let a = candidate(Ruby);
    let mut rules = a.rules.to_vec();
    rules
        .iter_mut()
        .find(|r| r.kind == Kind::Call)
        .unwrap()
        .fields = &[
        ("receiver", Role::Callee, true),
        ("arguments", Role::Arguments, true),
    ];
    assert_eq!(
        check(&Adapter {
            rules: rules.leak(),
            ..*a
        }),
        Err("invalid or ambiguous field")
    );
}
#[test]
fn wave1_missing_required_operand_rejected() {
    invalid(|r| r.fields = &r.fields[1..], "missing required operand");
}

// The shared route activates exactly the grammars in WAVE1_ACTIVE, with the candidate tables.
const WAVE1_ACTIVE: [Grammar; 6] = [Go, Java, Csharp, Javascript, Php, Ruby];

#[test]
fn wave1_inactive_until_tables() {
    for a in CANDIDATES {
        if WAVE1_ACTIVE.contains(&a.grammar) {
            assert_eq!(adapter(a.grammar), Some(a));
            assert_eq!(validate_adapter(a), Ok(()));
        } else {
            assert_eq!(adapter(a.grammar), None);
            assert_eq!(validate_adapter(a), Err("unmapped grammar"));
        }
    }
}

#[test]
fn baseline_admission_unchanged() {
    for g in [Typescript, Tsx, Python] {
        for r in rules::baseline(g).unwrap() {
            assert!(production_allowed(g, r));
        }
        for node in [
            "method_invocation",
            "selector_expression",
            "member_call_expression",
            "invocation_expression",
        ] {
            for kind in [Kind::Member, Kind::Call] {
                assert!(!production_allowed(
                    g,
                    &Rule {
                        node,
                        kind,
                        fields: &[]
                    }
                ));
            }
        }
    }
}
pub(super) fn mapped(g: Grammar, source: &str) -> MappedUnit {
    let path = RepoPath::new("demo").unwrap();
    universal::with_index(&[(g, &path, source.as_bytes())], |idx, root| {
        finish_with(idx, root, |i, r| {
            walk::collect_recording(
                candidate(g),
                i,
                r,
                &mut Default::default(),
                Some(source.as_bytes()),
            )
        })
    })
    .pop()
    .unwrap()
    .unwrap()
}
pub(super) fn lowered(g: Grammar, source: &str) -> lower::Lowered {
    let bytes = source.as_bytes();
    lower::lower_with(
        scope::resolve_mapped(mapped(g, source), bytes).unwrap(),
        bytes,
    )
    .unwrap()
}

pub(super) fn guards(g: Grammar, member: bool) -> [String; 3] {
    let value = if member && g != Ruby { "ws.id" } else { "ws" };
    match g {
        Go => [
            format!("package p\nfunc f(user,ws T){{if check(user,ws) {{sink({value})}}}}"),
            format!("package p\nfunc f(user,ws T){{if check(user,ws) {{return}};sink({value})}}"),
            format!(
                "package p\nfunc f(user,ws T){{if check(user,ws) {{sink({value})}} else {{return}}}}"
            ),
        ],
        Ruby => [
            "sink(ws)\nend",
            "return\nend\nsink(ws)",
            "sink(ws)\nelse\nreturn\nend",
        ]
        .map(|body| format!("def f(user,ws)\nif check(user,ws)\n{body}\nend")),
        Java | Csharp | Javascript | Php => {
            let (head, tail) = match g {
                Javascript => ("function f(user,ws){", "}"),
                Php => ("<?php function f(){", "}"),
                _ => ("class T { void f(){", "} }"),
            };
            [
                format!("{{sink({value});}}"),
                format!("{{return;}}sink({value});"),
                format!("{{sink({value});}}else{{return;}}"),
            ]
            .map(|body| {
                let src = format!("{head}if(check(user,ws)){body}{tail}");
                if g == Php {
                    src.replace("user", "$user")
                        .replace("ws", "$ws")
                        .replace(".id", "->id")
                } else {
                    src
                }
            })
        }
        _ => unreachable!(),
    }
}
fn sequence(m: &MappedUnit) -> String {
    m.operations
        .iter()
        .map(|o| format!("{:?}/{:?}", o.kind, o.role))
        .collect::<Vec<_>>()
        .join(" ")
}
#[test]
fn wave1_guarded_sink_walk_kinds() {
    // The prefix is shared up to the first branch body. Include anonymous tokens.
    for (g, prefix, tails) in [
        (
            Go,
            "Module/Root Trivia/Statement Trivia/Other Trivia/Other Function/Statement T Name/Name Parameters/Parameters T Transparent/Parameter Name/Parameter T Name/Parameter Trivia/Other T Block/Body T Block/Statement Conditional/Statement T Call/Test Name/Callee Arguments/Arguments T Name/Argument T Name/Argument T Block/Then T Block/Statement",
            [
                "Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Member/Argument Name/Receiver T Name/Property T T T",
                "Return/Statement T T T Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Member/Argument Name/Receiver T Name/Property T T",
                "Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Member/Argument Name/Receiver T Name/Property T T T Block/Else T Block/Statement Return/Statement T T T",
            ],
        ),
        (
            Java,
            "Module/Root Block/Statement Trivia/Other Trivia/Other Block/Other T Function/Statement Trivia/Other Trivia/Other Parameters/Parameters T T Block/Body T Conditional/Statement T Transparent/Test T Call/Value Name/Callee Arguments/Arguments T Name/Argument T Name/Argument T T Block/Then T",
            [
                "Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Member/Argument Name/Receiver T Name/Property T T T T T",
                "Return/Statement T T T Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Member/Argument Name/Receiver T Name/Property T T T T",
                "Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Member/Argument Name/Receiver T Name/Property T T T T Block/Else T Return/Statement T T T T T",
            ],
        ),
        (
            Csharp,
            "Module/Root Block/Statement Trivia/Other Trivia/Other Block/Other T Function/Statement Trivia/Other Trivia/Other Parameters/Parameters T T Block/Body T Conditional/Statement T T Call/Test Name/Callee Arguments/Arguments T Transparent/Argument Name/Value T Transparent/Argument Name/Value T T Block/Then T",
            [
                "Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Transparent/Argument Member/Value Name/Receiver T Name/Property T T T T T",
                "Return/Statement T T T Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Transparent/Argument Member/Value Name/Receiver T Name/Property T T T T",
                "Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Transparent/Argument Member/Value Name/Receiver T Name/Property T T T T Block/Else T Return/Statement T T T T T",
            ],
        ),
        (
            Javascript,
            "Module/Root Function/Statement T Name/Name Parameters/Parameters T Name/Parameter T Name/Parameter T Block/Body T Conditional/Statement T Transparent/Test T Call/Value Name/Callee Arguments/Arguments T Name/Argument T Name/Argument T T Block/Then T",
            [
                "Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Member/Argument Name/Receiver T Name/Property T T T T",
                "Return/Statement T T T Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Member/Argument Name/Receiver T Name/Property T T T",
                "Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Member/Argument Name/Receiver T Name/Property T T T Transparent/Else T Block/Body T Return/Statement T T T T",
            ],
        ),
        (
            Php,
            "Module/Root Trivia/Statement Function/Statement T Name/Name Parameters/Parameters T T Block/Body T Conditional/Statement T Transparent/Test T Call/Value Name/Callee Arguments/Arguments T Transparent/Argument Name/Value Unsupported/Token Name/Other T Transparent/Argument Name/Value Unsupported/Token Name/Other T T Block/Then T",
            [
                "Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Transparent/Argument Member/Value Name/Receiver Unsupported/Token Name/Other Unsupported/Token Name/Property T T T T",
                "Return/Statement T T T Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Transparent/Argument Member/Value Name/Receiver Unsupported/Token Name/Other Unsupported/Token Name/Property T T T",
                "Transparent/Statement Call/Value Name/Callee Arguments/Arguments T Transparent/Argument Member/Value Name/Receiver Unsupported/Token Name/Other Unsupported/Token Name/Property T T T Transparent/Else T Block/Body T Return/Statement T T T T",
            ],
        ),
        (
            Ruby,
            "Module/Root Function/Statement T Name/Name Parameters/Parameters T Name/Parameter T Name/Parameter T Block/Body Conditional/Statement T Call/Test Name/Callee Arguments/Arguments T Name/Argument T Name/Argument T Block/Then",
            [
                "Call/Statement Name/Callee Arguments/Arguments T Name/Argument T T T",
                "Return/Statement T T Call/Statement Name/Callee Arguments/Arguments T Name/Argument T T",
                "Call/Statement Name/Callee Arguments/Arguments T Name/Argument T Block/Else T Return/Statement T T T",
            ],
        ),
    ] {
        for (src, tail) in guards(g, true).iter().zip(tails) {
            let expected = format!("{prefix} {tail}")
                .split_whitespace()
                .map(|v| if v == "T" { "Trivia/Token" } else { v })
                .collect::<Vec<_>>()
                .join(" ");
            assert_eq!(sequence(&mapped(g, src)), expected, "{g:?} {src}");
        }
    }
    assert_eq!(
        sequence(&mapped(Ruby, "sink(ws.id)")),
        "Module/Root Call/Statement Name/Callee Arguments/Arguments Trivia/Token Unsupported/Argument Name/Other Trivia/Token Name/Callee Trivia/Token"
    );
    // panic may be shadowed. Keep both calls on the ordinary statement path.
    let go = mapped(Go, "package p\nfunc f(){panic(x);next()}");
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

    let ruby = lowered(Ruby, "def f(x)\nreturn x\nend");
    let ops = &ruby.inventory.mapped.operations;
    let ret = ops.iter().position(|o| o.kind == Kind::Return).unwrap();
    assert!(
        ops.iter()
            .any(|o| o.parent == Some(ret) && o.role == Role::Value && o.kind == Kind::Arguments)
    );
    assert!(ruby.bodies.iter().all(|b| b.owner.is_none()));
    // `end` is Ruby Trivia now; a Ruby return value is an argument list,
    // which lowering still rejects at the return.
    assert_eq!(gap_pins(&ruby), [(Some(0), 9, "return")]);
}

pub(super) fn gap_pins(l: &lower::Lowered) -> Vec<(Option<usize>, usize, &str)> {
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

pub(super) fn assert_branch(l: &lower::Lowered, form: usize) {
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
                matches!(term,Terminator::Goto(target) if target.index()==3),
                "{ir:?}"
            );
        }
    }
}

#[test]
fn wave1_guard_branch_lowered() {
    for a in CANDIDATES {
        let g = a.grammar;
        for (form, src) in guards(g, false).iter().enumerate() {
            let typed;
            let src = if matches!(g, Java | Csharp) {
                typed = src.replace("void f()", "void f(T user,T ws)");
                &typed
            } else {
                src
            };
            let l = lowered(g, src);
            let expected: &[(Option<usize>, usize, &str)] = match g {
                Javascript | Go | Java | Csharp => {
                    assert_branch(&l, form);
                    continue;
                }
                Php => &[(Some(0), 20, "$")],
                // A receiverless Ruby call is a method on self: scope Dynamic.
                Ruby => &[(Some(0), 13, "call")],
                _ => unreachable!(),
            };
            assert_eq!(gap_pins(&l), expected, "{src}");
            assert_eq!(l.sites, [None, None]);
            assert!(l.bodies.iter().all(|b| b.owner.is_none()));
        }
    }
    // This parser-level control makes no claim about legal Java compilation units.
    let java_module_branch_control = lowered(Java, "if (check()) { sink(); }");
    assert_branch(&java_module_branch_control, 0);
}

#[test]
fn wave1_collision_gates() {
    // The public parser already rejects missing suites. Exercise the walker's
    // independent check directly on the recovered tree, with no indexed sites.
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&Python.language()).unwrap();
    let tree = parser.parse("if x:\n", None).unwrap();
    assert!(!tree.root_node().has_error());
    let empty = mapped(Python, "");
    let (ops, _, gaps) =
        walk::collect_with(candidate(Python), &empty.index, tree.root_node()).unwrap();
    let block = ops.iter().find(|o| o.syntax == "block").unwrap();
    assert_eq!(block.kind, Kind::Unsupported);
    assert!(
        gaps.iter()
            .any(|d| d.span == block.span && d.cause == UnknownCause::UnsupportedConstruct)
    );
    let java = mapped(Java, "if (check()) {}");
    assert!(java.unsupported.is_empty());
    assert!(
        java.operations
            .iter()
            .any(|o| o.syntax == "block" && o.kind == Kind::Block)
    );
}

// These productions leave an identity in the index. They are node-local
// (D487): the walk consumes only the identity whose span equals the node's
// span, keeps the node Unsupported with one diagnostic at the node, and
// rejects only the owner that contains it, never the whole unit.
#[allow(clippy::too_many_arguments)]
fn node_local_rejection(
    g: Grammar,
    src: &str,
    node: &str,
    call: Option<&str>,
    definition: Option<(Range<usize>, usize)>,
    control: &str,
    gaps: &[(Option<usize>, Option<&str>, usize)],
) {
    let path = RepoPath::new("demo").unwrap();
    let bytes = src.as_bytes();
    let m = universal::with_index(&[(g, &path, bytes)], |index, root| {
        finish_with(index, root, |i, r| walk::collect_with(candidate(g), i, r))
    })
    .pop()
    .unwrap()
    .unwrap();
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
    let l = lower::lower_with(scope::resolve_mapped(m, bytes).unwrap(), bytes).unwrap();
    assert!(l.bodies.is_empty(), "{src}");
    assert_eq!(
        l.gaps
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
            .collect::<Vec<_>>(),
        gaps,
        "{src}"
    );
    let ok = mapped(g, control);
    assert_eq!(ok.operations[0].kind, Kind::Module);
    assert!(
        ok.operations
            .iter()
            .any(|op| op.kind == Kind::Call && op.call.is_some()),
        "{control}"
    );
}

fn rejected(g: Grammar, src: &str, node: &str, expected: &str) {
    let m = mapped(g, src);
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
    let paired = g == Ruby
        && matches!(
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
}
#[test]
fn wave1_receiver_calls_never_drop_receiver() {
    assert_eq!(
        sequence(&mapped(Php, "<?php $ws->save($x);")),
        "Module/Root Trivia/Statement Transparent/Statement Call/Value Member/Callee Name/Receiver Unsupported/Token Name/Other Trivia/Token Name/Property Arguments/Arguments Trivia/Token Transparent/Argument Name/Value Unsupported/Token Name/Other Trivia/Token Trivia/Token"
    );
    assert_eq!(
        sequence(&mapped(Java, "ws.save(x);")),
        "Module/Root Transparent/Statement Call/Value Member/Callee Name/Receiver Trivia/Token Name/Property Arguments/Arguments Trivia/Token Name/Argument Trivia/Token Trivia/Token"
    );
    assert_eq!(
        sequence(&mapped(Ruby, "ws.save(x)")),
        "Module/Root Call/Statement Member/Callee Name/Receiver Trivia/Token Name/Property Arguments/Arguments Trivia/Token Name/Argument Trivia/Token"
    );
    for (g, src, node, pins) in [
        (
            Java,
            "ws.<T>save(x);",
            "method_invocation",
            "method_invocation@0..13 type_arguments@3..6 <@3..4 type_identifier@4..5 >@5..6",
        ),
        (Ruby, "ws&.save(x)", "call", "call@0..11 &.@2..4"),
        (Ruby, "ws.id", "call", "call@0..5"),
        (
            Go,
            "package p\nfunc f(){f[int](x)}",
            "type_conversion_expression",
            "type_conversion_expression@19..28 generic_type@19..25 type_arguments@20..25 [@20..21 type_elem@21..24 ]@24..25",
        ),
        (
            Go,
            "package p\nfunc f(){f[int,string](x,y)}",
            "call_expression",
            "call_expression@19..37 type_arguments@20..32 [@20..21 type_elem@21..24 type_elem@25..31 ]@31..32",
        ),
    ] {
        rejected(g, src, node, pins);
    }
    for (g, src) in [
        (Java, "sink(new A());"),
        (Java, "sink(ws.save(x));"),
        (Ruby, "sink(ws.save(x))"),
        (Php, "<?php sink($ws->save($x));"),
    ] {
        let l = lowered(g, src);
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
}

#[test]
fn wave1_rejected_families_stay_unsupported() {
    // An absent table entry alone would not catch an overly broad engine rule.
    assert!(!production_allowed(
        Go,
        &Rule {
            node: "defer_statement",
            kind: Kind::Transparent,
            fields: &[],
        }
    ));
    node_local_rejection(
        Java,
        "new A();",
        "object_creation_expression",
        Some("A"),
        None,
        "f(x);",
        &[(None, Some("new"), 0)],
    );
    node_local_rejection(
        Java,
        "take(x -> x);",
        "lambda_expression",
        Some("take"),
        Some((5..11, 5)),
        "take(f(x));",
        &[(None, Some("->"), 7), (Some(0), None, 5)],
    );
    node_local_rejection(
        Csharp,
        "void f() {}",
        "local_function_statement",
        None,
        Some((0..11, 5)),
        "f(x);",
        &[(None, Some("predefined_type"), 0), (Some(0), None, 5)],
    );
    node_local_rejection(
        Php,
        "<?php $x?->f();",
        "nullsafe_member_call_expression",
        Some("f"),
        None,
        "<?php f();",
        &[(None, Some("$"), 6)],
    );
    assert_eq!(
        sequence(&mapped(Php, "<?php A::f();")),
        "Module/Root Trivia/Statement Transparent/Statement Call/Value Member/Callee Name/Receiver Trivia/Token Name/Property Arguments/Arguments Trivia/Token Trivia/Token Trivia/Token"
    );
    node_local_rejection(
        Ruby,
        "f do x end",
        "do_block",
        Some("f"),
        Some((2..10, 2)),
        "f(x)",
        &[(None, Some("do"), 2), (Some(0), None, 2)],
    );
    node_local_rejection(
        Ruby,
        "f { x }",
        "block",
        Some("f"),
        Some((2..7, 2)),
        "f(x)",
        &[(None, Some("block_body"), 4), (Some(0), None, 2)],
    );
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
        rejected(Go, &format!("package p\nfunc f(){{{body}}}"), node, pins);
    }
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
        rejected(Java, src, node, pins);
    }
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
        rejected(Csharp, src, node, pins);
    }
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
        rejected(Javascript, src, node, pins);
    }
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
        rejected(Php, &format!("<?php {src}"), node, pins);
    }
    for (src, node, pins) in [
        ("begin x end", "begin", "begin@0..11 begin@0..5"),
        (
            "begin x; rescue; y end",
            "rescue",
            "begin@0..22 begin@0..5 rescue@9..18 rescue@9..15",
        ),
        (
            "begin x; ensure; y end",
            "ensure",
            "begin@0..22 begin@0..5 ensure@9..18 ensure@9..15 empty_statement@15..16",
        ),
        ("yield x", "yield", "yield@0..7 yield@0..5"),
        ("unless x then y end", "unless", "unless@0..19 unless@0..6"),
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
            "unary@3..21 not@3..6",
        ),
        (
            "if !check(user,ws) then return end",
            "unary",
            "unary@3..18 !@3..4",
        ),
    ] {
        rejected(Ruby, src, node, pins);
    }
}
mod wave1;
