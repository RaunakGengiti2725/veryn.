//! A test-only verify adapter over shared lowering. It joins the policy, the
//! syntax index and the lowered bodies through public APIs only, and it never
//! builds a task, ledger or evidence item itself.
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;
use veryn_core::{
    evidence::{Location, UnknownCause},
    id::{ContentDigest, RepoPath, SemanticKey, SiteKey},
    ir::{Callee, FunctionIr, Instr, Point},
    task::VerificationTask,
};
use veryn_lang::{
    shared::lower::{Lowered, lower},
    universal::{self, Grammar},
};
use veryn_verify::{
    budget::Limits,
    interproc::summary,
    perm::{
        compile::{self, Locations, Resource, Sink},
        transfer::{CallClass, CallModel},
    },
    policy::{self, ArgRole, EntryTarget, Policy},
};

#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// A classified sink, evaluated by the checker.
    Checked {
        site: SiteKey,
        call_index: usize,
        task: Box<VerificationTask>,
    },
    /// A sink candidate in an owner, or at a call, that lowering did not keep.
    Gap {
        site: SiteKey,
        causes: BTreeSet<UnknownCause>,
    },
    /// A sink-named call whose callee does not match the sink rule.
    Unbound { site: SiteKey, cause: UnknownCause },
    /// An entrypoint rule with zero or several candidate definitions.
    Unresolved { rule: usize, candidates: usize },
}

pub struct Run {
    pub lowered: Lowered,
    pub inputs: ContentDigest,
    pub policy: Policy,
    /// The selected entry definition and its body, if the owner was lowered.
    pub entry: Option<(usize, Option<usize>)>,
    pub locations: Locations,
    pub outcomes: Vec<Outcome>,
}

/// The canonical inputs manifest: the path, the source text and the policy text.
pub fn manifest(path: &str, source: &str, policy_text: &str) -> BTreeMap<&'static str, String> {
    BTreeMap::from([
        ("path", path.to_owned()),
        ("policy", policy_text.to_owned()),
        ("source", source.to_owned()),
    ])
}

pub fn location(path: &RepoPath, at: &universal::Location) -> Location {
    Location::new(
        path.clone(),
        NonZeroU32::new(u32::try_from(at.line).unwrap()).unwrap(),
        NonZeroU32::new(u32::try_from(at.column).unwrap()).unwrap(),
    )
}

/// The last name segment of each sink pattern.
fn sink_names(policy: &Policy) -> BTreeSet<&str> {
    policy
        .explicit_sinks()
        .iter()
        .map(|rule| rule.callee.method.as_deref().unwrap_or(&rule.callee.name))
        .collect()
}

/// The bodies whose facts the checker trusts, as it picks them for a file: the one body
/// of an owner that has no lowering gap. Another owner stays without facts. This copies
/// the rule of the checker's file input (`bind/input.rs`), which is not a function of
/// its own there.
fn trusted_bodies(lowered: &Lowered) -> Vec<&FunctionIr> {
    let index = &lowered.inventory.mapped.index;
    let key_of = |owner: Option<usize>| match owner {
        None => Some(&index.module),
        Some(d) => index.definitions.get(d).map(|d| &d.key),
    };
    let gapped: BTreeSet<&SemanticKey> = lowered
        .gaps
        .iter()
        .map(|gap| key_of(gap.owner).unwrap_or(&index.module))
        .collect();
    let mut body_of: BTreeMap<&SemanticKey, Option<usize>> = BTreeMap::new();
    for (b, body) in lowered.bodies.iter().enumerate() {
        let key = body.ir.key();
        let slot = body_of.entry(key).or_insert(Some(b));
        if *slot != Some(b) || key_of(body.owner) != Some(key) {
            *slot = None;
        }
    }
    body_of
        .into_iter()
        .filter(|(key, _)| !gapped.contains(key))
        .filter_map(|(_, body)| body.map(|b| &lowered.bodies[b].ir))
        .collect()
}

pub fn run(grammar: Grammar, path: &str, source: &str, policy_text: &str) -> Run {
    run_with(grammar, path, source, policy_text, true)
}

/// [`run`] without the own-writes table, so every closure may write anything: the default
/// of a checker that does not know the file. Only some programs that include this
/// adapter use it.
#[allow(dead_code)]
pub fn run_without_own_writes(
    grammar: Grammar,
    path: &str,
    source: &str,
    policy_text: &str,
) -> Run {
    run_with(grammar, path, source, policy_text, false)
}

fn run_with(
    grammar: Grammar,
    path: &str,
    source: &str,
    policy_text: &str,
    own_writes: bool,
) -> Run {
    let policy = policy::parse(policy_text).unwrap_or_else(|e| panic!("policy: {e:?}"));
    let inputs = ContentDigest::snapshot(&manifest(path, source, policy_text));
    let repo = RepoPath::new(path).unwrap();
    let lowered = lower(grammar, &repo, source.as_bytes())
        .unwrap_or_else(|e| panic!("lowering {path}: {e:?}"));
    let index = &lowered.inventory.mapped.index;
    let names = sink_names(&policy);
    let model = CallModel::new(&policy);
    // What the closures of the file write, as the shared route of the checker knows it.
    let bodies = if own_writes {
        trusted_bodies(&lowered)
    } else {
        Vec::new()
    };
    let summaries = summary::own_writes_only(&bodies);
    let mut outcomes = Vec::new();
    let mut entry = None;
    let mut locations = Locations::new();
    for (rule_index, rule) in policy.entrypoints().iter().enumerate() {
        if rule.file != repo {
            continue;
        }
        let name = match &rule.target {
            EntryTarget::Export(name) | EntryTarget::Symbol(name) => name,
        };
        let candidates: Vec<usize> = index
            .definitions
            .iter()
            .enumerate()
            .filter(|(_, d)| d.key.qualified_symbol() == name)
            .map(|(n, _)| n)
            .collect();
        let [def] = candidates[..] else {
            outcomes.push(Outcome::Unresolved {
                rule: rule_index,
                candidates: candidates.len(),
            });
            continue;
        };
        let key = &index.definitions[def].key;
        let owned: Vec<usize> = (0..index.calls.len())
            .filter(|&i| index.calls[i].key.function() == key)
            .collect();
        let sink_named = |i: usize| {
            index.calls[i]
                .name
                .as_deref()
                .is_some_and(|n| names.contains(n))
        };
        let body = lowered.bodies.iter().position(|b| b.owner == Some(def));
        entry = Some((def, body));
        let owner_causes: BTreeSet<UnknownCause> = lowered
            .gaps
            .iter()
            .filter(|g| g.owner == Some(def))
            .map(|g| g.cause)
            .collect();
        let Some(b) = body else {
            for &i in owned.iter().filter(|&&i| sink_named(i)) {
                outcomes.push(Outcome::Gap {
                    site: index.calls[i].key.clone(),
                    causes: owner_causes.clone(),
                });
            }
            continue;
        };
        let ir = &lowered.bodies[b].ir;
        locations = lowered.bodies[b]
            .locations
            .iter()
            .map(|(point, s)| (*point, location(&repo, &s.location)))
            .collect();
        for &i in &owned {
            let call = &index.calls[i];
            let at = match lowered.sites[i] {
                Some((site_body, at)) if site_body == b => at,
                _ => {
                    if sink_named(i) {
                        // An unkept call in a kept body has no owner gap of its
                        // own; it is reported as unsupported.
                        let mut causes = owner_causes.clone();
                        causes.insert(UnknownCause::UnsupportedConstruct);
                        outcomes.push(Outcome::Gap {
                            site: call.key.clone(),
                            causes,
                        });
                    }
                    continue;
                }
            };
            let Instr::Call { callee, .. } =
                &ir.blocks()[at.block.index()].instrs()[at.index as usize]
            else {
                panic!("site {i} is not a call");
            };
            match model.classify(callee) {
                CallClass::Explicit(sink_rule) => {
                    assert!(sink_rule.context.is_empty());
                    assert!(rule.context.is_empty());
                    let ArgRole::Arg { index: arg, field } = &sink_rule.resource else {
                        panic!("fixtures use argument roles only");
                    };
                    let sink = Sink {
                        at,
                        site: call.key.clone(),
                        action: sink_rule.action.clone(),
                        principal: rule.principal.clone(),
                        resource: Resource::Argument {
                            index: *arg,
                            field: field.clone(),
                        },
                        opaque_sql: false,
                    };
                    let check = |dm| {
                        compile::check_with_summaries(
                            ir,
                            &policy,
                            &sink,
                            &locations,
                            inputs,
                            Limits::default(),
                            &summaries,
                            dm,
                        )
                        .unwrap()
                    };
                    let regular = check(false);
                    let dm = check(true);
                    assert_eq!(regular.task.state, dm.task.state, "check and check_with_dm");
                    outcomes.push(Outcome::Checked {
                        site: call.key.clone(),
                        call_index: i,
                        task: Box::new(regular.task),
                    });
                }
                _ if sink_named(i) => outcomes.push(Outcome::Unbound {
                    site: call.key.clone(),
                    cause: if matches!(callee, Callee::Dynamic(_)) {
                        UnknownCause::DynamicCall
                    } else {
                        UnknownCause::OpaqueCall
                    },
                }),
                _ => {}
            }
        }
    }
    Run {
        lowered,
        inputs,
        policy,
        entry,
        locations,
        outcomes,
    }
}

impl Run {
    /// The IR callee of original call `i`, when it was kept in a body.
    pub fn callee(&self, i: usize) -> Option<&Callee> {
        let (b, at) = self.lowered.sites[i]?;
        match &self.lowered.bodies[b].ir.blocks()[at.block.index()].instrs()[at.index as usize] {
            Instr::Call { callee, .. } => Some(callee),
            _ => None,
        }
    }

    /// The classes of every kept call in the entry body.
    pub fn classes(&self) -> Vec<CallClass<'_>> {
        let model = CallModel::new(&self.policy);
        let Some((_, Some(b))) = self.entry else {
            return Vec::new();
        };
        let ir = &self.lowered.bodies[b].ir;
        ir.blocks()
            .iter()
            .flat_map(|block| block.instrs())
            .filter_map(|instr| match instr {
                Instr::Call { callee, .. } => Some(model.classify(callee)),
                _ => None,
            })
            .collect()
    }

    /// The location of original call `i` in the entry body.
    pub fn call_location(&self, i: usize) -> Location {
        let (_, at) = self.lowered.sites[i].expect("kept call");
        self.locations[&Point::Instr(at)].clone()
    }

    /// Indices of original calls with this syntax name, in source order.
    pub fn calls_named(&self, name: &str) -> Vec<usize> {
        let index = &self.lowered.inventory.mapped.index;
        (0..index.calls.len())
            .filter(|&i| index.calls[i].name.as_deref() == Some(name))
            .collect()
    }

    pub fn checked(&self) -> Vec<(&SiteKey, usize, &VerificationTask)> {
        self.outcomes
            .iter()
            .filter_map(|o| match o {
                Outcome::Checked {
                    site,
                    call_index,
                    task,
                } => Some((site, *call_index, &**task)),
                _ => None,
            })
            .collect()
    }
}
