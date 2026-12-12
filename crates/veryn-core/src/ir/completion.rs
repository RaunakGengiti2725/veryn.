//! A completion result is defined on an edge. Dominance by the block
//! alone would allow a failed retry to read the last successful result.

use super::{Block, BlockId, Instr, IrError, LocalId, LocalName, Terminator, index_u32};
use std::collections::BTreeMap;

pub(super) struct Results(BTreeMap<LocalId, (BlockId, Vec<BlockId>)>);

impl Results {
    pub fn collect(blocks: &[Block]) -> Result<Self, IrError> {
        let mut results = BTreeMap::new();
        for (index, block) in blocks.iter().enumerate() {
            let Terminator::Completion { normal, unwind } = block.term else {
                continue;
            };
            let id = BlockId(index_u32(index));
            let Some(Instr::Call { dst, .. } | Instr::Await { dst, .. }) = block.instrs.last()
            else {
                return Err(IrError::InvalidCompletion(id.0));
            };
            if normal == unwind {
                return Err(IrError::InvalidCompletion(id.0));
            }
            results.insert(*dst, (id, Vec::new()));
        }
        Ok(Self(results))
    }

    pub fn read(&mut self, block: BlockId, local: LocalId) {
        if let Some((_, reads)) = self.0.get_mut(&local)
            && reads.last() != Some(&block)
        {
            reads.push(block);
        }
    }

    /// All ids and definition counts have already been checked. Starting
    /// at each use, every incoming path must first cross the normal edge.
    /// Visit a block at most once per demanded temporary, even in loops.
    pub fn validate(self, blocks: &[Block], locals: &[LocalName]) -> Result<(), IrError> {
        if self.0.is_empty() {
            return Ok(());
        }
        let mut preds = vec![Vec::new(); blocks.len()];
        let mut reachable = vec![false; blocks.len()];
        let mut work = vec![BlockId(0)];
        while let Some(from) = work.pop() {
            if std::mem::replace(&mut reachable[from.index()], true) {
                continue;
            }
            for to in blocks[from.index()].term.successors() {
                preds[to.index()].push(from);
                work.push(to);
            }
        }
        let mut seen = vec![None; blocks.len()];
        for (dst, (def, reads)) in self.0 {
            if locals[dst.index()] != LocalName::Temp {
                return Err(IrError::InvalidCompletion(def.0));
            }
            let Terminator::Completion { normal, .. } = blocks[def.index()].term else {
                return Err(IrError::InvalidCompletion(def.0));
            };
            for read in reads {
                work.push(read);
                while let Some(block) = work.pop() {
                    if seen[block.index()] == Some(dst) {
                        continue;
                    }
                    seen[block.index()] = Some(dst);
                    if block == BlockId(0) || !reachable[block.index()] || block == def {
                        return Err(IrError::UnavailableResult(dst.0, read.0));
                    }
                    for &pred in &preds[block.index()] {
                        if pred == def {
                            if block != normal {
                                return Err(IrError::UnavailableResult(dst.0, read.0));
                            }
                        } else {
                            work.push(pred);
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
