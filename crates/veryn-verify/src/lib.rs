//! veryn-verify: policy model, value numbering, MUST and definite-missing permission
//! dataflow, sink binding, obligation compilation, verdicts, and the cold reference analyzer.
//!
//! - A4: the fixture-local policy model ([`policy`]): parsing, validation, and the
//!   canonical policy version (IMPLEMENTATION_PLAN.md §7.5, §10 A4).
//! - A5: value numbering and CFG utilities ([`vn`]) (IMPLEMENTATION_PLAN.md §7.4, §10 A5).
//! - A6a: intraprocedural MUST permission facts ([`perm`]) and transfer limits ([`budget`]).
//! - A6b: definite-missing paths, permission verdicts and verification tasks.
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

/// The version of the safety rules behind a proof. It was set together with the rules that
/// closed the known wrong proofs of the preview. Change it when these rules change.
pub const SAFETY_RULES: &str = "preview-1";

pub mod bind;
pub mod budget;
pub mod cold;
pub mod interproc;
pub mod perm;
pub mod policy;
pub mod refactor;
pub mod resolution;

#[cfg(test)]
mod test_support;

pub mod vn;
