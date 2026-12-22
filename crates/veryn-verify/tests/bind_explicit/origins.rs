//! Compare policy matches at the same indexed sites with different local bindings.
use super::*;
use veryn_core::id::SiteKind;

fn rules() -> String {
    format!("{HEADER}{SINK}").replace("export = \"run\"", "symbol = \"N::run\"")
}

/// `id` is a row of a declared loader.
fn input(imports: &str, member: &str, body: &str) -> String {
    format!(
        "{imports} import {{row}} from './rows';\nnamespace N {{export const {member}=1}}\n\
         namespace N {{export async function run(u,key,xs,other){{const id=await row(key);\n  {body}\n}}}}"
    )
}

/// `id` is a key that the caller gave, for the tests that load or bind by it.
fn key_input(imports: &str, member: &str, body: &str) -> String {
    format!(
        "{imports}\nnamespace N {{export const {member}=1}}\n\
         namespace N {{export async function run(u,id,xs,other){{\n  {body}\n}}}}"
    )
}

fn established(f: &Finding, at: &str) {
    assert_eq!(f.task.state, PROOF);
    let ev = evidence(f);
    assert!(ev.unknown_causes.is_empty() && ev.path_witness.is_none());
    assert_eq!(ev.fact_origins.len(), 1);
    let guard = ev.fact_origins.first().unwrap();
    assert_eq!(guard.site.kind(), SiteKind::Guard);
    assert_eq!(guard.site.callee_hint(), "admin");
    assert_eq!(guard.site.ordinal(), 0);
    assert_eq!(guard.at.to_string(), at);
    assert_eq!(guard.fact, "Admin(u#0,id#0)");
}

#[test]
fn guard_requires_a_visible_binding_in_both_namespace_orders() {
    for (import, guard, method) in [
        ("{admin as g}", "g", false),
        ("* as g", "(g!).admin", false),
        ("{auth as g}", "(g as any).admin", true),
        ("* as g", "((g!).auth as any).admin", true),
    ] {
        let mut policy = rules().replace("N::run", "N::A::run");
        if method {
            policy = policy.replace("name = \"admin\"", "name = \"auth\", method = \"admin\"");
        }
        let imports = format!(
            "import {import} from './auth'; import {{save}} from './db'; import {{row}} from './rows';"
        );
        let usage = format!(
            "namespace N.A {{export async function run(u,key){{const id=await row(key);\n  {guard}(u,id);\n  save(id);\n}}}}"
        );
        for decl in [
            "namespace N.A {export const g=1}",
            "namespace X.C {export const g=1} namespace N {export import A=X.C}",
        ] {
            for reverse in [false, true] {
                let src = if reverse {
                    format!("{imports}\n{usage}\n{decl}")
                } else {
                    format!("{imports}\n{decl}\n{usage}")
                };
                let guard_at = if reverse { "a.ts:3:3" } else { "a.ts:4:3" };
                let good = one(&policy, &src.replace("const g", "const h"));
                established(&good, guard_at);
                let bad = one(&policy, &src);
                unknown(&bad, Cause::OpaqueCall);
                assert_eq!(bad.task.id, good.task.id);
                assert_eq!(bad.task.obligation.site.kind(), SiteKind::Sink);
                assert_eq!(bad.at, good.at);
                assert_eq!(
                    bad.at.to_string(),
                    if reverse { "a.ts:4:3" } else { "a.ts:5:3" }
                );
                assert!(bad.taints.iter().any(|t| t.cause == Cause::OpaqueCall
                    && t.at.to_string() == guard_at
                    && t.site.as_ref().is_some_and(|s| s.kind() == SiteKind::Guard)));
                assert!(
                    analyze(&policy.replace("./db", "./other"), &src)
                        .obligations
                        .is_empty()
                );
            }
        }
    }
}

#[test]
fn unproved_imports_with_the_same_export_cannot_borrow_a_guard() {
    for import in [
        "import {admin as g} from './auth' with {};",
        "import {admin as g} from './auth'; var g=0;",
        "import {admin as g} from './auth'; namespace g {export const x=0}",
    ] {
        let imports =
            format!("{import} import {{admin as ok}} from './auth'; import {{save}} from './db';");
        let src = input(&imports, "h", "g(u,id);\n  save(id)");
        let bad = one(&rules(), &src);
        unknown(&bad, Cause::OpaqueCall);
        let good = one(&rules(), &src.replace("g(u,id)", "ok(u,id)"));
        established(&good, "a.ts:4:3");
        assert_eq!(good.task.id, bad.task.id);
    }
}

#[test]
fn sink_origin_is_required_even_for_an_exact_slot_before_a_spread() {
    for (import, target, method) in [
        ("{save as g}", "g", false),
        ("* as g", "g.save", false),
        ("{db as g}", "g.save", true),
        ("* as g", "((g!).db as any).save", true),
    ] {
        let imports = format!("import {{admin}} from './auth'; import {import} from './db';");
        let mut policy = rules();
        if method {
            policy = policy.replace("name = \"save\"", "name = \"db\", method = \"save\"");
        }
        for args in ["id", "id,1", "id,...[1]", "id,...xs", "...xs,id"] {
            let body = format!("admin(u,id);\n  {target}({args})");
            let clean = one(&policy, &input(&imports, "h", &body));
            let shadow = one(&policy, &input(&imports, "g", &body));
            assert_eq!(clean.task.id, shadow.task.id);
            assert_eq!(clean.at, shadow.at);
            assert_eq!(shadow.at.to_string(), "a.ts:5:3");
            assert_eq!(
                shadow.task.obligation.stable_requirement.resource_binding,
                "arg-role:arg:0"
            );
            assert!(shadow.task.requirement.candidates.is_empty());
            let mut causes = vec![Cause::OpaqueCall];
            if args.starts_with("...") {
                unknown(&clean, Cause::UnboundResource);
                causes.push(Cause::UnboundResource);
            } else if args == "id,...xs" {
                // Reading the elements of `xs` gives it away before the save
                // runs, and it may reach `id`.
                // The shadowed call is Unknown either way and gains no cause.
                unknown(&clean, Cause::UnsupportedConstruct);
            } else if args == "id,...[1]" {
                // The price: a spread between the check and the write counts as a call, also
                // over a local array. A plain second argument keeps the proof.
                unknown(&clean, Cause::MayMutation);
            } else {
                established(&clean, "a.ts:4:3");
            }
            assert_eq!(
                evidence(&shadow).unknown_causes,
                causes.iter().copied().collect()
            );
            assert_eq!(shadow.task.state, TaskState::Unknown(causes));
            assert!(evidence(&shadow).fact_origins.is_empty());
            assert!(evidence(&shadow).path_witness.is_none());
        }
    }
}

#[test]
fn discovery_survives_unreachable_optional_and_computed_calls() {
    let imports = "import {admin} from './auth'; import * as g from './db';";
    for member in ["g", "h"] {
        for (prefix, sink, cause, hint) in [
            ("return;", "g.save(id)", Cause::UnsupportedConstruct, "save"),
            ("", "g.save?.(id)", Cause::UnsupportedConstruct, "<dynamic>"),
            ("", "g['save'](id,...xs)", Cause::DynamicCall, "save"),
        ] {
            let src = input(imports, member, &format!("admin(u,id);{prefix}\n  {sink}"));
            let f = one(&rules(), &src);
            unknown_causes(
                &f,
                if sink == "g.save?.(id)" {
                    vec![Cause::OpaqueCall, Cause::UnsupportedConstruct]
                } else {
                    vec![cause]
                },
            );
            assert_eq!(f.at.to_string(), "a.ts:5:3");
            let site = &f.task.obligation.site;
            assert_eq!(site.callee_hint(), hint);
            assert_eq!(site.kind(), SiteKind::Sink);
            let out = veryn_lang::ts::lower::file(
                &RepoPath::new("a.ts").unwrap(),
                src.as_bytes(),
                |_| SiteKind::Sink,
            )
            .unwrap();
            // The load comes first, then the guard.
            let call = &out.symbols.calls[2];
            assert_eq!(&call.site, site);
            let target = if sink.contains("?.") {
                assert!(call.resolved.is_none());
                &call.optional_import
            } else {
                assert!(call.optional_import.is_none());
                &call.resolved
            };
            assert_eq!(
                target,
                &Some(veryn_core::ir::Callee::Import {
                    specifier: "./db".into(),
                    imported_name: "save".into(),
                    member_path: vec![],
                })
            );
        }
    }
}

#[test]
fn shadowed_non_guards_lose_purity_without_killing_unrelated_facts() {
    for pure in [true, false] {
        let policy = format!(
            "{}\n[[non_guard]]\ncallee={{import='./auth',name='helper'}}\npure={pure}\n",
            rules()
        );
        let imports = "import {admin,helper as g} from './auth'; import {save} from './db';";
        for member in ["g", "h"] {
            let trusted = pure && member == "h";
            // Before an awaited check only a pure call that is given nothing of the caller
            // costs nothing.
            let src = input(imports, member, "g({});\n  await admin(u,id);\n  save(id)");
            let before = one(&policy, &src);
            if trusted {
                established(&before, "a.ts:5:9");
            } else {
                unknown(&before, Cause::MayMutation);
            }
            let unchecked = one(&policy, &src.replace("await admin(u,id)", "0"));
            assert_ne!(unchecked.task.state, PROOF);
            // Between the check and the write every call costs the proof, also a pure one that
            // is given a local object. The cause still tells the shadowed call apart when it is
            // given the row or an object of the caller, which it may change.
            for given in ["id", "other", "{}"] {
                let body = format!("admin(u,id);\n  g({given});\n  save(id)");
                let f = one(&policy, &input(imports, member, &body));
                let cause = if member == "g" && given != "{}" {
                    Cause::OpaqueCall
                } else {
                    Cause::MayMutation
                };
                unknown(&f, cause);
                if given == "id" && !trusted {
                    assert!(
                        f.taints
                            .iter()
                            .any(|t| t.cause == cause && t.at.to_string() == "a.ts:5:3")
                    );
                }
            }
        }
    }
}

const DATABASE: &str = r#"
[[loader]]
callee={import="./db",name="fetch"}
returns_row={table="workspaces",key_arg=0}
[[sink]]
callee={import="./db",name="query"}
sql_arg=0
params_arg=1
dialect="sqlite"
[sink.tables.workspaces]
key="id"
action_for={UPDATE="update"}
"#;

#[test]
fn only_verified_loaders_contribute_keys_or_shifted_slot_diagnostics() {
    let policy = format!("{}{DATABASE}", rules());
    let imports = "import {admin} from './auth'; import {fetch as g,query} from './db';";
    // The statement names the table of the loader, so a check of the load key covers `a.id`.
    let write = "query(\"UPDATE workspaces SET name='new' WHERE id=?\",[a.id])";
    for args in ["id", "id,...xs", "...xs,id"] {
        let body = format!("const a=await g({args});\n  admin(u,id);\n  {write}");
        let good = one(&policy, &key_input(imports, "h", &body));
        let bad = one(&policy, &key_input(imports, "g", &body));
        assert_eq!(bad.task.id, good.task.id);
        match args {
            "id" => {
                established(&good, "a.ts:5:3");
                assert!(good.task.requirement.candidates.contains("id#0"));
            }
            // The spread reads `xs`, a parameter, through code that may change `id`.
            "id,...xs" => {
                unknown_causes(&good, vec![Cause::OpaqueCall, Cause::UnsupportedConstruct]);
            }
            _ => unknown_causes(
                &good,
                vec![
                    Cause::OpaqueCall,
                    Cause::UnboundResource,
                    Cause::UnsupportedConstruct,
                ],
            ),
        }
        // The unverified loader is given `id`, so it may change what `id` holds
        // and the missing link is no longer certain.
        assert!(
            matches!(&bad.task.state, TaskState::Unknown(causes) if causes.contains(&Cause::OpaqueCall))
        );
        // The key of the load is no candidate. After a spread the object is none either.
        let own: std::collections::BTreeSet<String> = ["a#0".into(), "a#0.id@0".into()].into();
        if args != "id" {
            assert_eq!(bad.task.requirement.candidates, ["a#0.id@0".into()].into());
        } else {
            assert_eq!(bad.task.requirement.candidates, own);
        }
        assert!(evidence(&bad).fact_origins.is_empty());
        // Given nothing of the caller, it still contributes no key.
        let local = format!("const a=await g({{}});\n  admin(u,id);\n  {write}");
        let local = one(&policy, &key_input(imports, "g", &local));
        assert_eq!(local.task.state, MISS);
        assert_eq!(local.task.requirement.candidates, own);
        assert!(local.taints.is_empty());
        assert!(evidence(&local).fact_origins.is_empty());
        assert!(evidence(&local).path_witness.is_some());
        assert_eq!(evidence(&local).near_misses.len(), 1);
        assert_eq!(evidence(&local).near_misses.first().unwrap().covers, "id#0");
        // Only a definite candidate has a witness path and near misses.
        assert!(evidence(&bad).path_witness.is_none());
        assert!(evidence(&bad).near_misses.is_empty());
    }
}

#[test]
fn sql_binding_retains_action_and_slot_without_trusting_a_shadowed_call() {
    let policy = format!("{}{DATABASE}", rules());
    let imports = "import {admin} from './auth'; import {query as g} from './db';";
    let sql = "\"UPDATE workspaces SET name='new' WHERE id=?\"";
    for (args, shifted, trailing) in [
        (format!("{sql},[id]"), false, false),
        (format!("{sql},[id],...xs"), false, true),
        (format!("{sql},...xs,[id]"), true, false),
    ] {
        let body = format!("admin(u,id);\n  g({args})");
        let good = one(&policy, &key_input(imports, "h", &body));
        let bad = one(&policy, &key_input(imports, "g", &body));
        assert_eq!(good.task.id, bad.task.id);
        assert_eq!(bad.at.to_string(), "a.ts:5:3");
        let stable = &bad.task.obligation.stable_requirement;
        assert_eq!(stable.resource_binding, "sql-key:workspaces.id<-$1");
        assert_eq!(stable.action, "update");
        assert!(bad.task.requirement.candidates.is_empty());
        assert!(evidence(&bad).fact_origins.is_empty());
        if shifted {
            unknown(&good, Cause::UnboundResource);
            assert_eq!(
                bad.task.state,
                TaskState::Unknown(vec![Cause::OpaqueCall, Cause::UnboundResource])
            );
        } else {
            unknown(&bad, Cause::OpaqueCall);
            if trailing {
                unknown(&good, Cause::OpaqueCall);
            } else {
                established(&good, "a.ts:4:3");
            }
        }
    }
}
