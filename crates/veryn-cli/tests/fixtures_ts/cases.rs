//! Expectations come from the source, policy and handwritten fixture intent.
//! Coordinates are one-based UTF-8 byte columns.
use super::wire::*;
use veryn_core::{
    fact::PredicateKind,
    id::{RepoPath, SemanticKey, SiteKey, SiteKind},
    task::{Obligation, StableRequirement},
};

const FILE: &str = "src/workspace.ts";
const ENTRY: &str = "updateWorkspace";
const PROOF: &str = "EstablishedUnderModel";
const MISS: &str = "StaticCandidate";
const SQL_KEY: &str = "sql-key:workspaces.id<-$2";
const WS: &str = "ws#0.id@0";

fn at(pos: &str) -> String {
    format!("{FILE}:{pos}")
}
fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn outcome(name: &str) -> (&'static str, &'static str) {
    match name {
        "f01_login_vs_admin" | "fwr_wrong_row" => (MISS, "6:9"),
        "f02_reassign_invalidates" | "fwr_via_loader" => (MISS, "8:9"),
        "f02_variant_non_guard" => (MISS, "5:9"),
        "f06_rebind_cold_v2" => (MISS, "6:9"),
        "f03_alt_branch_join" => (PROOF, "9:9"),
        "f03_alt_branch_join_edit" => (PROOF, "10:9"),
        "f03_twin" => (MISS, "9:9"),
        "f06_rebind_cold_v1" => (PROOF, "6:9"),
        "f02_variant_loader_receives_principal"
        | "u_loader_receives_principal"
        | "u_opaque_call" => ("OpaqueCall", "5:9"),
        "u_context_unsupported" => ("ContextUnsupported", "6:9"),
        "u_dynamic_call" => ("DynamicCall", "5:9"),
        "u_interprocedural_not_supported" => ("InterproceduralNotSupported", "4:9"),
        "u_top_level" => ("InterproceduralNotSupported", "3:1"),
        "u_unbound_resource" => ("UnboundResource", "4:9"),
        "u_unmodeled_decorator" => ("UnmodeledDecorator", "5:11"),
        "u_unresolved_sql_concat" | "u_unresolved_sql_template" => ("UnresolvedSql", "4:9"),
        "u_unresolved_sql_variable" => ("UnresolvedSql", "5:9"),
        "u_unsupported_construct" => ("UnsupportedConstruct", "4:9"),
        "u_unsupported_sql_empty"
        | "u_unsupported_sql_extra"
        | "u_unsupported_sql_join"
        | "u_unsupported_sql_multiple"
        | "u_unsupported_sql_or"
        | "u_unsupported_sql_short"
        | "u_unsupported_sql_subquery" => ("UnsupportedSql", "4:9"),
        _ => panic!("no expected obligation for {name}"),
    }
}

pub fn files(name: &str) -> Vec<String> {
    let mut files = match name {
        "f06_rebind_cold_v1" | "f06_rebind_cold_v2" => {
            strings(&["src/admin.ts", "src/db.ts", "src/login.ts"])
        }
        "f03_alt_branch_join"
        | "f03_alt_branch_join_edit"
        | "f03_twin"
        | "cp01_workspace_family" => strings(&["src/auth.ts", "src/db.ts"]),
        _ => vec![],
    };
    files.push(FILE.into());
    if name.starts_with("u_parse_error_") {
        files.push("src/z.ts".into());
    }
    files
}

fn root(name: &str) -> Key {
    key(
        FILE,
        match name {
            "u_interprocedural_not_supported" => "helper",
            "u_top_level" => "<module>",
            "u_unmodeled_decorator" => "Workspace::updateWorkspace",
            _ => ENTRY,
        },
    )
}

pub fn coverage(name: &str, doc: &Document) {
    let mut inventory = Inventory {
        files: files(name),
        skipped_files: vec![],
        excluded_dirs: vec![],
        unmodeled_sinks: vec![],
        unknown_functions: vec![],
    };
    let mut functions = Vec::new();
    let mut complete = |file: &str, symbol: &str| {
        functions.push(Function {
            key: key(file, symbol),
            coverage: "Complete".into(),
        })
    };
    let mut diagnostics = vec![];
    let root = root(name);
    let mut status = "Complete";
    if name.starts_with("f03_") {
        for s in [
            "requireLogin",
            "requireServiceWrite",
            "requireWorkspaceAdmin",
        ] {
            complete("src/auth.ts", s);
        }
    }
    if name.starts_with("f06_") {
        complete("src/admin.ts", "check");
    }
    if name.starts_with("f03_") || name.starts_with("f06_") {
        complete("src/db.ts", "db::loadWorkspace");
        complete("src/db.ts", "db::query");
    }
    if name.starts_with("f06_") {
        complete("src/login.ts", "check");
    }
    if name.starts_with("u_parse_error_") {
        complete("src/z.ts", "healthy");
        diagnostics.push(Diagnostic {
            path: FILE.into(),
            function: None,
            at: None,
            cause: "ParseError".into(),
        });
    } else {
        if name == "coverage_unlisted" {
            inventory.unmodeled_sinks.push(Unmodeled {
                site: site(&root, "sink", "query"),
                at: at("4:9"),
            });
        }
        if matches!(name, "u_top_level" | "u_interprocedural_not_supported") {
            complete(FILE, ENTRY);
        }
        let diagnostic = match name {
            "u_dynamic_call" => Some(("DynamicCall", "4:9")),
            "u_unbound_resource" => Some(("UnsupportedConstruct", "4:74")),
            "u_unresolved_sql_concat" | "u_unresolved_sql_template" => {
                Some(("UnsupportedConstruct", "4:18"))
            }
            "u_unsupported_construct" => Some(("UnsupportedConstruct", "2:8")),
            "u_unmodeled_decorator" => Some(("UnmodeledDecorator", "3:3")),
            _ => None,
        };
        if let Some((cause, pos)) = diagnostic {
            status = if cause == "UnmodeledDecorator" {
                inventory.unknown_functions.push(root.clone());
                "Unknown"
            } else {
                "Partial"
            };
            diagnostics.push(Diagnostic {
                path: FILE.into(),
                function: Some(root.clone()),
                at: Some(at(pos)),
                cause: cause.into(),
            });
        }
        functions.push(Function {
            key: root,
            coverage: status.into(),
        });
    }
    functions.sort_by(|a, b| {
        a.key
            .repo_path
            .cmp(&b.key.repo_path)
            .then_with(|| a.key.qualified_symbol.cmp(&b.key.qualified_symbol))
    });
    assert_eq!(doc.functions, functions, "{name}");
    assert_eq!(doc.coverage, inventory, "{name}");
    assert_eq!(doc.unknowns, diagnostics, "{name}");
}

fn requirements(name: &str) -> (Stable, Need) {
    let (action, binding) = match name {
        "u_unsupported_sql_subquery" | "u_unsupported_sql_or" => ("update", "sql-unbound"),
        "u_unsupported_sql_join"
        | "u_unsupported_sql_multiple"
        | "u_unsupported_sql_empty"
        | "u_unresolved_sql_template"
        | "u_unresolved_sql_concat"
        | "u_unresolved_sql_variable"
        | "u_unsupported_construct"
        | "u_unmodeled_decorator" => ("?", "sql-unbound"),
        _ => ("update", SQL_KEY),
    };
    let principal_role = match name {
        "u_top_level" | "u_interprocedural_not_supported" => "<unbound>",
        _ => "param:0",
    };
    let stable = Stable {
        pred: "Allowed".into(),
        action: action.into(),
        principal_role: principal_role.into(),
        resource_binding: binding.into(),
    };
    let (resource, candidates) = match name {
        "f02_reassign_invalidates" => ("ws#1.id@0", strings(&["second#0", "ws#1", "ws#1.id@0"])),
        "fwr_wrong_row" => ("body#0.targetId@0", strings(&["body#0.targetId@0"])),
        "fwr_via_loader" => (
            "other#0.id@0",
            strings(&["other#0", "other#0.id@0", "second#0"]),
        ),
        "u_opaque_call" => ("ws#0.id@b0.1", strings(&["ws#0", "ws#0.id@b0.1"])),
        "u_dynamic_call" => ("ws#0.id@b0.2", strings(&["ws#0", "ws#0.id@b0.2"])),
        n if n.starts_with("f03_") || n.starts_with("f06_") => {
            (WS, strings(&["ws#0", WS, "wsId#0"]))
        }
        n if n.starts_with('f') || n == "u_loader_receives_principal" => {
            (WS, strings(&["ws#0", WS]))
        }
        _ => ("", vec![]),
    };
    let bound = !resource.is_empty();
    (
        stable,
        Need {
            pred: "Allowed".into(),
            action: action.into(),
            principal: bound.then(|| "user#0".into()),
            resource: bound.then(|| resource.into()),
            candidates,
        },
    )
}

pub fn obligation_id(root: &Key, hint: &str, stable: &Stable) -> String {
    let key = SemanticKey::new(
        RepoPath::new(&root.repo_path).unwrap(),
        &root.qualified_symbol,
        0,
    )
    .unwrap();
    Obligation {
        site: SiteKey::new(key.clone(), SiteKind::Sink, hint, 0),
        slice_root: key,
        stable_requirement: StableRequirement {
            pred: PredicateKind::Allowed,
            action: stable.action.clone(),
            principal_role: stable.principal_role.clone(),
            resource_binding: stable.resource_binding.clone(),
        },
    }
    .id()
    .to_string()
}

fn origins(name: &str, root: &Key) -> Vec<Origin> {
    let guard = |pos: &str, hint: &str, pred: &str| Origin {
        at: at(pos),
        site: site(root, "guard", hint),
        fact: format!("{pred}(user#0,ws#0)"),
    };
    match name {
        "f03_alt_branch_join" | "f03_alt_branch_join_edit" => {
            let (a, b) = if name.ends_with("_edit") {
                ("8:27", "9:27")
            } else {
                ("7:27", "8:27")
            };
            vec![
                guard(a, "requireServiceWrite", "ServiceWrite"),
                guard(b, "requireWorkspaceAdmin", "WorkspaceAdmin"),
            ]
        }
        "f06_rebind_cold_v1" => vec![guard("5:9", "check", "WorkspaceAdmin")],
        _ => vec![],
    }
}

fn taints(name: &str, root: &Key) -> Vec<Taint> {
    let (cause, pos, hint, reached) = match name {
        "u_dynamic_call" => (
            "DynamicCall",
            "4:9",
            "<dynamic>",
            strings(&["user#0", "ws#0", "ws#0.id@b0.2"]),
        ),
        "u_opaque_call" => (
            "OpaqueCall",
            "4:9",
            "check",
            strings(&["user#0", "ws#0", "ws#0.id@b0.1"]),
        ),
        "u_loader_receives_principal" | "f02_variant_loader_receives_principal" => (
            "OpaqueCall",
            "4:20",
            "getWorkspaceForUser",
            strings(&["user#0"]),
        ),
        _ => return vec![],
    };
    vec![Taint {
        cause: cause.into(),
        at: at(pos),
        site: Some(site(root, "call", hint)),
        reached,
    }]
}

pub fn expected(name: &str) -> Vec<Finding> {
    if name.starts_with("u_parse_error_") || name == "coverage_unlisted" {
        return vec![];
    }
    let root = root(name);
    let (verdict, pos) = outcome(name);
    let (stable, need) = requirements(name);
    let id = obligation_id(&root, "query", &stable);
    let (class, state, causes) = match verdict {
        PROOF | MISS => (verdict, State::Resolved(verdict.into()), vec![]),
        cause => (
            "Unknown",
            State::Unknown(strings(&[cause])),
            strings(&[cause]),
        ),
    };
    let witness = (class == MISS).then(|| {
        let mut steps = vec![];
        if name == "f03_twin" {
            steps.push(Step {
                at: at("7:7"),
                note: "branch false".into(),
            });
        }
        steps.push(Step {
            at: at(pos),
            note: format!("no derivation for {}", need.resource.as_deref().unwrap()),
        });
        Witness { steps }
    });
    let near_misses = match name {
        "fwr_via_loader" | "fwr_wrong_row" => vec![Miss {
            at: at(if name == "fwr_via_loader" {
                "7:9"
            } else {
                "5:9"
            }),
            guard: site(&root, "guard", "requireWorkspaceAdmin"),
            covers: "ws#0".into(),
        }],
        _ => vec![],
    };
    let assumptions = if class == PROOF {
        strings(&[
            "A1-guard-semantics-per-policy",
            "A2-property-reads-pure",
            "A3-policy-complete-for-entry",
            "A4-no-guard-monkeypatching",
            "A7-given-functions-leave-checked-values",
            "A8-entry-objects-not-shared",
        ])
    } else {
        vec![]
    };
    let evidence = Evidence {
        id: String::new(),
        inputs_digest: String::new(),
        obligation: id.clone(),
        class: class.into(),
        checker: "perm-dataflow/0".into(),
        assumptions,
        assumption_checks: Empty {},
        bounds: (),
        witness_extent: (),
        witness_trace: (),
        coverage: if class == PROOF { "Complete" } else { "None" }.into(),
        fact_origins: origins(name, &root),
        path_witness: witness,
        near_misses,
        unknown_causes: causes,
    };
    vec![Finding {
        id,
        stable_requirement: stable,
        requirement: need,
        taints: taints(name, &root),
        slice_root: root,
        site: Sink {
            kind: "sink".into(),
            callee_hint: "query".into(),
            ordinal: 0,
            at: at(pos),
        },
        state,
        evidence: vec![evidence],
    }]
}
