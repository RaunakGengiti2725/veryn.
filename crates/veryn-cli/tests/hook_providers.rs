use events::{Event, Outcome, Reason, Simulator};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

#[path = "../src/hook/brief.rs"]
mod brief;
#[path = "hook_contract/events.rs"]
mod events;
#[path = "hook_contract/project.rs"]
mod reference;
#[path = "hook_contract/report.rs"]
mod report;

// Replay the original simulator tests, including synthetic snapshots whose
// paths exceed filesystem limits. Compare every projection before delivery.
mod project {
    use super::{Reason, brief, reference};
    use veryn_core::{id::RepoPath, report::project::ProjectReport};

    pub(super) fn brief(r: &ProjectReport, path: &RepoPath) -> Result<Option<Vec<u8>>, Reason> {
        let expected = reference::brief(r, path);
        let actual = brief::render(r, path).map(|v| v.map(String::into_bytes));
        assert_eq!(
            actual.as_ref(),
            expected.as_ref().map_err(|_| &()),
            "{path:?}"
        );
        expected
    }
}

const BASIC: &str = "tests/data/basic";
const CP01: &str = "../../fixtures/ts/cp01_workspace_family";
const MIXED: &str = "../../fixtures/universal/mixed";
const BASIC_COUNTS: &str =
    "coverage=partial Unknown=1@15:3 StaticCandidate=1@5:3 EstablishedUnderModel=1@10:3";
const CURSOR: &str =
    "veryn: cursor postToolUse Write: no documented file path field (docs fetched 2026-12-12)\n";
const CODEX: &str = "veryn: codex apply_patch: no documented file path or patch grammar for tool_input.command (docs fetched 2026-12-12)\n";

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_veryn"))
        .args(args)
        .output()
        .unwrap()
}

fn analyze(root: &str) -> Output {
    run(&["analyze", root, "--format", "json"])
}

fn before(path: &str, out: &Output) -> Outcome {
    let data: Value = serde_json::from_slice(&out.stdout).unwrap();
    let digest = data["inputs"]["snapshot"].as_str().unwrap();
    Simulator::default().respond(Event::new("one", "before_edit", path, digest), out)
}

fn expected(fields: &str, path: &str) -> Outcome {
    Outcome::Brief(format!("{fields} {}", json!(path)).into_bytes())
}

fn temp() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = env::temp_dir().join(format!(
        "veryn-hooks-{}-{}-{stamp}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&path).unwrap();
    path
}

fn copy(root: &str) -> PathBuf {
    let dir = temp();
    for file in fs::read_dir(root).unwrap() {
        let file = file.unwrap();
        fs::copy(file.path(), dir.join(file.file_name())).unwrap();
    }
    dir
}

fn event(provider: &str, kind: &str) -> Value {
    let bytes = fs::read(format!("tests/data/hooks/{provider}/{kind}.json")).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn claude(kind: &str, root: &Path, file: &Path) -> Value {
    let mut data = event("claude", kind);
    data["cwd"] = json!(root);
    data["tool_input"]["file_path"] = json!(file);
    data
}

fn send(provider: &str, input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .args(["hook", provider])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    out
}

fn response(data: &Value, text: &str) -> Vec<u8> {
    format!(
        "{{\"hookSpecificOutput\":{{\"additionalContext\":{},\"hookEventName\":{}}}}}\n",
        json!(format!("veryn. (advisory, not a review): {text}")),
        data["hook_event_name"]
    )
    .into_bytes()
}

#[test]
fn hook_claude_pre_and_post() {
    let basic = copy(BASIC);
    let mixed = copy(MIXED);
    for kind in ["pre", "post"] {
        for (root, file, fields) in [
            (&basic, "a.ts", BASIC_COUNTS),
            (
                &mixed,
                "workflow.py",
                "coverage=partial Unknown(UnsupportedLanguage)=1@4:5 sites=1 unanalyzed=1",
            ),
            (&basic, "b.ts", ""),
        ] {
            let data = claude(kind, root, &root.join(file));
            let out = send("claude", data.to_string().as_bytes());
            assert!(out.stderr.is_empty(), "{out:?}");
            if fields.is_empty() {
                assert!(out.stdout.is_empty());
            } else {
                assert_eq!(out.stdout, response(&data, &format!("{fields} \"{file}\"")));
            }
        }
    }
}

fn unavailable(provider: &str, kind: &str, reason: &str) {
    let out = send(provider, event(provider, kind).to_string().as_bytes());
    assert!(out.stdout.is_empty());
    assert_eq!(out.stderr, reason.as_bytes());
}

#[test]
fn hook_cursor_pre_post_and_after_edit() {
    unavailable(
        "cursor",
        "pre",
        "veryn: cursor preToolUse Write: no documented file path or context field (docs fetched 2026-12-12)\n",
    );
    unavailable("cursor", "post", CURSOR);
    unavailable(
        "cursor",
        "after",
        "veryn: cursor afterFileEdit: no documented context output field (docs fetched 2026-12-12)\n",
    );
}

#[test]
fn hook_codex_pre_and_post() {
    for kind in ["pre", "post"] {
        unavailable("codex", kind, CODEX);
    }
}

fn rejected(provider: &str, input: &[u8]) {
    let out = send(provider, input);
    assert!(out.stdout.is_empty(), "{out:?}");
    let line = String::from_utf8(out.stderr).unwrap().to_lowercase();
    assert_eq!(line.lines().count(), 1);
    for word in ["deny", "block", "safe", "verified", "no issues"] {
        assert!(!line.contains(word), "{line}");
    }
}

#[test]
fn hook_never_blocks() {
    let root = copy(BASIC);
    let other = copy(BASIC);
    let bare = temp();
    fs::copy(root.join("a.ts"), bare.join("a.ts")).unwrap();
    let broken = temp();
    fs::copy(root.join("a.ts"), broken.join("a.ts")).unwrap();
    fs::write(broken.join("policy.toml"), "not a policy").unwrap();
    let missing = root.join("missing");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&other, root.join("link")).unwrap();
    for provider in ["claude", "cursor", "codex"] {
        rejected(provider, b"{");
        let mut large = if provider == "claude" {
            claude("pre", &root, &root.join("a.ts"))
        } else {
            event(provider, "pre")
        }
        .to_string()
        .into_bytes();
        large.resize(1024 * 1024, b' ');
        if provider == "claude" {
            assert!(!send(provider, &large).stdout.is_empty());
        }
        large.push(b' ');
        let out = send(provider, &large);
        assert!(out.stdout.is_empty());
        assert_eq!(out.stderr, b"veryn: hook input exceeds 1 MiB\n");
        for (dir, file) in [
            (&root, other.join("a.ts")),
            (
                &root,
                root.join("..")
                    .join(other.file_name().unwrap())
                    .join("a.ts"),
            ),
            (&root, root.join("link/a.ts")),
            (&root, PathBuf::from("a.ts")),
            (&missing, missing.join("a.ts")),
            (&bare, bare.join("a.ts")),
            (&broken, broken.join("a.ts")),
            (&root, root.join("a.ts")),
        ] {
            let mut data = event(provider, "pre");
            data["cwd"] = json!(dir);
            data["workspace_roots"] = json!([dir]);
            data["tool_input"]["file_path"] = json!(file);
            if file == root.join("a.ts") {
                let mut unknown = data.clone();
                unknown["hook_event_name"] = json!("Other");
                rejected(provider, unknown.to_string().as_bytes());
                data["tool_name"] = json!("Read");
            }
            rejected(provider, data.to_string().as_bytes());
        }
    }
}

#[test]
fn hook_brief_matches_simulator() {
    for (root, files) in [
        (BASIC, &["a.ts", "b.ts"][..]),
        (CP01, &["src/workspace.ts", "src/auth.ts", "src/db.ts"]),
        (
            MIXED,
            &[
                "Workflow.cs",
                "workflow.go",
                "Workflow.java",
                "workflow.php",
                "workflow.py",
                "workflow.rb",
                "workflow.ts",
                "workflow.unknown",
            ],
        ),
    ] {
        let dir = Path::new(root).canonicalize().unwrap();
        let snapshot = veryn_store::capture::project(
            &dir,
            &veryn_core::id::RepoPath::new("policy.toml").unwrap(),
            &veryn_store::capture::ProjectOptions::new(std::sync::Arc::new(
                veryn_verify::cold::classify_project_path,
            )),
        )
        .unwrap();
        let r = veryn_verify::cold::analyze_project(&snapshot).unwrap();
        for file in files {
            let data = claude("pre", &dir, &dir.join(file));
            let out = send("claude", data.to_string().as_bytes());
            match project::brief(&r, &veryn_core::id::RepoPath::new(file).unwrap()) {
                Ok(Some(bytes)) => assert_eq!(
                    out.stdout,
                    response(&data, std::str::from_utf8(&bytes).unwrap())
                ),
                Ok(None) => assert!(out.stdout.is_empty() && out.stderr.is_empty()),
                Err(_) => assert!(out.stdout.is_empty() && !out.stderr.is_empty()),
            }
        }
    }
}

#[test]
fn hooks_init_creates_and_refuses() {
    let dir = temp();
    let root = dir.to_str().unwrap();
    let golden = include_bytes!("data/hooks/claude/settings.json");
    for (provider, reason) in [("cursor", CURSOR), ("codex", CODEX)] {
        for print in [false, true] {
            let mut args = vec!["hooks", "init", provider, "--dir", root];
            if print {
                args.push("--print");
            }
            let out = run(&args);
            assert_eq!(out.status.code(), Some(1));
            assert!(out.stdout.is_empty());
            assert_eq!(out.stderr, reason.as_bytes());
        }
    }
    let preview = run(&["hooks", "init", "claude", "--print", "--dir", root]);
    assert!(preview.status.success() && preview.stderr.is_empty());
    assert_eq!(preview.stdout, golden);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    let args = ["hooks", "init", "claude", "--dir", root];
    let out = run(&args);
    assert!(out.status.success() && out.stdout.is_empty() && out.stderr.is_empty());
    let path = dir.join(".claude/settings.json");
    assert_eq!(fs::read(&path).unwrap(), golden);
    fs::write(&path, b"existing settings").unwrap();
    let out = run(&args);
    assert_eq!(fs::read(path).unwrap(), b"existing settings");
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stdout, golden);
    assert!(String::from_utf8(out.stderr).unwrap().contains("Merge"));
    #[cfg(unix)]
    {
        let home = temp();
        let output = Command::new(env!("CARGO_BIN_EXE_veryn"))
            .current_dir(&home)
            .env("HOME", &home)
            .args(["hooks", "init", "claude"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(!home.join(".claude").exists());
        let linked = temp();
        let outside = temp();
        std::os::unix::fs::symlink(&outside, linked.join(".claude")).unwrap();
        assert_eq!(
            run(&["hooks", "init", "claude", "--dir", linked.to_str().unwrap()])
                .status
                .code(),
            Some(1)
        );
        assert!(fs::read_dir(outside).unwrap().next().is_none());
    }
}

#[test]
fn hook_determinism() {
    let root = copy(BASIC);
    let data = claude("pre", &root, &root.join("a.ts")).to_string();
    let out = send("claude", data.as_bytes());
    assert!(!out.stdout.is_empty());
    assert_eq!(out.stdout, send("claude", data.as_bytes()).stdout);
    let cold = |threads| {
        run(&[
            "analyze",
            root.to_str().unwrap(),
            "--format",
            "json",
            "--threads",
            threads,
        ])
    };
    let one = cold("1");
    let four = cold("4");
    assert!(one.status.success() && four.status.success());
    assert_eq!(one.stdout, four.stdout);
    assert_eq!(before("a.ts", &one), before("a.ts", &four));
}

#[test]
fn hook_usage() {
    for args in [
        &["hook"][..],
        &["hook", "other"],
        &["hook", "claude", "extra"],
        &["hooks"],
        &["hooks", "init"],
        &["hooks", "init", "other"],
        &["hooks", "init", "claude", "--dir"],
        &["hooks", "init", "claude", "--print", "--print"],
    ] {
        let out = run(args);
        assert_eq!(out.status.code(), Some(64));
        assert!(out.stdout.is_empty() && out.stderr.starts_with(b"usage:"));
    }
}
