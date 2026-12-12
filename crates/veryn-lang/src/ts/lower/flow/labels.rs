use super::*;

impl Context<'_, '_, '_> {
    pub(super) fn labeled(&mut self, first: &LabeledStatement<'_>) -> Build<()> {
        // A chain names one statement. Only a directly labeled loop can
        // supply a continue destination, even when a block starts with a loop.
        let depth = self.frames.len();
        let mut current = first;
        let body = loop {
            if self
                .labels
                .insert(current.label.name.to_string(), depth)
                .is_some()
            {
                return Err((Reason::ControlFlow, current.span));
            }
            match &current.body {
                Statement::LabeledStatement(next) => current = next,
                body => break body,
            }
        };
        let own_frame = !matches!(
            body,
            Statement::WhileStatement(_)
                | Statement::DoWhileStatement(_)
                | Statement::ForStatement(_)
                | Statement::ForInStatement(_)
                | Statement::ForOfStatement(_)
                | Statement::SwitchStatement(_)
        );
        if own_frame {
            self.frames.push(JumpFrame {
                kind: FrameKind::Label,
                ..JumpFrame::default()
            });
        }
        self.statement(body)?;
        if own_frame
            && let Some(exit) = self
                .frames
                .pop()
                .ok_or((Reason::ControlFlow, first.span))?
                .exit
        {
            self.end(Terminator::Goto(exit), first.span);
            self.block = Some(exit);
        }
        self.labels.retain(|_, target| *target != depth);
        Ok(())
    }

    pub(super) fn jump(&mut self, exiting: bool, label: Option<&str>, span: Span) -> Build<()> {
        let bad = (Reason::ControlFlow, span);
        let index = match label {
            Some(name) => self.labels.get(name).copied(),
            None => self.frames.iter().rposition(|frame| {
                frame.kind == FrameKind::Loop || (exiting && frame.kind == FrameKind::Switch)
            }),
        }
        .ok_or(bad)?;
        let frame = self.frames.get(index).ok_or(bad)?;
        if !exiting && frame.kind != FrameKind::Loop {
            return Err(bad);
        }
        // An infinite loop without a break must never gain a successor.
        let dest = if exiting { frame.exit } else { frame.resume };
        let dest = dest.unwrap_or_else(|| self.new_block());
        if exiting {
            self.frames[index].exit = Some(dest);
        } else {
            self.frames[index].resume = Some(dest);
        }
        // A continue retains the target iterator. Both jumps leave all
        // intervening loops, without popping frames needed by sibling paths.
        self.close_iterators(index + usize::from(!exiting), span)?;
        self.end(Terminator::Goto(dest), span);
        Ok(())
    }
}
