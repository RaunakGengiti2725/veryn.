//! Change discovery against real directories, with a scripted event source.
//!
//! Unix only (`#![cfg(unix)]`): the tests make symlinks, FIFOs and unreadable files.
//! They need the `mkfifo` binary and, for one test, `git` 2.45 or newer on `PATH`; a
//! missing binary fails the test, it never skips it. Tests that cannot mean anything
//! in the environment they run in say so on standard error and return: one needs a
//! case-insensitive filesystem, and those about permissions cannot run as root.
//!
//! The tests in `notify` use real operating-system events, which arrive when they
//! arrive. They wait in a loop with a deadline, and what they assert when the deadline
//! passes is only what must hold without any event: a full rescan gives the cold
//! capture. One test, named as a smoke test, checks that an event arrives at all, and
//! prints SKIPPED and passes when none does.
//!
//! Some branches of the path look depend on the filesystem. A name that differs from
//! its directory entry only by case or Unicode normal form still resolves on a
//! filesystem that folds them (APFS and HFS+ by default), so the hand-over for a
//! name that resolves without being listed is exercised only there
//! (`content::another_spelling_...`, `content::a_policy_file_under_another_spelling_...`
//! and the tests in `aliases` that say so when they skip). On an exact filesystem such
//! a name is simply absent. The hand-over for a parent directory reached through a
//! symlink, and the one for a tracked item missing from its directory, are exercised
//! everywhere, by direct tests and by the property tests.
#![cfg(unix)]

#[path = "watch/aliases.rs"]
mod aliases;
#[path = "watch/content.rs"]
mod content;
#[path = "watch/hints.rs"]
mod hints;
#[path = "watch/notify.rs"]
mod notify;
#[path = "watch/property.rs"]
mod property;
#[path = "watch/reliability.rs"]
mod reliability;
#[path = "watch/support.rs"]
mod support;
