//! Binding the daemon's socket without trusting what is already at the path.

use std::{
    fs::{self, DirBuilder, File, OpenOptions, Permissions, TryLockError},
    io,
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        net::{SocketAddr, UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
};

#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    /// Too long for a socket address (about 104 bytes on macOS, 108 on Linux), or it
    /// has no file name or contains a NUL byte.
    #[error("invalid socket path: {0}")]
    SocketPath(#[source] io::Error),
    #[error("socket directory must be a real directory owned by this user with mode 0700")]
    InsecureDirectory,
    #[error("socket path exists and is not a socket")]
    NotASocket,
    #[error("a daemon is already serving this socket")]
    AlreadyRunning,
    #[error("worker count, pending limit, and i/o timeout must all be non-zero")]
    Config,
    #[error("daemon i/o failure: {0}")]
    Io(#[from] io::Error),
}

/// A listening socket, the lock that makes this process its only daemon, and the
/// identity of the socket file so that only our own file is ever unlinked.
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
        let dir_owner = private_dir(dir)?;

        // The lock, not the socket, decides who the daemon is. Two daemons starting at
        // once would otherwise both see a stale socket and one would unlink the other's
        // live one. The lock file is left behind on exit: removing it would reopen that
        // race, and an unlocked file claims nothing.
        let mut lock_name = name.to_owned();
        lock_name.push(".lock");
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(dir.join(lock_name))?;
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
            Ok(_) => match UnixStream::connect(path) {
                Ok(_) => return Err(ServeError::AlreadyRunning),
                Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {
                    fs::remove_file(path)?;
                }
                Err(error) => return Err(error.into()),
            },
        }

        let listener = UnixListener::bind(path)?;
        let meta = fs::symlink_metadata(path)?;
        let bound = Self {
            listener,
            path: path.to_owned(),
            identity: (meta.dev(), meta.ino()),
            _lock: lock,
        };
        // Between `bind` and this `chmod` the file has the umask's mode; the private
        // directory is what keeps other users out during that window.
        fs::set_permissions(path, Permissions::from_mode(0o600))?;
        // std exposes no `getuid`, but a file we just created carries our uid.
        if meta.uid() != dir_owner {
            return Err(ServeError::InsecureDirectory);
        }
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

/// Creates `dir` with mode 0700 if it is missing, and otherwise refuses it unless it is
/// already private. An existing directory is never re-moded: the caller may have named
/// a shared one by mistake. Returns the owner's uid.
fn private_dir(dir: &Path) -> Result<u32, ServeError> {
    let meta = match fs::symlink_metadata(dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            DirBuilder::new().mode(0o700).create(dir)?;
            fs::symlink_metadata(dir)?
        }
        other => other?,
    };
    if !meta.is_dir() || meta.mode() & 0o077 != 0 {
        return Err(ServeError::InsecureDirectory);
    }
    Ok(meta.uid())
}
