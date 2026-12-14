//! A protected sequence stays in one block until control splits or the
//! active handler changes. Each mark contributes its own input state.
use super::branches::Task;
use super::*;
use veryn_core::ir::UnsupportedReason::ExceptionHandling;

pub(super) struct Handler {
    pub(super) owner: usize,
    pub(super) iterator: Option<Operand>,
    pub(super) pending: Option<Vec<cleanup::Site>>,
    pub(super) landing: Option<BlockId>,
    pub(super) ready: BTreeSet<LocalId>,
    pub(super) payload: Option<LocalId>,
    pub(super) implicit: bool,
    pub(super) alias_depth: usize,
}

impl Handler {
    pub(super) fn new(alias_depth: usize, owner: usize) -> Self {
        Self {
            owner,
            iterator: None,
            pending: None,
            landing: None,
            ready: BTreeSet::new(),
            payload: None,
            implicit: false,
            alias_depth,
        }
    }
}

impl Tree<'_> {
    pub(super) fn gap_root(&self, mut i: usize) -> usize {
        let original = i;
        loop {
            if self.ops[i].kind == Kind::Try {
                return i;
            }
            if self.ops[i].kind == Kind::Function {
                break;
            }
            let Some(p) = self.ops[i].parent else { break };
            i = p;
        }
        original
    }

    fn clause(&self, i: usize) -> Result<(Option<usize>, Option<usize>), UnknownCause> {
        let mut ty = self.parts(i, Role::ExceptionType).next();
        if ty.is_some() {
            self.one(i, Role::ExceptionType)?;
        }
        let mut binding = self.parts(i, Role::Binding).next();
        if let Some(pattern) = ty
            && self.ops[pattern].syntax == "as_pattern"
        {
            ty = Some(self.one(pattern, Role::ExceptionType)?);
            binding = Some(self.one(self.one(pattern, Role::Binding)?, Role::Binding)?);
        }
        if binding.is_some_and(|b| self.ops[b].kind != Kind::Name) {
            return Err(UNSUPPORTED);
        }
        Ok((ty, binding))
    }

    fn builtin_handler(&self, ty: Option<usize>, binding: Option<usize>) -> bool {
        self.builtin_exception
            && binding.is_none()
            && ty.is_some_and(|i| self.ops[i].syntax == "identifier" && self.text(i) == "Exception")
    }

    pub(super) fn validate_try(&self, i: usize) -> Result<(), UnknownCause> {
        let mut bare = false;
        let mut seen = false;
        for c in self.parts(i, Role::Handler) {
            if bare || self.ops[c].kind != Kind::Handler {
                return Err(UNSUPPORTED);
            }
            self.one(c, Role::Body)?;
            let (ty, _) = self.clause(c)?;
            bare = ty.is_none();
            seen = true;
        }
        if (!seen && self.parts(i, Role::Finalizer).next().is_none())
            || self.children[i]
                .iter()
                .any(|&j| self.ops[j].role == Role::Other)
        {
            return Err(UNSUPPORTED);
        }
        Ok(())
    }
}

impl<'a> State<'a> {
    pub(super) fn record_failure(&mut self, implicit: bool) -> Result<BlockId, UnknownCause> {
        let h = self.handlers.last_mut().ok_or(UNSUPPORTED)?;
        if h.landing.is_none() && h.pending.as_ref().is_none_or(Vec::is_empty) {
            h.ready = self.initialized.clone();
        } else {
            h.ready.retain(|id| self.initialized.contains(id));
        }
        // Crossing a Python handler boundary deletes its exception alias.
        for id in &self.aliases[h.alias_depth..] {
            h.ready.remove(id);
        }
        h.implicit |= implicit;
        let depth = h.owner;
        if let Some(at) = h.landing {
            return Ok(at);
        }
        let at = self.new_at(depth);
        self.handlers.last_mut().ok_or(UNSUPPORTED)?.landing = Some(at);
        Ok(at)
    }

    pub(super) fn flush(&mut self, t: &Tree<'_>, i: usize) -> Result<(), UnknownCause> {
        if self.marks.is_empty() {
            return Ok(());
        }
        let unwind = self
            .handlers
            .last()
            .and_then(|h| h.landing)
            .ok_or(UNSUPPORTED)?;
        let normal = self.new_block();
        let marks = std::mem::take(&mut self.marks);
        self.locations
            .insert(Point::Terminator(self.block), t.at(i));
        self.builder.terminate(
            self.block,
            Terminator::Region {
                marks,
                normal,
                unwind,
            },
        );
        self.start(normal);
        Ok(())
    }

    pub(super) fn opaque_exception(
        &mut self,
        t: &Tree<'_>,
        i: usize,
    ) -> Result<Operand, UnknownCause> {
        let dst = self.builder.temp();
        self.emit(
            t,
            i,
            Instr::Unsupported {
                dst: Some(dst),
                reason: ExceptionHandling,
                operands: vec![],
            },
        )?;
        Ok(Operand::Local(dst))
    }

    pub(super) fn raise(
        &mut self,
        t: &Tree<'_>,
        i: usize,
        value: Operand,
    ) -> Result<(), UnknownCause> {
        self.abrupt(t, i, PendingKind::Throw, Some(value), 0, None)
    }

    pub(super) fn finish_try(
        &mut self,
        t: &Tree<'_>,
        i: usize,
        stack: &mut Vec<Task>,
    ) -> Result<(), UnknownCause> {
        self.flush(t, i)?;
        let h = self.handlers.pop().ok_or(UNSUPPORTED)?;
        if let Some(other) = h.landing {
            if self.live && t.parts(i, Role::Finalizer).next().is_some() {
                self.normal(t, i)?;
            }
            // The ordinary suite (including else) is the first arm. The
            // landing is the second, even when the first has no live exit.
            stack.push(Task::Join(i));
            stack.push(Task::Dispatch(
                t.parts(i, Role::Handler).next().ok_or(UNSUPPORTED)?,
                if h.implicit {
                    None
                } else {
                    h.payload.map(Operand::Local)
                },
            ));
            stack.push(Task::Switch {
                node: i,
                other,
                before: h.ready,
            });
        }
        if h.landing.is_none() {
            // Even a skipped clause must not silently accept an unresolved
            // type expression. Check its reads without emitting dead blocks.
            for c in t.parts(i, Role::Handler) {
                let (ty, binding) = t.clause(c)?;
                if t.builtin_handler(ty, binding) {
                    continue;
                }
                let mut pending = Vec::from_iter(ty);
                while let Some(j) = pending.pop() {
                    let op = &t.ops[j];
                    if op.kind == Kind::Name
                        && !matches!(op.role, Role::Property | Role::Callee)
                        && !self
                            .locals
                            .get(t.text(j))
                            .is_some_and(|id| self.initialized.contains(id))
                    {
                        return Err(UNSUPPORTED);
                    }
                    pending.extend(t.children[j].iter().copied());
                }
            }
        }
        if let Some(other) = t.parts(i, Role::Else).next() {
            stack.push(Task::Visit(other));
        }
        Ok(())
    }

    pub(super) fn dispatch(
        &mut self,
        t: &Tree<'_>,
        c: usize,
        mut payload: Option<Operand>,
        stack: &mut Vec<Task>,
    ) -> Result<(), UnknownCause> {
        let (ty, binding) = t.clause(c)?;
        // The builtin handler binds nothing. Materialize an implicit
        // payload only on the unmatched path, where it is needed.
        let builtin = t.builtin_handler(ty, binding);
        if !builtin && payload.is_none() && (ty.is_some() || binding.is_some()) {
            payload = Some(self.opaque_exception(t, c)?);
        }
        stack.push(Task::Match(c, payload));
        if let Some(expr) = ty {
            // A plain name that is not a local (an import, a builtin or a
            // module global) is read only by the two-way match, so it gets
            // the same opaque token. The match itself is fallible: when
            // looking up or matching the type raises, the failure leaves the
            // whole try statement, as in Python. Only Python gets this
            // token: other grammars keep the fallible value read of the type.
            let opaque = builtin
                || (t.inventory.mapped.index.grammar == Grammar::Python
                    && t.ops[expr].syntax == "identifier"
                    && !self.locals.contains_key(t.text(expr)));
            if opaque {
                // Infallible opaque type token, used only by the two-way match.
                let dst = self.builder.temp();
                self.emit(
                    t,
                    expr,
                    Instr::Alloc {
                        dst,
                        kind: veryn_core::ir::AllocKind::Object,
                    },
                )?;
                self.values.insert(expr, Operand::Local(dst));
            } else {
                stack.push(Task::Visit(expr));
            }
        }
        Ok(())
    }

    pub(super) fn match_clause(
        &mut self,
        t: &'a Tree<'_>,
        c: usize,
        payload: Option<Operand>,
        stack: &mut Vec<Task>,
    ) -> Result<(), UnknownCause> {
        let (ty, binding) = t.clause(c)?;
        let then_ = self.new_block();
        let term = if let Some(expr) = ty {
            let value = self.take(expr)?;
            let dst = self.builder.temp();
            self.emit(
                t,
                c,
                Instr::Unsupported {
                    dst: Some(dst),
                    reason: ExceptionHandling,
                    operands: vec![value],
                },
            )?;
            let else_ = self.new_block();
            stack.push(Task::Join(c));
            let parent = t.ops[c].parent.ok_or(UNSUPPORTED)?;
            stack.push(
                if let Some(next) = t.parts(parent, Role::Handler).find(|&j| j > c) {
                    Task::Dispatch(next, payload.clone())
                } else {
                    Task::Propagate(c, payload.clone())
                },
            );
            stack.push(Task::Switch {
                node: c,
                other: else_,
                before: self.initialized.clone(),
            });
            Terminator::Branch {
                cond: Operand::Local(dst),
                then_,
                else_,
            }
        } else {
            Terminator::Goto(then_)
        };
        self.end(t, c, self.block, term)?;
        self.start(then_);
        if let Some(b) = binding {
            let name = t.text(b);
            let dst = if t.inventory.mapped.index.grammar == Grammar::Python {
                let id = *self.locals.get(name).ok_or(UNSUPPORTED)?;
                self.aliases.push(id);
                stack.push(Task::Delete(id));
                id
            } else {
                let id = self.builder.local(name);
                stack.push(Task::Restore(b, self.locals.insert(name, id)));
                id
            };
            self.emit(
                t,
                b,
                Instr::Assign {
                    dst,
                    src: payload.ok_or(UNSUPPORTED)?,
                },
            )?;
            self.initialized.insert(dst);
        }
        stack.push(Task::Visit(t.one(c, Role::Body)?));
        Ok(())
    }
}
