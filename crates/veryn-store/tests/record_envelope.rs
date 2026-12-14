//! Envelope tests for the record store: every way a record's bytes can be wrong is
//! detected, with no file system involved.

use proptest::prelude::*;
use veryn_core::id::ContentDigest;
use veryn_store::record::{
    AnalyzerVersion, InvalidReason, MAGIC, SCHEMA, decode, encode, header_len,
};

const VERSION: &[u8] = b"veryn 0.0.0 test";

fn key() -> ContentDigest {
    ContentDigest::of_bytes(b"some complete cache key")
}

fn version() -> AnalyzerVersion {
    AnalyzerVersion::new(VERSION).unwrap()
}

fn record(payload: &[u8]) -> Vec<u8> {
    encode(&key(), &version(), payload)
}

fn check(bytes: &[u8]) -> Result<&[u8], InvalidReason> {
    decode(bytes, &key(), &version())
}

// Field offsets, derived from the documented layout.
const SCHEMA_AT: usize = MAGIC.len();
const VERSION_LEN_AT: usize = SCHEMA_AT + 4;
const VERSION_AT: usize = VERSION_LEN_AT + 2;
const KEY_AT: usize = VERSION_AT + VERSION.len();
const PAYLOAD_LEN_AT: usize = KEY_AT + 32;
const DIGEST_AT: usize = PAYLOAD_LEN_AT + 8;
const PAYLOAD_AT: usize = DIGEST_AT + 32;

#[test]
fn offsets_agree_with_header_len() {
    assert_eq!(PAYLOAD_AT, header_len(VERSION.len()));
}

#[test]
fn round_trips_payloads_of_several_sizes() {
    for payload in [&b""[..], b"x", b"hello record", &[0xAB; 70_000]] {
        let bytes = record(payload);
        assert_eq!(check(&bytes), Ok(payload));
    }
}

#[test]
fn encoding_is_deterministic() {
    assert_eq!(record(b"same"), record(b"same"));
    assert_ne!(record(b"same"), record(b"other"));
}

/// Flips every bit of every byte in `range` and returns the reasons seen.
fn flip_each_bit(range: std::ops::Range<usize>) -> Vec<InvalidReason> {
    let original = record(b"payload bytes");
    let mut reasons = Vec::new();
    for at in range {
        for bit in 0..8 {
            let mut bytes = original.clone();
            bytes[at] ^= 1 << bit;
            reasons.push(check(&bytes).expect_err("a flipped bit must be detected"));
        }
    }
    reasons
}

#[test]
fn a_bit_flip_in_the_magic_is_wrong_magic() {
    for reason in flip_each_bit(0..SCHEMA_AT) {
        assert_eq!(reason, InvalidReason::WrongMagic);
    }
}

#[test]
fn a_bit_flip_in_the_schema_is_schema_skew() {
    for reason in flip_each_bit(SCHEMA_AT..VERSION_LEN_AT) {
        assert!(matches!(reason, InvalidReason::SchemaSkew { found } if found != SCHEMA));
    }
}

#[test]
fn a_bit_flip_in_the_analyzer_version_or_its_length_is_version_skew() {
    for reason in flip_each_bit(VERSION_LEN_AT..KEY_AT) {
        assert_eq!(reason, InvalidReason::AnalyzerVersionSkew);
    }
}

#[test]
fn a_bit_flip_in_the_key_is_key_mismatch() {
    for reason in flip_each_bit(KEY_AT..PAYLOAD_LEN_AT) {
        assert_eq!(reason, InvalidReason::KeyMismatch);
    }
}

#[test]
fn a_bit_flip_in_the_payload_length_is_length_mismatch() {
    for reason in flip_each_bit(PAYLOAD_LEN_AT..DIGEST_AT) {
        assert!(matches!(
            reason,
            InvalidReason::LengthMismatch { declared, actual: 13 } if declared != 13
        ));
    }
}

#[test]
fn a_bit_flip_in_the_digest_or_the_payload_is_digest_mismatch() {
    let len = record(b"payload bytes").len();
    for reason in flip_each_bit(DIGEST_AT..len) {
        assert_eq!(reason, InvalidReason::PayloadDigestMismatch);
    }
}

#[test]
fn every_proper_prefix_is_rejected() {
    let bytes = record(b"short");
    for len in 0..bytes.len() {
        let reason = check(&bytes[..len]).expect_err("a truncated record must be detected");
        if len < PAYLOAD_AT {
            assert_eq!(reason, InvalidReason::TruncatedHeader, "prefix {len}");
        } else {
            assert_eq!(
                reason,
                InvalidReason::LengthMismatch {
                    declared: 5,
                    actual: (len - PAYLOAD_AT) as u64
                },
                "prefix {len}"
            );
        }
    }
}

#[test]
fn trailing_bytes_are_rejected() {
    let mut bytes = record(b"short");
    bytes.push(0);
    assert_eq!(
        check(&bytes),
        Err(InvalidReason::LengthMismatch {
            declared: 5,
            actual: 6
        })
    );
}

#[test]
fn a_record_for_another_schema_is_skew() {
    let mut bytes = record(b"p");
    bytes[SCHEMA_AT..VERSION_LEN_AT].copy_from_slice(&(SCHEMA + 1).to_le_bytes());
    assert_eq!(
        check(&bytes),
        Err(InvalidReason::SchemaSkew { found: SCHEMA + 1 })
    );
}

#[test]
fn a_record_from_another_analyzer_version_is_skew() {
    let payload = b"p";
    for other in [&b"veryn 0.0.1 test"[..], b"veryn 0.0.0 test+", b"", b"v"] {
        let bytes = encode(&key(), &AnalyzerVersion::new(other).unwrap(), payload);
        assert_eq!(
            check(&bytes),
            Err(InvalidReason::AnalyzerVersionSkew),
            "{other:?}"
        );
    }
}

#[test]
fn a_record_for_another_key_is_rejected() {
    let bytes = encode(&ContentDigest::of_bytes(b"other"), &version(), b"p");
    assert_eq!(check(&bytes), Err(InvalidReason::KeyMismatch));
}

proptest! {
    #[test]
    fn arbitrary_bytes_never_panic_and_only_decode_as_an_exact_encoding(
        bytes in proptest::collection::vec(any::<u8>(), 0..300),
    ) {
        if let Ok(payload) = check(&bytes) {
            prop_assert_eq!(record(payload), bytes);
        }
    }

    #[test]
    fn a_mutated_record_never_yields_a_different_payload(
        payload in proptest::collection::vec(any::<u8>(), 0..200),
        edits in proptest::collection::vec((any::<proptest::sample::Index>(), any::<u8>()), 1..8),
        cut in proptest::option::of(any::<proptest::sample::Index>()),
        extra in proptest::collection::vec(any::<u8>(), 0..8),
    ) {
        let original = record(&payload);
        let mut bytes = original.clone();
        for (at, value) in edits {
            let at = at.index(bytes.len());
            bytes[at] = value;
        }
        if let Some(cut) = cut {
            bytes.truncate(cut.index(bytes.len() + 1));
        }
        bytes.extend_from_slice(&extra);
        match check(&bytes) {
            Ok(decoded) => {
                prop_assert_eq!(decoded, &payload[..]);
                prop_assert_eq!(bytes, original);
            }
            Err(_) => prop_assert_ne!(bytes, original),
        }
    }
}
