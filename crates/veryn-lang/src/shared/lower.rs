//! Structured syntax lowering. Each body is an independent transaction.
//! Calls keep their syntax identities and have no policy classification.
use super::{Grammar, Kind, Location, Operation, RepoPath, Role, UnknownCause, frontend, scope};
use std::collections::{BTreeMap, BTreeSet};
use veryn_core::ir::{
    BlockId, Callee, ConstValue, Field, FunctionBuilder, FunctionIr, Instr, InstrRef, LocalId,
    OpaqueReason, Operand, Point, Terminator,
};

mod branches;
mod chain;
mod cleanup;
mod failures;
use veryn_core::ir::PendingKind;
mod provenance;

/// In addition to the shared file, mapping, name and key budgets.
pub const MAX_INSTRUCTIONS: usize = 1024;

#[derive(Debug)]
pub struct Lowered {
    pub inventory: scope::Inventory,
    pub bodies: Vec<Body>,
    pub gaps: Vec<Gap>,
    /// Parallel to the original calls. None includes unreachable calls.
    pub sites: Vec<Option<(usize, InstrRef)>>,
    /// Invocation operations for which the syntax index has no site.
    pub unindexed: Vec<usize>,
}

#[derive(Debug)]
pub struct Body {
    /// Definition index, or None for the module.
    pub owner: Option<usize>,
    pub ir: FunctionIr,
    pub locations: BTreeMap<Point, Source>,
}

#[derive(Clone, Debug)]
pub struct Source {
    pub operation: usize,
    pub location: Location,
}

#[derive(Debug)]
pub struct Gap {
    pub owner: Option<usize>,
    pub operation: Option<usize>,
    pub location: Location,
    pub cause: UnknownCause,
}

const UNSUPPORTED: UnknownCause = UnknownCause::UnsupportedConstruct;

pub fn lower(grammar: Grammar, path: &RepoPath, bytes: &[u8]) -> Result<Lowered, UnknownCause> {
    let inventory = scope::resolve(grammar, path, bytes)?;
    let mapped = &inventory.mapped;
    let index = &mapped.index;
    let ops = &mapped.operations;
    let source = std::str::from_utf8(bytes).map_err(|_| UnknownCause::ParseError)?;
    let mut children = vec![vec![]; ops.len()];
    let mut groups = vec![vec![]; index.definitions.len() + 1];
    let mut in_loop = vec![false; ops.len()];
    for (i, op) in ops.iter().enumerate() {
        if let Some(p) = op.parent {
            in_loop[i] = op.owner == ops[p].owner && (in_loop[p] || ops[p].kind == Kind::Loop);
            children[p].push(i);
            // A declaration has its own body. A nested expression also
            // needs a value in the enclosing body, which we cannot supply.
            if op.owner != ops[p].owner && (op.kind != Kind::Function || op.role != Role::Statement)
            {
                groups[slot(ops[p].owner)].push(i);
            }
        }
    }
    for &i in &mapped.operand_order {
        groups[slot(ops[i].owner)].push(i);
    }
    let fatal = inventory
        .lexical
        .unsupported
        .iter()
        .find_map(|g| match g.reason {
            scope::Reason::Frontend(c) => Some(c),
            _ => None,
        });
    // Python reassignments create multiple declaration records in the
    // lexical inventory. Only parameters and simple storage writes may
    // share a local. Callable declarations belong to the enclosing scope
    // even though the name operation belongs to the nested definition.
    let mut unsafe_names = BTreeSet::new();
    for d in &inventory.lexical.declarations {
        if d.invalid == Some(scope::Reason::Captured)
            || (d.invalid == Some(scope::Reason::Conflict)
                && (index.grammar != Grammar::Python
                    || matches!(d.origin, scope::Origin::Callable(_))))
        {
            if matches!(d.origin, scope::Origin::Callable(_)) && ops[d.operation].role == Role::Name
            {
                if let Some(parent) = ops[d.operation].parent.and_then(|f| ops[f].parent) {
                    unsafe_names.insert(parent);
                }
            } else {
                unsafe_names.insert(d.operation);
            }
        }
    }
    for capture in &inventory.lexical.captures {
        unsafe_names.insert(inventory.lexical.declarations[capture.declaration].operation);
    }
    for gap in &inventory.lexical.unsupported {
        if let Some(i) = gap.operation
            && ops[i].kind == Kind::Name
        {
            unsafe_names.insert(i);
        }
    }
    // Index by operation, not site: unindexed calls also occur in the
    // lexical inventory. Wildcard imports and dynamic code leave scope
    // gaps, so absence of a declaration cannot establish an unbound name.
    let mut unbound = vec![None; ops.len()];
    // Defense in depth: resolution currently rewrites unbound references
    // to Unsupported whenever the lexical inventory has a gap.
    if inventory.lexical.unsupported.is_empty() {
        for call in &inventory.lexical.calls {
            if call.target == Err(scope::Reason::Unbound)
                && let Some(r) = call.reference
                && let Some(reference) = inventory.lexical.references.get(r)
                && reference.binding == Err(scope::Reason::Unbound)
            {
                unbound[call.operation] = Some(reference.operation);
            }
        }
    }
    let mut tree = Tree {
        chains: chain::Chains::new(ops, &children),
        proof: Default::default(),
        unbound,
        ops,
        source,
        children,
        inventory: &inventory,
    };
    tree.prove(&mut unsafe_names);
    let mut bodies = vec![];
    let mut sites = vec![None; index.calls.len()];
    let mut gaps = vec![];
    for (n, group) in groups.iter().enumerate() {
        let owner = n.checked_sub(1);
        let mut current = group.last().copied();
        let result = frontend::recover(|| {
            if let Some(c) = fatal {
                return Err(c);
            }
            let root = current.ok_or(UNSUPPORTED)?;
            let key = owner.map_or(&index.module, |d| &index.definitions[d].key);
            let mut state = State::new(FunctionBuilder::new(key.clone()));
            for &i in group {
                current = Some(i);
                let op = &ops[i];
                if tree.proof.skip.contains(&i) || tree.proof.computed.contains_key(&i) {
                    continue;
                }
                // Validate the entire owner, including unreachable syntax.
                if op.owner != owner
                    || unsafe_names.contains(&i)
                    // Lexical declarations require a new binding on every trip.
                    || (in_loop[i] && op.syntax == "lexical_declaration")
                    || (!in_loop[i] && matches!(op.kind,Kind::Break|Kind::Continue))
                    || op.kind == Kind::Unsupported
                    || (op.kind == Kind::Nullish && !matches!(grammar, Grammar::Typescript|Grammar::Tsx))
                    || (op.kind == Kind::Return && owner.is_none())
                    || (op.kind == Kind::Assign
                        && op.syntax == "assignment"
                        && tree
                            .parts(i, Role::Value)
                            .any(|v| ops[v].kind == Kind::Assign))
                {
                    return Err(UNSUPPORTED);
                }
                if op.kind == Kind::Try {
                    tree.validate_try(i)?;
                }
                if op.kind == Kind::Loop {
                    tree.validate_loop(i)?;
                }
                if op.kind == Kind::Name
                    && matches!(op.role, Role::Parameter | Role::Target | Role::Binding)
                {
                    state.declare(&tree, i)?;
                }
            }
            current = Some(root);
            if !matches!(ops[root].kind, Kind::Module | Kind::Function)
                || matches!(
                    ops[root].syntax.as_str(),
                    "arrow_function" | "lambda" | "method_definition"
                )
            {
                return Err(UNSUPPORTED);
            }
            state.run(&tree, owner, root, &mut current)
        });
        if result.is_err() {
            current = current.map(|i| tree.gap_root(i));
        }
        match result {
            Ok(body) => {
                for (&point, src) in &body.locations {
                    // A chain test and its join can share the call's location.
                    if let (Point::Instr(r), Some(site)) = (point, ops[src.operation].call)
                        && matches!(
                            body.ir.blocks()[r.block.index()].instrs()[r.index as usize],
                            Instr::Call { .. }
                        )
                    {
                        sites[site] = Some((bodies.len(), r));
                    }
                }
                bodies.push(body);
            }
            Err(cause) => gaps.push(Gap {
                owner,
                operation: current,
                cause,
                location: current
                    .map(|i| ops[i].location.clone())
                    .or_else(|| owner.map(|d| index.definitions[d].location.clone()))
                    .unwrap_or(Location {
                        offset: 0,
                        line: 1,
                        column: 1,
                    }),
            }),
        }
    }
    let unindexed = ops
        .iter()
        .enumerate()
        .filter(|(_, op)| {
            op.call.is_none()
                && matches!(
                    op.syntax.as_str(),
                    "call_expression" | "call" | "new_expression"
                )
        })
        .map(|(i, _)| i)
        .collect();
    Ok(Lowered {
        inventory,
        bodies,
        sites,
        gaps,
        unindexed,
    })
}

fn slot(owner: Option<usize>) -> usize {
    owner.map_or(0, |d| d + 1)
}

struct Tree<'a> {
    chains: chain::Chains,
    proof: provenance::Provenance,
    unbound: Vec<Option<usize>>,
    ops: &'a [Operation],
    source: &'a str,
    children: Vec<Vec<usize>>,
    inventory: &'a scope::Inventory,
}

impl Tree<'_> {
    fn text(&self, i: usize) -> &str {
        &self.source[self.ops[i].span.clone()]
    }
    fn parts(&self, i: usize, role: Role) -> impl Iterator<Item = usize> + '_ {
        self.children[i]
            .iter()
            .copied()
            .filter(move |&j| self.ops[j].role == role)
    }
    fn one(&self, i: usize, role: Role) -> Result<usize, UnknownCause> {
        let mut parts = self.parts(i, role);
        let first = parts.next().ok_or(UNSUPPORTED)?;
        if parts.next().is_some() {
            return Err(UNSUPPORTED);
        }
        Ok(first)
    }
    fn at(&self, i: usize) -> Source {
        Source {
            operation: i,
            location: self.ops[i].location.clone(),
        }
    }
}

struct State<'a> {
    cleanup: cleanup::Cleanup,
    loops: Vec<branches::LoopFrame>,
    handlers: Vec<failures::Handler>,
    aliases: Vec<LocalId>,
    deletions: Vec<(usize, LocalId)>,
    marks: Vec<u32>,
    block: BlockId,
    live: bool,
    index: u32,
    instructions: usize,
    writable: BTreeSet<LocalId>,
    regions: BTreeMap<LocalId, std::ops::Range<usize>>,
    builder: FunctionBuilder,
    locations: BTreeMap<Point, Source>,
    locals: BTreeMap<&'a str, LocalId>,
    initialized: BTreeSet<LocalId>,
    immutable: BTreeSet<LocalId>,
    values: BTreeMap<usize, Operand>,
}

impl<'a> State<'a> {
    fn new(builder: FunctionBuilder) -> Self {
        Self {
            cleanup: cleanup::Cleanup::default(),
            loops: vec![],
            handlers: vec![],
            aliases: vec![],
            deletions: vec![],
            marks: vec![],
            block: builder.entry(),
            live: true,
            index: 0,
            instructions: 0,
            writable: BTreeSet::new(),
            regions: BTreeMap::new(),
            builder,
            locations: BTreeMap::new(),
            locals: BTreeMap::new(),
            initialized: BTreeSet::new(),
            immutable: BTreeSet::new(),
            values: BTreeMap::new(),
        }
    }

    // Preallocate flat storage. Lexical loop slots are installed only
    // while visiting their loop, so nested shadowing restores this map.
    fn declare(&mut self, t: &'a Tree<'_>, i: usize) -> Result<(), UnknownCause> {
        let name = t.text(i);
        let p = t.ops[i].parent.ok_or(UNSUPPORTED)?;
        if name.contains('\\')
            || (t.inventory.mapped.index.grammar == Grammar::Python && !name.is_ascii())
        {
            return Err(UNSUPPORTED);
        }
        if t.ops[i].role == Role::Parameter {
            if self.locals.contains_key(name) {
                return Err(UNSUPPORTED);
            }
            let id = self.builder.param(name);
            self.locals.insert(name, id);
            self.initialized.insert(id);
        } else if t.ops[i].role == Role::Binding {
            if t.inventory.mapped.index.grammar == Grammar::Python {
                let id = *self
                    .locals
                    .entry(name)
                    .or_insert_with(|| self.builder.local(name));
                self.deletions.push((i, id));
            }
        } else if matches!(
            t.ops[p].syntax.as_str(),
            "assignment" | "variable_declarator"
        ) || (t.ops[p].kind == Kind::Loop
            && (t.inventory.mapped.index.grammar == Grammar::Python
                || t.loop_keyword(p) == Some("var")))
        {
            if self.locals.contains_key(name) {
                return if t.ops[p].syntax != "variable_declarator" {
                    Ok(())
                } else {
                    Err(UNSUPPORTED)
                };
            }
            let id = self.builder.local(name);
            self.locals.insert(name, id);
            if t.ops[p].kind == Kind::Loop {
                self.writable.insert(id);
            }
            if t.ops[p].syntax == "variable_declarator" {
                let declaration = t.ops[p].parent.ok_or(UNSUPPORTED)?;
                let block = t.ops[declaration].parent.ok_or(UNSUPPORTED)?;
                let for_var = t.ops[block].kind == Kind::Loop
                    && t.ops[declaration].role == Role::Initializer
                    && t.ops[declaration].syntax == "variable_declaration";
                if !for_var && !matches!(t.ops[block].kind, Kind::Module | Kind::Block) {
                    return Err(UNSUPPORTED);
                }
                if t.ops[block].kind == Kind::Block
                    && !t.ops[block]
                        .parent
                        .is_some_and(|q| t.ops[q].kind == Kind::Function)
                {
                    if t.ops[declaration].syntax == "variable_declaration" {
                        if t.gap_root(i) == i {
                            return Err(UNSUPPORTED);
                        }
                    } else {
                        self.regions.insert(id, t.ops[block].span.clone());
                    }
                }
            }
            if t.ops[p].syntax == "variable_declarator"
                && let Some(parent) = t.ops[p].parent
                && t.children[parent]
                    .iter()
                    .any(|&j| t.ops[j].syntax == "const")
            {
                self.immutable.insert(id);
            }
        }
        Ok(())
    }

    fn emit(&mut self, t: &Tree<'_>, i: usize, instr: Instr) -> Result<(), UnknownCause> {
        if self.instructions >= MAX_INSTRUCTIONS {
            return Err(UnknownCause::BudgetExceeded);
        }
        let block = self.block;
        let index = self.index;
        self.index += 1;
        self.instructions += 1;
        self.locations
            .insert(Point::Instr(InstrRef { block, index }), t.at(i));
        if instr.fallible() && self.protected() {
            self.record_failure(true)?;
            self.marks.push(index);
        }
        self.builder.push(block, instr);
        Ok(())
    }

    fn take(&mut self, i: usize) -> Result<Operand, UnknownCause> {
        self.values.remove(&i).ok_or(UNSUPPORTED)
    }

    /// A read snapshots a mutable slot before any later operand can write it.
    fn step(&mut self, t: &Tree<'_>, i: usize) -> Result<Option<Option<Operand>>, UnknownCause> {
        let op = &t.ops[i];
        if let Some(&(obj, key)) = t.proof.computed.get(&i) {
            let object = self.take(obj)?;
            let key = if op.kind == Kind::Member {
                Operand::Const(ConstValue::Str(t.text(key).into()))
            } else {
                self.take(key)?
            };
            let dst = self.builder.temp();
            self.emit(
                t,
                i,
                Instr::Unsupported {
                    dst: Some(dst),
                    reason: veryn_core::ir::UnsupportedReason::ComputedCallee,
                    operands: vec![object, key],
                },
            )?;
            self.values.insert(i, Operand::Local(dst));
            return Ok(None);
        }
        let value = match op.kind {
            Kind::Trivia | Kind::Arguments | Kind::Parameters | Kind::Module | Kind::Function => {
                return Ok(None);
            }
            Kind::Block => return Ok(None),
            Kind::Transparent => match op.syntax.as_str() {
                "as_expression"
                | "satisfies_expression"
                | "non_null_expression"
                | "parenthesized_expression" => self.take(t.one(i, Role::Value)?)?,
                "optional_parameter"
                | "typed_parameter"
                | "required_parameter"
                | "else_clause"
                | "expression_statement"
                | "lexical_declaration"
                | "variable_declaration" => return Ok(None),
                _ => return Err(UNSUPPORTED),
            },
            Kind::Literal => Operand::Const(literal(&op.syntax, t.text(i))?),
            Kind::Name if t.proof.import_values.contains(&i) => self.opaque_binding(t, i)?,
            Kind::Name => {
                if !matches!(op.role, Role::Name | Role::Property)
                    && let Some(id) = self.locals.get(t.text(i))
                    && self
                        .regions
                        .get(id)
                        .is_some_and(|span| !span.contains(&op.span.start))
                {
                    return Err(UNSUPPORTED);
                }
                if matches!(
                    op.role,
                    Role::Target | Role::Name | Role::Property | Role::Parameter
                ) {
                    return Ok(None);
                }
                let Some(&local) = self.locals.get(t.text(i)) else {
                    if op.role == Role::Callee {
                        return Ok(None);
                    }
                    return Err(UNSUPPORTED);
                };
                if !self.initialized.contains(&local) {
                    return Err(UNSUPPORTED);
                }
                let dst = self.builder.temp();
                self.emit(
                    t,
                    i,
                    Instr::Assign {
                        dst,
                        src: Operand::Local(local),
                    },
                )?;
                Operand::Local(dst)
            }
            Kind::Member if matches!(op.role, Role::Callee | Role::Target) => return Ok(None),
            Kind::Member => {
                let (obj, field) = self.member(t, i)?;
                let dst = self.builder.temp();
                self.emit(t, i, Instr::FieldRead { dst, obj, field })?;
                Operand::Local(dst)
            }
            Kind::Assign => {
                let target = t.one(i, Role::Target)?;
                if op.syntax == "variable_declarator" && t.parts(i, Role::Value).next().is_none() {
                    let id = *self.locals.get(t.text(target)).ok_or(UNSUPPORTED)?;
                    if self.immutable.contains(&id) {
                        return Err(UNSUPPORTED);
                    }
                    self.writable.insert(id);
                    return Ok(None);
                }
                let mut src = self.take(t.one(i, Role::Value)?)?;
                // Materialize large literals once even in chained assignments.
                if matches!(src, Operand::Const(ConstValue::Str(_) | ConstValue::Num(_))) {
                    let dst = self.builder.temp();
                    self.emit(t, i, Instr::Assign { dst, src })?;
                    src = Operand::Local(dst);
                }
                match t.ops[target].kind {
                    Kind::Name => {
                        let dst = *self.locals.get(t.text(target)).ok_or(UNSUPPORTED)?;
                        if op.syntax == "assignment_expression"
                            && !self.initialized.contains(&dst)
                            && !self.writable.contains(&dst)
                        {
                            return Err(UNSUPPORTED);
                        }
                        if !self.initialized.insert(dst) && self.immutable.contains(&dst) {
                            return Err(UNSUPPORTED);
                        }
                        self.emit(
                            t,
                            i,
                            Instr::Assign {
                                dst,
                                src: src.clone(),
                            },
                        )?;
                    }
                    Kind::Member => {
                        let (obj, field) = self.member(t, target)?;
                        self.emit(
                            t,
                            i,
                            Instr::FieldWrite {
                                obj,
                                field,
                                val: src.clone(),
                            },
                        )?;
                    }
                    _ => return Err(UNSUPPORTED),
                }
                src
            }
            Kind::Subscript => {
                let obj = self.take(t.one(i, Role::Receiver)?)?;
                let key = self.take(t.one(i, Role::Value)?)?;
                let dst = self.builder.temp();
                self.emit(
                    t,
                    i,
                    Instr::Unsupported {
                        dst: Some(dst),
                        reason: veryn_core::ir::UnsupportedReason::Expression,
                        operands: vec![obj, key],
                    },
                )?;
                Operand::Local(dst)
            }
            Kind::Await => {
                let src = self.take(t.one(i, Role::Value)?)?;
                let dst = self.builder.temp();
                self.emit(t, i, Instr::Await { dst, src })?;
                Operand::Local(dst)
            }
            Kind::Throw => {
                let value = if let Some(v) = t.parts(i, Role::Value).next() {
                    self.take(v)?
                } else {
                    self.opaque_exception(t, i)?
                };
                self.raise(t, i, value)?;
                return Ok(None);
            }
            Kind::Call => self.call(t, i)?,
            Kind::Return => {
                let result = if t.parts(i, Role::Value).next().is_some() {
                    Some(self.take(t.one(i, Role::Value)?)?)
                } else {
                    None
                };
                return Ok(Some(result));
            }
            _ => return Err(UNSUPPORTED),
        };
        self.values.insert(i, value);
        Ok(None)
    }

    fn member(&mut self, t: &Tree<'_>, i: usize) -> Result<(Operand, Field), UnknownCause> {
        let obj = self.take(t.one(i, Role::Receiver)?)?;
        let property = t.one(i, Role::Property)?;
        if t.ops[property].kind != Kind::Name {
            return Err(UNSUPPORTED);
        }
        Ok((obj, Field::new(t.text(property))))
    }

    fn call(&mut self, t: &Tree<'_>, i: usize) -> Result<Operand, UnknownCause> {
        let c = t.one(i, Role::Callee)?;
        if t.proof.shadowed.contains(&i) {
            return Err(UNSUPPORTED);
        }
        let callee = if let Some(target) = t.proof.targets.get(&i) {
            target.clone()
        } else if t.proof.computed.contains_key(&c) {
            Callee::Dynamic(self.take(c)?)
        } else {
            match t.ops[c].kind {
                Kind::Member => {
                    let (obj, field) = self.member(t, c)?;
                    Callee::Opaque {
                        reason: OpaqueReason::MethodOnValue,
                        name: field.as_str().into(),
                        receiver: Some(obj),
                    }
                }
                Kind::Name if !self.locals.contains_key(t.text(c)) => {
                    if t.unbound[i] != Some(c) {
                        return Err(UNSUPPORTED);
                    }
                    Callee::Opaque {
                        reason: OpaqueReason::UnresolvedGlobal,
                        name: t.text(c).into(),
                        receiver: None,
                    }
                }
                _ => Callee::Dynamic(self.take(c)?),
            }
        };
        let arguments = t.one(i, Role::Arguments)?;
        let args = t
            .parts(arguments, Role::Argument)
            .map(|j| self.take(j))
            .collect::<Result<Vec<_>, _>>()?;
        let site = t.inventory.mapped.index.calls[t.ops[i].call.ok_or(UNSUPPORTED)?]
            .key
            .clone();
        let dst = self.builder.temp();
        self.emit(
            t,
            i,
            Instr::Call {
                dst,
                callee,
                args,
                site,
            },
        )?;
        Ok(Operand::Local(dst))
    }
}

fn literal(syntax: &str, text: &str) -> Result<ConstValue, UnknownCause> {
    Ok(match syntax {
        "number" | "float" | "integer" => ConstValue::Num(text.into()),
        "true" => ConstValue::Bool(true),
        "false" => ConstValue::Bool(false),
        "none" | "null" => ConstValue::Null,
        "string"
            if text.len() >= 2
                && text.starts_with(['\'', '"'])
                && !text.contains('\\')
                && !text.starts_with("'''")
                && !text.starts_with("\"\"\"") =>
        {
            ConstValue::Str(text[1..text.len() - 1].into())
        }
        _ => return Err(UNSUPPORTED),
    })
}
