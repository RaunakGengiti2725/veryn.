use super::{
    Delivery, INVALID, Response, UNAVAILABLE, Updates, analyze, checked_root, relative_path,
};
use serde_json::Value;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::{
    fs::{self, DirBuilder, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    process,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use veryn_core::id::{ContentDigest, RepoPath};

const NEED_GIT: &str = "cursor hook state needs a .git directory";
const STATE: &str = "could not access cursor hook state";
const TTL: Duration = Duration::from_secs(24 * 60 * 60);

fn input(data: &Value) -> Result<(&[Value], String), &'static str> {
    let roots = data["workspace_roots"]
        .as_array()
        .filter(|r| !r.is_empty())
        .ok_or(INVALID)?;
    let id = data["conversation_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(INVALID)?;
    let digest = ContentDigest::of_bytes(id.as_bytes());
    let prefix = format!(
        "{:016x}-",
        u64::from_be_bytes(digest.as_bytes()[..8].try_into().unwrap())
    );
    Ok((roots, prefix))
}

fn directory(root: &Path, create: bool) -> Result<Option<PathBuf>, &'static str> {
    let mut dir = root.join(".git");
    if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(NEED_GIT);
    }
    for part in ["veryn", "hooks", "cursor"] {
        dir.push(part);
        if create {
            let mut builder = DirBuilder::new();
            #[cfg(unix)]
            builder.mode(0o700);
            if let Err(e) = builder.create(&dir)
                && e.kind() != io::ErrorKind::AlreadyExists
            {
                return Err(STATE);
            }
        }
        match dir.symlink_metadata() {
            Ok(m) if m.is_dir() => {}
            Err(e) if !create && e.kind() == io::ErrorKind::NotFound => return Ok(None),
            _ => return Err(STATE),
        }
    }
    Ok(Some(dir))
}

pub(super) fn record(data: &Value) -> Response {
    let (roots, prefix) = input(data)?;
    let file = Path::new(data["file_path"].as_str().ok_or(INVALID)?);
    let mut selected = None;
    for root in roots {
        let root = Path::new(root.as_str().ok_or(INVALID)?);
        if !root.is_absolute() {
            return Err(INVALID);
        }
        if file.starts_with(root) && selected.replace(root).is_some() {
            return Err(INVALID);
        }
    }
    let root = selected.ok_or(INVALID)?;
    let canonical = checked_root(root).ok_or(INVALID)?;
    let path = relative_path(root, &canonical, file).ok_or(INVALID)?;
    if path.as_str().chars().any(char::is_control) {
        return Err(INVALID);
    }
    let dir = directory(&canonical, true)?.ok_or(STATE)?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| STATE)?
        .as_nanos();
    let name = format!("{prefix}{nanos}-{}.path", process::id());
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut record = options.open(dir.join(name)).map_err(|_| STATE)?;
    record
        .write_all(format!("{path}\n").as_bytes())
        .map_err(|_| STATE)?;
    Ok(None)
}

fn records(root: &Path, prefix: &str) -> Result<Vec<(u128, PathBuf)>, &'static str> {
    let mut records = Vec::new();
    let Some(dir) = directory(root, false)? else {
        return Ok(records);
    };
    for entry in fs::read_dir(dir).map_err(|_| STATE)? {
        let entry = entry.map_err(|_| STATE)?;
        let name = entry.file_name();
        let Some((time, pid)) = name
            .to_str()
            .and_then(|s| s.strip_prefix(prefix))
            .and_then(|s| s.strip_suffix(".path"))
            .and_then(|s| s.split_once('-'))
        else {
            continue;
        };
        let (Ok(time), Ok(_)) = (time.parse::<u128>(), pid.parse::<u32>()) else {
            continue;
        };
        // DirEntry::metadata does not follow a record symlink.
        let meta = entry.metadata().map_err(|_| STATE)?;
        if !meta.is_file() || meta.len() > 1024 * 1024 {
            return Err(STATE);
        }
        if !meta
            .modified()
            .map_err(|_| STATE)?
            .elapsed()
            .is_ok_and(|age| age > TTL)
        {
            records.push((time, entry.path()));
        }
    }
    records.sort_unstable();
    Ok(records)
}

pub(super) fn deliver(data: &Value, warnings: &mut Vec<&'static str>, tx: &Updates) -> Response {
    let (roots, prefix) = input(data)?;
    // Keep workspace order for equal timestamps. Never consume another root's queue.
    let selected = roots
        .iter()
        .filter_map(|value| {
            let Some(root) = value.as_str().map(Path::new).and_then(checked_root) else {
                warnings.push(INVALID);
                return None;
            };
            match records(&root, &prefix) {
                Ok(files) => Some((files.first()?.0, root, files)),
                Err(reason) => {
                    warnings.push(reason);
                    None
                }
            }
        })
        .min_by_key(|(time, _, _)| *time);
    let Some((_, root, files)) = selected else {
        return Ok(None);
    };
    let mut paths = Vec::new();
    for (_, file) in files.into_iter().take(64) {
        let text = fs::read_to_string(&file).map_err(|_| STATE)?;
        if fs::remove_file(&file).is_err() {
            warnings.push("could not remove cursor hook record");
        }
        let path = text
            .strip_suffix('\n')
            .filter(|s| !s.chars().any(char::is_control))
            .and_then(|s| RepoPath::new(s).ok())
            .ok_or(INVALID)?;
        if let Some(path) = relative_path(&root, &root, &root.join(path.as_str())) {
            paths.push(path);
        } else {
            warnings.push(UNAVAILABLE);
        }
    }
    analyze(&root, paths, Delivery::CursorWrite, tx)
}
