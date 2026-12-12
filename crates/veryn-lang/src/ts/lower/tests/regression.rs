//! Inert source twins for lowering boundaries. The index must survive every
//! stopped path so the verifier can account for sinks without trusting it.
use super::*;

fn candidate(body: &str) -> Lowered {
    lower(&format!(
        "import {{guard,save}} from 'p'; async function f(user,ws,other,c){{{body}}}"
    ))
}

fn stopped(out: &Lowered, reason: Reason) {
    let f = &out.module.functions()[0];
    assert!(
        f.blocks()
            .iter()
            .any(|b| b.terminator() == &Terminator::Unknown(reason)),
        "{}",
        out.module.to_text()
    );
    assert!(
        out.locations[f.key()]
            .sites
            .keys()
            .any(|s| s.callee_hint() == "save")
    );
    assert!(
        !instructions(f).any(|i| matches!(i,Instr::Call{site,..} if site.callee_hint()=="save"))
    );
}

#[test]
fn capture_follows_allocation_order_including_block_vars() {
    for init in [
        "function edit(){x.a=1} var x=ws;",
        "var x; x=ws; function edit(){x.a=1}",
        "ws=other; function edit(){ws.a=1}",
        "var ws=other; function edit(){ws.a=1}",
        "const edit=()=>{x.a=1}; var x=ws;",
        "var x; const edit=()=>{x.a=1}; var x=ws;",
        "const edit=()=>{x.a=1}; {var x=ws}",
        "const edit=()=>{x.a=1}; if(c){var x=ws}",
    ] {
        let out = candidate(&format!("{init} await guard(user,ws);edit();save(ws)"));
        stopped(&out, Reason::Expression);
        let f = &out.module.functions()[0];
        assert!(instructions(f).any(|i|matches!(i,Instr::Alloc{kind:AllocKind::Closure{captures,..},..} if captures.len()==1)));
        assert_eq!(out.locations[f.key()].captures.len(), 1);
    }
}

#[test]
fn stable_closures_keep_escape_inputs_and_calls() {
    for init in [
        "const x=ws;",
        "var x=ws;",
        "{var x=ws;}",
        "var x=ws; var x;",
    ] {
        let out = candidate(&format!(
            "{init}const edit=()=>{{x.a=1}}; await guard(user,ws);edit();save(ws)"
        ));
        let f = &out.module.functions()[0];
        assert_eq!(f.coverage(), FunctionCoverage::Complete);
        let slot = instructions(f)
            .find_map(|i| match i {
                Instr::Assign {
                    dst,
                    src: Operand::Local(ws),
                } if *ws == f.params()[1] => Some(*dst),
                _ => None,
            })
            .unwrap();
        assert!(instructions(f).any(|i|matches!(i,Instr::Alloc{kind:AllocKind::Closure{captures,..},..} if captures==&[slot])));
        assert_eq!(
            instructions(f)
                .filter(|i| matches!(i, Instr::Call { .. }))
                .count(),
            3
        );
    }
}

#[test]
fn block_var_initialized_once_before_branch_and_not_in_nested_owner() {
    let out = candidate("if(c){var x=ws}else{var x=other} function inner(){var y=1} save(x)");
    let f = &out.module.functions()[0];
    assert_eq!(f.coverage(), FunctionCoverage::Complete);
    let Instr::Assign {
        dst,
        src: Operand::Const(ConstValue::Undefined),
    } = f.blocks()[0].instrs()[0]
    else {
        panic!("function-scoped slot")
    };
    assert_eq!(instructions(f).filter(|i| i.dst() == Some(dst)).count(), 3);
    assert!(!f.locals().contains(&LocalName::Source("y".into())));
    assert!(
        instructions(f).any(|i| matches!(i,Instr::Call{args,..} if args==&[Operand::Local(dst)]))
    );
}

#[test]
fn direct_eval_stops_alias_reuse_before_and_after_guards() {
    for body in [
        "let alias=ws; eval('alias=other'); await guard(user,ws); save(alias)",
        "let alias=ws; await guard(user,ws); (eval)('ws.a=1'); save(ws)",
        "let alias=ws; await guard(user,ws); eval(c); save(ws)",
    ] {
        let out = candidate(body);
        stopped(&out, Reason::DynamicCode);
        let f = &out.module.functions()[0];
        let operands = instructions(f)
            .find_map(|i| match i {
                Instr::Unsupported {
                    reason: Reason::DynamicCode,
                    operands,
                    ..
                } => Some(operands),
                _ => None,
            })
            .unwrap();
        assert_eq!(operands.len(), 5);
        assert!(
            f.params()
                .iter()
                .all(|p| operands.contains(&Operand::Local(*p)))
        );
        assert!(
            out.locations[f.key()]
                .sites
                .keys()
                .any(|site| site.callee_hint() == "guard")
        );
    }
    for code in ["(0,eval)(c)", "ws.eval(c)", "other(c)", "Function(c)"] {
        let out = candidate(&format!("{code};save(ws)"));
        let f = &out.module.functions()[0];
        assert_eq!(f.blocks()[0].terminator(), &Terminator::Return(None));
        assert!(
            instructions(f).any(|i| matches!(i,Instr::Call{site,..} if site.callee_hint()=="save"))
        );
    }
}

#[test]
fn decorator_ranges_follow_only_affected_functions() {
    for (declaration, expected) in [
        ("@cls class C { run(user,ws){save(ws)} }", vec!["@cls"]),
        (
            "class C { @field run=async(user,ws)=>{save(ws)} }",
            vec!["@field"],
        ),
        ("@cls class C { run=(user,ws)=>{save(ws)} }", vec!["@cls"]),
        ("class C { run(@param user,ws){save(ws)} }", vec!["@param"]),
        (
            "@cls class C { @meth run(@param user,ws){save(ws)} }",
            vec!["@cls", "@meth", "@param"],
        ),
    ] {
        let source = format!("{declaration} function plain(){{return 1}}");
        let out = lower(&source);
        let key = &out.symbols.functions[1].key;
        assert_eq!(key.qualified_symbol(), "C::run");
        assert_eq!(
            out.module.coverage().not_lowered[key],
            UnknownCause::UnmodeledDecorator
        );
        let map = &out.locations[key];
        assert_eq!(map.sites.len(), 1);
        assert_eq!(
            map.decorators
                .iter()
                .map(|l| &source[l.start as usize..l.end as usize])
                .collect::<Vec<_>>(),
            expected
        );
        assert!(
            out.module
                .functions()
                .iter()
                .any(|f| f.key().qualified_symbol() == "plain"
                    && f.coverage() == FunctionCoverage::Complete)
        );
    }
    let out = lower("class C { @field run=()=>1; plain(){return 2} }");
    assert_eq!(
        out.module.functions()[0].key().qualified_symbol(),
        "C::plain"
    );
}

#[test]
fn runtime_classes_stop_while_ambient_declarations_erase() {
    for prefix in ["", "export ", "export default "] {
        let source = format!("{prefix}class C extends base(){{static {{save(1)}}}} later()");
        let out = lower(&source);
        stopped(&out, Reason::ControlFlow);
        let f = &out.module.functions()[0];
        assert_eq!(out.locations[f.key()].sites.len(), 3);
        let span = out.locations[f.key()].points[&Point::Terminator(f.entry())];
        assert!(source[span.start as usize..span.end as usize].contains("class C"));
    }
    let no_call = lower("export default class C {static {x=1}}");
    assert_eq!(
        no_call.module.functions()[0].blocks()[0].terminator(),
        &Terminator::Unknown(Reason::ControlFlow)
    );
    for prefix in ["", "export "] {
        for decl in [
            "declare class C {}",
            "declare enum E {A}",
            "declare namespace NS { function g():void }",
        ] {
            let out = lower(&format!("{prefix}{decl} save(1)"));
            let f = &out.module.functions()[0];
            assert_eq!(f.coverage(), FunctionCoverage::Complete);
            assert!(
                matches!(f.blocks()[0].instrs(),[Instr::Call{site,..}] if site.callee_hint()=="save")
            );
        }
    }
}

#[test]
fn numeric_member_names_normalize_without_rewriting_operands() {
    let out =
        lower("function f(o){const a=o[0x1];const b=o[1.0];const c=o[1e0];o[0b1]=a;return o['1']}");
    let f = &out.module.functions()[0];
    assert_eq!(f.coverage(), FunctionCoverage::Complete);
    assert_eq!(instructions(f).filter(|i|matches!(i, Instr::FieldRead{field,..}|Instr::FieldWrite{field,..} if field.as_str()=="1")).count(),5);
    let out = lower("function f(o,k){o[k]=o[1e0];o[0x1]();return 0b1}");
    let f = &out.module.functions()[0];
    assert_eq!(
        f.unsupported().iter().map(|s| s.reason).collect::<Vec<_>>(),
        [Reason::ComputedWrite, Reason::ComputedCallee]
    );
    assert!(
        matches!(f.blocks()[0].terminator(),Terminator::Return(Some(Operand::Const(ConstValue::Num(v)))) if v=="0b1")
    );
}

#[test]
fn uninitialized_lexical_bindings_stop_before_reads_writes_and_calls() {
    for body in [
        "save(x);let x=other",
        "await guard(user,x);save(x);let x=other",
        "x=other;save(ws);let x",
        "run();save(ws);const run=()=>{}",
        "let x=x;save(x)",
        "{save(ws);const ws=other}",
    ] {
        stopped(&candidate(body), Reason::ControlFlow);
    }
    for body in [
        "run(); save(ws); function run(){}",
        "const run=()=>{};run();save(ws)",
        "let x; x=ws;save(x)",
        "save(x);var x=ws",
    ] {
        let out = candidate(body);
        let f = &out.module.functions()[0];
        assert_eq!(f.coverage(), FunctionCoverage::Complete);
        assert!(
            instructions(f).any(|i| matches!(i,Instr::Call{site,..} if site.callee_hint()=="save"))
        );
    }
}

#[test]
fn nested_eval_stops_enclosing_path_with_escape_evidence() {
    for init in [
        "const edit=(text)=>eval(text)",
        "function edit(text=eval(c)){}",
        "const edit=()=>{function inner(){(eval as any)(c)}}",
        "const obj={edit(){eval(c)}}",
        "const edit=()=>{void alias;eval(c)}",
    ] {
        let out = candidate(&format!(
            "let alias=ws; {init}; await guard(user,ws);save(alias)"
        ));
        stopped(&out, Reason::DynamicCode);
        let f = &out.module.functions()[0];
        assert!(instructions(f).any(|i|matches!(i, Instr::Alloc{kind:AllocKind::Closure{captures,..},..} if captures.contains(&f.params()[1]))));
        assert!(out.locations[f.key()].captures.len() >= f.params().len());
        assert!(
            out.locations
                .values()
                .any(|m| !m.sites.is_empty() && m.definition != out.locations[f.key()].definition)
        );
    }
}

#[test]
fn indirect_eval_and_unrelated_functions_leave_parent_complete() {
    for init in [
        "const edit=(text)=>(0,eval)(text)",
        "const edit=(text)=>text.eval()",
        "function edit(text){return text}",
    ] {
        let out = candidate(&format!("{init};edit(c);save(ws)"));
        assert_eq!(
            out.module.functions()[0].coverage(),
            FunctionCoverage::Complete
        );
    }
    let out = lower("function other(x){eval(x)} function f(ws){save(ws)}");
    assert!(
        out.module.functions().iter().any(
            |f| f.key().qualified_symbol() == "f" && f.coverage() == FunctionCoverage::Complete
        )
    );
}

#[test]
fn hoisted_undefined_is_readable_but_not_callable() {
    for body in [
        "run();save(ws);var run=()=>{}",
        "new run();save(ws);var run=function(){}",
        "if(c){var run=()=>{}}else{run();save(ws)}",
    ] {
        let out = candidate(body);
        stopped(&out, Reason::ControlFlow);
        let f = &out.module.functions()[0];
        assert_eq!(out.locations[f.key()].sites.len(), 2);
        assert!(!instructions(f).any(|i| matches!(i, Instr::Call { .. })));
    }
    let out = candidate("save(run);var run=()=>{}");
    assert_eq!(
        out.module.functions()[0].coverage(),
        FunctionCoverage::Complete
    );
}

#[test]
fn var_calls_use_only_current_closure() {
    for init in [
        "var run=()=>{};var run=other",
        "if(c){var run=()=>{}}",
        "if(c){var run=()=>{}}else{var run=other}",
        "function run(){} var run=other",
        "var run=()=>{}; c && (run=other)",
    ] {
        let out = candidate(&format!("{init};run(ws)"));
        let f = &out.module.functions()[0];
        assert!(
            instructions(f).any(|i| matches!(
                i,
                Instr::Call {
                    callee: Callee::Dynamic(_),
                    ..
                }
            )),
            "{}",
            out.module.to_text()
        );
    }
    for init in [
        "var run=()=>{};var run;",
        "function run(){}",
        "var run=()=>{};if(c){save(ws)}",
    ] {
        let out = candidate(&format!("{init} run()"));
        assert!(instructions(&out.module.functions()[0]).any(|i| matches!(
            i,
            Instr::Call {
                callee: Callee::Local(_),
                ..
            }
        )));
    }
    let out = candidate("var run=()=>{};run();var run=()=>1;run()");
    let mut calls = instructions(&out.module.functions()[0]).filter_map(|i| match i {
        Instr::Call { callee, .. } => Some(callee),
        _ => None,
    });
    for key in out.symbols.functions.iter().skip(2) {
        let callee = calls.next().unwrap();
        assert!(matches!(callee, Callee::Dynamic(_)) || callee == &Callee::Local(key.key.clone()));
    }
    assert!(calls.next().is_none());
}

#[test]
fn accessor_decorators_preserve_sites_and_exclude_nested_functions() {
    for (prefix, member) in [("@cls ", ""), ("", "@dec ")] {
        for value in [
            "()=>{save(1);function inner(){}}",
            "function(){save(1);function inner(){}}",
        ] {
            let source = format!("{prefix}class C {{ {member}accessor run = {value} }}");
            let out = lower(&source);
            let key = &out.symbols.functions[1].key;
            assert_eq!(
                out.module.coverage().not_lowered[key],
                UnknownCause::UnmodeledDecorator
            );
            let map = &out.locations[key];
            assert_eq!(map.sites.len(), 1);
            assert_eq!(map.decorators.len(), 1);
            let loc = map.decorators[0];
            assert_eq!(
                &source[loc.start as usize..loc.end as usize],
                format!("{prefix}{member}").trim()
            );
            assert!(
                out.module
                    .functions()
                    .iter()
                    .any(|f| f.key() == &out.symbols.functions[2].key
                        && f.coverage() == FunctionCoverage::Complete)
            );
        }
    }
    let out = lower("class C { accessor run = ()=>{save(1)} }");
    assert!(out.module.coverage().not_lowered.is_empty());
}
