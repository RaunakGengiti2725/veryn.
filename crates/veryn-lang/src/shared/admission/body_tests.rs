//! Function bodies for the Go, Ruby and C# wave 1 tables. Every pin is the
//! measured outcome: a committed body, or an owner gap at an exact node.
use super::super::*;
use super::tests::{assert_branch, gap_pins, guards, lowered, mapped};
use Grammar::*;
use veryn_core::ir::{Instr, Operand, Terminator, UnsupportedReason};

/// A gap as (owner, operation, syntax, offset).
type Pin<'a> = (Option<usize>, Option<usize>, Option<&'a str>, usize);
/// A test 9 or test 11 row: the committed owners and the exact gaps.
type Gap = Pin<'static>;
type Owners = Vec<Option<usize>>;

/// Every gap as (owner, operation, syntax, offset); whole-unit gaps have no operation.
fn pins(l: &lower::Lowered) -> Vec<Pin<'_>> {
    l.gaps
        .iter()
        .map(|g| {
            assert_eq!(g.cause, UnknownCause::UnsupportedConstruct);
            (
                g.owner,
                g.operation,
                g.operation
                    .map(|i| l.inventory.mapped.operations[i].syntax.as_str()),
                g.location.offset,
            )
        })
        .collect()
}

/// The frontend diagnostics as (cause, syntax, offset).
fn diagnostics(l: &lower::Lowered) -> Vec<(UnknownCause, &str, usize)> {
    l.inventory
        .mapped
        .unsupported
        .iter()
        .map(|u| (u.cause, u.syntax.as_str(), u.location.offset))
        .collect()
}

fn owners(l: &lower::Lowered) -> Vec<Option<usize>> {
    l.bodies.iter().map(|b| b.owner).collect()
}

fn body(l: &lower::Lowered, owner: usize) -> &veryn_core::ir::FunctionIr {
    &l.bodies
        .iter()
        .find(|b| b.owner == Some(owner))
        .unwrap_or_else(|| panic!("no body for owner {owner}: {:?}", owners(l)))
        .ir
}

/// The sink argument is read from parameter `param` of a one-call body.
fn assert_param_read(l: &lower::Lowered, params: usize, param: usize) {
    assert!(l.gaps.is_empty(), "{:?}", pins(l));
    let ir = body(l, 0);
    assert_eq!(ir.params().len(), params);
    let entry = ir.blocks()[0].instrs();
    let Instr::Assign { src, .. } = &entry[0] else {
        panic!("{ir:?}")
    };
    assert_eq!(src.clone(), Operand::Local(ir.params()[param]));
    assert!(matches!(entry[1], Instr::Call { .. }), "{ir:?}");
    assert!(matches!(
        ir.blocks()[0].terminator(),
        Terminator::Return(None)
    ));
    assert_eq!(l.sites.len(), 1);
    assert_eq!(l.sites[0].map(|(b, s)| (b, s.index)), Some((1, 1)));
}

/// A Ruby method's live end returns a fresh unknown value, never nil.
fn assert_unknown_return(ir: &veryn_core::ir::FunctionIr, block: usize) {
    let b = &ir.blocks()[block];
    let Terminator::Return(Some(Operand::Local(v))) = b.terminator() else {
        panic!("{ir:?}")
    };
    let Some(Instr::Unsupported {
        dst: Some(dst),
        reason: UnsupportedReason::Expression,
        operands,
    }) = b.instrs().last()
    else {
        panic!("{ir:?}")
    };
    assert_eq!(dst, v);
    assert!(operands.is_empty());
}

#[test]
fn e1c_go_bodies_commit() {
    // D486 test 11 forms (i), (ii) and (iii) with bound parameters.
    for (form, src) in guards(Go, false).iter().enumerate() {
        let l = lowered(Go, src);
        assert_branch(&l, form);
        assert_eq!(owners(&l), [None, Some(0)], "{src}");
    }
    assert_param_read(&lowered(Go, "package p\nfunc f(a, b T) { sink(b) }"), 2, 1);
}

#[test]
fn e1c_go_multi_name_params_in_order() {
    let l = lowered(Go, "package p\nfunc f(a, b T) { sink(b) }");
    let ops = &l.inventory.mapped.operations;
    let names: Vec<_> = ops
        .iter()
        .filter(|o| o.role == Role::Parameter && o.kind == Kind::Name)
        .map(|o| o.span.start)
        .collect();
    assert_eq!(names, [17, 20]);
    assert_param_read(&l, 2, 1);
    assert_param_read(
        &lowered(Go, "package p\nfunc f(a, b T, c U) { sink(c) }"),
        3,
        2,
    );
    assert_param_read(
        &lowered(Go, "package p\nfunc f(a, b T, c U) { sink(a) }"),
        3,
        0,
    );
}

#[test]
fn e1c_go_double_field_outside_parameter_declaration_rejects() {
    let src = "package p\nvar a, b T\n";
    let m = mapped(Go, src);
    let var_spec = &m.operations[6];
    assert_eq!(
        (var_spec.syntax.as_str(), var_spec.kind),
        ("var_spec", Kind::Unsupported)
    );
    let l = lowered(Go, src);
    assert_eq!(
        diagnostics(&l),
        [
            (UnknownCause::UnsupportedConstruct, "var_declaration", 10),
            (UnknownCause::UnsupportedConstruct, "var_spec", 14),
        ]
    );
    assert_eq!(pins(&l), [(None, Some(6), Some("var_spec"), 14)]);
    // The production table has no var_spec rule, so the lines above hold
    // even without the duplicate-field check. A test candidate that lists
    // var_spec's `name` field isolates that check (check() refuses the rule;
    // the walk is exercised directly): two names reject at the node, one
    // name walks.
    let a = super::tests::candidate(Go);
    let mut rules = a.rules.to_vec();
    rules.push(Rule {
        node: "var_declaration",
        kind: Kind::Transparent,
        fields: &[],
    });
    rules.push(Rule {
        node: "var_spec",
        kind: Kind::Transparent,
        fields: &[("name", Role::Target, true), ("type", Role::Other, true)],
    });
    let a: &'static Adapter = Box::leak(Box::new(Adapter {
        rules: rules.leak(),
        ..*a
    }));
    assert_eq!(adapters::check(a), Err("invalid operation for production"));
    let l = walked(a, src);
    assert_eq!(op(&l, 6), (Kind::Unsupported, "var_spec", Role::Value, 14));
    assert_eq!(
        diagnostics(&l),
        [(UnknownCause::UnsupportedConstruct, "var_spec", 14)]
    );
    assert_eq!(pins(&l), [(None, Some(6), Some("var_spec"), 14)]);
    let l = walked(a, "package p\nvar a T\n");
    assert_eq!(op(&l, 6), (Kind::Transparent, "var_spec", Role::Value, 14));
    assert!(diagnostics(&l).is_empty());
}

#[test]
fn e1c_ruby_bodies_commit() {
    // A receiverless Ruby call is scope Dynamic, so every guarded form gaps
    // at the guard call (D552 Q7). The call-free forms below commit.
    for src in guards(Ruby, false) {
        assert_eq!(
            gap_pins(&lowered(Ruby, &src)),
            [(Some(0), 13, "call")],
            "{src}"
        );
    }
    let then_else = "def f(user, ws)\nif check(user, ws) then\nsink(ws)\nelse\nreturn\nend\nend";
    assert_eq!(gap_pins(&lowered(Ruby, then_else)), [(Some(0), 13, "call")]);

    // if/then/else: the then arm falls through to the join, else returns.
    let l = lowered(Ruby, "def f(u)\nif u then\nu\nelse\nreturn\nend\nend");
    assert!(l.gaps.is_empty(), "{:?}", pins(&l));
    let ir = body(&l, 0);
    assert_eq!(ir.blocks().len(), 4);
    let Terminator::Branch { cond, then_, else_ } = ir.blocks()[0].terminator() else {
        panic!("{ir:?}")
    };
    let Instr::Assign { dst, src } = &ir.blocks()[0].instrs()[0] else {
        panic!("{ir:?}")
    };
    assert_eq!(src.clone(), Operand::Local(ir.params()[0]));
    assert_eq!(cond.clone(), Operand::Local(*dst));
    assert_eq!((then_.index(), else_.index()), (1, 2));
    assert!(matches!(ir.blocks()[1].terminator(), Terminator::Goto(b) if b.index() == 3));
    assert!(matches!(
        ir.blocks()[2].terminator(),
        Terminator::Return(None)
    ));
    assert_unknown_return(ir, 3);

    // Form (ii) without calls: the then arm returns, the rest runs on else.
    let l = lowered(Ruby, "def f(u)\nif u then\nreturn\nend\nu\nend");
    assert!(l.gaps.is_empty(), "{:?}", pins(&l));
    let ir = body(&l, 0);
    assert_eq!(ir.blocks().len(), 4);
    let Terminator::Branch { then_, else_, .. } = ir.blocks()[0].terminator() else {
        panic!("{ir:?}")
    };
    assert_eq!((then_.index(), else_.index()), (1, 2));
    assert!(matches!(
        ir.blocks()[1].terminator(),
        Terminator::Return(None)
    ));
    assert!(matches!(ir.blocks()[2].terminator(), Terminator::Goto(b) if b.index() == 3));
    assert_eq!(ir.blocks()[3].instrs().len(), 2);
    assert_unknown_return(ir, 3);
}

#[test]
fn e1c_csharp_top_level_commits() {
    // global_statement is transparent, but C# free callees are scope
    // Dynamic and `var` is unsupported, so both snippets gap (D552 Q7).
    let m = mapped(Csharp, "if (check()) { sink(); }");
    assert_eq!(
        (m.operations[1].syntax.as_str(), m.operations[1].kind),
        ("global_statement", Kind::Transparent)
    );
    for (src, expected) in [
        (
            "if (check()) { sink(); }",
            [(None, Some(5), Some("invocation_expression"), 4)],
        ),
        (
            "var ws = load(); if (check(ws)) { sink(ws); } else { return; }",
            [(None, Some(4), Some("implicit_type"), 0)],
        ),
    ] {
        let l = lowered(Csharp, src);
        assert_eq!(pins(&l), expected, "{src}");
        assert!(l.sites.iter().all(Option::is_none), "{src}");
        assert!(l.bodies.is_empty(), "{src}");
    }
}

#[test]
fn e1c_csharp_plain_argument_only() {
    // The plain-argument gate (exactly one child) is checked in the
    // validation pass, before the unbound value, so `in` and a name_colon
    // gap at the argument. ref and out are already Unsupported tokens.
    for (src, expected) in [
        ("f(x);", (8, "identifier")),
        ("f(ref x);", (8, "ref")),
        ("f(out x);", (8, "out")),
        ("f(out var y);", (8, "out")),
        ("f(in x);", (7, "argument")),
        ("f(name: x);", (7, "argument")),
    ] {
        let l = lowered(Csharp, src);
        assert_eq!(gap_pins(&l), [(None, expected.0, expected.1)], "{src}");
        assert_eq!(l.sites, [None], "{src}");
        assert!(l.bodies.is_empty(), "{src}");
    }
}

#[test]
fn e1c_ruby_fallthrough_returns_unknown() {
    let l = lowered(Ruby, "def w(u)\nu\nend");
    assert!(l.gaps.is_empty(), "{:?}", pins(&l));
    let ir = body(&l, 0);
    assert_eq!(ir.blocks().len(), 1);
    assert_eq!(ir.blocks()[0].instrs().len(), 2);
    assert_unknown_return(ir, 0);
    // A call-bearing body gaps at the Dynamic call before any return.
    assert_eq!(
        gap_pins(&lowered(Ruby, "def w(u) authorized(u) end")),
        [(Some(0), 9, "call")]
    );
    assert_eq!(
        gap_pins(&lowered(Ruby, "def w(u) return authorized(u) end")),
        [(Some(0), 12, "call")]
    );
    // A Ruby return value is an argument list, which lowering rejects.
    assert_eq!(
        gap_pins(&lowered(Ruby, "def w(u)\nreturn u\nend")),
        [(Some(0), 9, "return")]
    );
    // Form (ii): the live end after the return also returns the unknown value.
    let l = lowered(Ruby, "def f(u)\nif u then\nreturn\nend\nu\nend");
    assert_unknown_return(body(&l, 0), 3);
}

#[test]
fn e1c_go_rejected_forms() {
    // A call-free sibling commits; a call-bearing sibling gaps because an
    // unsupported top-level declaration may declare any free name.
    const OK: &str = "package p\nfunc g(u T) { if u { return } }\n";
    const CALLS: &str = "package p\nfunc g(u T) { sink(u) }\n";
    type Pin = (Option<usize>, Option<usize>, Option<&'static str>, usize);
    let cases: [(&str, &str, &[Pin], &[Pin]); 4] = [
        (
            "func f(u U) (err error) { if u { return } }",
            "func f(u U) (err error) { sink(u) }",
            &[
                (None, Some(26), Some("function_declaration"), 42),
                (Some(1), Some(26), Some("function_declaration"), 42),
            ],
            &[
                (None, Some(24), Some("function_declaration"), 34),
                (Some(0), Some(17), Some("call_expression"), 24),
                (Some(1), Some(24), Some("function_declaration"), 34),
            ],
        ),
        (
            "func f(u ...T) { if u { return } }",
            "func f(u ...T) { sink(u) }",
            &[(Some(1), Some(33), Some("..."), 51)],
            &[
                (Some(0), Some(17), Some("call_expression"), 24),
                (Some(1), Some(31), Some("..."), 43),
            ],
        ),
        (
            "func f[V any](u V) { if u { return } }",
            "func f[V any](u V) { sink(u) }",
            &[
                (None, Some(26), Some("function_declaration"), 42),
                (Some(1), Some(30), Some("["), 48),
            ],
            &[
                (None, Some(24), Some("function_declaration"), 34),
                (Some(0), Some(17), Some("call_expression"), 24),
                (Some(1), Some(28), Some("["), 40),
            ],
        ),
        (
            "func f(u T) { return u, u }",
            "func f(u T) { return u, u }",
            &[(Some(1), Some(40), Some("expression_list"), 63)],
            &[
                (Some(0), Some(17), Some("call_expression"), 24),
                (Some(1), Some(38), Some("expression_list"), 55),
            ],
        ),
    ];
    for (free, bearing, ok, calls) in cases {
        let l = lowered(Go, &format!("{OK}{free}"));
        assert_eq!(pins(&l), ok, "{free}");
        assert!(owners(&l).contains(&Some(0)), "{free}");
        assert!(!owners(&l).contains(&Some(1)), "{free}");
        let l = lowered(Go, &format!("{CALLS}{bearing}"));
        assert_eq!(pins(&l), calls, "{bearing}");
        assert!(l.sites.iter().all(Option::is_none), "{bearing}");
    }
    // The diagnostic names the rejected declaration even where the gap is
    // at its first unsupported token.
    let l = lowered(Go, &format!("{OK}func f(u ...T) {{ if u {{ return }} }}"));
    assert_eq!(
        diagnostics(&l),
        [
            (
                UnknownCause::UnsupportedConstruct,
                "variadic_parameter_declaration",
                49
            ),
            (UnknownCause::UnsupportedConstruct, "...", 51),
        ]
    );
    let l = lowered(
        Go,
        &format!("{OK}func f[V any](u V) {{ if u {{ return }} }}"),
    );
    assert_eq!(
        diagnostics(&l)[1],
        (
            UnknownCause::UnsupportedConstruct,
            "type_parameter_list",
            48
        )
    );
    // D560(b): a named result list is not a parameter list.
    let l = lowered(Go, "package p\nfunc f(u U) (err error){u}");
    assert_eq!(
        pins(&l),
        [
            (None, Some(4), Some("function_declaration"), 10),
            (Some(0), Some(4), Some("function_declaration"), 10),
        ]
    );
    assert!(l.bodies.is_empty());
    let result = &l.inventory.mapped.operations[13];
    assert_eq!(
        (result.syntax.as_str(), result.role),
        ("parameter_list", Role::Other)
    );
    // Measured: the result name still declares as a parameter in the
    // function scope. The owner is gapped, so no body ever reads it.
    let src = "package p\nfunc f(u U) (err error){u}";
    let v = scope::resolve_mapped(mapped(Go, src), src.as_bytes()).unwrap();
    let names: Vec<_> = v
        .lexical
        .declarations
        .iter()
        .map(|d| (&*d.key.name, d.origin.clone()))
        .collect();
    assert_eq!(
        names,
        [
            ("u", scope::Origin::Parameter),
            ("err", scope::Origin::Parameter),
        ]
    );
    // A method with a receiver and a function literal reject the whole unit.
    for src in [
        "func (r R) f(u T) { sink(u) }",
        "func f(u T) { sink(func() {}) }",
    ] {
        let l = lowered(Go, &format!("{CALLS}{src}"));
        assert_eq!(
            diagnostics(&l),
            [(UnknownCause::UnsupportedConstruct, "source_file", 0)],
            "{src}"
        );
        assert!(l.gaps.iter().all(|g| g.operation.is_none()), "{src}");
        assert!(l.bodies.is_empty(), "{src}");
    }
}

#[test]
fn e1c_go_package_name_never_binds() {
    // D560(a): the package clause declares nothing. A free name spelled
    // like the package stays an unbound global and never reads the clause.
    for src in [
        "package auth\nfunc f(u T) { auth(u) }",
        "package auth\nfunc f(u T) { if auth(u) { sink(u) } }",
    ] {
        let v = scope::resolve_mapped(mapped(Go, src), src.as_bytes()).unwrap();
        assert!(
            v.lexical
                .declarations
                .iter()
                .all(|d| &*d.key.name != "auth"),
            "{src}"
        );
        assert_eq!(
            v.lexical.calls[0].target,
            Err(scope::Reason::Unbound),
            "{src}"
        );
        let l = lowered(Go, src);
        assert!(l.gaps.is_empty(), "{src}");
        let ir = body(&l, 0);
        let (b, site) = l.sites[0].unwrap();
        assert_eq!(b, 1);
        let Instr::Call { callee, .. } = &ir.blocks()[0].instrs()[site.index as usize] else {
            panic!("{ir:?}")
        };
        assert!(
            matches!(
                callee,
                veryn_core::ir::Callee::Opaque { receiver: None, .. }
            ),
            "{callee:?}"
        );
    }
    // A bare read of the package name is an unbound value: an owner gap.
    let l = lowered(Go, "package auth\nfunc f(u T) { sink(auth) }");
    assert_eq!(gap_pins(&l), [(Some(0), 21, "identifier")]);
    assert_eq!(l.sites, [None]);
}

#[test]
fn e1c_ruby_rejected_forms() {
    const OK: &str = "def g(u)\nu\nend\n";
    type Row<'a> = (&'a str, usize, &'a str, usize, &'a [(&'a str, usize)]);
    let cases: [Row; 11] = [
        (
            "def f(x = 1)\nx\nend",
            16,
            "optional_parameter",
            21,
            &[("optional_parameter", 21)],
        ),
        (
            "def f(x:)\nx\nend",
            16,
            "keyword_parameter",
            21,
            &[("keyword_parameter", 21)],
        ),
        (
            "def f(*x)\nx\nend",
            17,
            "*",
            21,
            &[("splat_parameter", 21), ("*", 21)],
        ),
        (
            "def f(**x)\nx\nend",
            17,
            "**",
            21,
            &[("hash_splat_parameter", 21), ("**", 21)],
        ),
        (
            "def f(&x)\nx\nend",
            17,
            "&",
            21,
            &[("block_parameter", 21), ("&", 21)],
        ),
        ("def f(x) = x", 11, "method", 15, &[]),
        (
            "def f(x)\nx\nrescue\nx\nend",
            21,
            "rescue",
            26,
            &[("rescue", 26), ("rescue", 26)],
        ),
        (
            "def f(x)\nx\nensure\nx\nend",
            21,
            "ensure",
            26,
            &[("ensure", 26), ("ensure", 26)],
        ),
        (
            "def f(x)\nunless x then x end\nend",
            20,
            "unless",
            24,
            &[("unless", 24), ("unless", 24)],
        ),
        (
            "def f(x)\nx if x\nend",
            19,
            "if_modifier",
            24,
            &[("if_modifier", 24)],
        ),
        (
            "def f(x)\nif x then x elsif x then x end\nend",
            26,
            "elsif",
            36,
            &[("elsif", 36), ("elsif", 36)],
        ),
    ];
    for (src, op, syntax, offset, diags) in cases {
        let l = lowered(Ruby, &format!("{OK}{src}"));
        assert_eq!(
            pins(&l),
            [(Some(1), Some(op), Some(syntax), offset)],
            "{src}"
        );
        assert_eq!(owners(&l), [None, Some(0)], "{src}");
        let expected: Vec<_> = diags
            .iter()
            .map(|&(s, o)| (UnknownCause::UnsupportedConstruct, s, o))
            .collect();
        assert_eq!(diagnostics(&l), expected, "{src}");
    }
    // A singleton method rejects the whole unit.
    let l = lowered(Ruby, &format!("{OK}def self.f(x)\nx\nend"));
    assert_eq!(
        diagnostics(&l),
        [(UnknownCause::UnsupportedConstruct, "program", 0)]
    );
    assert!(l.gaps.iter().all(|g| g.operation.is_none()));
    assert!(l.bodies.is_empty());
    // A method with no body statement is unsupported at the method.
    let l = lowered(Ruby, "def f(x)\nend");
    assert_eq!(
        pins(&l),
        [
            (None, Some(1), Some("method"), 0),
            (Some(0), Some(1), Some("method"), 0)
        ]
    );
}

#[test]
fn e1c_tokens_keyed_by_grammar() {
    for &g in universal::REGISTRY {
        for token in ["func", "package", "end", "then"] {
            let expected = match (g, token) {
                (Go, "func" | "package") | (Ruby, "end" | "then") => Kind::Trivia,
                _ => Kind::Unsupported,
            };
            assert_eq!(walk::token_kind(g, token), expected, "{g:?} {token}");
        }
        for token in [
            "def", "else", "return", "if", "in", "var", "const", ":", "=>",
        ] {
            assert_eq!(walk::token_kind(g, token), Kind::Trivia, "{g:?} {token}");
        }
    }
}

#[test]
fn e1c_ruby_call_named_like_local_is_dynamic() {
    for (src, call, value) in [
        ("def f(sink)\nsink(sink)\nend", 9, 12),
        ("def f(sink)\nsink sink\nend", 9, 12),
        ("def f(u)\nsink = u\nsink(u)\nend", 13, 18),
    ] {
        let v = scope::resolve_mapped(mapped(Ruby, src), src.as_bytes()).unwrap();
        let c = &v.lexical.calls[0];
        assert_eq!(c.target, Err(scope::Reason::Dynamic), "{src}");
        let r = &v.lexical.references[c.reference.unwrap()];
        assert_eq!(r.binding, Err(scope::Reason::Dynamic), "{src}");
        let l = lowered(Ruby, src);
        assert_eq!(
            pins(&l),
            [(Some(0), Some(call), Some("call"), value)],
            "{src}"
        );
        assert_eq!(l.sites, [None], "{src}");
    }
}

#[test]
fn e1c_ruby_bare_local_read_still_reads_local() {
    let src = "def f(sink)\nsink\nend";
    let v = scope::resolve_mapped(mapped(Ruby, src), src.as_bytes()).unwrap();
    let read = v
        .lexical
        .references
        .iter()
        .find(|r| r.location.offset == 12)
        .unwrap();
    let d = read.binding.unwrap();
    assert_eq!(v.lexical.declarations[d].origin, scope::Origin::Parameter);
    let l = lowered(Ruby, src);
    let ir = body(&l, 0);
    let Instr::Assign { src: value, .. } = &ir.blocks()[0].instrs()[0] else {
        panic!("{ir:?}")
    };
    assert_eq!(value.clone(), Operand::Local(ir.params()[0]));
    assert_unknown_return(ir, 0);
}

#[test]
fn e1c_python_global_statement_unchanged() {
    // The C# global_statement arm is gated on Grammar::Csharp.
    let l = lowered(Python, "def f():\n    global x\n    x = 1\n");
    assert_eq!(
        l.gaps
            .iter()
            .map(|g| g
                .operation
                .map(|i| l.inventory.mapped.operations[i].syntax.as_str()))
            .collect::<Vec<_>>(),
        PYTHON_GLOBAL_GAPS
    );
}
const PYTHON_GLOBAL_GAPS: [Option<&str>; 1] = [Some("global")];

/// D563 tripwire. A PHP class `use` read as a `::` receiver and a namespace
/// alias read as a qualified callee must never resolve to an import with a
/// member path while a sink rule may be spelled at the other split. Today no
/// PHP function body commits, and the namespace-qualified callee is Dynamic.
/// When a later table commits PHP bodies these pins move, and the twins must
/// then be re-proved as Unknown or an exact sink.
#[test]
fn e1c_php_receiver_split_twins_stay_unknown() {
    let db = "<?php\nuse App\\Db;\nfunction f($user, $doc)\n{\n    Db::execute($doc);\n}\n";
    let store =
        "<?php\nuse App\\Store;\nfunction f($user, $doc)\n{\n    Store\\publish($doc);\n}\n";
    let control = "<?php\nuse function App\\Store\\publish;\nfunction f($user, $doc)\n{\n    publish($doc);\n}\n";
    type Pin = (Option<usize>, Option<usize>, Option<&'static str>, usize);
    let db_pins: Vec<Pin> = vec![
        (None, Some(3), Some("use"), 6),
        (Some(0), Some(18), Some("$"), 29),
    ];
    for (src, calls, gaps) in [
        (db, vec![Err(scope::Reason::Dynamic)], db_pins),
        (
            store,
            vec![Err(scope::Reason::Dynamic)],
            vec![
                (None, Some(3), Some("use"), 6),
                (Some(0), Some(18), Some("$"), 32),
            ],
        ),
        (
            control,
            vec![Err(scope::Reason::Captured)],
            vec![
                (None, Some(3), Some("use"), 6),
                (Some(0), Some(21), Some("$"), 49),
            ],
        ),
    ] {
        let l = lowered(Php, src);
        assert_eq!(owners(&l), [], "{src}");
        let v = scope::resolve_mapped(mapped(Php, src), src.as_bytes()).unwrap();
        let targets = v.lexical.calls.iter().map(|c| c.target).collect::<Vec<_>>();
        assert_eq!(targets, calls, "{src}");
        assert_eq!(pins(&l), gaps, "{src}");
    }
}

#[test]
fn e1c_ruby_call_with_block_unsupported() {
    // A Ruby call with a block never keeps Call with the block dropped: the
    // dropped-operand gate makes the parent call Unsupported, the block stays
    // node-local Unsupported (D487), and no call commits a site.
    type Row = (&'static str, usize, &'static str, usize, Owners, Vec<Gap>);
    let cases: [Row; 4] = [
        (
            "f(x) { sink(x) }\n",
            0,
            "block",
            5,
            vec![],
            vec![
                (None, Some(9), Some("block_body"), 7),
                (Some(0), None, None, 5),
            ],
        ),
        (
            "f(x) do sink(x) end\n",
            0,
            "do_block",
            5,
            vec![],
            vec![(None, Some(8), Some("do"), 5), (Some(0), None, None, 5)],
        ),
        (
            "def g(x)\nf(x) { sink(x) }\nend\ndef h(u)\nu\nend\n",
            9,
            "block",
            14,
            vec![None, Some(2)],
            vec![
                (Some(0), Some(17), Some("block_body"), 16),
                (Some(1), None, None, 14),
            ],
        ),
        (
            "def g(x)\nf(x) do sink(x) end\nend\ndef h(u)\nu\nend\n",
            9,
            "do_block",
            14,
            vec![None, Some(2)],
            vec![
                (Some(0), Some(16), Some("do"), 14),
                (Some(1), None, None, 14),
            ],
        ),
    ];
    for (src, call, block, at, committed, gaps) in cases {
        let m = mapped(Ruby, src);
        let outer: Vec<_> = m
            .operations
            .iter()
            .filter(|o| o.syntax == "call" && o.span.start == call)
            .collect();
        assert_eq!(outer.len(), 1, "{src}");
        // The parent keeps its own call identity but is Unsupported, so no
        // rule maps it to a Call.
        let f = m
            .index
            .calls
            .iter()
            .position(|c| c.name.as_deref() == Some("f"));
        assert!(f.is_some(), "{src}");
        assert_eq!(
            (outer[0].kind, outer[0].call),
            (Kind::Unsupported, f),
            "{src}"
        );
        let inner: Vec<_> = m
            .operations
            .iter()
            .filter(|o| o.syntax == "call" && o.span.start != call)
            .map(|o| o.kind)
            .collect();
        assert_eq!(inner, [Kind::Call], "{src}");
        let unsupported: Vec<_> = m
            .unsupported
            .iter()
            .filter(|u| u.syntax == "call" || u.syntax == block)
            .map(|u| (u.cause, u.syntax.as_str(), u.location.offset))
            .collect();
        assert_eq!(
            unsupported,
            [
                (UnknownCause::UnsupportedConstruct, "call", call),
                (UnknownCause::UnsupportedConstruct, block, at),
            ],
            "{src}"
        );
        let l = lowered(Ruby, src);
        assert_eq!(owners(&l), committed, "{src}");
        assert_eq!(pins(&l), gaps, "{src}");
        // Neither `f` nor the nested `sink` commits a call site.
        assert_eq!(l.sites, [None, None], "{src}");
    }
}

#[test]
fn e1c_nested_call_probes() {
    // D487: each node-local construct consumes only the identity whose span
    // equals its own. The nested `sink` call keeps its own identity and walks
    // as a Call; no probe commits a body, and each gives an owner gap.
    let cases: [(Grammar, &str, &str, Vec<Gap>); 8] = [
        (
            Java,
            "new A(sink(x));",
            "method_invocation",
            vec![(None, Some(3), Some("new"), 0)],
        ),
        (
            Java,
            "take(x -> sink(x));",
            "method_invocation",
            vec![(None, Some(8), Some("->"), 7), (Some(0), None, None, 5)],
        ),
        (
            Csharp,
            "void f() { sink(x); }",
            "invocation_expression",
            vec![
                (None, Some(3), Some("predefined_type"), 0),
                (Some(0), None, None, 5),
            ],
        ),
        (
            Php,
            "<?php $ws->save(sink($x));",
            "function_call_expression",
            vec![(None, Some(6), Some("$"), 6)],
        ),
        (
            Php,
            "<?php $x?->f(sink($x));",
            "function_call_expression",
            vec![(None, Some(5), Some("$"), 6)],
        ),
        (
            Php,
            "<?php A::f(sink());",
            "function_call_expression",
            vec![(None, Some(5), Some("name"), 6)],
        ),
        (
            Ruby,
            "f do sink(x) end",
            "call",
            vec![(None, Some(4), Some("do"), 2), (Some(0), None, None, 2)],
        ),
        (
            Ruby,
            "f { sink(x) }",
            "call",
            vec![
                (None, Some(5), Some("block_body"), 4),
                (Some(0), None, None, 2),
            ],
        ),
    ];
    for (g, src, syntax, gaps) in cases {
        let m = mapped(g, src);
        let sink = m
            .index
            .calls
            .iter()
            .position(|c| c.name.as_deref() == Some("sink"));
        assert!(sink.is_some(), "{src}");
        let at = src.find("sink").unwrap();
        let ops: Vec<_> = m
            .operations
            .iter()
            .filter(|o| o.span.start == at && o.kind == Kind::Call)
            .map(|o| (o.syntax.as_str(), o.call))
            .collect();
        assert_eq!(ops, [(syntax, sink)], "{g:?} {src}");
        let l = lowered(g, src);
        assert_eq!(owners(&l), [], "{g:?} {src}");
        assert_eq!(pins(&l), gaps, "{g:?} {src}");
        assert!(l.sites.iter().all(Option::is_none), "{g:?} {src}");
        assert_eq!(l.sites.len(), m.index.calls.len(), "{g:?} {src}");
    }
}

#[test]
fn e1c_node_local_rejection() {
    // D487: each of the eight constructs gives one node-local Unsupported and
    // rejects only the owner that contains it. Where the base commits an
    // owner (the PHP and Ruby roots, a Ruby sibling method), it still does.
    // Java class bodies and C# local functions commit no owner before typed
    // methods land, so those rows pin the measured gaps.
    type Row = (Grammar, &'static str, &'static str, usize, Owners, Vec<Gap>);
    let cases: [Row; 8] = [
        (
            Java,
            "class C { void a() { new A(); } void b() { } }",
            "object_creation_expression",
            21,
            vec![],
            vec![
                (None, Some(6), Some("method_declaration"), 10),
                (Some(0), Some(7), Some("void_type"), 10),
                (Some(1), Some(24), Some("void_type"), 32),
            ],
        ),
        (
            Java,
            "class C { void a() { take(x -> x); } void b() { } }",
            "lambda_expression",
            26,
            vec![],
            vec![
                (None, Some(6), Some("method_declaration"), 10),
                (Some(0), Some(7), Some("void_type"), 10),
                (Some(1), None, None, 26),
                (Some(2), Some(27), Some("void_type"), 37),
            ],
        ),
        (
            Csharp,
            "void a() { }\nint y = 1;",
            "local_function_statement",
            0,
            vec![],
            vec![
                (None, Some(3), Some("predefined_type"), 0),
                (Some(0), None, None, 5),
            ],
        ),
        (
            Php,
            "<?php function a($ws) { $ws->save(); }\nfunction b($u) { return $u; }",
            "member_call_expression",
            24,
            vec![None],
            vec![
                (Some(0), Some(9), Some("$"), 17),
                (Some(1), Some(34), Some("$"), 50),
            ],
        ),
        (
            Php,
            "<?php function a($x) { $x?->f(); }\nfunction b($u) { return $u; }",
            "nullsafe_member_call_expression",
            23,
            vec![None],
            vec![
                (Some(0), Some(9), Some("$"), 17),
                (Some(1), Some(33), Some("$"), 46),
            ],
        ),
        (
            Php,
            "<?php function a() { A::f(); }\nfunction b($u) { return $u; }",
            "scoped_call_expression",
            21,
            vec![None],
            vec![
                (Some(0), Some(13), Some("name"), 21),
                (Some(1), Some(28), Some("$"), 42),
            ],
        ),
        (
            Ruby,
            "def a(x)\nf do x end\nend\ndef b(u)\nu\nend\n",
            "do_block",
            11,
            vec![None, Some(2)],
            vec![
                (Some(0), Some(12), Some("do"), 11),
                (Some(1), None, None, 11),
            ],
        ),
        (
            Ruby,
            "def a(x)\nf { x }\nend\ndef b(u)\nu\nend\n",
            "block",
            11,
            vec![None, Some(2)],
            vec![
                (Some(0), Some(13), Some("block_body"), 13),
                (Some(1), None, None, 11),
            ],
        ),
    ];
    for (g, src, node, at, committed, gaps) in cases {
        let m = mapped(g, src);
        let ops: Vec<_> = m
            .operations
            .iter()
            .filter(|o| o.syntax == node)
            .map(|o| (o.kind, o.span.start))
            .collect();
        let member =
            g == Php && matches!(node, "member_call_expression" | "scoped_call_expression");
        let expected = if member {
            Kind::Call
        } else {
            Kind::Unsupported
        };
        assert_eq!(ops, [(expected, at)], "{g:?} {src}");
        let l = lowered(g, src);
        let at_node: Vec<_> = diagnostics(&l)
            .into_iter()
            .filter(|d| d.1 == node)
            .collect();
        if member {
            assert!(at_node.is_empty(), "{src}");
        } else {
            assert_eq!(
                at_node,
                [(UnknownCause::UnsupportedConstruct, node, at)],
                "{g:?} {src}"
            );
        }
        assert_eq!(owners(&l), committed, "{g:?} {src}");
        assert_eq!(pins(&l), gaps, "{g:?} {src}");
    }
}

/// Test 13 inputs: the wave-1 baseline shapes plus every E1c-sensitive form
/// (the `end`, `then`, `func` and `package`-like names, parameters, nested
/// calls, Python `global` and an implicit fallthrough) in TS, TSX and Python.
const E1C_BASELINE_CASES: [&str; 16] = [
    "if (check(user,ws)) {sink(ws.id)} else {fallback()}",
    "function f(a, b) { sink(b) }",
    "function w(u) { if (check(u)) { return } else { sink(u) } }",
    "let end = load(); let then = end; f(then, end)",
    "const ws = load(); ws.save(sink(ws)); new A(sink(ws))",
    "take(x => sink(x)); a?.f(sink(a)); A.f(sink())",
    "function f(x){const g=()=>x;try{return g()}finally{done()}}",
    "def f(user, ws):\n if check(user, ws):\n  sink(ws)\n else:\n  return",
    "def f(x):\n global y\n return y",
    "global y\ny = 1\nf(y)",
    "end = load()\nthen = end\nfunc(then, end)",
    "def w(u):\n authorized(u)",
    "ws = load()\nws.save(sink(ws))\ntake(lambda x: sink(x))",
    "def f(a, b):\n sink(b)\n",
    "if x:\n",
    "",
];

#[test]
fn e1c_baseline_unchanged() {
    // Measured on the branch base 78820b2 (before E1c) with the same bytes:
    // one `WALK <grammar> <map outcome>` line and one `LOWER <grammar> <lower
    // outcome>` line per case, digested separately. E1c must leave TypeScript,
    // TSX and Python byte-identical.
    let p = veryn_core::id::RepoPath::new("test").unwrap();
    // SH-TAINT B re-pinned 7b0383a0, 549183c0, 1ae5d043 (old prefixes): a gap now records its reach (Owner or
    // File), shown in the Gap Debug output, and a module-scope declaration
    // of a function is no longer invalidated by a gap owned by that function.
    for (g, walk_expected, lower_expected) in [
        (
            Typescript,
            "b3:3d1d52ae51dd356318e2b2c642ee90576a5fc43b8289a5007a063e860a64142e",
            "b3:83a29fdf6f6499f9e84e8a43bf874d7c053fc5ba729b86978e6d9d089cf34451",
        ),
        (
            Tsx,
            "b3:b4d5c0c23ea58ca6cb1b3d10edef64b8d57334f057e263d8567dfd27149dd9d8",
            "b3:af31bd02ac238717bcd219be8036833d985f86fbb6859604b4f4f272130a1b8a",
        ),
        (
            Python,
            "b3:a2eb85050e5c07f03f04e469447b68a4eedc29a2796656fa59bafb903e1bebb8",
            "b3:1d0696f8081dbaba2de3787e893e29580c1b40d9767aa85c3ceb7e59bb83a23d",
        ),
    ] {
        let mut walk = String::new();
        let mut low = String::new();
        let mut committed = 0;
        for src in E1C_BASELINE_CASES {
            walk.push_str(&format!("WALK {g:?} {:?}\n", map(g, &p, src.as_bytes())));
            let l = lower::lower(g, &p, src.as_bytes());
            committed += l.as_ref().map_or(0, |l| l.bodies.len());
            low.push_str(&format!("LOWER {g:?} {l:?}\n"));
        }
        // The digests cover real bodies, not only rejections. The lowering
        // digest includes every body, so the base has the same counts.
        assert_eq!(committed, if g == Python { 11 } else { 10 }, "{g:?}");
        let digest = |s: &str| veryn_core::id::ContentDigest::of_bytes(s.as_bytes()).to_string();
        assert_eq!(digest(&walk), walk_expected, "{g:?} walk");
        assert_eq!(digest(&low), lower_expected, "{g:?} lower");
    }
}

/// The production Ruby call rule with a `receiver` field of the given role.
fn ruby_receiver(role: Role) -> &'static Adapter {
    let a = super::tests::candidate(Ruby);
    let mut rules = a.rules.to_vec();
    rules.iter_mut().find(|r| r.node == "call").unwrap().fields = vec![
        ("receiver", role, false),
        ("method", Role::Callee, true),
        ("arguments", Role::Arguments, true),
    ]
    .leak();
    Box::leak(Box::new(Adapter {
        rules: rules.leak(),
        ..*a
    }))
}

/// Walks and lowers with `a`, bypassing `check()` on purpose.
fn walked(a: &'static Adapter, source: &str) -> lower::Lowered {
    let path = veryn_core::id::RepoPath::new("demo").unwrap();
    let bytes = source.as_bytes();
    let m = universal::with_index(&[(a.grammar, &path, bytes)], |idx, root| {
        finish_with(idx, root, |i, r| walk::collect_with(a, i, r))
    })
    .pop()
    .unwrap()
    .unwrap();
    lower::lower_with(scope::resolve_mapped(m, bytes).unwrap(), bytes).unwrap()
}

/// The operation at `i` as (kind, syntax, role, offset).
fn op(l: &lower::Lowered, i: usize) -> (Kind, &str, Role, usize) {
    let o = &l.inventory.mapped.operations[i];
    (o.kind, o.syntax.as_str(), o.role, o.location.offset)
}

#[test]
fn e1c_dropped_operand_branch_paired() {
    // D492: the wave-1 branch in walk.rs `valid()` rejects a Call or Member
    // child whose role is Role::Other. For the Ruby receiver field, check()
    // refuses only Role::Other. Walk that invalid rule directly as a control.
    assert_eq!(
        adapters::check(ruby_receiver(Role::Other)),
        Err("invalid or ambiguous field")
    );
    assert_eq!(adapters::check(ruby_receiver(Role::Receiver)), Ok(()));
    // (a) Case (i): a listed field with Role::Other. The call is Unsupported
    // and located; nothing commits, so no call to a bare `save` exists.
    let l = walked(ruby_receiver(Role::Other), "ws = load\nws.save(x)\n");
    assert_eq!(op(&l, 5), (Kind::Unsupported, "call", Role::Statement, 10));
    assert_eq!(op(&l, 6), (Kind::Name, "identifier", Role::Other, 10));
    assert_eq!(op(&l, 8), (Kind::Name, "identifier", Role::Callee, 13));
    assert_eq!(
        diagnostics(&l),
        [(UnknownCause::UnsupportedConstruct, "call", 10)]
    );
    assert_eq!(pins(&l), [(None, Some(5), Some("call"), 10)]);
    assert!(l.bodies.is_empty());
    assert!(l.sites.iter().all(Option::is_none), "{:?}", l.sites);
    // Control: with Role::Receiver the same call walks as a Call.
    let l = walked(ruby_receiver(Role::Receiver), "ws = load\nws.save(x)\n");
    assert_eq!(op(&l, 5), (Kind::Call, "call", Role::Statement, 10));
    assert_eq!(
        op(&l, 6),
        (Kind::Member, "receiver_member", Role::Callee, 10)
    );
    assert_eq!(op(&l, 7), (Kind::Name, "identifier", Role::Receiver, 10));
    assert_eq!(op(&l, 9), (Kind::Name, "identifier", Role::Property, 13));
    let ops = &l.inventory.mapped.operations;
    assert_eq!(ops[6].parent, Some(5));
    let children: Vec<_> = ops
        .iter()
        .filter(|o| o.parent == Some(6) && o.kind != Kind::Trivia)
        .map(|o| o.role)
        .collect();
    assert_eq!(children, [Role::Receiver, Role::Property]);
    assert!(diagnostics(&l).is_empty());
    // (b) Case (ii): a heredoc body after a trailing dot parses as a fieldless
    // named child of the outer call, between `receiver` and `method`. Even
    // with `receiver` listed as Role::Receiver, the outer call is Unsupported.
    let src = "save(<<~X).\nhi\nX\ngo(y)\n";
    let l = walked(ruby_receiver(Role::Receiver), src);
    assert_eq!(op(&l, 1), (Kind::Unsupported, "call", Role::Statement, 0));
    assert_eq!(op(&l, 2), (Kind::Call, "call", Role::Receiver, 0));
    assert_eq!(
        op(&l, 9),
        (Kind::Unsupported, "heredoc_body", Role::Other, 11)
    );
    assert_eq!(op(&l, 12), (Kind::Name, "identifier", Role::Callee, 17));
    assert_eq!(
        diagnostics(&l),
        [
            (UnknownCause::UnsupportedConstruct, "call", 0),
            (UnknownCause::UnsupportedConstruct, "heredoc_beginning", 5),
            (UnknownCause::UnsupportedConstruct, "heredoc_body", 11),
            (UnknownCause::UnsupportedConstruct, "heredoc_content", 11),
            (UnknownCause::UnsupportedConstruct, "heredoc_end", 15),
        ]
    );
    assert_eq!(pins(&l), [(None, Some(6), Some("heredoc_beginning"), 5)]);
    assert!(l.bodies.is_empty());
    assert!(l.sites.iter().all(Option::is_none), "{:?}", l.sites);
}
