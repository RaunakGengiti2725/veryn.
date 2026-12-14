//! The daemon does not leak file descriptors. Alone in its test binary, so that no
//! other test opens or closes descriptors in this process while they are counted.
#![cfg(unix)]

mod common;

use std::{
    fs, thread,
    time::{Duration, Instant},
};

use common::{
    CP01, TIMEOUT, Temp, analyze,
    live::{request, stop},
};
use veryn_daemon::{Config, Response, serve};

/// `/dev/fd` lists this process's open descriptors on macOS and Linux. Listing it
/// opens one more, the same one each time.
fn open_descriptors() -> usize {
    fs::read_dir("/dev/fd").unwrap().count()
}

/// A client has its answer before the worker that sent it has closed its end, so the
/// count settles a moment after the last response. Waits for it to reach `expected`.
#[track_caller]
fn settles_at(expected: usize) {
    let started = Instant::now();
    loop {
        let open = open_descriptors();
        if open == expected {
            return;
        }
        assert!(
            started.elapsed() < TIMEOUT,
            "{open} descriptors open, expected {expected}"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn hundreds_of_requests_leave_no_descriptor_open() {
    let temp = Temp::new();
    // Counted before the daemon exists: the baseline has no connection in it at all.
    let idle = open_descriptors();
    let daemon = serve(&temp.socket(), Config::default()).unwrap();
    // The listener and the lock file.
    let serving = idle + 2;
    settles_at(serving);
    for _ in 0..300 {
        assert!(matches!(
            request(&temp.socket(), analyze(CP01)),
            Response::Ok(document) if !document.is_empty()
        ));
        // A failed analysis closes its descriptors too.
        assert!(matches!(
            request(&temp.socket(), analyze(temp.0.join("missing"))),
            Response::Err { .. }
        ));
    }
    settles_at(serving);
    stop(daemon);
    settles_at(idle);
}
