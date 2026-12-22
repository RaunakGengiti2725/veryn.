//! Deterministic IR programs. Reproduce case n by rerunning this test with
//! the printed seed and inspecting the recorded case and transformation.
#[path = "../src/test_support.rs"]
mod test_support;

use std::collections::{BTreeMap, BTreeSet};

use test_support::{PROPTEST_SEED, SplitMix64};
use veryn_core::canon::to_compact_string;
use veryn_core::evidence::{CoverageStatus, EvidenceClass, Location, UnknownCause};
use veryn_core::id::{ContentDigest, RepoPath, SemanticKey, SiteKey, SiteKind};
use veryn_core::ir::Operand::Local;
use veryn_core::ir::*;
use veryn_core::task::{ResolvedClass, TaskState};
use veryn_verify::budget::Limits;
use veryn_verify::perm::compile::{self, Evaluation, Locations, Resource, Sink};
use veryn_verify::policy::{self, ParamRole, Policy};

const GUARDS: [&str; 5] = [
    "throws",
    "async_throws",
    "returns_bool",
    "async_returns_bool",
    "returns_checked",
];

fn rules() -> Policy {
    let mut text = String::from("schema_version = 0\n");
    for kind in GUARDS {
        let role = if kind == "returns_checked" {
            "ret"
        } else {
            "arg:1"
        };
        text.push_str(&format!(
            r#"
[[guard]]
callee = {{ import = "./test", name = "{kind}" }}
kind = "{kind}"
establishes = {{ pred = "Guard", args = ["arg:0","{role}"] }}
"#
        ));
    }
    text.push_str(
        r#"
[[loader]]
callee = { import = "./test", name = "load" }
returns_row = { table = "workspaces", key_arg = 0 }
[[implies]]
from = "Guard(p,r)"
to = "Allowed(p,'update',r)"
[[predicate]]
name = "Guard"
invalidated_by = ["field_write:name","alias_mutation","await"]
[[predicate]]
name = "Allowed"
invalidated_by = []
"#,
    );
    policy::parse(&text).unwrap()
}

#[derive(Clone, Copy, Debug)]
struct Arm {
    kind: usize,
    wrong: bool,
    during: usize,
    after: usize,
}

impl Arm {
    fn generate(rng: &mut SplitMix64) -> Self {
        Self {
            kind: rng.below(6),
            wrong: rng.below(5) == 0,
            during: rng.below(9),
            after: rng.below(9),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Program {
    arms: [Arm; 2],
    after: usize,
    flip: bool,
    /// Whether the program loads both objects itself. Otherwise they are parameters.
    loaded: bool,
}

#[derive(Clone, Copy, Debug)]
enum Change {
    None,
    Remove,
    Fresh,
    Opaque,
    Guard,
    Shuffle([usize; 6]),
}

struct Builder {
    b: FunctionBuilder,
    key: SemanticKey,
    u: LocalId,
    w: LocalId,
    other: LocalId,
    calls: BTreeMap<String, u32>,
    count: BTreeMap<BlockId, u32>,
    locations: Locations,
}

fn location(line: u32) -> Location {
    Location::new(
        RepoPath::new("generated.ts").unwrap(),
        line.try_into().unwrap(),
        5.try_into().unwrap(),
    )
}

impl Builder {
    fn push(&mut self, block: BlockId, instr: Instr, line: u32) -> InstrRef {
        let n = self.count.entry(block).or_default();
        let at = InstrRef { block, index: *n };
        *n += 1;
        self.locations.insert(Point::Instr(at), location(line));
        self.b.push(block, instr);
        at
    }

    fn call(
        &mut self,
        block: BlockId,
        name: &str,
        args: &[LocalId],
        line: u32,
    ) -> (LocalId, InstrRef, SiteKey) {
        let kind = match name {
            "save" => SiteKind::Sink,
            "opaque" => SiteKind::Call,
            "load" => SiteKind::Loader,
            _ => SiteKind::Guard,
        };
        let ordinal = self.calls.entry(name.to_owned()).or_default();
        let site = SiteKey::new(self.key.clone(), kind, name, *ordinal);
        *ordinal += 1;
        let dst = self.b.temp();
        let at = self.push(
            block,
            Instr::Call {
                dst,
                site: site.clone(),
                args: args.iter().copied().map(Local).collect(),
                callee: Callee::Import {
                    specifier: "./test".into(),
                    imported_name: name.into(),
                    member_path: vec![],
                },
            },
            line,
        );
        (dst, at, site)
    }

    fn event(&mut self, block: BlockId, event: usize, line: u32) {
        match event {
            0..=2 => {}
            3 | 4 => {
                self.push(
                    block,
                    Instr::FieldWrite {
                        obj: Local(self.w),
                        field: Field::new(if event == 3 { "name" } else { "other" }),
                        val: Local(self.other),
                    },
                    line,
                );
            }
            5 => {
                self.call(block, "opaque", &[self.other], line);
            }
            6 => {
                self.call(block, "opaque", &[self.w], line);
            }
            7 => {
                let dst = self.b.temp();
                self.push(
                    block,
                    Instr::Await {
                        dst,
                        src: Local(self.other),
                    },
                    line,
                );
            }
            _ => {
                self.push(
                    block,
                    Instr::Alloc {
                        dst: self.w,
                        kind: AllocKind::Object,
                    },
                    line,
                );
            }
        }
    }

    fn arm(&mut self, blocks: [BlockId; 4], arm: Arm, line: u32, remove: bool) {
        let [start, success, denied, join] = blocks;
        let mut test = None;
        if let Some(kind) = GUARDS.get(arm.kind).filter(|_| !remove) {
            let resource = if arm.wrong { self.other } else { self.w };
            let (mut result, _, _) = self.call(start, kind, &[self.u, resource], line);
            if *kind == "returns_checked" {
                self.push(
                    start,
                    Instr::Assign {
                        dst: self.w,
                        src: Local(result),
                    },
                    line + 1,
                );
            }
            self.event(start, arm.during, line + 2);
            if kind.starts_with("async") {
                let dst = self.b.temp();
                self.push(
                    start,
                    Instr::Await {
                        dst,
                        src: Local(result),
                    },
                    line + 3,
                );
                result = dst;
            }
            if kind.ends_with("bool") {
                test = Some(result);
            }
        } else {
            self.event(start, arm.during, line + 2);
        }
        if let Some(cond) = test {
            self.b.terminate(
                start,
                Terminator::Branch {
                    cond: Local(cond),
                    then_: success,
                    else_: denied,
                },
            );
            self.locations
                .insert(Point::Terminator(start), location(line + 4));
        } else {
            self.b.terminate(start, Terminator::Goto(success));
        }
        self.event(success, arm.after, line + 5);
        self.b.terminate(success, Terminator::Goto(join));
    }
}

fn run(policy: &Policy, p: Program, change: Change) -> Evaluation {
    let key = SemanticKey::new(RepoPath::new("generated.ts").unwrap(), "example", 0).unwrap();
    let mut b = FunctionBuilder::new(key.clone());
    let u = b.param("user");
    let [w, other] = ["ws", "other"].map(|name| match p.loaded {
        true => b.local(name),
        false => b.param(name),
    });
    let c = b.param("cond");
    let keys = p
        .loaded
        .then(|| ["ws_id", "other_id"].map(|name| b.param(name)));
    let start = b.entry();
    let blocks: [BlockId; 6] = std::array::from_fn(|_| b.block());
    let [a, b1, aa, bb, denied, join] = match change {
        Change::Shuffle(order) => order.map(|i| blocks[i]),
        _ => blocks,
    };
    b.terminate(denied, Terminator::Throw(Local(c)));
    let mut f = Builder {
        b,
        key,
        u,
        w,
        other,
        calls: BTreeMap::new(),
        count: BTreeMap::new(),
        locations: Locations::new(),
    };
    for (row, key) in [w, other].into_iter().zip(keys.into_iter().flatten()) {
        let (promise, _, _) = f.call(start, "load", &[key], 1);
        let src = Local(promise);
        f.push(start, Instr::Await { dst: row, src }, 1);
    }
    let (then_, else_) = if p.flip { (b1, a) } else { (a, b1) };
    f.b.terminate(
        start,
        Terminator::Branch {
            cond: Local(c),
            then_,
            else_,
        },
    );
    f.locations.insert(Point::Terminator(start), location(1));
    f.arm(
        [a, aa, denied, join],
        p.arms[0],
        10,
        matches!(change, Change::Remove),
    );
    f.arm([b1, bb, denied, join], p.arms[1], 20, false);
    f.event(join, p.after, 30);
    match change {
        Change::Opaque => {
            f.call(join, "opaque", &[u, w], 31);
        }
        Change::Fresh => f.event(join, 8, 31),
        Change::Guard => {
            f.call(join, "throws", &[u, w], 31);
        }
        _ => {}
    }
    let (_, at, site) = f.call(join, "save", &[w], 32);
    f.b.terminate(join, Terminator::Return(None));
    let ir = f.b.finish().unwrap();
    let sink = Sink {
        at,
        site,
        action: "update".into(),
        principal: ParamRole {
            index: 0,
            fields: Vec::new(),
        },
        resource: Resource::Argument {
            index: 0,
            field: None,
        },
        opaque_sql: false,
    };
    let result = compile::check_with_dm(
        &ir,
        policy,
        &sink,
        &f.locations,
        ContentDigest::snapshot("generated"),
        Limits::default(),
    )
    .unwrap();
    let dm = result
        .dm
        .as_ref()
        .unwrap_or_else(|| panic!("DM skipped for {p:?} {change:?}"));
    assert!(dm.sink_states > 0);
    assert!(
        !result.must_proved || !dm.definitely_missing(),
        "{p:?} {change:?}\n{}",
        ir.to_text()
    );
    if let TaskState::Unknown(causes) = &result.task.state {
        assert!(!causes.contains(&UnknownCause::BudgetExceeded));
    }
    if result.must_proved {
        let evidence = result.task.ledger.evidence_log().next().unwrap().body();
        let coverage = match withheld(&result) {
            Some(_) => CoverageStatus::None,
            None => CoverageStatus::Complete,
        };
        assert_eq!(evidence.coverage, coverage);
        assert_eq!(evidence.bounds, None);
    }
    result
}

/// Why the answer is not a proof although a check holds on every path. The cause stands alone.
fn withheld(result: &Evaluation) -> Option<UnknownCause> {
    let TaskState::Unknown(causes) = &result.task.state else {
        return None;
    };
    match causes.as_slice() {
        [cause @ (UnknownCause::UnboundResource | UnknownCause::MayMutation)]
            if result.must_proved =>
        {
            Some(*cause)
        }
        _ => None,
    }
}

/// Whether a check directly before the statement is a proof: the program loaded the row, no
/// check returned another one, and between load and check nothing is written, replaced or
/// given to unknown code. An `await` and an earlier check of the other row do no harm.
fn last_check_proves(p: Program) -> bool {
    let harmless = |event: usize| matches!(event, 0..=2 | 7);
    p.loaded
        && harmless(p.after)
        && p.arms.iter().all(|arm| {
            harmless(arm.during)
                && harmless(arm.after)
                && GUARDS.get(arm.kind) != Some(&"returns_checked")
        })
}

/// An object that the workspace variable may be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Object {
    Workspace,
    /// What a checked guard returned: any object of the caller, also the user.
    AnyOfCaller,
    /// Allocated by the program. The number tells two of them apart.
    New(usize),
}

impl Object {
    fn is_of_caller(self) -> bool {
        !matches!(self, Self::New(_))
    }
}

/// What the generated events did on one path, see [`changed_before_last_check`].
struct Path {
    workspace: Object,
    written: BTreeSet<Object>,
    given: BTreeSet<Object>,
    given_other: bool,
    /// Objects with a field that holds the other parameter.
    holds_other: BTreeSet<Object>,
}

impl Path {
    fn event(&mut self, event: usize, new: usize) {
        match event {
            3 | 4 => {
                self.written.insert(self.workspace);
                self.holds_other.insert(self.workspace);
            }
            5 => {
                self.given_other = true;
                self.given.extend(&self.holds_other);
            }
            6 => {
                self.given.insert(self.workspace);
                self.given_other |= self.holds_other.contains(&self.workspace);
            }
            8.. => self.workspace = Object::New(new),
            _ => {}
        }
    }
}

/// Whether the user or the workspace may have been changed before a check at the end of the
/// program. It follows the generated events and knows nothing of the checker.
fn changed_before_last_check(p: Program) -> bool {
    let paths = [0, 1].map(|index| {
        let arm = p.arms[index];
        let mut path = Path {
            workspace: if GUARDS.get(arm.kind) == Some(&"returns_checked") {
                Object::AnyOfCaller
            } else {
                Object::Workspace
            },
            written: BTreeSet::new(),
            given: BTreeSet::new(),
            given_other: false,
            holds_other: BTreeSet::new(),
        };
        path.event(arm.during, 2 * index);
        path.event(arm.after, 2 * index + 1);
        path
    });
    let one = paths.iter().all(|path| path.workspace == Object::Workspace);
    let of_caller = paths.iter().any(|path| path.workspace.is_of_caller());
    let hits = |changed: Object, value: Object| {
        changed == value || changed.is_of_caller() && value.is_of_caller()
    };
    let changes_workspace = matches!(p.after, 3 | 4 | 6);
    let user = paths.iter().any(|path| {
        path.written
            .union(&path.given)
            .any(|of| *of == Object::AnyOfCaller)
    }) || changes_workspace && !one && of_caller;
    if user || p.after >= 8 {
        return user;
    }
    let holds = paths
        .iter()
        .any(|path| path.holds_other.contains(&path.workspace));
    let written = paths
        .iter()
        .flat_map(|path| &path.written)
        .any(|of| paths.iter().any(|path| hits(*of, path.workspace)));
    // A gift counts on its own path, for the object that the workspace is there.
    let given = paths
        .iter()
        .any(|path| path.given.iter().any(|of| hits(*of, path.workspace)));
    let given_other = !one
        && paths
            .iter()
            .any(|path| path.given_other && path.workspace.is_of_caller());
    // A merged value has no parameter of its own, so it may be any object of the caller.
    let after = changes_workspace || p.after == 5 && (holds || of_caller && !one);
    written || given || given_other || after
}

/// An object of the caller may be shared, so no program that checks its parameter is a proof.
#[test]
fn must_implies_no_definitely_missing_path_for_a_parameter() {
    let [proofs, unbound, mutated] = must_implies_no_definitely_missing_path(false);
    assert_eq!(proofs, 0);
    assert!(unbound > 0 && mutated > 0);
}

#[test]
fn must_implies_no_definitely_missing_path_for_a_loaded_row() {
    let [proofs, unbound, mutated] = must_implies_no_definitely_missing_path(true);
    assert!(proofs > 0 && unbound > 0 && mutated > 0);
}

/// Counts the proofs, and the proofs withheld for each cause.
fn must_implies_no_definitely_missing_path(loaded: bool) -> [u32; 3] {
    let mut rng = SplitMix64(PROPTEST_SEED);
    let policy = rules();
    let mut counts = BTreeMap::new();
    let mut changed = 0;
    let mut answers = [0; 3];
    let mut count = |result: &Evaluation| match withheld(result) {
        Some(UnknownCause::UnboundResource) => answers[1] += 1,
        Some(_) => answers[2] += 1,
        None => answers[0] += u32::from(result.must_proved),
    };
    let mut delayed = 0;
    let mut mutated = 0;
    let mut changed_before = 0;
    let total = test_support::proptest_config().cases;
    assert_eq!(total, 10_000);
    for index in 0..total {
        let p = Program {
            arms: [Arm::generate(&mut rng), Arm::generate(&mut rng)],
            after: rng.below(9),
            flip: rng.coin(),
            loaded,
        };
        let original = run(&policy, p, Change::None);
        count(&original);
        *counts
            .entry(original.task.state.class().unwrap())
            .or_insert(0u32) += 1;
        if p.arms.iter().any(|arm| (1..=3).contains(&arm.kind)) {
            delayed += 1;
        }
        if p.after >= 3 || p.arms.iter().any(|arm| arm.during >= 3 || arm.after >= 3) {
            mutated += 1;
        }
        if index % 10 == 0 {
            let mut order = [0, 1, 2, 3, 4, 5];
            rng.shuffle(&mut order);
            let shuffled = run(&policy, p, Change::Shuffle(order));
            assert_eq!(
                to_compact_string(&original.task),
                to_compact_string(&shuffled.task),
                "case {index} {p:?}"
            );
            assert!(!run(&policy, p, Change::Fresh).must_proved);
            let last = run(&policy, p, Change::Guard);
            assert!(last.must_proved);
            count(&last);
            let proof = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
            assert_eq!(
                last.task.state == proof,
                last_check_proves(p),
                "case {index} {p:?}"
            );
            // It is never a proof about an object that may have been changed before, unless
            // the checks already were one without it.
            let stale = changed_before_last_check(p);
            assert!(
                last.task.state != proof || !stale || original.task.state == proof,
                "case {index} {p:?}"
            );
            changed_before += u32::from(stale);
            for change in [Change::Remove, Change::Opaque] {
                let revised = run(&policy, p, change);
                assert!(
                    original.must_proved || !revised.must_proved,
                    "case {index} {p:?} {change:?}"
                );
            }
            changed += 1;
        }
    }
    assert_eq!(counts.values().sum::<u32>(), total);
    let mut classes = vec![EvidenceClass::StaticCandidate, EvidenceClass::Unknown];
    classes.extend(loaded.then_some(EvidenceClass::EstablishedUnderModel));
    for class in &classes {
        assert!(counts[class] > 0);
    }
    assert_eq!(counts.len(), classes.len());
    assert!(delayed > 0 && mutated > 0);
    assert!(changed_before > 0 && changed_before < changed);
    assert_eq!(changed, 1000);
    eprintln!(
        "seed={PROPTEST_SEED} loaded={loaded} answers={answers:?} base={total} counts={counts:?} delayed={delayed} mutated={mutated} transformations=5x{changed}"
    );
    answers
}

#[test]
fn witness_uses_canonical_predecessor_across_100_insertions() {
    let policy = rules();
    let missing = Arm {
        kind: 5,
        wrong: false,
        during: 0,
        after: 0,
    };
    let p = Program {
        arms: [missing; 2],
        after: 0,
        flip: false,
        loaded: false,
    };
    let original = run(&policy, p, Change::None);
    let expected = original
        .task
        .ledger
        .evidence_log()
        .next()
        .unwrap()
        .body()
        .path_witness
        .clone()
        .unwrap();
    assert_eq!(expected.steps[0].note, "branch true");
    assert_eq!(expected.steps[0].at, location(1));
    let mut rng = SplitMix64(PROPTEST_SEED);
    let mut seen = BTreeSet::new();
    while seen.len() < 100 {
        let mut order = [0, 1, 2, 3, 4, 5];
        rng.shuffle(&mut order);
        if seen.insert(order) {
            let result = run(&policy, p, Change::Shuffle(order));
            assert_eq!(
                result
                    .task
                    .ledger
                    .evidence_log()
                    .next()
                    .unwrap()
                    .body()
                    .path_witness
                    .as_ref(),
                Some(&expected)
            );
        }
    }
    eprintln!(
        "seed={PROPTEST_SEED} distinct shuffles={} witness={expected:?}",
        seen.len()
    );
}
