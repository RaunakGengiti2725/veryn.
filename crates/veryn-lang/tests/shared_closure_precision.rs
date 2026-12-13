use veryn_core::{
    id::RepoPath,
    ir::{AllocKind, Instr, LocalName, Operand, Terminator},
};
use veryn_lang::{
    shared::lower::lower,
    universal::Grammar::{self, Python, Tsx, Typescript},
};

fn check(g: Grammar, source: &str, expected: &[&str]) {
    let unit = lower(g, &RepoPath::new("run").unwrap(), source.as_bytes()).unwrap();
    let defs = &unit.inventory.mapped.index.definitions;
    assert_eq!(defs.len(), expected.len() + 1, "{source}");
    assert!(
        !unit.gaps.iter().any(|gap| gap.owner == Some(0)),
        "{source} {:?}",
        unit.gaps
    );
    let body = unit.bodies.iter().find(|b| b.owner == Some(0)).unwrap();
    let ir = &body.ir;
    let mut operands = vec![];
    let mut aggregate = None;
    for instr in ir.blocks().iter().flat_map(|b| b.instrs()) {
        match instr {
            Instr::Alloc {
                dst,
                kind: AllocKind::Closure { func, captures },
            } => {
                let index = operands.len();
                assert_eq!(func, &defs[index + 1].key, "{source}");
                let names = captures
                    .iter()
                    .map(|&id| ir.local_name(id).unwrap().clone())
                    .collect::<Vec<_>>();
                assert_eq!(
                    names,
                    [LocalName::Source(expected[index].into())],
                    "{source}"
                );
                operands.push(Operand::Local(*dst));
            }
            Instr::Alloc {
                kind: AllocKind::Array(items),
                ..
            } => assert!(aggregate.replace(items).is_none()),
            Instr::Call { .. } if source.contains("function*") => {
                panic!("call at creation: {source}")
            }
            _ => {}
        }
    }
    assert_eq!(operands.len(), expected.len(), "{source}");
    if source.contains("m()") {
        assert_eq!(aggregate, Some(&operands), "{source}");
        assert!(unit.literals.is_empty());
    }
    if g == Python {
        let protected = ir
            .blocks()
            .iter()
            .filter_map(|b| match b.terminator() {
                Terminator::Region { marks, .. } => Some((b, marks)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(protected.len(), 1);
        let (block, marks) = protected[0];
        assert_eq!(marks.len(), 1);
        assert!(matches!(
            block.instrs()[marks[0] as usize],
            Instr::Call { .. }
        ));
        assert!(
            ir.blocks()
                .iter()
                .any(|b| matches!(b.terminator(), Terminator::Branch { .. }))
        );
    }
}

#[test]
fn admitted_closures_lower_as_owners() {
    for g in [Typescript, Tsx] {
        for shape in [
            "for (const i of k) { const f = () => doc; }",
            "for (const i of k) { const f = function() { return doc; }; }",
            "for (const i of k) { const f = function*() { yield doc; }; }",
            "const f = function* () { yield doc; };",
            "const f = async function* () { yield doc; };",
            "const o = { m() { return doc; } };",
        ] {
            check(g, &format!("function run(doc,k) {{ {shape} }}"), &["doc"]);
        }
        check(
            g,
            "function run(k) { for (const i of k) { const f = () => i; break; } }",
            &["i"],
        );
        check(
            g,
            r#"function run(doc,k,x) { x({ m() { return doc; }, "other"() { return k; } }); }"#,
            &["doc", "k"],
        );
    }
    check(
        Python,
        "def run(doc, guard):\n    try:\n        guard(doc)\n        f = lambda: doc\n    except Exception:\n        return\n",
        &["doc"],
    );
}

#[test]
fn nested_builtin_lookup_is_infallible() {
    let source = b"def run(guard):\n    try:\n        try:\n            guard()\n        except Exception:\n            return\n    except:\n        pass\n";
    let unit = lower(Python, &RepoPath::new("run").unwrap(), source).unwrap();
    assert!(unit.gaps.is_empty(), "{:?}", unit.gaps);
    let ir = &unit.bodies.iter().find(|b| b.owner == Some(0)).unwrap().ir;
    let mut matches = 0;
    for b in ir.blocks() {
        for pair in b.instrs().windows(2) {
            if let [
                Instr::Alloc {
                    dst,
                    kind: AllocKind::Object,
                },
                Instr::Unsupported { operands, .. },
            ] = pair
            {
                assert_eq!(operands, &[Operand::Local(*dst)]);
                assert!(!pair[0].fallible());
                matches += 1;
            }
        }
    }
    assert_eq!(matches, 1);
    assert!(
        ir.blocks()
            .iter()
            .any(|b| matches!(b.terminator(), Terminator::Branch { .. }))
    );
}
