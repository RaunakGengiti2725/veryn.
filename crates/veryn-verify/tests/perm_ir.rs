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
        let p = f.guard(guard, &[user, ws]);
        f.wait(p);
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

[[non_guard]]
callee = { import = "./db", name = "loadWorkspace" }
pure = true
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

const ADMIN: &str = r#"schema_version = 0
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

fn requirement(result: &Analysis) -> FactKey {
    allowed(
        result.values.param(0).unwrap(),
        result.values.param(1).unwrap(),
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
    let (result, end) = straight(&text, |f, u, w| {
        f.guard("admin", &[u, w]);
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
    assert!(proves(&straight(&text, |f, u, w| {
        f.guard("admin", &[u, u, w]);
    })));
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

fn triggers(kinds: &str) -> String {
    format!("{ADMIN}\n[[predicate]]\nname = \"Admin\"\ninvalidated_by = [{kinds}]")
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
    for through_phi in [true, false] {
        let (mut f, u, w) = basic();
        let other = f.b.param("other");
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
        f.write(if through_phi { o } else { other }, "f", u);
        f.call(import("./db", "save", &[]), SiteKind::Sink, "save", &[w]);
        let f = f.finish();
        let result = run(&f, ADMIN);
        assert_eq!(
            result
                .before(sink(&f).0)
                .unwrap()
                .facts
                .contains_key(&requirement(&result)),
            !through_phi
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
    for reaches_ws in [true, false] {
        let (mut f, u, w) = basic();
        let c = f.b.param("cond");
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
        f.call(
            import("./unknown", "audit", &[]),
            SiteKind::Call,
            "audit",
            &[if reaches_ws { w } else { c }],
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
            !reaches_ws
        );
        masks.push(result.effects);
    }
    assert_eq!(masks[0], masks[1]);
}

#[test]
fn must_projection_role_uses_only_a_current_read() {
    let text = ADMIN.replace("arg:1", "arg:1.owner");
    for action in [
        "missing",
        "read",
        "overwrite",
        "reread",
        "unrelated",
        "clobber",
    ] {
        let (result, end) = straight(&text, |f, u, w| {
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
            assert!(
                state
                    .facts
                    .contains_key(&allowed(result.values.param(0).unwrap(), owner))
            );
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
    let text = format!(
        r#"{}
[[entrypoint]]
match = {{ file = "src/workspace.ts", export = "example" }}
principal = "param:0.user"
"#,
        ADMIN.replace("arg:0", "arg:0.user")
    );
    for event in ["unrelated", "write", "opaque"] {
        let (result, end) = straight(&text, |f, u, w| {
            f.guard("admin", &[u, w]);
            match event {
                "write" => f.write(u, "user", w),
                "unrelated" => f.write(u, "role", w),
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
        let fact = proof.keys().find(|k| k.predicate == Pred::Allowed).unwrap();
        let Value(id) = fact.args[0] else {
            panic!("expected principal value")
        };
        assert_eq!(result.values.label(id), "user#0.user@0");
        assert_eq!(
            at_end(&result, end).facts.contains_key(fact),
            event == "unrelated"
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
    for mutate in [true, false] {
        let (mut f, u, w) = basic();
        let c = f.b.param("cond");
        let header = f.b.block();
        let body = f.b.block();
        let exit = f.b.block();
        f.guard("admin", &[u, w]);
        f.end(Terminator::Goto(header));
        f.at = header;
        f.branch(c, exit, body);
        f.at = body;
        f.write(if mutate { w } else { c }, "name", u);
        f.end(Terminator::Goto(header));
        f.at = exit;
        let result = run(&f.finish(), ADMIN);
        for block in [header, exit] {
            assert_eq!(
                at_end(&result, block)
                    .facts
                    .contains_key(&requirement(&result)),
                !mutate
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
        for passed in [true, false] {
            let (result, end) = straight(ADMIN, |f, u, w| {
                let other = f.b.param("other");
                f.guard("admin", &[u, w]);
                let dst = f.b.temp();
                f.push(Instr::Unsupported {
                    dst: Some(dst),
                    reason,
                    operands: vec![Local(if passed { w } else { other })],
                });
            });
            let effects = result
                .values
                .instr(InstrRef {
                    block: end,
                    index: 1,
                })
                .unwrap();
            assert_eq!(
                effects.clobbered.contains(&result.values.param(1).unwrap()),
                passed
            );
            assert_eq!(
                at_end(&result, end)
                    .facts
                    .contains_key(&requirement(&result)),
                !passed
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
