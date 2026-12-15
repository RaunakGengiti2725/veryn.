//! Language-neutral IR (IMPLEMENTATION_PLAN.md §7.3, §10 A5).
//!
//! A function is a control-flow graph of basic blocks over *mutable named locals*. It is
//! not in SSA form: values, copy propagation, phis, and `Proj` epochs are computed later by
//! `veryn-verify::vn` (§7.4). Every frontend (TS/JS in A7, Python in A13) lowers onto these
//! types and nothing else; there is deliberately no language-specific variant.
//!
//! - Instructions: [`Instr`] (`Assign`, `Call`, `Await`, `FieldRead`, `FieldWrite`, `Alloc`,
//!   `Unsupported`).
//! - Terminators: [`Terminator`] (`Goto`, `Branch`, `Completion`, `Region`, `EnterFinally`, `ExitFinally`, `Return`, `Throw`, `Unknown`).
//! - Operands: [`Operand`] (`Local`, `Const`, `This`).
//!
//! Functions are built with [`FunctionBuilder`], which validates the graph and computes the
//! function's coverage and unsupported sites, so neither can disagree with the body. The
//! text form ([`FunctionIr`]'s `Display`) is deterministic: it depends only on block and
//! instruction order and on the names in the function, never on builder call order or
//! addresses.

mod builder;
mod completion;
mod finally;
pub use finally::{Finalizer, FinalizerId, PendingKind};
mod print;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use crate::evidence::UnknownCause;
use crate::id::{RepoPath, SemanticKey, SiteKey};

pub use builder::FunctionBuilder;
pub use print::{
    ConstText, FieldText, InstrText, Names, Naming, Quoted, TerminatorText, coverage_text,
    reason_text,
};

/// A basic block of one function. Block 0 is always the entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockId(u32);

impl BlockId {
    /// The block's position in [`FunctionIr::blocks`].
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// A local variable or temporary of one function: an index into [`FunctionIr::locals`].
/// A runtime handle, never an identity (I3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalId(u32);

impl LocalId {
    /// The local's position in [`FunctionIr::locals`].
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// One instruction's position: its block and its index within the block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InstrRef {
    /// The enclosing block.
    pub block: BlockId,
    /// The 0-based index within the block.
    pub index: u32,
}

/// How a local is named.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LocalName {
    /// A source variable or parameter. Several locals may share a source name (shadowing in
    /// nested scopes); they are still distinct locals.
    Source(String),
    /// A compiler temporary. Each temporary is defined exactly once.
    Temp,
}

/// A literal. Numbers keep their source text, so no float ever enters the IR or its output
/// (§7.3). String literals keep their text for SQL extraction.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ConstValue {
    /// A string literal's value (escapes already decoded by the frontend).
    Str(String),
    /// A numeric literal's source text, for example `0x1F` or `1e3`.
    Num(String),
    /// A boolean literal.
    Bool(bool),
    /// The null value (`null`, `None`).
    Null,
    /// The undefined value of languages that distinguish it from null.
    Undefined,
}

/// An instruction or terminator input.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Operand {
    /// The current value of a local.
    Local(LocalId),
    /// A literal.
    Const(ConstValue),
    /// The receiver of the enclosing function, where the language has an implicit one.
    /// Explicit receivers (a first parameter) are ordinary locals.
    This,
}

/// A field (property, attribute) name. Read and written as opaque text: the IR assigns it
/// no meaning beyond equality.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Field(String);

impl Field {
    /// A field name.
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    /// The name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Why a call target is opaque (§7.3, callee resolution).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OpaqueReason {
    /// A name that resolves to no local or import binding.
    UnresolvedGlobal,
    /// A method called on a value that is not an import binding.
    MethodOnValue,
}

/// What a call invokes (§7.3, callee resolution).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Callee {
    /// A member of an import binding. A namespace import's member is the imported name; a
    /// default import is named `default`.
    Import {
        /// The module specifier as written.
        specifier: String,
        /// The imported name.
        imported_name: String,
        /// Members selected below the imported name, outermost first (`db.query` imports
        /// `db` with path `[query]`).
        member_path: Vec<Field>,
    },
    /// A function defined in this repository. Opaque until A12.
    Local(SemanticKey),
    /// A target that can't be resolved statically.
    Opaque {
        /// Why it is opaque.
        reason: OpaqueReason,
        /// The name as written (a global name or a method name). Display and site hints
        /// only.
        name: String,
        /// The receiver of a method call. It is an input of the call like any argument, so
        /// value numbering can escape and clobber it. `None` for a plain global.
        receiver: Option<Operand>,
    },
    /// A computed target: the value produced by an `Unsupported` read (`ComputedCallee`).
    Dynamic(Operand),
}

/// What an allocation creates (§7.3).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AllocKind {
    /// An empty object. Literal fields are lowered as following `FieldWrite`s.
    Object,
    /// An array of the given elements, in order.
    Array(Vec<Operand>),
    /// A closure over a function defined in this repository.
    Closure {
        /// The closure's function.
        func: SemanticKey,
        /// The enclosing function's locals the closure captures, sorted and deduplicated by
        /// the builder.
        captures: Vec<LocalId>,
    },
}

/// Why a construct is unsupported. Every reason is a language-neutral description of a
/// construct, never a construct's spelling in one language.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UnsupportedReason {
    /// A call target computed from a non-literal key.
    ComputedCallee,
    /// A member read with a non-literal key.
    ComputedRead,
    /// A member write with a non-literal key.
    ComputedWrite,
    /// A call with an argument spread from a sequence or mapping into parameters. Operands:
    /// the callee value, if any, then every argument value.
    SpreadArgument,
    /// A call with an argument passed by parameter name. Operands: the callee value, if
    /// any, then every argument value.
    NamedArgument,
    /// Destructuring or tuple unpacking.
    Destructuring,
    /// Exception handlers and cleanup clauses (needs exception edges; A10a).
    ExceptionHandling,
    /// A scoped resource whose exit hook runs on every path and may swallow exceptions.
    ScopedResource,
    /// Generators, `yield`, and other resumable bodies.
    Generator,
    /// Evaluation of code built at run time.
    DynamicCode,
    /// Any other control flow the frontend doesn't lower.
    ControlFlow,
    /// Any other expression the frontend doesn't lower.
    Expression,
    /// A read of a binding captured from an enclosing function or the module that is never
    /// written; it runs no code and writes no state. Operands: none.
    CapturedRead,
    /// A step of a loop over a collection: the test for a next element, the read of that
    /// element, or the close on an early exit. Operands: the collection. Only the loop's
    /// own steps have this reason, never a call in its body or an explicit iterator call.
    Iteration,
    /// An operator whose result is always a primitive value, never an object. Operands:
    /// the values whose own conversion it may run.
    Operator,
}

impl UnsupportedReason {
    /// The unknown cause an obligation reached by this construct carries (§6.3).
    pub fn unknown_cause(self) -> UnknownCause {
        match self {
            Self::ComputedCallee | Self::DynamicCode => UnknownCause::DynamicCall,
            _ => UnknownCause::UnsupportedConstruct,
        }
    }
}

/// One instruction (§7.3). Operands are evaluated left to right, callee before arguments,
/// object before field.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Instr {
    /// `dst = src`.
    Assign {
        /// The local assigned.
        dst: LocalId,
        /// The value assigned.
        src: Operand,
    },
    /// `dst = callee(args)`. May throw; without exception edges a throw leaves the function.
    Call {
        /// The local receiving the result.
        dst: LocalId,
        /// The target.
        callee: Callee,
        /// Positional arguments, in order.
        args: Vec<Operand>,
        /// The call's persistent site identity; its function is this function's key.
        site: SiteKey,
    },
    /// `dst = await src`: a suspension point.
    Await {
        /// The local receiving the settled value.
        dst: LocalId,
        /// The awaited value.
        src: Operand,
    },
    /// Pure test for null or undefined. Runs no user code.
    IsNullish {
        /// The fresh boolean result.
        dst: LocalId,
        /// The value tested.
        src: Operand,
    },
    /// `dst = obj.field`.
    FieldRead {
        /// The local receiving the field's value.
        dst: LocalId,
        /// The object read.
        obj: Operand,
        /// The field read.
        field: Field,
    },
    /// `obj.field = val`.
    FieldWrite {
        /// The object written.
        obj: Operand,
        /// The field written.
        field: Field,
        /// The value stored.
        val: Operand,
    },
    /// `dst = <new allocation>`.
    Alloc {
        /// The local receiving the new value.
        dst: LocalId,
        /// What is allocated.
        kind: AllocKind,
    },
    /// A construct the frontend doesn't lower. Its operands are its inputs; `dst`, when
    /// present, receives an opaque result. Marks the function `Partial` (§7.12).
    Unsupported {
        /// The local receiving the opaque result, if the construct is an expression.
        dst: Option<LocalId>,
        /// Why it is unsupported.
        reason: UnsupportedReason,
        /// The construct's inputs, in evaluation order.
        operands: Vec<Operand>,
    },
}

impl Instr {
    /// Whether this instruction can fail at run time, and so may carry a
    /// completion or region mark (§7.3). A call or await can throw or
    /// reject; a field read or write can throw on a null or undefined base;
    /// an unsupported construct may run code that throws. Only a copy and an
    /// allocation of plain operands never fail.
    pub fn fallible(&self) -> bool {
        match self {
            Self::Call { .. }
            | Self::Await { .. }
            | Self::FieldRead { .. }
            | Self::FieldWrite { .. }
            | Self::Unsupported { .. } => true,
            // A nullish test only compares a value; it runs no user code.
            Self::Assign { .. } | Self::Alloc { .. } | Self::IsNullish { .. } => false,
        }
    }

    /// The local this instruction defines, if any.
    pub fn dst(&self) -> Option<LocalId> {
        match self {
            Self::Assign { dst, .. }
            | Self::Call { dst, .. }
            | Self::IsNullish { dst, .. }
            | Self::Await { dst, .. }
            | Self::FieldRead { dst, .. }
            | Self::Alloc { dst, .. } => Some(*dst),
            Self::Unsupported { dst, .. } => *dst,
            Self::FieldWrite { .. } => None,
        }
    }
}

/// How a block ends (§7.3).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Terminator {
    /// Suspend a completion until this finalizer finishes normally.
    EnterFinally {
        /// Body to run.
        finalizer: FinalizerId,
        /// Suspended action.
        kind: PendingKind,
        /// Continuation private to this entering site.
        resume: BlockId,
        /// Checked copy of the table entry for structural traversal.
        entry: BlockId,
    },
    /// Resume only the matching top frame.
    ExitFinally {
        /// Body being left.
        finalizer: FinalizerId,
        /// Structural successors in entering block order.
        resumes: std::sync::Arc<[BlockId]>,
    },
    /// Continue at a block.
    Goto(BlockId),
    /// Continue at `then_` if `cond` is truthy, else at `else_`.
    Branch {
        /// The condition.
        cond: Operand,
        /// The successor when the condition holds.
        then_: BlockId,
        /// The successor otherwise.
        else_: BlockId,
    },
    /// The last instruction is fallible ([`Instr::fallible`]). Its input
    /// effects reach both targets: the escapes and clobber of a call or an
    /// unsupported construct, but not the store of a field write, which
    /// happens only on success. Only normal completion defines its temporary.
    Completion {
        /// The operation succeeded.
        normal: BlockId,
        /// The operation failed: a call threw, an await rejected, a field
        /// access hit a null or undefined base, or unmodeled code threw.
        unwind: BlockId,
    },
    /// A straight-line protected sequence. Each marked operation may
    /// transfer to the same handler after its input effects. Success
    /// continues at the following instruction, including any suffix.
    Region {
        /// Nonempty, strictly increasing zero-based indices of fallible
        /// instructions ([`Instr::fallible`]).
        marks: Vec<u32>,
        /// The entire block completed successfully.
        normal: BlockId,
        /// The handler receives the state at the particular failed mark.
        unwind: BlockId,
    },
    /// Return, with a value if one is given.
    Return(Option<Operand>),
    /// Throw a value out of the function.
    Throw(Operand),
    /// Control flow the frontend doesn't lower. No successors; marks the function `Partial`.
    Unknown(UnsupportedReason),
}

impl Terminator {
    /// The successors, in order (true before false, normal before unwind).
    /// Enter lists only the body entry. Exit over-approximates with all
    /// resumes for this body. Concrete paths must use the entering frame.
    pub fn successors(&self) -> Vec<BlockId> {
        match self {
            Self::EnterFinally { entry, .. } => vec![*entry],
            Self::ExitFinally { resumes, .. } => resumes.to_vec(),
            Self::Goto(target) => vec![*target],
            Self::Branch { then_, else_, .. } => vec![*then_, *else_],
            Self::Completion { normal, unwind } | Self::Region { normal, unwind, .. } => {
                vec![*normal, *unwind]
            }
            Self::Return(_) | Self::Throw(_) | Self::Unknown(_) => Vec::new(),
        }
    }
}

/// A basic block.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Block {
    instrs: Vec<Instr>,
    term: Terminator,
}

impl Block {
    /// The instructions, in order.
    pub fn instrs(&self) -> &[Instr] {
        &self.instrs
    }

    /// Whether this instruction has an explicit failure path.
    pub fn completes(&self, index: usize) -> bool {
        match &self.term {
            Terminator::Completion { .. } => index.checked_add(1) == Some(self.instrs.len()),
            Terminator::Region { marks, .. } => {
                u32::try_from(index).is_ok_and(|i| marks.binary_search(&i).is_ok())
            }
            _ => false,
        }
    }

    /// The terminator.
    pub fn terminator(&self) -> &Terminator {
        &self.term
    }
}

/// A position in a function: an instruction, or a block's terminator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Point {
    /// An instruction.
    Instr(InstrRef),
    /// A block's terminator.
    Terminator(BlockId),
}

/// One unsupported construct in a function.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnsupportedSite {
    /// Where it is.
    pub at: Point,
    /// Why it is unsupported.
    pub reason: UnsupportedReason,
}

/// A lowered function's coverage (§7.12). Functions that could not be lowered at all are
/// listed in [`ModuleCoverage`] instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FunctionCoverage {
    /// No unsupported instruction and no `Unknown` terminator.
    Complete,
    /// At least one unsupported instruction or `Unknown` terminator.
    Partial,
}

/// One lowered function (§7.3).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FunctionIr {
    finalizers: Vec<Finalizer>,
    key: SemanticKey,
    locals: Vec<LocalName>,
    params: Vec<LocalId>,
    blocks: Vec<Block>,
    unsupported: Vec<UnsupportedSite>,
}

impl FunctionIr {
    /// Finalizers in declaration order.
    pub fn finalizers(&self) -> &[Finalizer] {
        &self.finalizers
    }
    /// The function's persistent identity.
    pub fn key(&self) -> &SemanticKey {
        &self.key
    }

    /// Every local, indexed by [`LocalId::index`].
    pub fn locals(&self) -> &[LocalName] {
        &self.locals
    }

    /// The local ids in index order.
    pub fn local_ids(&self) -> impl Iterator<Item = LocalId> + '_ {
        (0..self.locals.len()).map(|index| LocalId(index_u32(index)))
    }

    /// The name of one local.
    pub fn local_name(&self, local: LocalId) -> Option<&LocalName> {
        self.locals.get(local.index())
    }

    /// The parameters, in declaration order.
    pub fn params(&self) -> &[LocalId] {
        &self.params
    }

    /// Every block, indexed by [`BlockId::index`].
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// One block.
    pub fn block(&self, id: BlockId) -> Option<&Block> {
        self.blocks.get(id.index())
    }

    /// The entry block, always block 0.
    pub fn entry(&self) -> BlockId {
        BlockId(0)
    }

    /// Every unsupported construct, in block then instruction order.
    pub fn unsupported(&self) -> &[UnsupportedSite] {
        &self.unsupported
    }

    /// `Partial` exactly when [`Self::unsupported`] is non-empty (§7.12).
    pub fn coverage(&self) -> FunctionCoverage {
        if self.unsupported.is_empty() {
            FunctionCoverage::Complete
        } else {
            FunctionCoverage::Partial
        }
    }

    /// The block ids in index order.
    pub fn block_ids(&self) -> impl Iterator<Item = BlockId> + '_ {
        (0..self.blocks.len()).map(|index| BlockId(index_u32(index)))
    }
}

/// How an import binding names what it imports.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ImportedName {
    /// One named export.
    Named(String),
    /// The default export.
    Default,
    /// The whole module as a namespace.
    Namespace,
}

/// One runtime import binding of a module. Type-only imports are dropped (§7.3).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ImportBinding {
    /// The local binding name.
    pub local: String,
    /// The module specifier as written.
    pub specifier: String,
    /// What is imported.
    pub imported: ImportedName,
}

/// What a module's lowering left out: functions that could not be lowered at all (§7.12,
/// `Unknown`), with the cause.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ModuleCoverage {
    /// Functions not lowered, by key.
    pub not_lowered: BTreeMap<SemanticKey, UnknownCause>,
}

/// One lowered file (§7.3). Functions are kept sorted by key and imports sorted, so the
/// order in which a frontend produced them never reaches output.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ModuleIr {
    path: RepoPath,
    functions: Vec<FunctionIr>,
    imports: Vec<ImportBinding>,
    coverage: ModuleCoverage,
}

impl ModuleIr {
    /// Builds a module. Every function must belong to `path`, and keys must be unique and
    /// disjoint from `coverage.not_lowered`.
    pub fn new(
        path: RepoPath,
        mut functions: Vec<FunctionIr>,
        mut imports: Vec<ImportBinding>,
        coverage: ModuleCoverage,
    ) -> Result<Self, IrError> {
        functions.sort_by(|left, right| left.key.cmp(&right.key));
        for function in &functions {
            if function.key.repo_path() != &path {
                return Err(IrError::ForeignFunction);
            }
            if coverage.not_lowered.contains_key(&function.key) {
                return Err(IrError::DuplicateFunction);
            }
        }
        if functions.windows(2).any(|pair| pair[0].key == pair[1].key) {
            return Err(IrError::DuplicateFunction);
        }
        if coverage
            .not_lowered
            .keys()
            .any(|key| key.repo_path() != &path)
        {
            return Err(IrError::ForeignFunction);
        }
        imports.sort();
        imports.dedup();
        Ok(Self {
            path,
            functions,
            imports,
            coverage,
        })
    }

    /// The file.
    pub fn path(&self) -> &RepoPath {
        &self.path
    }

    /// The lowered functions, sorted by key.
    pub fn functions(&self) -> &[FunctionIr] {
        &self.functions
    }

    /// The runtime import bindings, sorted.
    pub fn imports(&self) -> &[ImportBinding] {
        &self.imports
    }

    /// Functions that could not be lowered.
    pub fn coverage(&self) -> &ModuleCoverage {
        &self.coverage
    }
}

/// Why IR could not be built.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum IrError {
    /// Invalid table entry or reference.
    #[error("invalid finalizer f{0}")]
    InvalidFinalizer(u32),
    /// A derived successor cache disagrees with the table or entering sites.
    #[error("incorrect finalizer cache in bb{0}")]
    FinalizerCache(u32),
    /// Body ownership must form a forest.
    #[error("recursive finalizer f{0}")]
    RecursiveFinalizer(u32),
    /// No edges into a body except its own enter.
    #[error("invalid finalizer edge bb{0} -> bb{1}")]
    InvalidBodyEdge(u32, u32),
    /// A finalizer exit belongs to its body.
    #[error("invalid finalizer exit in bb{0}")]
    InvalidExit(u32),
    /// Two entering sites share a continuation.
    #[error("shared resume bb{0}")]
    SharedResume(u32),
    /// A continuation has an ordinary predecessor.
    #[error("extra predecessor of resume bb{0}")]
    ResumePredecessor(u32),
    /// Continuation does not implement the pending action.
    #[error("wrong continuation at bb{0}")]
    ResumeKind(u32),
    /// Return or throw value was not saved on entry.
    #[error("payload {0} unavailable at bb{1}")]
    UnavailablePayload(u32, u32),
    /// A block was never given a terminator.
    #[error("block bb{0} has no terminator")]
    Unterminated(u32),
    /// A block was given two terminators.
    #[error("block bb{0} was terminated twice")]
    Reterminated(u32),
    /// A block id does not name a block of this function.
    #[error("block bb{0} does not exist")]
    NoSuchBlock(u32),
    /// A local id does not name a local of this function.
    #[error("local {0} does not exist")]
    NoSuchLocal(u32),
    /// A source name is empty.
    #[error("a source name is empty")]
    EmptyName,
    /// A temporary is not defined exactly once.
    #[error("temporary local {0} is defined {1} times")]
    TempDefinitions(u32, usize),
    /// Completion requires a final fallible instruction, any result in a
    /// temporary, and distinct targets; region marks require fallible ones.
    #[error("invalid completion in bb{0}")]
    InvalidCompletion(u32),
    /// A path to a read bypasses successful completion of the defining operation.
    #[error("completion result {0} is unavailable in bb{1}")]
    UnavailableResult(u32, u32),
    /// A local is declared as a parameter twice.
    #[error("local {0} is a parameter twice")]
    DuplicateParam(u32),
    /// A call site belongs to another function.
    #[error("a call site belongs to another function")]
    ForeignSite,
    /// A function belongs to another file.
    #[error("a function belongs to another file")]
    ForeignFunction,
    /// Two functions share a key.
    #[error("two functions share a key")]
    DuplicateFunction,
    /// The function has more blocks, locals, or instructions than fit in `u32`.
    #[error("the function is too large")]
    TooLarge,
}

/// Converts an index the builder already bounded to `u32::MAX` entries.
fn index_u32(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX)
}
