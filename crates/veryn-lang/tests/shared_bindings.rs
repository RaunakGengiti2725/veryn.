use std::collections::BTreeSet;
use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    ir::{AllocKind, ConstValue, FunctionIr, Instr, InstrRef, Operand},
};
use veryn_lang::{
    shared::lower::{Lowered, lower},
    ts::lower::{LiteralArg, LiteralKind},
    universal::Grammar::{self, Python, Tsx, Typescript},
};

const ALL: [Grammar; 3] = [Typescript, Tsx, Python];

fn unit(g: Grammar, code: &str) -> Lowered {
    let (file, src) = match g {
        Python => ("x.py", format!("def run(a,b,c,args):\n {code}")),
        _ => (
            if g == Tsx { "x.tsx" } else { "x.ts" },
            format!("function run(a,b,c,args){{{code}}}"),
        ),
    };
    lower(g, &RepoPath::new(file).unwrap(), src.as_bytes()).unwrap()
}

fn body(u: &Lowered) -> &FunctionIr {
    assert!(u.gaps.is_empty(), "{:?}", u.gaps);
    &u.bodies.iter().find(|b| b.owner == Some(0)).unwrap().ir
}

fn instr(f: &FunctionIr, at: InstrRef) -> &Instr {
    &f.block(at.block).unwrap().instrs()[at.index as usize]
}

fn rejected(g: Grammar, code: &str, token: &str) {
    let u = unit(g, code);
    let gap = u
        .gaps
        .iter()
        .find(|x| x.owner == Some(0))
        .unwrap_or_else(|| panic!("{g:?} {code}: {:?}", u.bodies));
    assert_eq!(gap.cause, UnknownCause::UnsupportedConstruct);
    let start = if g == Python {
        "def run(a,b,c,args):\n ".len()
    } else {
        "function run(a,b,c,args){".len()
    } + code.find(token).unwrap();
    let op = &u.inventory.mapped.operations[gap.operation.unwrap()];
    assert_eq!(
        op.span,
        start..start + token.len(),
        "{g:?} {code} {}",
        op.syntax
    );
    assert_eq!(gap.location.offset, start);
    assert!(u.bodies.iter().all(|b| b.owner.is_none()
        && b.ir.blocks().iter().all(|block| {
            block
                .instrs()
                .iter()
                .all(|i| !matches!(i, Instr::Alloc { .. }))
        })));
    assert!(u.sites.iter().all(Option::is_none));
    assert!(u.literals.is_empty());
}

fn ordered(g: Grammar, expr: &str, n: usize) {
    let u = unit(g, &format!("q({expr})"));
    let f = body(&u);
    let mut values = vec![];
    let mut arrays = vec![];
    for i in f.blocks().iter().flat_map(|b| b.instrs()) {
        match i {
            Instr::Assign {
                dst,
                src: Operand::Local(src),
            } => {
                assert_eq!(*src, f.params()[values.len()]);
                values.push(Operand::Local(*dst));
            }
            Instr::Alloc {
                kind: AllocKind::Array(items),
                ..
            } => arrays.push(items),
            _ => {}
        }
    }
    assert_eq!(values.len(), n);
    assert_eq!(arrays, [&values]);
    assert!(matches!(
        u.literals[&0][&0].kind,
        LiteralKind::DenseArray(_)
    ));
}

#[test]
fn tuple_literals_lower_to_dense_arrays() {
    for (expr, n) in [("(a, b)", 2), ("(a,)", 1), ("()", 0)] {
        ordered(Python, expr, n);
    }
    let u = unit(Python, "q((a))");
    let f = body(&u);
    assert!(u.literals.is_empty());
    assert!(
        matches!(f.blocks()[0].instrs(),[Instr::Assign{dst,src:Operand::Local(src)},Instr::Call{args,..}] if *src==f.params()[0] && args==&[Operand::Local(*dst)])
    );
}

#[test]
fn array_and_list_literals_keep_source_order() {
    for g in ALL {
        ordered(g, "[a, b, c]", 3);
    }
}

#[test]
fn spreads_holes_and_comprehensions_never_alloc() {
    for g in [Typescript, Tsx] {
        for expr in ["[...args]", "[a, , b]"] {
            rejected(g, &format!("q({expr})"), "[");
        }
    }
    for (expr, token) in [
        ("[*args]", "["),
        ("(*args,)", "*"),
        ("[x for x in args]", "["),
        ("(x for x in args)", "for x in args"),
    ] {
        rejected(Python, &format!("q({expr})"), token);
    }
}

fn check_links(u: &Lowered) {
    for (&site, slots) in &u.literals {
        let (idx, call) = u.sites[site].unwrap();
        let f = &u.bodies[idx].ir;
        let Instr::Call {
            site: key, args, ..
        } = instr(f, call)
        else {
            panic!()
        };
        assert_eq!(key, &u.inventory.mapped.index.calls[site].key);
        for (&slot, &LiteralArg { call: actual, kind }) in slots {
            assert_eq!(actual, call);
            match kind {
                LiteralKind::String => {
                    assert!(matches!(args[slot], Operand::Const(ConstValue::Str(_))))
                }
                LiteralKind::DenseArray(at) => {
                    assert!(
                        matches!(instr(f,at),Instr::Alloc{dst,kind:AllocKind::Array(_)} if args[slot]==Operand::Local(*dst))
                    );
                    // Removing the allocation block must make the call unreachable.
                    let mut seen = BTreeSet::new();
                    let mut pending = vec![f.entry()];
                    while let Some(b) = pending.pop() {
                        if b != at.block && seen.insert(b) {
                            assert_ne!(b, call.block);
                            pending.extend(f.block(b).unwrap().terminator().successors());
                        }
                    }
                    if at.block == call.block {
                        assert!(at.index < call.index);
                    }
                }
            }
        }
    }
}

#[test]
fn call_literals_are_per_site_and_slot() {
    for g in ALL {
        let decl = if g == Python { "xs" } else { "const xs" };
        let u = unit(
            g,
            &format!(r#"{decl} = [a]; q("s", [a,b]); q([a], "s"); q("s", xs); q("s", [f(a)])"#),
        );
        body(&u);
        assert_eq!(u.literals.len(), 4);
        for (site, string) in [(0, 0), (1, 1), (2, 0), (3, 0)] {
            let slots = &u.literals[&site];
            assert_eq!(slots[&string].kind, LiteralKind::String);
            if site == 2 {
                assert_eq!(slots.len(), 1);
            } else {
                assert!(matches!(
                    slots[&(1 - string)].kind,
                    LiteralKind::DenseArray(_)
                ));
            }
        }
        check_links(&u);
        let aliases = if g == Python {
            "xs = [a]; ys = xs; s = 'abc'; q(s, ys)"
        } else {
            "let xs = [a]; const ys = xs; const s = 'abc'; q(s, ys); q(xs = [b])"
        };
        let u = unit(g, aliases);
        body(&u);
        assert!(u.literals.is_empty());
        let u = unit(g, "q('s', [f('inner')])");
        body(&u);
        assert_eq!(u.literals.len(), 2);
        assert_eq!(u.literals[&1][&0].kind, LiteralKind::String);
        check_links(&u);
    }
}

#[test]
fn literal_entries_name_their_own_call() {
    for g in ALL {
        let u = unit(g, "q([a]); q([b], [c]); q('s')");
        body(&u);
        assert_eq!(u.literals.len(), 3);
        assert_eq!(u.literals[&1].len(), 2);
        check_links(&u);
        let u = unit(
            g,
            if g == Python {
                "q([a], b if a else c)"
            } else {
                "q([a], a ? b : c)"
            },
        );
        body(&u);
        assert_eq!(u.literals.len(), 1);
        check_links(&u);
        let u = unit(g, "q(('s'), ([a])); return; q('ignored')");
        body(&u);
        assert_eq!(u.sites.len(), 2);
        assert!(u.sites[1].is_none());
        assert_eq!(u.literals.len(), 1);
        assert_eq!(u.literals[&0].len(), 2);
        check_links(&u);
        rejected(g, "q('s', [a]); q('a' + 'b')", "+");
    }
}

#[test]
fn string_forms_are_text_only_when_plain() {
    for g in ALL {
        let u = unit(g, r#"q('a', "b")"#);
        body(&u);
        assert_eq!(u.literals[&0].len(), 2);
        assert!(
            u.literals[&0]
                .values()
                .all(|v| v.kind == LiteralKind::String)
        );
        check_links(&u);
        rejected(g, r"q('a\n')", r"\n");
        rejected(g, "q('a' + 'b')", "+");
    }
    // The reference frontend accepts .ts only. Both shared grammars
    // parse the same input, rejecting the template at the opening token.
    let reference = |name| {
        veryn_lang::ts::lower::file(
            &RepoPath::new(name).unwrap(),
            b"function run(){q(`abc`)}",
            |_| veryn_core::id::SiteKind::Call,
        )
    };
    assert_eq!(reference("x.tsx").unwrap_err(), UnknownCause::SkippedFile);
    let oxc = reference("x.ts").unwrap();
    let site = &oxc.symbols.calls[0].site;
    assert_eq!(
        oxc.locations[site.function()].literals[site][&0].kind,
        LiteralKind::String,
        "Oxc reads the plain template as String, shared gaps"
    );
    for g in [Typescript, Tsx] {
        rejected(g, "q(`abc`)", "`");
        rejected(g, "q(`a${a}`)", "`");
    }
    for s in ["r'a'", "b'a'", "u'a'", "'''a'''"] {
        rejected(Python, &format!("q({s})"), s);
    }
    rejected(Python, "q(f'{a}')", "{a}");
    rejected(Python, "q('a' 'b')", "'a' 'b'");
    rejected(Python, "q('a' % a)", "%");
    let u = unit(Python, "q('a'.format(a))");
    body(&u);
    assert!(u.literals.is_empty());
    assert_eq!(u.sites.iter().flatten().count(), 2);
}

#[test]
fn keyword_and_splat_arguments_gap_before_binding() {
    rejected(Python, "q('s', params=(a,))", "params=(a,)");
    rejected(Python, "q(*args)", "*");
    for g in [Typescript, Tsx] {
        rejected(g, "q(...args)", "...");
    }
}
