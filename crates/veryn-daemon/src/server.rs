//! The resident process: an accept thread and a fixed set of worker threads.

use std::{
    io::{self, Read},
    net::Shutdown,
    os::unix::net::UnixStream,
    panic::{self, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use crate::{
    analysis::{self, AnalyzeError},
    protocol::{self, Analyze, ErrorKind, FrameError, MAX_REQUEST_BYTES, Request, Response},
    socket::{Bound, ServeError},
};

/// How long the accept thread rests after a failed `accept` (descriptor exhaustion,
/// say) so that a persistent failure cannot spin.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(50);
/// How long a refused peer gets to finish sending before the connection is closed.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Clone, Debug)]
pub struct Config {
    /// Threads that serve connections, and so the most analyses that run at once. Each
    /// analysis also runs its own worker pool of the requested width.
    pub workers: usize,
    /// Connections being served or waiting for a worker. One more is answered with a
    /// runtime error at once instead of queueing without bound.
    pub max_pending: usize,
    /// Longest wait for a peer to send its request or take its response. A silent or
    /// stuck peer costs a worker this long, never forever.
    pub io_timeout: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            workers: 4,
            max_pending: 64,
            io_timeout: Duration::from_secs(10),
        }
    }
}

type Handler = fn(&Analyze) -> Result<String, AnalyzeError>;

struct Shared {
    path: PathBuf,
    config: Config,
    handler: Handler,
    stop: AtomicBool,
    pending: AtomicUsize,
}

impl Shared {
    /// Raises the stop flag and wakes the accept thread with a throwaway connection.
    /// The accept thread never blocks anywhere but `accept`, so the flag is seen at the
    /// next connection at the latest, and this one guarantees there is a next.
    fn request_stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = UnixStream::connect(&self.path);
    }
}

/// A running daemon. Dropping it shuts it down.
pub struct Daemon {
    shared: Arc<Shared>,
    accept: Option<JoinHandle<()>>,
}

impl Daemon {
    pub fn socket_path(&self) -> &Path {
        &self.shared.path
    }

    /// Stops accepting, lets requests already being served finish, removes the socket,
    /// and joins every thread. Connections still waiting for a worker are closed
    /// unanswered. The wait is bounded by the longest analysis in flight.
    pub fn shutdown(self) {}

    /// Blocks until a client sends [`Request::Shutdown`], then finishes as
    /// [`Daemon::shutdown`] does. This is the body of a foreground `veryn daemon`.
    pub fn wait(mut self) {
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if let Some(accept) = self.accept.take() {
            self.shared.request_stop();
            let _ = accept.join();
        }
    }
}

/// Binds `socket_path` and starts serving in background threads.
///
/// Socket rules. The socket's directory is created with mode 0700 if missing and
/// refused if it exists with any group or other permission, is a symlink, or belongs to
/// another user. The socket file gets mode 0600. A path that is a symlink or anything
/// but a socket is refused. A lock file beside the socket (`<name>.lock`) admits one
/// daemon per path; with the lock held, a socket file that refuses connections is a
/// crashed daemon's and is replaced. The socket is removed on shutdown. Any process of
/// the same user can send requests, including [`Request::Shutdown`].
///
/// The host process must ignore `SIGPIPE`, as every Rust binary does by default;
/// otherwise a client that disconnects before its response would kill the daemon.
pub fn serve(socket_path: &Path, config: Config) -> Result<Daemon, ServeError> {
    serve_with(socket_path, config, analysis::document)
}

fn serve_with(socket_path: &Path, config: Config, handler: Handler) -> Result<Daemon, ServeError> {
    if config.workers == 0 || config.max_pending == 0 || config.io_timeout.is_zero() {
        return Err(ServeError::Config);
    }
    let bound = Bound::bind(socket_path)?;
    let workers = config.workers;
    let shared = Arc::new(Shared {
        path: socket_path.to_owned(),
        config,
        handler,
        stop: AtomicBool::new(false),
        pending: AtomicUsize::new(0),
    });
    let (sender, receiver) = mpsc::channel();
    let receiver = Arc::new(Mutex::new(receiver));
    let mut handles = Vec::with_capacity(workers);
    let mut spawned = Ok(());
    for _ in 0..workers {
        let (shared, receiver) = (Arc::clone(&shared), Arc::clone(&receiver));
        match thread::Builder::new()
            .name("veryn-daemon-worker".to_owned())
            .spawn(move || work(&shared, &receiver))
        {
            Ok(handle) => handles.push(handle),
            Err(error) => {
                spawned = Err(error);
                break;
            }
        }
    }
    let accept = spawned.and_then(|()| {
        let shared = Arc::clone(&shared);
        // The channel is handed over whole, so that a failed spawn drops the sender
        // and the workers already started see the queue close.
        thread::Builder::new()
            .name("veryn-daemon-accept".to_owned())
            .spawn(move || accept(bound, &shared, sender, handles))
    })?;
    Ok(Daemon {
        shared,
        accept: Some(accept),
    })
}

fn accept(bound: Bound, shared: &Shared, sender: Sender<UnixStream>, workers: Vec<JoinHandle<()>>) {
    loop {
        let accepted = bound.listener.accept();
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }
        let Ok((mut stream, _)) = accepted else {
            thread::sleep(ACCEPT_BACKOFF);
            continue;
        };
        if shared.pending.fetch_add(1, Ordering::SeqCst) >= shared.config.max_pending {
            shared.pending.fetch_sub(1, Ordering::SeqCst);
            // A frame this small fits the empty send buffer of a fresh socket, so the
            // accept thread does not wait on the peer here.
            let _ = stream.set_write_timeout(Some(shared.config.io_timeout));
            respond(&mut stream, ErrorKind::Runtime, "daemon is busy");
        } else if sender.send(stream).is_err() {
            break;
        }
    }
    // New clients are turned away first; the lock inside `bound` is held until the
    // last request in flight has been answered.
    bound.remove();
    drop(sender);
    for worker in workers {
        let _ = worker.join();
    }
}

fn work(shared: &Shared, receiver: &Mutex<Receiver<UnixStream>>) {
    loop {
        let next = match receiver.lock() {
            Ok(queue) => queue.recv(),
            Err(_) => return,
        };
        let Ok(mut stream) = next else {
            return;
        };
        if !shared.stop.load(Ordering::SeqCst) {
            serve_connection(shared, &mut stream);
        }
        shared.pending.fetch_sub(1, Ordering::SeqCst);
    }
}

fn respond(stream: &mut UnixStream, kind: ErrorKind, message: &str) {
    let response = Response::Err {
        kind,
        message: message.to_owned(),
    };
    let _ = protocol::write_response(stream, &response);
}

fn serve_connection(shared: &Shared, stream: &mut UnixStream) {
    let timeout = Some(shared.config.io_timeout);
    if stream.set_read_timeout(timeout).is_err() || stream.set_write_timeout(timeout).is_err() {
        return;
    }
    let request = match protocol::read_request(stream) {
        Ok(request) => request,
        Err(error) => {
            respond(stream, ErrorKind::Protocol, &error.to_string());
            // Closing a socket that still has unread input can reset the connection
            // and discard the answer before the peer reads it. Finish our side, then
            // let the peer finish its own, within a bound on bytes and time.
            let _ = stream.shutdown(Shutdown::Write);
            let _ = stream.set_read_timeout(Some(DRAIN_TIMEOUT.min(shared.config.io_timeout)));
            let _ = io::copy(&mut stream.take(MAX_REQUEST_BYTES.into()), &mut io::sink());
            return;
        }
    };
    let analyze = match request {
        Request::Shutdown => {
            let _ = protocol::write_response(stream, &Response::Ok(Vec::new()));
            shared.request_stop();
            return;
        }
        Request::Analyze(analyze) => analyze,
    };
    // A resident process must outlive a request that panics. The handler shares
    // nothing with other requests, so there is no state a panic could leave broken.
    let response = match panic::catch_unwind(AssertUnwindSafe(|| (shared.handler)(&analyze))) {
        Ok(Ok(document)) => Response::Ok(document.into_bytes()),
        Ok(Err(error)) => Response::Err {
            kind: error.kind(),
            message: error.to_string(),
        },
        Err(_) => Response::Err {
            kind: ErrorKind::Runtime,
            message: "internal error: the analysis panicked".to_owned(),
        },
    };
    if let Err(error @ FrameError::TooLarge { .. }) = protocol::write_response(stream, &response) {
        respond(stream, ErrorKind::Runtime, &error.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Format;
    use std::{fs, os::unix::fs::DirBuilderExt};

    const TIMEOUT: Duration = Duration::from_secs(30);
    static GATE: Mutex<()> = Mutex::new(());

    fn socket(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vd-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        dir.join("s")
    }

    fn cleanup(socket: &Path) {
        fs::remove_dir_all(socket.parent().unwrap()).unwrap();
    }

    fn analyze(root: &str) -> Request {
        Request::Analyze(Analyze {
            root: PathBuf::from(root),
            format: Format::Json,
            coverage: false,
            threads: None,
        })
    }

    fn handler(request: &Analyze) -> Result<String, AnalyzeError> {
        match request.root.to_str() {
            Some("/panic") => panic!("handler panic under test"),
            Some("/gate") => drop(GATE.lock().unwrap()),
            _ => {}
        }
        Ok("done".to_owned())
    }

    #[test]
    fn a_panicking_request_gets_a_runtime_error_and_the_daemon_keeps_serving() {
        let path = socket("panic");
        let config = Config {
            workers: 1,
            ..Config::default()
        };
        let daemon = serve_with(&path, config, handler).unwrap();
        for _ in 0..2 {
            assert_eq!(
                crate::request(&path, &analyze("/panic"), TIMEOUT).unwrap(),
                Response::Err {
                    kind: ErrorKind::Runtime,
                    message: "internal error: the analysis panicked".to_owned(),
                }
            );
        }
        assert_eq!(
            crate::request(&path, &analyze("/fine"), TIMEOUT).unwrap(),
            Response::Ok(b"done".to_vec())
        );
        daemon.shutdown();
        cleanup(&path);
    }

    #[test]
    fn connections_over_the_pending_limit_are_refused_and_the_slot_is_reused() {
        let path = socket("busy");
        let config = Config {
            workers: 1,
            max_pending: 1,
            ..Config::default()
        };
        let daemon = serve_with(&path, config, handler).unwrap();
        let gate = GATE.lock().unwrap();
        let mut first = UnixStream::connect(&path).unwrap();
        protocol::write_request(&mut first, &analyze("/gate")).unwrap();
        // The first connection holds the only slot until the gate opens. The second
        // is answered without having sent anything.
        let mut second = UnixStream::connect(&path).unwrap();
        assert_eq!(
            protocol::read_response(&mut second).unwrap(),
            Response::Err {
                kind: ErrorKind::Runtime,
                message: "daemon is busy".to_owned(),
            }
        );
        drop(gate);
        assert_eq!(
            protocol::read_response(&mut first).unwrap(),
            Response::Ok(b"done".to_vec())
        );
        // The worker releases the slot just after it answers, so a retry may still be
        // refused for a moment; it must succeed once the slot is free.
        let retried = (0..500).any(|_| {
            thread::sleep(Duration::from_millis(10));
            crate::request(&path, &analyze("/fine"), TIMEOUT).unwrap()
                == Response::Ok(b"done".to_vec())
        });
        assert!(retried);
        daemon.shutdown();
        cleanup(&path);
    }

    #[test]
    fn a_zero_in_the_config_is_refused_before_anything_is_created() {
        let path = socket("config");
        for config in [
            Config {
                workers: 0,
                ..Config::default()
            },
            Config {
                max_pending: 0,
                ..Config::default()
            },
            Config {
                io_timeout: Duration::ZERO,
                ..Config::default()
            },
        ] {
            assert!(matches!(serve(&path, config), Err(ServeError::Config)));
        }
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 0);
        cleanup(&path);
    }
}
