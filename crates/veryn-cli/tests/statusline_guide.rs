use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{self, Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const DOC: &str = include_str!("../../../docs/statusline.md");
const BIN: &str = env!("CARGO_BIN_EXE_veryn");
const USAGE: &str = "veryn statusline <dir> --report <path>";
const GENERATE: &str = "veryn analyze <dir> --coverage --format json > <report-path>";
const PLAIN: &str = "veryn analyze <dir> --format json";

struct Project {
    dir: PathBuf,
    report: PathBuf,
}

impl Project {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let seq = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = env::temp_dir().join(format!("statusline-{}-{stamp}-{seq}", process::id()));
        fs::create_dir(&root).unwrap();
        let dir = root.join("project");
        fs::create_dir(&dir).unwrap();
        let basic = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/basic");
        for file in ["a.ts", "b.ts", "policy.toml"] {
            fs::copy(basic.join(file), dir.join(file)).unwrap();
        }
        Self {
            dir,
            report: root.join("report.json"),
        }
    }

    fn generate(&self, command: &str) -> Value {
        let mut cmd = Command::new(BIN);
        for word in command
            .trim_end_matches(" > <report-path>")
            .split_ascii_whitespace()
            .skip(1)
        {
            if word == "<dir>" {
                cmd.arg(&self.dir);
            } else {
                cmd.arg(word);
            }
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
        fs::write(&self.report, &out.stdout).unwrap();
        serde_json::from_slice(&out.stdout).unwrap()
    }

    fn line(&self) -> String {
        line(&self.dir, &self.report)
    }

    fn render(&self, value: &Value) -> String {
        fs::write(&self.report, serde_json::to_vec(value).unwrap()).unwrap();
        self.line()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(self.report.parent().unwrap()).unwrap();
    }
}

fn line(dir: &Path, report: &Path) -> String {
    let out = Command::new(BIN)
        .arg("statusline")
        .arg(dir)
        .arg("--report")
        .arg(report)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stderr.is_empty());
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(text.lines().count(), 1);
    text.strip_suffix('\n').unwrap().to_owned()
}

fn section<'a>(doc: &'a str, name: &str) -> &'a str {
    doc.split_once(&format!("## {name}\n"))
        .unwrap()
        .1
        .split("\n## ")
        .next()
        .unwrap()
}

fn reasons(doc: &str) -> Option<Vec<String>> {
    let body = section(doc, "Freshness verification");
    let template = body.split_once("prints `")?.1.split_once('`')?.0;
    body.lines()
        .filter(|s| s.starts_with(|c: char| c.is_ascii_digit()))
        .enumerate()
        .map(|(i, s)| {
            let reason = s.strip_prefix(&format!("{}. `", i + 1))?.split_once('`')?.0;
            Some(template.replace("<reason>", reason))
        })
        .collect()
}

fn invalid_usage(out: Output) {
    assert_eq!(out.status.code(), Some(64));
    assert!(out.stdout.is_empty());
    assert_eq!(out.stderr, format!("usage: {USAGE}\n").as_bytes());
}

#[test]
fn usage_and_report_commands() {
    let doc = DOC.replace("\r\n", "\n");
    let usage = section(&doc, "Usage");
    assert!(usage.contains(&format!("```sh\n{USAGE}\n```")));
    assert!(usage.contains("Both arguments are required in that order. Invalid arguments exit with status `64`, empty stdout, and the usage line on stderr."));
    let p = Project::new();
    for args in [
        &[][..],
        &["dir"],
        &["--report", "path"],
        &["--report", "path", "dir"],
    ] {
        invalid_usage(
            Command::new(BIN)
                .arg("statusline")
                .args(args)
                .output()
                .unwrap(),
        );
    }
    let body = section(&doc, "Report format requirement");
    assert!(body.contains(&format!("```sh\n{GENERATE}\n```")));
    assert!(body.contains(&format!("Plain `{PLAIN}`")));
    let project = p.generate(GENERATE);
    assert_eq!(project["schema"], "veryn.analysis/1");
    assert!(project["inputs"].is_object());
    assert!(p.line().contains(" obligations "));
    let legacy = p.generate(PLAIN);
    assert_eq!(legacy["schema"], "veryn.analysis/0");
    assert!(body.contains(&format!(
        "legacy inner document (`{}`)",
        legacy["schema"].as_str().unwrap()
    )));
    let refusal = p.line();
    assert_eq!(refusal, reasons(&doc).unwrap()[3]);
    assert!(body.contains(&format!("reports `{refusal}`")));
}

fn failures() -> Vec<String> {
    let p = Project::new();
    let missing = p.line();
    let unreadable = line(&p.dir, &p.dir);
    fs::write(&p.report, b"{").unwrap();
    let invalid = p.line();
    assert_eq!(p.render(&json!([])), invalid);
    let schema = p.render(&json!({"schema":"veryn.analysis/0"}));
    let absent = p.dir.join("absent");
    // 1/2 are distinct read errors, 2/3 needs bytes after a failed read,
    // and 3/4 needs a schema-bearing object after JSON/object rejection.
    // For 4/5 the schema check precedes capture of a nonexistent directory.
    assert_eq!(line(&absent, &p.report), schema);
    p.generate(GENERATE);
    let tree = line(&absent, &p.report);
    let policy = p.dir.join("policy.toml");
    fs::write(&policy, "schema_version = 1").unwrap();
    // 6/7: the changed policy also leaves the old inputs out of date.
    let bad_policy = p.line();
    let saved = p.dir.join("saved");
    fs::rename(&policy, &saved).unwrap();
    // 5/6: the same invalid contents behind a symlink fail capture first.
    // Without symlinks, a policy directory fails before it can supply text.
    #[cfg(unix)]
    std::os::unix::fs::symlink(&saved, &policy).unwrap();
    #[cfg(not(unix))]
    fs::create_dir(&policy).unwrap();
    assert_eq!(p.line(), tree);

    let q = Project::new();
    let mut fresh = q.generate(GENERATE);
    fresh["inputs"]["policy_version"] = json!("different");
    let stale = q.render(&fresh);
    fresh["coverage"] = Value::Null;
    assert_eq!(q.render(&fresh), stale); // 7/8
    let mut malformed = q.generate(GENERATE);
    malformed["analysis"] = json!(false);
    let shape = q.render(&malformed);
    vec![
        missing, unreadable, invalid, schema, tree, bad_policy, stale, shape,
    ]
}

fn clean_report(obligations: Value) -> Value {
    json!({
        "obligations": obligations,
        "coverage": {
            "skipped_files": [],
            "unmodeled_sinks": [],
            "unknown_functions": [],
        },
        "unknowns": [],
        "functions": [],
    })
}

fn clean(p: &Project) -> Value {
    let mut v = p.generate(GENERATE);
    v["policy_status"] = json!("loaded");
    v["analysis"] = clean_report(json!([]));
    v["coverage"] = json!({
        "enumeration_complete": true,
        "lower_bound": false,
        "unanalyzed_sink_sites": 0,
        "dynamic_calls": 0,
        "unmatched_calls": 0,
        "files": [],
    });
    v["syntax_sinks"] = json!([]);
    v["shared"] = json!({});
    v
}

#[test]
fn invalid_report_shapes() {
    let p = Project::new();
    let base = clean(&p);
    let invalid = &reasons(&DOC.replace("\r\n", "\n")).unwrap()[7];
    let shape = DOC.lines().find(|line| line.starts_with("8. `")).unwrap();
    for phrase in [
        "`policy_status`, `coverage`, `analysis`, or any obligation `state`",
        "not an object",
        "invalid path key",
        "missing or empty `grammar`",
        "(null, \"Compile\" | \"Panic\")",
        "(report, null)",
        "non-array `unmatched`",
        "non-empty array of non-empty strings",
    ] {
        assert!(shape.contains(phrase), "{phrase}");
    }
    for (key, wrong) in [
        ("policy_status", json!("other")),
        ("coverage", json!([])),
        ("analysis", json!([])),
    ] {
        let mut report = base.clone();
        report.as_object_mut().unwrap().remove(key);
        assert_eq!(&p.render(&report), invalid, "missing {key}");
        report[key] = wrong;
        assert_eq!(&p.render(&report), invalid, "wrong {key}");
    }
    for item in [json!({}), json!({"state":"other"})] {
        let mut report = base.clone();
        report["analysis"]["obligations"] = json!([item]);
        assert_eq!(&p.render(&report), invalid);
    }
    let file =
        json!({"grammar":"python","report":{"obligations":[]},"failure":null,"unmatched":[]});
    let mut report = base;
    for shared in [json!([]), json!({"../x.py":file})] {
        report["shared"] = shared;
        assert_eq!(&p.render(&report), invalid);
    }
    for (key, bad) in [
        ("grammar", json!("")),
        ("grammar", json!(1)),
        ("report", Value::Null),
        ("failure", json!("Compile")),
        ("unmatched", json!({})),
    ] {
        let mut entry = file.clone();
        entry.as_object_mut().unwrap().remove(key);
        report["shared"] = json!({"x.py":entry});
        assert_eq!(&p.render(&report), invalid, "missing {key}");
        report["shared"]["x.py"][key] = bad;
        assert_eq!(&p.render(&report), invalid, "wrong {key}");
    }
    report["shared"] = json!({"x.py":file});
    report["shared"]["x.py"]["report"] = Value::Null;
    report["shared"]["x.py"]["failure"] = json!("other");
    assert_eq!(&p.render(&report), invalid);
    report["shared"] = json!({"x.py":file});
    report["shared"]["x.py"]["unmatched"] = json!([{}]);
    assert_eq!(&p.render(&report), invalid);
    for causes in [Value::Null, json!(1), json!([]), json!([""]), json!([1])] {
        report["shared"] = json!({"x.py":file});
        report["shared"]["x.py"]["unmatched"] = json!([{"causes":causes}]);
        assert_eq!(&p.render(&report), invalid, "{causes}");
    }
}

fn format_lines(doc: &str) -> Vec<&str> {
    let body = section(doc, "Output format");
    let mut lines = vec![
        body.split_once("```text\n")
            .unwrap()
            .1
            .lines()
            .next()
            .unwrap(),
    ];
    lines.extend(body.lines().filter_map(|s| {
        s.strip_prefix("- `")
            .and_then(|s| s.split_once('`'))
            .map(|(segment, _)| segment)
    }));
    lines
}

fn counts(template: &str, numbers: [usize; 6]) -> String {
    ["{O}", "{E}", "{S}", "{U}", "{C}", "{R}"]
        .into_iter()
        .zip(numbers)
        .fold(template.to_owned(), |s, (key, n)| {
            s.replace(key, &n.to_string())
        })
}

fn input_fields(doc: &str) -> Vec<String> {
    let line = section(doc, "Freshness verification")
        .lines()
        .find(|l| l.starts_with("7. `"))
        .unwrap();
    let list = line
        .split_once("`ProjectInputs` (")
        .unwrap()
        .1
        .split_once(") do not match")
        .unwrap()
        .0;
    list.split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

#[test]
fn saved_report_edits_keep_inputs_and_follow_the_format() {
    let doc = DOC.replace("\r\n", "\n");
    let format = format_lines(&doc);
    assert_eq!(format.len(), 6);
    let p = Project::new();
    let mut base = clean(&p);

    // Every compared ProjectInputs field listed in item 7 exists in `inputs`
    // and changing any one of them individually makes the report stale.
    let listed = input_fields(&doc);
    let mut actual_keys: Vec<String> = base["inputs"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    let mut sorted_listed = listed.clone();
    sorted_listed.sort();
    actual_keys.sort();
    assert_eq!(sorted_listed, actual_keys);
    let stale = &reasons(&doc).unwrap()[6];
    for key in &listed {
        let mut mutated = base.clone();
        mutated["inputs"][key] = match &base["inputs"][key] {
            Value::Bool(b) => json!(!b),
            Value::String(_) => json!("changed"),
            Value::Array(_) => json!(["changed"]),
            Value::Object(_) => json!({"changed": true}),
            _ => json!("changed"),
        };
        assert_eq!(&p.render(&mutated), stale, "input field {key}");
    }

    // An older document whose obligations omit `id` is rejected as invalid.
    let mut legacy_no_id = base.clone();
    legacy_no_id["analysis"]["obligations"] =
        json!([{"state": {"Resolved": "EstablishedUnderModel"}}]);
    assert_eq!(
        p.render(&legacy_no_id),
        "veryn. \u{b7} UNRESOLVED (report invalid)"
    );

    let mut items = Vec::new();
    let mut next_id = 0usize;
    for (i, state) in [
        json!({"Resolved":"EstablishedUnderModel"}),
        json!({"Resolved":"StaticCandidate"}),
        json!({"Unknown":[]}),
        json!({"Conflict":[]}),
        json!("Unresolved"),
    ]
    .into_iter()
    .enumerate()
    {
        for _ in 0..=i {
            items.push(json!({"id": format!("ob-{next_id}"), "state": state}));
            next_id += 1;
        }
    }
    base["analysis"]["obligations"] = json!(items);
    assert_eq!(p.render(&base), counts(format[0], [15, 1, 2, 3, 4, 5]));

    // Check `coverage incomplete` for enumeration_complete=false and lower_bound=true each alone.
    let mut enum_false = base.clone();
    enum_false["coverage"]["enumeration_complete"] = json!(false);
    assert_eq!(
        p.render(&enum_false),
        counts(format[0], [15, 1, 2, 3, 4, 5]) + format[4]
    );
    let mut lb_true = base.clone();
    lb_true["coverage"]["lower_bound"] = json!(true);
    assert_eq!(
        p.render(&lb_true),
        counts(format[0], [15, 1, 2, 3, 4, 5]) + format[4]
    );

    // Check each class behind `bounded` and `reproduced` individually.
    for (class, idx, placeholder) in [
        ("BoundedCheckCompleted", 1, "{B}"),
        ("ReproducedRegression", 2, "{P}"),
        ("ReproducedViolation", 2, "{P}"),
    ] {
        let mut single = base.clone();
        single["analysis"]["obligations"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": format!("ob-single-{class}"), "state":{"Resolved":class}}));
        assert_eq!(
            p.render(&single),
            counts(format[0], [16, 1, 2, 3, 4, 5]) + &format[idx].replace(placeholder, "1"),
            "single class {class}"
        );
    }

    for mask in [1, 2, 4, 8, 16, 31] {
        let mut v = base.clone();
        let mut total = 15;
        let mut suffix = String::new();
        for i in 0..5 {
            if mask & (1 << i) == 0 {
                continue;
            }
            match i {
                0 | 1 => {
                    let classes: &[&str] = if i == 0 {
                        &["BoundedCheckCompleted"]
                    } else {
                        &["ReproducedRegression", "ReproducedViolation"]
                    };
                    for class in classes {
                        v["analysis"]["obligations"]
                            .as_array_mut()
                            .unwrap()
                            .push(json!({"id": format!("ob-mask-{mask}-{class}"), "state":{"Resolved":class}}));
                        total += 1;
                    }
                }
                2 => v["coverage"]["unanalyzed_sink_sites"] = json!(7),
                3 => v["coverage"]["lower_bound"] = json!(true),
                _ => v["policy_status"] = json!("no policy"),
            }
        }
        if mask & 1 != 0 {
            suffix.push_str(&format[1].replace("{B}", "1"));
        }
        if mask & 2 != 0 {
            suffix.push_str(&format[2].replace("{P}", "2"));
        }
        if mask & 4 != 0 {
            suffix.push_str(&format[3].replace("{N}", "7"));
        }
        if mask & (4 | 8 | 16) != 0 {
            suffix.push_str(format[4]);
        }
        if mask & 16 != 0 {
            suffix.push_str(format[5]);
        }
        assert_eq!(v["inputs"], base["inputs"]);
        assert_eq!(
            p.render(&v),
            counts(format[0], [total, 1, 2, 3, 4, 5]) + &suffix
        );
    }
}

#[test]
fn null_analysis_and_shared_counts() {
    let doc = DOC.replace("\r\n", "\n");
    let format = format_lines(&doc);
    let p = Project::new();
    let mut v = clean(&p);
    v["analysis"] = Value::Null;
    assert!(doc.contains("the counts segment is `obligations unknown`"));
    assert_eq!(
        p.render(&v),
        format!("veryn. \u{b7} obligations unknown{}", format[4])
    );
    v.as_object_mut().unwrap().remove("shared");
    assert_eq!(
        p.render(&v),
        format!("veryn. \u{b7} obligations unknown{}", format[4])
    );

    // Trailing segments also appear after `obligations unknown`.
    let mut trailing = clean(&p);
    trailing["analysis"] = Value::Null;
    trailing["coverage"]["unanalyzed_sink_sites"] = json!(3);
    assert_eq!(
        p.render(&trailing),
        format!(
            "veryn. \u{b7} obligations unknown{}{}",
            format[3].replace("{N}", "3"),
            format[4]
        )
    );
    trailing["coverage"]["enumeration_complete"] = json!(false);
    trailing["policy_status"] = json!("no policy");
    assert_eq!(
        p.render(&trailing),
        format!(
            "veryn. \u{b7} obligations unknown{}{}{}",
            format[3].replace("{N}", "3"),
            format[4],
            format[5]
        )
    );

    // An unmatched entry with multiple causes still counts once toward unknown.
    let unmatched = json!([{"site": {}, "causes":["UnsupportedLanguage", "DynamicCall"]}]);
    v["shared"] = json!({"x.py":{"grammar":"python","report":clean_report(json!([])),"failure":null,"unmatched":unmatched}});
    let unknown = counts(format[0], [1, 0, 0, 1, 0, 0]);
    assert_eq!(p.render(&v), unknown);
    for failure in ["Compile", "Panic"] {
        v["shared"]["x.py"]["report"] = Value::Null;
        v["shared"]["x.py"]["failure"] = json!(failure);
        assert_eq!(p.render(&v), format!("{unknown}{}", format[4]));
    }

    // Available reports from other shared files are still counted when one file failed.
    let mut mixed = clean(&p);
    mixed["analysis"] = Value::Null;
    mixed["shared"] = json!({
        "failed.py": {"grammar":"python","report":null,"failure":"Compile","unmatched":[]},
        "ok.py": {"grammar":"python","report":clean_report(json!([{"id":"ok-1","state":{"Resolved":"EstablishedUnderModel"}}])),"failure":null,"unmatched":[]}
    });
    assert_eq!(
        p.render(&mixed),
        counts(format[0], [1, 1, 0, 0, 0, 0]) + format[4]
    );
}

fn agrees(doc: &str, observed: &[String], format: &[&str], expected_inputs: &[String]) -> bool {
    let doc = doc.replace("\r\n", "\n");
    let output = section(&doc, "Output format");
    let mut listed = input_fields(&doc);
    listed.sort();
    let mut expected = expected_inputs.to_vec();
    expected.sort();
    reasons(&doc).as_deref() == Some(observed)
        && format_lines(&doc) == format
        && listed == expected
        && output.contains("Each entry in `unmatched` counts once toward `unknown`")
        && output.contains("`obligations`), never as a pass.")
        && output.contains("available reports from other files are still counted.")
        && output.contains("(`BoundedCheckCompleted`)")
        && output.contains("(`ReproducedRegression` or `ReproducedViolation`)")
        && output.contains("whenever `veryn diff` of the same directory with itself would report `complete=false`:")
        && output.contains("- `policy_status` is not `\"loaded\"`, or no deep analysis ran")
        && output.contains("- `coverage.enumeration_complete` is `false`, `coverage.lower_bound` is `true`, or `coverage.unanalyzed_sink_sites`, `coverage.dynamic_calls`, or `coverage.unmatched_calls` is nonzero")
        && output.contains("- `syntax_sinks` is nonempty")
        && output.contains("- any `coverage.files` entry is not `\"indexed\"`, has nonempty `causes`, or has `enumeration_complete: false`")
        && output.contains("- any `shared` file has `failure` `\"Compile\"` or `\"Panic\"`")
        && output.contains("- any deep report (`analysis` or `shared` file `report`) has nonempty `coverage.skipped_files`, `coverage.unmodeled_sinks`, `coverage.unknown_functions`, `unknowns`, or a function whose `coverage` is not `\"Complete\"`")
        && output.contains("- duplicate obligation IDs appear")
        && output.contains("followed by any applicable trailing segments (`sinks unanalyzed`, `coverage incomplete`, `no policy`)")
        && section(&doc, "Report format requirement")
            .contains("requires a `veryn.analysis/1` project report")
        && section(&doc, "Usage").contains("exit `0` \u{2014} including when the report is missing")
}

#[test]
fn ordered_failures_and_guide_controls() {
    let observed = failures();
    let p = Project::new();
    let expected_inputs: Vec<String> = clean(&p)["inputs"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    let lf = DOC.replace("\r\n", "\n");
    let format = format_lines(&lf);
    let omitted = lf
        .lines()
        .filter(|line| !line.starts_with("2. `"))
        .collect::<Vec<_>>()
        .join("\n");
    for ending in ["\n", "\r\n"] {
        let check = |text: &str| {
            agrees(
                &text.replace('\n', ending),
                &observed,
                &format,
                &expected_inputs,
            )
        };
        assert!(check(&lf));
        for changed in [
            lf.replace("1. `report missing`", "1. `report unreadable`")
                .replace("2. `report unreadable`", "2. `report missing`"),
            omitted.clone(),
            lf.replace("`tree unreadable`", "`tree unavailable`"),
            lf.replace("{E} established", "{S} candidate").replacen(
                "{S} candidate \u{b7} {S} candidate",
                "{S} candidate \u{b7} {E} established",
                1,
            ),
            lf.replace("{B} bounded", "{swap}")
                .replace("{P} reproduced", "{B} bounded")
                .replace("{swap}", "{P} reproduced"),
            lf.replace("never as a pass", "always as a pass"),
            lf.replace("veryn.analysis/1", "veryn.analysis/0"),
            lf.replace("exit `0`", "exit `1`"),
            lf.replace(
                "`coverage.enumeration_complete` is `false`",
                "`coverage.enumeration_complete` is `true`",
            ),
            lf.replace(
                "`coverage.lower_bound` is `true`",
                "`coverage.lower_bound` is `false`",
            ),
            lf.replace("(`BoundedCheckCompleted`)", "(`StaticCandidate`)"),
            lf.replace("`ReproducedViolation`", "`StaticCandidate`"),
            lf.replace("counts once toward `unknown`", "counts per cause toward `unknown`"),
            lf.replace(
                "followed by any applicable trailing segments (`sinks unanalyzed`, `coverage incomplete`, `no policy`)",
                "with no trailing segments",
            ),
            lf.replace(
                "available reports from other files are still counted.",
                "available reports from other files are discarded.",
            ),
            lf.replace(", and `bounds`", ""),
            lf.replace("and `bounds`", "`bounds`, and `extra`"),
        ] {
            assert!(!check(&changed));
        }
    }
}
