//! A loaded row that is given to a declared call before the statement.
//!
//! A policy says what a declared call does itself. It does not say what a function of the
//! caller does that runs in this call or after it, and such a function can change a row that
//! it can reach. Value numbering does not see that, because neither the function nor the
//! change is in the file. This module is asked after a proof and only takes one away.
//!
//! The row counts as given if it is an argument, or if an argument holds it, as in
//! `query(sql, [row])`. A part of the row can be an object too. It counts only if a declared
//! call is also given a value that may be a function or hold one, and never if it is the key.
//! Such a value comes from the caller, from code that no policy declares, or from outside the
//! function. What a loader or a statement returns is data.
//!
//! In a loop, an earlier round of the statement is a call before it as well. If each round
//! loads its own row, what an earlier round gave away was another row.
//!
//! Not covered: a function that reaches the row without being given it, and an object that
//! the function read from its caller. A guard is asked about the row, so its own arguments
//! do not count.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use veryn_core::ir::{AllocKind, FunctionIr, Instr, InstrRef, Operand, Point, UnsupportedReason};

use super::compile::{Context, Goal, Resource};
use super::must;
use super::transfer::{CallClass, CallModel, value_at};
use crate::policy::Policy;
use crate::vn::{ValueId, ValueKey, ValueNumbering};

struct Given<'a> {
    function: &'a FunctionIr,
    vn: &'a ValueNumbering,
    calls: &'a CallModel<'a>,
    policy: &'a Policy,
    /// What [`Self::path`] answered before.
    paths: RefCell<BTreeMap<ValueId, Rc<BTreeSet<ValueId>>>>,
}

/// Whether a declared call that may run before the statement was given the row that the
/// proof of `goal` rests on.
pub(super) fn may_have_changed(
    cx: &Context<'_>,
    calls: &CallModel<'_>,
    analysis: &must::Analysis,
    goal: &Goal<'_>,
) -> bool {
    let given = Given {
        function: cx.function,
        vn: &analysis.values,
        calls,
        policy: cx.policy,
        paths: RefCell::default(),
    };
    let whole = matches!(cx.sink.resource, Resource::Argument { field: None, .. });
    let rows = given.rows(goal, whole);
    if rows.is_empty() {
        return false;
    }
    let all = given.before(cx.sink.at, None).unwrap_or_default();
    let since = given
        .load(&rows)
        .and_then(|load| given.before(cx.sink.at, Some(load)));
    let is_key = |value| value == goal.resource || goal.candidates.contains(&value);
    let part = |value: ValueId| {
        let is_part = |name: &ValueId| {
            matches!(given.vn.value_key(*name), Some(ValueKey::Proj { .. }))
                && !is_key(*name)
                && !given.path(*name).is_disjoint(&rows)
        };
        !is_key(value) && given.names(value).iter().any(is_part)
    };
    let is_row = |value| !given.names(value).is_disjoint(&rows);
    if given.is_given(&all, since.as_deref(), &rows, is_row) {
        return true;
    }
    // A function that was given before the load may still run after it.
    let (foreign, _) = given.holders(&all, |value| given.is_foreign(value));
    given
        .arguments(&all)
        .iter()
        .any(|(value, is_key)| !is_key && foreign.contains(value))
        && given.is_given(&all, since.as_deref(), &rows, part)
}

impl Given<'_> {
    fn instr(&self, at: InstrRef) -> Option<&Instr> {
        self.function
            .block(at.block)?
            .instrs()
            .get(at.index as usize)
    }

    /// The one call that every one of `rows` comes from. None if there may be another, or if
    /// a row can be the one of an earlier round under a name that lives on.
    fn load(&self, rows: &BTreeSet<ValueId>) -> Option<InstrRef> {
        let mut load = None;
        for value in rows
            .iter()
            .flat_map(|row| self.path(*row).iter().copied().collect::<Vec<_>>())
        {
            let at = match self.vn.value_key(value) {
                Some(ValueKey::Proj { .. }) => continue,
                Some(ValueKey::Def(at)) => *at,
                _ => return None,
            };
            match self.instr(at) {
                Some(Instr::Await { .. }) => {}
                Some(Instr::Call { callee, .. })
                    if self.calls.is_load(self.policy, callee)
                        && load.is_none_or(|other| other == at) =>
                {
                    load = Some(at);
                }
                _ => return None,
            }
        }
        load
    }

    /// Every instruction that may run before `sink`, on any path. What only runs after it
    /// cannot have given the row away. With `load`, only what runs since the last time that
    /// `load` ran, and None if there is a path without it.
    fn before(&self, sink: InstrRef, load: Option<InstrRef>) -> Option<Vec<(InstrRef, &Instr)>> {
        let mut found = Vec::new();
        let mut seen = BTreeSet::new();
        let mut pending = vec![(sink.block, sink.index as usize)];
        while let Some((block, end)) = pending.pop() {
            let instrs = self.function.blocks()[block.index()].instrs();
            let start = load
                .filter(|load| load.block == block && (load.index as usize) < end)
                .map(|load| load.index as usize + 1);
            for (index, instr) in instrs[..end].iter().enumerate().skip(start.unwrap_or(0)) {
                let index = index as u32;
                found.push((InstrRef { block, index }, instr));
            }
            if start.is_some() {
                continue;
            }
            if load.is_some() && block == self.function.entry() {
                return None;
            }
            for before in self.vn.cfg().preds(block) {
                if seen.insert(*before) {
                    let count = self.function.blocks()[before.index()].instrs().len();
                    pending.push((*before, count));
                }
            }
        }
        Some(found)
    }

    /// Whether a declared call was given a value for which `seed` holds, or an object that
    /// holds one. `since` are the instructions after the load, if there is one load. What
    /// ran before it was given another row, but an object that it was given counts if the
    /// row was put into that object later.
    fn is_given(
        &self,
        all: &[(InstrRef, &Instr)],
        since: Option<&[(InstrRef, &Instr)]>,
        rows: &BTreeSet<ValueId>,
        seed: impl Fn(ValueId) -> bool,
    ) -> bool {
        let any = |before, held: &BTreeSet<ValueId>| {
            let given = self.arguments(before);
            given.iter().any(|(value, _)| held.contains(value))
        };
        let (held, mut older) = self.holders(since.unwrap_or(all), seed);
        if any(since.unwrap_or(all), &held) {
            return true;
        }
        older.retain(|value| !rows.contains(value));
        if since.is_none() || older.is_empty() {
            return false;
        }
        let (held, _) = self.holders(all, |value| !self.path(value).is_disjoint(&older));
        any(all, &held)
    }

    /// The values that `value` may come from without a new object in between. A check or an
    /// assertion may return what it was given.
    fn sources(&self, value: ValueId) -> Vec<ValueId> {
        let at = match self.vn.value_key(value) {
            Some(ValueKey::Phi(..)) => return self.vn.phi_sources(value).collect(),
            Some(ValueKey::Def(at)) => *at,
            _ => return Vec::new(),
        };
        let operands = match self.instr(at) {
            Some(Instr::Await { src, .. }) => std::slice::from_ref(src),
            Some(Instr::Call { callee, args, .. })
                if matches!(
                    self.calls.classify(callee),
                    CallClass::Guard(_) | CallClass::NonGuard(_)
                ) =>
            {
                args.as_slice()
            }
            Some(Instr::Unsupported {
                reason: UnsupportedReason::ComputedRead | UnsupportedReason::Iteration,
                operands,
                ..
            }) => operands.as_slice(),
            _ => return Vec::new(),
        };
        let read = |operand| value_at(self.vn, Point::Instr(at), operand);
        operands.iter().filter_map(read).collect()
    }

    /// The value and every value that it may be another name of.
    fn names(&self, value: ValueId) -> BTreeSet<ValueId> {
        let mut names = BTreeSet::new();
        let mut pending = vec![value];
        while let Some(next) = pending.pop() {
            if names.insert(next) {
                pending.extend(self.sources(next));
            }
        }
        names
    }

    /// The value, every object that it was read from, and what each may be another name of.
    fn path(&self, value: ValueId) -> Rc<BTreeSet<ValueId>> {
        if let Some(path) = self.paths.borrow().get(&value) {
            return Rc::clone(path);
        }
        let mut path = BTreeSet::new();
        let mut pending = vec![value];
        while let Some(next) = pending.pop() {
            if path.insert(next) {
                if let Some(ValueKey::Proj { base, .. }) = self.vn.value_key(next) {
                    pending.push(*base);
                }
                pending.extend(self.sources(next));
            }
        }
        let path = Rc::new(path);
        self.paths.borrow_mut().insert(value, Rc::clone(&path));
        path
    }

    /// The objects that the statement takes its key from. An object counts if a call returned
    /// it, or an object that it was read from, on any path. One that only comes from the
    /// caller does not. `whole` says that the statement is given the object itself. A key
    /// that a call returned is no object.
    fn rows(&self, goal: &Goal<'_>, whole: bool) -> BTreeSet<ValueId> {
        let mut above = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut pending: Vec<_> = goal.candidates.iter().copied().collect();
        pending.push(goal.resource);
        while let Some(next) = pending.pop() {
            if seen.insert(next) {
                if let Some(ValueKey::Proj { base, .. }) = self.vn.value_key(next) {
                    above.extend(self.path(*base).iter());
                }
                pending.extend(self.sources(next));
            }
        }
        if whole {
            above.extend(self.path(goal.resource).iter());
        }
        above.retain(|value| self.path(*value).iter().any(|from| self.is_result(*from)));
        above
    }

    /// Whether the value is what a call returned or what a wait for one gave.
    fn is_result(&self, value: ValueId) -> bool {
        let Some(ValueKey::Def(at)) = self.vn.value_key(value) else {
            return false;
        };
        matches!(
            self.instr(*at),
            Some(Instr::Call { .. } | Instr::Await { .. })
        )
    }

    /// Whether the value may be a function, or an object that holds one, that is not in the
    /// file. The IR has no types, so a text or a number from the same place counts too. A
    /// new kind of value counts until it is named here.
    fn is_foreign(&self, value: ValueId) -> bool {
        self.path(value).iter().any(|from| {
            let at = match self.vn.value_key(*from) {
                // What these come from is in the path as well.
                Some(ValueKey::Const(_) | ValueKey::Proj { .. } | ValueKey::Phi(..)) => {
                    return false;
                }
                Some(ValueKey::Def(at)) => *at,
                _ => return true,
            };
            match self.instr(at) {
                Some(Instr::Call { callee, .. }) => {
                    !self.calls.is_load(self.policy, callee)
                        && !matches!(
                            self.calls.classify(callee),
                            CallClass::Guard(_) | CallClass::NonGuard(_)
                        )
                }
                // `holders` looks at what was put into a new object.
                Some(Instr::Await { .. } | Instr::Alloc { .. } | Instr::IsNullish { .. }) => false,
                Some(Instr::Unsupported { reason, .. }) => !matches!(
                    reason,
                    UnsupportedReason::ComputedRead
                        | UnsupportedReason::Iteration
                        | UnsupportedReason::Operator
                ),
                _ => true,
            }
        })
    }

    /// The arguments for which `seed` holds, all objects that such a value was put into, and
    /// the arguments that were read from such an object, whatever the field. Then the objects
    /// alone, without those that are new each time `before` runs.
    fn holders(
        &self,
        before: &[(InstrRef, &Instr)],
        seed: impl Fn(ValueId) -> bool,
    ) -> (BTreeSet<ValueId>, BTreeSet<ValueId>) {
        let mut held: BTreeSet<ValueId> = BTreeSet::new();
        let mut older: BTreeSet<ValueId> = BTreeSet::new();
        let is_new = |value: ValueId| {
            before.iter().any(|(at, instr)| {
                matches!(instr, Instr::Alloc { .. }) && self.def(*at) == Some(value)
            })
        };
        // Only the objects. A field of an argument is not given by that alone.
        let mut objects: BTreeSet<ValueId> = BTreeSet::new();
        loop {
            let count = (held.len(), objects.len());
            for &(at, instr) in before {
                let read = |operand: &Operand| value_at(self.vn, Point::Instr(at), operand);
                let is_held = |held: &BTreeSet<ValueId>, objects: &BTreeSet<ValueId>, operand| {
                    read(operand).is_some_and(|value| {
                        held.contains(&value)
                            || seed(value)
                            || self.sources(value).iter().any(|from| held.contains(from))
                            || !objects.is_disjoint(&self.path(value))
                    })
                };
                let (into, values) = match instr {
                    Instr::FieldWrite { obj, val, .. } => (read(obj), std::slice::from_ref(val)),
                    Instr::Alloc {
                        kind: AllocKind::Array(elements),
                        ..
                    } => (self.def(at), elements.as_slice()),
                    // A literal with a spread or a computed name, among others.
                    Instr::Unsupported {
                        reason, operands, ..
                    } if !matches!(
                        reason,
                        UnsupportedReason::ComputedRead
                            | UnsupportedReason::CapturedRead
                            | UnsupportedReason::Iteration
                            | UnsupportedReason::Operator
                    ) =>
                    {
                        (self.def(at), operands.as_slice())
                    }
                    Instr::Call { args, .. } => {
                        for arg in args {
                            if is_held(&held, &objects, arg) {
                                held.extend(read(arg));
                            }
                        }
                        continue;
                    }
                    _ => continue,
                };
                if values.iter().any(|value| is_held(&held, &objects, value))
                    && let Some(into) = into
                {
                    let path = self.path(into);
                    held.extend(path.iter());
                    objects.extend(path.iter());
                    if !is_new(into) {
                        older.extend(path.iter());
                    }
                }
            }
            if (held.len(), objects.len()) == count {
                return (held, older);
            }
        }
    }

    fn def(&self, at: InstrRef) -> Option<ValueId> {
        self.vn.instr(at).and_then(|values| values.def)
    }

    /// What the declared calls in `before` are given, and whether it is the key that a
    /// loader looks up. The statement itself is among them only if it may run twice.
    fn arguments(&self, before: &[(InstrRef, &Instr)]) -> Vec<(ValueId, bool)> {
        let mut found = Vec::new();
        for &(at, instr) in before {
            let Instr::Call { callee, args, .. } = instr else {
                continue;
            };
            let key = match self.calls.classify(callee) {
                CallClass::Loader(rule) => Some(rule.returns_row.key_arg as usize),
                CallClass::Sink(_) | CallClass::Explicit(_) | CallClass::NonGuard(_) => None,
                CallClass::Guard(_) | CallClass::Summary(_) | CallClass::Opaque => continue,
            };
            for (index, arg) in args.iter().enumerate() {
                if let Some(value) = value_at(self.vn, Point::Instr(at), arg) {
                    found.push((value, key == Some(index)));
                }
            }
        }
        found
    }
}
