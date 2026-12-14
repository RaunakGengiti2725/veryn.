//! The resident process: an accept thread and a fixed set of worker threads.

use std::{
    io::{self, Read},
    net::Shutdown,
    os::unix::net::UnixStream,
    panic::{self, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::{
    analysis::{self, AnalyzeError},
    protocol::{self, Analyze, ErrorKind, FrameError, MAX_REQUEST_BYTES, Request, Response},
    socket::{Bound, ServeError},
};

/// The accept thread's rest when nothing is waiting. It adds up to this much to a
/// request's latency, wakes an idle daemon 100 times a second, and is how late a
/// deadline or a shutdown can be noticed.
const POLL: Duration = Duration::from_millis(10);
/// Ceilings that keep `now + io_timeout` and the up-front allocations total.
const MAX_WORKERS: usize = 1024;
const MAX_PENDING: usize = 1024;
const MAX_IO_TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);
const STOPPING: &str = "daemon is shutting down";

/// Limits of one daemon. `serve` refuses a zero, and absurdly large values.
#[derive(Clone, Debug)]
pub struct Config {
    /// Threads that serve connections, and so the most analyses that run at once.
    pub workers: usize,
    /// Connections that may wait for a worker. One more is closed unanswered.
    pub max_pending: usize,
    /// Longest a peer may take to send its whole request, and again to take its whole
    /// response. A peer that trickles bytes is cut off as surely as a silent one.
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

/// A worker's connection, when its current read or write must be over, and how to
/// end it. std can bound one wait on a socket but not a whole read or write, so the
/// accept thread shuts the connection down when the time has passed.
type Watch = Mutex<Option<(UnixStream, Instant, Shutdown)>>;

struct Shared {
    path: PathBuf,
    config: Config,
    handler: Handler,
    max_response: u32,
    stop: AtomicBool,
    watches: Vec<Arc<Watch>>,
}

impl Shared {
    fn enforce_deadlines(&self) {
        let now = Instant::now();
        for watch in &self.watches {
            let watch = watch.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((stream, deadline, how)) = &*watch
                && *deadline <= now
            {
                let _ = stream.shutdown(*how);
            }
        }
    }
}

/// A running daemon. Dropping it shuts it down.
pub struct Daemon {
    shared: Arc<Shared>,
    accept: Option<JoinHandle<()>>,
}

impl Daemon {
    /// The socket's path, made absolute (not otherwise normalized) at start. For a
    /// daemon started with a relative path it can be too long to connect through.
    pub fn socket_path(&self) -> &Path {
        &self.shared.path
    }

    /// Stops accepting, removes the socket, and joins every thread.
    ///
    /// No analysis starts after this begins: a request not yet read in full, or still
    /// waiting for a worker, is answered "daemon is shutting down". An analysis
    /// already running cannot be cancelled; it is finished and answered. So this takes
    /// the longest analysis in flight plus at most two [`Config::io_timeout`]s.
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
            self.shared.stop.store(true, Ordering::SeqCst);
            let _ = accept.join();
        }
    }
}

/// Binds `socket_path` and starts serving in background threads.
///
/// The socket's directory is created with mode 0700 if missing and refused if it is
/// a symlink, grants anything to group or other, or belongs to another user. The
/// socket file gets mode 0600; a path that holds anything but a socket is refused. A
/// lock file beside it (`<name>.lock`) admits one daemon per path, and with the lock
/// held a socket file left by a dead daemon is replaced. Any process of the same user
/// can send requests, including [`Request::Shutdown`].
///
/// The host process must ignore `SIGPIPE`, as Rust binaries do by default. A request
/// that panics is answered with a runtime error; a stack overflow in the analysis
/// aborts the process. A process killed by a signal leaves its socket and lock file
/// behind, and the next `serve` on the path recovers.
pub fn serve(socket_path: &Path, config: Config) -> Result<Daemon, ServeError> {
    serve_with(
        socket_path,
        config,
        analysis::document,
        protocol::MAX_RESPONSE_BYTES,
    )
}

/// `serve` with the analysis and the response cap replaced, for tests.
fn serve_with(
    socket_path: &Path,
    config: Config,
    handler: Handler,
    max_response: u32,
) -> Result<Daemon, ServeError> {
    if !(1..=MAX_WORKERS).contains(&config.workers)
        || !(1..=MAX_PENDING).contains(&config.max_pending)
        || config.io_timeout.is_zero()
        || config.io_timeout > MAX_IO_TIMEOUT
    {
        return Err(ServeError::Config);
    }
    let bound = Bound::bind(socket_path)?;
    // Polled, so that stopping needs only the flag: a wake-up connection fails once
    // the socket file is gone.
    bound.listener.set_nonblocking(true)?;
    let (sender, receiver) = mpsc::sync_channel(config.max_pending);
    let receiver = Arc::new(Mutex::new(receiver));
    let shared = Arc::new(Shared {
        path: bound.path().to_owned(),
        watches: (0..config.workers).map(|_| Arc::default()).collect(),
        config,
        handler,
        max_response,
        stop: AtomicBool::new(false),
    });
    let mut workers = Vec::new();
    for watch in &shared.watches {
        let (shared, watch, receiver) = (
            Arc::clone(&shared),
            Arc::clone(watch),
            Arc::clone(&receiver),
        );
        // If a spawn fails, `sender` is dropped and the workers already started exit.
        workers.push(
            thread::Builder::new()
                .name("veryn-daemon-worker".to_owned())
                .spawn(move || work(&shared, &watch, &receiver))?,
        );
    }
    let accept = {
        let shared = Arc::clone(&shared);
        thread::Builder::new()
            .name("veryn-daemon-accept".to_owned())
            .spawn(move || accept(bound, &shared, sender, workers))?
    };
    Ok(Daemon {
        shared,
        accept: Some(accept),
    })
}

fn accept(
    bound: Bound,
    shared: &Shared,
    sender: SyncSender<UnixStream>,
    workers: Vec<JoinHandle<()>>,
) {
    while !shared.stop.load(Ordering::SeqCst) {
        shared.enforce_deadlines();
        match bound.listener.accept() {
            // On macOS the stream inherits the listener's non-blocking mode.
            Ok((stream, _)) => {
                if stream.set_nonblocking(false).is_ok()
                    && let Err(TrySendError::Disconnected(_)) = sender.try_send(stream)
                {
                    break;
                }
                // A full queue drops the stream: the client sees the daemon hang up.
            }
            Err(_) => thread::sleep(POLL),
        }
    }
    // New clients are turned away first; the lock inside `bound` is held, and slow
    // peers keep their deadlines, until the last worker is done.
    bound.remove();
    drop(sender);
    while workers.iter().any(|worker| !worker.is_finished()) {
        shared.enforce_deadlines();
        thread::sleep(POLL);
    }
    for worker in workers {
        let _ = worker.join();
    }
}

fn work(shared: &Shared, watch: &Watch, receiver: &Mutex<Receiver<UnixStream>>) {
    loop {
        let next = match receiver.lock() {
            Ok(queue) => queue.recv(),
            Err(_) => return,
        };
        let Ok(stream) = next else {
            return;
        };
        if shared.stop.load(Ordering::SeqCst) {
            // Unwatched: a frame this small fits a fresh socket's send buffer.
            respond(&stream, ErrorKind::Runtime, STOPPING);
        } else {
            serve_connection(shared, watch, &stream);
        }
    }
}

/// Runs one read or write `phase` on `stream` with [`Config::io_timeout`] to finish
/// in; past that the accept thread ends it with `how`. Also says whether time ran out.
fn timed<T>(
    shared: &Shared,
    watch: &Watch,
    stream: &UnixStream,
    how: Shutdown,
    phase: impl FnOnce() -> T,
) -> io::Result<(T, bool)> {
    let deadline = Instant::now() + shared.config.io_timeout;
    let set = |value| *watch.lock().unwrap_or_else(PoisonError::into_inner) = value;
    set(Some((stream.try_clone()?, deadline, how)));
    let done = phase();
    set(None);
    Ok((done, Instant::now() >= deadline))
}

fn respond(mut stream: &UnixStream, kind: ErrorKind, message: &str) {
    let response = Response::Err {
        kind,
        message: message.to_owned(),
    };
    let _ = protocol::write_response(&mut stream, &response);
}

fn serve_connection(shared: &Shared, watch: &Watch, mut stream: &UnixStream) {
    // Only the read side is shut at the deadline, so the peer can still be told why.
    let Ok((request, late)) = timed(shared, watch, stream, Shutdown::Read, || {
        protocol::read_request(&mut stream)
    }) else {
        return;
    };
    let answer = |kind, message: &str| {
        let _ = timed(shared, watch, stream, Shutdown::Both, || {
            respond(stream, kind, message);
        });
    };
    let analyze = match request {
        Ok(Request::Analyze(analyze)) => analyze,
        Ok(Request::Shutdown) => {
            let _ = timed(shared, watch, stream, Shutdown::Both, || {
                protocol::write_response(&mut stream, &Response::Ok(Vec::new()))
            });
            shared.stop.store(true, Ordering::SeqCst);
            return;
        }
        Err(error) => {
            let message = if late {
                "timed out waiting for the request".to_owned()
            } else {
                error.to_string()
            };
            // Closing with input unread can reset the connection and lose the answer:
            // finish our side, then let the peer finish its own.
            let _ = timed(shared, watch, stream, Shutdown::Both, || {
                respond(stream, ErrorKind::Protocol, &message);
                let _ = stream.shutdown(Shutdown::Write);
                let _ = io::copy(&mut stream.take(MAX_REQUEST_BYTES.into()), &mut io::sink());
            });
            return;
        }
    };
    // The request may have taken until after shutdown began to arrive.
    if shared.stop.load(Ordering::SeqCst) {
        answer(ErrorKind::Runtime, STOPPING);
        return;
    }
    // A resident process must outlive a request that panics; requests share no state.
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
    let written = timed(shared, watch, stream, Shutdown::Both, || {
        protocol::write_response_capped(&mut stream, &response, shared.max_response)
    });
    // Nothing was written for a document over the cap, so the peer can still be told.
    if let Ok((Err(error @ FrameError::TooLarge { .. }), _)) = written {
        answer(ErrorKind::Runtime, &error.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Format;
    use std::{
        fs,
        io::Write,
        os::unix::fs::DirBuilderExt,
        sync::{MutexGuard, atomic::AtomicUsize},
    };

    const TIMEOUT: Duration = Duration::from_secs(30);
    const CAP: u32 = protocol::MAX_RESPONSE_BYTES;
    const BIG: usize = 8 << 20;
    const HUGE: usize = 64 << 20;
    /// Held by a test to keep a `/gate` request inside the handler. Tests that use it
    /// run one at a time, since each holds it for its whole body.
    static GATE: Mutex<()> = Mutex::new(());
    /// How many `/gate` and `/count` requests have reached the handler.
    static ENTERED: AtomicUsize = AtomicUsize::new(0);
    static COUNTED: AtomicUsize = AtomicUsize::new(0);

    fn gate() -> MutexGuard<'static, ()> {
        GATE.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A private directory for one test's socket, removed even when the test fails.
    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("vd-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
            Self(dir)
        }

        fn socket(&self) -> PathBuf {
            self.0.join("s")
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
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
            Some("/gate") => {
                ENTERED.fetch_add(1, Ordering::SeqCst);
                drop(gate());
            }
            Some("/count") => {
                COUNTED.fetch_add(1, Ordering::SeqCst);
            }
            Some("/big") => return Ok("x".repeat(BIG)),
            Some("/huge") => return Ok("x".repeat(HUGE)),
            _ => {}
        }
        Ok("done".to_owned())
    }

    fn start(dir: &Dir, config: Config) -> Daemon {
        serve_with(&dir.socket(), config, handler, CAP).unwrap()
    }

    fn ask(path: &Path, root: &str) -> Response {
        crate::request(path, &analyze(root), TIMEOUT).unwrap()
    }

    fn done() -> Response {
        Response::Ok(b"done".to_vec())
    }

    fn stopping() -> Response {
        Response::Err {
            kind: ErrorKind::Runtime,
            message: STOPPING.to_owned(),
        }
    }

    /// Every read in these tests is bounded, so a regression fails its own test
    /// instead of hanging the run.
    fn connect(path: &Path) -> UnixStream {
        let stream = UnixStream::connect(path).unwrap();
        stream.set_read_timeout(Some(TIMEOUT)).unwrap();
        stream
    }

    fn eventually(what: &str, mut done: impl FnMut() -> bool) {
        let started = Instant::now();
        while !done() {
            assert!(
                started.elapsed() < TIMEOUT,
                "timed out waiting until {what}"
            );
            thread::sleep(Duration::from_millis(2));
        }
    }

    /// Sends a `/gate` request and returns once a worker is inside the handler.
    fn gated_request(path: &Path) -> UnixStream {
        let before = ENTERED.load(Ordering::SeqCst);
        let mut stream = connect(path);
        protocol::write_request(&mut stream, &analyze("/gate")).unwrap();
        eventually("the gated request is in flight", || {
            ENTERED.load(Ordering::SeqCst) > before
        });
        stream
    }

    /// Runs `finish` on its own thread; the receiver hears when it has returned.
    fn in_background(finish: impl FnOnce() + Send + 'static) -> Receiver<()> {
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            finish();
            let _ = sender.send(());
        });
        receiver
    }

    /// Shuts down, failing the test instead of hanging the run if that never ends.
    fn stop(daemon: Daemon) {
        in_background(move || daemon.shutdown())
            .recv_timeout(TIMEOUT)
            .expect("the daemon did not stop");
    }

    #[test]
    fn a_panicking_request_gets_a_runtime_error_and_the_daemon_keeps_serving() {
        let dir = Dir::new("panic");
        let path = dir.socket();
        let config = Config {
            workers: 1,
            ..Config::default()
        };
        let daemon = start(&dir, config);
        for _ in 0..2 {
            assert_eq!(
                ask(&path, "/panic"),
                Response::Err {
                    kind: ErrorKind::Runtime,
                    message: "internal error: the analysis panicked".to_owned(),
                }
            );
        }
        assert_eq!(ask(&path, "/fine"), done());
        stop(daemon);
    }

    #[test]
    fn config_values_out_of_range_are_refused_before_anything_is_created() {
        let dir = Dir::new("config");
        let base = Config::default;
        for config in [
            Config {
                workers: 0,
                ..base()
            },
            Config {
                workers: MAX_WORKERS + 1,
                ..base()
            },
            Config {
                workers: usize::MAX,
                ..base()
            },
            Config {
                max_pending: 0,
                ..base()
            },
            Config {
                max_pending: MAX_PENDING + 1,
                ..base()
            },
            Config {
                max_pending: usize::MAX,
                ..base()
            },
            Config {
                io_timeout: Duration::ZERO,
                ..base()
            },
            Config {
                io_timeout: MAX_IO_TIMEOUT + Duration::from_nanos(1),
                ..base()
            },
            Config {
                io_timeout: Duration::MAX,
                ..base()
            },
        ] {
            assert!(matches!(
                serve(&dir.socket(), config),
                Err(ServeError::Config)
            ));
        }
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);

        // The largest queue and timeout that are accepted work. (A thousand worker
        // threads are allowed too, but not started here.)
        let config = Config {
            max_pending: MAX_PENDING,
            io_timeout: MAX_IO_TIMEOUT,
            ..base()
        };
        let daemon = start(&dir, config);
        assert_eq!(ask(&dir.socket(), "/fine"), done());
        stop(daemon);
    }

    #[test]
    fn a_connection_beyond_the_queue_is_closed_unanswered() {
        let dir = Dir::new("full");
        let path = dir.socket();
        let config = Config {
            workers: 1,
            max_pending: 1,
            ..Config::default()
        };
        let daemon = start(&dir, config);
        let gate = gate();
        // One in the worker, one in the queue. Accepting is in order, so the third
        // finds the queue full.
        let mut in_flight = gated_request(&path);
        let mut queued = connect(&path);
        protocol::write_request(&mut queued, &analyze("/fine")).unwrap();
        let mut third = connect(&path);
        // Hung up on, not left waiting: a read that ran into the client's own timeout
        // would mean the connection had been queued after all.
        match protocol::read_response(&mut third) {
            Err(FrameError::Io(error)) => assert!(
                !matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ),
                "{error}"
            ),
            other => panic!("{other:?}"),
        }
        drop(gate);
        assert_eq!(protocol::read_response(&mut in_flight).unwrap(), done());
        assert_eq!(protocol::read_response(&mut queued).unwrap(), done());
        // Overflowing the queue turned one client away; the daemon goes on serving.
        assert_eq!(ask(&path, "/fine"), done());
        stop(daemon);
    }

    #[test]
    fn shutdown_answers_the_request_in_flight_and_refuses_the_queued_one() {
        let dir = Dir::new("queued");
        let path = dir.socket();
        let config = Config {
            workers: 1,
            ..Config::default()
        };
        let daemon = start(&dir, config);
        let gate = gate();
        let mut in_flight = gated_request(&path);
        let mut queued = connect(&path);
        protocol::write_request(&mut queued, &analyze("/count")).unwrap();
        let before = COUNTED.load(Ordering::SeqCst);

        let stopped = in_background(move || daemon.shutdown());
        eventually("shutdown has begun", || !path.exists());
        // It cannot finish while a request is in flight.
        assert!(stopped.recv_timeout(Duration::from_millis(200)).is_err());
        drop(gate);

        assert_eq!(protocol::read_response(&mut in_flight).unwrap(), done());
        // The queued one is told so, unread; Linux may turn that into a reset, and so
        // may a connection the daemon had not accepted yet. Never a document.
        match protocol::read_response(&mut queued) {
            Ok(response) => assert_eq!(response, stopping()),
            Err(FrameError::Io(_)) => {}
            Err(other) => panic!("{other:?}"),
        }
        stopped.recv_timeout(TIMEOUT).unwrap();
        assert_eq!(COUNTED.load(Ordering::SeqCst), before);
    }

    #[test]
    fn wait_returns_only_after_every_worker_has_finished() {
        let dir = Dir::new("join");
        let path = dir.socket();
        let config = Config {
            workers: 2,
            ..Config::default()
        };
        let daemon = start(&dir, config);
        let gate = gate();
        let mut in_flight = gated_request(&path);
        // The second worker takes the shutdown request while the first is gated.
        assert_eq!(
            crate::request(&path, &Request::Shutdown, TIMEOUT).unwrap(),
            Response::Ok(Vec::new())
        );
        let waited = in_background(move || daemon.wait());
        eventually("the socket is removed", || !path.exists());
        // A `wait` that did not join the workers would return here.
        assert!(waited.recv_timeout(Duration::from_millis(200)).is_err());
        drop(gate);
        assert_eq!(protocol::read_response(&mut in_flight).unwrap(), done());
        waited.recv_timeout(TIMEOUT).unwrap();
    }

    #[test]
    fn a_request_completed_after_shutdown_began_is_refused_without_analysis() {
        let dir = Dir::new("late");
        let path = dir.socket();
        let daemon = start(&dir, Config::default());
        let mut bytes = Vec::new();
        protocol::write_request(&mut bytes, &analyze("/count")).unwrap();
        let (head, tail) = bytes.split_at(bytes.len() / 2);
        let before = COUNTED.load(Ordering::SeqCst);

        // A worker is reading this request when shutdown begins. (If the daemon had
        // not accepted it yet, the second write or the read fails instead.)
        let mut stream = connect(&path);
        stream.write_all(head).unwrap();
        thread::sleep(POLL * 10);
        let stopped = in_background(move || daemon.shutdown());
        eventually("shutdown has begun", || !path.exists());
        stream.write_all(tail).unwrap();

        assert_eq!(protocol::read_response(&mut stream).unwrap(), stopping());
        stopped.recv_timeout(TIMEOUT).unwrap();
        assert_eq!(COUNTED.load(Ordering::SeqCst), before);
    }

    #[test]
    fn a_shutdown_request_from_a_peer_that_left_at_once_is_still_acted_on() {
        let dir = Dir::new("left");
        let path = dir.socket();
        let daemon = start(&dir, Config::default());
        let mut stream = connect(&path);
        protocol::write_request(&mut stream, &Request::Shutdown).unwrap();
        drop(stream);
        in_background(move || daemon.wait())
            .recv_timeout(TIMEOUT)
            .expect("the daemon did not stop");
        assert!(!path.exists());
    }

    #[test]
    fn a_document_over_the_response_cap_gets_a_typed_error_instead() {
        let dir = Dir::new("cap");
        let path = dir.socket();
        let daemon = serve_with(&path, Config::default(), handler, 4).unwrap();
        // "done" is exactly at the cap; the big document is over it.
        assert_eq!(ask(&path, "/fine"), done());
        assert_eq!(
            ask(&path, "/big"),
            Response::Err {
                kind: ErrorKind::Runtime,
                message: format!("frame of {BIG} bytes exceeds the 4-byte limit"),
            }
        );
        stop(daemon);
    }

    /// After an error answer the daemon finishes its side at once and keeps
    /// listening, so the answer is not lost to a reset: the stream ends long before
    /// the drain does, and a write still succeeds.
    #[test]
    fn an_error_answer_ends_the_stream_before_the_daemon_hangs_up() {
        let dir = Dir::new("halfclose");
        let path = dir.socket();
        let config = Config {
            io_timeout: Duration::from_secs(120),
            ..Config::default()
        };
        let daemon = start(&dir, config);
        let mut stream = connect(&path);
        stream.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
        assert!(matches!(
            protocol::read_response(&mut stream).unwrap(),
            Response::Err {
                kind: ErrorKind::Protocol,
                ..
            }
        ));
        // Without the half-close the stream would end only with the drain, two
        // minutes on; this read gives up after `TIMEOUT`.
        assert_eq!(stream.read(&mut [0]).unwrap(), 0);
        stream.write_all(&[0]).unwrap();
        drop(stream);
        stop(daemon);
    }

    #[test]
    fn a_large_document_arrives_whole() {
        let dir = Dir::new("huge");
        let path = dir.socket();
        let config = Config {
            io_timeout: Duration::from_secs(15),
            ..Config::default()
        };
        let daemon = start(&dir, config);
        let Response::Ok(document) = ask(&path, "/huge") else {
            panic!("no document");
        };
        assert_eq!(document.len(), HUGE);
        stop(daemon);
    }

    const IO_TIMEOUT: Duration = Duration::from_millis(250);
    /// Generous for a loaded machine, and far below the minute the slow peers below
    /// would take if only each read or write were timed.
    const BOUND: Duration = Duration::from_secs(15);
    const STEP: Duration = Duration::from_millis(50);

    fn slow_config() -> Config {
        Config {
            workers: 1,
            io_timeout: IO_TIMEOUT,
            ..Config::default()
        }
    }

    /// Promises a 1,000-byte request and sends it one byte per [`STEP`], always
    /// inside the timeout of any single read. Returns once the daemon hangs up.
    fn trickling_writer(path: &Path) -> (UnixStream, JoinHandle<()>) {
        let stream = connect(path);
        let mut writer = stream.try_clone().unwrap();
        let mut header = b"VRYN".to_vec();
        header.extend_from_slice(&protocol::VERSION.to_le_bytes());
        header.push(1);
        header.extend_from_slice(&1000_u32.to_le_bytes());
        writer.write_all(&header).unwrap();
        let peer = thread::spawn(move || {
            for _ in 0..1000 {
                thread::sleep(STEP);
                if writer.write_all(&[0]).is_err() {
                    return;
                }
            }
        });
        (stream, peer)
    }

    /// Asks for the 8 MiB document and takes it one byte per [`STEP`] for up to a
    /// minute, or until told to stop. Then takes whatever is left at full speed and
    /// returns how many bytes the daemon sent in all.
    fn slow_reader(path: &Path) -> (Arc<AtomicBool>, JoinHandle<usize>) {
        let mut reader = connect(path);
        protocol::write_request(&mut reader, &analyze("/big")).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let peer = thread::spawn(move || {
            let mut taken = 0;
            while taken < 1200
                && !stopped.load(Ordering::SeqCst)
                && matches!(reader.read(&mut [0]), Ok(1))
            {
                taken += 1;
                thread::sleep(STEP);
            }
            let mut rest = Vec::new();
            let _ = reader.read_to_end(&mut rest);
            taken + rest.len()
        });
        (stop, peer)
    }

    #[test]
    fn a_trickling_writer_is_cut_off_at_the_deadline() {
        let dir = Dir::new("trickle");
        let path = dir.socket();
        let daemon = start(&dir, slow_config());

        let started = Instant::now();
        let (mut stream, peer) = trickling_writer(&path);
        // An honest request queued behind it on the only worker is not held up.
        assert_eq!(ask(&path, "/fine"), done());
        assert!(started.elapsed() < BOUND, "{:?}", started.elapsed());
        // The trickler was told why, in words that do not depend on the platform.
        assert_eq!(
            protocol::read_response(&mut stream).unwrap(),
            Response::Err {
                kind: ErrorKind::Protocol,
                message: "timed out waiting for the request".to_owned(),
            }
        );
        peer.join().unwrap();

        // Nor does one delay shutdown.
        let (_stream, peer) = trickling_writer(&path);
        thread::sleep(STEP);
        let started = Instant::now();
        stop(daemon);
        assert!(started.elapsed() < BOUND, "{:?}", started.elapsed());
        peer.join().unwrap();
    }

    #[test]
    fn a_slow_reader_is_cut_off_at_the_deadline() {
        let dir = Dir::new("slowread");
        let path = dir.socket();
        let daemon = start(&dir, slow_config());

        let started = Instant::now();
        let (first_stop, first) = slow_reader(&path);
        assert_eq!(ask(&path, "/fine"), done());
        assert!(started.elapsed() < BOUND, "{:?}", started.elapsed());

        let (second_stop, second) = slow_reader(&path);
        thread::sleep(STEP);
        let started = Instant::now();
        stop(daemon);
        assert!(started.elapsed() < BOUND, "{:?}", started.elapsed());

        // Both were hung up on part-way: neither was sent the whole document.
        first_stop.store(true, Ordering::SeqCst);
        second_stop.store(true, Ordering::SeqCst);
        assert!(first.join().unwrap() < BIG);
        assert!(second.join().unwrap() < BIG);
    }
}
