//! Value numbering tests on hand-built IR (IMPLEMENTATION_PLAN.md §10 A5). Every negative
//! test has a positive twin that differs in exactly the step under test, so a check that
//! passed vacuously would fail one side. Expected render text is written by hand from the
//! rules in `render.rs` and `mod.rs`, not pasted from output.

use veryn_core::id::{RepoPath, SemanticKey, SiteKey, SiteKind};
use veryn_core::ir::{
    AllocKind, BlockId, Callee, ConstValue, Field, FunctionBuilder, FunctionCoverage, FunctionIr,
    Instr, InstrRef, LocalId, OpaqueReason, Operand, Point, Terminator, UnsupportedReason,
};

use super::*;

/// Imports are `NoEffect` (stand-ins for policy guards and pure loaders); every other call
/// is opaque.
fn imports_transparent(callee: &Callee, _site: &SiteKey) -> CallEffect {
    match callee {
        Callee::Import { .. } => CallEffect::NoEffect,
        _ => CallEffect::Opaque,
    }
}

fn vn(function: &FunctionIr) -> ValueNumbering {
    number(function, &imports_transparent, Limits::default()).unwrap()
}

fn l(local: LocalId) -> Operand {
    Operand::Local(local)
}

fn field(name: &str) -> Field {
    Field::new(name)
}

/// A small builder over [`FunctionBuilder`] for terse test programs.
struct F {
    b: FunctionBuilder,
    key: SemanticKey,
    sites: u32,
}

impl F {
    fn new(symbol: &str) -> Self {
        let key = SemanticKey::new(RepoPath::new("src/t.ts").unwrap(), symbol, 0).unwrap();
        Self {
            b: FunctionBuilder::new(key.clone()),
            key,
            sites: 0,
        }
    }

    fn site(&mut self, hint: &str) -> SiteKey {
        self.sites += 1;
        SiteKey::new(self.key.clone(), SiteKind::Call, hint, self.sites - 1)
    }

    /// `dst = import("./m").name(args)`: `NoEffect` under [`imports_transparent`].
    fn import_call(&mut self, bb: BlockId, dst: LocalId, name: &str, args: Vec<Operand>) {
        let site = self.site(name);
        self.b.push(
            bb,
            Instr::Call {
                dst,
                callee: Callee::Import {
                    specifier: "./m".to_owned(),
                    imported_name: name.to_owned(),
                    member_path: Vec::new(),
                },
                args,
                site,
            },
        );
    }

    /// `dst = name(args)` on an unresolved global: always opaque.
    fn opaque_call(&mut self, bb: BlockId, dst: LocalId, name: &str, args: Vec<Operand>) {
        let site = self.site(name);
        self.b.push(
            bb,
            Instr::Call {
                dst,
                callee: Callee::Opaque {
                    reason: OpaqueReason::UnresolvedGlobal,
                    name: name.to_owned(),
                    receiver: None,
                },
                args,
                site,
            },
        );
    }

    fn assign(&mut self, bb: BlockId, dst: LocalId, src: Operand) {
        self.b.push(bb, Instr::Assign { dst, src });
    }

    fn read(&mut self, bb: BlockId, dst: LocalId, obj: LocalId, name: &str) {
        self.b.push(
            bb,
            Instr::FieldRead {
                dst,
                obj: l(obj),
                field: field(name),
            },
        );
    }

    fn write(&mut self, bb: BlockId, obj: LocalId, name: &str, val: Operand) {
        self.b.push(
            bb,
            Instr::FieldWrite {
                obj: l(obj),
                field: field(name),
                val,
            },
        );
    }

    fn finish(self) -> FunctionIr {
        self.b.finish().unwrap()
    }
}

/// The value a local holds when the block's terminator reads it.
fn at_term(vn: &ValueNumbering, block: BlockId, local: LocalId) -> ValueId {
    vn.read(Point::Terminator(block), local).unwrap()
}

/// The value bound by an instruction.
fn def(vn: &ValueNumbering, block: BlockId, index: u32) -> ValueId {
    vn.instr(InstrRef { block, index }).unwrap().def.unwrap()
}

// ---------------------------------------------------------------------------------------
// Copies, reassignment, phis
// ---------------------------------------------------------------------------------------

#[test]
fn reassignment_gives_a_new_value_and_a_new_label() {
    let mut f = F::new("reassign");
    let a = f.b.param("a");
    let ws = f.b.local("ws");
    let first = f.b.local("first");
    let bb0 = f.b.entry();
    f.import_call(bb0, ws, "load", vec![l(a)]);
    f.assign(bb0, first, l(ws));
    f.import_call(bb0, ws, "load", vec![l(a)]);
    let both = f.b.local("both");
    f.b.push(
        bb0,
        Instr::Alloc {
            dst: both,
            kind: AllocKind::Array(vec![l(first), l(ws)]),
        },
    );
    f.b.terminate(bb0, Terminator::Return(Some(l(both))));
    let function = f.finish();
    let vn = vn(&function);
    let old = def(&vn, bb0, 0);
    let new = def(&vn, bb0, 2);
    assert_ne!(old, new);
    assert_eq!(vn.label(old), "ws#0");
    assert_eq!(vn.label(new), "ws#1");
    assert!(matches!(vn.value_key(new), Some(ValueKey::Def(_))));
    // `first` still holds the old value after ws is reassigned.
    let at = Point::Instr(InstrRef {
        block: bb0,
        index: 3,
    });
    assert_eq!(vn.read(at, first), Some(old));
    assert_eq!(vn.read(at, ws), Some(new));
}

#[test]
fn a_copy_is_the_same_value_and_a_fresh_definition_is_not() {
    for copy in [true, false] {
        let mut f = F::new("copy");
        let a = f.b.param("a");
        let ws = f.b.local("ws");
        let w2 = f.b.local("w2");
        let bb0 = f.b.entry();
        f.import_call(bb0, ws, "load", vec![l(a)]);
        if copy {
            f.assign(bb0, w2, l(ws));
        } else {
            f.import_call(bb0, w2, "load", vec![l(a)]);
        }
        f.b.terminate(bb0, Terminator::Return(Some(l(w2))));
        let function = f.finish();
        let vn = vn(&function);
        let same = at_term(&vn, bb0, w2) == def(&vn, bb0, 0);
        assert_eq!(same, copy, "copy={copy}");
        if copy {
            // Labels follow the value, not the variable.
            assert_eq!(vn.label(at_term(&vn, bb0, w2)), "ws#0");
            assert_eq!(
                vn.def_label(InstrRef {
                    block: bb0,
                    index: 1
                }),
                Some("w2#0")
            );
        }
    }
}

/// `if c { x = ws } else { x = <ws|other> }; return x`.
fn diamond(else_same: bool) -> (FunctionIr, LocalId, LocalId, BlockId) {
    let mut f = F::new("diamond");
    let c = f.b.param("c");
    let ws = f.b.param("ws");
    let other = f.b.param("other");
    let x = f.b.local("x");
    let bb0 = f.b.entry();
    let then_ = f.b.block();
    let else_ = f.b.block();
    let join = f.b.block();
    f.b.terminate(
        bb0,
        Terminator::Branch {
            cond: l(c),
            then_,
            else_,
        },
    );
    f.assign(then_, x, l(ws));
    f.assign(else_, x, l(if else_same { ws } else { other }));
    f.b.terminate(then_, Terminator::Goto(join));
    f.b.terminate(else_, Terminator::Goto(join));
    f.b.terminate(join, Terminator::Return(Some(l(x))));
    (f.finish(), x, ws, join)
}

#[test]
fn both_branches_assigning_the_same_value_need_no_phi() {
    let (function, x, ws, join) = diamond(true);
    let vn = vn(&function);
    assert!(vn.block(join).unwrap().phis.is_empty());
    assert_eq!(at_term(&vn, join, x), vn.param(1).unwrap());
    assert_eq!(
        vn.read(Point::Terminator(join), ws),
        None,
        "ws is not read there"
    );
}

#[test]
fn one_branch_assigning_another_value_gives_a_fresh_phi() {
    let (function, x, _, join) = diamond(false);
    let vn = vn(&function);
    let ws_value = vn.param(1).unwrap();
    let other_value = vn.param(2).unwrap();
    let merged = at_term(&vn, join, x);
    assert_ne!(merged, ws_value);
    assert_ne!(merged, other_value);
    assert_eq!(vn.value_key(merged), Some(&ValueKey::Phi(join, x)));
    let phis = &vn.block(join).unwrap().phis;
    assert_eq!(phis.len(), 1);
    assert_eq!(phis[0].value, merged);
    assert_eq!(
        phis[0]
            .inputs
            .iter()
            .map(|input| input.value)
            .collect::<Vec<_>>(),
        vec![ws_value, other_value],
        "inputs in predecessor RPO order: then before else"
    );
    assert_eq!(vn.label(merged), "phi(x)@b3");
}

#[test]
fn a_local_read_after_a_one_sided_definition_merges_with_undef() {
    // `if c { y = a }; return y`: on the else path y was never defined.
    let mut f = F::new("undef");
    let c = f.b.param("c");
    let a = f.b.param("a");
    let y = f.b.local("y");
    let bb0 = f.b.entry();
    let then_ = f.b.block();
    let join = f.b.block();
    f.b.terminate(
        bb0,
        Terminator::Branch {
            cond: l(c),
            then_,
            else_: join,
        },
    );
    f.assign(then_, y, l(a));
    f.b.terminate(then_, Terminator::Goto(join));
    f.b.terminate(join, Terminator::Return(Some(l(y))));
    let function = f.finish();
    let vn = vn(&function);
    let merged = at_term(&vn, join, y);
    assert_eq!(vn.value_key(merged), Some(&ValueKey::Phi(join, y)));
    let inputs: Vec<_> = vn.block(join).unwrap().phis[0]
        .inputs
        .iter()
        .map(|input| vn.value_key(input.value).cloned().unwrap())
        .collect();
    // Predecessors in RPO: bb0 (b0) before then_ (b1).
    assert_eq!(inputs, vec![ValueKey::Undef(y), ValueKey::Param(1)]);
}

// ---------------------------------------------------------------------------------------
// Proj epochs and hash-consing
// ---------------------------------------------------------------------------------------

#[test]
fn a_field_write_bumps_only_that_field_and_projections_are_hash_consed() {
    let mut f = F::new("epochs");
    let ws = f.b.param("ws");
    let x = f.b.param("x");
    let t: Vec<LocalId> = (0..6).map(|_| f.b.temp()).collect();
    let bb0 = f.b.entry();
    f.read(bb0, t[0], ws, "f"); // 0
    f.read(bb0, t[1], ws, "g"); // 1
    f.read(bb0, t[2], ws, "f"); // 2: same epoch as 0
    f.write(bb0, ws, "f", l(x)); // 3
    f.read(bb0, t[3], ws, "f"); // 4
    f.read(bb0, t[4], ws, "g"); // 5
    f.read(bb0, t[5], ws, "f"); // 6: same epoch as 4
    f.b.terminate(bb0, Terminator::Return(None));
    let function = f.finish();
    let vn = vn(&function);
    let d = |index| def(&vn, bb0, index);
    assert_eq!(d(0), d(2), "same (v, f, epoch) is one value");
    assert_ne!(d(0), d(4), "the write bumped ws.f");
    assert_eq!(d(4), d(6));
    assert_eq!(d(1), d(5), "ws.g is untouched by a write to ws.f");
    let write = InstrRef {
        block: bb0,
        index: 3,
    };
    assert_eq!(
        vn.value_key(d(4)),
        Some(&ValueKey::Proj {
            base: vn.param(0).unwrap(),
            field: field("f"),
            epoch: Epoch::Write(write),
        })
    );
    assert_eq!(vn.label(d(0)), "ws#0.f@0");
    assert_eq!(vn.label(d(4)), "ws#0.f@b0.3");
    assert!(
        vn.instr(write)
            .unwrap()
            .field_writes
            .contains(&(vn.param(0).unwrap(), field("f")))
    );
}

#[test]
fn an_unknown_field_write_bumps_every_field_of_its_base_only() {
    let mut f = F::new("wild");
    let ws = f.b.param("ws");
    let other = f.b.param("other");
    let k = f.b.param("k");
    let t: Vec<LocalId> = (0..4).map(|_| f.b.temp()).collect();
    let bb0 = f.b.entry();
    f.read(bb0, t[0], ws, "g");
    f.read(bb0, t[1], other, "g");
    f.b.push(
        bb0,
        Instr::Unsupported {
            dst: None,
            reason: UnsupportedReason::ComputedWrite,
            operands: vec![l(ws), l(k), Operand::Const(ConstValue::Num("1".to_owned()))],
        },
    );
    f.read(bb0, t[2], ws, "g");
    f.read(bb0, t[3], other, "g");
    f.b.terminate(bb0, Terminator::Return(None));
    let function = f.finish();
    let vn = vn(&function);
    assert_ne!(def(&vn, bb0, 0), def(&vn, bb0, 3), "ws.g bumped");
    assert_eq!(def(&vn, bb0, 1), def(&vn, bb0, 4), "other.g not bumped");
    assert_eq!(vn.coverage(), FunctionCoverage::Partial);
}

#[test]
fn a_write_through_a_copy_bumps_the_original() {
    for through_copy in [true, false] {
        let mut f = F::new("alias");
        let ws = f.b.param("ws");
        let x = f.b.param("x");
        let w2 = f.b.local("w2");
        let unrelated = f.b.local("unrelated");
        let before = f.b.temp();
        let after = f.b.temp();
        let bb0 = f.b.entry();
        f.assign(bb0, w2, l(ws));
        f.b.push(
            bb0,
            Instr::Alloc {
                dst: unrelated,
                kind: AllocKind::Object,
            },
        );
        f.read(bb0, before, ws, "f");
        f.write(bb0, if through_copy { w2 } else { unrelated }, "f", l(x));
        f.read(bb0, after, ws, "f");
        f.b.terminate(bb0, Terminator::Return(None));
        let function = f.finish();
        let vn = vn(&function);
        let bumped = def(&vn, bb0, 2) != def(&vn, bb0, 4);
        assert_eq!(bumped, through_copy, "through_copy={through_copy}");
    }
}

// ---------------------------------------------------------------------------------------
// Escape and clobber
// ---------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
enum Route {
    OpaqueArg,
    StoredInField,
    ArrayElement,
    ClosureCapture,
}

/// `pre = v.f; <route escapes v, or (twin) the same step without v>; audit(); post = v.f`.
/// Returns whether `post != pre` and whether `audit` clobbered `v`.
fn escape_then_opaque(route: Route, escape: bool) -> (bool, bool) {
    let mut f = F::new("escape");
    let v = f.b.param("v");
    let holder = f.b.local("holder");
    let pre = f.b.temp();
    let post = f.b.temp();
    let r0 = f.b.temp();
    let r1 = f.b.temp();
    let bb0 = f.b.entry();
    f.read(bb0, pre, v, "f");
    let probe = Operand::Const(ConstValue::Str("probe".to_owned()));
    let payload = if escape { l(v) } else { probe };
    match route {
        Route::OpaqueArg => {
            // The twin passes v to a transparent call instead.
            if escape {
                f.opaque_call(bb0, r0, "sendSomewhere", vec![l(v)]);
            } else {
                f.import_call(bb0, r0, "guard", vec![l(v)]);
            }
        }
        Route::StoredInField => {
            f.b.push(
                bb0,
                Instr::Alloc {
                    dst: holder,
                    kind: AllocKind::Object,
                },
            );
            f.write(bb0, holder, "slot", payload);
            f.assign(bb0, r0, Operand::This);
        }
        Route::ArrayElement => {
            f.b.push(
                bb0,
                Instr::Alloc {
                    dst: holder,
                    kind: AllocKind::Array(vec![payload]),
                },
            );
            f.assign(bb0, r0, Operand::This);
        }
        Route::ClosureCapture => {
            let func =
                SemanticKey::new(RepoPath::new("src/t.ts").unwrap(), "escape::<anon>", 0).unwrap();
            f.b.push(
                bb0,
                Instr::Alloc {
                    dst: holder,
                    kind: AllocKind::Closure {
                        func,
                        captures: if escape { vec![v] } else { Vec::new() },
                    },
                },
            );
            f.assign(bb0, r0, Operand::This);
        }
    }
    let audit_index = match route {
        Route::OpaqueArg => 2,
        Route::StoredInField => 4,
        Route::ArrayElement | Route::ClosureCapture => 3,
    };
    f.opaque_call(bb0, r1, "audit", Vec::new());
    f.read(bb0, post, v, "f");
    f.b.terminate(bb0, Terminator::Return(None));
    let function = f.finish();
    let vn = vn(&function);
    let v_value = vn.param(0).unwrap();
    let audit = vn
        .instr(InstrRef {
            block: bb0,
            index: audit_index,
        })
        .unwrap();
    assert!(audit.opaque_call);
    let changed = def(&vn, bb0, 0) != def(&vn, bb0, audit_index + 1);
    (changed, audit.clobbered.contains(&v_value))
}

#[test]
fn every_escape_route_followed_by_an_opaque_call_clobbers() {
    for route in [
        Route::OpaqueArg,
        Route::StoredInField,
        Route::ArrayElement,
        Route::ClosureCapture,
    ] {
        assert_eq!(escape_then_opaque(route, true), (true, true), "{route:?}");
        // Twin: the same program shape without the escape is not clobbered.
        assert_eq!(
            escape_then_opaque(route, false),
            (false, false),
            "{route:?} twin"
        );
    }
}

#[test]
fn escape_closes_over_projections_and_phis() {
    // v escapes; a = v.f is reachable from v, so the opaque call clobbers a too.
    // if c { p = v } else { p = w }: p may be v, so p is clobbered; w is not escaped.
    // Escaping p itself (twin) escapes w as well.
    for escape_phi in [false, true] {
        let mut f = F::new("closure");
        let c = f.b.param("c");
        let v = f.b.param("v");
        let w = f.b.param("w");
        let p = f.b.local("p");
        let a = f.b.local("a");
        let t: Vec<LocalId> = (0..9).map(|_| f.b.temp()).collect();
        let bb0 = f.b.entry();
        let then_ = f.b.block();
        let else_ = f.b.block();
        let join = f.b.block();
        f.read(bb0, a, v, "f");
        f.opaque_call(bb0, t[0], "leak", vec![l(v)]);
        f.b.terminate(
            bb0,
            Terminator::Branch {
                cond: l(c),
                then_,
                else_,
            },
        );
        f.assign(then_, p, l(v));
        f.b.terminate(then_, Terminator::Goto(join));
        f.assign(else_, p, l(w));
        f.b.terminate(else_, Terminator::Goto(join));
        // join: 0 a.g, 1 p.g, 2 w.g, 3 leak(p) | guard(p), 4 audit(), 5 a.g, 6 p.g, 7 w.g
        f.read(join, t[1], a, "g");
        f.read(join, t[2], p, "g");
        f.read(join, t[3], w, "g");
        if escape_phi {
            f.opaque_call(join, t[4], "leak", vec![l(p)]);
        } else {
            f.import_call(join, t[4], "guard", vec![l(p)]);
        }
        f.opaque_call(join, t[5], "audit", Vec::new());
        f.read(join, t[6], a, "g");
        f.read(join, t[7], p, "g");
        f.read(join, t[8], w, "g");
        f.b.terminate(join, Terminator::Return(None));
        let function = f.finish();
        let vn = vn(&function);
        let d = |index| def(&vn, join, index);
        assert_ne!(d(0), d(5), "a = v.f is escaped through its base");
        assert_ne!(d(1), d(6), "the phi has an escaped input");
        assert_eq!(d(2) != d(7), escape_phi, "w escapes only when the phi does");
        let merged = vn.block(join).unwrap().phis[0].value;
        assert_eq!(vn.value_key(merged), Some(&ValueKey::Phi(join, p)));
        assert!(vn.is_escaped_at_exit(join, merged));
        assert_eq!(
            vn.is_escaped_at_exit(join, vn.param(2).unwrap()),
            escape_phi
        );
    }
}

#[test]
fn an_unsupported_result_is_fresh_escaped_and_marks_the_function_partial() {
    let mut f = F::new("unsupported");
    let o = f.b.param("o");
    let k = f.b.param("k");
    let callee = f.b.temp();
    let result = f.b.temp();
    let bb0 = f.b.entry();
    f.b.push(
        bb0,
        Instr::Unsupported {
            dst: Some(callee),
            reason: UnsupportedReason::ComputedCallee,
            operands: vec![l(o), l(k)],
        },
    );
    let site = f.site("<dynamic>");
    f.b.push(
        bb0,
        Instr::Call {
            dst: result,
            callee: Callee::Dynamic(l(callee)),
            args: vec![l(o)],
            site,
        },
    );
    f.b.terminate(bb0, Terminator::Return(Some(l(result))));
    let function = f.finish();
    let vn = vn(&function);
    let first = InstrRef {
        block: bb0,
        index: 0,
    };
    let opaque = def(&vn, bb0, 0);
    assert_eq!(vn.value_key(opaque), Some(&ValueKey::Def(first)));
    assert_ne!(opaque, vn.param(0).unwrap());
    assert_ne!(opaque, vn.param(1).unwrap());
    let effects = vn.instr(first).unwrap();
    assert!(effects.escaped.contains(&opaque));
    assert!(effects.clobbered.contains(&vn.param(0).unwrap()));
    // A dynamic callee is opaque even under a model that calls everything transparent.
    let call = InstrRef {
        block: bb0,
        index: 1,
    };
    assert!(vn.instr(call).unwrap().opaque_call);
    let all_transparent = |_: &Callee, _: &SiteKey| CallEffect::NoEffect;
    let lenient = number(&function, &all_transparent, Limits::default()).unwrap();
    assert!(lenient.instr(call).unwrap().opaque_call);
    assert_eq!(vn.coverage(), FunctionCoverage::Partial);
}

#[test]
fn an_unknown_terminator_marks_the_function_partial_and_a_return_does_not() {
    for unknown in [false, true] {
        let mut f = F::new("term");
        let a = f.b.param("a");
        let bb0 = f.b.entry();
        f.b.terminate(
            bb0,
            if unknown {
                Terminator::Unknown(UnsupportedReason::ExceptionHandling)
            } else {
                Terminator::Return(Some(l(a)))
            },
        );
        let function = f.finish();
        let expected = if unknown {
            FunctionCoverage::Partial
        } else {
            FunctionCoverage::Complete
        };
        assert_eq!(vn(&function).coverage(), expected);
    }
}

#[test]
fn await_is_a_suspension_point_and_inherits_escape() {
    let mut f = F::new("await");
    let a = f.b.param("a");
    let p = f.b.temp();
    let r = f.b.temp();
    let q = f.b.temp();
    let s = f.b.temp();
    let bb0 = f.b.entry();
    f.opaque_call(bb0, p, "fetch", vec![l(a)]);
    f.b.push(bb0, Instr::Await { dst: r, src: l(p) });
    f.import_call(bb0, q, "load", vec![l(a)]);
    f.b.push(bb0, Instr::Await { dst: s, src: l(q) });
    f.b.terminate(bb0, Terminator::Return(None));
    let function = f.finish();
    let vn = vn(&function);
    let at = |index| vn.instr(InstrRef { block: bb0, index }).unwrap();
    assert!(at(1).suspends && at(3).suspends && !at(0).suspends);
    assert!(at(1).escaped.contains(&def(&vn, bb0, 1)));
    assert!(at(3).escaped.is_empty());
    assert!(
        at(1).clobbered.contains(&def(&vn, bb0, 0)),
        "the escaped fetch result can be mutated during suspension"
    );
}

#[test]
fn a_principal_role_is_a_projection_of_a_parameter_at_entry() {
    let mut f = F::new("roles");
    let req = f.b.param("req");
    let user = f.b.temp();
    let bb0 = f.b.entry();
    f.read(bb0, user, req, "user");
    f.b.terminate(bb0, Terminator::Return(Some(l(user))));
    let function = f.finish();
    let mut vn = vn(&function);
    let read = def(&vn, bb0, 0);
    assert_eq!(vn.entry_proj(0, &field("user")), Some(read));
    let fresh = vn.entry_proj(0, &field("org")).unwrap();
    assert_ne!(fresh, read);
    assert_eq!(vn.label(fresh), "req#0.org@0");
    assert_eq!(vn.entry_proj(1, &field("user")), None);
}

// ---------------------------------------------------------------------------------------
// Loops and limits
// ---------------------------------------------------------------------------------------

/// `bb0: goto h; h: probe = o.f; branch c -> body, exit; body: x = load(x, y); o.f = y;
/// goto h; exit: ret = [x, y]; return ret`. `y` and `o` are never reassigned.
fn loop_function() -> (FunctionIr, [LocalId; 2], [BlockId; 3]) {
    let mut f = F::new("loop");
    let c = f.b.param("c");
    let x = f.b.param("x");
    let y = f.b.param("y");
    let o = f.b.param("o");
    let probe = f.b.temp();
    let ret = f.b.local("ret");
    let bb0 = f.b.entry();
    let header = f.b.block();
    let body = f.b.block();
    let exit = f.b.block();
    f.b.terminate(bb0, Terminator::Goto(header));
    f.read(header, probe, o, "f");
    f.b.terminate(
        header,
        Terminator::Branch {
            cond: l(c),
            then_: body,
            else_: exit,
        },
    );
    f.import_call(body, x, "load", vec![l(x), l(y)]);
    f.write(body, o, "f", l(y));
    f.b.terminate(body, Terminator::Goto(header));
    f.b.push(
        exit,
        Instr::Alloc {
            dst: ret,
            kind: AllocKind::Array(vec![l(x), l(y)]),
        },
    );
    f.b.terminate(exit, Terminator::Return(Some(l(ret))));
    (f.finish(), [x, y], [header, body, exit])
}

#[test]
fn a_loop_back_edge_converges_to_a_header_phi() {
    let (function, [x, y], [header, body, exit]) = loop_function();
    let vn = vn(&function);
    assert_eq!(vn.rounds(), 3, "compute, add the phi, confirm");
    let entry = vn.block(header).unwrap();
    // x is reassigned in the body: exactly one header phi, inputs (entry value, body value).
    assert_eq!(entry.phis.len(), 1);
    let phi = &entry.phis[0];
    assert_eq!(phi.local, x);
    assert_eq!(vn.value_key(phi.value), Some(&ValueKey::Phi(header, x)));
    assert_eq!(
        phi.inputs
            .iter()
            .map(|input| input.value)
            .collect::<Vec<_>>(),
        vec![vn.param(1).unwrap(), def(&vn, body, 0)]
    );
    // The body's call and the exit both read the phi.
    let read_at = |block, local| vn.read(Point::Instr(InstrRef { block, index: 0 }), local);
    assert_eq!(read_at(body, x), Some(phi.value));
    assert_eq!(read_at(exit, x), Some(phi.value));
    // y is never reassigned: no phi, still the parameter.
    assert_eq!(read_at(exit, y), vn.param(2));
    assert_eq!(entry.entry[y.index()], vn.param(2).unwrap());
    // o.f is written in the body, so the header's read sees the join epoch.
    assert_eq!(
        vn.value_key(def(&vn, header, 0)),
        Some(&ValueKey::Proj {
            base: vn.param(3).unwrap(),
            field: field("f"),
            epoch: Epoch::Join(header),
        })
    );
}

#[test]
fn hitting_the_round_bound_is_an_error_not_a_result() {
    let (function, ..) = loop_function();
    assert_eq!(
        number(&function, &imports_transparent, Limits { max_rounds: 2 }).map(|_| ()),
        Err(VnError::BudgetExceeded { rounds: 2 })
    );
    assert!(number(&function, &imports_transparent, Limits { max_rounds: 3 }).is_ok());
    let (acyclic, ..) = diamond(false);
    assert_eq!(
        number(&acyclic, &AllOpaque, Limits { max_rounds: 2 })
            .unwrap()
            .rounds(),
        2
    );
    assert_eq!(
        number(&acyclic, &AllOpaque, Limits { max_rounds: 1 }).map(|_| ()),
        Err(VnError::BudgetExceeded { rounds: 1 })
    );
}

#[test]
fn unreachable_blocks_are_not_numbered() {
    let mut f = F::new("dead");
    let a = f.b.param("a");
    let bb0 = f.b.entry();
    let dead = f.b.block();
    f.b.terminate(bb0, Terminator::Return(Some(l(a))));
    f.b.terminate(dead, Terminator::Goto(bb0));
    let function = f.finish();
    let vn = vn(&function);
    assert!(vn.block(dead).is_none());
    assert_eq!(vn.cfg().unreachable(), 1);
    assert!(
        vn.block(bb0).unwrap().phis.is_empty(),
        "a dead edge adds no phi"
    );
}

// ---------------------------------------------------------------------------------------
// f03 and determinism
// ---------------------------------------------------------------------------------------

/// f03 (§6.2) by hand. `join_first` inserts the join block before the branch blocks, so the
/// block ids differ while the CFG is the same.
fn f03(join_first: bool) -> (FunctionIr, BlockId) {
    let mut f = F::new("updateWorkspace");
    let user = f.b.param("user");
    let ws_id = f.b.param("wsId");
    let name = f.b.param("name");
    let via = f.b.param("viaService");
    let ws = f.b.local("ws");
    let t: Vec<LocalId> = (0..9).map(|_| f.b.temp()).collect();
    let bb0 = f.b.entry();
    let (b1, b2, b3) = if join_first {
        let b3 = f.b.block();
        let b2 = f.b.block();
        let b1 = f.b.block();
        (b1, b2, b3)
    } else {
        let b1 = f.b.block();
        let b2 = f.b.block();
        let b3 = f.b.block();
        (b1, b2, b3)
    };
    let import = |name: &str, members: &[&str]| Callee::Import {
        specifier: if name == "db" { "./db" } else { "./auth" }.to_owned(),
        imported_name: name.to_owned(),
        member_path: members.iter().map(|member| Field::new(*member)).collect(),
    };
    let key = f.key.clone();
    let site = |kind, hint: &str| SiteKey::new(key.clone(), kind, hint, 0);
    f.b.push(
        bb0,
        Instr::Call {
            dst: t[0],
            callee: import("db", &["loadWorkspace"]),
            args: vec![l(ws_id)],
            site: site(SiteKind::Loader, "db.loadWorkspace"),
        },
    )
    .push(
        bb0,
        Instr::Await {
            dst: ws,
            src: l(t[0]),
        },
    )
    .terminate(
        bb0,
        Terminator::Branch {
            cond: l(via),
            then_: b1,
            else_: b2,
        },
    );
    for (block, guard, first) in [
        (b1, "requireServiceWrite", 1),
        (b2, "requireWorkspaceAdmin", 3),
    ] {
        f.b.push(
            block,
            Instr::Call {
                dst: t[first],
                callee: import(guard, &[]),
                args: vec![l(user), l(ws)],
                site: site(SiteKind::Guard, guard),
            },
        )
        .push(
            block,
            Instr::Await {
                dst: t[first + 1],
                src: l(t[first]),
            },
        )
        .terminate(block, Terminator::Goto(b3));
    }
    f.b.push(
        b3,
        Instr::FieldRead {
            dst: t[5],
            obj: l(ws),
            field: field("id"),
        },
    )
    .push(
        b3,
        Instr::Alloc {
            dst: t[6],
            kind: AllocKind::Array(vec![l(name), l(t[5])]),
        },
    )
    .push(
        b3,
        Instr::Call {
            dst: t[7],
            callee: import("db", &["query"]),
            args: vec![
                Operand::Const(ConstValue::Str(
                    "UPDATE workspaces SET name = $1 WHERE id = $2".to_owned(),
                )),
                l(t[6]),
            ],
            site: site(SiteKind::Sink, "db.query"),
        },
    )
    .push(
        b3,
        Instr::Await {
            dst: t[8],
            src: l(t[7]),
        },
    )
    .terminate(b3, Terminator::Return(None));
    (f.finish(), b3)
}

/// Hand-written. Differences from the §6.2 plan text: blocks are named by RPO position
/// (`b0`) on their own line; the sink's parameter array is an explicit `alloc array`, which
/// shifts later temporaries by one (`%t#7` is the sink call, plan `%t#6`); a projection
/// prints its value label (`ws#0.id@0`, the plan's `Proj(ws#0, id, epoch 0)`) after `=>`
/// and wherever it is used; effects are appended after `;`.
const F03_VN: &str = r##"vn src/t.ts::updateWorkspace [d=0] (user#0, wsId#0, name#0, viaService#0) complete
b0:
  %t#0 = call import("./db").db.loadWorkspace(wsId#0) @loader/"db.loadWorkspace"#0
  ws#0 = await %t#0 ; suspends
  branch viaService#0 -> b1, b2
b1:
  %t#1 = call import("./auth").requireServiceWrite(user#0, ws#0) @guard/"requireServiceWrite"#0
  %t#2 = await %t#1 ; suspends
  goto b3
b2:
  %t#3 = call import("./auth").requireWorkspaceAdmin(user#0, ws#0) @guard/"requireWorkspaceAdmin"#0
  %t#4 = await %t#3 ; suspends
  goto b3
b3:
  %t#5 = proj ws#0.id => ws#0.id@0
  %t#6 = alloc array [name#0, ws#0.id@0] ; escapes [name#0, ws#0.id@0]
  %t#7 = call import("./db").db.query("UPDATE workspaces SET name = $1 WHERE id = $2", %t#6) @sink/"db.query"#0
  %t#8 = await %t#7 ; suspends ; clobbers [name#0, ws#0.id@0]
  return
"##;

#[test]
fn f03_renders_the_hand_written_golden_with_ws_id_at_epoch_0() {
    let (function, b3) = f03(false);
    let vn = vn(&function);
    assert_eq!(vn.render(&function), F03_VN);
    let ws = def(&vn, function.entry(), 1);
    assert_eq!(
        vn.value_key(def(&vn, b3, 0)),
        Some(&ValueKey::Proj {
            base: ws,
            field: field("id"),
            epoch: Epoch::Entry,
        })
    );
    assert!(
        vn.block(b3).unwrap().phis.is_empty(),
        "no phi for dead temporaries"
    );
}

#[test]
fn f03_under_all_opaque_calls_loses_epoch_0() {
    // Twin of the golden: if the guards were opaque, they would clobber ws, and ws.id at
    // the sink would be a join epoch, not epoch 0.
    let (function, b3) = f03(false);
    let vn = number(&function, &AllOpaque, Limits::default()).unwrap();
    let ws = def(&vn, function.entry(), 1);
    assert_eq!(
        vn.value_key(def(&vn, b3, 0)),
        Some(&ValueKey::Proj {
            base: ws,
            field: field("id"),
            epoch: Epoch::Join(b3),
        })
    );
    assert_eq!(vn.label(def(&vn, b3, 0)), "ws#0.id@b3");
}

#[test]
fn numbering_does_not_depend_on_block_insertion_order() {
    let (one, b3_one) = f03(false);
    let (two, b3_two) = f03(true);
    assert_ne!(b3_one, b3_two, "the twin must really reorder blocks");
    assert_ne!(
        one.to_text(),
        two.to_text(),
        "the IR text names blocks by id"
    );
    let vn_one = vn(&one);
    let vn_two = vn(&two);
    assert_eq!(vn_one.render(&one), vn_two.render(&two));
    assert_eq!(vn_one.render(&one), F03_VN);
    // Corresponding definitions get the same ValueId and label.
    for (a, b) in [(one.entry(), two.entry()), (b3_one, b3_two)] {
        for index in 0..one.block(a).unwrap().instrs().len() {
            let index = u32::try_from(index).unwrap();
            let left = vn_one.instr(InstrRef { block: a, index }).unwrap().def;
            let right = vn_two.instr(InstrRef { block: b, index }).unwrap().def;
            assert_eq!(left, right);
            assert_eq!(
                left.map(|value| vn_one.label(value).to_owned()),
                right.map(|value| vn_two.label(value).to_owned())
            );
        }
    }
    assert_eq!(vn_one.value_count(), vn_two.value_count());
}

#[test]
fn rpo_puts_the_first_successor_first() {
    let (function, _) = f03(true);
    let cfg = Cfg::new(&function);
    // Inserted as bb0, bb1 = join, bb2 = else, bb3 = then.
    let ids: Vec<BlockId> = function.block_ids().collect();
    assert_eq!(cfg.rpo(), &[ids[0], ids[3], ids[2], ids[1]]);
}

#[test]
fn phi_order_and_render_do_not_depend_on_local_declaration_order() {
    // `if c { a = p; b = p } else { a = q; b = q }; return [b, a]`: two phis at one join.
    let build = |reverse: bool| {
        let mut f = F::new("phis");
        let c = f.b.param("c");
        let p = f.b.param("p");
        let q = f.b.param("q");
        let (a, b) = if reverse {
            let b = f.b.local("b");
            let a = f.b.local("a");
            (a, b)
        } else {
            let a = f.b.local("a");
            let b = f.b.local("b");
            (a, b)
        };
        let out = f.b.temp();
        let bb0 = f.b.entry();
        let then_ = f.b.block();
        let else_ = f.b.block();
        let join = f.b.block();
        f.b.terminate(
            bb0,
            Terminator::Branch {
                cond: l(c),
                then_,
                else_,
            },
        );
        for (block, source) in [(then_, p), (else_, q)] {
            f.assign(block, a, l(source));
            f.assign(block, b, l(source));
            f.b.terminate(block, Terminator::Goto(join));
        }
        f.b.push(
            join,
            Instr::Alloc {
                dst: out,
                kind: AllocKind::Array(vec![l(b), l(a)]),
            },
        );
        f.b.terminate(join, Terminator::Return(Some(l(out))));
        let function = f.finish();
        let vn = vn(&function);
        let labels: Vec<String> = vn
            .block(join)
            .unwrap()
            .phis
            .iter()
            .map(|phi| vn.label(phi.value).to_owned())
            .collect();
        (vn.render(&function), labels)
    };
    let (forward, forward_phis) = build(false);
    let (reversed, reversed_phis) = build(true);
    assert_eq!(forward_phis, vec!["phi(a)@b3", "phi(b)@b3"]);
    assert_eq!(reversed_phis, forward_phis);
    assert_eq!(forward, reversed);
    assert!(
        forward
            .contains("  phi(a)@b3 = phi(b1: p#0, b2: q#0)\n  phi(b)@b3 = phi(b1: p#0, b2: q#0)\n")
    );
}

/// The documented effect of each class (`CallEffect` table), on one call `r = f(a)` with an
/// unrelated escaped value `e` and a non-escaped bystander `b`.
#[test]
fn each_call_class_has_its_documented_value_effects() {
    struct OnlyImports;
    impl CallModel for OnlyImports {
        fn effect(&self, callee: &Callee, _site: &SiteKey) -> CallEffect {
            match callee {
                Callee::Import { .. } => CallEffect::NoEffect,
                _ => CallEffect::Opaque,
            }
        }
    }
    struct Silent;
    impl CallModel for Silent {}

    for (class, model) in [
        (CallEffect::Opaque, &AllOpaque as &dyn CallModel),
        (CallEffect::Opaque, &Silent as &dyn CallModel),
        (CallEffect::NoEffect, &OnlyImports as &dyn CallModel),
    ] {
        let mut f = F::new("classes");
        let a = f.b.param("a");
        let e = f.b.param("e");
        let b = f.b.param("b");
        let t: Vec<LocalId> = (0..8).map(|_| f.b.temp()).collect();
        let bb0 = f.b.entry();
        f.b.push(
            bb0,
            Instr::Alloc {
                dst: t[0],
                kind: AllocKind::Array(vec![l(e)]),
            },
        ); // 0: e escapes
        f.read(bb0, t[1], a, "f"); // 1
        f.read(bb0, t[2], e, "f"); // 2
        f.read(bb0, t[3], b, "f"); // 3
        f.import_call(bb0, t[4], "f", vec![l(a)]); // 4: the call under test
        f.read(bb0, t[5], a, "f"); // 5
        f.read(bb0, t[6], e, "f"); // 6
        f.read(bb0, t[7], b, "f"); // 7
        f.b.terminate(bb0, Terminator::Return(None));
        let function = f.finish();
        let vn = number(&function, model, Limits::default()).unwrap();
        let call_at = InstrRef {
            block: bb0,
            index: 4,
        };
        let call = vn.instr(call_at).unwrap();
        let d = |index| def(&vn, bb0, index);
        let (a_value, e_value, b_value) = (
            vn.param(0).unwrap(),
            vn.param(1).unwrap(),
            vn.param(2).unwrap(),
        );
        let result = d(4);
        assert_eq!(vn.value_key(result), Some(&ValueKey::Def(call_at)));
        assert_eq!(
            d(3),
            d(7),
            "{class:?}: a non-escaped bystander is never touched"
        );
        match class {
            CallEffect::Opaque => {
                assert!(call.opaque_call);
                assert!(call.escaped.contains(&a_value) && call.escaped.contains(&result));
                assert!(call.clobbered.contains(&a_value) && call.clobbered.contains(&e_value));
                assert!(!call.clobbered.contains(&b_value));
                for (before, after) in [(1, 5), (2, 6)] {
                    assert_eq!(
                        vn.value_key(d(after)).map(|key| match key {
                            ValueKey::Proj { epoch, .. } => *epoch,
                            _ => Epoch::Entry,
                        }),
                        Some(Epoch::Write(call_at))
                    );
                    assert_ne!(d(before), d(after));
                }
            }
            CallEffect::NoEffect => {
                assert!(!call.opaque_call);
                assert!(call.escaped.is_empty() && call.clobbered.is_empty());
                assert_eq!(d(1), d(5));
                assert_eq!(d(2), d(6), "an escaped value survives a NoEffect call");
                assert!(!vn.is_escaped_at_exit(bb0, result));
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// F1: field writes through phis
// ---------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
enum Via {
    None,
    Phi,
    Input,
}

/// `o = c ? ws : other`; then in the join: an optional `o.f = x` or `ws.f = x`, then reads of
/// `ws.f`, `o.f`, `other.f`, `u.f` (u unrelated), and `o.g`. Returns their labels.
fn write_through_phi(via: Via) -> Vec<String> {
    let mut f = F::new("phiwrite");
    let ws = f.b.param("ws");
    let other = f.b.param("other");
    let c = f.b.param("c");
    let x = f.b.param("x");
    let u = f.b.param("u");
    let o = f.b.local("o");
    let t: Vec<LocalId> = (0..5).map(|_| f.b.temp()).collect();
    let bb0 = f.b.entry();
    let then_ = f.b.block();
    let else_ = f.b.block();
    let join = f.b.block();
    f.b.terminate(
        bb0,
        Terminator::Branch {
            cond: l(c),
            then_,
            else_,
        },
    );
    f.assign(then_, o, l(ws));
    f.b.terminate(then_, Terminator::Goto(join));
    f.assign(else_, o, l(other));
    f.b.terminate(else_, Terminator::Goto(join));
    let first = match via {
        Via::None => 0,
        Via::Phi => {
            f.write(join, o, "f", l(x));
            1
        }
        Via::Input => {
            f.write(join, ws, "f", l(x));
            1
        }
    };
    f.read(join, t[0], ws, "f");
    f.read(join, t[1], o, "f");
    f.read(join, t[2], other, "f");
    f.read(join, t[3], u, "f");
    f.read(join, t[4], o, "g");
    f.b.terminate(join, Terminator::Return(None));
    let function = f.finish();
    let vn = vn(&function);
    (0..5)
        .map(|offset| vn.label(def(&vn, join, first + offset)).to_owned())
        .collect()
}

#[test]
fn a_field_write_reaches_through_phis_in_both_directions() {
    assert_eq!(
        write_through_phi(Via::None),
        [
            "ws#0.f@0",
            "phi(o)@b3.f@0",
            "other#0.f@0",
            "u#0.f@0",
            "phi(o)@b3.g@0"
        ]
    );
    // o may be ws or other: both inputs are bumped. u and o.g are untouched.
    assert_eq!(
        write_through_phi(Via::Phi),
        [
            "ws#0.f@b3.0",
            "phi(o)@b3.f@b3.0",
            "other#0.f@b3.0",
            "u#0.f@0",
            "phi(o)@b3.g@0"
        ]
    );
    // o may be ws: the phi is bumped. The sibling input other is not.
    assert_eq!(
        write_through_phi(Via::Input),
        [
            "ws#0.f@b3.0",
            "phi(o)@b3.f@b3.0",
            "other#0.f@0",
            "u#0.f@0",
            "phi(o)@b3.g@0"
        ]
    );
}

/// `o = c ? ws : other; p = d ? o : z;` then a write via `target` and reads of
/// `ws.f, other.f, o.f, z.f, p.f, u.f`. Returns which reads were bumped (epoch not 0).
fn nested_phi_write(through_p: bool) -> Vec<bool> {
    let mut f = F::new("nested");
    let ws = f.b.param("ws");
    let other = f.b.param("other");
    let z = f.b.param("z");
    let u = f.b.param("u");
    let c = f.b.param("c");
    let d = f.b.param("d");
    let x = f.b.param("x");
    let o = f.b.local("o");
    let p = f.b.local("p");
    let t: Vec<LocalId> = (0..6).map(|_| f.b.temp()).collect();
    let bb0 = f.b.entry();
    let b1 = f.b.block();
    let b2 = f.b.block();
    let b3 = f.b.block();
    let b4 = f.b.block();
    let b5 = f.b.block();
    let b6 = f.b.block();
    f.b.terminate(
        bb0,
        Terminator::Branch {
            cond: l(c),
            then_: b1,
            else_: b2,
        },
    );
    f.assign(b1, o, l(ws));
    f.b.terminate(b1, Terminator::Goto(b3));
    f.assign(b2, o, l(other));
    f.b.terminate(b2, Terminator::Goto(b3));
    f.b.terminate(
        b3,
        Terminator::Branch {
            cond: l(d),
            then_: b4,
            else_: b5,
        },
    );
    f.assign(b4, p, l(o));
    f.b.terminate(b4, Terminator::Goto(b6));
    f.assign(b5, p, l(z));
    f.b.terminate(b5, Terminator::Goto(b6));
    f.write(b6, if through_p { p } else { ws }, "f", l(x));
    for (index, target) in [ws, other, o, z, p, u].into_iter().enumerate() {
        f.read(b6, t[index], target, "f");
    }
    f.b.terminate(b6, Terminator::Return(None));
    let function = f.finish();
    let vn = vn(&function);
    let phis_at_b6 = &vn.block(b6).unwrap().phis;
    assert_eq!(phis_at_b6.len(), 1, "p is a phi of the phi o and z");
    (1..=6)
        .map(|index| {
            !matches!(
                vn.value_key(def(&vn, b6, index)),
                Some(ValueKey::Proj {
                    epoch: Epoch::Entry,
                    ..
                })
            )
        })
        .collect()
}

#[test]
fn a_field_write_reaches_through_nested_phis() {
    //                                        ws     other  o      z      p      u
    assert_eq!(
        nested_phi_write(true),
        vec![true, true, true, true, true, false]
    );
    assert_eq!(
        nested_phi_write(false),
        vec![true, false, true, false, true, false]
    );
}

#[test]
fn a_field_write_through_a_loop_header_phi_reaches_its_inputs() {
    // bb0: o = ws; goto h. h: branch c -> body, exit. body: o.f = x; o = other; goto h.
    // exit: ws.f, other.f, u.f.
    let mut f = F::new("loopphi");
    let ws = f.b.param("ws");
    let other = f.b.param("other");
    let u = f.b.param("u");
    let c = f.b.param("c");
    let x = f.b.param("x");
    let o = f.b.local("o");
    let t: Vec<LocalId> = (0..3).map(|_| f.b.temp()).collect();
    let bb0 = f.b.entry();
    let header = f.b.block();
    let body = f.b.block();
    let exit = f.b.block();
    f.assign(bb0, o, l(ws));
    f.b.terminate(bb0, Terminator::Goto(header));
    f.b.terminate(
        header,
        Terminator::Branch {
            cond: l(c),
            then_: body,
            else_: exit,
        },
    );
    f.write(body, o, "f", l(x));
    f.assign(body, o, l(other));
    f.b.terminate(body, Terminator::Goto(header));
    f.read(exit, t[0], ws, "f");
    f.read(exit, t[1], other, "f");
    f.read(exit, t[2], u, "f");
    f.b.terminate(exit, Terminator::Return(None));
    let function = f.finish();
    let vn = vn(&function);
    let header_phi = vn.block(header).unwrap().phis[0].value;
    let write = vn
        .instr(InstrRef {
            block: body,
            index: 0,
        })
        .unwrap();
    for value in [header_phi, vn.param(0).unwrap(), vn.param(1).unwrap()] {
        assert!(write.field_writes.contains(&(value, field("f"))));
    }
    assert!(
        !write
            .field_writes
            .contains(&(vn.param(2).unwrap(), field("f")))
    );
    let epoch = |index| match vn.value_key(def(&vn, exit, index)) {
        Some(ValueKey::Proj { epoch, .. }) => *epoch,
        _ => unreachable!(),
    };
    assert_eq!(epoch(0), Epoch::Join(header), "ws may have been written");
    assert_eq!(epoch(1), Epoch::Join(header), "other may have been written");
    assert_eq!(epoch(2), Epoch::Entry, "u is unrelated");
}

#[test]
fn completion_keeps_iterating_until_loop_carried_row_aliases_stabilize() {
    struct Loader;
    impl CallModel for Loader {
        fn effect(&self, _: &Callee, _: &SiteKey) -> CallEffect {
            CallEffect::NoEffect
        }
        fn returns_row(&self, _: &Callee) -> bool {
            true
        }
    }
    let mut f = F::new("row_loop");
    let entry = f.b.entry();
    let (header, back, handler) = (f.b.block(), f.b.block(), f.b.block());
    let mut promises: Vec<_> = (0..6).map(|i| f.b.param(&format!("p{i}"))).collect();
    let loader = f.b.temp();
    promises.push(loader);
    f.import_call(entry, loader, "fetch", vec![]);
    f.b.terminate(entry, Terminator::Goto(header));
    let mut rows = Vec::new();
    for &src in &promises {
        let dst = f.b.temp();
        f.b.push(header, Instr::Await { dst, src: l(src) });
        rows.push(dst);
    }
    f.b.terminate(
        header,
        Terminator::Completion {
            normal: back,
            unwind: handler,
        },
    );
    f.b.terminate(handler, Terminator::Return(None));
    f.write(back, rows[0], "id", Operand::This);
    for (dst, src) in promises.iter().zip(rows.iter().skip(1)) {
        f.assign(back, *dst, l(*src));
    }
    f.b.terminate(back, Terminator::Goto(header));
    let function = f.finish();
    assert!(matches!(
        number(&function, &Loader, Limits { max_rounds: 4 }),
        Err(VnError::BudgetExceeded { rounds: 4 })
    ));
    let vn = number(&function, &Loader, Limits::default()).unwrap();
    let promise = def(&vn, entry, 0);
    for index in 0..7 {
        assert_eq!(
            vn.row_sources(def(&vn, header, index)).collect::<Vec<_>>(),
            [promise]
        );
    }
    let last = def(&vn, header, 6);
    let write = vn
        .instr(InstrRef {
            block: back,
            index: 0,
        })
        .unwrap();
    assert!(write.field_writes.contains(&(last, field("id"))));
    let undef = vn.lookup(&ValueKey::Undef(rows[6])).unwrap();
    assert_eq!(vn.block(header).unwrap().exit[rows[6].index()], undef);
    assert_eq!(vn.block(handler).unwrap().entry[rows[6].index()], undef);
    assert_eq!(vn.block(back).unwrap().entry[rows[6].index()], last);
}

struct CompletionCalls;

impl CallModel for CompletionCalls {
    fn effect(&self, callee: &Callee, site: &SiteKey) -> CallEffect {
        imports_transparent(callee, site)
    }

    fn returns_row(&self, callee: &Callee) -> bool {
        matches!(callee, Callee::Import { imported_name, .. } if imported_name == "fetch")
    }
}

fn fallible_result(
    f: &mut F,
    block: BlockId,
    promise: LocalId,
    opaque: bool,
    reverse: bool,
) -> (LocalId, BlockId, BlockId) {
    let result = f.b.temp();
    if opaque {
        f.opaque_call(block, result, "opaque", vec![]);
    } else {
        f.b.push(
            block,
            Instr::Await {
                dst: result,
                src: l(promise),
            },
        );
    }
    let (a, b) = (f.b.block(), f.b.block());
    let (normal, unwind) = if reverse { (b, a) } else { (a, b) };
    f.b.terminate(block, Terminator::Completion { normal, unwind });
    (result, normal, unwind)
}

#[test]
fn completion_escape_follows_success_past_the_last_direct_use() {
    for reverse in [false, true] {
        for live in [false, true] {
            for (opaque, escape_prior) in [(true, true), (false, true), (false, false)] {
                let mut f = F::new("escape_diamond");
                let start = f.b.entry();
                let owner = f.b.param("owner");
                let promise = f.b.temp();
                let prior = f.b.temp();
                f.import_call(start, promise, "fetch", vec![]);
                f.b.push(
                    start,
                    Instr::Await {
                        dst: prior,
                        src: l(promise),
                    },
                );
                if escape_prior {
                    f.write(start, owner, "saved", l(prior));
                }
                let (result, ok, err) = fallible_result(&mut f, start, promise, opaque, reverse);
                f.b.terminate(err, Terminator::Return(Some(l(prior))));
                let first = f.b.temp();
                let nested = f.b.temp();
                f.read(ok, first, result, "record");
                f.read(ok, nested, first, "id");
                let (left, right, join) = (f.b.block(), f.b.block(), f.b.block());
                f.b.terminate(
                    ok,
                    Terminator::Branch {
                        cond: l(owner),
                        then_: left,
                        else_: right,
                    },
                );
                for arm in [left, right] {
                    f.b.terminate(arm, Terminator::Goto(join));
                }
                let used = if live { result } else { nested };
                f.b.terminate(join, Terminator::Return(Some(l(used))));
                let vn = number(&f.finish(), &CompletionCalls, Limits::default()).unwrap();
                let fresh = vn.block(ok).unwrap().entry[result.index()];
                let old = def(&vn, start, 1);
                let queries = [fresh, def(&vn, ok, 0), def(&vn, ok, 1)];
                let flags = |block| queries.map(|v| vn.is_escaped_at_exit(block, v));
                assert_eq!(vn.cfg().live_in(join, result), live);
                assert_eq!(vn.cfg().live_in(join, nested), !live);
                assert_eq!(
                    vn.block(join).unwrap().escaped_at_exit.contains(&fresh),
                    opaque
                );
                for block in [start, err] {
                    assert_eq!(flags(block), [false; 3]);
                }
                for block in [ok, join] {
                    assert_eq!(flags(block), [opaque || escape_prior; 3]);
                }
                for block in [start, err, ok, join] {
                    assert_eq!(vn.is_escaped_at_exit(block, old), escape_prior);
                }
            }
        }
    }
}

#[test]
fn completion_escape_keeps_saved_loop_copies_and_internal_clobbers() {
    for reverse in [false, true] {
        for opaque in [false, true] {
            let mut f = F::new("escaped_copy");
            let entry = f.b.entry();
            let owner = f.b.param("owner");
            let saved = f.b.param("saved");
            let saved_field = f.b.param("saved_field");
            let promise = f.b.temp();
            f.import_call(entry, promise, "fetch", vec![]);
            let retry = f.b.block();
            f.b.terminate(entry, Terminator::Goto(retry));
            let (result, ok, err) = fallible_result(&mut f, retry, promise, opaque, reverse);
            let projected = f.b.temp();
            f.read(ok, projected, result, "id");
            f.assign(ok, saved, l(result));
            f.assign(ok, saved_field, l(projected));
            if !opaque {
                f.write(ok, owner, "kept", l(result));
            }
            f.b.terminate(ok, Terminator::Goto(retry));
            // Both saved values must still be clobbered even though the
            // current attempt has no result and the call reads neither.
            let tick = f.b.temp();
            let read = f.b.temp();
            f.opaque_call(err, tick, "tick", vec![]);
            f.read(err, read, saved, "id");
            f.b.terminate(err, Terminator::Return(Some(l(saved_field))));
            let vn = number(&f.finish(), &CompletionCalls, Limits::default()).unwrap();
            let fresh = def(&vn, retry, 0);
            let projected = def(&vn, ok, 0);
            let clobbered = &vn
                .instr(InstrRef {
                    block: err,
                    index: 0,
                })
                .unwrap()
                .clobbered;
            for id in [fresh, projected] {
                assert!(vn.is_escaped_at_exit(ok, id));
                assert!(!vn.is_escaped_at_exit(retry, id));
                assert!(!vn.is_escaped_at_exit(err, id));
            }
            for local in [saved, saved_field] {
                let old = vn.block(retry).unwrap().entry[local.index()];
                assert_eq!(vn.value_key(old), Some(&ValueKey::Phi(retry, local)));
                assert!(vn.is_escaped_at_exit(retry, old));
                assert!(vn.is_escaped_at_exit(err, old));
                assert!(clobbered.contains(&old));
            }
        }
    }
}

#[test]
fn region_arrivals_read_the_live_column_at_each_failure() {
    for reverse in [false, true] {
        let mut f = F::new("region");
        let entry = f.b.entry();
        let (a, b) = (f.b.block(), f.b.block());
        let (normal, unwind) = if reverse { (b, a) } else { (a, b) };
        let p = f.b.param("p");
        let q = f.b.param("q");
        let first = f.b.temp();
        let second = f.b.temp();
        f.import_call(entry, first, "one", vec![]);
        f.assign(entry, p, l(q));
        f.import_call(entry, second, "two", vec![l(first)]);
        f.assign(entry, p, Operand::This);
        f.b.terminate(
            entry,
            Terminator::Region {
                marks: vec![0, 2],
                normal,
                unwind,
            },
        );
        f.b.terminate(normal, Terminator::Return(Some(l(p))));
        f.b.terminate(unwind, Terminator::Return(Some(l(p))));
        let ir = f.finish();
        let values = vn(&ir);
        assert!(values.cfg().live_in(entry, p));
        assert_eq!(values.cfg().preds(unwind), [entry]);
        let phi = &values.block(unwind).unwrap().phis[0];
        assert_eq!(
            phi.inputs
                .iter()
                .map(|i| (i.from, i.failure, i.value))
                .collect::<Vec<_>>(),
            [
                (Some(entry), Some(0), values.param(0).unwrap()),
                (Some(entry), Some(2), values.param(1).unwrap())
            ]
        );
        let text = values.render(&ir);
        assert!(
            text.contains("  phi(p)@b2 = phi(b0@0: p#0, b0@2: q#0)\n"),
            "{text}"
        );
    }
}

// ---------------------------------------------------------------------------------------
// Failure points other than calls and awaits (§7.3, D261)
// ---------------------------------------------------------------------------------------

/// Ends `owner` with a completion or a one-mark region at `mark`.
fn fail_at(f: &mut F, owner: BlockId, region: bool, mark: u32) -> (BlockId, BlockId) {
    let (normal, unwind) = (f.b.block(), f.b.block());
    let term = if region {
        Terminator::Region {
            marks: vec![mark],
            normal,
            unwind,
        }
    } else {
        Terminator::Completion { normal, unwind }
    };
    f.b.terminate(owner, term);
    (normal, unwind)
}

#[test]
fn a_field_read_mark_leaves_its_result_undefined_on_unwind() {
    let mut f = F::new("read_mark");
    let entry = f.b.entry();
    let p = f.b.param("p");
    let t = f.b.temp();
    f.read(entry, t, p, "flag");
    let (normal, unwind) = fail_at(&mut f, entry, false, 0);
    f.b.terminate(normal, Terminator::Return(Some(l(t))));
    f.b.terminate(unwind, Terminator::Return(None));
    let values = vn(&f.finish());
    let read = def(&values, entry, 0);
    assert!(matches!(
        values.value_key(read),
        Some(ValueKey::Proj { .. })
    ));
    assert_eq!(values.block(normal).unwrap().entry[t.index()], read);
    let failed = values.block(unwind).unwrap().entry[t.index()];
    assert_eq!(values.value_key(failed), Some(&ValueKey::Undef(t)));
}

#[test]
fn a_field_write_mark_hands_the_unwritten_state_to_its_handler() {
    for region in [false, true] {
        let mut f = F::new("write_mark");
        let entry = f.b.entry();
        let p = f.b.param("p");
        let q = f.b.param("q");
        let before = f.b.temp();
        f.read(entry, before, p, "name");
        f.write(entry, p, "name", l(q));
        let (normal, unwind) = fail_at(&mut f, entry, region, 1);
        let (after_ok, after_fail) = (f.b.temp(), f.b.temp());
        f.read(normal, after_ok, p, "name");
        f.b.terminate(normal, Terminator::Return(Some(l(after_ok))));
        f.read(unwind, after_fail, p, "name");
        f.b.terminate(unwind, Terminator::Return(Some(l(after_fail))));
        let values = vn(&f.finish());
        let old = def(&values, entry, 0);
        // Success sees the store; failure sees the field as it was.
        assert_ne!(def(&values, normal, 0), old, "region={region}");
        assert_eq!(def(&values, unwind, 0), old, "region={region}");
        // The stored value escapes only when the store happens.
        let stored = values.param(1).unwrap();
        assert!(values.is_escaped_at_exit(normal, stored), "region={region}");
        assert!(
            !values.is_escaped_at_exit(unwind, stored),
            "region={region}"
        );
        // The protected block's own exit is the terminator point, after the
        // store: a write defines no edge result to hold back.
        assert!(values.is_escaped_at_exit(entry, stored), "region={region}");
        // The write is still an event of the instruction itself.
        let at = InstrRef {
            block: entry,
            index: 1,
        };
        assert!(!values.instr(at).unwrap().field_writes.is_empty());
    }
}

#[test]
fn an_unsupported_mark_clobbers_before_its_handler() {
    for (region, result) in [(false, true), (false, false), (true, true), (true, false)] {
        let mut f = F::new("unsupported_mark");
        let entry = f.b.entry();
        let p = f.b.param("p");
        let before = f.b.temp();
        let out = result.then(|| f.b.temp());
        f.read(entry, before, p, "id");
        f.b.push(
            entry,
            Instr::Unsupported {
                dst: out,
                reason: UnsupportedReason::ComputedRead,
                operands: vec![l(p)],
            },
        );
        let (normal, unwind) = fail_at(&mut f, entry, region, 1);
        let (after_ok, after_fail) = (f.b.temp(), f.b.temp());
        f.read(normal, after_ok, p, "id");
        f.b.terminate(normal, Terminator::Return(Some(l(after_ok))));
        f.read(unwind, after_fail, p, "id");
        f.b.terminate(unwind, Terminator::Return(Some(l(after_fail))));
        let values = vn(&f.finish());
        let old = def(&values, entry, 0);
        let label = format!("region={region} result={result}");
        // Unmodeled code may write the escaped input before it throws.
        assert_ne!(def(&values, unwind, 0), old, "{label}");
        assert_ne!(def(&values, normal, 0), old, "{label}");
        let p0 = values.param(0).unwrap();
        assert!(values.is_escaped_at_exit(unwind, p0), "{label}");
        if let Some(out) = out
            && !region
        {
            let failed = values.block(unwind).unwrap().entry[out.index()];
            assert_eq!(
                values.value_key(failed),
                Some(&ValueKey::Undef(out)),
                "{label}"
            );
        }
    }
}

#[test]
fn vn_is_nullish_fresh() {
    let mut f = F::new("fresh");
    let p = f.b.param("p");
    let bb = f.b.entry();
    for _ in 0..2 {
        let dst = f.b.temp();
        f.b.push(bb, Instr::IsNullish { dst, src: l(p) });
    }
    f.b.terminate(bb, Terminator::Return(None));
    let v = vn(&f.finish());
    assert_ne!(def(&v, bb, 0), def(&v, bb, 1));
    for index in 0..2 {
        let id = def(&v, bb, index);
        assert_ne!(Some(id), v.param(0));
        assert_eq!(
            v.value_key(id),
            Some(&ValueKey::Def(InstrRef { block: bb, index }))
        );
    }
}

#[test]
fn vn_is_nullish_pure() {
    for pure in [true, false] {
        let mut f = F::new("projection");
        let p = f.b.param("p");
        let bb = f.b.entry();
        let before = f.b.temp();
        let dst = f.b.temp();
        let after = f.b.temp();
        f.read(bb, before, p, "f");
        f.b.push(
            bb,
            if pure {
                Instr::IsNullish { dst, src: l(p) }
            } else {
                Instr::Unsupported {
                    dst: Some(dst),
                    reason: UnsupportedReason::Expression,
                    operands: vec![l(p)],
                }
            },
        );
        f.read(bb, after, p, "f");
        f.b.terminate(bb, Terminator::Return(Some(l(after))));
        let v = vn(&f.finish());
        assert_eq!(def(&v, bb, 0) == def(&v, bb, 2), pure);
        let e = v
            .instr(InstrRef {
                block: bb,
                index: 1,
            })
            .unwrap();
        if pure {
            assert!(
                !e.opaque_call
                    && !e.suspends
                    && e.clobbered.is_empty()
                    && e.field_writes.is_empty()
                    && e.escaped.is_empty()
            );
        } else {
            assert!(e.clobbered.contains(&v.param(0).unwrap()));
        }
    }
}

#[test]
fn resume_preserves_saved_projection_but_reads_the_changed_heap() {
    use veryn_core::ir::PendingKind;
    let mut f = F::new("saved");
    let a = f.b.param("a");
    let b = f.b.param("b");
    let x = f.b.local("x");
    let saved = f.b.local("saved");
    let changed = f.b.local("changed");
    let read = f.b.temp();
    let start = f.b.entry();
    let left = f.b.block();
    let right = f.b.block();
    let entry = f.b.block();
    let one = f.b.block();
    let two = f.b.block();
    let first = f.b.block();
    let second = f.b.block();
    let end = f.b.block();
    let other = f.b.block();
    let id = f.b.finalizer(entry, [entry, one, two]);
    f.b.terminate(
        start,
        Terminator::Branch {
            cond: Operand::This,
            then_: left,
            else_: right,
        },
    );
    for (site, source, resume) in [(left, a, first), (right, b, second)] {
        f.assign(site, x, l(source));
        f.read(site, saved, x, "owner");
        f.b.enter_finally(site, id, PendingKind::Normal, resume);
    }
    f.write(entry, x, "owner", l(b));
    f.b.terminate(
        entry,
        Terminator::Branch {
            cond: Operand::This,
            then_: one,
            else_: two,
        },
    );
    for (exit, source) in [(one, a), (two, b)] {
        f.assign(exit, changed, l(source));
        f.b.exit_finally(exit, id);
    }
    f.b.terminate(first, Terminator::Goto(end));
    f.b.terminate(second, Terminator::Goto(other));
    f.read(end, read, x, "owner");
    let dst = f.b.temp();
    f.import_call(end, dst, "use", vec![l(saved), l(changed), l(read)]);
    f.b.terminate(end, Terminator::Return(None));
    f.b.terminate(other, Terminator::Return(Some(l(saved))));
    let ir = f.finish();
    let plan = Resumes::new(&ir);
    assert_eq!(
        plan.sites,
        BTreeMap::from([(first, (left, id.index())), (second, (right, id.index()))])
    );
    assert_eq!(plan.writes[id.index()], BTreeSet::from([changed]));
    let v = vn(&ir);
    let repeat = vn(&ir);
    assert_eq!(v.rounds(), repeat.rounds());
    assert_eq!(v.render(&ir), repeat.render(&ir));
    assert_eq!(
        v.block(first).unwrap().entry[saved.index()],
        def(&v, left, 1)
    );
    assert_eq!(
        v.block(second).unwrap().entry[saved.index()],
        def(&v, right, 1)
    );
    assert!(v.is_escaped_at_exit(first, v.param(1).unwrap()));
    assert_eq!(
        v.value_key(v.block(first).unwrap().entry[changed.index()]),
        Some(&ValueKey::Phi(first, changed))
    );
    assert_eq!(
        v.value_key(def(&v, end, 0)),
        Some(&ValueKey::Proj {
            base: v.param(0).unwrap(),
            field: field("owner"),
            epoch: Epoch::Write(InstrRef {
                block: entry,
                index: 0
            })
        })
    );
}

#[test]
fn overriding_cleanup_has_no_resume_predecessor() {
    let mut f = F::new("override");
    let entry = f.b.block();
    let resume = f.b.block();
    let end = f.b.block();
    let id = f.b.finalizer(entry, [entry]);
    f.b.enter_finally(f.b.entry(), id, veryn_core::ir::PendingKind::Normal, resume);
    f.b.terminate(entry, Terminator::Return(None));
    f.b.terminate(resume, Terminator::Goto(end));
    f.b.terminate(end, Terminator::Return(None));
    let ir = f.finish();
    assert!(Resumes::new(&ir).sites.is_empty());
    assert!(vn(&ir).block(resume).is_none());
}

// ---------------------------------------------------------------------------------------
// Behavior summaries at a call (interprocedural conditions (a) to (e))
// ---------------------------------------------------------------------------------------

mod summary_effect {
    use std::collections::{BTreeMap, BTreeSet};

    use veryn_core::fact::MayEffectMask;

    use super::*;
    use crate::interproc::{BehaviorSummary, Coverage, OpaqueReach, Root};

    /// Every call is opaque except `Local` calls, which carry `summary`.
    struct WithSummary(BehaviorSummary);

    impl CallModel for WithSummary {
        fn summary(&self, callee: &Callee) -> Option<&BehaviorSummary> {
            matches!(callee, Callee::Local(_)).then_some(&self.0)
        }
    }

    /// A complete, effect-free synchronous summary.
    fn pure() -> BehaviorSummary {
        BehaviorSummary {
            key: SemanticKey::new(RepoPath::new("src/t.ts").unwrap(), "h", 0).unwrap(),
            coverage: Coverage::Complete,
            unknown_causes: BTreeSet::new(),
            establishes_on_normal_exit: BTreeMap::new(),
            may_establish: BTreeSet::new(),
            opaque_reach: OpaqueReach {
                params: BTreeSet::new(),
                heap: false,
                causes: BTreeSet::new(),
            },
            writes: BTreeSet::new(),
            escapes: BTreeSet::new(),
            clobbers_escaped: false,
            fresh_result: true,
            may_effects: MayEffectMask::default(),
            may_throw: false,
            awaits: false,
            runs_to_completion: Some(true),
        }
    }

    fn number_with(function: &FunctionIr, summary: BehaviorSummary) -> ValueNumbering {
        number(function, &WithSummary(summary), Limits::default()).unwrap()
    }

    fn local_call(f: &mut F, bb: BlockId, dst: LocalId, args: Vec<Operand>) {
        let site = f.site("h");
        let key = SemanticKey::new(RepoPath::new("src/t.ts").unwrap(), "h", 0).unwrap();
        f.b.push(
            bb,
            Instr::Call {
                dst,
                callee: Callee::Local(key),
                args,
                site,
            },
        );
    }

    /// `if c { x = ws } else { x = other }; before = ws.f; <step x>; after = ws.f`,
    /// where the step is the call `h(x)` or the write `x.f = 1`.
    fn diamond_step(call: bool) -> (FunctionIr, BlockId, InstrRef) {
        let mut f = F::new("diamond_step");
        let c = f.b.param("c");
        let ws = f.b.param("ws");
        let other = f.b.param("other");
        let x = f.b.local("x");
        let before = f.b.local("before");
        let after = f.b.local("after");
        let r = f.b.local("r");
        let bb0 = f.b.entry();
        let then_ = f.b.block();
        let else_ = f.b.block();
        let join = f.b.block();
        f.b.terminate(
            bb0,
            Terminator::Branch {
                cond: l(c),
                then_,
                else_,
            },
        );
        f.assign(then_, x, l(ws));
        f.assign(else_, x, l(other));
        f.b.terminate(then_, Terminator::Goto(join));
        f.b.terminate(else_, Terminator::Goto(join));
        f.read(join, before, ws, "f");
        if call {
            local_call(&mut f, join, r, vec![l(x)]);
        } else {
            f.write(
                join,
                x,
                "f",
                Operand::Const(ConstValue::Num("1".to_owned())),
            );
        }
        f.read(join, after, ws, "f");
        f.b.terminate(join, Terminator::Return(None));
        (
            f.finish(),
            join,
            InstrRef {
                block: join,
                index: 1,
            },
        )
    }

    fn labels(
        vn: &ValueNumbering,
        writes: &BTreeSet<(ValueId, Field)>,
    ) -> BTreeSet<(String, Field)> {
        writes
            .iter()
            .map(|(v, f)| (vn.label(*v).to_owned(), f.clone()))
            .collect()
    }

    /// (a) A summary write is the field-write path: the same phi-connected
    /// values get the same field writes, and a later read of an alias sees
    /// a new value. With no write the read is unchanged.
    #[test]
    fn a_summary_write_is_exactly_a_field_write() {
        let (direct, join, step) = diamond_step(false);
        let direct_vn = vn(&direct);
        let mut writes = pure();
        writes.writes.insert((Root::Param(0), field("f")));
        let (call, _, _) = diamond_step(true);
        let call_vn = number_with(&call, writes);
        let expected = labels(&direct_vn, &direct_vn.instr(step).unwrap().field_writes);
        assert!(!expected.is_empty());
        assert_eq!(
            labels(&call_vn, &call_vn.instr(step).unwrap().field_writes),
            expected
        );
        for vn in [&direct_vn, &call_vn] {
            assert_ne!(def(vn, join, 0), def(vn, join, 2), "ws.f after the write");
        }
        let pure_vn = number_with(&call, pure());
        assert!(pure_vn.instr(step).unwrap().field_writes.is_empty());
        assert_eq!(def(&pure_vn, join, 0), def(&pure_vn, join, 2));
        assert!(!pure_vn.instr(step).unwrap().opaque_call);
    }

    /// `r = h(ws, other); return r` in one block.
    fn straight(pre_escape: bool) -> (FunctionIr, BlockId, InstrRef, LocalId) {
        let mut f = F::new("straight");
        let ws = f.b.param("ws");
        let other = f.b.param("other");
        let holder = f.b.param("holder");
        let r = f.b.local("r");
        let t = f.b.local("t");
        let bb0 = f.b.entry();
        let mut index = 0;
        if pre_escape {
            f.write(bb0, holder, "y", l(other));
            index += 1;
        }
        local_call(&mut f, bb0, r, vec![l(ws), l(other)]);
        f.read(bb0, t, other, "g");
        f.b.terminate(bb0, Terminator::Return(Some(l(r))));
        (f.finish(), bb0, InstrRef { block: bb0, index }, r)
    }

    /// (b) Every escaped parameter's argument value is escaped.
    #[test]
    fn b_every_summary_escape_escapes_the_argument() {
        let (function, bb, call, _) = straight(false);
        let ws = |vn: &ValueNumbering| vn.param(0).unwrap();
        let mut escapes = pure();
        escapes.escapes.insert(Root::Param(0));
        let vn = number_with(&function, escapes);
        assert!(vn.instr(call).unwrap().escaped.contains(&ws(&vn)));
        assert!(vn.is_escaped_at_exit(bb, ws(&vn)));
        assert!(!vn.is_escaped_at_exit(bb, vn.param(1).unwrap()));
        let vn = number_with(&function, pure());
        assert!(!vn.instr(call).unwrap().escaped.contains(&ws(&vn)));
        assert!(!vn.is_escaped_at_exit(bb, ws(&vn)));
    }

    /// (c) Escaped values are clobbered if and only if the summary says so.
    #[test]
    fn c_clobber_iff_clobbers_escaped() {
        let (function, bb, call, _) = straight(true);
        let other = |vn: &ValueNumbering| vn.param(1).unwrap();
        let read = InstrRef {
            block: bb,
            index: call.index + 1,
        };
        let mut clobbers = pure();
        clobbers.clobbers_escaped = true;
        let clobbered = number_with(&function, clobbers);
        assert!(
            clobbered
                .instr(call)
                .unwrap()
                .clobbered
                .contains(&other(&clobbered))
        );
        let kept = number_with(&function, pure());
        assert!(kept.instr(call).unwrap().clobbered.is_empty());
        // A read of the escaped value after the call sees a new projection
        // only when it was clobbered.
        let value = |vn: &ValueNumbering| vn.label(vn.instr(read).unwrap().def.unwrap()).to_owned();
        assert_ne!(value(&clobbered), value(&kept));
        // Without a prior escape there is nothing to clobber.
        let (function, _, call, _) = straight(false);
        let mut clobbers = pure();
        clobbers.clobbers_escaped = true;
        assert!(
            number_with(&function, clobbers)
                .instr(call)
                .unwrap()
                .clobbered
                .is_empty()
        );
    }

    /// (d) The result is escaped unless every return is a constant or a
    /// fresh, unescaped allocation.
    #[test]
    fn d_result_escapes_unless_fresh() {
        let (function, bb, call, _) = straight(false);
        let vn = number_with(&function, pure());
        let result = vn.instr(call).unwrap().def.unwrap();
        assert!(!vn.is_escaped_at_exit(bb, result));
        let mut aliasing = pure();
        aliasing.fresh_result = false;
        let vn = number_with(&function, aliasing);
        let result = vn.instr(call).unwrap().def.unwrap();
        assert!(vn.is_escaped_at_exit(bb, result));
    }

    /// (e) A proven-asynchronous helper with any write or escape is a full
    /// opaque call; without them its summary applies.
    #[test]
    fn e_async_helper_with_effects_is_opaque() {
        let (function, bb, call, _) = straight(false);
        let ws = |vn: &ValueNumbering| vn.param(0).unwrap();
        let other = |vn: &ValueNumbering| vn.param(1).unwrap();
        for (awaits, proven) in [(true, Some(true)), (false, Some(false))] {
            let mut base = pure();
            base.awaits = awaits;
            base.runs_to_completion = proven;
            let vn = number_with(&function, base.clone());
            assert!(!vn.instr(call).unwrap().opaque_call, "{awaits} {proven:?}");
            assert!(!vn.is_escaped_at_exit(bb, other(&vn)));
            let mut writes = base.clone();
            writes.writes.insert((Root::Param(0), field("f")));
            let mut escapes = base;
            escapes.escapes.insert(Root::Param(0));
            for summary in [writes, escapes] {
                let vn = number_with(&function, summary);
                assert!(vn.instr(call).unwrap().opaque_call, "{awaits} {proven:?}");
                // An opaque call escapes every argument, not only parameter 0.
                assert!(vn.is_escaped_at_exit(bb, ws(&vn)));
                assert!(vn.is_escaped_at_exit(bb, other(&vn)));
            }
        }
        // The same effects on a synchronous helper apply precisely.
        let mut sync = pure();
        sync.escapes.insert(Root::Param(0));
        let vn = number_with(&function, sync);
        assert!(!vn.instr(call).unwrap().opaque_call);
        assert!(!vn.is_escaped_at_exit(bb, other(&vn)));
    }
}
