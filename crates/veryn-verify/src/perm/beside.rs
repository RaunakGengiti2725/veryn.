//! Code that runs beside the entry point while it waits.
//!
//! A framework gives the same request object to other code too, such as a hook for a timeout
//! or an aborted request. That code may stand in any file and may give the object on, so
//! nothing in the file of the entry point says what it writes. While the entry point waits,
//! any field of an object that it was given can therefore change.
//!
//! Value numbering follows only what the function itself writes and gives away. A field that
//! is read again after a wait keeps its number there. This module is asked after a proof and
//! only takes one away: it looks for a wait between two reads that the proof takes as equal.
//! A value that is saved in a name before the first wait is read once and stays proved. So
//! does everything below a row that the function loaded itself: value numbering follows what
//! the function does with such a row, also when it stores the row in the request.
//!
//! A check that waits itself may read what it was given after that wait. So it must not be
//! given an object that is read from a parameter, also under a name of its own.
//!
//! The walk back from a key ends at an object that the function makes itself, as in
//! `{ id: request.params.id }`. No proof follows a key through such an object today. A
//! change that lets one do so has to follow that read here too.
//!
//! Not covered: a principal that is a parameter itself and changes before a check is over.

use std::collections::{BTreeMap, BTreeSet};

use veryn_core::fact::PredicateKind;
use veryn_core::ir::{BlockId, Field, FunctionIr, Instr, InstrRef, LocalId, Operand, Point};

use super::compile::{Context, Goal, Resource};
use super::transfer::{CallClass, CallModel, value_at};
use super::{OriginKey, State, must};
use crate::policy::GuardKind;
use crate::vn::{ValueId, ValueKey, ValueNumbering};

/// What one step reads of an object that other code may have too.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum What {
    /// The entry point reads this field.
    Field(Field),
    /// A callee is given the object and may read any field below it.
    Below(ValueId),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Read {
    at: InstrRef,
    /// The object, for a field.
    base: Option<ValueId>,
    what: What,
    /// The callee may read after a wait of its own.
    waits: bool,
}

/// How a sink that stands in a helper reads its resource.
#[derive(Clone, Copy, Debug)]
pub(super) struct InHelper {
    /// The helper may wait before its sink.
    pub waits: bool,
    /// The sink is given the resource itself and not a key.
    pub whole: bool,
}

struct Beside<'a> {
    function: &'a FunctionIr,
    vn: &'a ValueNumbering,
    calls: &'a CallModel<'a>,
    /// Every wait of the function, with what may run before it.
    waits: Vec<(InstrRef, Before)>,
}

/// How many instructions of each block may run before a point.
type Before = BTreeMap<BlockId, usize>;

fn runs_before(at: InstrRef, before: &Before) -> bool {
    before
        .get(&at.block)
        .is_some_and(|&end| (at.index as usize) < end)
}

/// Whether other code may have changed what the proof of `goal` rests on. `owned` says that
/// the proof is that of an owner read, which has no check.
pub(super) fn may_have_changed(
    cx: &Context<'_>,
    calls: &CallModel<'_>,
    analysis: &must::Analysis,
    state: &State,
    goal: &Goal<'_>,
    helper: Option<InHelper>,
    owned: bool,
) -> bool {
    let vn = &analysis.values;
    let mut beside = Beside {
        function: cx.function,
        vn,
        calls,
        waits: Vec::new(),
    };
    for block in cx.function.block_ids() {
        for (index, instr) in cx.function.blocks()[block.index()]
            .instrs()
            .iter()
            .enumerate()
        {
            let at = InstrRef {
                block,
                index: index as u32,
            };
            if matches!(instr, Instr::Await { .. }) && vn.block(block).is_some() {
                beside.waits.push((at, beside.before(at)));
            }
        }
    }
    let sink = cx.sink.at;
    let helper_waits = helper.is_some_and(|helper| helper.waits);
    if beside.waits.is_empty() && !helper_waits {
        return false;
    }

    // The objects of which a callee may read the key or the principal by itself.
    let mut holders = BTreeSet::new();
    for &value in goal.candidates.iter().chain([&goal.resource]) {
        holders.extend(beside.above(value));
    }
    let whole = helper.map_or(
        matches!(cx.sink.resource, Resource::Argument { field: None, .. }),
        |helper| helper.whole,
    );
    if whole {
        holders.insert(goal.resource);
    }
    let principal_holders = beside.above(goal.principal);

    let (_, key) = goal.read;
    let mut reads = BTreeSet::new();
    if let Some(key) = key {
        beside.trace(&Operand::Local(key), &mut reads, &mut holders);
    }
    // An owner read compares its key with the principal at entry.
    if owned && reads.iter().any(|read| beside.is_late(read)) {
        return true;
    }
    if whole {
        beside.give(goal.resource, sink, helper_waits, &mut reads);
    } else if let Resource::Argument {
        index,
        field: Some(_),
    } = cx.sink.resource
        && let Some(Instr::Call { args, .. }) = beside.instr(sink)
        && let Some(arg) = args.get(index as usize)
        && let Some(object) = value_at(vn, Point::Instr(sink), arg)
    {
        beside.give(object, sink, helper_waits, &mut reads);
    }

    let mut principal_reads = BTreeSet::new();
    for at in beside.checks(state, goal) {
        let Some(Instr::Call { callee, args, .. }) = beside.instr(at) else {
            continue;
        };
        let waits = if at == sink {
            helper_waits
        } else {
            match calls.classify(callee) {
                CallClass::Guard(guard) => {
                    matches!(
                        guard.kind,
                        GuardKind::AsyncThrows | GuardKind::AsyncReturnsBool
                    ) || beside.is_awaited(at)
                }
                CallClass::Summary(summary) => summary.awaits,
                _ => true,
            }
        };
        for arg in args {
            let Some(value) = value_at(vn, Point::Instr(at), arg) else {
                continue;
            };
            let mut found = BTreeSet::new();
            beside.trace(arg, &mut found, &mut holders);
            if value == goal.principal {
                principal_reads.extend(found.iter().cloned());
                // A name for the user object does not help: other code may change the object
                // itself during any wait up to the end of the check.
                if !principal_holders.is_empty() {
                    beside.give(value, at, waits, &mut principal_reads);
                }
            }
            reads.extend(found);
            if holders.contains(&value) {
                beside.give(value, at, waits, &mut reads);
            }
            if principal_holders.contains(&value) {
                beside.give(value, at, waits, &mut principal_reads);
            }
        }
    }
    // The permission is that of the principal at entry, so the entry is its first read.
    if principal_reads.iter().any(|read| beside.is_late(read)) {
        return true;
    }
    let before_sink = beside.before(sink);
    reads.retain(|read| read.at == sink || runs_before(read.at, &before_sink));
    reads.iter().any(|first| {
        reads.iter().any(|second| {
            beside.same(first, second)
                && (first != second && (first.waits || second.waits)
                    || beside.waits_between(first.at, second.at))
        })
    })
}

impl Beside<'_> {
    fn instr(&self, at: InstrRef) -> Option<&Instr> {
        self.function
            .block(at.block)?
            .instrs()
            .get(at.index as usize)
    }

    /// What may run before `at`, also in an earlier round of a loop.
    fn before(&self, at: InstrRef) -> Before {
        let mut before = Before::from([(at.block, at.index as usize)]);
        let mut seen = BTreeSet::new();
        let mut pending = self.vn.cfg().preds(at.block).to_vec();
        while let Some(block) = pending.pop() {
            if seen.insert(block) {
                before.insert(block, self.function.blocks()[block.index()].instrs().len());
                pending.extend_from_slice(self.vn.cfg().preds(block));
            }
        }
        before
    }

    fn waits_between(&self, first: InstrRef, second: InstrRef) -> bool {
        let before_second = self.before(second);
        self.waits
            .iter()
            .any(|(wait, before)| runs_before(first, before) && runs_before(*wait, &before_second))
    }

    /// Whether the entry point may have waited before this read is over.
    fn is_late(&self, read: &Read) -> bool {
        let before = self.before(read.at);
        read.waits
            || self
                .waits
                .iter()
                .any(|(wait, _)| runs_before(*wait, &before))
    }

    /// The value and every object that it was read from.
    fn path(&self, value: ValueId) -> BTreeSet<ValueId> {
        let mut path = BTreeSet::new();
        let mut pending = vec![value];
        while let Some(next) = pending.pop() {
            if path.insert(next) {
                match self.vn.value_key(next) {
                    Some(ValueKey::Proj { base, .. }) => pending.push(*base),
                    Some(ValueKey::Phi(..)) => pending.extend(self.vn.phi_sources(next)),
                    _ => {}
                }
            }
        }
        path
    }

    /// The objects that the value was read from, without the value itself.
    fn above(&self, value: ValueId) -> BTreeSet<ValueId> {
        let mut above = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut pending = vec![value];
        while let Some(next) = pending.pop() {
            if !seen.insert(next) {
                continue;
            }
            match self.vn.value_key(next) {
                Some(ValueKey::Proj { base, .. }) => above.extend(self.path(*base)),
                Some(ValueKey::Phi(..)) => pending.extend(self.vn.phi_sources(next)),
                _ => {}
            }
        }
        above
    }

    /// Whether two reads may be reads of the same field of the same object. Fields are
    /// compared by name alone, because two paths may lead to one object.
    fn same(&self, first: &Read, second: &Read) -> bool {
        let below = |object: ValueId, read: &Read| {
            let other = match (&read.what, &read.base) {
                (What::Below(other), _) | (_, Some(other)) => *other,
                _ => return true,
            };
            self.path(other).contains(&object)
        };
        match (&first.what, &second.what) {
            (What::Field(first), What::Field(second)) => first == second,
            (What::Below(one), What::Below(other)) => below(*one, second) || below(*other, first),
            (What::Below(object), _) => below(*object, second),
            (_, What::Below(object)) => below(*object, first),
        }
    }

    /// A callee gets `object`. What the function loaded itself is not shared.
    fn give(&self, object: ValueId, at: InstrRef, waits: bool, reads: &mut BTreeSet<Read>) {
        if self.vn.may_be_caller_object(object) {
            reads.insert(Read {
                at,
                base: None,
                what: What::Below(object),
                waits,
            });
        }
    }

    /// The field reads that `operand` comes from. A check may return its argument, so the
    /// walk goes on there, and that argument may hold the key.
    fn trace(
        &self,
        operand: &Operand,
        reads: &mut BTreeSet<Read>,
        holders: &mut BTreeSet<ValueId>,
    ) {
        let mut seen: BTreeSet<LocalId> = BTreeSet::new();
        let mut pending = vec![operand.clone()];
        while let Some(operand) = pending.pop() {
            let Operand::Local(local) = operand else {
                continue;
            };
            if !seen.insert(local) {
                continue;
            }
            for block in self.function.block_ids() {
                if self.vn.block(block).is_none() {
                    continue;
                }
                let instrs = self.function.blocks()[block.index()].instrs();
                for (index, instr) in instrs.iter().enumerate() {
                    if instr.dst() != Some(local) {
                        continue;
                    }
                    let at = InstrRef {
                        block,
                        index: index as u32,
                    };
                    match instr {
                        Instr::Assign { src, .. } | Instr::Await { src, .. } => {
                            pending.push(src.clone());
                        }
                        Instr::FieldRead { obj, field, .. } => {
                            let base = value_at(self.vn, Point::Instr(at), obj);
                            if base.is_none_or(|base| self.vn.may_be_caller_object(base)) {
                                reads.insert(Read {
                                    at,
                                    base,
                                    what: What::Field(field.clone()),
                                    waits: false,
                                });
                            }
                            pending.push(obj.clone());
                        }
                        Instr::Call { callee, args, .. }
                            if matches!(
                                self.calls.classify(callee),
                                CallClass::Guard(_) | CallClass::Summary(_)
                            ) =>
                        {
                            for arg in args {
                                holders.extend(value_at(self.vn, Point::Instr(at), arg));
                                pending.push(arg.clone());
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    /// The calls that the proof rests on: the checks of the goal, and everything that says
    /// two values are equal.
    fn checks(&self, state: &State, goal: &Goal<'_>) -> BTreeSet<InstrRef> {
        let mut sites = BTreeSet::new();
        for (fact, origins) in &state.facts {
            if goal.matches(fact) || fact.predicate == PredicateKind::Equal {
                for origin in origins.keys() {
                    match origin {
                        OriginKey::Guard(site) | OriginKey::Loader(site) => {
                            sites.insert(site);
                        }
                        OriginKey::Join(all) => sites.extend(all),
                    }
                }
            }
        }
        let mut found = BTreeSet::new();
        for block in self.function.block_ids() {
            let instrs = self.function.blocks()[block.index()].instrs();
            for (index, instr) in instrs.iter().enumerate() {
                if matches!(instr, Instr::Call { site, .. } if sites.contains(site)) {
                    found.insert(InstrRef {
                        block,
                        index: index as u32,
                    });
                }
            }
        }
        found
    }

    /// Whether the entry point awaits the result of this call.
    fn is_awaited(&self, call: InstrRef) -> bool {
        let Some(result) = self.vn.instr(call).and_then(|values| values.def) else {
            return true;
        };
        self.waits.iter().any(|(at, _)| {
            matches!(self.instr(*at), Some(Instr::Await { src, .. })
                if value_at(self.vn, Point::Instr(*at), src)
                    .is_none_or(|value| self.path(value).contains(&result)))
        })
    }
}
