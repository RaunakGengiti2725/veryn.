//! Does a working file still hold what Git recorded, although its bytes differ?
//! A checkout changes line ends, keywords and encodings. It leaves out the files
//! of a sparse checkout, and it can leave a submodule empty. Git calls all of
//! that clean, so none of it may pass for an edit.
//!
//! Every path is one of three things. It is the same if that is proven, and then
//! it takes the recorded object. It is edited if that is certain. Otherwise it is
//! open: the bytes on disk stay, the commits of the branch are still compared,
//! and the result is never clean.
use super::{Batch, File, Files, Filters, Listing, Object, check_attr, feed, git, path, unread};
use std::{
    cell::LazyCell,
    collections::BTreeSet,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

/// The side that the working files are compared with.
pub(super) struct Base<'a> {
    pub files: &'a Files,
    /// The entries of HEAD, if that is this side.
    pub head: Option<Listing>,
}

/// Gives every tracked path that is proven the same its recorded object, and
/// returns the open paths.
pub(super) fn settle(
    root: &Path,
    filters: &Filters,
    batch: &mut Batch,
    index: &Listing,
    base: Base<'_>,
    files: &mut Files,
) -> super::Result<BTreeSet<PathBuf>> {
    let recorded = batch.objects(index)?;
    let mut open = BTreeSet::new();
    let mut pending = Vec::new();
    for (name, object) in index {
        let known = &recorded[name];
        let value = match files.get(name) {
            Some(file) if file == known => continue,
            // Staged in another form, but the disk still holds the bytes of the
            // other side. Nothing has changed there.
            Some(file) if base.files.get(name) == Some(file) => continue,
            // The index says what belongs there, also after a staged change.
            None if object.sparse() => known.clone(),
            None => continue,
            Some(File::Unreadable(_)) if object.submodule() => match checked_out(root, name) {
                Submodule::Empty => known.clone(),
                Submodule::At(id) => unread("submodule", &id),
                Submodule::Replaced => continue,
                Submodule::Unknown => {
                    open.insert(name.clone());
                    File::Guarded("submodule", None)
                }
            },
            Some(File::Bytes(_) | File::Guarded(..)) if regular(object) => {
                pending.push(name);
                continue;
            }
            // Something is there, but it cannot be opened.
            Some(File::Unreadable(_)) if closed(&root.join(name), object) => {
                open.insert(name.clone());
                continue;
            }
            Some(_) => continue,
        };
        files.insert(name.clone(), value);
    }
    if pending.is_empty() {
        return Ok(open);
    }

    let Ok(conversions) = Conversions::read(root, filters, &pending) else {
        open.extend(pending.into_iter().cloned());
        return Ok(open);
    };
    // Asked at most once, and only if some path needs the answer.
    let stale = LazyCell::new(|| stale(root, filters));
    // Git looked at the file and found it as recorded, or it found another one.
    // Both are false if Git could not answer.
    let silent = |name: &PathBuf| {
        !index[name].unwatched() && stale.as_ref().is_some_and(|names| !names.contains(name))
    };
    let named = |name: &PathBuf| {
        index[name].unwatched() || stale.as_ref().is_some_and(|names| names.contains(name))
    };
    // Without a readable HEAD no other object than that of the index is known.
    let head = LazyCell::new(|| {
        base.head.unwrap_or_else(|| {
            let rows = super::read(root, &["ls-tree", "-rz", "HEAD"]);
            rows.and_then(|rows| super::listing(&rows, false))
                .unwrap_or_default()
        })
    });
    let mut hashed = Vec::new();
    for name in pending {
        let large = matches!(files[name], File::Guarded(..));
        let readable = matches!(recorded[name], File::Bytes(_));
        if conversions.program.contains(name) {
            // Only the index knows what the program made of the file.
            if silent(name) && (large || readable) {
                files.insert(name.clone(), recorded[name].clone());
            } else {
                open.insert(name.clone());
            }
        } else if large && !readable && silent(name) {
            // Nobody reads this content, on neither side.
            files.insert(name.clone(), recorded[name].clone());
        } else if !large || fs::File::open(root.join(name)).is_ok() {
            hashed.push(name);
        } else {
            open.insert(name.clone());
        }
    }
    let Some(ids) = hashes(root, filters, &hashed) else {
        open.extend(hashed.into_iter().cloned());
        return Ok(open);
    };
    for (name, id) in hashed.into_iter().zip(ids) {
        let (disk, known) = (&files[name], &recorded[name]);
        let same = id == index[name].id;
        // Staged, and then taken back on disk. A link in HEAD can have the hash
        // of a file that only holds its target.
        let head = match head.get(name) {
            Some(object) if !same && regular(object) => Some((&object.id, batch.object(object)?)),
            _ => None,
        };
        let alike = same_text(disk, known);
        let object = match &head {
            _ if same => Some(known),
            Some((recorded, file)) if **recorded == id => Some(file),
            // An object can hold what Git would not store today, such as mixed
            // line ends. Then the hash differs right after a checkout.
            _ if conversions.lasting(name, known, alike)
                && checkout_writes(root, filters, name, &index[name].id, disk) =>
            {
                Some(known)
            }
            _ => None,
        };
        let equal = |object: &File| {
            if std::ptr::eq(object, known) {
                alike
            } else {
                same_text(disk, object)
            }
        };
        let verdict = match object {
            Some(object) if equal(object) => Verdict::Same,
            // Nobody reads this content, on neither side.
            Some(File::Guarded(..) | File::Unreadable(_)) if !matches!(disk, File::Bytes(_)) => {
                Verdict::Same
            }
            Some(File::Bytes(_)) if conversions.foreign(name, disk) => Verdict::Same,
            // The conversion hides a part of what is on disk.
            Some(_) => Verdict::Open,
            None if alike || head.as_ref().is_some_and(|(_, file)| same_text(disk, file)) => {
                Verdict::Open
            }
            None if named(name) => Verdict::Edited,
            // The content differs, but Git names no difference.
            None => Verdict::Open,
        };
        match verdict {
            Verdict::Same => {
                let object = object.unwrap_or(known).clone();
                files.insert(name.clone(), object);
            }
            Verdict::Edited => {
                if let Some(File::Guarded(reason, digest)) = files.get_mut(name) {
                    *digest = match unread(reason, &id) {
                        File::Guarded(_, digest) => digest,
                        _ => None,
                    };
                }
            }
            Verdict::Open => {
                open.insert(name.clone());
            }
        }
    }
    Ok(open)
}

enum Verdict {
    Same,
    Edited,
    Open,
}

fn regular(object: &Object) -> bool {
    object.mode.starts_with("100")
}

/// A file without permission to read it, or a folder without permission to look
/// into it. Another kind of file in this place is an edit.
fn closed(path: &Path, object: &Object) -> bool {
    match path.symlink_metadata() {
        Ok(data) => data.is_file() && regular(object),
        Err(error) => error.kind() == io::ErrorKind::PermissionDenied,
    }
}

enum Submodule {
    Empty,
    At(String),
    /// Its folder, or one above it, is no folder of this project any more.
    Replaced,
    Unknown,
}

/// Which commit is checked out in a submodule? Only its own `.git` may answer.
/// Without one Git would look further up and name the commit of the project.
fn checked_out(root: &Path, name: &Path) -> Submodule {
    let mut folder = root.to_owned();
    for part in name {
        folder.push(part);
        match folder.symlink_metadata() {
            Ok(data) if data.is_dir() => {}
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                return Submodule::Unknown;
            }
            _ => return Submodule::Replaced,
        }
    }
    let own = folder.join(".git");
    match own.symlink_metadata() {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let empty = fs::read_dir(&folder).is_ok_and(|mut entries| entries.next().is_none());
            return if empty {
                Submodule::Empty
            } else {
                Submodule::Unknown
            };
        }
        Err(_) => return Submodule::Unknown,
    }
    let mut command = git(root);
    // A hook or an alias of the project sets these for the project itself.
    for variable in [
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_COMMON_DIR",
        "GIT_CONFIG",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_PARAMETERS",
        "GIT_DIR",
        "GIT_GRAFT_FILE",
        "GIT_IMPLICIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_INTERNAL_SUPER_PREFIX",
        "GIT_OBJECT_DIRECTORY",
        "GIT_PREFIX",
        "GIT_REPLACE_REF_BASE",
        "GIT_SHALLOW_FILE",
        "GIT_WORK_TREE",
    ] {
        command.env_remove(variable);
    }
    let mut option = OsString::from("--git-dir=");
    option.push(&own);
    let id = command
        .arg(option)
        .args(["rev-parse", "--verify", "HEAD"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|id| id.trim_end().to_owned());
    match id {
        Some(id) if is_id(&id) => Submodule::At(id),
        _ => Submodule::Unknown,
    }
}

fn is_id(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// What the attributes of a path let Git do with its content.
#[derive(Default)]
struct Conversions {
    /// A filter with a program, which never runs here.
    program: BTreeSet<PathBuf>,
    encoded: BTreeSet<PathBuf>,
    /// Git drops the text inside a keyword.
    ident: BTreeSet<PathBuf>,
}

impl Conversions {
    fn read(root: &Path, filters: &Filters, names: &[&PathBuf]) -> super::Result<Self> {
        let mut found = Self::default();
        let keys = ["filter", "working-tree-encoding", "ident"];
        for (name, key, value) in check_attr(root, names.iter().copied(), &keys, false)? {
            let paths = match key.as_slice() {
                b"filter" if filters.programs.contains(&value) => &mut found.program,
                b"working-tree-encoding" => &mut found.encoded,
                b"ident" if value != b"unset" => &mut found.ident,
                _ => continue,
            };
            paths.insert(name);
        }
        Ok(found)
    }

    /// Can a checkout of this object have another hash than the object? Asking
    /// Git takes a process for each file, so it is asked for no other file.
    fn lasting(&self, name: &Path, object: &File, alike: bool) -> bool {
        let holds = |text: &[u8]| matches!(object, File::Bytes(bytes) if bytes.windows(text.len()).any(|part| part == text));
        self.encoded.contains(name)
            || self.ident.contains(name) && holds(b"$Id:")
            || alike && holds(b"\r\n")
    }

    /// An encoding that nothing here reads as source, and Git shows all of it.
    fn foreign(&self, name: &Path, disk: &File) -> bool {
        self.encoded.contains(name)
            && !self.ident.contains(name)
            && matches!(disk, File::Bytes(bytes)
                if bytes.iter().take(8192).any(|&b| b == 0) || std::str::from_utf8(bytes).is_err())
    }
}

/// Is there no other difference than what a checkout adds? The hash alone is no
/// answer: Git drops all text inside a keyword before it computes the hash.
fn same_text(disk: &File, object: &File) -> bool {
    let (File::Bytes(disk), File::Bytes(object)) = (disk, object) else {
        return false;
    };
    let disk = plain(disk, written_id);
    disk == plain(object, written_id) || disk == plain(object, word)
}

/// The text in a keyword after a checkout.
fn written_id(text: &[u8]) -> bool {
    let id = text
        .strip_prefix(b" ")
        .and_then(|text| text.strip_suffix(b" "));
    id.is_some_and(|id| std::str::from_utf8(id).is_ok_and(is_id))
}

/// An object can hold an old id or a version, and a checkout replaces it. Such
/// a text can neither end a comment nor call anything.
fn word(text: &[u8]) -> bool {
    text.iter()
        .all(|&b| b.is_ascii_alphanumeric() || b" ._-".contains(&b))
}

/// The text without CR before LF, and without the object id in a keyword.
/// Anything else that stands in a keyword stays.
fn plain(bytes: &[u8], id: fn(&[u8]) -> bool) -> Vec<u8> {
    let keyword = |rest: &[u8]| {
        let text = rest.strip_prefix(b"$Id:")?;
        let end = text.iter().take(80).position(|&b| b == b'$')?;
        id(&text[..end]).then_some(b"$Id:$".len() + end)
    };
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        if byte == b'$'
            && let Some(length) = keyword(&bytes[at..])
        {
            out.extend(b"$Id$");
            at += length;
            continue;
        }
        if byte == b'\n' {
            while out.last() == Some(&b'\r') {
                out.pop();
            }
        }
        out.push(byte);
        at += 1;
    }
    out
}

/// A line for `git hash-object --stdin-paths`. A bare name would lose a last CR
/// or its quotes, and then Git reads another file.
fn quoted(name: &Path) -> Vec<u8> {
    let mut line = vec![b'"'];
    for &byte in name.as_os_str().as_encoded_bytes() {
        if byte.is_ascii_alphanumeric() || b"._-/".contains(&byte) {
            line.push(byte);
        } else {
            line.extend(format!("\\{byte:03o}").bytes());
        }
    }
    line.extend(b"\"\n");
    line
}

/// The object id of each working file after the conversions of Git, without a
/// filter program. None unless there is one id for each name.
fn hashes(root: &Path, filters: &Filters, names: &[&PathBuf]) -> Option<Vec<String>> {
    if names.is_empty() {
        return Some(vec![]);
    }
    let mut command = filters.git(root);
    let list = names.iter().map(|name| quoted(name));
    let out = feed(command.args(["hash-object", "--stdin-paths"]), list).ok()?;
    let ids: Vec<_> = std::str::from_utf8(&out)
        .ok()?
        .lines()
        .map(str::to_owned)
        .collect();
    (ids.len() == names.len() && ids.iter().all(|id| is_id(id))).then_some(ids)
}

/// Paths that differ from the index as far as Git can tell without a filter. It
/// reads a file only if the index is as young as the file. The option keeps Git
/// from looking for edits inside a submodule, where other filters could run.
fn stale(root: &Path, filters: &Filters) -> Option<BTreeSet<PathBuf>> {
    let out = filters
        .git(root)
        .args([
            "diff-files",
            "--name-only",
            "-z",
            "--ignore-submodules=dirty",
        ])
        .output()
        .ok()
        .filter(|out| out.status.success())?;
    out.stdout
        .split(|&b| b == 0)
        .filter(|name| !name.is_empty())
        .map(|name| path(name).ok())
        .collect()
}

/// Are these exactly the bytes that a checkout of the object writes?
fn checkout_writes(root: &Path, filters: &Filters, name: &Path, id: &str, disk: &File) -> bool {
    let File::Bytes(disk) = disk else {
        return false;
    };
    let mut option = OsString::from("--path=");
    option.push(name);
    filters
        .git(root)
        .args(["cat-file", "--filters"])
        .arg(option)
        .arg(id)
        .output()
        .is_ok_and(|out| out.status.success() && out.stdout == **disk)
}
