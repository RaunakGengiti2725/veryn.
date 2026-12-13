//! A completion result is defined on an edge. Dominance by the block
//! alone would allow a failed retry to read the last successful result.

use super::{Block, BlockId, IrError, LocalId, LocalName, Terminator, index_u32};
use std::collections::BTreeMap;

struct ResultSite {
    owner: BlockId,
    index: usize,
    normal: BlockId,
    reads: Vec<(BlockId, usize)>,
}

pub(super) struct Results(BTreeMap<LocalId, ResultSite>);

#[cfg(test)]
thread_local! {
    pub(super) static VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Results {
    pub fn collect(blocks: &[Block]) -> Result<Self, IrError> {
        let mut results = BTreeMap::new();
        for (index, block) in blocks.iter().enumerate() {
            let id = BlockId(index_u32(index));
            let invalid = || IrError::InvalidCompletion(id.0);
            let last;
            let (marks, normal, unwind) = match &block.term {
                Terminator::Completion { normal, unwind } => {
                    last = [index_u32(
                        block.instrs.len().checked_sub(1).ok_or_else(invalid)?,
                    )];
                    (last.as_slice(), normal, unwind)
                }
                Terminator::Region {
                    marks,
                    normal,
                    unwind,
                } => (marks.as_slice(), normal, unwind),
                _ => continue,
            };
            if normal == unwind
                || marks.is_empty()
                || marks.windows(2).any(|pair| pair[0] >= pair[1])
            {
                return Err(invalid());
            }
            for &mark in marks {
                let index = mark as usize;
                let instr = block.instrs.get(index).ok_or_else(invalid)?;
                if !instr.fallible() {
                    return Err(invalid());
                }
                // A failed field write or result-less construct defines
                // nothing, so only a destination needs an edge definition.
                let Some(dst) = instr.dst() else {
                    continue;
                };
                results.insert(
                    dst,
                    ResultSite {
                        owner: id,
                        index,
                        normal: *normal,
                        reads: Vec::new(),
                    },
                );
            }
        }
        Ok(Self(results))
    }

    pub fn read(&mut self, block: BlockId, index: usize, local: LocalId) {
        if let Some(site) = self.0.get_mut(&local)
            && site.reads.last().is_none_or(|&(last, _)| last != block)
        {
            // Reads are visited in program order. Only the first can
            // precede the definition if any read in this block does.
            site.reads.push((block, index));
        }
    }

    /// Outside a region every result needs the same normal departure.
    /// Share predecessor walks by owner, stopping at its most recent visit.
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
        let mut sites: Vec<_> = self.0.into_iter().collect();
        sites.sort_by_key(|(_, site)| site.owner);
        for (dst, site) in sites {
            let def = site.owner;
            if locals[dst.index()] != LocalName::Temp {
                return Err(IrError::InvalidCompletion(def.0));
            }
            for (read, index) in site.reads {
                if read == def && reachable[read.index()] && index > site.index {
                    continue;
                }
                work.push(read);
                while let Some(block) = work.pop() {
                    if seen[block.index()] == Some(def) {
                        continue;
                    }
                    seen[block.index()] = Some(def);
                    if block == BlockId(0) || !reachable[block.index()] || block == def {
                        return Err(IrError::UnavailableResult(dst.0, read.0));
                    }
                    for &pred in &preds[block.index()] {
                        #[cfg(test)]
                        VISITS.with(|n| n.set(n.get() + 1));
                        if pred == def {
                            if block != site.normal {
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
