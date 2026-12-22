//! Compile one supplied IR sink. Sink discovery, SQL parsing and source
//! mapping belong to callers. Only the stable binding participates in identity.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use veryn_core::evidence::{CheckerIdError, EvidenceItemError, Location, UnknownCause};
use veryn_core::fact::PredicateKind;
use veryn_core::id::{ContentDigest, SiteKey};
use veryn_core::ir::{
    AllocKind, BlockId, Callee, ConstValue, Field, FunctionIr, Instr, InstrRef, LocalId, LocalName,
    OpaqueReason, Operand, Point, Terminator, UnsupportedReason,
};
use veryn_core::task::{
    Obligation, RecordError, Requirement, ResolvedClass, StableRequirement, TaskState,
    VerificationTask,
};

use super::transfer::{CallClass, CallModel, killed, value_at};
use super::{
    Argument::{Const, Value},
    FactKey, OriginKey, State, Triggers, beside, dm, given, must, straight, verdict,
};
use crate::budget::Limits;
use crate::interproc::summary::{root_of, template};
use crate::interproc::{FactTemplate, NO_SUMMARIES, Root, Summaries};
use crate::policy::{EntryTarget, Loader, ParamRole, Policy, PolicyRule, RowReturn, SqlSink};
use crate::vn::{ValueId, ValueKey, ValueNumbering};

pub type Locations = BTreeMap<Point, Location>;

/// Diagnostic metadata only. The flag means a spread can shift the key.
pub(crate) type LoaderSpreads<'a> = BTreeMap<SiteKey, (&'a Loader, bool)>;

/// Only frontend calls have syntax provenance. For real SQL calls the
/// params argument is an array, not the synthetic IR's preselected key.
#[derive(Clone, Copy)]
pub(crate) struct IndexedCall<'a> {
    pub loader_spreads: &'a LoaderSpreads<'a>,
    pub array: Option<InstrRef>,
    /// The statement joins tables the policy declares `reference`. A proof
    /// then also carries the declared-reference assumption.
    pub joins_reference: bool,
    /// The entry's `principal_id`, only if the statement returns nothing but rows of a
    /// table with a declared owner, limited by its owner column to the bound value. Whether
    /// that value is the id is decided here.
    pub owner: Option<&'a ParamRole>,
}

/// In the synthetic SQL case the caller supplies the already selected
/// placeholder value as a call argument, with its original stable binding.
#[derive(Clone, Debug)]
pub enum Resource {
    Argument {
        index: u32,
        field: Option<String>,
    },
    SqlKey {
        index: u32,
        table: String,
        column: String,
        /// Alternate identifiers require the exact value even for a field read.
        alternate: bool,
        placeholder: u32,
    },
}

impl Resource {
    pub(crate) fn binding(&self) -> String {
        match self {
            Self::Argument { index, field: None } => format!("arg-role:arg:{index}"),
            Self::Argument {
                index,
                field: Some(name),
            } => format!("arg-role:arg:{index}.{name}"),
            Self::SqlKey {
                table,
                column,
                placeholder,
                ..
            } => format!("sql-key:{table}.{column}<-${placeholder}"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Sink {
    pub at: InstrRef,
    pub site: SiteKey,
    pub action: String,
    pub principal: ParamRole,
    pub resource: Resource,
    /// The sink runs SQL that calls a function or casts to a type outside the
    /// built-in lists, or an UPDATE that assigns a key column of its table. A
    /// guard on the key covers neither that code nor the new key, so the sink
    /// is never proven.
    pub opaque_sql: bool,
}

impl Sink {
    pub fn obligation(&self, function: &FunctionIr) -> Obligation {
        Obligation {
            slice_root: function.key().clone(),
            site: self.site.clone(),
            stable_requirement: StableRequirement {
                pred: PredicateKind::Allowed,
                action: self.action.clone(),
                principal_role: self.principal.to_string(),
                resource_binding: self.resource.binding(),
            },
        }
    }
}

/// Malformed descriptors and missing external source coordinates are
/// integration errors. Semantic uncertainty is represented in the task.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("descriptor does not identify a call or unsupported spread in this function")]
    InvalidSink,
    #[error("missing or invalid source coordinate for indexed site")]
    InvalidCoordinate,
    #[error("missing source location for {0:?}")]
    MissingLocation(Point),
    #[error("missing or ambiguous guard origin")]
    InvalidOrigin,
    #[error(transparent)]
    Checker(#[from] CheckerIdError),
    #[error(transparent)]
    Evidence(#[from] EvidenceItemError),
    #[error(transparent)]
    Record(#[from] RecordError),
}

#[derive(Debug)]
pub struct Evaluation {
    pub task: VerificationTask,
    /// Raw membership before context and control-flow checks.
    pub must_proved: bool,
    pub dm: Option<dm::Outcome>,
}

/// Shared by MUST membership, the DM path solver and explanation selection.
pub(super) struct Goal<'a> {
    pub principal: ValueId,
    pub resource: ValueId,
    pub candidates: BTreeSet<ValueId>,
    pub action: &'a str,
    pub read: (InstrRef, Option<LocalId>),
}

impl Goal<'_> {
    pub fn covered(&self, fact: &FactKey) -> Option<ValueId> {
        self.covered_with(fact, std::convert::identity)
    }

    /// DM can select a guard's incoming arguments. The required principal
    /// always denotes the original entry value, even after reassignment.
    pub fn covered_with(
        &self,
        fact: &FactKey,
        select: impl Fn(ValueId) -> ValueId,
    ) -> Option<ValueId> {
        match fact.args.as_slice() {
            [Value(p), Const(a), Value(r)]
                if fact.predicate == PredicateKind::Allowed
                    && select(*p) == self.principal
                    && a == self.action =>
            {
                Some(select(*r))
            }
            _ => None,
        }
    }

    pub fn matches(&self, fact: &FactKey) -> bool {
        self.covered(fact)
            .is_some_and(|id| self.candidates.contains(&id))
    }

    pub fn values(&self) -> impl Iterator<Item = ValueId> + '_ {
        std::iter::once(self.principal).chain(self.candidates.iter().copied())
    }
}

/// Reject unsupported computations even behind copies or joins. A named
/// field of a returned row is a normal projection. An indexed read from a
/// call result (f()[0]) cannot be bound as a SQL key.
fn supported_key(
    function: &FunctionIr,
    calls: &CallModel<'_>,
    vn: &ValueNumbering,
    key: ValueId,
) -> bool {
    let mut pending = vec![(key, None)];
    let mut seen = BTreeSet::new();
    while let Some((id, field)) = pending.pop() {
        if !seen.insert((id, field)) {
            continue;
        }
        match vn.value_key(id) {
            Some(ValueKey::Param(_) | ValueKey::Const(_) | ValueKey::This) => {}
            Some(ValueKey::Proj { base, field, .. }) => pending.push((*base, Some(field))),
            Some(ValueKey::Phi(block, _)) => {
                let Some(phi) = vn
                    .block(*block)
                    .and_then(|b| b.phis.iter().find(|p| p.value == id))
                else {
                    return false;
                };
                pending.extend(phi.inputs.iter().map(|input| (input.value, field)));
            }
            Some(ValueKey::Def(at)) => match &function.blocks()[at.block.index()].instrs()
                [at.index as usize]
            {
                Instr::Await { src, .. } => {
                    let Some(input) = value_at(vn, Point::Instr(*at), src) else {
                        return false;
                    };
                    pending.push((input, field));
                }
                Instr::Call { callee, .. } => match field {
                    Some(name) if veryn_lang::ts::is_numeric_field(name.as_str()) => return false,
                    None if matches!(
                        calls.classify(callee),
                        CallClass::Opaque | CallClass::Summary(_)
                    ) =>
                    {
                        return false;
                    }
                    _ => {}
                },
                Instr::Alloc { .. } if field.is_some() => {}
                _ => return false,
            },
            _ => return false,
        }
    }
    true
}

impl Resource {
    /// Even without a usable principal or policy context, diagnose an
    /// independently unbindable element. Never evaluate a permission here.
    pub(crate) fn diagnose_array(
        &self,
        function: &FunctionIr,
        policy: &Policy,
        call: InstrRef,
        array: InstrRef,
    ) -> Result<(), UnknownCause> {
        let calls = CallModel::new(policy);
        let vn = crate::vn::number(function, &calls, crate::vn::Limits::default())
            .map_err(|_| UnknownCause::BudgetExceeded)?;
        if vn.instr(call).is_some()
            && self
                .select(function, &calls, &vn, call, Some(array))
                .is_none()
        {
            return Err(UnknownCause::UnboundResource);
        }
        Ok(())
    }

    fn select(
        &self,
        function: &FunctionIr,
        calls: &CallModel<'_>,
        vn: &ValueNumbering,
        call: InstrRef,
        array: Option<InstrRef>,
    ) -> Option<(ValueId, InstrRef, Option<LocalId>)> {
        let instr = function
            .block(call.block)?
            .instrs()
            .get(call.index as usize)?;
        let Instr::Call { args, .. } = instr else {
            return None;
        };
        let index = match *self {
            Resource::Argument { index, .. } | Resource::SqlKey { index, .. } => index,
        };
        let arg = args.get(index as usize)?;
        let (at, operand) = match (self, array) {
            (Resource::SqlKey { placeholder, .. }, Some(at)) => {
                let Instr::Alloc {
                    kind: AllocKind::Array(elements),
                    ..
                } = function.block(at.block)?.instrs().get(at.index as usize)?
                else {
                    return None;
                };
                // Check the actual reaching definition, even across blocks.
                if value_at(vn, Point::Instr(call), arg)? != vn.instr(at)?.def? {
                    return None;
                }
                (
                    at,
                    elements.get(usize::try_from(placeholder.checked_sub(1)?).ok()?)?,
                )
            }
            _ => (call, arg),
        };
        let value = value_at(vn, Point::Instr(at), operand)?;
        if matches!(self, Resource::SqlKey { .. }) && !supported_key(function, calls, vn, value) {
            return None;
        }
        let local = match operand {
            Operand::Local(id) => Some(*id),
            _ => None,
        };
        Some((value, at, local))
    }
}

/// Objects of which a check may be a correct one, each with what the analysis
/// does not know about it.
type Unsure = BTreeMap<ValueId, BTreeSet<UnknownCause>>;

/// The key that a statement binds: the table, and the column if it is the key column that
/// every rule names for the table. An alternate or a parent key names no row of the table
/// that a check of a row could cover, only a check of the bound value itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BoundKey {
    table: String,
    column: Option<String>,
}

impl BoundKey {
    fn new(policy: &Policy, resource: &Resource) -> Option<Self> {
        let Resource::SqlKey {
            table,
            column,
            alternate,
            ..
        } = resource
        else {
            return None;
        };
        let own = super::loader::key(policy, table).is_some_and(|(name, _)| name == column);
        Some(Self {
            table: table.clone(),
            column: (own && !alternate).then(|| column.clone()),
        })
    }
}

/// The goal of the sink, and the objects that would be candidates if it were
/// known which call loaded them and which fields a helper wrote.
fn bind<'a>(
    cx: &Context<'a>,
    calls: &CallModel<'_>,
    analysis: &must::Analysis,
    state: &State,
    array: Option<InstrRef>,
    // In the second question, the key that the statement binds, if the sink is one.
    second: Option<Option<&BoundKey>>,
) -> Option<(Goal<'a>, Unsure)> {
    let sink = cx.sink;
    let vn = &analysis.values;
    let principal = vn.entry_path(&sink.principal)?;
    let (value, at, local) = sink
        .resource
        .select(cx.function, calls, vn, sink.at, array)?;
    let mut origins = Origins {
        function: cx.function,
        vn,
        calls,
        sink: sink.at,
        policy: cx.policy,
        before: Before::default(),
    };
    if second.is_some() {
        origins.before = origins.before(vec![(sink.at.block, sink.at.index as usize)]);
    }
    let mut candidates = BTreeSet::new();
    let mut unsure = Unsure::new();
    let mut admit = |id, key: &Field| match origins.standing(id, key) {
        Standing::Row if second.is_some_and(|bound| !origins.is_row_of(id, key, bound)) => {}
        Standing::Row => {
            candidates.insert(id);
        }
        Standing::Unsure(causes) => {
            unsure.insert(id, causes);
        }
        Standing::Built => {}
    };
    let resource = match &sink.resource {
        Resource::Argument {
            field: Some(field), ..
        } => {
            let field = Field::new(field);
            admit(value, &field);
            *analysis.projections.get(&sink.at)?.get(&(value, field))?
        }
        Resource::SqlKey {
            column,
            alternate: false,
            ..
        } => {
            if let Some(ValueKey::Proj { base, field, .. }) = vn.value_key(value)
                && field.as_str() == column
                && analysis
                    .projections
                    .get(&sink.at)
                    .and_then(|known| known.get(&(*base, field.clone())))
                    == Some(&value)
            {
                admit(*base, field);
            }
            value
        }
        _ => value,
    };
    let mut partners = BTreeSet::new();
    for fact in state.facts.keys() {
        if fact.predicate == PredicateKind::Equal
            && let [Value(a), Value(b)] = fact.args.as_slice()
        {
            if *a == resource {
                partners.insert(*b);
            }
            if *b == resource {
                partners.insert(*a);
            }
        }
    }
    // A row whose entry key projection is MUST-equal to the SQL key is a
    // resource candidate, as the key's own base is above, provided nothing
    // between the row's definition and the sink can change that row's key (see
    // `Origins::key_is_stable`). One step only:
    // no second hop over Equal and no Argument resources.
    if let Resource::SqlKey { column, .. } = &sink.resource {
        for &partner in &partners {
            if let Some(ValueKey::Proj {
                base,
                field,
                epoch: crate::vn::Epoch::Entry,
            }) = vn.value_key(partner)
                && field.as_str() == column
                && origins.key_is_stable(*base, field)
            {
                admit(*base, field);
            }
        }
    }
    // Without a field and without a key column, nothing says whether the value is an id or
    // an object, so it counts as an object. The key column of a loaded row is an id, but
    // another column can hold an object that a client once sent.
    let stored = |id| match vn.value_key(id) {
        // Only as loaded: after a write the column holds what the function put there.
        Some(ValueKey::Proj {
            base,
            field,
            epoch: crate::vn::Epoch::Entry,
        }) => origins.loaded(id) || origins.is_loaded_key(*base, field),
        _ => origins.loaded(id),
    };
    let whole = matches!(sink.resource, Resource::Argument { field: None, .. });
    // An equal value is the same object or the same key, so it is asked too.
    candidates.extend(
        std::iter::once(resource)
            .chain(partners)
            .filter(|&id| match second {
                None => true,
                Some(Some(bound)) => origins.is_key_of(id, bound),
                Some(None) => !whole || stored(id),
            }),
    );
    let goal = Goal {
        read: (at, local),
        principal,
        resource,
        candidates,
        action: &sink.action,
    };
    Some((goal, unsure))
}

/// Whether the policy says what the argument at `index` of the SQL sink is.
fn is_sql_arg(rule: &SqlSink, index: u32) -> bool {
    index == rule.sql_arg
        || Some(index) == rule.params_arg
        || rule.params_from_arg.is_some_and(|from| index >= from)
}

fn is_index(field: &Field) -> bool {
    !field.as_str().is_empty() && field.as_str().bytes().all(|b| b.is_ascii_digit())
}

/// What a check of an object says about the stored row with its key.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Standing {
    /// The object stands for its key.
    Row,
    /// It may stand for its key. The causes say what is not known.
    Unsure(BTreeSet<UnknownCause>),
    /// The function itself put other content there.
    Built,
}

/// Who put other content in an object that the walk of [`Origins::standing`]
/// reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Builder {
    /// The function itself.
    Function,
    /// A helper, whose summary does not name the fields that it wrote.
    Helper,
    /// A call of an undeclared name that received more than one value. It may
    /// have mixed them, or it may have loaded a row with them.
    Global,
}

/// How the backward walk of [`Origins::standing`] reached a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Role {
    /// It may be the checked object itself.
    Row,
    /// A function of the language may have made the checked object of it, as
    /// `Object.fromEntries` does.
    Source,
    /// A method of it returned such a source, as `map` does. An array there
    /// is as good as the source itself.
    SourceReceiver,
    /// It was put in a container that may hold the checked object, at a depth
    /// that is not known. It may be the object or a container on the way.
    Stored,
    /// It may hold the checked object. Its own fields say nothing about it.
    Holder,
}

/// What a call may return, as far as its arguments matter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Returns {
    /// A row of its own.
    New,
    /// A new object of a helper whose body is known.
    Built,
    /// One of the arguments, or a part of one.
    Argument,
    /// The same, for a function of the language, such as a copy. It may also
    /// mix its arguments.
    Global,
    /// Whatever the unknown body returns. What it does with its arguments is
    /// not modeled.
    Unknown,
}

/// The tables of the rows that `id` can be, if it is what a declared load returned: the result of a declared loader, a row of
/// a `SELECT` through a declared SQL sink, or the result of a helper that returns nothing
/// else. An `await` and a second name change nothing, and every input of a merge must be
/// one. Anything else is not known to be a stored row: a parameter, a request body, parsed
/// text, the result of any other call, an object of the function or a field of a row,
/// which may hold what a client once sent. A row that the function may have changed
/// anywhere does not count either.
pub(crate) fn loaded_tables(
    function: &FunctionIr,
    policy: &Policy,
    vn: &ValueNumbering,
    calls: &CallModel<'_>,
    id: ValueId,
) -> Option<BTreeSet<String>> {
    let ends = vn.cfg().rpo().iter();
    let ends = ends.map(|&b| (b, function.blocks()[b.index()].instrs().len()));
    let mut origins = Origins {
        function,
        vn,
        calls,
        policy,
        before: Before::default(),
        // Not read by this walk.
        sink: InstrRef {
            block: function.entry(),
            index: 0,
        },
    };
    origins.before = origins.before(ends.collect());
    // The caller sees only the result. So a row that the helper also stored somewhere, or
    // that it returns in a way that `trace` does not follow, is no row for the caller.
    let kept = !origins.is_null(id) && !origins.only_here(id);
    origins.tables(id).filter(|_| !kept)
}

/// Whether the body gives a row that it loaded itself, or got from a helper that loads, to
/// other code, changes it, or keeps it anywhere but in its own names and its result. What it
/// gives to a check or to a helper that only reads does not count. `calls` knows which
/// helpers load.
pub(crate) fn gives_own_load(
    function: &FunctionIr,
    policy: &Policy,
    vn: &ValueNumbering,
    calls: &CallModel<'_>,
) -> bool {
    let mut origins = Origins {
        function,
        vn,
        calls,
        policy,
        before: Before::default(),
        // Not read by this walk.
        sink: InstrRef {
            block: function.entry(),
            index: 0,
        },
    };
    let blocks = vn.cfg().rpo();
    let ends = blocks
        .iter()
        .map(|&block| (block, function.blocks()[block.index()].instrs().len()));
    origins.before = origins.before(ends.collect());
    let loads = |&(at, _): &(InstrRef, bool)| match origins.instr(at) {
        Instr::Call { callee, .. } => match (origins.loader_row(callee), callee) {
            (Some(_), _) => true,
            (None, Callee::Local(key)) => calls.loads(key),
            _ => matches!(calls.classify(callee), CallClass::Sink(_)),
        },
        _ => false,
    };
    // A row that the body changed may be the object that another load returns too.
    let changed = &origins.before.changed;
    if origins.before.given.iter().any(loads)
        || changed
            .iter()
            .any(|&id| origins.trace(id).from.iter().any(loads))
    {
        return true;
    }
    blocks.iter().any(|&block| {
        let body = &function.blocks()[block.index()];
        // An exception takes the row to whoever catches it. What follows a construct that
        // is not known is not known either.
        let ends = match body.terminator() {
            Terminator::Throw(value) => value_at(vn, Point::Terminator(block), value)
                .is_none_or(|id| origins.trace(id).from.iter().any(loads)),
            Terminator::Unknown(_) => true,
            _ => false,
        };
        ends || (0u32..)
            .zip(body.instrs())
            .any(|(index, instr)| match instr {
                // An argument that the policy does not name may be an object that gets the row.
                Instr::Call { callee, args, .. } => {
                    let at = InstrRef { block, index };
                    !matches!(callee, Callee::Local(_))
                        && loads(&(at, false))
                        && !origins.is_origin(at, callee, args)
                }
                Instr::Unsupported { reason, .. } => matches!(
                    reason,
                    UnsupportedReason::ControlFlow
                        | UnsupportedReason::DynamicCode
                        | UnsupportedReason::Generator
                ),
                _ => false,
            })
    })
}

/// What the instructions on the ways to the statement did with the rows and other objects
/// that the function got from its calls.
#[derive(Default)]
struct Before {
    /// The objects of which a field may have changed. Only [`Origins::tables`] and what it
    /// calls read it.
    changed: BTreeSet<ValueId>,
    /// The results of [`Origins::is_origin`] calls that other code may have a name for, and
    /// with `true` those of which only an object in a field was given away.
    given: BTreeSet<(InstrRef, bool)>,
    /// A helper ran, or a closure was made, that gives a row which it loaded itself to other
    /// code, see [`Summaries::gives_load`]. No value of this function shows that.
    hidden_load: bool,
}

/// The calls that a value comes from, see [`Origins::trace`].
struct Trace {
    /// Each call, with whether the value was read out of a field of its row.
    from: BTreeSet<(InstrRef, bool)>,
    /// Whether the value is nothing else than the results in `from`.
    only: bool,
}

/// Where the values of one function come from.
struct Origins<'a> {
    policy: &'a Policy,
    before: Before,
    function: &'a FunctionIr,
    vn: &'a ValueNumbering,
    calls: &'a CallModel<'a>,
    sink: InstrRef,
}

impl Origins<'_> {
    fn instr(&self, at: InstrRef) -> &Instr {
        &self.function.blocks()[at.block.index()].instrs()[at.index as usize]
    }

    fn values(&self, at: InstrRef, operands: &[Operand]) -> Vec<ValueId> {
        operands
            .iter()
            .filter_map(|operand| value_at(self.vn, Point::Instr(at), operand))
            .collect()
    }

    /// The instruction that defines `id`.
    fn def(&self, id: ValueId) -> Option<(InstrRef, &Instr)> {
        match self.vn.value_key(id) {
            Some(ValueKey::Def(at)) => Some((*at, self.instr(*at))),
            _ => None,
        }
    }

    fn is_alloc(&self, id: ValueId) -> bool {
        matches!(self.def(id), Some((_, Instr::Alloc { .. })))
    }

    fn returns(&self, at: InstrRef, callee: &Callee) -> Returns {
        match self.calls.classify(callee) {
            CallClass::Loader(_) => Returns::New,
            CallClass::Guard(_) => Returns::Argument,
            CallClass::Summary(summary) if summary.is_unknown() => Returns::Unknown,
            CallClass::Summary(summary) if summary.fresh_result => Returns::Built,
            CallClass::Summary(_) => Returns::Argument,
            _ if self.is_global(at, callee) => Returns::Global,
            _ => Returns::Unknown,
        }
    }

    /// Whether the callee is a helper whose result is not its own object. Its
    /// summary does not say whether that is an argument or what another call
    /// returned, so the result is no better known than that of an unknown body.
    fn hands_result_on(&self, callee: &Callee) -> bool {
        matches!(self.calls.classify(callee), CallClass::Summary(summary) if !summary.fresh_result)
    }

    /// Whether the callee is a name that nothing in the file declares, or a
    /// method of one. The shape decides: the written name is only for display.
    fn is_global(&self, at: InstrRef, callee: &Callee) -> bool {
        let Callee::Opaque {
            reason, receiver, ..
        } = callee
        else {
            return false;
        };
        match (reason, receiver) {
            (OpaqueReason::UnresolvedGlobal, None) => true,
            (OpaqueReason::MethodOnValue, Some(receiver)) => {
                value_at(self.vn, Point::Instr(at), receiver).is_some_and(|id| {
                    matches!(self.def(id), Some((_, Instr::Unsupported {
                        reason: UnsupportedReason::Expression,
                        operands,
                        ..
                    })) if operands.is_empty())
                })
            }
            _ => false,
        }
    }

    fn loaded(&self, id: ValueId) -> bool {
        self.tables(id).is_some()
    }

    /// Whether a check of the object `id` answers for the row that `key` of it names.
    fn is_row_of(&self, id: ValueId, key: &Field, bound: Option<&BoundKey>) -> bool {
        self.tables(id).is_some_and(|tables| {
            bound.is_none_or(|bound| {
                bound.column.as_deref() == Some(key.as_str())
                    && tables.iter().all(|table| *table == bound.table)
            })
        })
    }

    /// Whether a check of the value `start` answers for the row with this key: it is a
    /// constant, a parameter or a part of one as it came, or the key column of a loaded
    /// row of the same table. In a merge every input has to be one.
    /// For an alternate or a parent key only the first two count: the policy does not say
    /// which column of which table holds the same value.
    fn is_key_of(&self, start: ValueId, bound: &BoundKey) -> bool {
        let mut seen = BTreeSet::new();
        let mut pending = vec![start];
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(value) = self.written(id) {
                pending.push(value);
                continue;
            }
            match self.vn.value_key(id) {
                Some(ValueKey::Param(_) | ValueKey::Const(_)) => {}
                Some(ValueKey::Phi(..)) => {
                    let inputs = self.phi_inputs(id);
                    if inputs.is_empty() {
                        return false;
                    }
                    pending.extend(inputs.into_iter().map(|(id, _)| id));
                }
                Some(ValueKey::Proj {
                    base,
                    field,
                    epoch: crate::vn::Epoch::Entry,
                }) if self.is_row_of(*base, field, Some(bound)) || self.is_given(*base) => {}
                _ => return false,
            }
        }
        true
    }

    /// Whether `id` is a parameter or a part of one, as the caller passed it.
    fn is_given(&self, mut id: ValueId) -> bool {
        while let Some(ValueKey::Proj {
            base,
            epoch: crate::vn::Epoch::Entry,
            ..
        }) = self.vn.value_key(id)
        {
            id = *base;
        }
        matches!(self.vn.value_key(id), Some(ValueKey::Param(_)))
    }

    /// Whether the call was given nothing but the arguments that `named` selects and
    /// constants. Anything else may be an object that the call puts the row into, so that
    /// other code can change the row through it. A spread hides what was given.
    fn only_named(&self, at: InstrRef, args: &[Operand], named: impl Fn(u32) -> bool) -> bool {
        let constant = |arg: &Operand| {
            let value = value_at(self.vn, Point::Instr(at), arg);
            matches!(
                value.and_then(|id| self.vn.value_key(id)),
                Some(ValueKey::Const(_))
            )
        };
        !crate::vn::has_spread(&crate::vn::spread_locals(self.function), args)
            && (0u32..).zip(args).all(|(i, arg)| named(i) || constant(arg))
    }

    /// The row of the declared loader that `callee` is, also of one that the policy of
    /// this language does not bind.
    fn loader_row(&self, callee: &Callee) -> Option<&RowReturn> {
        match self.calls.classify(callee) {
            CallClass::Loader(rule) => Some(&rule.returns_row),
            CallClass::Opaque => self.policy.row_table(callee),
            _ => None,
        }
    }

    /// See [`loaded_tables`].
    fn tables(&self, id: ValueId) -> Option<BTreeSet<String>> {
        let mut tables = BTreeSet::new();
        let mut seen = BTreeSet::new();
        // Each value with whether it is a promise or a result that `rows` and an index
        // may still take a row out of.
        let mut pending = vec![(id, false)];
        while let Some((id, part)) = pending.pop() {
            if !seen.insert((id, part)) {
                continue;
            }
            if self.before.changed.contains(&id) {
                return None;
            }
            match self.vn.value_key(id) {
                Some(ValueKey::Phi(..)) => {
                    let inputs = self.phi_inputs(id);
                    if inputs.is_empty() {
                        return None;
                    }
                    pending.extend(inputs.into_iter().map(|(id, _)| (id, part)));
                }
                // It has no fields, so no check of it supports a write by one.
                Some(ValueKey::Const(ConstValue::Null | ConstValue::Undefined)) if !part => {}
                Some(ValueKey::Proj { .. }) if self.written(id).is_some() => {
                    if !self.written_when_new(id) {
                        return None;
                    }
                    pending.extend(self.written(id).map(|id| (id, part)));
                }
                Some(ValueKey::Proj {
                    base,
                    field,
                    epoch: crate::vn::Epoch::Entry,
                }) if !part && is_index(field) => match self.vn.value_key(*base) {
                    Some(ValueKey::Proj {
                        base: result,
                        field,
                        epoch: crate::vn::Epoch::Entry,
                    }) if field.as_str() == "rows" => {
                        if self.before.changed.contains(base) {
                            return None;
                        }
                        pending.push((*result, true));
                    }
                    _ => pending.push((*base, true)),
                },
                Some(ValueKey::Def(at)) => match self.instr(*at) {
                    Instr::Await { src, .. } => {
                        pending.push((value_at(self.vn, Point::Instr(*at), src)?, part));
                    }
                    Instr::Call {
                        site, callee, args, ..
                    } => match self.calls.classify(callee) {
                        CallClass::Sink(rule) => {
                            if !part || !self.only_named(*at, args, |i| is_sql_arg(rule, i)) {
                                return None;
                            }
                            tables.insert(crate::bind::sql::selects_rows(rule, site, args)?);
                        }
                        _ if part => return None,
                        _ => match self.loader_row(callee) {
                            Some(row) => {
                                if !self.only_named(*at, args, |i| i == row.key_arg) {
                                    return None;
                                }
                                tables.insert(row.table.clone());
                            }
                            None => {
                                tables.extend(self.calls.returns_load(callee)?.iter().cloned());
                            }
                        },
                    },
                    _ => return None,
                },
                _ => return None,
            }
        }
        (!self.twin_changed(&tables)).then_some(tables)
    }

    /// Whether another value that may be a row of one of `tables` was changed. Two loads can
    /// return the same object, so a change of one row can be a change of the other. No key
    /// is compared: the same table is enough.
    fn twin_changed(&self, tables: &BTreeSet<String>) -> bool {
        if self.before.hidden_load {
            return true;
        }
        let mut seen = BTreeSet::new();
        let mut pending: Vec<_> = self.before.changed.iter().copied().collect();
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            pending.extend(self.phi_inputs(id).into_iter().map(|(id, _)| id));
            pending.extend(self.written(id));
            match self.vn.value_key(id) {
                Some(ValueKey::Proj { base, .. }) => pending.push(*base),
                Some(ValueKey::Def(at)) => match self.instr(*at) {
                    Instr::Await { src, .. } => {
                        let source = value_at(self.vn, Point::Instr(*at), src);
                        // An awaited call that the policy does not name may be a load too.
                        if source.is_some_and(|id| self.is_undeclared(id)) {
                            return true;
                        }
                        pending.extend(source);
                    }
                    Instr::Call { callee, .. } => {
                        let hit = match self.calls.classify(callee) {
                            CallClass::Sink(rule) => {
                                tables.iter().any(|t| rule.tables.contains_key(t))
                            }
                            _ => match self.loader_row(callee) {
                                Some(row) => tables.contains(&row.table),
                                None => match (self.calls.returns_load(callee), callee) {
                                    (Some(own), _) => !own.is_disjoint(tables),
                                    // It loads a row and may return it, of any table.
                                    (None, Callee::Local(key)) => {
                                        !self.only_reads(callee) && self.calls.loads(key)
                                    }
                                    _ => false,
                                },
                            },
                        };
                        if hit {
                            return true;
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        false
    }

    /// Whether `id` is the result of a call that neither the policy nor this file explains.
    fn is_undeclared(&self, id: ValueId) -> bool {
        matches!(self.def(id), Some((_, Instr::Call { callee, .. }))
            if !matches!(callee, Callee::Local(_))
                && matches!(self.calls.classify(callee), CallClass::Opaque)
                && self.loader_row(callee).is_none())
    }

    fn is_null(&self, id: ValueId) -> bool {
        matches!(
            self.vn.value_key(id),
            Some(ValueKey::Const(ConstValue::Null | ConstValue::Undefined))
        )
    }

    /// Whether the call returns an object that no code has another name for, as long as this
    /// function gives it to none: a row of a declared load, or what an undeclared call
    /// returns. For the second one that is an assumption, and only [`Origins::twin_changed`]
    /// uses it, to refuse less: such a value is never a loaded row itself.
    fn is_origin(&self, at: InstrRef, callee: &Callee, args: &[Operand]) -> bool {
        match self.calls.classify(callee) {
            CallClass::Sink(rule) => self.only_named(at, args, |i| is_sql_arg(rule, i)),
            _ => match (self.loader_row(callee), callee) {
                (Some(row), _) => self.only_named(at, args, |i| i == row.key_arg),
                (None, Callee::Local(key)) => self.calls.loads(key) && !self.calls.gives_load(key),
                _ => matches!(self.calls.classify(callee), CallClass::Opaque),
            },
        }
    }

    /// Whether the call keeps none of its arguments and changes none. It may return one.
    fn only_reads(&self, callee: &Callee) -> bool {
        match self.calls.classify(callee) {
            CallClass::Guard(_) => true,
            CallClass::NonGuard(rule) => rule.pure,
            _ => matches!(callee, Callee::Local(key)
                if crate::vn::CallModel::is_inert(self.calls, key)),
        }
    }

    /// Follows `id` back to the calls that it comes from.
    fn trace(&self, id: ValueId) -> Trace {
        let mut trace = Trace {
            from: BTreeSet::new(),
            only: true,
        };
        let mut seen = BTreeSet::new();
        let mut pending = vec![(id, false)];
        while let Some((id, part)) = pending.pop() {
            if !seen.insert((id, part)) {
                continue;
            }
            match self.vn.value_key(id) {
                Some(ValueKey::Const(_)) => {}
                Some(ValueKey::Phi(..)) => {
                    let inputs = self.phi_inputs(id);
                    trace.only &= !inputs.is_empty();
                    pending.extend(inputs.into_iter().map(|(id, _)| (id, part)));
                }
                Some(ValueKey::Proj { base, field, .. }) => {
                    if let Some(value) = self.written(id) {
                        trace.only = false;
                        pending.push((value, part));
                    }
                    // `rows` and an index lead to a row, any other field out of it.
                    let inside = field.as_str() == "rows" || is_index(field);
                    pending.push((*base, part || !inside));
                }
                Some(ValueKey::Def(at)) => match self.instr(*at) {
                    Instr::Await { src, .. } => match value_at(self.vn, Point::Instr(*at), src) {
                        Some(source) => pending.push((source, part)),
                        None => trace.only = false,
                    },
                    Instr::Call { callee, args, .. } if self.only_reads(callee) => {
                        trace.only = false;
                        let given = self.values(*at, args);
                        pending.extend(given.into_iter().map(|id| (id, part)));
                    }
                    Instr::Call { callee, args, .. } => {
                        trace.only &= self.is_origin(*at, callee, args);
                        trace.from.insert((*at, part));
                    }
                    _ => trace.only = false,
                },
                _ => trace.only = false,
            }
        }
        trace
    }

    /// Whether `id` comes only from calls whose results this function gave to no other code,
    /// so that unknown code that runs meanwhile, also during an `await`, cannot change it.
    fn only_here(&self, id: ValueId) -> bool {
        let trace = self.trace(id);
        trace.only
            && !trace.from.is_empty()
            && trace.from.iter().all(|&(call, part)| {
                !self.before.given.contains(&(call, false))
                    && !(part && self.before.given.contains(&(call, true)))
            })
    }

    /// See [`Before`], for the instructions on the ways to one of `ends`.
    fn before(&self, ends: Vec<(BlockId, usize)>) -> Before {
        let found = RefCell::new(Vec::new());
        reaches(self.function, self.vn, ends, None, None, |at| {
            found.borrow_mut().push(at);
            false
        });
        let found = found.into_inner();
        let mut before = Before::default();
        let captured = self.captured();
        let lists = self.parameter_lists(&captured);
        for &at in &found {
            for id in self.gives(at, &captured, &lists) {
                match id {
                    Some(id) => before.given.extend(self.trace(id).from),
                    // Not known what was given, so every result counts.
                    None => before.given.extend(self.all_calls()),
                }
            }
            match self.instr(at) {
                // The written object may be a row under a name that the numbering does not
                // connect with it, such as the result of a guard that returns its argument.
                Instr::FieldWrite { obj, .. } => {
                    if let Some(id) = value_at(self.vn, Point::Instr(at), obj) {
                        let trace = self.trace(id);
                        if !trace.only {
                            before.given.extend(&trace.from);
                            before.changed.extend(
                                trace
                                    .from
                                    .iter()
                                    .filter_map(|(call, _)| self.vn.instr(*call)?.def),
                            );
                        }
                    }
                }
                Instr::Call {
                    callee: callee @ Callee::Local(key),
                    ..
                } => {
                    before.hidden_load |=
                        !matches!(self.calls.classify(callee), CallClass::Guard(_))
                            && self.calls.gives_load(key);
                }
                // Whoever gets the closure may run it at any time.
                Instr::Alloc {
                    kind: AllocKind::Closure { func, .. },
                    ..
                } => before.hidden_load |= self.calls.gives_load(func),
                _ => {}
            }
        }
        // `only_here` needs what was given.
        let origins = Origins { before, ..*self };
        let mut here: BTreeMap<ValueId, bool> = BTreeMap::new();
        let mut changed = BTreeSet::new();
        for &at in &found {
            let Some(events) = self.vn.instr(at) else {
                continue;
            };
            changed.extend(events.field_writes.iter().map(|(id, _)| *id));
            changed.extend(
                events
                    .clobbered
                    .iter()
                    .copied()
                    .filter(|&id| !*here.entry(id).or_insert_with(|| origins.only_here(id))),
            );
        }
        let mut before = origins.before;
        before.changed.extend(changed);
        before
    }

    fn all_calls(&self) -> impl Iterator<Item = (InstrRef, bool)> + '_ {
        self.function
            .block_ids()
            .zip(self.function.blocks())
            .flat_map(|(block, body)| {
                (0u32..)
                    .zip(body.instrs())
                    .map(move |(index, instr)| (InstrRef { block, index }, instr))
            })
            .filter(|(_, instr)| matches!(instr, Instr::Call { .. }))
            .map(|(at, _)| (at, false))
    }

    /// The locals that a closure of this function captures.
    fn captured(&self) -> BTreeSet<LocalId> {
        let instrs = self.function.blocks().iter().flat_map(|b| b.instrs());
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

    /// The arrays that are used for nothing but the parameters of SQL statements, as in
    /// `db.query(sql, [a, b])`. What stands in such an array is given only to the database.
    fn parameter_lists(&self, captured: &BTreeSet<LocalId>) -> BTreeSet<ValueId> {
        let mut lists = BTreeSet::new();
        let mut others = BTreeSet::new();
        for &block in self.vn.cfg().rpo() {
            let body = &self.function.blocks()[block.index()];
            if let Some(values) = self.vn.block(block) {
                let inputs = values.phis.iter().flat_map(|phi| &phi.inputs);
                others.extend(inputs.map(|input| input.value));
            }
            for (index, instr) in (0u32..).zip(body.instrs()) {
                let at = InstrRef { block, index };
                let value = |local| self.vn.read(Point::Instr(at), local);
                match instr {
                    Instr::Alloc {
                        dst,
                        kind: AllocKind::Array(_),
                    } if !captured.contains(dst) => {
                        lists.extend(self.vn.instr(at).and_then(|events| events.def));
                    }
                    Instr::Assign { dst, .. }
                        if !captured.contains(dst) && !self.is_exception(*dst) =>
                    {
                        continue;
                    }
                    Instr::Call { callee, args, .. } => {
                        if let CallClass::Sink(rule) = self.calls.classify(callee) {
                            let rest = (0u32..)
                                .zip(args)
                                .filter(|(i, _)| !is_sql_arg(rule, *i))
                                .filter_map(|(_, arg)| value_at(self.vn, Point::Instr(at), arg));
                            others.extend(rest);
                            continue;
                        }
                    }
                    _ => {}
                }
                others.extend(crate::vn::instr_reads(instr).into_iter().filter_map(value));
            }
            if let Terminator::Return(Some(value)) | Terminator::Throw(value) = body.terminator() {
                others.extend(value_at(self.vn, Point::Terminator(block), value));
            }
        }
        &lists - &others
    }

    /// Whether `local` is the slot for a thrown value. No name in a source starts with `#`.
    fn is_exception(&self, local: LocalId) -> bool {
        matches!(
            &self.function.locals()[local.index()],
            LocalName::Source(name) if name == "#exception"
        )
    }

    /// The values that other code or another object may have a name for after the instruction,
    /// `None` for one that is not known. This is a list of what gives nothing away, so a new
    /// instruction is never left out by accident.
    fn gives(
        &self,
        at: InstrRef,
        captured: &BTreeSet<LocalId>,
        lists: &BTreeSet<ValueId>,
    ) -> Vec<Option<ValueId>> {
        let value = |operand: &Operand| match operand {
            // A literal is no object.
            Operand::Const(_) => None,
            _ => Some(value_at(self.vn, Point::Instr(at), operand)),
        };
        let instr = self.instr(at);
        let result = || self.vn.instr(at).and_then(|events| events.def);
        let mut given: Vec<Option<ValueId>> = match instr {
            Instr::Assign { dst, src } if self.is_exception(*dst) => {
                value(src).into_iter().collect()
            }
            Instr::Assign { .. }
            | Instr::Await { .. }
            | Instr::IsNullish { .. }
            | Instr::FieldRead { .. }
            | Instr::Alloc {
                kind: AllocKind::Object,
                ..
            }
            // Its result is a primitive.
            | Instr::Unsupported {
                reason: UnsupportedReason::Operator,
                ..
            } => Vec::new(),
            Instr::FieldWrite { val, .. } => value(val).into_iter().collect(),
            Instr::Alloc {
                kind: AllocKind::Array(_),
                ..
            } if result().is_some_and(|id| lists.contains(&id)) => Vec::new(),
            Instr::Alloc {
                kind: AllocKind::Array(elements),
                ..
            } => elements.iter().filter_map(value).collect(),
            Instr::Alloc {
                kind: AllocKind::Closure { captures, .. },
                ..
            } => {
                let read = |local: &LocalId| self.vn.read(Point::Instr(at), *local);
                // A name without a value yet is covered by `captured` when it gets one.
                captures.iter().filter_map(read).map(Some).collect()
            }
            Instr::Unsupported { operands, .. } => operands.iter().filter_map(value).collect(),
            Instr::Call { callee, args, .. } => {
                let receiver = match callee {
                    Callee::Opaque { receiver, .. } => receiver.as_ref(),
                    Callee::Dynamic(target) => Some(target),
                    Callee::Import { .. } | Callee::Local(_) => None,
                };
                let named = |i: u32| match self.calls.classify(callee) {
                    CallClass::Sink(rule) => is_sql_arg(rule, i),
                    _ if self.only_reads(callee) => true,
                    _ => self.loader_row(callee).is_some_and(|row| i == row.key_arg),
                };
                let args = (0u32..).zip(args).filter(|(i, _)| !named(*i));
                receiver
                    .into_iter()
                    .chain(args.map(|(_, arg)| arg))
                    .filter_map(value)
                    .collect()
            }
        };
        // A closure that exists already may read what the name gets only now.
        if instr.dst().is_some_and(|dst| captured.contains(&dst)) {
            given.push(result());
        }
        given
    }

    /// Whether the write that [`Origins::written`] found went into an object that the function
    /// had just made, and that nothing else was given or could have kept before.
    fn written_when_new(&self, id: ValueId) -> bool {
        let Some(ValueKey::Proj {
            base,
            epoch: crate::vn::Epoch::Write(write),
            ..
        }) = self.vn.value_key(id)
        else {
            return false;
        };
        let Some((made, Instr::Alloc { .. })) = self.def(*base) else {
            return false;
        };
        made.block == write.block
            && (made.index + 1..write.index).all(|index| {
                let at = InstrRef {
                    block: made.block,
                    index,
                };
                let apart = |operand: &Operand| {
                    value_at(self.vn, Point::Instr(at), operand).is_some_and(|v| v != *base)
                };
                match self.instr(at) {
                    Instr::FieldWrite { val, .. } => apart(val),
                    Instr::Call { callee, args, .. } => {
                        !matches!(callee, Callee::Opaque { receiver: Some(r), .. } if !apart(r))
                            && args.iter().all(apart)
                    }
                    Instr::Await { src, .. } => apart(src),
                    Instr::Assign { .. } | Instr::FieldRead { .. } | Instr::IsNullish { .. } => {
                        true
                    }
                    Instr::Alloc { .. } | Instr::Unsupported { .. } => false,
                }
            })
    }

    /// Whether `field` of `base` is the key column of the table that a declared loader
    /// returned `base` from.
    fn is_loaded_key(&self, base: ValueId, field: &Field) -> bool {
        if self.before.changed.contains(&base) {
            return false;
        }
        let Some((at, Instr::Await { src, .. })) = self.def(base) else {
            return false;
        };
        let promise = value_at(self.vn, Point::Instr(at), src);
        let Some((call, Instr::Call { callee, args, .. })) = promise.and_then(|id| self.def(id))
        else {
            return false;
        };
        self.loader_row(callee).is_some_and(|row| {
            self.only_named(call, args, |i| i == row.key_arg)
                && !self.twin_changed(&BTreeSet::from([row.table.clone()]))
                && super::loader::key(self.policy, &row.table)
                    .is_some_and(|(name, _)| name == field.as_str())
        })
    }

    /// Whether a check of `base` says something about the row with this key.
    /// An object that the function builds itself is no stored row: a check
    /// that reads any other field of it reads what the function put there. It
    /// stands for its key only if no other field is written before the sink.
    /// Every older value that `base` may be must qualify. Where that value
    /// came out of a container, so must everything that the function put
    /// there.
    ///
    /// A call of an undeclared name may return its argument or load a row with
    /// it. So what the function built behind such a call leaves the answer
    /// open. Each value carries its own flag for that: what the function built
    /// on another way to `base` is still decisive.
    fn standing(&self, base: ValueId, key: &Field) -> Standing {
        let mut causes = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut pending = vec![(base, Role::Row, false)];
        while let Some((id, role, behind)) = pending.pop() {
            if !seen.insert((id, role, behind)) {
                continue;
            }
            let mut next = Vec::new();
            let mut behind_call = behind;
            if role == Role::Holder {
                let stored = self.stored_in(|v, _| v == id);
                next.extend(
                    stored
                        .into_iter()
                        .flat_map(|id| [(id, Role::Stored), (id, Role::Holder)]),
                );
                let spread = self.spread_into(id);
                next.extend(spread.into_iter().map(|id| (id, Role::Holder)));
            }
            match self.vn.value_key(id) {
                Some(ValueKey::Phi(..)) => {
                    next.extend(self.phi_inputs(id).into_iter().map(|(id, _)| (id, role)));
                }
                Some(ValueKey::Proj {
                    base: object,
                    field,
                    ..
                }) => {
                    if let Some(value) = self.written(id) {
                        pending.push((value, role, behind));
                        continue;
                    }
                    if role != Role::Holder {
                        let stored =
                            self.stored_in(|v, f| v == *object && f.is_none_or(|f| f == field));
                        next.extend(stored.into_iter().map(|id| (id, role)));
                    }
                    let spread = self.spread_into(*object);
                    next.extend(spread.into_iter().map(|id| (id, Role::Holder)));
                    // What else a local object holds in this field is complete
                    // above. Any other base may be a holder under a second
                    // name, or sit in one.
                    if role == Role::Holder || !self.is_alloc(*object) {
                        next.push((*object, Role::Holder));
                    }
                }
                Some(ValueKey::Def(at)) => {
                    match self.through(id, *at, role, key, &mut next) {
                        None => {}
                        Some(Builder::Function) if !behind => return Standing::Built,
                        Some(Builder::Function | Builder::Global) => {
                            causes.insert(UnknownCause::OpaqueCall);
                        }
                        Some(Builder::Helper) => {
                            causes.insert(UnknownCause::InterproceduralNotSupported);
                        }
                    }
                    behind_call |= matches!(self.instr(*at), Instr::Call { callee, .. }
                        if self.returns(*at, callee) == Returns::Global);
                }
                _ => {}
            }
            pending.extend(next.into_iter().map(|(id, role)| (id, role, behind_call)));
        }
        if causes.is_empty() {
            Standing::Row
        } else {
            Standing::Unsure(causes)
        }
    }

    /// One step of [`Origins::standing`] through the instruction that defines
    /// `id`: who put other content there, or the values to follow.
    fn through(
        &self,
        id: ValueId,
        at: InstrRef,
        role: Role,
        key: &Field,
        pending: &mut Vec<(ValueId, Role)>,
    ) -> Option<Builder> {
        match self.instr(at) {
            Instr::Alloc { kind, .. } if role != Role::Holder => {
                // No array is a row. A container on the way to the row may be one.
                if matches!(kind, AllocKind::Array(_)) {
                    if role != Role::Stored {
                        return Some(Builder::Function);
                    }
                } else if role == Role::SourceReceiver {
                    return None;
                }
                let start = (self.sink.block, self.sink.index as usize);
                let other = |at| self.writes_other_field(at, id, key);
                if reaches(self.function, self.vn, vec![start], Some(at), None, other) {
                    return Some(Builder::Function);
                }
            }
            Instr::Await { src, .. } => {
                let src = self.values(at, std::slice::from_ref(src));
                pending.extend(src.into_iter().map(|id| (id, role)));
            }
            Instr::Call { callee, args, .. } => {
                let returns = self.returns(at, callee);
                let values = self.values(at, args);
                match returns {
                    Returns::New => {}
                    Returns::Built => return Some(Builder::Helper),
                    Returns::Argument | Returns::Global => {
                        let sources = args.iter().filter(|a| !matches!(a, Operand::Const(_)));
                        if returns == Returns::Global && role != Role::Holder && sources.count() > 1
                        {
                            return Some(Builder::Global);
                        }
                        // A function of the language may turn an array into an
                        // object, so its argument is no longer on the way.
                        let same = match (returns, role) {
                            (_, Role::Holder) => Role::Holder,
                            (Returns::Global, _) => Role::Source,
                            _ => role,
                        };
                        pending.extend(values.iter().map(|&id| (id, same)));
                        pending.extend(values.into_iter().map(|id| (id, Role::Holder)));
                    }
                    // A helper of this file without a usable summary may
                    // return an argument as it is, but then an array stays one.
                    Returns::Unknown if matches!(callee, Callee::Local(_)) => {
                        if role != Role::Holder {
                            pending.extend(values.iter().map(|&id| (id, Role::Stored)));
                        }
                        pending.extend(values.into_iter().map(|id| (id, Role::Holder)));
                    }
                    // A method may return a part of its receiver, as `find`
                    // and `pop` do.
                    Returns::Unknown => {
                        if let Callee::Opaque {
                            receiver: Some(receiver),
                            ..
                        } = callee
                        {
                            let receiver = self.values(at, std::slice::from_ref(receiver));
                            if matches!(role, Role::Source | Role::SourceReceiver) {
                                let source = receiver.iter().map(|&id| (id, Role::SourceReceiver));
                                pending.extend(source);
                            }
                            pending.extend(receiver.into_iter().map(|id| (id, Role::Holder)));
                        }
                    }
                }
            }
            Instr::Unsupported {
                reason: UnsupportedReason::Operator,
                ..
            } => {}
            Instr::Unsupported {
                reason, operands, ..
            } => {
                // An element or a computed member is a part of its operand,
                // never the operand itself.
                let part = matches!(
                    reason,
                    UnsupportedReason::ComputedRead | UnsupportedReason::Iteration
                );
                for id in self.values(at, operands) {
                    if role != Role::Holder && !part {
                        pending.push((id, role));
                    }
                    pending.push((id, Role::Holder));
                }
            }
            _ => {}
        }
        None
    }

    /// Whether `at` writes a field of the object `id` other than `key`. A
    /// spread into the object and a computed write do not name their field.
    fn writes_other_field(&self, at: InstrRef, id: ValueId, key: &Field) -> bool {
        let Some(events) = self.vn.instr(at) else {
            return false;
        };
        if events
            .field_writes
            .iter()
            .any(|(v, f)| *v == id && f != key)
        {
            return true;
        }
        let Instr::Unsupported {
            reason: UnsupportedReason::SpreadArgument | UnsupportedReason::ComputedWrite,
            operands,
            ..
        } = self.instr(at)
        else {
            return false;
        };
        // A spread in an array literal has one operand and writes no object.
        let [target, _, ..] = operands.as_slice() else {
            return false;
        };
        value_at(self.vn, Point::Instr(at), target).is_some_and(|target| {
            // Another name that may be this object, such as a merge, clobbers it.
            target == id || !self.is_alloc(target) && events.clobbered.contains(&id)
        })
    }

    /// The value of a projection that was written through this very name.
    /// After a write through another name, a clobber or a join, the field may
    /// hold an older value that nothing here names.
    fn written(&self, id: ValueId) -> Option<ValueId> {
        let Some(ValueKey::Proj {
            base,
            field,
            epoch: crate::vn::Epoch::Write(at),
        }) = self.vn.value_key(id)
        else {
            return None;
        };
        match self.instr(*at) {
            Instr::FieldWrite {
                obj,
                field: written,
                val,
            } if written == field && value_at(self.vn, Point::Instr(*at), obj) == Some(*base) => {
                value_at(self.vn, Point::Instr(*at), val)
            }
            _ => None,
        }
    }

    /// The values that a merge selects from, each with the end of the path
    /// that brings it: a block and the number of its instructions that ran.
    fn phi_inputs(&self, id: ValueId) -> Vec<(ValueId, (BlockId, usize))> {
        let Some(ValueKey::Phi(block, _)) = self.vn.value_key(id) else {
            return Vec::new();
        };
        self.vn
            .block(*block)
            .and_then(|b| b.phis.iter().find(|p| p.value == id))
            .map(|p| {
                let end = |input: &crate::vn::PhiInput| {
                    // The function's entry edge has no instruction before it.
                    let from = input.from.map_or((*block, 0), |from| {
                        let all = self.function.blocks()[from.index()].instrs().len();
                        (from, input.failure.map_or(all, |at| at as usize + 1))
                    });
                    (input.value, from)
                };
                p.inputs.iter().map(end).collect()
            })
            .unwrap_or_default()
    }

    /// A field, at any depth, of a row that a loader returned, as loaded.
    fn original_row_part(&self, mut id: ValueId) -> bool {
        while let Some(ValueKey::Proj { base, epoch, .. }) = self.vn.value_key(id) {
            if *epoch != crate::vn::Epoch::Entry {
                return false;
            }
            id = *base;
        }
        let Some((at, Instr::Await { src, .. })) = self.def(id) else {
            return false;
        };
        let Some(promise) = value_at(self.vn, Point::Instr(at), src) else {
            return false;
        };
        matches!(self.def(promise), Some((_, Instr::Call { callee, .. }))
            if matches!(self.calls.classify(callee), CallClass::Loader(_)))
    }

    /// The values that the function stores in an object that `holder`
    /// selects: the elements of an array literal (no field name) and the
    /// values of field writes, also through another name.
    fn stored_in(&self, holder: impl Fn(ValueId, Option<&Field>) -> bool) -> Vec<ValueId> {
        let mut out = Vec::new();
        for at in self.reachable() {
            let Some(events) = self.vn.instr(at) else {
                continue;
            };
            match self.instr(at) {
                Instr::Alloc {
                    kind: AllocKind::Array(elements),
                    ..
                } if events.def.is_some_and(|id| holder(id, None)) => {
                    out.extend(self.values(at, elements));
                }
                Instr::FieldWrite { val, .. }
                    if events.field_writes.iter().any(|(v, f)| holder(*v, Some(f))) =>
                {
                    out.extend(self.values(at, std::slice::from_ref(val)));
                }
                _ => {}
            }
        }
        out
    }

    /// The objects whose fields a spread copies into the object `id`.
    fn spread_into(&self, id: ValueId) -> Vec<ValueId> {
        let mut out = Vec::new();
        for at in self.reachable() {
            let Instr::Unsupported {
                reason: UnsupportedReason::SpreadArgument,
                operands,
                ..
            } = self.instr(at)
            else {
                continue;
            };
            if let [target, sources @ ..] = operands.as_slice()
                && value_at(self.vn, Point::Instr(at), target) == Some(id)
            {
                out.extend(self.values(at, sources));
            }
        }
        out
    }

    fn reachable(&self) -> impl Iterator<Item = InstrRef> + '_ {
        self.vn.cfg().rpo().iter().flat_map(|&block| {
            (0..self.function.blocks()[block.index()].instrs().len()).map(move |index| InstrRef {
                block,
                index: index as u32,
            })
        })
    }

    /// Where the object that `id` is, or is a part of, came from.
    fn root(&self, mut id: ValueId) -> ChainStart {
        let mut seen = BTreeSet::new();
        while seen.insert(id) {
            let next = match self.vn.value_key(id) {
                Some(ValueKey::Proj { base, .. }) => Some(*base),
                Some(ValueKey::Param(_)) => return ChainStart::Given,
                Some(ValueKey::Def(at)) => match self.instr(*at) {
                    Instr::Await { src, .. } => value_at(self.vn, Point::Instr(*at), src),
                    Instr::Unsupported {
                        reason: UnsupportedReason::ComputedRead,
                        operands,
                        ..
                    } => operands
                        .first()
                        .and_then(|operand| value_at(self.vn, Point::Instr(*at), operand)),
                    Instr::Call { callee, .. }
                        if self.returns(*at, callee) == Returns::Unknown
                            || self.hands_result_on(callee) =>
                    {
                        return ChainStart::UnknownCall;
                    }
                    Instr::Call { callee, .. } if self.returns(*at, callee) == Returns::New => {
                        return ChainStart::Given;
                    }
                    _ => None,
                },
                _ => None,
            };
            match next {
                Some(next) => id = next,
                None => return ChainStart::Other,
            }
        }
        ChainStart::Other
    }

    /// Whether no instruction on a path to the sink can change `base.field`.
    /// The row may be an older value under a new name (a merge, an await, a
    /// guard's result), so a change of any of those names counts, each from
    /// its own definition to the sink. Where an older value has no name, as
    /// for the content of a container, any change of this field before that
    /// point counts.
    ///
    /// What the body of an unknown call does is not modeled. So for the older
    /// values behind the result of such a call only direct writes of the key
    /// count, not the calls and awaits that every escaped value passes. A
    /// clobber of the row itself always counts.
    ///
    /// An input of a merge counts on its way into the merge. After it, a
    /// clobber of the input also clobbers the merged value, which may be the
    /// same object, so it is found there. A direct write of the input's key
    /// counts up to the sink.
    ///
    /// It does not depend on the policy's Equal invalidation triggers.
    fn key_is_stable(&self, base: ValueId, field: &Field) -> bool {
        let events = |at: InstrRef| self.vn.instr(at);
        let mut seen = BTreeSet::new();
        let start = (self.sink.block, self.sink.index as usize + 1);
        let mut pending = vec![(base, Changes::All, start)];
        while let Some((id, changes, end)) = pending.pop() {
            if !seen.insert((id, changes, end)) {
                continue;
            }
            // The literal that an unknown call receives is its query, not the
            // row: writing the key there changes no row.
            if changes == Changes::All || !self.is_alloc(id) {
                let written = |at: InstrRef| {
                    events(at).is_some_and(|e| e.field_writes.contains(&(id, field.clone())))
                };
                let clobbered = |at: InstrRef| {
                    changes == Changes::All && events(at).is_some_and(|e| e.clobbered.contains(&id))
                };
                let (def, merge) = match self.vn.value_key(id) {
                    Some(ValueKey::Def(at)) => (Some(*at), None),
                    Some(ValueKey::Phi(block, _)) => (None, Some(*block)),
                    _ => (None, None),
                };
                if reaches(self.function, self.vn, vec![start], def, merge, written)
                    || reaches(self.function, self.vn, vec![end], def, merge, clobbered)
                {
                    return false;
                }
            }
            let root = self.root(id);
            let older = if root == ChainStart::UnknownCall {
                Changes::Writes
            } else {
                changes
            };
            let inputs = self.phi_inputs(id).into_iter();
            pending.extend(inputs.map(|(id, end)| (id, older, end)));
            let (known, unnamed) = self.older(id);
            pending.extend(known.into_iter().map(|id| (id, older, start)));
            if unnamed {
                let calls_count = older == Changes::All && root != ChainStart::Given;
                let any = |at: InstrRef| {
                    events(at).is_some_and(|e| {
                        calls_count && !e.clobbered.is_empty()
                            || e.field_writes
                                .iter()
                                .any(|(v, f)| f == field && (calls_count || !self.is_alloc(*v)))
                    })
                };
                let reads: Vec<_> = self
                    .reachable()
                    .filter(|&at| events(at).is_some_and(|e| e.def == Some(id)))
                    .map(|at| (at.block, at.index as usize))
                    .collect();
                let starts = if reads.is_empty() { vec![start] } else { reads };
                if reaches(self.function, self.vn, starts, None, None, any) {
                    return false;
                }
            }
        }
        true
    }

    /// The older values that `id` may be, except the inputs of a merge. The flag says that it may also be a
    /// value that nothing here names, such as the content of a container.
    fn older(&self, id: ValueId) -> (Vec<ValueId>, bool) {
        let at = match self.vn.value_key(id) {
            Some(ValueKey::Proj { .. }) => {
                return match self.written(id) {
                    Some(value) => (vec![value], false),
                    None => (Vec::new(), !self.original_row_part(id)),
                };
            }
            Some(ValueKey::Def(at)) => *at,
            _ => return (Vec::new(), false),
        };
        match self.instr(at) {
            Instr::Alloc { .. } | Instr::IsNullish { .. } => (Vec::new(), false),
            Instr::Await { src, .. } => (self.values(at, std::slice::from_ref(src)), false),
            Instr::Call { callee, args, .. } => match self.calls.classify(callee) {
                CallClass::Loader(_) => (Vec::new(), false),
                CallClass::Guard(_) => (self.values(at, args), false),
                _ if self.returns(at, callee) == Returns::Built => (Vec::new(), false),
                _ => (self.values(at, args), true),
            },
            Instr::Unsupported {
                reason: UnsupportedReason::Operator,
                ..
            } => (Vec::new(), false),
            Instr::Unsupported { operands, .. } => (self.values(at, operands), true),
            _ => (Vec::new(), true),
        }
    }
}

/// Which instructions count as a change of an older value's key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Changes {
    /// Field writes and clobbers.
    All,
    /// Field writes only.
    Writes,
}

/// The start of the chain of reads and awaits that gives a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChainStart {
    /// A parameter, or a row of a loader.
    Given,
    /// The result of a call whose body is not known.
    UnknownCall,
    Other,
}

/// Whether an instruction that `hit` selects lies on a path to one of
/// `starts` (a block and the end of its range). The walk goes backward and
/// stops at `def` and at the entry of `merge`.
fn reaches(
    function: &FunctionIr,
    vn: &ValueNumbering,
    starts: Vec<(BlockId, usize)>,
    def: Option<InstrRef>,
    merge: Option<BlockId>,
    hit: impl Fn(InstrRef) -> bool,
) -> bool {
    let mut seen = BTreeSet::new();
    let mut pending = starts;
    while let Some((block, end)) = pending.pop() {
        let stop = def.filter(|at| at.block == block && (at.index as usize) < end);
        let first = stop.map_or(0, |at| at.index as usize + 1);
        if (first..end).any(|index| {
            hit(InstrRef {
                block,
                index: index as u32,
            })
        }) {
            return true;
        }
        if stop.is_some() || merge == Some(block) {
            continue;
        }
        for &pred in vn.cfg().preds(block) {
            if seen.insert(pred) {
                pending.push((pred, function.blocks()[pred.index()].instrs().len()));
            }
        }
    }
    false
}

pub(super) struct Context<'a> {
    pub function: &'a FunctionIr,
    pub policy: &'a Policy,
    pub sink: &'a Sink,
    pub locations: &'a Locations,
    pub inputs: ContentDigest,
    /// Helper summaries for this function's file; empty on the public API.
    pub summaries: &'a Summaries,
}

impl Context<'_> {
    pub fn location(&self, at: Point) -> Result<Location, Error> {
        self.locations
            .get(&at)
            .cloned()
            .ok_or(Error::MissingLocation(at))
    }

    pub fn requirement(&self, bound: Option<(&must::Analysis, &Goal<'_>)>) -> Requirement {
        let label = |select: fn(&Goal<'_>) -> ValueId| {
            bound.map(|(a, g)| a.values.label(select(g)).to_owned())
        };
        Requirement {
            pred: PredicateKind::Allowed,
            principal: label(|g| g.principal),
            action: self.sink.action.clone(),
            resource: label(|g| g.resource),
            candidates: bound
                .map(|(a, g)| {
                    g.candidates
                        .iter()
                        .map(|id| a.values.label(*id).to_owned())
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    /// The answer with every check. If it is a proof, it must also hold without the checks
    /// of values that may have been changed before them, see [`Summaries::strict`]. This
    /// only takes a proof away: every other answer stays as it is, with its causes.
    fn run(
        &self,
        limits: Limits,
        force: bool,
        indexed: Option<IndexedCall<'_>>,
        lift: Option<&LiftedCall<'_>>,
    ) -> Result<Evaluation, Error> {
        let proof = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
        let first = self.answer(limits, force, indexed, lift)?;
        if first.task.state != proof {
            return Ok(first);
        }
        // Only a proof is taken away. Without a check the write has none at either time.
        let time = match lift {
            None => sink_time(self.function, self.summaries, self.sink),
            Some(lift) => {
                let time = lift.lifted.time;
                time.seen_from(self.function, self.summaries, self.sink.at)
            }
        };
        if time == WriteTime::Later {
            return self.without_proof(first, UnknownCause::InterproceduralNotSupported);
        }
        if self.summaries.leaves_out_changed() {
            return Ok(first);
        }
        let summaries = self.summaries.strict();
        let strict = Context {
            summaries: &summaries,
            ..*self
        };
        let second = match lift {
            None => strict.answer(limits, force, indexed, None)?,
            Some(lift) => match lift.strict {
                Ok(lifted)
                    if lifted.index == lift.lifted.index && lifted.field == lift.lifted.field =>
                {
                    let lift = LiftedCall { lifted, ..*lift };
                    strict.answer(limits, force, indexed, Some(&lift))?
                }
                _ => return self.without_proof(first, UnknownCause::ContextUnsupported),
            },
        };
        if second.task.state == proof {
            return Ok(second);
        }
        self.without_proof(first, UnknownCause::ContextUnsupported)
    }

    /// Takes the proof of the first answer away. What the two passes found with every check
    /// stays: the second answer left checks out, so it would report paths and causes that
    /// are not what this obligation lacks.
    fn without_proof(&self, first: Evaluation, cause: UnknownCause) -> Result<Evaluation, Error> {
        Ok(Evaluation {
            must_proved: first.must_proved,
            dm: first.dm,
            ..verdict::unknown(self, [cause])?
        })
    }

    fn answer(
        &self,
        limits: Limits,
        force: bool,
        indexed: Option<IndexedCall<'_>>,
        lift: Option<&LiftedCall<'_>>,
    ) -> Result<Evaluation, Error> {
        let resolved_entry = indexed.is_some();
        let joins_reference = indexed.as_ref().is_some_and(|call| call.joins_reference);
        let owner = indexed.as_ref().and_then(|call| call.owner);
        let sink = self.sink;
        let instr = self
            .function
            .block(sink.at.block)
            .and_then(|block| block.instrs().get(sink.at.index as usize))
            .ok_or(Error::InvalidSink)?;
        match (instr, lift) {
            // A lifted sink sits at the entry's call to a same-file helper;
            // its site names the helper's sink through the call chain.
            (
                Instr::Call {
                    site,
                    callee: Callee::Local(_),
                    ..
                },
                Some(lift),
            ) if *site == *lift.call_site => {}
            (_, Some(_)) => return Err(Error::InvalidSink),
            (Instr::Call { site, .. }, None) if *site == sink.site => {}
            (
                Instr::Unsupported {
                    reason: UnsupportedReason::SpreadArgument,
                    ..
                },
                None,
            ) if sink.site.function() == self.function.key() => {}
            _ => return Err(Error::InvalidSink),
        }
        let mut causes = BTreeSet::new();
        // Unknown control flow applies even to supplied sites outside VN's RPO.
        for block in self.function.blocks() {
            if let Terminator::Unknown(reason) = block.terminator() {
                causes.insert(reason.unknown_cause());
            }
        }
        for entry in self.policy.entrypoints().iter().filter(|_| !resolved_entry) {
            let (EntryTarget::Symbol(name) | EntryTarget::Export(name)) = &entry.target;
            if entry.file == *self.function.key().repo_path()
                && name == self.function.key().qualified_symbol()
                && entry.principal == sink.principal
                && entry.unsupported_cause().is_some()
            {
                causes.insert(UnknownCause::ContextUnsupported);
            }
        }
        let calls = CallModel::with_summaries(self.policy, self.summaries);
        let class = match instr {
            Instr::Call { callee, .. } => calls.classify(callee),
            _ => CallClass::Opaque,
        };
        if class.needs_context() {
            causes.insert(UnknownCause::ContextUnsupported);
        }
        if !causes.is_empty() {
            return verdict::unknown(self, causes);
        }
        // A synthetic descriptor may rely only on the projections actually
        // available in the IR. A declared field role is itself a field read.
        let explicit = resolved_entry || matches!(class, CallClass::Explicit(_));
        let projection = match &sink.resource {
            Resource::Argument {
                index,
                field: Some(field),
            } if explicit => Some(crate::vn::Projection {
                at: sink.at,
                index: *index,
                field: Field::new(field),
            }),
            _ => None,
        };
        let analysis = match must::with_principal(
            self.function,
            self.policy,
            limits.transfers,
            limits.max_finally_contexts,
            Some(&sink.principal),
            owner.map(std::slice::from_ref).unwrap_or_default(),
            projection,
            Some(&sink.resource),
            indexed.as_ref().map(|call| call.loader_spreads),
            self.summaries,
        ) {
            Ok(analysis) => analysis,
            Err(cause) => return verdict::unknown(self, [cause]),
        };
        let Some(state) = analysis.before(Point::Instr(sink.at)) else {
            return verdict::unknown(self, [UnknownCause::UnsupportedConstruct]);
        };
        // A lifted sink is decided by the same code as a local sink, on the
        // caller's facts at the call after the helper's kills, plus the
        // facts the helper establishes before its sink.
        let array = indexed.and_then(|call| call.array);
        let Some(lift) = lift else {
            return self.confirm(|loaded_only| {
                self.decide(
                    &calls,
                    &analysis,
                    state,
                    array,
                    None,
                    limits,
                    force,
                    joins_reference,
                    owner,
                    loaded_only,
                )
            });
        };
        let lifted = match lifted_state(&analysis, self.function, &calls, sink.at, lift.lifted) {
            Ok(lifted) => lifted,
            Err(cause) => return verdict::unknown(self, [cause]),
        };
        let decide = |state: &State, loaded_only| {
            self.decide(
                &calls,
                &analysis,
                state,
                array,
                Some(lift),
                limits,
                force,
                joins_reference,
                // The rows of a helper's read are not known to be the caller's own.
                None,
                loaded_only,
            )
        };
        self.confirm(|loaded_only| {
            let result = decide(&lifted.state, loaded_only)?;
            // A closure of the caller only takes a proof away. It is never a reason for a
            // finding, and it leaves every other answer as it is.
            if result.task.state == TaskState::Resolved(ResolvedClass::EstablishedUnderModel)
                && let Some(reduced) = &lifted.reduced
            {
                let reduced = decide(reduced, loaded_only)?;
                if reduced.task.state != result.task.state {
                    return verdict::unknown(self, [UnknownCause::OpaqueCall]);
                }
                return Ok(reduced);
            }
            Ok(result)
        })
    }

    /// Asks once more after a proof, now without the objects that are not known to come
    /// from a load ([`loaded_tables`]), or from another table than the statement. A check of such an object answers for its content, which
    /// the caller may have written, and not for the stored row with its key. Only a proof
    /// can change here, and only into Unknown.
    fn confirm(
        &self,
        ask: impl Fn(bool) -> Result<Evaluation, Error>,
    ) -> Result<Evaluation, Error> {
        let proof = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
        let result = ask(false)?;
        if result.task.state != proof {
            return Ok(result);
        }
        let second = ask(true)?;
        if second.task.state != proof {
            return self.without_proof(result, UnknownCause::UnboundResource);
        }
        Ok(second)
    }

    /// [`Self::decide_unless_given`], without the proofs whose row was given away.
    #[allow(clippy::too_many_arguments)]
    fn decide(
        &self,
        calls: &CallModel<'_>,
        analysis: &must::Analysis,
        state: &State,
        array: Option<InstrRef>,
        lift: Option<&LiftedCall<'_>>,
        limits: Limits,
        force: bool,
        joins_reference: bool,
        owner: Option<&ParamRole>,
        loaded_only: bool,
    ) -> Result<Evaluation, Error> {
        let ask = |loaded_only| {
            self.decide_unless_given(
                calls,
                analysis,
                state,
                array,
                lift,
                limits,
                force,
                joins_reference,
                owner,
                loaded_only,
            )
        };
        let (result, given) = ask(loaded_only)?;
        if !given {
            return Ok(result);
        }
        // An object that is not known to come from a load is the older reason, see
        // `confirm`, and keeps its cause.
        let proof = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
        let is_loaded = loaded_only || ask(true)?.0.task.state == proof;
        let cause = if is_loaded {
            UnknownCause::MayMutation
        } else {
            UnknownCause::UnboundResource
        };
        self.without_proof(result, cause)
    }

    /// Decides the sink on the facts in `state`, and says whether a proof has to go because
    /// its row was given to a declared call. `owner` is [`IndexedCall::owner`], and only a
    /// sink of the entry itself has one.
    #[allow(clippy::too_many_arguments)]
    fn decide_unless_given(
        &self,
        calls: &CallModel<'_>,
        analysis: &must::Analysis,
        state: &State,
        array: Option<InstrRef>,
        lift: Option<&LiftedCall<'_>>,
        limits: Limits,
        force: bool,
        joins_reference: bool,
        owner: Option<&ParamRole>,
        loaded_only: bool,
    ) -> Result<(Evaluation, bool), Error> {
        let unknown = |cause| Ok((verdict::unknown(self, [cause])?, false));
        let sink = self.sink;
        let own = BoundKey::new(self.policy, &sink.resource);
        let bound = lift.map_or(own.as_ref(), |lift| lift.lifted.key.as_ref());
        let second = loaded_only.then_some(bound);
        let Some((mut goal, mut unsure)) = bind(self, calls, analysis, state, array, second) else {
            return unknown(UnknownCause::UnboundResource);
        };
        if let Some(lift) = lift
            && !lift.lifted.base_candidate
            && let Some(base) = call_arg(self.function, analysis, sink.at, lift.lifted.index)
            && base != goal.resource
        {
            // The helper's sink read the field itself, so a fact on the
            // object does not cover it.
            goal.candidates.remove(&base);
            unsure.remove(&base);
        }
        let mut result =
            verdict::decide(self, analysis, state, &goal, limits, force, joins_reference)?;
        if !unsure.is_empty()
            && result.task.state == TaskState::Resolved(ResolvedClass::StaticCandidate)
        {
            // A check of such an object may be a correct one. Any other missing
            // guard stays a finding.
            goal.candidates.extend(unsure.keys().copied());
            let accepted =
                verdict::decide(self, analysis, state, &goal, limits, force, joins_reference)?;
            if accepted.task.state == TaskState::Resolved(ResolvedClass::EstablishedUnderModel) {
                let result = verdict::unknown(self, unsure.into_values().flatten())?;
                return Ok((result, false));
            }
        }
        if let Some(lift) = lift
            && (lift.lifted.may_inside || lift.lifted.closure_lost)
            && result.task.state == TaskState::Resolved(ResolvedClass::StaticCandidate)
        {
            // The caller's missing path ends at the call. The helper may
            // still establish the requirement before its sink.
            let cause = if lift.lifted.closure_lost {
                UnknownCause::OpaqueCall
            } else {
                UnknownCause::InterproceduralNotSupported
            };
            return unknown(cause);
        }
        let mut owned = false;
        // A read limited to the caller's own rows needs no guard. Only a missing guard is
        // answered here, so an Unknown stays Unknown, also one from the retry above. A
        // StaticCandidate says only that ONE path without an unknown call misses the guard.
        // Other paths may hold such calls. What covers every path is the comparison: value
        // numbers join over all paths, so an id that any path may have changed has another
        // number. For the same reason only the resource itself counts, never a candidate.
        if let Some(path) = owner
            && lift.is_none()
            && result.task.state == TaskState::Resolved(ResolvedClass::StaticCandidate)
            && analysis.values.entry_path(path) == Some(goal.resource)
        {
            goal.candidates = BTreeSet::from([goal.resource]);
            result = verdict::owned_rows(self, analysis, &goal)?;
            owned = true;
        }
        if self.sink.opaque_sql
            && result.task.state == TaskState::Resolved(ResolvedClass::EstablishedUnderModel)
        {
            return unknown(UnknownCause::UnsupportedSql);
        }
        // Last, so that every proof passes here, also one without a check. It only takes a
        // proof away and is no reason for a finding.
        if result.task.state == TaskState::Resolved(ResolvedClass::EstablishedUnderModel) {
            let helper = lift.map(|lift| beside::InHelper {
                waits: lift.lifted.awaits_before,
                whole: lift.whole,
            });
            if beside::may_have_changed(self, calls, analysis, state, &goal, helper, owned) {
                return Ok((
                    self.without_proof(result, UnknownCause::MayMutation)?,
                    false,
                ));
            }
            if !straight::is_straight(self, calls, analysis, state, &goal, owned, lift.is_some()) {
                return Ok((
                    self.without_proof(result, UnknownCause::MayMutation)?,
                    false,
                ));
            }
            if given::may_have_changed(self, calls, analysis, &goal) {
                return Ok((result, true));
            }
        }
        Ok((result, false))
    }
}

/// The frontend binder has already resolved entrypoint identity and
/// handled unsupported and conflicting entry rules.
#[allow(clippy::too_many_arguments)]
pub(crate) fn check_bound(
    function: &FunctionIr,
    policy: &Policy,
    sink: &Sink,
    locations: &Locations,
    inputs: ContentDigest,
    limits: Limits,
    indexed: IndexedCall<'_>,
    summaries: &Summaries,
) -> Result<Evaluation, Error> {
    Context {
        function,
        policy,
        sink,
        locations,
        inputs,
        summaries,
    }
    .run(limits, false, Some(indexed), None)
}

/// A sink inside a same-file helper, stated in the parameters of a function
/// that reaches it (the helper itself, or a helper that calls it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Lifted {
    /// The resource is this parameter, or its `field`, at the function's
    /// entry (no write to it before the sink).
    pub index: u32,
    pub field: Option<String>,
    /// Whether a fact on the parameter itself covers a field resource.
    pub base_candidate: bool,
    /// The key that the resource is bound to, if the sink is a statement.
    pub key: Option<BoundKey>,
    /// Facts that hold at the sink on every path from the function's entry.
    pub inside: Vec<InsideFact>,
    /// Whether anything before the sink may establish a fact, so that a
    /// caller path missing the requirement is not a witness.
    pub may_inside: bool,
    /// Whether some path from the function's entry to the sink suspends.
    pub awaits_before: bool,
    /// Whether something before the sink may run a closure that was kept before the call.
    pub runs_kept_before: bool,
    /// Whether a fact was dropped on the way because such a closure may have run.
    pub closure_lost: bool,
    /// When the write runs, seen from inside the function.
    pub time: WriteTime,
}

/// When the write behind a call runs, if the callee may be asynchronous and start only when
/// its result is awaited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WriteTime {
    /// During the call, or at an `await` that follows at once. Also if nothing uses the
    /// result: then the write ran during the call, or it never runs.
    Call,
    /// The function returns the result at once, so its caller may await it.
    Returned,
    /// Perhaps after something else.
    Later,
}

impl WriteTime {
    /// The same for a write in a helper, seen from the function that calls it at `at`.
    fn seen_from(self, function: &FunctionIr, summaries: &Summaries, at: InstrRef) -> Self {
        match (self, instr_at(function, at)) {
            (Self::Returned, Some(Instr::Call { callee, .. })) => match callee {
                Callee::Local(key) if summaries.starts_at_call(key) => write_time(function, at),
                // Awaiting an asynchronous helper gives its caller the result to await.
                _ => Self::Later,
            },
            (Self::Returned, _) => Self::Later,
            (time, _) => time,
        }
    }
}

/// When a declared sink writes. The key of a SQL statement is a value that the call was
/// given, so nothing changes it later. An object can be changed until the write reads it, and
/// a field such as `row.id` may be an object too.
fn sink_time(function: &FunctionIr, summaries: &Summaries, sink: &Sink) -> WriteTime {
    if summaries.imports_start_at_call() || matches!(sink.resource, Resource::SqlKey { .. }) {
        return WriteTime::Call;
    }
    write_time(function, sink.at)
}

/// See [`WriteTime`]. Every name that may ever hold the result counts, on every path. Testing
/// the result does not start the write; any other use may, or it hands the result on.
fn write_time(function: &FunctionIr, at: InstrRef) -> WriteTime {
    let Some(result) = instr_at(function, at).and_then(Instr::dst) else {
        return WriteTime::Later;
    };
    let next = InstrRef {
        block: at.block,
        index: at.index + 1,
    };
    if matches!(instr_at(function, next), Some(Instr::Await { src: Operand::Local(src), .. }) if *src == result)
    {
        return WriteTime::Call;
    }
    let instrs = || function.blocks().iter().flat_map(|block| block.instrs());
    let mut names = BTreeSet::from([result]);
    let mut known = 0;
    while known < names.len() {
        known = names.len();
        for instr in instrs() {
            if let Instr::Assign {
                dst,
                src: Operand::Local(src),
            } = instr
                && names.contains(src)
            {
                names.insert(*dst);
            }
        }
    }
    let holds = |operand: &Operand| matches!(operand, Operand::Local(name) if names.contains(name));
    let is_used = instrs().any(|instr| match instr {
        Instr::Assign { .. } | Instr::IsNullish { .. } => false,
        Instr::Call { callee, args, .. } => {
            args.iter().any(holds)
                || match callee {
                    Callee::Dynamic(callee) => holds(callee),
                    Callee::Opaque { receiver, .. } => receiver.as_ref().is_some_and(holds),
                    Callee::Import { .. } | Callee::Local(_) => false,
                }
        }
        Instr::Await { src, .. } => holds(src),
        Instr::FieldRead { obj, .. } => holds(obj),
        Instr::FieldWrite { obj, val, .. } => holds(obj) || holds(val),
        Instr::Alloc { kind, .. } => match kind {
            AllocKind::Object => false,
            AllocKind::Array(items) => items.iter().any(holds),
            AllocKind::Closure { captures, .. } => captures.iter().any(|name| names.contains(name)),
        },
        Instr::Unsupported { operands, .. } => operands.iter().any(holds),
    });
    if is_used {
        return WriteTime::Later;
    }
    let mut time = WriteTime::Call;
    for block in function.block_ids() {
        let Some(body) = function.block(block) else {
            return WriteTime::Later;
        };
        match body.terminator() {
            Terminator::Return(Some(value)) if holds(value) => {
                let mut after = body.instrs().iter().skip(next.index as usize);
                if block != at.block || !after.all(|instr| matches!(instr, Instr::Assign { .. })) {
                    return WriteTime::Later;
                }
                time = WriteTime::Returned;
            }
            Terminator::Throw(value) if holds(value) => return WriteTime::Later,
            _ => {}
        }
    }
    time
}

/// A fact that a helper establishes before its sink.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InsideFact {
    pub template: FactTemplate,
    pub triggers: Triggers,
    /// Whether a closure that was kept before the helper's call may run after the fact was
    /// established and before the sink. Also true if that order is not known.
    pub outlived: bool,
}

/// A lifted sink checked at one call in an entry.
pub(crate) struct LiftedCall<'a> {
    pub call_site: &'a SiteKey,
    pub lifted: &'a Lifted,
    /// The same sink without the checks of changed values, see [`Summaries::strict`].
    pub strict: &'a Result<Lifted, UnknownCause>,
    /// Whether the helper's sink is given the resource itself: the policy names an argument
    /// without a field.
    pub whole: bool,
}

/// Decides a lifted sink at an entry's call: `sink.at` is the call,
/// `sink.site` the helper's sink with its chain, and `sink.resource` the
/// lifted argument.
#[allow(clippy::too_many_arguments)]
pub(crate) fn check_lifted(
    function: &FunctionIr,
    policy: &Policy,
    sink: &Sink,
    lift: &LiftedCall<'_>,
    locations: &Locations,
    inputs: ContentDigest,
    indexed: IndexedCall<'_>,
    summaries: &Summaries,
) -> Result<Evaluation, Error> {
    Context {
        function,
        policy,
        sink,
        locations,
        inputs,
        summaries,
    }
    .run(Limits::default(), false, Some(indexed), Some(lift))
}

fn instr_at(function: &FunctionIr, at: InstrRef) -> Option<&Instr> {
    function.block(at.block)?.instrs().get(at.index as usize)
}

fn call_arg(
    function: &FunctionIr,
    analysis: &must::Analysis,
    at: InstrRef,
    index: u32,
) -> Option<ValueId> {
    let Instr::Call { args, .. } = instr_at(function, at)? else {
        return None;
    };
    value_at(
        &analysis.values,
        Point::Instr(at),
        args.get(index as usize)?,
    )
}

/// Whether the call's result is awaited by the very next instruction.
fn directly_awaited(function: &FunctionIr, vn: &ValueNumbering, at: InstrRef) -> bool {
    let Some(def) = vn.instr(at).and_then(|values| values.def) else {
        return false;
    };
    let next = InstrRef {
        block: at.block,
        index: at.index + 1,
    };
    matches!(
        instr_at(function, next),
        Some(Instr::Await { src, .. }) if value_at(vn, Point::Instr(next), src) == Some(def)
    )
}

/// Whether some instruction that can run before `at` (on a path from the
/// function's entry) suspends.
fn suspends_before(function: &FunctionIr, vn: &ValueNumbering, at: InstrRef) -> bool {
    let suspends = |block: veryn_core::ir::BlockId, upto: usize| {
        (0..upto).any(|index| {
            vn.instr(InstrRef {
                block,
                index: index as u32,
            })
            .is_some_and(|values| values.suspends)
        })
    };
    if suspends(at.block, at.index as usize) {
        return true;
    }
    let mut seen = BTreeSet::new();
    let mut work: Vec<_> = vn.cfg().preds(at.block).to_vec();
    while let Some(block) = work.pop() {
        if !seen.insert(block) {
            continue;
        }
        let len = function.block(block).map_or(0, |b| b.instrs().len());
        if suspends(block, len) {
            return true;
        }
        work.extend_from_slice(vn.cfg().preds(block));
    }
    false
}

/// Conservative: any fact at the sink, any other call, or any branch.
fn may_establish_before(function: &FunctionIr, state: &State, at: InstrRef) -> bool {
    if !state.facts.is_empty() || function.blocks().len() > 1 {
        return true;
    }
    function.block_ids().any(|block| {
        function.block(block).is_some_and(|body| {
            body.instrs().iter().enumerate().any(|(index, instr)| {
                matches!(instr, Instr::Call { .. })
                    && InstrRef {
                        block,
                        index: index as u32,
                    } != at
            })
        })
    })
}

/// Whether `instr` may run a closure that was kept before the function was called. The
/// analysis of a helper alone does not know that its caller made one, so this is recorded
/// and decided at the call.
fn may_run_kept(calls: &CallModel<'_>, vn: &ValueNumbering, at: InstrRef, instr: &Instr) -> bool {
    match instr {
        Instr::Call { callee, .. } => {
            crate::vn::CallModel::runs_kept(calls, callee)
                || vn.instr(at).is_none_or(|events| events.opaque_call)
        }
        Instr::Await { .. } | Instr::Unsupported { .. } => true,
        _ => vn.instr(at).is_some_and(|events| events.suspends),
    }
}

/// The blocks from whose end a path can lead to one of `blocks`.
fn leading_to(
    vn: &ValueNumbering,
    blocks: impl IntoIterator<Item = veryn_core::ir::BlockId>,
) -> BTreeSet<veryn_core::ir::BlockId> {
    let mut leading = BTreeSet::new();
    let mut work: Vec<_> = blocks
        .into_iter()
        .flat_map(|block| vn.cfg().preds(block))
        .copied()
        .collect();
    while let Some(block) = work.pop() {
        if leading.insert(block) {
            work.extend_from_slice(vn.cfg().preds(block));
        }
    }
    leading
}

/// Where a closure that was kept before the function was called may run on the way to one
/// point. A loop counts every instruction that some round may run before that point.
/// Computed once for each point, since a function may hold many facts there.
struct KeptBefore<'a> {
    /// The last instruction of each block that may run one.
    last: BTreeMap<veryn_core::ir::BlockId, u32>,
    /// The blocks from whose end a path can lead to such an instruction.
    leading: BTreeSet<veryn_core::ir::BlockId>,
    /// Where each call site stands, and whether the call may run one after its own check.
    places: BTreeMap<&'a SiteKey, Vec<(InstrRef, bool)>>,
}

impl<'a> KeptBefore<'a> {
    fn new(
        function: &'a FunctionIr,
        calls: &CallModel<'_>,
        vn: &ValueNumbering,
        to: InstrRef,
    ) -> Self {
        let ahead = leading_to(vn, [to.block]);
        let mut last = BTreeMap::new();
        let mut places: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for &block in vn.cfg().rpo() {
            let instrs = function.block(block).map_or(&[][..], |b| b.instrs());
            for (index, instr) in (0u32..).zip(instrs) {
                if !ahead.contains(&block) && (block != to.block || index >= to.index) {
                    break;
                }
                let at = InstrRef { block, index };
                let runs = may_run_kept(calls, vn, at, instr);
                if runs {
                    last.insert(block, index);
                }
                if let Instr::Call { site, callee, .. } = instr {
                    // A guard runs a kept closure before its own check, but a helper may
                    // call something else after it.
                    let helper = matches!(calls.classify(callee), CallClass::Summary(_));
                    places.entry(site).or_default().push((at, helper && runs));
                }
            }
        }
        let leading = leading_to(vn, last.keys().copied());
        Self {
            last,
            leading,
            places,
        }
    }

    /// Whether a kept closure may run before the point at all.
    fn any(&self) -> bool {
        !self.last.is_empty()
    }

    /// Whether one may run after a fact with these origins was established. Every origin
    /// counts, because a join needs all of them. An origin that is not a call before the
    /// point has an unknown place.
    fn outlives(&self, origins: &super::Derivations) -> bool {
        let after = |site: &SiteKey| {
            self.places.get(site).is_none_or(|places| {
                places.iter().any(|&(at, own)| {
                    own || self.leading.contains(&at.block)
                        || self
                            .last
                            .get(&at.block)
                            .is_some_and(|&last| last > at.index)
                })
            })
        };
        self.any()
            && origins.keys().any(|origin| match origin {
                OriginKey::Guard(site) | OriginKey::Loader(site) => after(site),
                OriginKey::Join(all) => all.is_empty() || all.iter().any(after),
            })
    }
}

/// A parameter or one field of it, as `(index, field)`.
fn param_field(root: Option<Root>) -> Option<(u32, Option<String>)> {
    match root? {
        Root::Param(index) => Some((index, None)),
        Root::Field(base, field) => match *base {
            Root::Param(index) => Some((index, Some(field.as_str().to_owned()))),
            _ => None,
        },
        Root::Const(_) | Root::Literal(_) => None,
    }
}

/// The analysis a helper's sinks and calls are lifted from: no principal.
pub(crate) fn helper_analysis(
    function: &FunctionIr,
    policy: &Policy,
    projection: Option<crate::vn::Projection>,
    resource: Option<&Resource>,
    summaries: &Summaries,
) -> Result<must::Analysis, UnknownCause> {
    let limits = Limits::default();
    must::with_principal(
        function,
        policy,
        limits.transfers,
        limits.max_finally_contexts,
        None,
        &[],
        projection,
        resource,
        None,
        summaries,
    )
}

/// The requirement of a sink in `function` (a helper), in its parameters.
/// The sink's principal is a placeholder and is not used.
pub(crate) fn describe_sink(
    function: &FunctionIr,
    policy: &Policy,
    sink: &Sink,
    array: Option<InstrRef>,
    summaries: &Summaries,
) -> Result<Lifted, UnknownCause> {
    let projection = match &sink.resource {
        Resource::Argument {
            index,
            field: Some(field),
        } => Some(crate::vn::Projection {
            at: sink.at,
            index: *index,
            field: Field::new(field),
        }),
        _ => None,
    };
    let analysis = helper_analysis(
        function,
        policy,
        projection,
        Some(&sink.resource),
        summaries,
    )?;
    let state = analysis
        .before(Point::Instr(sink.at))
        .ok_or(UnknownCause::UnsupportedConstruct)?;
    if !state.unsupported.is_empty() {
        return Err(UnknownCause::ContextUnsupported);
    }
    let vn = &analysis.values;
    let calls = CallModel::with_summaries(policy, summaries);
    let (value, _, _) = sink
        .resource
        .select(function, &calls, vn, sink.at, array)
        .ok_or(UnknownCause::UnboundResource)?;
    let known = analysis.projections.get(&sink.at);
    let (resource, base) = match &sink.resource {
        Resource::Argument {
            field: Some(field), ..
        } => (
            *known
                .and_then(|known| known.get(&(value, Field::new(field))))
                .ok_or(UnknownCause::UnboundResource)?,
            Some(value),
        ),
        Resource::SqlKey {
            column,
            alternate: false,
            ..
        } => match vn.value_key(value) {
            Some(ValueKey::Proj { base, field, .. })
                if field.as_str() == column
                    && known.and_then(|known| known.get(&(*base, field.clone())))
                        == Some(&value) =>
            {
                (value, Some(*base))
            }
            _ => (value, None),
        },
        Resource::Argument { field: None, .. }
        | Resource::SqlKey {
            alternate: true, ..
        } => (value, None),
    };
    let (index, field) =
        param_field(root_of(vn, resource)).ok_or(UnknownCause::InterproceduralNotSupported)?;
    let base_candidate =
        field.is_some() && base.is_some_and(|base| root_of(vn, base) == Some(Root::Param(index)));
    let kept_before = KeptBefore::new(function, &calls, vn, sink.at);
    Ok(Lifted {
        index,
        field,
        base_candidate,
        key: BoundKey::new(policy, &sink.resource),
        inside: state
            .facts
            .iter()
            .filter_map(|(fact, origins)| {
                Some(InsideFact {
                    template: template(vn, fact)?,
                    triggers: origins.values().flatten().cloned().collect(),
                    outlived: kept_before.outlives(origins),
                })
            })
            .collect(),
        may_inside: may_establish_before(function, state, sink.at),
        awaits_before: suspends_before(function, vn, sink.at),
        runs_kept_before: kept_before.any(),
        closure_lost: false,
        time: sink_time(function, summaries, sink),
    })
}

/// `inner` (the requirement of the callee at `at`) restated in the
/// parameters of `function`, which makes the call.
pub(crate) fn compose(
    function: &FunctionIr,
    policy: &Policy,
    analysis: &must::Analysis,
    at: InstrRef,
    inner: &Lifted,
    summaries: &Summaries,
) -> Result<Lifted, UnknownCause> {
    let calls = CallModel::with_summaries(policy, summaries);
    let lifted = lifted_state(analysis, function, &calls, at, inner)?;
    let closure_lost = inner.closure_lost
        || lifted
            .reduced
            .as_ref()
            .is_some_and(|reduced| reduced.facts != lifted.state.facts);
    let state = lifted.reduced.unwrap_or(lifted.state);
    let vn = &analysis.values;
    let arg = call_arg(function, analysis, at, inner.index)
        .ok_or(UnknownCause::InterproceduralNotSupported)?;
    let (index, field, base_candidate) = match (param_field(root_of(vn, arg)), &inner.field) {
        (Some((index, None)), field) => (index, field.clone(), inner.base_candidate),
        (Some((index, Some(field))), None) => (index, Some(field), false),
        _ => return Err(UnknownCause::InterproceduralNotSupported),
    };
    let kept_before = KeptBefore::new(function, &calls, vn, at);
    Ok(Lifted {
        index,
        field,
        base_candidate,
        key: inner.key.clone(),
        inside: state
            .facts
            .iter()
            .filter_map(|(fact, origins)| {
                // The callee holds the fact at its sink on every path, or this function
                // established it before the call and the callee may run something.
                let outlived = !lifted.safe_inside.contains(fact)
                    && (inner.runs_kept_before || kept_before.outlives(origins));
                Some(InsideFact {
                    template: template(vn, fact)?,
                    triggers: origins.values().flatten().cloned().collect(),
                    outlived,
                })
            })
            .collect(),
        may_inside: inner.may_inside || may_establish_before(function, &state, at),
        awaits_before: inner.awaits_before || suspends_before(function, vn, at),
        runs_kept_before: inner.runs_kept_before || kept_before.any(),
        closure_lost,
        time: inner.time.seen_from(function, summaries, at),
    })
}

/// What [`lifted_state`] knows at a lifted sink.
struct LiftedState {
    /// The facts if no closure of the caller changes anything.
    state: State,
    /// The facts that are left if a closure of the caller may run in the helper. `None` if
    /// there is no such closure at the call.
    reduced: Option<State>,
    /// Facts of the helper that a closure kept before the call cannot outlive.
    safe_inside: BTreeSet<FactKey>,
}

/// The facts at a lifted sink reached through the call at `at`: the
/// caller's facts before the call, minus what the whole call may kill
/// (a superset of the helper's effects before its sink), plus the facts the
/// helper establishes before its sink. If the helper suspends before its
/// sink and the call is not awaited at once, the caller's later code may
/// run first, so nothing is known. The same holds if the helper may start only
/// when it is awaited: the facts at the call are then not those at its start.
fn lifted_state(
    analysis: &must::Analysis,
    function: &FunctionIr,
    calls: &CallModel<'_>,
    at: InstrRef,
    lifted: &Lifted,
) -> Result<LiftedState, UnknownCause> {
    let vn = &analysis.values;
    let state = analysis
        .before(Point::Instr(at))
        .ok_or(UnknownCause::UnsupportedConstruct)?;
    let Some(Instr::Call {
        site, callee, args, ..
    }) = instr_at(function, at)
    else {
        return Err(UnknownCause::UnsupportedConstruct);
    };
    let starts_at_call = calls.starts_at_call(callee);
    if (lifted.awaits_before || !starts_at_call) && !directly_awaited(function, vn, at) {
        return Err(UnknownCause::InterproceduralNotSupported);
    }
    let mut events = vn
        .instr(at)
        .cloned()
        .ok_or(UnknownCause::UnsupportedConstruct)?;
    if lifted.awaits_before {
        // The caller awaits the call at once (checked above), so while the
        // helper is suspended other code may mutate whatever the caller's
        // own await of the call clobbers.
        let next = InstrRef {
            block: at.block,
            index: at.index + 1,
        };
        let after = vn.instr(next).ok_or(UnknownCause::UnsupportedConstruct)?;
        events.clobbered.extend(after.clobbered.iter().copied());
        events.suspends = true;
    }
    let (given, kept) = (events.given_closure, events.after_kept);
    let all_events = events.clone();
    // Value numbering treats an asynchronous helper that lets an argument
    // escape as opaque, since its effects may land after the call returns.
    // Before its sink the helper mutates nothing when its summary has no
    // writes and no unknown clobber and it does not suspend first.
    if let CallClass::Summary(summary) = calls.classify(callee)
        && !summary.is_unknown()
        && summary.writes.is_empty()
        && !summary.clobbers_escaped
        && !lifted.awaits_before
    {
        events.clobbered.clear();
        events.field_writes.clear();
        events.suspends = false;
    }
    let left = |events: &crate::vn::InstrValues| {
        let mut out = state.clone();
        out.facts.retain(|fact, origins| {
            origins.retain(|_, triggers| !killed(vn, events, fact, triggers));
            !origins.is_empty()
        });
        out
    };
    let mut out = left(&events);
    // The helper was analyzed alone. It does not know that its caller made a closure, so
    // what that closure can change is taken away here, with the effects that value
    // numbering gave the call. One among the inputs always counts as run.
    let runs_closure = given || kept && lifted.runs_kept_before;
    let mut reduced =
        (given || kept).then(|| left(if runs_closure { &all_events } else { &events }));
    let mut safe_inside = BTreeSet::new();
    // Fact origins name the call; only a summarized helper call can be one.
    if !matches!(calls.classify(callee), CallClass::Summary(_)) {
        return Ok(LiftedState {
            state: out,
            reduced,
            safe_inside,
        });
    }
    let known = analysis.projections.get(&at);
    for fact in &lifted.inside {
        let bound = fact
            .template
            .args
            .iter()
            .map(|root| instantiate(vn, known, at, args, root))
            .collect::<Option<Vec<_>>>();
        let Some(bound) = bound else {
            continue;
        };
        // The helper made this check about its parameters. It does not know what this
        // function did to the arguments before the call.
        let equal = fact.template.predicate == super::PredicateKind::Equal;
        if bound
            .iter()
            .any(|arg| analysis.judge.is_stale(vn, at, arg, equal))
        {
            continue;
        }
        let key = FactKey {
            predicate: fact.template.predicate.clone(),
            args: bound,
        };
        let credit = |state: &mut State| {
            state
                .facts
                .entry(key.clone())
                .or_default()
                .insert(OriginKey::Guard(site.clone()), fact.triggers.clone());
        };
        // The check that established the fact may itself run a closure it was given.
        if let Some(reduced) = &mut reduced
            && !given
            && !(kept && fact.outlived)
        {
            credit(reduced);
        }
        if !given && !fact.outlived {
            safe_inside.insert(key.clone());
        }
        credit(&mut out);
    }
    Ok(LiftedState {
        state: out,
        reduced,
        safe_inside,
    })
}

fn instantiate(
    vn: &ValueNumbering,
    known: Option<&super::transfer::Projections>,
    at: InstrRef,
    args: &[Operand],
    root: &Root,
) -> Option<super::Argument> {
    match root {
        Root::Literal(atom) => Some(Const(atom.clone())),
        Root::Const(value) => vn.lookup(&ValueKey::Const(value.clone())).map(Value),
        Root::Param(index) => value_at(vn, Point::Instr(at), args.get(*index as usize)?).map(Value),
        Root::Field(base, field) => {
            let Some(Value(base)) = instantiate(vn, known, at, args, base) else {
                return None;
            };
            known?.get(&(base, field.clone())).copied().map(Value)
        }
    }
}

/// Evaluate the obligation, skipping DM when MUST has a proof.
pub fn check(
    function: &FunctionIr,
    policy: &Policy,
    sink: &Sink,
    locations: &Locations,
    inputs: ContentDigest,
    limits: Limits,
) -> Result<Evaluation, Error> {
    Context {
        function,
        policy,
        sink,
        locations,
        inputs,
        summaries: &NO_SUMMARIES,
    }
    .run(limits, false, None, None)
}

/// Independently solve DM even for a MUST proof, for invariant checking.
pub fn check_with_dm(
    function: &FunctionIr,
    policy: &Policy,
    sink: &Sink,
    locations: &Locations,
    inputs: ContentDigest,
    limits: Limits,
) -> Result<Evaluation, Error> {
    Context {
        function,
        policy,
        sink,
        locations,
        inputs,
        summaries: &NO_SUMMARIES,
    }
    .run(limits, true, None, None)
}

/// [`check`] (or [`check_with_dm`] if `dm`) with the facts of `summaries`, as a
/// checker with a whole file has them. For test harnesses only.
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn check_with_summaries(
    function: &FunctionIr,
    policy: &Policy,
    sink: &Sink,
    locations: &Locations,
    inputs: ContentDigest,
    limits: Limits,
    summaries: &Summaries,
    dm: bool,
) -> Result<Evaluation, Error> {
    Context {
        function,
        policy,
        sink,
        locations,
        inputs,
        summaries,
    }
    .run(limits, dm, None, None)
}

/// Checks that sinks reached before a finalizer is entered get identical
/// verdicts and witnesses whether or not the function has shared cleanup.
#[cfg(test)]
mod finally_placeholder_tests {
    use super::*;
    use veryn_core::{
        id::{RepoPath, SemanticKey, SiteKind},
        ir::{Callee, FunctionBuilder, PendingKind},
        task::{ResolvedClass, TaskState},
    };
    #[test]
    fn finally_placeholder_bound() {
        let policy = crate::policy::parse("schema_version = 0").unwrap();
        let file = RepoPath::new("example").unwrap();
        let key = SemanticKey::new(file.clone(), "f", 0).unwrap();
        for cleanup in [false, true] {
            let mut b = FunctionBuilder::new(key.clone());
            b.param("a");
            let x = b.param("x");
            let block = b.entry();
            let mut locations = Locations::new();
            let loc = Location::new(
                file.clone(),
                1u32.try_into().unwrap(),
                1u32.try_into().unwrap(),
            );
            let mut descriptors = Vec::new();
            for index in 0..2 {
                let site = SiteKey::new(key.clone(), SiteKind::Call, "s", index);
                let dst = b.temp();
                b.push(
                    block,
                    Instr::Call {
                        dst,
                        site: site.clone(),
                        callee: Callee::Import {
                            specifier: "opaque".into(),
                            imported_name: "s".into(),
                            member_path: vec![],
                        },
                        args: vec![Operand::Local(x)],
                    },
                );
                let at = InstrRef { block, index };
                locations.insert(Point::Instr(at), loc.clone());
                descriptors.push(Sink {
                    site,
                    at,
                    principal: ParamRole {
                        index: 0,
                        fields: Vec::new(),
                    },
                    action: "test".into(),
                    resource: Resource::Argument {
                        index: 0,
                        field: None,
                    },
                    opaque_sql: false,
                });
            }
            if cleanup {
                let body = b.block();
                let resume = b.block();
                let f = b.finalizer(body, [body]);
                b.enter_finally(block, f, PendingKind::Return, resume)
                    .exit_finally(body, f)
                    .terminate(resume, Terminator::Return(None));
            } else {
                b.terminate(block, Terminator::Return(None));
            }
            let ir = b.finish().unwrap();
            for id in ir.block_ids() {
                locations.insert(Point::Terminator(id), loc.clone());
            }
            for descriptor in descriptors {
                let task = check_bound(
                    &ir,
                    &policy,
                    &descriptor,
                    &locations,
                    ContentDigest::snapshot("test"),
                    Limits::default(),
                    IndexedCall {
                        loader_spreads: &BTreeMap::new(),
                        array: None,
                        joins_reference: false,
                        owner: None,
                    },
                    &NO_SUMMARIES,
                )
                .unwrap()
                .task;
                // Identical with and without cleanup: both sinks run
                // before the finalizer is entered.
                let witness = task
                    .ledger
                    .evidence_log()
                    .next()
                    .unwrap()
                    .body()
                    .path_witness
                    .clone()
                    .map(|w| w.steps.into_iter().map(|s| s.note).collect::<Vec<_>>());
                if descriptor.at.index == 0 {
                    assert_eq!(witness, Some(vec!["no derivation for x#0".to_owned()]));
                    assert_eq!(
                        task.state,
                        TaskState::Resolved(ResolvedClass::StaticCandidate)
                    );
                } else {
                    assert_eq!(witness, None);
                    assert_eq!(
                        task.state,
                        TaskState::Unknown(vec![UnknownCause::OpaqueCall])
                    );
                }
            }
        }
    }
}
