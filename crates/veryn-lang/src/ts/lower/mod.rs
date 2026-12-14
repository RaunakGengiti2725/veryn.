//! Policy-independent TypeScript lowering. The full index survives early exits,
//! unsupported control flow and per-function depth failures.
#[cfg(test)]
mod cp01;
mod expr;
mod flow;
mod require;
pub use require::{RequireArgument, RequireBinding, RequireOrigin, RequireSite};
#[cfg(test)]
mod tests;

use super::parse;
use crate::{
    frontend,
    symbols::{Call, Symbols},
};
use UnsupportedReason as Reason;
use oxc_ast::{AstKind, ast::*};
use oxc_semantic::{NodeId, Semantic, SymbolId};
use oxc_span::{GetSpan, Span};
use std::collections::{BTreeMap, BTreeSet};
use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SemanticKey, SiteKey, SiteKind},
    ir::*,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Location {
    /// Original UTF-8 byte range, end exclusive.
    pub start: u32,
    pub end: u32,
    pub line: u32,
    pub column: u32,
}

/// Syntax at an emitted argument, after transparent TypeScript wrappers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiteralKind {
    String,
    /// Read the elements at the input to this allocation, before later arguments.
    DenseArray(InstrRef),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiteralArg {
    pub call: InstrRef,
    pub kind: LiteralKind,
}

impl LiteralArg {
    fn matches(self, f: &FunctionIr, site: &SiteKey, slot: usize) -> bool {
        let instruction = |at: InstrRef| f.block(at.block)?.instrs().get(at.index as usize);
        let Some(Instr::Call {
            site: actual, args, ..
        }) = instruction(self.call)
        else {
            return false;
        };
        if actual != site {
            return false;
        }
        match (self.kind, args.get(slot)) {
            (LiteralKind::String, Some(Operand::Const(ConstValue::Str(_)))) => true,
            (LiteralKind::DenseArray(at), Some(Operand::Local(local))) => matches!(
                instruction(at),
                Some(Instr::Alloc { dst, kind: AllocKind::Array(_) }) if dst == local
            ),
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceMap {
    pub definition: Option<Location>,
    pub points: BTreeMap<Point, Location>,
    /// Includes indexed sites for which no call instruction could be emitted.
    pub sites: BTreeMap<SiteKey, Location>,
    /// Direct require syntax, including non-emitted sites. Locations live in
    /// `sites`. External struct literals must supply this field or use
    /// `..SourceMap::default()` when constructing a partial map.
    pub requires: BTreeMap<SiteKey, RequireSite>,
    /// One origin decision per indexed direct request, including non-emitted calls.
    pub require_origins: BTreeMap<SiteKey, RequireOrigin>,
    /// Direct literals by classified site and unshifted argument position.
    pub literals: BTreeMap<SiteKey, BTreeMap<usize, LiteralArg>>,
    pub spread: BTreeMap<SiteKey, Vec<usize>>,
    pub non_literal_strings: BTreeSet<InstrRef>,
    pub captures: Vec<Location>,
    pub decorators: Vec<Location>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lowered {
    pub module: ModuleIr,
    pub symbols: Symbols,
    /// Async syntax for non-generator functions and arrows, excluding methods.
    pub declared_async: BTreeMap<SemanticKey, bool>,
    pub locations: BTreeMap<SemanticKey, SourceMap>,
}
pub type Outcome = Result<Lowered, UnknownCause>;

/// Each batch runs sequentially on one isolated worker. The role callback
/// receives the indexed target; computed calls still lower conservatively.
pub fn batch(
    files: &[(&RepoPath, &[u8])],
    classify: impl Fn(&Call) -> SiteKind + Send,
) -> Vec<Outcome> {
    frontend::worker(files, move |path, bytes| lower_one(path, bytes, &classify))
}

/// Lower one file on the calling worker. The caller supplies the
/// [worker stack budget](crate::frontend::WORKER_STACK_SIZE).
pub fn file_on_worker(
    path: &RepoPath,
    bytes: &[u8],
    classify: impl Fn(&Call) -> SiteKind,
) -> Outcome {
    frontend::recover(|| lower_one(path, bytes, classify))
}

fn lower_one(path: &RepoPath, bytes: &[u8], classify: impl Fn(&Call) -> SiteKind) -> Outcome {
    parse::with_index(path, bytes, |semantic, offset, mut symbols, bindings| {
        symbols.classify(&classify);
        lower_module(path, bytes, semantic, offset, symbols, bindings)
    })
}

pub fn file(path: &RepoPath, bytes: &[u8], classify: impl Fn(&Call) -> SiteKind + Send) -> Outcome {
    batch(&[(path, bytes)], classify)
        .pop()
        .ok_or(UnknownCause::FrontendPanic)?
}

struct CaptureOrigin {
    function: Option<NodeId>,
    region: Span,
    protected: bool,
}

struct Index<'s, 'a> {
    sem: &'s Semantic<'a>,
    offset: u32,
    lines: Vec<u32>,
    functions: BTreeMap<NodeId, SemanticKey>,
    calls: BTreeMap<NodeId, &'s Call>,
    deep: BTreeSet<NodeId>,
    direct_eval: BTreeSet<u32>,
    iteration_writes: BTreeSet<SymbolId>,
    capture_origins: BTreeMap<SymbolId, CaptureOrigin>,
}
impl Index<'_, '_> {
    fn location(&self, span: Span) -> Location {
        let start = span.start + self.offset;
        let line = self.lines.partition_point(|&i| i <= start);
        let beginning = self.lines.get(line.saturating_sub(1)).copied().unwrap_or(0);
        Location {
            start,
            end: span.end + self.offset,
            line: line as u32,
            column: start - beginning + 1,
        }
    }
    fn decorators(&self, id: NodeId) -> Vec<Location> {
        let nodes = self.sem.nodes();
        let params = match nodes.kind(id) {
            AstKind::Function(f) => &f.params,
            AstKind::ArrowFunctionExpression(f) => &f.params,
            _ => return Vec::new(),
        };
        let mut spans = Vec::new();
        for p in &params.items {
            spans.extend(p.decorators.iter().map(|d| d.span));
        }
        if let Some(rest) = &params.rest {
            spans.extend(rest.decorators.iter().map(|d| d.span));
        }
        // Only the member's own function, never a callback inside its body.
        let mut ancestors = nodes.ancestor_kinds(id).skip_while(|kind| {
            matches!(
                kind,
                AstKind::ParenthesizedExpression(_)
                    | AstKind::TSAsExpression(_)
                    | AstKind::TSSatisfiesExpression(_)
                    | AstKind::TSNonNullExpression(_)
                    | AstKind::TSTypeAssertion(_)
            )
        });
        let member = match ancestors.next() {
            Some(AstKind::MethodDefinition(m)) if m.value.node_id.get() == id => {
                Some(&m.decorators)
            }
            Some(AstKind::PropertyDefinition(p))
                if p.value
                    .as_ref()
                    .is_some_and(|v| v.get_inner_expression().span() == nodes.kind(id).span()) =>
            {
                Some(&p.decorators)
            }
            Some(AstKind::AccessorProperty(p))
                if p.value
                    .as_ref()
                    .is_some_and(|v| v.get_inner_expression().span() == nodes.kind(id).span()) =>
            {
                Some(&p.decorators)
            }
            _ => None,
        };
        if let Some(decorators) = member {
            spans.extend(decorators.iter().map(|d| d.span));
            if let Some(AstKind::Class(class)) = ancestors.find(|k| matches!(k, AstKind::Class(_)))
            {
                spans.extend(class.decorators.iter().map(|d| d.span));
            }
        }
        spans.sort_by_key(|s| s.start);
        spans.into_iter().map(|s| self.location(s)).collect()
    }

    fn symbol(&self, ident: &IdentifierReference<'_>) -> Option<SymbolId> {
        self.sem
            .scoping()
            .get_reference(ident.reference_id.get()?)
            .symbol_id()
    }
}

pub(crate) type Members = BTreeMap<SiteKey, (SiteKey, String)>;

pub(crate) fn file_with_members(
    path: &RepoPath,
    bytes: &[u8],
    classify: impl Fn(&Call) -> SiteKind + Send,
) -> Result<(Lowered, Members), UnknownCause> {
    frontend::worker(&[(path, bytes)], move |path, bytes| {
        lower_with_syntax(path, bytes, &classify).map(|(out, syntax)| (out, syntax.members))
    })
    .pop()
    .ok_or(UnknownCause::FrontendPanic)?
}

#[derive(Default)]
pub(crate) struct ResolutionSyntax {
    pub members: Members,
    pub identifiers: BTreeSet<SiteKey>,
}

pub(crate) fn resolution_on_worker(
    path: &RepoPath,
    bytes: &[u8],
    classify: impl Fn(&Call) -> SiteKind,
) -> Result<(Lowered, ResolutionSyntax), UnknownCause> {
    frontend::recover(|| lower_with_syntax(path, bytes, classify))
}

fn lower_with_syntax(
    path: &RepoPath,
    bytes: &[u8],
    classify: impl Fn(&Call) -> SiteKind,
) -> Result<(Lowered, ResolutionSyntax), UnknownCause> {
    parse::with_index(path, bytes, |sem, offset, mut symbols, bindings| {
        symbols.classify(classify);
        let mut syntax = ResolutionSyntax::default();
        let lowered = lower_indexed(
            path,
            bytes,
            sem,
            offset,
            symbols,
            bindings,
            Some(&mut syntax),
        )?;
        Ok((lowered, syntax))
    })
}

fn lower_module(
    path: &RepoPath,
    bytes: &[u8],
    sem: &Semantic<'_>,
    offset: u32,
    symbols: Symbols,
    bindings: &super::scope::Bindings,
) -> Outcome {
    lower_indexed(path, bytes, sem, offset, symbols, bindings, None)
}

fn lower_indexed(
    path: &RepoPath,
    bytes: &[u8],
    sem: &Semantic<'_>,
    offset: u32,
    symbols: Symbols,
    bindings: &super::scope::Bindings,
    mut syntax: Option<&mut ResolutionSyntax>,
) -> Outcome {
    let mut lines = vec![0];
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\n'
            || (b == b'\r' && bytes.get(i + 1) != Some(&b'\n'))
            || (i >= 2 && matches!(b, 0xa8 | 0xa9) && bytes.get(i - 2..i) == Some(&[0xe2, 0x80]))
        {
            lines.push(i as u32 + 1);
        }
    }
    let mut index = Index {
        sem,
        offset,
        lines,
        functions: BTreeMap::new(),
        calls: BTreeMap::new(),
        deep: BTreeSet::new(),
        direct_eval: BTreeSet::new(),
        iteration_writes: BTreeSet::new(),
        capture_origins: BTreeMap::new(),
    };
    let mut functions = symbols.functions.iter();
    let mut calls = symbols.calls.iter();
    let mut declared_async = BTreeMap::new();
    let mut locations = BTreeMap::new();
    let nodes = sem.nodes();
    // Match the A7a traversal by node identity, not start byte (f()() shares one).
    for (id, node) in nodes.iter_enumerated() {
        match node.kind() {
            AstKind::Function(f) if f.body.is_none() || f.declare => continue,
            AstKind::Program(_) | AstKind::Function(_) | AstKind::ArrowFunctionExpression(_) => {
                let key = functions
                    .next()
                    .ok_or(UnknownCause::UnsupportedConstruct)?
                    .key
                    .clone();
                let asynchronous = match node.kind() {
                    AstKind::Function(f)
                        if !f.generator
                            && !matches!(
                                nodes.parent_kind(id),
                                AstKind::MethodDefinition(_) | AstKind::ObjectMethodProperty(_)
                            ) =>
                    {
                        Some(f.r#async)
                    }
                    AstKind::ArrowFunctionExpression(f) => Some(f.r#async),
                    _ => None,
                };
                if let Some(value) = asynchronous {
                    declared_async.insert(key.clone(), value);
                }
                index.functions.insert(id, key.clone());
                locations.insert(
                    key,
                    SourceMap {
                        definition: Some(index.location(node.kind().span())),
                        ..SourceMap::default()
                    },
                );
                continue;
            }
            AstKind::VariableDeclaration(v) => index.record_capture_origins(id, v),
            AstKind::ForInStatement(f) => index.record_iteration_write(&f.left),
            AstKind::ForOfStatement(f) => index.record_iteration_write(&f.left),
            AstKind::CallExpression(_) | AstKind::NewExpression(_) => {
                let call = calls.next().ok_or(UnknownCause::UnsupportedConstruct)?;
                let map = locations
                    .get_mut(call.site.function())
                    .ok_or(UnknownCause::UnsupportedConstruct)?;
                map.sites
                    .insert(call.site.clone(), index.location(node.kind().span()));
                let args = match node.kind() {
                    AstKind::CallExpression(c) => {
                        if let Some(request) = require::inspect(c, sem) {
                            // A sequence ending in an identifier can produce the
                            // same operand as the identifier itself.
                            if let Some(extra) = syntax.as_deref_mut()
                                && let [arg] = c.arguments.as_slice()
                                && matches!(
                                    arg.as_expression().map(Expression::get_inner_expression),
                                    Some(Expression::Identifier(_))
                                )
                            {
                                extra.identifiers.insert(call.site.clone());
                            }
                            let origin =
                                request.origin(bindings.loader_scope_clear(sem.nodes(), id));
                            map.require_origins.insert(call.site.clone(), origin);
                            map.requires.insert(call.site.clone(), request);
                        }
                        &c.arguments
                    }
                    AstKind::NewExpression(n) => &n.arguments,
                    _ => return Err(UnknownCause::UnsupportedConstruct),
                };
                for (i, arg) in args.iter().enumerate() {
                    if matches!(arg, Argument::SpreadElement(_)) {
                        map.spread.entry(call.site.clone()).or_default().push(i);
                    }
                }
                // Index once, including nested bodies and parameter defaults
                // that may never be lowered. Never inspect argument text.
                if let AstKind::CallExpression(c) = node.kind()
                    && !c.optional
                    && let Expression::Identifier(i) = c.callee.get_inner_expression()
                    && i.name.as_str() == "eval"
                    && index.symbol(i).is_none()
                {
                    index.direct_eval.insert(c.span.start);
                }
                index.calls.insert(id, call);
            }
            _ => {}
        }
        // Count edges below the nearest function (or Program), resetting for
        // nested functions. Never recurse into an over-budget AST.
        for (depth, parent) in nodes.ancestor_ids(id).enumerate() {
            if index.functions.contains_key(&parent) {
                if depth >= 64 {
                    index.deep.insert(parent);
                }
                break;
            }
        }
    }
    if functions.next().is_some() || calls.next().is_some() {
        return Err(UnknownCause::UnsupportedConstruct);
    }
    if let Some(syntax) = syntax {
        require::link_members(&index, &locations, &mut syntax.members);
    }
    let mut lowered = Vec::new();
    let mut coverage = ModuleCoverage::default();
    for (&id, key) in &index.functions {
        let kind = nodes.kind(id);
        let map = locations
            .get_mut(key)
            .ok_or(UnknownCause::UnsupportedConstruct)?;
        if let AstKind::Program(program) = kind
            && map.sites.is_empty()
            && !program.body.iter().any(flow::executable)
        {
            continue;
        }
        if index.deep.contains(&id) {
            coverage
                .not_lowered
                .insert(key.clone(), UnknownCause::DepthCap);
            continue;
        }
        map.decorators = index.decorators(id);
        if !map.decorators.is_empty() {
            coverage
                .not_lowered
                .insert(key.clone(), UnknownCause::UnmodeledDecorator);
            continue;
        }
        let mut cx = Context::new(&index, key.clone(), map);
        if let Err((reason, span)) = cx.body(kind) {
            // Retain evaluated effects (especially closure escapes). An error
            // can interrupt a choice between allocating its arms and closing
            // the join. No open path may continue past the unsupported site.
            while let Some(block) = cx.open.pop_first() {
                cx.block = Some(block);
                cx.end(Terminator::Unknown(reason), span);
            }
        }
        let function = cx
            .builder
            .finish()
            .map_err(|_| UnknownCause::UnsupportedConstruct)?;
        map.literals.retain(|site, args| {
            args.retain(|&slot, arg| arg.matches(&function, site, slot));
            !args.is_empty()
        });
        lowered.push(function);
    }
    let imports = symbols
        .imports
        .iter()
        .map(|(local, i)| ImportBinding {
            local: local.clone(),
            specifier: i.specifier.clone(),
            imported: match i.imported_name.as_deref() {
                None => ImportedName::Namespace,
                Some("default") => ImportedName::Default,
                Some(n) => ImportedName::Named(n.into()),
            },
        })
        .collect();
    let module = ModuleIr::new(path.clone(), lowered, imports, coverage)
        .map_err(|_| UnknownCause::UnsupportedConstruct)?;
    Ok(Lowered {
        module,
        symbols,
        declared_async,
        locations,
    })
}

type Build<T> = Result<T, (Reason, Span)>;
#[derive(Clone, PartialEq)]
enum VarTarget {
    Undefined,
    Closure(SemanticKey),
    Dynamic,
}

struct Context<'b, 's, 'a> {
    index: &'b Index<'s, 'a>,
    map: &'b mut SourceMap,
    builder: FunctionBuilder,
    locals: BTreeMap<SymbolId, LocalId>,
    block: Option<BlockId>,
    lengths: BTreeMap<BlockId, u32>,
    open: BTreeSet<BlockId>,
    defined: BTreeSet<LocalId>,
    // An opaque catch value stays unreadable if any incoming path still
    // carries it. Only a successful write can remove it from that path.
    opaque: BTreeMap<BlockId, BTreeSet<LocalId>>,
    captured: BTreeSet<LocalId>,
    labels: BTreeMap<String, usize>,
    frames: Vec<flow::JumpFrame>,
    handlers: Vec<flow::Handler>,
    regions: BTreeMap<BlockId, (Vec<u32>, BlockId)>,
    // Forward edges carry var targets. Repeated regions invalidate changing
    // targets before their first instruction is lowered.
    vars: BTreeMap<BlockId, BTreeMap<LocalId, VarTarget>>,
}
impl<'b, 's, 'a> Context<'b, 's, 'a> {
    fn new(index: &'b Index<'s, 'a>, key: SemanticKey, map: &'b mut SourceMap) -> Self {
        let builder = FunctionBuilder::new(key);
        Self {
            index,
            map,
            block: Some(builder.entry()),
            open: BTreeSet::from([builder.entry()]),
            defined: BTreeSet::new(),
            opaque: BTreeMap::new(),
            captured: BTreeSet::new(),
            labels: BTreeMap::new(),
            frames: Vec::new(),
            handlers: Vec::new(),
            regions: BTreeMap::new(),
            vars: BTreeMap::new(),
            builder,
            locals: BTreeMap::new(),
            lengths: BTreeMap::new(),
        }
    }
    fn new_block(&mut self) -> BlockId {
        let id = self.builder.block();
        self.open.insert(id);
        id
    }
    fn emit(&mut self, instr: Instr, span: Span) -> Build<InstrRef> {
        let fallible = instr.fallible();
        self.emit_marked(instr, fallible, span)
    }
    // Inside a protected region every instruction that can fail at run time
    // is a failure point (a null or undefined base, or unmodeled code that
    // throws), not only calls and awaits. Iterator cleanup is the exception:
    // it is emitted on the way to a handler and keeps today's shape.
    fn emit_marked(&mut self, instr: Instr, fallible: bool, span: Span) -> Build<InstrRef> {
        let block = self.block.ok_or((Reason::ControlFlow, span))?;
        // Closure allocations escape a value but JS captures a live slot.
        // Stop on its next definition, including declaration initializers
        // and redeclarations. IR emission order includes actual hoisting.
        if instr.dst().is_some_and(|dst| self.captured.contains(&dst)) {
            return Err((Reason::Expression, span));
        }
        let fallible = fallible && !self.handlers.is_empty();
        let n = self.lengths.entry(block).or_default();
        let at = InstrRef { block, index: *n };
        *n += 1;
        if fallible {
            self.mark_failure(at, span)?;
        }
        self.map
            .points
            .insert(Point::Instr(at), self.index.location(span));
        if let Some(dst) = instr.dst() {
            for frame in &mut self.frames {
                frame.writes.insert(dst);
            }
            self.defined.insert(dst);
            if let Some(slots) = self.opaque.get_mut(&block) {
                slots.remove(&dst);
            }
            if let Some(state) = self.vars.get_mut(&block)
                && let Some(value) = state.get_mut(&dst)
            {
                *value = match &instr {
                    Instr::Alloc {
                        kind: AllocKind::Closure { func, .. },
                        ..
                    } => VarTarget::Closure(func.clone()),
                    Instr::Assign {
                        src: Operand::Const(ConstValue::Undefined),
                        ..
                    } => VarTarget::Undefined,
                    _ => VarTarget::Dynamic,
                };
            }
        }
        self.builder.push(block, instr);
        Ok(at)
    }
    fn end(&mut self, term: Terminator, span: Span) {
        self.finish_region(span);
        self.terminate(term, span);
    }
    fn merge_inputs(
        &mut self,
        next: BlockId,
        slots: Option<&BTreeSet<LocalId>>,
        values: Option<&BTreeMap<LocalId, VarTarget>>,
    ) {
        // Back edges cannot introduce an opaque value into a live outer
        // binding. Only a new catch entry introduces one, in its own scope.
        if !self.open.contains(&next) {
            return;
        }
        if let Some(slots) = slots.filter(|s| !s.is_empty()) {
            self.opaque.entry(next).or_default().extend(slots);
        }
        if let Some(values) = values {
            let entry = self.vars.entry(next).or_default();
            for (&slot, target) in values {
                let prior = entry.entry(slot).or_insert_with(|| target.clone());
                if prior != target {
                    *prior = VarTarget::Dynamic;
                }
            }
        }
    }
    fn terminate(&mut self, term: Terminator, span: Span) {
        if let Some(block) = self.block.take() {
            self.map
                .points
                .insert(Point::Terminator(block), self.index.location(span));
            self.open.remove(&block);
            // Exceptional inputs were merged at each mark, before its result.
            let slots = self.opaque.remove(&block);
            let values = self.vars.remove(&block);
            let mut propagate = |next| self.merge_inputs(next, slots.as_ref(), values.as_ref());
            match &term {
                Terminator::Branch { then_, else_, .. } => {
                    propagate(*then_);
                    propagate(*else_);
                }
                Terminator::Goto(next) | Terminator::Region { normal: next, .. } => {
                    propagate(*next)
                }
                _ => {}
            }
            self.builder.terminate(block, term);
        }
    }
    fn bind(&mut self, b: &BindingIdentifier<'_>) -> Build<LocalId> {
        let symbol = b.symbol_id.get().ok_or((Reason::Expression, b.span))?;
        Ok(self.bind_symbol(symbol, b))
    }
    fn bind_symbol(&mut self, symbol: SymbolId, b: &BindingIdentifier<'_>) -> LocalId {
        *self
            .locals
            .entry(symbol)
            .or_insert_with(|| self.builder.local(b.name.as_str()))
    }
    fn readable(&self, slot: LocalId) -> bool {
        self.defined.contains(&slot)
            && !self
                .block
                .and_then(|b| self.opaque.get(&b))
                .is_some_and(|slots| slots.contains(&slot))
    }
    fn local(&self, i: &IdentifierReference<'_>) -> Build<Option<LocalId>> {
        let local = self
            .index
            .symbol(i)
            .and_then(|symbol| self.locals.get(&symbol))
            .copied();
        if local.is_some_and(|slot| !self.readable(slot)) {
            return Err((Reason::ControlFlow, i.span));
        }
        Ok(local)
    }
}
