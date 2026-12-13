//! Correlated control through shared finalizers.
//!
//! A context is the stack of finalizer frames that a point runs inside,
//! innermost last. Each frame names its finalizer and the private resume
//! block of the entering site, which identifies the pending completion.
//! Contexts split at an `EnterFinally`, are carried unchanged through the
//! body, and an `ExitFinally` resumes only the top frame's own continuation.
//! An ordinary or failure edge that leaves a body drops every frame it
//! crosses: the abrupt exit overrides those pending completions.
//!
//! All-paths passes may use the structural successors, which let an
//! `ExitFinally` reach every resume. Existence claims must use [`Finally`],
//! so that no pending completion reaches another one's continuation.

use std::collections::{BTreeMap, BTreeSet};

use veryn_core::evidence::UnknownCause;
use veryn_core::ir::{BlockId, FinalizerId, FunctionIr, PendingKind, Terminator};

/// Active frames, innermost last: (finalizer, resume block of the entry).
pub type Frames = Vec<(FinalizerId, BlockId)>;

/// Body ownership, pending kinds and the per-finalizer context budget.
#[derive(Clone, Debug)]
pub struct Finally {
    /// Immediate owner of each block, as a finalizer table index.
    owner: Vec<Option<usize>>,
    kinds: BTreeMap<BlockId, PendingKind>,
    cap: usize,
    /// Distinct stacks allocated at each finalizer's entry.
    seen: Vec<BTreeSet<Frames>>,
}

impl Finally {
    pub fn new(function: &FunctionIr, cap: usize) -> Self {
        let table = function.finalizers();
        let mut owner = vec![None; function.blocks().len()];
        for (index, finalizer) in table.iter().enumerate() {
            for block in &finalizer.body {
                if let Some(slot) = owner.get_mut(block.index()) {
                    *slot = Some(index);
                }
            }
        }
        let kinds = function
            .blocks()
            .iter()
            .filter_map(|block| match block.terminator() {
                Terminator::EnterFinally { kind, resume, .. } => Some((*resume, *kind)),
                _ => None,
            })
            .collect();
        Self {
            owner,
            kinds,
            cap,
            seen: vec![BTreeSet::new(); table.len()],
        }
    }

    /// The pending completion that the frame with this resume block carries.
    pub fn kind(&self, resume: BlockId) -> Option<PendingKind> {
        self.kinds.get(&resume).copied()
    }

    /// Context after the edge of `term` that leads to `target`, or `None`
    /// when that structural edge belongs to another context's continuation.
    /// A stack that disagrees with body ownership fails closed, and a new
    /// context beyond the cap fails the whole obligation.
    pub fn edge(
        &mut self,
        frames: &Frames,
        term: &Terminator,
        target: BlockId,
    ) -> Result<Option<Frames>, UnknownCause> {
        let next = match term {
            Terminator::EnterFinally {
                finalizer,
                entry,
                resume,
                ..
            } => {
                if target != *entry {
                    return Ok(None);
                }
                let mut next = frames.clone();
                next.push((*finalizer, *resume));
                let seen = self
                    .seen
                    .get_mut(finalizer.index())
                    .ok_or(UnknownCause::UnsupportedConstruct)?;
                if seen.insert(next.clone()) && seen.len() > self.cap {
                    return Err(UnknownCause::BudgetExceeded);
                }
                next
            }
            Terminator::ExitFinally { finalizer, .. } => {
                // Validation rejects both shapes; never guess a continuation.
                let Some(&(top, resume)) = frames.last() else {
                    return Err(UnknownCause::UnsupportedConstruct);
                };
                if top != *finalizer {
                    return Err(UnknownCause::UnsupportedConstruct);
                }
                if target != resume {
                    return Ok(None);
                }
                frames[..frames.len() - 1].to_vec()
            }
            _ => {
                let owner = self.owner(target)?;
                let mut next = frames.clone();
                while let Some((top, _)) = next.last() {
                    if Some(top.index()) == owner {
                        break;
                    }
                    next.pop();
                }
                next
            }
        };
        // Validation rejects entering a body other than through its entry
        // frame, and resuming into a block owned by another body.
        if self.owner(target)? != next.last().map(|(top, _)| top.index()) {
            return Err(UnknownCause::UnsupportedConstruct);
        }
        Ok(Some(next))
    }

    fn owner(&self, block: BlockId) -> Result<Option<usize>, UnknownCause> {
        self.owner
            .get(block.index())
            .copied()
            .ok_or(UnknownCause::UnsupportedConstruct)
    }
}
