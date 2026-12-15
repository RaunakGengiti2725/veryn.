//! Structured syntax lowering. Each body is an independent transaction.
//! Calls keep their syntax identities and have no policy classification.
use super::{Grammar, Kind, Location, Operation, RepoPath, Role, UnknownCause, frontend, scope};
use crate::ts::lower::{LiteralArg, LiteralKind};
use std::collections::{BTreeMap, BTreeSet};
use veryn_core::ir::{
    BlockId, Callee, ConstValue, Field, FunctionBuilder, FunctionIr, Instr, InstrRef, LocalId,
    OpaqueReason, Operand, Point, Terminator,
};

mod branches;
mod chain;
mod cleanup;
mod closures;
mod depth;
mod failures;
use veryn_core::ir::PendingKind;
mod provenance;
pub(in crate::shared) use provenance::{PY_DYNAMIC, TS_DYNAMIC};

/// In addition to the shared file, mapping, name and key budgets.
pub const MAX_INSTRUCTIONS: usize = 1024;

#[derive(Debug)]
pub struct Lowered {
    pub inventory: scope::Inventory,
    pub bodies: Vec<Body>,
    pub gaps: Vec<Gap>,
    /// Parallel to the original calls. None includes unreachable calls.
    pub sites: Vec<Option<(usize, InstrRef)>>,
    /// Original call indices with a kept site and an optional link on the call
    /// itself or along its callee through transparent wrappers (including
    /// parentheses), member receivers and call callees. Arguments never count.
    pub optional_calls: BTreeSet<usize>,
    /// Direct literal arguments of committed calls, by original call index
    /// and zero-based positional slot. Both instruction references are local
    /// to the body named by the corresponding entry in `sites`.
    pub literals: BTreeMap<usize, BTreeMap<usize, LiteralArg>>,
    /// Invocation operations for which the syntax index has no site.
    pub unindexed: Vec<usize>,
}

#[derive(Debug)]
pub struct Body {
    /// Definition index, or None for the module.
    pub owner: Option<usize>,
    /// Python def syntax only. This does not imply that calling executes the body.
    pub declared_async: Option<bool>,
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
    // Keep declaration metadata local to lowering, outside the syntax inventory.
    let mut flags = BTreeMap::new();
    let mapped = crate::universal::with_index(&[(grammar, path, bytes)], |index, root| {
        super::finish_with(index, root, |index, root| {
            let adapter = super::adapter(index.grammar).ok_or(UNSUPPORTED)?;
            super::walk::collect_recording(adapter, index, root, &mut flags, Some(bytes))
        })
    })
    .pop()
    .ok_or(UnknownCause::FrontendPanic)??;
    lower_recorded(scope::resolve_mapped(mapped, bytes)?, bytes, flags)
}

#[cfg(test)]
pub(super) fn lower_with(
    inventory: scope::Inventory,
    bytes: &[u8],
) -> Result<Lowered, UnknownCause> {
    lower_recorded(inventory, bytes, BTreeMap::new())
}

fn lower_recorded(
    mut inventory: scope::Inventory,
    bytes: &[u8],
    declared_async: BTreeMap<usize, bool>,
) -> Result<Lowered, UnknownCause> {
    let grammar = inventory.mapped.index.grammar;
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
            // Check expression boundaries in their enclosing owner as well.
            // Named declarations are bound separately after slot allocation.
            if op.owner != ops[p].owner && (op.kind != Kind::Function || op.role != Role::Statement)
            {
                groups[slot(ops[p].owner)].push(i);
            }
        }
    }
    // A method using super needs a home object. Include nested arrows,
    // which inherit the method's super binding.
    let mut uses_super = vec![false; ops.len()];
    for (i, op) in ops.iter().enumerate().rev() {
        uses_super[i] |= op.syntax == "super";
        if let Some(p) = op.parent {
            uses_super[p] |= uses_super[i];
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
    let mut captured = BTreeSet::new();
    for capture in &inventory.lexical.captures {
        let target = inventory.lexical.declarations[capture.declaration].operation;
        captured.insert(target);
        unsafe_names.insert(target);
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
    // Reject possible bindings even in unsupported and nested scopes.
    // Non-ASCII identifiers may normalize to the same Python name.
    let builtin_exception = grammar == Grammar::Python
        && !ops.iter().any(|op| {
            op.syntax == "wildcard_import"
                || (op.syntax == "identifier" && {
                    let name = &source[op.span.clone()];
                    !name.is_ascii() || (name == "Exception" && op.role != Role::ExceptionType)
                })
        });
    let mut tree = Tree {
        declared_async,
        builtin_exception,
        closures: closures::Plan::new(&inventory, source)?,
        chains: chain::Chains::new(ops, &children),
        proof: Default::default(),
        keys: Vec::new(),
        unbound,
        ops,
        source,
        children,
        inventory: &inventory,
    };
    tree.prove(&mut unsafe_names);
    tree.java_static_imports();
    tree.keys = tree.import_keys()?;
    let displaced: BTreeSet<_> = mapped
        .unsupported
        .iter()
        .filter(|u| matches!(u.syntax.as_str(), "function_expression" | "arrow_function"))
        .map(|u| (u.span.start, u.span.end))
        .collect();
    let mut bodies = vec![];
    let mut literals = BTreeMap::new();
    let mut sites = vec![None; index.calls.len()];
    let mut gaps = vec![];
    // A confined gap in F stops lowering of F and every definition nested
    // in F, located at the gap; any other failure of the same owner wins.
    let mut confined: BTreeMap<usize, usize> = BTreeMap::new();
    {
        let mut parent = vec![None; index.definitions.len()];
        for op in ops {
            if op.kind == Kind::Function
                && let Some(d) = op.owner
                && parent[d].is_none()
            {
                parent[d] = Some(op.parent.and_then(|p| ops[p].owner));
            }
        }
        for gap in &inventory.lexical.unsupported {
            if let (scope::Reach::Owner(f), Some(i)) = (gap.reach, gap.operation) {
                for d in 0..index.definitions.len() {
                    let mut x = Some(d);
                    for _ in 0..=index.definitions.len() {
                        match x {
                            Some(y) if y == f => {
                                confined
                                    .entry(d)
                                    .and_modify(|at| *at = (*at).min(i))
                                    .or_insert(i);
                                break;
                            }
                            Some(y) => x = parent[y].flatten(),
                            None => break,
                        }
                    }
                }
            }
        }
    }
    for (n, group) in groups.iter().enumerate() {
        let owner = n.checked_sub(1);
        let mut current = group.last().copied();
        let result = frontend::recover(|| {
            if let Some(c) = fatal {
                return Err(c);
            }
            let root = current.ok_or(UNSUPPORTED)?;
            depth::check(ops, group, owner)?;
            if tree.closures.deferred.contains(&root) {
                return Err(UNSUPPORTED);
            }
            if let Some(&i) = tree.closures.definition_gaps.get(&owner) {
                current = Some(i);
                return Err(UNSUPPORTED);
            }
            if let Some(i) = owner.and_then(|d| tree.closures.invalid_await.get(&d)) {
                current = Some(*i);
                return Err(UNSUPPORTED);
            }
            let key = owner.map_or(&index.module, |d| &index.definitions[d].key);
            let mut state = State::new(FunctionBuilder::new(key.clone()));
            for &i in group {
                let op = &ops[i];
                if op.kind == Kind::Function && displaced.contains(&(op.span.start, op.span.end)) {
                    current = Some(i);
                    if op.owner == owner {
                        return Err(UNSUPPORTED);
                    }
                    return state.stopped(
                        &tree,
                        owner,
                        i,
                        veryn_core::ir::UnsupportedReason::Expression,
                    );
                }
            }
            if let Some(&i) = owner.and_then(|d| tree.closures.dynamic.get(&d)) {
                return state.stopped(
                    &tree,
                    owner,
                    i,
                    veryn_core::ir::UnsupportedReason::DynamicCode,
                );
            }
            if let Some(d) = owner
                && let Some(&i) = tree.closures.stops.get(&d)
            {
                return state.stopped(
                    &tree,
                    owner,
                    i,
                    veryn_core::ir::UnsupportedReason::Expression,
                );
            }
            for &i in group {
                current = Some(i);
                if ops[i].owner != owner
                    && ops[i].kind == Kind::Function
                    && (owner.is_some()
                        || matches!(
                            ops[i].syntax.as_str(),
                            "arrow_function" | "function_expression" | "lambda"
                        ))
                {
                    continue;
                }
                let op = &ops[i];
                if tree.proof.skip.contains(&i) || tree.proof.computed.contains_key(&i) {
                    continue;
                }
                // Validate the entire owner, including unreachable syntax.
                if op.owner != owner
                    || (unsafe_names.contains(&i) && !tree.closures.storage.contains(&i))
                    // A captured binding can outlive its trip. Only the dedicated
                    // closure path models that allocation.
                    || (in_loop[i] && op.syntax == "lexical_declaration"
                        && !tree.loop_closure(i)
                        && !(matches!(grammar, Grammar::Typescript | Grammar::Tsx | Grammar::Javascript)
                            && tree.loop_local(i, &captured)))
                    || (!in_loop[i] && matches!(op.kind,Kind::Break|Kind::Continue))
                    || (op.syntax == "object" && uses_super[i])
                    || op.kind == Kind::Unsupported
                    // A C# argument is admitted only in its plain form, one
                    // child. `in` is a Trivia token, so a modifier or a
                    // name_colon is caught here, at the argument itself.
                    || (grammar == Grammar::Csharp
                        && op.syntax == "argument"
                        && tree.children[i].len() != 1)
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
                || matches!(ops[root].syntax.as_str(), "method_definition")
            {
                return Err(UNSUPPORTED);
            }
            if let Some(d) = owner
                && let Some(&i) = tree.closures.reads.get(&d)
            {
                return state.stopped(
                    &tree,
                    owner,
                    i,
                    veryn_core::ir::UnsupportedReason::Expression,
                );
            }
            if owner.is_some() {
                state.bind_functions(&tree, root, &mut current)?;
            }
            let body = match state.run(&tree, owner, root, &mut current) {
                Err(UNSUPPORTED) if current.is_some_and(|i| tree.closures.has_slots(i)) => {
                    return State::new(FunctionBuilder::new(key.clone())).stopped(
                        &tree,
                        owner,
                        current.ok_or(UNSUPPORTED)?,
                        veryn_core::ir::UnsupportedReason::Expression,
                    );
                }
                result => result?,
            };
            if let Some(i) = closures::later_write(&body) {
                return State::new(FunctionBuilder::new(key.clone())).stopped(
                    &tree,
                    owner,
                    i,
                    veryn_core::ir::UnsupportedReason::Expression,
                );
            }
            Ok(body)
        });
        // The index can give a method the same bare symbol as a module
        // function. Preserve earlier diagnostics but never publish its IR.
        let result = result.and_then(|body| {
            if let Some(&root) = group.last()
                && tree.closures.restricted_defs.contains(&root)
            {
                current = Some(root);
                return Err(UNSUPPORTED);
            }
            Ok(body)
        });
        // Rule 5 runs last, so a natural failure keeps its own location.
        let result = result.and_then(|body| {
            if let Some(&i) = owner.and_then(|d| confined.get(&d)) {
                current = Some(i);
                return Err(UNSUPPORTED);
            }
            Ok(body)
        });
        if result.is_err() {
            current = current.map(|i| tree.gap_root(i));
            // A rejected class member can contain unsupported children.
            // Report the member itself even when a child ran first.
            if matches!(grammar, Grammar::Java | Grammar::Csharp) {
                let mut cursor = current;
                while let Some(i) = cursor {
                    let op = &ops[i];
                    cursor = op.parent;
                    if op.kind == Kind::Unsupported
                        && op.role == Role::Statement
                        && cursor.is_some_and(|p| {
                            super::admission::method_container(grammar, &ops[p].syntax)
                        })
                        && (super::admission::node_local_fallback(grammar, &op.syntax)
                            || op.syntax == "block")
                    {
                        current = Some(i);
                        break;
                    }
                }
            }
        }
        match result {
            Ok(body) => {
                let arrays: BTreeMap<_, _> = body
                    .locations
                    .iter()
                    .filter_map(|(&point, src)| {
                        let Point::Instr(at) = point else { return None };
                        let Instr::Alloc {
                            dst,
                            kind: veryn_core::ir::AllocKind::Array(_),
                        } = &body.ir.blocks()[at.block.index()].instrs()[at.index as usize]
                        else {
                            return None;
                        };
                        (ops[src.operation].syntax != "object")
                            .then_some((src.operation, (at, *dst)))
                    })
                    .collect();
                for (&point, src) in &body.locations {
                    // A chain test and its join can share the call's location.
                    if let (Point::Instr(r), Some(site)) = (point, ops[src.operation].call)
                        && let Instr::Call { args, .. } =
                            &body.ir.blocks()[r.block.index()].instrs()[r.index as usize]
                    {
                        sites[site] = Some((bodies.len(), r));
                        let slots = tree.literal_args(src.operation, r, args, &arrays);
                        if !slots.is_empty() {
                            literals.insert(site, slots);
                        }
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
    let optional_calls = tree.chains.optional_calls(ops, &sites);
    let keys = std::mem::take(&mut tree.keys);
    for (call, key) in inventory.mapped.index.calls.iter_mut().zip(keys) {
        call.key = key;
    }
    Ok(Lowered {
        inventory,
        bodies,
        sites,
        optional_calls,
        literals,
        gaps,
        unindexed,
    })
}

/// A Go `parameter_declaration` whose parent is the parameters list (role
/// Parameters) of a function declaration, method declaration or function
/// literal. A named result list has another role and is not admitted here.
fn go_parameter(grammar: Grammar, ops: &[Operation], op: &Operation) -> bool {
    let Some(list) = op.parent.and_then(|p| ops.get(p)) else {
        return false;
    };
    grammar == Grammar::Go
        && list.syntax == "parameter_list"
        && list.role == Role::Parameters
        && list.parent.and_then(|p| ops.get(p)).is_some_and(|f| {
            matches!(
                f.syntax.as_str(),
                "function_declaration" | "method_declaration" | "func_literal"
            )
        })
}

fn slot(owner: Option<usize>) -> usize {
    owner.map_or(0, |d| d + 1)
}

struct Tree<'a> {
    declared_async: BTreeMap<usize, bool>,
    builtin_exception: bool,
    closures: closures::Plan,
    chains: chain::Chains,
    proof: provenance::Provenance,
    keys: Vec<veryn_core::id::SiteKey>,
    unbound: Vec<Option<usize>>,
    ops: &'a [Operation],
    source: &'a str,
    children: Vec<Vec<usize>>,
    inventory: &'a scope::Inventory,
}

impl Tree<'_> {
    // The existing assignment stays in the loop body. Reusing its local is
    // safe only if each trip initializes it and no closure retains the slot.
    fn loop_local(&self, i: usize, captured: &BTreeSet<usize>) -> bool {
        let mut parts = self.children[i]
            .iter()
            .copied()
            .filter(|&j| self.ops[j].kind != Kind::Trivia);
        let Some(d) = parts.next() else { return false };
        parts.next().is_none()
            && self.children[i]
                .iter()
                .any(|&j| matches!(self.ops[j].syntax.as_str(), "const" | "let"))
            && self.ops[d].syntax == "variable_declarator"
            && self
                .one(d, Role::Target)
                .is_ok_and(|j| self.ops[j].syntax == "identifier" && !captured.contains(&j))
            && self
                .one(d, Role::Value)
                .is_ok_and(|j| self.ops[j].kind != Kind::Function)
    }

    // The initializer emits a fresh allocation on every trip. Block
    // regions and the later-write check still constrain captured slots.
    fn loop_closure(&self, i: usize) -> bool {
        let mut declarations = self.children[i]
            .iter()
            .copied()
            .filter(|&j| self.ops[j].kind != Kind::Trivia);
        let Some(d) = declarations.next() else {
            return false;
        };
        declarations.next().is_none()
            && self.children[i]
                .iter()
                .any(|&j| self.ops[j].syntax == "const")
            && self.ops[d].syntax == "variable_declarator"
            && self
                .one(d, Role::Target)
                .is_ok_and(|j| self.ops[j].syntax == "identifier")
            && self.one(d, Role::Value).is_ok_and(|j| {
                self.ops[j].kind == Kind::Function
                    && matches!(
                        self.ops[j].syntax.as_str(),
                        "arrow_function" | "function_expression" | "generator_function"
                    )
            })
    }

    // Follow syntax, not the value's history. Even a local holding a
    // freshly allocated array is not itself a literal argument.
    fn literal_args(
        &self,
        op: usize,
        call: InstrRef,
        args: &[Operand],
        arrays: &BTreeMap<usize, (InstrRef, LocalId)>,
    ) -> BTreeMap<usize, LiteralArg> {
        let mut slots = BTreeMap::new();
        let Ok(arguments) = self.one(op, Role::Arguments) else {
            return slots;
        };
        for (slot, (mut i, arg)) in self.parts(arguments, Role::Argument).zip(args).enumerate() {
            while self.ops[i].kind == Kind::Transparent
                && matches!(
                    self.ops[i].syntax.as_str(),
                    "parenthesized_expression"
                        | "as_expression"
                        | "satisfies_expression"
                        | "non_null_expression"
                )
            {
                let Ok(inner) = self.one(i, Role::Value) else {
                    break;
                };
                i = inner;
            }
            let kind = match arg {
                Operand::Const(ConstValue::Str(_)) if self.ops[i].syntax == "string" => {
                    LiteralKind::String
                }
                Operand::Local(local) => {
                    let Some(&(at, dst)) = arrays.get(&i) else {
                        continue;
                    };
                    if dst != *local {
                        continue;
                    }
                    LiteralKind::DenseArray(at)
                }
                _ => continue,
            };
            slots.insert(slot, LiteralArg { call, kind });
        }
        slots
    }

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

    fn stopped(
        mut self,
        t: &Tree<'_>,
        owner: Option<usize>,
        i: usize,
        reason: veryn_core::ir::UnsupportedReason,
    ) -> Result<Body, UnknownCause> {
        self.end(t, i, self.block, Terminator::Unknown(reason))?;
        Ok(Body {
            owner,
            declared_async: owner.and_then(|i| t.declared_async.get(&i).copied()),
            ir: self.builder.finish().map_err(|_| UNSUPPORTED)?,
            locations: self.locations,
        })
    }

    // Preallocate flat storage. Lexical loop slots are installed only
    // while visiting their loop, so nested shadowing restores this map.
    fn declare(&mut self, t: &'a Tree<'_>, i: usize) -> Result<(), UnknownCause> {
        let name = t.text(i);
        let p = t.ops[i].parent.ok_or(UNSUPPORTED)?;
        if (name == "undefined" && t.inventory.mapped.index.grammar != Grammar::Python)
            || name.contains('\\')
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
                let csharp_local = t.inventory.mapped.index.grammar == Grammar::Csharp
                    && t.ops[declaration].syntax == "variable_declaration"
                    && t.ops[block].syntax == "local_declaration_statement";
                // A C# local has a statement wrapper. Its scope belongs to
                // the enclosing block, including when the block is nested.
                let block = if csharp_local {
                    let enclosing = t.ops[block].parent.ok_or(UNSUPPORTED)?;
                    if t.ops[enclosing].kind != Kind::Block {
                        return Err(UNSUPPORTED);
                    }
                    enclosing
                } else {
                    block
                };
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
                    if !csharp_local && t.ops[declaration].syntax == "variable_declaration" {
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
            Kind::Arguments
                if matches!(op.syntax.as_str(), "array" | "list" | "tuple" | "object") =>
            {
                let elements = t
                    .parts(i, Role::Argument)
                    .map(|j| self.take(j))
                    .collect::<Result<Vec<_>, _>>()?;
                let dst = self.builder.temp();
                self.emit(
                    t,
                    i,
                    Instr::Alloc {
                        dst,
                        kind: veryn_core::ir::AllocKind::Array(elements),
                    },
                )?;
                Operand::Local(dst)
            }
            Kind::Trivia | Kind::Arguments | Kind::Parameters | Kind::Module | Kind::Function => {
                return Ok(None);
            }
            Kind::Block => return Ok(None),
            Kind::Transparent => match op.syntax.as_str() {
                "as_expression"
                | "satisfies_expression"
                | "non_null_expression"
                | "parenthesized_expression" => self.take(t.one(i, Role::Value)?)?,
                // C# plain argument only: exactly one child, the value. Any
                // modifier token (ref, out, in) or name_colon keeps it unsupported.
                "argument"
                    if t.inventory.mapped.index.grammar == Grammar::Csharp
                        && t.children[i].len() == 1 =>
                {
                    self.take(t.one(i, Role::Value)?)?
                }
                "global_statement" if t.inventory.mapped.index.grammar == Grammar::Csharp => {
                    return Ok(None);
                }
                "optional_parameter"
                | "default_parameter"
                | "typed_parameter"
                | "required_parameter"
                | "else_clause"
                | "expression_statement"
                | "lexical_declaration"
                | "variable_declaration" => return Ok(None),
                // A Go parameter group declares only. Admitted only directly
                // under the parameters list of a function, method or function
                // literal; a named result list keeps its owner gap.
                "parameter_declaration"
                    if go_parameter(
                        t.inventory.mapped.index.grammar,
                        &t.inventory.mapped.operations,
                        op,
                    ) =>
                {
                    return Ok(None);
                }
                _ => return Err(UNSUPPORTED),
            },
            Kind::Literal
                if matches!(
                    (t.inventory.mapped.index.grammar, op.syntax.as_str()),
                    (Grammar::Java, "decimal_integer_literal")
                        | (Grammar::Csharp, "integer_literal")
                ) =>
            {
                let text = t.text(i);
                if op.owner.is_none()
                    || !op.parent.is_some_and(|p| t.ops[p].kind == Kind::Return)
                    || text.is_empty()
                    || (text.len() > 1 && text.starts_with('0'))
                    || !text.bytes().all(|b| b.is_ascii_digit())
                {
                    return Err(UNSUPPORTED);
                }
                Operand::Const(ConstValue::Num(text.into()))
            }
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
        let grammar = t.inventory.mapped.index.grammar;
        let implicit = matches!(grammar, Grammar::Java | Grammar::Csharp)
            && t.ops[i].owner.is_some()
            && t.ops[c].kind == Kind::Name;
        let callee = if implicit && self.locals.contains_key(t.text(c)) {
            if grammar == Grammar::Java {
                return Err(UNSUPPORTED);
            }
            Callee::Dynamic(self.take(c)?)
        } else if implicit
            && grammar == Grammar::Java
            && let Some(target @ Callee::Import { .. }) = t.proof.targets.get(&i)
        {
            target.clone()
        } else if implicit {
            Callee::Opaque {
                reason: OpaqueReason::MethodOnValue,
                name: t.text(c).into(),
                receiver: Some(self.opaque_binding(t, c)?),
            }
        } else if let Some(target) = t.proof.targets.get(&i) {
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
                // A receiverless Ruby call names a method on self. It never
                // calls a local or parameter of the same name.
                Kind::Name if t.inventory.mapped.index.grammar == Grammar::Ruby => {
                    return Err(UNSUPPORTED);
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
        let site = t.keys[t.ops[i].call.ok_or(UNSUPPORTED)?].clone();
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
