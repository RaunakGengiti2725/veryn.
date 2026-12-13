use super::*;
use std::collections::VecDeque;

// Continuations keep deeply nested expressions off the native stack.
enum Task {
    Visit(usize),
    Step(usize),
    Split {
        node: usize,
        test: usize,
        alternatives: VecDeque<usize>,
    },
    Store {
        node: usize,
        dst: LocalId,
        value: Option<usize>,
        bypass: Option<Operand>,
    },
    Switch {
        other: BlockId,
        before: BTreeSet<LocalId>,
    },
    Join(usize),
}

impl State<'_> {
    fn end(&mut self, t: &Tree<'_>, node: usize, block: BlockId, term: Terminator) {
        self.locations.insert(Point::Terminator(block), t.at(node));
        self.builder.terminate(block, term);
    }
    fn start(&mut self, block: BlockId) {
        self.block = block;
        self.index = 0;
        self.live = true;
    }

    pub(super) fn run(
        mut self,
        t: &Tree<'_>,
        owner: Option<usize>,
        root: usize,
        current: &mut Option<usize>,
    ) -> Result<Body, UnknownCause> {
        use Task::*;
        let mut exits = Vec::new();
        let mut stack = vec![Visit(root)];
        while let Some(task) = stack.pop() {
            match task {
                Switch { other, before } => {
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
                    let join = self.builder.block();
                    if self.live {
                        self.end(t, node, self.block, Terminator::Goto(join));
                    }
                    if let Some((block, mut initialized)) = first {
                        self.end(t, node, block, Terminator::Goto(join));
                        if self.live {
                            initialized.retain(|id| self.initialized.contains(id));
                        }
                        self.initialized = initialized;
                    }
                    self.start(join);
                }
                _ if !self.live => continue,
                Visit(i) => {
                    *current = Some(i);
                    let op = &t.ops[i];
                    if op.owner != owner || t.proof.skip.contains(&i) {
                        continue;
                    }
                    if matches!(op.kind, Kind::Conditional | Kind::And | Kind::Or) {
                        let test = t.one(
                            i,
                            if op.kind == Kind::Conditional {
                                Role::Test
                            } else {
                                Role::Left
                            },
                        )?;
                        stack.push(Split {
                            node: i,
                            test,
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
                            stack.extend(t.children[i].iter().rev().copied().map(Visit));
                        }
                    }
                }
                Step(i) => {
                    *current = Some(i);
                    if let Some(result) = self.step(t, i)? {
                        self.end(t, i, self.block, Terminator::Return(result));
                        self.live = false;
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
                    self.emit(t, node, Instr::Assign { dst, src })?;
                }
                Split {
                    node,
                    test,
                    mut alternatives,
                } => {
                    *current = Some(node);
                    let op = &t.ops[node];
                    let cond = self.take(test)?;
                    // Allocate in opposite orders across the two grammar families.
                    // Successor meaning always comes from the role, never the id.
                    let a = self.builder.block();
                    let b = self.builder.block();
                    let (then_, else_) = if t.inventory.mapped.index.grammar == Grammar::Python {
                        (b, a)
                    } else {
                        (a, b)
                    };
                    let (yes, no) = match op.kind {
                        Kind::And => (Some(t.one(node, Role::Right)?), None),
                        Kind::Or => (None, Some(t.one(node, Role::Right)?)),
                        _ => (Some(t.one(node, Role::Then)?), alternatives.pop_front()),
                    };
                    let expression = matches!(op.kind, Kind::And | Kind::Or)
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
                            bypass: no.is_none().then(|| cond.clone()),
                        });
                        first_store = Some(Store {
                            node,
                            dst,
                            value: yes,
                            bypass: yes.is_none().then(|| cond.clone()),
                        });
                    }
                    if let Some(i) = no {
                        if t.ops[i].syntax == "elif_clause" {
                            let test = t.one(i, Role::Test)?;
                            stack.push(Split {
                                node: i,
                                test,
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
                        other: else_,
                        before: self.initialized.clone(),
                    });
                    stack.extend(first_store);
                    if let Some(i) = yes {
                        stack.push(Visit(i))
                    }
                    self.end(
                        t,
                        test,
                        self.block,
                        Terminator::Branch { cond, then_, else_ },
                    );
                    self.start(then_);
                }
            }
        }
        if self.live {
            self.end(t, root, self.block, Terminator::Return(None));
        }
        let ir = self.builder.finish().map_err(|_| UNSUPPORTED)?;
        Ok(Body {
            owner,
            ir,
            locations: self.locations,
        })
    }
}
