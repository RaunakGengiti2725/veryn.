//! Socket safety, protocol failures, and the daemon's life cycle.
#![cfg(unix)]

mod common;

use std::{
    fs,
    io::{Read, Write},
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, PermissionsExt, symlink},
        net::{UnixListener, UnixStream},
    },
    path::Path,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use common::{CP01, TIMEOUT, Temp, analyze, request};
use veryn_daemon::{
    ClientError, Config, ErrorKind, Request, Response, ServeError,
    protocol::{self, FrameError, MAX_REQUEST_BYTES},
    serve,
};

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777
}

fn serves(socket: &Path) -> bool {
    matches!(request(socket, analyze(CP01)), Response::Ok(document) if !document.is_empty())
}

/// Sends raw bytes, half-closes, and returns the daemon's one response. Reading on to
/// end of stream shows the daemon closed the connection afterwards.
fn raw(socket: &Path, bytes: &[u8]) -> Response {
    let mut stream = UnixStream::connect(socket).unwrap();
    stream.set_read_timeout(Some(TIMEOUT)).unwrap();
    stream.write_all(bytes).unwrap();
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    let response = protocol::read_response(&mut stream).unwrap();
    assert_eq!(stream.read(&mut [0]).unwrap(), 0);
    response
}

fn protocol_error(socket: &Path, bytes: &[u8]) -> String {
    match raw(socket, bytes) {
        Response::Err {
            kind: ErrorKind::Protocol,
            message,
        } => message,
        other => panic!("{other:?}"),
    }
}

fn frame(version: u16, kind: u8, len: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = b"VRYN".to_vec();
    bytes.extend_from_slice(&version.to_le_bytes());
    bytes.push(kind);
    bytes.extend_from_slice(&len.to_le_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

#[test]
fn malformed_frames_get_a_typed_error_and_the_daemon_keeps_serving() {
    let temp = Temp::new();
    let socket = temp.socket();
    let daemon = serve(&socket, Config::default()).unwrap();

    assert_eq!(
        protocol_error(&socket, b"GET / HTTP/1.1\r\n\r\n"),
        "bad magic"
    );
    assert_eq!(
        protocol_error(&socket, &frame(2, 1, 0, &[])),
        "unsupported protocol version 2"
    );
    // The length alone is refused; the daemon does not wait for the bytes it promises.
    assert_eq!(
        protocol_error(&socket, &frame(1, 1, MAX_REQUEST_BYTES + 1, &[])),
        "frame of 1048577 bytes exceeds the 1048576-byte limit"
    );
    assert_eq!(
        protocol_error(&socket, &frame(1, 1, u32::MAX, &[0; 64])),
        "frame of 4294967295 bytes exceeds the 1048576-byte limit"
    );
    assert_eq!(
        protocol_error(&socket, &frame(1, 9, 0, &[])),
        "unexpected frame kind 9"
    );
    assert_eq!(
        protocol_error(&socket, &frame(1, 1, 3, &[0; 3])),
        "malformed frame: analyze request is too short"
    );
    assert_eq!(
        protocol_error(&socket, &frame(1, 2, 1, &[0])),
        "malformed frame: shutdown carries no payload"
    );
    // Truncated in the header, and in the payload.
    assert!(protocol_error(&socket, b"VRY").starts_with("i/o failure"));
    assert!(protocol_error(&socket, &frame(1, 1, 40, &[0; 10])).starts_with("i/o failure"));
    // More input than the daemon will drain after refusing it.
    let mut flood = frame(7, 1, 0, &[]);
    flood.resize(MAX_REQUEST_BYTES as usize / 4, 0);
    assert_eq!(
        protocol_error(&socket, &flood),
        "unsupported protocol version 7"
    );

    // A relative root cannot come from `request`, which resolves it; on the wire it is
    // a usage error.
    let mut bytes = Vec::new();
    protocol::write_request(&mut bytes, &Request::Analyze(analyze("relative/root"))).unwrap();
    assert_eq!(
        raw(&socket, &bytes),
        Response::Err {
            kind: ErrorKind::Usage,
            message: "root must be an absolute path".to_owned(),
        }
    );

    assert!(serves(&socket));
    daemon.shutdown();
}

#[test]
fn clients_that_vanish_or_stall_do_not_hold_the_daemon() {
    let temp = Temp::new();
    let socket = temp.socket();
    let config = Config {
        workers: 1,
        io_timeout: Duration::from_millis(200),
        ..Config::default()
    };
    let daemon = serve(&socket, config).unwrap();

    // Gone before sending, gone mid-header, gone before reading the response.
    drop(UnixStream::connect(&socket).unwrap());
    let mut stream = UnixStream::connect(&socket).unwrap();
    stream.write_all(b"VRYN\x01").unwrap();
    drop(stream);
    let mut stream = UnixStream::connect(&socket).unwrap();
    protocol::write_request(&mut stream, &Request::Analyze(analyze(CP01))).unwrap();
    drop(stream);
    assert!(serves(&socket));

    // Connected and silent: the single worker gives up after the i/o timeout, says so,
    // and is free again.
    let started = Instant::now();
    let mut silent = UnixStream::connect(&socket).unwrap();
    silent.set_read_timeout(Some(TIMEOUT)).unwrap();
    let response = protocol::read_response(&mut silent).unwrap();
    assert!(matches!(
        response,
        Response::Err {
            kind: ErrorKind::Protocol,
            ..
        }
    ));
    assert!(started.elapsed() >= Duration::from_millis(200));
    assert!(serves(&socket));

    // A silent connection does not delay shutdown beyond the timeout either.
    let _silent = UnixStream::connect(&socket).unwrap();
    let started = Instant::now();
    daemon.shutdown();
    assert!(started.elapsed() < Duration::from_secs(20));
    assert!(!socket.exists());
}

#[test]
fn the_socket_is_private_and_removed_on_shutdown() {
    let temp = Temp::new();
    // The directory is created, mode 0700, when it does not exist.
    let dir = temp.0.join("run");
    let socket = dir.join("d.sock");
    let daemon = serve(&socket, Config::default()).unwrap();
    assert_eq!(daemon.socket_path(), socket);
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&socket), 0o600);
    assert!(
        fs::symlink_metadata(&socket)
            .unwrap()
            .file_type()
            .is_socket()
    );
    assert_eq!(mode(&dir.join("d.sock.lock")), 0o600);
    assert!(serves(&socket));

    daemon.shutdown();
    assert!(fs::symlink_metadata(&socket).is_err());
    assert!(matches!(
        veryn_daemon::request(&socket, &Request::Shutdown, TIMEOUT),
        Err(ClientError::Connect(_))
    ));
    // The path is free again, and dropping a daemon is a shutdown too.
    drop(serve(&socket, Config::default()).unwrap());
    assert!(fs::symlink_metadata(&socket).is_err());
}

#[test]
fn a_shutdown_request_stops_the_daemon_and_every_thread_is_joined() {
    let temp = Temp::new();
    let socket = temp.socket();
    let daemon = serve(&socket, Config::default()).unwrap();
    let waiter = thread::spawn(move || daemon.wait());
    assert!(serves(&socket));
    assert!(!waiter.is_finished());
    assert_eq!(
        veryn_daemon::request(&socket, &Request::Shutdown, TIMEOUT).unwrap(),
        Response::Ok(Vec::new())
    );
    // `wait` returns only after the accept thread has joined every worker.
    waiter.join().unwrap();
    assert!(fs::symlink_metadata(&socket).is_err());
}

/// Runs `finish` on its own thread and fails if it has not returned in ten seconds.
fn returns_promptly(finish: impl FnOnce() + Send + 'static) {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        finish();
        let _ = sender.send(());
    });
    receiver
        .recv_timeout(Duration::from_secs(10))
        .expect("the daemon did not stop");
}

#[test]
fn shutdown_does_not_need_the_socket_file() {
    // By handle, with the file unlinked behind the daemon's back.
    let temp = Temp::new();
    let socket = temp.socket();
    let daemon = serve(&socket, Config::default()).unwrap();
    assert!(serves(&socket));
    fs::remove_file(&socket).unwrap();
    returns_promptly(move || daemon.shutdown());

    // By request, on a connection opened before the unlink.
    let daemon = serve(&socket, Config::default()).unwrap();
    let mut stream = UnixStream::connect(&socket).unwrap();
    stream.set_read_timeout(Some(TIMEOUT)).unwrap();
    fs::remove_file(&socket).unwrap();
    protocol::write_request(&mut stream, &Request::Shutdown).unwrap();
    assert_eq!(
        protocol::read_response(&mut stream).unwrap(),
        Response::Ok(Vec::new())
    );
    returns_promptly(move || daemon.wait());

    // By drop, with the whole directory gone.
    let daemon = serve(&socket, Config::default()).unwrap();
    fs::remove_dir_all(&temp.0).unwrap();
    returns_promptly(move || drop(daemon));
}

#[test]
fn shutdown_waits_for_the_request_in_flight_and_answers_it() {
    let temp = Temp::new();
    let socket = temp.socket();
    let daemon = serve(&socket, Config::default()).unwrap();
    let mut stream = UnixStream::connect(&socket).unwrap();
    stream.set_read_timeout(Some(TIMEOUT)).unwrap();
    protocol::write_request(&mut stream, &Request::Analyze(analyze(CP01))).unwrap();
    daemon.shutdown();
    // Either a worker had taken the request, and it was answered in full, or it was
    // still queued and was closed unanswered. Never a partial document.
    match protocol::read_response(&mut stream) {
        Ok(Response::Ok(document)) => assert!(document.ends_with(b"\n")),
        Err(FrameError::Io(_)) => {}
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_stale_socket_is_replaced() {
    let temp = Temp::new();
    let socket = temp.socket();
    // A listener that is dropped leaves its file behind, as a crashed daemon does.
    drop(UnixListener::bind(&socket).unwrap());
    assert!(
        fs::symlink_metadata(&socket)
            .unwrap()
            .file_type()
            .is_socket()
    );
    assert!(UnixStream::connect(&socket).is_err());

    let daemon = serve(&socket, Config::default()).unwrap();
    assert_eq!(mode(&socket), 0o600);
    assert!(serves(&socket));
    daemon.shutdown();
}

#[test]
fn a_second_daemon_is_refused_and_the_first_is_unharmed() {
    let temp = Temp::new();
    let socket = temp.socket();
    let daemon = serve(&socket, Config::default()).unwrap();
    for _ in 0..3 {
        assert!(matches!(
            serve(&socket, Config::default()),
            Err(ServeError::AlreadyRunning)
        ));
    }
    assert!(serves(&socket));
    daemon.shutdown();

    // A live listener that holds no lock (its lock file was deleted, say) is detected
    // by connecting, as long as it accepts. One that refuses every probe, with a full
    // backlog for instance, cannot be told from a dead one and would be replaced.
    let listener = UnixListener::bind(&socket).unwrap();
    assert!(matches!(
        serve(&socket, Config::default()),
        Err(ServeError::AlreadyRunning)
    ));
    assert!(UnixStream::connect(&socket).is_ok());
    drop(listener);
}

#[test]
fn a_path_that_is_not_a_socket_is_refused_and_left_untouched() {
    let temp = Temp::new();
    let socket = temp.socket();

    fs::write(&socket, "precious").unwrap();
    assert!(matches!(
        serve(&socket, Config::default()),
        Err(ServeError::NotASocket)
    ));
    assert_eq!(fs::read(&socket).unwrap(), b"precious");
    fs::remove_file(&socket).unwrap();

    fs::create_dir(&socket).unwrap();
    assert!(matches!(
        serve(&socket, Config::default()),
        Err(ServeError::NotASocket)
    ));
    fs::remove_dir(&socket).unwrap();

    // A symlink is refused whether it dangles, names a file, or names a stale socket.
    let target = temp.0.join("target");
    symlink(&target, &socket).unwrap();
    for prepare in [
        (|_| {}) as fn(&Path),
        |target| fs::write(target, "precious").unwrap(),
        |target| {
            fs::remove_file(target).unwrap();
            drop(UnixListener::bind(target).unwrap());
        },
    ] {
        prepare(&target);
        assert!(matches!(
            serve(&socket, Config::default()),
            Err(ServeError::NotASocket)
        ));
        assert!(fs::symlink_metadata(&socket).unwrap().is_symlink());
    }
    assert!(
        fs::symlink_metadata(&target)
            .unwrap()
            .file_type()
            .is_socket()
    );
}

#[test]
fn a_lock_path_that_is_not_a_regular_file_is_refused_and_never_followed() {
    let temp = Temp::new();
    let socket = temp.socket();
    let lock = temp.0.join("d.sock.lock");
    let target = temp.0.join("target");
    let refused = || {
        assert!(matches!(
            serve(&socket, Config::default()),
            Err(ServeError::NotALockFile)
        ));
        assert!(fs::symlink_metadata(&socket).is_err());
    };

    // A dangling link: opening it with `create` would make the target.
    symlink(&target, &lock).unwrap();
    refused();
    assert!(fs::symlink_metadata(&target).is_err());
    // A link to a file that is somebody else's lock.
    fs::write(&target, "precious").unwrap();
    refused();
    assert_eq!(fs::read(&target).unwrap(), b"precious");
    assert!(fs::symlink_metadata(&lock).unwrap().is_symlink());
    fs::remove_file(&lock).unwrap();

    fs::create_dir(&lock).unwrap();
    refused();
    fs::remove_dir(&lock).unwrap();

    // A lock file left by an earlier daemon is a regular file and is reused.
    fs::write(&lock, "").unwrap();
    let daemon = serve(&socket, Config::default()).unwrap();
    assert!(serves(&socket));
    daemon.shutdown();
}

#[test]
fn a_directory_that_is_not_private_is_refused() {
    let temp = Temp::new();
    for bits in [0o750, 0o705, 0o777] {
        let dir = temp.0.join(format!("open-{bits:o}"));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(bits)).unwrap();
        assert!(matches!(
            serve(&dir.join("d.sock"), Config::default()),
            Err(ServeError::InsecureDirectory)
        ));
        // Refused before anything was created, and the directory was not re-moded.
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        assert_eq!(mode(&dir), bits);
    }

    // A symlink to a private directory is not a private directory.
    let link = temp.0.join("link");
    symlink(&temp.0, &link).unwrap();
    assert!(matches!(
        serve(&link.join("d.sock"), Config::default()),
        Err(ServeError::InsecureDirectory)
    ));
    // Neither is a regular file.
    let file = temp.0.join("file");
    fs::write(&file, "").unwrap();
    assert!(matches!(
        serve(&file.join("d.sock"), Config::default()),
        Err(ServeError::InsecureDirectory)
    ));
    assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 5);
}

#[test]
fn a_socket_path_too_long_for_an_address_is_refused() {
    let temp = Temp::new();
    let socket = temp.0.join("s".repeat(200));
    assert!(matches!(
        serve(&socket, Config::default()),
        Err(ServeError::SocketPath(_))
    ));
    assert!(matches!(
        serve(Path::new("/"), Config::default()),
        Err(ServeError::SocketPath(_))
    ));
    assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 0);
}
