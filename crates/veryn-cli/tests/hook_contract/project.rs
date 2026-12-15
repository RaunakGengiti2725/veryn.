use super::{
    BASIC, BASIC_COUNTS, CP01, Event, Outcome, Reason, Simulator, analyze, before, expected,
    report, run,
};
use std::{path::Path, sync::Arc};
use veryn_core::{
    canon::{to_compact_document, to_pretty_document},
    id::RepoPath,
    report::project::ProjectReport,
    snapshot::{
        CapturedPath, PolicySource, ProjectEntry, ProjectSnapshot, SourceFile, project::route_for,
    },
};
use veryn_store::capture::{self, ProjectOptions};
use veryn_verify::cold;

pub(super) fn brief(project: &ProjectReport, path: &RepoPath) -> Result<Option<Vec<u8>>, Reason> {
    let coverage = project.coverage();
    if !project.inputs().policy_present || !coverage.matching_available {
        return Err(Reason::InsufficientCoverage);
    }
    let key = CapturedPath::from_bytes(path.as_str().as_bytes());
    if coverage.excluded_dirs.iter().any(|dir| {
        key.as_str()
            .strip_prefix(dir.as_str())
            .is_some_and(|rest| rest.starts_with('/'))
    }) {
        return Err(Reason::Skipped);
    }
    let row = coverage
        .files
        .iter()
        .find(|row| row.path == key)
        .ok_or(Reason::Unlisted)?;
    if !matches!(row.status, "indexed" | "partial") {
        return Err(Reason::Skipped);
    }
    let mut count = 0_u64;
    let first = project
        .syntax_sinks()
        .iter()
        .filter(|s| s.0.at.path() == path)
        .map(|s| {
            count += 1;
            (s.0.at.line(), s.0.at.column())
        })
        .min();
    let gap = row.status != "indexed"
        || !row.enumeration_complete
        || !row.causes.is_empty()
        || row.dynamic_calls != 0
        || row.unanalyzed_sink_sites != 0;
    let mut text = String::new();
    assert!(
        project.shared().is_empty(),
        "shared route not counted by this scorer"
    );
    if let Some(deep) = project
        .analysis()
        .filter(|d| d.coverage.files.contains(path))
    {
        let bytes = to_compact_document(deep);
        match report::brief(bytes.as_bytes(), deep.inputs.snapshot, path) {
            Ok(Some(bytes)) => {
                let label = String::from_utf8(bytes).map_err(|_| Reason::Malformed)?;
                // Remove only the optional v0 label before budgeting both views together.
                let fields = label
                    .split_once(" \"")
                    .map_or(label.as_str(), |(fields, _)| fields);
                text = if gap || first.is_some() {
                    fields.replacen("coverage=complete", "coverage=partial", 1)
                } else {
                    fields.to_owned()
                };
            }
            // Defense in depth: a quiet v0 result cannot clear a project gap or sink.
            Ok(None) if first.is_none() && !gap && row.sink_sites == 0 => return Ok(None),
            Ok(None) | Err(Reason::InsufficientCoverage) if first.is_some() => {}
            Ok(None) => return Err(Reason::InsufficientCoverage),
            Err(reason) => return Err(reason),
        }
    }
    if let Some((line, column)) = first {
        if text.is_empty() {
            text.push_str("coverage=partial");
        }
        text.push_str(&format!(
            " Unknown(UnsupportedLanguage)={count}@{line}:{column} sites={} unanalyzed={}",
            row.sink_sites, row.unanalyzed_sink_sites
        ));
    }
    if text.is_empty() || text.len() > 400 {
        return Err(Reason::InsufficientCoverage);
    }
    let label = serde_json::to_string(path.as_str())
        .unwrap()
        .replace('\u{85}', "\\u0085")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
        .replace('\u{61c}', "\\u061c")
        .replace('\u{200e}', "\\u200e")
        .replace('\u{200f}', "\\u200f")
        .replace('\u{202a}', "\\u202a")
        .replace('\u{202b}', "\\u202b")
        .replace('\u{202c}', "\\u202c")
        .replace('\u{202d}', "\\u202d")
        .replace('\u{202e}', "\\u202e")
        .replace('\u{2066}', "\\u2066")
        .replace('\u{2067}', "\\u2067")
        .replace('\u{2068}', "\\u2068")
        .replace('\u{2069}', "\\u2069");
    if text.len() + 1 + label.len() <= 400 {
        text.push(' ');
        text.push_str(&label);
    }
    Ok(Some(text.into_bytes()))
}

const MIXED: &str = "../../fixtures/universal/mixed";
const POLICY: &str = include_str!("../../../../fixtures/universal/mixed/policy.toml");
const CP_COUNTS: &str =
    "coverage=partial Unknown=1@27:9 StaticCandidate=1@20:9 EstablishedUnderModel=1@12:9";
const ONE: &str = "coverage=partial Unknown(UnsupportedLanguage)=1@1:1 sites=1 unanalyzed=1";

fn capture(root: &str) -> ProjectSnapshot {
    capture::project(
        Path::new(root),
        &RepoPath::new("policy.toml").unwrap(),
        &ProjectOptions::new(Arc::new(cold::classify_project_path)),
    )
    .unwrap()
}

/// This scorer models only the legacy and syntax routes ("shared route not
/// counted by this scorer"), so its reports come from the empty registry; the
/// production brief counts the shared route and is pinned in hook_providers.rs.
fn legacy(input: &ProjectSnapshot) -> ProjectReport {
    crate::shared_fixture::legacy_only(input)
}

fn fixture(root: &str) -> ProjectReport {
    legacy(&capture(root))
}

fn synthetic(policy: Option<&str>, files: &[(&str, &str)]) -> ProjectReport {
    let mut entries = std::collections::BTreeMap::new();
    for &(name, body) in files {
        let path = RepoPath::new(name).unwrap();
        let route = route_for(&path, cold::classify_project_path(&path));
        let file = SourceFile::new(route.grammar().unwrap().clone(), body.as_bytes());
        entries.insert(
            CapturedPath::from_bytes(name.as_bytes()),
            ProjectEntry::Captured(file),
        );
    }
    let input = ProjectSnapshot::new(
        policy.map(|p| PolicySource::new(RepoPath::new("policy.toml").unwrap(), p)),
        entries,
        [CapturedPath::from_bytes(b"vendor")].into(),
    )
    .unwrap();
    legacy(&input)
}

fn event(r: &ProjectReport, session: &str, kind: &str, path: &str) -> Result<Event, Reason> {
    Event::new(session, kind, path, &r.inputs().project_digest.to_string())
}

fn edit(r: &ProjectReport, path: &str) -> Outcome {
    Simulator::default().respond_project(event(r, "one", "before_edit", path), r)
}

#[test]
fn project_event_wire_parity() {
    for root in [MIXED, BASIC, CP01] {
        // The binary writes the production route.
        let r = cold::analyze_project(&capture(root)).unwrap();
        for pretty in [false, true] {
            let mut args = vec!["analyze", root, "--coverage", "--format", "json"];
            let bytes = if pretty {
                args.push("--pretty");
                to_pretty_document(&r)
            } else {
                to_compact_document(&r)
            };
            let out = run(&args);
            assert!(out.status.success() && out.stderr.is_empty());
            assert_eq!(out.stdout, bytes.as_bytes());
        }
    }
}

#[test]
fn project_event_mixed() {
    let r = fixture(MIXED);
    assert_eq!((r.syntax_sinks().len(), r.syntax_guards().len()), (7, 7));
    for (path, sink, guard) in [
        ("Workflow.cs", "5:9", "4:9"),
        ("workflow.go", "6:5", "5:5"),
        ("Workflow.java", "5:9", "4:9"),
        ("workflow.php", "5:5", "4:5"),
        ("workflow.py", "4:5", "3:5"),
        ("workflow.rb", "4:3", "3:3"),
        ("workflow.ts", "3:10", "2:22"),
    ] {
        assert!(
            r.syntax_guards()
                .iter()
                .any(|g| g.at.to_string() == format!("{path}:{guard}"))
        );
        assert_eq!(
            edit(&r, path),
            expected(
                &format!(
                    "coverage=partial Unknown(UnsupportedLanguage)=1@{sink} sites=1 unanalyzed=1"
                ),
                path
            )
        );
    }
    assert_eq!(
        edit(&r, "workflow.unknown"),
        Outcome::Unavailable(Reason::Skipped)
    );
}

#[test]
fn project_event_legacy() {
    for (root, path, fields) in [
        (BASIC, "a.ts", BASIC_COUNTS),
        (CP01, "src/workspace.ts", CP_COUNTS),
    ] {
        let r = fixture(root);
        let cold = analyze(root);
        assert_eq!(edit(&r, path), expected(fields, path));
        assert_eq!(edit(&r, path), before(path, &cold));
        assert!(
            r.shared().is_empty(),
            "shared route not counted by this scorer"
        );
        let nested = r.analysis().unwrap().inputs.snapshot;
        assert_ne!(nested, r.inputs().project_digest);
        let mut sim = Simulator::default();
        let legacy = || Event::new("one", "before_edit", path, &nested.to_string());
        assert_eq!(
            sim.respond_project(legacy(), &r),
            Outcome::Unavailable(Reason::Stale)
        );
        assert_eq!(sim.respond(legacy(), &cold), expected(fields, path));
        assert_eq!(
            sim.respond_project(event(&r, "one", "before_edit", path), &r),
            expected(fields, path)
        );
    }
    assert_eq!(edit(&fixture(BASIC), "b.ts"), Outcome::Silent);
}

fn overlap(path: &str) -> ProjectReport {
    let base = capture(CP01);
    let policy = format!(
        r#"{}
[[sink]]
callee = {{ lang = "typescript", module = "elsewhere", name = "saveWorkspace" }}
action = "saveWorkspace"
resource = "arg:0"
"#,
        base.policy().unwrap().text()
    );
    let mut entries = base.entries().clone();
    let old = "src/workspace.ts";
    let source = entries
        .remove(&CapturedPath::from_bytes(old.as_bytes()))
        .unwrap();
    entries.insert(CapturedPath::from_bytes(path.as_bytes()), source);
    let input = ProjectSnapshot::new(
        Some(PolicySource::new(
            RepoPath::new("policy.toml").unwrap(),
            policy.replace(old, path),
        )),
        entries,
        base.excluded_dirs().clone(),
    )
    .unwrap();
    legacy(&input)
}

#[test]
fn project_event_overlap() {
    let r = overlap("src/workspace.ts");
    assert_eq!(r.syntax_sinks().len(), 3);
    assert!(
        r.shared().is_empty(),
        "shared route not counted by this scorer"
    );
    assert_eq!(r.analysis().unwrap().obligations.len(), 3);
    assert_eq!(
        (r.coverage().sink_sites, r.coverage().unanalyzed_sink_sites),
        (3, 3)
    );
    let path = "src/workspace.ts";
    assert_eq!(
        edit(&r, path),
        expected(
            &format!("{CP_COUNTS} Unknown(UnsupportedLanguage)=3@12:9 sites=3 unanalyzed=3"),
            path
        )
    );
    assert_eq!(edit(&r, "src/db.ts"), Outcome::Silent);

    let basic = capture(BASIC);
    let policy = format!(
        "{}\n{}",
        basic.policy().unwrap().text(),
        POLICY.trim_start_matches("schema_version = 0")
    );
    let sibling = synthetic(
        Some(&policy),
        &[("a.ts", "function f() {}"), ("b.py", "publishDraft(a)")],
    );
    assert!(
        sibling.shared().is_empty(),
        "shared route not counted by this scorer"
    );
    assert!(
        sibling
            .analysis()
            .unwrap()
            .coverage
            .skipped_files
            .iter()
            .any(|s| s.path.as_str() == "b.py")
    );
    assert_eq!(edit(&sibling, "b.py"), expected(ONE, "b.py"));
}

#[test]
fn project_event_uncertainty() {
    let files = [
        ("a/work.ts", "publishDraft(a); publishDraft(b);"),
        ("b/work.ts", "\npublishDraft(c);"),
        ("bad.py", "def broken(:\n"),
        ("dynamic.ts", "obj[k](a);"),
        ("guard.ts", "checkDraft(u,d);"),
        ("empty.ts", "function f() {}"),
        ("vendor2/file.ts", "publishDraft(a);"),
    ];
    let r = synthetic(Some(POLICY), &files);
    assert!(r.coverage().lower_bound && r.coverage().dynamic_calls > 0);
    assert_eq!(
        edit(&r, "a/work.ts"),
        expected(
            "coverage=partial Unknown(UnsupportedLanguage)=2@1:1 sites=2 unanalyzed=2",
            "a/work.ts"
        )
    );
    assert_eq!(
        edit(&r, "b/work.ts"),
        expected(
            "coverage=partial Unknown(UnsupportedLanguage)=1@2:1 sites=1 unanalyzed=1",
            "b/work.ts"
        )
    );
    assert_eq!(
        edit(&r, "vendor2/file.ts"),
        expected(ONE, "vendor2/file.ts")
    );
    assert_eq!(
        edit(&r, "vendor/file.ts"),
        Outcome::Unavailable(Reason::Skipped)
    );
    assert_eq!(edit(&r, "work.ts"), Outcome::Unavailable(Reason::Unlisted));
    assert_eq!(
        edit(&r, r"\xff.ts"),
        Outcome::Unavailable(Reason::InvalidPath)
    );
    for path in ["dynamic.ts", "guard.ts", "empty.ts", "bad.py"] {
        assert_eq!(
            edit(&r, path),
            Outcome::Unavailable(Reason::InsufficientCoverage),
            "{path}"
        );
    }
    assert_eq!(
        edit(&synthetic(None, &files), "a/work.ts"),
        Outcome::Unavailable(Reason::InsufficientCoverage)
    );

    for (name, source) in [
        (
            "g.ts",
            "import { save } from \"./b\";\nexport function g(x: any) { save(x); }\n",
        ),
        ("c.ts", "export function f(o: any, k: string) { o[k](); }\n"),
        ("d.ts", "export function f(a: number) { return a + ; }\n"),
    ] {
        let project = synthetic(
            Some(include_str!("../data/basic/policy.toml")),
            &[
                ("a.ts", include_str!("../data/basic/a.ts")),
                ("b.ts", include_str!("../data/basic/b.ts")),
                (name, source),
            ],
        );
        let row = project
            .coverage()
            .files
            .iter()
            .find(|row| row.path.as_str() == name)
            .unwrap();
        assert!(
            project.shared().is_empty(),
            "shared route not counted by this scorer"
        );
        let deep = project.analysis().unwrap();
        let nested = report::brief(
            to_compact_document(deep).as_bytes(),
            deep.inputs.snapshot,
            &RepoPath::new(name).unwrap(),
        );
        if name == "g.ts" {
            assert_eq!(row.status, "indexed");
            assert_eq!((row.sink_sites, row.unanalyzed_sink_sites), (1, 1));
            assert_eq!(
                nested,
                Ok(Some(
                    b"coverage=complete Unknown=1@2:29 StaticCandidate=0 EstablishedUnderModel=0 \"g.ts\""
                        .to_vec()
                ))
            );
            assert_eq!(
                edit(&project, name),
                expected(
                    "coverage=partial Unknown=1@2:29 StaticCandidate=0 EstablishedUnderModel=0",
                    name
                )
            );
        } else {
            assert_eq!(row.status, "partial");
            let (cause, calls) = if name == "c.ts" {
                ("DynamicCall", 1)
            } else {
                ("ParseError", 0)
            };
            assert_eq!(row.causes, [cause].into());
            assert_eq!(row.dynamic_calls, calls);
            assert_eq!(nested, Err(Reason::InsufficientCoverage));
            assert_eq!(
                edit(&project, name),
                Outcome::Unavailable(Reason::InsufficientCoverage)
            );
        }
    }
}

#[test]
fn project_event_sessions() {
    let files = [
        ("a.ts", "publishDraft(a);"),
        ("a.ts.ts", "publishDraft(a);"),
    ];
    let r = synthetic(Some(POLICY), &files);
    let changed = synthetic(Some(&format!("{POLICY}\n# revision\n")), &files);
    assert_ne!(r.inputs().project_digest, changed.inputs().project_digest);
    let mut sim = Simulator::default();
    let first = || event(&r, "a", "before_edit", "a.ts");
    assert_eq!(
        sim.respond_project(event(&r, "a", "invalid", "a.ts"), &r),
        Outcome::Unavailable(Reason::UnsupportedEvent)
    );
    assert_eq!(
        sim.respond_project(first(), &changed),
        Outcome::Unavailable(Reason::Stale)
    );
    assert_eq!(
        sim.respond_project(event(&r, "a", "after_edit", "a.ts"), &r),
        Outcome::Silent
    );
    assert_eq!(sim.respond_project(first(), &r), expected(ONE, "a.ts"));
    assert_eq!(sim.respond_project(first(), &r), Outcome::Silent);
    assert_eq!(
        sim.respond_project(first(), &changed),
        Outcome::Unavailable(Reason::Stale)
    );
    for (report, session, path) in [
        (&r, "ab", "a.ts"),
        (&r, "a", "a.ts.ts"),
        (&changed, "a", "a.ts"),
    ] {
        assert_eq!(
            sim.respond_project(event(report, session, "before_edit", path), report),
            expected(ONE, path)
        );
    }
}

#[test]
fn project_event_bytes() {
    let overlap_fields =
        format!("{CP_COUNTS} Unknown(UnsupportedLanguage)=3@12:9 sites=3 unanalyzed=3");
    let path = format!("src/{}.ts", "x".repeat(401 - overlap_fields.len() - 10));
    assert!(overlap_fields.len() + path.len() + 3 > 400);
    assert_eq!(
        edit(&overlap(&path), &path),
        Outcome::Brief(overlap_fields.into_bytes())
    );
    let name = "a:\"雪\n\r\t\u{85}\u{2028}\u{2029}\u{202e}\u{2066}.ts";
    let short = format!("{}{}.ts", "x".repeat(400 - ONE.len() - 9), "雪");
    let long = format!("a{short}");
    for (path, want) in [
        (
            name,
            format!(r#"{ONE} "a:\"雪\n\r\t\u0085\u2028\u2029\u202e\u2066.ts""#),
        ),
        (&short, format!("{ONE} \"{short}\"")),
        (&long, ONE.to_owned()),
    ] {
        let r = synthetic(Some(POLICY), &[(path, "publishDraft(a);")]);
        assert!(want.len() <= 400);
        assert_eq!(edit(&r, path), Outcome::Brief(want.into_bytes()));
    }
}
