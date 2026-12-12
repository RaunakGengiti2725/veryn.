//! Per-file isolation for frontends. Only owned results leave the worker.

use crate::symbols::Symbols;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    thread,
};
use veryn_core::{evidence::UnknownCause, id::RepoPath, snapshot::Language};

pub type Outcome = Result<Symbols, UnknownCause>;

/// Stack budget for parsing and lowering one file.
pub const WORKER_STACK_SIZE: usize = 16 * 1024 * 1024;

pub(crate) fn recover<T>(
    parse: impl FnOnce() -> Result<T, UnknownCause>,
) -> Result<T, UnknownCause> {
    // Each invocation owns its arena. Never reuse a partially built semantic model.
    catch_unwind(AssertUnwindSafe(parse)).unwrap_or(Err(UnknownCause::FrontendPanic))
}

pub trait UastFrontend: Send + Sync {
    fn language(&self) -> Language;
    fn handles(&self, path: &RepoPath) -> bool;
    fn analyze(&self, files: &[(&RepoPath, &[u8])]) -> Vec<Outcome>;
}

pub(crate) fn worker<T: Send>(
    files: &[(&RepoPath, &[u8])],
    mut parse: impl FnMut(&RepoPath, &[u8]) -> Result<T, UnknownCause> + Send,
) -> Vec<Result<T, UnknownCause>> {
    thread::scope(|scope| {
        let worker = thread::Builder::new()
            .stack_size(WORKER_STACK_SIZE)
            .spawn_scoped(scope, move || {
                files
                    .iter()
                    .map(|&(path, bytes)| recover(|| parse(path, bytes)))
                    .collect()
            });
        worker
            .ok()
            .and_then(|handle| handle.join().ok())
            .unwrap_or_else(|| {
                files
                    .iter()
                    .map(|_| Err(UnknownCause::FrontendPanic))
                    .collect()
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_worker_survives_a_file_panic() {
        let path = RepoPath::new("a.ts").unwrap();
        let mut ids = Vec::new();
        let results: Vec<Outcome> = worker(&[(&path, b"bad"), (&path, b"ok")], |_, bytes| {
            ids.push(thread::current().id());
            assert_ne!(bytes, b"bad");
            Err(UnknownCause::ParseError)
        });
        assert_eq!(
            results,
            [
                Err(UnknownCause::FrontendPanic),
                Err(UnknownCause::ParseError)
            ]
        );
        assert_eq!(ids[0], ids[1]);
        assert_ne!(ids[0], thread::current().id());
    }
}
