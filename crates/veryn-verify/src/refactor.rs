//! Structural comparison of two versions of one function. A match means
//! "Structurally Equivalent (Likely Refactor)", not equal behavior.
//!
//! The IR does not preserve export form, parameter or return types, or type
//! parameters. Python lowering can also erase changes to a nested function's
//! parameter defaults and the distinction between lists and tuples.
//! An async declaration is separate from its body: pass the
//! lowerer's declaration flag, never infer it from the presence of `Await`.
//! Shared JavaScript and TypeScript currently lack that flag. Do not supply
//! a complete body for a missing definition (such as a decorated Python
//! function or decorated TypeScript method) or omit gaps in a definition.
//!
//! Closure bodies start with fresh local pairings. A captured read currently
//! makes the body incomplete. If lowering ever marks such a body complete,
//! `walk` must first pair its captured locals from the capture lists, or two
//! swapped captures would compare as equivalent.

use std::collections::{BTreeMap, BTreeSet};
use veryn_core::{
    id::SemanticKey,
    ir::{
        AllocKind, BlockId, Callee, FunctionCoverage, FunctionIr, Instr, LocalId, LocalName,
        Operand, Terminator,
    },
};
use veryn_lang::shared::lower::MAX_INSTRUCTIONS;

/// Bounds apply across the entire comparison on each side, including closures.
pub const MAX_BLOCKS: usize = 1024;
pub const MAX_CLOSURE_DEPTH: usize = 16;

#[derive(Clone, Copy)]
pub struct Body<'a> {
    pub ir: &'a FunctionIr,
    pub declared_async: Option<bool>,
    /// A lowering gap inside this definition, even when its retained IR is complete.
    pub has_gap: bool,
}

#[derive(Clone, Copy)]
pub struct Input<'a> {
    pub function: Option<Body<'a>>,
    /// Definitions available for closure allocations, including nested closures.
    pub closures: &'a BTreeMap<SemanticKey, Body<'a>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Comparison {
    StructurallyEquivalent,
    Different(Difference),
    NotCompared(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    pub kind: &'static str,
    /// Outer allocation sites followed by the differing point. Each pair
    /// is (block in traversal order, instruction index); the terminator
    /// follows the last instruction. A declaration has no point.
    pub position: Vec<(usize, usize)>,
}

fn different(kind: &'static str) -> Comparison {
    Comparison::Different(Difference {
        kind,
        position: vec![],
    })
}

fn at(mut result: Comparison, block: usize, index: usize) -> Comparison {
    if let Comparison::Different(diff) = &mut result {
        diff.position.insert(0, (block, index));
    }
    result
}

struct Budget {
    blocks: usize,
    instructions: usize,
}

impl Input<'_> {
    fn child(&self, key: &SemanticKey) -> Self {
        Self {
            function: self
                .closures
                .get(key)
                .copied()
                .filter(|b| b.ir.key() == key),
            closures: self.closures,
        }
    }

    // Inspect both complete trees before reporting even an early body mismatch.
    fn check(&self, budget: &mut Budget, depth: usize) -> Result<(), &'static str> {
        if depth > MAX_CLOSURE_DEPTH {
            return Err("closure depth limit");
        }
        let body = self.function.ok_or("missing body")?;
        body.declared_async.ok_or("async declaration not known")?;
        if body.has_gap || body.ir.coverage() != FunctionCoverage::Complete {
            return Err("incomplete body");
        }
        budget.blocks = budget
            .blocks
            .checked_sub(body.ir.blocks().len())
            .ok_or("block limit")?;
        let mut objects = BTreeSet::new();
        let mut written = BTreeSet::new();
        for block in body.ir.blocks() {
            budget.instructions = budget
                .instructions
                .checked_sub(block.instrs().len())
                .ok_or("instruction limit")?;
            for instruction in block.instrs() {
                match instruction {
                    Instr::Alloc {
                        kind: AllocKind::Closure { func, .. },
                        ..
                    } => self.child(func).check(budget, depth + 1)?,
                    Instr::Alloc {
                        dst,
                        kind: AllocKind::Object,
                    } => {
                        objects.insert(*dst);
                    }
                    // A prototype initializer and an ordinary property can
                    // lower to the same write.
                    Instr::FieldWrite { field, .. } if field.as_str() == "__proto__" => {
                        return Err("prototype write");
                    }
                    Instr::FieldWrite {
                        obj: Operand::Local(id),
                        ..
                    } => {
                        written.insert(*id);
                    }
                    _ => {}
                }
            }
        }
        // Regex literals and exception types lose their content in lowering
        // and cannot be distinguished from empty object literals.
        if !objects.is_subset(&written) {
            return Err("opaque object");
        }
        Ok(())
    }
}

pub fn compare(before: Input<'_>, after: Input<'_>) -> Comparison {
    let (Some(a), Some(b)) = (before.function, after.function) else {
        return Comparison::NotCompared("missing body");
    };
    if a.declared_async.is_none() || b.declared_async.is_none() {
        return Comparison::NotCompared("async declaration not known");
    }
    if a.declared_async != b.declared_async {
        return different("async");
    }
    let check = |side: Input<'_>| {
        let mut budget = Budget {
            blocks: MAX_BLOCKS,
            instructions: MAX_INSTRUCTIONS,
        };
        side.check(&mut budget, 0).err()
    };
    // Choose the same diagnostic if the two sides fail for different reasons.
    if let Some(reason) = check(before).max(check(after)) {
        return Comparison::NotCompared(reason);
    }
    walk(before, after)
}

struct Pairing<T> {
    forward: BTreeMap<T, T>,
    reverse: BTreeMap<T, T>,
}

impl<T> Default for Pairing<T> {
    fn default() -> Self {
        Self {
            forward: BTreeMap::new(),
            reverse: BTreeMap::new(),
        }
    }
}

impl<T: Copy + Ord> Pairing<T> {
    fn pair(&mut self, a: T, b: T) -> bool {
        *self.forward.entry(a).or_insert(b) == b && *self.reverse.entry(b).or_insert(a) == a
    }
}

struct Walk<'a> {
    a: &'a FunctionIr,
    b: &'a FunctionIr,
    locals: Pairing<LocalId>,
    blocks: Pairing<BlockId>,
    queue: Vec<(BlockId, BlockId)>,
}

impl Walk<'_> {
    fn edge(&mut self, a: BlockId, b: BlockId) -> bool {
        if !self.blocks.forward.contains_key(&a) {
            self.queue.push((a, b));
        }
        self.blocks.pair(a, b)
    }

    fn local(&mut self, a: LocalId, b: LocalId) -> bool {
        matches!(
            (self.a.local_name(a), self.b.local_name(b)),
            (Some(LocalName::Source(_)), Some(LocalName::Source(_)))
                | (Some(LocalName::Temp), Some(LocalName::Temp))
        ) && self.locals.pair(a, b)
    }

    fn operand(&mut self, a: &Operand, b: &Operand) -> bool {
        match (a, b) {
            (Operand::Local(x), Operand::Local(y)) => self.local(*x, *y),
            (Operand::Const(x), Operand::Const(y)) => x == y,
            (Operand::This, Operand::This) => true,
            _ => false,
        }
    }

    fn optional(&mut self, a: &Option<Operand>, b: &Option<Operand>) -> bool {
        match (a, b) {
            (Some(x), Some(y)) => self.operand(x, y),
            (None, None) => true,
            _ => false,
        }
    }

    fn operands(&mut self, a: &[Operand], b: &[Operand]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| self.operand(x, y))
    }

    fn callee(&mut self, a: &Callee, b: &Callee) -> bool {
        match (a, b) {
            (Callee::Dynamic(x), Callee::Dynamic(y)) => self.operand(x, y),
            (
                Callee::Opaque {
                    reason,
                    name,
                    receiver,
                },
                Callee::Opaque {
                    reason: r,
                    name: n,
                    receiver: v,
                },
            ) => reason == r && name == n && self.optional(receiver, v),
            _ => a == b,
        }
    }

    fn instruction(
        &mut self,
        a: &Instr,
        b: &Instr,
        left: Input<'_>,
        right: Input<'_>,
    ) -> Result<(), Comparison> {
        use Instr::*;
        let require = |ok: bool, kind| if ok { Ok(()) } else { Err(different(kind)) };
        if std::mem::discriminant(a) != std::mem::discriminant(b) {
            return Err(different("instruction"));
        }
        if let (Some(x), Some(y)) = (a.dst(), b.dst()) {
            require(self.local(x, y), "destination")?;
        }
        match (a, b) {
            (Assign { src: x, .. }, Assign { src: y, .. })
            | (IsNullish { src: x, .. }, IsNullish { src: y, .. }) => {
                require(self.operand(x, y), "operand")
            }
            (Await { src: x, .. }, Await { src: y, .. }) => require(self.operand(x, y), "await"),
            (
                Call {
                    callee, args, site, ..
                },
                Call {
                    callee: c,
                    args: v,
                    site: s,
                    ..
                },
            ) => {
                require(self.callee(callee, c), "callee")?;
                require(
                    site.kind() == s.kind()
                        && site.chain() == s.chain()
                        && site.callee_hint() == s.callee_hint(),
                    "call site",
                )?;
                require(self.operands(args, v), "arguments")
            }
            (
                FieldRead { obj, field, .. },
                FieldRead {
                    obj: o, field: f, ..
                },
            ) => require(field == f && self.operand(obj, o), "field read"),
            (
                FieldWrite { obj, field, val },
                FieldWrite {
                    obj: o,
                    field: f,
                    val: v,
                },
            ) => require(
                field == f && self.operand(obj, o) && self.operand(val, v),
                "field write",
            ),
            (Alloc { kind: x, .. }, Alloc { kind: y, .. }) => match (x, y) {
                (AllocKind::Object, AllocKind::Object) => Ok(()),
                (AllocKind::Array(x), AllocKind::Array(y)) => require(self.operands(x, y), "array"),
                (
                    AllocKind::Closure { func, captures },
                    AllocKind::Closure {
                        func: f,
                        captures: c,
                    },
                ) => {
                    require(func == f, "closure")?;
                    require(
                        captures.len() == c.len()
                            && captures.iter().zip(c).all(|(&x, &y)| self.local(x, y)),
                        "captures",
                    )?;
                    match walk(left.child(func), right.child(f)) {
                        Comparison::StructurallyEquivalent => Ok(()),
                        other => Err(other),
                    }
                }
                _ => Err(different("allocation")),
            },
            _ => Err(Comparison::NotCompared("unsupported instruction")),
        }
    }

    fn term(&mut self, a: &Terminator, b: &Terminator) -> bool {
        use Terminator::*;
        match (a, b) {
            (Goto(x), Goto(y)) => self.edge(*x, *y),
            (
                Branch { cond, then_, else_ },
                Branch {
                    cond: c,
                    then_: t,
                    else_: e,
                },
            ) => self.operand(cond, c) && self.edge(*then_, *t) && self.edge(*else_, *e),
            (
                Completion { normal, unwind },
                Completion {
                    normal: n,
                    unwind: u,
                },
            ) => self.edge(*normal, *n) && self.edge(*unwind, *u),
            (
                Region {
                    marks,
                    normal,
                    unwind,
                },
                Region {
                    marks: m,
                    normal: n,
                    unwind: u,
                },
            ) => marks == m && self.edge(*normal, *n) && self.edge(*unwind, *u),
            (
                EnterFinally {
                    finalizer,
                    kind,
                    resume,
                    entry,
                },
                EnterFinally {
                    finalizer: f,
                    kind: k,
                    resume: r,
                    entry: e,
                },
            ) => finalizer == f && kind == k && self.edge(*entry, *e) && self.edge(*resume, *r),
            // Exit targets are a validated cache of EnterFinally resumes,
            // sorted by source block number, not by traversal order.
            (ExitFinally { finalizer, .. }, ExitFinally { finalizer: f, .. }) => finalizer == f,
            (Return(x), Return(y)) => self.optional(x, y),
            (Throw(x), Throw(y)) => self.operand(x, y),
            _ => false,
        }
    }
}

fn walk(left: Input<'_>, right: Input<'_>) -> Comparison {
    let (Some(x), Some(y)) = (left.function, right.function) else {
        return Comparison::NotCompared("missing body");
    };
    if x.declared_async != y.declared_async {
        return different("async");
    }
    let (a, b) = (x.ir, y.ir);
    let mut w = Walk {
        a,
        b,
        locals: Pairing::default(),
        blocks: Pairing::default(),
        queue: vec![],
    };
    if a.params().len() != b.params().len()
        || !a
            .params()
            .iter()
            .zip(b.params())
            .all(|(&x, &y)| w.local(x, y))
    {
        return different("parameters");
    }
    w.edge(a.entry(), b.entry());
    let mut cursor = 0;
    while let Some(&(i, j)) = w.queue.get(cursor) {
        let (p, q) = (&a.blocks()[i.index()], &b.blocks()[j.index()]);
        for (index, (x, y)) in p.instrs().iter().zip(q.instrs()).enumerate() {
            if let Err(result) = w.instruction(x, y, left, right) {
                return at(result, cursor, index);
            }
        }
        if p.instrs().len() != q.instrs().len() {
            return at(
                different("instruction count"),
                cursor,
                p.instrs().len().min(q.instrs().len()),
            );
        }
        if !w.term(p.terminator(), q.terminator()) {
            return at(different("terminator"), cursor, p.instrs().len());
        }
        cursor += 1;
    }
    if cursor != a.blocks().len() || cursor != b.blocks().len() {
        return Comparison::NotCompared("unreachable blocks");
    }
    if a.locals().len() != b.locals().len() {
        return different("locals");
    }
    if a.finalizers().len() != b.finalizers().len() {
        return different("finalizers");
    }
    for (x, y) in a.finalizers().iter().zip(b.finalizers()) {
        if w.blocks.forward.get(&x.entry) != Some(&y.entry)
            || x.body.len() != y.body.len()
            || !x
                .body
                .iter()
                .all(|id| y.body.binary_search(&w.blocks.forward[id]).is_ok())
        {
            return different("finalizer body");
        }
    }
    Comparison::StructurallyEquivalent
}
