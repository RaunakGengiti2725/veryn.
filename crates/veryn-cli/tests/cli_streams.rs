use serde_json::Value;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "veryn-streams-{}-{nonce}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        let sandbox = Self(dir);
        sandbox.copy("plain");
        sandbox
    }

    fn copy(&self, name: &str) -> PathBuf {
        let root = self.0.join(name);
        fs::create_dir_all(root.join("src")).unwrap();
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/ts/f03_alt_branch_join");
        for file in [
            "policy.toml",
            "src/auth.ts",
            "src/db.ts",
            "src/workspace.ts",
        ] {
            fs::copy(fixture.join(file), root.join(file)).unwrap();
        }
        root
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_veryn"));
        cmd.current_dir(&self.0).args(args);
        cmd
    }

    fn run(&self, args: &[&str], code: i32) -> Output {
        let out = self.command(args).output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(code),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        out
    }

    fn report(&self, name: &str) -> Vec<u8> {
        let out = self.run(&["analyze", name, "--format", "json"], 0);
        assert!(out.stderr.is_empty());
        assert!(serde_json::from_slice::<Value>(&out.stdout).unwrap()["obligations"].is_array());
        out.stdout
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn closing_stdout_early_reports_one_write_error() {
    let sandbox = Sandbox::new();
    let root = sandbox.copy("large");
    let source = root.join("src/workspace.ts");
    let policy = root.join("policy.toml");
    let text = fs::read_to_string(&source).unwrap();
    let config = fs::read_to_string(&policy).unwrap();
    let handler = &text[text.find("export async function updateWorkspace").unwrap()..];
    let entry = &config[config.find("[[entrypoint]]").unwrap()..config.find("[[guard]]").unwrap()];
    let copies = |s: &str| {
        (0..400)
            .map(|i| s.replace("updateWorkspace", &format!("updateWorkspace{i}")))
            .collect::<String>()
    };
    fs::write(source, text.replace(handler, &copies(handler))).unwrap();
    fs::write(policy, config.replace(entry, &copies(entry))).unwrap();
    for (args, code) in [
        (&["analyze", "large", "--format", "json"][..], 0),
        (&["analyze", "large", "--format", "sarif"][..], 0),
        (&["diff", "large", "large", "--format", "json"][..], 3),
    ] {
        // A reader that drains the same stream must get a complete document.
        let full = sandbox.run(args, code);
        assert!(full.stderr.is_empty());
        assert!(
            full.stdout.len() >= 128 * 1024,
            "{args:?}: {} bytes",
            full.stdout.len()
        );
        assert!(
            serde_json::from_slice::<Value>(&full.stdout)
                .unwrap()
                .is_object()
        );
        let mut child = sandbox
            .command(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut pipe = child.stdout.take().unwrap();
        let mut first = [0];
        pipe.read_exact(&mut first).unwrap();
        assert_eq!(first[0], full.stdout[0]);
        drop(pipe);
        let out = child.wait_with_output().unwrap();
        let error = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}: {error}");
        assert_eq!(error.lines().count(), 1, "{error}");
        assert!(
            error.to_ascii_lowercase().contains("broken pipe"),
            "{error}"
        );
        assert!(!error.to_ascii_lowercase().contains("panic"), "{error}");
    }
}

#[test]
fn project_root_spelling_does_not_change_json() {
    let sandbox = Sandbox::new();
    let plain = sandbox.report("plain");
    for name in [
        "with space",
        "caf\u{e9}",
        "./-name",
        "$(x)",
        #[cfg(unix)]
        "a\"b",
        #[cfg(unix)]
        "line\nbreak",
    ] {
        sandbox.copy(name);
        assert_eq!(sandbox.report(name), plain, "{name:?}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("plain", sandbox.0.join("link")).unwrap();
        assert_eq!(sandbox.report("link"), plain);
    }
    let changed = sandbox.copy("changed");
    fs::write(changed.join("src/extra.ts"), "export const value = 1;\n").unwrap();
    assert_ne!(sandbox.report("changed"), plain);
}

#[cfg(unix)]
#[test]
fn non_regular_inputs_are_not_opened() {
    use std::{
        os::unix::fs::PermissionsExt,
        thread,
        time::{Duration, Instant},
    };
    let sandbox = Sandbox::new();
    let src = sandbox.0.join("plain/src");
    fs::create_dir(src.join("x.ts")).unwrap();
    let regular = src.join("regular.ts");
    fs::write(&regular, "export const value = 1;\n").unwrap();
    let before: Value = serde_json::from_slice(&sandbox.report("plain")).unwrap();
    assert_eq!(before["coverage"]["skipped_files"], serde_json::json!([]));
    assert!(
        Command::new("mkfifo")
            .arg(src.join("pipe.ts"))
            .status()
            .unwrap()
            .success()
    );
    let id = Command::new("id").arg("-u").output().unwrap();
    assert!(id.status.success());
    let root = id.stdout == b"0\n";
    if root {
        eprintln!("Skipping the permission-denied case because the test runs as root.");
    } else {
        fs::set_permissions(&regular, fs::Permissions::from_mode(0o000)).unwrap();
    }
    // Files avoid a full stdout pipe blocking the child while the parent polls.
    let stdout = sandbox.0.join("report.json");
    let stderr = sandbox.0.join("stderr");
    let mut child = sandbox
        .command(&["analyze", "plain", "--format", "json"])
        .stdout(fs::File::create(&stdout).unwrap())
        .stderr(fs::File::create(&stderr).unwrap())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("analysis did not finish with an unread FIFO");
        }
        thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(
        status.code(),
        Some(0),
        "{}",
        fs::read_to_string(stderr).unwrap()
    );
    let doc: Value = serde_json::from_slice(&fs::read(stdout).unwrap()).unwrap();
    let mut expected =
        vec![serde_json::json!({"path":"src/pipe.ts","reason":"read_error:not_regular_file"})];
    if !root {
        expected.push(
            serde_json::json!({"path":"src/regular.ts","reason":"read_error:permission_denied"}),
        );
    }
    assert_eq!(doc["coverage"]["skipped_files"], Value::Array(expected));
    assert!(!doc.to_string().contains("src/x.ts"));
}

#[test]
fn missing_output_parent_does_not_write_stdout_or_create_files() {
    let sandbox = Sandbox::new();
    fs::write(sandbox.0.join("report.json"), sandbox.report("plain")).unwrap();
    let diff = sandbox.run(&["diff", "plain", "plain", "--format", "json"], 3);
    fs::write(sandbox.0.join("diff.json"), diff.stdout).unwrap();
    for (args, name, failure, success) in [
        (
            &["analyze", "plain", "--format", "json", "--stats-out"][..],
            "stats.json",
            1,
            0,
        ),
        (&["view", "report.json", "--out"][..], "report.svg", 2, 0),
        (&["comment", "diff.json", "--out"][..], "comment.md", 1, 0),
        (
            &["diff", "plain", "plain", "--before-out"][..],
            "before.json",
            1,
            3,
        ),
    ] {
        let mut bad = args.to_vec();
        let missing = format!("missing/{name}");
        bad.push(&missing);
        let out = sandbox.run(&bad, failure);
        assert!(out.stdout.is_empty() && !out.stderr.is_empty(), "{bad:?}");
        assert!(!sandbox.0.join("missing").exists());
        let mut good = args.to_vec();
        good.push(name);
        sandbox.run(&good, success);
        assert!(sandbox.0.join(name).metadata().unwrap().len() > 0);
    }
}
