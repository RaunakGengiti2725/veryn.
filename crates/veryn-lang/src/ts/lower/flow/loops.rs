use super::*;

impl Context<'_, '_, '_> {
    pub(super) fn classic_for(&mut self, f: &ForStatement<'_>) -> Build<()> {
        if let Some(init) = &f.init {
            if let ForStatementInit::VariableDeclaration(v) = init {
                // A closure may reference a later binding in this same list.
                self.prebind(v)?;
                self.variables(v)?;
            } else {
                self.expr(
                    init.as_expression()
                        .ok_or((Reason::Expression, init.span()))?,
                )?;
            }
        }
        if self.block.is_some() {
            self.repeated(&f.body, f.test.as_ref(), f.update.as_ref(), false, f.span)?;
        }
        Ok(())
    }

    fn discarded_update(&mut self, update: &Expression<'_>) -> Build<()> {
        if let Expression::UpdateExpression(u) = update.get_inner_expression()
            && let SimpleAssignmentTarget::AssignmentTargetIdentifier(i) = &u.argument
            && let Some(slot) = self.local(i)?
        {
            let symbol = self.index.symbol(i).ok_or((Reason::Expression, i.span))?;
            let flags = self.index.sem.scoping().symbol_flags(symbol);
            if !flags.is_variable() || flags.is_const_variable() {
                return Err((Reason::Expression, u.span));
            }
            // Numeric coercion and arithmetic are opaque. Never reuse the
            // input identity for the value observed on the next iteration.
            let next = self.unsupported(Reason::Expression, vec![Operand::Local(slot)], u.span)?;
            self.assign(slot, next, u.span)?;
        } else {
            self.expr(update)?;
        }
        Ok(())
    }

    // Allocate destinations only when an edge exists. In particular an
    // unconditional loop has no implicit route to the following statement.
    pub(super) fn loop_jump(&mut self, exiting: bool, span: Span) -> Build<()> {
        // Break targets the nearest loop or switch. Continue can cross
        // several switches to reach the update of an enclosing loop.
        let index = self
            .loops
            .iter()
            .rposition(|frame| exiting || !frame.switch)
            .ok_or((Reason::ControlFlow, span))?;
        let frame = &self.loops[index];
        let dest = if exiting { frame.exit } else { frame.resume };
        let dest = dest.unwrap_or_else(|| self.new_block());
        let frame = &mut self.loops[index];
        if exiting {
            frame.exit = Some(dest);
        } else {
            frame.resume = Some(dest);
        }
        if exiting && let Some(source) = frame.close_source {
            self.close_iterator(source, span)?;
        }
        self.end(Terminator::Goto(dest), span);
        Ok(())
    }

    // A later back edge cannot repair a call emitted with a stale target.
    // Include declaration initializers, which need not have write references.
    pub(super) fn invalidate_targets(&mut self, header: BlockId, region: Span) {
        let Some(state) = self.vars.get_mut(&header) else {
            return;
        };
        let sem = self.index.sem;
        let inside = |span| region.contains_inclusive(span);
        for (&symbol, slot) in &self.locals {
            if let Some(target) = state.get_mut(slot)
                && sem
                    .scoping()
                    .get_resolved_references(symbol)
                    .any(|r| r.is_write() && inside(sem.nodes().kind(r.node_id()).span()))
            {
                *target = VarTarget::Dynamic;
            }
        }
        for (_, node) in sem.nodes().iter_enumerated() {
            let binding = match node.kind() {
                AstKind::VariableDeclarator(d) if d.init.is_some() => d.id.get_binding_identifier(),
                // Iteration declarations write on every trip without an initializer.
                AstKind::ForInStatement(f) => iteration::binding(&f.left),
                AstKind::ForOfStatement(f) => iteration::binding(&f.left),
                AstKind::Function(f) if f.body.is_some() => f.id.as_ref(),
                _ => continue,
            };
            if let Some(b) = binding
                && inside(b.span)
                && let Some(id) = b.symbol_id.get()
                && let Some(slot) = self.locals.get(&id)
                && let Some(target) = state.get_mut(slot)
            {
                *target = VarTarget::Dynamic;
            }
        }
    }

    pub(super) fn repeated(
        &mut self,
        body: &Statement<'_>,
        test: Option<&Expression<'_>>,
        update: Option<&Expression<'_>>,
        mandatory: bool,
        span: Span,
    ) -> Build<()> {
        let header = self.new_block();
        self.end(Terminator::Goto(header), span);
        let start = [test, update]
            .into_iter()
            .flatten()
            .map(|e| e.span().start)
            .fold(body.span().start, u32::min);
        self.invalidate_targets(header, Span::new(start, span.end));
        self.loops.push(LoopFrame::default());
        self.block = Some(header);
        if !mandatory && let Some(cond) = test {
            let enter = self.new_block();
            let exit = self.new_block();
            self.loops
                .last_mut()
                .ok_or((Reason::ControlFlow, span))?
                .exit = Some(exit);
            self.condition(cond, enter, exit)?;
            self.block = Some(enter);
        }
        self.loop_body(body, span)?;
        if self.block.is_some() {
            if let Some(step) = update {
                self.discarded_update(step)?;
            }
            if mandatory && let Some(cond) = test {
                let repeat = self.new_block();
                let exit = self
                    .loops
                    .last()
                    .ok_or((Reason::ControlFlow, span))?
                    .exit
                    .unwrap_or_else(|| self.new_block());
                self.loops
                    .last_mut()
                    .ok_or((Reason::ControlFlow, span))?
                    .exit = Some(exit);
                self.condition(cond, repeat, exit)?;
                self.block = Some(repeat);
            }
        }
        self.finish_loop(header, span)
    }

    pub(super) fn loop_body(&mut self, body: &Statement<'_>, span: Span) -> Build<()> {
        self.statement(body)?;
        if let Some(resume) = self.loops.last().ok_or((Reason::ControlFlow, span))?.resume {
            self.end(Terminator::Goto(resume), body.span());
            self.block = Some(resume);
        }
        Ok(())
    }

    pub(super) fn finish_loop(&mut self, header: BlockId, span: Span) -> Build<()> {
        if self.block.is_some() {
            // emit checks writes after capture. Across a back edge even a
            // write before capture may change a live slot on the next trip.
            if !self
                .loops
                .last()
                .ok_or((Reason::ControlFlow, span))?
                .writes
                .is_disjoint(&self.captured)
            {
                return Err((Reason::Expression, span));
            }
            self.end(Terminator::Goto(header), span);
        }
        self.block = self.loops.pop().ok_or((Reason::ControlFlow, span))?.exit;
        Ok(())
    }
}
