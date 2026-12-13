//! CFG utilities: reverse postorder, predecessors, and local liveness.
//!
//! **RPO tie-break.** The depth-first search explores a block's successors from last to
//! first, so in the resulting reverse postorder a block's first successor (`then_`)
//! precedes its later ones whenever neither must precede the other. The order depends only
//! on the graph's shape and successor order, never on block ids, so two insertion orders of
//! the same CFG give the same sequence of blocks.

use veryn_core::ir::{AllocKind, BlockId, Callee, FunctionIr, Instr, LocalId, Operand, Terminator};

/// Reachability, order, and liveness of one function's blocks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cfg {
    rpo: Vec<BlockId>,
    position: Vec<Option<u32>>,
    preds: Vec<Vec<BlockId>>,
    live_in: Vec<Vec<bool>>,
}

impl Cfg {
    /// Computes the CFG facts of a function.
    pub fn new(function: &FunctionIr) -> Self {
        let blocks = function.blocks();
        let rpo = reverse_postorder(function);
        let mut position = vec![None; blocks.len()];
        for (index, block) in rpo.iter().enumerate() {
            position[block.index()] = u32::try_from(index).ok();
        }
        let mut preds: Vec<Vec<BlockId>> = vec![Vec::new(); blocks.len()];
        for block in &rpo {
            for succ in blocks[block.index()].terminator().successors() {
                let list = &mut preds[succ.index()];
                // Each source appears once in RPO and emits all its edges
                // together. A duplicate can only be the last predecessor.
                if list.last() != Some(block) {
                    list.push(*block);
                }
            }
        }
        let live_in = liveness(function, &rpo);
        Self {
            rpo,
            position,
            preds,
            live_in,
        }
    }

    /// Reachable blocks in reverse postorder, entry first.
    pub fn rpo(&self) -> &[BlockId] {
        &self.rpo
    }

    /// A block's index in [`Self::rpo`], or `None` when it is unreachable.
    pub fn position(&self, block: BlockId) -> Option<u32> {
        self.position.get(block.index()).copied().flatten()
    }

    /// A reachable block's reachable predecessors, in RPO order.
    pub fn preds(&self, block: BlockId) -> &[BlockId] {
        self.preds.get(block.index()).map_or(&[], Vec::as_slice)
    }

    /// Whether a local may be read at a block's entry before being redefined.
    pub fn live_in(&self, block: BlockId, local: LocalId) -> bool {
        self.live_in
            .get(block.index())
            .and_then(|live| live.get(local.index()))
            .copied()
            .unwrap_or(false)
    }

    /// The number of unreachable blocks.
    pub fn unreachable(&self) -> usize {
        self.position.iter().filter(|slot| slot.is_none()).count()
    }
}

fn reverse_postorder(function: &FunctionIr) -> Vec<BlockId> {
    let blocks = function.blocks();
    let mut visited = vec![false; blocks.len()];
    let mut postorder = Vec::with_capacity(blocks.len());
    // Each frame holds a block and the successors still to explore, last first.
    let mut stack: Vec<(BlockId, Vec<BlockId>)> = Vec::new();
    let entry = function.entry();
    visited[entry.index()] = true;
    stack.push((entry, blocks[entry.index()].terminator().successors()));
    while let Some((block, pending)) = stack.last_mut() {
        let block = *block;
        match pending.pop() {
            Some(next) if !visited[next.index()] => {
                visited[next.index()] = true;
                let succs = blocks[next.index()].terminator().successors();
                stack.push((next, succs));
            }
            Some(_) => {}
            None => {
                postorder.push(block);
                stack.pop();
            }
        }
    }
    postorder.reverse();
    postorder
}

/// The locals an instruction reads, in evaluation order.
pub(crate) fn instr_reads(instr: &Instr) -> Vec<LocalId> {
    let mut reads = Vec::new();
    let mut operand = |operand: &Operand| {
        if let Operand::Local(local) = operand {
            reads.push(*local);
        }
    };
    match instr {
        Instr::Assign { src, .. } | Instr::IsNullish { src, .. } | Instr::Await { src, .. } => {
            operand(src)
        }
        Instr::Call { callee, args, .. } => {
            match callee {
                Callee::Opaque {
                    receiver: Some(receiver),
                    ..
                } => operand(receiver),
                Callee::Dynamic(target) => operand(target),
                Callee::Import { .. } | Callee::Local(_) | Callee::Opaque { .. } => {}
            }
            args.iter().for_each(&mut operand);
        }
        Instr::FieldRead { obj, .. } => operand(obj),
        Instr::FieldWrite { obj, val, .. } => {
            operand(obj);
            operand(val);
        }
        Instr::Alloc { kind, .. } => match kind {
            AllocKind::Object => {}
            AllocKind::Array(elements) => elements.iter().for_each(&mut operand),
            AllocKind::Closure { captures, .. } => reads.extend(captures.iter().copied()),
        },
        Instr::Unsupported { operands, .. } => operands.iter().for_each(&mut operand),
    }
    reads
}

/// The locals a terminator reads.
pub(crate) fn terminator_reads(term: &Terminator) -> Vec<LocalId> {
    match term {
        Terminator::Branch {
            cond: Operand::Local(local),
            ..
        }
        | Terminator::Return(Some(Operand::Local(local)))
        | Terminator::Throw(Operand::Local(local)) => vec![*local],
        _ => Vec::new(),
    }
}

/// Backward liveness over reachable blocks. Terminates because live sets only grow.
fn liveness(function: &FunctionIr, rpo: &[BlockId]) -> Vec<Vec<bool>> {
    let blocks = function.blocks();
    let locals = function.locals().len();
    let mut uses = vec![vec![false; locals]; blocks.len()];
    let mut defs = vec![vec![false; locals]; blocks.len()];
    // Only definitions preceding the first possible failure screen
    // handler reads from the block entry. Later failures see a subset
    // of those entry locals, even when the normal suffix redefines them.
    let mut before_failure = vec![None; blocks.len()];
    for block in rpo {
        let (uses, defs) = (&mut uses[block.index()], &mut defs[block.index()]);
        let body = &blocks[block.index()];
        for (index, instr) in body.instrs().iter().enumerate() {
            if let Terminator::Region { marks, unwind, .. } = body.terminator()
                && index == marks[0] as usize
            {
                before_failure[block.index()] = Some((*unwind, defs.clone()));
            }
            for read in instr_reads(instr) {
                if !defs[read.index()] {
                    uses[read.index()] = true;
                }
            }
            if let Some(dst) = instr.dst() {
                defs[dst.index()] = true;
            }
        }
        for read in terminator_reads(body.terminator()) {
            if !defs[read.index()] {
                uses[read.index()] = true;
            }
        }
    }
    let mut live_in = vec![vec![false; locals]; blocks.len()];
    let mut changed = true;
    while changed {
        changed = false;
        for block in rpo.iter().rev() {
            let mut live = vec![false; locals];
            for succ in blocks[block.index()].terminator().successors() {
                for (slot, incoming) in live.iter_mut().zip(&live_in[succ.index()]) {
                    *slot |= *incoming;
                }
            }
            for index in 0..locals {
                live[index] =
                    uses[block.index()][index]
                        || (live[index] && !defs[block.index()][index])
                        || before_failure[block.index()].as_ref().is_some_and(
                            |(handler, defined)| live_in[handler.index()][index] && !defined[index],
                        );
            }
            if live != live_in[block.index()] {
                live_in[block.index()] = live;
                changed = true;
            }
        }
    }
    live_in
}
