//! Helper-sink lifting: a sink inside a same-file helper becomes an
//! obligation of every entry that reaches it through an acyclic chain of
//! direct calls, named by that chain.
//!
//! Requirements are composed bottom-up (callees first): each helper states
//! the sinks it reaches in its own parameters ([`Lifted`]), and an entry
//! decides each one at its call through the ordinary sink decision. A sink
//! keeps its helper-rooted Unknown row unless every way to reach it is
//! covered by lifted rows (no silent obligation loss).

use std::collections::{BTreeMap, BTreeSet};

use veryn_core::evidence::UnknownCause;
use veryn_core::id::{CallLink, SemanticKey, SiteKey};
use veryn_core::ir::{AllocKind, Callee, FunctionCoverage, FunctionIr, Instr, InstrRef};

use super::Summaries;
use super::callgraph;
use crate::perm::compile::{self, Lifted, Sink};
use crate::perm::must;
use crate::policy::Policy;

/// Work bound: lifted requirements instantiated per entry, and composed
/// per helper. Exceeding it makes the entry's lifted rows
/// `Unknown(BudgetExceeded)`; it is never an evidence bound.
pub(crate) const MAX_LIFTED: usize = 256;

/// The key lowering gives a module body.
const MODULE_SYMBOL: &str = "<module>";

/// A sink the binder found inside a helper. `sink.principal` is a
/// placeholder.
pub(crate) struct HelperSink {
    pub key: SemanticKey,
    pub sink: Sink,
    pub array: Option<InstrRef>,
}

/// How the binder sees a function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    /// An entry with a principal (its own causes may still make its rows
    /// Unknown).
    Entry,
    /// No entry rule and no other issue: its sinks are helper sinks.
    Helper,
    Other,
}

#[derive(Clone)]
struct Reached {
    sink: usize,
    chain: Vec<CallLink>,
    outcome: Result<Lifted, UnknownCause>,
    /// See [`Row::strict`].
    strict: Result<Lifted, UnknownCause>,
}

/// One lifted obligation of an entry.
pub(crate) struct Row {
    pub entry: SemanticKey,
    pub call: InstrRef,
    pub call_site: SiteKey,
    /// Index into the helper sinks.
    pub sink: usize,
    /// From the entry's call down to the helper that holds the sink.
    pub chain: Vec<CallLink>,
    pub outcome: Result<Lifted, UnknownCause>,
    /// The same without the checks of changed values, see [`Summaries::strict`].
    pub strict: Result<Lifted, UnknownCause>,
    pub budget_exceeded: bool,
}

pub(crate) struct Plan {
    pub rows: Vec<Row>,
    /// Helper sinks whose helper-rooted row is kept.
    pub keep: BTreeSet<usize>,
}

/// The calls of `function` to same-file helpers, in lowering order, with
/// their chain ordinals.
fn local_calls(function: &FunctionIr) -> Vec<(InstrRef, &SiteKey, &SemanticKey, u32)> {
    let mut out = Vec::new();
    for block in function.block_ids() {
        let Some(body) = function.block(block) else {
            continue;
        };
        for (index, instr) in body.instrs().iter().enumerate() {
            if let Instr::Call {
                site,
                callee: Callee::Local(target),
                ..
            } = instr
            {
                let ordinal = out.len() as u32;
                out.push((
                    InstrRef {
                        block,
                        index: index as u32,
                    },
                    site,
                    target,
                    ordinal,
                ));
            }
        }
    }
    out
}

/// Functions referenced other than as the direct callee of a call. A
/// closure is the only value form the IR gives a same-file function.
fn value_references(functions: &BTreeMap<&SemanticKey, &FunctionIr>) -> BTreeSet<SemanticKey> {
    let mut out = BTreeSet::new();
    for function in functions.values() {
        for block in function.blocks() {
            for instr in block.instrs() {
                if let Instr::Alloc {
                    kind: AllocKind::Closure { func, .. },
                    ..
                } = instr
                {
                    out.insert(func.clone());
                }
            }
        }
    }
    out
}

/// Plans the lifted rows of one file. `functions` has every function of the
/// file with IR. Only a helper in `droppable` (every reference to it in the
/// file is a direct call the IR shows) may lose its helper-rooted row;
/// `referenced` names functions the IR itself shows used as values.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan(
    functions: &BTreeMap<&SemanticKey, &FunctionIr>,
    droppable: &BTreeSet<SemanticKey>,
    sinks: &[HelperSink],
    role: impl Fn(&SemanticKey) -> Role,
    exported: &BTreeSet<&SemanticKey>,
    referenced: &BTreeSet<SemanticKey>,
    policy: &Policy,
    summaries: &Summaries,
) -> Plan {
    let strict = summaries.strict();
    let mut declared: BTreeMap<&str, usize> = BTreeMap::new();
    for key in functions.keys() {
        *declared.entry(key.qualified_symbol()).or_default() += 1;
    }
    let nodes: BTreeSet<SemanticKey> = functions
        .iter()
        .filter(|(key, function)| {
            declared[key.qualified_symbol()] == 1
                && key.qualified_symbol() != MODULE_SYMBOL
                && function.coverage() == FunctionCoverage::Complete
        })
        .map(|(key, _)| (*key).clone())
        .collect();
    let calls: BTreeMap<&SemanticKey, Vec<_>> = functions
        .iter()
        .map(|(key, function)| (*key, local_calls(function)))
        .collect();
    let mut edges: BTreeMap<SemanticKey, BTreeSet<SemanticKey>> = BTreeMap::new();
    let mut callers: BTreeMap<&SemanticKey, BTreeSet<&SemanticKey>> = BTreeMap::new();
    for (key, list) in &calls {
        for &(_, _, target, _) in list {
            callers.entry(target).or_default().insert(*key);
            if nodes.contains(*key) && nodes.contains(target) {
                edges
                    .entry((*key).clone())
                    .or_default()
                    .insert(target.clone());
            }
        }
    }
    let mut recursive = BTreeSet::new();
    let components = callgraph::components(&nodes, &edges);
    for component in &components {
        if callgraph::is_recursive(component, &edges) {
            recursive.extend(component.iter().cloned());
        }
    }
    let liftable = |key: &SemanticKey| nodes.contains(key) && !recursive.contains(key);

    // Requirements reached from each function, callees first.
    let mut reached: BTreeMap<SemanticKey, Vec<Reached>> = BTreeMap::new();
    let mut overflow: BTreeSet<SemanticKey> = BTreeSet::new();
    let mut reach: BTreeMap<SemanticKey, BTreeSet<usize>> = BTreeMap::new();
    for key in components.iter().flatten().filter(|key| liftable(key)) {
        let function = functions[key];
        let mut list = Vec::new();
        let mut sinks_here = BTreeSet::new();
        let mut over = false;
        for (index, helper) in sinks.iter().enumerate().filter(|(_, s)| s.key == *key) {
            sinks_here.insert(index);
            let describe = |summaries: &Summaries| {
                compile::describe_sink(function, policy, &helper.sink, helper.array, summaries)
            };
            list.push(Reached {
                sink: index,
                chain: Vec::new(),
                outcome: describe(summaries),
                strict: describe(&strict),
            });
        }
        let mut analysis = None;
        for &(at, _, target, ordinal) in &calls[key] {
            let Some(inner) = reached.get(target).filter(|list| !list.is_empty()) else {
                continue;
            };
            over |= overflow.contains(target);
            sinks_here.extend(reach.get(target).into_iter().flatten().copied());
            let analyze = |summaries: &Summaries| {
                compile::helper_analysis(function, policy, None, None, summaries)
            };
            let (analysis, strict_analysis) =
                analysis.get_or_insert_with(|| (analyze(summaries), analyze(&strict)));
            for r in inner {
                if list.len() >= MAX_LIFTED {
                    over = true;
                    break;
                }
                let compose = |analysis: &Result<must::Analysis, UnknownCause>,
                               inner: &Result<Lifted, UnknownCause>,
                               summaries: &Summaries| {
                    match (analysis, inner) {
                        (Ok(analysis), Ok(lifted)) => {
                            compile::compose(function, policy, analysis, at, lifted, summaries)
                        }
                        (Err(cause), _) | (_, Err(cause)) => Err(*cause),
                    }
                };
                let outcome = compose(analysis, &r.outcome, summaries);
                let strict = compose(strict_analysis, &r.strict, &strict);
                let mut chain = vec![CallLink::new(key.clone(), ordinal)];
                chain.extend(r.chain.iter().cloned());
                list.push(Reached {
                    sink: r.sink,
                    chain,
                    outcome,
                    strict,
                });
            }
        }
        if over {
            overflow.insert(key.clone());
        }
        reach.insert(key.clone(), sinks_here);
        reached.insert(key.clone(), list);
    }

    // Lifted rows of each entry.
    let mut rows = Vec::new();
    let mut keep = BTreeSet::new();
    for key in functions.keys() {
        if role(key) != Role::Entry || !liftable(key) {
            continue;
        }
        let mut mine = Vec::new();
        let mut over = false;
        for &(at, site, target, ordinal) in &calls[*key] {
            let Some(inner) = reached.get(target) else {
                continue;
            };
            if overflow.contains(target) {
                over = true;
                keep.extend(reach.get(target).into_iter().flatten().copied());
            }
            for r in inner {
                if mine.len() >= MAX_LIFTED {
                    over = true;
                    keep.extend(reach.get(target).into_iter().flatten().copied());
                    break;
                }
                let mut chain = vec![CallLink::new((*key).clone(), ordinal)];
                chain.extend(r.chain.iter().cloned());
                mine.push(Row {
                    entry: (*key).clone(),
                    call: at,
                    call_site: site.clone(),
                    sink: r.sink,
                    chain,
                    outcome: r.outcome.clone(),
                    strict: r.strict.clone(),
                    budget_exceeded: false,
                });
            }
        }
        if over {
            for row in &mut mine {
                row.budget_exceeded = true;
            }
        }
        rows.extend(mine);
    }

    // No silent obligation loss: a helper-rooted row is dropped only when
    // every caller of the helper, transitively, is covered.
    let mut memo: BTreeMap<SemanticKey, bool> = BTreeMap::new();
    for (index, helper) in sinks.iter().enumerate() {
        let covered = covered_helper(
            &helper.key,
            &role,
            &liftable,
            &|key: &SemanticKey| liftable(key) && droppable.contains(key),
            exported,
            referenced,
            &callers,
            &mut memo,
            &mut BTreeSet::new(),
        );
        if !covered {
            keep.insert(index);
        }
    }
    Plan { rows, keep }
}

/// A helper is covered when it is a plain helper, never referenced except
/// as a direct callee, and every caller is a covered entry or a covered
/// helper.
#[allow(clippy::too_many_arguments)]
fn covered_helper(
    key: &SemanticKey,
    role: &impl Fn(&SemanticKey) -> Role,
    liftable: &impl Fn(&SemanticKey) -> bool,
    droppable: &impl Fn(&SemanticKey) -> bool,
    exported: &BTreeSet<&SemanticKey>,
    referenced: &BTreeSet<SemanticKey>,
    callers: &BTreeMap<&SemanticKey, BTreeSet<&SemanticKey>>,
    memo: &mut BTreeMap<SemanticKey, bool>,
    visiting: &mut BTreeSet<SemanticKey>,
) -> bool {
    if let Some(known) = memo.get(key) {
        return *known;
    }
    if !visiting.insert(key.clone()) {
        return false;
    }
    let covered = role(key) == Role::Helper
        && droppable(key)
        && !exported.contains(key)
        && !referenced.contains(key)
        && callers.get(key).is_some_and(|set| {
            !set.is_empty()
                && set.iter().all(|caller| {
                    (role(caller) == Role::Entry && liftable(caller))
                        || covered_helper(
                            caller, role, liftable, droppable, exported, referenced, callers, memo,
                            visiting,
                        )
                })
        });
    visiting.remove(key);
    memo.insert(key.clone(), covered);
    covered
}

/// See [`value_references`].
pub(crate) fn referenced(functions: &BTreeMap<&SemanticKey, &FunctionIr>) -> BTreeSet<SemanticKey> {
    value_references(functions)
}

/// Whole-identifier occurrences of `name` in `text`. Every reference to a
/// same-file function, call or value, spells its name, so a count equal to
/// one declaration plus the direct calls the IR shows proves there is no
/// other reference. Anything else (comments, strings, a property of the
/// same name) only keeps a row.
pub(crate) fn occurrences(text: &[u8], name: &str) -> usize {
    let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80;
    let name = name.as_bytes();
    if name.is_empty() || !name.iter().all(|&b| ident(b)) {
        return usize::MAX;
    }
    let mut count = 0;
    let mut at = 0;
    while at + name.len() <= text.len() {
        if &text[at..at + name.len()] == name
            && (at == 0 || !ident(text[at - 1]))
            && text.get(at + name.len()).is_none_or(|&b| !ident(b))
        {
            count += 1;
            at += name.len();
        } else {
            at += 1;
        }
    }
    count
}

/// Direct calls to `key` in the IR of `functions`.
pub(crate) fn direct_calls(
    functions: &BTreeMap<&SemanticKey, &FunctionIr>,
    key: &SemanticKey,
) -> usize {
    functions
        .values()
        .map(|f| local_calls(f).iter().filter(|c| c.2 == key).count())
        .sum()
}
