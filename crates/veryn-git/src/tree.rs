//! The `HEAD` tree and its blobs, read from the object database.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout};

use veryn_core::snapshot::CapturedPath;

use crate::error::GitError;
use crate::git::{Git, LISTING_OUTPUT};
use crate::repo::ObjectId;

/// What a tree entry is, from its mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryKind {
    /// A regular file, executable or not (`100644`, `100755`).
    File,
    /// A symbolic link whose blob is the link text (`120000`).
    Symlink,
    /// A submodule commit (`160000`). It has no blob in this repository.
    Gitlink,
}

/// One non-directory entry of a tree, with its full path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TreeEntry {
    /// The raw path, `/`-separated, exactly as stored. Never used to touch the
    /// filesystem.
    pub(crate) path: Vec<u8>,
    pub(crate) kind: EntryKind,
    pub(crate) id: ObjectId,
    /// The blob's size in bytes; 0 for a gitlink.
    pub(crate) size: u64,
}

const LIST: &str = "ls-tree";

/// Every non-directory entry below `commit`'s tree, in git's order.
pub(crate) fn list(git: &Git, commit: &ObjectId) -> Result<Vec<TreeEntry>, GitError> {
    let listed = git.run(
        &["ls-tree", "-r", "-z", "-l", "--full-tree", commit.as_str()],
        LISTING_OUTPUT,
    )?;
    if listed.code != Some(0) {
        return Err(GitError::Command {
            operation: LIST,
            code: listed.code,
        });
    }
    parse(&listed.stdout)
}

/// Parses `ls-tree -r -z -l`: records `<mode> <type> <id> <size>\t<path>` ended by NUL.
pub(crate) fn parse(output: &[u8]) -> Result<Vec<TreeEntry>, GitError> {
    let malformed = || GitError::MalformedOutput { operation: LIST };
    let mut entries = Vec::new();
    for record in output.split(|&b| b == b'\0') {
        if record.is_empty() {
            continue;
        }
        let tab = record
            .iter()
            .position(|&b| b == b'\t')
            .ok_or_else(malformed)?;
        let (meta, path) = record.split_at(tab);
        let path = path.get(1..).ok_or_else(malformed)?;
        let mut fields = meta.split(|&b| b == b' ').filter(|field| !field.is_empty());
        let (Some(mode), Some(_type), Some(id), Some(size), None) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            return Err(malformed());
        };
        let kind = match mode {
            b"100644" | b"100755" => EntryKind::File,
            b"120000" => EntryKind::Symlink,
            b"160000" => EntryKind::Gitlink,
            _ => {
                return Err(GitError::UnsupportedTreeEntry {
                    path: CapturedPath::from_bytes(path),
                    mode: String::from_utf8_lossy(mode).into_owned(),
                });
            }
        };
        let id = ObjectId::from_hex(id).ok_or_else(malformed)?;
        // Git prints a placeholder instead of a size for a blob it cannot read.
        let size = match (kind, size) {
            (EntryKind::Gitlink, _) => 0,
            (_, size) => std::str::from_utf8(size)
                .ok()
                .and_then(|size| size.parse().ok())
                .ok_or_else(|| GitError::Object(id.clone()))?,
        };
        entries.push(TreeEntry {
            path: path.to_vec(),
            kind,
            id,
            size,
        });
    }
    Ok(entries)
}

/// Reads blobs through one `git cat-file --batch` process, one request at a time.
pub(crate) struct Blobs {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl Blobs {
    pub(crate) fn open(git: &Git) -> Result<Self, GitError> {
        let mut child = git.batch()?;
        let stdin = child.stdin.take();
        let stdout = child
            .stdout
            .take()
            .ok_or(GitError::GitUnavailable(std::io::ErrorKind::BrokenPipe))?;
        Ok(Self {
            child,
            stdin,
            stdout: BufReader::new(stdout),
        })
    }

    /// The bytes of blob `id`, which the tree lists with `size` bytes. Exactly `size`
    /// bytes are read, and only after git has confirmed the kind and the size, so a
    /// lying tree cannot make this read more than the caller's cap.
    pub(crate) fn read(&mut self, id: &ObjectId, size: u64) -> Result<Vec<u8>, GitError> {
        self.read_checked(id, size)
            .ok_or_else(|| GitError::Object(id.clone()))
    }

    fn read_checked(&mut self, id: &ObjectId, size: u64) -> Option<Vec<u8>> {
        let stdin = self.stdin.as_mut()?;
        stdin.write_all(format!("{id}\n").as_bytes()).ok()?;
        stdin.flush().ok()?;

        let expected = format!("{id} blob {size}\n");
        let mut header = Vec::with_capacity(expected.len());
        (&mut self.stdout)
            .take(expected.len() as u64)
            .read_until(b'\n', &mut header)
            .ok()?;
        if header != expected.as_bytes() {
            return None;
        }
        let mut bytes = Vec::with_capacity(usize::try_from(size).ok()?);
        (&mut self.stdout).take(size).read_to_end(&mut bytes).ok()?;
        let mut end = [0_u8; 1];
        self.stdout.read_exact(&mut end).ok()?;
        (bytes.len() as u64 == size && end == *b"\n").then_some(bytes)
    }
}

impl Drop for Blobs {
    fn drop(&mut self) {
        // After a failed read git may be blocked writing a blob nobody will read, so
        // closing its input is not enough to end it.
        self.stdin = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "587be6b4c3f93f93c489c0111bba5596147a26cb";

    fn record(mode: &str, kind: &str, size: &str, path: &[u8]) -> Vec<u8> {
        let mut record = format!("{mode} {kind} {ID} {size:>7}\t").into_bytes();
        record.extend_from_slice(path);
        record.push(0);
        record
    }

    #[test]
    fn records_parse_into_entries() {
        let mut output = record("100644", "blob", "2", b"d/a.ts");
        output.extend(record("100755", "blob", "30", b"run me.sh"));
        output.extend(record("120000", "blob", "4", b"d/l\tink"));
        output.extend(record("160000", "commit", "-", b"sub"));
        output.extend(record("100644", "blob", "0", b"\xff\n.py"));
        let entries = parse(&output).unwrap();
        let seen: Vec<_> = entries
            .iter()
            .map(|entry| (entry.path.as_slice(), entry.kind, entry.size))
            .collect();
        assert_eq!(
            seen,
            [
                (&b"d/a.ts"[..], EntryKind::File, 2),
                (b"run me.sh", EntryKind::File, 30),
                (b"d/l\tink", EntryKind::Symlink, 4),
                (b"sub", EntryKind::Gitlink, 0),
                (b"\xff\n.py", EntryKind::File, 0),
            ]
        );
        assert!(entries.iter().all(|entry| entry.id.as_str() == ID));
        assert_eq!(parse(b"").unwrap(), []);
    }

    #[test]
    fn unexpected_records_are_errors() {
        let malformed = Err(GitError::MalformedOutput { operation: LIST });
        for output in [
            &b"no tab here\0"[..],
            b"100644 blob\tpath\0",
            b"100644 blob 587be6b 2\tpath\0",
            &record("100644", "blob", "2 extra", b"a"),
        ] {
            assert_eq!(parse(output), malformed, "{:?}", output.escape_ascii());
        }
        let unreadable = Err(GitError::Object(ObjectId::from_hex(ID.as_bytes()).unwrap()));
        for size in ["-", "BAD", "-1", "99999999999999999999999"] {
            assert_eq!(
                parse(&record("100644", "blob", size, b"a")),
                unreadable,
                "{size}"
            );
        }
        assert_eq!(
            parse(&record("040000", "tree", "-", b"dir")),
            Err(GitError::UnsupportedTreeEntry {
                path: CapturedPath::from_bytes(b"dir"),
                mode: "040000".to_owned(),
            })
        );
    }
}
