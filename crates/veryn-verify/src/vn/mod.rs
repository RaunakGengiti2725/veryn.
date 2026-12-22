//! Value numbering over the language-neutral IR (IMPLEMENTATION_PLAN.md §7.4, §10 A5).
//!
//! The IR is a CFG over mutable locals. This module assigns each local, at every point, the
//! *value* it holds, as a value-numbered CFG with explicit phis (the A5 default; no SSA
//! renaming of the IR itself):
//!
//! - Parameter `i` holds `Param(i)` at entry; any other local holds `Undef(local)`.
//! - `x = e` binds `x` to `e`'s value (copy propagation), so a copy is the *same* value.
//! - Fresh values come from call, `await`, `Alloc`, and `Unsupported` results ([`ValueKey::Def`],
//!   one per instruction), and from phis where incoming values differ
//!   ([`ValueKey::Phi`], one per join block and local). A fresh value is fresh *per
//!   definition site*: in a loop the same site yields the same id each iteration, so a
//!   consumer must treat the site as (re)defining the value there.
//! - Field reads give hash-consed `Proj(base, field, epoch)` values. An [`Epoch`] names the
//!   one event that last changed `(base, field)`: function entry, a write instruction, or a
//!   join of disagreeing paths. Epochs are identified by origin, never counted, so two
//!   different paths can't produce the same `Proj` for different contents.
//! - A field write bumps the epoch of `(v, field)` for every `v` the written base may be
//!   through phis, including matching projection paths rooted in overlapping inputs.
//!   Only the written field is bumped. When the base may be a heap object (a possible
//!   caller object, an escaped value or a value read from a field), the write also bumps
//!   that field on every live value of those three kinds, since a reference the caller
//!   passed or the program stored may be any of them. A clobber bumps every field of the
//!   clobbered value. Possible overlap never makes two values interchangeable in a proof.
//! - **Possible caller objects.** Parameters may reach each other (a reply that holds its
//!   request), and a guard may return the object it checked. So every value may be an
//!   object the caller supplied unless its origin rules that out: a constant, `Undef`, a
//!   nullish test, the primitive result of an operator
//!   ([`UnsupportedReason::Operator`]), an object allocated here (also by a summarized
//!   helper), a loader's row, or an opaque call's result, which is escaped anyway. An awaited value follows its
//!   source, a projection its base and a phi its inputs. Once one such value is given
//!   away, all of them are escaped. Three assumptions remain: code that was not given the
//!   handler's parameters does not hold, return or change them while the handler runs,
//!   iterating over a collection does not change other objects, and reading a computed
//!   property does not change other objects. So the steps of a loop
//!   ([`UnsupportedReason::Iteration`]), a computed read
//!   ([`UnsupportedReason::ComputedRead`]) and the lookup of a computed callee
//!   ([`UnsupportedReason::ComputedCallee`]) escape their operands and clobber only what
//!   escaped by itself. A call in the loop's body, an explicit call on the collection, a
//!   computed write, the call of a computed callee and a spread have the full rule. The
//!   value read may still be any caller object, so writing through it or giving it away
//!   has the full rule too.
//! - **Escape set** (§7.4): a value escapes when passed to an opaque call (as an argument,
//!   receiver, or dynamic target), stored into a field, placed in an array, captured by a
//!   closure, or used by an `Unsupported` construct. The results of opaque calls and
//!   `Unsupported` constructs are escaped from the start. Escape is closed: a `Proj` whose
//!   base escaped, and a phi with an escaped input, are escaped; escaping a phi escapes its
//!   inputs. An opaque call, `Unsupported` construct or suspension (`await`) clobbers every
//!   escaped value. For time-based invalidation an awaited guard checks at resumption,
//!   so its pending fact is exempt from the await trigger. Mutation through escaped
//!   references can occur at any suspension from invocation through resumption,
//!   including inside the guard itself. Its own await can therefore kill the pending
//!   fact before success establishes it.
//! - Phis are placed at join blocks only for locals live there; a dead local is reset to
//!   `Undef`. Trivial phis (every input is the same value, or the phi itself) are removed.
//!
//! Which calls are opaque is not known here: policy decides (guards, pure loaders), and
//! value numbering must not depend on policy. Callers pass a [`CallModel`], which fails
//! closed: every call is [`CallEffect::Opaque`] unless the model positively answers
//! [`CallEffect::NoEffect`]. A dynamic callee is always opaque. See [`CallEffect`] for each
//! class's effect on values.
//!
//! - **Closures given to trusted calls.** A trusted call may run a closure it is given.
//!   A value reaches a closure if it is one, or may hold one: an array holds its
//!   elements, an object what is written into its fields, a closure its captures, a
//!   projection what its base holds, a phi or awaited value what its inputs hold, and the result of
//!   an unknown call or `Unsupported` construct what was given to it. An unknown call may
//!   also store a closure it is given in any other input, and may return an input, so
//!   what is put into its result later is found through its inputs too.
//!   What is put into an object that was read from a field is found through everything
//!   that the field may hold. A field write names its field, any other store may be under
//!   every field. If the object cannot be named, because a helper built it, a getter
//!   returned it or a prototype was set, what is put into it counts as given to a call.
//!   A caller object holds what is written into any other, since they may be the same
//!   object. These relations ignore order and path. A call with an input that reaches a closure is
//!   `Opaque` whatever the model says, unless [`CallModel::is_inert`] clears the closure.
//!   A helper that allocates a closure ([`BehaviorSummary::gives_closure`]) may have put
//!   it into its result and every argument that it may write to. Unlike the relations
//!   above, this one follows the order of the calls: a call before the helper cannot see it.
//!   A call that is given such a closure may also keep it, so every later call for which
//!   [`CallModel::runs_kept`] holds clobbers like an `await` ([`InstrValues::runs_kept`]).
//!   This includes a closure that is put later into an object that a call was given, or
//!   into the result of an unknown call, which may still hold what it returned.
//!   A helper reports both to its caller: [`BehaviorSummary::keeps_closure`] if a call in it
//!   may have kept a closure, and [`BehaviorSummary::result_kept`] if one may have kept the
//!   object that it returns. The caller then treats the result as given to a call.
//!   Two assumptions remain. A declared sink has done its own write before it runs a
//!   closure, so the write itself is decided in the state before the call. A guard runs a
//!   closure that an earlier call kept before its own check, so the check counts.
//!
//! Iteration is round-robin in RPO ([`Cfg`]) and bounded by [`Limits::max_rounds`]. Hitting
//! the bound returns [`VnError::BudgetExceeded`], never a partial result (I10). Display labels
//! (`name#k`, `%t#k`) are display-only (I3).
//!
//! **Determinism.** Labels, phi order, and [`ValueNumbering::render`] depend only on the CFG's
//! shape, names, and contents: not on block ids, and not on the order locals were declared.
//! [`ValueId`] numbers follow interning order, which follows RPO but also local declaration
//! order (the `Undef` values of every local are interned at entry); they are runtime handles,
//! never identities (I3).

mod cfg;
mod render;
mod set;
#[cfg(test)]
mod tests;

use std::cell::{RefCell, RefMut};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use set::{Values, Walk};

use veryn_core::id::{SemanticKey, SiteKey};

use crate::interproc::{BehaviorSummary, OwnWrites, Root, WrittenFields};
use crate::policy::ParamRole;
use veryn_core::ir::{
    AllocKind, BlockId, Callee, ConstValue, Field, FunctionCoverage, FunctionIr, Instr, InstrRef,
    LocalId, LocalName, Operand, Point, Terminator, UnsupportedReason,
};

pub use cfg::Cfg;
pub(crate) use cfg::instr_reads;
use cfg::terminator_reads;

/// A value of one function. A runtime handle, never an identity (I3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ValueId(u32);

impl ValueId {
    /// The value's position in interning order.
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// The last event that changed one field of one value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Epoch {
    /// Unchanged since the value came into being (epoch 0).
    Entry,
    /// Changed by this instruction (a field write, or a clobber).
    Write(InstrRef),
    /// Paths joining at this block disagree.
    Join(BlockId),
}

/// What a value is. Values are hash-consed on their key.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ValueKey {
    /// The value of parameter `i` at entry.
    Param(u32),
    /// A local read before any definition.
    Undef(LocalId),
    /// A literal.
    Const(ConstValue),
    /// The implicit receiver.
    This,
    /// The fresh result of one call, `await`, `Alloc`, or `Unsupported` instruction.
    Def(InstrRef),
    /// The merge of a local's differing values where paths join.
    Phi(BlockId, LocalId),
    /// The value of `base.field` as of `epoch`.
    Proj {
        /// The object read.
        base: ValueId,
        /// The field read.
        field: Field,
        /// The field's epoch at the read.
        epoch: Epoch,
    },
}

/// How a call affects values. There are exactly two classes; a third "mutates its
/// arguments but nothing else" class would need its own trust basis in policy and is not
/// offered.
///
/// | Class | Inputs (receiver, dynamic target, args) | Every escaped value | Result |
/// |---|---|---|---|
/// | `Opaque` | escape | clobbered: every field's epoch bumps to this call | fresh, escaped |
/// | `NoEffect` | unchanged (no escape) | unchanged | fresh, not escaped |
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CallEffect {
    /// Unknown code. The conservative class, and the default.
    Opaque,
    /// Known not to mutate or retain its inputs and to touch no other state the function
    /// can see (a policy guard or pure loader, under assumption A1). Only ever an explicit
    /// positive answer.
    NoEffect,
}

/// Classifies calls for value numbering. Implemented by the caller from policy; value
/// numbering imports no policy. **Fails closed:** the provided method answers `Opaque`, so
/// an implementation only names the calls it positively knows to be `NoEffect`. A dynamic
/// callee is never asked and is always `Opaque`.
pub trait CallModel {
    /// The effect of a call to `callee` at `site`.
    fn effect(&self, _callee: &Callee, _site: &SiteKey) -> CallEffect {
        CallEffect::Opaque
    }

    /// Whether running this closure can change nothing a caller can see. A trusted call
    /// that can reach any other closure is `Opaque`.
    fn is_inert(&self, _closure: &SemanticKey) -> bool {
        false
    }

    /// Whether the policy names the callee as a check.
    fn is_check(&self, _callee: &Callee) -> bool {
        false
    }

    /// Whether this call may run a closure that an earlier call was given and kept.
    fn runs_kept(&self, _callee: &Callee) -> bool {
        true
    }

    /// Whether a helper without a summary is known to allocate no closure that may change
    /// something, see [`crate::interproc::Summaries::gives_no_closure`].
    fn gives_no_closure(&self, _helper: &SemanticKey) -> bool {
        false
    }

    /// Whether a helper without a summary only passes on what it is given and what it
    /// captured, see [`crate::interproc::Summaries::only_passes_on`].
    fn only_passes_on(&self, _helper: &SemanticKey) -> bool {
        false
    }

    /// See [`crate::interproc::Summaries::allocates_no_closure`].
    fn allocates_no_closure(&self, _helper: &SemanticKey) -> bool {
        false
    }

    /// See [`crate::interproc::Summaries::keeps_captures_in`].
    fn keeps_captures_in(&self, _closure: &SemanticKey) -> bool {
        false
    }

    /// See [`crate::interproc::Summaries::links_captures_only`].
    fn links_captures_only(&self, _closure: &SemanticKey) -> bool {
        false
    }

    /// Repeated awaits of this call may expose the same object.
    fn returns_row(&self, _callee: &Callee) -> bool {
        false
    }

    /// Whether the policy as written declares this call as a loader, also where the analysis
    /// of this language does not use the declaration.
    fn is_declared_load(&self, _callee: &Callee) -> bool {
        false
    }

    /// Whether the result is known to be no object that the call was given and no part of
    /// one, so that awaiting it or looping over it runs no code of such an object.
    fn returns_own(&self, _callee: &Callee, _args: &[Operand]) -> bool {
        false
    }

    /// Whether the policy names the callee but gives this argument no meaning, so the
    /// callee may keep it.
    fn keeps_argument(&self, _callee: &Callee, _index: usize) -> bool {
        false
    }

    /// See [`crate::interproc::Summaries::gives_extra`].
    fn gives_extra(&self, _helper: &SemanticKey) -> bool {
        false
    }

    /// See [`crate::interproc::Summaries::raises_nothing`].
    fn raises_nothing(&self, _helper: &SemanticKey) -> bool {
        false
    }

    /// See [`crate::interproc::Summaries::strictly_quiet`].
    fn strictly_quiet(&self, _helper: &SemanticKey) -> bool {
        false
    }

    /// See [`crate::interproc::Summaries::safe_in_handler`].
    fn safe_in_handler(&self, _helper: &SemanticKey) -> bool {
        false
    }

    /// See [`crate::interproc::Summaries::own_writes`]. By default anything at any time.
    fn own_writes(&self, _function: &SemanticKey) -> OwnWrites {
        OwnWrites::unknown()
    }

    /// See [`crate::interproc::Summaries::constructor_writes`].
    fn constructor_writes(&self, _name: &str) -> OwnWrites {
        OwnWrites::unknown()
    }

    /// Whether changes of a value before a check are followed, see
    /// [`crate::interproc::Summaries::strict`]. Without it nothing here differs.
    fn leaves_out_changed(&self) -> bool {
        false
    }

    /// Whether the call is a check that is about its own result, so it may return an object
    /// that it was given.
    fn returns_checked(&self, _callee: &Callee) -> bool {
        false
    }

    /// Whether the policy names this argument as what a check or a write is about. A check
    /// that only compares two values does not count.
    fn checks_argument(&self, _callee: &Callee, _index: usize) -> bool {
        false
    }

    /// Whether a check, a write or a helper of this run may be behind the call, so that what
    /// was changed before it matters. By default it may.
    fn may_ask(&self, _callee: &Callee) -> bool {
        true
    }

    /// Whether code of the file may run after the function, with what it changed. By default
    /// it may.
    fn is_followed(&self) -> bool {
        true
    }

    /// See [`crate::interproc::Summaries::uses_objects`]. By default it may.
    fn uses_objects(&self, _function: &SemanticKey) -> bool {
        true
    }

    /// The behavior summary of a summarized helper. `None`, the default,
    /// keeps the call classified by [`CallModel::effect`] alone.
    fn summary(&self, _callee: &Callee) -> Option<&BehaviorSummary> {
        None
    }
}

/// Treats every call as opaque (the trait's default).
#[derive(Clone, Copy, Debug, Default)]
pub struct AllOpaque;

impl CallModel for AllOpaque {}

impl<F: Fn(&Callee, &SiteKey) -> CallEffect> CallModel for F {
    fn effect(&self, callee: &Callee, site: &SiteKey) -> CallEffect {
        self(callee, site)
    }
}

/// Count-based work limits (I10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Round-robin passes over the reachable blocks. An acyclic function needs 2 (one to
    /// compute, one to confirm); each loop nesting level usually adds 1.
    pub max_rounds: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_rounds: 64 }
    }
}

/// Why value numbering produced no result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VnError {
    /// The iteration did not converge within [`Limits::max_rounds`].
    BudgetExceeded {
        /// The rounds run.
        rounds: u32,
    },
}

impl std::fmt::Display for VnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BudgetExceeded { rounds } => {
                write!(f, "value numbering did not converge in {rounds} rounds")
            }
        }
    }
}

impl std::error::Error for VnError {}

/// One phi input: the predecessor (or `None`, the function's entry) and its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PhiInput {
    /// The predecessor block; `None` for the function's entry edge into the entry block.
    pub from: Option<BlockId>,
    /// Original instruction index on a shared region's exceptional edge.
    pub failure: Option<u32>,
    /// The local's value on that edge.
    pub value: ValueId,
}

/// A phi placed at a block's entry.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Phi {
    /// The local merged.
    pub local: LocalId,
    /// The phi's value.
    pub value: ValueId,
    /// Inputs in predecessor RPO order, function entry first.
    pub inputs: Vec<PhiInput>,
}

/// The values at one reachable block.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BlockValues {
    /// Each local's value at entry, by local index.
    pub entry: Vec<ValueId>,
    /// Each local's value at exit, by local index. At a completion this
    /// shows common effects only. The result is undefined until success.
    pub exit: Vec<ValueId>,
    /// Phis placed at entry, ordered by label (locals sharing a name keep declaration
    /// order).
    pub phis: Vec<Phi>,
    /// Escaped values at exit (roots; see [`ValueNumbering::is_escaped_at_exit`]).
    pub escaped_at_exit: BTreeSet<ValueId>,
    /// Whether a possible caller object was given away before the exit.
    caller_given_at_exit: bool,
}

/// The value effects of one instruction.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct InstrValues {
    /// The value bound to the instruction's destination, if any.
    pub def: Option<ValueId>,
    /// Values that escape here (not escaped before).
    pub escaped: BTreeSet<ValueId>,
    /// Values whose every field is bumped here by a clobber.
    pub clobbered: BTreeSet<ValueId>,
    /// `(value, field)` pairs a field write bumps here: the written base and every value
    /// phi-connected to it.
    pub field_writes: BTreeSet<(ValueId, Field)>,
    /// Whether the instruction is a suspension point (`await`).
    pub suspends: bool,
    /// Whether the call was treated as opaque, also a trusted call that reaches a closure.
    pub opaque_call: bool,
    /// Whether a call that is not opaque may run a closure that an earlier call kept.
    pub runs_kept: bool,
    /// Whether an input of the call reaches a closure that may change something.
    pub given_closure: bool,
    /// Whether an earlier call may have kept such a closure.
    pub after_kept: bool,
    /// The values that a fact made at this call may bind and that may have been changed on
    /// some path before it: a write to a field, or a call that was given them. A check
    /// makes no fact for them. Filled only at calls that may make a fact.
    pub stale: BTreeSet<ValueId>,
    /// What [`InstrValues::stale`] adds in a helper, where two parameters may be one object
    /// of its caller.
    pub stale_in_helper: BTreeSet<ValueId>,
    /// The number of values that existed when `stale` was filled. A later one was not asked.
    pub asked_of: usize,
    /// The part of [`InstrValues::stale`] that is not only due to unknown calls: this file
    /// itself may have written a field.
    pub stale_by_write: BTreeSet<ValueId>,
}

/// The value numbering of one function.
#[derive(Clone, Debug)]
pub struct ValueNumbering {
    key: SemanticKey,
    coverage: FunctionCoverage,
    cfg: Cfg,
    values: Vec<ValueKey>,
    ids: BTreeMap<ValueKey, ValueId>,
    labels: Vec<String>,
    def_labels: BTreeMap<InstrRef, String>,
    blocks: Vec<Option<BlockValues>>,
    instrs: BTreeMap<InstrRef, InstrValues>,
    reads: BTreeMap<(Point, LocalId), ValueId>,
    phi_inputs: BTreeMap<ValueId, BTreeSet<ValueId>>,
    rows: Rows,
    rejects: BTreeMap<ValueId, BTreeSet<ValueId>>,
    origins: Origins,
    normal_edges: BTreeMap<InstrRef, BlockId>,
    region_edges: BTreeMap<InstrRef, Option<BlockId>>,
    handler_inputs: BTreeMap<BlockId, Vec<ValueId>>,
    result_kept: bool,
    keeps_closure: bool,
    returns_closure: bool,
    rounds: u32,
}

impl ValueNumbering {
    // Delayed events need only the live names on entry. Share the list
    // across all failures instead of scanning every local on each edge.
    pub(crate) fn handler_inputs(&self, block: BlockId) -> Option<&[ValueId]> {
        self.handler_inputs.get(&block).map(Vec::as_slice)
    }

    /// The function numbered.
    pub fn key(&self) -> &SemanticKey {
        &self.key
    }

    /// The function's coverage, as the IR computed it (§7.12).
    pub fn coverage(&self) -> FunctionCoverage {
        self.coverage
    }

    /// The CFG facts the numbering used.
    pub fn cfg(&self) -> &Cfg {
        &self.cfg
    }

    /// Rounds run until convergence, the confirming round included.
    pub fn rounds(&self) -> u32 {
        self.rounds
    }

    /// The number of interned values.
    pub fn value_count(&self) -> usize {
        self.values.len()
    }

    /// What a value is.
    pub fn value_key(&self, value: ValueId) -> Option<&ValueKey> {
        self.values.get(value.index())
    }

    /// The value with a key, if it was interned.
    pub fn lookup(&self, key: &ValueKey) -> Option<ValueId> {
        self.ids.get(key).copied()
    }

    /// A value's display label (display-only, I3).
    pub fn label(&self, value: ValueId) -> &str {
        self.labels.get(value.index()).map_or("?", String::as_str)
    }

    /// The display label of an instruction's definition (`name#k`, `%t#k`).
    pub fn def_label(&self, at: InstrRef) -> Option<&str> {
        self.def_labels.get(&at).map(String::as_str)
    }

    /// Parameter `index`'s value at entry.
    pub fn param(&self, index: u32) -> Option<ValueId> {
        self.lookup(&ValueKey::Param(index))
    }

    /// The value of a field path at entry, if every level of it was interned.
    pub(crate) fn entry_path(&self, path: &ParamRole) -> Option<ValueId> {
        path.fields
            .iter()
            .try_fold(self.param(path.index)?, |base, field| {
                self.lookup(&ValueKey::Proj {
                    base,
                    field: Field::new(field),
                    epoch: Epoch::Entry,
                })
            })
    }

    /// `Proj(param_index, field, epoch 0)`, the value a principal role like `param:0.user`
    /// denotes (§7.4), interning it if no read produced it.
    pub fn entry_proj(&mut self, param_index: u32, field: &Field) -> Option<ValueId> {
        let base = self.param(param_index)?;
        self.initial_projection(base, field)
    }

    /// Projection at the creation of a fresh value, before any store. Never
    /// use this to answer a later field read, which needs the current epoch.
    pub(crate) fn initial_projection(&mut self, base: ValueId, field: &Field) -> Option<ValueId> {
        let key = ValueKey::Proj {
            base,
            field: field.clone(),
            epoch: Epoch::Entry,
        };
        if let Some(found) = self.lookup(&key) {
            return Some(found);
        }
        let id = ValueId(u32::try_from(self.values.len()).ok()?);
        let label = format!("{}.{}@0", self.label(base), field_label(field));
        self.values.push(key.clone());
        self.ids.insert(key, id);
        self.labels.push(label);
        Some(id)
    }

    /// Possible source promises for invalidation through another await.
    pub(crate) fn row_sources(&self, row: ValueId) -> impl Iterator<Item = ValueId> + '_ {
        self.rows.get(&row).into_iter().flatten().copied()
    }

    /// Every value that a phi may be.
    pub(crate) fn phi_sources(&self, phi: ValueId) -> impl Iterator<Item = ValueId> + '_ {
        self.phi_inputs.get(&phi).into_iter().flatten().copied()
    }

    /// The arguments that the result of a helper call may be rejected with.
    pub(crate) fn rejected_with(&self, result: ValueId) -> impl Iterator<Item = ValueId> + '_ {
        self.rejects.get(&result).into_iter().flatten().copied()
    }

    /// Whether a value may be an object that the caller supplied.
    pub(crate) fn may_be_caller_object(&self, value: ValueId) -> bool {
        self.origins
            .may_be_caller_object(&self.values, &self.phi_inputs, value)
    }

    /// A reachable block's values; `None` when unreachable.
    pub fn block(&self, block: BlockId) -> Option<&BlockValues> {
        self.blocks.get(block.index()).and_then(Option::as_ref)
    }

    /// A reachable instruction's effects.
    pub fn instr(&self, at: InstrRef) -> Option<&InstrValues> {
        self.instrs.get(&at)
    }

    /// The value a local holds when read at a point, if it is read there.
    pub fn read(&self, at: Point, local: LocalId) -> Option<ValueId> {
        self.reads.get(&(at, local)).copied()
    }

    /// See [`BehaviorSummary::result_kept`].
    pub(crate) fn result_kept(&self) -> bool {
        self.result_kept
    }

    /// Whether a closure that may change something can be found through a returned value.
    pub(crate) fn returns_closure(&self) -> bool {
        self.returns_closure
    }

    /// See [`BehaviorSummary::keeps_closure`].
    pub(crate) fn keeps_closure(&self) -> bool {
        self.keeps_closure
    }

    /// Whether a value is escaped at a block's exit, with escape closure applied.
    /// A completion result and its projections require a path from success
    /// to this exit, even if the local itself is no longer live.
    pub fn is_escaped_at_exit(&self, block: BlockId, value: ValueId) -> bool {
        self.block(block).is_some_and(|values| {
            if !self.may_have_completed(block, value) {
                return false;
            }
            Escape {
                values: &self.values,
                roots: &values.escaped_at_exit,
                phi_inputs: &self.phi_inputs,
                rows: &self.rows,
                origins: &self.origins,
                caller_given: values.caller_given_at_exit,
            }
            .contains(value)
        })
    }

    // Gate the requested value only. A saved loop phi can still refer to
    // an earlier escaped result, and alias-based clobbers need that history.
    fn may_have_completed(&self, block: BlockId, mut value: ValueId) -> bool {
        while let Some(ValueKey::Proj { base, .. }) = self.value_key(value) {
            value = *base;
        }
        let Some(ValueKey::Def(at)) = self.value_key(value) else {
            return true;
        };
        let Some(&normal) = self.normal_edges.get(at) else {
            return true;
        };

        // A region exits normally after the whole suffix. Its handler
        // can also observe this result by failing at a later mark.
        let later = self.region_edges.get(at);
        if later.is_some() && block == at.block {
            return true;
        }
        // At the producer's common exit a new attempt has superseded
        // the last one. Never walk through it to a previous success.
        let mut work = vec![block];
        let mut seen = BTreeSet::new();
        while let Some(current) = work.pop() {
            if current == at.block || !seen.insert(current) {
                continue;
            }
            if current == normal || later == Some(&Some(current)) {
                return true;
            }
            work.extend(self.cfg.preds(current));
        }
        false
    }
}

/// Numbers a function's values.
pub fn number(
    function: &FunctionIr,
    model: &dyn CallModel,
    limits: Limits,
) -> Result<ValueNumbering, VnError> {
    number_with_projection(function, model, limits, &[], None).map(|(vn, _)| vn)
}

/// A policy can read an argument field at one call even if the program has
/// no corresponding FieldRead. Observe the converged memory before the call.
pub(crate) struct Projection {
    pub at: InstrRef,
    pub index: u32,
    pub field: Field,
}

/// `paths` are field paths of parameters whose values at entry the policy asks for.
pub(crate) fn number_with_projection(
    function: &FunctionIr,
    model: &dyn CallModel,
    limits: Limits,
    paths: &[ParamRole],
    request: Option<Projection>,
) -> Result<(ValueNumbering, Option<ValueId>), VnError> {
    let cfg = Cfg::new(function);
    let mut run = Run {
        strict: model.leaves_out_changed(),
        function,
        model,
        cfg: &cfg,
        resumes: Resumes::new(function),
        interner: Interner::default(),
        phi_inputs: BTreeMap::new(),
        rows: Rows::default(),
        rejects: BTreeMap::new(),
        origins: Origins::default(),
        holds: BTreeMap::new(),
        unnamed: BTreeMap::new(),
        always: BTreeMap::new(),
        named: BTreeMap::new(),
        kept_names: RefCell::default(),
        kept_walks: RefCell::default(),
        facts: 0,
        has_closure: function
            .blocks()
            .iter()
            .flat_map(|block| block.instrs())
            .any(|instr| {
                matches!(
                    instr,
                    Instr::Alloc {
                        kind: AllocKind::Closure { func, .. },
                        ..
                    } if !model.is_inert(func)
                )
            }),
        given_back: BTreeMap::new(),
        made_of: BTreeMap::new(),
        foreign: BTreeSet::new(),
        caught_from: BTreeMap::new(),
        unknown_results: BTreeSet::new(),
        caught_results: BTreeMap::new(),
        given_to_unknown: BTreeSet::new(),
        attached: BTreeSet::new(),
        stores: BTreeMap::new(),
        handed_back: BTreeMap::new(),
        elements: BTreeMap::new(),
        protected: BTreeSet::new(),
        key_reads: key_reads(function, model),
        last_writes: last_writes(function, model),
        key_bases: BTreeMap::new(),
        dealt: BTreeMap::new(),
        writers: BTreeSet::new(),
        stored_fields: WrittenFields::None,
        stored_at: BTreeMap::new(),
        put: BTreeMap::new(),
        repeated: repeated_blocks(function, &cfg),
        captured: BTreeMap::new(),
        in_handler: crate::interproc::summary::handler_region(function),
        captured_locals: captured_locals(function),
        spread_locals: spread_locals(function),
        aliases_changed: false,
    };
    let entry_state = run.entry_state();
    for path in paths {
        run.intern_entry_path(path);
    }
    let block_count = function.blocks().len();
    let mut entries: Vec<Option<State>> = vec![None; block_count];
    let mut exits: Vec<Option<Exits>> = vec![None; block_count];
    let mut rounds = 0;
    let mut converged = false;
    while rounds < limits.max_rounds {
        rounds += 1;
        let mut changed = false;
        run.aliases_changed = false;
        for block in cfg.rpo() {
            let entry = run.join(*block, &entry_state, &exits, None);
            if entries[block.index()].as_ref() != Some(&entry) {
                changed = true;
            }
            let exit = run.transfer(*block, entry.clone(), None);
            if exits[block.index()].as_ref() != Some(&exit) {
                changed = true;
            }
            entries[block.index()] = Some(entry);
            exits[block.index()] = Some(exit);
        }
        if !changed && !run.aliases_changed {
            converged = true;
            break;
        }
    }
    if !converged {
        return Err(VnError::BudgetExceeded { rounds });
    }

    // Record a final pass over the converged states.
    let mut record = Record {
        request,
        ..Record::default()
    };
    let mut handler_inputs = BTreeMap::new();
    let mut blocks: Vec<Option<BlockValues>> = vec![None; block_count];
    let (mut result_kept, mut keeps_closure, mut returns_closure) = (false, false, false);
    for block in cfg.rpo() {
        let mut phis = Vec::new();
        let entry = run.join(*block, &entry_state, &exits, Some(&mut phis));
        if cfg.preds(*block).iter().any(|pred| {
            matches!(
                function.blocks()[pred.index()].terminator(),
                Terminator::Region { unwind, .. } if unwind == block
            )
        }) {
            handler_inputs.insert(
                *block,
                function
                    .local_ids()
                    .filter(|&id| cfg.live_in(*block, id))
                    .map(|id| entry.env[id.index()])
                    .collect(),
            );
        }
        let entry_env = entry.env.clone();
        let exits = run.transfer(*block, entry, Some(&mut record));
        // What a call kept stays kept, so the end of a block includes every failure in it.
        keeps_closure =
            keeps_closure || exits.normal.closure_lost || run.closure_is_kept(&exits.normal);
        if let Terminator::Return(Some(value)) = function.blocks()[block.index()].terminator() {
            let returned = run.operand(&exits.normal, value);
            result_kept = result_kept || run.may_be_kept(&exits.normal, returned);
            returns_closure = returns_closure || run.reaches_closure(&exits.normal, &[returned]);
        }
        // The terminator point precedes an edge-defined result. A failed
        // field write instead keeps the pre-write state on its unwind edge,
        // which is not the state at the terminator.
        let edge_defined = function.blocks()[block.index()]
            .instrs()
            .last()
            .is_some_and(|instr| instr.dst().is_some());
        let exit = match exits.unwind {
            Some(unwind) if edge_defined => unwind,
            _ => exits.normal,
        };
        blocks[block.index()] = Some(BlockValues {
            entry: entry_env,
            exit: exit.env,
            phis,
            escaped_at_exit: exit.escaped,
            caller_given_at_exit: exit.caller_given,
        });
    }
    let Run {
        interner,
        phi_inputs,
        rows,
        rejects,
        origins,
        ..
    } = run;
    let def_labels = def_labels(function, &cfg);
    let labels = value_labels(function, &cfg, &interner.values, &def_labels);
    // Phis were recorded in local declaration order; order them by label so the output
    // depends on names, not on the order a frontend declared its locals.
    for values in blocks.iter_mut().flatten() {
        values
            .phis
            .sort_by(|left, right| labels[left.value.index()].cmp(&labels[right.value.index()]));
    }
    Ok((
        ValueNumbering {
            key: function.key().clone(),
            coverage: function.coverage(),
            cfg,
            values: interner.values,
            ids: interner.ids,
            labels,
            def_labels,
            blocks,
            instrs: record.instrs,
            reads: record.reads,
            normal_edges: record.normal_edges,
            region_edges: record.region_edges,
            handler_inputs,
            phi_inputs,
            rows,
            rejects,
            origins,
            result_kept,
            keeps_closure,
            returns_closure,
            rounds,
        },
        record.projection,
    ))
}

#[derive(Default)]
struct Interner {
    values: Vec<ValueKey>,
    ids: BTreeMap<ValueKey, ValueId>,
}

impl Interner {
    fn intern(&mut self, key: ValueKey) -> ValueId {
        if let Some(id) = self.ids.get(&key) {
            return *id;
        }
        // A function has fewer values than u32::MAX: every value comes from an
        // instruction, a (block, local) pair, or a field read.
        let id = ValueId(u32::try_from(self.values.len()).unwrap_or(u32::MAX));
        self.values.push(key.clone());
        self.ids.insert(key, id);
        id
    }
}

/// The epochs of one value's fields.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Mem {
    /// Every field not listed in `fields`.
    wild: Epoch,
    fields: BTreeMap<Field, Epoch>,
}

impl Default for Mem {
    fn default() -> Self {
        Self {
            wild: Epoch::Entry,
            fields: BTreeMap::new(),
        }
    }
}

impl Mem {
    fn epoch(&self, field: &Field) -> Epoch {
        self.fields.get(field).copied().unwrap_or(self.wild)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct State {
    env: Vec<ValueId>,
    mem: BTreeMap<ValueId, Mem>,
    escaped: BTreeSet<ValueId>,
    /// What other code got, or gave to this function and may still have. `escaped` also has
    /// what was only put into another object or captured, which nobody else can find by that.
    given: BTreeSet<ValueId>,
    /// Every instruction on some path to here that put something into an object, see
    /// [`Run::put`]. What only a later one puts there cannot be found yet.
    stores: BTreeSet<InstrRef>,
    /// Whether a possible caller object was given away, which escapes all of them.
    caller_given: bool,
    /// Values that may hold a closure allocated in a helper that was called before.
    given_closures: BTreeSet<ValueId>,
    /// Results of helpers with a known summary that may hold such a closure.
    made_closures: BTreeSet<ValueId>,
    /// Values that an earlier call was given, or that an unknown call returned. The call
    /// may have kept them.
    given_away: BTreeSet<ValueId>,
    /// Whether a call was given a closure that may change something. It may have kept it.
    closure_kept: bool,
    /// Every object that a call was given, that a closure captured, or that was put into an
    /// object which is not private. Other code may know a name for it.
    shared: BTreeSet<ValueId>,
    /// Whether a closure that may change something is in an object that has no name here.
    closure_lost: bool,
    /// Every object that unknown code can find through what it was given. Once it also has
    /// such a closure, in whatever order it got them, it may have put it into any of them.
    open: BTreeSet<ValueId>,
    /// What unknown code was given by calls that reached no such closure. What it can find
    /// through these values matters only if it gets one, so they are not followed before.
    open_inputs: BTreeSet<ValueId>,
    /// What an exception that was thrown on the way here may be or may hold. It only grows:
    /// a `finally` block can catch another exception and then pass on the first one.
    thrown: BTreeSet<ValueId>,
    /// Whether unknown code was given any object, or a helper that captured one.
    unknown_given: bool,
    /// Whether such an exception may be, or may hold, a function that unknown code made
    /// after it was given an object.
    thrown_unknown: bool,
    /// Caught values that may be or may hold such a function. They are kept apart from
    /// `given_closures`, because a caught value may be any object of the caller, and then
    /// every later call would seem to be given a closure.
    caught_unknown: BTreeSet<ValueId>,
    /// Whether a call was given such a caught value. It may have kept it.
    caught_kept: bool,
    /// Whether a check counted although such a value was kept, see
    /// [`Run::check_reaches_caught`]. Then every later call of other code may run it, also
    /// one that is declared pure.
    checked_after_caught: bool,
    /// What code of this file may still write to objects of the caller at any later call or
    /// `await`: an async helper that was started, or a closure that other code may run.
    written_later: WrittenFields,
    /// Set once other code was given an object that is also stored in an object of the
    /// caller, or a part of it, or an object that it is a part of ([`Run::attached`]).
    stored_given: bool,
    /// Objects and arrays of this function that were stored, captured, thrown or given to a
    /// call. Any other one cannot be an object of the caller.
    kept: BTreeSet<ValueId>,
    /// Objects with a direct write to a field on some path here, by this function or by a
    /// helper that names the write. Each of them, under every name, and every object that
    /// it is a part of may have changed. A value read from the field before did not.
    written: BTreeSet<ValueId>,
    /// Values that a call was given on some path here, as argument, receiver or capture,
    /// without a summary that names what it does with them. They may have changed, and so
    /// may everything that they hold and every object that they are a part of.
    passed: BTreeSet<ValueId>,
    /// Like [`State::passed`], but only because an unknown call was given the value and code
    /// of this file writes nothing through it. Only such a mark can be excused.
    asked: BTreeSet<ValueId>,
    /// Result of an unknown call, or a merge of such results -> the marks in
    /// [`State::asked`] that do not count for it, see [`Run::excuse`].
    excused: BTreeMap<ValueId, BTreeSet<ValueId>>,
    /// Changed objects that have no name here any more, each as the parameter that it was
    /// read from, if that is known. Any object of the caller and any result of an unknown
    /// call may be one of them, and this is never excused.
    lost: BTreeSet<Option<u32>>,
    /// Values stored into an object that other code may find. They count as given at the
    /// next call that may run other code.
    stored_out: BTreeSet<ValueId>,
    /// Values that were defined after the last change that was recorded, on every path to
    /// here. An earlier mark of a holder is about what they were before.
    renewed: BTreeSet<ValueId>,
    /// The part of [`State::renewed`] that is a row which a loader returned since then.
    loaded: BTreeSet<ValueId>,
}

/// What a receiver returned and was given, in the whole function.
#[derive(Default)]
struct Dealt {
    made: BTreeSet<ValueId>,
    given: BTreeSet<ValueId>,
}

/// Methods that change their receiver or their first argument. They are no lookups.
const CHANGING_METHODS: [&str; 24] = [
    "assign",
    "defineProperty",
    "defineProperties",
    "setPrototypeOf",
    "deleteProperty",
    "set",
    "push",
    "pop",
    "shift",
    "unshift",
    "splice",
    "sort",
    "reverse",
    "fill",
    "copyWithin",
    "append",
    "extend",
    "insert",
    "update",
    "setdefault",
    "clear",
    "remove",
    "setattr",
    "delattr",
];

#[derive(Clone, Debug, PartialEq, Eq)]
struct Exits {
    normal: State,
    unwind: Option<State>,
    // Local vectors here contain only handler-live columns, in local
    // declaration order. Memory and escapes include all input effects.
    failures: Vec<(u32, State)>,
}

#[derive(Default)]
struct Record {
    normal_edges: BTreeMap<InstrRef, BlockId>,
    region_edges: BTreeMap<InstrRef, Option<BlockId>>,
    request: Option<Projection>,
    projection: Option<ValueId>,
    instrs: BTreeMap<InstrRef, InstrValues>,
    reads: BTreeMap<(Point, LocalId), ValueId>,
}

/// Two values may designate the same object when their alternatives overlap.
/// Descend phis on either side, and strip matching field names in lockstep.
/// Never walk back up a phi and down its sibling. Epochs distinguish
/// proofs, but a conditional store or write via a phi can advance the
/// epoch without replacing the object on every path. Invalidation must
/// therefore also account for saved projections from earlier epochs.
fn may_alias(
    values: &[ValueKey],
    inputs: &BTreeMap<ValueId, BTreeSet<ValueId>>,
    rows: &Rows,
    mut left: ValueId,
    mut right: ValueId,
) -> bool {
    // Without a phi there is one way down, so most pairs are decided without a search.
    loop {
        if left == right {
            return true;
        }
        match (&values[left.index()], &values[right.index()]) {
            (ValueKey::Phi(..), _) | (_, ValueKey::Phi(..)) => break,
            (
                ValueKey::Proj {
                    base: x, field: f, ..
                },
                ValueKey::Proj {
                    base: y, field: g, ..
                },
            ) if f == g => (left, right) = (*x, *y),
            (ValueKey::Proj { .. }, _) | (_, ValueKey::Proj { .. }) => return false,
            _ => {
                return matches!(
                    (rows.get(&left), rows.get(&right)),
                    (Some(x), Some(y)) if !x.is_disjoint(y)
                );
            }
        }
    }
    let mut pending = vec![(left, right)];
    let mut seen = BTreeSet::new();
    while let Some((a, b)) = pending.pop() {
        if a == b || matches!((rows.get(&a), rows.get(&b)), (Some(x), Some(y)) if !x.is_disjoint(y))
        {
            return true;
        }
        if !seen.insert((a, b)) {
            continue;
        }
        if let Some(options) = inputs.get(&a) {
            pending.extend(options.iter().map(|&v| (v, b)));
        }
        if let Some(options) = inputs.get(&b) {
            pending.extend(options.iter().map(|&v| (a, v)));
        }
        if let (
            ValueKey::Proj {
                base: x, field: f, ..
            },
            ValueKey::Proj {
                base: y, field: g, ..
            },
        ) = (&values[a.index()], &values[b.index()])
            && f == g
        {
            pending.push((*x, *y));
        }
    }
    false
}

/// Fresh await result -> possible source promises. These are aliases for
/// writes and escape only. Never use the alternatives to prove equality.
type Rows = BTreeMap<ValueId, BTreeSet<ValueId>>;

/// Value -> every value it may be, itself included.
type Names = BTreeMap<ValueId, Rc<Values>>;

/// Object and field -> what a field write put there.
type Named = BTreeMap<(ValueId, Field), BTreeSet<ValueId>>;

/// The last result of [`Run::names`] without extra holders.
#[derive(Default)]
struct KeptNames {
    /// [`Run::alias_facts`] when `names` was made.
    facts: usize,
    /// How many values were known not to be objects of the caller when `names` was made.
    not_caller: usize,
    /// Whether a holder was read from a field. `names` is empty until then.
    needed: bool,
    names: Rc<Names>,
    /// `names` with every extra holder that was asked for since. An extra holder never
    /// changes what another value may be, so one map serves all of them.
    extended: Rc<Names>,
}

/// Values that are compared with others as one group. [`may_alias`] can only be true for
/// two different values if one of them is a phi, or both are reads, or both are rows.
#[derive(Debug, Default, PartialEq, Eq)]
struct Group {
    values: Values,
    phis: Vec<ValueId>,
    reads: Vec<ValueId>,
    rows: Vec<ValueId>,
    /// Whether one of them may be an object of the caller.
    caller: bool,
}

/// Results of walks over the alias tables. They are dropped when a table grows.
#[derive(Default)]
struct KeptWalks {
    /// [`Run::facts`] when the first of these results was made.
    facts: usize,
    caller: BTreeMap<ValueId, bool>,
    /// Holder -> the values through which something put into it can be found.
    parts: BTreeMap<ValueId, Rc<Group>>,
    /// Value -> what [`Run::extend_reach`] adds for it.
    next: BTreeMap<ValueId, Rc<Values>>,
    /// Value and whether parameters are kept apart -> what a change of it may reach.
    below: BTreeMap<(ValueId, bool), Rc<Values>>,
    /// The last set of shared objects, and everything that can be found through it.
    shared: Option<(BTreeSet<ValueId>, Rc<Group>)>,
    /// The last [`State::given`] and [`State::stores`], and everything that other code can
    /// find through them.
    given: Option<(BTreeSet<ValueId>, BTreeSet<InstrRef>, Rc<Group>)>,
    /// Value -> [`Run::may_be_unnamed`].
    unnamed: BTreeMap<ValueId, bool>,
    /// The last [`State::stores`], and value -> [`Run::is_unlisted`] for them.
    unlisted: (BTreeSet<InstrRef>, BTreeMap<ValueId, bool>),
    /// The last [`State::stores`], and [`Run::names_so_far`] for them.
    so_far: Option<(BTreeSet<InstrRef>, Rc<Names>)>,
    /// The last [`State::stores`], and value -> [`Run::any_stored_in`] for them.
    stored: (BTreeSet<InstrRef>, BTreeMap<ValueId, Rc<BTreeSet<ValueId>>>),
    /// The last set of objects that may hold an unknown closure, and all their parts.
    holders: Option<(BTreeSet<ValueId>, Rc<Group>)>,
}

/// What is known about where fresh values come from.
#[derive(Clone, Debug, Default)]
struct Origins {
    /// Results that cannot be an object the caller supplied. Any other
    /// instruction result may be one, so a new kind of result fails closed.
    not_caller: BTreeSet<ValueId>,
    /// Await result -> every source it ever had, across rounds. Awaiting a
    /// value that is not a promise returns that value.
    awaited: BTreeMap<ValueId, BTreeSet<ValueId>>,
    /// What was given to a check that is about its own result. The result may be the same
    /// object, so a new object or a loaded row has a second name from there on, and a
    /// change under one name counts for the other as it does for an object of the caller.
    returned: BTreeSet<ValueId>,
}

impl Origins {
    fn may_be_caller_object(
        &self,
        values: &[ValueKey],
        phi_inputs: &BTreeMap<ValueId, BTreeSet<ValueId>>,
        value: ValueId,
    ) -> bool {
        let mut seen = BTreeSet::new();
        let mut pending = vec![value];
        while let Some(next) = pending.pop() {
            if !seen.insert(next) {
                continue;
            }
            if self.returned.contains(&next) {
                return true;
            }
            match &values[next.index()] {
                ValueKey::Param(_) | ValueKey::This => return true,
                ValueKey::Const(_) | ValueKey::Undef(_) => {}
                ValueKey::Proj { base, .. } => pending.push(*base),
                ValueKey::Phi(..) => pending.extend(phi_inputs.get(&next).into_iter().flatten()),
                ValueKey::Def(_) => match self.awaited.get(&next) {
                    Some(sources) => pending.extend(sources),
                    None if self.not_caller.contains(&next) => {}
                    None => return true,
                },
            }
        }
        false
    }
}

/// Escape closure over a set of roots.
struct Escape<'a> {
    values: &'a [ValueKey],
    roots: &'a BTreeSet<ValueId>,
    phi_inputs: &'a BTreeMap<ValueId, BTreeSet<ValueId>>,
    rows: &'a Rows,
    origins: &'a Origins,
    caller_given: bool,
}

impl Escape<'_> {
    /// Whether `value` is escaped: a root, a `Proj` of an escaped base, or a phi with an
    /// escaped input, or a possible caller object once any was given away.
    /// Iterative, so deep chains can't exhaust the stack.
    fn contains(&self, value: ValueId) -> bool {
        if self.caller_given
            && self
                .origins
                .may_be_caller_object(self.values, self.phi_inputs, value)
        {
            return true;
        }
        let mut seen = BTreeSet::new();
        let mut pending = vec![value];
        while let Some(next) = pending.pop() {
            if !seen.insert(next) {
                continue;
            }
            if self.roots.contains(&next) {
                return true;
            }
            // Escaping a projected phi input also escapes the corresponding
            // projection through the phi, and conversely. Do not promote
            // possible aliases into new escape roots.
            if (matches!(self.values[next.index()], ValueKey::Proj { .. })
                || self.rows.contains_key(&next))
                && self.roots.iter().any(|root| {
                    (matches!(self.values[root.index()], ValueKey::Proj { .. })
                        || self.rows.contains_key(root))
                        && may_alias(self.values, self.phi_inputs, self.rows, next, *root)
                })
            {
                return true;
            }
            match self.values.get(next.index()) {
                Some(ValueKey::Proj { base, .. }) => pending.push(*base),
                Some(ValueKey::Phi(..)) => {
                    if let Some(inputs) = self.phi_inputs.get(&next) {
                        pending.extend(inputs.iter().copied());
                    }
                }
                _ => {}
            }
        }
        false
    }
}

/// The structural CFG merges all pending completions inside a finalizer.
/// A normal exit can only resume its own entering site. On that path a
/// local never defined during cleanup still denotes the site's value.
#[derive(Default)]
struct Resumes {
    sites: BTreeMap<BlockId, (BlockId, usize)>,
    writes: Vec<BTreeSet<LocalId>>,
}

impl Resumes {
    fn new(function: &FunctionIr) -> Self {
        if function.finalizers().is_empty() {
            return Self::default();
        }
        let mut sites = BTreeMap::new();
        let mut ambiguous = BTreeSet::new();
        let mut preds = BTreeMap::<_, Vec<_>>::new();
        // Include unreachable predecessors too. A private resume must have
        // exactly one owner and no other way in.
        for block in function.block_ids() {
            let term = function.blocks()[block.index()].terminator();
            if let Terminator::EnterFinally {
                finalizer, resume, ..
            } = term
                && sites.insert(*resume, (block, finalizer.index())).is_some()
            {
                ambiguous.insert(*resume);
            }
            for to in term.successors() {
                preds.entry(to).or_default().push(term);
            }
        }
        sites.retain(|resume, (_, id)| {
            !ambiguous.contains(resume)
                && preds.get(resume).is_some_and(|incoming| {
                    incoming.iter().all(|term| match term {
                        Terminator::ExitFinally { finalizer, .. } => finalizer.index() == *id,
                        _ => false,
                    })
                })
        });
        let writes = function
            .finalizers()
            .iter()
            .enumerate()
            .map(|(id, body)| Self::writes(function, id, body.entry))
            .collect();
        Self { sites, writes }
    }

    // Immediate body membership misses nested cleanups. Include
    // handlers, overrides and even possibly failed definitions.
    fn writes(function: &FunctionIr, id: usize, entry: BlockId) -> BTreeSet<LocalId> {
        let mut seen = BTreeSet::new();
        let mut pending = vec![entry];
        let mut writes = BTreeSet::new();
        while let Some(block) = pending.pop() {
            if !seen.insert(block) {
                continue;
            }
            let b = &function.blocks()[block.index()];
            writes.extend(b.instrs().iter().filter_map(Instr::dst));
            if !matches!(b.terminator(), Terminator::ExitFinally { finalizer, .. } if finalizer.index() == id)
            {
                pending.extend(b.terminator().successors());
            }
        }
        writes
    }
}

/// `values` and every value that [`Run::links`] connects with them.
fn connected(
    links: &BTreeMap<ValueId, BTreeSet<ValueId>>,
    values: impl IntoIterator<Item = ValueId>,
) -> BTreeSet<ValueId> {
    let mut seen = BTreeSet::new();
    let mut pending: Vec<ValueId> = values.into_iter().collect();
    while let Some(next) = pending.pop() {
        if seen.insert(next) {
            pending.extend(links.get(&next).into_iter().flatten());
        }
    }
    seen
}

/// Whether a value that is raised while an exception is handled holds that exception, as in
/// Python. A `throw` of the TypeScript and JavaScript family changes nothing in the thrown
/// value. Any other language counts as one like Python.
fn raised_value_holds_handled(function: &SemanticKey) -> bool {
    let path = function.repo_path().as_str();
    !matches!(
        path.rsplit_once('.').map(|(_, extension)| extension),
        Some("ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs")
    )
}

struct Run<'a> {
    /// See [`CallModel::leaves_out_changed`].
    strict: bool,
    resumes: Resumes,
    function: &'a FunctionIr,
    model: &'a dyn CallModel,
    cfg: &'a Cfg,
    interner: Interner,
    /// Every input any phi ever had, across rounds (conservative for escape closure).
    phi_inputs: BTreeMap<ValueId, BTreeSet<ValueId>>,
    rows: Rows,
    /// Result of a helper call -> the arguments that it may be rejected with, across rounds.
    /// Whoever is given such a promise can catch them.
    rejects: BTreeMap<ValueId, BTreeSet<ValueId>>,
    origins: Origins,
    /// Value -> every value that may have been put into it, across rounds.
    holds: BTreeMap<ValueId, BTreeSet<ValueId>>,
    /// The part of `holds` that may be under any field.
    unnamed: BTreeMap<ValueId, BTreeSet<ValueId>>,
    /// The part of `unnamed` that [`Run::hold`] was told without the instruction. It counts
    /// everywhere, see [`Run::names_so_far`].
    always: BTreeMap<ValueId, BTreeSet<ValueId>>,
    /// The part of `holds` that a field write put under this field.
    named: Named,
    kept_names: RefCell<KeptNames>,
    kept_walks: RefCell<KeptWalks>,
    /// The number of entries in all tables that say what a value may be or hold. The
    /// tables only grow, so an equal number means that nothing changed.
    facts: usize,
    /// Whether this function allocates a closure that may change something.
    has_closure: bool,
    /// Result of an opaque call -> every input it had. It may be one of them.
    given_back: BTreeMap<ValueId, BTreeSet<ValueId>>,
    /// Results of calls of other code that were given a caught value, with all inputs of
    /// the call. See [`Run::check_reaches_caught`].
    caught_results: BTreeMap<ValueId, BTreeSet<ValueId>>,
    /// What a call of unknown code was given, across rounds: a call whose own effect is
    /// unknown, or a helper that hands its inputs on. A call that is only given a caught value
    /// does not count here. See [`Run::is_closed_around_caught`].
    given_to_unknown: BTreeSet<ValueId>,
    /// Result of a helper with a known summary, or an object that it writes to -> what the
    /// helper could put into it. Only the search from [`State::open_inputs`],
    /// [`Run::family`] and [`Run::link_caught`] follow it.
    made_of: BTreeMap<ValueId, BTreeSet<ValueId>>,
    /// Results that unknown code made or was given by the call itself. What the call was
    /// given is followed by [`Run::handed_on`], so such a result is no other object of here.
    foreign: BTreeSet<ValueId>,
    /// What each caught value may be or may hold. This holds for the caught value itself
    /// only, not for the other objects of the caller that it may be.
    caught_from: BTreeMap<ValueId, BTreeSet<ValueId>>,
    /// Results of unknown code. Awaiting or iterating one may throw what that code made.
    unknown_results: BTreeSet<ValueId>,
    /// The [`Run::family`] of every value that this function puts into an object which it
    /// did not make, each with that object. It may be one of the caller. Holds for the
    /// whole body, so it does not matter whether a value was given away before or after it
    /// was stored. An object of the caller is left out, [`State::caller_given`] covers it.
    /// Without an object, code of the file put the value into one that has no name here.
    attached: BTreeSet<(Option<ValueId>, ValueId)>,
    /// Field write -> the object that it wrote and the value that it stored there, from the
    /// last round. A read whose epoch is this write, from this very object, is that value.
    stores: BTreeMap<InstrRef, (ValueId, ValueId)>,
    /// Result of a helper of this file that is not known to be new -> what the helper was
    /// given or captured. It may be one of these. The same for a check that is about its
    /// result, see [`CallModel::returns_checked`].
    handed_back: BTreeMap<ValueId, BTreeSet<ValueId>>,
    /// Element taken out of a collection -> that collection.
    elements: BTreeMap<ValueId, BTreeSet<ValueId>>,
    /// Values that a check or a write is about, rows, and objects with a field that code of
    /// this file reads or writes. Holds for the whole body.
    protected: BTreeSet<ValueId>,
    /// See [`key_reads`].
    key_reads: BTreeMap<InstrRef, InstrRef>,
    /// See [`last_writes`].
    last_writes: BTreeSet<InstrRef>,
    /// Object -> the unknown calls whose argument it was read for, when that is all that the
    /// read is used for.
    key_bases: BTreeMap<ValueId, BTreeSet<InstrRef>>,
    /// Receiver of an unknown call -> what it returned and was given. Holds for the whole
    /// body.
    dealt: BTreeMap<ValueId, Dealt>,
    /// What a helper returned or wrote to that may hold a closure of the helper which writes
    /// a field.
    writers: BTreeSet<ValueId>,
    /// Every field under which this function, or code of the file that it runs, stores
    /// something in an object that it did not make. Holds for the whole body too.
    stored_fields: WrittenFields,
    /// Field write -> every object it ever wrote to and every value it ever put there,
    /// across rounds. With one object, a read of it at the epoch of that write finds
    /// nothing else, see [`Run::stored_in`].
    stored_at: BTreeMap<InstrRef, (BTreeSet<ValueId>, BTreeSet<ValueId>)>,
    /// Instruction -> what it put into which object, and under which field if that is known,
    /// across rounds. In `unnamed` the object of a computed read is also connected with the
    /// key, and an element that a loop or such a read took out with that object, but none of
    /// them holds the other by that, so they are not listed here.
    put: BTreeMap<InstrRef, BTreeSet<(ValueId, Option<Field>, ValueId)>>,
    /// Every block that can reach itself. A value that is made there is one value here, but
    /// may be a different object each time.
    repeated: BTreeSet<BlockId>,
    /// The captured values of every closure that this function allocates.
    captured: BTreeMap<SemanticKey, BTreeSet<ValueId>>,
    /// The blocks that may run while this function handles an exception, see
    /// [`crate::interproc::summary::handler_region`].
    in_handler: BTreeSet<usize>,
    /// The locals that some closure of this function captures.
    captured_locals: BTreeSet<LocalId>,
    /// See [`spread_locals`].
    spread_locals: BTreeSet<LocalId>,
    // Loop-carried row provenance can grow after local ids stabilize.
    aliases_changed: bool,
}

impl Run<'_> {
    /// Gives every level of `path` its value at entry, before any instruction is
    /// numbered. The parameter is looked up, never created: a function without it has no
    /// such value.
    fn intern_entry_path(&mut self, path: &ParamRole) {
        let Some(&param) = self.interner.ids.get(&ValueKey::Param(path.index)) else {
            return;
        };
        path.fields.iter().fold(param, |base, field| {
            self.interner.intern(ValueKey::Proj {
                base,
                field: Field::new(field),
                epoch: Epoch::Entry,
            })
        });
    }

    fn entry_state(&mut self) -> State {
        let locals = self.function.locals().len();
        let mut env = Vec::with_capacity(locals);
        for local in self.function.local_ids() {
            env.push(self.interner.intern(ValueKey::Undef(local)));
        }
        for (position, param) in self.function.params().iter().enumerate() {
            let position = u32::try_from(position).unwrap_or(u32::MAX);
            env[param.index()] = self.interner.intern(ValueKey::Param(position));
        }
        State {
            env,
            mem: BTreeMap::new(),
            escaped: BTreeSet::new(),
            caller_given: false,
            given_closures: BTreeSet::new(),
            made_closures: BTreeSet::new(),
            given_away: BTreeSet::new(),
            given: BTreeSet::new(),
            stores: BTreeSet::new(),
            closure_kept: false,
            shared: BTreeSet::new(),
            closure_lost: false,
            open: BTreeSet::new(),
            open_inputs: BTreeSet::new(),
            thrown: BTreeSet::new(),
            unknown_given: false,
            thrown_unknown: false,
            caught_unknown: BTreeSet::new(),
            caught_kept: false,
            checked_after_caught: false,
            written_later: WrittenFields::None,
            stored_given: false,
            kept: BTreeSet::new(),
            written: BTreeSet::new(),
            passed: BTreeSet::new(),
            asked: BTreeSet::new(),
            excused: BTreeMap::new(),
            lost: BTreeSet::new(),
            stored_out: BTreeSet::new(),
            renewed: BTreeSet::new(),
            loaded: BTreeSet::new(),
        }
    }

    /// The state at a block's entry: the join of its computed predecessors (and of the
    /// function entry, for the entry block).
    fn join(
        &mut self,
        block: BlockId,
        entry_state: &State,
        exits: &[Option<Exits>],
        mut phis: Option<&mut Vec<Phi>>,
    ) -> State {
        let mut incoming = Vec::new();
        if block == self.function.entry() {
            incoming.push((None, None, entry_state));
        }
        for &pred in self.cfg.preds(block) {
            let Some(exits) = &exits[pred.index()] else {
                continue;
            };
            match self.function.blocks()[pred.index()].terminator() {
                Terminator::Region { unwind, .. } if *unwind == block => {
                    incoming.extend(
                        exits
                            .failures
                            .iter()
                            .map(|(index, state)| (Some(pred), Some(*index), state)),
                    );
                }
                Terminator::Completion { unwind, .. } if *unwind == block => {
                    if let Some(state) = &exits.unwind {
                        incoming.push((Some(pred), None, state));
                    }
                }
                _ => incoming.push((Some(pred), None, &exits.normal)),
            }
        }
        let Some((_, failure, first)) = incoming.first() else {
            return entry_state.clone();
        };
        // Join heap and escape roots on the actual exit edges first,
        // including the escape closure of any replaced phi. Never rewind
        // memory to the entering site. Live, unwritten locals are live all
        // the way through cleanup, so live_values includes their phi inputs
        // when expanding clobbers and field writes.
        let mut state = if incoming.len() == 1 && failure.is_none() {
            (*first).clone()
        } else {
            self.merge(block, &incoming, phis.as_deref_mut())
        };
        if let Some(&(site, id)) = self.resumes.sites.get(&block)
            && let Some(source) = &exits[site.index()]
        {
            let preserved =
                |local| self.cfg.live_in(block, local) && !self.resumes.writes[id].contains(&local);
            for local in self.function.local_ids().filter(|&l| preserved(l)) {
                state.env[local.index()] = source.normal.env[local.index()];
            }
            if let Some(phis) = phis {
                phis.retain(|phi| !preserved(phi.local));
            }
        }
        state
    }

    fn merge(
        &mut self,
        block: BlockId,
        incoming: &[(Option<BlockId>, Option<u32>, &State)],
        mut phis: Option<&mut Vec<Phi>>,
    ) -> State {
        let mut column = 0;
        let mut env = Vec::with_capacity(self.function.locals().len());
        let mut changed_phis: (BTreeSet<ValueId>, BTreeSet<ValueId>) = Default::default();
        let mut excused = self.merge_excuses(incoming.iter().map(|(_, _, state)| *state));
        for local in self.function.local_ids() {
            let index = local.index();
            if !self.cfg.live_in(block, local) {
                env.push(self.interner.intern(ValueKey::Undef(local)));
                continue;
            }
            let slot = column;
            column += 1;
            let value = |failure: Option<u32>, state: &State| {
                state.env[if failure.is_some() { slot } else { index }]
            };
            let phi_key = ValueKey::Phi(block, local);
            let phi_id = self.interner.ids.get(&phi_key).copied();
            let distinct: BTreeSet<ValueId> = incoming
                .iter()
                .map(|(_, failure, state)| value(*failure, state))
                .filter(|value| Some(*value) != phi_id)
                .collect();
            if distinct.len() == 1
                && let Some(only) = distinct.first()
            {
                env.push(*only);
                continue;
            }
            let phi = self.interner.intern(phi_key);
            let inputs = self.phi_inputs.entry(phi).or_default();
            for (_, failure, state) in incoming {
                let new = inputs.insert(value(*failure, state));
                self.facts += usize::from(new);
                self.aliases_changed |= new;
            }
            // The merged value is recorded itself, so the record of an input may be dropped
            // where that input is defined again (a loop).
            for (_, failure, state) in incoming {
                let (written, given) = self.changed(state, value(*failure, state), false, true);
                if given {
                    changed_phis.1.insert(phi);
                } else if written {
                    changed_phis.0.insert(phi);
                }
            }
            if self.strict {
                // A mark is excused for the merged value only if it does not count for the
                // value of any path that has the mark.
                let marks: BTreeSet<ValueId> = incoming
                    .iter()
                    .flat_map(|(_, _, state)| state.asked.iter().copied())
                    .filter(|mark| {
                        incoming.iter().all(|(_, failure, state)| {
                            let from = value(*failure, state);
                            !state.asked.contains(mark)
                                || self.excuses(state, from).is_some_and(|e| e.contains(mark))
                                || !self.touches(*mark, from, false)
                        })
                    })
                    .collect();
                excused.insert(phi, marks);
            }
            if let Some(phis) = phis.as_deref_mut() {
                phis.push(Phi {
                    local,
                    value: phi,
                    inputs: incoming
                        .iter()
                        .map(|(from, failure, state)| PhiInput {
                            failure: *failure,
                            from: *from,
                            value: value(*failure, state),
                        })
                        .collect(),
                });
            }
            env.push(phi);
        }

        let mut escaped = BTreeSet::new();
        let mut keys = BTreeSet::new();
        for (_, _, state) in incoming {
            escaped.extend(state.escaped.iter().copied());
            keys.extend(state.mem.keys().copied());
        }
        // An escaped phi (one that came around a back edge escaped) escapes its inputs,
        // including any new ones. A phi with an escaped input is escaped by closure
        // (`Escape`), which must not escape its other inputs.
        for value in &env {
            if escaped.contains(value)
                && let Some(inputs) = self.phi_inputs.get(value)
            {
                escaped.extend(inputs.iter().copied());
            }
        }

        let mut mem = BTreeMap::new();
        let default = Mem::default();
        for value in keys {
            let states: Vec<&Mem> = incoming
                .iter()
                .map(|(_, _, state)| state.mem.get(&value).unwrap_or(&default))
                .collect();
            let joined = Epoch::Join(block);
            let wild = agree(states.iter().map(|mem| mem.wild), joined);
            let mut fields = BTreeMap::new();
            let names: BTreeSet<&Field> = states.iter().flat_map(|mem| mem.fields.keys()).collect();
            for field in names {
                let epoch = agree(states.iter().map(|mem| mem.epoch(field)), joined);
                if epoch != wild {
                    fields.insert(field.clone(), epoch);
                }
            }
            let merged = Mem { wild, fields };
            if merged != default {
                mem.insert(value, merged);
            }
        }
        let caller_given = incoming.iter().any(|(_, _, state)| state.caller_given);
        let given_closures = incoming
            .iter()
            .flat_map(|(_, _, state)| state.given_closures.iter().copied())
            .collect();
        let made_closures = incoming
            .iter()
            .flat_map(|(_, _, state)| state.made_closures.iter().copied())
            .collect();
        let given = incoming
            .iter()
            .flat_map(|(_, _, state)| state.given.iter().copied())
            .collect();
        let stores = incoming
            .iter()
            .flat_map(|(_, _, state)| state.stores.iter().copied())
            .collect();
        let given_away = incoming
            .iter()
            .flat_map(|(_, _, state)| state.given_away.iter().copied())
            .collect();
        let closure_kept = incoming.iter().any(|(_, _, state)| state.closure_kept);
        let shared = incoming
            .iter()
            .flat_map(|(_, _, state)| state.shared.iter().copied())
            .collect();
        let closure_lost = incoming.iter().any(|(_, _, state)| state.closure_lost);
        let open = incoming
            .iter()
            .flat_map(|(_, _, state)| state.open.iter().copied())
            .collect();
        let open_inputs = incoming
            .iter()
            .flat_map(|(_, _, state)| state.open_inputs.iter().copied())
            .collect();
        let thrown = incoming
            .iter()
            .flat_map(|(_, _, state)| state.thrown.iter().copied())
            .collect();
        let unknown_given = incoming.iter().any(|(_, _, state)| state.unknown_given);
        let thrown_unknown = incoming.iter().any(|(_, _, state)| state.thrown_unknown);
        let caught_unknown = incoming
            .iter()
            .flat_map(|(_, _, state)| state.caught_unknown.iter().copied())
            .collect();
        let caught_kept = incoming.iter().any(|(_, _, state)| state.caught_kept);
        let checked_after_caught = incoming
            .iter()
            .any(|(_, _, state)| state.checked_after_caught);
        let mut written_later = WrittenFields::None;
        for (_, _, state) in incoming {
            written_later.join(&state.written_later);
        }
        let stored_given = incoming.iter().any(|(_, _, state)| state.stored_given);
        let kept = incoming
            .iter()
            .flat_map(|(_, _, state)| state.kept.iter().copied())
            .collect();
        // A change on any path to here counts.
        let (mut written, mut passed) = changed_phis;
        let mut stored_out = BTreeSet::new();
        let (mut asked, mut lost) = (BTreeSet::new(), BTreeSet::new());
        for (_, _, state) in incoming {
            asked.extend(state.asked.iter().copied());
            lost.extend(state.lost.iter().copied());
            written.extend(state.written.iter().copied());
            passed.extend(state.passed.iter().copied());
            stored_out.extend(state.stored_out.iter().copied());
        }
        let on_every_path = |set: fn(&State) -> &BTreeSet<ValueId>| -> BTreeSet<ValueId> {
            let mut states = incoming.iter().map(|(_, _, state)| set(state));
            let mut kept = states.next().cloned().unwrap_or_default();
            for other in states {
                kept.retain(|value| other.contains(value));
            }
            kept
        };
        let renewed = on_every_path(|state| &state.renewed);
        let loaded = on_every_path(|state| &state.loaded);
        State {
            env,
            mem,
            escaped,
            caller_given,
            given_closures,
            made_closures,
            given_away,
            given,
            stores,
            closure_kept,
            shared,
            closure_lost,
            open,
            open_inputs,
            thrown,
            unknown_given,
            thrown_unknown,
            caught_unknown,
            caught_kept,
            checked_after_caught,
            written_later,
            stored_given,
            kept,
            written,
            passed,
            asked,
            excused,
            lost,
            stored_out,
            renewed,
            loaded,
        }
    }

    /// The parameters, and the receiver once the function uses it. The rounds
    /// repeat until nothing changes, so events before its first use see it too.
    fn caller_objects(&self) -> impl Iterator<Item = ValueId> + '_ {
        let params = 0..self.function.params().len() as u32;
        params
            .map(ValueKey::Param)
            .chain([ValueKey::This])
            .filter_map(|key| self.interner.ids.get(&key).copied())
    }

    fn may_be_caller_object(&self, value: ValueId) -> bool {
        let fresh = || {
            self.origins
                .may_be_caller_object(&self.interner.values, &self.phi_inputs, value)
        };
        let result = *self.walks().caller.entry(value).or_insert_with(fresh);
        #[cfg(test)]
        assert_eq!(result, fresh(), "a kept caller object is out of date");
        result
    }

    /// The kept results, emptied if a table grew since they were made.
    fn walks(&self) -> RefMut<'_, KeptWalks> {
        #[cfg(test)]
        assert_eq!(self.facts, self.alias_facts(), "a table grew unnoticed");
        let mut walks = self.kept_walks.borrow_mut();
        if walks.facts != self.facts {
            *walks = KeptWalks {
                facts: self.facts,
                ..KeptWalks::default()
            };
        }
        walks
    }

    fn group(&self, values: Values) -> Group {
        let mut group = Group::default();
        for value in values.iter() {
            match &self.interner.values[value.index()] {
                ValueKey::Phi(..) => group.phis.push(value),
                ValueKey::Proj { .. } => group.reads.push(value),
                _ if self.rows.contains_key(&value) => group.rows.push(value),
                _ => {}
            }
            group.caller = group.caller || self.may_be_caller_object(value);
        }
        group.values = values;
        group
    }

    /// Whether `value` and one of `group` may be the same object by [`may_alias`].
    fn may_be_in(&self, value: ValueId, group: &Group) -> bool {
        if group.values.contains(value) {
            return true;
        }
        let alias = |other: ValueId| {
            may_alias(
                &self.interner.values,
                &self.phi_inputs,
                &self.rows,
                value,
                other,
            )
        };
        match &self.interner.values[value.index()] {
            ValueKey::Phi(..) => group.values.iter().any(alias),
            ValueKey::Proj { .. } => group.phis.iter().chain(&group.reads).copied().any(alias),
            _ if self.rows.contains_key(&value) => {
                group.phis.iter().chain(&group.rows).copied().any(alias)
            }
            _ => group.phis.iter().copied().any(alias),
        }
    }

    /// Escapes a value that is given away. Escaping a phi escapes every input, even
    /// when the phi already counted as escaped through one of them. Giving away a
    /// possible caller object escapes all of them. `newly` gets values not escaped
    /// before; the parameters stand for the caller objects, so that a summary of
    /// this function reports them.
    fn escape(&self, state: &mut State, value: ValueId, newly: &mut BTreeSet<ValueId>) {
        self.give(state, value);
        self.escape_captured(state, value, newly);
    }

    /// Records an object that other code has from now on. A literal is no object.
    fn give(&self, state: &mut State, value: ValueId) {
        if !self.is_const(value) {
            state.given.insert(value);
        }
    }

    fn is_const(&self, value: ValueId) -> bool {
        matches!(self.interner.values[value.index()], ValueKey::Const(_))
    }

    /// [`Run::escape`] for a value that a closure captures. Other code gets it only with
    /// the closure, which holds it.
    fn escape_captured(&self, state: &mut State, value: ValueId, newly: &mut BTreeSet<ValueId>) {
        self.escape_stored(state, value, newly);
        if !state.stored_given && self.is_stored(value, None) {
            state.stored_given = true;
            newly.extend(self.caller_objects());
        }
    }

    /// Records that `value` was put into `holder`, which other code has. That is a gift only
    /// if the value is stored in a third object too.
    fn give_into(
        &self,
        state: &mut State,
        holder: ValueId,
        value: ValueId,
        newly: &mut BTreeSet<ValueId>,
    ) {
        if !state.stored_given && self.is_stored(value, Some(holder)) {
            state.stored_given = true;
            newly.extend(self.caller_objects());
        }
    }

    /// [`Run::escape`] for a value that is only put into another object. No other code gets
    /// it by that, so an object that this function stored itself does not count as given.
    fn escape_stored(&self, state: &mut State, value: ValueId, newly: &mut BTreeSet<ValueId>) {
        self.escape_only(state, value, newly);
        if !state.caller_given
            && self
                .given_with(value)
                .into_iter()
                .any(|given| self.may_be_caller_object(given))
        {
            state.caller_given = true;
            newly.extend(self.caller_objects());
        }
    }

    /// Everything that is given away with a value, itself first: the phi inputs it may be,
    /// and what a promise among them may be rejected with.
    fn given_with(&self, value: ValueId) -> Vec<ValueId> {
        let mut seen = BTreeSet::new();
        let mut given = Vec::new();
        let mut pending = vec![value];
        while let Some(next) = pending.pop() {
            if !seen.insert(next) {
                continue;
            }
            given.push(next);
            for known in [&self.phi_inputs, &self.rejects] {
                pending.extend(known.get(&next).into_iter().flatten().copied());
            }
        }
        given
    }

    /// Escapes a value and what is given away with it, see [`Run::given_with`], but not the
    /// other caller objects.
    fn escape_only(&self, state: &mut State, value: ValueId, newly: &mut BTreeSet<ValueId>) {
        for next in self.given_with(value) {
            let before = self.is_held(state, next);
            if state.escaped.insert(next) && !before {
                newly.insert(next);
            }
        }
    }

    /// Records that a fresh result is already held elsewhere. Nothing is given away
    /// here, so the caller objects keep their state.
    fn mark_escaped(&self, state: &mut State, value: ValueId, newly: &mut BTreeSet<ValueId>) {
        if !self.is_held(state, value) {
            newly.insert(value);
        }
        state.escaped.insert(value);
    }

    /// Every value the state can reach: locals' values, memory and escape roots, and the
    /// bases and phi inputs behind them.
    fn live_values(&self, state: &State) -> BTreeSet<ValueId> {
        self.live_values_before(state, None)
    }

    /// [`Run::live_values`] as it was before the instruction `at` changed memory. A read
    /// at the epoch that `at` starts happens after `at`, so `at` cannot change what it
    /// found; only a value that the state still holds from an earlier round counts.
    /// No field has that epoch when `at` starts: only `at` makes it, and paths that join
    /// keep an epoch only if all of them have it, which the first path to `at` does not:
    /// the entry block joins the state at function entry too, see [`Run::join`], and that
    /// state has no `Write` epoch. So the filter leaves out only what `at` itself bumped.
    fn live_values_before(&self, state: &State, at: Option<InstrRef>) -> BTreeSet<ValueId> {
        let mut live = BTreeSet::new();
        let mut pending: Vec<ValueId> = state
            .env
            .iter()
            .chain(state.mem.keys())
            .chain(state.escaped.iter())
            .copied()
            .chain(self.caller_objects())
            .collect();
        while let Some(next) = pending.pop() {
            if !live.insert(next) {
                continue;
            }
            match self.interner.values.get(next.index()) {
                Some(ValueKey::Proj { base, .. }) => pending.push(*base),
                Some(ValueKey::Phi(..)) => {
                    if let Some(inputs) = self.phi_inputs.get(&next) {
                        pending.extend(inputs.iter().copied());
                    }
                }
                _ => {}
            }
        }
        // A join can discard the temporary that read a field while the
        // object is still reachable by reading that field again. Interning
        // puts bases before their projections, so one forward pass suffices.
        for (i, key) in self.interner.values.iter().enumerate() {
            if let ValueKey::Proj { base, field, epoch } = key
                && live.contains(base)
                && at.is_none_or(|at| *epoch != Epoch::Write(at))
                && *epoch
                    == state
                        .mem
                        .get(base)
                        .map_or(Epoch::Entry, |mem| mem.epoch(field))
            {
                live.insert(ValueId(i as u32));
            }
        }
        live
    }

    fn phi_connected(&self, state: &State, base: ValueId) -> BTreeSet<ValueId> {
        if self.phi_inputs.is_empty()
            && self.rows.is_empty()
            && !matches!(self.interner.values[base.index()], ValueKey::Proj { .. })
        {
            return BTreeSet::from([base]);
        }
        let mut connected = self.live_values(state);
        connected
            .retain(|&v| may_alias(&self.interner.values, &self.phi_inputs, &self.rows, base, v));
        connected.insert(base);
        connected
    }

    /// Bumps `(v, field)` for every `v` the written base may be. A base that
    /// may be a heap object (a possible caller object, an escaped value, or a
    /// reference read from the heap) may also be any other heap object, so the
    /// write bumps the same field on every live one as well (§7.4: a write
    /// through an alias invalidates). Only the written field is bumped.
    fn heap_write(
        &self,
        state: &mut State,
        base: ValueId,
        field: &Field,
        at: InstrRef,
        effects: &mut InstrValues,
    ) {
        let connected = self.phi_connected(state, base);
        let heap = self.heap_objects(state);
        let reaches_heap = connected.iter().any(|v| heap.contains(v));
        let written = if reaches_heap {
            connected.union(&heap).copied().collect()
        } else {
            connected
        };
        for value in written {
            state
                .mem
                .entry(value)
                .or_default()
                .fields
                .insert(field.clone(), Epoch::Write(at));
            effects.field_writes.insert((value, field.clone()));
        }
    }

    /// Every live value that may be an object which a name outside this function has too.
    fn heap_objects(&self, state: &State) -> BTreeSet<ValueId> {
        self.heap_objects_before(state, None)
    }

    /// [`Run::heap_objects`] without what is read only after `at`, see
    /// [`Run::live_values_before`].
    fn heap_objects_before(&self, state: &State, at: Option<InstrRef>) -> BTreeSet<ValueId> {
        let mut live = self.live_values_before(state, at);
        live.retain(|&v| {
            self.is_escaped(state, v)
                || matches!(self.interner.values[v.index()], ValueKey::Proj { .. })
                || self.may_be_caller_object(v)
        });
        live
    }

    /// Bumps `fields` of `objects`.
    fn bump(
        &self,
        state: &mut State,
        at: InstrRef,
        objects: BTreeSet<ValueId>,
        fields: &WrittenFields,
        effects: &mut InstrValues,
    ) {
        for object in objects {
            match fields {
                WrittenFields::None => {}
                WrittenFields::Named(names) => {
                    let mem = state.mem.entry(object).or_default();
                    for field in names {
                        mem.fields.insert(field.clone(), Epoch::Write(at));
                        effects.field_writes.insert((object, field.clone()));
                    }
                }
                WrittenFields::Any => {
                    let mem = Mem {
                        wild: Epoch::Write(at),
                        fields: BTreeMap::new(),
                    };
                    state.mem.insert(object, mem);
                    effects.clobbered.insert(object);
                }
            }
        }
    }

    /// A write of analyzed code to an object that may be any object of the caller. An
    /// object that this function made is not a parameter, so `made_here` leaves them out.
    fn write_unnamed(
        &self,
        state: &mut State,
        at: InstrRef,
        fields: &WrittenFields,
        made_here: bool,
        effects: &mut InstrValues,
    ) {
        if fields.is_none() {
            return;
        }
        // `at` may have bumped these objects already, as a clobber does; the values read
        // after that are not objects that `at` can change.
        let mut heap = self.heap_objects_before(state, Some(at));
        if made_here {
            heap.retain(|&v| !self.is_input(v));
        }
        self.bump(state, at, heap, fields, effects);
    }

    fn is_input(&self, value: ValueId) -> bool {
        matches!(
            self.interner.values[value.index()],
            ValueKey::Param(_) | ValueKey::This
        )
    }

    /// `value` and every value it may be by a merge or an `await`.
    fn alternatives(&self, value: ValueId) -> BTreeSet<ValueId> {
        let mut seen = BTreeSet::new();
        let mut pending = vec![value];
        while let Some(next) = pending.pop() {
            if seen.insert(next) {
                pending.extend(self.phi_inputs.get(&next).into_iter().flatten());
                pending.extend(self.origins.awaited.get(&next).into_iter().flatten());
            }
        }
        seen
    }

    /// Whether `value` can only be an object that this function allocates and `holds`.
    fn is_made_here(&self, value: ValueId, holds: impl Fn(ValueId) -> bool) -> bool {
        self.alternatives(value).into_iter().all(|of| {
            matches!(
                self.interner.values[of.index()],
                ValueKey::Const(_) | ValueKey::Undef(_) | ValueKey::Phi(..)
            ) || self.origins.awaited.contains_key(&of)
                || self.is_literal(of) && holds(of)
        })
    }

    /// Whether no other code can know the object, see [`State::kept`].
    fn is_unkept(&self, state: &State, value: ValueId) -> bool {
        self.is_made_here(value, |of| !state.kept.contains(&of))
    }

    /// Records objects that were stored, captured, thrown or given to a call.
    fn keep(&self, state: &mut State, values: &[ValueId]) {
        for &value in values {
            let found = self.alternatives(value).into_iter();
            state.kept.extend(found.filter(|&of| self.is_literal(of)));
        }
    }

    /// Every object that may be `values`, a part of one of them, or an object that one of
    /// them is a part of. If the families of two values have nothing in common, nothing in
    /// this function connects them.
    fn family(&self, values: &[ValueId]) -> BTreeSet<ValueId> {
        let mut seen = BTreeSet::new();
        let mut pending = values.to_vec();
        while let Some(next) = pending.pop() {
            // Equal literals are one value here, and [`State::caller_given`] covers what is
            // a part of a parameter.
            if self.is_input(next)
                || matches!(
                    self.interner.values[next.index()],
                    ValueKey::Const(_) | ValueKey::Undef(_)
                )
                || !seen.insert(next)
            {
                continue;
            }
            pending.extend(self.made_of.get(&next).into_iter().flatten());
            pending.extend(self.sources(next).flatten());
            if let ValueKey::Proj { base, .. } = &self.interner.values[next.index()] {
                pending.push(*base);
            }
            // Everything that was put into any object of the caller may be found through
            // every other one, which would connect values that have nothing to do with it.
            if !self.may_be_caller_object(next) {
                pending.extend(self.next(next).iter());
            }
        }
        seen
    }

    /// Records that `stored` was put into `holder`, see [`Run::attached`]. What is put into
    /// an object of this function is in the family of that object.
    fn attach(&mut self, holder: ValueId, fields: &WrittenFields, stored: &[ValueId]) {
        if self.is_made_here(holder, |_| true) {
            return;
        }
        self.store_under(fields);
        let root = self.read_from(holder);
        let mut found = self.family(stored);
        found.retain(|&of| !self.may_be_caller_object(of));
        let before = self.attached.len();
        self.attached
            .extend(found.into_iter().map(|of| (Some(root), of)));
        self.aliases_changed |= self.attached.len() != before;
    }

    /// Records that a helper may have put `stored` into these fields of `holder`. Only the
    /// second answer asks for it, see [`CallModel::leaves_out_changed`].
    fn hold_under(
        &mut self,
        state: &mut State,
        at: InstrRef,
        holder: ValueId,
        fields: &WrittenFields,
        stored: &[ValueId],
    ) {
        if !self.strict {
            return;
        }
        match fields {
            WrittenFields::None => {}
            WrittenFields::Named(names) => {
                for (field, &of) in names
                    .iter()
                    .flat_map(|field| stored.iter().map(move |of| (field, of)))
                {
                    self.hold_field(holder, field, of);
                    self.record_store(state, at, (holder, Some(field.clone()), of));
                }
            }
            WrittenFields::Any => self.put(state, at, holder, stored.iter().copied()),
        }
    }

    /// The value whose fields were read to get `value`, or `value` itself.
    fn read_from(&self, value: ValueId) -> ValueId {
        let mut root = value;
        while let ValueKey::Proj { base, .. } = &self.interner.values[root.index()] {
            root = *base;
        }
        root
    }

    /// The object that `value` is, or is a part of ([`Run::whole`]), through any merge or
    /// `await`. None if there can be more than one, also because a loop makes it. A constant
    /// is no object.
    fn only_object(&self, value: ValueId) -> Option<ValueId> {
        let mut seen = BTreeSet::new();
        let mut found = BTreeSet::new();
        let mut pending = vec![value];
        while let Some(next) = pending.pop() {
            if matches!(
                self.interner.values[next.index()],
                ValueKey::Const(_) | ValueKey::Undef(_)
            ) || !seen.insert(next)
            {
                continue;
            }
            let from: Vec<ValueId> = [&self.phi_inputs, &self.origins.awaited]
                .into_iter()
                .filter_map(|of| of.get(&next))
                .flatten()
                .copied()
                .collect();
            if from.is_empty() {
                if self.is_made_again(next) {
                    return None;
                }
                let whole = self.whole(next);
                if whole == next {
                    found.insert(next);
                } else {
                    pending.push(whole);
                }
            }
            pending.extend(from);
        }
        if found.len() == 1 {
            found.pop_first()
        } else {
            None
        }
    }

    /// Whether `value` may stand for several objects, because a loop makes it, or makes or
    /// changes what it was read from.
    fn is_made_again(&self, value: ValueId) -> bool {
        let mut of = value;
        loop {
            let block = match &self.interner.values[of.index()] {
                ValueKey::Def(at) => at.block,
                ValueKey::Phi(block, _) => *block,
                ValueKey::Proj { base, epoch, .. } => {
                    of = *base;
                    match epoch {
                        Epoch::Write(at) if self.repeated.contains(&at.block) => return true,
                        Epoch::Join(block) if self.repeated.contains(block) => return true,
                        _ => continue,
                    }
                }
                _ => return false,
            };
            return self.repeated.contains(&block);
        }
    }

    /// Whether code that gets `value` can change an attached object through it. What is
    /// stored only in `value` itself is nothing more than a part of it. That needs the
    /// holder as a whole, or a part of it under whose fields nothing was ever stored
    /// ([`Run::whole`]). Any other part may be what was stored, a value that may also be
    /// another object may be that one, and a value that is only connected with the holder,
    /// such as a row that was loaded with its key, is another object: all three are gifts.
    /// So is a holder that a loop makes ([`Run::is_made_again`]).
    /// With `into`, `value` is only put into that object, and this one store does not count.
    fn is_stored(&self, value: ValueId, into: Option<ValueId>) -> bool {
        if self.attached.is_empty() {
            return false;
        }
        let into = into.map(|holder| self.read_from(holder));
        let family = self.family(&[value].into_iter().chain(into).collect::<Vec<_>>());
        let whole: BTreeSet<ValueId> = [self.whole(value)].into_iter().chain(into).collect();
        let only: BTreeSet<ValueId> = whole
            .iter()
            .filter_map(|&of| self.only_object(of))
            .collect();
        self.attached.iter().any(|(holder, of)| {
            let is_holder = |holder: ValueId| {
                whole.contains(&holder) && !self.is_made_again(holder)
                    || self
                        .only_object(holder)
                        .is_some_and(|object| only.contains(&object))
            };
            family.contains(of) && !holder.is_some_and(is_holder)
        })
    }

    /// The object that `value` was read from, if nothing was ever stored under one of the
    /// fields on the way. Otherwise `value` itself.
    fn whole(&self, value: ValueId) -> ValueId {
        let mut root = value;
        while let ValueKey::Proj { base, field, .. } = &self.interner.values[root.index()] {
            let clean = match &self.stored_fields {
                WrittenFields::None => true,
                WrittenFields::Named(fields) => !fields.contains(field),
                WrittenFields::Any => false,
            };
            if !clean {
                return value;
            }
            root = *base;
        }
        root
    }

    fn store_under(&mut self, fields: &WrittenFields) {
        self.aliases_changed |= self.stored_fields.join(fields);
    }

    /// Records what code of the file may have stored in a call: its arguments, what it
    /// captured and its result, each in an argument or in an object that has no name here.
    /// If an applied summary names the stores of the arguments, only the result is left.
    #[allow(clippy::too_many_arguments)]
    fn attach_call(
        &mut self,
        state: &mut State,
        at: InstrRef,
        callee: &Callee,
        args: &[ValueId],
        result: ValueId,
        own: &OwnWrites,
        named: bool,
    ) {
        if !own.stores || own.is_none() {
            return;
        }
        // It does not matter when a closure stores something, see [`Run::attached`].
        let unnamed = !own.others.is_none() || !own.closures.is_none();
        let mut stored: BTreeSet<ValueId> = BTreeSet::new();
        if !named || unnamed {
            stored.extend(
                args.iter()
                    .chain(self.captured_by(callee).into_iter().flatten()),
            );
            stored.retain(|of| !matches!(self.interner.values[of.index()], ValueKey::Const(_)));
        }
        if !own.given.is_none() {
            for &holder in args {
                let rest: Vec<ValueId> =
                    stored.iter().copied().filter(|&of| of != holder).collect();
                self.attach(holder, &own.given, &rest);
                self.hold_under(state, at, holder, &own.given, &rest);
                self.attach_result(Some(holder), result);
                // What is put into an object of this function is in its family.
                for made in self.alternatives(holder) {
                    if self.is_literal(made) {
                        let known = self.made_of.entry(made).or_default();
                        for &of in rest.iter().chain([&result]) {
                            self.aliases_changed |= known.insert(of);
                        }
                    }
                }
            }
        }
        if unnamed {
            let mut found = self.family(&stored.into_iter().collect::<Vec<_>>());
            found.retain(|&of| !self.may_be_caller_object(of));
            for of in found {
                self.aliases_changed |= self.attached.insert((None, of));
            }
            self.attach_result(None, result);
        }
    }

    /// Records that code of the file may have put the object that it returns, or a part of
    /// it, into `holder`. Only the result counts, not what it was made from.
    fn attach_result(&mut self, holder: Option<ValueId>, result: ValueId) {
        if holder.is_none_or(|of| !self.is_made_here(of, |_| true)) {
            let root = holder.map(|of| self.read_from(of));
            self.aliases_changed |= self.attached.insert((root, result));
        }
    }

    /// Whether `value` may be the result of a call or a part of one. The code that returned
    /// it may still know the object, and finds what is put into it.
    fn is_from_outside(&self, value: ValueId) -> bool {
        let mut seen = BTreeSet::new();
        let mut pending = vec![value];
        while let Some(next) = pending.pop() {
            if !seen.insert(next) {
                continue;
            }
            match &self.interner.values[next.index()] {
                ValueKey::Proj { base, .. } => pending.push(*base),
                ValueKey::Def(_)
                    if !self.is_literal(next) && !self.origins.awaited.contains_key(&next) =>
                {
                    return true;
                }
                _ => pending.extend(self.alternatives(next)),
            }
        }
        false
    }

    /// What other code may do at any call or `await` from now on: finish the writes that
    /// this file started, and change the stored objects it was given.
    fn write_pending(&self, state: &mut State, at: InstrRef, effects: &mut InstrValues) {
        let later = state.written_later.clone();
        self.write_unnamed(state, at, &later, false, effects);
        if state.stored_given {
            self.write_unnamed(state, at, &WrittenFields::Any, true, effects);
        }
    }

    /// Bumps every field of every escaped value reachable from the state, and what is still
    /// to come from code of this file.
    fn clobber(&self, state: &mut State, at: InstrRef, effects: &mut InstrValues) {
        let mut clobbered = self.clobber_given(state, at, state.caller_given);
        effects.clobbered.append(&mut clobbered);
        self.write_pending(state, at, effects);
    }

    /// [`Run::clobber`], but the caller objects count as escaped only if `caller_given`.
    fn clobber_given(
        &self,
        state: &mut State,
        at: InstrRef,
        caller_given: bool,
    ) -> BTreeSet<ValueId> {
        let escape = self.closure(state, caller_given);
        let clobbered: BTreeSet<ValueId> = self
            .live_values(state)
            .into_iter()
            .filter(|&value| {
                escape.contains(value) || self.is_found_by_others(state, value, caller_given)
            })
            .collect();
        for value in &clobbered {
            state.mem.insert(
                *value,
                Mem {
                    wild: Epoch::Write(at),
                    fields: BTreeMap::new(),
                },
            );
        }
        clobbered
    }

    /// Whether other code can find the object that `value` may be, or one that it was read
    /// from, through what it was given. Unlike [`Escape::contains`] this follows what was
    /// put into an object: after `box.o = out`, a read of `box.o` is `out`. The other objects
    /// of the caller count only with `caller_given`, as there. A read that may return an
    /// object which is not listed counts as found.
    fn is_found_by_others(&self, state: &State, value: ValueId, caller_given: bool) -> bool {
        if state.given.is_empty() || self.holds.is_empty() {
            return false;
        }
        let given = self.found_by_others(state);
        let stores = &state.stores;
        let mut seen = BTreeSet::new();
        let mut pending = vec![value];
        while let Some(next) = pending.pop() {
            if !seen.insert(next) {
                continue;
            }
            if self.may_be_in(next, &given)
                || caller_given && self.may_be_caller_object(next)
                || self.is_same_part(stores, next, &given)
                || self.is_unlisted(stores, next)
            {
                return true;
            }
            if let ValueKey::Proj { base, .. } = &self.interner.values[next.index()] {
                pending.push(*base);
            }
            pending.extend(self.sources(next).flatten());
            pending.extend(self.stored_in(stores, next));
        }
        false
    }

    /// Whether `value` may be an object that no table lists, by what one of `stores` put into
    /// an object. The tables of the whole function are asked first, a no there is enough.
    fn is_unlisted(&self, stores: &BTreeSet<InstrRef>, value: ValueId) -> bool {
        let kept = self.walks().unnamed.get(&value).copied();
        let unnamed = kept.unwrap_or_else(|| {
            let unnamed = self.may_be_unnamed(value);
            self.walks().unnamed.insert(value, unnamed);
            unnamed
        });
        #[cfg(test)]
        assert_eq!(
            unnamed,
            self.may_be_unnamed(value),
            "a kept read is out of date"
        );
        if !unnamed {
            return false;
        }
        let fresh = || {
            let named: Vec<_> = self
                .puts(stores)
                .filter_map(|(holder, field, held)| Some((*holder, field.as_ref()?, *held)))
                .collect();
            self.is_unnamed_by(value, &self.names_so_far(stores, value), &named)
        };
        let kept = {
            let mut walks = self.walks();
            if walks.unlisted.0 != *stores {
                walks.unlisted = (stores.clone(), BTreeMap::new());
            }
            walks.unlisted.1.get(&value).copied()
        };
        if let Some(kept) = kept {
            #[cfg(test)]
            assert_eq!(kept, fresh(), "a kept read of these stores is out of date");
            return kept;
        }
        let unlisted = fresh();
        self.walks().unlisted.1.insert(value, unlisted);
        unlisted
    }

    /// Everything that other code can find through [`State::given`]. A part does not lead to
    /// the object that it is a part of.
    fn found_by_others(&self, state: &State) -> Rc<Group> {
        let fresh = || {
            let mut seen = Values::default();
            let mut pending: Vec<ValueId> = state.given.iter().copied().collect();
            while let Some(next) = pending.pop() {
                // A literal is no object, and equal literals are one value here.
                if self.is_const(next) || !seen.insert(next) {
                    continue;
                }
                pending.extend(self.sources(next).flatten());
                // Whoever has a promise can catch what it is rejected with.
                pending.extend(self.rejects.get(&next).into_iter().flatten());
                pending.extend(self.stored_in(&state.stores, next));
                // A read that is not listed may return whatever its object leads to.
                if let ValueKey::Proj { base, .. } = &self.interner.values[next.index()]
                    && self.is_unlisted(&state.stores, next)
                {
                    pending.push(*base);
                }
                for &(holder, _, held) in self.puts(&state.stores) {
                    if !seen.contains(held) && self.may_hold_for(holder, next) {
                        pending.push(held);
                    }
                }
            }
            self.group(seen)
        };
        let kept = match &self.walks().given {
            Some((of, stores, group)) if *of == state.given && *stores == state.stores => {
                Some(Rc::clone(group))
            }
            _ => None,
        };
        if let Some(group) = kept {
            #[cfg(test)]
            assert_eq!(*group, fresh(), "the kept given objects are out of date");
            return group;
        }
        let group = Rc::new(fresh());
        self.walks().given = Some((state.given.clone(), state.stores.clone(), Rc::clone(&group)));
        group
    }

    /// What was put into the field that `value` was read from. If it was read right after a
    /// write that only ever wrote to this very object, it is what that write put there.
    /// Otherwise it may be anything that one of `stores` put there ([`Run::names`]). In a loop a
    /// write can have one object in the first round and another, or a phi, in a later one.
    /// What it put into the first is then not all that it can put there.
    fn stored_in(&self, stores: &BTreeSet<InstrRef>, value: ValueId) -> Vec<ValueId> {
        let ValueKey::Proj { base, epoch, .. } = &self.interner.values[value.index()] else {
            return Vec::new();
        };
        if let Epoch::Write(at) = epoch
            && let Some((to, put)) = self.stored_at.get(at)
            && to.len() == 1
            && to.contains(base)
        {
            return put.iter().copied().collect();
        }
        let kept = {
            let mut walks = self.walks();
            if walks.stored.0 != *stores {
                walks.stored = (stores.clone(), BTreeMap::new());
            }
            walks.stored.1.get(&value).cloned()
        };
        if let Some(kept) = kept {
            #[cfg(test)]
            assert_eq!(
                *kept,
                self.any_stored_in(stores, value),
                "a kept field is out of date"
            );
            return kept.iter().copied().collect();
        }
        let stored = Rc::new(self.any_stored_in(stores, value));
        self.walks().stored.1.insert(value, Rc::clone(&stored));
        stored.iter().copied().collect()
    }

    /// Everything that one of `stores` put into the field that `value` was read from, or under
    /// an unknown name into that object. One step only, the callers follow the rest. What an
    /// object may be is asked of the whole function first, and again without later links only
    /// if something was found.
    fn any_stored_in(&self, stores: &BTreeSet<InstrRef>, value: ValueId) -> BTreeSet<ValueId> {
        let ValueKey::Proj { base, field, .. } = &self.interner.values[value.index()] else {
            return BTreeSet::new();
        };
        let found_by = |names: &Names| {
            let mut stored = BTreeSet::new();
            for (holder, name, held) in self.puts(stores) {
                if name.as_ref().is_some_and(|name| name != field) || stored.contains(held) {
                    continue;
                }
                let group = self.group(Values::clone(&names[holder]));
                if names[base].iter().any(|of| {
                    self.may_be_in(of, &group) || group.caller && self.may_be_caller_object(of)
                }) {
                    stored.insert(*held);
                }
            }
            stored.remove(&value);
            stored
        };
        let stored = found_by(&self.names([value]));
        if stored.is_empty() {
            return stored;
        }
        found_by(&self.names_so_far(stores, value))
    }

    /// What `stores` put into which object, and under which field if that is known.
    fn puts(
        &self,
        stores: &BTreeSet<InstrRef>,
    ) -> impl Iterator<Item = &(ValueId, Option<Field>, ValueId)> {
        stores.iter().filter_map(|at| self.put.get(at)).flatten()
    }

    /// A call that the policy describes keeps to its description for an argument, but not
    /// for what is in an object that this function made for it, as in `run(sql, [out])`.
    fn give_contents(&self, state: &mut State, input: ValueId) {
        let mut seen = BTreeSet::new();
        let mut pending = vec![input];
        while let Some(next) = pending.pop() {
            if !seen.insert(next) {
                continue;
            }
            if matches!(self.defined_by(next), Some(Instr::Alloc { .. })) {
                let held: Vec<ValueId> = self
                    .puts(&state.stores)
                    .filter(|&&(holder, ..)| holder == next)
                    .map(|&(.., held)| held)
                    .collect();
                for held in held {
                    self.give(state, held);
                }
            }
            pending.extend(self.sources(next).flatten());
            pending.extend(self.stored_in(&state.stores, next));
        }
    }

    /// Whether `value` may be the same field of the same object as one of `given`, by what
    /// was put into the objects on the way to either: after `box.o = out`, `box.o.part` is
    /// `out.part`.
    fn is_same_part(&self, stores: &BTreeSet<InstrRef>, value: ValueId, given: &Group) -> bool {
        let values = &self.interner.values;
        if !matches!(values[value.index()], ValueKey::Proj { .. }) {
            return false;
        }
        let mut seen = BTreeSet::new();
        let mut pending: Vec<_> = given.reads.iter().map(|&read| (value, read)).collect();
        while let Some((a, b)) = pending.pop() {
            if a == b {
                return true;
            }
            if !seen.insert((a, b)) {
                continue;
            }
            if let (
                ValueKey::Proj {
                    base: x, field: f, ..
                },
                ValueKey::Proj {
                    base: y, field: g, ..
                },
            ) = (&values[a.index()], &values[b.index()])
                && f == g
            {
                pending.push((*x, *y));
            }
            let may_be = |of| {
                self.sources(of)
                    .flatten()
                    .copied()
                    .chain(self.stored_in(stores, of))
            };
            pending.extend(may_be(a).map(|of| (of, b)));
            pending.extend(may_be(b).map(|of| (a, of)));
        }
        false
    }

    fn is_escaped(&self, state: &State, value: ValueId) -> bool {
        self.closure(state, state.caller_given).contains(value)
    }

    /// Whether `value` escaped by itself, not only because some caller object was given
    /// away. Reports of new escapes use this, so that none is left out.
    fn is_held(&self, state: &State, value: ValueId) -> bool {
        self.closure(state, false).contains(value)
    }

    fn closure<'s>(&'s self, state: &'s State, caller_given: bool) -> Escape<'s> {
        Escape {
            values: &self.interner.values,
            roots: &state.escaped,
            phi_inputs: &self.phi_inputs,
            rows: &self.rows,
            origins: &self.origins,
            caller_given,
        }
    }

    fn hold(&mut self, holder: ValueId, values: impl IntoIterator<Item = ValueId>) {
        for value in values {
            self.link(holder, value);
            let new = self.always.entry(holder).or_default().insert(value);
            self.facts += usize::from(new);
            self.aliases_changed |= new;
        }
    }

    fn link(&mut self, holder: ValueId, value: ValueId) {
        let held = self.holds.entry(holder).or_default().insert(value);
        let new = self.unnamed.entry(holder).or_default().insert(value);
        self.facts += usize::from(held) + usize::from(new);
        self.aliases_changed |= new;
    }

    /// [`Run::hold`] for values that `at` really puts into `holder`.
    fn put(
        &mut self,
        state: &mut State,
        at: InstrRef,
        holder: ValueId,
        values: impl IntoIterator<Item = ValueId>,
    ) {
        for value in values {
            self.link(holder, value);
            self.record_store(state, at, (holder, None, value));
        }
    }

    fn record_store(
        &mut self,
        state: &mut State,
        at: InstrRef,
        store: (ValueId, Option<Field>, ValueId),
    ) {
        state.stores.insert(at);
        let new = self.put.entry(at).or_default().insert(store);
        self.facts += usize::from(new);
        self.aliases_changed |= new;
    }

    /// A write puts `value` under one field of `holder`, which may be `value` itself.
    fn hold_field(&mut self, holder: ValueId, field: &Field, value: ValueId) {
        let held = self.holds.entry(holder).or_default().insert(value);
        let named = self.named.entry((holder, field.clone())).or_default();
        let new = named.insert(value);
        self.facts += usize::from(held) + usize::from(new);
        self.aliases_changed |= new;
    }

    /// Unknown code can store a closure it is given in any other input, as `push` does, and
    /// in every object that it finds through one. Only inputs that reach a closure spread,
    /// so a call without one costs nothing. `found` is what [`Run::handed_out`] lists.
    fn share_closures(
        &mut self,
        state: &mut State,
        at: InstrRef,
        inputs: &[ValueId],
        found: &BTreeSet<ValueId>,
    ) {
        let closures: Vec<ValueId> = inputs
            .iter()
            .copied()
            .filter(|&input| self.reaches_closure(state, &[input]))
            .collect();
        if closures.is_empty() {
            return;
        }
        // A literal holds nothing, and equal literals are one value here.
        let is_const = |of: ValueId| matches!(self.interner.values[of.index()], ValueKey::Const(_));
        let parts: Vec<ValueId> = found
            .iter()
            .copied()
            .filter(|&part| !is_const(part) && !inputs.contains(&part))
            .collect();
        let holders: Vec<ValueId> = inputs.iter().copied().filter(|&of| !is_const(of)).collect();
        // Only from this call on, unlike what an input holds.
        state.given_closures.extend(parts);
        for holder in holders {
            self.put(state, at, holder, closures.iter().copied());
        }
    }

    /// Records what unknown code was given by a call that reached no such closure.
    fn hand_on(&self, state: &mut State, inputs: &[ValueId]) {
        let values = &self.interner.values;
        state.open_inputs.extend(
            inputs
                .iter()
                .filter(|input| !matches!(values[input.index()], ValueKey::Const(_))),
        );
    }

    fn open(&self, state: &mut State, found: BTreeSet<ValueId>) {
        // A literal holds nothing, and equal literals are one value here.
        state.open.extend(
            found
                .into_iter()
                .filter(|of| !matches!(self.interner.values[of.index()], ValueKey::Const(_))),
        );
    }

    /// Every object that code can find through `inputs`. Running a closure is the only way
    /// to what it captured, so a body that is known to hand out nothing ends the search.
    /// `private` are the objects that nobody else knew. Without it, `inputs` are all that
    /// unknown code was given, with what helpers put there, so a literal hides nothing.
    fn handed_out(
        &self,
        inputs: &[ValueId],
        private: Option<&BTreeSet<ValueId>>,
    ) -> BTreeSet<ValueId> {
        let mut found = BTreeSet::new();
        let mut links = BTreeSet::new();
        let mut pending: Vec<ValueId> = inputs.to_vec();
        while let Some(next) = pending.pop() {
            if found.contains(&next) || links.contains(&next) {
                continue;
            }
            if self.all_closures(next, |func| self.model.keeps_captures_in(func)) {
                continue;
            }
            if self.all_closures(next, |func| {
                self.model.keeps_captures_in(func) || self.model.links_captures_only(func)
            }) {
                links.insert(next);
                continue;
            }
            found.insert(next);
            pending.extend(self.next(next).iter());
        }
        // Such a body puts one captured object into another, which counts if the code can
        // find the second. It cannot if it only knows objects that were private until now.
        let is_new = |&of: &ValueId| {
            private.is_some_and(|private| private.contains(&of))
                || private.is_none() && (self.is_foreign(of) || self.is_literal(of))
                || matches!(self.interner.values[of.index()], ValueKey::Const(_))
        };
        // What the code may store on the function object itself is not what it captured.
        let captured = self.reach(
            links
                .iter()
                .filter_map(|&link| self.captured.get(self.closure_body(link)?))
                .flatten()
                .copied(),
        );
        let known: BTreeSet<ValueId> = found
            .iter()
            .copied()
            .filter(|of| !self.is_closure(*of))
            .collect();
        if !links.is_empty() && !(known.iter().all(is_new) && !self.may_be_same(&known, &captured))
        {
            found.extend(captured);
        }
        found
    }

    /// Whether `value` is such a result, or was awaited from nothing else.
    fn is_foreign(&self, value: ValueId) -> bool {
        self.foreign.contains(&value)
            || self.origins.awaited.get(&value).is_some_and(|sources| {
                !sources.is_empty() && sources.iter().all(|of| self.foreign.contains(of))
            })
    }

    /// Whether `value` is an object or an array that this function allocates.
    fn is_literal(&self, value: ValueId) -> bool {
        matches!(
            self.defined_by(value),
            Some(Instr::Alloc {
                kind: AllocKind::Object | AllocKind::Array(_),
                ..
            })
        )
    }

    /// Like [`Run::handed_out`], and goes on from what a known helper returned or wrote to.
    fn handed_on(&self, mut inputs: Vec<ValueId>) -> BTreeSet<ValueId> {
        let mut left: BTreeMap<_, _> = self.made_of.iter().collect();
        loop {
            let found = self.handed_out(&inputs, None);
            let known = inputs.len();
            left.retain(|&&made, of| {
                let hit = found.iter().any(|&next| self.may_hold_for(made, next));
                if hit {
                    inputs.extend(of.iter());
                }
                !hit
            });
            if inputs.len() == known {
                return found;
            }
        }
    }

    /// Whether `value` is a closure, and `holds` is true for it and for every other closure
    /// that can be found through it. A read or a write in its body may run any of them.
    fn all_closures(&self, value: ValueId, holds: impl Fn(&SemanticKey) -> bool) -> bool {
        self.closure_body(value).is_some_and(&holds)
            && self.reach([value]).iter().all(|&found| {
                !self.is_closure(found) || self.closure_body(found).is_some_and(&holds)
            })
    }

    /// The writes of every closure of this function that `target` may be, or `None` if it
    /// may be none of them.
    fn closure_writes(&self, target: ValueId) -> Option<OwnWrites> {
        let mut writes: Option<OwnWrites> = None;
        for of in self.alternatives(target) {
            if let Some(func) = self.closure_body(of) {
                writes
                    .get_or_insert_with(OwnWrites::default)
                    .join(&self.model.own_writes(func));
            }
        }
        writes
    }

    /// The function of a closure that this function allocates.
    fn closure_body(&self, value: ValueId) -> Option<&SemanticKey> {
        match self.defined_by(value) {
            Some(Instr::Alloc {
                kind: AllocKind::Closure { func, .. },
                ..
            }) => Some(func),
            _ => None,
        }
    }

    /// Records that other code runs now, which may change what was stored where it finds it.
    fn give_stored(&self, state: &mut State) {
        if !state.stored_out.is_empty() {
            let stored: Vec<ValueId> = std::mem::take(&mut state.stored_out).into_iter().collect();
            self.record_given(state, &stored);
        }
    }

    /// A helper that allocates a closure may return it or store it in an argument. A
    /// known summary that runs no unknown code lists the arguments it writes to.
    fn give_closure(
        &self,
        state: &mut State,
        result: ValueId,
        inputs: &[ValueId],
        summary: Option<&BehaviorSummary>,
    ) {
        let known = summary.filter(|s| !s.is_unknown() && !s.clobbers_escaped);
        let written = |index: usize| {
            known.is_none_or(|summary| {
                summary
                    .writes
                    .iter()
                    .any(|(root, _)| root.param().is_none_or(|at| at as usize == index))
            })
        };
        let stored = inputs
            .iter()
            .enumerate()
            .filter(|(index, _)| written(*index))
            .map(|(_, input)| input);
        // A helper that may return an object it was given has no known summary. So a known
        // one puts its closure into a new result or into an argument it writes to.
        if known.is_some() {
            state.made_closures.insert(result);
        } else {
            state.given_closures.insert(result);
        }
        for &holder in stored {
            if !matches!(self.interner.values[holder.index()], ValueKey::Const(_)) {
                state.given_closures.insert(holder);
            }
        }
    }

    /// Whether code that gets one of `inputs` can run a closure that may change
    /// something. Follows what each value may be and may hold.
    fn reaches_closure(&self, state: &State, inputs: &[ValueId]) -> bool {
        let mut holders = state.given_closures.clone();
        if state.closure_kept {
            holders.extend(&state.open);
            if !state.open_inputs.is_empty() {
                let inputs: Vec<ValueId> = state.open_inputs.iter().copied().collect();
                holders.extend(self.handed_on(inputs));
            }
        }
        if !self.has_closure && state.made_closures.is_empty() && holders.is_empty() {
            return false;
        }
        let holders = self.all_parts(holders);
        let values = &self.interner.values;
        let mut walk = Walk::new(inputs.iter().copied());
        while let Some(next) = walk.pop() {
            if let ValueKey::Def(at) = &values[next.index()]
                && let Instr::Alloc {
                    kind: AllocKind::Closure { func, .. },
                    ..
                } = &self.function.blocks()[at.block.index()].instrs()[at.index as usize]
                && !self.model.is_inert(func)
            {
                return true;
            }
            if self.may_be_part(next, &holders)
                || state
                    .made_closures
                    .iter()
                    .any(|&holder| self.may_be_part_of(holder, next))
            {
                return true;
            }
            walk.push_all(&self.next(next));
        }
        false
    }

    /// What `value` may be, and what may have been put into it.
    fn next(&self, value: ValueId) -> Rc<Values> {
        let kept = self.walks().next.get(&value).cloned();
        if let Some(next) = kept {
            #[cfg(test)]
            assert_eq!(*next, self.next_values(value), "a kept walk is out of date");
            return next;
        }
        let next = Rc::new(self.next_values(value));
        self.walks().next.insert(value, Rc::clone(&next));
        next
    }

    fn next_values(&self, value: ValueId) -> Values {
        self.next_apart(value, |_| true)
    }

    /// [`Run::next`], but only what was stored under a name in a holder that `follows` does
    /// not accept.
    fn next_apart(&self, value: ValueId, follows: impl Fn(ValueId) -> bool) -> Values {
        let mut next = BTreeSet::new();
        match &self.interner.values[value.index()] {
            ValueKey::Def(_) => {
                next.extend(self.origins.awaited.get(&value).into_iter().flatten());
                next.extend(self.caught_from.get(&value).into_iter().flatten());
            }
            ValueKey::Proj { base, .. } => {
                next.insert(*base);
            }
            ValueKey::Phi(..) => {
                next.extend(self.phi_inputs.get(&value).into_iter().flatten());
            }
            _ => {}
        }
        for (&holder, held) in &self.holds {
            if !self.may_hold_for(holder, value) {
                continue;
            }
            if follows(holder) {
                next.extend(held);
            } else {
                let named = self.named.iter().filter(|((of, _), _)| *of == holder);
                next.extend(named.flat_map(|(_, held)| held));
            }
        }
        next.into_iter().collect()
    }

    /// Every value that can be found through `inputs`, including themselves.
    fn reach(&self, inputs: impl IntoIterator<Item = ValueId>) -> BTreeSet<ValueId> {
        self.reach_values(inputs).iter().collect()
    }

    fn reach_values(&self, inputs: impl IntoIterator<Item = ValueId>) -> Values {
        let mut walk = Walk::new(inputs);
        while let Some(next) = walk.pop() {
            walk.push_all(&self.next(next));
        }
        walk.seen
    }

    /// Whether an object that an earlier call may have kept can be found through `value`.
    /// A guard may return an object it was given, so a possible caller object counts once
    /// anything was given away. So does the result of an unsupported construct.
    fn may_be_kept(&self, state: &State, value: ValueId) -> bool {
        let values = &self.interner.values;
        let found = self.reach([value]);
        if found.iter().any(|&part| self.is_unsupported_object(part)) {
            return true;
        }
        if state.given_away.is_empty() {
            return false;
        }
        let given = self.reach(state.given_away.iter().copied());
        found.iter().any(|&part| {
            self.may_be_caller_object(part)
                || given
                    .iter()
                    .any(|&kept| may_alias(values, &self.phi_inputs, &self.rows, part, kept))
        })
    }

    /// Whether a value is the result of an unsupported construct that may be an object.
    fn is_unsupported_object(&self, value: ValueId) -> bool {
        let ValueKey::Def(at) = &self.interner.values[value.index()] else {
            return false;
        };
        matches!(
            &self.function.blocks()[at.block.index()].instrs()[at.index as usize],
            Instr::Unsupported { reason, .. } if *reason != UnsupportedReason::Operator
        )
    }

    /// Records what a call was given. A literal holds nothing.
    fn give_away(&self, state: &mut State, inputs: &[ValueId]) {
        let values = &self.interner.values;
        state.given_away.extend(
            inputs
                .iter()
                .filter(|input| !matches!(values[input.index()], ValueKey::Const(_))),
        );
    }

    /// Records objects with a direct write to a field (see [`State::written`]).
    fn record_written(&self, state: &mut State, values: &[ValueId]) {
        if !self.strict {
            return;
        }
        let keys = &self.interner.values;
        state.renewed.clear();
        state.loaded.clear();
        state.written.extend(
            values
                .iter()
                .filter(|value| !matches!(keys[value.index()], ValueKey::Const(_))),
        );
    }

    /// Records values that code of this file may have written through (see [`State::passed`]),
    /// with what a closure that can be found through them captured.
    fn record_given(&self, state: &mut State, values: &[ValueId]) {
        self.record_call(state, values, true);
    }

    /// Records what a call was given, see [`State::passed`] and [`State::asked`]. With
    /// `writes`, code of this file may write a field of it.
    fn record_call(&self, state: &mut State, values: &[ValueId], writes: bool) {
        if !self.strict {
            return;
        }
        let keys = &self.interner.values;
        let is_object = |value: &ValueId| !matches!(keys[value.index()], ValueKey::Const(_));
        let values: BTreeSet<ValueId> = values.iter().copied().filter(is_object).collect();
        if values.is_empty() {
            return;
        }
        state.renewed.clear();
        state.loaded.clear();
        let mut found = Values::default();
        let mut pending: Vec<ValueId> = values.iter().copied().collect();
        let mut made: Vec<_> = self.made_of.iter().collect();
        while let Some(next) = pending.pop() {
            if found.contains(next) {
                continue;
            }
            found.join(&self.below(next, false));
            // What a helper may have put into this object is found through it too.
            made.retain(|&(&of, put)| {
                let hit = found
                    .iter()
                    .any(|value| self.may_be_in(value, &self.parts(of)));
                if hit {
                    pending.extend(put);
                }
                !hit
            });
        }
        let (mut written, mut asked) = if writes {
            (values, BTreeSet::new())
        } else {
            (BTreeSet::new(), values)
        };
        // What a helper only put into another object is given with that object.
        let put = self.made_of.values().flatten().copied();
        asked.extend(put.filter(|&of| found.contains(of)).filter(is_object));
        for func in found.iter().filter_map(|of| self.closure_body(of)) {
            // A write in the body is a write of this file, whoever runs it. It may be to an
            // object that has no name here.
            let writes = !self.model.own_writes(func).is_none();
            if writes {
                state.lost.insert(None);
            }
            let captured = self.captured.get(func).into_iter().flatten().copied();
            if writes { &mut written } else { &mut asked }.extend(captured.filter(is_object));
        }
        // The same for a closure that a helper made and returned or stored.
        for &made in &self.writers {
            if found.iter().any(|of| self.may_be_in(of, &self.parts(made))) {
                state.lost.insert(None);
                let of = self.made_of.get(&made).into_iter().flatten().copied();
                written.extend(of.filter(is_object));
            }
        }
        // A value that is given again counts again.
        for excused in state.excused.values_mut() {
            excused.retain(|mark| !asked.contains(mark));
        }
        state.passed.extend(written);
        state.asked.extend(asked);
    }

    /// Forgets the changes of a value that is defined again, and of what was read from it.
    /// The changed object itself stays changed: under the other names that it has, in what
    /// it was stored in, and without a name if it is one that other code may return.
    fn forget_change(&self, state: &mut State, value: ValueId) {
        if !self.strict {
            return;
        }
        state.excused.remove(&value);
        let keys = &self.interner.values;
        let defined = BTreeSet::from([value]);
        let is_old = |of: ValueId| self.is_in(&defined, of);
        let marked = |marks: &BTreeSet<ValueId>| marks.iter().any(|&of| is_old(of));
        let mut written = marked(&state.written);
        let mut given = marked(&state.passed) || marked(&state.asked);
        let anyone = self.may_be_anyone(value);
        if (written || given) && (anyone || self.may_be_caller_object(value)) {
            state.lost.insert(self.param_root(value));
        }
        // It may be marked under another name only. For the result of an unknown call every
        // mark counts anyway, also where it is stored.
        if !anyone {
            let changed = self.changed(state, value, false, false);
            written |= changed.0;
            given |= changed.1;
        }
        if written || given {
            let parts = self.parts(value);
            let holders: Vec<ValueId> = self
                .holds
                .keys()
                .copied()
                .filter(|&holder| {
                    !is_old(holder)
                        && !self.holds_only_inputs(holder)
                        && self
                            .below(holder, false)
                            .iter()
                            .any(|held| self.may_be_in(held, &parts))
                })
                .collect();
            if given {
                state.passed.extend(holders.iter().copied());
            }
            if written {
                state.written.extend(holders);
            }
        }
        let take = |marks: &mut BTreeSet<ValueId>| -> Vec<ValueId> {
            let old = marks.iter().copied().filter(|&of| is_old(of)).collect();
            marks.retain(|&of| !is_old(of));
            old
        };
        let written = take(&mut state.written);
        let given = take(&mut state.passed);
        let asked = take(&mut state.asked);
        // What was defined since the change is another object now, and the old one passed
        // its mark on when that happened.
        let stays = |of: &ValueId| {
            !is_old(*of)
                && !self.is_in(&state.renewed, *of)
                && !matches!(keys[of.index()], ValueKey::Const(_))
        };
        let others = written.iter().flat_map(|&of| self.may_be(of));
        let others: Vec<ValueId> = others.filter(stays).collect();
        let below = |marks: &[ValueId]| -> Vec<ValueId> {
            let found = marks.iter().flat_map(|&of| {
                let below = self.below(of, false);
                below.iter().collect::<Vec<_>>()
            });
            found.filter(stays).collect()
        };
        let (given, asked) = (below(&given), below(&asked));
        state.written.extend(others);
        state.passed.extend(given);
        state.asked.extend(asked);
    }

    /// Whether `holder` is the result of an unknown call and nothing was put into it since.
    /// What the call was given has marks of its own.
    fn holds_only_inputs(&self, holder: ValueId) -> bool {
        self.given_back.get(&holder).is_some_and(|given| {
            self.holds.get(&holder).is_none_or(|held| {
                held.iter().all(|of| {
                    matches!(self.interner.values[of.index()], ValueKey::Const(_))
                        || given.contains(of)
                })
            })
        })
    }

    /// Records that `value` was defined after every change that is known here.
    fn renew(&self, state: &mut State, value: ValueId, instr: &Instr) {
        if !self.strict {
            return;
        }
        state.renewed.insert(value);
        state.loaded.remove(&value);
        let is_loaded = match instr {
            Instr::Call { callee, .. } => self.model.returns_row(callee),
            // A promise from before the change may give the same row again.
            Instr::Await {
                src: Operand::Local(local),
                ..
            } => state.loaded.contains(&state.env[local.index()]),
            _ => false,
        };
        if is_loaded {
            state.loaded.insert(value);
        }
    }

    /// Whether a field write fills an object literal for the first time: the object was
    /// allocated by the instruction before, or only filled since (the lowering of a
    /// literal). A later write to an own object is a change.
    fn is_first_fill(&self, state: &State, at: InstrRef, base: ValueId) -> bool {
        let Some(block) = self.function.blocks().get(at.block.index()) else {
            return false;
        };
        // Only copies between locals and fills of this and other new objects lie between, and
        // none of them puts this one anywhere. A local that a later one of them defines had
        // another value before, so it counts as this object.
        let mut redefined = BTreeSet::new();
        for before in block.instrs()[..at.index as usize].iter().rev() {
            let names = |operand: &Operand| match operand {
                Operand::Local(local) => {
                    redefined.contains(local) || state.env[local.index()] == base
                }
                _ => false,
            };
            match before {
                Instr::Alloc { dst, .. }
                    if !redefined.contains(dst) && state.env[dst.index()] == base =>
                {
                    return true;
                }
                Instr::Assign { .. }
                | Instr::Alloc {
                    kind: AllocKind::Object,
                    ..
                } => {}
                Instr::Alloc {
                    kind: AllocKind::Array(elements),
                    ..
                } if !elements.iter().any(names) => {}
                Instr::FieldWrite { val, .. } if !names(val) => {}
                _ => return false,
            }
            redefined.extend(before.dst());
        }
        false
    }

    /// Records objects for which other code may know a name from now on.
    fn share(&self, state: &mut State, inputs: &[ValueId]) {
        let values = &self.interner.values;
        state.shared.extend(
            inputs
                .iter()
                .filter(|input| !matches!(values[input.index()], ValueKey::Const(_))),
        );
    }

    /// The objects that can be found through `inputs`, are allocated here and that no other
    /// code knows.
    fn new_objects(&self, state: &State, inputs: &[ValueId]) -> BTreeSet<ValueId> {
        let mut found = self.reach(inputs.iter().copied());
        found.retain(|&of| {
            matches!(
                self.defined_by(of),
                Some(Instr::Alloc {
                    kind: AllocKind::Object | AllocKind::Array(_),
                    ..
                })
            ) && self.is_private(state, of)
        });
        found
    }

    /// Whether every name of `holder` is known here: it is an object that this function
    /// allocates, or a parameter, and nothing that other code knows leads to it. A read, the
    /// result of a call and an awaited value are never private.
    fn is_private(&self, state: &State, holder: ValueId) -> bool {
        let mut seen = BTreeSet::new();
        let mut pending = vec![holder];
        while let Some(next) = pending.pop() {
            if !seen.insert(next) {
                continue;
            }
            match &self.interner.values[next.index()] {
                ValueKey::Param(_) | ValueKey::Const(_) => {}
                ValueKey::Phi(..) => {
                    pending.extend(self.phi_inputs.get(&next).into_iter().flatten());
                }
                ValueKey::Def(_)
                    if matches!(
                        self.defined_by(next),
                        Some(Instr::Alloc {
                            kind: AllocKind::Object | AllocKind::Array(_),
                            ..
                        })
                    ) => {}
                _ => return false,
            }
        }
        let shared = self.shared_objects(state);
        let caller = || seen.iter().any(|&value| self.may_be_caller_object(value));
        !(seen.iter().any(|&value| self.may_be_in(value, &shared)) || shared.caller && caller())
    }

    /// Everything that can be found through the shared objects.
    fn shared_objects(&self, state: &State) -> Rc<Group> {
        let fresh = || self.group(self.reach_values(state.shared.iter().copied()));
        let kept = match &self.walks().shared {
            Some((of, group)) if *of == state.shared => Some(Rc::clone(group)),
            _ => None,
        };
        if let Some(group) = kept {
            #[cfg(test)]
            assert_eq!(*group, fresh(), "the kept shared objects are out of date");
            return group;
        }
        let group = Rc::new(fresh());
        self.walks().shared = Some((state.shared.clone(), Rc::clone(&group)));
        group
    }

    /// Whether a write of `field`, or of any field, may run a function that `holder` got
    /// earlier. An accessor of a literal is stored like a function under its name.
    fn may_have_setter(&self, holder: ValueId, field: Option<&Field>, values: &[ValueId]) -> bool {
        let objects = self.names([holder]);
        let objects = objects.get(&holder).cloned().unwrap_or_default();
        let objects: BTreeSet<ValueId> = objects.iter().chain([holder]).collect();
        self.named.iter().any(|((of, name), held)| {
            field.is_none_or(|field| field == name)
                && held.iter().any(|value| {
                    !values.contains(value)
                        && matches!(
                            self.defined_by(*value),
                            Some(Instr::Alloc {
                                kind: AllocKind::Closure { func, .. },
                                ..
                            }) if !self.model.is_inert(func)
                        )
                })
                && self.may_be_same(&objects, &BTreeSet::from([*of]))
        })
    }

    /// Follows a store of `values` into `holder`. A closure is only followed exactly while
    /// every object that it can be found through is private.
    fn follow_store(
        &self,
        state: &mut State,
        holder: ValueId,
        field: Option<&Field>,
        values: &[ValueId],
    ) {
        if state.closure_lost
            || self.is_private(state, holder) && !self.may_have_setter(holder, field, values)
        {
            return;
        }
        state.closure_lost = self.reaches_closure(state, values);
        self.share(state, values);
    }

    /// Whether the body of a function of this file is known to store nothing. What it throws
    /// is not in its result, so a body that may throw does not count.
    fn stores_nothing(&self, func: &SemanticKey) -> bool {
        self.model
            .summary(&Callee::Local(func.clone()))
            .is_some_and(|summary| {
                !summary.is_unknown()
                    && !summary.clobbers_escaped
                    && !summary.may_throw
                    && summary.writes.is_empty()
                    && summary.escapes.is_empty()
                    && !summary.gives_closure
            })
    }

    /// What a function of this file captured, if this function allocates it.
    fn captured_by(&self, callee: &Callee) -> Option<&BTreeSet<ValueId>> {
        match callee {
            Callee::Local(key) => self.captured.get(key),
            _ => None,
        }
    }

    /// Whether the function is known to allocate no closure that may change something. What
    /// it stores or returns then comes from its arguments and from what it captured.
    fn has_no_own_closure(&self, func: &SemanticKey) -> bool {
        self.model.gives_no_closure(func) || self.model.only_passes_on(func)
    }

    /// Whether the call may run a function of this file that puts a closure into an object
    /// other than its own new result.
    fn loses_closure(
        &self,
        callee: &Callee,
        inputs: &[ValueId],
        gives_closure: bool,
        runs_closure: bool,
    ) -> bool {
        let summary = self.model.summary(callee);
        let only_in_result = summary.is_some_and(|summary| {
            !summary.is_unknown()
                && !summary.clobbers_escaped
                && !summary.keeps_closure
                && summary.writes.is_empty()
        });
        let own = !matches!(callee, Callee::Local(key) if self.has_no_own_closure(key));
        if gives_closure && own && !only_in_result {
            return true;
        }
        if !runs_closure {
            return false;
        }
        // A helper that is given a closure can store it in whatever else it can reach.
        let holder = |&input: &ValueId| {
            !matches!(self.interner.values[input.index()], ValueKey::Const(_))
                && !self.is_closure(input)
        };
        let stores = match callee {
            Callee::Local(key) => {
                !self.stores_nothing(key)
                    && (inputs.iter().any(holder)
                        || self
                            .captured_by(callee)
                            .is_some_and(|captured| captured.iter().any(holder)))
            }
            Callee::Import { .. } => summary.is_some() && inputs.iter().any(holder),
            _ => false,
        };
        // A callback may itself put a closure somewhere.
        stores
            || self.reach(inputs.iter().copied()).iter().any(|&value| {
                matches!(
                    self.defined_by(value),
                    Some(Instr::Alloc {
                        kind: AllocKind::Closure { func, .. },
                        ..
                    }) if !self.model.is_inert(func)
                        && !self.has_no_own_closure(func)
                        && !self.model.allocates_no_closure(func)
                )
            })
    }

    /// Whether an earlier call may have kept a closure that may change something. It may
    /// also have kept an object into which such a closure was put only afterwards.
    fn closure_is_kept(&self, state: &State) -> bool {
        let given: Vec<ValueId> = state.given_away.iter().copied().collect();
        state.closure_kept
            || state.caught_kept
            || self.reaches_closure(state, &given)
            || self.caught_is_kept(state)
    }

    /// Whether code that gets one of `inputs` can run a function of
    /// [`State::caught_unknown`].
    fn reaches_caught(&self, state: &State, inputs: impl IntoIterator<Item = ValueId>) -> bool {
        !state.caught_unknown.is_empty()
            && self
                .reach_values(inputs)
                .iter()
                .any(|part| state.caught_unknown.contains(&part))
    }

    /// [`Run::reaches_caught`] for a check after a call that kept such a value. The result of
    /// that call may be any object of the caller, so every such object seems to hold the
    /// caught value. Only this step is left out here, and only if nothing but the caught
    /// value, constants and objects of this function are connected with what the call was
    /// given, see [`Run::is_closed_around_caught`]. An input that is, or holds, the result
    /// itself still counts, and so does what this function stored under a name.
    fn check_reaches_caught(&self, state: &State, inputs: &[ValueId]) -> bool {
        let links = self.links();
        let checked = connected(&links, inputs.iter().copied());
        let apart: BTreeSet<ValueId> = self
            .caught_results
            .iter()
            .filter(|(_, given)| {
                let around = connected(&links, given.iter().copied());
                self.is_closed_around_caught(&around)
                    && around
                        .iter()
                        .all(|value| !self.is_literal(*value) || !checked.contains(value))
            })
            .map(|(&result, _)| result)
            .collect();
        self.reach_apart(inputs.iter().copied(), |value, holder| {
            // `value == holder` is a second guard: no known row needs it under the closed rule.
            value == holder || !apart.contains(&holder)
        })
        .iter()
        .any(|part| state.caught_unknown.contains(&part))
    }

    /// Every link between two values that may be, hold or be made of each other, in both
    /// directions. What a caught value may be is left out: it leads from every caught value
    /// to whatever the thrower was given.
    fn links(&self) -> BTreeMap<ValueId, BTreeSet<ValueId>> {
        let mut links: BTreeMap<ValueId, BTreeSet<ValueId>> = BTreeMap::new();
        let tables = [
            &self.holds,
            &self.made_of,
            &self.given_back,
            &self.rejects,
            &self.phi_inputs,
            &self.origins.awaited,
            &self.caught_results,
        ];
        let mut pairs: Vec<(ValueId, ValueId)> = tables
            .iter()
            .flat_map(|table| table.iter())
            .flat_map(|(&from, to)| to.iter().map(move |&to| (from, to)))
            .collect();
        for (index, key) in self.interner.values.iter().enumerate() {
            if let (ValueKey::Proj { base, .. }, Ok(index)) = (key, u32::try_from(index)) {
                pairs.push((ValueId(index), *base));
            }
        }
        // A constant is no object. It would link every call and literal that has the same one.
        let object =
            |value: ValueId| !matches!(self.interner.values[value.index()], ValueKey::Const(_));
        for (from, to) in pairs
            .into_iter()
            .filter(|&(from, to)| object(from) && object(to))
        {
            links.entry(from).or_default().insert(to);
            links.entry(to).or_default().insert(from);
        }
        links
    }

    /// Whether every value in `around` is a constant, the value that a handler gets, or one
    /// that no call of unknown code was given: an object or array literal of this function,
    /// the result of a call that was given a caught value, or a phi, a field read or an await,
    /// whose sources are in `around` too. Any other kind may be an object of the caller.
    fn is_closed_around_caught(&self, around: &BTreeSet<ValueId>) -> bool {
        around.iter().all(|&value| {
            matches!(self.interner.values[value.index()], ValueKey::Const(_))
                || self.caught_from.contains_key(&value)
                || !self.given_to_unknown.contains(&value)
                    && (matches!(
                        self.interner.values[value.index()],
                        ValueKey::Phi(..) | ValueKey::Proj { .. }
                    ) || self.is_literal(value)
                        || self.caught_results.contains_key(&value)
                        || matches!(self.defined_by(value), Some(Instr::Await { .. })))
        })
    }

    /// [`Run::reach_values`], but where `follows` says no for a value and a holder, only what
    /// was stored in the holder under a name counts for that value.
    fn reach_apart(
        &self,
        inputs: impl IntoIterator<Item = ValueId>,
        follows: impl Fn(ValueId, ValueId) -> bool,
    ) -> Values {
        let mut walk = Walk::new(inputs);
        while let Some(next) = walk.pop() {
            walk.push_all(&self.next_apart(next, |holder| follows(next, holder)));
        }
        walk.seen
    }

    /// Records that `value` was raised while such a value was handled, so that it holds that
    /// value. `raise box.err` changes that error, so `box` holds it too.
    fn link_caught(&self, state: &mut State, value: ValueId) {
        if !raised_value_holds_handled(self.function.key()) {
            return;
        }
        let mut seen = BTreeSet::new();
        let mut pending = vec![value];
        while let Some(next) = pending.pop() {
            if !seen.insert(next)
                || matches!(self.interner.values[next.index()], ValueKey::Const(_))
            {
                continue;
            }
            state.caught_unknown.insert(next);
            // The result of a call may be, or hold, something that the call was given. It may
            // also be a function, which can raise what it captured.
            pending.extend(self.sources(next).flatten());
            pending.extend(self.made_of.get(&next).into_iter().flatten());
            if self.is_closure(next) {
                pending.extend(self.next(next).iter());
            }
            if let ValueKey::Proj { base, .. } = self.interner.values[next.index()] {
                pending.push(base);
            }
        }
    }

    /// Whether `value` is a function of this file that raises nothing while it handles an
    /// exception, or `None` if it is not known to be a function that is made here.
    fn closure_is_safe(&self, value: ValueId) -> Option<bool> {
        match self.defined_by(value) {
            Some(Instr::Alloc {
                kind: AllocKind::Closure { func, .. },
                ..
            }) => Some(self.model.safe_in_handler(func)),
            _ => None,
        }
    }

    /// [`Run::reach_values`], but the walk does not go on from a caught value. A caught value may
    /// be any object of the caller, so the walk from it finds the row and the user in almost every
    /// function. What this function hands to a call beside the caught value is followed in full.
    fn reach_but_thrown(&self, inputs: &[ValueId]) -> Values {
        let mut walk = Walk::new(inputs.iter().copied());
        while let Some(next) = walk.pop() {
            if !self.caught_from.contains_key(&next) {
                walk.push_all(&self.next(next));
            }
        }
        walk.seen
    }

    /// Whether such a value was put into an object that an earlier call was given. Every
    /// caught value counts as given away, since the code that threw it may still have it.
    /// That alone gives it to no other call, so only what such a value holds is followed.
    fn caught_is_kept(&self, state: &State) -> bool {
        if state.caught_unknown.is_empty() {
            return false;
        }
        let mut given = BTreeSet::new();
        for &value in &state.given_away {
            if state.caught_unknown.contains(&value) {
                given.extend(self.next(value).iter());
            } else {
                given.insert(value);
            }
        }
        self.reaches_caught(state, given)
    }

    /// Whether a read of `source` under a computed name may throw a function that unknown
    /// code made after it was given an object. Getters of other objects are assumed to
    /// change nothing.
    fn may_throw_unknown(&self, state: &State, source: ValueId) -> bool {
        state.unknown_given
            && self
                .reach_values([source])
                .iter()
                .any(|part| self.unknown_results.contains(&part))
    }

    /// Whether putting one of `stored` into `holder` gives unknown code an object. It may
    /// have every object that this function did not make. An object of this function that
    /// it has was given to it or stored before, and that counted already.
    fn stores_outside(&self, holder: ValueId, stored: &[ValueId]) -> bool {
        (self.is_from_outside(holder) || self.may_be_caller_object(holder))
            && stored
                .iter()
                .any(|value| !matches!(self.interner.values[value.index()], ValueKey::Const(_)))
    }

    /// Whether awaiting or iterating `source` may throw such a function. Both run code of
    /// the object, and unknown code can store a promise or a collection in every object
    /// that it was given. So this holds unless all that `source` may be, or may hold, is
    /// known to come from elsewhere and was not given away.
    fn may_run_unknown(&self, state: &State, source: ValueId) -> bool {
        if !state.unknown_given {
            return false;
        }
        let stored = self.attached.iter().map(|&(_, of)| of);
        let given: Vec<ValueId> = state.given_away.iter().copied().chain(stored).collect();
        let runs = |parts: Values, given: Values| {
            parts.iter().any(|part| {
                !matches!(self.interner.values[part.index()], ValueKey::Const(_))
                    && (given.contains(part)
                        || self.unknown_results.contains(&part)
                        || !self.is_from_known_code(part))
            })
        };
        if !runs(
            self.reach_values([source]),
            self.reach_values(given.clone()),
        ) {
            return false;
        }
        // The element of a loop holds its collection here, and it may be any object of the
        // caller, as the result of a known call may be. Neither puts the collection or the
        // result into such an object, so these two steps are left out.
        let follows = |value: ValueId, holder: ValueId| {
            value == holder
                || !self.is_element(holder)
                    && (!self.is_own_result(value) || self.may_be_in(value, &self.parts(holder)))
        };
        runs(
            self.reach_apart([source], follows),
            self.reach_apart(given, follows),
        )
    }

    /// Whether `value` is what a loop takes out of a collection.
    fn is_element(&self, value: ValueId) -> bool {
        matches!(
            self.defined_by(value),
            Some(Instr::Unsupported {
                reason: UnsupportedReason::Iteration,
                ..
            })
        )
    }

    /// Whether `value` is the result of a call that returns no object of other code.
    fn is_own_result(&self, value: ValueId) -> bool {
        matches!(self.defined_by(value), Some(Instr::Call { callee, args, .. })
            if self.model.returns_own(callee, args))
    }

    /// Whether `value` is an array of this function, the primitive result of an operator, or
    /// the result of a call that returns no object of other code. What a phi, an await or an
    /// array stands for is not followed here, and neither is the object that a field was read
    /// from. The caller asks for each of these too, because [`Run::next`] lists them.
    fn is_from_known_code(&self, value: ValueId) -> bool {
        match &self.interner.values[value.index()] {
            ValueKey::Const(_) | ValueKey::Undef(_) | ValueKey::Phi(..) | ValueKey::Proj { .. } => {
                true
            }
            _ => match self.defined_by(value) {
                Some(
                    Instr::Await { .. }
                    | Instr::Alloc {
                        kind: AllocKind::Array(_),
                        ..
                    }
                    | Instr::Unsupported {
                        reason: UnsupportedReason::Operator,
                        ..
                    },
                ) => true,
                Some(Instr::Call { callee, args, .. }) => self.model.returns_own(callee, args),
                _ => false,
            },
        }
    }

    /// What each read on the way to a holder may return: anything that was put into an
    /// object its base may be. `extra` are holders that are not in `holds`. Empty when no
    /// holder is such a read.
    fn names(&self, extra: impl IntoIterator<Item = ValueId>) -> Rc<Names> {
        let mut kept = self.kept_names.borrow_mut();
        let facts = self.facts;
        let extra: Vec<ValueId> = extra.into_iter().collect();
        let grown = kept.facts != facts;
        kept.facts = facts;
        let needed = kept.needed
            || self.has_read(&self.on_the_way(&kept.names, extra.iter().copied()))
            || grown && self.has_read(&self.on_the_way(&Names::new(), self.holds.keys().copied()));
        if !needed {
            return Rc::default();
        }
        if grown || !kept.needed {
            // The tables only grow, so what was found before still holds. Only a value that
            // is now known not to be an object of the caller can turn a yes into a no.
            let not_caller = self.origins.not_caller.len();
            let mut names = if kept.not_caller == not_caller {
                Names::clone(&kept.names)
            } else {
                Names::new()
            };
            kept.not_caller = not_caller;
            let held = self
                .holds
                .iter()
                .flat_map(|(&of, held)| held.iter().copied().chain([of]));
            let values = self.on_the_way(&Names::new(), held);
            self.settle(&mut names, &values);
            kept.names = Rc::new(names);
            kept.extended = Rc::clone(&kept.names);
            kept.needed = true;
        }
        #[cfg(test)]
        {
            let held = self
                .holds
                .iter()
                .flat_map(|(&of, held)| held.iter().copied().chain([of]));
            let mut fresh = Names::new();
            self.settle(&mut fresh, &self.on_the_way(&Names::new(), held));
            assert_eq!(*kept.names, fresh, "kept names are out of date");
        }
        // Nothing in `holds` is reached through an extra holder, so only these are new.
        let new = self.on_the_way(&kept.extended, extra.iter().copied());
        if !new.is_empty() {
            self.settle(Rc::make_mut(&mut kept.extended), &new);
        }
        #[cfg(test)]
        {
            let new = self.on_the_way(&kept.names, extra);
            let mut fresh = Names::clone(&kept.names);
            self.settle(&mut fresh, &new);
            for value in &new {
                assert_eq!(
                    kept.extended[value], fresh[value],
                    "an extra holder differs"
                );
            }
        }
        Rc::clone(&kept.extended)
    }

    /// [`Run::names`] by the links that one of `stores` made and by those of [`Run::hold`],
    /// for the holders and for `value`. After `log(o)`, a call `reply.send(o)` that comes only
    /// later does not make `request.owner` an object that may be `o`.
    fn names_so_far(&self, stores: &BTreeSet<InstrRef>, value: ValueId) -> Rc<Names> {
        let kept = match &self.walks().so_far {
            Some((of, names)) if of == stores => Some(Rc::clone(names)),
            _ => None,
        };
        let mut names = kept.unwrap_or_default();
        let held = self.holds.iter();
        let held = held.flat_map(|(&of, held)| held.iter().copied().chain([of]));
        let new = self.on_the_way(&names, held.chain([value]));
        if !new.is_empty() {
            let mut named: Named = BTreeMap::new();
            let mut unnamed = self.always.clone();
            for (holder, field, held) in self.puts(stores) {
                let of = match field {
                    Some(field) => named.entry((*holder, field.clone())).or_default(),
                    None => unnamed.entry(*holder).or_default(),
                };
                of.insert(*held);
            }
            let ran = |at: &InstrRef| stores.contains(at);
            self.settle_by(Rc::make_mut(&mut names), &new, &named, &unnamed, ran);
            self.walks().so_far = Some((stores.clone(), Rc::clone(&names)));
        }
        #[cfg(test)]
        {
            let all = self.names([value]);
            let every = self.put.keys().all(|at| stores.contains(at));
            for (of, found) in names.iter() {
                let Some(known) = all.get(of) else { continue };
                assert!(
                    found.iter().all(|value| known.contains(value)),
                    "a link that ran is not known"
                );
                assert!(!every || found == known, "a link that ran is left out");
            }
        }
        names
    }

    /// [`Run::facts`], counted again.
    #[cfg(test)]
    fn alias_facts(&self) -> usize {
        let size = |sets: &BTreeMap<ValueId, BTreeSet<ValueId>>| -> usize {
            sets.values().map(BTreeSet::len).sum()
        };
        [
            &self.handed_back,
            &self.elements,
            &self.holds,
            &self.unnamed,
            &self.always,
            &self.given_back,
            &self.phi_inputs,
            &self.rows,
            &self.origins.awaited,
            &self.caught_from,
            &self.rejects,
        ]
        .map(size)
        .iter()
        .sum::<usize>()
            + self.named.values().map(BTreeSet::len).sum::<usize>()
            + self.put.values().map(BTreeSet::len).sum::<usize>()
            + self
                .stored_at
                .values()
                .map(|(to, put)| to.len() + put.len())
                .sum::<usize>()
            + self.origins.not_caller.len()
            + self.origins.returned.len()
    }

    /// Adds `values` to `names` and follows what each of them may be until nothing is new.
    /// Every other value that is met has to be in `names` already.
    fn settle(&self, names: &mut Names, values: &BTreeSet<ValueId>) {
        self.settle_by(names, values, &self.named, &self.unnamed, |_| true);
    }

    /// [`Run::settle`] by these links only. The result of an unknown call may be one of its
    /// inputs only if that call `ran`.
    fn settle_by(
        &self,
        names: &mut Names,
        values: &BTreeSet<ValueId>,
        named: &Named,
        unnamed: &BTreeMap<ValueId, BTreeSet<ValueId>>,
        ran: impl Fn(&InstrRef) -> bool,
    ) {
        for &value in values {
            Rc::make_mut(names.entry(value).or_default()).insert(value);
        }
        let mut by_field: BTreeMap<&Field, Vec<(ValueId, &BTreeSet<ValueId>)>> = BTreeMap::new();
        for ((holder, field), held) in named {
            by_field.entry(field).or_default().push((*holder, held));
        }
        let unnamed: Vec<_> = unnamed.iter().map(|(&of, held)| (of, held)).collect();
        // Base and holder -> whether they may be the same object, and how much was known
        // of both when that was found. What is known only grows, so a yes stays.
        let mut same: BTreeMap<(ValueId, ValueId), (usize, usize, bool)> = BTreeMap::new();
        let mut groups: BTreeMap<ValueId, Group> = BTreeMap::new();
        // Base and field, or no field for what may be under any -> what a read of it may
        // return, and the pass that found it. A pass may use what an earlier value of the
        // same pass changed only partly, because the last pass has to change nothing.
        let mut read: BTreeMap<(ValueId, Option<&Field>), (usize, Values)> = BTreeMap::new();
        for pass in 0.. {
            let mut changed = false;
            for &value in values {
                let mut more = Values::clone(&names[&value]);
                let known = more.len();
                let late =
                    matches!(&self.interner.values[value.index()], ValueKey::Def(at) if !ran(at));
                let given_back = self.given_back.get(&value).filter(|_| !late);
                let others = [&self.phi_inputs, &self.origins.awaited];
                let others = others.into_iter().filter_map(|sources| sources.get(&value));
                for sources in given_back.into_iter().chain(others) {
                    sources.iter().for_each(|source| more.join(&names[source]));
                }
                if let ValueKey::Proj { base, field, .. } = &self.interner.values[value.index()] {
                    let named = by_field.get(field).map(|held| (Some(field), held));
                    for (field, holders) in [(None, &unnamed)].into_iter().chain(named) {
                        let (at, found) = read
                            .entry((*base, field))
                            .or_insert((usize::MAX, Values::default()));
                        if *at != pass {
                            *at = pass;
                            for &(holder, held) in holders {
                                if self.may_name(names, *base, holder, &mut same, &mut groups) {
                                    held.iter().for_each(|held| found.join(&names[held]));
                                }
                            }
                        }
                        more.join(found);
                    }
                }
                if more.len() > known {
                    changed = true;
                    names.insert(value, Rc::new(more));
                }
            }
            if !changed {
                return;
            }
        }
    }

    /// Whether `base` and `holder` may be the same object by what `names` lists so far.
    fn may_name(
        &self,
        names: &Names,
        base: ValueId,
        holder: ValueId,
        same: &mut BTreeMap<(ValueId, ValueId), (usize, usize, bool)>,
        groups: &mut BTreeMap<ValueId, Group>,
    ) -> bool {
        let (left, right) = (&names[&base], &names[&holder]);
        if let Some(&(l, r, hit)) = same.get(&(base, holder))
            && (hit || (l, r) == (left.len(), right.len()))
        {
            return hit;
        }
        let group = groups.entry(holder).or_default();
        if group.values.len() != right.len() {
            *group = self.group(Values::clone(right));
        }
        let hit = left.iter().any(|value| {
            self.may_be_in(value, group) || group.caller && self.may_be_caller_object(value)
        });
        same.insert((base, holder), (left.len(), right.len(), hit));
        hit
    }

    fn has_read(&self, values: &BTreeSet<ValueId>) -> bool {
        values
            .iter()
            .any(|value| matches!(self.interner.values[value.index()], ValueKey::Proj { .. }))
    }

    /// Whether `value` may be an object that [`Run::names`] does not list, because it was
    /// read from the result of a helper with a known summary, by a getter, or from an
    /// object whose prototype was set. The result of an unknown call is listed.
    fn may_be_unnamed(&self, value: ValueId) -> bool {
        if !self.has_read(&self.on_the_way(&Names::new(), [value])) {
            return false;
        }
        let named: Vec<_> = self
            .named
            .iter()
            .flat_map(|((holder, name), held)| held.iter().map(move |&held| (*holder, name, held)))
            .collect();
        self.is_unnamed_by(value, &self.names([value]), &named)
    }

    /// [`Run::may_be_unnamed`] by `names`, and by what `named` put under which field of which
    /// object.
    fn is_unnamed_by(
        &self,
        value: ValueId,
        names: &Names,
        named: &[(ValueId, &Field, ValueId)],
    ) -> bool {
        let mut seen = BTreeSet::new();
        let mut pending = vec![value];
        while let Some(next) = pending.pop() {
            if !seen.insert(next) {
                continue;
            }
            pending.extend(self.sources(next).flatten());
            let ValueKey::Proj { base, field, .. } = &self.interner.values[next.index()] else {
                continue;
            };
            pending.push(*base);
            if names[base].iter().any(|of| self.is_helper_result(of)) {
                return true;
            }
            for &(holder, name, held) in named {
                let hides = name.as_str() == "__proto__" || name == field && self.is_closure(held);
                if hides
                    && self.may_be_same(
                        &names[base].iter().collect(),
                        &names[&holder].iter().collect(),
                    )
                {
                    return true;
                }
            }
        }
        false
    }

    /// Whether `value` is the result of a call that is neither unknown nor a loader.
    fn is_helper_result(&self, value: ValueId) -> bool {
        matches!(self.defined_by(value), Some(Instr::Call { callee, .. })
            if !self.given_back.contains_key(&value) && !self.model.returns_row(callee))
    }

    fn is_closure(&self, value: ValueId) -> bool {
        matches!(
            self.defined_by(value),
            Some(Instr::Alloc {
                kind: AllocKind::Closure { .. },
                ..
            })
        )
    }

    fn defined_by(&self, value: ValueId) -> Option<&Instr> {
        let ValueKey::Def(at) = &self.interner.values[value.index()] else {
            return None;
        };
        Some(&self.function.blocks()[at.block.index()].instrs()[at.index as usize])
    }

    /// `values` with everything they are read from or may be, up to what `known` lists.
    fn on_the_way(
        &self,
        known: &Names,
        values: impl IntoIterator<Item = ValueId>,
    ) -> BTreeSet<ValueId> {
        let mut found = BTreeSet::new();
        let mut pending: Vec<ValueId> = values.into_iter().collect();
        while let Some(next) = pending.pop() {
            if known.contains_key(&next) || !found.insert(next) {
                continue;
            }
            if let ValueKey::Proj { base, .. } = &self.interner.values[next.index()] {
                pending.push(*base);
            }
            pending.extend(self.sources(next).flatten());
        }
        found
    }

    /// The other values that `value` may be without a read.
    fn sources(&self, value: ValueId) -> impl Iterator<Item = &BTreeSet<ValueId>> {
        [&self.given_back, &self.phi_inputs, &self.origins.awaited]
            .into_iter()
            .filter_map(move |sources| sources.get(&value))
    }

    /// Whether one of `left` and one of `right` may be the same object.
    fn may_be_same(&self, left: &BTreeSet<ValueId>, right: &BTreeSet<ValueId>) -> bool {
        let values = &self.interner.values;
        let caller = |of: &BTreeSet<ValueId>| of.iter().any(|&v| self.may_be_caller_object(v));
        left.iter().any(|&a| {
            right
                .iter()
                .any(|&b| may_alias(values, &self.phi_inputs, &self.rows, a, b))
        }) || caller(left) && caller(right)
    }

    /// Whether `value` may have been changed on some path to here: through a direct write
    /// (first) or because a call was given it (second). A written object changes itself and
    /// every object that it is a part of. A given one also changes all that it holds.
    /// `narrow`: two different parameters are two objects (in the handler).
    /// `excuse`: leave out the marks that [`Run::excuse`] found for this value.
    fn changed(&self, state: &State, value: ValueId, narrow: bool, excuse: bool) -> (bool, bool) {
        if self.is_in(&state.loaded, value) {
            return (false, false);
        }
        let excused = self.excuses(state, value).filter(|_| excuse);
        let asked = state.asked.iter().any(|&of| {
            !excused.is_some_and(|excused| excused.contains(&of)) && self.touches(of, value, narrow)
        });
        let (written, given) = self.written_through(state, value, narrow);
        (written, given || asked)
    }

    /// The part of [`Run::changed`] that is never excused.
    fn written_through(&self, state: &State, value: ValueId, narrow: bool) -> (bool, bool) {
        if self.is_in(&state.loaded, value) {
            return (false, false);
        }
        let written = state.written.iter().any(|&of| {
            self.may_be_anyone(value)
                || self
                    .may_have_been(value)
                    .into_iter()
                    .any(|value| self.is_part_of(of, value, narrow))
        });
        let given = state
            .passed
            .iter()
            .any(|&of| self.touches(of, value, narrow));
        let lost = !state.lost.is_empty()
            && (self.may_be_caller_object(value) || self.may_be_anyone(value))
            && {
                let root = self.param_root(value);
                state
                    .lost
                    .iter()
                    .any(|of| !(narrow && of.is_some() && root.is_some() && *of != root))
            };
        (written, given || lost)
    }

    /// Whether a call that was given `of` may have changed `value`: one may be the other, a
    /// part of it, or something that it holds.
    fn touches(&self, of: ValueId, value: ValueId, narrow: bool) -> bool {
        // Two parameters of the handler, and nothing that connects them. The result of an
        // unknown call may be one and hold the other, but only if the call was given both.
        if narrow
            && of != value
            && matches!((self.param_root(of), self.param_root(value)),
                (Some(a), Some(b)) if a != b)
            && !self.may_hold_a_stored_value(of)
            && !self.may_hold_a_stored_value(value)
        {
            return false;
        }
        // An unknown call may return any object that other code ever got.
        if self.may_be_anyone(value) {
            return true;
        }
        // What is found through `of` was given with it, so each of these counts as `of`
        // does. The checked value may have another name for it, as a merged value has.
        let found = self.below(of, narrow);
        self.may_have_been(value).into_iter().any(|value| {
            let parts = self.parts(value);
            found.iter().any(|of| {
                self.is_part_of(of, value, narrow)
                    || self.may_be_changed_part(of, value, &parts, narrow)
            })
        })
    }

    /// Whether `value` is one of `values` or was read from one.
    fn is_in(&self, values: &BTreeSet<ValueId>, mut value: ValueId) -> bool {
        loop {
            if values.contains(&value) {
                return true;
            }
            match &self.interner.values[value.index()] {
                ValueKey::Proj { base, .. } => value = *base,
                _ => return false,
            }
        }
    }

    /// Whether `of` may be `value` or a part of it, under any name: a part that was read
    /// from it, or one that was stored in it. A change of `of` is then one of `value`.
    fn is_part_of(&self, of: ValueId, value: ValueId, narrow: bool) -> bool {
        let parts = self.parts(of);
        self.below(value, narrow)
            .iter()
            .any(|value| self.may_be_changed_part(value, of, &parts, narrow))
    }

    /// The other values that `value` may be, itself included: the values that were merged,
    /// and for a read what was stored there.
    fn may_be(&self, value: ValueId) -> BTreeSet<ValueId> {
        let mut found = BTreeSet::new();
        let mut pending = vec![value];
        while let Some(next) = pending.pop() {
            if found.insert(next) {
                pending.extend(self.sources(next).flatten());
                if let Some(names) = self.names([next]).get(&next) {
                    pending.extend(names.iter());
                }
            }
        }
        found
    }

    /// Everything that can be found through `of`, itself included. Unlike [`Run::reach`],
    /// this does not take the result of an unknown call for an object that holds what the
    /// call was given: these values have a mark of their own.
    fn below(&self, of: ValueId, narrow: bool) -> Rc<Values> {
        let kept = self.walks().below.get(&(of, narrow)).cloned();
        if let Some(below) = kept {
            return below;
        }
        let mut found = Values::default();
        let mut pending = vec![of];
        while let Some(next) = pending.pop() {
            // A literal is no object, so it connects nothing.
            if matches!(self.interner.values[next.index()], ValueKey::Const(_))
                || !found.insert(next)
            {
                continue;
            }
            pending.extend(self.sources(next).flatten());
            // A read may be what was stored there, and that holds things of its own.
            if let Some(names) = self.names([next]).get(&next) {
                pending.extend(names.iter());
            }
            for (&holder, held) in &self.holds {
                // The result of a call may be what the call was given, see `sources`. That
                // does not make it an object that holds it.
                let given = self.given_back.get(&holder);
                let is_new = |of: &&ValueId| given.is_none_or(|given| !given.contains(of));
                let parts = self.parts(holder);
                let holds = self.may_be_in(next, &parts)
                    || parts.caller && self.may_be_caller_object(next) && {
                        let apart = matches!(
                            (self.param_root(holder), self.param_root(next)),
                            (Some(a), Some(b)) if a != b
                        );
                        !(narrow && apart)
                    };
                if holds {
                    pending.extend(held.iter().filter(is_new));
                }
            }
        }
        let found = Rc::new(found);
        self.walks().below.insert((of, narrow), Rc::clone(&found));
        found
    }

    /// Every value through which other code can change one of `given`: what each may be, and
    /// the objects that it was read from.
    fn second_names(&self, given: &[ValueId]) -> BTreeSet<ValueId> {
        let mut found = BTreeSet::new();
        let mut pending = given.to_vec();
        while let Some(next) = pending.pop() {
            if matches!(self.interner.values[next.index()], ValueKey::Const(_))
                || !found.insert(next)
            {
                continue;
            }
            if let ValueKey::Proj { base, .. } = &self.interner.values[next.index()] {
                pending.push(*base);
            }
            pending.extend(self.may_be(next));
            pending.extend(self.elements.get(&next).into_iter().flatten());
            pending.extend(self.handed_back.get(&next).into_iter().flatten());
        }
        found
    }

    /// `value`, and what a helper of this file was given if `value` is or was read from its
    /// result. The helper may have returned that.
    fn may_have_been(&self, value: ValueId) -> BTreeSet<ValueId> {
        let mut found = BTreeSet::from([value]);
        let mut seen = BTreeSet::new();
        let mut pending = vec![value];
        while let Some(next) = pending.pop() {
            if !seen.insert(next) {
                continue;
            }
            if let ValueKey::Proj { base, .. } = &self.interner.values[next.index()] {
                pending.push(*base);
            }
            pending.extend(self.phi_inputs.get(&next).into_iter().flatten());
            pending.extend(self.origins.awaited.get(&next).into_iter().flatten());
            pending.extend(self.elements.get(&next).into_iter().flatten());
            for &given in self.handed_back.get(&next).into_iter().flatten() {
                found.insert(given);
                pending.push(given);
            }
        }
        found
    }

    /// The marks that do not count for `value`, or for the object that it was read from. A
    /// field that was written since may hold any other object.
    fn excuses<'s>(&self, state: &'s State, mut value: ValueId) -> Option<&'s BTreeSet<ValueId>> {
        loop {
            match &self.interner.values[value.index()] {
                ValueKey::Proj {
                    epoch: Epoch::Write(_),
                    ..
                } => return None,
                ValueKey::Proj { base, .. } => value = *base,
                _ => return state.excused.get(&value),
            }
        }
    }

    /// The excuses that hold on every path of a merge.
    fn merge_excuses<'s>(
        &self,
        incoming: impl Iterator<Item = &'s State> + Clone,
    ) -> BTreeMap<ValueId, BTreeSet<ValueId>> {
        let mut merged: BTreeMap<ValueId, BTreeSet<ValueId>> = BTreeMap::new();
        for (&value, marks) in incoming.clone().flat_map(|state| &state.excused) {
            merged
                .entry(value)
                .or_default()
                .extend(marks.iter().copied());
        }
        for (value, marks) in &mut merged {
            marks.retain(|mark| {
                incoming.clone().all(|state| {
                    !state.asked.contains(mark)
                        || state.excused.get(value).is_some_and(|e| e.contains(mark))
                })
            });
        }
        merged
    }

    /// Records objects that a check, a write or a field access of this file is about.
    fn protect(&mut self, values: impl IntoIterator<Item = ValueId>) {
        if !self.strict {
            return;
        }
        for value in values {
            if !matches!(self.interner.values[value.index()], ValueKey::Const(_)) {
                self.aliases_changed |= self.protected.insert(value);
            }
        }
    }

    /// Whether `value` is what a `catch` or `except` caught, by its own name. A value that
    /// was merged with it, read from it or thrown by name in the same `try` is not.
    fn is_caught(&self, value: ValueId) -> bool {
        matches!(
            self.defined_by(value),
            Some(Instr::Unsupported { reason: UnsupportedReason::ExceptionHandling, operands, .. })
                if operands.is_empty()
        )
    }

    /// Whether `value` is read by a name from outside the function, like the class in
    /// `e instanceof X`.
    fn is_plain_name(&self, value: ValueId) -> bool {
        matches!(
            self.defined_by(value),
            Some(Instr::Unsupported {
                reason: UnsupportedReason::Expression | UnsupportedReason::CapturedRead,
                operands,
                ..
            }) if operands.is_empty()
        )
    }

    /// Whether `value` may be, hold, or be a part of an object in [`Run::protected`]. What
    /// was read from `result`, the value that is asked about, does not count.
    ///
    /// An object that was read only to make the argument of `own` does not count.
    fn is_protected(&self, value: ValueId, result: ValueId, own: Option<InstrRef>) -> bool {
        let mut seen = BTreeSet::new();
        let read_for_another = |(_, calls): &(&ValueId, &BTreeSet<InstrRef>)| {
            calls.iter().any(|&call| Some(call) != own)
        };
        let keys = self.key_bases.iter().filter(read_for_another);
        let mut pending: Vec<ValueId> = keys.map(|(&base, _)| base).collect();
        pending.extend(&self.protected);
        while let Some(next) = pending.pop() {
            if next == result || !seen.insert(next) {
                continue;
            }
            // Follow each one to the objects that it was read from or merged of.
            if let ValueKey::Proj { base, .. } = &self.interner.values[next.index()] {
                pending.push(*base);
                continue;
            }
            // The result of a helper may be what the helper was given. It may be another
            // object too, so it is still asked about itself below.
            pending.extend(self.handed_back.get(&next).into_iter().flatten());
            let sources: Vec<ValueId> = [&self.phi_inputs, &self.origins.awaited, &self.elements]
                .into_iter()
                .filter_map(|sources| sources.get(&next))
                .flatten()
                .copied()
                .collect();
            if !sources.is_empty() {
                pending.extend(sources);
                continue;
            }
            // The result of an unknown call may be any object at all, so only what is known
            // to connect the two counts. Its own marks and [`Run::dealt`] cover the rest.
            let linked = if self.may_be_anyone(next) {
                let found = self.below(value, true);
                found.iter().any(|of| self.may_be_in(next, &self.parts(of)))
            } else {
                self.touches(value, next, true)
            };
            if linked {
                return true;
            }
        }
        false
    }

    /// The marks that do not count for `result`, the new result of an unknown call. That
    /// the call was given a value is no sign that it changed what it returns, and neither
    /// is an earlier call that had nothing to do with it, as a log before a load. It is one
    /// if a check, a write or a field access of this file is about the value (it may return
    /// a row that it changed), or if this call may find an object that was changed before:
    /// as an argument, or in the receiver.
    ///
    /// A call that the policy does not declare as a loader has no excuse at all: it may return
    /// an object that other code changed before, also one that this file never uses.
    fn excuse(
        &self,
        state: &State,
        callee: &Callee,
        older: &BTreeSet<ValueId>,
        receivers: &[ValueId],
        args: &[ValueId],
        result: ValueId,
    ) -> BTreeSet<ValueId> {
        if !self.model.is_declared_load(callee) {
            return BTreeSet::new();
        }
        let own = match self.interner.values[result.index()] {
            ValueKey::Def(at) => Some(at),
            _ => None,
        };
        let mut inputs = receivers.iter().chain(args).copied();
        if !self.may_be_anyone(result)
            || receivers
                .iter()
                .any(|&receiver| self.may_be_anyone(receiver))
            || inputs
                .any(|input| !self.is_plain_key(input) && self.is_protected(input, result, own))
        {
            return BTreeSet::new();
        }
        let same = |a: ValueId, b: ValueId| {
            self.may_be_in(a, &self.parts(b)) || self.may_be_in(b, &self.parts(a))
        };
        let is_kept_by_receiver = |mark: ValueId| {
            let is_one = |values: &BTreeSet<ValueId>| values.iter().any(|&of| same(of, mark));
            self.dealt
                .iter()
                .filter(|(of, _)| receivers.iter().any(|&receiver| same(**of, receiver)))
                .any(|(_, dealt)| is_one(&dealt.made) || is_one(&dealt.given))
        };
        let counts = |mark: ValueId| {
            // What changed before the call counts with every use of it, also this key.
            let own = own.filter(|_| !older.contains(&mark));
            self.is_protected(mark, result, own)
                || older.contains(&mark)
                    && (args.iter().any(|&arg| self.touches(mark, arg, true))
                        || !receivers.contains(&mark) && is_kept_by_receiver(mark))
        };
        state
            .asked
            .iter()
            .copied()
            .filter(|&mark| self.is_plain_key(mark) || !counts(mark))
            .collect()
    }

    /// Whether `value` is a field of `params` or `query` of a parameter, the parts of a
    /// request that hold strings. Nothing in this file may have put another value there.
    fn is_plain_key(&self, value: ValueId) -> bool {
        let read = |value: ValueId| match &self.interner.values[value.index()] {
            ValueKey::Proj { base, field, epoch } if !matches!(epoch, Epoch::Write(_)) => {
                Some((*base, field.as_str()))
            }
            _ => None,
        };
        let Some((holder, _)) = read(value) else {
            return false;
        };
        read(holder).is_some_and(|(request, field)| {
            matches!(field, "params" | "query")
                && matches!(self.interner.values[request.index()], ValueKey::Param(_))
        }) && !self.may_hold_a_stored_value(value)
    }

    /// Whether this file may have put something into `value` or into an object that it was
    /// read from. What an unknown call was given does not count: it has a mark of its own.
    fn may_hold_a_stored_value(&self, mut value: ValueId) -> bool {
        loop {
            for (&holder, held) in &self.holds {
                let given = self.given_back.get(&holder);
                // A literal connects no two objects, and `given_back` leaves it out.
                if held.iter().all(|of| {
                    matches!(self.interner.values[of.index()], ValueKey::Const(_))
                        || given.is_some_and(|given| given.contains(of))
                }) {
                    continue;
                }
                let parts = self.parts(holder);
                if self.may_be_in(value, &parts) || parts.caller && self.may_be_caller_object(value)
                {
                    return true;
                }
            }
            match &self.interner.values[value.index()] {
                ValueKey::Proj { base, .. } => value = *base,
                _ => return false,
            }
        }
    }

    /// [`Run::may_be_part`] for a change of `of`, whose parts are `parts`. Two objects of the
    /// caller may be one object, and so may the result of an unknown call and either. The
    /// narrow form keeps apart only two different parameters (read through fields): a value
    /// of the file, a global or the result of an unknown call may still hold a parameter.
    fn may_be_changed_part(
        &self,
        value: ValueId,
        of: ValueId,
        parts: &Group,
        narrow: bool,
    ) -> bool {
        if self.may_be_in(value, parts)
            || parts
                .reads
                .iter()
                .any(|&part| self.may_be_read_as(value, part))
        {
            return true;
        }
        let callers = parts.caller || parts.values.iter().any(|part| self.may_be_anyone(part));
        if !callers || !(self.may_be_caller_object(value) || self.may_be_anyone(value)) {
            return false;
        }
        let apart = matches!(
            (self.param_root(of), self.param_root(value)),
            (Some(a), Some(b)) if a != b
        );
        !(narrow && apart)
    }

    /// Whether `value` and the read `part` may be one object because their bases may be one,
    /// as `row.owner` and `box.kept.owner` after `box.kept = row`. [`may_alias`] compares
    /// the bases by their own names only, not by what was stored where they were read from.
    fn may_be_read_as(&self, value: ValueId, part: ValueId) -> bool {
        let keys = &self.interner.values;
        if !matches!(
            keys[value.index()],
            ValueKey::Proj { .. } | ValueKey::Phi(..)
        ) {
            return false;
        }
        let mut pending = vec![(value, part)];
        let mut seen = BTreeSet::new();
        while let Some((left, right)) = pending.pop() {
            if !seen.insert((left, right)) {
                continue;
            }
            let (left, right) = (self.may_be(left), self.may_be(right));
            for &a in &left {
                for &b in &right {
                    if may_alias(keys, &self.phi_inputs, &self.rows, a, b) {
                        return true;
                    }
                    if let (
                        ValueKey::Proj {
                            base: x, field: f, ..
                        },
                        ValueKey::Proj {
                            base: y, field: g, ..
                        },
                    ) = (&keys[a.index()], &keys[b.index()])
                        && f == g
                    {
                        pending.push((*x, *y));
                    }
                }
            }
        }
        false
    }

    /// The parameter that `value` is read from, through fields only.
    /// A read of the field that a write of this function last set on this very object is
    /// the value it stored, so it is read from that value's parameter instead. A write to
    /// another object that may be this one gives the same epoch but no such certainty.
    fn param_root(&self, mut value: ValueId) -> Option<u32> {
        let mut seen = BTreeSet::new();
        loop {
            if !seen.insert(value) {
                return None;
            }
            match &self.interner.values[value.index()] {
                ValueKey::Param(index) => return Some(*index),
                // An element is read from its collection, if nothing else was put there.
                ValueKey::Def(_) => {
                    let mut from = self.elements.get(&value)?.iter();
                    match (from.next(), from.next()) {
                        (Some(&of), None) if self.holds_only_its_own(of) => value = of,
                        _ => return None,
                    }
                }
                ValueKey::Proj { base, field, epoch } => {
                    value = match epoch {
                        Epoch::Write(at) => match self.stores.get(at) {
                            Some(&(object, stored))
                                if object == *base
                                    && matches!(
                                        &self.function.blocks()[at.block.index()].instrs()
                                            [at.index as usize],
                                        Instr::FieldWrite { field: written, .. } if written == field
                                    ) =>
                            {
                                stored
                            }
                            _ => *base,
                        },
                        _ => *base,
                    };
                }
                _ => return None,
            }
        }
    }

    /// Whether everything that can be found through `collection` was read from the same
    /// parameter.
    fn holds_only_its_own(&self, collection: ValueId) -> bool {
        let root = |value: ValueId| {
            let mut seen = BTreeSet::new();
            let mut pending = vec![value];
            let mut roots = BTreeSet::new();
            while let Some(next) = pending.pop() {
                if !seen.insert(next) {
                    continue;
                }
                match &self.interner.values[next.index()] {
                    ValueKey::Param(index) => {
                        roots.insert(Some(*index));
                    }
                    ValueKey::Proj { base, .. } => pending.push(*base),
                    ValueKey::Def(_) if self.elements.contains_key(&next) => {
                        pending.extend(&self.elements[&next]);
                    }
                    _ => {
                        roots.insert(None);
                    }
                }
            }
            roots
        };
        let own = root(collection);
        own.len() == 1
            && !own.contains(&None)
            && self.reach([collection]).into_iter().all(|of| {
                matches!(self.interner.values[of.index()], ValueKey::Const(_)) || root(of) == own
            })
    }

    /// Whether `value` may be the result of an unknown call, which may be any object of the
    /// caller. A loaded row is not: a loader that returns an object of the handler is a
    /// limit of its own.
    fn is_unknown_result(&self, value: ValueId) -> bool {
        self.comes_from_a_call(value, false)
    }

    /// Like [`Run::is_unknown_result`], also behind a helper of this file, unless its
    /// result is known to be new.
    fn may_be_anyone(&self, value: ValueId) -> bool {
        self.comes_from_a_call(value, true)
    }

    fn comes_from_a_call(&self, value: ValueId, helpers: bool) -> bool {
        let mut seen = BTreeSet::new();
        let mut pending = vec![value];
        while let Some(next) = pending.pop() {
            if !seen.insert(next) {
                continue;
            }
            match &self.interner.values[next.index()] {
                ValueKey::Proj { base, .. } => {
                    pending.push(*base);
                    // What was stored there may be such a result too.
                    if helpers && let Some(names) = self.names([next]).get(&next) {
                        pending.extend(names.iter());
                    }
                }
                ValueKey::Phi(..) => {
                    pending.extend(self.phi_inputs.get(&next).into_iter().flatten())
                }
                ValueKey::Def(_) => {
                    if let Some(sources) = self.origins.awaited.get(&next) {
                        pending.extend(sources.iter().copied());
                    } else if helpers && let Some(from) = self.elements.get(&next) {
                        pending.extend(from);
                    } else if let Some(Instr::Call { callee, site, .. }) = self.defined_by(next) {
                        let is_local = matches!(callee, Callee::Local(_));
                        if is_local && !helpers {
                            continue;
                        }
                        let unknown =
                            if helpers && (is_local || self.model.summary(callee).is_some()) {
                                self.handed_back.contains_key(&next)
                            } else {
                                self.model.effect(callee, site) == CallEffect::Opaque
                                    && !self.model.returns_row(callee)
                            };
                        if unknown {
                            return true;
                        }
                    }
                }
                _ => {}
            }
        }
        false
    }

    /// The values that a fact made by a call with these inputs may bind and that may have
    /// been changed: each input, what was read from it, and what a merged one may be.
    fn record_stale(&self, state: &State, inputs: &[ValueId], effects: &mut InstrValues) {
        if state.written.is_empty()
            && state.passed.is_empty()
            && state.asked.is_empty()
            && state.lost.is_empty()
        {
            return;
        }
        effects.asked_of = self.interner.values.len();
        let mut candidates: BTreeSet<ValueId> = inputs.iter().copied().collect();
        let mut pending: Vec<ValueId> = inputs.to_vec();
        while let Some(next) = pending.pop() {
            for &input in self.phi_inputs.get(&next).into_iter().flatten() {
                if candidates.insert(input) {
                    pending.push(input);
                }
            }
        }
        // A projection is interned after its base, so one pass finds every depth.
        for (index, key) in self.interner.values.iter().enumerate() {
            if let ValueKey::Proj { base, .. } = key
                && candidates.contains(base)
            {
                candidates.insert(ValueId(index as u32));
            }
        }
        for value in candidates {
            if matches!(self.interner.values[value.index()], ValueKey::Const(_)) {
                continue;
            }
            // In a helper two parameters may be one object, and nothing is excused.
            if self.changed(state, value, true, true) != (false, false) {
                effects.stale.insert(value);
                if self.written_through(state, value, true) != (false, false) {
                    effects.stale_by_write.insert(value);
                }
            } else if self.changed(state, value, false, false) != (false, false) {
                effects.stale_in_helper.insert(value);
            }
        }
    }

    /// Whether something put into `holder` can be found through `value`: `holder` may be
    /// `value` or a part of it, or both may be objects of the caller. The result of an
    /// opaque call may be any input of that call.
    fn may_hold_for(&self, holder: ValueId, value: ValueId) -> bool {
        self.may_be_part(value, &self.parts(holder))
    }

    fn may_be_part(&self, value: ValueId, parts: &Group) -> bool {
        self.may_be_in(value, parts) || parts.caller && self.may_be_caller_object(value)
    }

    /// [`Run::parts`] of all `holders` together.
    fn all_parts(&self, holders: BTreeSet<ValueId>) -> Rc<Group> {
        let fresh = || {
            let mut all = Values::default();
            for &holder in &holders {
                all.join(&self.parts(holder).values);
            }
            self.group(all)
        };
        let kept = match &self.walks().holders {
            Some((of, group)) if *of == holders => Some(Rc::clone(group)),
            _ => None,
        };
        if let Some(group) = kept {
            #[cfg(test)]
            assert_eq!(*group, fresh(), "the kept holders are out of date");
            return group;
        }
        let group = Rc::new(fresh());
        self.walks().holders = Some((holders, Rc::clone(&group)));
        group
    }

    /// Everything that `holder` may be or be a part of. It does not depend on the value
    /// that is looked for, so it is kept for each holder.
    fn parts(&self, holder: ValueId) -> Rc<Group> {
        let fresh = || {
            let names = self.names([holder]);
            let mut seen = Values::default();
            let mut pending = vec![holder];
            while let Some(next) = pending.pop() {
                if !seen.insert(next) {
                    continue;
                }
                if let ValueKey::Proj { base, .. } = &self.interner.values[next.index()] {
                    pending.push(*base);
                }
                let Some(names) = names.get(&next) else {
                    pending.extend(self.sources(next).flatten());
                    continue;
                };
                // What is listed includes what each of these values may be, so only the
                // objects that they are read from can be new.
                for name in names.iter() {
                    if seen.insert(name)
                        && let ValueKey::Proj { base, .. } = &self.interner.values[name.index()]
                    {
                        pending.push(*base);
                    }
                }
            }
            self.group(seen)
        };
        let kept = self.walks().parts.get(&holder).cloned();
        if let Some(parts) = kept {
            #[cfg(test)]
            assert_eq!(*parts, fresh(), "the kept parts are out of date");
            return parts;
        }
        let parts = Rc::new(fresh());
        self.walks().parts.insert(holder, Rc::clone(&parts));
        parts
    }

    /// Whether `holder` may be `value` or a part of it.
    fn may_be_part_of(&self, holder: ValueId, value: ValueId) -> bool {
        let mut part = holder;
        loop {
            if may_alias(
                &self.interner.values,
                &self.phi_inputs,
                &self.rows,
                value,
                part,
            ) {
                return true;
            }
            match &self.interner.values[part.index()] {
                ValueKey::Proj { base, .. } => part = *base,
                _ => return false,
            }
        }
    }

    fn operand(&mut self, state: &State, operand: &Operand) -> ValueId {
        match operand {
            Operand::Local(local) => state.env[local.index()],
            Operand::Const(value) => self.interner.intern(ValueKey::Const(value.clone())),
            Operand::This => self.interner.intern(ValueKey::This),
        }
    }

    fn transfer(
        &mut self,
        block: BlockId,
        mut state: State,
        mut record: Option<&mut Record>,
    ) -> Exits {
        let body = &self.function.blocks()[block.index()];
        let mut unwind = None;
        let mut failures = Vec::new();
        let columns = match body.terminator() {
            Terminator::Region { unwind, .. } => Some(
                self.function
                    .local_ids()
                    .filter(|&id| self.cfg.live_in(*unwind, id))
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        };
        for (index, instr) in body.instrs().iter().enumerate() {
            let at = InstrRef {
                block,
                index: u32::try_from(index).unwrap_or(u32::MAX),
            };
            if let Some(record) = record.as_deref_mut() {
                if let Some(query) = &record.request
                    && query.at == at
                    && let Instr::Call { args, .. } = instr
                    && let Some(obj) = args.get(query.index as usize)
                {
                    record.projection = Some(self.project(&state, obj, &query.field));
                }
                for local in cfg::instr_reads(instr) {
                    record
                        .reads
                        .insert((Point::Instr(at), local), state.env[local.index()]);
                }
            }
            let split = body.completes(index);
            let (effects, failed) = self.step(&mut state, at, instr, split, columns.as_deref());
            if let Some(failed) = failed {
                if columns.is_some() {
                    failures.push((at.index, failed));
                } else {
                    unwind = Some(failed);
                }
            }
            if let Some(record) = record.as_deref_mut() {
                if split {
                    match body.terminator() {
                        Terminator::Completion { normal, .. } => {
                            record.normal_edges.insert(at, *normal);
                        }
                        Terminator::Region {
                            marks,
                            normal,
                            unwind,
                        } => {
                            record.normal_edges.insert(at, *normal);
                            record
                                .region_edges
                                .insert(at, (marks.last() != Some(&at.index)).then_some(*unwind));
                        }
                        _ => unreachable!(),
                    }
                }
                record.instrs.insert(at, effects);
            }
        }
        if let Some(record) = record {
            for local in cfg::terminator_reads(body.terminator()) {
                record
                    .reads
                    .insert((Point::Terminator(block), local), state.env[local.index()]);
            }
        }
        if let Terminator::Branch { cond, .. }
        | Terminator::Return(Some(cond))
        | Terminator::Throw(cond) = body.terminator()
        {
            // Interns constant operands so every operand has a value.
            let value = self.operand(&state, cond);
            if matches!(body.terminator(), Terminator::Throw(_)) {
                self.keep(&mut state, &[value]);
            }
        }
        Exits {
            normal: state,
            unwind,
            failures,
        }
    }

    fn project(&mut self, state: &State, obj: &Operand, field: &Field) -> ValueId {
        let base = self.operand(state, obj);
        let epoch = state
            .mem
            .get(&base)
            .map_or(Epoch::Entry, |mem| mem.epoch(field));
        self.interner.intern(ValueKey::Proj {
            base,
            field: field.clone(),
            epoch,
        })
    }

    fn record_row(&mut self, result: ValueId, source: ValueId) {
        let mut work = vec![source];
        let mut seen = BTreeSet::new();
        while let Some(id) = work.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(inputs) = self.phi_inputs.get(&id) {
                work.extend(inputs);
            } else if let Some(promises) = self.rows.get(&id) {
                work.extend(promises);
            } else if let ValueKey::Def(at) = self.interner.values[id.index()]
                && let Instr::Call { callee, .. } =
                    &self.function.blocks()[at.block.index()].instrs()[at.index as usize]
                && self.model.returns_row(callee)
            {
                let new = self.rows.entry(result).or_default().insert(id);
                self.facts += usize::from(new);
                self.aliases_changed |= new;
            }
        }
    }

    fn step(
        &mut self,
        state: &mut State,
        at: InstrRef,
        instr: &Instr,
        split: bool,
        columns: Option<&[LocalId]>,
    ) -> (InstrValues, Option<State>) {
        let mut unwind = None;
        let mut escape_result = false;
        let mut effects = InstrValues::default();
        // What a failure of this instruction may throw, see [`State::thrown`].
        let mut throws: Vec<ValueId> = Vec::new();
        let mut throws_unknown = false;
        let mut excused = None;
        let fresh = ValueKey::Def(at);
        // A failed field write stores nothing and escapes nothing: its
        // handler sees the state before the write.
        if split && matches!(instr, Instr::FieldWrite { .. }) {
            unwind = Some(Self::failure_state(state, columns));
        }
        let def = match instr {
            Instr::Assign { dst, src } => {
                let value = self.operand(state, src);
                // A handler that a call can reach too gets no value from an explicit throw.
                if self.is_exception(*dst) {
                    state.thrown.insert(value);
                    // In Python the new exception holds the one that was being handled.
                    if state.thrown_unknown {
                        self.link_caught(state, value);
                    }
                }
                Some(value)
            }
            Instr::Call {
                callee, args, site, ..
            } => {
                let mut inputs = Vec::with_capacity(args.len() + 1);
                let mut effect = match callee {
                    Callee::Dynamic(target) => {
                        let target = self.operand(state, target);
                        inputs.push(target);
                        // A parameter that is called may run code that holds every other
                        // one, as `next()` does.
                        if matches!(self.interner.values[target.index()], ValueKey::Param(_)) {
                            let all: Vec<ValueId> = self.caller_objects().collect();
                            self.record_given(state, &all);
                        }
                        CallEffect::Opaque
                    }
                    Callee::Opaque {
                        receiver: Some(receiver),
                        ..
                    } => {
                        inputs.push(self.operand(state, receiver));
                        self.model.effect(callee, site)
                    }
                    Callee::Import { .. } | Callee::Local(_) | Callee::Opaque { .. } => {
                        self.model.effect(callee, site)
                    }
                };
                let has_target = !inputs.is_empty();
                for arg in args {
                    inputs.push(self.operand(state, arg));
                }
                let older = self.strict.then(|| state.asked.clone());
                self.protect_inputs(callee, &inputs, usize::from(has_target));
                let quiet = self.changes_nothing(callee, &inputs);
                let writes = self.may_write_inputs(callee);
                // Asked before this call records anything, so a check never stales itself.
                if effect == CallEffect::NoEffect || self.model.summary(callee).is_some() {
                    self.record_stale(state, &inputs, &mut effects);
                }
                // Code that this call runs may change what was stored where it finds it.
                if effect != CallEffect::NoEffect {
                    self.give_stored(state);
                }
                // A sink or a loader may keep an argument that the policy gives no meaning.
                let extra: Vec<ValueId> = inputs[inputs.len() - args.len()..]
                    .iter()
                    .enumerate()
                    .filter(|&(index, _)| self.model.keeps_argument(callee, index))
                    .map(|(_, &input)| input)
                    .collect();
                let given = inputs.clone();
                let gives_unkept = inputs.iter().all(|&input| self.is_unkept(state, input));
                self.keep(state, &inputs);
                let result = self.interner.intern(fresh);
                // A check may return what it was given, so its result was changed as well.
                for stale in [
                    &mut effects.stale,
                    &mut effects.stale_in_helper,
                    &mut effects.stale_by_write,
                ] {
                    if inputs.iter().any(|input| stale.contains(input)) {
                        stale.insert(result);
                    }
                }
                // A helper that only passes a call on is judged like that call. The call
                // is also given what the helper captured, so these values are inputs too.
                // They are known only if this function allocates the helper.
                let passed_on = match callee {
                    Callee::Local(key)
                        if effect == CallEffect::Opaque
                            && self.model.summary(callee).is_none()
                            && self.model.only_passes_on(key) =>
                    {
                        self.captured.get(key).cloned()
                    }
                    _ => None,
                };
                let passes_on = passed_on.is_some();
                inputs.extend(passed_on.into_iter().flatten());
                let reached = self.reaches_closure(state, &inputs);
                // A closure in an object without a name may be in any object that is given.
                let gives_object = inputs
                    .iter()
                    .chain(self.captured_by(callee).into_iter().flatten())
                    .any(|input| {
                        !matches!(self.interner.values[input.index()], ValueKey::Const(_))
                    });
                let runs_closure = reached || state.closure_lost && gives_object;
                let captured = self.captured_by(callee).into_iter().flatten().copied();
                let mut runs_caught =
                    self.reaches_caught(state, inputs.iter().copied().chain(captured));
                effects.given_closure = runs_closure;
                // A helper of this file without a summary counts too, unless its body is
                // known to allocate no such closure or the policy says what it does.
                let (gives_closure, keeps_closure, result_kept) =
                    match (callee, self.model.summary(callee)) {
                        (Callee::Local(_) | Callee::Import { .. }, Some(summary)) => (
                            summary.gives_closure,
                            summary.keeps_closure,
                            summary.result_kept,
                        ),
                        (Callee::Local(key), None) if !passes_on => {
                            let unknown =
                                effect == CallEffect::Opaque && !self.model.gives_no_closure(key);
                            (unknown, unknown, unknown)
                        }
                        // Unknown code may still hold the object that it returns.
                        _ => (false, false, effect == CallEffect::Opaque),
                    };
                let private = if reached {
                    self.new_objects(state, &inputs)
                } else {
                    BTreeSet::new()
                };
                self.share(state, &inputs);
                state.closure_lost |= self.loses_closure(callee, &inputs, gives_closure, reached);
                // A helper that runs unknown code may give it whatever the helper can reach.
                let hands_on = match (callee, self.model.summary(callee)) {
                    (Callee::Local(_) | Callee::Import { .. }, Some(summary)) => {
                        summary.is_unknown() || summary.clobbers_escaped
                    }
                    (Callee::Local(_), None) => effect == CallEffect::Opaque,
                    _ => false,
                } || matches!(callee, Callee::Local(key) if self.model.gives_extra(key));
                let hands_on =
                    hands_on && !matches!(callee, Callee::Local(key) if self.model.is_inert(key));
                if hands_on {
                    self.hand_on(state, &inputs);
                    if let Some(captured) = self.captured_by(callee) {
                        let captured: Vec<ValueId> = captured.iter().copied().collect();
                        self.hand_on(state, &captured);
                    }
                }
                self.hand_on(state, &extra);
                if self.strict {
                    let keys = &self.interner.values;
                    let objects = extra
                        .iter()
                        .filter(|of| !matches!(keys[of.index()], ValueKey::Const(_)));
                    state.stored_out.extend(objects);
                }
                let had_kept = self.closure_is_kept(state);
                effects.after_kept = had_kept;
                if !matches!(callee, Callee::Local(key) if self.model.is_inert(key)) {
                    for &captured in self.captured_by(callee).into_iter().flatten() {
                        self.give(state, captured);
                    }
                    self.give_away(state, &inputs);
                    // Counts from the next call on, like a closure that this one kept.
                    if result_kept {
                        self.hand_on(state, &[result]);
                        self.give_away(state, &[result]);
                        // What a local helper captured is not in the inputs, so its result
                        // may be such an object.
                        if self.captured_by(callee).is_none_or(BTreeSet::is_empty) {
                            self.aliases_changed |= self.foreign.insert(result);
                        }
                    }
                    state.closure_kept |= keeps_closure;
                }
                if gives_closure {
                    self.give_closure(state, result, &inputs, self.model.summary(callee));
                }
                // A helper that gives its own closure to a call runs unknown code there, so
                // its summary clobbers. One that only returns or stores it does not.
                state.closure_kept |= runs_closure
                    || gives_closure
                        && self
                            .model
                            .summary(callee)
                            .is_none_or(|summary| summary.is_unknown() || summary.clobbers_escaped);
                // Counts from the next call on, so it is set after `had_kept`. For the check
                // itself an unknown function is covered by the assumption about guards.
                let kept_before = state.caught_kept;
                state.caught_kept |= runs_caught;
                if runs_caught && matches!(callee, Callee::Import { .. } | Callee::Opaque { .. }) {
                    let known = self.caught_results.entry(result).or_default();
                    for &input in &inputs {
                        self.aliases_changed |= known.insert(input);
                    }
                }
                let runs_later = state.checked_after_caught && !matches!(callee, Callee::Local(_));
                if runs_caught
                    && kept_before
                    && self.model.is_check(callee)
                    && !self.check_reaches_caught(state, &inputs)
                {
                    runs_caught = false;
                    state.checked_after_caught = true;
                }
                let unknown_code = hands_on || effect == CallEffect::Opaque;
                if unknown_code && !matches!(callee, Callee::Local(key) if self.model.is_inert(key))
                {
                    let captured: Vec<ValueId> = self
                        .captured_by(callee)
                        .into_iter()
                        .flatten()
                        .copied()
                        .collect();
                    for input in inputs.iter().copied().chain(captured) {
                        self.aliases_changed |= self.given_to_unknown.insert(input);
                    }
                }
                if runs_closure || runs_caught {
                    effect = CallEffect::Opaque;
                    self.give_stored(state);
                }
                let applied = match (callee, self.model.summary(callee)) {
                    (Callee::Local(_) | Callee::Import { .. }, Some(summary))
                        if !runs_closure && !runs_caught =>
                    {
                        self.apply_summary(state, at, summary, &inputs, &mut effects)
                    }
                    _ => None,
                };
                if applied.is_some()
                    && let Some(summary) = self.model.summary(callee)
                {
                    let at_root = |root: &Root| {
                        root.param()
                            .and_then(|index| inputs.get(index as usize).copied())
                    };
                    let written: Vec<ValueId> = summary
                        .writes
                        .iter()
                        .filter_map(|(root, _)| at_root(root))
                        .collect();
                    self.record_written(state, &written);
                    if summary.clobbers_escaped {
                        self.record_call(state, &inputs, writes);
                    } else {
                        // It ran no unknown code, so it only stored or returned these. That
                        // is no change, but they are found through what it wrote to.
                        let known_outside = self.strict
                            && written.iter().any(|&of| {
                                self.may_be_unnamed(of)
                                    || self.is_from_outside(of)
                                    || self.changed(state, of, false, false).1
                            });
                        if known_outside {
                            state
                                .stored_out
                                .extend(summary.escapes.iter().filter_map(at_root));
                        }
                    }
                    let made = summary
                        .writes
                        .iter()
                        .filter_map(|(root, _)| inputs.get(root.param()? as usize).copied())
                        .chain([result]);
                    let made: BTreeSet<ValueId> = made.collect();
                    let captured = self.captured_by(callee).into_iter().flatten();
                    let of: BTreeSet<ValueId> = inputs
                        .iter()
                        .chain(captured)
                        .copied()
                        .filter(|of| {
                            !matches!(self.interner.values[of.index()], ValueKey::Const(_))
                        })
                        .collect();
                    // The summary names only arguments as stored. This helper may also have
                    // stored an object that it made itself.
                    let stores =
                        matches!(callee, Callee::Local(key) if self.model.own_writes(key).stores);
                    state.unknown_given |= stores
                        && summary
                            .writes
                            .iter()
                            .filter_map(|(root, _)| inputs.get(root.param()? as usize))
                            .any(|&of| self.is_from_outside(of) || self.may_be_caller_object(of));
                    for made in made {
                        let known = self.made_of.entry(made).or_default();
                        for &of in &of {
                            self.aliases_changed |= known.insert(of);
                        }
                    }
                }
                // A guard may return an object it was given. A loader returns a
                // row, and an opaque result is escaped already.
                if applied == Some(false)
                    || applied.is_none()
                        && (effect == CallEffect::Opaque || self.model.returns_row(callee))
                {
                    self.facts += usize::from(self.origins.not_caller.insert(result));
                }
                if applied.is_some()
                    && let Some(summary) = self.model.summary(callee)
                {
                    // A summary is applied only to a call whose inputs are its arguments.
                    for index in summary.result_carries() {
                        let Some(&arg) = inputs.get(index as usize) else {
                            continue;
                        };
                        if !matches!(self.interner.values[arg.index()], ValueKey::Const(_)) {
                            let known = self.rejects.entry(result).or_default();
                            let new = known.insert(arg);
                            self.facts += usize::from(new);
                            self.aliases_changed |= new;
                        }
                    }
                }
                if let Some(result_escapes) = applied {
                    escape_result = result_escapes;
                } else if effect == CallEffect::Opaque {
                    effects.opaque_call = true;
                    if !quiet {
                        self.record_call(state, &inputs, writes);
                        if let Some(captured) = self.captured_by(callee) {
                            let captured: Vec<ValueId> = captured.iter().copied().collect();
                            self.record_call(state, &captured, writes);
                        }
                    }
                    for &input in &inputs {
                        self.escape(state, input, &mut effects.escaped);
                    }
                    // The result of an unknown call may be an object of the caller, so giving
                    // one away, or what holds one, gives every caller object away, as giving
                    // a parameter does.
                    if self.strict
                        && !quiet
                        && !state.caller_given
                        && self
                            .reach(inputs.iter().copied())
                            .into_iter()
                            .any(|value| self.is_unknown_result(value))
                    {
                        state.caller_given = true;
                        effects.escaped.extend(self.caller_objects());
                    }
                    let found = if reached {
                        self.handed_out(&inputs, Some(&private))
                    } else {
                        BTreeSet::new()
                    };
                    self.share_closures(state, at, &inputs, &found);
                    if reached {
                        self.open(state, found);
                    } else {
                        self.hand_on(state, &inputs);
                    }
                    // Also without an argument, the result is one of an unknown call, see
                    // [`Run::is_helper_result`].
                    self.given_back.entry(result).or_default();
                    for &input in &inputs {
                        // A literal holds nothing, and equal literals are one value here.
                        if !matches!(self.interner.values[input.index()], ValueKey::Const(_)) {
                            let returned = self.given_back.entry(result).or_default();
                            let new = returned.insert(input);
                            self.facts += usize::from(new);
                            self.aliases_changed |= new;
                        }
                    }
                    self.put(state, at, result, inputs.iter().copied());
                    self.clobber(state, at, &mut effects);
                    escape_result = true;
                } else {
                    for &input in &inputs {
                        self.give_contents(state, input);
                    }
                }
                if had_kept && !effects.opaque_call && (runs_later || self.model.runs_kept(callee))
                {
                    effects.runs_kept = true;
                    self.give_stored(state);
                    self.record_given(state, &given);
                    self.clobber(state, at, &mut effects);
                }
                let inert = matches!(callee, Callee::Local(key) if self.model.is_inert(key));
                let unknown = !inert && (hands_on || effects.opaque_call);
                // A helper may give unknown code an object that it made or loaded itself, and
                // return it. Then no argument shows it.
                state.unknown_given |= hands_on
                    && !passes_on
                    && self
                        .model
                        .summary(callee)
                        .is_none_or(|summary| summary.result_kept);
                if unknown {
                    state.unknown_given |= gives_object;
                    self.aliases_changed |= self.unknown_results.insert(result);
                }
                // A helper with a known body may throw a function that it made, and that is
                // recorded for its result. A modeled call throws nothing it was given.
                if unknown || matches!(callee, Callee::Local(_)) {
                    throws.extend(self.captured_by(callee).into_iter().flatten().copied());
                    throws.extend(inputs.iter().copied());
                    throws.push(result);
                    throws_unknown = unknown && state.unknown_given;
                }
                // A function of this file that raises an argument, or a value that it captured,
                // links it in the same way. A summary does not name every value that a helper
                // may raise, and a called value may be any function.
                if state.thrown_unknown
                    && match callee {
                        Callee::Local(key) => !self.model.raises_nothing(key),
                        Callee::Dynamic(_) => true,
                        _ => false,
                    }
                {
                    let captured = self.captured_by(callee).into_iter().flatten();
                    for &value in inputs.iter().chain(captured) {
                        self.link_caught(state, value);
                    }
                }
                if raised_value_holds_handled(self.function.key()) {
                    // A helper that may raise while it handles an exception, also one that
                    // unknown code raised inside it, gives what it raises that exception. That
                    // may be an argument, a part of one, a value it captured or its result.
                    // All of them are linked whenever the helper may do so. A call that can
                    // find such a function in what it is given may run it.
                    let captured = self.captured_by(callee).into_iter().flatten();
                    let mut linked: Vec<ValueId> = inputs.iter().chain(captured).copied().collect();
                    let found = self.reach(linked.iter().copied());
                    let may_link = match callee {
                        Callee::Local(key) => !self.model.safe_in_handler(key),
                        Callee::Dynamic(_) => self.closure_is_safe(inputs[0]) != Some(true),
                        _ => false,
                    } || found
                        .iter()
                        .any(|&value| self.closure_is_safe(value) == Some(false));
                    // While this function handles such an exception, any call may reach it,
                    // also without an argument (`sys.exception()`, `logging.exception`).
                    // Only inside a handler or `finally`: Python forgets the exception after.
                    // Such a call gets the answer of the same call with the caught value as one
                    // more argument: it may put the exception into what it is given, and the
                    // check may be given that. For any later call `caught_kept` is enough, since
                    // a pure rule, the only one that it does not cover, cannot name Python.
                    let handled_here = state.thrown_unknown
                        && self.in_handler.contains(&at.block.index())
                        && !matches!(callee, Callee::Local(key) if self.model.strictly_quiet(key));
                    if may_link || handled_here {
                        if may_link {
                            linked.extend(found);
                        } else {
                            linked.extend(self.reach_but_thrown(&linked).iter());
                        }
                        linked.push(result);
                        for value in linked {
                            self.link_caught(state, value);
                        }
                        // Whatever is raised from now on may be raised from, or while handling,
                        // one of these values, so it is linked like after any such exception.
                        state.thrown_unknown = true;
                    }
                    if handled_here {
                        state.caught_kept = true;
                    }
                }
                let own = match callee {
                    Callee::Local(key) => Some(self.model.own_writes(key)),
                    // A constructor is never named by its key.
                    Callee::Opaque { name, .. } => name
                        .strip_prefix("new ")
                        .map(|name| self.model.constructor_writes(name)),
                    // A closure of this function, also called by another name, makes the
                    // writes of its body, whichever of them the target is. What unknown
                    // code does is not added here.
                    Callee::Dynamic(_) => self.closure_writes(given[0]),
                    Callee::Import { .. } => None,
                };
                // The target of a dynamic call is not one of its arguments.
                let given = match callee {
                    Callee::Dynamic(_) => &given[1..],
                    _ => &given[..],
                };
                if let Some(mut own) = own {
                    // The elements of a spread argument are arguments too, but they are not
                    // among the values here. A write to a parameter may be to any of them.
                    if has_spread(&self.spread_locals, args) {
                        own.others.join(&own.given);
                    }
                    // An applied summary names the writes to its arguments, unless they come
                    // late or the helper handed the argument on.
                    let runs_known = applied.is_some()
                        && self
                            .model
                            .summary(callee)
                            .is_some_and(|summary| !summary.clobbers_escaped);
                    let named = runs_known && !own.later && own.given != WrittenFields::Any;
                    // A write that the summary does not name changes what the helper was
                    // given, or what it captured.
                    if !own.given.is_none() && !named {
                        self.record_given(state, given);
                    }
                    // A closure that the helper only makes has changed nothing yet.
                    if !own.others.is_none() || !own.closures.is_none() && !runs_known {
                        self.record_given(state, given);
                        if let Some(captured) = self.captured_by(callee) {
                            let captured: Vec<ValueId> = captured.iter().copied().collect();
                            self.record_given(state, &captured);
                        }
                        // The object may be one that the helper got itself.
                        if self.strict {
                            state.lost.insert(None);
                        }
                    }
                    if self.strict && !own.closures.is_none() {
                        let written = self.model.summary(callee).into_iter().flat_map(|summary| {
                            summary.writes.iter().filter_map(|(root, _)| root.param())
                        });
                        let written =
                            written.filter_map(|index| given.get(index as usize).copied());
                        for holder in written.chain([result]) {
                            self.aliases_changed |= self.writers.insert(holder);
                        }
                    }
                    self.store_under(&own.all());
                    self.attach_call(state, at, callee, given, result, &own, named);
                    let mut fields = own.others.clone();
                    if !named && !gives_unkept {
                        fields.join(&own.given);
                    }
                    if runs_known {
                        // A closure that the helper makes cannot have run yet.
                        self.write_unnamed(state, at, &fields, false, &mut effects);
                        fields.join(&own.closures);
                    } else {
                        fields.join(&own.closures);
                        self.write_unnamed(state, at, &fields, false, &mut effects);
                    }
                    if own.later {
                        state.written_later.join(&fields);
                        // An object that nobody else knows yet may be stored before the
                        // late write to it.
                        state.stored_given |= gives_unkept
                            && !own.given.is_none()
                            && given.iter().any(|&input| self.is_stored(input, None));
                    }
                }
                if let Some(older) = older {
                    excused = Some(
                        self.follow_result(state, callee, &older, &inputs, has_target, result),
                    );
                }
                Some(result)
            }
            Instr::IsNullish { .. } => {
                let result = self.interner.intern(fresh);
                self.facts += usize::from(self.origins.not_caller.insert(result));
                Some(result)
            }
            Instr::Await { src, .. } => {
                effects.suspends = true;
                self.give_stored(state);
                self.clobber(state, at, &mut effects);
                let source = self.operand(state, src);
                let result = self.interner.intern(fresh);
                self.record_row(result, source);
                let sources = self.origins.awaited.entry(result).or_default();
                let new = sources.insert(source);
                self.facts += usize::from(new);
                self.aliases_changed |= new;
                throws.extend([source, result]);
                throws_unknown = self.may_run_unknown(state, source);
                if raised_value_holds_handled(self.function.key())
                    && state.thrown_unknown
                    && self.in_handler.contains(&at.block.index())
                {
                    // Like a call, it may raise whatever it can reach.
                    let mut linked = vec![source];
                    linked.extend(self.reach_but_thrown(&linked).iter());
                    for value in linked {
                        self.link_caught(state, value);
                    }
                    state.caught_kept = true;
                }
                // The excuse belongs to the call. A change after it counts, also before this.
                excused = self.excuses(state, source).cloned();
                if self.protected.contains(&source) || self.key_bases.contains_key(&source) {
                    self.protect([result]);
                }
                // A result that may be a caller object follows its source by itself.
                escape_result = self.is_held(state, source);
                Some(result)
            }
            Instr::FieldRead { obj, field, .. } => {
                let base = self.operand(state, obj);
                if !self.is_caught(base) {
                    match self.key_reads.get(&at) {
                        Some(&call) if self.strict => {
                            let new = self.key_bases.entry(base).or_default().insert(call);
                            self.aliases_changed |= new;
                        }
                        _ => self.protect([base]),
                    }
                }
                Some(self.project(state, obj, field))
            }
            Instr::FieldWrite { obj, field, val } => {
                let base = self.operand(state, obj);
                let stored = self.operand(state, val);
                if self.stores.insert(at, (base, stored)) != Some((base, stored)) {
                    self.kept_walks.borrow_mut().below.clear();
                }
                if self.strict && !self.is_first_fill(state, at, base) {
                    self.record_written(state, &[base]);
                    if !self.last_writes.contains(&at) {
                        self.protect([base]);
                    }
                }
                // Other code may find what is stored into an object that it may know, and
                // change it from the next call on.
                if self.strict
                    && (self.may_be_unnamed(base)
                        || self.is_from_outside(base)
                        || self.changed(state, base, false, false).1)
                {
                    state.stored_out.insert(stored);
                }
                self.heap_write(state, base, field, at, &mut effects);
                self.follow_store(state, base, Some(field), &[stored]);
                self.hold_field(base, field, stored);
                self.record_store(state, at, (base, Some(field.clone()), stored));
                let (to, put) = self.stored_at.entry(at).or_default();
                let new = usize::from(to.insert(base)) + usize::from(put.insert(stored));
                self.facts += new;
                self.aliases_changed |= new > 0;
                let under = WrittenFields::Named(BTreeSet::from([field.clone()]));
                self.attach(base, &under, &[stored]);
                self.keep(state, &[stored]);
                if state.open.iter().any(|&of| self.may_hold_for(of, base)) {
                    let open = self.handed_out(&[stored], Some(&BTreeSet::new()));
                    self.open(state, open);
                }
                // Whatever is put into an unknown object may be found by any later call.
                if self.may_be_unnamed(base) {
                    self.give_away(state, &[stored]);
                }
                state.unknown_given |= self.stores_outside(base, &[stored]);
                // A caught value counts as given away already, so this is noted apart.
                if !self.is_unkept(state, base) {
                    state.caught_kept |= self.reaches_caught(state, [stored]);
                }
                // Other code still has such an object and finds the value in it.
                if self.is_from_outside(base) {
                    self.give_into(state, base, stored, &mut effects.escaped);
                }
                self.escape_stored(state, stored, &mut effects.escaped);
                None
            }
            Instr::Alloc { kind, .. } => {
                let inputs: Vec<ValueId> = match kind {
                    AllocKind::Object => Vec::new(),
                    AllocKind::Array(elements) => elements
                        .iter()
                        .map(|element| self.operand(state, element))
                        .collect(),
                    AllocKind::Closure { captures, .. } => captures
                        .iter()
                        .map(|local| state.env[local.index()])
                        .collect(),
                };
                self.keep(state, &inputs);
                for &input in &inputs {
                    if matches!(kind, AllocKind::Closure { .. }) {
                        self.escape_captured(state, input, &mut effects.escaped);
                    } else {
                        self.escape_stored(state, input, &mut effects.escaped);
                    }
                }
                if let AllocKind::Closure { func, .. } = kind {
                    if self.model.uses_objects(func) {
                        self.protect(inputs.iter().copied());
                    }
                    // Other code may run it at any time, unless only this function runs it.
                    // Each call of it here makes its writes, by its name or by a copy.
                    if !instr
                        .dst()
                        .is_some_and(|dst| is_only_run_here(self.function, dst))
                    {
                        let own = self.model.own_writes(func);
                        state.written_later.join(&own.all());
                        self.store_under(&own.all());
                    }
                    let captured = self.captured.entry(func.clone()).or_default();
                    for &input in &inputs {
                        self.aliases_changed |= captured.insert(input);
                    }
                    // The body may return what it captured, or put it into any other object.
                    state.closure_lost |= self.reaches_closure(state, &inputs);
                    self.share(state, &inputs);
                }
                let result = self.interner.intern(fresh);
                self.put(state, at, result, inputs.iter().copied());
                self.facts += usize::from(self.origins.not_caller.insert(result));
                Some(result)
            }
            Instr::Unsupported {
                dst,
                reason,
                operands,
            } => {
                let inputs: Vec<ValueId> = operands
                    .iter()
                    .map(|operand| self.operand(state, operand))
                    .collect();
                // The loop's own steps run only the collection's iterator, and a
                // computed read or callee lookup only a getter. They are assumed not to
                // change the other caller objects, not even those that were given away
                // before. The call of the callee is its own instruction with the full rule.
                let own_only = matches!(
                    reason,
                    UnsupportedReason::Iteration
                        | UnsupportedReason::ComputedRead
                        | UnsupportedReason::ComputedCallee
                );
                let computed = *reason == UnsupportedReason::ComputedWrite;
                // An array pattern and a spread also run only the iterator or the getters of
                // what they read, as a loop does. What they take out leads back to it, so a
                // change of an element counts for the object that it came from.
                let takes_out = own_only
                    || *reason == UnsupportedReason::SpreadArgument
                    || *reason == UnsupportedReason::Destructuring && dst.is_some();
                match reason {
                    UnsupportedReason::Iteration
                    | UnsupportedReason::Operator
                    | UnsupportedReason::CapturedRead => {}
                    UnsupportedReason::ComputedRead
                    | UnsupportedReason::ComputedCallee
                    | UnsupportedReason::ComputedWrite => self.protect(inputs.first().copied()),
                    // Only the type of what was caught is asked.
                    UnsupportedReason::ExceptionHandling => {}
                    // `e instanceof X` and `"x" in e` only read what was caught. A subscript
                    // looks the same here, so its result leads back to what was caught, and
                    // counts when a check or a write is about it.
                    UnsupportedReason::Expression
                        if inputs.len() == 2
                            && inputs.iter().any(|&input| self.is_caught(input)) =>
                    {
                        for &input in &inputs {
                            if !self.is_caught(input) {
                                if !self.is_plain_name(input) {
                                    self.protect([input]);
                                }
                            } else if self.strict && dst.is_some() {
                                let result = self.interner.intern(fresh.clone());
                                let new = self.elements.entry(result).or_default().insert(input);
                                self.facts += usize::from(new);
                                self.aliases_changed |= new;
                            }
                        }
                    }
                    _ => self.protect(inputs.iter().copied()),
                }
                if self.strict
                    && takes_out
                    && dst.is_some()
                    && let Some(&first) = inputs.first()
                {
                    excused = self.excuses(state, first).cloned();
                    let element = self.interner.intern(fresh.clone());
                    // The second operand of a spread is what is copied into the first.
                    let from = if own_only { &inputs[..1] } else { &inputs[..] };
                    for &of in from {
                        let new = self.elements.entry(element).or_default().insert(of);
                        self.facts += usize::from(new);
                        self.aliases_changed |= new;
                    }
                }
                let target = inputs
                    .first()
                    .copied()
                    .filter(|&target| computed && !self.is_unkept(state, target));
                if computed {
                    self.keep(state, &inputs[inputs.len().min(1)..]);
                } else if !own_only && *reason != UnsupportedReason::Operator {
                    self.keep(state, &inputs);
                }
                for &input in &inputs {
                    if own_only {
                        self.give(state, input);
                        self.escape_only(state, input, &mut effects.escaped);
                    } else if computed {
                        if self.is_from_outside(inputs[0]) {
                            self.give_into(state, inputs[0], input, &mut effects.escaped);
                        }
                        self.escape_stored(state, input, &mut effects.escaped);
                    } else {
                        self.escape(state, input, &mut effects.escaped);
                    }
                }
                // A captured read with no operands reads a declared binding:
                // it runs no code and writes no state, so nothing is
                // clobbered. Its result is still fresh and escaped below.
                if !(*reason == UnsupportedReason::CapturedRead && operands.is_empty()) {
                    let caller_given = state.caller_given && !own_only;
                    effects.clobbered = self.clobber_given(state, at, caller_given);
                    if !own_only {
                        self.write_pending(state, at, &mut effects);
                    }
                }
                if computed && let Some(&first) = inputs.first() {
                    self.record_written(state, &[first]);
                }
                if let Some(target) = target {
                    let made_here = self.is_made_here(target, |_| true);
                    self.write_unnamed(state, at, &WrittenFields::Any, made_here, &mut effects);
                }
                // Such a construct may be a call, as `new` is.
                if !own_only && *reason != UnsupportedReason::Operator {
                    if let Some((&first, rest)) = inputs.split_first() {
                        self.follow_store(state, first, None, rest);
                    }
                    state.closure_kept |= self.reaches_closure(state, &inputs);
                    state.caught_kept |= self.reaches_caught(state, inputs.iter().copied());
                    self.hand_on(state, &inputs);
                    self.give_away(state, &inputs);
                    self.share(state, &inputs);
                    if !takes_out {
                        self.record_given(state, &inputs);
                    }
                }
                if own_only {
                    // The iterator or getter may be one that unknown code made.
                    throws.extend(inputs.iter().copied());
                    throws_unknown = inputs.iter().any(|&input| {
                        if *reason == UnsupportedReason::Iteration {
                            self.may_run_unknown(state, input)
                        } else {
                            self.may_throw_unknown(state, input)
                        }
                    });
                } else if *reason == UnsupportedReason::Operator {
                    // It may run a `toString` that unknown code stored in an operand. Most
                    // operators are lowered without operands, so nothing is known there.
                    throws_unknown = if inputs.is_empty() {
                        state.unknown_given
                    } else {
                        inputs
                            .iter()
                            .any(|&input| self.may_run_unknown(state, input))
                    };
                } else if !matches!(
                    reason,
                    UnsupportedReason::CapturedRead | UnsupportedReason::ExceptionHandling
                ) {
                    state.unknown_given |= inputs.iter().any(|input| {
                        !matches!(self.interner.values[input.index()], ValueKey::Const(_))
                    });
                    throws.extend(inputs.iter().copied());
                    throws_unknown = state.unknown_given;
                    if dst.is_some() {
                        let result = self.interner.intern(fresh.clone());
                        self.aliases_changed |= self.unknown_results.insert(result);
                        throws.push(result);
                    }
                }
                // An element that is taken out may be the same object again for unknown code.
                if own_only && let (Some(_), Some(&first)) = (dst, inputs.first()) {
                    let element = self.interner.intern(fresh.clone());
                    let known = self.made_of.entry(first).or_default();
                    self.aliases_changed |= known.insert(element);
                }
                // A computed write or a spread into an object puts the other operands
                // into the first. Any other construct also gives all its operands to other
                // code right here, so it need not be known as a store later. A pattern that
                // writes into an object, as `[b.item] = [p]`, is not lowered today and has no
                // proof. Whoever lowers it has to put the value there.
                if let Some((&first, rest)) = inputs.split_first()
                    && *reason != UnsupportedReason::Operator
                {
                    if computed {
                        self.put(state, at, first, rest.iter().copied());
                    } else {
                        self.hold(first, rest.iter().copied());
                    }
                    if !own_only {
                        self.attach(first, &WrittenFields::Any, rest);
                    }
                }
                match dst {
                    Some(dst) => {
                        let result = self.interner.intern(fresh);
                        // The value of `o[k] = v` that nothing reads is no object of
                        // anybody. Else it could be one of the caller that holds `k`.
                        let unread = computed && is_only_called(self.function, *dst);
                        // The value that a handler gets. The match against a type has the
                        // same reason, but an operand.
                        if *reason == UnsupportedReason::ExceptionHandling && inputs.is_empty() {
                            let from = self.caught_from.entry(result).or_default();
                            let known = from.len();
                            from.extend(&state.thrown);
                            let new = from.len() - known;
                            self.facts += new;
                            self.aliases_changed |= new > 0;
                            if state.thrown_unknown {
                                state.caught_unknown.insert(result);
                            }
                        }
                        // The result may be an object of the caller. As a store into it, the
                        // operands would be found in every read from one of those.
                        if *reason != UnsupportedReason::Operator {
                            if computed {
                                self.put(state, at, result, inputs.iter().copied());
                            } else {
                                self.hold(result, inputs.iter().copied());
                            }
                        }
                        // The operands keep the full rule, but a primitive
                        // result is no object, so not one of the caller's.
                        if *reason == UnsupportedReason::Operator || unread {
                            self.facts += usize::from(self.origins.not_caller.insert(result));
                        }
                        if !unread {
                            self.give(state, result);
                        }
                        self.mark_escaped(state, result, &mut effects.escaped);
                        if !own_only && *reason != UnsupportedReason::Operator {
                            self.hand_on(state, &[result]);
                        }
                        // Like the result of an unknown call. A captured read runs no code.
                        if !own_only
                            && !matches!(
                                reason,
                                UnsupportedReason::Operator | UnsupportedReason::CapturedRead
                            )
                        {
                            self.give_away(state, &[result]);
                        }
                        Some(result)
                    }
                    None => None,
                }
            }
        };
        if let (Some(dst), Some(value)) = (instr.dst(), def) {
            if split {
                // Input escapes and clobbers precede either outcome. Never
                // let a preceding loop iteration supply the temporary.
                state.env[dst.index()] = self.interner.intern(ValueKey::Undef(dst));
                unwind = Some(Self::failure_state(state, columns));
            }
            if escape_result {
                // What an `await` returns is given if its source is, see [`Run::sources`].
                if !matches!(instr, Instr::Await { .. }) {
                    self.give(state, value);
                }
                self.mark_escaped(state, value, &mut effects.escaped);
            }
            // A value defined again here is new, and so is all that was read from it. A merged
            // value that held the old one was recorded itself.
            if self.interner.ids.get(&ValueKey::Def(at)) == Some(&value) {
                self.forget_change(state, value);
                self.renew(state, value, instr);
                if let Some(excused) = excused.filter(|excused| !excused.is_empty()) {
                    state.excused.insert(value, excused);
                }
            }
            state.env[dst.index()] = value;
            // A closure that exists already may read what the name gets only now.
            if self.captured_locals.contains(&dst) {
                self.keep(state, &[value]);
                self.share(state, &[value]);
            }
            effects.def = Some(value);
        } else if split && unwind.is_none() {
            // A result-less unsupported construct fails after its input
            // escapes and clobber, like a call.
            unwind = Some(Self::failure_state(state, columns));
        }
        if let Some(failed) = &mut unwind {
            failed.thrown.extend(throws);
            failed.thrown_unknown |= throws_unknown;
        }
        (effects, unwind)
    }

    /// Whether `local` is the slot for a thrown value. No name in a source starts with `#`.
    fn is_exception(&self, local: LocalId) -> bool {
        matches!(
            &self.function.locals()[local.index()],
            LocalName::Source(name) if name == "#exception"
        )
    }

    /// Records which inputs of a call the policy or a helper of this file makes a check, a
    /// write or a field access about. The first `skip` inputs are no arguments.
    fn protect_inputs(&mut self, callee: &Callee, inputs: &[ValueId], skip: usize) {
        if !self.strict {
            return;
        }
        let mut found: Vec<ValueId> = inputs[skip..]
            .iter()
            .enumerate()
            .filter(|&(index, _)| self.model.checks_argument(callee, index))
            .map(|(_, &input)| input)
            .collect();
        if is_changing_method(callee)
            || matches!(callee, Callee::Local(key) if self.model.uses_objects(key))
        {
            found.extend(inputs);
            found.extend(self.captured_by(callee).into_iter().flatten());
        }
        if matches!(callee, Callee::Local(_) | Callee::Dynamic(_)) {
            let readers = self.readers(inputs);
            if !readers.is_empty() {
                found.extend(inputs);
                for reader in &readers {
                    found.extend(self.captured.get(reader).into_iter().flatten());
                }
            }
        }
        self.protect(found);
    }

    /// The closures of this file among `inputs` that may read or check an object. Code of the
    /// file that is given one, or is one, may run it on the other inputs.
    fn readers(&self, inputs: &[ValueId]) -> BTreeSet<SemanticKey> {
        self.reach(inputs.iter().copied())
            .iter()
            .filter_map(|&found| self.closure_body(found))
            .filter(|body| self.model.uses_objects(body))
            .cloned()
            .collect()
    }

    /// Whether code of this file may write a field of what the call is given.
    fn may_write_inputs(&self, callee: &Callee) -> bool {
        match callee {
            Callee::Local(key) => !self.model.own_writes(key).is_none(),
            // Another file, known only by its summary.
            Callee::Import { .. } => self.model.summary(callee).is_some(),
            _ => is_changing_method(callee),
        }
    }

    /// Whether the call only runs code of this file that is known to change nothing and to
    /// give nothing to other code.
    fn changes_nothing(&self, callee: &Callee, inputs: &[ValueId]) -> bool {
        match callee {
            Callee::Dynamic(_) => {
                let mut bodies = self.alternatives(inputs[0]).into_iter().filter(|of| {
                    !self.phi_inputs.contains_key(of) && !self.origins.awaited.contains_key(of)
                });
                bodies.all(|of| {
                    self.closure_body(of)
                        .is_some_and(|f| self.model.is_inert(f))
                })
            }
            // What it returns may be what it was given, see [`Run::handed_back`].
            Callee::Local(key) => {
                self.model.is_inert(key)
                    || self.model.gives_no_closure(key) && self.model.own_writes(key).is_none()
            }
            _ => false,
        }
    }

    /// Records where the result of a call may come from, and finds its excused marks.
    fn follow_result(
        &mut self,
        state: &State,
        callee: &Callee,
        older: &BTreeSet<ValueId>,
        inputs: &[ValueId],
        has_target: bool,
        result: ValueId,
    ) -> BTreeSet<ValueId> {
        if self.model.returns_row(callee) {
            self.protect([result]);
            return BTreeSet::new();
        }
        let is_object = |value: &ValueId, run: &Self| {
            !matches!(run.interner.values[value.index()], ValueKey::Const(_))
        };
        let inputs: Vec<ValueId> = inputs
            .iter()
            .copied()
            .filter(|value| is_object(value, self))
            .collect();
        let captured: Vec<ValueId> = self
            .captured_by(callee)
            .into_iter()
            .flatten()
            .copied()
            .filter(|value| is_object(value, self))
            .collect();
        let summary = self.model.summary(callee);
        let is_helper = matches!(callee, Callee::Local(_)) || summary.is_some();
        if self.model.returns_checked(callee) {
            let known = self.handed_back.entry(result).or_default();
            for &of in &inputs {
                let new = known.insert(of);
                self.facts += usize::from(new);
                self.aliases_changed |= new;
            }
            for of in self.second_names(&inputs) {
                let new = self.origins.returned.insert(of);
                self.facts += usize::from(new);
                self.aliases_changed |= new;
            }
        }
        // Inside a helper any of its inputs may be the receiver.
        let (receivers, args) = if is_helper {
            if !summary.is_some_and(|summary| !summary.is_unknown() && summary.fresh_result) {
                let known = self.handed_back.entry(result).or_default();
                for &of in inputs.iter().chain(&captured) {
                    let new = known.insert(of);
                    self.facts += usize::from(new);
                    self.aliases_changed |= new;
                }
            }
            let all: Vec<ValueId> = inputs.iter().chain(&captured).copied().collect();
            (all, inputs)
        } else if has_target && !inputs.is_empty() {
            (vec![inputs[0]], inputs[1..].to_vec())
        } else {
            (Vec::new(), inputs)
        };
        for &receiver in &receivers {
            let dealt = self.dealt.entry(receiver).or_default();
            self.aliases_changed |= dealt.made.insert(result);
            for &arg in args.iter().filter(|&&arg| arg != receiver) {
                self.aliases_changed |= dealt.given.insert(arg);
            }
        }
        self.excuse(state, callee, older, &receivers, &args, result)
    }

    /// Applies a known summary at a call whose inputs are `args` (no
    /// receiver or dynamic target). Returns whether the result escapes, or
    /// `None` when the call must be treated as opaque: an Unknown summary,
    /// a write or escape through a field root, or a proven-asynchronous
    /// helper with any write or escape (its body may continue after the
    /// caller resumes).
    fn apply_summary(
        &mut self,
        state: &mut State,
        at: InstrRef,
        summary: &BehaviorSummary,
        args: &[ValueId],
        effects: &mut InstrValues,
    ) -> Option<bool> {
        if summary.is_unknown() {
            return None;
        }
        let param = |root: &Root| match root {
            Root::Param(index) => Some(*index as usize),
            Root::Field(..) | Root::Const(_) | Root::Literal(_) => None,
        };
        let asynchronous = summary.awaits || summary.runs_to_completion == Some(false);
        if asynchronous && (!summary.writes.is_empty() || !summary.escapes.is_empty()) {
            return None;
        }
        if summary.writes.iter().any(|(root, _)| param(root).is_none())
            || summary.escapes.iter().any(|root| param(root).is_none())
        {
            return None;
        }
        for (root, field) in &summary.writes {
            // A missing argument is undefined; writing to it throws.
            let Some(base) = param(root).and_then(|index| args.get(index)).copied() else {
                continue;
            };
            self.heap_write(state, base, field, at, effects);
        }
        for root in &summary.escapes {
            if let Some(value) = param(root).and_then(|index| args.get(index)).copied() {
                self.escape(state, value, &mut effects.escaped);
            }
        }
        // The helper may have put any of these arguments into one that it wrote to.
        let at_root = |root: &Root| param(root).and_then(|index| args.get(index)).copied();
        let stored: Vec<ValueId> = summary.escapes.iter().filter_map(at_root).collect();
        for (root, field) in &summary.writes {
            if let Some(holder) = at_root(root) {
                let under = WrittenFields::Named(BTreeSet::from([field.clone()]));
                self.attach(holder, &under, &stored);
                state.unknown_given |= self.stores_outside(holder, &stored);
                self.hold_under(state, at, holder, &under, &stored);
            }
        }
        if summary.clobbers_escaped {
            self.clobber(state, at, effects);
        }
        Some(!summary.fresh_result)
    }

    /// The state a failed instruction hands to its handler: the whole state
    /// for a completion, or only the handler's live locals for a region.
    fn failure_state(state: &State, columns: Option<&[LocalId]>) -> State {
        match columns {
            None => state.clone(),
            Some(live) => State {
                env: live.iter().map(|id| state.env[id.index()]).collect(),
                mem: state.mem.clone(),
                escaped: state.escaped.clone(),
                caller_given: state.caller_given,
                given_closures: state.given_closures.clone(),
                made_closures: state.made_closures.clone(),
                given_away: state.given_away.clone(),
                given: state.given.clone(),
                stores: state.stores.clone(),
                closure_kept: state.closure_kept,
                shared: state.shared.clone(),
                closure_lost: state.closure_lost,
                open: state.open.clone(),
                open_inputs: state.open_inputs.clone(),
                thrown: state.thrown.clone(),
                unknown_given: state.unknown_given,
                thrown_unknown: state.thrown_unknown,
                caught_unknown: state.caught_unknown.clone(),
                caught_kept: state.caught_kept,
                checked_after_caught: state.checked_after_caught,
                written_later: state.written_later.clone(),
                stored_given: state.stored_given,
                kept: state.kept.clone(),
                written: state.written.clone(),
                passed: state.passed.clone(),
                asked: state.asked.clone(),
                excused: state.excused.clone(),
                lost: state.lost.clone(),
                stored_out: state.stored_out.clone(),
                renewed: state.renewed.clone(),
                loaded: state.loaded.clone(),
            },
        }
    }
}

/// The common epoch, or `joined` when they differ. An input equal to `joined` comes from
/// this join itself (a loop) and doesn't count as disagreement.
fn agree(epochs: impl Iterator<Item = Epoch>, joined: Epoch) -> Epoch {
    let distinct: BTreeSet<Epoch> = epochs.filter(|epoch| *epoch != joined).collect();
    match (distinct.len(), distinct.first()) {
        (1, Some(only)) => *only,
        (0, _) => Epoch::Entry,
        _ => joined,
    }
}

/// `local` and every local that it is assigned to, directly or through another one.
pub(crate) fn copies(function: &FunctionIr, local: LocalId) -> BTreeSet<LocalId> {
    let mut found = BTreeSet::from([local]);
    loop {
        let before = found.len();
        for instr in function.blocks().iter().flat_map(|block| block.instrs()) {
            if let Instr::Assign {
                dst,
                src: Operand::Local(src),
            } = instr
                && found.contains(src)
            {
                found.insert(*dst);
            }
        }
        if found.len() == before {
            return found;
        }
    }
}

/// The locals that hold a spread argument, as in `f(...xs)`. It may stand for any number of
/// arguments, so nothing in such a call can be bound by its position. With two operands the
/// same reason stands for a copy into an object, as in `{ ...xs }`.
pub(crate) fn spread_locals(function: &FunctionIr) -> BTreeSet<LocalId> {
    function
        .blocks()
        .iter()
        .flat_map(|block| block.instrs())
        .filter_map(|instr| match instr {
            Instr::Unsupported {
                dst,
                reason: UnsupportedReason::SpreadArgument,
                operands,
            } if operands.len() == 1 => *dst,
            _ => None,
        })
        .collect()
}

/// Whether one of `args` is in `spread`, the [`spread_locals`] of the calling function.
pub(crate) fn has_spread(spread: &BTreeSet<LocalId>, args: &[Operand]) -> bool {
    args.iter()
        .any(|arg| matches!(arg, Operand::Local(local) if spread.contains(local)))
}

/// Whether the closure in `local` is used only by calls that name its function. Such a call
/// reads no local, so every read of the closure or of a copy is another use.
pub(crate) fn is_only_called(function: &FunctionIr, local: LocalId) -> bool {
    let names = copies(function, local);
    function.blocks().iter().all(|block| {
        let is_used = |reads: Vec<LocalId>| reads.iter().any(|read| names.contains(read));
        !is_used(cfg::terminator_reads(block.terminator()))
            && block.instrs().iter().all(|instr| {
                matches!(instr, Instr::Assign { .. }) || !is_used(cfg::instr_reads(instr))
            })
    })
}

/// [`is_only_called`], but a call may also name the closure by a copy of `local`, as a
/// language without named local functions does. Such a call makes the writes of the
/// closure, see [`Run::closure_writes`]. The closure is still run only here, as long as
/// no argument of such a call is the closure again.
pub(crate) fn is_only_run_here(function: &FunctionIr, local: LocalId) -> bool {
    let names = copies(function, local);
    let is_used = |reads: Vec<LocalId>| reads.iter().any(|read| names.contains(read));
    function.blocks().iter().all(|block| {
        !is_used(cfg::terminator_reads(block.terminator()))
            && block.instrs().iter().all(|instr| match instr {
                Instr::Assign { .. } => true,
                Instr::Call {
                    callee: Callee::Dynamic(Operand::Local(target)),
                    args,
                    ..
                } if names.contains(target) => {
                    let args = args.iter().filter_map(|arg| match arg {
                        Operand::Local(local) => Some(*local),
                        _ => None,
                    });
                    !is_used(args.collect())
                }
                _ => !is_used(cfg::instr_reads(instr)),
            })
    })
}

/// Every block that can reach itself.
fn repeated_blocks(function: &FunctionIr, cfg: &Cfg) -> BTreeSet<BlockId> {
    let next = |block: BlockId| function.blocks()[block.index()].terminator().successors();
    let reach = |from: BlockId, back: bool| {
        let mut seen = BTreeSet::new();
        let mut pending = vec![from];
        while let Some(block) = pending.pop() {
            if seen.insert(block) {
                if back {
                    pending.extend(cfg.preds(block));
                } else {
                    pending.extend(next(block));
                }
            }
        }
        seen
    };
    let mut found = BTreeSet::new();
    for &from in cfg.rpo() {
        for to in next(from) {
            // Every cycle has an edge that does not go forward in this order.
            if cfg.position(to) <= cfg.position(from) {
                let behind = reach(from, true);
                found.extend(reach(to, false).intersection(&behind).copied());
            }
        }
    }
    found
}

/// The field writes after which no check, no write of the policy and no helper can run any
/// more, as in `ctx.body = row` at the end of a handler. Such a write says nothing about what
/// an earlier load returned. In a loop the next round follows. A terminator that is not known
/// may lead anywhere, and the end of a helper leads to its caller. With a closure that may use
/// an object, every call and every `await` may run it.
fn last_writes(function: &FunctionIr, model: &dyn CallModel) -> BTreeSet<InstrRef> {
    let blocks = function.blocks();
    let has_closure = blocks.iter().flat_map(|block| block.instrs()).any(|instr| {
        matches!(instr, Instr::Alloc { kind: AllocKind::Closure { func, .. }, .. }
            if model.uses_objects(func))
    });
    let asks = |instr: &Instr| match instr {
        Instr::Call { callee, .. } => {
            has_closure
                || matches!(callee, Callee::Local(_) | Callee::Dynamic(_))
                || model.may_ask(callee)
        }
        Instr::Await { .. } => has_closure,
        // A write with a spread argument is decided too.
        Instr::Unsupported { reason, .. } => {
            has_closure && *reason != UnsupportedReason::CapturedRead
                || *reason == UnsupportedReason::SpreadArgument
        }
        _ => false,
    };
    let is_followed = model.is_followed();
    let ends_open = |block: BlockId| match blocks[block.index()].terminator() {
        Terminator::Unknown(_) => true,
        Terminator::Return(_) | Terminator::Throw(_) => is_followed,
        _ => false,
    };
    // Blocks at whose start such a call may still follow, until nothing is new.
    let mut before: BTreeSet<BlockId> = function
        .block_ids()
        .filter(|&block| ends_open(block) || blocks[block.index()].instrs().iter().any(asks))
        .collect();
    let leads_on = |block: BlockId, before: &BTreeSet<BlockId>| {
        let mut next = blocks[block.index()].terminator().successors().into_iter();
        next.any(|next| before.contains(&next))
    };
    loop {
        let known = before.len();
        for block in function.block_ids() {
            if leads_on(block, &before) {
                before.insert(block);
            }
        }
        if before.len() == known {
            break;
        }
    }
    let mut found = BTreeSet::new();
    for block in function.block_ids() {
        if ends_open(block) || leads_on(block, &before) {
            continue;
        }
        for (index, instr) in blocks[block.index()].instrs().iter().enumerate().rev() {
            if asks(instr) {
                break;
            }
            if matches!(instr, Instr::FieldWrite { .. }) {
                found.insert(InstrRef {
                    block,
                    index: index as u32,
                });
            }
        }
    }
    found
}

/// Field read -> the unknown call that its value is an argument of, if the value is used for
/// nothing else: not by another call, not as a receiver, not kept, checked, written or
/// captured. A copy and a further field read are followed. A call that the policy or a
/// summary describes is no unknown call.
///
/// A test whether there is a value, as in `if (!id)`, is no use: it says nothing about the
/// object. A read that is only tested, as in `if (!body.name)`, counts for the one call that is
/// given a field of the same local. Without such a call it is a use like any other.
fn key_reads(function: &FunctionIr, model: &dyn CallModel) -> BTreeMap<InstrRef, InstrRef> {
    let mut definitions: BTreeMap<LocalId, u32> = BTreeMap::new();
    let mut uses: BTreeMap<LocalId, Vec<Option<(InstrRef, &Instr)>>> = BTreeMap::new();
    let mut conditions: BTreeSet<LocalId> = BTreeSet::new();
    for (block, body) in function.block_ids().zip(function.blocks()) {
        for (index, instr) in body.instrs().iter().enumerate() {
            let at = InstrRef {
                block,
                index: index as u32,
            };
            if let Some(dst) = instr.dst() {
                *definitions.entry(dst).or_default() += 1;
            }
            for local in instr_reads(instr) {
                uses.entry(local).or_default().push(Some((at, instr)));
            }
        }
        // `if (!id)` only asks whether there is a key.
        let is_test = matches!(body.terminator(), Terminator::Branch { .. });
        for local in terminator_reads(body.terminator()) {
            if is_test {
                conditions.insert(local);
            } else {
                uses.entry(local).or_default().push(None);
            }
        }
    }
    let call_of = |read: LocalId| {
        let mut seen = BTreeSet::new();
        let mut pending = vec![read];
        let mut found = None;
        while let Some(local) = pending.pop() {
            if !seen.insert(local) || definitions.get(&local) != Some(&1) {
                return None;
            }
            for used in uses.get(&local).into_iter().flatten() {
                let (at, instr) = (*used)?;
                match instr {
                    Instr::Assign { dst, .. } | Instr::FieldRead { dst, .. } => pending.push(*dst),
                    Instr::IsNullish { .. } => {}
                    Instr::Call { callee, site, .. } => {
                        let is_argument = match callee {
                            Callee::Import { .. } => true,
                            Callee::Opaque { receiver, .. } => {
                                *receiver != Some(Operand::Local(local))
                            }
                            Callee::Local(_) | Callee::Dynamic(_) => false,
                        };
                        let is_unknown = model.effect(callee, site) == CallEffect::Opaque
                            && model.summary(callee).is_none()
                            && !model.returns_row(callee);
                        if !is_argument || !is_unknown || found.is_some_and(|call| call != at) {
                            return None;
                        }
                        found = Some(at);
                    }
                    _ => return None,
                }
            }
        }
        Some(found)
    };
    let mut keys = BTreeMap::new();
    let mut tested = Vec::new();
    let mut calls: BTreeMap<&Operand, BTreeSet<InstrRef>> = BTreeMap::new();
    for (block, body) in function.block_ids().zip(function.blocks()) {
        for (index, instr) in body.instrs().iter().enumerate() {
            let Instr::FieldRead { dst, obj, .. } = instr else {
                continue;
            };
            let at = InstrRef {
                block,
                index: index as u32,
            };
            match call_of(*dst) {
                Some(Some(call)) => {
                    keys.insert(at, call);
                    calls.entry(obj).or_default().insert(call);
                }
                Some(None) if conditions.contains(dst) => tested.push((at, obj)),
                _ => {}
            }
        }
    }
    for (at, read) in tested {
        if let Some(calls) = calls.get(&read)
            && calls.len() == 1
        {
            keys.extend(calls.first().map(|&call| (at, call)));
        }
    }
    keys
}

/// The locals that some closure of `function` captures.
fn captured_locals(function: &FunctionIr) -> BTreeSet<LocalId> {
    let instrs = function.blocks().iter().flat_map(|block| block.instrs());
    instrs
        .filter_map(|instr| match instr {
            Instr::Alloc {
                kind: AllocKind::Closure { captures, .. },
                ..
            } => Some(captures.iter().copied()),
            _ => None,
        })
        .flatten()
        .collect()
}

/// `name#k` / `%t#k` labels for every reachable definition: `k` counts definitions of the
/// same source name (temporaries share one count) in RPO block order, then instruction
/// order. A parameter is its name's definition 0.
fn def_labels(function: &FunctionIr, cfg: &Cfg) -> BTreeMap<InstrRef, String> {
    let mut counts: BTreeMap<Option<&str>, u32> = BTreeMap::new();
    for param in function.params() {
        if let Some(LocalName::Source(name)) = function.local_name(*param) {
            *counts.entry(Some(name.as_str())).or_default() += 1;
        }
    }
    let mut labels = BTreeMap::new();
    for block in cfg.rpo() {
        for (index, instr) in function.blocks()[block.index()].instrs().iter().enumerate() {
            let Some(dst) = instr.dst() else { continue };
            let name = match function.local_name(dst) {
                Some(LocalName::Source(name)) => Some(name.as_str()),
                _ => None,
            };
            let count = counts.entry(name).or_default();
            let label = format!("{}#{}", name.unwrap_or("%t"), *count);
            *count += 1;
            labels.insert(
                InstrRef {
                    block: *block,
                    index: u32::try_from(index).unwrap_or(u32::MAX),
                },
                label,
            );
        }
    }
    labels
}

fn local_label(function: &FunctionIr, local: LocalId) -> &str {
    match function.local_name(local) {
        Some(LocalName::Source(name)) => name,
        _ => "%t",
    }
}

fn field_label(field: &Field) -> String {
    veryn_core::ir::FieldText(field.as_str()).to_string()
}

/// Display labels for every value. Blocks are named by RPO position (`b3`), never by id.
fn value_labels(
    function: &FunctionIr,
    cfg: &Cfg,
    values: &[ValueKey],
    defs: &BTreeMap<InstrRef, String>,
) -> Vec<String> {
    let block = |id: BlockId| match cfg.position(id) {
        Some(position) => format!("b{position}"),
        None => "b?".to_owned(),
    };
    let epoch = |epoch: &Epoch| match epoch {
        Epoch::Entry => "0".to_owned(),
        Epoch::Write(at) => format!("{}.{}", block(at.block), at.index),
        Epoch::Join(id) => block(*id),
    };
    let mut labels: Vec<String> = Vec::with_capacity(values.len());
    for key in values {
        let label = match key {
            ValueKey::Param(index) => function.params().get(*index as usize).map_or_else(
                || "?#0".to_owned(),
                |local| format!("{}#0", local_label(function, *local)),
            ),
            ValueKey::Undef(local) => format!("undef({})", local_label(function, *local)),
            ValueKey::Const(value) => veryn_core::ir::ConstText(value).to_string(),
            ValueKey::This => "this".to_owned(),
            ValueKey::Def(at) => defs.get(at).cloned().unwrap_or_else(|| "?".to_owned()),
            ValueKey::Phi(id, local) => {
                format!("phi({})@{}", local_label(function, *local), block(*id))
            }
            ValueKey::Proj {
                base,
                field,
                epoch: e,
            } => format!(
                "{}.{}@{}",
                labels.get(base.index()).map_or("?", String::as_str),
                field_label(field),
                epoch(e)
            ),
        };
        labels.push(label);
    }
    labels
}

/// See [`CHANGING_METHODS`].
fn is_changing_method(callee: &Callee) -> bool {
    matches!(callee, Callee::Opaque { name, .. }
        if CHANGING_METHODS.contains(&name.rsplit('.').next().unwrap_or(name)))
}
