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
