//! veryn-core: identities, snapshot, language-neutral IR, facts, tasks, evidence,
//! and canonical output. Performs no I/O.
//!
//! - A1: persistent identities and digests ([`id`]) and the canonical JSON writer
//!   ([`canon`]) (IMPLEMENTATION_PLAN.md §7.2, §7.11, §10 A1).
//! - A2: the immutable snapshot types ([`snapshot`]) (§7.1, §10 A2).
//! - A3: evidence items ([`evidence`]), task states, and aggregation ([`task`])
//!   (§7.10, §10 A3).
//! - A5: the language-neutral IR, its builder, and its text form ([`ir`]) (§7.3, §10 A5).
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod canon;
pub mod evidence;
pub mod fact;
pub mod id;
pub mod ir;
pub mod report;
pub mod snapshot;
pub mod task;

#[cfg(test)]
mod test_support;
