//! veryn-daemon: the resident-mode shell (B8a). A process that stays up, listens on a
//! local Unix domain socket, and runs today's cold analysis on request.
//!
//! Parity contract: for the same directory and options, the document in an
//! [`Response::Ok`] is byte-identical to the stdout of
//! `veryn analyze <dir> --format json [--pretty] [--coverage] [--threads <n>]`.
//! Every request captures the directory afresh and analyzes it cold. The daemon keeps
//! no state between requests, so a response depends only on the snapshot and the
//! options, never on worker count, request interleaving, or what was asked before.
//! Warm state arrives with the full daemon (B8).
//!
//! Known differences from the CLI, all in what is accepted rather than in any document:
//! - Only the JSON formats exist here. The summary and gcc renderers live inside the
//!   CLI binary.
//! - The CLI refuses a root that starts with `-` or is empty while parsing its
//!   arguments (exit 64). There is no argument vector here: a root starting with `-`
//!   is an ordinary directory name, and an empty root is resolved by [`request`] to
//!   the client's working directory. Sent raw, an empty or relative root is a usage
//!   error.
//! - `--stats-out` and `--debug-shuffle-input` have no counterpart.
//!
//! Shape: std threads only, no async runtime and no network. One accept thread hands
//! connections to a fixed set of workers; each connection carries one request and one
//! response in the framing of [`protocol`]. [`serve`] documents the socket rules.
//!
//! The crate is Unix-only. On other targets it compiles to an empty library.
#![cfg(unix)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod analysis;
mod client;
pub mod protocol;
mod server;
mod socket;

pub use client::{ClientError, request};
pub use protocol::{Analyze, ErrorKind, Format, Request, Response};
pub use server::{Config, Daemon, serve};
pub use socket::ServeError;
