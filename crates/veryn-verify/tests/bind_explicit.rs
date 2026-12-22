//! Inert TypeScript inputs, lowered but never executed.
#[path = "bind_explicit/origins.rs"]
mod origins;

use veryn_core::{
    evidence::{EvidenceBody, UnknownCause as Cause},
    id::RepoPath,
    report::{Coverage, Finding, Report},
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState},
};
use veryn_verify::{
    cold,
    policy::{self, PolicyError},
};

const HEADER: &str = r#"schema_version = 0
[[entrypoint]]
match = { file = "a.ts", export = "run" }
principal = "param:0"
[[guard]]
callee = { import = "./auth", name = "admin" }
kind = "throws"
establishes = { pred = "Admin", args = ["arg:0", "arg:1"] }
[[implies]]
from = "Admin(p,r)"
to = "Allowed(p,'update',r)"
"#;
const SINK: &str = r#"[[sink]]
callee = { import = "./db", name = "save" }
action = "update"
resource = "arg:0"
"#;
const IMPORTS: &str = "import {admin} from './auth'; import {save} from './db';\n";
const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const MISS: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);

fn analyze(policy: &str, ts: &str) -> Report {
    let snapshot = Snapshot::new(
        [(
            RepoPath::new("a.ts").unwrap(),
            FileEntry::new(ts, Language::TypeScript),
        )]
        .into(),
        Default::default(),
        Default::default(),
        PolicySource::new(RepoPath::new("policy.toml").unwrap(), policy),
    );
    let result = cold::analyze(&snapshot).unwrap();
    for f in &result.obligations {
        assert_eq!(f.task.id, f.task.obligation.id());
        assert_eq!(
            f.task.state,
            f.task.ledger.aggregate(&result.inputs.digest()).state
        );
    }
    result
}

fn run(body: &str, role: &str) -> Finding {
    let source = format!("{IMPORTS}export function run(user, ws, other, flag) {{\n{body}\n}}");
    let text = format!("{HEADER}{}", SINK.replace("arg:0", role));
    one(&text, &source)
}

fn one(text: &str, ts: &str) -> Finding {
    let results = analyze(text, ts).obligations;
    assert_eq!(results.len(), 1, "{ts}");
    results.into_iter().next().unwrap()
}

fn evidence(f: &Finding) -> &EvidenceBody {
    assert_eq!(f.task.ledger.evidence_log().count(), 1);
    f.task.ledger.evidence_log().next().unwrap().body()
}

fn unknown(f: &Finding, cause: Cause) {
    unknown_causes(f, vec![cause]);
}

fn unknown_causes(f: &Finding, causes: Vec<Cause>) {
    assert_eq!(f.task.state, TaskState::Unknown(causes));
    let item = evidence(f);
    assert!(item.fact_origins.is_empty());
    assert!(item.path_witness.is_none());
    assert!(item.near_misses.is_empty());
}

#[test]
fn forms_digest_and_validation() {
    let sql = r#"[[sink]]
callee = { import = "./db", name = "query" }
sql_arg = 0
params_arg = 1
dialect = "sqlite"
[sink.tables.t]
key = "id"
action_for = { UPDATE = "update" }
"#;
    let text = format!("{HEADER}{SINK}{sql}");
    let p = policy::parse(&text).unwrap();
    assert_eq!(p, policy::parse(&format!("{HEADER}{sql}{SINK}")).unwrap());
    assert_eq!(p.sinks().len(), 1);
    assert_eq!(p.explicit_sinks().len(), 1);
    for alt in [
        SINK.replace("update", "read"),
        SINK.replace("arg:0", "arg:0.id"),
        format!("{SINK}context = [\"region\"]\n"),
        format!("{SINK}arity = 1\n"),
    ] {
        assert_ne!(
            p.version(),
            policy::parse(&format!("{HEADER}{alt}{sql}"))
                .unwrap()
                .version()
        );
    }
    assert!(matches!(
        policy::parse(&text.replace("query", "save")),
        Err(PolicyError::DuplicateRule { .. })
    ));
    assert!(matches!(
        policy::parse(&text.replace("./db\", name = \"save", "./auth\", name = \"admin")),
        Err(PolicyError::OverlappingCallee { .. })
    ));
    for extra in ["sql_arg=0", "params_arg=1", "dialect='sqlite'", "tables={}"] {
        assert!(matches!(
            policy::parse(&format!("{HEADER}{SINK}{extra}")),
            Err(PolicyError::MixedSinkForms { .. })
        ));
    }
    for bad in ["ret", "param:0", "arg:01", "arg:0.", "arg:0.a.b"] {
        assert!(matches!(
            policy::parse(&format!("{HEADER}{}", SINK.replace("arg:0", bad))),
            Err(PolicyError::MalformedRole { .. })
        ));
    }
    for omit in ["action", "resource"] {
        let partial = SINK
            .lines()
            .filter(|s| !s.starts_with(omit))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            policy::parse(&format!("{HEADER}{partial}")).unwrap_err(),
            PolicyError::MissingKey {
                at: "sink[0]".into(),
                key: omit.into()
            }
        );
    }
    assert!(matches!(
        policy::parse(&format!("{HEADER}{SINK}arity=0")),
        Err(PolicyError::RoleOutOfRange { .. })
    ));
}

#[test]
fn argument_and_implicit_field_candidates() {
    let direct = run("admin(user, ws); save(ws)", "arg:0");
    assert_eq!(direct.task.state, PROOF);
    assert_eq!(direct.task.requirement.resource.as_deref(), Some("ws#0"));
    let field = run("admin(user, ws); save(other, ws)", "arg:1.id");
    assert_eq!(field.task.state, PROOF);
    assert_eq!(
        field.task.requirement.resource.as_deref(),
        Some("ws#0.id@0")
    );
    assert_eq!(
        field.task.requirement.candidates,
        ["ws#0".into(), "ws#0.id@0".into()].into()
    );
    assert_eq!(
        field.task.obligation.stable_requirement.resource_binding,
        "arg-role:arg:1.id"
    );
    assert_ne!(direct.task.id, field.task.id);
}

#[test]
fn projection_tracks_writes_joins_and_clobbers() {
    for edit in ["ws.id = flag", "if(flag) ws.id = other", "unknown(ws)"] {
        let f = run(
            &format!("const old = ws.id; admin(user, old); {edit}; save(ws)"),
            "arg:0.id",
        );
        assert_ne!(f.task.state, PROOF, "{edit}");
        assert!(!f.task.requirement.candidates.contains("ws#0.id@0"));
        let fresh = run(
            &format!("const old = ws.id; {edit}; admin(user, ws.id); save(ws)"),
            "arg:0.id",
        );
        // Only a key that was certainly written is known at the check.
        if edit == "ws.id = flag" {
            assert_eq!(fresh.task.state, PROOF, "{edit}");
        } else {
            unknown(&fresh, Cause::ContextUnsupported);
        }
        assert_ne!(
            fresh.task.requirement.resource.as_deref(),
            Some("ws#0.id@0")
        );
        let late = run(&format!("admin(user, ws.id); save(ws); {edit}"), "arg:0.id");
        assert_eq!(late.task.state, PROOF, "{edit}");
    }
    // Another field of the row is a change of the row too.
    let checked_again = run(
        "admin(user, ws.id); ws.name = flag; admin(user, ws.id); save(ws)",
        "arg:0.id",
    );
    unknown(&checked_again, Cause::ContextUnsupported);
    let unrelated = run("admin(user, ws.id); save(ws); ws.name = flag", "arg:0.id");
    assert_eq!(
        unrelated.task.requirement.resource.as_deref(),
        Some("ws#0.id@0")
    );
    assert_eq!(unrelated.task.state, PROOF);
}

#[test]
fn equal_partners_are_direct_live_and_symmetric() {
    let text = format!(
        r#"{HEADER}{SINK}
[[guard]]
callee = {{import="./auth",name="equal"}}
kind="throws"
establishes={{ pred="Equal",args=["arg:0","arg:1"] }}
"#
    );
    for args in ["ws,other", "other,ws"] {
        let source = format!(
            "{IMPORTS}import {{equal}} from './auth'; export function run(user, ws, other) {{ admin(user,ws); equal({args}); save(other) }}"
        );
        let finding = one(&text, &source);
        assert_eq!(finding.task.state, PROOF);
        assert_eq!(
            finding.task.requirement.candidates,
            ["ws#0".into(), "other#0".into()].into()
        );
        let indirect = source.replace("save(other)", "equal(user,other); save(user)");
        assert_eq!(one(&text, &indirect).task.state, MISS);
        let killed = source.replace("save(other)", "other.id = user; save(other)");
        assert_ne!(one(&text, &killed).task.state, PROOF);
    }
}

#[test]
fn missing_and_shifted_arguments_are_unbound() {
    for call in [
        "save()",
        "save(other)",
        "save(...other,ws)",
        "save(other,...ws)",
        "save(...other,...ws)",
    ] {
        unknown(&run(call, "arg:1"), Cause::UnboundResource);
    }
    let later = run("save(ws, ...other)", "arg:0");
    assert_eq!(later.task.requirement.resource.as_deref(), Some("ws#0"));
    assert!(
        !evidence(&later)
            .unknown_causes
            .contains(&Cause::UnboundResource)
    );
    let ts = format!("{IMPORTS}export function run(user,ws){{save()}}");
    unknown(
        &one(&format!("{HEADER}{SINK}arity=1"), &ts),
        Cause::UnboundResource,
    );
}

#[test]
fn wrong_resource_preserves_origins_and_witness() {
    let f = run(
        "  admin(user, ws);\n  admin(user, ws);\n  save(other);",
        "arg:0",
    );
    assert_eq!(f.task.state, MISS);
    let item = evidence(&f);
    assert_eq!(item.near_misses.len(), 2);
    for (i, m) in item.near_misses.iter().enumerate() {
        assert_eq!(m.guard.callee_hint(), "admin");
        assert_eq!(m.guard.ordinal(), i as u32);
        assert_eq!(m.covers, "ws#0");
        assert_eq!(m.at.to_string(), format!("a.ts:{}:3", 3 + i));
    }
    assert_eq!(f.at.to_string(), "a.ts:5:3");
    assert!(
        item.path_witness
            .as_ref()
            .unwrap()
            .steps
            .iter()
            .any(|step| step.note.contains("other#0"))
    );
}

#[test]
fn export_runtime_binding_and_symbol_controls() {
    let policy = format!("{HEADER}{SINK}");
    let f = "function run(u,w){admin(u,w);save(w)}";
    for (prefix, suffix, expected) in [
        ("export ", "", PROOF),
        (
            "       ",
            "",
            TaskState::Unknown(vec![Cause::InterproceduralNotSupported]),
        ),
        (
            "",
            "export {run as alt}",
            TaskState::Unknown(vec![Cause::InterproceduralNotSupported]),
        ),
        (
            "",
            "export type {run}",
            TaskState::Unknown(vec![Cause::InterproceduralNotSupported]),
        ),
        (
            "",
            "export {run} from './external'",
            TaskState::Unknown(vec![Cause::InterproceduralNotSupported]),
        ),
    ] {
        let source = format!("{IMPORTS}{prefix}{f}{suffix}");
        assert_eq!(one(&policy, &source).task.state, expected, "{source}");
        assert_eq!(
            one(&policy.replace("export =", "symbol ="), &source)
                .task
                .state,
            PROOF
        );
    }
    let alias =
        format!("{IMPORTS}function local(u,w){{admin(u,w);save(w)}} export {{local as run}}");
    assert_eq!(one(&policy, &alias).task.state, PROOF);
    unknown(
        &one(&policy, &alias.replace("as run", "as alt")),
        Cause::InterproceduralNotSupported,
    );
    unknown(
        &one(
            &policy.replace("param:0\"", "param:0\"\ncontext=['region']"),
            &alias,
        ),
        Cause::ContextUnsupported,
    );
    let inner = format!("{IMPORTS}export function run(u,w){{admin(u,w); save(w); {f} }}");
    let result = analyze(&policy, &inner);
    assert_eq!(result.obligations.len(), 2);
    assert_eq!(result.obligations[0].task.state, PROOF);
    unknown(&result.obligations[1], Cause::InterproceduralNotSupported);
}

#[test]
fn export_and_symbol_overlap_coalesces_or_fails_closed() {
    let ts = format!("{IMPORTS}function f(u,w) {{admin(u,w);save(w)}} export {{f as run}}");
    let policy = format!(
        "{HEADER}{SINK}[[entrypoint]]\nmatch={{file='a.ts',symbol='f'}}\nprincipal='param:0'\n"
    );
    assert_eq!(one(&policy, &ts).task.state, PROOF);
    unknown(
        &one(&policy.replace("'param:0'", "'param:1'"), &ts),
        Cause::UnsupportedResolution,
    );
    unknown(
        &one(&format!("{policy}context=['region']"), &ts),
        Cause::ContextUnsupported,
    );
    let alias =
        format!("{IMPORTS}function f(u,w){{admin(u,w);save(w)}} export {{f as run, f as alt}}");
    let policy = policy.replace("symbol='f'", "export='alt'");
    assert_eq!(one(&policy, &alias).task.state, PROOF);
    unknown(
        &one(&format!("{policy}context=['other']"), &alias),
        Cause::ContextUnsupported,
    );
}

#[test]
fn keep_every_site_before_and_after_unknown_control() {
    for (gap, cause) in [
        ("try {} catch {} finally {}", Cause::UnsupportedConstruct),
        ("eval('')", Cause::DynamicCall),
    ] {
        let source =
            format!("{IMPORTS}export function run(u,w){{\nadmin(u,w); save(w);\n{gap};\nsave(w)}}");
        let r = analyze(&format!("{HEADER}{SINK}"), &source);
        assert_eq!(r.obligations.len(), 2);
        assert_eq!(r.functions.len(), 1);
        assert_eq!(r.functions[0].coverage, Coverage::Partial);
        for (i, f) in r.obligations.iter().enumerate() {
            assert_eq!(f.task.obligation.site.ordinal(), i as u32);
            assert_eq!(f.at.line().get(), 3 + 2 * i as u32);
            unknown(f, cause);
        }
        assert_ne!(r.obligations[0].task.id, r.obligations[1].task.id);
    }
}

#[test]
fn unlowered_and_top_level_sites_have_identity_without_ir() {
    let source =
        format!("{IMPORTS}save(0);\nclass A {{ @dec run(u,w) {{ admin(u,w); save(w) }} }}");
    let p = format!("{HEADER}{SINK}").replace("export = \"run\"", "symbol = \"A::run\"");
    let r = analyze(&p, &source);
    assert_eq!(r.obligations.len(), 2);
    assert_eq!(r.coverage.unknown_functions.len(), 1);
    assert_eq!(
        r.functions
            .iter()
            .filter(|f| f.coverage == Coverage::Unknown)
            .count(),
        1
    );
    let plain = one(&p, &format!("{IMPORTS}save(0);"));
    unknown(&plain, Cause::InterproceduralNotSupported);
    let module = &r.obligations[0];
    assert_eq!(module.task.id, plain.task.id);
    // Unknown control at the class also affects the prior module call.
    assert_eq!(
        module.task.state,
        TaskState::Unknown(vec![
            Cause::InterproceduralNotSupported,
            Cause::UnsupportedConstruct
        ])
    );
    assert!(evidence(module).fact_origins.is_empty());
    assert!(evidence(module).path_witness.is_none());
    assert!(evidence(module).near_misses.is_empty());
    unknown(&r.obligations[1], Cause::UnmodeledDecorator);
    assert_eq!(r.obligations[1].at.line().get(), 3);
    let invalid = analyze(&p, "export function run(");
    assert!(invalid.obligations.is_empty());
    assert_eq!(invalid.unknowns.first().unwrap().cause, Cause::ParseError);
}

#[test]
fn identity_uses_import_and_full_path_even_for_aliases() {
    let p = format!("{HEADER}{SINK}");
    for source in [
        "import {save} from './other'; export function run(w){save(w)}",
        "import {save} from './db'; export function run(w,save){save(w)}",
        "import {save} from './db'; export function run(w){new save(w)}",
        "import {save} from './db'; export function run(w){save.more(w)}",
    ] {
        assert!(analyze(&p, source).obligations.is_empty(), "{source}");
    }
    let ts = "import {save as write} from './db';import {admin as ok} from './auth';export function run(u,w){ok(u,w);write(w)}";
    assert_eq!(one(&p, ts).task.state, PROOF);
    assert_ne!(one(&p, &ts.replace("./auth", "./other")).task.state, PROOF);
    let p = p.replace("name = \"save\"", "name = \"db\",method='save'");
    let source = "import {db} from './db';import {admin} from './auth';export function run(u,w){admin(u,w);db.save(w)}";
    assert_eq!(one(&p, source).task.state, PROOF);
    unknown(
        &one(&p, &source.replace("db.save", "db['save']")),
        Cause::DynamicCall,
    );
    assert!(
        analyze(&p, &source.replace("db.save", "db.more.save"))
            .obligations
            .is_empty()
    );
}

#[test]
fn context_and_reached_values_keep_their_own_locations() {
    let ts = format!("{IMPORTS}export function run(user,ws){{admin(user,ws); save(ws)}}");
    unknown(
        &one(&format!("{HEADER}{SINK}context=['tenant']"), &ts),
        Cause::ContextUnsupported,
    );
    let f = run("  other[flag](user,ws);\n  save(ws)", "arg:0");
    unknown(&f, Cause::DynamicCall);
    assert_eq!(f.at.to_string(), "a.ts:4:3");
    assert!(f.taints.iter().any(|t| t.at.to_string() == "a.ts:3:3"
        && t.cause == Cause::DynamicCall
        && t.reached.contains("user#0")
        && t.reached.contains("ws#0")));
}

#[test]
fn opaque_spread_or_computed_guard_never_creates_a_proof() {
    assert_ne!(
        run("admin(...other, ws);save(ws)", "arg:0").task.state,
        PROOF
    );
    let ts = "import * as auth from './auth';import {save} from './db';export function run(u,w){auth['admin'](u,w);save(w)}";
    unknown(&one(&format!("{HEADER}{SINK}"), ts), Cause::DynamicCall);
}

#[test]
fn sql_inventory_and_awaited_loader_binds_only_the_guarded_key() {
    let text = format!(
        r#"{HEADER}{SINK}
[[loader]]
callee = {{ import="./db", name="fetch" }}
returns_row = {{ table="t", key_arg=0 }}
[[sink]]
callee = {{ import="./db",name="query" }}
sql_arg = 0
params_arg = 1
dialect = "sqlite"
[sink.tables.t]
key = "id"
action_for = {{ UPDATE="update" }}
"#
    );
    let ts = format!(
        "{IMPORTS}import {{fetch,query}} from './db';export async function run(u,id){{ const row=await fetch(id);admin(u,id); save(row.id); query('',[]) }}"
    );
    let check = |source: &str| {
        let r = analyze(&text, source);
        assert!(r.coverage.unmodeled_sinks.is_empty());
        let [query, save] = r.obligations.as_slice() else {
            panic!("expected query and save in site order")
        };
        let line = source.lines().nth(1).unwrap();
        let loc = |name| format!("a.ts:2:{}", line.find(name).unwrap() + 1);
        assert_eq!(query.task.obligation.site.callee_hint(), "query");
        assert_eq!(query.at.to_string(), loc("query("));
        unknown(query, Cause::UnsupportedSql);
        assert!(query.taints.is_empty());
        assert_eq!(
            query.task.obligation.stable_requirement.resource_binding,
            "sql-unbound"
        );
        assert_eq!(save.task.obligation.site.callee_hint(), "save");
        assert_eq!(save.at.to_string(), loc("save("));
        assert_ne!(query.task.id, save.task.id);

        let unlisted = source.replace(
            "query('',[])",
            "query('UPDATE unlisted SET value = 1 WHERE id = 2',[])",
        );
        let twin = analyze(&text, &unlisted);
        assert_eq!(twin.coverage.unmodeled_sinks.len(), 1);
        let site = twin.coverage.unmodeled_sinks.first().unwrap();
        assert_eq!(site.site, query.task.obligation.site);
        assert_eq!(site.at, query.at);
        assert_eq!(twin.obligations.len(), 1);
        let explicit = &twin.obligations[0];
        assert_eq!(explicit.at, save.at);
        assert_eq!(explicit.task.id, save.task.id);
        assert_eq!(explicit.task.state, save.task.state);
        assert_eq!(evidence(explicit).fact_origins, evidence(save).fact_origins);
        assert_eq!(evidence(explicit).near_misses, evidence(save).near_misses);
        assert_eq!(evidence(explicit).path_witness, evidence(save).path_witness);
        r.obligations.into_iter().nth(1).unwrap()
    };
    let positive = check(&ts);
    assert_eq!(positive.task.state, PROOF);
    assert!(positive.task.requirement.candidates.contains("id#0"));
    let item = evidence(&positive);
    assert_eq!(item.fact_origins.len(), 1);
    assert_eq!(item.fact_origins.first().unwrap().fact, "Admin(u#0,id#0)");
    assert!(item.path_witness.is_none());

    for (source, guarded) in [
        (ts.replace("await fetch(id)", "fetch(id)"), true),
        (
            ts.replace("run(u,id)", "run(u,id,other)")
                .replace("fetch(id)", "fetch(other)"),
            true,
        ),
        (ts.replace("admin(u,id);", ""), false),
    ] {
        let negative = check(&source);
        assert_eq!(negative.task.state, MISS, "{source}");
        let item = evidence(&negative);
        assert!(item.path_witness.is_some());
        assert!(item.fact_origins.is_empty());
        if guarded {
            assert_eq!(item.near_misses.len(), 1);
            assert_eq!(item.near_misses.first().unwrap().covers, "id#0");
        } else {
            assert!(item.near_misses.is_empty());
        }
    }
}

#[test]
fn hand_built_ir_near_miss_uses_the_live_guard_site() {
    use veryn_core::{
        evidence::Location,
        id::{ContentDigest, SemanticKey, SiteKey, SiteKind},
        ir::{Callee, FunctionBuilder, Instr, InstrRef, Operand::Local, Point, Terminator},
    };
    use veryn_verify::{
        budget::Limits,
        perm::compile::{self, Resource, Sink},
    };
    let path = RepoPath::new("a.ts").unwrap();
    let key = SemanticKey::new(path.clone(), "run", 0).unwrap();
    let mut builder = FunctionBuilder::new(key.clone());
    let user = builder.param("user");
    let covered = builder.param("covered");
    let other = builder.param("other");
    let block = builder.entry();
    let guard = SiteKey::new(key.clone(), SiteKind::Guard, "admin", 0);
    let sink = SiteKey::new(key, SiteKind::Sink, "save", 0);
    let mut points = compile::Locations::new();
    for (i, (site, source, name, args)) in [
        (
            guard.clone(),
            "./auth",
            "admin",
            vec![Local(user), Local(covered)],
        ),
        (sink.clone(), "./db", "save", vec![Local(other)]),
    ]
    .into_iter()
    .enumerate()
    {
        let dst = builder.temp();
        builder.push(
            block,
            Instr::Call {
                dst,
                site,
                callee: Callee::Import {
                    specifier: source.into(),
                    imported_name: name.into(),
                    member_path: vec![],
                },
                args,
            },
        );
        points.insert(
            Point::Instr(InstrRef {
                block,
                index: i as u32,
            }),
            Location::new(
                path.clone(),
                (i as u32 + 4).try_into().unwrap(),
                3u32.try_into().unwrap(),
            ),
        );
    }
    builder.terminate(block, Terminator::Return(None));
    let f = builder.finish().unwrap();
    let p = policy::parse(&format!("{HEADER}{SINK}")).unwrap();
    let sink = Sink {
        at: InstrRef { block, index: 1 },
        site: sink,
        action: "update".into(),
        principal: p.entrypoints()[0].principal.clone(),
        resource: Resource::Argument {
            index: 0,
            field: None,
        },
        opaque_sql: false,
    };
    let check = compile::check(
        &f,
        &p,
        &sink,
        &points,
        ContentDigest::snapshot("ir"),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(check.task.state, MISS);
    let body = check.task.ledger.evidence_log().next().unwrap().body();
    assert_eq!(body.near_misses.len(), 1);
    let miss = body.near_misses.first().unwrap();
    assert_eq!(miss.guard, guard);
    assert_eq!(miss.at.to_string(), "a.ts:4:3");
    assert_eq!(miss.covers, "covered#0");
    assert_eq!(
        body.path_witness
            .as_ref()
            .unwrap()
            .steps
            .last()
            .unwrap()
            .at
            .to_string(),
        "a.ts:5:3"
    );
}

#[test]
fn literal_method_twin_and_original_utf8_columns() {
    let f = run("  other.check(user,ws);\n  save(ws)", "arg:0");
    unknown(&f, Cause::OpaqueCall);
    assert!(
        f.taints
            .iter()
            .any(|t| t.cause == Cause::OpaqueCall && t.at.to_string() == "a.ts:3:3")
    );
    let f = run("/*日*/ save(ws)", "arg:0");
    assert_eq!(f.at.column().get(), "/*日*/ ".len() as u32 + 1);
}

#[test]
fn projected_aliases_invalidate_symmetrically_without_creating_proofs() {
    for path in ["row", "row.info"] {
        for (guarded, target) in [("ws", "p"), ("p", "ws")] {
            for effect in [
                "obj.id=other;",
                "touch(obj);",
                "const box=[obj]; touch(box);",
            ] {
                let access = format!("{guarded}.{path}");
                let change = effect.replace("obj", &format!("{target}.{path}"));
                for (role, guard) in [
                    ("arg:0.id", format!("{access}.id")),
                    ("arg:0", access.clone()),
                ] {
                    let call = format!("admin(user,{guard});");
                    for (selection, reguard, expected) in [
                        ("flag ? ws : other", false, false),
                        ("flag ? ws : other", true, false),
                        ("other", false, true),
                    ] {
                        let again = if reguard { call.as_str() } else { "" };
                        let code =
                            format!("const p={selection}; {call} {change} {again} save({access})");
                        let result = run(&code, role);
                        // D724: a projection read from the heap may be the same
                        // object as another parameter's projection, so a direct
                        // field write through one bumps the other (VN-2 now
                        // covers parameters and non-escaped locals, not
                        // heap-read projections). An opaque call on the sibling
                        // projection may do the same, because both parameters
                        // belong to the caller.
                        let heap_write =
                            selection == "other" && !reguard && effect == "obj.id=other;";
                        if heap_write {
                            if role == "arg:0" {
                                unknown(&result, Cause::UnsupportedConstruct);
                            } else {
                                assert_eq!(result.task.state, MISS, "{role} {code}");
                            }
                            continue;
                        }
                        let given = selection == "other" && !reguard && effect.contains("touch");
                        if given {
                            unknown(&result, Cause::OpaqueCall);
                            // A local object is nothing the caller can reach.
                            let local = format!(
                                "const p={{row:{{info:{{}}}}}}; admin(user,ws.{path}); {} save(ws.{path})",
                                effect.replace("obj", &format!("p.{path}"))
                            );
                            assert_eq!(run(&local, "arg:0").task.state, PROOF, "{local}");
                            continue;
                        }
                        // Under a merged name the change may be one of the checked object, also
                        // for the second check. Behind the write it costs nothing.
                        if reguard {
                            unknown(&result, Cause::ContextUnsupported);
                            let late =
                                format!("const p={selection}; {call} save({access}); {change}");
                            assert_eq!(run(&late, role).task.state, PROOF, "{role} {late}");
                            continue;
                        }
                        assert_eq!(result.task.state == PROOF, expected, "{role} {code}");
                        if !expected && effect.contains("touch") {
                            unknown(&result, Cause::OpaqueCall);
                        }
                    }
                }
            }
        }
    }
    let distinct = run(
        "const p=flag ? ws : other; admin(user,ws.row); save(p.row)",
        "arg:0",
    );
    assert_ne!(distinct.task.state, PROOF);
}

#[test]
fn projected_aliases_survive_a_join_but_do_not_cross_siblings() {
    for op in ["p.row.id=other", "touch(p.row)"] {
        let code = format!("admin(user,ws.row.id); const p=flag ? ws : other; {op}; save(ws.row)");
        assert_ne!(run(&code, "arg:0.id").task.state, PROOF);
    }
    // The caller may pass objects that reach each other, so an opaque call on
    // a projection of another parameter may change the guarded one.
    for op in ["touch(other.row)", "touch(p.different)"] {
        let code = format!("const p=flag ? ws : other; admin(user,ws.row.id); {op}; save(ws.row)");
        unknown(&run(&code, "arg:0.id"), Cause::OpaqueCall);
    }
    // A call on a projection of a local object does not clobber a projection
    // that never escaped.
    for setup in [
        "const p=flag ? ws : other; const o={row:{}}",
        "const o={row:{}}; const p=o",
    ] {
        for op in ["touch(o.row)", "touch({row:1})"] {
            let code = format!("{setup}; admin(user,ws.row.id); {op}; save(ws.row)");
            assert_eq!(run(&code, "arg:0.id").task.state, PROOF, "{code}");
        }
    }
    // D724: a direct field write through a heap-read projection may reach
    // any other heap-read projection, so it bumps the guarded one.
    for op in ["other.row.id=flag", "p.different.id=flag"] {
        let code = format!("const p=flag ? ws : other; admin(user,ws.row.id); {op}; save(ws.row)");
        assert_eq!(run(&code, "arg:0.id").task.state, MISS, "{code}");
    }
}

#[test]
fn changing_the_epoch_does_not_prove_that_a_saved_row_is_distinct() {
    for change in [
        "if(flag) ws.row=other;",
        "const p=flag ? ws : other; p.row=user;",
    ] {
        for (guarded, target) in [("saved", "ws.row"), ("ws.row", "saved")] {
            for effect in [format!("{target}.id=flag;"), format!("touch({target});")] {
                let guard = format!("admin(user,{guarded}.id);");
                let prefix = format!("const saved=ws.row; {change} {guard} {effect}");
                let code = format!("{prefix} save({guarded})");
                assert_ne!(run(&code, "arg:0.id").task.state, PROOF, "{code}");
                let fresh = format!("{prefix} {guard} save({guarded})");
                // The second check is about an object that may have been changed.
                unknown(&run(&fresh, "arg:0.id"), Cause::ContextUnsupported);
                let late =
                    format!("const saved=ws.row; {guard} save({guarded}); {change} {effect}");
                assert_eq!(run(&late, "arg:0.id").task.state, PROOF, "{late}");
            }
        }
    }
}

fn assert_unproven_candidate(f: &Finding) {
    assert_eq!(f.task.state, MISS);
    let item = evidence(f);
    assert!(item.fact_origins.is_empty());
    assert_eq!(
        item.path_witness.as_ref().unwrap().steps.last().unwrap().at,
        f.at
    );
    assert!(item.near_misses.is_empty());
}

#[test]
fn optional_sink_discovery_cannot_authorize_a_call() {
    let text = format!("{HEADER}{SINK}");
    for (import, call, cause) in [
        ("{save}", "save?.(w)", Cause::DynamicCall),
        ("{save as persist}", "persist?.(w)", Cause::DynamicCall),
        ("* as db", "db?.save(w)", Cause::OpaqueCall),
        ("* as db", "db.save?.(w)", Cause::OpaqueCall),
        ("* as db", "db?.['save'](w)", Cause::DynamicCall),
        ("* as db", "db?.save?.(w)", Cause::OpaqueCall),
        ("* as db", "(db?.save)(w)", Cause::DynamicCall),
    ] {
        let source = format!(
            "import {import} from './db'; import {{admin}} from './auth';export function run(u,w){{admin(u,w);\n  {call}}}"
        );
        let f = one(&text, &source);
        unknown_causes(&f, vec![cause, Cause::UnsupportedConstruct]);
        assert_eq!(f.at.to_string(), "a.ts:2:3");
        assert!(
            analyze(&text, &source.replace("./db", "./different"))
                .obligations
                .is_empty()
        );
    }
    for source in [
        "import {save} from './db'; export function run(u,w,save){save?.(w)}",
        "import * as db from './db'; export function run(u,w,key){db?.[key](w)}",
        "import * as db from './db'; export function run(u,w){db?.inner.save(w)}",
        "import {save} from './db'; export function run(u,w){new save(w)}",
    ] {
        assert!(analyze(&text, source).obligations.is_empty());
    }
    let save = run("admin?.(user,ws); save(ws)", "arg:0");
    assert_unproven_candidate(&save);
    assert_eq!(save.at.to_string(), "a.ts:3:19");
    let steps = &evidence(&save).path_witness.as_ref().unwrap().steps;
    // The true arm of the nullish test skips the optional call.
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[0].at.to_string(), "a.ts:3:1");
    assert_eq!(steps[0].note, "branch true");
    assert_eq!(run("admin(user,ws);save(ws)", "arg:0").task.state, PROOF);
}

#[test]
fn optional_call_retains_both_neighbors_and_their_locations() {
    let ts = format!(
        "{IMPORTS}export function run(user,ws,other){{\nsave(ws);save?.(other);save(ws);}}"
    );
    let r = analyze(&format!("{HEADER}{SINK}"), &ts);
    assert_eq!(r.obligations.len(), 3);
    let mut ids = std::collections::BTreeSet::new();
    let mut locations = Vec::new();
    for f in r.obligations {
        if f.at.column().get() == 10 {
            unknown_causes(&f, vec![Cause::DynamicCall, Cause::UnsupportedConstruct]);
        } else {
            assert_unproven_candidate(&f);
        }
        assert!(ids.insert(f.task.id));
        assert_eq!(f.at.line().get(), 3);
        locations.push(f.at.column().get());
    }
    locations.sort();
    assert_eq!(locations, [1, 10, 24]);
}

#[test]
fn protected_empty_catch_keeps_both_saves() {
    let gap = "try {} catch {}";
    let source =
        format!("{IMPORTS}export function run(u,w){{\nadmin(u,w); save(w);\n{gap};\nsave(w)}}");
    let r = analyze(&format!("{HEADER}{SINK}"), &source);
    assert_eq!(r.obligations.len(), 2);
    assert_eq!(r.functions.len(), 1);
    assert_eq!(r.functions[0].coverage, Coverage::Complete);
    for (i, f) in r.obligations.iter().enumerate() {
        assert_eq!(f.task.obligation.site.ordinal(), i as u32);
        assert_eq!(f.at.to_string(), ["a.ts:3:13", "a.ts:5:1"][i]);
        assert_eq!(f.task.state, PROOF);
        assert_eq!(evidence(f).fact_origins.len(), 1);
    }
    assert_ne!(r.obligations[0].task.id, r.obligations[1].task.id);
}

#[test]
fn protected_guard_and_sink_use_different_sides_of_success() {
    for (body, state) in [
        ("try{admin(user,ws)}catch{} save(ws)", MISS),
        ("try{admin(user,ws)}catch{return} save(ws)", PROOF),
        ("try{admin(user,ws);save(ws)}catch{}", PROOF),
        ("try{admin(user,ws);return}catch{save(ws)}", MISS),
        ("admin(user,ws);try{throw ws}catch(e){save(e)}", PROOF),
        ("admin(user,ws);try{throw other}catch(e){save(e)}", MISS),
        ("admin(user,ws);try{throw other}catch(ws){save(ws)}", MISS),
        (
            "admin(user,ws);try{try{throw ws}catch(e){throw e}}catch(e){save(e)}",
            PROOF,
        ),
        (
            "admin(user,ws);try{if(flag)throw ws;throw other}catch(e){save(e)}",
            MISS,
        ),
        (
            "admin(user,ws);try{if(flag)throw ws;throw ws}catch(e){save(e)}",
            PROOF,
        ),
        (
            "admin(user,ws);try{ws=admin(user,other)}catch{save(ws)}",
            PROOF,
        ),
        (
            "admin(user,ws);try{admin(user,ws=other)}catch{save(ws)}",
            MISS,
        ),
        (
            "admin(user,ws);try{admin(user,ws);ws=other;admin(user,ws)}catch{save(ws)}",
            MISS,
        ),
        (
            "try{while(flag){admin(user,ws);break}}catch{return} save(ws)",
            MISS,
        ),
    ] {
        let f = run(body, "arg:0");
        assert_eq!(f.task.state, state, "{body}");
        assert_eq!(evidence(&f).path_witness.is_some(), state == MISS, "{body}");
        assert_eq!(
            !evidence(&f).fact_origins.is_empty(),
            state == PROOF,
            "{body}"
        );
    }
}

// A proof that survives a call-only catch must come from the guard before
// the try (line 3, column 1, first admin site) and never from the payload.
fn pre_try_proof(f: &Finding, body: &str) {
    assert_eq!(f.task.state, PROOF, "{body}");
    assert_eq!(
        f.task.requirement.candidates,
        ["ws#0".into()].into(),
        "{body}"
    );
    let item = evidence(f);
    assert!(item.unknown_causes.is_empty(), "{body}");
    assert!(item.path_witness.is_none(), "{body}");
    assert_eq!(item.fact_origins.len(), 1, "{body}");
    let origin = item.fact_origins.first().unwrap();
    assert_eq!(origin.at.to_string(), "a.ts:3:1", "{body}");
    assert_eq!(origin.site.callee_hint(), "admin", "{body}");
    assert_eq!(origin.site.ordinal(), 0, "{body}");
}

#[test]
fn protected_missing_payload_cannot_authorize_a_read_or_capture() {
    // When only calls can throw, the payload is an opaque value: it never
    // equals a guarded value, so reading it stays a candidate, and a
    // capture that is never called does not touch the guarded binding.
    for (body, state) in [
        ("try{admin(user,ws)}catch(e){save(e)}", MISS),
        ("try{admin(user,ws)}catch(e){const f=()=>e;save(ws)}", PROOF),
    ] {
        let f = run(&format!("admin(user,ws);{body}"), "arg:0");
        assert_eq!(f.task.state, state, "{body}");
        if state == PROOF {
            pre_try_proof(&f, body);
        }
    }
    for body in [
        "try{if(flag)throw ws;admin(user,ws)}catch(e){save(e)}",
        "try{throw admin(user,ws)}catch(e){save(e)}",
        "try{admin(user,ws)}catch({message}){save(ws)}",
    ] {
        unknown(
            &run(&format!("admin(user,ws);{body}"), "arg:0"),
            Cause::UnsupportedConstruct,
        );
    }
    unknown(
        &run(
            "try{admin(user,ws);eval('')}catch{admin(user,ws)}save(ws)",
            "arg:0",
        ),
        Cause::DynamicCall,
    );
}

#[test]
fn protected_phi_selection_needs_a_common_fact() {
    for body in [
        "admin(user,ws);try{admin(user,other);ws=other;admin(user,ws)}catch{save(ws)}",
        "admin(user,ws);if(flag){admin(user,other);ws=other}save(ws)",
    ] {
        let f = run(body, "arg:0");
        unknown(&f, Cause::UnsupportedConstruct);
        let phi = if body.contains("try") {
            "phi(ws)@b2"
        } else {
            "phi(ws)@b3"
        };
        assert_eq!(f.task.requirement.candidates, [phi.into()].into());
        let source = format!("{IMPORTS}export function run(user,ws,other,flag){{{body}}}");
        let out = protected_lower(&source);
        let function = &out.module.functions()[0];
        let policy = policy::parse(&format!("{HEADER}{SINK}")).unwrap();
        let vn = veryn_verify::perm::must::analyze(function, &policy, Default::default())
            .unwrap()
            .values;
        let inputs = &function
            .block_ids()
            .flat_map(|b| &vn.block(b).unwrap().phis)
            .find(|p| vn.label(p.value) == phi)
            .unwrap()
            .inputs;
        assert_eq!(inputs.len(), 2);
        assert_eq!(
            inputs
                .iter()
                .map(|i| vn.label(i.value))
                .collect::<std::collections::BTreeSet<_>>(),
            ["ws#0", "other#0"].into()
        );
        if body.contains("try") {
            assert_eq!(
                inputs
                    .iter()
                    .map(|i| (i.from, i.failure, vn.label(i.value)))
                    .collect::<Vec<_>>(),
                [
                    (Some(function.entry()), Some(1), "ws#0"),
                    (Some(function.entry()), Some(3), "other#0")
                ]
            );
        }
    }
    for body in [
        "admin(user,ws);try{admin(user,other);ws=ws;admin(user,ws)}catch{save(ws)}",
        "admin(user,ws);if(flag){admin(user,other);ws=ws}save(ws)",
    ] {
        let f = run(body, "arg:0");
        assert_eq!(f.task.state, PROOF);
        assert_eq!(f.task.requirement.candidates, ["ws#0".into()].into());
        let origins = &evidence(&f).fact_origins;
        assert_eq!(origins.len(), 1);
        let origin = origins.first().unwrap();
        assert_eq!(origin.at.to_string(), "a.ts:3:1");
        assert_eq!(origin.site.callee_hint(), "admin");
        assert_eq!(origin.site.ordinal(), 0);
    }
}

fn protected_lower(source: &str) -> veryn_lang::ts::lower::Lowered {
    use veryn_core::id::SiteKind;
    veryn_lang::ts::lower::file(
        &RepoPath::new("a.ts").unwrap(),
        source.as_bytes(),
        |c| match c.site.callee_hint() {
            "admin" => SiteKind::Guard,
            "save" => SiteKind::Sink,
            _ => SiteKind::Call,
        },
    )
    .unwrap()
}

#[test]
fn protected_linear_budget_counts_every_call_and_stored_terminator() {
    use veryn_verify::{budget::Budget, perm::must};
    let policy = policy::parse(&format!("{HEADER}{SINK}")).unwrap();
    for n in [8, 9, 64] {
        let calls = "admin(user,ws);".repeat(n);
        for (body, blocks) in [(calls.clone(), 1), (format!("try{{{calls}}}catch{{}}"), 4)] {
            let out = protected_lower(&format!("{IMPORTS}export function run(user,ws){{{body}}}"));
            let f = &out.module.functions()[0];
            assert_eq!(f.blocks().len(), blocks);
            let analyze = |max_transfers_per_fn| {
                must::analyze(
                    f,
                    &policy,
                    Budget {
                        max_transfers_per_fn,
                    },
                )
            };
            let analysis = analyze(n + blocks).unwrap();
            assert_eq!(analysis.values.rounds(), 2);
            assert_eq!(analyze(n + blocks - 1).unwrap_err(), Cause::BudgetExceeded);
        }
    }
}

#[test]
fn protected_nested_argument_fails_before_outer_guard_and_await_keeps_old_slot() {
    let nested = run("try{admin(user,admin(user,ws))}catch{save(ws)}", "arg:0");
    assert_eq!(nested.task.state, MISS);
    let steps = &evidence(&nested).path_witness.as_ref().unwrap().steps;
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[0].note, "completion unwind");
    assert_eq!(steps[0].at.to_string(), "a.ts:3:16");
    assert_eq!(steps[1].note, "no derivation for ws#0");
    assert_eq!(steps[1].at, nested.at);
    for (target, state) in [("ws", PROOF), ("other", MISS)] {
        let source = format!(
            "{IMPORTS}export async function run(user,ws,other,p){{admin(user,{target});try{{ws=await p}}catch{{save(ws)}}}}"
        );
        let f = one(&format!("{HEADER}{SINK}"), &source);
        assert_eq!(f.task.state, state);
        assert_eq!(f.task.requirement.resource.as_deref(), Some("ws#0"));
    }
}

#[test]
fn protected_failure_neither_grants_nor_reenters_a_catch() {
    // A synthetic grant on unwind would make the first case agree with
    // the explicit regrant. A spurious handler entry would lose the last proof.
    for (body, state) in [
        ("try{admin(user,ws)}catch{}save(ws)", MISS),
        ("try{admin(user,ws)}catch{admin(user,ws)}save(ws)", PROOF),
        ("try{admin(user,ws)}catch{admin(user,other)}save(ws)", MISS),
        ("try{throw ws}catch{ws=other}save(ws)", MISS),
        ("admin(user,ws);try{throw ws}catch{ws=other}save(ws)", MISS),
        ("admin(user,ws);try{}catch{ws=other}save(ws)", PROOF),
    ] {
        let f = run(body, "arg:0");
        assert_eq!(f.task.state, state, "{body}");
    }
}

#[test]
fn protected_catch_var_never_inherits_a_hoisted_value() {
    // A call-only payload is opaque: a hoisted `var` never hands it the
    // earlier value, so these end as candidates (or the usual unknown-call
    // result), never as a proof of the payload.
    for (body, state) in [
        (
            "let v;admin(user,v);try{admin(user,other)}catch(e){var e;save(e)}",
            MISS,
        ),
        (
            "let v;admin(user,v);try{admin(user,other)}catch(e){save(e);var e=ws;}",
            MISS,
        ),
        (
            "let v;admin(user,v);try{admin(user,other)}catch(e){if(flag){var e;}save(e)}",
            MISS,
        ),
        (
            "let v;admin(user,v);try{admin(user,other)}catch(e){for(var e;flag;){break}save(e)}",
            MISS,
        ),
        (
            "let v;admin(user,v);try{admin(user,other)}catch(e){try{throw ws}catch(e){var e=ws}save(e)}",
            MISS,
        ),
        (
            "let v;admin(user,v);try{admin(user,other)}catch(e){var e;const f=()=>e;save(e)}",
            MISS,
        ),
        (
            "admin(user,ws);try{admin(user,other)}catch(e){try{e=admin(user,ws)}catch{save(e)}}",
            MISS,
        ),
        (
            "admin(user,ws);try{admin(user,other)}catch(e){try{admin(user,other);e=ws;admin(user,ws)}catch{save(e)}}",
            MISS,
        ),
        (
            "admin(user,undefined);try{admin(user,other)}catch(e){var e;save(e)}",
            MISS,
        ),
        (
            "try{admin(user,other)}catch(e){var e;admin(user,e);save(undefined)}",
            MISS,
        ),
        (
            "admin(user,undefined);try{admin(user,other)}catch(e){{var e}save(e)}",
            MISS,
        ),
        (
            "admin(user,undefined);try{admin(user,other)}catch(e){for(var e;flag;){save(e)}}",
            MISS,
        ),
        (
            "admin(user,ws);try{admin(user,other)}catch(e){var e;const f=()=>e;save(ws)}",
            PROOF,
        ),
        (
            "admin(user,ws);try{admin(user,other)}catch(ws){var ws;save(ws)}",
            MISS,
        ),
        (
            "admin(user,ws);try{admin(user,other)}catch(e){var e=e;save(e)}",
            MISS,
        ),
        (
            // The thrown value may hold a caller object, so calling it may
            // change `ws`. A call that is given nothing keeps the proof.
            "admin(user,ws);try{admin(user,other)}catch(k){k();var k=()=>ws;save(ws)}",
            TaskState::Unknown(vec![Cause::DynamicCall]),
        ),
        (
            "admin(user,ws);try{admin(user,other)}catch(k){touch();var k=()=>ws;save(ws)}",
            PROOF,
        ),
        (
            "admin(user,ws);try{admin(user,other)}catch(k){if(flag){var k=()=>ws;}k();save(ws)}",
            TaskState::Unknown(vec![Cause::DynamicCall]),
        ),
        (
            "admin(user,ws);try{admin(user,other)}catch(e){if(flag){var e=ws}save(e)}",
            MISS,
        ),
        (
            "admin(user,ws);try{admin(user,other)}catch(e){if(flag)e=ws;else save(e)}",
            MISS,
        ),
        (
            "admin(user,ws);try{admin(user,other)}catch(e){if(flag)e=ws;const f=()=>e;save(ws)}",
            PROOF,
        ),
    ] {
        let f = run(body, "arg:0");
        assert_eq!(f.task.state, state, "{body}");
        if state == PROOF {
            pre_try_proof(&f, body);
        }
    }
    for body in [
        "admin(user,undefined);try{admin(user,other)}catch(e){for(var e of ws){}save(e)}",
        "admin(user,ws);try{if(flag)throw ws;admin(user,other)}catch(e){var e;save(e)}",
        "admin(user,ws);try{if(flag)throw ws;admin(user,other)}catch(k){k();var k=()=>ws;save(ws)}",
    ] {
        let f = run(body, "arg:0");
        assert_eq!(
            f.task.state,
            TaskState::Unknown(vec![Cause::UnsupportedConstruct]),
            "{body}"
        );
        unknown(&f, Cause::UnsupportedConstruct);
    }
}

#[test]
fn protected_catch_var_writes_only_the_inner_binding() {
    for (body, state) in [
        ("try{throw ws}catch(e){var e;save(e)}", PROOF),
        ("try{throw ws}catch(e){var e;}save(e)", MISS),
        ("try{throw other}catch(e){var e=ws;}save(e)", MISS),
        ("var e=other;try{throw ws}catch(e){var e=ws;}save(e)", MISS),
        (
            "var e=ws;try{throw other}catch(e){var e=other;}save(e)",
            PROOF,
        ),
        (
            "try{admin(user,other)}catch(e){if(flag){var e=ws;}else{return}save(e)}",
            PROOF,
        ),
        (
            "try{admin(user,other)}catch(e){if(flag){var e=ws;}else{var e=ws;}save(e)}",
            PROOF,
        ),
        (
            "try{throw ws}catch(e){try{admin(user,other)}catch(e){var e=other}save(e)}",
            PROOF,
        ),
        (
            "try{throw other}catch(e){try{throw ws}catch(e){var e=ws}save(e)}",
            MISS,
        ),
        (
            "try{admin(user,other)}catch(e){e=ws;try{admin(user,other)}catch{save(e)}}",
            PROOF,
        ),
        ("try{throw other}catch(ws){var ws;save(ws)}", MISS),
        ("try{admin(user,other)}catch(e){var e;save(ws)}", PROOF),
        ("try{admin(user,other)}catch(e){var e=ws;save(e)}", PROOF),
        ("try{admin(user,other)}catch(e){var e=other;save(e)}", MISS),
        ("try{admin(user,other)}catch(e){var e;e=ws;save(e)}", PROOF),
        (
            "try{admin(user,other)}catch(e){if(flag)e=ws;else e=ws;save(e)}",
            PROOF,
        ),
        (
            "try{admin(user,other)}catch(ws){var ws=other}save(ws)",
            PROOF,
        ),
        ("try{throw other}catch(ws){var ws}save(ws)", PROOF),
        ("try{admin(user,other)}catch(e){var e=ws}save(e)", MISS),
        (
            "try{admin(user,other)}catch(e){var e;{let e=ws;save(e)}}",
            PROOF,
        ),
        (
            "try{admin(user,other)}catch(e){for(var e=ws;flag;){save(e)}}",
            PROOF,
        ),
        (
            "try{admin(user,other)}catch(e){var e;try{throw ws}catch(e){var e;save(e)}}",
            PROOF,
        ),
    ] {
        let f = run(&format!("admin(user,ws);{body}"), "arg:0");
        assert_eq!(f.task.state, state, "{body}");
    }
}
