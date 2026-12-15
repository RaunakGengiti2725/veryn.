use super::*;

// Allocate the catch entry only on the first reachable incoming edge.
// A nested catch executes with its own handler already popped.
pub(in super::super) struct Handler {
    depth: usize,
    entry: Option<BlockId>,
    defined: BTreeSet<LocalId>,
    payload: Option<LocalId>,
    implicit: bool,
    explicit: bool,
}

impl Context<'_, '_, '_> {
    fn landing(&mut self, implicit: bool, span: Span) -> Build<(BlockId, usize)> {
        let invalid = (Reason::ControlFlow, span);
        let entry = self.handlers.last().ok_or(invalid)?.entry;
        let target = entry.unwrap_or_else(|| self.new_block());
        let handler = self.handlers.last_mut().ok_or(invalid)?;
        if entry.is_none() {
            handler.entry = Some(target);
            handler.defined = self.defined.clone();
        } else {
            handler.defined.retain(|id| self.defined.contains(id));
        }
        handler.implicit |= implicit;
        handler.explicit |= !implicit;
        Ok((target, handler.depth))
    }

    pub(in super::super) fn mark_failure(&mut self, at: InstrRef, span: Span) -> Build<()> {
        let (target, depth) = self.landing(true, span)?;
        // Iterator cleanup only reads saved sources. It never changes var
        // targets, so merge them directly at the handler on every failure.
        let slots = self.opaque.get(&at.block).cloned();
        let values = self.vars.get(&at.block).cloned();
        self.merge_inputs(target, slots.as_ref(), values.as_ref());
        if let Some((marks, _)) = self.regions.get_mut(&at.block) {
            marks.push(at.index);
            return Ok(());
        }
        let unwind = if self.frames[depth..]
            .iter()
            .any(|f| f.close_source.is_some())
        {
            let cleanup = self.new_block();
            self.block = Some(cleanup);
            self.close_iterators(depth, span)?;
            self.end(Terminator::Goto(target), span);
            self.block = Some(at.block);
            cleanup
        } else {
            target
        };
        self.regions.insert(at.block, (vec![at.index], unwind));
        Ok(())
    }

    pub(in super::super) fn finish_region(&mut self, span: Span) {
        if let Some((marks, unwind)) = self.block.and_then(|b| self.regions.remove(&b)) {
            let normal = self.new_block();
            self.terminate(
                Terminator::Region {
                    marks,
                    normal,
                    unwind,
                },
                span,
            );
            self.block = Some(normal);
        }
    }

    pub(super) fn raise(&mut self, value: Operand, span: Span) -> Build<()> {
        let Some(handler) = self.handlers.last() else {
            self.close_iterators(0, span)?;
            self.end(Terminator::Throw(value), span);
            return Ok(());
        };
        if let Some(slot) = handler.payload {
            self.assign(slot, value, span)?;
        }
        let (target, depth) = self.landing(false, span)?;
        self.close_iterators(depth, span)?;
        self.end(Terminator::Goto(target), span);
        Ok(())
    }

    pub(super) fn try_catch(&mut self, t: &TryStatement<'_>) -> Build<()> {
        let Some(catch) = t.handler.as_ref().filter(|_| t.finalizer.is_none()) else {
            self.end(Terminator::Unknown(Reason::ExceptionHandling), t.span);
            return Ok(());
        };
        let binding = if let Some(p) = &catch.param {
            let BindingPattern::BindingIdentifier(name) = &p.pattern else {
                self.end(Terminator::Unknown(Reason::ExceptionHandling), p.span);
                return Ok(());
            };
            let id = name
                .symbol_id
                .get()
                .ok_or((Reason::ExceptionHandling, name.span))?;
            self.index
                .sem
                .scoping()
                .get_resolved_references(id)
                .any(|r| r.is_value())
                .then_some(name)
        } else {
            None
        };
        self.finish_region(t.block.span);
        self.handlers.push(Handler {
            depth: self.frames.len(),
            entry: None,
            defined: BTreeSet::new(),
            payload: binding.map(|_| self.builder.local("<throw>")),
            implicit: false,
            explicit: false,
        });
        self.statements(&t.block.body)?;
        self.finish_region(t.block.span);
        let handler = self.handlers.pop().ok_or((Reason::ControlFlow, t.span))?;
        let Some(entry) = handler.entry else {
            return Ok(());
        };
        let normal = self.block.replace(entry);
        let defined = std::mem::replace(&mut self.defined, handler.defined);
        if let (Some(name), Some(payload)) = (binding, handler.payload) {
            let slot = self.bind(name)?;
            // A same-name var initializer writes this catch binding, not
            // its hoisted counterpart. The declaration index alone cannot
            // establish that the initializer has executed on this path.
            self.vars
                .entry(entry)
                .or_default()
                .insert(slot, VarTarget::Dynamic);
            // No implicit exception object exists in this IR. When only
            // implicit failures reach the handler, the payload is an unknown
            // escaped value. On mixed paths an explicitly thrown local may not
            // be escaped, so the real binding stays uninitialized and reads
            // fail closed.
            if handler.implicit && !handler.explicit {
                self.emit_marked(
                    Instr::Unsupported {
                        dst: Some(slot),
                        reason: Reason::ExceptionHandling,
                        operands: Vec::new(),
                    },
                    false,
                    name.span,
                )?;
            } else if handler.implicit {
                self.opaque.entry(entry).or_default().insert(slot);
            } else {
                self.assign(slot, Operand::Local(payload), name.span)?;
            }
        }
        self.statements(&catch.body.body)?;
        if let Some(success) = normal {
            if self.block.is_some() {
                let join = self.new_block();
                self.end(Terminator::Goto(join), catch.span);
                self.block = Some(success);
                self.end(Terminator::Goto(join), t.block.span);
                self.block = Some(join);
                self.defined.retain(|id| defined.contains(id));
            } else {
                self.block = Some(success);
                self.defined = defined;
            }
        }
        Ok(())
    }
}
