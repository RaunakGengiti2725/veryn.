//! Entrypoint `match = { file, symbol, disambiguator }` selects one of several
//! sibling closures that share a qualified symbol (D589). All sources are inert
//! synthetic text analyzed in memory.

use std::{collections::BTreeMap, fs, path::Path, sync::Mutex};
use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SemanticKey, SiteKind},
    report::Report,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState},
};
use veryn_verify::{cold, policy};

const EUM: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const CANDIDATE: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);
const SYMBOL: &str = "registerRoutes::<anon>";

const ROUTES: &str = r#"import { requireWorkspaceAdmin } from "./auth";
import { db } from "./db";

export function registerRoutes(app) {
  app.post("/a", async (user, wsId, name) => {
    const ws = await db.loadWorkspace(wsId);
    await requireWorkspaceAdmin(user, ws);
    await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id]);
  });
  app.post("/b", async (user, wsId, name) => {
    const ws = await db.loadWorkspace(wsId);
    await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id]);
  });
}
"#;

fn fixture() -> &'static Path {
    Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/ts/f03_alt_branch_join"
    ))
}

/// The f03 policy as written.
fn f03_policy() -> String {
    fs::read_to_string(fixture().join("policy.toml")).unwrap()
}

/// The f03 guard, loader and sink rules with the entrypoint table replaced.
fn policy_with(entries: &str) -> String {
    let text = f03_policy();
    let start = text.find("[[entrypoint]]").unwrap();
    let end = start + text[start..].find("[[guard]]").unwrap();
    format!("{}{entries}\n{}", &text[..start], &text[end..])
}

fn entry(match_rest: &str) -> String {
    format!(
        "[[entrypoint]]\nmatch = {{ file = \"src/routes.ts\", symbol = \"{SYMBOL}\"{match_rest} }}\nprincipal = \"param:0\"\n"
    )
}

fn analyze(policy: &str) -> Report {
    analyze_routes(policy, ROUTES)
}

/// `analyze` with `routes` as src/routes.ts.
fn analyze_routes(policy: &str, routes: &str) -> Report {
    let mut files = BTreeMap::new();
    for name in ["auth.ts", "db.ts"] {
        files.insert(
            RepoPath::new(&format!("src/{name}")).unwrap(),
            FileEntry::new(
                fs::read_to_string(fixture().join("src").join(name)).unwrap(),
                Language::TypeScript,
            ),
        );
    }
    files.insert(
        RepoPath::new("src/routes.ts").unwrap(),
        FileEntry::new(routes, Language::TypeScript),
    );
    let source = PolicySource::new(RepoPath::new("policy.toml").unwrap(), policy);
    cold::analyze(&Snapshot::new(
        files,
        Default::default(),
        Default::default(),
        source,
    ))
    .unwrap()
}

/// The keys of the `/a` (guarded) and `/b` closures, read from the lowering.
fn sibling_keys() -> (SemanticKey, SemanticKey) {
    let guarded = Mutex::new(None);
    let lowered = veryn_lang::ts::lower::file(
        &RepoPath::new("src/routes.ts").unwrap(),
        ROUTES.as_bytes(),
        |call| {
            if call.site.callee_hint() == "requireWorkspaceAdmin" {
                *guarded.lock().unwrap() = Some(call.site.function().clone());
            }
            SiteKind::Call
        },
    )
    .unwrap();
    let siblings: Vec<SemanticKey> = lowered
        .module
        .functions()
        .iter()
        .map(|f| f.key().clone())
        .filter(|k| k.qualified_symbol() == SYMBOL)
        .collect();
    assert_eq!(siblings.len(), 2, "{siblings:?}");
    assert_ne!(
        siblings[0].disambiguator(),
        siblings[1].disambiguator(),
        "sibling closures must differ by disambiguator"
    );
    let a = guarded
        .into_inner()
        .unwrap()
        .expect("the guard call is lowered");
    assert!(siblings.contains(&a), "{a:?} {siblings:?}");
    let b = siblings.into_iter().find(|k| *k != a).unwrap();
    (a, b)
}

/// Each obligation as (closure disambiguator, state), sorted.
fn rows(report: &Report) -> Vec<(u32, TaskState)> {
    let mut rows: Vec<_> = report
        .obligations
        .iter()
        .map(|f| {
            let root = &f.task.obligation.slice_root;
            assert_eq!(root.qualified_symbol(), SYMBOL);
            (root.disambiguator(), f.task.state.clone())
        })
        .collect();
    rows.sort_by_key(|(d, s)| (*d, format!("{s:?}")));
    rows
}

/// A sink in a closure that no entry rule names is Unknown, as on main.
fn not_entry() -> TaskState {
    TaskState::Unknown(vec![UnknownCause::InterproceduralNotSupported])
}

fn sorted(mut rows: Vec<(u32, TaskState)>) -> Vec<(u32, TaskState)> {
    rows.sort_by_key(|(d, s)| (*d, format!("{s:?}")));
    rows
}

#[test]
fn closure_selector_guarded_sibling_establishes() {
    let (a, b) = sibling_keys();
    let report = analyze(&policy_with(&entry(&format!(
        ", disambiguator = {}",
        a.disambiguator()
    ))));
    assert_eq!(
        rows(&report),
        sorted(vec![
            (a.disambiguator(), EUM),
            (b.disambiguator(), not_entry())
        ])
    );
}

#[test]
fn closure_selector_unguarded_sibling_is_candidate() {
    let (a, b) = sibling_keys();
    let report = analyze(&policy_with(&entry(&format!(
        ", disambiguator = {}",
        b.disambiguator()
    ))));
    assert_eq!(
        rows(&report),
        sorted(vec![
            (a.disambiguator(), not_entry()),
            (b.disambiguator(), CANDIDATE)
        ])
    );
}

#[test]
fn closure_selector_both_rules_keep_each_verdict() {
    let (a, b) = sibling_keys();
    let entries = format!(
        "{}{}",
        entry(&format!(", disambiguator = {}", a.disambiguator())),
        entry(&format!(", disambiguator = {}", b.disambiguator()))
    );
    assert_eq!(
        rows(&analyze(&policy_with(&entries))),
        sorted(vec![
            (a.disambiguator(), EUM),
            (b.disambiguator(), CANDIDATE)
        ])
    );
}

#[test]
fn closure_selector_missing_ordinal_is_unchanged() {
    let (a, b) = sibling_keys();
    let report = analyze(&policy_with(&entry("")));
    let unsupported = TaskState::Unknown(vec![UnknownCause::UnsupportedResolution]);
    assert_eq!(
        rows(&report),
        sorted(vec![
            (a.disambiguator(), unsupported.clone()),
            (b.disambiguator(), unsupported),
        ])
    );
}

#[test]
fn closure_selector_out_of_range_matches_nothing() {
    let (a, b) = sibling_keys();
    assert!(a.disambiguator() != 7 && b.disambiguator() != 7);
    let report = analyze(&policy_with(&entry(", disambiguator = 7")));
    // The rule names no function, so both sinks are outside every entrypoint.
    assert_eq!(
        rows(&report),
        sorted(vec![
            (a.disambiguator(), not_entry()),
            (b.disambiguator(), not_entry())
        ])
    );
}

#[test]
fn closure_selector_parse_errors() {
    let with_match = |table: &str| {
        policy_with(&format!(
            "[[entrypoint]]\nmatch = {{ file = \"src/routes.ts\"{table} }}\nprincipal = \"param:0\"\n"
        ))
    };
    // The third field is where the error names the disambiguator key: in the
    // located key itself, or as the last segment of `at`. Without a symbol
    // the error is about the missing selector, not the ordinal.
    let at = "at: \"entrypoint[0].match.disambiguator\"";
    let cases = [
        (
            ", export = \"registerRoutes\", disambiguator = 0",
            "UnknownKey",
            "key: \"disambiguator\"",
        ),
        (
            ", disambiguator = 0",
            "ExactlyOneOf",
            "at: \"entrypoint[0].match\", first: \"export\", second: \"symbol\"",
        ),
        (
            &*format!(", symbol = \"{SYMBOL}\", disambiguator = -1"),
            "IntegerOutOfRange",
            at,
        ),
        (
            &*format!(", symbol = \"{SYMBOL}\", disambiguator = 4294967296"),
            "IntegerOutOfRange",
            at,
        ),
        (
            &*format!(", symbol = \"{SYMBOL}\", disambiguator = \"0\""),
            "WrongType",
            at,
        ),
    ];
    for (table, kind, names) in cases {
        let error = policy::parse(&with_match(table)).unwrap_err();
        let shown = format!("{error:?}");
        assert!(shown.starts_with(kind), "{table}: {shown}");
        assert!(shown.contains("entrypoint[0].match"), "{table}: {shown}");
        assert!(shown.contains(names), "{table}: {shown}");
    }
}

#[test]
fn closure_selector_same_ordinal_twice_is_a_duplicate() {
    let twice = format!(
        "{}{}",
        entry(", disambiguator = 1"),
        entry(", disambiguator = 1")
    );
    let shown = format!("{:?}", policy::parse(&policy_with(&twice)).unwrap_err());
    assert!(shown.starts_with("DuplicateRule"), "{shown}");
    // The pair: the same file and symbol with different ordinals parses.
    let distinct = format!(
        "{}{}",
        entry(", disambiguator = 0"),
        entry(", disambiguator = 1")
    );
    assert!(policy::parse(&policy_with(&distinct)).is_ok());
    let plain = format!("{}{}", entry(""), entry(""));
    let shown = format!("{:?}", policy::parse(&policy_with(&plain)).unwrap_err());
    assert!(shown.starts_with("DuplicateRule"), "{shown}");
}

#[test]
fn closure_selector_canonical_hash_unchanged_without_key() {
    // The f03 golden on main pins the policy version of the policy as written.
    let golden = fs::read_to_string(fixture().join("expected.json")).unwrap();
    let parsed = policy::parse(&f03_policy()).unwrap();
    assert!(
        golden.contains(&format!("\"policy_version\": \"{}\"", parsed.version())),
        "{}",
        parsed.version()
    );
    // With the key, the document gains exactly one member after `symbol`.
    let keyed = policy::parse(&policy_with(&entry(", disambiguator = 3"))).unwrap();
    let unkeyed = policy::parse(&policy_with(&entry(""))).unwrap();
    assert_ne!(keyed.version(), unkeyed.version());
    assert_eq!(
        keyed
            .canonical_document()
            .replacen(",\"disambiguator\":3", "", 1)
            .replacen(",\n        \"disambiguator\": 3", "", 1),
        unkeyed.canonical_document()
    );
}

#[test]
fn closure_selector_python_shared_route_unchanged() {
    let py = "from .db import db\n\ndef register_routes(app):\n    async def handler(user, ws_id, name):\n        await db.query(\"UPDATE workspaces SET name = $1 WHERE id = $2\", [name, ws_id])\n    app.post(\"/a\", handler)\n";
    let analyze_py = |match_rest: &str| {
        let policy = policy_with(&format!(
            "[[entrypoint]]\nmatch = {{ file = \"app/routes.py\", symbol = \"register_routes::handler\"{match_rest} }}\nprincipal = \"param:0\"\n"
        ));
        let mut files = BTreeMap::new();
        files.insert(
            RepoPath::new("app/routes.py").unwrap(),
            FileEntry::new(py, Language::Python),
        );
        let source = PolicySource::new(RepoPath::new("policy.toml").unwrap(), policy);
        cold::analyze(&Snapshot::new(
            files,
            Default::default(),
            Default::default(),
            source,
        ))
        .unwrap()
    };
    let plain = analyze_py("");
    let keyed = analyze_py(", disambiguator = 0");
    assert_eq!(
        format!("{:?}", plain.obligations),
        format!("{:?}", keyed.obligations)
    );
    assert_eq!(plain.unknowns, keyed.unknowns);
    assert_eq!(
        format!("{:?}", plain.coverage),
        format!("{:?}", keyed.coverage)
    );
    // Only the policy differs: its version, and the snapshot digest that
    // covers the policy file.
    assert_ne!(plain.inputs.policy_version, keyed.inputs.policy_version);
    let mut inputs = keyed.inputs.clone();
    inputs.policy_version = plain.inputs.policy_version;
    inputs.snapshot = plain.inputs.snapshot;
    assert_eq!(format!("{inputs:?}"), format!("{:?}", plain.inputs));
}

#[test]
fn closure_selector_bare_and_selected_rule_stays_unknown() {
    let (a, b) = sibling_keys();
    let entries = format!(
        "{}{}",
        entry(""),
        entry(&format!(", disambiguator = {}", a.disambiguator()))
    );
    let got = rows(&analyze(&policy_with(&entries)));
    // The bare rule still names both siblings, so the selected one does not
    // become an established entry.
    assert!(got.iter().all(|(_, s)| *s != EUM), "{got:?}");
    let unsupported = TaskState::Unknown(vec![UnknownCause::UnsupportedResolution]);
    assert_eq!(
        got,
        sorted(vec![
            (a.disambiguator(), unsupported.clone()),
            (b.disambiguator(), unsupported),
        ])
    );
}

/// ROUTES with the `/b` handler guarded exactly like `/a`.
fn both_guarded() -> String {
    let tail = "    await db.query(\"UPDATE workspaces SET name = $1 WHERE id = $2\", [name, ws.id]);\n  });\n}\n";
    assert!(ROUTES.ends_with(tail));
    let routes = format!(
        "{}    await requireWorkspaceAdmin(user, ws);\n{tail}",
        &ROUTES[..ROUTES.len() - tail.len()]
    );
    assert_eq!(routes.matches("await requireWorkspaceAdmin").count(), 2);
    routes
}

fn entry_with(disambiguator: u32, principal: &str) -> String {
    format!(
        "[[entrypoint]]\nmatch = {{ file = \"src/routes.ts\", symbol = \"{SYMBOL}\", disambiguator = {disambiguator} }}\nprincipal = \"{principal}\"\n"
    )
}

#[test]
fn closure_selector_principal_is_per_sibling() {
    let (a, b) = sibling_keys();
    let (a, b) = (a.disambiguator(), b.disambiguator());
    let routes = both_guarded();
    // Both bodies guard param:0. Only the sibling whose rule names param:0 as
    // principal establishes; the other rule's principal is param:1.
    let entries = format!("{}{}", entry_with(a, "param:0"), entry_with(b, "param:1"));
    let selected = rows(&analyze_routes(&policy_with(&entries), &routes));
    assert_eq!(selected, sorted(vec![(a, EUM), (b, CANDIDATE)]));
    // Swapping the principals swaps the verdicts.
    let swapped = format!("{}{}", entry_with(a, "param:1"), entry_with(b, "param:0"));
    let swapped = rows(&analyze_routes(&policy_with(&swapped), &routes));
    assert_eq!(swapped, sorted(vec![(a, CANDIDATE), (b, EUM)]));
}
