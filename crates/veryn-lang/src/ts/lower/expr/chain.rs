use super::*;

impl Context<'_, '_, '_> {
    fn split_nullish(&mut self, src: Operand, span: Span, nullish: BlockId) -> Build<()> {
        let dst = self.builder.temp();
        self.emit(Instr::IsNullish { dst, src }, span)?;
        let next = self.new_block();
        self.end(
            Terminator::Branch {
                cond: Operand::Local(dst),
                then_: nullish,
                else_: next,
            },
            span,
        );
        self.block = Some(next);
        Ok(())
    }

    pub(super) fn nullish(&mut self, l: &LogicalExpression<'_>) -> Build<Operand> {
        let left = self.expr(&l.left)?;
        let rhs = self.new_block();
        let dst = self.builder.local("<join>");
        self.split_nullish(left.clone(), l.left.span(), rhs)?;
        let join = self.new_block();
        self.assign(dst, left, l.span)?;
        self.end(Terminator::Goto(join), l.span);
        self.block = Some(rhs);
        let right = self.expr(&l.right)?;
        self.assign(dst, right, l.span)?;
        self.end(Terminator::Goto(join), l.span);
        self.block = Some(join);
        Ok(Operand::Local(dst))
    }

    pub(super) fn chain(&mut self, c: &ChainExpression<'_>) -> Build<Operand> {
        // Share one exit for all short circuits. Lower it last, after all
        // incoming flow states have been propagated to the bypass block.
        let bypass = self.new_block();
        let value = match &c.expression {
            ChainElement::StaticMemberExpression(m) => self.chain_static(m, bypass)?,
            ChainElement::ComputedMemberExpression(m) => self.chain_computed(m, bypass, false)?,
            ChainElement::CallExpression(call) => self.chain_call(call, bypass)?,
            ChainElement::TSNonNullExpression(n) => self.chain_value(&n.expression, bypass)?,
            _ => return Err((Reason::ControlFlow, c.span)),
        };
        let dst = self.builder.local("<join>");
        let join = self.new_block();
        self.assign(dst, value, c.span)?;
        self.end(Terminator::Goto(join), c.span);
        self.block = Some(bypass);
        self.assign(dst, Operand::Const(ConstValue::Undefined), c.span)?;
        self.end(Terminator::Goto(join), c.span);
        self.block = Some(join);
        Ok(Operand::Local(dst))
    }

    // Only the receiver spine shares the bypass. Keys, arguments and
    // parenthesized chains are separate expressions with their own joins.
    fn chain_value(&mut self, e: &Expression<'_>, bypass: BlockId) -> Build<Operand> {
        match e.get_inner_expression() {
            Expression::StaticMemberExpression(m) => self.chain_static(m, bypass),
            Expression::ComputedMemberExpression(m) => self.chain_computed(m, bypass, false),
            Expression::CallExpression(c) => self.chain_call(c, bypass),
            _ => self.expr(e),
        }
    }

    fn receiver(&mut self, e: &Expression<'_>, optional: bool, bypass: BlockId) -> Build<Operand> {
        let obj = self.chain_value(e, bypass)?;
        if optional {
            self.split_nullish(obj.clone(), e.span(), bypass)?;
        }
        Ok(obj)
    }

    fn chain_static(&mut self, m: &StaticMemberExpression<'_>, bypass: BlockId) -> Build<Operand> {
        let obj = self.receiver(&m.object, m.optional, bypass)?;
        self.read(obj, m.property.name.as_str(), m.span)
    }

    fn chain_computed(
        &mut self,
        m: &ComputedMemberExpression<'_>,
        bypass: BlockId,
        callee: bool,
    ) -> Build<Operand> {
        let obj = self.receiver(&m.object, m.optional, bypass)?;
        let obj = self.protect(obj, m.object.span(), m.span.end)?;
        if !callee && let Some(field) = literal_field(&m.expression) {
            return self.read(obj, &field, m.span);
        }
        let key = self.expr(&m.expression)?;
        let reason = if callee {
            Reason::ComputedCallee
        } else {
            Reason::ComputedRead
        };
        self.unsupported(reason, vec![obj, key], m.span)
    }

    fn chain_call(&mut self, c: &CallExpression<'_>, bypass: BlockId) -> Build<Operand> {
        use Expression as E;
        let e = c.callee.get_inner_expression();
        // An ordinary call producing the base of a chain must retain all
        // normal resolution, including direct eval and indexed imports.
        if !c.optional && !has_optional_link(e) {
            return self.call(c.node_id.get(), &c.callee, &c.arguments, c.span, None);
        }
        let call = self
            .index
            .calls
            .get(&c.node_id.get())
            .copied()
            .ok_or((Reason::Expression, c.span))?;
        let callee = match e {
            E::StaticMemberExpression(m) => {
                let obj = self.receiver(&m.object, m.optional, bypass)?;
                let obj = self.protect(obj, m.object.span(), c.span.end)?;
                let name = m.property.name.as_str();
                let mut base = m.object.get_inner_expression();
                while let E::StaticMemberExpression(parent) = base {
                    base = parent.object.get_inner_expression();
                }
                if matches!(base, E::ComputedMemberExpression(_)) {
                    let key = Operand::Const(ConstValue::Str(name.into()));
                    let value = self.unsupported(Reason::ComputedCallee, vec![obj, key], m.span)?;
                    if c.optional {
                        self.split_nullish(value.clone(), m.span, bypass)?;
                    }
                    Callee::Dynamic(value)
                } else {
                    if c.optional {
                        let value = self.read(obj.clone(), name, m.span)?;
                        self.split_nullish(value, m.span, bypass)?;
                    }
                    Callee::Opaque {
                        reason: OpaqueReason::MethodOnValue,
                        name: name.into(),
                        receiver: Some(obj),
                    }
                }
            }
            E::Identifier(_) => {
                let callee = self.callee(call, e, c.span.end)?;
                let value = match &callee {
                    Callee::Dynamic(value) => value.clone(),
                    _ => self.expr(e)?,
                };
                self.split_nullish(value, e.span(), bypass)?;
                callee
            }
            _ => {
                let value = match e {
                    E::ComputedMemberExpression(m) => self.chain_computed(m, bypass, true)?,
                    _ => self.chain_value(e, bypass)?,
                };
                let value = self.protect(value, e.span(), c.span.end)?;
                if c.optional {
                    self.split_nullish(value.clone(), e.span(), bypass)?;
                }
                Callee::Dynamic(value)
            }
        };
        self.finish_call(call, callee, &c.arguments, c.span, None, false)
    }
}

fn has_optional_link(mut e: &Expression<'_>) -> bool {
    loop {
        e = match e.get_inner_expression() {
            Expression::StaticMemberExpression(m) if !m.optional => &m.object,
            Expression::ComputedMemberExpression(m) if !m.optional => &m.object,
            Expression::CallExpression(c) if !c.optional => &c.callee,
            Expression::StaticMemberExpression(_)
            | Expression::ComputedMemberExpression(_)
            | Expression::CallExpression(_) => return true,
            _ => return false,
        };
    }
}
