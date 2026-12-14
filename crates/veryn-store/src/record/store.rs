//! The on-disk store: one file per record, written atomically, verified on every read.

use std::fs::{self, File, OpenOptions, TryLockError};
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

/// Prefix of in-flight temp files. No record name starts with it: record names are hex.
const TEMP_PREFIX: &str = ".tmp-";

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
    /// The root could not be created or resolved.
    #[error("store root cannot be created or resolved: {0}")]
    Root(io::ErrorKind),
    /// The root is not a directory.
    #[error("store root is not a directory")]
    RootNotDirectory,
    /// The lock file path is a symlink, a directory, or a special file.
    #[error("store lock file is not a regular file")]
    LockNotRegularFile,
    /// The lock file could not be opened or locked.
    #[error("store lock cannot be taken: {0}")]
    Lock(io::ErrorKind),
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
    /// The temp file could not be created.
    #[error("cannot create temp file: {0}")]
    CreateTemp(io::ErrorKind),
    /// The record bytes could not be written or flushed to disk.
    #[error("cannot write record: {0}")]
    Write(io::ErrorKind),
    /// The temp file could not be renamed over the record path.
    #[error("cannot move record into place: {0}")]
    Rename(io::ErrorKind),
    /// A directory could not be flushed to disk after its entry changed.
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
    /// Takes the store lock shared and keeps it. If no other process or `Store` has the
    /// store open at that moment, leftover temp files from crashed writers are removed
    /// first. Blocks only while another opener is doing that cleanup.
    pub fn open(root: &Path, analyzer_version: AnalyzerVersion) -> Result<Self, StoreError> {
        let kind = |error: io::Error| error.kind();
        fs::create_dir_all(root)
            .map_err(kind)
            .map_err(StoreError::Root)?;
        let root = root
            .canonicalize()
            .map_err(kind)
            .map_err(StoreError::Root)?;
        if !root.is_dir() {
            return Err(StoreError::RootNotDirectory);
        }

        let lock_path = root.join(LOCK_FILE);
        match fs::symlink_metadata(&lock_path) {
            Ok(metadata) if !metadata.is_file() => return Err(StoreError::LockNotRegularFile),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(StoreError::Lock(error.kind())),
        }
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(kind)
            .map_err(StoreError::Lock)?;
        match lock.try_lock() {
            // Exclusive: nobody else has the store open, so no write is in flight and
            // every temp file is debris.
            Ok(()) => {
                remove_temp_files(&root);
                lock.unlock().map_err(kind).map_err(StoreError::Lock)?;
            }
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(error)) => return Err(StoreError::Lock(error.kind())),
        }
        lock.lock_shared().map_err(kind).map_err(StoreError::Lock)?;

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
    /// The bytes go to a temp file in the record's own directory, are flushed to disk,
    /// and are renamed over the record path; then the directory is flushed. A reader or
    /// a crash sees the old record or the new one, never a mixture.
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
        let (temp_path, mut temp) = create_temp(shard)?;
        let written = temp
            .write_all(&bytes)
            .and_then(|()| temp.sync_all())
            .map_err(|error| StoreError::Write(error.kind()))
            .and_then(|()| {
                // A directory squatting on the record path would make the rename fail.
                // Only an empty one can be removed; otherwise the rename reports it.
                if fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_dir()) {
                    let _ = fs::remove_dir(&path);
                }
                fs::rename(&temp_path, &path).map_err(|error| StoreError::Rename(error.kind()))
            });
        if written.is_err() {
            let _ = fs::remove_file(&temp_path);
        }
        written?;
        sync_dir(shard)
    }

    /// The payload for `key`: the stored one if it verifies, otherwise the result of
    /// `compute`, which is then written so the next lookup hits.
    ///
    /// `compute` runs on a miss and on every kind of invalid record, including one
    /// written by another schema or analyzer version.
    pub fn get_or_rebuild(
        &self,
        key: &ContentDigest,
        compute: impl FnOnce() -> Vec<u8>,
    ) -> Result<Vec<u8>, StoreError> {
        if let Lookup::Hit(payload) = self.get(key) {
            return Ok(payload);
        }
        let payload = compute();
        self.put(key, &payload)?;
        Ok(payload)
    }

    fn max_record_bytes(&self) -> u64 {
        (header_len(self.analyzer_version.as_bytes().len()) as u64)
            .saturating_add(self.max_payload_bytes)
    }

    /// Makes sure `shard` is a real directory, creating it if absent.
    fn ensure_shard(&self, shard: &Path) -> Result<(), StoreError> {
        match fs::symlink_metadata(shard) {
            Ok(metadata) if metadata.is_dir() => return Ok(()),
            Ok(_) => return Err(StoreError::ShardNotDirectory),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(StoreError::CreateShard(error.kind())),
        }
        match fs::create_dir(shard) {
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

/// Creates a new temp file in `dir` that no other writer is using.
///
/// The name carries the process id and a process-wide counter, so writers in one
/// process never pick the same name. `create_new` settles every other case (a crashed
/// process whose id was reused, or two containers sharing a volume): the loser of the
/// exclusive create moves on to the next counter value.
fn create_temp(dir: &Path) -> Result<(PathBuf, File), StoreError> {
    loop {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("{TEMP_PREFIX}{}-{n}", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(StoreError::CreateTemp(error.kind())),
        }
    }
}

/// Removes every temp file under `root`. Best effort: a temp file that cannot be
/// removed is never read as a record, so it costs only space.
///
/// Called only while holding the store lock exclusively. Enters real shard directories
/// only, and `remove_file` removes a symlink itself, so nothing outside the root is
/// touched.
fn remove_temp_files(root: &Path) {
    let Ok(shards) = fs::read_dir(root) else {
        return;
    };
    for shard in shards.flatten() {
        if !shard.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(shard.path()) else {
            continue;
        };
        for entry in entries.flatten() {
            let is_temp = entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(TEMP_PREFIX));
            if is_temp {
                let _ = fs::remove_file(entry.path());
            }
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

/// Directories cannot be opened for flushing on this platform; the rename itself is
/// the durability point.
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

    #[test]
    fn temp_names_are_distinct_and_never_look_like_records() {
        let dir = std::env::temp_dir().join(format!("veryn-record-unit-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (first, _a) = create_temp(&dir).unwrap();
        let (second, _b) = create_temp(&dir).unwrap();
        assert_ne!(first, second);
        for path in [&first, &second] {
            let name = path.file_name().unwrap().to_str().unwrap();
            assert!(name.starts_with(TEMP_PREFIX));
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
