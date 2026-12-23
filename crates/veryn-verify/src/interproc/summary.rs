//! Bottom-up summary computation.
//!
//! Each eligible helper is analyzed once, after every helper it calls, with
//! the summaries of those callees in scope. The members of a recursive
//! component are summarized together by a bounded fixpoint ([`super::scc`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use veryn_core::evidence::UnknownCause;
use veryn_core::id::SemanticKey;
use veryn_core::ir::{
    AllocKind, Block, Callee, FunctionCoverage, FunctionIr, Instr, InstrRef, LocalId, LocalName,
    OpaqueReason, Operand, PendingKind, Point, Terminator, UnsupportedReason,
};

use super::{
    BehaviorSummary, Coverage, FactTemplate, MayTemplate, OpaqueReach, OwnWrites, Root, Summaries,
    WrittenFields,
};
use super::{callgraph, scc};
use crate::bind::input::BindingInput;
use crate::budget::{Budget, DEFAULT_MAX_FINALLY_CONTEXTS};
use crate::perm::compile::{gives_own_load, loaded_tables};
use crate::perm::must::{self, Analysis};
use crate::perm::transfer::{CallModel, value_at};
use crate::perm::{Argument, FactKey, Triggers, Unsupported};
use crate::policy::Policy;
use crate::vn::{self, ValueId, ValueKey, ValueNumbering};

/// The key lowering gives a module body.
const MODULE_SYMBOL: &str = "<module>";

/// Whether each function was declared async, by key, as the frontend
/// reports it. A missing entry means the declaration kind is unknown.
pub(crate) type DeclaredAsync = BTreeMap<SemanticKey, bool>;

/// The declarations of a shared-route lowering, keyed like its bodies.
pub(crate) fn shared_declared_async(bodies: &[veryn_lang::shared::lower::Body]) -> DeclaredAsync {
    bodies
        .iter()
        .filter_map(|body| Some((body.ir.key().clone(), body.declared_async?)))
        .collect()
}

/// Summaries for the calls of one Python file. Only a function that is known not to be
/// declared async starts at the call.
pub(crate) fn summarize_file(
    input: &BindingInput<'_>,
    declared_async: &DeclaredAsync,
    policy: &Policy,
    max_scc_iters: u32,
) -> Summaries {
    let functions: Vec<&FunctionIr> = input.functions.values().filter_map(|f| f.ir).collect();
    let mut summaries = summarize(&functions, declared_async, policy, max_scc_iters);
    let starts = functions.iter().map(|function| function.key());
    summaries.set_starts_at_call(
        starts
            .filter(|key| declared_async.get(*key) == Some(&false))
            .cloned()
            .collect(),
    );
    summaries
}

/// Whether calling an eligible helper runs its whole body during the call,
/// so that an exception in the body reaches the call site. Only a helper
/// declared non-async qualifies; an async one is proven not to.
fn runs_to_completion(declared_async: Option<&bool>) -> Option<bool> {
    declared_async.map(|declared| !declared)
}

/// Summaries of the helpers among `functions` (all from one file), keyed
/// by the `Callee::Local` name calls in that file use.
/// `max_scc_iters` bounds the full fixpoint iterations of each recursive
/// component.
pub(crate) fn summarize(
    functions: &[&FunctionIr],
    declared_async: &DeclaredAsync,
    policy: &Policy,
    max_scc_iters: u32,
) -> Summaries {
    let by_key: BTreeMap<&SemanticKey, &FunctionIr> =
        functions.iter().map(|f| (f.key(), *f)).collect();
    // A name declared more than once in a file (a duplicate or conditional
    // declaration) has no single definition a call can be bound to.
    let mut declared: BTreeMap<&str, usize> = BTreeMap::new();
    for key in by_key.keys() {
        *declared.entry(key.qualified_symbol()).or_default() += 1;
    }
    let spread = called_with_spread(functions);
    let nodes: BTreeSet<SemanticKey> = by_key
        .iter()
        .filter(|(key, function)| {
            declared[key.qualified_symbol()] == 1
                && eligible(key, function)
                && !spread.contains(**key)
        })
        .map(|(key, _)| (*key).clone())
        .collect();
    let mut edges: BTreeMap<SemanticKey, BTreeSet<SemanticKey>> = BTreeMap::new();
    for key in &nodes {
        let function = by_key[key];
        for block in function.blocks() {
            for instr in block.instrs() {
                if let Instr::Call {
                    callee: Callee::Local(target),
                    ..
                } = instr
                    && nodes.contains(target)
                {
                    edges.entry(key.clone()).or_default().insert(target.clone());
                }
            }
        }
    }
    // Before any summary, so that a helper that gives a closure away is
    // summarized with the same answer its callers get.
    let mut summaries = inert_only(functions);
    set_load_facts(&mut summaries, functions, policy);
    summaries.set_gives_extra(gives_extra(functions, policy));
    summaries.set_raises_nothing(raises_nothing(&nodes, &by_key));
    let quiet = shrink(&nodes, |key, found| {
        let function = by_key[key];
        let all: BTreeSet<usize> = (0..function.blocks().len()).collect();
        blocks_allowed(function, &all, found)
    });
    let safe = shrink(&nodes, |key, found| {
        let function = by_key[key];
        blocks_allowed(function, &handler_region(function), &quiet) && calls_only(function, found)
    });
    summaries.set_handler_facts(quiet, safe);
    summaries.set_uses_no_objects(uses_no_objects(functions, policy));
    let mut strict = summaries.clone();
    strict.set_leaves_out_changed();
    let components = callgraph::components(&nodes, &edges);
    let recursive = |component: &[SemanticKey]| callgraph::is_recursive(component, &edges);
    let fill = |summaries: &mut Summaries| {
        summarize_components(
            summaries,
            &components,
            &recursive,
            &by_key,
            declared_async,
            policy,
            max_scc_iters,
        );
    };
    fill(&mut summaries);
    // A helper may establish less without some checks, and it may give more away.
    if !summaries.is_empty() {
        fill(&mut strict);
        summaries.set_strict(strict);
    }
    summaries
}

/// Adds the summary of every helper to `summaries`, callees first.
fn summarize_components(
    summaries: &mut Summaries,
    components: &[Vec<SemanticKey>],
    recursive: &dyn Fn(&[SemanticKey]) -> bool,
    by_key: &BTreeMap<&SemanticKey, &FunctionIr>,
    declared_async: &DeclaredAsync,
    policy: &Policy,
    max_scc_iters: u32,
) {
    for component in components {
        if recursive(component) {
            let members: Vec<&FunctionIr> = component.iter().map(|key| by_key[key]).collect();
            for summary in scc::fixpoint(&members, policy, summaries, max_scc_iters) {
                summaries.insert(Callee::Local(summary.key.clone()), summary);
            }
            continue;
        }
        for key in component {
            let (mut summary, values) = summarize_with_values(by_key[key], policy, summaries);
            // Also for an Unknown summary: a helper that returns an awaited row has one,
            // because a caller cannot name the object. This walk reads the body itself.
            // Both sets need the record: a proof has to hold with each of them.
            if let Some(tables) =
                values.and_then(|vn| returns_load(by_key[key], policy, summaries, &vn))
            {
                summaries.add_returns_load(key.clone(), tables);
            }
            // Set before any caller is summarized, so callers compose with it.
            // Only eligible helpers reach this point; the flag never makes a
            // callee eligible, and an Unknown summary keeps no flag.
            if !summary.is_unknown() {
                summary.runs_to_completion = runs_to_completion(declared_async.get(key));
            }
            summaries.insert(Callee::Local(key.clone()), scc::publish(summary));
        }
    }
}

/// The helpers that some call in `functions` gives a spread argument. A summary names the
/// parameters by position, and such a call does not say which argument is at which one. So
/// the helper gets no summary, and all its calls are judged like calls of a helper whose
/// body is not known. A caller with such a call is never complete, so every function is
/// read here, not only the ones that get a summary. The summary of a helper therefore
/// depends on every call in the file and not only on its own body, so a stored summary
/// would have to be keyed on the file.
fn called_with_spread(functions: &[&FunctionIr]) -> BTreeSet<SemanticKey> {
    let mut found = BTreeSet::new();
    for function in functions {
        let spread = vn::spread_locals(function);
        for instr in function.blocks().iter().flat_map(|block| block.instrs()) {
            if let Instr::Call {
                callee: Callee::Local(key),
                args,
                ..
            } = instr
                && vn::has_spread(&spread, args)
            {
                found.insert(key.clone());
            }
        }
    }
    found
}

/// See [`Summaries::gives_extra`]. If two functions share a key, one is enough.
fn gives_extra(functions: &[&FunctionIr], policy: &Policy) -> BTreeSet<SemanticKey> {
    let model = CallModel::new(policy);
    let mut found: BTreeSet<SemanticKey> = BTreeSet::new();
    loop {
        let known = found.len();
        for function in functions {
            let gives = |instr: &Instr| {
                let Instr::Call { callee, args, .. } = instr else {
                    return false;
                };
                matches!(callee, Callee::Local(key) if found.contains(key))
                    || args.iter().enumerate().any(|(index, arg)| {
                        !matches!(arg, Operand::Const(_))
                            && vn::CallModel::keeps_argument(&model, callee, index)
                    })
            };
            if !found.contains(function.key())
                && function
                    .blocks()
                    .iter()
                    .any(|b| b.instrs().iter().any(gives))
            {
                found.insert(function.key().clone());
            }
        }
        if found.len() == known {
            return found;
        }
    }
}

/// See [`Summaries::raises_nothing`]. Starts with every candidate for a summary and takes
/// out what may raise until nothing changes, so a recursive helper is covered too.
fn raises_nothing(
    candidates: &BTreeSet<SemanticKey>,
    functions: &BTreeMap<&SemanticKey, &FunctionIr>,
) -> BTreeSet<SemanticKey> {
    let mut found = candidates.clone();
    loop {
        let left: BTreeSet<SemanticKey> = found
            .iter()
            .filter(|key| body_raises_nothing(functions[*key], &found))
            .cloned()
            .collect();
        if left.len() == found.len() {
            return found;
        }
        found = left;
    }
}

/// Whether the body has no `raise` and no `await` and calls only helpers in `quiet`. This is
/// a list of what is allowed, so a new instruction is never allowed by accident. All blocks
/// count, also those that cannot be reached.
fn body_raises_nothing(function: &FunctionIr, quiet: &BTreeSet<SemanticKey>) -> bool {
    // A `raise` that a handler of the body catches is an assignment to this local.
    let is_exception = |local: LocalId| {
        matches!(
            &function.locals()[local.index()],
            LocalName::Source(name) if name == "#exception"
        )
    };
    function.blocks().iter().all(|block| {
        !matches!(
            block.terminator(),
            Terminator::Throw(_) | Terminator::Unknown(_)
        ) && block.instrs().iter().all(|instr| match instr {
            Instr::Assign { dst, .. } => !is_exception(*dst),
            Instr::Call {
                callee: Callee::Local(key),
                ..
            } => quiet.contains(key),
            Instr::Alloc {
                kind: AllocKind::Closure { func, .. },
                ..
            } => quiet.contains(func),
            Instr::Call {
                callee: Callee::Dynamic(_),
                ..
            } => false,
            Instr::Call { .. }
            | Instr::FieldRead { .. }
            | Instr::FieldWrite { .. }
            | Instr::IsNullish { .. }
            | Instr::Alloc { .. } => true,
            Instr::Await { .. } | Instr::Unsupported { .. } => false,
        })
    })
}

/// See [`Summaries::uses_objects`]. A list of what is allowed. A function joins only after
/// every function of the file that it names, so a recursive one never does.
fn uses_no_objects(functions: &[&FunctionIr], policy: &Policy) -> BTreeSet<SemanticKey> {
    let model = CallModel::new(policy);
    let mut found: BTreeSet<SemanticKey> = BTreeSet::new();
    let once = |key: &SemanticKey| functions.iter().filter(|f| f.key() == key).count() == 1;
    loop {
        let known = found.len();
        for function in functions {
            // To fill an object that the body itself makes is no access to another one.
            let is_new = |operand: &Operand| {
                let Operand::Local(local) = operand else {
                    return false;
                };
                let instrs = function.blocks().iter().flat_map(|block| block.instrs());
                !function.params().contains(local)
                    && instrs
                        .filter(|instr| instr.dst() == Some(*local))
                        .all(|instr| {
                            matches!(
                                instr,
                                Instr::Alloc {
                                    kind: AllocKind::Object | AllocKind::Array(_),
                                    ..
                                }
                            )
                        })
            };
            let passes = |instr: &Instr| match instr {
                Instr::FieldWrite { obj, .. } if is_new(obj) => true,
                Instr::Assign { .. }
                | Instr::Await { .. }
                | Instr::IsNullish { .. }
                | Instr::Alloc {
                    kind: AllocKind::Object | AllocKind::Array(_),
                    ..
                }
                | Instr::Unsupported {
                    reason: UnsupportedReason::Operator | UnsupportedReason::CapturedRead,
                    ..
                } => true,
                Instr::Alloc {
                    kind: AllocKind::Closure { func, .. },
                    ..
                } => found.contains(func),
                Instr::Call {
                    callee: Callee::Local(key),
                    ..
                } => found.contains(key),
                Instr::Call { callee, args, .. } => !(0..args.len())
                    .any(|index| vn::CallModel::checks_argument(&model, callee, index)),
                Instr::FieldRead { .. } | Instr::FieldWrite { .. } | Instr::Unsupported { .. } => {
                    false
                }
            };
            if !found.contains(function.key())
                && once(function.key())
                && function.blocks().iter().all(|block| {
                    !matches!(block.terminator(), Terminator::Unknown(_))
                        && block.instrs().iter().all(passes)
                })
            {
                found.insert(function.key().clone());
            }
        }
        if found.len() == known {
            return found;
        }
    }
}

/// Starts with every candidate and takes out what fails `keeps` until nothing changes, so a
/// recursive helper is covered too.
fn shrink(
    candidates: &BTreeSet<SemanticKey>,
    keeps: impl Fn(&SemanticKey, &BTreeSet<SemanticKey>) -> bool,
) -> BTreeSet<SemanticKey> {
    let mut found = candidates.clone();
    loop {
        let left: BTreeSet<SemanticKey> = found
            .iter()
            .filter(|key| keeps(key, &found))
            .cloned()
            .collect();
        if left.len() == found.len() {
            return found;
        }
        found = left;
    }
}

/// The blocks that may run while the function handles an exception: every block that the
/// entry does not reach when no step fails and nothing is raised, and every `finally` body.
/// A `finally` that runs on the normal path counts too, which only costs precision. The code
/// after a handler is reached without a failure as well, and there no exception is handled
/// any more.
/// Blocks are named by their index in [`FunctionIr::blocks`].
pub(crate) fn handler_region(function: &FunctionIr) -> BTreeSet<usize> {
    let is_exception = |local: &LocalId| {
        matches!(
            &function.locals()[local.index()],
            LocalName::Source(name) if name == "#exception"
        )
    };
    let mut normal = BTreeSet::new();
    let mut work = vec![function.entry()];
    while let Some(at) = work.pop() {
        if !normal.insert(at.index()) {
            continue;
        }
        let Some(block) = function.block(at) else {
            continue;
        };
        // A `raise` that the function catches itself writes the exception slot and jumps to
        // the handler.
        if block
            .instrs()
            .iter()
            .any(|instr| matches!(instr, Instr::Assign { dst, .. } if is_exception(dst)))
        {
            continue;
        }
        match block.terminator() {
            Terminator::Goto(next) => work.push(*next),
            Terminator::Branch { then_, else_, .. } => work.extend([*then_, *else_]),
            Terminator::Region { normal: next, .. }
            | Terminator::Completion { normal: next, .. } => {
                work.push(*next);
            }
            // The continuation after a `finally` that rethrows runs only on a failure.
            Terminator::EnterFinally {
                kind,
                resume,
                entry,
                ..
            } => {
                work.push(*entry);
                if *kind != PendingKind::Throw {
                    work.push(*resume);
                }
            }
            Terminator::ExitFinally { .. }
            | Terminator::Return(_)
            | Terminator::Throw(_)
            | Terminator::Unknown(_) => {}
        }
    }
    let mut region: BTreeSet<usize> = (0..function.blocks().len())
        .filter(|at| !normal.contains(at))
        .collect();
    for finalizer in function.finalizers() {
        region.extend(finalizer.body.iter().map(|at| at.index()));
    }
    region
}

/// Whether every step of `blocks` is one that raises nothing and runs no code that the
/// analysis does not see, calling only helpers in `quiet` with literals. This is a list of
/// what is allowed, so a new instruction is never allowed by accident: in Python almost any
/// step can raise, such as an attribute read, a subscript, an operator or the truth of a value.
/// A typed clause, a bare `raise` and a `finally` around a step that can fail are lowered with
/// an unsupported step. Such a body is partial, so the helper is no candidate for these facts.
fn blocks_allowed(
    function: &FunctionIr,
    blocks: &BTreeSet<usize>,
    quiet: &BTreeSet<SemanticKey>,
) -> bool {
    let is_exception = |local: &LocalId| {
        matches!(
            &function.locals()[local.index()],
            LocalName::Source(name) if name == "#exception"
        )
    };
    function
        .blocks()
        .iter()
        .enumerate()
        .filter(|(at, _)| blocks.contains(at))
        .all(|(_, block)| allowed_while_handling(block, quiet, &is_exception))
}

/// See [`blocks_allowed`].
fn allowed_while_handling(
    block: &Block,
    quiet: &BTreeSet<SemanticKey>,
    is_exception: &dyn Fn(&LocalId) -> bool,
) -> bool {
    let literal = |operand: &Operand| matches!(operand, Operand::Const(_));
    let steps = block.instrs().iter().all(|instr| match instr {
        Instr::Assign { dst, .. } => !is_exception(dst),
        Instr::Call {
            callee: Callee::Local(key),
            args,
            ..
        } => quiet.contains(key) && args.iter().all(literal),
        _ => false,
    });
    steps
        && match block.terminator() {
            Terminator::Goto(_)
            | Terminator::EnterFinally { .. }
            | Terminator::ExitFinally { .. }
            | Terminator::Region { .. }
            | Terminator::Completion { .. }
            | Terminator::Return(None) => true,
            Terminator::Return(Some(value)) => literal(value) || matches!(value, Operand::Local(_)),
            // A user value may run code to say whether it is true.
            Terminator::Branch { cond, .. } => literal(cond),
            Terminator::Throw(_) | Terminator::Unknown(_) => false,
        }
}

/// Whether the function calls no value and only helpers, or closures, of `safe`.
fn calls_only(function: &FunctionIr, safe: &BTreeSet<SemanticKey>) -> bool {
    function.blocks().iter().all(|block| {
        block.instrs().iter().all(|instr| match instr {
            Instr::Call {
                callee: Callee::Local(key),
                ..
            } => safe.contains(key),
            Instr::Call {
                callee: Callee::Dynamic(_),
                ..
            } => false,
            Instr::Alloc {
                kind: AllocKind::Closure { func, .. },
                ..
            } => safe.contains(func),
            _ => true,
        })
    })
}

/// A helper is a candidate only when it has complete IR and is not a
/// module body. Language-level barriers (generators, decorated or rebound
/// names, classes) keep such callees from ever being `Callee::Local` or
/// make their IR partial; see the `summary_ineligible_*` tests.
fn eligible(key: &SemanticKey, function: &FunctionIr) -> bool {
    key.qualified_symbol() != MODULE_SYMBOL && function.coverage() == FunctionCoverage::Complete
}

/// No helper summaries, only which of a file's functions are inert. If two functions
/// share a key, both must be.
pub(crate) fn inert_only(functions: &[&FunctionIr]) -> Summaries {
    let mut inert: BTreeSet<SemanticKey> = functions.iter().map(|f| f.key().clone()).collect();
    for function in functions {
        if !is_inert(function) {
            inert.remove(function.key());
        }
    }
    let (closure_free, passes_on) = closure_free(functions, &inert);
    let mut summaries = Summaries::default();
    // If two functions share a key, neither body is the known one.
    let once = |key: &SemanticKey| functions.iter().filter(|f| f.key() == key).count() == 1;
    let keys = |holds: &dyn Fn(&FunctionIr) -> bool| -> BTreeSet<SemanticKey> {
        functions
            .iter()
            .filter(|function| once(function.key()) && holds(function))
            .map(|function| function.key().clone())
            .collect()
    };
    summaries.set_body_facts(
        keys(&|function| allocates_no_closure(function, &inert, &closure_free)),
        keys(&|function| keeps_captures_in(function, false)),
        keys(&|function| keeps_captures_in(function, true)),
    );
    summaries.set_inert(inert);
    summaries.set_own_writes(own_writes(functions));
    summaries.set_closure_free(closure_free, passes_on);
    summaries
}

/// Only the own-writes table of [`inert_only`], for test harnesses that check one body
/// at a time through [`crate::perm::compile::check_with_summaries`].
#[doc(hidden)]
pub fn own_writes_only(functions: &[&FunctionIr]) -> Summaries {
    let mut summaries = Summaries::default();
    summaries.set_own_writes(own_writes(functions));
    summaries
}

/// See [`Summaries::own_writes`]. Starts with no write and adds what each body does until
/// nothing changes, so a recursive function is covered too.
fn own_writes(functions: &[&FunctionIr]) -> BTreeMap<SemanticKey, OwnWrites> {
    let called: BTreeSet<&str> = functions
        .iter()
        .flat_map(|function| function.blocks())
        .flat_map(|block| block.instrs())
        .filter_map(|instr| match instr {
            Instr::Call {
                callee: Callee::Local(key),
                ..
            } => Some(key.qualified_symbol()),
            _ => None,
        })
        .collect();
    // A call cannot tell two functions of one name apart, so each stands for both.
    // Closures without a name share one too, but no call names them.
    let mut same: BTreeMap<&str, BTreeSet<&SemanticKey>> = BTreeMap::new();
    for function in functions {
        let name = function.key().qualified_symbol();
        if called.contains(name) {
            same.entry(name).or_default().insert(function.key());
        }
    }
    let bodies: Vec<Defs> = functions
        .iter()
        .map(|function| Defs::new(function))
        .collect();
    let mut known: BTreeMap<SemanticKey, OwnWrites> = functions
        .iter()
        .map(|function| (function.key().clone(), OwnWrites::default()))
        .collect();
    loop {
        let mut changed = false;
        for (function, defs) in functions.iter().zip(&bodies) {
            let found = body_writes(function, defs, &known);
            let key = function.key();
            let named = same.get(key.qualified_symbol()).into_iter().flatten();
            for key in named.copied().chain([key]) {
                changed |= known.entry(key.clone()).or_default().join(&found);
            }
        }
        if !changed {
            return known;
        }
    }
}

/// One step of [`own_writes`].
fn body_writes(
    function: &FunctionIr,
    defs: &Defs,
    known: &BTreeMap<SemanticKey, OwnWrites>,
) -> OwnWrites {
    // A constructor makes `this` itself.
    let constructs =
        function.key().qualified_symbol().rsplit("::").next() == Some(super::CONSTRUCTOR);
    let instrs = || function.blocks().iter().flat_map(|block| block.instrs());
    let awaits = instrs().any(|instr| matches!(instr, Instr::Await { .. }));
    // Such a write may run a setter, and a closure of this body may be one.
    let sets_fields = instrs().any(|instr| matches!(instr, Instr::FieldWrite { .. }));
    let of = |key: &SemanticKey| known.get(key).cloned().unwrap_or_else(OwnWrites::unknown);
    let mut found = OwnWrites::default();
    for block in function.blocks() {
        if matches!(block.terminator(), Terminator::Unknown(_)) {
            return OwnWrites::unknown();
        }
        for (index, instr) in block.instrs().iter().enumerate() {
            // Before the body waits, nobody can use the object that it makes. After that a
            // caller may have it, if it was stored before.
            let is_own = |operand: &Operand| {
                constructs && defs.is_this(operand)
                    || defs.own_literal(operand).is_some_and(|made| {
                        !awaits || still_new(function, &block.instrs()[..index], made)
                    })
            };
            let mut add = |object: &Operand, fields: &WrittenFields, values: &[Operand]| {
                if defs.is_param(object) {
                    found.given.join(fields);
                } else if !is_own(object) {
                    found.others.join(fields);
                } else {
                    return;
                }
                found.stores |= !values.iter().all(|value| defs.is_plain(value));
            };
            match instr {
                Instr::FieldWrite { obj, field, val } => {
                    let fields = WrittenFields::Named(BTreeSet::from([field.clone()]));
                    add(obj, &fields, std::slice::from_ref(val));
                }
                Instr::Unsupported {
                    reason, operands, ..
                } => match (reason, operands.first()) {
                    (UnsupportedReason::ComputedWrite, Some(object)) => {
                        add(object, &WrittenFields::Any, &operands[1..]);
                    }
                    // A spread reads the last operand. With two, the first gets the copy.
                    (UnsupportedReason::SpreadArgument, Some(object))
                        if operands.len() == 1 || is_own(object) => {}
                    // As an instruction this is a plain read: a global or imported name,
                    // `this`, `in` or `instanceof`. What is not lowered ends the block.
                    (
                        UnsupportedReason::Expression
                        | UnsupportedReason::CapturedRead
                        | UnsupportedReason::Operator
                        | UnsupportedReason::Iteration
                        | UnsupportedReason::ComputedRead
                        | UnsupportedReason::ComputedCallee,
                        _,
                    ) => {}
                    _ => return OwnWrites::unknown(),
                },
                Instr::Alloc {
                    dst,
                    kind: AllocKind::Closure { func, .. },
                } if !vn::is_only_called(function, *dst) => {
                    let inner = of(func);
                    found.later |= !inner.is_none();
                    found.stores |= inner.stores;
                    if sets_fields {
                        found.others.join(&inner.all());
                    } else {
                        found.closures.join(&inner.all());
                    }
                }
                Instr::Call { callee, args, .. } => {
                    let inner = match callee {
                        Callee::Local(key) => of(key),
                        Callee::Opaque { name, .. } => match name.strip_prefix("new ") {
                            Some(name) => super::constructor_writes(known, name),
                            None => continue,
                        },
                        _ => continue,
                    };
                    found.later |= inner.later && !inner.is_none();
                    found.stores |= inner.stores;
                    found.others.join(&inner.others);
                    if sets_fields {
                        found.others.join(&inner.closures);
                    } else {
                        found.closures.join(&inner.closures);
                    }
                    // A late write may reach an object that is stored only after the call.
                    let left_out = |arg: &Operand| {
                        matches!(arg, Operand::Const(_)) || !inner.later && is_own(arg)
                    };
                    let mut args = args.iter().filter(|arg| !left_out(arg)).peekable();
                    if args.peek().is_some() {
                        if args.all(|arg| defs.is_param(arg)) {
                            found.given.join(&inner.given);
                        } else {
                            found.others.join(&inner.given);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    found.later |= awaits && !found.is_none();
    found
}

/// Where the locals of a body get their values.
struct Defs<'a> {
    /// The instruction that defines a local, or `None` if there is more than one.
    by_local: BTreeMap<LocalId, Option<&'a Instr>>,
    /// The parameters that nothing assigns.
    params: BTreeSet<LocalId>,
}

impl<'a> Defs<'a> {
    fn new(function: &'a FunctionIr) -> Self {
        let mut by_local: BTreeMap<LocalId, Option<&Instr>> = BTreeMap::new();
        // A closure may assign a name that it captures.
        let mut captured = BTreeSet::new();
        for instr in function.blocks().iter().flat_map(|block| block.instrs()) {
            if let Some(dst) = instr.dst() {
                by_local
                    .entry(dst)
                    .and_modify(|known| *known = None)
                    .or_insert(Some(instr));
            }
            if let Instr::Alloc {
                kind: AllocKind::Closure { captures, .. },
                ..
            } = instr
            {
                captured.extend(captures.iter().copied());
            }
        }
        let mut params: BTreeSet<LocalId> = function.params().iter().copied().collect();
        params.retain(|param| !by_local.contains_key(param) && !captured.contains(param));
        by_local.retain(|local, _| !function.params().contains(local) && !captured.contains(local));
        Self { by_local, params }
    }

    /// Whether an operand is a parameter that nothing assigns.
    fn is_param(&self, operand: &Operand) -> bool {
        matches!(operand, Operand::Local(local) if self.params.contains(local))
    }

    /// Whether an operand is a constant or the result of an operator, so never an object.
    fn is_plain(&self, operand: &Operand) -> bool {
        let mut seen = BTreeSet::new();
        let mut operand = operand;
        while let Operand::Local(local) = operand {
            if !seen.insert(*local) {
                return false;
            }
            match self.by_local.get(local).copied().flatten() {
                Some(Instr::Assign { src, .. }) => operand = src,
                Some(
                    Instr::IsNullish { .. }
                    | Instr::Unsupported {
                        reason: UnsupportedReason::Operator,
                        ..
                    },
                ) => return true,
                _ => return false,
            }
        }
        matches!(operand, Operand::Const(_))
    }

    /// Whether an operand is `this`. Reading it is an instruction of its own.
    fn is_this(&self, operand: &Operand) -> bool {
        let mut seen = BTreeSet::new();
        let mut operand = operand;
        while let Operand::Local(local) = operand {
            if !seen.insert(*local) {
                return false;
            }
            match self.by_local.get(local).copied().flatten() {
                Some(Instr::Assign { src, .. }) => operand = src,
                Some(Instr::Unsupported {
                    reason: UnsupportedReason::Expression,
                    operands,
                    ..
                }) => return matches!(operands[..], [Operand::This]),
                _ => return false,
            }
        }
        matches!(operand, Operand::This)
    }

    /// The local that gets the object or array which this operand is, if the body
    /// allocates it.
    fn own_literal(&self, operand: &Operand) -> Option<LocalId> {
        let mut seen = BTreeSet::new();
        let mut operand = operand;
        while let Operand::Local(local) = operand {
            if !seen.insert(*local) {
                return None;
            }
            match self.by_local.get(local).copied().flatten()? {
                Instr::Assign { src, .. } => operand = src,
                Instr::Alloc {
                    kind: AllocKind::Object | AllocKind::Array(_),
                    ..
                } => return Some(*local),
                _ => return None,
            }
        }
        None
    }
}

/// Whether `before`, the part of a block in front of a write, makes the object and then uses
/// it only to read and write its fields.
fn still_new(function: &FunctionIr, before: &[Instr], made: LocalId) -> bool {
    let Some(start) = before.iter().position(|instr| instr.dst() == Some(made)) else {
        return false;
    };
    let names = vn::copies(function, made);
    let is_it =
        |operand: &Operand| matches!(operand, Operand::Local(local) if names.contains(local));
    before[start + 1..].iter().all(|instr| match instr {
        Instr::Assign { .. } | Instr::FieldRead { .. } => true,
        Instr::FieldWrite { val, .. } => !is_it(val),
        Instr::Unsupported {
            reason: UnsupportedReason::ComputedWrite,
            operands,
            ..
        } => !operands.iter().skip(1).any(is_it),
        instr => !vn::instr_reads(instr)
            .iter()
            .any(|local| names.contains(local)),
    })
}

/// The functions that give no closure away, see [`Summaries::gives_no_closure`], and those
/// that only pass a call on, see [`Summaries::only_passes_on`]. A function joins only after
/// every function of the file that it calls, so a recursive one never does. A name declared
/// twice has no single body and is left out.
fn closure_free(
    functions: &[&FunctionIr],
    inert: &BTreeSet<SemanticKey>,
) -> (BTreeSet<SemanticKey>, BTreeSet<SemanticKey>) {
    let mut declared: BTreeMap<&str, usize> = BTreeMap::new();
    for function in functions {
        *declared
            .entry(function.key().qualified_symbol())
            .or_default() += 1;
    }
    let (passing, mut waiting): (Vec<_>, Vec<_>) = functions
        .iter()
        .filter(|function| declared[function.key().qualified_symbol()] == 1)
        .filter_map(|function| Some((function.key(), local_callees(function, inert)?)))
        .partition(|(_, callees)| callees.outside);
    let mut free = BTreeSet::new();
    loop {
        let before = waiting.len();
        waiting.retain(|(key, callees)| {
            let ready = callees.local.iter().all(|callee| free.contains(*callee));
            if ready {
                free.insert((*key).clone());
            }
            !ready
        });
        if waiting.len() == before {
            break;
        }
    }
    // What such a function passes on is known only where it is called itself, so one that
    // calls another of them does not count.
    let passes_on = passing
        .into_iter()
        .filter(|(_, callees)| callees.local.iter().all(|callee| free.contains(*callee)))
        .map(|(key, _)| key.clone())
        .collect();
    (free, passes_on)
}

/// See [`Summaries::allocates_no_closure`]. A list of what is allowed.
fn allocates_no_closure(
    function: &FunctionIr,
    inert: &BTreeSet<SemanticKey>,
    closure_free: &BTreeSet<SemanticKey>,
) -> bool {
    function.blocks().iter().all(|block| {
        !matches!(block.terminator(), Terminator::Unknown(_))
            && block.instrs().iter().all(|instr| match instr {
                Instr::Assign { .. }
                | Instr::Await { .. }
                | Instr::IsNullish { .. }
                | Instr::FieldRead { .. }
                | Instr::FieldWrite { .. }
                | Instr::Alloc {
                    kind: AllocKind::Object | AllocKind::Array(_),
                    ..
                }
                | Instr::Call {
                    callee:
                        Callee::Import { .. }
                        | Callee::Opaque {
                            reason: OpaqueReason::MethodOnValue,
                            receiver: Some(_),
                            ..
                        },
                    ..
                }
                | Instr::Unsupported {
                    reason: UnsupportedReason::CapturedRead | UnsupportedReason::Operator,
                    ..
                } => true,
                Instr::Alloc {
                    kind: AllocKind::Closure { func, .. },
                    ..
                } => inert.contains(func),
                Instr::Call {
                    callee: Callee::Local(key),
                    ..
                } => closure_free.contains(key),
                Instr::Call { .. } | Instr::Unsupported { .. } => false,
            })
    })
}

/// See [`Summaries::keeps_captures_in`], and [`Summaries::links_captures_only`] if `links`.
/// A list of what is allowed.
fn keeps_captures_in(function: &FunctionIr, links: bool) -> bool {
    let instrs = || function.blocks().iter().flat_map(|block| block.instrs());
    // The one instruction that defines a local which is no parameter.
    let made_by = |local: LocalId| {
        let mut made = instrs().filter(|instr| instr.dst() == Some(local));
        let first = made.next().filter(|_| !function.params().contains(&local));
        first.filter(|_| made.next().is_none())
    };
    let is_captured = |operand: &Operand| {
        matches!(operand, Operand::Local(local) if matches!(made_by(*local),
            Some(Instr::Unsupported { reason: UnsupportedReason::CapturedRead, .. })))
    };
    let is_primitive = |operand: &Operand| match operand {
        Operand::Const(_) => true,
        Operand::This => false,
        Operand::Local(local) => matches!(
            made_by(*local),
            Some(
                Instr::IsNullish { .. }
                    | Instr::Unsupported {
                        reason: UnsupportedReason::Operator,
                        ..
                    }
            )
        ),
    };
    function.blocks().iter().all(|block| {
        (match block.terminator() {
            Terminator::Return(None) | Terminator::Goto(_) | Terminator::Branch { .. } => true,
            Terminator::Return(Some(value)) => is_primitive(value),
            _ => false,
        }) && block.instrs().iter().all(|instr| match instr {
            Instr::Assign { .. } | Instr::IsNullish { .. } | Instr::FieldRead { .. } => true,
            Instr::FieldWrite { obj, val, .. } => {
                is_primitive(val) || links && is_captured(obj) && is_captured(val)
            }
            Instr::Unsupported {
                reason: UnsupportedReason::CapturedRead,
                operands,
                ..
            } => operands.is_empty(),
            _ => false,
        })
    })
}

/// What a body calls that allocates no closure which may change something.
struct Callees<'a> {
    /// The functions of the file.
    local: Vec<&'a SemanticKey>,
    /// Whether it also calls a method of a value, or reads a captured name.
    outside: bool,
}

/// The functions of the file that a body calls, or `None` if the body allocates a closure
/// that is not inert, calls anything else, or is not fully known. This is a list of what is
/// allowed, like [`is_inert`]. A captured name may hold a closure, and so may the receiver of
/// a method, so both are reported as [`Callees::outside`].
fn local_callees<'a>(
    function: &'a FunctionIr,
    inert: &BTreeSet<SemanticKey>,
) -> Option<Callees<'a>> {
    let mut callees = Callees {
        local: Vec::new(),
        outside: false,
    };
    for block in function.blocks() {
        if matches!(block.terminator(), Terminator::Unknown(_)) {
            return None;
        }
        for instr in block.instrs() {
            match instr {
                Instr::Call {
                    callee: Callee::Local(key),
                    ..
                } => callees.local.push(key),
                Instr::Call {
                    callee:
                        Callee::Opaque {
                            reason: OpaqueReason::MethodOnValue,
                            receiver: Some(_),
                            ..
                        },
                    ..
                }
                | Instr::Unsupported {
                    reason: UnsupportedReason::CapturedRead,
                    ..
                } => callees.outside = true,
                Instr::Alloc {
                    kind: AllocKind::Closure { func, .. },
                    ..
                } if !inert.contains(func) => return None,
                Instr::Assign { .. }
                | Instr::Await { .. }
                | Instr::IsNullish { .. }
                | Instr::FieldRead { .. }
                | Instr::FieldWrite { .. }
                | Instr::Alloc { .. } => {}
                // The result is a primitive value. A conversion that it runs belongs to an
                // object that the caller passed, and the caller checks those for closures.
                Instr::Unsupported {
                    reason: UnsupportedReason::Operator,
                    ..
                } => {}
                // Any other callee may return a closure that was never allocated in this file.
                Instr::Call { .. } | Instr::Unsupported { .. } => return None,
            }
        }
    }
    Some(callees)
}

/// Whether a body only reads and allocates. This is a list of what is allowed, so a
/// new instruction or reason is never inert by accident. Partial coverage does not
/// decide: it means an unsupported instruction or an `Unknown` terminator, and both are
/// checked here, while a captured read alone already makes a body partial. A closure allocated in the
/// body is not followed: whoever runs the body may run that closure too.
fn is_inert(function: &FunctionIr) -> bool {
    function.blocks().iter().all(|block| {
        !matches!(block.terminator(), Terminator::Unknown(_))
            && block.instrs().iter().all(|instr| match instr {
                Instr::Assign { .. }
                | Instr::FieldRead { .. }
                | Instr::IsNullish { .. }
                | Instr::Alloc {
                    kind: AllocKind::Object | AllocKind::Array(_),
                    ..
                } => true,
                Instr::Unsupported {
                    reason: UnsupportedReason::CapturedRead,
                    operands,
                    ..
                } => operands.is_empty(),
                _ => false,
            })
    })
}

/// The caller-nameable root of a helper value, if it has one.
pub(crate) fn root_of(vn: &ValueNumbering, value: ValueId) -> Option<Root> {
    match vn.value_key(value)? {
        ValueKey::Param(index) => Some(Root::Param(*index)),
        ValueKey::Const(value) => Some(Root::Const(value.clone())),
        ValueKey::Proj {
            base,
            field,
            epoch: crate::vn::Epoch::Entry,
        } => {
            let base = root_of(vn, *base)?;
            match base {
                Root::Param(_) | Root::Field(..) => {
                    Some(Root::Field(Box::new(base), field.clone()))
                }
                Root::Const(_) | Root::Literal(_) => None,
            }
        }
        _ => None,
    }
}

fn root_of_arg(vn: &ValueNumbering, arg: &Argument) -> Option<Root> {
    match arg {
        Argument::Value(value) => root_of(vn, *value),
        Argument::Const(atom) => Some(Root::Literal(atom.clone())),
    }
}

pub(crate) fn template(vn: &ValueNumbering, fact: &FactKey) -> Option<FactTemplate> {
    let args = fact
        .args
        .iter()
        .map(|arg| root_of_arg(vn, arg))
        .collect::<Option<Vec<_>>>()?;
    Some(FactTemplate {
        predicate: fact.predicate.clone(),
        args,
    })
}

fn may_template(vn: &ValueNumbering, fact: &FactKey) -> MayTemplate {
    MayTemplate {
        predicate: fact.predicate.clone(),
        args: fact.args.iter().map(|arg| root_of_arg(vn, arg)).collect(),
    }
}

/// Whether a value is a fresh object this helper allocated.
fn fresh_alloc(function: &FunctionIr, vn: &ValueNumbering, value: ValueId) -> bool {
    matches!(
        vn.value_key(value),
        Some(ValueKey::Def(at)) if matches!(instr_at(function, *at), Some(Instr::Alloc { .. }))
    )
}

/// Whether a value is the result of a local helper that returns a fresh object. A call
/// to which the summary was not applied is opaque, and its result escaped.
fn fresh_call(
    function: &FunctionIr,
    vn: &ValueNumbering,
    nested: &Summaries,
    value: ValueId,
) -> bool {
    let Some(ValueKey::Def(at)) = vn.value_key(value) else {
        return false;
    };
    let Some(Instr::Call { callee, .. }) = instr_at(function, *at) else {
        return false;
    };
    matches!(callee, Callee::Local(_))
        && nested
            .get(callee)
            .is_some_and(|summary| !summary.is_unknown() && summary.fresh_result)
}

/// Whether a value is a fresh result: an allocation or a call result. A
/// call result that aliases caller state was an input of an opaque call,
/// whose inputs escape on their own.
fn fresh_def(function: &FunctionIr, vn: &ValueNumbering, value: ValueId) -> bool {
    matches!(
        vn.value_key(value),
        Some(ValueKey::Def(at))
            if matches!(instr_at(function, *at), Some(Instr::Alloc { .. } | Instr::Call { .. }))
    )
}

fn instr_at(function: &FunctionIr, at: InstrRef) -> Option<&Instr> {
    function.block(at.block)?.instrs().get(at.index as usize)
}

/// Adds the parameters that `value` may carry when it is `thrown`, or that a rejection of
/// it may carry when it is a promise. A new object and the result of an unknown call add
/// nothing: what they were given has escaped already. Anything not known adds all.
fn add_carried(
    function: &FunctionIr,
    vn: &ValueNumbering,
    value: Option<ValueId>,
    thrown: bool,
    carried: &mut BTreeSet<u32>,
) {
    let all = 0..function.params().len() as u32;
    let Some(value) = value else {
        carried.extend(all);
        return;
    };
    let mut seen = BTreeSet::new();
    let mut pending = vec![(value, thrown)];
    while let Some((next, thrown)) = pending.pop() {
        if !seen.insert((next, thrown)) {
            continue;
        }
        let known = match vn.value_key(next) {
            Some(ValueKey::Const(_)) => true,
            Some(ValueKey::Phi(..)) => {
                pending.extend(vn.phi_sources(next).map(|source| (source, thrown)));
                true
            }
            Some(ValueKey::Def(at)) => match instr_at(function, *at) {
                Some(Instr::Alloc { .. } | Instr::IsNullish { .. }) => true,
                Some(Instr::Call { .. }) => {
                    pending.extend(vn.rejected_with(next).map(|source| (source, true)));
                    // A guard may return the object that it was given.
                    !thrown || !vn.may_be_caller_object(next)
                }
                Some(Instr::Await { .. }) => !vn.may_be_caller_object(next),
                // A caught value is one of these.
                _ => false,
            },
            _ => match root_of(vn, next).as_ref().and_then(Root::param) {
                Some(index) => {
                    carried.insert(index);
                    true
                }
                None => false,
            },
        };
        if !known {
            carried.extend(all.clone());
        }
    }
}

fn all_params(function: &FunctionIr) -> impl Iterator<Item = Root> + '_ {
    (0..function.params().len()).map(|index| Root::Param(index as u32))
}

/// Maps a nested callee's template root to this helper's roots at the call.
fn instantiate_nested(
    vn: &ValueNumbering,
    at: InstrRef,
    args: &[Operand],
    root: &Root,
) -> Option<Root> {
    match root {
        Root::Param(index) => {
            let value = value_at(vn, Point::Instr(at), args.get(*index as usize)?)?;
            root_of(vn, value)
        }
        Root::Field(base, field) => {
            let base = instantiate_nested(vn, at, args, base)?;
            match base {
                Root::Param(_) | Root::Field(..) => {
                    Some(Root::Field(Box::new(base), field.clone()))
                }
                Root::Const(_) | Root::Literal(_) => None,
            }
        }
        Root::Const(_) | Root::Literal(_) => Some(root.clone()),
    }
}

/// One helper's summary, with `nested` in scope for its calls. The result
/// is `Vacuous` when no normal exit is reachable; callers publish it
/// through [`scc::publish`].
pub(super) fn summarize_one(
    function: &FunctionIr,
    policy: &Policy,
    nested: &Summaries,
) -> BehaviorSummary {
    summarize_with_values(function, policy, nested).0
}

/// The summary, and the value numbering that it rests on unless a budget was exceeded.
/// Numbering is the most expensive step for a large function, so it is made only once.
fn summarize_with_values(
    function: &FunctionIr,
    policy: &Policy,
    nested: &Summaries,
) -> (BehaviorSummary, Option<ValueNumbering>) {
    let key = function.key().clone();
    let analysis = match must::with_principal(
        function,
        policy,
        Budget::default(),
        DEFAULT_MAX_FINALLY_CONTEXTS,
        None,
        &[],
        None,
        None,
        None,
        nested,
    ) {
        Ok(analysis) => analysis,
        Err(cause) => {
            let unknown = BehaviorSummary::unknown(key, BTreeSet::from([cause]));
            return (unknown, None);
        }
    };
    // A rule that needs context the helper cannot supply leaves the
    // helper's facts undecided.
    let mut context = BTreeSet::new();
    for block in function.block_ids() {
        let instrs = function.block(block).map_or(0, |b| b.instrs().len());
        let points = (0..instrs)
            .map(|index| {
                Point::Instr(InstrRef {
                    block,
                    index: index as u32,
                })
            })
            .chain([Point::Terminator(block)]);
        for point in points {
            // A permission withheld for a mismatching literal action keeps
            // its own cause; every other dependency needs context.
            for issue in analysis.before(point).iter().flat_map(|s| &s.unsupported) {
                context.insert(match issue {
                    Unsupported::ActionMismatch { .. } => UnknownCause::GuardActionMismatch,
                    _ => UnknownCause::ContextUnsupported,
                });
            }
        }
    }
    if !context.is_empty() {
        let unknown = BehaviorSummary::unknown(key, context);
        return (unknown, Some(analysis.values));
    }
    let calls = CallModel::with_summaries(policy, nested);
    let mut summary = describe(function, &analysis, nested);
    summary.may_effects = calls.effects(function, &analysis.values);
    (summary, Some(analysis.values))
}

/// Adds every function that runs one of `found`, or one that is not known. `runs` has an
/// entry for each known function.
fn add_callers<'a>(
    found: &mut BTreeSet<&'a SemanticKey>,
    runs: &BTreeMap<&'a SemanticKey, BTreeSet<&'a SemanticKey>>,
) {
    loop {
        let before = found.len();
        for (key, targets) in runs {
            if targets
                .iter()
                .any(|target| found.contains(target) || !runs.contains_key(target))
            {
                found.insert(*key);
            }
        }
        if found.len() == before {
            return;
        }
    }
}

/// Fills [`Summaries::loads`] and prepares [`Summaries::gives_load`]. Needs no summary, so
/// the languages without helper summaries have these facts too. To be called before the facts
/// that are set later, see [`GivesLoad::early`].
pub(crate) fn set_load_facts(
    summaries: &mut Summaries,
    functions: &[&FunctionIr],
    policy: &Policy,
) {
    // A key or a name that is declared twice has no body that a call can be bound to.
    let mut names: BTreeMap<&str, usize> = BTreeMap::new();
    for function in functions {
        *names.entry(function.key().qualified_symbol()).or_default() += 1;
    }
    let bodies: BTreeMap<&SemanticKey, &FunctionIr> = functions
        .iter()
        .filter(|function| names[function.key().qualified_symbol()] == 1)
        .map(|function| (function.key(), *function))
        .collect();
    let mut runs: BTreeMap<&SemanticKey, BTreeSet<&SemanticKey>> = BTreeMap::new();
    let mut loads = BTreeSet::new();
    let model = CallModel::with_summaries(policy, summaries);
    for (&key, function) in &bodies {
        let targets = runs.entry(key).or_default();
        for instr in function.blocks().iter().flat_map(|block| block.instrs()) {
            match instr {
                Instr::Call { callee, .. } => {
                    if model.is_load(policy, callee) {
                        loads.insert(key);
                    }
                    if let Callee::Local(target) = callee {
                        targets.insert(target);
                    }
                }
                Instr::Alloc {
                    kind: AllocKind::Closure { func, .. },
                    ..
                } => {
                    targets.insert(func);
                }
                _ => {}
            }
        }
    }
    add_callers(&mut loads, &runs);
    let known = bodies
        .keys()
        .map(|&key| (key.clone(), loads.contains(key)))
        .collect();
    summaries.set_loads(known);
    if loads.is_empty() {
        return;
    }
    let gives_load = GivesLoad {
        policy: policy.clone(),
        bodies: loads
            .into_iter()
            .map(|key| (key.clone(), bodies[key].clone()))
            .collect(),
        runs: runs
            .into_iter()
            .map(|(key, targets)| (key.clone(), targets.into_iter().cloned().collect()))
            .collect(),
        early: summaries.clone(),
        found: OnceLock::new(),
    };
    summaries.set_gives_load(gives_load);
}

/// The functions of one file that give a load away, see [`Summaries::gives_load`]. They are
/// found at the first question.
#[derive(Debug)]
pub(crate) struct GivesLoad {
    policy: Policy,
    /// The functions that load.
    bodies: BTreeMap<SemanticKey, FunctionIr>,
    /// What each known function calls or makes a closure of.
    runs: BTreeMap<SemanticKey, BTreeSet<SemanticKey>>,
    /// The summaries when the facts were set. They have no helper and none of the facts that
    /// are set later, and by them no known function gives a load away. The answer must not
    /// depend on when it is asked for, so it is made with these and never with the summaries
    /// that ask. As they have no `gives_load`, it never waits for itself.
    early: Summaries,
    found: OnceLock<BTreeSet<SemanticKey>>,
}

impl GivesLoad {
    pub(crate) fn contains(&self, key: &SemanticKey) -> bool {
        self.found.get_or_init(|| self.find()).contains(key)
    }

    fn find(&self) -> BTreeSet<SemanticKey> {
        let runs: BTreeMap<&SemanticKey, BTreeSet<&SemanticKey>> = self
            .runs
            .iter()
            .map(|(key, targets)| (key, targets.iter().collect()))
            .collect();
        let recursive = |start: &SemanticKey| {
            let mut seen = BTreeSet::new();
            let mut pending: Vec<_> = runs[start].iter().copied().collect();
            while let Some(key) = pending.pop() {
                if seen.insert(key) {
                    pending.extend(runs.get(key).into_iter().flatten().copied());
                }
            }
            seen.contains(start)
        };
        let calls = CallModel::with_summaries(&self.policy, &self.early);
        let mut gives: BTreeSet<&SemanticKey> = self
            .bodies
            .iter()
            .filter(|(key, function)| {
                recursive(key)
                    || vn::number(function, &calls, vn::Limits::default()).map_or(true, |vn| {
                        gives_own_load(function, &self.policy, &vn, &calls)
                    })
            })
            .map(|(key, _)| key)
            .collect();
        add_callers(&mut gives, &runs);
        gives.into_iter().cloned().collect()
    }
}

/// See [`Summaries::returns_load`]. `vn` was made with `nested`.
fn returns_load(
    function: &FunctionIr,
    policy: &Policy,
    nested: &Summaries,
    vn: &ValueNumbering,
) -> Option<BTreeSet<String>> {
    // What it returns can only be a loaded row if something in it loads.
    if !nested.loads(function.key()) {
        return None;
    }
    let calls = CallModel::with_summaries(policy, nested);
    let mut tables = BTreeSet::new();
    for &block in vn.cfg().rpo() {
        let value = match function.block(block)?.terminator() {
            Terminator::Return(value) => value,
            // What such an exit returns is not known.
            Terminator::Unknown(_) => return None,
            _ => continue,
        };
        match value {
            None | Some(Operand::Const(_)) => {}
            Some(value) => {
                let returned = value_at(vn, Point::Terminator(block), value)?;
                tables.extend(loaded_tables(function, policy, vn, &calls, returned)?);
            }
        }
    }
    (!tables.is_empty()).then_some(tables)
}

fn describe(function: &FunctionIr, analysis: &Analysis, nested: &Summaries) -> BehaviorSummary {
    let vn = &analysis.values;
    let mut establishes: Option<BTreeMap<FactKey, Triggers>> = None;
    let mut may_establish = BTreeSet::new();
    let mut reach = OpaqueReach::default();
    let mut reach_all_params = false;
    let mut writes = BTreeSet::new();
    let mut escapes = BTreeSet::new();
    let mut escape_all_params = false;
    let mut throws_params = BTreeSet::new();
    let mut returns_rejection = BTreeSet::new();
    let mut clobbers_escaped = false;
    let mut fresh_result = true;
    let mut gives_closure = false;
    // A closure made here, and whether anything in the body may store or throw one.
    let (mut makes_closure, mut may_store) = (false, false);
    // The caller's value numbering cannot tie a returned alias to the
    // argument it aliases, so a write through it would miss the facts on
    // that argument.
    let mut aliasing_result = false;
    let mut may_throw = false;
    let mut awaits = false;
    let mut unknown_causes = BTreeSet::new();

    for block in function.block_ids() {
        let Some(body) = function.block(block) else {
            continue;
        };
        for (index, instr) in body.instrs().iter().enumerate() {
            let at = InstrRef {
                block,
                index: index as u32,
            };
            let Some(state) = analysis.before(Point::Instr(at)) else {
                continue;
            };
            for fact in state.facts.keys() {
                may_establish.insert(may_template(vn, fact));
            }
            may_throw |= instr.fallible();
            let Some(events) = vn.instr(at) else {
                continue;
            };
            awaits |= events.suspends;
            if events.runs_kept {
                clobbers_escaped = true;
                reach.heap = true;
                reach.causes.insert(UnknownCause::OpaqueCall);
            }
            for (value, field) in &events.field_writes {
                if let Some(root) = root_of(vn, *value) {
                    if root.param().is_some() {
                        writes.insert((root, field.clone()));
                    }
                } else if fresh_alloc(function, vn, *value)
                    || matches!(vn.value_key(*value), Some(ValueKey::Phi(..)))
                {
                    // A fresh object is invisible to the caller, and a phi's
                    // connected inputs are listed on their own.
                } else {
                    clobbers_escaped = true;
                }
            }
            for value in &events.escaped {
                match root_of(vn, *value) {
                    Some(root) if root.param().is_some() => {
                        escapes.insert(root);
                    }
                    Some(_) => {}
                    None if fresh_def(function, vn, *value)
                        || matches!(vn.value_key(*value), Some(ValueKey::Phi(..))) => {}
                    None => {
                        escape_all_params = true;
                        clobbers_escaped = true;
                    }
                }
            }
            match instr {
                Instr::Call { callee, args, .. } => {
                    let summary = match callee {
                        Callee::Local(_) => nested.get(callee),
                        _ => None,
                    };
                    gives_closure |= match summary {
                        Some(inner) => inner.gives_closure,
                        None => {
                            matches!(callee, Callee::Local(key) if !nested.gives_no_closure(key))
                        }
                    };
                    match summary {
                        Some(inner) if !inner.is_unknown() && !events.opaque_call => {
                            // It may throw during the call. A handler around the call is
                            // not looked for, which only adds parameters.
                            if inner.runs_to_completion != Some(false) {
                                for index in &inner.throws_params {
                                    // A missing argument is undefined.
                                    let Some(arg) = args.get(*index as usize) else {
                                        continue;
                                    };
                                    let arg = value_at(vn, Point::Instr(at), arg);
                                    add_carried(function, vn, arg, true, &mut throws_params);
                                }
                            }
                            clobbers_escaped |= inner.clobbers_escaped;
                            for template in &inner.may_establish {
                                may_establish.insert(MayTemplate {
                                    predicate: template.predicate.clone(),
                                    args: template
                                        .args
                                        .iter()
                                        .map(|arg| {
                                            arg.as_ref().and_then(|root| {
                                                instantiate_nested(vn, at, args, root)
                                            })
                                        })
                                        .collect(),
                                });
                            }
                            if inner.opaque_reach.heap {
                                reach.heap = true;
                                reach
                                    .causes
                                    .extend(inner.opaque_reach.causes.iter().copied());
                                reach.causes.extend(inner.unknown_causes.iter().copied());
                            }
                            for position in &inner.opaque_reach.params {
                                let Some(operand) = args.get(*position as usize) else {
                                    continue;
                                };
                                if !matches!(operand, Operand::Const(_)) {
                                    reach_all_params = true;
                                }
                            }
                            unknown_causes.extend(inner.unknown_causes.iter().copied());
                        }
                        _ if events.opaque_call => {
                            clobbers_escaped = true;
                            reach.heap = true;
                            let cause = match (callee, summary) {
                                (Callee::Dynamic(_), _) => UnknownCause::DynamicCall,
                                (_, Some(inner)) => {
                                    reach.causes.extend(inner.unknown_causes.iter().copied());
                                    unknown_causes.extend(inner.unknown_causes.iter().copied());
                                    UnknownCause::OpaqueCall
                                }
                                _ => UnknownCause::OpaqueCall,
                            };
                            reach.causes.insert(cause);
                            let receiver = match callee {
                                Callee::Opaque {
                                    receiver: Some(receiver),
                                    ..
                                } => Some(receiver),
                                Callee::Dynamic(target) => Some(target),
                                _ => None,
                            };
                            if args
                                .iter()
                                .chain(receiver)
                                .any(|operand| !matches!(operand, Operand::Const(_)))
                            {
                                reach_all_params = true;
                            }
                        }
                        _ => {}
                    }
                }
                Instr::Unsupported { reason, .. } => {
                    clobbers_escaped = true;
                    reach.heap = true;
                    reach.causes.insert(reason.unknown_cause());
                    reach_all_params = true;
                }
                Instr::Alloc {
                    kind: AllocKind::Closure { func, .. },
                    ..
                } => makes_closure |= !nested.is_inert(func),
                Instr::FieldWrite { .. } => may_store = true,
                // A rejection that is not handled here goes on to the caller.
                Instr::Await { src, .. } => {
                    let source = value_at(vn, Point::Instr(at), src);
                    add_carried(function, vn, source, false, &mut throws_params);
                }
                _ => {}
            }
        }
        let point = Point::Terminator(block);
        let Some(state) = analysis.before(point) else {
            continue;
        };
        for fact in state.facts.keys() {
            may_establish.insert(may_template(vn, fact));
        }
        match body.terminator() {
            Terminator::Return(value) => {
                let mut exit: BTreeMap<FactKey, Triggers> = BTreeMap::new();
                for (fact, origins) in &state.facts {
                    let triggers = exit.entry(fact.clone()).or_default();
                    for incoming in origins.values() {
                        triggers.extend(incoming.iter().cloned());
                    }
                }
                establishes = Some(match establishes {
                    None => exit,
                    Some(mut left) => {
                        left.retain(|fact, triggers| match exit.get(fact) {
                            Some(more) => {
                                triggers.extend(more.iter().cloned());
                                true
                            }
                            None => false,
                        });
                        left
                    }
                });
                let returned = value
                    .as_ref()
                    .and_then(|operand| value_at(vn, point, operand));
                if value.is_some() {
                    add_carried(function, vn, returned, false, &mut returns_rejection);
                }
                match (value, returned) {
                    (None, _) | (Some(Operand::Const(_)), _) => {}
                    (Some(_), Some(id)) => {
                        if let Some(root) = root_of(vn, id) {
                            if !matches!(root, Root::Const(_)) {
                                fresh_result = false;
                                aliasing_result = true;
                            }
                            if root.param().is_some() {
                                escapes.insert(root);
                            }
                        } else if !((fresh_alloc(function, vn, id)
                            || fresh_call(function, vn, nested, id))
                            && !vn.is_escaped_at_exit(block, id))
                        {
                            fresh_result = false;
                            if !fresh_def(function, vn, id) {
                                escape_all_params = true;
                                aliasing_result = true;
                            }
                        }
                    }
                    (Some(_), None) => {
                        fresh_result = false;
                        escape_all_params = true;
                        aliasing_result = true;
                    }
                }
            }
            Terminator::Throw(_) | Terminator::Unknown(_) => {
                let thrown = match body.terminator() {
                    Terminator::Throw(operand) => value_at(vn, point, operand),
                    _ => None,
                };
                add_carried(function, vn, thrown, true, &mut throws_params);
                may_throw = true;
                may_store = true;
            }
            _ => {}
        }
    }

    // A call that is given a closure is opaque, so it clobbers.
    gives_closure |= makes_closure && (may_store || clobbers_escaped || vn.returns_closure());
    if escape_all_params {
        escapes.extend(all_params(function));
    }
    // Every escaped parameter is reachable from the escaped heap.
    reach.params.extend(escapes.iter().filter_map(Root::param));
    if aliasing_result {
        // The whole body was read, so whether it allocates a closure, and whether a call
        // may have kept one, is known.
        return BehaviorSummary {
            gives_closure,
            keeps_closure: vn.keeps_closure(),
            ..BehaviorSummary::unknown(
                function.key().clone(),
                BTreeSet::from([UnknownCause::InterproceduralNotSupported]),
            )
        };
    }
    if reach_all_params {
        reach
            .params
            .extend(all_params(function).filter_map(|root| root.param()));
    }
    // No reachable normal exit: the helper establishes every fact.
    let coverage = if establishes.is_some() {
        Coverage::Complete
    } else {
        Coverage::Vacuous
    };
    let mut establishes_on_normal_exit = BTreeMap::new();
    for (fact, triggers) in establishes.unwrap_or_default() {
        match template(vn, &fact) {
            Some(template) => {
                establishes_on_normal_exit.insert(template, triggers);
            }
            None => {
                may_establish.insert(may_template(vn, &fact));
            }
        }
    }
    BehaviorSummary {
        key: function.key().clone(),
        coverage,
        unknown_causes,
        establishes_on_normal_exit,
        may_establish,
        opaque_reach: reach,
        writes,
        escapes,
        throws_params,
        returns_rejection,
        clobbers_escaped,
        fresh_result,
        gives_closure,
        result_kept: vn.result_kept(),
        keeps_closure: vn.keeps_closure(),
        may_effects: Default::default(),
        may_throw,
        awaits,
        runs_to_completion: None,
    }
}

#[cfg(test)]
mod tests {
    use veryn_core::id::{RepoPath, SemanticKey, SiteKey, SiteKind};
    use veryn_core::ir::{
        AllocKind, Callee, ConstValue, Field, FunctionBuilder, FunctionIr, Instr, LocalId,
        OpaqueReason, Operand, Terminator, UnsupportedReason,
    };

    use super::{Summaries, summarize, summarize_one};
    use crate::policy::{self, Policy};

    fn policy() -> Policy {
        policy::parse(concat!(
            "schema_version = 0\n[[entrypoint]]\nmatch = { file = \"src/t.ts\", export = \"run\" }\n",
            "principal = \"param:0\"\n[[guard]]\ncallee = { import = \"./auth\", name = \"requirePublisher\" }\n",
            "kind = \"async_throws\"\nestablishes = { pred = \"Publisher\", args = [\"arg:0\", \"arg:1\"] }\n",
            "[[sink]]\ncallee = { import = \"./store\", name = \"publish\" }\naction = \"publish\"\nresource = \"arg:0\"\n",
        ))
        .unwrap()
    }

    fn key(symbol: &str) -> SemanticKey {
        SemanticKey::new(RepoPath::new("src/t.ts").unwrap(), symbol, 0).unwrap()
    }

    /// A one-block helper `h(w)` whose body is `step`, ending in `term`
    /// (a `return` of the constant 1 when `term` is `None`).
    fn helper(step: &str, term: Option<Terminator>) -> FunctionIr {
        let k = key("h");
        let mut b = FunctionBuilder::new(k.clone());
        let w = b.param("w");
        let t = b.temp();
        let bb = b.entry();
        match step {
            "none" => {
                b.push(
                    bb,
                    Instr::Assign {
                        dst: t,
                        src: Operand::Const(ConstValue::Num("1".to_owned())),
                    },
                );
            }
            "call" => {
                b.push(
                    bb,
                    Instr::Call {
                        dst: t,
                        callee: Callee::Opaque {
                            reason: OpaqueReason::UnresolvedGlobal,
                            name: "f".to_owned(),
                            receiver: None,
                        },
                        args: Vec::new(),
                        site: SiteKey::new(k.clone(), SiteKind::Call, "f", 0),
                    },
                );
            }
            "read" => {
                b.push(
                    bb,
                    Instr::FieldRead {
                        dst: t,
                        obj: Operand::Local(w),
                        field: Field::new("x"),
                    },
                );
            }
            _ => unreachable!(),
        }
        b.terminate(
            bb,
            term.unwrap_or(Terminator::Return(Some(Operand::Local(t)))),
        );
        b.finish().unwrap()
    }

    /// `safe_in_handler` of the helper `attempt` in Python source that is lowered as a whole.
    fn safe(source: &str) -> bool {
        safe_with_gap(source, false)
    }

    /// Like [`safe`], and `gap` says whether a function of the source is not lowered as a whole.
    fn safe_with_gap(source: &str, gap: bool) -> bool {
        use veryn_lang::{shared::lower::lower, universal::Grammar};
        let path = RepoPath::new("src/a.py").unwrap();
        let lowered = lower(Grammar::Python, &path, source.as_bytes()).unwrap();
        // A gap without an owner is the module body, which is not lowered when one function of
        // the module uses another.
        let found = lowered.gaps.iter().find(|gap| gap.owner.is_some());
        assert_eq!(found.is_some(), gap, "{source}\n{found:?}");
        let functions: Vec<&FunctionIr> = lowered.bodies.iter().map(|body| &body.ir).collect();
        let declared = super::shared_declared_async(&lowered.bodies);
        let found = summarize(&functions, &declared, &policy(), 8);
        let attempt = functions
            .iter()
            .find(|function| function.key().qualified_symbol() == "attempt")
            .unwrap();
        found.safe_in_handler(attempt.key())
    }

    /// A function that only makes another one has no handler. Known loss: the name of an import is
    /// a captured name in the inner function, whose body is then partial, so it is not known to
    /// raise nothing. That costs the maker too.
    #[test]
    fn python_function_that_is_made_and_calls_an_import() {
        let made = |step: &str| {
            format!("def attempt(row, o):\n    def inner(r):\n        {step}\n    return inner\n")
        };
        assert!(safe(&made("x = r.missing")));
        assert!(safe(&made("mystery(r)")));
        let imported = format!("from helpers import mystery\n{}", made("mystery(r)"));
        assert!(!safe_with_gap(&imported, true));
    }

    /// Every step of an `except` must be one that raises nothing.
    #[test]
    fn python_handlers_that_raise_nothing() {
        let attempt = |clause: &str, step: &str| {
            format!(
                "def attempt(row, o):\n    try:\n        mystery(row)\n    {clause}:\n        {step}\n"
            )
        };
        let quiet = "def quiet(x):\n    return x\n";
        let fail = "def fail(x):\n    raise x\n";
        for (clause, step, expected) in [
            ("except", "pass", true),
            ("except", "x = 1", true),
            ("except", "return o", true),
            ("except", "quiet(1)", true),
            ("except", "raise o", false),
            ("except", "x = o.missing", false),
            ("except", "quiet(o)", false),
            ("except", "fail(1)", false),
            ("except", "calc(1)", false),
            // The body of these is partial, so the helper is never safe, whatever its handler
            // does. These rows say nothing about the list of allowed steps.
            ("except", "raise", false),
            ("except Exception", "pass", false),
            ("except KeyError", "pass", false),
            ("except Exception as e", "pass", false),
            ("except Exception as e", "return e", false),
            ("finally", "pass", false),
        ] {
            let source = format!("{quiet}{fail}{}", attempt(clause, step));
            assert_eq!(safe(&source), expected, "{source}");
        }
        // A write of an attribute is not lowered on Python, so this helper has no body at all.
        let write = attempt("except", "o.x = 1");
        let path = RepoPath::new("src/a.py").unwrap();
        let grammar = veryn_lang::universal::Grammar::Python;
        let lowered = veryn_lang::shared::lower::lower(grammar, &path, write.as_bytes()).unwrap();
        assert!(
            lowered.gaps.iter().any(|gap| gap.owner.is_some()),
            "{write}"
        );
        let named = |name: &str| name == "attempt";
        assert!(
            !lowered
                .bodies
                .iter()
                .any(|body| named(body.ir.key().qualified_symbol()))
        );
        // What the helper calls or makes counts too, and so does a value that it calls.
        for (step, expected) in [("pass", true), ("raise o", false)] {
            let inner = format!(
                "def attempt(row, o):\n    def inner(r):\n        try:\n            mystery(r)\n        except:\n            {step}\n    return inner\n"
            );
            assert_eq!(safe(&inner), expected, "{inner}");
            let other = attempt("except", step).replace("attempt", "other");
            let outer = format!("{other}def attempt(row, o):\n    other(row, o)\n");
            assert_eq!(safe(&outer), expected, "{outer}");
        }
        assert!(!safe("def attempt(row, o):\n    row(o)\n"));
        // The raise is in the `try` or after the handler, so no exception is handled there.
        assert!(safe(
            "def attempt(row, o):\n    try:\n        raise o\n    except:\n        pass\n"
        ));
        assert!(safe(
            "def attempt(row, o):\n    try:\n        mystery(row)\n    except:\n        pass\n    raise o\n"
        ));
    }

    /// The calls that may run while an exception is handled, by the name of what is called.
    #[test]
    fn python_calls_in_a_handler() {
        use veryn_lang::{shared::lower::lower, universal::Grammar};
        for (body, expected) in [
            (
                "try:\n        a()\n    except:\n        b()\n    c()",
                vec!["b"],
            ),
            (
                "try:\n        a()\n    except KeyError:\n        b()\n    c()",
                vec!["b"],
            ),
            (
                "try:\n        a()\n    finally:\n        b()\n    c()",
                vec!["b"],
            ),
            // This `try` always fails, so `c` is reached only through the handler and counts too,
            // although no exception is handled there. That only costs proofs.
            (
                "try:\n        raise x\n    except:\n        b()\n    c()",
                vec!["b", "c"],
            ),
            (
                "try:\n        a()\n    except:\n        pass\n    else:\n        b()\n    c()",
                vec![],
            ),
        ] {
            let source = format!("def h(x):\n    {body}\n");
            let path = RepoPath::new("src/a.py").unwrap();
            let lowered = lower(Grammar::Python, &path, source.as_bytes()).unwrap();
            let function = lowered
                .bodies
                .iter()
                .map(|body| &body.ir)
                .find(|ir| ir.key().qualified_symbol() == "h")
                .unwrap_or_else(|| panic!("{source}\n{:?}", lowered.gaps));
            let region = super::handler_region(function);
            let mut found = std::collections::BTreeSet::new();
            for (at, block) in function.blocks().iter().enumerate() {
                for instr in block.instrs() {
                    if let Instr::Call {
                        callee: Callee::Opaque { name, .. },
                        ..
                    } = instr
                        && region.contains(&at)
                    {
                        found.insert(name.as_str());
                    }
                }
            }
            assert_eq!(
                found,
                expected.into_iter().collect(),
                "{source}\n{function}"
            );
        }
    }

    /// `may_throw` is set by a call, a field access, a throw or an Unknown
    /// terminator, and only a body with none of them clears it.
    #[test]
    fn summary_may_throw_field() {
        let policy = policy();
        let none = Summaries::default();
        let cases = [
            ("none", None, false),
            ("call", None, true),
            ("read", None, true),
            (
                "none",
                Some(Terminator::Throw(Operand::Const(ConstValue::Num(
                    "1".to_owned(),
                )))),
                true,
            ),
            (
                "none",
                Some(Terminator::Unknown(UnsupportedReason::ExceptionHandling)),
                true,
            ),
        ];
        for (step, term, expected) in cases {
            let function = helper(step, term.clone());
            let summary = summarize_one(&function, &policy, &none);
            assert_eq!(summary.may_throw, expected, "{step} {term:?}");
        }
    }

    /// Recursion alone gives no closure, but a component that does not settle within the
    /// limit is unknown and then counts as giving one.
    #[test]
    fn recursion_that_does_not_settle_gives_a_closure() {
        let policy = policy();
        let function = {
            let k = key("again");
            let mut b = FunctionBuilder::new(k.clone());
            let (t, bb) = (b.temp(), b.entry());
            b.push(
                bb,
                Instr::Call {
                    dst: t,
                    callee: Callee::Local(k.clone()),
                    args: Vec::new(),
                    site: SiteKey::new(k, SiteKind::Call, "again", 0),
                },
            );
            b.terminate(bb, Terminator::Return(None));
            b.finish().unwrap()
        };
        let callee = Callee::Local(function.key().clone());
        let none = super::DeclaredAsync::new();
        for (limit, settles) in [(1, false), (super::super::DEFAULT_MAX_SCC_ITERS, true)] {
            let summaries = summarize(&[&function], &none, &policy, limit);
            let summary = summaries.get(&callee).unwrap();
            assert_eq!(summary.is_unknown(), !settles, "{limit}");
            assert_eq!(summary.gives_closure, !settles, "{limit}");
        }
    }

    /// A call with a spread argument takes the summary of the helper away, wherever the
    /// spread stands and although the calling function is never complete. The other calls
    /// of that helper then have an unknown callee. A copy into an object costs nothing.
    #[test]
    fn a_spread_argument_takes_the_summary_away() {
        let policy = policy();
        let call = |symbol: &str, operands: usize, first: bool| {
            let k = key(symbol);
            let mut b = FunctionBuilder::new(k.clone());
            let w = b.param("w");
            let (made, t) = (b.temp(), b.temp());
            let bb = b.entry();
            if operands > 0 {
                b.push(
                    bb,
                    Instr::Unsupported {
                        dst: Some(made),
                        reason: UnsupportedReason::SpreadArgument,
                        operands: vec![Operand::Local(w); operands],
                    },
                );
            } else {
                b.push(
                    bb,
                    Instr::Assign {
                        dst: made,
                        src: Operand::Local(w),
                    },
                );
            }
            let mut args = vec![Operand::Local(w), Operand::Local(made)];
            if first {
                args.reverse();
            }
            b.push(
                bb,
                Instr::Call {
                    dst: t,
                    callee: Callee::Local(key("h")),
                    args,
                    site: SiteKey::new(k, SiteKind::Call, "h", 0),
                },
            );
            b.terminate(bb, Terminator::Return(None));
            b.finish().unwrap()
        };
        let (h, plain) = (helper("none", None), call("plain", 0, false));
        let none = super::DeclaredAsync::new();
        for (operands, first, kept) in [
            (0, false, true),
            (1, false, false),
            (1, true, false),
            (2, false, true),
        ] {
            let caller = call("caller", operands, first);
            let summaries = summarize(
                &[&h, &plain, &caller],
                &none,
                &policy,
                super::super::DEFAULT_MAX_SCC_ITERS,
            );
            let get = |symbol: &str| summaries.get(&Callee::Local(key(symbol)));
            assert_eq!(get("h").is_some(), kept, "{operands} {first}");
            let plain = get("plain").unwrap();
            assert_eq!(plain.clobbers_escaped, !kept, "{operands} {first}");
        }
    }

    /// A `raise`, one that a handler of the body catches, an `await` and a call of a helper
    /// that has one of them each count. So do a call of a value and a closure that may raise.
    /// Returning an argument and recursion do not.
    #[test]
    fn helpers_that_raise_nothing() {
        let build = |name: &str, calls: Option<&str>, awaits: bool, caught: bool, throws: bool| {
            let k = key(name);
            let mut b = FunctionBuilder::new(k.clone());
            let w = b.param("w");
            let bb = b.entry();
            if let Some(callee) = calls {
                let t = b.temp();
                b.push(
                    bb,
                    Instr::Call {
                        dst: t,
                        callee: Callee::Local(key(callee)),
                        args: vec![Operand::Local(w)],
                        site: SiteKey::new(k, SiteKind::Call, callee, 0),
                    },
                );
            }
            if awaits {
                let (t, src) = (b.temp(), Operand::Local(w));
                b.push(bb, Instr::Await { dst: t, src });
            }
            if caught {
                let dst = b.local("#exception");
                let src = Operand::Local(w);
                b.push(bb, Instr::Assign { dst, src });
            }
            let end = if throws {
                Terminator::Throw(Operand::Local(w))
            } else {
                Terminator::Return(Some(Operand::Local(w)))
            };
            b.terminate(bb, end);
            b.finish().unwrap()
        };
        let with = |name: &str, instr: &dyn Fn(LocalId, Operand) -> Instr| {
            let mut b = FunctionBuilder::new(key(name));
            let w = b.param("w");
            let (t, bb) = (b.temp(), b.entry());
            b.push(bb, instr(t, Operand::Local(w)));
            b.terminate(bb, Terminator::Return(Some(Operand::Local(w))));
            b.finish().unwrap()
        };
        let value = |dst: LocalId, target: Operand| Instr::Call {
            dst,
            callee: Callee::Dynamic(target),
            args: Vec::new(),
            site: SiteKey::new(key("value"), SiteKind::Call, "w", 0),
        };
        let closure = |dst: LocalId, func: &str| Instr::Alloc {
            dst,
            kind: AllocKind::Closure {
                func: key(func),
                captures: Vec::new(),
            },
        };
        let rows = [
            (with("value", &value), false),
            (with("makes", &|dst, _| closure(dst, "same")), true),
            (with("raiser", &|dst, _| closure(dst, "throws")), false),
            (build("same", None, false, false, false), true),
            (build("outer", Some("same"), false, false, false), true),
            (build("again", Some("again"), false, false, false), true),
            (build("throws", None, false, false, true), false),
            (build("catches", None, false, true, false), false),
            (build("waits", None, true, false, false), false),
            (build("calls", Some("throws"), false, false, false), false),
            (build("deeper", Some("calls"), false, false, false), false),
            (
                build("missing", Some("nowhere"), false, false, false),
                false,
            ),
        ];
        let functions: Vec<&FunctionIr> = rows.iter().map(|(function, _)| function).collect();
        let summaries = summarize(
            &functions,
            &super::DeclaredAsync::new(),
            &policy(),
            super::super::DEFAULT_MAX_SCC_ITERS,
        );
        for (function, expected) in &rows {
            let key = function.key();
            assert_eq!(summaries.raises_nothing(key), *expected, "{key:?}");
        }
        assert!(!summaries.raises_nothing(&key("nowhere")));
    }

    /// One summary per eligible helper, and summarizing the same functions
    /// in either order gives identical summaries.
    #[test]
    fn summaries_are_one_per_helper_and_order_independent() {
        let policy = policy();
        let a = helper("call", None);
        let b = {
            let k = key("g");
            let mut b = FunctionBuilder::new(k);
            let w = b.param("w");
            let t = b.temp();
            let bb = b.entry();
            b.push(
                bb,
                Instr::FieldRead {
                    dst: t,
                    obj: Operand::Local(w),
                    field: Field::new("y"),
                },
            );
            b.terminate(bb, Terminator::Return(None));
            b.finish().unwrap()
        };
        let none = super::DeclaredAsync::new();
        let forward = summarize(
            &[&a, &b],
            &none,
            &policy,
            super::super::DEFAULT_MAX_SCC_ITERS,
        );
        let reverse = summarize(
            &[&b, &a],
            &none,
            &policy,
            super::super::DEFAULT_MAX_SCC_ITERS,
        );
        assert_eq!(forward.iter().count(), 2);
        for function in [&a, &b] {
            let callee = Callee::Local(function.key().clone());
            assert!(
                forward.get(&callee).is_some_and(|s| !s.is_unknown()),
                "{callee:?}"
            );
        }
        assert_eq!(
            forward.iter().collect::<Vec<_>>(),
            reverse.iter().collect::<Vec<_>>()
        );
    }
}

/// [`Summaries::gives_load`] is found at the first question. These tests compare it with the
/// answer that is computed at once, on both routes.
#[cfg(test)]
mod load_fact_tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use veryn_core::id::{RepoPath, SemanticKey};
    use veryn_core::ir::{AllocKind, Callee, FunctionIr, Instr};
    use veryn_lang::universal::Grammar;

    use super::super::DEFAULT_MAX_SCC_ITERS;
    use super::{CallModel, Summaries, add_callers, gives_own_load, inert_only, summarize, vn};
    use crate::policy::{self, Policy, ProjectPolicy};

    const POLICY: &str = r#"schema_version = 0
[[entrypoint]]
match = { file = "src/a.ts", export = "run" }
principal = "param:0"
[[guard]]
callee = { import = "authlib", name = "admin" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { lang = "python", module = "authlib", name = "admin" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { lang = "javascript", module = "authlib", name = "admin" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
[[guard]]
callee = { lang = "tsx", module = "authlib", name = "admin" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
[[implies]]
from = "Admin(p, r)"
to = "Allowed(p, 'update', r)"
[[loader]]
callee = { import = "dblib", name = "fetch" }
returns_row = { table = "t", key_arg = 0 }
[[sink]]
callee = { import = "dblib", name = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.t]
key = "id"
action_for = { UPDATE = "update" }
"#;

    const SCRIPT: &str = r#"import { admin } from "authlib";
import { fetch } from "dblib";
import { mystery } from "helpers";
function check(u, x) { admin(u, x); }
async function returned(id) { const row = await fetch(id); return row; }
async function handed(id) { const row = await fetch(id); mystery(row); }
async function through(id) { await handed(id); }
async function again(id) { const row = await fetch(id); await again(id); return row; }
function plain(x) { return 1; }
"#;

    /// With the finished summaries `check` is known to change nothing, so the row would not
    /// count as changed. It is not lowered as a whole on the shared route.
    const SCRIPT_CHOSEN: &str = r#"async function chosen(u, id, w, flag) {
  let r = await fetch(id);
  if (flag) { r = w; }
  check(u, w);
  return r;
}
"#;

    const PYTHON: &str = r#"from authlib import admin
from dblib import fetch
from helpers import mystery
def plain(x):
    return 1
def check(u, x):
    admin(u, x)
async def returned(id):
    row = await fetch(id)
    return row
async def handed(id):
    row = await fetch(id)
    mystery(row)
async def through(id):
    await handed(id)
async def again(id):
    row = await fetch(id)
    await again(id)
    return row
async def chosen(id, v):
    r = await fetch(id)
    try:
        mystery(v)
    except Exception as e:
        plain(r)
        mystery()
    return r
"#;

    /// Name, whether it loads, whether it gives the load away.
    const EXPECTED: [(&str, bool, bool); 6] = [
        ("returned", true, false),
        ("handed", true, true),
        ("through", true, true),
        ("again", true, true),
        ("chosen", true, true),
        ("plain", false, false),
    ];

    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
    enum Route {
        TypeScript,
        Shared(Grammar),
    }

    const ROUTES: [Route; 4] = [
        Route::TypeScript,
        Route::Shared(Grammar::Python),
        Route::Shared(Grammar::Javascript),
        Route::Shared(Grammar::Tsx),
    ];

    impl Route {
        /// Without them the finished summaries say nothing about `chosen` that is new.
        fn has_helper_summaries(self) -> bool {
            matches!(self, Self::TypeScript | Self::Shared(Grammar::Python))
        }
    }

    fn sample(route: Route) -> (&'static str, String) {
        match route {
            Route::TypeScript => ("src/a.ts", format!("{SCRIPT}{SCRIPT_CHOSEN}")),
            Route::Shared(Grammar::Python) => ("src/a.py", PYTHON.to_owned()),
            Route::Shared(Grammar::Javascript) => ("src/a.js", SCRIPT.to_owned()),
            Route::Shared(_) => ("src/a.tsx", SCRIPT.to_owned()),
        }
    }

    /// Runs `look` with the functions of the file and with the summaries that the route makes
    /// for it. `Err` says why the route has none.
    fn on_route<T>(
        route: Route,
        path: &str,
        source: &[u8],
        text: &str,
        look: impl FnOnce(&[&FunctionIr], Summaries, &Policy) -> T,
    ) -> Result<T, String> {
        let path = RepoPath::new(path).map_err(|error| format!("{error:?}"))?;
        match route {
            Route::TypeScript => {
                let policy = policy::parse_project(text).map_err(|error| format!("{error:?}"))?;
                let policy = policy.legacy();
                let model = CallModel::new(policy);
                let files = [(&path, source)];
                let lowered = veryn_lang::ts::lower::batch(&files, |call| {
                    crate::bind::classify(&model, call)
                });
                let lowered = lowered
                    .into_iter()
                    .next()
                    .ok_or("no file")?
                    .map_err(|error| format!("{error:?}"))?;
                let functions: Vec<_> = lowered.module.functions().iter().collect();
                let made = summarize(
                    &functions,
                    &lowered.declared_async,
                    policy,
                    DEFAULT_MAX_SCC_ITERS,
                );
                Ok(look(&functions, made, policy))
            }
            Route::Shared(grammar) => {
                let policy = ProjectPolicy::project_grammar(text, grammar)
                    .map_err(|error| format!("{error:?}"))?;
                let lowered = veryn_lang::shared::lower::lower(grammar, &path, source)
                    .map_err(|error| format!("{error:?}"))?;
                let input = crate::bind::input::BindingInput::from_shared(&lowered, source);
                let functions: Vec<_> = input.functions.values().filter_map(|f| f.ir).collect();
                let made = crate::bind::shared::summaries(
                    grammar,
                    &lowered,
                    &input,
                    &policy,
                    DEFAULT_MAX_SCC_ITERS,
                );
                Ok(look(&functions, made, &policy))
            }
        }
    }

    fn on_sample<T>(route: Route, look: impl FnOnce(&[&FunctionIr], Summaries, &Policy) -> T) -> T {
        let (path, source) = sample(route);
        on_route(route, path, source.as_bytes(), POLICY, look)
            .unwrap_or_else(|error| panic!("{route:?}: {error}"))
    }

    fn named<'a>(functions: &[&'a FunctionIr], name: &str) -> &'a SemanticKey {
        let mut keys = functions.iter().map(|function| function.key());
        keys.find(|key| key.qualified_symbol() == name)
            .unwrap_or_else(|| panic!("no {name}"))
    }

    /// Both answers of every known function, computed at once with `state` or, without one,
    /// with the summaries that have no other fact yet.
    fn at_once(
        functions: &[&FunctionIr],
        policy: &Policy,
        state: Option<&Summaries>,
    ) -> BTreeMap<SemanticKey, (bool, bool)> {
        let count = |key: &SemanticKey| {
            let name = key.qualified_symbol();
            functions
                .iter()
                .filter(|function| function.key().qualified_symbol() == name)
                .count()
        };
        let bodies: BTreeMap<&SemanticKey, &FunctionIr> = functions
            .iter()
            .filter(|function| count(function.key()) == 1)
            .map(|function| (function.key(), *function))
            .collect();
        let mut early = state.cloned().unwrap_or_else(|| inert_only(functions));
        let mut runs: BTreeMap<&SemanticKey, BTreeSet<&SemanticKey>> = BTreeMap::new();
        let mut loads = BTreeSet::new();
        let model = CallModel::with_summaries(policy, &early);
        for (&key, function) in &bodies {
            let targets = runs.entry(key).or_default();
            for instr in function.blocks().iter().flat_map(|block| block.instrs()) {
                match instr {
                    Instr::Call { callee, .. } => {
                        if model.is_load(policy, callee) {
                            loads.insert(key);
                        }
                        if let Callee::Local(target) = callee {
                            targets.insert(target);
                        }
                    }
                    Instr::Alloc {
                        kind: AllocKind::Closure { func, .. },
                        ..
                    } => {
                        targets.insert(func);
                    }
                    _ => {}
                }
            }
        }
        add_callers(&mut loads, &runs);
        early.set_loads(
            bodies
                .keys()
                .map(|&key| (key.clone(), loads.contains(key)))
                .collect(),
        );
        let recursive = |start: &SemanticKey| {
            let mut seen = BTreeSet::new();
            let mut pending: Vec<_> = runs[start].iter().copied().collect();
            while let Some(key) = pending.pop() {
                if seen.insert(key) {
                    pending.extend(runs.get(key).into_iter().flatten().copied());
                }
            }
            seen.contains(start)
        };
        let calls = CallModel::with_summaries(policy, &early);
        let mut gives: BTreeSet<&SemanticKey> = loads
            .iter()
            .copied()
            .filter(|key| {
                recursive(key)
                    || vn::number(bodies[key], &calls, vn::Limits::default())
                        .map_or(true, |vn| gives_own_load(bodies[key], policy, &vn, &calls))
            })
            .collect();
        add_callers(&mut gives, &runs);
        bodies
            .keys()
            .map(|&key| (key.clone(), (loads.contains(key), gives.contains(key))))
            .collect()
    }

    fn asked(functions: &[&FunctionIr], known: &Summaries) -> BTreeMap<SemanticKey, (bool, bool)> {
        functions
            .iter()
            .map(|function| function.key())
            .map(|key| (key.clone(), (known.loads(key), known.gives_load(key))))
            .collect()
    }

    fn is_found(known: &Summaries) -> bool {
        let gives_load = known.gives_load.as_ref().expect("a function that loads");
        gives_load.found.get().is_some()
    }

    #[test]
    fn gives_load_of_every_kind_of_function() {
        for route in ROUTES {
            on_sample(route, |functions, known, policy| {
                for (name, loads, gives) in EXPECTED {
                    if name == "chosen" && !route.has_helper_summaries() {
                        continue;
                    }
                    let key = named(functions, name);
                    let found = (known.loads(key), known.gives_load(key));
                    assert_eq!(found, (loads, gives), "{route:?} {name}");
                }
                let first = at_once(functions, policy, None);
                assert_eq!(asked(functions, &known), first, "{route:?}");
                // A function that is not known, and any function without these facts.
                let other = RepoPath::new("src/other.ts").unwrap();
                let other = SemanticKey::new(other, "returned", 0).unwrap();
                assert!(known.loads(&other) && known.gives_load(&other), "{route:?}");
                let none = inert_only(functions);
                let plain = named(functions, "plain");
                assert!(none.loads(plain) && none.gives_load(plain), "{route:?}");
            });
        }
    }

    /// The summaries that ask know more than the first facts, and the answer must not use it:
    /// if `gives_load` is false, a row may count as one that nobody changed.
    #[test]
    fn gives_load_does_not_use_the_finished_summaries() {
        for route in ROUTES
            .into_iter()
            .filter(|route| route.has_helper_summaries())
        {
            on_sample(route, |functions, known, policy| {
                let chosen = named(functions, "chosen");
                let mut finished = known.clone();
                finished.gives_load = None;
                let other = at_once(functions, policy, Some(&finished));
                assert_eq!(other[chosen], (true, false), "{route:?}");
                assert!(known.gives_load(chosen), "{route:?}");
            });
        }
    }

    /// The first question may come from the second answer of an obligation.
    #[test]
    fn gives_load_does_not_depend_on_who_asks_first() {
        for route in ROUTES {
            on_sample(route, |functions, known, policy| {
                let first = at_once(functions, policy, None);
                assert!(!is_found(&known), "{route:?}");
                let strict = known.strict();
                assert!(strict.leaves_out_changed(), "{route:?}");
                assert_eq!(asked(functions, &strict), first, "{route:?}");
                assert_eq!(asked(functions, &known), first, "{route:?}");
            });
        }
    }

    /// No fact that a route sets later may reach the summaries that `gives_load` is made with,
    /// whether or not it could change an answer today.
    #[test]
    fn gives_load_is_made_with_the_first_facts_only() {
        for route in ROUTES {
            on_sample(route, |functions, known, _| {
                let early = &known.gives_load.as_ref().unwrap().early;
                let mut first = inert_only(functions);
                first.set_loads(known.loads.clone());
                assert_eq!(format!("{early:?}"), format!("{first:?}"), "{route:?}");
                assert!(!early.leaves_out_changed() && early.gives_load.is_none());
                assert_ne!(format!("{known:?}"), format!("{first:?}"), "{route:?}");
            });
        }
    }

    #[test]
    fn clones_share_the_answer_of_gives_load() {
        for route in ROUTES {
            on_sample(route, |functions, known, _| {
                let copy = known.clone();
                let strict = known.strict().into_owned();
                assert!(!is_found(&copy) && !is_found(&strict), "{route:?}");
                assert!(known.gives_load(named(functions, "handed")), "{route:?}");
                for other in [&copy, &strict] {
                    let (a, b) = (&known.gives_load, &other.gives_load);
                    assert!(Arc::ptr_eq(a.as_ref().unwrap(), b.as_ref().unwrap()));
                    assert!(is_found(other), "{route:?}");
                    assert_eq!(asked(functions, other), asked(functions, &known));
                }
            });
        }
    }

    /// Neither the route nor a question about a function that does not load numbers one.
    #[test]
    fn gives_load_is_not_made_without_a_question() {
        for route in ROUTES {
            on_sample(route, |functions, known, _| {
                assert!(!is_found(&known), "{route:?}");
                assert!(known.loads(named(functions, "handed")), "{route:?}");
                assert!(!known.gives_load(named(functions, "plain")), "{route:?}");
                assert!(!is_found(&known), "{route:?}");
            });
            let (path, source) = sample(route);
            let source = source.replace("dblib", "otherlib");
            let loads = on_route(route, path, source.as_bytes(), POLICY, |_, known, _| {
                known.gives_load.is_some()
            });
            assert_eq!(loads, Ok(false), "{route:?}");
        }
    }

    fn files_below(top: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(top).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files_below(&path, found);
            } else {
                found.push(path);
            }
        }
    }

    #[test]
    fn gives_load_of_every_fixture() {
        let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
        let mut files = Vec::new();
        files_below(&top, &mut files);
        files.sort();
        let mut loading: BTreeMap<Route, usize> = BTreeMap::new();
        for policy in &files {
            if policy.file_name().is_none_or(|name| name != "policy.toml") {
                continue;
            }
            let folder = policy.parent().unwrap();
            let text = std::fs::read_to_string(policy).unwrap();
            for file in files.iter().filter(|file| file.starts_with(folder)) {
                let routes: &[Route] = match file.extension().and_then(|end| end.to_str()) {
                    Some("ts") => &[Route::TypeScript],
                    Some("js") => &[Route::Shared(Grammar::Javascript)],
                    Some("tsx") => &[Route::Shared(Grammar::Tsx)],
                    Some("py") => &[Route::Shared(Grammar::Python)],
                    _ => continue,
                };
                let path = file.strip_prefix(folder).unwrap().to_str().unwrap();
                let source = std::fs::read(file).unwrap();
                for &route in routes {
                    // Not every policy or file of the fixtures is one for every route.
                    let count =
                        on_route(route, path, &source, &text, |functions, known, policy| {
                            let first = at_once(functions, policy, None);
                            for (key, found) in asked(functions, &known) {
                                // A name that is declared twice is not known.
                                let first = first.get(&key).copied().unwrap_or((true, true));
                                assert_eq!(found, first, "{route:?} {} {key:?}", file.display());
                            }
                            first.values().filter(|(loads, _)| *loads).count()
                        });
                    *loading.entry(route).or_default() += count.unwrap_or(0);
                }
            }
        }
        for route in ROUTES {
            assert!(loading[&route] > 0, "{route:?} {loading:?}");
        }
    }
}
