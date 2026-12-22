//! Closure calls and their enclosing owners have separate obligations.
#[allow(dead_code)]
#[path = "shared_straight/adapter.rs"]
mod adapter;
#[allow(dead_code)]
#[path = "shared_straight/fixtures.rs"]
mod fixtures;

use adapter::Outcome;
use fixtures::{path, policy};
use veryn_core::{
    evidence::UnknownCause::{InterproceduralNotSupported, UnsupportedConstruct},
    id::RepoPath,
    ir::{Callee, Instr},
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass::EstablishedUnderModel, TaskState},
};
use veryn_lang::universal::Grammar::{Tsx, Typescript};
use veryn_verify::cold;

fn child_case(code: &str, asynchronous: bool, positive: bool) {
    let source = format!(
        "import {{requirePublisher}} from './auth'; import {{publish{}}} from './store'; export function run(user,doc,hooks){{{code}}}",
        if positive { ",loadDoc" } else { "" }
    );
    let config = |g, child| {
        let mut p = policy(g);
        if asynchronous {
            p = p.replace("kind = \"throws\"", "kind = \"async_throws\"");
        }
        if child {
            p = p.replace("export = \"run\"", "symbol = \"run::f\"");
        }
        p
    };
    // Oxc resolves both bare imports for the parameter-only controls.
    // With a captured checker it stops before either call instead.
    let snapshot = Snapshot::new(
        [(
            RepoPath::new(path(Typescript)).unwrap(),
            FileEntry::new(source.as_str(), Language::TypeScript),
        )]
        .into(),
        Default::default(),
        Default::default(),
        PolicySource::new(
            RepoPath::new("policy.toml").unwrap(),
            config(Typescript, positive),
        ),
    );
    let report = cold::analyze(&snapshot).unwrap();
    let [ob] = report.obligations.as_slice() else {
        panic!("{code}")
    };
    let expected = if positive {
        TaskState::Resolved(EstablishedUnderModel)
    } else {
        TaskState::Unknown(vec![InterproceduralNotSupported])
    };
    assert_eq!(ob.task.state, expected, "{code}");
    assert!(
        ob.task
            .ledger
            .evidence_log()
            .all(|e| e.body().path_witness.is_none())
    );
    for g in [Typescript, Tsx] {
        let r = adapter::run(g, path(g), &source, &config(g, true));
        let defs = &r.lowered.inventory.mapped.index.definitions;
        assert_eq!(
            defs.iter()
                .map(|d| &d.key)
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            defs.len()
        );
        let calls = r
            .lowered
            .bodies
            .iter()
            .flat_map(|b| b.ir.blocks())
            .flat_map(|b| b.instrs())
            .filter_map(|i| match i {
                Instr::Call { callee, .. } => Some(callee),
                _ => None,
            });
        if positive {
            let [Outcome::Checked { task, .. }] = r.outcomes.as_slice() else {
                panic!("{code} {:?} {:?}", r.outcomes, r.lowered.gaps)
            };
            assert_eq!(task.state, expected);
            let imports = calls
                .map(|c| match c {
                    Callee::Import {
                        specifier,
                        imported_name,
                        member_path,
                    } if member_path.is_empty() => (specifier.as_str(), imported_name.as_str()),
                    _ => panic!("{c:?}"),
                })
                .collect::<Vec<_>>();
            assert_eq!(
                imports,
                [
                    ("./store", "loadDoc"),
                    ("./auth", "requirePublisher"),
                    ("./store", "publish")
                ]
            );
        } else {
            for callee in calls {
                assert!(
                    !matches!(callee, Callee::Import { .. } | Callee::Local(_)),
                    "{code} {callee:?}"
                );
            }
            let child = r
                .lowered
                .bodies
                .iter()
                .find(|b| b.ir.key().qualified_symbol() == "run::f")
                .unwrap_or_else(|| panic!("{code} {:?}", r.lowered.gaps));
            let entry = child.ir.entry();
            assert_eq!(
                child.ir.blocks()[entry.index()].terminator(),
                &veryn_core::ir::Terminator::Unknown(veryn_core::ir::UnsupportedReason::Expression)
            );
            let at = child.locations[&veryn_core::ir::Point::Terminator(entry)].operation;
            let offset = if asynchronous {
                176
            } else if code.starts_with('{') {
                164
            } else {
                165
            };
            assert_eq!(
                r.lowered.inventory.mapped.operations[at].span,
                offset..offset + 16,
                "{code}"
            );
            // Both routes give a non-proof. The shared adapter has no
            // interprocedural layer and a gap carries no witness.
            let [Outcome::Gap { site, causes }] = r.outcomes.as_slice() else {
                panic!("{code} {:?}", r.outcomes)
            };
            assert_eq!(site.function().qualified_symbol(), "run::f");
            assert_eq!(site.callee_hint(), "publish");
            assert_eq!(*causes, [UnsupportedConstruct].into());
        }
    }
}
#[test]
fn shadowed_checker_sync() {
    child_case(
        "const requirePublisher=hooks.lookup('p'); const f=()=>{requirePublisher(user,doc); publish(doc);}",
        false,
        false,
    );
}

#[test]
fn shadowed_checker_async() {
    child_case(
        "const requirePublisher=hooks.lookup('p'); const f=async()=>{await requirePublisher(user,doc); publish(doc);}",
        true,
        false,
    );
}

#[test]
fn shadowed_checker_block() {
    child_case(
        "{let requirePublisher=hooks.lookup('p'); const f=()=>{requirePublisher(user,doc); publish(doc);};}",
        false,
        false,
    );
}

#[test]
fn local_parameter_controls() {
    child_case(
        "const f=(user,key)=>{const doc=loadDoc(key); requirePublisher(user,doc); publish(doc);}",
        false,
        true,
    );
    child_case(
        "const f=async(user,key)=>{const doc=loadDoc(key); await requirePublisher(user,doc); publish(doc);}",
        true,
        true,
    );
}

#[test]
fn deferred_sinks() {
    use veryn_lang::universal::Grammar::Python;
    for (g, code, symbol) in [
        (
            Typescript,
            "class C { f=(u,d)=>{guard(u,d); publish(d);} }",
            "run::<anon>",
        ),
        (
            Tsx,
            "class C { f=(u,d)=>{guard(u,d); publish(d);} }",
            "run::<anon>",
        ),
        (
            Tsx,
            "return <A b={(u,d)=>{guard(u,d); publish(d);}}/>;",
            "run::<anon>",
        ),
        (
            Python,
            "@dec\n def f(u,d):\n  guard(u,d)\n  publish(d)",
            "run::f",
        ),
    ] {
        let source = if g == Python {
            format!(
                "from docflow.auth import guard\nfrom docflow.store import publish\ndef run(user,doc):\n {code}"
            )
        } else {
            format!(
                "import {{guard}} from './auth'; import {{publish}} from './store'; export function run(user,doc){{{code}}}"
            )
        };
        let config = policy(g).replace(fixtures::guard_name(g), "guard");
        if g != Python {
            let snapshot = Snapshot::new(
                [(
                    RepoPath::new(path(g)).unwrap(),
                    FileEntry::new(source.as_str(), Language::TypeScript),
                )]
                .into(),
                Default::default(),
                Default::default(),
                PolicySource::new(RepoPath::new("policy.toml").unwrap(), config.clone()),
            );
            let report = cold::analyze(&snapshot).unwrap();
            if g == Typescript {
                let [ob] = report.obligations.as_slice() else {
                    panic!("{code}")
                };
                assert_eq!(
                    ob.task.state,
                    TaskState::Unknown(vec![InterproceduralNotSupported])
                );
            } else {
                // The cold route emits no obligation for these TSX inputs.
                assert!(report.obligations.is_empty());
            }
        }
        let r = adapter::run(
            g,
            path(g),
            &source,
            &config.replace("export = \"run\"", &format!("symbol = \"{symbol}\"")),
        );
        let [Outcome::Gap { site, causes }] = r.outcomes.as_slice() else {
            panic!("{code} {:?}", r.outcomes)
        };
        assert_eq!(site.function().qualified_symbol(), symbol);
        assert_eq!(site.callee_hint(), "publish");
        assert_eq!(*causes, [UnsupportedConstruct].into());
        assert_eq!(r.lowered.sites, [None, None]);
        assert_eq!(r.entry, Some((1, None)));
    }
}

#[test]
fn definition_failure_before_guard() {
    use veryn_lang::universal::Grammar::Python;
    for params in ["x=boom()", "x: Undefined"] {
        let source = format!(
            "from docflow.auth import require_publisher\nfrom docflow.store import publish\ndef run(u,d):\n try:\n  def h({params}): pass\n  require_publisher(u,d)\n except Exception: pass\n publish(d)"
        );
        let r = adapter::run(Python, path(Python), &source, &policy(Python));
        let [Outcome::Gap { site, causes }] = r.outcomes.as_slice() else {
            panic!("{:?}", r.outcomes)
        };
        assert_eq!(site.callee_hint(), "publish");
        assert_eq!(*causes, [UnsupportedConstruct].into());
        assert_eq!(r.entry, Some((0, None)));
        let parent = r.lowered.gaps.iter().find(|g| g.owner == Some(0)).unwrap();
        let at = r.lowered.inventory.mapped.operations[parent.operation.unwrap()]
            .span
            .clone();
        assert_eq!(&source[at], format!("def h({params}): pass"));
        assert!(r.lowered.sites.iter().all(Option::is_none));
    }
}

use veryn_core::evidence::UnknownCause::{
    DynamicCall, GuardActionMismatch, MayMutation, OpaqueCall, UnboundResource,
};
use veryn_lang::universal::Grammar::{self, Python};
use veryn_verify::{perm::transfer::CallModel, vn};

fn source(g: Grammar, body: &str) -> String {
    if g == Python {
        format!(
            "from docflow.auth import require_publisher\nfrom docflow.store import publish\ndef run(user,doc,other):\n {body}"
        )
    } else {
        format!(
            "import {{requirePublisher}} from './auth'; import {{publish}} from './store'; export function run(user,doc,other){{{body}}}"
        )
    }
}
/// The same entry with `doc` as a loaded row, for a right program.
fn loaded_source(g: Grammar, body: &str) -> String {
    let text = source(g, body);
    let (names, more, load) = if g == Python {
        (
            "import publish\n",
            "import publish, load_doc\n",
            "other):\n doc=load_doc(key)\n",
        )
    } else {
        (
            "{publish}",
            "{publish,loadDoc}",
            "other){const doc=loadDoc(key); ",
        )
    };
    let head = if g == Python { "other):\n" } else { "other){" };
    for part in [names, "(user,doc,other)", head] {
        assert_eq!(text.matches(part).count(), 1, "{text}");
    }
    text.replace(names, more)
        .replace(head, load)
        .replace("(user,doc,other)", "(user,key,other)")
}
fn field_policy(g: Grammar) -> String {
    policy(g).replace("arg:1", "arg:1.owner")
        + "[[predicate]]\nname = \"Publisher\"\ninvalidated_by = [\"field_write\", \"alias_mutation\"]\n"
}
fn reference(text: &str, config: String, expected: TaskState) {
    let snapshot = Snapshot::new(
        [(
            RepoPath::new(path(Typescript)).unwrap(),
            FileEntry::new(text, Language::TypeScript),
        )]
        .into(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), config),
    );
    let report = cold::analyze(&snapshot).unwrap();
    let [ob] = report.obligations.as_slice() else {
        panic!("{text}")
    };
    assert_eq!(ob.task.state, expected, "{text}");
    assert_eq!(
        ob.task
            .ledger
            .evidence_log()
            .any(|e| e.body().path_witness.is_some()),
        expected == TaskState::Resolved(veryn_core::task::ResolvedClass::StaticCandidate),
        "{text}"
    );
}
fn gap_at(r: &adapter::Run, span: std::ops::Range<usize>) {
    assert_eq!(r.entry, Some((0, None)));
    let gap = r.lowered.gaps.iter().find(|x| x.owner == Some(0)).unwrap();
    assert_eq!(
        r.lowered.inventory.mapped.operations[gap.operation.unwrap()].span,
        span
    );
    let [Outcome::Gap { site, causes }] = r.outcomes.as_slice() else {
        panic!("{:?}", r.outcomes)
    };
    assert_eq!(site.callee_hint(), "publish");
    assert_eq!(*causes, [UnsupportedConstruct].into());
}
#[test]
fn captured_field_write() {
    // Strictly more conservative: scope/resolve.rs:398 marks a member
    // target Written, which stops recovery in lower/provenance.rs:304.
    for (body, cause) in [
        (
            "requirePublisher(user,doc); const f=()=>{doc.owner=other;}; f(); publish(doc.owner)",
            OpaqueCall,
        ),
        (
            "requirePublisher(user,doc); (()=>{doc.owner=other;})(); publish(doc.owner)",
            DynamicCall,
        ),
    ] {
        for read in [false, true] {
            let ts = source(
                Typescript,
                &format!("{}{body}", if read { "doc.owner; " } else { "" }),
            );
            reference(
                &ts,
                field_policy(Typescript),
                TaskState::Unknown(if read {
                    vec![cause]
                } else {
                    vec![cause, UnboundResource]
                }),
            );
            for g in [Typescript, Tsx] {
                gap_at(
                    &adapter::run(g, path(g), &ts, &field_policy(g)),
                    if read { 121..147 } else { 110..136 },
                );
            }
        }
    }
    for read in [false, true] {
        let py = source(
            Python,
            &format!(
                "{}def g(): doc.owner=other\n require_publisher(user,doc)\n g()\n publish(doc.owner)",
                if read { "doc.owner\n " } else { "" }
            ),
        );
        gap_at(
            &adapter::run(Python, path(Python), &py, &field_policy(Python)),
            if read { 140..167 } else { 129..156 },
        );
    }
}
#[test]
fn import_alias() {
    // Strictly more conservative: lower/provenance.rs:379 excludes
    // escaping imports. Lines 426-439 admit only a coalesced value.
    for (ts, py) in [
        (
            "const check=requirePublisher; const f=()=>check(user,doc); check(user,doc); publish(doc)",
            "check=require_publisher\n f=lambda:check(user,doc)\n check(user,doc)\n publish(doc)",
        ),
        (
            "const check=requirePublisher; check(user,doc); publish(doc)",
            "check=require_publisher\n check(user,doc)\n publish(doc)",
        ),
    ] {
        let text = source(Typescript, ts);
        reference(
            &text,
            policy(Typescript),
            TaskState::Unknown(vec![DynamicCall]),
        );
        for g in [Typescript, Tsx] {
            gap_at(&adapter::run(g, path(g), &text, &policy(g)), 122..138);
        }
        gap_at(
            &adapter::run(Python, path(Python), &source(Python, py), &policy(Python)),
            109..126,
        );
    }
}

fn effects(r: &adapter::Run, field_write: bool, early: bool) {
    use veryn_core::ir::{AllocKind, InstrRef};
    let Some((0, Some(i))) = r.entry else {
        panic!("{:?}", r.lowered.gaps)
    };
    let ir = &r.lowered.bodies[i].ir;
    let values = vn::number(ir, &CallModel::new(&r.policy), Default::default()).unwrap();
    let param = |n| values.param(n).unwrap();
    // The caller may pass objects that reach each other, so giving one parameter
    // away gives all of them away.
    let params: std::collections::BTreeSet<_> = (0..).map_while(|n| values.param(n)).collect();
    let mut alloc = None;
    let mut guard = None;
    let mut projection = None;
    let mut calls = 0;
    for (i, op) in ir.blocks()[ir.entry().index()].instrs().iter().enumerate() {
        let at = InstrRef {
            block: ir.entry(),
            index: i as u32,
        };
        let e = values.instr(at).unwrap();
        match op {
            Instr::FieldRead { .. } if calls == 0 => projection = e.def,
            Instr::Alloc {
                kind: AllocKind::Closure { .. },
                ..
            } => {
                assert_eq!(alloc, None);
                alloc = e.def;
                let expected = if field_write && !early {
                    [param(2)].into()
                } else {
                    params.clone()
                };
                assert_eq!(e.escaped, expected, "{ir}");
                assert!(e.clobbered.is_empty());
            }
            Instr::Call { .. } => {
                calls += 1;
                if calls == 1 {
                    guard = e.def;
                }
                if calls == 2 {
                    assert!(e.opaque_call);
                    let f = alloc.unwrap();
                    assert_eq!(e.escaped, [f, e.def.unwrap()].into(), "{ir}");
                    // The guard may have returned the object it checked.
                    let mut expected = params.clone();
                    expected.extend([guard.unwrap(), f]);
                    expected.extend(projection);
                    assert_eq!(e.clobbered, expected, "{ir}");
                }
            }
            _ => {}
        }
    }
    assert_eq!(calls, 3, "{ir}");
}
#[test]
fn field_write_parameters() {
    for g in [Typescript, Tsx, Python] {
        for immediate in [false, true] {
            let text = match (g, immediate) {
                (Python, false) => {
                    "def run(user,doc,other,check,publish):\n def g(): doc.owner=other\n check(user,doc)\n g()\n publish(doc.owner)"
                }
                // Python lambda bodies are expressions. setattr is the
                // expression equivalent of assignment to a fixed attribute.
                (Python, true) => {
                    "def run(user,doc,other,check,publish):\n check(user,doc)\n (lambda: setattr(doc,'owner',other))()\n publish(doc.owner)"
                }
                (_, false) => {
                    "export function run(user,doc,other,check,publish){check(user,doc); const f=()=>{doc.owner=other;}; f(); publish(doc.owner)}"
                }
                (_, true) => {
                    "export function run(user,doc,other,check,publish){check(user,doc); (()=>{doc.owner=other;})(); publish(doc.owner)}"
                }
            };
            let r = adapter::run(g, path(g), text, &field_policy(g));
            assert!(
                matches!(r.outcomes.as_slice(), [Outcome::Unbound { .. }]),
                "{text} {:?} {:?}",
                r.lowered.gaps,
                r.outcomes
            );
            effects(&r, true, g == Python && !immediate);
        }
    }
}

fn checked(r: &adapter::Run, expected: &TaskState) {
    let [Outcome::Checked { task, .. }] = r.outcomes.as_slice() else {
        panic!("{:?} {:?}", r.outcomes, r.lowered.gaps)
    };
    assert_eq!(&task.state, expected);
    assert!(
        task.ledger
            .evidence_log()
            .all(|e| e.body().path_witness.is_none())
    );
}
#[test]
fn escaping_field() {
    for read in [true, false] {
        for invoke in [false, true] {
            let expected = match (read, invoke) {
                // The policy binds a field of the guard argument, so the call proves no action.
                (true, false) => TaskState::Unknown(vec![GuardActionMismatch]),
                (true, true) => TaskState::Unknown(vec![OpaqueCall]),
                (false, false) => TaskState::Unknown(vec![UnboundResource]),
                (false, true) => TaskState::Unknown(vec![OpaqueCall, UnboundResource]),
            };
            let ts = format!(
                "{}requirePublisher(user,doc); const f=()=>doc; {}publish(doc.owner)",
                if read { "doc.owner; " } else { "" },
                if invoke { "opaque(f); " } else { "" }
            );
            let py = format!(
                "{}require_publisher(user,doc)\n f=lambda: doc\n {}publish(doc.owner)",
                if read { "doc.owner\n " } else { "" },
                if invoke { "opaque(f)\n " } else { "" }
            );
            let source = if read && !invoke {
                loaded_source
            } else {
                source
            };
            reference(
                &source(Typescript, &ts),
                field_policy(Typescript),
                expected.clone(),
            );
            for g in [Typescript, Tsx, Python] {
                let text = source(g, if g == Python { &py } else { &ts });
                let r = adapter::run(g, path(g), &text, &field_policy(g));
                checked(&r, &expected);
                if invoke {
                    effects(&r, false, false);
                }
            }
        }
    }
}

/// The fact that a field write takes away, on the whole loaded row. The function that captures
/// the row proves after the sink only.
#[test]
fn escaping_row() {
    let made = ("const f=()=>doc;", "f=lambda: doc");
    for (ts, py, expected) in [
        (
            format!("requirePublisher(user,doc); publish(doc); {}", made.0),
            format!("require_publisher(user,doc)\n publish(doc)\n {}", made.1),
            Some(TaskState::Resolved(EstablishedUnderModel)),
        ),
        (
            format!("requirePublisher(user,doc); {} publish(doc)", made.0),
            format!("require_publisher(user,doc)\n {}\n publish(doc)", made.1),
            Some(TaskState::Unknown(vec![MayMutation])),
        ),
        (
            format!(
                "requirePublisher(user,doc); {} opaque(f); publish(doc)",
                made.0
            ),
            format!(
                "require_publisher(user,doc)\n {}\n opaque(f)\n publish(doc)",
                made.1
            ),
            Some(TaskState::Unknown(vec![OpaqueCall])),
        ),
        // The write takes the fact away, and the function after the sink costs nothing. The
        // shared adapter has no field write and leaves a gap.
        (
            "requirePublisher(user,doc); doc.owner=other; publish(doc); const f=()=>doc;".into(),
            "require_publisher(user,doc)\n doc.owner=other\n publish(doc)\n f=lambda: doc".into(),
            None,
        ),
    ] {
        let config = |g| field_policy(g).replace("arg:1.owner", "arg:1");
        reference(
            &loaded_source(Typescript, &ts),
            config(Typescript),
            expected.clone().unwrap_or(TaskState::Resolved(
                veryn_core::task::ResolvedClass::StaticCandidate,
            )),
        );
        for g in [Typescript, Tsx, Python] {
            let text = loaded_source(g, if g == Python { &py } else { &ts });
            let r = adapter::run(g, path(g), &text, &config(g));
            match (&expected, r.outcomes.as_slice()) {
                (Some(expected), _) => checked(&r, expected),
                (None, [Outcome::Gap { causes, .. }]) => {
                    assert_eq!(causes, &[UnsupportedConstruct].into(), "{text}");
                }
                (None, other) => panic!("{text}: {other:?}"),
            }
        }
    }
}

#[test]
fn parameter_alias() {
    use veryn_core::ir::{LocalName, Operand};
    for (ts, py) in [
        (
            "const check=other; const f=()=>check(user,doc); check(user,doc); publish(doc)",
            "check=other\n f=lambda:check(user,doc)\n check(user,doc)\n publish(doc)",
        ),
        (
            "const check=other; check(user,doc); publish(doc)",
            "check=other\n check(user,doc)\n publish(doc)",
        ),
    ] {
        let expected = TaskState::Unknown(vec![DynamicCall]);
        reference(
            &source(Typescript, ts),
            policy(Typescript),
            expected.clone(),
        );
        for g in [Typescript, Tsx, Python] {
            let text = source(g, if g == Python { py } else { ts });
            let r = adapter::run(g, path(g), &text, &policy(g));
            checked(&r, &expected);
            let ir = &r.lowered.bodies[r.entry.unwrap().1.unwrap()].ir;
            let local = ir
                .local_ids()
                .find(|&id| ir.local_name(id) == Some(&LocalName::Source("check".into())))
                .unwrap();
            let calls = ir
                .blocks()
                .iter()
                .flat_map(|b| b.instrs())
                .filter_map(|op| match op {
                    Instr::Call { callee, .. } => Some(callee),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(calls.len(), 2);
            let temps = ir
                .blocks()
                .iter()
                .flat_map(|b| b.instrs())
                .filter_map(|op| match op {
                    Instr::Assign {
                        dst,
                        src: Operand::Local(x),
                    } if *x == local => Some(*dst),
                    _ => None,
                })
                .collect::<Vec<_>>();
            let [target] = temps.as_slice() else {
                panic!("{ir}")
            };
            assert_eq!(calls[0], &Callee::Dynamic(Operand::Local(*target)), "{ir}");
        }
    }
}

#[test]
fn caller_obligations() {
    // A named closure call is opaque on Oxc. Same class on shared:
    // closure values have no Local provenance, so the call is dynamic.
    // The check of the first two is a call of `run` itself. They load the row.
    for (ts, py, oxc, shared, own) in [
        (
            "requirePublisher(user,doc); publish(doc); const f=()=>log(user);",
            "require_publisher(user,doc)\n publish(doc)\n f=lambda:log(user)",
            None,
            None,
            true,
        ),
        (
            "requirePublisher(user,doc); const f=()=>log(user); publish(doc)",
            "require_publisher(user,doc)\n f=lambda:log(user)\n publish(doc)",
            Some(MayMutation),
            Some(MayMutation),
            true,
        ),
        (
            "const f=()=>requirePublisher(user,doc); f(); publish(doc)",
            "f=lambda:require_publisher(user,doc)\n f()\n publish(doc)",
            Some(OpaqueCall),
            Some(DynamicCall),
            false,
        ),
        (
            "(()=>requirePublisher(user,doc))(); publish(doc)",
            "(lambda:require_publisher(user,doc))()\n publish(doc)",
            Some(DynamicCall),
            Some(DynamicCall),
            false,
        ),
        (
            "[doc].forEach(d=>requirePublisher(user,d)); publish(doc)",
            "[doc].forEach(lambda d:require_publisher(user,d))\n publish(doc)",
            Some(OpaqueCall),
            Some(OpaqueCall),
            false,
        ),
    ] {
        let state = |cause: Option<_>| {
            cause.map_or(TaskState::Resolved(EstablishedUnderModel), |c| {
                TaskState::Unknown(vec![c])
            })
        };
        let source = if own { loaded_source } else { source };
        reference(&source(Typescript, ts), policy(Typescript), state(oxc));
        for g in [Typescript, Tsx, Python] {
            let text = source(g, if g == Python { py } else { ts });
            let r = adapter::run(g, path(g), &text, &policy(g));
            checked(&r, &state(shared));
            let ir = &r.lowered.bodies[r.entry.unwrap().1.unwrap()].ir;
            let calls = ir
                .blocks()
                .iter()
                .flat_map(|b| b.instrs())
                .filter_map(|op| match op {
                    Instr::Call { callee, .. } => Some(callee),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(calls.len(), if own { 3 } else { 2 }, "{text}");
            assert_eq!(calls.iter().filter(|c|matches!(c,Callee::Import{imported_name,..} if imported_name==fixtures::guard_name(g))).count(),usize::from(own));
        }
    }
}

#[test]
fn child_obligations() {
    // Both non-proof. The shared adapter has no interprocedural layer,
    // and the gap carries no witness.
    for (ts, py, symbol, asynchronous) in [
        (
            "requirePublisher(user,doc); const f=()=>publish(doc); f()",
            "require_publisher(user,doc)\n f=lambda:publish(doc)\n f()",
            "run::<anon>",
            false,
        ),
        (
            "const f=async()=>{await requirePublisher(user,doc); publish(doc);}",
            "async def f():\n  await require_publisher(user,doc)\n  publish(doc)",
            "run::f",
            true,
        ),
    ] {
        let config = |g| {
            if asynchronous {
                policy(g).replace("kind = \"throws\"", "kind = \"async_throws\"")
            } else {
                policy(g)
            }
        };
        reference(
            &source(Typescript, ts),
            config(Typescript),
            TaskState::Unknown(vec![InterproceduralNotSupported]),
        );
        for g in [Typescript, Tsx, Python] {
            let name = if g == Python { symbol } else { "run::f" };
            let text = source(g, if g == Python { py } else { ts });
            let r = adapter::run(
                g,
                path(g),
                &text,
                &config(g).replace("export = \"run\"", &format!("symbol = \"{name}\"")),
            );
            let [Outcome::Gap { site, causes }] = r.outcomes.as_slice() else {
                panic!("{text} {:?}", r.outcomes)
            };
            assert_eq!(site.function().qualified_symbol(), name);
            assert_eq!(site.callee_hint(), "publish");
            assert_eq!(*causes, [UnsupportedConstruct].into());
        }
    }
}

#[test]
fn changed_capture() {
    for (ts, py) in [
        (
            "requirePublisher(user,doc); const f=()=>{doc=other;}; f(); publish(doc)",
            "require_publisher(user,doc)\n def f():\n  nonlocal doc\n  doc=other\n f()\n publish(doc)",
        ),
        (
            "requirePublisher(user,doc); const g=()=>{doc=other;}; const f=()=>doc; opaque(g); publish(doc)",
            "require_publisher(user,doc)\n def g():\n  nonlocal doc\n  doc=other\n f=lambda:doc\n opaque(g)\n publish(doc)",
        ),
        (
            "let d=doc; requirePublisher(user,d); const f=()=>d.owner; d=other; publish(d)",
            "d=doc\n require_publisher(user,d)\n f=lambda:d.owner\n d=other\n publish(d)",
        ),
        (
            "function g(){doc=other;} requirePublisher(user,doc); g(); publish(doc)",
            "def g():\n  nonlocal doc\n  doc=other\n require_publisher(user,doc)\n g()\n publish(doc)",
        ),
    ] {
        reference(
            &source(Typescript, ts),
            policy(Typescript),
            TaskState::Unknown(vec![UnsupportedConstruct]),
        );
        for g in [Typescript, Tsx, Python] {
            let text = source(g, if g == Python { py } else { ts });
            let r = adapter::run(g, path(g), &text, &policy(g));
            let [Outcome::Gap { site, causes }] = r.outcomes.as_slice() else {
                panic!("{text} {:?}", r.outcomes)
            };
            assert_eq!(site.function().qualified_symbol(), "run");
            assert_eq!(*causes, [UnsupportedConstruct].into());
            let ir = &r.lowered.bodies[r
                .entry
                .unwrap()
                .1
                .unwrap_or_else(|| panic!("{text} {:?}", r.lowered.gaps))]
            .ir;
            assert_eq!(
                ir.blocks()[0].terminator(),
                &veryn_core::ir::Terminator::Unknown(veryn_core::ir::UnsupportedReason::Expression)
            );
        }
    }
}

#[test]
fn method_and_module_entry() {
    use veryn_core::id::SemanticKey;
    let run = |name: &str| {
        let method = if name.is_empty() {
            String::new()
        } else {
            format!(
                "class C:\n def {name}(self,user,doc):\n  require_publisher(user,doc)\n  publish(doc)\n"
            )
        };
        let text = format!(
            "from docflow.auth import require_publisher\nfrom docflow.store import publish\n{method}def run(user,doc): publish(doc)"
        );
        adapter::run(Python, path(Python), &text, &policy(Python))
    };
    let key = |name: &str, n| {
        SemanticKey::new(RepoPath::new(path(Python)).unwrap(), name.to_owned(), n).unwrap()
    };
    for (name, ordinal, guard, sink) in [
        ("run", 1, 113..140, 175..187),
        ("different", 0, 119..146, 181..193),
    ] {
        let r = run(name);
        let u = &r.lowered;
        assert_eq!(
            u.inventory
                .mapped
                .index
                .definitions
                .iter()
                .map(|d| d.key.clone())
                .collect::<Vec<_>>(),
            [key(name, 0), key("run", ordinal)]
        );
        assert!(u.bodies.iter().all(|b| b.owner.is_none()));
        assert_eq!(u.sites, [None, None, None]);
        assert_eq!(
            u.gaps
                .iter()
                .map(|gap| {
                    assert_eq!(gap.cause, UnsupportedConstruct);
                    (
                        gap.owner,
                        u.inventory.mapped.operations[gap.operation.unwrap()]
                            .span
                            .clone(),
                    )
                })
                .collect::<Vec<_>>(),
            [(None, 0..4), (Some(0), guard), (Some(1), sink)]
        );
        if name == "run" {
            assert_eq!(r.entry, None);
            assert_eq!(
                r.outcomes,
                [Outcome::Unresolved {
                    rule: 0,
                    candidates: 2
                }]
            );
        } else {
            assert_eq!(r.entry, Some((1, None)));
            let [Outcome::Gap { site, causes }] = r.outcomes.as_slice() else {
                panic!("{:?}", r.outcomes)
            };
            assert_eq!(site.function(), &key("run", 0));
            assert_eq!(site.callee_hint(), "publish");
            assert_eq!(*causes, [UnsupportedConstruct].into());
        }
    }
    let r = run("");
    let [Outcome::Checked { task, .. }] = r.outcomes.as_slice() else {
        panic!("{:?}", r.outcomes)
    };
    assert_eq!(
        task.state,
        TaskState::Resolved(veryn_core::task::ResolvedClass::StaticCandidate)
    );
}

fn shadow_outcome(r: &adapter::Run, symbol: &str, expected: Option<TaskState>) {
    if let Some(state) = expected {
        let [Outcome::Checked { task, .. }] = r.outcomes.as_slice() else {
            panic!("{:?}", r.outcomes)
        };
        assert_eq!(task.state, state);
    } else {
        let [Outcome::Gap { site, causes }] = r.outcomes.as_slice() else {
            panic!("{:?}", r.outcomes)
        };
        assert_eq!(site.function().qualified_symbol(), symbol);
        assert_eq!(site.callee_hint(), "publish");
        assert_eq!(*causes, [UnsupportedConstruct].into());
    }
}

#[test]
fn checker_scopes() {
    // On Oxc an empty nested or module function declaration is summarized:
    // it establishes nothing, so the sink is unguarded (StaticCandidate,
    // like its inlined twin). The shared route stops before the call
    // instead of trusting a local.
    for (prefix, wait, kind) in [("", "", "throws"), ("async ", "await ", "async_throws")] {
        for (outer, cause) in [
            ("function run(x){F}", DynamicCall),
            ("function run(){F let x=other;}", UnsupportedConstruct),
            ("function run(){F var x=other;}", UnsupportedConstruct),
            ("function run(){F function x(){}}", OpaqueCall),
            ("function run(){try{g()}catch(x){F}}", UnsupportedConstruct),
            ("function run(){{let x=other; F}}", UnsupportedConstruct),
            ("function run(x){function mid(){F}}", DynamicCall),
            ("function x(){} function run(){F}", OpaqueCall),
        ]
        .into_iter()
        .map(|(outer, cause)| (outer, Some(cause)))
        .chain([
            ("function run(){F}", Some(DynamicCall)),
            ("function run(){F}", None),
        ]) {
            let arg = if cause == Some(DynamicCall) { "x" } else { "u" };
            // Only the right program loads its row.
            let (row, load, names) = if cause.is_none() {
                ("k", "const d=loadDoc(k);", "publish,loadDoc")
            } else {
                ("d", "", "publish")
            };
            let child =
                format!("const f={prefix}({arg},{row})=>{{{load}{wait}x({arg},d);publish(d);}};");
            let import = if outer.starts_with("function x") {
                ""
            } else {
                "import {x} from './auth'; "
            };
            let text = format!(
                "{import}import {{{names}}} from './store'; {}",
                outer.replace('F', &child)
            );
            let symbol = if outer.contains("mid") {
                "run::mid::f"
            } else {
                "run::f"
            };
            let config = |g| {
                policy(g)
                    .replace("requirePublisher", "x")
                    .replace("export = \"run\"", &format!("symbol = \"{symbol}\""))
                    .replace("throws", kind)
            };
            let expected = match cause {
                Some(OpaqueCall) if outer.contains("function x(){}") => {
                    TaskState::Resolved(veryn_core::task::ResolvedClass::StaticCandidate)
                }
                _ => cause.map_or(TaskState::Resolved(EstablishedUnderModel), |c| {
                    TaskState::Unknown(vec![c])
                }),
            };
            reference(&text, config(Typescript), expected.clone());
            if outer.contains("function x(){}") {
                // The hand-inlined twin of the empty helper: the call is
                // gone, the sink is unguarded, and the witness shows it.
                let twin = format!(
                    "{import}import {{publish}} from './store'; {}",
                    outer.replace('F', &format!("const f={prefix}(u,d)=>{{publish(d);}};"))
                );
                reference(
                    &twin,
                    config(Typescript),
                    TaskState::Resolved(veryn_core::task::ResolvedClass::StaticCandidate),
                );
            }
            for g in [Typescript, Tsx] {
                let r = adapter::run(g, path(g), &text, &config(g));
                shadow_outcome(
                    &r,
                    symbol,
                    matches!(cause, None | Some(DynamicCall)).then(|| expected.clone()),
                );
            }
        }
    }
}

#[test]
fn lambda_scopes() {
    // A lambda has one expression. The guard's result is a different
    // resource, so even the unshadowed import leaves a candidate.
    for (body, state) in [
        (
            "def run():\n f=lambda x,d:publish(x(d,d))",
            Some(TaskState::Unknown(vec![DynamicCall])),
        ),
        ("def run(x):\n f=lambda u,d:publish(x(u,d))", None),
        ("def run():\n f=lambda u,d:publish(x(u,d))\n x=other", None),
        (
            "def run():\n f=[lambda u,d:publish(x(u,d)) for x in xs]",
            None,
        ),
        (
            "def run(x):\n def mid():\n  f=lambda u,d:publish(x(u,d))",
            None,
        ),
        (
            "def run():\n f=lambda u,d:publish(x(u,d))",
            Some(TaskState::Resolved(
                veryn_core::task::ResolvedClass::StaticCandidate,
            )),
        ),
    ] {
        let text = format!("from docflow.auth import x\nfrom docflow.store import publish\n{body}");
        let symbol = if body.contains("mid") {
            "run::mid::<anon>"
        } else {
            "run::<anon>"
        };
        let p = policy(Python)
            .replace("require_publisher", "x")
            .replace("export = \"run\"", &format!("symbol = \"{symbol}\""));
        shadow_outcome(
            &adapter::run(Python, path(Python), &text, &p),
            symbol,
            state,
        );
    }
}

#[test]
fn identity_entries() {
    // Neither g nor sink is imported. Oxc produces no obligations.
    // Shared retains an unbound site, or an ambiguous entry on collision.
    for (src, sym, sink, count) in [
        ("const f = function(){g()}", "f", "g", 1),
        (
            "const a = function run(){g()}; function run(){sink()}",
            "run",
            "sink",
            2,
        ),
        (
            "const a = function run(){g()}; function run(){sink()}",
            "a",
            "g",
            0,
        ),
        (
            "function run(){sink()}\nconst a = function run(){g()}",
            "run",
            "sink",
            1,
        ),
        (
            "function run(){sink()}\nconst a = function run(){g()}",
            "a",
            "g",
            1,
        ),
    ] {
        let config = |g| {
            policy(g)
                .replace("export = \"run\"", &format!("symbol = \"{sym}\""))
                .replace("name = \"publish\"", &format!("name = \"{sink}\""))
        };
        let snapshot = Snapshot::new(
            [(
                RepoPath::new(path(Typescript)).unwrap(),
                FileEntry::new(src, Language::TypeScript),
            )]
            .into(),
            Default::default(),
            Default::default(),
            PolicySource::new(RepoPath::new("policy.toml").unwrap(), config(Typescript)),
        );
        assert!(cold::analyze(&snapshot).unwrap().obligations.is_empty());
        for g in [Typescript, Tsx] {
            let r = adapter::run(g, path(g), src, &config(g));
            if count == 1 {
                let [
                    Outcome::Unbound {
                        site,
                        cause: OpaqueCall,
                    },
                ] = r.outcomes.as_slice()
                else {
                    panic!("{:?}", r.outcomes)
                };
                assert_eq!(site.function().qualified_symbol(), sym);
                assert_eq!(site.callee_hint(), sink);
            } else {
                assert!(
                    matches!(r.outcomes.as_slice(),[Outcome::Unresolved{rule:0,candidates}] if *candidates==count)
                );
            }
        }
    }
}

#[test]
fn shorthand_effects() {
    for (i, body) in [
        "requirePublisher(user,doc); const f=()=>{ ({doc} = ys); }; f(); publish(doc)",
        "doc.owner; requirePublisher(user,doc); const f=()=>({doc}); opaque(f); publish(doc.owner)",
        "requirePublisher(user,doc); const f=()=>{ for (doc of others) {} }; f(); publish(doc)",
    ]
    .into_iter()
    .enumerate()
    {
        let config = if i == 1 {
            field_policy(Typescript)
        } else {
            policy(Typescript)
        };
        let text = source(Typescript, body);
        reference(
            &text,
            config,
            TaskState::Unknown(vec![if i == 1 {
                OpaqueCall
            } else {
                UnsupportedConstruct
            }]),
        );
        for g in [Typescript, Tsx] {
            let config = if i == 1 { field_policy(g) } else { policy(g) };
            let r = adapter::run(g, path(g), &text, &config);
            if i == 1 {
                // Unsupported object syntax in the child prevents proving
                // opaque's provenance, so shared stops at the call.
                gap_at(&r, 170..179);
            } else {
                let [Outcome::Gap { site, causes }] = r.outcomes.as_slice() else {
                    panic!("{:?}", r.outcomes)
                };
                assert_eq!(site.callee_hint(), "publish");
                assert_eq!(*causes, [UnsupportedConstruct].into());
                let parent = &r.lowered.bodies[r.entry.unwrap().1.unwrap()];
                let point = veryn_core::ir::Point::Terminator(parent.ir.entry());
                let at = parent.locations[&point].operation;
                assert_eq!(
                    parent.ir.blocks()[0].terminator(),
                    &veryn_core::ir::Terminator::Unknown(
                        veryn_core::ir::UnsupportedReason::Expression
                    )
                );
                assert_eq!(
                    &text[r.lowered.inventory.mapped.operations[at].span.clone()],
                    if i == 0 {
                        "()=>{ ({doc} = ys); }"
                    } else {
                        "()=>{ for (doc of others) {} }"
                    }
                );
            }
        }
    }
}
