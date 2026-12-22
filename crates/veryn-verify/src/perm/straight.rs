//! What may stand between a check and the statement that it allows.
//!
//! The analysis follows the changes that it knows how to follow. This last question does not
//! depend on that: a proof stays only if nothing that can run other code or write a field
//! stands between the check and the statement. It only takes a proof away.
//!
//! OPEN: a read of a field of a parameter, of the user, of the checked object or of a loaded
//! row counts as harmless, although such an object can have an accessor.

use std::collections::BTreeSet;

use veryn_core::fact::PredicateKind;
use veryn_core::id::SiteKey;
use veryn_core::ir::{
    AllocKind, BlockId, Callee, Instr, InstrRef, LocalId, LocalName, Operand, Point, Terminator,
    UnsupportedReason,
};

use super::compile::{Context, Goal};
use super::must::Analysis;
use super::transfer::{CallClass, CallModel, value_at};
use super::{Argument, OriginKey, State};
use crate::vn::{Epoch, ValueId, ValueKey, copies};

/// Whether every way to the statement is harmless from its start on. That is a check that
/// supports the proof, or, for a read of the caller's own rows (`owned`), which needs no
/// check, the entry of the function. `lifted` says that the statement is inside a helper,
/// where the way is not visible.
pub(super) fn is_straight(
    cx: &Context<'_>,
    calls: &CallModel<'_>,
    analysis: &Analysis,
    state: &State,
    goal: &Goal<'_>,
    owned: bool,
    lifted: bool,
) -> bool {
    let checked = state.facts.keys().any(|fact| goal.matches(fact));
    if lifted || !checked && !owned {
        return false;
    }
    let walk = Walk {
        cx,
        calls,
        analysis,
        goal,
    };
    if walk.is_late() {
        return false;
    }
    let mut left = BTreeSet::new();
    if let (at, Some(local)) = goal.read
        && checked
        && walk.is_read(goal.resource)
    {
        left.insert(if at == cx.sink.at {
            Left::Read(local)
        } else {
            Left::Element(at, local)
        });
    }
    walk.back(Way {
        block: cx.sink.at.block,
        end: cx.sink.at.index as usize,
        phase: if checked { Phase::Open } else { Phase::Entry },
        left,
    })
}

/// How far a way back from the statement is.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Phase {
    /// Behind a merge no single check has to hold, so each way still looks for its own.
    Open,
    /// This check of this value holds on all paths to a point that was passed.
    To(InstrRef, ValueId),
    /// The check was passed, but not yet what is left.
    Past,
    /// It goes on to the entry of the function.
    Entry,
}

/// What a way still has to pass, because the check may speak of a later state of the row than
/// the statement, or the other way around.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Left {
    /// The instruction that takes the key of the statement from the local.
    Element(InstrRef, LocalId),
    /// The read of the field that the local holds.
    Read(LocalId),
    /// The wait for the load that links the checked value to the one of the statement.
    Load(InstrRef),
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Way {
    block: BlockId,
    end: usize,
    phase: Phase,
    left: BTreeSet<Left>,
}

struct Walk<'a> {
    cx: &'a Context<'a>,
    calls: &'a CallModel<'a>,
    analysis: &'a Analysis,
    goal: &'a Goal<'a>,
}

impl Walk<'_> {
    /// Whether all ways back from a point come to their start and pass only what is harmless.
    fn back(&self, start: Way) -> bool {
        let mut seen = BTreeSet::new();
        let mut pending = vec![start];
        'ways: while let Some(mut way) = pending.pop() {
            loop {
                if way.phase == Phase::Open
                    && self.checks(&way).into_iter().any(|(check, value)| {
                        let phase = Phase::To(check, value);
                        self.back(Way {
                            phase,
                            ..way.clone()
                        })
                    })
                {
                    continue 'ways;
                }
                if way.end == 0 {
                    break;
                }
                way.end -= 1;
                let at = InstrRef {
                    block: way.block,
                    index: way.end as u32,
                };
                let check = match way.phase {
                    Phase::To(check, value) if check == at => {
                        let used = [self.goal.principal, value, self.goal.resource];
                        if self.is_below_entry(used) && !self.is_quiet_before(check) {
                            return false;
                        }
                        let Some(left) = self.left_at(check, value, &way.left) else {
                            return false;
                        };
                        way.left = left;
                        way.phase = Phase::Past;
                        if way.left.is_empty() {
                            continue 'ways;
                        }
                        continue;
                    }
                    Phase::To(check, _) => Some(check),
                    _ => None,
                };
                let left = way.left.iter().filter_map(|left| self.pass(at, *left));
                way.left = left.collect();
                if way.phase == Phase::Past && way.left.is_empty() {
                    continue 'ways;
                }
                if !self.is_harmless(at, check) {
                    return false;
                }
            }
            if way.block == self.cx.function.entry() {
                let cfg = self.analysis.values.cfg();
                if way.phase == Phase::Entry && cfg.preds(way.block).is_empty() {
                    continue;
                }
                return false;
            }
            let Some(edges) = self.edges(way.block) else {
                return false;
            };
            for block in edges {
                let before = Way {
                    block,
                    end: self.cx.function.blocks()[block.index()].instrs().len(),
                    ..way.clone()
                };
                if seen.insert(before.clone()) {
                    pending.push(before);
                }
            }
        }
        true
    }

    /// The checks of which each one alone supports the proof on all paths to this point, and
    /// what they checked. A helper that checks is none, because what it does after its check
    /// is not visible here.
    fn checks(&self, way: &Way) -> Vec<(InstrRef, ValueId)> {
        let block = way.block;
        let point = if way.end < self.cx.function.blocks()[block.index()].instrs().len() {
            Point::Instr(InstrRef {
                block,
                index: way.end as u32,
            })
        } else {
            Point::Terminator(block)
        };
        let mut found = Vec::new();
        let state = self.analysis.before(point).into_iter();
        for (fact, origins) in state.flat_map(|state| &state.facts) {
            let Some(value) = self.goal.covered(fact) else {
                continue;
            };
            for origin in origins.keys() {
                if let OriginKey::Guard(site) = origin
                    && self.goal.candidates.contains(&value)
                    && let Some(check) = self.call(site).filter(|at| self.is_guard(*at))
                {
                    found.push((check, value));
                }
            }
        }
        found
    }

    fn all(&self) -> impl Iterator<Item = InstrRef> + '_ {
        self.cx.function.block_ids().flat_map(|block| {
            let count = self.cx.function.blocks()[block.index()].instrs().len() as u32;
            (0..count).map(move |index| InstrRef { block, index })
        })
    }

    fn call(&self, site: &SiteKey) -> Option<InstrRef> {
        self.all().find(
            |at| matches!(self.instr(*at), Some(Instr::Call { site: other, .. }) if other == site),
        )
    }

    fn class(&self, at: InstrRef) -> Option<CallClass<'_>> {
        match self.instr(at) {
            Some(Instr::Call { callee, .. }) => Some(self.calls.classify(callee)),
            _ => None,
        }
    }

    fn is_guard(&self, at: InstrRef) -> bool {
        matches!(self.class(at), Some(CallClass::Guard(_)))
    }

    /// Whether no code that is not declared in the policy ran before `check`. It may have
    /// changed an object that the function got from its caller, and it may go on while the
    /// function waits for the check.
    fn is_quiet_before(&self, check: InstrRef) -> bool {
        let cfg = self.analysis.values.cfg();
        let mut seen = BTreeSet::new();
        let mut pending = vec![(check.block, check.index)];
        while let Some((block, end)) = pending.pop() {
            let quiet = (0..end).all(|index| {
                let at = InstrRef { block, index };
                match (self.instr(at), self.class(at)) {
                    (Some(Instr::Call { .. }), Some(class)) => match class {
                        CallClass::Guard(_)
                        | CallClass::Loader(_)
                        | CallClass::Sink(_)
                        | CallClass::Explicit(_) => true,
                        CallClass::NonGuard(rule) => rule.pure,
                        CallClass::Summary(_) | CallClass::Opaque => false,
                    },
                    (Some(Instr::Unsupported { reason, .. }), _) => matches!(
                        reason,
                        UnsupportedReason::CapturedRead
                            | UnsupportedReason::ComputedRead
                            | UnsupportedReason::Iteration
                            | UnsupportedReason::Operator
                    ),
                    // Any other wait lets code run that is not visible here.
                    (Some(Instr::Await { src, .. }), _) => {
                        let call = self.made(Point::Instr(at), src);
                        call.and_then(|call| self.class(call)).is_some()
                    }
                    _ => true,
                }
            });
            if !quiet {
                return false;
            }
            for before in cfg.preds(block) {
                if seen.insert(*before) {
                    let count = self.cx.function.blocks()[before.index()].instrs().len();
                    pending.push((*before, count as u32));
                }
            }
        }
        true
    }

    /// Whether one of the values was read from an object that the function got from its
    /// caller, as in `request.user`. Code that is called before the check may reach that
    /// object through another name. A parameter itself keeps its identity, and a loaded row
    /// is made after the entry. What cannot be followed counts as such a read.
    fn is_below_entry(&self, values: impl IntoIterator<Item = ValueId>) -> bool {
        let vn = &self.analysis.values;
        let mut seen = BTreeSet::new();
        let mut pending: Vec<_> = values.into_iter().map(|id| (id, false)).collect();
        while let Some((id, read)) = pending.pop() {
            if !seen.insert((id, read)) {
                continue;
            }
            let from = match vn.value_key(id) {
                Some(ValueKey::Const(_) | ValueKey::Undef(_)) => continue,
                Some(ValueKey::Param(_) | ValueKey::This) if !read => continue,
                Some(ValueKey::Proj { base, .. }) => {
                    pending.push((*base, true));
                    continue;
                }
                Some(ValueKey::Phi(..)) => {
                    let before = pending.len();
                    pending.extend(vn.phi_sources(id).map(|input| (input, read)));
                    if pending.len() == before {
                        return true;
                    }
                    continue;
                }
                Some(ValueKey::Def(from)) => *from,
                _ => return true,
            };
            let operands = match (self.instr(from), self.class(from)) {
                (Some(Instr::Await { src, .. }), _) => std::slice::from_ref(src),
                (Some(Instr::Call { args, .. }), Some(class)) => match class {
                    CallClass::Guard(_) | CallClass::NonGuard(_) => args.as_slice(),
                    // The row is new. Whether an undeclared call may supply a row at all is
                    // not asked here.
                    _ => continue,
                },
                (Some(Instr::Unsupported { operands, .. }), _) if !operands.is_empty() => {
                    operands.as_slice()
                }
                _ => return true,
            };
            for operand in operands {
                if matches!(operand, Operand::Const(_)) {
                    continue;
                }
                let Some(value) = value_at(vn, Point::Instr(from), operand) else {
                    return true;
                };
                pending.push((value, true));
            }
        }
        false
    }

    /// Whether the statement may run later than its call. That is so if its result is awaited
    /// after something else. In Python the call may only make a coroutine, so there it is
    /// also late if other code gets the result, as in `asyncio.create_task(p)`.
    fn is_late(&self) -> bool {
        let sink = self.cx.sink.at;
        if self.is_used_at_once(sink) {
            return false;
        }
        let Some(result) = self.instr(sink).and_then(Instr::dst) else {
            return true;
        };
        let names = copies(self.cx.function, result);
        let is_name =
            |operand: &Operand| matches!(operand, Operand::Local(local) if names.contains(local));
        let python = self.is_python();
        self.all().filter_map(|at| self.instr(at)).any(|instr| match instr {
            Instr::Await { src, .. } => is_name(src),
            _ if !python => false,
            Instr::Call { callee, args, .. } => {
                args.iter().any(is_name) || matches!(callee, Callee::Dynamic(to) if is_name(to))
            }
            Instr::FieldWrite { val, .. } => is_name(val),
            Instr::Alloc { kind, .. } => match kind {
                AllocKind::Object => false,
                AllocKind::Array(elements) => elements.iter().any(is_name),
                AllocKind::Closure { captures, .. } => {
                    captures.iter().any(|local| names.contains(local))
                }
            },
            Instr::Unsupported {
                reason, operands, ..
            } => {
                let read = matches!(
                    reason,
                    UnsupportedReason::ComputedRead | UnsupportedReason::Operator
                );
                !read && operands.iter().any(is_name)
            }
            _ => false,
        }) || python
            && self.cx.function.blocks().iter().any(|block| {
                matches!(block.terminator(), Terminator::Return(Some(value)) if is_name(value))
            })
    }

    /// Whether the first thing after the call at `call` is to await, to return or to loop
    /// over its result.
    fn is_used_at_once(&self, call: InstrRef) -> bool {
        let mut seen = BTreeSet::new();
        let (mut block, mut index) = (call.block, call.index + 1);
        while seen.insert((block, index)) {
            let at = InstrRef { block, index };
            let is_result = |at, operand| self.made(at, operand) == Some(call);
            match self.instr(at) {
                Some(Instr::Assign { .. }) => index += 1,
                Some(Instr::Await { src, .. }) => return is_result(Point::Instr(at), src),
                Some(Instr::Unsupported {
                    reason: UnsupportedReason::Iteration,
                    operands,
                    ..
                }) => {
                    return operands
                        .iter()
                        .any(|operand| is_result(Point::Instr(at), operand));
                }
                Some(_) => return false,
                None => match self.cx.function.blocks()[block.index()].terminator() {
                    Terminator::Goto(next)
                    | Terminator::Completion { normal: next, .. }
                    | Terminator::Region { normal: next, .. } => (block, index) = (*next, 0),
                    Terminator::Return(Some(value)) => {
                        return is_result(Point::Terminator(block), value);
                    }
                    _ => return false,
                },
            }
        }
        false
    }

    /// What is left behind the check at `check`, which checked `value`. `None` if it is not
    /// known what links that value to the one of the statement.
    fn left_at(
        &self,
        check: InstrRef,
        value: ValueId,
        left: &BTreeSet<Left>,
    ) -> Option<BTreeSet<Left>> {
        let vn = &self.analysis.values;
        let base = |id| match vn.value_key(id) {
            Some(ValueKey::Proj { base, .. }) => Some(*base),
            _ => None,
        };
        // The statement uses a field of the checked object.
        if base(self.goal.resource) == Some(value) {
            return Some(left.clone());
        }
        if value != self.goal.resource {
            let load = self.link(|id| id == value || base(id) == Some(value))?;
            return Some([Left::Load(load)].into());
        }
        // The local in which the check was given the value.
        let args = match self.instr(check) {
            Some(Instr::Call { args, .. }) => args.as_slice(),
            _ => &[],
        };
        let local = args.iter().find_map(|arg| match arg {
            Operand::Local(local) if vn.read(Point::Instr(check), *local) == Some(value) => {
                Some(*local)
            }
            _ => None,
        });
        // Both use the same read.
        if local.is_some_and(|local| left.contains(&Left::Read(local))) {
            return Some(BTreeSet::new());
        }
        let own = local.filter(|_| self.is_read(value)).map(Left::Read);
        Some(left.iter().copied().chain(own).collect())
    }

    /// The wait for the one load that made the key of the statement equal to a value that
    /// `linked` selects.
    fn link(&self, linked: impl Fn(ValueId) -> bool) -> Option<InstrRef> {
        let state = self.analysis.before(Point::Instr(self.cx.sink.at))?;
        let mut sites = state.facts.iter().filter_map(|(fact, origins)| {
            let [Argument::Value(a), Argument::Value(b)] = fact.args.as_slice() else {
                return None;
            };
            let key = self.goal.resource;
            let hit = *a == key && linked(*b) || *b == key && linked(*a);
            (hit && fact.predicate == PredicateKind::Equal).then_some(origins)
        });
        let origins = sites.next()?;
        let mut loads = origins.keys().filter_map(|origin| match origin {
            OriginKey::Loader(site) => Some(site),
            // The same load on all paths of a merge.
            OriginKey::Join(all) if all.len() == 1 => all.first(),
            _ => None,
        });
        let call = self.call(loads.next()?)?;
        if !matches!(self.class(call), Some(CallClass::Loader(_))) {
            return None;
        }
        self.all().find(|at| {
            matches!(self.instr(*at), Some(Instr::Await { src, .. })
                if self.made(Point::Instr(*at), src) == Some(call))
        })
    }

    /// Whether the value was read from a field, on one path at least.
    fn is_read(&self, value: ValueId) -> bool {
        let key = self.analysis.values.value_key(value);
        matches!(key, Some(ValueKey::Proj { .. } | ValueKey::Phi(..)))
    }

    /// What is left before the instruction at `at`.
    fn pass(&self, at: InstrRef, left: Left) -> Option<Left> {
        let Some(instr) = self.instr(at) else {
            return Some(left);
        };
        match left {
            Left::Element(user, local) if user == at => Some(Left::Read(local)),
            Left::Read(local) if instr.dst() == Some(local) => match instr {
                Instr::Assign {
                    src: Operand::Local(from),
                    ..
                } => Some(Left::Read(*from)),
                _ => None,
            },
            Left::Load(load) if load == at => None,
            _ => Some(left),
        }
    }

    fn instr(&self, at: InstrRef) -> Option<&Instr> {
        let block = self.cx.function.block(at.block)?;
        block.instrs().get(at.index as usize)
    }

    /// The instruction that made the value of `operand`.
    fn made(&self, at: Point, operand: &Operand) -> Option<InstrRef> {
        let values = &self.analysis.values;
        match values.value_key(value_at(values, at, operand)?) {
            Some(ValueKey::Def(made)) => Some(*made),
            _ => None,
        }
    }

    /// Whether an instruction can neither run other code nor change an object. This is a list
    /// of what is allowed. An operator is not on it, because it may run a conversion.
    fn is_harmless(&self, at: InstrRef, check: Option<InstrRef>) -> bool {
        match self.instr(at) {
            Some(
                Instr::Assign { .. }
                | Instr::IsNullish { .. }
                | Instr::Alloc {
                    kind: AllocKind::Object | AllocKind::Array(_),
                    ..
                }
                | Instr::Unsupported {
                    reason: UnsupportedReason::CapturedRead,
                    ..
                },
            ) => true,
            Some(Instr::FieldRead { obj, .. }) => {
                value_at(&self.analysis.values, Point::Instr(at), obj)
                    .is_some_and(|object| self.is_plain_object(object))
            }
            Some(Instr::FieldWrite { obj, .. }) => self.is_literal_write(at, obj),
            // Only the wait for the check itself.
            Some(Instr::Await { src, .. }) => check.is_some_and(|check| {
                self.made(Point::Instr(at), src) == Some(check) && self.is_quiet_before(check)
            }),
            _ => false,
        }
    }

    /// Whether the write gives a field to the object literal that is just being made, as in
    /// `{ name }`. It runs no code and changes no other object. A literal is built through
    /// its own temporary, so a later write by a name is none, and a literal with a function
    /// in it, which may be a setter, is not followed.
    fn is_literal_write(&self, at: InstrRef, object: &Operand) -> bool {
        let Operand::Local(object) = object else {
            return false;
        };
        let locals = self.cx.function.locals();
        if !matches!(locals.get(object.index()), Some(LocalName::Temp)) {
            return false;
        }
        for index in (0..at.index).rev() {
            match self.instr(InstrRef { index, ..at }) {
                Some(Instr::Alloc {
                    dst,
                    kind: AllocKind::Object,
                }) if dst == object => return true,
                Some(
                    Instr::Assign { .. }
                    | Instr::IsNullish { .. }
                    | Instr::FieldRead { .. }
                    | Instr::FieldWrite { .. }
                    | Instr::Alloc {
                        kind: AllocKind::Object | AllocKind::Array(_),
                        ..
                    }
                    | Instr::Unsupported {
                        reason: UnsupportedReason::CapturedRead,
                        ..
                    },
                ) => {}
                _ => return false,
            }
        }
        false
    }

    /// Whether the object is the user, the checked one, a parameter, a row of a declared
    /// loader or a part of one. Any other object may have an accessor made in this project.
    fn is_plain_object(&self, object: ValueId) -> bool {
        let vn = &self.analysis.values;
        let mut seen = BTreeSet::new();
        let mut pending = vec![object];
        while let Some(id) = pending.pop() {
            let known = id == self.goal.principal || self.goal.candidates.contains(&id);
            if !seen.insert(id) || known {
                continue;
            }
            match vn.value_key(id) {
                Some(ValueKey::Param(_)) => {}
                Some(ValueKey::Proj { base, epoch, .. }) => {
                    // The function itself may have put another object there.
                    let stored = match epoch {
                        Epoch::Entry => false,
                        Epoch::Write(at) => {
                            matches!(self.instr(*at), Some(Instr::FieldWrite { .. }))
                        }
                        Epoch::Join(_) => true,
                    };
                    if stored {
                        return false;
                    }
                    pending.push(*base);
                }
                Some(ValueKey::Phi(block, _)) => {
                    let mut phis = vn.block(*block).into_iter().flat_map(|b| &b.phis);
                    let Some(phi) = phis.find(|phi| phi.value == id) else {
                        return false;
                    };
                    pending.extend(phi.inputs.iter().map(|input| input.value));
                }
                Some(ValueKey::Def(at)) => match self.instr(*at) {
                    Some(Instr::Await { src, .. }) => {
                        let Some(promise) = value_at(vn, Point::Instr(*at), src) else {
                            return false;
                        };
                        pending.push(promise);
                    }
                    _ if matches!(self.class(*at), Some(CallClass::Loader(_))) => {}
                    _ => return false,
                },
                _ => return false,
            }
        }
        true
    }

    /// The blocks before `block`, if it is entered only by plain branches: not around a loop,
    /// by an exception or through a `finally`.
    fn edges(&self, block: BlockId) -> Option<Vec<BlockId>> {
        let cfg = self.analysis.values.cfg();
        let edges = cfg.preds(block).to_vec();
        let plain = |before: &BlockId| {
            cfg.position(*before) < cfg.position(block)
                && match self.cx.function.blocks()[before.index()].terminator() {
                    Terminator::Goto(_) => true,
                    Terminator::Branch { cond, .. } => self.is_plain_test(*before, cond),
                    Terminator::Completion { unwind, .. } | Terminator::Region { unwind, .. } => {
                        *unwind != block
                    }
                    _ => false,
                }
        };
        (!edges.is_empty() && edges.iter().all(plain)).then_some(edges)
    }

    fn is_python(&self) -> bool {
        let path = self.cx.function.key().repo_path().as_str();
        path.ends_with(".py") || path.ends_with(".pyi")
    }

    /// Whether the test of a branch runs no code. In Python the test of an object may call a
    /// method of it, so there only a constant, a test for null and the result of a guard pass.
    fn is_plain_test(&self, block: BlockId, cond: &Operand) -> bool {
        if !self.is_python() || matches!(cond, Operand::Const(_)) {
            return true;
        }
        let Some(at) = self.made(Point::Terminator(block), cond) else {
            return false;
        };
        match self.instr(at) {
            Some(Instr::IsNullish { .. }) => true,
            Some(Instr::Await { src, .. }) => {
                let call = self.made(Point::Instr(at), src);
                call.is_some_and(|call| self.is_guard(call))
            }
            _ => self.is_guard(at),
        }
    }
}
