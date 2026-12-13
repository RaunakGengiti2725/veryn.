//! Structural validation and correlated traversal for shared cleanup bodies.
use super::{
    Block, BlockId, IrError, LocalId, LocalName, Operand, Terminator, completion::Results,
    index_u32,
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

// Follow forwarding continuations to the ultimate saved payload. A cleanup
// cannot change a single-definition temporary by assigning the source local.
fn payload(
    blocks: &[Block],
    kind: PendingKind,
    mut resume: BlockId,
) -> Result<Option<LocalId>, IrError> {
    let mut seen = BTreeSet::new();
    loop {
        let b = &blocks[resume.index()];
        if !b.instrs.is_empty() || !seen.insert(resume) {
            return Err(IrError::ResumeKind(resume.0));
        }
        match (&b.term, kind) {
            (
                Terminator::EnterFinally {
                    kind: k, resume: r, ..
                },
                _,
            ) if *k == kind => resume = *r,
            (Terminator::Return(v), PendingKind::Return) => {
                return Ok(match v {
                    Some(Operand::Local(id)) => Some(*id),
                    _ => None,
                });
            }
            (Terminator::Throw(v), PendingKind::Throw) => {
                return Ok(match v {
                    Operand::Local(id) => Some(*id),
                    _ => None,
                });
            }
            (
                Terminator::Goto(_),
                PendingKind::Normal | PendingKind::Break | PendingKind::Continue,
            ) => return Ok(None),
            _ => return Err(IrError::ResumeKind(resume.0)),
        }
    }
}

// A chain handing a pending action outwards cannot revisit a body,
// even if each individual continuation has a different block id.
fn check_forwarding(targets: &[Vec<BlockId>], blocks: &[Block]) -> Result<(), IrError> {
    let mut degree = vec![0usize; targets.len()];
    let next = |i: usize| {
        targets[i]
            .iter()
            .filter_map(|r| match blocks[r.index()].term {
                Terminator::EnterFinally { finalizer, .. } => Some(finalizer.index()),
                _ => None,
            })
    };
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
            kind,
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
            if let Some(id) = payload(blocks, kind, resume)? {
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
    check_forwarding(&targets, blocks)?;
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
