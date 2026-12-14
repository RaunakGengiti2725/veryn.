//! Binding the daemon's socket without trusting what is already at the path.

use std::{
    fs::{self, DirBuilder, File, OpenOptions, Permissions, TryLockError},
    io,
    os::{
        fd::OwnedFd,
        unix::{
            fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
            net::{SocketAddr, UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

/// A socket file is called stale only after this many refused connections, this far
/// apart. One refusal is not proof: macOS also refuses while a live listener's backlog
/// is full.
const STALE_PROBES: u32 = 5;
const STALE_PROBE_PAUSE: Duration = Duration::from_millis(20);

/// Why [`crate::serve`] did not start a daemon. A refusal leaves nothing behind
/// except, at most, the lock file.
#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    /// Too long for a socket address (about 104 bytes on macOS, 108 on Linux), or it
    /// has no file name or contains a NUL byte.
    #[error("invalid socket path: {0}")]
    SocketPath(#[source] io::Error),
    /// The socket's directory is a symlink or not a directory, grants something to
    /// group or other, or belongs to another user. (The owner comparison cannot be
    /// exercised by a test without a second user; it is verified by review.)
    #[error("socket directory must be a real directory owned by this user with mode 0700")]
    InsecureDirectory,
    /// A symlink, regular file, directory, or anything else that is not a socket is
    /// at the socket path. It is left untouched.
    #[error("socket path exists and is not a socket")]
    NotASocket,
    /// `<socket>.lock` is a symlink or not a regular file. It is never followed.
    #[error("lock path exists and is not a regular file")]
    NotALockFile,
    /// Another daemon holds the lock, or something accepts connections at the path.
    #[error("a daemon is already serving this socket")]
    AlreadyRunning,
    /// A zero in [`crate::Config`].
    #[error("worker count, pending limit, and i/o timeout must all be non-zero")]
    Config,
    /// The filesystem or the socket layer refused a step, or a thread did not start.
    #[error("daemon i/o failure: {0}")]
    Io(#[from] io::Error),
}

/// A listening socket, the lock that makes this process its only daemon, and the
/// identity of the socket file so that only our own file is ever unlinked.
///
/// The identity is the file's device and inode, read just after `bind`. It is a guard
/// against unlinking a successor's socket, not a proof: an inode number can be reused
/// once our file is gone, and a file swapped in between `bind` and the read would be
/// recorded as ours. Both need write access to the private directory, which only this
/// user has.
pub(crate) struct Bound {
    pub listener: UnixListener,
    path: PathBuf,
    identity: (u64, u64),
    _lock: File,
}

impl Bound {
    pub fn bind(path: &Path) -> Result<Self, ServeError> {
        SocketAddr::from_pathname(path).map_err(ServeError::SocketPath)?;
        let Some(name) = path.file_name() else {
            return Err(ServeError::SocketPath(io::ErrorKind::InvalidInput.into()));
        };
        let dir = match path.parent() {
            Some(dir) if !dir.as_os_str().is_empty() => dir,
            _ => Path::new("."),
        };
        // Every check on the directory comes before the first side effect inside it.
        private_dir(dir)?;

        // The lock, not the socket, decides who the daemon is. Two daemons starting at
        // once would otherwise both see a stale socket and one would unlink the other's
        // live one. The lock file is left behind on exit: removing it would reopen that
        // race, and an unlocked file claims nothing.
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
            // `symlink_metadata` does not follow, so a symlink is refused here too,
            // wherever it points.
            Ok(meta) if !meta.file_type().is_socket() => return Err(ServeError::NotASocket),
            // A socket file with the lock free is left over from a daemon that died.
            // Probe it anyway, in case a live daemon lost its lock file.
            //
            // The limit of that courtesy: a listener that does not hold the lock and
            // refuses every probe (its backlog stays full, say) is taken for dead and
            // its socket file is replaced. A daemon that holds its lock never gets
            // here; the caller was told `AlreadyRunning` above.
            Ok(_) => {
                for probe in 0..STALE_PROBES {
                    if probe > 0 {
                        thread::sleep(STALE_PROBE_PAUSE);
                    }
                    match UnixStream::connect(path) {
                        Ok(_) => return Err(ServeError::AlreadyRunning),
                        Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {}
                        Err(error) => return Err(error.into()),
                    }
                }
                fs::remove_file(path)?;
            }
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
            path: path.to_owned(),
            identity: (meta.dev(), meta.ino()),
            _lock: lock,
        };
        // Between `bind` and this `chmod` the file has the umask's mode; the private
        // directory is what keeps other users out during that window.
        fs::set_permissions(path, Permissions::from_mode(0o600))?;
        Ok(bound)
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

/// Opens the lock file without ever following a symlink: `open` with `create` would
/// create whatever a planted link names. A missing file is made with `create_new`,
/// which refuses a link. An existing one must be a regular file, and the handle must
/// be that same file, in case the entry was swapped between the check and the open.
fn open_lock(path: &Path) -> Result<File, ServeError> {
    // Twice: another daemon starting at the same moment may create the file between
    // our look and our `create_new`.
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
