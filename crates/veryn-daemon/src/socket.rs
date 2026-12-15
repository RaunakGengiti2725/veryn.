//! Binding the daemon's socket without trusting what is already at the path.

use std::{
    fs::{self, DirBuilder, File, OpenOptions, Permissions, TryLockError},
    io,
    os::{
        fd::OwnedFd,
        unix::{
            fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
            net::{SocketAddr, UnixListener},
        },
    },
    path::{Path, PathBuf},
};

/// Why `serve` did not start a daemon. A refusal leaves nothing behind except, at
/// most, the lock file and a socket directory that did not exist before.
#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    /// Too long for a socket address (about 104 bytes on macOS, 108 on Linux), or it
    /// has no file name or contains a NUL byte.
    #[error("invalid socket path: {0}")]
    SocketPath(#[source] io::Error),
    /// The socket's directory is a symlink or not a directory, grants something to
    /// group or other, or belongs to another user.
    #[error("socket directory must be a real directory owned by this user with mode 0700")]
    InsecureDirectory,
    /// A symlink, regular file, directory, or anything else that is not a socket is
    /// at the socket path. It is left untouched.
    #[error("socket path exists and is not a socket")]
    NotASocket,
    /// `<socket>.lock` is a symlink or not a regular file. It is never followed.
    #[error("lock path exists and is not a regular file")]
    NotALockFile,
    /// Another daemon holds the lock.
    #[error("a daemon is already serving this socket")]
    AlreadyRunning,
    /// A zero in the `Config`, or a value over its ceiling.
    #[error("worker count, pending limit, or i/o timeout is zero or over its limit")]
    Config,
    /// The filesystem or the socket layer refused a step, or a thread did not start.
    #[error("daemon i/o failure: {0}")]
    Io(#[from] io::Error),
}

/// A listening socket, the lock that makes this process its only daemon, and the
/// socket file's (device, inode), so that only our own file is ever unlinked. The
/// identity is a guard, not a proof: an inode number can be reused.
pub(crate) struct Bound {
    pub listener: UnixListener,
    path: PathBuf,
    identity: (u64, u64),
    _lock: File,
}

impl Bound {
    pub fn bind(path: &Path) -> Result<Self, ServeError> {
        SocketAddr::from_pathname(path).map_err(ServeError::SocketPath)?;
        // Resolved now, for removal at shutdown wherever the working directory is by
        // then. Binding uses the path as given, which may be the only form that fits.
        let absolute = std::path::absolute(path).map_err(ServeError::SocketPath)?;
        let Some(name) = path.file_name() else {
            return Err(ServeError::SocketPath(io::ErrorKind::InvalidInput.into()));
        };
        let dir = match path.parent() {
            Some(dir) if !dir.as_os_str().is_empty() => dir,
            _ => Path::new("."),
        };
        // Every check on the directory comes before the first side effect inside it.
        private_dir(dir)?;

        // The lock, not the socket, decides who the daemon is, so two daemons starting
        // at once cannot both replace a stale socket. The lock file is never removed:
        // that would reopen the race. Deleting a live daemon's lock file by hand lets
        // a second daemon take the path.
        let mut lock_name = name.to_owned();
        lock_name.push(".lock");
        let lock = open_lock(&dir.join(lock_name))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(ServeError::AlreadyRunning),
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }

        match fs::symlink_metadata(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
            // Not followed, so a symlink is refused wherever it points.
            Ok(meta) if !meta.file_type().is_socket() => return Err(ServeError::NotASocket),
            // With the lock held, a socket file is a dead daemon's.
            Ok(_) => fs::remove_file(path)?,
        }

        let listener = UnixListener::bind(path)?;
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(error) => {
                // Without an identity `Drop` would leave the file we just made.
                let _ = fs::remove_file(path);
                return Err(error.into());
            }
        };
        let bound = Self {
            listener,
            path: absolute,
            identity: (meta.dev(), meta.ino()),
            _lock: lock,
        };
        // Until this `chmod` the file has the umask's mode; the private directory is
        // what keeps other users out.
        fs::set_permissions(path, Permissions::from_mode(0o600))?;
        Ok(bound)
    }

    /// The socket path, absolute.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Unlinks the socket file if it is still the one this daemon created.
    pub fn remove(&self) {
        if let Ok(meta) = fs::symlink_metadata(&self.path)
            && meta.file_type().is_socket()
            && (meta.dev(), meta.ino()) == self.identity
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

impl Drop for Bound {
    fn drop(&mut self) {
        self.remove();
    }
}

/// This process's effective user id. std has no `getuid`, but a pipe is owned by
/// whoever creates it, and making one touches nothing on disk.
fn own_uid() -> io::Result<u32> {
    let (reader, _writer) = io::pipe()?;
    Ok(File::from(OwnedFd::from(reader)).metadata()?.uid())
}

/// Creates `dir` with mode 0700 if it is missing, and otherwise refuses it unless it is
/// already private and ours. An existing directory is never re-moded: the caller may
/// have named a shared one by mistake.
fn private_dir(dir: &Path) -> Result<(), ServeError> {
    let owner = own_uid()?;
    let meta = match fs::symlink_metadata(dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            DirBuilder::new().mode(0o700).create(dir)?;
            fs::symlink_metadata(dir)?
        }
        other => other?,
    };
    if !meta.is_dir() || meta.mode() & 0o077 != 0 || meta.uid() != owner {
        return Err(ServeError::InsecureDirectory);
    }
    Ok(())
}

/// Opens the lock file without following a symlink (`open` with `create` would create
/// a planted link's target): a missing file is made with `create_new`, an existing
/// one must be a regular file and the handle must be that same file.
fn open_lock(path: &Path) -> Result<File, ServeError> {
    // Twice: another daemon may create the file between our look and `create_new`.
    for _ in 0..2 {
        let found = match fs::symlink_metadata(path) {
            Ok(found) => found,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let created = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(path);
                match created {
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                    other => return Ok(other?),
                }
            }
            Err(error) => return Err(error.into()),
        };
        if !found.is_file() {
            return Err(ServeError::NotALockFile);
        }
        let lock = OpenOptions::new().read(true).write(true).open(path)?;
        let opened = lock.metadata()?;
        if (opened.dev(), opened.ino()) != (found.dev(), found.ino()) {
            return Err(ServeError::NotALockFile);
        }
        return Ok(lock);
    }
    Err(ServeError::NotALockFile)
}
