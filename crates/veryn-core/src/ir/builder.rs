//! Building and validating a [`FunctionIr`].

use super::{
    AllocKind, Block, BlockId, Callee, FunctionIr, Instr, InstrRef, IrError, LocalId, LocalName,
    Operand, Point, Terminator, UnsupportedSite, index_u32,
};
use super::{Finalizer, FinalizerId, PendingKind};
use crate::id::SemanticKey;

/// Builds one function. Misuse (an unknown block, a second terminator) is recorded and
/// reported by [`FunctionBuilder::finish`], so building code needs no error plumbing.
///
/// Block 0, the entry, exists from the start.
#[derive(Debug)]
pub struct FunctionBuilder {
    key: SemanticKey,
    locals: Vec<LocalName>,
    params: Vec<LocalId>,
    blocks: Vec<(Vec<Instr>, Option<Terminator>)>,
    finalizers: Vec<Finalizer>,
    deferred_exits: Vec<BlockId>,
    error: Option<IrError>,
}

impl FunctionBuilder {
    /// Starts a function with an empty entry block.
    pub fn new(key: SemanticKey) -> Self {
        Self {
            key,
            locals: Vec::new(),
            params: Vec::new(),
            blocks: vec![(Vec::new(), None)],
            finalizers: Vec::new(),
            deferred_exits: Vec::new(),
            error: None,
        }
    }

    /// The entry block.
    pub fn entry(&self) -> BlockId {
        BlockId(0)
    }

    /// Declares the next parameter as a new local.
    pub fn param(&mut self, name: &str) -> LocalId {
        let local = self.local(name);
        self.params.push(local);
        local
    }

    /// Declares an existing local as the next parameter.
    pub fn param_local(&mut self, local: LocalId) {
        self.params.push(local);
    }

    /// Declares a source-named local.
    pub fn local(&mut self, name: &str) -> LocalId {
        self.declare(LocalName::Source(name.to_owned()))
    }

    /// Declares a temporary. It must be defined exactly once.
    pub fn temp(&mut self) -> LocalId {
        self.declare(LocalName::Temp)
    }

    /// Adds an empty block.
    pub fn block(&mut self) -> BlockId {
        let id = BlockId(index_u32(self.blocks.len()));
        self.blocks.push((Vec::new(), None));
        id
    }

    /// Declare a body including the entry and excluding nested bodies.
    pub fn finalizer(
        &mut self,
        entry: BlockId,
        body: impl IntoIterator<Item = BlockId>,
    ) -> FinalizerId {
        let id = FinalizerId(index_u32(self.finalizers.len()));
        let mut body: Vec<_> = body.into_iter().collect();
        body.sort();
        self.finalizers.push(Finalizer { entry, body });
        id
    }
    /// Suspend this action and transfer to the shared body.
    pub fn enter_finally(
        &mut self,
        block: BlockId,
        finalizer: FinalizerId,
        kind: PendingKind,
        resume: BlockId,
    ) -> &mut Self {
        let Some(f) = self.finalizers.get(finalizer.index()) else {
            self.fail(IrError::InvalidFinalizer(finalizer.0));
            return self;
        };
        self.terminate(
            block,
            Terminator::EnterFinally {
                finalizer,
                kind,
                resume,
                entry: f.entry,
            },
        )
    }
    /// Resume the pending action. Site enumeration is deferred until finish.
    pub fn exit_finally(&mut self, block: BlockId, finalizer: FinalizerId) -> &mut Self {
        self.deferred_exits.push(block);
        self.terminate(
            block,
            Terminator::ExitFinally {
                finalizer,
                resumes: Default::default(),
            },
        )
    }

    /// Appends an instruction to a block.
    pub fn push(&mut self, block: BlockId, instr: Instr) -> &mut Self {
        match self.blocks.get_mut(block.index()) {
            Some((instrs, _)) => instrs.push(instr),
            None => self.fail(IrError::NoSuchBlock(block.0)),
        }
        self
    }

    /// Sets a block's terminator.
    pub fn terminate(&mut self, block: BlockId, term: Terminator) -> &mut Self {
        match self.blocks.get_mut(block.index()) {
            Some((_, slot @ None)) => *slot = Some(term),
            Some((_, Some(_))) => self.fail(IrError::Reterminated(block.0)),
            None => self.fail(IrError::NoSuchBlock(block.0)),
        }
        self
    }

    /// Validates the function and computes its unsupported sites and coverage.
    pub fn finish(self) -> Result<FunctionIr, IrError> {
        if let Some(error) = self.error {
            return Err(error);
        }
        let Self {
            key,
            locals,
            params,
            finalizers,
            deferred_exits,
            blocks,
            ..
        } = self;
        if u32::try_from(locals.len()).is_err() || u32::try_from(blocks.len()).is_err() {
            return Err(IrError::TooLarge);
        }
        let mut finished = Vec::with_capacity(blocks.len());
        for (index, (instrs, term)) in blocks.into_iter().enumerate() {
            let term = term.ok_or(IrError::Unterminated(index_u32(index)))?;
            if u32::try_from(instrs.len()).is_err() {
                return Err(IrError::TooLarge);
            }
            finished.push(Block { instrs, term });
        }
        let mut check = Check {
            locals: &locals,
            blocks: finished.len(),
            finalizer_count: finalizers.len(),
            key: &key,
            block_id: BlockId(0),
            index: 0,
            results: super::completion::Results::collect(&finished)?,
        };
        for name in &locals {
            if matches!(name, LocalName::Source(text) if text.is_empty()) {
                return Err(IrError::EmptyName);
            }
        }
        let mut seen_params = vec![false; locals.len()];
        for param in &params {
            check.local(*param)?;
            let slot = &mut seen_params[param.index()];
            if *slot {
                return Err(IrError::DuplicateParam(param.0));
            }
            *slot = true;
        }
        let mut definitions = vec![0_usize; locals.len()];
        let mut unsupported = Vec::new();
        for (block_index, block) in finished.iter().enumerate() {
            let block_id = BlockId(index_u32(block_index));
            check.block_id = block_id;
            for (index, instr) in block.instrs.iter().enumerate() {
                check.index = index;
                check.instr(instr)?;
                if let Some(dst) = instr.dst() {
                    definitions[dst.index()] += 1;
                }
                if let Instr::Unsupported { reason, .. } = instr {
                    unsupported.push(UnsupportedSite {
                        at: Point::Instr(InstrRef {
                            block: block_id,
                            index: index_u32(index),
                        }),
                        reason: *reason,
                    });
                }
            }
            check.index = block.instrs.len();
            check.terminator(&block.term)?;
            if let Terminator::Unknown(reason) = block.term {
                unsupported.push(UnsupportedSite {
                    at: Point::Terminator(block_id),
                    reason,
                });
            }
        }
        for (index, name) in locals.iter().enumerate() {
            if *name == LocalName::Temp && (definitions[index] != 1 || seen_params[index]) {
                return Err(IrError::TempDefinitions(
                    index_u32(index),
                    definitions[index] + usize::from(seen_params[index]),
                ));
            }
        }
        if finalizers.is_empty() {
            check.results.validate(&finished, &locals)?;
        } else {
            super::finally::validate(
                &finalizers,
                &mut finished,
                &deferred_exits,
                &locals,
                check.results,
            )?;
        }
        let blocks = finished.into_iter().map(normalize).collect();
        Ok(FunctionIr {
            finalizers,
            key,
            locals,
            params,
            blocks,
            unsupported,
        })
    }

    fn declare(&mut self, name: LocalName) -> LocalId {
        let id = LocalId(index_u32(self.locals.len()));
        self.locals.push(name);
        id
    }

    fn fail(&mut self, error: IrError) {
        self.error.get_or_insert(error);
    }
}

/// Sorts and deduplicates closure captures, the one place where the order a frontend
/// happened to collect something has no meaning.
fn normalize(mut block: Block) -> Block {
    for instr in &mut block.instrs {
        if let Instr::Alloc {
            kind: AllocKind::Closure { captures, .. },
            ..
        } = instr
        {
            captures.sort();
            captures.dedup();
        }
    }
    block
}

/// Reference checks against one function under construction.
struct Check<'a> {
    locals: &'a [LocalName],
    blocks: usize,
    finalizer_count: usize,
    key: &'a SemanticKey,
    block_id: BlockId,
    index: usize,
    results: super::completion::Results,
}

impl Check<'_> {
    fn local(&self, local: LocalId) -> Result<(), IrError> {
        if local.index() < self.locals.len() {
            Ok(())
        } else {
            Err(IrError::NoSuchLocal(local.0))
        }
    }

    fn block(&self, block: BlockId) -> Result<(), IrError> {
        if block.index() < self.blocks {
            Ok(())
        } else {
            Err(IrError::NoSuchBlock(block.0))
        }
    }

    fn read(&mut self, local: LocalId) -> Result<(), IrError> {
        self.local(local)?;
        self.results.read(self.block_id, self.index, local);
        Ok(())
    }

    fn operand(&mut self, operand: &Operand) -> Result<(), IrError> {
        match operand {
            Operand::Local(local) => self.read(*local),
            Operand::Const(_) | Operand::This => Ok(()),
        }
    }

    fn operands<'o>(
        &mut self,
        operands: impl IntoIterator<Item = &'o Operand>,
    ) -> Result<(), IrError> {
        operands
            .into_iter()
            .try_for_each(|operand| self.operand(operand))
    }

    fn instr(&mut self, instr: &Instr) -> Result<(), IrError> {
        if let Some(dst) = instr.dst() {
            self.local(dst)?;
        }
        match instr {
            Instr::Assign { src, .. } | Instr::IsNullish { src, .. } | Instr::Await { src, .. } => {
                self.operand(src)
            }
            Instr::Call {
                callee, args, site, ..
            } => {
                if site.function() != self.key {
                    return Err(IrError::ForeignSite);
                }
                match callee {
                    Callee::Opaque {
                        receiver: Some(receiver),
                        ..
                    } => self.operand(receiver)?,
                    Callee::Dynamic(target) => self.operand(target)?,
                    Callee::Import { .. } | Callee::Local(_) | Callee::Opaque { .. } => {}
                }
                self.operands(args)
            }
            Instr::FieldRead { obj, .. } => self.operand(obj),
            Instr::FieldWrite { obj, val, .. } => self.operands([obj, val]),
            Instr::Alloc { kind, .. } => match kind {
                AllocKind::Object => Ok(()),
                AllocKind::Array(elements) => self.operands(elements),
                AllocKind::Closure { captures, .. } => {
                    captures.iter().try_for_each(|local| self.read(*local))
                }
            },
            Instr::Unsupported { operands, .. } => self.operands(operands),
        }
    }

    fn terminator(&mut self, term: &Terminator) -> Result<(), IrError> {
        match term {
            Terminator::EnterFinally { finalizer, .. }
            | Terminator::ExitFinally { finalizer, .. }
                if self.finalizer_count <= finalizer.index() =>
            {
                Err(IrError::InvalidFinalizer(finalizer.0))
            }
            Terminator::EnterFinally { resume, .. } => self.block(*resume),
            Terminator::ExitFinally { .. } => Ok(()),
            Terminator::Goto(target) => self.block(*target),
            Terminator::Completion { normal, unwind }
            | Terminator::Region { normal, unwind, .. } => {
                self.block(*normal)?;
                self.block(*unwind)
            }
            Terminator::Branch { cond, then_, else_ } => {
                self.operand(cond)?;
                self.block(*then_)?;
                self.block(*else_)
            }
            Terminator::Return(value) => value.iter().try_for_each(|value| self.operand(value)),
            Terminator::Throw(value) => self.operand(value),
            Terminator::Unknown(_) => Ok(()),
        }
    }
}
