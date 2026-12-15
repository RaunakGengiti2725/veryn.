//! IR builder, validation, coverage, and printer tests. Every expected text below was
//! written by hand from the printer rules in `print.rs`, not pasted from printer output.

use std::collections::BTreeMap;

use super::*;
use crate::id::SiteKind;

fn path(text: &str) -> RepoPath {
    RepoPath::new(text).unwrap()
}

fn key(file: &str, symbol: &str) -> SemanticKey {
    SemanticKey::new(path(file), symbol, 0).unwrap()
}

fn site(function: &SemanticKey, kind: SiteKind, hint: &str, ordinal: u32) -> SiteKey {
    SiteKey::new(function.clone(), kind, hint, ordinal)
}

fn local(id: LocalId) -> Operand {
    Operand::Local(id)
}

#[test]
fn completion_validates_shape_targets_and_temporary() {
    for mode in [
        "valid",
        "empty",
        "wrong",
        "local",
        "same",
        "bad-normal",
        "bad-unwind",
        "parameter",
        "twice",
        "self",
    ] {
        let mut b = FunctionBuilder::new(key("m.ts", "run"));
        let dst = if mode == "local" {
            b.local("d")
        } else {
            b.temp()
        };
        let entry = b.entry();
        let normal = b.block();
        let unwind = b.block();
        if mode == "parameter" {
            b.param_local(dst);
        }
        if mode != "empty" {
            b.push(
                entry,
                Instr::Await {
                    dst,
                    src: if mode == "self" {
                        local(dst)
                    } else {
                        Operand::This
                    },
                },
            );
        }
        if mode == "wrong" || mode == "twice" {
            let other = if mode == "wrong" {
                b.local("other")
            } else {
                dst
            };
            b.push(
                entry,
                Instr::Assign {
                    dst: other,
                    src: Operand::This,
                },
            );
        }
        if mode == "twice" {
            b.push(
                entry,
                Instr::Await {
                    dst,
                    src: Operand::This,
                },
            );
        }
        let term = Terminator::Completion {
            normal: if mode == "bad-normal" {
                BlockId(8)
            } else {
                normal
            },
            unwind: match mode {
                "same" => normal,
                "bad-unwind" => BlockId(8),
                _ => unwind,
            },
        };
        b.terminate(entry, term)
            .terminate(normal, Terminator::Return(Some(local(dst))))
            .terminate(unwind, Terminator::Return(None));
        let result = b.finish();
        match mode {
            "valid" => {
                let f = result.unwrap();
                assert_eq!(f.blocks()[0].terminator().successors(), [normal, unwind]);
                assert!(f.to_text().contains("completion normal bb1, unwind bb2"));
                assert_eq!(f.coverage(), FunctionCoverage::Complete);
            }
            "bad-normal" | "bad-unwind" => assert_eq!(result, Err(IrError::NoSuchBlock(8))),
            "parameter" => assert_eq!(result, Err(IrError::TempDefinitions(0, 2))),
            "twice" => assert_eq!(result, Err(IrError::TempDefinitions(0, 3))),
            "self" => assert_eq!(result, Err(IrError::UnavailableResult(0, 0))),
            _ => assert_eq!(result, Err(IrError::InvalidCompletion(0)), "{mode}"),
        }
    }
}

#[test]
fn completion_checks_every_operand_even_through_a_join_or_retry() {
    for bypass in [false, true] {
        for use_at in [
            "assign",
            "receiver",
            "dynamic",
            "arg",
            "read",
            "write",
            "await",
            "array",
            "capture",
            "unsupported",
            "branch",
            "throw",
            "return",
        ] {
            let key = key("m.ts", "run");
            let mut b = FunctionBuilder::new(key.clone());
            let t = b.temp();
            let dst = b.local("x");
            let entry = b.entry();
            let call = b.block();
            let normal = b.block();
            let unwind = b.block();
            let join = b.block();
            let site = site(&key, SiteKind::Call, "run", 0);
            b.terminate(
                entry,
                Terminator::Branch {
                    cond: Operand::This,
                    then_: call,
                    else_: if bypass { join } else { call },
                },
            );
            b.push(
                call,
                Instr::Call {
                    dst: t,
                    callee: import("p", "run", &[]),
                    args: vec![],
                    site: site.clone(),
                },
            );
            b.terminate(call, Terminator::Completion { normal, unwind });
            b.terminate(
                normal,
                Terminator::Branch {
                    cond: local(t),
                    then_: call,
                    else_: join,
                },
            );
            b.terminate(
                unwind,
                if bypass {
                    Terminator::Throw(Operand::This)
                } else {
                    Terminator::Goto(join)
                },
            );
            let value = local(t);
            let mut term = Terminator::Return(None);
            let read = match use_at {
                "assign" => Some(Instr::Assign { dst, src: value }),
                "receiver" => Some(Instr::Call {
                    dst,
                    callee: Callee::Opaque {
                        reason: OpaqueReason::MethodOnValue,
                        name: "m".into(),
                        receiver: Some(value),
                    },
                    args: vec![],
                    site,
                }),
                "dynamic" => Some(Instr::Call {
                    dst,
                    callee: Callee::Dynamic(value),
                    args: vec![],
                    site,
                }),
                "arg" => Some(Instr::Call {
                    dst,
                    callee: import("p", "x", &[]),
                    args: vec![value],
                    site,
                }),
                "read" => Some(Instr::FieldRead {
                    dst,
                    obj: value,
                    field: Field::new("id"),
                }),
                "write" => Some(Instr::FieldWrite {
                    obj: Operand::This,
                    field: Field::new("id"),
                    val: value,
                }),
                "await" => Some(Instr::Await { dst, src: value }),
                "array" => Some(Instr::Alloc {
                    dst,
                    kind: AllocKind::Array(vec![value]),
                }),
                "capture" => Some(Instr::Alloc {
                    dst,
                    kind: AllocKind::Closure {
                        func: key,
                        captures: vec![t],
                    },
                }),
                "unsupported" => Some(Instr::Unsupported {
                    dst: None,
                    reason: UnsupportedReason::ComputedRead,
                    operands: vec![value],
                }),
                "branch" => {
                    term = Terminator::Branch {
                        cond: value,
                        then_: entry,
                        else_: entry,
                    };
                    None
                }
                "throw" => {
                    term = Terminator::Throw(value);
                    None
                }
                _ => {
                    term = Terminator::Return(Some(value));
                    None
                }
            };
            if let Some(instr) = read {
                b.push(join, instr);
            }
            b.terminate(join, term);
            assert_eq!(
                b.finish(),
                Err(IrError::UnavailableResult(t.0, join.0)),
                "{use_at} bypass={bypass}"
            );
        }
    }
}

fn str_const(text: &str) -> Operand {
    Operand::Const(ConstValue::Str(text.to_owned()))
}

fn import(specifier: &str, name: &str, members: &[&str]) -> Callee {
    Callee::Import {
        specifier: specifier.to_owned(),
        imported_name: name.to_owned(),
        member_path: members.iter().map(|member| Field::new(*member)).collect(),
    }
}

/// The §6.2 fixture f03 (`updateWorkspace`), lowered by hand. Temporaries are declared in
/// `temp_order` so tests can vary builder call order without changing the body.
fn f03(reverse_temps: bool) -> FunctionIr {
    let k = key("src/workspace.ts", "updateWorkspace");
    let mut b = FunctionBuilder::new(k.clone());
    let user = b.param("user");
    let ws_id = b.param("wsId");
    let name = b.param("name");
    let via = b.param("viaService");
    let ws = b.local("ws");
    let mut temps: Vec<LocalId> = Vec::new();
    for _ in 0..9 {
        temps.push(b.temp());
    }
    if reverse_temps {
        temps.reverse();
    }
    let t = |index: usize| temps[index];
    let bb0 = b.entry();
    let bb1 = b.block();
    let bb2 = b.block();
    let bb3 = b.block();
    b.push(
        bb0,
        Instr::Call {
            dst: t(0),
            callee: import("./db", "db", &["loadWorkspace"]),
            args: vec![local(ws_id)],
            site: site(&k, SiteKind::Loader, "db.loadWorkspace", 0),
        },
    )
    .push(
        bb0,
        Instr::Await {
            dst: ws,
            src: local(t(0)),
        },
    )
    .terminate(
        bb0,
        Terminator::Branch {
            cond: local(via),
            then_: bb1,
            else_: bb2,
        },
    );
    for (block, guard, first) in [
        (bb1, "requireServiceWrite", 1),
        (bb2, "requireWorkspaceAdmin", 3),
    ] {
        b.push(
            block,
            Instr::Call {
                dst: t(first),
                callee: import("./auth", guard, &[]),
                args: vec![local(user), local(ws)],
                site: site(&k, SiteKind::Guard, guard, 0),
            },
        )
        .push(
            block,
            Instr::Await {
                dst: t(first + 1),
                src: local(t(first)),
            },
        )
        .terminate(block, Terminator::Goto(bb3));
    }
    b.push(
        bb3,
        Instr::FieldRead {
            dst: t(5),
            obj: local(ws),
            field: Field::new("id"),
        },
    )
    .push(
        bb3,
        Instr::Alloc {
            dst: t(6),
            kind: AllocKind::Array(vec![local(name), local(t(5))]),
        },
    )
    .push(
        bb3,
        Instr::Call {
            dst: t(7),
            callee: import("./db", "db", &["query"]),
            args: vec![
                str_const("UPDATE workspaces SET name = $1 WHERE id = $2"),
                local(t(6)),
            ],
            site: site(&k, SiteKind::Sink, "db.query", 0),
        },
    )
    .push(
        bb3,
        Instr::Await {
            dst: t(8),
            src: local(t(7)),
        },
    )
    .terminate(bb3, Terminator::Return(None));
    b.finish().unwrap()
}

/// Hand-written golden for f03. Differences from the §6.2 plan text: block labels sit on
/// their own line; locals print as variables (`ws`), not values (`ws#0`), because value
/// labels come from `veryn-verify::vn`; the parameter array of the sink is an explicit
/// `alloc array` temporary (operands are never compound), which shifts later temporaries
/// by one; call sites print their `SiteKey` instead of a `G#n`/`S#n` comment.
const F03_TEXT: &str = r##"fn src/workspace.ts::updateWorkspace [d=0] (user, wsId, name, viaService) complete
bb0:
  %t0 = call import("./db").db.loadWorkspace(wsId) @loader/"db.loadWorkspace"#0
  ws = await %t0
  branch viaService -> bb1, bb2
bb1:
  %t1 = call import("./auth").requireServiceWrite(user, ws) @guard/"requireServiceWrite"#0
  %t2 = await %t1
  goto bb3
bb2:
  %t3 = call import("./auth").requireWorkspaceAdmin(user, ws) @guard/"requireWorkspaceAdmin"#0
  %t4 = await %t3
  goto bb3
bb3:
  %t5 = proj ws.id
  %t6 = alloc array [name, %t5]
  %t7 = call import("./db").db.query("UPDATE workspaces SET name = $1 WHERE id = $2", %t6) @sink/"db.query"#0
  %t8 = await %t7
  return
"##;

#[test]
fn ir_f03_prints_the_hand_written_golden() {
    assert_eq!(f03(false).to_text(), F03_TEXT);
}

#[test]
fn ir_text_does_not_depend_on_temp_declaration_order() {
    let forward = f03(false);
    let reversed = f03(true);
    assert_ne!(forward, reversed, "the twin must differ in local numbering");
    assert_eq!(forward.to_text(), reversed.to_text());
}

#[test]
fn ir_f03_is_complete() {
    let function = f03(false);
    assert_eq!(function.coverage(), FunctionCoverage::Complete);
    assert!(function.unsupported().is_empty());
    assert_eq!(function.entry(), function.block_ids().next().unwrap());
}

fn tiny(term: Terminator, extra: Option<Instr>) -> Result<FunctionIr, IrError> {
    let k = key("m.py", "f");
    let mut b = FunctionBuilder::new(k);
    let x = b.param("x");
    let y = b.local("y");
    let bb0 = b.entry();
    b.push(
        bb0,
        Instr::Assign {
            dst: y,
            src: local(x),
        },
    );
    if let Some(instr) = extra {
        b.push(bb0, instr);
    }
    b.terminate(bb0, term);
    b.finish()
}

#[test]
fn ir_unknown_terminator_marks_the_function_partial() {
    let complete = tiny(Terminator::Return(None), None).unwrap();
    assert_eq!(complete.coverage(), FunctionCoverage::Complete);

    let partial = tiny(
        Terminator::Unknown(UnsupportedReason::ExceptionHandling),
        None,
    )
    .unwrap();
    assert_eq!(partial.coverage(), FunctionCoverage::Partial);
    assert_eq!(
        partial.unsupported(),
        &[UnsupportedSite {
            at: Point::Terminator(BlockId(0)),
            reason: UnsupportedReason::ExceptionHandling,
        }]
    );
    assert_eq!(
        partial.to_text(),
        "fn m.py::f [d=0] (x) partial\nbb0:\n  y = x\n  unknown ExceptionHandling\n"
    );
}

#[test]
fn ir_unsupported_instruction_marks_the_function_partial() {
    let partial = tiny(
        Terminator::Return(None),
        Some(Instr::Unsupported {
            dst: Some(LocalId(1)),
            reason: UnsupportedReason::NamedArgument,
            operands: vec![local(LocalId(0)), str_const("k")],
        }),
    )
    .unwrap();
    assert_eq!(partial.coverage(), FunctionCoverage::Partial);
    assert_eq!(
        partial.unsupported(),
        &[UnsupportedSite {
            at: Point::Instr(InstrRef {
                block: BlockId(0),
                index: 1,
            }),
            reason: UnsupportedReason::NamedArgument,
        }]
    );
    assert_eq!(
        partial.to_text(),
        "fn m.py::f [d=0] (x) partial\nbb0:\n  y = x\n  y = unsupported NamedArgument(x, \"k\")\n  return\n"
    );
}

#[test]
fn ir_unsupported_reasons_map_to_unknown_causes() {
    assert_eq!(
        UnsupportedReason::ComputedCallee.unknown_cause(),
        UnknownCause::DynamicCall
    );
    assert_eq!(
        UnsupportedReason::DynamicCode.unknown_cause(),
        UnknownCause::DynamicCall
    );
    assert_eq!(
        UnsupportedReason::ExceptionHandling.unknown_cause(),
        UnknownCause::UnsupportedConstruct
    );
    assert_eq!(
        UnsupportedReason::Iteration.unknown_cause(),
        UnknownCause::UnsupportedConstruct
    );
    assert_eq!(reason_text(UnsupportedReason::Iteration), "Iteration");
    assert_eq!(
        UnsupportedReason::Operator.unknown_cause(),
        UnknownCause::UnsupportedConstruct
    );
    assert_eq!(reason_text(UnsupportedReason::Operator), "Operator");
}

#[test]
fn ir_validation_rejects_malformed_functions() {
    let k = key("m.ts", "f");

    let mut b = FunctionBuilder::new(k.clone());
    b.block();
    b.terminate(BlockId(0), Terminator::Return(None));
    assert_eq!(b.finish(), Err(IrError::Unterminated(1)));

    let mut b = FunctionBuilder::new(k.clone());
    b.terminate(BlockId(0), Terminator::Goto(BlockId(7)));
    assert_eq!(b.finish(), Err(IrError::NoSuchBlock(7)));

    let mut b = FunctionBuilder::new(k.clone());
    b.terminate(BlockId(0), Terminator::Return(None))
        .terminate(BlockId(0), Terminator::Return(None));
    assert_eq!(b.finish(), Err(IrError::Reterminated(0)));

    let mut b = FunctionBuilder::new(k.clone());
    b.push(
        BlockId(3),
        Instr::Await {
            dst: LocalId(0),
            src: Operand::This,
        },
    );
    assert_eq!(b.finish(), Err(IrError::NoSuchBlock(3)));

    let mut b = FunctionBuilder::new(k.clone());
    b.terminate(BlockId(0), Terminator::Return(Some(local(LocalId(4)))));
    assert_eq!(b.finish(), Err(IrError::NoSuchLocal(4)));

    let mut b = FunctionBuilder::new(k.clone());
    b.local("");
    b.terminate(BlockId(0), Terminator::Return(None));
    assert_eq!(b.finish(), Err(IrError::EmptyName));

    let mut b = FunctionBuilder::new(k.clone());
    let x = b.param("x");
    b.param_local(x);
    b.terminate(BlockId(0), Terminator::Return(None));
    assert_eq!(b.finish(), Err(IrError::DuplicateParam(0)));

    // A temporary defined twice, and one never defined.
    let mut b = FunctionBuilder::new(k.clone());
    let t = b.temp();
    for _ in 0..2 {
        b.push(
            BlockId(0),
            Instr::Assign {
                dst: t,
                src: Operand::This,
            },
        );
    }
    b.terminate(BlockId(0), Terminator::Return(None));
    assert_eq!(b.finish(), Err(IrError::TempDefinitions(0, 2)));

    let mut b = FunctionBuilder::new(k.clone());
    b.temp();
    b.terminate(BlockId(0), Terminator::Return(None));
    assert_eq!(b.finish(), Err(IrError::TempDefinitions(0, 0)));

    // A call site of another function.
    let mut b = FunctionBuilder::new(k.clone());
    let t = b.temp();
    b.push(
        BlockId(0),
        Instr::Call {
            dst: t,
            callee: import("./a", "f", &[]),
            args: Vec::new(),
            site: site(&key("m.ts", "g"), SiteKind::Call, "f", 0),
        },
    );
    b.terminate(BlockId(0), Terminator::Return(None));
    assert_eq!(b.finish(), Err(IrError::ForeignSite));
}

#[test]
fn ir_shared_source_names_are_ranked_by_first_appearance() {
    let k = key("m.ts", "f");
    let mut b = FunctionBuilder::new(k);
    // Declared inner-first, defined outer-first: ranks follow definitions.
    let inner = b.local("x");
    let outer = b.local("x");
    let bb0 = b.entry();
    b.push(
        bb0,
        Instr::Assign {
            dst: outer,
            src: Operand::Const(ConstValue::Num("1".to_owned())),
        },
    )
    .push(
        bb0,
        Instr::Assign {
            dst: inner,
            src: Operand::Const(ConstValue::Num("2".to_owned())),
        },
    )
    .terminate(bb0, Terminator::Return(Some(local(outer))));
    assert_eq!(
        b.finish().unwrap().to_text(),
        "fn m.ts::f [d=0] () complete\nbb0:\n  x$0 = 1\n  x$1 = 2\n  return x$0\n"
    );
}

#[test]
fn ir_constants_print_source_text_and_escaped_strings() {
    let k = key("m.ts", "f");
    let mut b = FunctionBuilder::new(k.clone());
    let a = b.temp();
    let o = b.temp();
    let d = b.temp();
    let bb0 = b.entry();
    let constants = [
        ConstValue::Num("1e3".to_owned()),
        ConstValue::Num("0x1F".to_owned()),
        ConstValue::Num("0.10".to_owned()),
        ConstValue::Bool(true),
        ConstValue::Bool(false),
        ConstValue::Null,
        ConstValue::Undefined,
        ConstValue::Str("q\"b\\n\nt\t\u{1}é".to_owned()),
    ];
    b.push(
        bb0,
        Instr::Alloc {
            dst: a,
            kind: AllocKind::Array(constants.into_iter().map(Operand::Const).collect()),
        },
    )
    .push(
        bb0,
        Instr::Alloc {
            dst: o,
            kind: AllocKind::Object,
        },
    )
    .push(
        bb0,
        Instr::FieldWrite {
            obj: local(o),
            field: Field::new("a b"),
            val: Operand::This,
        },
    )
    .push(
        bb0,
        Instr::Unsupported {
            dst: Some(d),
            reason: UnsupportedReason::ComputedCallee,
            operands: vec![local(o), local(a)],
        },
    )
    .push(
        bb0,
        Instr::FieldWrite {
            obj: local(o),
            field: Field::new("$ok_1"),
            val: local(d),
        },
    )
    .terminate(bb0, Terminator::Throw(local(o)));
    let expected = concat!(
        "fn m.ts::f [d=0] () partial\n",
        "bb0:\n",
        "  %t0 = alloc array [1e3, 0x1F, 0.10, true, false, null, undefined, \"q\\\"b\\\\n\\nt\\t\\u{1}é\"]\n",
        "  %t1 = alloc object\n",
        "  store %t1.[\"a b\"] = this\n",
        "  %t2 = unsupported ComputedCallee(%t1, %t0)\n",
        "  store %t1.$ok_1 = %t2\n",
        "  throw %t1\n",
    );
    assert_eq!(b.finish().unwrap().to_text(), expected);
}

#[test]
fn ir_callees_and_closures_print_every_form() {
    let k = key("m.ts", "f");
    let helper = key("m.ts", "f::<anon>");
    let mut b = FunctionBuilder::new(k.clone());
    let checks = b.param("checks");
    let user = b.param("user");
    let temps: Vec<LocalId> = (0..5).map(|_| b.temp()).collect();
    let bb0 = b.entry();
    let bb1 = b.block();
    b.push(
        bb0,
        Instr::Call {
            dst: temps[0],
            callee: Callee::Opaque {
                reason: OpaqueReason::MethodOnValue,
                name: "admin".to_owned(),
                receiver: Some(local(checks)),
            },
            args: vec![local(user)],
            site: site(&k, SiteKind::Call, "checks.admin", 0),
        },
    )
    .push(
        bb0,
        Instr::Call {
            dst: temps[1],
            callee: Callee::Opaque {
                reason: OpaqueReason::UnresolvedGlobal,
                name: "audit".to_owned(),
                receiver: None,
            },
            args: Vec::new(),
            site: site(&k, SiteKind::Call, "audit", 0),
        },
    )
    .push(
        bb0,
        Instr::Call {
            dst: temps[2],
            callee: Callee::Local(helper.clone()),
            args: Vec::new(),
            site: site(&k, SiteKind::Call, "f::<anon>", 0),
        },
    )
    .push(
        bb0,
        Instr::Alloc {
            dst: temps[3],
            kind: AllocKind::Closure {
                func: helper,
                captures: vec![user, checks, user],
            },
        },
    )
    .push(
        bb0,
        Instr::Call {
            dst: temps[4],
            callee: Callee::Dynamic(local(temps[3])),
            args: vec![local(temps[0])],
            site: site(&k, SiteKind::Call, "<dynamic>", 0),
        },
    )
    .terminate(
        bb0,
        Terminator::Branch {
            cond: Operand::Const(ConstValue::Bool(true)),
            then_: bb1,
            else_: bb1,
        },
    )
    .terminate(bb1, Terminator::Return(Some(local(temps[4]))));
    let function = b.finish().unwrap();
    let expected = concat!(
        "fn m.ts::f [d=0] (checks, user) complete\n",
        "bb0:\n",
        "  %t0 = call opaque.method(checks).admin(user) @call/\"checks.admin\"#0\n",
        "  %t1 = call opaque.global().audit() @call/\"audit\"#0\n",
        "  %t2 = call local(m.ts::f::<anon> [d=0])() @call/\"f::<anon>\"#0\n",
        "  %t3 = alloc closure m.ts::f::<anon> [d=0] captures (checks, user)\n",
        "  %t4 = call dynamic(%t3)(%t0) @call/\"<dynamic>\"#0\n",
        "  branch true -> bb1, bb1\n",
        "bb1:\n",
        "  return %t4\n",
    );
    assert_eq!(function.to_text(), expected);
}

#[test]
fn ir_module_sorts_functions_and_imports() {
    let file = path("src/a.ts");
    let build = |symbol: &str| {
        let mut b = FunctionBuilder::new(SemanticKey::new(file.clone(), symbol, 0).unwrap());
        b.terminate(BlockId(0), Terminator::Return(None));
        b.finish().unwrap()
    };
    let imports = vec![
        ImportBinding {
            local: "db".to_owned(),
            specifier: "./db".to_owned(),
            imported: ImportedName::Named("db".to_owned()),
        },
        ImportBinding {
            local: "auth".to_owned(),
            specifier: "./auth".to_owned(),
            imported: ImportedName::Namespace,
        },
        ImportBinding {
            local: "cfg".to_owned(),
            specifier: "./cfg".to_owned(),
            imported: ImportedName::Default,
        },
    ];
    let coverage = ModuleCoverage {
        not_lowered: BTreeMap::from([(
            SemanticKey::new(file.clone(), "deep", 0).unwrap(),
            UnknownCause::DepthCap,
        )]),
    };
    let one = ModuleIr::new(
        file.clone(),
        vec![build("b"), build("a")],
        imports.clone(),
        coverage.clone(),
    )
    .unwrap();
    let mut reversed_imports = imports;
    reversed_imports.reverse();
    let two = ModuleIr::new(
        file.clone(),
        vec![build("a"), build("b")],
        reversed_imports,
        coverage.clone(),
    )
    .unwrap();
    assert_eq!(one, two);
    let expected = concat!(
        "module \"src/a.ts\"\n",
        "import auth = import(\"./auth\") *\n",
        "import cfg = import(\"./cfg\") default\n",
        "import db = import(\"./db\").db\n",
        "not-lowered src/a.ts::deep [d=0] DepthCap\n",
        "\n",
        "fn src/a.ts::a [d=0] () complete\n",
        "bb0:\n",
        "  return\n",
        "\n",
        "fn src/a.ts::b [d=0] () complete\n",
        "bb0:\n",
        "  return\n",
    );
    assert_eq!(one.to_text(), expected);

    assert_eq!(
        ModuleIr::new(
            file.clone(),
            vec![build("a"), build("a")],
            Vec::new(),
            ModuleCoverage::default()
        ),
        Err(IrError::DuplicateFunction)
    );
    assert_eq!(
        ModuleIr::new(file.clone(), vec![build("deep")], Vec::new(), coverage),
        Err(IrError::DuplicateFunction)
    );
    assert_eq!(
        ModuleIr::new(
            path("src/other.ts"),
            vec![build("a")],
            Vec::new(),
            ModuleCoverage::default()
        ),
        Err(IrError::ForeignFunction)
    );
}

/// The `if`/`raise` and keyword-argument examples of `docs/ir-python-sketch.md`, built as a
/// frontend would and checked against the text written in that document.
#[test]
fn ir_python_sketch_examples_print_as_documented() {
    // def delete(user, doc): if not user.is_admin: raise PermissionError(...); doc.delete()
    let k = key("src/docs.py", "delete");
    let mut b = FunctionBuilder::new(k.clone());
    let user = b.param("user");
    let doc = b.param("doc");
    let t: Vec<LocalId> = (0..3).map(|_| b.temp()).collect();
    let bb0 = b.entry();
    let raise = b.block();
    let rest = b.block();
    b.push(
        bb0,
        Instr::FieldRead {
            dst: t[0],
            obj: local(user),
            field: Field::new("is_admin"),
        },
    )
    .terminate(
        bb0,
        Terminator::Branch {
            cond: local(t[0]),
            then_: rest,
            else_: raise,
        },
    )
    .push(
        raise,
        Instr::Call {
            dst: t[1],
            callee: Callee::Opaque {
                reason: OpaqueReason::UnresolvedGlobal,
                name: "PermissionError".to_owned(),
                receiver: None,
            },
            args: vec![str_const("forbidden")],
            site: site(&k, SiteKind::Call, "PermissionError", 0),
        },
    )
    .terminate(raise, Terminator::Throw(local(t[1])))
    .push(
        rest,
        Instr::Call {
            dst: t[2],
            callee: Callee::Opaque {
                reason: OpaqueReason::MethodOnValue,
                name: "delete".to_owned(),
                receiver: Some(local(doc)),
            },
            args: Vec::new(),
            site: site(&k, SiteKind::Call, "doc.delete", 0),
        },
    )
    .terminate(rest, Terminator::Return(None));
    let expected = concat!(
        "fn src/docs.py::delete [d=0] (user, doc) complete\n",
        "bb0:\n",
        "  %t0 = proj user.is_admin\n",
        "  branch %t0 -> bb2, bb1\n",
        "bb1:\n",
        "  %t1 = call opaque.global().PermissionError(\"forbidden\") @call/\"PermissionError\"#0\n",
        "  throw %t1\n",
        "bb2:\n",
        "  %t2 = call opaque.method(doc).delete() @call/\"doc.delete\"#0\n",
        "  return\n",
    );
    assert_eq!(b.finish().unwrap().to_text(), expected);

    // def update(user, ws): require_admin(user, ws=ws); ws.save()
    let k = key("src/ws.py", "update");
    let mut b = FunctionBuilder::new(k.clone());
    let user = b.param("user");
    let ws = b.param("ws");
    let t0 = b.temp();
    let t1 = b.temp();
    let bb0 = b.entry();
    b.push(
        bb0,
        Instr::Unsupported {
            dst: Some(t0),
            reason: UnsupportedReason::NamedArgument,
            operands: vec![local(user), local(ws)],
        },
    )
    .push(
        bb0,
        Instr::Call {
            dst: t1,
            callee: Callee::Opaque {
                reason: OpaqueReason::MethodOnValue,
                name: "save".to_owned(),
                receiver: Some(local(ws)),
            },
            args: Vec::new(),
            site: site(&k, SiteKind::Call, "ws.save", 0),
        },
    )
    .terminate(bb0, Terminator::Return(None));
    let expected = concat!(
        "fn src/ws.py::update [d=0] (user, ws) partial\n",
        "bb0:\n",
        "  %t0 = unsupported NamedArgument(user, ws)\n",
        "  %t1 = call opaque.method(ws).save() @call/\"ws.save\"#0\n",
        "  return\n",
    );
    assert_eq!(b.finish().unwrap().to_text(), expected);
}

#[test]
fn region_requires_ordered_marks_and_current_visit_results() {
    for mode in [
        "valid",
        "empty",
        "duplicate",
        "reverse",
        "outside",
        "ordinary",
        "same",
        "early",
        "retry",
        "handler",
        "bypass",
        "unreachable",
    ] {
        let mut b = FunctionBuilder::new(key("m.ts", "region"));
        let entry = b.entry();
        let owner = b.block();
        let normal = b.block();
        let unwind = b.block();
        let first = b.temp();
        let copy = b.local("saved");
        let second = b.temp();
        b.terminate(
            entry,
            match mode {
                "bypass" => Terminator::Branch {
                    cond: Operand::This,
                    then_: owner,
                    else_: normal,
                },
                "unreachable" => Terminator::Return(None),
                _ => Terminator::Goto(owner),
            },
        );
        b.push(
            owner,
            Instr::Await {
                dst: first,
                src: if mode == "retry" {
                    local(first)
                } else {
                    Operand::This
                },
            },
        );
        b.push(
            owner,
            Instr::Assign {
                dst: copy,
                src: local(if mode == "early" { second } else { first }),
            },
        );
        b.push(
            owner,
            Instr::Await {
                dst: second,
                src: local(first),
            },
        );
        let marks = match mode {
            "empty" => vec![],
            "duplicate" => vec![0, 0],
            "reverse" => vec![2, 0],
            "outside" => vec![3],
            "ordinary" => vec![1],
            _ => vec![0, 2],
        };
        b.terminate(
            owner,
            Terminator::Region {
                marks,
                normal,
                unwind: if mode == "same" { normal } else { unwind },
            },
        );
        b.terminate(normal, Terminator::Return(Some(local(second))));
        b.terminate(
            unwind,
            if mode == "handler" {
                Terminator::Return(Some(local(first)))
            } else {
                Terminator::Goto(owner)
            },
        );
        let result = b.finish();
        match mode {
            "valid" => {
                let f = result.unwrap();
                let body = f.block(owner).unwrap();
                assert_eq!(body.terminator().successors(), [normal, unwind]);
                assert!(body.completes(0) && !body.completes(1) && body.completes(2));
                assert!(f.to_text().contains("region [0, 2] normal bb2, unwind bb3"));
            }
            "early" | "retry" | "handler" | "bypass" | "unreachable" => assert!(
                matches!(result, Err(IrError::UnavailableResult(..))),
                "{mode}"
            ),
            _ => assert_eq!(result, Err(IrError::InvalidCompletion(1)), "{mode}"),
        }
    }
}

#[test]
fn region_shares_the_normal_departure_check_for_deferred_reads() {
    for n in [8usize, 9, 64] {
        for reverse in [false, true] {
            for compact in [false, true] {
                for mode in ["unused", "immediate", "deferred"] {
                    let mut b = FunctionBuilder::new(key("m.ts", "reads"));
                    let mut at = b.entry();
                    let count = if compact { 1 } else { n };
                    let mut blocks: Vec<_> = (0..=count).map(|_| b.block()).collect();
                    if reverse {
                        blocks.reverse();
                    }
                    let unwind = blocks.pop().unwrap();
                    let mut marks = Vec::new();
                    let mut results = Vec::new();
                    for i in 0..n {
                        let dst = b.temp();
                        b.push(
                            at,
                            Instr::Await {
                                dst,
                                src: Operand::This,
                            },
                        );
                        results.push(local(dst));
                        if compact {
                            marks.push(index_u32(i * if mode == "immediate" { 2 } else { 1 }));
                        } else {
                            let normal = blocks.pop().unwrap();
                            b.terminate(at, Terminator::Completion { normal, unwind });
                            at = normal;
                        }
                        if mode == "immediate" {
                            let copy = b.temp();
                            b.push(
                                at,
                                Instr::Assign {
                                    dst: copy,
                                    src: local(dst),
                                },
                            );
                        }
                    }
                    if compact {
                        let normal = blocks.pop().unwrap();
                        b.terminate(
                            at,
                            Terminator::Region {
                                marks,
                                normal,
                                unwind,
                            },
                        );
                        at = normal;
                    }
                    if mode == "deferred" {
                        let dst = b.temp();
                        b.push(
                            at,
                            Instr::Alloc {
                                dst,
                                kind: AllocKind::Array(results),
                            },
                        );
                    }
                    b.terminate(at, Terminator::Return(None));
                    b.terminate(unwind, Terminator::Throw(Operand::This));
                    completion::VISITS.with(|v| v.set(0));
                    b.finish().unwrap();
                    let visits = completion::VISITS.with(|v| v.get());
                    let expected = match (mode, compact) {
                        ("immediate", false) => n,
                        ("deferred", false) => n * (n + 1) / 2,
                        ("deferred", true) => 1,
                        _ => 0,
                    };
                    assert_eq!(visits, expected);
                    eprintln!(
                        "n={n} reverse={reverse} compact={compact} mode={mode} predecessor_visits={visits}"
                    );
                }
            }
        }
    }
}

/// One instruction of each kind, for the fallible-mark tests. Results go
/// into fresh temporaries; the final `Return` reads none of them.
fn fallible_kind(b: &mut FunctionBuilder, kind: &str) -> (Instr, Option<LocalId>) {
    let dst = b.temp();
    let instr = match kind {
        "call" => Instr::Call {
            dst,
            callee: import("./f", "f", &[]),
            args: vec![],
            site: site(&key("m.ts", "marks"), SiteKind::Call, "f", 0),
        },
        "await" => Instr::Await {
            dst,
            src: Operand::This,
        },
        "read" => Instr::FieldRead {
            dst,
            obj: Operand::This,
            field: Field::new("flag"),
        },
        "write" => Instr::FieldWrite {
            obj: Operand::This,
            field: Field::new("name"),
            val: Operand::Const(ConstValue::Undefined),
        },
        "unsupported" => Instr::Unsupported {
            dst: Some(dst),
            reason: UnsupportedReason::ComputedRead,
            operands: vec![Operand::This],
        },
        "unsupported-void" => Instr::Unsupported {
            dst: None,
            reason: UnsupportedReason::Expression,
            operands: vec![Operand::This],
        },
        "assign" => Instr::Assign {
            dst,
            src: Operand::This,
        },
        "alloc" => Instr::Alloc {
            dst,
            kind: AllocKind::Object,
        },
        "is_nullish" => Instr::IsNullish {
            dst,
            src: Operand::This,
        },
        _ => unreachable!("{kind}"),
    };
    let defined = instr.dst();
    if defined.is_none() {
        // Keep the temporary defined exactly once.
        b.push(
            b.entry(),
            Instr::Assign {
                dst,
                src: Operand::This,
            },
        );
    }
    (instr, defined)
}

#[test]
fn ir_region_marks_fallible() {
    let kinds = [
        ("call", true),
        ("await", true),
        ("read", true),
        ("write", true),
        ("unsupported", true),
        ("unsupported-void", true),
        ("assign", false),
        ("alloc", false),
        // A nullish test runs no user code, so it is never a failure point.
        ("is_nullish", false),
    ];
    for (kind, fallible) in kinds {
        for terminator in ["region", "completion"] {
            let mut b = FunctionBuilder::new(key("m.ts", "marks"));
            let entry = b.entry();
            let owner = b.block();
            let normal = b.block();
            let unwind = b.block();
            b.terminate(entry, Terminator::Goto(owner));
            let (instr, dst) = fallible_kind(&mut b, kind);
            assert_eq!(instr.fallible(), fallible, "{kind}");
            b.push(owner, instr);
            let term = if terminator == "region" {
                Terminator::Region {
                    marks: vec![0],
                    normal,
                    unwind,
                }
            } else {
                Terminator::Completion { normal, unwind }
            };
            b.terminate(owner, term);
            // Normal completion may read the result; the handler may not.
            b.terminate(normal, Terminator::Return(dst.map(Operand::Local)));
            b.terminate(unwind, Terminator::Return(None));
            let result = b.finish();
            if fallible {
                let f = result.unwrap_or_else(|e| panic!("{kind} {terminator}: {e}"));
                assert!(f.block(owner).unwrap().completes(0), "{kind} {terminator}");
            } else {
                assert_eq!(
                    result,
                    Err(IrError::InvalidCompletion(owner.0)),
                    "{kind} {terminator}"
                );
            }
        }
    }
}

#[test]
fn ir_fallible_result_is_unavailable_on_unwind() {
    for kind in ["read", "unsupported"] {
        let mut b = FunctionBuilder::new(key("m.ts", "unwind"));
        let entry = b.entry();
        let normal = b.block();
        let unwind = b.block();
        let (instr, dst) = fallible_kind(&mut b, kind);
        let dst = dst.unwrap();
        b.push(entry, instr);
        b.terminate(
            entry,
            Terminator::Region {
                marks: vec![0],
                normal,
                unwind,
            },
        );
        b.terminate(normal, Terminator::Return(None));
        // The handler reads a result its failed instruction never produced.
        b.terminate(unwind, Terminator::Return(Some(Operand::Local(dst))));
        assert!(
            matches!(b.finish(), Err(IrError::UnavailableResult(d, _)) if d == dst.0),
            "{kind}"
        );
    }
}

#[test]
fn ir_is_nullish_print() {
    let mut b = FunctionBuilder::new(key("m.ts", "test"));
    let entry = b.entry();
    let a = b.temp();
    let dst = b.temp();
    b.push(
        entry,
        Instr::IsNullish {
            dst: a,
            src: Operand::Const(ConstValue::Null),
        },
    );
    b.push(entry, Instr::IsNullish { dst, src: local(a) });
    b.terminate(entry, Terminator::Return(Some(local(dst))));
    let text = b.finish().unwrap().to_text();
    assert!(
        text.contains("  %t0 = is_nullish null\n  %t1 = is_nullish %t0\n"),
        "{text}"
    );
}

#[test]
fn ir_is_nullish_validate() {
    for mode in 0..3 {
        let mut b = FunctionBuilder::new(key("m.ts", "test"));
        let src = local(b.param("p"));
        let dst = b.temp();
        let entry = b.entry();
        b.push(entry, Instr::IsNullish { dst, src });
        if mode == 0 {
            b.terminate(entry, Terminator::Return(Some(local(dst))));
            assert_eq!(b.finish().unwrap().coverage(), FunctionCoverage::Complete);
            continue;
        }
        let normal = b.block();
        let unwind = b.block();
        b.terminate(
            entry,
            if mode == 1 {
                Terminator::Completion { normal, unwind }
            } else {
                Terminator::Region {
                    marks: vec![0],
                    normal,
                    unwind,
                }
            },
        );
        b.terminate(normal, Terminator::Return(Some(local(dst))));
        b.terminate(unwind, Terminator::Return(None));
        assert_eq!(b.finish(), Err(IrError::InvalidCompletion(0)));
    }
}

#[test]
fn ir_is_nullish_dst_reads() {
    let mut b = FunctionBuilder::new(key("m.ts", "test"));
    let dst = b.temp();
    let entry = b.entry();
    let instr = Instr::IsNullish {
        dst,
        src: local(LocalId(9)),
    };
    assert_eq!(instr.dst(), Some(dst));
    b.push(entry, instr);
    b.terminate(entry, Terminator::Return(None));
    assert_eq!(b.finish(), Err(IrError::NoSuchLocal(9)));
}

fn cleanup_case(mode: &str) -> Result<FunctionIr, IrError> {
    let mut b = FunctionBuilder::new(key("m.ts", "f"));
    let start = b.entry();
    let body = b.block();
    let resume = b.block();
    let other = b.block();
    let f = b.finalizer(body, [body]);
    let mut value = None;
    if matches!(mode, "payload" | "late") {
        let dst = b.temp();
        b.push(
            if mode == "late" { body } else { start },
            Instr::Assign {
                dst,
                src: Operand::This,
            },
        );
        value = Some(local(dst));
    }
    b.enter_finally(start, f, PendingKind::Return, resume);
    b.terminate(
        resume,
        if mode == "kind" {
            Terminator::Throw(Operand::This)
        } else {
            Terminator::Return(value)
        },
    );
    if mode == "recursive" {
        b.enter_finally(body, f, PendingKind::Return, other);
    } else {
        b.exit_finally(body, f);
    }
    match mode {
        "pred" => b.terminate(other, Terminator::Goto(resume)),
        "shared" => b.enter_finally(other, f, PendingKind::Return, resume),
        "outside" => b.exit_finally(other, f),
        "into" => b.terminate(other, Terminator::Goto(body)),
        _ => b.terminate(other, Terminator::Return(None)),
    };
    b.finish()
}

macro_rules! rejected {
    ($test:ident,$mode:literal,$err:expr) => {
        #[test]
        fn $test() {
            cleanup_case("ok").unwrap();
            assert_eq!(cleanup_case($mode), Err($err));
        }
    };
}
rejected!(
    finally_validator_second_predecessor,
    "pred",
    IrError::ResumePredecessor(2)
);
rejected!(finally_validator_shared, "shared", IrError::SharedResume(2));
rejected!(finally_validator_exit, "outside", IrError::InvalidExit(3));
rejected!(
    finally_validator_recursive,
    "recursive",
    IrError::RecursiveFinalizer(0)
);
rejected!(
    finally_validator_entry,
    "into",
    IrError::InvalidBodyEdge(3, 1)
);
rejected!(finally_validator_kind, "kind", IrError::ResumeKind(2));
#[test]
fn finally_validator_payload() {
    cleanup_case("payload").unwrap();
    assert_eq!(cleanup_case("late"), Err(IrError::UnavailablePayload(0, 0)));
}
#[test]
fn finally_printer_table_and_terms() {
    assert_eq!(
        cleanup_case("ok").unwrap().to_string(),
        concat!(
            "fn m.ts::f [d=0] () complete\n",
            "finally f0 entry bb1 body [bb1]\n",
            "bb0:\n  enter finally f0 return resume bb2\n",
            "bb1:\n  exit finally f0\n",
            "bb2:\n  return\n",
            "bb3:\n  return\n"
        )
    );
}

#[test]
fn finally_validator_raw_caches() {
    for bad in [0, 1, 2] {
        let mut b = FunctionBuilder::new(key("m.ts", "f"));
        let body = b.block();
        let resume = b.block();
        let f = b.finalizer(body, [body]);
        b.terminate(
            b.entry(),
            Terminator::EnterFinally {
                finalizer: f,
                kind: PendingKind::Return,
                resume,
                entry: if bad == 1 { resume } else { body },
            },
        );
        b.terminate(
            body,
            Terminator::ExitFinally {
                finalizer: f,
                resumes: vec![if bad == 2 { body } else { resume }].into(),
            },
        );
        b.terminate(resume, Terminator::Return(None));
        let result = b.finish();
        match bad {
            0 => assert_eq!(result.unwrap(), cleanup_without_dead_block()),
            1 => assert_eq!(result, Err(IrError::FinalizerCache(0))),
            _ => assert_eq!(result, Err(IrError::FinalizerCache(1))),
        }
    }
}

fn cleanup_without_dead_block() -> FunctionIr {
    let mut b = FunctionBuilder::new(key("m.ts", "f"));
    let body = b.block();
    let resume = b.block();
    let f = b.finalizer(body, [body]);
    b.enter_finally(b.entry(), f, PendingKind::Return, resume)
        .exit_finally(body, f)
        .terminate(resume, Terminator::Return(None));
    b.finish().unwrap()
}

#[test]
fn finally_validator_correlated_completion() {
    for bad in [false, true] {
        let mut b = FunctionBuilder::new(key("m.ts", "f"));
        let start = b.entry();
        let normal = b.block();
        let unwind = b.block();
        let body = b.block();
        let ok = b.block();
        let fail = b.block();
        let f = b.finalizer(body, [body]);
        let dst = b.temp();
        b.push(
            start,
            Instr::Await {
                dst,
                src: Operand::This,
            },
        )
        .terminate(start, Terminator::Completion { normal, unwind });
        b.enter_finally(normal, f, PendingKind::Return, ok)
            .enter_finally(unwind, f, PendingKind::Throw, fail)
            .exit_finally(body, f);
        b.terminate(ok, Terminator::Return(Some(local(dst))));
        b.terminate(
            fail,
            Terminator::Throw(if bad { local(dst) } else { Operand::This }),
        );
        if bad {
            assert_eq!(
                b.finish(),
                Err(IrError::UnavailablePayload(dst.0, unwind.0))
            )
        } else {
            let ir = b.finish().unwrap();
            assert_eq!(
                ir.block(body).unwrap().terminator().successors(),
                [ok, fail]
            );
        }
    }
}

#[test]
fn finally_validator_body_completion_read() {
    for bad in [false, true] {
        let mut b = FunctionBuilder::new(key("m.ts", "f"));
        let start = b.entry();
        let normal = b.block();
        let unwind = b.block();
        let body = b.block();
        let ok = b.block();
        let fail = b.block();
        let f = b.finalizer(body, [body]);
        let dst = b.temp();
        let read = b.temp();
        b.push(
            start,
            Instr::Await {
                dst,
                src: Operand::This,
            },
        )
        .terminate(start, Terminator::Completion { normal, unwind });
        b.enter_finally(normal, f, PendingKind::Return, ok)
            .enter_finally(unwind, f, PendingKind::Throw, fail);
        b.push(
            if bad { body } else { normal },
            Instr::Assign {
                dst: read,
                src: local(dst),
            },
        );
        b.exit_finally(body, f)
            .terminate(ok, Terminator::Return(None))
            .terminate(fail, Terminator::Throw(Operand::This));
        if bad {
            assert_eq!(b.finish(), Err(IrError::UnavailableResult(dst.0, body.0)))
        } else {
            b.finish().unwrap();
        }
    }
}

#[test]
fn finally_validator_nesting_cycle() {
    let mut b = FunctionBuilder::new(key("m.ts", "f"));
    let a = b.block();
    let ar = b.block();
    let c = b.block();
    let cr = b.block();
    let f = b.finalizer(a, [a, ar]);
    let g = b.finalizer(c, [c, cr]);
    b.terminate(b.entry(), Terminator::Return(None));
    b.enter_finally(a, g, PendingKind::Return, ar)
        .enter_finally(c, f, PendingKind::Return, cr);
    b.terminate(ar, Terminator::Return(None))
        .terminate(cr, Terminator::Return(None));
    assert_eq!(b.finish(), Err(IrError::RecursiveFinalizer(0)));
    cleanup_without_dead_block();
}

#[test]
fn finally_validator_forward_cycle() {
    for repeat in [false, true] {
        let mut b = FunctionBuilder::new(key("m.ts", "f"));
        let first = b.block();
        let second = b.block();
        let forward = b.block();
        let end = b.block();
        let f = b.finalizer(first, [first]);
        let g = if repeat {
            f
        } else {
            b.finalizer(second, [second])
        };
        b.enter_finally(b.entry(), f, PendingKind::Return, forward)
            .exit_finally(first, f);
        b.enter_finally(forward, g, PendingKind::Return, end)
            .terminate(end, Terminator::Return(None));
        if repeat {
            b.terminate(second, Terminator::Return(None));
            assert_eq!(b.finish(), Err(IrError::RecursiveFinalizer(0)));
        } else {
            b.exit_finally(second, g);
            b.finish().unwrap();
        }
    }
}

fn iterator_close() -> Instr {
    Instr::Unsupported {
        dst: None,
        reason: UnsupportedReason::Iteration,
        operands: vec![Operand::This],
    }
}

// Entry 0, body 1, resume 2, continuation 3, handler 4. The handler
// also has a protected predecessor when the enter is split off into 5.
fn chain_case(mode: &str) -> Result<FunctionIr, IrError> {
    use PendingKind::{Return, Throw};
    let mut b = FunctionBuilder::new(key("m.ts", "f"));
    let start = b.entry();
    let body = b.block();
    let resume = b.block();
    let next = b.block();
    let handler = b.block();
    let f = if mode == "owner" {
        b.finalizer(body, [body, next])
    } else {
        b.finalizer(body, [body])
    };
    let t = b.temp();
    let slot = b.local("#exception");
    let copy = Instr::Assign {
        dst: slot,
        src: local(t),
    };
    let ret = Terminator::Return(Some(local(t)));
    let throw = Terminator::Throw(local(t));
    let close = iterator_close();
    b.push(
        if matches!(mode, "late" | "copy_late") {
            body
        } else {
            start
        },
        Instr::Assign {
            dst: t,
            src: Operand::This,
        },
    );
    b.exit_finally(body, f);
    let mut kind = Return;
    let mut enter = start;
    let mut end = ret.clone();
    let mut landing = Terminator::Return(None);
    let term = match mode {
        "marked" | "late" | "same" | "second" | "completion" => {
            b.push(resume, close);
            if mode == "second" {
                landing = Terminator::Goto(next);
            }
            if mode == "completion" {
                Terminator::Completion {
                    normal: next,
                    unwind: handler,
                }
            } else {
                Terminator::Region {
                    marks: vec![0],
                    normal: next,
                    unwind: if mode == "same" { next } else { handler },
                }
            }
        }
        "rethrow" | "wrong_return" | "wrong_throw" => {
            b.push(resume, close);
            if mode != "wrong_return" {
                kind = Throw;
            }
            if mode == "wrong_throw" {
                ret.clone()
            } else {
                throw
            }
        }
        "dst" | "zero" | "two" | "reason" | "control_flow" => {
            b.push(
                resume,
                Instr::Unsupported {
                    dst: (mode == "dst").then_some(slot),
                    reason: match mode {
                        "reason" => UnsupportedReason::Expression,
                        "control_flow" => UnsupportedReason::ControlFlow,
                        _ => UnsupportedReason::Iteration,
                    },
                    operands: vec![
                        Operand::This;
                        match mode {
                            "zero" => 0,
                            "two" => 2,
                            _ => 1,
                        }
                    ],
                },
            );
            ret
        }
        "call" | "owner" | "cycle" | "goto" | "backedge" => {
            if mode == "call" {
                b.push(
                    next,
                    Instr::Call {
                        dst: slot,
                        callee: import("./f", "f", &[]),
                        args: vec![],
                        site: site(&key("m.ts", "f"), SiteKind::Call, "f", 0),
                    },
                );
            } else {
                b.push(next, close);
            }
            if mode == "backedge" {
                let back = b.block();
                end = Terminator::Goto(back);
                b.terminate(back, Terminator::Goto(next));
                landing = Terminator::Goto(next);
            }
            if mode == "cycle" {
                end = Terminator::Goto(next);
            }
            Terminator::Goto(next)
        }
        "copy" | "copy_late" | "bare" | "return_copy" | "temp" | "source" | "early" | "double"
        | "constant" | "mutable" | "private" | "entry" | "zero_target" => {
            if mode != "return_copy" {
                kind = Throw;
            }
            enter = b.block();
            b.push(start, close.clone()).terminate(
                start,
                Terminator::Region {
                    marks: vec![u32::from(mode != "copy_late")],
                    normal: enter,
                    unwind: handler,
                },
            );
            if matches!(mode, "copy" | "copy_late") {
                b.push(resume, close.clone());
            }
            let dst = match mode {
                "temp" => b.temp(),
                "source" => b.local("e"),
                _ => slot,
            };
            let src = match mode {
                "constant" => Operand::Const(ConstValue::Null),
                "mutable" => local(slot),
                _ => local(t),
            };
            b.push(resume, Instr::Assign { dst, src });
            if mode == "early" {
                b.push(resume, close);
            }
            if mode == "double" {
                b.push(resume, copy);
            }
            Terminator::Goto(match mode {
                "private" => {
                    let other = b.block();
                    b.enter_finally(other, f, Return, next);
                    next
                }
                "entry" => body,
                "zero_target" => start,
                _ => handler,
            })
        }
        _ => panic!("unknown chain case {mode}"),
    };
    b.enter_finally(enter, f, kind, resume)
        .terminate(resume, term)
        .terminate(next, end)
        .terminate(handler, landing);
    b.finish()
}

#[test]
fn finally_chain_return_close() {
    chain_case("marked").unwrap();
    chain_case("goto").unwrap();
    assert_eq!(chain_case("late"), Err(IrError::UnavailablePayload(0, 0)));
}

#[test]
fn finally_chain_throw_close_rethrow() {
    chain_case("rethrow").unwrap();
}

#[test]
fn finally_chain_throw_handler_copy() {
    chain_case("copy").unwrap();
    assert_eq!(
        chain_case("copy_late"),
        Err(IrError::UnavailablePayload(0, 5))
    );
}

#[test]
fn finally_chain_throw_copy_only() {
    chain_case("bare").unwrap();
}

macro_rules! chain_rejected {
    ($name:ident, $error:expr, $($case:literal),+) => {
        #[test]
        fn $name() {
            $(assert_eq!(chain_case($case), Err($error), "{}", $case);)+
        }
    };
}

chain_rejected!(finally_chain_close_dst, IrError::ResumeKind(2), "dst");
chain_rejected!(
    finally_chain_close_operands,
    IrError::ResumeKind(2),
    "zero",
    "two"
);
chain_rejected!(
    finally_chain_close_reason,
    IrError::ResumeKind(2),
    "reason",
    "control_flow"
);
chain_rejected!(finally_chain_call, IrError::ResumeKind(3), "call");
chain_rejected!(
    finally_chain_copy_in_return,
    IrError::ResumeKind(2),
    "return_copy"
);
chain_rejected!(finally_chain_copy_temp_dst, IrError::ResumeKind(2), "temp");
chain_rejected!(
    finally_chain_copy_source_dst,
    IrError::ResumeKind(2),
    "source"
);
chain_rejected!(
    finally_chain_copy_not_last,
    IrError::ResumeKind(2),
    "early",
    "double"
);
chain_rejected!(
    finally_chain_copy_const_src,
    IrError::ResumeKind(2),
    "constant"
);
chain_rejected!(
    finally_chain_copy_source_src,
    IrError::UnavailablePayload(1, 5),
    "mutable"
);
chain_rejected!(
    finally_chain_copy_targets,
    IrError::ResumeKind(2),
    "private",
    "entry",
    "zero_target"
);
chain_rejected!(
    finally_chain_second_predecessor,
    IrError::ResumePredecessor(3),
    "second"
);
chain_rejected!(
    finally_chain_other_owner,
    IrError::InvalidBodyEdge(2, 3),
    "owner"
);
chain_rejected!(finally_chain_cycle, IrError::ResumeKind(3), "cycle");
chain_rejected!(
    finally_chain_kind_mismatch,
    IrError::ResumeKind(2),
    "wrong_return",
    "wrong_throw"
);
chain_rejected!(
    finally_chain_completion,
    IrError::ResumeKind(2),
    "completion"
);

#[test]
fn finally_chain_region_same_edges() {
    // The public builder checks completion shape before finalizer structure.
    assert_eq!(chain_case("same"), Err(IrError::InvalidCompletion(2)));
    let mut ir = chain_case("marked").unwrap();
    let results = completion::Results::collect(&ir.blocks).unwrap();
    let Terminator::Region { normal, unwind, .. } = &mut ir.blocks[2].term else {
        unreachable!()
    };
    *unwind = *normal;
    assert_eq!(
        finally::validate(&ir.finalizers, &mut ir.blocks, &[], &ir.locals, results),
        Err(IrError::ResumePredecessor(3))
    );
}

fn chain_forward(cycle: bool) -> Result<FunctionIr, IrError> {
    let mut b = FunctionBuilder::new(key("m.ts", "f"));
    let start = b.entry();
    let a = b.block();
    let z = b.block();
    let first = b.block();
    let second = b.block();
    let f = b.finalizer(a, [a]);
    let g = b.finalizer(z, [z]);
    let t = b.temp();
    b.push(
        b.entry(),
        Instr::Assign {
            dst: t,
            src: Operand::This,
        },
    )
    .enter_finally(start, f, PendingKind::Return, first)
    .exit_finally(a, f)
    .exit_finally(z, g);
    let mut at = first;
    let mut end = second;
    if cycle {
        at = b.block();
        let back = b.block();
        end = b.block();
        b.terminate(first, Terminator::Goto(at))
            .terminate(second, Terminator::Goto(back))
            .push(back, iterator_close())
            .enter_finally(back, f, PendingKind::Return, end);
    }
    b.push(at, iterator_close())
        .enter_finally(at, g, PendingKind::Return, second)
        .terminate(end, Terminator::Return(Some(local(t))));
    b.finish()
}

#[test]
fn finally_chain_forward_through_close() {
    chain_forward(false).unwrap();
}

#[test]
fn finally_chain_forward_cycle() {
    assert_eq!(chain_forward(true), Err(IrError::RecursiveFinalizer(0)));
}

#[test]
fn finally_chain_untrusted_exit_cache() {
    let mut b = FunctionBuilder::new(key("m.ts", "f"));
    let body = b.block();
    let resume = b.block();
    let f = b.finalizer(body, [body]);
    b.enter_finally(b.entry(), f, PendingKind::Return, resume)
        .terminate(
            body,
            Terminator::ExitFinally {
                finalizer: f,
                resumes: vec![BlockId(u32::MAX)].into(),
            },
        )
        .terminate(resume, Terminator::Return(None));
    assert_eq!(b.finish(), Err(IrError::FinalizerCache(1)));
}

chain_rejected!(
    finally_chain_backedge_and_predecessor,
    IrError::ResumeKind(3),
    "backedge"
);

#[test]
fn finally_chain_owner_escape() {
    // An ordinary edge may leave the outer body. A chain may not.
    let mut b = FunctionBuilder::new(key("m.ts", "f"));
    let outer = b.block();
    let inner = b.block();
    let resume = b.block();
    let outside = b.block();
    let done = b.block();
    let normal = b.block();
    let f = b.finalizer(outer, [outer, resume]);
    let g = b.finalizer(inner, [inner]);
    b.enter_finally(b.entry(), f, PendingKind::Normal, done)
        .enter_finally(outer, g, PendingKind::Return, resume)
        .exit_finally(inner, g)
        .terminate(resume, Terminator::Goto(outside))
        .terminate(outside, Terminator::Return(None))
        .terminate(done, Terminator::Goto(normal))
        .terminate(normal, Terminator::Return(None));
    assert_eq!(b.finish(), Err(IrError::InvalidBodyEdge(3, 4)));
}
