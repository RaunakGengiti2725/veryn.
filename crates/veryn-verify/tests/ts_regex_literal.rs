//! Oxc route: a regex literal evaluates to a new RegExp object and runs no
//! user code, so it lowers exactly like an empty object literal: each literal
//! creates a fresh object in the handler. Each verdict test lowers the regex
//! form and its `({})` twin and requires equal rows and records. All sources
//! are inert synthetic text analyzed in memory.

use std::collections::BTreeMap;
use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SiteKind},
    ir::{AllocKind, FunctionIr, Instr, InstrRef, LocalId, Point, Terminator},
    report::Report,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState},
};
use veryn_verify::cold;

const EUM: TaskState = TaskState::Resolved(ResolvedClass::EstablishedUnderModel);
const CANDIDATE: TaskState = TaskState::Resolved(ResolvedClass::StaticCandidate);
const SYMBOL: &str = "registerRoutes::<anon>";
const AUTH: &str =
    "export async function requireOwner(user: unknown, doc: unknown): Promise<void> {}\n";
const DB: &str = r#"export async function one(pool: unknown, sql: string, params: unknown[]): Promise<unknown> { return null; }
export async function load(id: string): Promise<any> { return null; }
export function makeLimits(): any { return null; }
export function makeCheck(): any { return null; }
export const db = { async execute(sql: string, params: unknown[]): Promise<unknown> { return null; } };
"#;

/// The guard, the two sink forms and the table, then one entry rule per
/// sibling handler closure.
fn policy(closures: u32) -> String {
    let mut text = String::from(
        r#"schema_version = 0
[[guard]]
callee = { import = "./auth.js", name = "requireOwner" }
kind = "async_throws"
establishes = { pred = "Owner", args = ["arg:0", "arg:1"] }
[[implies]]
from = "Owner(p, r)"
to = "Allowed(p, 'read', r)"
[[loader]]
callee = { import = "./db.js", name = "load" }
returns_row = { table = "docs", key_arg = 0 }
[[sink]]
callee = { import = "./db.js", name = "one" }
sql_arg = 1
params_arg = 2
dialect = "postgres"
[sink.tables.docs]
key = "id"
action_for = { SELECT = "read" }
[[sink]]
callee = { import = "./db.js", name = "db", method = "execute" }
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.docs]
key = "id"
action_for = { SELECT = "read" }
"#,
    );
    for d in 0..closures {
        text.push_str(&format!(
            "[[entrypoint]]\nmatch = {{ file = \"src/r.ts\", symbol = \"{SYMBOL}\", disambiguator = {d} }}\nprincipal = \"param:0\"\n"
        ));
    }
    text
}

fn analyze(routes: &str, closures: u32) -> Report {
    let mut files = BTreeMap::new();
    for (name, text) in [
        ("src/auth.ts", AUTH),
        ("src/db.ts", DB),
        ("src/r.ts", routes),
    ] {
        files.insert(
            RepoPath::new(name).unwrap(),
            FileEntry::new(text, Language::TypeScript),
        );
    }
    let source = PolicySource::new(RepoPath::new("policy.toml").unwrap(), policy(closures));
    cold::analyze(&Snapshot::new(
        files,
        Default::default(),
        Default::default(),
        source,
    ))
    .unwrap()
}

/// Each obligation as (closure disambiguator, state), sorted.
fn rows(report: &Report) -> Vec<(u32, TaskState)> {
    let mut rows: Vec<_> = report
        .obligations
        .iter()
        .map(|f| {
            let root = &f.task.obligation.slice_root;
            assert_eq!(root.qualified_symbol(), SYMBOL, "{f:?}");
            (root.disambiguator(), f.task.state.clone())
        })
        .collect();
    rows.sort_by_key(|(d, s)| (*d, format!("{s:?}")));
    rows
}

/// The located unknown records of one closure as (line, column, cause).
fn records(report: &Report, closure: u32) -> Vec<(u32, u32, UnknownCause)> {
    report
        .unknowns
        .iter()
        .filter(|u| {
            u.function
                .as_ref()
                .is_some_and(|k| k.qualified_symbol() == SYMBOL && k.disambiguator() == closure)
        })
        .map(|u| {
            let at = u.at.as_ref().expect("a closure record is located");
            (at.line().get(), at.column().get(), u.cause)
        })
        .collect()
}

fn lower(src: &str) -> veryn_lang::ts::lower::Lowered {
    veryn_lang::ts::lower::file(&RepoPath::new("src/r.ts").unwrap(), src.as_bytes(), |_| {
        SiteKind::Call
    })
    .unwrap()
}

fn closure_ir(lowered: &veryn_lang::ts::lower::Lowered, closure: u32) -> &FunctionIr {
    lowered
        .module
        .functions()
        .iter()
        .find(|f| f.key().qualified_symbol() == SYMBOL && f.key().disambiguator() == closure)
        .unwrap()
}

/// 1-based (line, column) of the `nth` occurrence of `needle` in `text`.
fn position(text: &str, needle: &str, nth: usize) -> (u32, u32) {
    let at = text
        .match_indices(needle)
        .nth(nth)
        .unwrap_or_else(|| panic!("{needle} #{nth}"))
        .0;
    let line = text[..at].matches('\n').count() as u32 + 1;
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    (line, (at - start) as u32 + 1)
}
const HEAD: &str = "// Inert synthetic input for static analysis only.\nimport { one, db, load, makeLimits, makeCheck } from \"./db.js\";\nimport { requireOwner } from \"./auth.js\";\n";
const SQL: &str = "\"SELECT id FROM docs WHERE id = $1\"";

fn routes(module: &str, handlers: &[&str]) -> String {
    let mut text =
        format!("{HEAD}{module}export function registerRoutes(app: any, context: any) {{\n");
    for (i, body) in handlers.iter().enumerate() {
        text.push_str(&format!(
            "  app.get(\"/{i}\", async (request: any) => {{ {} }});\n",
            body.replace("SQL", SQL)
        ));
    }
    text.push_str("}\n");
    text
}

fn regex_allocations(body: &str, literals: &[&str]) -> Vec<LocalId> {
    let src = routes("", &[body]);
    let lowered = lower(&src);
    let function = closure_ir(&lowered, 0);
    let points = &lowered.locations[function.key()].points;
    let mut dsts = Vec::new();
    for block in function.block_ids() {
        let b = function.block(block).unwrap();
        assert!(
            !matches!(b.terminator(), Terminator::Unknown(_)),
            "{body}: {:?}",
            b.terminator()
        );
        for (index, instr) in b.instrs().iter().enumerate() {
            let at = points[&Point::Instr(InstrRef {
                block,
                index: index as u32,
            })];
            let text = &src[at.start as usize..at.end as usize];
            match instr {
                Instr::Alloc {
                    dst,
                    kind: AllocKind::Object,
                } => {
                    let literal = literals[dsts.len()];
                    let nth = literals[..dsts.len()]
                        .iter()
                        .filter(|&&s| s == literal)
                        .count();
                    assert_eq!(text, literal);
                    assert_eq!((at.line, at.column), position(&src, literal, nth));
                    dsts.push(*dst);
                }
                Instr::Unsupported { .. } => assert!(!literals.contains(&text), "{text}"),
                _ => {}
            }
        }
    }
    assert_eq!(dsts.len(), literals.len(), "{body}");
    dsts
}

#[test]
fn rx_ir_literal_is_fresh_object() {
    for literal in ["/^[a-z]+$/", "/^[a-z0-9_]{3,24}$/"] {
        regex_allocations(&format!("const re = {literal};"), &[literal]);
    }
}

#[test]
fn rx_ir_two_literals_two_allocs() {
    let dsts = regex_allocations("const a = /x/; const b = /x/;", &["/x/", "/x/"]);
    assert_ne!(dsts[0], dsts[1]);
}

#[test]
fn rx_ir_flags_and_slash_class() {
    for literal in ["/[/]/g", "/a/u", r"/\d+/y", r"/(?<n>a)\k<n>/"] {
        regex_allocations(&format!("const re = {literal};"), &[literal]);
    }
}

fn never_established(rows: &[(u32, TaskState)]) {
    assert!(rows.iter().all(|(_, s)| *s != EUM), "{rows:?}");
}

const PRE: &str = "const pool = request.pool; const doc = await load(\"1\"); ";

/// The `({})` twin: every regex literal named in `literals` replaced.
fn twin(body: &str, literals: &[&str]) -> String {
    let mut out = body.to_string();
    for lit in literals {
        out = out.replace(lit, "({})");
    }
    out
}

/// Analyzes the regex form and its twin as one handler each; the rows must be
/// equal. Returns the regex form's rows and the full report of the regex form.
fn with_twin(body: &str, literals: &[&str]) -> (Vec<(u32, TaskState)>, Report) {
    let regex_body = format!("{PRE}{body}");
    let twin_body = twin(&regex_body, literals);
    assert_ne!(regex_body, twin_body, "every literal is replaced");
    let report = analyze(&routes("", &[&regex_body]), 1);
    let twin_report = analyze(&routes("", &[&twin_body]), 1);
    let got = rows(&report);
    assert_eq!(got, rows(&twin_report), "regex form and twin differ");
    assert_eq!(
        records(&report, 0),
        records(&twin_report, 0),
        "located records differ"
    );
    (got, report)
}

#[test]
fn rx_guard_regex_sink_proves() {
    // The literal is a fresh object that clobbers nothing.
    let (got, _) = with_twin(
        "await requireOwner(request, doc); const ok = /^[a-z]+$/; await one(pool, SQL, [doc.id]);",
        &["/^[a-z]+$/"],
    );
    assert_eq!(got, vec![(0, EUM)]);
}

#[test]
fn rx_sink_before_regex_proves() {
    // A literal after the sink no longer stops the whole closure.
    let (got, _) = with_twin(
        "await requireOwner(request, doc); await one(pool, SQL, [doc.id]); const re = /x/;",
        &["/x/"],
    );
    assert_eq!(got, vec![(0, EUM)]);
}

#[test]
fn rx_test_call_between_guard_and_sink_matches_twin() {
    // `test` is an unknown call. Given a part of the request, it may change the user. Given
    // nothing of the caller, it still runs unknown code between the check and the statement.
    let given = TaskState::Unknown(vec![UnknownCause::OpaqueCall]);
    let between = TaskState::Unknown(vec![UnknownCause::MayMutation]);
    for (text, state) in [("request.name", given), ("\"name\"", between)] {
        let body = format!(
            "await requireOwner(request, doc); if (!/^[a-z]+$/.test({text})) return; await one(pool, SQL, [doc.id]);"
        );
        let (got, _) = with_twin(&body, &["/^[a-z]+$/"]);
        assert_eq!(got, vec![(0, state)], "{text}");
        // The same call behind the statement costs nothing.
        let body = format!(
            "await requireOwner(request, doc); await one(pool, SQL, [doc.id]); if (!/^[a-z]+$/.test({text})) return;"
        );
        let (got, _) = with_twin(&body, &["/^[a-z]+$/"]);
        assert_eq!(got, vec![(0, EUM)], "{text}");
    }
}

#[test]
fn rx_regex_is_not_a_guard() {
    let given = TaskState::Unknown(vec![UnknownCause::OpaqueCall]);
    for (text, state) in [("request.role", given), ("\"role\"", CANDIDATE)] {
        let body = format!("if (/admin/.test({text})) {{ await one(pool, SQL, [doc.id]); }}");
        let (got, _) = with_twin(&body, &["/admin/"]);
        never_established(&got);
        assert_eq!(got, vec![(0, state)], "{text}");
    }
}

#[test]
fn rx_regex_in_try_matches_twin() {
    let (got, _) = with_twin(
        "try { const re = /x/; await requireOwner(request, doc); } catch (e) { return; } await one(pool, SQL, [doc.id]);",
        &["/x/"],
    );
    assert_eq!(got, vec![(0, EUM)]);
}

#[test]
fn rx_regex_guard_after_sink_not_proved() {
    let (got, _) = with_twin(
        "await one(pool, SQL, [doc.id]); /x/.test(request.name); await requireOwner(request, doc);",
        &["/x/"],
    );
    never_established(&got);
    assert_eq!(got, vec![(0, CANDIDATE)]);
}

#[test]
fn rx_invalid_pattern_fails_closed() {
    // `/(/` is an early SyntaxError, so the module never loads and the sink
    // never runs. Pattern validation is not enabled, so it lowers like any
    // other literal; the outcome equal to the `({})` twin is accepted.
    let (got, report) = with_twin(
        "await requireOwner(request, doc); const re = /(/; await one(pool, SQL, [doc.id]);",
        &["/(/"],
    );
    assert_eq!(got, vec![(0, EUM)]);
    // Nothing reports the invalid pattern today.
    assert!(report.unknowns.is_empty(), "{:?}", report.unknowns);
}
