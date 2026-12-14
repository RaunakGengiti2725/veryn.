//! Change discovery against real directories, with a scripted event source.
#![cfg(unix)]

#[path = "watch/content.rs"]
mod content;
#[path = "watch/hints.rs"]
mod hints;
#[path = "watch/reliability.rs"]
mod reliability;
#[path = "watch/support.rs"]
mod support;
