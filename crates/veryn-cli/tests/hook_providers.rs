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
#[path = "../src/recipe.rs"]
mod recipe;
#[path = "hook_contract/project.rs"]
mod reference;
#[path = "hook_contract/report.rs"]
mod report;
#[path = "support/shared_fixture.rs"]
mod shared_fixture;
#[allow(dead_code)]
#[path = "../src/summary.rs"]
mod summary;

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
const INVALID: &str = "veryn: invalid hook input\n";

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

/// The brief for the mixed fixture's Python file, which takes the shared route:
/// its one sink is a deep Unknown, no longer a syntax-only match.
const SHARED_PY: &str = "coverage=partial Unknown=1@4:5 StaticCandidate=0 EstablishedUnderModel=0";

/// The binary itself: a quiet file speaks while a sink entry matches no call, and is
/// quiet again as soon as the entry has one.
#[test]
fn hook_names_an_unmatched_sink() {
    let root = copy(BASIC);
    let file = root.join("b.ts");
    let data = claude("pre", &root, &file);
    let input = data.to_string();
    let quiet = send("claude", input.as_bytes());
    assert!(
        quiet.stdout.is_empty() && quiet.stderr.is_empty(),
        "{quiet:?}"
    );
    fs::write(root.join("a.ts"), "export function saveItem() {}\n").unwrap();
    let out = send("claude", input.as_bytes());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().as_bytes(),
        response(
            &data,
            "coverage=partial Unknown=0 StaticCandidate=0 EstablishedUnderModel=0 unmatched_policy_sinks=1 \"b.ts\""
        )
    );

    // The count of a finding is the real one, not a fixed zero. A file with syntax rules
    // only has no counts of a deep report. No call for the sinks of the other languages.
    let mixed = temp();
    for name in ["policy.toml", "workflow.py", "workflow.go"] {
        fs::copy(Path::new(MIXED).join(name), mixed.join(name)).unwrap();
    }
    for (name, text) in [
        ("workflow.py", format!("{SHARED_PY} unmatched_policy_sinks=5 \"workflow.py\"")),
        (
            "workflow.go",
            "coverage=partial Unknown(UnsupportedLanguage)=1@6:5 sites=1 unanalyzed=1 unmatched_policy_sinks=5 \"workflow.go\"".into(),
        ),
    ] {
        let data = claude("pre", &mixed, &mixed.join(name));
        let out = send("claude", data.to_string().as_bytes());
        assert_eq!(out.stdout, response(&data, &text), "{name}");
    }
}

#[test]
fn hook_claude_pre_and_post() {
    let basic = copy(BASIC);
    let mixed = copy(MIXED);
    for kind in ["pre", "post"] {
        for (root, file, fields) in [
            (&basic, "a.ts", BASIC_COUNTS),
            (&mixed, "workflow.py", SHARED_PY),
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
    unavailable("cursor", "post", INVALID);
    unavailable("cursor", "after", INVALID);
}

#[test]
fn hook_codex_pre_and_post() {
    for kind in ["pre", "post"] {
        unavailable("codex", kind, INVALID);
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
        // The simulator does not model the shared route: it scores the empty
        // registry, and each shared-route file is pinned instead.
        let legacy = shared_fixture::legacy_only(&snapshot);
        for file in files {
            let data = claude("pre", &dir, &dir.join(file));
            let out = send("claude", data.to_string().as_bytes());
            let key = veryn_core::id::RepoPath::new(file).unwrap();
            if r.shared().contains_key(&key) {
                assert_eq!((root, *file), (MIXED, "workflow.py"));
                assert_eq!(
                    out.stdout,
                    response(&data, &format!("{SHARED_PY} \"{file}\""))
                );
                continue;
            }
            match project::brief(&legacy, &key) {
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
    for provider in ["cursor", "codex"] {
        let out = run(&["hooks", "init", provider, "--dir", root, "--print"]);
        assert!(out.status.success() && out.stderr.is_empty());
        assert_eq!(
            serde_json::from_slice::<Value>(&out.stdout).unwrap(),
            settings(provider)
        );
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

fn settings(provider: &str) -> Value {
    if provider == "cursor" {
        return json!({"version":1,"hooks":{
            "afterFileEdit":[{"command":"veryn hook cursor"}],
            "postToolUse":[{"command":"veryn hook cursor","matcher":"Write"}]
        }});
    }
    let group = json!([{"matcher":"apply_patch","hooks":[
        {"type":"command","command":"veryn hook codex","timeout":5}
    ]}]);
    json!({"hooks":{"PreToolUse":group,"PostToolUse":group}})
}

fn installer(provider: &str) {
    let dir = temp();
    let dot = format!(".{provider}");
    let path = dir.join(&dot).join("hooks.json");
    let preview = run(&[
        "hooks",
        "init",
        provider,
        "--print",
        "--dir",
        dir.to_str().unwrap(),
    ]);
    assert!(preview.status.success() && preview.stderr.is_empty());
    assert_eq!(
        serde_json::from_slice::<Value>(&preview.stdout).unwrap(),
        settings(provider)
    );
    assert!(!dir.join(&dot).exists());
    let args = ["hooks", "init", provider, "--dir", dir.to_str().unwrap()];
    let out = run(&args);
    assert!(out.status.success() && out.stdout.is_empty() && out.stderr.is_empty());
    assert_eq!(fs::read(&path).unwrap(), preview.stdout);
    fs::write(&path, b"existing").unwrap();
    let out = run(&args);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stdout, preview.stdout);
    assert_eq!(
        out.stderr,
        format!("veryn: {dot}/hooks.json already exists. Merge the printed hooks by hand.\n")
            .as_bytes()
    );
    assert_eq!(fs::read(path).unwrap(), b"existing");
    #[cfg(unix)]
    {
        let home = temp();
        let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
            .current_dir(&home)
            .env("HOME", &home)
            .args(["hooks", "init", provider])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(!home.join(&dot).exists());
        let linked = temp();
        std::os::unix::fs::symlink(&home, linked.join(&dot)).unwrap();
        assert_eq!(
            run(&["hooks", "init", provider, "--dir", linked.to_str().unwrap()])
                .status
                .code(),
            Some(1)
        );
        assert_eq!(fs::read_dir(home).unwrap().count(), 0);
    }
}

#[test]
fn cursor_init() {
    installer("cursor");
}

#[test]
fn codex_init() {
    installer("codex");
}

#[test]
fn claude_unchanged() {
    let root = copy(BASIC);
    for kind in ["pre", "post"] {
        let data = claude(kind, &root, &root.join("a.ts"));
        let out = send("claude", data.to_string().as_bytes());
        assert_eq!(
            out.stdout,
            response(&data, &format!("{BASIC_COUNTS} \"a.ts\""))
        );
        assert!(out.stderr.is_empty());
    }
}

#[test]
fn codex_pre_post_context() {
    let basic = copy(BASIC);
    let mixed = copy(MIXED);
    for kind in ["pre", "post"] {
        let mut data = event("codex", kind);
        data["cwd"] = json!(basic);
        for op in ["Update", "Add", "Delete"] {
            data["tool_input"]["command"] = json!(format!(
                "*** Begin Patch\n*** {op} File: a.ts\n*** End Patch"
            ));
            let out = send("codex", data.to_string().as_bytes());
            assert!(out.stderr.is_empty(), "{out:?}");
            if op == "Update" || (op == "Add" && kind == "post") {
                assert_eq!(
                    out.stdout,
                    response(&data, &format!("{BASIC_COUNTS} \"a.ts\""))
                );
            } else {
                assert!(out.stdout.is_empty(), "{out:?}");
            }
        }
        data["tool_input"]["command"] =
            json!("*** Begin Patch\n*** Update File: old.ts\n*** Move to: a.ts\n*** End Patch");
        let out = send("codex", data.to_string().as_bytes());
        if kind == "post" {
            assert_eq!(
                out.stdout,
                response(&data, &format!("{BASIC_COUNTS} \"a.ts\""))
            );
        } else {
            assert!(out.stdout.is_empty());
        }
        data["cwd"] = json!(mixed);
        data["tool_input"]["command"] = json!(
            "*** Begin Patch\n*** Update File: workflow.rb\n*** Update File: workflow.py\n*** Update File: workflow.rb\n*** Update File: workflow.go\n*** Update File: workflow.php\n*** Update File: Workflow.cs\n*** End Patch"
        );
        let out = send("codex", data.to_string().as_bytes());
        let value: Value = serde_json::from_slice(&out.stdout).unwrap();
        let lines: Vec<_> = value["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .lines()
            .collect();
        assert_eq!(lines.len(), 4);
        for (line, name) in lines
            .iter()
            .zip(["workflow.rb", "workflow.py", "workflow.go"])
        {
            assert!(line.contains(name), "{lines:?}");
        }
        assert_eq!(lines[3], "(+2 more files not briefed)");
        for alias in ["Write", "Edit"] {
            data["tool_name"] = json!(alias);
            let out = send("codex", data.to_string().as_bytes());
            assert_eq!(out.stderr, b"veryn: unsupported hook tool\n");
            assert!(out.stdout.is_empty());
        }
    }
}

fn cursor(kind: &str, roots: &[&Path], id: &str, file: &Path) -> Output {
    let mut data = event("cursor", kind);
    data["conversation_id"] = json!(id);
    data["workspace_roots"] = json!(roots);
    if kind == "after" {
        data["file_path"] = json!(file);
    } else {
        data["tool_input"] = json!({"file_path":"/not/a/source.ts"});
    }
    send("cursor", data.to_string().as_bytes())
}

fn queue(root: &Path) -> PathBuf {
    root.join(".git/veryn/hooks/cursor")
}

fn record(root: &Path, name: &str) -> PathBuf {
    let out = cursor("after", &[root], "one", &root.join(name));
    assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
    let mut files = fs::read_dir(queue(root)).unwrap();
    let path = files.next().unwrap().unwrap().path();
    assert!(files.next().is_none());
    path
}

#[test]
fn cursor_after_edit_records() {
    let root = copy(BASIC);
    let file = root.join("a.ts");
    let invalid = |roots: &[&Path], msg: &str| {
        let out = cursor("after", roots, "one", &file);
        assert!(out.stdout.is_empty());
        assert_eq!(out.stderr, msg.as_bytes());
        assert!(!queue(&root).exists());
    };
    let missing = "veryn: cursor hook state needs a .git directory\n";
    invalid(&[&root], missing);
    invalid(&[&temp()], INVALID);
    invalid(&[root.parent().unwrap(), &root], INVALID);
    fs::write(root.join(".git"), "gitdir: elsewhere").unwrap();
    invalid(&[&root], missing);
    #[cfg(unix)]
    {
        let outside = temp();
        let linked = copy(BASIC);
        std::os::unix::fs::symlink(&outside, linked.join(".git")).unwrap();
        let out = cursor("after", &[&linked], "one", &linked.join("a.ts"));
        assert_eq!(out.stderr, missing.as_bytes());
        assert!(out.stdout.is_empty());
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
        let nested = copy(BASIC);
        fs::create_dir(nested.join(".git")).unwrap();
        std::os::unix::fs::symlink(&outside, nested.join(".git/veryn")).unwrap();
        let out = cursor("after", &[&nested], "one", &nested.join("a.ts"));
        assert_eq!(out.stderr, b"veryn: could not access cursor hook state\n");
        assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
    }
    let root = copy(BASIC);
    fs::create_dir(root.join(".git")).unwrap();
    let path = record(&root, "a.ts");
    assert_eq!(fs::read(&path).unwrap(), b"a.ts\n");
    let digest = veryn_core::id::ContentDigest::of_bytes(b"one");
    let prefix: String = digest.as_bytes()[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let name = path.file_name().unwrap().to_str().unwrap();
    assert!(name.starts_with(&format!("{prefix}-")) && name.ends_with(".path"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        for dir in path.ancestors().skip(1).take(3) {
            assert_eq!(dir.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        }
    }
}

fn cursor_bytes() -> Vec<u8> {
    format!("{{\"additional_context\":\"veryn. (advisory, not a review): {BASIC_COUNTS} \\\"a.ts\\\"\"}}\n").into_bytes()
}

#[test]
fn cursor_post_tool_delivers() {
    let root = copy(BASIC);
    fs::create_dir(root.join(".git")).unwrap();
    let path = record(&root, "a.ts");
    let post = |id| cursor("post", &[&root], id, &root);
    assert!(post("two").stdout.is_empty());
    assert!(path.exists());
    let out = post("one");
    assert_eq!(out.stdout, cursor_bytes(), "{out:?}");
    assert!(out.stderr.is_empty());
    assert!(post("one").stdout.is_empty());
    assert_eq!(fs::read_dir(queue(&root)).unwrap().count(), 0);
    fs::write(&path, b"a.ts\n").unwrap();
    fs::File::open(&path)
        .unwrap()
        .set_modified(UNIX_EPOCH)
        .unwrap();
    assert!(post("one").stdout.is_empty());
    assert!(path.exists());
    let mut other = event("cursor", "post");
    other["workspace_roots"] = json!([root]);
    other["conversation_id"] = json!("one");
    other["tool_name"] = json!("Read");
    assert_eq!(
        send("cursor", other.to_string().as_bytes()).stderr,
        b"veryn: unsupported hook event or tool\n"
    );
    assert!(path.exists());
}

#[test]
fn cursor_multiple_roots() {
    let first = copy(BASIC);
    let second = copy(MIXED);
    for root in [&first, &second] {
        fs::create_dir(root.join(".git")).unwrap();
    }
    let a = record(&first, "a.ts");
    let b = record(&second, "workflow.py");
    let bare = temp();
    let post = |id| cursor("post", &[&second, &bare, &first], id, &first);
    assert!(post("two").stdout.is_empty());
    assert!(a.exists() && b.exists());
    let out = post("one");
    assert_eq!(out.stdout, cursor_bytes());
    assert_eq!(
        out.stderr,
        b"veryn: cursor hook state needs a .git directory\n"
    );
    assert!(!a.exists() && b.exists());
    let out = post("one");
    assert!(
        String::from_utf8(out.stdout)
            .unwrap()
            .contains("workflow.py")
    );
    assert!(!b.exists());
}

#[test]
fn cursor_record_limit_and_workspace_tie() {
    let roots = [copy(BASIC), copy(MIXED)];
    for root in &roots {
        fs::create_dir(root.join(".git")).unwrap();
    }
    let a = record(&roots[0], "a.ts");
    let b = record(&roots[1], "workflow.py");
    let prefix = a
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .split('-')
        .next()
        .unwrap();
    for i in 0..65 {
        fs::write(
            queue(&roots[0]).join(format!("{prefix}-{i}-1.path")),
            b"a.ts\n",
        )
        .unwrap();
    }
    let tie = queue(&roots[1]).join(format!("{prefix}-0-1.path"));
    fs::write(&tie, b"workflow.py\n").unwrap();
    let out = cursor("post", &[&roots[0], &roots[1]], "one", &roots[0]);
    assert_eq!(out.stdout, cursor_bytes());
    assert_eq!(fs::read_dir(queue(&roots[0])).unwrap().count(), 2);
    assert!(a.exists() && b.exists() && tie.exists());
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
