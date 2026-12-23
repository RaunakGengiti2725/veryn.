use super::super::git;
use serde_json::Value;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
};

const MISSING: &str = "no saved map here. Run veryn first.";

// Let Git resolve linked worktrees. Inspect each component before writing
// so a pre-existing link cannot redirect a map outside the Git directory.
fn location() -> Option<PathBuf> {
    let raw = git::read(
        Path::new("."),
        &["rev-parse", "--git-path", "veryn/map.html"],
    )
    .ok()?;
    let path = PathBuf::from(std::str::from_utf8(&raw).ok()?.strip_suffix('\n')?);
    path.ends_with("veryn/map.html").then_some(path)
}

fn regular(path: &Path, create: bool) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut dir = PathBuf::new();
    for component in parent.components() {
        dir.push(component);
        if create && dir == parent {
            break;
        }
        if !dir.symlink_metadata()?.is_dir() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
    }
    if create {
        match fs::create_dir(parent) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e),
        }
        if !parent.symlink_metadata()?.is_dir() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
    }
    match path.symlink_metadata() {
        Ok(m) if m.is_file() => Ok(()),
        Err(e) if create && e.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(io::ErrorKind::InvalidInput.into()),
    }
}

fn publish(path: &Path, html: &str) -> io::Result<()> {
    regular(path, true)?;
    let tmp = path.with_file_name(format!("map-{}.tmp", std::process::id()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    let write = file.write_all(html.as_bytes());
    drop(file);
    let result = write.and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub(super) fn save(doc: &Value, bytes: &[u8]) -> Option<String> {
    if doc["receipt"]
        .as_str()
        .is_some_and(|s| s.contains("no git, comparing folders"))
    {
        return None;
    }
    if let Some(path) = location()
        && let Ok(html) = veryn_render::map::simple(bytes)
        && publish(&path, &html).is_ok()
    {
        let name = crate::summary::error_path(&path);
        Some(format!("map  {name}   (veryn open)"))
    } else {
        Some("map could not be written".into())
    }
}

pub(super) fn open() -> Result<(), &'static str> {
    let path = location().ok_or(MISSING)?;
    regular(&path, false).map_err(|_| MISSING)?;
    let path = std::path::absolute(path).map_err(|_| MISSING)?;
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(windows)]
    let mut command = {
        let mut c = Command::new("rundll32.exe");
        c.arg("url.dll,FileProtocolHandler");
        c
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    let mut command = Command::new("xdg-open");
    if command.arg(path).output().is_ok_and(|o| o.status.success()) {
        Ok(())
    } else {
        Err("could not open the saved map")
    }
}
