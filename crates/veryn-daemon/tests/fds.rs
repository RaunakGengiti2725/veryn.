//! The daemon does not leak file descriptors. Alone in its test binary, so that no
//! other test opens or closes descriptors in this process while they are counted.
#![cfg(unix)]

mod common;

use std::fs;

use common::{CP01, Temp, analyze, request};
use veryn_daemon::{Config, Response, serve};

/// `/dev/fd` lists this process's open descriptors on macOS and Linux. Listing it
/// opens one more, the same one each time.
fn open_descriptors() -> usize {
    fs::read_dir("/dev/fd").unwrap().count()
}

#[test]
fn hundreds_of_requests_leave_no_descriptor_open() {
    let temp = Temp::new();
    let daemon = serve(&temp.socket(), Config::default()).unwrap();
    let round = |requests| {
        for _ in 0..requests {
            assert!(matches!(
                request(&temp.socket(), analyze(CP01)),
                Response::Ok(document) if !document.is_empty()
            ));
            // A failed analysis and a refused frame close their descriptors too.
            assert!(matches!(
                request(&temp.socket(), analyze(temp.0.join("missing"))),
                Response::Err { .. }
            ));
        }
        open_descriptors()
    };
    // Anything opened once and kept (thread-local handles, say) is opened by now.
    let before = round(10);
    assert_eq!(round(300), before);
    daemon.shutdown();
    // The daemon's own listener and lock are gone as well.
    assert_eq!(open_descriptors(), before - 2);
}
