use super::*;
mod calls;
mod chain;

fn text<'a>(expr: &Expression<'a>) -> Option<&'a str> {
    match expr.get_inner_expression() {
        Expression::StringLiteral(l) => l.value.as_str(),
        Expression::TemplateLiteral(t) => t.single_quasi()?.as_str(),
        _ => None,
    }
}

// Match Oxc PropertyKey::static_name for numeric object fields. Only
// property names use JS normalization. Operands retain their raw spelling.
fn literal_field(e: &Expression<'_>) -> Option<String> {
    use oxc_syntax::number::ToJsString;
    match e.get_inner_expression() {
        Expression::NumericLiteral(n) => Some(n.value.to_js_string()),
        Expression::BooleanLiteral(b) => Some(b.value.to_string()),
        Expression::NullLiteral(_) => Some("null".into()),
        _ => text(e).map(str::to_owned),
    }
}

// Whether an initializer yields a value of its own rather than an alias of
// another binding. An alias could carry an import or another capture behind
// an opaque read and hide its calls from the index, so it fails closed. A
// `require(...)` result is linked to the module it loads, so it is an alias
// of an import and fails closed too (a dynamic `import(...)` is not a call).
fn own_value(e: &Expression<'_>) -> bool {
    use Expression as E;
    let fresh = |e: &Expression<'_>| match e.get_inner_expression() {
        E::CallExpression(c) => !matches!(
            c.callee.get_inner_expression(),
            E::Identifier(i) if i.name == "require"
        ),
        E::NewExpression(_) => true,
        _ => false,
    };
    match e.get_inner_expression() {
        E::CallExpression(_) | E::NewExpression(_) => fresh(e),
        E::AwaitExpression(a) => fresh(&a.argument),
        E::StringLiteral(_)
        | E::NumericLiteral(_)
        | E::BigIntLiteral(_)
        | E::BooleanLiteral(_)
        | E::NullLiteral(_)
        | E::RegExpLiteral(_) => true,
        E::TemplateLiteral(t) => t.expressions.is_empty(),
        _ => false,
    }
}

impl Index<'_, '_> {
    // A read of a binding declared outside the function being lowered. Only
    // a plain parameter or a plain `const` or `let` with its own value,
    // declared before this function's text (so out of its temporal dead
    // zone) and never written anywhere, by assignment or iteration, qualifies.
    // Anything else keeps the rejection.
    fn capture_readable(&self, symbol: SymbolId, i: &IdentifierReference<'_>) -> bool {
        let nodes = self.sem.nodes();
        let scopes = self.sem.scoping();
        let Some(owner) = nodes
            .ancestor_ids(i.node_id.get())
            .find(|id| self.functions.contains_key(id))
        else {
            return false;
        };
        let region = nodes.kind(owner).span();
        // A write anywhere, even outside this function, could store an
        // import or another capture into the binding before this read.
        if self.iteration_writes.contains(&symbol)
            || scopes.get_resolved_references(symbol).any(|r| r.is_write())
        {
            return false;
        }
        // TypeScript merges a type alias or interface into a value symbol.
        let mut values = scopes.symbol_declarations(symbol).filter(|&d| {
            !matches!(
                nodes.kind(d),
                AstKind::TSTypeAliasDeclaration(_) | AstKind::TSInterfaceDeclaration(_)
            )
        });
        let (Some(declaration), None) = (values.next(), values.next()) else {
            return false;
        };
        let declared = match nodes.kind(declaration) {
            AstKind::FormalParameter(p)
                if p.initializer.is_none()
                    && matches!(&p.pattern, BindingPattern::BindingIdentifier(b)
                        if b.symbol_id.get() == Some(symbol)) =>
            {
                p.span
            }
            AstKind::VariableDeclarator(d) => {
                let AstKind::VariableDeclaration(v) = nodes.parent_kind(declaration) else {
                    return false;
                };
                let plain = matches!(&d.id, BindingPattern::BindingIdentifier(b)
                    if b.symbol_id.get() == Some(symbol));
                if !plain
                    || v.declare
                    || !matches!(
                        v.kind,
                        VariableDeclarationKind::Const | VariableDeclarationKind::Let
                    )
                    || !d.init.as_ref().is_some_and(own_value)
                {
                    return false;
                }
                d.span
            }
            _ => return false,
        };
        declared.end <= region.start
    }
}

impl Context<'_, '_, '_> {
    pub(super) fn assign(&mut self, dst: LocalId, src: Operand, span: Span) -> Build<()> {
        self.emit(Instr::Assign { dst, src }, span)?;
        Ok(())
    }
    pub(super) fn unsupported(
        &mut self,
        reason: Reason,
        operands: Vec<Operand>,
        span: Span,
    ) -> Build<Operand> {
        let dst = self.builder.temp();
        self.emit(
            Instr::Unsupported {
                dst: Some(dst),
                reason,
                operands,
            },
            span,
        )?;
        Ok(Operand::Local(dst))
    }

    // Operand::Local is read at the consuming instruction. Copy before a
    // subsequent write in this expression, not after evaluating its siblings.
    fn protect(&mut self, value: Operand, span: Span, end: u32) -> Build<Operand> {
        let Operand::Local(local) = value else {
            return Ok(value);
        };
        let sem = self.index.sem;
        let changes = self.locals.iter().any(|(&symbol, &slot)| {
            slot == local
                && sem.scoping().get_resolved_references(symbol).any(|r| {
                    let write = sem.nodes().kind(r.node_id()).span();
                    r.is_write() && span.end <= write.start && write.start < end
                })
        });
        if changes {
            let dst = self.builder.temp();
            self.assign(dst, value, span)?;
            Ok(Operand::Local(dst))
        } else {
            Ok(value)
        }
    }
    fn before(&mut self, e: &Expression<'_>, end: u32) -> Build<Operand> {
        let value = self.expr(e)?;
        self.protect(value, e.span(), end)
    }
    pub(super) fn store_expr(&mut self, dst: LocalId, e: &Expression<'_>) -> Build<()> {
        // A failed operation leaves the source slot untouched. The ordinary
        // expression path always produces a fresh call or await result.
        if !self.handlers.is_empty() {
            let value = self.expr(e)?;
            return self.assign(dst, value, e.span());
        }
        match e.get_inner_expression() {
            Expression::AwaitExpression(a) => {
                let src = self.expr(&a.argument)?;
                self.emit(Instr::Await { dst, src }, a.span)?;
            }
            Expression::CallExpression(c) => {
                self.call(c.node_id.get(), &c.callee, &c.arguments, c.span, Some(dst))?;
            }
            _ => {
                let src = self.expr(e)?;
                self.assign(dst, src, e.span())?;
            }
        }
        Ok(())
    }

    pub(super) fn expr(&mut self, e: &Expression<'_>) -> Build<Operand> {
        use Expression as E;
        let e = e.get_inner_expression();
        let span = e.span();
        let bad = (Reason::Expression, span);
        if let Some(value) = text(e) {
            return Ok(Operand::Const(ConstValue::Str(value.into())));
        }
        match e {
            E::BooleanLiteral(b) => Ok(Operand::Const(ConstValue::Bool(b.value))),
            E::NullLiteral(_) => Ok(Operand::Const(ConstValue::Null)),
            E::NumericLiteral(n) => Ok(Operand::Const(ConstValue::Num(
                n.raw.ok_or(bad)?.as_str().into(),
            ))),
            E::Identifier(i) => {
                if let Some(local) = self.local(i)? {
                    return Ok(Operand::Local(local));
                }
                if let Some(id) = self.index.symbol(i) {
                    let scopes = self.index.sem.scoping();
                    if !scopes
                        .symbol_flags(id)
                        .contains(oxc_semantic::SymbolFlags::Import)
                    {
                        self.map
                            .captures
                            .push(self.index.location(scopes.symbol_span(id)));
                        if self.index.capture_readable(id, i) {
                            // Its value at this read is unknown here: a fresh
                            // escaped result, equal to no other read. Reading a
                            // declared binding runs no code and writes no state,
                            // so it is a captured read, not a heap clobber.
                            return self.unsupported(Reason::CapturedRead, vec![], span);
                        }
                        return Err(bad);
                    }
                } else if matches!(i.name.as_str(), "eval" | "Function") {
                    // Reading the intrinsic as a value (for example, indirect
                    // eval) does not grant access to the caller's lexical scope.
                    return self.unsupported(Reason::DynamicCode, vec![], span);
                } else if i.name.as_str() == "undefined" {
                    return Ok(Operand::Const(ConstValue::Undefined));
                }
                self.unsupported(Reason::Expression, vec![], span)
            }
            E::AwaitExpression(a) => {
                let src = self.expr(&a.argument)?;
                let dst = self.builder.temp();
                self.emit(Instr::Await { dst, src }, span)?;
                Ok(Operand::Local(dst))
            }
            E::CallExpression(c) => self.call(c.node_id.get(), &c.callee, &c.arguments, span, None),
            E::NewExpression(c) => self.call(c.node_id.get(), &c.callee, &c.arguments, span, None),
            E::ThisExpression(_) => self.unsupported(Reason::Expression, vec![Operand::This], span),
            E::StaticMemberExpression(m) => {
                let obj = self.expr(&m.object)?;
                self.read(obj, m.property.name.as_str(), span)
            }
            E::ComputedMemberExpression(m) => {
                let obj = self.before(&m.object, span.end)?;
                if let Some(field) = literal_field(&m.expression) {
                    self.read(obj, &field, span)
                } else {
                    let key = self.expr(&m.expression)?;
                    self.unsupported(Reason::ComputedRead, vec![obj, key], span)
                }
            }
            E::AssignmentExpression(a) if a.operator.is_assign() => self.assignment(a),
            E::LogicalExpression(l) if l.operator.is_coalesce() => self.nullish(l),
            E::LogicalExpression(_) | E::ConditionalExpression(_) => self.choice(e),
            E::UnaryExpression(u) if u.operator.is_not() => self.choice(e),
            E::FunctionExpression(f) => self.closure(f.node_id.get(), span, None),
            E::ArrowFunctionExpression(f) => self.closure(f.node_id.get(), span, None),
            E::ArrayExpression(a) => self.array(a).map(|(value, _)| value),
            E::ObjectExpression(o) => self.object(o),
            E::SequenceExpression(seq) => {
                let mut result = None;
                for item in &seq.expressions {
                    result = Some(self.expr(item)?);
                }
                result.ok_or(bad)
            }
            E::TemplateLiteral(t) => {
                let mut inputs = Vec::new();
                for item in &t.expressions {
                    inputs.push(self.before(item, span.end)?);
                }
                self.non_literal(inputs, span)
            }
            E::BinaryExpression(b) => {
                let left = self.before(&b.left, span.end)?;
                let right = self.expr(&b.right)?;
                match b.operator.as_str() {
                    "+" => self.non_literal(vec![left, right], span),
                    // Keep evaluation and its effects, but the operation itself
                    // does not pass either value to unknown code.
                    "-" | "*" | "/" | "%" | "**" | "<" | ">" | "<=" | ">=" | "==" | "!="
                    | "===" | "!==" | "&" | "|" | "^" | "<<" | ">>" | ">>>" => {
                        self.unsupported(Reason::Expression, vec![], span)
                    }
                    _ => self.unsupported(Reason::Expression, vec![left, right], span),
                }
            }
            E::UnaryExpression(u) if u.operator.is_delete() => Err(bad),
            E::UnaryExpression(u) => {
                let arg = self.expr(&u.argument)?;
                match u.operator.as_str() {
                    "-" | "+" | "~" | "typeof" | "void" => {
                        self.unsupported(Reason::Expression, vec![], span)
                    }
                    _ => self.unsupported(Reason::Expression, vec![arg], span),
                }
            }
            E::YieldExpression(_) => Err((Reason::Generator, span)),
            E::ChainExpression(c) => self.chain(c),
            E::RegExpLiteral(r) => {
                let dst = self.builder.temp();
                self.emit(
                    Instr::Alloc {
                        dst,
                        kind: AllocKind::Object,
                    },
                    r.span,
                )?;
                Ok(Operand::Local(dst))
            }
            _ => Err(bad),
        }
    }

    fn non_literal(&mut self, operands: Vec<Operand>, span: Span) -> Build<Operand> {
        let dst = self.builder.temp();
        let at = self.emit(
            Instr::Unsupported {
                dst: Some(dst),
                reason: Reason::Expression,
                operands,
            },
            span,
        )?;
        self.map.non_literal_strings.insert(at);
        Ok(Operand::Local(dst))
    }

    fn read(&mut self, obj: Operand, name: &str, span: Span) -> Build<Operand> {
        let dst = self.builder.temp();
        self.emit(
            Instr::FieldRead {
                dst,
                obj,
                field: Field::new(name),
            },
            span,
        )?;
        Ok(Operand::Local(dst))
    }

    fn assignment(&mut self, a: &AssignmentExpression<'_>) -> Build<Operand> {
        let span = a.span;
        let (obj, field, key) = match (
            &a.left,
            a.left
                .get_expression()
                .map(Expression::get_inner_expression),
        ) {
            (AssignmentTarget::AssignmentTargetIdentifier(i), _)
            | (_, Some(Expression::Identifier(i))) => {
                // Simple assignment does not read the previous catch value.
                // Keep the slot opaque during evaluation of the RHS.
                let symbol = self.index.symbol(i).ok_or((Reason::Expression, i.span))?;
                let scopes = self.index.sem.scoping();
                let Some(&dst) = self.locals.get(&symbol) else {
                    self.map
                        .captures
                        .push(self.index.location(scopes.symbol_span(symbol)));
                    return Err((Reason::Expression, i.span));
                };
                let flags = scopes.symbol_flags(symbol);
                if !flags.is_catch_variable() && !self.readable(dst) {
                    return Err((Reason::ControlFlow, i.span));
                }
                if flags.is_const_variable() {
                    // Evaluate effects into a temporary, never into the immutable slot.
                    self.expr(&a.right)?;
                    return Err((Reason::Expression, i.span));
                }
                if flags.is_catch_variable() {
                    let rhs = a.right.get_inner_expression();
                    match rhs {
                        Expression::ArrowFunctionExpression(f) => {
                            return self.closure(f.node_id.get(), rhs.span(), Some(dst));
                        }
                        Expression::FunctionExpression(f) => {
                            return self.closure(f.node_id.get(), rhs.span(), Some(dst));
                        }
                        _ => {}
                    }
                }
                self.store_expr(dst, &a.right)?;
                return Ok(Operand::Local(dst));
            }
            (AssignmentTarget::StaticMemberExpression(m), _)
            | (_, Some(Expression::StaticMemberExpression(m))) => (
                self.before(&m.object, span.end)?,
                Some(m.property.name.as_str().to_owned()),
                None,
            ),
            (AssignmentTarget::ComputedMemberExpression(m), _)
            | (_, Some(Expression::ComputedMemberExpression(m))) => {
                let obj = self.before(&m.object, span.end)?;
                if let Some(name) = literal_field(&m.expression) {
                    (obj, Some(name), None)
                } else {
                    (obj, None, Some(self.before(&m.expression, span.end)?))
                }
            }
            _ => return Err((Reason::Destructuring, a.left.span())),
        };
        let val = self.expr(&a.right)?;
        if let Some(name) = field {
            self.emit(
                Instr::FieldWrite {
                    obj,
                    field: Field::new(name),
                    val: val.clone(),
                },
                span,
            )?;
        } else if let Some(key) = key {
            self.unsupported(Reason::ComputedWrite, vec![obj, key, val.clone()], span)?;
        }
        Ok(val)
    }

    fn array(&mut self, array: &ArrayExpression<'_>) -> Build<(Operand, InstrRef)> {
        let mut values = Vec::new();
        for item in &array.elements {
            let value = if let ArrayExpressionElement::SpreadElement(s) = item {
                let src = self.expr(&s.argument)?;
                self.unsupported(Reason::SpreadArgument, vec![src], s.span)?
            } else {
                self.before(
                    item.as_expression()
                        .ok_or((Reason::Expression, item.span()))?,
                    array.span.end,
                )?
            };
            values.push(value);
        }
        let dst = self.builder.temp();
        let at = self.emit(
            Instr::Alloc {
                dst,
                kind: AllocKind::Array(values),
            },
            array.span,
        )?;
        Ok((Operand::Local(dst), at))
    }

    fn object(&mut self, o: &ObjectExpression<'_>) -> Build<Operand> {
        let dst = self.builder.temp();
        let obj = Operand::Local(dst);
        self.emit(
            Instr::Alloc {
                dst,
                kind: AllocKind::Object,
            },
            o.span,
        )?;
        for p in &o.properties {
            let (key, value) = match p {
                ObjectPropertyKind::ObjectProperty(p) => (&p.key, Some(&p.value)),
                ObjectPropertyKind::MethodProperty(m) => (&m.key, None),
                ObjectPropertyKind::SpreadProperty(s) => {
                    let src = self.expr(&s.argument)?;
                    self.unsupported(Reason::SpreadArgument, vec![obj.clone(), src], s.span)?;
                    continue;
                }
            };
            let field = key
                .static_name()
                .and_then(|name| name.as_str().map(Field::new));
            let computed = if field.is_none() {
                Some(
                    self.before(
                        key.as_expression()
                            .ok_or((Reason::ComputedWrite, key.span()))?,
                        p.span().end,
                    )?,
                )
            } else {
                None
            };
            let val = if let Some(e) = value {
                self.expr(e)?
            } else if let ObjectPropertyKind::MethodProperty(m) = p {
                self.closure(m.value.node_id.get(), m.span, None)?
            } else {
                return Err((Reason::Expression, p.span()));
            };
            if let Some(field) = field {
                self.emit(
                    Instr::FieldWrite {
                        obj: obj.clone(),
                        field,
                        val,
                    },
                    p.span(),
                )?;
            } else if let Some(k) = computed {
                self.unsupported(Reason::ComputedWrite, vec![obj.clone(), k, val], p.span())?;
            }
        }
        Ok(obj)
    }

    pub(super) fn closure(
        &mut self,
        id: NodeId,
        span: Span,
        dst: Option<LocalId>,
    ) -> Build<Operand> {
        let func = self
            .index
            .functions
            .get(&id)
            .ok_or((Reason::Expression, span))?
            .clone();
        // Direct eval in any descendant can access live outer bindings
        // without a syntactic reference. Preserve available escape operands,
        // then stop before a later guard can reuse a stale alias.
        let lexical_eval = self
            .index
            .direct_eval
            .range(span.start..span.end)
            .next()
            .is_some();
        let mut captures = Vec::new();
        let sem = self.index.sem;
        let mut rebind = false;
        for (&symbol, &local) in &self.locals {
            if span.contains_inclusive(sem.scoping().symbol_span(symbol)) {
                continue;
            }
            let mut used = lexical_eval && self.defined.contains(&local) && Some(local) != dst;
            for r in sem.scoping().get_resolved_references(symbol) {
                if r.is_value() && span.contains_inclusive(sem.nodes().kind(r.node_id()).span()) {
                    used = true;
                    rebind |= r.is_write();
                }
            }
            if used {
                // Hoisted declarations can also close over a slot before
                // initialization. Its future value is not available here.
                rebind |= !self.readable(local);
                captures.push(local);
                self.map
                    .captures
                    .push(self.index.location(sem.scoping().symbol_span(symbol)));
            }
        }
        captures.sort();
        self.captured.extend(captures.iter().copied());
        let dst = dst.unwrap_or_else(|| self.builder.temp());
        self.emit(
            Instr::Alloc {
                dst,
                kind: AllocKind::Closure { func, captures },
            },
            span,
        )?;
        if lexical_eval {
            return Err((Reason::DynamicCode, span));
        }
        if rebind {
            return Err((Reason::Expression, span));
        }
        Ok(Operand::Local(dst))
    }
}
