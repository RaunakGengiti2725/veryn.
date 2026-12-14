//! The on-disk store: one file per record, written atomically, verified on every read.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use veryn_core::id::ContentDigest;

use super::envelope::{AnalyzerVersion, InvalidReason, decode, encode, header_len};

/// Largest payload a store accepts unless told otherwise. A record file larger than
/// this plus its header is refused without being read.
pub const DEFAULT_MAX_PAYLOAD_BYTES: u64 = 64 * 1024 * 1024;

/// Name of the lock file directly under the store root.
const LOCK_FILE: &str = "LOCK";

/// Name of the directory, directly under the store root, that holds in-flight temp
/// files. It is on the same file system as the shards, so moving a finished temp file
/// to its record path is one atomic rename. No shard has this name: shards are two hex
/// digits.
const TEMP_DIR: &str = "tmp";

/// How many temp names a writer tries before giving up. Each name is new, so a
/// collision needs debris from a crashed process whose id was reused.
const TEMP_NAME_ATTEMPTS: u32 = 1000;

/// How many times a write starts over when its temp file is deleted under it.
const PUT_ATTEMPTS: u32 = 8;

/// How many times opening starts over when the lock file is replaced under it.
const LOCK_ATTEMPTS: u32 = 8;

/// Makes temp names unique among the threads of this process.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// What a lookup found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    /// A record for the key whose envelope and payload digest verified. The payload.
    Hit(Vec<u8>),
    /// There is no record for the key.
    Miss,
    /// Something is at the key's path but cannot be proven to be its record. The caller
    /// must recompute and [`Store::put`]; nothing from the file is returned.
    Invalid(InvalidReason),
}

/// Why the store could not be opened or a record could not be written. Reads never
/// produce this: a read problem is [`Lookup::Invalid`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    /// The root could not be inspected, created, or resolved.
    #[error("store root cannot be created or resolved: {0}")]
    Root(io::ErrorKind),
    /// The root exists and is not a directory.
    #[error("store root is not a directory")]
    RootNotDirectory,
    /// The lock file path is a symlink, a directory, or a special file.
    #[error("store lock file is not a regular file")]
    LockNotRegularFile,
    /// The lock file could not be opened or locked.
    #[error("store lock cannot be taken: {0}")]
    Lock(io::ErrorKind),
    /// The lock file was deleted or replaced every time it was opened. Something is
    /// removing it, which the store does not allow.
    #[error("store lock file keeps being replaced")]
    LockReplaced,
    /// The temp directory path is a symlink or a file.
    #[error("store temp directory is not a real directory")]
    TempDirNotDirectory,
    /// The temp directory could not be created or inspected.
    #[error("cannot create store temp directory: {0}")]
    CreateTempDir(io::ErrorKind),
    /// The payload is larger than the store's limit, so it could never be read back.
    #[error("payload is {len} bytes; the store's limit is {max}")]
    PayloadTooLarge {
        /// The payload length.
        len: u64,
        /// The store's limit.
        max: u64,
    },
    /// The record's shard path is a symlink or a file. The store does not write
    /// through it.
    #[error("record shard path is not a real directory")]
    ShardNotDirectory,
    /// The shard directory could not be created.
    #[error("cannot create record shard directory: {0}")]
    CreateShard(io::ErrorKind),
    /// The temp file could not be created or locked. `AlreadyExists` means every name
    /// tried was taken.
    #[error("cannot create temp file: {0}")]
    CreateTemp(io::ErrorKind),
    /// The temp file was deleted or replaced before it could be moved into place, on
    /// every attempt. One loss is normal: another opener's cleanup can delete a temp
    /// file in the instant between its creation and its lock. Losing every attempt
    /// means something that ignores the lock is deleting files in the temp directory.
    #[error("temp file was removed before the record could be moved into place")]
    TempRemoved,
    /// The record bytes could not be written or flushed to disk. Producing this needs
    /// a failing disk, so no test does; the path is covered by review only.
    #[error("cannot write record: {0}")]
    Write(io::ErrorKind),
    /// The temp file could not be renamed over the record path.
    #[error("cannot move record into place: {0}")]
    Rename(io::ErrorKind),
    /// A directory could not be flushed to disk after its entry changed. Like
    /// [`StoreError::Write`], covered by review only.
    #[error("cannot flush directory: {0}")]
    SyncDir(io::ErrorKind),
}

/// An open record store. Holds the store's shared lock until dropped.
///
/// `&Store` can be shared between threads: every operation is independent.
#[derive(Debug)]
pub struct Store {
    /// Canonical root directory.
    root: PathBuf,
    /// Keeps the shared lock; closing the file releases it.
    _lock: File,
    analyzer_version: AnalyzerVersion,
    max_payload_bytes: u64,
}

impl Store {
    /// Opens the store at `root`, creating the directory if needed, for a build with
    /// this analyzer version.
    ///
    /// Everything the store creates is private to its owner: directories with mode
    /// `0700` and files with mode `0600` on Unix. An existing root keeps its mode.
    ///
    /// Takes the store lock shared and keeps it, then removes temp files left by
    /// writers that are no longer running. Blocks only while something holds the store
    /// lock exclusively, which nothing in this module does.
    pub fn open(root: &Path, analyzer_version: AnalyzerVersion) -> Result<Self, StoreError> {
        let root_error = |error: io::Error| StoreError::Root(error.kind());
        match fs::metadata(root) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => return Err(StoreError::RootNotDirectory),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                private_dir_builder()
                    .recursive(true)
                    .create(root)
                    .map_err(root_error)?;
            }
            Err(error) => return Err(root_error(error)),
        }
        let root = root.canonicalize().map_err(root_error)?;
        let lock = open_lock(&root)?;
        let temp_dir = ensure_temp_dir(&root)?;
        remove_stale_temp_files(&temp_dir);
        Ok(Self {
            root,
            _lock: lock,
            analyzer_version,
            max_payload_bytes: DEFAULT_MAX_PAYLOAD_BYTES,
        })
    }

    /// The same store with a different payload size limit.
    #[must_use]
    pub fn with_max_payload_bytes(mut self, max_payload_bytes: u64) -> Self {
        self.max_payload_bytes = max_payload_bytes;
        self
    }

    /// Where the record for `key` lives: `<root>/<first 2 hex>/<all 64 hex>`.
    ///
    /// Both components are built here from the key's bytes, as lowercase hex, so no key
    /// can name a path outside the root.
    pub fn record_path(&self, key: &ContentDigest) -> PathBuf {
        let name = hex(key.as_bytes());
        let mut path = self.root.join(&name[..2]);
        path.push(name);
        path
    }

    /// Looks up `key`. Never returns bytes that did not verify, and never fails:
    /// anything short of a verified record or a clean absence is [`Lookup::Invalid`].
    pub fn get(&self, key: &ContentDigest) -> Lookup {
        match self.read(key) {
            Ok(Some(payload)) => Lookup::Hit(payload),
            Ok(None) => Lookup::Miss,
            Err(reason) => Lookup::Invalid(reason),
        }
    }

    fn read(&self, key: &ContentDigest) -> Result<Option<Vec<u8>>, InvalidReason> {
        let unreadable = |error: io::Error| InvalidReason::Unreadable(error.kind());
        let path = self.record_path(key);
        // Neither the shard nor the record may be a symlink: nothing outside the root
        // is ever opened. A FIFO is refused here too, since opening one blocks.
        if let Some(shard) = path.parent() {
            match fs::symlink_metadata(shard) {
                Ok(metadata) if metadata.is_dir() => {}
                Ok(_) => return Err(InvalidReason::NotRegularFile),
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(unreadable(error)),
            }
        }
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() => {}
            Ok(_) => return Err(InvalidReason::NotRegularFile),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(unreadable(error)),
        }
        let file = match File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(unreadable(error)),
        };
        // Checked again on the open handle, which cannot be swapped.
        let metadata = file.metadata().map_err(unreadable)?;
        if !metadata.is_file() {
            return Err(InvalidReason::NotRegularFile);
        }
        let limit = self.max_record_bytes();
        if metadata.len() > limit {
            return Err(InvalidReason::TooLarge);
        }
        // One bounded read. The extra byte shows a file that grew past the limit after
        // the size check.
        let mut bytes = Vec::new();
        file.take(limit.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(unreadable)?;
        if bytes.len() as u64 > limit {
            return Err(InvalidReason::TooLarge);
        }
        let payload_len = decode(&bytes, key, &self.analyzer_version)?.len();
        bytes.drain(..bytes.len() - payload_len);
        Ok(Some(bytes))
    }

    /// Writes the record for `key`, replacing whatever is at its path.
    ///
    /// The bytes go to a new temp file in the store's temp directory, are flushed to
    /// disk, and are renamed over the record path; then the record's directory is
    /// flushed. A concurrent reader sees the old record or the new one, never a
    /// mixture, and tests check that. The same order is meant to give the same result
    /// across a crash, but no test crashes the process or the machine, so the flush
    /// steps are verified by review only; see the module docs.
    pub fn put(&self, key: &ContentDigest, payload: &[u8]) -> Result<(), StoreError> {
        let len = payload.len() as u64;
        if len > self.max_payload_bytes {
            return Err(StoreError::PayloadTooLarge {
                len,
                max: self.max_payload_bytes,
            });
        }
        let path = self.record_path(key);
        let shard = path.parent().unwrap_or(&self.root);
        self.ensure_shard(shard)?;

        let bytes = encode(key, &self.analyzer_version, payload);
        let temp_dir = self.root.join(TEMP_DIR);
        for _ in 0..PUT_ATTEMPTS {
            let (temp_path, mut temp) = match create_temp(&temp_dir) {
                // The temp directory was deleted under the open store. Put it back
                // once, as a missing shard directory is put back.
                Err(StoreError::CreateTemp(io::ErrorKind::NotFound)) => {
                    ensure_temp_dir(&self.root)?;
                    create_temp(&temp_dir)?
                }
                other => other?,
            };
            let written = temp
                .write_all(&bytes)
                .and_then(|()| temp.sync_all())
                .map_err(|error| StoreError::Write(error.kind()));
            if let Err(error) = written {
                // Covered by review only, like `StoreError::Write` itself.
                let _ = fs::remove_file(&temp_path);
                return Err(error);
            }
            // A directory squatting on the record path would make the rename fail.
            // Only an empty one can be removed; otherwise the rename reports it.
            if fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_dir()) {
                let _ = fs::remove_dir(&path);
            }
            // Best effort, verified by review only: if another writer has taken this
            // name since cleanup deleted the file, do not move its file. The name can
            // still change before the rename; a reader then rejects the record.
            if !is_file_at(&temp, &temp_path) {
                continue;
            }
            // `temp` stays open, and so locked, until the rename is done.
            match fs::rename(&temp_path, &path) {
                Ok(()) => return sync_dir(shard),
                // The temp file went in the instant after the check above.
                Err(error)
                    if error.kind() == io::ErrorKind::NotFound
                        && !is_file_at(&temp, &temp_path) => {}
                Err(error) => {
                    let _ = fs::remove_file(&temp_path);
                    return Err(StoreError::Rename(error.kind()));
                }
            }
        }
        Err(StoreError::TempRemoved)
    }

    /// The payload for `key`, and whether it is now stored: the stored payload if it
    /// verifies, otherwise the result of `compute`, which is then written so the next
    /// lookup hits.
    ///
    /// `compute` runs on a miss and on every kind of invalid record, including one
    /// written by another schema or analyzer version.
    ///
    /// The payload is always returned. The store is a cache, so failing to write to it
    /// must not cost the caller a result it has already computed: the write outcome
    /// comes back beside the payload, for the caller to report or ignore.
    pub fn get_or_rebuild(
        &self,
        key: &ContentDigest,
        compute: impl FnOnce() -> Vec<u8>,
    ) -> (Vec<u8>, Result<(), StoreError>) {
        if let Lookup::Hit(payload) = self.get(key) {
            return (payload, Ok(()));
        }
        let payload = compute();
        let stored = self.put(key, &payload);
        (payload, stored)
    }

    fn max_record_bytes(&self) -> u64 {
        (header_len(&self.analyzer_version) as u64).saturating_add(self.max_payload_bytes)
    }

    /// Makes sure `shard` is a real directory, creating it if absent.
    fn ensure_shard(&self, shard: &Path) -> Result<(), StoreError> {
        match fs::symlink_metadata(shard) {
            Ok(metadata) if metadata.is_dir() => return Ok(()),
            Ok(_) => return Err(StoreError::ShardNotDirectory),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(StoreError::CreateShard(error.kind())),
        }
        match private_dir_builder().create(shard) {
            Ok(()) => sync_dir(&self.root),
            // Another writer created it first. Check what it created.
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                match fs::symlink_metadata(shard) {
                    Ok(metadata) if metadata.is_dir() => Ok(()),
                    Ok(_) => Err(StoreError::ShardNotDirectory),
                    Err(error) => Err(StoreError::CreateShard(error.kind())),
                }
            }
            Err(error) => Err(StoreError::CreateShard(error.kind())),
        }
    }
}

/// Lowercase hex of a digest: exactly 64 characters from `0-9a-f`.
fn hex(bytes: &[u8; 32]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

/// A builder for directories only their owner can enter (mode `0700` on Unix).
fn private_dir_builder() -> DirBuilder {
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
}

/// Options for files only their owner can read or write (mode `0600` on Unix). A
/// record keeps the mode of the temp file it was written as.
fn private_file_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
}

/// Opens the store's lock file and takes its lock shared. Returns the handle holding
/// the lock.
fn open_lock(root: &Path) -> Result<File, StoreError> {
    let lock_error = |error: io::Error| StoreError::Lock(error.kind());
    let lock_path = root.join(LOCK_FILE);
    for _ in 0..LOCK_ATTEMPTS {
        match fs::symlink_metadata(&lock_path) {
            Ok(metadata) if !metadata.is_file() => return Err(StoreError::LockNotRegularFile),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(lock_error(error)),
        }
        let lock = private_file_options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(lock_error)?;
        lock.lock_shared().map_err(lock_error)?;
        // A lock on a file that is no longer the one at the lock path excludes nobody.
        // Start over on the file that is there now.
        if is_file_at(&lock, &lock_path) {
            return Ok(lock);
        }
    }
    Err(StoreError::LockReplaced)
}

/// Whether `file` is the file currently at `path`, by device and inode.
#[cfg(unix)]
fn is_file_at(file: &File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (file.metadata(), fs::symlink_metadata(path)) {
        (Ok(held), Ok(present)) => held.dev() == present.dev() && held.ino() == present.ino(),
        _ => false,
    }
}

/// File identity is not available from `std` on this platform, so this only checks
/// that something is at `path`.
#[cfg(not(unix))]
fn is_file_at(_file: &File, path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Makes sure `<root>/tmp` is a real directory, creating it if absent.
fn ensure_temp_dir(root: &Path) -> Result<PathBuf, StoreError> {
    let temp_dir = root.join(TEMP_DIR);
    match private_dir_builder().create(&temp_dir) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(StoreError::CreateTempDir(error.kind())),
    }
    match fs::symlink_metadata(&temp_dir) {
        Ok(metadata) if metadata.is_dir() => Ok(temp_dir),
        Ok(_) => Err(StoreError::TempDirNotDirectory),
        Err(error) => Err(StoreError::CreateTempDir(error.kind())),
    }
}

/// Whether `name` is one this store gives a temp file: `<digits>-<digits>`.
fn is_temp_name(name: &str) -> bool {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit());
    name.split_once('-')
        .is_some_and(|(pid, n)| digits(pid) && digits(n))
}

/// Creates a new temp file in `temp_dir` and locks it exclusively.
///
/// The name carries the process id and a process-wide counter, so writers in one
/// process never pick the same name. `create_new` means a name that already exists is
/// never opened: debris from a crashed process whose id was reused, or the file of a
/// writer with the same id in another process namespace, makes this writer move on to
/// the next counter value. It does not stop such a writer from creating the same name
/// later, after cleanup removed this one. `put` checks for that before it renames, as
/// a best effort; the backstop is that every read verifies the record's key and digest.
///
/// The lock is what tells cleanup that the file belongs to a writer that is still
/// running. The kernel drops it when the handle closes, including when the process
/// dies.
fn create_temp(temp_dir: &Path) -> Result<(PathBuf, File), StoreError> {
    for _ in 0..TEMP_NAME_ATTEMPTS {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = temp_dir.join(format!("{}-{n}", std::process::id()));
        match private_file_options()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => {
                if let Err(error) = file.lock() {
                    // Needs a file system that refuses locks; covered by review only.
                    let _ = fs::remove_file(&path);
                    return Err(StoreError::CreateTemp(error.kind()));
                }
                return Ok((path, file));
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(StoreError::CreateTemp(error.kind())),
        }
    }
    Err(StoreError::CreateTemp(io::ErrorKind::AlreadyExists))
}

/// Removes temp files that no running writer owns. Safe beside running writers, so
/// every open does it. Best effort: a temp file that
/// cannot be removed is never read as a record, so it costs only space.
///
/// Looks only at the entries of `temp_dir` itself. Removes an entry only if its name
/// is one the store generates (`<digits>-<digits>`), it is a regular file, and its
/// lock can be taken, which means no writer has it open. Everything else in the
/// directory, and everything outside it, is left alone.
fn remove_stale_temp_files(temp_dir: &Path) {
    let Ok(entries) = fs::read_dir(temp_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let named_by_store = entry.file_name().to_str().is_some_and(is_temp_name);
        if !named_by_store || !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let path = entry.path();
        let Ok(file) = OpenOptions::new().write(true).open(&path) else {
            continue;
        };
        if file.try_lock().is_ok() {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Flushes a directory so a rename or create inside it survives a crash.
#[cfg(unix)]
fn sync_dir(dir: &Path) -> Result<(), StoreError> {
    File::open(dir)
        .and_then(|dir| dir.sync_all())
        .map_err(|error| StoreError::SyncDir(error.kind()))
}

/// Directories cannot be opened for flushing on this platform, so no directory is
/// flushed and no durability across power loss is claimed here.
#[cfg(not(unix))]
fn sync_dir(_dir: &Path) -> Result<(), StoreError> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_is_64_lowercase_hex_digits_for_any_bytes() {
        let mut bytes = [0_u8; 32];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = (i as u8).wrapping_mul(37) ^ 0x2f;
        }
        bytes[0] = b'.';
        bytes[1] = b'/';
        bytes[2] = 0;
        let text = hex(&bytes);
        assert_eq!(text.len(), 64);
        assert!(text.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')));
        assert!(text.starts_with("2e2f00"));
    }

    /// A new, empty directory, removed on drop, including when the test panics.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let mut n = 0_u32;
            loop {
                let name = format!("veryn-record-unit-{label}-{}-{n}", std::process::id());
                let dir = std::env::temp_dir().join(name);
                match fs::create_dir(&dir) {
                    Ok(()) => return Self(dir),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
                    Err(e) => panic!("cannot create {}: {e}", dir.display()),
                }
            }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn temp_names_are_distinct_and_match_the_cleanup_pattern() {
        let dir = TempDir::new("names");
        let (first, _a) = create_temp(&dir.0).unwrap();
        let (second, _b) = create_temp(&dir.0).unwrap();
        assert_ne!(first, second);
        for path in [&first, &second] {
            assert!(is_temp_name(path.file_name().unwrap().to_str().unwrap()));
        }
    }

    #[test]
    fn only_digits_dash_digits_is_a_temp_name() {
        for name in ["1-1", "48213-0", "0-18446744073709551615"] {
            assert!(is_temp_name(name), "{name}");
        }
        for name in [
            "",
            "-",
            "1-",
            "-1",
            "1",
            "1-1-1",
            "a-1",
            "1-b",
            ".tmp-1-1",
            "1-1.txt",
            " 1-1",
            "+1-1",
            "notes",
            "\u{0661}-1",
        ] {
            assert!(!is_temp_name(name), "{name}");
        }
    }

    #[test]
    fn a_temp_file_held_by_a_writer_is_not_removed_and_a_released_one_is() {
        let dir = TempDir::new("held");
        let (held_path, held) = create_temp(&dir.0).unwrap();
        let (stale_path, stale) = create_temp(&dir.0).unwrap();
        drop(stale);
        remove_stale_temp_files(&dir.0);
        assert!(held_path.exists());
        assert!(!stale_path.exists());
        drop(held);
        remove_stale_temp_files(&dir.0);
        assert!(!held_path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn is_file_at_tells_a_file_from_its_replacement() {
        let dir = TempDir::new("identity");
        let path = dir.0.join("f");
        let held = File::create(&path).unwrap();
        assert!(is_file_at(&held, &path));

        // Same name, different file: both exist while the second is created, so the
        // new one cannot reuse the old inode.
        let other = dir.0.join("other");
        fs::write(&other, b"").unwrap();
        fs::rename(&other, &path).unwrap();
        assert!(!is_file_at(&held, &path));

        fs::remove_file(&path).unwrap();
        assert!(!is_file_at(&held, &path));
    }

    /// The lock file is replaced while an opener waits for the lock on the old one.
    /// The opener must end up holding the file that is at the lock path.
    #[cfg(unix)]
    #[test]
    fn an_opener_that_locked_a_replaced_lock_file_moves_to_the_new_one() {
        let dir = TempDir::new("lock-replaced");
        let lock_path = dir.0.join(LOCK_FILE);
        let old = File::create(&lock_path).unwrap();
        old.lock().unwrap();

        let root = dir.0.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(open_lock(&root));
        });
        // Let the opener reach its wait on the old file.
        let wait = std::time::Duration::from_millis(300);
        assert!(
            receiver.recv_timeout(wait).is_err(),
            "the opener did not wait"
        );
        let replacement = dir.0.join("replacement");
        fs::write(&replacement, b"").unwrap();
        fs::rename(&replacement, &lock_path).unwrap();
        old.unlock().unwrap();

        let opened = receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("open_lock blocked after the old lock was released");
        let held = opened.expect("open_lock failed");
        assert!(is_file_at(&held, &lock_path));
        assert!(!is_file_at(&old, &lock_path));
    }

    #[test]
    fn running_out_of_temp_names_is_a_typed_error() {
        let dir = TempDir::new("exhaust");
        // Take every name the next call could try. Other tests in this process draw
        // from the same counter, so cover a generous range ahead of it.
        let start = TEMP_COUNTER.load(Ordering::Relaxed);
        for n in start..start + u64::from(TEMP_NAME_ATTEMPTS) + 64 {
            fs::write(dir.0.join(format!("{}-{n}", std::process::id())), b"").unwrap();
        }
        assert_eq!(
            create_temp(&dir.0).err(),
            Some(StoreError::CreateTemp(io::ErrorKind::AlreadyExists))
        );
    }
}
