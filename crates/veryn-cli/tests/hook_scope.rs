use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    process::{Command, Output, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

fn invoke(provider: &str, input: Value) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .args(["hook", provider])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    output
}

#[test]
fn cursor_record_cannot_emit_context() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("veryn-cursor-scope-{}-{stamp}", std::process::id()));
    fs::create_dir(&root).unwrap();
    fs::create_dir(root.join(".git")).unwrap();
    fs::write(root.join("a.ts"), "export const x = 1;").unwrap();
    let event = json!({
        "workspace_roots": [&root], "conversation_id": "scope",
        "hook_event_name": "afterFileEdit", "tool_name": "Write", "file_path": root.join("a.ts")
    });
    let output = invoke("cursor", event);
    assert!(
        output.stdout.is_empty() && output.stderr.is_empty(),
        "{output:?}"
    );
    assert_eq!(
        fs::read_dir(root.join(".git/veryn/hooks/cursor"))
            .unwrap()
            .count(),
        1
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn unsupported_and_empty_events_cannot_emit_context() {
    let root = fs::canonicalize("tests/data/basic").unwrap();
    let mut event = json!({
        "cwd": root, "hook_event_name": "PreToolUse", "tool_name": "apply_patch",
        "tool_input": {"command": "*** Begin Patch\n*** Add File: new.ts\n*** End Patch"}
    });
    let noop = invoke("codex", event.clone());
    assert!(noop.stdout.is_empty() && noop.stderr.is_empty(), "{noop:?}");
    event["hook_event_name"] = json!("other");
    let unsupported = invoke("codex", event);
    assert!(unsupported.stdout.is_empty());
    assert_eq!(unsupported.stderr, b"veryn: unsupported hook event\n");
    let invalid = invoke("claude", json!({}));
    assert!(invalid.stdout.is_empty());
    assert_eq!(invalid.stderr, b"veryn: invalid hook input\n");
}
