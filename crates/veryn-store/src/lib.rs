//! veryn-store: immutable snapshot capture. Bytes are read once into memory; files are
//! never memory-mapped (invariant I2).
//!
//! A2: [`capture`] reads a directory tree into a [`veryn_core::snapshot::Snapshot`]
//! (IMPLEMENTATION_PLAN.md §7.1, §10 A2). Persistence arrives in Phase B.
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod capture;
pub mod record;
