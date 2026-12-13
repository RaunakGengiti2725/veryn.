//! A closure escapes the values of its enclosing slots. A later write to
//! one of those slots would make this snapshot incomplete.
use super::*;
use veryn_core::ir::AllocKind;

#[derive(Default)]
pub(super) struct Plan {
    slots: BTreeMap<usize, BTreeSet<usize>>,
    pub definition_gaps: BTreeMap<Option<usize>, usize>,
    pub invalid_await: BTreeMap<usize, usize>,
    pub dynamic: BTreeMap<usize, usize>,
    pub restricted_defs: BTreeSet<usize>,
    pub deferred: BTreeSet<usize>,
    pub reads: BTreeMap<usize, usize>,
    pub stops: BTreeMap<usize, usize>,
    pub storage: BTreeSet<usize>,
}

impl Plan {
    // Defaults and annotations can run before the enclosing owner reaches
    // its next instruction. Retain the child diagnostic and propagate the
    // effect up the owner tree, one definition boundary at a time.
    fn definition_time(&mut self, ops: &[Operation], roots: &[Option<usize>], source: &str) {
        let mut restricted = vec![false; ops.len()];
        for (i, op) in ops.iter().enumerate() {
            restricted[i] = matches!(
                op.syntax.as_str(),
                "class_definition" | "decorated_definition"
            ) || op.parent.is_some_and(|p| restricted[p]);
            if restricted[i] && op.syntax == "function_definition" {
                self.restricted_defs.insert(i);
            }
            let Some(d) = op.owner else { continue };
            let Some(root) = roots[d] else { continue };
            let nested = ops[root].parent.is_some_and(|p| ops[p].owner.is_some());
            if !(ops[root].syntax == "lambda"
                || (nested && ops[root].syntax == "function_definition"))
            {
                continue;
            }
            let bad_default = (op.syntax == "default_parameter" && op.kind != Kind::Transparent)
                || (op
                    .parent
                    .is_some_and(|p| ops[p].syntax == "default_parameter")
                    && op.role == Role::Value
                    && literal(&op.syntax, &source[op.span.clone()]).is_err());
            let annotation = matches!(
                op.syntax.as_str(),
                "typed_parameter" | "typed_default_parameter" | "->"
            );
            if bad_default || annotation {
                self.definition_gaps.entry(Some(d)).or_insert(i);
            }
        }
        for (i, op) in ops.iter().enumerate().rev() {
            if let Some(d) = op.owner
                && roots[d] == Some(i)
                && self.definition_gaps.contains_key(&Some(d))
                && let Some(p) = op.parent
                && (ops[p].owner.is_some() || op.syntax == "lambda")
            {
                self.definition_gaps
                    .entry(ops[p].owner)
                    .and_modify(|at| *at = (*at).min(i))
                    .or_insert(i);
            }
        }
    }
    pub fn has_slots(&self, i: usize) -> bool {
        self.slots.contains_key(&i)
    }
    pub fn new(inv: &scope::Inventory, source: &str) -> Result<Self, UnknownCause> {
        let ops = &inv.mapped.operations;
        let index = &inv.mapped.index;
        let mut roots = vec![None; index.definitions.len()];
        for (i, op) in ops.iter().enumerate() {
            if let Some(d) = op.owner
                && op.span == index.definitions[d].span
            {
                roots[d].get_or_insert(i);
            }
        }
        let mut plan = Self::default();
        if index.grammar == Grammar::Python {
            plan.definition_time(ops, &roots, source);
        }
        let mut budget = crate::universal::MAX_KEY_BYTES;
        // Mark keyword-bearing constructs before propagating exclusions.
        // A yield can follow the closure that it makes ineligible.
        let mut excluded = vec![false; ops.len()];
        let mut globals = BTreeSet::new();
        let mut dynamic = BTreeSet::new();
        let mut declared_loop = vec![false; ops.len()];
        let mut targets = vec![false; ops.len()];
        for (i, op) in ops.iter().enumerate() {
            if let Some(p) = op.parent {
                let parent = &ops[p];
                if parent.syntax == "for_in_statement"
                    && matches!(op.syntax.as_str(), "const" | "let" | "var")
                {
                    declared_loop[p] = true;
                }
                // The mapping deliberately rejects compound and pattern
                // writes. Their binding effects still reach outer slots.
                targets[i] = match parent.syntax.as_str() {
                    "update_expression" | "nonlocal_statement" => true,
                    "assignment_expression" | "augmented_assignment_expression" => {
                        op.span.start == parent.span.start || op.role == Role::Target
                    }
                    "for_in_statement" => !declared_loop[p] && op.role == Role::Target,
                    "object_assignment_pattern" | "assignment_pattern" => {
                        targets[p] && op.span.start == parent.span.start
                    }
                    "type_assertion"
                    | "satisfies_expression"
                    | "array_pattern"
                    | "object_pattern"
                    | "pair_pattern"
                    | "rest_pattern"
                    | "parenthesized_expression"
                    | "as_expression"
                    | "non_null_expression" => targets[p],
                    "member_expression" | "subscript_expression" | "computed_property_name" => {
                        false
                    }
                    _ => targets[p] && op.kind != Kind::Trivia,
                };
            }
            // Escaped identifiers can alias a differently spelled outer slot.
            if matches!(
                op.syntax.as_str(),
                "identifier"
                    | "shorthand_property_identifier"
                    | "shorthand_property_identifier_pattern"
            ) && source[op.span.clone()].contains('\\')
                && let Some(d) = op.owner
            {
                globals.insert(d);
            }
            match op.syntax.as_str() {
                "identifier"
                    if op.role != Role::Property
                        && matches!(&source[op.span.clone()], "eval" | "exec") =>
                {
                    if let Some(d) = op.owner {
                        dynamic.insert(d);
                    }
                }
                "nonlocal_statement" => {
                    if let Some(d) = op.owner {
                        globals.insert(d);
                    }
                }
                "class_declaration"
                | "abstract_class_declaration"
                | "class"
                | "class_body"
                | "class_definition"
                | "decorator"
                | "decorated_definition"
                | "jsx_element"
                | "jsx_self_closing_element"
                | "jsx_attribute"
                | "jsx_expression"
                | "generator_function"
                | "generator_function_declaration" => excluded[i] = true,
                "yield" | "yield_expression" => {
                    if let Some(root) = op.owner.and_then(|d| roots[d]) {
                        excluded[root] = true;
                    }
                }
                "await" | "await_expression"
                    if op.kind == Kind::Unsupported
                        && !op
                            .parent
                            .is_some_and(|p| ops[p].syntax == "for_in_statement") =>
                {
                    if let Some(root) = op.owner.and_then(|d| roots[d])
                        && let Some(parent) = ops[root].parent.and_then(|p| ops[p].owner)
                    {
                        plan.invalid_await.entry(parent).or_insert(root);
                    }
                }
                "using" | "await" | "async" => {
                    if let Some(p) = op.parent
                        && matches!(
                            (op.syntax.as_str(), ops[p].syntax.as_str()),
                            ("using", "assignment_expression")
                                | ("await", "for_in_statement")
                                | (
                                    "async",
                                    "with_statement" | "for_statement" | "for_in_clause"
                                )
                        )
                    {
                        excluded[p] = true;
                    }
                }
                "global_statement" => {
                    if let Some(d) = op.owner {
                        globals.insert(d);
                    }
                }
                _ => {}
            }
        }
        for (i, op) in ops.iter().enumerate() {
            if let Some(p) = op.parent
                && excluded[p]
            {
                excluded[i] = true;
                if matches!(
                    op.syntax.as_str(),
                    "arrow_function" | "function_expression" | "lambda"
                ) || (matches!(
                    op.syntax.as_str(),
                    "function_definition" | "function_declaration"
                ) && ops[p].owner.is_some())
                {
                    plan.deferred.insert(i);
                }
            }
        }
        // Walk the owner tree bottom-up. Each parent stops at its own
        // immediate child, even when the global is several levels down.
        for (i, op) in ops.iter().enumerate().rev() {
            if op.kind == Kind::Function
                && op.owner.is_some_and(|d| dynamic.contains(&d))
                && let Some(parent) = op.parent.and_then(|p| ops[p].owner)
            {
                dynamic.insert(parent);
                plan.dynamic.insert(parent, i);
            }
            if op.kind == Kind::Function
                && op.owner.is_some_and(|d| globals.contains(&d))
                && let Some(parent) = op.parent.and_then(|p| ops[p].owner)
            {
                globals.insert(parent);
                plan.stops.insert(parent, i);
            }
        }
        let l = &inv.lexical;
        for c in &l.captures {
            let d = &l.declarations[c.declaration];
            let r = &l.references[c.reference];
            if *d.key.scope.owner == index.module {
                continue;
            }
            let Some(mut owner) = ops[r.operation].owner else {
                continue;
            };
            plan.reads
                .entry(owner)
                .and_modify(|at| *at = (*at).min(r.operation))
                .or_insert(r.operation);
            loop {
                budget = budget.checked_sub(1).ok_or(UnknownCause::BudgetExceeded)?;
                let Some(root) = roots[owner] else { break };
                let Some(parent) = ops[root].parent.and_then(|p| ops[p].owner) else {
                    break;
                };
                if index.definitions[parent].key == *d.key.scope.owner {
                    if r.write || targets[r.operation] {
                        plan.stops.entry(parent).or_insert(root);
                    }
                    plan.storage.insert(d.operation);
                    plan.slots.entry(root).or_default().insert(d.operation);
                    break;
                }
                owner = parent;
            }
        }
        Ok(plan)
    }
}

impl<'a> State<'a> {
    // Direct declarations have function-wide storage. JavaScript creates
    // the closure on entry, Python only when the statement is executed.
    pub(super) fn bind_functions(
        &mut self,
        t: &'a Tree<'_>,
        root: usize,
        current: &mut Option<usize>,
    ) -> Result<(), UnknownCause> {
        let body = t.one(root, Role::Body)?;
        if t.ops[body].kind != Kind::Block {
            return Ok(());
        }
        for &i in &t.children[body] {
            let op = &t.ops[i];
            if op.kind != Kind::Function
                || !matches!(
                    op.syntax.as_str(),
                    "function_definition" | "function_declaration"
                )
            {
                continue;
            }
            *current = Some(i);
            let name = t.text(t.one(i, Role::Name)?);
            if self.locals.contains_key(name)
                || name.contains('\\')
                || (!name.is_ascii() && op.syntax == "function_definition")
            {
                return Err(UNSUPPORTED);
            }
            self.locals.insert(name, self.builder.local(name));
        }
        Ok(())
    }
    pub(super) fn closure(&mut self, t: &Tree<'_>, i: usize) -> Result<(), UnknownCause> {
        let def = t.ops[i].owner.ok_or(UNSUPPORTED)?;
        let mut ids = BTreeSet::new();
        for &decl in t.closures.slots.get(&i).into_iter().flatten() {
            let id = *self.locals.get(t.text(decl)).ok_or(UNSUPPORTED)?;
            if !self.initialized.contains(&id)
                || self
                    .regions
                    .get(&id)
                    .is_some_and(|r| !r.contains(&t.ops[i].span.start))
            {
                return Err(UNSUPPORTED);
            }
            ids.insert(id);
        }
        let func = t.inventory.mapped.index.definitions[def].key.clone();
        let declaration = matches!(
            t.ops[i].syntax.as_str(),
            "function_definition" | "function_declaration"
        );
        let dst = if declaration {
            *self
                .locals
                .get(t.text(t.one(i, Role::Name)?))
                .ok_or(UNSUPPORTED)?
        } else {
            self.builder.temp()
        };
        self.emit(
            t,
            i,
            Instr::Alloc {
                dst,
                kind: AllocKind::Closure {
                    func,
                    captures: ids.into_iter().collect(),
                },
            },
        )?;
        if declaration {
            self.initialized.insert(dst);
        } else {
            self.values.insert(i, Operand::Local(dst));
        }
        Ok(())
    }
}

pub(super) fn later_write(body: &Body) -> Option<usize> {
    let blocks = body.ir.blocks();
    for (&point, src) in &body.locations {
        let Point::Instr(at) = point else { continue };
        let Instr::Alloc {
            kind: AllocKind::Closure { captures, .. },
            ..
        } = &blocks[at.block.index()].instrs()[at.index as usize]
        else {
            continue;
        };
        if captures.is_empty() {
            continue;
        }
        let mut seen = BTreeSet::new();
        // The initial suffix does not mark the whole block visited. A
        // back edge may return to its prefix, including the first write.
        let mut todo = vec![(at.block, at.index as usize + 1)];
        while let Some((id, start)) = todo.pop() {
            let block = &blocks[id.index()];
            if block.instrs()[start..]
                .iter()
                .filter_map(Instr::dst)
                .any(|d| captures.binary_search(&d).is_ok())
            {
                return Some(src.operation);
            }
            for next in block.terminator().successors() {
                if seen.insert(next) {
                    todo.push((next, 0))
                }
            }
        }
    }
    None
}
