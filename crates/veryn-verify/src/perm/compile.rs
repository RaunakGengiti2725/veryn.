//! Compile one supplied IR sink. Sink discovery, SQL parsing and source
//! mapping belong to callers. Only the stable binding participates in identity.

use std::collections::{BTreeMap, BTreeSet};

use veryn_core::evidence::{CheckerIdError, EvidenceItemError, Location, UnknownCause};
use veryn_core::fact::PredicateKind;
use veryn_core::id::{ContentDigest, SiteKey};
use veryn_core::ir::{
    AllocKind, Callee, Field, FunctionIr, Instr, InstrRef, LocalId, Operand, Point, Terminator,
    UnsupportedReason,
};
use veryn_core::task::{
    Obligation, RecordError, Requirement, ResolvedClass, StableRequirement, TaskState,
    VerificationTask,
};

use super::transfer::{CallClass, CallModel, killed, value_at};
use super::{
    Argument::{Const, Value},
    FactKey, OriginKey, State, Triggers, dm, must, verdict,
};
use crate::budget::Limits;
use crate::interproc::summary::{root_of, template};
use crate::interproc::{FactTemplate, NO_SUMMARIES, Root, Summaries};
use crate::policy::{EntryTarget, Loader, ParamRole, Policy, PolicyRule};
use crate::vn::{ValueId, ValueKey, ValueNumbering};

pub type Locations = BTreeMap<Point, Location>;

/// Diagnostic metadata only. The flag means a spread can shift the key.
pub(crate) type LoaderSpreads<'a> = BTreeMap<SiteKey, (&'a Loader, bool)>;

/// Only frontend calls have syntax provenance. For real SQL calls the
/// params argument is an array, not the synthetic IR's preselected key.
pub(crate) struct IndexedCall<'a> {
    pub loader_spreads: &'a LoaderSpreads<'a>,
    pub array: Option<InstrRef>,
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
    /// built-in lists. A guard on the key does not cover that code, so the
    /// sink is never proven.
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

fn bind<'a>(
    cx: &Context<'a>,
    calls: &CallModel<'_>,
    analysis: &must::Analysis,
    state: &State,
    array: Option<InstrRef>,
) -> Option<Goal<'a>> {
    let sink = cx.sink;
    let vn = &analysis.values;
    let principal = match &sink.principal.field {
        None => vn.param(sink.principal.index)?,
        Some(field) => vn.lookup(&ValueKey::Proj {
            base: vn.param(sink.principal.index)?,
            field: Field::new(field),
            epoch: crate::vn::Epoch::Entry,
        })?,
    };
    let (value, at, local) = sink
        .resource
        .select(cx.function, calls, vn, sink.at, array)?;
    let mut candidates = BTreeSet::new();
    let resource = match &sink.resource {
        Resource::Argument {
            field: Some(field), ..
        } => {
            candidates.insert(value);
            *analysis
                .projections
                .get(&sink.at)?
                .get(&(value, Field::new(field)))?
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
                candidates.insert(*base);
            }
            value
        }
        _ => value,
    };
    candidates.insert(resource);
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
    // resource candidate, as the key's own base is above, provided nothing in
    // the function can change that row's key (see `row_key_is_stable`). One
    // step only: no second hop over Equal and no Argument resources.
    if let Resource::SqlKey { column, .. } = &sink.resource {
        for &partner in &partners {
            if let Some(ValueKey::Proj {
                base,
                field,
                epoch: crate::vn::Epoch::Entry,
            }) = vn.value_key(partner)
                && field.as_str() == column
                && row_key_is_stable(cx.function, vn, *base, field)
            {
                candidates.insert(*base);
            }
        }
    }
    candidates.extend(partners);
    Some(Goal {
        read: (at, local),
        principal,
        resource,
        candidates,
        action: &sink.action,
    })
}

/// Whether no instruction of the function can change `base.field`: none
/// clobbers `base` and none writes `(base, field)`. This is the event
/// predicate that retires a current projection in the transfer
/// (`clobbered` or `field_writes`), applied to every reachable instruction
/// rather than to one path, so it over-approximates the writes on any path to
/// the sink. It does not depend on the policy's Equal invalidation triggers.
fn row_key_is_stable(
    function: &FunctionIr,
    vn: &ValueNumbering,
    base: ValueId,
    field: &Field,
) -> bool {
    vn.cfg().rpo().iter().all(|&block| {
        (0..function.blocks()[block.index()].instrs().len()).all(|index| {
            let at = InstrRef {
                block,
                index: index as u32,
            };
            vn.instr(at).is_none_or(|events| {
                !events.clobbered.contains(&base)
                    && !events.field_writes.contains(&(base, field.clone()))
            })
        })
    })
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

    fn run(
        &self,
        limits: Limits,
        force: bool,
        indexed: Option<IndexedCall<'_>>,
        lift: Option<&LiftedCall<'_>>,
    ) -> Result<Evaluation, Error> {
        let resolved_entry = indexed.is_some();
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
        let substituted;
        let state = match lift {
            None => state,
            Some(lift) => {
                match lifted_state(&analysis, self.function, &calls, sink.at, lift.lifted) {
                    Ok(lifted) => {
                        substituted = lifted;
                        &substituted
                    }
                    Err(cause) => return verdict::unknown(self, [cause]),
                }
            }
        };
        let Some(mut goal) = bind(
            self,
            &calls,
            &analysis,
            state,
            indexed.and_then(|call| call.array),
        ) else {
            return verdict::unknown(self, [UnknownCause::UnboundResource]);
        };
        if let Some(lift) = lift
            && !lift.lifted.base_candidate
            && let Some(base) = call_arg(self.function, &analysis, sink.at, lift.lifted.index)
            && base != goal.resource
        {
            // The helper's sink read the field itself, so a fact on the
            // object does not cover it.
            goal.candidates.remove(&base);
        }
        let result = verdict::decide(self, &analysis, state, &goal, limits, force)?;
        if let Some(lift) = lift
            && lift.lifted.may_inside
            && result.task.state == TaskState::Resolved(ResolvedClass::StaticCandidate)
        {
            // The caller's missing path ends at the call. The helper may
            // still establish the requirement before its sink.
            return verdict::unknown(self, [UnknownCause::InterproceduralNotSupported]);
        }
        if self.sink.opaque_sql
            && result.task.state == TaskState::Resolved(ResolvedClass::EstablishedUnderModel)
        {
            return verdict::unknown(self, [UnknownCause::UnsupportedSql]);
        }
        Ok(result)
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
    /// Facts that hold at the sink on every path from the function's entry.
    pub inside: Vec<(FactTemplate, Triggers)>,
    /// Whether anything before the sink may establish a fact, so that a
    /// caller path missing the requirement is not a witness.
    pub may_inside: bool,
    /// Whether some path from the function's entry to the sink suspends.
    pub awaits_before: bool,
}

/// A lifted sink checked at one call in an entry.
pub(crate) struct LiftedCall<'a> {
    pub call_site: &'a SiteKey,
    pub lifted: &'a Lifted,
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

fn templates(vn: &ValueNumbering, state: &State) -> Vec<(FactTemplate, Triggers)> {
    state
        .facts
        .iter()
        .filter_map(|(fact, origins)| {
            let triggers = origins.values().flatten().cloned().collect();
            Some((template(vn, fact)?, triggers))
        })
        .collect()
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
    Ok(Lifted {
        index,
        field,
        base_candidate,
        inside: templates(vn, state),
        may_inside: may_establish_before(function, state, sink.at),
        awaits_before: suspends_before(function, vn, sink.at),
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
    let state = lifted_state(analysis, function, &calls, at, inner)?;
    let vn = &analysis.values;
    let arg = call_arg(function, analysis, at, inner.index)
        .ok_or(UnknownCause::InterproceduralNotSupported)?;
    let (index, field, base_candidate) = match (param_field(root_of(vn, arg)), &inner.field) {
        (Some((index, None)), field) => (index, field.clone(), inner.base_candidate),
        (Some((index, Some(field))), None) => (index, Some(field), false),
        _ => return Err(UnknownCause::InterproceduralNotSupported),
    };
    Ok(Lifted {
        index,
        field,
        base_candidate,
        inside: templates(vn, &state),
        may_inside: inner.may_inside || may_establish_before(function, &state, at),
        awaits_before: inner.awaits_before || suspends_before(function, vn, at),
    })
}

/// The facts at a lifted sink reached through the call at `at`: the
/// caller's facts before the call, minus what the whole call may kill
/// (a superset of the helper's effects before its sink), plus the facts the
/// helper establishes before its sink. If the helper suspends before its
/// sink and the call is not awaited at once, the caller's later code may
/// run first, so nothing is known.
fn lifted_state(
    analysis: &must::Analysis,
    function: &FunctionIr,
    calls: &CallModel<'_>,
    at: InstrRef,
    lifted: &Lifted,
) -> Result<State, UnknownCause> {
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
    if lifted.awaits_before && !directly_awaited(function, vn, at) {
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
    let mut out = state.clone();
    out.facts.retain(|fact, origins| {
        origins.retain(|_, triggers| !killed(vn, &events, fact, triggers));
        !origins.is_empty()
    });
    // Fact origins name the call; only a summarized helper call can be one.
    if !matches!(calls.classify(callee), CallClass::Summary(_)) {
        return Ok(out);
    }
    let known = analysis.projections.get(&at);
    for (template, triggers) in &lifted.inside {
        let bound = template
            .args
            .iter()
            .map(|root| instantiate(vn, known, at, args, root))
            .collect::<Option<Vec<_>>>();
        let Some(bound) = bound else {
            continue;
        };
        out.facts
            .entry(FactKey {
                predicate: template.predicate.clone(),
                args: bound,
            })
            .or_default()
            .insert(OriginKey::Guard(site.clone()), triggers.clone());
    }
    Ok(out)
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
                        field: None,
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
