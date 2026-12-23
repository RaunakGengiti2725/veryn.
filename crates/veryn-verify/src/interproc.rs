//! Behavior summaries for calls to helper functions lowered in the same run.
//!
//! A summary describes what calling a helper does for its caller, in terms
//! of the caller's own argument values:
//! - facts the helper establishes on every normal exit (an all-path meet);
//! - fact templates the helper may establish on some path, which keep the
//!   definite-missing analysis from calling such a path "missing";
//! - the helper's heap effects (writes, escapes, clobbers) and whether its
//!   result is fresh;
//! - coverage: an Unknown summary is applied exactly like an opaque call and
//!   adds its own causes.
//!
//! A summary is only ever applied when calling the name runs the summarized
//! body during the call (see [`callgraph`]); every other call stays opaque.
//!
//! Recursive helpers (a strongly connected component of the call graph) are
//! summarized by a bounded fixpoint; see [`scc`].

pub mod callgraph;
pub(crate) mod lift;
pub mod scc;
pub mod summary;

pub(crate) use summary::summarize_file;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use veryn_core::evidence::UnknownCause;
use veryn_core::fact::{MayEffectMask, PredicateKind};
use veryn_core::id::SemanticKey;
use veryn_core::ir::{Callee, ConstValue, Field};

use crate::perm::Triggers;

/// Bumped whenever the meaning of a summary changes.
pub const SUMMARY_VERSION: u32 = 4;

/// The default bound on full fixpoint iterations per recursive component.
pub const DEFAULT_MAX_SCC_ITERS: u32 = 64;

/// A helper value the caller can name at the call.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Root {
    /// The value of parameter `i` at entry.
    Param(u32),
    /// The entry-epoch projection `base.field` of a nameable value.
    Field(Box<Root>, Field),
    /// A literal value.
    Const(ConstValue),
    /// A policy literal atom.
    Literal(String),
}

impl Root {
    /// The parameter this root depends on, if any.
    pub fn param(&self) -> Option<u32> {
        match self {
            Self::Param(index) => Some(*index),
            Self::Field(base, _) => base.param(),
            Self::Const(_) | Self::Literal(_) => None,
        }
    }
}

/// A fact the helper establishes, in terms of its own parameters.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FactTemplate {
    pub predicate: PredicateKind,
    pub args: Vec<Root>,
}

/// A fact the helper may establish. `None` matches any caller value.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MayTemplate {
    pub predicate: PredicateKind,
    pub args: Vec<Option<Root>>,
}

/// Where an opaque, dynamic, unresolved or Unknown-summary call inside the
/// helper may reach. Over-approximated: a parameter is listed if it, any
/// projection of it, or any value derived from it may flow into such a
/// call, into a nested summarized callee's reaching position, or escapes.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OpaqueReach {
    pub params: BTreeSet<u32>,
    /// Set whenever the helper contains any such call at all.
    pub heap: bool,
    /// Underlying causes, for attribution at the caller.
    pub causes: BTreeSet<UnknownCause>,
}

/// Summary coverage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Coverage {
    Complete,
    Unknown,
    /// Only inside a recursive component's fixpoint: no normal exit of the
    /// helper is reachable under the current iterate, so its establishes
    /// stand for every fact and a call to it does not return normally.
    /// Never published; see [`scc`].
    Vacuous,
}

/// What one helper does for its caller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BehaviorSummary {
    pub key: SemanticKey,
    pub coverage: Coverage,
    /// Causes of an Unknown summary, or inherited from Unknown callees.
    pub unknown_causes: BTreeSet<UnknownCause>,
    /// Facts present on every normal exit. Empty when there is no normal exit.
    pub establishes_on_normal_exit: BTreeMap<FactTemplate, Triggers>,
    /// Facts some path may establish, including ones never delivered.
    pub may_establish: BTreeSet<MayTemplate>,
    pub opaque_reach: OpaqueReach,
    /// Fields of caller-nameable values the helper may write.
    pub writes: BTreeSet<(Root, Field)>,
    /// Caller-nameable values the helper may retain or expose.
    pub escapes: BTreeSet<Root>,
    /// The parameters that an exception leaving the body may carry, whole or in part. In an
    /// asynchronous helper such an exception rejects the promise that the call returns.
    pub throws_params: BTreeSet<u32>,
    /// The parameters that a promise returned by the body may be rejected with.
    pub returns_rejection: BTreeSet<u32>,
    /// The helper may mutate state that is not one of its parameters.
    pub clobbers_escaped: bool,
    /// Every reachable return is a literal or a fresh, unescaped allocation.
    pub fresh_result: bool,
    /// The helper, or a helper it calls, allocates a closure that is not inert, and may
    /// return it, throw it or store it. Not set if the closure is only created and dropped.
    /// Also set when the body is not known. The caller looks for the closure in the result
    /// and in the arguments the helper may have stored it in. The value that a handler
    /// catches is not connected to the helper, so a thrown closure is not found there.
    pub gives_closure: bool,
    /// The result, or an object that can be found through it, may be one that a call in
    /// the helper was given, or that an unknown call returned, and that call may have kept
    /// it. A closure that the caller puts into the result later can then run during any
    /// later call.
    pub result_kept: bool,
    /// On some way out of the helper, also by a throw, a call may have kept a closure that
    /// is not inert, or an object into which such a closure was put.
    pub keeps_closure: bool,
    pub may_effects: MayEffectMask,
    /// Some reachable step can complete abnormally.
    pub may_throw: bool,
    /// The helper has a reachable await, so it is asynchronous.
    pub awaits: bool,
    /// Whether the body runs to completion during the call: `Some(true)`
    /// for a proven synchronous function, `Some(false)` for a proven
    /// asynchronous one, `None` when unknown.
    pub runs_to_completion: Option<bool>,
}

impl BehaviorSummary {
    /// The summary of a helper whose behavior cannot be described.
    pub fn unknown(key: SemanticKey, causes: BTreeSet<UnknownCause>) -> Self {
        Self {
            key,
            coverage: Coverage::Unknown,
            unknown_causes: causes,
            establishes_on_normal_exit: BTreeMap::new(),
            may_establish: BTreeSet::new(),
            opaque_reach: OpaqueReach {
                params: BTreeSet::new(),
                heap: true,
                causes: BTreeSet::new(),
            },
            writes: BTreeSet::new(),
            escapes: BTreeSet::new(),
            // A call with an Unknown summary is opaque and gives away every input.
            throws_params: BTreeSet::new(),
            returns_rejection: BTreeSet::new(),
            clobbers_escaped: true,
            fresh_result: false,
            gives_closure: true,
            result_kept: true,
            keeps_closure: true,
            may_effects: MayEffectMask::OPAQUE_CALL,
            may_throw: true,
            awaits: false,
            runs_to_completion: None,
        }
    }

    /// The parameters that whoever holds the result of a call may get as a rejection. An
    /// exception of a synchronous helper goes to the caller and not into the result.
    pub(crate) fn result_carries(&self) -> impl Iterator<Item = u32> + '_ {
        let thrown = (self.runs_to_completion != Some(true)).then_some(&self.throws_params);
        self.returns_rejection
            .iter()
            .chain(thrown.into_iter().flatten())
            .copied()
    }

    pub fn is_unknown(&self) -> bool {
        self.coverage == Coverage::Unknown
    }

    /// Applied at the call with no effect on caller values.
    pub fn is_effect_free(&self) -> bool {
        !self.is_unknown()
            && self.writes.is_empty()
            && self.escapes.is_empty()
            && !self.clobbers_escaped
            && self.fresh_result
    }
}

/// What `new name(..)` may write by code of this file. A call does not say which class it
/// means, and a class may extend another one, so every constructor of the file counts. So
/// does a function of that name. `this` in a constructor is left out. The same holds for
/// `new Date()`: the body of a module does not say whether the file has its own `Date`.
fn constructor_writes(known: &BTreeMap<SemanticKey, OwnWrites>, name: &str) -> OwnWrites {
    let name = name.rsplit('.').next().unwrap_or(name);
    let mut found = OwnWrites::default();
    for (key, own) in known {
        let last = key.qualified_symbol().rsplit("::").next();
        if last == Some(CONSTRUCTOR) || last == Some(name) {
            found.join(own);
        }
    }
    found
}

/// The last part of the symbol of every constructor of a class.
pub(crate) const CONSTRUCTOR: &str = "constructor";

/// Fields that analyzed code writes to objects which are not named.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum WrittenFields {
    #[default]
    None,
    Named(BTreeSet<Field>),
    Any,
}

impl WrittenFields {
    pub fn is_none(&self) -> bool {
        *self == Self::None
    }

    /// Adds `other` and says whether that changed anything.
    pub(crate) fn join(&mut self, other: &Self) -> bool {
        match (&mut *self, other) {
            (Self::Any, _) | (_, Self::None) => false,
            (Self::Named(known), Self::Named(more)) => {
                let before = known.len();
                known.extend(more.iter().cloned());
                known.len() != before
            }
            (_, more) => {
                *self = more.clone();
                true
            }
        }
    }
}

/// The writes that the body of a function makes itself, also through functions of the file
/// that it calls or makes closures of. A write to an object that the body allocates and
/// that nobody else can know yet is left out. What unknown code does is not included.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnWrites {
    /// Writes to an object that is a parameter.
    pub given: WrittenFields,
    /// Writes to any other object. It may be any object of the caller.
    pub others: WrittenFields,
    /// Writes of closures that the function, or one that it calls, makes and does not call
    /// by name, to any object. A call makes these writes itself only if it may run unknown
    /// code. If the body writes a field, they are in `others`: the closure may be a setter.
    pub closures: WrittenFields,
    /// Whether one of these writes may happen after the call has returned.
    pub later: bool,
    /// Whether one of these writes may store an object, that is more than a constant or the
    /// result of an operator.
    pub stores: bool,
}

impl OwnWrites {
    pub fn unknown() -> Self {
        Self {
            given: WrittenFields::Any,
            others: WrittenFields::Any,
            closures: WrittenFields::Any,
            later: true,
            stores: true,
        }
    }

    pub fn is_none(&self) -> bool {
        self.given.is_none() && self.others.is_none() && self.closures.is_none()
    }

    pub fn all(&self) -> WrittenFields {
        let mut all = self.others.clone();
        all.join(&self.given);
        all.join(&self.closures);
        all
    }

    pub(crate) fn join(&mut self, other: &Self) -> bool {
        let given = self.given.join(&other.given);
        let others = self.others.join(&other.others);
        let closures = self.closures.join(&other.closures);
        let later = other.later && !self.later;
        self.later |= other.later;
        let stores = other.stores && !self.stores;
        self.stores |= other.stores;
        given || others || closures || later || stores
    }
}

/// Summaries that calls of one caller file may use, keyed by the callee
/// exactly as that file's IR names it. Import callees are importer-relative,
/// so one map serves one caller file only.
#[derive(Clone, Debug, Default)]
pub struct Summaries {
    by_callee: BTreeMap<Callee, BehaviorSummary>,
    /// The functions of the file whose bodies only read and allocate; see
    /// [`Summaries::is_inert`].
    inert: BTreeSet<SemanticKey>,
    /// See [`Summaries::gives_no_closure`].
    closure_free: BTreeSet<SemanticKey>,
    /// See [`Summaries::only_passes_on`].
    passes_on: BTreeSet<SemanticKey>,
    /// See [`Summaries::allocates_no_closure`].
    no_own_closure: BTreeSet<SemanticKey>,
    /// See [`Summaries::keeps_captures_in`].
    keeps_captures_in: BTreeSet<SemanticKey>,
    /// See [`Summaries::links_captures_only`].
    links_captures_only: BTreeSet<SemanticKey>,
    /// See [`Summaries::gives_extra`].
    gives_extra: BTreeSet<SemanticKey>,
    /// See [`Summaries::raises_nothing`].
    raises_nothing: BTreeSet<SemanticKey>,
    /// See [`Summaries::strictly_quiet`].
    strictly_quiet: BTreeSet<SemanticKey>,
    /// See [`Summaries::safe_in_handler`].
    safe_in_handler: BTreeSet<SemanticKey>,
    /// See [`Summaries::own_writes`].
    own_writes: BTreeMap<SemanticKey, OwnWrites>,
    /// See [`Summaries::uses_objects`]. Holds the functions that do not.
    uses_no_objects: BTreeSet<SemanticKey>,
    /// See [`Summaries::starts_at_call`].
    starts_at_call: BTreeSet<SemanticKey>,
    /// See [`Summaries::imports_start_at_call`].
    imports_start_at_call: bool,
    /// Whether an analysis with these summaries leaves out every check of a value that may
    /// have been changed before it. See [`Summaries::strict`].
    leaves_out_changed: bool,
    /// The summaries of the same file made that way, if they can differ from these.
    strict: Option<Box<Summaries>>,
    /// See [`Summaries::returns_load`].
    returns_load: BTreeMap<SemanticKey, BTreeSet<String>>,
    /// See [`Summaries::loads`]. Has every function that is known.
    loads: BTreeMap<SemanticKey, bool>,
    /// See [`Summaries::gives_load`]. Clones share it, so the answer is made at most once.
    gives_load: Option<Arc<summary::GivesLoad>>,
}

/// The map used where no helper is ever summarized.
pub static NO_SUMMARIES: Summaries = Summaries {
    by_callee: BTreeMap::new(),
    inert: BTreeSet::new(),
    closure_free: BTreeSet::new(),
    passes_on: BTreeSet::new(),
    no_own_closure: BTreeSet::new(),
    keeps_captures_in: BTreeSet::new(),
    links_captures_only: BTreeSet::new(),
    gives_extra: BTreeSet::new(),
    raises_nothing: BTreeSet::new(),
    strictly_quiet: BTreeSet::new(),
    safe_in_handler: BTreeSet::new(),
    own_writes: BTreeMap::new(),
    uses_no_objects: BTreeSet::new(),
    starts_at_call: BTreeSet::new(),
    // In the IR itself a call runs at the call. Only a check without a frontend uses this map.
    imports_start_at_call: true,
    leaves_out_changed: false,
    strict: None,
    returns_load: BTreeMap::new(),
    loads: BTreeMap::new(),
    gives_load: None,
};

impl Summaries {
    /// These summaries for the second answer of an obligation. The first answer counts
    /// every check. Only if it is a proof, a second one leaves out each check of a value
    /// that may have been changed before it, also in the helpers. Without a proof there
    /// too, the obligation is Unknown.
    pub(crate) fn strict(&self) -> Cow<'_, Summaries> {
        if self.leaves_out_changed {
            return Cow::Borrowed(self);
        }
        if let Some(strict) = &self.strict {
            return Cow::Borrowed(strict);
        }
        let mut strict = self.clone();
        strict.leaves_out_changed = true;
        // Helpers without their own second answer are left out, so a call of one is unknown.
        strict.by_callee.clear();
        Cow::Owned(strict)
    }

    /// See [`Summaries::strict`].
    pub(crate) fn leaves_out_changed(&self) -> bool {
        self.leaves_out_changed
    }

    pub(crate) fn set_leaves_out_changed(&mut self) {
        self.leaves_out_changed = true;
    }

    pub(crate) fn set_strict(&mut self, strict: Summaries) {
        self.strict = Some(Box::new(strict));
    }

    /// Whether running the function can change nothing: its body
    /// only assigns its own locals, reads, and allocates arrays and
    /// empty objects. Any other function, and one that is not known, may change
    /// whatever it can reach.
    pub fn is_inert(&self, key: &SemanticKey) -> bool {
        self.inert.contains(key)
    }

    /// The tables of the rows that the helper returns, if every exit returns what a declared
    /// load gave it or a constant such as `null`. A recursive helper is never listed.
    pub(crate) fn returns_load(&self, key: &SemanticKey) -> Option<&BTreeSet<String>> {
        self.returns_load.get(key)
    }

    /// Whether the function, a helper that it calls or a closure that it makes calls a
    /// declared loader or a SQL sink. A function that is not known may.
    pub(crate) fn loads(&self, key: &SemanticKey) -> bool {
        self.loads.get(key).is_none_or(|loads| *loads)
    }

    /// Whether one of them gives a row that it loaded itself to code other than its caller,
    /// or keeps it. A function that is not known may, and so may a recursive one that loads.
    ///
    /// The answer needs the value numbering of every function of the file that loads, and most
    /// files never ask. So the first question makes it, for the whole file.
    pub(crate) fn gives_load(&self, key: &SemanticKey) -> bool {
        match self.loads.get(key) {
            None => true,
            // Only a function that loads can give a load away.
            Some(false) => false,
            Some(true) => self
                .gives_load
                .as_ref()
                .is_some_and(|gives| gives.contains(key)),
        }
    }

    /// Until `gives_load` is set, no known function gives a load away.
    pub(crate) fn set_loads(&mut self, loads: BTreeMap<SemanticKey, bool>) {
        self.loads = loads;
        self.gives_load = None;
    }

    pub(crate) fn set_gives_load(&mut self, gives_load: summary::GivesLoad) {
        self.gives_load = Some(Arc::new(gives_load));
    }

    pub(crate) fn add_returns_load(&mut self, key: SemanticKey, tables: BTreeSet<String>) {
        self.returns_load.insert(key, tables);
    }

    pub(crate) fn set_inert(&mut self, inert: BTreeSet<SemanticKey>) {
        self.inert = inert;
    }

    /// Whether the body of the function is known and neither it nor a function of the file
    /// that it calls allocates a closure that is not inert or calls code outside the file.
    /// This also covers a helper without a summary. A recursive function is never listed.
    pub fn gives_no_closure(&self, key: &SemanticKey) -> bool {
        self.closure_free.contains(key)
    }

    /// Like [`Summaries::gives_no_closure`], but the function also calls methods of values
    /// or reads captured names. It adds no closure of its own, so what such a call may keep
    /// or return comes from the arguments and from the captured values.
    pub fn only_passes_on(&self, key: &SemanticKey) -> bool {
        self.passes_on.contains(key)
    }

    /// Like [`Summaries::only_passes_on`], but the function may also call imported code. A
    /// closure that such code creates is not followed anywhere.
    pub fn allocates_no_closure(&self, key: &SemanticKey) -> bool {
        self.no_own_closure.contains(key)
    }

    /// Whether whoever runs the function gets none of the objects that it captured: its body
    /// is known, returns, throws and passes on nothing, and writes only primitive values.
    pub fn keeps_captures_in(&self, key: &SemanticKey) -> bool {
        self.keeps_captures_in.contains(key)
    }

    /// Like [`Summaries::keeps_captures_in`], but the body may also put a value that it read
    /// from a name outside into another such value. Whoever can reach that object gets it.
    pub fn links_captures_only(&self, key: &SemanticKey) -> bool {
        self.links_captures_only.contains(key)
    }

    /// Whether the function, or a function of the file that it calls, gives a sink or a loader
    /// an argument that the policy gives no meaning. The callee may keep it.
    pub fn gives_extra(&self, key: &SemanticKey) -> bool {
        self.gives_extra.contains(key)
    }

    /// Whether neither the body of the helper nor a helper of the file that it calls has a
    /// `raise` or an `await`, not even one inside a `try`. Such a helper raises none of its
    /// arguments by itself. What unknown code raises that it calls is not included. This is
    /// also known if the summary is unknown because the helper returns an argument. A call of
    /// a value may run any function of the file, so a helper with one does not count. Nor does
    /// one that makes a closure which may raise. The TypeScript lowering does not show a
    /// `throw` that a `catch` without a name handles, so do not use this to say that a helper
    /// of that language throws nothing.
    pub fn raises_nothing(&self, key: &SemanticKey) -> bool {
        self.raises_nothing.contains(key)
    }

    pub(crate) fn set_raises_nothing(&mut self, raises_nothing: BTreeSet<SemanticKey>) {
        self.raises_nothing = raises_nothing;
    }

    /// Whether nothing in the body of the helper, nor in a helper of the file that it calls,
    /// can raise or run code that the analysis does not see: only `pass`, copies of literals
    /// and locals, jumps, returns of those, and calls of such helpers with literals only.
    /// Absence means no.
    pub fn strictly_quiet(&self, key: &SemanticKey) -> bool {
        self.strictly_quiet.contains(key)
    }

    /// Whether the helper raises nothing while it handles an exception, so that no value it
    /// raises can hold that exception: every step of its handlers and `finally` bodies is one
    /// that [`Summaries::strictly_quiet`] allows, it calls no value, and every helper of the file
    /// that it calls or makes a closure of is such a helper too. In Python a raise while an
    /// exception is handled, also an implicit one such as a failed attribute read, makes the
    /// handled exception part of the new one. Absence means no.
    pub fn safe_in_handler(&self, key: &SemanticKey) -> bool {
        self.safe_in_handler.contains(key)
    }

    pub(crate) fn set_handler_facts(
        &mut self,
        strictly_quiet: BTreeSet<SemanticKey>,
        safe_in_handler: BTreeSet<SemanticKey>,
    ) {
        self.strictly_quiet = strictly_quiet;
        self.safe_in_handler = safe_in_handler;
    }

    /// What the body of the function writes itself. Also known for a function without a
    /// summary, as every closure that reads a captured name is. A function that is not
    /// known may write anything at any time.
    pub fn own_writes(&self, key: &SemanticKey) -> OwnWrites {
        self.own_writes
            .get(key)
            .cloned()
            .unwrap_or_else(OwnWrites::unknown)
    }

    /// Whether the body of the function, or one of the file that it calls or makes a closure
    /// of, may read or write a field or make a check or a write. A function that is not
    /// known may.
    pub fn uses_objects(&self, key: &SemanticKey) -> bool {
        !self.uses_no_objects.contains(key)
    }

    pub(crate) fn set_uses_no_objects(&mut self, functions: BTreeSet<SemanticKey>) {
        self.uses_no_objects = functions;
    }

    /// Whether the body of the function starts to run at the call. The body of an asynchronous
    /// function starts there in TypeScript, but in Python only when its result is awaited. A
    /// function that is not known may start later.
    pub fn starts_at_call(&self, key: &SemanticKey) -> bool {
        self.starts_at_call.contains(key)
    }

    /// Whether the body of every function of another file starts to run at the call. In Python
    /// an imported function may be async, and then it starts when its result is awaited.
    pub fn imports_start_at_call(&self) -> bool {
        self.imports_start_at_call
    }

    /// Also for the second answer, see [`Summaries::strict`].
    pub(crate) fn set_imports_start_at_call(&mut self) {
        if let Some(strict) = &mut self.strict {
            strict.imports_start_at_call = true;
        }
        self.imports_start_at_call = true;
    }

    /// Also for the second answer, see [`Summaries::strict`].
    pub(crate) fn set_starts_at_call(&mut self, functions: BTreeSet<SemanticKey>) {
        if let Some(strict) = &mut self.strict {
            strict.starts_at_call.clone_from(&functions);
        }
        self.starts_at_call = functions;
    }

    /// See [`constructor_writes`].
    pub fn constructor_writes(&self, name: &str) -> OwnWrites {
        constructor_writes(&self.own_writes, name)
    }

    pub(crate) fn set_own_writes(&mut self, own_writes: BTreeMap<SemanticKey, OwnWrites>) {
        self.own_writes = own_writes;
    }

    pub(crate) fn set_gives_extra(&mut self, gives_extra: BTreeSet<SemanticKey>) {
        self.gives_extra = gives_extra;
    }

    pub(crate) fn set_body_facts(
        &mut self,
        no_own_closure: BTreeSet<SemanticKey>,
        keeps_captures_in: BTreeSet<SemanticKey>,
        links_captures_only: BTreeSet<SemanticKey>,
    ) {
        self.no_own_closure = no_own_closure;
        self.keeps_captures_in = keeps_captures_in;
        self.links_captures_only = links_captures_only;
    }

    pub(crate) fn set_closure_free(
        &mut self,
        closure_free: BTreeSet<SemanticKey>,
        passes_on: BTreeSet<SemanticKey>,
    ) {
        self.closure_free = closure_free;
        self.passes_on = passes_on;
    }

    pub fn insert(&mut self, callee: Callee, summary: BehaviorSummary) {
        self.by_callee.insert(callee, summary);
    }

    pub fn get(&self, callee: &Callee) -> Option<&BehaviorSummary> {
        self.by_callee.get(callee)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Callee, &BehaviorSummary)> {
        self.by_callee.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.by_callee.is_empty()
    }
}

/// The summary status of every helper of one source file, keyed by
/// qualified symbol: `Some(true)` for an Unknown summary, `Some(false)` for
/// a usable one, `None` when the function gets no summary. Test support for
/// checking that a case exercises the summary it means to. With
/// `reached_only`, a summary that no call of the file names through
/// `Callee::Local` counts as none.
#[doc(hidden)]
pub fn summary_census(
    path: &veryn_core::id::RepoPath,
    bytes: &[u8],
    policy: &crate::policy::Policy,
    reached_only: bool,
) -> BTreeMap<String, Option<bool>> {
    let Some((functions, summaries, reached)) =
        file_summaries(path, bytes, policy, DEFAULT_MAX_SCC_ITERS)
    else {
        return BTreeMap::new();
    };
    let mut out: BTreeMap<String, Option<bool>> =
        functions.into_iter().map(|name| (name, None)).collect();
    for (callee, summary) in summaries.iter() {
        if let Callee::Local(key) = callee
            && (!reached_only || reached.contains(key))
        {
            out.insert(
                key.qualified_symbol().to_owned(),
                Some(summary.is_unknown()),
            );
        }
    }
    out
}

/// A deterministic text rendering of every summary of one source file,
/// sorted by semantic key, headed by [`SUMMARY_VERSION`]. It names no path
/// outside the file and depends on no worker count or file order.
pub fn summary_rendering(
    path: &veryn_core::id::RepoPath,
    bytes: &[u8],
    policy: &crate::policy::Policy,
    max_scc_iters: u32,
) -> String {
    let mut out = format!("summary_version {SUMMARY_VERSION}\n");
    let Some((_, summaries, _)) = file_summaries(path, bytes, policy, max_scc_iters) else {
        out.push_str("unlowered\n");
        return out;
    };
    let mut rows: Vec<&BehaviorSummary> = summaries.iter().map(|(_, s)| s).collect();
    rows.sort_by(|a, b| a.key.cmp(&b.key));
    for summary in rows {
        out.push_str(&format!("{summary:?}\n"));
    }
    out
}

/// Function names, summaries and `Callee::Local` call targets of one file.
type FileSummaries = (Vec<String>, Summaries, BTreeSet<SemanticKey>);

fn file_summaries(
    path: &veryn_core::id::RepoPath,
    bytes: &[u8],
    policy: &crate::policy::Policy,
    max_scc_iters: u32,
) -> Option<FileSummaries> {
    use veryn_lang::universal::Grammar;
    let ts = path.as_str().ends_with(".ts") || path.as_str().ends_with(".js");
    let called = |functions: &[&veryn_core::ir::FunctionIr]| -> BTreeSet<SemanticKey> {
        let mut out = BTreeSet::new();
        for function in functions {
            for block in function.blocks() {
                for instr in block.instrs() {
                    if let veryn_core::ir::Instr::Call {
                        callee: Callee::Local(key),
                        ..
                    } = instr
                    {
                        out.insert(key.clone());
                    }
                }
            }
        }
        out
    };
    Some(if ts {
        let model = crate::perm::transfer::CallModel::new(policy);
        let files = [(path, bytes)];
        let Some(Ok(lowered)) =
            veryn_lang::ts::lower::batch(&files, |call| crate::bind::classify(&model, call))
                .into_iter()
                .next()
        else {
            return None;
        };
        let functions: Vec<_> = lowered.module.functions().iter().collect();
        let names = functions
            .iter()
            .map(|f| f.key().qualified_symbol().to_owned())
            .collect();
        (
            names,
            summary::summarize(&functions, &lowered.declared_async, policy, max_scc_iters),
            called(&functions),
        )
    } else {
        let Ok(lowered) = veryn_lang::shared::lower::lower(Grammar::Python, path, bytes) else {
            return None;
        };
        let input = crate::bind::input::BindingInput::from_shared(&lowered, bytes);
        let names = input
            .functions
            .values()
            .filter_map(|f| f.ir)
            .map(|f| f.key().qualified_symbol().to_owned())
            .collect();
        let irs: Vec<_> = input.functions.values().filter_map(|f| f.ir).collect();
        (
            names,
            summarize_file(
                &input,
                &summary::shared_declared_async(&lowered.bodies),
                policy,
                max_scc_iters,
            ),
            called(&irs),
        )
    })
}
