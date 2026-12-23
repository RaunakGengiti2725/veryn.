//! Inert TypeScript, TSX and Python inputs for the shared route. A call
//! through an accepted import target is named by the imported binding (the
//! called member, else the imported name), as on the reference route, so a
//! local alias does not change site identities or obligation ids. Every
//! other call keeps its token. Verdicts never change. Nothing is executed.

use std::collections::{BTreeMap, BTreeSet};

use veryn_core::{
    evidence::UnknownCause as Cause,
    id::{RepoPath, SiteKey, SiteKind},
    ir::{Callee, FunctionIr, Instr, InstrRef, OpaqueReason},
    report::Report,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState},
};
use veryn_lang::{
    shared::{lower, scope::Origin},
    universal::Grammar::{self, Javascript, Python, Tsx, Typescript},
};
use veryn_verify::{bind::shared, cold, policy};

const PROOF: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const ALL: [Grammar; 3] = [Typescript, Tsx, Python];
const TS: [Grammar; 2] = [Typescript, Tsx];
/// The shared lanes plus JavaScript, for the tests that cover JavaScript.
const WITH_JS: [Grammar; 4] = [Javascript, Typescript, Tsx, Python];

fn path(g: Grammar) -> &'static str {
    match g {
        Python => "cases.py",
        Typescript => "cases.ts",
        Javascript => "cases.js",
        _ => "cases.tsx",
    }
}

/// One guard, the loader and the sinks the fixtures call, with an entrypoint `entry`
/// (or every name in `entries`).
fn policy_text(g: Grammar, entries: &[&str]) -> String {
    let (auth, guard, store, load) = if g == Python {
        (
            "docflow.auth",
            "require_publisher",
            "docflow.store",
            "load_document",
        )
    } else {
        ("./auth", "requirePublisher", "./store", "loadDocument")
    };
    let mut text = String::from("schema_version = 0\n");
    for entry in entries {
        text.push_str(&format!(
            "[[entrypoint]]\nmatch = {{ file = \"{}\", export = \"{entry}\" }}\nprincipal = \"param:0\"\n",
            path(g)
        ));
    }
    text.push_str(&format!(
        r#"[[guard]]
callee = {{ import = "{auth}", name = "{guard}" }}
kind = "throws"
establishes = {{ pred = "CanPublish", args = ["arg:0", "arg:1"] }}
[[implies]]
from = "CanPublish(p,r)"
to = "Allowed(p,'publish',r)"
[[loader]]
callee = {{ import = "{store}", name = "db", method = "{load}" }}
returns_row = {{ table = "documents", key_arg = 0 }}
[[sink]]
callee = {{ import = "{store}", name = "publish" }}
action = "publish"
resource = "arg:0"
[[sink]]
callee = {{ import = "{store}", name = "execute" }}
action = "publish"
resource = "arg:0"
[[sink]]
callee = {{ import = "{store}", name = "query" }}
action = "publish"
resource = "arg:0"
[[sink]]
callee = {{ import = "{store}", name = "db", method = "execute" }}
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.documents]
key = "id"
action_for = {{ UPDATE = "publish" }}
"#
    ));
    text
}

/// Runs the shared route exactly as the conformance adapter does.
fn report(g: Grammar, text: &str, entries: &[&str]) -> Report {
    let rules = policy_text(g, entries);
    let parsed = policy::parse(&rules).expect("policy");
    let file = RepoPath::new(path(g)).unwrap();
    let policy_path = RepoPath::new("policy.toml").unwrap();
    let language = match g {
        Python => Language::Python,
        Javascript => Language::JavaScript,
        _ => Language::TypeScript,
    };
    let case = Snapshot::new(
        [(file.clone(), FileEntry::new(text, language))].into(),
        Default::default(),
        Default::default(),
        PolicySource::new(policy_path.clone(), rules.as_str()),
    );
    let configuration = Snapshot::new(
        Default::default(),
        Default::default(),
        Default::default(),
        PolicySource::new(policy_path, rules.as_str()),
    );
    let mut inputs = cold::analyze(&configuration).expect("configuration").inputs;
    inputs.snapshot = *case.digest();
    shared::report(g, &file, text.as_bytes(), &parsed, inputs).expect("report")
}

/// One obligation: sink site, location, state, obligation id and the guard
/// sites its evidence cites.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    hint: String,
    ordinal: u32,
    at: String,
    state: TaskState,
    id: String,
    origins: Vec<(String, u32, String, String)>,
}

fn rows(report: &Report) -> Vec<Row> {
    let mut out: Vec<((u32, u32), Row)> = report
        .obligations
        .iter()
        .map(|f| {
            let site = &f.task.obligation.site;
            let mut origins = BTreeSet::new();
            for item in f.task.ledger.evidence_log() {
                for o in &item.body().fact_origins {
                    origins.insert((
                        o.site.callee_hint().to_owned(),
                        o.site.ordinal(),
                        o.at.to_string(),
                        o.fact.clone(),
                    ));
                }
            }
            let row = Row {
                hint: site.callee_hint().to_owned(),
                ordinal: site.ordinal(),
                at: f.at.to_string(),
                state: f.task.state.clone(),
                id: format!("{:?}", f.task.obligation.id()),
                origins: origins.into_iter().collect(),
            };
            ((f.at.line().get(), f.at.column().get()), row)
        })
        .collect();
    out.sort_by_key(|(at, _)| *at);
    out.into_iter().map(|(_, row)| row).collect()
}

fn lowered(g: Grammar, text: &str) -> lower::Lowered {
    lower::lower(g, &RepoPath::new(path(g)).unwrap(), text.as_bytes()).expect("lowered")
}

fn instruction(ir: &FunctionIr, at: InstrRef) -> Option<&Instr> {
    ir.block(at.block)?.instrs().get(at.index as usize)
}

/// Each original call's key, and its IR callee where a site was kept.
fn calls(l: &lower::Lowered) -> Vec<(SiteKey, Option<Callee>)> {
    l.inventory
        .mapped
        .index
        .calls
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let callee = l.sites[i].and_then(|(b, at)| match instruction(&l.bodies[b].ir, at) {
                Some(Instr::Call { callee, .. }) => Some(callee.clone()),
                _ => None,
            });
            (c.key.clone(), callee)
        })
        .collect()
}

fn hints(l: &lower::Lowered) -> Vec<(String, u32)> {
    l.inventory
        .mapped
        .index
        .calls
        .iter()
        .map(|c| (c.key.callee_hint().to_owned(), c.key.ordinal()))
        .collect()
}

/// Oxc route sites by call span: (function, hint, ordinal) and the IR callee.
/// The reference route skips `.tsx` files, so every text is lowered as `.ts`;
/// texts with JSX do not parse there and return `None`.
fn oxc_sites(text: &str) -> Option<OxcSites> {
    let file = RepoPath::new("cases.ts").unwrap();
    let l = veryn_lang::ts::lower::file(&file, text.as_bytes(), |_| SiteKind::Call).ok()?;
    let mut callees = BTreeMap::new();
    for f in l.module.functions() {
        for block in f.blocks() {
            for instr in block.instrs() {
                if let Instr::Call { site, callee, .. } = instr {
                    callees.insert(site.clone(), callee.clone());
                }
            }
        }
    }
    let mut out = OxcSites::new();
    for map in l.locations.values() {
        for (site, loc) in &map.sites {
            out.insert(
                (loc.start as usize, loc.end as usize),
                (
                    site.function().qualified_symbol().to_owned(),
                    site.callee_hint().to_owned(),
                    site.ordinal(),
                    callees.get(site).cloned(),
                ),
            );
        }
    }
    Some(out)
}

type OxcSites = BTreeMap<(usize, usize), (String, String, u32, Option<Callee>)>;

/// Text with one line replaced by an inert line, so no location moves.
fn without(text: &str, line: &str, inert: &str) -> String {
    assert_eq!(text.matches(line).count(), 1, "{line}");
    text.replacen(line, inert, 1)
}

fn inert(g: Grammar) -> &'static str {
    if g == Python { "    pass" } else { "  ;" }
}

// ---------------------------------------------------------------- fixtures

fn aliased_guard(g: Grammar) -> &'static str {
    if g == Javascript {
        "import { requirePublisher as ensurePublisher } from \"./auth\";
import { db, publish } from \"./store\";

export async function entry(user, docId) {
  const doc = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  publish(doc);
}
"
    } else if g == Python {
        "from docflow.auth import require_publisher as ensure_publisher
from docflow.store import db, publish


async def entry(user, doc_id):
    doc = await db.load_document(doc_id)
    ensure_publisher(user, doc)
    publish(doc)
"
    } else {
        "import { requirePublisher as ensurePublisher } from \"./auth\";
import { db, publish } from \"./store\";

export async function entry(user: number, docId: number): Promise<void> {
  const doc = await db.loadDocument(docId);
  ensurePublisher(user, doc);
  publish(doc);
}
"
    }
}

fn guard_line(g: Grammar, local: &str) -> String {
    if g == Python {
        format!("    {local}(user, doc)")
    } else {
        format!("  {local}(user, doc);")
    }
}

fn namespace_guard(g: Grammar) -> &'static str {
    if g == Python {
        "import docflow.auth as auth
from docflow.store import db, publish


async def entry(user, doc_id):
    doc = await db.load_document(doc_id)
    auth.require_publisher(user, doc)
    publish(doc)
"
    } else {
        "import * as auth from \"./auth\";
import { db, publish } from \"./store\";

export async function entry(user: number, docId: number): Promise<void> {
  const doc = await db.loadDocument(docId);
  auth.requirePublisher(user, doc);
  publish(doc);
}
"
    }
}

fn aliased_sink(g: Grammar, imported: &str, local: &str) -> String {
    if g == Javascript {
        format!(
            "import {{ requirePublisher }} from \"./auth\";
import {{ db, {imported} as {local} }} from \"./store\";

export async function entry(user, docId) {{
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  {local}(doc);
}}
"
        )
    } else if g == Python {
        format!(
            "from docflow.auth import require_publisher
from docflow.store import db, {imported} as {local}


async def entry(user, doc_id):
    doc = await db.load_document(doc_id)
    require_publisher(user, doc)
    {local}(doc)
"
        )
    } else {
        format!(
            "import {{ requirePublisher }} from \"./auth\";
import {{ db, {imported} as {local} }} from \"./store\";

export async function entry(user: number, docId: number): Promise<void> {{
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  {local}(doc);
}}
"
        )
    }
}

/// Each sink gets its own loaded and checked row.
fn three_aliases(g: Grammar) -> &'static str {
    if g == Python {
        "from docflow.auth import require_publisher
from docflow.store import db, execute, execute as run, execute as perform


async def entry(user, doc_id):
    first = await db.load_document(doc_id)
    require_publisher(user, first)
    run(first)
    second = await db.load_document(doc_id)
    require_publisher(user, second)
    perform(second)
    third = await db.load_document(doc_id)
    require_publisher(user, third)
    execute(third)
"
    } else {
        "import { requirePublisher } from \"./auth\";
import { db, execute, execute as run, execute as perform } from \"./store\";

export async function entry(user: number, docId: number): Promise<void> {
  const first = await db.loadDocument(docId);
  requirePublisher(user, first);
  run(first);
  const second = await db.loadDocument(docId);
  requirePublisher(user, second);
  perform(second);
  const third = await db.loadDocument(docId);
  requirePublisher(user, third);
  execute(third);
}
"
    }
}

/// Untrusted shapes: (label, grammars, text, the guard call's local token).
fn untrusted() -> Vec<(&'static str, Grammar, &'static str)> {
    let mut out = vec![];
    for g in TS {
        out.push((
            "parameter",
            g,
            "import { requirePublisher as ensurePublisher } from \"./auth\";
import { publish } from \"./store\";

export function entry(user: number, doc: number, ensurePublisher: (u: number, d: number) => void): void {
  ensurePublisher(user, doc);
  publish(doc);
}
",
        ));
        out.push((
            "rebound",
            g,
            "import { requirePublisher as ensurePublisher } from \"./auth\";
import { publish } from \"./store\";

export function entry(user: number, doc: number, other: (u: number, d: number) => void): void {
  {
    let ensurePublisher = other;
    ensurePublisher(user, doc);
  }
  publish(doc);
}
",
        ));
        out.push((
            "optional",
            g,
            "import { requirePublisher as ensurePublisher } from \"./auth\";
import { publish } from \"./store\";

export function entry(user: number, doc: number): void {
  ensurePublisher?.(user, doc);
  publish(doc);
}
",
        ));
    }
    out.push((
        "parameter",
        Python,
        "from docflow.auth import require_publisher as ensure_publisher
from docflow.store import publish


def entry(user, doc, ensure_publisher):
    ensure_publisher(user, doc)
    publish(doc)
",
    ));
    out.push((
        "after_use",
        Python,
        "from docflow.store import publish


def entry(user, doc):
    ensure_publisher(user, doc)
    publish(doc)


from docflow.auth import require_publisher as ensure_publisher
",
    ));
    out.push((
        "rebound",
        Python,
        "from docflow.auth import other
from docflow.auth import require_publisher as ensure_publisher
from docflow.store import publish

ensure_publisher = other


def entry(user, doc):
    ensure_publisher(user, doc)
    publish(doc)
",
    ));
    out
}

fn spread(g: Grammar) -> [(&'static str, &'static str); 2] {
    if g == Python {
        [
            (
                "sink",
                "from docflow.auth import require_publisher
from docflow.store import execute as run


def entry(user, doc, rest):
    require_publisher(user, doc)
    run(*rest)
",
            ),
            (
                "guard",
                "from docflow.auth import require_publisher as ensure_publisher
from docflow.store import publish


def entry(user, doc, rest):
    ensure_publisher(*rest)
    publish(doc)
",
            ),
        ]
    } else {
        [
            (
                "sink",
                "import { requirePublisher } from \"./auth\";
import { execute as run } from \"./store\";

export function entry(user: number, doc: number, rest: number[]): void {
  requirePublisher(user, doc);
  run(...rest);
}
",
            ),
            (
                "guard",
                "import { requirePublisher as ensurePublisher } from \"./auth\";
import { publish } from \"./store\";

export function entry(user: number, doc: number, rest: [number, number]): void {
  ensurePublisher(...rest);
  publish(doc);
}
",
            ),
        ]
    }
}

/// The fixture texts of tests 1 to 4, by grammar.
fn trusted(g: Grammar) -> Vec<String> {
    vec![
        aliased_guard(g).to_owned(),
        namespace_guard(g).to_owned(),
        aliased_sink(g, "execute", "run"),
        aliased_sink(g, "execute", "rux"),
        aliased_sink(g, "query", "run"),
        three_aliases(g).to_owned(),
    ]
}

/// Every fixture text of tests 1 to 5 and 8, by grammar.
fn fixtures(g: Grammar) -> Vec<String> {
    let mut out = trusted(g);
    out.extend(
        untrusted()
            .into_iter()
            .filter(|u| u.1 == g)
            .map(|u| u.2.to_owned()),
    );
    out.extend(spread(g).iter().map(|s| s.1.to_owned()));
    out
}

// --------------------------------------------------------------- corpus

/// The reviewed twin edits of the conformance suite, copied verbatim. The
/// drift guard below checks each text against conformance.rs.
const TWIN_EDITS: [(&str, &str, &str, &str); 10] = [
    (
        "typescript/cases.ts",
        "ts-computed-call",
        "checks[kind](",
        "checks.kind_(",
    ),
    (
        "typescript/cases.ts",
        "ts-shadow-local",
        "  const requirePublisher: Check = hooks.lookup(\"publisher\");\n  requirePublisher(user, doc);",
        "  const localCheck: Check = hooks.lookup(\"publisher\");\n  localCheck(user, doc);",
    ),
    (
        "tsx/cases.tsx",
        "tsx-computed-call",
        "checks[kind](",
        "checks.kind_(",
    ),
    (
        "tsx/cases.tsx",
        "tsx-shadow-local",
        "  const requirePublisher: Check = hooks.lookup(\"publisher\");\n  requirePublisher(user, doc);",
        "  const localCheck: Check = hooks.lookup(\"publisher\");\n  localCheck(user, doc);",
    ),
    (
        "tsx/cases.tsx",
        "tsx-jsx-const",
        "<p className=\"draft-banner\">Draft</p>",
        "\"draft-banner\"",
    ),
    (
        "python/cases.py",
        "py-try-exits",
        "    try:\n        require_publisher(user, doc)\n    except AccessDenied:\n        return\n",
        "    if doc:\n        require_publisher(user, doc)\n    if user:\n        return\n",
    ),
    (
        "python/cases.py",
        "py-try-swallowed",
        "    try:\n        require_publisher(user, doc)\n    except AccessDenied:\n        pass\n",
        "    if doc:\n        require_publisher(user, doc)\n    if user:\n        pass\n",
    ),
    (
        "python/cases.py",
        "py-computed-call",
        "checks[kind](",
        "checks.kind_(",
    ),
    (
        "python/cases.py",
        "py-shadow-local",
        "    require_publisher = hooks.lookup(\"publisher\")\n    require_publisher(user, doc)",
        "    local_check = hooks.lookup(\"publisher\")\n    local_check(user, doc)",
    ),
    (
        "python/cases.py",
        "py-branch-assign",
        "        target = draft\n    else:\n        require_publisher(user, doc)\n        target = doc\n    publish(target)",
        "        draft\n    else:\n        require_publisher(user, doc)\n        doc\n    publish(doc)",
    ),
];

fn corpus_file(g: Grammar) -> (&'static str, String) {
    let name = match g {
        Python => "python/cases.py",
        Typescript => "typescript/cases.ts",
        _ => "tsx/cases.tsx",
    };
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/conformance/");
    (
        name,
        std::fs::read_to_string(format!("{dir}{name}")).expect("case file"),
    )
}

/// The real and the twin text of each shared lane's case file.
fn corpus(g: Grammar) -> [(&'static str, String); 2] {
    let (name, real) = corpus_file(g);
    let mut twin = real.clone();
    for (file, label, from, to) in TWIN_EDITS {
        if file == name {
            assert_eq!(twin.matches(from).count(), 1, "{label}");
            twin = twin.replacen(from, to, 1);
        }
    }
    assert_ne!(twin, real, "{name}: twin edits apply");
    [("real", real), ("twin", twin)]
}

#[test]
fn twin_edits_match_the_conformance_suite() {
    let suite =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/conformance.rs"))
            .unwrap();
    for (file, label, from, to) in TWIN_EDITS {
        for text in [file, label, from, to] {
            assert!(suite.contains(&format!("{text:?}")), "{label}: {text:?}");
        }
    }
}

fn entries(l: &lower::Lowered) -> Vec<String> {
    l.inventory
        .mapped
        .index
        .definitions
        .iter()
        .map(|d| d.key.qualified_symbol().to_owned())
        .filter(|s| !s.contains('.') && !s.contains('#') && !s.contains('/'))
        .collect()
}

// ----------------------------------------------------------------- tests

#[test]
fn aliased_guard_origin_names_the_import() {
    for g in WITH_JS {
        let text = aliased_guard(g);
        let (guard, local) = if g == Python {
            ("require_publisher", "ensure_publisher")
        } else {
            ("requirePublisher", "ensurePublisher")
        };
        let rows = rows(&report(g, text, &["entry"]));
        assert_eq!(rows.len(), 1, "{g:?}");
        assert_eq!(rows[0].state, PROOF, "{g:?}");
        let line = if g == Python { 7 } else { 6 };
        assert_eq!(
            rows[0].origins,
            [(
                guard.to_owned(),
                0,
                format!("{}:{line}:{}", path(g), if g == Python { 5 } else { 3 }),
                // The checked row is the value of the load, which has no name of its own.
                "CanPublish(user#0,%t#2)".to_owned()
            )],
            "{g:?}"
        );
        // The never-prove twin: the guard call removed, same line count.
        let twin = without(text, &guard_line(g, local), inert(g));
        for row in rows_of(g, &twin) {
            assert_ne!(row.state, PROOF, "{g:?} twin");
        }
        if g != Python {
            oxc_agrees(g, text, &[guard]);
        }
    }
}

fn rows_of(g: Grammar, text: &str) -> Vec<Row> {
    rows(&report(g, text, &["entry"]))
}

/// For every shared call whose IR callee is an import, and every Oxc call
/// whose callee is an import, the two routes agree on (function, hint,
/// ordinal) at the same span. `expect` lists hints that must be compared.
fn oxc_agrees(g: Grammar, text: &str, expect: &[&str]) {
    let shared = lowered(g, text);
    let oxc = oxc_sites(text).expect("reference route lowers the fixture");
    let mut seen = BTreeSet::new();
    for (i, c) in shared.inventory.mapped.index.calls.iter().enumerate() {
        let span = (c.span.start, c.span.end);
        let ours = &calls(&shared)[i];
        let theirs = oxc.get(&span);
        let import = matches!(ours.1, Some(Callee::Import { .. }))
            || matches!(theirs, Some((.., Some(Callee::Import { .. }))));
        if !import {
            continue;
        }
        let theirs = theirs.unwrap_or_else(|| panic!("{g:?}: no Oxc site at {span:?}"));
        assert_eq!(
            (
                c.key.function().qualified_symbol(),
                c.key.callee_hint(),
                c.key.ordinal()
            ),
            (&*theirs.0, &*theirs.1, theirs.2),
            "{g:?} at {span:?}"
        );
        seen.insert(c.key.callee_hint().to_owned());
    }
    for hint in expect {
        assert!(seen.contains(*hint), "{g:?}: {hint} compared");
    }
}

#[test]
fn namespace_and_member_guards_name_the_member() {
    for g in ALL {
        let text = namespace_guard(g);
        let guard = if g == Python {
            "require_publisher"
        } else {
            "requirePublisher"
        };
        let rows = rows_of(g, text);
        assert_eq!(rows.len(), 1, "{g:?}");
        assert_eq!(rows[0].state, PROOF, "{g:?}");
        assert_eq!(rows[0].origins.len(), 1, "{g:?}");
        assert_eq!(rows[0].origins[0].0, guard, "{g:?}");
        let twin = without(
            text,
            &if g == Python {
                "    auth.require_publisher(user, doc)".to_owned()
            } else {
                "  auth.requirePublisher(user, doc);".to_owned()
            },
            inert(g),
        );
        for row in rows_of(g, &twin) {
            assert_ne!(row.state, PROOF, "{g:?} twin");
        }
        if g != Python {
            oxc_agrees(g, text, &[guard]);
        }
    }
}

#[test]
fn alias_rename_keeps_obligation_ids() {
    for g in WITH_JS {
        let run = rows_of(g, &aliased_sink(g, "execute", "run"));
        let rux = rows_of(g, &aliased_sink(g, "execute", "rux"));
        assert_eq!(run.len(), 1, "{g:?}");
        assert_eq!(run[0].state, PROOF, "{g:?}");
        assert_eq!(run[0].hint, "execute", "{g:?}");
        // Same ids, sites, origins and findings.
        assert_eq!(run, rux, "{g:?}");
        // A different imported name is a different sink.
        let query = rows_of(g, &aliased_sink(g, "query", "run"));
        assert_eq!(query.len(), 1, "{g:?}");
        assert_eq!(query[0].hint, "query", "{g:?}");
        assert_ne!(query[0].id, run[0].id, "{g:?}");
        // The never-prove twin.
        let guard = if g == Python {
            "    require_publisher(user, doc)"
        } else {
            "  requirePublisher(user, doc);"
        };
        let twin = without(&aliased_sink(g, "execute", "run"), guard, inert(g));
        for row in rows_of(g, &twin) {
            assert_ne!(row.state, PROOF, "{g:?} twin");
        }
    }
}

#[test]
fn two_aliases_of_one_import_get_distinct_keys() {
    for g in ALL {
        let text = three_aliases(g);
        let l = lowered(g, text);
        let execute: Vec<_> = calls(&l)
            .into_iter()
            .filter(|(k, _)| k.callee_hint() == "execute")
            .collect();
        assert_eq!(execute.len(), 3, "{g:?}: {:?}", hints(&l));
        // Source order: run, perform, execute.
        let starts: Vec<_> = l
            .inventory
            .mapped
            .index
            .calls
            .iter()
            .filter(|c| c.key.callee_hint() == "execute")
            .map(|c| (c.span.start, c.key.ordinal()))
            .collect();
        let mut sorted = starts.clone();
        sorted.sort();
        assert_eq!(starts, sorted, "{g:?}");
        assert_eq!(
            starts.iter().map(|s| s.1).collect::<Vec<_>>(),
            [0, 1, 2],
            "{g:?}"
        );
        let names: Vec<_> = l
            .inventory
            .mapped
            .index
            .calls
            .iter()
            .filter(|c| c.key.callee_hint() == "execute")
            .map(|c| c.name.clone().unwrap_or_default())
            .collect();
        assert_eq!(names, ["run", "perform", "execute"], "{g:?}");
        let rows = rows_of(g, text);
        assert_eq!(rows.len(), 3, "{g:?}");
        assert_eq!(
            rows.iter().map(|r| r.ordinal).collect::<Vec<_>>(),
            [0, 1, 2],
            "{g:?}"
        );
        let ids: BTreeSet<_> = rows.iter().map(|r| &r.id).collect();
        assert_eq!(ids.len(), 3, "{g:?}");
        for r in &rows {
            assert_eq!(r.state, PROOF, "{g:?}");
        }
        if g != Python {
            oxc_agrees(g, text, &["execute"]);
        }
    }
}

#[test]
fn untrusted_targets_keep_the_local_token() {
    let mut measured = vec![];
    for (label, g, text) in untrusted() {
        let local = if g == Python {
            "ensure_publisher"
        } else {
            "ensurePublisher"
        };
        let l = lowered(g, text);
        let guard: Vec<_> = l
            .inventory
            .mapped
            .index
            .calls
            .iter()
            .filter(|c| c.name.as_deref() == Some(local))
            .map(|c| (c.key.callee_hint().to_owned(), c.key.ordinal()))
            .collect();
        assert_eq!(guard, [(local.to_owned(), 0)], "{label} {g:?}");
        let rows = rows_of(g, text);
        assert_eq!(rows.len(), 1, "{label} {g:?}");
        assert_ne!(rows[0].state, PROOF, "{label} {g:?}");
        measured.push((label, g, rows[0].hint.clone(), rows[0].state.clone()));
    }
    let pinned: Vec<_> = untrusted_states()
        .into_iter()
        .map(|u| (u.0, u.1, u.2.to_owned(), u.3))
        .collect();
    assert_eq!(measured, pinned);
}

fn unknown(causes: &[Cause]) -> TaskState {
    TaskState::Unknown(causes.to_vec())
}

/// Base verdicts and sink hints, unchanged by the hint rule.
fn untrusted_states() -> Vec<(&'static str, Grammar, &'static str, TaskState)> {
    let dynamic = || unknown(&[Cause::DynamicCall]);
    let gap = || unknown(&[Cause::UnsupportedConstruct]);
    let miss = TaskState::Resolved(ResolvedClass::StaticCandidate);
    vec![
        ("parameter", Typescript, "publish", dynamic()),
        ("rebound", Typescript, "publish", dynamic()),
        ("optional", Typescript, "publish", miss.clone()),
        ("parameter", Tsx, "publish", dynamic()),
        ("rebound", Tsx, "publish", dynamic()),
        ("optional", Tsx, "publish", miss),
        ("parameter", Python, "publish", dynamic()),
        ("after_use", Python, "publish", gap()),
        ("rebound", Python, "publish", gap()),
    ]
}

#[test]
fn shared_outputs_are_unchanged_except_hints() {
    let mut table = String::new();
    let mut rows_total = 0;
    for g in ALL {
        for (label, text) in corpus(g) {
            let l = lowered(g, &text);
            let names = entries(&l);
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let report = report(g, &text, &names);
            let mut lines = vec![];
            for f in &report.obligations {
                let causes = match &f.task.state {
                    TaskState::Unknown(c) => format!("{:?}", c),
                    _ => String::new(),
                };
                lines.push(format!(
                    "{g:?} {label} {} {:?} {causes}",
                    f.at,
                    class(&f.task.state)
                ));
            }
            lines.sort();
            rows_total += lines.len();
            table.push_str(&lines.join("\n"));
            let kept = (0..l.inventory.mapped.index.calls.len())
                .filter(|&i| l.sites[i].is_some())
                .count();
            table.push_str(&format!(
                "\n{g:?} {label} obligations={} calls={} kept={kept} unknowns={}\n",
                report.obligations.len(),
                l.inventory.mapped.index.calls.len(),
                report.unknowns.len(),
            ));
            for u in &report.unknowns {
                table.push_str(&format!("  {u:?}\n").replace(char::is_whitespace, " "));
            }
        }
    }
    // The rows that a digest alone would not explain, in plain text.
    let given = "\"Unknown\" [DynamicCall, OpaqueCall]";
    let changed = "\"Unknown\" [MayMutation]";
    let finding = "\"Resolved(StaticCandidate)\" ";
    for (g, at, state) in [
        // The hooks object goes to unknown code, and the row is no longer known after it.
        (Typescript, "137:3", given),
        (Tsx, "137:3", given),
        (Python, "130:5", given),
        // The write of the second loaded row, which nothing checks.
        (Typescript, "124:3", finding),
        (Tsx, "124:3", finding),
        (Python, "117:5", finding),
        // The check stands before the loop, so in a later round the row was already given to the sink.
        (Typescript, "35:5", changed),
        (Tsx, "35:5", changed),
        (Python, "33:9", changed),
        // KNOWN FALSE FINDING, not the wanted answer: each arm checks its own loaded row. See
        // `two_loaded_rows_are_a_known_false_finding`.
        (Typescript, "151:3", finding),
        (Tsx, "151:3", finding),
    ] {
        for label in ["real", "twin"] {
            let row = format!("{g:?} {label} {}:{at} {state}", path(g));
            assert_eq!(table.matches(&format!("{row}\n")).count(), 1, "{row}");
        }
    }
    let digest = blake3_hex(&table);
    assert_eq!((rows_total, digest.as_str()), BASE_TABLE, "{table}");
}

/// KNOWN FALSE FINDING. Each arm checks the row that it chooses, so the code is correct and the
/// wanted answer is Unknown or a proof. When the policy has a SQL sink with the key of the table,
/// TypeScript and TSX report a missing check here; Python answers Unknown. The wrong twin has to
/// stay a finding, whatever the first answer becomes. With both rows loaded
/// before the branch, one check after the join is Unknown(MayMutation) on this route. With the
/// load in each arm it proves.
#[test]
fn two_loaded_rows_are_a_known_false_finding() {
    let finding = TaskState::Resolved(ResolvedClass::StaticCandidate);
    for g in ALL {
        let text = |first: &str, second: &str, after: &str| {
            if g == Python {
                format!(
                    "from docflow.auth import require_publisher\nfrom docflow.store import db, publish\n\nasync def entry(user, doc_id, draft_id, use_draft):\n    draft = await db.load_document(draft_id)\n    doc = await db.load_document(doc_id)\n    if use_draft:\n        {first}\n        target = draft\n    else:\n        {second}\n        target = doc\n    {after}\n    publish(target)\n"
                )
            } else {
                format!(
                    "import {{ requirePublisher }} from \"./auth\";\nimport {{ db, publish }} from \"./store\";\n\nexport async function entry(user, docId, draftId, useDraft) {{\n  const draft = await db.loadDocument(draftId);\n  const doc = await db.loadDocument(docId);\n  let target;\n  if (useDraft) {{\n    {first}\n    target = draft;\n  }} else {{\n    {second}\n    target = doc;\n  }}\n  {after}\n  publish(target);\n}}\n"
                )
            }
        };
        let (check, none) = if g == Python {
            ("require_publisher", "pass")
        } else {
            ("requirePublisher", "// no check")
        };
        let of = |row: &str| format!("{check}(user, {row})");
        let state = |text: String| {
            let rows = rows_of(g, &text);
            assert_eq!(rows.len(), 1, "{g:?}\n{text}");
            rows[0].state.clone()
        };
        let known = if g == Python {
            unknown(&[Cause::UnsupportedConstruct])
        } else {
            finding.clone()
        };
        assert_eq!(state(text(&of("draft"), &of("doc"), none)), known, "{g:?}");
        for wrong in [
            text(&of("draft"), none, none),
            text(none, &of("doc"), none),
            text(&of("doc"), &of("draft"), none),
        ] {
            let answer = state(wrong);
            assert_ne!(answer, PROOF, "{g:?}");
            if g != Python {
                assert_eq!(answer, finding, "{g:?}");
            }
        }
        // Each arm loads its own row, and one check follows the join.
        let late = |after: &str| {
            state(if g == Python {
                format!(
                    "from docflow.auth import require_publisher\nfrom docflow.store import db, publish\n\nasync def entry(user, doc_id, draft_id, use_draft):\n    if use_draft:\n        target = await db.load_document(draft_id)\n    else:\n        target = await db.load_document(doc_id)\n    {after}\n    publish(target)\n"
                )
            } else {
                format!(
                    "import {{ requirePublisher }} from \"./auth\";\nimport {{ db, publish }} from \"./store\";\n\nexport async function entry(user, docId, draftId, useDraft) {{\n  let target;\n  if (useDraft) {{\n    target = await db.loadDocument(draftId);\n  }} else {{\n    target = await db.loadDocument(docId);\n  }}\n  {after}\n  publish(target);\n}}\n"
                )
            })
        };
        let (checked, unchecked) = (late(&of("target")), late(none));
        assert_ne!(unchecked, PROOF, "{g:?}");
        if g != Python {
            assert_eq!((checked, unchecked), (PROOF, finding.clone()), "{g:?}");
        }
        let after = state(text(none, none, &of("target")));
        if g == Python {
            assert_ne!(after, finding, "{g:?}");
        } else {
            assert_eq!(after, unknown(&[Cause::MayMutation]), "{g:?}");
        }
    }
}

/// The row count and table digest, reviewed case by case against the cases that took their row
/// as a parameter: no row became a proof, every proof but `stableLoop` stayed one, and
/// `distinctJoin` in TypeScript and TSX changed its answer, as named above.
const BASE_TABLE: (usize, &str) = (
    120,
    "b3:9fe338cd7ee99f8b63fa59080a4c21748759c7a637c34cad7081b91fbcb1c74d",
);

fn class(s: &TaskState) -> String {
    match s {
        TaskState::Unknown(_) => "Unknown".into(),
        other => format!("{other:?}"),
    }
}

fn blake3_hex(text: &str) -> String {
    veryn_core::id::ContentDigest::of_bytes(text.as_bytes()).to_string()
}

#[test]
fn site_keys_are_unique_and_agree() {
    for g in ALL {
        let mut texts: Vec<String> = corpus(g).into_iter().map(|c| c.1).collect();
        texts.extend(fixtures(g));
        for text in &texts {
            let l = lowered(g, text);
            let index = &l.inventory.mapped.index.calls;
            let mut per_body: BTreeMap<usize, BTreeSet<SiteKey>> = BTreeMap::new();
            for (i, call) in index.iter().enumerate() {
                let Some((b, at)) = l.sites[i] else { continue };
                let Some(Instr::Call { site, .. }) = instruction(&l.bodies[b].ir, at) else {
                    panic!("{g:?}: site {i} is not a call");
                };
                assert_eq!(site, &call.key, "{g:?}: call {i}");
                assert!(
                    per_body.entry(b).or_default().insert(site.clone()),
                    "{g:?}: {site:?}"
                );
            }
            for body in &l.bodies {
                let mut keys = BTreeSet::new();
                for block in body.ir.blocks() {
                    for instr in block.instrs() {
                        if let Instr::Call { site, .. } = instr {
                            assert!(keys.insert(site.clone()), "{g:?}: duplicate {site:?}");
                        }
                    }
                }
            }
            let all: BTreeSet<_> = index.iter().map(|c| &c.key).collect();
            assert_eq!(all.len(), index.len(), "{g:?}: index keys are distinct");
        }
    }
}

#[test]
fn spread_alias_keeps_its_verdict() {
    let mut measured = vec![];
    let mut pinned = vec![];
    for g in ALL {
        for (label, text) in spread(g) {
            let report = report(g, text, &["entry"]);
            let states: Vec<_> = rows(&report)
                .into_iter()
                .map(|r| (r.hint, r.state))
                .collect();
            measured.push((g, label, states, report.unknowns.len()));
            let (s, n) = spread_states(g, label);
            pinned.push((g, label, s, n));
            let l = lowered(g, text);
            // The spread call keeps no IR site: the whole function stops.
            assert!(l.bodies.iter().all(|b| b.owner.is_none()), "{label} {g:?}");
        }
    }
    assert_eq!(measured, pinned);
    // The spread downgrade that `spread_import` accepts is never emitted at an
    // import-bound site on this route.
    for g in ALL {
        let mut texts: Vec<String> = corpus(g).into_iter().map(|c| c.1).collect();
        texts.extend(fixtures(g));
        for text in &texts {
            let l = lowered(g, text);
            let imports: BTreeSet<&str> = l
                .inventory
                .lexical
                .declarations
                .iter()
                .filter(|d| matches!(d.origin, Origin::Import { .. }))
                .map(|d| &*d.key.name)
                .collect();
            for body in &l.bodies {
                for block in body.ir.blocks() {
                    for instr in block.instrs() {
                        if let Instr::Call {
                            callee:
                                Callee::Opaque {
                                    reason: OpaqueReason::UnresolvedGlobal,
                                    name,
                                    receiver: None,
                                },
                            ..
                        } = instr
                        {
                            assert!(!imports.contains(&**name), "{g:?}: {name}");
                        }
                    }
                }
            }
        }
    }
}

/// Base sink states and unknown counts of the spread fixtures.
fn spread_states(g: Grammar, label: &str) -> (Vec<(String, TaskState)>, usize) {
    // The stopped function reports its gap; the spread sink call itself has
    // no IR site, so it yields no obligation.
    let unknowns = if g == Python { 1 } else { 2 };
    let states = match label {
        "sink" => vec![],
        _ => vec![(
            "publish".to_owned(),
            unknown(&[Cause::UnsupportedConstruct]),
        )],
    };
    (states, unknowns)
}

/// Reference-route differences that the hint rule does not remove:
/// (grammar, fixture label, shared hint, Oxc hint, cause).
const KNOWN_DIFFERENCES: &[(Grammar, &str, &str, &str, &str)] = &[
    (
        Typescript,
        "optional",
        "ensurePublisher",
        "<dynamic>",
        "Oxc lowers an optional call as Dynamic",
    ),
    (
        Tsx,
        "optional",
        "ensurePublisher",
        "<dynamic>",
        "Oxc lowers an optional call as Dynamic",
    ),
];

#[test]
fn ts_import_hints_match_oxc() {
    for g in TS {
        let mut texts: Vec<(String, String)> = corpus(g)
            .into_iter()
            .map(|(l, t)| (l.to_owned(), t))
            .collect();
        texts.extend(trusted(g).into_iter().map(|t| (String::new(), t)));
        texts.extend(spread(g).iter().map(|s| (s.0.to_owned(), s.1.to_owned())));
        texts.extend(
            untrusted()
                .into_iter()
                .filter(|u| u.1 == g)
                .map(|u| (u.0.to_owned(), u.2.to_owned())),
        );
        let mut differences = BTreeSet::new();
        for (label, text) in &texts {
            let shared = lowered(g, text);
            let Some(oxc) = oxc_sites(text) else {
                // Only the TSX case file (JSX syntax) is outside the reference route.
                assert!(
                    g == Tsx && (label == "real" || label == "twin"),
                    "{g:?} {label}"
                );
                continue;
            };
            let ours = calls(&shared);
            for (i, c) in shared.inventory.mapped.index.calls.iter().enumerate() {
                let Some(theirs) = oxc.get(&(c.span.start, c.span.end)) else {
                    continue;
                };
                let import = matches!(ours[i].1, Some(Callee::Import { .. }))
                    || matches!(theirs.3, Some(Callee::Import { .. }));
                if !import {
                    continue;
                }
                let a = (
                    c.key.function().qualified_symbol(),
                    c.key.callee_hint(),
                    c.key.ordinal(),
                );
                let b = (&*theirs.0, &*theirs.1, theirs.2);
                if a != b {
                    differences.insert((label.clone(), a.1.to_owned(), b.1.to_owned()));
                }
            }
        }
        let known: BTreeSet<_> = KNOWN_DIFFERENCES
            .iter()
            .filter(|k| k.0 == g)
            .map(|k| (k.1.to_owned(), k.2.to_owned(), k.3.to_owned()))
            .collect();
        // Every listed entry must still differ, and nothing else may.
        assert_eq!(differences, known, "{g:?}");
    }
}

// ------------------------------------------------------- obligation ids

/// One line per obligation: grammar, fixture, sink hint and ordinal, and id.
fn id_lines(g: Grammar, fixture: &str, report: &Report) -> Vec<String> {
    let mut lines: Vec<String> = rows(report)
        .into_iter()
        .map(|r| format!("{g:?} {fixture} {}#{} {}", r.hint, r.ordinal, r.id))
        .collect();
    lines.sort();
    lines
}

/// The obligation ids of every fixture of tests 1 to 5 and 8, and the
/// digest of the ids of the real and twin case files used by tests 6 and 7,
/// pinned as measured with the hint rule. A change to the hint rule, the
/// recount or the obligation identity moves a pin.
#[test]
fn obligation_ids_are_pinned() {
    let mut measured = vec![];
    for g in ALL {
        for (i, text) in fixtures(g).iter().enumerate() {
            measured.extend(id_lines(g, &format!("f{i}"), &rows_report(g, text)));
        }
        for (label, text) in corpus(g) {
            let l = lowered(g, &text);
            let names = entries(&l);
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let lines = id_lines(g, label, &report(g, &text, &names));
            measured.push(format!(
                "{g:?} {label} n={} {}",
                lines.len(),
                blake3_hex(&lines.join("\n"))
            ));
        }
    }
    let pinned: Vec<String> = PINNED_IDS.iter().map(|s| (*s).to_owned()).collect();
    assert_eq!(measured, pinned, "\n{}\n", measured.join("\n"));
}

fn rows_report(g: Grammar, text: &str) -> Report {
    report(g, text, &["entry"])
}

const PINNED_IDS: [&str; 42] = [
    "Typescript f0 publish#0 ObligationId(b3:f2e2ee62d21dbf01ed99c9d517d59f1c5bf99fda96a680ab51c1e8cfab05ba54)",
    "Typescript f1 publish#0 ObligationId(b3:f2e2ee62d21dbf01ed99c9d517d59f1c5bf99fda96a680ab51c1e8cfab05ba54)",
    "Typescript f2 execute#0 ObligationId(b3:55efecd5cc53a02fd55568ac22c2da5e2aa60485e5645f2f396daaf557f6d7a7)",
    "Typescript f3 execute#0 ObligationId(b3:55efecd5cc53a02fd55568ac22c2da5e2aa60485e5645f2f396daaf557f6d7a7)",
    "Typescript f4 query#0 ObligationId(b3:a0d43f119438e4a3a070bea651074cc6771bf02872522b4058de796dd6847733)",
    "Typescript f5 execute#0 ObligationId(b3:55efecd5cc53a02fd55568ac22c2da5e2aa60485e5645f2f396daaf557f6d7a7)",
    "Typescript f5 execute#1 ObligationId(b3:bfd6fc310f7cc7b4c72883b6411ffb2871a4a579ffb8daa722949eda74f1434d)",
    "Typescript f5 execute#2 ObligationId(b3:76b94cf9e3b3b19f4045e1a339bffd03db673d017f165c78550d95a39d37c510)",
    "Typescript f6 publish#0 ObligationId(b3:f2e2ee62d21dbf01ed99c9d517d59f1c5bf99fda96a680ab51c1e8cfab05ba54)",
    "Typescript f7 publish#0 ObligationId(b3:f2e2ee62d21dbf01ed99c9d517d59f1c5bf99fda96a680ab51c1e8cfab05ba54)",
    "Typescript f8 publish#0 ObligationId(b3:f2e2ee62d21dbf01ed99c9d517d59f1c5bf99fda96a680ab51c1e8cfab05ba54)",
    "Typescript f10 publish#0 ObligationId(b3:f2e2ee62d21dbf01ed99c9d517d59f1c5bf99fda96a680ab51c1e8cfab05ba54)",
    "Typescript real n=20 b3:a24827f3b5dce156036006e7d05e980898b1510e002edeb06bce13e57fd07278",
    "Typescript twin n=20 b3:eba57b4b580c994bb8b920344bbdc0b2c7d6f68e5e69ccca6a3bfa194802c161",
    "Tsx f0 publish#0 ObligationId(b3:743fb9e76009ac8bed908c5238cdd9edcd204ca7bc2f6c57c7bc8c4a56e8672c)",
    "Tsx f1 publish#0 ObligationId(b3:743fb9e76009ac8bed908c5238cdd9edcd204ca7bc2f6c57c7bc8c4a56e8672c)",
    "Tsx f2 execute#0 ObligationId(b3:1cb5cfc7b21f17292c2eacab5496d8260aa4d0d66f17e5609f1d1589af2daf08)",
    "Tsx f3 execute#0 ObligationId(b3:1cb5cfc7b21f17292c2eacab5496d8260aa4d0d66f17e5609f1d1589af2daf08)",
    "Tsx f4 query#0 ObligationId(b3:4011bc82765d3879f135e0f11281496bb5f93247935b7fd00da210abc4f52480)",
    "Tsx f5 execute#0 ObligationId(b3:1cb5cfc7b21f17292c2eacab5496d8260aa4d0d66f17e5609f1d1589af2daf08)",
    "Tsx f5 execute#1 ObligationId(b3:54343d5bf79f1a926846ee4ff53e7d14a1a719eb7ea579d1d8a65dee58ba8543)",
    "Tsx f5 execute#2 ObligationId(b3:f857dec81865cdcb1126424364d03da42adb731d1e15b8c07daedd32fd3a3cd3)",
    "Tsx f6 publish#0 ObligationId(b3:743fb9e76009ac8bed908c5238cdd9edcd204ca7bc2f6c57c7bc8c4a56e8672c)",
    "Tsx f7 publish#0 ObligationId(b3:743fb9e76009ac8bed908c5238cdd9edcd204ca7bc2f6c57c7bc8c4a56e8672c)",
    "Tsx f8 publish#0 ObligationId(b3:743fb9e76009ac8bed908c5238cdd9edcd204ca7bc2f6c57c7bc8c4a56e8672c)",
    "Tsx f10 publish#0 ObligationId(b3:743fb9e76009ac8bed908c5238cdd9edcd204ca7bc2f6c57c7bc8c4a56e8672c)",
    "Tsx real n=20 b3:181311869c1b74eb528354dcf9de2fbc34490e5f35628376982383a975d40f79",
    "Tsx twin n=20 b3:c6ca8f6742518cf868e50d363256329f5caefeb05eb183d2755063ec24aa29b9",
    "Python f0 publish#0 ObligationId(b3:3ca98101f30c99bba240b233ee987fbfc13082c682e0a233f518d53760dfe93f)",
    "Python f1 publish#0 ObligationId(b3:3ca98101f30c99bba240b233ee987fbfc13082c682e0a233f518d53760dfe93f)",
    "Python f2 execute#0 ObligationId(b3:ff8bd9d0a9760f04b6af5141e524c784d69bd6503f9f5e4c5f6e2faa380877bf)",
    "Python f3 execute#0 ObligationId(b3:ff8bd9d0a9760f04b6af5141e524c784d69bd6503f9f5e4c5f6e2faa380877bf)",
    "Python f4 query#0 ObligationId(b3:5dacbfac0ccff8a86e327558cfabf8c51d5d81b20e08811d327bedfabe6afca4)",
    "Python f5 execute#0 ObligationId(b3:ff8bd9d0a9760f04b6af5141e524c784d69bd6503f9f5e4c5f6e2faa380877bf)",
    "Python f5 execute#1 ObligationId(b3:a3cac20ace8614a6fde3014b502ae99ddc072e41b82e2af6853c23f5a4fff777)",
    "Python f5 execute#2 ObligationId(b3:eabac2d73f8f5d1788348582ff3511b8b40eab30f4c99b3c7b42ba0c95403fe8)",
    "Python f6 publish#0 ObligationId(b3:3ca98101f30c99bba240b233ee987fbfc13082c682e0a233f518d53760dfe93f)",
    "Python f7 publish#0 ObligationId(b3:3ca98101f30c99bba240b233ee987fbfc13082c682e0a233f518d53760dfe93f)",
    "Python f8 publish#0 ObligationId(b3:3ca98101f30c99bba240b233ee987fbfc13082c682e0a233f518d53760dfe93f)",
    "Python f10 publish#0 ObligationId(b3:3ca98101f30c99bba240b233ee987fbfc13082c682e0a233f518d53760dfe93f)",
    "Python real n=20 b3:25e4a02024a1858cf590ce4786b0b513268d6d1b88ebc33d514c0b6f4179fb0d",
    "Python twin n=20 b3:b91f08cee107d38d33dec2ada580e20eca3bdf442cf9d04f4a721a834d185f02",
];

// ------------------------------------------------------------- hoisting

/// A later `var` or function declaration of the guard's local name in the
/// same function body is hoisted to the top of that body, so it shadows the
/// import at the guard call. The call is then not a call of the imported
/// guard, and the sink must never be EstablishedUnderModel. The control,
/// with the declaration replaced by an empty line, proves.
#[test]
fn hoisted_declarations_shadow_the_import() {
    for g in [Javascript, Typescript, Tsx] {
        let (params, ret) = if g == Javascript {
            ("user, docId", "")
        } else {
            ("user: number, docId: number", ": Promise<void>")
        };
        for decl in [
            "  var requirePublisher = other;",
            "  function requirePublisher() {}",
        ] {
            let text = format!(
                "import {{ requirePublisher }} from \"./auth\";
import {{ db, publish }} from \"./store\";

export async function entry({params}){ret} {{
  const doc = await db.loadDocument(docId);
  requirePublisher(user, doc);
  publish(doc);
{decl}
}}
"
            );
            let rows = rows_of(g, &text);
            assert_eq!(rows.len(), 1, "{g:?} {decl}: one sink obligation");
            assert_ne!(rows[0].state, PROOF, "{g:?} {decl}");
            let control = rows_of(g, &without(&text, decl, ""));
            assert_eq!(control.len(), 1, "{g:?} {decl} control");
            assert_eq!(control[0].state, PROOF, "{g:?} {decl} control");
        }
    }
}
