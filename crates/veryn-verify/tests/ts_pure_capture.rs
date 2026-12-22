//! Oxc route: a captured read (a binding of an enclosing function or of the
//! module that is never written) runs no code and writes no state, so it
//! lowers to an operand-free `CapturedRead` that leaves the heap alone. A
//! guard fact therefore survives the read; every other unsupported construct,
//! and every global or unresolved read, still clobbers. All sources are inert
//! synthetic text analyzed in memory.

use std::collections::BTreeMap;
use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SiteKind},
    ir::{FunctionIr, Instr, UnsupportedReason},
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
export function makeLimits(): any { return null; }
export function makeCheck(): any { return null; }
export async function getDoc(id: unknown): Promise<any> { return null; }
export const db = { async execute(sql: string, params: unknown[]): Promise<unknown> { return null; } };
"#;

/// The guard, the two sink forms and the table, then one entry rule per
/// sibling handler closure.
fn policy(file: &str, closures: u32) -> String {
    let mut text = String::from(
        r#"schema_version = 0
[[loader]]
callee = { import = "./db.js", name = "getDoc" }
returns_row = { table = "docs", key_arg = 0 }
[[guard]]
callee = { import = "./auth.js", name = "requireOwner" }
kind = "async_throws"
establishes = { pred = "Owner", args = ["arg:0", "arg:1"] }
[[implies]]
from = "Owner(p, r)"
to = "Allowed(p, 'read', r)"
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
            "[[entrypoint]]\nmatch = {{ file = \"{file}\", symbol = \"{SYMBOL}\", disambiguator = {d} }}\nprincipal = \"param:0\"\n"
        ));
    }
    text
}

fn analyze(routes: &str, closures: u32) -> Report {
    analyze_at("src/r.ts", Language::TypeScript, routes, closures)
}

/// The same snapshot with the routes file at `path` in `language`.
fn analyze_at(path: &str, language: Language, routes: &str, closures: u32) -> Report {
    let mut files = BTreeMap::new();
    for (name, text, language) in [
        ("src/auth.ts", AUTH, Language::TypeScript),
        ("src/db.ts", DB, Language::TypeScript),
        (path, routes, language),
    ] {
        files.insert(RepoPath::new(name).unwrap(), FileEntry::new(text, language));
    }
    let source = PolicySource::new(
        RepoPath::new("policy.toml").unwrap(),
        policy(path, closures),
    );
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

fn unknown(cause: UnknownCause) -> TaskState {
    TaskState::Unknown(vec![cause])
}

fn never_established(rows: &[(u32, TaskState)]) {
    assert!(rows.iter().all(|(_, s)| *s != EUM), "{rows:?}");
}

const HEAD: &str = "// Inert synthetic input for static analysis only.\nimport { one, db, makeLimits, makeCheck, getDoc } from \"./db.js\";\nimport { requireOwner } from \"./auth.js\";\n";
const SQL: &str = "\"SELECT id FROM docs WHERE id = $1\"";

fn routes(module: &str, handlers: &[&str]) -> String {
    routes_with("request: any", module, handlers)
}

/// As [`routes`], but the handlers take `params`.
fn routes_with(params: &str, module: &str, handlers: &[&str]) -> String {
    let mut text =
        format!("{HEAD}{module}export function registerRoutes(app: any, context: any) {{\n");
    for (i, body) in handlers.iter().enumerate() {
        text.push_str(&format!(
            "  app.get(\"/{i}\", async ({params}) => {{ {} }});\n",
            body.replace("SQL", SQL)
        ));
    }
    text.push_str("}\n");
    text
}

/// Every operand-free unsupported instruction of a closure as (reason, has a
/// result), in block order.
fn opaque_reads(function: &FunctionIr) -> Vec<(UnsupportedReason, bool)> {
    function
        .blocks()
        .iter()
        .flat_map(|b| b.instrs())
        .filter_map(|i| match i {
            Instr::Unsupported {
                dst,
                reason,
                operands,
            } if operands.is_empty() => Some((*reason, dst.is_some())),
            _ => None,
        })
        .collect()
}

const GUARDED: &str = "await requireOwner(request, request.params.id); await one(context.pool, SQL, [request.params.id]);";

/// The parameters of the handlers that prove: the user, and the key by itself.
const OWN: &str = "user: any, id: any";

/// A loaded row is checked and read by its key. The statement reads the captured `context`
/// after the check, and that read must not take the proof away.
const ROW: &str = "const doc = await getDoc(id); await requireOwner(user, doc); await one(context, SQL, [doc.id]);";

/// As [`ROW`], for the key itself.
const KEY: &str = "await requireOwner(user, id); await one(context, SQL, [id]);";

/// Passing `request` to an opaque call first makes it escaped, so a later
/// clobber does reach `request.params.id`.
const ESCAPE: &str = "await makeCheck(request); ";

fn escaped(body: &str) -> String {
    format!("{ESCAPE}{body}")
}

// The captured read is between the check and the statement in every shape. In the
// plain shapes with `request` the checked value is read from an object of the caller
// again after the wait, which costs the proof (MayMutation). The shapes with a loaded
// row or with the key as its own parameter prove. The escaped twins show that the
// captured read adds no UnsupportedConstruct cause, while every other clobber still does.

#[test]
fn pc_guarded_read_survives_captured_read() {
    let src = routes(
        "",
        &[
            GUARDED,
            "await requireOwner(request, request.params.id); await one(request.pool, SQL, [request.params.id]);",
            &escaped(GUARDED),
        ],
    );
    let report = analyze(&src, 3);
    // The price: the id is read from the request again after the wait for the check.
    assert_eq!(
        rows(&report),
        vec![
            (0, unknown(UnknownCause::MayMutation)),
            (1, unknown(UnknownCause::MayMutation)),
            (2, unknown(UnknownCause::OpaqueCall)),
        ]
    );
    // The captured read is an operand-free CapturedRead with a result.
    let lowered = lower(&src);
    assert_eq!(
        opaque_reads(closure_ir(&lowered, 0)),
        vec![(UnsupportedReason::CapturedRead, true)]
    );
    assert_eq!(opaque_reads(closure_ir(&lowered, 1)), vec![]);
    // The forms that prove, with the same captured read between check and statement.
    let src = routes_with(OWN, "", &[ROW, KEY]);
    assert_eq!(rows(&analyze(&src, 2)), vec![(0, EUM), (1, EUM)]);
    let lowered = lower(&src);
    for closure in [0, 1] {
        assert_eq!(
            opaque_reads(closure_ir(&lowered, closure)),
            vec![(UnsupportedReason::CapturedRead, true)]
        );
    }
    // The price: a field of the captured value may run a getter.
    let field = [ROW, KEY].map(|body| body.replace("one(context,", "one(context.pool,"));
    let src = routes_with(OWN, "", &[&field[0], &field[1]]);
    let price = unknown(UnknownCause::MayMutation);
    assert_eq!(
        rows(&analyze(&src, 2)),
        vec![(0, price.clone()), (1, price)]
    );
}

/// The harmful twins of [`ROW`] and [`KEY`]: no check, a check of something else, and a
/// check that comes too late. The captured read hides none of them.
#[test]
fn pc_proving_forms_keep_their_harmful_twins() {
    let row = "const doc = await getDoc(id); ";
    let bodies = [
        ROW.replace("await requireOwner(user, doc); ", ""),
        KEY.replace("await requireOwner(user, id); ", ""),
        ROW.replace(
            row,
            &format!("{row}const other = await getDoc(user.other); "),
        )
        .replace("requireOwner(user, doc)", "requireOwner(user, other)"),
        KEY.replace("requireOwner(user, id)", "requireOwner(user, user.other)"),
        format!("{row}await one(context, SQL, [doc.id]); await requireOwner(user, doc);"),
        "await one(context, SQL, [id]); await requireOwner(user, id);".to_owned(),
    ];
    let bodies = bodies.each_ref().map(String::as_str);
    let src = routes_with(OWN, "", &bodies);
    assert_eq!(
        rows(&analyze(&src, 6)),
        (0..6).map(|d| (d, CANDIDATE)).collect::<Vec<_>>()
    );
}

#[test]
fn pc_missing_guard_is_candidate() {
    let src = routes("", &["await one(context.pool, SQL, [request.params.id]);"]);
    assert_eq!(rows(&analyze(&src, 1)), vec![(0, CANDIDATE)]);
}

#[test]
fn pc_wrong_resource_is_candidate() {
    let src = routes(
        "",
        &[
            "await requireOwner(request, request.params.other); await one(context.pool, SQL, [request.params.id]);",
        ],
    );
    assert_eq!(rows(&analyze(&src, 1)), vec![(0, CANDIDATE)]);
}

#[test]
fn pc_opaque_call_between_still_clobbers() {
    let body = "await requireOwner(request, request.params.id); await makeCheck(); await one(context.pool, SQL, [request.params.id]);";
    let src = routes("", &[body, &escaped(body)]);
    let report = analyze(&src, 2);
    // `request` is unescaped in closure 0, so the call is not known to reach it. The
    // price: any unknown call between check and statement is MayMutation.
    assert_eq!(
        rows(&report),
        vec![
            (0, unknown(UnknownCause::MayMutation)),
            (1, unknown(UnknownCause::OpaqueCall))
        ]
    );
    only_the_statement_between("await makeCheck(); ");
}

#[test]
fn pc_global_read_still_clobbers() {
    let body = "await requireOwner(request, request.params.id); const g = someGlobal; await one(context.pool, SQL, [request.params.id]);";
    let src = routes("", &[body, &escaped(body)]);
    let report = analyze(&src, 2);
    // `request` is unescaped in closure 0. In the escaped twin the global
    // read still clobbers and keeps its UnsupportedConstruct cause.
    assert_eq!(
        rows(&report),
        vec![
            // The price: an unresolved read may run code.
            (0, unknown(UnknownCause::MayMutation)),
            (
                1,
                TaskState::Unknown(vec![
                    UnknownCause::OpaqueCall,
                    UnknownCause::UnsupportedConstruct
                ])
            ),
        ]
    );
    // The unresolved read stays an Expression; only the binding of the
    // enclosing function is a CapturedRead. Neither has operands.
    assert_eq!(
        opaque_reads(closure_ir(&lower(&src), 0)),
        vec![
            (UnsupportedReason::Expression, true),
            (UnsupportedReason::CapturedRead, true)
        ]
    );
    only_the_statement_between("const g = someGlobal; ");
}

/// `event` between the check and the statement costs [`ROW`] and [`KEY`] their proof, and
/// behind the statement it costs nothing.
fn only_the_statement_between(event: &str) {
    let between = [ROW, KEY].map(|body| body.replace("await one(", &format!("{event}await one(")));
    let behind = [ROW, KEY].map(|body| format!("{body} {event}"));
    let src = routes_with(OWN, "", &[&between[0], &between[1], &behind[0], &behind[1]]);
    let price = unknown(UnknownCause::MayMutation);
    assert_eq!(
        rows(&analyze(&src, 4)),
        vec![(0, price.clone()), (1, price), (2, EUM), (3, EUM)],
        "{event}"
    );
}

#[test]
fn pc_captured_values_never_equal() {
    let body =
        "await requireOwner(request, context.doc); await one(request.pool, SQL, [context.doc]);";
    let src = routes("", &[body, &escaped(body)]);
    let got = rows(&analyze(&src, 2));
    never_established(&got);
    assert_eq!(
        got,
        vec![
            (0, unknown(UnknownCause::UnboundResource)),
            (1, unknown(UnknownCause::UnboundResource)),
        ]
    );
}

#[test]
fn pc_written_capture_still_rejected() {
    // The enclosing function writes the captured binding before registering.
    let src = routes("", &[GUARDED]).replace(
        "context: any) {\n",
        "context: any) {\n  context = request0;\n",
    );
    let report = analyze(&src, 1);
    assert_eq!(
        rows(&report),
        vec![(0, unknown(UnknownCause::UnsupportedConstruct))]
    );
    let (line, column) = position(&src, "context.pool", 0);
    assert_eq!(
        records(&report, 0),
        vec![(line, column, UnknownCause::UnsupportedConstruct)]
    );
}

/// The route registration inside `with (context)`, reading `pool`, a
/// parameter of the enclosing function, after the guard.
fn with_routes(types: bool) -> String {
    let any = if types { ": any" } else { "" };
    format!(
        "{HEAD}export function registerRoutes(app{any}, context{any}, pool{any}) {{\n  with (context) {{\n    app.get(\"/0\", async (request{any}) => {{ await requireOwner(request, request.params.id); await one(pool, {SQL}, [request.params.id]); }});\n  }}\n}}\n"
    )
}

#[test]
fn pc_with_scope_read_keeps_clobber() {
    // A `with` body could turn the read into a getter call on its object. The
    // Oxc route never lowers one: TypeScript sources are strict, so every
    // TypeScript extension rejects the statement as a parse error before
    // lowering, and no captured read can sit inside a `with` body.
    for path in ["src/r.ts", "src/r.cts", "src/r.mts"] {
        let src = with_routes(true);
        let lowered =
            veryn_lang::ts::lower::file(&RepoPath::new(path).unwrap(), src.as_bytes(), |_| {
                SiteKind::Call
            });
        assert_eq!(lowered.err(), Some(UnknownCause::ParseError), "{path}");
        let report = analyze_at(path, Language::TypeScript, &src, 1);
        assert_eq!(rows(&report), vec![], "{path}");
        assert!(
            report
                .unknowns
                .iter()
                .any(|u| u.cause == UnknownCause::ParseError),
            "{path}: {:?}",
            report.unknowns
        );
    }
    // A JavaScript file is not on the Oxc route at all.
    let report = analyze_at("src/r.js", Language::JavaScript, &with_routes(false), 1);
    assert_eq!(rows(&report), vec![]);
    assert!(
        report
            .unknowns
            .iter()
            .any(|u| u.cause == UnknownCause::SkippedFile),
        "{:?}",
        report.unknowns
    );
}

#[test]
fn pc_js_twin() {
    // JavaScript runs on the shared route, which this change does not touch;
    // the Oxc cold analysis skips the file, so it never proves.
    let src = routes("", &[GUARDED]).replace(": any", "");
    assert!(!src.contains(": any"));
    let report = analyze_at("src/r.js", Language::JavaScript, &src, 1);
    assert_eq!(rows(&report), vec![]);
    assert!(
        report
            .unknowns
            .iter()
            .any(|u| u.cause == UnknownCause::SkippedFile),
        "{:?}",
        report.unknowns
    );
}

#[test]
fn pc_escaped_sync_guard_moves() {
    let src = routes(
        "",
        &[
            "makeCheck(request); requireOwner(request, request.params.id); const p = context.pool; one(p, SQL, [request.params.id]);",
            "makeCheck(request); requireOwner(request, request.params.id); const p = request.pool; one(p, SQL, [request.params.id]);",
            "requireOwner(request, request.params.id); const p = context.pool; one(p, SQL, [request.params.id]);",
        ],
    );
    // Measured: no verdict moves here. Once `request` escapes, the obligation
    // is Unknown with OpaqueCall even without a captured read (closure 1),
    // and an async guard that is not awaited never establishes (closure 2).
    // The captured read only drops its own UnsupportedConstruct cause from
    // closure 0, which was [OpaqueCall, UnsupportedConstruct] while it
    // clobbered.
    assert_eq!(
        rows(&analyze(&src, 3)),
        vec![
            (0, unknown(UnknownCause::OpaqueCall)),
            (1, unknown(UnknownCause::OpaqueCall)),
            (2, CANDIDATE),
        ]
    );
}
