use super::*;
mod exceptions;
mod f5_construct;
mod loops;
mod require;
mod require_members;
mod require_origins;
mod switch;

fn lower(source: &str) -> Lowered {
    let path = RepoPath::new("src/workspace.ts").unwrap();
    let output = file(&path, source.as_bytes(), |_| SiteKind::Call).unwrap();
    for f in output.module.functions() {
        let map = &output.locations[f.key()];
        for block in f.block_ids() {
            let b = f.block(block).unwrap();
            for i in 0..b.instrs().len() {
                let at = Point::Instr(InstrRef {
                    block,
                    index: i as u32,
                });
                assert!(map.points.contains_key(&at));
            }
            assert!(map.points.contains_key(&Point::Terminator(block)));
        }
        for unsupported in f.unsupported() {
            let loc = map.points[&unsupported.at];
            assert!(loc.start < loc.end && loc.end as usize <= source.len());
        }
    }
    output
}

macro_rules! snapshot {
    ($name:ident,$src:expr) => {
        #[test]
        fn $name() {
            let output = lower($src);
            assert_eq!(
                output.module.to_text(),
                include_str!(concat!("../../../tests/ir/", stringify!($name), ".txt"))
            );
            assert_eq!(output, lower($src));
        }
    };
}
snapshot!(
    logic,
    r#"function logic(a,b,c){ const x=a&&b; const y=a||b; const z=!a; return c?x:y; }"#
);
snapshot!(
    conditions,
    r#"function control(a,b,c){if(!a || b && c) throw a; else return b; dead();}"#
);
snapshot!(
    imports,
    r#"import d,{guard as g} from 'p'; import * as ns from 'q'; import type {T} from 't';
async function ops(x,y){const v=await d.go(x); x["a"]=v; const a=x.a; const b=x[`a`]; await ns.check(a,b); return g([a,b,0xF,true,null,`ok`],{v,y});}"#
);
snapshot!(
    order,
    r#"function order(x,y,k){ x.m(x,x=y); x[k]=x=y; return [x,x=y]; }"#
);
snapshot!(
    closures,
    r#"import {check} from 'p'; function f(user){function check(x){return x;} check(user); const cb=()=>user; return new Box(cb);}"#
);
snapshot!(
    dynamic,
    r#"function dynamic(x,k,v){x[k](v); x["run"](v); const a=x[k]; x[k]=v; use(...v); return a;}"#
);
snapshot!(
    exits,
    r#"function exits(a){if(a)return a; g();} function neg(a,b){if(!a)b();return !a;}"#
);
snapshot!(
    shadow,
    r#"function values(x){const v=1;{let v=2;use(v)} return v;} function assoc(x){return x && use(x) || fallback();}"#
);
snapshot!(
    module,
    r#"function f(a){return (a as any).b!} f({b:"ok"});"#
);

fn instructions(f: &FunctionIr) -> impl Iterator<Item = &Instr> {
    f.blocks().iter().flat_map(|b| b.instrs())
}

#[test]
fn depth_is_local_and_inclusive() {
    // Body, return, n parentheses, literal = n + 3 edges below function.
    for (n, failed) in [(61, false), (62, true)] {
        let s = format!(
            "function deep(){{return {}1{};}}function ok(){{save()}}",
            "(".repeat(n),
            ")".repeat(n)
        );
        let out = lower(&s);
        let module = &out.module;
        assert_eq!(module.functions().len(), if failed { 1 } else { 2 });
        assert!(
            module
                .functions()
                .iter()
                .any(|f| f.key().qualified_symbol() == "ok"
                    && f.coverage() == FunctionCoverage::Complete)
        );
        let deep = &out.symbols.functions[1].key;
        assert_eq!(
            module.coverage().not_lowered.get(deep),
            failed.then_some(&UnknownCause::DepthCap)
        );
    }
}

#[test]
fn worker_lowers_on_the_calling_thread_and_recovers_per_file() {
    use std::{cell::RefCell, thread};

    let path = RepoPath::new("src/worker.ts").unwrap();
    let source = "\u{feff}function ok(){\r\n/*α*/ save();}";
    let reference = file(&path, source.as_bytes(), |_| SiteKind::Call).unwrap();
    thread::Builder::new()
        .stack_size(frontend::WORKER_STACK_SIZE)
        .spawn(move || {
            let worker = thread::current().id();
            let seen = RefCell::new(Vec::new());
            let classify = |call: &Call| {
                let name = call.site.callee_hint();
                seen.borrow_mut()
                    .push((thread::current().id(), name.to_owned()));
                if name == "fail" {
                    panic!("injected classification failure");
                }
                SiteKind::Call
            };
            assert_eq!(
                file_on_worker(&path, b"fail()", classify),
                Err(UnknownCause::FrontendPanic)
            );
            let result = file_on_worker(&path, source.as_bytes(), classify).unwrap();
            assert_eq!(result, reference);
            assert_eq!(
                seen.into_inner(),
                [(worker, "fail".into()), (worker, "save".into())]
            );
            for depth in [61, 62] {
                let deep = format!(
                    "function deep(){{return {}1{};}}",
                    "(".repeat(depth),
                    ")".repeat(depth)
                );
                let lowered = file_on_worker(&path, deep.as_bytes(), |_| SiteKind::Call).unwrap();
                let key = &lowered
                    .symbols
                    .functions
                    .iter()
                    .find(|f| f.key.qualified_symbol() == "deep")
                    .unwrap()
                    .key;
                assert_eq!(
                    lowered.module.coverage().not_lowered.get(key),
                    (depth == 62).then_some(&UnknownCause::DepthCap)
                );
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn batch_recovery_offsets_and_diagnostics() {
    let path = RepoPath::new("src/workspace.ts").unwrap();
    let source = "\u{feff}function f(x){\r\n/*α*/ save(x);}";
    let huge = vec![b' '; crate::prescan::MAX_BYTES + 1];
    let out = batch(
        &[
            (&path, b"const = ;"),
            (&path, b"let a; let a;"),
            (&path, &[255]),
            (&path, &huge),
            (&path, &[b'('; 1100]),
            (&path, b"panicHere()"),
            (&path, source.as_bytes()),
        ],
        |call| {
            assert_ne!(call.site.callee_hint(), "panicHere");
            SiteKind::Call
        },
    );
    use UnknownCause::*;
    for (i, why) in [
        ParseError,
        ParseError,
        SkippedFile,
        SkippedFile,
        DepthCap,
        FrontendPanic,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(out[i], Err(why));
    }
    let result = out[6].as_ref().unwrap();
    let site = &result.symbols.calls[0].site;
    let loc = result.locations[site.function()].sites[site];
    assert_eq!((loc.line, loc.column), (2, 8));
    assert_eq!(&source[loc.start as usize..loc.end as usize], "save(x)");
}

#[test]
fn unsupported_control_keeps_indexed_sinks() {
    for (statement, reason) in [
        (
            "switch(x){default: let y; case y: break}",
            Reason::ControlFlow,
        ),
        ("label: {delete x.y}", Reason::Expression),
        ("try{}catch{}finally{}", Reason::ExceptionHandling),
        ("x ??= 1;", Reason::Expression),
        ("const {a=1}=x;", Reason::Destructuring),
    ] {
        let s = format!("import {{save}} from 'db';function f(x){{{statement} save(x)}}");
        let out = lower(&s);
        let f = &out.module.functions()[0];
        assert!(
            f.blocks()
                .iter()
                .any(|b| b.terminator() == &Terminator::Unknown(reason)),
            "{s}"
        );
        let site = &out.symbols.calls.last().unwrap().site;
        assert_eq!(site.callee_hint(), "save");
        assert!(out.locations[f.key()].sites.contains_key(site));
        assert!(instructions(f).all(|i| !matches!(i, Instr::Call { .. })));
    }
    let generator = lower("function* gen(x){yield x}");
    assert_eq!(
        generator.module.functions()[0].unsupported()[0].reason,
        Reason::Generator
    );
}

#[test]
fn computed_and_spread_do_not_authorize_import_guards() {
    let src =
        "import * as ns from 'p';function f(x,y){ns.guard(x,y);ns['guard'](x,y);ns.guard(...x,y);}";
    let path = RepoPath::new("a.ts").unwrap();
    let out = file(&path, src.as_bytes(), |_| SiteKind::Guard).unwrap();
    assert!(
        out.symbols
            .calls
            .iter()
            .all(|c| matches!(c.resolved, Some(Callee::Import { .. })))
    );
    let f = &out.module.functions()[0];
    let calls = instructions(f)
        .filter_map(|i| {
            if let Instr::Call { callee, .. } = i {
                Some(callee)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    assert!(matches!(
        calls.as_slice(),
        [
            Callee::Import { .. },
            Callee::Dynamic(_),
            Callee::Opaque { .. }
        ]
    ));
    assert_eq!(
        out.locations[f.key()].spread[&out.symbols.calls[2].site],
        [0]
    );
    let dynamic = lower("function f(x,k,v){x[k]=v;}");
    let f = &dynamic.module.functions()[0];
    assert!(
        matches!(instructions(f).next(),Some(Instr::Unsupported{reason:Reason::ComputedWrite,operands,..}) if operands==&f.params().iter().copied().map(Operand::Local).collect::<Vec<_>>())
    );
}

#[test]
fn dynamic_code_commonjs_and_this_have_explicit_sites() {
    // The original direct form terminates at eval. All four source sites
    // survive, but only eval can execute on a modeled path.
    let direct = lower("function f(x){eval(x); Function(x); require('a'); this.run(x);}");
    let f = &direct.module.functions()[0];
    assert_eq!(direct.locations[f.key()].sites.len(), 4);
    assert_eq!(
        f.blocks()[0].terminator(),
        &Terminator::Unknown(Reason::DynamicCode)
    );
    assert!(matches!(f.blocks()[0].instrs(),[
        Instr::Unsupported{reason:Reason::DynamicCode,operands,..},
        Instr::Call{callee:Callee::Dynamic(_),..}
    ] if operands==&[Operand::Local(f.params()[0])]));
    // Indirect eval cannot rebind the caller's locals. Keep the full
    // four-operation evidence and both dynamic calls in that control.
    let out = lower("function f(x){(0,eval)(x); Function(x); require('a'); this.run(x);}");
    let f = &out.module.functions()[0];
    assert_eq!(
        f.unsupported().iter().map(|s| s.reason).collect::<Vec<_>>(),
        [
            Reason::DynamicCode,
            Reason::DynamicCode,
            Reason::Expression,
            Reason::Expression
        ]
    );
    assert_eq!(
        instructions(f)
            .filter(|i| matches!(
                i,
                Instr::Call {
                    callee: Callee::Dynamic(_),
                    ..
                }
            ))
            .count(),
        2
    );
    // The TypeScript parser diagnoses with in strict module code.
    let path = RepoPath::new("a.ts").unwrap();
    assert_eq!(
        file(&path, b"function f(x){with(x){save(x)}}", |_| {
            SiteKind::Call
        }),
        Err(UnknownCause::ParseError)
    );
}

#[test]
fn nested_writes_and_free_values_do_not_become_parameters() {
    for s in [
        "function f(x,y){return ()=>x=y}",
        "function f(x,y){const cb=()=>x; x=y; return cb}",
    ] {
        let out = lower(s);
        let f = &out.module.functions()[0];
        assert_eq!(f.params().len(), 2);
        assert_eq!(
            f.blocks()[0].terminator(),
            &Terminator::Unknown(Reason::Expression)
        );
        assert!(!out.locations[f.key()].captures.is_empty());
        let closure = &out.module.functions()[1];
        assert!(closure.params().is_empty());
        assert_eq!(
            closure.blocks()[0].terminator(),
            &Terminator::Unknown(Reason::Expression)
        );
    }
}

#[test]
fn shadowed_mutated_and_nested_calls_keep_their_own_sites() {
    let out = lower("function f(x,y){let g=()=>x; g=y; g(x); factory()();}");
    let f = &out.module.functions()[0];
    let calls = instructions(f)
        .filter_map(|i| match i {
            Instr::Call { callee, site, .. } => Some((callee, site)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(calls.len(), 3);
    assert!(matches!(calls[0].0, Callee::Dynamic(_)));
    assert_eq!(calls[1].1.callee_hint(), "factory");
    assert_ne!(calls[1].1, calls[2].1);
    let sites = &out.locations[f.key()].sites;
    assert_eq!(sites[calls[1].1].start, sites[calls[2].1].start);
    assert!(sites[calls[1].1].end < sites[calls[2].1].end);
}

#[test]
fn policy_context_loader_and_entrypoint_inputs_are_retained() {
    // Policy, context rules and checked-loader exemptions belong to verify.
    // CP1a can distinguish module and non-entrypoint calls without guessing.
    let out = lower(
        "import {load,save} from 'db';function helper(user,id){const ws=load(user,id);opaque(user,ws);save(ws)} save(1);",
    );
    let f = &out.module.functions()[1];
    assert_eq!(
        out.module.functions()[0].key().qualified_symbol(),
        "<module>"
    );
    assert_eq!(f.key().qualified_symbol(), "helper");
    assert_eq!(f.params().len(), 2);
    let calls = instructions(f)
        .filter_map(|i| match i {
            Instr::Call { callee, args, .. } => Some((callee, args.len())),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(matches!(
        calls.as_slice(),
        [
            (Callee::Import { .. }, 2),
            (Callee::Opaque { .. }, 2),
            (Callee::Import { .. }, 1)
        ]
    ));
    let decorated = lower("class C { @dec run(x){ save(x) } }");
    let key = &decorated.symbols.functions[1].key;
    assert_eq!(
        decorated.module.coverage().not_lowered[key],
        UnknownCause::UnmodeledDecorator
    );
    assert_eq!(decorated.locations[key].decorators.len(), 1);
    assert_eq!(decorated.locations[key].sites.len(), 1);
}

#[test]
fn sql_inputs_remain_for_binding_and_assumptions_stay_downstream() {
    // SQL syntax, table coverage, key/placeholder binding and assumptions
    // about getters, proxies and monkey patches belong to A8 and verify.
    let out = lower(
        r#"import {db} from "p";function run(x,ids,i,sql){
        db.query("UPDATE t SET n=$1 WHERE id=$2", [x]);
        db.query("UPDATE other SET n=$1 WHERE id=$2 OR active", [x,ids[i]]);
        db.query(`UPDATE t SET n=${x}`, [x]); db.query("UPDATE " + x, [x]);
        db.query(sql,[x.id]);
    }"#,
    );
    let f = &out.module.functions()[0];
    let query = instructions(f)
        .filter_map(|i| {
            if let Instr::Call { args, .. } = i {
                args.first()
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(query.len(), 5);
    assert!(matches!(query[0],Operand::Const(ConstValue::Str(s)) if s.ends_with("id=$2")));
    assert!(matches!(query[1],Operand::Const(ConstValue::Str(s)) if s.contains(" OR ")));
    assert!(query[2..].iter().all(|v| matches!(v, Operand::Local(_))));
    assert_eq!(out.locations[f.key()].non_literal_strings.len(), 2);
    assert!(
        f.unsupported()
            .iter()
            .any(|u| u.reason == Reason::ComputedRead)
    );
    assert!(
        instructions(f).any(|i| matches!(i,Instr::FieldRead{field,..} if field.as_str()=="id"))
    );
}

#[test]
fn computed_receiver_and_key_are_evaluated_once_before_arguments() {
    let output = lower("function f(x,y){return x[key(x=y)](first(),second());}");
    let f = &output.module.functions()[0];
    let instrs = f.blocks()[0].instrs();
    assert_eq!(instrs.len(), 7);
    let Instr::Assign {
        dst: saved,
        src: Operand::Local(base),
    } = instrs[0]
    else {
        panic!("receiver copy")
    };
    assert_eq!(base, f.params()[0]);
    assert!(
        matches!(instrs[1],Instr::Assign{dst,src:Operand::Local(src)} if dst==base && src==f.params()[1])
    );
    let calls = instructions(f)
        .filter_map(|i| match i {
            Instr::Call { site, .. } => Some(site.callee_hint()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(calls, ["key", "first", "second", "<dynamic>"]);
    let Instr::Call { dst: key, .. } = instrs[2] else {
        panic!("computed key")
    };
    let Instr::Unsupported {
        reason: Reason::ComputedCallee,
        dst: Some(target),
        ref operands,
    } = instrs[3]
    else {
        panic!("computed read")
    };
    assert_eq!(operands, &[Operand::Local(saved), Operand::Local(key)]);
    assert!(
        matches!(&instrs[6],Instr::Call{callee:Callee::Dynamic(Operand::Local(c)),args,..} if *c==target && args.len()==2)
    );
}

#[test]
fn typed_assignment_and_array_index_are_static() {
    let output = lower("function f(x){const a=x[0];(x.a as any)=a; x! = a; return x[0];}");
    let f = &output.module.functions()[0];
    assert_eq!(f.coverage(), FunctionCoverage::Complete);
    assert_eq!(
        instructions(f)
            .filter(|i| matches!(i,Instr::FieldRead{field,..} if field.as_str()=="0"))
            .count(),
        2
    );
    assert!(
        instructions(f).any(|i| matches!(i,Instr::FieldWrite{field,..} if field.as_str()=="a"))
    );
}

#[test]
fn unsupported_choice_keeps_earlier_effects_and_closes_open_arms() {
    let output = lower("function f(x){start(); if(x){const y=x ? x?.m(x ??= 1) : x;} save(x)}");
    let f = &output.module.functions()[0];
    assert!(
        matches!(&f.blocks()[0].instrs()[0],Instr::Call{site,..} if site.callee_hint()=="start")
    );
    assert!(f.blocks().iter().all(|b| matches!(
        b.terminator(),
        Terminator::Branch { .. } | Terminator::Unknown(Reason::Expression)
    )));
    assert!(
        output.locations[f.key()]
            .sites
            .keys()
            .any(|s| s.callee_hint() == "save")
    );
}

#[test]
fn independent_join_twin_preserves_exact_guard_binding() {
    for (other, expected) in [("else {await g(b,a)}", 2), ("", 1)] {
        let source = format!(
            "import {{guard as g, save}} from 'p'; async function f(a,b,c){{if(c){{await g(a,b)}}{other} await save(b)}}"
        );
        let out = file(
            &RepoPath::new("t.mts").unwrap(),
            source.as_bytes(),
            |call| match &call.resolved {
                Some(Callee::Import {
                    specifier,
                    imported_name,
                    member_path,
                }) if specifier == "p" && member_path.is_empty() => match imported_name.as_str() {
                    "guard" => SiteKind::Guard,
                    "save" => SiteKind::Sink,
                    _ => SiteKind::Call,
                },
                _ => SiteKind::Call,
            },
        )
        .unwrap();
        let f = &out.module.functions()[0];
        assert_eq!(f.coverage(), FunctionCoverage::Complete);
        assert_eq!(
            instructions(f)
                .filter(|i| matches!(i,Instr::Call{site,..} if site.kind()==SiteKind::Guard))
                .count(),
            expected
        );
        assert_eq!(
            instructions(f)
                .filter(|i| matches!(i, Instr::Await { .. }))
                .count(),
            expected + 1
        );
        let join = f.blocks().last().unwrap();
        assert!(matches!(&join.instrs()[0],Instr::Call{site,..} if site.kind()==SiteKind::Sink));
    }
}

mod regression;

fn literal(out: &Lowered, call: usize, slot: usize) -> Option<LiteralArg> {
    let site = &out.symbols.calls[call].site;
    let map = &out.locations[site.function()];
    let arg = *map.literals.get(site)?.get(&slot)?;
    let f = out
        .module
        .functions()
        .iter()
        .find(|f| f.key() == site.function())
        .unwrap();
    assert!(arg.matches(f, site, slot));
    Some(arg)
}

fn array_at(out: &Lowered, call: usize, slot: usize) -> InstrRef {
    let LiteralKind::DenseArray(at) = literal(out, call, slot).unwrap().kind else {
        panic!("expected array")
    };
    at
}

#[test]
fn literal_syntax_survives_wrappers_but_not_sequences_or_references() {
    let out = lower(
        r#"import {run} from 'p'; function f(x){
        const sql="s", a=[x];
        run(("s" as string)!, (([x] as const) satisfies readonly unknown[]));
        run(`s`,<unknown[]>[x]);
        run(sql,a);
        run((0,"s"),(0,[x]));
        run(`s${x}`,[...a,x]);
        run("s"+x,[x,...a]);
        run(...a,"s",[x]);
    }"#,
    );
    for i in 0..2 {
        assert_eq!(literal(&out, i, 0).unwrap().kind, LiteralKind::String);
        array_at(&out, i, 1);
    }
    for i in 2..7 {
        for slot in 0..3 {
            assert_eq!(literal(&out, i, slot), None);
        }
    }
    let site = &out.symbols.calls[6].site;
    assert_eq!(out.locations[site.function()].spread[site], [0]);
}

#[test]
fn nested_array_calls_use_classified_sites_and_exact_allocations() {
    let src = r#"import {run} from 'p'; function f(x,y){run("a",[run("b",[x])],[y]);run("c",[]);}"#;
    let out = file(&RepoPath::new("a.ts").unwrap(), src.as_bytes(), |_| {
        SiteKind::Sink
    })
    .unwrap();
    for (i, c) in out.symbols.calls.iter().enumerate() {
        assert_eq!(c.site.kind(), SiteKind::Sink);
        assert_eq!(c.site.ordinal(), i as u32);
        assert_eq!(
            literal(&out, i, 0).unwrap().call,
            literal(&out, i, 1).unwrap().call
        );
    }
    let f = &out.module.functions()[0];
    for (i, slot, source) in [
        (0, 1, r#"[run("b",[x])]"#),
        (0, 2, "[y]"),
        (1, 1, "[x]"),
        (2, 1, "[]"),
    ] {
        let at = array_at(&out, i, slot);
        let loc = out.locations[f.key()].points[&Point::Instr(at)];
        assert_eq!(&src[loc.start as usize..loc.end as usize], source);
    }
    assert!(literal(&out, 1, 0).unwrap().call.index < array_at(&out, 0, 1).index);
}

#[test]
fn failed_outer_call_keeps_only_emitted_inner_literal_links() {
    let out = lower(
        r#"import {run} from 'p';function f(x){run("s",[x],run("inner",[x]),[,x]);run("later",[x]);}"#,
    );
    let f = &out.module.functions()[0];
    let map = &out.locations[f.key()];
    assert_eq!(map.sites.len(), 3);
    assert_eq!(map.literals.len(), 1);
    assert_eq!(literal(&out, 0, 0), None);
    assert_eq!(literal(&out, 0, 1), None);
    assert_eq!(literal(&out, 1, 0).unwrap().kind, LiteralKind::String);
    array_at(&out, 1, 1);
    assert_eq!(literal(&out, 2, 1), None);
    assert_eq!(out.symbols.calls[2].site.ordinal(), 2);
}

#[test]
fn literal_allocations_retain_early_values_across_writes() {
    let out = lower(
        r#"import {run} from 'p';function f(x,y,obj){run([x,x=y],[obj.id,obj.id=y],[x],x=obj.id);}"#,
    );
    let f = &out.module.functions()[0];
    let instrs = f.block(array_at(&out, 0, 0).block).unwrap().instrs();
    let x = f.params()[0];
    let y = f.params()[1];
    let Instr::Assign {
        dst: copy,
        src: Operand::Local(first),
    } = instrs[0]
    else {
        panic!("expected protected read")
    };
    assert_eq!(first, x);
    assert!(matches!(instrs[1],Instr::Assign {dst,src:Operand::Local(src)} if dst==x && src==y));
    let Instr::FieldRead { dst: field, .. } = instrs[3] else {
        panic!("expected projection")
    };
    assert!(matches!(instrs[4], Instr::FieldWrite { .. }));
    for (slot, index, want) in [
        (0, 2, vec![copy, x]),
        (1, 5, vec![field, y]),
        (2, 6, vec![x]),
    ] {
        let at = array_at(&out, 0, slot);
        assert_eq!(at.index, index);
        let Instr::Alloc {
            kind: AllocKind::Array(values),
            ..
        } = &instrs[index as usize]
        else {
            panic!("expected allocation")
        };
        assert_eq!(
            *values,
            want.into_iter().map(Operand::Local).collect::<Vec<_>>()
        );
    }
    assert!(matches!(instrs[8],Instr::Assign{dst,..} if dst==x));
    assert_eq!(literal(&out, 0, 2).unwrap().call.index, 9);
}
