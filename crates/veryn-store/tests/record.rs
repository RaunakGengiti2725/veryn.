//! File-system tests for the record store, as one test binary. Each test works in its
//! own new directory under the system temp directory and removes it when done.
//!
//! `store` is portable. `hardening` and `regression` are Unix-only because their
//! fixtures need symlinks, sockets, FIFOs, file modes, or a child process.

#[cfg(unix)]
#[path = "record/record_hardening.rs"]
mod hardening;
#[cfg(unix)]
#[path = "record/record_regression.rs"]
mod regression;
#[path = "record/record_store.rs"]
mod store;
#[path = "record/record_support.rs"]
mod support;
