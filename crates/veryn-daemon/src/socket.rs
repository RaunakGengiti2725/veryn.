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
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::Duration,
};

/// A socket file is called stale only after this many refused connections, this far
/// apart. One refusal is not proof: macOS also refuses while a live listener's backlog
/// is full.
const STALE_PROBES: u32 = 5;
const STALE_PROBE_PAUSE: Duration = Duration::from_millis(20);
/// How long one probe may take. std has no connect timeout for Unix sockets, and on
/// Linux a connect to a listener whose backlog is full blocks instead of failing.
/// Long, because a connect that is merely slow on a loaded machine must not be taken
/// for one that is being held.
const STALE_PROBE_TIMEOUT: Duration = Duration::from_secs(2);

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
    /// Another daemon holds the lock, or something accepts connections at the path.
    #[error("a daemon is already serving this socket")]
    AlreadyRunning,
    /// A zero in the `Config`, or a worker count or i/o timeout over its ceiling.
    #[error("worker count, pending limit, or i/o timeout is zero or over its limit")]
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
        // Resolved once, now: the file is removed at shutdown by this name, wherever
        // the process's working directory is by then. The socket itself is bound by
        // the path as given, so that a short relative path keeps fitting an address
        // when its absolute form would not.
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
            // The limits of that courtesy. A listener that does not hold the lock and
            // refuses every probe (on macOS, one whose backlog stays full) is taken
            // for dead and its socket file is replaced. And the lock is the file, not
            // the name: if a live daemon's lock file is deleted, a second daemon locks
            // a new file and only this probe stands between the two. A daemon whose
            // lock file is in place never gets here; the caller was told
            // `AlreadyRunning` above.
            Ok(_) => {
                if !stale(|| connects(path), STALE_PROBE_PAUSE)? {
                    return Err(ServeError::AlreadyRunning);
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
            path: absolute,
            identity: (meta.dev(), meta.ino()),
            _lock: lock,
        };
        // Between `bind` and this `chmod` the file has the umask's mode; the private
        // directory is what keeps other users out during that window.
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

/// Whether a socket file is stale: every one of [`STALE_PROBES`] probes, `pause`
/// apart, found nothing alive. The first probe that does ends it.
fn stale(mut alive: impl FnMut() -> io::Result<bool>, pause: Duration) -> io::Result<bool> {
    for probe in 0..STALE_PROBES {
        if probe > 0 {
            thread::sleep(pause);
        }
        if alive()? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// One probe: whether something accepts connections at `path`. A refused connection
/// is `false`; any other failure is an error, and nothing is concluded from it.
///
/// The connect runs on a helper thread so that it can be given up on. A connect that
/// has not returned in [`STALE_PROBE_TIMEOUT`] is being held by a listener with a full
/// backlog, which is a live listener. The helper then stays blocked until that
/// listener accepts or closes; it holds nothing but its own stack.
fn connects(path: &Path) -> io::Result<bool> {
    let (sender, receiver) = mpsc::channel();
    let path = path.to_owned();
    thread::Builder::new()
        .name("veryn-daemon-probe".to_owned())
        .spawn(move || {
            let _ = sender.send(UnixStream::connect(path).map(drop));
        })?;
    match receiver.recv_timeout(STALE_PROBE_TIMEOUT) {
        Ok(Ok(())) | Err(RecvTimeoutError::Timeout) => Ok(true),
        Ok(Err(error)) if error.kind() == io::ErrorKind::ConnectionRefused => Ok(false),
        Ok(Err(error)) => Err(error),
        Err(RecvTimeoutError::Disconnected) => Err(io::ErrorKind::Other.into()),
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// One refusal is not proof of death: a socket is stale only when every probe
    /// is refused, and a single answer at any point means it is alive.
    #[test]
    fn a_socket_is_stale_only_after_every_probe_is_refused() {
        let calls = Cell::new(0);
        let answering_from = |first_alive: u32| {
            calls.set(0);
            stale(
                || {
                    calls.set(calls.get() + 1);
                    Ok(calls.get() > first_alive)
                },
                Duration::ZERO,
            )
            .unwrap()
        };
        // Alive at once: one probe is enough.
        assert!(!answering_from(0));
        assert_eq!(calls.get(), 1);
        // Refuses at first (a full backlog, say), then answers: still alive.
        for refused in 1..STALE_PROBES {
            assert!(!answering_from(refused));
            assert_eq!(calls.get(), refused + 1);
        }
        // Never answers: stale, after exactly the documented number of probes.
        assert!(answering_from(STALE_PROBES));
        assert_eq!(calls.get(), STALE_PROBES);
        const { assert!(STALE_PROBES > 1) };

        // An error other than a refusal proves nothing and ends the probing.
        calls.set(0);
        let denied = stale(
            || {
                calls.set(calls.get() + 1);
                Err(io::ErrorKind::PermissionDenied.into())
            },
            Duration::ZERO,
        );
        assert_eq!(denied.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn a_probe_tells_a_listener_from_a_dead_socket_file() {
        let dir = std::env::temp_dir().join(format!("vd-{}-probe", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let path = dir.join("s");
        let listener = UnixListener::bind(&path).unwrap();
        let alive = connects(&path);
        drop(listener);
        let dead = connects(&path);
        let missing = connects(&dir.join("none"));
        fs::remove_dir_all(&dir).unwrap();
        assert!(alive.unwrap());
        assert!(!dead.unwrap());
        assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::NotFound);
    }
}
