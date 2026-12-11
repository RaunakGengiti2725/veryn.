//! veryn-lang: language frontends (pre-scan, TS/JS via Oxc, SQL via sqlparser, and
//! Python from A13) that lower source into the shared, owned IR.
//!
//! A0 skeleton: no items yet. The dependency contract tests in `tests/dep_contracts.rs`
//! pin the upstream APIs later milestones rely on (IMPLEMENTATION_PLAN.md §9.1, U7, U9).
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]
