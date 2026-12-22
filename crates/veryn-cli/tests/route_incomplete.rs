//! A TSX, JavaScript or Python file that cannot be analyzed as a whole is not complete,
//! and neither are its language and the run. The usual reason is a policy that was
//! written for TypeScript: an `[[implies]]` table needs a predicate that only an imported
//! guard establishes. The text output then says which guard is missing.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    process::{Command, Output, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

/// Extension, language id, and a handler that writes without a check.
const LANGUAGES: [(&str, &str, &str); 3] = [
    ("tsx", "tsx", OPEN),
    ("js", "javascript", OPEN),
    (
        "py",
        "python",
        "from acl import may\nfrom store import run\n\ndef pay(user, row):\n    run(\"UPDATE inv SET total = 1 WHERE id = %s\", (row,))\n",
    ),
];
const OPEN: &str = "import { may } from \"acl\";\nimport { run } from \"store\";\nexport async function pay(user, row) {\n  await run(\"UPDATE inv SET total = 1 WHERE id = $1\", [row]);\n}\n";
const HELP: &str = "shared route help ";

/// Name, policy, and each missing predicate with the place that needs it.
type Row<'a> = (&'a str, String, &'a [(&'a str, &'a str)]);

fn guard(callee: &str) -> String {
    format!(
        "[[guard]]\ncallee = {{ {callee} }}\nkind = \"throws\"\nestablishes = {{ pred = \"May\", args = [\"arg:0\", \"arg:1\"] }}\n"
    )
}

/// A policy with an imported guard, an implication that needs it, and a SQL sink.
fn policy(files: &[&str]) -> String {
    let mut text = String::from("schema_version = 0\n");
    for file in files {
        let key = if file.ends_with(".py") {
            "symbol"
        } else {
            "export"
        };
        text.push_str(&format!(
            "[[entrypoint]]\nmatch = {{ file = \"{file}\", {key} = \"pay\" }}\nprincipal = \"param:0\"\n"
        ));
    }
    text.push_str(&guard("import = \"acl\", name = \"may\""));
    text.push_str(
        r#"[[implies]]
from = "May(p, r)"
to = "Allowed(p, 'edit', r)"
[[sink]]
callee = { import = "store", name = "run" }
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.inv]
key = "id"
action_for = { UPDATE = "edit" }
"#,
    );
    text
}

fn language_guard(lang: &str) -> String {
    guard(&format!(
        "lang = \"{lang}\", module = \"acl\", name = \"may\""
    ))
}

struct Project(PathBuf);

impl Project {
    fn new(policy: &str, files: &[(&str, &str)]) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "veryn-route-incomplete-{}-{id}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("policy.toml"), policy).unwrap();
        for (name, text) in files {
            fs::write(root.join(name), text).unwrap();
        }
        Self(root)
    }

    fn run(&self, format: &str) -> Output {
        Command::new(env!("CARGO_BIN_EXE_veryn"))
            .arg("analyze")
            .arg(&self.0)
            .args(["--coverage", "--format", format])
            .output()
            .unwrap()
    }

    fn output(&self, format: &str) -> String {
        let out = self.run(format);
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.output("json")).unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The complete flag of the run, and the files and languages that are not complete.
fn incomplete(report: &Value) -> (bool, Vec<&str>, Vec<&str>) {
    let c = &report["coverage"];
    assert_eq!(
        c["lower_bound"],
        !c["enumeration_complete"].as_bool().unwrap()
    );
    let open = |rows: &str, name: &str| {
        c[rows]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["enumeration_complete"] == false)
            .map(|r| r[name].as_str().unwrap())
            .collect()
    };
    (
        c["enumeration_complete"].as_bool().unwrap(),
        open("files", "path"),
        open("languages", "language"),
    )
}

#[test]
fn a_file_that_fails_as_a_whole_is_not_complete() {
    let checked = OPEN.replace("  await", "  may(user, row);\n  await");
    for (ext, lang, open) in LANGUAGES {
        for mixed in [false, true] {
            let file = format!("src/b.{ext}");
            let mut files = vec![(file.as_str(), open)];
            if mixed {
                files.push(("src/a.ts", &checked));
            }
            let names: Vec<&str> = files.iter().map(|f| f.0).collect();
            let imported = policy(&names);
            let context = format!("{ext} mixed={mixed}");

            // Only the imported guard: the file is not analyzed, and the run says so.
            let project = Project::new(&imported, &files);
            let r = project.json();
            assert_eq!(r["shared"][&file]["failure"], "Compile", "{context}");
            assert_eq!(r["shared"][&file]["report"], Value::Null, "{context}");
            assert_eq!(
                incomplete(&r),
                (false, vec![file.as_str()], vec![lang]),
                "{context}"
            );
            let text = project.output("summary");
            for line in [
                format!("shared route failure path=\"{file}\" grammar=\"{lang}\" failure=Compile"),
                format!(
                    "{HELP}grammar=\"{lang}\": implies[0].from needs the predicate \"May\", but no [[guard]] with lang = \"{lang}\" and module establishes it. Add one with callee = {{ lang = \"{lang}\", module = \"...\", name = \"...\" }}, only for a function that actually checks this predicate. If a [[guard]] with lang = \"{lang}\" already establishes \"May\" but has no module, add the module to that guard instead, only if the function in that module actually checks it. If another predicate is missing too, the next run names it."
                ),
                "Enumeration is incomplete. Observed counts are lower bounds.".into(),
            ] {
                assert!(text.lines().any(|l| l == line), "{context}: {line}\n{text}");
            }
            let row = format!("language={lang:?} ");
            let row = text.lines().find(|l| l.starts_with(&row)).unwrap();
            assert!(row.ends_with(" enumeration_complete=false"), "{row}");
            let sarif: Value = serde_json::from_str(&project.output("sarif")).unwrap();
            let flags = &sarif["runs"][0]["properties"]["veryn"]["incomplete"];
            for flag in [
                "enumeration_incomplete",
                "file_enumeration_incomplete",
                "shared_route_failure",
            ] {
                assert!(
                    flags.as_array().unwrap().contains(&json!(flag)),
                    "{context}: {flag} in {flags}"
                );
            }

            // The twin does what the help line says: the write is a finding.
            let twin = Project::new(&(imported + &language_guard(lang)), &files);
            let r = twin.json();
            assert_eq!(incomplete(&r), (true, vec![], vec![]), "{context}");
            let found = r["shared"][&file]["report"]["obligations"]
                .as_array()
                .unwrap();
            assert_eq!(found.len(), 1, "{context}");
            assert_eq!(
                found[0]["state"],
                json!({"Resolved": "StaticCandidate"}),
                "{context}"
            );
            let text = twin.output("summary");
            assert!(!text.contains(HELP), "{context}\n{text}");
            assert!(!text.contains("shared route failure"), "{context}\n{text}");
        }
    }
}

/// Runs one row and keeps its name if it fails, so that one run shows every failing row.
/// The message of the row stands in the output of the test.
fn row(failed: &mut Vec<String>, name: String, check: impl FnOnce()) {
    if catch_unwind(AssertUnwindSafe(check)).is_err() {
        failed.push(name);
    }
}

/// The place and the predicate that the help line names, or None without a help line.
fn named(project: &Project, lang: &str) -> Option<(String, String)> {
    let text = project.output("summary");
    let start = format!("{HELP}grammar=\"{lang}\": ");
    let mut lines = text.lines().filter_map(|l| l.strip_prefix(&start));
    let line = lines.next()?;
    assert_eq!(lines.next(), None, "{text}");
    let (at, rest) = line.split_once(" needs the predicate \"").unwrap();
    Some((at.into(), rest.split_once('"').unwrap().0.into()))
}

/// Every way to lose the file, and what the help line names in each round. After a
/// round the test adds exactly the guard that the line named.
#[test]
fn the_help_leads_to_an_analyzed_file() {
    const NO_MODULE: &str = "no module";
    let implies = "[[implies]]\nfrom = \"May(p, r)\"\nto = \"Allowed(p, 'edit', r)\"\n";
    let entry = "[[predicate]]\nname = \"May\"\ninvalidated_by = [\"field_write\"]\n";
    let chain = "[[implies]]\nfrom = \"May(p, r)\"\nto = \"Admin(p, r)\"\n[[implies]]\nfrom = \"Admin(p, r)\"\nto = \"Allowed(p, 'edit', r)\"\n";
    let admin = |callee: &str| guard(callee).replace("May", "Admin");
    let imported_admin = admin("import = \"acl\", name = \"adm\"");
    let mut failed = Vec::new();
    for (ext, lang, open) in LANGUAGES {
        let file = format!("src/b.{ext}");
        let files = [(file.as_str(), open)];
        let base = policy(&[&file]);
        assert_eq!(base.matches(implies).count(), 1);
        let may = language_guard(lang);
        let bare = guard(&format!("lang = \"{lang}\", name = \"may\""));
        let rows: [Row; 6] = [
            ("implies", base.clone(), &[("implies[0].from", "May")]),
            // A guard without `module` never binds, so it does not help here.
            (
                NO_MODULE,
                base.clone() + &bare,
                &[("implies[0].from", "May")],
            ),
            // This one establishes another predicate, so only a new guard helps.
            (
                "no module, other predicate",
                base.clone() + &admin(&format!("lang = \"{lang}\", name = \"adm\"")),
                &[("implies[0].from", "May")],
            ),
            (
                "predicate entry",
                base.replace(implies, entry),
                &[("predicate[0].name", "May")],
            ),
            (
                "mixed chain",
                base.replace(implies, chain) + &imported_admin + &may,
                &[("implies[0].to", "Admin")],
            ),
            (
                "imported chain",
                base.replace(implies, chain) + &imported_admin,
                &[("implies[0].from", "May"), ("implies[0].to", "Admin")],
            ),
        ];
        for (name, mut policy, rounds) in rows {
            row(&mut failed, format!("{ext} {name}"), || {
                for &(at, predicate) in rounds {
                    let context = format!("{ext} {name} {predicate}");
                    let project = Project::new(&policy, &files);
                    let r = project.json();
                    assert_eq!(r["shared"][&file]["failure"], "Compile", "{context}");
                    assert_eq!(
                        incomplete(&r),
                        (false, vec![file.as_str()], vec![lang]),
                        "{context}"
                    );
                    assert_eq!(
                        named(&project, lang),
                        Some((at.into(), predicate.into())),
                        "{context}"
                    );
                    if name == NO_MODULE {
                        // A second guard of this name is refused, so the module goes into the
                        // guard that is there, as the help line says.
                        let both = Project::new(&(policy.clone() + &may), &files);
                        let out = both.run("json");
                        assert_eq!(out.status.code(), Some(1), "{context}");
                        let error = String::from_utf8(out.stderr).unwrap();
                        assert!(error.contains("guard[2] duplicates guard[1]"), "{error}");
                        policy = policy.replace(&bare, "");
                    }
                    policy += &match predicate {
                        "May" => may.clone(),
                        _ => admin(&format!(
                            "lang = \"{lang}\", module = \"acl\", name = \"adm\""
                        )),
                    };
                }
                let project = Project::new(&policy, &files);
                let r = project.json();
                assert_eq!(r["shared"][&file]["failure"], Value::Null, "{ext} {name}");
                assert_eq!(incomplete(&r), (true, vec![], vec![]), "{ext} {name}");
                assert_eq!(named(&project, lang), None, "{ext} {name}");
            });
        }
    }
    assert_eq!(failed, Vec::<String>::new());
}

/// The exit codes are the same as before the file counted as incomplete: `analyze` and
/// the hook report and do not judge, and `diff` already refused a failed file.
#[test]
fn exit_codes_of_a_failed_file() {
    let mut failed = Vec::new();
    for (ext, lang, open) in LANGUAGES {
        row(&mut failed, ext.into(), || {
            let file = format!("src/b.{ext}");
            let files = [(file.as_str(), open)];
            let project = Project::new(&policy(&[&file]), &files);
            // `output` asserts exit 0.
            for format in ["json", "summary", "gcc", "sarif"] {
                project.output(format);
            }
            let diff = |head: &Project| {
                let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
                    .arg("diff")
                    .args([&project.0, &head.0])
                    .args(["--format", "json"])
                    .output()
                    .unwrap();
                let value: Value = serde_json::from_slice(&out.stdout).unwrap();
                (out.status.code(), value)
            };
            // Both versions fail in the same file. Nothing can be compared, so it is no pass.
            let (code, same) = diff(&project);
            assert_eq!(code, Some(3), "{ext}");
            for side in ["base", "head"] {
                assert_eq!(same[side]["complete"], false, "{ext}");
                let reasons = same[side]["incomplete"].as_array().unwrap();
                for reason in [
                    "enumeration_incomplete",
                    "file_enumeration_incomplete",
                    "lower_bound",
                    "shared_route_failure",
                ] {
                    assert!(reasons.contains(&json!(reason)), "{ext}: {reasons:?}");
                }
            }
            // The repair of the policy shows the finding, and the changed policy is no pass.
            let twin = Project::new(&(policy(&[&file]) + &language_guard(lang)), &files);
            assert_eq!(diff(&twin).0, Some(3), "{ext}");

            let event = json!({
                "cwd": &project.0, "session_id": "s", "hook_event_name": "PostToolUse",
                "tool_name": "Edit", "tool_input": {"file_path": project.0.join(&file)}
            });
            let mut hook = Command::new(env!("CARGO_BIN_EXE_veryn"))
                .args(["hook", "claude"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let mut input = hook.stdin.take().unwrap();
            input.write_all(event.to_string().as_bytes()).unwrap();
            drop(input);
            let out = hook.wait_with_output().unwrap();
            assert_eq!(out.status.code(), Some(0), "{ext}");
            assert!(out.stdout.is_empty(), "{ext}: {out:?}");
            assert_eq!(
                out.stderr, b"veryn: no advisory available for this file\n",
                "{ext}"
            );

            // Outside the project: a new file in it makes the report stale.
            let report = project.0.with_extension("json");
            fs::write(&report, project.output("json")).unwrap();
            let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
                .arg("statusline")
                .arg(&project.0)
                .arg("--report")
                .arg(&report)
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(0), "{ext}");
            let line = String::from_utf8(out.stdout).unwrap();
            assert!(line.contains("coverage incomplete"), "{ext}: {line}");
            fs::remove_file(report).unwrap();
        });
    }
    assert_eq!(failed, Vec::<String>::new());
}

#[test]
fn the_help_is_given_once_for_a_language() {
    let files = [
        ("src/b.js", OPEN),
        ("src/c.js", OPEN),
        ("src/d.py", LANGUAGES[2].2),
    ];
    let names = files.map(|f| f.0);
    let text = Project::new(&policy(&names), &files).output("summary");
    assert_eq!(text.matches("shared route failure ").count(), 3, "{text}");
    assert_eq!(text.matches(HELP).count(), 2, "{text}");
    // A guard for one of the two languages leaves the other one open.
    let one = policy(&names) + &language_guard("javascript");
    let project = Project::new(&one, &files);
    assert_eq!(
        incomplete(&project.json()),
        (false, vec!["src/d.py"], vec!["python"])
    );
    let text = project.output("summary");
    assert_eq!(text.matches(HELP).count(), 1, "{text}");
    assert!(text.contains("shared route help grammar=\"python\": "));
}

#[test]
fn a_typescript_project_stays_complete() {
    let checked = OPEN.replace("  await", "  may(user, row);\n  await");
    let project = Project::new(&policy(&["src/a.ts"]), &[("src/a.ts", &checked)]);
    let text = project.output("summary");
    assert!(
        !text.contains(HELP) && !text.contains("shared route"),
        "{text}"
    );
}
