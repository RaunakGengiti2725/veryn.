use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use veryn_render::whyflow::{html, svg};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/ts/cp01_workspace_family/expected.json")
}

fn output(name: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-{stamp}-{name}", std::process::id()))
}

fn run(flags: &[&str], out: &Path, code: i32) {
    let result = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("view")
        .arg(fixture())
        .arg("--before")
        .arg(fixture())
        .args(flags)
        .arg("--out")
        .arg(out)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(code), "{result:?}");
    assert!(result.stdout.is_empty());
}

#[test]
fn view_3d_writes_html() {
    let out = output("map.html");
    run(&["--3d"], &out, 0);
    let text = fs::read_to_string(out).unwrap();
    assert!(text.contains("<canvas") && text.contains("id=\"veryn-data\""));
    assert!(!text.contains("\"change\":\"gained\""));
}

#[test]
fn view_3d_rejects_svg_out() {
    let out = output("map.svg");
    run(&["--3d"], &out, 64);
    assert!(!out.exists());
    let html = output("duplicate.html");
    run(&["--3d", "--3d"], &html, 64);
    assert!(!html.exists());
}

#[test]
fn view_3d_refuses_to_overwrite() {
    let out = output("existing.html");
    fs::write(&out, b"keep").unwrap();
    run(&["--3d"], &out, 2);
    assert_eq!(fs::read(out).unwrap(), b"keep");
}

#[test]
fn view_without_3d_is_unchanged() {
    let diagram = svg(&fs::read(fixture()).unwrap()).unwrap();
    for (name, expected) in [
        ("old.html", html(&diagram, Some(&diagram))),
        ("old.svg", diagram.into_string()),
    ] {
        let out = output(name);
        run(&[], &out, 0);
        assert_eq!(fs::read_to_string(out).unwrap(), expected);
    }
}

#[test]
fn view_3d_with_diff_writes_html() {
    let root = fixture().parent().unwrap().to_owned();
    let result = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("diff")
        .arg(&root)
        .arg(&root)
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(matches!(result.status.code(), Some(0 | 3)), "{result:?}");
    let path = output("diff.json");
    fs::write(&path, result.stdout).unwrap();
    let out = output("comparison.html");
    run(&["--diff", path.to_str().unwrap(), "--3d"], &out, 0);
    let page = fs::read_to_string(&out).unwrap();
    let data = page
        .split_once("id=\"veryn-data\">")
        .unwrap()
        .1
        .split_once("</script>")
        .unwrap()
        .0;
    let model: serde_json::Value = serde_json::from_str(data).unwrap();
    assert!(model["comparison"]["complete"].is_boolean());
    assert_eq!(model["unplaced"], serde_json::json!([]));
    let edges = model["edges"].as_array().unwrap();
    assert!(!edges.is_empty());
    assert!(edges.iter().all(|edge| edge["diff"] == "unchanged"));
    run(&["--diff", path.to_str().unwrap(), "--3d"], &out, 2);
    assert_eq!(fs::read_to_string(out).unwrap(), page);
}

#[test]
fn view_diff_requires_3d() {
    let out = output("flat.html");
    run(&["--diff", "missing.json"], &out, 64);
    assert!(!out.exists());
}

#[test]
fn view_3d_rejects_invalid_diff() {
    let path = output("invalid.json");
    let out = output("invalid.html");
    for exists in [false, true] {
        if exists {
            fs::write(&path, br#"{"schema":"veryn.diff/1"}"#).unwrap();
        }
        let result = Command::new(env!("CARGO_BIN_EXE_veryn"))
            .arg("view")
            .arg(fixture())
            .args(["--3d", "--diff"])
            .arg(&path)
            .arg("--out")
            .arg(&out)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(65));
        assert!(String::from_utf8_lossy(&result.stderr).contains(path.to_str().unwrap()));
        assert!(!out.exists());
    }
}

fn analyze_view_fixture(root: &Path, coverage: bool) -> serde_json::Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_veryn"));
    command.arg("analyze").arg(root).args(["--format", "json"]);
    if coverage {
        command.arg("--coverage");
    }
    let result = command.output().unwrap();
    assert!(result.status.success(), "{result:?}");
    serde_json::from_slice(&result.stdout).unwrap()
}

fn render_project(doc: &serde_json::Value, flags: &[&str], code: i32) -> (PathBuf, String) {
    let input = output("project.json");
    let out = output("project.html");
    fs::write(&input, doc.to_string()).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("view")
        .arg(&input)
        .arg("--3d")
        .args(flags)
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(code), "{result:?}");
    assert!(result.stdout.is_empty());
    (out, String::from_utf8(result.stderr).unwrap())
}

fn view_data(page: &str) -> serde_json::Value {
    serde_json::from_str(
        page.split_once("id=\"veryn-data\">")
            .unwrap()
            .1
            .split_once("</script>")
            .unwrap()
            .0,
    )
    .unwrap()
}

#[test]
fn view3d_project_shared_refused() {
    for shared in [
        serde_json::json!({"file.ts":{"findings":[]}}),
        serde_json::json!({}),
        serde_json::Value::Null,
    ] {
        let doc = serde_json::json!({"schema":"veryn.analysis/1","analysis":null,
            "syntax_sinks":[],"syntax_guards":[],"shared":shared});
        let (out, stderr) = render_project(&doc, &[], 2);
        assert_eq!(stderr.lines().count(), 1);
        assert!(stderr.contains("shared route"));
        assert!(!out.exists());
    }
}

#[test]
fn view3d_project_bytes_deterministic() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/universal/mixed");
    let doc = analyze_view_fixture(&root, false);
    assert_eq!(doc["schema"], "veryn.analysis/1");
    let render = || fs::read_to_string(render_project(&doc, &[], 0).0).unwrap();
    let page = render();
    assert_eq!(page, render());
    let model = view_data(&page);
    let sinks = doc["syntax_sinks"].as_array().unwrap();
    assert!(!sinks.is_empty());
    let nodes: Vec<_> = model["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["syntax"] == true && n["cause"] == "UnsupportedLanguage")
        .collect();
    assert_eq!(nodes.len(), sinks.len());
    for sink in sinks {
        let label = format!(
            "{}: {}",
            sink["language"].as_str().unwrap(),
            sink["callee"].as_str().unwrap()
        );
        assert_eq!(
            nodes
                .iter()
                .filter(|n| n["label"][0] == label
                    && n["label"][1] == sink["at"]
                    && n["class"] == "Unknown"
                    && n["cause"] == "UnsupportedLanguage")
                .count(),
            1
        );
    }
    assert!(page.contains("Coverage: partial"));

    assert!(model["nodes"].as_array().unwrap().iter().any(|n| {
        n["syntax"] == true
            && n["class"] == "Unknown"
            && n["cause"] == "UnsupportedResolution"
            && n["key"]
                .as_str()
                .unwrap()
                .starts_with("shared:[\"workflow.py\",")
    }));
}

#[test]
fn view3d_shared_diff_end_to_end() {
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../veryn-verify/tests/project_routing/mixed");
    let before = output("shared-before.json");
    let after = output("shared-after.json");
    let diff = output("shared-diff.json");
    let result = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("diff")
        .arg(&root)
        .arg(&root)
        .args(["--format", "json", "--before-out"])
        .arg(&before)
        .arg("--after-out")
        .arg(&after)
        .output()
        .unwrap();
    // The mixed project has incomplete coverage even when compared with itself.
    assert_eq!(result.status.code(), Some(3), "{result:?}");
    let comparison: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(comparison["comparable"], true);
    assert_eq!(comparison["complete"], false);
    assert_eq!(comparison["attention"], 0);
    fs::write(&diff, result.stdout).unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&fs::read(after).unwrap()).unwrap();
    let id = doc["shared"]["src/a.py"]["report"]["obligations"][0]["id"]
        .as_str()
        .unwrap();
    let (out, _) = render_project(
        &doc,
        &[
            "--before",
            before.to_str().unwrap(),
            "--diff",
            diff.to_str().unwrap(),
        ],
        0,
    );
    let data = view_data(&fs::read_to_string(out).unwrap());
    assert!(
        data["edges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| { e["id"] == id && e["class"] == "Established" && e["diff"] == "unchanged" })
    );
    assert!(data["unplaced"].as_array().unwrap().is_empty());
}

#[test]
fn view3d_project_mixed_schemas() {
    let root = fixture().parent().unwrap().to_owned();
    let plain = analyze_view_fixture(&root, false);
    let project = analyze_view_fixture(&root, true);
    assert_eq!(plain["schema"], "veryn.analysis/0");
    assert_eq!(project["schema"], "veryn.analysis/1");
    let render = |doc| view_data(&fs::read_to_string(render_project(doc, &[], 0).0).unwrap());
    assert_eq!(render(&plain), render(&project));
    let diff = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("diff")
        .arg(&root)
        .arg(&root)
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(matches!(diff.status.code(), Some(0 | 3)), "{diff:?}");
    let path = output("project-diff.json");
    fs::write(&path, diff.stdout).unwrap();
    for (after, before, prefix) in [(&project, &plain, "After"), (&plain, &project, "Before")] {
        let prior = output("prior.json");
        fs::write(&prior, before.to_string()).unwrap();
        let (out, _) = render_project(
            after,
            &[
                "--before",
                prior.to_str().unwrap(),
                "--diff",
                path.to_str().unwrap(),
            ],
            0,
        );
        let page = fs::read_to_string(out).unwrap();
        assert!(page.contains(&format!("{prefix}: Coverage: partial")));
        assert!(view_data(&page)["comparison"]["complete"].is_boolean());
    }
}

#[test]
fn view3d_unplaced_roots_end_to_end() {
    let root = fixture().parent().unwrap().to_owned();
    let diff = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("diff")
        .arg(&root)
        .arg(&root)
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(matches!(diff.status.code(), Some(0 | 3)), "{diff:?}");
    let path = output("unplaced-diff.json");
    fs::write(&path, &diff.stdout).unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&diff.stdout).unwrap();
    let entries = doc["entries"].as_array().unwrap();
    let after = serde_json::json!({"schema":"veryn.analysis/0","obligations":[]});
    let (out, _) = render_project(&after, &["--diff", path.to_str().unwrap()], 0);
    let data = view_data(&fs::read_to_string(out).unwrap());
    let rows = data["unplaced"].as_array().unwrap();
    assert_eq!(rows.len(), entries.len());
    let mut count = 0;
    for entry in entries {
        let row = rows.iter().find(|row| row["id"] == entry["id"]).unwrap();
        let side = if entry["head"].is_null() {
            "base"
        } else {
            "head"
        };
        let slice = &entry[side]["slice"];
        if slice.is_null() {
            assert!(row.get("root").is_none());
        } else {
            let text = format!(
                "{} in {} #{}",
                slice["qualified_symbol"].as_str().unwrap(),
                slice["repo_path"].as_str().unwrap(),
                slice["disambiguator"].as_u64().unwrap()
            );
            assert_eq!(row["root"], serde_json::json!({"side":side,"text":text}));
            count += 1;
        }
    }
    assert!(count > 0);
}
