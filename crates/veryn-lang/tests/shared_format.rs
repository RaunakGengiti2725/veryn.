use veryn_core::{evidence::UnknownCause, id::RepoPath};
use veryn_lang::{
    shared::{self, Adapter, Field, Kind, Order, Role, adapter, map, validate_adapter},
    universal::{Grammar, REGISTRY, index},
};

const ACTIVE: [Grammar; 3] = [Grammar::Typescript, Grammar::Tsx, Grammar::Python];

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
            "if ok():\n"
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
fn adapter_unavailable() {
    let p = path();
    for &g in REGISTRY.iter().filter(|g| !ACTIVE.contains(g)) {
        assert!(adapter(g).is_none());
        assert!(
            validate_adapter(&Adapter {
                grammar: g,
                ..*adapter(Grammar::Python).unwrap()
            })
            .is_err()
        );
        let unit = map(g, &p, b"run()").unwrap();
        assert!(!unit.complete && unit.operations.is_empty());
        assert_eq!(
            unit.unsupported[0].cause,
            UnknownCause::UnsupportedConstruct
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
