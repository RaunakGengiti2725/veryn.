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
            // The test keeps its own effects. The strict comparison, like `===`,
            // passes neither value to unknown code.
            self.expr(test)?;
            let cond = self.unsupported(Reason::Expression, vec![], test.span())?;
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

        self.frames.push(JumpFrame {
            kind: FrameKind::Switch,
            exit,
            ..JumpFrame::default()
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
        if let Some(end) = self.frames.pop().ok_or((Reason::ControlFlow, s.span))?.exit {
            self.end(Terminator::Goto(end), s.span);
            self.block = Some(end);
        }
        Ok(())
    }
}

impl Index<'_, '_> {
    // Nested functions do not inherit the owner's flow slots. A declaration
    // inside a case or labeled statement may be skipped even when its symbol has a unique arrow.
    pub(in super::super) fn record_capture_origins(
        &mut self,
        id: NodeId,
        v: &VariableDeclaration<'_>,
    ) {
        let nodes = self.sem.nodes();
        // Require the closure creation to follow the initializer in the
        // same statement list. In particular, neither a conditional arm nor
        // a zero-trip loop body dominates the statement after it. A classic
        // for initializer, unlike its body, executes on entry to the loop.
        let mut parents = nodes.ancestor_kinds(id);
        let mut parent = parents.next();
        if matches!(parent, Some(AstKind::ExportDeclaration(_))) {
            parent = parents.next();
        }
        let mut statement_end = v.span.end;
        if let Some(AstKind::ForStatement(f)) = parent
            && matches!(&f.init, Some(ForStatementInit::VariableDeclaration(init)) if init.node_id.get() == id)
        {
            statement_end = f.span.end;
            parent = parents.next();
            while matches!(parent, Some(AstKind::LabeledStatement(_))) {
                parent = parents.next();
            }
        }
        let (end, protected) = match parent {
            Some(AstKind::Program(p)) => (p.span.end, false),
            Some(AstKind::FunctionBody(body)) => (body.span.end, false),
            Some(AstKind::SwitchCase(case)) => (case.span.end, true),
            Some(AstKind::BlockStatement(block)) => (block.span.end, true),
            _ => (statement_end, true),
        };
        for d in &v.declarations {
            let Some(init) = &d.init else {
                // A bare var redeclaration leaves even a hoisted function intact.
                continue;
            };
            let Some(binding) = d.id.get_binding_identifier() else {
                // Destructuring writes the bound leaves, never the property
                // keys or default expressions. No leaf inherits the RHS key.
                for symbol in d.id.get_symbol_ids() {
                    self.capture_origins.insert(
                        symbol,
                        CaptureOrigin {
                            function: None,
                            region: d.span,
                            protected: true,
                        },
                    );
                }
                continue;
            };
            let Some(symbol) = binding.symbol_id.get() else {
                continue;
            };
            let function = match init.get_inner_expression() {
                Expression::ArrowFunctionExpression(f) => Some(f.node_id.get()),
                Expression::FunctionExpression(f) => Some(f.node_id.get()),
                _ => None,
            };
            let origin = CaptureOrigin {
                function,
                region: Span::new(d.span.end, end),
                protected,
            };
            // A single protected initializer can supersede an earlier ordinary
            // value on its own straight-line suffix. A later write outside that
            // suffix or multiple protected writes require flow evidence.
            self.capture_origins
                .entry(symbol)
                .and_modify(|old| {
                    if protected && !old.protected {
                        old.protected = true;
                        old.function = function;
                        old.region = origin.region;
                    } else {
                        old.function = None;
                    }
                })
                .or_insert(origin);
        }
    }

    pub(in super::super) fn switch_initialized(
        &self,
        symbol: SymbolId,
        i: &IdentifierReference<'_>,
    ) -> bool {
        let Some(origin) = self.capture_origins.get(&symbol) else {
            return true;
        };
        // The symbol index can name a different declaration of this binding.
        // Compare the full key, including its disambiguator, before trusting it.
        let nodes = self.sem.nodes();
        let Some(function) = origin.function else {
            return false;
        };
        let Some(key) = self.functions.get(&function) else {
            return false;
        };
        let call = nodes
            .ancestor_ids(i.node_id.get())
            .find_map(|id| self.calls.get(&id));
        if !matches!(call.and_then(|c|c.resolved.as_ref()),Some(Callee::Local(target)) if target==key)
        {
            return false;
        }
        let region = origin.region;
        region.contains_inclusive(i.span)
            && !nodes
                .ancestor_kinds(i.node_id.get())
                .take_while(|k| region.contains_inclusive(k.span()))
                .any(|k| matches!(k,AstKind::Function(f) if f.is_declaration()))
    }
}
