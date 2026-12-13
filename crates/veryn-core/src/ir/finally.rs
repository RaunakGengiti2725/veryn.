//! Structural validation and correlated traversal for shared cleanup bodies.
use super::{
    Block, BlockId, Instr, IrError, LocalId, LocalName, Operand, Terminator, UnsupportedReason,
    completion::Results, index_u32,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::Arc,
};

/// Function-local finalizer table index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FinalizerId(pub(super) u32);
impl FinalizerId {
    /// Index in the declaring function's table.
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// Immediate body membership, excluding bodies nested inside this one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Finalizer {
    /// Only an EnterFinally may transfer from outside to this entry.
    pub entry: BlockId,
    /// Sorted, disjoint block set.
    pub body: Vec<BlockId>,
}

/// The action to perform if cleanup finishes normally.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PendingKind {
    /// Fall through.
    Normal,
    /// Return a saved value or nothing.
    Return,
    /// Rethrow a saved exception.
    Throw,
    /// Leave a loop or label.
    Break,
    /// Start the next iteration.
    Continue,
}
impl fmt::Display for PendingKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Normal => "normal",
            Self::Return => "return",
            Self::Throw => "throw",
            Self::Break => "break",
            Self::Continue => "continue",
        })
    }
}

type Owner = Option<FinalizerId>;
fn owners(table: &[Finalizer], n: usize) -> Result<Vec<Owner>, IrError> {
    let mut owners = vec![None; n];
    for (i, f) in table.iter().enumerate() {
        let id = FinalizerId(index_u32(i));
        if !f.body.contains(&f.entry) {
            return Err(IrError::InvalidFinalizer(id.0));
        }
        for &b in &f.body {
            let slot = owners.get_mut(b.index()).ok_or(IrError::NoSuchBlock(b.0))?;
            if b.0 == 0 || slot.replace(id).is_some() {
                return Err(IrError::InvalidFinalizer(id.0));
            }
        }
    }
    Ok(owners)
}

/// Shared structural facts for every pending action in this function.
struct Chains<'a> {
    blocks: &'a [Block],
    locals: &'a [LocalName],
    owner: &'a [Owner],
    private: &'a BTreeSet<BlockId>,
    entries: BTreeSet<BlockId>,
    incoming: Vec<usize>,
}

struct Route {
    saved: Option<LocalId>,
    forward: Option<FinalizerId>,
}

impl Chains<'_> {
    /// Only a final copy to the reserved exception slot may hand off a throw.
    /// No shared grammar permits a source identifier starting with '#'.
    /// The landing itself need not be private and has no catch metadata.
    fn instructions(&self, at: BlockId, kind: PendingKind) -> Result<Option<LocalId>, IrError> {
        let block = &self.blocks[at.index()];
        let mut instrs = block.instrs.as_slice();
        let mut copy = None;
        if kind == PendingKind::Throw
            && matches!(block.term, Terminator::Goto(_))
            && let Some((
                Instr::Assign {
                    dst,
                    src: Operand::Local(t),
                },
                rest,
            )) = instrs.split_last()
            && matches!(&self.locals[dst.index()], LocalName::Source(name) if name == "#exception")
        {
            copy = Some(*t);
            instrs = rest;
        }
        for instr in instrs {
            if !matches!(kind, PendingKind::Return | PendingKind::Throw)
                || !matches!(instr, Instr::Unsupported {
                    dst: None, reason: UnsupportedReason::ControlFlow, operands
                } if operands.len() == 1)
            {
                return Err(IrError::ResumeKind(at.0));
            }
        }
        Ok(copy)
    }

    /// Follow normal departures only. A failing close overrides the saved
    /// action. Record the first forwarding edge even across close blocks.
    fn payload(&self, kind: PendingKind, mut at: BlockId) -> Result<Route, IrError> {
        let mut seen = BTreeSet::new();
        let mut forward = None;
        let mut shared = None;
        let saved = loop {
            if !seen.insert(at) {
                return Err(IrError::ResumeKind(at.0));
            }
            let copy = self.instructions(at, kind)?;
            let next = match (&self.blocks[at.index()].term, kind) {
                (
                    Terminator::EnterFinally {
                        kind: k,
                        resume,
                        finalizer,
                        ..
                    },
                    _,
                ) if *k == kind => {
                    forward.get_or_insert(*finalizer);
                    at = *resume;
                    continue;
                }
                (
                    Terminator::Goto(_),
                    PendingKind::Normal | PendingKind::Break | PendingKind::Continue,
                ) => break None,
                (Terminator::Return(Some(Operand::Local(t))), PendingKind::Return)
                | (Terminator::Throw(Operand::Local(t)), PendingKind::Throw) => break Some(*t),
                (Terminator::Return(_), PendingKind::Return)
                | (Terminator::Throw(_), PendingKind::Throw) => break None,
                (Terminator::Goto(n), PendingKind::Throw) if copy.is_some() => {
                    if n.0 == 0 || self.private.contains(n) || self.entries.contains(n) {
                        return Err(IrError::ResumeKind(at.0));
                    }
                    break copy;
                }
                (Terminator::Goto(n), _) => *n,
                (
                    Terminator::Region { normal, unwind, .. },
                    PendingKind::Return | PendingKind::Throw,
                ) => {
                    if normal == unwind {
                        return Err(IrError::ResumePredecessor(normal.0));
                    }
                    *normal
                }
                _ => return Err(IrError::ResumeKind(at.0)),
            };
            if seen.contains(&next) {
                return Err(IrError::ResumeKind(next.0));
            }
            if next.0 == 0 || self.private.contains(&next) {
                return Err(IrError::ResumePredecessor(next.0));
            }
            if self.owner[at.index()] != self.owner[next.index()] || self.entries.contains(&next) {
                return Err(IrError::InvalidBodyEdge(at.0, next.0));
            }
            // A back edge also adds an incoming edge. Diagnose the cycle
            // at the revisited block before reporting a shared continuation.
            if self.incoming[next.index()] != 1 {
                shared.get_or_insert(next);
            }
            at = next;
        };
        if let Some(b) = shared {
            return Err(IrError::ResumePredecessor(b.0));
        }
        Ok(Route { saved, forward })
    }
}

// A chain handing a pending action outwards cannot revisit a body,
// even if each individual continuation has a different block id.
fn check_forwarding(targets: &[Vec<FinalizerId>]) -> Result<(), IrError> {
    let mut degree = vec![0usize; targets.len()];
    let next = |i: usize| targets[i].iter().map(|f| f.index());
    for i in 0..targets.len() {
        for j in next(i) {
            degree[j] += 1;
        }
    }
    let mut roots: Vec<_> = (0..targets.len()).filter(|&i| degree[i] == 0).collect();
    while let Some(i) = roots.pop() {
        for j in next(i) {
            degree[j] -= 1;
            if degree[j] == 0 {
                roots.push(j);
            }
        }
    }
    if let Some(i) = degree.iter().position(|&n| n != 0) {
        return Err(IrError::RecursiveFinalizer(index_u32(i)));
    }
    Ok(())
}

pub(super) fn validate(
    table: &[Finalizer],
    blocks: &mut [Block],
    deferred: &[BlockId],
    locals: &[LocalName],
    results: Results,
) -> Result<(), IrError> {
    let owner = owners(table, blocks.len())?;
    let mut parents = vec![None; table.len()];
    let mut targets = vec![vec![]; table.len()];
    let mut private = BTreeSet::new();
    let mut saved = BTreeMap::new();
    for (i, b) in blocks.iter().enumerate() {
        let at = BlockId(index_u32(i));
        if let Terminator::EnterFinally {
            finalizer,
            entry,
            resume,
            ..
        } = b.term
        {
            let j = finalizer.index();
            if table[j].entry != entry {
                return Err(IrError::FinalizerCache(at.0));
            }
            if owner[i] == Some(finalizer) {
                return Err(IrError::RecursiveFinalizer(finalizer.0));
            }
            if !private.insert(resume) {
                return Err(IrError::SharedResume(resume.0));
            }
            if resume.0 == 0 {
                return Err(IrError::ResumePredecessor(0));
            }
            if owner[resume.index()] != owner[i]
                || parents[j].replace(owner[i]).is_some_and(|p| p != owner[i])
            {
                return Err(IrError::InvalidBodyEdge(at.0, resume.0));
            }
            targets[j].push(resume);
        }
    }
    let mut incoming = vec![0; blocks.len()];
    for block in blocks.iter() {
        // Exit caches are untrusted until checked below. Every real
        // exit target is private, so none can be a chain block.
        if matches!(block.term, Terminator::ExitFinally { .. }) {
            continue;
        }
        for to in block.term.successors() {
            incoming[to.index()] += 1;
        }
    }
    let chains = Chains {
        blocks,
        locals,
        owner: &owner,
        private: &private,
        entries: table.iter().map(|f| f.entry).collect(),
        incoming,
    };
    let mut forwarding = vec![vec![]; table.len()];
    for (i, block) in blocks.iter().enumerate() {
        if let Terminator::EnterFinally {
            finalizer,
            kind,
            resume,
            ..
        } = block.term
        {
            let at = BlockId(index_u32(i));
            let route = chains.payload(kind, resume)?;
            if let Some(next) = route.forward {
                forwarding[finalizer.index()].push(next);
            }
            if let Some(id) = route.saved {
                saved.insert(at, id);
            }
        }
    }
    let parents = parents
        .into_iter()
        .enumerate()
        .map(|(i, p)| p.ok_or(IrError::InvalidFinalizer(index_u32(i))))
        .collect::<Result<Vec<_>, _>>()?;
    for i in 0..parents.len() {
        let mut seen = BTreeSet::new();
        let mut next = Some(FinalizerId(index_u32(i)));
        while let Some(f) = next {
            if !seen.insert(f) {
                return Err(IrError::RecursiveFinalizer(f.0));
            }
            next = parents[f.index()];
        }
    }
    check_forwarding(&forwarding)?;
    let targets: Vec<Arc<[BlockId]>> = targets.into_iter().map(Arc::from).collect();
    let deferred: BTreeSet<_> = deferred.iter().copied().collect();
    for (i, b) in blocks.iter_mut().enumerate() {
        let at = BlockId(index_u32(i));
        match &mut b.term {
            Terminator::EnterFinally { .. } => {}
            Terminator::ExitFinally { finalizer, resumes } => {
                if owner[i] != Some(*finalizer) {
                    return Err(IrError::InvalidExit(at.0));
                }
                let actual = &targets[finalizer.index()];
                if !deferred.contains(&at) && resumes != actual {
                    return Err(IrError::FinalizerCache(at.0));
                }
                *resumes = actual.clone();
            }
            term => {
                for to in term.successors() {
                    if private.contains(&to) {
                        return Err(IrError::ResumePredecessor(to.0));
                    }
                    let mut active = owner[i];
                    while active != owner[to.index()] {
                        let Some(f) = active else {
                            return Err(IrError::InvalidBodyEdge(at.0, to.0));
                        };
                        active = parents[f.index()];
                    }
                }
            }
        }
    }
    results.validate_frames(blocks, locals, &owner, &saved)
}

/// Concrete control states separate invocations of the same cleanup body.
/// A jump out of a body overrides precisely the pending frames it leaves.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct FramePoint(pub BlockId, Vec<(FinalizerId, BlockId)>);
impl FramePoint {
    pub(super) fn entry() -> Self {
        Self(BlockId(0), vec![])
    }
    pub(super) fn next(&self, term: &Terminator, owner: &[Owner]) -> Vec<Self> {
        let mut stack = self.1.clone();
        match term {
            Terminator::EnterFinally {
                finalizer,
                entry,
                resume,
                ..
            } => {
                stack.push((*finalizer, *resume));
                vec![Self(*entry, stack)]
            }
            Terminator::ExitFinally { .. } => stack
                .pop()
                .map(|(_, resume)| Self(resume, stack))
                .into_iter()
                .collect(),
            _ => term
                .successors()
                .into_iter()
                .map(|to| {
                    let mut active = stack.clone();
                    while active.last().map(|x| x.0) != owner[to.index()] && !active.is_empty() {
                        active.pop();
                    }
                    Self(to, active)
                })
                .collect(),
        }
    }
}
