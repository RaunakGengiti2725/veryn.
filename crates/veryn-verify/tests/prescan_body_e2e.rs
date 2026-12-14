//! End-to-end verdicts for long function bodies on the cold TypeScript route.
//! The prescan token bound applies per statement, not per file: a long body
//! or a long sibling function keeps the entrypoint's proof, while a single
//! statement over the bound still caps the whole file as Unknown.

use std::{collections::BTreeMap, fs, path::Path};
use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    report::Report,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState},
};
use veryn_lang::prescan::MAX_TOKENS;
use veryn_verify::cold;

const IMPORTS: &str =
    "import { requireWorkspaceAdmin } from \"./auth\";\nimport { db } from \"./db\";\n";
const LOAD: &str = "  const ws = await db.loadWorkspace(wsId);\n";
const GUARD: &str = "  await requireWorkspaceAdmin(user, ws);\n";
const SINK: &str =
    "  await db.query(\"UPDATE workspaces SET name = $1 WHERE id = $2\", [name, ws.id]);\n";

fn root() -> &'static Path {
    Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/ts/f03_alt_branch_join"
    ))
}

/// `const vN = N;` statements (five tokens each), at least three times the
/// prescan token bound in total.
fn filler() -> String {
    let count = 3 * MAX_TOKENS / 5 + 1;
    assert!(count * 5 >= 3 * MAX_TOKENS);
    (0..count)
        .map(|i| format!("  const v{i} = {i};\n"))
        .collect()
}

/// Runs the cold route on the f03 fixture with `src/workspace.ts` replaced by
/// `workspace`; the policy, `src/auth.ts` and `src/db.ts` are used unchanged.
fn analyze(workspace: String) -> Report {
    let root = root();
    let mut files = BTreeMap::new();
    for name in ["src/auth.ts", "src/db.ts"] {
        files.insert(
            RepoPath::new(name).unwrap(),
            FileEntry::new(
                fs::read_to_string(root.join(name)).unwrap(),
                Language::TypeScript,
            ),
        );
    }
    files.insert(
        RepoPath::new("src/workspace.ts").unwrap(),
        FileEntry::new(workspace, Language::TypeScript),
    );
    let policy = PolicySource::new(
        RepoPath::new("policy.toml").unwrap(),
        fs::read_to_string(root.join("policy.toml")).unwrap(),
    );
    let snapshot = Snapshot::new(files, Default::default(), Default::default(), policy);
    cold::analyze(&snapshot).unwrap()
}

fn states(report: &Report) -> Vec<TaskState> {
    report
        .obligations
        .iter()
        .map(|f| f.task.state.clone())
        .collect()
}

fn causes(report: &Report) -> Vec<UnknownCause> {
    report.unknowns.iter().map(|u| u.cause).collect()
}

fn has_depth_cap(report: &Report) -> bool {
    report
        .unknowns
        .iter()
        .any(|u| u.cause == UnknownCause::DepthCap)
}

/// Exactly one obligation, resolved as `class`, and no DepthCap unknown.
fn assert_single(report: &Report, class: ResolvedClass) {
    assert_eq!(
        states(report),
        [TaskState::Resolved(class)],
        "states {:?}, unknown causes {:?}",
        states(report),
        causes(report)
    );
    assert!(
        !has_depth_cap(report),
        "states {:?}, unknown causes {:?}",
        states(report),
        causes(report)
    );
}

/// A short guarded (or, with `guard` false, unguarded) entrypoint followed
/// by a long sibling function; `typed` adds generic return types to both
/// headers.
fn with_long_sibling(guard: bool, typed: bool) -> String {
    let (entry_ret, pad_head) = if typed {
        (
            ": Promise<void>",
            "export async function pad(v: number): Promise<number> {\n",
        )
    } else {
        ("", "export function pad(v) {\n")
    };
    format!(
        "{IMPORTS}\nexport async function updateWorkspace(user, wsId, name){entry_ret} {{\n{LOAD}{}{SINK}}}\n\n{pad_head}{}  return v;\n}}\n",
        if guard { GUARD } else { "" },
        filler()
    )
}

#[test]
fn e1_long_body_keeps_its_proof() {
    let source = format!(
        "{IMPORTS}\nexport async function updateWorkspace(user, wsId, name) {{\n{LOAD}{GUARD}{}{SINK}}}\n",
        filler()
    );
    let report = analyze(source);
    assert_single(&report, ResolvedClass::EstablishedUnderModel);
    assert!(
        report.coverage.unmodeled_sinks.is_empty(),
        "{:?}",
        report.coverage.unmodeled_sinks
    );
}

#[test]
fn e2_long_sibling_function_does_not_hide_the_entry() {
    let report = analyze(with_long_sibling(true, false));
    assert_single(&report, ResolvedClass::EstablishedUnderModel);
}

#[test]
fn e3_unguarded_entry_beside_long_sibling_is_candidate() {
    let report = analyze(with_long_sibling(false, false));
    assert!(
        !states(&report).contains(&TaskState::Resolved(ResolvedClass::EstablishedUnderModel)),
        "false pass: states {:?}, unknown causes {:?}",
        states(&report),
        causes(&report)
    );
    assert_single(&report, ResolvedClass::StaticCandidate);
}

#[test]
fn e4_single_long_statement_stays_capped() {
    let ones = vec!["1"; MAX_TOKENS].join(" + ");
    let source = format!(
        "{IMPORTS}\nexport async function updateWorkspace(user, wsId, name) {{\n{LOAD}{GUARD}  const big = {ones};\n{SINK}}}\n"
    );
    let report = analyze(source);
    assert!(
        report
            .unknowns
            .iter()
            .any(|u| u.cause == UnknownCause::DepthCap
                && u.path == RepoPath::new("src/workspace.ts").unwrap()
                && u.function.is_none()),
        "states {:?}, unknowns {:?}",
        states(&report),
        report.unknowns
    );
    for state in states(&report) {
        assert!(
            matches!(state, TaskState::Unknown(_)),
            "false pass: states {:?}, unknown causes {:?}",
            states(&report),
            causes(&report)
        );
    }
}

#[test]
fn e5_generic_return_type_header_keeps_its_proof() {
    let report = analyze(with_long_sibling(true, true));
    assert_single(&report, ResolvedClass::EstablishedUnderModel);
}
