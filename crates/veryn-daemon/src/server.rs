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

/// Shortest and longest rest of the accept thread when no connection is waiting (or
/// `accept` failed, on descriptor exhaustion, say). After every connection it takes
/// all that are waiting and then rests the shortest time, doubling while nothing
/// comes, so requests arriving one after another wait about a millisecond each and an
/// idle daemon wakes fifty times a second. The longest rest is also the most a
/// shutdown waits for the accept thread to notice it.
///
/// What polling costs: connections that arrive during one rest wait in the listen
/// backlog, which std fixes at 128 on macOS (the system maximum on Linux). A burst of
/// more than that from idle is refused by the kernel with `ConnectionRefused`, before
/// the daemon can answer "daemon is busy".
const ACCEPT_POLL: (Duration, Duration) = (Duration::from_millis(1), Duration::from_millis(20));
/// How long the accept thread will try to hand a refused peer its "daemon is busy".
const BUSY_TIMEOUT: Duration = Duration::from_millis(20);
/// How long a refused peer gets to finish sending before the connection is closed.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(1);
/// First and longest pause while a peer's receive buffer is full. The pause doubles
/// from one to the other and starts over after every write that makes progress, so a
/// peer that reads promptly costs microseconds and one that does not costs no CPU.
const WRITE_PAUSE: (Duration, Duration) = (Duration::from_micros(50), Duration::from_millis(5));

/// Limits of one daemon. None may be zero.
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
    /// and joins every thread. A request a worker has already taken is answered in
    /// full. Connections still waiting for a worker are closed unanswered (the client
    /// sees the stream end): no analysis starts after shutdown has begun.
    ///
    /// An analysis in flight cannot be cancelled, so this waits for the longest one,
    /// plus at most [`Config::io_timeout`] for its response to be taken. Nothing else
    /// can delay it: the stop is a flag the accept thread polls, so it does not depend
    /// on the socket file still existing or on a connection getting through.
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

/// [`serve`] with the analysis and the response cap replaced, for tests.
fn serve_with(
    socket_path: &Path,
    config: Config,
    handler: Handler,
    max_response: u32,
) -> Result<Daemon, ServeError> {
    if config.workers == 0 || config.max_pending == 0 || config.io_timeout.is_zero() {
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
        path: socket_path.to_owned(),
        config,
        handler,
        max_response,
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
    let mut rest = ACCEPT_POLL.0;
    loop {
        let accepted = bound.listener.accept();
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }
        let Ok((stream, _)) = accepted else {
            thread::sleep(rest);
            rest = (rest * 2).min(ACCEPT_POLL.1);
            continue;
        };
        // No rest between connections: everything waiting is taken before the next.
        rest = ACCEPT_POLL.0;
        // On the BSDs and macOS an accepted socket inherits the listener's
        // non-blocking mode. Workers rely on blocking reads with a timeout.
        if stream.set_nonblocking(false).is_err() {
            continue;
        }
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
        if !shared.stop.load(Ordering::SeqCst) {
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
        self.stream.set_nonblocking(false)?;
        self.stream.set_read_timeout(Some(self.remaining()?))?;
        self.stream.read(buffer)
    }
}

impl Write for Timed<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.stream.set_nonblocking(true)?;
        let mut pause = WRITE_PAUSE.0;
        loop {
            match self.stream.write(buffer) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                done => return done,
            }
            thread::sleep(pause.min(self.remaining()?));
            pause = (pause * 2).min(WRITE_PAUSE.1);
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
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
            respond(stream, limit, ErrorKind::Protocol, &error.to_string());
            // Closing a socket that still has unread input can reset the connection
            // and discard the answer before the peer reads it. Finish our side, then
            // let the peer finish its own, within a bound on bytes and time.
            let _ = stream.shutdown(Shutdown::Write);
            let drain = Timed::new(stream, DRAIN_TIMEOUT.min(limit));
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
    use crate::protocol::Format;
    use std::{
        fs,
        os::unix::fs::DirBuilderExt,
        sync::{Barrier, MutexGuard, PoisonError},
    };

    const TIMEOUT: Duration = Duration::from_secs(30);
    const CAP: u32 = protocol::MAX_RESPONSE_BYTES;
    /// Held by a test to keep a `/gate` request inside the handler. Tests that use it
    /// run one at a time, since each holds it for its whole body.
    static GATE: Mutex<()> = Mutex::new(());
    /// How many `/gate` requests have reached the handler.
    static ENTERED: AtomicUsize = AtomicUsize::new(0);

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

    fn eventually(what: &str, done: impl Fn() -> bool) {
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

    fn handler(request: &Analyze) -> Result<String, AnalyzeError> {
        match request.root.to_str() {
            Some("/panic") => panic!("handler panic under test"),
            Some("/gate") => {
                ENTERED.fetch_add(1, Ordering::SeqCst);
                drop(gate());
            }
            Some("/big") => return Ok("x".repeat(BIG)),
            _ => {}
        }
        Ok("done".to_owned())
    }

    fn done() -> Response {
        Response::Ok(b"done".to_vec())
    }

    #[test]
    fn a_panicking_request_gets_a_runtime_error_and_the_daemon_keeps_serving() {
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
        daemon.shutdown();
    }

    #[test]
    fn connections_over_the_pending_limit_are_refused_and_the_slot_is_reused() {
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
        daemon.shutdown();
    }

    #[test]
    fn a_zero_in_the_config_is_refused_before_anything_is_created() {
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
        // No analysis starts once shutdown has begun: the queued connection is closed
        // without a document, and without an answer of any kind.
        assert!(matches!(
            protocol::read_response(&mut queued),
            Err(FrameError::Io(_))
        ));
        stopped.recv_timeout(TIMEOUT).unwrap();
    }

    #[test]
    fn wait_returns_only_after_every_worker_has_finished() {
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
        daemon.shutdown();
    }

    /// The accept thread polls. Whatever arrives while it rests must still be taken
    /// and answered, as long as it fits the listen backlog (128 on macOS).
    #[test]
    fn a_burst_within_the_backlog_is_answered_and_never_refused() {
        const CLIENTS: usize = 100;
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
        thread::sleep(ACCEPT_POLL.1 * 8);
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
        daemon.shutdown();
    }

    const IO_TIMEOUT: Duration = Duration::from_millis(250);
    /// Generous for a loaded machine, and far below what a slow peer would take if
    /// only each read or write were timed: the peers below keep going for a minute.
    const BOUND: Duration = Duration::from_secs(5);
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
        // The trickler was told why, rather than served or left hanging.
        assert!(matches!(
            protocol::read_response(&mut stream).unwrap(),
            Response::Err {
                kind: ErrorKind::Protocol,
                ..
            }
        ));
        peer.join().unwrap();
        assert!(started.elapsed() < BOUND, "{:?}", started.elapsed());

        // Nor does one delay shutdown.
        let (_stream, peer) = trickling_writer(&path);
        thread::sleep(STEP);
        let started = Instant::now();
        daemon.shutdown();
        assert!(started.elapsed() < BOUND, "{:?}", started.elapsed());
        peer.join().unwrap();
    }

    #[test]
    fn a_slow_reader_is_cut_off_at_the_deadline() {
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
        daemon.shutdown();
        assert!(started.elapsed() < BOUND, "{:?}", started.elapsed());

        // Both were hung up on part-way: the daemon is gone and neither connection
        // was ever sent the whole document.
        first_stop.store(true, Ordering::SeqCst);
        second_stop.store(true, Ordering::SeqCst);
        assert!(first.join().unwrap() < BIG);
        assert!(second.join().unwrap() < BIG);
    }
}
