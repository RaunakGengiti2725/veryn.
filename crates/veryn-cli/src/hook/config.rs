use super::{CODEX, CURSOR, Provider, usage};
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
    let result = match provider {
        Provider::Cursor => Err(CURSOR),
        Provider::Codex => Err(CODEX),
        Provider::Claude if print => snippet(),
        Provider::Claude => install(dir.unwrap_or(Path::new("."))),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("veryn: {reason}");
            ExitCode::FAILURE
        }
    }
}

fn snippet() -> Result<(), &'static str> {
    io::stdout()
        .lock()
        .write_all(SETTINGS.as_bytes())
        .map_err(|_| "could not print settings")
}

fn install(project: &Path) -> Result<(), &'static str> {
    const INVALID: &str = "choose a project directory, not a home directory or symbolic link";
    const FAILED: &str = "could not create project settings";
    if project
        .symlink_metadata()
        .map_err(|_| INVALID)?
        .is_symlink()
    {
        return Err(INVALID);
    }
    let root = project.canonicalize().map_err(|_| INVALID)?;
    let home = env::home_dir()
        .and_then(|p| p.canonicalize().ok())
        .ok_or(INVALID)?;
    if root == home || root.parent().is_none() || !root.is_dir() {
        return Err(INVALID);
    }
    let dir = root.join(".claude");
    match fs::create_dir(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            if !dir.symlink_metadata().map_err(|_| FAILED)?.is_dir() {
                return Err(INVALID);
            }
        }
        Err(_) => return Err(FAILED),
    }
    match File::create_new(dir.join("settings.json")) {
        Ok(mut file) => file.write_all(SETTINGS.as_bytes()).map_err(|_| FAILED),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            snippet()?;
            Err(".claude/settings.json already exists. Merge the printed hooks by hand.")
        }
        Err(_) => Err(FAILED),
    }
}
