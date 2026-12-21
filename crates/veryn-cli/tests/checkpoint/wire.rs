//! An independent reader for the claims made by the workspace report.
use serde::{Deserialize, de::IgnoredAny};

const FILE: &str = "src/workspace.ts";
const ASSUMPTIONS: [&str; 6] = [
    "A1-guard-semantics-per-policy",
    "A2-property-reads-pure",
    "A3-policy-complete-for-entry",
    "A4-no-guard-monkeypatching",
    "A7-given-functions-leave-checked-values",
    "A8-entry-objects-not-shared",
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Case {
    Base,
    NoElseGuard,
    Literal,
}

#[derive(Deserialize)]
struct Document {
    schema: String,
    obligations: Vec<Finding>,
    functions: Vec<Function>,
    coverage: Inventory,
    unknowns: Vec<Unknown>,
}

#[derive(Deserialize)]
struct Inventory {
    files: Vec<String>,
    skipped_files: Vec<IgnoredAny>,
    excluded_dirs: Vec<IgnoredAny>,
    unmodeled_sinks: Vec<IgnoredAny>,
    unknown_functions: Vec<IgnoredAny>,
}

#[derive(Deserialize)]
struct Function {
    key: Key,
    coverage: String,
}

#[derive(Deserialize, Debug, PartialEq)]
struct Key {
    repo_path: String,
    qualified_symbol: String,
    disambiguator: u32,
}

#[derive(Deserialize)]
struct Unknown {
    path: String,
    cause: String,
    function: Key,
    at: String,
}

#[derive(Deserialize)]
struct Finding {
    id: String,
    requirement: Requirement,
    slice_root: Key,
    site: Sink,
    state: State,
    evidence: Vec<Evidence>,
    taints: Vec<Taint>,
}

#[derive(Deserialize)]
struct Requirement {
    pred: String,
    principal: String,
    action: String,
    resource: String,
    candidates: Vec<String>,
}

#[derive(Deserialize)]
struct Sink {
    kind: String,
    callee_hint: String,
    ordinal: u32,
    at: String,
}

#[derive(Deserialize, Debug, PartialEq)]
enum State {
    Resolved(String),
    Unknown(Vec<String>),
}

#[derive(Deserialize)]
struct Evidence {
    obligation: String,
    checker: String,
    class: String,
    assumptions: Vec<String>,
    coverage: String,
    fact_origins: Vec<Origin>,
    near_misses: Vec<Miss>,
    path_witness: Option<Witness>,
    unknown_causes: Vec<String>,
}

#[derive(Deserialize)]
struct Origin {
    at: String,
    site: Site,
    fact: String,
}

#[derive(Deserialize)]
struct Site {
    function: Key,
    kind: String,
    callee_hint: String,
    ordinal: u32,
}

#[derive(Deserialize)]
struct Miss {
    at: String,
    guard: Site,
    covers: String,
}

#[derive(Deserialize)]
struct Witness {
    steps: Vec<Step>,
}

#[derive(Deserialize)]
struct Step {
    at: String,
    note: String,
}

#[derive(Deserialize)]
struct Taint {
    at: String,
    cause: String,
    site: Site,
    reached: Vec<String>,
}

fn site(site: &Site, root: &Key, kind: &str, name: &str) {
    assert_eq!(&site.function, root);
    assert_eq!(site.kind, kind);
    assert_eq!(site.callee_hint, name);
    assert_eq!(site.ordinal, 0);
}

fn coverage(doc: &Document, literal: bool) {
    let inventory = &doc.coverage;
    assert_eq!(inventory.files, ["src/auth.ts", "src/db.ts", FILE]);
    assert!(inventory.skipped_files.is_empty());
    assert!(inventory.excluded_dirs.is_empty());
    assert!(inventory.unmodeled_sinks.is_empty());
    assert!(inventory.unknown_functions.is_empty());
    let functions = doc
        .functions
        .iter()
        .map(|f| {
            assert_eq!(f.key.disambiguator, 0);
            (
                f.key.repo_path.as_str(),
                f.key.qualified_symbol.as_str(),
                f.coverage.as_str(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        functions,
        [
            ("src/auth.ts", "requireServiceWrite", "Complete"),
            ("src/auth.ts", "requireWorkspaceAdmin", "Complete"),
            ("src/db.ts", "loadWorkspace", "Complete"),
            ("src/db.ts", "saveWorkspace", "Complete"),
            (
                FILE,
                "renameDynamic",
                if literal { "Complete" } else { "Partial" }
            ),
            (FILE, "renameJoin", "Complete"),
            (FILE, "renameWrongResource", "Complete"),
        ]
    );
    if literal {
        assert!(doc.unknowns.is_empty());
    } else {
        let [u] = doc.unknowns.as_slice() else {
            panic!("expected the computed call")
        };
        assert_eq!(u.path, FILE);
        assert_eq!(u.function, doc.obligations[0].slice_root);
        assert_eq!(u.cause, "DynamicCall");
        assert_eq!(u.at, "src/workspace.ts:26:9");
    }
}

fn finding<'a>(
    f: &'a Finding,
    name: &str,
    line: u32,
    resource: &str,
    state: State,
) -> &'a Evidence {
    assert_eq!(f.slice_root.repo_path, FILE);
    assert_eq!(f.slice_root.qualified_symbol, name);
    assert_eq!(f.slice_root.disambiguator, 0);
    assert_eq!(f.site.kind, "sink");
    assert_eq!(f.site.callee_hint, "saveWorkspace");
    assert_eq!(f.site.ordinal, 0);
    assert_eq!(f.site.at, format!("{FILE}:{line}:9"));
    let need = &f.requirement;
    assert_eq!(need.pred, "Allowed");
    assert_eq!(need.action, "update");
    assert_eq!(need.principal, "user#0");
    assert_eq!(need.resource, resource);
    assert_eq!(need.candidates, [resource]);
    assert_eq!(f.state, state);
    let [e] = f.evidence.as_slice() else {
        panic!("expected one item for {name}")
    };
    assert_eq!(e.obligation, f.id);
    assert_eq!(e.checker, "perm-dataflow/0");
    match state {
        State::Unknown(causes) => {
            assert_eq!(e.class, "Unknown");
            assert_eq!(e.unknown_causes, causes);
        }
        State::Resolved(class) => {
            assert_eq!(e.class, class);
            assert!(e.unknown_causes.is_empty());
            assert!(f.taints.is_empty());
        }
    }
    if e.class == "EstablishedUnderModel" {
        assert_eq!(e.assumptions, ASSUMPTIONS);
        assert_eq!(e.coverage, "Complete");
    } else {
        assert!(e.assumptions.is_empty());
        assert_eq!(e.coverage, "None");
        assert!(e.fact_origins.is_empty());
    }
    e
}

fn steps(e: &Evidence) -> Vec<(&str, &str)> {
    e.path_witness
        .as_ref()
        .expect("missing path")
        .steps
        .iter()
        .map(|s| (s.at.as_str(), s.note.as_str()))
        .collect()
}

pub fn check(json: &str, case: Case) -> Vec<String> {
    let doc: Document = serde_json::from_str(json).unwrap();
    assert_eq!(doc.schema, "veryn.analysis/0");
    let [dynamic, join, wrong] = doc.obligations.as_slice() else {
        panic!("expected three obligations")
    };
    let literal = case == Case::Literal;
    coverage(&doc, literal);
    let (cause, hint) = if literal {
        ("OpaqueCall", "admin")
    } else {
        ("DynamicCall", "<dynamic>")
    };
    let e = finding(
        dynamic,
        "renameDynamic",
        27,
        "ws#0",
        State::Unknown(vec![cause.into()]),
    );
    assert!(e.path_witness.is_none() && e.near_misses.is_empty());
    let [taint] = dynamic.taints.as_slice() else {
        panic!("expected one taint")
    };
    assert_eq!(taint.at, "src/workspace.ts:26:9");
    assert_eq!(taint.cause, cause);
    site(&taint.site, &dynamic.slice_root, "call", hint);
    assert_eq!(taint.reached, ["user#0", "ws#0"]);

    let no_else = case == Case::NoElseGuard;
    let class = if no_else {
        "StaticCandidate"
    } else {
        "EstablishedUnderModel"
    };
    let e = finding(
        join,
        "renameJoin",
        12,
        "ws#0",
        State::Resolved(class.into()),
    );
    assert!(e.near_misses.is_empty());
    if no_else {
        assert_eq!(
            steps(e),
            [
                ("src/workspace.ts:7:7", "branch false"),
                ("src/workspace.ts:12:9", "no derivation for ws#0"),
            ]
        );
    } else {
        assert!(e.path_witness.is_none());
        let [service, admin] = e.fact_origins.as_slice() else {
            panic!("expected both branch origins")
        };
        site(
            &service.site,
            &join.slice_root,
            "guard",
            "requireServiceWrite",
        );
        assert_eq!(service.at, "src/workspace.ts:8:11");
        assert_eq!(service.fact, "ServiceWrite(user#0,ws#0)");
        site(
            &admin.site,
            &join.slice_root,
            "guard",
            "requireWorkspaceAdmin",
        );
        assert_eq!(admin.at, "src/workspace.ts:10:11");
        assert_eq!(admin.fact, "WorkspaceAdmin(user#0,ws#0)");
    }

    let e = finding(
        wrong,
        "renameWrongResource",
        20,
        "other#0",
        State::Resolved("StaticCandidate".into()),
    );
    assert_eq!(
        steps(e),
        [("src/workspace.ts:20:9", "no derivation for other#0")]
    );
    let [miss] = e.near_misses.as_slice() else {
        panic!("expected one near miss")
    };
    site(
        &miss.guard,
        &wrong.slice_root,
        "guard",
        "requireWorkspaceAdmin",
    );
    assert_eq!(miss.at, "src/workspace.ts:19:9");
    assert_eq!(miss.covers, "ws#0");
    assert_ne!(dynamic.id, join.id);
    assert_ne!(join.id, wrong.id);
    assert_ne!(dynamic.id, wrong.id);
    doc.obligations.into_iter().map(|f| f.id).collect()
}
