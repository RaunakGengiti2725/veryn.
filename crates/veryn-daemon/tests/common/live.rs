//! Helpers for tests that talk to a running daemon.

use std::{os::unix::net::UnixStream, path::Path, sync::mpsc, thread, time::Duration};

use veryn_daemon::{Analyze, Daemon, Request, Response};

use super::TIMEOUT;

pub fn request(socket: &Path, analyze: Analyze) -> Response {
    veryn_daemon::request(socket, &Request::Analyze(analyze), TIMEOUT).unwrap()
}

/// A connection whose reads are bounded, so a daemon that never answers fails the
/// test that asked instead of hanging the run.
pub fn connect(socket: &Path) -> UnixStream {
    let stream = UnixStream::connect(socket).unwrap();
    stream.set_read_timeout(Some(TIMEOUT)).unwrap();
    stream
}

/// Runs `finish` on its own thread; the receiver hears when it has returned. Joining
/// through a channel keeps a daemon that never stops from hanging the test run.
pub fn in_background(finish: impl FnOnce() + Send + 'static) -> mpsc::Receiver<()> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        finish();
        let _ = sender.send(());
    });
    receiver
}

/// Fails if `finish` has not returned in ten seconds.
#[track_caller]
pub fn returns_promptly(finish: impl FnOnce() + Send + 'static) {
    in_background(finish)
        .recv_timeout(Duration::from_secs(10))
        .expect("the daemon did not stop");
}

/// Shuts the daemon down, failing the test if that does not end.
#[track_caller]
pub fn stop(daemon: Daemon) {
    returns_promptly(move || daemon.shutdown());
}
