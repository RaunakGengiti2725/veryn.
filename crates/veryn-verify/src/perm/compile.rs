//! Compile one supplied IR sink. Sink discovery, SQL parsing and source
//! mapping belong to callers. Only the stable binding participates in identity.

use std::collections::{BTreeMap, BTreeSet};

use veryn_core::evidence::{CheckerIdError, EvidenceItemError, Location, UnknownCause};
use veryn_core::fact::PredicateKind;
use veryn_core::id::{ContentDigest, SiteKey};
use veryn_core::ir::{
    AllocKind, Field, FunctionIr, Instr, InstrRef, LocalId, Operand, Point, Terminator,
    UnsupportedReason,
};
use veryn_core::task::{Obligation, RecordError, Requirement, StableRequirement, VerificationTask};

use super::transfer::{CallClass, CallModel, value_at};
use super::{
    Argument::{Const, Value},
    FactKey, State, dm, must, verdict,
};
use crate::budget::Limits;
use crate::interproc::{NO_SUMMARIES, Summaries};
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
        Resource::SqlKey { column, .. } => {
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
    for fact in state.facts.keys() {
        if fact.predicate == PredicateKind::Equal
            && let [Value(a), Value(b)] = fact.args.as_slice()
        {
            if *a == resource {
                candidates.insert(*b);
            }
            if *b == resource {
                candidates.insert(*a);
            }
        }
    }
    Some(Goal {
        read: (at, local),
        principal,
        resource,
        candidates,
        action: &sink.action,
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
    ) -> Result<Evaluation, Error> {
        let resolved_entry = indexed.is_some();
        let sink = self.sink;
        let instr = self
            .function
            .block(sink.at.block)
            .and_then(|block| block.instrs().get(sink.at.index as usize))
            .ok_or(Error::InvalidSink)?;
        match instr {
            Instr::Call { site, .. } if *site == sink.site => {}
            Instr::Unsupported {
                reason: UnsupportedReason::SpreadArgument,
                ..
            } if sink.site.function() == self.function.key() => {}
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
        let Some(goal) = bind(
            self,
            &calls,
            &analysis,
            state,
            indexed.and_then(|call| call.array),
        ) else {
            return verdict::unknown(self, [UnknownCause::UnboundResource]);
        };
        verdict::decide(self, &analysis, state, &goal, limits, force)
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
    .run(limits, false, Some(indexed))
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
    .run(limits, false, None)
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
    .run(limits, true, None)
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
