//! Change discovery against real directories, with a scripted event source.
#![cfg(unix)]

#[path = "watch/content.rs"]
mod content;
#[path = "watch/hints.rs"]
mod hints;
#[path = "watch/property.rs"]
mod property;
#[path = "watch/reliability.rs"]
mod reliability;
#[path = "watch/support.rs"]
mod support;
