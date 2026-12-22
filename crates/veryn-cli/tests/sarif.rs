//! The SARIF document must say exactly what the gcc stream says for the same input.
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::OnceLock,
    time::{SystemTime, UNIX_EPOCH},
};

#[path = "support/unparsed.rs"]
mod unparsed;
use unparsed::UNPARSED;

const TS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/ts");
const MIXED: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/universal/mixed"
);
const POLICY: &str = include_str!("../../../fixtures/universal/mixed/policy.toml");
const RULES: [&str; 12] = [
    "veryn.EstablishedUnderModel",
    "veryn.BoundedCheckCompleted",
    "veryn.StaticCandidate",
    "veryn.ReproducedViolation",
    "veryn.ReproducedRegression",
    "veryn.Unknown",
    "veryn.Conflict",
    "veryn.Unresolved",
    "veryn.UnknownObservation",
    "veryn.UnmodeledSink",
    "veryn.IncompleteCoverage",
    "veryn.UnverifiedSyntaxGuard",
];
const INCOMPLETE: &str = "veryn.IncompleteCoverage";

fn run(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("analyze")
        .arg(root)
        .args(args)
        .output()
        .unwrap()
}

fn text(root: &Path, args: &[&str]) -> String {
    let out = run(root, args);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{root:?} {args:?} {:?}",
        out.stderr
    );
    assert!(out.stderr.is_empty());
    String::from_utf8(out.stdout).unwrap()
}

/// A temporary project, as tests/universal.rs builds them.
fn project(files: &[(&str, &[u8])]) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("veryn-sarif-{}-{id}-{stamp}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    for (name, body) in files {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::File::create_new(path).unwrap().write_all(body).unwrap();
    }
    dir
}

/// The fixture with a skipped file: f01's sources plus one file that is not UTF-8.
fn skipped_project() -> PathBuf {
    let f01 = Path::new(TS).join("f01_login_vs_admin");
    let mut files: Vec<(String, Vec<u8>)> = vec![(
        "policy.toml".into(),
        fs::read(f01.join("policy.toml")).unwrap(),
    )];
    for entry in fs::read_dir(f01.join("src")).unwrap() {
        let path = entry.unwrap().path();
        let name = format!("src/{}", path.file_name().unwrap().to_str().unwrap());
        files.push((name, fs::read(path).unwrap()));
    }
    files.push(("src/bad.ts".into(), b"x\xff\n".to_vec()));
    let borrowed: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(name, body)| (name.as_str(), body.as_slice()))
        .collect();
    project(&borrowed)
}

/// Inputs of the existing project gcc tests that are built in a temporary directory.
fn temporary_projects() -> Vec<(String, PathBuf)> {
    let syntax = project(&[]);
    for entry in fs::read_dir(MIXED).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name() != "workflow.py" {
            fs::copy(entry.path(), syntax.join(entry.file_name())).unwrap();
        }
    }
    let policy = POLICY.as_bytes();
    let cp = Path::new(TS).join("cp01_workspace_family");
    let overlap_policy = fs::read_to_string(cp.join("policy.toml")).unwrap()
        + r#"
[[sink]]
callee = { lang = "typescript", module = "elsewhere", name = "saveWorkspace" }
action = "saveWorkspace"
resource = "arg:0"
"#;
    let mut overlap: Vec<(&str, Vec<u8>)> = vec![("policy.toml", overlap_policy.into_bytes())];
    for file in ["src/auth.ts", "src/db.ts", "src/workspace.ts"] {
        overlap.push((file, fs::read(cp.join(file)).unwrap()));
    }
    let overlap: Vec<(&str, &[u8])> = overlap.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    let mut projects = vec![
        ("mixed_without_python".into(), syntax),
        ("without_policy_empty".into(), project(&[])),
        (
            "without_policy".into(),
            project(&[("a.ts", b"publishDraft(x)")]),
        ),
        (
            "unknown_routes".into(),
            project(&[
                ("policy.toml", b"schema_version = 0"),
                ("a.TS", b""),
                (".ts", b""),
                ("plain", b""),
                ("other.zz", b""),
                ("a.d.ts", b""),
                ("b.D.ts", b""),
                ("README.md", b""),
                ("node_modules/a.ts", b""),
            ]),
        ),
        (
            "gcc_gaps".into(),
            project(&[
                ("policy.toml", policy),
                ("bad.py", b"def broken(:\n"),
                ("other.zz", b""),
                (
                    "good.ts",
                    "'雪'; a.publishDraft(x); b.publishDraft(x); PublishDraft(x);".as_bytes(),
                ),
            ]),
        ),
        ("gcc_overlap".into(), project(&overlap)),
        // No sink entry, so the parse gap is alone and the deep format stays.
        (
            "unparsed_alone".into(),
            project(&[
                ("policy.toml", b"schema_version = 0"),
                (
                    "a.ts",
                    &fs::read(Path::new(TS).join("u_parse_error_fatal/src/workspace.ts")).unwrap(),
                ),
            ]),
        ),
        ("skipped".into(), skipped_project()),
    ];
    if cfg!(unix) {
        projects.push((
            "escaped_paths".into(),
            project(&[
                ("policy.toml", policy),
                ("a%:\n\u{202e}.ts", b"publishDraft(x)"),
                ("z.x\n\u{202e}", b""),
                ("raw\\xff.ts", b""),
            ]),
        ));
    }
    projects
}

/// One gcc and one SARIF document for the same input and flags.
struct Case {
    name: String,
    root: PathBuf,
    /// Whether the input takes the project route (`--coverage`, or no deep fixture).
    project: bool,
    gcc: String,
    sarif: Value,
}

fn cases() -> &'static [Case] {
    static CASES: OnceLock<Vec<Case>> = OnceLock::new();
    CASES.get_or_init(|| {
        let mut inputs: Vec<(String, PathBuf, &'static [&'static str])> = Vec::new();
        let mut dirs: Vec<_> = fs::read_dir(TS)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        dirs.sort();
        assert_eq!(dirs.len(), 41);
        for dir in dirs {
            let name = dir.file_name().unwrap().to_str().unwrap().to_owned();
            inputs.push((format!("{name} legacy"), dir.clone(), &[]));
            inputs.push((format!("{name} project"), dir, &["--coverage"]));
        }
        inputs.push(("mixed".into(), PathBuf::from(MIXED), &[]));
        for (name, dir) in temporary_projects() {
            inputs.push((name, dir, &[]));
        }
        inputs
            .into_iter()
            .map(|(name, root, flags)| {
                let gcc = text(&root, &[flags, &["--format", "gcc"][..]].concat());
                let sarif = text(&root, &[flags, &["--format", "sarif"][..]].concat());
                assert!(
                    sarif.ends_with("}\n") && sarif.lines().count() == 1,
                    "{name}"
                );
                let sarif: Value = serde_json::from_str(&sarif).unwrap();
                let project = properties(&sarif).get("project").is_some();
                Case {
                    name,
                    root,
                    project,
                    gcc,
                    sarif,
                }
            })
            .collect()
    })
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap();
            assert_eq!(hex, hex.to_ascii_uppercase());
            out.push(u8::from_str_radix(hex, 16).unwrap());
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

/// (decoded path, line, byte column, message text) for each located gcc line.
fn gcc_located(gcc: &str) -> Vec<(String, u64, u64, String)> {
    gcc.lines()
        .filter(|line| !line.starts_with("veryn: note: "))
        .map(|line| {
            let (path, rest) = line.split_once(':').unwrap();
            let (row, rest) = rest.split_once(':').unwrap();
            let (column, rest) = rest.split_once(": ").unwrap();
            let (severity, message) = rest.split_once(": veryn ").unwrap();
            assert!(matches!(severity, "note" | "warning"), "{line}");
            (
                decode(path),
                row.parse().unwrap(),
                column.parse().unwrap(),
                message.to_owned(),
            )
        })
        .collect()
}

fn results(sarif: &Value) -> &[Value] {
    sarif["runs"][0]["results"].as_array().unwrap()
}

fn sarif_located(sarif: &Value) -> Vec<(String, u64, u64, String)> {
    results(sarif)
        .iter()
        .filter(|r| r["ruleId"] != INCOMPLETE)
        .map(|r| {
            let location = &r["locations"][0]["physicalLocation"];
            (
                decode(location["artifactLocation"]["uri"].as_str().unwrap()),
                location["region"]["startLine"].as_u64().unwrap(),
                r["properties"]["utf8Column"].as_u64().unwrap(),
                r["message"]["text"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn counters(object: &Value, names: &[&str]) -> String {
    names
        .iter()
        .map(|name| format!("{name}={}", object[*name].as_u64().unwrap()))
        .collect::<Vec<_>>()
        .join(" ")
}

const DEEP: [&str; 8] = [
    "files",
    "skipped",
    "excluded_dirs",
    "partial",
    "unknown_functions",
    "unknown_observations",
    "unmodeled_sinks",
    "obligations",
];

/// The gcc note lines, rebuilt from the run properties alone.
fn notes(properties: &Value) -> Vec<String> {
    let s = |v: &Value| v.as_str().unwrap().to_owned();
    let b = |v: &Value| v.as_bool().unwrap();
    let Some(project) = properties.get("project") else {
        return vec![format!(
            "veryn: note: coverage {}",
            counters(properties, &DEEP)
        )];
    };
    let mut lines = Vec::new();
    if let Some(deep) = properties.get("deep") {
        lines.push(format!(
            "veryn: note: deep coverage {}",
            counters(deep, &DEEP)
        ));
    }
    for file in properties["files"].as_array().unwrap() {
        let causes: BTreeSet<String> = file["causes"].as_array().unwrap().iter().map(s).collect();
        lines.push(format!(
            "veryn: note: file path={:?} language={:?} status={} causes={causes:?} enumeration_complete={}",
            s(&file["path"]),
            s(&file["language"]),
            s(&file["status"]),
            b(&file["enumeration_complete"])
        ));
    }
    for dir in properties["excluded_dirs"].as_array().unwrap() {
        lines.push(format!("veryn: note: excluded directory path={:?}", s(dir)));
    }
    for row in properties["non_source"].as_array().unwrap() {
        lines.push(format!(
            "veryn: note: non-source path={:?} kind={:?}",
            s(&row["path"]),
            s(&row["kind"])
        ));
    }
    for row in properties["languages"].as_array().unwrap() {
        lines.push(format!(
            "veryn: note: language={:?} {} enumeration_complete={}",
            s(&row["language"]),
            counters(
                row,
                &["files", "functions", "sink_sites", "unanalyzed_sink_sites"]
            ),
            b(&row["enumeration_complete"])
        ));
    }
    if let Some(entries) = properties.get("unmatched_policy_entries") {
        for e in entries.as_array().unwrap() {
            lines.push(format!(
                "veryn: note: policy entry matches no call: {}[{}] {} ({})",
                s(&e["kind"]),
                e["index"].as_u64().unwrap(),
                s(&e["callee"]),
                s(&e["reason"])
            ));
        }
    }
    lines.push(format!(
        "veryn: note: project coverage policy={:?} matching={} enumeration_complete={} lower_bound={} {}",
        s(&project["policy"]),
        s(&project["matching"]),
        b(&project["enumeration_complete"]),
        b(&project["lower_bound"]),
        counters(
            project,
            &[
                "files",
                "functions",
                "sink_sites",
                "unanalyzed_sink_sites",
                "dynamic_calls",
                "unmatched_calls",
                "excluded_dirs",
                "non_source"
            ]
        )
    ));
    // The shared route, file by file in path order, then the project totals.
    if let Some(shared) = properties.get("shared") {
        for file in shared.as_array().unwrap() {
            if !file["deep"].is_null() {
                lines.push(format!(
                    "veryn: note: shared route {}",
                    counters(&file["deep"], &DEEP)
                ));
            }
            if !file["failure"].is_null() {
                lines.push(format!(
                    "veryn: note: shared route failure path={:?} grammar={:?} failure={}",
                    s(&file["path"]),
                    s(&file["grammar"]),
                    s(&file["failure"])
                ));
            }
        }
        lines.push(format!(
            "veryn: note: project obligations {}",
            counters(
                &properties["obligations"],
                &[
                    "total",
                    "established",
                    "candidate",
                    "bounded",
                    "reproduced",
                    "unknown",
                    "conflict",
                    "unresolved"
                ]
            )
        ));
    } else {
        assert!(properties.get("obligations").is_none());
    }
    lines
}

fn properties(sarif: &Value) -> &Value {
    &sarif["runs"][0]["properties"]["veryn"]
}

#[test]
fn sarif_matches_gcc_records() {
    let all = cases();
    let mut located = 0;
    for case in all {
        let expected = gcc_located(&case.gcc);
        located += expected.len();
        assert_eq!(expected, sarif_located(&case.sarif), "{}", case.name);
        let gcc_notes: Vec<_> = case
            .gcc
            .lines()
            .filter(|line| line.starts_with("veryn: note: "))
            .collect();
        assert_eq!(gcc_notes, notes(properties(&case.sarif)), "{}", case.name);
    }
    assert!(located > 100);
    eprintln!(
        "sarif_matches_gcc_records: {} runs, {located} located results",
        all.len()
    );
}

fn uri_is_relative_and_encoded(uri: &str) {
    assert!(
        !uri.is_empty() && !uri.starts_with('/') && !uri.contains("//"),
        "{uri}"
    );
    assert!(
        !uri.split('/')
            .any(|segment| segment == ".." || segment == "."),
        "{uri}"
    );
    // A scheme would need an unencoded ':'.
    let bytes = uri.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == b'%' {
            assert!(
                bytes.len() >= i + 3
                    && bytes[i + 1..i + 3]
                        .iter()
                        .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(b)),
                "{uri}"
            );
            i += 3;
        } else {
            assert!(
                byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte),
                "{uri}"
            );
            i += 1;
        }
    }
}

fn kind_level(rule: &str) -> (&'static str, &'static str) {
    match rule {
        "veryn.EstablishedUnderModel" | "veryn.BoundedCheckCompleted" => ("pass", "none"),
        "veryn.StaticCandidate" | "veryn.ReproducedViolation" | "veryn.ReproducedRegression" => {
            ("fail", "warning")
        }
        "veryn.Unknown" | "veryn.Unresolved" | "veryn.UnknownObservation" | INCOMPLETE => {
            ("open", "none")
        }
        "veryn.Conflict" | "veryn.UnmodeledSink" => ("review", "none"),
        "veryn.UnverifiedSyntaxGuard" => ("informational", "none"),
        _ => panic!("unexpected rule {rule}"),
    }
}

#[test]
fn sarif_structure_valid() {
    for case in cases() {
        let sarif = &case.sarif;
        let raw = sarif.to_string();
        assert!(!raw.contains("startColumn"), "{}", case.name);
        assert_eq!(sarif["version"], "2.1.0");
        assert_eq!(
            sarif["$schema"],
            "https://json.schemastore.org/sarif-2.1.0.json"
        );
        assert_eq!(sarif.as_object().unwrap().len(), 3);
        let runs = sarif["runs"].as_array().unwrap();
        assert_eq!(runs.len(), 1);
        let run = runs[0].as_object().unwrap();
        let keys: Vec<_> = run.keys().map(String::as_str).collect();
        assert_eq!(keys, ["properties", "results", "tool"], "{}", case.name);
        let driver = &runs[0]["tool"]["driver"];
        assert_eq!(driver["name"], "veryn");
        assert_eq!(driver["semanticVersion"], env!("CARGO_PKG_VERSION"));
        let rules: Vec<_> = driver["rules"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                assert!(!r["shortDescription"]["text"].as_str().unwrap().is_empty());
                r["id"].as_str().unwrap()
            })
            .collect();
        assert_eq!(rules, RULES);
        for result in results(sarif) {
            let rule = result["ruleId"].as_str().unwrap();
            assert_eq!(RULES[result["ruleIndex"].as_u64().unwrap() as usize], rule);
            assert!(!result["message"]["text"].as_str().unwrap().is_empty());
            assert_eq!(
                (
                    result["kind"].as_str().unwrap(),
                    result["level"].as_str().unwrap()
                ),
                kind_level(rule),
                "{}",
                case.name
            );
            if rule == INCOMPLETE {
                assert!(result.get("locations").is_none());
                continue;
            }
            let locations = result["locations"].as_array().unwrap();
            assert_eq!(locations.len(), 1);
            let physical = &locations[0]["physicalLocation"];
            assert_eq!(physical["artifactLocation"]["uriBaseId"], "SRCROOT");
            assert!(physical["region"]["startLine"].as_u64().unwrap() >= 1);
            assert_eq!(physical["region"].as_object().unwrap().len(), 1);
            assert!(result["properties"]["utf8Column"].as_u64().unwrap() >= 1);
            uri_is_relative_and_encoded(physical["artifactLocation"]["uri"].as_str().unwrap());
            let fingerprint = result.get("partialFingerprints");
            if rules[..8].contains(&rule)
                && result["message"]["text"].as_str().unwrap().contains(" id=")
            {
                let id = &fingerprint.unwrap()["veryn/taskId/v1"];
                assert!(
                    result["message"]["text"]
                        .as_str()
                        .unwrap()
                        .ends_with(&format!(" id={}", id.as_str().unwrap()))
                );
            } else {
                assert!(fingerprint.is_none(), "{}", case.name);
            }
        }
    }
}

#[test]
fn sarif_is_deterministic() {
    let cp = Path::new(TS).join("cp01_workspace_family");
    for root in [cp.as_path(), Path::new(MIXED)] {
        for coverage in [&[][..], &["--coverage"]] {
            let args = |extra: &[&'static str]| -> Vec<&'static str> {
                [coverage, &["--format", "sarif"][..], extra].concat()
            };
            let reference = text(root, &args(&[]));
            for extra in [
                &[][..],
                &["--threads", "1"],
                &["--threads", "4"],
                &["--debug-shuffle-input", "7"],
                &["--threads", "1", "--debug-shuffle-input", "7"],
                &["--threads", "4", "--debug-shuffle-input", "0"],
            ] {
                assert_eq!(reference, text(root, &args(extra)), "{root:?} {extra:?}");
            }
        }
    }
}

#[test]
fn sarif_unknown_is_never_pass() {
    let (mut unknown, mut established, mut pass_total) = (0, 0, 0);
    for case in cases() {
        let mut pass = 0;
        for result in results(&case.sarif) {
            let message = result["message"]["text"].as_str().unwrap();
            let rule = result["ruleId"].as_str().unwrap();
            let kind = result["kind"].as_str().unwrap();
            let undecided = [
                "Unknown(",
                "UnknownObservation(",
                "Unresolved",
                "Conflict",
                "IncompleteCoverage(",
            ]
            .iter()
            .any(|prefix| message.starts_with(prefix));
            let proof = matches!(
                rule,
                "veryn.EstablishedUnderModel" | "veryn.BoundedCheckCompleted"
            );
            if undecided || !proof {
                assert_ne!(kind, "pass", "{} {message}", case.name);
            }
            // Pass if and only if the rule is one of the two proof classes.
            let index = result["ruleIndex"].as_u64().unwrap();
            assert_eq!(kind == "pass", index <= 1, "{} {message}", case.name);
            if kind == "pass" {
                pass += 1;
            }
            if message.starts_with("Unknown(") {
                unknown += 1;
            }
            if message.starts_with("EstablishedUnderModel") {
                established += 1;
            }
        }
        let notes = case
            .gcc
            .lines()
            .filter(|line| {
                line.contains(": note: veryn EstablishedUnderModel id=")
                    || line.contains(": note: veryn BoundedCheckCompleted id=")
            })
            .count();
        assert_eq!(pass, notes, "{}", case.name);
        pass_total += pass;
    }
    assert!(unknown > 0 && established > 0 && pass_total == established);
}

#[test]
fn sarif_cli_options() {
    let pass = Path::new(TS).join("f03_alt_branch_join");
    let candidate = Path::new(TS).join("f01_login_vs_admin");
    for root in [&pass, &candidate] {
        let compact = text(root, &["--format", "sarif"]);
        assert_eq!(compact, text(root, &["--format=sarif"]));
        let pretty = text(root, &["--format", "sarif", "--pretty"]);
        assert_eq!(pretty, text(root, &["--format=sarif", "--pretty"]));
        assert_ne!(pretty, compact);
        assert!(pretty.lines().count() > 1 && pretty.ends_with("}\n"));
        let a: Value = serde_json::from_str(&compact).unwrap();
        let b: Value = serde_json::from_str(&pretty).unwrap();
        assert_eq!(a, b);
        let pretty_project = text(root, &["--coverage", "--format", "sarif", "--pretty"]);
        assert_eq!(
            serde_json::from_str::<Value>(&pretty_project).unwrap(),
            serde_json::from_str::<Value>(&text(root, &["--coverage", "--format=sarif"])).unwrap()
        );
    }
    let missing = pass.join("absent");
    for root in [pass.as_path(), candidate.as_path(), missing.as_path()] {
        let gcc = run(root, &["--format", "gcc"]);
        let sarif = run(root, &["--format", "sarif"]);
        assert_eq!(gcc.status.code(), sarif.status.code(), "{root:?}");
        assert_eq!(gcc.stdout.is_empty(), sarif.stdout.is_empty());
    }
    assert_eq!(run(&missing, &["--format", "sarif"]).status.code(), Some(1));
    for args in [
        &["--format", "xml"][..],
        &["--format=xml"],
        &["--format", "SARIF"],
        &["--format=sarif="],
        &["--format", "sarif", "--pretty", "--pretty"],
        &["--format=sarif", "--format=gcc"],
        &["--format", "sarif", "--extra"],
        &["--pretty", "--format", "sarif"],
        &["--format", "sarif", "--threads", "0"],
    ] {
        let out = run(&pass, args);
        assert_eq!(out.status.code(), Some(64), "{args:?}");
        assert!(out.stdout.is_empty());
        let usage = String::from_utf8(out.stderr).unwrap();
        assert!(usage.contains("<json|summary|gcc|sarif>"), "{usage}");
    }
}

fn incomplete(case: &Case) -> Vec<&Value> {
    results(&case.sarif)
        .iter()
        .filter(|r| r["ruleId"] == INCOMPLETE)
        .collect()
}

fn find(name: &str) -> &'static Case {
    cases().iter().find(|c| c.name == name).unwrap()
}

#[test]
fn sarif_incomplete_coverage_is_never_silent() {
    // Exactly one gap result, last, with the gcc counters; none when nothing is missing.
    let mut gaps = BTreeSet::new();
    let mut complete = BTreeSet::new();
    for case in cases() {
        let found = incomplete(case);
        let last = results(&case.sarif).last();
        let p = properties(&case.sarif);
        let (expected, has_gap) = if case.project {
            let reasons: Vec<&str> = p["incomplete"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r.as_str().unwrap())
                .collect();
            let mut sorted = reasons.clone();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(reasons, sorted, "{}", case.name);
            (
                format!("IncompleteCoverage({})", reasons.join(",")),
                !reasons.is_empty(),
            )
        } else {
            let count = |name: &str| p[name].as_u64().unwrap();
            let unlocated = count("unknown_observations")
                - results(&case.sarif)
                    .iter()
                    .filter(|r| r["ruleId"] == "veryn.UnknownObservation")
                    .count() as u64;
            (
                format!(
                    "IncompleteCoverage(skipped={},partial={},unknown_functions={},unlocated_observations={unlocated})",
                    count("skipped"),
                    count("partial"),
                    count("unknown_functions")
                ),
                count("skipped") + count("partial") + count("unknown_functions") + unlocated > 0,
            )
        };
        if has_gap {
            assert_eq!(found.len(), 1, "{}", case.name);
            assert_eq!(Some(found[0]), last);
            assert_eq!(
                found[0]["message"]["text"],
                expected.as_str(),
                "{}",
                case.name
            );
            assert_eq!(
                (found[0]["kind"].as_str(), found[0]["level"].as_str()),
                (Some("open"), Some("none"))
            );
            assert!(results(&case.sarif).iter().any(|r| r["kind"] != "pass"));
            gaps.insert(case.name.as_str());
        } else {
            assert!(found.is_empty(), "{}", case.name);
            complete.insert(case.name.as_str());
        }
    }
    // Each gap counter is exercised, and fully covered inputs exist on both routes.
    let message = |name: &str| {
        incomplete(find(name))[0]["message"]["text"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert!(message("skipped").contains("skipped=1,"));
    assert!(message("cp01_workspace_family legacy").contains("partial=1,"));
    assert!(message("u_unmodeled_decorator legacy").contains("unknown_functions=1,"));
    assert!(message("unparsed_alone").ends_with("unlocated_observations=1)"));
    // These have an unmatched sink as well. The parse gap is named beside it.
    for name in UNPARSED {
        // Only the recovered parse leaves a call to count.
        let calls = if name == "u_parse_error_recovered" {
            "unmatched_calls,"
        } else {
            ""
        };
        assert_eq!(
            message(&format!("{name} legacy")),
            format!(
                "IncompleteCoverage(analysis_unknowns,enumeration_incomplete,file_causes,file_enumeration_incomplete,files_not_indexed,lower_bound,parse_error,{calls}unmatched_policy_entries)"
            )
        );
    }
    assert!(message("f03_alt_branch_join project").contains("file_causes"));
    assert!(message("mixed_without_python").contains("no_deep_analysis"));
    assert!(!message("mixed").contains("no_deep_analysis"));
    assert!(message("without_policy_empty").contains("no_policy"));
    assert!(complete.contains("f01_login_vs_admin legacy"));
    assert!(complete.contains("f01_login_vs_admin project"));
    assert!(
        gaps.contains("f03_alt_branch_join project")
            && complete.contains("f03_alt_branch_join legacy")
    );
    // A gap with no located result at all is still reported.
    for name in ["unparsed_alone", "u_parse_error_semantic legacy"] {
        let case = find(name);
        assert_eq!(results(&case.sarif).len(), 1, "{name}");
        assert!(gcc_located(&case.gcc).is_empty());
    }
}

/// The reasons `veryn diff` gives for the head side of `<dir> <dir>`.
fn diff_reasons(root: &Path) -> Vec<String> {
    let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("diff")
        .arg(root)
        .arg(root)
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(out.stderr.is_empty(), "{root:?} {out:?}");
    let diff: Value = serde_json::from_slice(&out.stdout).unwrap();
    let reasons: Vec<String> = diff["head"]["incomplete"]
        .as_array()
        .unwrap_or_else(|| panic!("{root:?} {diff}"))
        .iter()
        .map(|r| r.as_str().unwrap().to_owned())
        .collect();
    // A self-diff has no attention items, so it exits 0 exactly when complete.
    let expected = if reasons.is_empty() { 0 } else { 3 };
    assert_eq!(out.status.code(), Some(expected), "{root:?} {diff}");
    reasons
}

#[test]
fn sarif_project_gaps_match_diff_incompleteness() {
    // On the project route, a gap result appears exactly when `veryn diff` calls the
    // same input incomplete, and it names the same reasons.
    let mut seen = BTreeSet::new();
    let (mut runs, mut complete) = (0, 0);
    for case in cases().iter().filter(|case| case.project) {
        let expected = diff_reasons(&case.root);
        let p = properties(&case.sarif);
        let reasons: Vec<String> = p["incomplete"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(reasons, expected, "{}", case.name);
        let found = incomplete(case);
        if expected.is_empty() {
            assert!(found.is_empty(), "{}", case.name);
            complete += 1;
        } else {
            assert_eq!(found.len(), 1, "{}", case.name);
            assert_eq!(
                found[0]["message"]["text"],
                format!("IncompleteCoverage({})", expected.join(",")),
                "{}",
                case.name
            );
        }
        seen.extend(expected);
        runs += 1;
    }
    // Every temporary project except `skipped` and `unparsed_alone` (TypeScript projects
    // with a policy, which take the legacy route) is on the project route. So are the
    // runs without --coverage of the three fixtures with an unmatched sink.
    assert!(!find("skipped").project && !find("unparsed_alone").project);
    let promoted: Vec<_> = cases()
        .iter()
        .filter(|case| case.project)
        .filter_map(|case| case.name.strip_suffix(" legacy"))
        .collect();
    assert_eq!(promoted, UNPARSED);
    assert_eq!(
        runs,
        41 + UNPARSED.len() + 1 + temporary_project_count() - 2
    );
    for reason in [
        "no_policy",
        "no_deep_analysis",
        "lower_bound",
        "unanalyzed_sink_sites",
        "dynamic_calls",
        "file_causes",
        "skipped_files",
        "unknown_functions",
        "analysis_unknowns",
        "functions_not_complete",
    ] {
        assert!(seen.contains(reason), "{reason} never exercised: {seen:?}");
    }
    let mixed = diff_reasons(&find("mixed_without_python").root);
    assert!(mixed.iter().any(|r| r == "no_deep_analysis"), "{mixed:?}");
    let mixed = diff_reasons(Path::new(MIXED));
    assert!(!mixed.iter().any(|r| r == "no_deep_analysis"), "{mixed:?}");
    eprintln!(
        "sarif_project_gaps_match_diff_incompleteness: {runs} runs, {complete} complete, reasons {seen:?}"
    );
}

fn temporary_project_count() -> usize {
    if cfg!(unix) { 9 } else { 8 }
}

fn find_by_fingerprint<'a>(case: &'a Case, prefix: &str) -> &'a Value {
    let matches: Vec<&Value> = results(&case.sarif)
        .iter()
        .filter(|r| {
            r.get("partialFingerprints")
                .and_then(|fp| fp.get("veryn/taskId/v1"))
                .and_then(Value::as_str)
                .is_some_and(|id| id.starts_with(prefix))
        })
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "expected one result with fingerprint prefix {prefix} in {}",
        case.name
    );
    matches[0]
}

#[test]
fn sarif_code_flow_follows_path_witness() {
    let expected: Value = serde_json::json!([{
        "threadFlows": [{
            "locations": [
                {
                    "executionOrder": 1,
                    "location": {
                        "message": { "text": "\"branch false\"" },
                        "physicalLocation": {
                            "artifactLocation": { "uri": "src/workspace.ts", "uriBaseId": "SRCROOT" },
                            "region": { "startLine": 7 }
                        },
                        "properties": { "utf8Column": 7 }
                    }
                },
                {
                    "executionOrder": 2,
                    "location": {
                        "message": { "text": "\"no derivation for ws#0.id@0\"" },
                        "physicalLocation": {
                            "artifactLocation": { "uri": "src/workspace.ts", "uriBaseId": "SRCROOT" },
                            "region": { "startLine": 9 }
                        },
                        "properties": { "utf8Column": 9 }
                    }
                }
            ]
        }]
    }]);
    for name in ["f03_twin legacy", "f03_twin project"] {
        let case = find(name);
        let entry = find_by_fingerprint(case, "b3:272884bc");
        assert_eq!(entry["ruleId"], "veryn.StaticCandidate", "{name}");
        assert_eq!(entry["codeFlows"], expected, "{name}");
        assert!(entry.get("relatedLocations").is_none(), "{name}");
    }
}

#[test]
fn sarif_related_locations_name_near_misses() {
    let cp01_related: Value = serde_json::json!([{
        "id": 1,
        "message": {
            "text": "near miss: check \"requireWorkspaceAdmin\" covers \"ws#0\", not \"other#0\""
        },
        "physicalLocation": {
            "artifactLocation": { "uri": "src/workspace.ts", "uriBaseId": "SRCROOT" },
            "region": { "startLine": 19 }
        },
        "properties": { "utf8Column": 9 }
    }]);
    for name in [
        "cp01_workspace_family legacy",
        "cp01_workspace_family project",
    ] {
        let case = find(name);
        let cand = find_by_fingerprint(case, "b3:83c2327d");
        assert_eq!(cand["ruleId"], "veryn.StaticCandidate", "{name}");
        let locs = cand["codeFlows"][0]["threadFlows"][0]["locations"]
            .as_array()
            .unwrap();
        assert_eq!(locs.len(), 1, "{name}");
        assert_eq!(locs[0]["executionOrder"], 1, "{name}");
        assert_eq!(
            locs[0]["location"]["physicalLocation"]["region"]["startLine"], 20,
            "{name}"
        );
        assert_eq!(locs[0]["location"]["properties"]["utf8Column"], 9, "{name}");
        assert_eq!(
            locs[0]["location"]["message"]["text"], "\"no derivation for other#0\"",
            "{name}"
        );
        assert_eq!(cand["relatedLocations"], cp01_related, "{name}");

        for prefix in ["b3:a745081c", "b3:0eff03c9"] {
            let other = find_by_fingerprint(case, prefix);
            assert!(other.get("codeFlows").is_none(), "{name} {prefix}");
            assert!(other.get("relatedLocations").is_none(), "{name} {prefix}");
        }
    }

    for name in ["fwr_wrong_row legacy", "fwr_wrong_row project"] {
        let case = find(name);
        let cand = find_by_fingerprint(case, "b3:272884bc");
        assert_eq!(cand["ruleId"], "veryn.StaticCandidate", "{name}");
        let locs = cand["codeFlows"][0]["threadFlows"][0]["locations"]
            .as_array()
            .unwrap();
        assert_eq!(locs.len(), 1, "{name}");
        assert_eq!(
            locs[0]["location"]["physicalLocation"]["region"]["startLine"], 6,
            "{name}"
        );
        assert_eq!(locs[0]["location"]["properties"]["utf8Column"], 9, "{name}");
        assert_eq!(
            locs[0]["location"]["message"]["text"], "\"no derivation for body#0.targetId@0\"",
            "{name}"
        );
        let related = cand["relatedLocations"].as_array().unwrap();
        assert_eq!(related.len(), 1, "{name}");
        assert_eq!(related[0]["id"], 1, "{name}");
        assert_eq!(
            related[0]["physicalLocation"]["region"]["startLine"], 5,
            "{name}"
        );
        assert_eq!(related[0]["properties"]["utf8Column"], 9, "{name}");
        assert_eq!(
            related[0]["message"]["text"],
            "near miss: check \"requireWorkspaceAdmin\" covers \"ws#0\", not \"body#0.targetId@0\"",
            "{name}"
        );
    }
}

#[test]
fn sarif_flows_only_on_failing_results() {
    let failing = [
        "veryn.StaticCandidate",
        "veryn.ReproducedViolation",
        "veryn.ReproducedRegression",
    ];
    let mut ts_cases = 0usize;
    let mut ts_static_candidates = 0usize;
    let mut ts_code_flows = 0usize;
    let mut ts_related = 0usize;
    let mut related_cases = BTreeSet::new();
    for case in cases() {
        let is_ts = case.root.starts_with(TS);
        if is_ts {
            ts_cases += 1;
        }
        for entry in results(&case.sarif) {
            let rule_id = entry["ruleId"].as_str().unwrap();
            let has_flows = entry.get("codeFlows").is_some();
            let has_related = entry.get("relatedLocations").is_some();
            if has_flows || has_related {
                assert!(
                    failing.contains(&rule_id),
                    "non-failing rule {rule_id} carries flows in {}",
                    case.name
                );
            }
            if let Some(flows) = entry.get("codeFlows") {
                let locs = flows[0]["threadFlows"][0]["locations"].as_array().unwrap();
                let orders: Vec<u64> = locs
                    .iter()
                    .map(|l| l["executionOrder"].as_u64().unwrap())
                    .collect();
                let expected: Vec<u64> = (1..=locs.len() as u64).collect();
                assert_eq!(orders, expected, "{}", case.name);
            }
            if let Some(related) = entry.get("relatedLocations") {
                let list = related.as_array().unwrap();
                let ids: Vec<u64> = list.iter().map(|r| r["id"].as_u64().unwrap()).collect();
                let expected: Vec<u64> = (1..=list.len() as u64).collect();
                assert_eq!(ids, expected, "{}", case.name);
            }
            if is_ts {
                if rule_id == "veryn.StaticCandidate" {
                    ts_static_candidates += 1;
                }
                if has_flows {
                    ts_code_flows += 1;
                }
                if has_related {
                    ts_related += 1;
                    related_cases.insert(case.name.clone());
                }
            }
        }
    }
    assert_eq!(ts_cases, 82);
    assert_eq!(ts_static_candidates, 22);
    assert_eq!(ts_code_flows, 22);
    assert_eq!(ts_related, 8);
    let expected_related: BTreeSet<String> = [
        "cp01_workspace_family legacy",
        "cp01_workspace_family project",
        "fwr_wrong_row legacy",
        "fwr_wrong_row project",
        "fwr_via_loader legacy",
        "fwr_via_loader project",
        "loop_guard_twin legacy",
        "loop_guard_twin project",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    assert_eq!(related_cases, expected_related);
}
