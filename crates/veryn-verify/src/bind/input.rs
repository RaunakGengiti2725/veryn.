//! The neutral per-file input to sink binding. Every lowering route builds
//! one, so a single binder evaluates all routes with the same rules. Trusted
//! metadata (resolved callees, literal arguments) enters only through the
//! constructors below, and each one pairs it with the IR it describes.

use std::collections::{BTreeMap, BTreeSet};

use veryn_core::{
    evidence::UnknownCause,
    id::{SemanticKey, SiteKey},
    ir::{AllocKind, Callee, FunctionIr, Instr, InstrRef, Point},
};
use veryn_lang::{
    shared::{self, scope::Exported},
    ts::lower::{self, LiteralArg, LiteralKind},
};

/// A one-based line and column as the lowering reported it. It is checked
/// only when a scope is built, so an invalid coordinate fails at the same
/// point on every route.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Coord {
    pub line: usize,
    pub column: usize,
}

/// One indexed call. `resolved` and `optional_import` are trusted targets;
/// spelling never supplies either.
#[derive(Debug)]
pub(crate) struct CallRecord<'a> {
    pub site: &'a SiteKey,
    pub resolved: Option<&'a Callee>,
    pub optional_import: Option<&'a Callee>,
    pub construction: bool,
    /// The target comes from a runtime binding, so the emitted call can match
    /// an exact policy.
    pub runtime_origin: bool,
}

/// Everything the binder reads about one function or module body.
#[derive(Debug, Default)]
pub(crate) struct FunctionInput<'a> {
    /// None when the owner was not lowered.
    pub ir: Option<&'a FunctionIr>,
    pub points: Vec<(Point, Coord)>,
    /// Every indexed site in the owner, including sites without a call
    /// instruction.
    pub sites: BTreeMap<&'a SiteKey, Coord>,
    /// Direct literal arguments by site and unshifted positional slot.
    pub literals: BTreeMap<&'a SiteKey, BTreeMap<usize, LiteralArg>>,
    pub spread: BTreeMap<&'a SiteKey, &'a [usize]>,
    /// Why the owner has no IR. Empty when nothing was recorded.
    pub not_lowered: BTreeSet<UnknownCause>,
}

#[derive(Debug, Default)]
pub(crate) struct BindingInput<'a> {
    /// Calls with a trusted record, in syntax order.
    pub calls: Vec<CallRecord<'a>>,
    /// Exported names that denote a local function.
    pub exports: BTreeMap<&'a str, &'a SemanticKey>,
    /// Every function and module key, for symbol uniqueness.
    pub function_keys: Vec<&'a SemanticKey>,
    pub functions: BTreeMap<&'a SemanticKey, FunctionInput<'a>>,
}

fn instruction(f: &FunctionIr, at: InstrRef) -> Option<&Instr> {
    f.block(at.block)?.instrs().get(at.index as usize)
}

fn oxc_coord(loc: &lower::Location) -> Coord {
    Coord {
        line: loc.line as usize,
        column: loc.column as usize,
    }
}

impl<'a> BindingInput<'a> {
    pub(crate) fn from_oxc(lowered: &'a lower::Lowered) -> Self {
        let symbols = &lowered.symbols;
        let module = &lowered.module;
        let mut irs = BTreeMap::new();
        for f in module.functions() {
            irs.entry(f.key()).or_insert(f);
        }
        let functions = lowered
            .locations
            .iter()
            .map(|(key, map)| {
                let input = FunctionInput {
                    ir: irs.get(key).copied(),
                    points: map
                        .points
                        .iter()
                        .map(|(&p, loc)| (p, oxc_coord(loc)))
                        .collect(),
                    sites: map
                        .sites
                        .iter()
                        .map(|(site, loc)| (site, oxc_coord(loc)))
                        .collect(),
                    literals: map
                        .literals
                        .iter()
                        .map(|(site, args)| (site, args.clone()))
                        .collect(),
                    spread: map
                        .spread
                        .iter()
                        .map(|(site, positions)| (site, positions.as_slice()))
                        .collect(),
                    not_lowered: module
                        .coverage()
                        .not_lowered
                        .get(key)
                        .copied()
                        .into_iter()
                        .collect(),
                };
                (key, input)
            })
            .collect();
        Self {
            calls: symbols
                .calls
                .iter()
                .map(|call| CallRecord {
                    site: &call.site,
                    resolved: call.resolved.as_ref(),
                    optional_import: call.optional_import.as_ref(),
                    construction: call.construction,
                    runtime_origin: call.import_eligibility.has_runtime_origin(),
                })
                .collect(),
            exports: symbols
                .exports
                .iter()
                .map(|(name, key)| (name.as_str(), key))
                .collect(),
            function_keys: symbols.functions.iter().map(|f| &f.key).collect(),
            functions,
        }
    }

    /// Only a call instruction kept in its own owner's body gets a record.
    /// Its target is trusted only when lowering proved it (an import or a
    /// local function); an opaque or dynamic target is never resolved. A
    /// literal entry is kept only if it names this exact call and, for an
    /// array, an array allocation in the same body; otherwise the whole entry
    /// for that call is dropped.
    /// `bytes` is the text that `lowered` was lowered from. Every call is
    /// located at the start of the whole call expression (the receiver of a
    /// method call included), as the TypeScript route locates it.
    pub(crate) fn from_shared(lowered: &'a shared::lower::Lowered, bytes: &[u8]) -> Self {
        let index = &lowered.inventory.mapped.index;
        let key_of = |owner: Option<usize>| -> Option<&'a SemanticKey> {
            match owner {
                None => Some(&index.module),
                Some(d) => index.definitions.get(d).map(|d| &d.key),
            }
        };
        let mut functions: BTreeMap<&'a SemanticKey, FunctionInput<'a>> = BTreeMap::new();
        functions.entry(&index.module).or_default();
        for definition in &index.definitions {
            functions.entry(&definition.key).or_default();
        }
        for call in &index.calls {
            functions.entry(call.key.function()).or_default();
        }
        for gap in &lowered.gaps {
            let key = key_of(gap.owner).unwrap_or(&index.module);
            functions
                .entry(key)
                .or_default()
                .not_lowered
                .insert(gap.cause);
        }
        // A body is trusted only if it is the single body of its owner and
        // the owner has no gap. Anything else leaves the owner without IR.
        let mut body_of: BTreeMap<&SemanticKey, Option<usize>> = BTreeMap::new();
        for (b, body) in lowered.bodies.iter().enumerate() {
            let key = body.ir.key();
            let slot = body_of.entry(key).or_insert(Some(b));
            if *slot != Some(b) || key_of(body.owner) != Some(key) {
                *slot = None;
            }
        }
        for (&key, &body) in &body_of {
            let input = functions.entry(key).or_default();
            match body.map(|b| &lowered.bodies[b]) {
                Some(body) if input.not_lowered.is_empty() => {
                    input.ir = Some(&body.ir);
                    input.points = body
                        .locations
                        .iter()
                        .map(|(&p, source)| {
                            let location = &source.location;
                            (
                                p,
                                Coord {
                                    line: location.line,
                                    column: location.column,
                                },
                            )
                        })
                        .collect();
                }
                _ => {
                    input.not_lowered.insert(UnknownCause::UnsupportedConstruct);
                }
            }
        }
        let mut calls = Vec::new();
        for (i, call) in index.calls.iter().enumerate() {
            let key = call.key.function();
            let Some(input) = functions.get_mut(key) else {
                continue;
            };
            input
                .sites
                .insert(&call.key, call_start(bytes, call.span.start));
            let Some(ir) = input.ir else { continue };
            let Some(Some((b, at))) = lowered.sites.get(i).copied() else {
                continue;
            };
            if !std::ptr::eq(&lowered.bodies[b].ir, ir) {
                continue;
            }
            let Some(Instr::Call { site, callee, .. }) = instruction(ir, at) else {
                continue;
            };
            if site != &call.key {
                continue;
            }
            // An optional call may short-circuit, so it never has a trusted
            // target; like the Oxc route it keeps only its import callee as
            // optional_import, which can witness but never guard.
            let (resolved, optional_import) = if lowered.optional_calls.contains(&i) {
                (
                    None,
                    matches!(callee, Callee::Import { .. }).then_some(callee),
                )
            } else {
                let target =
                    matches!(callee, Callee::Import { .. } | Callee::Local(_)).then_some(callee);
                (target, None)
            };
            calls.push(CallRecord {
                site: &call.key,
                resolved,
                optional_import,
                construction: false,
                runtime_origin: true,
            });
            if let Some(slots) = lowered.literals.get(&i)
                && slots.values().all(|arg| literal_matches(ir, at, arg))
            {
                input.literals.insert(&call.key, slots.clone());
            }
        }
        let mut function_keys = vec![&index.module];
        function_keys.extend(index.definitions.iter().map(|d| &d.key));
        Self {
            calls,
            exports: lowered
                .inventory
                .exports
                .names
                .iter()
                .filter_map(|(name, exported)| match exported {
                    Exported::Definition(d) => Some((&**name, &index.definitions.get(*d)?.key)),
                    Exported::Opaque(_) => None,
                })
                .collect(),
            function_keys,
            functions,
        }
    }
}

/// The one-based line and byte column of `offset` in `bytes`, as the shared
/// syntax index counts them.
fn call_start(bytes: &[u8], offset: usize) -> Coord {
    let before = &bytes[..offset.min(bytes.len())];
    let line_start = before
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |i| i + 1);
    Coord {
        line: 1 + before.iter().filter(|&&b| b == b'\n').count(),
        column: 1 + before.len() - line_start,
    }
}

/// A shared literal entry is local to the body of the call it was recorded
/// for. It must name that call, and an array must name an array allocation.
fn literal_matches(ir: &FunctionIr, at: InstrRef, arg: &LiteralArg) -> bool {
    arg.call == at
        && match arg.kind {
            LiteralKind::String => true,
            LiteralKind::DenseArray(alloc) => matches!(
                instruction(ir, alloc),
                Some(Instr::Alloc {
                    kind: AllocKind::Array(_),
                    ..
                })
            ),
        }
}

/// The shared literal map is keyed by original call index. An entry is kept
/// only when it names the kept call instruction of that call and, for an
/// array, an array allocation in the same body. Anything else drops the whole
/// entry, so the sink can never be bound from another call's arguments.
#[test]
fn shared_literal_keys_must_match_the_kept_call() {
    use super::Scope;
    use crate::{
        perm::transfer::{CallClass, CallModel},
        policy,
    };
    use veryn_core::{
        id::{ContentDigest, RepoPath},
        task::{ResolvedClass, TaskState},
    };
    use veryn_lang::universal::Grammar;

    let policy = policy::parse(
        r#"schema_version=0
[[entrypoint]]
match={file="a.ts",export="go"}
principal="param:0"
[[guard]]
callee={import="p",name="guard"}
kind="throws"
establishes={pred="Admin",args=["arg:0","arg:1"]}
[[implies]]
from="Admin(p,r)"
to="Allowed(p,'write',r)"
[[sink]]
callee={import="p",name="query"}
sql_arg=0
params_arg=1
dialect="sqlite"
[sink.tables.t]
key="id"
action_for={UPDATE="write"}
"#,
    )
    .unwrap();
    let model = CallModel::new(&policy);
    // The decoy array holds the guarded key, so binding through it would
    // prove: only the key checks keep the second sink from proving.
    let src = br#"import {guard,query} from 'p';
export function go(u,x,y) { guard(u,x); const z = [x]; query("UPDATE t SET v=1 WHERE id=?", [x]); query("UPDATE t SET v=1 WHERE id=?", [y]); }"#;
    let path = RepoPath::new("a.ts").unwrap();
    let lower = || shared::lower::lower(Grammar::Typescript, &path, src).unwrap();
    let base = lower();
    let calls = &base.inventory.mapped.index.calls;
    let queries: Vec<usize> = (0..calls.len())
        .filter(|&i| calls[i].name.as_deref() == Some("query"))
        .collect();
    assert_eq!(queries.len(), 2);
    let site = |l: &shared::lower::Lowered, i: usize| l.sites[i].unwrap();
    let (body, first) = site(&base, queries[0]);
    let (other_body, second) = site(&base, queries[1]);
    assert_eq!(body, other_body);
    let LiteralKind::DenseArray(array) = base.literals[&queries[0]][&1].kind else {
        panic!("the first query has no array literal");
    };
    let ir = &base.bodies[body].ir;
    let allocs: Vec<InstrRef> = ir
        .block_ids()
        .flat_map(|block| {
            let instrs = ir.block(block).unwrap().instrs();
            instrs.iter().enumerate().filter_map(move |(i, instr)| {
                matches!(
                    instr,
                    Instr::Alloc {
                        kind: AllocKind::Array(_),
                        ..
                    }
                )
                .then_some(InstrRef {
                    block,
                    index: i as u32,
                })
            })
        })
        .collect();
    let decoy = *allocs.iter().find(|&&a| a < array).expect("decoy array");

    let rule = |l: &shared::lower::Lowered| {
        let Some(Instr::Call { callee, .. }) = instruction(&l.bodies[body].ir, first) else {
            panic!("the first query is not a kept call");
        };
        let CallClass::Sink(rule) = model.classify(callee) else {
            panic!("the first query is not a sink");
        };
        rule
    };
    let evaluate = |l: &shared::lower::Lowered, i: usize| {
        let input = BindingInput::from_shared(l, src);
        let key = calls[i].key.function();
        let record = input
            .calls
            .iter()
            .find(|c| c.site == &calls[i].key)
            .unwrap();
        let scope = Scope::new(&input, key, &policy, &model, ContentDigest::of_bytes(src)).unwrap();
        scope.sql(record, rule(l)).unwrap().unwrap().task.state
    };
    let proof = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
    assert_eq!(evaluate(&base, queries[0]), proof);
    assert_ne!(evaluate(&base, queries[1]), proof);

    let unresolved = TaskState::Unknown(vec![UnknownCause::UnresolvedSql]);
    let unbound = TaskState::Unknown(vec![UnknownCause::UnboundResource]);
    // Either slot naming the next call drops the whole entry, so the SQL text
    // is gone as well (a kept string slot would give UnboundResource).
    for slot in [0, 1] {
        let mut copy = lower();
        copy.literals
            .get_mut(&queries[0])
            .unwrap()
            .get_mut(&slot)
            .unwrap()
            .call = second;
        assert_eq!(evaluate(&copy, queries[0]), unresolved, "slot {slot}");
    }
    // The second call's entry moved onto the first call's instruction.
    let mut copy = lower();
    let moved = copy.literals[&queries[1]].clone();
    copy.literals.insert(queries[0], moved.clone());
    assert_eq!(evaluate(&copy, queries[0]), unresolved);
    // An array slot that names an instruction which is not an array
    // allocation drops the whole entry.
    let mut copy = lower();
    copy.literals
        .get_mut(&queries[0])
        .unwrap()
        .get_mut(&1)
        .unwrap()
        .kind = LiteralKind::DenseArray(first);
    assert_eq!(evaluate(&copy, queries[0]), unresolved);
    // A real array allocation that is not this argument survives the key
    // check; the binder's argument check rejects it.
    let mut copy = lower();
    copy.literals
        .get_mut(&queries[0])
        .unwrap()
        .get_mut(&1)
        .unwrap()
        .kind = LiteralKind::DenseArray(decoy);
    assert_eq!(evaluate(&copy, queries[0]), unbound);
}
