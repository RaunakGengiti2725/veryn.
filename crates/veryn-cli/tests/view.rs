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
    let bytes = fs::read(out).unwrap();
    assert_eq!(
        ContentDigest::of_bytes(&bytes).to_string(),
        "b3:7b92ef490e56b35a508e8a9a72e734f7f20a393e13d24f9674effb9f04430c2c"
    );
}
