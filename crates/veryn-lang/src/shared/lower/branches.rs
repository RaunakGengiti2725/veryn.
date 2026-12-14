use super::*;
use std::collections::VecDeque;

fn logical_assignment(kind: Kind) -> bool {
    matches!(kind, Kind::AndAssign | Kind::OrAssign | Kind::NullishAssign)
}

fn branch(cond: Operand, yes: BlockId, no: BlockId, inverted: bool) -> Terminator {
    let (then_, else_) = if inverted { (no, yes) } else { (yes, no) };
    Terminator::Branch { cond, then_, else_ }
}

// Continuations keep deeply nested expressions off the native stack.
pub(super) enum Task {
    FinishTry(usize),
    Finalize(usize),
    Resume(usize, Vec<cleanup::Site>),
    Dispatch(usize, Option<Operand>),
    Match(usize, Option<Operand>),
    Propagate(usize, Option<Operand>),
    Delete(LocalId),
    Visit(usize),
    Step(usize),
    Optional(usize, bool),
    EndChain(usize),
    Split {
        node: usize,
        test: usize,
        inverted: bool,
        alternatives: VecDeque<usize>,
    },
    Store {
        node: usize,
        dst: LocalId,
        value: Option<usize>,
        bypass: Option<Operand>,
    },
    Switch {
        node: usize,
        other: BlockId,
        before: BTreeSet<LocalId>,
    },
    Join(usize),
    Header(usize),
    Test(usize, BlockId, Option<(usize, bool)>),
    Tail(usize),
    Updated(usize),
    Restore(usize, Option<LocalId>),
}

impl<'a> State<'a> {
    pub(super) fn end(
        &mut self,
        t: &Tree<'_>,
        node: usize,
        block: BlockId,
        term: Terminator,
    ) -> Result<(), UnknownCause> {
        let block = if block == self.block {
            self.flush(t, node)?;
            self.block
        } else {
            block
        };
        self.locations.insert(Point::Terminator(block), t.at(node));
        self.builder.terminate(block, term);
        Ok(())
    }
    pub(super) fn start(&mut self, block: BlockId) {
        self.block = block;
        self.index = 0;
        self.live = true;
    }

    // Visiting a Target checks the lexical region and evaluates its receiver.
    // Retain the receiver operand across the split, even if the RHS rebinds it.
    fn read_target(&mut self, t: &Tree<'_>, target: usize) -> Result<Operand, UnknownCause> {
        match t.ops[target].kind {
            Kind::Name => {
                let id = *self.locals.get(t.text(target)).ok_or(UNSUPPORTED)?;
                if !self.initialized.contains(&id) || self.immutable.contains(&id) {
                    return Err(UNSUPPORTED);
                }
                Ok(Operand::Local(id))
            }
            Kind::Member => {
                let (obj, field) = self.member(t, target)?;
                self.values
                    .insert(t.one(target, Role::Receiver)?, obj.clone());
                let dst = self.builder.temp();
                self.emit(t, target, Instr::FieldRead { dst, obj, field })?;
                Ok(Operand::Local(dst))
            }
            _ => Err(UNSUPPORTED),
        }
    }

    fn write_target(
        &mut self,
        t: &Tree<'_>,
        node: usize,
        src: Operand,
    ) -> Result<(), UnknownCause> {
        let target = t.one(node, Role::Target)?;
        let write = match t.ops[target].kind {
            Kind::Name => {
                let dst = *self.locals.get(t.text(target)).ok_or(UNSUPPORTED)?;
                Instr::Assign { dst, src }
            }
            Kind::Member => {
                let (obj, field) = self.member(t, target)?;
                Instr::FieldWrite {
                    obj,
                    field,
                    val: src,
                }
            }
            _ => return Err(UNSUPPORTED),
        };
        self.emit(t, node, write)
    }

    pub(super) fn run(
        mut self,
        t: &'a Tree<'_>,
        owner: Option<usize>,
        root: usize,
        current: &mut Option<usize>,
    ) -> Result<Body, UnknownCause> {
        use Task::*;
        let mut chains = BTreeMap::<usize, chain::Exit>::new();
        let mut exits = Vec::new();
        let mut stack = vec![Visit(root)];
        if owner.is_some() {
            let body = t.one(root, Role::Body)?;
            // An endless Ruby method (`def f(x) = x`) has an expression body,
            // not a statement block. It is rejected at the method.
            if t.inventory.mapped.index.grammar == Grammar::Ruby
                && t.ops[root].syntax == "method"
                && t.ops[body].kind != Kind::Block
            {
                *current = Some(root);
                return Err(UNSUPPORTED);
            }
            for &i in &t.children[body] {
                if t.ops[i].syntax == "function_declaration" && t.ops[i].kind == Kind::Function {
                    *current = Some(i);
                    self.closure(t, i)?;
                }
            }
        }
        while let Some(task) = stack.pop() {
            match task {
                Finalize(i) => {
                    *current = Some(i);
                    self.finalize(t, i, &mut stack)?;
                }
                Resume(i, sites) => {
                    *current = Some(i);
                    self.resume(t, i, sites)?;
                }
                FinishTry(i) => self.finish_try(t, i, &mut stack)?,
                Delete(id) => {
                    self.aliases.pop();
                    self.initialized.remove(&id);
                }
                Switch {
                    node,
                    other,
                    before,
                } => {
                    self.flush(t, node)?;
                    let first = self
                        .live
                        .then(|| (self.block, std::mem::take(&mut self.initialized)));
                    self.initialized = before;
                    self.start(other);
                    exits.push(first);
                }
                Join(node) => {
                    let first = exits.pop().ok_or(UNSUPPORTED)?;
                    if !self.live && first.is_none() {
                        continue;
                    }
                    let join = self.new_block();
                    if self.live {
                        self.end(t, node, self.block, Terminator::Goto(join))?;
                    }
                    if let Some((block, mut initialized)) = first {
                        self.end(t, node, block, Terminator::Goto(join))?;
                        if self.live {
                            initialized.retain(|id| self.initialized.contains(id));
                        }
                        self.initialized = initialized;
                    }
                    self.start(join);
                }
                Tail(node) => {
                    if self.loops.last().ok_or(UNSUPPORTED)?.iterator {
                        self.finish_iterator(t, node)?;
                    }
                    if self.live {
                        let next = self.loop_back()?;
                        self.end(t, node, self.block, Terminator::Goto(next))?;
                    }
                    stack.push(Updated(node));
                    self.live = false;
                    let frame = self.loops.last_mut().ok_or(UNSUPPORTED)?;
                    if let (Some(increment), Some((block, ready))) =
                        (frame.increment, frame.update.take())
                    {
                        self.initialized = ready;
                        self.start(block);
                        stack.push(Visit(increment));
                    }
                }
                Updated(node) => {
                    let frame = self.loops.pop().ok_or(UNSUPPORTED)?;
                    if self.live {
                        self.end(t, node, self.block, Terminator::Goto(frame.header))?;
                    }
                    // After excluding possible alias deletions, the entry edge
                    // fixes the header intersection, and the zero-trip edge
                    // fixes the exit intersection even with multiple breaks.
                    self.initialized = frame.after_test;
                    self.start(frame.exit);
                }
                Restore(target, previous) => {
                    let name = t.text(target);
                    if let Some(id) = previous {
                        self.locals.insert(name, id);
                    } else {
                        self.locals.remove(name);
                    }
                }
                _ if !self.live => continue,
                Dispatch(i, payload) => self.dispatch(t, i, payload, &mut stack)?,
                Match(i, payload) => self.match_clause(t, i, payload, &mut stack)?,
                Propagate(i, payload) => {
                    let value = match payload {
                        Some(value) => value,
                        None => self.opaque_exception(t, i)?,
                    };
                    self.raise(t, i, value)?;
                }
                Header(node) => {
                    // A handler can delete a previously initialized name on a
                    // back edge or a break. Exclude it before the first test,
                    // but allow a fresh assignment in the body to restore it.
                    for &(binding, id) in &self.deletions {
                        if t.ops[node].span.contains(&t.ops[binding].span.start) {
                            self.initialized.remove(&id);
                        }
                    }
                    let header = self.new_block();
                    self.end(t, node, self.block, Terminator::Goto(header))?;
                    self.start(header);
                    let condition = t
                        .parts(node, Role::Test)
                        .next()
                        .map(|i| t.condition(i))
                        .transpose()?;
                    stack.push(Test(node, header, condition));
                    if let Some((test, _)) = condition {
                        stack.push(Visit(test));
                    }
                }
                Test(node, header, condition) => {
                    use veryn_core::ir::UnsupportedReason;
                    *current = Some(node);
                    let iterable = t.parts(node, Role::Iterable).next();
                    let (test, inverted) = iterable
                        .map(|i| (i, false))
                        .or(condition)
                        .ok_or(UNSUPPORTED)?;
                    let value = self.take(test)?;
                    let cond = if iterable.is_some() {
                        self.iterator_read(t, node, value.clone(), UnsupportedReason::ControlFlow)?
                    } else {
                        value.clone()
                    };
                    let then_ = self.new_block();
                    let else_ = self.new_block();
                    self.end(t, test, self.block, branch(cond, then_, else_, inverted))?;
                    self.loops.push(LoopFrame {
                        depth: self.handlers.len(),
                        owner: self.cleanup.depth,
                        iterator: iterable.is_some(),
                        header,
                        exit: else_,
                        after_test: self.initialized.clone(),
                        increment: t.parts(node, Role::Increment).next(),
                        update: None,
                    });
                    self.start(then_);
                    if iterable.is_some() {
                        let target = t.one(node, Role::Target)?;
                        *current = Some(target);
                        let dst = *self.locals.get(t.text(target)).ok_or(UNSUPPORTED)?;
                        if self.immutable.contains(&dst)
                            || self
                                .regions
                                .get(&dst)
                                .is_some_and(|r| !r.contains(&t.ops[target].span.start))
                            || (t.inventory.mapped.index.grammar != Grammar::Python
                                && t.loop_keyword(node).is_none()
                                && !self.initialized.contains(&dst)
                                && !self.writable.contains(&dst))
                        {
                            return Err(UNSUPPORTED);
                        }
                        let src = self.iterator_read(
                            t,
                            target,
                            value.clone(),
                            UnsupportedReason::Expression,
                        )?;
                        self.flush(t, node)?;
                        let mut h = self.handler();
                        h.iterator = Some(value);
                        self.handlers.push(h);
                        self.emit(t, target, Instr::Assign { dst, src })?;
                        self.initialized.insert(dst);
                        if t.loop_keyword(node) == Some("const") {
                            self.immutable.insert(dst);
                        }
                    }
                    stack.push(Tail(node));
                    stack.push(Visit(t.one(node, Role::Body)?));
                }
                Visit(i) => {
                    *current = Some(i);
                    let op = &t.ops[i];
                    if op.owner != owner {
                        if op.kind == Kind::Function
                            && self.live
                            && (owner.is_some() || op.role != Role::Statement)
                        {
                            if op.syntax == "function_declaration" {
                                if op.parent != Some(t.one(root, Role::Body)?) {
                                    return Err(UNSUPPORTED);
                                }
                            } else {
                                self.closure(t, i)?;
                            }
                        }
                        continue;
                    }
                    if t.proof.skip.contains(&i) {
                        // Static import resolution normally skips the callee
                        // subtree. Preserve all tests on its member spine.
                        if let Some(call) = op.parent
                            && matches!(t.proof.targets.get(&call), Some(Callee::Import { .. }))
                        {
                            let mut link = i;
                            while matches!(t.ops[link].kind, Kind::Member | Kind::Transparent) {
                                if t.chains.tests.contains_key(&link) {
                                    stack.push(Optional(link, true));
                                }
                                link = t.one(
                                    link,
                                    if t.ops[link].kind == Kind::Member {
                                        Role::Receiver
                                    } else {
                                        Role::Value
                                    },
                                )?;
                            }
                        }
                        continue;
                    }
                    if t.chains.roots.contains(&i) {
                        stack.push(EndChain(i));
                    }
                    if op.kind == Kind::Try {
                        self.flush(t, i)?;
                        if t.parts(i, Role::Finalizer).next().is_some() {
                            let mut h = self.handler();
                            h.pending = Some(Vec::new());
                            self.handlers.push(h);
                            stack.push(Finalize(i));
                        }
                        if t.parts(i, Role::Handler).next().is_some() {
                            self.handlers.push(self.handler());
                            stack.push(FinishTry(i));
                        }
                        stack.push(Visit(t.one(i, Role::Body)?));
                    } else if op.kind == Kind::Not {
                        let test = t.one(i, Role::Value)?;
                        stack.push(Split {
                            node: i,
                            test,
                            inverted: false,
                            alternatives: VecDeque::new(),
                        });
                        stack.push(Visit(test));
                    } else if op.kind == Kind::Loop {
                        if matches!(t.loop_keyword(i), Some("let" | "const")) {
                            // Install the uninitialized binding before evaluating
                            // the iterable. Captures are rejected in the prepass,
                            // so a fresh write on each body edge suffices.
                            let target = t.one(i, Role::Target)?;
                            let name = t.text(target);
                            let id = self.builder.local(name);
                            stack.push(Restore(target, self.locals.insert(name, id)));
                        }
                        stack.push(Header(i));
                        if let Some(init) = t
                            .parts(i, Role::Initializer)
                            .chain(t.parts(i, Role::Iterable))
                            .next()
                        {
                            stack.push(Visit(init));
                        }
                    } else if matches!(op.kind, Kind::Break | Kind::Continue) {
                        let frame = self.loops.last().ok_or(UNSUPPORTED)?;
                        let (kind, stop, dest) = if op.kind == Kind::Break {
                            (PendingKind::Break, frame.depth, Some(frame.exit))
                        } else {
                            (
                                PendingKind::Continue,
                                frame.depth + usize::from(frame.iterator),
                                None,
                            )
                        };
                        self.abrupt(t, i, kind, None, stop, dest)?;
                    } else if matches!(
                        op.kind,
                        Kind::Conditional | Kind::And | Kind::Or | Kind::Nullish
                    ) || logical_assignment(op.kind)
                    {
                        let test = t.one(
                            i,
                            if op.kind == Kind::Conditional {
                                Role::Test
                            } else if logical_assignment(op.kind) {
                                Role::Target
                            } else {
                                Role::Left
                            },
                        )?;
                        let (test, inverted) = if op.kind == Kind::Conditional {
                            t.condition(test)?
                        } else {
                            (test, false)
                        };
                        stack.push(Split {
                            node: i,
                            test,
                            inverted,
                            alternatives: t.parts(i, Role::Else).collect(),
                        });
                        stack.push(Visit(test));
                    } else {
                        stack.push(Step(i));
                        if op.syntax == "assignment" {
                            // Python evaluates the value before a member target.
                            stack.push(Visit(t.one(i, Role::Target)?));
                            stack.push(Visit(t.one(i, Role::Value)?));
                        } else {
                            for &child in t.children[i].iter().rev() {
                                if t.chains.tests.contains_key(&i)
                                    && matches!(t.ops[child].role, Role::Receiver | Role::Callee)
                                {
                                    stack.push(Optional(i, false));
                                }
                                stack.push(Visit(child));
                            }
                        }
                    }
                }
                Optional(i, imported) => {
                    *current = Some(i);
                    let root = t.chains.tests[&i];
                    let src = if imported {
                        self.opaque_binding(t, i)?
                    } else {
                        self.tested_value(t, i)?
                    };
                    let cond = self.nullish(t, i, src)?;
                    // Initialization only grows within an expression. The
                    // first short circuit determines what survives the join.
                    let then_ = chains
                        .entry(root)
                        .or_insert_with(|| chain::Exit {
                            bypass: self.new_block(),
                            ready: self.initialized.clone(),
                        })
                        .bypass;
                    let else_ = self.new_block();
                    self.end(t, i, self.block, Terminator::Branch { cond, then_, else_ })?;
                    self.start(else_);
                }
                EndChain(i) => {
                    *current = Some(i);
                    let exit = chains.remove(&i).ok_or(UNSUPPORTED)?;
                    let dst = self.builder.local(&format!("#chain{i}"));
                    let join = self.new_block();
                    let src = self.take(i)?;
                    self.emit(t, i, Instr::Assign { dst, src })?;
                    self.end(t, i, self.block, Terminator::Goto(join))?;
                    self.start(exit.bypass);
                    self.emit(
                        t,
                        i,
                        Instr::Assign {
                            dst,
                            src: Operand::Const(ConstValue::Undefined),
                        },
                    )?;
                    self.end(t, i, self.block, Terminator::Goto(join))?;
                    self.initialized = exit.ready;
                    self.start(join);
                    self.values.insert(i, Operand::Local(dst));
                }
                Step(i) => {
                    *current = Some(i);
                    if let Some(result) = self.step(t, i)? {
                        self.abrupt(t, i, PendingKind::Return, result, 0, None)?;
                    }
                }
                Store {
                    node,
                    dst,
                    value,
                    bypass,
                } => {
                    *current = Some(node);
                    let src = match value {
                        Some(v) => self.take(v)?,
                        None => bypass.ok_or(UNSUPPORTED)?,
                    };
                    if value.is_some() && logical_assignment(t.ops[node].kind) {
                        self.write_target(t, node, src.clone())?;
                    }
                    self.emit(t, node, Instr::Assign { dst, src })?;
                }
                Split {
                    node,
                    test,
                    inverted,
                    mut alternatives,
                } => {
                    *current = Some(node);
                    let op = &t.ops[node];
                    let cond = if logical_assignment(op.kind) {
                        self.read_target(t, test)?
                    } else {
                        self.take(test)?
                    };
                    // Allocate in opposite orders across the two grammar families.
                    // Successor meaning always comes from the role, never the id.
                    let a = self.new_block();
                    let b = self.new_block();
                    let (then_, else_) = if t.inventory.mapped.index.grammar == Grammar::Python {
                        (b, a)
                    } else {
                        (a, b)
                    };
                    let (yes, no) = match op.kind {
                        Kind::Not => (None, None),
                        Kind::AndAssign | Kind::NullishAssign => {
                            (Some(t.one(node, Role::Value)?), None)
                        }
                        Kind::OrAssign => (None, Some(t.one(node, Role::Value)?)),
                        Kind::And | Kind::Nullish => (Some(t.one(node, Role::Right)?), None),
                        Kind::Or => (None, Some(t.one(node, Role::Right)?)),
                        _ => (Some(t.one(node, Role::Then)?), alternatives.pop_front()),
                    };
                    let expression = logical_assignment(op.kind)
                        || matches!(op.kind, Kind::Not | Kind::And | Kind::Or | Kind::Nullish)
                        || matches!(
                            op.syntax.as_str(),
                            "ternary_expression" | "conditional_expression"
                        );
                    // LIFO: evaluate the first arm, save its live exit at Switch,
                    // then evaluate the second arm before consuming both exits.
                    stack.push(Join(node));
                    let mut first_store = None;
                    if expression {
                        // IR temps are single-definition. Use a private, unspellable
                        // local for the two mutually exclusive result writes.
                        let dst = self.builder.local(&format!("#join{node}"));
                        self.values.insert(node, Operand::Local(dst));
                        stack.push(Store {
                            node,
                            dst,
                            value: no,
                            bypass: no.is_none().then(|| {
                                if op.kind == Kind::Not {
                                    Operand::Const(ConstValue::Bool(true))
                                } else {
                                    cond.clone()
                                }
                            }),
                        });
                        first_store = Some(Store {
                            node,
                            dst,
                            value: yes,
                            bypass: yes.is_none().then(|| {
                                if op.kind == Kind::Not {
                                    Operand::Const(ConstValue::Bool(false))
                                } else {
                                    cond.clone()
                                }
                            }),
                        });
                    }
                    if let Some(i) = no {
                        if t.ops[i].syntax == "elif_clause" {
                            let (test, inverted) = t.condition(t.one(i, Role::Test)?)?;
                            stack.push(Split {
                                node: i,
                                test,
                                inverted,
                                alternatives,
                            });
                            stack.push(Visit(test));
                        } else {
                            if !alternatives.is_empty() {
                                return Err(UNSUPPORTED);
                            }
                            stack.push(Visit(i));
                        }
                    }
                    stack.push(Switch {
                        node,
                        other: else_,
                        before: self.initialized.clone(),
                    });
                    stack.extend(first_store);
                    if let Some(i) = yes {
                        stack.push(Visit(i))
                    }
                    let cond = if matches!(op.kind, Kind::Nullish | Kind::NullishAssign) {
                        self.nullish(t, node, cond)?
                    } else {
                        cond
                    };
                    self.end(t, test, self.block, branch(cond, then_, else_, inverted))?;
                    self.start(then_);
                }
            }
        }
        if self.live {
            let result = if matches!(t.ops[root].syntax.as_str(), "arrow_function" | "lambda") {
                let body = t.one(root, Role::Body)?;
                if t.ops[body].kind == Kind::Block {
                    None
                } else {
                    Some(self.take(body)?)
                }
            } else if matches!(
                t.inventory.mapped.index.grammar,
                Grammar::Java | Grammar::Csharp
            ) && t.ops[root].syntax == "method_declaration"
                && !t.children[root].iter().any(|&j| {
                    matches!(t.ops[j].syntax.as_str(), "void_type" | "predefined_type")
                        && t.text(j) == "void"
                })
            {
                Some(self.opaque_binding(t, root)?)
            } else if t.inventory.mapped.index.grammar == Grammar::Ruby
                && t.ops[root].syntax == "method"
            {
                // A Ruby method returns its last expression. Never a silent nil.
                Some(self.opaque_binding(t, root)?)
            } else {
                None
            };
            self.end(t, root, self.block, Terminator::Return(result))?;
        }
        let ir = self.builder.finish().map_err(|_| UNSUPPORTED)?;
        Ok(Body {
            owner,
            declared_async: owner.and_then(|i| t.declared_async.get(&i).copied()),
            ir,
            locations: self.locations,
        })
    }
}

// Each active loop owns its break destination and (if present) one
// increment block shared by fallthrough and all continues.
pub(super) struct LoopFrame {
    depth: usize,
    owner: usize,
    iterator: bool,
    header: BlockId,
    exit: BlockId,
    after_test: BTreeSet<LocalId>,
    increment: Option<usize>,
    update: Option<(BlockId, BTreeSet<LocalId>)>,
}

impl State<'_> {
    // Only a surviving continue reaches the update. A crossed finalizer
    // can replace the jump or initialize locals used by the increment.
    pub(super) fn loop_back(&mut self) -> Result<BlockId, UnknownCause> {
        let mut frame = self.loops.pop().ok_or(UNSUPPORTED)?;
        let block = if frame.increment.is_some() {
            let (block, ready) = frame
                .update
                .get_or_insert_with(|| (self.new_at(frame.owner), self.initialized.clone()));
            ready.retain(|id| self.initialized.contains(id));
            *block
        } else {
            frame.header
        };
        self.loops.push(frame);
        Ok(block)
    }
}

impl Tree<'_> {
    // Branch on the original operand, swapping destinations once per Not.
    // Leave value-producing short circuits and protected Python expressions
    // on their existing split/store/join path.
    fn condition(&self, original: usize) -> Result<(usize, bool), UnknownCause> {
        let mut test = original;
        let mut inverted = false;
        let mut negated = false;
        loop {
            let op = &self.ops[test];
            if op.kind == Kind::Not {
                inverted = !inverted;
                negated = true;
            } else if op.kind != Kind::Transparent || op.syntax != "parenthesized_expression" {
                break;
            }
            test = self.one(test, Role::Value)?;
        }
        if !negated {
            return Ok((original, false));
        }
        let mut parent = self.ops[original].parent;
        while let Some(i) = parent {
            match self.ops[i].kind {
                Kind::Try => return Ok((original, false)),
                Kind::Function => break,
                _ => parent = self.ops[i].parent,
            }
        }
        Ok((test, inverted))
    }

    pub(super) fn loop_keyword(&self, i: usize) -> Option<&str> {
        if self.ops[i].syntax != "for_in_statement" {
            return None;
        }
        self.parts(i, Role::Token)
            .map(|j| self.ops[j].syntax.as_str())
            .find(|k| matches!(*k, "let" | "const" | "var"))
    }

    pub(super) fn validate_loop(&self, i: usize) -> Result<(), UnknownCause> {
        if self.parts(i, Role::Else).next().is_some() {
            return Err(UNSUPPORTED);
        }
        if self.parts(i, Role::Iterable).next().is_some() {
            let target = self.one(i, Role::Target)?;
            if self.ops[target].kind != Kind::Name {
                return Err(UNSUPPORTED);
            }
            if self.ops[i].syntax == "for_in_statement"
                && ((self.ops[i].owner.is_none() && self.loop_keyword(i).is_none())
                    || !self
                        .parts(i, Role::Token)
                        .any(|j| self.ops[j].syntax == "of"))
            {
                return Err(UNSUPPORTED);
            }
        }
        Ok(())
    }
}

impl State<'_> {
    fn iterator_read(
        &mut self,
        t: &Tree<'_>,
        node: usize,
        iterable: Operand,
        reason: veryn_core::ir::UnsupportedReason,
    ) -> Result<Operand, UnknownCause> {
        let dst = self.builder.temp();
        self.emit(
            t,
            node,
            Instr::Unsupported {
                dst: Some(dst),
                reason,
                operands: vec![iterable],
            },
        )?;
        Ok(Operand::Local(dst))
    }
}
