//! Skip before both the import graph and the policy and boundary analyses.
use super::git::{File, Files};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use veryn_core::{id::ContentDigest, snapshot::CapturedPath};

pub(super) const MAX_BYTES: usize = 1_048_576;
pub(super) type Attributes = BTreeMap<PathBuf, &'static str>;

fn reason(path: &Path, bytes: &[u8], attrs: &Attributes) -> Option<&'static str> {
    if let Some(reason) = attrs.get(path) {
        return Some(reason);
    }
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    if path.parent()?.iter().any(|part| {
        matches!(
            part.to_str(),
            Some("node_modules" | "vendor" | "dist" | "build" | ".next" | "target" | "__pycache__")
        )
    }) {
        return Some("excluded_dir");
    }
    if name.ends_with(".lock")
        || matches!(
            name.as_str(),
            "package-lock.json"
                | "npm-shrinkwrap.json"
                | "pnpm-lock.yaml"
                | "bun.lockb"
                | "go.sum"
                | "composer.lock"
                | "deno.lock"
                | "packages.lock.json"
        )
    {
        return Some("lockfile");
    }
    if name.ends_with("_pb2.py") || name.ends_with(".pb.go") || name.contains(".generated.") {
        return Some("generated");
    }
    if bytes.len() > MAX_BYTES {
        return Some("too_large");
    }
    if bytes[..bytes.len().min(8192)].contains(&0) {
        return Some("binary");
    }
    if name.contains(".min.")
        || (bytes.len() > 300
            && std::str::from_utf8(bytes).is_ok_and(|s| {
                let (chars, lines) = s.lines().fold((0, 0), |(chars, lines), line| {
                    (chars + line.chars().count(), lines + 1)
                });
                chars > 300 * lines
            }))
    {
        return Some("minified");
    }
    None
}

pub(super) fn apply(files: &mut Files, side: &str, attrs: &Attributes, log: &mut Vec<Value>) {
    for (path, file) in files {
        let why = match file {
            File::Bytes(bytes) => {
                let Some(why) = reason(path, bytes, attrs) else {
                    continue;
                };
                *file = File::Guarded(why, Some(ContentDigest::of_bytes(bytes)));
                why
            }
            File::Link(_) => "symlink",
            File::Unreadable(_) => "not_read",
            File::Guarded(why, _) => *why,
        };
        let name = CapturedPath::from_bytes(path.as_os_str().as_encoded_bytes());
        log.push(json!({"side":side,"path":name.as_str(),"reason":why}));
    }
}
