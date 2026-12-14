//! Change discovery against real directories, with a scripted event source.
//!
//! Unix only (`#![cfg(unix)]`): the tests make symlinks, FIFOs and unreadable files.
//! They need the `mkfifo` binary and, for one test, `git` 2.45 or newer on `PATH`; a
//! missing binary fails the test, it never skips it. Tests that cannot mean anything
//! in the environment they run in say so on standard error and return: one needs a
//! case-insensitive filesystem, and those about permissions cannot run as root.
//!
//! Two branches of the path look depend on the filesystem. A name that differs from
//! its directory entry only by case still resolves on a case-insensitive filesystem
//! alone, so the escalation for it (`content::another_spelling_...`,
//! `content::a_policy_file_under_another_spelling_...`) is exercised only there; on a
//! case-sensitive one such a name is simply absent. The escalation for a parent
//! directory reached through a symlink is exercised everywhere
//! (`content::a_retargeted_symlink_...`, `hints::hostile_hints_...`) and by the
//! property tests.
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
