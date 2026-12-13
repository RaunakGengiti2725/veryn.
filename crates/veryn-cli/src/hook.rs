mod brief;
mod config;
mod patch;
mod pending;

use patch::PatchPath;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    ffi::OsString,
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    process::ExitCode,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};
use veryn_core::id::RepoPath;
use veryn_store::capture::{self, ProjectOptions};
use veryn_verify::cold;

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
        let mut warnings = Vec::new();
        let result = read_event(provider, &mut warnings);
        let _ = tx.send((result, warnings));
    });
    let (result, warnings) = match worker {
        Ok(_) => rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or((Err("hook timed out or stopped"), Vec::new())),
        Err(_) => (Err("could not start hook"), Vec::new()),
    };
    for reason in warnings {
        let _ = writeln!(io::stderr().lock(), "veryn: {reason}");
    }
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

fn read_event(provider: Provider, warnings: &mut Vec<&'static str>) -> Response {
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
        let text = match (event, tool) {
            ("preToolUse", Some("Write")) => {
                return Err(
                    "cursor preToolUse Write: no documented file path or context field (docs fetched 2026-12-12)",
                );
            }
            ("postToolUse", Some("Write")) => pending::deliver(&data, warnings)?,
            ("afterFileEdit", _) => return pending::record(&data),
            _ => return Err("unsupported hook event or tool"),
        };
        return Ok(text.map(|text| json!({"additional_context": advisory(&text)}).to_string()));
    }
    let cwd = data["cwd"].as_str().ok_or(INVALID)?;
    if !matches!(event, "PreToolUse" | "PostToolUse") {
        return Err("unsupported hook event");
    }
    // Codex Tool coverage, PreToolUse and PostToolUse: aliases are matchers
    // only. The canonical tool_name is apply_patch; command is not a path.
    let root = Path::new(cwd);
    let (canonical, paths) = match (provider, tool) {
        (Provider::Codex, Some("apply_patch")) => {
            let command = data["tool_input"]["command"].as_str().ok_or(INVALID)?;
            let headers = patch::patch_paths(command).map_err(|_| INVALID)?;
            let canonical = checked_root(root).ok_or(INVALID)?;
            let mut paths = Vec::new();
            for header in headers {
                let path = match header {
                    PatchPath::Updated(path) => path,
                    PatchPath::Added(path) | PatchPath::MovedTo(path) if event == "PostToolUse" => {
                        path
                    }
                    _ => continue,
                };
                // An update followed by a move can leave the old name absent.
                let file = root.join(path.as_str());
                if file
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
                {
                    continue;
                }
                paths.push(relative_path(root, &canonical, &file).ok_or(UNAVAILABLE)?);
            }
            (canonical, paths)
        }
        (Provider::Claude, Some("Edit" | "Write")) => {
            let file = data["tool_input"]["file_path"].as_str().ok_or(INVALID)?;
            let canonical = checked_root(root).ok_or(UNAVAILABLE)?;
            let path = relative_path(root, &canonical, Path::new(file)).ok_or(UNAVAILABLE)?;
            (canonical, vec![path])
        }
        _ => return Err("unsupported hook tool"),
    };
    let Some(text) = analyze(&canonical, paths)? else {
        return Ok(None);
    };
    // JSON output / Add context for Claude, PreToolUse and PostToolUse decision control.
    Ok(Some(
        json!({"hookSpecificOutput": {
            "hookEventName": event,
            "additionalContext": advisory(&text)
        }})
        .to_string(),
    ))
}

fn advisory(text: &str) -> String {
    format!("veryn. (advisory, not a review): {text}")
}

fn checked_root(root: &Path) -> Option<PathBuf> {
    if !root.is_absolute()
        || root.components().any(|c| c == Component::ParentDir)
        || !root.symlink_metadata().ok()?.is_dir()
    {
        return None;
    }
    root.canonicalize().ok()
}

fn relative_path(root: &Path, canonical: &Path, file: &Path) -> Option<RepoPath> {
    if !file.is_absolute() || file.components().any(|c| c == Component::ParentDir) {
        return None;
    }
    let relative = file
        .strip_prefix(root)
        .or_else(|_| file.strip_prefix(canonical))
        .ok()?;
    let mut target = canonical.to_owned();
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
    RepoPath::new(&parts.join("/")).ok()
}

fn analyze(canonical: &Path, mut paths: Vec<RepoPath>) -> Response {
    let mut seen = BTreeSet::new();
    paths.retain(|p| seen.insert(p.clone()));
    if paths.is_empty() {
        return Ok(None);
    }
    let snapshot = capture::project(
        canonical,
        &RepoPath::new("policy.toml").map_err(|_| UNAVAILABLE)?,
        &ProjectOptions::new(Arc::new(cold::classify_project_path)),
    )
    .map_err(|_| UNAVAILABLE)?;
    let workers = thread::available_parallelism().map_err(|_| UNAVAILABLE)?;
    let driver = cold::Driver::new(workers.get()).map_err(|_| UNAVAILABLE)?;
    let report = driver
        .analyze_project(&snapshot, None)
        .map_err(|_| UNAVAILABLE)?;
    let mut briefs = Vec::new();
    for path in paths.iter().take(3) {
        if let Some(text) = brief::render(&report, path).map_err(|_| UNAVAILABLE)? {
            briefs.push(text);
        }
    }
    if paths.len() > 3 {
        briefs.push(format!("(+{} more files not briefed)", paths.len() - 3));
    }
    Ok((!briefs.is_empty()).then(|| briefs.join("\n")))
}
