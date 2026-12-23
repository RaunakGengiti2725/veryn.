//! Verifier handling of shared finalizers (D81): one body entered by
//! several pending completions, each resuming only its own continuation.
//!
//! Programs are written in a tiny structured form and lowered here, in
//! test-only code, to hand-built IR. G is a throwing guard `admin(user,
//! doc)`, S is the sink `sink(doc)`, and `work()`, `cleanup()` and
//! `other()` are opaque calls that may throw. Conditions are opaque.
//! The T17 oracle enumerates concrete paths with the core interpreter in
//! `finally_paths.rs` and shares no logic with perm/ or vn/.
//!
//! A `finally` between the check and the write takes the proof away today, whatever stands in
//! it. So the tests ask two questions: whether the permission reaches the sink, which is what
//! the handling of finalizers decides, and what the final answer is. [`holds`] asks both and
//! has a proving twin, the same program with one more check right before the sink.
#[path = "../../veryn-core/tests/support/finally_paths.rs"]
mod finally_paths;

use std::collections::BTreeMap;

use veryn_core::evidence::{Location, UnknownCause};
use veryn_core::fact::PredicateKind;
use veryn_core::id::{ContentDigest, RepoPath, SemanticKey, SiteKey, SiteKind};
use veryn_core::ir::*;
use veryn_core::task::{ResolvedClass, TaskState};
use veryn_verify::budget::{Budget, Limits};
use veryn_verify::perm::compile::{self, Evaluation, Locations, Resource, Sink};
use veryn_verify::perm::{Argument, FactKey, must};
use veryn_verify::policy::{self, ParamRole};
use veryn_verify::vn;

const ADMIN: &str = r#"schema_version = 0
[[guard]]
callee = { import = "./auth", name = "admin" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
[[implies]]
from = "Admin(p,r)"
to = "Allowed(p,'update',r)"
[[non_guard]]
callee = { import = "./ops", name = "sink" }
pure = true
[[non_guard]]
callee = { import = "./ops", name = "s1" }
pure = true
[[non_guard]]
callee = { import = "./ops", name = "s2" }
pure = true
"#;

/// Statements of the structured test language.
#[derive(Clone, Debug)]
enum S {
    /// The guard, a call that may throw.
    G,
    /// A sink on doc. Only the sink under test receives doc.
    Sink(&'static str),
    /// An opaque call that may throw.
    Work(&'static str),
    /// An opaque call that cannot throw here.
    Plain(&'static str),
    /// `doc.tenantId = other` through an alias of doc.
    AliasWrite,
    /// `alias.tenantId = 1`.
    AliasWriteNumber,
    /// `doc = other`.
    Reassign,
    /// `alias = doc`.
    Alias,
    /// Control flow the frontend does not lower (an `Unknown` terminator).
    Halt,
    /// One protected straight-line block: each named call is a Region
    /// mark sharing one handler; `admin` is the guard.
    Marked(Vec<&'static str>),
    If(Vec<S>, Vec<S>),
    /// `while (c)`.
    While(Vec<S>),
    /// `while (true)`.
    Loop(Vec<S>),
    Return,
    /// Return doc's current value.
    ReturnDoc,
    Throw,
    /// Leave the n-th enclosing loop, innermost 0.
    Break(usize),
    Continue(usize),
    Try {
        body: Vec<S>,
        catch: Option<Vec<S>>,
        finally: Option<Vec<S>>,
    },
}
use S::*;

fn try_finally(body: Vec<S>, finally: Vec<S>) -> S {
    Try {
        body,
        catch: None,
        finally: Some(finally),
    }
}

fn when(then_: Vec<S>) -> S {
    If(then_, vec![])
}

#[derive(Clone, Copy)]
enum Frame {
    Loop { header: BlockId, exit: BlockId },
    Catch { entry: BlockId },
    Finally { tag: usize, owner: Option<usize> },
    InFinally { outer: Option<usize> },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Abrupt {
    Return,
    Throw,
    Break(usize),
    Continue(usize),
}

struct Lower {
    b: FunctionBuilder,
    key: SemanticKey,
    at: BlockId,
    owner: Option<usize>,
    owners: BTreeMap<BlockId, Option<usize>>,
    /// Lowering tag to declared finalizer.
    ids: BTreeMap<usize, FinalizerId>,
    tags: usize,
    stack: Vec<Frame>,
    ordinals: BTreeMap<String, u32>,
    user: LocalId,
    doc: LocalId,
    other: LocalId,
    alias: LocalId,
    target: &'static str,
    ret: Option<LocalId>,
}

fn key() -> SemanticKey {
    SemanticKey::new(RepoPath::new("src/finally.ts").unwrap(), "run", 0).unwrap()
}

fn import(name: &str) -> Callee {
    let specifier = if name == "admin" { "./auth" } else { "./ops" };
    Callee::Import {
        specifier: specifier.into(),
        imported_name: name.into(),
        member_path: vec![],
    }
}

impl Lower {
    fn new(target: &'static str) -> Self {
        let key = key();
        let mut b = FunctionBuilder::new(key.clone());
        let user = b.param("user");
        let doc = b.param("doc");
        let other = b.param("other");
        let alias = b.local("alias");
        let at = b.entry();
        Self {
            b,
            key,
            at,
            owner: None,
            owners: BTreeMap::from([(at, None)]),
            ids: BTreeMap::new(),
            tags: 0,
            stack: vec![],
            ordinals: BTreeMap::new(),
            user,
            doc,
            other,
            alias,
            target,
            ret: None,
        }
    }

    fn block_in(&mut self, owner: Option<usize>) -> BlockId {
        let id = self.b.block();
        self.owners.insert(id, owner);
        id
    }

    fn block(&mut self) -> BlockId {
        self.block_in(self.owner)
    }

    fn goto(&mut self, to: BlockId) {
        self.b.terminate(self.at, Terminator::Goto(to));
    }

    fn call(&mut self, name: &str, kind: SiteKind, args: Vec<LocalId>) -> LocalId {
        let ordinal = self.ordinals.entry(name.to_owned()).or_default();
        let site = SiteKey::new(self.key.clone(), kind, name, *ordinal);
        *ordinal += 1;
        let dst = self.b.temp();
        self.b.push(
            self.at,
            Instr::Call {
                dst,
                site,
                callee: import(name),
                args: args.into_iter().map(Operand::Local).collect(),
            },
        );
        dst
    }

    /// End the block after a call that may throw.
    fn fallible(&mut self) {
        let normal = self.block();
        let unwind = self.block();
        self.b
            .terminate(self.at, Terminator::Completion { normal, unwind });
        self.at = unwind;
        self.abrupt(Abrupt::Throw);
        self.at = normal;
    }

    fn cond(&mut self) -> Operand {
        Operand::Local(self.call("cond", SiteKind::Call, vec![]))
    }

    /// Route an abrupt completion outward through the frames in scope.
    /// IR rule: a resume continues its own kind directly (Return, Throw,
    /// or EnterFinally of the same kind; Goto only for normal, break and
    /// continue), so a return or throw adds no hop when it leaves a body.
    fn abrupt(&mut self, what: Abrupt) {
        let mut loops = 0;
        let mut resumed = false;
        for index in (0..self.stack.len()).rev() {
            match self.stack[index] {
                Frame::InFinally { outer } => {
                    // A body block leaves by an ordinary edge; a return or
                    // throw resume must not, and its terminator ends the path.
                    if !resumed || matches!(what, Abrupt::Break(_) | Abrupt::Continue(_)) {
                        // Leaving a finalizer body by an ordinary edge.
                        let next = self.block_in(outer);
                        self.goto(next);
                        self.at = next;
                        resumed = false;
                    }
                }
                Frame::Catch { entry } if what == Abrupt::Throw => {
                    if resumed {
                        // A rethrow resume cannot jump to a handler in this
                        // IR form; the exception leaves the function.
                        break;
                    }
                    self.goto(entry);
                    return;
                }
                Frame::Catch { .. } => {}
                Frame::Finally { tag, owner } => {
                    let kind = match what {
                        Abrupt::Return => PendingKind::Return,
                        Abrupt::Throw => PendingKind::Throw,
                        Abrupt::Break(_) => PendingKind::Break,
                        Abrupt::Continue(_) => PendingKind::Continue,
                    };
                    let resume = self.block_in(owner);
                    let f = self.ids[&tag];
                    self.b.enter_finally(self.at, f, kind, resume);
                    self.at = resume;
                    resumed = true;
                }
                Frame::Loop { header, exit } => match what {
                    Abrupt::Break(n) | Abrupt::Continue(n) if n == loops => {
                        let to = if matches!(what, Abrupt::Break(_)) {
                            exit
                        } else {
                            header
                        };
                        self.goto(to);
                        return;
                    }
                    _ => loops += 1,
                },
            }
        }
        let term = match what {
            Abrupt::Return => Terminator::Return(self.ret.take().map(Operand::Local)),
            Abrupt::Throw => Terminator::Throw(Operand::This),
            _ => panic!("break or continue outside a loop"),
        };
        self.b.terminate(self.at, term);
    }

    fn seq(&mut self, stmts: &[S]) {
        for stmt in stmts {
            self.stmt(stmt);
        }
    }

    /// Continue in a fresh block after an abrupt statement.
    fn dead(&mut self) {
        self.at = self.block();
    }

    fn stmt(&mut self, stmt: &S) {
        match stmt {
            G => {
                self.call("admin", SiteKind::Guard, vec![self.user, self.doc]);
                self.fallible();
            }
            Sink(name) => {
                let args = if *name == self.target {
                    vec![self.doc]
                } else {
                    vec![]
                };
                self.call(name, SiteKind::Sink, args);
            }
            Work(name) => {
                self.call(name, SiteKind::Call, vec![]);
                self.fallible();
            }
            Plain(name) => {
                self.call(name, SiteKind::Call, vec![]);
            }
            AliasWrite => {
                self.b.push(
                    self.at,
                    Instr::FieldWrite {
                        obj: Operand::Local(self.alias),
                        field: Field::new("tenantId"),
                        val: Operand::Local(self.other),
                    },
                );
            }
            AliasWriteNumber => {
                self.b.push(
                    self.at,
                    Instr::FieldWrite {
                        obj: Operand::Local(self.alias),
                        field: Field::new("tenantId"),
                        val: Operand::Const(ConstValue::Num("1".to_owned())),
                    },
                );
            }
            Reassign => {
                self.b.push(
                    self.at,
                    Instr::Assign {
                        dst: self.doc,
                        src: Operand::Local(self.other),
                    },
                );
            }
            Alias => {
                self.b.push(
                    self.at,
                    Instr::Assign {
                        dst: self.alias,
                        src: Operand::Local(self.doc),
                    },
                );
            }
            Halt => {
                self.b
                    .terminate(self.at, Terminator::Unknown(UnsupportedReason::DynamicCode));
                self.dead();
            }
            Marked(names) => {
                let start = self.block();
                self.goto(start);
                self.at = start;
                for name in names {
                    if *name == "admin" {
                        self.call("admin", SiteKind::Guard, vec![self.user, self.doc]);
                    } else {
                        self.call(name, SiteKind::Call, vec![]);
                    }
                }
                let (normal, unwind) = (self.block(), self.block());
                self.b.terminate(
                    self.at,
                    Terminator::Region {
                        marks: (0..names.len() as u32).collect(),
                        normal,
                        unwind,
                    },
                );
                self.at = unwind;
                self.abrupt(Abrupt::Throw);
                self.at = normal;
            }
            If(then_, else_) => {
                let cond = self.cond();
                let (t, e, join) = (self.block(), self.block(), self.block());
                self.b.terminate(
                    self.at,
                    Terminator::Branch {
                        cond,
                        then_: t,
                        else_: e,
                    },
                );
                for (start, arm) in [(t, then_), (e, else_)] {
                    self.at = start;
                    self.seq(arm);
                    self.goto(join);
                }
                self.at = join;
            }
            While(body) | Loop(body) => {
                let header = self.block();
                let (entry, exit) = (self.block(), self.block());
                self.goto(header);
                self.at = header;
                if matches!(stmt, While(_)) {
                    let cond = self.cond();
                    self.b.terminate(
                        header,
                        Terminator::Branch {
                            cond,
                            then_: entry,
                            else_: exit,
                        },
                    );
                } else {
                    self.goto(entry);
                }
                self.stack.push(Frame::Loop { header, exit });
                self.at = entry;
                self.seq(body);
                self.goto(header);
                self.stack.pop();
                self.at = exit;
            }
            Return | ReturnDoc | Throw | Break(_) | Continue(_) => {
                let what = match stmt {
                    Return => Abrupt::Return,
                    ReturnDoc => {
                        // The pending return saves doc's current value.
                        let saved = self.b.temp();
                        self.b.push(
                            self.at,
                            Instr::Assign {
                                dst: saved,
                                src: Operand::Local(self.doc),
                            },
                        );
                        self.ret = Some(saved);
                        Abrupt::Return
                    }
                    Throw => Abrupt::Throw,
                    Break(n) => Abrupt::Break(*n),
                    Continue(n) => Abrupt::Continue(*n),
                    _ => unreachable!(),
                };
                self.abrupt(what);
                self.dead();
            }
            Try {
                body,
                catch,
                finally,
            } => self.try_stmt(body, catch.as_deref(), finally.as_deref()),
        }
    }

    fn try_stmt(&mut self, body: &[S], catch: Option<&[S]>, finally: Option<&[S]>) {
        let owner = self.owner;
        let start = self.at;
        let mut frames = 0;
        if let Some(cleanup) = finally {
            // Lower the body first: its exits depend only on outer frames.
            let tag = self.tags;
            self.tags += 1;
            let entry = self.block_in(Some(tag));
            self.owner = Some(tag);
            self.at = entry;
            self.stack.push(Frame::InFinally { outer: owner });
            self.seq(cleanup);
            self.stack.pop();
            let exit = self.at;
            self.owner = owner;
            let blocks = self
                .owners
                .iter()
                .filter(|(_, o)| **o == Some(tag))
                .map(|(b, _)| *b)
                .collect::<Vec<_>>();
            let f = self.b.finalizer(entry, blocks);
            self.b.exit_finally(exit, f);
            self.ids.insert(tag, f);
            self.stack.push(Frame::Finally { tag, owner });
            frames += 1;
        }
        let handler = catch.map(|_| self.block());
        if let Some(entry) = handler {
            self.stack.push(Frame::Catch { entry });
        }
        self.at = start;
        self.seq(body);
        let mut ends = vec![self.at];
        if let (Some(entry), Some(stmts)) = (handler, catch) {
            self.stack.pop();
            self.at = entry;
            self.seq(stmts);
            ends.push(self.at);
        }
        let after = self.block();
        for end in ends {
            self.at = end;
            if frames == 1 {
                let Frame::Finally { tag, .. } = *self.stack.last().unwrap() else {
                    unreachable!()
                };
                let resume = self.block_in(owner);
                let f = self.ids[&tag];
                self.b.enter_finally(end, f, PendingKind::Normal, resume);
                self.at = resume;
            }
            self.goto(after);
        }
        for _ in 0..frames {
            self.stack.pop();
        }
        self.at = after;
    }

    fn finish(mut self) -> FunctionIr {
        self.b.terminate(self.at, Terminator::Return(None));
        self.b.finish().unwrap()
    }
}

fn build(program: &[S], target: &'static str) -> FunctionIr {
    let mut lower = Lower::new(target);
    lower.seq(program);
    lower.finish()
}

/// Instruction `i` of block `b` sits at line 100b + i + 1, and the
/// terminator at line 100b + 99, so a witness location names its point.
fn locations(f: &FunctionIr) -> Locations {
    let file = RepoPath::new("src/finally.ts").unwrap();
    let at = |line: usize| {
        Location::new(
            file.clone(),
            (line as u32).try_into().unwrap(),
            1u32.try_into().unwrap(),
        )
    };
    let mut map = Locations::new();
    for block in f.block_ids() {
        let base = block.index() * 100;
        map.insert(Point::Terminator(block), at(base + 99));
        for index in 0..f.block(block).unwrap().instrs().len() {
            map.insert(
                Point::Instr(InstrRef {
                    block,
                    index: index as u32,
                }),
                at(base + index + 1),
            );
        }
    }
    map
}

fn point(f: &FunctionIr, line: u32) -> Point {
    let (block, rest) = ((line / 100) as usize, line % 100);
    let block = f.block_ids().nth(block).unwrap();
    if rest == 99 {
        Point::Terminator(block)
    } else {
        Point::Instr(InstrRef {
            block,
            index: rest - 1,
        })
    }
}

fn sites(f: &FunctionIr, name: &str) -> Vec<InstrRef> {
    let mut out = vec![];
    for block in f.block_ids() {
        for (index, instr) in f.block(block).unwrap().instrs().iter().enumerate() {
            if let Instr::Call { site, .. } = instr
                && site.callee_hint() == name
                && site.kind() == SiteKind::Sink
            {
                out.push(InstrRef {
                    block,
                    index: index as u32,
                });
            }
        }
    }
    out
}

fn sink(f: &FunctionIr, name: &str) -> Sink {
    let found = sites(f, name);
    assert_eq!(found.len(), 1, "one sink site {name}");
    let at = found[0];
    let Instr::Call { site, .. } = &f.block(at.block).unwrap().instrs()[at.index as usize] else {
        unreachable!()
    };
    Sink {
        at,
        site: site.clone(),
        action: "update".into(),
        principal: ParamRole {
            index: 0,
            fields: Vec::new(),
        },
        // The value of `doc` is the key itself. See [`finally_whole_object_is_not_bound`].
        resource: Resource::SqlKey {
            index: 0,
            table: "t".into(),
            column: "id".into(),
            alternate: false,
            placeholder: 1,
        },
        opaque_sql: false,
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Outcome {
    state: TaskState,
    notes: Option<Vec<(Point, String)>>,
}

fn evaluate(f: &FunctionIr, text: &str, name: &str, limits: Limits) -> (Outcome, Evaluation) {
    evaluate_sink(f, text, sink(f, name), limits)
}

fn evaluate_sink(f: &FunctionIr, text: &str, s: Sink, limits: Limits) -> (Outcome, Evaluation) {
    let p = policy::parse(text).unwrap();
    let map = locations(f);
    let inputs = ContentDigest::snapshot("finally");
    let with_dm = compile::check_with_dm(f, &p, &s, &map, inputs, limits).unwrap();
    let plain = compile::check(f, &p, &s, &map, inputs, limits).unwrap();
    assert_eq!(with_dm.task, plain.task, "routes differ\n{}", f.to_text());
    let body = with_dm.task.ledger.evidence_log().next().unwrap().body();
    let notes = body.path_witness.as_ref().map(|w| {
        w.steps
            .iter()
            .map(|s| (point(f, s.at.line().get()), s.note.clone()))
            .collect()
    });
    if let Some(dm) = &with_dm.dm {
        assert!(!with_dm.must_proved || !dm.definitely_missing());
    }
    (
        Outcome {
            state: with_dm.task.state.clone(),
            notes,
        },
        with_dm,
    )
}

fn outcome(program: &[S], name: &'static str) -> (Outcome, FunctionIr) {
    let f = build(program, name);
    (evaluate(&f, ADMIN, name, Limits::default()).0, f)
}

const EUM: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const CANDIDATE: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);

fn proves(program: &[S], name: &'static str) -> FunctionIr {
    let (out, f) = outcome(program, name);
    assert_eq!(out.state, EUM, "{}", f.to_text());
    assert_eq!(out.notes, None);
    f
}

/// A `finally` or another call stands between the check and the write.
fn lost() -> TaskState {
    TaskState::Unknown(vec![UnknownCause::MayMutation])
}

/// Whether the permission for the value that the sink gets holds on every path to it.
fn permitted(f: &FunctionIr, text: &str, name: &str) -> bool {
    let p = policy::parse(text).unwrap();
    let a = must::analyze(f, &p, Budget::default()).unwrap();
    let at = sites(f, name)[0];
    let Instr::Call { args, .. } = &f.block(at.block).unwrap().instrs()[at.index as usize] else {
        unreachable!()
    };
    let Operand::Local(resource) = args[0] else {
        unreachable!()
    };
    let point = Point::Instr(at);
    let fact = |state: &veryn_verify::perm::State| {
        let resource = a.values.read(point, resource).unwrap();
        let user = a.values.param(0).unwrap();
        state.facts.contains_key(&allowed(user, resource))
    };
    a.before(point).is_some_and(fact)
}

/// The program with one more check right before each sink with this name.
fn checked_again(program: &[S], name: &str) -> Vec<S> {
    let again = |body: &[S]| checked_again(body, name);
    let mut out = vec![];
    for stmt in program {
        if matches!(stmt, Sink(found) if *found == name) {
            out.push(G);
        }
        out.push(match stmt {
            If(a, b) => If(again(a), again(b)),
            While(body) => While(again(body)),
            Loop(body) => Loop(again(body)),
            Try {
                body,
                catch,
                finally,
            } => Try {
                body: again(body),
                catch: catch.as_deref().map(again),
                finally: finally.as_deref().map(again),
            },
            _ => stmt.clone(),
        });
    }
    out
}

/// The permission reaches the sink on every path, and there is still no proof.
fn kept(program: &[S], name: &'static str) -> FunctionIr {
    let (out, f) = outcome(program, name);
    assert!(permitted(&f, ADMIN, name), "{}", f.to_text());
    assert_eq!(out.state, lost(), "{}", f.to_text());
    assert_eq!(out.notes, None);
    f
}

/// The permission reaches the sink through the finalizer. There is no proof, only because of
/// what stands between the check and the sink: with one more check there is one.
fn holds(program: &[S], name: &'static str) -> FunctionIr {
    let f = kept(program, name);
    proves(&checked_again(program, name), name);
    f
}

/// The notes of a StaticCandidate witness, without locations.
fn candidate(program: &[S], name: &'static str) -> (Vec<String>, FunctionIr) {
    let (out, f) = outcome(program, name);
    assert_eq!(out.state, CANDIDATE, "{}", f.to_text());
    assert!(!permitted(&f, ADMIN, name), "{}", f.to_text());
    let notes = out.notes.expect("witness");
    assert!(
        feasible(&f, name, &notes),
        "infeasible witness {notes:?}\n{}",
        f.to_text()
    );
    (notes.into_iter().map(|(_, n)| n).collect(), f)
}

fn s(notes: &[&str]) -> Vec<String> {
    notes.iter().map(|n| (*n).to_owned()).collect()
}

// ---------------------------------------------------------------- oracle

#[derive(Clone, Debug, PartialEq, Eq)]
enum Event {
    Branch(BlockId, bool),
    Completion(BlockId, bool),
    Finally(BlockId, bool, PendingKind),
}

/// One arrival of a concrete path at the sink: whether a guard succeeded
/// earlier on that path with no field write after it (no write exists in
/// the family), and the decisions taken before it.
struct Arrival {
    guarded: bool,
    events: Vec<Event>,
}

fn is_call(f: &FunctionIr, at: InstrRef, hint: &str, kind: SiteKind) -> bool {
    matches!(
        &f.block(at.block).unwrap().instrs()[at.index as usize],
        Instr::Call { site, .. } if site.callee_hint() == hint && site.kind() == kind
    )
}

fn arrivals(f: &FunctionIr, name: &str) -> Vec<Arrival> {
    let mut out = vec![];
    for path in finally_paths::enumerate(f) {
        let mut guarded = false;
        let mut events = vec![];
        for (step, &block) in path.blocks.iter().enumerate() {
            let body = f.block(block).unwrap();
            let failed = path
                .failures
                .iter()
                .find(|(at, _)| *at == step)
                .map(|(_, index)| *index);
            for index in 0..body.instrs().len() as u32 {
                let at = InstrRef { block, index };
                if is_call(f, at, name, SiteKind::Sink) && failed.is_none_or(|i| index <= i) {
                    out.push(Arrival {
                        guarded,
                        events: events.clone(),
                    });
                }
                // A Region trace names each mark it passes, in order.
                let marked = matches!(
                    body.terminator(),
                    Terminator::Region { marks, .. } if marks.contains(&index)
                );
                if failed == Some(index) {
                    if marked {
                        events.push(Event::Completion(block, false));
                    }
                    break;
                }
                if marked {
                    events.push(Event::Completion(block, true));
                }
                if is_call(f, at, "admin", SiteKind::Guard) {
                    guarded = true;
                }
                // Policies that read field writes invalidate the guard.
                if matches!(body.instrs()[index as usize], Instr::FieldWrite { .. }) {
                    guarded = false;
                }
            }
            let next = path.blocks.get(step + 1).copied();
            match body.terminator() {
                Terminator::Branch { then_, .. } => {
                    events.push(Event::Branch(block, next == Some(*then_)));
                }
                Terminator::Completion { .. } => {
                    events.push(Event::Completion(block, failed.is_none()));
                }
                Terminator::EnterFinally { kind, .. } => {
                    events.push(Event::Finally(block, true, *kind));
                }
                Terminator::ExitFinally { .. } => {
                    let e = path
                        .events
                        .iter()
                        .find(|e| e.step == step && e.action == finally_paths::Action::Resume)
                        .unwrap();
                    events.push(Event::Finally(block, false, e.kind));
                }
                _ => {}
            }
        }
    }
    out
}

fn kind(text: &str) -> PendingKind {
    match text {
        "normal" => PendingKind::Normal,
        "return" => PendingKind::Return,
        "throw" => PendingKind::Throw,
        "break" => PendingKind::Break,
        "continue" => PendingKind::Continue,
        other => panic!("kind {other}"),
    }
}

/// Decisions named by a witness, in order.
fn witness_events(notes: &[(Point, String)]) -> Vec<Event> {
    notes
        .iter()
        .filter_map(|(at, note)| {
            let words: Vec<_> = note.split(' ').collect();
            match (at, words.as_slice()) {
                (Point::Terminator(b), ["branch", v]) => Some(Event::Branch(*b, *v == "true")),
                (Point::Instr(i), ["completion", v]) => {
                    Some(Event::Completion(i.block, *v == "normal"))
                }
                (Point::Terminator(b), ["finally", action, k]) => {
                    Some(Event::Finally(*b, *action == "enter", kind(k)))
                }
                _ => None,
            }
        })
        .collect()
}

/// A witness is feasible when some concrete path reaches the sink without
/// a guard, taking exactly the witness's decisions and pending kinds.
fn feasible(f: &FunctionIr, name: &str, notes: &[(Point, String)]) -> bool {
    let wanted = witness_events(notes);
    arrivals(f, name)
        .iter()
        .any(|a| !a.guarded && a.events == wanted)
}

// ----------------------------------------------------------- T1 to T16

fn cleanup() -> Vec<S> {
    vec![Work("cleanup")]
}

/// Without a `finally` in between the check of a key proves the write. A check of an object
/// that came from the caller does not say which stored row the write reaches.
#[test]
fn finally_whole_object_is_not_bound() {
    let f = proves(&[G, Sink("sink")], "sink");
    let whole = compile::Sink {
        resource: Resource::Argument {
            index: 0,
            field: None,
        },
        ..sink(&f, "sink")
    };
    let (out, _) = evaluate_sink(&f, ADMIN, whole, Limits::default());
    let state = TaskState::Unknown(vec![UnknownCause::UnboundResource]);
    assert_eq!(out, Outcome { state, notes: None });
}

#[test]
fn finally_guard_in_try_holds() {
    holds(&[try_finally(vec![G], cleanup()), Sink("sink")], "sink");
}

#[test]
fn finally_guard_in_finalizer_holds() {
    holds(
        &[try_finally(vec![Work("work")], vec![G]), Sink("sink")],
        "sink",
    );
}

#[test]
fn finally_early_return_never_reaches_sink() {
    holds(
        &[
            try_finally(vec![when(vec![Return]), G], cleanup()),
            Sink("sink"),
        ],
        "sink",
    );
}

#[test]
fn finally_missing_normal_path_candidate() {
    let (notes, _) = candidate(
        &[try_finally(vec![when(vec![G])], cleanup()), Sink("sink")],
        "sink",
    );
    assert_eq!(
        notes,
        s(&[
            "branch false",
            "finally enter normal",
            "completion normal",
            "finally resume normal",
            "no derivation for doc#0",
        ])
    );
}

#[test]
fn finally_sink_in_finalizer_one_site() {
    let (notes, f) = candidate(
        &[try_finally(vec![when(vec![Return]), G], vec![Sink("sink")])],
        "sink",
    );
    assert_eq!(sites(&f, "sink").len(), 1);
    assert_eq!(
        notes,
        s(&[
            "branch true",
            "finally enter return",
            "no derivation for doc#0"
        ])
    );
}

#[test]
fn finally_sink_in_finalizer_guarded_before() {
    let f = kept(
        &[G, try_finally(vec![Work("work")], vec![Sink("sink")])],
        "sink",
    );
    assert_eq!(sites(&f, "sink").len(), 1);
}

/// A check right before the sink, both in the finalizer. It proves the write if nothing in the
/// `try` can throw. If something can, the finalizer has two ways in. Then it is not known that
/// the key is still the parameter, and other code ran before the check. That is a price: the
/// permission holds, and the same check behind the `try` proves the write.
#[test]
fn finally_check_right_before_a_sink_in_a_finalizer() {
    let checked = || vec![G, Sink("sink")];
    proves(&[Work("work"), try_finally(vec![], checked())], "sink");
    for work in [Work("work"), Marked(vec!["m1", "m2", "m3"])] {
        kept(&[try_finally(vec![work.clone()], checked())], "sink");
        kept(&[G, try_finally(vec![work.clone()], checked())], "sink");
        proves(&[try_finally(vec![work], vec![]), G, Sink("sink")], "sink");
    }
}

/// `try { throw e } finally { cleanup() } S` reproduces `return; S`: the
/// sink is unreachable and stays Unknown with no witness on both routes.
#[test]
fn finally_throw_resumes_rethrow() {
    for program in [
        vec![try_finally(vec![Throw], cleanup()), Sink("sink")],
        vec![Return, Sink("sink")],
        vec![Throw, Sink("sink")],
    ] {
        let (out, f) = outcome(&program, "sink");
        assert_eq!(
            out,
            Outcome {
                state: TaskState::Unknown(vec![UnknownCause::UnsupportedConstruct]),
                notes: None,
            },
            "{}",
            f.to_text()
        );
    }
}

fn t7() -> Vec<S> {
    vec![
        While(vec![
            try_finally(
                vec![when(vec![Break(0)]), when(vec![Continue(0)]), G],
                cleanup(),
            ),
            Sink("s1"),
        ]),
        Sink("s2"),
    ]
}

#[test]
fn finally_break_continue_in_loop() {
    holds(&t7(), "s1");
    let (notes, _) = candidate(&t7(), "s2");
    // The loop exit reaches S2 before any guard.
    assert_eq!(notes, s(&["branch false", "no derivation for doc#0"]));
}

fn t8() -> Vec<S> {
    vec![
        Loop(vec![try_finally(vec![Work("work"), G], vec![Break(0)])]),
        Sink("sink"),
    ]
}

#[test]
fn finally_return_overrides_pending_throw() {
    let (notes, _) = candidate(&t8(), "sink");
    assert_eq!(
        notes,
        // work() succeeds, the guard throws, and the break in the
        // finalizer overrides the pending throw.
        s(&[
            "completion normal",
            "completion unwind",
            "finally enter throw",
            "no derivation for doc#0",
        ])
    );
}

#[test]
fn finally_throw_replaces_pending_return() {
    holds(
        &[
            try_finally(vec![when(vec![Return]), G], vec![when(vec![Throw])]),
            Sink("sink"),
        ],
        "sink",
    );
}

#[test]
fn finally_conditional_override() {
    holds(
        &[
            try_finally(vec![when(vec![Return]), G], vec![when(vec![Return])]),
            Sink("sink"),
        ],
        "sink",
    );
}

#[test]
fn finally_nested_return_two_levels() {
    holds(
        &[
            try_finally(
                vec![try_finally(vec![when(vec![Return]), G], vec![Work("c1")])],
                vec![Work("c2")],
            ),
            Sink("sink"),
        ],
        "sink",
    );
}

#[test]
fn finally_nested_sink_in_outer() {
    let (notes, _) = candidate(
        &[try_finally(
            vec![try_finally(vec![when(vec![Return]), G], vec![Work("c1")])],
            vec![Sink("sink")],
        )],
        "sink",
    );
    assert_eq!(
        notes,
        s(&[
            "branch true",
            "finally enter return",
            "completion normal",
            "finally resume return",
            "finally enter return",
            "no derivation for doc#0",
        ])
    );
}

fn t10() -> Vec<S> {
    vec![
        Loop(vec![try_finally(
            vec![While(vec![try_finally(
                vec![when(vec![Break(1)]), G],
                vec![Work("c1")],
            )])],
            vec![Work("c2")],
        )]),
        Sink("sink"),
    ]
}

#[test]
fn finally_labeled_break_two_finalizers() {
    let (notes, _) = candidate(&t10(), "sink");
    let finals: Vec<_> = notes.iter().filter(|n| n.starts_with("finally")).collect();
    assert_eq!(
        finals,
        [
            "finally enter break",
            "finally resume break",
            "finally enter break",
            "finally resume break",
        ]
    );
    assert_eq!(
        notes,
        s(&[
            "branch true",
            "branch true",
            "finally enter break",
            "completion normal",
            "finally resume break",
            "finally enter break",
            "completion normal",
            "finally resume break",
            "no derivation for doc#0",
        ])
    );
}

#[test]
fn finally_catch_throws_into_finally() {
    let rethrow = vec![
        Try {
            body: vec![Work("work")],
            catch: Some(vec![Throw]),
            finally: Some(cleanup()),
        },
        G,
        Sink("sink"),
    ];
    let f = proves(&rethrow, "sink");
    // The handler's throw enters the finalizer with kind throw.
    assert!(f.block_ids().any(|b| matches!(
        f.block(b).unwrap().terminator(),
        Terminator::EnterFinally {
            kind: PendingKind::Throw,
            ..
        }
    )));
    let caught = vec![
        Try {
            body: vec![Work("work"), G],
            catch: Some(vec![Work("other")]),
            finally: Some(cleanup()),
        },
        Sink("sink"),
    ];
    let (notes, _) = candidate(&caught, "sink");
    // work() succeeds, the guard throws, the catch completes normally.
    assert_eq!(
        notes,
        s(&[
            "completion normal",
            "completion unwind",
            "completion normal",
            "finally enter normal",
            "completion normal",
            "finally resume normal",
            "no derivation for doc#0",
        ])
    );
}

/// `try { m1(); m2(); G } finally { cleanup() } S` as one Region whose
/// three marks share the handler that enters the finalizer with kind
/// throw. Only normal completion reaches S. Each mark's own state enters
/// the finalizer: a guard before the try survives every unwind.
#[test]
fn finally_region_marks_share_finalizer() {
    let f = holds(
        &[
            try_finally(vec![Marked(vec!["m1", "m2", "admin"])], cleanup()),
            Sink("sink"),
        ],
        "sink",
    );
    assert!(f.block_ids().any(|b| matches!(
        f.block(b).unwrap().terminator(),
        Terminator::Region { marks, .. } if marks.len() == 3
    )));
    // The sink is in the finalizer. See [`finally_check_right_before_a_sink_in_a_finalizer`].
    kept(
        &[
            G,
            try_finally(vec![Marked(vec!["m1", "m2", "m3"])], vec![Sink("sink")]),
        ],
        "sink",
    );
    // A mark before the guard fails into the finalizer without it.
    let (notes, _) = candidate(
        &[try_finally(
            vec![Marked(vec!["m1", "admin", "m2"])],
            vec![Sink("sink")],
        )],
        "sink",
    );
    assert_eq!(
        notes,
        s(&[
            "completion unwind",
            "finally enter throw",
            "no derivation for doc#0",
        ])
    );
}

fn payload_policy() -> String {
    format!(
        "{ADMIN}[[predicate]]\nname = \"Admin\"\ninvalidated_by = [\"field_write\", \"alias_mutation\"]\n"
    )
}

/// The value number that a payload or resource read has after a resume,
/// with the finalizer table entry it is keyed at.
fn entry_phi(f: &FunctionIr, a: &must::Analysis, value: vn::ValueId) -> bool {
    let entries: Vec<_> = f.finalizers().iter().map(|fin| fin.entry).collect();
    matches!(a.values.value_key(value), Some(vn::ValueKey::Phi(block, _)) if entries.contains(block))
}

fn allowed(user: vn::ValueId, resource: vn::ValueId) -> FactKey {
    FactKey {
        predicate: PredicateKind::Allowed,
        args: vec![
            Argument::Value(user),
            Argument::Const("update".into()),
            Argument::Value(resource),
        ],
    }
}

/// T13, soundness half: an alias write in the finalizer kills the fact
/// that the sink after it in the same finalizer needs.
#[test]
fn finally_payload_identity() {
    let text = payload_policy();
    let control = build(
        &[Alias, G, try_finally(vec![ReturnDoc], vec![Sink("sink")])],
        "sink",
    );
    assert!(permitted(&control, &text, "sink"), "{}", control.to_text());
    let (out, _) = evaluate(&control, &text, "sink", Limits::default());
    assert_eq!(out.state, lost(), "{}", control.to_text());
    let killed = build(
        &[
            Alias,
            G,
            try_finally(vec![ReturnDoc], vec![AliasWrite, Sink("sink")]),
        ],
        "sink",
    );
    let (out, _) = evaluate(&killed, &text, "sink", Limits::default());
    assert_eq!(out.state, T13_KILLED, "{}", killed.to_text());
    assert!(!permitted(&killed, &text, "sink"), "{}", killed.to_text());
    // A check in the finalizer proves the write. After a write to a field of the parameter the
    // permission holds again, but that is no proof.
    let context = TaskState::Unknown(vec![UnknownCause::ContextUnsupported]);
    for (steps, expected) in [
        (vec![G, Sink("sink")], EUM),
        (vec![AliasWriteNumber, G, Sink("sink")], context),
    ] {
        let again = build(&[Alias, try_finally(vec![ReturnDoc], steps)], "sink");
        let (out, _) = evaluate(&again, &text, "sink", Limits::default());
        assert_eq!(out.state, expected, "{}", again.to_text());
        assert!(permitted(&again, &text, "sink"), "{}", again.to_text());
    }
}

const T13_KILLED: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);

mod resumed {
    use super::*;

    /// T13, precision half: `try { G; return doc } finally { doc = other }`.
    /// Every path that returns passed the guard on doc#0, and the return
    /// payload saved doc#0, so the oracle's answer for the returned value is
    /// EstablishedUnderModel. D389 resolves D372 by preserving the saved
    /// local across cleanup. Check the MUST facts at the resumed return.
    #[test]
    fn finally_payload_identity() {
        let f = build(&[try_finally(vec![G, ReturnDoc], vec![Reassign])], "sink");
        let p = policy::parse(ADMIN).unwrap();
        let a = must::analyze(&f, &p, Budget::default()).unwrap();
        let (block, ret) = f
            .block_ids()
            .find_map(|b| match f.block(b).unwrap().terminator() {
                Terminator::Return(Some(Operand::Local(ret))) => Some((b, *ret)),
                _ => None,
            })
            .expect("resumed return");
        let at = Point::Terminator(block);
        let (user, doc, other) = (
            a.values.param(0).unwrap(),
            a.values.param(1).unwrap(),
            a.values.param(2).unwrap(),
        );
        let saved = a.values.read(at, ret).unwrap();
        assert_eq!(saved, doc);
        assert!(!entry_phi(&f, &a, saved), "{}", f.to_text());
        let facts = &a.before(at).expect("reachable").facts;
        assert!(facts.contains_key(&allowed(user, doc)), "{facts:?}");
        assert!(facts.contains_key(&allowed(user, saved)), "{facts:?}");
        assert!(!facts.contains_key(&allowed(user, other)), "{facts:?}");
    }
}

/// A for-of whose iterator close runs in a finalizer, with a break.
#[test]
fn finally_iterator_cleanup_representable() {
    let program = [
        While(vec![try_finally(
            vec![Work("next"), when(vec![Break(0)]), Work("work")],
            vec![Plain("close")],
        )]),
        Sink("sink"),
    ];
    let f = build(&program, "sink");
    let p = policy::parse(ADMIN).unwrap();
    assert!(must::analyze(&f, &p, Budget::default()).is_ok());
    candidate(&program, "sink");
}

/// The T4 shape inside a loop, after a guard that an alias write kills.
#[test]
fn finally_witness_note_order() {
    let text = payload_policy();
    let program = |write| {
        [
            Alias,
            G,
            write,
            While(vec![
                try_finally(vec![when(vec![G])], cleanup()),
                Sink("sink"),
            ]),
        ]
    };
    // Storing `other` gives it away, so the opaque calls in the loop may change
    // `doc`. Storing a number gives nothing away.
    let f = build(&program(AliasWrite), "sink");
    let (out, _) = evaluate(&f, &text, "sink", Limits::default());
    assert_eq!(
        out.state,
        TaskState::Unknown(vec![UnknownCause::OpaqueCall]),
        "{}",
        f.to_text()
    );
    let f = build(&program(AliasWriteNumber), "sink");
    let (out, _) = evaluate(&f, &text, "sink", Limits::default());
    assert_eq!(out.state, CANDIDATE, "{}", f.to_text());
    let notes = out.notes.unwrap();
    assert!(feasible(&f, "sink", &notes), "{notes:?}");
    let notes: Vec<_> = notes.into_iter().map(|(_, n)| n).collect();
    assert_eq!(notes, T15_NOTES);
}

const T15_NOTES: &[&str] = &[
    "completion normal",
    "field write to tenantId invalidated the permission for doc#0",
    "branch true",
    "branch false",
    "finally enter normal",
    "completion normal",
    "finally resume normal",
];

/// `G; try { if (c1) return; ... if (cN-1) return } finally { cleanup() } S`
/// enters one finalizer from N sites: N-1 returns and the normal exit.
fn wide(n: usize, depth: usize, guard: bool) -> Vec<S> {
    let mut body: Vec<S> = (1..n).map(|_| when(vec![Return])).collect();
    for level in 0..depth {
        // Infallible cleanups, so no failure edge adds an entering site.
        body = vec![try_finally(body, vec![Plain(["c1", "c2", "c3"][level])])];
    }
    let mut program = if guard { vec![G] } else { vec![] };
    program.extend(body);
    program.push(Sink("sink"));
    program
}

fn min_transfers(f: &FunctionIr, p: &policy::Policy) -> usize {
    let (mut lo, mut hi) = (1, Budget::default().max_transfers_per_fn);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if must::analyze(
            f,
            p,
            Budget {
                max_transfers_per_fn: mid,
            },
        )
        .is_ok()
        {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    lo
}

#[test]
fn finally_budget_boundaries() {
    let p = policy::parse(ADMIN).unwrap();
    let cap = Limits::default().max_finally_contexts;
    assert_eq!(cap, 16);
    holds(&wide(cap, 1, true), "sink");
    let over = build(&wide(cap + 1, 1, true), "sink");
    assert_eq!(
        must::analyze(&over, &p, Budget::default()).unwrap_err(),
        UnknownCause::BudgetExceeded
    );
    let (out, _) = evaluate(&over, ADMIN, "sink", Limits::default());
    assert_eq!(
        out,
        Outcome {
            state: TaskState::Unknown(vec![UnknownCause::BudgetExceeded]),
            notes: None,
        }
    );
    // The unguarded program fails closed the same way on the DM route.
    let open = build(&wide(cap + 1, 1, false), "sink");
    let (out, _) = evaluate(&open, ADMIN, "sink", Limits::default());
    assert_eq!(
        out.state,
        TaskState::Unknown(vec![UnknownCause::BudgetExceeded])
    );
    for depth in 1..=3 {
        for n in [2, 4, 8, 16] {
            let f = holds(&wide(n, depth, true), "sink");
            let open = build(&wide(n, depth, false), "sink");
            let (out, eval) = evaluate(&open, ADMIN, "sink", Limits::default());
            eprintln!(
                "T16 depth {depth} n {n}: MUST transfers {} DM max_states {:?} unguarded {:?}",
                min_transfers(&f, &p),
                eval.dm.as_ref().map(|d| d.max_states),
                out.state
            );
            assert_eq!(out.state, CANDIDATE, "{}", open.to_text());
        }
        let deep = build(&wide(cap + 1, depth, true), "sink");
        assert_eq!(
            must::analyze(&deep, &p, Budget::default()).unwrap_err(),
            UnknownCause::BudgetExceeded
        );
    }
}

/// `try { try { if (c) return; G } finally { cleanup() } } catch { other() } S`:
/// cleanup() fails, its exception overrides the pending return, and the
/// outer catch reaches S without the guard.
#[test]
fn finally_failing_cleanup_overrides_return() {
    let program = [
        Try {
            body: vec![try_finally(
                vec![when(vec![Return]), G],
                vec![Work("cleanup")],
            )],
            catch: Some(vec![Work("other")]),
            finally: None,
        },
        Sink("sink"),
    ];
    let (notes, _) = candidate(&program, "sink");
    assert_eq!(
        notes,
        s(&[
            "branch true",
            "finally enter return",
            "completion unwind",
            "completion normal",
            "no derivation for doc#0",
        ])
    );
    assert!(!notes.iter().any(|n| n == "finally resume return"));
}

/// D342 item 2. The negative shape is T11's variant.
#[test]
fn finally_catch_finally_guard_shapes() {
    holds(
        &[G, try_finally(vec![Work("work")], cleanup()), Sink("sink")],
        "sink",
    );
    let (notes, _) = candidate(
        &[
            Try {
                body: vec![Work("work"), G],
                catch: Some(vec![Work("other")]),
                finally: Some(cleanup()),
            },
            Sink("sink"),
        ],
        "sink",
    );
    let finals: Vec<_> = notes.iter().filter(|n| n.starts_with("finally")).collect();
    assert_eq!(finals, ["finally enter normal", "finally resume normal"]);
}

/// T1 with one finalizer path ending in an unlowered construct.
#[test]
fn finally_unknown_terminator_in_finalizer_fails_closed() {
    let (out, f) = outcome(
        &[
            try_finally(vec![G], vec![when(vec![Halt]), Work("cleanup")]),
            Sink("sink"),
        ],
        "sink",
    );
    assert_eq!(
        out,
        Outcome {
            state: TaskState::Unknown(vec![UnknownCause::DynamicCall]),
            notes: None,
        },
        "{}",
        f.to_text()
    );
}

/// Two functions that differ only in their finalizer table print
/// differently, so a digest of the printed IR differs too.
#[test]
fn finally_table_reaches_printed_digest() {
    let tiny = |wide_body: bool| {
        let mut b = FunctionBuilder::new(key());
        let entry = b.entry();
        let (body, resume, extra, done) = (b.block(), b.block(), b.block(), b.block());
        let blocks = if wide_body {
            vec![body, extra]
        } else {
            vec![body]
        };
        let f = b.finalizer(body, blocks);
        b.enter_finally(entry, f, PendingKind::Normal, resume);
        b.exit_finally(body, f);
        b.terminate(resume, Terminator::Goto(done));
        b.terminate(done, Terminator::Return(None));
        b.terminate(extra, Terminator::Return(None));
        b.finish().unwrap()
    };
    let (a, b) = (tiny(false).to_text(), tiny(true).to_text());
    assert_ne!(a, b);
    assert_ne!(
        ContentDigest::of_bytes(a.as_bytes()),
        ContentDigest::of_bytes(b.as_bytes())
    );
}

/// One finalizer entered from inside an inner loop (`break outer`) and
/// after it (normal), with a completion and a resource phi in the loop,
/// so the retry search runs over the structural ExitFinally successors.
#[test]
fn finally_retry_over_approx_cycle() {
    let open = [
        Loop(vec![try_finally(
            vec![
                While(vec![Work("w"), when(vec![Reassign]), when(vec![Break(1)])]),
                G,
            ],
            cleanup(),
        )]),
        Sink("sink"),
    ];
    let (notes, f) = candidate(&open, "sink");
    assert_eq!(notes, R4_NOTES);

    let analysis = must::analyze(&f, &policy::parse(ADMIN).unwrap(), Budget::default()).unwrap();
    let v = &analysis.values;
    let (site, entry, resume) = f
        .block_ids()
        .find_map(|block| match f.block(block).unwrap().terminator() {
            Terminator::EnterFinally {
                kind: PendingKind::Break,
                entry,
                resume,
                ..
            } => Some((block, *entry, *resume)),
            _ => None,
        })
        .expect("break through cleanup");
    let doc = f.params()[1];
    // EnterFinally does not itself consume doc. Its terminator sees the
    // block's exit binding, before the shared cleanup merges the sites.
    let pending = v.block(site).unwrap().exit[doc.index()];
    let merged = v.block(entry).unwrap().entry[doc.index()];
    assert!(entry_phi(&f, &analysis, merged));
    assert_ne!(pending, merged);
    assert_eq!(pending, v.block(resume).unwrap().entry[doc.index()]);
    let sink = sites(&f, "sink")[0];
    assert_eq!(v.read(Point::Instr(sink), doc), Some(pending));
}

/// R4, precision half: the guarded variant of the cycle above, where the
/// guard runs right before `break outer`. The oracle finds every path to
/// S guarded. The resumed break keeps the value seen by the guard, and the
/// permission for it reaches S.
#[test]
fn finally_retry_guarded_cycle() {
    let guarded = [
        Loop(vec![try_finally(
            vec![While(vec![
                Work("w"),
                when(vec![Reassign]),
                when(vec![G, Break(1)]),
            ])],
            cleanup(),
        )]),
        Sink("sink"),
    ];
    let (out, f) = outcome(&guarded, "sink");
    assert_eq!(
        out,
        Outcome {
            state: lost(),
            notes: None,
        },
        "{}",
        f.to_text()
    );
    proves(&checked_again(&guarded, "sink"), "sink");
    let p = policy::parse(ADMIN).unwrap();
    let a = must::analyze(&f, &p, Budget::default()).unwrap();
    let doc_at = |at: InstrRef, arg: usize| {
        let Instr::Call { args, .. } = &f.block(at.block).unwrap().instrs()[at.index as usize]
        else {
            unreachable!()
        };
        let Operand::Local(doc) = args[arg] else {
            unreachable!()
        };
        a.values.read(Point::Instr(at), doc).unwrap()
    };
    let at = sites(&f, "sink")[0];
    let resource = doc_at(at, 0);
    assert!(!entry_phi(&f, &a, resource), "{}", f.to_text());
    let guard = f
        .block_ids()
        .find_map(|block| {
            (0..f.block(block).unwrap().instrs().len() as u32)
                .map(|index| InstrRef { block, index })
                .find(|at| is_call(&f, *at, "admin", SiteKind::Guard))
        })
        .unwrap();
    let checked = doc_at(guard, 1);
    assert_eq!(checked, resource);
    let user = a.values.param(0).unwrap();
    let facts = &a.before(Point::Instr(at)).unwrap().facts;
    assert!(facts.contains_key(&allowed(user, checked)), "{facts:?}");
    assert!(facts.contains_key(&allowed(user, resource)), "{facts:?}");
}

const R4_NOTES: &[&str] = &[
    "branch true",
    "completion normal",
    "branch true",
    "branch true",
    "finally enter break",
    "completion normal",
    "finally resume break",
    "no derivation for phi(doc)@b8",
];

/// `try { if (c) return; G } finally { try { work() } finally { c1() } } S`:
/// the inner finalizer runs inside the outer body, so its context stack
/// holds two frames and its exit must pop only the inner one.
#[test]
fn finally_nested_in_finalizer() {
    let program = |guard_first: bool| {
        let body = if guard_first {
            vec![when(vec![Return]), G]
        } else {
            vec![when(vec![G])]
        };
        vec![
            try_finally(
                body,
                vec![try_finally(vec![Work("work")], vec![Plain("c1")])],
            ),
            Sink("sink"),
        ]
    };
    holds(&program(true), "sink");
    let (notes, _) = candidate(&program(false), "sink");
    assert_eq!(notes, T_NESTED_NOTES);
}

const T_NESTED_NOTES: &[&str] = &[
    "branch false",
    "finally enter normal",
    "completion normal",
    "finally enter normal",
    "finally resume normal",
    "finally resume normal",
    "no derivation for doc#0",
];

// ------------------------------------------------------------------ T17

#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Before,
    InTry,
    InCatch,
    InFinally,
    After,
    Absent,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Override {
    None,
    Return,
    Break,
    Throw,
    Conditional,
    /// The cleanup call itself fails (D81 item 3).
    Fail,
}

#[derive(Clone, Debug)]
struct Case {
    kinds: Vec<Abrupt>,
    guard: Place,
    sink: Place,
    over: Override,
    depth: usize,
    catch: bool,
}

impl Case {
    fn name(&self) -> String {
        let kinds: Vec<_> = self
            .kinds
            .iter()
            .map(|k| match k {
                Abrupt::Return => "return",
                Abrupt::Throw => "throw",
                Abrupt::Break(_) => "break",
                Abrupt::Continue(_) => "continue",
            })
            .collect();
        format!(
            "kinds=[normal,{}] guard={:?} sink={:?} override={:?} depth={} catch={}",
            kinds.join(","),
            self.guard,
            self.sink,
            self.over,
            self.depth,
            self.catch
        )
    }

    fn program(&self) -> Vec<S> {
        let at = |place| {
            let mut out = vec![];
            if self.guard == place {
                out.push(G);
            }
            if self.sink == place {
                out.push(Sink("sink"));
            }
            out
        };
        let mut body = vec![];
        for kind in &self.kinds {
            body.push(when(vec![match kind {
                Abrupt::Return => Return,
                Abrupt::Throw => Throw,
                Abrupt::Break(_) => Break(0),
                Abrupt::Continue(_) => Continue(0),
            }]));
        }
        body.push(Work("work"));
        body.extend(at(Place::InTry));
        let mut cleanup = vec![if self.over == Override::Fail {
            Work("cleanup")
        } else {
            Plain("cleanup")
        }];
        cleanup.extend(at(Place::InFinally));
        match self.over {
            Override::Return => cleanup.push(Return),
            Override::Break => cleanup.push(Break(0)),
            Override::Throw => cleanup.push(Throw),
            Override::Conditional => cleanup.push(when(vec![Return])),
            Override::None | Override::Fail => {}
        }
        let mut stmt = Try {
            body,
            catch: (self.guard == Place::InCatch).then(|| {
                let mut handler = vec![Plain("other")];
                handler.extend(at(Place::InCatch));
                handler
            }),
            finally: Some(cleanup),
        };
        if self.depth == 2 {
            stmt = try_finally(vec![stmt], vec![Plain("c2")]);
        }
        if self.catch {
            stmt = Try {
                body: vec![stmt],
                catch: Some(vec![Plain("handled")]),
                finally: None,
            };
        }
        let mut program = at(Place::Before);
        let mut rest = vec![stmt];
        rest.extend(at(Place::After));
        let looped = self.over == Override::Break
            || self
                .kinds
                .iter()
                .any(|k| matches!(k, Abrupt::Break(_) | Abrupt::Continue(_)));
        if looped {
            program.push(While(rest));
        } else {
            program.extend(rest);
        }
        program
    }
}

fn family() -> Vec<Case> {
    let subsets: [&[Abrupt]; 8] = [
        &[],
        &[Abrupt::Return],
        &[Abrupt::Throw],
        &[Abrupt::Break(0)],
        &[Abrupt::Continue(0)],
        &[Abrupt::Return, Abrupt::Throw],
        &[Abrupt::Break(0), Abrupt::Continue(0)],
        &[
            Abrupt::Return,
            Abrupt::Throw,
            Abrupt::Break(0),
            Abrupt::Continue(0),
        ],
    ];
    let mut out = vec![];
    for kinds in subsets {
        for guard in [
            Place::Before,
            Place::InTry,
            Place::InCatch,
            Place::InFinally,
            Place::After,
            Place::Absent,
        ] {
            for sink in [Place::InTry, Place::InFinally, Place::After] {
                for over in [
                    Override::None,
                    Override::Return,
                    Override::Break,
                    Override::Throw,
                    Override::Conditional,
                    Override::Fail,
                ] {
                    for depth in [1, 2] {
                        for catch in [false, true] {
                            out.push(Case {
                                kinds: kinds.to_vec(),
                                guard,
                                sink,
                                over,
                                depth,
                                catch,
                            });
                        }
                    }
                }
            }
        }
    }
    out
}

/// Measured counts of the family. Fewer means that the oracle checks less.
const EUM_FLOOR: usize = 296;
const PERMITTED_FLOOR: usize = 1_136;

#[derive(Default, Debug)]
struct Tally {
    cases: usize,
    eum: usize,
    candidate: usize,
    unknown: BTreeMap<String, usize>,
    unreached: usize,
    oracle_unguarded: usize,
    oracle_guarded: usize,
    /// The permission reaches the sink, with a proof or without one.
    permitted: usize,
    false_eum: Vec<String>,
    false_permitted: Vec<String>,
    infeasible: Vec<String>,
    not_permitted: Vec<String>,
    fail_cases: usize,
    fail_failure_edges: usize,
}

fn run_family() -> (Tally, Vec<Outcome>) {
    let mut tally = Tally::default();
    let mut outcomes = vec![];
    for case in family() {
        let f = build(&case.program(), "sink");
        let (out, _) = evaluate(&f, ADMIN, "sink", Limits::default());
        let arrivals = arrivals(&f, "sink");
        tally.cases += 1;
        if case.over == Override::Fail {
            tally.fail_cases += 1;
            // The enumerator must simulate the cleanup call's failure edge.
            let cleanup = f.block_ids().find(|b| {
                f.block(*b).unwrap().instrs().iter().any(
                    |i| matches!(i, Instr::Call { site, .. } if site.callee_hint() == "cleanup"),
                )
            });
            let failed = finally_paths::enumerate(&f).iter().any(|p| {
                p.failures
                    .iter()
                    .any(|(step, _)| Some(p.blocks[*step]) == cleanup)
            });
            tally.fail_failure_edges += usize::from(failed);
        }
        let unguarded = arrivals.iter().any(|a| !a.guarded);
        if arrivals.is_empty() {
            tally.unreached += 1;
        } else if unguarded {
            tally.oracle_unguarded += 1;
        } else {
            tally.oracle_guarded += 1;
        }
        let permitted = permitted(&f, ADMIN, "sink");
        if permitted {
            tally.permitted += 1;
            if unguarded || arrivals.is_empty() {
                tally.false_permitted.push(case.name());
            }
        }
        match &out.state {
            TaskState::Resolved(ResolvedClass::EstablishedUnderModel) => {
                tally.eum += 1;
                assert!(permitted, "{}", case.name());
                if unguarded || arrivals.is_empty() {
                    tally.false_eum.push(case.name());
                }
            }
            TaskState::Resolved(ResolvedClass::StaticCandidate) => {
                tally.candidate += 1;
                let notes = out.notes.as_deref().unwrap_or_default();
                if !feasible(&f, "sink", notes) {
                    tally
                        .infeasible
                        .push(format!("{} {:?}", case.name(), notes));
                }
            }
            other => {
                *tally.unknown.entry(format!("{other:?}")).or_default() += 1;
            }
        }
        if !arrivals.is_empty() && !unguarded && !permitted {
            tally
                .not_permitted
                .push(format!("{} -> {:?}", case.name(), out.state));
        }
        outcomes.push(out);
    }
    (tally, outcomes)
}

#[test]
fn finally_oracle_family() {
    let (tally, first) = run_family();
    eprintln!("T17 family size {}", tally.cases);
    eprintln!(
        "T17 oracle: unguarded {} all-guarded {} unreached {}",
        tally.oracle_unguarded, tally.oracle_guarded, tally.unreached
    );
    eprintln!(
        "T17 verifier: EUM {} StaticCandidate {} Unknown {:?}",
        tally.eum, tally.candidate, tally.unknown
    );
    eprintln!(
        "T17 fail override: {} cases, {} with a simulated cleanup failure edge",
        tally.fail_cases, tally.fail_failure_edges
    );
    eprintln!("T17 permitted {}", tally.permitted);
    eprintln!("T17 false EUM {}", tally.false_eum.len());
    eprintln!("T17 infeasible witnesses {}", tally.infeasible.len());
    eprintln!(
        "T17 all-guarded not permitted {}",
        tally.not_permitted.len()
    );
    for case in &tally.not_permitted {
        eprintln!("  not permitted: {case}");
    }
    assert!(tally.cases >= 300);
    // Neither list says anything unless the family has proofs and permissions.
    assert!(tally.eum >= EUM_FLOOR && tally.permitted >= PERMITTED_FLOOR);
    assert_eq!(tally.false_eum, Vec::<String>::new());
    assert_eq!(tally.false_permitted, Vec::<String>::new());
    assert_eq!(tally.infeasible, Vec::<String>::new());
    assert_eq!(tally.fail_cases, tally.fail_failure_edges);
    // R8: the family is repeatable in-process, witnesses included.
    let (_, second) = run_family();
    assert_eq!(first, second);
}

#[derive(Clone, Copy)]
enum LocalWrite {
    None,
    Direct,
    Nested,
    Loop,
    Handler,
}

fn local_write_case(write: LocalWrite) {
    let mut t = Lower::new("sink");
    t.call("admin", SiteKind::Guard, vec![t.user, t.doc]);
    t.stmt(&Alias);
    let site = t.at;
    let entry = t.block();
    let resume = t.block();
    let sink = t.block();
    let mut body = vec![entry];
    let assign = Instr::Assign {
        dst: t.alias,
        src: Operand::Local(t.other),
    };
    let exit = match write {
        LocalWrite::None => entry,
        LocalWrite::Direct => {
            t.b.push(entry, assign);
            entry
        }
        LocalWrite::Nested => {
            let nested = t.block();
            let inner = t.b.finalizer(nested, [nested]);
            let next = t.block();
            let end = t.block();
            body.extend([next, end]);
            t.b.enter_finally(entry, inner, PendingKind::Normal, next);
            t.b.push(nested, assign).exit_finally(nested, inner);
            t.b.terminate(next, Terminator::Goto(end));
            end
        }
        LocalWrite::Loop => {
            let step = t.block();
            let end = t.block();
            body.extend([step, end]);
            t.b.terminate(
                entry,
                Terminator::Branch {
                    cond: Operand::This,
                    then_: step,
                    else_: end,
                },
            );
            t.b.push(step, assign)
                .terminate(step, Terminator::Goto(entry));
            end
        }
        LocalWrite::Handler => {
            let handler = t.block();
            let end = t.block();
            body.extend([handler, end]);
            t.at = entry;
            t.call("s1", SiteKind::Call, vec![]);
            t.b.terminate(
                entry,
                Terminator::Completion {
                    normal: end,
                    unwind: handler,
                },
            );
            t.b.push(handler, assign)
                .terminate(handler, Terminator::Goto(end));
            end
        }
    };
    let id = t.b.finalizer(entry, body);
    t.b.enter_finally(site, id, PendingKind::Normal, resume);
    t.b.exit_finally(exit, id);
    t.b.terminate(resume, Terminator::Goto(sink));
    t.at = sink;
    t.call("sink", SiteKind::Sink, vec![t.alias]);
    t.b.terminate(sink, Terminator::Return(None));
    let f = t.b.finish().unwrap();
    let a = must::analyze(&f, &policy::parse(ADMIN).unwrap(), Budget::default()).unwrap();
    let v = &a.values;
    let x = v.block(resume).unwrap().entry[t.alias.index()];
    let expected = match write {
        LocalWrite::None => v.param(1).unwrap(),
        LocalWrite::Direct | LocalWrite::Nested => v.param(2).unwrap(),
        LocalWrite::Loop | LocalWrite::Handler => {
            let join = if matches!(write, LocalWrite::Loop) {
                entry
            } else {
                exit
            };
            v.lookup(&vn::ValueKey::Phi(join, t.alias)).unwrap()
        }
    };
    assert_eq!(x, expected, "{}", f.to_text());
    let kept = matches!(write, LocalWrite::None);
    assert_eq!(permitted(&f, ADMIN, "sink"), kept, "{}", f.to_text());
    let state = if kept { lost() } else { CANDIDATE };
    assert_eq!(
        evaluate(&f, ADMIN, "sink", Limits::default()).0.state,
        state,
        "{}",
        f.to_text()
    );
}

#[test]
fn finally_written_local_not_bypassed() {
    local_write_case(LocalWrite::None);
    local_write_case(LocalWrite::Direct);
    proves(&[Alias, G, Sink("sink")], "sink");
}

#[test]
fn finally_nested_write_not_bypassed() {
    local_write_case(LocalWrite::Nested);
}

#[test]
fn finally_loop_write_not_bypassed() {
    local_write_case(LocalWrite::Loop);
}

#[test]
fn finally_handler_binding_not_bypassed() {
    local_write_case(LocalWrite::Handler);
}

#[test]
fn finally_foreign_predecessor_keeps_phi() {
    let mut b = FunctionBuilder::new(key());
    let site = b.block();
    let entry = b.block();
    let resume = b.block();
    let end = b.block();
    let id = b.finalizer(entry, [entry]);
    b.terminate(
        b.entry(),
        Terminator::Branch {
            cond: Operand::This,
            then_: site,
            else_: resume,
        },
    );
    b.enter_finally(site, id, PendingKind::Normal, resume);
    b.exit_finally(entry, id);
    b.terminate(resume, Terminator::Goto(end));
    b.terminate(end, Terminator::Return(None));
    assert_eq!(
        b.finish().unwrap_err(),
        IrError::ResumePredecessor(resume.index() as u32)
    );
}

#[derive(Clone, Copy, PartialEq)]
enum Mutation {
    None,
    Opaque,
    Field,
}

fn owner(t: &mut Lower) -> LocalId {
    let dst = t.b.temp();
    t.b.push(
        t.at,
        Instr::FieldRead {
            dst,
            obj: Operand::Local(t.alias),
            field: Field::new("owner"),
        },
    );
    dst
}

/// Each branch owns a different result with no spare copy of its base.
/// Only the first branch checks its resource. The cleanup sees a phi.
fn correlated_sites(project: bool, mutation: Mutation) {
    let text = format!(
        "{}[[non_guard]]\ncallee = {{ import = \"./ops\", name = \"make\" }}\npure = true\n[[non_guard]]\ncallee = {{ import = \"./ops\", name = \"mutate\" }}\npure = false\n",
        payload_policy()
    );
    let mut t = Lower::new("s1");
    let entry = t.block();
    let id = t.b.finalizer(entry, [entry]);
    let sites = [t.block(), t.block()];
    let resumes = [t.block(), t.block()];
    let sinks = [t.block(), t.block()];
    t.b.terminate(
        t.at,
        Terminator::Branch {
            cond: Operand::This,
            then_: sites[0],
            else_: sites[1],
        },
    );
    for (i, site) in sites.into_iter().enumerate() {
        t.at = site;
        t.b.push(
            site,
            Instr::Call {
                dst: t.alias,
                callee: import("make"),
                args: vec![],
                site: SiteKey::new(key(), SiteKind::Call, "make", i as u32),
            },
        );
        if i == 0 {
            let resource = if project { owner(&mut t) } else { t.alias };
            t.call("admin", SiteKind::Guard, vec![t.user, resource]);
        }
        t.b.enter_finally(site, id, PendingKind::Normal, resumes[i]);
        t.b.terminate(resumes[i], Terminator::Goto(sinks[i]));
        t.at = sinks[i];
        let resource = if project && i == 0 {
            owner(&mut t)
        } else {
            t.alias
        };
        t.call(["s1", "s2"][i], SiteKind::Sink, vec![resource]);
        t.b.terminate(sinks[i], Terminator::Return(None));
    }
    t.at = entry;
    match mutation {
        Mutation::None => {}
        Mutation::Opaque => {
            t.call("mutate", SiteKind::Call, vec![t.alias]);
        }
        Mutation::Field => {
            t.b.push(
                entry,
                Instr::FieldWrite {
                    obj: Operand::Local(t.alias),
                    field: Field::new("owner"),
                    val: Operand::Local(t.other),
                },
            );
        }
    }
    t.b.exit_finally(entry, id);
    let f = t.b.finish().unwrap();
    let analysis = must::analyze(&f, &policy::parse(&text).unwrap(), Budget::default()).unwrap();
    let v = &analysis.values;
    let def = |block, index| v.instr(InstrRef { block, index }).unwrap().def.unwrap();
    let [a, b] = sites.map(|site| def(site, 0));
    assert_ne!(a, b);
    assert!(!v.is_escaped_at_exit(sites[0], a));
    for (resume, value) in resumes.into_iter().zip([a, b]) {
        assert_eq!(v.block(resume).unwrap().entry[t.alias.index()], value);
    }
    let phi = v.block(entry).unwrap().entry[t.alias.index()];
    assert_eq!(v.value_key(phi), Some(&vn::ValueKey::Phi(entry, t.alias)));
    let at = InstrRef {
        block: entry,
        index: 0,
    };
    if project {
        let before = def(sites[0], 1);
        let after = def(sinks[0], 0);
        let projection = |epoch| vn::ValueKey::Proj {
            base: a,
            field: Field::new("owner"),
            epoch,
        };
        assert_eq!(v.value_key(before), Some(&projection(vn::Epoch::Entry)));
        if mutation == Mutation::None {
            assert_eq!(before, after);
        } else {
            assert_ne!(before, after);
            assert_eq!(v.value_key(after), Some(&projection(vn::Epoch::Write(at))));
        }
    }
    // The caller may pass objects that reach each other, so once one of them is
    // given away, a change may reach all of them, and the receiver. The guard's
    // result is never read again, so it is not tracked here.
    let mut reached: std::collections::BTreeSet<_> = (0..).map_while(|n| v.param(n)).collect();
    let receiver = v.lookup(&vn::ValueKey::This).unwrap();
    reached.extend([a, b, phi, receiver]);
    match mutation {
        Mutation::None => {}
        Mutation::Opaque => {
            let effects = v.instr(at).unwrap();
            assert!(effects.clobbered.contains(&a));
            if !project {
                assert_eq!(effects.clobbered, reached);
            }
        }
        Mutation::Field => {
            let effects = v.instr(at).unwrap();
            if project {
                reached.insert(def(sites[0], 1));
            }
            let written = reached.into_iter().map(|base| (base, Field::new("owner")));
            assert_eq!(effects.field_writes, written.collect());
        }
    }
    // A non-pure non-guard may invalidate the live fact on a itself, so it gives the same
    // cause as the finalizer in between, but the permission does not reach the sink.
    // A fresh projection after a bump has no derivation at its new epoch.
    let expected = match (mutation, project) {
        (Mutation::None, _) | (Mutation::Opaque, false) => lost(),
        _ => T13_KILLED,
    };
    let kept = mutation == Mutation::None;
    assert_eq!(permitted(&f, &text, "s1"), kept, "{}", f.to_text());
    for (name, state) in [("s1", expected), ("s2", CANDIDATE)] {
        assert_eq!(
            evaluate(&f, &text, name, Limits::default()).0.state,
            state,
            "{}",
            f.to_text()
        );
    }
}

/// The results of `make` are no known keys. The twin checks a parameter.
#[test]
fn finally_correlated_sites_bypass() {
    proves(&[G, Sink("sink")], "sink");
    correlated_sites(false, Mutation::None);
}

#[test]
fn finally_field_epoch_not_bypassed() {
    correlated_sites(true, Mutation::None);
    correlated_sites(true, Mutation::Opaque);
}

#[test]
fn finally_kill_on_entry_phi_reaches_bypassed_value() {
    correlated_sites(false, Mutation::None);
    correlated_sites(false, Mutation::Opaque);
}

#[test]
fn finally_field_write_on_entry_phi_reaches_bypassed_value() {
    correlated_sites(true, Mutation::None);
    correlated_sites(true, Mutation::Field);
}
