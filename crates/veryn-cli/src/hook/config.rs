use super::{Provider, usage};
use std::{
    env,
    ffi::OsString,
    fs::{self, File},
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

// Claude Code Configuration / Hook locations, Command hook fields,
// PreToolUse and PostToolUse: project settings with tool-name matchers.
const SETTINGS: &str = r#"{
  "hooks": {
    "PreToolUse": [
      { "matcher": "Edit|Write", "hooks": [{ "type": "command", "command": "veryn hook claude" }] }
    ],
    "PostToolUse": [
      { "matcher": "Edit|Write", "hooks": [{ "type": "command", "command": "veryn hook claude" }] }
    ]
  }
}
"#;

const CURSOR: &str = r#"{
  "version": 1,
  "hooks": {
    "afterFileEdit": [{ "command": "veryn hook cursor" }],
    "postToolUse": [{ "command": "veryn hook cursor", "matcher": "Write" }]
  }
}
"#;

const CODEX: &str = r#"{
  "hooks": {
    "PreToolUse": [
      { "matcher": "apply_patch", "hooks": [{ "type": "command", "command": "veryn hook codex", "timeout": 5 }] }
    ],
    "PostToolUse": [
      { "matcher": "apply_patch", "hooks": [{ "type": "command", "command": "veryn hook codex", "timeout": 5 }] }
    ]
  }
}
"#;

const OPENCODE: &str = include_str!("opencode.js");

pub(super) fn init(provider: Provider, mut args: &[OsString]) -> ExitCode {
    let mut dir = None;
    let mut print = false;
    while !args.is_empty() {
        match args {
            [flag, rest @ ..] if flag == "--print" && !print => {
                print = true;
                args = rest;
            }
            [flag, value, rest @ ..]
                if flag == "--dir"
                    && dir.is_none()
                    && !value.is_empty()
                    && !value.as_encoded_bytes().starts_with(b"-") =>
            {
                dir = Some(Path::new(value));
                args = rest;
            }
            _ => return usage(),
        }
    }
    let (path, settings) = match provider {
        Provider::Cursor => (".cursor/hooks.json", CURSOR),
        Provider::Codex => (".codex/hooks.json", CODEX),
        Provider::OpenCode => (".opencode/plugins/veryn.js", OPENCODE),
        Provider::Claude => (".claude/settings.json", SETTINGS),
    };
    let result = if print {
        snippet(settings).map_err(String::from)
    } else {
        install(dir.unwrap_or(Path::new(".")), path, settings)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            crate::summary::print_error(reason);
            ExitCode::FAILURE
        }
    }
}

fn snippet(settings: &str) -> Result<(), &'static str> {
    io::stdout()
        .lock()
        .write_all(settings.as_bytes())
        .map_err(|_| "could not print settings")
}

fn install(project: &Path, path: &str, settings: &str) -> Result<(), String> {
    const INVALID: &str = "choose a project directory, not a home directory or symbolic link";
    const FAILED: &str = "could not create project settings";
    let metadata = project.symlink_metadata().map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            format!("{}: no such directory", crate::summary::error_path(project))
        } else {
            INVALID.to_owned()
        }
    })?;
    if metadata.is_symlink() {
        return Err(INVALID.into());
    }
    let root = project.canonicalize().map_err(|_| INVALID)?;
    let home = env::home_dir()
        .and_then(|p| p.canonicalize().ok())
        .ok_or(INVALID)?;
    if root == home || root.parent().is_none() {
        return Err(INVALID.into());
    }
    if !root.is_dir() {
        return Err(format!(
            "{}: not a directory",
            crate::summary::error_path(project)
        ));
    }
    let target = root.join(path);
    let mut dir = root.clone();
    for part in Path::new(path).parent().ok_or(INVALID)? {
        dir.push(part);
        match fs::create_dir(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                if !dir.symlink_metadata().map_err(|_| FAILED)?.is_dir() {
                    return Err(INVALID.into());
                }
            }
            Err(_) => return Err(FAILED.into()),
        }
    }
    match File::create_new(target) {
        Ok(mut file) => file
            .write_all(settings.as_bytes())
            .map_err(|_| FAILED.into()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            snippet(settings)?;
            Err(format!(
                "{path} already exists. Merge the printed hooks by hand."
            ))
        }
        Err(_) => Err(FAILED.into()),
    }
}
