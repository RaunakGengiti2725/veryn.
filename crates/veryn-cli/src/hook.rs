mod brief;
mod config;

use serde_json::{Value, json};
use std::{
    ffi::OsString,
    io::{self, Read, Write},
    path::{Component, Path},
    process::ExitCode,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};
use veryn_core::id::RepoPath;
use veryn_store::capture::{self, ProjectOptions};
use veryn_verify::cold;

const CURSOR: &str =
    "cursor postToolUse Write: no documented file path field (docs fetched 2026-12-12)";
const CODEX: &str = "codex apply_patch: no documented file path or patch grammar for tool_input.command (docs fetched 2026-12-12)";
const INVALID: &str = "invalid hook input";
const UNAVAILABLE: &str = "no advisory available for this file";
type Response = Result<Option<String>, &'static str>;

#[derive(Clone, Copy)]
enum Provider {
    Claude,
    Cursor,
    Codex,
}

fn usage() -> ExitCode {
    eprintln!(
        "usage: veryn hook <claude|cursor|codex>\n       veryn hooks init <claude|cursor|codex> [--dir <project>] [--print]"
    );
    ExitCode::from(64)
}

pub fn run(args: &[OsString]) -> ExitCode {
    let (init, name, flags) = match args {
        [cmd, name] if cmd == "hook" => (false, name, &[][..]),
        [cmd, sub, name, rest @ ..] if cmd == "hooks" && sub == "init" => (true, name, rest),
        _ => return usage(),
    };
    let provider = match name.to_str() {
        Some("claude") => Provider::Claude,
        Some("cursor") => Provider::Cursor,
        Some("codex") => Provider::Codex,
        _ => return usage(),
    };
    if init {
        return config::init(provider, flags);
    }
    // Only the main thread writes output. A late analysis cannot deliver context.
    let (tx, rx) = mpsc::channel();
    let worker = thread::Builder::new().spawn(move || {
        let _ = tx.send(read_event(provider));
    });
    let result = match worker {
        Ok(_) => rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or(Err("hook timed out or stopped")),
        Err(_) => Err("could not start hook"),
    };
    match result {
        Ok(Some(line)) => {
            let _ = writeln!(io::stdout().lock(), "{line}");
        }
        Ok(None) => {}
        Err(reason) => {
            let _ = writeln!(io::stderr().lock(), "veryn: {reason}");
        }
    }
    ExitCode::SUCCESS
}

fn read_event(provider: Provider) -> Response {
    const LIMIT: u64 = 1024 * 1024;
    let mut bytes = Vec::new();
    io::stdin()
        .lock()
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| INVALID)?;
    if bytes.len() > LIMIT as usize {
        return Err("hook input exceeds 1 MiB");
    }
    let data: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    // Cursor Common schema / Input (all hooks), Matcher configuration, preToolUse,
    // postToolUse and afterFileEdit: only the last has file_path, but no context output.
    // Claude Code and Codex Common input fields: hook_event_name and cwd.
    let event = data["hook_event_name"].as_str().ok_or(INVALID)?;
    let tool = data["tool_name"].as_str();
    if matches!(provider, Provider::Cursor) {
        let roots = data["workspace_roots"].as_array().ok_or(INVALID)?;
        if roots.is_empty() || !roots.iter().all(Value::is_string) {
            return Err(INVALID);
        }
        return Err(match (event, tool) {
            ("preToolUse", Some("Write")) => {
                "cursor preToolUse Write: no documented file path or context field (docs fetched 2026-12-12)"
            }
            ("postToolUse", Some("Write")) => CURSOR,
            ("afterFileEdit", _) if data["file_path"].is_string() => {
                "cursor afterFileEdit: no documented context output field (docs fetched 2026-12-12)"
            }
            _ => "unsupported hook event or tool",
        });
    }
    let cwd = data["cwd"].as_str().ok_or(INVALID)?;
    if !matches!(event, "PreToolUse" | "PostToolUse") {
        return Err("unsupported hook event");
    }
    // Codex Tool coverage, PreToolUse and PostToolUse: aliases are matchers
    // only. The canonical tool_name is apply_patch; command is not a path.
    if matches!(provider, Provider::Codex) {
        return Err(if tool == Some("apply_patch") {
            CODEX
        } else {
            "unsupported hook tool"
        });
    }
    // Claude Code PreToolUse input (Write, Edit) and PostToolUse input.
    if !matches!(tool, Some("Edit" | "Write")) {
        return Err("unsupported hook tool");
    }
    let file = data["tool_input"]["file_path"].as_str().ok_or(INVALID)?;
    let Some(text) = analyze(Path::new(cwd), Path::new(file)).ok_or(UNAVAILABLE)? else {
        return Ok(None);
    };
    // JSON output / Add context for Claude, PreToolUse and PostToolUse decision control.
    Ok(Some(
        json!({"hookSpecificOutput": {
            "hookEventName": event,
            "additionalContext": format!("veryn. (advisory, not a review): {text}")
        }})
        .to_string(),
    ))
}

fn analyze(root: &Path, file: &Path) -> Option<Option<String>> {
    if !root.is_absolute()
        || !file.is_absolute()
        || root
            .components()
            .chain(file.components())
            .any(|c| c == Component::ParentDir)
        || root.symlink_metadata().ok()?.is_symlink()
    {
        return None;
    }
    let canonical = root.canonicalize().ok()?;
    let relative = file
        .strip_prefix(root)
        .or_else(|_| file.strip_prefix(&canonical))
        .ok()?;
    let mut target = canonical.clone();
    let mut parts = Vec::new();
    for part in relative.components() {
        let Component::Normal(name) = part else {
            return None;
        };
        target.push(name);
        if target.symlink_metadata().ok()?.is_symlink() {
            return None;
        }
        parts.push(name.to_str()?);
    }
    let path = RepoPath::new(&parts.join("/")).ok()?;
    let snapshot = capture::project(
        &canonical,
        &RepoPath::new("policy.toml").ok()?,
        &ProjectOptions::new(Arc::new(cold::classify_project_path)),
    )
    .ok()?;
    let driver = cold::Driver::new(thread::available_parallelism().ok()?.get()).ok()?;
    let report = driver.analyze_project(&snapshot, None).ok()?;
    brief::render(&report, &path).ok()
}
