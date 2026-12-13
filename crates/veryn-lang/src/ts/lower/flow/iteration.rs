use super::*;

pub(super) fn binding<'b, 'a>(left: &'b ForStatementLeft<'a>) -> Option<&'b BindingIdentifier<'a>> {
    let ForStatementLeft::VariableDeclaration(v) = left else {
        return None;
    };
    let [d] = v.declarations.as_slice() else {
        return None;
    };
    d.id.get_binding_identifier()
}

impl Context<'_, '_, '_> {
    pub(super) fn iteration(
        &mut self,
        left: &ForStatementLeft<'_>,
        right: &Expression<'_>,
        body: &Statement<'_>,
        of: bool,
        span: Span,
    ) -> Build<()> {
        let bad = (Reason::ControlFlow, left.span());
        let target = match left {
            ForStatementLeft::VariableDeclaration(v) => {
                if matches!(
                    v.kind,
                    VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing
                ) {
                    return Err((Reason::ScopedResource, v.span));
                }
                if v.declarations.iter().any(|d| d.init.is_some()) {
                    return Err(bad);
                }
                // Lexical names shadow the RHS but are not initialized until success.
                self.bind(binding(left).ok_or(bad)?)?
            }
            ForStatementLeft::AssignmentTargetIdentifier(i) => {
                let symbol = self.index.symbol(i).ok_or(bad)?;
                let flags = self.index.sem.scoping().symbol_flags(symbol);
                if !flags.is_variable() || flags.is_const_variable() {
                    return Err((Reason::Expression, i.span));
                }
                self.local(i)?.ok_or(bad)?
            }
            _ => return Err(bad),
        };
        // The target or body can overwrite the original source slot.
        let input = self.expr(right)?;
        let source = self.builder.temp();
        self.assign(source, input, right.span())?;
        let header = self.new_block();
        self.end(Terminator::Goto(header), span);
        self.invalidate_targets(header, span);
        self.block = Some(header);
        let enter = self.new_block();
        let exit = self.new_block();
        self.frames.push(JumpFrame {
            exit: Some(exit),
            close_source: of.then_some(source),
            ..JumpFrame::default()
        });
        // Availability and the yielded key/value are independent, even for falsey values.
        let cond = self.unsupported(
            Reason::ControlFlow,
            vec![Operand::Local(source)],
            right.span(),
        )?;
        self.end(
            Terminator::Branch {
                cond,
                then_: enter,
                else_: exit,
            },
            span,
        );
        self.block = Some(enter);
        let value = self.unsupported(
            Reason::Expression,
            vec![Operand::Local(source)],
            left.span(),
        )?;
        self.assign(target, value, left.span())?;
        self.loop_body(body, span)?;
        self.finish_loop(header, span)
    }

    fn close_iterator(&mut self, source: LocalId, span: Span) -> Build<()> {
        // Cleanup runs on the way out, including to a handler; never mark it.
        self.emit_marked(
            Instr::Unsupported {
                dst: None,
                reason: Reason::ControlFlow,
                operands: vec![Operand::Local(source)],
            },
            false,
            span,
        )?;
        Ok(())
    }

    pub(super) fn close_iterators(&mut self, first: usize, span: Span) -> Build<()> {
        for index in (first..self.frames.len()).rev() {
            if let Some(source) = self.frames[index].close_source {
                self.close_iterator(source, span)?;
            }
        }
        Ok(())
    }
}
