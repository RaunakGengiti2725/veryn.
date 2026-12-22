use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use veryn_core::{canon::to_compact_document, id::RepoPath, report::project::ProjectReport};
use veryn_store::capture::{self, ProjectOptions};
use veryn_verify::cold;

#[path = "support/unparsed.rs"]
mod unparsed;

const MIXED: &str = "../../fixtures/universal/mixed";
const CP: &str = "../../fixtures/ts/cp01_workspace_family";
const POLICY: &str = include_str!("../../../fixtures/universal/mixed/policy.toml");

fn run(root: impl AsRef<Path>, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("analyze")
        .arg(root.as_ref())
        .args(args)
        .output()
        .unwrap()
}

fn text(root: impl AsRef<Path>, args: &[&str]) -> String {
    let o = run(root, args);
    assert!(o.status.success() && o.stderr.is_empty(), "{o:?}");
    String::from_utf8(o.stdout).unwrap()
}

fn json_report(root: impl AsRef<Path>) -> Value {
    serde_json::from_str(&text(root, &["--format=json"])).unwrap()
}

fn reference(root: &Path) -> ProjectReport {
    let s = capture::project(
        root,
        &RepoPath::new("policy.toml").unwrap(),
        &ProjectOptions::new(Arc::new(cold::classify_project_path)),
    )
    .unwrap();
    cold::analyze_project(&s).unwrap()
}

fn project(files: &[(&str, &str)]) -> PathBuf {
    // Parallel tests can read the same clock tick.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("veryn-report-{}-{id}-{stamp}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    for (name, body) in files {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::File::create_new(path)
            .unwrap()
            .write_all(body.as_bytes())
            .unwrap();
    }
    dir
}

#[test]
fn universal_default_summary() {
    for root in [MIXED, CP] {
        let s = text(root, &[]);
        assert!(s.starts_with("veryn. project summary v1\n"));
        assert_eq!(s, text(root, &["--coverage"]));
        assert_eq!(s, text(root, &["--format", "summary", "--coverage"]));
    }
}

#[test]
fn universal_format_selection() {
    assert_eq!(json_report(CP)["schema"], "veryn.analysis/0");
    let forced = text(CP, &["--coverage", "--format=json"]);
    assert_eq!(forced, to_compact_document(&reference(Path::new(CP))));
    assert_eq!(
        forced,
        text(CP, &["--format", "json", "--threads", "2", "--coverage"])
    );
    let p = project(&[
        ("policy.toml", "schema_version = 0\n"),
        ("a.ts", "f()"),
        ("a.py", "f()"),
    ]);
    let r = json_report(p);
    assert_eq!(r["schema"], "veryn.analysis/1");
    assert_eq!(r["analysis"]["schema"], "veryn.analysis/0");
    assert_eq!(r["coverage"]["languages"].as_array().unwrap().len(), 2);
}

#[test]
fn universal_mixed_exact() {
    let r = json_report(MIXED);
    let pretty: Value =
        serde_json::from_str(&text(MIXED, &["--format", "json", "--pretty"])).unwrap();
    assert_eq!(r, pretty);
    assert_eq!(r["schema"], "veryn.analysis/1");
    assert_eq!(r["policy_status"], "loaded");
    assert!(r["analysis"].is_null());
    let c = &r["coverage"];
    assert_eq!(c["files"].as_array().unwrap().len(), 8);
    assert_eq!(c["functions"], 7);
    assert_eq!(c["sink_sites"], 7);
    assert_eq!(c["unanalyzed_sink_sites"], 7);
    assert_eq!(c["enumeration_complete"], false);
    assert_eq!(c["lower_bound"], true);
    assert_eq!(c["files"][7]["causes"], json!(["unknown_language"]));
    let s = text(MIXED, &[]);
    assert!(s.contains("lower bounds") && s.contains("workflow.unknown"));
    // The Python sink takes the shared route; its guard stays a syntax hint.
    assert_eq!(r["syntax_sinks"].as_array().unwrap().len(), 6);
    assert_eq!(r["syntax_guards"].as_array().unwrap().len(), 7);
    let mut sinks = r["syntax_sinks"].as_array().unwrap().iter();
    for (i, (lang, sink, guard)) in [
        ("csharp", "Workflow.cs:5:9", "Workflow.cs:4:9"),
        ("go", "workflow.go:6:5", "workflow.go:5:5"),
        ("java", "Workflow.java:5:9", "Workflow.java:4:9"),
        ("php", "workflow.php:5:5", "workflow.php:4:5"),
        ("python", "workflow.py:4:5", "workflow.py:3:5"),
        ("ruby", "workflow.rb:4:3", "workflow.rb:3:3"),
        ("typescript", "workflow.ts:3:10", "workflow.ts:2:22"),
    ]
    .into_iter()
    .enumerate()
    {
        let g = &r["syntax_guards"][i];
        assert_eq!(g["at"], guard);
        assert_eq!(g["language"], lang);
        assert_eq!(g["scope_unverified"], true);
        if lang == "python" {
            let file = &r["shared"]["workflow.py"];
            assert_eq!(file["failure"], Value::Null);
            assert_eq!(file["report"]["obligations"], json!([]));
            let u = &file["unmatched"].as_array().unwrap()[..];
            assert_eq!(u.len(), 1);
            assert_eq!(u[0]["at"], sink);
            assert_eq!(u[0]["causes"], json!(["UnsupportedResolution"]));
            assert!(s.contains(&format!(
                "{sink}: warning: veryn Unknown(UnsupportedResolution) shared sink"
            )));
        } else {
            let a = sinks.next().unwrap();
            assert_eq!(a["at"], sink);
            assert_eq!(a["language"], lang);
            assert_eq!(a["state"], json!({"Unknown":["UnsupportedLanguage"]}));
            assert!(s.contains(&format!(
                "{sink}: warning: veryn Unknown(UnsupportedLanguage)"
            )));
        }
        assert!(s.contains(&format!("{guard}: note: veryn unverified syntax guard")));
        assert!(s.contains(&format!("language=\"{lang}\" files=1 functions=1 sink_sites=1 unanalyzed_sink_sites=1 enumeration_complete=true")));
    }
    assert!(sinks.next().is_none());
}

#[test]
fn universal_without_policy() {
    for p in [project(&[]), project(&[("a.ts", "publishDraft(x)")])] {
        let r = json_report(&p);
        assert_eq!(r["policy_status"], "no policy");
        assert_eq!(r["coverage"]["matching_available"], false);
        assert_eq!(r["coverage"]["sink_sites"], 0);
        assert!(r["analysis"].is_null());
        for flags in [&[][..], &["--format=gcc"]] {
            let out = text(&p, flags);
            assert!(out.contains("no policy") && out.contains("matching=unavailable"));
            assert!(out.contains("enumeration_complete=false lower_bound=true"));
        }
    }
}

#[test]
fn universal_invalid_policy() {
    for policy in ["", "not toml"] {
        let p = project(&[("policy.toml", policy)]);
        for args in [&[][..], &["--format=gcc"], &["--coverage", "--format=json"]] {
            let out = run(&p, args);
            assert_eq!(out.status.code(), Some(1));
            assert!(out.stdout.is_empty() && !out.stderr.is_empty());
        }
    }
}

#[test]
fn universal_unknown_routes() {
    let p = project(&[
        ("policy.toml", "schema_version = 0"),
        ("a.TS", ""),
        (".ts", ""),
        ("plain", ""),
        ("other.zz", ""),
        ("a.d.ts", ""),
        ("b.D.ts", ""),
        ("README.md", ""),
        ("node_modules/a.ts", ""),
    ]);
    let r = json_report(&p);
    let c = &r["coverage"];
    let files = c["files"].as_array().unwrap();
    assert_eq!(files.len(), 6);
    for name in ["a.TS", ".ts", "plain", "other.zz", "a.d.ts", "b.D.ts"] {
        assert_eq!(files.iter().filter(|f| f["path"] == name).count(), 1);
    }
    assert_eq!(c["excluded_dirs"], json!(["node_modules"]));
    assert!(!c["non_source"]["README.md"].is_null());
    for flags in [&[][..], &["--format=gcc"]] {
        let s = text(&p, flags);
        for key in [
            "StrictSourceUnavailable",
            "README.md",
            "node_modules",
            "other.zz",
            "plain",
            "a.d.ts",
        ] {
            assert!(s.contains(key), "{s}");
        }
    }
}

fn fixtures() -> Vec<PathBuf> {
    let dirs: Vec<_> = fs::read_dir("../../fixtures/ts")
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(dirs.len(), 41);
    dirs
}

#[test]
fn universal_legacy_bytes() {
    assert_eq!(
        text(CP, &["--format", "summary"]),
        fs::read_to_string(Path::new(CP).join("expected.summary")).unwrap()
    );
    for dir in fixtures() {
        assert_eq!(
            unparsed::deep_report(&dir, &text(&dir, &["--format=json", "--pretty"])),
            fs::read_to_string(dir.join("expected.json")).unwrap()
        );
        let summary = text(&dir, &["--format", "summary"]);
        // The project summary of the three fixtures holds the deep one as its first part.
        let name = dir.file_name().unwrap().to_str().unwrap();
        let head = if unparsed::UNPARSED.contains(&name) {
            "veryn. project summary v1\nDeep analysis (subtotal)\nveryn. summary v0\n"
        } else {
            "veryn. summary v0\n"
        };
        assert!(summary.starts_with(head), "{name}");
        assert!(text(&dir, &[]).contains(&summary));
    }
}

#[test]
fn universal_gcc_legacy_bytes() {
    for dir in fixtures() {
        let legacy = text(&dir, &["--format=gcc"]);
        assert_eq!(legacy, text(&dir, &["--format", "gcc"]));
        let forced = text(&dir, &["--coverage", "--format=gcc"]);
        assert!(
            forced.starts_with(
                &legacy.replace("veryn: note: coverage ", "veryn: note: deep coverage ")
            )
        );
    }
}

fn check_positions(root: &Path) -> (Value, String) {
    let r = json_report(root);
    let gcc = text(root, &["--format=gcc"]);
    let mut rows = gcc.lines().filter(|s| !s.starts_with("veryn: note: "));
    if !r["analysis"].is_null() {
        deep_rows(&mut rows, &r["analysis"]);
    }
    syntax_rows(&mut rows, &r);
    // Each shared-route file follows: its deep rows, then its unmatched sinks.
    if let Some(shared) = r["shared"].as_object() {
        for file in shared.values() {
            if !file["report"].is_null() {
                deep_rows(&mut rows, &file["report"]);
            }
            for u in file["unmatched"].as_array().unwrap() {
                let causes: Vec<&str> = u["causes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|c| c.as_str().unwrap())
                    .collect();
                assert_eq!(
                    rows.next().unwrap(),
                    format!(
                        "{}: warning: veryn Unknown({}) shared sink grammar={} callee={}",
                        u["at"].as_str().unwrap(),
                        causes.join(","),
                        file["grammar"],
                        u["callee"]
                    )
                );
            }
        }
    }
    assert_eq!(rows.next(), None);
    // The project coverage note closes the project part; shared-route notes
    // may follow it.
    let last = gcc
        .lines()
        .find(|l| l.starts_with("veryn: note: project coverage "))
        .unwrap();
    if r["shared"].as_object().is_none_or(|s| s.is_empty()) {
        assert_eq!(gcc.lines().last(), Some(last));
    }
    for field in [
        "functions",
        "sink_sites",
        "unanalyzed_sink_sites",
        "lower_bound",
        "dynamic_calls",
        "unmatched_calls",
    ] {
        assert!(
            last.split_whitespace()
                .any(|part| part == format!("{field}={}", r["coverage"][field]))
        );
    }
    (r, gcc)
}

fn deep_rows<'a>(rows: &mut impl Iterator<Item = &'a str>, deep: &Value) {
    for task in deep["obligations"].as_array().unwrap() {
        let row = rows.next().unwrap();
        assert!(row.starts_with(task["site"]["at"].as_str().unwrap()));
        assert!(row.ends_with(&format!("id={}", task["id"].as_str().unwrap())));
    }
    for u in deep["unknowns"].as_array().unwrap() {
        if let Some(at) = u["at"].as_str() {
            assert_eq!(
                rows.next().unwrap(),
                format!(
                    "{at}: warning: veryn UnknownObservation({})",
                    u["cause"].as_str().unwrap()
                )
            );
        }
    }
    for u in deep["coverage"]["unmodeled_sinks"].as_array().unwrap() {
        assert_eq!(
            rows.next().unwrap(),
            format!(
                "{}: warning: veryn UnmodeledSink",
                u["at"].as_str().unwrap()
            )
        );
    }
}

fn syntax_rows<'a>(rows: &mut impl Iterator<Item = &'a str>, r: &Value) {
    for (key, label) in [
        (
            "syntax_sinks",
            "warning: veryn Unknown(UnsupportedLanguage) syntax sink",
        ),
        ("syntax_guards", "note: veryn unverified syntax guard"),
    ] {
        for obs in r[key].as_array().unwrap() {
            let at = obs["at"].as_str().unwrap();
            let (path, pos) = at.rsplit_once(':').unwrap();
            let (file, line) = path.rsplit_once(':').unwrap();
            let escaped = file
                .replace('%', "%25")
                .replace(':', "%3A")
                .replace('\n', "%0A")
                .replace('\u{202e}', "%E2%80%AE");
            assert_eq!(
                rows.next().unwrap(),
                format!(
                    "{escaped}:{line}:{pos}: {label} language={} callee={}",
                    obs["language"], obs["callee"]
                )
            );
        }
    }
    for file in r["coverage"]["files"].as_array().unwrap() {
        for d in file["diagnostics"].as_array().unwrap() {
            assert_eq!(
                rows.next().unwrap(),
                format!(
                    "{}: warning: veryn {} language={}",
                    d["at"].as_str().unwrap(),
                    d["cause"].as_str().unwrap(),
                    file["language"]
                )
            );
        }
    }
}

#[test]
fn universal_gcc_mixed() {
    let (_, gcc) = check_positions(Path::new(MIXED));
    // Six syntax sinks plus the shared-route Python sink.
    assert_eq!(gcc.matches("Unknown(UnsupportedLanguage)").count(), 6);
    assert_eq!(
        gcc.matches("Unknown(UnsupportedResolution) shared sink")
            .count(),
        1
    );
    assert_eq!(gcc.matches("unverified syntax guard").count(), 7);
    assert!(gcc.contains("unknown_language") && !gcc.contains(" id="));
}

#[test]
fn universal_gcc_gaps() {
    let dir = project(&[
        ("policy.toml", POLICY),
        ("bad.py", "def broken(:\n"),
        ("other.zz", ""),
        (
            "good.ts",
            "'雪'; a.publishDraft(x); b.publishDraft(x); PublishDraft(x);",
        ),
    ]);
    let (r, gcc) = check_positions(&dir);
    assert_eq!(r["syntax_sinks"].as_array().unwrap().len(), 2);
    assert!(
        gcc.contains("good.ts:1:10:") && gcc.contains("unknown_language"),
        "{gcc}"
    );
    assert!(
        r["coverage"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["path"] == "bad.py"
                && f["enumeration_complete"] == false
                && !f["causes"].as_array().unwrap().is_empty())
    );
}

#[cfg(unix)]
#[test]
fn universal_escaped_paths() {
    let dir = project(&[
        ("policy.toml", POLICY),
        ("a%:\n\u{202e}.ts", "publishDraft(x)"),
        ("z.x\n\u{202e}", ""),
        ("raw\\xff.ts", ""),
    ]);
    let (_, gcc) = check_positions(&dir);
    for out in [gcc, text(&dir, &[])] {
        assert!(!out.contains('\u{202e}'));
        assert!(out.contains("a%25%3A%0A%E2%80%AE.ts:1:1:"), "{out}");
        assert!(out.contains(r"raw\\\\xff.ts"), "{out}");
        assert!(out.contains(r"z.x\n\u{202e}"));
    }
}

#[test]
fn universal_gcc_overlap() {
    let cp = Path::new(CP);
    let policy = fs::read_to_string(cp.join("policy.toml")).unwrap()
        + r#"
[[sink]]
callee = { lang = "typescript", module = "elsewhere", name = "saveWorkspace" }
action = "saveWorkspace"
resource = "arg:0"
"#;
    let dir = project(&[("policy.toml", &policy)]);
    fs::create_dir(dir.join("src")).unwrap();
    for file in ["src/auth.ts", "src/db.ts", "src/workspace.ts"] {
        let mut output = fs::File::create_new(dir.join(file)).unwrap();
        output.write_all(&fs::read(cp.join(file)).unwrap()).unwrap();
    }
    let (r, gcc) = check_positions(&dir);
    assert_eq!(
        text(&dir, &["--format=json"]),
        to_compact_document(&reference(&dir))
    );
    assert_eq!(r["coverage"]["sink_sites"], 3);
    assert_eq!(r["coverage"]["unanalyzed_sink_sites"], 3);
    assert_eq!(gcc.matches(" id=").count(), 3);
    assert_eq!(gcc.matches("Unknown(UnsupportedLanguage)").count(), 3);
    assert!(
        gcc.starts_with(
            &text(cp, &["--format=gcc"])
                .replace("veryn: note: coverage ", "veryn: note: deep coverage ")
        )
    );
    assert!(text(&dir, &[]).contains("obligations=3"));
}

#[test]
fn universal_option_errors() {
    for flags in [
        &["--coverage", "--coverage"][..],
        &["--coverage", "--format=json", "--coverage"],
        &["--coverage", "--format=gcc", "--pretty"],
        &["--format", "gcc", "--coverage", "--pretty"],
        &["--coverage", "bad"],
        &["--coverage", "--format"],
        &["--coverage", "--format=json", "--format=gcc"],
        &["--coverage", "--format=json", "--threads", "0"],
        &["--coverage", "--unknown"],
    ] {
        let out = run(CP, flags);
        assert_eq!(out.status.code(), Some(64));
        assert!(out.stdout.is_empty());
        assert!(!String::from_utf8(out.stderr).unwrap().contains("shuffle"));
    }
}

#[test]
fn universal_parallel_bytes() {
    for flags in [
        &["--format=json"][..],
        &["--format=json", "--pretty"],
        &["--format", "summary"],
        &["--format=gcc"],
    ] {
        let base = text(MIXED, flags);
        for width in ["1", "2", "4", "10"] {
            for seed in 0..8 {
                let mut args = flags.to_vec();
                let n = seed.to_string();
                args.extend(["--threads", width, "--debug-shuffle-input", &n]);
                assert_eq!(text(MIXED, &args), base);
            }
        }
    }
}

/// The reader has to see which file was not analyzed. The exit code is that of any other
/// incomplete report, such as one with a `.D.ts` file.
#[test]
fn universal_suffix_case_names_the_file() {
    let policy = "schema_version = 0\n[[sink]]\ncallee = { import = \"store\", name = \"save\" }\naction = \"update\"\nresource = \"arg:0\"\n";
    let code =
        "import { save } from \"store\";\nexport async function run(row) { await save(row); }\n";
    let mut exits = Vec::new();
    for name in ["b.TS", "b.D.ts"] {
        let p = project(&[("policy.toml", policy), ("ok.ts", code), (name, code)]);
        let r = json_report(&p);
        let files = r["coverage"]["files"].as_array().unwrap();
        let row = files.iter().find(|f| f["path"] == name).unwrap();
        let causes = row["causes"].as_array().unwrap();
        assert!(causes.contains(&json!("StrictSourceUnavailable")), "{row}");
        assert_eq!(r["coverage"]["enumeration_complete"], json!(false));
        let s = text(&p, &[]);
        let line = s
            .lines()
            .find(|l| l.contains(&format!("file path={name:?}")))
            .unwrap();
        assert!(line.contains("StrictSourceUnavailable"), "{line}");
        assert!(line.ends_with("enumeration_complete=false"), "{line}");
        assert!(s.contains("Enumeration is incomplete."), "{s}");
        exits.push(run(&p, &[]).status.code());
    }
    assert_eq!(exits, [Some(0), Some(0)]);
}
