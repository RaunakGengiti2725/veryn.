use veryn_core::{evidence::UnknownCause, id::RepoPath};
use veryn_lang::{
    shared::{self, Kind, Role, adapter, map, map_batch},
    universal::{Grammar, MAX_BYTES, MAX_DEPTH, REGISTRY, index},
};
fn path() -> RepoPath {
    RepoPath::new("demo").unwrap()
}
fn mapped(g: Grammar, s: &str) -> shared::MappedUnit {
    map(g, &path(), s.as_bytes()).unwrap()
}
const SUPPORTED: [Grammar; 3] = [Grammar::Typescript, Grammar::Tsx, Grammar::Python];
/// The shared route activates exactly these wave-1 grammars.
const WAVE1_ACTIVE: [Grammar; 6] = [
    Grammar::Go,
    Grammar::Java,
    Grammar::Csharp,
    Grammar::Javascript,
    Grammar::Php,
    Grammar::Ruby,
];
#[test]
fn shared_dispatch() {
    for g in SUPPORTED {
        let unit = mapped(g, "go()");
        assert_eq!(unit.grammar_version, g.version());
        assert_eq!(unit.mapping_version, Some(shared::VERSION));
        assert!(unit.complete);
        assert_eq!(unit.index.grammar, g);
    }
    let s = "const x=<div>{go()}</div>";
    let jsx = mapped(Grammar::Tsx, s);
    assert!(jsx.index.complete && !jsx.complete);
    assert_eq!(jsx.index.calls.len(), 1);
    assert!(!mapped(Grammar::Typescript, s).index.complete);
}

fn observed(unit: &shared::MappedUnit) -> Vec<&str> {
    unit.operand_order
        .iter()
        .filter_map(|&i| {
            unit.operations[i]
                .call
                .map(|site| unit.index.calls[site].name.as_deref().unwrap_or("?"))
        })
        .collect()
}

#[test]
fn shared_equivalent_operations() {
    use Kind::*;
    let expected = [
        Module,
        Function,
        Name,
        Parameters,
        Name,
        Block,
        Assign,
        Name,
        Call,
        Member,
        Name,
        Name,
        Arguments,
        Name,
        Conditional,
        Name,
        Block,
        Return,
        Name,
        Block,
        Return,
        Literal,
        Loop,
        Name,
        Block,
        Call,
        Name,
        Arguments,
        Name,
    ];
    for g in SUPPORTED {
        let s = if g == Grammar::Python {
            "def f(x):\n x = obj.save(x)\n if x:\n  return x\n else:\n  return 0\n while x:\n  log(x)"
        } else {
            "function f(x){x=obj.save(x); if(x){return x;}else{return 0;} while(x){log(x);}}"
        };
        let u = mapped(g, s);
        assert!(u.complete, "{g:?} {:?}", u.unsupported);
        let kinds = u
            .operations
            .iter()
            .map(|op| op.kind)
            .filter(|k| !matches!(k, Trivia | Transparent))
            .collect::<Vec<_>>();
        assert_eq!(kinds, expected, "{g:?}");
        for (i, op) in u.operations.iter().enumerate() {
            let roles = u
                .operations
                .iter()
                .filter(|c| c.parent == Some(i) && c.role != Role::Token)
                .map(|c| c.role)
                .collect::<Vec<_>>();
            let expected: &[Role] = match op.kind {
                Function => &[Role::Name, Role::Parameters, Role::Body],
                Assign => &[Role::Target, Role::Value],
                Call => &[Role::Callee, Role::Arguments],
                Member => &[Role::Receiver, Role::Property],
                Arguments => &[Role::Argument],
                Parameters => &[Role::Parameter],
                Conditional => &[Role::Test, Role::Then, Role::Else],
                Return => &[Role::Value],
                Loop => &[Role::Test, Role::Body],
                _ => continue,
            };
            assert_eq!(roles, expected, "{g:?} {op:?}");
        }
    }
}
#[test]
fn shared_operand_order() {
    for g in SUPPORTED {
        let u = mapped(g, "factory().send(first(),second(inner()),first())");
        assert!(u.complete, "{g:?} {:?}", u.unsupported);
        assert_eq!(
            observed(&u),
            ["factory", "first", "inner", "second", "first", "send"]
        );
        assert_eq!(u.index.calls.last().unwrap().key.ordinal(), 1);
        let u = mapped(g, "object().x = create()");
        assert!(u.complete);
        if g == Grammar::Python {
            assert_eq!(observed(&u), ["create", "object"]);
        } else {
            assert_eq!(observed(&u), ["object", "create"]);
        }
        let u = mapped(g, "factory()()");
        assert_eq!(observed(&u), ["factory", "?"]);
    }
}
#[test]
fn shared_exact_accounting() {
    for g in SUPPORTED {
        let s = if g == Grammar::Python {
            "def f():\n def h():\n  go()\n go()\nf()"
        } else {
            "function f(){function h(){go()} go()} f()"
        };
        let u = mapped(g, s);
        assert!(u.complete, "{:?}", u.unsupported);
        let mut order = u.operand_order.clone();
        order.sort_unstable();
        assert_eq!(order, (0..u.operations.len()).collect::<Vec<_>>());
        let mut sites = vec![];
        for (i, o) in u.operations.iter().enumerate() {
            assert!(o.parent.map_or(i == 0, |p| p < i));
            if let Some(k) = o.call {
                let c = &u.index.calls[k];
                assert_eq!(o.kind, Kind::Call);
                assert_eq!(o.span, c.span);
                assert_eq!(
                    o.owner
                        .map_or(&u.index.module, |id| &u.index.definitions[id].key),
                    c.key.function()
                );
                sites.push((k, o.owner));
            }
        }
        assert_eq!(sites, [(0, Some(1)), (1, Some(0)), (2, None)]);
    }
}
#[test]
fn shared_invalid_mappings() {
    for g in SUPPORTED {
        let original = shared::rules(g).unwrap();
        shared::validate(g, original).unwrap();
        let mut table = original.to_vec();
        table.push(table[0]);
        assert!(shared::validate(g, &table).is_err());
        table.pop();
        let i = table.iter().position(|r| r.kind == Kind::Call).unwrap();
        for fields in [
            &[
                ("body", Role::Callee, true),
                ("arguments", Role::Arguments, true),
            ][..],
            &[
                ("absent", Role::Callee, true),
                ("arguments", Role::Arguments, true),
            ],
            &[
                ("function", Role::Test, true),
                ("arguments", Role::Arguments, true),
            ],
            &[
                ("function", Role::Callee, true),
                ("function", Role::Arguments, true),
            ],
            &[("function", Role::Callee, true)],
            &[
                ("function", Role::Callee, true),
                ("arguments", Role::Arguments, false),
            ],
        ] {
            table[i].fields = fields;
            assert!(shared::validate(g, &table).is_err(), "{fields:?}");
        }
        table[i] = original[i];
        table[i].kind = Kind::Member;
        assert!(shared::validate(g, &table).is_err());
        table[i] = original[i];
        table[i].node = "not_a_kind";
        assert!(shared::validate(g, &table).is_err());
    }
}
#[test]
fn shared_unmapped_child() {
    for (g, s, expected) in [
        (
            Grammar::Python,
            "@decorate()\ndef f(x=default()):\n return f\"{fmt()}\"",
            vec!["decorate", "default", "fmt"],
        ),
        (
            Grammar::Typescript,
            "const f=(x=init())=>`${render()}`;",
            vec!["init", "render"],
        ),
        (
            Grammar::Tsx,
            "const x=<div attr={a()}>{b()}</div>",
            vec!["a", "b"],
        ),
        (
            Grammar::Typescript,
            "class C{[key()](){ work() }}",
            vec!["key", "work"],
        ),
        (Grammar::Python, "a,b = pair()", vec!["pair"]),
        (
            Grammar::Typescript,
            "const {a=init()}=load()",
            vec!["init", "load"],
        ),
        (Grammar::Python, "table[k](arg())", vec!["arg", "?"]),
    ] {
        let u = mapped(g, s);
        assert!(u.index.complete && !u.complete, "{g:?} {s}");
        assert_eq!(observed(&u), expected, "{g:?} {s}");
        assert!(
            u.unsupported
                .iter()
                .any(|d| d.cause == UnknownCause::UnsupportedConstruct
                    && d.location.offset < s.len())
        );
    }
}

#[test]
fn shared_recovery() {
    for (g, s) in [
        (Grammar::Typescript, "function f(){good(); broken( ; }"),
        (Grammar::Tsx, "good(); bad("),
        (Grammar::Python, "good()\nbad("),
    ] {
        let u = mapped(g, s);
        assert!(!u.index.complete && !u.complete);
        assert_eq!(observed(&u), ["good"]);
        assert!(
            u.unsupported
                .iter()
                .any(|e| e.cause == UnknownCause::ParseError)
        );
        for d in &u.index.diagnostics {
            assert!(
                u.unsupported
                    .iter()
                    .any(|e| e.location == d.location && e.cause == d.cause)
            );
        }
    }
    let unit = mapped(Grammar::Typescript, "let x;");
    assert!(unit.index.complete && unit.complete);
    let (id, decl) = unit
        .operations
        .iter()
        .enumerate()
        .find(|(_, o)| o.syntax == "variable_declarator")
        .unwrap();
    assert_eq!((decl.kind, decl.location.offset), (Kind::Assign, 4));
    assert_eq!(
        unit.operations
            .iter()
            .filter(|o| o.parent == Some(id))
            .map(|o| (o.syntax.as_str(), o.role))
            .collect::<Vec<_>>(),
        [("identifier", Role::Target)]
    );
    let unit = mapped(Grammar::Typescript, "let [a] = o;");
    assert!(unit.index.complete && !unit.complete);
    assert!(
        unit.unsupported
            .iter()
            .any(|e| e.syntax == "variable_declarator" && e.location.offset == 4)
    );
}
#[test]
fn shared_budget_isolation() {
    let p = path();
    let g = Grammar::Python;
    let exact = format!("{}# end", "x\n".repeat(shared::MAX_MAPPING_NODES / 2 - 1));
    let above = "x\n".repeat(shared::MAX_MAPPING_NODES / 2);
    let input = [
        (g, &p, exact.as_bytes()),
        (g, &p, above.as_bytes()),
        (g, &p, b"ok()"),
    ];
    let result = map_batch(&input);
    let a = result[0].as_ref().unwrap();
    assert_eq!(a.operations.len(), shared::MAX_MAPPING_NODES);
    assert!(a.complete);
    let b = result[1].as_ref().unwrap();
    assert_eq!(b.index, index(g, &p, above.as_bytes()).unwrap());
    assert!(b.index.complete && !b.complete && b.operations.is_empty());
    assert_eq!(b.unsupported[0].cause, UnknownCause::BudgetExceeded);
    assert_eq!(observed(result[2].as_ref().unwrap()), ["ok"]);
    for (bytes, cause) in [
        (vec![b' '; MAX_BYTES + 1], UnknownCause::SkippedFile),
        (vec![b'('; MAX_DEPTH + 1], UnknownCause::DepthCap),
        (vec![0xff], UnknownCause::SkippedFile),
    ] {
        assert_eq!(map(g, &p, &bytes), Err(cause));
    }
    assert!(map(g, &p, &vec![b' '; MAX_BYTES]).unwrap().complete);
    assert!(mapped(g, &format!("#{}", "(".repeat(MAX_DEPTH))).complete);
}
#[test]
fn shared_index_parity() {
    let p = path();
    for &g in REGISTRY {
        let s = if g == Grammar::Php {
            "<?php run();"
        } else {
            "run()"
        };
        let u = mapped(g, s);
        assert_eq!(u.index, index(g, &p, s.as_bytes()).unwrap());
        if g == Grammar::Rust {
            // Rust is active with its admitted table only. A top-level `run()`
            // parses as an expression statement that the table leaves unmapped.
            assert_eq!(u.mapping_version, Some(shared::VERSION));
            assert!(!u.complete && !u.index.complete);
            assert_eq!(u.operations.len(), 7);
            assert_eq!(u.unsupported.len(), 7);
            assert!(
                u.unsupported
                    .iter()
                    .all(|d| d.cause == UnknownCause::ParseError)
            );
        } else if matches!(g, Grammar::Kotlin | Grammar::Scala | Grammar::Lua) {
            // Each is active with its legacy-admitted table (module, call,
            // arguments, name, member), which maps a bare call completely.
            assert_eq!(u.mapping_version, Some(shared::VERSION));
            assert_eq!(u.mapping_version, adapter(g).map(|a| a.version));
            assert!(u.complete && u.unsupported.is_empty(), "{u:?}");
            assert_eq!(u.operations.len(), 6, "{u:?}");
        } else if matches!(g, Grammar::Elixir | Grammar::Bash) {
            use UnknownCause::{ParseError as P, UnsupportedConstruct as U};
            assert_eq!(adapter(g).map(|a| a.grammar), Some(g));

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

            assert_eq!(u.mapping_version, Some(shared::VERSION));
            assert!(!u.complete && !u.index.complete);
            assert_eq!(u.operations.len(), 7);
            assert_eq!(u.unsupported.len(), 7);
            assert!(
                u.unsupported
                    .iter()
                    .all(|x| x.cause == UnknownCause::ParseError)
            );
        } else if g == Grammar::Swift {
            assert_eq!(adapter(g).map(|a| a.grammar), Some(g));
            assert_eq!(u.mapping_version, Some(shared::VERSION));
            assert!(u.index.complete && !u.complete);
            assert_eq!(u.operations.len(), 7);
            assert_eq!(u.unsupported.len(), 4);
            assert!(
                u.unsupported
                    .iter()
                    .all(|x| x.cause == UnknownCause::UnsupportedConstruct)
            );
        } else if WAVE1_ACTIVE.contains(&g) {
            assert!(u.mapping_version.is_some(), "{g:?}");
            assert_eq!(u.mapping_version, adapter(g).map(|a| a.version), "{g:?}");
            if matches!(g, Grammar::Go | Grammar::Java | Grammar::Csharp) {
                // Measured: a bare top-level call does not parse in these grammars.
                assert!(!u.complete && !u.index.complete, "{g:?}");
                assert_eq!(u.operations.len(), 7, "{g:?}");
                assert_eq!(u.unsupported.len(), 7, "{g:?}");
                assert!(
                    u.unsupported
                        .iter()
                        .all(|x| x.cause == UnknownCause::ParseError),
                    "{g:?}"
                );
            }
        }
    }
    for (g, s) in [
        (
            Grammar::Csharp,
            include_bytes!("../../../fixtures/conformance/csharp/cases.cs").as_slice(),
        ),
        (
            Grammar::Go,
            include_bytes!("../../../fixtures/conformance/go/cases.go"),
        ),
        (
            Grammar::Java,
            include_bytes!("../../../fixtures/conformance/java/cases.java"),
        ),
        (
            Grammar::Javascript,
            include_bytes!("../../../fixtures/conformance/javascript/cases.js"),
        ),
        (
            Grammar::Php,
            include_bytes!("../../../fixtures/conformance/php/cases.php"),
        ),
        (
            Grammar::Python,
            include_bytes!("../../../fixtures/conformance/python/cases.py"),
        ),
        (
            Grammar::Ruby,
            include_bytes!("../../../fixtures/conformance/ruby/cases.rb"),
        ),
    ] {
        let u = map(g, &p, s).unwrap();
        assert_eq!(u.index, index(g, &p, s).unwrap());
        assert!(!u.index.calls.is_empty());
        if g == Grammar::Python {
            assert_eq!(observed(&u).len(), u.index.calls.len());
        }
    }
}
#[test]
fn shared_batch_order() {
    let p = path();
    let mut inputs = [
        (Grammar::Python, &p, b"bad(".as_slice()),
        (Grammar::Tsx, &p, b"ok()"),
        (Grammar::Rust, &p, b"fn f(){}"),
        (
            Grammar::Typescript,
            &p,
            "\u{feff}// ok\r\né.save()".as_bytes(),
        ),
        (Grammar::Python, &p, &[255]),
    ];
    let a = map_batch(&inputs);
    let u = a[3].as_ref().unwrap();
    assert!(u.complete);
    assert_eq!(u.index.calls[0].location.line, 2);
    assert_eq!(u.index.calls[0].location.column, 4);
    let name = u
        .operations
        .iter()
        .find(|o| o.location.offset == u.index.calls[0].location.offset)
        .unwrap();
    assert_eq!(name.location, u.index.calls[0].location);
    for (i, &(g, path, bytes)) in inputs.iter().enumerate() {
        assert_eq!(a[i], map(g, path, bytes));
    }
    inputs.reverse();
    assert!(a.iter().eq(map_batch(&inputs).iter().rev()));
}

#[test]
fn shared_loop_and_branch_fields() {
    for g in SUPPORTED {
        let s = if g == Grammar::Python {
            "for x in items():\n if test(x):\n  send(x)"
        } else {
            "for(const x of items()){if(test(x)){send(x);}}"
        };
        let unit = mapped(g, s);
        assert!(unit.complete, "{g:?} {:?}", unit.unsupported);
        assert_eq!(observed(&unit), ["items", "test", "send"]);
        let (id, _) = unit
            .operations
            .iter()
            .enumerate()
            .find(|(_, op)| op.kind == Kind::Loop)
            .unwrap();
        assert_eq!(
            unit.operations
                .iter()
                .filter(|o| o.parent == Some(id) && o.role != Role::Token)
                .map(|o| o.role)
                .collect::<Vec<_>>(),
            [Role::Target, Role::Iterable, Role::Body]
        );
    }
    let unit = mapped(
        Grammar::Typescript,
        "for(let x=start();test(x);x=step(x)){send(x);}",
    );
    assert!(unit.complete, "{:?}", unit.unsupported);
    assert_eq!(observed(&unit), ["start", "test", "step", "send"]);
}
#[test]
fn shared_optional_and_delayed_forms_are_incomplete() {
    for (g, s) in [
        (Grammar::Tsx, "a?.save(go())"),
        (Grammar::Typescript, "a.save?.(go())"),
        (Grammar::Python, "async def f():\n await go()"),
        (Grammar::Typescript, "function* f(){yield go()}"),
        (Grammar::Python, "def f(x=go()):\n return x"),
    ] {
        let u = mapped(g, s);
        assert!(u.index.complete, "{s}");
        assert_eq!(
            u.complete,
            s.contains("?.") || s.starts_with("async def"),
            "{s}"
        );
        assert_eq!(observed(&u).iter().filter(|&&n| n == "go").count(), 1);
    }
}

fn checked_mapping(g: Grammar, s: &str) -> shared::MappedUnit {
    let u = mapped(g, s);
    assert_eq!(u.index, index(g, &path(), s.as_bytes()).unwrap());
    let mut ids = u.operand_order.clone();
    ids.sort_unstable();
    assert_eq!(ids, (0..u.operations.len()).collect::<Vec<_>>());
    let sites: Vec<_> = u.operations.iter().filter_map(|op| op.call).collect();
    assert_eq!(sites, (0..u.index.calls.len()).collect::<Vec<_>>());
    u
}

#[test]
fn shared_python_empty_suites() {
    for s in [
        "def empty():",
        "def empty():\n   \n  # comment\n",
        "if name:\n# comment\nnext()",
        "if a:\n b()\nelse:",
        "while test():\n  # comment\nnext()",
        "for x in items():\n\n",
    ] {
        assert_eq!(
            index(Grammar::Python, &path(), s.as_bytes()),
            Err(UnknownCause::ParseError),
            "{s:?}"
        );
        assert_eq!(
            map(Grammar::Python, &path(), s.as_bytes()),
            Err(UnknownCause::ParseError),
            "{s:?}"
        );
    }
    for s in [
        "",
        "# comment",
        "def f(): go()",
        "if a:\n # comment\n b()\nelse: c()",
        "while test(): go()",
    ] {
        assert!(checked_mapping(Grammar::Python, s).complete, "{s:?}");
    }
    for g in [Grammar::Typescript, Grammar::Tsx] {
        assert!(checked_mapping(g, "function empty(){} if(a){}else{}").complete);
    }
}

#[test]
fn shared_chained_targets() {
    for g in SUPPORTED {
        for (s, py, js) in [
            (
                "one().x = two().y = rhs()",
                &["rhs", "one", "two"][..],
                &["one", "two", "rhs"][..],
            ),
            (
                "one(a()).x = two().y = three().z = rhs(b())",
                &["b", "rhs", "a", "one", "two", "three"],
                &["a", "one", "two", "three", "b", "rhs"],
            ),
            ("one().x = rhs()", &["rhs", "one"], &["one", "rhs"]),
        ] {
            let u = checked_mapping(g, s);
            assert!(u.complete, "{g:?} {s}");
            assert_eq!(observed(&u), if g == Grammar::Python { py } else { js });
        }
    }
}

#[test]
fn shared_iteration_targets() {
    for g in SUPPORTED {
        let ops: &[&str] = if g == Grammar::Python {
            &["in"]
        } else {
            &["of", "in"]
        };
        for op in ops {
            for target in ["slot().x", "x"] {
                let s = if g == Grammar::Python {
                    format!("for {target} in source():\n write()")
                } else {
                    format!("for ({target} {op} source()) write()")
                };
                let u = checked_mapping(g, &s);
                assert!(u.complete, "{s}");
                if target == "x" {
                    assert_eq!(observed(&u), ["source", "write"]);
                } else {
                    assert_eq!(observed(&u), ["source", "slot", "write"]);
                }
                let roles: Vec<_> = u
                    .operand_order
                    .iter()
                    .map(|&i| &u.operations[i])
                    .filter(|o| {
                        o.parent.is_some_and(|p| u.operations[p].kind == Kind::Loop)
                            && o.role != Role::Token
                    })
                    .map(|o| o.role)
                    .collect();
                assert_eq!(roles, [Role::Iterable, Role::Target, Role::Body]);
            }
        }
        if g != Grammar::Python {
            let u = checked_mapping(g, "for(let x=start();test(x);x=step(x)) write()");
            assert!(u.complete);
            assert_eq!(observed(&u), ["start", "test", "step", "write"]);
        }
    }
}
