//! Inert, hand-built permission analysis cases. A call's site hint is for display only.
use std::collections::{BTreeMap, BTreeSet};

use veryn_core::evidence::UnknownCause;
use veryn_core::fact::{InvalidationKind as Kill, MayEffectMask as Mask, PredicateKind as Pred};
use veryn_core::id::{RepoPath, SemanticKey, SiteKey, SiteKind};
use veryn_core::ir::Operand::Local;
use veryn_core::ir::*;
use veryn_verify::budget::Budget;
use veryn_verify::perm::must::{Analysis, analyze};
use veryn_verify::perm::transfer::{CallClass, CallModel, value_at};
use veryn_verify::perm::{
    Argument::{Const, Value},
    FactKey, OriginKey, State, Unsupported,
};
use veryn_verify::policy;
use veryn_verify::vn::ValueId;

fn key(name: &str) -> SemanticKey {
    SemanticKey::new(RepoPath::new("src/workspace.ts").unwrap(), name, 0).unwrap()
}

fn import(module: &str, name: &str, path: &[&str]) -> Callee {
    Callee::Import {
        specifier: module.into(),
        imported_name: name.into(),
        member_path: path.iter().map(|field| Field::new(*field)).collect(),
    }
}

struct Body {
    key: SemanticKey,
    b: FunctionBuilder,
    at: BlockId,
    ordinals: BTreeMap<(SiteKind, String), u32>,
}

impl Body {
    fn new(name: &str) -> Self {
        let key = key(name);
        let b = FunctionBuilder::new(key.clone());
        Self {
            key,
            at: b.entry(),
            b,
            ordinals: BTreeMap::new(),
        }
    }

    fn push(&mut self, instr: Instr) {
        self.b.push(self.at, instr);
    }

    fn end(&mut self, term: Terminator) {
        self.b.terminate(self.at, term);
    }

    fn finish(mut self) -> FunctionIr {
        self.end(Terminator::Return(None));
        self.b.finish().unwrap()
    }

    fn call(&mut self, callee: Callee, kind: SiteKind, hint: &str, args: &[LocalId]) -> LocalId {
        let ordinal = self.ordinals.entry((kind, hint.into())).or_default();
        let site = SiteKey::new(self.key.clone(), kind, hint, *ordinal);
        *ordinal += 1;
        let dst = self.b.temp();
        self.push(Instr::Call {
            dst,
            callee,
            site,
            args: args.iter().copied().map(Local).collect(),
        });
        dst
    }

    fn guard(&mut self, name: &str, args: &[LocalId]) -> LocalId {
        self.call(import("./auth", name, &[]), SiteKind::Guard, name, args)
    }

    fn wait(&mut self, promise: LocalId) -> LocalId {
        let dst = self.b.temp();
        self.push(Instr::Await {
            dst,
            src: Local(promise),
        });
        dst
    }

    fn load(&mut self, name: &str, id: LocalId) -> LocalId {
        let p = self.call(
            import("./db", "loadWorkspace", &[]),
            SiteKind::Call,
            "loadWorkspace",
            &[id],
        );
        let dst = self.b.local(name);
        self.push(Instr::Await { dst, src: Local(p) });
        dst
    }

    /// The row that the loader of [`ADMIN`] returns.
    fn row(&mut self, name: &str, id: LocalId) -> LocalId {
        let dst = self.b.local(name);
        self.reload(dst, id);
        dst
    }

    /// Loads a row under a name that is there already.
    fn reload(&mut self, dst: LocalId, id: LocalId) {
        let p = self.call(
            import("./db", ROW_LOADER, &[]),
            SiteKind::Call,
            ROW_LOADER,
            &[id],
        );
        self.push(Instr::Await { dst, src: Local(p) });
    }

    /// A temporary that holds a plain string.
    fn text(&mut self, text: &str) -> LocalId {
        let dst = self.b.temp();
        self.push(Instr::Assign {
            dst,
            src: Operand::Const(ConstValue::Str(text.into())),
        });
        dst
    }

    fn branch(&mut self, cond: LocalId, then_: BlockId, else_: BlockId) {
        self.end(Terminator::Branch {
            cond: Local(cond),
            then_,
            else_,
        });
    }

    fn write(&mut self, obj: LocalId, name: &str, val: LocalId) {
        self.push(Instr::FieldWrite {
            obj: Local(obj),
            field: Field::new(name),
            val: Local(val),
        });
    }

    fn save(mut self, ws: LocalId, name: LocalId) -> FunctionIr {
        let patch = self.b.temp();
        self.push(Instr::Alloc {
            dst: patch,
            kind: AllocKind::Object,
        });
        self.write(patch, "name", name);
        let p = self.call(
            import("./db", "saveWorkspace", &[]),
            SiteKind::Sink,
            "saveWorkspace",
            &[ws, patch],
        );
        self.wait(p);
        self.finish()
    }
}

fn rename_join() -> FunctionIr {
    join_with_admin(true)
}

fn join_with_admin(include_admin: bool) -> FunctionIr {
    let mut f = Body::new("renameJoin");
    let user = f.b.param("user");
    let id = f.b.param("wsId");
    let name = f.b.param("name");
    let via = f.b.param("viaService");
    let ws = f.load("ws", id);
    let service = f.b.block();
    let admin = f.b.block();
    let join = f.b.block();
    f.branch(via, service, admin);
    for (block, guard) in [
        (service, "requireServiceWrite"),
        (admin, "requireWorkspaceAdmin"),
    ] {
        f.at = block;
        if block != admin || include_admin {
            let p = f.guard(guard, &[user, ws]);
            f.wait(p);
        }
        f.end(Terminator::Goto(join));
    }
    f.at = join;
    f.save(ws, name)
}

fn rename_wrong_resource() -> FunctionIr {
    let mut f = Body::new("renameWrongResource");
    let user = f.b.param("user");
    let id = f.b.param("wsId");
    let other_id = f.b.param("otherId");
    let name = f.b.param("name");
    let ws = f.load("ws", id);
    let other = f.load("other", other_id);
    let p = f.guard("requireWorkspaceAdmin", &[user, ws]);
    f.wait(p);
    f.save(other, name)
}

fn rename_dynamic() -> FunctionIr {
    let mut f = Body::new("renameDynamic");
    let user = f.b.param("user");
    let id = f.b.param("wsId");
    let name = f.b.param("name");
    let checks = f.b.param("checks");
    let kind = f.b.param("kind");
    let ws = f.load("ws", id);
    let target = f.b.temp();
    f.push(Instr::Unsupported {
        dst: Some(target),
        reason: UnsupportedReason::ComputedCallee,
        operands: vec![Local(checks), Local(kind)],
    });
    let p = f.call(
        Callee::Dynamic(Local(target)),
        SiteKind::Call,
        "<dynamic>",
        &[user, ws],
    );
    f.wait(p);
    f.save(ws, name)
}

fn cp01() -> ModuleIr {
    let imports = [
        ("./auth", "requireServiceWrite"),
        ("./auth", "requireWorkspaceAdmin"),
        ("./db", "loadWorkspace"),
        ("./db", "saveWorkspace"),
    ]
    .into_iter()
    .map(|(module, name)| ImportBinding {
        local: name.into(),
        specifier: module.into(),
        imported: ImportedName::Named(name.into()),
    })
    .collect();
    ModuleIr::new(
        RepoPath::new("src/workspace.ts").unwrap(),
        vec![rename_join(), rename_wrong_resource(), rename_dynamic()],
        imports,
        ModuleCoverage::default(),
    )
    .unwrap()
}

// CP1 policy with a synthetic sink (resource argument 0, action update).
const CP01: &str = r#"schema_version = 0

[[entrypoint]]
match = { file = "src/workspace.ts", export = "renameJoin" }
principal = "param:0"

[[entrypoint]]
match = { file = "src/workspace.ts", export = "renameWrongResource" }
principal = "param:0"

[[entrypoint]]
match = { file = "src/workspace.ts", export = "renameDynamic" }
principal = "param:0"

[[guard]]
callee = { import = "./auth", name = "requireServiceWrite" }
kind = "async_throws"
establishes = { pred = "ServiceWrite", args = ["arg:0", "arg:1"] }

[[guard]]
callee = { import = "./auth", name = "requireWorkspaceAdmin" }
kind = "async_throws"
establishes = { pred = "WorkspaceAdmin", args = ["arg:0", "arg:1"] }

[[implies]]
from = "ServiceWrite(p, r)"
to = "Allowed(p, 'update', r)"

[[implies]]
from = "WorkspaceAdmin(p, r)"
to = "Allowed(p, 'update', r)"

[[loader]]
callee = { import = "./db", name = "loadWorkspace" }
returns_row = { table = "workspaces", key_arg = 0 }

[[loader]]
callee = { import = "./db", name = "findRow" }
returns_row = { table = "workspaces", key_arg = 0 }
"#;

fn run(f: &FunctionIr, text: &str) -> Analysis {
    analyze(f, &policy::parse(text).unwrap(), Budget::default()).unwrap()
}

fn allowed(user: ValueId, ws: ValueId) -> FactKey {
    FactKey {
        predicate: Pred::Allowed,
        args: vec![Value(user), Const("update".into()), Value(ws)],
    }
}

fn names_no_action(state: &State) -> bool {
    state
        .facts
        .keys()
        .all(|fact| fact.predicate != Pred::Allowed)
}

fn at_end(result: &Analysis, block: BlockId) -> &State {
    result.before(Point::Terminator(block)).unwrap()
}

fn sink(f: &FunctionIr) -> (Point, &[Operand]) {
    for block in f.block_ids() {
        for (i, instr) in f.block(block).unwrap().instrs().iter().enumerate() {
            if let Instr::Call { site, args, .. } = instr
                && site.kind() == SiteKind::Sink
            {
                return (
                    Point::Instr(InstrRef {
                        block,
                        index: i as u32,
                    }),
                    args,
                );
            }
        }
    }
    panic!("missing synthetic sink")
}

fn check_cp01(f: FunctionIr, resource: &str, expected: &[&str]) {
    let result = run(&f, CP01);
    let (at, args) = sink(&f);
    let vn = &result.values;
    let user = vn.param(0).unwrap();
    let target = value_at(vn, at, &args[0]).unwrap();
    assert_eq!(vn.label(user), "user#0");
    assert_eq!(vn.label(target), resource);
    let facts = &result.before(at).unwrap().facts;
    let actual: Vec<_> = facts
        .keys()
        .filter(|key| key.predicate == Pred::Allowed)
        .map(|key| {
            let [Value(p), Const(action), Value(r)] = key.args.as_slice() else {
                panic!("{key:?}")
            };
            assert_eq!(*p, user);
            assert_eq!(action, "update");
            vn.label(*r)
        })
        .collect();
    assert_eq!(actual, expected);
    assert_eq!(
        facts.contains_key(&allowed(user, target)),
        expected.contains(&resource)
    );
    if resource == "other#0" {
        assert!(facts.keys().all(|key| !key.args.contains(&Value(target))));
    }
}

#[test]
fn must_cp01_join() {
    assert_eq!(cp01().to_text(), include_str!("ir/cp01.ir.txt"));
    check_cp01(rename_join(), "ws#0", &["ws#0"]);
}

#[test]
fn must_cp01_wrong_resource() {
    check_cp01(rename_wrong_resource(), "other#0", &["ws#0"]);
}

#[test]
fn must_cp01_dynamic() {
    let f = rename_dynamic();
    assert_eq!(f.coverage(), FunctionCoverage::Partial);
    check_cp01(f, "ws#0", &[]);
}

const LOGIN: &str = r#"
[[guard]]
callee = { import = "./auth", name = "login" }
kind = "throws"
establishes = { pred = "Authenticated", args = ["arg:0"] }
"#;

const ROW_LOADER: &str = "findRow";

const ADMIN: &str = r#"schema_version = 0
[[loader]]
callee = { import = "./db", name = "findRow" }
returns_row = { table = "workspaces", key_arg = 0 }
[[guard]]
callee = { import = "./auth", name = "admin" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
[[implies]]
from = "Admin(p,r)"
to = "Allowed(p,'update',r)"
"#;

fn basic() -> (Body, LocalId, LocalId) {
    let mut f = Body::new("example");
    let user = f.b.param("user");
    let ws = f.b.param("ws");
    (f, user, ws)
}

/// As [`basic`], but the resource is a row that a declared loader returned. Only a check of
/// such a row supports a proof, a check of an object from the caller does not.
fn loaded() -> (Body, LocalId, LocalId) {
    let mut f = Body::new("example");
    let user = f.b.param("user");
    let id = f.b.param("wsId");
    let ws = f.row("ws", id);
    (f, user, ws)
}

/// An object for a control: a parameter, which may be any other object the caller
/// supplied, or one allocated here, which can't be.
fn object(f: &mut Body, name: &str, caller: bool) -> LocalId {
    if caller {
        return f.b.param(name);
    }
    let dst = f.b.local(name);
    f.push(Instr::Alloc {
        dst,
        kind: AllocKind::Object,
    });
    dst
}

fn requirement(result: &Analysis) -> FactKey {
    allowed(
        result.values.param(0).unwrap(),
        result.values.param(1).unwrap(),
    )
}

/// As [`requirement`], for the row that [`loaded`] puts first.
fn row_requirement(result: &Analysis) -> FactKey {
    let row = InstrRef {
        block: result.values.cfg().rpo()[0],
        index: 1,
    };
    allowed(
        result.values.param(0).unwrap(),
        result.values.instr(row).unwrap().def.unwrap(),
    )
}

fn alternate(login_only: bool, suspend: bool) -> (Analysis, BlockId) {
    let (mut f, u, w) = basic();
    let via = f.b.param("viaService");
    let service = f.b.block();
    let admin = f.b.block();
    let join = f.b.block();
    f.branch(via, service, admin);
    f.at = service;
    let p = f.guard("requireServiceWrite", &[u, w]);
    f.wait(p);
    f.end(Terminator::Goto(join));
    f.at = admin;
    if login_only {
        f.guard("login", &[u]);
    } else {
        let p = f.guard("requireWorkspaceAdmin", &[u, w]);
        f.wait(p);
    }
    f.end(Terminator::Goto(join));
    f.at = join;
    if suspend {
        f.wait(via);
    }
    let text = format!(
        r#"{CP01}{LOGIN}
[[predicate]]
name = "WorkspaceAdmin"
invalidated_by = ["field_write", "alias_mutation", "await"]
"#
    );
    (run(&f.finish(), &text), join)
}

#[test]
fn must_alternate_branch_join() {
    let (result, join) = alternate(false, false);
    let facts = &at_end(&result, join).facts;
    assert_eq!(facts.len(), 1);
    let origins = &facts[&requirement(&result)];
    assert_eq!(origins.len(), 1);
    let (OriginKey::Join(sites), triggers) = origins.first_key_value().unwrap() else {
        panic!("expected a join")
    };
    assert_eq!(
        sites.iter().map(SiteKey::callee_hint).collect::<Vec<_>>(),
        ["requireServiceWrite", "requireWorkspaceAdmin"]
    );
    assert_eq!(
        *triggers,
        BTreeSet::from([Kill::Await, Kill::AliasMutation, Kill::FieldWrite(None)])
    );
}

#[test]
fn must_alternate_branch_login_twin() {
    let (result, join) = alternate(true, false);
    assert!(at_end(&result, join).facts.is_empty());
}

#[test]
fn must_alternate_branch_trigger_union() {
    let (result, join) = alternate(false, true);
    let before = result
        .before(Point::Instr(InstrRef {
            block: join,
            index: 0,
        }))
        .unwrap();
    assert!(before.facts.contains_key(&requirement(&result)));
    assert!(at_end(&result, join).facts.is_empty());
}

fn straight(text: &str, build: impl FnOnce(&mut Body, LocalId, LocalId)) -> (Analysis, BlockId) {
    let (mut f, u, w) = basic();
    build(&mut f, u, w);
    let exit = f.at;
    (run(&f.finish(), text), exit)
}

fn proves((result, block): &(Analysis, BlockId)) -> bool {
    at_end(result, *block)
        .facts
        .contains_key(&requirement(result))
}

#[test]
fn must_login_only() {
    let (result, end) = straight(&format!("{ADMIN}{LOGIN}"), |f, u, _| {
        f.guard("login", &[u]);
    });
    let facts = &at_end(&result, end).facts;
    assert_eq!(
        facts.keys().collect::<Vec<_>>(),
        [&FactKey {
            predicate: Pred::Authenticated,
            args: vec![Value(result.values.param(0).unwrap())],
        }]
    );
}

#[test]
fn must_reassigned_resource_and_copy_have_distinct_answers() {
    let (mut f, u, w) = basic();
    let original = f.b.local("original");
    f.push(Instr::Assign {
        dst: original,
        src: Local(w),
    });
    f.guard("admin", &[u, w]);
    f.push(Instr::Alloc {
        dst: w,
        kind: AllocKind::Object,
    });
    f.call(
        import("./db", "save", &[]),
        SiteKind::Sink,
        "save",
        &[w, original],
    );
    let f = f.finish();
    let result = run(&f, ADMIN);
    let (at, args) = sink(&f);
    let vn = &result.values;
    let new = value_at(vn, at, &args[0]).unwrap();
    let old = value_at(vn, at, &args[1]).unwrap();
    assert_eq!(vn.label(new), "ws#1");
    assert_eq!(old, vn.param(1).unwrap());
    let facts = &result.before(at).unwrap().facts;
    assert!(!facts.contains_key(&allowed(vn.param(0).unwrap(), new)));
    let origins = &facts[&requirement(&result)];
    assert_eq!(
        origins.values().next().unwrap(),
        &BTreeSet::from([Kill::AliasMutation, Kill::FieldWrite(None)])
    );
    assert!(
        origins
            .values()
            .all(|triggers| !triggers.contains(&Kill::Reassign))
    );
}

#[test]
fn must_reassigned_principal_is_not_original_user() {
    let (result, end) = straight(ADMIN, |f, u, w| {
        let other = f.b.param("other");
        f.push(Instr::Assign {
            dst: u,
            src: Local(other),
        });
        f.guard("admin", &[u, w]);
    });
    let facts = &at_end(&result, end).facts;
    assert!(!facts.contains_key(&requirement(&result)));
    assert!(facts.contains_key(&allowed(
        result.values.param(2).unwrap(),
        result.values.param(1).unwrap()
    )));
}

#[test]
fn must_guard_return_value_is_checked() {
    let text = ADMIN
        .replace("\"throws\"", "\"returns_checked\"")
        .replace("\"arg:1\"", "\"ret\"");
    // With the row as an argument that the policy does not bind, the call names no action.
    let (result, end) = straight(&text, |f, u, w| {
        f.guard("admin", &[u, w]);
    });
    assert!(names_no_action(at_end(&result, end)));
    let (result, end) = straight(&text, |f, u, _| {
        f.guard("admin", &[u]);
    });
    let returned = result
        .values
        .instr(InstrRef {
            block: end,
            index: 0,
        })
        .unwrap()
        .def
        .unwrap();
    let facts = &at_end(&result, end).facts;
    assert!(facts.contains_key(&allowed(result.values.param(0).unwrap(), returned)));
    assert!(!facts.contains_key(&requirement(&result)));
}

/// What a guard call is given beside the arguments that the policy binds.
const BESIDE: [(&str, bool); 6] = [
    ("nothing", true),
    ("update", true),
    ("delete", false),
    ("parameter", false),
    ("object with delete", false),
    ("result of a call", false),
];

fn beside(f: &mut Body, given: &str) -> Option<LocalId> {
    Some(match given {
        "nothing" => return None,
        "parameter" => f.b.param("action"),
        "object with delete" => {
            let options = object(f, "options", false);
            let action = f.text("delete");
            f.write(options, "action", action);
            options
        }
        // Declared, so that nothing but the argument is in question.
        "result of a call" => f.guard("login", &[]),
        text => f.text(text),
    })
}

#[test]
fn an_unbound_argument_that_may_name_another_action_is_refused() {
    let returned = ADMIN
        .replace("\"throws\"", "\"returns_checked\"")
        .replace("\"arg:1\"", "\"ret\"");
    for (given, right) in BESIDE {
        // The guard binds what it returns.
        let mut guard = None;
        let (result, end) = straight(&returned, |f, u, _| {
            let more = beside(f, given);
            let args: Vec<_> = [u].into_iter().chain(more).collect();
            guard = Some(f.guard("admin", &args));
        });
        assert!(guard.is_some());
        let state = at_end(&result, end);
        assert_eq!(names_no_action(state), !right, "returned, {given}");

        // The guard binds both arguments, and the statement writes the row.
        let f = loaded_program(|f, u, w| {
            let more = beside(f, given);
            let args: Vec<_> = [u, w].into_iter().chain(more).collect();
            f.guard("admin", &args);
        });
        let result = verdict(&f, ADMIN);
        if right {
            proof(&result);
        } else {
            assert!(!result.must_proved, "{given}");
            assert!(
                body(&result)
                    .unknown_causes
                    .contains(&UnknownCause::GuardActionMismatch),
                "{given}: {:?}",
                body(&result).unknown_causes
            );
        }
    }
    // The guard binds a field of an object, and another field names an action. The object is
    // refused whatever it holds; the value itself proves.
    let by_field = ADMIN.replace("arg:0", "arg:0.user");
    for (action, text) in [
        (Some("delete"), by_field.as_str()),
        (Some("update"), by_field.as_str()),
        (None, by_field.as_str()),
        (None, ADMIN),
    ] {
        let f = loaded_program(|f, u, w| {
            let context = object(f, "context", false);
            f.write(context, "user", u);
            if let Some(action) = action {
                let action = f.text(action);
                f.write(context, "action", action);
            }
            let first = if text == ADMIN { u } else { context };
            f.guard("admin", &[first, w]);
        });
        let result = verdict(&f, text);
        if text == ADMIN {
            proof(&result);
        } else {
            assert!(!result.must_proved, "{action:?}");
            assert_ne!(
                result.task.state,
                TaskState::Resolved(ResolvedClass::EstablishedUnderModel),
                "{action:?}"
            );
        }
    }
}

#[test]
fn must_repeated_variable_binds_one_value() {
    let text = ADMIN
        .replace("Admin(p,r)", "Admin(p,p)")
        .replace("'update',r", "'update',p");
    for same in [true, false] {
        let (result, end) = straight(&text, |f, u, w| {
            let copy = f.b.local("copy");
            f.push(Instr::Assign {
                dst: copy,
                src: Local(if same { u } else { w }),
            });
            f.guard("admin", &[u, copy]);
        });
        let facts = &at_end(&result, end).facts;
        let user = result.values.param(0).unwrap();
        assert!(
            facts
                .keys()
                .any(|fact| fact.predicate == Pred::Custom("Admin".into()))
        );
        assert_eq!(facts.contains_key(&allowed(user, user)), same);
        // A broken unifier could also bind p to its *last* occurrence
        // and infer Allowed(ws, 'update', ws) for Admin(user, ws).
        assert_eq!(facts.len(), if same { 2 } else { 1 });
    }
}

#[test]
fn must_missing_guard_argument_is_unbound() {
    let text = ADMIN.replace("arg:1", "arg:2");
    let (result, end) = straight(&text, |f, u, w| {
        f.guard("admin", &[u, w]);
    });
    let state = at_end(&result, end);
    assert!(state.facts.is_empty());
    assert!(matches!(
        state.unsupported.first(),
        Some(Unsupported::Unbound {
            role: policy::ArgRole::Arg { index: 2, .. },
            ..
        })
    ));
    // The argument between has to be a plain string that names the action.
    for (action, right) in [
        (Some("update"), true),
        (Some("delete"), false),
        (None, false),
    ] {
        let result = straight(&text, |f, u, w| {
            let middle = action.map_or(u, |action| f.text(action));
            f.guard("admin", &[u, middle, w]);
        });
        assert_eq!(proves(&result), right, "{action:?}");
    }
}

#[test]
fn must_transitive_closure_and_action_constants() {
    let text = format!(
        r#"{ADMIN}
[[implies]]
from = "Allowed(x,'update',y)"
to = "MemberOf(y,x)"
[[implies]]
from = "Allowed(x,'delete',y)"
to = "Equal(x,y)"
[[implies]]
from = "MemberOf(y,x)"
to = "Authenticated(x)"
"#
    );
    let (result, end) = straight(&text, |f, u, w| {
        f.guard("admin", &[u, w]);
    });
    let facts = &at_end(&result, end).facts;
    let u = Value(result.values.param(0).unwrap());
    let w = Value(result.values.param(1).unwrap());
    assert_eq!(facts.len(), 4);
    assert!(!facts.keys().any(|fact| fact.predicate == Pred::Equal));
    assert!(facts.contains_key(&FactKey {
        predicate: Pred::MemberOf,
        args: vec![w, u.clone()]
    }));
    assert_eq!(
        facts[&FactKey {
            predicate: Pred::Authenticated,
            args: vec![u]
        }],
        facts[&requirement(&result)]
    );
}

#[test]
fn must_context_guard_predicate_and_implication_are_separate() {
    for text in [
        ADMIN.replace("kind =", "context = [\"tenant\"]\nkind ="),
        format!("{ADMIN}\ncontext = [\"tenant\"]"),
        format!(
            "{ADMIN}\n[[predicate]]\nname = \"Admin\"\ninvalidated_by = []\ncontext = [\"tenant\"]"
        ),
        format!(
            "{ADMIN}\n[[predicate]]\nname = \"Allowed\"\ninvalidated_by = []\ncontext = [\"tenant\"]"
        ),
    ] {
        let text = format!(
            "{text}\n[[implies]]\nfrom = \"Allowed(a,'update',b)\"\nto = \"MemberOf(a,b)\""
        );
        let (result, end) = straight(&text, |f, u, w| {
            f.guard("admin", &[u, w]);
        });
        let state = at_end(&result, end);
        for pred in [Pred::Allowed, Pred::MemberOf] {
            assert!(!state.facts.keys().any(|key| key.predicate == pred));
            assert!(
                state
                    .unsupported
                    .iter()
                    .any(|item| matches!(item, Unsupported::Context { site, fact }
                if site.callee_hint() == "admin" && fact.predicate == pred))
            );
        }
    }
}

#[test]
fn must_context_survives_join_without_a_proof() {
    let text = CP01.replace(
        "from = \"WorkspaceAdmin",
        "context = [\"tenant\"]\nfrom = \"WorkspaceAdmin",
    );
    let f = rename_join();
    let result = run(&f, &text);
    let state = result.before(sink(&f).0).unwrap();
    assert!(state.facts.is_empty());
    assert!(
        state
            .unsupported
            .iter()
            .any(|item| matches!(item, Unsupported::Context { site, fact }
        if site.callee_hint() == "requireWorkspaceAdmin" && fact.predicate == Pred::Allowed))
    );
}

fn guard_only(kinds: &str) -> String {
    format!("{ADMIN}\n[[predicate]]\nname = \"Admin\"\ninvalidated_by = [{kinds}]")
}

/// Allowed adds no trigger of its own here.
fn triggers(kinds: &str) -> String {
    format!(
        "{ADMIN}\n[[predicate]]\nname = \"Admin\"\ninvalidated_by = [{kinds}]\n[[predicate]]\nname = \"Allowed\"\ninvalidated_by = []"
    )
}

#[test]
fn must_rederivation_keeps_independent_triggers_on_one_path() {
    let text = format!(
        r#"{}
[[guard]]
callee = {{ import = "./auth", name = "other" }}
kind = "throws"
establishes = {{ pred = "Other", args = ["arg:0", "arg:1"] }}
[[implies]]
from = "Other(x,y)"
to = "Allowed(x,'update',y)"
[[predicate]]
name = "Other"
invalidated_by = ["field_write"]
"#,
        triggers("\"await\"")
    );
    let (result, end) = straight(&text, |f, u, w| {
        f.guard("admin", &[u, w]);
        f.guard("other", &[u, w]);
        let next = f.b.block();
        f.end(Terminator::Goto(next));
        f.at = next;
        f.wait(w);
        f.write(w, "tenantId", u);
    });
    let key = requirement(&result);
    let before = |index| {
        &result
            .before(Point::Instr(InstrRef { block: end, index }))
            .unwrap()
            .facts[&key]
    };
    assert_eq!(before(0).len(), 2);
    assert_eq!(before(1).len(), 1);
    assert_eq!(
        before(1).values().next(),
        Some(&BTreeSet::from([Kill::FieldWrite(None)]))
    );
    assert!(at_end(&result, end).facts.is_empty());
}

#[test]
fn must_field_write_through_copy_and_named_trigger() {
    for (text, field, survives) in [
        (ADMIN.to_owned(), "tenantId", false),
        (triggers("\"field_write:name\""), "tenantId", true),
        (triggers("\"field_write:name\""), "name", false),
        (triggers(""), "name", true),
        // Without its own entry, Allowed counts with the default list.
        (guard_only("\"field_write:name\""), "tenantId", false),
        (guard_only(""), "name", false),
    ] {
        let analysis = straight(&text, |f, u, w| {
            let alias = f.b.local("alias");
            f.push(Instr::Assign {
                dst: alias,
                src: Local(w),
            });
            f.guard("admin", &[u, w]);
            f.write(alias, field, u);
        });
        assert_eq!(proves(&analysis), survives);
    }
}

#[test]
fn must_write_through_phi_revokes_input_but_unrelated_write_does_not() {
    // The other parameter may be w itself, with or without the phi.
    for target in ["phi", "parameter", "local"] {
        let (mut f, u, w) = basic();
        let other = f.b.param("other");
        let local = object(&mut f, "local", false);
        let c = f.b.param("c");
        let o = f.b.local("o");
        let a = f.b.block();
        let b = f.b.block();
        let join = f.b.block();
        f.guard("admin", &[u, w]);
        f.branch(c, a, b);
        for (arm, src) in [(a, w), (b, other)] {
            f.at = arm;
            f.push(Instr::Assign {
                dst: o,
                src: Local(src),
            });
            f.end(Terminator::Goto(join));
        }
        f.at = join;
        let written = match target {
            "phi" => o,
            "parameter" => other,
            _ => local,
        };
        f.write(written, "f", u);
        f.call(import("./db", "save", &[]), SiteKind::Sink, "save", &[w]);
        let f = f.finish();
        let result = run(&f, ADMIN);
        assert_eq!(
            result
                .before(sink(&f).0)
                .unwrap()
                .facts
                .contains_key(&requirement(&result)),
            target == "local",
            "{target}"
        );
    }
}

#[test]
fn must_context_gated_purity_does_not_preserve_a_proof() {
    for conditional in [true, false] {
        let context = if conditional {
            "context = [\"region\"]"
        } else {
            ""
        };
        let text = format!(
            r#"{ADMIN}
[[non_guard]]
callee = {{ import = "./auth", name = "read" }}
pure = true
{context}
"#
        );
        let call = import("./auth", "read", &[]);
        let policy = policy::parse(&text).unwrap();
        assert!(matches!(
            CallModel::new(&policy).classify(&call),
            CallClass::NonGuard(_)
        ));
        let (result, end) = straight(&text, |f, u, w| {
            f.guard("admin", &[u, w]);
            f.call(call, SiteKind::Call, "read", &[w]);
        });
        let state = at_end(&result, end);
        assert_eq!(
            state.facts.contains_key(&requirement(&result)),
            !conditional
        );
        assert_eq!(state.unsupported.iter().any(|issue| matches!(issue,
            Unsupported::Context { site, fact } if site.callee_hint() == "read" && *fact == requirement(&result)
        )), conditional);
        assert_eq!(state.unsupported.is_empty(), !conditional);
    }
}

#[test]
fn must_context_through_phi_is_visible_even_for_delayed_guards() {
    for kind in ["returns_bool", "async_returns_bool", "async_throws"] {
        for conditional in [true, false] {
            let context = if conditional {
                "context = [\"region\"]\n"
            } else {
                ""
            };
            let text = ADMIN.replace("kind = \"throws\"", &format!("{context}kind = \"{kind}\""));
            let (mut f, u, w) = basic();
            let c = f.b.param("cond");
            let ok = f.b.local("ok");
            let a = f.b.block();
            let b = f.b.block();
            let join = f.b.block();
            f.branch(c, a, b);
            f.at = a;
            let guard = f.guard("admin", &[u, w]);
            f.push(Instr::Assign {
                dst: ok,
                src: Local(guard),
            });
            f.end(Terminator::Goto(join));
            f.at = b;
            f.push(Instr::Assign {
                dst: ok,
                src: Local(c),
            });
            f.end(Terminator::Goto(join));
            f.at = join;
            let test = if kind.starts_with("async") {
                f.wait(ok)
            } else {
                ok
            };
            if kind.ends_with("bool") {
                let yes = f.b.block();
                let no = f.b.block();
                f.branch(test, yes, no);
                f.b.terminate(no, Terminator::Return(None));
                f.at = yes;
            }
            let end = f.at;
            let result = run(&f.finish(), &text);
            let state = at_end(&result, end);
            assert!(state.facts.is_empty());
            assert_eq!(state.unsupported.iter().any(|issue| matches!(issue,
                Unsupported::Context { site, fact } if site.callee_hint() == "admin" && *fact == requirement(&result)
            )), conditional);
            assert_eq!(state.unsupported.is_empty(), !conditional);
        }
    }
}

#[test]
fn must_async_throws_requires_await_of_that_promise() {
    let text = triggers("\"await\"").replace("\"throws\"", "\"async_throws\"");
    for use_it in [true, false] {
        let (result, end) = straight(&text, |f, u, w| {
            let promise = f.guard("admin", &[u, w]);
            let alias = f.b.local("alias");
            f.push(Instr::Assign {
                dst: alias,
                src: Local(promise),
            });
            f.wait(if use_it { alias } else { w });
        });
        assert!(
            result
                .before(Point::Instr(InstrRef {
                    block: end,
                    index: 2
                }))
                .unwrap()
                .facts
                .is_empty()
        );
        assert_eq!(
            at_end(&result, end)
                .facts
                .contains_key(&requirement(&result)),
            use_it
        );
    }
}

#[test]
fn must_own_await_kills_then_generates_and_next_await_honors_triggers() {
    for (guard, survives) in [
        ("requireServiceWrite", true),
        ("requireWorkspaceAdmin", false),
    ] {
        let text = format!(
            "{CP01}\n[[predicate]]\nname = \"WorkspaceAdmin\"\ninvalidated_by = [\"await\"]"
        );
        let (result, end) = straight(&text, |f, u, w| {
            let p = f.guard(guard, &[u, w]);
            f.wait(p);
            f.wait(w);
        });
        assert!(
            result
                .before(Point::Instr(InstrRef {
                    block: end,
                    index: 2
                }))
                .unwrap()
                .facts
                .contains_key(&requirement(&result))
        );
        assert_eq!(
            at_end(&result, end)
                .facts
                .contains_key(&requirement(&result)),
            survives
        );
    }
}

fn boolean(kind: &str, event: &str, throw: bool) -> (Analysis, BlockId, BlockId) {
    let (mut f, u, w) = basic();
    let c = f.b.param("c");
    let test = f.guard("admin", &[u, w]);
    let value = if kind.starts_with("async") && event != "unawaited" {
        f.wait(test)
    } else {
        test
    };
    let ok = f.b.local("ok");
    f.push(Instr::Assign {
        dst: ok,
        src: Local(value),
    });
    match event {
        "write" => f.write(w, "name", u),
        "clobber" => {
            f.call(
                import("./unknown", "read", &[]),
                SiteKind::Call,
                "read",
                &[w],
            );
        }
        "await" => {
            f.wait(c);
        }
        "one branch" => {
            let change = f.b.block();
            let join = f.b.block();
            f.branch(c, change, join);
            f.at = change;
            f.write(w, "name", u);
            f.end(Terminator::Goto(join));
            f.at = join;
        }
        "none" | "unawaited" => {}
        _ => panic!("unknown event"),
    }
    let yes = f.b.block();
    let no = f.b.block();
    // if (!ok) throw: the frontend swaps the successors of the negated test.
    f.branch(ok, yes, no);
    f.b.terminate(
        no,
        if throw {
            Terminator::Throw(Local(c))
        } else {
            Terminator::Return(None)
        },
    );
    f.at = yes;
    let text = triggers("\"await\", \"field_write\", \"alias_mutation\"")
        .replace("\"throws\"", &format!("\"{kind}\""));
    (run(&f.finish(), &text), yes, no)
}

#[test]
fn must_returns_bool_only_on_truthy_edge_or_fallthrough_after_throw() {
    for kind in ["returns_bool", "async_returns_bool"] {
        for throw in [false, true] {
            let (result, yes, no) = boolean(kind, "none", throw);
            assert!(
                at_end(&result, yes)
                    .facts
                    .contains_key(&requirement(&result))
            );
            assert!(at_end(&result, no).facts.is_empty());
            assert!(
                at_end(&result, result.values.cfg().rpo()[0])
                    .facts
                    .is_empty()
            );
        }
    }
    let (result, yes, _) = boolean("async_returns_bool", "unawaited", false);
    assert!(at_end(&result, yes).facts.is_empty());
}

#[test]
fn must_invalidated_pending_bool_cannot_restore_proof() {
    for kind in ["returns_bool", "async_returns_bool"] {
        for event in ["write", "clobber", "await", "one branch"] {
            let (result, yes, _) = boolean(kind, event, true);
            assert!(at_end(&result, yes).facts.is_empty(), "{kind}, {event}");
        }
    }
}

#[test]
fn must_async_bool_short_circuit_join() {
    for check_second in [true, false] {
        let (mut f, u, w) = basic();
        let second = f.b.block();
        let deny = f.b.block();
        let success = f.b.block();
        let a = f.guard("requireServiceWrite", &[u, w]);
        let ok = f.wait(a);
        f.branch(ok, success, second);
        f.at = second;
        let b = f.guard("requireWorkspaceAdmin", &[u, w]);
        let ok = if check_second { f.wait(b) } else { b };
        f.branch(ok, success, deny);
        f.b.terminate(deny, Terminator::Throw(Local(w)));
        f.at = success;
        let result = run(
            &f.finish(),
            &CP01.replace("async_throws", "async_returns_bool"),
        );
        assert_eq!(
            at_end(&result, success)
                .facts
                .contains_key(&requirement(&result)),
            check_second
        );
        assert!(at_end(&result, deny).facts.is_empty());
    }
}

#[test]
fn must_parallel_branch_edges_to_one_target_are_both_counted() {
    let (mut f, u, w) = basic();
    let join = f.b.block();
    let ok = f.guard("admin", &[u, w]);
    f.branch(ok, join, join);
    f.at = join;
    let result = run(&f.finish(), &ADMIN.replace("throws", "returns_bool"));
    assert!(at_end(&result, join).facts.is_empty());
}

const CALLS: &str = r#"
[[loader]]
callee = { import = "./db", name = "db", method = "load" }
returns_row = { table = "workspaces", key_arg = 0 }
[[sink]]
callee = { import = "./db", name = "db", method = "save" }
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.workspaces]
key = "id"
action_for = { UPDATE = "update" }
[[non_guard]]
callee = { import = "./auth", name = "read" }
pure = true
[[non_guard]]
callee = { import = "./auth", name = "change" }
"#;

#[test]
fn must_policy_calls_do_not_kill_and_pure_non_guard_is_distinct() {
    let text = format!("{ADMIN}{CALLS}{LOGIN}");
    let (result, end) = straight(&text, |f, u, w| {
        f.guard("admin", &[u, w]);
        f.guard("login", &[u]);
        f.call(
            import("./db", "db", &["load"]),
            SiteKind::Loader,
            "db.load",
            &[w],
        );
        f.call(
            import("./db", "db", &["save"]),
            SiteKind::Sink,
            "db.save",
            &[u, w],
        );
        f.call(import("./auth", "read", &[]), SiteKind::Call, "read", &[w]);
    });
    assert!(
        at_end(&result, end)
            .facts
            .contains_key(&requirement(&result))
    );
    assert_eq!(
        result.effects,
        Mask::DB_READ | Mask::DB_WRITE | Mask::GUARD_CALL
    );
    for index in 0..5 {
        let effects = result.values.instr(InstrRef { block: end, index }).unwrap();
        assert!(!effects.opaque_call && effects.clobbered.is_empty() && effects.escaped.is_empty());
    }
    let policy = policy::parse(&text).unwrap();
    let model = CallModel::new(&policy);
    assert!(
        matches!(model.classify(&import("./auth","change",&[])), CallClass::NonGuard(rule) if !rule.pure)
    );
    assert_eq!(
        model.classify(&import("./unknown", "change", &[])),
        CallClass::Opaque
    );
}

#[test]
fn must_only_exact_imports_match_regardless_of_hint() {
    let text = format!("{ADMIN}{CALLS}");
    let policy = policy::parse(&text).unwrap();
    let model = CallModel::new(&policy);
    assert!(matches!(
        model.classify(&import("./db", "db", &["save"])),
        CallClass::Sink(_)
    ));
    for mismatch in [
        import("./wrong", "admin", &[]),
        import("./auth", "other", &[]),
        import("./auth", "admin", &["method"]),
        import("./db", "db", &[]),
        import("./db", "db", &["save", "nested"]),
        Callee::Local(key("admin")),
        Callee::Opaque {
            reason: OpaqueReason::UnresolvedGlobal,
            name: "admin".into(),
            receiver: None,
        },
        Callee::Dynamic(Operand::This),
    ] {
        assert_eq!(model.classify(&mismatch), CallClass::Opaque);
        assert!(!proves(&straight(&text, |f, u, w| {
            f.call(mismatch, SiteKind::Guard, "admin", &[u, w]);
        })));
    }
    assert!(proves(&straight(&text, |f, u, w| {
        f.call(
            import("./auth", "admin", &[]),
            SiteKind::Call,
            "different",
            &[u, w],
        );
    })));
}

#[test]
fn must_alias_mutation_kills_only_sensitive_derivations() {
    for (text, survives) in [(ADMIN.to_owned(), false), (triggers("\"await\""), true)] {
        for name in ["unknown", "change", "dynamic", "unsupported"] {
            let case = straight(&format!("{text}{CALLS}"), |f, u, w| {
                f.guard("admin", &[u, w]);
                if name == "unsupported" {
                    f.push(Instr::Unsupported {
                        dst: None,
                        reason: UnsupportedReason::ComputedWrite,
                        operands: vec![Local(w)],
                    });
                } else {
                    let callee = if name == "dynamic" {
                        Callee::Dynamic(Local(w))
                    } else {
                        import("./auth", name, &[])
                    };
                    f.call(callee, SiteKind::Call, name, &[w]);
                }
            });
            assert_eq!(proves(&case), survives, "{name}");
        }
    }
}

#[test]
fn must_escape_then_opaque_call_clobbers_without_direct_argument() {
    for escape in ["none", "store", "array", "closure", "passed"] {
        let case = straight(ADMIN, |f, u, w| {
            let holder = f.b.temp();
            let kind = match escape {
                "array" => AllocKind::Array(vec![Local(w)]),
                "closure" => AllocKind::Closure {
                    func: key("nested"),
                    captures: vec![w],
                },
                _ => AllocKind::Object,
            };
            f.push(Instr::Alloc { dst: holder, kind });
            if escape == "store" {
                f.write(holder, "resource", w);
            }
            if escape == "passed" {
                f.call(
                    import("./extra", "store", &[]),
                    SiteKind::Call,
                    "store",
                    &[w],
                );
            }
            f.guard("admin", &[u, w]);
            f.call(
                import("./extra", "audit", &[]),
                SiteKind::Call,
                "audit",
                &[],
            );
        });
        assert_eq!(proves(&case), escape == "none", "{escape}");
    }
}

#[test]
fn must_may_effect_union_is_independent_of_proof() {
    let mut masks = Vec::new();
    for given in ["resource", "parameter", "local"] {
        let (mut f, u, w) = basic();
        let c = f.b.param("cond");
        let local = object(&mut f, "local", false);
        let a = f.b.block();
        let b = f.b.block();
        let join = f.b.block();
        f.guard("admin", &[u, w]);
        f.branch(c, a, b);
        f.at = a;
        f.call(
            import("./db", "db", &["load"]),
            SiteKind::Loader,
            "db.load",
            &[w],
        );
        f.end(Terminator::Goto(join));
        f.at = b;
        let argument = match given {
            "resource" => w,
            "parameter" => c,
            _ => local,
        };
        f.call(
            import("./unknown", "audit", &[]),
            SiteKind::Call,
            "audit",
            &[argument],
        );
        f.end(Terminator::Goto(join));
        f.at = join;
        let result = run(&f.finish(), &format!("{ADMIN}{CALLS}"));
        assert_eq!(
            result.effects,
            Mask::GUARD_CALL | Mask::OPAQUE_CALL | Mask::DB_READ
        );
        assert_eq!(
            at_end(&result, join)
                .facts
                .contains_key(&requirement(&result)),
            given == "local",
            "{given}"
        );
        masks.push(result.effects);
    }
    assert!(masks.iter().all(|mask| *mask == masks[0]));
}

#[test]
fn must_projection_role_uses_only_a_current_read() {
    // An argument that is bound by a field counts as unbound, so it names no action. A
    // predicate without an action shows which read the role takes.
    let admin = ADMIN.replace("arg:1", "arg:1.owner");
    let owner_only = LOGIN
        .replace("arg:0", "arg:1.owner")
        .replace("login", "admin");
    let owner_only = format!("schema_version = 0{owner_only}");
    let actions = [
        "missing",
        "read",
        "overwrite",
        "reread",
        "unrelated",
        "clobber",
    ];
    for (action, text) in actions
        .iter()
        .flat_map(|action| [(*action, &admin), (*action, &owner_only)])
    {
        let (result, end) = straight(text, |f, u, w| {
            let read = |f: &mut Body| {
                let dst = f.b.temp();
                f.push(Instr::FieldRead {
                    dst,
                    obj: Local(w),
                    field: Field::new("owner"),
                });
            };
            if action != "missing" {
                read(f);
            }
            match action {
                "overwrite" | "reread" => f.write(w, "owner", u),
                "unrelated" => f.write(w, "name", u),
                "clobber" => {
                    f.call(
                        import("./unknown", "audit", &[]),
                        SiteKind::Call,
                        "audit",
                        &[w],
                    );
                }
                _ => {}
            }
            if action == "reread" {
                read(f);
            }
            f.guard("admin", &[u, w]);
        });
        let state = at_end(&result, end);
        if matches!(action, "read" | "reread" | "unrelated") {
            let index = if action == "reread" { 2 } else { 0 };
            let owner = result
                .values
                .instr(InstrRef { block: end, index })
                .unwrap()
                .def
                .unwrap();
            if *text == admin {
                assert!(names_no_action(state), "{action}");
                assert!(
                    !matches!(state.unsupported.first(), Some(Unsupported::Unbound { .. })),
                    "{action}"
                );
                continue;
            }
            let fact = FactKey {
                predicate: Pred::Authenticated,
                args: vec![Value(owner)],
            };
            assert!(state.facts.contains_key(&fact), "{action}");
            assert!(state.unsupported.is_empty());
        } else {
            assert!(state.facts.is_empty());
            assert!(matches!(
                state.unsupported.first(),
                Some(Unsupported::Unbound { .. })
            ));
        }
    }
}

#[test]
fn must_entry_principal_projection_obeys_epoch_changes() {
    // A guard that binds a field of the user names no action, so the predicate has none.
    let login = LOGIN
        .replace("arg:0", "arg:0.user")
        .replace("login", "admin");
    let text = format!(
        r#"schema_version = 0{}
[[entrypoint]]
match = {{ file = "src/workspace.ts", export = "example" }}
principal = "param:0.user"
[[predicate]]
name = "Authenticated"
invalidated_by = ["field_write", "alias_mutation"]
"#,
        login
    );
    let action = text.replace(
        &login,
        &ADMIN.replace("arg:0", "arg:0.user")["schema_version = 0".len()..],
    );
    let (result, end) = straight(&action, |f, u, w| {
        f.guard("admin", &[u, w]);
    });
    assert!(names_no_action(at_end(&result, end)));
    for event in ["unrelated", "other field", "write", "opaque"] {
        let (result, end) = straight(&text, |f, u, w| {
            f.guard("admin", &[u, w]);
            match event {
                "write" => f.write(u, "user", w),
                "unrelated" => {
                    let local = object(f, "local", false);
                    f.write(local, "role", w);
                }
                // `user` may be its own `user.user`, so this may change the principal.
                "other field" => f.write(u, "role", w),
                _ => {
                    f.call(
                        import("./unknown", "audit", &[]),
                        SiteKind::Call,
                        "audit",
                        &[u],
                    );
                }
            }
        });
        let proof = &result
            .before(Point::Instr(InstrRef {
                block: end,
                index: 1,
            }))
            .unwrap()
            .facts;
        let fact = proof
            .keys()
            .find(|k| k.predicate == Pred::Authenticated)
            .unwrap();
        let Value(id) = fact.args[0] else {
            panic!("expected principal value")
        };
        assert_eq!(result.values.label(id), "user#0.user@0");
        assert_eq!(
            at_end(&result, end).facts.contains_key(fact),
            event == "unrelated",
            "{event}"
        );
    }
}

#[test]
fn must_repeated_await_after_conditional_await_respects_invalidation() {
    for (event, survives) in [
        ("none", true),
        ("write", false),
        ("clobber", false),
        ("await", false),
    ] {
        let (mut f, u, w) = basic();
        let c = f.b.param("cond");
        let p = f.guard("admin", &[u, w]);
        let early = f.b.block();
        let join = f.b.block();
        f.branch(c, early, join);
        f.at = early;
        f.wait(p);
        if event == "write" {
            f.write(w, "tenantId", u);
        }
        if event == "clobber" {
            f.call(
                import("./extra", "audit", &[]),
                SiteKind::Call,
                "audit",
                &[w],
            );
        }
        f.end(Terminator::Goto(join));
        f.at = join;
        f.wait(p);
        let text = if event == "await" {
            triggers("\"await\"")
        } else {
            ADMIN.to_owned()
        };
        let result = run(&f.finish(), &text.replace("\"throws\"", "\"async_throws\""));
        assert!(
            result
                .before(Point::Instr(InstrRef {
                    block: join,
                    index: 0
                }))
                .unwrap()
                .facts
                .is_empty()
        );
        assert_eq!(
            at_end(&result, join)
                .facts
                .contains_key(&requirement(&result)),
            survives,
            "{event}"
        );
    }
}

#[test]
fn must_reawait_does_not_reset_suspension_lifetime() {
    for expires in [true, false] {
        let text = if expires {
            triggers("\"await\"")
        } else {
            ADMIN.to_owned()
        };
        let (result, end) = straight(
            &text.replace("\"throws\"", "\"async_throws\""),
            |f, u, w| {
                let p = f.guard("admin", &[u, w]);
                f.wait(p);
                f.wait(p);
            },
        );
        let key = requirement(&result);
        assert!(
            result
                .before(Point::Instr(InstrRef {
                    block: end,
                    index: 2
                }))
                .unwrap()
                .facts
                .contains_key(&key)
        );
        assert_eq!(at_end(&result, end).facts.contains_key(&key), !expires);
    }
}

#[test]
fn must_unreachable_blocks_neither_prove_nor_weaken_a_join() {
    for term in [
        Terminator::Return(None),
        Terminator::Throw(Operand::This),
        Terminator::Unknown(UnsupportedReason::ControlFlow),
    ] {
        let (mut f, u, w) = basic();
        let c = f.b.param("cond");
        let stop = f.b.block();
        let active = f.b.block();
        let dead = f.b.block();
        let join = f.b.block();
        f.branch(c, stop, active);
        f.b.terminate(stop, term);
        f.at = active;
        f.guard("admin", &[u, w]);
        f.end(Terminator::Goto(join));
        f.at = dead;
        f.guard("admin", &[u, w]);
        f.call(
            import("./extra", "audit", &[]),
            SiteKind::Call,
            "audit",
            &[w],
        );
        f.end(Terminator::Goto(join));
        f.at = join;
        let result = run(&f.finish(), ADMIN);
        assert!(result.before(Point::Terminator(dead)).is_none());
        assert!(
            result
                .before(Point::Instr(InstrRef {
                    block: dead,
                    index: 1
                }))
                .is_none()
        );
        assert_eq!(result.effects, Mask::GUARD_CALL);
        assert!(
            at_end(&result, join)
                .facts
                .contains_key(&requirement(&result))
        );
    }
}

#[test]
fn must_back_edge_revisits_header_and_exit() {
    for target in ["resource", "parameter", "local"] {
        let (mut f, u, w) = basic();
        let c = f.b.param("cond");
        let local = object(&mut f, "local", false);
        let header = f.b.block();
        let body = f.b.block();
        let exit = f.b.block();
        f.guard("admin", &[u, w]);
        f.end(Terminator::Goto(header));
        f.at = header;
        f.branch(c, exit, body);
        f.at = body;
        let written = match target {
            "resource" => w,
            "parameter" => c,
            _ => local,
        };
        f.write(written, "name", u);
        f.end(Terminator::Goto(header));
        f.at = exit;
        let result = run(&f.finish(), ADMIN);
        for block in [header, exit] {
            assert_eq!(
                at_end(&result, block)
                    .facts
                    .contains_key(&requirement(&result)),
                target == "local",
                "{target}"
            );
        }
    }
}

#[test]
fn must_budget_charges_each_transfer_and_discards_partial_results() {
    let (mut f, u, w) = basic();
    f.guard("admin", &[u, w]);
    let next = f.b.block();
    f.end(Terminator::Goto(next));
    f.at = next;
    let f = f.finish();
    let policy = policy::parse(ADMIN).unwrap();
    let check = |max_transfers_per_fn| {
        analyze(
            &f,
            &policy,
            Budget {
                max_transfers_per_fn,
            },
        )
    };
    assert!(matches!(check(2), Err(UnknownCause::BudgetExceeded)));
    let result = check(3).unwrap();
    assert!(
        at_end(&result, next)
            .facts
            .contains_key(&requirement(&result))
    );
}

#[test]
fn must_budget_huge_function() {
    let (mut f, u, w) = basic();
    f.guard("admin", &[u, w]);
    for _ in 0..100_000 {
        f.push(Instr::Assign {
            dst: w,
            src: Local(w),
        });
    }
    let result = analyze(
        &f.finish(),
        &policy::parse(ADMIN).unwrap(),
        Budget::default(),
    );
    assert!(matches!(result, Err(UnknownCause::BudgetExceeded)));
}

#[test]
fn must_unsupported_arguments_clobber_inputs_and_generate_nothing() {
    for reason in [
        UnsupportedReason::SpreadArgument,
        UnsupportedReason::NamedArgument,
    ] {
        for input in ["resource", "parameter", "local"] {
            let reached = input != "local";
            let (result, end) = straight(ADMIN, |f, u, w| {
                let other = object(f, "other", reached);
                f.guard("admin", &[u, w]);
                let dst = f.b.temp();
                f.push(Instr::Unsupported {
                    dst: Some(dst),
                    reason,
                    operands: vec![Local(if input == "resource" { w } else { other })],
                });
            });
            let effects = result
                .values
                .instr(InstrRef {
                    block: end,
                    index: 1 + u32::from(!reached),
                })
                .unwrap();
            assert_eq!(
                effects.clobbered.contains(&result.values.param(1).unwrap()),
                reached,
                "{input}"
            );
            assert_eq!(
                at_end(&result, end)
                    .facts
                    .contains_key(&requirement(&result)),
                !reached,
                "{input}"
            );
            assert_eq!(result.values.coverage(), FunctionCoverage::Partial);
        }
        let (result, end) = straight(ADMIN, |f, u, w| {
            f.push(Instr::Unsupported {
                dst: None,
                reason,
                operands: vec![Local(u), Local(w)],
            });
        });
        assert!(at_end(&result, end).facts.is_empty());
    }
}

#[test]
fn must_fact_about_one_input_does_not_transfer_to_a_fresh_phi() {
    for same in [true, false] {
        let (mut f, u, w) = basic();
        let other = f.b.param("other");
        let c = f.b.param("c");
        let resource = f.b.local("resource");
        let a = f.b.block();
        let b = f.b.block();
        let join = f.b.block();
        f.guard("admin", &[u, w]);
        f.branch(c, a, b);
        for (block, src) in [(a, w), (b, if same { w } else { other })] {
            f.at = block;
            f.push(Instr::Assign {
                dst: resource,
                src: Local(src),
            });
            f.end(Terminator::Goto(join));
        }
        f.at = join;
        f.call(
            import("./db", "save", &[]),
            SiteKind::Sink,
            "save",
            &[resource],
        );
        let f = f.finish();
        let (at, args) = sink(&f);
        let result = run(&f, ADMIN);
        let vn = &result.values;
        let target = value_at(vn, at, &args[0]).unwrap();
        assert_eq!(target == vn.param(1).unwrap(), same);
        assert_eq!(vn.block(join).unwrap().phis.is_empty(), same);
        let facts = &result.before(at).unwrap().facts;
        assert!(facts.contains_key(&requirement(&result)));
        assert_eq!(
            facts.contains_key(&allowed(vn.param(0).unwrap(), target)),
            same
        );
    }
}

#[test]
fn must_block_insertion_order_preserves_labeled_facts_triggers_and_origins() {
    let build = |reverse| {
        let (mut f, u, w) = basic();
        let c = f.b.param("cond");
        let blocks = [f.b.block(), f.b.block(), f.b.block()];
        let [a, b, join] = if reverse {
            [blocks[2], blocks[0], blocks[1]]
        } else {
            blocks
        };
        f.branch(c, a, b);
        for (arm, name) in [(a, "requireServiceWrite"), (b, "requireWorkspaceAdmin")] {
            f.at = arm;
            let promise = f.guard(name, &[u, w]);
            f.wait(promise);
            f.end(Terminator::Goto(join));
        }
        f.at = join;
        let result = run(&f.finish(), CP01);
        let labeled = |arg: &veryn_verify::perm::Argument| match arg {
            Value(id) => result.values.label(*id).to_owned(),
            Const(action) => action.clone(),
        };
        [a, b, join].map(|block| {
            at_end(&result, block)
                .facts
                .iter()
                .map(|(fact, origins)| {
                    (
                        fact.predicate.clone(),
                        fact.args.iter().map(labeled).collect::<Vec<_>>(),
                        origins.clone(),
                    )
                })
                .collect::<BTreeSet<_>>()
        })
    };
    let forward = build(false);
    assert_eq!(forward.each_ref().map(BTreeSet::len), [2, 2, 1]);
    assert_eq!(forward, build(true));
}

// A6b. The synthetic descriptors are supplied explicitly, as are their
// 1-based source coordinates. All bound tests force the independent DM pass.
use veryn_core::evidence::{AssumptionId, CoverageStatus, EvidenceBody, EvidenceClass, Location};
use veryn_core::id::ContentDigest;
use veryn_core::task::{ResolvedClass, TaskState};
use veryn_verify::budget::Limits;
use veryn_verify::perm::compile::{self, Evaluation, Locations, Resource, Sink};

fn location(line: u32, column: u32) -> Location {
    Location::new(
        RepoPath::new("src/workspace.ts").unwrap(),
        line.try_into().unwrap(),
        column.try_into().unwrap(),
    )
}

fn coordinates(f: &FunctionIr) -> Locations {
    let mut map = Locations::new();
    let name = f.key().qualified_symbol();
    for block in f.block_ids() {
        let body = f.block(block).unwrap();
        let line = 100 + block.index() as u32 * 20;
        // The load that `loaded` puts first has lines of its own.
        let first = body.instrs().first();
        let load = match first {
            Some(Instr::Call { site, .. }) if site.callee_hint() == ROW_LOADER => 2,
            _ => 0,
        };
        let term = if name == "renameJoin" && block == f.entry() {
            location(7, 7)
        } else {
            location(line + 19, 3)
        };
        map.insert(Point::Terminator(block), term);
        for (index, instr) in body.instrs().iter().enumerate() {
            let hint = if let Instr::Call { site, .. } = instr {
                site.callee_hint()
            } else {
                ""
            };
            let loc = match (name, hint) {
                ("renameJoin", "requireServiceWrite") => location(8, 11),
                ("renameJoin", "requireWorkspaceAdmin") => location(10, 11),
                ("renameJoin", "saveWorkspace") => location(12, 9),
                ("renameWrongResource", "requireWorkspaceAdmin") => location(19, 9),
                ("renameWrongResource", "saveWorkspace") => location(20, 9),
                ("renameDynamic", "<dynamic>") => location(26, 9),
                ("renameDynamic", "saveWorkspace") => location(27, 9),
                _ if (index as u32) < load => location(90 + index as u32, 5),
                _ => location(line + index as u32 - load, 5),
            };
            map.insert(
                Point::Instr(InstrRef {
                    block,
                    index: index as u32,
                }),
                loc,
            );
        }
    }
    map
}

fn descriptor(f: &FunctionIr) -> Sink {
    let Point::Instr(at) = sink(f).0 else {
        unreachable!()
    };
    let Instr::Call { site, .. } = &f.blocks()[at.block.index()].instrs()[at.index as usize] else {
        unreachable!()
    };
    Sink {
        at,
        site: site.clone(),
        action: "update".into(),
        principal: policy::ParamRole {
            index: 0,
            fields: Vec::new(),
        },
        resource: Resource::Argument {
            index: 0,
            field: None,
        },
        opaque_sql: false,
    }
}

fn inputs() -> ContentDigest {
    ContentDigest::snapshot("synthetic")
}

fn evaluate(f: &FunctionIr, text: &str, sink: &Sink, limits: Limits) -> Evaluation {
    let p = policy::parse(text).unwrap();
    let result = compile::check_with_dm(f, &p, sink, &coordinates(f), inputs(), limits).unwrap();
    if let Some(dm) = &result.dm {
        assert!(dm.sink_states > 0);
        assert!(
            !result.must_proved || !dm.definitely_missing(),
            "{}",
            f.to_text()
        );
    }
    assert_eq!(result.task.id, result.task.obligation.id());
    assert_eq!(
        result.task.state,
        result.task.ledger.aggregate(&inputs()).state
    );
    assert_eq!(result.task.policy_version, *p.version());
    assert_eq!(result.task.ledger.evidence_log().count(), 1);
    assert_eq!(result.task.ledger.advisories().count(), 0);
    assert_eq!(body(&result).checker.to_string(), "perm-dataflow/0");
    assert_eq!(body(&result).inputs_digest, inputs());
    assert_eq!(body(&result).bounds, None);
    result
}

fn verdict(f: &FunctionIr, text: &str) -> Evaluation {
    evaluate(f, text, &descriptor(f), Limits::default())
}

fn body(result: &Evaluation) -> &EvidenceBody {
    result.task.ledger.evidence_log().next().unwrap().body()
}

#[track_caller]
fn proof(result: &Evaluation) {
    assert_eq!(
        result.task.state,
        TaskState::Resolved(ResolvedClass::EstablishedUnderModel)
    );
    assert_eq!(body(result).class, EvidenceClass::EstablishedUnderModel);
    assert!(result.must_proved);
    assert!(!result.dm.as_ref().unwrap().definitely_missing());
    let item = body(result);
    assert_eq!(item.coverage, CoverageStatus::Complete);
    assert_eq!(item.bounds, None);
    assert_eq!(
        item.assumptions,
        AssumptionId::GUARD_PROOF.iter().copied().collect()
    );
    assert!(!item.fact_origins.is_empty());
    assert!(item.path_witness.is_none());
}

/// Both passes find what they find for a proof, and only the last question takes the answer
/// away: something that is not known to be harmless stands between the check and the
/// statement, or the check was not one of a loaded row.
#[track_caller]
fn withheld(result: &Evaluation, cause: UnknownCause) {
    unknown(result, cause);
    assert!(result.must_proved);
    let dm = result.dm.as_ref().unwrap();
    assert!(!dm.definitely_missing());
    assert!(dm.taints.is_empty());
}

/// Before the check that counts, the user was given to a guard with a context. That guard is
/// an unknown call, so the check may be about a changed user.
#[track_caller]
fn proof_but_for_the_user(result: &Evaluation) {
    withheld(result, UnknownCause::ContextUnsupported);
}

#[track_caller]
fn candidate(result: &Evaluation) -> &[veryn_core::evidence::WitnessStep] {
    assert_eq!(
        result.task.state,
        TaskState::Resolved(ResolvedClass::StaticCandidate)
    );
    assert!(result.dm.as_ref().unwrap().definitely_missing());
    let steps = &body(result).path_witness.as_ref().unwrap().steps;
    assert!(!steps.is_empty());
    steps
}

#[track_caller]
fn unknown(result: &Evaluation, cause: UnknownCause) {
    assert_eq!(result.task.state, TaskState::Unknown(vec![cause]));
    assert_eq!(body(result).unknown_causes, BTreeSet::from([cause]));
    assert!(body(result).path_witness.is_none());
    assert!(body(result).fact_origins.is_empty());
}

#[test]
fn cp01_join_established() {
    let f = rename_join();
    let result = verdict(&f, CP01);
    proof(&result);
    assert_eq!(result.task.requirement.principal.as_deref(), Some("user#0"));
    assert_eq!(result.task.requirement.resource.as_deref(), Some("ws#0"));
    assert_eq!(
        body(&result)
            .fact_origins
            .iter()
            .map(|o| (
                o.at.clone(),
                o.site.callee_hint(),
                o.site.ordinal(),
                o.fact.as_str()
            ))
            .collect::<Vec<_>>(),
        [
            (
                location(8, 11),
                "requireServiceWrite",
                0,
                "ServiceWrite(user#0,ws#0)"
            ),
            (
                location(10, 11),
                "requireWorkspaceAdmin",
                0,
                "WorkspaceAdmin(user#0,ws#0)"
            ),
        ]
    );
    let regular = compile::check(
        &f,
        &policy::parse(CP01).unwrap(),
        &descriptor(&f),
        &coordinates(&f),
        inputs(),
        Limits::default(),
    )
    .unwrap();
    assert!(regular.dm.is_none());
    assert_eq!(regular.task, result.task);
}

#[test]
fn cp01_join_twin_static_candidate() {
    let result = verdict(&join_with_admin(false), CP01);
    let path = candidate(&result);
    assert_eq!(path.len(), 2);
    assert_eq!(path[0].at, location(7, 7));
    assert_eq!(path[0].note, "branch false");
    assert_eq!(path[1].at, location(12, 9));
    assert_eq!(path[1].note, "no derivation for ws#0");
}

#[test]
fn cp01_wrong_resource_static_candidate() {
    let result = verdict(&rename_wrong_resource(), CP01);
    let path = candidate(&result);
    assert_eq!(path.len(), 1);
    assert_eq!(path[0].at, location(20, 9));
    assert_eq!(path[0].note, "no derivation for other#0");
    let misses = &body(&result).near_misses;
    assert_eq!(misses.len(), 1);
    let miss = misses.first().unwrap();
    assert_eq!(miss.at, location(19, 9));
    assert_eq!(miss.covers, "ws#0");
    assert_eq!(miss.guard.callee_hint(), "requireWorkspaceAdmin");
    assert_eq!(miss.guard.ordinal(), 0);
}

#[test]
fn cp01_dynamic_unknown() {
    let f = rename_dynamic();
    assert_eq!(f.coverage(), FunctionCoverage::Partial);
    assert_eq!(f.unsupported()[0].reason, UnsupportedReason::ComputedCallee);
    let result = verdict(&f, CP01);
    unknown(&result, UnknownCause::DynamicCall);
    let taints = &result.dm.as_ref().unwrap().taints;
    assert_eq!(taints.len(), 1);
    let t = taints.first().unwrap();
    assert_eq!(t.at, location(26, 9));
    assert_eq!(t.site.as_ref().unwrap().callee_hint(), "<dynamic>");
    assert_eq!(t.reached, BTreeSet::from(["user#0".into(), "ws#0".into()]));
}

fn save_call(f: &mut Body, w: LocalId) {
    f.call(import("./db", "save", &[]), SiteKind::Sink, "save", &[w]);
}
fn program(build: impl FnOnce(&mut Body, LocalId, LocalId)) -> FunctionIr {
    let (mut f, u, w) = basic();
    build(&mut f, u, w);
    save_call(&mut f, w);
    f.finish()
}
fn loaded_program(build: impl FnOnce(&mut Body, LocalId, LocalId)) -> FunctionIr {
    let (mut f, u, w) = loaded();
    build(&mut f, u, w);
    save_call(&mut f, w);
    f.finish()
}
fn observe(f: &mut Body, name: &str, args: &[LocalId]) {
    f.call(import("./auth", name, &[]), SiteKind::Call, name, args);
}

#[test]
fn dm_alternate_branches_login_and_await_witnesses() {
    let text = format!(
        "{CP01}{LOGIN}\n[[predicate]]\nname=\"WorkspaceAdmin\"\ninvalidated_by=[\"await\",\"field_write\",\"alias_mutation\"]"
    );
    for mode in ["normal", "login", "suspend"] {
        let f = loaded_program(|f, u, w| {
            let c = f.b.param("viaService");
            let a = f.b.block();
            let b = f.b.block();
            let join = f.b.block();
            f.branch(c, a, b);
            f.at = a;
            let promise = f.guard("requireServiceWrite", &[u, w]);
            f.wait(promise);
            f.end(Terminator::Goto(join));
            f.at = b;
            if mode == "login" {
                f.guard("login", &[u]);
            } else {
                let p = f.guard("requireWorkspaceAdmin", &[u, w]);
                f.wait(p);
            }
            f.end(Terminator::Goto(join));
            f.at = join;
            if mode == "suspend" {
                f.wait(c);
            }
        });
        let result = verdict(&f, &text);
        if mode == "normal" {
            proof(&result);
            assert_eq!(body(&result).fact_origins.len(), 2);
        } else {
            let path = candidate(&result);
            assert_eq!(path[0].note, "branch false");
            assert_eq!(path[1].at, location(160, 5));
            assert_eq!(path[1].note.contains("await"), mode == "suspend");
        }
    }
}

#[test]
fn dm_login_reassignment_field_and_missing_guard_explanations() {
    let f = loaded_program(|f, u, _| {
        f.guard("login", &[u]);
    });
    assert_eq!(
        candidate(&verdict(&f, &format!("{ADMIN}{LOGIN}")))[0].note,
        "no derivation for ws#0"
    );
    let reassigned = loaded_program(|f, u, w| {
        f.guard("admin", &[u, w]);
        f.push(Instr::Alloc {
            dst: w,
            kind: AllocKind::Object,
        });
    });
    let result = verdict(&reassigned, ADMIN);
    let steps = candidate(&result);
    assert_eq!(steps[0].at, location(101, 5));
    assert_eq!(
        steps[0].note,
        "established on ws#0; sink resource is ws#1 (reassigned at 101:5)"
    );
    assert_eq!(body(&result).near_misses.first().unwrap().covers, "ws#0");
    let field = loaded_program(|f, u, w| {
        f.guard("admin", &[u, w]);
        let copy = f.b.local("copy");
        f.push(Instr::Assign {
            dst: copy,
            src: Local(w),
        });
        f.write(copy, "tenantId", u);
    });
    let result = verdict(&field, ADMIN);
    let steps = candidate(&result);
    assert_eq!(steps[0].at, location(102, 5));
    assert!(steps[0].note.contains("tenantId"));
    // The price: no write of a field of the row may stand between, whatever the policy says.
    let name = triggers("\"field_write:name\"");
    withheld(&verdict(&field, &name), UnknownCause::MayMutation);
    let unwritten = loaded_program(|f, u, w| {
        f.guard("admin", &[u, w]);
    });
    proof(&verdict(&unwritten, &name));
    candidate(&verdict(&field, &triggers("\"field_write:tenantId\"")));
}

#[test]
fn dm_opaque_escapes_and_non_guards_distinguish_possible_mutation() {
    let text = format!("{ADMIN}{CALLS}");
    for mode in [
        "no guard",
        "opaque",
        "change",
        "change empty",
        "pure",
        "pure first",
        "pure row first",
        "unrelated",
        "unrelated first",
        "other parameter",
        "escape",
        "again",
        "unsupported",
    ] {
        let f = loaded_program(|f, u, w| {
            let c = object(f, "other", mode == "other parameter");
            if mode == "escape" {
                let dst = f.b.temp();
                f.push(Instr::Alloc {
                    dst,
                    kind: AllocKind::Array(vec![Local(w)]),
                });
            }
            match mode {
                "pure first" => observe(f, "read", &[c]),
                "pure row first" => observe(f, "read", &[w]),
                "unrelated first" => observe(f, "audit", &[c]),
                _ => {}
            }
            if !matches!(mode, "no guard" | "change empty") {
                f.guard("admin", &[u, w]);
            }
            match mode {
                "change" | "change empty" => observe(f, "change", &[w]),
                "pure" => observe(f, "read", &[w]),
                "escape" | "unrelated" | "other parameter" => observe(f, "audit", &[c]),
                "unsupported" => f.push(Instr::Unsupported {
                    dst: None,
                    reason: UnsupportedReason::ComputedWrite,
                    operands: vec![Local(w)],
                }),
                "pure first" | "pure row first" | "unrelated first" => {}
                // Only the user, because a row that unknown code was given is none any more.
                "again" => observe(f, "audit", &[u]),
                _ => observe(f, "audit", &[u, w]),
            }
            if mode == "again" {
                f.guard("admin", &[u, w]);
            }
        });
        let result = verdict(&f, &text);
        match mode {
            "change empty" => {
                candidate(&result);
                assert!(result.dm.unwrap().taints.is_empty());
            }
            "change" => unknown(&result, UnknownCause::MayMutation),
            // The price: no call at all may stand between the check and the statement.
            // Neither may the row be given to a declared call before the check.
            "pure" | "pure row first" | "unrelated" => {
                withheld(&result, UnknownCause::MayMutation);
            }
            "pure first" | "unrelated first" => {
                proof(&result);
                assert!(result.dm.unwrap().taints.is_empty());
            }
            // The unknown call before the second check was given the user. The twin
            // is in `dm_result_is_kept_when_a_check_of_a_changed_object_takes_the_proof_away`.
            "again" => proof_but_for_the_user(&result),
            "unsupported" => unknown(&result, UnknownCause::UnsupportedConstruct),
            _ => unknown(&result, UnknownCause::OpaqueCall),
        }
    }
    let f = loaded_program(|f, u, w| {
        f.guard("admin", &[u, w]);
        observe(f, "change", &[w]);
    });
    // The price again: the policy says that such a call does not end the permission.
    withheld(
        &verdict(&f, &format!("{}{CALLS}", triggers("\"field_write\""))),
        UnknownCause::MayMutation,
    );
}

#[test]
fn dm_unguarded_path_beats_taint_and_causes_are_sorted_unique() {
    for both in [true, false] {
        let f = program(|f, _, w| {
            let c = f.b.param("c");
            let a = f.b.block();
            let b = f.b.block();
            let join = f.b.block();
            f.branch(c, a, b);
            f.at = a;
            observe(f, "audit", &[w]);
            observe(f, "second", &[w]);
            f.end(Terminator::Goto(join));
            f.at = b;
            if both {
                f.call(Callee::Dynamic(Local(c)), SiteKind::Call, "dynamic", &[w]);
            }
            f.end(Terminator::Goto(join));
            f.at = join;
        });
        let result = evaluate(
            &f,
            ADMIN,
            &descriptor(&f),
            Limits {
                max_dm_states: if both { 1 } else { 2 },
                ..Limits::default()
            },
        );
        if both {
            assert_eq!(
                result.task.state,
                TaskState::Unknown(vec![UnknownCause::DynamicCall, UnknownCause::OpaqueCall])
            );
            let dm = result.dm.unwrap();
            assert_eq!(dm.max_states, 1);
            assert_eq!(dm.taints.len(), 3);
        } else {
            assert_eq!(candidate(&result)[0].note, "branch false");
        }
    }
}

#[test]
fn dm_partial_function_can_prove_and_unknown_terminators_override_every_sink() {
    for (caller, first) in [(false, true), (false, false), (true, false)] {
        let f = loaded_program(|f, u, w| {
            let other = object(f, "other", caller);
            if !first {
                f.guard("admin", &[u, w]);
            }
            f.push(Instr::Unsupported {
                dst: None,
                reason: UnsupportedReason::Expression,
                operands: vec![Local(other)],
            });
            if first {
                f.guard("admin", &[u, w]);
            }
        });
        assert_eq!(f.coverage(), FunctionCoverage::Partial);
        let result = verdict(&f, ADMIN);
        if caller {
            unknown(&result, UnknownCause::UnsupportedConstruct);
        } else if first {
            proof(&result);
        } else {
            // The price: an expression that is not modelled stands between.
            withheld(&result, UnknownCause::MayMutation);
        }
    }

    for reason in [
        UnsupportedReason::ControlFlow,
        UnsupportedReason::DynamicCode,
    ] {
        let (mut f, u, w) = loaded();
        f.guard("admin", &[u, w]);
        save_call(&mut f, w);
        let first = f.at;
        f.end(Terminator::Unknown(reason));
        f.at = f.b.block();
        let dead = f.at;
        save_call(&mut f, w);
        let f = f.finish();
        let mut desc = descriptor(&f);
        assert_eq!(desc.at.block, first);
        unknown(&verdict(&f, ADMIN), reason.unknown_cause());
        desc.at = InstrRef {
            block: dead,
            index: 0,
        };
        desc.site = SiteKey::new(f.key().clone(), SiteKind::Sink, "save", 1);
        unknown(
            &evaluate(&f, ADMIN, &desc, Limits::default()),
            reason.unknown_cause(),
        );
    }
    for term in [Terminator::Return(None), Terminator::Throw(Operand::This)] {
        let (mut f, _, w) = loaded();
        f.end(term);
        f.at = f.b.block();
        save_call(&mut f, w);
        unknown(
            &verdict(&f.finish(), ADMIN),
            UnknownCause::UnsupportedConstruct,
        );
    }
}

#[test]
fn dm_defining_point_drops_stale_origins_and_loop_witness_is_rooted() {
    for mode in ["fresh", "phi", "copy"] {
        let (mut f, u, w) = basic();
        let c = f.b.param("c");
        let other = f.b.param("other");
        observe(&mut f, "opaque", &[u]);
        let header = f.b.block();
        let back = f.b.block();
        let exit = f.b.block();
        f.end(Terminator::Goto(header));
        f.at = header;
        if mode == "fresh" {
            f.push(Instr::Alloc {
                dst: w,
                kind: AllocKind::Object,
            });
        }
        f.branch(c, exit, back);
        f.at = back;
        f.guard("admin", &[u, w]);
        if mode != "fresh" {
            f.push(Instr::Assign {
                dst: w,
                src: Local(if mode == "phi" { other } else { w }),
            });
        }
        f.end(Terminator::Goto(header));
        f.at = exit;
        save_call(&mut f, w);
        let f = f.finish();
        let result = verdict(&f, ADMIN);
        if mode == "copy" {
            unknown(&result, UnknownCause::OpaqueCall);
        } else {
            let steps = candidate(&result);
            let branches: Vec<_> = steps
                .iter()
                .filter(|step| step.note.starts_with("branch"))
                .map(|step| step.note.as_str())
                .collect();
            assert_eq!(branches, ["branch false", "branch true"]);
            assert_eq!(steps[0].at, location(139, 3));
            assert_eq!(result.dm.as_ref().unwrap().max_states, 2);
        }
    }
}

#[test]
fn dm_budgets_limit_semantic_states_and_count_transfers() {
    let f = join_with_admin(false);
    for cap in [0, 1, 2] {
        let result = evaluate(
            &f,
            CP01,
            &descriptor(&f),
            Limits {
                max_dm_states: cap,
                ..Limits::default()
            },
        );
        if cap == 2 {
            candidate(&result);
            assert_eq!(result.dm.unwrap().max_states, 2);
        } else {
            unknown(&result, UnknownCause::BudgetExceeded);
            assert!(result.dm.is_none());
        }
    }
    let simple = program(|_, _, _| {});
    for max in [1, 2] {
        let result = evaluate(
            &simple,
            ADMIN,
            &descriptor(&simple),
            Limits {
                transfers: Budget {
                    max_transfers_per_fn: max,
                },
                ..Limits::default()
            },
        );
        if max == 1 {
            unknown(&result, UnknownCause::BudgetExceeded);
        } else {
            candidate(&result);
        }
    }
    assert_eq!(Limits::default().max_dm_states, 64);
}

#[test]
fn dm_join_approximation_requires_all_paths_to_retain_a_derivation() {
    let text = format!(
        r#"{}
[[guard]]
callee = {{ import = "./auth", name = "short" }}
kind = "throws"
establishes = {{ pred = "Short", args = ["arg:0","arg:1"] }}
[[predicate]]
name = "Short"
invalidated_by = ["await"]
[[implies]]
from = "Short(x,y)"
to = "Allowed(x,'update',y)"
"#,
        triggers("\"field_write\"")
    );
    for mode in ["both", "one", "no suspension"] {
        let f = loaded_program(|f, u, w| {
            let c = f.b.param("c");
            let a = f.b.block();
            let b = f.b.block();
            let join = f.b.block();
            f.branch(c, a, b);
            f.at = a;
            f.guard("short", &[u, w]);
            if mode != "one" {
                f.guard("admin", &[u, w]);
            }
            f.end(Terminator::Goto(join));
            f.at = b;
            f.guard("admin", &[u, w]);
            f.end(Terminator::Goto(join));
            f.at = join;
            if mode != "no suspension" {
                f.wait(c);
            }
        });
        let result = verdict(&f, &text);
        match mode {
            "both" => {
                unknown(&result, UnknownCause::JoinApproximation);
                let dm = result.dm.unwrap();
                assert!(!dm.definitely_missing());
                assert!(dm.taints.is_empty());
                assert_eq!(dm.sink_states, 2);
            }
            "one" => {
                assert_eq!(candidate(&result)[0].note, "branch true");
            }
            _ => proof(&result),
        }
    }
}

#[test]
fn dm_context_relevance_and_precedence_after_joins_and_delayed_calls() {
    let text = format!(
        r#"{ADMIN}
[[guard]]
callee = {{ import = "./auth", name = "conditional" }}
kind = "returns_bool"
establishes = {{ pred = "Admin", args = ["arg:0","arg:1"] }}
context = ["region"]
"#
    );
    for (relevant, caller) in [(true, true), (false, true), (false, false)] {
        let f = loaded_program(|f, u, w| {
            let c = f.b.param("c");
            let other = object(f, "other", caller);
            let a = f.b.block();
            let b = f.b.block();
            let join = f.b.block();
            let ok = f.b.local("ok");
            f.branch(c, a, b);
            f.at = a;
            let test = f.guard("conditional", &[u, if relevant { w } else { other }]);
            f.push(Instr::Assign {
                dst: ok,
                src: Local(test),
            });
            f.end(Terminator::Goto(join));
            f.at = b;
            f.push(Instr::Assign {
                dst: ok,
                src: Local(c),
            });
            f.end(Terminator::Goto(join));
            f.at = join;
            let yes = f.b.block();
            let no = f.b.block();
            f.branch(ok, yes, no);
            f.b.terminate(no, Terminator::Throw(Local(c)));
            f.at = yes;
            f.guard("admin", &[u, w]);
        });
        let result = verdict(&f, &text);
        assert!(result.must_proved);
        if relevant {
            unknown(&result, UnknownCause::ContextUnsupported);
        } else {
            // The admin check follows the conditional call, which was given the user.
            proof_but_for_the_user(&result);
        }
    }
    let conditional = format!(
        "{ADMIN}{}",
        CALLS.replace("pure = true", "pure = true\ncontext = [\"region\"]")
    );
    for (relevant, caller, first) in [
        (true, true, false),
        (false, true, false),
        (false, false, false),
        (false, false, true),
    ] {
        let f = loaded_program(|f, u, w| {
            let other = object(f, "other", caller);
            if first {
                observe(f, "read", &[other]);
            }
            f.guard("admin", &[u, w]);
            if !first {
                observe(f, "read", &[if relevant { w } else { other }]);
            }
        });
        let result = verdict(&f, &conditional);
        if relevant || caller {
            unknown(&result, UnknownCause::ContextUnsupported);
        } else if first {
            proof(&result);
        } else {
            withheld(&result, UnknownCause::MayMutation);
        }
    }
    let f = loaded_program(|f, u, w| {
        f.guard("admin", &[u, w]);
    });
    for extra in [
        "context=[\"tenant\"]",
        "[[predicate]]\nname=\"Allowed\"\ninvalidated_by=[]\ncontext=[\"tenant\"]",
        "[[entrypoint]]\nmatch={file=\"src/workspace.ts\",export=\"example\"}\nprincipal=\"param:0\"\ncontext=[\"tenant\"]",
    ] {
        unknown(
            &verdict(&f, &format!("{ADMIN}\n{extra}")),
            UnknownCause::ContextUnsupported,
        );
    }
}

#[test]
fn dm_unbound_roles_are_specific_to_the_requirement() {
    let f = program(|f, u, w| {
        f.guard("admin", &[u, w]);
    });
    for role in ["arg:2", "arg:1.owner"] {
        let text = ADMIN.replace("arg:1", role);
        unknown(&verdict(&f, &text), UnknownCause::UnboundResource);
        candidate(&verdict(&f, &text.replace("update", "delete")));
        candidate(&verdict(&f, &text.replace("arg:0", "arg:1")));
    }
    let mut sink = descriptor(&f);
    for role in [
        Resource::Argument {
            index: 1,
            field: None,
        },
        Resource::Argument {
            index: 0,
            field: Some("unknown".into()),
        },
    ] {
        sink.resource = role;
        unknown(
            &evaluate(&f, ADMIN, &sink, Limits::default()),
            UnknownCause::UnboundResource,
        );
    }
    let (mut f, _, w) = basic();
    f.push(Instr::Unsupported {
        dst: None,
        reason: UnsupportedReason::SpreadArgument,
        operands: vec![Local(w)],
    });
    let f = f.finish();
    sink.at = InstrRef {
        block: f.entry(),
        index: 0,
    };
    sink.resource = Resource::Argument {
        index: 0,
        field: None,
    };
    unknown(
        &evaluate(&f, ADMIN, &sink, Limits::default()),
        UnknownCause::UnboundResource,
    );
}

#[test]
fn dm_direct_live_equality_in_either_direction_without_transitive_closure() {
    let text = format!(
        r#"{ADMIN}
[[guard]]
callee = {{ import = "./auth", name = "equal" }}
kind = "throws"
establishes = {{ pred = "Equal", args = ["arg:0","arg:1"] }}
"#
    );
    for mode in [
        "forward",
        "backward",
        "transitive",
        "killed",
        "killed, other parameter",
        "wrong action",
        "wrong principal",
    ] {
        let f = {
            let (mut body, u, w) = loaded();
            let f = &mut body;
            let key = f.b.param("otherId");
            let other = if mode == "killed, other parameter" {
                key
            } else {
                f.row("other", key)
            };
            // A write to a local row leaves the principal and the other row alone.
            let w = match mode {
                "killed" => object(f, "row", false),
                "killed, other parameter" => f.b.param("row"),
                _ => w,
            };
            let middle = f.b.param("middle");
            f.guard(
                "admin",
                &[if mode == "wrong principal" { middle } else { u }, other],
            );
            match mode {
                "backward" => {
                    f.guard("equal", &[other, w]);
                }
                "transitive" => {
                    f.guard("equal", &[w, middle]);
                    f.guard("equal", &[middle, other]);
                }
                _ => {
                    f.guard("equal", &[w, other]);
                }
            }
            if mode.starts_with("killed") {
                f.write(w, "key", middle);
            }
            save_call(f, w);
            body.finish()
        };
        let mut desc = descriptor(&f);
        if mode == "wrong action" {
            desc.action = "delete".into();
        }
        let result = evaluate(&f, &text, &desc, Limits::default());
        match mode {
            "forward" | "backward" => {
                // The price: only a load can make two values equal for a proof. The proof
                // is in `only_fulfilled_rows_supply_direct_key_equalities`.
                withheld(&result, UnknownCause::MayMutation);
            }
            _ => {
                // A write to a parameter may reach the principal and the other row, whose
                // permission is then lost too, so no near miss is left. The verdict stays the same.
                candidate(&result);
                assert_eq!(
                    body(&result).near_misses.len(),
                    usize::from(matches!(mode, "transitive" | "killed"))
                );
            }
        }
    }
}

#[test]
fn dm_projection_principal_resource_and_sql_key_base() {
    // The table of a sink names the key column of the row.
    let admin = format!("{ADMIN}{CALLS}");
    let text = admin.replace("arg:0", "arg:0.user");
    for (changed, field) in [(true, false), (false, false), (true, true), (false, true)] {
        let f = loaded_program(|f, u, w| {
            let dst = f.b.temp();
            f.push(Instr::FieldRead {
                dst,
                obj: Local(w),
                field: Field::new("id"),
            });
            f.guard("admin", &[u, w]);
            if changed {
                f.write(w, "id", u);
            }
        });
        let mut desc = descriptor(&f);
        if field {
            desc.principal.fields = vec!["user".into()];
        }
        desc.resource = Resource::Argument {
            index: 0,
            field: Some("id".into()),
        };
        let result = evaluate(
            &f,
            if field { &text } else { &admin },
            &desc,
            Limits::default(),
        );
        if field {
            // The price: an argument that is bound by a field counts as unbound.
            assert!(!result.must_proved);
        }
        if field && !changed {
            unknown(&result, UnknownCause::GuardActionMismatch);
        } else if changed {
            unknown(&result, UnknownCause::UnboundResource);
        } else {
            proof(&result);
            assert_eq!(result.task.requirement.principal.as_deref(), Some("user#0"));
            assert_eq!(
                result.task.requirement.candidates,
                BTreeSet::from(["ws#0".into(), "ws#0.id@0".into(), "wsId#0".into()])
            );
            assert_eq!(
                result.task.obligation.stable_requirement.resource_binding,
                "arg-role:arg:0.id"
            );
        }
    }

    let (mut f, u, w) = loaded();
    let dst = f.b.temp();
    f.guard("admin", &[u, w]);
    f.push(Instr::FieldRead {
        dst,
        obj: Local(w),
        field: Field::new("id"),
    });
    save_call(&mut f, dst);
    let f = f.finish();
    let mut desc = descriptor(&f);
    let mut ids = BTreeSet::new();
    for (name, placeholder) in [("id", 2), ("id", 3), ("other", 2)] {
        desc.resource = Resource::SqlKey {
            alternate: false,
            index: 0,
            table: "workspaces".into(),
            column: name.into(),
            placeholder,
        };
        let result = evaluate(&f, &admin, &desc, Limits::default());
        assert!(ids.insert(result.task.id));
        if name == "id" {
            proof(&result);
        } else {
            candidate(&result);
        }
        if name == "id" && placeholder == 2 {
            assert_eq!(
                result.task.obligation.stable_requirement.resource_binding,
                "sql-key:workspaces.id<-$2"
            );
        }
    }
}

#[test]
fn dm_identity_excludes_renumbering_policy_and_snapshot() {
    let mut ids = BTreeSet::new();
    let mut versions = BTreeSet::new();
    let mut evidence = BTreeSet::new();
    let mut resources = BTreeSet::new();
    for unrelated in [true, false] {
        let f = loaded_program(|f, u, w| {
            let id = f.b.param("freshId");
            if unrelated {
                f.reload(w, id);
            }
            f.reload(w, id);
            f.guard("admin", &[u, w]);
        });
        for text in [ADMIN.to_owned(), format!("{ADMIN}{LOGIN}")] {
            let result = verdict(&f, &text);
            proof(&result);
            let task = &result.task;
            ids.insert(task.id);
            evidence.insert(task.ledger.evidence_log().next().unwrap().id());
            versions.insert(task.policy_version);
            resources.insert(task.requirement.resource.clone().unwrap());
            let desc = descriptor(&f);
            let mut moved = coordinates(&f);
            moved.insert(Point::Instr(desc.at), location(300, 1));
            let moved = compile::check(
                &f,
                &policy::parse(&text).unwrap(),
                &desc,
                &moved,
                ContentDigest::snapshot("changed"),
                Limits::default(),
            )
            .unwrap();
            assert_eq!(moved.task.id, task.id);
            assert_ne!(
                moved.task.ledger.evidence_log().next().unwrap().id(),
                task.ledger.evidence_log().next().unwrap().id()
            );
        }
    }
    assert_eq!(ids.len(), 1);
    assert_eq!(versions.len(), 2);
    assert_eq!(evidence.len(), 2);
    assert_eq!(resources, BTreeSet::from(["ws#1".into(), "ws#2".into()]));
}

#[test]
fn dm_all_current_near_misses_keep_every_guard_origin() {
    let f = program(|f, u, _| {
        let other = f.b.param("other");
        let third = f.b.param("third");
        f.guard("admin", &[u, other]);
        f.guard("admin", &[u, third]);
        f.guard("admin", &[u, other]);
        f.guard("admin", &[other, third]);
    });
    let result = verdict(&f, ADMIN);
    candidate(&result);
    let misses: Vec<_> = body(&result)
        .near_misses
        .iter()
        .map(|m| (m.covers.as_str(), m.guard.ordinal()))
        .collect();
    assert_eq!(misses, [("other#0", 0), ("third#0", 1), ("other#0", 2)]);
}

#[test]
fn dm_delayed_boolean_edges_repeated_await_and_short_circuit() {
    for kind in ["returns_bool", "async_returns_bool"] {
        let text = triggers("\"field_write\",\"await\",\"alias_mutation\"").replace("throws", kind);
        for mode in [
            "truthy", "false", "parallel", "write", "await", "short", "opaque",
        ] {
            let f = loaded_program(|f, u, w| {
                let c = f.b.param("cond");
                let p = f.guard("admin", &[u, w]);
                let ok = if kind == "returns_bool" { p } else { f.wait(p) };
                let copy = f.b.local("copy");
                f.push(Instr::Assign {
                    dst: copy,
                    src: Local(ok),
                });
                match mode {
                    "write" => f.write(w, "name", u),
                    "await" => {
                        f.wait(c);
                    }
                    "opaque" => observe(f, "unknown", &[w]),
                    _ => {}
                }
                let yes = f.b.block();
                let no = f.b.block();
                if mode == "false" {
                    f.branch(copy, no, yes);
                } else if mode == "parallel" {
                    f.branch(copy, yes, yes);
                } else if mode == "short" {
                    let second = f.b.block();
                    f.branch(copy, yes, second);
                    f.at = second;
                    let q = f.guard("admin", &[u, w]);
                    let test = if kind == "returns_bool" { q } else { f.wait(q) };
                    f.branch(test, yes, no);
                } else {
                    f.branch(copy, yes, no);
                }
                f.b.terminate(no, Terminator::Throw(Local(c)));
                f.at = yes;
            });
            let result = verdict(&f, &text);
            match mode {
                "truthy" => proof(&result),
                // The price: behind the merge, each way would need its own check.
                "short" => withheld(&result, UnknownCause::MayMutation),
                "opaque" => unknown(&result, UnknownCause::OpaqueCall),
                "parallel" | "false" => assert_eq!(candidate(&result)[0].note, "branch false"),
                _ => {
                    candidate(&result);
                }
            }
        }
    }
    for mode in [
        "once",
        "twice",
        "later",
        "write",
        "missing",
        "conditional",
        "wrong promise",
    ] {
        let text = if mode == "later" {
            triggers("\"await\"")
        } else {
            ADMIN.to_owned()
        };
        let f = loaded_program(|f, u, w| {
            let p = f.guard("admin", &[u, w]);
            if mode == "conditional" {
                let c = f.b.param("c");
                let a = f.b.block();
                let join = f.b.block();
                f.branch(c, a, join);
                f.at = a;
                f.wait(p);
                f.end(Terminator::Goto(join));
                f.at = join;
            }
            if matches!(mode, "twice" | "later" | "write") {
                f.wait(p);
            }
            if mode == "write" {
                f.write(w, "name", u);
            }
            if mode != "missing" {
                f.wait(if mode == "wrong promise" { w } else { p });
            }
        });
        let result = verdict(&f, &text.replace("throws", "async_throws"));
        if matches!(mode, "once" | "twice") {
            proof(&result);
        } else if mode == "conditional" {
            withheld(&result, UnknownCause::MayMutation);
        } else {
            candidate(&result);
        }
    }
}

#[test]
fn dm_pending_possible_mutation_matters_only_on_use() {
    for kind in ["returns_bool", "async_returns_bool", "async_throws"] {
        let text = format!("{}{CALLS}", ADMIN.replace("throws", kind));
        for mode in ["used", "unused", "pure", "pure first", "definite"] {
            let f = loaded_program(|f, u, w| {
                if mode == "pure first" {
                    let other = object(f, "other", false);
                    observe(f, "read", &[other]);
                }
                let p = f.guard("admin", &[u, w]);
                match mode {
                    "pure first" => {}
                    "pure" => observe(f, "read", &[w]),
                    _ => observe(f, "change", &[w]),
                }
                if mode == "definite" {
                    f.write(w, "name", u);
                }
                if mode == "unused" {
                    return;
                }
                let result = if kind.starts_with("async") {
                    f.wait(p)
                } else {
                    p
                };
                if kind.ends_with("bool") {
                    let yes = f.b.block();
                    let no = f.b.block();
                    f.branch(result, yes, no);
                    f.b.terminate(no, Terminator::Throw(Local(w)));
                    f.at = yes;
                }
            });
            let result = verdict(&f, &text);
            match mode {
                "used" => unknown(&result, UnknownCause::MayMutation),
                "pure" => withheld(&result, UnknownCause::MayMutation),
                "pure first" => proof(&result),
                _ => {
                    candidate(&result);
                    assert!(result.dm.unwrap().taints.is_empty());
                }
            }
        }
    }
}

#[test]
fn dm_checked_return_repeated_binding_and_principal_reassignment() {
    let checked = ADMIN
        .replace("throws", "returns_checked")
        .replace("arg:1", "ret");
    for (use_result, unbound) in [(true, true), (true, false), (false, true), (false, false)] {
        let f = loaded_program(|f, u, w| {
            let given: &[_] = if unbound { &[u, w] } else { &[u] };
            let result = f.guard("admin", given);
            if use_result {
                f.push(Instr::Assign {
                    dst: w,
                    src: Local(result),
                });
            }
        });
        let result = verdict(&f, &checked);
        if use_result && !unbound {
            // The price: what a guard returns is not known to be the loaded row.
            withheld(&result, UnknownCause::UnboundResource);
        } else if use_result {
            // The price: the row is an argument that the policy does not bind.
            assert!(!result.must_proved);
            unknown(&result, UnknownCause::GuardActionMismatch);
            assert!(!result.dm.unwrap().definitely_missing());
        } else {
            candidate(&result);
        }
    }
    let text = ADMIN
        .replace("Admin(p,r)", "Admin(p,p)")
        .replace("'update',r", "'update',p");
    for same in [true, false] {
        let f = loaded_program(|f, u, w| {
            f.guard("admin", &[u, if same { u } else { w }]);
            f.push(Instr::Assign {
                dst: w,
                src: Local(u),
            });
        });
        let result = verdict(&f, &text);
        if same {
            // The price: the object is the user, which the caller passed, and no loaded row.
            withheld(&result, UnknownCause::UnboundResource);
        } else {
            candidate(&result);
        }
    }
    let f = loaded_program(|f, u, w| {
        let other = f.b.param("other");
        f.push(Instr::Assign {
            dst: u,
            src: Local(other),
        });
        f.guard("admin", &[u, w]);
    });
    let result = verdict(&f, ADMIN);
    assert_eq!(result.task.requirement.principal.as_deref(), Some("user#0"));
    candidate(&result);
    assert!(body(&result).near_misses.is_empty());
}

#[test]
fn dm_unused_context_guard_cannot_override_an_independent_proof() {
    for kind in ["returns_bool", "async_throws", "async_returns_bool"] {
        let text = format!(
            r#"{ADMIN}
[[guard]]
callee={{import="./auth",name="conditional"}}
kind="{kind}"
establishes={{pred="Admin",args=["arg:0","arg:1"]}}
context=["region"]
"#
        );
        for used in [true, false] {
            let f = loaded_program(|f, u, w| {
                let p = f.guard("conditional", &[u, w]);
                if used {
                    let result = if kind.starts_with("async") {
                        f.wait(p)
                    } else {
                        p
                    };
                    if kind.ends_with("bool") {
                        let yes = f.b.block();
                        let no = f.b.block();
                        f.branch(result, yes, no);
                        f.b.terminate(no, Terminator::Throw(Local(w)));
                        f.at = yes;
                    }
                }
                f.guard("admin", &[u, w]);
            });
            let result = verdict(&f, &text);
            if used {
                unknown(&result, UnknownCause::ContextUnsupported);
            } else {
                proof_but_for_the_user(&result);
            }
        }
    }
}

/// A check of an object that may have been changed before it makes no proof. The answer
/// still has the result of the search for an unchecked path, and it reports none.
#[test]
fn dm_result_is_kept_when_a_check_of_a_changed_object_takes_the_proof_away() {
    type Change<'a> = &'a dyn Fn(&mut Body, LocalId, LocalId);
    let changed: [(&str, Change<'_>); 3] = [
        ("resource given", &|f, _, w| observe(f, "touch", &[w])),
        ("user given", &|f, u, _| observe(f, "touch", &[u])),
        ("resource written", &|f, u, w| f.write(w, "name", u)),
    ];
    for (name, change) in changed {
        let before = loaded_program(|f, u, w| {
            change(f, u, w);
            f.guard("admin", &[u, w]);
        });
        let result = checked(&before, ADMIN, &descriptor(&before));
        // A row that was given away or written is no loaded row any more.
        let cause = if name == "user given" {
            UnknownCause::ContextUnsupported
        } else {
            UnknownCause::UnboundResource
        };
        unknown(&result, cause);
        let dm = result.dm.as_ref().expect(name);
        assert!(result.must_proved && !dm.definitely_missing(), "{name}");
        assert!(dm.taints.is_empty(), "{name}");
        // The same change after the write takes nothing away.
        let after = {
            let (mut f, u, w) = loaded();
            f.guard("admin", &[u, w]);
            save_call(&mut f, w);
            change(&mut f, u, w);
            f.finish()
        };
        proof(&checked(&after, ADMIN, &descriptor(&after)));
    }
}

#[test]
fn dm_policy_exemptions_and_phi_writes_have_verdict_twins() {
    let text = format!("{ADMIN}{CALLS}{LOGIN}");
    let f = loaded_program(|f, u, w| {
        let other = object(f, "other", false);
        f.guard("login", &[u]);
        observe(f, "read", &[other]);
        f.guard("admin", &[u, w]);
    });
    proof(&verdict(&f, &text));
    let f = loaded_program(|f, u, w| {
        f.guard("admin", &[u, w]);
        f.guard("login", &[u]);
        f.call(
            import("./db", "db", &["load"]),
            SiteKind::Loader,
            "db.load",
            &[w],
        );
        f.call(
            import("./db", "db", &["save"]),
            SiteKind::Call,
            "db.save",
            &[u, w],
        );
        observe(f, "read", &[w]);
    });
    // The price: these calls end no permission, but none may stand between.
    withheld(&verdict(&f, &text), UnknownCause::MayMutation);
    unknown(
        &verdict(&f, &format!("{ADMIN}{LOGIN}")),
        UnknownCause::OpaqueCall,
    );
    for target in ["phi", "parameter", "local", "local first"] {
        let f = loaded_program(|f, u, w| {
            let c = f.b.param("cond");
            let other = f.b.param("other");
            let local = object(f, "local", false);
            let x = f.b.local("x");
            if target == "local first" {
                f.write(local, "tenantId", u);
            }
            f.guard("admin", &[u, w]);
            let a = f.b.block();
            let b = f.b.block();
            let join = f.b.block();
            f.branch(c, a, b);
            for (arm, src) in [(a, w), (b, other)] {
                f.at = arm;
                f.push(Instr::Assign {
                    dst: x,
                    src: Local(src),
                });
                f.end(Terminator::Goto(join));
            }
            f.at = join;
            let written = match target {
                "phi" => x,
                "parameter" => other,
                _ => local,
            };
            if target != "local first" {
                f.write(written, "tenantId", u);
            }
        });
        let result = verdict(&f, ADMIN);
        match target {
            "phi" => assert!(candidate(&result)[1].note.contains("tenantId")),
            "parameter" => unknown(&result, UnknownCause::UnsupportedConstruct),
            // The price: no write of a named object may stand between.
            "local" => withheld(&result, UnknownCause::MayMutation),
            _ => proof(&result),
        }
    }
}

// Paired checks for the ordinary entry point and the independent DM pass.
fn checked(f: &FunctionIr, text: &str, sink: &Sink) -> Evaluation {
    let result = evaluate(f, text, sink, Limits::default());
    let regular = compile::check(
        f,
        &policy::parse(text).unwrap(),
        sink,
        &coordinates(f),
        inputs(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(result.task, regular.task, "{}", f.to_text());
    assert_eq!(result.must_proved, regular.must_proved);
    result
}

#[test]
fn dm_sql_key_requires_the_current_projection() {
    for mode in [
        "unchanged",
        "other field",
        "overwritten",
        "reread",
        "clobbered",
        "equal",
    ] {
        let (mut f, u, w) = loaded();
        let other = f.b.param("other");
        let read = |f: &mut Body| {
            let dst = f.b.temp();
            f.push(Instr::FieldRead {
                dst,
                obj: Local(w),
                field: Field::new("id"),
            });
            dst
        };
        let old = read(&mut f);
        match mode {
            "other field" => f.write(w, "name", other),
            "overwritten" | "reread" | "equal" => f.write(w, "id", other),
            "clobbered" => observe(&mut f, "change", &[w]),
            _ => {}
        }
        let current = if mode == "reread" { read(&mut f) } else { old };
        if mode == "equal" {
            f.guard("equal", &[old, other]);
            f.guard("admin", &[u, other]);
        } else {
            f.guard("admin", &[u, w]);
        }
        save_call(&mut f, current);
        let f = f.finish();
        let mut sink = descriptor(&f);
        sink.resource = Resource::SqlKey {
            alternate: false,
            index: 0,
            table: "workspaces".into(),
            column: "id".into(),
            placeholder: 1,
        };
        let result = checked(&f, &format!("{ADMIN}{CALLS}{EQUAL}"), &sink);
        let req = &result.task.requirement;
        // The price: these three write a field of the object before the check, so the check may
        // be about a changed object. Both passes still find what they find for the proof, and such an
        // answer names no resource.
        if matches!(mode, "other field" | "reread" | "equal") {
            let cause = if mode == "reread" {
                UnknownCause::UnboundResource
            } else {
                UnknownCause::MayMutation
            };
            assert_eq!(result.task.state, TaskState::Unknown(vec![cause]), "{mode}");
            assert!(result.must_proved, "{mode}");
            assert!(req.resource.is_none(), "{mode}");
            continue;
        }
        assert!(req.candidates.contains(req.resource.as_ref().unwrap()));
        assert_eq!(
            req.candidates.contains("ws#0"),
            mode == "unchanged",
            "{mode}"
        );
        match mode {
            "overwritten" | "clobbered" => {
                assert!(!result.must_proved);
                candidate(&result);
            }
            "equal" => {
                proof(&result);
                assert!(req.candidates.contains("other#0"));
            }
            _ => proof(&result),
        }
    }
}

const EQUAL: &str = r#"
[[guard]]
callee = { import = "./auth", name = "equal" }
kind = "throws"
establishes = { pred = "Equal", args = ["arg:0","arg:1"] }
"#;

#[test]
fn dm_missing_equal_role_only_matters_for_a_direct_partner() {
    for reverse in [false, true] {
        let eq = if reverse {
            EQUAL.replace("\"arg:0\",\"arg:1\"", "\"arg:1\",\"arg:0\"")
        } else {
            EQUAL.to_owned()
        };
        for mode in [
            "other",
            "key",
            "extra",
            "complete",
            "no permission",
            "transitive",
            "wrong action",
            "wrong principal",
        ] {
            let f = loaded_program(|f, u, w| {
                let key = f.b.param("otherId");
                let other = f.row("other", key);
                let extra = f.b.param("extra");
                if !matches!(mode, "no permission" | "complete") {
                    f.guard(
                        "admin",
                        &[if mode == "wrong principal" { extra } else { u }, other],
                    );
                }
                match mode {
                    // The permission comes last, or the other check would stand between.
                    "complete" => {
                        f.guard("equal", &[other, w]);
                        f.guard("admin", &[u, other])
                    }
                    "key" => f.guard("equal", &[w]),
                    "extra" => f.guard("equal", &[extra]),
                    "transitive" => {
                        f.guard("equal", &[extra, w]);
                        f.guard("equal", &[extra])
                    }
                    _ => f.guard("equal", &[other]),
                };
            });
            let mut sink = descriptor(&f);
            if mode == "wrong action" {
                sink.action = "delete".into();
            }
            let result = checked(&f, &format!("{ADMIN}{eq}"), &sink);
            match mode {
                // The price: only a load can make two values equal for a proof.
                "complete" => withheld(&result, UnknownCause::MayMutation),
                "other" | "key" => {
                    unknown(&result, UnknownCause::UnboundResource);
                    assert!(!result.must_proved);
                    assert_eq!(result.task.requirement.candidates.len(), 1);
                }
                _ => {
                    candidate(&result);
                }
            }
        }
    }
}

fn fork(f: &mut Body) -> (BlockId, BlockId, BlockId) {
    let cond = f.b.param("branch");
    let (a, b, join) = (f.b.block(), f.b.block(), f.b.block());
    f.branch(cond, a, b);
    (a, b, join)
}

fn assign(f: &mut Body, dst: LocalId, src: LocalId) {
    f.push(Instr::Assign {
        dst,
        src: Local(src),
    });
}

#[test]
fn dm_only_the_selected_phi_input_is_written() {
    for guarded_arm in [true, false] {
        for really_killed in [true, false] {
            let f = program(|f, u, w| {
                let other = f.b.param("other");
                let value = f.b.param("value");
                let dst = f.b.local("chosen");
                let (a, b, join) = fork(f);
                for (arm, truth) in [(a, true), (b, false)] {
                    f.at = arm;
                    let guarded = truth == guarded_arm;
                    if guarded {
                        f.guard("admin", &[u, w]);
                    } else {
                        observe(f, "opaque", &[u]);
                    }
                    assign(f, dst, if guarded == really_killed { w } else { other });
                    f.end(Terminator::Goto(join));
                }
                f.at = join;
                f.write(dst, "name", value);
            });
            let result = checked(&f, ADMIN, &descriptor(&f));
            if really_killed {
                let steps = candidate(&result);
                assert_eq!(steps[0].note, format!("branch {guarded_arm}"));
                assert_eq!(steps[1].at, location(160, 5));
                assert!(steps[1].note.contains("field write to name"));
            } else {
                unknown(&result, UnknownCause::OpaqueCall);
                assert!(!result.dm.unwrap().definitely_missing());
            }
        }
    }
}

#[test]
fn dm_phi_resource_selects_the_incoming_derivation() {
    for mismatch in [None, Some(true), Some(false)] {
        for guard_before in [true, false] {
            let (mut f, u, w) = basic();
            let other = f.b.param("other");
            let chosen = f.b.local("chosen");
            let (a, b, join) = fork(&mut f);
            for (arm, truth, src, wrong) in [(a, true, w, other), (b, false, other, w)] {
                f.at = arm;
                if guard_before {
                    f.guard(
                        "admin",
                        &[u, if mismatch == Some(truth) { wrong } else { src }],
                    );
                }
                assign(&mut f, chosen, src);
                f.end(Terminator::Goto(join));
            }
            f.at = join;
            if !guard_before {
                f.guard(
                    "admin",
                    &[u, if mismatch == Some(true) { other } else { w }],
                );
            }
            save_call(&mut f, chosen);
            let f = f.finish();
            let result = checked(&f, ADMIN, &descriptor(&f));
            assert!(!result.must_proved);
            let absent = if guard_before {
                mismatch
            } else {
                Some(mismatch == Some(true))
            };
            if let Some(arm) = absent {
                assert_eq!(candidate(&result)[0].note, format!("branch {arm}"));
            } else {
                unknown(&result, UnknownCause::UnsupportedConstruct);
                assert!(!result.dm.unwrap().definitely_missing());
            }
        }
    }
}

fn use_guard(f: &mut Body, saved: LocalId, kind: &str) {
    let copy = f.b.local("copy");
    assign(f, copy, saved);
    let test = if kind.starts_with("async") {
        f.wait(copy)
    } else {
        copy
    };
    if kind.ends_with("bool") {
        let (yes, no) = (f.b.block(), f.b.block());
        f.branch(test, yes, no);
        f.b.terminate(no, Terminator::Throw(Local(test)));
        f.at = yes;
    }
}

const CONDITIONAL: &str = r#"
[[guard]]
callee = { import = "./auth", name = "conditional" }
kind = "returns_bool"
establishes = { pred = "Admin", args = ["arg:0","arg:1"] }
context = ["region"]
"#;

#[test]
fn dm_phi_delayed_results_keep_their_edge_and_deferred_cause() {
    for kind in ["returns_bool", "async_throws", "async_returns_bool"] {
        let text = format!("{}{CALLS}{CONDITIONAL}", ADMIN.replace("throws", kind));
        for mode in [
            "both",
            "missing true",
            "missing false",
            "change",
            "conditional",
            "unused",
            "write",
        ] {
            let f = program(|f, u, w| {
                let other = f.b.param("other");
                let saved = f.b.local("ok");
                let (a, b, join) = fork(f);
                for (arm, truth) in [(a, true), (b, false)] {
                    f.at = arm;
                    let r = if mode == format!("missing {truth}") {
                        other
                    } else {
                        f.guard("admin", &[u, w])
                    };
                    assign(f, saved, r);
                    if truth {
                        match mode {
                            "change" => observe(f, "change", &[w]),
                            "conditional" | "unused" => {
                                f.guard("conditional", &[u, w]);
                            }
                            "write" => f.write(w, "name", other),
                            _ => {}
                        }
                    }
                    f.end(Terminator::Goto(join));
                }
                f.at = join;
                if mode != "unused" {
                    use_guard(f, saved, kind);
                }
            });
            let result = checked(&f, &text, &descriptor(&f));
            assert!(!result.must_proved);
            match mode {
                "both" => unknown(&result, UnknownCause::UnsupportedConstruct),
                "change" if kind.starts_with("async_") => {
                    // The false arm shares the escaped VN at the common await.
                    // The true arm still carries the deferred mutation note.
                    let causes = [UnknownCause::DynamicCall, UnknownCause::MayMutation];
                    assert_ne!(
                        result.task.state,
                        TaskState::Resolved(ResolvedClass::StaticCandidate)
                    );
                    assert_eq!(result.task.state, TaskState::Unknown(causes.to_vec()));
                    assert_eq!(body(&result).unknown_causes, BTreeSet::from(causes));
                    assert!(body(&result).path_witness.is_none());
                    assert!(body(&result).fact_origins.is_empty());
                }
                "change" => unknown(&result, UnknownCause::MayMutation),
                "conditional" => unknown(&result, UnknownCause::ContextUnsupported),
                "unused" => {
                    candidate(&result);
                    assert!(result.dm.as_ref().unwrap().taints.is_empty());
                }
                _ => {
                    assert_eq!(
                        candidate(&result)[0].note,
                        format!("branch {}", mode != "missing false")
                    );
                    continue;
                }
            }
            if mode != "unused" {
                assert!(!result.dm.as_ref().unwrap().definitely_missing());
            }
        }
    }
}

#[test]
fn dm_conditional_clobber_of_a_saved_result_requires_a_use() {
    for kind in ["returns_bool", "async_throws", "async_returns_bool"] {
        let text = format!("{}{CONDITIONAL}", ADMIN.replace("throws", kind));
        for mode in [
            "used",
            "unused",
            "unrelated",
            "unrelated first",
            "other parameter",
        ] {
            let f = loaded_program(|f, u, w| {
                let other = object(f, "other", !mode.starts_with("unrelated"));
                if mode == "unrelated first" {
                    f.guard("conditional", &[other, other]);
                }
                let v = f.guard("admin", &[u, w]);
                if matches!(mode, "unrelated" | "other parameter") {
                    f.guard("conditional", &[other, other]);
                } else if mode != "unrelated first" {
                    f.guard("conditional", &[u, w]);
                }
                if mode != "unused" {
                    use_guard(f, v, kind);
                }
            });
            let result = checked(&f, &text, &descriptor(&f));
            match mode {
                "used" | "other parameter" => unknown(&result, UnknownCause::ContextUnsupported),
                "unrelated" => withheld(&result, UnknownCause::MayMutation),
                "unrelated first" => proof(&result),
                _ => {
                    candidate(&result);
                }
            }
        }
    }
}

#[test]
fn dm_conditional_clobber_of_a_live_arm_survives_must_intersection() {
    for relevant in [true, false] {
        let f = program(|f, u, w| {
            let other = f.b.param("other");
            let (a, b, join) = fork(f);
            f.at = a;
            f.guard("admin", &[u, if relevant { w } else { other }]);
            f.end(Terminator::Goto(join));
            f.at = b;
            observe(f, "opaque", &[u]);
            f.end(Terminator::Goto(join));
            f.at = join;
            f.guard("conditional", &[u, w]);
        });
        let result = checked(&f, &format!("{ADMIN}{CONDITIONAL}"), &descriptor(&f));
        if relevant {
            unknown(&result, UnknownCause::ContextUnsupported);
        } else {
            assert_eq!(candidate(&result)[0].note, "branch true");
        }
    }
}

#[test]
fn dm_phi_resource_taint_is_scoped_to_the_selected_input() {
    for mode in [
        "principal",
        "one resource",
        "one resource, other parameter",
        "guarded",
    ] {
        let (mut f, u, w) = basic();
        // A local resource, so that giving it away leaves the principal alone.
        let w = if mode == "one resource" {
            object(&mut f, "row", false)
        } else {
            w
        };
        let other = f.b.param("other");
        let chosen = f.b.local("chosen");
        observe(
            &mut f,
            "opaque",
            &[if mode.starts_with("one resource") {
                w
            } else {
                u
            }],
        );
        f.guard("admin", &[u, w]);
        let (a, b, join) = fork(&mut f);
        for (arm, src) in [(a, w), (b, other)] {
            f.at = arm;
            if mode == "guarded" && arm == b {
                f.guard("admin", &[u, other]);
            }
            assign(&mut f, chosen, src);
            f.end(Terminator::Goto(join));
        }
        f.at = join;
        save_call(&mut f, chosen);
        let f = f.finish();
        let result = checked(&f, ADMIN, &descriptor(&f));
        match mode {
            "principal" | "one resource, other parameter" => {
                unknown(&result, UnknownCause::OpaqueCall)
            }
            "one resource" => assert_eq!(candidate(&result)[0].note, "branch false"),
            _ => unknown(&result, UnknownCause::UnsupportedConstruct),
        }
    }
}

#[test]
fn dm_write_to_a_projection_base_only_kills_the_selected_projection() {
    for projected_arm in [true, false] {
        let (mut f, u, w) = basic();
        let other = f.b.param("other");
        let id = f.b.temp();
        f.push(Instr::FieldRead {
            dst: id,
            obj: Local(w),
            field: Field::new("id"),
        });
        let chosen = f.b.local("chosen");
        let (a, b, join) = fork(&mut f);
        for (arm, truth) in [(a, true), (b, false)] {
            f.at = arm;
            assign(
                &mut f,
                chosen,
                if truth == projected_arm { id } else { other },
            );
            f.end(Terminator::Goto(join));
        }
        f.at = join;
        f.guard("admin", &[u, chosen]);
        f.write(w, "id", other);
        save_call(&mut f, chosen);
        let f = f.finish();
        let result = checked(&f, ADMIN, &descriptor(&f));
        let steps = candidate(&result);
        assert_eq!(steps[0].note, format!("branch {projected_arm}"));
        assert_eq!(steps[1].at, location(161, 5));
    }
}

#[test]
fn dm_missing_equal_role_requires_a_live_partner_on_the_same_path() {
    for mode in ["before", "after", "separate", "killed", "missing twin"] {
        let f = program(|f, u, w| {
            let other = f.b.param("other");
            let (a, b, join) = fork(f);
            f.at = a;
            if mode == "before" {
                f.guard("equal", &[other]);
            }
            f.guard("admin", &[u, other]);
            if mode != "before" && mode != "separate" {
                f.guard("equal", &[other]);
            }
            if mode == "killed" {
                f.write(other, "name", u);
            }
            f.end(Terminator::Goto(join));
            f.at = b;
            if mode == "separate" {
                f.guard("equal", &[other]);
            }
            if mode != "missing twin" {
                f.guard("admin", &[u, w]);
            }
            f.end(Terminator::Goto(join));
            f.at = join;
        });
        let result = checked(&f, &format!("{ADMIN}{EQUAL}"), &descriptor(&f));
        match mode {
            "before" | "after" => unknown(&result, UnknownCause::UnboundResource),
            "missing twin" => assert_eq!(candidate(&result)[0].note, "branch false"),
            _ => assert_eq!(candidate(&result)[0].note, "branch true"),
        }
    }
}

#[test]
fn dm_selected_guard_principal_uses_the_entry_value_on_each_arm() {
    for kind in [
        "throws",
        "returns_bool",
        "async_throws",
        "async_returns_bool",
    ] {
        let policy = format!(
            r#"{ADMIN}
[[guard]]
callee={{import="./auth",name="check"}}
kind="{kind}"
establishes={{pred="Admin",args=["arg:0","arg:1"]}}
"#
        );
        for early in [true, false] {
            for entry_arm in [true, false] {
                let f = program(|f, u, w| {
                    let alt = f.b.param("alt");
                    let p = f.b.local("p");
                    let (a, b, join) = fork(f);
                    for (arm, truth) in [(a, true), (b, false)] {
                        f.at = arm;
                        if early && entry_arm != truth {
                            f.guard("admin", &[u, w]);
                        }
                        assign(f, p, if entry_arm == truth { u } else { alt });
                        f.end(Terminator::Goto(join));
                    }
                    f.at = join;
                    let r = f.guard("check", &[p, w]);
                    if kind != "throws" {
                        use_guard(f, r, kind);
                    }
                });
                let result = checked(&f, &policy, &descriptor(&f));
                assert!(!result.must_proved);
                if early {
                    unknown(&result, UnknownCause::UnsupportedConstruct);
                    assert!(!result.dm.unwrap().definitely_missing());
                } else {
                    assert_eq!(candidate(&result)[0].note, format!("branch {}", !entry_arm));
                }
            }
        }
    }
}

fn lookup_policy(kind: &str, context: bool) -> String {
    let role = if context { "arg:0" } else { "arg:2" };
    let condition = if context { "context=[\"tenant\"]" } else { "" };
    format!(
        r#"{ADMIN}
[[guard]]
callee={{import="./auth",name="lookup"}}
kind="{kind}"
establishes={{pred="Admin",args=["{role}","arg:1"]}}
{condition}
"#
    )
}

#[test]
fn dm_selected_dependency_follows_only_its_own_resource_arm() {
    for context in [true, false] {
        for kind in [
            "throws",
            "returns_bool",
            "async_throws",
            "async_returns_bool",
        ] {
            let text = lookup_policy(kind, context);
            for relevant in [true, false] {
                for lookup_arm in [true, false] {
                    let (mut f, u, w) = basic();
                    let other = f.b.param("other");
                    let selected = f.b.local("selected");
                    let (a, b, join) = fork(&mut f);
                    for (arm, truth) in [(a, true), (b, false)] {
                        f.at = arm;
                        if truth == lookup_arm {
                            let r = f.guard("lookup", &[u, if relevant { w } else { other }]);
                            if kind != "throws" {
                                use_guard(&mut f, r, kind);
                            }
                            assign(&mut f, selected, w);
                        } else {
                            f.guard("admin", &[u, other]);
                            assign(&mut f, selected, other);
                        }
                        f.end(Terminator::Goto(join));
                    }
                    f.at = join;
                    save_call(&mut f, selected);
                    let f = f.finish();
                    let result = checked(&f, &text, &descriptor(&f));
                    assert!(!result.must_proved);
                    if relevant {
                        unknown(
                            &result,
                            if context {
                                UnknownCause::ContextUnsupported
                            } else {
                                UnknownCause::UnboundResource
                            },
                        );
                        assert!(!result.dm.unwrap().definitely_missing());
                    } else {
                        assert_eq!(candidate(&result)[0].note, format!("branch {lookup_arm}"));
                    }
                }
            }
        }
    }
}

#[test]
fn dm_selected_guard_unifies_repeated_inputs_before_a_delayed_use() {
    let text = ADMIN
        .replace("throws", "returns_bool")
        .replace("Admin(p,r)", "Admin(p,p)")
        .replace("'update',r", "'update',p");
    for same in [true, false] {
        let (mut f, u, w) = basic();
        let p = f.b.local("p");
        let (a, b, join) = fork(&mut f);
        for (arm, truth) in [(a, true), (b, false)] {
            f.at = arm;
            assign(&mut f, p, if same == truth { u } else { w });
            f.end(Terminator::Goto(join));
        }
        f.at = join;
        let r = f.guard("admin", &[p, u]);
        use_guard(&mut f, r, "returns_bool");
        save_call(&mut f, u);
        let f = f.finish();
        let result = checked(&f, &text, &descriptor(&f));
        assert!(!result.must_proved);
        assert_eq!(candidate(&result)[0].note, format!("branch {}", !same));
    }
}

#[test]
fn dm_selected_dependency_tracks_the_used_result_and_context_precedence() {
    for kind in ["returns_bool", "async_throws", "async_returns_bool"] {
        for context in [true, false] {
            let text = lookup_policy(kind, context);
            for mode in ["used", "unused", "unrelated", "proved", "proved unrelated"] {
                let (mut f, u, w) = loaded();
                let key = f.b.param("otherId");
                let other = f.row("other", key);
                let fallback = f.b.param("fallback");
                let saved = f.b.local("saved");
                let selected = f.b.local("selected");
                let (a, b, join) = fork(&mut f);
                f.at = a;
                let r = f.guard(
                    "lookup",
                    &[
                        u,
                        if mode.ends_with("unrelated") {
                            other
                        } else {
                            w
                        },
                    ],
                );
                assign(&mut f, saved, if mode == "unused" { fallback } else { r });
                assign(&mut f, selected, w);
                f.end(Terminator::Goto(join));
                f.at = b;
                f.guard("admin", &[u, other]);
                assign(&mut f, saved, fallback);
                assign(&mut f, selected, other);
                f.end(Terminator::Goto(join));
                f.at = join;
                use_guard(&mut f, saved, kind);
                if mode.starts_with("proved") {
                    f.guard("admin", &[u, selected]);
                }
                save_call(&mut f, selected);
                let f = f.finish();
                let result = checked(&f, &text, &descriptor(&f));
                // A guard with a context is an unknown call, and it was given the user before
                // the check that proves. Without the context that check still counts.
                assert_eq!(result.must_proved, mode.starts_with("proved"));
                match mode {
                    "proved unrelated" if context => proof_but_for_the_user(&result),
                    "used" | "proved" if context => {
                        unknown(&result, UnknownCause::ContextUnsupported)
                    }
                    "used" => unknown(&result, UnknownCause::UnboundResource),
                    "proved" | "proved unrelated" => proof(&result),
                    _ => assert_eq!(candidate(&result)[0].note, "branch true"),
                }
            }
        }
    }
}

#[test]
fn dm_selected_context_principal_precedes_an_independent_must_proof() {
    let text = lookup_policy("throws", true);
    for mode in ["unrelated", "direct", "selected true", "selected false"] {
        let f = loaded_program(|f, u, w| {
            let other = f.b.param("other");
            let extra = f.b.param("extra");
            let selected = f.b.local("p");
            let (a, b, join) = fork(f);
            f.at = a;
            assign(
                f,
                selected,
                if matches!(mode, "direct" | "selected true") {
                    u
                } else {
                    extra
                },
            );
            f.end(Terminator::Goto(join));
            f.at = b;
            assign(
                f,
                selected,
                if matches!(mode, "direct" | "selected false") {
                    u
                } else {
                    other
                },
            );
            f.end(Terminator::Goto(join));
            f.at = join;
            f.guard("lookup", &[selected, w]);
            f.guard("admin", &[u, w]);
        });
        let result = checked(&f, &text, &descriptor(&f));
        assert!(result.must_proved);
        assert!(!result.dm.as_ref().unwrap().definitely_missing());
        if mode == "unrelated" {
            proof_but_for_the_user(&result);
        } else {
            unknown(&result, UnknownCause::ContextUnsupported);
        }
    }
}

#[test]
fn dm_selected_repeated_context_implication_cannot_bypass_precedence() {
    let text = format!(
        r#"{ADMIN}
[[guard]]
callee={{import="./auth",name="regional"}}
kind="throws"
establishes={{pred="ServiceWrite",args=["arg:0","arg:1"]}}
[[implies]]
from="ServiceWrite(p,p)"
to="Allowed(p,'update',p)"
context=["region"]
"#
    );
    for mode in [
        "unrelated",
        "direct",
        "selected",
        "both inputs",
        "opposite",
        "no context",
        "no call",
    ] {
        let (mut f, u, w) = loaded();
        let alt = f.b.param("other");
        let p = f.b.local("p");
        let q = f.b.local("q");
        let (a, b, join) = fork(&mut f);
        for (arm, truth) in [(a, true), (b, false)] {
            f.at = arm;
            let left = match (mode, truth) {
                ("unrelated", true) => w,
                ("direct", _) | (_, true) => u,
                _ => alt,
            };
            let right = match (mode, truth) {
                ("both inputs", false) | ("opposite", true) => w,
                _ => u,
            };
            assign(&mut f, p, left);
            assign(&mut f, q, right);
            f.end(Terminator::Goto(join));
        }
        f.at = join;
        if mode != "no call" {
            f.guard("regional", &[p, q]);
        }
        f.guard("admin", &[u, u]);
        save_call(&mut f, u);
        let f = f.finish();
        let rules = if mode == "no context" {
            text.replace("context=[\"region\"]", "")
        } else {
            text.clone()
        };
        let desc = descriptor(&f);
        let result = checked(&f, &rules, &desc);
        assert!(result.must_proved);
        assert!(!result.dm.as_ref().unwrap().definitely_missing());
        if matches!(mode, "selected" | "both inputs" | "direct") {
            unknown(&result, UnknownCause::ContextUnsupported);
        } else {
            // The price: the object is the user, which the caller passed, and no loaded row.
            withheld(&result, UnknownCause::UnboundResource);
            if mode != "opposite" {
                let regular = compile::check(
                    &f,
                    &policy::parse(&rules).unwrap(),
                    &desc,
                    &coordinates(&f),
                    inputs(),
                    Limits::default(),
                )
                .unwrap();
                assert!(
                    regular.dm.is_none(),
                    "{mode} should retain the proof fast path"
                );
            }
        }
    }
}

#[path = "ir/completion.rs"]
mod completion;
