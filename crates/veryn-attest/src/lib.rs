//! veryn-attest: a signed record that one check ran over one exact tree.
//!
//! The record is an [in-toto Statement v1] whose predicate is [SLSA provenance v1]. It
//! binds three digests: the tree that was checked, the policy it was checked under, and
//! the report the check produced. See [`statement`] for the exact bytes.
//!
//! The statement travels in a [DSSE v1] envelope signed with Ed25519. See [`dsse`].
//!
//! [`sign`] writes a record. [`verify`] accepts one only when the signature is the
//! presented key's, the payload is a statement, and the statement is about the tree
//! the caller presents. Every other outcome is a typed [`Refusal`].
//!
//! This crate performs no network I/O and knows nothing about transparency logs or
//! certificates: trust comes only from the public key the caller presents.
//!
//! [in-toto Statement v1]: https://github.com/in-toto/attestation/blob/main/spec/v1/statement.md
//! [SLSA provenance v1]: https://slsa.dev/spec/v1.0/provenance
//! [DSSE v1]: https://github.com/secure-systems-lab/dsse/blob/master/protocol.md
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod dsse;
pub mod key;
pub mod statement;
mod verify;

pub use dsse::Refusal;
pub use key::{KeyError, PublicKey, SigningKey};
pub use statement::{Statement, StatementError};
pub use verify::{Expected, sign, verify};

use veryn_core::canon::{ObjectWriter, ToCanonical, ValueWriter, Written};

/// Lowercase hex of `bytes`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, byte| {
        // Writing to a `String` cannot fail.
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// A JSON object whose members are written by a closure, in the closure's order.
/// The wire formats here use member names (`_type`, `payloadType`) that are not Rust
/// field names, so `canonical_struct!` does not fit.
pub(crate) struct Object<F>(F);

impl<F: Fn(&mut ObjectWriter<'_>)> ToCanonical for Object<F> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|members| (self.0)(members))
    }
}

pub(crate) fn object<F: Fn(&mut ObjectWriter<'_>)>(fill: F) -> Object<F> {
    Object(fill)
}
