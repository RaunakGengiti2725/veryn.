//! Suspended exits carry their destination across a single shared cleanup.
//! Handler stack order is lexical, including iterator boundaries. A close
//! runs after its own frame is removed, so its failure never retries it.
use super::{branches::Task, failures::Handler, *};
use PendingKind::*;

#[derive(Default)]
pub(super) struct Cleanup {
    pub(super) depth: usize,
    bodies: Vec<Vec<BlockId>>,
}

pub(super) struct Site {
    at: BlockId,
    resume: BlockId,
    action: Action,
}

#[derive(Clone)]
struct Action {
    kind: PendingKind,
    value: Option<Operand>,
    stop: usize,
    dest: Option<BlockId>,
}

impl State<'_> {
    pub(super) fn new_at(&mut self, depth: usize) -> BlockId {
        let b = self.builder.block();
        if depth != 0 {
            self.cleanup.bodies[depth - 1].push(b);
        }
        b
    }

    pub(super) fn new_block(&mut self) -> BlockId {
        self.new_at(self.cleanup.depth)
    }

    pub(super) fn handler(&self) -> Handler {
        Handler::new(self.aliases.len(), self.cleanup.depth)
    }

    pub(super) fn protected(&self) -> bool {
        self.handlers.iter().any(|h| h.iterator.is_none())
    }

    fn close(&mut self, t: &Tree<'_>, i: usize, iterable: Operand) -> Result<(), UnknownCause> {
        self.emit(
            t,
            i,
            Instr::Unsupported {
                dst: None,
                reason: veryn_core::ir::UnsupportedReason::ControlFlow,
                operands: vec![iterable],
            },
        )?;
        self.flush(t, i)
    }

    pub(super) fn finish_iterator(&mut self, t: &Tree<'_>, i: usize) -> Result<(), UnknownCause> {
        self.flush(t, i)?;
        let h = self.handlers.pop().ok_or(UNSUPPORTED)?;
        if let Some(landing) = h.landing {
            // The landing is shared only by implicit failures. Explicit
            // throws carry their own snapshot along a separate close path.
            let saved = (
                self.block,
                self.index,
                self.live,
                std::mem::replace(&mut self.initialized, h.ready),
            );
            self.start(landing);
            self.close(t, i, h.iterator.ok_or(UNSUPPORTED)?)?;
            let target = self.record_failure(true)?;
            self.end(t, i, self.block, Terminator::Goto(target))?;
            (self.block, self.index, self.live, self.initialized) = saved;
        }
        Ok(())
    }

    pub(super) fn abrupt(
        &mut self,
        t: &Tree<'_>,
        i: usize,
        kind: PendingKind,
        mut value: Option<Operand>,
        stop: usize,
        dest: Option<BlockId>,
    ) -> Result<(), UnknownCause> {
        if self.handlers[stop..]
            .iter()
            .any(|h| h.pending.is_some() || h.iterator.is_some())
            && let Some(src) = value.take()
        {
            let dst = self.builder.temp();
            self.emit(t, i, Instr::Assign { dst, src })?;
            value = Some(Operand::Local(dst));
        }
        self.route(
            t,
            i,
            Action {
                kind,
                value,
                stop,
                dest,
            },
        )
    }

    fn route(&mut self, t: &Tree<'_>, i: usize, action: Action) -> Result<(), UnknownCause> {
        self.flush(t, i)?;
        let depth = self.cleanup.depth;
        let mut removed = vec![];
        while self.handlers.len() > action.stop {
            let h = self.handlers.last().ok_or(UNSUPPORTED)?;
            if h.pending.is_some() {
                if h.owner != self.cleanup.depth {
                    let bridge = self.new_at(h.owner);
                    self.end(t, i, self.block, Terminator::Goto(bridge))?;
                    self.cleanup.depth = self.handlers.last().ok_or(UNSUPPORTED)?.owner;
                    self.start(bridge);
                }
                self.enter(t, i, action.clone())?;
                break;
            }
            if h.iterator.is_none() && action.kind == Throw {
                let landing = self.record_failure(false)?;
                let h = self.handlers.last_mut().ok_or(UNSUPPORTED)?;
                let dst = *h
                    .payload
                    .get_or_insert_with(|| self.builder.local("#exception"));
                self.emit(
                    t,
                    i,
                    Instr::Assign {
                        dst,
                        src: action.value.clone().ok_or(UNSUPPORTED)?,
                    },
                )?;
                self.end(t, i, self.block, Terminator::Goto(landing))?;
                self.live = false;
                break;
            }
            let popped = self.handlers.pop().ok_or(UNSUPPORTED)?;
            if let Some(iterable) = popped.iterator.clone() {
                self.close(t, i, iterable)?;
            }
            removed.push(popped);
        }
        if self.live {
            let term = match action.kind {
                Return => Terminator::Return(action.value),
                Throw => Terminator::Throw(action.value.ok_or(UNSUPPORTED)?),
                Continue => Terminator::Goto(self.loop_back()?),
                _ => Terminator::Goto(action.dest.ok_or(UNSUPPORTED)?),
            };
            self.end(t, i, self.block, term)?;
            self.live = false;
        }
        self.handlers.extend(removed.into_iter().rev());
        self.cleanup.depth = depth;
        Ok(())
    }

    fn enter(&mut self, t: &Tree<'_>, i: usize, action: Action) -> Result<(), UnknownCause> {
        let resume = self.new_block();
        let h = self.handlers.last_mut().ok_or(UNSUPPORTED)?;
        let sites = h.pending.as_mut().ok_or(UNSUPPORTED)?;
        if sites.is_empty() && h.landing.is_none() {
            h.ready = self.initialized.clone();
        } else {
            h.ready.retain(|id| self.initialized.contains(id));
        }
        for alias in &self.aliases[h.alias_depth..] {
            h.ready.remove(alias);
        }
        self.locations
            .insert(Point::Terminator(self.block), t.at(i));
        sites.push(Site {
            at: self.block,
            resume,
            action,
        });
        self.live = false;
        Ok(())
    }

    pub(super) fn normal(&mut self, t: &Tree<'_>, i: usize) -> Result<(), UnknownCause> {
        self.flush(t, i)?;
        self.enter(
            t,
            i,
            Action {
                kind: Normal,
                value: None,
                stop: 0,
                dest: None,
            },
        )
    }

    pub(super) fn finalize(
        &mut self,
        t: &Tree<'_>,
        i: usize,
        stack: &mut Vec<Task>,
    ) -> Result<(), UnknownCause> {
        if self.live {
            self.normal(t, i)?;
        }
        let mut h = self.handlers.pop().ok_or(UNSUPPORTED)?;
        self.initialized = h.ready.clone();
        if let Some(block) = h.landing.take() {
            self.start(block);
            let src = self.opaque_exception(t, i)?;
            self.flush(t, i)?;
            // Read a marked result only on its success edge. A cleanup
            // that always overrides can leave the private resume dead.
            let dst = self.builder.temp();
            self.emit(t, i, Instr::Assign { dst, src })?;
            let exc = Operand::Local(dst);
            self.handlers.push(h);
            self.enter(
                t,
                i,
                Action {
                    kind: Throw,
                    value: Some(exc),
                    stop: 0,
                    dest: None,
                },
            )?;
            h = self.handlers.pop().ok_or(UNSUPPORTED)?;
        }
        let sites = h.pending.ok_or(UNSUPPORTED)?;
        if sites.is_empty() {
            return Ok(());
        }
        self.cleanup.bodies.push(vec![]);
        self.cleanup.depth += 1;
        let entry = self.new_block();
        self.start(entry);
        stack.push(Task::Resume(i, sites));
        stack.push(Task::Visit(t.one(t.one(i, Role::Finalizer)?, Role::Body)?));
        Ok(())
    }

    pub(super) fn resume(
        &mut self,
        t: &Tree<'_>,
        i: usize,
        sites: Vec<Site>,
    ) -> Result<(), UnknownCause> {
        self.flush(t, i)?;
        let blocks = self.cleanup.bodies.pop().ok_or(UNSUPPORTED)?;
        self.cleanup.depth -= 1;
        let id = self.builder.finalizer(blocks[0], blocks);
        let falls = self.live;
        if falls {
            self.locations
                .insert(Point::Terminator(self.block), t.at(i));
            self.builder.exit_finally(self.block, id);
        }
        let mut join = None;
        let ready = self.initialized.clone();
        for Site { at, resume, action } in sites {
            let kind = action.kind;
            self.builder.enter_finally(at, id, kind, resume);
            self.initialized = ready.clone();
            self.start(resume);
            if !falls {
                let term = match kind {
                    Return => Terminator::Return(action.value),
                    Throw => Terminator::Throw(action.value.ok_or(UNSUPPORTED)?),
                    _ => {
                        let dead = self.new_block();
                        self.end(t, i, dead, Terminator::Return(None))?;
                        Terminator::Goto(dead)
                    }
                };
                self.end(t, i, resume, term)?;
            } else if kind == Normal {
                let dest = *join.get_or_insert_with(|| self.new_block());
                self.end(t, i, resume, Terminator::Goto(dest))?;
            } else {
                // A saved-value chain cannot leave its immediate body
                // en route to an enclosing finalizer or catch.
                if matches!(kind, Return | Throw)
                    && self
                        .handlers
                        .iter()
                        .rev()
                        .find(|h| h.pending.is_some() || (kind == Throw && h.iterator.is_none()))
                        .is_some_and(|h| h.owner < self.cleanup.depth)
                {
                    return Err(UNSUPPORTED);
                }
                if matches!(kind, Break | Continue) {
                    let bridge = self.new_block();
                    self.end(t, i, resume, Terminator::Goto(bridge))?;
                    self.start(bridge);
                }
                self.route(t, i, action)?;
            }
        }
        self.live = false;
        if let Some(join) = join {
            self.start(join);
        }
        Ok(())
    }
}
