use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use veryn_core::id::ContentDigest;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/ts/cp01_workspace_family/expected.json")
}

fn output(ext: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("view-{}-{nonce}-{id}.{ext}", std::process::id()))
}

fn view(input: &Path, out: &Path, code: i32) {
    let result = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("view")
        .arg(input)
        .arg("--out")
        .arg(out)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(code), "{result:?}");
    assert!(result.stdout.is_empty());
}

#[test]
fn view_refuses_overwrite_and_bad_extension() {
    let dest = output("svg");
    fs::write(&dest, b"keep").unwrap();
    view(&fixture(), &dest, 2);
    assert_eq!(fs::read(&dest).unwrap(), b"keep");
    let bad = output("png");
    view(&fixture(), &bad, 64);
    assert!(!bad.exists());
    let wrong = output("json");
    fs::write(&wrong, br#"{"schema":"different"}"#).unwrap();
    let html = output("html");
    view(&wrong, &html, 2);
    assert!(!html.exists());
    let run = |before: &Path| {
        Command::new(env!("CARGO_BIN_EXE_veryn"))
            .arg("view")
            .arg(fixture())
            .arg("--before")
            .arg(before)
            .arg("--out")
            .arg(&html)
            .output()
            .unwrap()
            .status
            .code()
    };
    assert_eq!(run(&wrong), Some(2));
    assert!(!html.exists());
    assert_eq!(run(&fixture()), Some(0));
    assert_eq!(
        fs::read_to_string(html).unwrap().matches("<svg ").count(),
        2
    );
}

#[test]
fn view_cp01_matches_pinned_digest() {
    let out = output("svg");
    view(&fixture(), &out, 0);
    let image = fs::read_to_string(out).unwrap();
    let description = "<desc>From left to right, the columns show entrypoints, guards or assumptions, and sinks. \
                       This drawing shows 12 cards and 3 obligations.</desc>";
    let body = image.split_once('>').unwrap().1;
    assert!(body.starts_with(&format!("<title>WhyFlow</title>{description}")));
    assert_eq!(image.matches(description).count(), 1);
    let original = image.replacen(description, "", 1);
    assert_eq!(
        ContentDigest::of_bytes(original.as_bytes()).to_string(),
        "b3:7b92ef490e56b35a508e8a9a72e734f7f20a393e13d24f9674effb9f04430c2c"
    );
    assert_eq!(
        ContentDigest::of_bytes(image.as_bytes()).to_string(),
        "b3:2353fc933f78f9bc443623b9599bf1bab34987dc866e3d37bd568b1ff25abe60"
    );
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

fn render_svg_input(doc: &[u8], before: Option<&Path>, ext: &str, code: i32) -> (PathBuf, String) {
    let input = output("json");
    fs::write(&input, doc).unwrap();
    let out = output(ext);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_veryn"));
    cmd.arg("view").arg(input);
    if let Some(path) = before {
        cmd.arg("--before").arg(path);
    }
    let result = cmd.arg("--out").arg(&out).output().unwrap();
    assert_eq!(result.status.code(), Some(code), "{result:?}");
    assert!(result.stdout.is_empty());
    let stderr = String::from_utf8(result.stderr).unwrap();
    if code == 2 {
        assert_eq!(stderr.lines().count(), 1);
        assert!(!out.exists());
    }
    (out, stderr)
}

#[test]
fn view_project_svg_mixed_fixture() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/universal/mixed");
    let p = analyze_view_fixture(&root, false);
    let unmatched: usize = p["shared"]
        .as_object()
        .unwrap()
        .values()
        .map(|file| file["unmatched"].as_array().unwrap().len())
        .sum();
    assert!(unmatched > 0);
    assert_eq!(p["schema"], "veryn.analysis/1");
    let sinks = p["syntax_sinks"].as_array().unwrap();
    assert!(!sinks.is_empty());
    let bytes = serde_json::to_vec(&p).unwrap();
    let render = || fs::read_to_string(render_svg_input(&bytes, None, "svg", 0).0).unwrap();
    let text = render();
    assert_eq!(text, render());
    assert_eq!(text.matches("class=\"sink syntax\"").count(), sinks.len());
    assert!(text.contains("Coverage: partial"));
    assert_eq!(text.matches(r#"class="sink shared""#).count(), unmatched);
    assert!(text.contains("workflow.py"));
}

#[test]
fn view_project_svg_shared_refused() {
    for shared in [
        serde_json::json!({"file.ts":{"findings":[]}}),
        serde_json::json!({}),
        serde_json::Value::Null,
    ] {
        let doc = serde_json::json!({"schema":"veryn.analysis/1","analysis":null,
            "syntax_sinks":[],"syntax_guards":[],"shared":shared});
        for ext in ["svg", "html"] {
            let (_, err) = render_svg_input(doc.to_string().as_bytes(), None, ext, 2);
            assert!(err.contains("invalid shared route report"));
        }
    }
}

#[test]
fn view_project_svg_mixed_schemas() {
    let input = fixture();
    let root = input.parent().unwrap();
    let plain = analyze_view_fixture(root, false);
    let project = analyze_view_fixture(root, true);
    assert_eq!(plain["schema"], "veryn.analysis/0");
    assert_eq!(project["schema"], "veryn.analysis/1");
    for (after, before) in [(&project, &plain), (&plain, &project)] {
        let path = output("json");
        fs::write(&path, before.to_string()).unwrap();
        let (out, _) = render_svg_input(after.to_string().as_bytes(), Some(&path), "html", 0);
        assert_eq!(fs::read_to_string(out).unwrap().matches("<svg ").count(), 2);
    }
}

#[test]
fn view_project_svg_malformed_refused() {
    let valid = fs::read(fixture()).unwrap();
    for bad in [
        r#"{"schema":"veryn.analysis/1","syntax_sinks":[]}"#,
        r#"{"schema":"veryn.analysis/1","analysis":null}"#,
        r#"{"schema":"veryn.analysis/1","analysis":null,"syntax_sinks":[{"language":"python","at":"a.py:1:1"}]}"#,
        r#"{"schema":"veryn.analysis/2"}"#,
        "not JSON",
    ] {
        let path = output("json");
        fs::write(&path, bad).unwrap();
        for ext in ["svg", "html"] {
            for (_, err) in [
                render_svg_input(bad.as_bytes(), None, ext, 2),
                render_svg_input(&valid, Some(&path), ext, 2),
            ] {
                if bad.contains("veryn.analysis/2") {
                    assert!(err.contains("expected veryn.analysis/0"));
                }
            }
        }
    }
}
