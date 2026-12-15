use super::*;
mod exceptions;
pub(super) use exceptions::Handler;
mod iteration;
mod labels;
mod loops;
mod switch;

impl Index<'_, '_> {
    pub(super) fn record_iteration_write(&mut self, left: &ForStatementLeft<'_>) {
        match left {
            ForStatementLeft::AssignmentTargetIdentifier(i) => {
                self.iteration_writes.extend(self.symbol(i));
            }
            ForStatementLeft::VariableDeclaration(v) => {
                // Iteration initializes every bound leaf even without an initializer.
                for d in &v.declarations {
                    self.iteration_writes.extend(d.id.get_symbol_ids());
                }
            }
            _ => {}
        }
    }
}

#[derive(Default, PartialEq)]
enum FrameKind {
    #[default]
    Loop,
    Switch,
    Label,
}

#[derive(Default)]
pub(super) struct JumpFrame {
    kind: FrameKind,
    exit: Option<BlockId>,
    resume: Option<BlockId>,
    close_source: Option<LocalId>,
    pub(super) writes: BTreeSet<LocalId>,
}

pub(super) fn executable(s: &Statement<'_>) -> bool {
    // Class initialization can execute code even without a CallExpression
    // (for instance a static block assigning to a module binding).
    let class = match s {
        Statement::ClassDeclaration(c) => Some(c),
        Statement::ExportDeclaration(e) => match &e.declaration {
            Declaration::ClassDeclaration(c) => Some(c),
            _ => None,
        },
        Statement::ExportDefaultDeclaration(e) => match &e.declaration {
            ExportDefaultDeclarationKind::ClassDeclaration(c) => Some(c),
            _ => None,
        },
        _ => None,
    };
    if let Some(c) = class {
        return !c.declare
            && (c.heritage.is_some()
                || c.body.body.iter().any(|m| {
                    m.is_static_block() || m.computed() || (m.r#static() && m.is_property())
                }));
    }
    match s {
        Statement::EmptyStatement(_)
        | Statement::ImportDeclaration(_)
        | Statement::ExportAllDeclaration(_)
        | Statement::ExportDeclaration(_)
        | Statement::ExportFromDeclaration(_)
        | Statement::ExportNamedDeclaration(_)
        | Statement::ExportDefaultDeclaration(_) => false,
        _ => s.as_declaration().is_none(),
    }
}

impl Context<'_, '_, '_> {
    // var belongs to the enclosing function even when declared in a
    // nested block. Initialize each slot once, without resetting parameters.
    fn hoist_vars(&mut self, owner: oxc_semantic::NodeId) -> Build<()> {
        let nodes = self.index.sem.nodes();
        for (id, node) in nodes.iter_enumerated() {
            let AstKind::VariableDeclaration(v) = node.kind() else {
                continue;
            };
            if v.declare || v.kind != VariableDeclarationKind::Var {
                continue;
            }
            let scope = nodes.ancestor_ids(id).find(|n| {
                self.index.functions.contains_key(n)
                    || matches!(
                        nodes.kind(*n),
                        AstKind::StaticBlock(_) | AstKind::TSModuleBlock(_)
                    )
            });
            if scope != Some(owner) {
                continue;
            }
            for d in &v.declarations {
                if let Some(b) = d.id.get_binding_identifier() {
                    // A var redeclaring a simple catch parameter initializes the
                    // catch slot at runtime, but hoists to the enclosing var scope.
                    let id = b.symbol_id.get().ok_or((Reason::Expression, b.span))?;
                    let scopes = self.index.sem.scoping();
                    let hoisted = if scopes.symbol_flags(id).is_catch_variable() {
                        scopes
                            .catch_var_binding(id)
                            .ok_or((Reason::ExceptionHandling, b.span))?
                    } else {
                        id
                    };
                    let slot = self.bind_symbol(hoisted, b);
                    self.vars
                        .entry(self.builder.entry())
                        .or_default()
                        .entry(slot)
                        .or_insert(VarTarget::Dynamic);
                    if !self.defined.contains(&slot) {
                        self.assign(slot, Operand::Const(ConstValue::Undefined), b.span)?;
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn body(&mut self, kind: AstKind<'_>) -> Build<()> {
        match kind {
            AstKind::Program(p) => {
                self.hoist_vars(kind.node_id())?;
                self.statements(&p.body)?;
            }
            AstKind::Function(f) => {
                if f.generator {
                    return Err((Reason::Generator, f.span));
                }
                self.params(&f.params)?;
                self.hoist_vars(kind.node_id())?;
                if let Some(body) = &f.body {
                    self.statements(&body.statements)?;
                }
            }
            AstKind::ArrowFunctionExpression(f) => {
                self.params(&f.params)?;
                self.hoist_vars(kind.node_id())?;
                if let ArrowFunctionBody::FunctionBody(body) = &f.body {
                    self.statements(&body.statements)?;
                } else if let Some(expr) = f.get_expression() {
                    let value = self.expr(expr)?;
                    self.end(Terminator::Return(Some(value)), expr.span());
                }
            }
            _ => return Err((Reason::ControlFlow, kind.span())),
        }
        self.end(
            Terminator::Return(None),
            Span::new(kind.span().end, kind.span().end),
        );
        Ok(())
    }

    fn params(&mut self, params: &FormalParameters<'_>) -> Build<()> {
        for param in &params.items {
            let b = param
                .pattern
                .get_binding_identifier()
                .ok_or((Reason::Destructuring, param.span))?;
            if param.initializer.is_some() || !param.decorators.is_empty() {
                return Err((Reason::ControlFlow, param.span));
            }
            let local = self.bind(b)?;
            self.builder.param_local(local);
            self.defined.insert(local);
        }
        if let Some(rest) = &params.rest {
            return Err((Reason::Destructuring, rest.span));
        }
        Ok(())
    }

    fn object_fields<'b, 'a>(
        &self,
        v: &VariableDeclaration<'a>,
        d: &'b VariableDeclarator<'a>,
    ) -> Option<Vec<(&'b BindingIdentifier<'a>, &'b str)>> {
        let BindingPattern::ObjectPattern(pattern) = &d.id else {
            return None;
        };
        if !matches!(
            v.kind,
            VariableDeclarationKind::Const | VariableDeclarationKind::Let
        ) || d.init.is_none()
            || pattern.rest.is_some()
            || matches!(
                self.index.sem.nodes().parent_kind(v.node_id.get()),
                AstKind::ForStatement(_) | AstKind::ForInStatement(_) | AstKind::ForOfStatement(_)
            )
        {
            return None;
        }
        // Validate every property before introducing any slots. The general
        // binding accessor also unwraps defaults, which need conditional flow.
        pattern
            .properties
            .iter()
            .map(|property| {
                let BindingPattern::BindingIdentifier(binding) = &property.value else {
                    return None;
                };
                let key = match &property.key {
                    PropertyKey::StaticIdentifier(id) => id.name.as_str(),
                    PropertyKey::StaticStringLiteral(s) => s.value.as_str()?,
                    _ => return None,
                };
                Some((binding.as_ref(), key))
            })
            .collect()
    }

    // `const [a, , b, ...r] = init` with only plain identifiers, holes and an
    // optional plain rest. Defaults, nested patterns, `var`, loop heads and a
    // missing initializer keep the destructuring stop.
    fn array_elements<'b, 'a>(
        &self,
        v: &VariableDeclaration<'a>,
        d: &'b VariableDeclarator<'a>,
    ) -> Option<Vec<&'b BindingIdentifier<'a>>> {
        let BindingPattern::ArrayPattern(pattern) = &d.id else {
            return None;
        };
        if !matches!(
            v.kind,
            VariableDeclarationKind::Const | VariableDeclarationKind::Let
        ) || d.init.is_none()
            || matches!(
                self.index.sem.nodes().parent_kind(v.node_id.get()),
                AstKind::ForStatement(_) | AstKind::ForInStatement(_) | AstKind::ForOfStatement(_)
            )
        {
            return None;
        }
        let mut names = Vec::new();
        for element in &pattern.elements {
            match element {
                ArrayPatternElement::Elision(_) => {}
                ArrayPatternElement::BindingIdentifier(binding) => names.push(binding.as_ref()),
                _ => return None,
            }
        }
        if let Some(rest) = &pattern.rest {
            let BindingPattern::BindingIdentifier(binding) = &rest.argument else {
                return None;
            };
            names.push(binding.as_ref());
        }
        Some(names)
    }

    fn prebind(&mut self, v: &VariableDeclaration<'_>) -> Build<()> {
        for d in &v.declarations {
            if let Some(b) = d.id.get_binding_identifier() {
                self.bind(b)?;
            } else if let Some(fields) = self.object_fields(v, d) {
                for (binding, _) in fields {
                    self.bind(binding)?;
                }
            } else if let Some(names) = self.array_elements(v, d) {
                for binding in names {
                    self.bind(binding)?;
                }
            }
        }
        Ok(())
    }

    fn statements(&mut self, stmts: &[Statement<'_>]) -> Build<()> {
        // Introduce lexical slots before allocating hoisted closures so that
        // a function may capture a binding declared later in the same block.
        for s in stmts {
            let decl = match s {
                Statement::ExportDeclaration(e) => Some(&e.declaration),
                _ => s.as_declaration(),
            };
            if let Some(Declaration::VariableDeclaration(v)) = decl
                && !v.declare
            {
                self.prebind(v)?;
            }
            if let Statement::FunctionDeclaration(f) = s
                && f.body.is_some()
                && let Some(b) = &f.id
            {
                self.bind(b)?;
            }
        }
        for s in stmts {
            if let Statement::FunctionDeclaration(f) = s
                && f.body.is_some()
                && let Some(b) = &f.id
            {
                let dst = self.bind(b)?;
                self.closure(f.node_id.get(), f.span, Some(dst))?;
            }
        }
        for s in stmts {
            if self.block.is_none() {
                break;
            }
            self.statement(s)?;
        }
        Ok(())
    }

    fn variables(&mut self, v: &VariableDeclaration<'_>) -> Build<()> {
        if v.declare {
            return Ok(());
        }
        if matches!(
            v.kind,
            VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing
        ) {
            return Err((Reason::ScopedResource, v.span));
        }
        for d in &v.declarations {
            let Some(name) = d.id.get_binding_identifier() else {
                if let Some(init) = &d.init
                    && let Some(fields) = self.object_fields(v, d)
                {
                    // A rejected initializer must not leave an undefined IR temp.
                    let value = self.expr(init)?;
                    let obj = self.builder.temp();
                    self.assign(obj, value, init.span())?;
                    for (binding, key) in fields {
                        let dst = self.bind(binding)?;
                        // As in store_expr, a failed read must leave the named slot untouched.
                        let target = if self.handlers.is_empty() {
                            dst
                        } else {
                            self.builder.temp()
                        };
                        self.emit(
                            Instr::FieldRead {
                                dst: target,
                                obj: Operand::Local(obj),
                                field: Field::new(key),
                            },
                            binding.span,
                        )?;
                        if target != dst {
                            self.assign(dst, Operand::Local(target), binding.span)?;
                        }
                    }
                    continue;
                }
                if let Some(init) = &d.init
                    && let Some(names) = self.array_elements(v, d)
                {
                    // The iterator protocol can run arbitrary code: each
                    // element is its own escaped value, equal to no other,
                    // and the initializer escapes like any Unsupported operand.
                    let value = self.expr(init)?;
                    let source = self.builder.temp();
                    self.assign(source, value, init.span())?;
                    for binding in names {
                        let dst = self.bind(binding)?;
                        let element = self.unsupported(
                            Reason::Destructuring,
                            vec![Operand::Local(source)],
                            binding.span,
                        )?;
                        self.assign(dst, element, binding.span)?;
                    }
                    continue;
                }
                let operands = d
                    .init
                    .as_ref()
                    .map(|e| self.expr(e))
                    .transpose()?
                    .into_iter()
                    .collect();
                self.unsupported(Reason::Destructuring, operands, d.span)?;
                self.end(Terminator::Unknown(Reason::Destructuring), d.span);
                break;
            };
            let dst = self.bind(name)?;
            if let Some(init) = &d.init {
                self.store_expr(dst, init)?;
                if let Some(state) = self.block.and_then(|b| self.vars.get_mut(&b))
                    && let Some(value) = state.get_mut(&dst)
                {
                    let id = match init.get_inner_expression() {
                        Expression::ArrowFunctionExpression(f) => Some(f.node_id.get()),
                        Expression::FunctionExpression(f) => Some(f.node_id.get()),
                        _ => None,
                    };
                    if let Some(key) = id.and_then(|id| self.index.functions.get(&id)) {
                        *value = VarTarget::Closure(key.clone());
                    }
                }
            } else if v.kind != VariableDeclarationKind::Var {
                self.assign(dst, Operand::Const(ConstValue::Undefined), d.span)?;
            }
        }
        Ok(())
    }

    fn statement(&mut self, s: &Statement<'_>) -> Build<()> {
        if s.as_declaration().is_some_and(Declaration::declare) {
            return Ok(());
        }
        match s {
            Statement::BlockStatement(b) => self.statements(&b.body)?,
            Statement::VariableDeclaration(v) => self.variables(v)?,
            Statement::ExpressionStatement(e) => {
                self.expr(&e.expression)?;
            }
            Statement::ReturnStatement(r) => {
                let value = r.argument.as_ref().map(|e| self.expr(e)).transpose()?;
                self.close_iterators(0, r.span)?;
                self.end(Terminator::Return(value), r.span);
            }
            Statement::ThrowStatement(t) => {
                let value = self.expr(&t.argument)?;
                self.raise(value, t.span)?;
            }
            Statement::WhileStatement(w) => {
                self.repeated(&w.body, Some(&w.test), None, false, w.span)?
            }
            Statement::DoWhileStatement(d) => {
                self.repeated(&d.body, Some(&d.test), None, true, d.span)?
            }
            Statement::SwitchStatement(s) => self.switch(s)?,
            Statement::ForStatement(f) => self.classic_for(f)?,
            Statement::ForInStatement(f) => {
                self.iteration(&f.left, &f.right, &f.body, false, f.span)?
            }
            Statement::ForOfStatement(f) if !f.r#await => {
                self.iteration(&f.left, &f.right, &f.body, true, f.span)?
            }
            Statement::LabeledStatement(l) => self.labeled(l)?,
            Statement::BreakStatement(b) => {
                self.jump(true, b.label.as_ref().map(|l| l.name.as_str()), b.span)?
            }
            Statement::ContinueStatement(c) => {
                self.jump(false, c.label.as_ref().map(|l| l.name.as_str()), c.span)?
            }
            Statement::IfStatement(i) => {
                let yes = self.new_block();
                let no = self.new_block();
                self.condition(&i.test, yes, no)?;
                self.block = Some(yes);
                self.statement(&i.consequent)?;
                let left = self.block.take();
                self.block = Some(no);
                if let Some(alt) = &i.alternate {
                    self.statement(alt)?;
                }
                if let Some(a) = left {
                    if let Some(b) = self.block {
                        let join = self.new_block();
                        self.block = Some(a);
                        self.end(Terminator::Goto(join), i.consequent.span());
                        self.block = Some(b);
                        self.end(
                            Terminator::Goto(join),
                            i.alternate.as_ref().map_or(i.span, GetSpan::span),
                        );
                        self.block = Some(join);
                    } else {
                        self.block = Some(a);
                    }
                }
            }
            Statement::ExportDeclaration(e) if e.declaration.declare() => {}
            Statement::ExportDeclaration(e) => match &e.declaration {
                Declaration::VariableDeclaration(v) => self.variables(v)?,
                Declaration::TSNamespaceDeclaration(_)
                | Declaration::TSEnumDeclaration(_)
                | Declaration::ClassDeclaration(_) => {
                    self.end(Terminator::Unknown(Reason::ControlFlow), e.span)
                }
                _ => {}
            },
            Statement::ExportDefaultDeclaration(e) => {
                if let ExportDefaultDeclarationKind::ClassDeclaration(c) = &e.declaration {
                    if !c.declare {
                        self.end(Terminator::Unknown(Reason::ControlFlow), c.span);
                    }
                } else if let Some(expr) = e.declaration.as_expression() {
                    self.expr(expr)?;
                }
            }
            Statement::ImportDeclaration(_)
            | Statement::ExportAllDeclaration(_)
            | Statement::ExportNamedDeclaration(_)
            | Statement::ExportFromDeclaration(_)
            | Statement::EmptyStatement(_)
            | Statement::FunctionDeclaration(_)
            | Statement::TSInterfaceDeclaration(_)
            | Statement::TSTypeAliasDeclaration(_)
            | Statement::TSExternalModuleDeclaration(_)
            | Statement::TSGlobalDeclaration(_) => {}
            Statement::TryStatement(t) => self.try_catch(t)?,
            Statement::WithStatement(w) => {
                self.end(Terminator::Unknown(Reason::DynamicCode), w.span)
            }
            _ => self.end(Terminator::Unknown(Reason::ControlFlow), s.span()),
        }
        Ok(())
    }

    fn condition(&mut self, e: &Expression<'_>, yes: BlockId, no: BlockId) -> Build<()> {
        match e.get_inner_expression() {
            Expression::UnaryExpression(u) if u.operator.is_not() => {
                self.condition(&u.argument, no, yes)
            }
            Expression::LogicalExpression(l) if l.operator.is_and() || l.operator.is_or() => {
                let next = self.new_block();
                if l.operator.is_and() {
                    self.condition(&l.left, next, no)?;
                } else {
                    self.condition(&l.left, yes, next)?;
                }
                self.block = Some(next);
                self.condition(&l.right, yes, no)
            }
            _ => {
                let cond = self.expr(e)?;
                self.end(
                    Terminator::Branch {
                        cond,
                        then_: yes,
                        else_: no,
                    },
                    e.span(),
                );
                Ok(())
            }
        }
    }

    // A join destination must be assignable on both arms. It is never a
    // single-definition temporary. VN constructs the phi at the join.
    pub(super) fn choice(&mut self, e: &Expression<'_>) -> Build<Operand> {
        let yes = self.new_block();
        let no = self.new_block();
        let join = self.new_block();
        let dst = self.builder.local("<join>");
        let keep = match e {
            Expression::LogicalExpression(l) if l.operator.is_or() || l.operator.is_and() => {
                let left = self.expr(&l.left)?;
                self.end(
                    Terminator::Branch {
                        cond: left.clone(),
                        then_: yes,
                        else_: no,
                    },
                    l.left.span(),
                );
                Some(left)
            }
            Expression::ConditionalExpression(c) => {
                self.condition(&c.test, yes, no)?;
                None
            }
            Expression::UnaryExpression(u) => {
                self.condition(&u.argument, no, yes)?;
                None
            }
            _ => return Err((Reason::ControlFlow, e.span())),
        };
        for (block, truth) in [(yes, true), (no, false)] {
            self.block = Some(block);
            let value = match e {
                Expression::ConditionalExpression(c) => {
                    self.expr(if truth { &c.consequent } else { &c.alternate })?
                }
                Expression::LogicalExpression(l) if truth == l.operator.is_and() => {
                    self.expr(&l.right)?
                }
                _ => keep
                    .clone()
                    .unwrap_or(Operand::Const(ConstValue::Bool(truth))),
            };
            self.assign(dst, value, e.span())?;
            self.end(Terminator::Goto(join), e.span());
        }
        self.block = Some(join);
        Ok(Operand::Local(dst))
    }
}
