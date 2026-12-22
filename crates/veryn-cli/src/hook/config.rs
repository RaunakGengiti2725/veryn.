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
    let (path, settings) = target(provider);
    let result = if print {
        snippet(settings).map_err(String::from)
    } else {
        install(dir.unwrap_or(Path::new(".")), path, settings, None).map(|_| ())
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            crate::summary::print_error(reason);
            ExitCode::FAILURE
        }
    }
}

fn target(provider: Provider) -> (&'static str, &'static str) {
    match provider {
        Provider::Cursor => (".cursor/hooks.json", CURSOR),
        Provider::Codex => (".codex/hooks.json", CODEX),
        Provider::OpenCode => (".opencode/plugins/veryn.js", OPENCODE),
        Provider::Claude => (".claude/settings.json", SETTINGS),
    }
}

fn snippet(settings: &str) -> Result<(), &'static str> {
    io::stdout()
        .lock()
        .write_all(settings.as_bytes())
        .map_err(|_| "could not print settings")
}

fn install(
    project: &Path,
    path: &str,
    settings: &str,
    setup_tool: Option<&str>,
) -> Result<&'static str, String> {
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
    match File::create_new(&target) {
        Ok(mut file) => file
            .write_all(settings.as_bytes())
            .map(|_| "set up")
            .map_err(|_| FAILED.into()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            if let Some(tool) = setup_tool {
                if target.symlink_metadata().is_ok_and(|m| m.is_file())
                    && fs::read_to_string(&target).is_ok_and(|s| s == settings)
                {
                    return Ok("already set up");
                }
                return Err(format!(
                    "existing settings left unchanged. To see what to merge, run veryn hooks init {tool} --print"
                ));
            }
            snippet(settings)?;
            Err(format!(
                "{path} already exists. Merge the printed hooks by hand."
            ))
        }
        Err(_) => Err(FAILED.into()),
    }
}

/// Only project files opt an editor in. An installed executable or a home
/// directory entry says nothing about which tools this project uses.
pub(crate) fn setup() -> ExitCode {
    let root = Path::new(".");
    let mut lines = Vec::new();
    let mut failed = false;
    let mut installed = false;
    for (provider, name, directory, markers) in [
        (
            Provider::Claude,
            "Claude Code",
            ".claude",
            &["CLAUDE.md"][..],
        ),
        (Provider::Cursor, "Cursor", ".cursor", &[".cursorrules"][..]),
        (Provider::Codex, "Codex", ".codex", &["AGENTS.md"][..]),
        (
            Provider::OpenCode,
            "OpenCode",
            ".opencode",
            &["opencode.json", "opencode.jsonc"][..],
        ),
    ] {
        let present = root
            .join(directory)
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir())
            || markers
                .iter()
                .any(|p| root.join(p).symlink_metadata().is_ok_and(|m| m.is_file()));
        if !present {
            continue;
        }
        let (path, settings) = target(provider);
        match install(
            root,
            path,
            settings,
            Some(directory.trim_start_matches('.')),
        ) {
            Ok(action) => {
                installed = true;
                lines.push(format!("{name}  {action}  {path}"));
            }
            Err(error) => {
                failed = true;
                lines.push(format!("{name}  {error}  {path}"));
            }
        }
    }
    if lines.is_empty() {
        crate::summary::print_error("no supported editor found in this project");
        return ExitCode::FAILURE;
    }
    if installed {
        if on_path() {
            lines.push("The hooks run only if your editor finds veryn on its PATH.".into());
        } else {
            let mut warning = String::from(
                "! the hooks cannot run yet: your editor must find veryn on its PATH, and it is not there now",
            );
            if let Ok(program) = env::current_exe()
                && let Some(dir) = program.parent()
            {
                warning.push_str("  ");
                warning.push_str(&crate::summary::error_path(dir));
            }
            lines.push(warning);
        }
    }
    let printed = crate::print_info(&lines.join("\n"));
    if failed { ExitCode::FAILURE } else { printed }
}

// The templates use a portable command name. Never start a candidate from
// PATH just to find out whether an editor might be able to use it.
fn on_path() -> bool {
    let Some(paths) = env::var_os("PATH") else {
        return false;
    };
    env::split_paths(&paths)
        .filter(|dir| dir.is_absolute())
        .any(|dir| {
            let file = dir.join(if cfg!(windows) { "veryn.exe" } else { "veryn" });
            let Ok(meta) = file.metadata() else {
                return false;
            };
            if !meta.is_file() {
                return false;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                meta.permissions().mode() & 0o111 != 0
            }
            #[cfg(not(unix))]
            true
        })
}
