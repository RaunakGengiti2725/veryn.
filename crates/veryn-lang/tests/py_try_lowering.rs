//! Python try statements on the shared route, checked on the lowered IR.
//! Inert inputs only; nothing is executed.

use std::collections::BTreeSet;

use veryn_core::{
    id::RepoPath,
    ir::{BlockId, FunctionIr, Instr, LocalId, Operand, Point, Terminator, UnsupportedReason},
};
use veryn_lang::{
    shared::lower::{Body, Lowered, lower},
    universal::Grammar::Python,
};

const HEAD: &str = "from docflow.auth import AccessDenied, require_publisher\n\
from docflow.store import publish\n\n\ndef entry(user, doc):\n";

fn lowered(text: &str) -> Lowered {
    lower(Python, &RepoPath::new("cases.py").unwrap(), text.as_bytes()).expect("lowered")
}

fn entry(l: &Lowered) -> &Body {
    let defs = &l.inventory.mapped.index.definitions;
    let n = defs
        .iter()
        .position(|d| d.key.qualified_symbol() == "entry")
        .expect("entry is defined");
    l.bodies
        .iter()
        .find(|b| b.owner == Some(n))
        .unwrap_or_else(|| panic!("entry was not lowered: {:?}", l.gaps))
}

/// The two-way handler match emitted for the clause on source line `line`:
/// its block, its index in the block and its result.
fn handler_match(b: &Body, line: usize) -> (BlockId, u32, LocalId) {
    let mut found = b.locations.iter().filter_map(|(p, s)| {
        let Point::Instr(at) = p else { return None };
        if s.location.line != line {
            return None;
        }
        match b.ir.block(at.block)?.instrs().get(at.index as usize)? {
            Instr::Unsupported {
                dst: Some(dst),
                reason: UnsupportedReason::ExceptionHandling,
                operands,
            } if operands.len() == 1 => Some((at.block, at.index, *dst)),
            _ => None,
        }
    });
    let first = found
        .next()
        .unwrap_or_else(|| panic!("no handler match on line {line}"));
    assert!(found.next().is_none(), "two handler matches on line {line}");
    first
}

fn reaches(ir: &FunctionIr, from: BlockId, to: BlockId) -> bool {
    let mut seen = BTreeSet::new();
    let mut work = vec![from];
    while let Some(b) = work.pop() {
        if b == to {
            return true;
        }
        if seen.insert(b) {
            work.extend(ir.block(b).expect("block").terminator().successors());
        }
    }
    false
}

/// The branch on a handler match result: (matched, unmatched).
fn match_branch(ir: &FunctionIr, dst: LocalId) -> (BlockId, BlockId) {
    let mut found = ir.blocks().iter().filter_map(|b| match b.terminator() {
        Terminator::Branch {
            cond: Operand::Local(c),
            then_,
            else_,
        } if *c == dst => Some((*then_, *else_)),
        _ => None,
    });
    let first = found.next().expect("the match result is branched on");
    assert!(found.next().is_none());
    first
}

/// Both conformance functions with a typed handler now lower. Pin the
/// functions of the Python conformance file that still have no body.
#[test]
fn py_conformance_cases_have_no_try_gaps() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/conformance/python/cases.py"
    ))
    .unwrap();
    let l = lowered(&text);
    let defs = &l.inventory.mapped.index.definitions;
    let lowered: BTreeSet<usize> = l.bodies.iter().filter_map(|b| b.owner).collect();
    let missing: Vec<String> = (0..defs.len())
        .filter(|n| !lowered.contains(n))
        .map(|n| defs[n].key.qualified_symbol().to_owned())
        .collect();
    for name in ["failure_exits", "failure_swallowed"] {
        assert!(
            !missing.iter().any(|m| m.ends_with(name)),
            "{name} is still missing: {:?}",
            l.gaps
        );
    }
    // distinct_join is an expected-Unknown scenario (a gap inside the function).
    assert_eq!(missing, ["distinct_join"], "{:?}", l.gaps);
}

/// The inner typed handler keeps its unmatched edge: from the match, the
/// unmatched successor reaches the outer handler, and the matched one is a
/// different block.
#[test]
fn py_typed_handler_keeps_propagate_edge() {
    let text = format!(
        "{HEAD}    try:
        try:
            require_publisher(user, doc)
        except AccessDenied:
            return
    except Exception:
        pass
    publish(doc)
"
    );
    let l = lowered(&text);
    let b = entry(&l);
    // Lines: 5 `def`, 9 inner `except AccessDenied`, 11 outer `except Exception`.
    let (_, _, inner) = handler_match(b, 9);
    let (outer, _, _) = handler_match(b, 11);
    let (matched, unmatched) = match_branch(&b.ir, inner);
    assert_ne!(matched, unmatched);
    assert!(reaches(&b.ir, unmatched, outer), "{}", b.ir);
}

/// Looking up or matching a handler type can raise; that failure leaves the
/// whole try statement. The first inner match is a fallible mark whose
/// unwind edge reaches the outer handler, separately from its unmatched
/// edge to the next (bare) inner handler.
#[test]
fn py_handler_match_failure_leaves_the_try() {
    for name in ["AccessDenid", "AccessDenied"] {
        let text = format!(
            "{HEAD}    try:
        try:
            require_publisher(user, doc)
        except {name}:
            return
        except:
            return
    except Exception:
        pass
    publish(doc)
"
        );
        let l = lowered(&text);
        let b = entry(&l);
        let (block, index, inner) = handler_match(b, 9);
        let (outer, _, _) = handler_match(b, 13);
        let unwind = match b.ir.block(block).unwrap().terminator() {
            Terminator::Region { marks, unwind, .. } if marks.contains(&index) => *unwind,
            Terminator::Completion { unwind, .. }
                if b.ir.block(block).unwrap().instrs().len() == index as usize + 1 =>
            {
                *unwind
            }
            other => panic!(
                "{name}: the match is not a fallible mark: {other:?}\n{}",
                b.ir
            ),
        };
        assert!(reaches(&b.ir, unwind, outer), "{name}\n{}", b.ir);
        let (matched, unmatched) = match_branch(&b.ir, inner);
        assert_ne!(matched, unmatched, "{name}");
    }
}
