use super::*;

impl Context<'_, '_, '_> {
    pub(super) fn call(
        &mut self,
        id: NodeId,
        expr: &Expression<'_>,
        args: &[Argument<'_>],
        span: Span,
        target: Option<LocalId>,
    ) -> Build<Operand> {
        let call = self
            .index
            .calls
            .get(&id)
            .copied()
            .ok_or((Reason::Expression, span))?;
        let expr = expr.get_inner_expression();
        let direct_eval = self.index.direct_eval.contains(&span.start)
            && !call.construction
            && matches!(expr, Expression::Identifier(_));
        let mut callee = self.callee(call, expr, span.end)?;
        if call.construction
            && let Callee::Dynamic(value) = callee
        {
            callee = Callee::Opaque {
                reason: OpaqueReason::UnresolvedGlobal,
                name: call.site.callee_hint().into(),
                receiver: Some(value),
            };
        }
        self.finish_call(call, callee, args, span, target, direct_eval)
    }

    // Optional calls evaluate and test the callee before entering this path.
    pub(super) fn finish_call(
        &mut self,
        call: &Call,
        mut callee: Callee,
        args: &[Argument<'_>],
        span: Span,
        target: Option<LocalId>,
        direct_eval: bool,
    ) -> Build<Operand> {
        let mut values = Vec::new();
        // Keep pending literals local to this call. Nested calls can finish even
        // when a later argument prevents the enclosing call from being emitted.
        let mut literals = BTreeMap::new();
        let mut shifted = false;
        for (slot, arg) in args.iter().enumerate() {
            if let Argument::SpreadElement(s) = arg {
                shifted = true;
                let src = self.expr(&s.argument)?;
                values.push(self.unsupported(Reason::SpreadArgument, vec![src], s.span)?);
            } else {
                let e = arg
                    .as_expression()
                    .ok_or((Reason::Expression, arg.span()))?;
                if !shifted && let Expression::ArrayExpression(array) = e.get_inner_expression() {
                    let (value, at) = self.array(array)?;
                    if array
                        .elements
                        .iter()
                        .all(|item| item.as_expression().is_some())
                    {
                        literals.insert(slot, LiteralKind::DenseArray(at));
                    }
                    values.push(self.protect(value, e.span(), span.end)?);
                } else {
                    if !shifted && text(e).is_some() {
                        literals.insert(slot, LiteralKind::String);
                    }
                    values.push(self.before(e, span.end)?);
                }
            }
        }
        // A spread may move every later role. Keep the original indexed target
        // for sink discovery, without authorizing an import guard on guessed slots.
        if self.map.spread.contains_key(&call.site) && matches!(callee, Callee::Import { .. }) {
            callee = Callee::Opaque {
                reason: OpaqueReason::UnresolvedGlobal,
                name: call.site.callee_hint().into(),
                receiver: None,
            };
        }
        let dst = target.unwrap_or_else(|| self.builder.temp());
        let at = self.emit(
            Instr::Call {
                dst,
                callee,
                args: values,
                site: call.site.clone(),
            },
            span,
        )?;
        if !literals.is_empty() {
            self.map.literals.insert(
                call.site.clone(),
                literals
                    .into_iter()
                    .map(|(slot, kind)| (slot, LiteralArg { call: at, kind }))
                    .collect(),
            );
        }
        if direct_eval {
            // Direct eval can replace lexical bindings, including aliases not
            // passed as arguments. Even a later guard cannot recover their
            // identity. Keep the actual call and terminate all open paths.
            return Err((Reason::DynamicCode, span));
        }
        Ok(Operand::Local(dst))
    }

    pub(super) fn callee(&mut self, call: &Call, e: &Expression<'_>, end: u32) -> Build<Callee> {
        use Expression as E;
        // Even a literal bracket along a static path remains conservative
        // until computed invocation support. The index retains possible sinks.
        let mut base = e;
        while let E::StaticMemberExpression(m) = base {
            base = m.object.get_inner_expression();
        }
        if matches!(base, E::ComputedMemberExpression(_)) {
            let (obj, key) = match e {
                E::ComputedMemberExpression(m) => (
                    self.before(&m.object, m.span.end)?,
                    self.expr(&m.expression)?,
                ),
                E::StaticMemberExpression(m) => (
                    self.expr(&m.object)?,
                    Operand::Const(ConstValue::Str(m.property.name.as_str().into())),
                ),
                _ => return Err((Reason::ComputedCallee, e.span())),
            };
            let value = self.unsupported(Reason::ComputedCallee, vec![obj, key], e.span())?;
            return Ok(Callee::Dynamic(value));
        }
        // A resolved local arrow may still be in its temporal dead zone.
        let trust_index = if let E::Identifier(i) = base {
            if let Some(local) = self.local(i)? {
                let target = self
                    .block
                    .and_then(|b| self.vars.get(&b))
                    .and_then(|v| v.get(&local));
                match target {
                    Some(VarTarget::Undefined) => return Err((Reason::ControlFlow, i.span)),
                    Some(VarTarget::Closure(key)) => {
                        // A later write can suppress the indexed target even
                        // when its RHS failed and the catch slot still holds
                        // the exact closure. Only a direct call uses that slot.
                        if matches!(e, E::Identifier(_))
                            && !call.construction
                            && self.index.symbol(i).is_some_and(|id| {
                                self.index
                                    .sem
                                    .scoping()
                                    .symbol_flags(id)
                                    .is_catch_variable()
                            })
                        {
                            return Ok(Callee::Local(key.clone()));
                        }
                        matches!(&call.resolved, Some(Callee::Local(k)) if k == key)
                    }
                    Some(VarTarget::Dynamic) => false,
                    None => true,
                }
            } else {
                // A captured var has no flow slot here. Iteration declarations can
                // overwrite its initializer without an explicit assignment reference.
                self.index.symbol(i).is_none_or(|id| {
                    !self.index.iteration_writes.contains(&id)
                        && self.index.switch_initialized(id, i)
                })
            }
        } else {
            true
        };
        if let Some(resolved) = &call.resolved {
            let imported = matches!(resolved, Callee::Import { .. });
            if trust_index && (!imported || call.import_eligibility.has_runtime_origin()) {
                return Ok(resolved.clone());
            }
            // The index can retain an import even when a conflicting var
            // supplies the value. Protect that operand before the arguments.
            // Methods take the normal receiver path below.
            if imported && let E::Identifier(i) = e {
                return Ok(Callee::Opaque {
                    reason: OpaqueReason::UnresolvedGlobal,
                    name: i.name.as_str().into(),
                    receiver: if trust_index {
                        None
                    } else {
                        Some(self.before(e, end)?)
                    },
                });
            }
        }
        let (reason, receiver) = match e {
            E::Identifier(i) => {
                if self.index.symbol(i).is_none() {
                    match i.name.as_str() {
                        "eval" | "Function" => {
                            let operands = if !call.construction && i.name.as_str() == "eval" {
                                self.locals
                                    .values()
                                    .filter(|local| self.defined.contains(local))
                                    .copied()
                                    .map(Operand::Local)
                                    .collect()
                            } else {
                                Vec::new()
                            };
                            return Ok(Callee::Dynamic(self.unsupported(
                                Reason::DynamicCode,
                                operands,
                                e.span(),
                            )?));
                        }
                        "require" => {
                            self.unsupported(Reason::Expression, vec![], e.span())?;
                        }
                        _ => {}
                    }
                }
                if let Some(local) = self.local(i)? {
                    let value = self.protect(Operand::Local(local), i.span, end)?;
                    if !call.construction {
                        return Ok(Callee::Dynamic(value));
                    }
                    (OpaqueReason::UnresolvedGlobal, Some(value))
                } else if self.index.symbol(i).is_some() && !call.construction {
                    return Ok(Callee::Dynamic(self.before(e, end)?));
                } else {
                    (OpaqueReason::UnresolvedGlobal, None)
                }
            }
            E::StaticMemberExpression(m) => (
                OpaqueReason::MethodOnValue,
                Some(self.before(&m.object, end)?),
            ),
            _ => {
                let value = self.before(e, end)?;
                if !call.construction {
                    return Ok(Callee::Dynamic(value));
                }
                (OpaqueReason::UnresolvedGlobal, Some(value))
            }
        };
        let name = match e {
            E::StaticMemberExpression(m) if !call.construction => m.property.name.as_str(),
            _ => call.site.callee_hint(),
        };
        Ok(Callee::Opaque {
            reason,
            name: name.into(),
            receiver,
        })
    }
}
