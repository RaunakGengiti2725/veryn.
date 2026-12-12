use super::*;

impl Context<'_, '_, '_> {
    pub(super) fn switch(&mut self, s: &SwitchStatement<'_>) -> Build<()> {
        let input = self.expr(&s.discriminant)?;
        if s.cases.is_empty() {
            return Ok(());
        }
        let saved = self.builder.temp();
        self.assign(saved, input, s.discriminant.span())?;

        // All tests and bodies share one lexical environment. A direct
        // jump to any clause bypasses every preceding initializer.
        let mut lexical = Vec::new();
        let mut boundaries = Vec::new();
        for case in &s.cases {
            for stmt in &case.consequent {
                match stmt {
                    Statement::VariableDeclaration(v)
                        if !v.declare && v.kind != VariableDeclarationKind::Var =>
                    {
                        for d in &v.declarations {
                            let b =
                                d.id.get_binding_identifier()
                                    .ok_or((Reason::Destructuring, d.span))?;
                            lexical.push(self.bind(b)?);
                        }
                    }
                    Statement::FunctionDeclaration(f) if f.body.is_some() => {
                        // Block functions would have to be hoisted across all cases.
                        return Err((Reason::ControlFlow, f.span));
                    }
                    Statement::ClassDeclaration(c) if !c.declare => {
                        return Err((Reason::ControlFlow, c.span));
                    }
                    _ => {}
                }
            }
            boundaries.push(lexical.len());
        }
        let bodies: Vec<_> = s.cases.iter().map(|_| self.new_block()).collect();
        let default = s.cases.iter().position(|case| case.test.is_none());
        let exit = default.is_none().then(|| self.new_block());
        let miss = default
            .map(|i| bodies[i])
            .or(exit)
            .ok_or((Reason::ControlFlow, s.span))?;

        // A middle default is a fallback only after the final failed test.
        let mut tests = s
            .cases
            .iter()
            .zip(&bodies)
            .filter_map(|(case, &body)| case.test.as_ref().map(|test| (test, body)))
            .peekable();
        while let Some((test, body)) = tests.next() {
            let value = self.expr(test)?;
            let cond = self.unsupported(
                Reason::Expression,
                vec![Operand::Local(saved), value],
                test.span(),
            )?;
            let next = tests.peek().is_some().then(|| self.new_block());
            self.end(
                Terminator::Branch {
                    cond,
                    then_: body,
                    else_: next.unwrap_or(miss),
                },
                test.span(),
            );
            self.block = next;
        }
        // Only default-only switches still have an open selection block.
        self.end(Terminator::Goto(miss), s.span);

        self.loops.push(LoopFrame {
            switch: true,
            exit,
            ..LoopFrame::default()
        });
        let mut start = 0;
        for ((case, body), end) in s.cases.iter().zip(bodies).zip(boundaries) {
            self.end(Terminator::Goto(body), case.span);
            self.block = Some(body);
            for stmt in &case.consequent {
                if self.block.is_none() {
                    break;
                }
                self.statement(stmt)?;
            }
            // The next body also has a direct entry from selection.
            for slot in &lexical[start..end] {
                self.defined.remove(slot);
            }
            start = end;
        }
        if let Some(end) = self.loops.pop().ok_or((Reason::ControlFlow, s.span))?.exit {
            self.end(Terminator::Goto(end), s.span);
            self.block = Some(end);
        }
        Ok(())
    }
}

impl Index<'_, '_> {
    // Nested functions do not inherit the owner's flow slots. A declaration
    // inside a case may be skipped even when its symbol has a unique arrow.
    pub(in super::super) fn record_switch_initializers(
        &mut self,
        id: NodeId,
        v: &VariableDeclaration<'_>,
    ) {
        let nodes = self.sem.nodes();
        if !nodes
            .ancestor_kinds(id)
            .take_while(|k| {
                !matches!(
                    k,
                    AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)
                )
            })
            .any(|k| matches!(k, AstKind::SwitchCase(_)))
        {
            return;
        }
        let end = match nodes.parent_kind(id) {
            AstKind::SwitchCase(case) => case.span.end,
            AstKind::BlockStatement(block) => block.span.end,
            _ => v.span.end,
        };
        for d in &v.declarations {
            if d.init.is_some()
                && let Some(symbol) =
                    d.id.get_binding_identifier()
                        .and_then(|b| b.symbol_id.get())
            {
                // Only a later creation in this same statement list can rely
                // on the initializer. Multiple initializers need flow evidence.
                self.switch_initializers
                    .entry(symbol)
                    .and_modify(|region| *region = Span::default())
                    .or_insert(Span::new(d.span.end, end));
            }
        }
    }

    pub(in super::super) fn switch_initialized(
        &self,
        symbol: SymbolId,
        i: &IdentifierReference<'_>,
    ) -> bool {
        let Some(region) = self.switch_initializers.get(&symbol) else {
            return true;
        };
        region.contains_inclusive(i.span)
            && !self
                .sem
                .nodes()
                .ancestor_kinds(i.node_id.get())
                .take_while(|k| region.contains_inclusive(k.span()))
                .any(|k| matches!(k,AstKind::Function(f) if f.is_declaration()))
    }
}
