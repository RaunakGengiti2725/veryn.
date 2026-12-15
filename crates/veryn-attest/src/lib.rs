//! veryn-attest: a signed record that one check ran over one exact tree.
//!
//! The record is an [in-toto Statement v1] whose predicate is [SLSA provenance v1]. It
//! binds three digests: the tree that was checked, the policy it was checked under, and
//! the report the check produced. See [`statement`] for the exact bytes.
//!
//! This crate performs no network I/O and knows nothing about transparency logs or
//! certificates: trust comes only from the public key the caller presents.
//!
//! [in-toto Statement v1]: https://github.com/in-toto/attestation/blob/main/spec/v1/statement.md
//! [SLSA provenance v1]: https://slsa.dev/spec/v1.0/provenance
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod statement;

pub use statement::{Statement, StatementError};

/// Lowercase hex of `bytes`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, byte| {
        // Writing to a `String` cannot fail.
        let _ = write!(out, "{byte:02x}");
        out
    })
}
