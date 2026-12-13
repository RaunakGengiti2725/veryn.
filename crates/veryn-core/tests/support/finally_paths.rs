//! Concrete, bounded interpreter for opaque control flow. Independent of
//! structural successor caches and all dataflow passes.
use veryn_core::ir::{BlockId, FinalizerId, FunctionIr, PendingKind, Terminator};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Enter,
    Resume,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub step: usize,
    pub finalizer: FinalizerId,
    pub kind: PendingKind,
    pub action: Action,
    pub resume: BlockId,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Path {
    pub blocks: Vec<BlockId>,
    pub events: Vec<Event>,
    /// Block step and instruction index of each failing operation.
    pub failures: Vec<(usize, u32)>,
}

#[derive(Clone, Default)]
struct State {
    path: Path,
    stack: Vec<Event>,
    // Distinguish visits to shared code with different continuations.
    visits: Vec<(BlockId, Vec<BlockId>)>,
}

/// Enumerate both arms, each individual failure and up to two loop
/// backedges. Truncated prefixes are never returned as completed paths.
pub fn enumerate(ir: &FunctionIr) -> Vec<Path> {
    let mut paths = vec![];
    let mut work = vec![(ir.entry(), State::default())];
    while let Some((at, mut state)) = work.pop() {
        let key = (at, state.stack.iter().map(|e| e.resume).collect());
        let visits = state.visits.iter().filter(|k| **k == key).count();
        if visits >= 3 {
            continue;
        }
        // After two trips through a loop, allow the header's exit test,
        // but never take a third edge back into the same loop body.
        let taken: Vec<_> = if visits == 2 {
            state
                .visits
                .iter()
                .enumerate()
                .filter(|(_, k)| **k == key)
                .map(|(i, _)| state.path.blocks[i + 1])
                .collect()
        } else {
            vec![]
        };
        state.visits.push(key);
        let step = state.path.blocks.len();
        state.path.blocks.push(at);
        let b = ir.block(at).unwrap();
        let mut jump = |to: BlockId, mut next: State| {
            if taken.contains(&to) {
                return;
            }
            // Leaving a body by an ordinary edge discards its pending action.
            let owner = ir.finalizers().iter().position(|f| f.body.contains(&to));
            while next.stack.last().map(|e| e.finalizer.index()) != owner {
                next.stack.pop().expect("ordinary edge into a body");
            }
            work.push((to, next));
        };
        match b.terminator() {
            Terminator::EnterFinally {
                finalizer,
                kind,
                resume,
                ..
            } => {
                let event = Event {
                    step,
                    action: Action::Enter,
                    finalizer: *finalizer,
                    kind: *kind,
                    resume: *resume,
                };
                state.stack.push(event);
                state.path.events.push(event);
                work.push((ir.finalizers()[finalizer.index()].entry, state));
            }
            Terminator::ExitFinally { .. } => {
                let frame = state.stack.pop().unwrap();
                state.path.events.push(Event {
                    step,
                    action: Action::Resume,
                    ..frame
                });
                work.push((frame.resume, state));
            }
            Terminator::Return(_) | Terminator::Throw(_) | Terminator::Unknown(_) => {
                paths.push(state.path)
            }
            Terminator::Goto(to) => jump(*to, state),
            Terminator::Branch { then_, else_, .. } => {
                jump(*else_, state.clone());
                jump(*then_, state);
            }
            Terminator::Completion { normal, unwind }
            | Terminator::Region { normal, unwind, .. } => {
                for index in 0..b.instrs().len() {
                    if b.completes(index) {
                        let mut failed = state.clone();
                        failed.path.failures.push((step, index as u32));
                        jump(*unwind, failed);
                    }
                }
                jump(*normal, state);
            }
        }
    }
    paths
}
