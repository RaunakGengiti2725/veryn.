//! The resident process: an accept thread and a fixed set of worker threads.

use std::{
    io::{self, Read, Write},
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
    time::{Duration, Instant},
};

use crate::{
    analysis::{self, AnalyzeError},
    protocol::{self, Analyze, ErrorKind, FrameError, MAX_REQUEST_BYTES, Request, Response},
    socket::{Bound, ServeError},
};

/// How the accept thread rests when no connection is waiting (or `accept` failed, on
/// descriptor exhaustion, say). While a request is being served, and for
/// [`ACCEPT_LINGER`] after the last connection, it looks again every `ACCEPT_BUSY`.
/// After that it is idle: the rest doubles up to `ACCEPT_IDLE`, fifty wake-ups a
/// second. `ACCEPT_IDLE` is also the most a shutdown waits for this thread.
///
/// What polling costs, measured on an 8-core arm64 Mac (release build, 50 requests
/// for a three-file project): one after another, 1.5 ms each, the same as a blocking
/// accept; after 100 ms of quiet, 1.6 ms. A request arriving after more than
/// `ACCEPT_LINGER` of quiet waits up to `ACCEPT_IDLE` more. While requests are in
/// flight the thread makes about four thousand `accept` calls a second.
///
/// A burst. Connections that arrive during one rest wait in the listen backlog, which
/// std fixes at 128 on macOS (the system maximum on Linux). The kernel refuses the
/// rest with `ConnectionRefused` before the daemon can answer "daemon is busy". A
/// blocking accept loop has the same limit for a large enough burst (300 at once was
/// refused there too); polling makes the limit exact, where a blocking loop could
/// often keep up with a burst of 129 to 256.
const ACCEPT_BUSY: Duration = Duration::from_micros(250);
const ACCEPT_IDLE: Duration = Duration::from_millis(20);
const ACCEPT_LINGER: Duration = Duration::from_millis(500);
/// How long a peer that is turned away unread (busy, or shutting down) is given to
/// take its short answer. It fits the empty send buffer of a fresh socket.
const BUSY_TIMEOUT: Duration = Duration::from_millis(20);
/// The answer to a request that arrives too late.
const STOPPING: &str = "daemon is shutting down";
/// How long a refused peer gets to finish sending before the connection is closed.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(1);
/// What a write does while the peer's receive buffer is full. A reader that keeps up
/// empties the buffer within microseconds, so the writer first only yields, for up to
/// `WRITE_YIELD`; sleeping there instead cost a 900 KB document 10 to 20 ms and made
/// a gigabyte miss the default deadline. A reader that does not keep up gets pauses
/// that double from the first to the second value of `WRITE_PAUSE`, so a stuck peer
/// costs one `WRITE_YIELD` of CPU per write and nothing after.
const WRITE_YIELD: Duration = Duration::from_micros(500);
const WRITE_PAUSE: (Duration, Duration) = (Duration::from_micros(50), Duration::from_millis(5));
/// The most worker threads, and the longest i/o timeout, a [`Config`] may ask for.
/// Both are far beyond any sensible value; the point of a ceiling is that a deadline
/// can always be computed and a worker list always allocated.
pub const MAX_WORKERS: usize = 1024;
pub const MAX_IO_TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);

/// Limits of one daemon. None may be zero, `workers` may not exceed [`MAX_WORKERS`],
/// and `io_timeout` may not exceed [`MAX_IO_TIMEOUT`]; [`serve`] refuses the rest.
#[derive(Clone, Debug)]
pub struct Config {
    /// Threads that serve connections, and so the most analyses that run at once. Each
    /// analysis also runs its own worker pool of the requested width.
    pub workers: usize,
    /// Connections being served or waiting for a worker. One more is answered with a
    /// runtime error at once instead of queueing without bound.
    pub max_pending: usize,
    /// Longest a peer may take to send its whole request, and again to take its whole
    /// response. Each is one deadline for the phase, not a wait per read or write, so a
    /// peer that trickles bytes is cut off as surely as a silent one. A peer costs a
    /// worker at most this long twice, plus the analysis in between.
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
    max_response: u32,
    stop: AtomicBool,
    pending: AtomicUsize,
    /// How often the accept thread has rested. Read by a test that it does not spin.
    rests: AtomicUsize,
}

/// A running daemon. Dropping it shuts it down.
pub struct Daemon {
    shared: Arc<Shared>,
    accept: Option<JoinHandle<()>>,
}

impl Daemon {
    /// The socket's path, made absolute when the daemon started (not otherwise
    /// normalized). For a daemon started with a relative path this can be longer
    /// than a socket address allows; clients then connect by the relative path.
    pub fn socket_path(&self) -> &Path {
        &self.shared.path
    }

    /// Stops accepting, removes the socket, and joins every thread.
    ///
    /// No analysis starts after shutdown has begun. An analysis already running is
    /// finished and answered in full. A connection whose request has not been read in
    /// full by then, or that is still waiting for a worker, is answered with a runtime
    /// error, "daemon is shutting down". (A waiting connection is answered before its
    /// request is read; on Linux that can reach the client as a reset instead.)
    ///
    /// How long this takes. An analysis in flight cannot be cancelled, so: the longest
    /// one, plus at most [`Config::io_timeout`] for its response to be taken. A peer
    /// that is still sending its request holds a worker for at most `io_timeout`, and
    /// if what it sent is refused, for a drain of at most one second more (less when
    /// `io_timeout` is shorter). Nothing else delays it: the stop is a flag the accept
    /// thread polls, so it does not depend on the socket file still existing or on a
    /// connection getting through.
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
/// Socket rules. The socket's directory is created with mode 0700 if missing and
/// refused if it exists with any group or other permission, is a symlink, or belongs to
/// another user. The socket file gets mode 0600. A path that is a symlink or anything
/// but a socket is refused. A lock file beside the socket (`<name>.lock`, a regular
/// file, never opened through a symlink) admits one daemon per path; with the lock
/// held, a socket file that refuses several connections in a row is a crashed
/// daemon's and is replaced. The socket is removed on shutdown. Any process of
/// the same user can send requests, including [`Request::Shutdown`].
///
/// The host process must ignore `SIGPIPE`, as every Rust binary does by default;
/// otherwise a client that disconnects before its response would kill the daemon.
///
/// What this cannot survive. A request that panics is answered with a runtime error,
/// but a stack overflow inside the analysis aborts the whole process, as it would the
/// CLI. The library installs no signal handlers: a process killed by a signal
/// (`SIGTERM` included, unless the host handles it and calls [`Daemon::shutdown`])
/// leaves its socket and lock file behind. The kernel releases the lock with the
/// process, so the next `serve` on the path finds a stale socket and replaces it.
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
    // The ceilings keep every later computation total: a deadline is `now + timeout`,
    // and the worker list is allocated up front. `max_pending` is only compared.
    if config.workers == 0
        || config.workers > MAX_WORKERS
        || config.max_pending == 0
        || config.io_timeout.is_zero()
        || config.io_timeout > MAX_IO_TIMEOUT
    {
        return Err(ServeError::Config);
    }
    let bound = Bound::bind(socket_path)?;
    // The accept thread polls instead of blocking, so that stopping it needs nothing
    // but the flag. A wake-up connection would fail once the socket file is unlinked
    // or the process has changed directory under a relative path, and shutdown would
    // then never return; it could also reach a successor daemon on the same path.
    bound.listener.set_nonblocking(true)?;
    let workers = config.workers;
    let shared = Arc::new(Shared {
        path: bound.path().to_owned(),
        config,
        handler,
        max_response,
        stop: AtomicBool::new(false),
        pending: AtomicUsize::new(0),
        rests: AtomicUsize::new(0),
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
    let mut rest = ACCEPT_BUSY;
    let mut last = Instant::now();
    loop {
        // Read on every pass, with or without a connection: a steady stream of
        // connections must not keep a shutdown waiting.
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }
        let Ok((stream, _)) = bound.listener.accept() else {
            // Back off only once nothing is in flight and nothing has come for a
            // while. Otherwise the next request, which usually follows the answer to
            // this one, would wait out a long rest.
            let quiet =
                shared.pending.load(Ordering::SeqCst) == 0 && last.elapsed() > ACCEPT_LINGER;
            rest = if quiet {
                (rest * 2).min(ACCEPT_IDLE)
            } else {
                ACCEPT_BUSY
            };
            shared.rests.fetch_add(1, Ordering::Relaxed);
            thread::sleep(rest);
            continue;
        };
        // No rest between connections: everything waiting is taken before the next.
        // (On the BSDs and macOS the stream inherits the listener's non-blocking mode;
        // `Timed` sets the mode it needs before every read and write.)
        last = Instant::now();
        rest = ACCEPT_BUSY;
        if shared.pending.fetch_add(1, Ordering::SeqCst) >= shared.config.max_pending {
            shared.pending.fetch_sub(1, Ordering::SeqCst);
            // A frame this small fits the empty send buffer of a fresh socket, so the
            // accept thread does not wait on the peer here.
            respond(&stream, BUSY_TIMEOUT, ErrorKind::Runtime, "daemon is busy");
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
        let Ok(stream) = next else {
            return;
        };
        if shared.stop.load(Ordering::SeqCst) {
            respond(&stream, BUSY_TIMEOUT, ErrorKind::Runtime, STOPPING);
        } else {
            serve_connection(shared, &stream);
        }
        shared.pending.fetch_sub(1, Ordering::SeqCst);
    }
}

/// One phase of a connection, bounded as a whole. Socket timeouts apply to each wait
/// inside a read or write, so on their own they never fire against a peer that moves
/// one byte just inside the limit.
///
/// A read returns as soon as any byte arrives, so giving each read only what is left
/// of the phase is enough. A write is different: the kernel keeps a blocked write
/// asleep, restarting its timeout, for as long as the peer keeps taking a byte now and
/// then. Writes are therefore non-blocking, with a short pause while the peer's buffer
/// is full, and the deadline is checked between attempts.
struct Timed<'a> {
    stream: &'a UnixStream,
    deadline: Instant,
}

impl<'a> Timed<'a> {
    fn new(stream: &'a UnixStream, limit: Duration) -> Self {
        Self {
            stream,
            deadline: Instant::now() + limit,
        }
    }

    fn remaining(&self) -> io::Result<Duration> {
        match self.deadline.saturating_duration_since(Instant::now()) {
            Duration::ZERO => Err(io::ErrorKind::TimedOut.into()),
            left => Ok(left),
        }
    }
}

impl Read for Timed<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let left = self.remaining()?;
        let blocking = self
            .stream
            .set_nonblocking(false)
            .and_then(|()| self.stream.set_read_timeout(Some(left)));
        if blocking.is_err() {
            // macOS refuses socket options once the peer has hung up. Whatever the
            // peer sent before leaving is still buffered, and a request that arrived
            // whole must not be lost to that. Without a timeout the read must not
            // block: it returns what is there, or the end of the stream.
            self.stream.set_nonblocking(true)?;
        }
        self.stream.read(buffer)
    }
}

impl Write for Timed<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.stream.set_nonblocking(true)?;
        let mut pause = WRITE_PAUSE.0;
        let mut blocked_since = None;
        loop {
            match self.stream.write(buffer) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                done => return done,
            }
            let left = self.remaining()?;
            let blocked = blocked_since.get_or_insert_with(Instant::now).elapsed();
            match blocked_wait(blocked, pause) {
                None => thread::yield_now(),
                Some(sleep) => {
                    thread::sleep(sleep.min(left));
                    pause = (pause * 2).min(WRITE_PAUSE.1);
                }
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// What a writer does next when the peer's buffer has been full for `blocked`: yield
/// (`None`) while the peer may be about to read, then sleep for `pause`.
fn blocked_wait(blocked: Duration, pause: Duration) -> Option<Duration> {
    (blocked >= WRITE_YIELD).then_some(pause)
}

/// How long a peer whose request was refused is given to finish sending.
fn drain_limit(io_timeout: Duration) -> Duration {
    DRAIN_TIMEOUT.min(io_timeout)
}

fn respond(stream: &UnixStream, limit: Duration, kind: ErrorKind, message: &str) {
    let response = Response::Err {
        kind,
        message: message.to_owned(),
    };
    let _ = protocol::write_response(&mut Timed::new(stream, limit), &response);
}

fn serve_connection(shared: &Shared, stream: &UnixStream) {
    let limit = shared.config.io_timeout;
    let request = match protocol::read_request(&mut Timed::new(stream, limit)) {
        Ok(request) => request,
        Err(error) => {
            // The OS's own words for a timeout differ by platform ("os error 35" on
            // macOS); the peer gets one stable text instead.
            let message = match &error {
                FrameError::Io(io)
                    if matches!(
                        io.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) =>
                {
                    "timed out waiting for the request".to_owned()
                }
                other => other.to_string(),
            };
            respond(stream, limit, ErrorKind::Protocol, &message);
            // Closing a socket that still has unread input can reset the connection
            // and discard the answer before the peer reads it. Finish our side, then
            // let the peer finish its own, within a bound on bytes and time.
            let _ = stream.shutdown(Shutdown::Write);
            let drain = Timed::new(stream, drain_limit(limit));
            let _ = io::copy(&mut drain.take(MAX_REQUEST_BYTES.into()), &mut io::sink());
            return;
        }
    };
    let analyze = match request {
        Request::Shutdown => {
            let _ =
                protocol::write_response(&mut Timed::new(stream, limit), &Response::Ok(Vec::new()));
            shared.stop.store(true, Ordering::SeqCst);
            return;
        }
        Request::Analyze(analyze) => analyze,
    };
    // The request may have taken until after shutdown began to arrive in full.
    if shared.stop.load(Ordering::SeqCst) {
        respond(stream, limit, ErrorKind::Runtime, STOPPING);
        return;
    }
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
    // A peer too slow to take its response is cut off at the deadline and gets a
    // short read; there is nothing more useful to tell it.
    let written = protocol::write_response_capped(
        &mut Timed::new(stream, limit),
        &response,
        shared.max_response,
    );
    // Nothing was written for a document over the cap, so the peer can still be told.
    if let Err(error @ FrameError::TooLarge { .. }) = written {
        respond(stream, limit, ErrorKind::Runtime, &error.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientError, protocol::Format};
    use std::{
        fs,
        os::unix::fs::DirBuilderExt,
        sync::{Barrier, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard},
    };

    const TIMEOUT: Duration = Duration::from_secs(30);
    const CAP: u32 = protocol::MAX_RESPONSE_BYTES;
    /// Held by a test to keep a `/gate` request inside the handler. Tests that use it
    /// run one at a time, since each holds it for its whole body.
    static GATE: Mutex<()> = Mutex::new(());
    /// How many `/gate` requests have reached the handler.
    static ENTERED: AtomicUsize = AtomicUsize::new(0);

    /// Every test holds this for reading, except the one that times a large transfer
    /// against a short deadline: it holds it for writing, and so runs with no other
    /// test of this module competing for the cores.
    static CORES: RwLock<()> = RwLock::new(());

    fn shared_cores() -> RwLockReadGuard<'static, ()> {
        CORES.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn all_cores() -> RwLockWriteGuard<'static, ()> {
        CORES.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// A failed test must not poison the gate for the others.
    fn gate() -> MutexGuard<'static, ()> {
        GATE.lock().unwrap_or_else(PoisonError::into_inner)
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

    /// Shuts down, failing the test instead of hanging the run if that never ends.
    fn stop(daemon: Daemon) {
        in_background(move || daemon.shutdown())
            .recv_timeout(TIMEOUT)
            .expect("the daemon did not stop");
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

    const BIG: usize = 8 << 20;
    const HUGE: usize = 64 << 20;
    /// How many `/count` requests have reached the handler.
    static COUNTED: AtomicUsize = AtomicUsize::new(0);

    fn handler(request: &Analyze) -> Result<String, AnalyzeError> {
        match request.root.to_str() {
            Some("/panic") => panic!("handler panic under test"),
            Some("/gate") => {
                ENTERED.fetch_add(1, Ordering::SeqCst);
                drop(gate());
            }
            Some("/big") => return Ok("x".repeat(BIG)),
            Some("/huge") => return Ok("x".repeat(HUGE)),
            Some("/count") => {
                COUNTED.fetch_add(1, Ordering::SeqCst);
            }
            _ => {}
        }
        Ok("done".to_owned())
    }

    fn done() -> Response {
        Response::Ok(b"done".to_vec())
    }

    #[test]
    fn a_panicking_request_gets_a_runtime_error_and_the_daemon_keeps_serving() {
        let _cores = shared_cores();
        let dir = Dir::new("panic");
        let path = dir.socket();
        let config = Config {
            workers: 1,
            ..Config::default()
        };
        let daemon = serve_with(&path, config, handler, CAP).unwrap();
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
            done()
        );
        stop(daemon);
    }

    #[test]
    fn connections_over_the_pending_limit_are_refused_and_the_slot_is_reused() {
        let _cores = shared_cores();
        let dir = Dir::new("busy");
        let path = dir.socket();
        let config = Config {
            workers: 1,
            max_pending: 1,
            ..Config::default()
        };
        let daemon = serve_with(&path, config, handler, CAP).unwrap();
        let gate = gate();
        let mut first = gated_request(&path);
        // The first connection holds the only slot until the gate opens. The second
        // is answered without having sent anything.
        let mut second = connect(&path);
        assert_eq!(
            protocol::read_response(&mut second).unwrap(),
            Response::Err {
                kind: ErrorKind::Runtime,
                message: "daemon is busy".to_owned(),
            }
        );
        drop(gate);
        assert_eq!(protocol::read_response(&mut first).unwrap(), done());
        // The worker releases the slot just after it answers, so a retry may still be
        // refused for a moment; it must succeed once the slot is free.
        let retried = (0..500).any(|_| {
            thread::sleep(Duration::from_millis(10));
            crate::request(&path, &analyze("/fine"), TIMEOUT).unwrap() == done()
        });
        assert!(retried);
        stop(daemon);
    }

    #[test]
    fn a_zero_in_the_config_is_refused_before_anything_is_created() {
        let _cores = shared_cores();
        let dir = Dir::new("config");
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
            assert!(matches!(
                serve(&dir.socket(), config),
                Err(ServeError::Config)
            ));
        }
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
    }

    #[test]
    fn shutdown_answers_the_request_in_flight_and_closes_queued_ones_unanswered() {
        let _cores = shared_cores();
        let dir = Dir::new("queued");
        let path = dir.socket();
        let config = Config {
            workers: 1,
            ..Config::default()
        };
        let daemon = serve_with(&path, config, handler, CAP).unwrap();
        let gate = gate();
        let mut in_flight = gated_request(&path);
        // The only worker is busy, so this one waits in the queue with its request.
        let mut queued = connect(&path);
        protocol::write_request(&mut queued, &analyze("/fine")).unwrap();
        eventually("both connections are accepted", || {
            daemon.shared.pending.load(Ordering::SeqCst) == 2
        });

        let stopped = in_background(move || daemon.shutdown());
        eventually("shutdown has begun", || !path.exists());
        // It cannot finish while a request is in flight.
        assert!(stopped.recv_timeout(Duration::from_millis(200)).is_err());
        drop(gate);

        assert_eq!(protocol::read_response(&mut in_flight).unwrap(), done());
        // No analysis starts once shutdown has begun: the queued connection is told
        // so. It is answered before its request is read, which Linux may turn into a
        // reset; either way it gets no document.
        match protocol::read_response(&mut queued) {
            Ok(Response::Err { kind, message }) => {
                assert_eq!((kind, message.as_str()), (ErrorKind::Runtime, STOPPING));
            }
            Err(FrameError::Io(error)) => {
                assert_eq!(error.kind(), io::ErrorKind::ConnectionReset);
            }
            other => panic!("{other:?}"),
        }
        stopped.recv_timeout(TIMEOUT).unwrap();
    }

    #[test]
    fn wait_returns_only_after_every_worker_has_finished() {
        let _cores = shared_cores();
        let dir = Dir::new("join");
        let path = dir.socket();
        let config = Config {
            workers: 2,
            ..Config::default()
        };
        let daemon = serve_with(&path, config, handler, CAP).unwrap();
        let gate = gate();
        let mut in_flight = gated_request(&path);
        // The second worker takes the shutdown request while the first is gated.
        assert_eq!(
            crate::request(&path, &Request::Shutdown, TIMEOUT).unwrap(),
            Response::Ok(Vec::new())
        );
        let waited = in_background(move || daemon.wait());
        eventually("the socket is removed", || !path.exists());
        // A `wait` that did not join the workers would return here, with one of them
        // still inside a request.
        assert!(waited.recv_timeout(Duration::from_millis(200)).is_err());
        drop(gate);
        assert_eq!(protocol::read_response(&mut in_flight).unwrap(), done());
        waited.recv_timeout(TIMEOUT).unwrap();
    }

    #[test]
    fn a_document_over_the_response_cap_gets_a_typed_error_instead() {
        let _cores = shared_cores();
        let dir = Dir::new("cap");
        let path = dir.socket();
        let daemon = serve_with(&path, Config::default(), handler, 4).unwrap();
        // "done" is exactly at the cap; the big document is over it.
        assert_eq!(
            crate::request(&path, &analyze("/fine"), TIMEOUT).unwrap(),
            done()
        );
        assert_eq!(
            crate::request(&path, &analyze("/big"), TIMEOUT).unwrap(),
            Response::Err {
                kind: ErrorKind::Runtime,
                message: format!("frame of {BIG} bytes exceeds the 4-byte limit"),
            }
        );
        stop(daemon);
    }

    /// The accept thread polls. Whatever arrives while it rests must still be taken
    /// and answered, as long as it fits the listen backlog (128 on macOS).
    #[test]
    fn a_burst_within_the_backlog_is_answered_and_never_refused() {
        const CLIENTS: usize = 100;
        let _cores = shared_cores();
        let dir = Dir::new("burst");
        let path = dir.socket();
        let config = Config {
            workers: 2,
            max_pending: 4,
            ..Config::default()
        };
        let daemon = serve_with(&path, config, handler, CAP).unwrap();
        let busy = Response::Err {
            kind: ErrorKind::Runtime,
            message: "daemon is busy".to_owned(),
        };
        // Let the accept thread reach its longest rest, then connect all at once.
        thread::sleep(ACCEPT_LINGER + ACCEPT_IDLE * 8);
        let start = Barrier::new(CLIENTS);
        let answers: Vec<_> = thread::scope(|scope| {
            let clients: Vec<_> = (0..CLIENTS)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        crate::request(&path, &analyze("/fine"), TIMEOUT)
                    })
                })
                .collect();
            clients.into_iter().map(|c| c.join().unwrap()).collect()
        });
        let mut served = 0;
        for answer in answers {
            // A connection error here would mean the kernel refused a client.
            let answer = answer.unwrap();
            if answer == done() {
                served += 1;
            } else {
                assert_eq!(answer, busy);
            }
        }
        assert!(served > 0);

        // One after another, nothing is ever turned away. (Each waits about one short
        // rest of the accept thread; no timing is asserted.)
        eventually("the burst's slots are released", || {
            daemon.shared.pending.load(Ordering::SeqCst) == 0
        });
        for _ in 0..50 {
            assert_eq!(
                crate::request(&path, &analyze("/fine"), TIMEOUT).unwrap(),
                done()
            );
        }
        stop(daemon);
    }

    /// The write path must not pause its way through a large document: 64 MiB reach a
    /// reader that keeps up well inside half a second (about 60 ms here, unoptimized).
    /// A write path that sleeps on every full buffer needs longer than the deadline
    /// every time. One transfer in a hundred is slowed past it by the machine, so the
    /// claim is that a transfer can make the deadline, not that each one does.
    #[test]
    fn a_large_document_reaches_a_prompt_reader_whole() {
        let _cores = all_cores();
        let dir = Dir::new("huge");
        let path = dir.socket();
        let config = Config {
            io_timeout: Duration::from_millis(500),
            ..Config::default()
        };
        let daemon = serve_with(&path, config, handler, CAP).unwrap();
        let whole = (0..10).any(|_| {
            match crate::request(&path, &analyze("/huge"), TIMEOUT) {
                Ok(Response::Ok(document)) => {
                    assert_eq!(document.len(), HUGE);
                    true
                }
                // Cut off at the deadline: the stream ends inside the frame.
                Err(ClientError::Frame(FrameError::Io(_))) => false,
                other => panic!("{other:?}"),
            }
        });
        assert!(whole, "64 MiB never arrived within the deadline");
        stop(daemon);
    }

    #[test]
    fn a_request_from_a_peer_that_has_already_left_is_still_acted_on() {
        let _cores = shared_cores();
        let dir = Dir::new("left");
        let path = dir.socket();
        let daemon = serve_with(&path, Config::default(), handler, CAP).unwrap();
        // macOS refuses to set a timeout on a socket whose peer is gone; the request
        // it sent first is in the buffer all the same.
        let mut stream = connect(&path);
        protocol::write_request(&mut stream, &Request::Shutdown).unwrap();
        drop(stream);
        eventually("the daemon has stopped", || !path.exists());
        in_background(move || daemon.wait())
            .recv_timeout(TIMEOUT)
            .unwrap();
    }

    #[test]
    fn a_request_completed_after_shutdown_began_is_refused_without_analysis() {
        let _cores = shared_cores();
        let dir = Dir::new("late");
        let path = dir.socket();
        let daemon = serve_with(&path, Config::default(), handler, CAP).unwrap();
        let mut bytes = Vec::new();
        protocol::write_request(&mut bytes, &analyze("/count")).unwrap();
        let (head, tail) = bytes.split_at(bytes.len() / 2);
        let before = COUNTED.load(Ordering::SeqCst);

        // A worker is reading this request when shutdown begins.
        let mut stream = connect(&path);
        stream.write_all(head).unwrap();
        eventually("the connection is accepted", || {
            daemon.shared.pending.load(Ordering::SeqCst) == 1
        });
        let stopped = in_background(move || daemon.shutdown());
        eventually("shutdown has begun", || !path.exists());
        stream.write_all(tail).unwrap();

        assert_eq!(
            protocol::read_response(&mut stream).unwrap(),
            Response::Err {
                kind: ErrorKind::Runtime,
                message: "daemon is shutting down".to_owned(),
            }
        );
        stopped.recv_timeout(TIMEOUT).unwrap();
        assert_eq!(COUNTED.load(Ordering::SeqCst), before);
    }

    #[test]
    fn config_values_that_would_overflow_are_refused() {
        let _cores = shared_cores();
        let dir = Dir::new("absurd");
        for config in [
            Config {
                io_timeout: Duration::MAX,
                ..Config::default()
            },
            Config {
                io_timeout: MAX_IO_TIMEOUT + Duration::from_nanos(1),
                ..Config::default()
            },
            Config {
                workers: usize::MAX,
                ..Config::default()
            },
            Config {
                workers: MAX_WORKERS + 1,
                ..Config::default()
            },
        ] {
            assert!(matches!(
                serve(&dir.socket(), config),
                Err(ServeError::Config)
            ));
        }
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);

        // The largest values that are accepted work. (Not the most workers: a
        // thousand threads is allowed, not something to start in a test.)
        let config = Config {
            max_pending: usize::MAX,
            io_timeout: MAX_IO_TIMEOUT,
            ..Config::default()
        };
        let daemon = serve_with(&dir.socket(), config, handler, CAP).unwrap();
        assert_eq!(
            crate::request(&dir.socket(), &analyze("/fine"), TIMEOUT).unwrap(),
            done()
        );
        stop(daemon);
    }

    /// A header that promises more than is sent, written at once. The connection
    /// stays open in both directions.
    fn unfinished_request(path: &Path) -> UnixStream {
        let mut stream = connect(path);
        let mut header = b"VRYN".to_vec();
        header.extend_from_slice(&protocol::VERSION.to_le_bytes());
        header.push(1);
        header.extend_from_slice(&1000_u32.to_le_bytes());
        stream.write_all(&header).unwrap();
        stream
    }

    /// How long after connecting the daemon hangs up on a peer that never finishes
    /// its request and keeps its side open: the request deadline, then the drain.
    fn hangs_up_after(io_timeout: Duration) -> Duration {
        let dir = Dir::new(&format!("drain{}", io_timeout.as_millis()));
        let path = dir.socket();
        let config = Config {
            io_timeout,
            ..Config::default()
        };
        let daemon = serve_with(&path, config, handler, CAP).unwrap();
        let started = Instant::now();
        let mut stream = unfinished_request(&path);
        assert!(matches!(
            protocol::read_response(&mut stream).unwrap(),
            Response::Err {
                kind: ErrorKind::Protocol,
                ..
            }
        ));
        // The daemon's side of the stream is finished with the answer...
        assert_eq!(stream.read(&mut [0]).unwrap(), 0);
        // ...and it is gone altogether once writing to it fails.
        eventually("the daemon hangs up", || {
            thread::sleep(Duration::from_millis(5));
            stream.write_all(&[0]).is_err()
        });
        let took = started.elapsed();
        stop(daemon);
        took
    }

    /// The drain after a refused request is the shorter of one second and the i/o
    /// timeout, on top of the request deadline. The exact lengths are asserted on the
    /// function, where no clock is involved; end to end only "not sooner" is, since
    /// "not later" would fail on a loaded machine.
    #[test]
    fn a_refused_peer_is_drained_for_the_shorter_of_a_second_and_the_timeout() {
        let _cores = shared_cores();
        let ms = Duration::from_millis;
        assert_eq!(drain_limit(ms(100)), ms(100));
        assert_eq!(drain_limit(ms(999)), ms(999));
        assert_eq!(drain_limit(ms(1000)), ms(1000));
        assert_eq!(drain_limit(ms(3000)), ms(1000));
        assert_eq!(drain_limit(MAX_IO_TIMEOUT), ms(1000));

        // 100 ms for the request, 100 ms of drain.
        let short = hangs_up_after(ms(100));
        assert!(short >= ms(200), "{short:?}");
        // 1.5 s for the request, 1 s of drain.
        let long = hangs_up_after(ms(1500));
        assert!(long >= ms(2500), "{long:?}");
    }

    #[test]
    fn a_blocked_writer_yields_first_and_sleeps_after() {
        let pause = Duration::from_micros(50);
        assert_eq!(blocked_wait(Duration::ZERO, pause), None);
        assert_eq!(
            blocked_wait(WRITE_YIELD - Duration::from_nanos(1), pause),
            None
        );
        assert_eq!(blocked_wait(WRITE_YIELD, pause), Some(pause));
        assert_eq!(blocked_wait(Duration::from_secs(1), pause), Some(pause));
    }

    /// After an error answer the daemon finishes its side at once, so a client that
    /// reads to the end of the stream is not kept for the length of the drain.
    #[test]
    fn an_error_answer_ends_the_stream_without_waiting_for_the_peer() {
        let _cores = shared_cores();
        let dir = Dir::new("halfclose");
        let path = dir.socket();
        let daemon = serve_with(&path, Config::default(), handler, CAP).unwrap();
        let mut stream = connect(&path);
        stream.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
        assert!(matches!(
            protocol::read_response(&mut stream).unwrap(),
            Response::Err {
                kind: ErrorKind::Protocol,
                ..
            }
        ));
        // The end of the stream comes while the daemon is still listening to us: it
        // finished its own side, it did not hang up. (Hanging up is what ends the
        // stream if that half-close is missing, and then this write fails. The daemon
        // listens for a second, so only a machine stalled that long can blur the two.)
        assert_eq!(stream.read(&mut [0]).unwrap(), 0);
        stream.write_all(&[0]).unwrap();
        stop(daemon);
    }

    #[test]
    fn an_idle_accept_thread_rests_instead_of_spinning() {
        let _cores = shared_cores();
        let dir = Dir::new("idle");
        let path = dir.socket();
        let daemon = serve_with(&path, Config::default(), handler, CAP).unwrap();
        // Past the linger and the back-off, the thread wakes fifty times a second.
        thread::sleep(ACCEPT_LINGER + ACCEPT_IDLE * 10);
        let before = daemon.shared.rests.load(Ordering::Relaxed);
        let window = Duration::from_millis(500);
        thread::sleep(window);
        let rests = daemon.shared.rests.load(Ordering::Relaxed) - before;
        // 25 at the idle rate; a thread that did not back off would make 2,000, and
        // one that did not rest at all, millions. A loaded machine only lowers it.
        assert!(rests <= 100, "{rests} rests in {window:?}");
        // It still answers.
        assert_eq!(
            crate::request(&path, &analyze("/fine"), TIMEOUT).unwrap(),
            done()
        );
        stop(daemon);
    }

    /// The stop flag is read on every pass of the accept loop, not only when no
    /// connection is waiting: a stream of connections cannot keep a shutdown waiting.
    #[test]
    fn shutdown_returns_during_a_flood_of_connections() {
        let _cores = shared_cores();
        let dir = Dir::new("flood");
        let path = dir.socket();
        let daemon = serve_with(&path, Config::default(), handler, CAP).unwrap();
        let flooding = AtomicBool::new(true);
        thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    while flooding.load(Ordering::SeqCst) {
                        drop(UnixStream::connect(&path));
                    }
                });
            }
            thread::sleep(Duration::from_millis(50));
            let stopped = in_background(move || daemon.shutdown());
            let outcome = stopped.recv_timeout(BOUND);
            flooding.store(false, Ordering::SeqCst);
            outcome.expect("shutdown did not return under a flood");
        });
        assert!(!path.exists());
    }

    const IO_TIMEOUT: Duration = Duration::from_millis(250);
    /// Generous for a loaded two-core machine, and far below what a slow peer would
    /// take if only each read or write were timed: the peers below keep going for a
    /// minute.
    const BOUND: Duration = Duration::from_secs(15);
    const STEP: Duration = Duration::from_millis(50);

    /// Promises a 1,000-byte request and sends it one byte per [`STEP`], always
    /// inside the timeout of any single read. Returns once the daemon hangs up.
    fn trickling_writer(path: &Path) -> (UnixStream, JoinHandle<()>) {
        let stream = UnixStream::connect(path).unwrap();
        // Set now: macOS refuses socket options once the peer has hung up.
        stream.set_read_timeout(Some(TIMEOUT)).unwrap();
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

    fn slow_config() -> Config {
        Config {
            workers: 1,
            io_timeout: IO_TIMEOUT,
            ..Config::default()
        }
    }

    #[test]
    fn a_trickling_writer_is_cut_off_at_the_deadline() {
        let _cores = shared_cores();
        let dir = Dir::new("trickle");
        let path = dir.socket();
        let daemon = serve_with(&path, slow_config(), handler, CAP).unwrap();

        let started = Instant::now();
        let (mut stream, peer) = trickling_writer(&path);
        // An honest request queued behind it on the only worker is not held up.
        assert_eq!(
            crate::request(&path, &analyze("/fine"), TIMEOUT).unwrap(),
            done()
        );
        assert!(started.elapsed() < BOUND, "{:?}", started.elapsed());
        // The trickler was told why, rather than served or left hanging, and in
        // words that do not depend on the platform.
        assert_eq!(
            protocol::read_response(&mut stream).unwrap(),
            Response::Err {
                kind: ErrorKind::Protocol,
                message: "timed out waiting for the request".to_owned(),
            }
        );
        peer.join().unwrap();
        assert!(started.elapsed() < BOUND, "{:?}", started.elapsed());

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
        let _cores = shared_cores();
        let dir = Dir::new("slowread");
        let path = dir.socket();
        let daemon = serve_with(&path, slow_config(), handler, CAP).unwrap();

        let started = Instant::now();
        let (first_stop, first) = slow_reader(&path);
        assert_eq!(
            crate::request(&path, &analyze("/fine"), TIMEOUT).unwrap(),
            done()
        );
        assert!(started.elapsed() < BOUND, "{:?}", started.elapsed());

        let (second_stop, second) = slow_reader(&path);
        thread::sleep(STEP);
        let started = Instant::now();
        stop(daemon);
        assert!(started.elapsed() < BOUND, "{:?}", started.elapsed());

        // Both were hung up on part-way: the daemon is gone and neither connection
        // was ever sent the whole document.
        first_stop.store(true, Ordering::SeqCst);
        second_stop.store(true, Ordering::SeqCst);
        assert!(first.join().unwrap() < BIG);
        assert!(second.join().unwrap() < BIG);
    }
}
