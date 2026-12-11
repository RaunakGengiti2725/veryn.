//! veryn-verify: policy model, value numbering, MUST and definite-missing permission
//! dataflow, sink binding, obligation compilation, verdicts, and the cold reference analyzer.
//!
//! - A5: value numbering and CFG utilities ([`vn`]) (IMPLEMENTATION_PLAN.md §7.4, §10 A5).
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod vn;
