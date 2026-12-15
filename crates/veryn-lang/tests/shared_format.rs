use veryn_core::{evidence::UnknownCause, id::RepoPath};
use veryn_lang::{
    shared::{self, Adapter, Field, Kind, Order, Role, adapter, map, validate_adapter},
    universal::{Grammar, REGISTRY, index},
};

const ACTIVE: [Grammar; 3] = [Grammar::Typescript, Grammar::Tsx, Grammar::Python];
/// The shared route activates exactly these wave-1 grammars.
const WAVE1_ACTIVE: [Grammar; 6] = [
    Grammar::Go,
    Grammar::Java,
    Grammar::Csharp,
    Grammar::Javascript,
    Grammar::Php,
    Grammar::Ruby,
];

fn path() -> RepoPath {
    RepoPath::new("case").unwrap()
}

fn altered(a: &Adapter, fields: &'static [Field]) -> Adapter {
    let mut rules = a.rules.to_vec();
    rules
        .iter_mut()
        .find(|r| r.kind == Kind::Call)
        .unwrap()
        .fields = fields;
    Adapter {
        rules: rules.leak(),
        ..*a
    }
}

#[test]
fn adapter_contracts() {
    for g in ACTIVE {
        let a = adapter(g).unwrap();
        assert_eq!(a.grammar, g);
        assert_eq!(a.version, "1");
        assert_eq!(Some(a.rules), shared::rules(g));
        validate_adapter(a).unwrap();
        assert!(validate_adapter(&Adapter { version: "2", ..*a }).is_err());
        assert!(validate_adapter(&Adapter { hooks: &[], ..*a }).is_err());
        let mut hooks = a.hooks.to_vec();
        hooks
            .iter_mut()
            .find(|h| h.order == Order::IterableFirst)
            .unwrap()
            .order = Order::Source;
        assert!(
            validate_adapter(&Adapter {
                hooks: hooks.leak(),
                ..*a
            })
            .is_err()
        );
        let mut rules = a.rules.to_vec();
        rules[1] = rules[0];
        assert!(
            validate_adapter(&Adapter {
                rules: rules.leak(),
                ..*a
            })
            .is_err()
        );
        let mut hooks = a.hooks.to_vec();
        hooks[1] = hooks[0];
        assert!(
            validate_adapter(&Adapter {
                hooks: hooks.leak(),
                ..*a
            })
            .is_err()
        );
    }
}

#[test]
fn adapter_foreign_field() {
    for g in ACTIVE {
        let a = adapter(g).unwrap();
        assert!(
            a.rules
                .iter()
                .any(|r| r.fields.iter().any(|f| f.0 == "body"))
        );
        assert!(
            validate_adapter(&altered(
                a,
                &[
                    ("body", Role::Callee, true),
                    ("arguments", Role::Arguments, true)
                ]
            ))
            .is_err()
        );
    }
}

#[test]
fn adapter_ambiguous_roles() {
    for g in ACTIVE {
        let a = adapter(g).unwrap();
        for fields in [
            &[
                ("function", Role::Arguments, true),
                ("arguments", Role::Callee, true),
            ][..],
            &[
                ("function", Role::Callee, true),
                ("arguments", Role::Callee, true),
            ],
            &[
                ("function", Role::Callee, true),
                ("function", Role::Arguments, true),
            ],
        ] {
            assert!(validate_adapter(&altered(a, fields)).is_err());
        }
    }
    let a = adapter(Grammar::Tsx).unwrap();
    for slots in [
        &[(0, Role::Body), (0, Role::Test)][..],
        &[(1, Role::Body)],
        &[(0, Role::Test)],
    ] {
        let mut hooks = a.hooks.to_vec();
        hooks
            .iter_mut()
            .find(|h| h.node == "else_clause")
            .unwrap()
            .positions = slots;
        assert!(
            validate_adapter(&Adapter {
                hooks: hooks.leak(),
                ..*a
            })
            .is_err()
        );
    }
}

#[test]
fn adapter_missing_operand() {
    for g in ACTIVE {
        let a = adapter(g).unwrap();
        assert!(validate_adapter(&altered(a, &[("function", Role::Callee, true)])).is_err());
        let p = path();
        let broken = if g == Grammar::Python {
            let empty = b"if ok():\n".as_slice();
            let pair = shared::map_batch(&[(g, &p, empty), (g, &p, b"next()")]);
            assert_eq!(pair[0], Err(UnknownCause::ParseError));
            assert_eq!(index(g, &p, empty), Err(UnknownCause::ParseError));
            assert!(pair[1].as_ref().unwrap().complete);
            "with ok():\n pass\n"
        } else {
            "if (ok())"
        };
        let files = [(g, &p, broken.as_bytes()), (g, &p, b"next()")];
        let pair = shared::map_batch(&files);
        let failed = pair[0].as_ref().unwrap();
        assert_eq!(failed.index, index(g, &p, broken.as_bytes()).unwrap());
        assert!(!failed.complete && !failed.unsupported.is_empty());
        assert!(pair[1].as_ref().unwrap().complete);
    }
}

#[test]
fn adapter_children_once() {
    for g in ACTIVE {
        let text = "obj.run(first(), nested(last()))";
        let m = map(g, &path(), text.as_bytes()).unwrap();
        assert!(m.complete);
        let mut seen = vec![false; m.operations.len()];
        let mut calls = Vec::new();
        for &id in &m.operand_order {
            assert!(!std::mem::replace(&mut seen[id], true));
            let op = &m.operations[id];
            if let Some(parent) = op.parent {
                assert!(!seen[parent]);
            }
            if op.kind == Kind::Call {
                calls.push(&text[op.span.clone()]);
            }
        }
        assert!(seen.iter().all(|s| *s));
        assert_eq!(calls, ["first()", "last()", "nested(last())", text]);
        assert_eq!(m.index.calls.len(), calls.len());
    }
    for g in [Grammar::Typescript, Grammar::Tsx] {
        let m = map(g, &path(), b"if (a) f(); else /* skip */ g();").unwrap();
        assert!(m.complete);
        assert_eq!(
            m.operations
                .iter()
                .filter(|op| op.role == Role::Body)
                .count(),
            1
        );
    }
}

#[test]
fn adapter_grammar_parity() {
    assert_eq!(REGISTRY.len(), 19);
    let p = path();
    for &g in REGISTRY {
        for bytes in [b"outer(inner())".as_slice(), b"broken("] {
            let unit = map(g, &p, bytes).unwrap();
            assert_eq!(unit.index, index(g, &p, bytes).unwrap());
            assert_eq!(unit.grammar_version, g.version());
            assert_eq!(unit.mapping_version, adapter(g).map(|a| a.version));
        }
    }
}

#[test]
fn swift_run_is_syntax_only() {
    use Kind::{Module, Trivia, Unsupported};
    let g = Grammar::Swift;
    let a = adapter(g).unwrap();
    assert_eq!(a.grammar, g);
    assert_eq!(a.version, shared::VERSION);
    let u = map(g, &path(), b"run()").unwrap();
    assert_eq!(u.mapping_version, Some(shared::VERSION));
    assert!(u.index.complete && !u.complete);
    assert_eq!(
        u.operations.iter().map(|o| o.kind).collect::<Vec<_>>(),
        [
            Module,
            Unsupported,
            Unsupported,
            Unsupported,
            Unsupported,
            Trivia,
            Trivia
        ]
    );
    let expected = [
        ("call_expression", 0..5),
        ("simple_identifier", 0..3),
        ("call_suffix", 3..5),
        ("value_arguments", 3..5),
    ];
    assert_eq!(u.unsupported.len(), expected.len());
    for (gap, (syntax, span)) in u.unsupported.iter().zip(expected) {
        assert_eq!(gap.cause, UnknownCause::UnsupportedConstruct);
        assert_eq!(gap.syntax, syntax);
        assert_eq!(gap.location.offset, span.start);
        assert_eq!(gap.span, span);
    }
}

#[test]
fn registered_adapters_and_mapping_limit() {
    let p = path();
    for &g in REGISTRY
        .iter()
        .filter(|g| !ACTIVE.contains(g) && !WAVE1_ACTIVE.contains(g))
    {
        if matches!(g, Grammar::Kotlin | Grammar::Scala | Grammar::Lua) {
            // Each is active with its legacy-admitted table; a foreign
            // table is still rejected for it below.
            assert_eq!(adapter(g).map(|a| a.grammar), Some(g));
            let unit = map(g, &p, b"run()").unwrap();
            assert_eq!(unit.mapping_version, Some(shared::VERSION));
            assert!(unit.complete && unit.unsupported.is_empty(), "{unit:?}");
            assert_eq!(unit.operations.len(), 6, "{unit:?}");
        } else if matches!(g, Grammar::Elixir | Grammar::Bash) {
            use UnknownCause::{ParseError as P, UnsupportedConstruct as U};
            assert_eq!(adapter(g).map(|a| a.grammar), Some(g));
            let u = map(g, &p, b"run()").unwrap();
            assert_eq!(u.mapping_version, Some(shared::VERSION));
            assert!(!u.complete);
            let (count, causes) = if g == Grammar::Bash {
                (7, &[P, U, U, U, P, P, P][..])
            } else {
                (6, &[U][..])
            };
            assert_eq!(u.index.complete, g == Grammar::Elixir);
            assert_eq!(u.operations.len(), count);
            assert_eq!(
                u.unsupported.iter().map(|x| x.cause).collect::<Vec<_>>(),
                causes
            );
        } else if matches!(g, Grammar::C | Grammar::Cpp | Grammar::Dart) {
            assert_eq!(adapter(g).map(|a| a.grammar), Some(g));
            let unit = map(g, &p, b"run()").unwrap();
            assert_eq!(unit.mapping_version, Some(shared::VERSION));
            assert!(!unit.complete && !unit.index.complete);
            assert_eq!(unit.operations.len(), 7);
            assert_eq!(unit.unsupported.len(), 7);
            assert!(
                unit.unsupported
                    .iter()
                    .all(|x| x.cause == UnknownCause::ParseError)
            );
        } else if g == Grammar::Rust {
            // Rust is active with its admitted table only; a top-level
            // `run()` is a parse error there, so the unit stays incomplete.
            assert_eq!(adapter(g).map(|a| a.grammar), Some(g));
            let unit = map(g, &p, b"run()").unwrap();
            assert_eq!(unit.mapping_version, Some(shared::VERSION));
            assert!(!unit.complete && !unit.index.complete, "{unit:?}");
            assert_eq!(unit.operations.len(), 7, "{unit:?}");
            assert_eq!(unit.unsupported.len(), 7, "{unit:?}");
            assert!(
                unit.unsupported
                    .iter()
                    .all(|d| d.cause == UnknownCause::ParseError)
            );
        } else {
            assert_eq!(g, Grammar::Swift);
            assert_eq!(adapter(g).map(|a| a.grammar), Some(g));
        }
        assert!(
            validate_adapter(&Adapter {
                grammar: g,
                ..*adapter(Grammar::Python).unwrap()
            })
            .is_err()
        );
    }
    let n = shared::MAX_MAPPING_NODES;
    for (suffix, complete) in [("#", true), ("x", false)] {
        let text = format!("{}{suffix}", "x\n".repeat(n / 2 - 1));
        let unit = map(Grammar::Python, &p, text.as_bytes()).unwrap();
        assert_eq!(unit.complete, complete);
        assert_eq!(
            unit.index,
            index(Grammar::Python, &p, text.as_bytes()).unwrap()
        );
        if complete {
            assert_eq!(unit.operations.len(), n);
        } else {
            assert_eq!(unit.unsupported[0].cause, UnknownCause::BudgetExceeded);
        }
    }
}

#[test]
fn branch_operands() {
    use Kind::*;
    for g in ACTIVE {
        let py = g == Grammar::Python;
        let input = if py { "a and b or c" } else { "a && b || c" };
        let m = map(g, &path(), input.as_bytes()).unwrap();
        assert!(m.complete, "{:?}", m.unsupported);
        let check = |m: &shared::MappedUnit, k, side, inner| {
            let (i, _) = m
                .operations
                .iter()
                .enumerate()
                .find(|(_, o)| o.kind == k)
                .unwrap();
            let children: Vec<_> = m
                .operations
                .iter()
                .filter(|o| o.parent == Some(i) && o.role != Role::Token)
                .collect();
            assert_eq!(
                children.iter().map(|o| o.role).collect::<Vec<_>>(),
                [Role::Left, Role::Right]
            );
            assert_eq!(children[side as usize].kind, inner);
        };
        check(&m, Or, 0, And);
        if !py {
            let m = map(g, &path(), b"a ?? (b || c)").unwrap();
            check(&m, Nullish, 1, Transparent);
            let nested = m.operations.iter().find(|o| o.kind == Or).unwrap();
            assert_eq!(
                m.operations[nested.parent.unwrap()].syntax,
                "parenthesized_expression"
            );
            for input in ["a /* && */ + b", "a == '||'", "a instanceof b", "a in b"] {
                let m = map(g, &path(), input.as_bytes()).unwrap();
                assert!(
                    m.operations
                        .iter()
                        .any(|o| o.syntax == "binary_expression" && o.kind == Unsupported)
                );
                assert!(
                    m.operations
                        .iter()
                        .all(|o| !matches!(o.kind, And | Or | Nullish))
                );
            }
        }
        let input = if py { "a if c else b" } else { "c ? a : b" };
        let m = map(g, &path(), input.as_bytes()).unwrap();
        assert!(m.complete, "{:?}", m.unsupported);
        for (r, s) in [(Role::Test, "c"), (Role::Then, "a"), (Role::Else, "b")] {
            let o = m.operations.iter().find(|o| o.role == r).unwrap();
            assert_eq!(&input[o.span.clone()], s);
        }
        let a = adapter(g).unwrap();
        for (node, fields) in [
            (
                "if_statement",
                &[("consequence", Role::Then, true)] as &'static [Field],
            ),
            (
                "if_statement",
                &[
                    ("condition", Role::Test, true),
                    ("consequence", Role::Then, true),
                    ("alternative", Role::Then, false),
                ],
            ),
            (
                if py {
                    "boolean_operator"
                } else {
                    "binary_expression"
                },
                &[("left", Role::Right, true), ("right", Role::Left, true)],
            ),
            (
                if py {
                    "boolean_operator"
                } else {
                    "binary_expression"
                },
                &[
                    ("left", Role::Left, true),
                    ("right", Role::Right, true),
                    ("unknown_operator", Role::Token, true),
                ],
            ),
        ] {
            let mut rules = a.rules.to_vec();
            rules.iter_mut().find(|r| r.node == node).unwrap().fields = fields;
            assert!(
                validate_adapter(&Adapter {
                    rules: rules.leak(),
                    ..*a
                })
                .is_err()
            );
        }
    }
}

#[test]
fn iteration_roles() {
    for g in ACTIVE {
        let a = adapter(g).unwrap();
        let src = if g == Grammar::Python {
            "while c:\n break\n continue\nelse: done()"
        } else {
            "while(c){break;continue;}"
        };
        let m = map(g, &path(), src.as_bytes()).unwrap();
        let ops = &m.operations;
        for (name, kind) in [
            ("break_statement", Kind::Break),
            ("continue_statement", Kind::Continue),
        ] {
            assert!(
                ops.iter()
                    .any(|o| o.syntax == name && o.kind == kind && o.role == Role::Statement)
            );
            let mut rules = a.rules.to_vec();
            rules.iter_mut().find(|r| r.node == name).unwrap().kind = Kind::Loop;
            assert!(
                validate_adapter(&Adapter {
                    rules: rules.leak(),
                    ..*a
                })
                .is_err()
            );
        }
        if g == Grammar::Python {
            assert!(
                ops.iter()
                    .any(|o| o.syntax == "else_clause" && o.role == Role::Else)
            );
        }
        let mut rules = a.rules.to_vec();
        rules
            .iter_mut()
            .find(|r| r.node == "while_statement")
            .unwrap()
            .fields = &[("condition", Role::Body, true), ("body", Role::Test, true)];
        assert!(
            validate_adapter(&Adapter {
                rules: rules.leak(),
                ..*a
            })
            .is_err()
        );
    }
}

#[test]
fn failure_operands() {
    for g in ACTIVE {
        let a = adapter(g).unwrap();
        let mut rules = a.rules.to_vec();
        let rule = rules.iter_mut().find(|r| r.kind == Kind::Try).unwrap();
        assert_eq!(rule.fields[0], ("body", Role::Body, true));
        rule.fields = &[("body", Role::Handler, true)];
        assert!(
            validate_adapter(&Adapter {
                rules: rules.leak(),
                ..*a
            })
            .is_err()
        );
        let s = if g == Grammar::Python {
            "try: raise x\nexcept T as e: raise e"
        } else {
            "try{throw x;}catch(e){throw e;}"
        };
        let u = map(g, &path(), s.as_bytes()).unwrap();
        assert!(u.complete, "{:?}", u.unsupported);
        for (kind, role) in [
            (Kind::Name, Role::Binding),
            (Kind::Handler, Role::Handler),
            (Kind::Throw, Role::Statement),
        ] {
            assert!(
                u.operations
                    .iter()
                    .any(|o| o.kind == kind && o.role == role)
            );
        }
    }
}
